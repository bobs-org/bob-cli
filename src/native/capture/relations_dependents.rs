//! Compose label-policy dependent moves into capture staging before
//! cancel and complete (`docs/task-relations.md` MD6/MD7/MD8).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::*;
use crate::native::{
    config::relations::DependentsPolicy,
    dependent_moves::{
        plan_dependent_moves, MoveContext, MovePolicy, MoveRequest, StayReason,
    },
    relation_labels::relation_label_key,
    vault_links::NoteIndex,
};

const NOT_MOVED_CODE: &str = "relation_dependent_not_moved";

/// Per-source MD7 dependents payloads, keyed by source path and
/// block id. Already-closed and free-label sources never appear.
pub(super) type DependentsBySource =
    BTreeMap<(String, String), RelationDependentsJson>;

/// Plan `MovePolicy::LABEL` moves for each moving cancel/complete
/// source group, stage changed postimages, and retain one report per
/// source for the later close rows.
pub(super) fn plan_relation_dependent_moves(
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    request: &CaptureRequest,
    updates: &[RelationUpdateJson],
    cancel_edges: &[ClosingEdge],
    complete_edges: &[ClosingEdge],
    warnings: &mut Vec<CaptureWarning>,
) -> Result<DependentsBySource, CaptureError> {
    let mut moving: Vec<ClosingEdge> = cancel_edges
        .iter()
        .chain(complete_edges)
        .filter(|edge| edge_moves_dependents(ctx, edge))
        .cloned()
        .collect();
    if moving.is_empty() {
        return Ok(BTreeMap::new());
    }
    moving.sort_by_key(|edge| edge.update_index);
    let groups = group_closing_edges(updates, moving);
    let mut snapshot = super::relations_merge::load_staged_snapshot(
        planner,
        &request.bob_dir,
    )?;
    let settings = ctx.settings().clone();
    let previous_daily = ctx.previous_daily().and_then(|absolute| {
        absolute
            .strip_prefix(&request.bob_dir)
            .ok()
            .map(Path::to_path_buf)
    });
    let mut reports = BTreeMap::new();
    let mut dep_sources: BTreeMap<
        (PathBuf, String),
        BTreeSet<(PathBuf, String)>,
    > = BTreeMap::new();
    for group in groups {
        let Some(report) = plan_source_group(
            planner,
            request,
            updates,
            &group,
            &mut snapshot.notes,
            &settings,
            previous_daily.as_deref(),
            warnings,
            &mut dep_sources,
        )?
        else {
            continue;
        };
        reports.insert(report.0, report.1);
    }
    planner.accumulate_dependent_provenance(dep_sources);
    Ok(reports)
}

/// Derive the batch-final install order from all accumulated moving-close
/// provenance. Call once after every item and settle, before the staged
/// files freeze. Each final holding target goes before its dependent, and
/// each dependent before the retired sources whose obligation it replaces.
/// Intermediate targets that later closed disappear from the final
/// snapshot, so their obsolete edges never materialize.
pub(super) fn finalize_dependent_move_edges(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    settings: &crate::native::note_tasks::NoteTaskSettings,
) -> Result<(), CaptureError> {
    if planner.dependent_provenance.is_empty() {
        return Ok(());
    }
    let staged = planner.staged_snapshot();
    let mut final_notes: BTreeMap<PathBuf, String> = BTreeMap::new();
    for (absolute, contents) in staged {
        let Some(text) = contents else { continue };
        let Ok(relative) = absolute.strip_prefix(bob_dir) else {
            continue;
        };
        final_notes.insert(relative.to_path_buf(), text);
    }
    if final_notes.is_empty() {
        return Ok(());
    }
    let provenance = std::mem::take(&mut planner.dependent_provenance);
    let mut file_edges: BTreeSet<(PathBuf, PathBuf)> = BTreeSet::new();
    for ((dep_path, dep_block), sources) in &provenance {
        let finals =
            final_depends_targets(&final_notes, dep_path, dep_block, settings);
        let final_files: BTreeSet<PathBuf> =
            finals.iter().map(|(path, _)| path.clone()).collect();
        for (target_path, _) in &finals {
            if target_path != dep_path {
                file_edges.insert((
                    bob_dir.join(dep_path),
                    bob_dir.join(target_path),
                ));
            }
        }
        for (source_path, _) in sources {
            if source_path == dep_path {
                continue;
            }
            if final_files.contains(source_path) {
                continue;
            }
            file_edges
                .insert((bob_dir.join(source_path), bob_dir.join(dep_path)));
        }
    }
    for (source, destination) in file_edges {
        if source == destination {
            continue;
        }
        planner.record_move(&source, &destination);
    }
    Ok(())
}

