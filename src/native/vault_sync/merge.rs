//! The merge step of a vault-sync cycle, for histories that diverged.
//!
//! Git merges first, without committing. Then, before anything is written:
//!
//! 1. Conflicted notes are planned by block from their index stages, and
//!    every other conflict keeps one whole version. The records of Keep
//!    imports are Bob's own and have a rule of their own.
//! 2. The result is audited against both parents, across notes, including
//!    what Git merged on its own. A note where Git lost or doubled a task is
//!    planned by block instead.
//! 3. Every change that is not in the result becomes a journal event.
//!
//! Only then are the notes, the copies and the journal written, staged and
//! committed as one merge. Obsidian can save a note at any point in between.
//! Such a save is never overwritten or committed as part of the merge: the
//! merge is undone around it, and the cycle commits the save and starts over.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::OsStr,
    fs,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    path::{Path, PathBuf},
    process::Stdio,
    rc::Rc,
    thread,
};

use chrono::{Local, SecondsFormat};

use super::{
    append_conflict_log, conflict_copy_path, conflict_entries, conflict_kind,
    display_path, git_add_path, git_cat_file, git_output, git_success,
    git_success_os, hash_object, hostname_slug, is_markdown_path, print_log,
    records, same_copy, unique_conflict_path, unmerged_stages, warn,
    write_copy_at, write_planned_note, CycleError, PathStages, RunOptions,
    StatusEntry, StatusRecord, CONFLICTS_DIR, CONFLICT_LOG,
};
use crate::native::{
    config::{self, NotesConfig},
    conflict_journal::{
        self, Change, ChangeRecord, Journal, Opened, Place, Version,
    },
    gkeep::imports,
    note_tasks::{self, NoteTaskSettings},
    ob::{self, ChildEnv},
    pref_journal::{self, CONFLICTS},
    style::Styler,
    vault_block_merge::{
        self, census, MergeInput, MergeOutcome, MergePolicy, SetAside,
        SetAsideKind, Side,
    },
    vault_merge_audit::{self, Audit, Finding, Handling, Loss, Note},
};

const ORIGIN_MASTER: &str = "refs/remotes/origin/master";
/// Paths per Git command line.
const PATH_CHUNK: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Merged {
    Committed,
    /// A note was saved while the merge ran. The merge is undone and the save
    /// is in the working tree, ready to be committed.
    Interrupted,
}

pub(super) fn merge_origin_master(
    vault: &Path,
    child_env: &ChildEnv,
    options: &RunOptions,
    styler: &Styler,
    status: &mut StatusRecord,
    commits: (&str, &str),
) -> Result<Merged, CycleError> {
    let started = git_success(
        vault,
        child_env,
        ["merge", "--no-commit", "--no-edit", ORIGIN_MASTER],
    );
    let conflicts = match started {
        Ok(()) => Vec::new(),
        Err(error) if error.message.contains("would be overwritten") => {
            return Ok(Merged::Interrupted);
        }
        Err(error) => {
            let conflicts = conflict_entries(vault, child_env)?;
            if conflicts.is_empty() {
                return Err(error);
            }
            conflicts
        }
    };
    let merge = Merge::read(vault, child_env, styler, commits, conflicts)?;
    let finished = merge.plan().and_then(|plan| merge.write(&plan));
    match finished {
        Ok(Some(report)) => {
            print_log(options, "committing the merge");
            git_success(vault, child_env, ["commit", "--no-edit"])?;
            report.publish(styler, status);
            Ok(Merged::Committed)
        }
        Ok(None) => Ok(Merged::Interrupted),
        Err(error) => {
            // Nothing is committed, and what was written can be made again.
            let saved = merge.saved_notes(&BTreeSet::new())?;
            merge.undo(&merge.set_marked_aside(saved)?)?;
            Err(error)
        }
    }
}

/// Whose version stays when two sides disagree. With `notes.servers` set,
/// every host prefers the Mac's work: its own there, the remote's on a server.
fn merge_policy(notes: &NotesConfig, host: &str) -> MergePolicy {
    if notes.servers.is_empty() {
        return MergePolicy::default();
    }
    let side = if notes.servers.iter().any(|server| server == host) {
        Side::Remote
    } else {
        Side::Local
    };
    MergePolicy {
        prefer: side,
        insert_first: side,
    }
}

fn label(side: Side) -> &'static str {
    match side {
        Side::Local => "local",
        Side::Remote => "remote",
    }
}

/// Paths one side changed since the base: the blob before and after.
pub(super) type Changes = BTreeMap<String, (Option<String>, Option<String>)>;

struct Merge<'a> {
    vault: &'a Path,
    child_env: &'a ChildEnv,
    styler: &'a Styler,
    host: String,
    timestamp: String,
    policy: MergePolicy,
    settings: NoteTaskSettings,
    base: String,
    local: String,
    remote: String,
    changes: [Changes; 2],
    /// What Git staged for paths it could settle.
    index: BTreeMap<String, String>,
    conflicts: Vec<StatusEntry>,
    stages: BTreeMap<PathBuf, PathStages>,
    blobs: Blobs<'a>,
}

/// How a path ends up that is not simply as Git staged it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    /// Merged by the block planner.
    Note(String),
    /// A record of Bob's own, whose two copies became one.
    Record(Vec<u8>),
    /// A record of Bob's own that nobody needs any more.
    Gone,
    /// One whole version, with the reason a merge was not possible.
    Keep(Side, Option<String>),
}

#[derive(Debug)]
struct Plan {
    outcomes: BTreeMap<String, Outcome>,
    /// The index codes of conflicted paths.
    codes: BTreeMap<String, String>,
    events: Vec<Opened>,
    copies: BTreeMap<(String, Side), PathBuf>,
}

struct Report {
    log: Vec<String>,
    warnings: Vec<String>,
    merged: Vec<String>,
    copies: Vec<String>,
}

impl Report {
    fn publish(self, styler: &Styler, status: &mut StatusRecord) {
        for warning in &self.warnings {
            warn(styler, warning);
        }
        status.auto_merged.extend(self.merged);
        status.conflicts.extend(self.copies);
    }
}

