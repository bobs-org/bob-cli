//! Where a `((` pick of a draft task points once the draft is captured.
//!
//! The pick is a plain `[[note#^id]]`, so it holds only if that address ends
//! up on that one task: the note is spelled for the notes this capture
//! creates, nothing else in the vault or the draft claims the ID, and a later
//! move in the draft is followed to where it leaves the task.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use super::{super::relationship_owner::PickerDraft, DraftTask, Reach};
use crate::native::{
    capture,
    capture_dependency_tasks::DependencyTaskResult,
    capture_language::{
        draft_refs::DraftItemTarget, record::RecordAction, EditorItemParse,
        EditorMode, EditorParse, EditorTransferDestinationKind,
    },
    capture_project_note::project_note_basename,
    capture_task_wikilinks::LinkNotes,
    collect_done::{
        block_ids_in_markdown, leading_indent_len, task_block_end,
        trailing_block_id_in_line,
    },
    records::stem::normalize_stem,
    task_dependencies::block_link_spans,
};

/// One task the draft moves to another note. Merges leave their source where
/// it is, so they are not moves.
struct KnownMove {
    item: usize,
    id: String,
    from: String,
    to: String,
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
        match self.discovered.used_block_ids.get(note) {
            Some(used) if used.iter().any(|used| used == id) => {
                Err(already_used(id, note))
            }
            Some(_) => Ok(()),
            // No inventory: either the note is new, or it could not be read
            // and nothing can be said about its IDs.
            None if !self.discovered.index.contains(Path::new(note))
                && self.bob_dir.join(note).symlink_metadata().is_err() =>
            {
                Ok(())
            }
            None => {
                Err(format!("Bob could not read {note} to check ^{id} there"))
            }
        }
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
            id == address.id && self.settle(item, home, id).0 == address.note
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
                    && authored_anchors(item).any(|id| id == address.id)
            });
        let moved_in = self.moves.iter().enumerate().any(|(index, step)| {
            step.to == address.note
                && !address.through.contains(&index)
                && (step.id == address.id || self.carries(index, &address.id))
        });
        if another_task || another_block || moved_in {
            return Err(already_used(&address.id, &address.note));
        }
        Ok(())
    }

    /// Whether the vault task a move takes along has `^id` below it.
    fn carries(&self, index: usize, id: &str) -> bool {
        let mut origin = &self.moves[index];
        for earlier in self.moves[..index].iter().rev() {
            if earlier.to == origin.from && earlier.id == origin.id {
                origin = earlier;
            }
        }
        let listed = self
            .discovered
            .used_block_ids
            .get(&origin.from)
            .is_some_and(|used| used.iter().any(|used| used == id));
        let task = self.discovered.tasks.iter().find(|task| {
            task.note_path == origin.from
                && task.block_id.as_deref() == Some(&origin.id)
        });
        let Some(task) = task.filter(|_| listed) else {
            return false;
        };
        // The inventory is per note, so only the note says what is nested.
        let Ok(contents) =
            fs::read_to_string(self.bob_dir.join(&task.note_path))
        else {
            return true;
        };
        let lines: Vec<&str> = contents.split_inclusive('\n').collect();
        let start = task.line - 1;
        let Some(line) = lines.get(start) else {
            return true;
        };
        let end = task_block_end(&lines, start, leading_indent_len(line));
        block_ids_in_markdown(&lines[start..end].concat())
            .iter()
            .any(|found| found == id)
    }

    /// IDs a suggestion for a task in `note` must keep clear of, beyond the
    /// ones every picker avoids.
    pub(super) fn avoided(
        &self,
        note: &str,
        parsed: &EditorParse,
    ) -> HashSet<String> {
        let mut avoided = self.named.clone();
        avoided.extend(parsed.items.iter().flat_map(authored_anchors));
        for step in self.moves.iter().filter(|step| step.to == note) {
            let used = self.discovered.used_block_ids.get(&step.from);
            avoided.extend(used.into_iter().flatten().cloned());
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
                None => normalize_stem(&intent.title)?,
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