/// Refresh moved/stayed line numbers to final staged positions after
/// cancel and complete inserts (Cancel Logs, status rewrites). Rows with
/// stable block IDs relocate by ID; untouched idless stays keep the
/// occurrence-aware line from the planner and are never re-selected by
/// title alone.
pub(super) fn refresh_dependents_lines(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    reports: &mut DependentsBySource,
) {
    for payload in reports.values_mut() {
        for moved in payload.moved.iter_mut() {
            if moved.block_id.is_empty() {
                continue;
            }
            let relative = PathBuf::from(&moved.path);
            let absolute = bob_dir.join(&relative);
            let Ok(contents) =
                super::dependencies::current_note_text(planner, &absolute)
            else {
                continue;
            };
            let scan =
                crate::native::note_tasks::scan(&contents, ctx.settings());
            if let Ok(task) = super::dependencies::lookup_staged_task(
                &scan,
                &moved.path,
                &moved.block_id,
            ) {
                moved.line = task.line_index + 1;
            }
        }
        for stayed in payload.stayed.iter_mut() {
            if stayed.block_id.is_empty() {
                continue;
            }
            let relative = PathBuf::from(&stayed.path);
            let absolute = bob_dir.join(&relative);
            let Ok(contents) =
                super::dependencies::current_note_text(planner, &absolute)
            else {
                continue;
            };
            let scan =
                crate::native::note_tasks::scan(&contents, ctx.settings());
            if let Ok(task) = super::dependencies::lookup_staged_task(
                &scan,
                &stayed.path,
                &stayed.block_id,
            ) {
                stayed.line = task.line_index + 1;
            }
        }
    }
}

/// Finalize every relation line to the post-settle staged position: the
/// link's two ends, a minted ID, and each closed source and its dependents.
/// Block-ID rows relocate by ID; id-less stays relocate by their frozen
/// occurrence ordinal among identical titles, never by first-match title.
/// Historical target attribution, MOVED strings, order, counts, and roles
/// are untouched; only 1-based lines move.
pub(super) fn finalize_relation_lines(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    items: &mut [super::plan::PlannedCaptureItem],
) {
    finalize_endpoint_lines(planner, bob_dir, ctx, items);
    for item in items.iter_mut() {
        for cancel in item.result.relation_cancels.iter_mut() {
            finalize_source_line(planner, bob_dir, ctx, &mut cancel.source);
            if let Some(dependents) = cancel.dependents.as_mut() {
                finalize_dependents_payload(planner, bob_dir, ctx, dependents);
            }
        }
        for complete in item.result.relation_completes.iter_mut() {
            finalize_complete_source_line(
                planner,
                bob_dir,
                ctx,
                &mut complete.source,
            );
            if let Some(dependents) = complete.dependents.as_mut() {
                finalize_dependents_payload(planner, bob_dir, ctx, dependents);
            }
        }
    }
}

/// Point each link report at the line its task has in the final text. A
/// task reported without a block ID keeps the line it was written at.
fn finalize_endpoint_lines(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    items: &mut [super::plan::PlannedCaptureItem],
) {
    let mut scans = BTreeMap::new();
    let mut finalize = |path: &str, block_id: &str, line: &mut usize| {
        if block_id.is_empty() {
            return;
        }
        let scan = scans.entry(path.to_string()).or_insert_with(|| {
            planner
                .peek_text(&bob_dir.join(path))
                .map(|text| note_tasks::scan(&text, ctx.settings()))
        });
        if let Some(scan) = scan
            && let Ok(task) = lookup_staged_task(scan, path, block_id)
        {
            *line = task.line_index + 1;
        }
    };
    for item in items {
        for update in &mut item.result.relation_updates {
            for end in [&mut update.source, &mut update.target] {
                finalize(&end.path, &end.block_id, &mut end.line);
            }
        }
        for minted in &mut item.result.minted_relation_block_ids {
            finalize(&minted.path, &minted.block_id, &mut minted.line);
        }
    }
}