impl<'a> Merge<'a> {
    fn read(
        vault: &'a Path,
        child_env: &'a ChildEnv,
        styler: &'a Styler,
        (local, remote): (&str, &str),
        conflicts: Vec<StatusEntry>,
    ) -> Result<Self, CycleError> {
        let host = hostname_slug();
        let notes = config::load_notes_config(&config::config_path())
            .unwrap_or_else(|error| {
                warn(
                    styler,
                    &format!("{error}; merging as if notes.servers is unset"),
                );
                NotesConfig::default()
            });
        let output =
            git_output(vault, child_env, ["merge-base", local, remote])?;
        if !output.status.success() {
            return Err(CycleError::from_output("git merge-base", output));
        }
        let base = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(Self {
            vault,
            child_env,
            styler,
            policy: merge_policy(&notes, &host),
            host,
            timestamp: Local::now().format("%Y-%m-%dT%H%M%S%z").to_string(),
            settings: note_tasks::read_settings(vault),
            changes: [
                changed_blobs(vault, child_env, &base, local)?,
                changed_blobs(vault, child_env, &base, remote)?,
            ],
            base,
            local: local.to_string(),
            remote: remote.to_string(),
            index: staged_blobs(vault, child_env)?,
            stages: unmerged_stages(vault, child_env)?,
            conflicts,
            blobs: Blobs::new(vault, child_env),
        })
    }

    fn changes(&self, side: Side) -> &Changes {
        match side {
            Side::Local => &self.changes[0],
            Side::Remote => &self.changes[1],
        }
    }

    /// The blob a side has at a path, whether or not it changed it.
    fn blob_at(&self, path: &str, side: Side) -> Option<&str> {
        match self.changes(side).get(path) {
            Some((_, blob)) => blob.as_deref(),
            None => self.base_blob_at(path),
        }
    }

    fn base_blob_at(&self, path: &str) -> Option<&str> {
        self.changes
            .iter()
            .find_map(|changes| changes.get(path))
            .and_then(|(blob, _)| blob.as_deref())
    }

    /// Where a side keeps a blob. After a rename that is not the path the
    /// conflict is reported at.
    fn path_of(&self, blob: &str, side: Side, path: &str) -> String {
        if self.blob_at(path, side) == Some(blob) {
            return path.to_string();
        }
        self.changes(side)
            .iter()
            .find(|(_, (_, after))| after.as_deref() == Some(blob))
            .map_or(path, |(path, _)| path)
            .to_string()
    }

    /// The three versions behind a path. Several merge bases make Git invent
    /// a base that exists in no commit, so a real one is used instead.
    fn inputs(&self, path: &str) -> [Option<String>; 3] {
        let Some(stages) = self.stages.get(Path::new(path)) else {
            return [
                self.base_blob_at(path),
                self.blob_at(path, Side::Local),
                self.blob_at(path, Side::Remote),
            ]
            .map(|blob| blob.map(str::to_string));
        };
        let base = stages.stage(1).map(|blob| {
            let real = self
                .changes
                .iter()
                .flat_map(BTreeMap::values)
                .any(|(before, _)| before.as_deref() == Some(blob));
            if real {
                blob
            } else {
                self.base_blob_at(path).unwrap_or(blob)
            }
        });
        [base, stages.stage(2), stages.stage(3)]
            .map(|blob| blob.map(str::to_string))
    }

    fn plan(&self) -> Result<Plan, CycleError> {
        let mut plan = Plan {
            outcomes: BTreeMap::new(),
            codes: BTreeMap::new(),
            events: Vec::new(),
            copies: BTreeMap::new(),
        };
        let mut held = BTreeMap::<String, Vec<SetAside>>::new();
        self.merge_import_records(&mut plan)?;
        for conflict in &self.conflicts {
            let path = display_path(&conflict.path);
            if plan.outcomes.contains_key(&path) {
                continue;
            }
            let outcome = self.settle(conflict, &path, &mut held)?;
            plan.outcomes.insert(path.clone(), outcome);
            plan.codes.insert(path, conflict.code.clone());
        }
        if !self.needs_audit() {
            return Ok(plan);
        }

        let mut audit = self.audit(&plan)?;
        let suspects = audit
            .findings
            .iter()
            .map(|finding| &finding.source)
            .chain(audit.doubled.iter().map(|(path, _)| path))
            .filter(|path| !plan.outcomes.contains_key(*path))
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut replanned = false;
        for path in suspects {
            if self.inputs(&path).contains(&None) {
                continue;
            }
            // When this refuses too, Git's text stays and the audit's
            // findings are recorded as they are.
            if let Ok(merged) = self.plan_note(&path)? {
                plan.outcomes
                    .insert(path.clone(), Outcome::Note(merged.text));
                held.insert(path, merged.set_asides);
                replanned = true;
            }
        }
        if replanned {
            audit = self.audit(&plan)?;
        }
        self.record(&mut plan, held, audit)?;
        Ok(plan)
    }

    /// Settle the record of every Keep import that either side changed.
    ///
    /// When one record is dropped and another one is written, Git takes that
    /// for a rename. Its result, its conflicts and even its index stages then
    /// mix two records, so only what the two commits have counts here.
    fn merge_import_records(&self, plan: &mut Plan) -> Result<(), CycleError> {
        let paths = self
            .changes
            .iter()
            .flat_map(BTreeMap::keys)
            .collect::<BTreeSet<_>>();
        for path in paths {
            if !imports::is_import_record(path) {
                continue;
            }
            let mut texts = Vec::new();
            for blob in [
                self.base_blob_at(path),
                self.blob_at(path, Side::Local),
                self.blob_at(path, Side::Remote),
            ] {
                texts.push(match blob {
                    Some(blob) => Some(self.blobs.get(blob)?),
                    None => None,
                });
            }
            let text = |at: usize| texts[at].as_ref().map(|text| &text[..]);
            let merged = imports::merge_record(text(0), text(1), text(2));
            let staged = match self.index.get(path) {
                Some(blob) => Some(self.blobs.get(blob)?),
                None => None,
            };
            let is_conflicted = self.stages.contains_key(Path::new(path));
            if !is_conflicted && staged.as_ref().map(|text| &text[..]) == merged
            {
                continue;
            }
            let outcome = merged
                .map_or(Outcome::Gone, |text| Outcome::Record(text.to_vec()));
            plan.outcomes.insert(path.clone(), outcome);
        }
        Ok(())
    }

