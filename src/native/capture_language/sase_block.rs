//! Shared SASE block syntax isolation for Bob capture (`%sase:`, `%sase!`, and
//! child ` ```sase ` fences).
//!
//! `bob-cli` treats SASE block payloads as opaque UTF-8 bytes without importing
//! SASE internals. This module provides one single source of truth shared by
//! `draft.rs`, `directive.rs`, `item.rs`, `editor_model.rs`, `editor_parse.rs`,
//! and `template.rs` so strict execution and live editor parsing always share
//! the same bounded spans, collisions, and eligibility rules.

use std::borrow::Cow;

use super::directive::{
    scan_sase_tail_in_line, DirectiveKind, DirectiveOccurrence,
};
use super::editor_model::{
    Diagnostic, DiagnosticRewrite, EditorItemParse, EditorMode, Need, Severity,
    Span, SpanKind,
};
use super::model::{
    CaptureItem, CaptureKind, ParsedCaptureText, RawLine, TaskTagIntent,
};
use crate::native::config::AgentMachine;
use crate::native::markdown::{
    closes_fence, fence_marker, opener_info_start, strip_indent,
};
use crate::native::sase_opener::{self, SaseOpener};
use crate::native::task_tags;

pub(crate) const DUPLICATE_SASE_BLOCK_CODE: &str = "duplicate_sase_block";
pub(crate) const UNCLOSED_SASE_BLOCK_CODE: &str = "unclosed_sase_block";
pub(crate) const INCOMPLETE_SASE_BLOCK_CODE: &str = "incomplete_sase_block";
pub(crate) const INVALID_SASE_BLOCK_CODE: &str = "invalid_sase_block";
pub(crate) const INVALID_SASE_OPENER_CODE: &str =
    sase_opener::INVALID_SASE_OPENER;
pub(crate) const UNKNOWN_SASE_MACHINE_CODE: &str = "unknown_sase_machine";
pub(crate) const SASE_MACHINE_CLEAR_CODE: &str =
    "sase_machine_clear_would_unroute";
pub(crate) const MISPLACED_SASE_CLEAR_CODE: &str = "misplaced_sase_clear";
pub(crate) const UNSUPPORTED_SASE_BLOCK_CODE: &str = "unsupported_sase_block";

/// How a capture item authored a SASE block payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaseBlockSyntax {
    /// Remainder of a physical line after exact `%sase:`.
    InlineTail,
    /// Standalone child ```` ```sase ```` / `~~~sase` fence below an item header.
    ChildFence,
}

/// One physical payload line inside a SASE child fence, with exact UTF-8
/// offsets into the original capture draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SasePayloadLine {
    /// Start byte of this physical line in the original capture draft.
    pub(crate) raw_start: usize,
    /// Start byte of payload content after stripping structural indentation.
    pub(crate) start: usize,
    /// End byte of payload content (excluding physical line terminator).
    pub(crate) end: usize,
}

/// Source mapping for one `sase_block_payload` span. `structural_prefix`
/// is removed when constructing the opaque payload, and `line_ending`
/// preserves the exact separator after this physical line.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct SasePayloadSourceInfo {
    pub(crate) line_start: usize,
    pub(crate) marker_start: usize,
    pub(crate) marker_end: usize,
    pub(crate) structural_prefix: String,
    pub(crate) line_ending: String,
}

pub(crate) fn payload_source_infos(
    raw: &str,
) -> std::collections::HashMap<(usize, usize), SasePayloadSourceInfo> {
    if !may_contain_sase(raw) {
        return std::collections::HashMap::new();
    }
    let lines = super::draft::split_physical_lines(raw);
    let line_endings: std::collections::HashMap<usize, String> = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let next =
                lines.get(index + 1).map_or(raw.len(), |next| next.start);
            (line.start, raw[line.end..next].to_string())
        })
        .collect();
    let mut source_infos = std::collections::HashMap::new();

    let fences = scan_child_fences(raw, &lines);
    let mut fenced_lines = vec![false; lines.len()];
    for fence in &fences {
        for flag in fenced_lines
            .iter_mut()
            .take(fence.end_line_index + 1)
            .skip(fence.open_line_index)
        {
            *flag = true;
        }
        for line in &fence.body_lines {
            source_infos.insert(
                (line.start, line.end),
                SasePayloadSourceInfo {
                    line_start: line.raw_start,
                    marker_start: fence.opener_range.0,
                    marker_end: fence.opener_range.1,
                    structural_prefix: raw
                        .get(line.raw_start..line.start)
                        .unwrap_or_default()
                        .to_string(),
                    line_ending: line_endings
                        .get(&line.raw_start)
                        .cloned()
                        .unwrap_or_default(),
                },
            );
        }
    }

    for (idx, line) in lines.iter().enumerate() {
        if fenced_lines[idx] {
            continue;
        }
        if let Some(tail) = scan_sase_tail_in_line(line.text, line.start) {
            let source_info = SasePayloadSourceInfo {
                line_start: line.start,
                marker_start: tail.delimiter_start,
                marker_end: tail.delimiter_end,
                structural_prefix: String::new(),
                line_ending: line_endings
                    .get(&line.start)
                    .cloned()
                    .unwrap_or_default(),
            };
            source_infos.insert(
                (tail.payload_start, tail.line_end),
                source_info.clone(),
            );

            // With a configured machine list, grammar 54 can remove a leading
            // machine slug and its one separator from the payload span. Keep a
            // source-map entry for that shifted range too. The original range
            // remains available for grammar-53 clients and non-machine text.
            let tail_text = raw
                .get(tail.payload_start..tail.line_end)
                .unwrap_or_default();
            let token_end = tail_text
                .find(char::is_whitespace)
                .unwrap_or(tail_text.len());
            let token = &tail_text[..token_end];
            if tail.payload_start == tail.delimiter_end
                && sase_opener::machine_slug(token).is_some()
            {
                let payload_offset = token_end
                    + usize::from(
                        tail_text.as_bytes().get(token_end) == Some(&b' '),
                    );
                let payload_start = tail.payload_start + payload_offset;
                source_infos
                    .insert((payload_start, tail.line_end), source_info);
            }
        }
    }
    source_infos
}

/// Typed `Set` SASE block recipe with original UTF-8 source ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SaseBlockSet {
    pub(crate) syntax: SaseBlockSyntax,
    pub(crate) payload: String,
    /// Canonical machine slug parsed from a child fence opener.
    pub(crate) machine: Option<String>,
    /// Source range for the typed machine token, when present.
    pub(crate) machine_range: Option<(usize, usize)>,
    /// A named machine failed the configured-machine lookup.
    pub(crate) machine_error: Option<(&'static str, String)>,
    /// `false` when the opener starts with `sase` but is not `sase` or
    /// `sase @machine`.
    pub(crate) opener_valid: bool,
    /// Delimiter (`%sase:`) or fence opener line byte range.
    pub(crate) marker_range: (usize, usize),
    /// Full byte range of the SASE gesture (`%sase: ...` or opener..=closer/EOF).
    pub(crate) block_range: (usize, usize),
    /// Non-empty payload UTF-8 byte ranges in the original capture draft.
    pub(crate) payload_ranges: Vec<(usize, usize)>,
    /// Per-line payload offsets preserving fence body indentation alignment.
    pub(crate) payload_lines: Vec<SasePayloadLine>,
    /// Closing fence line byte range for closed child fences.
    pub(crate) closer_range: Option<(usize, usize)>,
    /// `true` for `%sase:` tails and properly closed child fences; `false` for
    /// open child fences reaching EOF.
    pub(crate) closed: bool,
}

/// Typed `Clear` (`%sase!`) intent with its exact UTF-8 source range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SaseBlockClear {
    pub(crate) range: (usize, usize),
}

/// One typed SASE-block intent attached to an eligible capture item.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum SaseBlockIntent {
    #[default]
    NoEdit,
    Set(SaseBlockSet),
    Clear(SaseBlockClear),
}

impl SaseBlockIntent {
    pub(crate) fn is_no_edit(&self) -> bool {
        matches!(self, Self::NoEdit)
    }

    #[allow(dead_code)] // Read by downstream capture-plan write planning.
    pub(crate) fn set(&self) -> Option<&SaseBlockSet> {
        match self {
            Self::Set(set) => Some(set),
            _ => None,
        }
    }

    #[allow(dead_code)] // Read by downstream capture-plan write planning.
    pub(crate) fn clear(&self) -> Option<&SaseBlockClear> {
        match self {
            Self::Clear(clear) => Some(clear),
            _ => None,
        }
    }
}

/// Standalone child ` ```sase ` / `~~~sase` fence extracted in `draft.rs`
/// before `@@` stripping, blank splitting, list detection, or tokenization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawSaseFence {
    pub(crate) open_line_index: usize,
    pub(crate) close_line_index: Option<usize>,
    pub(crate) end_line_index: usize,
    pub(crate) opener_range: (usize, usize),
    pub(crate) closer_range: Option<(usize, usize)>,
    pub(crate) block_range: (usize, usize),
    pub(crate) body_lines: Vec<SasePayloadLine>,
    pub(crate) payload: String,
    pub(crate) closed: bool,
    pub(crate) machine: Option<String>,
    pub(crate) machine_range: Option<(usize, usize)>,
    pub(crate) opener_valid: bool,
}

