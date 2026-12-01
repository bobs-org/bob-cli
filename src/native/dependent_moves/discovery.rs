//! Discover open authored dependents of a source set.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::types::{MoveContext, OpenDependent};
use crate::native::{
    note_tasks,
    task_dependencies::parse as dependency_parse,
    task_status_hooks,
    vault_links::{LinkResolution, NoteIndex},
};

/// Resolve a Depends-On link `(target, block)` to a vault identity.
/// Empty targets resolve to the dependent's own note; missing or
/// ambiguous notes return `None` so callers preserve them
/// conservatively.
pub(crate) fn resolve_dependency_identity(
    index: &NoteIndex,
    dependent_path: &Path,
    target: &str,
    block_id: &str,
) -> Option<(PathBuf, String)> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Some((dependent_path.to_path_buf(), block_id.to_string()));
    }
    match index.resolve_detailed(Some(dependent_path), trimmed) {
        LinkResolution::Found(path) => Some((path, block_id.to_string())),
        LinkResolution::Ambiguous | LinkResolution::Missing => None,
    }
}

/// Scan every note for open tasks whose accepted Depends-On line names
/// one of `sources`. Malformed lines, code spans, and unresolvable
/// targets are skipped conservatively.
pub(crate) fn find_open_dependents(
    notes: &BTreeMap<PathBuf, String>,
    sources: &BTreeSet<(PathBuf, String)>,
    context: &MoveContext<'_>,
) -> Vec<OpenDependent> {
    let index = context.note_index.with_additional(notes.keys().cloned());
    let mut dependents = Vec::new();
    for (path, contents) in notes {
        let lines: Vec<&str> = contents.lines().collect();
        if lines.is_empty() {
            continue;
        }
        let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
        let scan = note_tasks::scan(contents, context.task_settings);
        for task in scan.tasks() {
            if !task.status_type.is_open() {
                continue;
            }
            let Some(child) = dependency_parse::dependency_child_of(
                &lines,
                &fenced,
                task.line_index,
            ) else {
                continue;
            };
            let dependency_parse::DependencyLine::Accepted { links, .. } =
                &child.parsed
            else {
                continue;
            };
            let mut waits_on_source = false;
            for link in links {
                let Some(identity) = resolve_dependency_identity(
                    &index,
                    path,
                    &link.target,
                    &link.block_id,
                ) else {
                    continue;
                };
                if sources.contains(&identity) {
                    waits_on_source = true;
                    break;
                }
            }
            if waits_on_source {
                dependents.push(OpenDependent {
                    path: path.clone(),
                    block_id: task.block_id.clone(),
                    description: task.description.clone(),
                    line_index: task.line_index,
                });
            }
        }
    }
    dependents.sort();
    dependents.dedup();
    dependents
}

/// Whether `dependent` waited on `source` in `notes` (the pre-edit freeze).
pub(crate) fn dependent_waits_on(
    notes: &BTreeMap<PathBuf, String>,
    dependent_path: &Path,
    dependent_block: &str,
    source: &(PathBuf, String),
    context: &MoveContext<'_>,
) -> bool {
    let Some(contents) = notes.get(dependent_path) else {
        return false;
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return false;
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let scan = note_tasks::scan(contents, context.task_settings);
    let Some(task) = scan
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(dependent_block))
    else {
        return false;
    };
    let Some(child) =
        dependency_parse::dependency_child_of(&lines, &fenced, task.line_index)
    else {
        return false;
    };
    let dependency_parse::DependencyLine::Accepted { links, .. } =
        &child.parsed
    else {
        return false;
    };
    let index = context.note_index.with_additional(notes.keys().cloned());
    links.iter().any(|link| {
        resolve_dependency_identity(
            &index,
            dependent_path,
            &link.target,
            &link.block_id,
        )
        .as_ref()
            == Some(source)
    })
}