    fn settle(
        &self,
        conflict: &StatusEntry,
        path: &str,
        held: &mut BTreeMap<String, Vec<SetAside>>,
    ) -> Result<Outcome, CycleError> {
        let [base, local, remote] = self.inputs(path);
        match conflict.code.as_str() {
            "UU" | "AA" => {}
            "UD" | "AU" => return Ok(Outcome::Keep(Side::Local, None)),
            "DU" | "UA" => return Ok(Outcome::Keep(Side::Remote, None)),
            other => {
                return Err(CycleError::fatal(format!(
                    "conflict_state: unhandled conflict {other} at {path}"
                )));
            }
        }
        let (Some(local), Some(remote)) = (local, remote) else {
            return Err(CycleError::fatal(format!(
                "missing a local or remote stage for conflicted path {path}"
            )));
        };
        if path == CONFLICT_LOG
            || conflict_journal::is_event_log(&conflict.path)
        {
            let base = match &base {
                Some(blob) => self.blobs.get(blob)?,
                None => Rc::default(),
            };
            let (local, remote) =
                (self.blobs.get(&local)?, self.blobs.get(&remote)?);
            if path == CONFLICT_LOG {
                return Ok(Outcome::Record(conflict_journal::merge_text_logs(
                    &base, &local, &remote,
                )));
            }
            return conflict_journal::merge_event_logs(&base, &local, &remote)
                .map(Outcome::Record)
                .map_err(|reason| {
                    CycleError::fatal(format!(
                        "refusing to merge {path}: {reason}; both copies are unchanged, so fix one by hand (docs/vault-git-sync.md#conflict-journal)"
                    ))
                });
        }
        if conflict.code == "UU" && is_markdown_path(&conflict.path) {
            return Ok(match self.plan_note(path)? {
                Ok(merged) => {
                    held.insert(path.to_string(), merged.set_asides);
                    Outcome::Note(merged.text)
                }
                Err(reason) => Outcome::Keep(self.policy.prefer, Some(reason)),
            });
        }
        Ok(Outcome::Keep(self.policy.prefer, None))
    }

    fn plan_note(
        &self,
        path: &str,
    ) -> Result<Result<vault_block_merge::BlockMerge, String>, CycleError> {
        let mut texts = Vec::new();
        for (name, blob) in
            ["base", "local", "remote"].iter().zip(self.inputs(path))
        {
            let Some(blob) = blob else {
                return Ok(Err(format!("there is no {name} version")));
            };
            match String::from_utf8(self.blobs.get(&blob)?.to_vec()) {
                Ok(text) => texts.push(text),
                Err(_) => {
                    return Ok(Err(format!(
                        "the {name} version is not valid UTF-8"
                    )));
                }
            }
        }
        let outcome = vault_block_merge::plan(&MergeInput {
            base: &texts[0],
            local: &texts[1],
            remote: &texts[2],
            policy: self.policy,
            settings: &self.settings,
        });
        Ok(match outcome {
            MergeOutcome::Merged(merged) => Ok(merged),
            MergeOutcome::Refused(reason) => Err(reason),
        })
    }

    /// Whether anything but taking one side's version of each path happened.
    fn needs_audit(&self) -> bool {
        !self.conflicts.is_empty()
            || self.note_paths().any(|path| {
                let result = self.index.get(path).map(String::as_str);
                match (
                    self.changes[0].contains_key(path),
                    self.changes[1].contains_key(path),
                ) {
                    (true, true) => {
                        self.blob_at(path, Side::Local)
                            != self.blob_at(path, Side::Remote)
                    }
                    (true, false) => result != self.blob_at(path, Side::Local),
                    _ => result != self.blob_at(path, Side::Remote),
                }
            })
    }

    /// Changed notes, without the copies and records sync keeps itself.
    fn note_paths(&self) -> impl Iterator<Item = &String> {
        self.changes[0]
            .keys()
            .chain(
                self.changes[1]
                    .keys()
                    .filter(|path| !self.changes[0].contains_key(*path)),
            )
            .filter(|path| {
                is_markdown_path(Path::new(path)) && !is_sync_file(path)
            })
    }

    fn audit(&self, plan: &Plan) -> Result<Audit, CycleError> {
        let paths = self.note_paths().collect::<Vec<_>>();
        let versions = |path: &str| {
            let result = match plan.outcomes.get(path) {
                Some(Outcome::Keep(side, _)) => self.kept_blob(path, *side),
                Some(Outcome::Note(_)) => None,
                _ => self.index.get(path).cloned(),
            };
            [
                self.base_blob_at(path).map(str::to_string),
                self.blob_at(path, Side::Local).map(str::to_string),
                self.blob_at(path, Side::Remote).map(str::to_string),
                result,
            ]
        };
        self.blobs
            .load(paths.iter().flat_map(|path| versions(path)).flatten())?;
        let mut texts = Vec::new();
        for path in &paths {
            let mut read = Vec::new();
            for blob in versions(path) {
                read.push(match blob {
                    Some(blob) => Some(self.blobs.text(&blob)?),
                    None => None,
                });
            }
            if let Some(Outcome::Note(text)) = plan.outcomes.get(*path) {
                read[3] = Some(text.clone());
            }
            texts.push(read);
        }
        let notes = paths
            .iter()
            .zip(&texts)
            .map(|(path, texts)| Note {
                path,
                handling: match plan.outcomes.get(*path) {
                    Some(Outcome::Note(_)) => Handling::Planned,
                    Some(Outcome::Keep(..)) => Handling::Whole,
                    _ => Handling::Git,
                },
                base: texts[0].as_deref(),
                local: texts[1].as_deref(),
                remote: texts[2].as_deref(),
                merged: texts[3].as_deref(),
            })
            .collect::<Vec<_>>();
        Ok(vault_merge_audit::audit(&notes, &self.settings))
    }

    fn kept_blob(&self, path: &str, side: Side) -> Option<String> {
        let [_, local, remote] = self.inputs(path);
        match side {
            Side::Local => local,
            Side::Remote => remote,
        }
    }

