//! Note-local task settlement shared by reconcile and note writers.
//!
//! Settlement applies the local future-schedule Blocked rule, then the
//! status-group and badge transform for grouping-eligible notes.
//! [`settle_note`] is pure: it does not inspect the vault, resolve
//! dependencies, read the clock, or write files. [`SettleContext`] gives a
//! writer what the transform needs from outside the note.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use similar::{Algorithm, DiffOp};

use super::{
    capture::CaptureError,
    freshness::placement::prune_unblocked,
    lane_facts::{check_reads, LaneFacts},
    ledger_place, pomodoro as native_pomodoro,
    task_status_groups::{
        self, GroupedSection, Grouping, GroupingWarning, TaskClassification,
        TransformOutput,
    },
    task_status_hooks::{self, grouping_eligible_relative_note},
    task_status_hooks_write::InputSnapshot,
};

/// Result of the pure note-local settle pass. Line-map keys and values are
/// zero-based physical line indices; removed input lines have no entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettleOutput {
    pub(crate) contents: String,
    pub(crate) changed: bool,
    pub(crate) line_map: BTreeMap<usize, usize>,
    pub(crate) grouped_sections: Vec<GroupedSection>,
    pub(crate) warnings: Vec<GroupingWarning>,
}

/// What the notes settled in one write share. Construct one per write, so
/// the Tasks settings, daily path, date, lane layout, and agent answers are
/// the same for every staged note.
///
/// The layout and the answers come from files the write may not touch. The
/// writer checks [`Self::reads`] with its other inputs, or calls
/// [`Self::check_reads`] just before it replaces a note.
pub(crate) struct SettleContext {
    today: NaiveDate,
    classification: TaskClassification,
    daily_path: PathBuf,
    lanes: LaneFacts<'static>,
}

impl SettleContext {
    pub(crate) fn for_vault(vault: &Path) -> Self {
        Self::with_staged(vault, BTreeMap::new())
    }

    /// Like [`Self::for_vault`], for a write that may also stage agent notes.
    /// `staged` has final text by vault-relative path, and an agent note in
    /// it is read from there instead of from disk.
    pub(crate) fn with_staged(
        vault: &Path,
        staged: BTreeMap<PathBuf, String>,
    ) -> Self {
        let daily_path = native_pomodoro::day_file_for(vault);
        let daily_relative = daily_path
            .strip_prefix(vault)
            .unwrap_or(&daily_path)
            .to_path_buf();
        let today = task_status_hooks::daily_anchor_date(
            &daily_path,
            crate::native::env::current_datetime().date(),
        );
        let settings = task_status_hooks::read_tasks_settings(vault);
        Self {
            today,
            classification: task_status_hooks::task_group_classification(
                &settings,
            ),
            daily_path: daily_relative,
            lanes: LaneFacts::with_notes(vault, move |note| {
                staged.get(note).cloned()
            }),
        }
    }

    /// [`Self::with_staged`] for final text by full path.
    pub(crate) fn with_staged_files<'f>(
        vault: &Path,
        files: impl IntoIterator<Item = (&'f Path, &'f str)>,
    ) -> Self {
        let staged = files
            .into_iter()
            .filter_map(|(path, text)| {
                let note = path.strip_prefix(vault).ok()?;
                Some((note.to_path_buf(), text.to_owned()))
            })
            .collect();
        Self::with_staged(vault, staged)
    }

    /// Settle a staged note by its vault-relative path.
    pub(crate) fn settle_written_note(
        &self,
        relative_path: &Path,
        contents: &str,
    ) -> SettleOutput {
        let agents = |line: &str| self.lanes.answer(relative_path, line);
        // Only a note that is grouped needs the config.
        let grouping = if grouping_eligible_relative_note(
            relative_path,
            contents,
            &self.daily_path,
        ) {
            Grouping {
                classification: &self.classification,
                layout: self.lanes.layout(),
                agents: &agents,
            }
        } else {
            Grouping::keep(&self.classification)
        };
        settle_note(
            relative_path,
            contents,
            self.today,
            &grouping,
            &self.daily_path,
        )
    }

    /// The day every note of this write is settled for.
    pub(crate) fn today(&self) -> NaiveDate {
        self.today
    }

    /// Only the schedule part of settling: no task moves, so every line keeps
    /// its number.
    pub(crate) fn settle_schedules(&self, contents: &str) -> String {
        settle_local_schedules(contents, self.today, &self.classification)
    }

    /// The files outside the write that decided a layout or an agent answer
    /// so far, for the writer's stale-input check.
    pub(crate) fn reads(&self) -> Vec<InputSnapshot> {
        self.lanes.reads()
    }

    /// Refuse when one of [`Self::reads`] has changed.
    pub(crate) fn check_reads(&self) -> Result<(), CaptureError> {
        check_reads(&self.lanes.reads())
    }
}

