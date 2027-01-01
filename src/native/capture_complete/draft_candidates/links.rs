//! Where a `((` pick of a draft task points once the draft is captured.
//!
//! The pick is a plain `[[note#^id]]`, so it holds only if that address ends
//! up on that one task: the note is spelled for the notes this capture
//! creates, nothing else in the vault or the draft claims the ID, and a later
//! move in the draft is followed to where it leaves the task.
//!
//! Capture selects the task to move by its exact ID. A link ignores case, so
//! only address checks use [`same_block_id`].

use std::{
    cell::OnceCell,
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use super::{super::relationship_owner::PickerDraft, DraftTask, Reach};
use crate::native::{
    block_links::{same_block_id, NoteBlocks},
    capture,
    capture_dependency_tasks::DependencyTaskResult,
    capture_language::{
        draft_refs::DraftItemTarget, record::RecordAction, EditorItemParse,
        EditorMode, EditorParse, EditorTransferDestinationKind,
    },
    capture_project_note::project_note_basename,
    capture_task_wikilinks::LinkNotes,
    collect_done::{
        leading_indent_len, task_block_end, trailing_block_id_in_line,
    },
    records::stem::record_stem,
    task_dependencies::block_link_spans,
};

/// One task the draft moves to another note. Merges leave their source where
/// it is, so they are not moves.
struct KnownMove {
    item: usize,
    id: String,
    from: String,
    to: String,
    /// The IDs in the block of a vault task it takes along, once asked for.
    carried: OnceCell<NoteBlocks>,
}

/// Where a link to a draft task points.
pub(super) struct Address {
    /// Vault-relative note, with `.md`.
    note: String,
    pub(super) id: String,
    /// How the link spells `note`.
    pub(super) target: String,
    /// The moves that carry the task there, as indexes into the scope's.
    through: Vec<usize>,
}

impl Address {
    pub(super) fn link(&self) -> String {
        format!("[[{}#^{}]]", self.target, self.id)
    }
}

/// What every link pick of one request reads.
pub(in super::super) struct LinkScope<'a> {
    bob_dir: &'a Path,
    discovered: &'a DependencyTaskResult,
    notes: LinkNotes<'a>,
    moves: Vec<KnownMove>,
    /// IDs the draft names without creating them. A suggestion must not
    /// become what a dangling reference means.
    named: HashSet<String>,
}

impl<'a> LinkScope<'a> {
    pub(in super::super) fn new(
        bob_dir: &'a Path,
        raw_text: &str,
        discovered: &'a DependencyTaskResult,
        draft: Option<&PickerDraft>,
    ) -> Self {
        let moves = draft.map_or_else(Vec::new, known_moves);
        let created = draft.map_or_else(Vec::new, |draft| {
            let mut created = created_notes(draft);
            created.extend(moves.iter().map(|step| PathBuf::from(&step.to)));
            created
        });
        Self {
            bob_dir,
            discovered,
            notes: LinkNotes::with_created(&discovered.index, created),
            moves,
            named: draft.map_or_else(HashSet::new, |draft| {
                named_ids(raw_text, &draft.parsed)
            }),
        }
    }