    /// Turn everything that is not in the result into journal events.
    fn record(
        &self,
        plan: &mut Plan,
        held: BTreeMap<String, Vec<SetAside>>,
        audit: Audit,
    ) -> Result<(), CycleError> {
        let mut records = Vec::new();
        for (path, set_asides) in &held {
            for set_aside in set_asides {
                let mut record = self.record_of(plan, path, path, set_aside)?;
                if set_aside.kind == SetAsideKind::Deletion {
                    record.moved_to = audit
                        .moves
                        .iter()
                        .find(|moved| {
                            moved.path == *path
                                && moved.by == set_aside.from
                                && Some(&moved.id)
                                    == set_aside.block_id.as_ref()
                        })
                        .map(|moved| Place {
                            path: moved.to.clone(),
                            line: moved.line,
                        });
                }
                records.push(record);
            }
        }
        let findings = audit
            .findings
            .into_iter()
            .filter(|finding| !self.is_held(plan, &held, finding))
            .collect::<Vec<_>>();
        for finding in &findings {
            let mut record = self.record_of(
                plan,
                &finding.path,
                &finding.source,
                &SetAside {
                    kind: SetAsideKind::Edit,
                    from: finding.from,
                    unit: vault_block_merge::BlockUnit::Task,
                    title: finding.title.clone(),
                    block_id: finding.block_id.clone(),
                    base: finding.base.clone(),
                    kept: finding.kept.clone(),
                    proposed: Some(finding.proposed.clone()),
                    anchor: finding.anchor.clone(),
                    proposed_anchor: Some(finding.proposed_anchor.clone()),
                },
            )?;
            if finding.loss == Loss::Missing {
                record.change = Change::Missing;
            }
            if finding.path != finding.source {
                record.moved_to = Some(Place {
                    path: finding.path.clone(),
                    line: finding.kept.as_ref().map(|task| task.line),
                });
            }
            records.push(record);
        }
        for (path, id) in &audit.doubled {
            if !plan.outcomes.contains_key(path)
                && let Some(record) = self.doubled(plan, path, id)?
            {
                records.push(record);
            }
        }
        for (path, outcome) in &plan.outcomes {
            if let Outcome::Keep(kept, _) = outcome
                && let Some(record) =
                    self.whole_file(plan, path, *kept, &findings)?
            {
                records.push(record);
            }
        }
        if records.is_empty() {
            return self.plan_kept_copies(plan);
        }

        let sources = records
            .iter()
            .map(|record| record.side(record.from).clone())
            .collect::<Vec<_>>();
        for (record, source) in records.iter_mut().zip(sources) {
            if let Some(blob) = &source.blob {
                let label = match (record.from, &source.host) {
                    (Side::Local, _) => self.host.clone(),
                    (Side::Remote, Some(host)) => host.clone(),
                    (Side::Remote, None) => "remote".to_string(),
                };
                let copy = self.plan_copy(
                    plan,
                    &source.path,
                    record.from,
                    blob,
                    &label,
                )?;
                record.copy = Some(display_path(&copy));
            }
        }
        let mut journal = self.journal(plan)?;
        let ts = pref_journal::event_timestamp()
            .to_rfc3339_opts(SecondsFormat::Secs, false);
        plan.events = journal.open(
            records,
            &conflict_journal::incident_id(
                &self.base,
                &self.host,
                &self.remote,
            ),
            &self.host,
            &ts,
        );
        // A change that is on record already has its copy too.
        let needed = plan
            .events
            .iter()
            .filter_map(|event| event.record.copy.clone())
            .collect::<BTreeSet<_>>();
        plan.copies
            .retain(|_, copy| needed.contains(&display_path(copy)));
        self.plan_kept_copies(plan)
    }

    /// Whether the block planner already set this finding aside: as a
    /// deletion of the task the other side moved, or as part of a renamed
    /// note whose old path the audit looked at.
    fn is_held(
        &self,
        plan: &Plan,
        held: &BTreeMap<String, Vec<SetAside>>,
        finding: &Finding,
    ) -> bool {
        let as_deletion =
            held.get(&finding.source).into_iter().flatten().any(|held| {
                held.kind == SetAsideKind::Deletion
                    && held.from == finding.from.across()
                    && held.block_id.is_some()
                    && held.block_id == finding.block_id
            });
        let source = self.blob_at(&finding.source, finding.from);
        as_deletion
            || plan.outcomes.iter().any(|(path, outcome)| {
                matches!(outcome, Outcome::Note(_))
                    && *path != finding.source
                    && self.kept_blob(path, finding.from).as_deref() == source
            })
    }

    fn version(
        &self,
        side: Side,
        path: &str,
        blob: Option<&str>,
    ) -> Result<Version, CycleError> {
        let path = blob
            .map_or(path.to_string(), |blob| self.path_of(blob, side, path));
        Ok(Version {
            commit: Some(match side {
                Side::Local => self.local.clone(),
                Side::Remote => self.remote.clone(),
            }),
            blob: blob.map(str::to_string),
            host: match side {
                Side::Local => Some(self.host.clone()),
                Side::Remote => self.remote_author(&path)?,
            },
            path,
        })
    }

    /// The machine that made every remote change to a path, read from the
    /// `vault(<host>)` subjects sync writes. The remote can hold work of
    /// several machines, so anything else stays unknown.
    fn remote_author(&self, path: &str) -> Result<Option<String>, CycleError> {
        let range = format!("{}..{}", self.base, self.remote);
        let output = ob::git_command_literal(self.vault, self.child_env)
            .args(["log", "--format=%s", &range, "--", path])
            .output()
            .map_err(|error| {
                CycleError::fatal(format!("failed to run git log: {error}"))
            })?;
        if !output.status.success() {
            return Err(CycleError::from_output("git log", output));
        }
        let subjects = String::from_utf8_lossy(&output.stdout).into_owned();
        let mut hosts = subjects.lines().map(|subject| {
            subject
                .strip_prefix("vault(")
                .and_then(|rest| rest.split_once("):"))
                .map(|(host, _)| host.to_string())
        });
        let first = hosts.next().flatten();
        Ok(
            first
                .filter(|first| hosts.all(|host| host.as_ref() == Some(first))),
        )
    }

