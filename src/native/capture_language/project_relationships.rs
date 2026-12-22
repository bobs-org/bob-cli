//! Row ownership of relationship modifiers in a sealed project note.
//!
//! Every other capture item owns its `&`, `*`, `~`, and `~~` modifiers as a
//! whole. A new project's first-level task bullets are tasks of their own,
//! so a modifier on such a bullet belongs to that task and to no other row.
//! The execution parser (`item.rs`) and the editor parser
//! (`editor_parse.rs`) both keep modifiers line by line and call
//! [`assign_row_relationships`] once the seal, task IDs, moves, sections,
//! and requirements are final, so they agree on every owner. Rows are
//! matched by their source coordinate, never by title or bullet order:
//! a line that holds only modifiers leaves no bullet behind.

use super::dependencies::{
    execution_blocked_tasks, execution_dependencies, execution_relations,
    ItemDependencySet, LineRelationships,
};
use super::drawer_bullet::first_level_groups;
use super::editor_model::RelationshipOwner;
use super::model::{AuthoredSubBullet, RowRelationships};
use super::move_bullet::scan_move_bullet;
use super::project_tasks::{
    classify_project_row, split_leading_checkbox, ProjectRow,
};

pub(crate) const MISPLACED_PROJECT_RELATIONSHIP_CODE: &str =
    "misplaced_project_relationship";

const MISPLACED_LEAD: &str =
    "task relationships go on first-level task bullets; ";

/// Why a project line cannot own the modifiers typed on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MisplacedReason {
    /// A note or requirement below the first level.
    Nested,
    /// A whole-bold bullet, which becomes a `##` section.
    Section,
    /// A `- ^id` / `- :id` move or a `- ^^` choice.
    Move,
    /// A bullet with no task text of its own.
    NoTaskText,
}

/// One modifier typed on a project line that is not a task row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MisplacedRelationship {
    /// Whole-modifier UTF-8 range in the draft.
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) reason: MisplacedReason,
    pub(crate) message: String,
}

/// The code for an execution message this module wrote.
pub(crate) fn code_for_message(message: &str) -> Option<&'static str> {
    message
        .starts_with(MISPLACED_LEAD)
        .then_some(MISPLACED_PROJECT_RELATIONSHIP_CODE)
}

/// The modifiers typed on the project's own line. A project note has no
/// task to give them to, so both parsers refuse them as item-wide ones.
pub(crate) fn parent_line_relationships(
    lines: &[LineRelationships],
) -> ItemDependencySet {
    lines
        .iter()
        .find(|line| line.depth.is_none())
        .map(|line| line.found.clone())
        .unwrap_or_default()
}

/// Give each first-level task row the modifiers typed on its own line, and
/// report the modifiers on every other child line in source order.
///
/// The parent line is not a row (see [`parent_line_relationships`]).
/// Incomplete modifiers are never attached, but a
/// misplaced one is reported so it does not disappear with its line.
pub(crate) fn assign_row_relationships(
    lines: &[LineRelationships],
    source: &str,
    sub_bullets: &mut [AuthoredSubBullet],
) -> Vec<MisplacedRelationship> {
    if lines.iter().all(|line| line.depth.is_none()) {
        return Vec::new();
    }
    let groups = first_level_groups(sub_bullets);
    let mut misplaced = Vec::new();
    for line in lines {
        let Some(depth) = line.depth else {
            continue;
        };
        let owner = groups.iter().map(|(owner, _)| *owner).find(|owner| {
            sub_bullets[*owner]
                .source
                .as_ref()
                .is_some_and(|row| row.start == line.line_start)
        });
        let reason = match owner {
            _ if depth.is_nested() => MisplacedReason::Nested,
            None => MisplacedReason::NoTaskText,
            Some(owner) => match row_refusal(&sub_bullets[owner]) {
                Some(reason) => reason,
                None => {
                    if line.found.has_entries() {
                        sub_bullets[owner].relationships =
                            Some(Box::new(RowRelationships {
                                dependencies: execution_dependencies(
                                    &line.found,
                                ),
                                blocked_tasks: execution_blocked_tasks(
                                    &line.found,
                                ),
                                relations: execution_relations(&line.found),
                            }));
                    }
                    continue;
                }
            },
        };
        for (start, end) in line.found.modifier_ranges() {
            let raw = source.get(start..end).unwrap_or_default();
            misplaced.push(MisplacedRelationship {
                start,
                end,
                reason,
                message: misplaced_relationship_error(raw, reason),
            });
        }
    }
    misplaced
}

/// Why a first-level row owns no modifiers, or `None` for a task row. A
/// whole-bold bullet counts as a section before it has any notes: the
/// parsers already refuse an empty one, and its notes are what come next.
fn row_refusal(row: &AuthoredSubBullet) -> Option<MisplacedReason> {
    match classify_project_row(row, true) {
        ProjectRow::Move | ProjectRow::Choice => Some(MisplacedReason::Move),
        ProjectRow::Section { .. } => Some(MisplacedReason::Section),
        // A move shape the ID pass refused keeps its text but is still not
        // a task.
        ProjectRow::Task
            if scan_move_bullet(&row.body, 0, &row.body).is_some() =>
        {
            Some(MisplacedReason::Move)
        }
        ProjectRow::Task => {
            let (_, text) = split_leading_checkbox(row.body.trim());
            text.is_empty().then_some(MisplacedReason::NoTaskText)
        }
    }
}

/// What a first-level project bullet is when it is not a task of its own,
/// for messages; `None` for a task row. Rows that own no modifiers are no
/// draft targets either.
pub(crate) fn structural_row_word(
    row: &AuthoredSubBullet,
) -> Option<&'static str> {
    Some(match row_refusal(row)? {
        MisplacedReason::Section => "a section",
        MisplacedReason::Move => "a move of an existing task",
        MisplacedReason::Nested | MisplacedReason::NoTaskText => {
            if row.slot {
                "a clipboard slot"
            } else {
                "a bullet with no task text"
            }
        }
    })
}

/// Who owns the modifier starting at `start`, once
/// [`assign_row_relationships`] has run. `parent_end` is where the
/// project's own line ends.
pub(crate) fn relationship_owner(
    start: usize,
    parent_end: usize,
    sub_bullets: &[AuthoredSubBullet],
) -> RelationshipOwner {
    if start < parent_end {
        return RelationshipOwner::Item;
    }
    let owner = sub_bullets.iter().position(|row| {
        row.relationships.is_some()
            && row
                .source
                .as_ref()
                .is_some_and(|line| (line.start..line.end).contains(&start))
    });
    match owner {
        Some(sub_bullet) => RelationshipOwner::ProjectRow { sub_bullet },
        None => RelationshipOwner::Misplaced,
    }
}

fn misplaced_relationship_error(raw: &str, reason: MisplacedReason) -> String {
    let fix = match reason {
        MisplacedReason::Nested => {
            format!("move `{raw}` to the end of its task's own bullet")
        }
        MisplacedReason::Section => format!(
            "this bold bullet is a section, so move `{raw}` to a task bullet"
        ),
        MisplacedReason::Move => {
            format!("this bullet moves an existing task, so remove `{raw}`")
        }
        MisplacedReason::NoTaskText => {
            format!("add the task's text before `{raw}`")
        }
    };
    format!("{MISPLACED_LEAD}{fix}")
}