impl RawSaseFence {
    pub(crate) fn into_set(self) -> SaseBlockSet {
        let payload_ranges = self
            .body_lines
            .iter()
            .filter_map(|line| {
                (line.start < line.end).then_some((line.start, line.end))
            })
            .collect();
        SaseBlockSet {
            syntax: SaseBlockSyntax::ChildFence,
            payload: self.payload,
            machine: self.machine,
            machine_range: self.machine_range,
            machine_error: None,
            opener_valid: self.opener_valid,
            marker_range: self.opener_range,
            block_range: self.block_range,
            payload_ranges,
            payload_lines: self.body_lines,
            closer_range: self.closer_range,
            closed: self.closed,
        }
    }
}

/// Scan physical lines for standalone child ` ```sase ` / `~~~sase` fences
/// using shared `markdown::fences` delimiter rules.
///
/// Only standalone lines whose non-whitespace content begins with `` ` `` or
/// `~` open a fence here (bulleted `- ```sase` lines remain authored bullets).
pub(crate) fn scan_child_fences(
    raw: &str,
    lines: &[RawLine<'_>],
) -> Vec<RawSaseFence> {
    let mut fences = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        let open_line = lines[index];
        let trimmed_start = open_line.text.trim_start_matches([' ', '\t']);
        if !trimmed_start.starts_with(['`', '~']) {
            index += 1;
            continue;
        }
        let Some(marker) = fence_marker(open_line.text) else {
            index += 1;
            continue;
        };
        let info_start = opener_info_start(open_line.text, &marker);
        let opener =
            sase_opener::parse_sase_opener(&open_line.text[info_start..]);
        if !opener.is_sase() {
            index += 1;
            continue;
        }
        let (machine, opener_valid) = match opener {
            SaseOpener::Valid { machine } => (machine, true),
            SaseOpener::Invalid => (None, false),
            SaseOpener::NotSase => {
                index += 1;
                continue;
            }
        };
        let machine_range = machine.as_ref().and_then(|_| {
            let token_start =
                info_start + open_line.text[info_start..].find('@')?;
            let token_end = open_line.text[token_start..]
                .find(char::is_whitespace)
                .map_or(open_line.text.len(), |offset| token_start + offset);
            Some((open_line.start + token_start, open_line.start + token_end))
        });

        let mut close_line_index = None;
        let mut look = index + 1;
        while look < lines.len() {
            if closes_fence(lines[look].text, marker) {
                close_line_index = Some(look);
                break;
            }
            look += 1;
        }

        let closed = close_line_index.is_some();
        let body_end = close_line_index.unwrap_or(lines.len());
        let end_line_index = close_line_index.unwrap_or(lines.len() - 1);
        let mut body_lines =
            Vec::with_capacity(body_end.saturating_sub(index + 1));
        let mut payload = String::new();
        for body_idx in (index + 1)..body_end {
            let body_line = lines[body_idx];
            let prefix =
                strip_indent(body_line.text, marker.content_indent_col);
            let p_start = body_line.start + prefix;
            let p_end = body_line.end;
            body_lines.push(SasePayloadLine {
                raw_start: body_line.start,
                start: p_start,
                end: p_end,
            });
            payload.push_str(&body_line.text[prefix..]);
            if body_idx + 1 < body_end {
                payload
                    .push_str(&raw[body_line.end..lines[body_idx + 1].start]);
            }
        }
        if body_lines.is_empty() && closed {
            // Keep an addressable empty body point so editor clients can
            // place the caret in an empty fenced recipe without parsing the
            // fence structure themselves.
            let empty_at = lines[index + 1].start;
            body_lines.push(SasePayloadLine {
                raw_start: empty_at,
                start: empty_at,
                end: empty_at,
            });
        }

        let opener_range = (open_line.start, open_line.end);
        let closer_range = close_line_index
            .map(|close_idx| (lines[close_idx].start, lines[close_idx].end));
        let block_range = (open_line.start, lines[end_line_index].end);

        fences.push(RawSaseFence {
            open_line_index: index,
            close_line_index,
            end_line_index,
            opener_range,
            closer_range,
            block_range,
            body_lines,
            payload,
            closed,
            machine,
            machine_range,
            opener_valid,
        });
        index = end_line_index + 1;
    }
    fences
}

/// What kind of standalone recipe line was lifted beneath an item's first line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RawSaseRecipeKind {
    Set {
        delimiter_end: usize,
        payload_start: usize,
        payload: String,
    },
    Clear,
    Incomplete,
}

/// One standalone recipe line (`%sase:`, exact `%sase!`, or unfinished `%sa` /
/// `%sas` / `%sase`) scanned beside [`RawSaseFence`] in `draft.rs` and lifted
/// whenever its item already has a line above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawSaseRecipeLine {
    /// Zero-based physical line index in the draft.
    pub(crate) line_index: usize,
    /// Start byte of the physical line (including leading indentation).
    pub(crate) line_start: usize,
    /// End byte of the physical line (excluding line terminator).
    pub(crate) line_end: usize,
    /// Exact byte range of the marker (`%sase:`, `%sase!`, `%sa`, `%sas`, `%sase`).
    pub(crate) marker_range: (usize, usize),
    /// Byte range of the gesture (`marker_start..line_end` for Set, else `marker_range`).
    pub(crate) block_range: (usize, usize),
    pub(crate) kind: RawSaseRecipeKind,
}

impl RawSaseRecipeLine {
    pub(crate) fn into_gesture(
        self,
        machines: Option<&crate::native::config::MachinesPin>,
    ) -> SaseGesture {
        match self.kind {
            RawSaseRecipeKind::Set {
                delimiter_end,
                payload_start,
                payload,
            } => {
                let payload_ranges = if payload_start < self.line_end {
                    vec![(payload_start, self.line_end)]
                } else {
                    Vec::new()
                };
                let payload_lines = vec![SasePayloadLine {
                    raw_start: self.line_start,
                    start: payload_start,
                    end: self.line_end,
                }];
                let mut set = SaseBlockSet {
                    syntax: SaseBlockSyntax::InlineTail,
                    payload,
                    machine: None,
                    machine_range: None,
                    machine_error: None,
                    opener_valid: true,
                    marker_range: (self.marker_range.0, delimiter_end),
                    block_range: (self.marker_range.0, self.line_end),
                    payload_ranges,
                    payload_lines,
                    closer_range: None,
                    closed: true,
                };
                resolve_set_machine(&mut set, machines);
                SaseGesture::Set(set)
            }
            RawSaseRecipeKind::Clear => SaseGesture::Clear(SaseBlockClear {
                range: self.marker_range,
            }),
            RawSaseRecipeKind::Incomplete => SaseGesture::IncompleteToken {
                range: self.marker_range,
            },
        }
    }
}

/// Scan physical lines for standalone recipe lines outside `fences`: after any
/// leading spaces/tabs, a line starting with `%sase:`, or holding only exact
/// `%sase!`, `%sa`, `%sas`, or `%sase` (with optional trailing horizontal
/// whitespace). `draft.rs` decides whether each candidate is lifted beneath an
/// earlier line in its item or kept on the item's first-line path.
pub(crate) fn scan_recipe_lines(
    raw: &str,
    lines: &[RawLine<'_>],
    fences: &[RawSaseFence],
) -> Vec<RawSaseRecipeLine> {
    if !raw.contains("%sa") {
        return Vec::new();
    }
    let mut fenced_lines = vec![false; lines.len()];
    for fence in fences {
        for flag in fenced_lines
            .iter_mut()
            .take(fence.end_line_index + 1)
            .skip(fence.open_line_index)
        {
            *flag = true;
        }
    }
    let mut recipes = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if fenced_lines[index] {
            continue;
        }
        let trimmed_start = line.text.trim_start_matches([' ', '\t']);
        if !trimmed_start.starts_with("%sa") {
            continue;
        }
        let indent_len = line.text.len() - trimmed_start.len();
        let marker_start = line.start + indent_len;
        if trimmed_start.starts_with("%sase:") {
            let delimiter_end = marker_start + 6;
            let payload_start =
                if line.text.as_bytes().get(indent_len + 6) == Some(&b' ') {
                    delimiter_end + 1
                } else {
                    delimiter_end
                };
            let payload = raw
                .get(payload_start..line.end)
                .unwrap_or_default()
                .to_string();
            recipes.push(RawSaseRecipeLine {
                line_index: index,
                line_start: line.start,
                line_end: line.end,
                marker_range: (marker_start, delimiter_end),
                block_range: (marker_start, line.end),
                kind: RawSaseRecipeKind::Set {
                    delimiter_end,
                    payload_start,
                    payload,
                },
            });
            continue;
        }
        let trimmed = trimmed_start.trim_end_matches([' ', '\t']);
        let kind = match trimmed {
            "%sase!" => RawSaseRecipeKind::Clear,
            "%sa" | "%sas" | "%sase" => RawSaseRecipeKind::Incomplete,
            _ => continue,
        };
        let marker_end = marker_start + trimmed.len();
        recipes.push(RawSaseRecipeLine {
            line_index: index,
            line_start: line.start,
            line_end: line.end,
            marker_range: (marker_start, marker_end),
            block_range: (marker_start, marker_end),
            kind,
        });
    }
    recipes
}

