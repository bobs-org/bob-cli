//! `bob projects cancel` and `bob projects reopen` gestures.
//!
//! Each command edits the root `^prj` line, then runs the sync pipeline
//! (Stage 0 cascades plus the restore invariant, lifecycle flips, generated
//! catalogs) as one guarded transaction with one scoped commit. `--dry-run`
//! plans the identical pipeline and returns it as the authoritative preview.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime};
use clap::ArgMatches;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    sync::SyncEvent,
    sync_engine::{
        self, failure_json, gesture_dry_run, gesture_run, refusal_hint,
        scans_for_overlay, snapshot_notes, ChangedFile, CommitInfo,
        GestureSpec, SyncReport,
    },
};
use crate::native::{
    agent_tags,
    capture_task_toggle::set_task_line_status,
    env as bob_env,
    note_tasks::{self, BlockIdLookup},
    notebooks::snapshot::VaultSnapshot,
    project_cancel::{plan_membership, CascadeRow, RestoreRow},
    rerun_line::RerunLine,
    task_cancel::line::edit_source_create_log,
    task_close_fields::clear_close_fields,
    task_instants::{remove_instant, InstantKey},
    task_log_stamp,
    task_status_hooks::{logical_lines, parse_tasks, read_tasks_settings},
    task_todos::{
        card::ArmGesture,
        confirm::{self, AgentTodoReport, Approval, Landed},
    },
    vault_links::{LinkResolution, NoteIndex},
    vault_rewrite::TxnFailure,
};

/// Reused clap option definitions live in `super`; the run entry points
/// below only consume the matches.
pub(crate) fn run_cancel(matches: &ArgMatches) -> i32 {
    run_gesture(matches, GestureAction::Cancel)
}

pub(crate) fn run_reopen(matches: &ArgMatches) -> i32 {
    run_gesture(matches, GestureAction::Reopen)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GestureAction {
    Cancel,
    Reopen,
}

impl GestureAction {
    fn name(self) -> &'static str {
        match self {
            Self::Cancel => "cancel",
            Self::Reopen => "reopen",
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Self::Cancel => "project cancel",
            Self::Reopen => "project reopen",
        }
    }

    fn reopen(self) -> bool {
        matches!(self, Self::Reopen)
    }
}

fn run_gesture(matches: &ArgMatches, action: GestureAction) -> i32 {
    let vault = matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir);
    let dry_run = matches.get_flag("dry-run");
    let json_mode =
        matches.get_one::<String>("format").map(String::as_str) == Some("json");
    let offline = matches.get_flag("offline");
    let target = matches
        .get_one::<OsString>("project")
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let reason = (action == GestureAction::Cancel)
        .then(|| matches.get_one::<String>("reason").cloned())
        .flatten();
    let now = bob_env::current_datetime_for_tick_boundary(
        bob_env::TickBoundaryKind::ProjectsSyncDate,
    );

    let plan = match prepare(&vault, action, &target, reason.as_deref(), now) {
        Prepared::Failure(failure) => {
            return emit_failure(action, dry_run, json_mode, &failure);
        }
        Prepared::Refusal(resolved, refusal) => {
            return emit_refusal(
                action, dry_run, json_mode, &resolved, &refusal, now,
            );
        }
        Prepared::NoOp(resolved, message) => {
            return emit_no_op(
                action, dry_run, json_mode, &resolved, &message, now,
            );
        }
        Prepared::Ready(ready) => ready,
    };

    let (report, agent_todo) = match action {
        GestureAction::Cancel if dry_run => {
            (gesture_dry_run(&vault, &plan.spec, now), None)
        }
        GestureAction::Cancel => {
            let allow = |_: &[ChangedFile]| Ok(());
            let report = gesture_run(
                &vault, json_mode, offline, &plan.spec, now, &allow,
            );
            (report, None)
        }
        GestureAction::Reopen => {
            let approval = Approval::new(
                matches.get_one::<String>("agent-todos").cloned(),
                rerun_line(&vault, offline, &target),
            );
            if dry_run {
                preview_reopen(&vault, &plan.spec, now, &approval)
            } else {
                reopen(&vault, json_mode, offline, &plan.spec, now, &approval)
            }
        }
    };
    emit_report(
        action,
        dry_run,
        json_mode,
        &plan,
        &report,
        agent_todo.as_ref(),
        now,
        &vault,
    )
}

/// Preview a reopen, and what a real run would ask.
fn preview_reopen(
    vault: &Path,
    spec: &GestureSpec,
    now: NaiveDateTime,
    approval: &Approval,
) -> (SyncReport, Option<AgentTodoReport>) {
    let report = gesture_dry_run(vault, spec, now);
    let root = slash(&spec.root);
    if report.failure.is_some()
        || pipeline_refusal(GestureAction::Reopen, &report, &root).is_some()
    {
        return (report, None);
    }
    match reopened_agent_todos(vault, &spec.root, &report.changes) {
        Ok(todos) => (report, todos.map(|todos| approval.preview(todos))),
        Err(failure) => {
            let failed =
                SyncReport::failed(true, 0, Vec::new(), Vec::new(), failure);
            (failed, None)
        }
    }
}

