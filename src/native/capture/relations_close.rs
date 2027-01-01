//! Shared closing-edge collection for capture cancel and complete
//! labels (`docs/task-relations.md` §§17–18): Added/Relabeled edges,
//! ordered grouping by resolved source identity, and source-action
//! conflict analysis. Cancel and complete still run their own writers.

use std::collections::{btree_map::Entry, BTreeSet};
use std::path::Path;

use super::block_diff::forward_line_marks;
use super::relations_merge::plan_relation_merges;
use super::*;
use crate::native::{
    agents::{links::configured_folder, requests::End},
    capture_active_tasks,
    capture_language::ParsedDependency,
    config::relations::CloseEffect,
    relation_labels::relation_label_key,
    task_complete::relation_successors::{
        copy::{self, ReleaseState},
        RelationAgents,
    },
    task_dependencies,
    task_merge::MergeLineOrigin,
    walks::agents::AgentNotes,
};

/// One closing-label edge that names a configured cancel or complete
/// label on an Added or Relabeled relation, in typed order.
#[derive(Clone)]
pub(super) struct ClosingEdge {
    pub(super) update_index: usize,
    pub(super) typed_index: usize,
    pub(super) label: String,
    pub(super) effect: CloseEffect,
}

/// Every relationship modifier one task types, with the kind of the item
/// it is typed in. Label effects read the `&` and `*` beside a relation to
/// find conflicts.
#[derive(Clone, Copy)]
pub(super) struct TypedModifiers<'a> {
    pub(super) kind: &'a CaptureKind,
    pub(super) dependencies: &'a [ParsedDependency],
    pub(super) blocked_tasks: &'a [ParsedDependency],
    pub(super) relations: &'a [ParsedRelation],
}

impl<'a> From<&'a ParsedCaptureText> for TypedModifiers<'a> {
    fn from(parsed: &'a ParsedCaptureText) -> Self {
        Self {
            kind: &parsed.kind,
            dependencies: &parsed.dependencies,
            blocked_tasks: &parsed.blocked_tasks,
            relations: &parsed.relations,
        }
    }
}

/// How the task that types a relation takes part in the capture.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RelationOwnerKind {
    /// The task this item is about to report as its own.
    New,
    /// A new task that is already staged, and reported beside its item: a
    /// new project's row, or the owner of a forward reference.
    Staged,
    /// A task that was there before the capture.
    Existing,
}

/// Nested completions, tracking refs, and day-file effects produced by
/// one item's closing-label commits.
#[derive(Debug, Default)]
pub(super) struct RelationCloseReports {
    pub(super) cancels: Vec<RelationCancelJson>,
    pub(super) completes: Vec<RelationCompleteJson>,
    pub(super) merges: Vec<crate::native::task_merge::MergeRecord>,
    pub(super) merge_offer_rows: Vec<TaskCompleteUnblockedJson>,
    pub(super) merge_line_origins: Vec<MergeLineOrigin>,
    pub(super) pomodoro_refs: Vec<PomodoroBlockRef>,
    pub(super) task_block_refs: Vec<TaskBlockRef>,
    pub(super) day_file: Option<String>,
    pub(super) req_owners:
        Vec<crate::native::task_complete::req_close::ReqCloseOwner>,
}

/// Collect Added/Relabeled edges whose label is in the effective list
/// for `effect`. Unchanged edges, unconfigured keys, and labels dropped
/// by the both-lists rule never appear.
pub(super) fn collect_closing_edges(
    updates: &[RelationUpdateJson],
    configured_keys: &[String],
    effect: CloseEffect,
) -> Vec<ClosingEdge> {
    let mut edges = Vec::new();
    for (update_index, update) in updates.iter().enumerate() {
        if !matches!(
            update.action,
            RelationAction::Added | RelationAction::Relabeled
        ) {
            continue;
        }
        let Some(label) = update.label.clone() else {
            continue;
        };
        if !configured_keys
            .iter()
            .any(|key| *key == relation_label_key(&label))
        {
            continue;
        }
        edges.push(ClosingEdge {
            update_index,
            typed_index: update_index,
            label,
            effect,
        });
    }
    edges
}

