//! Transactional CLI shared by task relate and task close-after.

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
        prepare_close_after, prepare_relation_gesture, PreparedRelationGesture,
        RelationGestureError, RelationGestureRequest,
    },
    collect_done::link_repair_markdown_files,
    env as bob_env,
    style::Styler,
    task_command_shell::{self, TaskCommandShell},
    task_status_hooks_write::{
        apply_plan, ApplyOutcome, ApplySession, PlannedWrite, ReasonCode,
        WritePlan,
    },
};

const COMMAND_NAME: &str = "bob task relate";
const CLOSE_AFTER: &str = "bob task close-after";
const TOOL_NAME: &str = "task-relate";
const DEFAULT_RETRY_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Human,
    Json,
}

enum Action {
    Relate {
        target: String,
        label: Option<String>,
    },
    CloseAfter,
}

struct Prepared {
    fields: Value,
    warnings: Vec<Value>,
    human: String,
    subject: String,
    cancels_project: bool,
    changed_paths: Vec<PathBuf>,
    write_plan: WritePlan,
}

struct Report {
    vault: PathBuf,
    format: Format,
    dry_run: bool,
    offline: bool,
    sources: Vec<String>,
    action: Action,
    prepared: Option<Prepared>,
    applied: Vec<String>,
    deferred: Vec<String>,
    recovery: Option<String>,
    commit: Option<task_command_shell::CommitResult>,
    pre_sync: Option<Value>,
    post_sync: Option<Value>,
    project_cascades: Vec<Value>,
    project_settle_warning: Option<String>,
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
    command(true)
}

pub(crate) fn close_after_cli() -> ClapCommand {
    command(false)
}

fn command(relate: bool) -> ClapCommand {
    let command = if relate {
        ClapCommand::new(COMMAND_NAME)
        .about("Relate source tasks to a target task")
        .long_about("Add or relabel task relations with the same planner and configured effects as bob capture. A live run uses the task maintenance lock, guarded writes, one scoped commit, and vault sync; --dry-run prints the same relation plan without changing the vault.")
        .after_help("Examples:\n  bob task relate -t db:upgrade inbox:bench\n                                 Link Bench task to Upgrade Postgres\n  bob task relate -l \"starts after\" -t work:launch work:research\n                                 Add a configured successor relation\n  bob task relate -d -f json -t db:upgrade inbox:bench\n                                 Preview the relation as JSON\n\nA task locator is note:block-id or [[note#^block-id]].")
    } else {
        ClapCommand::new(CLOSE_AFTER)
            .about("Finish tasks waiting on completed tasks")
            .long_about("Finish tasks whose close-after links are now satisfied. Supply the tasks you finished. Bob follows replacements, reports what stays open and leaves the supplied tasks unchanged. Preview an open task with --dry-run to see what finishing it would close.")
            .after_help("Examples:\n  bob task close-after work:ship             Repair a missed close\n  bob task close-after -d -f json work:ship  Preview the waiting tasks\n  bob task close-after -o work:a work:b      Commit locally for two finishes\n\nUse note:block-id or [[note#^block-id]]. Set relations.close_after_labels to enable this rule.")
    };
    let mut command = command
        .disable_help_flag(true)
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .short('d')
                .action(ArgAction::SetTrue)
                .help(
                    "Plan and print only; never lock, sync, create, or write",
                ),
        )
        .arg(
            Arg::new("format")
                .long("format")
                .short('f')
                .value_name("FORMAT")
                .value_parser(["human", "json"])
                .default_value("human")
                .help("Output format: human or json"),
        )
        .arg(
            Arg::new("help")
                .long("help")
                .short('h')
                .action(ArgAction::Help)
                .help("Show help"),
        );
    if relate {
        command = command.arg(
            Arg::new("label")
                .long("label")
                .short('l')
                .value_name("LABEL")
                .help("Relation label; omit for a plain link"),
        );
    }
    command = command.arg(
        Arg::new("offline")
            .long("offline")
            .short('o')
            .action(ArgAction::SetTrue)
            .help("Skip both sync cycles; commit locally without pushing"),
    );
    if relate {
        command = command.arg(
            Arg::new("pull-in")
                .long("pull-in")
                .short('p')
                .value_name("PICKS")
                .help("all, none, or a comma list of offer numbers and keys"),
        );
    }
    command = command
        .arg(Arg::new("retry-timeout").long("retry-timeout").short('r').value_name("SECONDS").value_parser(clap::value_parser!(u64)).default_value("60").help("Lock wait and re-plan budget after concurrent edits; 0 fails fast"));
    if relate {
        command
            .arg(
                Arg::new("to")
                    .long("to")
                    .short('t')
                    .value_name("TASK")
                    .required(true)
                    .help("Target task locator"),
            )
            .arg(
                Arg::new("sources")
                    .value_name("SOURCE")
                    .required(true)
                    .num_args(1..)
                    .help("Source task locators in authored order"),
            )
    } else {
        command.arg(
            Arg::new("tasks")
                .value_name("TASK")
                .required(true)
                .num_args(1..)
                .help("Finished task locators, or open tasks with --dry-run"),
        )
    }
}