/// Reopen for real, unless the locked plan raises a question that this run
/// does not answer. The question comes back with the failed report.
fn reopen(
    vault: &Path,
    json_mode: bool,
    offline: bool,
    spec: &GestureSpec,
    now: NaiveDateTime,
    approval: &Approval,
) -> (SyncReport, Option<AgentTodoReport>) {
    let asked = RefCell::new(None);
    let check = |changes: &[ChangedFile]| {
        let refused = reopened_agent_todos(vault, &spec.root, changes)?
            .and_then(|todos| approval.refuse(todos));
        let Some((todos, refusal)) = refused else {
            return Ok(());
        };
        asked.replace(Some(todos));
        Err(TxnFailure::new(
            refusal.code,
            refusal.message,
            Some("review the TODOs, then run agent_todo.confirm"),
        ))
    };
    let report = gesture_run(vault, json_mode, offline, spec, now, &check);
    (report, asked.into_inner())
}

/// This reopen's command line without its `--agent-todos` digest.
fn rerun_line(vault: &Path, offline: bool, target: &str) -> RerunLine {
    let mut rerun = RerunLine::new("bob projects reopen");
    rerun.vault(vault);
    rerun.switch("--offline", offline);
    rerun.text(target);
    rerun
}

/// The question about a reopened `^prj` that becomes a live agent request
/// again and still has TODOs. The tasks that its cascade restores come back
/// as they were, so they ask nothing.
///
/// A signed agent may not reopen a request at all. That refusal covers the
/// whole write and comes first, in a dry run too.
fn reopened_agent_todos(
    vault: &Path,
    root: &Path,
    changes: &[ChangedFile],
) -> Result<Option<AgentTodoReport>, TxnFailure> {
    let settings = read_tasks_settings(vault);
    agent_tags::refuse_added_for_agent_with_settings(
        changes
            .iter()
            .map(|change| (change.before.as_str(), change.after.as_str())),
        &settings,
    )
    .map_err(|message| {
        TxnFailure::new(
            agent_tags::AGENT_REQUEST_REFUSED,
            message,
            None::<String>,
        )
    })?;
    let path = slash(root);
    let Some(change) = changes.iter().find(|change| change.path == path) else {
        return Ok(None);
    };
    let prj_line =
        |scan: &note_tasks::NoteTaskScan| match scan.by_block_id("prj") {
            BlockIdLookup::Found(task) => Some(task.line_index),
            _ => None,
        };
    let before = note_tasks::scan(&change.before, &settings);
    let after = note_tasks::scan(&change.after, &settings);
    let landed = prj_line(&before).zip(prj_line(&after)).and_then(
        |(before_line, line_index)| {
            Some(Landed {
                path: root.to_path_buf(),
                line_index,
                gesture: ArmGesture::Reopen,
                origin: confirm::existing_task(
                    root,
                    &change.before,
                    &before,
                    before_line,
                    &settings,
                )?,
            })
        },
    );
    Ok(confirm::landed_report(
        landed.into_iter().collect(),
        |_| Some(change.after.as_str()),
        &settings,
    ))
}

struct Resolved {
    name: String,
    path: PathBuf,
    from_status: String,
    from_mark: char,
    contents: String,
}

struct Refusal {
    code: String,
    message: String,
    hint: String,
}

impl Refusal {
    fn coded(code: &str, message: String) -> Self {
        Self {
            code: code.to_string(),
            message,
            hint: refusal_hint(code).to_string(),
        }
    }
}

struct Ready {
    spec: GestureSpec,
    resolved: Resolved,
    stamp: String,
}

enum Prepared {
    Failure(TxnFailure),
    Refusal(Resolved, Refusal),
    NoOp(Resolved, String),
    Ready(Ready),
}