/// Group closing edges by resolved source identity, preserving authored
/// order of first appearance and of edges inside each group.
pub(super) fn group_closing_edges(
    updates: &[RelationUpdateJson],
    edges: Vec<ClosingEdge>,
) -> Vec<Vec<ClosingEdge>> {
    let mut groups: Vec<Vec<ClosingEdge>> = Vec::new();
    for edge in edges {
        let key = source_identity(&updates[edge.update_index]);
        match groups.iter_mut().find(|group| {
            source_identity(&updates[group[0].update_index]) == key
        }) {
            Some(group) => group.push(edge),
            None => groups.push(vec![edge]),
        }
    }
    groups
}

/// One closing-label source, by staged identity: same note and block
/// ID when the source has one, falling back to the staged line only for
/// an actually idless source. Mirror staging can shift the line of a
/// stable block within one item, so the line must not split one source.
pub(super) fn source_identity(update: &RelationUpdateJson) -> (String, String) {
    source_registry_key(update)
}

/// The target text behind one triggering label within its own source
/// group: the first group edge carrying that label names it. Scoping to
/// the group keeps mixed-direction items with the same label on both
/// edges from attributing one source's warning to the other's target.
pub(super) fn group_target_for_label<'a>(
    updates: &'a [RelationUpdateJson],
    group: &[ClosingEdge],
    label: &str,
) -> Option<&'a str> {
    group
        .iter()
        .find(|edge| updates[edge.update_index].label.as_deref() == Some(label))
        .map(|edge| updates[edge.update_index].target.text.as_str())
}

/// Draft-wide identity for opposite-effect tracking: resolved note path
/// and block id, falling back to the source line when no id exists.
pub(super) fn source_registry_key(
    update: &RelationUpdateJson,
) -> (String, String) {
    let block = if update.source.block_id.is_empty() {
        format!("line:{}", update.source.line)
    } else {
        update.source.block_id.clone()
    };
    (update.source.path.clone(), block)
}

/// Markers on this item that also act on the relation source
/// (`docs/task-relations.md` §17 CL5 / §18 CP5): `&` / `*` on an owner
/// source (`~`), or a `*` naming a picked source (`~~`). An action on
/// a `~~` new target is not an action on the picked source. `@note+id`
/// existing-owner syntax is the relation itself, never a conflict.
pub(super) fn item_action_markers(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    typed: TypedModifiers<'_>,
    update: &RelationUpdateJson,
) -> Vec<&'static str> {
    match update.direction {
        RelationDirection::To => {
            let mut markers = Vec::new();
            if !typed.dependencies.is_empty() {
                markers.push("&");
            }
            if !typed.blocked_tasks.is_empty() {
                markers.push("*");
            }
            markers
        }
        RelationDirection::From => {
            let names_source = typed.blocked_tasks.iter().any(|star| {
                star.block_id == update.source.block_id
                    && !update.source.block_id.is_empty()
                    && resolve_dependency_home(ctx, planner, bob_dir, star)
                        .is_ok_and(|relative| {
                            display_relative(&relative) == update.source.path
                        })
            });
            if names_source {
                vec!["*"]
            } else {
                Vec::new()
            }
        }
    }
}

/// The 1-based source line after staging, located by block id so a
/// composed write still reports where S sits.
pub(super) fn locate_final_line(
    staged: &str,
    ctx: &DependencyContext,
    display: &str,
    block_id: Option<&str>,
    fallback: usize,
) -> usize {
    let scan = note_tasks::scan(staged, ctx.settings());
    if let Some(block_id) = block_id
        && !block_id.is_empty()
        && let Ok(task) = lookup_staged_task(&scan, display, block_id)
    {
        return task.line_index + 1;
    }
    fallback
}