    /// `path` is the note the change belongs in, `source` the note the
    /// set-aside side had it in.
    fn record_of(
        &self,
        plan: &Plan,
        path: &str,
        source: &str,
        set_aside: &SetAside,
    ) -> Result<ChangeRecord, CycleError> {
        let [base, local, remote] = self.inputs(source);
        let base_path = base.as_deref().map_or(source.to_string(), |blob| {
            self.changes
                .iter()
                .flatten()
                .find(|(at, (before, _))| {
                    before.as_deref() == Some(blob)
                        && (*at == source
                            || self.base_blob_at(source) != Some(blob))
                })
                .map_or(source, |(at, _)| at)
                .to_string()
        });
        Ok(ChangeRecord {
            cause: "merge".to_string(),
            path: path.to_string(),
            change: match set_aside.kind {
                SetAsideKind::Edit => Change::Edit,
                SetAsideKind::Move => Change::Move,
                SetAsideKind::Deletion => Change::Deletion,
                SetAsideKind::Addition => Change::Addition,
            },
            unit: Some(set_aside.unit),
            title: set_aside.title.clone(),
            block_id: set_aside.block_id.clone(),
            from: set_aside.from,
            kept: set_aside.from.across(),
            base: Version {
                commit: Some(self.base.clone()),
                path: base_path,
                blob: base,
                host: None,
            },
            local: self.version(Side::Local, source, local.as_deref())?,
            remote: self.version(Side::Remote, source, remote.as_deref())?,
            result: self.result_blob(plan, path)?,
            before: set_aside.base.clone(),
            current: set_aside.kept.clone(),
            proposed: set_aside.proposed.clone(),
            anchor: set_aside.anchor.clone(),
            proposed_anchor: set_aside.proposed_anchor.clone(),
            copy: None,
            moved_to: None,
            operation: None,
        })
    }

    /// The event for a file that kept one whole version, unless the tasks
    /// listed for it say everything there is to say.
    fn whole_file(
        &self,
        plan: &Plan,
        path: &str,
        kept: Side,
        findings: &[Finding],
    ) -> Result<Option<ChangeRecord>, CycleError> {
        if is_sync_file(path) {
            return Ok(None);
        }
        let [base, local, remote] = self.inputs(path);
        let (kept_blob, other) = match kept {
            Side::Local => (local, remote),
            Side::Remote => (remote, local),
        };
        let change = match (&other, &base) {
            (Some(_), _) => Change::File,
            (None, Some(_)) => Change::FileDeletion,
            // Added on one side only: nothing was set aside.
            (None, None) => return Ok(None),
        };
        if let (Some(other), Some(kept_blob)) = (&other, &kept_blob)
            && is_markdown_path(Path::new(path))
        {
            let listed = findings
                .iter()
                .filter(|finding| finding.source == path)
                .collect::<Vec<_>>();
            let base = match &base {
                Some(blob) => Some(self.blobs.text(blob)?),
                None => None,
            };
            if !vault_merge_audit::changes_beyond(
                &listed,
                base.as_deref(),
                &self.blobs.text(other)?,
                &self.blobs.text(kept_blob)?,
                &self.settings,
            ) {
                return Ok(None);
            }
        }
        let mut record = self.record_of(
            plan,
            path,
            path,
            &SetAside {
                kind: SetAsideKind::Edit,
                from: kept.across(),
                unit: vault_block_merge::BlockUnit::Text,
                title: path.to_string(),
                block_id: None,
                base: None,
                kept: None,
                proposed: None,
                anchor: Default::default(),
                proposed_anchor: None,
            },
        )?;
        record.change = change;
        record.unit = None;
        Ok(Some(record))
    }

    /// Both sides moved one task and Git kept both places, and the block
    /// planner could not settle it either.
    fn doubled(
        &self,
        plan: &Plan,
        path: &str,
        id: &str,
    ) -> Result<Option<ChangeRecord>, CycleError> {
        let find = |blob: Option<&str>| -> Result<_, CycleError> {
            let Some(blob) = blob else { return Ok(None) };
            let found = census(&self.blobs.text(blob)?, &self.settings);
            Ok(found
                .tasks
                .into_iter()
                .find(|task| task.id.as_deref() == Some(id)))
        };
        let from = self.policy.prefer.across();
        let result = self.index.get(path).map(String::as_str);
        let (Some(proposed), Some(kept)) =
            (find(self.blob_at(path, from))?, find(result)?)
        else {
            return Ok(None);
        };
        let base = find(self.base_blob_at(path))?;
        self.record_of(
            plan,
            path,
            path,
            &SetAside {
                kind: SetAsideKind::Move,
                from,
                unit: vault_block_merge::BlockUnit::Task,
                title: proposed.title,
                block_id: proposed.id,
                base: base.map(|task| task.excerpt),
                kept: Some(kept.excerpt),
                proposed: Some(proposed.excerpt),
                anchor: kept.anchor,
                proposed_anchor: Some(proposed.anchor),
            },
        )
        .map(Some)
    }

    fn result_blob(
        &self,
        plan: &Plan,
        path: &str,
    ) -> Result<Option<String>, CycleError> {
        match plan.outcomes.get(path) {
            None => Ok(self.index.get(path).cloned()),
            Some(Outcome::Keep(side, _)) => Ok(self.kept_blob(path, *side)),
            Some(Outcome::Note(text)) => {
                self.hash(path, text.as_bytes()).map(Some)
            }
            Some(Outcome::Record(bytes)) => self.hash(path, bytes).map(Some),
            Some(Outcome::Gone) => Ok(None),
        }
    }

    /// The blob `git add` makes of these bytes at this path.
    fn hash(&self, path: &str, bytes: &[u8]) -> Result<String, CycleError> {
        hash_object(self.vault, self.child_env, &["--path", path], bytes)
    }

    /// Reserve the path of a complete copy. A copy with the same content that
    /// an interrupted merge left behind is used again.
    fn plan_copy(
        &self,
        plan: &mut Plan,
        path: &str,
        side: Side,
        blob: &str,
        host: &str,
    ) -> Result<PathBuf, CycleError> {
        let key = (path.to_string(), side);
        if let Some(copy) = plan.copies.get(&key) {
            return Ok(copy.clone());
        }
        let wanted = conflict_copy_path(Path::new(path), host, &self.timestamp);
        let bytes = self.blobs.get(blob)?;
        let copy = match same_copy(self.vault, &wanted, &self.timestamp, &bytes)
        {
            Some(copy) => copy,
            None => {
                let mut copy = unique_conflict_path(self.vault, wanted.clone());
                let mut number = 1;
                while plan.copies.values().any(|taken| *taken == copy) {
                    number += 1;
                    copy = conflict_copy_path(
                        Path::new(path),
                        &format!("{host}-{number}"),
                        &self.timestamp,
                    );
                }
                copy
            }
        };
        plan.copies.insert(key, copy.clone());
        Ok(copy)
    }

