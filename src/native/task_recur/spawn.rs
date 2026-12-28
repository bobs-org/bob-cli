//! Pure planner for closing one recurring task and moving its recipe into the
//! next occurrence. The caller owns IO and applies `postimage` atomically.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
};

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use serde::Serialize;

use crate::native::{
    capture::{
        first_child_indentation, leading_spaces_or_tabs_len, line_spans,
        parse_managed_task_log_marker, ManagedTaskLogKind,
    },
    capture_block_ids::{is_minted_occurrence_id, mint_occurrence_block_id},
    capture_schedule_log,
    capture_task_toggle::child_block_end_line,
    collect_done::{block_id_occurrences_in_text, split_line_ending},
    config::AutoLink,
    dataview::{parse_details, TaskFormat},
    freshness::state::checklist_from_tags,
    markdown,
    note_tasks::{self, NoteTask},
    task_anatomy::{self, AnatomyRole},
    task_block_layout::{TaskBlock, Zone},
    task_children::{ManagedLinkKind, TaskChildKind},
    task_close_fields::{self, CloseStatus},
    task_dependencies::blocks::{direct_child_lines, is_cancel_log},
    task_fields::format_calendar_date,
    task_log_stamp,
    task_move::transplant::live_block_id_rows,
    task_recur::rule::{
        next_dates, normalize_rule_text, parse_rule, RuleError, TaskDates,
    },
    task_relations::{
        self,
        format::{
            format_linked_from_line, format_links_line, relation_insert_slot,
            RelationSlotKind,
        },
        LinkedFromLine, LinksLine,
    },
    task_reqs::{self, ReqMark, ReqNode},
    task_status_hooks::{self, TasksSettings},
};

const SKIP_REASON: &str = "skipped this occurrence";
const STOP_REASON: &str = "🛑 series ended";
const REOPEN_LOG_MARKER: &str = "📬 **REOPEN LOG**";
const REOPEN_LOG_BODY: &str = "reopened";

/// Close gesture for the recurring planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CloseKind {
    Done,
    Skip { reason: Option<String> },
    Stop { reason: Option<String> },
}

impl CloseKind {
    fn is_stop(&self) -> bool {
        matches!(self, Self::Stop { .. })
    }

    fn skipped(&self) -> bool {
        matches!(self, Self::Skip { .. })
    }

    fn stopped(&self) -> bool {
        self.is_stop()
    }