/// Resolve the PROJECT argument and stage the `^prj` line rewrite.
///
/// All refusals write nothing. Resolution validates the note, the `^prj`
/// line, no-op states, and (for cancel) the whole cascade closure up front
/// so a doomed gesture never takes the lock.
fn prepare(
    vault: &Path,
    action: GestureAction,
    target: &str,
    reason: Option<&str>,
    now: NaiveDateTime,
) -> Prepared {
    let snapshot = match sync_engine::load_complete(vault) {
        Ok(snapshot) => snapshot,
        Err(failure) => return Prepared::Failure(failure),
    };
    let today = now.date();
    let index = snapshot.index();
    let notes = snapshot_notes(&snapshot, vault);
    let resolved = match resolve_project(
        vault, &snapshot, &notes, &index, target, today,
    ) {
        Ok(resolved) => resolved,
        Err((partial, refusal)) => {
            return Prepared::Refusal(partial, refusal);
        }
    };

    let prj_state = prj_state_of(&resolved.contents, vault);
    match (action, prj_state) {
        (GestureAction::Cancel, PrjLine::Canceled) => {
            let message = format!(
                "{} is already canceled · nothing to do",
                resolved.name
            );
            return Prepared::NoOp(resolved, message);
        }
        (GestureAction::Reopen, PrjLine::Open) => {
            let message =
                format!("{} is already open · nothing to do", resolved.name);
            return Prepared::NoOp(resolved, message);
        }
        (GestureAction::Cancel, PrjLine::Done) => {
            let name = resolved.name.clone();
            return Prepared::Refusal(
                resolved,
                Refusal::coded(
                    "invalid_project_root",
                    format!(
                        "{name} is Done · reopen it before canceling its work"
                    ),
                ),
            );
        }
        _ => {}
    }

    let stamp = task_log_stamp::task_log_stamp(now);
    let pre_edit = match action {
        GestureAction::Cancel => {
            // The `now` that makes `stamp`: the `^prj` and the cascade
            // planned from this pre-edit share one minute.
            cancel_pre_edit(
                &resolved.contents,
                vault,
                today,
                &stamp,
                Some(now),
                reason,
            )
        }
        GestureAction::Reopen => reopen_pre_edit(&resolved.contents, vault),
    };
    let Some(pre_edit) = pre_edit else {
        let name = resolved.name.clone();
        return Prepared::Refusal(
            resolved,
            Refusal::coded(
                "malformed_project_task",
                format!("{name} has no readable ^prj task line"),
            ),
        );
    };

    if action == GestureAction::Cancel
        && let Some(refusal) =
            check_closure(vault, &index, &notes, &resolved, &pre_edit)
    {
        return Prepared::Refusal(resolved, refusal);
    }

    let spec = GestureSpec {
        root: resolved.path.clone(),
        project_name: resolved.name.clone(),
        pre_edit,
        pre_edit_base: resolved.contents.clone(),
        reopen: action.reopen(),
        kind: action.kind(),
    };
    Prepared::Ready(Ready {
        spec,
        resolved,
        stamp,
    })
}

type ResolveResult = Result<Resolved, (Resolved, Refusal)>;

/// Resolve PROJECT through the `NoteIndex`: an exact vault-relative path or
/// a unique note stem. Unknown, ambiguous, non-project, and `^prj`-less
/// notes refuse with actionable messages.
fn resolve_project(
    vault: &Path,
    snapshot: &VaultSnapshot,
    notes: &BTreeMap<PathBuf, String>,
    index: &NoteIndex,
    target: &str,
    today: NaiveDate,
) -> ResolveResult {
    let _ = vault;
    let _ = snapshot;
    let partial = |name: &str, path: &str| Resolved {
        name: name.to_string(),
        path: PathBuf::from(path),
        from_status: String::new(),
        from_mark: ' ',
        contents: String::new(),
    };
    let (root, contents) = match index.resolve_detailed(None, target) {
        LinkResolution::Found(path) => {
            let Some(contents) = notes.get(&path) else {
                return Err((
                    partial(target, &slash(&path)),
                    Refusal {
                        code: "invalid_project_root".to_string(),
                        message: format!(
                            "{target} is not readable in this vault"
                        ),
                        hint: "point PROJECT at a project note in the vault"
                            .to_string(),
                    },
                ));
            };
            (path, contents.clone())
        }
        LinkResolution::Ambiguous => {
            let mut candidates = index.basename_candidates(target);
            candidates.sort();
            let listed = candidates
                .iter()
                .map(|path| slash(path))
                .collect::<Vec<_>>()
                .join(", ");
            return Err((
                partial(target, ""),
                Refusal {
                    code: "ambiguous_project".to_string(),
                    message: format!(
                        "{target} matches several notes: {listed}"
                    ),
                    hint: "use the vault-relative path of the project note"
                        .to_string(),
                },
            ));
        }
        LinkResolution::Missing => {
            return Err((
                partial(target, ""),
                Refusal {
                    code: "invalid_project_root".to_string(),
                    message: format!("no project note matches {target}"),
                    hint: "use a vault-relative path or a unique note stem"
                        .to_string(),
                },
            ));
        }
    };

    let mut issues = Vec::new();
    let project =
        super::scan::parse_project_at(&root, &contents, today, &mut issues);
    let Some(project) = project else {
        return Err((
            Resolved {
                name: note_stem(&root),
                path: root.clone(),
                from_status: String::new(),
                from_mark: ' ',
                contents: contents.clone(),
            },
            Refusal {
                code: "not_a_project_note".to_string(),
                message: format!("{} is not a project note", slash(&root)),
                hint: "point PROJECT at a note with project frontmatter"
                    .to_string(),
            },
        ));
    };
    let _ = issues;
    let resolved = Resolved {
        from_status: project.status.label().to_string(),
        name: project.name.clone(),
        from_mark: prj_mark_of(&contents, vault),
        path: root,
        contents,
    };
    match project.prj_task.state {
        super::model::PrjTaskState::Missing => Err((
            resolved,
            Refusal::coded(
                "missing_project_task",
                "the project note has no ^prj task".to_string(),
            ),
        )),
        super::model::PrjTaskState::Malformed
        | super::model::PrjTaskState::Multiple => Err((
            resolved,
            Refusal::coded(
                "malformed_project_task",
                "the project note's ^prj line is not a single task".to_string(),
            ),
        )),
        _ => Ok(resolved),
    }
}

