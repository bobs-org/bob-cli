//! Project one task into capture syntax, then check what it would do.
//!
//! The note comes from an editor buffer or from the vault. The copy can also
//! be placed in a draft that someone is typing, if nothing else changes.
mod cli;
mod place;
mod proof;
mod saved;
mod source;
#[cfg(test)]
mod tests;
mod unchanged;

use std::path::Path;

use crate::native::note_tasks::{
    self, NoteTaskScan, NoteTaskSettings, RefLookup, TaskRef,
};
pub(crate) use cli::{build_cli, run};

#[derive(Debug)]
struct Refusal {
    code: &'static str,
    message: String,
}

impl Refusal {
    fn unsafe_row(line: usize, reason: impl std::fmt::Display) -> Self {
        Self {
            code: "draft_not_exact",
            message: format!("Line {line} · {reason}"),
        }
    }

    /// The picker's row no longer names one task.
    fn task_changed() -> Self {
        Self {
            code: "task_changed",
            message: "That task changed. Pick it again.".into(),
        }
    }
}

#[derive(Debug)]
struct Draft {
    text: String,
    left_out: Vec<source::Omission>,
    raised: usize,
}

impl Draft {
    /// What the copy lacks or moved, one short line each.
    fn notices(&self) -> Vec<String> {
        let mut notices = self
            .left_out
            .iter()
            .map(|omission| format!("Left out {omission}"))
            .collect::<Vec<_>>();
        if self.raised > 0 {
            let plural = if self.raised == 1 { "" } else { "s" };
            notices.push(format!("{} bullet{plural} moved up", self.raised));
        }
        notices
    }
}

/// One reading of a note. A ref resolves against the bytes that are copied.
struct Note<'a> {
    contents: &'a str,
    vault: &'a Path,
    settings: NoteTaskSettings,
    scan: NoteTaskScan,
}

impl<'a> Note<'a> {
    fn new(contents: &'a str, vault: &'a Path) -> Self {
        let settings = note_tasks::read_settings(vault);
        Self {
            contents,
            vault,
            scan: note_tasks::scan(contents, &settings),
            settings,
        }
    }

    /// The one-based line that `wanted` names now.
    fn line_of(&self, wanted: &TaskRef) -> Result<usize, Refusal> {
        match self.scan.by_ref(wanted.line, &wanted.digest) {
            RefLookup::Found(task) => Ok(task.line_index + 1),
            RefLookup::Stale | RefLookup::Ambiguous => {
                Err(Refusal::task_changed())
            }
        }
    }

    /// Copy the task on a one-based line. `path` qualifies same-note links.
    fn draft(
        &self,
        line: usize,
        path: Option<&Path>,
    ) -> Result<Draft, Refusal> {
        let source = source::read(
            self.contents,
            &self.scan,
            line,
            path,
            &self.settings,
        )?;
        let text = proof::verify(&source.rows, self.vault, &self.settings)?;
        Ok(Draft {
            text,
            left_out: source.left_out,
            raised: source.raised,
        })
    }
}