fn finalize_source_line(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    source: &mut super::output::RelationCancelSourceJson,
) {
    if source.block_id.is_empty() {
        return;
    }
    let Some(line) = final_line_by_block_id(
        planner,
        bob_dir,
        ctx,
        &source.path,
        &source.block_id,
    ) else {
        return;
    };
    source.line = line;
}

fn finalize_complete_source_line(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    source: &mut super::output::RelationCompleteSourceJson,
) {
    if source.block_id.is_empty() {
        return;
    }
    let Some(line) = final_line_by_block_id(
        planner,
        bob_dir,
        ctx,
        &source.path,
        &source.block_id,
    ) else {
        return;
    };
    source.line = line;
}

fn finalize_dependents_payload(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    dependents: &mut super::output::RelationDependentsJson,
) {
    for moved in dependents.moved.iter_mut() {
        if moved.block_id.is_empty() {
            continue;
        }
        if let Some(line) = final_line_by_block_id(
            planner,
            bob_dir,
            ctx,
            &moved.path,
            &moved.block_id,
        ) {
            moved.line = line;
        }
    }
    for stayed in dependents.stayed.iter_mut() {
        if !stayed.block_id.is_empty() {
            if let Some(line) = final_line_by_block_id(
                planner,
                bob_dir,
                ctx,
                &stayed.path,
                &stayed.block_id,
            ) {
                stayed.line = line;
            }
            continue;
        }
        let Some(ordinal) = stayed.idless_ordinal else {
            continue;
        };
        if let Some(line) = final_idless_line(
            planner,
            bob_dir,
            ctx,
            &stayed.path,
            &stayed.text,
            ordinal,
        ) {
            stayed.line = line;
        }
    }
}

fn final_line_by_block_id(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    path: &str,
    block_id: &str,
) -> Option<usize> {
    if block_id.is_empty() {
        return None;
    }
    let relative = PathBuf::from(path);
    let absolute = bob_dir.join(&relative);
    let contents = planner.peek_text(&absolute)?;
    let scan = crate::native::note_tasks::scan(&contents, ctx.settings());
    super::dependencies::lookup_staged_task(&scan, path, block_id)
        .ok()
        .map(|task| task.line_index + 1)
}

fn final_idless_line(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    path: &str,
    description: &str,
    ordinal: usize,
) -> Option<usize> {
    let relative = PathBuf::from(path);
    let absolute = bob_dir.join(&relative);
    let contents = planner.peek_text(&absolute)?;
    let scan = crate::native::note_tasks::scan(&contents, ctx.settings());
    let mut matches: Vec<_> = scan
        .tasks()
        .iter()
        .filter(|task| {
            task.block_id.is_none() && task.description == description
        })
        .collect();
    matches.sort_by_key(|task| task.line_index);
    matches
        .into_iter()
        .nth(ordinal)
        .map(|task| task.line_index + 1)
}

/// Deduplicated `moved_dependent` task-block refs from final staged
/// identities, for both cancel and complete. Never reuses `Moved`
/// (task transfer). Only moved rows with stable IDs produce refs;
/// idless rows keep their planner lines and never match by title.
pub(super) fn dependents_task_block_refs(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    reports: &DependentsBySource,
) -> Vec<TaskBlockRef> {
    let mut seen = BTreeSet::new();
    let mut refs = Vec::new();
    for payload in reports.values() {
        for moved in &payload.moved {
            if moved.block_id.is_empty() {
                continue;
            }
            let key = (moved.path.clone(), moved.block_id.clone());
            if !seen.insert(key) {
                continue;
            }
            let relative = PathBuf::from(&moved.path);
            let absolute = bob_dir.join(&relative);
            let Ok(contents) =
                super::dependencies::current_note_text(planner, &absolute)
            else {
                continue;
            };
            let scan =
                crate::native::note_tasks::scan(&contents, ctx.settings());
            let Ok(task) = super::dependencies::lookup_staged_task(
                &scan,
                &moved.path,
                &moved.block_id,
            ) else {
                continue;
            };
            refs.push(TaskBlockRef {
                target: absolute,
                relative_target: moved.path.clone(),
                route: super::dependencies::route_without_extension(&relative),
                line: task.line_index,
                block_id: Some(moved.block_id.clone()),
                role: TaskBlockRole::MovedDependent,
            });
        }
    }
    refs
}

