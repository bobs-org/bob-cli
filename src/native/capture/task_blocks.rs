//! Batch-level parent-task block tracking for `bob capture`.
//!
//! Every sub-bullet item reports its parent through a [`TaskBlockRef`].
//! [`plan_capture_batch`](super::plan_capture_batch) owns a
//! [`TaskBlockTracker`] that forwards parent positions across items and
//! reports each distinct parent once, in first-touch order, in its final
//! state, with the cumulative diff against the note before the capture.
use super::*;

use crate::native::{
    capture_language::notebook::notebook_note_text,
    task_merge::{place_lines, MergeTargetDescriptor},
};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// Informational role a capture played for one task block, in
/// first-touch order. The app does not depend on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum TaskBlockRole {
    SubBullet,
    TagEdited,
    SaseBlockEdited,
    Snoozed,
    Dependency,
    DependencyTarget,
    DependencyDropped,
    Completed,
    Unblocked,
    KeepMoving,
    RelationSuccessor,
    RelationSource,
    NotePull,
    MergeTarget,
    MergeSource,
    Moved,
    MovedDependent,
}

/// One sub-bullet touch of a parent task. `line` is the 0-based parent
/// line in that item's post-state text. This type is never serialized;
/// [`PlannedCaptureItem`](super::PlannedCaptureItem) carries it only so
/// the batch loop can feed the tracker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TaskBlockRef {
    pub(super) target: PathBuf,
    pub(super) relative_target: String,
    pub(super) route: String,
    pub(super) line: usize,
    pub(super) block_id: Option<String>,
    pub(super) role: TaskBlockRole,
}

/// One project-note move landing: typed identity carried from project
/// planning into the batch loop so tracked roots remap before ordinary
/// same-note forwarding can declare them lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProjectMoveLanding {
    pub(super) source: PathBuf,
    pub(super) dest: PathBuf,
    pub(super) dest_relative: String,
    pub(super) dest_route: String,
    pub(super) old_block_id: Option<String>,
    pub(super) new_block_id: Option<String>,
    pub(super) old_line: usize,
    pub(super) new_line: usize,
}

/// One parent tracked across the batch: its current 0-based line in the
/// latest post-state text, plus the identity needed to re-find it after
/// rewrites and to render the final block.
struct TrackedTaskBlock {
    target: PathBuf,
    relative_target: String,
    route: String,
    current: usize,
    block_id: Option<String>,
    roles: Vec<TaskBlockRole>,
    origin: Option<TrackedTaskBlockOrigin>,
}

/// The source identity and locator used to build a moved task's before-image.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TrackedTaskBlockOrigin {
    target: PathBuf,
    block_id: String,
    relative_target: String,
    line: usize,
}

/// Batch-scoped tracker for parent-task blocks across route notes. Feed
/// every item in order (with a pre-item snapshot of each tracked target),
/// then call [`finish`](Self::finish) with the planner.
pub(super) struct TaskBlockTracker {
    tracked: Vec<TrackedTaskBlock>,
    settings: note_tasks::NoteTaskSettings,
    /// Merge provenance by absolute note path and 0-based final line.
    /// Carried through same-note edits via Myers mapping; never derived
    /// by text search. Distinct from `TrackedTaskBlockOrigin` (moved_from).
    merge_origins: HashMap<PathBuf, BTreeMap<usize, String>>,
}

impl TaskBlockTracker {
    pub(super) fn new(settings: note_tasks::NoteTaskSettings) -> Self {
        Self {
            tracked: Vec::new(),
            settings,
            merge_origins: HashMap::new(),
        }
    }

    /// Record merge line origins that landed in this item's post-state
    /// text. Origins are already in current staged coordinates; existing
    /// entries were forwarded through this item's edits by
    /// [`track_item`](Self::track_item) before this call.
    pub(super) fn track_merge_origins(
        &mut self,
        bob_dir: &Path,
        origins: &[crate::native::task_merge::MergeLineOrigin],
    ) {
        for origin in origins {
            // Section destinations never produce task-block origins.
            // The engine still reports them; the adapter filters by only
            // feeding task/drawer targets, but guard here as well by
            // requiring the line to be inside a task block at finish.
            let absolute = bob_dir.join(&origin.path);
            self.merge_origins
                .entry(absolute)
                .or_default()
                .entry(origin.line)
                .or_insert_with(|| origin.origin.clone());
        }
    }

    /// Forward existing merge origins through this item's same-note
    /// edits using actual Myers mapping with deterministic Replace
    /// pairing. Only notes the item changed pay for a map; inserted
    /// lines gain no origin, deleted lines drop theirs.
    fn forward_merge_origins(
        &mut self,
        planner: &CaptureBatchPlanner,
        pre: &HashMap<PathBuf, Option<String>>,
    ) {
        if self.merge_origins.is_empty() {
            return;
        }
        let mut remapped: HashMap<PathBuf, BTreeMap<usize, String>> =
            HashMap::new();
        for (target, lines) in std::mem::take(&mut self.merge_origins) {
            let Some(pre_entry) = pre.get(&target) else {
                // Untracked note (or remapped destination without a pre
                // snapshot): keep positions; the ref merge below will
                // re-anchor or the finish lookup will miss harmlessly.
                remapped.insert(target, lines);
                continue;
            };
            let pre_text = pre_entry.clone();
            let post_text = planner.peek_text(&target);
            let (Some(pre_text), Some(post_text)) = (pre_text, post_text)
            else {
                remapped.insert(target, lines);
                continue;
            };
            let kept = forward_line_marks(&pre_text, &post_text, lines);
            remapped.insert(target, kept);
        }
        self.merge_origins = remapped;
    }

    /// Targets currently tracked, for the caller to snapshot before
    /// planning the next item.
    fn tracked_targets(&self) -> Vec<PathBuf> {
        let mut seen = std::collections::BTreeSet::new();
        let mut targets = Vec::new();
        for tracked in &self.tracked {
            if seen.insert(tracked.target.clone()) {
                targets.push(tracked.target.clone());
            }
        }
        targets
    }

    /// Snapshot the staged text of every tracked target. Call before
    /// planning each item; pass the map to
    /// [`track_item`](Self::track_item) afterwards.
    pub(super) fn snapshot_pre(
        &self,
        planner: &CaptureBatchPlanner,
    ) -> HashMap<PathBuf, Option<String>> {
        self.tracked_targets()
            .into_iter()
            .map(|target| {
                let text = planner.peek_text(&target);
                (target, text)
            })
            .collect()
    }

    /// Forward tracked parents whose note changed, then merge this item's
    /// refs. Only notes the item actually changed pay for a Myers map.
    pub(super) fn track_item(
        &mut self,
        planner: &CaptureBatchPlanner,
        pre: &HashMap<PathBuf, Option<String>>,
        refs: Vec<TaskBlockRef>,
    ) {
        self.forward_merge_origins(planner, pre);
        // Group tracked indices by target so each changed note maps once.
        let mut by_target: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
        for (index, tracked) in self.tracked.iter().enumerate() {
            by_target
                .entry(tracked.target.clone())
                .or_default()
                .push(index);
        }
        for (target, indices) in by_target {
            // Remapped project-move destinations have no pre snapshot
            // (the dest was untracked before this item); the remap already
            // set their landing lines, so keep positions without Myers.
            let pre_entry = pre.get(&target);
            if pre_entry.is_none() {
                continue;
            }
            let pre_text = pre_entry.and_then(|text| text.clone());
            let post_text = planner.peek_text(&target);
            let (Some(pre_text), Some(post_text)) = (pre_text, post_text)
            else {
                // A tracked note should stay loaded; a missing side means
                // a planner bug. Keep positions rather than guess.
                debug_assert!(
                    false,
                    "tracked task note missing before/after text"
                );
                continue;
            };
            if pre_text == post_text {
                continue;
            }
            let pre_lines: Vec<&str> = pre_text.lines().collect();
            let post_lines: Vec<&str> = post_text.lines().collect();
            let (old_to_new, _) = line_maps(&pre_lines, &post_lines);
            let post_scan = note_tasks::scan(&post_text, &self.settings);
            let mut drop_block = Vec::new();
            for index in indices {
                let tracked = &mut self.tracked[index];
                if let Some(mapped) = old_to_new.get(&tracked.current) {
                    tracked.current = *mapped;
                    continue;
                }
                // The task line was rewritten: re-find by block ID, then
                // by identical bytes, else drop.
                if let Some(found) =
                    tracked.block_id.as_deref().and_then(|id| {
                        match post_scan.by_block_id(id) {
                            BlockIdLookup::Found(task) => Some(task.line_index),
                            _ => None,
                        }
                    })
                {
                    tracked.current = found;
                } else if let Some(moved) = find_moved_task_line(
                    pre_lines.get(tracked.current).copied(),
                    &post_lines,
                    &post_scan,
                    tracked.current,
                ) {
                    tracked.current = moved;
                } else {
                    debug_assert!(
                        false,
                        "tracked task headline lost without a ref"
                    );
                    drop_block.push(index);
                }
            }
            // Remove dropped blocks (indices descending to keep positions).
            for index in drop_block.into_iter().rev() {
                self.tracked.remove(index);
            }
        }
        self.merge_or_start(refs);
    }

