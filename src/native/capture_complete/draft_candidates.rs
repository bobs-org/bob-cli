//! Completion rows for tasks in the current, unsaved capture draft.
//!
//! Rows name the same occurrences the draft graph resolves: top-level items
//! and the first-level task bullets of a new project. Every enabled row has
//! been proven by applying its edits and parsing the draft again.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use super::{
    model::{
        BlockedTaskCandidate, Candidates, DependencyCandidate,
        DraftAwareCandidate, DraftEdit, DraftTaskCandidate, DraftTaskPosition,
        DraftTaskRelation, RelationCandidate,
    },
    relationship_owner::{starts_closed, PickerDraft},
};
use crate::native::{
    capture, capture_block_ids,
    capture_language::{
        self,
        draft_refs::{
            DraftItemTarget, DraftOccurrence, DraftRef, DraftTargetTable,
        },
        split_leading_checkbox, CompletionContext, CompletionField, Diagnostic,
        EditorItemParse, EditorMode, EditorParse, EditorParseOptions,
        RelationDirection, Severity,
    },
};

const CYCLE: &str = "would create a dependency cycle";
const CLOSED_TARGET: &str = "a completed task cannot be blocked";
const UNNAMEABLE: &str =
    "that task has no ID and Bob cannot add one here; give it an ID first";

#[derive(Debug, Clone, Copy)]
pub(super) struct PickerKind {
    context: CompletionContext,
    sigil: &'static str,
}

pub(super) fn context(context: CompletionContext) -> Option<PickerKind> {
    let sigil = match context {
        CompletionContext::TaskDependency => "&",
        CompletionContext::BlockedTask => "*",
        CompletionContext::RelationTo => "~",
        CompletionContext::RelationFrom => "~~",
        _ => return None,
    };
    Some(PickerKind { context, sigil })
}

pub(super) fn is_explicit_draft_query(field: &CompletionField) -> bool {
    context(field.context).is_some() && field.query.starts_with('^')
}

/// What one draft picker request reads.
#[derive(Clone, Copy)]
pub(super) struct DraftRequest<'a> {
    pub(super) bob_dir: &'a Path,
    pub(super) raw_text: &'a str,
    pub(super) cursor: usize,
    pub(super) field: &'a CompletionField,
    pub(super) options: &'a EditorParseOptions<'a>,
    /// Block IDs by note, from the vault discovery the same picker made.
    /// Absent for `&^` queries, which deliberately do no vault discovery.
    pub(super) used_block_ids: Option<&'a HashMap<String, Vec<String>>>,
    /// Whether a row may carry two edits.
    pub(super) allow_splices: bool,
}

/// One task of the draft: an item, or a task bullet of a new project.
struct DraftTask<'a> {
    at: DraftOccurrence,
    /// The mode of an item. `None` for a project's task bullet.
    mode: Option<EditorMode>,
    text: &'a str,
    /// Route of the note the task is written to, when one is known.
    route: Option<&'a str>,
    /// The ID a reference can name it by.
    id: Option<&'a str>,
    /// Where its line begins.
    start: usize,
    /// End of the task's own title, ahead of its markers and of a seal typed
    /// on the same project bullet.
    title_end: Option<usize>,
}

/// The tasks references can reach, in draft order.
fn draft_tasks<'a>(
    parsed: &'a EditorParse,
    targets: &'a [DraftItemTarget],
) -> Vec<DraftTask<'a>> {
    let mut tasks = Vec::new();
    for (item, target) in parsed.items.iter().zip(targets) {
        if let Some(text) = item_text(item, target) {
            tasks.push(DraftTask {
                at: DraftOccurrence::item(item.index),
                mode: Some(item.mode),
                text,
                route: item.route.as_deref(),
                id: target.explicit_id.as_deref(),
                start: item.start,
                title_end: target.title_span.map(|(_, end)| end),
            });
        }
        let Some(project) = &target.project else {
            continue;
        };
        for row in &project.rows {
            let bullet = &item.sub_bullets[row.sub_bullet];
            let Some(line) =
                bullet.source.as_ref().filter(|_| row.not_a_task.is_none())
            else {
                continue;
            };
            tasks.push(DraftTask {
                at: DraftOccurrence::row(item.index, row.sub_bullet),
                mode: None,
                text: split_leading_checkbox(bullet.body.trim()).1,
                route: project.note.as_deref(),
                id: row.explicit_id.as_deref(),
                start: line.start,
                title_end: row.title_span.map(|(_, end)| end),
            });
        }
    }
    tasks
}