/// Attach a moving-close payload to each cancel row that owns one, and
/// append the MD6 summary clause to a real cancel sentence.
pub(super) fn apply_dependents_to_cancels(
    cancels: &mut [RelationCancelJson],
    reports: &DependentsBySource,
) {
    for cancel in cancels {
        let key = (cancel.source.path.clone(), cancel.source.block_id.clone());
        let Some(dependents) = reports.get(&key) else {
            continue;
        };
        if cancel.effect == RelationCancelEffect::Cancelled
            && !dependents.message.is_empty()
        {
            cancel.message.push(' ');
            cancel.message.push_str(&dependents.message);
        }
        cancel.dependents = Some(dependents.clone());
    }
}

/// Attach a moving-close payload to each complete row that owns one,
/// and append the MD6 summary clause to a real complete sentence.
pub(super) fn apply_dependents_to_completes(
    completes: &mut [RelationCompleteJson],
    reports: &DependentsBySource,
) {
    for complete in completes {
        let key = (
            complete.source.path.clone(),
            complete.source.block_id.clone(),
        );
        let Some(dependents) = reports.get(&key) else {
            continue;
        };
        if complete.effect == RelationCompleteEffect::Completed
            && !dependents.message.is_empty()
        {
            complete.message.push(' ');
            complete.message.push_str(&dependents.message);
        }
        complete.dependents = Some(dependents.clone());
    }
}

/// Bob-authored moved-row copy (`docs/task-relations.md` MD6).
pub(super) fn moved_row_message(
    dry_run: bool,
    dependent: &str,
    target: &str,
) -> String {
    if dry_run {
        format!("⛓ “{dependent}” would wait on “{target}”")
    } else {
        format!("⛓ “{dependent}” now waits on “{target}”")
    }
}

/// Bob-authored stayed/untouched-row copy (`docs/task-relations.md` MD6).
pub(super) fn stayed_row_message(
    reason: StayReason,
    dependent: &str,
    target: &str,
) -> String {
    match reason {
        StayReason::IsTarget => {
            format!("🔓 “{dependent}” freed · it is “{target}”")
        }
        StayReason::Cycle => {
            format!("🔓 “{dependent}” freed · “{target}” waits on it")
        }
        StayReason::ProjectInternal => {
            format!(
                "🔓 “{dependent}” freed · it shares a project with “{target}”"
            )
        }
        StayReason::TargetUnavailable => {
            format!("🔓 “{dependent}” freed · “{target}” cannot hold it")
        }
        StayReason::MalformedLine => {
            format!(
                "⚠ “{dependent}” not moved · its DEPENDS ON line is malformed"
            )
        }
        StayReason::ReadOnly => {
            format!(
                "⚠ “{dependent}” not moved · it is in the read-only previous daily note"
            )
        }
    }
}

/// MD6 target-unavailable amber caveat (`docs/task-relations.md` MD6):
/// `“{T}” is {Status} · nothing to wait on · {n} dependent(s) are freed`,
/// with the calendar-event form for Event Tasks.
pub(super) fn target_unavailable_caveat(
    target: &str,
    status: &str,
    count: usize,
    is_event: bool,
) -> String {
    let tail = if count == 1 {
        format!("{count} dependent is freed")
    } else {
        format!("{count} dependents are freed")
    };
    if is_event {
        format!("“{target}” is a calendar event · nothing to wait on · {tail}")
    } else {
        format!("“{target}” is {status} · nothing to wait on · {tail}")
    }
}

/// MD6 summary clause for one source, attributing counts to each
/// accepting target in authored order.
pub(super) fn summary_clause(
    dry_run: bool,
    moved: &[RelationDependentMovedJson],
    target_order: &[(String, String)],
) -> String {
    let verb = if dry_run { "would move" } else { "moved" };
    let mut clauses = Vec::new();
    for (path, block_id) in target_order {
        let rows: Vec<&RelationDependentMovedJson> = moved
            .iter()
            .filter(|row| {
                row.target.path == *path && row.target.block_id == *block_id
            })
            .collect();
        if rows.is_empty() {
            continue;
        }
        let count = rows.len();
        let target = &rows[0].target.text;
        clauses.push(format!(
            "· {verb} {count} {} to “{target}”",
            dependent_noun(count)
        ));
    }
    clauses.join(" ")
}

