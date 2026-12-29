//! What a request waits for, read from the same notes as its record.

use std::{fs, path::Path};

use super::{
    slash_path, task_lane, AnatomyRole, NoteTask, NoteView, Notes, Vault,
};
use crate::native::{
    agents::waits::{NoteSource, Wait, WaitRule, Waits},
    task_relations::{parse::parse_links_line, LinksLine},
    vault_links::LinkResolution,
    walks::agents::{exact_file, AgentNotes},
};

impl<'a> Notes<'a> {
    /// Agent notes as [`Notes::read`] has them.
    pub(super) fn agent_notes(self, folder: &str) -> AgentNotes<'a> {
        let root = fs::canonicalize(self.root()).ok();
        AgentNotes::reading_with(folder, move |note| {
            self.read_at(note, &exact_file(root.as_ref()?, note)?).ok()
        })
    }
}

impl NoteSource for Vault<'_> {
    fn resolve(&mut self, from: &Path, name: &str) -> LinkResolution {
        self.resolve_note(Some(from), name).unwrap_or_else(|error| {
            self.warn_once(error.message);
            LinkResolution::Missing
        })
    }

    fn read(&mut self, note: &Path) -> Option<String> {
        self.note_text(note)
            .map(|text| text.to_string())
            .map_err(|error| {
                self.warn_once(format!("{}: {error}", slash_path(note)));
            })
            .ok()
    }
}

impl<'a> Vault<'a> {
    /// Judge what every record waits for. An empty rule holds nothing, and
    /// then no other note is read for it.
    pub(super) fn holding(mut self, rule: &'a WaitRule) -> Self {
        self.waits = (!rule.is_empty()).then(|| {
            Waits::new(
                rule,
                self.settings,
                self.agents_folder,
                self.notes.agent_notes(self.agents_folder),
            )
        });
        self
    }

    /// `None` when no label holds an agent.
    pub(super) fn waits_for(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        task: &NoteTask,
    ) -> Option<Vec<Wait>> {
        let mut waits = self.waits.take()?;
        let found =
            waits.waits_for(self, relative, note.contents, task.line_index);
        self.waits = Some(waits);
        if !task_lane(task).is_closed() {
            self.warn_of_unread_links(relative, note, task);
        }
        Some(found)
    }

    /// A LINKS line that nobody can read holds nothing. Say so, because its
    /// agent then starts at once.
    fn warn_of_unread_links(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        task: &NoteTask,
    ) {
        for row in note.request_rows(task.line_index) {
            let at = row.line_index;
            if row.role == AnatomyRole::Link
                && parse_links_line(note.line(at)) == LinksLine::Malformed
            {
                let line = self.notes.file_line(relative, at) + 1;
                self.warn_once(format!(
                    "{}: line {line}: this LINKS line is malformed, so \
                     nothing on it holds the task's agent",
                    slash_path(relative)
                ));
            }
        }
    }

    pub(super) fn warn_once(&mut self, warning: String) {
        if !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
    }
}
