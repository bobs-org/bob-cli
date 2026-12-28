//! Stage close-after edits under Accept's lock, in the order the planner
//! proves them. Only tasks already on disk count. A queued reading task
//! may arrive after this close and must still arrive open.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;

use super::{AgentsError, AgentsVault};
use crate::native::{
    config,
    note_tasks::NoteTaskSettings,
    pomodoro,
    task_complete::{close_after, tree::replace_line, CompleteTreeOutcome},
    task_relations::replacements::Place,
    task_status_hooks::{archived_markdown_files, markdown_files},
    vault_links::NoteIndex,
};

#[derive(Debug, Default)]
pub(super) struct Waiting {
    pub(super) plan: close_after::Plan,
    pub(super) writes: Vec<(PathBuf, String)>,
}

pub(super) fn stage(
    vault: &AgentsVault,
    tree: &CompleteTreeOutcome,
    settings: &NoteTaskSettings,
    minute: NaiveDateTime,
    befores: &mut BTreeMap<PathBuf, String>,
) -> Result<Waiting, AgentsError> {
    let file = config::config_path();
    let relations = config::load_relations_config(&file).map_err(|error| {
        AgentsError::refused("config_invalid", error.to_string())
    })?;
    for warning in &relations.warnings {
        if warning.contains(config::relations::CLOSE_AFTER_LIST) {
            eprintln!("warning: {warning}");
        }
    }
    if relations.close_after_labels.is_empty() {
        return Ok(Waiting::default());
    }
    let config = config::load_plan_config(&file).map_err(|error| {
        AgentsError::refused("config_invalid", error.to_string())
    })?;
    let root = &vault.root;
    let scan_error =
        |error| AgentsError::io("io_error", format!("scan vault: {error}"));
    let mut paths = markdown_files(root).map_err(scan_error)?;
    paths.extend(archived_markdown_files(root).map_err(scan_error)?);
    let index = NoteIndex::from_paths(
        paths
            .iter()
            .map(|path| path.strip_prefix(root).unwrap_or(path).to_path_buf()),
    );
    let mut notes = BTreeMap::new();
    for path in paths {
        let text = match tree.changed_files.get(&path) {
            Some(after) => after.clone(),
            None => std::fs::read_to_string(&path).map_err(|error| {
                AgentsError::io(
                    "io_error",
                    format!("read {}: {error}", path.display()),
                )
            })?,
        };
        notes.insert(
            path.strip_prefix(root).unwrap_or(&path).to_path_buf(),
            text,
        );
    }
    let day = pomodoro::day_file_for(root);
    let day_path = day.strip_prefix(root).unwrap_or(&day);
    let closed: Vec<_> = tree
        .root
        .iter()
        .chain(&tree.closed_subtasks)
        .map(|task| Place::new(Path::new(&task.relative_path), task.line - 1))
        .collect();
    let plan = close_after::plan(close_after::Input {
        notes: &notes,
        index: &index,
        settings,
        relations: &relations,
        config: &config,
        agents_folder: &vault.folder,
        day_path,
        day_text: notes.get(day_path).map_or("", String::as_str),
        closed: &closed,
        minute,
    });

    // Group only consecutive edits. In a chain A → B → A the second
    // change to A must not land until B is safely on disk.
    let mut writes = Vec::new();
    for group in plan.closed.chunk_by(|a, b| a.task.path == b.task.path) {
        let relative = &group[0].task.path;
        let path = root.join(relative);
        let text = notes.get_mut(relative).expect("planned note");
        befores.entry(path.clone()).or_insert_with(|| text.clone());
        for edit in group {
            *text = replace_line(text, edit.task.line - 1, &edit.after)
                .expect("a close preserves line numbers");
        }
        writes.push((path, text.clone()));
    }
    Ok(Waiting { plan, writes })
}