/// The text a picker shows for an item's task, or `None` when the item has
/// none to pick. An existing task shows its locator, so no note is read.
fn item_text<'a>(
    item: &'a EditorItemParse,
    target: &'a DraftItemTarget,
) -> Option<&'a str> {
    let text = match item.mode {
        EditorMode::Task
        | EditorMode::PomodoroTask
        | EditorMode::ProjectNote
        | EditorMode::PomodoroProjectNote => item.body.trim(),
        EditorMode::TaskDependency
        | EditorMode::TaskToggle
        | EditorMode::SubBullet
        | EditorMode::PomodoroLink => target.title.as_str(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// Build the draft rows of one relationship picker.
pub(super) fn rows(
    draft: &PickerDraft,
    request: &DraftRequest<'_>,
) -> Vec<DraftTaskCandidate> {
    let Some(kind) = context(request.field.context) else {
        return Vec::new();
    };
    let item = &draft.parsed.items[draft.index];
    // The header of a list belongs to its first bullet but takes no modifier.
    if !(item.start..=item.end).contains(&request.cursor) {
        return Vec::new();
    }
    let owner = draft.owner.unwrap_or(DraftOccurrence::item(draft.index));
    let tasks = draft_tasks(&draft.parsed, &draft.targets);
    let Some(position) = tasks.iter().position(|task| task.at == owner) else {
        return Vec::new();
    };
    let picker = Picker {
        draft,
        request,
        kind,
        owner: &tasks[position],
        refusal: draft
            .refusal(request.field.context, request.bob_dir)
            .map(str::to_string),
    };
    let previous =
        DraftTargetTable::build(draft.targets.clone()).previous_of(owner);
    let caret_query = request.field.query.starts_with('^');
    let query = request
        .field
        .query
        .strip_prefix('^')
        .unwrap_or(&request.field.query)
        .to_lowercase();
    let splices = request.allow_splices
        && !caret_query
        && capture_language::template::analyze_for_capture(
            request.raw_text,
            None,
        )
        .directive
        .is_none();

    let mut others: Vec<(usize, &DraftTask<'_>, DraftTaskRelation)> = tasks
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != position)
        .map(|(index, task)| {
            let relation = if previous == Some(task.at) {
                DraftTaskRelation::Previous
            } else if index < position {
                DraftTaskRelation::Above
            } else {
                DraftTaskRelation::Below
            };
            (index.abs_diff(position), task, relation)
        })
        .collect();
    others.sort_by_key(|(distance, _, relation)| {
        (
            match relation {
                DraftTaskRelation::Previous => 0,
                DraftTaskRelation::Above => 1,
                DraftTaskRelation::Below => 2,
            },
            *distance,
        )
    });
    others
        .into_iter()
        .filter(|(_, task, _)| matches_query(&query, task))
        .filter_map(|(_, task, relation)| picker.row(task, relation, splices))
        .collect()
}

pub(super) fn shell_rows(
    bob_dir: &Path,
    draft: &PickerDraft,
    raw_text: &str,
    cursor: usize,
    field: &CompletionField,
) -> Vec<DraftTaskCandidate> {
    rows(
        draft,
        &DraftRequest {
            bob_dir,
            raw_text,
            cursor,
            field,
            options: &EditorParseOptions::routing_off(),
            used_block_ids: None,
            allow_splices: false,
        },
    )
    .into_iter()
    .filter(|row| row.disabled_reason.is_none() && row.draft_edits.is_empty())
    .collect()
}

/// Why one set of edits does not link the owner to the intended task.
enum Refusal {
    /// The target did not take the suggested ID at this place.
    NotNamed,
    Because(String),
}

fn because(reason: &str) -> Refusal {
    Refusal::Because(reason.to_string())
}

struct Picker<'a> {
    draft: &'a PickerDraft,
    request: &'a DraftRequest<'a>,
    kind: PickerKind,
    owner: &'a DraftTask<'a>,
    /// Set when the owner can take no link of this kind at all.
    refusal: Option<String>,
}

impl Picker<'_> {
    fn row(
        &self,
        target: &DraftTask<'_>,
        relation: DraftTaskRelation,
        splices: bool,
    ) -> Option<DraftTaskCandidate> {
        let sigil = self.kind.sigil;
        let mut suggested = None;
        let token = match target.id {
            Some(id) => format!("{sigil}^{id}"),
            None if relation == DraftTaskRelation::Previous => {
                format!("{sigil}-")
            }
            None if splices && self.can_name(target) => {
                let id = self.suggested_id(target)?;
                let token = format!("{sigil}^{id}");
                suggested = Some(id);
                token
            }
            None => return None,
        };
        let reference = DraftEdit {
            start: self.request.field.replacement.0,
            end: self.request.field.replacement.1,
            replacement: token.clone(),
        };
        let choices: Vec<Vec<DraftEdit>> = match &suggested {
            None => vec![vec![reference]],
            Some(id) => self
                .naming_edits(target, id)
                .into_iter()
                .map(|naming| vec![naming, reference.clone()])
                .collect(),
        };
        let id = suggested.as_deref().or(target.id);
        let mut refused =
            self.refusal.clone().or_else(|| self.known_refusal(target));
        let mut accepted = None;
        if refused.is_none() {
            for edits in choices {
                match self.prove(target, &edits, &token, id) {
                    Ok(()) => {
                        accepted = Some(edits);
                        break;
                    }
                    Err(Refusal::NotNamed) => {}
                    Err(Refusal::Because(reason)) => {
                        refused = Some(reason);
                        break;
                    }
                }
            }
            if accepted.is_none() && refused.is_none() {
                refused = Some(UNNAMEABLE.to_string());
            }
        }
        // Two edits make a splice; a single one is just the replacement.
        let splice = accepted.filter(|edits| edits.len() > 1);
        Some(DraftTaskCandidate {
            replacement: if refused.is_some() {
                String::new()
            } else {
                token.clone()
            },
            task_ref: match target.at.sub_bullet {
                None => format!("draft:{}", target.at.item + 1),
                Some(row) => {
                    format!("draft:{}.{}", target.at.item + 1, row + 1)
                }
            },
            group: "in_draft",
            requires_block_id: false,
            in_draft: DraftTaskPosition {
                item: target.at.item + 1,
                relation,
            },
            text: target.text.to_string(),
            route: target.route.map(str::to_string),
            disabled_reason: refused,
            final_cursor: splice.as_deref().map(|edits| {
                shifted(edits, self.request.field.replacement.0) + token.len()
            }),
            action_summary: splice
                .as_ref()
                .and(suggested.as_deref())
                .map(|id| self.action_summary(target, &token, id)),
            draft_edits: splice.unwrap_or_default(),
        })
    }

    fn action_summary(
        &self,
        target: &DraftTask<'_>,
        token: &str,
        id: &str,
    ) -> String {
        let named = if target.at.is_row() {
            let title = capture_language::draft_refs::short_title(target.text);
            format!("“{title}”")
        } else {
            format!("item {}", target.at.item + 1)
        };
        format!("Inserts {token} and names {named} ^{id}")
    }

    /// What rules the target out before any edit is tried.
    fn known_refusal(&self, target: &DraftTask<'_>) -> Option<String> {
        let owner = self.owner.at;
        let item = &self.draft.parsed.items[owner.item];
        if links(item, owner, self.kind.context)
            .any(|link| link.target == Some(target.at))
        {
            return Some(
                match self.kind.context {
                    CompletionContext::TaskDependency => {
                        "already added as a prerequisite"
                    }
                    CompletionContext::BlockedTask => {
                        "already added as a dependent"
                    }
                    _ => "already linked",
                }
                .to_string(),
            );
        }
        let row = target.at.sub_bullet?;
        let bullet = &self.draft.parsed.items[target.at.item].sub_bullets[row];
        (self.kind.context == CompletionContext::BlockedTask
            && starts_closed(bullet, self.request.bob_dir))
        .then(|| CLOSED_TARGET.to_string())
    }

    fn can_name(&self, target: &DraftTask<'_>) -> bool {
        match target.mode {
            None => true,
            // An item that already has an ID, or selects an existing task,
            // cannot take a new one.
            Some(mode) => {
                matches!(mode, EditorMode::Task | EditorMode::PomodoroTask)
                    && self.draft.parsed.items[target.at.item]
                        .block_id
                        .is_none()
            }
        }
    }

    /// The places the target's own line can take ` ^id`, best first.
    fn naming_edits(&self, target: &DraftTask<'_>, id: &str) -> Vec<DraftEdit> {
        let insert = |at: usize, replacement: String| DraftEdit {
            start: at,
            end: at,
            replacement,
        };
        let line_end = line_end(self.request.raw_text, target.start);
        let mut places = vec![line_end];
        if let Some(title_end) = target.title_end.filter(|at| *at < line_end) {
            // A project bullet's markers may include its seal, so its ID
            // stays ahead of them. Elsewhere only a `%sase:` payload, which
            // runs to the end of the line, needs that.
            places.insert(usize::from(!target.at.is_row()), title_end);
        }
        let mut edits: Vec<DraftEdit> = places
            .into_iter()
            .map(|at| insert(at, format!(" ^{id}")))
            .collect();
        if !target.at.is_row() {
            // `Call bank @home` takes its ID on the route: `@home^call-bank`.
            edits.extend(
                self.draft.parsed.items[target.at.item]
                    .local_destination_markers
                    .iter()
                    .filter(|marker| marker.block_id.is_none())
                    .map(|marker| insert(marker.end, format!("^{id}"))),
            );
        }
        edits
    }

    /// Apply `edits`, parse the result, and check that the owner's new
    /// modifier names exactly `target` and that nothing else changed.
    fn prove(
        &self,
        target: &DraftTask<'_>,
        edits: &[DraftEdit],
        token: &str,
        id: Option<&str>,
    ) -> Result<(), Refusal> {
        let before = &self.draft.parsed;
        let changed = apply_edits(self.request.raw_text, edits)
            .ok_or_else(|| because("the draft edit does not fit the draft"))?;
        let after = capture_language::parse_for_editor_with(
            &changed,
            self.request.options,
        );
        if after.items.len() != before.items.len() {
            return Err(because("the draft edit changed task item boundaries"));
        }
        let targets = capture_language::editor_draft_targets(
            &changed,
            &after.items,
            self.request.options,
        );
        let tasks = draft_tasks(&after, &targets);
        let kept = |task: &DraftTask<'_>| {
            tasks.iter().find(|found| {
                found.at == task.at
                    && found.start == shifted(edits, task.start)
                    && found.text == task.text
                    && found.route == task.route
            })
        };
        let named = kept(target)
            .filter(|found| found.mode == target.mode)
            .is_some_and(|found| found.id == id);
        if !named && edits.len() > 1 {
            return Err(Refusal::NotNamed);
        }
        if !named || kept(self.owner).is_none() {
            return Err(because(
                "the draft edit did not preserve the task identities",
            ));
        }
        if let Some(reason) = new_error(before, &after, edits) {
            return Err(Refusal::Because(reason));
        }
        let start = shifted(edits, self.request.field.replacement.0);
        let linked = links(
            &after.items[self.owner.at.item],
            self.owner.at,
            self.kind.context,
        )
        .any(|link| {
            link.start == start
                && link.raw.starts_with(token)
                && link.target == Some(target.at)
        });
        if linked {
            Ok(())
        } else {
            Err(because(
                "the inserted reference did not resolve to the target task",
            ))
        }
    }

    /// An ID for an unnamed task that no other task has and no reference
    /// already means.
    fn suggested_id(&self, target: &DraftTask<'_>) -> Option<String> {
        let note = target.route.unwrap_or_else(|| capture::inbox_route());
        let mut used = HashSet::from(["prj".to_string()]);
        let mut take_note = |route: &str| {
            let ids = self
                .request
                .used_block_ids
                .and_then(|ids| ids.get(&capture::route_label(route)));
            used.extend(ids.into_iter().flatten().cloned());
        };
        take_note(note);
        // A moved task brings the IDs inside its block along.
        for (item, target) in
            self.draft.parsed.items.iter().zip(&self.draft.targets)
        {
            let moves = item.sub_bullets.iter().any(|row| {
                row.move_task.is_some() || row.move_choice.is_some()
            });
            if let Some(parent) = target.route.as_deref()
                && moves
                && target.project.as_ref().is_some_and(|project| {
                    project.note.as_deref() == Some(note)
                })
            {
                take_note(parent);
            }
        }
        for item in &self.draft.parsed.items {
            used.extend(item.block_id.clone());
            used.extend(
                item.dependency_target
                    .as_ref()
                    .and_then(|target| target.block_id.clone()),
            );
            for row in &item.sub_bullets {
                used.extend(row.task_id.iter().map(|id| id.block_id.clone()));
                used.extend(
                    row.move_task
                        .iter()
                        .filter_map(|moved| moved.block_id.clone()),
                );
            }
            let refs = item
                .dependencies
                .iter()
                .chain(&item.blocked_tasks)
                .map(|entry| &entry.draft_ref)
                .chain(item.relations.iter().map(|entry| &entry.draft_ref));
            used.extend(refs.filter_map(|found| match found {
                Some(DraftRef::Anchor { block_id }) => Some(block_id.clone()),
                _ => None,
            }));
        }
        let used = used.iter().map(String::as_str).collect();
        capture_block_ids::suggest_ids_with_used(target.text, '^', &used)
            .into_iter()
            .next()
    }
}

