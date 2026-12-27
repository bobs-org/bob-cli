//! The task being demoted, and what a link names.

use std::{ops::RangeInclusive, path::Path};

use super::types::{note_contents, DemoteContext, DemoteError};
use crate::native::{
    capture::{line_spans, LineSpan},
    note_tasks::{self, NoteTaskScan},
    task_block_layout::TaskBlock,
    task_dependencies::{opened_wikilink_spans, parse_block_link_inside},
    task_locator::{resolve_task, LocatedTask},
    task_move::VaultSnapshot,
    vault_links::LinkResolution,
};

pub(super) struct Source<'a> {
    pub(super) located: LocatedTask,
    pub(super) id: String,
    pub(super) contents: &'a str,
    pub(super) lines: Vec<LineSpan<'a>>,
    pub(super) scan: NoteTaskScan,
    pub(super) block: TaskBlock,
}

impl<'a> Source<'a> {
    pub(super) fn find(
        snapshot: &'a VaultSnapshot,
        locator: &str,
        context: &DemoteContext<'_>,
    ) -> Result<Self, DemoteError> {
        let settings = context.settings;
        let located = resolve_task(&snapshot.notes, locator, settings)
            .map_err(|error| DemoteError::new(error.code, error.message))?;
        let contents = note_contents(snapshot, &located.path)?;
        let block = TaskBlock::read(
            contents,
            &located.task,
            &settings.global_filter,
            &settings.gmail_folder,
        );
        Ok(Self {
            id: located.task.block_id.clone().unwrap_or_default(),
            contents,
            lines: line_spans(contents),
            scan: note_tasks::scan(contents, settings),
            block,
            located,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.located.path
    }

    pub(super) fn line(&self) -> &'a str {
        self.lines[self.block.task_line].text
    }

    /// The task and everything under it, zero-based.
    pub(super) fn range(&self) -> RangeInclusive<usize> {
        self.block.task_line..=self.block.last_line
    }

    pub(super) fn holds(&self, path: &Path, line: usize) -> bool {
        path == self.path() && self.range().contains(&line)
    }

    /// Every note that spells the task's ID, so that no scan has to parse
    /// the notes that cannot link to it.
    pub(super) fn notes_naming_it<'s>(
        &'s self,
        snapshot: &'s VaultSnapshot,
    ) -> impl Iterator<Item = (&'s Path, &'s str)> {
        snapshot
            .notes
            .iter()
            .filter(|(_, contents)| spells_id(contents, &self.id))
            .map(|(path, contents)| (path.as_path(), contents.as_str()))
    }

    /// Whether `[[target#^block_id]]` in the note at `from` opens the task.
    /// Case does not matter, as in Obsidian.
    pub(super) fn is_named_by(
        &self,
        from: &Path,
        target: &str,
        block_id: &str,
        context: &DemoteContext<'_>,
    ) -> bool {
        self.may_be_named_by(from, target, block_id, context) == Some(true)
    }

    /// [`Self::is_named_by`], or `None` when several notes share the name the
    /// link uses and this is one of them.
    fn may_be_named_by(
        &self,
        from: &Path,
        target: &str,
        block_id: &str,
        context: &DemoteContext<'_>,
    ) -> Option<bool> {
        if !block_id.eq_ignore_ascii_case(&self.id) {
            return Some(false);
        }
        match context.note_index.resolve_detailed(Some(from), target) {
            LinkResolution::Found(path) => Some(path == self.path()),
            LinkResolution::Missing => Some(false),
            LinkResolution::Ambiguous => {
                let name = target.rsplit('/').next().unwrap_or(target);
                let name = name.strip_suffix(".md").unwrap_or(name);
                self.path()
                    .file_stem()
                    .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
                    .then_some(())
                    .map_or(Some(false), |()| None)
            }
        }
    }

    /// Whether `line` in the note at `from` holds a block link that opens the
    /// task, or could. Guards ask this, so struck links, embeds, and links
    /// whose note name is ambiguous all count.
    pub(super) fn may_be_linked_on(
        &self,
        from: &Path,
        line: &str,
        context: &DemoteContext<'_>,
    ) -> bool {
        opened_wikilink_spans(line).iter().any(|span| {
            parse_block_link_inside(&line[span.open + 2..span.end - 2])
                .is_some_and(|(target, block_id)| {
                    self.may_be_named_by(from, &target, &block_id, context)
                        != Some(false)
                })
        })
    }
}

/// Whether `contents` spells `^id` anywhere, ignoring case.
pub(super) fn spells_id(contents: &str, id: &str) -> bool {
    let bytes = contents.as_bytes();
    contents.match_indices('^').any(|(at, _)| {
        bytes
            .get(at + 1..at + 1 + id.len())
            .is_some_and(|found| found.eq_ignore_ascii_case(id.as_bytes()))
    })
}
