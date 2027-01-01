//! Project-tree closure and fail-closed validation for a cascade.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
};

use crate::native::{
    done_archive::is_archive_path,
    idea_notes,
    project_dependencies::project_parent_target,
    projects::{
        frontmatter_is_project, frontmatter_value, parse_frontmatter,
        ProjectStatus,
    },
    task_complete::is_recurring_task_line,
    task_status_hooks::{fenced_lines, logical_lines, FileScan},
    vault_links::{LinkResolution, NoteIndex},
};

const MAX_PROJECT_DEPTH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefusalCode {
    MalformedProjectTask,
    MissingProjectTask,
    ProjectCycle,
    TooDeep,
    AmbiguousParent,
    RecurringRoot,
    InvalidRoot,
    InvalidStamp,
    DailyRead,
}

impl RefusalCode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::MalformedProjectTask => "malformed_project_task",
            Self::MissingProjectTask => "missing_project_task",
            Self::ProjectCycle => "project_parent_cycle",
            Self::TooDeep => "project_depth_exceeded",
            Self::AmbiguousParent => "ambiguous_project_parent",
            Self::RecurringRoot => "recurring_project_task",
            Self::InvalidRoot => "invalid_project_root",
            Self::InvalidStamp => "invalid_cascade_stamp",
            Self::DailyRead => "daily_read_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) code: RefusalCode,
    pub(crate) path: PathBuf,
    pub(crate) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectMember {
    pub(crate) path: PathBuf,
    pub(crate) parent: Option<PathBuf>,
    pub(crate) project_line_index: usize,
    /// The notes that hold this project's parked tasks.
    pub(crate) idea_notes: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Closure {
    /// Root projects plus every active direct and indirect sub-project.
    pub(crate) projects: Vec<ProjectMember>,
    pub(crate) roots: BTreeSet<PathBuf>,
}

#[derive(Debug, Clone)]
struct ProjectNote {
    file_index: usize,
    path: PathBuf,
    parent: Option<PathBuf>,
    ambiguous_parent_candidates: Vec<PathBuf>,
    active: bool,
}

pub(crate) fn plan_membership(
    files: &[FileScan],
    roots: &[PathBuf],
    index: &NoteIndex,
) -> Result<Closure, Refusal> {
    let projects = project_notes(files, index);
    let active_by_path = projects
        .iter()
        .filter(|note| note.active)
        .map(|note| (note.path.clone(), note.file_index))
        .collect::<BTreeMap<_, _>>();
    let by_file = projects
        .iter()
        .map(|note| (note.file_index, note))
        .collect::<BTreeMap<_, _>>();

    let mut closure = Closure {
        projects: Vec::new(),
        roots: roots.iter().cloned().collect(),
    };
    let mut discovered = BTreeSet::new();
    let mut processed = BTreeSet::new();
    let mut queue = VecDeque::new();
    for root in roots {
        let Some(note) = projects.iter().find(|note| note.path == *root) else {
            return Err(refusal(
                RefusalCode::InvalidRoot,
                root,
                "the cascade root is not a project note in the snapshot",
            ));
        };
        if !note.active {
            return Err(refusal(
                RefusalCode::InvalidRoot,
                root,
                "the cascade root is already Done or Canceled",
            ));
        }
        let file = &files[note.file_index];
        let project_line = validate_project_task(file, true)?;
        if is_recurring_task_line(raw_line(file, project_line)) {
            return Err(refusal(
                RefusalCode::RecurringRoot,
                root,
                "the root project's ^prj task is recurring and cannot be canceled as a cascade",
            ));
        }
        if discovered.insert(root.clone()) {
            queue.push_back((note.file_index, 0usize, None::<PathBuf>));
        }
    }

    while let Some((file_index, depth, parent)) = queue.pop_front() {
        let note = by_file[&file_index];
        if !processed.insert(note.path.clone()) {
            return Err(refusal(
                RefusalCode::ProjectCycle,
                &note.path,
                "the project-parent graph cycles through this cascade",
            ));
        }
        if depth > MAX_PROJECT_DEPTH {
            return Err(refusal(
                RefusalCode::TooDeep,
                &note.path,
                "the project cascade is deeper than 16 levels",
            ));
        }
        let project_line =
            validate_project_task(&files[file_index], depth == 0)?;
        closure.projects.push(ProjectMember {
            path: note.path.clone(),
            parent,
            project_line_index: project_line,
            idea_notes: Vec::new(),
        });

        for child in projects.iter().filter(|child| {
            child.active && child.parent.as_deref() == Some(note.path.as_path())
        }) {
            if closure.roots.contains(&child.path)
                || discovered.contains(&child.path)
            {
                return Err(refusal(
                    RefusalCode::ProjectCycle,
                    &child.path,
                    "the project-parent graph cycles through this cascade",
                ));
            }
            let child_depth = depth + 1;
            if child_depth > MAX_PROJECT_DEPTH {
                return Err(refusal(
                    RefusalCode::TooDeep,
                    &child.path,
                    "the project cascade is deeper than 16 levels",
                ));
            }
            // Every active descendant that joins the closure must have one
            // live ^prj line. A missing or duplicate line is not skipped.
            validate_project_task(&files[child.file_index], false)?;
            discovered.insert(child.path.clone());
            queue.push_back((
                child.file_index,
                child_depth,
                Some(note.path.clone()),
            ));
        }
    }

    let closure_paths = closure
        .projects
        .iter()
        .map(|project| project.path.clone())
        .collect::<BTreeSet<_>>();

    // A basename-only parent can be ambiguous even when one candidate is
    // in the closure. Failing closed avoids silently omitting that branch.
    for note in projects.iter().filter(|note| note.active) {
        if note
            .ambiguous_parent_candidates
            .iter()
            .any(|candidate| closure_paths.contains(candidate))
        {
            return Err(refusal(
                RefusalCode::AmbiguousParent,
                &note.path,
                "this project could join the cascade only through an ambiguous parent basename",
            ));
        }
        if let Some(parent_path) = &note.parent
            && closure_paths.contains(parent_path)
            && !discovered.contains(&note.path)
        {
            // Normally the traversal above includes this note. Keep this
            // guard explicit so malformed active descendants cannot vanish.
            validate_project_task(&files[note.file_index], false)?;
            return Err(refusal(
                RefusalCode::ProjectCycle,
                &note.path,
                "the active descendant could not be placed in the cascade closure",
            ));
        }
    }

    detect_parent_cycles(&projects, &active_by_path, &closure_paths)?;
    let depth_by_path = closure
        .projects
        .iter()
        .map(|project| {
            (
                project.path.clone(),
                project_depth(project, &closure.projects),
            )
        })
        .collect::<BTreeMap<_, _>>();
    closure.projects.sort_by(|left, right| {
        let left_depth =
            depth_by_path.get(&left.path).copied().unwrap_or_default();
        let right_depth =
            depth_by_path.get(&right.path).copied().unwrap_or_default();
        left_depth
            .cmp(&right_depth)
            .then(left.path.cmp(&right.path))
    });
    let owners = idea_notes::owners_among(
        files
            .iter()
            .map(|file| (file.relative_path.as_path(), file.contents.as_str())),
        Some(index),
    );
    for (idea_note, owner) in owners {
        if let Some(project) = closure
            .projects
            .iter_mut()
            .find(|project| project.path == owner)
        {
            project.idea_notes.push(idea_note);
        }
    }
    Ok(closure)
}

fn project_notes(files: &[FileScan], index: &NoteIndex) -> Vec<ProjectNote> {
    files
        .iter()
        .enumerate()
        .filter_map(|(file_index, file)| {
            if is_archive_path(&file.relative_path) {
                return None;
            }
            let frontmatter = parse_frontmatter(&file.contents)?;
            if !frontmatter_is_project(&frontmatter) {
                return None;
            }
            let status =
                ProjectStatus::parse(frontmatter_value(&frontmatter, "status"));
            let active = !matches!(
                status,
                ProjectStatus::Done | ProjectStatus::Canceled
            );
            let (parent, ambiguous_parent_candidates) =
                match project_parent_target(&file.contents) {
                    Some(target) => match index
                        .resolve_detailed(Some(&file.relative_path), &target)
                    {
                        LinkResolution::Found(path)
                            if path != file.relative_path =>
                        {
                            (Some(path), Vec::new())
                        }
                        LinkResolution::Ambiguous => {
                            (None, index.basename_candidates(&target))
                        }
                        LinkResolution::Found(_) | LinkResolution::Missing => {
                            (None, Vec::new())
                        }
                    },
                    None => (None, Vec::new()),
                };
            Some(ProjectNote {
                file_index,
                path: file.relative_path.clone(),
                parent,
                ambiguous_parent_candidates,
                active,
            })
        })
        .collect()
}

fn validate_project_task(
    file: &FileScan,
    root: bool,
) -> Result<usize, Refusal> {
    let lines = logical_lines(&file.contents);
    let refs = lines.to_vec();
    let fenced = fenced_lines(&refs, 0..refs.len());
    let project_rows = file
        .tasks
        .iter()
        .filter(|task| {
            task.block_id.as_deref() == Some("prj")
                && !fenced.contains(&task.line_index)
        })
        .collect::<Vec<_>>();
    match project_rows.as_slice() {
        [] => Err(refusal(
            RefusalCode::MissingProjectTask,
            &file.relative_path,
            "an active project descendant has no ^prj task",
        )),
        [task] if task.status_recognized => {
            let allowed_root_cancel = root && task.status == '-';
            if task.status_type.is_open() || allowed_root_cancel {
                Ok(task.line_index)
            } else {
                Err(refusal(
                    RefusalCode::MalformedProjectTask,
                    &file.relative_path,
                    "the project note's sole ^prj task is not open",
                ))
            }
        }
        [_] => Err(refusal(
            RefusalCode::MalformedProjectTask,
            &file.relative_path,
            "the project note's ^prj task has an unrecognized status",
        )),
        _ => Err(refusal(
            RefusalCode::MalformedProjectTask,
            &file.relative_path,
            "the project note has duplicate ^prj tasks",
        )),
    }
}

fn detect_parent_cycles(
    projects: &[ProjectNote],
    active_by_path: &BTreeMap<PathBuf, usize>,
    closure_paths: &BTreeSet<PathBuf>,
) -> Result<(), Refusal> {
    for start in closure_paths {
        let mut current = Some(start.clone());
        let mut seen = BTreeSet::new();
        for _ in 0..=MAX_PROJECT_DEPTH + 1 {
            let Some(path) = current else { break };
            if !seen.insert(path.clone()) {
                return Err(refusal(
                    RefusalCode::ProjectCycle,
                    &path,
                    "the project-parent graph cycles through this cascade",
                ));
            }
            let Some(file_index) = active_by_path.get(&path) else {
                break;
            };
            let Some(note) =
                projects.iter().find(|note| note.file_index == *file_index)
            else {
                break;
            };
            current = note.parent.clone();
        }
    }
    Ok(())
}

fn project_depth(project: &ProjectMember, projects: &[ProjectMember]) -> usize {
    let mut depth = 0;
    let mut current = project.parent.as_deref();
    let mut seen = BTreeSet::new();
    while let Some(path) = current {
        if !seen.insert(path.to_path_buf()) {
            break;
        }
        let Some(parent) =
            projects.iter().find(|candidate| candidate.path == path)
        else {
            break;
        };
        depth += 1;
        current = parent.parent.as_deref();
    }
    depth
}

fn raw_line(file: &FileScan, line_index: usize) -> &str {
    logical_lines(&file.contents)
        .get(line_index)
        .copied()
        .unwrap_or_default()
}

fn refusal(code: RefusalCode, path: &Path, message: &str) -> Refusal {
    Refusal {
        code,
        path: path.to_path_buf(),
        message: message.to_string(),
    }
}
