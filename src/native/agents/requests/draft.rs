//! What tagged tasks wait for in notes that are about to be written.
//!
//! `bob capture` and `bob capture-complete` say what a link means while it is
//! still being typed. They ask the same rule as dispatch, over the same
//! notes, with their own unwritten text laid on top.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{
    archived_notes, is_request, live_notes, note_facts, read_facts,
    relative_of, slash_path, Lane, NoteView, Notes,
};
use crate::native::{
    agent_tags,
    agents::{
        links::configured_folder,
        waits::{
            title_of, unfinished, NoteSource, Place, Wait, WaitRule, Waits,
        },
    },
    env as bob_env,
    note_queue::projection::Projection,
    note_tasks::{self, NoteTaskSettings},
    ob,
    task_complete::relation_successors::copy::{
        agent_wait_message, AgentWaitCopy,
    },
    vault_links::{LinkResolution, NoteIndex},
};

/// The vault once a draft's notes are in it.
pub(crate) struct DraftVault<'a> {
    rule: &'a WaitRule,
    root: PathBuf,
    settings: NoteTaskSettings,
    /// By vault-relative path.
    staged: BTreeMap<String, String>,
    /// `None` if nothing can run or the queue is unreadable. The files can, and a
    /// message is not worth failing a capture for.
    queued: Option<Projection>,
}

impl<'a> DraftVault<'a> {
    /// `staged` holds the unwritten notes by vault-relative path.
    pub(crate) fn new(
        root: &Path,
        staged: impl IntoIterator<Item = (PathBuf, String)>,
        rule: &'a WaitRule,
    ) -> Self {
        Self {
            rule,
            root: root.to_path_buf(),
            settings: note_tasks::read_settings(root),
            staged: staged
                .into_iter()
                .map(|(path, text)| (slash_path(&path), text))
                .collect(),
            queued: Projection::for_draft(root, ob::child_env),
        }
    }

    pub(crate) fn waits(&self) -> DraftWaits<'_> {
        let notes = Notes {
            root: &self.root,
            queued: self.queued.as_ref(),
            staged: Some(&self.staged),
        };
        let folder = configured_folder();
        DraftWaits {
            waits: Waits::new(
                self.rule,
                &self.settings,
                folder,
                notes.agent_notes(folder),
            ),
            notes: DraftNotes {
                notes,
                live: None,
                archive: None,
            },
            settings: &self.settings,
        }
    }
}

/// The wait rule at work on a [`DraftVault`].
pub(crate) struct DraftWaits<'a> {
    waits: Waits<'a>,
    notes: DraftNotes<'a>,
    settings: &'a NoteTaskSettings,
}

/// One end of a link.
#[derive(Debug, Clone, Copy)]
pub(crate) enum End<'a> {
    Task {
        path: &'a Path,
        block_id: &'a str,
    },
    /// The text of a task that no note has yet.
    New(&'a str),
}

/// How to find one task in its note.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TaskAt<'a> {
    BlockId(&'a str),
    /// Zero-based.
    Line(usize),
}

/// What one link means for its source's agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkWait {
    pub(crate) wait: Wait,
    /// The source asks for an agent. Without that nothing is held yet.
    pub(crate) is_tagged: bool,
    pub(crate) is_blocked: bool,
    /// The titles of the other unfinished tasks that hold the source.
    pub(crate) others: Vec<String>,
}

impl LinkWait {
    /// The sentence about it. `offers` says whether the label is a successor
    /// label too.
    pub(crate) fn message(&self, source: &str, offers: bool) -> String {
        let now = bob_env::local_datetime_to_utc(bob_env::current_datetime());
        let working = self
            .wait
            .run
            .as_ref()
            .zip(now)
            .map(|(run, now)| run.words(now));
        agent_wait_message(AgentWaitCopy {
            source: &title_of(source, configured_folder()),
            target: &self.wait.title,
            reason: self.wait.reason,
            working: working.as_deref(),
            is_tagged: self.is_tagged,
            is_blocked: self.is_blocked,
            offers,
            others: &self.others,
        })
    }
}

/// `agent_wait` in the JSON of a link that is being written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AgentWaitJson {
    pub(crate) tagged: bool,
    #[serde(flatten)]
    pub(crate) wait: Wait,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) message: Option<String>,
}

/// A live task that asks for an agent.
#[derive(Debug)]
pub(crate) struct Tagged {
    pub(crate) path: PathBuf,
    /// Zero-based.
    pub(crate) line: usize,
    pub(crate) block_id: Option<String>,
    pub(crate) description: String,
}

