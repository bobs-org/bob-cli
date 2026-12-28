//! Which tasks of a template the vault has already.
//!
//! A task with an ID may be in its note or in the archive that the note's
//! `done_tasks` property names. IDs compare without case, as Obsidian
//! compares them. Each file is read once however many templates ask.

use std::{
    cell::OnceCell,
    collections::{hash_map::Entry, BTreeMap, HashMap},
    io::ErrorKind,
    path::{Path, PathBuf},
    rc::Rc,
};

use super::Problem;
use crate::native::{
    block_ids_in_use::BlockIdsInUse,
    capture::INBOX_FILE,
    collect_done::done_tasks_archive_path,
    note_tasks::{self, NoteTaskSettings},
    task_complete::{is_inbox_note, successors::inbox_note_index_free_result},
    vault_links::VaultLinkResolver,
};

/// What a note or an archive has under one ID.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Holder {
    Task {
        block_id: String,
        is_open: bool,
    },
    /// Something else. The line is one-based.
    Other {
        line: usize,
        excerpt: String,
    },
}

/// Where the vault has a task with the wanted ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    Open,
    Closed,
    Archived,
}

/// A task that exists, spelled as its note spells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Existing {
    pub(super) standing: Standing,
    pub(super) path: PathBuf,
    pub(super) block_id: String,
}

/// One read note.
#[derive(Debug, Clone, Default)]
struct Note {
    text: String,
    /// By lowercase ID.
    holders: HashMap<String, Holder>,
    /// Every row that ends in an ID, as capture checks them. Found when a
    /// template names a row.
    ids_in_use: OnceCell<BlockIdsInUse>,
    /// Why the note could not be read. A missing note is just empty.
    error: Option<String>,
}

pub(crate) struct Notes<'a> {
    bob_dir: &'a Path,
    settings: NoteTaskSettings,
    /// Lists the vault only if an inbox's `parent` has to be resolved.
    links: VaultLinkResolver,
    notes: BTreeMap<PathBuf, Rc<Note>>,
    #[cfg(test)]
    pub(super) reads: Vec<PathBuf>,
}

impl<'a> Notes<'a> {
    pub(crate) fn new(bob_dir: &'a Path) -> Self {
        Self {
            bob_dir,
            settings: note_tasks::read_settings(bob_dir),
            links: VaultLinkResolver::new(bob_dir),
            notes: BTreeMap::new(),
            #[cfg(test)]
            reads: Vec::new(),
        }
    }

    fn note(&mut self, path: &Path) -> Rc<Note> {
        if let Some(note) = self.notes.get(path) {
            return Rc::clone(note);
        }
        #[cfg(test)]
        self.reads.push(path.to_path_buf());
        let note = match std::fs::read_to_string(self.bob_dir.join(path)) {
            Ok(text) => Note {
                holders: find_holders(&text, &self.settings),
                text,
                ..Note::default()
            },
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Note::default()
            }
            Err(error) => Note {
                error: Some(error.to_string()),
                ..Note::default()
            },
        };
        let note = Rc::new(note);
        self.notes.insert(path.to_path_buf(), Rc::clone(&note));
        note
    }

    /// The archive that the note at `path` names in `done_tasks`.
    pub(super) fn archive_of(&mut self, path: &Path) -> Option<PathBuf> {
        done_tasks_archive_path(&self.note(path).text)
    }

    /// The task `^block_id` of the note at `path`, there or in its archive.
    pub(super) fn find(
        &mut self,
        path: &Path,
        block_id: &str,
    ) -> Result<Option<Existing>, Problem> {
        if let Some(found) = self.find_in(path, block_id)? {
            return Ok(Some(found));
        }
        let Some(archive) = self.archive_of(path) else {
            return Ok(None);
        };
        let found = self.find_in(&archive, block_id)?;
        Ok(found.map(|task| Existing {
            standing: Standing::Archived,
            ..task
        }))
    }

    fn find_in(
        &mut self,
        path: &Path,
        block_id: &str,
    ) -> Result<Option<Existing>, Problem> {
        let note = self.note(path);
        if let Some(error) = &note.error {
            return Err(Problem::new(
                "note_unreadable",
                None,
                format!("{} can't be read: {error}", path.display()),
            ));
        }
        match note.holders.get(&block_id.to_ascii_lowercase()) {
            None => Ok(None),
            Some(Holder::Task { block_id, is_open }) => Ok(Some(Existing {
                standing: if *is_open {
                    Standing::Open
                } else {
                    Standing::Closed
                },
                path: path.to_path_buf(),
                block_id: block_id.clone(),
            })),
            Some(Holder::Other { line, excerpt }) => Err(Problem::new(
                "id_not_a_task",
                None,
                format!(
                    "`^{block_id}` is on line {line} of {}, which is not a \
                     task: {excerpt}",
                    path.display()
                ),
            )),
        }
    }

    /// The one-based line of the note at `path` that ends in `^block_id`.
    pub(super) fn line_with(
        &mut self,
        path: &Path,
        block_id: &str,
    ) -> Option<usize> {
        let note = self.note(path);
        let in_use = note
            .ids_in_use
            .get_or_init(|| BlockIdsInUse::in_note(&note.text));
        in_use.first_row(block_id).map(|row| row.line + 1)
    }

    /// Whether the note at `path` is an inbox, where no agent takes a task.
    pub(super) fn is_inbox(&mut self, path: &Path) -> bool {
        if path == Path::new(INBOX_FILE) {
            return true;
        }
        let note = self.note(path);
        inbox_note_index_free_result(path, &note.text).unwrap_or_else(|| {
            is_inbox_note(path, &note.text, self.links.note_index())
        })
    }
}

/// Everything in `text` that has an ID. When several lines share one, a task
/// speaks for it, and an open task before a closed one.
fn find_holders(
    text: &str,
    settings: &NoteTaskSettings,
) -> HashMap<String, Holder> {
    let scan = note_tasks::scan(text, settings);
    let mut holders = HashMap::new();
    for id in scan.all_block_ids() {
        for hit in scan.hits_for(id) {
            let holder = match scan.task_at(hit.line_index) {
                Some(task) => Holder::Task {
                    block_id: id.to_owned(),
                    is_open: task.status_type.is_open(),
                },
                None => Holder::Other {
                    line: hit.line_index + 1,
                    excerpt: hit.excerpt.clone(),
                },
            };
            match holders.entry(id.to_ascii_lowercase()) {
                Entry::Vacant(entry) => {
                    entry.insert(holder);
                }
                Entry::Occupied(mut entry) => {
                    if holder.rank() < entry.get().rank() {
                        entry.insert(holder);
                    }
                }
            }
        }
    }
    holders
}

impl Holder {
    fn rank(&self) -> u8 {
        match self {
            Self::Task { is_open: true, .. } => 0,
            Self::Task { is_open: false, .. } => 1,
            Self::Other { .. } => 2,
        }
    }
}
