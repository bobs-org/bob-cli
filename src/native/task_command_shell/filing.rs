//! A task filing can change several notes. Merge and demote share one preview,
//! guarded apply and undo report, including the order of the writes.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use clap::ArgMatches;
use serde_json::{json, Value};

use super::{CommitResult, TaskCommandShell};
use crate::native::{
    collect_done::link_repair_markdown_files,
    env as bob_env,
    style::Styler,
    task_move::VaultSnapshot,
    task_settle::{settle_plan_notes, SettledNotes},
    task_status_hooks_write::{
        apply_plan, capture_required, planned_write, push_new_inputs,
        refuse_agent_requests, ApplyOutcome, ApplySession, InputKind,
        InputSnapshot, ReasonCode, WritePlan,
    },
};

/// Stage, code and message in the command's error report.
pub(crate) type Failure = (String, String, String);

pub(crate) struct Scan {
    pub(crate) snapshot: VaultSnapshot,
    pub(crate) inputs: Vec<InputSnapshot>,
    pub(crate) scan_paths: Vec<PathBuf>,
}

pub(crate) struct Filing {
    pub(crate) vault: PathBuf,
    pub(crate) json: bool,
    pub(crate) dry_run: bool,
    pub(crate) error: Option<Failure>,
    offline: bool,
    timeout: Duration,
    planned: Vec<String>,
    write_images: Vec<Value>,
    applied: Vec<String>,
    deferred: Vec<String>,
    recovery: Option<String>,
    commit: Option<CommitResult>,
    pre_sync: Option<Value>,
    post_sync: Option<Value>,
    mode: &'static str,
}

impl Filing {
    pub(crate) fn new(matches: &ArgMatches) -> Self {
        let dry_run = matches.get_flag("dry-run");
        let offline = matches.get_flag("offline");
        Self {
            vault: bob_env::bob_dir(),
            json: matches
                .get_one::<String>("format")
                .is_some_and(|value| value == "json"),
            dry_run,
            offline,
            timeout: Duration::from_secs(
                *matches
                    .get_one::<u64>("retry-timeout")
                    .expect("retry timeout has a default"),
            ),
            planned: Vec::new(),
            write_images: Vec::new(),
            applied: Vec::new(),
            deferred: Vec::new(),
            recovery: None,
            commit: None,
            pre_sync: None,
            post_sync: None,
            mode: if dry_run {
                "dry_run"
            } else if offline {
                "offline"
            } else {
                "sync"
            },
            error: None,
        }
    }

    /// Settle any regrouping before deciding what to show, guard and commit.
    pub(crate) fn stage(
        &self,
        scan: Scan,
        postimages: &BTreeMap<PathBuf, String>,
        write_order: &[PathBuf],
    ) -> Result<(WritePlan, SettledNotes), Failure> {
        let (settled, reads) = settle_plan_notes(&self.vault, postimages);
        let plan =
            build_write_plan(&self.vault, scan, &settled, reads, write_order)
                .map_err(|message| {
                let stage = if self.dry_run { "plan" } else { "apply" };
                (stage.into(), "write_plan_failed".into(), message)
            })?;
        Ok((plan, settled))
    }