fn dependent_noun(count: usize) -> &'static str {
    if count == 1 {
        "dependent"
    } else {
        "dependents"
    }
}

fn edge_moves_dependents(ctx: &DependencyContext, edge: &ClosingEdge) -> bool {
    let key = relation_label_key(&edge.label);
    ctx.cancel_labels()
        .iter()
        .chain(ctx.complete_labels())
        .any(|label| {
            label.key == key && label.dependents == DependentsPolicy::Move
        })
}

#[allow(clippy::too_many_arguments)]
fn plan_source_group(
    planner: &mut CaptureBatchPlanner,
    request: &CaptureRequest,
    updates: &[RelationUpdateJson],
    group: &[ClosingEdge],
    staged: &mut BTreeMap<PathBuf, String>,
    settings: &note_tasks::NoteTaskSettings,
    previous_daily: Option<&Path>,
    warnings: &mut Vec<CaptureWarning>,
    dep_sources: &mut BTreeMap<(PathBuf, String), BTreeSet<(PathBuf, String)>>,
) -> Result<Option<((String, String), RelationDependentsJson)>, CaptureError> {
    let first = &updates[group[0].update_index];
    if first.source.block_id.is_empty() {
        return Ok(None);
    }
    let source = (
        PathBuf::from(&first.source.path),
        first.source.block_id.clone(),
    );
    let mut targets: Vec<(PathBuf, String)> = Vec::new();
    let mut target_order: Vec<(String, String)> = Vec::new();
    for edge in group {
        let target = &updates[edge.update_index].target;
        if target.block_id.is_empty() {
            continue;
        }
        let identity = (PathBuf::from(&target.path), target.block_id.clone());
        if targets.contains(&identity) {
            continue;
        }
        target_order.push((target.path.clone(), target.block_id.clone()));
        targets.push(identity);
    }
    if targets.is_empty() {
        return Ok(None);
    }
    let note_index = NoteIndex::from_paths(staged.keys().cloned());
    let move_ctx = MoveContext {
        task_settings: settings,
        note_index: &note_index,
        previous_daily,
    };
    let before = staged.clone();
    let plan = plan_dependent_moves(
        staged,
        &MoveRequest {
            sources: vec![source.clone()],
            targets: targets.clone(),
        },
        &move_ctx,
        MovePolicy::LABEL,
    )
    .map_err(|error| CaptureError::usage_code(error.message, error.code))?;
    for row in &plan.moved {
        if let Some(block) = row.block_id.clone() {
            dep_sources
                .entry((row.path.clone(), block))
                .or_default()
                .insert(source.clone());
        }
    }
    stage_changed_postimages(planner, &request.bob_dir, &before, staged)?;
    for warning in &plan.warnings {
        warnings.push(CaptureWarning::Text(warning.clone()));
    }
    let fallback_target = first.target.text.as_str();
    let json =
        dependents_json(request.dry_run, &plan, &target_order, fallback_target);
    for stayed in &json.stayed {
        if stayed.reason == "malformed_line" || stayed.reason == "read_only" {
            warnings.push(CaptureWarning::Structured(
                StructuredCaptureWarning {
                    code: NOT_MOVED_CODE,
                    label: None,
                    count: None,
                    message: stayed.message.clone(),
                },
            ));
        }
    }
    Ok(Some((
        (first.source.path.clone(), first.source.block_id.clone()),
        json,
    )))
}

