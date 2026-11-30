//! Fresh-capture eligibility policy: which new-task shapes may take `%f` / `%f0`.
//!
//! Owned by `freshness` so capture, `capture-parse` diagnostics, and the
//! later `complete` phase share one decision and wording. The lexer stays
//! in `capture_language::directive`.

use crate::native::capture_language::{CaptureKind, ParsedCaptureText};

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
    // Existing-task selectors and session operations.
    match &parsed.kind {
        CaptureKind::Task | CaptureKind::TaskWithBlockId { .. } => {}
        CaptureKind::Pomodoro { .. } => {
            // Body-bearing Pomodoro tasks are new-task links and compose;
            // solo links are refused by the caller (they have empty bodies).
            if parsed.body.trim().is_empty() {
                return Some(
                    crate::native::capture_language::fresh_existing_task_error(
                        fresh_token,
                    ),
                );
            }
        }
        CaptureKind::Bullet { .. } => {
            return Some(format!(
                "`{fresh_token}` marks a new task fresh; this item files a note bullet, not a task"
            ));
        }
        CaptureKind::SubBullet { .. } => {
            return Some(format!(
                "`{fresh_token}` marks a new task fresh; this item files under an existing task — press Alt+F on it in Obsidian"
            ));
        }
        CaptureKind::TaskToggle { .. }
        | CaptureKind::TaskComplete { .. }
        | CaptureKind::PomodoroLink { .. }
        | CaptureKind::PomodoroAdjust { .. }
        | CaptureKind::PomodoroShift { .. }
        | CaptureKind::PomodoroClose { .. }
        | CaptureKind::PomodoroStart { .. }
        | CaptureKind::PomodoroPast { .. }
        | CaptureKind::PomodoroSplit { .. }
        | CaptureKind::PomodoroMerge { .. } => {
            return Some(
                crate::native::capture_language::fresh_existing_task_error(
                    fresh_token,
                ),
            );
        }
        CaptureKind::Transfer { .. } => {
            return Some(format!(
                "`{fresh_token}` marks a new task fresh; this item moves tasks, it does not create one"
            ));
        }
        CaptureKind::Ref(_) => {
            return Some(format!(
                "`{fresh_token}` marks a new task fresh; this item files a reference, not a task"
            ));
        }
        CaptureKind::RecordNote { .. } | CaptureKind::RecordUpdate { .. } => {
            return Some(format!(
                "`{fresh_token}` marks a new task fresh; this item writes a record, not a task"
            ));
        }
        CaptureKind::NotebookNote { .. }
        | CaptureKind::NotebookSubNote { .. }
        | CaptureKind::NotebookCreate { .. }
        | CaptureKind::PomodoroNote { .. } => {
            return Some(format!(
                "`{fresh_token}` marks a new task fresh; this item writes a note, not a task"
            ));
        }
        CaptureKind::ProjectNote { .. } => {
            return Some(format!(
                "`{fresh_token}` marks a new task fresh; this item creates a project, not a task"
            ));
        }
        CaptureKind::NotePull { .. } => {
            return Some(format!(
                "`{fresh_token}` marks a new task fresh; this item pulls tasks, it does not create one"
            ));
        }
    }
    // Child notes, drawers, and requirements ride the new task; they compose
    // rather than refuse. Records, notebooks, and references above already
    // refused. `%l` / `%n` compose at the item level but refuse as task
    // writers when they claim the item: those kinds already returned.
    None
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
