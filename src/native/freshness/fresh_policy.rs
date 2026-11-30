//! Fresh-capture eligibility policy: which new-task shapes may take `%f` / `%f0`.
//!
//! Owned by `freshness` so capture, `capture-parse` diagnostics, and the
//! later `complete` phase share one decision and wording. The lexer stays
//! in `capture_language::directive`.

use crate::native::capture_language::{
    CaptureKind, EditorItemParse, EditorMode, ParsedCaptureText,
};

/// Which lane a fresh gesture requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FreshLane {
    Next,
    Ready,
}

impl FreshLane {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Next => "next",
            Self::Ready => "ready",
        }
    }
}

/// The requested lane for a fresh intent.
pub(crate) fn lane_for_ready(ready: bool) -> FreshLane {
    if ready {
        FreshLane::Ready
    } else {
        FreshLane::Next
    }
}

/// Pure shape refusal: reject every writer that does not create exactly one
/// ordinary new task on the owning line. Returns the refusal message, naming
/// what the item actually writes.
pub(crate) fn reject_shape(
    parsed: &ParsedCaptureText,
    fresh_token: &str,
) -> Option<String> {
    let shape = match &parsed.kind {
        CaptureKind::Task | CaptureKind::TaskWithBlockId { .. } => {
            FreshShape::NewTask
        }
        CaptureKind::Pomodoro { .. } if !parsed.body.trim().is_empty() => {
            FreshShape::NewTask
        }
        CaptureKind::Pomodoro { .. }
        | CaptureKind::TaskToggle { .. }
        | CaptureKind::TaskComplete { .. }
        | CaptureKind::PomodoroLink { .. }
        | CaptureKind::PomodoroAdjust { .. }
        | CaptureKind::PomodoroShift { .. }
        | CaptureKind::PomodoroClose { .. }
        | CaptureKind::PomodoroStart { .. }
        | CaptureKind::PomodoroPast { .. }
        | CaptureKind::PomodoroSplit { .. }
        | CaptureKind::PomodoroMerge { .. } => FreshShape::ExistingTask,
        CaptureKind::Bullet { .. } => FreshShape::Bullet,
        CaptureKind::SubBullet { .. } => FreshShape::SubBullet,
        CaptureKind::Transfer { .. } => FreshShape::Transfer,
        CaptureKind::Ref(_) => FreshShape::Reference,
        CaptureKind::RecordNote { .. } | CaptureKind::RecordUpdate { .. } => {
            FreshShape::Record
        }
        CaptureKind::NotebookNote { .. }
        | CaptureKind::NotebookSubNote { .. }
        | CaptureKind::NotebookCreate { .. }
        | CaptureKind::PomodoroNote { .. } => FreshShape::Note,
        CaptureKind::ProjectNote { .. } => FreshShape::Project,
        CaptureKind::NotePull { .. } => FreshShape::NotePull,
    };
    refuse_shape(shape, fresh_token)
}