/// Settle every staged note in a writer's postimage map before staging.
/// Settled notes pass through unchanged, so composing this into a writer is
/// idempotent. Returns the files the writer must add to its stale-input
/// check.
#[must_use = "the write must refuse when one of these files changes"]
pub(crate) fn settle_plan_postimages(
    vault: &Path,
    postimages: &mut BTreeMap<PathBuf, String>,
) -> Vec<InputSnapshot> {
    let (settled, reads) = settle_plan_notes(vault, postimages);
    *postimages = settled.notes;
    reads
}

/// Every note a write stages, settled, and where its lines went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettledNotes {
    /// Final text by vault-relative path.
    pub(crate) notes: BTreeMap<PathBuf, String>,
    /// [`SettleOutput::line_map`] of each note that settling changed.
    moved: BTreeMap<PathBuf, BTreeMap<usize, usize>>,
}

impl SettledNotes {
    /// Where a zero-based line of the planned note `path` ended up.
    pub(crate) fn line(&self, path: &Path, line: usize) -> Option<usize> {
        match self.moved.get(path) {
            Some(lines) => lines.get(&line).copied(),
            None => Some(line),
        }
    }
}

/// [`settle_plan_postimages`] for a writer that must follow a planned line
/// into the final note, because settling may regroup its tasks. The files are
/// apart from the notes, so a writer cannot overlook them.
pub(crate) fn settle_plan_notes(
    vault: &Path,
    planned: &BTreeMap<PathBuf, String>,
) -> (SettledNotes, Vec<InputSnapshot>) {
    let context = SettleContext::with_staged(vault, planned.clone());
    let mut notes = planned.clone();
    let mut moved = BTreeMap::new();
    for (relative, contents) in &mut notes {
        let settled = context.settle_written_note(relative, contents);
        if settled.changed {
            *contents = settled.contents;
            moved.insert(relative.clone(), settled.line_map);
        }
    }
    (SettledNotes { notes, moved }, context.reads())
}

/// Settle note-local state without reading the filesystem or clock.
/// `relative_path` and `daily_path` are vault-relative paths. `grouping`
/// carries the lane layout and what is known about linked agents; its agent
/// answers are asked about each task's line as the schedule rule left it.
pub(crate) fn settle_note(
    relative_path: &Path,
    contents: &str,
    today: NaiveDate,
    grouping: &Grouping<'_>,
    daily_path: &Path,
) -> SettleOutput {
    let classification = grouping.classification;
    let scheduled = settle_local_schedules(contents, today, classification);
    let daily =
        task_status_hooks::canonical_daily_date(relative_path).is_some();
    let sorted = daily.then(|| ledger_place::sort_closed_pomodoros(&scheduled));
    let locally_settled = sorted
        .as_ref()
        .map(|result| result.contents.as_str())
        .unwrap_or(&scheduled);
    let transformed = if grouping_eligible_relative_note(
        relative_path,
        locally_settled,
        daily_path,
    ) {
        task_status_groups::transform(locally_settled, grouping)
    } else {
        TransformOutput {
            contents: locally_settled.to_string(),
            changed: false,
            grouped_sections: Vec::new(),
            warnings: Vec::new(),
        }
    };
    let line_map = if daily {
        sorted
            .as_ref()
            .map(|result| result.line_map.clone())
            .unwrap_or_default()
    } else {
        map_surviving_lines(contents, &transformed.contents, classification)
    };
    SettleOutput {
        changed: transformed.contents != contents,
        contents: transformed.contents,
        line_map,
        grouped_sections: transformed.grouped_sections,
        warnings: transformed.warnings,
    }
}