    pub(in super::super) fn notes(&self) -> &LinkNotes<'a> {
        &self.notes
    }

    /// Whether `task` is one the Open scope lists. Only a project's bullet
    /// can be typed as finished.
    pub(super) fn is_open(
        &self,
        task: &DraftTask<'_>,
        parsed: &EditorParse,
    ) -> bool {
        task.at.sub_bullet.is_none_or(|row| {
            capture::row_born_open(
                &parsed.items[task.at.item].sub_bullets[row],
                &self.discovered.settings,
            )
        })
    }

    /// The address `task` settles at when it is created as `^id`, or why the
    /// vault alone already rules that out.
    pub(super) fn address(
        &self,
        task: &DraftTask<'_>,
        id: &str,
    ) -> Result<Address, String> {
        let home = task.note();
        self.free_in_vault(&home, id)?;
        let (note, through) = self.settle(task.at.item, home, id);
        if !through.is_empty() {
            self.free_in_vault(&note, id)?;
        }
        let target =
            self.notes.link_target(Path::new(&note)).ok_or_else(|| {
                format!("a link to {} would open another note", stem(&note))
            })?;
        Ok(Address {
            note,
            id: id.to_string(),
            target,
            through,
        })
    }

    /// The spelling a row shows for its note, even when it is disabled.
    pub(super) fn shown_target(&self, task: &DraftTask<'_>) -> Option<String> {
        let home = task.note();
        let (note, _) = match task.id {
            Some(id) => self.settle(task.at.item, home, id),
            None => (home, Vec::new()),
        };
        self.notes.link_target(Path::new(&note))
    }

    /// Follow the moves later items make of the task `item` creates.
    fn settle(
        &self,
        item: usize,
        mut note: String,
        id: &str,
    ) -> (String, Vec<usize>) {
        let mut through = Vec::new();
        for (index, step) in self.moves.iter().enumerate() {
            if step.item > item && step.id == id && step.from == note {
                note.clone_from(&step.to);
                through.push(index);
            }
        }
        (note, through)
    }

    fn free_in_vault(&self, note: &str, id: &str) -> Result<(), String> {
        if self.vault_ids(note).any(|used| same_block_id(used, id)) {
            return Err(already_used(id, note));
        }
        if let Some(partner) = self.discovered.partners.get(note)
            && self.vault_ids(partner).any(|used| same_block_id(used, id))
        {
            return Err(already_used(id, partner));
        }
        if self.discovered.used_block_ids.contains_key(note) {
            return match self.discovered.quoted_block_ids.get(note) {
                Some(None) => Err(format!(
                    "an unclosed code block in {} may hide another ^{id}",
                    stem(note)
                )),
                _ => Ok(()),
            };
        }
        // No inventory: either the note is new, or it could not be read and
        // nothing can be said about its IDs.
        let new = !self.discovered.index.contains(Path::new(note))
            && self.bob_dir.join(note).symlink_metadata().is_err();
        new.then_some(()).ok_or_else(|| unread(id, note))
    }

    /// Every ID the vault scan found in `note` that a link opens.
    fn vault_ids(&self, note: &str) -> impl Iterator<Item = &String> {
        let quoted = self.discovered.quoted_block_ids.get(note);
        self.discovered
            .used_block_ids
            .get(note)
            .into_iter()
            .chain(quoted.and_then(Option::as_ref))
            .flatten()
    }

    /// Check that no other block of the edited draft, and none it moves in,
    /// lands on `address` as well.
    pub(super) fn unclaimed(
        &self,
        target: &DraftTask<'_>,
        address: &Address,
        parsed: &EditorParse,
        targets: &[DraftItemTarget],
        tasks: &[DraftTask<'_>],
    ) -> Result<(), String> {
        let here = |item: usize, home: String, id: &str| {
            same_block_id(id, &address.id)
                && self.settle(item, home, id).0 == address.note
        };
        let another_task = tasks.iter().any(|task| {
            task.at != target.at
                && task
                    .id
                    .is_some_and(|id| here(task.at.item, task.note(), id))
        });
        let another_block =
            parsed.items.iter().zip(targets).any(|(item, target)| {
                let Some(home) = block_home(item, target) else {
                    return false;
                };
                // Blocks below a task go wherever the task goes.
                let home = match target.explicit_id.as_deref() {
                    Some(id) => self.settle(item.index, home, id).0,
                    None => home,
                };
                home == address.note
                    && authored_anchors(item)
                        .any(|id| same_block_id(&id, &address.id))
            });
        let mut taken = another_task || another_block;
        for (index, step) in self.moves.iter().enumerate() {
            if step.to == address.note && !address.through.contains(&index) {
                taken = taken
                    || same_block_id(&step.id, &address.id)
                    || self.carries(index, &address.id)?;
            }
        }
        if taken {
            return Err(already_used(&address.id, &address.note));
        }
        Ok(())
    }

    /// Whether the vault task a move takes along has `^id` in its block, or
    /// why Bob cannot tell.
    fn carries(&self, index: usize, id: &str) -> Result<bool, String> {
        let mut origin = &self.moves[index];
        for earlier in self.moves[..index].iter().rev() {
            if earlier.to == origin.from && earlier.id == origin.id {
                origin = earlier;
            }
        }
        // Most notes do not hold the ID at all, so few are read again.
        let hidden = matches!(
            self.discovered.quoted_block_ids.get(&origin.from),
            Some(None)
        );
        if !hidden
            && !self
                .vault_ids(&origin.from)
                .any(|used| same_block_id(used, id))
        {
            return Ok(false);
        }
        let task = self.discovered.tasks.iter().find(|task| {
            task.note_path == origin.from
                && task.block_id.as_deref() == Some(&origin.id)
        });
        let Some(task) = task else {
            return Ok(false);
        };
        origin
            .carried
            .get_or_init(|| self.block_of(&task.note_path, task.line))
            .count(id)
            .map(|count| count > 0)
            .ok_or_else(|| unread(id, &origin.from))
    }

    /// The IDs in the block that starts at the one-based `line`. The
    /// inventory is per note, so only the note says what is nested.
    fn block_of(&self, note: &str, line: usize) -> NoteBlocks {
        let Ok(contents) = fs::read_to_string(self.bob_dir.join(note)) else {
            return NoteBlocks::Unknown;
        };
        let lines: Vec<&str> = contents.split_inclusive('\n').collect();
        let start = line - 1;
        let Some(first) = lines.get(start) else {
            return NoteBlocks::Unknown;
        };
        let end = task_block_end(&lines, start, leading_indent_len(first));
        NoteBlocks::read(&lines[start..end].concat())
    }

    /// IDs a suggestion for a task in `note` must keep clear of, beyond the
    /// ones every picker avoids. A link to any of them ignores case.
    pub(super) fn avoided(
        &self,
        note: &str,
        parsed: &EditorParse,
    ) -> HashSet<String> {
        let mut avoided = self.named.clone();
        avoided.extend(parsed.items.iter().flat_map(authored_anchors));
        avoided.extend(self.vault_ids(note).cloned());
        if let Some(partner) = self.discovered.partners.get(note) {
            avoided.extend(self.vault_ids(partner).cloned());
        }
        for step in self.moves.iter().filter(|step| step.to == note) {
            avoided.extend(self.vault_ids(&step.from).cloned());
        }
        avoided
    }
}