/// The indentation written for a recipe line beneath a task whose first
/// physical line has `first_line_text`: its leading spaces/tabs plus two spaces.
pub(crate) fn recipe_line_indent(first_line_text: &str) -> String {
    let indent_len = first_line_text.len()
        - first_line_text.trim_start_matches([' ', '\t']).len();
    format!("{}  ", &first_line_text[..indent_len])
}

/// Cheap test used by editor paths to avoid scanning ordinary capture text.
pub(crate) fn may_contain_sase(raw: &str) -> bool {
    raw.contains("%sase") || raw.contains("```") || raw.contains("~~~")
}

/// Whether the cursor is inside a SASE fence, in the indentation before a
/// lifted recipe line, on a lifted `%sase:`/`%sase!` line, or at/after an
/// inline `%sase:` marker. The full range is protected so completion and
/// rewrite cannot reinterpret recipe bytes or recipe-line indentation as
/// ordinary capture input.
pub(crate) fn cursor_in_sase_block(raw: &str, cursor: usize) -> bool {
    if cursor > raw.len() || !raw.is_char_boundary(cursor) {
        return false;
    }
    if !raw.contains("%sa") && !raw.contains("```") && !raw.contains("~~~") {
        return false;
    }
    let lines = super::draft::split_physical_lines(raw);
    for fence in scan_child_fences(raw, &lines) {
        if fence.block_range.0 <= cursor && cursor <= fence.block_range.1 {
            return true;
        }
    }
    if raw.contains("%sa") {
        for item in super::draft::split_capture_draft(raw).items {
            for recipe in item.sase_recipe_lines {
                if recipe.line_start <= cursor && cursor < recipe.marker_range.0
                {
                    return true;
                }
                if matches!(
                    recipe.kind,
                    RawSaseRecipeKind::Set { .. } | RawSaseRecipeKind::Clear
                ) && recipe.marker_range.0 <= cursor
                    && cursor <= recipe.line_end
                {
                    return true;
                }
            }
        }
    }
    lines.iter().any(|line| {
        scan_sase_tail_in_line(line.text, line.start).is_some_and(|tail| {
            tail.delimiter_start <= cursor && cursor <= tail.line_end
        })
    })
}

/// The machine slot of an inline `%sase:` marker: the word glued to its
/// colon, which is empty right after the marker is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SaseMachineSlot {
    /// Start of the `%sase:` marker.
    pub(crate) marker_start: usize,
    /// Just past the colon.
    pub(crate) start: usize,
    /// End of the glued word.
    pub(crate) end: usize,
    /// End of the marker's physical line.
    pub(crate) line_end: usize,
}

/// The machine slot holding `cursor`, if any. A caret in the marker itself,
/// after the separator space, in a glued recipe (`%sase:#plan`), or in a
/// child fence is not in a slot. This is lexical only: whether machines are
/// configured and whether the item takes a recipe are the caller's checks.
pub(crate) fn machine_slot_at(
    raw: &str,
    cursor: usize,
) -> Option<SaseMachineSlot> {
    if cursor > raw.len()
        || !raw.is_char_boundary(cursor)
        || !raw.contains("%sase:")
    {
        return None;
    }
    let lines = super::draft::split_physical_lines(raw);
    let line = lines
        .iter()
        .find(|line| line.start <= cursor && cursor <= line.end)?;
    let tail = scan_sase_tail_in_line(line.text, line.start)?;
    let word = raw
        .get(tail.delimiter_end..tail.line_end)?
        .split(char::is_whitespace)
        .next()?;
    if !word.is_empty() && sase_opener::machine_slug(word).is_none() {
        return None;
    }
    let slot = SaseMachineSlot {
        marker_start: tail.delimiter_start,
        start: tail.delimiter_end,
        end: tail.delimiter_end + word.len(),
        line_end: tail.line_end,
    };
    let in_fence = || {
        scan_child_fences(raw, &lines).iter().any(|fence| {
            fence.block_range.0 <= cursor && cursor <= fence.block_range.1
        })
    };
    (slot.start <= cursor && cursor <= slot.end && !in_fence()).then_some(slot)
}

/// Whether any part of the draft already writes, clears, or starts a
/// recipe.
pub(crate) fn draft_has_recipe(raw: &str) -> bool {
    raw.contains("%sase")
        || (may_contain_sase(raw)
            && !scan_child_fences(
                raw,
                &super::draft::split_physical_lines(raw),
            )
            .is_empty())
}

/// Mask SASE block payloads while keeping child fences and lifted recipe lines
/// non-blank, so callers that re-split the masked draft (rewrites, notebook
/// discovery) never mistake a recipe line or child fence for a blank-line item
/// boundary. Every byte offset and line ending is preserved.
pub(crate) fn mask_sase_blocks_preserving_items(raw: &str) -> Cow<'_, str> {
    if !may_contain_sase(raw) {
        return Cow::Borrowed(raw);
    }
    let lines = super::draft::split_physical_lines(raw);
    let fences = scan_child_fences(raw, &lines);
    let mut bytes = raw.as_bytes().to_vec();
    let mut handled_lines = vec![false; lines.len()];
    for fence in &fences {
        for flag in handled_lines
            .iter_mut()
            .take(fence.end_line_index + 1)
            .skip(fence.open_line_index)
        {
            *flag = true;
        }
        let open_line = lines[fence.open_line_index];
        if let Some(marker) = fence_marker(open_line.text) {
            let info_start = opener_info_start(open_line.text, &marker);
            let keep_end = open_line.start
                + info_start
                + open_line.text[info_start..]
                    .find(char::is_whitespace)
                    .unwrap_or(open_line.text.len() - info_start);
            if keep_end < open_line.end {
                bytes[keep_end..open_line.end].fill(b' ');
            }
        }
        let body_end = fence.close_line_index.unwrap_or(lines.len());
        for line in &lines[(fence.open_line_index + 1)..body_end] {
            bytes[line.start..line.end].fill(b' ');
        }
    }
    for item in super::draft::split_capture_draft(raw).items {
        for recipe in item.sase_recipe_lines {
            if let Some(flag) = handled_lines.get_mut(recipe.line_index) {
                *flag = true;
            }
            if matches!(recipe.kind, RawSaseRecipeKind::Set { .. }) {
                bytes[recipe.marker_range.1..recipe.line_end].fill(b' ');
            }
        }
    }
    for (idx, line) in lines.iter().enumerate() {
        if handled_lines[idx] {
            continue;
        }
        if let Some(tail) = scan_sase_tail_in_line(line.text, line.start) {
            bytes[tail.delimiter_start..tail.line_end].fill(b' ');
        }
    }
    Cow::Owned(
        String::from_utf8(bytes).expect("SASE block masking preserves UTF-8"),
    )
}

/// Mask all standalone `sase` child fences and `%sase:` raw tails on a draft
/// string while preserving every byte offset and line terminator. Used by
/// template analysis and global `@@` collection so SASE payload bytes never
/// reach them.
pub(crate) fn mask_sase_blocks_in_raw(raw: &str) -> Cow<'_, str> {
    if !may_contain_sase(raw) {
        return Cow::Borrowed(raw);
    }
    let lines = super::draft::split_physical_lines(raw);
    let fences = scan_child_fences(raw, &lines);
    let mut bytes = raw.as_bytes().to_vec();
    let mut fenced_lines = vec![false; lines.len()];
    for fence in &fences {
        for line_idx in fence.open_line_index..=fence.end_line_index {
            fenced_lines[line_idx] = true;
            let line = lines[line_idx];
            bytes[line.start..line.end].fill(b' ');
        }
    }
    for (idx, line) in lines.iter().enumerate() {
        if fenced_lines[idx] {
            continue;
        }
        if let Some(tail) = scan_sase_tail_in_line(line.text, line.start) {
            bytes[tail.delimiter_start..tail.line_end].fill(b' ');
        }
    }
    Cow::Owned(
        String::from_utf8(bytes).expect("SASE block masking preserves UTF-8"),
    )
}

/// One inline `%sase:` tail hit discovered before early Bob marker parsers run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawSaseTailHit {
    pub(crate) delimiter_range: (usize, usize),
    pub(crate) payload_range: (usize, usize),
    pub(crate) block_range: (usize, usize),
    pub(crate) line_start: usize,
    pub(crate) payload: String,
    pub(crate) is_child: bool,
}

