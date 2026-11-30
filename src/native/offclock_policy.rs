//! Off-clock capture eligibility policy: which new-task shapes may take `%o`.
//!
//! Owned here so capture, `capture-parse` diagnostics, and the later
//! `complete` phase share one decision and wording. The lexer stays in
//! `capture_language::directive`. Shape mapping lives in the
//! directive-neutral `capture_shape` helper alongside the `%f` policy.

use crate::native::capture_language::{EditorItemParse, ParsedCaptureText};
use crate::native::capture_shape::{
    shape_of_editor, shape_of_kind, CaptureShape,
};

/// Pure shape refusal: reject every writer that does not create exactly one
/// ordinary new task on the owning line, plus the decided new-project
/// refusal. Returns the refusal message, naming what the item actually
/// writes. Has no scope check: recurring, PRE/POST, hidden, and daily-note
/// destinations all accept `%o`, because clock tags are valid on any task
/// line.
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
            "complete the task marker before choosing an Off-clock directive"
                .to_string(),
        );
    };
    refuse_shape(shape)
}

fn refuse_shape(shape: CaptureShape) -> Option<String> {
    match shape {
        CaptureShape::NewTask => None,
        CaptureShape::ExistingTask => Some(
            crate::native::capture_language::off_clock_existing_task_error(),
        ),
        CaptureShape::Bullet => Some(
            "`%o` tags a new task off-clock; this item files a note bullet, not a task"
                .to_string(),
        ),
        CaptureShape::SubBullet => Some(
            "`%o` tags a new task off-clock; this item files under an existing task — edit the task line to add #off"
                .to_string(),
        ),
        CaptureShape::Transfer => Some(
            "`%o` tags a new task off-clock; this item moves tasks, it does not create one"
                .to_string(),
        ),
        CaptureShape::Reference => Some(
            "`%o` tags a new task off-clock; this item files a reference, not a task"
                .to_string(),
        ),
        CaptureShape::Record => Some(
            "`%o` tags a new task off-clock; this item writes a record, not a task"
                .to_string(),
        ),
        CaptureShape::Note => Some(
            "`%o` tags a new task off-clock; this item writes a note, not a task"
                .to_string(),
        ),
        CaptureShape::Project => Some(
            crate::native::capture_language::off_clock_project_error(),
        ),
        CaptureShape::NotePull => Some(
            "`%o` tags a new task off-clock; this item pulls tasks, it does not create one"
                .to_string(),
        ),
    }
}
