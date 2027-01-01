//! Project recognition and effective-blocking reasons
//! (`docs/task-dependencies.md` §13.1, §13.3).
//!
//! Project prerequisites are ordinary Depends-On links on the open `^prj`
//! task. Their projected task ids and openness come from the existing task
//! dependency model; this module only adds the project-resident rule.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;

use super::super::idea_notes;
use super::super::projects::{
    frontmatter_is_project, frontmatter_value, parse_frontmatter, ProjectStatus,
};
use super::super::task_status_hooks::{
    canonical_daily_date, fenced_lines, logical_lines, FileScan, TaskLine,
};
use super::super::vault_links::NoteIndex;

pub(crate) fn is_project_task_id(block_id: Option<&str>) -> bool {
    // Project recognition is exact. Capture reserves case-insensitive
    // look-alikes only to avoid minting confusing ids; `^PRJ` is still
    // an ordinary task everywhere that derives project behavior.
    block_id == Some("prj")
}

/// A note's project shape and the location of its sole open `^prj` task.
///
/// A project's tasks live in two notes when it has an idea note
/// (`docs/idea-notes.md`). [`ProjectContext::for_notes`] joins them;
/// [`ProjectContext::for_note`] sees one note only.
#[derive(Debug, Clone)]
pub(crate) struct ProjectContext {
    /// Vault-relative note path.
    pub(crate) relative_path: PathBuf,
    /// Whether the note satisfies `project(T)` in §13.1.
    pub(crate) recognised: bool,
    /// Index into `FileScan::tasks` for the project's open `^prj` task.
    project_task_index: Option<usize>,
    /// Logical line index for the project's open `^prj` task.
    project_task_line_index: Option<usize>,
    /// The project's own inline `scheduled` value.
    pub(crate) scheduled: Option<NaiveDate>,
    /// Fenced logical-line indices; fenced task-looking lines are not
    /// project residents (§13.1).
    fenced: BTreeSet<usize>,
    /// The recognised project whose parked tasks this idea note holds.
    parked_for: Option<ParkedFor>,
    /// File indices of this project's idea notes.
    idea_notes: Vec<usize>,
}

#[derive(Debug, Clone)]
struct ParkedFor {
    file_index: usize,
    path: PathBuf,
}

impl ProjectContext {
    /// Build the project context for one scanned note.
    pub(crate) fn for_note(file: &FileScan) -> Self {
        Self::build(file, false)
    }

    /// The context of every scanned note, in `files` order, with each idea
    /// note joined to the recognised project that owns it.
    pub(crate) fn for_notes(
        files: &[FileScan],
        note_index: &NoteIndex,
    ) -> Vec<Self> {
        Self::joined(files, note_index, false)
    }

    /// [`for_notes`](Self::for_notes) as `bob projects sync` settles them.
    ///
    /// A terminal frontmatter `status:` whose sole `^prj` is open reopens
    /// to `wip` in the same sync pass (`PrjTask::target_status`), so a
    /// planner running ahead of that flip (the project-cancel restore)
    /// already sees a live project and derives the blocking reconcile will.
    pub(crate) fn for_notes_after_lifecycle(
        files: &[FileScan],
        note_index: &NoteIndex,
    ) -> Vec<Self> {
        Self::joined(files, note_index, true)
    }

    fn joined(
        files: &[FileScan],
        note_index: &NoteIndex,
        reopen_terminal_status: bool,
    ) -> Vec<Self> {
        let mut contexts: Vec<Self> = files
            .iter()
            .map(|file| Self::build(file, reopen_terminal_status))
            .collect();
        let owners = idea_notes::owners_among(
            files.iter().map(|file| {
                (file.relative_path.as_path(), file.contents.as_str())
            }),
            Some(note_index),
        );
        for (idea_note, owner) in owners {
            let position = |path: &Path| {
                files.iter().position(|file| file.relative_path == path)
            };
            let (Some(idea_index), Some(owner_index)) =
                (position(&idea_note), position(&owner))
            else {
                continue;
            };
            if !contexts[owner_index].recognised {
                continue;
            }
            contexts[owner_index].idea_notes.push(idea_index);
            contexts[idea_index].parked_for = Some(ParkedFor {
                file_index: owner_index,
                path: owner,
            });
        }
        contexts
    }