    /// Forward tracked task roots through the successor post-pass. That
    /// pass changes task lines and can insert child log rows, but it does
    /// not reorder task roots. Match each tracked row by its ordinal among
    /// same-indentation tasks so ID-less rows keep their identity without
    /// relying on title text or stale physical line numbers.
    pub(super) fn track_successor_post_pass(
        &mut self,
        planner: &CaptureBatchPlanner,
        pre: &HashMap<PathBuf, Option<String>>,
    ) {
        self.forward_merge_origins(planner, pre);
        let mut by_target: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
        for (index, tracked) in self.tracked.iter().enumerate() {
            by_target
                .entry(tracked.target.clone())
                .or_default()
                .push(index);
        }

        for (target, indices) in by_target {
            let Some(Some(pre_text)) = pre.get(&target) else {
                continue;
            };
            let Some(post_text) = planner.peek_text(&target) else {
                debug_assert!(
                    false,
                    "tracked task note missing after successor post-pass"
                );
                continue;
            };
            if pre_text == &post_text {
                continue;
            }
            let pre_scan = note_tasks::scan(pre_text, &self.settings);
            let post_scan = note_tasks::scan(&post_text, &self.settings);
            for index in indices {
                let tracked = &mut self.tracked[index];
                let Some(pre_task) = pre_scan.task_at(tracked.current) else {
                    debug_assert!(
                        false,
                        "tracked task line is not a task before successor post-pass"
                    );
                    continue;
                };
                let indentation = pre_task.indentation.as_str();
                let Some(ordinal) = pre_scan
                    .tasks()
                    .iter()
                    .filter(|task| task.indentation == indentation)
                    .position(|task| task.line_index == tracked.current)
                else {
                    debug_assert!(
                        false,
                        "tracked task ordinal missing before post-pass"
                    );
                    continue;
                };
                if let Some(post_task) = post_scan
                    .tasks()
                    .iter()
                    .filter(|task| task.indentation == indentation)
                    .nth(ordinal)
                {
                    tracked.current = post_task.line_index;
                } else if let Some(found) = tracked
                    .block_id
                    .as_deref()
                    .and_then(|id| match post_scan.by_block_id(id) {
                        BlockIdLookup::Found(task) => Some(task.line_index),
                        _ => None,
                    })
                {
                    tracked.current = found;
                } else {
                    debug_assert!(
                        false,
                        "tracked task root disappeared during successor post-pass"
                    );
                }
            }
        }
    }

    /// One project-note move landing for tracker forwarding: a moved
    /// root's absolute source/destination, its 1-based old/new lines, and
    /// its preserved block ID. Runs per item before ordinary forwarding
    /// so remapped entries have valid pre/post handling.
    pub(super) fn remap_project_moves(
        &mut self,
        planner: &CaptureBatchPlanner,
        moves: &[ProjectMoveLanding],
    ) {
        if moves.is_empty() {
            return;
        }
        // Cache destination scans so carried descendants (children inside
        // a moved block) follow their block ID without extra vault scans.
        let mut dest_scans: HashMap<PathBuf, note_tasks::NoteTaskScan> =
            HashMap::new();
        for tracked in &mut self.tracked {
            // Exact root match first: same source note and same block ID
            // (or same ID-less line).
            if let Some(movement) = moves.iter().find(|movement| {
                tracked.target == movement.source
                    && match movement.old_block_id.as_deref() {
                        Some(id) => tracked.block_id.as_deref() == Some(id),
                        None => {
                            tracked.block_id.is_none()
                                && tracked.current
                                    == movement.old_line.saturating_sub(1)
                        }
                    }
            }) {
                tracked.target = movement.dest.clone();
                tracked.relative_target = movement.dest_relative.clone();
                tracked.route = movement.dest_route.clone();
                tracked.current = movement.new_line.saturating_sub(1);
                tracked.block_id = movement.new_block_id.clone();
                continue;
            }
            // Carried descendants: a tracked block ID that left its source
            // now lives in a project-move destination. Follow it there so
            // previously touched children inside the moved block keep
            // first-touch roles and cumulative reporting.
            let Some(tracked_id) = tracked.block_id.clone() else {
                continue;
            };
            for movement in moves {
                if tracked.target != movement.source {
                    continue;
                }
                let Some(dest_text) = planner.peek_text(&movement.dest) else {
                    continue;
                };
                let scan = dest_scans
                    .entry(movement.dest.clone())
                    .or_insert_with(|| {
                        let settings = self.settings.clone();
                        note_tasks::scan(&dest_text, &settings)
                    });
                let found = match scan.by_block_id(&tracked_id) {
                    BlockIdLookup::Found(task) => Some(task.line_index),
                    _ => None,
                };
                if let Some(line) = found {
                    tracked.target = movement.dest.clone();
                    tracked.relative_target = movement.dest_relative.clone();
                    tracked.route = movement.dest_route.clone();
                    tracked.current = line;
                    break;
                }
            }
        }
    }

    /// Forward tracked parents through transfer `>` moves: an entry
    /// pointing at a transferred task follows it to the destination note.
    /// Runs per item before ordinary forwarding so moved blocks keep
    /// their roles instead of tripping the lost-headline guard.
    pub(super) fn remap_transfer_moves(
        &mut self,
        bob_dir: &Path,
        moves: &[super::transfer::TransferMoveJson],
        refs: &[TaskBlockRef],
    ) {
        if moves.is_empty() {
            return;
        }
        for tracked in &mut self.tracked {
            let Some(movement) = moves.iter().find(|movement| {
                let source_abs = bob_dir.join(&movement.source_path);
                let Some(old_id) = movement.old_block_id.as_deref() else {
                    return false;
                };
                tracked.target == source_abs
                    && tracked.block_id.as_deref() == Some(old_id)
            }) else {
                continue;
            };
            let dest_abs = bob_dir.join(&movement.destination_path);
            let Some(new_id) = movement.new_block_id.clone() else {
                continue;
            };
            let Some(landing) = refs.iter().find(|reference| {
                reference.target == dest_abs
                    && reference.block_id.as_deref() == Some(new_id.as_str())
                    && reference.role == TaskBlockRole::Moved
            }) else {
                continue;
            };
            tracked.target = dest_abs.clone();
            tracked.relative_target = movement.destination_path.clone();
            tracked.route = movement
                .destination_path
                .strip_suffix(".md")
                .unwrap_or(&movement.destination_path)
                .to_string();
            tracked.current = landing.line;
            if tracked.origin.is_none()
                && let Some(old_id) = movement.old_block_id.as_ref()
            {
                tracked.origin = Some(TrackedTaskBlockOrigin {
                    target: bob_dir.join(&movement.source_path),
                    block_id: old_id.clone(),
                    relative_target: movement.source_path.clone(),
                    line: movement.source_line,
                });
            }
            tracked.block_id = Some(new_id);
        }
    }

