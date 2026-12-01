//! Transactional CLI for capture-equivalent task relation gestures.

use std::{
    ffi::OsString,
    iter,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use clap::{Arg, ArgAction, Command as ClapCommand};
use serde_json::{json, Value};

use crate::native::{
    capture::{
        prepare_relation_gesture, PreparedRelationGesture,
        RelationGestureError, RelationGestureRequest,
    },
    collect_done::link_repair_markdown_files,
    env as bob_env,
    style::Styler,
    task_command_shell::{self, TaskCommandShell},
    task_status_hooks_write::{
        apply_plan, ApplyOutcome, ApplySession, ReasonCode,
    },
};

const COMMAND_NAME: &str = "bob task relate";
const TOOL_NAME: &str = "task-relate";
const DEFAULT_RETRY_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Human,
    Json,
}

struct Report {
    vault: PathBuf,
    format: Format,
    dry_run: bool,
    offline: bool,
    sources: Vec<String>,
    target: String,
    label: Option<String>,
    prepared: Option<PreparedRelationGesture>,
    applied: Vec<String>,
    deferred: Vec<String>,
    recovery: Option<String>,
    commit: Option<task_command_shell::CommitResult>,
    pre_sync: Option<Value>,
    post_sync: Option<Value>,
    mode: &'static str,
    error: Option<ReportError>,
}

struct ReportError {
    stage: String,
    code: String,
    message: String,
    details: Option<Value>,
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Relate source tasks to a target task")
        .long_about("Add or relabel task relations with the same planner and configured effects as bob capture. A live run uses the task maintenance lock, guarded writes, one scoped commit, and vault sync; --dry-run prints the same relation plan without changing the vault.")
        .after_help("Examples:\n  bob task relate -t db:upgrade inbox:bench\n                                 Link Bench task to Upgrade Postgres\n  bob task relate -l \\\"starts after\\\" -t work:launch work:research\n                                 Add a configured successor relation\n  bob task relate -d -f json -t db:upgrade inbox:bench\n                                 Preview the relation as JSON\n\nA task locator is note:block-id or [[note#^block-id]].")
        .disable_help_flag(true)
        .arg(Arg::new("dry-run").long("dry-run").short('d').action(ArgAction::SetTrue).help("Plan and print only; never lock, sync, create, or write"))
        .arg(Arg::new("format").long("format").short('f').value_name("FORMAT").value_parser(["human", "json"]).default_value("human").help("Output format: human or json"))
        .arg(Arg::new("help").long("help").short('h').action(ArgAction::Help).help("Show help"))
        .arg(Arg::new("label").long("label").short('l').value_name("LABEL").help("Relation label; omit for a plain link"))
        .arg(Arg::new("offline").long("offline").short('o').action(ArgAction::SetTrue).help("Skip both sync cycles; commit locally without pushing"))
        .arg(Arg::new("pull-in").long("pull-in").short('p').value_name("PICKS").help("all, none, or a comma list of offer numbers and keys"))
        .arg(Arg::new("retry-timeout").long("retry-timeout").short('r').value_name("SECONDS").value_parser(clap::value_parser!(u64)).default_value("60").help("Lock wait and re-plan budget after concurrent edits; 0 fails fast"))
        .arg(Arg::new("to").long("to").short('t').value_name("TASK").required(true).help("Target task locator"))
        .arg(Arg::new("sources").value_name("SOURCE").required(true).num_args(1..).help("Source task locators in authored order"))
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    let format = if matches.get_one::<String>("format").map(String::as_str)
        == Some("json")
    {
        Format::Json
    } else {
        Format::Human
    };
    let dry_run = matches.get_flag("dry-run");
    let offline = matches.get_flag("offline");
    let retry = matches
        .get_one::<u64>("retry-timeout")
        .copied()
        .unwrap_or(DEFAULT_RETRY_TIMEOUT_SECS);
    let target = matches.get_one::<String>("to").cloned().unwrap_or_default();
    let sources = matches
        .get_many::<String>("sources")
        .map(|values| values.cloned().collect())
        .unwrap_or_default();
    let label = matches.get_one::<String>("label").cloned();
    let pull_in = matches.get_one::<String>("pull-in").cloned();
    let mut report = Report {
        vault: bob_env::bob_dir(),
        format,
        dry_run,
        offline,
        sources,
        target,
        label,
        prepared: None,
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
    };

    if report.dry_run {
        match prepare(&report, pull_in.as_deref(), true) {
            Ok(prepared) => report.prepared = Some(prepared),
            Err(error) => report.error = Some(plan_error(error)),
        }
        print_report(&report);
        return i32::from(report.error.is_some());
    }