/// Open tasks left behind by a closed `^prj`: every open-status task
/// in the project note except the closed source line itself.
pub(super) fn count_open_tasks(
    staged: &str,
    ctx: &DependencyContext,
    source_line: usize,
) -> usize {
    note_tasks::scan(staged, ctx.settings())
        .tasks()
        .iter()
        .filter(|task| {
            task.line_index + 1 != source_line
                && matches!(task.status_symbol, ' ' | '*' | '/' | '?')
        })
        .count()
}

/// [`count_open_tasks`] for a project's `^prj`, with the tasks parked in its
/// idea note.
pub(super) fn count_project_open_tasks(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    project: &Path,
    staged: &str,
    ctx: &DependencyContext,
    source_line: usize,
) -> Result<usize, CaptureError> {
    let own = count_open_tasks(staged, ctx, source_line);
    let Some(note) =
        super::idea_pairs::idea_note(planner, bob_dir, project, staged)
    else {
        return Ok(own);
    };
    let parked = current_note_text(planner, &bob_dir.join(note))?;
    // No line is left out: line numbers start at 1.
    Ok(own + count_open_tasks(&parked, ctx, 0))
}

/// One task's staged `~` / `~~` relation writes together with the
/// closing-label effects they trigger. Every capture path stages relations
/// through this one sequence: ordinary and multi-note items, a new
/// project's rows, and forward draft references. So a configured complete
/// or cancel label never works for one and silently stays open for another.
pub(super) struct ItemRelationReports {
    pub(super) writes: PlannedRelationReports,
    pub(super) close: RelationCloseReports,
}

impl ItemRelationReports {
    /// Count each offered task without a block ID among its same-named
    /// tasks. Call it before the next write: that write can shift the line
    /// the offer names.
    pub(super) fn settle_offers(
        &mut self,
        planner: &mut CaptureBatchPlanner,
        bob_dir: &Path,
    ) {
        let close = &mut self.close;
        super::task_complete::settle_idless_offer_rows(
            close
                .completes
                .iter_mut()
                .flat_map(|complete| {
                    let summary = &mut complete.task_complete;
                    summary
                        .unblocked
                        .iter_mut()
                        .chain(&mut summary.relation_successors)
                        .chain(&mut summary.keep_moving)
                })
                .chain(&mut close.merge_offer_rows),
            planner,
            bob_dir,
        );
    }

    /// Move everything that names lines of the text staged now into
    /// `lines`, which carries it through the writes still to come.
    pub(super) fn hand_over_lines(
        &mut self,
        planner: &CaptureBatchPlanner,
        bob_dir: &Path,
        lines: &mut StagedLines,
    ) {
        let Self { writes, close } = self;
        let mut refs = std::mem::take(&mut writes.source_refs);
        refs.append(&mut close.task_block_refs);
        lines.record(
            planner,
            bob_dir,
            refs,
            std::mem::take(&mut close.merge_line_origins),
        );
    }

    /// Add one staged task's relation reports to the item that types them,
    /// after [`hand_over_lines`](Self::hand_over_lines).
    pub(super) fn fold_into(self, planned: &mut PlannedCaptureItem) {
        let Self { writes, close } = self;
        debug_assert!(
            writes.source_refs.is_empty()
                && close.task_block_refs.is_empty()
                && close.merge_line_origins.is_empty(),
            "line facts must be handed over before the next write"
        );
        let result = &mut planned.result;
        result.relation_updates.extend(writes.updates);
        result.linked_from_line_updates.extend(writes.linked_from);
        result.minted_relation_block_ids.extend(writes.minted);
        result.mirror_skipped.extend(writes.skipped);
        result.relation_cancels.extend(close.cancels);
        result.relation_completes.extend(close.completes);
        result.relation_merge_output.merges.extend(close.merges);
        result
            .relation_merge_output
            .offer_rows
            .extend(close.merge_offer_rows);
        result.day_file = result.day_file.take().or(close.day_file);
        planned.pomodoro_refs.extend(close.pomodoro_refs);
        planned.req_owners.extend(close.req_owners);
    }
}

