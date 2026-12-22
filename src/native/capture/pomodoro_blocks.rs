//! Batch-level Pomodoro block tracking for `bob capture`.
//!
//! Every planner that selects, creates, moves, or reports a Pomodoro pushes
//! [`PomodoroBlockRef`]s onto its [`PlannedCaptureItem`](super::PlannedCaptureItem).
//! [`plan_capture_batch`](super::plan_capture_batch) owns a
//! [`PomodoroBlockTracker`] that resolves those refs against per-item
//! before/after day-file snapshots, auto-detects unreported touches, and
//! forwards block positions across items, so each touched Pomodoro is
//! reported once, in its final state, with the cumulative diff against the
//! ledger before the capture.
use super::*;

/// Informational role a capture played for one Pomodoro block, in
/// first-touch order. The app does not depend on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PomodoroBlockRole {
    Adjusted,
    Shifted,
    Split,
    Merge,
    Started,
    Closed,
    Reset,
    Next,
    Linked,
    Unlinked,
    Changed,
    Removed,
    Recorded,
    Trimmed,
}

/// Where a ref's headline sat before its item ran. Indices are 0-based
/// line numbers in that item's pre-state day text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PomodoroBlockBefore {
    At(usize),
    Resolve,
    Created,
    /// An entry the item deleted (an emptied placeholder): no post-state
    /// headline exists. Retirement-driven captures report this so the
    /// vanished-entry guard does not fire on an intended removal.
    Removed(usize),
}

/// One planner-reported touch of a Pomodoro block. `after` is the 0-based
/// headline index in that item's post-state text, or `None` to resolve it
/// through the item's line map. This type is never serialized;
/// [`PlannedCaptureItem`](super::PlannedCaptureItem) carries it only so the
/// batch loop can feed the tracker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PomodoroBlockRef {
    pub(super) role: PomodoroBlockRole,
    pub(super) before: PomodoroBlockBefore,
    pub(super) after: Option<usize>,
}

impl PomodoroBlockRef {
    pub(super) fn at(
        role: PomodoroBlockRole,
        before: usize,
        after: usize,
    ) -> Self {
        Self {
            role,
            before: PomodoroBlockBefore::At(before),
            after: Some(after),
        }
    }

    pub(super) fn created(role: PomodoroBlockRole, after: usize) -> Self {
        Self {
            role,
            before: PomodoroBlockBefore::Created,
            after: Some(after),
        }
    }

    pub(super) fn resolved(role: PomodoroBlockRole, after: usize) -> Self {
        Self {
            role,
            before: PomodoroBlockBefore::Resolve,
            after: Some(after),
        }
    }

    /// A moved-away link source: its headline is unchanged, so the batch
    /// loop resolves `after` through the item's line map.
    pub(super) fn unlinked_before(before: usize) -> Self {
        Self {
            role: PomodoroBlockRole::Unlinked,
            before: PomodoroBlockBefore::At(before),
            after: None,
        }
    }

    /// An entry the item deleted outright (an emptied placeholder): the
    /// tracker drops any tracked headline here and never reports the
    /// entry itself.
    pub(super) fn removed(before: usize) -> Self {
        Self {
            role: PomodoroBlockRole::Changed,
            before: PomodoroBlockBefore::Removed(before),
            after: None,
        }
    }

    /// The started entry of a link/task start is also the appended Task
    /// Link's destination: both roles share one block.
    pub(super) fn started_and_linked(
        before: PomodoroBlockBefore,
        after: usize,
    ) -> [Self; 2] {
        [
            Self {
                role: PomodoroBlockRole::Started,
                before,
                after: Some(after),
            },
            Self {
                role: PomodoroBlockRole::Linked,
                before,
                after: Some(after),
            },
        ]
    }
}

/// A ref with both ends pinned to 0-based headline indices, plus the
/// release-mode fallback for a headline that changed without a ref.
struct ResolvedBlockRef {
    role: PomodoroBlockRole,
    before: PomodoroBlockBefore,
    after: usize,
    force_unchanged: bool,
}

/// One block tracked across the batch: its current headline index in the
/// latest post-state text, the roles in first-touch order, the block as it
/// looked before the batch, and whether the entry is new.
struct TrackedBlock {
    current: usize,
    roles: Vec<PomodoroBlockRole>,
    before_lines: Vec<String>,
    created: bool,
    force_unchanged: bool,
}

/// Batch-scoped tracker for one day file. Feed every item in order, then
/// call [`finish`](Self::finish) with the final staged day text.
pub(super) struct PomodoroBlockTracker {
    relative_target: String,
    tracked: Vec<TrackedBlock>,
    removed: Vec<PomodoroBlockJson>,
}

impl PomodoroBlockTracker {
    pub(super) fn new(relative_target: String) -> Self {
        Self {
            relative_target,
            tracked: Vec::new(),
            removed: Vec::new(),
        }
    }

    /// Forward every surviving tracked row through the final note-local
    /// settle map. Removed rows retain their pre-image coordinates.
    pub(super) fn remap_settled_note(
        &mut self,
        line_map: &std::collections::BTreeMap<usize, usize>,
    ) {
        for tracked in &mut self.tracked {
            if let Some(mapped) = line_map.get(&tracked.current) {
                tracked.current = *mapped;
            }
        }
    }

