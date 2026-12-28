//! The tasks a capture newly arms with `#agent`, and the last-gate TODO
//! confirmation for them.
//!
//! A capture that turns a task with unfinished TODOs into a live agent
//! request asks first: a dry run reports `agent_todo`, and a real run
//! refuses until `--agent-todos DIGEST` matches. The report itself comes
//! from [`confirm`]. This file works out which final tasks the capture
//! newly arms, for that question and for their links in today's note
//! ([`super::agent_links`]).
//!
//! That takes more than comparing each note with itself. A draft can move
//! tasks between notes, rename their block IDs on the way, and complete a
//! recurring task, which spawns the next one. So the planner records a
//! [`LineageStep`] for every such edit, and [`TaskLineage`] follows each
//! original task through them. A shared title or block ID alone is never
//! taken as proof that two tasks are the same.
//!
//! An ordinary capture pays for one text check per written note.

use std::{collections::HashSet, rc::Rc};

use super::*;
use crate::native::{
    agent_tags,
    task_todos::{
        card::ArmGesture,
        confirm::{self, AgentTodoReport, ArmedTask, TaskOrigin},
    },
};
use note_tasks::{NoteTaskScan, NoteTaskSettings};

/// One edit that put existing tasks on new lines.
#[derive(Debug, Clone)]
pub(super) struct LineageStep {
    pub(super) source: PathBuf,
    /// The source note just before the edit.
    pub(super) source_text: String,
    pub(super) destination: PathBuf,
    /// The destination note just after the edit.
    pub(super) destination_text: String,
    /// 0-based root lines: in `source_text`, then in `destination_text`.
    pub(super) roots: Vec<(usize, usize)>,
    /// The tasks left `source`. A recurring task stays, and its spawn
    /// continues it.
    pub(super) moved: bool,
}

/// What the planner knows about where the final tasks came from.
#[derive(Debug, Default)]
pub(super) struct TaskLineage {
    pub(super) steps: Vec<LineageStep>,
    /// Original text of each note a step touches. A new note has none.
    pub(super) originals: BTreeMap<PathBuf, String>,
    /// Tasks this capture created, by final note and block ID.
    pub(super) created: HashSet<(PathBuf, String)>,
    /// The draft, with any template expanded.
    pub(super) draft: String,
}

/// A task as it was before the capture.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Before {
    path: PathBuf,
    line: usize,
}

/// Scans of note texts. The same text comes up again and again: as a step's
/// source, as the next one's start, and as the final note.
pub(super) struct Scans<'a> {
    settings: &'a NoteTaskSettings,
    by_text: HashMap<&'a str, Rc<NoteTaskScan>>,
}

impl<'a> Scans<'a> {
    pub(super) fn new(settings: &'a NoteTaskSettings) -> Self {
        Self {
            settings,
            by_text: HashMap::new(),
        }
    }

    pub(super) fn of(&mut self, text: &'a str) -> Rc<NoteTaskScan> {
        let settings = self.settings;
        let scan = self
            .by_text
            .entry(text)
            .or_insert_with(|| Rc::new(note_tasks::scan(text, settings)));
        Rc::clone(scan)
    }
}

/// One note at some point of the capture, and where its tasks came from.
/// A task that is not listed is new.
struct Tracked<'a> {
    text: &'a str,
    tasks: BTreeMap<usize, Before>,
}

impl<'a> Tracked<'a> {
    fn start(path: &Path, text: &'a str, scans: &mut Scans<'a>) -> Self {
        let tasks = scans
            .of(text)
            .tasks()
            .iter()
            .map(|task| {
                let before = Before {
                    path: path.to_path_buf(),
                    line: task.line_index,
                };
                (task.line_index, before)
            })
            .collect();
        Self { text, tasks }
    }

    /// Follow every task through an edit that stayed inside this note.
    fn advance(&mut self, text: &'a str, scans: &mut Scans<'a>) {
        if self.text != text && !self.tasks.is_empty() {
            let pairs = pair_task_lines(
                self.text,
                text,
                &scans.of(self.text),
                &scans.of(text),
            );
            let mut tasks = std::mem::take(&mut self.tasks);
            self.tasks = pairs
                .into_iter()
                .filter_map(|(old, new)| Some((new, tasks.remove(&old)?)))
                .collect();
        }
        self.text = text;
    }
}

/// The task at `root` and the ones nested under it, in line order.
fn block_tasks(text: &str, scan: &NoteTaskScan, root: usize) -> Vec<usize> {
    let Some(task) = scan.task_at(root) else {
        return Vec::new();
    };
    let end = text
        .get(..task.block_end)
        .map_or(root + 1, |block| block.lines().count());
    scan.tasks()
        .iter()
        .map(|task| task.line_index)
        .filter(|line| *line == root || (root < *line && *line < end))
        .collect()
}