/// Touched tasks and merge provenance of an item that writes the same
/// notes several times. Both name lines, so each note is kept with the
/// text its lines count in, and a later write carries them along. A task
/// with a block ID needs none of this: it is found again by that ID.
#[derive(Default)]
pub(super) struct StagedLines {
    refs: Vec<TaskBlockRef>,
    notes: BTreeMap<PathBuf, StagedNoteLines>,
}

#[derive(Default)]
struct StagedNoteLines {
    text: String,
    origins: BTreeMap<usize, MergeLineOrigin>,
}

impl StagedLines {
    /// Add what one write touched, in lines of the text staged now.
    pub(super) fn record(
        &mut self,
        planner: &CaptureBatchPlanner,
        bob_dir: &Path,
        refs: Vec<TaskBlockRef>,
        origins: Vec<MergeLineOrigin>,
    ) {
        self.catch_up(planner);
        for r#ref in &refs {
            if r#ref.block_id.is_none() {
                self.note(planner, r#ref.target.clone());
            }
        }
        self.refs.extend(refs);
        for origin in origins {
            if let Some(note) = self.note(planner, bob_dir.join(&origin.path)) {
                note.origins.entry(origin.line).or_insert(origin);
            }
        }
    }

    fn note(
        &mut self,
        planner: &CaptureBatchPlanner,
        path: PathBuf,
    ) -> Option<&mut StagedNoteLines> {
        match self.notes.entry(path) {
            Entry::Occupied(entry) => Some(entry.into_mut()),
            Entry::Vacant(entry) => {
                let text = planner.peek_text(entry.key())?;
                Some(entry.insert(StagedNoteLines {
                    text,
                    origins: BTreeMap::new(),
                }))
            }
        }
    }

    /// Bring every kept line up to the text staged now.
    fn catch_up(&mut self, planner: &CaptureBatchPlanner) {
        for (path, note) in &mut self.notes {
            let Some(current) = planner.peek_text(path) else {
                continue;
            };
            if current == note.text {
                continue;
            }
            note.origins = forward_line_marks(
                &note.text,
                &current,
                std::mem::take(&mut note.origins),
            );
            forward_idless_refs(&mut self.refs, path, &note.text, &current);
            note.text = current;
        }
    }

    /// Everything in lines of the text staged now, in the order recorded.
    pub(super) fn settle(
        mut self,
        planner: &CaptureBatchPlanner,
    ) -> (Vec<TaskBlockRef>, Vec<MergeLineOrigin>) {
        self.catch_up(planner);
        let origins = self
            .notes
            .into_values()
            .flat_map(|note| note.origins)
            .map(|(line, origin)| MergeLineOrigin { line, ..origin })
            .collect();
        (self.refs, origins)
    }
}

/// Stage the relation writes one task types, then their cancel-, complete-,
/// and merge-label commits against the same overlays. `writes.updates`
/// carries the per-edge effect marks on return.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_item_relations(
    ctx: &mut DependencyContext,
    planner: &mut CaptureBatchPlanner,
    request: &CaptureRequest,
    typed: TypedModifiers<'_>,
    owner: &RelationOwner,
    owner_kind: RelationOwnerKind,
    now: chrono::NaiveDateTime,
    warnings: &mut Vec<CaptureWarning>,
    preview_marks: &mut PreviewMarks,
) -> Result<ItemRelationReports, CaptureError> {
    super::relations::refuse_dependency_plain_link_overlap(
        ctx,
        planner,
        &request.bob_dir,
        owner,
        typed.dependencies,
        typed.blocked_tasks,
        typed.relations,
    )?;
    let mut writes = plan_relation_writes(
        ctx,
        planner,
        &request.bob_dir,
        owner,
        typed.relations,
        warnings,
        owner_kind != RelationOwnerKind::New,
    )?;
    let close = plan_relation_close_effects(
        ctx,
        planner,
        request,
        typed,
        &mut writes.updates,
        owner_kind == RelationOwnerKind::Existing,
        now,
        warnings,
        preview_marks,
    )?;
    explain_close_after_links(
        ctx,
        planner,
        &request.bob_dir,
        &mut writes.updates,
    );
    plan_relation_successor_indications(
        ctx,
        planner,
        &request.bob_dir,
        &mut writes.updates,
        warnings,
    );
    Ok(ItemRelationReports { writes, close })
}