pub(crate) fn run_close_after(args: Vec<OsString>) -> i32 {
    run_command(args, close_after_cli())
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    run_command(args, build_cli())
}

fn run_command(args: Vec<OsString>, mut command: ClapCommand) -> i32 {
    let name = command.get_name().to_owned();
    let relate = name == COMMAND_NAME;
    let matches = match command
        .try_get_matches_from_mut(iter::once(OsString::from(name)).chain(args))
    {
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
    let (action, pull_in) = if relate {
        (
            Action::Relate {
                target: matches
                    .get_one::<String>("to")
                    .cloned()
                    .unwrap_or_default(),
                label: matches.get_one::<String>("label").cloned(),
            },
            matches.get_one::<String>("pull-in").cloned(),
        )
    } else {
        (Action::CloseAfter, None)
    };
    let sources = matches
        .get_many::<String>(if relate { "sources" } else { "tasks" })
        .map(|values| values.cloned().collect())
        .unwrap_or_default();
    let mut report = Report {
        vault: bob_env::bob_dir(),
        format,
        dry_run,
        offline,
        sources,
        action,
        prepared: None,
        applied: Vec::new(),
        deferred: Vec::new(),
        recovery: None,
        commit: None,
        pre_sync: None,
        post_sync: None,
        project_cascades: Vec::new(),
        project_settle_warning: None,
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
            Ok(prepared) => {
                if let Err(error) = crate::native::task_status_hooks_write::refuse_agent_requests(&prepared.write_plan) {
                    report.error = Some(ReportError {
                        stage: "plan".into(),
                        code: error.reason.as_str().into(),
                        message: error.message,
                        details: None,
                    });
                } else {
                    report.prepared = Some(prepared);
                }
            }
            Err(error) => {
                report.error = Some(plan_error(&report.action, error))
            }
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
) -> Result<Prepared, RelationGestureError> {
    let Action::Relate { target, label } = &report.action else {
        let change =
            prepare_close_after(&report.vault, &report.sources, preview)?;
        let mut fields = json!(change.plan);
        fields["tasks"] = json!(change.tasks);
        if preview && let Some(message) = change.plan.accept_message() {
            fields["accept_message"] = json!(message);
        }
        let human = if change.plan.message.is_empty() {
            "No waiting tasks to finish.".to_string()
        } else if preview {
            format!("Preview · {}", change.plan.message)
        } else {
            change.plan.message
        };
        return Ok(Prepared {
            fields,
            human,
            subject: format!("{CLOSE_AFTER}: {}", report.sources.join(", ")),
            warnings: change.warnings.into_iter().map(Value::String).collect(),
            cancels_project: false,
            changed_paths: change
                .write_plan
                .outputs
                .iter()
                .map(|file| file.path.clone())
                .collect(),
            write_plan: change.write_plan,
        });
    };
    let change = prepare_relation_gesture(RelationGestureRequest {
        vault: &report.vault,
        sources: &report.sources,
        target,
        label: label.as_deref(),
        preview,
        pull_in,
    })?;
    let mut fields = json!({
        "relation_updates": change.relation_updates,
        "relation_cancels": change.relation_cancels,
        "relation_completes": change.relation_completes,
        "merges": change.merges,
        "pull_in": change.pull_in,
    });
    if let Some(value) = &change.question_close {
        fields["question_close"] = value.clone();
    }
    if let Some(value) = &change.close_after {
        fields["close_after"] = value.clone();
    }
    if !change.agent_starts.is_empty() {
        fields["agent_starts"] = json!(change.agent_starts);
    }
    Ok(Prepared {
        fields,
        subject: relation_subject(&change, &report.sources, label.as_deref()),
        cancels_project: change.relation_cancels.iter().any(|cancel| {
            cancel.pointer("/source/block_id").and_then(Value::as_str)
                == Some("prj")
        }),
        human: change.human,
        warnings: change.warnings,
        changed_paths: change.changed_paths,
        write_plan: change.write_plan,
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
    let tool = match report.action {
        Action::Relate { .. } => TOOL_NAME,
        Action::CloseAfter => "task-close-after",
    };
    let mut session_factory = |vault: &Path| {
        let rescan_root = vault.to_path_buf();
        let mut session = ApplySession::production(Box::new(move || {
            link_repair_markdown_files(&rescan_root)
        }));
        session.tool = tool;
        session
    };
    let (applied_paths, partial) =
        plan_and_apply(report, pull_in, timeout, &mut session_factory);

    report.applied = display_paths(&report.vault, &applied_paths);
    if !applied_paths.is_empty() && shell.worktree {
        let subject = &report.prepared.as_ref().expect("applied plan").subject;
        match shell.commit(&report.vault, &applied_paths, subject) {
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
    let cancels_project = report
        .prepared
        .as_ref()
        .is_some_and(|prepared| prepared.cancels_project);
    if !applied_paths.is_empty() && cancels_project {
        let settled = crate::native::projects::sync_engine::settle_lifecycles(
            &report.vault,
            &shell.child_env,
        );
        report.project_cascades =
            crate::native::projects::sync_engine::project_cascades(&settled);
        if !settled.ok() {
            report.project_settle_warning = Some(
                "project cancellation was saved but lifecycle settling did not finish; run bob projects sync".into(),
            );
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

fn plan_and_apply(
    report: &mut Report,
    pull_in: Option<&str>,
    timeout: Duration,
    session_factory: &mut impl FnMut(&Path) -> ApplySession,
) -> (Vec<PathBuf>, bool) {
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
                report.error = Some(plan_error(&report.action, error));
                break;
            }
        };
        if prepared.write_plan.outputs.is_empty() {
            report.prepared = Some(prepared);
            break;
        }
        let write_plan = prepared.write_plan.clone();
        report.prepared = Some(prepared);
        let session = session_factory(&report.vault);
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
                    } else if error.reason == ReasonCode::AgentRequestRefused {
                        error.reason.as_str()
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
    (applied_paths, partial)
}

#[cfg(test)]
fn plan_and_apply_with_session_factory(
    report: &mut Report,
    pull_in: Option<&str>,
    timeout: Duration,
    session_factory: &mut impl FnMut(&Path) -> ApplySession,
) -> (Vec<PathBuf>, bool) {
    plan_and_apply(report, pull_in, timeout, session_factory)
}

fn plan_error(action: &Action, error: RelationGestureError) -> ReportError {
    let fallback = match action {
        Action::Relate { .. } => "relate_plan_failed",
        Action::CloseAfter => "close_after_plan_failed",
    };
    let details = error.extra().cloned().map(Value::Object);
    ReportError {
        stage: "plan".into(),
        code: error.code().unwrap_or(fallback).into(),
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

fn planned_paths(report: &Report) -> Vec<String> {
    report
        .prepared
        .as_ref()
        .map(|prepared| display_paths(&report.vault, &prepared.changed_paths))
        .unwrap_or_default()
}

fn write_image_value(vault: &Path, output: &PlannedWrite) -> Value {
    let path = display_paths(vault, std::slice::from_ref(&output.path))
        .into_iter()
        .next()
        .unwrap_or_default();
    output.image(&path)
}

fn write_images(report: &Report) -> Vec<Value> {
    let Some(prepared) = report.prepared.as_ref() else {
        return Vec::new();
    };
    prepared
        .changed_paths
        .iter()
        .filter_map(|path| {
            prepared
                .write_plan
                .outputs
                .iter()
                .find(|output| output.path == *path)
                .map(|output| write_image_value(&report.vault, output))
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
    let partial = report.error.as_ref().is_some_and(|error| {
        error.code == "partial_write" || !report.applied.is_empty()
    });
    let refused = report.error.is_some() && !partial;
    let unchanged = report.error.is_none()
        && !report.dry_run
        && report.applied.is_empty()
        && report.prepared.as_ref().is_some_and(|prepared| {
            prepared.changed_paths.is_empty()
                && prepared.write_plan.outputs.is_empty()
        });
    if !refused {
        if let Action::Relate { target, .. } = &report.action {
            let verb = if report.dry_run {
                "Would relate"
            } else if partial {
                "Partially related"
            } else if unchanged {
                "Unchanged"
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
                    target
                ))
            );
        }
        match report.prepared.as_ref() {
            Some(prepared) if !partial => {
                if !prepared.human.is_empty() {
                    println!("{}", prepared.human);
                }
                print_human_warnings(&prepared.warnings);
            }
            _ => {}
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
    for event in &report.project_cascades {
        let Some(kind) = event.get("kind").and_then(Value::as_str) else {
            continue;
        };
        let project = event
            .get("project")
            .and_then(Value::as_str)
            .unwrap_or("project");
        match kind {
            "cascade_canceled" => println!(
                "  ⊘ project cascade canceled for “{project}”: {} tasks, {} subprojects",
                event.get("tasks").and_then(Value::as_u64).unwrap_or(0),
                event
                    .get("subprojects")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            ),
            "cascade_restored" => println!(
                "  ↺ project cascade restored for “{project}”: {} tasks",
                event.get("restored").and_then(Value::as_u64).unwrap_or(0)
            ),
            "cascade_cleared" => println!(
                "  · project cascade cleared for “{project}”: {} tasks",
                event.get("cleared").and_then(Value::as_u64).unwrap_or(0)
            ),
            _ => {}
        }
    }
    if let Some(warning) = &report.project_settle_warning {
        eprintln!("warning: {warning}");
    }
    if !report.applied.is_empty() {
        println!(
            "  Applied {} file(s): {}",
            report.applied.len(),
            report.applied.join(", ")
        );
    }
    if !report.deferred.is_empty() {
        println!(
            "  Deferred {} file(s): {}",
            report.deferred.len(),
            report.deferred.join(", ")
        );
    }
    match report.recovery.as_ref() {
        Some(recovery)
            if report.error.is_some() || !report.deferred.is_empty() =>
        {
            println!("  Recovery: {recovery}");
        }
        _ => {}
    }
    if let Some(error) = &report.error {
        eprintln!("{} {}: {}", styler.red("✗"), error.stage, error.message);
    }
}

fn print_human_warnings(warnings: &[Value]) {
    for warning in warnings {
        if warning
            .get("code")
            .and_then(Value::as_str)
            .is_some_and(|code| {
                matches!(
                    code,
                    "relation_cancelled_source"
                        | "relation_completed_source"
                        | "relation_dependent_not_moved"
                )
            })
        {
            continue;
        }
        if let Some(message) = human_warning_message(warning) {
            println!("  ⚠ {message}");
        }
    }
}

fn human_warning_message(warning: &Value) -> Option<String> {
    match warning {
        Value::String(text) => Some(text.clone()),
        Value::Object(map) => {
            if let Some(message) = map.get("message").and_then(Value::as_str) {
                return Some(message.to_string());
            }
            let code = map.get("code").and_then(Value::as_str)?;
            match map.get("path").and_then(Value::as_str) {
                Some(path) => Some(format!("{code} · {path}")),
                None => Some(code.to_string()),
            }
        }
        _ => None,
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
    let mut document = json!({
        "schema_version": 1,
        "ok": report.error.is_none(),
        "mode": report.mode,
        "dry_run": report.dry_run,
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
        "planned_paths": planned_paths(report),
        "write_images": write_images(report),
        "recovery": report.recovery,
        "error": error,
    });
    let fields = prepared.map(|plan| plan.fields.clone()).unwrap_or_else(|| match report.action {
        Action::Relate { .. } => json!({"relation_updates": [], "relation_cancels": [], "relation_completes": [], "merges": [], "pull_in": null}),
        Action::CloseAfter => json!({"tasks": [], "closed": [], "held": [], "waiting": [], "message": ""}),
    });
    if let Value::Object(fields) = fields {
        document.as_object_mut().expect("report").extend(fields);
    }
    if !report.project_cascades.is_empty() {
        document["project_cascades"] = json!(report.project_cascades);
    }
    if let Some(warning) = &report.project_settle_warning {
        document["project_cascade_warning"] = json!(warning);
    }
    document
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::collect_done::link_repair_markdown_files;
    use crate::native::env::TestEnvGuard;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::{
        ffi::OsStr,
        fs, io,
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc,
        },
    };

    fn sha256_hex(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    const NOW: &str = "2026-11-02 10:20:00";
    const TASK_SETTINGS: &str = concat!(
        "{\"globalFilter\":\"#task\",\"taskFormat\":\"dataview\",",
        "\"statusSettings\":{\"coreStatuses\":[",
        "{\"symbol\":\" \",\"name\":\"Todo\",\"nextStatusSymbol\":\"x\",\"availableAsCommand\":true,\"type\":\"TODO\"},",
        "{\"symbol\":\"x\",\"name\":\"Done\",\"nextStatusSymbol\":\" \",\"availableAsCommand\":true,\"type\":\"DONE\"}],",
        "\"customStatuses\":[",
        "{\"symbol\":\"?\",\"name\":\"Blocked\",\"nextStatusSymbol\":\" \",\"availableAsCommand\":true,\"type\":\"ON_HOLD\"},",
        "{\"symbol\":\"-\",\"name\":\"Canceled\",\"nextStatusSymbol\":\" \",\"availableAsCommand\":true,\"type\":\"CANCELLED\"}]}}"
    );

    struct Fixture {
        _dir: tempfile::TempDir,
        vault: PathBuf,
        state: PathBuf,
        _env: TestEnvGuard,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let vault = dir.path().join("vault");
            let state = dir.path().join("state");
            let home = dir.path().join("home");
            fs::create_dir_all(&vault).expect("vault");
            fs::create_dir_all(&state).expect("state");
            fs::create_dir_all(&home).expect("home");
            let settings =
                vault.join(".obsidian/plugins/obsidian-tasks-plugin");
            fs::create_dir_all(&settings).expect("task settings");
            fs::write(settings.join("data.json"), TASK_SETTINGS)
                .expect("write task settings");
            let config = vault.join("config.yml");
            fs::write(&config, "relations: {}\n").expect("write config");
            let day = vault.join("day.md");
            fs::write(&day, "## Pomodoros\n").expect("write day");
            fs::write(
                vault.join("source.md"),
                "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Source one ^src1\n",
            )
            .expect("write source");
            fs::write(
                vault.join("target.md"),
                "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Target ^tgt\n",
            )
            .expect("write target");
            fs::write(vault.join("readonly.md"), "scanned note\n")
                .expect("write scanned note");
            let env = TestEnvGuard::set(&[
                ("BOB_DIR", Some(vault.as_os_str())),
                ("BOB_DAY_FILE", Some(day.as_os_str())),
                ("BOB_NOW", Some(OsStr::new(NOW))),
                ("BOB_CONFIG_FILE", Some(config.as_os_str())),
                ("XDG_STATE_HOME", Some(state.as_os_str())),
                ("HOME", Some(home.as_os_str())),
            ]);
            Self {
                _dir: dir,
                vault,
                state,
                _env: env,
            }
        }

        fn report(&self) -> Report {
            Report {
                vault: self.vault.clone(),
                format: Format::Json,
                dry_run: false,
                offline: true,
                sources: vec!["source:src1".into()],
                action: Action::Relate {
                    target: "target:tgt".into(),
                    label: None,
                },
                prepared: None,
                applied: Vec::new(),
                deferred: Vec::new(),
                recovery: None,
                commit: None,
                pre_sync: None,
                post_sync: None,
                project_cascades: Vec::new(),
                project_settle_warning: None,
                mode: "offline",
                error: None,
            }
        }
    }

    #[test]
    fn human_warning_message_renders_text_and_structured_rows() {
        assert_eq!(
            human_warning_message(&json!("plain text warning")),
            Some("plain text warning".into())
        );
        assert_eq!(
            human_warning_message(&json!({"message": "from object"})),
            Some("from object".into())
        );
        assert_eq!(
            human_warning_message(&json!({
                "code": "missing_task",
                "path": "gone.md"
            })),
            Some("missing_task · gone.md".into())
        );
        assert_eq!(
            human_warning_message(&json!({"code": "stale_input"})),
            Some("stale_input".into())
        );
        assert_eq!(human_warning_message(&json!(42)), None);
    }

    #[test]
    fn concurrent_membership_change_replans_then_applies() {
        let fixture = Fixture::new();
        let vault = fixture.vault.clone();
        let changed = Arc::new(AtomicBool::new(false));
        let changed_for_callback = Arc::clone(&changed);
        let mut factory = {
            let fixture_state = fixture.state.clone();
            move |root: &Path| {
                let mut session = ApplySession::production({
                    let rescan_root = root.to_path_buf();
                    Box::new(move || link_repair_markdown_files(&rescan_root))
                });
                session.tool = TOOL_NAME;
                session.state_home = fixture_state.clone();
                session.quiet_period = Duration::ZERO;
                let vault = vault.clone();
                let changed = Arc::clone(&changed_for_callback);
                session.before_preflight = Some(Box::new(move || {
                    if !changed.swap(true, Ordering::SeqCst) {
                        fs::write(
                            vault.join("scratch.md"),
                            "concurrent note\n",
                        )
                        .expect("add scanned note after planning");
                    }
                }));
                session
            }
        };
        let mut report = fixture.report();
        let (applied, partial) = plan_and_apply_with_session_factory(
            &mut report,
            None,
            Duration::from_secs(5),
            &mut factory,
        );
        assert!(!partial);
        assert!(
            report.error.is_none(),
            "{:?}",
            report.error.as_ref().map(|error| &error.message)
        );
        assert!(changed.load(Ordering::SeqCst));
        assert!(applied.iter().any(|path| path.ends_with("source.md")));
        assert!(fs::read_to_string(fixture.vault.join("source.md"))
            .unwrap()
            .contains("[[target#^tgt]]"));
        assert_eq!(
            fs::read_to_string(fixture.vault.join("scratch.md")).unwrap(),
            "concurrent note\n"
        );
        let doc = json_document(&report);
        let planned = doc["planned_paths"].as_array().expect("planned_paths");
        assert!(
            planned.iter().any(|path| path == "source.md"),
            "retry must report the final plan: {doc}"
        );
        assert!(
            planned.iter().all(|path| path != "scratch.md"),
            "a concurrent membership note is not a planned write: {doc}"
        );
        for image in doc["write_images"].as_array().expect("write_images") {
            assert_write_image_shape(image);
        }
    }

    #[test]
    fn zero_budget_makes_a_retryable_apply_failure_terminal() {
        let fixture = Fixture::new();
        let vault = fixture.vault.clone();
        let source_before = fs::read(fixture.vault.join("source.md")).unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_for_callback = Arc::clone(&attempts);
        let mut factory = {
            let fixture_state = fixture.state.clone();
            move |root: &Path| {
                let mut session = ApplySession::production({
                    let rescan_root = root.to_path_buf();
                    Box::new(move || link_repair_markdown_files(&rescan_root))
                });
                session.tool = TOOL_NAME;
                session.state_home = fixture_state.clone();
                session.quiet_period = Duration::ZERO;
                let vault = vault.clone();
                let attempts = Arc::clone(&attempts_for_callback);
                session.before_preflight = Some(Box::new(move || {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    fs::write(
                        vault.join(format!(
                            "scratch-{}.md",
                            attempts.load(Ordering::SeqCst)
                        )),
                        "concurrent note\n",
                    )
                    .expect("change membership");
                }));
                session
            }
        };
        let mut report = fixture.report();
        let (applied, partial) = plan_and_apply_with_session_factory(
            &mut report,
            None,
            Duration::ZERO,
            &mut factory,
        );
        assert!(!partial);
        assert!(applied.is_empty());
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert_eq!(
            report.error.as_ref().map(|error| error.stage.as_str()),
            Some("apply")
        );
        assert_eq!(
            report.error.as_ref().map(|error| error.code.as_str()),
            Some("guarded_write_failed")
        );
        assert_eq!(
            fs::read(fixture.vault.join("source.md")).unwrap(),
            source_before
        );
    }

    #[test]
    fn staging_failure_writes_no_notes_and_keeps_recovery() {
        let fixture = Fixture::new();
        let source_before = fs::read(fixture.vault.join("source.md")).unwrap();
        let target_before = fs::read(fixture.vault.join("target.md")).unwrap();
        let mut factory = {
            let fixture_state = fixture.state.clone();
            move |root: &Path| {
                let mut session = ApplySession::production({
                    let rescan_root = root.to_path_buf();
                    Box::new(move || link_repair_markdown_files(&rescan_root))
                });
                session.tool = TOOL_NAME;
                session.state_home = fixture_state.clone();
                session.quiet_period = Duration::ZERO;
                session.fail_staging = Some(Box::new(|_| {
                    Err(io::Error::other("injected staging failure"))
                }));
                session
            }
        };
        let mut report = fixture.report();
        let (applied, partial) = plan_and_apply_with_session_factory(
            &mut report,
            None,
            Duration::from_secs(5),
            &mut factory,
        );
        assert!(!partial);
        assert!(applied.is_empty());
        assert_eq!(
            report.error.as_ref().map(|error| error.stage.as_str()),
            Some("apply")
        );
        assert_eq!(
            report.error.as_ref().map(|error| error.code.as_str()),
            Some("guarded_write_failed")
        );
        assert!(!report.deferred.is_empty());
        assert!(
            report
                .recovery
                .as_ref()
                .is_some_and(|path| Path::new(path).is_dir()),
            "{:?}",
            report.recovery
        );
        assert_eq!(
            fs::read(fixture.vault.join("source.md")).unwrap(),
            source_before
        );
        assert_eq!(
            fs::read(fixture.vault.join("target.md")).unwrap(),
            target_before
        );
    }

    #[test]
    fn partial_write_leaves_later_files_deferred() {
        let fixture = Fixture::new();
        let mut preview = fixture.report();
        let prepared = prepare(&preview, None, false).expect("plan");
        let last = prepared
            .write_plan
            .outputs
            .last()
            .expect("relate writes notes")
            .path
            .clone();
        let earlier: Vec<PathBuf> = prepared
            .write_plan
            .outputs
            .iter()
            .rev()
            .skip(1)
            .map(|output| output.path.clone())
            .collect();
        assert!(
            !earlier.is_empty(),
            "partial coverage needs more than one output: {:?}",
            prepared
                .write_plan
                .outputs
                .iter()
                .map(|output| &output.path)
                .collect::<Vec<_>>()
        );
        let interrupted = Arc::new(AtomicBool::new(false));
        let interrupted_for_callback = Arc::clone(&interrupted);
        let last_for_callback = last.clone();
        let mut factory = {
            let fixture_state = fixture.state.clone();
            move |root: &Path| {
                let mut session = ApplySession::production({
                    let rescan_root = root.to_path_buf();
                    Box::new(move || link_repair_markdown_files(&rescan_root))
                });
                session.tool = TOOL_NAME;
                session.state_home = fixture_state.clone();
                session.quiet_period = Duration::ZERO;
                let last = last_for_callback.clone();
                let interrupted = Arc::clone(&interrupted_for_callback);
                session.before_replace = Some(Box::new(move |path| {
                    if path == last && !interrupted.swap(true, Ordering::SeqCst)
                    {
                        let existing =
                            fs::read_to_string(path).expect("read last note");
                        fs::write(
                            path,
                            format!("{existing}\nconcurrent edit\n"),
                        )
                        .expect("change last note before replacement");
                    }
                }));
                session
            }
        };
        let (applied, partial) = plan_and_apply_with_session_factory(
            &mut preview,
            None,
            Duration::from_secs(5),
            &mut factory,
        );
        assert!(partial);
        assert_eq!(
            preview.error.as_ref().map(|error| error.code.as_str()),
            Some("partial_write")
        );
        assert_eq!(applied.len(), earlier.len());
        assert!(preview.deferred.iter().any(|path| last.ends_with(path)));
        assert!(fs::read_to_string(&last)
            .unwrap()
            .contains("concurrent edit"));
        assert!(interrupted.load(Ordering::SeqCst));
    }

    fn assert_write_image_shape(image: &Value) {
        let path = image["path"].as_str().expect("write image path");
        assert!(!path.is_empty(), "{image}");
        for key in ["before_sha256", "after_sha256"] {
            match &image[key] {
                Value::Null => {}
                Value::String(digest) => {
                    assert_eq!(digest.len(), 64, "{key} {image}");
                    assert!(
                        digest
                            .chars()
                            .all(|ch| matches!(ch, '0'..='9' | 'a'..='f')),
                        "{key} must be lowercase hex: {image}"
                    );
                }
                other => panic!(
                    "{key} must be a lowercase hex digest or null: {other}"
                ),
            }
        }
    }

    #[test]
    fn json_report_without_a_plan_emits_empty_write_scope() {
        let fixture = Fixture::new();
        let doc = json_document(&fixture.report());
        assert_eq!(doc["planned_paths"], json!([]));
        assert_eq!(doc["write_images"], json!([]));
    }

    #[test]
    fn write_images_hash_exact_plan_bytes_including_crlf() {
        let fixture = Fixture::new();
        let crlf = b"---\r\ntype: [[area]]\r\n---\r\n\r\n## Tasks\r\n\r\n- [ ] #task Source one ^src1\r\n";
        fs::write(fixture.vault.join("source.md"), crlf)
            .expect("write crlf source");
        let mut report = fixture.report();
        report.dry_run = true;
        let prepared = prepare(&report, None, true).expect("plan");
        report.prepared = Some(prepared);
        let doc = json_document(&report);
        let images = doc["write_images"].as_array().expect("write_images");
        assert!(!images.is_empty(), "{doc}");
        for image in images {
            assert_write_image_shape(image);
        }
        let source = images
            .iter()
            .find(|image| image["path"] == "source.md")
            .expect("source write image");
        assert_eq!(
            source["before_sha256"],
            json!(sha256_hex(crlf)),
            "hashes come from the WritePlan snapshot, including CR bytes"
        );
        let after = source["after_sha256"].as_str().expect("after digest");
        assert_ne!(after, source["before_sha256"].as_str().unwrap());
        assert_eq!(
            doc["planned_paths"],
            json!(display_paths(
                &report.vault,
                &report.prepared.as_ref().unwrap().changed_paths
            ))
        );
        assert_eq!(
            images.len(),
            report.prepared.as_ref().unwrap().changed_paths.len()
        );
    }

    #[test]
    fn no_op_relate_emits_empty_planned_paths_and_write_images() {
        let fixture = Fixture::new();
        fs::write(
            fixture.vault.join("source.md"),
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Source one ^src1\n  - 🪢 **LINKS:** [[target#^tgt]]\n",
        )
        .expect("write unchanged source");
        let mut report = fixture.report();
        let prepared = prepare(&report, None, true).expect("plan");
        assert!(prepared.changed_paths.is_empty());
        report.prepared = Some(prepared);
        let doc = json_document(&report);
        assert_eq!(doc["planned_paths"], json!([]));
        assert_eq!(doc["write_images"], json!([]));
    }

    #[test]
    fn successful_apply_write_images_describe_the_final_plan() {
        let fixture = Fixture::new();
        let mut factory = {
            let fixture_state = fixture.state.clone();
            move |root: &Path| {
                let mut session = ApplySession::production({
                    let rescan_root = root.to_path_buf();
                    Box::new(move || link_repair_markdown_files(&rescan_root))
                });
                session.tool = TOOL_NAME;
                session.state_home = fixture_state.clone();
                session.quiet_period = Duration::ZERO;
                session
            }
        };
        let mut report = fixture.report();
        let (applied, partial) = plan_and_apply_with_session_factory(
            &mut report,
            None,
            Duration::from_secs(5),
            &mut factory,
        );
        assert!(!partial);
        assert!(report.error.is_none());
        let doc = json_document(&report);
        let planned = doc["planned_paths"].as_array().expect("planned_paths");
        assert!(!planned.is_empty(), "{doc}");
        for path in &applied {
            let relative = path
                .strip_prefix(&report.vault)
                .unwrap_or(path)
                .display()
                .to_string();
            assert!(
                planned.iter().any(|value| value == relative.as_str()),
                "applied {relative} missing from planned_paths: {doc}"
            );
        }
        let images = doc["write_images"].as_array().expect("write_images");
        assert_eq!(images.len(), planned.len());
        for image in images {
            assert_write_image_shape(image);
            let relative = image["path"].as_str().unwrap();
            let after = image["after_sha256"].as_str().expect("after digest");
            let bytes = fs::read(report.vault.join(relative))
                .expect("read applied file");
            assert_eq!(
                after,
                sha256_hex(&bytes),
                "final plan after-image must match the written bytes for {relative}"
            );
        }
    }
}