    /// Attach source metadata to refs introduced by this transfer item.
    /// Existing tracked blocks receive their origin while being remapped
    /// above; this covers a moved task that was first touched by the move.
    pub(super) fn mark_transfer_move_origins(
        &mut self,
        bob_dir: &Path,
        moves: &[super::transfer::TransferMoveJson],
    ) {
        for tracked in &mut self.tracked {
            if tracked.origin.is_some() {
                continue;
            }
            let Some(movement) = moves.iter().find(|movement| {
                bob_dir.join(&movement.destination_path) == tracked.target
                    && movement.new_block_id.as_deref()
                        == tracked.block_id.as_deref()
            }) else {
                continue;
            };
            let Some(old_id) = movement.old_block_id.as_ref() else {
                continue;
            };
            tracked.origin = Some(TrackedTaskBlockOrigin {
                target: bob_dir.join(&movement.source_path),
                block_id: old_id.clone(),
                relative_target: movement.source_path.clone(),
                line: movement.source_line,
            });
        }
    }

    /// Forward tracked parents through answered inbox-route moves: an
    /// entry pointing at a routed task follows it to the destination
    /// note, landing on its final line with its new block ID. Entries
    /// for untouched tasks are left alone. Runs after the route stage
    /// stages its postimages and before [`finish`](Self::finish), so the
    /// final re-extraction reports the destination path and lines.
    pub(super) fn remap_routed_tasks(&mut self, moves: &[RoutedTaskMove]) {
        if moves.is_empty() {
            return;
        }
        for tracked in &mut self.tracked {
            let Some(movement) = moves.iter().find(|movement| {
                tracked.target == movement.source
                    && match movement.old_block_id.as_deref() {
                        Some(id) => tracked.block_id.as_deref() == Some(id),
                        None => {
                            tracked.block_id.is_none()
                                && tracked.current
                                    == movement.old_line.saturating_sub(1)
                        }
                    }
            }) else {
                continue;
            };
            tracked.target = movement.dest.clone();
            tracked.relative_target = movement.dest_relative.clone();
            tracked.route = movement.dest_route.clone();
            tracked.current = movement.new_line.saturating_sub(1);
            tracked.block_id = movement.new_block_id.clone();
        }
    }

    /// Forward tracked task lines and merge provenance through a final
    /// note-local settle. The settle line map is zero-based and describes
    /// the staged text immediately before and after this post-pass.
    pub(super) fn remap_settled_note(
        &mut self,
        target: &Path,
        line_map: &BTreeMap<usize, usize>,
    ) {
        for tracked in &mut self.tracked {
            if tracked.target == target
                && let Some(mapped) = line_map.get(&tracked.current)
            {
                tracked.current = *mapped;
            }
        }

        let Some(origins) = self.merge_origins.remove(target) else {
            return;
        };
        let mut remapped = BTreeMap::new();
        for (line, origin) in origins {
            if let Some(mapped) = line_map.get(&line) {
                remapped.entry(*mapped).or_insert(origin);
            }
        }
        if !remapped.is_empty() {
            self.merge_origins.insert(target.to_path_buf(), remapped);
        }
    }

    /// Fold refs into tracked blocks by post-state target+line, or start
    /// a new tracked parent.
    fn merge_or_start(&mut self, refs: Vec<TaskBlockRef>) {
        for item in refs {
            if let Some(tracked) = self.tracked.iter_mut().find(|entry| {
                entry.target == item.target && entry.current == item.line
            }) {
                if !tracked.roles.contains(&item.role) {
                    tracked.roles.push(item.role);
                }
                continue;
            }
            self.tracked.push(TrackedTaskBlock {
                target: item.target,
                relative_target: item.relative_target,
                route: item.route,
                current: item.line,
                block_id: item.block_id,
                roles: vec![item.role],
                origin: None,
            });
        }
    }

    /// Re-extract every tracked parent from its final staged text and diff
    /// it against its pre-batch bytes. Each note text is read once, however
    /// many of its tasks are tracked; Myers runs once per note pair.
    pub(super) fn finish(
        self,
        planner: &CaptureBatchPlanner,
        clip_lines: &super::clip_blocks::ClipLineTracker,
        todos: &mut StagedTodos,
        preview_marks: &mut PreviewMarks,
    ) -> Vec<TaskBlockJson> {
        let settings = &self.settings;
        // A moved task's before-image is in the note it came from, which can
        // be a tracked note too.
        let mut originals: HashMap<PathBuf, NoteSnapshot<'_>> = HashMap::new();
        for tracked in &self.tracked {
            let origin = tracked.origin.as_ref().map(|origin| &origin.target);
            for path in std::iter::once(&tracked.target).chain(origin) {
                if !originals.contains_key(path)
                    && let Some((original, _)) = planner.loaded(path)
                {
                    let snapshot = NoteSnapshot::new(original, settings);
                    originals.insert(path.clone(), snapshot);
                }
            }
        }
        // Group tracked blocks by target so each final note is read once,
        // carrying the global first-touch ordinal so output restores batch
        // order rather than path order.
        let mut by_target: BTreeMap<PathBuf, Vec<(usize, TrackedTaskBlock)>> =
            BTreeMap::new();
        for (ordinal, tracked) in self.tracked.into_iter().enumerate() {
            by_target
                .entry(tracked.target.clone())
                .or_default()
                .push((ordinal, tracked));
        }
        let mut ordered: Vec<(usize, TaskBlockJson)> = Vec::new();
        for (target, group) in by_target {
            // `group` preserves first-touch order within the note because it
            // was built by iterating `tracked` in order.
            let (Some(original), Some((_, final_text))) =
                (originals.get(&target), planner.loaded(&target))
            else {
                debug_assert!(false, "tracked task note was never loaded");
                continue;
            };
            let final_note = NoteSnapshot::new(final_text, settings);
            let (_, new_to_old) = line_maps(&original.lines, &final_note.lines);
            let first_of_note = ordered.len();
            for (ordinal, tracked) in group {
                let Some(final_task) =
                    final_note.scan.task_at(tracked.current).or_else(|| {
                        // The forwarded line should be a task; fall back to
                        // a block-ID lookup before giving up.
                        tracked.block_id.as_deref().and_then(|id| {
                            match final_note.scan.by_block_id(id) {
                                BlockIdLookup::Found(task) => Some(task),
                                _ => None,
                            }
                        })
                    })
                else {
                    debug_assert!(false, "tracked task headline is not a task");
                    continue;
                };
                // Use the resolved final task's line (usually the tracked
                // line) so a block-ID fallback still reports the right
                // block.
                let final_line = final_task.line_index;
                let Some(final_range) = final_note.block_range(final_task)
                else {
                    debug_assert!(false, "task block range missing");
                    continue;
                };
                let final_start = final_range.start;
                let final_block = final_note.block(final_range.clone());
                let final_depths = final_note.final_depths(final_range);
                let before = match tracked.origin.as_ref() {
                    Some(origin) => BeforeBlock::moved(
                        originals.get(&origin.target),
                        &origin.block_id,
                    ),
                    None => BeforeBlock::in_place(
                        original,
                        &final_note,
                        new_to_old.get(&final_line).copied(),
                        final_line,
                        tracked.block_id.as_deref(),
                    ),
                };
                let Some(BeforeBlock { side, created }) = before else {
                    continue;
                };
                let (before_block, before_depths) = side
                    .as_ref()
                    .map(|(note, range)| {
                        (
                            note.block(range.clone()),
                            note.before_depths(range.clone()),
                        )
                    })
                    .unwrap_or_default();
                let mut lines = pair_lines(
                    &before_block,
                    &before_depths,
                    &final_block,
                    &final_depths,
                    created,
                );
                // Attach merge origins by final line index, never by text
                // search. Rows with `Removed` change have no final line.
                // Only lines actually landed from a merge are in the map;
                // T's own rows, mirrors, tombstones, and Pomodoro lines
                // stay without an origin. Deterministic for duplicate text.
                if let Some(origins) = self.merge_origins.get(&target) {
                    let mut final_index = 0usize;
                    for row in lines.iter_mut() {
                        if row.change == BlockLineChange::Removed {
                            continue;
                        }
                        if final_index < final_block.len() {
                            let absolute = final_start + final_index;
                            if let Some(origin) = origins.get(&absolute) {
                                row.origin = Some(origin.clone());
                            }
                        }
                        final_index += 1;
                    }
                }
                attach_clip_marks(
                    &mut lines,
                    final_start,
                    clip_lines.marks_for(&target),
                );
                // Marks resolve against the same snapshots: removed rows
                // read the before note, every other row the final note.
                // Pomodoro and record previews share this line model but
                // never mark non-task headings.
                let before_side = side.map(|(note, range)| BlockSide {
                    note,
                    start: range.start,
                });
                let after_side = Some(BlockSide {
                    note: &final_note,
                    start: final_start,
                });
                annotate_req_lines(&mut lines, before_side, after_side);
                annotate_drawer_lines(&mut lines, before_side, after_side);
                annotate_answer_lines(&mut lines, before_side, after_side);
                ordered.push((
                    ordinal,
                    TaskBlockJson {
                        relative_target: tracked.relative_target,
                        route: tracked.route,
                        line: final_line + 1,
                        block_id: final_task.block_id.clone(),
                        text: final_task.description.clone(),
                        status_symbol: final_task.status_symbol,
                        status_name: final_task.status_name.clone(),
                        created,
                        roles: tracked.roles,
                        moved_from: tracked.origin.map(|origin| {
                            TaskBlockMovedFromJson {
                                relative_target: origin.relative_target,
                                line: origin.line,
                            }
                        }),
                        lines,
                    },
                ));
            }
            let final_scan = std::rc::Rc::new(final_note.scan);
            todos.mark_blocks(
                &target,
                final_text,
                std::rc::Rc::clone(&final_scan),
                settings,
                ordered[first_of_note..].iter_mut().map(|(_, block)| block),
            );
            let cached_todos = todos
                .cached_note(&target, final_text)
                .map(|(_, cached)| cached);
            preview_marks.mark_task_blocks(
                &target,
                final_text,
                final_scan,
                cached_todos,
                ordered[first_of_note..].iter_mut().map(|(_, block)| block),
            );
        }
        ordered.sort_by_key(|(ordinal, _)| *ordinal);
        ordered.into_iter().map(|(_, block)| block).collect()
    }
}

