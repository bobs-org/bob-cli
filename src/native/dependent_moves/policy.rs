//! Label-policy dependent moves: ordered stay-and-mint planning.
//!
//! Merge calls [`super::plan_dependent_moves`] with [`MovePolicy::MERGE`]
//! and keeps its refusing, byte-identical behavior. Moving close labels
//! (`docs/task-relations.md` MD3/MD5) call it with [`MovePolicy::LABEL`],
//! which lands here: ordered `(D, T)` proposals with per-target
//! eligibility, MD3 stay reasons, mint-on-accept block ids,
//! project-aware cycle checks, fan-out, per-source attribution, and
//! frozen MOVED records over the staged snapshot.
//!
//! The planner never reads the filesystem, clock, or configuration. The
//! staged map is both the input snapshot and the write target: membership
//! is frozen before the first write, every dependent is relocated fresh
//! by block id (never by a stale offset), and final row line numbers
//! refer to the final staged text.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
};

use super::{
    absorb_plain_links_between,
    discovery::{
        dependent_waits_on, find_open_dependents, resolve_dependency_identity,
    },
    graph::reaches,
    rewrite::{
        add_blocks_entry, rebuild_depends_on_ids, remove_blocks_entry,
        stamp_target_dependency_id,
    },
    types::{
        display_identity, join_note_lines, DependentMovePlan, MoveContext,
        MoveError, MoveRequest, MoveTarget, MovedRow, OpenDependent,
        StayReason, StayWarning, StayedRow, TargetVerdict,
    },
};
use crate::native::{
    capture_block_ids, done_archive, event_task, note_tasks,
    project_dependencies::{ProjectBlockReasons, ProjectContext, ProjectTree},
    task_dependencies::{
        block_link_spans, blocks as blocks_mod, format as dependency_format,
        moved as moved_mod, parse as dependency_parse,
    },
    task_relations::{
        parse as relation_parse, plan::plan_linked_from_line,
        resolve::resolve_relation_target_path, ties::AbsorbedPlainLink,
        LinkedFromLine, RelationEntryKind,
    },
    task_status_hooks::{self, FileScan},
    vault_links::NoteIndex,
};

/// MD7 warning code for dependents the planner leaves untouched.
pub(crate) const NOT_MOVED_CODE: &str = "relation_dependent_not_moved";

/// Rebuilt dependency graph plus the project model for one staged state.
/// Edges come from the production builder
/// ([`task_status_hooks::merge_dependency_edges`]), so moving a `^prj`
/// refreshes inherited edges instead of layering onto a stale graph.
struct LabelGraph {
    edges: BTreeMap<(PathBuf, String), BTreeSet<(PathBuf, String)>>,
    files: Vec<FileScan>,
    contexts: Vec<ProjectContext>,
    tree: ProjectTree,
    file_index: BTreeMap<PathBuf, usize>,
}

fn build_label_graph(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
) -> LabelGraph {
    let files: Vec<FileScan> = staged
        .iter()
        .map(|(relative_path, contents)| FileScan {
            path: relative_path.clone(),
            relative_path: relative_path.clone(),
            contents: contents.clone(),
            tasks: task_status_hooks::parse_tasks(
                contents,
                context.task_settings,
            ),
        })
        .collect();
    let note_index = NoteIndex::from_paths(
        files.iter().map(|file| file.relative_path.clone()),
    );
    let contexts = ProjectContext::for_notes(&files, &note_index);
    let reasons: Vec<ProjectBlockReasons> = files
        .iter()
        .map(|_| ProjectBlockReasons::default())
        .collect();
    let tree = ProjectTree::build(&files, &contexts, &reasons, &note_index);
    let file_index = files
        .iter()
        .enumerate()
        .map(|(index, file)| (file.relative_path.clone(), index))
        .collect();
    let edges = task_status_hooks::merge_dependency_edges(
        staged,
        context.task_settings,
    );
    LabelGraph {
        edges,
        files,
        contexts,
        tree,
        file_index,
    }
}

/// One frozen candidate occurrence: a dependent under one open source.
/// `path` is the dependent's own note, which may differ from the source.
#[derive(Debug, Clone)]
struct FrozenOccurrence {
    path: PathBuf,
    block_id: Option<String>,
    description: String,
    /// Ordinal among id-less rows with this title in the frozen note.
    /// It survives line insertions and earlier row mutations.
    idless_ordinal: usize,
}

/// Task facts relocated fresh from the current staged text.
struct LocatedTask {
    line_index: usize,
    block_id: Option<String>,
    description: String,
    open: bool,
}

enum LocateOutcome {
    Found(LocatedTask),
    Duplicate(LocatedTask),
    Missing,
}

fn idless_title_ordinal(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    path: &Path,
    line_index: usize,
    description: &str,
) -> usize {
    let Some(contents) = staged.get(path) else {
        return 0;
    };
    note_tasks::scan(contents, context.task_settings)
        .tasks()
        .iter()
        .filter(|task| {
            task.block_id.is_none()
                && task.description == description
                && task.line_index < line_index
        })
        .count()
}

/// Locate one occurrence in the current staged text. Dependents minted
/// earlier in this invocation are keyed by their frozen title ordinal,
/// so colliding id-less titles stay distinct across writes and sources.
fn locate_dependent(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    occurrence: &FrozenOccurrence,
    source: &(PathBuf, String),
    minted: &BTreeMap<(PathBuf, String, usize), String>,
) -> LocateOutcome {
    let path = &occurrence.path;
    if let Some(known_block) = occurrence
        .block_id
        .as_deref()
        .map(str::to_string)
        .or_else(|| {
            minted
                .get(&(
                    path.clone(),
                    occurrence.description.clone(),
                    occurrence.idless_ordinal,
                ))
                .cloned()
        })
    {
        let Some(contents) = staged.get(path) else {
            return LocateOutcome::Missing;
        };
        let scan = note_tasks::scan(contents, context.task_settings);
        let matches: Vec<_> = scan
            .tasks()
            .iter()
            .filter(|task| {
                task.block_id.as_deref() == Some(known_block.as_str())
            })
            .collect();
        if matches.len() > 1 {
            let first = matches[0];
            return LocateOutcome::Duplicate(LocatedTask {
                line_index: first.line_index,
                block_id: Some(known_block),
                description: first.description.clone(),
                open: first.status_type.is_open(),
            });
        }
        let Some(found) = matches.into_iter().next() else {
            return LocateOutcome::Missing;
        };
        if !waits_on_source_live(
            staged,
            context,
            path,
            found.line_index,
            Some(known_block.as_str()),
            source,
        ) {
            // A minted dependent that no longer waits on this source
            // belongs to another occurrence: fall through to the id-less
            // scan only when the frozen occurrence itself is id-less.
            if occurrence.block_id.is_none() {
                return locate_idless(
                    staged, context, occurrence, source, minted,
                );
            }
            return LocateOutcome::Missing;
        }
        return LocateOutcome::Found(LocatedTask {
            line_index: found.line_index,
            block_id: Some(known_block),
            description: found.description.clone(),
            open: found.status_type.is_open(),
        });
    }
    locate_idless(staged, context, occurrence, source, minted)
}