    fn build(file: &FileScan, reopen_terminal_status: bool) -> Self {
        let lines = logical_lines(&file.contents);
        let mut context = Self {
            relative_path: file.relative_path.clone(),
            recognised: false,
            project_task_index: None,
            project_task_line_index: None,
            scheduled: None,
            fenced: fenced_lines(&lines, 0..lines.len()),
            parked_for: None,
            idea_notes: Vec::new(),
        };
        let Some(frontmatter) = parse_frontmatter(&file.contents) else {
            return context;
        };
        // With `reopen_terminal_status`, a terminal status still needs a
        // sole open `^prj` below, which is exactly when sync reopens it.
        if !frontmatter_is_project(&frontmatter)
            || (!reopen_terminal_status
                && ProjectStatus::parse(frontmatter_value(
                    &frontmatter,
                    "status",
                ))
                .is_terminal())
            || canonical_daily_date(&file.relative_path).is_some()
        {
            return context;
        }

        let open_prj = file
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, task)| is_open_prj_task(task, &context.fenced))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let [project_task_index] = open_prj.as_slice() else {
            return context;
        };

        context.recognised = true;
        context.project_task_index = Some(*project_task_index);
        context.project_task_line_index =
            Some(file.tasks[*project_task_index].line_index);
        context.scheduled = file.tasks[*project_task_index].scheduled;
        context
    }

    /// Index of the `^prj` task in the scanned note, when this is a project.
    pub(crate) fn project_task_index(&self) -> Option<usize> {
        self.recognised.then_some(self.project_task_index).flatten()
    }

    /// Whether `task` is this note's recognised open `^prj` line.
    pub(crate) fn is_project_task(&self, task: &TaskLine) -> bool {
        self.recognised && self.project_task_line_index == Some(task.line_index)
    }

    /// Whether a logical line sits inside a fenced block: fenced
    /// task-looking lines are never residents and reconcile never
    /// edits them.
    pub(crate) fn is_fenced(&self, line_index: usize) -> bool {
        self.fenced.contains(&line_index)
    }

    /// The note whose `^prj` blocks the tasks here: the owner's note for a
    /// joined idea note, otherwise this note.
    pub(crate) fn project_path(&self) -> &Path {
        self.parked_for
            .as_ref()
            .map_or(&self.relative_path, |owner| &owner.path)
    }

    /// File index of [`project_path`](Self::project_path), given this note's
    /// own index.
    pub(crate) fn project_file(&self, file_index: usize) -> usize {
        self.parked_for
            .as_ref()
            .map_or(file_index, |owner| owner.file_index)
    }

    /// File indices of every note that holds this project's tasks: its own
    /// note, then its idea notes.
    pub(crate) fn resident_files(
        &self,
        file_index: usize,
    ) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(file_index).chain(self.idea_notes.iter().copied())
    }

    /// Whether `task` is an open resident: physically in the project's note
    /// or its idea note, except `^prj`, including nested and `#ref` tasks;
    /// fenced and unrecognised status lines are excluded (§13.1).
    pub(crate) fn is_resident(&self, task: &TaskLine) -> bool {
        (self.recognised || self.parked_for.is_some()) && self.may_reside(task)
    }

    /// Whether `task` is a resident wherever its note's tasks belong to a
    /// project. For callers that read one note and learn its owner later.
    pub(crate) fn may_reside(&self, task: &TaskLine) -> bool {
        task.status_recognized
            && task.status_type.is_open()
            && !is_project_task_id(task.block_id.as_deref())
            && !self.fenced.contains(&task.line_index)
    }

    /// Open ids that may block the task at `task_index`. Ids of the project's
    /// own tasks never count for its recognised `^prj` (PDR7), even when a
    /// dirty `[dependsOn::]` still lists them. An ordinary `^prj`-shaped task
    /// in an unrecognised note follows normal dependency rules.
    pub(crate) fn blocking_open_ids(
        &self,
        files: &[FileScan],
        file_index: usize,
        task_index: usize,
        open_ids: &[String],
    ) -> Vec<String> {
        if open_ids.is_empty() || self.project_task_index() != Some(task_index)
        {
            return open_ids.to_vec();
        }
        let internal: BTreeSet<&str> = self
            .resident_files(file_index)
            .flat_map(|index| &files[index].tasks)
            .filter_map(|task| task.task_id.as_deref())
            .collect();
        open_ids
            .iter()
            .filter(|id| !internal.contains(id.as_str()))
            .cloned()
            .collect()
    }
}

/// Whether `task` is an open `^prj` completion-criteria task.
fn is_open_prj_task(task: &TaskLine, fenced: &BTreeSet<usize>) -> bool {
    is_project_task_id(task.block_id.as_deref())
        && task.status_recognized
        && task.status_type.is_open()
        && !fenced.contains(&task.line_index)
}