impl TaskLineage {
    /// Every tracked note after the last step.
    fn follow<'a>(
        &'a self,
        scans: &mut Scans<'a>,
    ) -> BTreeMap<&'a Path, Tracked<'a>> {
        let mut notes: BTreeMap<&Path, Tracked<'a>> = BTreeMap::new();
        let start = |path: &Path, scans: &mut Scans<'a>| {
            let original = self.originals.get(path).map_or("", String::as_str);
            Tracked::start(path, original, scans)
        };
        for step in &self.steps {
            let source = notes
                .entry(&step.source)
                .or_insert_with(|| start(&step.source, scans));
            source.advance(&step.source_text, scans);
            let old_scan = scans.of(&step.source_text);
            let new_scan = scans.of(&step.destination_text);
            let mut landed = Vec::new();
            for &(from, to) in &step.roots {
                let old = block_tasks(&step.source_text, &old_scan, from);
                let new = block_tasks(&step.destination_text, &new_scan, to);
                // Without a subtask for every subtask, only the root is sure.
                let nested = old.len() == new.len();
                for (index, old_line) in old.iter().enumerate() {
                    let before = if step.moved {
                        source.tasks.remove(old_line)
                    } else {
                        source.tasks.get(old_line).cloned()
                    };
                    let new_line = if index == 0 {
                        Some(&to)
                    } else {
                        new.get(index).filter(|_| nested)
                    };
                    landed.extend(
                        new_line.copied().map(|new_line| (new_line, before)),
                    );
                }
            }
            let destination = notes
                .entry(&step.destination)
                .or_insert_with(|| start(&step.destination, scans));
            destination.advance(&step.destination_text, scans);
            for (line, before) in landed {
                match before {
                    Some(before) => destination.tasks.insert(line, before),
                    None => destination.tasks.remove(&line),
                };
            }
        }
        notes
    }

    /// The original note and line of each task in the final note `path`, by
    /// final line. A task that is not listed is new.
    pub(super) fn origins(
        &self,
        path: &Path,
        original: &str,
        updated: &str,
        settings: &NoteTaskSettings,
    ) -> BTreeMap<usize, (PathBuf, usize)> {
        self.origins_with_scans(
            path,
            original,
            updated,
            &mut Scans::new(settings),
        )
    }

    /// Share the scans of both versions with callers comparing task states.
    pub(super) fn origins_with_scans<'a>(
        &'a self,
        path: &Path,
        original: &'a str,
        updated: &'a str,
        scans: &mut Scans<'a>,
    ) -> BTreeMap<usize, (PathBuf, usize)> {
        let mut note = self
            .follow(scans)
            .remove(path)
            .unwrap_or_else(|| Tracked::start(path, original, scans));
        note.advance(updated, scans);
        // A new task can take the ID an old one had.
        for task in scans.of(updated).tasks() {
            if let Some(id) = &task.block_id
                && self.created.contains(&(path.to_path_buf(), id.clone()))
            {
                note.tasks.remove(&task.line_index);
            }
        }
        note.tasks
            .into_iter()
            .map(|(line, before)| (line, (before.path, before.line)))
            .collect()
    }
}

/// Whether the draft itself gives a new task this block ID. Bob generates
/// the other IDs, and may pick another one on the next run.
fn draft_names(draft: &str, block_id: &str) -> bool {
    draft.match_indices(block_id).any(|(at, _)| {
        draft[..at].ends_with(['^', ':', '+'])
            && !draft[at + block_id.len()..].starts_with(|next: char| {
                next.is_ascii_alphanumeric() || matches!(next, '-' | '_')
            })
    })
}

/// What `before` was, read from its original note.
fn origin<'a>(
    before: &Before,
    originals: &BTreeMap<&Path, &'a str>,
    bob_dir: &Path,
    scans: &mut Scans<'a>,
) -> Option<TaskOrigin> {
    let text = *originals.get(before.path.as_path())?;
    let relative = before.path.strip_prefix(bob_dir).unwrap_or(&before.path);
    let scan = scans.of(text);
    confirm::existing_task(relative, text, &scan, before.line, scans.settings)
}

/// One note as the capture found it, and as it leaves it.
#[derive(Clone, Copy)]
pub(super) struct NoteEdit<'a> {
    pub(super) path: &'a Path,
    pub(super) before: &'a str,
    pub(super) after: &'a str,
}

impl NoteEdit<'_> {
    /// Whether this note could hold a task that the capture newly arms. One
    /// text check that spares an ordinary capture any more work.
    pub(super) fn mentions_agent(&self) -> bool {
        agent_tags::is_markdown_path(self.path)
            && confirm::mentions_agent(self.after)
    }

    /// Whether a line that mentions `#agent` is new or changed. Most notes
    /// that mention it do so for tasks the capture leaves alone.
    pub(super) fn adds_agent_line(&self) -> bool {
        fn lines(text: &str) -> impl Iterator<Item = &str> {
            text.lines().filter(|line| confirm::mentions_agent(line))
        }
        let known: HashSet<&str> = lines(self.before).collect();
        lines(self.after).any(|line| !known.contains(line))
    }
}

