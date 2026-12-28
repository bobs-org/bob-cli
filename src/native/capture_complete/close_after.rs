//! One sentence for all close-after rows in the label menu, even when
//! the user has typed only the separator.

use std::{cell::OnceCell, path::Path};

use super::cancel::{read_cue_note, token_target};
use crate::native::{
    agents::requests::End,
    capture_language::{
        DependencyTargetKind, EditorItemParse, RelationDirection,
    },
    config::RelationsConfig,
    note_tasks, relation_labels,
    task_complete::close_after::preview::{Preview, Previews},
    task_relations::replacements::Replacements,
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
    let owner = match owner.kind {
        DependencyTargetKind::NewTask => End::New(&item.body),
        DependencyTargetKind::ExistingTask => End::Task {
            path: Path::new(owner.route.as_deref()?),
            block_id: owner.block_id.as_deref()?,
        },
    };
    let (direction, note, block_id) = token_target(raw, separator)?;
    let other = End::Task {
        path: Path::new(&note),
        block_id: &block_id,
    };
    let index = OnceCell::new();
    let settings = note_tasks::read_settings(bob_dir);
    let read = |path: &Path| read_cue_note(bob_dir, path);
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