/// Apply only the local future-schedule part of reconcile. This intentionally
/// does not stamp `[unblocked::]`; it only mirrors the `MarkBlocked` status
/// swap and stale `[unblocked::]` prune on rows with a future local schedule.
fn settle_local_schedules(
    contents: &str,
    today: NaiveDate,
    classification: &TaskClassification,
) -> String {
    let lines = task_status_hooks::logical_lines(contents);
    let mut segments = contents
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    if lines.is_empty() || segments.is_empty() || lines.len() != segments.len()
    {
        return contents.to_string();
    }

    let mut changed = false;
    for (line_index, line) in lines.iter().enumerate() {
        let leading = line
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        let Some(marker_end) =
            task_status_hooks::after_list_marker(line, leading)
        else {
            continue;
        };
        let mut checkbox_start = marker_end;
        while line
            .as_bytes()
            .get(checkbox_start)
            .is_some_and(u8::is_ascii_whitespace)
        {
            checkbox_start += 1;
        }
        if line.as_bytes().get(checkbox_start) != Some(&b'[') {
            continue;
        }
        let Some(close_offset) = line[checkbox_start + 1..].find(']') else {
            continue;
        };
        let close = checkbox_start + 1 + close_offset;
        let mut symbols = line[checkbox_start + 1..close].chars();
        let Some(status) = symbols.next() else {
            continue;
        };
        if symbols.next().is_some() || !classification.is_open_status(status) {
            continue;
        }
        let after_checkbox = &line[close + 1..];
        if !after_checkbox.is_empty()
            && !after_checkbox.starts_with(char::is_whitespace)
        {
            continue;
        }
        let body = after_checkbox.trim_start();
        if !classification.matches_task_filter(body) {
            continue;
        }
        let block_id = task_status_hooks::trailing_block_id(body);
        let metadata =
            task_status_hooks::task_metadata(body, block_id.as_deref());
        if !metadata
            .scheduled
            .is_some_and(|scheduled| scheduled > today)
        {
            continue;
        }

        let mut rewritten = (*line).to_string();
        if status != '?' {
            let local_status_offset = checkbox_start + 1;
            let status_end = local_status_offset + status.len_utf8();
            rewritten.replace_range(local_status_offset..status_end, "?");
        }
        if let Some(pruned) = prune_unblocked(&rewritten, today) {
            rewritten = pruned;
        }
        if rewritten != *line {
            let segment = &mut segments[line_index];
            let ending = if segment.ends_with("\r\n") {
                "\r\n"
            } else if segment.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            *segment = format!("{rewritten}{ending}");
            changed = true;
        }
    }

    if changed {
        segments.concat()
    } else {
        contents.to_string()
    }
}

/// Map surviving lines through scheduling and regrouping. Myers matches the
/// stable runs; exact-text fallback accounts for moved subtrees, and a stable
/// task-row key follows rows whose status or stale `[unblocked::]` field was
/// rewritten.
fn map_surviving_lines(
    before: &str,
    after: &str,
    classification: &TaskClassification,
) -> BTreeMap<usize, usize> {
    let before_lines = task_status_hooks::logical_lines(before);
    let after_lines = task_status_hooks::logical_lines(after);
    let mut mapped = BTreeMap::new();
    let mut used = BTreeSet::new();
    for operation in similar::capture_diff_slices(
        Algorithm::Myers,
        &before_lines,
        &after_lines,
    ) {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = operation
        {
            for offset in 0..len {
                mapped.insert(old_index + offset, new_index + offset);
                used.insert(new_index + offset);
            }
        }
    }

    for (old_index, line) in before_lines.iter().enumerate() {
        if mapped.contains_key(&old_index) {
            continue;
        }
        let exact = after_lines
            .iter()
            .enumerate()
            .filter(|(index, candidate)| {
                !used.contains(index) && candidate == &line
            })
            .min_by_key(|(index, _)| index.abs_diff(old_index))
            .map(|(index, _)| index);
        let task_key = task_line_key(line, classification);
        let rewritten_task = task_key.as_ref().and_then(|key| {
            after_lines
                .iter()
                .enumerate()
                .filter(|(index, candidate)| {
                    !used.contains(index)
                        && task_line_key(candidate, classification).as_ref()
                            == Some(key)
                })
                .min_by_key(|(index, _)| index.abs_diff(old_index))
                .map(|(index, _)| index)
        });
        if let Some(new_index) = exact.or(rewritten_task) {
            mapped.insert(old_index, new_index);
            used.insert(new_index);
        }
    }
    mapped
}

/// Stable identity for a task row across status changes and stale
/// `[unblocked::]` pruning. The checkbox status and the prunable field are
/// omitted; the list marker and remaining task tokens still distinguish rows.
fn task_line_key(
    line: &str,
    classification: &TaskClassification,
) -> Option<String> {
    let leading = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let marker_end = task_status_hooks::after_list_marker(line, leading)?;
    let mut checkbox_start = marker_end;
    while line
        .as_bytes()
        .get(checkbox_start)
        .is_some_and(u8::is_ascii_whitespace)
    {
        checkbox_start += 1;
    }
    if line.as_bytes().get(checkbox_start) != Some(&b'[') {
        return None;
    }
    let close = checkbox_start + 1 + line[checkbox_start + 1..].find(']')?;
    let mut status = line[checkbox_start + 1..close].chars();
    status.next()?;
    if status.next().is_some() {
        return None;
    }
    let body = line[close + 1..].trim_start();
    if !classification.matches_task_filter(body) {
        return None;
    }
    let mut skipping_unblocked = false;
    let stable_tokens = body
        .split_whitespace()
        .filter(|token| {
            if skipping_unblocked {
                skipping_unblocked = !token.contains(']');
                return false;
            }
            if token.starts_with("[unblocked::") {
                skipping_unblocked = !token.contains(']');
                return false;
            }
            true
        })
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!("{}[?] {stable_tokens}", &line[..checkbox_start]))
}

#[cfg(test)]
pub(crate) mod tests;