/// A project's own blocking inputs (§13.3), derived from the ordinary
/// Depends-On line and inline schedule on its `^prj` task.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ProjectBlockReasons {
    /// Open prerequisite ids projected from the `^prj` Depends-On line.
    pub(crate) open_dependency_ids: Vec<String>,
    /// Project `scheduled` date when strictly later than today.
    pub(crate) future_scheduled: Option<NaiveDate>,
}

impl ProjectBlockReasons {
    /// Whether the project contributes no reason.
    pub(crate) fn is_empty(&self) -> bool {
        self.open_dependency_ids.is_empty() && self.future_scheduled.is_none()
    }
}

/// Pure project reasons for one recognised project. Open dependency ids are
/// supplied by the existing task dependency projection for the `^prj` line.
pub(crate) fn project_block_reasons(
    context: &ProjectContext,
    project_open_dependency_ids: &[String],
    today: NaiveDate,
) -> ProjectBlockReasons {
    if !context.recognised {
        return ProjectBlockReasons::default();
    }
    let mut open_dependency_ids = project_open_dependency_ids.to_vec();
    open_dependency_ids.sort();
    open_dependency_ids.dedup();
    ProjectBlockReasons {
        open_dependency_ids,
        future_scheduled: context.scheduled.filter(|date| *date > today),
    }
}

/// Why a task is Blocked, with the §13.9 reason kinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlockReason {
    /// The task's own Depends-On line has an open prerequisite.
    LocalDependency { open_ids: Vec<String> },
    /// The task's own `scheduled` is after today.
    LocalSchedule { date: NaiveDate },
    /// The task's project has open prerequisites on `^prj`.
    ProjectDependency {
        project: PathBuf,
        open_ids: Vec<String>,
    },
    /// The task's project `^prj` schedule is after today.
    ProjectSchedule { project: PathBuf, date: NaiveDate },
}

impl BlockReason {
    /// The §13.9 reason kind for reconcile, capture, and plugin JSON.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::LocalDependency { .. } => "local_dependency",
            Self::LocalSchedule { .. } => "local_schedule",
            Self::ProjectDependency { .. } => "project_dependency",
            Self::ProjectSchedule { .. } => "project_schedule",
        }
    }
}

/// Pure effective-blocking reasons for one task (§13.3): its own open
/// prerequisites and future schedule, plus its project's own and inherited
/// reasons when it is a resident. A `^prj` reports its own reasons as local
/// reasons and only inherited reasons as project reasons.
pub(crate) fn effective_block_reasons(
    task: &TaskLine,
    local_open_dependency_ids: &[String],
    context: &ProjectContext,
    project_reasons: &ProjectBlockReasons,
    inherited_reasons: &[(PathBuf, ProjectBlockReasons)],
    today: NaiveDate,
) -> Vec<BlockReason> {
    let mut reasons = Vec::new();
    if !local_open_dependency_ids.is_empty() {
        let mut open_ids = local_open_dependency_ids.to_vec();
        open_ids.sort();
        open_ids.dedup();
        reasons.push(BlockReason::LocalDependency { open_ids });
    }
    if let Some(date) = task.scheduled
        && date > today
    {
        reasons.push(BlockReason::LocalSchedule { date });
    }
    if context.is_resident(task) {
        append_project_reasons(
            &mut reasons,
            context.project_path(),
            project_reasons,
        );
        append_inherited_reasons(&mut reasons, inherited_reasons);
    } else if context.is_project_task(task) {
        append_inherited_reasons(&mut reasons, inherited_reasons);
    }
    reasons
}

fn append_inherited_reasons(
    reasons: &mut Vec<BlockReason>,
    inherited: &[(PathBuf, ProjectBlockReasons)],
) {
    for (project, project_reasons) in inherited {
        append_project_reasons(reasons, project, project_reasons);
    }
}

fn append_project_reasons(
    reasons: &mut Vec<BlockReason>,
    project: &Path,
    project_reasons: &ProjectBlockReasons,
) {
    if !project_reasons.open_dependency_ids.is_empty() {
        reasons.push(BlockReason::ProjectDependency {
            project: project.to_path_buf(),
            open_ids: project_reasons.open_dependency_ids.clone(),
        });
    }
    if let Some(date) = project_reasons.future_scheduled {
        reasons.push(BlockReason::ProjectSchedule {
            project: project.to_path_buf(),
            date,
        });
    }
}