/// Plan cancel-, complete-, and merge-label commits for one item's already
/// staged relation writes. Prefights opposite effects on the same
/// source (this item and earlier items in the draft) before either
/// writer runs, so a later staged closed status cannot mask a
/// cancel/complete contradiction as `already_closed`.
#[allow(clippy::too_many_arguments)]
fn plan_relation_close_effects(
    ctx: &mut DependencyContext,
    planner: &mut CaptureBatchPlanner,
    request: &CaptureRequest,
    typed: TypedModifiers<'_>,
    updates: &mut [RelationUpdateJson],
    existing_owner: bool,
    now: chrono::NaiveDateTime,
    warnings: &mut Vec<CaptureWarning>,
    preview_marks: &mut PreviewMarks,
) -> Result<RelationCloseReports, CaptureError> {
    // Load both lists once so overlap and complete-label warnings share
    // the established once-per-batch path with cancel diagnostics.
    let _ = ctx.complete_labels();
    let cancel_keys: Vec<String> = ctx
        .cancel_labels()
        .iter()
        .map(|label| label.key.clone())
        .collect();
    let complete_keys: Vec<String> = ctx
        .complete_labels()
        .iter()
        .map(|label| label.key.clone())
        .collect();
    let merge_keys: Vec<String> = ctx
        .merge_labels()
        .iter()
        .map(|label| label.key.clone())
        .collect();
    let cancel_edges =
        collect_closing_edges(updates, &cancel_keys, CloseEffect::Cancel);
    let complete_edges =
        collect_closing_edges(updates, &complete_keys, CloseEffect::Complete);
    let merge_edges =
        collect_closing_edges(updates, &merge_keys, CloseEffect::Merge);
    refuse_opposite_close_effects(
        ctx,
        updates,
        &cancel_edges,
        &complete_edges,
        &merge_edges,
    )?;
    let mut dependents =
        super::relations_dependents::plan_relation_dependent_moves(
            ctx,
            planner,
            request,
            updates,
            &cancel_edges,
            &complete_edges,
            warnings,
        )?;
    let mut cancels = plan_relation_cancels(
        ctx,
        planner,
        &request.bob_dir,
        typed,
        updates,
        existing_owner,
        request.dry_run,
        warnings,
    )?;
    let mut complete = plan_relation_completes(
        ctx,
        planner,
        request,
        typed,
        updates,
        existing_owner,
        now,
        warnings,
        preview_marks,
    )?;
    // Refresh to final staged positions after close inserts logs or
    // removes rows, then attach to both effects. Block tracking retains
    // correct positions across later items via the refs below.
    super::relations_dependents::refresh_dependents_lines(
        planner,
        &request.bob_dir,
        ctx,
        &mut dependents,
    );
    super::relations_dependents::apply_dependents_to_cancels(
        &mut cancels,
        &dependents,
    );
    super::relations_dependents::apply_dependents_to_completes(
        &mut complete.completes,
        &dependents,
    );
    let dependent_refs =
        super::relations_dependents::dependents_task_block_refs(
            planner,
            &request.bob_dir,
            ctx,
            &dependents,
        );
    let merges = plan_relation_merges(
        ctx,
        planner,
        request,
        typed,
        updates,
        existing_owner,
        merge_edges,
        warnings,
    )?;
    let mut task_block_refs = complete.task_block_refs;
    task_block_refs.extend(dependent_refs);
    task_block_refs.extend(merges.task_block_refs);
    Ok(RelationCloseReports {
        cancels,
        completes: complete.completes,
        merges: merges.records,
        merge_offer_rows: merges.offer_rows,
        merge_line_origins: merges.line_origins,
        pomodoro_refs: complete.pomodoro_refs,
        task_block_refs,
        day_file: complete.day_file,
        req_owners: complete.req_owners,
    })
}