    pub(crate) fn run<P>(
        &mut self,
        tool: &'static str,
        prepare: impl FnMut(&Self) -> Result<(P, WritePlan), Failure>,
        subject: fn(&P) -> String,
    ) -> Option<P> {
        match self.execute(tool, prepare, subject) {
            Ok(plan) => Some(plan),
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    fn execute<P>(
        &mut self,
        tool: &'static str,
        mut prepare: impl FnMut(&Self) -> Result<(P, WritePlan), Failure>,
        subject: fn(&P) -> String,
    ) -> Result<P, Failure> {
        if self.dry_run {
            let (plan, writes) = prepare(self)?;
            refuse_agent_requests(&writes).map_err(|error| {
                ("plan".into(), error.reason.as_str().into(), error.message)
            })?;
            self.record(&writes);
            return Ok(plan);
        }
        let shell = TaskCommandShell::start(
            &self.vault,
            self.timeout,
            self.offline,
            self.json,
        )
        .map_err(|message| {
            ("lock".into(), "maintenance_lock".into(), message)
        })?;
        if let Some(warning) = &shell.warning {
            eprintln!("warning: {warning}");
            self.mode = "not_a_worktree";
        }
        if let Some(cycle) = &shell.pre_sync {
            self.pre_sync = Some(
                json!({"ok":cycle.ok,"files_committed":cycle.files_committed,"error":cycle.error}),
            );
            if !cycle.ok {
                return Err((
                    "pre_sync".into(),
                    "vault_sync_failed".into(),
                    cycle
                        .error
                        .clone()
                        .unwrap_or_else(|| "pre-sync failed".into()),
                ));
            }
        }

        let started = Instant::now();
        let (plan, applied) = loop {
            let (plan, writes) = prepare(self)?;
            let root = self.vault.clone();
            let mut session = ApplySession::production(Box::new(move || {
                link_repair_markdown_files(&root)
            }));
            session.tool = tool;
            let outcome = apply_plan(&writes, &session);
            if let Err(error) = &outcome
                && matches!(
                    error.reason,
                    ReasonCode::VaultChanged
                        | ReasonCode::QuietPeriod
                        | ReasonCode::UnstableRead
                )
                && error.applied_files.is_empty()
                && started.elapsed() < self.timeout
            {
                continue;
            }
            // A replan replaces the entire read set. Only the final attempt
            // describes what the caller can safely undo.
            self.record(&writes);
            match outcome {
                Ok(ApplyOutcome::NoOp) => break (plan, Vec::new()),
                Ok(ApplyOutcome::Applied {
                    applied_files,
                    recovery_directory,
                }) => {
                    self.recovery =
                        Some(recovery_directory.display().to_string());
                    break (plan, applied_files);
                }
                Err(error) => {
                    self.deferred =
                        display_paths(&self.vault, &error.deferred_files);
                    self.recovery = error
                        .recovery_directory
                        .map(|path| path.display().to_string());
                    let code =
                        if error.reason == ReasonCode::AgentRequestRefused {
                            error.reason.as_str()
                        } else if error.applied_files.is_empty() {
                            "guarded_write_failed"
                        } else {
                            "partial_write"
                        };
                    self.error =
                        Some(("apply".into(), code.into(), error.message));
                    break (plan, error.applied_files);
                }
            }
        };
        self.applied = display_paths(&self.vault, &applied);
        let partial = self.error.is_some() && !applied.is_empty();
        if shell.worktree && !applied.is_empty() {
            match shell.commit(&self.vault, &applied, &subject(&plan)) {
                Ok(commit) => self.commit = commit,
                Err(error) => {
                    self.error = Some((
                        "commit".into(),
                        "git_commit_failed".into(),
                        error,
                    ))
                }
            }
        }
        if shell.worktree && !self.offline && (self.error.is_none() || partial)
        {
            let cycle = shell.post_sync();
            self.post_sync = Some(
                json!({"ok":cycle.ok,"pushed":cycle.pushed,"conflicts":cycle.conflicts,"error":cycle.error}),
            );
            if !cycle.ok && self.error.is_none() {
                self.error = Some((
                    "post_sync".into(),
                    "vault_sync_failed".into(),
                    cycle.error.unwrap_or_else(|| "post-sync failed".into()),
                ));
            }
        }
        Ok(plan)
    }

    fn record(&mut self, writes: &WritePlan) {
        for output in &writes.outputs {
            let path = display_path(&self.vault, &output.path);
            self.write_images.push(output.image(&path));
            self.planned.push(path);
        }
    }

    pub(crate) fn document(&self) -> Value {
        json!({
            "schema_version": 1,
            "ok": self.error.is_none(),
            "dry_run": self.dry_run,
            "planned_paths": self.planned,
            "write_images": self.write_images,
            "git": {
                "mode": self.mode,
                "pre_sync": self.pre_sync,
                "commit": self.commit.as_ref().map(|commit| json!({
                    "sha": commit.sha,
                    "subject": commit.subject,
                    "paths": commit.paths,
                })),
                "post_sync": self.post_sync,
            },
            "applied_paths": self.applied,
            "deferred_paths": self.deferred,
            "recovery_directory": self.recovery,
            "error": self.error.as_ref().map(|(stage, code, message)| json!({
                "stage": stage,
                "code": code,
                "message": message,
                "hint": null,
            })),
        })
    }

    pub(crate) fn print_git_footer(&self, styler: &Styler) {
        if self.dry_run {
            return;
        }
        if let Some(commit) = &self.commit {
            let sha = commit
                .sha
                .as_deref()
                .map(short_sha)
                .unwrap_or_else(|| "no changes".to_string());
            println!(
                "  {} Committed {}  {}",
                styler.green("✓"),
                sha,
                commit.subject
            );
        }
        if !self.applied.is_empty() {
            println!(
                "  Applied {} file(s): {}",
                self.applied.len(),
                self.applied.join(", ")
            );
        }
    }
}

fn short_sha(sha: &str) -> String {
    sha.chars().take(7).collect()
}

fn display_path(vault: &Path, path: &Path) -> String {
    path.strip_prefix(vault)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn display_paths(vault: &Path, paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|path| display_path(vault, path)).collect()
}

fn build_write_plan(
    vault: &Path,
    scan: Scan,
    settled: &SettledNotes,
    reads: Vec<InputSnapshot>,
    write_order: &[PathBuf],
) -> Result<WritePlan, String> {
    let order: BTreeMap<&PathBuf, usize> = write_order
        .iter()
        .enumerate()
        .map(|(index, path)| (path, index))
        .collect();
    let mut postimages = settled.notes.iter().collect::<Vec<_>>();
    postimages.sort_by(|(left, _), (right, _)| {
        order
            .get(*left)
            .copied()
            .unwrap_or(usize::MAX)
            .cmp(&order.get(*right).copied().unwrap_or(usize::MAX))
            .then_with(|| left.cmp(right))
    });
    let mut outputs = Vec::new();
    for (relative, contents) in postimages {
        let path = vault.join(relative);
        let input = scan
            .inputs
            .iter()
            .find(|input| input.path == path)
            .ok_or_else(|| {
                format!(
                    "{} was not in the planning read-set",
                    relative.display()
                )
            })?;
        let output =
            planned_write(path, input, contents.as_bytes().to_vec(), true)
                .map_err(|error| error.message())?;
        if output.original_bytes() != contents.as_bytes() {
            outputs.push(output);
        }
    }
    let mut inputs = scan.inputs;
    push_new_inputs(&mut inputs, reads);
    Ok(WritePlan {
        vault_path: vault.to_path_buf(),
        vault_canonical: vault
            .canonicalize()
            .unwrap_or_else(|_| vault.to_path_buf()),
        inputs,
        scan_paths: scan.scan_paths,
        outputs,
    })
}

pub(crate) fn scan_vault(vault: &Path) -> Result<Scan, String> {
    let files = link_repair_markdown_files(vault)
        .map_err(|error| format!("scan vault {}: {error}", vault.display()))?;
    let mut notes = Vec::new();
    let mut inputs = Vec::new();
    let mut scan_paths = Vec::new();
    for path in files {
        let input =
            capture_required(&path, InputKind::Note).map_err(|error| {
                format!("read {}: {}", path.display(), error.message())
            })?;
        let text = input
            .utf8_contents()
            .map_err(|error| error.message())?
            .ok_or_else(|| format!("{} disappeared", path.display()))?;
        let relative = path
            .strip_prefix(vault)
            .map_err(|error| {
                format!("{} is outside vault: {error}", path.display())
            })?
            .to_path_buf();
        notes.push((relative, text));
        scan_paths.push(path);
        inputs.push(input);
    }
    Ok(Scan {
        snapshot: VaultSnapshot::from_notes(notes),
        inputs,
        scan_paths,
    })
}
