//! Compose the whole cascade, Pomodoro pruning, and outside recovery.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use crate::native::{
    capture_task_toggle::set_task_line_status,
    note_tasks::is_ref_task_kind,
    project_cancel::{
        entry::{format_cascade_entry, CascadeKind, CascadeLane},
        membership::{plan_membership, Closure, Refusal, RefusalCode},
        CascadeInput, CascadePlan, CascadeRow,
    },
    projects::edits::normalize_prj_is_blocked_tag,
    task_anatomy::{task_anatomy, AnatomyRole},
    task_cancel::{
        line::edit_source_create_log,
        prune::{prune_daily_with_display_texts, TaskIdentity},
        DailyReadState,
    },
    task_complete::successors::{
        plan_recovery_only, CompletedTask, SuccessorInput, SuccessorSelection,
    },
    task_log_stamp::parse_task_log_stamp,
    task_status_hooks::{
        kept_notes_display_text, logical_lines, parse_tasks, FileScan,
        TasksSettings,
    },
};

#[derive(Debug, Clone)]
struct PlannedMember {
    path: PathBuf,
    line_index: usize,
    project_path: PathBuf,
    kind: CascadeKind,
    lane: Option<CascadeLane>,
    previous_status: char,
    block_id: Option<String>,
    task_id: Option<String>,
    description: String,
    project: bool,
    gmail: bool,
    reference: bool,
}