fn locate_idless(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    occurrence: &FrozenOccurrence,
    source: &(PathBuf, String),
    minted: &BTreeMap<(PathBuf, String, usize), String>,
) -> LocateOutcome {
    let Some(contents) = staged.get(&occurrence.path) else {
        return LocateOutcome::Missing;
    };
    let scan = note_tasks::scan(contents, context.task_settings);
    let minted_ids: BTreeSet<&str> = minted
        .iter()
        .filter_map(|((path, description, _), block_id)| {
            (path == &occurrence.path && description == &occurrence.description)
                .then_some(block_id.as_str())
        })
        .collect();
    let mut matches: Vec<_> = scan
        .tasks()
        .iter()
        .filter(|task| {
            task.description == occurrence.description
                && (task.block_id.is_none()
                    || task
                        .block_id
                        .as_deref()
                        .is_some_and(|block| minted_ids.contains(block)))
        })
        .collect();
    matches.sort_by_key(|task| task.line_index);
    match matches.into_iter().nth(occurrence.idless_ordinal) {
        Some(found) => {
            if !waits_on_source_live(
                staged,
                context,
                &occurrence.path,
                found.line_index,
                found.block_id.as_deref(),
                source,
            ) {
                return LocateOutcome::Missing;
            }
            LocateOutcome::Found(LocatedTask {
                line_index: found.line_index,
                block_id: found.block_id.clone(),
                description: found.description.clone(),
                open: found.status_type.is_open(),
            })
        }
        None => LocateOutcome::Missing,
    }
}

/// Whether the task row still waits on `source`: an accepted
/// Depends-On edge, or a malformed child that still names the source.
/// The malformed scan stays inside the recognized dependency child.
fn waits_on_source_live(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    path: &Path,
    line_index: usize,
    block_id: Option<&str>,
    source: &(PathBuf, String),
) -> bool {
    if let Some(block) = block_id {
        if dependent_waits_on(staged, path, block, source, context) {
            return true;
        }
    } else if accepted_names_source(staged, context, path, line_index, source) {
        return true;
    }
    malformed_names_source(staged, context, path, line_index, source)
}

