//! Guarded `bob projects sync`: lifecycle edits plus the generated
//! `## Projects` catalog in one transaction.
//!
//! Planning is pure over one [`VaultSnapshot`] and one fixed `today`. A dry
//! run only plans and prints diffs. A real standalone run wraps the same
//! plan in the locked, pre-synced, guarded, committed transaction; nightly
//! instead calls [`sync_with_existing_lock`], which assumes the caller
//! holds the maintenance lock and runs no extra vault-sync cycles.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde_json::{json, Value};

use super::{
    catalog::{CatalogState, HostKind},
    facts::{add_parked_tasks, ParkedNote},
    model::{Project, ScanIssue},
    sync::{plan_project_sync_at, ProjectChange, SyncEvent},
};
use crate::native::{
    done_archive::is_archive_path,
    env as bob_env,
    host_catalog::{color_diff, staged_rewrites, unified_diff, FileEdit},
    note_tasks,
    notebooks::snapshot::VaultSnapshot,
    notebooks::txn::apply_and_commit,
    ob::{self, ChildEnv},
    project_cancel::{self, CascadeInput, RestoreInput},
    style::Styler,
    task_log_stamp,
    task_status_hooks::{parse_tasks, FileScan},
    vault_links::NoteIndex,
    vault_rewrite::TxnFailure,
};

pub(crate) const SCHEMA_VERSION: u32 = 1;

/// One host edit as reported: vault-relative path plus before/after bytes.
#[derive(Debug, Clone)]
pub(crate) struct ChangedFile {
    pub(crate) path: String,
    pub(crate) before: String,
    pub(crate) after: String,
}

impl ChangedFile {
    fn diff(&self) -> String {
        unified_diff(&self.path, &self.before, &self.after)
    }
}

/// Catalog record for JSON and human reporting.
#[derive(Debug, Clone)]
pub(crate) struct ProjectCatalogRecord {
    pub(crate) host: String,
    pub(crate) path: String,
    pub(crate) kind: &'static str,
    pub(crate) state: String,
    pub(crate) open: usize,
    pub(crate) blocked: usize,
    pub(crate) warning: usize,
    pub(crate) closed: usize,
    pub(crate) issues: Vec<ProjectCatalogIssue>,
    pub(crate) has_edit: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ProjectCatalogIssue {
    pub(crate) code: String,
    pub(crate) line: Option<usize>,
    pub(crate) message: String,
}

impl ProjectCatalogRecord {
    fn to_json(&self) -> Value {
        json!({
            "host": self.host,
            "path": self.path,
            "kind": self.kind,
            "state": self.state,
            "open": self.open,
            "blocked": self.blocked,
            "warning": self.warning,
            "closed": self.closed,
            "issues": self.issues.iter().map(|issue| json!({
                "code": issue.code,
                "line": issue.line,
                "message": issue.message,
            })).collect::<Vec<_>>(),
        })
    }
}

/// What a sync run planned and (unless a dry run) did.
#[derive(Debug)]
pub(crate) struct SyncReport {
    pub(crate) dry_run: bool,
    pub(crate) project_count: usize,
    pub(crate) next_boundary: Option<DateTime<Utc>>,
    pub(crate) lifecycle_events: Vec<SyncEvent>,
    pub(crate) catalog_events: Vec<CatalogSyncEvent>,
    pub(crate) catalogs: Vec<ProjectCatalogRecord>,
    pub(crate) changes: Vec<ChangedFile>,
    pub(crate) issues: Vec<ScanIssue>,
    pub(crate) commit: Option<CommitInfo>,
    pub(crate) sync_pre: Option<&'static str>,
    pub(crate) sync_post: Option<&'static str>,
    pub(crate) warnings: Vec<String>,
    pub(crate) failure: Option<TxnFailure>,
}

pub(crate) type CommitInfo = crate::native::host_catalog::CommitInfo;
type PlannedTxn<T> = crate::native::host_catalog::PlannedTxn<T>;
type ReadDependencies = crate::native::host_catalog::ReadDependencies;
type TxnResult<T> = crate::native::host_catalog::TxnResult<T>;

#[derive(Debug, Clone)]
pub(crate) enum CatalogSyncEvent {
    Written { host: String, path: String },
    Updated { host: String, path: String },
    Removed { host: String, path: String },
    LegacyRetired { host: String, path: String },
}

impl CatalogSyncEvent {
    fn to_json(&self) -> Value {
        match self {
            Self::Written { host, path } => json!({
                "kind": "catalog_written",
                "host": host,
                "path": path,
            }),
            Self::Updated { host, path } => json!({
                "kind": "catalog_updated",
                "host": host,
                "path": path,
            }),
            Self::Removed { host, path } => json!({
                "kind": "catalog_removed",
                "host": host,
                "path": path,
            }),
            Self::LegacyRetired { host, path } => json!({
                "kind": "legacy_line_retired",
                "host": host,
                "path": path,
            }),
        }
    }

    fn human(&self, dry_run: bool, styler: &Styler) -> String {
        let prefix = styler.success_prefix(dry_run);
        match self {
            Self::Written { host, .. } => {
                let verb = if dry_run { "would write" } else { "wrote" };
                format!("  {prefix} {host}  {verb} projects catalog")
            }
            Self::Updated { host, .. } => {
                let verb = if dry_run { "would update" } else { "updated" };
                format!("  {prefix} {host}  {verb} projects catalog")
            }
            Self::Removed { host, .. } => {
                let verb = if dry_run { "would remove" } else { "removed" };
                format!("  {prefix} {host}  {verb} projects catalog")
            }
            Self::LegacyRetired { host, .. } => {
                let verb = if dry_run { "would retire" } else { "retired" };
                format!("  {prefix} {host}  {verb} Sub-projects line")
            }
        }
    }
}

impl SyncReport {
    pub(crate) fn failed(
        dry_run: bool,
        project_count: usize,
        catalogs: Vec<ProjectCatalogRecord>,
        issues: Vec<ScanIssue>,
        failure: TxnFailure,
    ) -> Self {
        Self {
            dry_run,
            project_count,
            next_boundary: None,
            lifecycle_events: Vec::new(),
            catalog_events: Vec::new(),
            catalogs,
            changes: Vec::new(),
            issues,
            commit: None,
            sync_pre: None,
            sync_post: None,
            warnings: Vec::new(),
            failure: Some(failure),
        }
    }

    pub(crate) fn damaged(&self) -> Vec<&ProjectCatalogRecord> {
        self.catalogs
            .iter()
            .filter(|record| record.state == "damaged")
            .collect()
    }

    pub(crate) fn ok(&self) -> bool {
        self.failure.is_none()
            && self.damaged().is_empty()
            && self.issues.is_empty()
    }

    pub(crate) fn exit_code(&self) -> i32 {
        i32::from(!self.ok())
    }

    fn status_update_count(&self) -> usize {
        self.lifecycle_events
            .iter()
            .filter(|event| matches!(event, SyncEvent::Status { .. }))
            .count()
    }

    fn prj_edit_count(&self) -> usize {
        self.lifecycle_events
            .iter()
            .filter(|event| matches!(event, SyncEvent::PrjEdit { .. }))
            .count()
    }

    fn task_schedule_count(&self) -> usize {
        self.lifecycle_events
            .iter()
            .filter_map(|event| match event {
                SyncEvent::TaskSchedules {
                    scheduled_task_count,
                    ..
                } => Some(*scheduled_task_count),
                _ => None,
            })
            .sum()
    }

    fn hoisted_count(&self) -> usize {
        self.lifecycle_events
            .iter()
            .filter(|event| matches!(event, SyncEvent::HoistedSchedule { .. }))
            .count()
    }

    fn prj_spacing_count(&self) -> usize {
        self.lifecycle_events
            .iter()
            .filter(|event| matches!(event, SyncEvent::PrjSpacing { .. }))
            .count()
    }

    fn warning_count(&self) -> usize {
        self.lifecycle_events
            .iter()
            .filter(|event| matches!(event, SyncEvent::Warning { .. }))
            .count()
    }

