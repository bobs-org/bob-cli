//! Reconcile hold for a pending project-cancel cascade.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use crate::native::{
    idea_notes,
    project_dependencies::{ancestor_chain, is_project_task_id},
    projects::{
        frontmatter_is_project, frontmatter_value, parse_frontmatter,
        ProjectStatus,
    },
    task_status_hooks::{
        fenced_lines, logical_lines, FileScan, TaskStatusType,
    },
    vault_links::NoteIndex,
};

const MAX_PROJECT_DEPTH: usize = 16;

/// A pending cascade: the note's `^prj` is canceled while frontmatter
/// `status:` is not yet `canceled`. Sync has not flipped the lifecycle.
pub(crate) fn is_pending_cascade(file: &FileScan) -> bool {
    let Some(frontmatter) = parse_frontmatter(&file.contents) else {
        return false;
    };
    if !frontmatter_is_project(&frontmatter) {
        return false;
    }
    if matches!(
        ProjectStatus::parse(frontmatter_value(&frontmatter, "status")),
        ProjectStatus::Canceled,
    ) {
        return false;
    }
    let lines = logical_lines(&file.contents);
    let fenced = fenced_lines(&lines, 0..lines.len());
    file.tasks.iter().any(|task| {
        is_project_task_id(task.block_id.as_deref())
            && !fenced.contains(&task.line_index)
            && task.status_recognized
            && task.status_type == TaskStatusType::Cancelled
    })
}

/// Notes whose open residents (and descendant `^prj` lines) must stay frozen
/// until sync cascades: the pending project itself, every project that still
/// inherits through it via `parent:`, and the idea notes of them all.
pub(crate) fn pending_cascade_hold_indexes(
    files: &[FileScan],
    note_index: &NoteIndex,
) -> BTreeSet<usize> {
    let pending = files
        .iter()
        .enumerate()
        .filter(|(_, file)| is_pending_cascade(file))
        .map(|(index, _)| index)
        .collect::<BTreeSet<_>>();
    if pending.is_empty() {
        return pending;
    }
    let path_indexes = files
        .iter()
        .enumerate()
        .map(|(index, file)| (file.relative_path.clone(), index))
        .collect::<BTreeMap<_, _>>();
    let mut held = pending.clone();
    for (index, file) in files.iter().enumerate() {
        if held.contains(&index) || !note_inherits_project_blocking(file) {
            continue;
        }
        let ancestors = ancestor_chain(
            &file.relative_path,
            &file.contents,
            note_index,
            |path| {
                files
                    .iter()
                    .find(|candidate| candidate.relative_path == path)
                    .map(|candidate| candidate.contents.clone())
            },
            MAX_PROJECT_DEPTH,
        );
        if ancestor_chain_reaches_pending(
            &ancestors,
            &path_indexes,
            &pending,
            files,
        ) {
            held.insert(index);
        }
    }
    let owners = idea_notes::owners_among(
        files
            .iter()
            .map(|file| (file.relative_path.as_path(), file.contents.as_str())),
        Some(note_index),
    );
    for (idea_note, owner) in owners {
        if path_indexes
            .get(&owner)
            .is_some_and(|index| held.contains(index))
            && let Some(index) = path_indexes.get(&idea_note)
        {
            held.insert(*index);
        }
    }
    held
}

/// Walk `parent:` until a pending cascade, stopping at a terminal or
/// non-project ancestor so a child of a Done project is not frozen.
fn ancestor_chain_reaches_pending(
    ancestors: &[PathBuf],
    path_indexes: &BTreeMap<PathBuf, usize>,
    pending: &BTreeSet<usize>,
    files: &[FileScan],
) -> bool {
    for path in ancestors {
        let Some(&index) = path_indexes.get(path) else {
            return false;
        };
        if pending.contains(&index) {
            return true;
        }
        if !note_inherits_project_blocking(&files[index]) {
            return false;
        }
    }
    false
}

fn note_inherits_project_blocking(file: &FileScan) -> bool {
    let Some(frontmatter) = parse_frontmatter(&file.contents) else {
        return false;
    };
    frontmatter_is_project(&frontmatter)
        && !ProjectStatus::parse(frontmatter_value(&frontmatter, "status"))
            .is_terminal()
}
