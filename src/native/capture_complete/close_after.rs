//! One sentence for all close-after rows in the label menu, even when
//! the user has typed only the separator.

use std::{
    cell::{OnceCell, RefCell},
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::cancel::{read_cue_note, token_target};
use crate::native::{
    agents::requests::End,
    capture_language::{
        DependencyTargetKind, EditorItemParse, RelationDirection,
    },
    config::RelationsConfig,
    idea_notes, note_tasks, relation_labels,
    task_complete::close_after::preview::{Preview, Previews},
    task_relations::replacements::Replacements,
    vault_links::target_to_markdown_path,
};

pub(super) fn preview(
    bob_dir: &Path,
    raw: &str,
    separator: usize,
    item: Option<&EditorItemParse>,
    policy: &RelationsConfig,
) -> Option<Preview> {
    let item = item?;
    let owner = item.dependency_target.as_ref()?;
    let (direction, note, block_id) = token_target(raw, separator)?;
    let index = OnceCell::new();
    let settings = note_tasks::read_settings(bob_dir);
    let seen = RefCell::new(BTreeMap::new());
    let read = |path: &Path| {
        seen.borrow_mut()
            .entry(path.to_path_buf())
            .or_insert_with(|| read_cue_note(bob_dir, path))
            .clone()
    };
    // A parked task is typed with its owner's name.
    let note_of = |typed: &str, block_id: &str| {
        target_to_markdown_path(typed)
            .and_then(|note| {
                idea_notes::read_note_with_task(
                    bob_dir, &note, block_id, &settings, read,
                )
            })
            .map_or_else(|| PathBuf::from(typed), |(note, _)| note)
    };
    let owner_note;
    let owner = match owner.kind {
        DependencyTargetKind::NewTask => End::New(&item.body),
        DependencyTargetKind::ExistingTask => {
            let block_id = owner.block_id.as_deref()?;
            owner_note = note_of(owner.route.as_deref()?, block_id);
            End::Task {
                path: &owner_note,
                block_id,
            }
        }
    };
    let other_note = note_of(&note, &block_id);
    let other = End::Task {
        path: &other_note,
        block_id: &block_id,
    };
    let by_name = |name: &str| {
        index
            .get_or_init(|| relation_labels::cached_note_index(bob_dir))
            .as_ref()?
            .resolve(None, name)
    };
    let replacements = Replacements::new(policy);
    let mut previews = Previews::new(&settings, &replacements, &read, &by_name);
    match direction {
        RelationDirection::To => previews.link(owner, other),
        RelationDirection::From => previews.link(other, owner),
    }
}