/// Every task that the capture newly arms, note by note in line order.
/// `edits` are the changed notes that [mention](NoteEdit::mentions_agent)
/// `#agent`.
pub(super) fn newly_armed(
    edits: &[NoteEdit<'_>],
    lineage: &TaskLineage,
    req_writes: &crate::native::task_complete::req_writes::ReqWritePlan,
    bob_dir: &Path,
    settings: &NoteTaskSettings,
) -> Vec<ArmedTask> {
    let scans = &mut Scans::new(settings);
    let mut notes = lineage.follow(scans);
    let mut originals: BTreeMap<&Path, &str> = lineage
        .originals
        .iter()
        .map(|(path, text)| (path.as_path(), text.as_str()))
        .collect();
    originals.extend(edits.iter().map(|edit| (edit.path, edit.before)));
    let carried: HashSet<(PathBuf, &str)> = req_writes
        .outcomes
        .iter()
        .filter_map(|outcome| outcome.carried.as_ref())
        .map(|task| (bob_dir.join(&task.path), task.block_id.as_str()))
        .collect();

    let mut armed: Vec<ArmedTask> = Vec::new();
    for &NoteEdit {
        path,
        before,
        after,
    } in edits
    {
        let mut note = notes
            .remove(path)
            .unwrap_or_else(|| Tracked::start(path, before, scans));
        note.advance(after, scans);
        let scan = scans.of(after);
        let relative = path.strip_prefix(bob_dir).unwrap_or(path);
        armed.extend(confirm::newly_armed_tasks(
            &confirm::slashes(relative),
            after,
            &scan,
            settings,
            |task| {
                let id = task.block_id.as_deref();
                let created = id.is_some_and(|id| {
                    lineage.created.contains(&(path.into(), id.to_owned()))
                });
                let existing = note
                    .tasks
                    .get(&task.line_index)
                    .filter(|_| !created)
                    .and_then(|before| {
                        origin(before, &originals, bob_dir, scans)
                    });
                let gesture = match id {
                    Some(id) if carried.contains(&(path.into(), id)) => {
                        ArmGesture::Carry
                    }
                    _ => ArmGesture::Arm,
                };
                let origin = existing.unwrap_or_else(|| TaskOrigin::New {
                    name: id
                        .filter(|id| draft_names(&lineage.draft, id))
                        .map(str::to_owned),
                });
                Some((gesture, origin))
            },
        ));
    }
    armed
}

/// The `agent_todo` report of the final staged notes, or `None` when the
/// capture arms no task that has TODOs. The caller fills in `confirm`.
pub(super) fn detect_agent_todos(
    batch: &PlannedCaptureBatch,
    bob_dir: &Path,
) -> Option<AgentTodoReport> {
    let edits: Vec<NoteEdit<'_>> = batch
        .text_files
        .iter()
        .map(|file| NoteEdit {
            path: &file.target,
            before: &file.original_target,
            after: &file.updated_target,
        })
        .filter(NoteEdit::mentions_agent)
        .collect();
    if !edits.iter().any(|edit| confirm::mentions_todo(edit.after)) {
        return None;
    }
    confirm::report(newly_armed(
        &edits,
        &batch.task_lineage,
        &batch.req_write_plan,
        bob_dir,
        &note_tasks::read_settings(bob_dir),
    ))
}

/// Ask before the capture arms a task that has TODOs.
///
/// Runs last, once nothing else can refuse the draft. A dry run gets the
/// report, and both approvals in both rerun lines when a mail close needs
/// one too. A real run is refused until the caller passes the digest of
/// exactly this report.
pub(super) fn gate_agent_todos(
    request: &CaptureRequest,
    batch: &mut PlannedCaptureBatch,
) -> Result<Option<AgentTodoReport>, CaptureError> {
    let Some(mut report) = detect_agent_todos(batch, &request.bob_dir) else {
        return Ok(None);
    };
    report.confirm = confirmation_command(
        request,
        Approvals {
            // A real run gets here only with this digest already accepted.
            mail_close: batch
                .mail_close
                .as_ref()
                .map(|mail| mail.digest.as_str()),
            agent_todos: Some(&report.digest),
        },
    );
    if request.dry_run {
        if let Some(mail) = batch.mail_close.as_mut() {
            mail.confirm.clone_from(&report.confirm);
        }
        return Ok(Some(report));
    }
    let Some(refusal) = confirm::refusal(
        &report,
        request.agent_todos.as_deref(),
        "this capture",
    ) else {
        return Ok(None);
    };
    let mut extra = serde_json::Map::new();
    extra.insert(
        "agent_todo".to_owned(),
        serde_json::to_value(&report).map_err(|error| {
            CaptureError::io(format!("could not report the TODOs: {error}"))
        })?,
    );
    Err(CaptureError::io_code(refusal.message, refusal.code).with_extra(extra))
}

#[cfg(test)]
mod tests;