fn note_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("project")
        .to_string()
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrjLine {
    Open,
    Done,
    Canceled,
    Other,
}

fn prj_state_of(contents: &str, vault: &Path) -> PrjLine {
    let settings = read_tasks_settings(vault);
    let tasks = parse_tasks(contents, &settings);
    let Some(task) = tasks
        .iter()
        .find(|task| task.block_id.as_deref() == Some("prj"))
    else {
        return PrjLine::Other;
    };
    match task.status {
        '-' => PrjLine::Canceled,
        'x' => PrjLine::Done,
        ' ' | '*' | '/' | '?' => PrjLine::Open,
        _ => PrjLine::Other,
    }
}

fn prj_mark_of(contents: &str, vault: &Path) -> char {
    let settings = read_tasks_settings(vault);
    let tasks = parse_tasks(contents, &settings);
    tasks
        .iter()
        .find(|task| task.block_id.as_deref() == Some("prj"))
        .map(|task| task.status)
        .unwrap_or(' ')
}

/// Stage the cancel `^prj` rewrite: `[-]`, `[cancelled::]` from the
/// cascade stamp (with the witnessed `close_minute` companion), and the
/// reason in the `^prj`'s own Cancel Log only when `-r` is given.
fn cancel_pre_edit(
    contents: &str,
    vault: &Path,
    today: NaiveDate,
    stamp: &str,
    close_minute: Option<NaiveDateTime>,
    reason: Option<&str>,
) -> Option<String> {
    let settings = read_tasks_settings(vault);
    let tasks = parse_tasks(contents, &settings);
    let task = tasks
        .iter()
        .find(|task| task.block_id.as_deref() == Some("prj"))?;
    let reasons = reason
        .map(|reason| vec![reason.to_string()])
        .unwrap_or_default();
    Some(
        edit_source_create_log(
            contents,
            task.line_index,
            today,
            stamp,
            close_minute,
            &reasons,
        )
        .content,
    )
}

/// Stage the reopen `^prj` rewrite: open the line and strip
/// `[cancelled::]` / `[completion::]`. Pristine parent entries and the
/// Blocked derivation are settled by the shared restore pass.
fn reopen_pre_edit(contents: &str, vault: &Path) -> Option<String> {
    let settings = read_tasks_settings(vault);
    let tasks = parse_tasks(contents, &settings);
    let task = tasks
        .iter()
        .find(|task| task.block_id.as_deref() == Some("prj"))?;
    let lines = logical_lines(contents);
    let line = lines.get(task.line_index)?.to_string();
    let opened =
        set_task_line_status(&line, ' ').unwrap_or_else(|| line.clone());
    let opened = clear_close_fields(&opened);
    if opened == line {
        return Some(contents.to_string());
    }
    replace_line(contents, task.line_index, &opened)
}

fn replace_line(
    contents: &str,
    line_index: usize,
    new_line: &str,
) -> Option<String> {
    let mut segments = contents
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    let segment = segments.get_mut(line_index)?;
    let ending = if segment.ends_with("\r\n") {
        "\r\n"
    } else if segment.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    *segment = format!("{new_line}{ending}");
    Some(segments.concat())
}

/// Fail the cancel fast when its closure refuses, before taking the lock.
fn check_closure(
    vault: &Path,
    index: &NoteIndex,
    notes: &BTreeMap<PathBuf, String>,
    resolved: &Resolved,
    pre_edit: &str,
) -> Option<Refusal> {
    let mut base = notes.clone();
    base.insert(resolved.path.clone(), pre_edit.to_string());
    let tasks_settings = read_tasks_settings(vault);
    let files = scans_for_overlay(&base, vault, &tasks_settings);
    match plan_membership(&files, &[resolved.path.clone()], index) {
        Ok(_) => None,
        Err(refusal) => Some(Refusal {
            code: refusal.code.as_str().to_string(),
            message: refusal.message.clone(),
            hint: refusal_hint(refusal.code.as_str()).to_string(),
        }),
    }
}

