//! TODO marks and pills on the task text a capture shows.
//!
//! A capture shows the tasks it writes in three places: the `lines` of a
//! task block, the `preview_rows` of a new task, and the `task_line` of a new
//! task without rows, such as a project's `^prj`. All of them take their
//! marks from the note as the capture leaves it, because a row alone does not
//! say what counts: a comment opened above a task hides the TODOs inside it.
//!
//! So the detector ([`NoteTodos`]) runs at most once per final note, and only
//! when a shown line holds the marker word. It reads staged text, never a
//! file. A row that cannot be matched to a final line gets no marks, and a
//! pill shows once per task: the task's block has it when there is one.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use super::*;
use crate::native::task_todos::{confirm::mentions_todo, display::NoteTodos};
use note_tasks::{NoteTaskScan, NoteTaskSettings};

/// The final notes whose TODOs this capture shows, each read once.
#[derive(Default)]
pub(super) struct StagedTodos {
    notes: HashMap<PathBuf, StagedNote>,
    /// Every detector run, for the tests that count them.
    #[cfg(test)]
    pub(super) reads: Vec<PathBuf>,
}

struct StagedNote {
    text: String,
    scan: NoteTaskScan,
    todos: NoteTodos,
}

/// A task this capture created.
pub(super) struct NewTask {
    /// Its place in the batch's items.
    pub(super) item: usize,
    pub(super) note: PathBuf,
    pub(super) found_by: FoundBy,
}

/// How a new task is found in its final note.
pub(super) enum FoundBy {
    BlockId(String),
    /// Its 0-based line, followed there from where it was inserted.
    Line(usize),
}

impl StagedTodos {
    fn read(
        &mut self,
        path: &Path,
        text: String,
        scan: NoteTaskScan,
        settings: &NoteTaskSettings,
    ) -> &StagedNote {
        #[cfg(test)]
        self.reads.push(path.to_path_buf());
        let todos = NoteTodos::read(&text, Some(&scan), settings);
        let note = StagedNote { text, scan, todos };
        self.notes
            .entry(path.to_path_buf())
            .insert_entry(note)
            .into_mut()
    }

    /// The note at `path`, whose final text is `text`.
    fn note(
        &mut self,
        path: &Path,
        text: &str,
        settings: &NoteTaskSettings,
    ) -> &StagedNote {
        let known = self.notes.get(path).is_some_and(|note| note.text == text);
        if known {
            return &self.notes[path];
        }
        let scan = note_tasks::scan(text, settings);
        self.read(path, text.to_owned(), scan, settings)
    }

