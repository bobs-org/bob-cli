//! Pure cancellation edits for task lines and an existing Cancel Log.

use chrono::{NaiveDate, NaiveDateTime};

use crate::native::{
    capture::{
        first_child_indentation, leading_spaces_or_tabs_len, line_spans,
    },
    capture_task_toggle::{child_block_end_line, set_task_line_status},
    task_close_fields::{set_close, CloseStatus},
    task_dependencies::blocks::{
        direct_child_lines, is_cancel_log, leading_whitespace,
    },
    task_log_stamp::require_minute_stamp,
    task_status_hooks::{fenced_lines, logical_lines},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CancelLogOutcome {
    None,
    NotPresent,
    Prepended,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceEdit {
    pub(crate) content: String,
    pub(crate) log: CancelLogOutcome,
}

/// Cancel the task at `task_line_index`: `[-]`, `[cancelled:: date]`
/// with the witnessed `close_minute` companion when it falls on `date`
/// (`None` writes the date alone), and a `stamp`ed entry in the task's
/// existing Cancel Log when `reasons` is non-empty.
pub(crate) fn edit_source(
    content: &str,
    task_line_index: usize,
    date: NaiveDate,
    stamp: &str,
    close_minute: Option<NaiveDateTime>,
    reasons: &[String],
) -> SourceEdit {
    let stamp = require_minute_stamp(stamp);
    let mut segments = content
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    let Some(segment) = segments.get_mut(task_line_index) else {
        return SourceEdit {
            content: content.to_string(),
            log: CancelLogOutcome::None,
        };
    };
    let ending = line_ending(segment);
    let raw_line = logical_line(segment).to_string();
    let Some(mut updated) = set_task_line_status(&raw_line, '-') else {
        return SourceEdit {
            content: content.to_string(),
            log: CancelLogOutcome::None,
        };
    };
    updated = set_close(
        &updated,
        CloseStatus::Cancelled,
        &date.format("%Y-%m-%d").to_string(),
        close_minute,
    );
    *segment = format!("{updated}{ending}");

    let reason = reasons.join(" · ");
    if reason.is_empty() {
        return SourceEdit {
            content: segments.concat(),
            log: CancelLogOutcome::None,
        };
    }
    let lines = logical_lines(content);
    let fenced = fenced_lines(&lines, 0..lines.len());
    let log_line_index = direct_child_lines(&lines, &fenced, task_line_index)
        .into_iter()
        .find(|index| is_cancel_log(lines[*index]));
    let Some(log_line_index) = log_line_index else {
        return SourceEdit {
            content: segments.concat(),
            log: CancelLogOutcome::NotPresent,
        };
    };

    let Some(header_segment) = segments.get(log_line_index) else {
        return SourceEdit {
            content: segments.concat(),
            log: CancelLogOutcome::NotPresent,
        };
    };
    let header = logical_line(header_segment);
    let indent = lines
        .get(log_line_index + 1)
        .filter(|line| {
            leading_whitespace(line).len() > leading_whitespace(header).len()
        })
        .map(|line| leading_whitespace(line).to_string())
        .unwrap_or_else(|| format!("{}  ", leading_whitespace(header)));
    let entry = format!("{indent}- *{stamp}* — {reason}");
    let newline = predominant_line_ending(content);
    insert_line_after(&mut segments, log_line_index, &entry, newline);
    SourceEdit {
        content: segments.concat(),
        log: CancelLogOutcome::Prepended,
    }
}

/// Cancel exactly like [`edit_source`], but create a managed
/// `❌ **CANCEL LOG**` first child (with this cancel's dated entry) when
/// the task does not already keep one. Existing callers stay on
/// [`edit_source`], whose `NotPresent` outcome is unchanged; only
/// opt-in writers such as `bob gcal sync` use this creator.
pub(crate) fn edit_source_create_log(
    content: &str,
    task_line_index: usize,
    date: NaiveDate,
    stamp: &str,
    close_minute: Option<NaiveDateTime>,
    reasons: &[String],
) -> SourceEdit {
    let stamp = require_minute_stamp(stamp);
    let edited = edit_source(
        content,
        task_line_index,
        date,
        stamp,
        close_minute,
        reasons,
    );
    if edited.log != CancelLogOutcome::NotPresent {
        return edited;
    }
    let reason = reasons.join(" · ");
    if reason.is_empty() {
        return edited;
    }
    let mut segments = edited
        .content
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    if segments.get(task_line_index).is_none() {
        return edited;
    }
    let lines = line_spans(&edited.content);
    let Some(task_line) = lines.get(task_line_index) else {
        return edited;
    };
    let task_indent_len = leading_spaces_or_tabs_len(task_line.text);
    let task_indent = task_line.text[..task_indent_len].to_string();
    let task_end_offset =
        lines[child_block_end_line(&lines, task_line_index)].end;
    // Match bob-navigation-hotkeys' Task Card cancel writer: reuse the
    // first direct child's indent, else TAB (`getDependencyChildIndent`
    // plus `MANAGED_TASK_LOG_INDENT_UNIT`).
    let header_indent = first_child_indentation(
        &lines,
        task_line_index,
        task_end_offset,
        &task_indent,
    )
    .unwrap_or_else(|| format!("{task_indent}\t"));
    let entry_indent = format!("{header_indent}\t");
    let header = format!("{header_indent}- ❌ **CANCEL LOG**");
    let entry = format!("{entry_indent}- *{stamp}* — {reason}");
    let newline = predominant_line_ending(&edited.content);
    // Insert the entry first so the header lands directly after the
    // task line with the entry beneath it.
    insert_line_after(&mut segments, task_line_index, &entry, newline);
    insert_line_after(&mut segments, task_line_index, &header, newline);
    SourceEdit {
        content: segments.concat(),
        log: CancelLogOutcome::Prepended,
    }
}

fn insert_line_after(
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

fn line_ending(segment: &str) -> &str {
    if segment.ends_with("\r\n") {
        "\r\n"
    } else if segment.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

fn logical_line(segment: &str) -> &str {
    let without_lf = segment.strip_suffix('\n').unwrap_or(segment);
    without_lf.strip_suffix('\r').unwrap_or(without_lf)
}

fn predominant_line_ending(content: &str) -> &'static str {
    if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}