    /// A file that kept one whole version always saves the other.
    fn plan_kept_copies(&self, plan: &mut Plan) -> Result<(), CycleError> {
        let kept = plan
            .outcomes
            .iter()
            .filter_map(|(path, outcome)| match outcome {
                Outcome::Keep(side, _) => Some((path.clone(), side.across())),
                _ => None,
            })
            .collect::<Vec<_>>();
        for (path, side) in kept {
            let Some(blob) = self.kept_blob(&path, side) else {
                continue;
            };
            let version = self.version(side, &path, Some(&blob))?;
            let host = version.host.as_deref().unwrap_or("remote");
            self.plan_copy(plan, &version.path, side, &blob, host)?;
        }
        Ok(())
    }

    fn journal(&self, plan: &Plan) -> Result<Journal, CycleError> {
        let mut journal = Journal::default();
        let prefix = format!("{}/", CONFLICTS.dir);
        let paths = self
            .index
            .keys()
            .chain(plan.outcomes.keys())
            .filter(|path| {
                path.starts_with(&prefix) && path.ends_with(".jsonl")
            })
            .collect::<BTreeSet<_>>();
        for path in paths {
            let bytes = match (plan.outcomes.get(path), self.index.get(path)) {
                (Some(Outcome::Record(bytes)), _) => Rc::new(bytes.clone()),
                (_, Some(blob)) => self.blobs.get(blob)?,
                _ => continue,
            };
            // A journal neither side touched holds only settled history.
            let changed = self
                .changes
                .iter()
                .any(|changes| changes.contains_key(path));
            let published = match self.base_blob_at(path) {
                Some(blob) => self.blobs.get(blob)?,
                None if changed => Rc::default(),
                None => Rc::clone(&bytes),
            };
            for warning in journal.read(path, &bytes, &published) {
                warn(self.styler, &warning);
            }
        }
        Ok(journal)
    }

    /// Write and stage the plan. `None` means a note was saved meanwhile and
    /// the merge has been undone.
    fn write(&self, plan: &Plan) -> Result<Option<Report>, CycleError> {
        let saved = self.saved_notes(&BTreeSet::new())?;
        // Everything below adds to this machine's own journal, so that one is
        // merged first.
        let journal =
            Path::new(CONFLICTS.dir).join(format!("{}.jsonl", self.host));
        let own = display_path(&journal);
        if let Some(Outcome::Record(bytes)) = plan.outcomes.get(&own) {
            write_planned_note(self.vault, &journal, bytes)?;
            git_add_path(self.vault, self.child_env, &journal)?;
        }
        let saved = self.set_marked_aside(saved)?;
        if !saved.is_empty() {
            self.undo(&saved)?;
            return Ok(None);
        }

        let mut staged = BTreeMap::new();
        for ((path, side), copy) in &plan.copies {
            let blob = self.blob_at(path, *side).ok_or_else(|| {
                CycleError::fatal(format!("lost the {path} version to copy"))
            })?;
            let bytes = self.blobs.get(blob)?;
            if !self.vault.join(copy).exists() {
                write_copy_at(self.vault, copy, &bytes)?;
            }
            git_add_path(self.vault, self.child_env, copy)?;
        }
        for (path, outcome) in &plan.outcomes {
            if *path == own {
                continue;
            }
            let relative = Path::new(path);
            match outcome {
                Outcome::Note(text) => {
                    write_planned_note(self.vault, relative, text.as_bytes())?;
                }
                Outcome::Record(bytes) => {
                    write_planned_note(self.vault, relative, bytes)?;
                }
                Outcome::Gone => {
                    git_success_os(
                        self.vault,
                        self.child_env,
                        &["rm", "-q", "-f", "--ignore-unmatch", "--"]
                            .map(OsStr::new),
                        relative,
                    )?;
                    staged.insert(path.clone(), None);
                    continue;
                }
                Outcome::Keep(side, _) => {
                    let version = match side {
                        Side::Local => "--ours",
                        Side::Remote => "--theirs",
                    };
                    git_success_os(
                        self.vault,
                        self.child_env,
                        &["checkout", version, "--"].map(OsStr::new),
                        relative,
                    )?;
                }
            }
            git_add_path(self.vault, self.child_env, relative)?;
            staged.insert(path.clone(), self.result_blob(plan, path)?);
        }
        let report = self.report(plan);
        if !plan.events.is_empty() {
            conflict_journal::append(self.vault, &self.host, &plan.events)
                .map_err(|error| {
                    CycleError::fatal(format!(
                        "failed to write the conflict journal: {error}"
                    ))
                })?;
            git_add_path(self.vault, self.child_env, &journal)?;
        }
        if !report.log.is_empty() {
            let log = Path::new(CONFLICT_LOG);
            append_conflict_log(self.vault, log, &report.log)?;
            git_add_path(self.vault, self.child_env, log)?;
        }

        // Anything other than the planned bytes was saved after the check
        // above, over the old text or over the merged one.
        let index = staged_blobs(self.vault, self.child_env)?;
        let mut replaced = staged
            .into_iter()
            .filter(|(path, blob)| index.get(path) != blob.as_ref())
            .map(|(path, _)| path)
            .collect::<BTreeSet<_>>();
        replaced.extend(self.saved_notes(&replaced)?);
        if !replaced.is_empty() {
            self.undo(&replaced)?;
            return Ok(None);
        }
        Ok(Some(report))
    }

