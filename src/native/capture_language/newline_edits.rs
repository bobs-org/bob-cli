//! Editor newline edits that move an inline Work Log entry onto its own
//! bullet. `capture-parse` reports these so a thin client can apply the
//! replacement; bob verifies every edit by re-parsing the edited draft.

use super::close_selection::is_sized_whole_item_close_shape;
use super::draft::{split_capture_draft, split_physical_lines};
use super::editor_model::{EditorItemParse, EditorMode, EditorParse, Severity};
use super::editor_parse::{parse_for_editor_with, tokenize_line_with_spans};
use super::editor_pomodoro::{
    inline_close_parent, CloseInlineEntrySite, InlineCloseParent,
};
use super::item::EqualsToken;
use super::model::{
    CloseLogEntry, EditorParseOptions, PomodoroCloseSpec, PomodoroPastSpec,
    RawLine,
};
use serde::Serialize;

/// One editor newline edit. Offsets are UTF-8 byte indexes into the original
/// draft (`caret_min`, `caret_max`, `range`) or the edited draft (`cursor`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NewlineEdit {
    pub(crate) rule: &'static str,
    pub(crate) caret_min: usize,
    pub(crate) caret_max: usize,
    pub(crate) range: NewlineEditRange,
    pub(crate) replacement: String,
    pub(crate) cursor: usize,
}

/// Half-open UTF-8 byte range replaced by [`NewlineEdit::replacement`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct NewlineEditRange {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

const CLOSE_LOG_ENTRY_BULLET: &str = "close_log_entry_bullet";

/// Build verified `newline_edits` for `input`. Empty when no close or past
/// line holds one cleanly lexed inline Work Log entry.
pub(crate) fn newline_edits(
    input: &str,
    parse: &EditorParse,
    options: &EditorParseOptions<'_>,
) -> Vec<NewlineEdit> {
    let draft = split_capture_draft(input);
    let physical_lines = split_physical_lines(input);
    let eol = preferred_eol(input);
    let mut edits = Vec::new();
    for item in &parse.items {
        if !qualifies_item(item) {
            continue;
        }
        let Some(capture_item) = draft.items.get(item.index) else {
            continue;
        };
        if capture_item.line_start != capture_item.line_end {
            continue;
        }
        let Some(parent) = capture_item.lines.first() else {
            continue;
        };
        let InlineCloseParent::Entry(site) = inline_close_parent(&parent.raw)
        else {
            continue;
        };
        // A later whole-item close or past inside the lexed entry is a
        // second session token swallowed as log text (`x foo = x bar`).
        // The bullet would land on that later `x`.
        if entry_contains_session_close(input, &site) {
            continue;
        }
        let Some(line) = physical_line_containing(&physical_lines, item.start)
        else {
            continue;
        };
        let Some(edit) = build_edit(input, line, site, eol) else {
            continue;
        };
        let edited = apply_edit(input, &edit);
        if !verified(
            &edited,
            parse,
            item,
            site.dangling,
            site.typed_index,
            options,
        ) {
            continue;
        }
        edits.push(edit);
    }
    edits
}

fn qualifies_item(item: &EditorItemParse) -> bool {
    if item.line_start != item.line_end {
        return false;
    }
    if item.pomodoro_past.is_some() {
        return matches!(
            item.mode,
            EditorMode::PomodoroPast | EditorMode::Incomplete
        );
    }
    item.pomodoro_close
        .as_ref()
        .is_some_and(is_whole_item_close_spec)
        && matches!(
            item.mode,
            EditorMode::PomodoroClose | EditorMode::Incomplete
        )
}

fn is_whole_item_close_spec(spec: &PomodoroCloseSpec) -> bool {
    !spec.raw.starts_with('=') && spec.raw.contains('x')
}

fn entry_contains_session_close(
    input: &str,
    site: &CloseInlineEntrySite,
) -> bool {
    let Some(entry) = input.get(site.entry_start..site.entry_end) else {
        return true;
    };
    let raw = RawLine {
        text: entry,
        start: site.entry_start,
        end: site.entry_end,
    };
    tokenize_line_with_spans(&raw)
        .iter()
        .any(|token| is_swallowed_session_close(token.text))
}

fn is_swallowed_session_close(token: &str) -> bool {
    if is_sized_whole_item_close_shape(token) {
        return false;
    }
    matches!(
        super::item::session_equals_token(token),
        Some(EqualsToken::Close) | Some(EqualsToken::Past { .. })
    )
}