    pub(crate) fn to_json(&self) -> Value {
        let mut payload = json!({
            "schema_version": SCHEMA_VERSION,
            "ok": self.ok(),
            "command": "sync",
            "dry_run": self.dry_run,
            "next_boundary": self.next_boundary.as_ref(),
            "changed": self.changes.iter().map(|change| change.path.clone()).collect::<Vec<_>>(),
            "changes": self.changes.iter().map(|change| {
                let mut entry = json!({"path": change.path, "action": "update"});
                if self.dry_run {
                    entry["diff"] = Value::String(change.diff());
                }
                entry
            }).collect::<Vec<_>>(),
            "events": events_json(self),
            "catalogs": self.catalogs.iter().map(ProjectCatalogRecord::to_json).collect::<Vec<_>>(),
            "findings": findings_json(self),
            "commit": commit_json(self.commit.as_ref()),
            "sync": sync_json(self.sync_pre, self.sync_post),
            "warnings": self.warnings,
        });
        if let Some(failure) = &self.failure {
            payload["error"] = failure_json(failure);
        }
        payload
    }
}

fn lifecycle_event_json(event: &SyncEvent) -> Value {
    match event {
        SyncEvent::Status {
            project_name,
            from,
            to,
            reason,
        } => json!({
            "kind": "status",
            "project": project_name,
            "from": from,
            "to": to,
            "reason": reason,
        }),
        SyncEvent::PrjEdit {
            project_name,
            action,
            field,
            reason,
        } => json!({
            "kind": "prj_edit",
            "project": project_name,
            "action": match action {
                super::sync::PrjEditAction::Add => "add",
                super::sync::PrjEditAction::Remove => "remove",
            },
            "field": field,
            "reason": reason,
        }),
        SyncEvent::TaskSchedules {
            project_name,
            scheduled,
            future,
            scheduled_task_count,
            removed_hide_count,
            prj_hide_changed,
        } => json!({
            "kind": "task_schedules",
            "project": project_name,
            "scheduled": scheduled,
            "future": future,
            "scheduled_task_count": scheduled_task_count,
            "removed_hide_count": removed_hide_count,
            "prj_hide_changed": prj_hide_changed,
        }),
        SyncEvent::HoistedSchedule {
            project_name,
            scheduled,
        } => json!({
            "kind": "hoisted_schedule",
            "project": project_name,
            "scheduled": scheduled,
        }),
        SyncEvent::PrjSpacing { project_name } => json!({
            "kind": "prj_spacing",
            "project": project_name,
        }),
        SyncEvent::Warning {
            project_name,
            message,
            detail,
        } => json!({
            "kind": "warning",
            "project": project_name,
            "message": message,
            "detail": detail,
        }),
        SyncEvent::CascadeCanceled {
            project_name,
            path,
            tasks,
            in_progress,
            next,
            subprojects,
            subproject_names,
            notes,
            pomodoro_removed,
            dependents_unblocked,
            rows,
        } => json!({
            "kind": "cascade_canceled",
            "project": project_name,
            "path": path,
            "tasks": tasks,
            "in_progress": in_progress,
            "next": next,
            "subprojects": subprojects,
            "subproject_names": subproject_names,
            "notes": notes,
            "pomodoro_links_removed": pomodoro_removed,
            "dependents_unblocked": dependents_unblocked,
            "rows": rows.iter().map(|row| json!({
                "path": slash(&row.path),
                "line": row.line,
                "block_id": row.block_id,
                "text": row.text,
                "lane": row.lane,
                "project": row.project,
                "gmail": row.gmail,
                "ref": row.reference,
            })).collect::<Vec<_>>(),
        }),
        SyncEvent::CascadeRestored {
            project_name,
            path,
            restored,
            still_blocked,
            rows,
        } => json!({
            "kind": "cascade_restored",
            "project": project_name,
            "path": path,
            "restored": restored,
            "still_blocked": still_blocked,
            "rows": rows.iter().map(|row| json!({
                "path": slash(&row.path),
                "line": row.line,
                "block_id": row.block_id,
                "text": row.text,
                "status": row.status.to_string(),
            })).collect::<Vec<_>>(),
        }),
        SyncEvent::CascadeCleared {
            project_name,
            path,
            cleared,
            rows,
        } => json!({
            "kind": "cascade_cleared",
            "project": project_name,
            "path": path,
            "cleared": cleared,
            "rows": rows.iter().map(|row| json!({
                "path": slash(&row.path),
                "line": row.line,
                "block_id": row.block_id,
                "text": row.text,
                "status": row.status.to_string(),
            })).collect::<Vec<_>>(),
        }),
        SyncEvent::ProjectCancelRefused {
            project_name,
            path,
            code,
            message,
            hint,
        } => json!({
            "kind": "project_cancel_refused",
            "project": project_name,
            "path": path,
            "code": code,
            "message": message,
            "hint": hint,
        }),
    }
}

fn events_json(report: &SyncReport) -> Vec<Value> {
    let mut events = Vec::new();
    for event in &report.lifecycle_events {
        events.push(lifecycle_event_json(event));
    }
    for event in &report.catalog_events {
        events.push(event.to_json());
    }
    events
}

fn findings_json(report: &SyncReport) -> Vec<Value> {
    let mut findings = Vec::new();
    for issue in &report.issues {
        findings.push(json!({
            "path": slash(&issue.relative_path),
            "line": issue.line_number,
            "code": "projects_scan_error",
            "message": issue.message,
        }));
    }
    for record in &report.catalogs {
        for issue in &record.issues {
            findings.push(json!({
                "host": record.host,
                "path": record.path,
                "code": issue.code,
                "line": issue.line,
                "message": issue.message,
            }));
        }
    }
    findings
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub(crate) fn commit_json(commit: Option<&CommitInfo>) -> Value {
    match commit {
        Some(commit) => json!({"sha": commit.sha, "subject": commit.subject}),
        None => Value::Null,
    }
}

pub(crate) fn sync_json(
    pre: Option<&'static str>,
    post: Option<&'static str>,
) -> Value {
    match (pre, post) {
        (Some(pre), Some(post)) => json!({"pre": pre, "post": post}),
        _ => Value::Null,
    }
}

pub(crate) fn failure_json(failure: &TxnFailure) -> Value {
    let mut value = json!({
        "code": failure.code,
        "message": failure.message,
        "hint": failure.hint,
    });
    if let Some(kind) = failure.kind {
        value["kind"] = Value::String(kind.to_string());
    }
    value
}

/// Load the vault and refuse a partial view: an unreadable file must never
/// read as an empty child set and delete catalogs.
pub(crate) fn load_complete(vault: &Path) -> Result<VaultSnapshot, TxnFailure> {
    let snapshot = VaultSnapshot::load(vault);
    if let Some(first) = snapshot.io_errors.first() {
        let more = snapshot.io_errors.len() - 1;
        let suffix = if more > 0 {
            format!(" (+{more} more)")
        } else {
            String::new()
        };
        return Err(TxnFailure::new(
            "io",
            format!("the vault scan was incomplete: {first}{suffix}"),
            Some(
                "fix the unreadable paths, then retry; no catalog was written",
            ),
        ));
    }
    Ok(snapshot)
}

pub(crate) struct PurePlan {
    project_count: usize,
    next_boundary: Option<DateTime<Utc>>,
    lifecycle_events: Vec<SyncEvent>,
    issues: Vec<ScanIssue>,
    catalogs: Vec<ProjectCatalogRecord>,
    catalog_events: Vec<CatalogSyncEvent>,
    changes: Vec<ChangedFile>,
    edits: Vec<FileEdit>,
}

fn retained_notes(snapshot: &VaultSnapshot) -> BTreeMap<PathBuf, String> {
    let mut notes = BTreeMap::new();
    for (path, file) in &snapshot.files {
        if let Some(contents) = &file.contents {
            notes.insert(path.clone(), contents.clone());
        }
    }
    notes
}

/// Every Markdown preimage for Stage 0 and the guarded diff: retained bodies
/// plus any other discovered note read from disk (daily, outside dependents).
/// `load_complete` already refused partial views, so a missing body here is
/// read directly; an unreadable file would have failed the load.
fn all_disk_notes(
    snapshot: &VaultSnapshot,
    vault: &Path,
) -> BTreeMap<PathBuf, String> {
    let mut notes = retained_notes(snapshot);
    for path in &snapshot.discovered {
        if notes.contains_key(path) {
            continue;
        }
        // Only Markdown notes participate; discovered is already Markdown,
        // but skip directories defensively.
        if let Some(contents) = snapshot.contents(path) {
            notes.insert(path.clone(), contents.to_string());
            continue;
        }
        let absolute = vault.join(path);
        if let Ok(contents) = std::fs::read_to_string(&absolute) {
            notes.insert(path.clone(), contents);
        }
    }
    notes
}

/// Every Markdown preimage for gesture planning: the same retained plus
/// discovered bodies the sync pipeline plans over.
pub(crate) fn snapshot_notes(
    snapshot: &VaultSnapshot,
    vault: &Path,
) -> BTreeMap<PathBuf, String> {
    all_disk_notes(snapshot, vault)
}

fn daily_relative_path(vault: &Path) -> PathBuf {
    let absolute = crate::native::pomodoro::day_file_for(vault);
    absolute
        .strip_prefix(vault)
        .map(Path::to_path_buf)
        .unwrap_or(absolute)
}

pub(crate) fn scans_for_overlay(
    overlay: &BTreeMap<PathBuf, String>,
    vault: &Path,
    settings: &crate::native::task_status_hooks::TasksSettings,
) -> Vec<FileScan> {
    let mut files: Vec<FileScan> = overlay
        .iter()
        .map(|(relative, contents)| FileScan {
            path: vault.join(relative),
            relative_path: relative.clone(),
            contents: contents.clone(),
            tasks: parse_tasks(contents, settings),
        })
        .collect();
    files.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    files
}

fn project_depth(
    path: &Path,
    by_path: &BTreeMap<PathBuf, (Option<String>, String)>,
    index: &NoteIndex,
) -> usize {
    let mut depth = 0;
    let mut current = path.to_path_buf();
    let mut seen = BTreeSet::new();
    seen.insert(current.clone());
    for _ in 0..32 {
        let Some((parent_target, _)) = by_path.get(&current) else {
            break;
        };
        let Some(target) = parent_target.as_deref() else {
            break;
        };
        let Some(parent) = index.resolve(Some(&current), target) else {
            break;
        };
        if !seen.insert(parent.clone()) {
            break;
        }
        // Only count steps that stay inside the pending set when the
        // caller passes a pending-only map; otherwise count the full walk.
        depth += 1;
        current = parent;
    }
    depth
}

pub(crate) fn refusal_hint(code: &str) -> &'static str {
    match code {
        "malformed_project_task" => {
            "fix the ^prj line to a single open or canceled task"
        }
        "missing_project_task" => "add a ^prj task to the project note",
        "project_parent_cycle" => {
            "break the parent cycle so the tree resolves top-down"
        }
        "project_depth_exceeded" => "reduce nesting to 16 levels or fewer",
        "ambiguous_project_parent" => "use an exact vault-relative parent path",
        "recurring_project_task" => {
            "remove the repeat field from the root ^prj"
        }
        "invalid_project_root" => {
            "ensure the cascade root is an active project note"
        }
        "invalid_cascade_stamp" => {
            "internal error: invalid cascade stamp; retry the sync"
        }
        "daily_read_failed" => "fix the unreadable daily note, then retry",
        _ => "fix the project tree, then retry",
    }
}

fn project_display_name(
    path: &Path,
    by_name: &BTreeMap<PathBuf, String>,
) -> String {
    if let Some(name) = by_name.get(path) {
        return name.clone();
    }
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("project")
        .to_string()
}

#[allow(clippy::too_many_lines)]
fn pure_plan(
    snapshot: &VaultSnapshot,
    vault: &Path,
    today: NaiveDate,
    now: NaiveDateTime,
) -> PurePlan {
    let disk = all_disk_notes(snapshot, vault);
    pure_plan_over(&disk, &disk, snapshot, vault, today, now, None)
}

/// Gesture plan: the same pipeline over `pre_edit` applied to `disk`.
///
/// `pre_edit` is the command's staged `^prj` line rewrite for `root`; the
/// diff base stays `disk` so the `^prj` edit itself is part of the write.
/// When `reopen_root` is set, the root `^prj` line's Blocked state is
/// derived over the post-lifecycle overlay, so the final catalog pass and
/// the commit see the settled line.
pub(crate) fn pure_plan_gesture(
    snapshot: &VaultSnapshot,
    vault: &Path,
    today: NaiveDate,
    now: NaiveDateTime,
    disk: &BTreeMap<PathBuf, String>,
    pre_edit: Option<(&Path, &str)>,
    reopen_root: Option<&Path>,
) -> PurePlan {
    let mut base = disk.clone();
    if let Some((root, contents)) = pre_edit {
        base.insert(root.to_path_buf(), contents.to_string());
    }
    pure_plan_over(
        &base,
        disk,
        snapshot,
        vault,
        today,
        now,
        reopen_root.map(Path::to_path_buf),
    )
}

#[allow(clippy::too_many_arguments)]
fn pure_plan_over(
    base: &BTreeMap<PathBuf, String>,
    disk: &BTreeMap<PathBuf, String>,
    snapshot: &VaultSnapshot,
    vault: &Path,
    today: NaiveDate,
    now: NaiveDateTime,
    reopen_root: Option<PathBuf>,
) -> PurePlan {
    use super::catalog::plan_catalogs;
    use super::model::PrjTaskState;
    use crate::native::task_cancel::DailyReadState;
    let index = snapshot.index();
    let tasks_settings =
        crate::native::task_status_hooks::read_tasks_settings(vault);
    let note_settings = note_tasks::read_settings(vault);
    let stamp = task_log_stamp::task_log_stamp(now);
    let daily_path = daily_relative_path(vault);

    // Stage 0: cascades for every pending edge (ancestors first), then the
    // always-on restore pass, all over one overlay with one stamp.
    // `base` is the planning preimage (a gesture pre-edit applied for
    // commands); `disk` stays the diff base so that edit is written too.
    let mut overlay_stage: BTreeMap<PathBuf, String> = base.clone();
    let mut stage_events: Vec<SyncEvent> = Vec::new();
    let mut stage_issues: Vec<ScanIssue> = Vec::new();
    let mut refused_roots: BTreeSet<PathBuf> = BTreeSet::new();

    // Pending edges from the planning preimages: a canceled `^prj` whose
    // frontmatter status is not yet canceled.
    let mut pending: Vec<(PathBuf, String, Option<String>)> = Vec::new();
    let mut name_by_path: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut parent_by_path: BTreeMap<PathBuf, (Option<String>, String)> =
        BTreeMap::new();
    for (path, contents) in base {
        if is_archive_path(path) {
            continue;
        }
        let mut file_issues = Vec::new();
        let Some(project) = super::scan::parse_project_at(
            path,
            contents,
            today,
            &mut file_issues,
        ) else {
            continue;
        };
        name_by_path.insert(path.clone(), project.name.clone());
        parent_by_path.insert(
            path.clone(),
            (project.parent_target.clone(), project.name.clone()),
        );
        if file_issues.is_empty()
            && project.prj_task.state == PrjTaskState::Canceled
            && !project.status.is_canceled()
        {
            pending.push((
                path.clone(),
                project.name.clone(),
                project.parent_target.clone(),
            ));
        }
    }
    // Ancestors first so a parent cascade composes with its children in
    // one pass; ties break by path for determinism.
    pending.sort_by(|left, right| {
        let left_depth = project_depth(&left.0, &parent_by_path, &index);
        let right_depth = project_depth(&right.0, &parent_by_path, &index);
        left_depth.cmp(&right_depth).then(left.0.cmp(&right.0))
    });

    for (root, project_name, _) in &pending {
        let scans = scans_for_overlay(&overlay_stage, vault, &tasks_settings);
        let daily_state = match overlay_stage.get(&daily_path) {
            Some(text) => DailyReadState::Present(text.clone()),
            None => DailyReadState::Absent,
        };
        let input = CascadeInput {
            files: &scans,
            note_index: &index,
            roots: vec![root.clone()],
            today,
            stamp: stamp.clone(),
            // The run's one clock, the `now` behind `stamp`: every row the
            // cascade takes (sub-project `^prj` lines included) and every
            // Cancel Log entry share this minute, as does a gesture's own
            // `^prj` pre-edit.
            close_minute: Some(now),
            tasks_settings: &tasks_settings,
            note_settings: &note_settings,
            daily_path: daily_path.clone(),
            daily_state,
            pre_edit: None,
        };
        match project_cancel::plan_cascade(input) {
            Ok(plan) => {
                if plan.postimages.is_empty() {
                    continue;
                }
                let sub_names: Vec<String> =
                    plan.subprojects.iter().map(|path| slash(path)).collect();
                stage_events.push(SyncEvent::CascadeCanceled {
                    project_name: project_name.clone(),
                    path: slash(root),
                    tasks: plan.task_count,
                    in_progress: plan.in_progress_count,
                    next: plan.next_count,
                    subprojects: plan.subprojects.len(),
                    subproject_names: sub_names,
                    notes: plan.note_count,
                    pomodoro_removed: plan.pomodoro_links_removed,
                    dependents_unblocked: plan.dependents_unblocked,
                    rows: plan.rows.clone(),
                });
                for (path, text) in plan.postimages {
                    overlay_stage.insert(path, text);
                }
            }
            Err(refusal) => {
                refused_roots.insert(root.clone());
                let code = refusal.code.as_str().to_string();
                let hint = refusal_hint(&code).to_string();
                stage_events.push(SyncEvent::ProjectCancelRefused {
                    project_name: project_name.clone(),
                    path: slash(&refusal.path),
                    code: code.clone(),
                    message: refusal.message.clone(),
                    hint: hint.clone(),
                });
                stage_issues.push(ScanIssue::path(
                    refusal.path.clone(),
                    format!(
                        "project cascade refused ({code}): {} — {hint}",
                        refusal.message
                    ),
                ));
            }
        }
    }

    // Restore invariant over the post-cascade overlay: reopen every
    // pristine entry whose named project is open, clear residue on open
    // rows, never write `[unblocked::]`.
    {
        let scans = scans_for_overlay(&overlay_stage, vault, &tasks_settings);
        let input = RestoreInput {
            files: &scans,
            note_index: &index,
            today,
            tasks_settings: &tasks_settings,
        };
        let plan = project_cancel::plan_restore(input);
        if !plan.postimages.is_empty() {
            // Refresh display names from the post-cascade overlay so
            // reopened projects report their current names.
            let mut restore_names: BTreeMap<PathBuf, String> = BTreeMap::new();
            for (path, contents) in &overlay_stage {
                if is_archive_path(path) {
                    continue;
                }
                let mut file_issues = Vec::new();
                if let Some(project) = super::scan::parse_project_at(
                    path,
                    contents,
                    today,
                    &mut file_issues,
                ) {
                    restore_names.insert(path.clone(), project.name.clone());
                }
            }
            for (path, text) in &plan.postimages {
                overlay_stage.insert(path.clone(), text.clone());
            }
            // Group restored and cleared rows per project so each one
            // reports its own human line and JSON event.
            let mut restored_by_project: BTreeMap<PathBuf, Vec<_>> =
                BTreeMap::new();
            for row in &plan.rows {
                restored_by_project
                    .entry(row.project.clone())
                    .or_default()
                    .push(row.clone());
            }
            let mut cleared_by_project: BTreeMap<PathBuf, Vec<_>> =
                BTreeMap::new();
            for row in &plan.cleared {
                cleared_by_project
                    .entry(row.project.clone())
                    .or_default()
                    .push(row.clone());
            }
            let mut restore_paths: BTreeSet<PathBuf> = BTreeSet::new();
            for path in restored_by_project.keys() {
                restore_paths.insert(path.clone());
            }
            for path in cleared_by_project.keys() {
                restore_paths.insert(path.clone());
            }
            let mut restore_paths: Vec<PathBuf> =
                restore_paths.into_iter().collect();
            restore_paths.sort();
            for path in restore_paths {
                let project_name = project_display_name(&path, &restore_names);
                let path_slash = slash(&path);
                if let Some(rows) = restored_by_project.remove(&path) {
                    let still_blocked =
                        rows.iter().filter(|row| row.status == '?').count();
                    stage_events.push(SyncEvent::CascadeRestored {
                        project_name: project_name.clone(),
                        path: path_slash.clone(),
                        restored: rows.len(),
                        still_blocked,
                        rows,
                    });
                }
                if let Some(rows) = cleared_by_project.remove(&path) {
                    stage_events.push(SyncEvent::CascadeCleared {
                        project_name,
                        path: path_slash,
                        cleared: rows.len(),
                        rows,
                    });
                }
            }
        }
    }

    // Parse every project again from the post-cascade overlay so status
    // flips, `#hide`, schedules, and catalogs see the cascade state.
    // Malformed or duplicate `^prj` prevents that project's lifecycle
    // edits but still contributes a warning row to its parent and its own
    // catalog. Refused trees keep their pending status: no lifecycle
    // edits for the refused root.
    let notes = overlay_stage.clone();
    let mut files: Vec<(PathBuf, String, Project, bool)> = Vec::new();
    let mut issues: Vec<ScanIssue> = stage_issues;
    let mut project_count = 0;
    for (path, contents) in &notes {
        let mut file_issues = Vec::new();
        let Some(project) = super::scan::parse_project_at(
            path,
            contents,
            today,
            &mut file_issues,
        ) else {
            continue;
        };
        // Only project notes have lifecycle work; areas are catalog-only.
        // `parse_project` returns `None` for non-projects.
        project_count += 1;
        let mut can_plan = file_issues.is_empty();
        if refused_roots.contains(path) {
            can_plan = false;
        }
        issues.extend(file_issues);
        files.push((path.clone(), contents.clone(), project, can_plan));
    }
    // Display names for cascade events that fired before the second parse
    // stay as captured; refresh the refused-name fallback map for later.
    let parked: Vec<ParkedNote> = notes
        .iter()
        .filter_map(|(path, contents)| ParkedNote::parse(path, contents))
        .collect();
    add_parked_tasks(
        files.iter_mut().map(|(_, _, project, _)| project),
        &parked,
        &index,
        today,
    );
    let _ = name_by_path;
    let _ = parent_by_path;
    let next_boundary = files
        .iter()
        .flat_map(|(_, _, project, _)| {
            project
                .scheduled
                .iter()
                .map(|schedule| schedule.date)
                .chain(
                    project
                        .task_lines
                        .iter()
                        .filter_map(|task| task.scheduled_date),
                )
        })
        .filter(|date| *date > today)
        .min()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .and_then(bob_env::local_datetime_to_utc);

    // First catalog pass over the post-cascade overlay: membership and
    // open counts.
    let initial = plan_catalogs(&notes, &index, today);
    let mut open_by_host: BTreeMap<PathBuf, bool> = BTreeMap::new();
    for host in &initial.hosts {
        let has_open = host.rows.iter().any(|row| row.is_open());
        open_by_host.insert(host.host.clone(), has_open);
    }

    // Lifecycle edits for every eligible project. Warnings are reported
    // even when a later overlay edit fails; change events only survive
    // when the overlay succeeds.
    let mut warnings: Vec<SyncEvent> = Vec::new();
    let mut pending_changes: Vec<(PathBuf, String, Vec<ProjectChange>)> =
        Vec::new();
    for (path, _, project, can_plan) in &files {
        if !can_plan {
            continue;
        }
        let has_open = open_by_host.get(path).copied().unwrap_or(false);
        let plan = plan_project_sync_at(project, has_open, today);
        warnings.extend(plan.warnings);
        if plan.changes.is_empty() {
            continue;
        }
        pending_changes.push((
            path.clone(),
            project.name.clone(),
            plan.changes,
        ));
    }

    // Overlay lifecycle edits before the final catalog pass so rows and
    // reporting see the same effective child states. Stage 0 events lead
    // so cascades read before status flips.
    let mut overlay = notes.clone();
    let mut lifecycle_by_path: BTreeMap<PathBuf, Vec<ProjectChange>> =
        BTreeMap::new();
    let mut lifecycle_events: Vec<SyncEvent> = stage_events;
    lifecycle_events.extend(warnings);
    let mut failed_names: BTreeSet<String> = BTreeSet::new();
    for (path, name, changes) in pending_changes {
        let Some(current) = overlay.get(&path).cloned() else {
            continue;
        };
        match super::edits::apply_project_changes(&current, &changes) {
            Ok(next) => {
                overlay.insert(path.clone(), next);
                for change in &changes {
                    lifecycle_events.push(change.event(&name));
                }
                lifecycle_by_path.insert(path, changes);
            }
            Err(message) => {
                issues.push(ScanIssue::path(path.clone(), message));
                failed_names.insert(name);
            }
        }
    }
    let _ = failed_names;

    // A reopened root `^prj` settles to its Blocked state over the
    // post-lifecycle overlay, so the status flip has already made the note
    // recognisable to the project predicates and the final catalog pass
    // sees the settled line.
    if let Some(root) = reopen_root.as_deref() {
        let scans = scans_for_overlay(&overlay, vault, &tasks_settings);
        if let Some((line_index, line)) =
            project_cancel::derive_reopened_prj_line(
                &scans, &index, today, root,
            )
            && let Some(current) = overlay.get(root).cloned()
            && let Some(next) =
                replace_overlay_line(&current, line_index, &line)
        {
            overlay.insert(root.to_path_buf(), next);
        }
    }

    // Final catalog pass over the overlay.
    let final_plan = plan_catalogs(&overlay, &index, today);

    let mut catalogs = Vec::new();
    let mut catalog_events = Vec::new();
    let mut edit_by_path: BTreeMap<PathBuf, String> = BTreeMap::new();
    for host in &final_plan.hosts {
        let path_slash = slash(&host.host);
        let stem = host.stem.clone();
        let kind = match host.kind {
            HostKind::Area => "area",
            HostKind::Project => "project",
        };
        let state = match host.state {
            CatalogState::Current => "current",
            CatalogState::Missing => "missing",
            CatalogState::Stale => "stale",
            CatalogState::Damaged => "damaged",
        };
        let has_edit = host.edit.is_some();
        let overlay_text = overlay.get(&host.host).cloned().unwrap_or_default();
        let before_has = overlay_text.contains("Sub-projects:");
        let after_has = host
            .edit
            .as_ref()
            .map(|edit| edit.after.contains("Sub-projects:"))
            .unwrap_or_else(|| overlay_text.contains("Sub-projects:"));
        let legacy_retired = before_has && !after_has;

        if let Some(edit) = host.edit.as_ref() {
            edit_by_path.insert(host.host.clone(), edit.after.clone());
        }
        // Catalog events from the actual planned transformation.
        if has_edit {
            let event = if matches!(host.state, CatalogState::Missing) {
                CatalogSyncEvent::Written {
                    host: stem.clone(),
                    path: path_slash.clone(),
                }
            } else if host.rows.is_empty() {
                CatalogSyncEvent::Removed {
                    host: stem.clone(),
                    path: path_slash.clone(),
                }
            } else {
                CatalogSyncEvent::Updated {
                    host: stem.clone(),
                    path: path_slash.clone(),
                }
            };
            catalog_events.push(event);
        }
        if legacy_retired {
            catalog_events.push(CatalogSyncEvent::LegacyRetired {
                host: stem.clone(),
                path: path_slash.clone(),
            });
        }

        catalogs.push(ProjectCatalogRecord {
            host: stem,
            path: path_slash,
            kind,
            state: state.to_string(),
            open: host.open,
            blocked: host.blocked,
            warning: host.warning,
            closed: host.closed,
            issues: host
                .issues
                .iter()
                .map(|issue| ProjectCatalogIssue {
                    code: issue.code.to_string(),
                    line: issue.line,
                    message: issue.message.clone(),
                })
                .collect(),
            has_edit,
        });
    }
    // Damaged hosts keep post-lifecycle text: no edit was planned, so the
    // merge below naturally keeps the overlay bytes.

    // Merge lifecycle and catalog postimages into one sorted FileEdit per
    // path. Catalog migration and legacy removal are never separate writes.
    // The diff base is the disk preimage so cascade and restore writes are
    // included alongside lifecycle and catalog edits. For gesture plans the
    // staged `^prj` edit lives in the overlay but not on disk, so it is
    // part of the write too.
    let mut all_paths: BTreeSet<PathBuf> = BTreeSet::new();
    for path in overlay.keys() {
        all_paths.insert(path.clone());
    }
    for path in disk.keys() {
        all_paths.insert(path.clone());
    }
    // Stage 0 may write the daily note and outside dependents in addition
    // to project notes; every written path is guarded and verified.
    let extra_paths: Vec<PathBuf> = overlay
        .keys()
        .filter(|path| !disk.contains_key(*path))
        .cloned()
        .collect();
    for path in extra_paths {
        // A Stage 0 postimage for a path absent from disk would be a new
        // file. The guarded transaction only rewrites retained notes, so
        // drop such postimages rather than silently creating notes.
        overlay.remove(&path);
    }
    let mut edits = Vec::new();
    let mut changes = Vec::new();
    for path in all_paths {
        let Some(original) = disk.get(&path) else {
            continue;
        };
        let post_lifecycle = overlay
            .get(&path)
            .cloned()
            .unwrap_or_else(|| original.clone());
        let final_text =
            edit_by_path.get(&path).cloned().unwrap_or(post_lifecycle);
        if final_text != *original {
            edits.push(FileEdit {
                path: path.clone(),
                before: original.clone(),
                after: final_text.clone(),
            });
            changes.push(ChangedFile {
                path: slash(&path),
                before: original.clone(),
                after: final_text,
            });
        }
    }
    edits.sort_by(|left, right| left.path.cmp(&right.path));
    changes.sort_by(|left, right| left.path.cmp(&right.path));
    catalog_events.sort_by(|left, right| match (left, right) {
        (
            CatalogSyncEvent::Written { host: l, .. }
            | CatalogSyncEvent::Updated { host: l, .. }
            | CatalogSyncEvent::Removed { host: l, .. }
            | CatalogSyncEvent::LegacyRetired { host: l, .. },
            CatalogSyncEvent::Written { host: r, .. }
            | CatalogSyncEvent::Updated { host: r, .. }
            | CatalogSyncEvent::Removed { host: r, .. }
            | CatalogSyncEvent::LegacyRetired { host: r, .. },
        ) => l.cmp(r),
    });

    PurePlan {
        project_count,
        next_boundary,
        lifecycle_events,
        issues,
        catalogs,
        catalog_events,
        changes,
        edits,
    }
}

fn subject(changed: usize) -> String {
    format!("projects: sync lifecycles and catalogs ({changed} notes)")
}

/// Replace one logical line while keeping its line ending.
fn replace_overlay_line(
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

#[derive(Debug)]
pub(crate) struct SyncContext {
    project_count: usize,
    next_boundary: Option<DateTime<Utc>>,
    lifecycle_events: Vec<SyncEvent>,
    catalogs: Vec<ProjectCatalogRecord>,
    catalog_events: Vec<CatalogSyncEvent>,
    changes: Vec<ChangedFile>,
    issues: Vec<ScanIssue>,
}

fn planned_txn(
    vault: &Path,
    snapshot: &VaultSnapshot,
    today: NaiveDate,
    plan: PurePlan,
) -> PlannedTxn<SyncContext> {
    planned_txn_with_subject(vault, snapshot, today, plan, None, "project sync")
}

/// Gesture transaction: the same guarded install with a caller-chosen
/// commit subject and kind. When `drop_edits` is set the plan's events,
/// catalogs, and issues are kept for reporting but nothing is installed,
/// so a refused cascade writes nothing while still exiting 1.
pub(crate) fn planned_txn_with_subject(
    vault: &Path,
    snapshot: &VaultSnapshot,
    today: NaiveDate,
    plan: PurePlan,
    subject_override: Option<String>,
    kind: &'static str,
) -> PlannedTxn<SyncContext> {
    planned_txn_inner(
        vault,
        snapshot,
        today,
        plan,
        subject_override,
        kind,
        false,
    )
}

pub(crate) fn planned_txn_refused(
    vault: &Path,
    snapshot: &VaultSnapshot,
    today: NaiveDate,
    plan: PurePlan,
    subject_override: Option<String>,
    kind: &'static str,
) -> PlannedTxn<SyncContext> {
    planned_txn_inner(
        vault,
        snapshot,
        today,
        plan,
        subject_override,
        kind,
        true,
    )
}

fn planned_txn_inner(
    vault: &Path,
    snapshot: &VaultSnapshot,
    today: NaiveDate,
    plan: PurePlan,
    subject_override: Option<String>,
    kind: &'static str,
    drop_edits: bool,
) -> PlannedTxn<SyncContext> {
    let (files, hosts): (Vec<_>, Vec<PathBuf>) = if drop_edits {
        (Vec::new(), Vec::new())
    } else {
        let files = staged_rewrites(vault, &plan.edits);
        let hosts: Vec<PathBuf> =
            plan.edits.iter().map(|edit| edit.path.clone()).collect();
        (files, hosts)
    };
    let mut deps = ReadDependencies::from_snapshot(snapshot);
    // Stage 0 writes outside retained notes (daily prune, outside
    // dependents). Guard every written preimage so a concurrent edit to the
    // daily note or a dependent refuses with `stale_note` instead of
    // silently overwriting.
    if !drop_edits {
        for edit in &plan.edits {
            deps.insert(edit.path.clone(), Some(edit.before.clone()));
        }
    }
    let subject = subject_override.unwrap_or_else(|| subject(files.len()));
    PlannedTxn {
        subject,
        files,
        appends: Vec::new(),
        removals: Vec::new(),
        deps,
        verify: verify_projects_current(vault.to_path_buf(), hosts, today),
        context: SyncContext {
            project_count: plan.project_count,
            next_boundary: plan.next_boundary,
            lifecycle_events: plan.lifecycle_events,
            catalogs: plan.catalogs,
            catalog_events: plan.catalog_events,
            changes: plan.changes,
            issues: plan.issues,
        },
        kind,
    }
}

fn verify_projects_current(
    vault: PathBuf,
    hosts: Vec<PathBuf>,
    _today: NaiveDate,
) -> Box<dyn FnOnce() -> Result<(), String>> {
    Box::new(move || {
        let snapshot = VaultSnapshot::load(&vault);
        if let Some(error) = snapshot.io_errors.first() {
            return Err(error.clone());
        }
        let now = bob_env::current_datetime_for_tick_boundary(
            bob_env::TickBoundaryKind::ProjectsSyncDate,
        );
        let today = now.date();
        let plan = pure_plan(&snapshot, &vault, today, now);
        // Healthy changed catalogs must be current (or absent after
        // deletion). Preexisting parse issues and intentionally skipped
        // damaged catalogs never trigger a rollback of valid work.
        let damaged: BTreeSet<String> = plan
            .catalogs
            .iter()
            .filter(|record| record.state == "damaged")
            .map(|record| record.path.clone())
            .collect();
        for host in &hosts {
            let key = slash(host);
            let still_stale = plan
                .catalogs
                .iter()
                .any(|record| record.path == key && record.has_edit);
            if still_stale && !damaged.contains(&key) {
                return Err(format!(
                    "{key} is still not current after the write"
                ));
            }
        }
        // Every written path must be settled: replanning must not produce
        // new edits for the same inputs. This covers Stage 0 cascade and
        // restore writes outside project notes (daily, dependents) in
        // addition to catalogs. Parse issues that blocked planning are
        // excluded by construction.
        let replanned: BTreeSet<String> = plan
            .changes
            .iter()
            .map(|change| change.path.clone())
            .collect();
        for host in &hosts {
            let key = slash(host);
            if replanned.contains(&key) {
                return Err(format!(
                    "{key} is still not current after the write"
                ));
            }
        }
        Ok(())
    })
}

pub(crate) fn report_of(
    result: TxnResult<SyncContext>,
    dry_run: bool,
) -> SyncReport {
    let mut catalogs = result.context.catalogs;
    if result.commit.is_some() {
        for record in &mut catalogs {
            if record.has_edit && record.state != "damaged" {
                record.state = "current".to_string();
                record.issues.clear();
                record.has_edit = false;
            }
        }
    }
    SyncReport {
        dry_run,
        project_count: result.context.project_count,
        next_boundary: result.context.next_boundary,
        lifecycle_events: result.context.lifecycle_events,
        catalog_events: result.context.catalog_events,
        catalogs,
        changes: result.context.changes,
        issues: result.context.issues,
        commit: result.commit,
        sync_pre: Some(result.sync_pre),
        sync_post: Some(result.sync_post),
        warnings: result.post_sync_warning.into_iter().collect(),
        failure: None,
    }
}

/// Read-only plan: what a sync would change.
pub(crate) fn dry_run(vault: &Path) -> SyncReport {
    let now = bob_env::current_datetime_for_tick_boundary(
        bob_env::TickBoundaryKind::ProjectsSyncDate,
    );
    let today = now.date();
    let snapshot = match load_complete(vault) {
        Ok(snapshot) => snapshot,
        Err(failure) => {
            return SyncReport::failed(
                true,
                0,
                Vec::new(),
                Vec::new(),
                failure,
            );
        }
    };
    let plan = pure_plan(&snapshot, vault, today, now);
    SyncReport {
        dry_run: true,
        project_count: plan.project_count,
        next_boundary: plan.next_boundary,
        lifecycle_events: plan.lifecycle_events,
        catalog_events: plan.catalog_events,
        catalogs: plan.catalogs,
        changes: plan.changes,
        issues: plan.issues,
        commit: None,
        sync_pre: None,
        sync_post: None,
        warnings: Vec::new(),
        failure: None,
    }
}

/// A staged `^prj` gesture over the locked vault.
///
/// `pre_edit_base` is the root note's disk bytes as seen before the lock;
/// when the locked snapshot disagrees the vault moved under the gesture
/// and the run refuses with `stale_note` instead of clobbering it.
/// `reopen` selects the reopen Blocked derivation and the refusal gate:
/// a cancel gesture writes nothing when any `project_cancel_refused`
/// event fires, while a reopen only gates on a refusal aimed at its root
/// (restore itself never refuses).
pub(crate) struct GestureSpec {
    pub root: PathBuf,
    pub project_name: String,
    pub pre_edit: String,
    pub pre_edit_base: String,
    pub reopen: bool,
    pub kind: &'static str,
}

/// Read-only gesture plan: the authoritative `--dry-run` preview.
///
/// `now` is the caller's tick-boundary instant, so the reported stamp is
/// the stamp the plan used.
pub(crate) fn gesture_dry_run(
    vault: &Path,
    spec: &GestureSpec,
    now: NaiveDateTime,
) -> SyncReport {
    let today = now.date();
    let snapshot = match load_complete(vault) {
        Ok(snapshot) => snapshot,
        Err(failure) => {
            return SyncReport::failed(
                true,
                0,
                Vec::new(),
                Vec::new(),
                failure,
            );
        }
    };
    let disk = all_disk_notes(&snapshot, vault);
    let reopen_root = spec.reopen.then_some(spec.root.as_path());
    let plan = pure_plan_gesture(
        &snapshot,
        vault,
        today,
        now,
        &disk,
        Some((spec.root.as_path(), spec.pre_edit.as_str())),
        reopen_root,
    );
    SyncReport {
        dry_run: true,
        project_count: plan.project_count,
        next_boundary: plan.next_boundary,
        lifecycle_events: plan.lifecycle_events,
        catalog_events: plan.catalog_events,
        catalogs: plan.catalogs,
        changes: plan.changes,
        issues: plan.issues,
        commit: None,
        sync_pre: None,
        sync_post: None,
        warnings: Vec::new(),
        failure: None,
    }
}

/// The command's last word on a locked gesture plan. An error writes
/// nothing. It sees every note the gesture would change.
pub(crate) type GestureCheck<'a> =
    &'a dyn Fn(&[ChangedFile]) -> Result<(), TxnFailure>;

fn gesture_planned_txn(
    vault: &Path,
    snapshot: &VaultSnapshot,
    today: NaiveDate,
    now: NaiveDateTime,
    spec: &GestureSpec,
    check: GestureCheck<'_>,
) -> Result<PlannedTxn<SyncContext>, TxnFailure> {
    let disk = all_disk_notes(snapshot, vault);
    match disk.get(&spec.root) {
        Some(current) if *current == spec.pre_edit_base => {}
        _ => {
            return Err(TxnFailure::new(
                "stale_note",
                format!(
                    "{} changed since the gesture was planned",
                    slash(&spec.root)
                ),
                Some("re-run the command to replan from the latest files"),
            ));
        }
    }
    let reopen_root = spec.reopen.then_some(spec.root.as_path());
    let plan = pure_plan_gesture(
        snapshot,
        vault,
        today,
        now,
        &disk,
        Some((spec.root.as_path(), spec.pre_edit.as_str())),
        reopen_root,
    );
    let root_slash = slash(&spec.root);
    let refused = plan.lifecycle_events.iter().any(|event| {
        matches!(event, SyncEvent::ProjectCancelRefused { path, .. }
            if !spec.reopen || *path == root_slash)
    });
    let subject = gesture_subject(spec, &plan);
    if refused {
        Ok(planned_txn_refused(
            vault,
            snapshot,
            today,
            plan,
            Some(subject),
            spec.kind,
        ))
    } else {
        check(&plan.changes)?;
        Ok(planned_txn_with_subject(
            vault,
            snapshot,
            today,
            plan,
            Some(subject),
            spec.kind,
        ))
    }
}

/// Scoped commit subject from the locked plan: the root cascade or restore
/// counts, so the subject never drifts from what was written.
fn gesture_subject(spec: &GestureSpec, plan: &PurePlan) -> String {
    let root_slash = slash(&spec.root);
    if spec.reopen {
        let restored = plan
            .lifecycle_events
            .iter()
            .filter_map(|event| match event {
                SyncEvent::CascadeRestored { restored, .. } => Some(restored),
                _ => None,
            })
            .sum::<usize>();
        return format!(
            "projects: reopen {}, restoring {}",
            spec.project_name,
            plural(restored, "task", "tasks"),
        );
    }
    let tasks = plan
        .lifecycle_events
        .iter()
        .find_map(|event| match event {
            SyncEvent::CascadeCanceled { path, tasks, .. }
                if *path == root_slash =>
            {
                Some(*tasks)
            }
            _ => None,
        })
        .unwrap_or(0);
    format!(
        "projects: cancel {} with {}",
        spec.project_name,
        plural(tasks, "task", "tasks"),
    )
}

/// Locked gesture run: one guarded transaction with one scoped commit.
///
/// `now` is the caller's tick-boundary instant, shared with the reported
/// stamp. `check` runs on the locked plan, just before its first write.
pub(crate) fn gesture_run(
    vault: &Path,
    json_mode: bool,
    offline: bool,
    spec: &GestureSpec,
    now: NaiveDateTime,
    check: GestureCheck<'_>,
) -> SyncReport {
    let child_env = ob::child_env();
    let today = now.date();
    if !offline {
        let result = crate::native::host_catalog::run_locked(
            vault,
            &child_env,
            json_mode,
            spec.kind,
            || {
                gesture_planned_txn(
                    vault,
                    &load_complete(vault)?,
                    today,
                    now,
                    spec,
                    check,
                )
            },
        );
        return match result {
            Ok(result) => report_of(result, false),
            Err(failure) => {
                SyncReport::failed(false, 0, Vec::new(), Vec::new(), failure)
            }
        };
    }
    let _lock = match ob::acquire_lock_waiting(
        std::time::Duration::from_secs(3),
        || {
            if json_mode {
                eprintln!("waiting for another vault maintenance run…");
            } else {
                eprintln!(
                    "  {}",
                    Styler::detect()
                        .dim("waiting for another vault maintenance run…")
                );
            }
        },
    ) {
        Ok(lock) => lock,
        Err(error) => {
            let message = match error {
                ob::LockWaitError::Timeout { path } => format!(
                    "another Bob vault maintenance run is already active (waited on {})",
                    path.display()
                ),
                other => format!(
                    "could not acquire the vault maintenance lock: {other}"
                ),
            };
            return SyncReport::failed(
                false,
                0,
                Vec::new(),
                Vec::new(),
                TxnFailure::new(
                    "lock_busy",
                    message,
                    Some(
                        "wait for the other maintenance run to finish, then retry",
                    ),
                ),
            );
        }
    };
    if let Err(message) = worktree_check(vault, &child_env) {
        return SyncReport::failed(
            false,
            0,
            Vec::new(),
            Vec::new(),
            TxnFailure::new(
                "not_a_worktree",
                message,
                Some("initialize or open the Bob vault as a Git worktree"),
            ),
        );
    }
    let snapshot = match load_complete(vault) {
        Ok(snapshot) => snapshot,
        Err(failure) => {
            return SyncReport::failed(
                false,
                0,
                Vec::new(),
                Vec::new(),
                failure,
            );
        }
    };
    let planned =
        match gesture_planned_txn(vault, &snapshot, today, now, spec, check) {
            Ok(planned) => planned,
            Err(failure) => {
                return SyncReport::failed(
                    false,
                    0,
                    Vec::new(),
                    Vec::new(),
                    failure,
                );
            }
        };
    let project_count = planned.context.project_count;
    let issues = planned.context.issues.clone();
    let catalogs = planned.context.catalogs.clone();
    match apply_and_commit(vault, &child_env, planned) {
        Ok((commit, context)) => report_of(
            TxnResult {
                commit,
                sync_pre: "skipped",
                sync_post: "skipped",
                post_sync_warning: None,
                context,
            },
            false,
        ),
        Err(failure) => {
            SyncReport::failed(false, project_count, catalogs, issues, failure)
        }
    }
}

/// The lock-free core: plan from the current vault, guard, apply, and
/// commit. The caller holds the maintenance lock and owns any sync cycles.
pub(crate) fn sync_with_existing_lock(
    vault: &Path,
    child_env: &ChildEnv,
) -> SyncReport {
    let now = bob_env::current_datetime_for_tick_boundary(
        bob_env::TickBoundaryKind::ProjectsSyncDate,
    );
    let today = now.date();
    let snapshot = match load_complete(vault) {
        Ok(snapshot) => snapshot,
        Err(failure) => {
            return SyncReport::failed(
                false,
                0,
                Vec::new(),
                Vec::new(),
                failure,
            );
        }
    };
    let plan = pure_plan(&snapshot, vault, today, now);
    let project_count = plan.project_count;
    let issues = plan.issues.clone();
    let catalogs = plan.catalogs.clone();
    let planned = planned_txn(vault, &snapshot, today, plan);
    match apply_and_commit(vault, child_env, planned) {
        Ok((commit, context)) => report_of(
            TxnResult {
                commit,
                sync_pre: "skipped",
                sync_post: "skipped",
                post_sync_warning: None,
                context,
            },
            false,
        ),
        Err(failure) => {
            SyncReport::failed(false, project_count, catalogs, issues, failure)
        }
    }
}

/// Lock-holding settle core for Rust writers and `projects cancel|reopen`.
///
/// Callers already hold the maintenance lock and own any sync cycles. It runs
/// Stage 0 cascades and restores plus the lifecycle and catalog stages in one
/// guarded transaction and returns the full report so callers can repeat the
/// cascade summaries (`cascade_canceled`, `cascade_restored`,
/// `cascade_cleared`) in their own JSON as `project_cascades`.
pub(crate) fn settle_lifecycles(
    vault: &Path,
    child_env: &ChildEnv,
) -> SyncReport {
    sync_with_existing_lock(vault, child_env)
}

/// Cascade lifecycle receipts for commands that settle after their own
/// write. Keep the writer JSON limited to the lifecycle facts it caused.
pub(crate) fn project_cascades(report: &SyncReport) -> Vec<Value> {
    report
        .to_json()
        .get("events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|event| {
            event
                .get("kind")
                .and_then(Value::as_str)
                .is_some_and(|kind| {
                    matches!(
                        kind,
                        "cascade_canceled"
                            | "cascade_restored"
                            | "cascade_cleared"
                    )
                })
        })
        .cloned()
        .collect()
}

/// Standalone real run: identity, lock, pre-sync, plan, guarded write,
/// one scoped commit, post-sync.
pub(crate) fn run_standalone(vault: &Path, json_mode: bool) -> SyncReport {
    run_standalone_inner(vault, json_mode, false)
}

/// Offline standalone run: same guarded transaction without the vault-git
/// pre- and post-sync, for plugin settles.
pub(crate) fn run_offline(vault: &Path, json_mode: bool) -> SyncReport {
    run_standalone_inner(vault, json_mode, true)
}

fn run_standalone_inner(
    vault: &Path,
    json_mode: bool,
    offline: bool,
) -> SyncReport {
    let child_env = ob::child_env();
    let now = bob_env::current_datetime_for_tick_boundary(
        bob_env::TickBoundaryKind::ProjectsSyncDate,
    );
    let today = now.date();
    if !offline {
        let result = crate::native::host_catalog::run_locked(
            vault,
            &child_env,
            json_mode,
            "project sync",
            || {
                let snapshot = load_complete(vault)?;
                let plan = pure_plan(&snapshot, vault, today, now);
                Ok(planned_txn(vault, &snapshot, today, plan))
            },
        );
        return match result {
            Ok(result) => report_of(result, false),
            Err(failure) => {
                SyncReport::failed(false, 0, Vec::new(), Vec::new(), failure)
            }
        };
    }
    // Offline: lock, worktree check, plan, guarded write, one scoped
    // commit. No vault-identity check and no pre/post sync cycles.
    let _lock = match ob::acquire_lock_waiting(
        std::time::Duration::from_secs(3),
        || {
            if json_mode {
                eprintln!("waiting for another vault maintenance run…");
            } else {
                eprintln!(
                    "  {}",
                    Styler::detect()
                        .dim("waiting for another vault maintenance run…")
                );
            }
        },
    ) {
        Ok(lock) => lock,
        Err(error) => {
            let message = match error {
                ob::LockWaitError::Timeout { path } => format!(
                    "another Bob vault maintenance run is already active (waited on {})",
                    path.display()
                ),
                other => format!(
                    "could not acquire the vault maintenance lock: {other}"
                ),
            };
            return SyncReport::failed(
                false,
                0,
                Vec::new(),
                Vec::new(),
                TxnFailure::new(
                    "lock_busy",
                    message,
                    Some(
                        "wait for the other maintenance run to finish, then retry",
                    ),
                ),
            );
        }
    };
    if let Err(message) = worktree_check(vault, &child_env) {
        return SyncReport::failed(
            false,
            0,
            Vec::new(),
            Vec::new(),
            TxnFailure::new(
                "not_a_worktree",
                message,
                Some("initialize or open the Bob vault as a Git worktree"),
            ),
        );
    }
    let snapshot = match load_complete(vault) {
        Ok(snapshot) => snapshot,
        Err(failure) => {
            return SyncReport::failed(
                false,
                0,
                Vec::new(),
                Vec::new(),
                failure,
            );
        }
    };
    let plan = pure_plan(&snapshot, vault, today, now);
    let project_count = plan.project_count;
    let issues = plan.issues.clone();
    let catalogs = plan.catalogs.clone();
    let planned = planned_txn(vault, &snapshot, today, plan);
    // Offline reuses the same guarded installer but reports skipped sync.
    match apply_and_commit(vault, &child_env, planned) {
        Ok((commit, context)) => report_of(
            TxnResult {
                commit,
                sync_pre: "skipped",
                sync_post: "skipped",
                post_sync_warning: None,
                context,
            },
            false,
        ),
        Err(failure) => {
            SyncReport::failed(false, project_count, catalogs, issues, failure)
        }
    }
}

fn worktree_check(vault: &Path, child_env: &ChildEnv) -> Result<(), String> {
    match ob::detect_git_worktree(vault, child_env) {
        Ok(true) => Ok(()),
        Ok(false) | Err(_) => Err(format!(
            "project sync writes require a Git worktree: {}",
            vault.display()
        )),
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Human rendering for `bob projects sync` and the nightly step.
pub(crate) fn print_human(report: &SyncReport) {
    let styler = Styler::detect();
    if let Some(failure) = &report.failure {
        eprintln!("{} {}", styler.red("✗"), failure.message);
        if let Some(hint) = &failure.hint {
            eprintln!("  {}", styler.dim(hint));
        }
    }
    // Damaged catalogs and scan findings go to stdout as `✗` rows so the
    // nightly log shows which host needs attention.
    for record in &report.catalogs {
        if record.state == "damaged" {
            for issue in &record.issues {
                let line = issue
                    .line
                    .map(|line| format!(":{line}"))
                    .unwrap_or_default();
                println!(
                    "{} {}{line} [{}] {}",
                    styler.red("✗"),
                    record.path,
                    issue.code,
                    issue.message
                );
            }
        }
    }
    for issue in &report.issues {
        let path = slash(&issue.relative_path);
        let line = issue
            .line_number
            .map(|line| format!(":{line}"))
            .unwrap_or_default();
        println!("{} {path}{line} {}", styler.red("✗"), issue.message);
    }
    if report.dry_run {
        let width = report
            .lifecycle_events
            .iter()
            .map(|event| match event {
                SyncEvent::Status { project_name, .. }
                | SyncEvent::PrjEdit { project_name, .. }
                | SyncEvent::TaskSchedules { project_name, .. }
                | SyncEvent::HoistedSchedule { project_name, .. }
                | SyncEvent::PrjSpacing { project_name, .. }
                | SyncEvent::Warning { project_name, .. }
                | SyncEvent::CascadeCanceled { project_name, .. }
                | SyncEvent::CascadeRestored { project_name, .. }
                | SyncEvent::CascadeCleared { project_name, .. }
                | SyncEvent::ProjectCancelRefused { project_name, .. } => {
                    project_name.len()
                }
            })
            .max()
            .unwrap_or(0)
            .max(
                report
                    .catalog_events
                    .iter()
                    .map(|event| match event {
                        CatalogSyncEvent::Written { host, .. }
                        | CatalogSyncEvent::Updated { host, .. }
                        | CatalogSyncEvent::Removed { host, .. }
                        | CatalogSyncEvent::LegacyRetired { host, .. } => {
                            host.len()
                        }
                    })
                    .max()
                    .unwrap_or(0),
            );
        for event in &report.lifecycle_events {
            println!("{}", render_lifecycle(event, width, true, &styler));
        }
        for event in &report.catalog_events {
            println!("{}", event.human(true, &styler));
        }
        for change in &report.changes {
            print!("{}", color_diff(&change.diff(), &styler));
        }
        let changed = report.changes.len();
        if changed == 0 && report.failure.is_none() {
            println!("{} projects catalogs are current", styler.green("✓"));
        } else if changed > 0 {
            println!(
                "{}",
                styler.yellow(&format!(
                    "dry run: {} would change; nothing was written",
                    plural(changed, "note", "notes")
                ))
            );
        }
        return;
    }
    if report.failure.is_some() {
        return;
    }
    let width = report
        .lifecycle_events
        .iter()
        .map(|event| match event {
            SyncEvent::Status { project_name, .. }
            | SyncEvent::PrjEdit { project_name, .. }
            | SyncEvent::TaskSchedules { project_name, .. }
            | SyncEvent::HoistedSchedule { project_name, .. }
            | SyncEvent::PrjSpacing { project_name, .. }
            | SyncEvent::Warning { project_name, .. }
            | SyncEvent::CascadeCanceled { project_name, .. }
            | SyncEvent::CascadeRestored { project_name, .. }
            | SyncEvent::CascadeCleared { project_name, .. }
            | SyncEvent::ProjectCancelRefused { project_name, .. } => {
                project_name.len()
            }
        })
        .max()
        .unwrap_or(0)
        .max(
            report
                .catalog_events
                .iter()
                .map(|event| match event {
                    CatalogSyncEvent::Written { host, .. }
                    | CatalogSyncEvent::Updated { host, .. }
                    | CatalogSyncEvent::Removed { host, .. }
                    | CatalogSyncEvent::LegacyRetired { host, .. } => {
                        host.len()
                    }
                })
                .max()
                .unwrap_or(0),
        );
    for event in &report.lifecycle_events {
        let rendered = render_lifecycle(event, width, false, &styler);
        if !rendered.is_empty() {
            println!("{rendered}");
        }
    }
    for event in &report.catalog_events {
        println!("{}", event.human(false, &styler));
    }
    match &report.commit {
        Some(commit) => {
            println!(
                "{} synced {} ({})",
                styler.green("✓"),
                plural(report.changes.len(), "note", "notes"),
                short(&commit.sha)
            );
            for change in &report.changes {
                println!("  {}", change.path);
            }
        }
        None if report.damaged().is_empty() && report.issues.is_empty() => {
            println!("{} projects catalogs are current", styler.green("✓"));
        }
        None => {}
    }
    for warning in &report.warnings {
        println!("{} {warning}", styler.yellow("!"));
    }
    // Summary preserves the legacy lifecycle counts.
    let separator = styler.separator();
    let mut summary = format!(
        "{} projects {separator} {} status updated {separator} {} ^prj edited {separator} {} task schedules updated {separator} {} warnings",
        report.project_count,
        report.status_update_count(),
        report.prj_edit_count(),
        report.task_schedule_count(),
        report.warning_count()
    );
    let hoisted = report.hoisted_count();
    if hoisted > 0 {
        summary.push_str(&format!(" {separator} {hoisted} schedules hoisted"));
    }
    let spaced = report.prj_spacing_count();
    if spaced > 0 {
        summary.push_str(&format!(" {separator} {spaced} ^prj lines spaced"));
    }
    let catalog_changed = report
        .catalog_events
        .iter()
        .filter(|event| {
            !matches!(event, CatalogSyncEvent::LegacyRetired { .. })
        })
        .count();
    if catalog_changed > 0 {
        summary.push_str(&format!(
            " {separator} {} catalogs",
            plural(catalog_changed, "catalog", "catalogs")
        ));
    }
    if !report.issues.is_empty() || !report.damaged().is_empty() {
        let errors = report.issues.len() + report.damaged().len();
        summary.push_str(&format!(" {separator} {errors} errors"));
    }
    println!("{summary}");
}

fn render_lifecycle(
    event: &SyncEvent,
    width: usize,
    dry_run: bool,
    styler: &Styler,
) -> String {
    use crate::native::style::pad_right;
    let project_name = match event {
        SyncEvent::Status { project_name, .. }
        | SyncEvent::PrjEdit { project_name, .. }
        | SyncEvent::TaskSchedules { project_name, .. }
        | SyncEvent::HoistedSchedule { project_name, .. }
        | SyncEvent::PrjSpacing { project_name, .. }
        | SyncEvent::Warning { project_name, .. }
        | SyncEvent::CascadeCanceled { project_name, .. }
        | SyncEvent::CascadeRestored { project_name, .. }
        | SyncEvent::CascadeCleared { project_name, .. }
        | SyncEvent::ProjectCancelRefused { project_name, .. } => project_name,
    };
    let padded = pad_right(project_name, width);
    let project_cell = styler.cyan(&padded);
    match event {
        SyncEvent::Status {
            from, to, reason, ..
        } => {
            let prefix = styler.success_prefix(dry_run);
            let verb = if dry_run {
                "would set status"
            } else {
                "status"
            };
            format!(
                "  {prefix} {project_cell}  {verb}: {from} -> {to}  {reason}"
            )
        }
        SyncEvent::PrjEdit {
            action,
            field,
            reason,
            ..
        } => {
            let prefix = styler.success_prefix(dry_run);
            let (verb, preposition) = match (dry_run, action) {
                (true, super::sync::PrjEditAction::Add) => ("would add", "to"),
                (true, super::sync::PrjEditAction::Remove) => {
                    ("would remove", "from")
                }
                (false, super::sync::PrjEditAction::Add) => ("added", "to"),
                (false, super::sync::PrjEditAction::Remove) => {
                    ("removed", "from")
                }
            };
            format!(
                "  {prefix} {project_cell}  {verb} {field} {preposition} ^prj  {reason}"
            )
        }
        SyncEvent::TaskSchedules {
            scheduled,
            future,
            scheduled_task_count,
            removed_hide_count,
            prj_hide_changed,
            ..
        } => {
            let prefix = styler.success_prefix(dry_run);
            let mut lines = Vec::new();
            if *scheduled_task_count > 0 {
                let verb = if dry_run {
                    "would schedule"
                } else {
                    "scheduled"
                };
                let noun = if *scheduled_task_count == 1 {
                    "task"
                } else {
                    "tasks"
                };
                let direction = if *future { "future" } else { "due" };
                lines.push(format!(
                    "  {prefix} {project_cell}  {verb} {scheduled_task_count} {noun} {scheduled}  ^prj scheduled is {direction}"
                ));
            }
            if *removed_hide_count > 0 {
                let verb = if dry_run { "would remove" } else { "removed" };
                let noun = if *removed_hide_count == 1 {
                    "task"
                } else {
                    "tasks"
                };
                lines.push(format!(
                    "  {prefix} {project_cell}  {verb} #hide from {removed_hide_count} {noun}  task schedules replace #hide"
                ));
            }
            if *prj_hide_changed {
                let verb = if dry_run {
                    "would normalize"
                } else {
                    "normalized"
                };
                lines.push(format!(
                    "  {prefix} {project_cell}  {verb} #hide on ^prj  scheduled {scheduled}"
                ));
            }
            lines.join("\n")
        }
        SyncEvent::HoistedSchedule { scheduled, .. } => {
            let prefix = styler.success_prefix(dry_run);
            let verb = if dry_run { "would hoist" } else { "hoisted" };
            format!(
                "  {prefix} {project_cell}  {verb} scheduled {scheduled} onto ^prj  leftover frontmatter"
            )
        }
        SyncEvent::PrjSpacing { .. } => {
            let prefix = styler.success_prefix(dry_run);
            let verb = if dry_run {
                "would add blank line above ^prj"
            } else {
                "added blank line above ^prj"
            };
            format!("  {prefix} {project_cell}  {verb}  property card spacing")
        }
        SyncEvent::Warning {
            message, detail, ..
        } => {
            let prefix = styler.warning_prefix();
            format!("  {prefix} {project_cell}  {message}  {detail}")
        }
        SyncEvent::CascadeCanceled {
            tasks,
            in_progress,
            next,
            ..
        } => {
            let prefix = styler.success_prefix(dry_run);
            let task_noun = if *tasks == 1 { "task" } else { "tasks" };
            let mut tail = String::new();
            match (*in_progress, *next) {
                (0, 0) => {}
                (in_progress, 0) => {
                    tail = format!(" ({in_progress} In Progress)");
                }
                (0, next) => {
                    tail = format!(" ({next} Next)");
                }
                (in_progress, next) => {
                    tail =
                        format!(" ({in_progress} In Progress · {next} Next)");
                }
            }
            if dry_run {
                format!(
                    "  {prefix} {project_cell}  ⊘ would cancel · would take {tasks} open {task_noun} with it{tail}"
                )
            } else {
                format!(
                    "  {prefix} {project_cell}  ⊘ canceled · took {tasks} open {task_noun} with it{tail}"
                )
            }
        }
        SyncEvent::CascadeRestored {
            restored,
            still_blocked,
            ..
        } => {
            let prefix = styler.success_prefix(dry_run);
            let task_noun = if *restored == 1 { "task" } else { "tasks" };
            if dry_run {
                format!(
                    "  {prefix} {project_cell}  ↺ would reopen · would restore {restored} {task_noun} · {still_blocked} still Blocked"
                )
            } else {
                format!(
                    "  {prefix} {project_cell}  ↺ reopened · restored {restored} {task_noun} · {still_blocked} still Blocked"
                )
            }
        }
        SyncEvent::CascadeCleared { cleared, .. } => {
            let prefix = styler.success_prefix(dry_run);
            if dry_run {
                format!(
                    "  {prefix} {project_cell}  · would clear {cleared} rescued tasks' project-cancel entries"
                )
            } else {
                format!(
                    "  {prefix} {project_cell}  · cleared {cleared} rescued tasks' project-cancel entries"
                )
            }
        }
        SyncEvent::ProjectCancelRefused {
            code,
            message,
            hint,
            ..
        } => {
            let prefix = styler.warning_prefix();
            format!("  {prefix} {project_cell}  {code} {message}  {hint}")
        }
    }
}

pub(crate) fn short(sha: &str) -> &str {
    &sha[..sha.len().min(9)]
}

/// Nightly step adapter: run the lock-free core once and print the
/// human summary. A damaged host or a failed write fails the step; a
/// current vault writes and commits nothing.
pub(crate) fn nightly_step(vault: &Path, child_env: &ChildEnv) -> i32 {
    let report = sync_with_existing_lock(vault, child_env);
    print_human(&report);
    report.exit_code()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(vault: &Path, name: &str, contents: &str) {
        let path = vault.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, contents).expect("write fixture");
    }

    #[test]
    fn plan_then_mutate_refuses_stale_preimage_without_commit() {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path();
        write(
            vault,
            "Parent.md",
            "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task Parent ^prj\n",
        );
        write(
            vault,
            "Kid.md",
            "---\ntype: [[project]]\nstatus: wip\nparent: \"[[Parent]]\"\n---\n- [ ] #task Kid ^prj\n",
        );
        let snapshot = VaultSnapshot::load(vault);
        assert!(snapshot.io_errors.is_empty());
        let today = NaiveDate::from_ymd_opt(2026, 7, 10).unwrap();
        let now = today.and_hms_opt(12, 0, 0).expect("noon");
        let plan = pure_plan(&snapshot, vault, today, now);
        assert!(!plan.edits.is_empty(), "catalog write must be planned");

        // Mutate one planned file plus a read-only child dependency before
        // install. The guarded writer must refuse with stale_note, leave
        // the newer bytes in place, change nothing else, and commit nothing.
        let planned_path = plan.edits[0].path.clone();
        let planned_abs = vault.join(&planned_path);
        let before = fs::read_to_string(&planned_abs).unwrap();
        fs::write(&planned_abs, format!("{before}\n")).unwrap();
        let child_abs = vault.join("Kid.md");
        let child_before = fs::read_to_string(&child_abs).unwrap();
        fs::write(&child_abs, format!("{child_before}\n")).unwrap();

        let planned = planned_txn(vault, &snapshot, today, plan);
        let child_env = ob::child_env();
        let result = apply_and_commit(vault, &child_env, planned);
        let failure = result.expect_err("stale preimage must fail");
        assert_eq!(failure.code, "stale_note");
        // Newer edits survive and no scoped commit is made.
        assert!(fs::read_to_string(&planned_abs).unwrap().ends_with('\n'));
        assert!(fs::read_to_string(&child_abs).unwrap().ends_with('\n'));
        assert!(failure.message.contains("changed on disk after planning"));
    }
}
