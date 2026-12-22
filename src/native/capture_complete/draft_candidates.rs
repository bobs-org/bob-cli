//! Completion rows for tasks in the current, unsaved capture draft.

use std::collections::{HashMap, HashSet};

use super::model::{
    Candidates, DraftAwareCandidate, DraftEdit, DraftTaskCandidate,
    DraftTaskPosition, DraftTaskRelation,
};
use crate::native::{
    capture, capture_block_ids, capture_language,
    capture_language::{
        draft_refs::DraftOccurrence, CompletionContext, EditorItemParse,
        EditorMode,
    },
};

#[derive(Debug, Clone, Copy)]
pub(super) struct PickerKind {
    context: CompletionContext,
    sigil: &'static str,
    is_dependency: bool,
}

pub(super) fn context(context: CompletionContext) -> Option<PickerKind> {
    let (sigil, is_dependency) = match context {
        CompletionContext::TaskDependency => ("&", true),
        CompletionContext::BlockedTask => ("*", true),
        CompletionContext::RelationTo => ("~", false),
        CompletionContext::RelationFrom => ("~~", false),
        _ => return None,
    };
    Some(PickerKind {
        context,
        sigil,
        is_dependency,
    })
}

pub(super) fn is_explicit_draft_query(
    field: &capture_language::CompletionField,
) -> bool {
    context(field.context).is_some() && field.query.starts_with('^')
}

/// Build draft-only rows. `used_block_ids` comes from the same vault
/// discovery used by the corresponding picker; it is absent for `&^`
/// queries, which deliberately do no vault discovery.
pub(super) fn rows(
    raw_text: &str,
    cursor: usize,
    field: &capture_language::CompletionField,
    options: &capture_language::EditorParseOptions<'_>,
    used_block_ids: Option<&HashMap<String, Vec<String>>>,
    allow_splices: bool,
) -> Vec<DraftTaskCandidate> {
    let Some(kind) = context(field.context) else {
        return Vec::new();
    };
    let parsed = capture_language::parse_for_editor_with(raw_text, options);
    rows_from_parse(
        raw_text,
        cursor,
        field,
        kind,
        &parsed,
        options,
        used_block_ids,
        allow_splices,
    )
}

pub(super) fn shell_rows(
    raw_text: &str,
    cursor: usize,
    field: &capture_language::CompletionField,
) -> Vec<DraftTaskCandidate> {
    let Some(kind) = context(field.context) else {
        return Vec::new();
    };
    let options = capture_language::EditorParseOptions::routing_off();
    let parsed = capture_language::parse_for_editor_with(raw_text, &options);
    rows_from_parse(
        raw_text, cursor, field, kind, &parsed, &options, None, false,
    )
    .into_iter()
    .filter(|row| row.disabled_reason.is_none() && row.draft_edits.is_empty())
    .collect()
}

