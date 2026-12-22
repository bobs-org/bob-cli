//! Whose `&`, `*`, `~`, or `~~` is being typed at the cursor.
//!
//! Most capture items own their modifiers as a whole. A new project's
//! first-level task bullets are tasks of their own, so on one of those lines
//! the pickers must read that bullet's note, text, and modifiers, and never a
//! sibling's. [`PickerDraft`] answers that once per request, from the same
//! row mapping the parser and `bob capture` use.

use std::path::Path;

use crate::native::{
    capture,
    capture_language::{
        self,
        draft_refs::{DraftItemTarget, DraftOccurrence},
        drawer_bullet_groups, split_leading_checkbox, AuthoredSubBullet,
        CompletionContext, DependencyTarget, DependencyTargetKind,
        EditorItemParse, EditorMode, EditorParse, EditorParseOptions,
        RelationshipOwner,
    },
    note_tasks,
};

const NO_TASK_HERE: &str =
    "only a new project's first-level task bullets can have relationships";
const CLOSED_OWNER: &str =
    "a completed task cannot wait on or block another task";

/// Whether `context` picks a task or a label for a relationship modifier.
pub(super) fn is_relationship(context: CompletionContext) -> bool {
    is_dependency(context)
        || matches!(
            context,
            CompletionContext::RelationTo
                | CompletionContext::RelationFrom
                | CompletionContext::RelationLabel
        )
}

fn is_dependency(context: CompletionContext) -> bool {
    matches!(
        context,
        CompletionContext::TaskDependency | CompletionContext::BlockedTask
    )
}

/// The parsed draft behind one relationship picker, and the task that owns
/// the modifier at the cursor.
pub(super) struct PickerDraft {
    pub(super) parsed: EditorParse,
    /// Every item and project row of the draft, as references see them.
    pub(super) targets: Vec<DraftItemTarget>,
    /// Index of the item under the cursor.
    pub(super) index: usize,
    /// The task that owns the modifier. `None` on a project line that is not
    /// a task bullet, which can own no relationship.
    pub(super) owner: Option<DraftOccurrence>,
}

impl PickerDraft {
    pub(super) fn parse(
        raw_text: &str,
        cursor: usize,
        options: &EditorParseOptions<'_>,
    ) -> Option<Self> {
        let index = capture_language::editor_item_index_at(raw_text, cursor)?;
        let parsed = capture_language::parse_for_editor_with(raw_text, options);
        let item = parsed.items.get(index)?;
        let targets = capture_language::editor_draft_targets(
            raw_text,
            &parsed.items,
            options,
        );
        let owner = match &targets.get(index)?.project {
            None => Some(DraftOccurrence::item(index)),
            Some(project) => project
                .rows
                .iter()
                .filter(|row| row.not_a_task.is_none())
                .find(|row| {
                    item.sub_bullets[row.sub_bullet]
                        .source
                        .as_ref()
                        .is_some_and(|line| {
                            (line.start..=line.end).contains(&cursor)
                        })
                })
                .map(|row| DraftOccurrence::row(index, row.sub_bullet)),
        };
        Some(Self {
            parsed,
            targets,
            index,
            owner,
        })
    }

    /// The draft task whose text holds `cursor`, which need not be able to
    /// own a relationship: a project's own line, or a note below one of its
    /// task bullets. `None` in a project line that belongs to no task, such
    /// as a section note.
    pub(super) fn task_at(
        &self,
        raw_text: &str,
        cursor: usize,
    ) -> Option<DraftOccurrence> {
        let item = &self.parsed.items[self.index];
        let Some(project) = &self.targets[self.index].project else {
            return Some(DraftOccurrence::item(self.index));
        };
        let title = raw_text.get(item.start..)?.lines().next()?;
        if cursor <= item.start + title.len() {
            return Some(DraftOccurrence::item(self.index));
        }
        let line = item.sub_bullets.iter().position(|bullet| {
            bullet
                .source
                .as_ref()
                .is_some_and(|line| (line.start..=line.end).contains(&cursor))
        })?;
        let (row, _) = drawer_bullet_groups(&item.sub_bullets)
            .into_iter()
            .find(|(start, end)| (*start..*end).contains(&line))?;
        project
            .rows
            .iter()
            .any(|found| found.sub_bullet == row && found.not_a_task.is_none())
            .then(|| DraftOccurrence::row(self.index, row))
    }

    /// The owner in the shape every vault picker reads. A project's task
    /// bullet becomes an item of its own: a new task in the project's note
    /// with that bullet's modifiers and no others.
    pub(super) fn owner_item(&self) -> EditorItemParse {
        let mut item = self.parsed.items[self.index].clone();
        let Some(row) = self.owner.and_then(|owner| owner.sub_bullet) else {
            return item;
        };
        let bullet = &item.sub_bullets[row];
        let (_, text) = split_leading_checkbox(bullet.body.trim());
        item.body = text.to_string();
        item.mode = EditorMode::Task;
        item.block_id = bullet.task_id.as_ref().map(|id| id.block_id.clone());
        item.route = self.targets[self.index]
            .project
            .as_ref()
            .and_then(|project| project.note.clone());
        item.dependency_target = Some(DependencyTarget {
            kind: DependencyTargetKind::NewTask,
            route: item.route.clone(),
            block_id: item.block_id.clone(),
            inherited: false,
        });
        let owned = |owner: RelationshipOwner| owner.sub_bullet() == Some(row);
        item.dependencies.retain(|entry| owned(entry.owner));
        item.blocked_tasks.retain(|entry| owned(entry.owner));
        item.relations.retain(|entry| owned(entry.owner));
        item
    }

    /// Why the owner can take no relationship of this kind at all.
    pub(super) fn refusal(
        &self,
        context: CompletionContext,
        bob_dir: &Path,
    ) -> Option<&'static str> {
        let Some(owner) = self.owner else {
            return Some(NO_TASK_HERE);
        };
        let row = owner.sub_bullet?;
        let bullet = &self.parsed.items[self.index].sub_bullets[row];
        (is_dependency(context) && starts_closed(bullet, bob_dir))
            .then_some(CLOSED_OWNER)
    }
}

/// The note whose projects a task filed into `route` belongs to. A project
/// this draft creates is not on disk yet, so its parent answers for it.
pub(super) fn residence(targets: &[DraftItemTarget], route: &str) -> String {
    let mut home = route;
    // Every step climbs to another item's parent, so the draft bounds it.
    for _ in targets {
        let parent = targets.iter().find_map(|target| {
            let project = target.project.as_ref()?;
            (project.note.as_deref() == Some(home))
                .then_some(target.route.as_deref())?
        });
        match parent {
            Some(parent) if parent != home => home = parent,
            _ => break,
        }
    }
    capture::route_label(home)
}

/// Whether a project's task bullet is typed as already finished.
pub(super) fn starts_closed(
    bullet: &AuthoredSubBullet,
    bob_dir: &Path,
) -> bool {
    // Reading the vault's statuses is only worth it for a typed checkbox.
    split_leading_checkbox(bullet.body.trim())
        .0
        .is_some_and(|symbol| symbol != ' ')
        && !capture::row_born_open(bullet, &note_tasks::read_settings(bob_dir))
}