/// One modifier of a picker's family, as its owner typed it.
struct Link<'a> {
    start: usize,
    raw: &'a str,
    target: Option<DraftOccurrence>,
}

/// The modifiers `owner` holds in the family `context` completes. A sibling
/// row's modifiers belong to another task and are left out.
fn links(
    item: &EditorItemParse,
    owner: DraftOccurrence,
    context: CompletionContext,
) -> impl Iterator<Item = Link<'_>> {
    let dependencies = match context {
        CompletionContext::TaskDependency => item.dependencies.as_slice(),
        CompletionContext::BlockedTask => item.blocked_tasks.as_slice(),
        _ => &[],
    };
    let direction = match context {
        CompletionContext::RelationTo => Some(RelationDirection::To),
        CompletionContext::RelationFrom => Some(RelationDirection::From),
        _ => None,
    };
    dependencies
        .iter()
        .map(|entry| {
            (
                entry.owner,
                entry.start,
                &entry.raw,
                &entry.draft_resolution,
            )
        })
        .chain(
            item.relations
                .iter()
                .filter(move |entry| Some(entry.direction) == direction)
                .map(|entry| {
                    (
                        entry.owner,
                        entry.start,
                        &entry.raw,
                        &entry.draft_resolution,
                    )
                }),
        )
        .filter(move |(owned, ..)| owned.occurrence(owner.item) == Some(owner))
        .map(|(_, start, raw, resolution)| Link {
            start,
            raw,
            target: resolution.as_ref().map(|found| found.target()),
        })
}