    /// Record one item's effect on the day file. `pre` is the text peeked
    /// before the item (or the file's `original` when the item loaded it
    /// first); `post` is the text after. Both `None` when the day file is
    /// still untouched, in which case there is nothing to track.
    pub(super) fn track_item(
        &mut self,
        pre: Option<&str>,
        post: Option<&str>,
        refs: Vec<PomodoroBlockRef>,
    ) {
        let (Some(pre), Some(post)) = (pre, post) else {
            debug_assert!(
                refs.is_empty(),
                "pomodoro block refs without a loaded day file"
            );
            return;
        };
        let pre_lines: Vec<&str> = pre.lines().collect();
        let post_lines: Vec<&str> = post.lines().collect();
        let pre_scan = capture_pomodoros::scan(pre);
        let post_scan = capture_pomodoros::scan(post);
        let pre_section_end =
            section_end(&pre_lines).unwrap_or(pre_lines.len());
        let post_section_end =
            section_end(&post_lines).unwrap_or(post_lines.len());
        let (old_to_new, new_to_old) = line_maps(&pre_lines, &post_lines);
        let removed: std::collections::BTreeSet<usize> = refs
            .iter()
            .filter_map(|item| match item.before {
                PomodoroBlockBefore::Removed(before) => Some(before),
                _ => None,
            })
            .collect();
        for headline in &removed {
            let Some(entry) = pre_scan
                .entries
                .iter()
                .find(|entry| entry.line.saturating_sub(1) == *headline)
            else {
                debug_assert!(false, "removed Pomodoro ref is not an entry");
                continue;
            };
            let range = capture_pomodoros::pomodoro_block_range(
                &pre_lines,
                *headline,
                pre_section_end,
            );
            let before_block = range
                .clone()
                .map(|index| pre_lines[index].to_string())
                .collect::<Vec<_>>();
            let depths = block_depths(&pre_lines, *headline, range);
            let status = match entry.state {
                capture_pomodoros::PomodoroState::Completed => {
                    PomodoroBlockStatus::Completed
                }
                capture_pomodoros::PomodoroState::Open
                    if entry.time_range.is_some() =>
                {
                    PomodoroBlockStatus::Running
                }
                capture_pomodoros::PomodoroState::Open => {
                    PomodoroBlockStatus::Queued
                }
            };
            let lines = before_block
                .into_iter()
                .zip(depths)
                .map(|(text, depth)| {
                    PomodoroBlockLineJson::new(
                        text,
                        depth,
                        PomodoroBlockChange::Removed,
                        None,
                    )
                })
                .collect();
            self.removed.push(PomodoroBlockJson {
                relative_target: self.relative_target.clone(),
                line: *headline + 1,
                name: entry.name.clone(),
                time_range: entry.time_range.clone(),
                tracked: headline_is_tracked(pre_lines.get(*headline).copied()),
                off_clock: !headline_is_tracked(
                    pre_lines.get(*headline).copied(),
                ),
                status,
                created: false,
                removed: true,
                roles: vec![PomodoroBlockRole::Removed],
                lines,
            });
        }
        let live_refs = refs
            .into_iter()
            .filter(|item| {
                !matches!(item.before, PomodoroBlockBefore::Removed(_))
            })
            .collect::<Vec<_>>();
        let mut resolved = resolve_refs(
            live_refs,
            &pre_scan,
            &post_scan,
            &pre_lines,
            &post_lines,
            &old_to_new,
            &new_to_old,
        );
        let tracked_current = self
            .tracked
            .iter()
            .map(|tracked| tracked.current)
            .collect::<std::collections::BTreeSet<_>>();
        autodetect(
            &mut resolved,
            &removed,
            &pre_lines,
            &post_lines,
            &pre_scan,
            &post_scan,
            pre_section_end,
            post_section_end,
            &old_to_new,
            &new_to_old,
            &tracked_current,
        );
        self.forward(
            &resolved,
            &removed,
            &old_to_new,
            &pre_lines,
            &post_lines,
            &post_scan,
        );
        self.merge_or_start(resolved, &pre_lines, pre_section_end);
    }

    /// [`track_item`](Self::track_item) for an item that may have written
    /// the day in steps. `refs` cover what it did before the first one.
    pub(super) fn track_item_steps(
        &mut self,
        pre: &str,
        steps: &[DayStep],
        post: &str,
        refs: Vec<PomodoroBlockRef>,
    ) {
        let mut before = pre;
        let mut refs = refs;
        for step in steps {
            if before != step.before || !refs.is_empty() {
                self.track_item(
                    Some(before),
                    Some(&step.before),
                    std::mem::take(&mut refs),
                );
            }
            let first_removed = self.removed.len();
            self.track_item(
                Some(&step.before),
                Some(&step.after),
                step.refs.clone(),
            );
            self.restate_removed(first_removed, pre, &step.before);
            before = &step.after;
        }
        self.track_item(Some(before), Some(post), refs);
    }

    /// A removed entry is reported at its line before the whole item, so an
    /// earlier step does not shift it.
    fn restate_removed(&mut self, first: usize, pre: &str, step_pre: &str) {
        let removed = &mut self.removed[first..];
        if removed.is_empty() || pre == step_pre {
            return;
        }
        let pre_lines: Vec<&str> = pre.lines().collect();
        let step_lines: Vec<&str> = step_pre.lines().collect();
        let (_, step_to_pre) = line_maps(&pre_lines, &step_lines);
        for block in removed {
            if let Some(line) = step_to_pre.get(&(block.line - 1)) {
                block.line = line + 1;
            }
        }
    }

