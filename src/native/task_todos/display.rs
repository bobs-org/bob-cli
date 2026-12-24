//! TODO marks on the text a surface shows in place of the raw line.
//!
//! The detector's spans point into the raw line, but a client gets a shorter
//! text: a note without its bullet, or a title without its fields. This
//! module moves the marks onto that text, so no client needs a detector of
//! its own. A mark that cannot be placed is left out, because a missing mark
//! is better than one on the wrong words.

use std::{collections::HashMap, ops::Range};

use serde::Serialize;

use super::{
    checkbox_lead, is_armed, line_items,
    mask::{Comment, MaskedLine},
    note_todos_in, TodoItem, TodoKind, WORD,
};
use crate::native::{
    capture::line_spans,
    note_tasks::{self, NoteTaskScan, NoteTaskSettings},
};

/// One marker on a shown text. Ranges are half-open UTF-8 byte pairs in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TodoMark {
    pub(crate) header_range: [usize; 2],
    /// The parts of the body to warm.
    pub(crate) body_ranges: Vec<[usize; 2]>,
    /// The marker sits in a closed task, so it is drawn faded.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) faded: bool,
}

/// The pill after a task's title. A task without TODOs has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct TodoPill {
    pub(crate) count: usize,
    pub(crate) armed: bool,
}

/// Every TODO of one note, by 0-based line.
#[derive(Debug, Default)]
pub(crate) struct NoteTodos {
    lines: HashMap<usize, LineTodos>,
    pills: HashMap<usize, TodoPill>,
}

/// The markers of one line, in order. A line belongs to one task, so all of
/// them are faded or none is.
#[derive(Debug)]
struct LineTodos {
    raw: String,
    items: Vec<TodoItem>,
    faded: bool,
}

impl NoteTodos {
    /// Read the TODOs of `contents`. `settings` must carry the vault's real
    /// task filter; `scan` is the note's scan under them, when there is one.
    /// A note without the marker word costs one substring check.
    pub(crate) fn read(
        contents: &str,
        scan: Option<&NoteTaskScan>,
        settings: &NoteTaskSettings,
    ) -> Self {
        let mut notes = Self::default();
        if !contents.contains(WORD) {
            return notes;
        }
        let fresh;
        let scan = match scan {
            Some(scan) => scan,
            None => {
                fresh = note_tasks::scan(contents, settings);
                &fresh
            }
        };
        let spans = line_spans(contents);
        for record in note_todos_in(contents, scan, settings) {
            if !record.items.is_empty()
                && let Some(task) = scan.task_at(record.line_index)
            {
                notes.pills.insert(
                    record.line_index,
                    TodoPill {
                        count: record.items.len(),
                        armed: is_armed(spans[record.line_index].text, task),
                    },
                );
            }
            for (items, faded) in [(record.items, false), (record.faded, true)]
            {
                for item in items {
                    let index = item.line_index;
                    notes
                        .lines
                        .entry(index)
                        .or_insert_with(|| LineTodos {
                            raw: spans[index].text.to_owned(),
                            items: Vec::new(),
                            faded,
                        })
                        .items
                        .push(item);
                }
            }
        }
        notes
    }

    /// The pill of the task on `line_index`.
    pub(crate) fn pill(&self, line_index: usize) -> Option<TodoPill> {
        self.pills.get(&line_index).copied()
    }

    /// The marks of `line_index` on `shown`, the text a surface shows for it.
    pub(crate) fn marks(
        &self,
        line_index: usize,
        shown: &str,
    ) -> Vec<TodoMark> {
        let Some(line) = self.lines.get(&line_index) else {
            return Vec::new();
        };
        let marks = if line.raw.ends_with(shown) {
            line.cut(line.raw.len() - shown.len())
        } else {
            line.reread(shown)
        };
        marks.unwrap_or_default()
    }
}

impl LineTodos {
    /// The marks after `lead` bytes were cut off the front of the raw line.
    fn cut(&self, lead: usize) -> Option<Vec<TodoMark>> {
        self.items
            .iter()
            .map(|item| mark(item, lead, self.faded))
            .collect()
    }

    /// The marks of a cleaned text, read again under the same rules. The
    /// headers must be the raw line's, in order. The cleaner already dropped
    /// the block ID.
    fn reread(&self, shown: &str) -> Option<Vec<TodoMark>> {
        let kind = self.items.first()?.kind;
        // A title is never a stub row. A requirement keeps its `[c] ` lead.
        let stub_from = (kind != TodoKind::Title).then(|| {
            shown.len()
                - checkbox_lead(shown).map_or(shown, |(_, text)| text).len()
        });
        let masked = MaskedLine::new(shown, &mut Comment::default(), false);
        let found = line_items(&masked, 0, kind, stub_from);
        let same = found.len() == self.items.len()
            && found
                .iter()
                .zip(&self.items)
                .all(|(found, item)| found.header == item.header);
        same.then(|| {
            found
                .iter()
                .filter_map(|item| mark(item, 0, self.faded))
                .collect()
        })
    }
}

/// `item` with every span moved left by `lead` bytes. `None` when some of it
/// was cut off.
fn mark(item: &TodoItem, lead: usize, faded: bool) -> Option<TodoMark> {
    let moved = |span: &Range<usize>| {
        Some([span.start.checked_sub(lead)?, span.end.checked_sub(lead)?])
    };
    Some(TodoMark {
        header_range: moved(&item.header_span)?,
        body_ranges: item
            .paint_spans
            .iter()
            .map(moved)
            .collect::<Option<_>>()?,
        faded,
    })
}