fn stem(note: &str) -> &str {
    note.strip_suffix(".md").unwrap_or(note)
}

fn already_used(id: &str, note: &str) -> String {
    format!("^{id} is already used in {}", stem(note))
}

fn unread(id: &str, note: &str) -> String {
    format!("Bob could not read {note} to check ^{id} there")
}

/// Moves whose source and destination the draft spells out, in the order
/// capture makes them.
fn known_moves(draft: &PickerDraft) -> Vec<KnownMove> {
    let mut moves: Vec<KnownMove> = draft
        .parsed
        .transfers
        .iter()
        .filter(|found| {
            found.transfer.destination.kind
                == EditorTransferDestinationKind::Note
        })
        .flat_map(|found| {
            let to = capture::route_label(&found.transfer.destination.route);
            found.transfer.sources.iter().map(move |source| KnownMove {
                item: found.index,
                id: source.block_id.clone(),
                from: capture::route_label(&source.route),
                to: to.clone(),
                carried: OnceCell::new(),
            })
        })
        .collect();
    for (item, target) in draft.parsed.items.iter().zip(&draft.targets) {
        let project = target.project.as_ref();
        let (Some(from), Some(to)) = (
            target.route.as_deref(),
            project.and_then(|project| project.note.as_deref()),
        ) else {
            continue;
        };
        let picked = item
            .sub_bullets
            .iter()
            .filter_map(|row| row.move_task.as_ref()?.block_id.clone());
        moves.extend(picked.map(|id| KnownMove {
            item: item.index,
            id,
            from: capture::route_label(from),
            to: capture::route_label(to),
            carried: OnceCell::new(),
        }));
    }
    moves.sort_by_key(|step| step.item);
    moves
}

/// Every note this capture writes that may not exist yet.
fn created_notes(draft: &PickerDraft) -> Vec<PathBuf> {
    let tasks = super::draft_tasks(&draft.parsed, &draft.targets, Reach::Links);
    let mut created: Vec<PathBuf> =
        tasks.iter().map(|task| task.note().into()).collect();
    created.extend(draft.targets.iter().filter_map(|target| {
        let note = target.project.as_ref()?.note.as_deref()?;
        Some(capture::route_label(note).into())
    }));
    created.extend(draft.parsed.items.iter().filter_map(|item| {
        (item.mode == EditorMode::NotebookCreate).then_some(())?;
        let route = item.route.as_deref()?;
        Some(project_note_basename(route, item.block_id.as_deref()?).into())
    }));
    created.extend(draft.parsed.record_intents.iter().filter_map(
        |(_, intent)| {
            (intent.action == RecordAction::Create).then_some(())?;
            let stem = match &intent.explicit_stem {
                Some(stem) => stem.clone(),
                None => record_stem(&intent.title)?,
            };
            Some(Path::new(&intent.dir).join(format!("{stem}.md")))
        },
    ));
    created
}

/// IDs the draft names in links, moves, and merges.
fn named_ids(raw_text: &str, parsed: &EditorParse) -> HashSet<String> {
    let mut named: HashSet<String> = raw_text
        .lines()
        .flat_map(block_link_spans)
        .map(|link| link.block_id)
        .collect();
    named.extend(
        parsed
            .transfers
            .iter()
            .flat_map(|found| &found.transfer.sources)
            .map(|source| source.block_id.clone()),
    );
    named.extend(
        parsed
            .merge_ins
            .iter()
            .flat_map(|found| &found.merge_in.sources)
            .map(|source| source.block_id.clone()),
    );
    named
}

/// The note an item's own lines are written to. `None` when they go to
/// today's ledger, which no draft task shares.
fn block_home(
    item: &EditorItemParse,
    target: &DraftItemTarget,
) -> Option<String> {
    let route = match &target.project {
        Some(project) => project.note.as_deref()?,
        None => match item.route.as_deref() {
            Some(route) => route,
            None if item.mode == EditorMode::Task => capture::inbox_route(),
            None => return None,
        },
    };
    Some(capture::route_label(route))
}

/// IDs an item's lines carry for blocks that are not draft tasks: a note's
/// trailing `^id`, and the ID of a named notebook note.
fn authored_anchors(item: &EditorItemParse) -> impl Iterator<Item = String> {
    let named_note = (item.mode == EditorMode::NotebookNote)
        .then(|| item.block_id.clone())
        .flatten();
    std::iter::once(item.body.as_str())
        .chain(item.sub_bullets.iter().map(|row| row.body.as_str()))
        .filter_map(trailing_block_id_in_line)
        .chain(named_note)
        .collect::<Vec<_>>()
        .into_iter()
}