    fn report(&self, plan: &Plan) -> Report {
        let mut report = Report {
            log: Vec::new(),
            warnings: Vec::new(),
            merged: Vec::new(),
            copies: plan
                .copies
                .values()
                .map(|copy| display_path(copy))
                .collect(),
        };
        let ts = &self.timestamp;
        let copy_of = |path: &str, side: Side| {
            let blob = self.kept_blob(path, side)?;
            let source = self.path_of(&blob, side, path);
            plan.copies
                .get(&(source, side))
                .map(|copy| display_path(copy))
        };
        for (path, outcome) in &plan.outcomes {
            if is_sync_file(path) && !matches!(outcome, Outcome::Keep(..)) {
                continue;
            }
            let events = plan
                .events
                .iter()
                .filter(|event| event.record.path == *path)
                .count();
            match outcome {
                Outcome::Record(_) | Outcome::Gone => {}
                Outcome::Note(_) if events == 0 => {
                    report.merged.push(path.clone());
                    report.log.push(format!(
                        "- {ts} {path} merged by block; nothing set aside"
                    ));
                    report.warnings.push(format!(
                        "merged {path} by block; nothing set aside"
                    ));
                }
                Outcome::Note(_) => report.warnings.push(format!(
                    "merged {path} by block; set aside {events} change(s), listed in {CONFLICT_LOG}"
                )),
                Outcome::Keep(kept, reason) => {
                    let (kept, other) = (*kept, kept.across());
                    let Some(copy) = copy_of(path, other) else {
                        report.log.push(format!(
                            "- {ts} {path} kept {} file after delete/modify conflict",
                            label(kept)
                        ));
                        report.warnings.push(format!(
                            "kept {} file for delete/modify conflict at {path}",
                            label(kept)
                        ));
                        continue;
                    };
                    let kind = conflict_kind(&StatusEntry {
                        code: plan.codes.get(path).cloned().unwrap_or_default(),
                        path: PathBuf::from(path),
                    });
                    report.log.push(format!("- {ts} {path} -> {copy} ({kind})"));
                    let reason = reason
                        .as_ref()
                        .map(|reason| format!(" (not merged by block: {reason})"))
                        .unwrap_or_default();
                    report.warnings.push(format!(
                        "resolved {path} with {} version; quarantined {} copy at {copy}{reason}",
                        label(kept),
                        label(other)
                    ));
                }
            }
        }
        for event in &plan.events {
            let record = &event.record;
            let id = record
                .block_id
                .as_ref()
                .map(|id| format!(" ^{id}"))
                .unwrap_or_default();
            let what = match record.change {
                Change::Edit => "edit of",
                Change::Move => "move of",
                Change::Deletion => "deletion of",
                Change::Addition => "addition of",
                Change::Missing => "task",
                Change::File => "version of",
                Change::FileDeletion => "deletion of file",
            };
            let moved = record
                .moved_to
                .as_ref()
                .map(|to| format!(" (task moved to {})", to.path))
                .unwrap_or_default();
            let copy = record
                .copy
                .as_ref()
                .map(|copy| format!(" -> {copy}"))
                .unwrap_or_default();
            report.log.push(format!(
                "- {ts} {} set aside {} {what} \"{}\"{id}{moved}{copy} [{}]",
                record.path,
                label(record.from),
                record.title,
                event.id
            ));
        }
        report
    }

    /// Notes of this merge whose text on disk is not what Git or this merge
    /// put there. `known` paths are already accounted for.
    fn saved_notes(
        &self,
        known: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, CycleError> {
        let touched = self.touched()?;
        let unmerged = unmerged_stages(self.vault, self.child_env)?;
        let mut saved = BTreeSet::new();
        for path in name_list(
            self.vault,
            self.child_env,
            &["diff", "--no-ext-diff", "--name-only", "-z"],
        )? {
            if known.contains(&path) || !touched.contains(&path) {
                continue;
            }
            // An unmerged path always differs from the index, so it is
            // compared with everything Git can have written there.
            if unmerged.contains_key(Path::new(&path)) {
                let full = self.vault.join(&path);
                let Ok(bytes) = fs::read(&full) else {
                    continue;
                };
                if full.is_symlink()
                    || records::is_from_git(
                        self.vault,
                        self.child_env,
                        &path,
                        &bytes,
                    )?
                {
                    continue;
                }
            }
            saved.insert(path);
        }
        Ok(saved)
    }

    /// Everything the merge changes relative to the local commit.
    fn touched(&self) -> Result<BTreeSet<String>, CycleError> {
        name_list(
            self.vault,
            self.child_env,
            &["diff", "--cached", "--name-only", "-z", "HEAD"],
        )
        .map(|paths| paths.into_iter().collect())
    }

    /// Someone typed into a note that was showing Git's conflict markers.
    /// Merging that text again would spread the markers, so it is set aside
    /// and the merge goes on. Returns the notes that were saved as usual.
    fn set_marked_aside(
        &self,
        mut saved: BTreeSet<String>,
    ) -> Result<BTreeSet<String>, CycleError> {
        for path in saved.clone() {
            let Ok(bytes) = fs::read(self.vault.join(&path)) else {
                continue;
            };
            let has = |marker: &[u8]| {
                bytes
                    .split(|byte| *byte == b'\n')
                    .any(|line| line.starts_with(marker))
            };
            if !self.stages.contains_key(Path::new(&path))
                || !has(b"<<<<<<< ")
                || !has(b">>>>>>> ")
            {
                continue;
            }
            let mut rescue = records::Rescue::new(self.vault, self.child_env)?;
            let copy = rescue.interrupted(
                Path::new(&path),
                &bytes,
                &self.timestamp,
            )?;
            for record in rescue.journal().iter().chain([&copy]) {
                git_add_path(self.vault, self.child_env, record)?;
            }
            warn(
                self.styler,
                &format!(
                    "{path} was saved while it showed conflict markers; that text is at {}",
                    display_path(&copy)
                ),
            );
            saved.remove(&path);
        }
        Ok(saved)
    }

    /// Take the merge back and leave the `saved` notes as they are on disk.
    /// Until the last command the merge is still open, so a crash on the way
    /// is recovered like any interrupted merge.
    fn undo(&self, saved: &BTreeSet<String>) -> Result<(), CycleError> {
        records::stash_journal(self.vault, self.child_env)?;
        let mut touched = self.touched()?;
        touched.extend(saved.iter().cloned());
        touched.extend(
            unmerged_stages(self.vault, self.child_env)?
                .keys()
                .map(|path| display_path(path)),
        );
        let ours = tree_blobs(self.vault, self.child_env, "HEAD")?;
        let pick = |is_saved: bool, is_ours: bool| {
            touched
                .iter()
                .filter(|path| {
                    saved.contains(*path) == is_saved
                        && ours.contains_key(*path) == is_ours
                })
                .collect::<Vec<_>>()
        };
        for (args, paths) in [
            (&["checkout", "-q", "HEAD", "--"][..], pick(false, true)),
            (
                &["rm", "-q", "-f", "--ignore-unmatch", "--"][..],
                pick(false, false),
            ),
            (&["reset", "-q", "HEAD", "--"][..], pick(true, true)),
            (
                &["rm", "-q", "--cached", "--ignore-unmatch", "--"][..],
                pick(true, false),
            ),
        ] {
            for paths in paths.chunks(PATH_CHUNK) {
                let output =
                    ob::git_command_literal(self.vault, self.child_env)
                        .args(args)
                        .args(paths)
                        .output()
                        .map_err(|error| {
                            CycleError::fatal(format!(
                                "failed to run git: {error}"
                            ))
                        })?;
                if !output.status.success() {
                    return Err(CycleError::from_output("git", output));
                }
            }
        }
        records::abort(self.vault, self.child_env, "merge")
    }
}

/// Copies and records sync writes itself. A conflict in one of them is never
/// a conflict to report.
fn is_sync_file(path: &str) -> bool {
    Path::new(path).starts_with(CONFLICTS_DIR)
}

/// Blob contents, read once.
pub(super) struct Blobs<'a> {
    vault: &'a Path,
    child_env: &'a ChildEnv,
    known: RefCell<HashMap<String, Rc<Vec<u8>>>>,
}