    /// Mark the final lines of `blocks`, which are all in the note at `path`.
    /// `text` and `scan` are that note as the capture leaves it. A removed
    /// line is not in it, and keeps no marks.
    pub(super) fn mark_blocks<'a>(
        &mut self,
        path: &Path,
        text: String,
        scan: NoteTaskScan,
        settings: &NoteTaskSettings,
        blocks: impl Iterator<Item = &'a mut TaskBlockJson>,
    ) {
        let blocks: Vec<_> = blocks
            .filter(|block| {
                let mut rows = block.lines.iter().filter(|row| is_final(row));
                rows.any(|row| mentions_todo(&row.text))
            })
            .collect();
        if blocks.is_empty() {
            return;
        }
        let todos = &self.read(path, text, scan, settings).todos;
        for block in blocks {
            // `line` is one-based, and the task's line is the first row.
            let rows = block.lines.iter_mut().filter(|row| is_final(row));
            for (line, row) in (block.line - 1..).zip(rows) {
                row.todo_marks = todos.marks(line, &row.text);
                row.todo = todos.pill(line);
            }
        }
    }

    /// Mark the rows of each task this capture created. Call it after the last
    /// edit, once every row shows its final text.
    pub(super) fn mark_new_tasks(
        &mut self,
        tasks: impl IntoIterator<Item = NewTask>,
        items: &mut [PlannedCaptureItem],
        blocks: &[TaskBlockJson],
        planner: &CaptureBatchPlanner,
        bob_dir: &Path,
        settings: &NoteTaskSettings,
    ) {
        for task in tasks {
            let result = &mut items[task.item].result;
            let Some(text) = planner.staged_text(&task.note) else {
                continue;
            };
            // Without rows only the task's own line shows, but its pill also
            // counts the TODOs beneath it.
            let relevant = if result.preview_rows.is_empty() {
                mentions_todo(text)
            } else {
                result
                    .preview_rows
                    .iter()
                    .any(|row| mentions_todo(&row.text))
            };
            if !relevant {
                continue;
            }
            let note = self.note(&task.note, text, settings);
            let found = match &task.found_by {
                FoundBy::BlockId(id) => match note.scan.by_block_id(id) {
                    BlockIdLookup::Found(found) => Some(found),
                    _ => None,
                },
                FoundBy::Line(line) => note.scan.task_at(*line),
            };
            let Some(found) = found else {
                continue;
            };
            let first = found.line_index;
            let block: Vec<&str> =
                task_block_text(text, first, found.block_end)
                    .lines()
                    .collect();
            // A task block already shows the pill of each task in it.
            let carded = |line: usize| {
                blocks.iter().any(|block| {
                    let rows = block.lines.iter().filter(|row| is_final(row));
                    (block.line..block.line + rows.count())
                        .contains(&(line + 1))
                        && bob_dir.join(&block.relative_target) == task.note
                })
            };
            let pill =
                |line: usize| note.todos.pill(line).filter(|_| !carded(line));
            if result.preview_rows.is_empty() {
                if block.first() == Some(&result.task_line.as_str()) {
                    result.task_line_todos = TaskLineTodosJson {
                        marks: note.todos.marks(first, &result.task_line),
                        pill: pill(first),
                    };
                }
                continue;
            }
            let rows = &mut result.preview_rows;
            let shown: Vec<&str> =
                rows.iter().map(|row| row.text.as_str()).collect();
            let lines = matching_lines(&shown, &block);
            for (row, line) in rows.iter_mut().zip(lines) {
                if let Some(line) = line.map(|line| first + line) {
                    row.todo_marks = note.todos.marks(line, &row.text);
                    row.todo = pill(line);
                }
            }
        }
    }
}

/// Whether a row of a block diff is a line of the final note.
fn is_final(row: &BlockLineJson) -> bool {
    row.change != BlockLineChange::Removed
}

/// The lines of the task on `first`, down to the byte offset `end`.
fn task_block_text(text: &str, first: usize, end: usize) -> &str {
    let start = text
        .split_inclusive('\n')
        .take(first)
        .map(str::len)
        .sum::<usize>();
    text.get(start..end).unwrap_or_default()
}

/// The line of `block` that each of `rows` shows. Both start with the task's
/// own line; the block may since have gained, lost, or changed other lines.
/// A line text that is not equally often in both proves nothing, and neither
/// does a new order, so those rows have no match.
fn matching_lines(rows: &[&str], block: &[&str]) -> Vec<Option<usize>> {
    if rows.first() != block.first() {
        return vec![None; rows.len()];
    }
    if rows == block {
        return (0..rows.len()).map(Some).collect();
    }
    let mut places: BTreeMap<&str, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (at, row) in rows.iter().enumerate() {
        places.entry(row).or_default().0.push(at);
    }
    for (at, line) in block.iter().enumerate() {
        if let Some(place) = places.get_mut(line) {
            place.1.push(at);
        }
    }
    let mut matches = vec![None; rows.len()];
    for (shown, found) in places.into_values() {
        if shown.len() == found.len() {
            for (row, line) in shown.into_iter().zip(found) {
                matches[row] = Some(line);
            }
        }
    }
    if !matches.iter().flatten().is_sorted() {
        matches.fill(None);
        matches[0] = Some(0);
    }
    matches
}

#[cfg(test)]
mod tests;
