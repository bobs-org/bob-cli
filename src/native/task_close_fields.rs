//! One owner for a task line's close-date fields.
//!
//! Tasks records a close as the checkbox plus one date field:
//! `[completion:: YYYY-MM-DD]` on Done (`[x]`) and
//! `[cancelled:: YYYY-MM-DD]` on Cancelled (`[-]`). Every Rust writer that
//! adds one of those fields and every reopen that strips one goes through
//! this module, so the optional `[closed_at::]` minute companion can be
//! written in [`place_close_minute`] and stripped in [`strip_close_minute`]
//! and nowhere else.
//!
//! The writers this module replaced each had their own placement and
//! spacing, and the vault already holds lines in all of those shapes. Each
//! public function keeps one family's bytes exactly; none of them may be
//! "harmonized" without a vault-wide migration.

use chrono::{NaiveDate, NaiveDateTime};

use crate::native::{
    capture_language, projects,
    task_complete::tree::normalize_task_metadata_spacing,
};

/// Which close a checkbox records, and so which Tasks date field it owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseStatus {
    /// `[x]` / `[X]`, dated by `[completion::]`.
    Done,
    /// `[-]`, dated by `[cancelled::]`.
    Cancelled,
}

impl CloseStatus {
    /// `x`/`X` close as Done and `-` as Cancelled; every other mark is not
    /// a close.
    pub(crate) fn from_mark(mark: char) -> Option<Self> {
        match mark {
            'x' | 'X' => Some(Self::Done),
            '-' => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// The Tasks inline-field key that dates this close.
    pub(crate) fn field_key(self) -> &'static str {
        match self {
            Self::Done => "completion",
            Self::Cancelled => "cancelled",
        }
    }

    /// Tasks' emoji spelling of the same date field.
    fn emoji(self) -> char {
        match self {
            Self::Done => '✅',
            Self::Cancelled => '❌',
        }
    }

    fn field_prefix(self) -> &'static str {
        match self {
            Self::Done => "[completion::",
            Self::Cancelled => "[cancelled::",
        }
    }

    fn field(self, date: &str) -> String {
        format!("[{}:: {date}]", self.field_key())
    }
}

/// Write `status`'s close date onto `line`, replacing any it already has.
///
/// The two keys keep the bytes their writers always produced:
///
/// - **Done** drops every `[completion::…]` (with the spaces before it),
///   then appends `  [completion:: DATE]` (two spaces) before a trailing
///   `^id`, else at the end; trailing spaces and tabs are trimmed.
/// - **Cancelled** rewrites the first `[cancelled::…]` in place, else
///   inserts ` [cancelled:: DATE]` (one space) before a trailing `^id`,
///   else at the end; trailing whitespace is kept.
///
/// `date` is the `YYYY-MM-DD` day written into the field. `minute` is the
/// witnessed close minute; every caller passes `None` until `closed_at`
/// companions are written.
pub(crate) fn set_close(
    line: &str,
    status: CloseStatus,
    date: &str,
    minute: Option<NaiveDateTime>,
) -> String {
    let dated = match status {
        CloseStatus::Done => append_done_field(line, date),
        CloseStatus::Cancelled => upsert_cancelled_field(line, date),
    };
    place_close_minute(dated, minute)
}

/// Insert `[key:: DATE] ` at byte offset `at` unless `line` already
/// records this close as a bracket field or as Tasks' emoji. Sync writers
/// that only ever add a missing close date (reference reading tasks and
/// generated PDF tasks) use this, so a re-run is idempotent and a reopen
/// never loses its date.
pub(crate) fn stamp_close_if_missing(
    line: &str,
    status: CloseStatus,
    date: &str,
    minute: Option<NaiveDateTime>,
    at: usize,
) -> String {
    if line.contains(status.field_prefix()) || line.contains(status.emoji()) {
        return line.to_string();
    }
    insert_close_at(line, status, date, minute, at)
}

/// Insert `[key:: DATE] ` at byte offset `at` unconditionally. Renderers
/// that build a line already closed use this to place the field before the
/// block ID.
pub(crate) fn insert_close_at(
    line: &str,
    status: CloseStatus,
    date: &str,
    minute: Option<NaiveDateTime>,
    at: usize,
) -> String {
    let dated =
        format!("{}{} {}", &line[..at], status.field(date), &line[at..]);
    place_close_minute(dated, minute)
}

/// Strip every Done and Cancelled close date from a reopened line: each
/// `[completion::…]` / `[cancelled::…]` bracket field goes with the spaces
/// before it. See [`clear_close_status`] for the spacing each key keeps.
pub(crate) fn clear_close(line: &str) -> String {
    let line = strip_bracket_fields(line, CloseStatus::Done);
    let line = strip_bracket_fields(&line, CloseStatus::Cancelled);
    strip_close_minute(line)
}

/// Strip only `status`'s close dates. Done also normalizes the line's
/// trailing metadata spacing (trailing spaces and tabs trimmed, one space
/// before a trailing `^id`), even when no field was present; Cancelled
/// leaves every other byte alone.
pub(crate) fn clear_close_status(line: &str, status: CloseStatus) -> String {
    strip_close_minute(strip_bracket_fields(line, status))
}