    fn cancel_log_reason(&self) -> Option<String> {
        match self {
            Self::Done => None,
            Self::Skip { reason } => Some(
                reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or(SKIP_REASON)
                    .to_string(),
            ),
            Self::Stop { reason } => match reason
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                Some(extra) => Some(format!("{STOP_REASON} · {extra}")),
                None => Some(STOP_REASON.to_string()),
            },
        }
    }

    fn close_mark(&self) -> char {
        match self {
            Self::Done => 'x',
            Self::Skip { .. } | Self::Stop { .. } => '-',
        }
    }

    fn close_status(&self) -> CloseStatus {
        match self {
            Self::Done => CloseStatus::Done,
            Self::Skip { .. } | Self::Stop { .. } => CloseStatus::Cancelled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RecurRefusalKind {
    TaskMissing,
    TaskNotOpen,
    NotRecurring,
    // Mirrors the JS twin's `unsupported_close_kind`; the Rust planner
    // accepts every `CloseKind`, so nothing here constructs it.
    #[allow(dead_code)]
    UnsupportedCloseKind,
    InvalidRule,
    Undated,
    MalformedRelation,
    DuplicateBlockId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecurRefusal {
    pub(crate) kind: RecurRefusalKind,
    pub(crate) message: String,
}

impl std::fmt::Display for RecurRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RecurRefusal {}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GestureClock {
    pub(crate) at: NaiveDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct DateSummary {
    pub(crate) start: Option<NaiveDate>,
    pub(crate) scheduled: Option<NaiveDate>,
    pub(crate) due: Option<NaiveDate>,
}

impl From<TaskDates> for DateSummary {
    fn from(value: TaskDates) -> Self {
        Self {
            start: value.start,
            scheduled: value.scheduled,
            due: value.due,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct RecurCloseSummary {
    pub(crate) spawn_line: String,
    pub(crate) next_dates: Option<DateSummary>,
    pub(crate) still_due: bool,
    pub(crate) skipped: bool,
    pub(crate) stopped: bool,
    pub(crate) moved_requirements: usize,
    pub(crate) moved_drawers: Vec<String>,
    pub(crate) moved_subtasks: usize,
    pub(crate) reset_requirements: usize,
    pub(crate) kept_notes: usize,
    pub(crate) kept_logs: usize,
    pub(crate) kept_stubs: usize,
    pub(crate) kept_once: usize,
    pub(crate) chain_target: Option<String>,
    pub(crate) minted_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecurClosePlan {
    pub(crate) postimage: String,
    pub(crate) summary: RecurCloseSummary,
}

/// Outcome of reversing a managed recurring close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReopenReversal {
    Pristine { postimage: String },
    SpawnEdited,
    NoSpawnFound,
}

pub(crate) struct RecurReopenInput<'a> {
    pub(crate) contents: &'a str,
    pub(crate) closed_line: usize,
    pub(crate) clock: GestureClock,
    pub(crate) auto_link: AutoLink,
    /// IDs from this note and its paired `done/` archive.
    pub(crate) used_ids: &'a HashSet<String>,
    pub(crate) settings: &'a TasksSettings,
}

pub(crate) struct RecurCloseInput<'a> {
    pub(crate) contents: &'a str,
    pub(crate) note_path: &'a Path,
    pub(crate) task_line: usize,
    pub(crate) kind: CloseKind,
    pub(crate) clock: GestureClock,
    pub(crate) auto_link: AutoLink,
    /// IDs from this note and its paired `done/` archive.
    pub(crate) used_ids: &'a HashSet<String>,
    pub(crate) settings: &'a TasksSettings,
}

pub(crate) fn plan_recurring_close(
    input: RecurCloseInput<'_>,
) -> Result<RecurClosePlan, RecurRefusal> {
    let scan = note_tasks::scan(input.contents, input.settings);
    let task = scan.task_at(input.task_line).ok_or_else(|| {
        refusal(
            RecurRefusalKind::TaskMissing,
            "recurring task line was not found",
        )
    })?;
    if matches!(task.status_symbol, 'x' | 'X' | '-') {
        return Err(refusal(
            RecurRefusalKind::TaskNotOpen,
            "recurring task is already closed",
        ));
    }

    let original_line = logical_lines(input.contents)
        .get(input.task_line)
        .cloned()
        .ok_or_else(|| {
            refusal(RecurRefusalKind::TaskMissing, "task line was not found")
        })?;
    let format = TaskFormat::Dataview;
    if !crate::native::task_complete::is_recurring_task_line(&original_line) {
        return Err(refusal(
            RecurRefusalKind::NotRecurring,
            "task has no recurrence rule",
        ));
    }
    if input.kind.is_stop() {
        return plan_stop(&input, &original_line);
    }
    // The Tasks parser consumes recognized suffix fields from the right;
    // peel the trailing block link first so a valid repeat field remains
    // visible when the occurrence already has an authored ID.
    let details = parse_details(&strip_trailing_id(&original_line), format);
    let rule_text = details.recurrence_source.clone().ok_or_else(|| {
        refusal(
            RecurRefusalKind::InvalidRule,
            "recurring task has no readable repeat rule",
        )
    })?;
    let rule = parse_rule(&rule_text).map_err(rule_refusal)?;
    let dates = TaskDates {
        start: details.start.as_ref().and_then(|date| date.valid_date()),
        scheduled: details
            .scheduled
            .as_ref()
            .and_then(|date| date.valid_date()),
        due: details.due.as_ref().and_then(|date| date.valid_date()),
    };
    let mut next = next_dates(&rule, &dates, input.clock.at.date())
        .map_err(rule_refusal)?;
    let mut still_due = false;
    if !rule.when_done
        && next
            .reference()
            .is_some_and(|date| date <= input.clock.at.date())
    {
        still_due = true;
        next = next_dates(&rule, &next, input.clock.at.date())
            .map_err(rule_refusal)?;
    }

    let lines = line_spans(input.contents);
    let block = TaskBlock::read_indexed(
        &lines,
        &scan.markdown,
        task,
        &input.settings.global_filter,
        &input.settings.gmail_folder,
    );
    let reqs = task_reqs::forest_for_note(&lines, &scan, input.settings);
    let anatomy =
        task_anatomy::anatomy_for_note(&lines, &scan, &reqs, input.settings);
    let req_by_line = reqs
        .iter()
        .map(|node| (node.line_index, node))
        .collect::<BTreeMap<_, _>>();

    let mut summary = RecurCloseSummary {
        next_dates: Some(next.into()),
        still_due,
        skipped: input.kind.skipped(),
        stopped: input.kind.stopped(),
        ..RecurCloseSummary::default()
    };
    let mut moved_children: BTreeMap<Zone, Vec<Vec<String>>> = BTreeMap::new();
    let mut remove_ranges = Vec::<(usize, usize)>::new();
    let raw_lines = raw_lines(input.contents, &lines);
    let id_lines: BTreeSet<usize> = live_block_id_rows(input.contents)
        .into_iter()
        .map(|(line, _)| line)
        .collect();

    for child in &block.children {
        if child.line >= lines.len() {
            continue;
        }
        let child_rows = anatomy
            .iter()
            .filter(|row| {
                row.owner_line == input.task_line
                    && row.line_index >= child.line
                    && row.line_index <= child.end
            })
            .collect::<Vec<_>>();
        let raw = raw_lines
            [child.line..=child.end.min(raw_lines.len().saturating_sub(1))]
            .to_vec();
        match &child.kind {
            crate::native::task_children::TaskChildKind::Requirement {
                ..
            } => {
                let root = req_by_line.get(&child.line).copied();
                if let Some(root) = root {
                    let branch = reqs
                        .iter()
                        .filter(|node| {
                            node.line_index >= root.line_index
                                && node.line_index <= root.subtree_end
                        })
                        .collect::<Vec<_>>();
                    let has_once = branch.iter().any(|node| {
                        has_tag(lines[node.line_index].text, "#once")
                    });
                    let all_open =
                        branch.iter().all(|node| node.mark == ReqMark::Open);
                    if has_tag(lines[child.line].text, "#once") {
                        summary.kept_once += branch
                            .iter()
                            .filter(|node| {
                                has_tag(lines[node.line_index].text, "#once")
                            })
                            .count();
                    } else if all_open && !has_once {
                        summary.moved_requirements += branch.len();
                        moved_children.entry(Zone::Reqs).or_default().push(raw);
                        remove_ranges.push((child.line, child.end));
                    } else {
                        let (copy, reset, once_count) = reset_req_branch(
                            &raw, child.line, &branch, &lines, &id_lines,
                        );
                        summary.reset_requirements += reset;
                        summary.kept_once += once_count;
                        if !copy.is_empty() {
                            summary.moved_requirements += reset;
                            moved_children
                                .entry(Zone::Reqs)
                                .or_default()
                                .push(copy);
                        }
                    }
                    summary.kept_stubs += branch
                        .iter()
                        .filter(|node| {
                            matches!(
                                node.mark,
                                ReqMark::Dropped | ReqMark::Carried
                            )
                        })
                        .count();
                }
            }
            crate::native::task_children::TaskChildKind::Drawer { title }
                if !child.is_notes_drawer() =>
            {
                summary.moved_drawers.push(title.clone());
                moved_children.entry(Zone::Drawers).or_default().push(raw);
                remove_ranges.push((child.line, child.end));
            }
            crate::native::task_children::TaskChildKind::NestedTask {
                ..
            } if scan
                .task_at(child.line)
                .is_some_and(|nested| nested.status_type.is_open()) =>
            {
                summary.moved_subtasks += 1;
                moved_children.entry(Zone::Authored).or_default().push(raw);
                remove_ranges.push((child.line, child.end));
            }
            _ => {
                summary.kept_notes += child_rows
                    .iter()
                    .filter(|row| matches!(row.role, AnatomyRole::Note))
                    .count();
                summary.kept_logs += child_rows
                    .iter()
                    .filter(|row| {
                        matches!(
                            row.role,
                            AnatomyRole::LogHeader | AnatomyRole::LogEntry
                        )
                    })
                    .count();
            }
        }
    }

    let current_reference = dates.reference().ok_or_else(|| refusal(RecurRefusalKind::Undated, format!("recurring task has no due, scheduled, or start date for rule '{rule_text}'")))?;
    let original_id = block_id(&original_line);
    let checklist = checklist_from_tags(&details.tags).is_some();
    let authored_id = original_id
        .as_deref()
        .is_some_and(|id| !is_minted_occurrence_id(id, current_reference));
    let left_record = block.children.iter().any(|child| {
        !remove_ranges
            .iter()
            .any(|(start, end)| child.line >= *start && child.line <= *end)
    });
    let make_chain = match input.auto_link {
        AutoLink::All => true,
        AutoLink::NonChecklist => !checklist,
        AutoLink::Off => false,
        AutoLink::Smart => !checklist || left_record || authored_id,
    };

    let mut used = input.used_ids.clone();
    if let Some(id) = original_id.as_deref()
        && scan.hits_for(id).len() > 1
    {
        return Err(refusal(
            RecurRefusalKind::DuplicateBlockId,
            format!("block ID ^{id} is duplicated in this note"),
        ));
    }
    let mut closed_line = set_checkbox(&original_line, input.kind.close_mark());
    let mut spawn_id = None;
    let mut mirror = None;
    if make_chain {
        let owner_id = match original_id.as_deref() {
            Some(id) if is_minted_occurrence_id(id, current_reference) => {
                id.to_string()
            }
            Some(id) => id.to_string(),
            None => mint_occurrence_block_id(
                &task.description,
                None,
                current_reference,
                &used.iter().map(String::as_str).collect(),
            ),
        };
        if original_id.is_none() {
            used.insert(owner_id.clone());
            closed_line = append_block_id(&closed_line, &owner_id);
            summary.minted_ids.push(owner_id.clone());
        }
        let next_reference = next.reference().expect("next dates are dated");
        let minted = mint_occurrence_block_id(
            &task.description,
            original_id.as_deref().or(Some(&owner_id)),
            next_reference,
            &used.iter().map(String::as_str).collect(),
        );
        used.insert(minted.clone());
        spawn_id = Some(minted.clone());
        summary.minted_ids.push(minted.clone());
        summary.chain_target = Some(owner_id.clone());
        mirror = Some(plan_linked_from_mirror(input.contents, task, &minted)?);
    }

    closed_line = task_close_fields::set_recurring_close(
        &closed_line,
        input.kind.close_status(),
        &format_calendar_date(input.clock.at.date()),
        Some(input.clock.at),
    );
    let spawn_status =
        if earliest(next).is_some_and(|date| date > input.clock.at.date()) {
            '?'
        } else {
            ' '
        };
    let spawn_line = make_spawn_line(
        &original_line,
        next,
        input.clock.at.date(),
        spawn_status,
        spawn_id.as_deref(),
    );
    summary.spawn_line = spawn_line.clone();

    let task_row = &raw_lines[input.task_line];
    let eol = if task_row.ends_with('\n') {
        eol_of(task_row)
    } else {
        predominant_eol(input.contents)
    };
    let mut spawn_rows = Vec::<String>::new();
    if spawn_id.is_some() {
        let indent = child_indent(&original_line, &block, &lines);
        let relation = format_links_line(
            &indent,
            &[(
                format_link(
                    "",
                    summary
                        .chain_target
                        .as_deref()
                        .expect("a spawned ID has a chain target"),
                ),
                Some(task_relations::CHAIN_LABEL.to_string()),
            )],
        );
        moved_children
            .entry(Zone::ManagedLinks)
            .or_default()
            .push(vec![with_eol(relation, eol)]);
    }
    // A row that was last in a note with no final newline is not last any more.
    for row in moved_children.into_values().flatten().flatten() {
        let is_open = !row.is_empty() && !row.ends_with('\n');
        spawn_rows.push(if is_open { with_eol(row, eol) } else { row });
    }
    let mut insertion = vec![with_eol(spawn_line, eol)];
    insertion.extend(spawn_rows);

    let mut output_lines = raw_lines;
    for (start, end) in remove_ranges {
        for line in start..=end.min(output_lines.len().saturating_sub(1)) {
            output_lines[line].clear();
        }
    }
    output_lines[input.task_line] = with_eol(closed_line, eol);
    if let Some(mirror) = mirror {
        for (line_index, replacement) in mirror.replacements {
            if let Some(raw) = output_lines.get_mut(line_index) {
                if replacement.is_empty() {
                    raw.clear();
                } else {
                    *raw = replace_logical(raw, &replacement);
                }
            }
        }
        if let Some((line_index, line)) = mirror.insertion {
            output_lines.insert(
                line_index.min(output_lines.len()),
                with_eol(line, eol),
            );
        }
    }
    let insertion_len = insertion.len();
    output_lines.splice(input.task_line..input.task_line, insertion);
    let mut postimage = output_lines.concat();
    if let Some(reason) = input.kind.cancel_log_reason() {
        let closed_line_index = input.task_line + insertion_len;
        postimage = insert_cancel_log(
            &postimage,
            closed_line_index,
            &task_log_stamp::task_log_stamp(input.clock.at),
            &reason,
        );
    }
    let _ = input.note_path;
    Ok(RecurClosePlan { postimage, summary })
}

fn plan_stop(
    input: &RecurCloseInput<'_>,
    original_line: &str,
) -> Result<RecurClosePlan, RecurRefusal> {
    let mut closed_line = set_checkbox(original_line, '-');
    closed_line = task_close_fields::set_recurring_close(
        &closed_line,
        CloseStatus::Cancelled,
        &format_calendar_date(input.clock.at.date()),
        Some(input.clock.at),
    );
    let spans = line_spans(input.contents);
    let mut raw = raw_lines(input.contents, &spans);
    if let Some(line) = raw.get_mut(input.task_line) {
        *line = replace_logical(line, &closed_line);
    }
    let mut postimage = raw.concat();
    let reason = input
        .kind
        .cancel_log_reason()
        .expect("Stop always writes a Cancel Log reason");
    postimage = insert_cancel_log(
        &postimage,
        input.task_line,
        &task_log_stamp::task_log_stamp(input.clock.at),
        &reason,
    );
    Ok(RecurClosePlan {
        postimage,
        summary: RecurCloseSummary {
            stopped: true,
            ..RecurCloseSummary::default()
        },
    })
}

fn insert_cancel_log(
    contents: &str,
    task_line: usize,
    stamp: &str,
    reason: &str,
) -> String {
    if reason.is_empty() {
        return contents.to_string();
    }
    let stamp = task_log_stamp::require_minute_stamp(stamp);
    let mut segments = contents
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    if segments.get(task_line).is_none() {
        return contents.to_string();
    }
    let lines = task_status_hooks::logical_lines(contents);
    let fenced = task_status_hooks::fenced_lines(&lines, 0..lines.len());
    if let Some(log_line_index) = direct_child_lines(&lines, &fenced, task_line)
        .into_iter()
        .find(|index| is_cancel_log(lines[*index]))
    {
        let header = lines[log_line_index];
        let indent = lines
            .get(log_line_index + 1)
            .filter(|line| {
                line.chars().take_while(|ch| ch.is_whitespace()).count()
                    > header.chars().take_while(|ch| ch.is_whitespace()).count()
            })
            .map(|line| {
                line.chars()
                    .take_while(|ch| ch.is_whitespace())
                    .collect::<String>()
            })
            .unwrap_or_else(|| {
                format!(
                    "{}  ",
                    header
                        .chars()
                        .take_while(|ch| ch.is_whitespace())
                        .collect::<String>()
                )
            });
        let entry = format!("{indent}- *{stamp}* — {reason}");
        insert_segment_after(
            &mut segments,
            log_line_index,
            &entry,
            predominant_eol(contents),
        );
        return segments.concat();
    }

    let spans = line_spans(contents);
    let Some(task_line_span) = spans.get(task_line) else {
        return contents.to_string();
    };
    let task_indent_len = leading_spaces_or_tabs_len(task_line_span.text);
    let task_indent = task_line_span.text[..task_indent_len].to_string();
    let task_end_offset = spans[child_block_end_line(&spans, task_line)].end;
    let header_indent = first_child_indentation(
        &spans,
        task_line,
        task_end_offset,
        &task_indent,
    )
    .unwrap_or_else(|| format!("{task_indent}\t"));
    let entry_indent = format!("{header_indent}\t");
    let header = format!("{header_indent}- ❌ **CANCEL LOG**");
    let entry = format!("{entry_indent}- *{stamp}* — {reason}");
    let newline = predominant_eol(contents);
    insert_segment_after(&mut segments, task_line, &entry, newline);
    insert_segment_after(&mut segments, task_line, &header, newline);
    segments.concat()
}

fn strip_close_cancel_log(
    contents: &str,
    task_line: usize,
    stamp: &str,
) -> String {
    let hook_lines = task_status_hooks::logical_lines(contents);
    let fenced =
        task_status_hooks::fenced_lines(&hook_lines, 0..hook_lines.len());
    let Some(header) = direct_child_lines(&hook_lines, &fenced, task_line)
        .into_iter()
        .find(|index| is_cancel_log(hook_lines[*index]))
    else {
        return contents.to_string();
    };
    let spans = line_spans(contents);
    let mut raw = raw_lines(contents, &spans);
    let lines = logical_lines(contents);
    let Some(header_line) = lines.get(header) else {
        return contents.to_string();
    };
    let header_indent = header_line
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .count();
    let needle = format!("*{stamp}*");
    let mut remaining = false;
    let mut index = header + 1;
    while index < lines.len() {
        let indent = lines[index]
            .chars()
            .take_while(|ch| ch.is_whitespace())
            .count();
        if indent <= header_indent {
            break;
        }
        if lines[index].contains(&needle) {
            if let Some(line) = raw.get_mut(index) {
                line.clear();
            }
        } else if !lines[index].trim().is_empty() {
            remaining = true;
        }
        index += 1;
    }
    if !remaining && let Some(line) = raw.get_mut(header) {
        line.clear();
    }
    raw.concat()
}

fn insert_segment_after(
    segments: &mut Vec<String>,
    index: usize,
    line: &str,
    newline: &str,
) {
    let Some(segment) = segments.get(index) else {
        return;
    };
    if segment.ends_with('\n') {
        segments.insert(index + 1, format!("{line}{newline}"));
    } else {
        let next = if index + 1 < segments.len() {
            format!("{newline}{line}{newline}")
        } else {
            format!("{newline}{line}")
        };
        segments[index].push_str(newline);
        segments
            .insert(index + 1, next.trim_start_matches(newline).to_string());
    }
}

fn predominant_eol(contents: &str) -> &'static str {
    if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Reverse a managed recurring close when the spawn is still pristine.
pub(crate) fn plan_reopen_reversal(
    input: RecurReopenInput<'_>,
) -> ReopenReversal {
    let scan = note_tasks::scan(input.contents, input.settings);
    let Some(closed) = scan.task_at(input.closed_line) else {
        return ReopenReversal::NoSpawnFound;
    };
    if !matches!(closed.status_symbol, 'x' | 'X' | '-') {
        return ReopenReversal::NoSpawnFound;
    }
    let Some(spawn) = find_spawn(&scan, input.contents, closed, input.settings)
    else {
        return ReopenReversal::NoSpawnFound;
    };
    let Some(reconstructed) =
        reconstruct_preclose(input.contents, closed, spawn, input.settings)
    else {
        return ReopenReversal::SpawnEdited;
    };
    let spawn_block = TaskBlock::read(
        input.contents,
        spawn,
        &input.settings.global_filter,
        &input.settings.gmail_folder,
    );
    let spawn_ids = used_ids_in_range(
        input.contents,
        spawn.line_index,
        spawn_block.last_line,
    );
    let reconstructed_line = spawn.line_index;
    let replan_clock = close_clock(input.contents, closed, input.clock);
    let replan_contents = strip_close_cancel_log(
        &reconstructed,
        reconstructed_line,
        &task_log_stamp::task_log_stamp(replan_clock.at),
    );
    let mut used = input.used_ids.clone();
    used.extend(used_ids_from(&replan_contents));
    for id in spawn_ids {
        used.remove(&id);
    }
    let Ok(plan) = plan_recurring_close(RecurCloseInput {
        contents: &replan_contents,
        note_path: Path::new("tasks.md"),
        task_line: reconstructed_line,
        kind: CloseKind::Done,
        clock: replan_clock,
        auto_link: input.auto_link,
        used_ids: &used,
        settings: input.settings,
    }) else {
        return ReopenReversal::SpawnEdited;
    };
    if !spawn_blocks_match(
        input.contents,
        spawn,
        input.settings,
        &plan.postimage,
    ) {
        return ReopenReversal::SpawnEdited;
    }
    let stamp = task_log_stamp::task_log_stamp(input.clock.at);
    let entry = format!("*{stamp}* — {REOPEN_LOG_BODY}");
    let postimage = capture_schedule_log::plan_named_log_entry_insertion(
        &reconstructed,
        reconstructed_line,
        &entry,
        REOPEN_LOG_MARKER,
        is_reopen_log_marker,
        true,
    )
    .0;
    ReopenReversal::Pristine { postimage }
}

fn is_reopen_log_marker(line: &str) -> bool {
    parse_managed_task_log_marker(line) == Some(ManagedTaskLogKind::Reopen)
}

fn find_spawn<'a>(
    scan: &'a note_tasks::NoteTaskScan,
    contents: &str,
    closed: &NoteTask,
    settings: &TasksSettings,
) -> Option<&'a NoteTask> {
    if let Some(id) = chain_spawn_id(contents, closed)
        && let note_tasks::BlockIdLookup::Found(task) = scan.by_block_id(&id)
        && task.line_index < closed.line_index
        && task.status_type.is_open()
        && logical_lines(contents)
            .get(task.line_index)
            .is_some_and(|line| {
                crate::native::task_complete::is_recurring_task_line(line)
            })
    {
        return Some(task);
    }
    find_unlinked_spawn(scan, contents, closed, settings)
}

fn chain_spawn_id(contents: &str, closed: &NoteTask) -> Option<String> {
    let lines = logical_lines(contents);
    let line_refs = lines.iter().map(String::as_str).collect::<Vec<_>>();
    let fenced = markdown::fenced_lines(&line_refs, 0..line_refs.len());
    for child in task_relations::parse::linked_from_children_of(
        &line_refs,
        &fenced,
        closed.line_index,
    ) {
        if let LinkedFromLine::Accepted { entries, .. } = child.parsed
            && let Some(entry) = entries.into_iter().find(|entry| {
                entry
                    .label
                    .as_deref()
                    .is_some_and(task_relations::is_chain_label)
            })
        {
            return Some(entry.block_id);
        }
    }
    None
}

fn find_unlinked_spawn<'a>(
    scan: &'a note_tasks::NoteTaskScan,
    contents: &str,
    closed: &NoteTask,
    settings: &TasksSettings,
) -> Option<&'a NoteTask> {
    let lines = logical_lines(contents);
    let closed_line = lines.get(closed.line_index)?;
    let closed_details =
        parse_details(&strip_trailing_id(closed_line), TaskFormat::Dataview);
    let closed_rule = closed_details.recurrence_source.as_deref()?;
    let closed_rule = normalize_rule_text(closed_rule)?;
    let close_date = closed_details
        .done
        .as_ref()
        .and_then(|date| date.valid_date())
        .or_else(|| {
            closed_details
                .cancelled
                .as_ref()
                .and_then(|date| date.valid_date())
        })?;
    scan.tasks()
        .iter()
        .filter(|task| {
            task.line_index < closed.line_index
                && task.indentation == closed.indentation
                && task.status_type.is_open()
                && task.description == closed.description
        })
        .rev()
        .find(|task| {
            let spawn_block = TaskBlock::read(
                contents,
                task,
                &settings.global_filter,
                &settings.gmail_folder,
            );
            if !adjacent_blocks(&spawn_block, closed.line_index, &lines) {
                return false;
            }
            let Some(spawn_line) = lines.get(task.line_index) else {
                return false;
            };
            if !crate::native::task_complete::is_recurring_task_line(spawn_line)
            {
                return false;
            }
            let spawn_details = parse_details(
                &strip_trailing_id(spawn_line),
                TaskFormat::Dataview,
            );
            let Some(spawn_rule) = spawn_details.recurrence_source.as_deref()
            else {
                return false;
            };
            let Some(spawn_rule) = normalize_rule_text(spawn_rule) else {
                return false;
            };
            if spawn_rule != closed_rule {
                return false;
            }
            spawn_details
                .created
                .as_ref()
                .and_then(|date| date.valid_date())
                == Some(close_date)
        })
}

fn adjacent_blocks(
    spawn: &TaskBlock,
    closed_line: usize,
    lines: &[String],
) -> bool {
    if spawn.last_line >= closed_line {
        return false;
    }
    (spawn.last_line + 1..closed_line).all(|index| {
        lines.get(index).is_some_and(|line| line.trim().is_empty())
    })
}

fn reconstruct_preclose(
    contents: &str,
    closed: &NoteTask,
    spawn: &NoteTask,
    settings: &TasksSettings,
) -> Option<String> {
    let spans = line_spans(contents);
    let raw = raw_lines(contents, &spans);
    let closed_block = TaskBlock::read(
        contents,
        closed,
        &settings.global_filter,
        &settings.gmail_folder,
    );
    let spawn_block = TaskBlock::read(
        contents,
        spawn,
        &settings.global_filter,
        &settings.gmail_folder,
    );
    let closed_line = reopen_line(spans.get(closed.line_index)?.text);
    let staying = staying_children(&raw, &closed_block);
    let moving = moving_children(&raw, &spawn_block, &staying);
    let mut assembled = Vec::new();
    assembled.push(replace_logical(raw.get(closed.line_index)?, &closed_line));
    let mut by_zone: BTreeMap<Zone, Vec<String>> = BTreeMap::new();
    for (zone, rows) in moving {
        by_zone.entry(zone).or_default().extend(rows);
    }
    for (zone, rows) in staying {
        by_zone.entry(zone).or_default().extend(rows);
    }
    for rows in by_zone.into_values() {
        assembled.extend(rows);
    }
    let mut output = raw[..spawn.line_index].to_vec();
    output.extend(assembled);
    if closed_block.last_line + 1 < raw.len() {
        output.extend(raw[closed_block.last_line + 1..].iter().cloned());
    }
    Some(output.concat())
}

fn staying_children(
    raw: &[String],
    closed: &TaskBlock,
) -> BTreeMap<Zone, Vec<String>> {
    let mut staying = BTreeMap::<Zone, Vec<String>>::new();
    for child in &closed.children {
        if is_chain_only_child(raw, child) {
            continue;
        }
        let rows = child_rows(raw, child);
        if rows.is_empty() {
            continue;
        }
        staying.entry(child.zone).or_default().extend(rows);
    }
    staying
}

fn moving_children(
    raw: &[String],
    spawn: &TaskBlock,
    staying: &BTreeMap<Zone, Vec<String>>,
) -> BTreeMap<Zone, Vec<String>> {
    let staying_req_keys = staying
        .get(&Zone::Reqs)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| req_match_key(row))
                .collect::<HashSet<_>>()
        })
        .unwrap_or_default();
    let mut moving = BTreeMap::<Zone, Vec<String>>::new();
    for child in &spawn.children {
        if is_chain_only_child(raw, child) {
            continue;
        }
        if child.zone == Zone::Reqs {
            let rows = child_rows(raw, child);
            if rows
                .first()
                .and_then(|row| req_match_key(row))
                .is_some_and(|key| staying_req_keys.contains(&key))
            {
                continue;
            }
            if !rows.is_empty() {
                moving.entry(Zone::Reqs).or_default().extend(rows);
            }
            continue;
        }
        let rows = child_rows(raw, child);
        if rows.is_empty() {
            continue;
        }
        moving.entry(child.zone).or_default().extend(rows);
    }
    moving
}