/// What a tracked task looked like before the batch.
struct BeforeBlock<'a> {
    /// The note and the block's lines in it. A task without one is all new.
    side: Option<(&'a NoteSnapshot<'a>, std::ops::Range<usize>)>,
    created: bool,
}

impl<'a> BeforeBlock<'a> {
    const CREATED: Self = Self {
        side: None,
        created: true,
    };

    /// `task`'s block in `note`.
    fn of(
        note: &'a NoteSnapshot<'a>,
        task: &note_tasks::NoteTask,
    ) -> Option<Self> {
        let range = note.block_range(task);
        debug_assert!(range.is_some(), "original task block range missing");
        Some(Self {
            side: Some((note, range?)),
            created: false,
        })
    }

    /// The before-image of a task that moved here from `source`. The move
    /// explains it even when its old lines are not found.
    fn moved(
        source: Option<&'a NoteSnapshot<'a>>,
        block_id: &str,
    ) -> Option<Self> {
        let side = source.and_then(|note| {
            let BlockIdLookup::Found(task) = note.scan.by_block_id(block_id)
            else {
                return None;
            };
            Some((note, note.block_range(task)?))
        });
        Some(Self {
            side,
            created: false,
        })
    }

    /// The before-image of the task on `final_line`, which `mapped` is in the
    /// original when the whole-note diff kept the line. `None` means skip the
    /// block.
    fn in_place(
        original: &'a NoteSnapshot<'a>,
        final_note: &NoteSnapshot<'_>,
        mapped: Option<usize>,
        final_line: usize,
        block_id: Option<&str>,
    ) -> Option<Self> {
        if let Some(task) = mapped.and_then(|line| original.scan.task_at(line))
        {
            return Self::of(original, task);
        }
        let wanted = final_note.lines.get(final_line).copied();
        let before = Self::unmapped(original, wanted, final_line, block_id);
        debug_assert!(
            before.is_some() || mapped.is_none(),
            "mapped task line is not a task"
        );
        before
    }

    /// The before-image of a task line with no whole-note mapping: a missing
    /// block ID means the parent was created by this batch; otherwise prefer
    /// the block-ID task, falling back to the nearest identical task line.
    /// `None` means skip the block.
    fn unmapped(
        original: &'a NoteSnapshot<'a>,
        wanted: Option<&str>,
        final_line: usize,
        block_id: Option<&str>,
    ) -> Option<Self> {
        if let Some(id) = block_id {
            match original.scan.by_block_id(id) {
                BlockIdLookup::Missing => return Some(Self::CREATED),
                BlockIdLookup::Found(task) => return Self::of(original, task),
                BlockIdLookup::Duplicate(_)
                | BlockIdLookup::NotATask { .. } => {
                    // Fall through to the identical-bytes search.
                }
            }
        }
        let Some(found) = find_moved_task_line(
            wanted,
            &original.lines,
            &original.scan,
            final_line,
        ) else {
            // An ID-less line with no pre-image is a task this batch
            // created (dependency captures report new dependents without a
            // user-authored ID): empty before, created after.
            if block_id.is_none() {
                return Some(Self::CREATED);
            }
            debug_assert!(false, "task block has no before match");
            return None;
        };
        let Some(task) = original.scan.task_at(found) else {
            debug_assert!(false, "identical task line is not a task");
            return None;
        };
        Self::of(original, task)
    }
}

/// Carry the refs to `target`'s tasks without a block ID through one more
/// write of the same item, as [`TaskBlockTracker::track_item`] does between
/// items. A task line the write replaced is dropped: that write reports the
/// task itself.
pub(super) fn forward_idless_refs(
    refs: &mut Vec<TaskBlockRef>,
    target: &Path,
    pre_text: &str,
    post_text: &str,
) {
    let idless =
        |item: &TaskBlockRef| item.block_id.is_none() && item.target == target;
    if !refs.iter().any(idless) {
        return;
    }
    let pre_lines: Vec<&str> = pre_text.lines().collect();
    let post_lines: Vec<&str> = post_text.lines().collect();
    let (old_to_new, _) = line_maps(&pre_lines, &post_lines);
    refs.retain_mut(|item| {
        if !idless(item) {
            return true;
        }
        let Some(line) = old_to_new.get(&item.line) else {
            return false;
        };
        item.line = *line;
        true
    });
}

/// Exact-text fallback for a task line Myers left unmapped: search the
/// other snapshot's task lines for the same bytes. Nearest to the hint
/// wins; `None` when no task carries that text.
fn find_moved_task_line(
    wanted: Option<&str>,
    other_lines: &[&str],
    other_scan: &note_tasks::NoteTaskScan,
    hint: usize,
) -> Option<usize> {
    let wanted = wanted?;
    other_scan
        .tasks()
        .iter()
        .map(|task| task.line_index)
        .filter(|index| other_lines.get(*index).copied() == Some(wanted))
        .min_by_key(|index| index.abs_diff(hint))
}

/// One parent task in its final state, at batch level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskBlockJson {
    pub(super) relative_target: String,
    pub(super) route: String,
    pub(super) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id: Option<String>,
    pub(super) text: String,
    pub(super) status_symbol: char,
    pub(super) status_name: String,
    pub(super) created: bool,
    pub(super) roles: Vec<TaskBlockRole>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) moved_from: Option<TaskBlockMovedFromJson>,
    pub(super) lines: Vec<BlockLineJson>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TaskBlockMovedFromJson {
    pub(super) relative_target: String,
    pub(super) line: usize,
}

/// A section, or another place in a note without tasks, touched by a
/// successful transfer merge.
struct TrackedSectionBlock {
    ordinal: usize,
    target: PathBuf,
    relative_target: String,
    route: String,
    place: MergeTargetDescriptor,
}