fn physical_line_containing<'a>(
    lines: &'a [RawLine<'a>],
    offset: usize,
) -> Option<&'a RawLine<'a>> {
    lines
        .iter()
        .find(|line| offset >= line.start && offset <= line.end)
}

/// The line ending a multi-line edit of `input` should use.
pub(crate) fn preferred_eol(input: &str) -> &'static str {
    if input.contains("\r\n") {
        "\r\n"
    } else if input.contains('\r') {
        "\r"
    } else {
        "\n"
    }
}

fn build_edit(
    input: &str,
    line: &RawLine<'_>,
    site: CloseInlineEntrySite,
    eol: &str,
) -> Option<NewlineEdit> {
    if site.token_end > line.end
        || site.entry_end > line.end
        || site.entry_start > site.entry_end
    {
        return None;
    }
    let last_non_ws = line.text.trim_end().len();
    let caret_min = line.start + last_non_ws;
    let caret_max = line.end;
    let entry = input.get(site.entry_start..site.entry_end)?;
    let trail = input.get(site.entry_end..line.end)?.trim_end();
    let replacement = if site.dangling {
        format!("{trail}{eol}- {entry} ")
    } else {
        format!("{trail}{eol}- {entry}{eol}- ")
    };
    Some(NewlineEdit {
        rule: CLOSE_LOG_ENTRY_BULLET,
        caret_min,
        caret_max,
        range: NewlineEditRange {
            start: site.token_end,
            end: line.end,
        },
        cursor: site.token_end + replacement.len(),
        replacement,
    })
}

fn apply_edit(input: &str, edit: &NewlineEdit) -> String {
    let mut edited =
        String::with_capacity(input.len() + edit.replacement.len());
    edited.push_str(&input[..edit.range.start]);
    edited.push_str(&edit.replacement);
    edited.push_str(&input[edit.range.end..]);
    edited
}

fn verified(
    edited: &str,
    original: &EditorParse,
    owner: &EditorItemParse,
    dangling: bool,
    typed_index: bool,
    options: &EditorParseOptions<'_>,
) -> bool {
    let parsed = parse_for_editor_with(edited, options);
    if parsed.items.len() != original.items.len() {
        return false;
    }
    if !parsed.items.iter().zip(original.items.iter()).all(
        |(edited_item, original_item)| edited_item.mode == original_item.mode,
    ) {
        return false;
    }
    let Some(edited_item) = parsed.items.get(owner.index) else {
        return false;
    };
    if edited_item
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return false;
    }
    if edited_item.needs != owner.needs {
        return false;
    }
    match (
        owner.pomodoro_past.as_ref(),
        edited_item.pomodoro_past.as_ref(),
    ) {
        (Some(before), Some(after)) => {
            if !past_equal_apart_from_log(before, after) {
                return false;
            }
            logs_match(
                &before.close.log,
                &after.close.log,
                dangling,
                typed_index,
            )
        }
        (None, None) => {
            let Some(before) = owner.pomodoro_close.as_ref() else {
                return false;
            };
            let Some(after) = edited_item.pomodoro_close.as_ref() else {
                return false;
            };
            if !close_selection_equal(before, after) {
                return false;
            }
            logs_match(&before.log, &after.log, dangling, typed_index)
        }
        _ => false,
    }
}

fn close_selection_equal(
    before: &PomodoroCloseSpec,
    after: &PomodoroCloseSpec,
) -> bool {
    before.raw == after.raw
        && before.size == after.size
        && before.in_progress == after.in_progress
        && before.park == after.park
        && before.park_all == after.park_all
        && before.complete == after.complete
        && before.complete_all == after.complete_all
        && before.drop == after.drop
}

fn past_equal_apart_from_log(
    before: &PomodoroPastSpec,
    after: &PomodoroPastSpec,
) -> bool {
    before.raw == after.raw
        && before.name == after.name
        && before.name_is_literal == after.name_is_literal
        && before.blocks == after.blocks
        && before.blocks_typed == after.blocks_typed
        && before.repair == after.repair
        && before.segment == after.segment
        && before.links == after.links
        && before.stack == after.stack
        && close_selection_equal(&before.close, &after.close)
}

fn logs_match(
    before: &[CloseLogEntry],
    after: &[CloseLogEntry],
    dangling: bool,
    typed_index: bool,
) -> bool {
    if dangling {
        return before.is_empty() && after.is_empty();
    }
    if before.len() != 1 || after.len() != 1 {
        return false;
    }
    let before = &before[0];
    let after = &after[0];
    before.text == after.text
        && before.details == after.details
        && before.all == after.all
        && (!typed_index || before.index == after.index)
}