    /// Move every tracked headline into the latest post-state coordinates:
    /// refs that name the tracked headline win, otherwise the line map
    /// carries it forward. Myers reports a moved block as delete+insert,
    /// so an unmapped headline falls back to an exact-text search for a
    /// post entry. A headline found neither way means a planner changed
    /// it without a ref.
    fn forward(
        &mut self,
        resolved: &[ResolvedBlockRef],
        removed: &std::collections::BTreeSet<usize>,
        old_to_new: &BTreeMap<usize, usize>,
        pre_lines: &[&str],
        post_lines: &[&str],
        post_scan: &capture_pomodoros::PomodoroScan,
    ) {
        let mut drop_block = vec![false; self.tracked.len()];
        for (index, tracked) in self.tracked.iter_mut().enumerate() {
            if removed.contains(&tracked.current) {
                drop_block[index] = true;
                continue;
            }
            let matches = resolved
                .iter()
                .filter(|item| {
                    item.before == PomodoroBlockBefore::At(tracked.current)
                })
                .collect::<Vec<_>>();
            if let Some(first) = matches.first() {
                debug_assert!(
                    matches.iter().all(|item| item.after == first.after),
                    "pomodoro block refs disagree on the new headline"
                );
                tracked.current = first.after;
            } else if let Some(mapped) = old_to_new.get(&tracked.current) {
                tracked.current = *mapped;
            } else if let Some(moved) = find_moved_headline(
                pre_lines.get(tracked.current).copied(),
                post_lines,
                post_scan,
                tracked.current,
            ) {
                tracked.current = moved;
            } else {
                debug_assert!(
                    false,
                    "tracked pomodoro headline lost without a ref"
                );
                drop_block[index] = true;
            }
        }
        let mut kept = Vec::with_capacity(self.tracked.len());
        for (index, tracked) in self.tracked.drain(..).enumerate() {
            if !drop_block[index] {
                kept.push(tracked);
            }
        }
        self.tracked = kept;
    }

    /// Fold resolved refs into tracked blocks by post-state headline, or
    /// start a new tracked block carrying the pre-image block bytes.
    fn merge_or_start(
        &mut self,
        resolved: Vec<ResolvedBlockRef>,
        pre_lines: &[&str],
        pre_section_end: usize,
    ) {
        for item in resolved {
            if let Some(tracked) = self
                .tracked
                .iter_mut()
                .find(|entry| entry.current == item.after)
            {
                if !tracked.roles.contains(&item.role) {
                    tracked.roles.push(item.role);
                }
                tracked.force_unchanged |= item.force_unchanged;
                continue;
            }
            let (before_lines, created) = match item.before {
                PomodoroBlockBefore::At(before) => (
                    capture_pomodoros::pomodoro_block_range(
                        pre_lines,
                        before,
                        pre_section_end,
                    )
                    .map(|index| pre_lines[index].to_string())
                    .collect(),
                    false,
                ),
                PomodoroBlockBefore::Created => (Vec::new(), true),
                // Resolution leaves only `At` and `Created` behind.
                PomodoroBlockBefore::Resolve => {
                    debug_assert!(
                        false,
                        "unresolved pomodoro block ref reached tracking"
                    );
                    continue;
                }
                // Removals never reach tracking: `track_item` filters
                // them out before resolution.
                PomodoroBlockBefore::Removed(_) => {
                    debug_assert!(
                        false,
                        "removed pomodoro block ref reached tracking"
                    );
                    continue;
                }
            };
            self.tracked.push(TrackedBlock {
                current: item.after,
                roles: vec![item.role],
                before_lines,
                created,
                force_unchanged: item.force_unchanged,
            });
        }
    }

    /// Re-extract every tracked block from the final staged day text,
    /// diff it against its pre-batch bytes, and mark added lines that
    /// equal a surviving successor bullet with its surviving reason:
    /// `"unblocked"` or `"keep_moving"` (`docs/task-dependencies.md`
    /// §12.5, §12.15). The caller passes only surviving links (net of
    /// the batch post-pass), so dropped successors lose their marker
    /// here.
    pub(super) fn finish_with_successor_reasons(
        self,
        final_contents: Option<&str>,
        successor_reasons: &std::collections::BTreeMap<String, &'static str>,
        clip_marks: Option<&BTreeMap<usize, BlockLineClipJson>>,
    ) -> Vec<PomodoroBlockJson> {
        let Some(final_contents) = final_contents else {
            return Vec::new();
        };
        let final_lines: Vec<&str> = final_contents.lines().collect();
        let scan = capture_pomodoros::scan(final_contents);
        let entry_by_line = scan
            .entries
            .iter()
            .map(|entry| (entry.line.saturating_sub(1), entry))
            .collect::<BTreeMap<_, _>>();
        let end = section_end(&final_lines).unwrap_or(final_lines.len());
        let mut blocks = self.removed;
        blocks.reserve(self.tracked.len());
        for tracked in self.tracked {
            let Some(entry) = entry_by_line.get(&tracked.current) else {
                debug_assert!(
                    false,
                    "tracked pomodoro headline is not an entry"
                );
                continue;
            };
            let range = capture_pomodoros::pomodoro_block_range(
                &final_lines,
                tracked.current,
                end,
            );
            let final_start = range.start;
            let final_block = range
                .clone()
                .map(|index| final_lines[index].to_string())
                .collect::<Vec<_>>();
            let final_depths =
                block_depths(&final_lines, tracked.current, range);
            let before_refs = tracked
                .before_lines
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>();
            let before_depths =
                block_depths(&before_refs, 0, 0..tracked.before_lines.len());
            let status = match entry.state {
                capture_pomodoros::PomodoroState::Completed => {
                    PomodoroBlockStatus::Completed
                }
                capture_pomodoros::PomodoroState::Open
                    if entry.time_range.is_some() =>
                {
                    PomodoroBlockStatus::Running
                }
                capture_pomodoros::PomodoroState::Open => {
                    PomodoroBlockStatus::Queued
                }
            };
            let mut lines = if tracked.force_unchanged {
                final_block
                    .iter()
                    .zip(final_depths.iter().copied())
                    .map(|(text, depth)| {
                        PomodoroBlockLineJson::new(
                            text.clone(),
                            depth,
                            PomodoroBlockChange::Unchanged,
                            None,
                        )
                    })
                    .collect()
            } else {
                pair_lines(
                    &tracked.before_lines,
                    &before_depths,
                    &final_block,
                    &final_depths,
                    tracked.created,
                )
            };
            attach_clip_marks(&mut lines, final_start, clip_marks);
            for line in lines.iter_mut() {
                if line.change == PomodoroBlockChange::Added
                    && line.reason.is_none()
                {
                    let trimmed = line.text.trim_start();
                    for (link, reason) in successor_reasons.iter() {
                        if trimmed == format!("- {link}").as_str() {
                            line.reason = Some(reason);
                            break;
                        }
                    }
                }
            }
            blocks.push(PomodoroBlockJson {
                relative_target: self.relative_target.clone(),
                line: tracked.current + 1,
                name: entry.name.clone(),
                time_range: entry.time_range.clone(),
                tracked: headline_is_tracked(
                    final_lines.get(tracked.current).copied(),
                ),
                off_clock: !headline_is_tracked(
                    final_lines.get(tracked.current).copied(),
                ),
                status,
                created: tracked.created,
                removed: false,
                roles: tracked.roles,
                lines,
            });
        }
        blocks
    }
}

