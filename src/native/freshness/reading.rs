//! Which tasks the REF review group gathers (`docs/freshness.md` §4).
//!
//! Bob and bob-ledger-tools both run
//! `tests/fixtures/freshness_ref/vectors.json`.

use crate::native::{
    dataview::{parse_details, RichTask, TaskFormat},
    task_instants::mask_inline_code,
};

const READING_TAG: &str = "#ref";
const READING_BLOCK_ID: &str = "ref";

/// A reading task carries the whole tag `#ref`, in any case and outside
/// inline code, or its block ID is exactly `^ref`.
///
/// This is narrower than `pomodoro_themes::suggest::is_reading_task`: a
/// `^ref-…` ID alone names ordinary work too.
pub(super) fn is_reading(task: &RichTask) -> bool {
    task.block_id.as_deref() == Some(READING_BLOCK_ID)
        || (has_reading_tag(&task.tags)
            && has_reading_tag(&tags_outside_code(&task.original_markdown)))
}

fn has_reading_tag(tags: &[String]) -> bool {
    tags.iter().any(|tag| tag.eq_ignore_ascii_case(READING_TAG))
}

/// The Tasks parser reads tags inside inline code, so the code goes first.
fn tags_outside_code(line: &str) -> Vec<String> {
    parse_details(&mask_inline_code(line), TaskFormat::Dataview).tags
}

#[cfg(test)]
#[path = "reading_tests.rs"]
mod reading_tests;