fn rows_from_parse(
    raw_text: &str,
    cursor: usize,
    field: &capture_language::CompletionField,
    kind: PickerKind,
    parsed: &capture_language::EditorParse,
    options: &capture_language::EditorParseOptions<'_>,
    used_block_ids: Option<&HashMap<String, Vec<String>>>,
    allow_splices: bool,
) -> Vec<DraftTaskCandidate> {
    let Some(owner) = parsed
        .items
        .iter()
        .find(|item| item.start <= cursor && cursor <= item.end)
    else {
        return Vec::new();
    };
    if !is_targetable(owner) {
        return Vec::new();
    }
    // Inside a new project `-` names the bullet above, never the item
    // before the project, so no item is a project row's previous task.
    let owner_task = caret_owner(owner, cursor);
    let is_previous = |item: &EditorItemParse| {
        !owner_task.is_row() && item.index + 1 == owner.index
    };

    let caret_query = field.query.starts_with('^');
    let query = field.query.strip_prefix('^').unwrap_or(&field.query);
    let multi_edit_allowed = allow_splices
        && !caret_query
        && capture_language::template::analyze_for_capture(raw_text, None)
            .directive
            .is_none();

    let mut targets: Vec<&EditorItemParse> = parsed
        .items
        .iter()
        .filter(|item| item.index != owner.index && is_targetable(item))
        .collect();
    targets.sort_by_key(|item| {
        if is_previous(item) {
            (0, 0)
        } else if item.index < owner.index {
            (1, owner.index - item.index)
        } else {
            (2, item.index - owner.index)
        }
    });

    targets
        .into_iter()
        .filter_map(|target| {
            let relation = if is_previous(target) {
                DraftTaskRelation::Previous
            } else if target.index < owner.index {
                DraftTaskRelation::Above
            } else {
                DraftTaskRelation::Below
            };
            let named_id = anchor_id(target);
            let token = if let Some(block_id) = named_id {
                format!("{}^{block_id}", kind.sigil)
            } else if relation == DraftTaskRelation::Previous {
                format!("{}-", kind.sigil)
            } else if multi_edit_allowed && can_name_task(target) {
                let block_id = suggested_id(target, parsed, used_block_ids)?;
                format!("{}^{block_id}", kind.sigil)
            } else {
                return None;
            };

            if !matches_query(query, target, named_id) {
                return None;
            }

            let has_splice =
                named_id.is_none() && relation != DraftTaskRelation::Previous;
            let target_line_end = if has_splice {
                physical_line_end(raw_text, target.line_start)?
            } else {
                0
            };
            let edits = if has_splice {
                let block_id = token.rsplit('^').next().unwrap_or_default();
                vec![
                    DraftEdit {
                        start: target_line_end,
                        end: target_line_end,
                        replacement: format!(" ^{block_id}"),
                    },
                    DraftEdit {
                        start: field.replacement.0,
                        end: field.replacement.1,
                        replacement: token.clone(),
                    },
                ]
            } else {
                vec![DraftEdit {
                    start: field.replacement.0,
                    end: field.replacement.1,
                    replacement: token.clone(),
                }]
            };
            let disabled_reason = names_target(
                owner,
                owner_task,
                target.index,
                kind,
            )
            .then(|| already_added_reason(kind).to_string())
                .or_else(|| {
                    let changed = apply_edits(raw_text, &edits)?;
                    let reparsed = capture_language::parse_for_editor_with(
                        &changed, options,
                    );
                    let parsed_owner = reparsed.items.get(owner.index)?;
                    let parsed_target = reparsed.items.get(target.index)?;
                    let resolved = names_target(
                        parsed_owner,
                        owner_task,
                        target.index,
                        kind,
                    );
                    let expected_id = if has_splice {
                        Some(
                            token
                                .rsplit('^')
                                .next()
                                .unwrap_or_default()
                                .to_string(),
                        )
                    } else {
                        named_id.map(str::to_string)
                    };
                    if reparsed.items.len() != parsed.items.len() {
                        return Some(
                            "the draft edit changed task item boundaries"
                                .to_string(),
                        );
                    }
                    let identity_kept = reparsed.items.len()
                        == parsed.items.len()
                        && parsed_owner.route == owner.route
                        && parsed_target.start == target.start
                        && parsed_target.mode == target.mode
                        && parsed_target.route == target.route
                        && anchor_id(parsed_target) == expected_id.as_deref();
                    if !identity_kept {
                        return Some(
                            "the draft edit did not preserve the task identities"
                                .to_string(),
                        );
                    }
                    if !resolved {
                        return Some(
                            "the inserted reference did not resolve to the target item"
                                .to_string(),
                        );
                    }
                    if kind.is_dependency
                        && count_cycles(&reparsed) > count_cycles(parsed)
                    {
                        return Some(
                            "would create a dependency cycle".to_string(),
                        );
                    }
                    None
                });

            let mut draft_edits = Vec::new();
            let final_cursor = if has_splice {
                let target_insert_len = edits
                    .iter()
                    .find(|edit| edit.start == target_line_end)
                    .map(|edit| edit.replacement.len())
                    .unwrap_or_default();
                let cursor_delta = if target_line_end <= field.replacement.0 {
                    target_insert_len
                } else {
                    0
                };
                draft_edits = edits;
                Some(field.replacement.0 + token.len() + cursor_delta)
            } else {
                None
            };
            if disabled_reason.is_some() {
                draft_edits.clear();
            }
            Some(DraftTaskCandidate {
                replacement: if disabled_reason.is_some() {
                    String::new()
                } else {
                    token.clone()
                },
                task_ref: format!("draft:{}", target.index + 1),
                group: "in_draft",
                requires_block_id: false,
                in_draft: DraftTaskPosition {
                    item: target.index + 1,
                    relation,
                },
                text: target.body.trim().to_string(),
                route: target.route.clone(),
                disabled_reason,
                draft_edits,
                final_cursor,
                action_summary: has_splice.then(|| {
                    let block_id = token.rsplit('^').next().unwrap_or_default();
                    format!(
                        "Inserts {token} and names item {} ^{block_id}",
                        target.index + 1
                    )
                }),
            })
        })
        .collect()
}

