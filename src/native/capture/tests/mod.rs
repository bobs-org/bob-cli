//! Shared fixtures for capture unit tests.
use super::*;

use std::num::NonZeroUsize;

// Grammar helpers now live in `capture_language`; these tests keep
// exercising them through `bob capture` so the move stays behavior
// preserving.
pub(crate) use crate::native::capture_language::{
    extract_terminal_markers, normalize_task_text, parse_priority_token,
    parse_retired_priority_token, parse_schedule_token, tokenize_with_spans,
};

const TASK: &str = "- [ ] #task new thing [created::2026-06-15]";
const BULLET: &str = "- new idea [created::2026-06-15]";

fn parse_capture_text(
    raw_text: &str,
    forced_route: Option<&str>,
) -> Result<ParsedCaptureText, CaptureError> {
    super::parse_capture_text(raw_text, forced_route, None)
}

/// The section-bullet planner against a note called `note.md`.
fn plan_bullet(
    contents: &str,
    selector: Option<&str>,
    exact: bool,
) -> Result<BulletInsertion, CaptureError> {
    super::plan_bullet_insertion(contents, BULLET, selector, exact, "note.md")
}

fn insert_bullet_line_with(
    contents: &str,
    bullet_line: &str,
    selector: Option<&str>,
    exact: bool,
) -> (String, Placement) {
    let insertion = super::plan_bullet_insertion(
        contents,
        bullet_line,
        selector,
        exact,
        "note.md",
    )
    .expect("section bullet plans");
    (insertion.updated, insertion.placement)
}

fn insert_bullet_line(
    contents: &str,
    bullet_line: &str,
    section_prefix: Option<&str>,
) -> (String, Placement) {
    insert_bullet_line_with(contents, bullet_line, section_prefix, false)
}

/// Give each relation label a sentence, so a draft may use it.
pub(in crate::native::capture) fn describe_labels(
    vault: &Path,
    labels: &[&str],
) {
    let events = labels
        .iter()
        .map(|label| {
            let event = serde_json::json!({
                "v": 1,
                "ts": "2026-10-01T09:00:00-04:00",
                "host": "fixture",
                "kind": "relation_label.describe",
                "key": label,
                "name": label,
                "description": format!("What {label} means."),
                "via": "test",
            });
            format!("{event}\n")
        })
        .collect::<String>();
    let journal = vault.join(".bob/relations/fixture.jsonl");
    std::fs::create_dir_all(journal.parent().expect("journal folder"))
        .expect("create journal folder");
    std::fs::write(journal, events).expect("write label journal");
}

mod agent_signature;
mod album_index;
mod assembly;
mod clip_sites;
mod close_after;
mod commit;
mod draft_backward;
mod draft_forward;
mod grammar;
mod note_stamp_gate;
mod notes_task_edits;
mod placement;
mod preview_context;
mod preview_marks;
mod preview_todos;
mod project_links;
mod project_relations;
mod project_rows;
mod question_close;
mod req_birth_gate;
mod sase_blocks;
mod section_create;
mod started;
mod template;
mod type_marker;
mod unresolved_links;
