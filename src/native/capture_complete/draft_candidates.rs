//! Completion rows for tasks in the current, unsaved capture draft.
//!
//! Rows name the same occurrences the draft graph resolves: top-level items
//! and the first-level task bullets of a new project. Every enabled row has
//! been proven by applying its edits and parsing the draft again.
//!
//! Two kinds of pick share the rows, their order, and the edits that name an
//! unnamed task: a relationship modifier (`&^id`), and a plain block link for
//! `((`, whose address [`links`] works out.

use std::{collections::HashSet, path::Path};

mod links;

use links::Address;
pub(super) use links::LinkScope;

use super::{
    model::{
        BlockedTaskCandidate, Candidates, DependencyCandidate,
        DraftAwareCandidate, DraftEdit, DraftTaskCandidate, DraftTaskPosition,
        DraftTaskRelation, RelationCandidate,
    },
    relationship_owner::{starts_closed, PickerDraft},
};
use crate::native::{
    block_links::LiveProse,
    capture, capture_block_ids,
    capture_dependency_tasks::DependencyTaskResult,
    capture_language::{
        self,
        draft_refs::{
            DraftItemTarget, DraftOccurrence, DraftRef, DraftTargetTable,
        },
        sase_block::mask_sase_blocks_in_raw,
        split_leading_checkbox, CompletionContext, CompletionField, Diagnostic,
        EditorItemParse, EditorMode, EditorParse, EditorParseOptions,
        RelationDirection, Severity, SpanKind,
    },
    capture_links,
};

const CYCLE: &str = "would create a dependency cycle";
const CLOSED_TARGET: &str = "a completed task cannot be blocked";
const UNNAMEABLE: &str =
    "that task has no ID and Bob cannot add one here; give it an ID first";
const NO_ID_IN_TITLE: &str =
    "Bob found no ID in that title; give the task an ID first";
const TEMPLATE_TASK: &str =
    "a template makes this task once per row, so no one link can name it";
const NOT_PROSE: &str = "a link inside a comment or math does not work";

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

/// Which draft tasks a picker can reach.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// What `-` and `^id` resolve to, existing tasks that items select
    /// included.
    Modifiers,
    /// Tasks this capture creates. The vault rows list the existing ones.
    Links,
}

/// What one draft picker request reads.
#[derive(Clone, Copy)]
pub(super) struct DraftRequest<'a> {
    pub(super) bob_dir: &'a Path,
    pub(super) raw_text: &'a str,
    pub(super) cursor: usize,
    pub(super) field: &'a CompletionField,
    pub(super) options: &'a EditorParseOptions<'a>,
    /// The vault discovery the same picker made, for the block IDs by note.
    /// Absent for `&^` queries, which deliberately do no vault discovery.
    pub(super) inventory: Option<&'a DependencyTaskResult>,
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

impl DraftTask<'_> {
    /// The vault-relative note the task is written to.
    fn note(&self) -> String {
        capture::route_label(self.route.unwrap_or_else(|| {
            // An unrouted task goes to the inbox.
            capture::inbox_route()
        }))
    }
}

