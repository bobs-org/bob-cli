//! Recognize untouched cascade rows and plan their top-down restoration.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

use crate::native::{
    capture_task_toggle::set_task_line_status,
    done_archive::is_archive_path,
    project_cancel::{
        entry::{
            cancelled_date, newest_pristine_cascade, CascadeEntry, CascadeKind,
            CascadeLane,
        },
        RestoreInput, RestorePlan, RestoreRow,
    },
    project_dependencies::{
        blocking_open_dependency_ids, effective_block_reasons,
        project_block_reasons, BlockReason, ProjectContext, ProjectTree,
    },
    projects::edits::normalize_prj_is_blocked_tag,
    task_dependencies::blocks::direct_child_lines,
    task_status_hooks::{
        fenced_lines, logical_lines, parse_tasks, task_dependency_states,
        FileScan, TaskDependencyState, TasksSettings,
    },
    vault_links::NoteIndex,
};

#[derive(Debug, Clone)]
struct Candidate {
    file_index: usize,
    task_line_index: usize,
    header_line_index: usize,
    entry_line_index: usize,
    entry: CascadeEntry,
    expected_project: PathBuf,
    block_id: Option<String>,
    description: String,
    status: char,
}

pub(crate) fn plan_restore(input: RestoreInput<'_>) -> RestorePlan {
    let candidates = collect_candidates(&input);
    if candidates.is_empty() {
        return RestorePlan::default();
    }

    let mut selected = BTreeSet::<usize>::new();
    loop {
        let mut changed = false;
        for (candidate_index, candidate) in candidates.iter().enumerate() {
            if candidate.status != '-' || selected.contains(&candidate_index) {
                continue;
            }
            let required_project = match candidate.entry.kind {
                CascadeKind::Parent => candidate.expected_project.as_path(),
                CascadeKind::Resident => {
                    input.files[candidate.file_index].relative_path.as_path()
                }
            };
            if project_is_open(input.files, required_project)
                || selected_project_task(
                    input.files,
                    &candidates,
                    &selected,
                    required_project,
                )
            {
                selected.insert(candidate_index);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let cleared_indices = candidates
        .iter()
        .enumerate()
        .filter(|(index, candidate)| {
            !selected.contains(index) && is_open_status(candidate.status)
        })
        .map(|(index, _)| index)
        .collect::<BTreeSet<_>>();
    if selected.is_empty() && cleared_indices.is_empty() {
        return RestorePlan::default();
    }

    let mut deleted = BTreeMap::<PathBuf, BTreeSet<usize>>::new();
    let mut replacements = BTreeMap::<(PathBuf, usize), String>::new();
    let mut rows = Vec::new();
    let mut cleared = Vec::new();
    let mut restore_baselines = BTreeMap::<usize, char>::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let is_selected = selected.contains(&index);
        let is_cleared = cleared_indices.contains(&index);
        if !is_selected && !is_cleared {
            continue;
        }
        let file = &input.files[candidate.file_index];
        let path = file.relative_path.clone();
        deleted
            .entry(path.clone())
            .or_default()
            .insert(candidate.entry_line_index);
        let lines = logical_lines(&file.contents);
        let refs = lines.to_vec();
        let fenced = fenced_lines(&refs, 0..refs.len());
        let header_children =
            direct_child_lines(&refs, &fenced, candidate.header_line_index);
        if header_children
            .iter()
            .all(|line| *line == candidate.entry_line_index)
        {
            deleted
                .entry(path.clone())
                .or_default()
                .insert(candidate.header_line_index);
        }

        let mut replacement = lines[candidate.task_line_index].to_string();
        if is_selected {
            let baseline = candidate.entry.lane.map(lane_status).unwrap_or(' ');
            restore_baselines.insert(index, baseline);
            replacement = set_task_line_status(&replacement, baseline)
                .unwrap_or(replacement);
            rows.push(RestoreRow {
                path: path.clone(),
                line: candidate.task_line_index + 1,
                block_id: candidate.block_id.clone(),
                text: candidate.description.clone(),
                status: baseline,
            });
        } else {
            cleared.push(RestoreRow {
                path: path.clone(),
                line: candidate.task_line_index + 1,
                block_id: candidate.block_id.clone(),
                text: candidate.description.clone(),
                status: candidate.status,
            });
        }
        replacement =
            remove_cancelled_date_if_equal(&replacement, candidate.entry.date);
        replacements.insert((path, candidate.task_line_index), replacement);
    }

    // The provisional post-restore overlay makes all rows which will reopen
    // visible to dependency and project-state derivation at the same time.
    let mut provisional = BTreeMap::<PathBuf, String>::new();
    for file in input.files {
        let path = file.relative_path.clone();
        let deletes = deleted.get(&path).cloned().unwrap_or_default();
        let replacement_rows = replacements
            .iter()
            .filter(|((candidate_path, _), _)| candidate_path == &path)
            .map(|((_, line), text)| (*line, text.clone()))
            .collect::<BTreeMap<_, _>>();
        let updated =
            apply_line_edits(&file.contents, &deletes, &replacement_rows);
        provisional.insert(path, updated);
    }

    let provisional_files =
        provisional_scans(&provisional, input.files, input.tasks_settings);
    let Blocks {
        states,
        contexts,
        tree,
    } = derive_blocks(&provisional_files, input.note_index, input.today);

    let candidate_post_lines = candidates
        .iter()
        .enumerate()
        .filter(|(index, _)| selected.contains(index))
        .map(|(index, candidate)| {
            let path = &input.files[candidate.file_index].relative_path;
            let deleted_before = deleted.get(path).map_or(0, |set| {
                set.range(..candidate.task_line_index).count()
            });
            (index, candidate.task_line_index - deleted_before)
        })
        .collect::<BTreeMap<_, _>>();
    let candidate_by_path = provisional_files
        .iter()
        .enumerate()
        .map(|(index, file)| (file.relative_path.clone(), index))
        .collect::<BTreeMap<_, _>>();

    for (candidate_index, post_line) in candidate_post_lines {
        let candidate = &candidates[candidate_index];
        let path = &input.files[candidate.file_index].relative_path;
        let Some(file_index) = candidate_by_path.get(path).copied() else {
            continue;
        };
        let file = &provisional_files[file_index];
        let Some(task_index) = file
            .tasks
            .iter()
            .position(|task| task.line_index == post_line)
        else {
            continue;
        };
        let task = &file.tasks[task_index];
        let local_ids = states
            .get(&(file_index, task_index))
            .map(|state| state.open_dependency_ids.as_slice())
            .unwrap_or(&[]);
        let local_ids = blocking_open_dependency_ids(file, task, local_ids);
        let effective = effective_block_reasons(
            task,
            &local_ids,
            &contexts[file_index],
            tree.own_reasons(file_index),
            tree.inherited(file_index),
            input.today,
        );
        let project_blocked = effective.iter().any(|reason| {
            matches!(
                reason,
                BlockReason::ProjectDependency { .. }
                    | BlockReason::ProjectSchedule { .. }
            )
        });
        let status = if effective.is_empty() {
            restore_baselines[&candidate_index]
        } else {
            '?'
        };
        let Some(line) = line_at(&provisional[path], post_line) else {
            continue;
        };
        let updated = set_task_line_status(line, status)
            .unwrap_or_else(|| line.to_string());
        let updated = normalize_prj_is_blocked_tag(&updated, project_blocked);
        let updated_text =
            replace_line(&provisional[path], post_line, &updated)
                .unwrap_or_else(|| provisional[path].clone());
        provisional.insert(path.clone(), updated_text);
        if status == '?'
            && let Some(row) = rows.iter_mut().find(|row| {
                row.path == *path && row.line == candidate.task_line_index + 1
            })
        {
            row.status = '?';
        }
    }

    let original = input
        .files
        .iter()
        .map(|file| (file.relative_path.clone(), file.contents.clone()))
        .collect::<BTreeMap<_, _>>();
    let postimages = provisional
        .into_iter()
        .filter(|(path, text)| original.get(path) != Some(text))
        .collect::<BTreeMap<_, _>>();
    let still_blocked = rows.iter().filter(|row| row.status == '?').count();
    RestorePlan {
        postimages,
        rows,
        still_blocked,
        cleared,
    }
}

fn collect_candidates(input: &RestoreInput<'_>) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for (file_index, file) in input.files.iter().enumerate() {
        if is_archive_path(&file.relative_path) {
            continue;
        }
        let lines = logical_lines(&file.contents);
        let refs = lines.to_vec();
        let fenced = fenced_lines(&refs, 0..refs.len());
        for task in &file.tasks {
            let Some(pristine) = newest_pristine_cascade(
                &refs,
                &fenced,
                task.line_index,
                task.status,
                task.block_id.as_deref(),
                &file.relative_path,
                &file.contents,
                input.note_index,
            ) else {
                continue;
            };
            candidates.push(Candidate {
                file_index,
                task_line_index: task.line_index,
                header_line_index: pristine.header_line_index,
                entry_line_index: pristine.entry_line_index,
                entry: pristine.entry,
                expected_project: pristine.expected_project,
                block_id: task.block_id.clone(),
                description: task.description.clone(),
                status: task.status,
            });
        }
    }
    candidates.sort_by(|left, right| {
        input.files[left.file_index]
            .relative_path
            .cmp(&input.files[right.file_index].relative_path)
            .then(left.task_line_index.cmp(&right.task_line_index))
    });
    candidates
}

fn project_is_open(files: &[FileScan], path: &Path) -> bool {
    files
        .iter()
        .find(|file| file.relative_path == path)
        .and_then(|file| {
            file.tasks
                .iter()
                .find(|task| task.block_id.as_deref() == Some("prj"))
        })
        .is_some_and(|task| {
            task.status_recognized && task.status_type.is_open()
        })
}

fn selected_project_task(
    files: &[FileScan],
    candidates: &[Candidate],
    selected: &BTreeSet<usize>,
    path: &Path,
) -> bool {
    candidates.iter().enumerate().any(|(index, candidate)| {
        selected.contains(&index)
            && files[candidate.file_index].relative_path == path
            && candidate.block_id.as_deref() == Some("prj")
    })
}

fn is_open_status(status: char) -> bool {
    matches!(status, ' ' | '*' | '/' | '?')
}

fn lane_status(lane: CascadeLane) -> char {
    match lane {
        CascadeLane::Next => '*',
        CascadeLane::InProgress => '/',
    }
}

fn remove_cancelled_date_if_equal(line: &str, expected: NaiveDate) -> String {
    let Some(start) = line.find("[cancelled::") else {
        return line.to_string();
    };
    let Some(relative_end) = line[start..].find(']') else {
        return line.to_string();
    };
    let end = start + relative_end + 1;
    if cancelled_date(line) != Some(expected) {
        return line.to_string();
    }
    let mut from = start;
    if from > 0 && line.as_bytes()[from - 1].is_ascii_whitespace() {
        from -= 1;
    }
    let mut output = line.to_string();
    output.replace_range(from..end, "");
    output
}

fn apply_line_edits(
    contents: &str,
    deleted: &BTreeSet<usize>,
    replacements: &BTreeMap<usize, String>,
) -> String {
    let mut output = String::new();
    for (line_index, segment) in contents.split_inclusive('\n').enumerate() {
        if deleted.contains(&line_index) {
            continue;
        }
        let ending = if segment.ends_with("\r\n") {
            "\r\n"
        } else if segment.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        if let Some(replacement) = replacements.get(&line_index) {
            output.push_str(replacement);
            output.push_str(ending);
        } else {
            output.push_str(segment);
        }
    }
    output
}

fn replace_line(
    contents: &str,
    line_index: usize,
    new_line: &str,
) -> Option<String> {
    let mut segments = contents
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    let segment = segments.get_mut(line_index)?;
    let ending = if segment.ends_with("\r\n") {
        "\r\n"
    } else if segment.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    *segment = format!("{new_line}{ending}");
    Some(segments.concat())
}

fn line_at(contents: &str, line_index: usize) -> Option<&str> {
    logical_lines(contents).get(line_index).copied()
}

struct Blocks {
    states: BTreeMap<(usize, usize), TaskDependencyState>,
    contexts: Vec<ProjectContext>,
    tree: ProjectTree,
}

fn provisional_scans(
    provisional: &BTreeMap<PathBuf, String>,
    files: &[FileScan],
    tasks_settings: &TasksSettings,
) -> Vec<FileScan> {
    provisional
        .iter()
        .map(|(relative_path, contents)| FileScan {
            path: files
                .iter()
                .find(|file| file.relative_path == *relative_path)
                .map(|file| file.path.clone())
                .unwrap_or_else(|| relative_path.clone()),
            relative_path: relative_path.clone(),
            tasks: parse_tasks(contents, tasks_settings),
            contents: contents.clone(),
        })
        .collect::<Vec<_>>()
}

fn derive_blocks(
    files: &[FileScan],
    note_index: &NoteIndex,
    today: NaiveDate,
) -> Blocks {
    let states = task_dependency_states(files, &BTreeSet::new());
    // Restore runs before sync's lifecycle stage flips a reopened project's
    // terminal `status:` back to `wip`; derive blocking as reconcile will
    // see it after that flip, so residents and child projects regain
    // `#prj_is_blocked` in the same pass.
    let contexts = files
        .iter()
        .map(ProjectContext::for_note_after_lifecycle)
        .collect::<Vec<_>>();
    let mut project_reasons = Vec::with_capacity(files.len());
    for (file_index, file) in files.iter().enumerate() {
        let context = &contexts[file_index];
        let reasons = context
            .project_task_index()
            .and_then(|task_index| {
                let task = file.tasks.get(task_index)?;
                let open_ids = states
                    .get(&(file_index, task_index))
                    .map(|state| state.open_dependency_ids.as_slice())
                    .unwrap_or(&[]);
                let open_ids =
                    blocking_open_dependency_ids(file, task, open_ids);
                Some(project_block_reasons(context, &open_ids, today))
            })
            .unwrap_or_default();
        project_reasons.push(reasons);
    }
    let tree =
        ProjectTree::build(files, &contexts, &project_reasons, note_index);
    Blocks {
        states,
        contexts,
        tree,
    }
}

/// Settle a reopened root `^prj` line over the post-restore overlay.
///
/// The reopen gesture opens the line itself; this derives its Blocked state
/// with reconcile's own predicates, exactly like a restored row: `?` plus
/// `#prj_is_blocked` when a project reason applies, otherwise the open
/// baseline with a stale tag removed. Returns the replacement line when it
/// differs, so the gesture pipeline can fold it into the same transaction.
pub(crate) fn derive_reopened_prj_line(
    files: &[FileScan],
    note_index: &NoteIndex,
    today: NaiveDate,
    root: &Path,
) -> Option<(usize, String)> {
    let Blocks {
        states,
        contexts,
        tree,
    } = derive_blocks(files, note_index, today);
    let (file_index, file) = files
        .iter()
        .enumerate()
        .find(|(_, file)| file.relative_path == root)?;
    let context = &contexts[file_index];
    let task_index = context.project_task_index()?;
    let task = file.tasks.get(task_index)?;
    if task.block_id.as_deref() != Some("prj") {
        return None;
    }
    let local_ids = states
        .get(&(file_index, task_index))
        .map(|state| state.open_dependency_ids.as_slice())
        .unwrap_or(&[]);
    let local_ids = blocking_open_dependency_ids(file, task, local_ids);
    let effective = effective_block_reasons(
        task,
        &local_ids,
        context,
        tree.own_reasons(file_index),
        tree.inherited(file_index),
        today,
    );
    let project_blocked = effective.iter().any(|reason| {
        matches!(
            reason,
            BlockReason::ProjectDependency { .. }
                | BlockReason::ProjectSchedule { .. }
        )
    });
    let status = if effective.is_empty() { ' ' } else { '?' };
    let current = line_at(&file.contents, task.line_index)?;
    let updated = set_task_line_status(current, status)
        .unwrap_or_else(|| current.to_string());
    let updated = normalize_prj_is_blocked_tag(&updated, project_blocked);
    (updated != current).then_some((task.line_index, updated))
}