impl RawSaseTailHit {
    pub(crate) fn into_set(self) -> SaseBlockSet {
        let payload_ranges = if self.payload_range.0 < self.payload_range.1 {
            vec![self.payload_range]
        } else {
            Vec::new()
        };
        let payload_lines = vec![SasePayloadLine {
            raw_start: self.line_start,
            start: self.payload_range.0,
            end: self.payload_range.1,
        }];
        SaseBlockSet {
            syntax: SaseBlockSyntax::InlineTail,
            payload: self.payload,
            machine: None,
            machine_range: None,
            machine_error: None,
            opener_valid: true,
            marker_range: self.delimiter_range,
            block_range: self.block_range,
            payload_ranges,
            payload_lines,
            closer_range: None,
            closed: true,
        }
    }
}

/// Extracted SASE tails + masked draft copy created at the entry of strict and
/// editor item parsing so payload text after `%sase:` is isolated before
/// transfer, merge, goto, notebook, record, type-marker, route, dependency, or
/// URL parsing runs.
#[derive(Debug, Clone)]
pub(crate) struct SasePreScan {
    pub(crate) tails: Vec<RawSaseTailHit>,
    pub(crate) masked_source: String,
}

pub(crate) fn pre_scan_and_mask_item_tails(
    item: &CaptureItem<'_>,
) -> SasePreScan {
    let mut tails = Vec::new();
    let mut bytes = item.source.as_bytes().to_vec();
    let first_line_start = item
        .lines
        .first()
        .map(|line| line.raw.start)
        .unwrap_or(item.start);
    for line in &item.lines {
        let is_child = line.raw.start > first_line_start;
        // On the parent line we respect item start boundaries; on child lines,
        // inspect the authored body after list bullet stripping (`- `).
        if is_child {
            let candidate = match super::draft::classify_authored_line(line.raw)
            {
                super::draft::AuthoredLineClass::Item(authored) => {
                    Some((authored.body, authored.body_start))
                }
                super::draft::AuthoredLineClass::Invalid => {
                    Some((line.raw.text, line.raw.start))
                }
                super::draft::AuthoredLineClass::EmptyOrPlaceholder => None,
            };
            if let Some((text, base)) = candidate
                && let Some(tail) = scan_sase_tail_in_line(text, base)
            {
                let payload =
                    item.source[tail.payload_start..tail.line_end].to_string();
                bytes[tail.delimiter_start..tail.line_end].fill(b' ');
                tails.push(RawSaseTailHit {
                    delimiter_range: (tail.delimiter_start, tail.delimiter_end),
                    payload_range: (tail.payload_start, tail.line_end),
                    block_range: (tail.delimiter_start, tail.line_end),
                    line_start: line.raw.start,
                    payload,
                    is_child: true,
                });
            }
            continue;
        }
        if let Some(tail) =
            scan_sase_tail_in_line(line.raw.text, line.raw.start)
        {
            let payload =
                item.source[tail.payload_start..tail.line_end].to_string();
            bytes[tail.delimiter_start..tail.line_end].fill(b' ');
            tails.push(RawSaseTailHit {
                delimiter_range: (tail.delimiter_start, tail.delimiter_end),
                payload_range: (tail.payload_start, tail.line_end),
                block_range: (tail.delimiter_start, tail.line_end),
                line_start: line.raw.start,
                payload,
                is_child: false,
            });
        }
    }
    SasePreScan {
        tails,
        masked_source: String::from_utf8(bytes)
            .expect("SASE tail masking preserves UTF-8"),
    }
}

/// The part of one physical line that is not `%sase:` recipe text.
pub(crate) fn before_sase_tail(line: &str) -> &str {
    if !line.contains("%sase:") {
        return line;
    }
    scan_sase_tail_in_line(line, 0)
        .and_then(|tail| line.get(..tail.delimiter_start))
        .unwrap_or(line)
}

/// The draft with each inline `%sase:` marker and its recipe blanked.
///
/// The view keeps every byte offset and line ending, so completion can scan
/// it for marker positions. It is for reading only: text that goes back into
/// the draft must be sliced from the original. Split the original draft into
/// items first and pair them with this view through [`masked_item_view`],
/// because blanking a recipe can turn its line into a list header.
pub(crate) fn mask_inline_tails(raw: &str) -> Cow<'_, str> {
    if !raw.contains("%sase:") {
        return Cow::Borrowed(raw);
    }
    let mut bytes = raw.as_bytes().to_vec();
    for line in super::draft::split_physical_lines(raw) {
        if let Some(tail) = scan_sase_tail_in_line(line.text, line.start) {
            bytes[tail.delimiter_start..tail.line_end].fill(b' ');
        }
    }
    Cow::Owned(
        String::from_utf8(bytes).expect("SASE tail masking preserves UTF-8"),
    )
}

/// Keep an edit off the inline recipe that ends its line.
///
/// `range` is shortened to stop before the whitespace that separates the
/// recipe from the text ahead of it. A caret typed into that whitespace
/// stays inside the range, and at least one separator always survives. A
/// range that has nothing before the recipe to replace becomes an insertion
/// at that limit. `None` means the range starts inside the recipe, so no
/// safe edit exists.
pub(crate) fn edit_range_before_tail(
    raw: &str,
    range: (usize, usize),
    cursor: usize,
) -> Option<(usize, usize)> {
    if !raw.contains("%sase:") {
        return Some(range);
    }
    let (start, end) = range;
    let Some(before) = super::draft::split_physical_lines(raw)
        .into_iter()
        .find(|line| line.start <= start && start <= line.end)
        .and_then(|line| {
            let before = before_sase_tail(line.text);
            (before.len() < line.text.len()).then_some((line.start, before))
        })
    else {
        return Some(range);
    };
    let (line_start, before) = before;
    let mut limit = line_start + before.trim_end().len();
    if limit < cursor && cursor < line_start + before.len() {
        limit = cursor;
    }
    if start > limit {
        let nothing_before = start <= line_start + before.len();
        return (nothing_before || start == end).then_some((limit, limit));
    }
    Some((start, end.min(limit)))
}

pub(crate) fn masked_item_view<'a>(
    item: &CaptureItem<'a>,
    masked_source: &'a str,
) -> CaptureItem<'a> {
    let lines = item
        .lines
        .iter()
        .map(|line| super::model::ItemLine {
            raw: RawLine {
                text: &masked_source[line.raw.start..line.raw.end],
                start: line.raw.start,
                end: line.raw.end,
            },
            line_number: line.line_number,
        })
        .collect();
    CaptureItem {
        source: masked_source,
        index: item.index,
        start: item.start,
        end: item.end,
        line_start: item.line_start,
        line_end: item.line_end,
        lines,
        list: item.list.clone(),
        sase_fences: item.sase_fences.clone(),
        sase_recipe_lines: item.sase_recipe_lines.clone(),
    }
}

/// Ordered SASE-related operations or malformed gestures detected on one item.
#[derive(Debug, Clone)]
pub(crate) enum SaseGesture {
    Set(SaseBlockSet),
    Clear(SaseBlockClear),
    IncompleteToken { range: (usize, usize) },
    InvalidClearExtra { range: (usize, usize), raw: String },
}

impl SaseGesture {
    pub(crate) fn range(&self) -> (usize, usize) {
        match self {
            Self::Set(set) => set.block_range,
            Self::Clear(clear) => clear.range,
            Self::IncompleteToken { range }
            | Self::InvalidClearExtra { range, .. } => *range,
        }
    }

