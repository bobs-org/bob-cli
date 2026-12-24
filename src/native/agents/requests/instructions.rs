//! Standing instructions from the area and project notes above a request.

use std::path::Path;

use serde::Serialize;

use super::{
    parts::{has_link, Part},
    ChainEntry, NoteView, Vault,
};
use crate::native::{
    agent_instructions::{AgentInstructions, Diagnostic, PROPERTY},
    vault_root::is_vault_root_path,
};

/// One note's `agent_instructions`, on its `parent_chain` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ChainInstructions {
    /// `present`, or `invalid` with no items and at least one diagnostic.
    pub(crate) state: &'static str,
    pub(crate) items: Vec<InstructionItem>,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct InstructionItem {
    /// The item as written, on one line.
    pub(crate) text: String,
    parts: Vec<Part>,
}

impl Vault<'_> {
    /// Put each note's instructions on its entry of a request's own chain.
    ///
    /// This runs after the walk, and only for that chain. Resolving a link
    /// walks the chain of the note it names, so two notes whose instructions
    /// link each other would never finish if every walk did this.
    pub(super) fn add_instructions(
        &mut self,
        chain: &mut [ChainEntry],
        residence: &NoteView<'_>,
    ) {
        for (index, entry) in chain.iter_mut().enumerate() {
            if !self.instructions.contains_key(&entry.path) {
                let found = self
                    .chain_note(Path::new(&entry.path))
                    .and_then(|note| note.instructions.clone())
                    .and_then(|found| {
                        let own = (index == 0).then_some(residence);
                        self.note_instructions(entry, found, own)
                    });
                self.instructions.insert(entry.path.clone(), found);
            }
            entry.agent_instructions =
                self.instructions.get(&entry.path).cloned().flatten();
        }
    }

    /// What one note contributes. Only area and project notes do; the key on
    /// any other note is worth a warning.
    fn note_instructions(
        &mut self,
        entry: &ChainEntry,
        found: AgentInstructions,
        own: Option<&NoteView<'_>>,
    ) -> Option<ChainInstructions> {
        if !matches!(entry.kind, "area" | "project")
            || is_vault_root_path(&entry.path)
        {
            let problem = match &found {
                AgentInstructions::Present(_) => String::new(),
                AgentInstructions::Invalid(diagnostics) => diagnostics
                    .first()
                    .map(|found| format!(" ({})", found.message))
                    .unwrap_or_default(),
            };
            self.warnings.push(format!(
                "{}: {PROPERTY} is ignored here{problem}; only area and \
                 project notes give agents instructions",
                entry.path
            ));
            return None;
        }
        let relative = Path::new(&entry.path);
        Some(match found {
            AgentInstructions::Present(items) => ChainInstructions {
                state: "present",
                items: self.instruction_items(relative, items, own),
                diagnostics: Vec::new(),
            },
            AgentInstructions::Invalid(mut diagnostics) => {
                for found in &mut diagnostics {
                    found.line =
                        self.notes.file_line(relative, found.line - 1) + 1;
                }
                ChainInstructions {
                    state: "invalid",
                    items: Vec::new(),
                    diagnostics,
                }
            }
        })
    }

    fn instruction_items(
        &mut self,
        relative: &Path,
        items: Vec<String>,
        own: Option<&NoteView<'_>>,
    ) -> Vec<InstructionItem> {
        // Only a link needs the rest of the note, to resolve `[[#^id]]`.
        let contents = (own.is_none()
            && items.iter().any(|text| has_link(text)))
        .then(|| self.notes.read(relative).unwrap_or_default());
        let read = contents
            .as_deref()
            .map(|contents| NoteView::new(contents, self.settings));
        let note = own.or(read.as_ref());
        items
            .into_iter()
            .map(|text| {
                let parts = match note {
                    Some(note) if has_link(&text) => {
                        self.link_parts(relative, note, &text)
                    }
                    _ => vec![Part::Text { text: text.clone() }],
                };
                InstructionItem { text, parts }
            })
            .collect()
    }
}
