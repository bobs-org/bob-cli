//! Fresh-capture eligibility policy: which new-task shapes may take `%f` / `%f0`.
//!
//! Owned by `freshness` so capture, `capture-parse` diagnostics, and the
//! later `complete` phase share one decision and wording. The lexer stays
//! in `capture_language::directive`.

use crate::native::capture_language::{EditorItemParse, ParsedCaptureText};
use crate::native::capture_shape::{
    shape_of_editor, shape_of_kind, CaptureShape,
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
    let shape = shape_of_kind(&parsed.kind, parsed.body.trim().is_empty());
    refuse_shape(shape, fresh_token)
}

/// The completion probe has editor semantics rather than a strict capture
/// value. Keep its shape copy in this shared policy so it cannot drift from
/// the writer's refusal wording.
pub(crate) fn reject_editor_shape(
    item: &EditorItemParse,
    fresh_token: &str,
) -> Option<String> {
    let Some(shape) = shape_of_editor(item.mode, item.body.trim().is_empty())
    else {
        return Some(
            "complete the task marker before choosing a Fresh directive".into(),
        );
    };
    refuse_shape(shape, fresh_token)
}

fn refuse_shape(shape: CaptureShape, fresh_token: &str) -> Option<String> {
    match shape {
        CaptureShape::NewTask => None,
        CaptureShape::ExistingTask => Some(
            crate::native::capture_language::fresh_existing_task_error(
                fresh_token,
            ),
        ),
        CaptureShape::Bullet => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item files a note bullet, not a task"
        )),
        CaptureShape::SubBullet => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item files under an existing task — press Alt+F on it in Obsidian"
        )),
        CaptureShape::Transfer => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item moves tasks, it does not create one"
        )),
        CaptureShape::Reference => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item files a reference, not a task"
        )),
        CaptureShape::Record => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item writes a record, not a task"
        )),
        CaptureShape::Note => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item writes a note, not a task"
        )),
        CaptureShape::Project => Some(format!(
            "`{fresh_token}` marks a new task fresh; this item creates a project, not a task"
        )),
        CaptureShape::NotePull => Some(format!(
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

/// `%f0` promotion refusal: a Ready stamp must not ride a `*` modifier
/// that makes the new task Next.
pub(crate) fn reject_ready_promotion(
    has_next_promoting_star: bool,
) -> Option<String> {
    if has_next_promoting_star {
        Some(
            "`%f0` keeps the task Ready, but this link makes it Next — use `%f`"
                .to_string(),
        )
    } else {
        None
    }
}

/// A fresh new-task link is rewritten without its Pomodoro destination, so
/// report any modifier whose meaning depends on that destination before the
/// capture planner inspects or changes the ledger.
pub(crate) fn reject_link_modifiers(
    fresh_token: &str,
    has_start: bool,
    has_close: bool,
    has_pomodoro_name: bool,
) -> Option<String> {
    let modifier = if has_start {
        "`=<X>`"
    } else if has_close {
        "`=x`"
    } else if has_pomodoro_name {
        "`#<pomodoro>`"
    } else {
        return None;
    };
    Some(format!(
        "`{fresh_token}` writes `@route:id` as `@route^id`, so it cannot be combined with {modifier}; drop one of them"
    ))
}

#[cfg(test)]
mod tests {
    use super::reject_link_modifiers;

    #[test]
    fn fresh_link_modifier_refusals_name_token_and_modifier_in_order() {
        for (start, close, name, modifier) in [
            (true, false, false, "`=<X>`"),
            (false, true, false, "`=x`"),
            (false, false, true, "`#<pomodoro>`"),
        ] {
            let message = reject_link_modifiers("%f0", start, close, name)
                .expect("modifier refusal");
            assert!(message.contains("`%f0`"), "{message}");
            assert!(message.contains(modifier), "{message}");
            assert!(
                message.contains("`@route:id` as `@route^id`"),
                "{message}"
            );
        }
        assert_eq!(
            reject_link_modifiers("%f", true, true, true).as_deref(),
            Some("`%f` writes `@route:id` as `@route^id`, so it cannot be combined with `=<X>`; drop one of them")
        );
    }

    #[test]
    fn fresh_link_without_modifiers_is_accepted() {
        assert_eq!(reject_link_modifiers("%f", false, false, false), None);
    }
}