/// The first error `edits` introduced, as a reason for the row. An error the
/// draft already had keeps its code and place, though its wording may change
/// with the IDs around it.
fn new_error(
    before: &EditorParse,
    after: &EditorParse,
    edits: &[DraftEdit],
) -> Option<String> {
    fn errors(parsed: &EditorParse) -> impl Iterator<Item = &Diagnostic> {
        parsed
            .items
            .iter()
            .flat_map(|item| &item.diagnostics)
            .filter(|found| found.severity == Severity::Error)
    }
    let known: HashSet<_> = errors(before)
        .map(|found| {
            (
                found.code,
                found.range.map(|(start, _)| shifted(edits, start)),
            )
        })
        .collect();
    errors(after)
        .find(|found| {
            let start = found.range.map(|(start, _)| start);
            !known.contains(&(found.code, start))
        })
        .map(|found| match found.code {
            "local_dependency_cycle" | "local_ref_self" => CYCLE.to_string(),
            _ => found.message.clone(),
        })
}

fn matches_query(query: &str, task: &DraftTask<'_>) -> bool {
    query.is_empty()
        || task.text.to_lowercase().contains(query)
        || task.id.is_some_and(|id| id.to_lowercase().contains(query))
}

/// Where `offset` of the draft lands once `edits` are applied. Text at an
/// edit's own start stays put.
fn shifted(edits: &[DraftEdit], offset: usize) -> usize {
    edits.iter().filter(|edit| edit.start < offset).fold(
        offset,
        |offset, edit| {
            offset + edit.replacement.len() - (edit.end - edit.start)
        },
    )
}