fn is_chain_only_child(
    raw: &[String],
    child: &crate::native::task_block_layout::BlockChild,
) -> bool {
    match &child.kind {
        TaskChildKind::ManagedLink(ManagedLinkKind::Links) => chain_only_links(
            raw.get(child.line).map(String::as_str).unwrap_or(""),
        ),
        TaskChildKind::ManagedLink(ManagedLinkKind::LinkedFrom) => {
            chain_only_linked_from(
                raw.get(child.line).map(String::as_str).unwrap_or(""),
            )
        }
        _ => false,
    }
}

fn chain_only_links(line: &str) -> bool {
    match task_relations::parse::parse_links_line(logical_of(line)) {
        LinksLine::Accepted { entries, .. } => {
            !entries.is_empty()
                && entries.iter().all(|entry| {
                    entry
                        .label
                        .as_deref()
                        .is_some_and(task_relations::is_chain_label)
                })
        }
        LinksLine::Empty => true,
        _ => false,
    }
}

fn chain_only_linked_from(line: &str) -> bool {
    match task_relations::parse::parse_linked_from_line(logical_of(line)) {
        LinkedFromLine::Accepted { entries, .. } => {
            !entries.is_empty()
                && entries.iter().all(|entry| {
                    entry
                        .label
                        .as_deref()
                        .is_some_and(task_relations::is_chain_label)
                })
        }
        LinkedFromLine::Empty => true,
        _ => false,
    }
}