/// Explain a newly written link using the same endpoints and replacement
/// rule as the picker. A missing cue never prevents the link from being saved.
fn explain_close_after_links(
    ctx: &DependencyContext,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    updates: &mut [RelationUpdateJson],
) {
    use crate::native::task_complete::close_after::preview::Previews;

    let policy = ctx.close_policy();
    let Some(replacements) = &policy.close_after_replacements else {
        return;
    };
    let read = |path: &Path| {
        let absolute = bob_dir.join(path);
        planner
            .peek_text(&absolute)
            .or_else(|| fs::read_to_string(absolute).ok())
    };
    let index = std::cell::OnceCell::new();
    let by_name = |name: &str| {
        index
            .get_or_init(|| {
                super::dependencies::staged_note_index(ctx, planner, bob_dir)
            })
            .resolve(None, name)
    };
    let mut previews =
        Previews::new(ctx.settings(), replacements, &read, &by_name);
    for update in updates {
        if update.action == RelationAction::Unchanged
            || !update.label.as_deref().is_some_and(|label| {
                let key = relation_label_key(label);
                policy.relations.is_close_after_label(&key)
            })
        {
            continue;
        }
        let source = match agent_waits::source_end(update) {
            End::New(_) => End::New(&update.source.text),
            named => named,
        };
        let target = End::Task {
            path: Path::new(&update.target.path),
            block_id: &update.target.block_id,
        };
        update.close_after_message =
            previews.link(source, target).map(|preview| preview.message);
    }
}

/// Attach the configured successor-label consequence to each newly written
/// edge. This read-only indication follows staged task and ledger text and
/// never refuses an otherwise valid capture.
fn plan_relation_successor_indications(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    updates: &mut [RelationUpdateJson],
    warnings: &mut Vec<CaptureWarning>,
) {
    let configured: Vec<String> = ctx
        .successor_labels()
        .iter()
        .map(|label| label.key.clone())
        .collect();
    if configured.is_empty() {
        return;
    }
    for update in updates {
        if !matches!(
            update.action,
            RelationAction::Added | RelationAction::Relabeled
        ) {
            continue;
        }
        let Some(label) = update.label.as_deref() else {
            continue;
        };
        if !configured
            .iter()
            .any(|key| *key == relation_label_key(label))
        {
            continue;
        }
        // An agent has the task, so nothing about offering it is true.
        if source_has_agent(ctx, planner, bob_dir, update) {
            update.offer_effect = Some(RelationOfferEffect::HasAgent);
            continue;
        }
        let Some(effect) =
            relation_target_offer_effect(ctx, planner, bob_dir, update)
        else {
            continue;
        };
        update.offer_effect = Some(effect);
        let message = match effect {
            RelationOfferEffect::Offers | RelationOfferEffect::HasAgent => {
                continue;
            }
            RelationOfferEffect::AlreadyParked => {
                copy::already_released_warning(
                    label,
                    &update.source.text,
                    &update.target.text,
                )
                .message
            }
            RelationOfferEffect::AlreadyClosed => copy::release_caveat(
                ReleaseState::Closed,
                &update.target.text,
                None,
            ),
        };
        warnings.push(CaptureWarning::Structured(StructuredCaptureWarning {
            code: "relation_successor_already_released",
            label: Some(label.to_string()),
            count: None,
            message,
        }));
    }
}