fn emit_failure(
    action: GestureAction,
    dry_run: bool,
    json_mode: bool,
    failure: &TxnFailure,
) -> i32 {
    if json_mode {
        println!(
            "{}",
            json!({
                "schema_version": super::sync_engine::SCHEMA_VERSION,
                "ok": false,
                "command": action.name(),
                "dry_run": dry_run,
                "error": failure_json(failure),
            })
        );
    } else {
        eprintln!("bob projects {}: {}", action.name(), failure.message);
        if let Some(hint) = &failure.hint {
            eprintln!("  {hint}");
        }
    }
    1
}

fn emit_refusal(
    action: GestureAction,
    dry_run: bool,
    json_mode: bool,
    resolved: &Resolved,
    refusal: &Refusal,
    now: NaiveDateTime,
) -> i32 {
    if json_mode {
        println!(
            "{}",
            gesture_json(
                action,
                dry_run,
                resolved,
                &task_log_stamp::task_log_stamp(now),
                None,
                None,
                Some(refusal),
                &[],
                None,
                &[],
                false,
            )
        );
    } else {
        eprintln!("bob projects {}: {}", action.name(), refusal.message);
        eprintln!("  {}", refusal.hint);
    }
    1
}

fn emit_no_op(
    action: GestureAction,
    dry_run: bool,
    json_mode: bool,
    resolved: &Resolved,
    message: &str,
    now: NaiveDateTime,
) -> i32 {
    if json_mode {
        let stamp = task_log_stamp::task_log_stamp(now);
        println!(
            "{}",
            gesture_json(
                action,
                dry_run,
                resolved,
                &stamp,
                None,
                None,
                None,
                &[],
                None,
                &[],
                false,
            )
        );
    } else {
        println!("{message}");
    }
    0
}

struct CancelAggregate {
    tasks: usize,
    in_progress: usize,
    next: usize,
    subprojects: Vec<String>,
    notes: usize,
    rows: Vec<CascadeRow>,
    pomodoro: usize,
    dependents: usize,
}

struct RestoreAggregate {
    restored: usize,
    still_blocked: usize,
    rows: Vec<RestoreRow>,
    cleared: usize,
    cleared_rows: Vec<RestoreRow>,
}

fn cancel_aggregate(report: &SyncReport, root: &str) -> CancelAggregate {
    let mut aggregate = CancelAggregate {
        tasks: 0,
        in_progress: 0,
        next: 0,
        subprojects: Vec::new(),
        notes: 0,
        rows: Vec::new(),
        pomodoro: 0,
        dependents: 0,
    };
    for event in &report.lifecycle_events {
        if let SyncEvent::CascadeCanceled {
            path,
            tasks,
            in_progress,
            next,
            subproject_names,
            notes,
            pomodoro_removed,
            dependents_unblocked,
            rows,
            ..
        } = event
        {
            aggregate.pomodoro += pomodoro_removed;
            aggregate.dependents += dependents_unblocked;
            if *path == root {
                aggregate.tasks = *tasks;
                aggregate.in_progress = *in_progress;
                aggregate.next = *next;
                aggregate.subprojects = subproject_names.clone();
                aggregate.notes = *notes;
                aggregate.rows = rows.clone();
            }
        }
    }
    aggregate
}

fn restore_aggregate(report: &SyncReport) -> RestoreAggregate {
    let mut aggregate = RestoreAggregate {
        restored: 0,
        still_blocked: 0,
        rows: Vec::new(),
        cleared: 0,
        cleared_rows: Vec::new(),
    };
    for event in &report.lifecycle_events {
        match event {
            SyncEvent::CascadeRestored {
                restored,
                still_blocked,
                rows,
                ..
            } => {
                aggregate.restored += restored;
                aggregate.still_blocked += still_blocked;
                aggregate.rows.extend(rows.iter().cloned());
            }
            SyncEvent::CascadeCleared { cleared, rows, .. } => {
                aggregate.cleared += cleared;
                aggregate.cleared_rows.extend(rows.iter().cloned());
            }
            _ => {}
        }
    }
    aggregate
}