fn child_rows(
    raw: &[String],
    child: &crate::native::task_block_layout::BlockChild,
) -> Vec<String> {
    if child.line >= raw.len() {
        return Vec::new();
    }
    raw[child.line..=child.end.min(raw.len().saturating_sub(1))]
        .iter()
        .filter(|line| !line.is_empty())
        .cloned()
        .collect()
}

fn req_match_key(line: &str) -> Option<String> {
    let logical = logical_of(line);
    let without_id = strip_trailing_id(logical);
    let without_created = remove_field(&without_id, "created_at");
    let normalized = set_checkbox(&without_created, ' ');
    let body = normalized
        .trim()
        .trim_start_matches('-')
        .trim_start()
        .trim_start_matches('*')
        .trim_start()
        .trim_start_matches('+')
        .trim_start();
    let body = body
        .strip_prefix("[ ]")
        .or_else(|| body.strip_prefix("[x]"))
        .or_else(|| body.strip_prefix("[X]"))
        .or_else(|| body.strip_prefix("[-]"))
        .or_else(|| body.strip_prefix("[>]"))
        .or_else(|| body.strip_prefix("[?]"))
        .unwrap_or(body)
        .trim();
    (!body.is_empty()).then(|| body.to_string())
}

fn reopen_line(line: &str) -> String {
    task_close_fields::clear_close(&set_checkbox(line, ' '))
}

