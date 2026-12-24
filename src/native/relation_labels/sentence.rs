//! What a rename does to the label's sentence (`docs/task-relations.md`
//! §16, RV8 and RV10). The journal fold applies it; this describes it for
//! the preview.

use super::{write::shell_word, Catalog};

/// The `description_note` and `needs_description` report fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SentenceChange {
    pub(super) note: String,
    /// The new label is visible and ends up without a sentence. Hidden
    /// labels are exempt, like everywhere else.
    pub(super) needs_description: bool,
    /// The old label had a sentence and gives it up, so the rename changes
    /// something even when no link carries the label.
    pub(super) clears_old: bool,
}

pub(super) struct Rename<'a> {
    pub(super) old_key: &'a str,
    pub(super) old_name: &'a str,
    pub(super) new_key: &'a str,
    pub(super) new_name: &'a str,
    pub(super) hidden_after: bool,
    pub(super) reversed: bool,
}

pub(super) fn sentence_change(
    catalog: &Catalog,
    rename: &Rename<'_>,
) -> SentenceChange {
    let Rename {
        old_name, new_name, ..
    } = *rename;
    let same_key = rename.old_key == rename.new_key;
    let old = catalog
        .written_description(rename.old_key)
        .filter(|_| !same_key);
    let kept = catalog.description(rename.new_key);
    let moved = old.filter(|_| kept.is_none() && !rename.reversed);

    let mut note = if let Some(kept) = kept {
        format!("“{new_name}” keeps its description: {kept}")
    } else if let Some(moved) = moved {
        format!("the description moves to “{new_name}”: {moved}")
    } else if rename.hidden_after {
        format!("“{new_name}” is hidden, so it needs no description")
    } else {
        format!(
            "“{new_name}” has no description yet · add one: bob relations describe {} \"…\"",
            shell_word(new_name)
        )
    };
    // Print a dropped sentence, so it can be put back.
    if let Some(dropped) = old.filter(|_| moved.is_none()) {
        let why = if rename.reversed {
            " because it describes the other direction"
        } else {
            ""
        };
        note.push_str(&format!(
            " · “{old_name}” loses its description{why}: {dropped}"
        ));
    }
    SentenceChange {
        note,
        needs_description: kept.is_none()
            && moved.is_none()
            && !rename.hidden_after,
        clears_old: old.is_some(),
    }
}
