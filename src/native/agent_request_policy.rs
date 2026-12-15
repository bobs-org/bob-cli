//! Agent request capture eligibility policy: which new-task shapes may take
//! `%a`.
//!
//! Owned here so capture, `capture-parse` diagnostics, and completion share
//! one decision and wording, mirroring the `%o` off-clock policy. The lexer
//! stays in `capture_language::directive`; shape mapping lives in the
//! directive-neutral `capture_shape` helper.

use crate::native::capture_language::{EditorItemParse, ParsedCaptureText};
use crate::native::capture_shape::{
    shape_of_editor, shape_of_kind, CaptureShape,
};

/// Pure shape refusal: reject every writer that does not create exactly one
/// ordinary new task on the owning line, plus the new-project refusal.
/// Returns the refusal message, naming what the item actually writes. Has
/// no scope check: a request tag is valid on any task line.
pub(crate) fn reject_shape(parsed: &ParsedCaptureText) -> Option<String> {
    let shape = shape_of_kind(&parsed.kind, parsed.body.trim().is_empty());
    refuse_shape(shape)
}

/// The completion probe has editor semantics rather than a strict capture
/// value. Keep its shape copy in this shared policy so it cannot drift from
/// the writer's refusal wording.
pub(crate) fn reject_editor_shape(item: &EditorItemParse) -> Option<String> {
    let Some(shape) = shape_of_editor(item.mode, item.body.trim().is_empty())
    else {
        return Some(
            "complete the task marker before choosing an Agent directive"
                .to_string(),
        );
    };
    refuse_shape(shape)
}

fn refuse_shape(shape: CaptureShape) -> Option<String> {
    let writes = match shape {
        CaptureShape::NewTask => return None,
        CaptureShape::ExistingTask => {
            return Some(
                crate::native::capture_language::agent_request_existing_task_error(),
            );
        }
        CaptureShape::Project => {
            return Some(
                crate::native::capture_language::agent_request_project_error(),
            );
        }
        CaptureShape::SubBullet => {
            return Some(
                "`%a` tags a new task #agent; this item files under an existing task — edit the task line to add #agent"
                    .to_string(),
            );
        }
        CaptureShape::Bullet => "files a note bullet, not a task",
        CaptureShape::Transfer => "moves tasks, it does not create one",
        CaptureShape::Reference => "files a reference, not a task",
        CaptureShape::Record => "writes a record, not a task",
        CaptureShape::Note => "writes a note, not a task",
        CaptureShape::NotePull => "pulls tasks, it does not create one",
    };
    Some(format!("`%a` tags a new task #agent; this item {writes}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_tasks_take_percent_a() {
        assert_eq!(refuse_shape(CaptureShape::NewTask), None);
        for (shape, needle) in [
            (CaptureShape::ExistingTask, "edits an existing task"),
            (CaptureShape::Project, "creates a project"),
            (CaptureShape::SubBullet, "files under an existing task"),
            (CaptureShape::Bullet, "files a note bullet"),
            (CaptureShape::Transfer, "moves tasks"),
            (CaptureShape::Reference, "files a reference"),
            (CaptureShape::Record, "writes a record"),
            (CaptureShape::Note, "writes a note"),
            (CaptureShape::NotePull, "pulls tasks"),
        ] {
            let message = refuse_shape(shape).expect("refuses");
            assert!(message.starts_with("`%a` tags a new task #agent"));
            assert!(message.contains(needle), "{message}");
        }
    }
}