fn dependents_json(
    dry_run: bool,
    plan: &crate::native::dependent_moves::DependentMovePlan,
    target_order: &[(String, String)],
    fallback_target: &str,
) -> RelationDependentsJson {
    let moved: Vec<RelationDependentMovedJson> = plan
        .moved
        .iter()
        .map(|row| {
            let target_text = if row.target_text.is_empty() {
                fallback_target
            } else {
                row.target_text.as_str()
            };
            RelationDependentMovedJson {
                path: display_relative(&row.path),
                line: row.line,
                block_id: row.block_id.clone().unwrap_or_default(),
                text: row.text.clone(),
                target: RelationDependentTargetJson {
                    path: display_relative(&row.target.0),
                    block_id: row.target.1.clone(),
                    text: target_text.to_string(),
                },
                minted_block_id: row.minted_block_id,
                message: moved_row_message(dry_run, &row.text, target_text),
            }
        })
        .collect();
    let first_target_text = moved
        .first()
        .map(|row| row.target.text.as_str())
        .unwrap_or(fallback_target);
    let stayed: Vec<RelationDependentStayedJson> = plan
        .stayed
        .iter()
        .map(|row| {
            let target_text = if row.reason == StayReason::IsTarget {
                row.text.as_str()
            } else {
                first_target_text
            };
            RelationDependentStayedJson {
                path: display_relative(&row.path),
                line: row.line,
                block_id: row.block_id.clone().unwrap_or_default(),
                text: row.text.clone(),
                reason: row.reason.code(),
                message: stayed_row_message(row.reason, &row.text, target_text),
                idless_ordinal: row.idless_ordinal,
            }
        })
        .collect();
    let message = summary_clause(dry_run, &moved, target_order);
    RelationDependentsJson {
        target_verdict: plan.target_verdict.code(),
        moved,
        stayed,
        moved_lines: plan.moved_lines.clone(),
        message,
    }
}

fn stage_changed_postimages(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    before: &BTreeMap<PathBuf, String>,
    after: &BTreeMap<PathBuf, String>,
) -> Result<(), CaptureError> {
    // Stage every changed note without imposing a file order. Ordering is
    // derived once from the composed final obligation in
    // `finalize_dependent_move_edges`, so intermediate targets that later
    // close leave no obsolete target-before-dependent edge and incidental
    // notes stay unordered.
    let mut changed: Vec<PathBuf> = after
        .iter()
        .filter(|(path, contents)| before.get(*path) != Some(contents))
        .map(|(path, _)| path.clone())
        .collect();
    changed.sort();
    for path in &changed {
        planner.stage_snapshot_postimage(
            &bob_dir.join(path),
            before.get(path).cloned(),
            after[path].clone(),
        )?;
    }
    Ok(())
}