impl TrackedSectionBlock {
    /// The place's lines in `contents`, its heading first. `drawers` are the
    /// sections of an area or project.
    fn lines(
        &self,
        contents: &str,
        drawers: &[capture_drawers::Drawer],
    ) -> Option<std::ops::Range<usize>> {
        if self.place.note_kind.is_some() {
            return place_lines(contents, &self.place);
        }
        let heading = self.place.section.as_deref()?;
        let drawer = drawers.iter().find(|drawer| drawer.title == heading)?;
        section_line_range(contents, drawer)
    }

    /// The card's title: the section, the notebook, or the note that the
    /// merge is beneath.
    fn heading(&self, first_line: &str) -> String {
        match (&self.place.section, &self.place.block_id) {
            (Some(section), _) => section.clone(),
            (None, Some(_)) => notebook_note_text(first_line),
            (None, None) => self.place.title.clone().unwrap_or_default(),
        }
    }
}

/// Batch-scoped tracker for the sections used as merge destinations.
pub(super) struct SectionBlockTracker {
    tracked: Vec<TrackedSectionBlock>,
    settings: note_tasks::NoteTaskSettings,
}

impl SectionBlockTracker {
    pub(super) fn new(settings: note_tasks::NoteTaskSettings) -> Self {
        Self {
            tracked: Vec::new(),
            settings,
        }
    }

    /// Record section targets only for transfer sources that wrote to them.
    pub(super) fn track_item(
        &mut self,
        result: &CaptureItemResult,
        bob_dir: &Path,
    ) {
        use crate::native::task_merge::MergeOutcome;

        if result.kind != "task_merge" {
            return;
        }
        for record in &result.relation_merge_output.merges {
            if !matches!(
                record.outcome,
                MergeOutcome::Merged | MergeOutcome::Linked
            ) || matches!(record.target.kind.as_str(), "task" | "drawer")
            {
                continue;
            }
            let place = &record.target;
            let target = bob_dir.join(&place.path);
            if self.tracked.iter().any(|tracked| {
                tracked.target == target
                    && tracked.place.section == place.section
                    && tracked.place.block_id == place.block_id
            }) {
                continue;
            }
            let relative_target =
                super::dependencies::display_relative(&record.target.path);
            let route = record
                .target
                .path
                .with_extension("")
                .to_string_lossy()
                .replace('\\', "/");
            self.tracked.push(TrackedSectionBlock {
                ordinal: self.tracked.len(),
                target,
                relative_target,
                route,
                place: place.clone(),
            });
        }
    }

    /// Finish each tracked section against the before-batch note, preserving
    /// first-touch order and scanning each note's headings once per snapshot.
    pub(super) fn finish(
        self,
        planner: &CaptureBatchPlanner,
        clip_lines: &super::clip_blocks::ClipLineTracker,
    ) -> Vec<SectionBlockJson> {
        let mut by_target: BTreeMap<PathBuf, Vec<TrackedSectionBlock>> =
            BTreeMap::new();
        for tracked in self.tracked {
            by_target
                .entry(tracked.target.clone())
                .or_default()
                .push(tracked);
        }
        let mut ordered = Vec::new();
        for (target, group) in by_target {
            let Some((original, final_text)) = planner.loaded_texts(&target)
            else {
                debug_assert!(false, "tracked section note was never loaded");
                continue;
            };
            let original_drawers =
                capture_drawers::project_h2_drawers(&original);
            let final_drawers =
                capture_drawers::project_h2_drawers(&final_text);
            let original_note = NoteSnapshot::new(&original, &self.settings);
            let final_note = NoteSnapshot::new(&final_text, &self.settings);
            let original_lines = &original_note.lines;
            let final_lines = &final_note.lines;
            for tracked in group {
                let Some(final_range) =
                    tracked.lines(&final_text, &final_drawers)
                else {
                    debug_assert!(false, "tracked section is missing");
                    continue;
                };
                let final_block = final_range
                    .clone()
                    .map(|index| {
                        final_lines
                            .get(index)
                            .copied()
                            .unwrap_or("")
                            .to_string()
                    })
                    .collect::<Vec<_>>();
                let final_start = final_range.start;
                let final_depths =
                    block_depths(final_lines, final_start, final_range);
                let before_range = tracked.lines(&original, &original_drawers);
                let created = before_range.is_none();
                let before_start =
                    before_range.as_ref().map_or(0, |range| range.start);
                let before_block = before_range
                    .into_iter()
                    .flatten()
                    .map(|index| {
                        original_lines
                            .get(index)
                            .copied()
                            .unwrap_or("")
                            .to_string()
                    })
                    .collect::<Vec<_>>();
                let before_refs =
                    before_block.iter().map(String::as_str).collect::<Vec<_>>();
                let before_depths = if created {
                    Vec::new()
                } else {
                    block_depths(&before_refs, 0, 0..before_block.len())
                };
                let mut lines = pair_lines(
                    &before_block,
                    &before_depths,
                    &final_block,
                    &final_depths,
                    created,
                );
                attach_clip_marks(
                    &mut lines,
                    final_start,
                    clip_lines.marks_for(&target),
                );
                annotate_req_lines(
                    &mut lines,
                    (!created).then_some(BlockSide {
                        note: &original_note,
                        start: before_start,
                    }),
                    Some(BlockSide {
                        note: &final_note,
                        start: final_start,
                    }),
                );
                ordered.push((
                    tracked.ordinal,
                    SectionBlockJson {
                        relative_target: tracked.relative_target.clone(),
                        route: tracked.route.clone(),
                        line: final_start + 1,
                        heading: tracked.heading(
                            final_lines.get(final_start).copied().unwrap_or(""),
                        ),
                        created,
                        roles: vec![TaskBlockRole::MergeTarget],
                        lines,
                    },
                ));
            }
        }
        ordered.sort_by_key(|(ordinal, _)| *ordinal);
        ordered.into_iter().map(|(_, block)| block).collect()
    }
}

/// Section card payload. Its line diff uses the same schema as task blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct SectionBlockJson {
    pub(super) relative_target: String,
    pub(super) route: String,
    pub(super) line: usize,
    pub(super) heading: String,
    pub(super) created: bool,
    pub(super) roles: Vec<TaskBlockRole>,
    pub(super) lines: Vec<BlockLineJson>,
}