/// The tasks a picker can reach, in draft order.
fn draft_tasks<'a>(
    parsed: &'a EditorParse,
    targets: &'a [DraftItemTarget],
    reach: Reach,
) -> Vec<DraftTask<'a>> {
    let mut tasks = Vec::new();
    for (item, target) in parsed.items.iter().zip(targets) {
        let text = item_text(item, target)
            .filter(|_| reach == Reach::Modifiers || is_created(item, target));
        if let Some(text) = text {
            // A project's own task is `^prj` in the note it creates. A
            // modifier reaches it by position and files it by its parent.
            let (route, id) = match &target.project {
                Some(project) if reach == Reach::Links => {
                    (project.note.as_deref(), Some("prj"))
                }
                _ => (item.route.as_deref(), target.explicit_id.as_deref()),
            };
            tasks.push(DraftTask {
                at: DraftOccurrence::item(item.index),
                mode: Some(item.mode),
                text,
                route,
                id,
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

/// Whether an item's own task is one this capture creates.
fn is_created(item: &EditorItemParse, target: &DraftItemTarget) -> bool {
    matches!(
        item.mode,
        EditorMode::Task
            | EditorMode::PomodoroTask
            | EditorMode::ProjectNote
            | EditorMode::PomodoroProjectNote
    ) && !target.multi_target
        && item.pomodoro_close.is_none()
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
    let tasks = draft_tasks(&draft.parsed, &draft.targets, Reach::Modifiers);
    let Some(position) = tasks.iter().position(|task| task.at == owner) else {
        return Vec::new();
    };
    let picker = Picker {
        draft,
        request,
        aim: Aim::Modifier {
            kind,
            owner: &tasks[position],
            refusal: draft
                .refusal(request.field.context, request.bob_dir)
                .map(str::to_string),
        },
    };
    let caret_query = request.field.query.starts_with('^');
    let splices = !caret_query && request.can_splice();
    picker.rows(&tasks, position, Some(owner), splices)
}

/// Build the draft rows of a `((` picker. A link needs no owner, so these
/// open anywhere the token does.
pub(super) fn link_rows(
    draft: &PickerDraft,
    request: &DraftRequest<'_>,
    scope: &LinkScope<'_>,
    open_only: bool,
) -> Vec<DraftTaskCandidate> {
    let mut tasks = draft_tasks(&draft.parsed, &draft.targets, Reach::Links);
    tasks.retain(|task| !open_only || scope.is_open(task, &draft.parsed));
    let current = draft.task_at(request.raw_text, request.cursor);
    let position = tasks
        .iter()
        .position(|task| Some(task.at) == current)
        .unwrap_or_else(|| {
            tasks.partition_point(|task| task.start <= request.cursor)
        });
    let picker = Picker {
        draft,
        request,
        aim: Aim::Link(scope),
    };
    picker.rows(&tasks, position, current, request.can_splice())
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
            inventory: None,
            allow_splices: false,
        },
    )
    .into_iter()
    .filter(|row| row.disabled_reason.is_none() && row.draft_edits.is_empty())
    .collect()
}

impl DraftRequest<'_> {
    /// Whether rows may name a task as well. An unexpanded `%t` template
    /// repeats its lines, so an ID added there would not stay unique. The
    /// caller says so when it has already masked the directive.
    fn can_splice(&self) -> bool {
        self.allow_splices
            && capture_language::template::analyze_for_capture(
                self.raw_text,
                None,
            )
            .directive
            .is_none()
    }
}

/// Why one set of edits does not reach the intended task.
enum Refusal {
    /// The target did not take the suggested ID at this place.
    NotNamed,
    Because(String),
}

fn because(reason: &str) -> Refusal {
    Refusal::Because(reason.to_string())
}

/// What a pick inserts at the cursor.
enum Aim<'a> {
    /// A relationship modifier of one task.
    Modifier {
        kind: PickerKind,
        owner: &'a DraftTask<'a>,
        /// Set when the owner can take no link of this kind at all.
        refusal: Option<String>,
    },
    /// A plain block link in the text around the cursor.
    Link(&'a LinkScope<'a>),
}

/// The text that would reach one target.
struct Reference {
    token: String,
    /// The ID the pick also gives an unnamed target.
    suggested: Option<String>,
    /// Where a link points. `None` for a modifier.
    address: Option<Address>,
}

/// The draft with one row's edits applied.
struct Edited {
    text: String,
    parsed: EditorParse,
    targets: Vec<DraftItemTarget>,
}

struct Picker<'a> {
    draft: &'a PickerDraft,
    request: &'a DraftRequest<'a>,
    aim: Aim<'a>,
}