fn logical_of(raw: &str) -> &str {
    let without_lf = raw.strip_suffix('\n').unwrap_or(raw);
    without_lf.strip_suffix('\r').unwrap_or(without_lf)
}

fn used_ids_from(contents: &str) -> HashSet<String> {
    logical_lines(contents)
        .iter()
        .filter_map(|line| block_id(line))
        .collect()
}

fn used_ids_in_range(
    contents: &str,
    start: usize,
    end: usize,
) -> HashSet<String> {
    logical_lines(contents)
        .iter()
        .take(end.saturating_add(1))
        .skip(start)
        .filter_map(|line| block_id(line))
        .collect()
}

fn close_clock(
    contents: &str,
    closed: &NoteTask,
    fallback: GestureClock,
) -> GestureClock {
    let Some(line) = logical_lines(contents).get(closed.line_index).cloned()
    else {
        return fallback;
    };
    if let Some(start) = line.find("[closed_at::")
        && let Some(end) = line[start..].find(']')
    {
        let value = line[start + "[closed_at::".len()..start + end].trim();
        if let Some(at) =
            crate::native::task_fields::parse_strict_local_minute(value)
        {
            return GestureClock { at };
        }
    }
    let details =
        parse_details(&strip_trailing_id(&line), TaskFormat::Dataview);
    let date = details
        .done
        .as_ref()
        .and_then(|date| date.valid_date())
        .or_else(|| {
            details
                .cancelled
                .as_ref()
                .and_then(|date| date.valid_date())
        })
        .unwrap_or(fallback.at.date());
    GestureClock {
        at: date
            .and_hms_opt(fallback.at.hour(), fallback.at.minute(), 0)
            .unwrap_or(fallback.at),
    }
}

fn spawn_blocks_match(
    contents: &str,
    spawn: &NoteTask,
    settings: &TasksSettings,
    planned: &str,
) -> bool {
    let original_block = TaskBlock::read(
        contents,
        spawn,
        &settings.global_filter,
        &settings.gmail_folder,
    );
    let original =
        block_text(contents, spawn.line_index, original_block.last_line);
    let planned_scan = note_tasks::scan(planned, settings);
    let Some(planned_spawn) = planned_scan.task_at(spawn.line_index) else {
        return false;
    };
    let planned_block = TaskBlock::read(
        planned,
        planned_spawn,
        &settings.global_filter,
        &settings.gmail_folder,
    );
    let planned_text =
        block_text(planned, planned_spawn.line_index, planned_block.last_line);
    original == planned_text
}

fn block_text(contents: &str, start: usize, end: usize) -> String {
    let spans = line_spans(contents);
    let raw = raw_lines(contents, &spans);
    if start >= raw.len() {
        return String::new();
    }
    raw[start..=end.min(raw.len().saturating_sub(1))].concat()
}

struct MirrorPlan {
    replacements: Vec<(usize, String)>,
    insertion: Option<(usize, String)>,
}

fn plan_linked_from_mirror(
    contents: &str,
    task: &NoteTask,
    spawn_id: &str,
) -> Result<MirrorPlan, RecurRefusal> {
    let lines = logical_lines(contents);
    let line_refs = lines.iter().map(String::as_str).collect::<Vec<_>>();
    let fenced = markdown::fenced_lines(&line_refs, 0..line_refs.len());
    let children = task_relations::parse::linked_from_children_of(
        &line_refs,
        &fenced,
        task.line_index,
    );
    if children
        .iter()
        .any(|child| matches!(child.parsed, LinkedFromLine::Malformed))
    {
        return Err(refusal(
            RecurRefusalKind::MalformedRelation,
            "malformed LINKED FROM relation on recurring task",
        ));
    }
    let mut entries = BTreeSet::new();
    for child in &children {
        if let LinkedFromLine::Accepted {
            entries: parsed, ..
        } = &child.parsed
        {
            entries.extend(
                parsed.iter().map(|entry| {
                    (entry.canonical_text(), entry.storage_label())
                }),
            );
        }
    }
    let source = format!("[[#^{spawn_id}]]");
    entries.insert((
        source.clone(),
        Some(task_relations::CHAIN_LABEL.to_string()),
    ));
    let entries = entries.into_iter().collect::<Vec<_>>();
    if let Some(first) = children.first() {
        let indent = line_refs[first.line_index]
            .chars()
            .take_while(|ch| ch.is_whitespace())
            .collect::<String>();
        let formatted = format_linked_from_line(&indent, &entries);
        let mut replacements = vec![(first.line_index, formatted)];
        replacements.extend(
            children
                .iter()
                .skip(1)
                .map(|child| (child.line_index, String::new())),
        );
        Ok(MirrorPlan {
            replacements,
            insertion: None,
        })
    } else {
        let slot = relation_insert_slot(
            &line_refs,
            &fenced,
            task.line_index,
            RelationSlotKind::LinkedFrom,
        );
        let formatted = format_linked_from_line(
            &slot.indent,
            &[(source, Some(task_relations::CHAIN_LABEL.to_string()))],
        );
        Ok(MirrorPlan {
            replacements: Vec::new(),
            insertion: Some((slot.line_index, formatted)),
        })
    }
}