    pub(crate) fn start(&self) -> usize {
        self.range().0
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CollectedSaseItem {
    pub(crate) gestures: Vec<(SaseGesture, bool)>,
    pub(crate) orphan_fence: Option<(usize, usize)>,
}

impl CollectedSaseItem {
    pub(crate) fn is_empty(&self) -> bool {
        self.gestures.is_empty() && self.orphan_fence.is_none()
    }

    pub(crate) fn is_clear_only(&self) -> bool {
        self.gestures.len() == 1
            && matches!(self.gestures[0].0, SaseGesture::Clear(_))
    }
}

pub(crate) fn collect_sase_item(
    item: &CaptureItem<'_>,
    pre: &SasePreScan,
    directives: &[DirectiveOccurrence],
    machines: Option<&crate::native::config::MachinesPin>,
) -> CollectedSaseItem {
    let mut gestures: Vec<(SaseGesture, bool)> = Vec::new();
    let header_line_number = item.lines.first().map(|line| line.line_number);
    let mut orphan_fence = None;

    for tail in &pre.tails {
        let mut set = tail.clone().into_set();
        resolve_set_machine(&mut set, machines);
        gestures.push((SaseGesture::Set(set), tail.is_child));
    }

    for fence in &item.sase_fences {
        let is_orphan =
            match header_line_number {
                Some(header_ln) => fence.open_line_index < header_ln,
                None => true,
            } || item.list.as_ref().is_some_and(|list| list.ownerless);
        if is_orphan && orphan_fence.is_none() {
            orphan_fence = Some(fence.opener_range);
        }
        let mut set = fence.clone().into_set();
        resolve_set_machine(&mut set, machines);
        gestures.push((SaseGesture::Set(set), false));
    }

    for recipe in &item.sase_recipe_lines {
        let is_orphan =
            match header_line_number {
                Some(header_ln) => recipe.line_index < header_ln,
                None => true,
            } || item.list.as_ref().is_some_and(|list| list.ownerless);
        if is_orphan && orphan_fence.is_none() {
            orphan_fence = Some(recipe.marker_range);
        }
        gestures.push((recipe.clone().into_gesture(machines), false));
    }

    let first_line_start = item
        .lines
        .first()
        .map(|line| line.raw.start)
        .unwrap_or(item.start);
    for occ in directives {
        let span = occ.span();
        let is_child = span.start > first_line_start
            && !item
                .lines
                .first()
                .is_some_and(|parent| span.end <= parent.raw.end);
        match occ {
            DirectiveOccurrence::Complete {
                kind: DirectiveKind::SaseClear,
                span,
            } => {
                gestures.push((
                    SaseGesture::Clear(SaseBlockClear {
                        range: (span.start, span.end),
                    }),
                    is_child,
                ));
            }
            DirectiveOccurrence::Complete {
                kind: DirectiveKind::SaseIncomplete,
                span,
            } => {
                gestures.push((
                    SaseGesture::IncompleteToken {
                        range: (span.start, span.end),
                    },
                    is_child,
                ));
            }
            DirectiveOccurrence::Invalid {
                code, raw, span, ..
            } if *code == INVALID_SASE_BLOCK_CODE => {
                gestures.push((
                    SaseGesture::InvalidClearExtra {
                        range: (span.start, span.end),
                        raw: raw.clone(),
                    },
                    is_child,
                ));
            }
            _ => {}
        }
    }

    gestures.sort_by_key(|(gesture, _)| gesture.start());
    CollectedSaseItem {
        gestures,
        orphan_fence,
    }
}

fn resolve_set_machine(
    set: &mut SaseBlockSet,
    machines: Option<&crate::native::config::MachinesPin>,
) {
    let Some(machine_pin) = machines else {
        return;
    };
    // Only a word glued to the colon names a machine. After the separator
    // space every byte is recipe text, so `%sase: apollo disk is full`
    // stays prose.
    if set.syntax == SaseBlockSyntax::InlineTail
        && set
            .payload_lines
            .first()
            .is_none_or(|line| line.start != set.marker_range.1)
    {
        return;
    }
    let machines = match machine_pin {
        crate::native::config::MachinesPin::Unset => return,
        crate::native::config::MachinesPin::Configured(machines) => {
            machines.as_slice()
        }
        crate::native::config::MachinesPin::Invalid(message) => {
            let candidate = if set.syntax == SaseBlockSyntax::InlineTail {
                set.payload.chars().next().is_some_and(|first| {
                    !first.is_whitespace()
                        && !matches!(first, '#' | '%' | '+' | '{')
                })
            } else {
                set.machine.is_some()
            };
            if candidate {
                if set.syntax == SaseBlockSyntax::InlineTail
                    && let Some(line) = set.payload_lines.first()
                {
                    let token_end = set
                        .payload
                        .find(char::is_whitespace)
                        .unwrap_or(set.payload.len());
                    set.machine_range =
                        Some((line.start, line.start + token_end));
                }
                set.machine_error = Some(("config_invalid", message.clone()));
            }
            return;
        }
    };
    if set.syntax == SaseBlockSyntax::InlineTail {
        let Some(first) = set.payload.chars().next() else {
            return;
        };
        if first.is_whitespace() || matches!(first, '#' | '%' | '+' | '{') {
            return;
        }
        let token_end = set
            .payload
            .find(char::is_whitespace)
            .unwrap_or(set.payload.len());
        let token = &set.payload[..token_end];
        if token.is_empty() {
            return;
        }
        let Some(line) = set.payload_lines.first_mut() else {
            return;
        };
        let token_start = line.start;
        let token_finish = token_start + token_end;
        set.machine_range = Some((token_start, token_finish));
        if let Some(machine) = AgentMachine::written_as(machines, token) {
            set.machine = Some(machine.name.clone());
            let payload_offset = token_end
                + usize::from(
                    set.payload.as_bytes().get(token_end) == Some(&b' '),
                );
            set.payload = set.payload[payload_offset..].to_owned();
            line.start = token_start + payload_offset;
            set.payload_ranges = (line.start < line.end)
                .then_some(vec![(line.start, line.end)])
                .unwrap_or_default();
        } else if crate::native::sase_opener::machine_slug(token).is_some() {
            set.machine_error = Some((
                UNKNOWN_SASE_MACHINE_CODE,
                unknown_sase_machine_error(
                    token,
                    machines,
                    Some(&set.payload[token_end..]),
                ),
            ));
        }
    } else if let Some(name) = set.machine.as_deref() {
        if let Some(machine) = AgentMachine::written_as(machines, name) {
            set.machine = Some(machine.name.clone());
        } else {
            set.machine_error = Some((
                UNKNOWN_SASE_MACHINE_CODE,
                unknown_sase_machine_error(name, machines, None),
            ));
        }
    }
}

fn unknown_sase_machine_error(
    name: &str,
    machines: &[AgentMachine],
    suffix: Option<&str>,
) -> String {
    if let Some(suffix) = suffix
        && let Some(suggestion) = machines
            .iter()
            .map(|machine| machine.name.as_str())
            .min_by_key(|candidate| edit_distance(name, candidate))
        && edit_distance(name, suggestion) <= 2
    {
        return format!(
            "unknown SASE machine `{name}`; try `%sase:{suggestion}{suffix}`"
        );
    }
    let configured = machines
        .iter()
        .map(|machine| machine.name.as_str())
        .collect::<Vec<_>>();
    let choices = if configured.is_empty() {
        "no machines are configured".to_string()
    } else {
        format!("configured machines are {}", configured.join(", "))
    };
    format!("unknown SASE machine `{name}`; {choices}")
}

fn edit_distance(left: &str, right: &str) -> usize {
    let mut previous = (0..=right.chars().count()).collect::<Vec<_>>();
    for (row, left_char) in left.chars().enumerate() {
        let mut current = Vec::with_capacity(previous.len());
        current.push(row + 1);
        for (column, right_char) in right.chars().enumerate() {
            current.push(
                (previous[column + 1] + 1).min(current[column] + 1).min(
                    previous[column] + usize::from(left_char != right_char),
                ),
            );
        }
        previous = current;
    }
    *previous.last().unwrap_or(&left.len())
}

fn sase_tags_allow(task_tags: &[TaskTagIntent]) -> bool {
    task_tags.len() <= 1
        && task_tags
            .iter()
            .all(|tag| tag.name.as_str().eq_ignore_ascii_case(task_tags::AGENT))
}

fn sase_tag_names_allow(tag_names: &[&str]) -> bool {
    tag_names.len() <= 1
        && tag_names
            .iter()
            .all(|name| name.eq_ignore_ascii_case(task_tags::AGENT))
}

pub(crate) fn duplicate_sase_block_error() -> String {
    "write only one SASE block per item (`%sase:`, `%sase!`, or one child ` ```sase ` fence)".to_string()
}

pub(crate) fn unclosed_sase_block_error() -> String {
    "close the child ` ```sase ` block at its opening marker column".to_string()
}

pub(crate) fn empty_sase_block_error(syntax: SaseBlockSyntax) -> String {
    match syntax {
        SaseBlockSyntax::InlineTail => {
            "`%sase:` needs a non-empty SASE block payload — write `%sase!` to clear an existing block".to_string()
        }
        SaseBlockSyntax::ChildFence => {
            "child ` ```sase ` block cannot be empty — write `%sase!` to clear an existing block".to_string()
        }
    }
}

pub(crate) fn invalid_sase_opener_error() -> String {
    "write `sase` or `sase @machine` as the child fence info".to_string()
}

fn is_machine_only_set(set: &SaseBlockSet) -> bool {
    set.opener_valid
        && set.closed
        && set.payload.trim().is_empty()
        && set.machine.is_some()
}

fn empty_set_is_incomplete(
    set: &SaseBlockSet,
    allow_empty_sase_preload: bool,
) -> bool {
    set.payload.trim().is_empty()
        && !is_machine_only_set(set)
        && !is_allowed_empty_sase_preload(set, allow_empty_sase_preload)
}

pub(crate) fn incomplete_sase_token_error() -> String {
    "`%sase` is incomplete: write `%sase: <payload>` to set a SASE block, or `%sase!` to clear an existing one".to_string()
}

pub(crate) fn invalid_sase_clear_extra_error(raw: &str) -> String {
    format!(
        "`{raw}` is invalid: `%sase!` takes no payload — write standalone `%sase!` to clear, or `%sase: <payload>` to set"
    )
}

pub(crate) fn orphan_sase_block_error() -> String {
    "place a `%sase:` recipe line or child ` ```sase ` block after a task header, never alone or before the task header".to_string()
}

pub(crate) fn child_line_sase_error() -> String {
    "write `%sase:` or `%sase!` on its own line without a bullet or leading text, at the end of the task's first line, or as a child ` ```sase ` fence".to_string()
}

pub(crate) fn misplaced_sase_clear_error() -> String {
    "`%sase!` clears an existing task's SASE block: put it on one `@route+id` target, with only `%o:agent` and notes for that task beside it".to_string()
}

pub(crate) fn sase_machine_clear_error(machine: &str, default: &str) -> String {
    format!(
        "`%sase!` would remove machine `{machine}` from this `#agent` task and route it to the default machine `{default}`; re-address the task first"
    )
}

pub(crate) fn existing_task_sase_mix_error() -> String {
    "a SASE edit on `@route+id` shares its item only with `%o:agent` and notes for that task (a drawer, `#type`, or `&`/`*`/`~` link needs those notes) — put anything else in a separate capture item".to_string()
}

pub(crate) fn missing_new_task_title_for_sase_error() -> String {
    "add task title text before the SASE block, or use `@route+id` to edit an existing task".to_string()
}

pub(crate) fn unsupported_sase_shape_error() -> String {
    "SASE blocks only belong on new tasks or an existing `@route+id` task"
        .to_string()
}

pub(crate) fn multi_target_sase_error() -> String {
    "existing-task SASE edits require one explicit, unique `@route+id` target"
        .to_string()
}

/// Shared eligibility check for a marker-only `@route+id` SASE block edit.
/// An item that also files notes stays a sub-bullet and is judged by
/// [`notes_item_takes_sase`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn existing_target_sase_eligible(
    has_route: bool,
    has_block_id: bool,
    explicit_plus: bool,
    no_drawer: bool,
    empty_body: bool,
    no_children: bool,
    no_other_markers: bool,
    tag_names: &[&str],
) -> bool {
    has_route
        && has_block_id
        && explicit_plus
        && no_drawer
        && empty_body
        && no_children
        && no_other_markers
        && sase_tag_names_allow(tag_names)
}

/// Whether an `@route+id` item that files notes may also carry one recipe
/// edit. The notes themselves are checked by the notes form; this only keeps
/// out what never shares an item with a recipe: a tag other than `agent`,
/// `%f`, `%z`, and a schedule or priority spread over several notes. Strict
/// and editor parsing ask it the same question.
pub(crate) fn notes_item_takes_sase(
    single_note: bool,
    schedule_or_priority: bool,
    fresh_or_snooze: bool,
    tag_names: &[&str],
) -> bool {
    !fresh_or_snooze
        && (single_note || !schedule_or_priority)
        && sase_tag_names_allow(tag_names)
}

/// Whether a strict item files notes on an explicit `@route+id` target that
/// may also take a recipe edit.
fn strict_notes_item_takes_sase(parsed: &ParsedCaptureText) -> bool {
    crate::native::task_tag_policy::files_notes_on_existing_task(parsed)
        && notes_item_takes_sase(
            !parsed.body.trim().is_empty(),
            parsed.scheduled_offset.is_some()
                || parsed.priority_level.is_some(),
            parsed.fresh.is_some() || parsed.snooze.is_some(),
            &parsed
                .task_tags
                .iter()
                .map(|tag| tag.name.as_str())
                .collect::<Vec<_>>(),
        )
}

/// Strict-mode structural check for one parsed capture item carrying a SASE
/// scan result. Checks orphan fences, collisions (`duplicate_sase_block`),
/// malformed/incomplete submissions, child-line SASE tokens, misplaced clear,
/// and ineligible item kinds before any result can return.
fn is_allowed_empty_sase_preload(
    set: &SaseBlockSet,
    allow_empty_sase_preload: bool,
) -> bool {
    allow_empty_sase_preload
        && set.syntax == SaseBlockSyntax::InlineTail
        && set.closed
        && set.payload.trim().is_empty()
}

pub(crate) fn pre_check_strict_sase_item(
    scan: &CollectedSaseItem,
    parent_normalized_empty: bool,
    allow_empty_sase_preload: bool,
) -> Result<(), (&'static str, String)> {
    if scan.is_empty() {
        return Ok(());
    }
    if scan.gestures.len() >= 2 {
        return Err((DUPLICATE_SASE_BLOCK_CODE, duplicate_sase_block_error()));
    }
    if scan.orphan_fence.is_some() {
        return Err((INVALID_SASE_BLOCK_CODE, orphan_sase_block_error()));
    }
    let Some((gesture, is_child)) = scan.gestures.first() else {
        return Ok(());
    };
    if *is_child {
        return Err((INVALID_SASE_BLOCK_CODE, child_line_sase_error()));
    }
    match gesture {
        SaseGesture::InvalidClearExtra { raw, .. } => {
            Err((INVALID_SASE_BLOCK_CODE, invalid_sase_clear_extra_error(raw)))
        }
        SaseGesture::IncompleteToken { .. } => {
            Err((INCOMPLETE_SASE_BLOCK_CODE, incomplete_sase_token_error()))
        }
        SaseGesture::Clear(_) => {
            if parent_normalized_empty {
                Err((MISPLACED_SASE_CLEAR_CODE, misplaced_sase_clear_error()))
            } else {
                Ok(())
            }
        }
        SaseGesture::Set(set) => {
            if !set.opener_valid {
                return Err((
                    INVALID_SASE_OPENER_CODE,
                    invalid_sase_opener_error(),
                ));
            }
            if let Some((code, message)) = &set.machine_error {
                return Err((code, message.clone()));
            }
            if !set.closed {
                return Err((
                    UNCLOSED_SASE_BLOCK_CODE,
                    unclosed_sase_block_error(),
                ));
            }
            if empty_set_is_incomplete(set, allow_empty_sase_preload) {
                return Err((
                    INCOMPLETE_SASE_BLOCK_CODE,
                    empty_sase_block_error(set.syntax),
                ));
            }
            if parent_normalized_empty {
                return Err((
                    INVALID_SASE_BLOCK_CODE,
                    missing_new_task_title_for_sase_error(),
                ));
            }
            Ok(())
        }
    }
}

pub(crate) fn finalize_strict_sase_block(
    parsed: &mut ParsedCaptureText,
    item: &CaptureItem<'_>,
    scan: &CollectedSaseItem,
    forced_task: Option<&str>,
    forced_drawer: Option<&str>,
    allow_empty_sase_preload: bool,
) -> Result<(), (&'static str, String)> {
    if scan.is_empty() {
        return Ok(());
    }
    if scan.gestures.len() >= 2 {
        return Err((DUPLICATE_SASE_BLOCK_CODE, duplicate_sase_block_error()));
    }
    if scan.orphan_fence.is_some() {
        return Err((INVALID_SASE_BLOCK_CODE, orphan_sase_block_error()));
    }
    let Some((gesture, is_child)) = scan.gestures.first() else {
        return Ok(());
    };
    if *is_child {
        return Err((INVALID_SASE_BLOCK_CODE, child_line_sase_error()));
    }
    match gesture {
        SaseGesture::InvalidClearExtra { raw, .. } => {
            Err((INVALID_SASE_BLOCK_CODE, invalid_sase_clear_extra_error(raw)))
        }
        SaseGesture::IncompleteToken { .. } => {
            Err((INCOMPLETE_SASE_BLOCK_CODE, incomplete_sase_token_error()))
        }
        SaseGesture::Clear(clear) => match &parsed.kind {
            CaptureKind::TaskSaseBlock { .. } => {
                if parsed.route.is_none()
                    || forced_task.is_some()
                    || forced_drawer.is_some()
                    || !parsed.body.trim().is_empty()
                    || !parsed.sub_bullets.is_empty()
                    || !parsed.dependencies.is_empty()
                    || !parsed.blocked_tasks.is_empty()
                    || !parsed.relations.is_empty()
                    || parsed.type_marker.is_some()
                    || parsed.scheduled_offset.is_some()
                    || parsed.priority_level.is_some()
                    || parsed.fresh.is_some()
                    || parsed.snooze.is_some()
                    || parsed.clip.is_some()
                    || !sase_tags_allow(&parsed.task_tags)
                {
                    return Err((
                        MISPLACED_SASE_CLEAR_CODE,
                        misplaced_sase_clear_error(),
                    ));
                }
                parsed.sase_block = SaseBlockIntent::Clear(*clear);
                Ok(())
            }
            CaptureKind::SubBullet { .. }
                if forced_task.is_none()
                    && forced_drawer.is_none()
                    && strict_notes_item_takes_sase(parsed) =>
            {
                parsed.sase_block = SaseBlockIntent::Clear(*clear);
                Ok(())
            }
            _ => Err((MISPLACED_SASE_CLEAR_CODE, misplaced_sase_clear_error())),
        },
        SaseGesture::Set(set) => {
            if !set.opener_valid {
                return Err((
                    INVALID_SASE_OPENER_CODE,
                    invalid_sase_opener_error(),
                ));
            }
            if !set.closed {
                return Err((
                    UNCLOSED_SASE_BLOCK_CODE,
                    unclosed_sase_block_error(),
                ));
            }
            let files_notes = strict_notes_item_takes_sase(parsed);
            let allow_empty = (files_notes
                || matches!(&parsed.kind, CaptureKind::TaskSaseBlock { .. }))
                && is_allowed_empty_sase_preload(set, allow_empty_sase_preload);
            if set.payload.trim().is_empty()
                && !is_machine_only_set(set)
                && !allow_empty
            {
                return Err((
                    INCOMPLETE_SASE_BLOCK_CODE,
                    empty_sase_block_error(set.syntax),
                ));
            }
            if forced_task.is_some() || forced_drawer.is_some() {
                return Err((
                    UNSUPPORTED_SASE_BLOCK_CODE,
                    unsupported_sase_shape_error(),
                ));
            }
            match &parsed.kind {
                CaptureKind::TaskSaseBlock { .. } => {
                    if parsed.route.is_none()
                        || !parsed.body.trim().is_empty()
                        || !parsed.sub_bullets.is_empty()
                        || !parsed.dependencies.is_empty()
                        || !parsed.blocked_tasks.is_empty()
                        || !parsed.relations.is_empty()
                        || parsed.type_marker.is_some()
                        || parsed.scheduled_offset.is_some()
                        || parsed.priority_level.is_some()
                        || parsed.fresh.is_some()
                        || parsed.snooze.is_some()
                        || parsed.clip.is_some()
                        || !sase_tags_allow(&parsed.task_tags)
                    {
                        return Err((
                            UNSUPPORTED_SASE_BLOCK_CODE,
                            existing_task_sase_mix_error(),
                        ));
                    }
                }
                CaptureKind::Task | CaptureKind::TaskWithBlockId { .. } => {
                    if parsed.body.trim().is_empty()
                        || body_is_bare_route_only(
                            parsed.route.as_deref(),
                            &parsed.body,
                        )
                    {
                        return Err((
                            INVALID_SASE_BLOCK_CODE,
                            missing_new_task_title_for_sase_error(),
                        ));
                    }
                }
                CaptureKind::Pomodoro {
                    start: None,
                    close: None,
                    ..
                } if !parsed.body.trim().is_empty() => {}
                CaptureKind::NotePull { .. } => {
                    return Err((
                        INVALID_SASE_BLOCK_CODE,
                        missing_new_task_title_for_sase_error(),
                    ));
                }
                CaptureKind::SubBullet { .. } if files_notes => {}
                CaptureKind::SubBullet { .. } | CaptureKind::TaskTag { .. } => {
                    // Any other `@route+id` that stayed `SubBullet` / `TaskTag`
                    // mixed the recipe with something that is not a note.
                    let _ = item;
                    return Err((
                        UNSUPPORTED_SASE_BLOCK_CODE,
                        existing_task_sase_mix_error(),
                    ));
                }
                _ => {
                    return Err((
                        UNSUPPORTED_SASE_BLOCK_CODE,
                        unsupported_sase_shape_error(),
                    ));
                }
            }
            parsed.sase_block = SaseBlockIntent::Set(set.clone());
            Ok(())
        }
    }
}

/// Editor-side validation & span emission for one parsed item carrying a SASE
/// scan result. Attaches `item.sase_block`, emits `SpanKind::SaseBlockPayload`
/// for payload lines (including empty lines and incomplete/open fences when present),
/// and adds exact diagnostics or editor `Need`s for collisions, incomplete
/// input, open fences, misplaced clear, and ineligible item shapes.
pub(crate) fn finalize_editor_sase_block(
    parsed: &mut EditorItemParse,
    item: &CaptureItem<'_>,
    scan: &CollectedSaseItem,
    emit_payload_spans: bool,
    tag_names: &[&str],
) {
    if scan.is_empty() {
        return;
    }

    if scan.gestures.len() >= 2 {
        let range = scan.gestures[1].0.range();
        push_unique_diag(
            &mut parsed.diagnostics,
            Diagnostic {
                severity: Severity::Error,
                code: DUPLICATE_SASE_BLOCK_CODE,
                message: duplicate_sase_block_error(),
                range: Some(range),
                rewrite: None,
            },
        );
        for (gesture, _) in &scan.gestures {
            push_sase_directive_marker_span(parsed, gesture);
        }
        return;
    }

    if let Some(range) = scan.orphan_fence {
        push_unique_diag(
            &mut parsed.diagnostics,
            Diagnostic {
                severity: Severity::Error,
                code: INVALID_SASE_BLOCK_CODE,
                message: orphan_sase_block_error(),
                range: Some(range),
                rewrite: None,
            },
        );
        for (gesture, _) in &scan.gestures {
            push_sase_directive_marker_span(parsed, gesture);
        }
        parsed.mode = EditorMode::Incomplete;
        return;
    }

    let Some((gesture, is_child)) = scan.gestures.first() else {
        return;
    };

    if *is_child {
        let rewrite =
            child_bullet_sase_rewrite(parsed, item, gesture, tag_names);
        push_unique_diag(
            &mut parsed.diagnostics,
            Diagnostic {
                severity: Severity::Error,
                code: INVALID_SASE_BLOCK_CODE,
                message: child_line_sase_error(),
                range: Some(gesture.range()),
                rewrite,
            },
        );
        push_sase_directive_marker_span(parsed, gesture);
        return;
    }

    match gesture {
        SaseGesture::InvalidClearExtra { range, raw } => {
            push_unique_diag(
                &mut parsed.diagnostics,
                Diagnostic {
                    severity: Severity::Error,
                    code: INVALID_SASE_BLOCK_CODE,
                    message: invalid_sase_clear_extra_error(raw),
                    range: Some(*range),
                    rewrite: None,
                },
            );
            push_sase_directive_marker_span(parsed, gesture);
        }
        SaseGesture::IncompleteToken { .. } => {
            if !parsed.needs.contains(&Need::SaseBlock) {
                parsed.needs.push(Need::SaseBlock);
            }
            parsed.mode = EditorMode::Incomplete;
            push_sase_directive_marker_span(parsed, gesture);
        }
        SaseGesture::Clear(clear) => {
            if editor_existing_target_sase_eligible(parsed, tag_names) {
                parsed.sase_block = SaseBlockIntent::Clear(*clear);
            } else {
                let (code, message) = if editor_targets_several_tasks(parsed) {
                    (UNSUPPORTED_SASE_BLOCK_CODE, multi_target_sase_error())
                } else {
                    (MISPLACED_SASE_CLEAR_CODE, misplaced_sase_clear_error())
                };
                push_unique_diag(
                    &mut parsed.diagnostics,
                    Diagnostic {
                        severity: Severity::Error,
                        code,
                        message,
                        range: Some(clear.range),
                        rewrite: None,
                    },
                );
            }
            push_sase_directive_marker_span(parsed, gesture);
        }
        SaseGesture::Set(set) => {
            push_sase_machine_span(parsed, set);
            if !set.opener_valid {
                push_unique_diag(
                    &mut parsed.diagnostics,
                    Diagnostic {
                        severity: Severity::Error,
                        code: INVALID_SASE_OPENER_CODE,
                        message: invalid_sase_opener_error(),
                        range: Some(set.marker_range),
                        rewrite: None,
                    },
                );
                push_sase_directive_marker_span(parsed, gesture);
                return;
            }
            if let Some((code, message)) = &set.machine_error {
                push_unique_diag(
                    &mut parsed.diagnostics,
                    Diagnostic {
                        severity: Severity::Error,
                        code,
                        message: message.clone(),
                        range: set.machine_range,
                        rewrite: None,
                    },
                );
                push_sase_directive_marker_span(parsed, gesture);
                return;
            }
            if emit_payload_spans {
                for line in &set.payload_lines {
                    parsed.spans.push(Span {
                        start: line.start,
                        end: line.end,
                        kind: SpanKind::SaseBlockPayload,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
            }
            // Carry the typed `Set` intent even on unclosed fences or empty
            // pending input so editor feedback can inspect typed payload ranges.
            parsed.sase_block = SaseBlockIntent::Set(set.clone());

            let eligible_shape =
                editor_shape_allows_sase_set(parsed, item, tag_names);
            if !eligible_shape {
                let (code, message) = match parsed.mode {
                    _ if editor_targets_several_tasks(parsed) => {
                        (UNSUPPORTED_SASE_BLOCK_CODE, multi_target_sase_error())
                    }
                    EditorMode::NotePull => (
                        INVALID_SASE_BLOCK_CODE,
                        missing_new_task_title_for_sase_error(),
                    ),
                    EditorMode::Task
                        if parsed.body.trim().is_empty()
                            || body_is_bare_route_only(
                                parsed.route.as_deref(),
                                &parsed.body,
                            ) =>
                    {
                        (
                            INVALID_SASE_BLOCK_CODE,
                            missing_new_task_title_for_sase_error(),
                        )
                    }
                    EditorMode::TaskSaseBlock
                    | EditorMode::SubBullet
                    | EditorMode::TaskTag => (
                        UNSUPPORTED_SASE_BLOCK_CODE,
                        existing_task_sase_mix_error(),
                    ),
                    _ => (
                        UNSUPPORTED_SASE_BLOCK_CODE,
                        unsupported_sase_shape_error(),
                    ),
                };
                push_unique_diag(
                    &mut parsed.diagnostics,
                    Diagnostic {
                        severity: Severity::Error,
                        code,
                        message,
                        range: Some(set.marker_range),
                        rewrite: None,
                    },
                );
            }

            if !set.closed {
                if !parsed.needs.contains(&Need::SaseBlockClose) {
                    parsed.needs.push(Need::SaseBlockClose);
                }
                parsed.mode = EditorMode::Incomplete;
            } else if set.payload.trim().is_empty() && set.machine.is_none() {
                if !parsed.needs.contains(&Need::SasePayload) {
                    parsed.needs.push(Need::SasePayload);
                }
                parsed.mode = EditorMode::Incomplete;
            }
            push_sase_directive_marker_span(parsed, gesture);
            parsed.spans.sort_by_key(|span| (span.start, span.end));
        }
    }
}

fn sase_directive_marker_range(
    gesture: &SaseGesture,
) -> Option<(usize, usize)> {
    match gesture {
        SaseGesture::Set(set) if set.syntax == SaseBlockSyntax::InlineTail => {
            Some(set.marker_range)
        }
        SaseGesture::Set(_) => None,
        SaseGesture::Clear(clear) => Some(clear.range),
        SaseGesture::IncompleteToken { range }
        | SaseGesture::InvalidClearExtra { range, .. } => Some(*range),
    }
}

fn push_sase_directive_marker_span(
    parsed: &mut EditorItemParse,
    gesture: &SaseGesture,
) {
    let Some((start, end)) = sase_directive_marker_range(gesture) else {
        return;
    };
    if start >= end {
        return;
    }
    if parsed.spans.iter().any(|span| {
        span.kind == SpanKind::Directive
            && span.start == start
            && span.end == end
    }) {
        return;
    }
    parsed.spans.push(Span {
        start,
        end,
        kind: SpanKind::Directive,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    });
    parsed.spans.sort_by_key(|span| (span.start, span.end));
}

fn push_sase_machine_span(parsed: &mut EditorItemParse, set: &SaseBlockSet) {
    if let Some((start, end)) = set.machine_range {
        parsed.spans.push(Span {
            start,
            end,
            kind: SpanKind::SaseMachine,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
}

fn editor_shape_allows_sase_set(
    parsed: &EditorItemParse,
    item: &CaptureItem<'_>,
    tag_names: &[&str],
) -> bool {
    if item.list.as_ref().is_some_and(|list| {
        list.kind != super::model::ListKind::Tasks || list.ownerless
    }) {
        return false;
    }
    if editor_targets_several_tasks(parsed) {
        return false;
    }
    match parsed.mode {
        EditorMode::TaskSaseBlock | EditorMode::SubBullet => {
            editor_existing_target_sase_eligible(parsed, tag_names)
        }
        EditorMode::Incomplete if parsed.has_plus_target() => {
            editor_existing_target_sase_eligible(parsed, tag_names)
        }
        EditorMode::Task => {
            !parsed.body.trim().is_empty()
                && !body_is_bare_route_only(
                    parsed.route.as_deref(),
                    &parsed.body,
                )
        }
        EditorMode::PomodoroTask => {
            parsed.pomodoro_start.is_none()
                && parsed.pomodoro_close.is_none()
                && !parsed.body.trim().is_empty()
        }
        EditorMode::Incomplete => {
            // An incomplete new-task item (e.g. partial `@ro` or `@work Fix #`)
            // can still host a SASE block while typing unless it has neither
            // title text nor a partial route/target selector.
            !parsed.body.trim().is_empty()
                || parsed.needs.iter().any(|need| {
                    matches!(
                        need,
                        Need::Route
                            | Need::BlockId
                            | Need::Task
                            | Need::Directive
                    )
                })
        }
        _ => false,
    }
}

/// A run of existing tasks: a recipe edit takes exactly one of them.
fn editor_targets_several_tasks(parsed: &EditorItemParse) -> bool {
    parsed.targets.len() > 1 && parsed.block_id.is_some()
}

fn editor_existing_target_sase_eligible(
    parsed: &EditorItemParse,
    tag_names: &[&str],
) -> bool {
    if parsed.route.is_none()
        || parsed.block_id.is_none()
        || !parsed.targets.is_empty()
    {
        return false;
    }
    match parsed.mode {
        EditorMode::TaskSaseBlock => {
            parsed.section.is_none()
                && parsed.body.trim().is_empty()
                && parsed.sub_bullets.is_empty()
                && parsed.dependencies.is_empty()
                && parsed.blocked_tasks.is_empty()
                && parsed.relations.is_empty()
                && !editor_has_disallowed_existing_sase_span(&parsed.spans)
                && sase_tag_names_allow(tag_names)
        }
        // The notes form checks its own notes; an item that is still being
        // typed (`- #`, `%o:`) is not judged for the notes it lacks.
        EditorMode::SubBullet | EditorMode::Incomplete => {
            (parsed.mode == EditorMode::Incomplete || parsed.files_notes())
                && parsed.has_plus_target()
                && !parsed.has_span(|kind| {
                    matches!(
                        kind,
                        SpanKind::TaskToggleExplicitToggle
                            | SpanKind::PomodoroStart
                            | SpanKind::PomodoroClose
                    )
                })
                && notes_item_takes_sase(
                    !parsed.body.trim().is_empty(),
                    parsed.has_span(|kind| {
                        matches!(kind, SpanKind::Schedule | SpanKind::Priority)
                    }),
                    parsed.has_span(|kind| {
                        matches!(kind, SpanKind::Fresh | SpanKind::Snooze)
                    }),
                    tag_names,
                )
        }
        _ => false,
    }
}

fn editor_has_disallowed_existing_sase_span(spans: &[Span]) -> bool {
    let has_bad_kind = spans.iter().any(|span| {
        matches!(
            span.kind,
            SpanKind::TaskType
                | SpanKind::Schedule
                | SpanKind::Priority
                | SpanKind::Fresh
                | SpanKind::Snooze
                | SpanKind::Directive
                | SpanKind::DependencySigil
                | SpanKind::BlockedTaskSigil
                | SpanKind::RelationSigil
                | SpanKind::PomodoroStart
                | SpanKind::PomodoroClose
                | SpanKind::Drawer
        )
    });
    let sigil_without_tag = spans
        .iter()
        .filter(|span| span.kind == SpanKind::TaskTagSigil)
        .any(|sigil| {
            !spans.iter().any(|tag| {
                tag.kind == SpanKind::TaskTag && sigil.end == tag.start
            })
        });
    has_bad_kind || sigil_without_tag
}

fn body_is_bare_route_only(route: Option<&str>, body: &str) -> bool {
    let trimmed = body.trim();
    route.is_none()
        && !trimmed.is_empty()
        && super::draft::detect_list_header(&RawLine {
            text: trimmed,
            start: 0,
            end: trimmed.len(),
        })
        .is_some()
}

fn child_bullet_sase_rewrite(
    parsed: &EditorItemParse,
    item: &CaptureItem<'_>,
    gesture: &SaseGesture,
    tag_names: &[&str],
) -> Option<DiagnosticRewrite> {
    let eligible = match gesture {
        SaseGesture::Set(_) | SaseGesture::IncompleteToken { .. } => {
            editor_shape_allows_sase_set(parsed, item, tag_names)
        }
        SaseGesture::Clear(_) => {
            editor_existing_target_sase_eligible(parsed, tag_names)
        }
        SaseGesture::InvalidClearExtra { .. } => false,
    };
    if !eligible {
        return None;
    }
    let gesture_start = gesture.range().0;
    // Never touch the item's first line (including a first-level task bullet in
    // an `@route` list): only a child bullet whose body starts right at the
    // SASE marker gets the recipe-line fix.
    let child_line = item.lines.iter().skip(1).find(|line| {
        line.raw.start <= gesture_start && gesture_start <= line.raw.end
    })?;
    let super::draft::AuthoredLineClass::Item(authored) =
        super::draft::classify_authored_line(child_line.raw)
    else {
        return None;
    };
    if authored.body_start != gesture_start {
        return None;
    }
    let first_line = super::draft::split_physical_lines(item.source)
        .into_iter()
        .find(|line| item.start >= line.start && item.start <= line.end)?;
    Some(DiagnosticRewrite {
        start: child_line.raw.start,
        end: authored.body_start,
        replacement: recipe_line_indent(first_line.text),
        label: "Make recipe line".to_string(),
    })
}

fn push_unique_diag(diagnostics: &mut Vec<Diagnostic>, diagnostic: Diagnostic) {
    if !diagnostics.iter().any(|existing| {
        existing.code == diagnostic.code && existing.range == diagnostic.range
    }) {
        diagnostics.push(diagnostic);
    }
}