fn apply_edits(raw_text: &str, edits: &[DraftEdit]) -> Option<String> {
    let mut ordered: Vec<&DraftEdit> = edits.iter().collect();
    ordered.sort_by_key(|edit| edit.start);
    let mut changed = String::with_capacity(raw_text.len() + 32);
    let mut copied = 0;
    for edit in ordered {
        changed.push_str(raw_text.get(copied..edit.start)?);
        changed.push_str(&edit.replacement);
        copied = edit.end;
    }
    changed.push_str(raw_text.get(copied..)?);
    Some(changed)
}

/// End of the physical line that holds `start`, before its line ending.
fn line_end(raw_text: &str, start: usize) -> usize {
    let rest = raw_text.get(start..).unwrap_or_default();
    let line = rest.split('\n').next().unwrap_or_default();
    start + line.strip_suffix('\r').unwrap_or(line).len()
}

/// Turn every task row off, because the line under the cursor can own no
/// relationship of this kind.
pub(super) fn disable_all(candidates: &mut Candidates, reason: &str) {
    fn refuse(
        replacement: &mut String,
        disabled_reason: &mut Option<String>,
        reason: &str,
    ) {
        replacement.clear();
        *disabled_reason = Some(reason.to_string());
    }
    let dependency = |row: &mut DependencyCandidate| {
        refuse(&mut row.replacement, &mut row.disabled_reason, reason);
    };
    let blocked = |row: &mut BlockedTaskCandidate| {
        refuse(&mut row.replacement, &mut row.disabled_reason, reason);
    };
    let related = |row: &mut RelationCandidate| {
        refuse(&mut row.replacement, &mut row.disabled_reason, reason);
    };
    match candidates {
        Candidates::Dependency(rows) => rows.iter_mut().for_each(dependency),
        Candidates::BlockedTask(rows) => rows.iter_mut().for_each(blocked),
        Candidates::Relation(rows) => rows.iter_mut().for_each(related),
        Candidates::DraftAware(rows) => {
            for row in rows {
                match row {
                    // Draft rows already carry their own reason.
                    DraftAwareCandidate::Draft(_) => {}
                    DraftAwareCandidate::Dependency(row) => dependency(row),
                    DraftAwareCandidate::BlockedTask(row) => blocked(row),
                    DraftAwareCandidate::Relation(row) => related(row),
                }
            }
        }
        _ => {}
    }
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