/// Copy a branch that stays behind as the record, with its requirements
/// open again. The closed occurrence keeps every row's ID, so the copy drops
/// them all: `id_lines` are the note's live lines that end in one.
fn reset_req_branch(
    raw: &[String],
    base_line: usize,
    branch: &[&ReqNode],
    lines: &[crate::native::capture::LineSpan<'_>],
    id_lines: &BTreeSet<usize>,
) -> (Vec<String>, usize, usize) {
    let mut output = raw.to_vec();
    for absolute in id_lines.range(base_line..base_line + raw.len()) {
        let line = &mut output[absolute - base_line];
        let kept = strip_trailing_id(line);
        // A row that held only the ID goes with it.
        *line = if kept.trim().is_empty() {
            String::new()
        } else {
            kept
        };
    }
    let excluded = branch
        .iter()
        .filter(|node| has_tag(lines[node.line_index].text, "#once"))
        .map(|node| (node.line_index, node.subtree_end))
        .collect::<Vec<_>>();
    let mut reset = 0;
    let once = excluded.len();
    for node in branch {
        if excluded.iter().any(|(start, end)| {
            node.line_index >= *start && node.line_index <= *end
        }) {
            continue;
        }
        reset += 1;
        let relative = node.line_index.saturating_sub(base_line);
        if let Some(line) = output.get_mut(relative) {
            let replacement = set_checkbox(line, ' ');
            *line = replacement;
            *line = remove_field(line, "created_at");
            // An ID that stood before the field is at the end now.
            *line = strip_trailing_id(line);
        }
    }
    for (start, end) in excluded {
        for absolute in start..=end {
            if let Some(line) =
                output.get_mut(absolute.saturating_sub(base_line))
            {
                line.clear();
            }
        }
    }
    (output, reset, once)
}

fn make_spawn_line(
    original: &str,
    dates: TaskDates,
    today: NaiveDate,
    status: char,
    id: Option<&str>,
) -> String {
    let mut line = strip_trailing_id(original);
    for key in [
        "fresh",
        "keeps",
        "unblocked",
        "created_at",
        "closed_at",
        "completion",
        "cancelled",
        "id",
        "dependsOn",
        "snooze",
        "snoozed",
        "snoozed_until",
        "created",
        "start",
        "scheduled",
        "due",
    ] {
        line = remove_field(&line, key);
    }
    line = remove_tag(&line, "#prj_is_blocked");
    line = remove_tag(&line, "#awaiting_reply");
    line = set_checkbox(&line, status);
    let mut fields = Vec::new();
    if let Some(date) = dates.start {
        fields.push(format!("[start:: {}]", format_calendar_date(date)));
    }
    if let Some(date) = dates.scheduled {
        fields.push(format!("[scheduled:: {}]", format_calendar_date(date)));
    }
    if let Some(date) = dates.due {
        fields.push(format!("[due:: {}]", format_calendar_date(date)));
    }
    fields.push(format!("[created:: {}]", format_calendar_date(today)));
    if let Some(id) = id {
        fields.push(format!("^{id}"));
    }
    let trimmed = line.trim_end();
    if trimmed.is_empty() {
        return fields.join(" ");
    }
    format!("{} {}", trimmed, fields.join(" "))
}

fn remove_field(line: &str, key: &str) -> String {
    crate::native::projects::edits::remove_all_inline_fields(line, key)
}

/// `line` without its trailing block ID. A raw line keeps its line ending.
fn strip_trailing_id(line: &str) -> String {
    let (content, ending) = split_line_ending(line);
    let occurrences = block_id_occurrences_in_text(content);
    let Some(id) = occurrences.first() else {
        return line.to_string();
    };
    let kept = content[..id.start.saturating_sub(1)].trim_end();
    format!("{kept}{ending}")
}

fn block_id(line: &str) -> Option<String> {
    block_id_occurrences_in_text(line)
        .first()
        .map(|id| id.id.clone())
}

fn append_block_id(line: &str, id: &str) -> String {
    format!("{} ^{id}", strip_trailing_id(line).trim_end())
}

fn set_checkbox(line: &str, status: char) -> String {
    let Some(open) = line.find('[') else {
        return line.to_string();
    };
    let index = open + 1;
    if line.as_bytes().get(index + 1) != Some(&b']') {
        return line.to_string();
    }
    let mut output = line.to_string();
    output.replace_range(index..index + 1, &status.to_string());
    output
}

fn remove_tag(line: &str, tag: &str) -> String {
    let mut output = line.to_string();
    let mut from = 0;
    while let Some(relative) = output[from..].find(tag) {
        let start = from + relative;
        let end = start + tag.len();
        let boundary_before = start == 0
            || output[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let boundary_after = end == output.len()
            || output[end..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace);
        if boundary_before && boundary_after {
            let remove_start = if start > 0
                && output.as_bytes()[start - 1].is_ascii_whitespace()
            {
                start - 1
            } else {
                start
            };
            output.replace_range(remove_start..end, "");
            from = remove_start;
        } else {
            from = end;
        }
        if from >= output.len() {
            break;
        }
    }
    output
}

fn has_tag(line: &str, tag: &str) -> bool {
    line.split_whitespace().any(|part| part == tag)
}

fn format_link(note: &str, id: &str) -> String {
    if note.is_empty() {
        format!("[[#^{id}]]")
    } else {
        format!("[[{note}#^{id}]]")
    }
}

fn logical_lines(contents: &str) -> Vec<String> {
    line_spans(contents)
        .into_iter()
        .map(|line| line.text.to_string())
        .collect()
}

fn raw_lines<'a>(
    contents: &'a str,
    spans: &[crate::native::capture::LineSpan<'_>],
) -> Vec<String> {
    let mut start = 0;
    spans
        .iter()
        .map(|span| {
            let raw = contents[start..span.end].to_string();
            start = span.end;
            raw
        })
        .collect()
}

fn replace_logical(raw: &str, logical: &str) -> String {
    let ending = if raw.ends_with("\r\n") {
        "\r\n"
    } else if raw.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    format!("{logical}{ending}")
}

fn eol_of(raw: &str) -> &'static str {
    if raw.ends_with("\r\n") {
        "\r\n"
    } else if raw.ends_with('\n') {
        "\n"
    } else {
        "\n"
    }
}

fn with_eol(mut line: String, eol: &str) -> String {
    line.push_str(eol);
    line
}

fn child_indent(
    original: &str,
    block: &TaskBlock,
    lines: &[crate::native::capture::LineSpan<'_>],
) -> String {
    block
        .children
        .first()
        .and_then(|child| lines.get(child.line))
        .map(|line| {
            line.text
                .chars()
                .take_while(|ch| ch.is_whitespace())
                .collect()
        })
        .unwrap_or_else(|| {
            format!(
                "{}\t",
                original
                    .chars()
                    .take_while(|ch| ch.is_whitespace())
                    .collect::<String>()
            )
        })
}

fn earliest(dates: TaskDates) -> Option<NaiveDate> {
    [dates.start, dates.scheduled, dates.due]
        .into_iter()
        .flatten()
        .min()
}

fn rule_refusal(error: RuleError) -> RecurRefusal {
    let (kind, message) = match error {
        RuleError::Unsupported { text } => (RecurRefusalKind::InvalidRule, format!("unsupported recurrence rule: '{text}'")),
        RuleError::Undated { rule } => (RecurRefusalKind::Undated, format!("recurring task has no due, scheduled, or start date for rule '{rule}'")),
    };
    refusal(kind, message)
}

fn refusal(kind: RecurRefusalKind, message: impl Into<String>) -> RecurRefusal {
    RecurRefusal {
        kind,
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{block_ids_in_use::BlockIdsInUse, task_status_hooks};
    use chrono::{NaiveDate, NaiveDateTime};

    fn settings() -> TasksSettings {
        task_status_hooks::parse_tasks_settings(Path::new("tasks.json"), None)
    }

    fn clock() -> GestureClock {
        GestureClock {
            at: NaiveDate::from_ymd_opt(2026, 12, 16)
                .unwrap()
                .and_hms_opt(10, 35, 0)
                .unwrap(),
        }
    }

    fn plan(
        contents: &str,
        auto_link: AutoLink,
        used_ids: &HashSet<String>,
    ) -> Result<RecurClosePlan, RecurRefusal> {
        let settings = settings();
        plan_recurring_close(RecurCloseInput {
            contents,
            note_path: Path::new("tasks.md"),
            task_line: 0,
            kind: CloseKind::Done,
            clock: clock(),
            auto_link,
            used_ids,
            settings: &settings,
        })
    }

    #[test]
    fn checklist_without_a_record_does_not_mint_a_chain() {
        let contents = "- [ ] #task Brush teeth #gtd #pre [repeat:: every day] [due:: 2026-12-16]\n";
        let result = plan(contents, AutoLink::Smart, &HashSet::new()).unwrap();
        assert!(result.postimage.starts_with(
            "- [?] #task Brush teeth #gtd #pre [repeat:: every day] [due:: 2026-12-17] [created:: 2026-12-16]\n"
        ));
        assert!(result.postimage.contains("- [x] #task Brush teeth"));
        assert!(result.postimage.contains("[due:: 2026-12-16]"));
        assert!(result.postimage.contains("[completion:: 2026-12-16]"));
        assert!(result.postimage.contains("[closed_at:: 2026-12-16T10:35]"));
        assert!(!result.postimage.contains("LINKS"));
        assert!(!result.postimage.contains("LINKED FROM"));
        assert!(result.summary.minted_ids.is_empty());
    }

    #[test]
    fn record_checklist_mints_both_ids_and_writes_the_relation_pair() {
        let contents = concat!(
            "- [ ] #task Review morning #gtd #pre [repeat:: every week] [due:: 2026-12-16] ^morning\n",
            "\t- note from this occurrence\n",
        );
        let result = plan(
            contents,
            AutoLink::Smart,
            &HashSet::from(["morning".to_string()]),
        )
        .unwrap();
        assert!(result.postimage.starts_with(
            "- [?] #task Review morning #gtd #pre [repeat:: every week] [due:: 2026-12-23] [created:: 2026-12-16] ^morning-20261223\n\t- 🪢 **LINKS:** recurred from [[#^morning]]\n"
        ), "{}", result.postimage);
        assert!(
            result.postimage.contains("- [x] #task Review morning"),
            "{}",
            result.postimage
        );
        assert!(
            result
                .postimage
                .contains("[completion:: 2026-12-16] ^morning"),
            "{}",
            result.postimage
        );
        assert!(
            result.postimage.contains("\t- note from this occurrence"),
            "{}",
            result.postimage
        );
        assert!(result.postimage.contains("\t- 🪢 **LINKED FROM:** [[#^morning-20261223]] (recurred from)"), "{}", result.postimage);
        assert_eq!(result.summary.chain_target.as_deref(), Some("morning"));
        assert_eq!(result.summary.minted_ids, ["morning-20261223"]);
    }

    #[test]
    fn recipe_drawer_and_open_subtask_move_but_notes_stay() {
        let contents = concat!(
            "- [ ] #task Daily [repeat:: every day] [due:: 2026-12-16] ^daily\n",
            "\t- [ ] Prepare\n",
            "\t- **Template**\n",
            "\t\t- standing text\n",
            "\t- [ ] #task Child task\n",
            "\t- **Notes**\n",
            "\t\t- last time\n",
        );
        let result = plan(
            contents,
            AutoLink::All,
            &HashSet::from(["daily".to_string()]),
        )
        .unwrap();
        let spawn = result.postimage.split("- [x] #task Daily").next().unwrap();
        assert!(spawn.contains("\t- [ ] Prepare"), "{spawn}");
        assert!(spawn.contains("\t- **Template**"), "{spawn}");
        assert!(spawn.contains("\t- [ ] #task Child task"), "{spawn}");
        assert!(!spawn.contains("last time"), "{spawn}");
        let closed =
            result.postimage.split("- [x] #task Daily").nth(1).unwrap();
        assert!(closed.contains("last time"), "{closed}");
        assert_eq!(result.summary.moved_requirements, 1);
        assert_eq!(result.summary.moved_drawers, ["Template"]);
        assert_eq!(result.summary.moved_subtasks, 1);
    }

    #[test]
    fn reset_copy_reopens_mixed_requirements_and_omits_once_branch() {
        let contents = concat!(
            "- [ ] #task Daily [repeat:: every day] [due:: 2026-12-16] ^daily\n",
            "\t- [ ] Keep\n",
            "\t\t- [ ] One-time #once\n",
            "\t\t\t- nested once\n",
            "\t- [-] Dropped\n",
            "\t\t- note under dropped\n",
        );
        let result = plan(contents, AutoLink::Off, &HashSet::new()).unwrap();
        let spawn = result.postimage.split("- [x] #task Daily").next().unwrap();
        let closed =
            result.postimage.split("- [x] #task Daily").nth(1).unwrap();
        assert!(spawn.contains("\t- [ ] Keep"), "{spawn}");
        assert!(spawn.contains("\t- [ ] Dropped"), "{spawn}");
        assert!(!spawn.contains("One-time"), "{spawn}");
        assert!(closed.contains("One-time #once"), "{closed}");
        assert!(closed.contains("[-] Dropped"), "{closed}");
        assert_eq!(result.summary.reset_requirements, 2);
        assert_eq!(result.summary.kept_once, 1);
    }

    /// The dropped step makes the first branch a reset copy, and the second
    /// branch moves as it is.
    #[test]
    fn a_reset_copy_drops_every_row_id_and_keeps_its_line_breaks() {
        let contents = concat!(
            "- [ ] #task Review [repeat:: every week] [due:: 2026-12-16] ^review\n",
            "\t- [ ] Clear the inbox [created_at:: 2026-12-10T09:00] ^inbox\n",
            "\t\t- Start with receipts ^receipts\n",
            "\t\t\t```text\n",
            "\t\t\t- an example ^example\n",
            "\t\t\t```\n",
            "\t\t- [-] Skim newsletters ^skim\n",
            "\t\t- [ ] File the rest ^rest [created_at:: 2026-12-10T09:00]\n",
            "\t\t^inbox-block\n",
            "\t- [ ] Plan the week ^plan\n",
            "\t\t- Use the board ^board\n",
        );
        let spawned = concat!(
            "\t- [ ] Clear the inbox\n",
            "\t\t- Start with receipts\n",
            "\t\t\t```text\n",
            "\t\t\t- an example ^example\n",
            "\t\t\t```\n",
            "\t\t- [ ] Skim newsletters\n",
            "\t\t- [ ] File the rest\n",
            "\t- [ ] Plan the week ^plan\n",
            "\t\t- Use the board ^board\n",
        );
        let kept = contents
            .split_once('\n')
            .and_then(|(_, rows)| rows.split_once("\t- [ ] Plan"))
            .expect("the first branch")
            .0;
        for eol in ["\n", "\r\n"] {
            let note = contents.replace('\n', eol);
            let result = plan(&note, AutoLink::Off, &HashSet::new()).unwrap();
            let rows = result
                .postimage
                .split_inclusive('\n')
                .filter(|line| !line.contains("#task"))
                .collect::<String>();
            let expected = format!("{spawned}{kept}").replace('\n', eol);
            assert_eq!(rows, expected, "{eol:?}");
            let in_use = BlockIdsInUse::in_note(&result.postimage);
            let lines = 0..=result.postimage.lines().count();
            assert_eq!(in_use.duplicate_in(&lines), None, "{eol:?}");
        }
    }

    #[test]
    fn all_auto_link_scopes_have_their_declared_checklist_behavior() {
        let contents = "- [ ] #task Routine #gtd #pre [repeat:: every day] [due:: 2026-12-16]\n";
        for (scope, linked) in [
            (AutoLink::Smart, false),
            (AutoLink::All, true),
            (AutoLink::NonChecklist, false),
            (AutoLink::Off, false),
        ] {
            let result = plan(contents, scope, &HashSet::new()).unwrap();
            assert_eq!(result.postimage.contains("LINKS"), linked, "{scope:?}");
        }
    }

    #[test]
    fn rejects_unsupported_and_undated_rules_by_name() {
        for (contents, expected) in [
            ("- [ ] #task T [repeat:: every 3 weekdays] [due:: 2026-12-16]\n", RecurRefusalKind::InvalidRule),
            ("- [ ] #task T [repeat:: every day]\n", RecurRefusalKind::Undated),
        ] {
            let error = plan(contents, AutoLink::Off, &HashSet::new()).unwrap_err();
            assert_eq!(error.kind, expected);
            assert!(error.message.contains("every"), "{}", error.message);
        }
    }

    #[test]
    fn shared_spawn_vectors_cover_planner_contract() {
        let vector_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/task_recur/spawn_vectors.json");
        let vector_text = std::fs::read_to_string(vector_path).unwrap();
        let vectors: serde_json::Value =
            serde_json::from_str(&vector_text).unwrap();
        assert_eq!(vectors["schema_version"], 1);
        let clock = NaiveDateTime::parse_from_str(
            vectors["clock"].as_str().unwrap(),
            "%Y-%m-%dT%H:%M:%S",
        )
        .unwrap();
        let settings = settings();

        let mut failed_vectors = Vec::new();
        for case in vectors["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let contents = case["contents"].as_str().unwrap();
                    let auto_link = match case["auto_link"].as_str().unwrap() {
                        "smart" => AutoLink::Smart,
                        "all" => AutoLink::All,
                        "non_checklist" => AutoLink::NonChecklist,
                        "off" => AutoLink::Off,
                        other => {
                            panic!("{name}: unknown auto_link scope {other}")
                        }
                    };
                    let reason = case
                        .get("reason")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string);
                    let kind = match case
                        .get("kind")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("done")
                    {
                        "done" => CloseKind::Done,
                        "skip" => CloseKind::Skip { reason },
                        "stop" => CloseKind::Stop { reason },
                        other => panic!("{name}: unknown close kind {other}"),
                    };
                    let used_ids = case["used_ids"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|id| id.as_str().unwrap().to_string())
                        .collect::<HashSet<_>>();
                    let result = plan_recurring_close(RecurCloseInput {
                        contents,
                        note_path: Path::new("tasks.md"),
                        task_line: case
                            .get("task_line")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0)
                            as usize,
                        kind,
                        clock: GestureClock { at: clock },
                        auto_link,
                        used_ids: &used_ids,
                        settings: &settings,
                    });
                    let expected = &case["expect"];
                    if let Some(refusal) = expected.get("refusal") {
                        let error = result.unwrap_err();
                        assert_eq!(
                            serde_json::to_value(error.kind).unwrap(),
                            *refusal,
                            "{name}: {}",
                            error.message
                        );
                        return;
                    }

                    let result = result.unwrap_or_else(|error| {
                        panic!("{name}: unexpected refusal: {}", error.message)
                    });
                    let summary =
                        serde_json::to_value(&result.summary).unwrap();
                    for field in [
                        "spawn_line",
                        "chain_target",
                        "minted_ids",
                        "still_due",
                        "skipped",
                        "stopped",
                        "moved_requirements",
                        "moved_drawers",
                        "moved_subtasks",
                        "reset_requirements",
                        "kept_notes",
                        "kept_logs",
                        "kept_stubs",
                        "kept_once",
                    ] {
                        if let Some(value) = expected.get(field) {
                            assert_eq!(
                                summary[field], *value,
                                "{name}: summary.{field}"
                            );
                        }
                    }

                    let check_fragments =
                        |key: &str, text: &str, should_exist: bool| {
                            if let Some(fragments) =
                                expected.get(key).and_then(|v| v.as_array())
                            {
                                for fragment in fragments {
                                    let fragment = fragment.as_str().unwrap();
                                    assert_eq!(
                            text.contains(fragment),
                            should_exist,
                            "{name}: {key} fragment {fragment:?} in {text:?}"
                        );
                                }
                            }
                        };
                    check_fragments("contains", &result.postimage, true);
                    check_fragments("omits", &result.postimage, false);
                    check_fragments(
                        "spawn_contains",
                        &result.summary.spawn_line,
                        true,
                    );
                    check_fragments(
                        "spawn_omits",
                        &result.summary.spawn_line,
                        false,
                    );
                    let closed_text = result
                        .postimage
                        .split_once("- [x] #task")
                        .or_else(|| result.postimage.split_once("- [-] #task"))
                        .map(|(_, closed)| closed)
                        .unwrap_or("");
                    if expected.get("closed_contains").is_some() {
                        check_fragments("closed_contains", closed_text, true);
                    }
                }));
            if result.is_err() {
                failed_vectors.push(name.to_string());
            }
        }
        assert!(
            failed_vectors.is_empty(),
            "spawn vector failures: {}",
            failed_vectors.join(", ")
        );
    }

    fn check_fragments(
        name: &str,
        key: &str,
        expected: &serde_json::Value,
        text: &str,
        should_exist: bool,
    ) {
        let Some(fragments) = expected.get(key).and_then(|v| v.as_array())
        else {
            return;
        };
        for fragment in fragments {
            let fragment = fragment.as_str().unwrap();
            assert_eq!(
                text.contains(fragment),
                should_exist,
                "{name}: {key} fragment {fragment:?} in {text:?}"
            );
        }
    }

    fn summary_fields<'a>(
        expected: &'a serde_json::Value,
        summary: &serde_json::Value,
        name: &str,
    ) {
        for field in [
            "spawn_line",
            "chain_target",
            "minted_ids",
            "still_due",
            "skipped",
            "stopped",
            "moved_requirements",
            "moved_drawers",
            "moved_subtasks",
            "reset_requirements",
            "kept_notes",
            "kept_logs",
            "kept_stubs",
            "kept_once",
        ] {
            if let Some(value) = expected.get(field) {
                assert_eq!(summary[field], *value, "{name}: summary.{field}");
            }
        }
    }

    fn closed_task_line(postimage: &str) -> usize {
        logical_lines(postimage)
            .iter()
            .position(|line| {
                let trimmed = line.trim_start();
                trimmed.starts_with("- [x] #task")
                    || trimmed.starts_with("- [-] #task")
            })
            .expect("closed recurring task")
    }

    fn auto_link_of(name: &str, value: &str) -> AutoLink {
        match value {
            "smart" => AutoLink::Smart,
            "all" => AutoLink::All,
            "non_checklist" => AutoLink::NonChecklist,
            "off" => AutoLink::Off,
            other => panic!("{name}: unknown auto_link scope {other}"),
        }
    }

    fn close_kind_of(name: &str, case: &serde_json::Value) -> CloseKind {
        let reason = case
            .get("reason")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        match case
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("done")
        {
            "done" => CloseKind::Done,
            "skip" => CloseKind::Skip { reason },
            "stop" => CloseKind::Stop { reason },
            other => panic!("{name}: unknown close kind {other}"),
        }
    }

    fn used_ids_of(case: &serde_json::Value) -> HashSet<String> {
        case["used_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn shared_lifecycle_vectors_cover_skip_stop_and_reversal() {
        let vector_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/task_recur/lifecycle_vectors.json");
        let vector_text = std::fs::read_to_string(vector_path).unwrap();
        let vectors: serde_json::Value =
            serde_json::from_str(&vector_text).unwrap();
        assert_eq!(vectors["schema_version"], 1);
        let clock = NaiveDateTime::parse_from_str(
            vectors["clock"].as_str().unwrap(),
            "%Y-%m-%dT%H:%M:%S",
        )
        .unwrap();
        let reopen_clock = NaiveDateTime::parse_from_str(
            vectors["reopen_clock"].as_str().unwrap(),
            "%Y-%m-%dT%H:%M:%S",
        )
        .unwrap();
        let settings = settings();

        let mut failed_vectors = Vec::new();
        for case in vectors["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let result = std::panic::catch_unwind(
                std::panic::AssertUnwindSafe(|| {
                    let contents = case["contents"].as_str().unwrap();
                    let auto_link =
                        auto_link_of(name, case["auto_link"].as_str().unwrap());
                    let used_ids = used_ids_of(case);
                    let plan = plan_recurring_close(RecurCloseInput {
                        contents,
                        note_path: Path::new("tasks.md"),
                        task_line: case
                            .get("task_line")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0)
                            as usize,
                        kind: close_kind_of(name, case),
                        clock: GestureClock { at: clock },
                        auto_link,
                        used_ids: &used_ids,
                        settings: &settings,
                    })
                    .unwrap_or_else(|error| {
                        panic!("{name}: unexpected refusal: {}", error.message)
                    });
                    let expected = &case["expect"];
                    let summary = serde_json::to_value(&plan.summary).unwrap();
                    summary_fields(expected, &summary, name);
                    check_fragments(
                        name,
                        "contains",
                        expected,
                        &plan.postimage,
                        true,
                    );
                    check_fragments(
                        name,
                        "omits",
                        expected,
                        &plan.postimage,
                        false,
                    );

                    let Some(reversal) = case.get("reversal") else {
                        return;
                    };
                    let mut closed_contents = plan.postimage.clone();
                    if let Some(replace) = reversal.get("replace_once") {
                        let from = replace["from"].as_str().unwrap();
                        let to = replace["to"].as_str().unwrap();
                        closed_contents = closed_contents.replacen(from, to, 1);
                    }
                    let closed_line = closed_task_line(&closed_contents);
                    let outcome = plan_reopen_reversal(RecurReopenInput {
                        contents: &closed_contents,
                        closed_line,
                        clock: GestureClock { at: reopen_clock },
                        auto_link,
                        used_ids: &used_ids,
                        settings: &settings,
                    });
                    match reversal["expect"].as_str().unwrap() {
                        "pristine" => {
                            let ReopenReversal::Pristine { postimage } =
                                outcome
                            else {
                                panic!(
                                    "{name}: expected pristine reversal, got {outcome:?}"
                                );
                            };
                            check_fragments(
                                name, "contains", reversal, &postimage, true,
                            );
                            check_fragments(
                                name, "omits", reversal, &postimage, false,
                            );
                        }
                        "spawn_edited" => {
                            assert!(
                                matches!(
                                    outcome,
                                    ReopenReversal::SpawnEdited
                                ),
                                "{name}: expected spawn_edited, got {outcome:?}"
                            );
                        }
                        "no_spawn" => {
                            assert!(
                                matches!(outcome, ReopenReversal::NoSpawnFound),
                                "{name}: expected no_spawn, got {outcome:?}"
                            );
                        }
                        other => {
                            panic!("{name}: unknown reversal expect {other}")
                        }
                    }
                }),
            );
            if result.is_err() {
                failed_vectors.push(name.to_string());
            }
        }
        assert!(
            failed_vectors.is_empty(),
            "lifecycle vector failures: {}",
            failed_vectors.join(", ")
        );
    }
}