/// Strip every close date in any inline-field spelling (`[cancelled:: …]`,
/// `(completion:: …)`, `[ completion :: …]`), each with the spaces after
/// it, else the spaces before it. The `^prj` reopen gesture uses this.
pub(crate) fn clear_close_fields(line: &str) -> String {
    let line = projects::edits::remove_all_inline_fields(
        line,
        CloseStatus::Cancelled.field_key(),
    );
    let line = projects::edits::remove_all_inline_fields(
        &line,
        CloseStatus::Done.field_key(),
    );
    strip_close_minute(line)
}

/// Strip the first `status` close date, with one whitespace byte before
/// it, only when it parses as `date`. A restore uses this to undo exactly
/// the close it recorded and keep any later one.
pub(crate) fn clear_close_if_dated(
    line: &str,
    status: CloseStatus,
    date: NaiveDate,
) -> String {
    let Some(start) = line.find(status.field_prefix()) else {
        return line.to_string();
    };
    let Some(relative_end) = line[start..].find(']') else {
        return line.to_string();
    };
    let end = start + relative_end + 1;
    if first_close_date(line, status) != Some(date) {
        return line.to_string();
    }
    let mut from = start;
    if from > 0 && line.as_bytes()[from - 1].is_ascii_whitespace() {
        from -= 1;
    }
    let mut output = line.to_string();
    output.replace_range(from..end, "");
    strip_close_minute(output)
}

/// Single exit for every close-date write: the witnessed `[closed_at::]`
/// minute companion lands here once writers stamp it.
fn place_close_minute(line: String, minute: Option<NaiveDateTime>) -> String {
    debug_assert!(
        minute.is_none(),
        "closed_at companions are not written yet; pass None"
    );
    line
}

/// Single exit for every close-date strip: a reopened line drops its
/// `[closed_at::]` companion here once writers stamp it.
fn strip_close_minute(line: String) -> String {
    line
}

fn append_done_field(line: &str, date: &str) -> String {
    let cleaned = strip_bracket_fields(line, CloseStatus::Done);
    let completion = CloseStatus::Done.field(date);
    let trimmed = cleaned.trim_end_matches([' ', '\t']);
    let Some((before, last)) = trimmed.rsplit_once(char::is_whitespace) else {
        return format!("{trimmed}  {completion}");
    };
    let id = last.strip_prefix('^').unwrap_or("");
    if !capture_language::is_block_id(id) {
        return format!("{trimmed}  {completion}");
    }
    format!(
        "{}  {completion} ^{id}",
        before.trim_end_matches([' ', '\t'])
    )
}

fn upsert_cancelled_field(line: &str, date: &str) -> String {
    let field = CloseStatus::Cancelled.field(date);
    if let Some(start) = line.find(CloseStatus::Cancelled.field_prefix())
        && let Some(end_offset) = line[start..].find(']')
    {
        let end = start + end_offset + 1;
        let mut output = line.to_string();
        output.replace_range(start..end, &field);
        return output;
    }

    let trimmed_end = line.trim_end().len();
    let trimmed = &line[..trimmed_end];
    let block_start = trailing_block_id_start(trimmed).unwrap_or(trimmed_end);
    let separator_start = line[..block_start]
        .trim_end_matches(char::is_whitespace)
        .len();
    let mut output = String::with_capacity(line.len() + field.len() + 1);
    output.push_str(&line[..separator_start]);
    output.push(' ');
    output.push_str(&field);
    output.push_str(&line[separator_start..]);
    output
}

/// Where the whitespace run before a trailing `^id` starts, so a field can
/// be inserted ahead of it.
fn trailing_block_id_start(line: &str) -> Option<usize> {
    let caret = line.rfind('^')?;
    if caret == 0 || !line.as_bytes()[caret - 1].is_ascii_whitespace() {
        return None;
    }
    let id = &line[caret + 1..];
    (!id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
    .then_some(line[..caret].trim_end().len())
}

fn strip_bracket_fields(line: &str, status: CloseStatus) -> String {
    let prefix = status.field_prefix();
    let bytes = line.as_bytes();
    let mut ranges = Vec::new();
    let mut cursor = 0;
    while let Some(relative) = line[cursor..].find(prefix) {
        let start = cursor + relative;
        let Some(close_relative) = line[start..].find(']') else {
            break;
        };
        let end = start + close_relative + 1;
        let mut remove_start = start;
        while remove_start > 0
            && matches!(bytes[remove_start - 1], b' ' | b'\t')
        {
            remove_start -= 1;
        }
        ranges.push((remove_start, end));
        cursor = end;
    }
    let mut updated = line.to_string();
    for (start, end) in ranges.into_iter().rev() {
        updated.replace_range(start..end, "");
    }
    match status {
        CloseStatus::Done => normalize_task_metadata_spacing(&updated),
        CloseStatus::Cancelled => updated,
    }
}

fn first_close_date(line: &str, status: CloseStatus) -> Option<NaiveDate> {
    let start = line.find(status.field_prefix())?;
    let end = start + line[start..].find(']')?;
    NaiveDate::parse_from_str(
        line[start..end].split_once("::")?.1.trim(),
        "%Y-%m-%d",
    )
    .ok()
}

#[cfg(test)]
mod tests;