pub(crate) fn plan_cascade(
    input: CascadeInput<'_>,
) -> Result<CascadePlan, Refusal> {
    let (stamp_date, stamp_time) = parse_task_log_stamp(&input.stamp)
        .ok_or_else(|| {
            refusal(
            RefusalCode::InvalidStamp,
            input.roots.first().cloned().unwrap_or_default(),
            "the cascade stamp must be a valid local YYYY-MM-DD HH:MM minute",
        )
        })?;
    if stamp_time.is_none() {
        return Err(refusal(
            RefusalCode::InvalidStamp,
            input.roots.first().cloned().unwrap_or_default(),
            "the cascade stamp must include a local minute",
        ));
    }

    let mut working = input.files.to_vec();
    if let Some(edit) = &input.pre_edit {
        let Some(file) = working
            .iter_mut()
            .find(|file| file.relative_path == edit.path)
        else {
            return Err(refusal(
                RefusalCode::InvalidRoot,
                edit.path.clone(),
                "the staged root ^prj edit targets a note outside the snapshot",
            ));
        };
        let Some(contents) =
            replace_line(&file.contents, edit.line_index, &edit.line)
        else {
            return Err(refusal(
                RefusalCode::InvalidRoot,
                edit.path.clone(),
                "the staged root ^prj edit targets a missing line",
            ));
        };
        file.contents = contents;
        file.tasks = parse_tasks(&file.contents, input.tasks_settings);
    }
    let closure = plan_membership(&working, &input.roots, input.note_index)?;
    let planned = collect_members(
        &working,
        &closure,
        input.tasks_settings,
        input.note_settings.global_filter.as_str(),
        input.note_settings.gmail_folder.as_str(),
    );

    let mut original = input
        .files
        .iter()
        .map(|file| (file.relative_path.clone(), file.contents.clone()))
        .collect::<BTreeMap<_, _>>();
    let mut overlay = working
        .iter()
        .map(|file| (file.relative_path.clone(), file.contents.clone()))
        .collect::<BTreeMap<_, _>>();
    let daily_preimage = match &input.daily_state {
        DailyReadState::Absent => None,
        DailyReadState::Present(text) => Some(text.clone()),
        DailyReadState::Failed(error) => {
            return Err(refusal(
                RefusalCode::DailyRead,
                input.daily_path.clone(),
                &format!("cannot plan Pomodoro pruning because today's note could not be read: {error}"),
            ));
        }
    };
    if let Some(text) = &daily_preimage {
        overlay
            .entry(input.daily_path.clone())
            .or_insert_with(|| text.clone());
        original
            .entry(input.daily_path.clone())
            .or_insert_with(|| text.clone());
    }
    let mut rows = planned
        .iter()
        .map(|member| CascadeRow {
            path: member.path.clone(),
            line: member.line_index + 1,
            block_id: member.block_id.clone(),
            text: member.description.clone(),
            lane: lane_name(member.previous_status),
            project: member.project,
            gmail: member.gmail,
            reference: member.reference,
        })
        .collect::<Vec<_>>();

    // Descending source positions keep every not-yet-edited task's original
    // line index stable as each first-child log is inserted.
    let mut edit_order = planned.clone();
    edit_order.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(right.line_index.cmp(&left.line_index))
    });
    for member in &edit_order {
        let Some(file_text) = overlay.get_mut(&member.path) else {
            continue;
        };
        let log_body = format_cascade_entry(
            &input.stamp,
            member.kind,
            &member.project_path,
            member.lane,
            input.note_index,
        );
        let reason = log_body
            .split_once(" — ")
            .map(|(_, value)| value.to_string())
            .unwrap_or(log_body);
        let edit = edit_source_create_log(
            file_text,
            member.line_index,
            stamp_date,
            &input.stamp,
            input.close_minute,
            &[reason],
        );
        let Some(updated) = line_at(&edit.content, member.line_index) else {
            continue;
        };
        let stripped = normalize_prj_is_blocked_tag(updated, false);
        *file_text = replace_line(&edit.content, member.line_index, &stripped)
            .unwrap_or(edit.content);
    }

    let targets = planned
        .iter()
        .filter_map(|member| {
            Some(TaskIdentity {
                path: member.path.clone(),
                block_id: member.block_id.clone()?,
            })
        })
        .collect::<BTreeSet<_>>();
    let display_texts = planned
        .iter()
        .filter_map(|member| {
            let block_id = member.block_id.as_ref()?;
            Some((
                TaskIdentity {
                    path: member.path.clone(),
                    block_id: block_id.clone(),
                },
                {
                    let display_text = working
                        .iter()
                        .find(|file| file.relative_path == member.path)
                        .and_then(|file| {
                            logical_lines(&file.contents)
                                .get(member.line_index)
                                .copied()
                        })
                        .map(|line| {
                            kept_notes_display_text(
                                line,
                                &input.note_settings.global_filter,
                                Some(block_id),
                            )
                        })
                        .unwrap_or_default();
                    if display_text.trim().is_empty() {
                        block_id.clone()
                    } else {
                        display_text
                    }
                },
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let daily_base = overlay
        .get(&input.daily_path)
        .map(String::as_str)
        .or(daily_preimage.as_deref());
    let prune = prune_daily_with_display_texts(
        &input.daily_path,
        daily_base,
        &targets,
        input.note_index,
        &display_texts,
    );
    if let Some(text) = &prune.content {
        overlay.insert(input.daily_path.clone(), text.clone());
    }

    let snapshots = overlay.clone();
    let completed = completed_rows(&working, &planned, &input.roots);
    let mut files =
        scans_for_snapshot(&snapshots, input.tasks_settings, &working);
    let day_text = snapshots.get(&input.daily_path).cloned();
    if !files
        .iter()
        .any(|file| file.relative_path == input.daily_path)
        && let Some(contents) = day_text.clone()
    {
        files.push(FileScan {
            path: input.daily_path.clone(),
            relative_path: input.daily_path.clone(),
            tasks: parse_tasks(&contents, input.tasks_settings),
            contents,
        });
    }
    let recovery = plan_recovery_only(
        SuccessorInput {
            bob_dir: None,
            completed,
            snapshot: files
                .iter()
                .map(|file| (file.relative_path.clone(), file.contents.clone()))
                .collect(),
            note_texts: Vec::new(),
            pre_day: day_text.clone(),
            post_day: day_text,
            closing: None,
            day_relative: input.daily_path.clone(),
            today: input.today,
            tasks_settings: input.tasks_settings,
            note_settings: input.note_settings,
            link_unblocked: false,
            keep_moving: false,
            snapshot_complete: true,
            selection: SuccessorSelection::None,
            index: input.note_index,
            relation: None,
        },
        &BTreeSet::new(),
    );
    for (path, text) in &recovery.changed_files {
        overlay.insert(path.clone(), text.clone());
    }

    let mut postimages = BTreeMap::new();
    for (path, text) in overlay {
        let old = original.get(&path);
        if old != Some(&text) {
            postimages.insert(path, text);
        }
    }

    rows.sort_by(|left, right| {
        left.path.cmp(&right.path).then(left.line.cmp(&right.line))
    });
    let note_count = rows
        .iter()
        .map(|row| row.path.clone())
        .collect::<BTreeSet<_>>()
        .len();
    Ok(CascadePlan {
        postimages,
        task_count: rows.len(),
        in_progress_count: rows
            .iter()
            .filter(|row| row.lane == "in_progress")
            .count(),
        next_count: rows.iter().filter(|row| row.lane == "next").count(),
        note_count,
        subprojects: closure
            .projects
            .iter()
            .filter(|project| !closure.roots.contains(&project.path))
            .map(|project| project.path.clone())
            .collect(),
        pomodoro_links_removed: prune.removed_link_count,
        dependents_unblocked: recovery.unblocked.len(),
        rows,
    })
}

fn collect_members(
    files: &[FileScan],
    closure: &Closure,
    tasks_settings: &TasksSettings,
    global_filter: &str,
    gmail_folder: &str,
) -> Vec<PlannedMember> {
    let by_path = files
        .iter()
        .map(|file| (file.relative_path.as_path(), file))
        .collect::<BTreeMap<_, _>>();
    let mut members = Vec::new();
    for project in &closure.projects {
        let Some(file) = by_path.get(project.path.as_path()).copied() else {
            continue;
        };
        let view = project_context_view(
            file,
            project.project_line_index,
            tasks_settings,
        );
        let context =
            crate::native::project_dependencies::ProjectContext::for_note(
                &view,
            );
        let raw_lines = logical_lines(&file.contents);
        let anatomy = task_anatomy(&file.contents, global_filter, gmail_folder);
        for task in &file.tasks {
            if context.is_resident(task)
                && matches!(task.status, ' ' | '*' | '/' | '?')
                && is_cascade_member_line(
                    raw_lines.get(task.line_index).copied().unwrap_or_default(),
                )
            {
                let raw =
                    raw_lines.get(task.line_index).copied().unwrap_or_default();
                let ref_task = task_body(raw)
                    .is_some_and(|body| is_ref_task_kind(body, global_filter));
                let gmail = anatomy.iter().any(|row| {
                    row.owner_line == task.line_index
                        && row.role == AnatomyRole::Wire
                });
                members.push(PlannedMember {
                    path: file.relative_path.clone(),
                    line_index: task.line_index,
                    project_path: file.relative_path.clone(),
                    kind: CascadeKind::Resident,
                    lane: lane_from_status(task.status),
                    previous_status: task.status,
                    block_id: task.block_id.clone(),
                    task_id: task.task_id.clone(),
                    description: task.description.clone(),
                    project: false,
                    gmail,
                    reference: ref_task,
                });
            }
        }
        if let Some(parent) = &project.parent
            && let Some(project_task) = file
                .tasks
                .iter()
                .find(|task| task.line_index == project.project_line_index)
        {
            members.push(PlannedMember {
                path: file.relative_path.clone(),
                line_index: project.project_line_index,
                project_path: parent.clone(),
                kind: CascadeKind::Parent,
                lane: lane_from_status(project_task.status),
                previous_status: project_task.status,
                block_id: project_task.block_id.clone(),
                task_id: project_task.task_id.clone(),
                description: project_task.description.clone(),
                project: true,
                gmail: false,
                reference: false,
            });
        }
    }
    members.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.line_index.cmp(&right.line_index))
    });
    members
}