/// Whether the source asks for an agent, or has one that is not over yet.
fn source_has_agent(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    update: &RelationUpdateJson,
) -> bool {
    let line = match agent_waits::source_end(update) {
        End::New(line) => line.to_owned(),
        End::Task { path, block_id } => {
            let Ok(contents) = current_note_text(planner, &bob_dir.join(path))
            else {
                return false;
            };
            let scan = note_tasks::scan(&contents, ctx.settings());
            let Ok(task) =
                lookup_staged_task(&scan, &update.source.path, block_id)
            else {
                return false;
            };
            let line = contents.lines().nth(task.line_index);
            line.unwrap_or_default().to_owned()
        }
    };
    let folder = configured_folder();
    RelationAgents::read(
        std::iter::once(&*line),
        &mut AgentNotes::new(bob_dir, folder),
        folder,
        BTreeSet::new(),
    )
    .has_agent(&line)
}

fn relation_target_offer_effect(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    update: &RelationUpdateJson,
) -> Option<RelationOfferEffect> {
    let relative = PathBuf::from(&update.target.path);
    if relative.is_absolute()
        || relative
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return None;
    }
    let block_id = update.target.block_id.as_str();
    if block_id.is_empty() {
        return None;
    }
    if task_dependencies::is_archive_path(&relative) {
        return Some(RelationOfferEffect::AlreadyClosed);
    }
    let target_contents =
        current_note_text(planner, &bob_dir.join(&relative)).ok()?;
    let scan = note_tasks::scan(&target_contents, ctx.settings());
    let target =
        lookup_staged_task(&scan, &update.target.path, block_id).ok()?;
    if target.status_type.is_terminal() {
        return Some(RelationOfferEffect::AlreadyClosed);
    }
    if target.status_symbol != '/' {
        return Some(RelationOfferEffect::Offers);
    }
    let day_file = pomodoro::day_file_for(bob_dir);
    let day_contents = current_note_text(planner, &day_file).ok()?;
    let ledger = capture_active_tasks::ledger_from_contents(&day_contents);
    let mut route = relative;
    route.set_extension("");
    let route = route.to_string_lossy().replace('\\', "/");
    ledger
        .position(&(route, block_id.to_string()))
        .is_none()
        .then_some(RelationOfferEffect::AlreadyParked)
        .or(Some(RelationOfferEffect::Offers))
}

fn refuse_opposite_close_effects(
    ctx: &DependencyContext,
    updates: &[RelationUpdateJson],
    cancel_edges: &[ClosingEdge],
    complete_edges: &[ClosingEdge],
    merge_edges: &[ClosingEdge],
) -> Result<(), CaptureError> {
    if cancel_edges.is_empty()
        && complete_edges.is_empty()
        && merge_edges.is_empty()
    {
        return Ok(());
    }
    let edges = cancel_edges
        .iter()
        .chain(complete_edges)
        .chain(merge_edges)
        .collect::<Vec<_>>();
    for edge in &edges {
        let key = source_registry_key(&updates[edge.update_index]);
        let prior = ctx.close_intent(&key.0, &key.1);
        let has_effect = |effect| {
            edges.iter().any(|other| {
                other.effect == effect
                    && source_registry_key(&updates[other.update_index]) == key
            }) || prior == Some(effect)
        };
        let cancel = has_effect(CloseEffect::Cancel);
        let complete = has_effect(CloseEffect::Complete);
        let merge = has_effect(CloseEffect::Merge);
        if !(cancel && complete || cancel && merge || complete && merge) {
            continue;
        }
        let source = &updates[edge.update_index].source.text;
        let conflict = match (cancel, complete, merge) {
            (true, true, true) => "can't be cancelled, completed, and merged",
            (true, true, false) => "can't be both cancelled and completed",
            (true, false, true) => "can't be both cancelled and merged",
            (false, true, true) => "can't be both completed and merged",
            _ => unreachable!("at least two close effects were checked"),
        };
        return Err(CaptureError::usage_code(
            format!("“{source}” {conflict} in one commit"),
            "relation_close_effects_conflict",
        ));
    }
    Ok(())
}