fn is_targetable(item: &EditorItemParse) -> bool {
    matches!(
        item.mode,
        EditorMode::Task
            | EditorMode::TaskDependency
            | EditorMode::TaskToggle
            | EditorMode::SubBullet
            | EditorMode::PomodoroLink
            | EditorMode::PomodoroTask
            | EditorMode::ProjectNote
            | EditorMode::PomodoroProjectNote
    ) && !item.body.trim().is_empty()
}

fn can_name_task(item: &EditorItemParse) -> bool {
    matches!(item.mode, EditorMode::Task | EditorMode::PomodoroTask)
        && item.block_id.is_none()
}

fn anchor_id(item: &EditorItemParse) -> Option<&str> {
    matches!(item.mode, EditorMode::Task | EditorMode::PomodoroTask)
        .then_some(item.block_id.as_deref())
        .flatten()
}

fn matches_query(
    query: &str,
    item: &EditorItemParse,
    id: Option<&str>,
) -> bool {
    if query.is_empty() {
        return true;
    }
    let query = query.to_lowercase();
    item.body.to_lowercase().contains(&query)
        || id.is_some_and(|id| id.to_lowercase().contains(&query))
}

fn suggested_id(
    item: &EditorItemParse,
    parsed: &capture_language::EditorParse,
    used_block_ids: Option<&HashMap<String, Vec<String>>>,
) -> Option<String> {
    let route = item
        .route
        .as_deref()
        .unwrap_or_else(|| capture::inbox_route());
    let note_path = capture::route_label(route);
    let mut used = HashSet::<String>::new();
    if let Some(ids) = used_block_ids.and_then(|ids| ids.get(&note_path)) {
        used.extend(ids.iter().cloned());
    }
    for draft_item in &parsed.items {
        if let Some(id) = draft_item.block_id.as_ref() {
            used.insert(id.clone());
        }
        // A new project's named and moved tasks share the draft's IDs.
        for row in &draft_item.sub_bullets {
            used.extend(row.task_id.iter().map(|id| id.block_id.clone()));
            used.extend(
                row.move_task
                    .iter()
                    .filter_map(|moved| moved.block_id.clone()),
            );
        }
        if let Some(target) = draft_item.dependency_target.as_ref()
            && let Some(id) = target.block_id.as_ref()
        {
            used.insert(id.clone());
        }
        for dependency in draft_item
            .dependencies
            .iter()
            .chain(draft_item.blocked_tasks.iter())
        {
            if let Some(capture_language::draft_refs::DraftRef::Anchor {
                block_id,
            }) = dependency.draft_ref.as_ref()
            {
                used.insert(block_id.clone());
            }
        }
        for relation in &draft_item.relations {
            if let Some(capture_language::draft_refs::DraftRef::Anchor {
                block_id,
            }) = relation.draft_ref.as_ref()
            {
                used.insert(block_id.clone());
            }
        }
    }
    let borrowed = used.iter().map(String::as_str).collect::<HashSet<_>>();
    capture_block_ids::suggest_ids_with_used(&item.body, '^', &borrowed)
        .into_iter()
        .next()
}

/// The task that owns a modifier typed at `cursor`: the new project's task
/// row on that line, else the item itself.
fn caret_owner(item: &EditorItemParse, cursor: usize) -> DraftOccurrence {
    capture_language::editor_draft_project(item)
        .into_iter()
        .flat_map(|project| project.rows)
        .filter(|row| row.not_a_task.is_none())
        .find(|row| {
            item.sub_bullets[row.sub_bullet]
                .source
                .as_ref()
                .is_some_and(|line| (line.start..=line.end).contains(&cursor))
        })
        .map_or(DraftOccurrence::item(item.index), |row| {
            DraftOccurrence::row(item.index, row.sub_bullet)
        })
}