    execute_live(&mut report, pull_in.as_deref(), retry)
}

fn prepare(
    report: &Report,
    pull_in: Option<&str>,
    preview: bool,
) -> Result<PreparedRelationGesture, RelationGestureError> {
    prepare_relation_gesture(RelationGestureRequest {
        vault: &report.vault,
        sources: &report.sources,
        target: &report.target,
        label: report.label.as_deref(),
        preview,
        pull_in,
    })
}

fn execute_live(report: &mut Report, pull_in: Option<&str>, retry: u64) -> i32 {
    let shell = match TaskCommandShell::start(
        &report.vault,
        Duration::from_secs(retry),
        report.offline,
        report.format == Format::Json,
    ) {
        Ok(shell) => shell,
        Err(message) => {
            report.error = Some(ReportError {
                stage: "lock".into(),
                code: "maintenance_lock".into(),
                message,
                details: None,
            });
            print_report(report);
            return 1;
        }
    };
    if let Some(warning) = &shell.warning {
        eprintln!("warning: {warning}");
        report.mode = "not_a_worktree";
    }
    if let Some(cycle) = &shell.pre_sync {
        report.pre_sync = Some(json!({
            "ok": cycle.ok,
            "files_committed": cycle.files_committed,
            "error": cycle.error,
        }));
        if !cycle.ok {
            report.error = Some(ReportError {
                stage: "pre_sync".into(),
                code: "vault_sync_failed".into(),
                message: cycle
                    .error
                    .clone()
                    .unwrap_or_else(|| "pre-sync failed".into()),
                details: None,
            });
            print_report(report);
            return 1;
        }
    }

    let timeout = Duration::from_secs(retry);
    let started = Instant::now();
    let mut applied_paths = Vec::new();
    let mut partial = false;
    loop {
        let prepared = match prepare(report, pull_in, false) {
            Ok(prepared) => prepared,
            Err(error)
                if error.is_retryable() && started.elapsed() < timeout =>
            {
                continue
            }
            Err(error) => {
                report.error = Some(plan_error(error));
                break;
            }
        };
        if prepared.write_plan.outputs.is_empty() {
            report.prepared = Some(prepared);
            break;
        }
        let write_plan = prepared.write_plan.clone();
        report.prepared = Some(prepared);
        let rescan_root = report.vault.clone();
        let mut session = ApplySession::production(Box::new(move || {
            link_repair_markdown_files(&rescan_root)
        }));
        session.tool = TOOL_NAME;
        match apply_plan(&write_plan, &session) {
            Ok(ApplyOutcome::NoOp) => break,
            Ok(ApplyOutcome::Applied {
                applied_files,
                recovery_directory,
            }) => {
                applied_paths = applied_files;
                report.recovery =
                    Some(recovery_directory.display().to_string());
                break;
            }
            Err(error) => {
                let retryable = matches!(
                    error.reason,
                    ReasonCode::VaultChanged
                        | ReasonCode::QuietPeriod
                        | ReasonCode::UnstableRead
                ) && error.applied_files.is_empty();
                if retryable && started.elapsed() < timeout {
                    report.prepared = None;
                    continue;
                }
                applied_paths = error.applied_files;
                report.applied = display_paths(&report.vault, &applied_paths);
                report.deferred =
                    display_paths(&report.vault, &error.deferred_files);
                report.recovery = error
                    .recovery_directory
                    .map(|path| path.display().to_string());
                let partial_apply = !applied_paths.is_empty();
                partial = partial_apply;
                report.error = Some(ReportError {
                    stage: "apply".into(),
                    code: if partial_apply {
                        "partial_write"
                    } else {
                        "guarded_write_failed"
                    }
                    .into(),
                    message: error.message,
                    details: None,
                });
                break;
            }
        }
    }

    report.applied = display_paths(&report.vault, &applied_paths);
    if !applied_paths.is_empty() && shell.worktree {
        let subject = report
            .prepared
            .as_ref()
            .map(|prepared| {
                relation_subject(
                    prepared,
                    &report.sources,
                    report.label.as_deref(),
                )
            })
            .unwrap_or_else(|| "bob task relate".into());
        match shell.commit(&report.vault, &applied_paths, &subject) {
            Ok(commit) => report.commit = commit,
            Err(message) => {
                report.error = Some(ReportError {
                    stage: "commit".into(),
                    code: "git_commit_failed".into(),
                    message,
                    details: None,
                });
            }
        }
    }
    if shell.worktree && !report.offline && (report.error.is_none() || partial)
    {
        let cycle = shell.post_sync();
        report.post_sync = Some(json!({
            "ok": cycle.ok,
            "pushed": cycle.pushed,
            "conflicts": cycle.conflicts,
            "error": cycle.error,
        }));
        if !cycle.ok && report.error.is_none() {
            report.error = Some(ReportError {
                stage: "post_sync".into(),
                code: "vault_sync_failed".into(),
                message: cycle
                    .error
                    .unwrap_or_else(|| "post-sync failed".into()),
                details: None,
            });
        }
    }
    print_report(report);
    i32::from(report.error.is_some())
}