impl DraftWaits<'_> {
    /// Everything the task on the zero-based `line` waits for.
    pub(crate) fn waits_for(&mut self, path: &Path, line: usize) -> Vec<Wait> {
        let Some(contents) = self.notes.read(path) else {
            return Vec::new();
        };
        self.waits.waits_for(&mut self.notes, path, &contents, line)
    }

    /// Whether a task asks for an agent that cannot start yet: the task is
    /// Blocked, or something it waits for is unfinished.
    pub(crate) fn is_held(&mut self, path: &Path, task: TaskAt<'_>) -> bool {
        let found = match task {
            TaskAt::BlockId(id) => {
                self.waits.task_with_id(&mut self.notes, path, id)
            }
            TaskAt::Line(line) => {
                let place = Place::new(path, line);
                self.waits
                    .task_at(&mut self.notes, &place)
                    .map(|(lane, text)| (place, lane, text))
            }
        };
        let Some((place, lane, text)) = found else {
            return false;
        };
        !agent_tags::line_tags(&text).is_empty()
            && (lane == Lane::Blocked
                || !unfinished(&self.waits_for(path, place.line)).is_empty())
    }

    /// What a link from `source` to `target` means under a label that holds
    /// agents, whether or not it is written yet. `label` is the configured
    /// spelling. `None` when one end is not a task.
    pub(crate) fn link(
        &mut self,
        label: &str,
        source: End<'_>,
        target: End<'_>,
    ) -> Option<LinkWait> {
        let folder = configured_folder();
        let (place, is_blocked, line) = match source {
            End::New(text) => (Place::unwritten(), false, text.to_owned()),
            End::Task { path, block_id } => {
                let (place, lane, line) =
                    self.waits.task_with_id(&mut self.notes, path, block_id)?;
                (place, lane == Lane::Blocked, line)
            }
        };
        let wait = match target {
            End::New(text) => Wait::on_new_task(label, text, folder),
            End::Task { path, block_id } => {
                let (target, ..) =
                    self.waits.task_with_id(&mut self.notes, path, block_id)?;
                self.waits
                    .would_wait(&mut self.notes, label, &place, target)?
            }
        };
        let is_tagged = !agent_tags::line_tags(&line).is_empty();
        // Only a tagged source starts, so only then do its other links count.
        let others = if is_tagged && place != Place::unwritten() {
            self.waits_for(&place.path, place.line)
        } else {
            Vec::new()
        };
        Some(LinkWait {
            is_tagged,
            is_blocked,
            others: unfinished(&others)
                .into_iter()
                .filter(|other| other.locator != wait.locator)
                .map(|other| other.title.clone())
                .collect(),
            wait,
        })
    }

    /// Every task that dispatch would start at once if nothing held it.
    pub(crate) fn startable(&self) -> Vec<Tagged> {
        let notes = self.notes.notes;
        let paths = live_notes(notes.root()).unwrap_or_default();
        let (mut facts, _) = read_facts(notes, self.settings, &paths);
        for (path, text) in notes.staged.into_iter().flatten() {
            facts
                .entry(path.clone())
                .or_insert_with(|| note_facts(text, self.settings));
        }
        let mut found = Vec::new();
        for path in facts
            .iter()
            .filter(|(_, fact)| fact.tagged)
            .map(|(path, _)| PathBuf::from(path))
        {
            let Ok(contents) = notes.read(&path) else {
                continue;
            };
            let note = NoteView::new(&contents, self.settings);
            found.extend(
                note.scan
                    .tasks()
                    .iter()
                    .filter(|task| {
                        is_request(&note.lines, task) && note.can_start(task)
                    })
                    .map(|task| Tagged {
                        path: path.clone(),
                        line: task.line_index,
                        block_id: task.block_id.clone(),
                        description: task.description.clone(),
                    }),
            );
        }
        found
    }
}

/// Finds and reads notes as the draft leaves them. Only a link that has to
/// be followed by name lists the vault.
struct DraftNotes<'a> {
    notes: Notes<'a>,
    live: Option<NoteIndex>,
    archive: Option<NoteIndex>,
}

impl NoteSource for DraftNotes<'_> {
    fn resolve(&mut self, from: &Path, name: &str) -> LinkResolution {
        let notes = self.notes;
        let live = self.live.get_or_insert_with(|| {
            let files = live_notes(notes.root()).unwrap_or_default();
            NoteIndex::from_paths(
                files
                    .iter()
                    .map(|file| relative_of(notes.root(), file))
                    .chain(
                        notes
                            .staged
                            .into_iter()
                            .flat_map(BTreeMap::keys)
                            .map(PathBuf::from)
                            .filter(|path| !notes.root().join(path).exists()),
                    ),
            )
        });
        let found = live.resolve_detailed(Some(from), name);
        if found != LinkResolution::Missing {
            return found;
        }
        self.archive
            .get_or_insert_with(|| {
                archived_notes(notes.root())
                    .unwrap_or_else(|_| NoteIndex::from_paths([]))
            })
            .resolve_detailed(Some(from), name)
    }

    fn read(&mut self, note: &Path) -> Option<String> {
        self.notes.read(note).ok()
    }
}