fn pipeline_refusal(
    action: GestureAction,
    report: &SyncReport,
    root: &str,
) -> Option<Refusal> {
    for event in &report.lifecycle_events {
        if let SyncEvent::ProjectCancelRefused {
            path,
            code,
            message,
            hint,
            ..
        } = event
            && (action == GestureAction::Cancel || *path == root)
        {
            return Some(Refusal {
                code: code.clone(),
                message: message.clone(),
                hint: hint.clone(),
            });
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn emit_report(
    action: GestureAction,
    dry_run: bool,
    json_mode: bool,
    plan: &Ready,
    report: &SyncReport,
    agent_todo: Option<&AgentTodoReport>,
    now: NaiveDateTime,
    vault: &Path,
) -> i32 {
    let root = slash(&plan.resolved.path);
    // The TODO question is a refusal of this command, not a broken write.
    let asked = agent_todo.and(report.failure.as_ref());
    let refusal = asked
        .map(|failure| Refusal {
            code: failure.code.to_string(),
            message: failure.message.clone(),
            hint: failure.hint.clone().unwrap_or_default(),
        })
        .or_else(|| pipeline_refusal(action, report, &root));
    let cancel = (action == GestureAction::Cancel)
        .then(|| cancel_aggregate(report, &root));
    let restore =
        (action == GestureAction::Reopen).then(|| restore_aggregate(report));
    if json_mode {
        let mut payload = gesture_json(
            action,
            dry_run,
            &plan.resolved,
            &plan.stamp,
            cancel.as_ref(),
            restore.as_ref(),
            refusal.as_ref(),
            &report.changes,
            report.commit.as_ref(),
            &report.warnings,
            report.failure.is_some(),
        );
        if let Some(todos) = agent_todo {
            payload["agent_todo"] = json!(todos);
        }
        if let Some(failure) = &report.failure
            && refusal.is_none()
        {
            payload["error"] = failure_json(failure);
        }
        println!("{payload}");
        for issue in &report.issues {
            eprintln!("bob projects {}: {}", action.name(), issue.display());
        }
        let _ = now;
        return if refusal.is_some() {
            1
        } else {
            report.exit_code()
        };
    }
    if let (Some(todos), Some(refusal)) = (agent_todo, refusal.as_ref()) {
        let styler = crate::native::style::Styler::detect();
        eprintln!("{} {}", styler.red("✗"), refusal.message);
        confirm::print_block(todos, true);
        return 1;
    }
    print_human(
        action,
        dry_run,
        plan,
        report,
        cancel.as_ref(),
        restore.as_ref(),
        refusal.as_ref(),
        vault,
    );
    if let Some(todos) = agent_todo {
        confirm::print_block(todos, false);
    }
    for issue in &report.issues {
        eprintln!("bob projects {}: {}", action.name(), issue.display());
    }
    if refusal.is_some() {
        1
    } else {
        report.exit_code()
    }
}

#[allow(clippy::too_many_arguments)]
fn gesture_json(
    action: GestureAction,
    dry_run: bool,
    resolved: &Resolved,
    stamp: &str,
    cancel: Option<&CancelAggregate>,
    restore: Option<&RestoreAggregate>,
    refusal: Option<&Refusal>,
    changes: &[ChangedFile],
    commit: Option<&CommitInfo>,
    warnings: &[String],
    failed: bool,
) -> Value {
    let to = match action {
        GestureAction::Cancel => "canceled".to_string(),
        GestureAction::Reopen => "wip".to_string(),
    };
    let cascade = cancel.map(|aggregate| {
        json!({
            "tasks": aggregate.tasks,
            "in_progress": aggregate.in_progress,
            "next": aggregate.next,
            "subprojects": aggregate.subprojects,
            "notes": aggregate.notes,
            "rows": aggregate.rows.iter().map(|row| json!({
                "path": slash(&row.path),
                "line": row.line,
                "block_id": row.block_id,
                "text": row.text,
                "lane": row.lane,
                "project": row.project,
                "gmail": row.gmail,
                "ref": row.reference,
            })).collect::<Vec<_>>(),
        })
    });
    let restore_report = restore.map(|aggregate| {
        json!({
            "tasks": aggregate.restored,
            "still_blocked": aggregate.still_blocked,
            "rows": aggregate.rows.iter().map(|row| json!({
                "path": slash(&row.path),
                "line": row.line,
                "block_id": row.block_id,
                "text": row.text,
                "status": row.status.to_string(),
            })).collect::<Vec<_>>(),
        })
    });
    let pomodoro = cancel.map(|aggregate| aggregate.pomodoro).unwrap_or(0);
    let dependents = cancel.map(|aggregate| aggregate.dependents).unwrap_or(0);
    let mut payload = json!({
        "schema_version": super::sync_engine::SCHEMA_VERSION,
        "ok": refusal.is_none() && !failed,
        "command": action.name(),
        "dry_run": dry_run,
        "action": action.name(),
        "project": {
            "name": resolved.name,
            "path": slash(&resolved.path),
            "from": resolved.from_status,
            "to": to,
        },
        "stamp": stamp,
        "cascade": cascade,
        "restore": restore_report,
        "pomodoro_links_removed": pomodoro,
        "dependents_unblocked": dependents,
        "refusal": refusal.map(|refusal| json!({
            "code": refusal.code,
            "message": refusal.message,
            "hint": refusal.hint,
        })),
        "write_images": write_images(changes),
        "commit": commit.map(|commit| json!({
            "sha": commit.sha,
            "subject": commit.subject,
        })),
        "warnings": warnings,
    });
    if failed {
        payload["ok"] = Value::Bool(false);
    }
    payload
}

fn write_images(changes: &[ChangedFile]) -> Vec<Value> {
    changes
        .iter()
        .map(|change| {
            json!({
                "path": change.path,
                "before_sha256": hex::encode(Sha256::digest(change.before.as_bytes())),
                "after_sha256": hex::encode(Sha256::digest(change.after.as_bytes())),
            })
        })
        .collect()
}

fn lane_tail(lane: &str) -> &'static str {
    match lane {
        "next" => " · was Next",
        "in_progress" => " · was In Progress",
        _ => "",
    }
}

fn mark_label(mark: char) -> &'static str {
    match mark {
        ' ' => "Ready",
        '*' => "Next",
        '/' => "In Progress",
        '?' => "Blocked",
        'x' => "Done",
        '-' => "Cancelled",
        _ => "Open",
    }
}

fn takes_phrase(tasks: usize, subprojects: usize) -> String {
    let tasks_part = if tasks == 1 {
        "its 1 open task".to_string()
    } else {
        format!("its {tasks} open tasks")
    };
    if subprojects == 0 {
        format!("{tasks_part} with it")
    } else if subprojects == 1 {
        format!("{tasks_part} and 1 sub-project with it")
    } else {
        format!("{tasks_part} and {subprojects} sub-projects with it")
    }
}

#[allow(clippy::too_many_arguments)]
fn print_human(
    action: GestureAction,
    dry_run: bool,
    plan: &Ready,
    report: &SyncReport,
    cancel: Option<&CancelAggregate>,
    restore: Option<&RestoreAggregate>,
    refusal: Option<&Refusal>,
    vault: &Path,
) {
    use crate::native::style::Styler;
    let styler = Styler::detect();
    let name = styler.cyan(&plan.resolved.name);
    if let Some(refusal) = refusal {
        eprintln!("{} {}", styler.red("✗"), refusal.message);
        eprintln!("  {}", styler.dim(&refusal.hint));
        return;
    }
    if let Some(failure) = &report.failure {
        eprintln!("{} {}", styler.red("✗"), failure.message);
        if let Some(hint) = &failure.hint {
            eprintln!("  {}", styler.dim(hint));
        }
        return;
    }
    match action {
        GestureAction::Cancel => {
            let aggregate = cancel.expect("cancel aggregate");
            let from = mark_label(plan.resolved.from_mark);
            println!(
                "{} {name}  {from} → Cancelled · takes {}",
                styler.red("⊘"),
                takes_phrase(aggregate.tasks, aggregate.subprojects.len()),
            );
            let mut counts = Vec::new();
            if aggregate.in_progress > 0 {
                counts.push(plural(
                    aggregate.in_progress,
                    "In Progress",
                    "In Progress",
                ));
            }
            if aggregate.next > 0 {
                counts.push(plural(aggregate.next, "Next", "Next"));
            }
            if !aggregate.subprojects.is_empty() {
                let names = aggregate.subprojects.join(", ");
                counts.push(format!(
                    "across {} ({names})",
                    plural(
                        aggregate.subprojects.len(),
                        "sub-project",
                        "sub-projects"
                    ),
                ));
            }
            counts.push(format!(
                "{} planned",
                plural(aggregate.notes, "note", "notes"),
            ));
            println!("  {}", styler.dim(&counts.join(" · ")));
            print_cancel_rows(&aggregate.rows, &styler);
            if aggregate.pomodoro > 0 || aggregate.dependents > 0 {
                let mut effects = Vec::new();
                if aggregate.pomodoro > 0 {
                    effects.push(format!(
                        "removed {}",
                        plural(
                            aggregate.pomodoro,
                            "Pomodoro link",
                            "Pomodoro links"
                        ),
                    ));
                }
                if aggregate.dependents > 0 {
                    effects.push(format!(
                        "unblocked {}",
                        plural(aggregate.dependents, "dependent", "dependents"),
                    ));
                }
                println!("  {}", effects.join(" · "));
            }
            println!(
                "  {} restore with: bob projects reopen {}",
                styler.dim("↺"),
                plan.resolved.name,
            );
        }
        GestureAction::Reopen => {
            let aggregate = restore.expect("restore aggregate");
            let to = reopened_mark(report, &plan.resolved, vault)
                .map(mark_label)
                .unwrap_or("Ready");
            let from = mark_label(plan.resolved.from_mark);
            println!(
                "{} {name}  {from} → {to} · restored {} · {}",
                styler.green("↺"),
                plural(aggregate.restored, "task", "tasks"),
                plural(
                    aggregate.still_blocked,
                    "still Blocked",
                    "still Blocked"
                ),
            );
            print_restore_rows(&aggregate.rows, &styler);
            if aggregate.cleared > 0 {
                println!(
                    "  {} cleared {}",
                    styler.yellow("·"),
                    plural(
                        aggregate.cleared,
                        "rescued task's project-cancel entry",
                        "rescued tasks' project-cancel entries",
                    ),
                );
            }
        }
    }
    match &report.commit {
        Some(commit) => {
            println!(
                "  {} Committed {}  {}",
                styler.green("✓"),
                short_sha(&commit.sha),
                commit.subject,
            );
            for change in &report.changes {
                println!("  {}", change.path);
            }
        }
        None if dry_run => {
            println!(
                "  {}",
                styler.yellow(&format!(
                    "dry run: {} would change; nothing was written",
                    plural(report.changes.len(), "note", "notes"),
                )),
            );
        }
        None => {}
    }
    for warning in &report.warnings {
        println!("{} {warning}", styler.yellow("!"));
    }
}

fn print_cancel_rows(
    rows: &[CascadeRow],
    styler: &crate::native::style::Styler,
) {
    let mut last_path: Option<&Path> = None;
    for row in rows {
        if last_path != Some(row.path.as_path()) {
            println!("  {}", styler.dim(&slash(&row.path)));
            last_path = Some(row.path.as_path());
        }
        let kind = if row.project {
            "parent project canceled"
        } else {
            "project canceled"
        };
        println!(
            "    {}:{}  [-] {}{}",
            slash(&row.path),
            row.line,
            row.text,
            lane_tail(row.lane),
        );
        println!("      logs 📁 {kind}{}", lane_tail(row.lane));
    }
}

fn print_restore_rows(
    rows: &[RestoreRow],
    styler: &crate::native::style::Styler,
) {
    let mut last_path: Option<&Path> = None;
    for row in rows {
        if last_path != Some(row.path.as_path()) {
            println!("  {}", styler.dim(&slash(&row.path)));
            last_path = Some(row.path.as_path());
        }
        println!(
            "    {}:{}  [{}] {}",
            slash(&row.path),
            row.line,
            row.status,
            display_restored_text(&row.text),
        );
    }
}

/// Human display drops the `[cancelled:: date]` the restore just removed,
/// with the cascade's `[closed_at::]` minute it stripped alongside; the
/// JSON `text` keeps the row as found.
fn display_restored_text(text: &str) -> String {
    let text = remove_instant(text, InstantKey::ClosedAt);
    let Some(start) = text.find("[cancelled::") else {
        return text;
    };
    let Some(relative_end) = text[start..].find(']') else {
        return text;
    };
    let end = start + relative_end + 1;
    let mut output = text;
    // Also remove one preceding space so no double gap remains.
    let trim_start = output[..start]
        .strip_suffix(' ')
        .map(str::len)
        .unwrap_or(start);
    output.replace_range(trim_start..end, "");
    output
}

/// The root `^prj` mark after the write, from the committed postimage.
fn reopened_mark(
    report: &SyncReport,
    resolved: &Resolved,
    vault: &Path,
) -> Option<char> {
    let root = slash(&resolved.path);
    let change = report.changes.iter().find(|change| change.path == root)?;
    let settings = read_tasks_settings(vault);
    parse_tasks(&change.after, &settings)
        .into_iter()
        .find(|task| task.block_id.as_deref() == Some("prj"))
        .map(|task| task.status)
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn short_sha(sha: &str) -> String {
    sha.chars().take(7).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::rerun_line::shell_words;

    #[test]
    fn a_reopen_rerun_line_repeats_every_option() {
        let line = rerun_line(Path::new("/a b's/vault"), true, "sub/It's")
            .approving("--agent-todos", "0a0a");
        let words = shell_words(&line);
        assert_eq!(words[..2], ["bob", "projects"]);
        let matches = super::super::build_cli()
            .try_get_matches_from(&words[1..])
            .unwrap_or_else(|error| panic!("{error}"));
        let (name, matches) = matches.subcommand().expect("subcommand");
        assert_eq!(name, "reopen");
        assert_eq!(matches.get_one::<String>("agent-todos").unwrap(), "0a0a");
        let text = |id: &str| matches.get_one::<OsString>(id).unwrap();
        assert_eq!(text("bob-dir"), "/a b's/vault");
        assert_eq!(text("project"), "sub/It's");
        assert!(matches.get_flag("offline"));
        assert!(!matches.get_flag("dry-run"));
        // A new option must be repeated above, or left out on purpose.
        let mut ids: Vec<&str> = matches.ids().map(|id| id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(
            ids,
            [
                "agent-todos",
                "bob-dir",
                "dry-run",
                "format",
                "offline",
                "project"
            ]
        );
    }
}