fn section_line_range(
    contents: &str,
    drawer: &capture_drawers::Drawer,
) -> Option<std::ops::Range<usize>> {
    let lines = line_spans(contents);
    let start = drawer.line.checked_sub(1)?;
    let end = lines.iter().position(|line| line.end == drawer.block_end)? + 1;
    (start < end).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS_DATA_JSON: &str = r##"{
          "globalFilter": "#task",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Todo","type":"TODO"},
              {"symbol":"x","name":"Done","type":"DONE"},
              {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
              {"symbol":"*","name":"Next","type":"ON_HOLD"},
              {"symbol":"-","name":"Canceled","type":"CANCELLED"}
            ],
            "customStatuses": []
          }
        }"##;

    fn write_vault(dir: &tempfile::TempDir, files: &[(&str, &str)]) -> PathBuf {
        let vault = dir.path().to_path_buf();
        std::fs::create_dir_all(
            vault.join(".obsidian/plugins/obsidian-tasks-plugin"),
        )
        .expect("create tasks plugin dir");
        std::fs::write(
            vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
            STATUS_DATA_JSON,
        )
        .expect("write data.json");
        for (name, contents) in files {
            if let Some(parent) = Path::new(name).parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(vault.join(parent))
                    .expect("create parent");
            }
            std::fs::write(vault.join(name), contents).expect("write note");
        }
        vault
    }

    fn dry_request(
        vault: &Path,
        raw_text: &str,
        forced_route: Option<String>,
        forced_target: Option<SubBulletTarget>,
    ) -> CaptureRequest {
        CaptureRequest {
            bob_dir: vault.to_path_buf(),
            dry_run: true,
            copy_text: false,
            forced_clip: None,
            forced_destination_flags: Vec::new(),
            forced_route,
            forced_section: None,
            forced_sub_bullet_target: forced_target,
            forced_drawer: None,
            inbox_routes: Vec::new(),
            move_in: None,
            mail_close: None,
            agent_todos: None,
            expect_clip_sha256: None,
            no_clip: true,
            no_ref: false,
            pull_in: None,
            jump_offer: None,
            complete_offers: Vec::new(),
            cancel_offers: Vec::new(),
            offer_verdicts: Vec::new(),
            carry: Vec::new(),
            refuse_override: false,
            require_inbox_route_choice: false,
            require_pull_in_choice: false,
            expect_past_windows: None,
            expect_took_zero: None,
            took: None,
            took_raw: None,
            argv: false,
            template_origin: None,
            raw_text: raw_text.to_string(),
            req_choice: false,
            req_selection: None,
            gap_note: None,
            selection: crate::native::task_complete::SuccessorSelection::None,
        }
    }

    /// Pin the write minute and hide the host's Bob config, whose agent
    /// settings would sign notes, so captured notes carry exact stamp bytes.
    fn fixed_env(vault: &Path) -> crate::native::env::TestEnvGuard {
        let config = vault.join("no-config.yml");
        crate::native::env::TestEnvGuard::set(&[
            ("BOB_NOW", Some(std::ffi::OsStr::new("2026-10-02T09:15:00"))),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ])
    }

    fn plan(vault: &Path, raw_text: &str) -> PlannedCaptureBatch {
        let _env = fixed_env(vault);
        plan_capture_batch(&dry_request(vault, raw_text, None, None), None)
            .expect("plan capture batch")
    }

    fn plan_with_config(
        vault: &Path,
        raw_text: &str,
        config_path: &Path,
    ) -> PlannedCaptureBatch {
        let _env = fixed_env(vault);
        plan_capture_batch_with_config_path(
            &dry_request(vault, raw_text, None, None),
            None,
            Some(config_path),
        )
        .expect("plan capture batch")
    }

    fn row_tuples(
        block: &TaskBlockJson,
    ) -> Vec<(&str, usize, BlockLineChange)> {
        block
            .lines
            .iter()
            .map(|row| (row.text.as_str(), row.depth, row.change))
            .collect()
    }

    #[test]
    fn block_range_maps_byte_end_to_line_range() {
        let contents = "- [ ] #task A ^a\n\t- child\n\t- 🗓️ **SCHEDULE LOG**\n";
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(&dir, &[("sase.md", contents)]);
        let settings = note_tasks::read_settings(&vault);
        let note = NoteSnapshot::new(contents, &settings);
        let task = note.scan.task_at(0).expect("task");
        assert_eq!(note.block_range(task), Some(0..3));
    }

    #[test]
    fn plain_insertion_reports_one_added_row_before_schedule_log() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[(
                "sase.md",
                concat!(
                    "- [/] #task Port capture to PIW sase-core [created:: 2026-09-30] ^capture\n",
                    "\t- REQUIREMENTS\n",
                    "\t\t- existing\n",
                    "\t- 🗓️ **SCHEDULE LOG**\n",
                    "\t\t- 2026-10-01 moved\n",
                ),
            )],
        );
        let batch = plan(
            &vault,
            "Should reuse as much of PIW sase-core code as possible! @sase+capture",
        );
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert_eq!(block.relative_target, "sase.md");
        assert_eq!(block.route, "sase");
        assert_eq!(block.line, 1);
        assert_eq!(block.block_id.as_deref(), Some("capture"));
        assert_eq!(block.text, "Port capture to PIW sase-core");
        assert_eq!(block.status_symbol, '/');
        assert_eq!(block.status_name, "In Progress");
        assert!(!block.created);
        assert_eq!(block.roles, vec![TaskBlockRole::SubBullet]);
        assert_eq!(
            row_tuples(block),
            vec![
                (
                    "- [/] #task Port capture to PIW sase-core [created:: 2026-09-30] ^capture",
                    0,
                    BlockLineChange::Unchanged
                ),
                ("\t- REQUIREMENTS", 1, BlockLineChange::Unchanged),
                ("\t\t- existing", 2, BlockLineChange::Unchanged),
                (
                    "\t- *2026-10-02 09:15* — Should reuse as much of PIW sase-core code as possible!",
                    1,
                    BlockLineChange::Added
                ),
                ("\t- 🗓️ **SCHEDULE LOG**", 1, BlockLineChange::Unchanged),
                ("\t\t- 2026-10-01 moved", 2, BlockLineChange::Unchanged),
            ]
        );
        assert!(block.lines.iter().all(|row| row.before.is_none()));
    }

    #[test]
    fn plain_insertion_reports_one_added_row_before_rotten_log() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[(
                "sase.md",
                concat!(
                    "- [/] #task Port capture to PIW sase-core [created:: 2026-09-30] ^capture\n",
                    "\t- REQUIREMENTS\n",
                    "\t\t- existing\n",
                    "\t- 🥀 **ROTTEN LOG**\n",
                    "\t\t- *2026-10-16* — old reason · kept 2×\n",
                ),
            )],
        );
        let batch = plan(
            &vault,
            "Should reuse as much of PIW sase-core code as possible! @sase+capture",
        );
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert_eq!(
            row_tuples(block),
            vec![
                (
                    "- [/] #task Port capture to PIW sase-core [created:: 2026-09-30] ^capture",
                    0,
                    BlockLineChange::Unchanged
                ),
                ("\t- REQUIREMENTS", 1, BlockLineChange::Unchanged),
                ("\t\t- existing", 2, BlockLineChange::Unchanged),
                (
                    "\t- *2026-10-02 09:15* — Should reuse as much of PIW sase-core code as possible!",
                    1,
                    BlockLineChange::Added
                ),
                ("\t- 🥀 **ROTTEN LOG**", 1, BlockLineChange::Unchanged),
                (
                    "\t\t- *2026-10-16* — old reason · kept 2×",
                    2,
                    BlockLineChange::Unchanged
                ),
            ]
        );
        assert!(block.lines.iter().all(|row| row.before.is_none()));
    }

    #[test]
    fn section_insertion_nests_the_added_row_at_depth_two() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[(
                "foo.md",
                concat!(
                    "- [ ] #task Upgrade Postgres [created::2026-07-31] ^bar\n",
                    "\t- **Requirements**\n",
                    "\t\t- existing\n",
                    "\t- **Future Work**\n",
                ),
            )],
        );
        let batch = plan(&vault, "Postgres 17 minimum @foo+bar#requirements");
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert_eq!(block.block_id.as_deref(), Some("bar"));
        assert_eq!(
            row_tuples(block),
            vec![
                (
                    "- [ ] #task Upgrade Postgres [created::2026-07-31] ^bar",
                    0,
                    BlockLineChange::Unchanged
                ),
                ("\t- **Requirements**", 1, BlockLineChange::Unchanged),
                ("\t\t- existing", 2, BlockLineChange::Unchanged),
                (
                    "\t\t- *2026-10-02 09:15* — Postgres 17 minimum",
                    2,
                    BlockLineChange::Added
                ),
                ("\t- **Future Work**", 1, BlockLineChange::Unchanged),
            ]
        );
    }

    #[test]
    fn authored_children_and_schedule_log_are_added_in_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("config.yml");
        std::fs::write(
            &config_path,
            "properties:\n  - name: priority\n    values: priority\n    schedules: scheduled\n    levels:\n      - label: P1\n        value: high\n        min_days: 1\n        max_days: 1\n",
        )
        .expect("write test priority config");
        let vault = write_vault(
            &dir,
            &[(
                "sase.md",
                concat!("- [/] #task Parent ^capture\n", "\t- keep\n",),
            )],
        );
        let batch = plan_with_config(
            &vault,
            "new note @sase+capture %p1\n- child one",
            &config_path,
        );
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert_eq!(block.lines[0].change, BlockLineChange::Unchanged);
        assert_eq!(block.lines[1].change, BlockLineChange::Unchanged);
        let added = &block.lines[2..];
        assert!(
            added.iter().all(|row| row.change == BlockLineChange::Added),
            "new bullet, children, and schedule log are all added: {added:?}"
        );
        assert_eq!(block.lines[2].depth, 1);
        assert!(block.lines[2].text.contains("new note"));
        assert_eq!(block.lines[3].depth, 2);
        assert!(block.lines[3].text.contains("child one"));
        let schedule_at = block
            .lines
            .iter()
            .position(|row| row.text.contains("SCHEDULE LOG"))
            .expect("generated schedule log");
        assert_eq!(block.lines[schedule_at].depth, 2);
        assert_eq!(block.lines[schedule_at + 1].depth, 3);
    }

    #[test]
    fn locally_routed_batch_reports_one_block_with_two_added_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[(
                "sase.md",
                concat!("- [/] #task Parent ^capture\n", "\t- keep\n",),
            )],
        );
        let batch = plan(
            &vault,
            "first note @sase+capture\n\nsecond note @sase+capture",
        );
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert_eq!(block.block_id.as_deref(), Some("capture"));
        assert_eq!(block.roles, vec![TaskBlockRole::SubBullet]);
        assert_eq!(
            row_tuples(block),
            vec![
                ("- [/] #task Parent ^capture", 0, BlockLineChange::Unchanged),
                ("\t- keep", 1, BlockLineChange::Unchanged),
                (
                    "\t- *2026-10-02 09:15* — first note",
                    1,
                    BlockLineChange::Added
                ),
                (
                    "\t- *2026-10-02 09:15* — second note",
                    1,
                    BlockLineChange::Added
                ),
            ]
        );
    }

    #[test]
    fn two_parents_forward_across_an_insert_above() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[(
                "sase.md",
                concat!(
                    "- [ ] #task First ^aaa\n",
                    "\t- keep a\n",
                    "- [ ] #task Second ^bbb\n",
                    "\t- keep b\n",
                ),
            )],
        );
        let batch = plan(
            &vault,
            "note under bbb @sase+bbb\n\nnote under aaa @sase+aaa",
        );
        assert_eq!(batch.task_blocks.len(), 2);
        // First-touch order: bbb, then aaa.
        assert_eq!(batch.task_blocks[0].block_id.as_deref(), Some("bbb"));
        assert_eq!(batch.task_blocks[1].block_id.as_deref(), Some("aaa"));
        // The second item inserted above bbb, so bbb sits at line 4 final.
        assert_eq!(batch.task_blocks[0].line, 4);
        assert_eq!(batch.task_blocks[1].line, 1);
        assert_eq!(
            row_tuples(&batch.task_blocks[0]),
            vec![
                ("- [ ] #task Second ^bbb", 0, BlockLineChange::Unchanged),
                ("\t- keep b", 1, BlockLineChange::Unchanged),
                (
                    "\t- *2026-10-02 09:15* — note under bbb",
                    1,
                    BlockLineChange::Added
                ),
            ]
        );
        assert_eq!(
            row_tuples(&batch.task_blocks[1]),
            vec![
                ("- [ ] #task First ^aaa", 0, BlockLineChange::Unchanged),
                ("\t- keep a", 1, BlockLineChange::Unchanged),
                (
                    "\t- *2026-10-02 09:15* — note under aaa",
                    1,
                    BlockLineChange::Added
                ),
            ]
        );
    }

    #[test]
    fn created_parent_reports_every_row_added() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(&dir, &[("sase.md", "")]);
        let batch =
            plan(&vault, "My task @sase^new\n\nnote under new @sase+new");
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert_eq!(block.block_id.as_deref(), Some("new"));
        assert!(block.created);
        assert_eq!(block.lines.len(), 2);
        assert!(
            block
                .lines
                .iter()
                .all(|row| row.change == BlockLineChange::Added
                    && row.before.is_none()),
            "created blocks are all added: {:?}",
            block.lines
        );
        assert_eq!(
            block.lines.iter().map(|row| row.depth).collect::<Vec<_>>(),
            vec![0, 1]
        );
    }

    #[test]
    fn toggle_plus_subbullet_shows_the_task_line_as_changed() {
        // Direct tracker coverage for a batch whose first item rewrites
        // the parent's task line and whose second item adds a sub-bullet:
        // the cumulative diff reports the task line as changed.
        let dir = tempfile::tempdir().expect("tempdir");
        let target = PathBuf::from("sase.md");
        let absolute = dir.path().join(&target);
        let original = "- [ ] #task Parent ^capture\n\t- keep\n";
        let toggled = "- [*] #task Parent ^capture\n\t- keep\n";
        let both = "- [*] #task Parent ^capture\n\t- keep\n\t- note\n";
        std::fs::create_dir_all(dir.path()).expect("create dir");
        std::fs::write(&absolute, original).expect("write original");
        let mut planner = CaptureBatchPlanner::default();
        planner.ensure_loaded(&absolute).expect("load");
        let settings = note_tasks::read_settings(dir.path());
        let mut tracker = TaskBlockTracker::new(settings.clone());
        // Before the toggle, nothing is tracked.
        let pre = tracker.snapshot_pre(&planner);
        planner
            .stage(&absolute, toggled.to_string())
            .expect("stage toggle");
        tracker.track_item(&planner, &pre, Vec::new());
        // The sub-bullet item reports its parent ref.
        let pre = tracker.snapshot_pre(&planner);
        planner
            .stage(&absolute, both.to_string())
            .expect("stage bullet");
        tracker.track_item(
            &planner,
            &pre,
            vec![TaskBlockRef {
                target: absolute.clone(),
                relative_target: "sase.md".to_string(),
                route: "sase".to_string(),
                line: 0,
                block_id: Some("capture".to_string()),
                role: TaskBlockRole::SubBullet,
            }],
        );
        let mut preview_marks =
            PreviewMarks::new(dir.path(), settings, Default::default());
        let blocks = tracker.finish(
            &planner,
            &super::super::clip_blocks::ClipLineTracker::default(),
            &mut StagedTodos::default(),
            &mut preview_marks,
        );
        assert_eq!(blocks.len(), 1);
        let block = &blocks[0];
        assert!(!block.created);
        assert_eq!(block.lines[0].change, BlockLineChange::Changed);
        assert_eq!(
            block.lines[0].before.as_deref(),
            Some("- [ ] #task Parent ^capture")
        );
        assert_eq!(block.lines[0].text, "- [*] #task Parent ^capture");
        assert_eq!(block.lines[1].change, BlockLineChange::Unchanged);
        assert_eq!(block.lines[2].change, BlockLineChange::Added);
        let _ = target;
    }

    #[test]
    fn many_cards_read_each_note_text_once() {
        use crate::native::markdown::test_structure_passes;
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = note_tasks::read_settings(dir.path());
        let task = |at: usize| {
            format!("- [ ] #task T{at} ^t{at}\n\t- **Notes**\n\t\t- old\n")
        };
        // Every third card moved here from another note.
        let is_moved = |at: usize| at % 3 == 2;
        let passes = |cards: usize| {
            let (home, source) =
                (dir.path().join("home.md"), dir.path().join("source.md"));
            let part = |moved: bool| -> String {
                (0..cards)
                    .filter(|at| is_moved(*at) == moved)
                    .map(task)
                    .collect()
            };
            std::fs::write(&home, part(false)).expect("write home");
            std::fs::write(&source, part(true)).expect("write source");
            let mut planner = CaptureBatchPlanner::default();
            planner.ensure_loaded(&home).expect("load home");
            planner.ensure_loaded(&source).expect("load source");
            let text: String = (0..cards)
                .map(|at| format!("{}\t- TODO: new {at}\n", task(at)))
                .collect();
            planner.stage(&home, text).expect("stage home");
            planner.stage(&source, String::new()).expect("stage source");
            let mut tracker = TaskBlockTracker::new(settings.clone());
            tracker.tracked = (0..cards)
                .map(|at| TrackedTaskBlock {
                    target: home.clone(),
                    relative_target: "home.md".to_owned(),
                    route: "home".to_owned(),
                    current: at * 4,
                    block_id: Some(format!("t{at}")),
                    roles: vec![TaskBlockRole::SubBullet],
                    origin: is_moved(at).then(|| TrackedTaskBlockOrigin {
                        target: source.clone(),
                        block_id: format!("t{at}"),
                        relative_target: "source.md".to_owned(),
                        line: 1,
                    }),
                })
                .collect();
            let mut todos = StagedTodos::default();
            let mut preview_marks = PreviewMarks::new(
                dir.path(),
                settings.clone(),
                Default::default(),
            );
            let before = test_structure_passes();
            let blocks = tracker.finish(
                &planner,
                &super::super::clip_blocks::ClipLineTracker::default(),
                &mut todos,
                &mut preview_marks,
            );
            let passes = test_structure_passes() - before;
            assert_eq!(blocks.len(), cards);
            for block in &blocks {
                let changes: Vec<_> =
                    block.lines.iter().map(|row| row.change).collect();
                assert_eq!(changes[..3], [BlockLineChange::Unchanged; 3]);
                assert_eq!(changes[3], BlockLineChange::Added);
                assert!(block.lines[1].drawer.is_some(), "{block:?}");
                assert_eq!(block.lines[0].todo.map(|pill| pill.count), Some(1));
            }
            assert_eq!(todos.reads, [home]);
            passes
        };
        assert_eq!(passes(3), passes(60));
        // Two originals and one final text, each with one scan and one pass
        // for its sections.
        assert!(passes(60) <= 6, "{}", passes(60));
    }

    #[test]
    fn task_ref_parent_omits_block_id_but_reports_its_block() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[("sase.md", "- [ ] #task No ID parent\n\t- keep\n")],
        );
        let scan = note_tasks::scan(
            "- [ ] #task No ID parent\n\t- keep\n",
            &note_tasks::read_settings(&vault),
        );
        let task = scan.task_at(0).expect("task");
        assert!(task.block_id.is_none());
        let task_ref = note_tasks::TaskRef::from_task(task);
        let request = dry_request(
            &vault,
            "hello",
            Some("sase".to_string()),
            Some(SubBulletTarget::Ref {
                line: task_ref.line,
                digest: task_ref.digest,
            }),
        );
        let _env = fixed_env(&vault);
        let batch = plan_capture_batch(&request, None).expect("plan");
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert!(block.block_id.is_none());
        assert_eq!(block.text, "No ID parent");
        assert_eq!(
            row_tuples(block),
            vec![
                ("- [ ] #task No ID parent", 0, BlockLineChange::Unchanged),
                ("\t- keep", 1, BlockLineChange::Unchanged),
                ("\t- *2026-10-02 09:15* — hello", 1, BlockLineChange::Added),
            ]
        );
        let value = serde_json::to_value(block).expect("serialize task block");
        assert!(value.get("block_id").is_none(), "{value}");
    }

    #[test]
    fn nested_parent_reports_depths_relative_to_its_line() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[(
                "sase.md",
                concat!(
                    "- [ ] #task Root\n",
                    "  - [ ] #task Nested ^parent\n",
                    "    - existing\n",
                ),
            )],
        );
        let batch = plan(&vault, "new note @sase+parent");
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert_eq!(
            row_tuples(block),
            vec![
                (
                    "  - [ ] #task Nested ^parent",
                    0,
                    BlockLineChange::Unchanged
                ),
                ("    - existing", 1, BlockLineChange::Unchanged),
                (
                    "    - *2026-10-02 09:15* — new note",
                    1,
                    BlockLineChange::Added
                ),
            ]
        );
    }

    #[test]
    fn crlf_note_reports_verbatim_texts_without_terminators() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[("sase.md", "- [ ] #task Parent ^capture\r\n\t- keep\r\n")],
        );
        let batch = plan(&vault, "note @sase+capture");
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert_eq!(
            row_tuples(block),
            vec![
                ("- [ ] #task Parent ^capture", 0, BlockLineChange::Unchanged),
                ("\t- keep", 1, BlockLineChange::Unchanged),
                ("\t- *2026-10-02 09:15* — note", 1, BlockLineChange::Added),
            ]
        );
        assert!(
            block.lines.iter().all(|row| !row.text.contains('\r')
                && !row.text.contains('\n')),
            "texts carry no terminators: {:?}",
            block.lines
        );
    }

    #[test]
    fn cross_note_first_touch_order_with_revisit_and_second_parent() {
        // Reverse lexical touch order (zulu before alpha), a revisit of the
        // first parent, and a first touch of a second parent in the already
        // touched zulu note. Output must follow first-touch order, not path
        // order, with cumulative added rows and deduplicated roles.
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[
                (
                    "zulu.md",
                    concat!(
                        "- [ ] #task Zulu ^z\n",
                        "\t- keep z\n",
                        "- [ ] #task Zulu Two ^z2\n",
                        "\t- keep z2\n",
                    ),
                ),
                ("alpha.md", "- [ ] #task Alpha ^a\n\t- keep a\n"),
            ],
        );
        let batch = plan(
            &vault,
            "first @zulu+z\n\nsecond @alpha+a\n\nthird @zulu+z\n\nfourth @zulu+z2",
        );
        assert_eq!(batch.task_blocks.len(), 3);
        let ids = batch
            .task_blocks
            .iter()
            .map(|block| block.block_id.as_deref().unwrap_or("<none>"))
            .collect::<Vec<_>>();
        assert_eq!(ids, vec!["z", "a", "z2"]);
        for block in &batch.task_blocks {
            assert_eq!(
                block.roles,
                vec![TaskBlockRole::SubBullet],
                "roles deduplicated for {:?}",
                block.block_id
            );
        }
        // Parents stay at their final headline lines: zulu and alpha open
        // their notes; the second zulu parent shifts below zulu's additions.
        assert_eq!(batch.task_blocks[0].line, 1);
        assert_eq!(batch.task_blocks[1].line, 1);
        assert!(batch.task_blocks[2].line > 1);
        let zulu_added = batch.task_blocks[0]
            .lines
            .iter()
            .filter(|row| row.change == BlockLineChange::Added)
            .map(|row| row.text.clone())
            .collect::<Vec<_>>();
        assert!(
            zulu_added.iter().any(|text| text.contains("first"))
                && zulu_added.iter().any(|text| text.contains("third")),
            "zulu block is cumulative: {zulu_added:?}"
        );
        let alpha_added = batch.task_blocks[1]
            .lines
            .iter()
            .filter(|row| row.change == BlockLineChange::Added)
            .map(|row| row.text.clone())
            .collect::<Vec<_>>();
        assert_eq!(alpha_added.len(), 1);
        assert!(alpha_added[0].contains("second"));
        let zulu_two_added = batch.task_blocks[2]
            .lines
            .iter()
            .filter(|row| row.change == BlockLineChange::Added)
            .map(|row| row.text.clone())
            .collect::<Vec<_>>();
        assert_eq!(zulu_two_added.len(), 1);
        assert!(zulu_two_added[0].contains("fourth"));
    }

    #[test]
    fn interior_blank_lines_are_kept_in_the_block() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = write_vault(
            &dir,
            &[(
                "sase.md",
                concat!(
                    "- [ ] #task Parent ^p1\n",
                    "\t- first\n",
                    "\n",
                    "\t- second\n",
                ),
            )],
        );
        let batch = plan(&vault, "new @sase+p1");
        assert_eq!(batch.task_blocks.len(), 1);
        let block = &batch.task_blocks[0];
        assert_eq!(
            row_tuples(block),
            vec![
                ("- [ ] #task Parent ^p1", 0, BlockLineChange::Unchanged),
                ("\t- first", 1, BlockLineChange::Unchanged),
                ("", 0, BlockLineChange::Unchanged),
                ("\t- second", 1, BlockLineChange::Unchanged),
                ("\t- *2026-10-02 09:15* — new", 1, BlockLineChange::Added),
            ]
        );
    }
}