/// Whether `owner_task` on `owner` already names item `target_index` with
/// this picker's modifier. Sibling rows and the target's own rows are other
/// tasks, so neither counts.
fn names_target(
    owner: &EditorItemParse,
    owner_task: DraftOccurrence,
    target_index: usize,
    kind: PickerKind,
) -> bool {
    let target = DraftOccurrence::item(target_index);
    let names =
        |owned: capture_language::RelationshipOwner,
         resolution: Option<&capture_language::DraftResolution>| {
            owned.occurrence(owner.index) == Some(owner_task)
                && resolution.is_some_and(|found| found.target() == target)
        };
    match kind.context {
        CompletionContext::TaskDependency => owner
            .dependencies
            .iter()
            .any(|entry| names(entry.owner, entry.draft_resolution.as_ref())),
        CompletionContext::BlockedTask => owner
            .blocked_tasks
            .iter()
            .any(|entry| names(entry.owner, entry.draft_resolution.as_ref())),
        CompletionContext::RelationTo | CompletionContext::RelationFrom => {
            let direction = if kind.context == CompletionContext::RelationTo {
                capture_language::RelationDirection::To
            } else {
                capture_language::RelationDirection::From
            };
            owner.relations.iter().any(|entry| {
                entry.direction == direction
                    && names(entry.owner, entry.draft_resolution.as_ref())
            })
        }
        _ => false,
    }
}

fn already_added_reason(kind: PickerKind) -> &'static str {
    match kind.context {
        CompletionContext::TaskDependency => "already added as a prerequisite",
        CompletionContext::BlockedTask => "already added as a dependent",
        _ => "already linked",
    }
}

fn count_cycles(parsed: &capture_language::EditorParse) -> usize {
    parsed
        .items
        .iter()
        .flat_map(|item| &item.diagnostics)
        .filter(|diagnostic| diagnostic.code == "local_dependency_cycle")
        .count()
}

fn apply_edits(raw_text: &str, edits: &[DraftEdit]) -> Option<String> {
    let mut edited = raw_text.to_string();
    let mut ordered = edits.to_vec();
    ordered.sort_by_key(|edit| std::cmp::Reverse(edit.start));
    for edit in ordered {
        if edit.start > edit.end
            || !raw_text.is_char_boundary(edit.start)
            || !raw_text.is_char_boundary(edit.end)
            || edit.end > raw_text.len()
        {
            return None;
        }
        edited.replace_range(edit.start..edit.end, &edit.replacement);
    }
    Some(edited)
}

fn physical_line_end(raw_text: &str, line_number: usize) -> Option<usize> {
    if line_number == 0 {
        return None;
    }
    let mut offset = 0;
    for (index, line) in raw_text.split_inclusive('\n').enumerate() {
        let without_lf = line.strip_suffix('\n').unwrap_or(line);
        let line_content = without_lf.strip_suffix('\r').unwrap_or(without_lf);
        if index + 1 == line_number {
            return Some(offset + line_content.len());
        }
        offset += line.len();
    }
    None
}

pub(super) fn prepend(
    candidates: Candidates,
    draft_rows: Vec<DraftTaskCandidate>,
) -> Candidates {
    let mut rows = draft_rows
        .into_iter()
        .map(DraftAwareCandidate::Draft)
        .collect::<Vec<_>>();
    match candidates {
        Candidates::Dependency(items) => {
            rows.extend(items.into_iter().map(DraftAwareCandidate::Dependency));
        }
        Candidates::BlockedTask(items) => {
            rows.extend(
                items.into_iter().map(DraftAwareCandidate::BlockedTask),
            );
        }
        Candidates::Relation(items) => {
            rows.extend(items.into_iter().map(DraftAwareCandidate::Relation));
        }
        _ => return candidates,
    }
    Candidates::DraftAware(rows)
}

pub(super) fn only_draft(draft_rows: Vec<DraftTaskCandidate>) -> Candidates {
    Candidates::DraftAware(
        draft_rows
            .into_iter()
            .map(DraftAwareCandidate::Draft)
            .collect(),
    )
}
