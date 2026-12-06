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
        entry::{parse_cascade_entry, CascadeEntry, CascadeKind, CascadeLane},
        RestoreInput, RestorePlan, RestoreRow,
    },
    project_dependencies::{
        blocking_open_dependency_ids, effective_block_reasons,
        project_block_reasons, project_parent_target, BlockReason,
        ProjectContext, ProjectTree,
    },
    projects::edits::normalize_prj_is_blocked_tag,
    task_dependencies::blocks::{
        direct_child_lines, is_cancel_log, subtree_end,
    },
    task_status_hooks::{
        fenced_lines, logical_lines, parse_tasks, task_dependency_states,
        FileScan,
    },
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
                    &input.files,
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

    let provisional_files = provisional
        .iter()
        .map(|(relative_path, contents)| FileScan {
            path: input
                .files
                .iter()
                .find(|file| file.relative_path == *relative_path)
                .map(|file| file.path.clone())
                .unwrap_or_else(|| relative_path.clone()),
            relative_path: relative_path.clone(),
            tasks: parse_tasks(contents, input.tasks_settings),
            contents: contents.clone(),
        })
        .collect::<Vec<_>>();
    let states = task_dependency_states(&provisional_files, &BTreeSet::new());
    let contexts = provisional_files
        .iter()
        .map(ProjectContext::for_note)
        .collect::<Vec<_>>();
    let mut project_reasons = Vec::with_capacity(provisional_files.len());
    for (file_index, file) in provisional_files.iter().enumerate() {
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
                Some(project_block_reasons(context, &open_ids, input.today))
            })
            .unwrap_or_default();
        project_reasons.push(reasons);
    }
    let tree = ProjectTree::build(
        &provisional_files,
        &contexts,
        &project_reasons,
        input.note_index,
    );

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
        if status == '?' {
            if let Some(row) = rows.iter_mut().find(|row| {
                row.path == *path && row.line == candidate.task_line_index + 1
            }) {
                row.status = '?';
            }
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
            if fenced.contains(&task.line_index) {
                continue;
            }
            let headers = direct_child_lines(&refs, &fenced, task.line_index)
                .into_iter()
                .filter(|line| is_cancel_log(lines[*line]))
                .collect::<Vec<_>>();
            let [header_line_index] = headers.as_slice() else {
                continue;
            };
            let entries =
                direct_child_lines(&refs, &fenced, *header_line_index);
            let Some(entry_line_index) = entries.first().copied() else {
                continue;
            };
            if subtree_end(&refs, entry_line_index) > entry_line_index + 1 {
                continue;
            }
            let Some(entry) = parse_cascade_entry(lines[entry_line_index])
            else {
                continue;
            };
            let Some(linked_path) = input
                .note_index
                .resolve(Some(&file.relative_path), &entry.target)
            else {
                continue;
            };
            let Some(alias) =
                linked_path.file_stem().and_then(|stem| stem.to_str())
            else {
                continue;
            };
            if alias != entry.alias {
                continue;
            }
            let expected_project = match entry.kind {
                CascadeKind::Resident => file.relative_path.clone(),
                CascadeKind::Parent => {
                    if task.block_id.as_deref() != Some("prj") {
                        continue;
                    }
                    let Some(target) = project_parent_target(&file.contents)
                    else {
                        continue;
                    };
                    let Some(parent) = input
                        .note_index
                        .resolve(Some(&file.relative_path), &target)
                    else {
                        continue;
                    };
                    parent
                }
            };
            if entry.kind == CascadeKind::Resident
                && task.block_id.as_deref() == Some("prj")
            {
                continue;
            }
            if linked_path != expected_project {
                continue;
            }
            if task.status == '-'
                && (lines[task.line_index].matches("[cancelled::").count() != 1
                    || cancelled_date(lines[task.line_index])
                        != Some(entry.date))
            {
                continue;
            }
            candidates.push(Candidate {
                file_index,
                task_line_index: task.line_index,
                header_line_index: *header_line_index,
                entry_line_index,
                entry,
                expected_project,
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

fn cancelled_date(line: &str) -> Option<NaiveDate> {
    let start = line.find("[cancelled::")?;
    let end = start + line[start..].find(']')?;
    NaiveDate::parse_from_str(
        line[start..end].split_once("::")?.1.trim(),
        "%Y-%m-%d",
    )
    .ok()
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