impl Picker<'_> {
    /// A row for each task but `current`: the previous one, then earlier ones
    /// from the nearest up, then later ones. `position` is where `current`
    /// stands in `tasks`, or would.
    fn rows(
        &self,
        tasks: &[DraftTask<'_>],
        position: usize,
        current: Option<DraftOccurrence>,
        splices: bool,
    ) -> Vec<DraftTaskCandidate> {
        let previous = current.and_then(|current| {
            DraftTargetTable::build(self.draft.targets.clone())
                .previous_of(current)
        });
        let query = &self.request.field.query;
        let query = query.strip_prefix('^').unwrap_or(query).to_lowercase();
        let mut others: Vec<(usize, &DraftTask<'_>, DraftTaskRelation)> = tasks
            .iter()
            .enumerate()
            .filter(|(_, task)| Some(task.at) != current)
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
            .filter_map(|(_, task, relation)| self.row(task, relation, splices))
            .collect()
    }

    /// The modifier that names `target`, or `None` when no spelling can.
    fn modifier(
        &self,
        kind: PickerKind,
        target: &DraftTask<'_>,
        relation: DraftTaskRelation,
        splices: bool,
    ) -> Option<Reference> {
        let sigil = kind.sigil;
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
        Some(Reference {
            token,
            suggested,
            address: None,
        })
    }

    /// The block link that opens `target`, or why there is none.
    fn link(
        &self,
        scope: &LinkScope<'_>,
        target: &DraftTask<'_>,
        splices: bool,
    ) -> Result<Reference, String> {
        if !splices {
            return Err(TEMPLATE_TASK.to_string());
        }
        let suggested = match target.id {
            Some(_) => None,
            None if !self.can_name(target) => {
                return Err(UNNAMEABLE.to_string());
            }
            None => Some(
                self.suggested_id(target)
                    .ok_or_else(|| NO_ID_IN_TITLE.to_string())?,
            ),
        };
        let id = suggested.as_deref().or(target.id).unwrap_or_default();
        let address = scope.address(target, id)?;
        Ok(Reference {
            token: address.link(),
            suggested,
            address: Some(address),
        })
    }

    fn row(
        &self,
        target: &DraftTask<'_>,
        relation: DraftTaskRelation,
        splices: bool,
    ) -> Option<DraftTaskCandidate> {
        let mut refused = None;
        let reference = match &self.aim {
            Aim::Modifier { kind, refusal, .. } => {
                let reference =
                    self.modifier(*kind, target, relation, splices)?;
                refused =
                    refusal.clone().or_else(|| self.known_refusal(target));
                reference
            }
            Aim::Link(scope) => match self.link(scope, target, splices) {
                Ok(reference) => reference,
                Err(reason) => {
                    refused = Some(reason);
                    Reference {
                        token: String::new(),
                        suggested: None,
                        address: None,
                    }
                }
            },
        };
        let Reference {
            token,
            suggested,
            address,
        } = reference;
        let insertion = DraftEdit {
            start: self.request.field.replacement.0,
            end: self.request.field.replacement.1,
            replacement: token.clone(),
        };
        let choices: Vec<Vec<DraftEdit>> = match &suggested {
            None => vec![vec![insertion]],
            Some(id) => self
                .naming_edits(target, id)
                .into_iter()
                .map(|naming| vec![naming, insertion.clone()])
                .collect(),
        };
        let id = suggested.as_deref().or(target.id);
        let mut accepted = None;
        if refused.is_none() {
            for edits in choices {
                match self.prove(target, &edits, &token, id, address.as_ref()) {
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
        let link = match &self.aim {
            Aim::Modifier { .. } => None,
            Aim::Link(scope) => Some(scope),
        };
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
            link_target: link.and_then(|scope| match address {
                Some(address) => Some(address.target),
                // A template's note is masked, so it has no real name yet.
                None if splices => scope.shown_target(target),
                None => None,
            }),
            block_id: link.and(target.id).map(str::to_string),
            block_id_suggestions: link
                .and(splice.as_ref())
                .and(suggested.clone())
                .into_iter()
                .collect(),
            cursor_after: (link.is_some()
                && splice.is_none()
                && refused.is_none())
            .then(|| self.request.field.replacement.0 + token.len()),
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

    /// What rules a modifier's target out before any edit is tried.
    fn known_refusal(&self, target: &DraftTask<'_>) -> Option<String> {
        let Aim::Modifier { kind, owner, .. } = &self.aim else {
            return None;
        };
        let owner = owner.at;
        let item = &self.draft.parsed.items[owner.item];
        if modifiers(item, owner, kind.context)
            .any(|link| link.target == Some(target.at))
        {
            return Some(
                match kind.context {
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
        (kind.context == CompletionContext::BlockedTask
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

    /// Apply `edits`, parse the result, and check that the inserted token
    /// reaches exactly `target` and that nothing else changed.
    fn prove(
        &self,
        target: &DraftTask<'_>,
        edits: &[DraftEdit],
        token: &str,
        id: Option<&str>,
        address: Option<&Address>,
    ) -> Result<(), Refusal> {
        let before = &self.draft.parsed;
        let text = apply_edits(self.request.raw_text, edits)
            .ok_or_else(|| because("the draft edit does not fit the draft"))?;
        let parsed = capture_language::parse_for_editor_with(
            &text,
            self.request.options,
        );
        if parsed.items.len() != before.items.len() {
            return Err(because("the draft edit changed task item boundaries"));
        }
        let targets = capture_language::editor_draft_targets(
            &text,
            &parsed.items,
            self.request.options,
        );
        let after = Edited {
            text,
            parsed,
            targets,
        };
        let reach = match self.aim {
            Aim::Modifier { .. } => Reach::Modifiers,
            Aim::Link(_) => Reach::Links,
        };
        let tasks = draft_tasks(&after.parsed, &after.targets, reach);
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
        let caret_kept = match &self.aim {
            Aim::Modifier { owner, .. } => kept(owner).is_some(),
            Aim::Link(_) => self.only_link_changed(&after, target, edits),
        };
        if !named || !caret_kept {
            return Err(because(
                "the draft edit did not preserve the task identities",
            ));
        }
        if let Some(reason) = new_error(before, &after.parsed, edits, reach) {
            return Err(Refusal::Because(reason));
        }
        let start = shifted(edits, self.request.field.replacement.0);
        match (&self.aim, address) {
            (Aim::Modifier { kind, owner, .. }, _) => {
                resolves_to(&after, owner.at, *kind, start, token, target.at)
            }
            (Aim::Link(scope), Some(address)) => {
                let visible = mask_sase_blocks_in_raw(&after.text);
                let end = start + token.len();
                if !capture_links::is_block_link_at(&visible, start, end) {
                    return Err(because("a link cannot go here"));
                }
                if !LiveProse::read(&visible).holds(start) {
                    return Err(because(NOT_PROSE));
                }
                scope
                    .unclaimed(
                        target,
                        address,
                        &after.parsed,
                        &after.targets,
                        &tasks,
                    )
                    .map_err(Refusal::Because)
            }
            (Aim::Link(_), None) => Err(because(UNNAMEABLE)),
        }
    }

    /// Whether every item kept its kind, its destination, and its markers,
    /// apart from the line that names `target`.
    fn only_link_changed(
        &self,
        after: &Edited,
        target: &DraftTask<'_>,
        edits: &[DraftEdit],
    ) -> bool {
        let naming = edits.len() > 1;
        let (from, to) = self.request.field.replacement;
        let start = shifted(edits, from);
        let target_start = shifted(edits, target.start);
        // The token, its replacement, and a renamed line may differ.
        let mut free = vec![(from, to)];
        let mut free_after = vec![(start, shifted(edits, to))];
        if naming {
            let line = |text, start| (start, line_end(text, start));
            free.push(line(self.request.raw_text, target.start));
            free_after.push(line(&after.text, target_start));
        }
        self.draft.parsed.items.iter().zip(&after.parsed.items).all(
            |(old, new)| {
                let renamed = naming
                    && !target.at.is_row()
                    && old.index == target.at.item;
                old.mode == new.mode
                    && old.route == new.route
                    && old.section == new.section
                    && old.needs == new.needs
                    && (renamed || old.block_id == new.block_id)
                    && old.sub_bullets.len() == new.sub_bullets.len()
                    && markers(old, &free)
                        .map(|(kind, start, end)| {
                            (kind, shifted(edits, start), shifted(edits, end))
                        })
                        .eq(markers(new, &free_after))
            },
        )
    }

    /// An ID for an unnamed task that no other task has and no reference
    /// already means.
    fn suggested_id(&self, target: &DraftTask<'_>) -> Option<String> {
        let note = target.route.unwrap_or_else(|| capture::inbox_route());
        let mut used = HashSet::from(["prj".to_string()]);
        if let Aim::Link(scope) = &self.aim {
            used.extend(scope.avoided(&target.note(), &self.draft.parsed));
        }
        let mut take_note = |route: &str| {
            let Some(inventory) = self.request.inventory else {
                return;
            };
            let note = capture::route_label(route);
            let own = inventory.used_block_ids.get(&note);
            used.extend(own.into_iter().flatten().cloned());
            let partner = inventory
                .partners
                .get(&note)
                .and_then(|partner| inventory.used_block_ids.get(partner));
            used.extend(
                partner
                    .into_iter()
                    .flatten()
                    .map(|id| id.to_ascii_lowercase()),
            );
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
        if let Aim::Link(_) = &self.aim {
            // A link ignores case, and every suggestion is lowercase.
            used = used.iter().map(|id| id.to_ascii_lowercase()).collect();
        }
        let used = used.iter().map(String::as_str).collect();
        capture_block_ids::suggest_ids_with_used(target.text, '^', &used)
            .into_iter()
            .next()
    }
}

/// Check that the modifier `owner` holds at `start` names `target`.
fn resolves_to(
    after: &Edited,
    owner: DraftOccurrence,
    kind: PickerKind,
    start: usize,
    token: &str,
    target: DraftOccurrence,
) -> Result<(), Refusal> {
    let item = &after.parsed.items[owner.item];
    modifiers(item, owner, kind.context)
        .any(|found| {
            found.start == start
                && found.raw.starts_with(token)
                && found.target == Some(target)
        })
        .then_some(())
        .ok_or_else(|| {
            because("the inserted reference did not resolve to the target task")
        })
}

/// The marker spans of an item that lie outside every `free` range.
fn markers<'a>(
    item: &'a EditorItemParse,
    free: &'a [(usize, usize)],
) -> impl Iterator<Item = (SpanKind, usize, usize)> + 'a {
    item.spans
        .iter()
        .filter(|span| {
            !free
                .iter()
                .any(|(start, end)| span.start < *end && *start < span.end)
        })
        .map(|span| (span.kind, span.start, span.end))
}

/// One modifier of a picker's family, as its owner typed it.
struct Modifier<'a> {
    start: usize,
    raw: &'a str,
    target: Option<DraftOccurrence>,
}

/// The modifiers `owner` holds in the family `context` completes. A sibling
/// row's modifiers belong to another task and are left out.
fn modifiers(
    item: &EditorItemParse,
    owner: DraftOccurrence,
    context: CompletionContext,
) -> impl Iterator<Item = Modifier<'_>> {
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
        .map(|(_, start, raw, resolution)| Modifier {
            start,
            raw,
            target: resolution.as_ref().map(|found| found.target()),
        })
}

/// The first error `edits` introduced, as a reason for the row. An error the
/// draft already had keeps its code and place, though its wording may change
/// with the IDs around it. A link is part of the text, so it also answers for
/// the errors of the draft as a whole.
fn new_error(
    before: &EditorParse,
    after: &EditorParse,
    edits: &[DraftEdit],
    reach: Reach,
) -> Option<String> {
    let errors = |parsed: &'_ EditorParse| -> Vec<Diagnostic> {
        let whole = parsed.diagnostics.iter().filter(|_| reach == Reach::Links);
        parsed
            .items
            .iter()
            .flat_map(|item| &item.diagnostics)
            .chain(whole)
            .filter(|found| found.severity == Severity::Error)
            .cloned()
            .collect()
    };
    let known: HashSet<_> = errors(before)
        .into_iter()
        .map(|found| {
            (
                found.code,
                found.range.map(|(start, _)| shifted(edits, start)),
            )
        })
        .collect();
    errors(after)
        .into_iter()
        .find(|found| {
            let start = found.range.map(|(start, _)| start);
            !known.contains(&(found.code, start))
        })
        .map(|found| match found.code {
            "local_dependency_cycle" | "local_ref_self" => CYCLE.to_string(),
            _ => found.message,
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
                    // A link needs no owner, so nothing here turns it off.
                    DraftAwareCandidate::WikilinkTask(_) => {}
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
        Candidates::WikilinkTask(items) => {
            rows.extend(
                items.into_iter().map(DraftAwareCandidate::WikilinkTask),
            );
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