fn is_cascade_member_line(line: &str) -> bool {
    // Event Tasks and old task-root attribution are external rows, not
    // project work. Keep both the current inline-field and legacy spelling.
    !line.contains("[root::")
        && !line.contains("(root::")
        && crate::native::event_task::parse_event_span(line).is_none()
}

fn lane_from_status(status: char) -> Option<CascadeLane> {
    match status {
        '*' => Some(CascadeLane::Next),
        '/' => Some(CascadeLane::InProgress),
        _ => None,
    }
}

fn lane_name(status: char) -> &'static str {
    match status {
        '?' => "blocked",
        '*' => "next",
        '/' => "in_progress",
        _ => "ready",
    }
}

fn task_body(line: &str) -> Option<&str> {
    let close = line.find(']')?;
    Some(line[close + 1..].trim_start())
}

fn project_context_view(
    file: &FileScan,
    project_line: usize,
    settings: &TasksSettings,
) -> FileScan {
    let mut view = file.clone();
    if let Some(line) = line_at(&view.contents, project_line)
        && let Some(open) = set_task_line_status(line, ' ')
        && let Some(contents) =
            replace_line(&view.contents, project_line, &open)
    {
        view.contents = contents;
        view.tasks = parse_tasks(&view.contents, settings);
    }
    view
}

fn completed_rows(
    files: &[FileScan],
    planned: &[PlannedMember],
    roots: &[PathBuf],
) -> Vec<CompletedTask> {
    let mut rows = Vec::new();
    for member in planned {
        push_completed(&mut rows, member, false);
    }
    for root in roots {
        let Some(file) = files.iter().find(|file| file.relative_path == *root)
        else {
            continue;
        };
        if let Some(task) = file
            .tasks
            .iter()
            .find(|task| task.block_id.as_deref() == Some("prj"))
        {
            rows.push(CompletedTask {
                relative_path: file.relative_path.clone(),
                block_id: "prj".to_string(),
                task_id: task.task_id.clone().unwrap_or_default(),
                text: task.description.clone(),
                is_root: true,
            });
        }
    }
    rows
}

fn push_completed(
    rows: &mut Vec<CompletedTask>,
    member: &PlannedMember,
    is_root: bool,
) {
    let Some(block_id) = member.block_id.clone() else {
        return;
    };
    rows.push(CompletedTask {
        relative_path: member.path.clone(),
        block_id,
        task_id: member.task_id.clone().unwrap_or_default(),
        text: member.description.clone(),
        is_root,
    });
}

fn scans_for_snapshot(
    snapshot: &BTreeMap<PathBuf, String>,
    settings: &TasksSettings,
    originals: &[FileScan],
) -> Vec<FileScan> {
    snapshot
        .iter()
        .map(|(relative_path, contents)| {
            let path = originals
                .iter()
                .find(|file| file.relative_path == *relative_path)
                .map(|file| file.path.clone())
                .unwrap_or_else(|| relative_path.clone());
            FileScan {
                path,
                relative_path: relative_path.clone(),
                contents: contents.clone(),
                tasks: parse_tasks(contents, settings),
            }
        })
        .collect()
}

fn line_at(contents: &str, line_index: usize) -> Option<&str> {
    logical_lines(contents).get(line_index).copied()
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

fn refusal(code: RefusalCode, path: PathBuf, message: &str) -> Refusal {
    Refusal {
        code,
        path,
        message: message.to_string(),
    }
}