fn plan_error(error: RelationGestureError) -> ReportError {
    let details = error.extra().cloned().map(Value::Object);
    ReportError {
        stage: "plan".into(),
        code: error.code().unwrap_or("relate_plan_failed").into(),
        message: error.message().to_string(),
        details,
    }
}

fn relation_subject(
    prepared: &PreparedRelationGesture,
    sources: &[String],
    requested_label: Option<&str>,
) -> String {
    let first = prepared.relation_updates.first();
    let source = first
        .and_then(|row| row.get("source"))
        .and_then(|endpoint| endpoint.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| {
            sources.first().map(String::as_str).unwrap_or("source")
        });
    let target = first
        .and_then(|row| row.get("target"))
        .and_then(|endpoint| endpoint.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("target");
    let label = first
        .and_then(|row| row.get("label"))
        .and_then(Value::as_str)
        .or(requested_label)
        .unwrap_or("links to");
    let extra = sources.len().saturating_sub(1);
    let suffix = if extra == 0 {
        String::new()
    } else {
        format!(" +{extra}")
    };
    format!("bob task relate: “{source}” {label} “{target}”{suffix}")
}

fn display_paths(vault: &Path, paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| {
            path.strip_prefix(vault)
                .unwrap_or(path)
                .display()
                .to_string()
        })
        .collect()
}

fn print_clap_error(error: clap::Error) -> i32 {
    let code = error.exit_code();
    let _ = error.print();
    code
}

fn print_report(report: &Report) {
    if report.format == Format::Json {
        println!("{}", json_document(report));
        return;
    }
    let styler = Styler::detect();
    if let Some(prepared) = &report.prepared {
        let verb = if report.dry_run {
            "Would relate"
        } else {
            "Related"
        };
        println!(
            "{}",
            styler.bold(&format!(
                "⛓ {verb} {} {} to {}",
                report.sources.len(),
                if report.sources.len() == 1 {
                    "task"
                } else {
                    "tasks"
                },
                report.target
            ))
        );
        if !prepared.human.is_empty() {
            println!("{}", prepared.human);
        }
        for warning in &prepared.warnings {
            if let Some(message) =
                warning.get("message").and_then(Value::as_str)
            {
                println!("  ⚠ {message}");
            }
        }
    }
    if let Some(commit) = &report.commit {
        let sha = commit.sha.as_deref().unwrap_or("no changes");
        println!(
            "  {} Committed {}  {}",
            styler.green("✓"),
            sha,
            commit.subject
        );
    }
    if !report.applied.is_empty() {
        println!(
            "  Applied {} file(s): {}",
            report.applied.len(),
            report.applied.join(", ")
        );
    }
    if let Some(error) = &report.error {
        eprintln!("{} {}: {}", styler.red("✗"), error.stage, error.message);
    }
}

fn json_document(report: &Report) -> Value {
    let empty = Vec::<Value>::new();
    let prepared = report.prepared.as_ref();
    let error = report.error.as_ref().map(|error| {
        let mut value = json!({
            "stage": error.stage,
            "code": error.code,
            "message": error.message,
        });
        if let Some(details) = &error.details {
            value["details"] = details.clone();
        }
        value
    });
    json!({
        "schema_version": 1,
        "ok": report.error.is_none(),
        "mode": report.mode,
        "dry_run": report.dry_run,
        "relation_updates": prepared.map(|plan| &plan.relation_updates).unwrap_or(&empty),
        "relation_cancels": prepared.map(|plan| &plan.relation_cancels).unwrap_or(&empty),
        "relation_completes": prepared.map(|plan| &plan.relation_completes).unwrap_or(&empty),
        "merges": prepared.map(|plan| &plan.merges).unwrap_or(&empty),
        "pull_in": prepared.map(|plan| &plan.pull_in).cloned().unwrap_or(Value::Null),
        "warnings": prepared.map(|plan| &plan.warnings).unwrap_or(&empty),
        "commit": report.commit.as_ref().map(|commit| json!({
            "sha": commit.sha,
            "subject": commit.subject,
            "paths": commit.paths.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
        })),
        "pre_sync": report.pre_sync,
        "post_sync": report.post_sync,
        "applied": report.applied,
        "deferred": report.deferred,
        "recovery": report.recovery,
        "error": error,
    })
}