fn final_depends_targets(
    final_notes: &BTreeMap<PathBuf, String>,
    dep_path: &Path,
    dep_block: &str,
    settings: &crate::native::note_tasks::NoteTaskSettings,
) -> Vec<(PathBuf, String)> {
    if dep_block.is_empty() {
        return Vec::new();
    }
    let Some(contents) = final_notes.get(dep_path) else {
        return Vec::new();
    };
    let scan = crate::native::note_tasks::scan(contents, settings);
    let Some(task) = scan
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(dep_block))
    else {
        return Vec::new();
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let fenced =
        crate::native::task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let Some(child) =
        crate::native::task_dependencies::parse::dependency_child_of(
            &lines,
            &fenced,
            task.line_index,
        )
    else {
        return Vec::new();
    };
    let crate::native::task_dependencies::parse::DependencyLine::Accepted {
        links,
        ..
    } = &child.parsed
    else {
        return Vec::new();
    };
    let index = crate::native::vault_links::NoteIndex::from_paths(
        final_notes.keys().cloned(),
    );
    let mut out = Vec::new();
    for link in links {
        if let Some(identity) =
            crate::native::dependent_moves::resolve_dependency_identity(
                &index,
                dep_path,
                &link.target,
                &link.block_id,
            )
            && !out.contains(&identity)
        {
            out.push(identity);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::dependent_moves::StayReason;

    #[test]
    fn moved_row_copy_matches_md6() {
        assert_eq!(
            moved_row_message(false, "Load test REST", "GraphQL API"),
            "⛓ “Load test REST” now waits on “GraphQL API”"
        );
        assert_eq!(
            moved_row_message(true, "Load test REST", "GraphQL API"),
            "⛓ “Load test REST” would wait on “GraphQL API”"
        );
    }

    #[test]
    fn stayed_row_copy_matches_md6() {
        assert_eq!(
            stayed_row_message(
                StayReason::IsTarget,
                "Verify REST",
                "Verify REST"
            ),
            "🔓 “Verify REST” freed · it is “Verify REST”"
        );
        assert_eq!(
            stayed_row_message(
                StayReason::Cycle,
                "Write introduction v1",
                "Write introduction v1"
            ),
            "🔓 “Write introduction v1” freed · “Write introduction v1” waits on it"
        );
        assert_eq!(
            stayed_row_message(
                StayReason::ProjectInternal,
                "Child feature",
                "Parent project"
            ),
            "🔓 “Child feature” freed · it shares a project with “Parent project”"
        );
        assert_eq!(
            stayed_row_message(
                StayReason::MalformedLine,
                "Load test REST",
                "GraphQL API"
            ),
            "⚠ “Load test REST” not moved · its DEPENDS ON line is malformed"
        );
        assert_eq!(
            stayed_row_message(
                StayReason::ReadOnly,
                "Yesterday leftover",
                "GraphQL API"
            ),
            "⚠ “Yesterday leftover” not moved · it is in the read-only previous daily note"
        );
    }

    #[test]
    fn target_unavailable_caveat_matches_md6() {
        // MD-P16, MD-P17, MD-P18 (`docs/task-relations.md` MD6).
        assert_eq!(
            target_unavailable_caveat("GraphQL API", "Done", 1, false),
            "“GraphQL API” is Done · nothing to wait on · 1 dependent is freed"
        );
        assert_eq!(
            target_unavailable_caveat("GraphQL API", "Done", 2, false),
            "“GraphQL API” is Done · nothing to wait on · 2 dependents are freed"
        );
        assert_eq!(
            target_unavailable_caveat("Standup", "", 1, true),
            "“Standup” is a calendar event · nothing to wait on · 1 dependent is freed"
        );
    }

    #[test]
    fn copy_vectors_match_md6_for_both_effects() {
        // Every applicable `copy` vector (`tests/fixtures/dependent_moves/vectors.json`
        // MD-P19..MD-P28): capture rows, untouched warnings, and summary
        // clauses, for both cancel and complete (shared formatter).
        // MD-P19 capture_row_moved.
        assert_eq!(
            moved_row_message(false, "Load test REST", "GraphQL API"),
            "⛓ “Load test REST” now waits on “GraphQL API”"
        );
        // MD-P20 capture_row_moved_dry.
        assert_eq!(
            moved_row_message(true, "Load test REST", "GraphQL API"),
            "⛓ “Load test REST” would wait on “GraphQL API”"
        );
        // MD-P21 capture_row_stayed_is_target.
        assert_eq!(
            stayed_row_message(
                StayReason::IsTarget,
                "Verify REST",
                "Verify REST"
            ),
            "🔓 “Verify REST” freed · it is “Verify REST”"
        );
        // MD-P22 capture_row_stayed_cycle.
        assert_eq!(
            stayed_row_message(
                StayReason::Cycle,
                "Write introduction v1",
                "Write introduction v1"
            ),
            "🔓 “Write introduction v1” freed · “Write introduction v1” waits on it"
        );
        // MD-P23 capture_row_stayed_project_internal.
        assert_eq!(
            stayed_row_message(
                StayReason::ProjectInternal,
                "Child feature",
                "Parent project"
            ),
            "🔓 “Child feature” freed · it shares a project with “Parent project”"
        );
        // MD-P24 capture_row_untouched_malformed.
        assert_eq!(
            stayed_row_message(
                StayReason::MalformedLine,
                "Load test REST",
                "GraphQL API"
            ),
            "⚠ “Load test REST” not moved · its DEPENDS ON line is malformed"
        );
        // MD-P25 capture_row_untouched_read_only.
        assert_eq!(
            stayed_row_message(
                StayReason::ReadOnly,
                "Yesterday leftover",
                "GraphQL API"
            ),
            "⚠ “Yesterday leftover” not moved · it is in the read-only previous daily note"
        );
        // MD-P26, MD-P27 summary_clause.
        let target = RelationDependentTargetJson {
            path: "work.md".into(),
            block_id: "graphql".into(),
            text: "GraphQL API".into(),
        };
        let one = vec![RelationDependentMovedJson {
            path: "work.md".into(),
            line: 1,
            block_id: "load-test".into(),
            text: "Load test REST".into(),
            target: target.clone(),
            minted_block_id: false,
            message: String::new(),
        }];
        assert_eq!(
            summary_clause(
                false,
                &one,
                &[("work.md".into(), "graphql".into())]
            ),
            "· moved 1 dependent to “GraphQL API”"
        );
        let two = vec![one[0].clone(), one[0].clone()];
        assert_eq!(
            summary_clause(
                false,
                &two,
                &[("work.md".into(), "graphql".into())]
            ),
            "· moved 2 dependents to “GraphQL API”"
        );
        // MD-P28 summary_clause_dry.
        assert_eq!(
            summary_clause(true, &one, &[("work.md".into(), "graphql".into())]),
            "· would move 1 dependent to “GraphQL API”"
        );
        // Zero movers publish an empty summary (compose preserves the
        // payload even when nothing moved).
        assert_eq!(
            summary_clause(false, &[], &[("work.md".into(), "graphql".into())]),
            ""
        );
    }

    #[test]
    fn moved_rows_never_promise_freed_or_unblocked() {
        // Moved tasks stay Blocked and are never successor offers:
        // their copy must never say freed or unblocked.
        for dry in [false, true] {
            let message =
                moved_row_message(dry, "Load test REST", "GraphQL API");
            assert!(
                !message.contains("freed") && !message.contains("unblocked"),
                "moved row must not free or unblock: {message}"
            );
        }
        for dry in [false, true] {
            let target = RelationDependentTargetJson {
                path: "a.md".into(),
                block_id: "one".into(),
                text: "GraphQL API".into(),
            };
            let moved = vec![RelationDependentMovedJson {
                path: "d.md".into(),
                line: 1,
                block_id: "d1".into(),
                text: "D1".into(),
                target,
                minted_block_id: false,
                message: String::new(),
            }];
            let summary =
                summary_clause(dry, &moved, &[("a.md".into(), "one".into())]);
            assert!(
                !summary.contains("freed") && !summary.contains("unblocked"),
                "summary must not free or unblock: {summary}"
            );
        }
    }

    #[test]
    fn stayed_warnings_match_rendered_rows_without_duplicates() {
        // Malformed/read-only stays render once as stayed rows; the
        // matching structured warning stays JSON-only with the same
        // message, so the human renderer suppresses the duplicate.
        for (reason, dependent) in [
            (StayReason::MalformedLine, "Load test REST"),
            (StayReason::ReadOnly, "Yesterday leftover"),
        ] {
            let message = stayed_row_message(reason, dependent, "GraphQL API");
            assert!(
                message.contains("not moved"),
                "untouched stay must warn: {message}"
            );
            // The composed structured warning carries this exact message
            // (see `plan_source_group`), so stderr dedup is exact.
            let warning = StructuredCaptureWarning {
                code: NOT_MOVED_CODE,
                label: None,
                count: None,
                message: message.clone(),
            };
            assert_eq!(warning.code, "relation_dependent_not_moved");
            assert_eq!(warning.message, message);
        }
        // Target-unavailable stays are freed, never unblocked, and name
        // both tasks.
        let unavailable =
            stayed_row_message(StayReason::TargetUnavailable, "D", "T");
        assert!(unavailable.contains("freed"), "{unavailable}");
        assert!(!unavailable.contains("unblocked"), "{unavailable}");
        assert!(unavailable.contains("“D”") && unavailable.contains("“T”"));
    }

    #[test]
    fn summary_clause_attributes_counts_per_target() {
        let t1 = RelationDependentTargetJson {
            path: "a.md".into(),
            block_id: "one".into(),
            text: "GraphQL API".into(),
        };
        let t2 = RelationDependentTargetJson {
            path: "b.md".into(),
            block_id: "two".into(),
            text: "Verify REST".into(),
        };
        let moved = vec![
            RelationDependentMovedJson {
                path: "d.md".into(),
                line: 1,
                block_id: "d1".into(),
                text: "D1".into(),
                target: t1.clone(),
                minted_block_id: false,
                message: String::new(),
            },
            RelationDependentMovedJson {
                path: "d.md".into(),
                line: 2,
                block_id: "d2".into(),
                text: "D2".into(),
                target: t1.clone(),
                minted_block_id: false,
                message: String::new(),
            },
            RelationDependentMovedJson {
                path: "e.md".into(),
                line: 1,
                block_id: "e1".into(),
                text: "E1".into(),
                target: t2.clone(),
                minted_block_id: false,
                message: String::new(),
            },
        ];
        let order =
            vec![("a.md".into(), "one".into()), ("b.md".into(), "two".into())];
        assert_eq!(
            summary_clause(false, &moved, &order),
            "· moved 2 dependents to “GraphQL API” · moved 1 dependent to “Verify REST”"
        );
        assert_eq!(
            summary_clause(true, &moved[..1], &order),
            "· would move 1 dependent to “GraphQL API”"
        );
        assert_eq!(summary_clause(false, &[], &order), "");
    }
}
