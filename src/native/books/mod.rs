//! Book outline model, classifier, and chapter sources.
//!
//! Phase `outline` of books-as-chaptered-projects: one shared
//! [`BookOutline`] consumed by Audible, PDF `/Outlines`, and authored
//! `-c FILE` sources. Chapter tasks are not written here; create dry
//! run prints the classified outline and an additive JSON `outline`
//! object.

pub(crate) mod outline;
// The guarded execution phase consumes these production adapters.
#[allow(dead_code)]
pub(crate) mod pending;
// The execute phase consumes the birth plan; unit tests cover it here.
#[allow(dead_code)]
pub(crate) mod plan;
pub(crate) mod request;
pub(crate) mod schema;
pub(crate) mod sources;
// BookBirthPlan consumes the immutable store in the following phase.
#[allow(dead_code)]
pub(crate) mod store;

pub(crate) use outline::{
    classify_role, render_human, BookOutline, ChapterRole, ClassifyHints,
};
pub(crate) use request::{
    select_source, BookBirthRequest, BookBirthSelection, BookSourceKind,
};
pub(crate) use schema::chapters_file_from_outline;

use serde_json::{json, Value};

/// Dry-run JSON object for a classified outline: the chapters.json
/// document plus a `confident` flag. Absent when there is no outline.
pub(crate) fn dry_run_outline_json(outline: &BookOutline) -> Value {
    let mut value = serde_json::to_value(chapters_file_from_outline(outline))
        .unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert("confident".to_string(), json!(outline.confident));
    }
    value
}

/// Print the human Chapter outline section, or nothing when `outline`
/// is empty and not a failed-open book source.
pub(crate) fn print_human_outline(outline: &BookOutline) {
    print!("{}", render_human(outline));
}