/// The completion probe has editor semantics rather than a strict capture
/// value. Keep its shape copy in this shared policy so it cannot drift from
/// the writer's refusal wording.
pub(crate) fn reject_editor_shape(
    item: &EditorItemParse,
    fresh_token: &str,
) -> Option<String> {
    let shape = match item.mode {
        EditorMode::Task => FreshShape::NewTask,
        EditorMode::PomodoroTask if !item.body.trim().is_empty() => {
            FreshShape::NewTask
        }
        EditorMode::PomodoroTask
        | EditorMode::TaskToggle
        | EditorMode::TaskComplete
        | EditorMode::PomodoroLink
        | EditorMode::PomodoroAdjust
        | EditorMode::PomodoroShift
        | EditorMode::PomodoroClose
        | EditorMode::PomodoroPast
        | EditorMode::PomodoroSplit
        | EditorMode::PomodoroMerge
        | EditorMode::PomodoroStart
        | EditorMode::TaskDependency
        | EditorMode::TaskGoto => FreshShape::ExistingTask,
        EditorMode::Bullet => FreshShape::Bullet,
        EditorMode::SubBullet => FreshShape::SubBullet,
        EditorMode::TaskMove | EditorMode::TaskMerge => FreshShape::Transfer,
        EditorMode::Ref => FreshShape::Reference,
        EditorMode::RecordNote | EditorMode::RecordUpdate => FreshShape::Record,
        EditorMode::NotebookNote
        | EditorMode::NotebookSubNote
        | EditorMode::NotebookCreate
        | EditorMode::PomodoroNote => FreshShape::Note,
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote => {
            FreshShape::Project
        }
        EditorMode::NotePull => FreshShape::NotePull,
        EditorMode::Incomplete => {
            return Some(
                "complete the task marker before choosing a Fresh directive"
                    .into(),
            )
        }
    };
    refuse_shape(shape, fresh_token)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FreshShape {
    NewTask,
    ExistingTask,
    Bullet,
    SubBullet,
    Transfer,
    Reference,
    Record,
    Note,
    Project,
    NotePull,
}

fn refuse_shape(shape: FreshShape, fresh_token: &str) -> Option<String> {
    match shape {
        FreshShape::NewTask => None,
        FreshShape::ExistingTask => Some(
            crate::native::capture_language::fresh_existing_task_error(
                fresh_token,
            ),
        ),
        FreshShape::Bullet => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item files a note bullet, not a task"
        )),
        FreshShape::SubBullet => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item files under an existing task — press Alt+F on it in Obsidian"
        )),
        FreshShape::Transfer => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item moves tasks, it does not create one"
        )),
        FreshShape::Reference => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item files a reference, not a task"
        )),
        FreshShape::Record => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item writes a record, not a task"
        )),
        FreshShape::Note => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item writes a note, not a task"
        )),
        FreshShape::Project => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item creates a project, not a task"
        )),
        FreshShape::NotePull => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item pulls tasks, it does not create one"
        )),
    }
}

/// Intrinsic scope refusal: recurring, PRE/POST checklist, hidden, and
/// canonical daily-note destinations. `route` is the resolved destination
/// route (lower-cased, without `.md`); `body` is the task body text.
pub(crate) fn reject_scope(
    route: Option<&str>,
    body: &str,
    fresh_token: &str,
) -> Option<String> {
    let lower_body = body.to_ascii_lowercase();
    // Recurring: a repeat field would resurface the task and copy the stamp.
    if lower_body.contains("[repeat::") || lower_body.contains("repeat::") {
        return Some(format!(
            "`{fresh_token}` cannot mark a recurring task fresh; recurring rows resurface on their own"
        ));
    }
    // PRE/POST checklist rows never walk.
    if lower_body.contains("#pre") || lower_body.contains("#post") {
        return Some(format!(
            "`{fresh_token}` cannot mark a PRE/POST checklist row fresh; the walk reviews them in place"
        ));
    }
    // Hidden tasks are out of scope.
    if lower_body.contains("#hide") {
        return Some(format!(
            "`{fresh_token}` cannot mark a hidden task fresh"
        ));
    }
    if let Some(route) = route {
        let lower = route.to_ascii_lowercase();
        // Canonical daily notes hold no walkable tasks.
        let daily_candidate = format!("{lower}.md");
        if crate::native::stats::index::canonical_daily_date(&daily_candidate)
            .is_some()
        {
            return Some(format!(
                "`{fresh_token}` cannot mark a daily-note task fresh; daily notes hold no walkable tasks"
            ));
        }
        // Excluded template/conflict destinations.
        if lower.starts_with("_templates") || lower.starts_with("_conflicts") {
            return Some(format!(
                "`{fresh_token}` cannot mark a task in `{route}` fresh; that folder is outside the walk"
            ));
        }
        if lower == "bank" {
            return Some(format!(
                "`{fresh_token}` cannot mark a bank-hub task fresh; capture money tasks with @cash"
            ));
        }
    }
    None
}

/// `%f0` promotion refusal: a Ready stamp must not ride a link that makes
/// the new task Next. `has_new_task_link` covers a new-task `@route:id`
/// link (body-bearing `:` links); `has_next_promoting_star` covers `*`
/// modifiers whose resolved target is Next or WIP.
pub(crate) fn reject_ready_promotion(
    has_new_task_link: bool,
    has_next_promoting_star: bool,
) -> Option<String> {
    if has_new_task_link || has_next_promoting_star {
        Some(
            "`%f0` keeps the task Ready, but this link makes it Next — use `%f`"
                .to_string(),
        )
    } else {
        None
    }
}