impl<'a> Blobs<'a> {
    pub(super) fn new(vault: &'a Path, child_env: &'a ChildEnv) -> Self {
        Self {
            vault,
            child_env,
            known: RefCell::default(),
        }
    }

    fn get(&self, blob: &str) -> Result<Rc<Vec<u8>>, CycleError> {
        if let Some(bytes) = self.known.borrow().get(blob) {
            return Ok(Rc::clone(bytes));
        }
        let bytes = Rc::new(git_cat_file(self.vault, self.child_env, blob)?);
        self.known
            .borrow_mut()
            .insert(blob.to_string(), Rc::clone(&bytes));
        Ok(bytes)
    }

    pub(super) fn text(&self, blob: &str) -> Result<String, CycleError> {
        Ok(String::from_utf8_lossy(&self.get(blob)?).into_owned())
    }

    /// Read many blobs with one Git process.
    pub(super) fn load(
        &self,
        blobs: impl Iterator<Item = String>,
    ) -> Result<(), CycleError> {
        let wanted = blobs
            .filter(|blob| !self.known.borrow().contains_key(blob))
            .collect::<BTreeSet<_>>();
        if wanted.is_empty() {
            return Ok(());
        }
        let failed = |error: &dyn std::fmt::Display| {
            CycleError::fatal(format!("git cat-file --batch failed: {error}"))
        };
        let mut child = ob::git_command(self.vault, self.child_env)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| failed(&error))?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let request = wanted
            .iter()
            .map(|blob| format!("{blob}\n"))
            .collect::<String>();
        // Git answers while it is still being asked.
        let writer = thread::spawn(move || stdin.write_all(request.as_bytes()));
        let mut answers =
            BufReader::new(child.stdout.take().expect("stdout is piped"));
        let mut known = self.known.borrow_mut();
        for blob in wanted {
            let mut header = String::new();
            answers
                .read_line(&mut header)
                .map_err(|error| failed(&error))?;
            let size = header
                .trim_end()
                .strip_prefix(&format!("{blob} blob "))
                .and_then(|size| size.parse::<usize>().ok())
                .ok_or_else(|| failed(&header.trim_end()))?;
            // Each answer ends with a newline of its own.
            let mut bytes = vec![0; size + 1];
            answers
                .read_exact(&mut bytes)
                .map_err(|error| failed(&error))?;
            bytes.pop();
            known.insert(blob, Rc::new(bytes));
        }
        drop(answers);
        let _ = writer.join();
        child.wait().map_err(|error| failed(&error))?;
        Ok(())
    }
}

fn name_list(
    vault: &Path,
    child_env: &ChildEnv,
    args: &[&str],
) -> Result<Vec<String>, CycleError> {
    let output = ob::git_command(vault, child_env)
        .args(args)
        .output()
        .map_err(|error| {
            CycleError::fatal(format!("failed to run git: {error}"))
        })?;
    if !output.status.success() {
        return Err(CycleError::from_output("git", output));
    }
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect())
}

/// The path and blob of each row of `git ls-tree` or `git ls-files -s`, whose
/// metadata holds the blob as word `blob_at`.
fn listed_blobs(
    vault: &Path,
    child_env: &ChildEnv,
    args: &[&str],
    blob_at: usize,
) -> Result<BTreeMap<String, String>, CycleError> {
    let mut blobs = BTreeMap::new();
    for row in name_list(vault, child_env, args)? {
        let Some((words, path)) = row.split_once('\t') else {
            return Err(CycleError::fatal(format!(
                "malformed output of git {}",
                args[0]
            )));
        };
        let words = words.split_whitespace().collect::<Vec<_>>();
        // The third word of an index row is its stage, zero when settled.
        if blob_at == 1 && words.get(2) != Some(&"0") {
            continue;
        }
        if let Some(blob) = words.get(blob_at) {
            blobs.insert(path.to_string(), (*blob).to_string());
        }
    }
    Ok(blobs)
}

fn staged_blobs(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<BTreeMap<String, String>, CycleError> {
    listed_blobs(vault, child_env, &["ls-files", "-s", "-z"], 1)
}

fn tree_blobs(
    vault: &Path,
    child_env: &ChildEnv,
    tree: &str,
) -> Result<BTreeMap<String, String>, CycleError> {
    listed_blobs(vault, child_env, &["ls-tree", "-r", "-z", tree], 2)
}

pub(super) fn changed_blobs(
    vault: &Path,
    child_env: &ChildEnv,
    base: &str,
    side: &str,
) -> Result<Changes, CycleError> {
    let rows = name_list(
        vault,
        child_env,
        &["diff-tree", "-r", "-z", "--no-renames", "--raw", base, side],
    )?;
    let blob = |id: &str| {
        (!id.bytes().all(|byte| byte == b'0')).then(|| id.to_string())
    };
    rows.chunks(2)
        .map(|row| {
            let [meta, path] = row else { return None };
            let words = meta.split_whitespace().collect::<Vec<_>>();
            Some((path.clone(), (blob(words.get(2)?), blob(words.get(3)?))))
        })
        .collect::<Option<Changes>>()
        .ok_or_else(|| CycleError::fatal("malformed git diff-tree output"))
}