/// End of the `## Pomodoros` section in 0-based line coordinates.
fn section_end(lines: &[&str]) -> Option<usize> {
    pomodoro::pomodoros_section_range(lines).map(|range| range.end)
}

/// Exact-text fallback for a headline Myers left unmapped: a moved block
/// surfaces as delete+insert, so search the other snapshot's entry
/// headlines for the same bytes. Nearest to the old index wins; `None`
/// when no entry carries that text.
fn find_moved_headline(
    headline_text: Option<&str>,
    other_lines: &[&str],
    other_scan: &capture_pomodoros::PomodoroScan,
    hint: usize,
) -> Option<usize> {
    let wanted = headline_text?;
    other_scan
        .entries
        .iter()
        .map(|entry| entry.line.saturating_sub(1))
        .filter(|index| other_lines.get(*index).copied() == Some(wanted))
        .min_by_key(|index| index.abs_diff(hint))
}

/// Pin every planner ref to post-state coordinates. A `Resolve` before
/// reads the line map at `after`; a missing `after` reads it at `before`.
/// Every resolved `after` must be an entry headline in the post scan and
/// every `At` before one in the pre scan; anything else is a planner bug.
#[allow(clippy::too_many_arguments)]
fn resolve_refs(
    refs: Vec<PomodoroBlockRef>,
    pre_scan: &capture_pomodoros::PomodoroScan,
    post_scan: &capture_pomodoros::PomodoroScan,
    pre_lines: &[&str],
    post_lines: &[&str],
    old_to_new: &BTreeMap<usize, usize>,
    new_to_old: &BTreeMap<usize, usize>,
) -> Vec<ResolvedBlockRef> {
    let pre_entries = pre_scan
        .entries
        .iter()
        .map(|entry| entry.line.saturating_sub(1))
        .collect::<std::collections::BTreeSet<_>>();
    let post_entries = post_scan
        .entries
        .iter()
        .map(|entry| entry.line.saturating_sub(1))
        .collect::<std::collections::BTreeSet<_>>();
    let pinned_after = refs
        .iter()
        .filter_map(|item| match (item.before, item.after) {
            (PomodoroBlockBefore::At(before), Some(after))
                if post_entries.contains(&after) =>
            {
                Some((before, after))
            }
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    // A `Resolve` ref can share its post headline with a second, explicit
    // ref that records the pre-write position of a restamped entry. Prefer
    // that pinned identity when the headline bytes changed and the line map
    // therefore cannot recover it.
    let pinned_before = refs
        .iter()
        .filter_map(|item| match (item.before, item.after) {
            (PomodoroBlockBefore::At(before), Some(after))
                if pre_entries.contains(&before)
                    && post_entries.contains(&after) =>
            {
                Some((after, before))
            }
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    let mut resolved = Vec::with_capacity(refs.len());
    for item in refs {
        match (item.before, item.after) {
            (PomodoroBlockBefore::At(before), Some(after)) => {
                if pre_entries.contains(&before)
                    && post_entries.contains(&after)
                {
                    resolved.push(ResolvedBlockRef {
                        role: item.role,
                        before: PomodoroBlockBefore::At(before),
                        after,
                        force_unchanged: false,
                    });
                } else {
                    debug_assert!(
                        false,
                        "pomodoro block ref names a non-entry headline: \
                         role {:?} before {before} (pre {pre_entries:?}) \
                         after {after} (post {post_entries:?})",
                        item.role,
                    );
                }
            }
            (PomodoroBlockBefore::At(before), None) => {
                if !pre_entries.contains(&before) {
                    debug_assert!(
                        false,
                        "pomodoro block ref names a non-entry headline"
                    );
                    continue;
                }
                match pinned_after
                    .get(&before)
                    .copied()
                    .or_else(|| old_to_new.get(&before).copied())
                {
                    Some(mapped) if post_entries.contains(&mapped) => {
                        resolved.push(ResolvedBlockRef {
                            role: item.role,
                            before: PomodoroBlockBefore::At(before),
                            after: mapped,
                            force_unchanged: false,
                        });
                    }
                    // The headline moved: locate it by its bytes.
                    _ => match find_moved_headline(
                        pre_lines.get(before).copied(),
                        post_lines,
                        post_scan,
                        before,
                    ) {
                        Some(moved) => resolved.push(ResolvedBlockRef {
                            role: item.role,
                            before: PomodoroBlockBefore::At(before),
                            after: moved,
                            force_unchanged: false,
                        }),
                        None => debug_assert!(
                            false,
                            "changed pomodoro headline needs an explicit after"
                        ),
                    },
                }
            }
            (PomodoroBlockBefore::Resolve, Some(after)) => {
                if !post_entries.contains(&after) {
                    debug_assert!(
                        false,
                        "pomodoro block ref names a non-entry headline"
                    );
                    continue;
                }
                match pinned_before
                    .get(&after)
                    .copied()
                    .or_else(|| new_to_old.get(&after).copied())
                {
                    Some(mapped) if pre_entries.contains(&mapped) => {
                        resolved.push(ResolvedBlockRef {
                            role: item.role,
                            before: PomodoroBlockBefore::At(mapped),
                            after,
                            force_unchanged: false,
                        });
                    }
                    // The headline moved: locate it by its bytes.
                    _ => match find_moved_headline(
                        post_lines.get(after).copied(),
                        pre_lines,
                        pre_scan,
                        after,
                    ) {
                        Some(moved) => resolved.push(ResolvedBlockRef {
                            role: item.role,
                            before: PomodoroBlockBefore::At(moved),
                            after,
                            force_unchanged: false,
                        }),
                        None => debug_assert!(
                            false,
                            "changed or created pomodoro needs an explicit before"
                        ),
                    },
                }
            }
            (PomodoroBlockBefore::Resolve, None)
            | (PomodoroBlockBefore::Created, None) => {
                debug_assert!(
                    false,
                    "pomodoro block ref needs an explicit after line"
                );
            }
            // Removals never reach resolution: `track_item` filters them
            // out before this match.
            (PomodoroBlockBefore::Removed(_), _) => {
                debug_assert!(
                    false,
                    "removed pomodoro block ref reached resolution"
                );
            }
            (PomodoroBlockBefore::Created, Some(after)) => {
                if post_entries.contains(&after) {
                    resolved.push(ResolvedBlockRef {
                        role: item.role,
                        before: PomodoroBlockBefore::Created,
                        after,
                        force_unchanged: false,
                    });
                } else {
                    debug_assert!(
                        false,
                        "pomodoro block ref names a non-entry headline"
                    );
                }
            }
        }
    }
    resolved
}

/// Report touches no planner claimed: a post entry whose block gained a
/// line or whose mapped pre-block lost one gets an implicit `changed`
/// ref. A rewritten headline with no ref is a planner bug: debug builds
/// panic, release builds show the block with every line unchanged rather
/// than a guessed diff. A pre-entry that vanished without a ref is the
/// same bug.
#[allow(clippy::too_many_arguments)]
fn autodetect(
    resolved: &mut Vec<ResolvedBlockRef>,
    removed: &std::collections::BTreeSet<usize>,
    pre_lines: &[&str],
    post_lines: &[&str],
    pre_scan: &capture_pomodoros::PomodoroScan,
    post_scan: &capture_pomodoros::PomodoroScan,
    pre_section_end: usize,
    post_section_end: usize,
    old_to_new: &BTreeMap<usize, usize>,
    new_to_old: &BTreeMap<usize, usize>,
    tracked_current: &std::collections::BTreeSet<usize>,
) {
    let pre_entries = pre_scan
        .entries
        .iter()
        .map(|entry| entry.line.saturating_sub(1))
        .collect::<std::collections::BTreeSet<_>>();
    // Myers reports a moved block as delete+insert, so a line whose bytes
    // survive unmapped on the other side moved rather than changed.
    let pre_unmapped = pre_lines
        .iter()
        .enumerate()
        .filter(|(index, _)| !old_to_new.contains_key(index))
        .map(|(_, text)| *text)
        .collect::<std::collections::BTreeSet<_>>();
    let post_unmapped = post_lines
        .iter()
        .enumerate()
        .filter(|(index, _)| !new_to_old.contains_key(index))
        .map(|(_, text)| *text)
        .collect::<std::collections::BTreeSet<_>>();
    let mut claimed = resolved
        .iter()
        .map(|item| item.after)
        .collect::<std::collections::BTreeSet<_>>();
    for entry in &post_scan.entries {
        let headline = entry.line.saturating_sub(1);
        // Task rows inside ## Pomodoros are not sessions: they carry no
        // placeholder and no time range, so status rewrites of those rows
        // must not participate in session identity. Skipping them here (and
        // in the vanished loop below) keeps the tracker consistent without
        // requiring explicit refs for every task edit.
        if !entry.placeholder && entry.time_range.is_none() {
            continue;
        }
        if claimed.contains(&headline) {
            continue;
        }
        let range = capture_pomodoros::pomodoro_block_range(
            post_lines,
            headline,
            post_section_end,
        );
        let gained = range.clone().any(|index| {
            !new_to_old.contains_key(&index)
                && !pre_unmapped.contains(post_lines[index])
        });
        let mapped_headline = new_to_old.get(&headline).copied();
        let lost = match mapped_headline {
            Some(mapped) if pre_entries.contains(&mapped) => {
                capture_pomodoros::pomodoro_block_range(
                    pre_lines,
                    mapped,
                    pre_section_end,
                )
                .any(|index| {
                    !old_to_new.contains_key(&index)
                        && !post_unmapped.contains(pre_lines[index])
                })
            }
            _ => false,
        };
        if !gained && !lost {
            continue;
        }
        match mapped_headline {
            Some(mapped) if pre_entries.contains(&mapped) => {
                claimed.insert(headline);
                resolved.push(ResolvedBlockRef {
                    role: PomodoroBlockRole::Changed,
                    before: PomodoroBlockBefore::At(mapped),
                    after: headline,
                    force_unchanged: false,
                });
            }
            _ => {
                // Genuinely new only when no line survived. Anything else
                // is a rewritten or moved headline with no ref: show the
                // block with every line unchanged rather than a guessed
                // diff.
                let any_mapped =
                    range.clone().any(|index| new_to_old.contains_key(&index));
                let all_new = range.clone().all(|index| {
                    new_to_old.contains_key(&index)
                        || !pre_unmapped.contains(post_lines[index])
                });
                claimed.insert(headline);
                if !any_mapped && all_new {
                    resolved.push(ResolvedBlockRef {
                        role: PomodoroBlockRole::Changed,
                        before: PomodoroBlockBefore::Created,
                        after: headline,
                        force_unchanged: false,
                    });
                } else {
                    debug_assert!(
                        false,
                        "rewritten pomodoro headline has no ref"
                    );
                    resolved.push(ResolvedBlockRef {
                        role: PomodoroBlockRole::Changed,
                        before: PomodoroBlockBefore::Created,
                        after: headline,
                        force_unchanged: true,
                    });
                }
            }
        }
    }
    // A pre-entry with no mapping and no claimant is dropped silently
    // in release builds; debug builds panic. Currently tracked headlines
    // stay with `forward`: an unref'd deletion panics there as a tracked
    // headline lost.
    for entry in &pre_scan.entries {
        let headline = entry.line.saturating_sub(1);
        // Task rows are not sessions (see post loop above): an in-place
        // status flip of a `#task` row inside ## Pomodoros changes no
        // session headline, so it must not trip the vanished-entry guard.
        if !entry.placeholder && entry.time_range.is_none() {
            continue;
        }
        if tracked_current.contains(&headline) {
            continue;
        }
        if removed.contains(&headline) {
            continue;
        }
        if old_to_new.contains_key(&headline) {
            continue;
        }
        let claimed_before = resolved
            .iter()
            .any(|item| item.before == PomodoroBlockBefore::At(headline));
        if claimed_before {
            continue;
        }
        // A moved block surfaces as delete+insert under Myers, so an
        // unmapped headline whose bytes survive as a post entry moved
        // rather than vanished: whole-item starts displace completed
        // entries this way while the Started ref covers the rewritten
        // headline. Only a headline gone from the post image is a vanish.
        if find_moved_headline(
            pre_lines.get(headline).copied(),
            post_lines,
            post_scan,
            headline,
        )
        .is_some()
        {
            continue;
        }
        debug_assert!(false, "pomodoro entry vanished without a ref");
    }
}

/// One Pomodoro block in its final state, at batch level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PomodoroBlockJson {
    pub(super) relative_target: String,
    pub(super) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) time_range: Option<String>,
    /// Deprecated f6 field, retained for one release train. Omitted when true.
    #[serde(skip_serializing_if = "is_true")]
    pub(super) tracked: bool,
    /// Whether the ledger entry is off the work clock. Omitted when false.
    #[serde(skip_serializing_if = "is_false")]
    pub(super) off_clock: bool,
    pub(super) status: PomodoroBlockStatus,
    pub(super) created: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) removed: bool,
    pub(super) roles: Vec<PomodoroBlockRole>,
    pub(super) lines: Vec<PomodoroBlockLineJson>,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn is_true(value: &bool) -> bool {
    *value
}

fn headline_is_tracked(headline: Option<&str>) -> bool {
    !headline.is_some_and(|text| {
        matches!(session_clock(text), SessionClock::OffClock { .. })
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PomodoroBlockStatus {
    Completed,
    Running,
    Queued,
}

/// Shared line schema, kept under the historic Pomodoro names so
/// existing tests and JSON stay byte-identical.
pub(super) type PomodoroBlockLineJson = BlockLineJson;
pub(super) type PomodoroBlockChange = BlockLineChange;

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_of(text: &str) -> Vec<&str> {
        text.lines().collect()
    }

    #[test]
    fn block_range_keeps_tab_children_and_interior_blanks() {
        let text = "## Pomodoros\n\
             - [ ] (**0620-0710** [t:: 50m]) — CLEANUP\n\
             \t- [[sase#^one]]\n\
             \n\
             \t- [[sase#^two]]\n\
             - [ ] () — GTD\n";
        let lines = lines_of(text);
        assert_eq!(
            capture_pomodoros::pomodoro_block_range(&lines, 1, lines.len()),
            1..5
        );
    }

    #[test]
    fn block_range_trims_trailing_blanks_and_stops_at_zero_indent() {
        let text = "## Pomodoros\n\
             - [ ] () — A\n\
             \t- child\n\
             \n\
             \n\
             ## Later\n";
        let lines = lines_of(text);
        assert_eq!(
            capture_pomodoros::pomodoro_block_range(&lines, 1, lines.len()),
            1..3
        );
    }

    #[test]
    fn block_range_supports_two_space_and_mixed_indentation() {
        let text = concat!(
            "## Pomodoros\n",
            "- [ ] () — A\n",
            "  - two spaces\n",
            "\t- tab\n",
            "\t  - mixed\n",
            "- [ ] () — B\n",
        );
        let lines = lines_of(text);
        assert_eq!(
            capture_pomodoros::pomodoro_block_range(&lines, 1, lines.len()),
            1..5
        );
    }

    #[test]
    fn block_range_keeps_fenced_child_lines_verbatim() {
        let text = "## Pomodoros\n\
             - [ ] () — A\n\
             \t```\n\
             \tcode\n\
             \t```\n\
             \t- after fence\n\
             - [ ] () — B\n";
        let lines = lines_of(text);
        assert_eq!(
            capture_pomodoros::pomodoro_block_range(&lines, 1, lines.len()),
            1..6
        );
    }

    #[test]
    fn block_range_stops_at_section_end_and_covers_last_entry() {
        let text = "## Pomodoros\n\
             - [ ] () — A\n\
             - [ ] () — B\n\
             \t- child\n";
        let lines = lines_of(text);
        assert_eq!(capture_pomodoros::pomodoro_block_range(&lines, 1, 3), 1..2);
        assert_eq!(
            capture_pomodoros::pomodoro_block_range(&lines, 2, lines.len()),
            2..4
        );
    }

    #[test]
    fn depth_counts_nested_list_items() {
        let text = "## Pomodoros\n\
             - [ ] () — A\n\
             \t- one\n\
             \t\t- two\n\
             \t\t\t- three\n";
        let lines = lines_of(text);
        assert_eq!(block_depths(&lines, 1, 1..5), vec![0, 1, 2, 3]);
    }

    #[test]
    fn depth_supports_two_space_and_mixed_indentation() {
        let text = concat!(
            "## Pomodoros\n",
            "- [ ] () — A\n",
            "  - two spaces\n",
            "\t- tab\n",
        );
        let lines = lines_of(text);
        assert_eq!(block_depths(&lines, 1, 1..4), vec![0, 1, 1]);
    }

    #[test]
    fn depth_continuation_lines_take_parent_depth_plus_one() {
        let text = "## Pomodoros\n\
             - [ ] () — A\n\
             \t- one\n\
             \t  wrapped text\n\
             \tplain continuation\n\
             \n";
        let lines = lines_of(text);
        assert_eq!(block_depths(&lines, 1, 1..5), vec![0, 1, 2, 1]);
    }

    #[test]
    fn pairing_replace_becomes_changed_with_before() {
        let before = vec!["- [ ] (**0620-0710** [t:: 50m]) — X".to_string()];
        let after = vec!["- [ ] (**0620-0735** [t:: 75m]) — X".to_string()];
        let rows = pair_lines(&before, &[0], &after, &[0], false);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].change, PomodoroBlockChange::Changed);
        assert_eq!(rows[0].before.as_deref(), Some(before[0].as_str()));
        assert_eq!(rows[0].depth, 0);
    }

    #[test]
    fn pairing_pure_insert_is_added_and_pure_delete_is_removed() {
        let before = vec!["- [ ] () — A".to_string()];
        let after =
            vec!["- [ ] () — A".to_string(), "\t- new child".to_string()];
        let rows = pair_lines(&before, &[0], &after, &[0, 1], false);
        assert_eq!(
            rows.iter().map(|row| row.change).collect::<Vec<_>>(),
            vec![PomodoroBlockChange::Unchanged, PomodoroBlockChange::Added]
        );
        let rows = pair_lines(&after, &[0, 1], &before, &[0], false);
        assert_eq!(
            rows.iter().map(|row| row.change).collect::<Vec<_>>(),
            vec![PomodoroBlockChange::Unchanged, PomodoroBlockChange::Removed]
        );
        assert_eq!(rows[1].depth, 1);
    }

    #[test]
    fn pairing_uneven_replace_splits_changed_added_removed() {
        let before = vec!["- old".to_string()];
        let after = vec!["- new".to_string(), "\t- extra".to_string()];
        let rows = pair_lines(&before, &[0], &after, &[0, 1], false);
        assert_eq!(
            rows.iter().map(|row| row.change).collect::<Vec<_>>(),
            vec![PomodoroBlockChange::Changed, PomodoroBlockChange::Added]
        );
        assert_eq!(rows[0].before.as_deref(), Some("- old"));

        let rows = pair_lines(&after, &[0, 1], &before, &[0], false);
        assert_eq!(
            rows.iter().map(|row| row.change).collect::<Vec<_>>(),
            vec![PomodoroBlockChange::Changed, PomodoroBlockChange::Removed]
        );
        assert!(rows[0].before.is_some());
    }

    #[test]
    fn pairing_created_block_is_all_added() {
        let after = vec!["- [ ] () — NEW".to_string(), "\t- child".to_string()];
        let rows = pair_lines(&[], &[], &after, &[0, 1], true);
        assert!(rows
            .iter()
            .all(|row| row.change == PomodoroBlockChange::Added));
        assert!(rows.iter().all(|row| row.before.is_none()));
    }

    fn tracker_with_items(
        items: &[(&str, &str, Vec<PomodoroBlockRef>)],
        final_contents: &str,
        relative_target: &str,
    ) -> Vec<PomodoroBlockJson> {
        let mut tracker =
            PomodoroBlockTracker::new(relative_target.to_string());
        for (pre, post, refs) in items {
            tracker.track_item(Some(pre), Some(post), refs.clone());
        }
        tracker.finish_with_successor_reasons(
            Some(final_contents),
            &std::collections::BTreeMap::new(),
            None,
        )
    }

    const LEDGER: &str = "## Pomodoros\n\
         - [ ] (**0620-0710** [t:: 50m]) — CLEANUP\n\
         \t- [[sase#^one]]\n\
         - [ ] () — GTD\n\
         \t- [[#^gtd]]\n";

    #[test]
    fn tracker_reports_one_cumulative_block_across_items() {
        let adjusted = LEDGER
            .replace("(**0620-0710** [t:: 50m])", "(**0620-0720** [t:: 60m])");
        let closed =
            adjusted.replace("- [ ] (**0620-0720**", "- [x] (**0620-0720**");
        let blocks = tracker_with_items(
            &[
                (
                    LEDGER,
                    adjusted.as_str(),
                    vec![PomodoroBlockRef::at(
                        PomodoroBlockRole::Adjusted,
                        1,
                        1,
                    )],
                ),
                (
                    adjusted.as_str(),
                    closed.as_str(),
                    vec![PomodoroBlockRef::at(PomodoroBlockRole::Closed, 1, 1)],
                ),
            ],
            closed.as_str(),
            "2026/20260930.md",
        );
        assert_eq!(blocks.len(), 1);
        let block = &blocks[0];
        assert_eq!(block.line, 2);
        assert_eq!(block.name.as_deref(), Some("CLEANUP"));
        assert_eq!(block.time_range.as_deref(), Some("0620-0720"));
        assert_eq!(block.status, PomodoroBlockStatus::Completed);
        assert!(!block.created);
        assert_eq!(
            block.roles,
            vec![PomodoroBlockRole::Adjusted, PomodoroBlockRole::Closed]
        );
        assert_eq!(block.lines[0].change, PomodoroBlockChange::Changed);
        assert_eq!(
            block.lines[0].before.as_deref(),
            Some("- [ ] (**0620-0710** [t:: 50m]) — CLEANUP")
        );
        assert_eq!(block.lines[1].change, PomodoroBlockChange::Unchanged);
    }

    #[test]
    fn tracker_autodetects_an_unreported_child_insert() {
        let text = "## Pomodoros\n- [ ] () — A\n";
        let with_child = "## Pomodoros\n- [ ] () — A\n\t- new\n";
        let blocks = tracker_with_items(
            &[(text, with_child, vec![])],
            with_child,
            "d.md",
        );
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].roles, vec![PomodoroBlockRole::Changed]);
        assert_eq!(blocks[0].lines[1].change, PomodoroBlockChange::Added);
    }

    #[test]
    fn tracker_forwards_a_tracked_block_across_an_insert_above() {
        let pre = "## Pomodoros\n- [ ] () — A\n\t- child\n";
        let adjusted =
            "## Pomodoros\n- [ ] (**0720-0745** [t:: 25m]) — A\n\t- child\n";
        let with_new = concat!(
            "## Pomodoros\n",
            "- [ ] () — NEW\n",
            "- [ ] (**0720-0745** [t:: 25m]) — A\n",
            "\t- child\n",
        );
        let blocks = tracker_with_items(
            &[
                (
                    pre,
                    adjusted,
                    vec![PomodoroBlockRef::at(
                        PomodoroBlockRole::Adjusted,
                        1,
                        1,
                    )],
                ),
                (
                    adjusted,
                    with_new,
                    vec![PomodoroBlockRef::created(PomodoroBlockRole::Next, 1)],
                ),
            ],
            with_new,
            "d.md",
        );
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].name.as_deref(), Some("A"));
        assert_eq!(blocks[0].line, 3);
        assert_eq!(blocks[0].roles, vec![PomodoroBlockRole::Adjusted]);
        assert_eq!(blocks[1].name.as_deref(), Some("NEW"));
        assert_eq!(blocks[1].line, 2);
        assert!(blocks[1].created);
    }

    #[test]
    fn tracker_resolves_created_before_and_reports_roles_once() {
        let text = "## Pomodoros\n- [ ] () — A\n";
        let with_child = "## Pomodoros\n- [ ] () — A\n\t- new\n";
        let blocks = tracker_with_items(
            &[(
                text,
                with_child,
                vec![PomodoroBlockRef::resolved(PomodoroBlockRole::Next, 1)],
            )],
            with_child,
            "d.md",
        );
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].roles, vec![PomodoroBlockRole::Next]);
        assert!(!blocks[0].created);
    }

    #[test]
    #[cfg_attr(not(debug_assertions), ignore)]
    #[should_panic(expected = "non-entry headline")]
    fn resolution_rejects_a_non_entry_after() {
        let mut tracker = PomodoroBlockTracker::new("d.md".to_string());
        tracker.track_item(
            Some(LEDGER),
            Some(LEDGER),
            vec![PomodoroBlockRef::at(PomodoroBlockRole::Adjusted, 1, 0)],
        );
    }

    #[test]
    #[cfg_attr(not(debug_assertions), ignore)]
    #[should_panic(expected = "rewritten pomodoro headline has no ref")]
    fn unreported_headline_rewrite_emits_unchanged_block() {
        let rewritten = LEDGER.replace(
            "- [ ] (**0620-0710** [t:: 50m]) — CLEANUP",
            "- [ ] (**0620-0735** [t:: 75m]) — CLEANUP",
        );
        let blocks = tracker_with_items(
            &[(LEDGER, &rewritten, vec![])],
            &rewritten,
            "d.md",
        );
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].roles, vec![PomodoroBlockRole::Changed]);
        assert!(blocks[0]
            .lines
            .iter()
            .all(|row| row.change == PomodoroBlockChange::Unchanged));
    }

    #[test]
    #[cfg_attr(not(debug_assertions), ignore)]
    #[should_panic(expected = "pomodoro entry vanished without a ref")]
    fn vanished_entry_is_dropped_silently() {
        let dropped = "## Pomodoros\n- [ ] () — GTD\n\t- [[#^gtd]]\n";
        let blocks =
            tracker_with_items(&[(LEDGER, dropped, vec![])], dropped, "d.md");
        assert!(blocks.is_empty());
    }

    #[test]
    #[cfg_attr(not(debug_assertions), ignore)]
    #[should_panic(expected = "tracked pomodoro headline lost")]
    fn forwarding_panics_when_a_tracked_headline_is_deleted() {
        let mut tracker = PomodoroBlockTracker::new("d.md".to_string());
        tracker.track_item(
            Some(LEDGER),
            Some(LEDGER),
            vec![PomodoroBlockRef::at(PomodoroBlockRole::Adjusted, 1, 1)],
        );
        let dropped = "## Pomodoros\n- [ ] () — GTD\n\t- [[#^gtd]]\n";
        tracker.track_item(Some(LEDGER), Some(dropped), vec![]);
    }
}
