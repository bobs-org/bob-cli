//! A change to one note that Obsidian makes itself. The rules are
//! `docs/questions.md` §A change Obsidian makes.

use std::path::Path;

use serde::Serialize;

use crate::native::agents::requests::{slash_path, ResolvedTask};

/// The whole block of one task, before and after the change. A client finds
/// `before` in the note and puts `after` there, or does nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct NoteEdit {
    /// Vault-relative path of the note.
    path: String,
    /// One-based line of the task, which is the first line of both sides.
    line: usize,
    /// Lines without their endings.
    before: Vec<String>,
    after: Vec<String>,
}

impl NoteEdit {
    /// What turns the note of `found` into `after`, or `None` when nothing
    /// does. Every change must be inside the task's block.
    pub(super) fn of(found: &ResolvedTask, after: &str) -> Option<Self> {
        let before = &found.contents;
        if before == after {
            return None;
        }
        let start = found.task.line_index;
        let end = before[..found.task.block_end].lines().count();
        let before: Vec<&str> = before.lines().collect();
        let after: Vec<&str> = after.lines().collect();
        let below = before.len() - end;
        let after_end = after.len() - below;
        debug_assert_eq!(before[..start], after[..start]);
        debug_assert_eq!(before[end..], after[after_end..]);
        let owned = |lines: &[&str]| {
            lines.iter().map(|line| (*line).to_owned()).collect()
        };
        Some(Self {
            path: slash_path(Path::new(&found.relative)),
            line: start + 1,
            before: owned(&before[start..end]),
            after: owned(&after[start..after_end]),
        })
    }

    /// The lines that go (`-`) and come (`+`), without the ones around them
    /// that stay.
    pub(super) fn changed_lines(&self) -> Vec<(char, &str)> {
        let (before, after) = (&self.before, &self.after);
        let same = |pairs: &mut dyn Iterator<Item = (&String, &String)>| {
            pairs.take_while(|(left, right)| left == right).count()
        };
        let top = same(&mut before.iter().zip(after));
        let bottom = same(
            &mut before[top..].iter().rev().zip(after[top..].iter().rev()),
        );
        let gone = &before[top..before.len() - bottom];
        let new = &after[top..after.len() - bottom];
        let marked = |mark| move |line| (mark, String::as_str(line));
        gone.iter()
            .map(marked('-'))
            .chain(new.iter().map(marked('+')))
            .collect()
    }
}