/// Whether the task's accepted dependency child names `source`.
/// Id-less dependents have no block id for the snapshot lookup, so the
/// live child is checked directly.
fn accepted_names_source(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    path: &Path,
    line_index: usize,
    source: &(PathBuf, String),
) -> bool {
    let Some(contents) = staged.get(path) else {
        return false;
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return false;
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let Some(child) =
        dependency_parse::dependency_child_of(&lines, &fenced, line_index)
    else {
        return false;
    };
    let dependency_parse::DependencyLine::Accepted { links, .. } =
        &child.parsed
    else {
        return false;
    };
    let index = context.note_index.with_additional(staged.keys().cloned());
    links.iter().any(|link| {
        resolve_dependency_identity(&index, path, &link.target, &link.block_id)
            .as_ref()
            == Some(source)
    })
}

/// Whether the task's recognized dependency child is malformed yet still
/// names `source`. Never scans prose, fences, MOVED, or BLOCKS: only the
/// recognized child line.
fn malformed_names_source(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    path: &Path,
    line_index: usize,
    source: &(PathBuf, String),
) -> bool {
    let Some(contents) = staged.get(path) else {
        return false;
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return false;
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let Some(child) =
        dependency_parse::dependency_child_of(&lines, &fenced, line_index)
    else {
        return false;
    };
    if !matches!(child.parsed, dependency_parse::DependencyLine::Malformed) {
        return false;
    }
    let Some(line) = lines.get(child.line_index) else {
        return false;
    };
    let index = context.note_index.with_additional(staged.keys().cloned());
    block_link_spans(line).iter().any(|span| {
        resolve_dependency_identity(&index, path, &span.target, &span.block_id)
            .as_ref()
            == Some(source)
    })
}

/// Classify one target once: archived, event, read-only, closed, or accepts.
fn classify_target(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    target: &(PathBuf, String),
) -> (TargetVerdict, String) {
    if done_archive::is_archive_path(&target.0) {
        return (TargetVerdict::Archived, String::new());
    }
    let Some(contents) = staged.get(&target.0) else {
        return (TargetVerdict::Closed, String::new());
    };
    let scan = note_tasks::scan(contents, context.task_settings);
    let mut matches = scan
        .tasks()
        .iter()
        .filter(|task| task.block_id.as_deref() == Some(target.1.as_str()));
    let Some(task) = matches.next() else {
        return (TargetVerdict::Closed, String::new());
    };
    let description = task.description.clone();
    if matches.next().is_some() {
        return (TargetVerdict::Closed, description);
    }
    if event_task::event_task_at(&target.0, contents, task.line_index).is_some()
    {
        return (TargetVerdict::EventTask, description);
    }
    if context.previous_daily == Some(target.0.as_path()) {
        return (TargetVerdict::ReadOnly, description);
    }
    if !task.status_type.is_open() {
        return (TargetVerdict::Closed, description);
    }
    (TargetVerdict::Accepts, description)
}

/// Whether `dependent -> target` is project-internal under the existing
/// model: a resident waiting on its own project task (or a project
/// descendant's `^prj`), or a `^prj` task waiting on anything inside its
/// own project scope. Recognition stays with the existing
/// project-tree predicates; no alternative rule is introduced.
fn is_project_internal(
    graph: &LabelGraph,
    dependent_path: &Path,
    dependent_block: Option<&str>,
    dependent_description: &str,
    target: &(PathBuf, String),
) -> bool {
    let Some(dependent_file) = graph.file_index.get(dependent_path) else {
        return false;
    };
    let Some(target_file) = graph.file_index.get(&target.0) else {
        return false;
    };
    let dependent_task =
        graph.files[*dependent_file].tasks.iter().find(|task| {
            match dependent_block {
                Some(block) => task.block_id.as_deref() == Some(block),
                None => {
                    task.block_id.is_none()
                        && task.description == dependent_description
                }
            }
        });
    let target_task = graph.files[*target_file]
        .tasks
        .iter()
        .find(|task| task.block_id.as_deref() == Some(target.1.as_str()));
    let (Some(dependent_task), Some(target_task)) =
        (dependent_task, target_task)
    else {
        return false;
    };
    // A resident waiting on its own project task, or on a project
    // descendant's `^prj`.
    let dependent_project = graph.tree.project_file(*dependent_file);
    if graph.contexts[*dependent_file].is_resident(dependent_task)
        && graph.tree.is_project_task(*target_file, target_task)
        && (*target_file == dependent_project
            || graph
                .tree
                .descendants(dependent_project)
                .contains(target_file))
    {
        return true;
    }
    // A `^prj` task waiting on anything inside its own project scope.
    if graph.tree.is_project_task(*dependent_file, dependent_task)
        && graph.tree.is_internal_target(*dependent_file, &target.0)
    {
        return true;
    }
    false
}

/// Whether replacing `dependent`'s edge to `source` with `target` lets
/// `target` reach `dependent` against the current graph. Id-less
/// dependents are not graph nodes (no `^id` exists to link), so they
/// can never complete a cycle.
fn would_cycle(
    graph: &LabelGraph,
    dependent: &(PathBuf, String),
    source: &(PathBuf, String),
    target: &(PathBuf, String),
) -> bool {
    let mut edges = graph.edges.clone();
    let entry = edges.entry(dependent.clone()).or_default();
    entry.remove(source);
    entry.insert(target.clone());
    reaches(&edges, target, dependent)
}

/// Mint a block id for an accepted id-less dependent and append it to
/// the task line. Only the task line's bytes change, so no line offset
/// goes stale.
fn mint_dependent_id(
    staged: &mut BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    occurrence: &FrozenOccurrence,
    line_index: usize,
    minted_per_note: &mut BTreeMap<PathBuf, HashSet<String>>,
) -> Result<Option<String>, MoveError> {
    let Some(contents) = staged.get(&occurrence.path).cloned() else {
        return Ok(None);
    };
    let mut used_owned: HashSet<String> =
        capture_block_ids::collect_used(&contents, context.task_settings)
            .into_iter()
            .map(|entry| entry.id)
            .collect();
    if let Some(previous) = minted_per_note.get(&occurrence.path) {
        for minted in previous {
            used_owned.insert(minted.clone());
        }
    }
    let used: HashSet<&str> = used_owned.iter().map(String::as_str).collect();
    let title = task_status_hooks::title_for_mint(&occurrence.description);
    let mut lines: Vec<String> = contents.lines().map(str::to_string).collect();
    let Some(line) = lines.get_mut(line_index) else {
        return Ok(None);
    };
    let mut reservations =
        if crate::native::task_complete::is_recurring_task_line(line) {
            crate::native::collect_done::BlockIdReservations::from_notes(
                staged
                    .iter()
                    .map(|(path, text)| (path.as_path(), text.as_str())),
            )
        } else {
            Default::default()
        };
    let minted = capture_block_ids::mint_for_task_line(
        &title,
        line,
        &used,
        &occurrence.path,
        &contents,
        &mut reservations,
    )
    .map_err(|message| MoveError::new("dependent_block_id", message))?;
    if note_tasks::scan(&contents, context.task_settings)
        .tasks()
        .iter()
        .any(|task| {
            task.line_index == line_index
                && task.block_id.is_none()
                && task.description == occurrence.description
        })
    {
        *line = format!("{} ^{minted}", line.trim_end());
    } else {
        return Ok(None);
    }
    staged.insert(occurrence.path.clone(), join_note_lines(&contents, &lines));
    minted_per_note
        .entry(occurrence.path.clone())
        .or_default()
        .insert(minted.clone());
    Ok(Some(minted))
}

/// Entry point for [`MovePolicy::LABEL`]: ordered label moves with stay
/// reasons, mint-on-accept, fan-out, per-source attribution, and frozen
/// MOVED records.
pub(crate) fn plan_label_moves(
    staged: &mut BTreeMap<PathBuf, String>,
    request: &MoveRequest,
    context: &MoveContext<'_>,
) -> Result<DependentMovePlan, MoveError> {
    let mut targets: Vec<(PathBuf, String)> = Vec::new();
    for target in &request.targets {
        if !targets.contains(target) {
            targets.push(target.clone());
        }
    }
    let mut sources: Vec<(PathBuf, String)> = Vec::new();
    for source in &request.sources {
        if !sources.contains(source) {
            sources.push(source.clone());
        }
    }

    // Classify each target once. Unavailable targets yield
    // `target_unavailable` stays with no moves and no target writes.
    let mut plan_targets = Vec::new();
    let mut target_texts = Vec::new();
    for target in &targets {
        let (verdict, text) = classify_target(staged, context, target);
        plan_targets.push(MoveTarget {
            identity: target.clone(),
            verdict,
        });
        target_texts.push(text);
    }
    let any_accepts = plan_targets
        .iter()
        .any(|entry| entry.verdict == TargetVerdict::Accepts);
    let target_verdict = if any_accepts {
        TargetVerdict::Accepts
    } else {
        plan_targets
            .first()
            .map(|entry| entry.verdict)
            .unwrap_or(TargetVerdict::Accepts)
    };

    // Freeze source-to-dependent membership before the first write.
    // Closed sources (and self-targets) are skipped: their dependents
    // stay put until the ordinary close frees them.
    let target_set: BTreeSet<(PathBuf, String)> =
        targets.iter().cloned().collect();
    let mut open_sources: Vec<(PathBuf, String)> = Vec::new();
    let mut skipped_sources = Vec::new();
    for source in &sources {
        if target_set.contains(source) {
            skipped_sources.push(display_identity(source));
            continue;
        }
        let open = staged.get(&source.0).is_some_and(|contents| {
            note_tasks::scan(contents, context.task_settings)
                .tasks()
                .iter()
                .any(|task| {
                    task.block_id.as_deref() == Some(source.1.as_str())
                        && task.status_type.is_open()
                })
        });
        if open {
            open_sources.push(source.clone());
        } else {
            skipped_sources.push(display_identity(source));
        }
    }

    let mut occurrences: BTreeMap<(PathBuf, String), Vec<FrozenOccurrence>> =
        BTreeMap::new();
    let mut frozen_dependents: Vec<OpenDependent> = Vec::new();
    for source in &open_sources {
        let mut only = BTreeSet::new();
        only.insert(source.clone());
        for dependent in find_open_dependents(staged, &only, context) {
            occurrences.entry(source.clone()).or_default().push(
                FrozenOccurrence {
                    path: dependent.path.clone(),
                    block_id: dependent.block_id.clone(),
                    description: dependent.description.clone(),
                    idless_ordinal: idless_title_ordinal(
                        staged,
                        context,
                        &dependent.path,
                        dependent.line_index,
                        &dependent.description,
                    ),
                },
            );
            frozen_dependents.push(dependent);
        }
    }
    // Malformed or uncertain direct children that still name an open
    // source become stayed, warned candidates. The scan stays inside
    // each recognized dependency child.
    for source in &open_sources {
        for candidate in malformed_candidates(staged, context, source) {
            let occs = occurrences.entry(source.clone()).or_default();
            if !occs.iter().any(|occ| {
                occ.path == candidate.path
                    && occ.block_id == candidate.block_id
                    && occ.description == candidate.description
                    && occ.idless_ordinal == candidate.idless_ordinal
            }) {
                occs.push(candidate);
            }
        }
    }
    frozen_dependents.sort();
    frozen_dependents.dedup();

    let mut graph = build_label_graph(staged, context);
    let mut dirty = false;
    let mut minted: BTreeMap<(PathBuf, String, usize), String> =
        BTreeMap::new();
    let mut minted_per_note: BTreeMap<PathBuf, HashSet<String>> =
        BTreeMap::new();
    let mut moved_pairs: BTreeSet<((PathBuf, String), (PathBuf, String))> =
        BTreeSet::new();
    let mut attribution: BTreeMap<(usize, usize), BTreeSet<(PathBuf, String)>> =
        BTreeMap::new();
    let mut minted_moves: BTreeSet<(PathBuf, String)> = BTreeSet::new();
    let mut moved_texts: BTreeMap<(PathBuf, String), String> = BTreeMap::new();
    let mut stayed: Vec<StayedRow> = Vec::new();
    // Private stable locators for each stayed row: the frozen occurrence
    // plus its source, so final public lines relocate through the same
    // occurrence-aware machinery used for mints instead of a first-match
    // description fallback.
    let mut stay_meta: Vec<((PathBuf, String), FrozenOccurrence)> = Vec::new();
    let mut stay_warnings: Vec<StayWarning> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut absorbed: Vec<AbsorbedPlainLink> = Vec::new();
    let mut s_mirror_removals: Vec<((PathBuf, String), (PathBuf, String))> =
        Vec::new();

    for (source_index, source) in open_sources.iter().enumerate() {
        let occs = occurrences.get(source).cloned().unwrap_or_default();
        for occ in &occs {
            if dirty {
                graph = build_label_graph(staged, context);
                dirty = false;
            }
            let located =
                match locate_dependent(staged, context, occ, source, &minted) {
                    LocateOutcome::Found(task) => task,
                    LocateOutcome::Duplicate(task) => {
                        push_stay(
                            &mut stayed,
                            &mut stay_meta,
                            &mut stay_warnings,
                            &occ.path,
                            &task,
                            source,
                            occ,
                            StayReason::MalformedLine,
                            "duplicate block identity; left untouched",
                        );
                        continue;
                    }
                    LocateOutcome::Missing => continue,
                };
            if !located.open {
                continue;
            }
            if context.previous_daily == Some(occ.path.as_path()) {
                push_stay(
                    &mut stayed,
                    &mut stay_meta,
                    &mut stay_warnings,
                    &occ.path,
                    &located,
                    source,
                    occ,
                    StayReason::ReadOnly,
                    "it is in the read-only previous daily note",
                );
                continue;
            }
            if dependent_child_shape(
                staged,
                context,
                &occ.path,
                located.line_index,
            ) != ChildShape::Accepted
            {
                push_stay(
                    &mut stayed,
                    &mut stay_meta,
                    &mut stay_warnings,
                    &occ.path,
                    &located,
                    source,
                    occ,
                    StayReason::MalformedLine,
                    "its DEPENDS ON line is malformed",
                );
                continue;
            }
            if located.block_id.as_ref().is_some_and(|block| {
                targets
                    .iter()
                    .any(|target| *target == (occ.path.clone(), block.clone()))
            }) {
                push_stay(
                    &mut stayed,
                    &mut stay_meta,
                    &mut stay_warnings,
                    &occ.path,
                    &located,
                    source,
                    occ,
                    StayReason::IsTarget,
                    "it is the close target",
                );
                continue;
            }
            let probe_identity = (
                occ.path.clone(),
                located.block_id.clone().unwrap_or_default(),
            );
            let mut accepted: Vec<usize> = Vec::new();
            let mut first_reject: Option<StayReason> = None;
            for (target_index, target) in targets.iter().enumerate() {
                if plan_targets[target_index].verdict != TargetVerdict::Accepts
                {
                    if first_reject.is_none() {
                        first_reject = Some(StayReason::TargetUnavailable);
                    }
                    continue;
                }
                if is_project_internal(
                    &graph,
                    &occ.path,
                    located.block_id.as_deref(),
                    &located.description,
                    target,
                ) {
                    if first_reject.is_none() {
                        first_reject = Some(StayReason::ProjectInternal);
                    }
                    continue;
                }
                if !probe_identity.1.is_empty()
                    && would_cycle(&graph, &probe_identity, source, target)
                {
                    if first_reject.is_none() {
                        first_reject = Some(StayReason::Cycle);
                    }
                    continue;
                }
                accepted.push(target_index);
            }
            if accepted.is_empty() {
                push_stay(
                    &mut stayed,
                    &mut stay_meta,
                    &mut stay_warnings,
                    &occ.path,
                    &located,
                    source,
                    occ,
                    first_reject.unwrap_or(StayReason::TargetUnavailable),
                    "no target could hold it",
                );
                continue;
            }
            // Mint before the rewrite so the edge edit can name D.
            // Untouched candidates are never minted.
            let dependent_block = match located.block_id.clone() {
                Some(block) => block,
                None => {
                    let Some(minted_id) = mint_dependent_id(
                        staged,
                        context,
                        occ,
                        located.line_index,
                        &mut minted_per_note,
                    )?
                    else {
                        push_stay(
                            &mut stayed,
                            &mut stay_meta,
                            &mut stay_warnings,
                            &occ.path,
                            &located,
                            source,
                            occ,
                            StayReason::MalformedLine,
                            "its block id could not be minted",
                        );
                        continue;
                    };
                    minted.insert(
                        (
                            occ.path.clone(),
                            located.description.clone(),
                            occ.idless_ordinal,
                        ),
                        minted_id.clone(),
                    );
                    dirty = true;
                    minted_id
                }
            };
            let dependent = (occ.path.clone(), dependent_block);
            // Relocate after the mint append, then rewrite this
            // source's edge to the accepted targets in authored order.
            // Shared dependents of several sources reach one T edge
            // while each occurrence keeps its own attribution.
            let relocated = locate_dependent(
                staged,
                context,
                &FrozenOccurrence {
                    path: dependent.0.clone(),
                    block_id: Some(dependent.1.clone()),
                    description: located.description.clone(),
                    idless_ordinal: occ.idless_ordinal,
                },
                source,
                &minted,
            );
            let current_line = match relocated {
                LocateOutcome::Found(task) => task.line_index,
                _ => {
                    push_stay(
                        &mut stayed,
                        &mut stay_meta,
                        &mut stay_warnings,
                        &occ.path,
                        &located,
                        source,
                        occ,
                        StayReason::MalformedLine,
                        "its task row could not be relocated",
                    );
                    continue;
                }
            };
            let accepted_targets: Vec<(PathBuf, String)> = accepted
                .iter()
                .map(|index| targets[*index].clone())
                .collect();
            match apply_label_repoint(
                staged,
                context,
                &dependent,
                current_line,
                source,
                &accepted_targets,
            ) {
                Ok(mut kept_warnings) => warnings.append(&mut kept_warnings),
                Err(()) => {
                    push_stay(
                        &mut stayed,
                        &mut stay_meta,
                        &mut stay_warnings,
                        &occ.path,
                        &located,
                        source,
                        occ,
                        StayReason::MalformedLine,
                        "its DEPENDS ON line is malformed",
                    );
                    continue;
                }
            }
            moved_texts
                .entry(dependent.clone())
                .or_insert_with(|| located.description.clone());
            if minted.contains_key(&(
                occ.path.clone(),
                located.description.clone(),
                occ.idless_ordinal,
            )) {
                minted_moves.insert(dependent.clone());
            }
            for target_index in &accepted {
                moved_pairs.insert((
                    dependent.clone(),
                    targets[*target_index].clone(),
                ));
                attribution
                    .entry((source_index, *target_index))
                    .or_default()
                    .insert(dependent.clone());
            }
            // T mirrors, then the dependent rewrite already landed
            // above. S mirrors apply after the MOVED writes below so the
            // MOVED slot still sees S's BLOCKS child; a partial failure
            // leaves S open, so the obligation is duplicated, never lost.
            for target_index in &accepted {
                let target = &targets[*target_index];
                let _ =
                    label_add_blocks_entry(staged, target, &dependent, context);
                let before = absorbed.len();
                absorbed.extend(absorb_plain_links_between(
                    staged,
                    &dependent,
                    target,
                    "source_waits_on_target",
                    context,
                ));
                if absorbed.len() > before {
                    remove_inverse_plain_mirror(
                        staged, context, target, &dependent,
                    );
                }
                let before = absorbed.len();
                absorbed.extend(absorb_plain_links_between(
                    staged,
                    target,
                    &dependent,
                    "target_waits_on_source",
                    context,
                ));
                if absorbed.len() > before {
                    remove_inverse_plain_mirror(
                        staged, context, &dependent, target,
                    );
                }
            }
            s_mirror_removals.push((source.clone(), dependent.clone()));
            dirty = true;
        }
    }

    // Stamp every accepting target that received a move, then write one
    // frozen MOVED line per source and accepting target in authored
    // order. Dependents on each line sort in BK21 order.
    let mut accepting_targets: BTreeSet<usize> = BTreeSet::new();
    for (_, target_index) in attribution.keys() {
        accepting_targets.insert(*target_index);
    }
    for target_index in &accepting_targets {
        stamp_target_dependency_id(staged, &targets[*target_index], context);
    }
    let mut moved_lines = Vec::new();
    let index = context.note_index.with_additional(staged.keys().cloned());
    let mut attribution_ordered: Vec<(usize, usize)> =
        attribution.keys().copied().collect();
    attribution_ordered.sort();
    // Write MOVED lines while S still carries its BLOCKS child so the
    // slot and indent see the documented preimage; empty BLOCKS stubs
    // drop afterwards, once S has no remaining dependents.
    let mut attributed_sources: BTreeSet<usize> = BTreeSet::new();
    for (source_index, target_index) in attribution_ordered {
        attributed_sources.insert(source_index);
        let dependents = attribution
            .get(&(source_index, target_index))
            .cloned()
            .unwrap_or_default();
        let source = &open_sources[source_index];
        let target = &targets[target_index];
        let mut sorted: Vec<String> = dependents
            .iter()
            .map(|dependent| {
                dependency_format::canonical_link(
                    &dependent.0,
                    &dependent.1,
                    &source.0,
                    &index,
                )
            })
            .collect();
        blocks_mod::sort_blocks_links(&mut sorted);
        let target_link = dependency_format::canonical_link(
            &target.0, &target.1, &source.0, &index,
        );
        let Some(contents) = staged.get(&source.0).cloned() else {
            continue;
        };
        let lines = task_status_hooks::logical_lines(&contents);
        let line_refs: Vec<&str> = lines.to_vec();
        let fenced =
            task_status_hooks::fenced_lines(&line_refs, 0..line_refs.len());
        let scan = note_tasks::scan(&contents, context.task_settings);
        let Some(task) = scan
            .tasks()
            .iter()
            .find(|task| task.block_id.as_deref() == Some(source.1.as_str()))
        else {
            continue;
        };
        let slot =
            moved_mod::moved_insert_slot(&line_refs, &fenced, task.line_index);
        // Canonical insertion indent from `docs/task-dependencies.md`
        // §14.17: existing child indent, otherwise parent indent plus one
        // tab. No label-path override.
        let text =
            moved_mod::format_moved_line(&slot.indent, &sorted, &target_link);
        let ending = dependency_format::note_line_ending(&contents);
        let final_newline = dependency_format::has_final_newline(&contents);
        let mut rewritten: Vec<String> =
            lines.iter().map(|line| line.to_string()).collect();
        rewritten.insert(slot.line_index.min(rewritten.len()), text.clone());
        let joined = rewritten.join(ending);
        staged.insert(
            source.0.clone(),
            if final_newline {
                format!("{joined}{ending}")
            } else {
                joined
            },
        );
        moved_lines.push(text);
    }
    for (source, dependent) in &s_mirror_removals {
        remove_blocks_entry(staged, source, dependent, context);
    }
    for source_index in attributed_sources {
        remove_empty_blocks_stub(staged, &open_sources[source_index], context);
    }
    // Keep absorbed report endpoints coherent with the final staged text:
    // the removed LINKS child's historical location stays, but surviving
    // task endpoints relocate to their final lines.
    for report in absorbed.iter_mut() {
        let source_path = PathBuf::from(&report.source.path);
        report.source.line = final_task_line(
            staged,
            context,
            &source_path,
            report.source.block_id.as_deref(),
            report.source.text.clone(),
        );
        let target_path = PathBuf::from(&report.target.path);
        report.target.line = final_task_line(
            staged,
            context,
            &target_path,
            report.target.block_id.as_deref(),
            report.target.text.clone(),
        );
    }

    // Aggregate rows with final staged line numbers.
    let target_order = |target: &(PathBuf, String)| {
        targets
            .iter()
            .position(|entry| entry == target)
            .unwrap_or(usize::MAX)
    };
    let mut moved_rows: Vec<MovedRow> = moved_pairs
        .iter()
        .map(|(dependent, target)| MovedRow {
            path: dependent.0.clone(),
            line: final_task_line(
                staged,
                context,
                &dependent.0,
                Some(dependent.1.as_str()),
                moved_texts.get(dependent).cloned().unwrap_or_default(),
            ),
            block_id: Some(dependent.1.clone()),
            text: moved_texts.get(dependent).cloned().unwrap_or_default(),
            target: target.clone(),
            target_text: target_text_for(&plan_targets, &target_texts, target),
            minted_block_id: minted_moves.contains(dependent),
        })
        .collect();
    moved_rows.sort_by(|left, right| {
        target_order(&left.target)
            .cmp(&target_order(&right.target))
            .then_with(|| {
                left.path
                    .cmp(&right.path)
                    .then_with(|| left.block_id.cmp(&right.block_id))
            })
    });
    // Final stayed lines relocate through the frozen occurrence plus
    // the final minted map, so identical idless titles stay distinct and
    // same-note inserts before them shift the reported line. Bytes are
    // never stamped merely to locate a row.
    let mut stayed_combined: Vec<(
        StayedRow,
        (PathBuf, String),
        FrozenOccurrence,
    )> = stayed
        .into_iter()
        .zip(stay_meta)
        .map(|(mut row, (source, occurrence))| {
            row.line = final_occurrence_line(
                staged,
                context,
                &occurrence,
                &source,
                &minted,
                row.line,
            );
            (row, source, occurrence)
        })
        .collect();
    stayed_combined.sort_by(|left, right| {
        left.0
            .path
            .cmp(&right.0.path)
            .then_with(|| left.0.line.cmp(&right.0.line))
            .then_with(|| left.0.block_id.cmp(&right.0.block_id))
            .then_with(|| left.0.text.cmp(&right.0.text))
            .then_with(|| left.2.idless_ordinal.cmp(&right.2.idless_ordinal))
    });
    let stayed: Vec<StayedRow> =
        stayed_combined.into_iter().map(|(row, _, _)| row).collect();

    let mut repointed: Vec<String> = moved_pairs
        .iter()
        .map(|(dependent, _)| {
            format!("{}#^{}", dependent.0.display(), dependent.1)
        })
        .collect();
    repointed.sort();
    repointed.dedup();
    warnings.sort();
    warnings.dedup();

    Ok(DependentMovePlan {
        dependents: frozen_dependents,
        repointed,
        warnings,
        target_verdict,
        targets: plan_targets,
        moved: moved_rows,
        stayed,
        moved_lines,
        stay_warnings,
        skipped_sources,
        absorbed_plain_links: absorbed,
    })
}

/// Remove the matching plain relation mirror for an absorbed pair.
///
/// After `absorb_plain_links_between` drops a plain LINKS entry between
/// a moved dependent and its target, the inverse `LINKED FROM` entry on
/// the mirror owner still names the linked task. This maintains that
/// mirror in the same LABEL planning pass: remove only the plain
/// relation mirror that resolves to `linked`, preserving labelled
/// relations, mention mirrors, unrelated/unresolved entries, protected
/// history, and malformed content. Malformed mirrors, missing or
/// ambiguous owners, archived or previous-daily owners, and absent
/// mirrors are left alone without failing the move. All writes remain
/// in the provided staged map; no vault scan, config read, or whole-vault
/// reconcile runs here. Merge never calls this: its adapter keeps the
/// shared absorption operation byte-exact with MG21 timing.
fn remove_inverse_plain_mirror(
    staged: &mut BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    mirror_owner: &(PathBuf, String),
    linked: &(PathBuf, String),
) {
    if mirror_owner == linked {
        return;
    }
    if done_archive::is_archive_path(&mirror_owner.0) {
        return;
    }
    if context.previous_daily == Some(mirror_owner.0.as_path()) {
        return;
    }
    let Some(contents) = staged.get(&mirror_owner.0).cloned() else {
        return;
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return;
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let scan = note_tasks::scan(&contents, context.task_settings);
    let mut owner_tasks = scan.tasks().iter().filter(|task| {
        task.block_id.as_deref() == Some(mirror_owner.1.as_str())
    });
    let Some(owner_task) = owner_tasks.next() else {
        return;
    };
    if owner_tasks.next().is_some() {
        return;
    }
    let children = relation_parse::linked_from_children_of(
        &lines,
        &fenced,
        owner_task.line_index,
    );
    if children.is_empty() {
        return;
    }
    if children
        .iter()
        .any(|child| matches!(child.parsed, LinkedFromLine::Malformed))
    {
        return;
    }
    let note_index = context.note_index.with_additional(staged.keys().cloned());
    let mut kept: Vec<(String, Option<String>)> = Vec::new();
    let mut removed_any = false;
    for child in &children {
        let LinkedFromLine::Accepted { entries, .. } = &child.parsed else {
            continue;
        };
        for entry in entries {
            if entry.kind != RelationEntryKind::Relation {
                kept.push((entry.canonical_text(), entry.storage_label()));
                continue;
            }
            if entry.label.is_some() {
                kept.push((entry.canonical_text(), entry.storage_label()));
                continue;
            }
            let resolved = resolve_relation_target_path(
                &mirror_owner.0,
                &entry.target,
                &note_index,
                |path| staged.contains_key(path),
            );
            let matches_linked = resolved.as_ref().is_some_and(|path| {
                *path == linked.0 && entry.block_id == linked.1
            });
            if matches_linked {
                removed_any = true;
                continue;
            }
            let canonical = resolved
                .as_ref()
                .map(|path| {
                    dependency_format::canonical_link(
                        path,
                        &entry.block_id,
                        &mirror_owner.0,
                        &note_index,
                    )
                })
                .unwrap_or_else(|| entry.canonical_text());
            kept.push((canonical, entry.storage_label()));
        }
    }
    if !removed_any {
        return;
    }
    let desired: BTreeSet<(String, Option<String>)> =
        kept.into_iter().collect();
    match plan_linked_from_line(
        &lines,
        &fenced,
        owner_task.line_index,
        &desired,
    ) {
        blocks_mod::BlocksLinePlan::Noop
        | blocks_mod::BlocksLinePlan::Malformed => {}
        blocks_mod::BlocksLinePlan::Edits { edits, .. } => {
            let mut ordered = edits;
            ordered.sort_by(|left, right| {
                let left_index = match left {
                    blocks_mod::BlocksEdit::Insert { line_index, .. }
                    | blocks_mod::BlocksEdit::Replace { line_index, .. }
                    | blocks_mod::BlocksEdit::Remove { line_index } => {
                        *line_index
                    }
                };
                let right_index = match right {
                    blocks_mod::BlocksEdit::Insert { line_index, .. }
                    | blocks_mod::BlocksEdit::Replace { line_index, .. }
                    | blocks_mod::BlocksEdit::Remove { line_index } => {
                        *line_index
                    }
                };
                right_index.cmp(&left_index)
            });
            let mut note_lines: Vec<String> =
                contents.lines().map(str::to_string).collect();
            for edit in ordered {
                match edit {
                    blocks_mod::BlocksEdit::Replace { line_index, text } => {
                        if line_index < note_lines.len() {
                            note_lines[line_index] = text;
                        }
                    }
                    blocks_mod::BlocksEdit::Remove { line_index } => {
                        if line_index < note_lines.len() {
                            note_lines.remove(line_index);
                        }
                    }
                    blocks_mod::BlocksEdit::Insert { line_index, text } => {
                        let at = line_index.min(note_lines.len());
                        note_lines.insert(at, text);
                    }
                }
            }
            staged.insert(
                mirror_owner.0.clone(),
                join_note_lines(&contents, &note_lines),
            );
        }
    }
}

/// Add `dependent` to `owner`'s BLOCKS line for the label path. When
/// the owner already carries a BLOCKS child this delegates to the
/// shared mirror helper; a fresh insert reuses the shared slot indent
/// (`docs/task-dependencies.md` §14.17 canonical tab fallback).
/// Merge keeps the shared helper untouched and byte-identical.
fn label_add_blocks_entry(
    staged: &mut BTreeMap<PathBuf, String>,
    owner: &(PathBuf, String),
    dependent: &(PathBuf, String),
    context: &MoveContext<'_>,
) -> Result<(), MoveError> {
    let blocks_state = staged.get(&owner.0).map(|contents| {
        let lines: Vec<&str> = contents.lines().collect();
        if lines.is_empty() {
            return String::new();
        }
        let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
        let scan = note_tasks::scan(contents, context.task_settings);
        let Some(task) = scan
            .tasks()
            .iter()
            .find(|task| task.block_id.as_deref() == Some(owner.1.as_str()))
        else {
            return String::new();
        };
        blocks_mod::blocks_children_of(&lines, &fenced, task.line_index)
            .first()
            .map(|child| match child.parsed {
                blocks_mod::BlocksLine::Accepted { .. } => "accepted",
                blocks_mod::BlocksLine::Empty => "empty",
                _ => "other",
            })
            .unwrap_or("none")
            .to_string()
    });
    match blocks_state.as_deref() {
        // Shared mirror semantics, including its conservative skips.
        Some("accepted") | Some("other") => {
            return add_blocks_entry(staged, owner, dependent, context);
        }
        Some("empty") => remove_empty_blocks_stub(staged, owner, context),
        _ => {}
    }
    let Some(contents) = staged.get(&owner.0).cloned() else {
        return Ok(());
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return Ok(());
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let scan = note_tasks::scan(&contents, context.task_settings);
    let Some(task) = scan
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(owner.1.as_str()))
    else {
        return Ok(());
    };
    let index = context.note_index.with_additional(staged.keys().cloned());
    let link = dependency_format::canonical_link(
        &dependent.0,
        &dependent.1,
        &owner.0,
        &index,
    );
    let slot = blocks_mod::blocks_insert_slot(&lines, &fenced, task.line_index);
    // Canonical insertion indent only; the empty-stub handling above
    // reuses shared slot behavior instead of a second default rule.
    let text = blocks_mod::format_blocks_line(&slot.indent, &[link]);
    let mut note_lines: Vec<String> =
        contents.lines().map(str::to_string).collect();
    let at = slot.line_index.min(note_lines.len());
    note_lines.insert(at, text);
    staged.insert(owner.0.clone(), join_note_lines(&contents, &note_lines));
    Ok(())
}

/// Drop an empty BLOCKS stub on a source that handed dependents on.
/// The stub carries no blocking information, so removing it once S has
/// no remaining dependents keeps the preimage honest for the conformance
/// vectors. Non-empty, malformed, and untouched sources are left alone.
fn remove_empty_blocks_stub(
    staged: &mut BTreeMap<PathBuf, String>,
    source: &(PathBuf, String),
    context: &MoveContext<'_>,
) {
    let Some(contents) = staged.get(&source.0).cloned() else {
        return;
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return;
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let scan = note_tasks::scan(&contents, context.task_settings);
    let Some(task) = scan
        .tasks()
        .iter()
        .find(|task| task.block_id.as_deref() == Some(source.1.as_str()))
    else {
        return;
    };
    let children =
        blocks_mod::blocks_children_of(&lines, &fenced, task.line_index);
    let Some(child) = children.first() else {
        return;
    };
    if !matches!(child.parsed, blocks_mod::BlocksLine::Empty) {
        return;
    }
    let mut note_lines: Vec<String> =
        contents.lines().map(str::to_string).collect();
    if child.line_index >= note_lines.len() {
        return;
    }
    note_lines.remove(child.line_index);
    staged.insert(source.0.clone(), join_note_lines(&contents, &note_lines));
}

fn target_text_for(
    plan_targets: &[MoveTarget],
    texts: &[String],
    target: &(PathBuf, String),
) -> String {
    plan_targets
        .iter()
        .zip(texts.iter())
        .find(|(entry, _)| entry.identity == *target)
        .map(|(_, text)| text.clone())
        .unwrap_or_default()
}

/// Final one-based task line for a stayed occurrence, relocated through
/// the same occurrence-aware machinery used for mints: id-less rows use
/// their frozen ordinal plus the final minted map, so identical titles
/// stay distinct and same-note inserts shift the reported line. Never
/// stamps an ID merely to locate a row.
fn final_occurrence_line(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    occurrence: &FrozenOccurrence,
    source: &(PathBuf, String),
    minted: &BTreeMap<(PathBuf, String, usize), String>,
    fallback: usize,
) -> usize {
    match locate_dependent(staged, context, occurrence, source, minted) {
        LocateOutcome::Found(task) | LocateOutcome::Duplicate(task) => {
            task.line_index + 1
        }
        LocateOutcome::Missing => fallback,
    }
}

/// Final one-based task line in the staged text, by block id with a
/// description fallback for id-less stayed rows.
fn final_task_line(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    path: &Path,
    block_id: Option<&str>,
    description: String,
) -> usize {
    let Some(contents) = staged.get(path) else {
        return 1;
    };
    let scan = note_tasks::scan(contents, context.task_settings);
    if let Some(block) = block_id
        && let Some(task) = scan
            .tasks()
            .iter()
            .find(|task| task.block_id.as_deref() == Some(block))
    {
        return task.line_index + 1;
    }
    scan.tasks()
        .iter()
        .find(|task| task.description == description)
        .map(|task| task.line_index + 1)
        .unwrap_or(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChildShape {
    Accepted,
    Other,
}

/// Dependency child shape for one task row in the current staged text.
/// Anything but an accepted line with matching link spans is `Other`:
/// malformed, uncertain, empty, or absent.
fn dependent_child_shape(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    path: &Path,
    line_index: usize,
) -> ChildShape {
    let Some(contents) = staged.get(path) else {
        return ChildShape::Other;
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return ChildShape::Other;
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let Some(child) =
        dependency_parse::dependency_child_of(&lines, &fenced, line_index)
    else {
        return ChildShape::Other;
    };
    let dependency_parse::DependencyLine::Accepted { links, .. } =
        &child.parsed
    else {
        return ChildShape::Other;
    };
    let Some(original) = lines.get(child.line_index) else {
        return ChildShape::Other;
    };
    if block_link_spans(original).len() != links.len() {
        return ChildShape::Other;
    }
    // A label move is all-or-nothing for this candidate. Keep the whole
    // Depends-On child untouched when any prerequisite is unresolved or
    // ambiguous; merge retains its separate breadcrumb-preserving policy.
    let index = context.note_index.with_additional(staged.keys().cloned());
    for link in links {
        let Some(identity) = resolve_dependency_identity(
            &index,
            path,
            &link.target,
            &link.block_id,
        ) else {
            return ChildShape::Other;
        };
        let Some(contents) = staged.get(&identity.0) else {
            return ChildShape::Other;
        };
        let matching = note_tasks::scan(contents, context.task_settings)
            .tasks()
            .iter()
            .filter(|task| {
                task.block_id.as_deref() == Some(identity.1.as_str())
            })
            .count();
        if matching != 1 {
            return ChildShape::Other;
        }
    }
    ChildShape::Accepted
}

fn push_stay(
    stayed: &mut Vec<StayedRow>,
    stay_meta: &mut Vec<((PathBuf, String), FrozenOccurrence)>,
    stay_warnings: &mut Vec<StayWarning>,
    path: &Path,
    located: &LocatedTask,
    source: &(PathBuf, String),
    occurrence: &FrozenOccurrence,
    reason: StayReason,
    message: &str,
) {
    let idless_ordinal = if located.block_id.is_none() {
        Some(occurrence.idless_ordinal)
    } else {
        None
    };
    stayed.push(StayedRow {
        path: path.to_path_buf(),
        line: located.line_index + 1,
        block_id: located.block_id.clone(),
        text: located.description.clone(),
        reason,
        idless_ordinal,
    });
    stay_meta.push((source.clone(), occurrence.clone()));
    if matches!(reason, StayReason::MalformedLine | StayReason::ReadOnly) {
        stay_warnings.push(StayWarning {
            code: NOT_MOVED_CODE,
            reason,
            message: format!(
                "“{}” in {} was not moved; {}",
                located.description,
                path.display(),
                message
            ),
        });
    }
}

/// Malformed direct dependents of one source, frozen from the snapshot.
/// Accepted lines are covered by discovery; empty and absent children
/// name no source. Only open tasks qualify; closed dependents are never
/// listed.
fn malformed_candidates(
    staged: &BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    source: &(PathBuf, String),
) -> Vec<FrozenOccurrence> {
    let index = context.note_index.with_additional(staged.keys().cloned());
    let mut candidates = Vec::new();
    for (path, contents) in staged {
        let lines: Vec<&str> = contents.lines().collect();
        if lines.is_empty() {
            continue;
        }
        let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
        let scan = note_tasks::scan(contents, context.task_settings);
        for task in scan.tasks() {
            if !task.status_type.is_open() {
                continue;
            }
            let Some(child) = dependency_parse::dependency_child_of(
                &lines,
                &fenced,
                task.line_index,
            ) else {
                continue;
            };
            if !matches!(
                child.parsed,
                dependency_parse::DependencyLine::Malformed
            ) {
                continue;
            }
            let Some(line) = lines.get(child.line_index) else {
                continue;
            };
            let names_source = block_link_spans(line).iter().any(|span| {
                resolve_dependency_identity(
                    &index,
                    path,
                    &span.target,
                    &span.block_id,
                )
                .as_ref()
                    == Some(source)
            });
            if names_source {
                candidates.push(FrozenOccurrence {
                    path: path.clone(),
                    block_id: task.block_id.clone(),
                    description: task.description.clone(),
                    idless_ordinal: idless_title_ordinal(
                        staged,
                        context,
                        path,
                        task.line_index,
                        &task.description,
                    ),
                });
            }
        }
    }
    candidates.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.block_id.cmp(&right.block_id))
            .then_with(|| left.description.cmp(&right.description))
            .then_with(|| left.idless_ordinal.cmp(&right.idless_ordinal))
    });
    candidates.dedup_by(|right, left| {
        right.path == left.path
            && right.block_id == left.block_id
            && right.description == left.description
            && right.idless_ordinal == left.idless_ordinal
    });
    candidates
}

/// Rewrite one dependent's edge to `source` as its accepted targets in
/// authored order, preserving unrelated prerequisites and keeping
/// unresolvable links verbatim with a warning. Returns plain-string
/// warnings, or `Err(())` when the child is no longer safely rewritable.
fn apply_label_repoint(
    staged: &mut BTreeMap<PathBuf, String>,
    context: &MoveContext<'_>,
    dependent: &(PathBuf, String),
    line_index: usize,
    source: &(PathBuf, String),
    accepted: &[(PathBuf, String)],
) -> Result<Vec<String>, ()> {
    let Some(contents) = staged.get(&dependent.0).cloned() else {
        return Err(());
    };
    let lines: Vec<&str> = contents.lines().collect();
    if lines.is_empty() {
        return Err(());
    }
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    let scan = note_tasks::scan(&contents, context.task_settings);
    let task = scan
        .tasks()
        .iter()
        .find(|task| {
            task.line_index == line_index
                && task.block_id.as_deref() == Some(dependent.1.as_str())
        })
        .or_else(|| {
            scan.tasks().iter().find(|task| {
                task.block_id.as_deref() == Some(dependent.1.as_str())
            })
        });
    let Some(task) = task else {
        return Err(());
    };
    if !task.status_type.is_open() {
        return Err(());
    }
    let task_line_index = task.line_index;
    let Some(child) =
        dependency_parse::dependency_child_of(&lines, &fenced, task_line_index)
    else {
        return Err(());
    };
    let dependency_parse::DependencyLine::Accepted { links, .. } =
        &child.parsed
    else {
        return Err(());
    };
    let original_child = lines.get(child.line_index).unwrap_or(&"").to_string();
    let spans = block_link_spans(&original_child);
    if spans.len() != links.len() {
        return Err(());
    }
    let index = context.note_index.with_additional(staged.keys().cloned());
    let mut ordered: Vec<(PathBuf, String)> = Vec::new();
    let mut seen: BTreeSet<(PathBuf, String)> = BTreeSet::new();
    let mut link_texts = Vec::new();
    let mut warnings = Vec::new();
    let mut has_unresolved = false;
    for (link, span) in links.iter().zip(&spans) {
        let Some(resolved) = resolve_dependency_identity(
            &index,
            &dependent.0,
            &link.target,
            &link.block_id,
        ) else {
            has_unresolved = true;
            link_texts.push(
                original_child[span.full_start..span.full_end].to_string(),
            );
            warnings.push(format!(
                "kept unresolved or ambiguous dependency [[{}#^{}]] on {}#^{}",
                link.target,
                link.block_id,
                dependent.0.display(),
                dependent.1,
            ));
            continue;
        };
        if resolved == *source {
            for target in accepted {
                if seen.insert(target.clone()) {
                    link_texts.push(dependency_format::canonical_link(
                        &target.0,
                        &target.1,
                        &dependent.0,
                        &index,
                    ));
                    ordered.push(target.clone());
                }
            }
            continue;
        }
        if seen.insert(resolved.clone()) {
            link_texts.push(dependency_format::canonical_link(
                &resolved.0,
                &resolved.1,
                &dependent.0,
                &index,
            ));
            ordered.push(resolved);
        }
    }
    if link_texts.is_empty() {
        return Err(());
    }
    let mut note_lines: Vec<String> =
        contents.lines().map(str::to_string).collect();
    note_lines[child.line_index] =
        task_status_hooks::rebuild_child_line(&original_child, &link_texts);
    let task_line =
        note_lines.get(task_line_index).cloned().unwrap_or_default();
    let metadata = task_status_hooks::task_metadata(
        &task_line,
        Some(dependent.1.as_str()),
    );
    let kept_field_ids = rebuild_depends_on_ids(
        staged,
        context,
        &ordered,
        &metadata.depends_on,
        has_unresolved,
    );
    let updated_task_line = task_status_hooks::set_task_fields(
        &task_line,
        metadata.task_id.as_deref(),
        &kept_field_ids,
    );
    note_lines[task_line_index] = updated_task_line;
    staged.insert(dependent.0.clone(), join_note_lines(&contents, &note_lines));
    warnings.sort();
    warnings.dedup();
    Ok(warnings)
}
