//! Special Pomodoro item parsing for the editor view.

use super::bare_name::*;
use super::close_log::*;
use super::close_selection::*;
use super::draft::*;
use super::editor_model::*;
use super::editor_parse::*;
use super::item::*;
use super::markers::*;
use super::model::*;
use super::pomodoro_literal::opens_exact_name;
use super::start_selection::*;
use super::tokens::*;

/// Whole-item session operator for the live editor: one sign resizes,
/// two signs shift. A same-line chain has already been split into
/// single-token items upstream in `draft.rs`. Mirrors
/// [`parse_pomodoro_adjust_item`]'s execution
/// grammar but never fails: an exact operator reports `pomodoro_adjust`
/// or `pomodoro_shift` with a span covering only the token and an additive
/// spec (a bare sign is one unit, never incomplete), and zero/overflow/
/// shape near misses report the family mode plus an
/// `invalid_pomodoro_adjustment` / `invalid_pomodoro_shift` diagnostic
/// instead of becoming a task. Purely lexical: it never guesses current
/// ledger times.
pub(super) fn parse_editor_adjust_item<'a>(
    item: &CaptureItem<'a>,
) -> Option<EditorItemOutcome<'a>> {
    let parent = item.lines.first().expect("nonempty item");
    let parent_text = parent.raw.text;
    let parent_trimmed = parent_text.trim();
    let (operator, digits, prefix_len) =
        session_operator_token(parent_trimmed)?;
    let leading = parent_text.len() - parent_text.trim_start().len();
    let token_start = parent.raw.start + leading;
    let token_end = token_start + prefix_len;
    let (mode, span_kind, shape_message, overflow_message, zero_message, code) =
        match operator {
            SessionOperator::Resize { .. } => (
                EditorMode::PomodoroAdjust,
                SpanKind::PomodoroAdjust,
                POMODORO_ADJUST_SHAPE_ERROR,
                POMODORO_ADJUST_OVERFLOW_ERROR,
                POMODORO_ADJUST_ZERO_ERROR,
                "invalid_pomodoro_adjustment",
            ),
            SessionOperator::Shift { .. } => (
                EditorMode::PomodoroShift,
                SpanKind::PomodoroShift,
                POMODORO_SHIFT_SHAPE_ERROR,
                POMODORO_SHIFT_OVERFLOW_ERROR,
                POMODORO_SHIFT_ZERO_ERROR,
                "invalid_pomodoro_shift",
            ),
        };
    let span = Span {
        start: token_start,
        end: token_end,
        kind: span_kind,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    };
    let exact = parent_trimmed.len() == prefix_len && item.lines.len() == 1;
    if !exact {
        if digits.is_empty()
            && !(parent_trimmed.len() == prefix_len && item.lines.len() > 1)
        {
            return None;
        }
        return Some(editor_operator_outcome(
            item,
            parent_trimmed,
            mode,
            span,
            code,
            shape_message,
            Some((item.start, item.end)),
        ));
    }
    let units = if digits.is_empty() {
        1
    } else {
        match digits.parse::<u64>() {
            Ok(units) => units,
            Err(_) => {
                return Some(editor_operator_outcome(
                    item,
                    parent_trimmed,
                    mode,
                    span,
                    code,
                    overflow_message,
                    Some((token_start, token_end)),
                ));
            }
        }
    };
    if units == 0 {
        return Some(editor_operator_outcome(
            item,
            parent_trimmed,
            mode,
            span,
            code,
            zero_message,
            Some((token_start, token_end)),
        ));
    }
    let raw = parent_trimmed.to_string();
    let (pomodoro_adjust, pomodoro_shift) = match operator {
        SessionOperator::Resize { plus } => (
            Some(PomodoroAdjustSpec {
                raw: raw.clone(),
                plus,
                units,
            }),
            None,
        ),
        SessionOperator::Shift { later } => (
            None,
            Some(PomodoroShiftSpec {
                raw: raw.clone(),
                later,
                units,
            }),
        ),
    };
    Some(EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: raw,
            mode,
            route: None,
            section: None,
            block_id: None,
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust,
            pomodoro_shift,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans: vec![span],
            diagnostics: Vec::new(),
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    })
}

/// Build an operator near-miss outcome: the family mode, the token span,
/// and one diagnostic, with no spec.
pub(super) fn editor_operator_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    mode: EditorMode,
    span: Span,
    code: &'static str,
    message: &str,
    range: Option<(usize, usize)>,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode,
            route: None,
            section: None,
            block_id: None,
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans: vec![span],
            diagnostics: vec![Diagnostic {
                severity: Severity::Error,
                code,
                message: message.to_string(),
                range,
                rewrite: None,
            }],
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// Build a whole-item start near-miss outcome: `pomodoro_start` mode, the
/// token span, and one `invalid_pomodoro_start` diagnostic, with no spec.
pub(super) fn editor_start_invalid_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    span: Span,
    message: String,
    range: Option<(usize, usize)>,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode: EditorMode::PomodoroStart,
            route: None,
            section: None,
            block_id: None,
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans: vec![span],
            diagnostics: vec![Diagnostic {
                severity: Severity::Error,
                code: "invalid_pomodoro_start",
                message,
                range,
                rewrite: None,
            }],
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// Whole-item `=<X>#name` / `=name` named start for the live editor. Mirrors
/// the named-start branch of [`parse_pomodoro_equals_item`] but never fails:
/// an exact token reports `pomodoro_start` with its spec, `section` set to
/// the typed selector, a `pomodoro_start` span over `=<X>` (just `=` when
/// bare) plus a `pomodoro_name` span over the name bytes only (the `#` is
/// in no span), while an empty hash name reports `incomplete` needing
/// `pomodoro_name` with the partial spec and an `interactive_placeholder`
/// span over `#`. A bare token never emits that placeholder. A near miss
/// reports `pomodoro_start` plus one `invalid_pomodoro_start` diagnostic
/// reusing the execution texts: E2/E3 over the name, E4 over the extra
/// text or child line, overflow over `=<X>`. Purely lexical: it never
/// guesses current ledger times.
///
/// A trailing `~<K>` drop part claims the item like a counted token. When
/// present, the `pomodoro_start` span covers only `=<X>`, a
/// `pomodoro_start_drop` span covers `~<K>` including the `~`, and the
/// `pomodoro_start` spec carries the sorted list. A dangling `~`/`,`
/// reports `incomplete` needing `pomodoro_start_task` with the partial spec
/// and an `interactive_placeholder` span over the separator.
pub(super) fn parse_editor_named_start_item<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    suffix: String,
    name: String,
    is_literal: bool,
    len: usize,
    drop: Option<(usize, String)>,
    timing: Option<(usize, String)>,
    spelling: NameSpelling,
) -> Option<EditorItemOutcome<'a>> {
    let parent = item.lines.first().expect("nonempty item");
    let leading = parent.raw.text.len() - parent.raw.text.trim_start().len();
    let token_start = parent.raw.start + leading;
    let prefix_len = 1 + suffix.len();
    let name_start =
        token_start + named_start_name_offset(suffix.len(), spelling);
    // A literal's span covers its quotes: use the typed length rather
    // than the canonical name's.
    let typed_name_len = if is_literal {
        parent_trimmed
            .get(name_start - token_start..)
            .and_then(|after| {
                super::pomodoro_literal::lex_exact_name_after_hash(
                    after,
                    after.len(),
                )
            })
            .filter(|lex| lex.complete)
            .map(|lex| lex.literal_len)
    } else {
        None
    };
    let name_end = name_start + typed_name_len.unwrap_or(name.len());
    let mut spans = vec![Span {
        start: token_start,
        end: token_start + prefix_len,
        kind: SpanKind::PomodoroStart,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    }];
    if name.is_empty() {
        // Bare tokens never have an empty name; only `=#` uses the
        // placeholder over `#`.
        if spelling == NameSpelling::Hash {
            let hash_start = token_start + prefix_len;
            spans.push(Span {
                start: hash_start,
                end: hash_start + 1,
                kind: SpanKind::InteractivePlaceholder,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        }
    } else {
        spans.push(Span {
            start: name_start,
            end: name_end,
            kind: SpanKind::PomodoroName,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
    let token_text = parent_trimmed.get(..len).unwrap_or(parent_trimmed);
    let drop_text = drop.as_ref().map(|(_, text)| text.as_str());
    let timing_text = timing.as_ref().map(|(_, text)| text.as_str());
    if let Some(message) = super::item::retired_at_start_error(
        token_text,
        &suffix,
        Some(&name),
        Some(spelling),
        is_literal,
        drop_text,
        timing.as_ref(),
    ) {
        let range = timing.as_ref().map(|(offset, text)| {
            (token_start + offset, token_start + offset + 1 + text.len())
        });
        return Some(editor_named_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            range,
        ));
    }
    if is_literal
        && let Some(message) =
            super::item::retired_literal_trailing_timing_error(
                token_text,
                &suffix,
                drop_text,
                timing.as_ref(),
            )
    {
        let range = timing.as_ref().map(|(offset, text)| {
            (token_start + offset, token_start + offset + text.len())
        });
        return Some(editor_named_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            range,
        ));
    }
    let first_opt = drop
        .as_ref()
        .map(|(offset, _)| *offset)
        .into_iter()
        .chain(timing.as_ref().map(|(offset, _)| *offset))
        .min();
    let token_without_parts = match first_opt {
        Some(offset) => token_text.get(..offset).unwrap_or(token_text),
        None => token_text,
    };
    let token_without_drop = token_without_parts;
    // Lex the drop part with absolute offsets, mirroring execution's
    // message and range byte for byte.
    enum DropLex {
        None,
        Valid(Vec<u32>, (usize, usize)),
        Incomplete(Vec<u32>, Option<(usize, usize)>, (usize, usize), char),
        Invalid(String, (usize, usize)),
    }
    let drop_lex = match drop.as_ref() {
        None => DropLex::None,
        Some((drop_offset, after_tilde)) => {
            let base = token_start + drop_offset + 1;
            match lex_start_drop(after_tilde, base, token_text) {
                Ok(StartDropOutcome::Valid(lex)) => {
                    DropLex::Valid(lex.drop, lex.drop_range)
                }
                Ok(StartDropOutcome::Incomplete(incomplete)) => {
                    DropLex::Incomplete(
                        incomplete.drop,
                        incomplete.drop_range,
                        incomplete.separator_range,
                        incomplete.separator,
                    )
                }
                Err(error) => DropLex::Invalid(error.message, error.range),
            }
        }
    };
    let exact = parent_trimmed.len() == len && item.lines.len() == 1;
    if exact {
        if name.is_empty() {
            // `=<X>#` is an editing state, never a mistake — unless a drop
            // or timing part was typed (`=#~2`, `=#@3`), which reports the
            // empty-name error.
            if drop.is_some() || timing.is_some() {
                let (message, range) = named_start_token_diagnostic(
                    token_without_drop,
                    &suffix,
                    &name,
                    drop_text,
                    timing_text,
                    NamedStartOffsets {
                        token_start,
                        prefix_len,
                        name_start,
                        name_end,
                        timing_offset: timing
                            .as_ref()
                            .map(|(offset, _)| *offset),
                        spelling,
                    },
                    is_literal,
                )
                .expect("empty name errors");
                return Some(editor_named_invalid_outcome(
                    item,
                    parent_trimmed,
                    spans,
                    message,
                    Some(range),
                ));
            }
            return Some(editor_named_incomplete_outcome(
                item,
                parent_trimmed,
                spans,
                parse_pomodoro_start_suffix(&suffix).ok(),
            ));
        }
        if let Some((message, range)) = named_start_token_diagnostic(
            token_without_drop,
            &suffix,
            &name,
            drop_text,
            timing_text,
            NamedStartOffsets {
                token_start,
                prefix_len,
                name_start,
                name_end,
                timing_offset: timing.as_ref().map(|(offset, _)| *offset),
                spelling,
            },
            is_literal,
        ) {
            return Some(editor_named_invalid_outcome(
                item,
                parent_trimmed,
                spans,
                message,
                Some(range),
            ));
        }
        if let Some(message) = named_timing_twice_error(
            token_text,
            &suffix,
            &name,
            timing.as_ref().map(|(_, text)| text.as_str()),
            drop_text,
        ) {
            let range = timing.as_ref().map(|(offset, text)| {
                (token_start + offset, token_start + offset + text.len())
            });
            return Some(editor_named_invalid_outcome(
                item,
                parent_trimmed,
                spans,
                message,
                range,
            ));
        }
        let effective = super::item::effective_start_timing(&suffix, &timing);
        let mut spec = parse_pomodoro_start_suffix(&effective)
            .expect("named token checked before spec");
        // Trailing X receives its own start span, separate from the name.
        if let Some((timing_offset, timing_after)) = timing.as_ref() {
            let start = token_start + timing_offset;
            let end = start + timing_after.len();
            spans.push(Span {
                start,
                end,
                kind: SpanKind::PomodoroStart,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            spans.sort_by_key(|span| span.start);
        }
        match drop_lex {
            DropLex::None => {
                return Some(editor_named_valid_outcome(
                    item,
                    parent_trimmed,
                    spans,
                    spec,
                    name,
                ));
            }
            DropLex::Valid(list, range) => {
                spec.drop = list;
                spans.push(Span {
                    start: range.0,
                    end: range.1,
                    kind: SpanKind::PomodoroStartDrop,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                return Some(editor_named_valid_outcome(
                    item,
                    parent_trimmed,
                    spans,
                    spec,
                    name,
                ));
            }
            DropLex::Incomplete(list, drop_range, sep_range, sep) => {
                spec.drop = list;
                if let Some(range) = drop_range {
                    spans.push(Span {
                        start: range.0,
                        end: range.1,
                        kind: SpanKind::PomodoroStartDrop,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                spans.push(Span {
                    start: sep_range.0,
                    end: sep_range.1,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                return Some(editor_start_drop_incomplete_outcome(
                    item,
                    parent_trimmed,
                    spans,
                    spec,
                    Some(name),
                    sep,
                ));
            }
            DropLex::Invalid(message, range) => {
                return Some(editor_named_invalid_outcome(
                    item,
                    parent_trimmed,
                    spans,
                    message,
                    Some(range),
                ));
            }
        }
    }
    // Extra text or child lines: a broken token reports its own diagnostic
    // first (E1 through E3, or overflow), exactly like execution.
    let has_extra = parent_trimmed.len() > len;
    if name.is_empty()
        && has_extra
        && let Some(message) = named_nospace_error(&suffix, parent_trimmed, len)
    {
        return Some(editor_named_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            Some(extra_text_range(token_start, parent_trimmed, len)),
        ));
    }
    if let Some((message, range)) = named_start_token_diagnostic(
        token_without_drop,
        &suffix,
        &name,
        drop_text,
        timing_text,
        NamedStartOffsets {
            token_start,
            prefix_len,
            name_start,
            name_end,
            timing_offset: timing.as_ref().map(|(offset, _)| *offset),
            spelling,
        },
        is_literal,
    ) {
        let range = if name.is_empty() && !has_extra {
            // `=<X>#` with child lines only: the child line is the range,
            // matching the unnamed start's child-line policy.
            let child = &item.lines[1];
            Some((child.raw.start, child.raw.end))
        } else {
            Some(range)
        };
        return Some(editor_named_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            range,
        ));
    }
    if has_extra
        && let Some(message) =
            second_equals_timing_error(parent_trimmed, len, &name, drop_text)
    {
        return Some(editor_named_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            Some(extra_text_range(token_start, parent_trimmed, len)),
        ));
    }
    if has_extra
        && let Some((message, (start, end))) =
            glued_timing_diagnostic(parent_trimmed, len, &suffix)
    {
        return Some(editor_named_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            Some((token_start + start, token_start + end)),
        ));
    }
    if let Some(message) = named_timing_twice_error(
        token_text,
        &suffix,
        &name,
        timing.as_ref().map(|(_, text)| text.as_str()),
        drop_text,
    ) {
        let range = timing.as_ref().map(|(offset, text)| {
            (token_start + offset, token_start + offset + text.len())
        });
        return Some(editor_named_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            range,
        ));
    }
    // A broken drop list reports its own error first, exactly like
    // execution. A dangling separator with extra text falls through to
    // the no-spaces hint or the shape error, like closes.
    if let DropLex::Invalid(message, range) = drop_lex {
        return Some(editor_named_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            Some(range),
        ));
    }
    if has_extra {
        let nospace: String = parent_trimmed.split_whitespace().collect();
        if super::item::spaceless_start_drop_is_valid(&nospace) {
            if super::item::spaceless_extra_is_timing(parent_trimmed, len) {
                return Some(editor_named_invalid_outcome(
                    item,
                    parent_trimmed,
                    spans,
                    start_timing_no_spaces_error(&nospace),
                    Some(extra_text_range(token_start, parent_trimmed, len)),
                ));
            }
            return Some(editor_named_invalid_outcome(
                item,
                parent_trimmed,
                spans,
                start_drop_no_spaces_error(),
                Some(extra_text_range(token_start, parent_trimmed, len)),
            ));
        }
    }
    // A well-formed token with extra text or child lines: E4. An empty
    // name here means child lines only (extra text took the no-space
    // branch above).
    if name.is_empty() {
        let child = &item.lines[1];
        return Some(editor_named_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            pomodoro_named_start_incomplete_error(token_without_drop),
            Some((child.raw.start, child.raw.end)),
        ));
    }
    let message = super::item::named_shape_error_with_drop(
        token_without_drop,
        &suffix,
        &name,
        parent_trimmed,
        len,
        drop_text,
        spelling,
        is_literal,
    );
    let range = if has_extra {
        extra_text_range(token_start, parent_trimmed, len)
    } else {
        let child = &item.lines[1];
        (child.raw.start, child.raw.end)
    };
    Some(editor_named_invalid_outcome(
        item,
        parent_trimmed,
        spans,
        message,
        Some(range),
    ))
}

/// Build a valid named-start outcome with the given spans and spec.
fn editor_named_valid_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    spans: Vec<Span>,
    spec: PomodoroStartSpec,
    name: String,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode: EditorMode::PomodoroStart,
            route: None,
            section: Some(name),
            block_id: None,
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: Some(spec),
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics: Vec::new(),
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// Build a drop-incomplete outcome: mode `incomplete`, need
/// `pomodoro_start_task`, the partial spec, the spans typed so far, and an
/// `interactive_placeholder` span over the dangling separator.
fn editor_start_drop_incomplete_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    spans: Vec<Span>,
    spec: PomodoroStartSpec,
    section: Option<String>,
    _separator: char,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode: EditorMode::Incomplete,
            route: None,
            section,
            block_id: None,
            needs: vec![Need::PomodoroStartTask],
            ref_listen: false,
            pomodoro_start: Some(spec),
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics: Vec::new(),
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// Absolute byte offsets of a named start token's parts: `token_start` is
/// the `=` byte, `prefix_len` is the `=<X>` byte length, and `name_start`
/// / `name_end` bound the name part. `spelling` is Hash vs Bare.
struct NamedStartOffsets {
    token_start: usize,
    prefix_len: usize,
    name_start: usize,
    name_end: usize,
    timing_offset: Option<usize>,
    spelling: NameSpelling,
}

/// Classify a named start token's own error the way execution's
/// `named_token_error` does (E1/E3/E2/overflow order), paired with the
/// editor range for that error: E1 over the `#`, E2/E3 over the name,
/// overflow over `=<X>`. `token` is the token without its drop part;
/// `drop_text` keeps the typed `~<K>` in the order suggestion. `None` when
/// the token itself is well-formed.
fn named_start_token_diagnostic(
    token: &str,
    suffix: &str,
    name: &str,
    drop_text: Option<&str>,
    timing_text: Option<&str>,
    offsets: NamedStartOffsets,
    is_literal: bool,
) -> Option<(String, (usize, usize))> {
    let NamedStartOffsets {
        token_start,
        prefix_len,
        name_start,
        name_end,
        timing_offset,
        spelling,
    } = offsets;
    if name.is_empty() {
        return Some((
            pomodoro_named_start_incomplete_error(token),
            (token_start + prefix_len, token_start + prefix_len + 1),
        ));
    }
    if is_literal {
        // A literal's spaces are the point: validate the canonical name,
        // never the slug charset.
        if super::pomodoro_literal::canonicalize_exact_name(name).is_none() {
            return Some((
                pomodoro_named_start_name_error(name, token),
                (name_start, name_end),
            ));
        }
    } else if spelling == NameSpelling::Hash
        && can_spell_bare(name)
        && timing_text.is_none()
    {
        let drop_suffix =
            drop_text.map(|text| format!("~{text}")).unwrap_or_default();
        let suggestion = format!("={suffix}{name}{drop_suffix}");
        let typed = format!("{token}{drop_suffix}");
        return Some((
            retired_start_spelling_error(
                &typed,
                "`#` is only for names a bare start cannot spell",
                &suggestion,
            ),
            (name_start.saturating_sub(1), name_start),
        ));
    } else if !is_pomodoro_selector_component(name) {
        return Some((
            pomodoro_named_start_name_error(name, token),
            (name_start, name_end),
        ));
    }
    let effective = timing_text.unwrap_or(suffix);
    if spelling == NameSpelling::Bare
        && let Some(trailing) = timing_text
        && let Some(message) =
            doubled_plus_start_error(&format!("{token}{trailing}"), name)
    {
        return Some((
            message,
            (token_start, token_start + token.len() + trailing.len()),
        ));
    }
    if let Err(message) = parse_pomodoro_start_suffix(effective) {
        if message.contains("`+0` moves nothing") {
            return Some((
                super::item::named_zero_timing_error(
                    token,
                    suffix,
                    timing_text,
                    spelling,
                )
                .unwrap_or(message),
                named_timing_error_range(
                    token_start,
                    prefix_len,
                    suffix,
                    timing_text,
                    timing_offset,
                ),
            ));
        }
        if message.contains("takes one offset")
            && let Some(named) = super::item::named_multiple_offsets_error(
                token,
                suffix,
                timing_text,
                spelling,
            )
        {
            return Some((
                named,
                named_timing_error_range(
                    token_start,
                    prefix_len,
                    suffix,
                    timing_text,
                    timing_offset,
                ),
            ));
        }
        return Some((message, (token_start, token_start + prefix_len)));
    }
    None
}

fn named_timing_error_range(
    token_start: usize,
    prefix_len: usize,
    suffix: &str,
    timing_text: Option<&str>,
    timing_offset: Option<usize>,
) -> (usize, usize) {
    if let (Some(text), Some(offset)) = (timing_text, timing_offset) {
        let start = token_start + offset;
        return (start, start + text.len());
    }
    let start = token_start + 1;
    let len = if suffix.is_empty() {
        prefix_len.saturating_sub(1)
    } else {
        suffix.len()
    };
    (start, start + len)
}

/// Range of the trimmed extra text after a whole-item token, mirroring the
/// unnamed start's extra-text policy.
fn extra_text_range(
    token_start: usize,
    parent_trimmed: &str,
    len: usize,
) -> (usize, usize) {
    let rest_in_trimmed = &parent_trimmed[len..];
    let rest_trimmed = rest_in_trimmed.trim_start();
    let offset_in_trimmed = len + (rest_in_trimmed.len() - rest_trimmed.len());
    let rest_start = token_start + offset_in_trimmed;
    (rest_start, rest_start + rest_trimmed.len())
}

/// Build an `incomplete` named-start outcome: the spans typed so far, the
/// partial spec, and a `pomodoro_name` need, with no diagnostic.
fn editor_named_incomplete_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    spans: Vec<Span>,
    pomodoro_start: Option<PomodoroStartSpec>,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode: EditorMode::Incomplete,
            route: None,
            section: None,
            block_id: None,
            needs: vec![Need::PomodoroName],
            ref_listen: false,
            pomodoro_start,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics: Vec::new(),
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// Build a named-start near-miss outcome: `pomodoro_start` mode, the spans
/// typed so far, and one `invalid_pomodoro_start` diagnostic, with no spec.
fn editor_named_invalid_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    spans: Vec<Span>,
    message: String,
    range: Option<(usize, usize)>,
) -> EditorItemOutcome<'a> {
    let mut outcome = editor_start_invalid_outcome(
        item,
        parent_trimmed,
        spans[0].clone(),
        message,
        range,
    );
    outcome.item.spans = spans;
    outcome
}

/// Whole-item `=`/`=<X>` start for the live editor. Mirrors the start
/// branch of [`parse_pomodoro_equals_item`] but never fails: an exact
/// single-token start reports `pomodoro_start` with its spec and spans over
/// `=<X>` plus `~<K>`, while a claimed token (counted or drop) with extra
/// text (or an exact token with child lines) reports `pomodoro_start` plus
/// an `invalid_pomodoro_start` diagnostic. Bare tokens with prose stay
/// prose. A dangling `~`/`,` reports `incomplete` needing
/// `pomodoro_start_task`. Range policy matches `invalid_pomodoro_close`:
/// the extra text for trailing text, the child line for child-line misses,
/// the token for overflow.
pub(super) fn parse_editor_start_item<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    suffix: String,
    counted: bool,
    len: usize,
    drop: Option<(usize, String)>,
    timing: Option<(usize, String)>,
) -> Option<EditorItemOutcome<'a>> {
    let parent = item.lines.first().expect("nonempty item");
    let leading = parent.raw.text.len() - parent.raw.text.trim_start().len();
    let token_start = parent.raw.start + leading;
    let token_end = token_start + len;
    let token_text = parent_trimmed.get(..len).unwrap_or(parent_trimmed);
    // When a drop or timing part is present the `pomodoro_start` span covers
    // only `=<X>`; otherwise it is unchanged over the whole token. A second
    // `pomodoro_start` span covers `@<X>`.
    let prefix_len = 1 + suffix.len();
    let base_span = Span {
        start: token_start,
        end: if drop.is_some() || timing.is_some() {
            token_start + prefix_len
        } else {
            token_end
        },
        kind: SpanKind::PomodoroStart,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    };
    enum DropLex {
        None,
        Valid(Vec<u32>, (usize, usize)),
        Incomplete(Vec<u32>, Option<(usize, usize)>, (usize, usize), char),
        Invalid(String, (usize, usize)),
    }
    let drop_lex = match drop.as_ref() {
        None => DropLex::None,
        Some((drop_offset, after_tilde)) => {
            let base = token_start + drop_offset + 1;
            match lex_start_drop(after_tilde, base, token_text) {
                Ok(StartDropOutcome::Valid(lex)) => {
                    DropLex::Valid(lex.drop, lex.drop_range)
                }
                Ok(StartDropOutcome::Incomplete(incomplete)) => {
                    DropLex::Incomplete(
                        incomplete.drop,
                        incomplete.drop_range,
                        incomplete.separator_range,
                        incomplete.separator,
                    )
                }
                Err(error) => DropLex::Invalid(error.message, error.range),
            }
        }
    };
    if let Some(message) = super::item::retired_at_start_error(
        token_text,
        &suffix,
        None,
        None,
        false,
        drop.as_ref().map(|(_, text)| text.as_str()),
        timing.as_ref(),
    ) {
        let range = timing.as_ref().map(|(offset, text)| {
            (token_start + offset, token_start + offset + 1 + text.len())
        });
        return Some(editor_start_invalid_outcome(
            item,
            parent_trimmed,
            base_span,
            message,
            range,
        ));
    }
    let mut valid_spans = vec![base_span.clone()];
    if let DropLex::Valid(_, range) = &drop_lex {
        valid_spans.push(Span {
            start: range.0,
            end: range.1,
            kind: SpanKind::PomodoroStartDrop,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
    if let Some((timing_offset, timing_after)) = timing.as_ref()
        && !timing_after.is_empty()
    {
        valid_spans.push(Span {
            start: token_start + timing_offset,
            end: token_start + timing_offset + timing_after.len(),
            kind: SpanKind::PomodoroStart,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
        valid_spans.sort_by_key(|span| span.start);
    }
    let claims = counted || drop.is_some() || timing.is_some();
    let exact = parent_trimmed.len() == len && item.lines.len() == 1;
    if !exact {
        if claims || (parent_trimmed.len() == len && item.lines.len() > 1) {
            if let Some((message, (start, end))) =
                glued_timing_diagnostic(parent_trimmed, len, &suffix)
            {
                return Some(editor_start_invalid_outcome(
                    item,
                    parent_trimmed,
                    base_span.clone(),
                    message,
                    Some((token_start + start, token_start + end)),
                ));
            }
            // Both timings win over dangling-`@`, like execution.
            if !suffix.is_empty()
                && let Some((timing_offset, timing_after)) = timing.as_ref()
            {
                let sigil = "=";
                let drop_text =
                    drop.as_ref().map(|(_, text)| text.as_str()).unwrap_or("");
                let effective = if !timing_after.is_empty() {
                    timing_after.as_str()
                } else {
                    suffix.as_str()
                };
                let message = start_timing_twice_unnamed_error(
                    token_text, sigil, effective, drop_text,
                );
                let range = (
                    token_start + timing_offset,
                    token_start + timing_offset + timing_after.len(),
                );
                return Some(editor_start_invalid_outcome(
                    item,
                    parent_trimmed,
                    base_span.clone(),
                    message,
                    Some(range),
                ));
            }
            // A broken drop list reports its own error first, exactly like
            // execution. A dangling separator with extra text falls through
            // to the no-spaces hint or the shape error, like closes.
            if let DropLex::Invalid(message, range) = drop_lex {
                return Some(editor_start_invalid_outcome(
                    item,
                    parent_trimmed,
                    base_span.clone(),
                    message,
                    Some(range),
                ));
            }
            if parent_trimmed.len() > len {
                let nospace: String =
                    parent_trimmed.split_whitespace().collect();
                if super::item::spaceless_start_drop_is_valid(&nospace) {
                    return Some(editor_start_invalid_outcome(
                        item,
                        parent_trimmed,
                        base_span.clone(),
                        start_drop_no_spaces_error(),
                        Some(extra_text_range(
                            token_start,
                            parent_trimmed,
                            len,
                        )),
                    ));
                }
            }
            let message = pomodoro_start_shape_error(token_text, &suffix);
            // Exact token with child lines: the child line is the range.
            if parent_trimmed.len() == len {
                let child = &item.lines[1];
                return Some(editor_start_invalid_outcome(
                    item,
                    parent_trimmed,
                    base_span.clone(),
                    message,
                    Some((child.raw.start, child.raw.end)),
                ));
            }
            // Claimed token with trailing text: the extra text is the
            // range, mirroring the close's extra-text policy.
            let rest_in_trimmed = &parent_trimmed[len..];
            let rest_trimmed = rest_in_trimmed.trim_start();
            if rest_trimmed.is_empty() {
                return Some(editor_start_invalid_outcome(
                    item,
                    parent_trimmed,
                    base_span.clone(),
                    message,
                    Some((item.start, item.end)),
                ));
            }
            let offset_in_trimmed =
                len + (rest_in_trimmed.len() - rest_trimmed.len());
            let rest_start = token_start + offset_in_trimmed;
            return Some(editor_start_invalid_outcome(
                item,
                parent_trimmed,
                base_span,
                message,
                Some((rest_start, rest_start + rest_trimmed.len())),
            ));
        }
        return None;
    }
    // Both timings win over dangling-`@`.
    if !suffix.is_empty()
        && let Some((timing_offset, timing_after)) = timing.as_ref()
    {
        let sigil = "=";
        let drop_text =
            drop.as_ref().map(|(_, text)| text.as_str()).unwrap_or("");
        let effective = if !timing_after.is_empty() {
            timing_after.as_str()
        } else {
            suffix.as_str()
        };
        let message = start_timing_twice_unnamed_error(
            token_text, sigil, effective, drop_text,
        );
        let range = (
            token_start + timing_offset,
            token_start + timing_offset + timing_after.len(),
        );
        return Some(editor_start_invalid_outcome(
            item,
            parent_trimmed,
            base_span,
            message,
            Some(range),
        ));
    }
    // Effective `<X>` errors win over the drop list.
    if let Some(message) = close_shaped_plus_start_error(parent_trimmed) {
        return Some(editor_start_invalid_outcome(
            item,
            parent_trimmed,
            base_span,
            message,
            Some((token_start, token_end)),
        ));
    }
    let effective = super::item::effective_start_timing(&suffix, &timing);
    let base_spec = match parse_pomodoro_start_suffix(&effective) {
        Ok(spec) => spec,
        Err(message) => {
            return Some(editor_start_invalid_outcome(
                item,
                parent_trimmed,
                base_span,
                message,
                Some((token_start, token_start + prefix_len)),
            ));
        }
    };
    match drop_lex {
        DropLex::None => {
            // A trailing timing start such as `=bugs3` gets a second
            // `pomodoro_start` span; otherwise the base span alone.
            let spans = if timing.is_some() {
                valid_spans.clone()
            } else {
                vec![base_span.clone()]
            };
            Some(EditorItemOutcome {
                item: EditorItemParse {
                    index: item.index,
                    start: item.start,
                    end: item.end,
                    line_start: item.line_start,
                    line_end: item.line_end,
                    body: parent_trimmed.to_string(),
                    mode: EditorMode::PomodoroStart,
                    route: None,
                    section: None,
                    block_id: None,
                    needs: Vec::new(),
                    ref_listen: false,
                    pomodoro_start: Some(base_spec),
                    pomodoro_adjust: None,
                    pomodoro_shift: None,
                    pomodoro_split: None,
                    pomodoro_merge: None,
                    pomodoro_close: None,
                    pomodoro_past: None,
                    dependencies: Vec::new(),
                    blocked_tasks: Vec::new(),
                    relations: Vec::new(),
                    dependency_target: None,
                    task_complete: None,
                    list: None,
                    spans,
                    diagnostics: Vec::new(),
                    sub_bullets: Vec::new(),
                    has_local_destination: false,
                    local_destination_markers: Vec::new(),
                    drawer_bullet_target: None,
                    targets: Vec::new(),
                    merge_in: None,
                    req_markers: Vec::new(),
                    has_clip: false,
                    sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                    copied_lines: Vec::new(),
                },
                declarations: Vec::new(),
            })
        }
        DropLex::Valid(list, _) => {
            let mut spec = base_spec;
            spec.drop = list;
            Some(EditorItemOutcome {
                item: EditorItemParse {
                    index: item.index,
                    start: item.start,
                    end: item.end,
                    line_start: item.line_start,
                    line_end: item.line_end,
                    body: parent_trimmed.to_string(),
                    mode: EditorMode::PomodoroStart,
                    route: None,
                    section: None,
                    block_id: None,
                    needs: Vec::new(),
                    ref_listen: false,
                    pomodoro_start: Some(spec),
                    pomodoro_adjust: None,
                    pomodoro_shift: None,
                    pomodoro_split: None,
                    pomodoro_merge: None,
                    pomodoro_close: None,
                    pomodoro_past: None,
                    dependencies: Vec::new(),
                    blocked_tasks: Vec::new(),
                    relations: Vec::new(),
                    dependency_target: None,
                    task_complete: None,
                    list: None,
                    spans: valid_spans,
                    diagnostics: Vec::new(),
                    sub_bullets: Vec::new(),
                    has_local_destination: false,
                    local_destination_markers: Vec::new(),
                    drawer_bullet_target: None,
                    targets: Vec::new(),
                    merge_in: None,
                    req_markers: Vec::new(),
                    has_clip: false,
                    sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                    copied_lines: Vec::new(),
                },
                declarations: Vec::new(),
            })
        }
        DropLex::Incomplete(list, drop_range, sep_range, sep) => {
            let mut spec = base_spec;
            spec.drop = list;
            let mut spans = vec![base_span.clone()];
            if let Some(range) = drop_range {
                spans.push(Span {
                    start: range.0,
                    end: range.1,
                    kind: SpanKind::PomodoroStartDrop,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            spans.push(Span {
                start: sep_range.0,
                end: sep_range.1,
                kind: SpanKind::InteractivePlaceholder,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            Some(editor_start_drop_incomplete_outcome(
                item,
                parent_trimmed,
                spans,
                spec,
                None,
                sep,
            ))
        }
        DropLex::Invalid(message, range) => Some(editor_start_invalid_outcome(
            item,
            parent_trimmed,
            base_span,
            message,
            Some(range),
        )),
    }
}

/// Whole-item `=/` split for the live editor. Mirrors the split branch
/// of [`parse_pomodoro_equals_item`] but never fails: an exact token
/// reports `pomodoro_split` with its spec, a `pomodoro_split` span over
/// `=/` plus `pomodoro_name` spans over the base and each selector name
/// (the `#` is in no span; literals cover their quotes), while a trailing
/// `#` or unterminated literal reports `pomodoro_split` needing
/// `pomodoro_split_type`. Extra text, child lines, or malformed selectors
/// report `pomodoro_split` plus one `invalid_pomodoro_split` diagnostic
/// reusing the execution texts. Purely lexical.
pub(super) fn parse_editor_split_item<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    base: Option<String>,
    selectors: Vec<PomodoroSplitSelector>,
    len: usize,
) -> Option<EditorItemOutcome<'a>> {
    if !parent_trimmed.starts_with("=/") {
        return None;
    }
    let parent = item.lines.first().expect("nonempty item");
    let parent_text = parent.raw.text;
    let leading = parent_text.len() - parent_text.trim_start().len();
    let token_start = parent.raw.start + leading;
    let mut spans = vec![Span {
        start: token_start,
        end: token_start + 2,
        kind: SpanKind::PomodoroSplit,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    }];
    let mut offset = token_start + 2;
    if let Some(base_name) = base.as_deref() {
        if !base_name.is_empty() {
            spans.push(Span {
                start: offset,
                end: offset + base_name.len(),
                kind: SpanKind::PomodoroName,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        }
        offset += base_name.len();
    }
    // Selector spans: each `#` is in no span; the name (or literal with
    // quotes) gets a `pomodoro_name` span. Empty selectors get no name
    // span; the need below teaches the type.
    let mut cursor = offset;
    let first = parent_trimmed
        .split_whitespace()
        .next()
        .unwrap_or(parent_trimmed);
    for selector in &selectors {
        // Find the `#` for this selector from the cursor in trimmed
        // coordinates, then map to absolute.
        let trimmed_base = token_start;
        let _ = trimmed_base;
        // The `#` sits at `cursor`; the name starts one byte later.
        let hash_abs = cursor;
        cursor += 1;
        if selector.text.is_empty() {
            // Trailing `#` or `##` or incomplete literal: no name span.
            // For incomplete literals the typed remainder still occupies
            // bytes; extend the cursor over it so later spans stay aligned.
            if selector.literal {
                // Unterminated literal: consume the rest of the first token.
                let rest = first.len().saturating_sub(cursor - token_start);
                cursor += rest;
            }
            continue;
        }
        if selector.literal {
            // Recover the typed literal length (quotes included) from the
            // first token at this selector's `#`.
            let rel = cursor - token_start;
            let after_hash = first.get(rel..).unwrap_or("");
            if let Some(lex) =
                super::pomodoro_literal::lex_exact_name_after_hash(
                    after_hash,
                    after_hash.len(),
                )
                && lex.complete
            {
                spans.push(Span {
                    start: cursor,
                    end: cursor + lex.literal_len,
                    kind: SpanKind::PomodoroName,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                cursor += lex.literal_len;
                continue;
            }
            spans.push(Span {
                start: cursor,
                end: cursor + selector.text.len(),
                kind: SpanKind::PomodoroName,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            cursor += selector.text.len();
        } else {
            spans.push(Span {
                start: cursor,
                end: cursor + selector.text.len(),
                kind: SpanKind::PomodoroName,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            cursor += selector.text.len();
        }
        let _ = hash_abs;
    }
    let single_token_parent = parent_trimmed == first && first.len() == len;
    let exact = single_token_parent && item.lines.len() == 1;
    // Malformed selectors first: empty non-trailing or invalid charset.
    for (index, selector) in selectors.iter().enumerate() {
        let is_last = index + 1 == selectors.len();
        if selector.text.is_empty() {
            if selector.literal || !is_last || !first.ends_with('#') {
                // Middle `##` or invalid empty: diagnostic, not a need.
                // Trailing `#` falls through to the need below.
                if !(is_last && first.ends_with('#') && !selector.literal) {
                    let message = crate::native::capture_language::markers::pomodoro_split_selector_error(
                        first, "",
                    );
                    return Some(editor_split_invalid_outcome(
                        item,
                        parent_trimmed,
                        spans,
                        message,
                        None,
                    ));
                }
            }
            continue;
        }
        if !selector.literal && !is_pomodoro_selector_component(&selector.text)
        {
            let message = crate::native::capture_language::markers::pomodoro_split_selector_error(
                first,
                &selector.text,
            );
            return Some(editor_split_invalid_outcome(
                item,
                parent_trimmed,
                spans,
                message,
                None,
            ));
        }
    }
    if let Some(base_name) = base.as_deref()
        && !is_pomodoro_selector_component(base_name)
    {
        let message = crate::native::capture_language::markers::pomodoro_split_selector_error(
            first, base_name,
        );
        return Some(editor_split_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            None,
        ));
    }
    // Trailing `#` or unterminated literal needs a type.
    let needs_type = selectors.last().is_some_and(|last| last.text.is_empty());
    if needs_type {
        let spec = PomodoroSplitSpec {
            raw: first.to_string(),
            base,
            selectors: selectors
                .iter()
                .filter(|selector| !selector.text.is_empty())
                .cloned()
                .collect(),
        };
        return Some(EditorItemOutcome {
            item: EditorItemParse {
                index: item.index,
                start: item.start,
                end: item.end,
                line_start: item.line_start,
                line_end: item.line_end,
                body: parent_trimmed.to_string(),
                mode: EditorMode::PomodoroSplit,
                route: None,
                section: None,
                block_id: None,
                needs: vec![Need::PomodoroSplitType],
                ref_listen: false,
                pomodoro_start: None,
                pomodoro_adjust: None,
                pomodoro_shift: None,
                pomodoro_split: Some(spec),
                pomodoro_merge: None,
                pomodoro_close: None,
                pomodoro_past: None,
                dependencies: Vec::new(),
                blocked_tasks: Vec::new(),
                relations: Vec::new(),
                dependency_target: None,
                task_complete: None,
                list: None,
                spans,
                diagnostics: Vec::new(),
                sub_bullets: Vec::new(),
                has_local_destination: false,
                local_destination_markers: Vec::new(),
                drawer_bullet_target: None,
                targets: Vec::new(),
                merge_in: None,
                req_markers: Vec::new(),
                has_clip: false,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                copied_lines: Vec::new(),
            },
            declarations: Vec::new(),
        });
    }
    if !exact {
        let message = crate::native::capture_language::markers::pomodoro_split_shape_error(
            first,
        );
        let range = extra_text_range(token_start, parent_trimmed, len);
        return Some(editor_split_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            Some(range),
        ));
    }
    let spec = PomodoroSplitSpec {
        raw: first.to_string(),
        base,
        selectors,
    };
    Some(EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode: EditorMode::PomodoroSplit,
            route: None,
            section: None,
            block_id: None,
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: Some(spec),
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics: Vec::new(),
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    })
}

/// Whole-item `=*` merge for the live editor. Mirrors the merge branch
/// of [`parse_pomodoro_equals_item`] but never fails: an exact token
/// reports `pomodoro_merge` with its spec, a `pomodoro_merge` span over
/// `=*` plus `pomodoro_name` spans over the source and each dest name,
/// while only a trailing `#` reports `pomodoro_merge` needing
/// `pomodoro_merge_dest`. Extra text, child
/// lines, or malformed selectors report `pomodoro_merge` plus one
/// `invalid_pomodoro_merge` diagnostic. Purely lexical.
pub(super) fn parse_editor_merge_item<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    src: Option<String>,
    dests: Vec<PomodoroSplitSelector>,
    len: usize,
) -> Option<EditorItemOutcome<'a>> {
    if !parent_trimmed.starts_with("=*") {
        return None;
    }
    let parent = item.lines.first().expect("nonempty item");
    let parent_text = parent.raw.text;
    let leading = parent_text.len() - parent_text.trim_start().len();
    let token_start = parent.raw.start + leading;
    let mut spans = vec![Span {
        start: token_start,
        end: token_start + 2,
        kind: SpanKind::PomodoroMerge,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    }];
    let mut offset = token_start + 2;
    let first_token = parent_trimmed
        .split_whitespace()
        .next()
        .unwrap_or(parent_trimmed);
    let first = parent_trimmed.get(..len).unwrap_or(first_token);
    if let Some(src_name) = src.as_deref() {
        if !src_name.is_empty() {
            let rel = offset - token_start;
            let after_sigil = first.get(rel..).unwrap_or("");
            if opens_exact_name(after_sigil)
                && let Some(lex) =
                    super::pomodoro_literal::lex_exact_name_after_hash(
                        after_sigil,
                        after_sigil.len(),
                    )
            {
                spans.push(Span {
                    start: offset,
                    end: offset + lex.literal_len,
                    kind: SpanKind::PomodoroName,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                offset += lex.literal_len;
            } else {
                spans.push(Span {
                    start: offset,
                    end: offset + src_name.len(),
                    kind: SpanKind::PomodoroName,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                offset += src_name.len();
            }
        } else if opens_exact_name(first.get(2..).unwrap_or(""))
            && let Some(lex) =
                super::pomodoro_literal::lex_exact_name_after_hash(
                    first.get(2..).unwrap_or(""),
                    first.len().saturating_sub(2),
                )
        {
            offset += lex.literal_len;
        }
    }
    let mut cursor = offset;
    for dest in &dests {
        cursor += 1;
        if dest.text.is_empty() {
            if dest.literal {
                let rest = first.len().saturating_sub(cursor - token_start);
                cursor += rest;
            }
            continue;
        }
        if dest.literal {
            let rel = cursor - token_start;
            let after_hash = first.get(rel..).unwrap_or("");
            if let Some(lex) =
                super::pomodoro_literal::lex_exact_name_after_hash(
                    after_hash,
                    after_hash.len(),
                )
                && lex.complete
            {
                spans.push(Span {
                    start: cursor,
                    end: cursor + lex.literal_len,
                    kind: SpanKind::PomodoroName,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                cursor += lex.literal_len;
                continue;
            }
            spans.push(Span {
                start: cursor,
                end: cursor + dest.text.len(),
                kind: SpanKind::PomodoroName,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            cursor += dest.text.len();
        } else {
            spans.push(Span {
                start: cursor,
                end: cursor + dest.text.len(),
                kind: SpanKind::PomodoroName,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            cursor += dest.text.len();
        }
    }
    let single_token_parent = parent_trimmed == first && first.len() == len;
    let exact = single_token_parent && item.lines.len() == 1;
    for (index, dest) in dests.iter().enumerate() {
        let is_last = index + 1 == dests.len();
        if dest.text.is_empty() {
            if dest.literal || !is_last || !first.ends_with('#') {
                let message = crate::native::capture_language::markers::pomodoro_merge_selector_error(
                    first, "",
                );
                return Some(editor_merge_invalid_outcome(
                    item,
                    parent_trimmed,
                    spans,
                    message,
                    None,
                ));
            }
            continue;
        }
        if !dest.literal && !is_pomodoro_selector_component(&dest.text) {
            let message = crate::native::capture_language::markers::pomodoro_merge_selector_error(
                first,
                &dest.text,
            );
            return Some(editor_merge_invalid_outcome(
                item,
                parent_trimmed,
                spans,
                message,
                None,
            ));
        }
    }
    if let Some(src_name) = src.as_deref()
        && (src_name.is_empty()
            || (!src_name.contains(char::is_whitespace)
                && !is_pomodoro_selector_component(src_name)))
    {
        let message = crate::native::capture_language::markers::pomodoro_merge_selector_error(
            first, src_name,
        );
        return Some(editor_merge_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            None,
        ));
    }
    let needs_dest = dests.last().is_some_and(|last| last.text.is_empty());
    if needs_dest {
        let spec = PomodoroMergeSpec {
            raw: first.to_string(),
            src,
            dests: dests
                .iter()
                .filter(|dest| !dest.text.is_empty())
                .cloned()
                .collect(),
        };
        return Some(EditorItemOutcome {
            item: EditorItemParse {
                index: item.index,
                start: item.start,
                end: item.end,
                line_start: item.line_start,
                line_end: item.line_end,
                body: parent_trimmed.to_string(),
                mode: EditorMode::PomodoroMerge,
                route: None,
                section: None,
                block_id: None,
                needs: vec![Need::PomodoroMergeDest],
                ref_listen: false,
                pomodoro_start: None,
                pomodoro_adjust: None,
                pomodoro_shift: None,
                pomodoro_split: None,
                pomodoro_merge: Some(spec),
                pomodoro_close: None,
                pomodoro_past: None,
                dependencies: Vec::new(),
                blocked_tasks: Vec::new(),
                relations: Vec::new(),
                dependency_target: None,
                task_complete: None,
                list: None,
                spans,
                diagnostics: Vec::new(),
                sub_bullets: Vec::new(),
                has_local_destination: false,
                local_destination_markers: Vec::new(),
                drawer_bullet_target: None,
                targets: Vec::new(),
                merge_in: None,
                req_markers: Vec::new(),
                has_clip: false,
                sase_block: super::sase_block::SaseBlockIntent::NoEdit,
                copied_lines: Vec::new(),
            },
            declarations: Vec::new(),
        });
    }
    if !exact {
        let message = crate::native::capture_language::markers::pomodoro_merge_shape_error(
            first,
        );
        let range = extra_text_range(token_start, parent_trimmed, len);
        return Some(editor_merge_invalid_outcome(
            item,
            parent_trimmed,
            spans,
            message,
            Some(range),
        ));
    }
    let spec = PomodoroMergeSpec {
        raw: first.to_string(),
        src,
        dests,
    };
    Some(EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode: EditorMode::PomodoroMerge,
            route: None,
            section: None,
            block_id: None,
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: Some(spec),
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics: Vec::new(),
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    })
}

/// Build a merge near-miss outcome: `pomodoro_merge` mode, the spans typed
/// so far, and one `invalid_pomodoro_merge` diagnostic, with no spec.
fn editor_merge_invalid_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    spans: Vec<Span>,
    message: String,
    range: Option<(usize, usize)>,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode: EditorMode::PomodoroMerge,
            route: None,
            section: None,
            block_id: None,
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics: vec![Diagnostic {
                severity: Severity::Error,
                code: "invalid_pomodoro_merge",
                message,
                range,
                rewrite: None,
            }],
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// Build a split near-miss outcome: `pomodoro_split` mode, the spans typed
/// so far, and one `invalid_pomodoro_split` diagnostic, with no spec.
fn editor_split_invalid_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    spans: Vec<Span>,
    message: String,
    range: Option<(usize, usize)>,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode: EditorMode::PomodoroSplit,
            route: None,
            section: None,
            block_id: None,
            needs: Vec::new(),
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics: vec![Diagnostic {
                severity: Severity::Error,
                code: "invalid_pomodoro_split",
                message,
                range,
                rewrite: None,
            }],
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// Whole-item session parser for the live editor. A same-line chain has
/// already been split into single-token items upstream in `draft.rs`.
/// Mirrors
/// [`parse_pomodoro_equals_item`]'s execution grammar but never fails: an
/// exact `x[<N>][!<M>]` reports `pomodoro_close` with spans covering `x`
/// plus each typed list and an additive spec, a retired `=x`/`=*`/`=!`
/// close reports `pomodoro_close` with an `invalid_pomodoro_close`
/// diagnostic naming the bare rewrite, an exact `=`/`=<X>` reports
/// `pomodoro_start` with its spec and one `PomodoroStart` span over the
/// whole token, a dangling separator reports `incomplete` needing
/// `pomodoro_close_task` with the partial spec and a placeholder span, and
/// every near miss reports its family mode plus an `invalid_pomodoro_*`
/// diagnostic instead of becoming a task. A bare `=` is a complete start.
/// Purely lexical: it never guesses current ledger times. Bare tokens with
/// prose (`= foo`, `== foo`), other `x` shapes (`xx`, `xa`, `X2`), and
/// mid-body tokens (`Plan =3`, `Plan ==3`, `a=3`, `Plan x1`) stay ordinary
/// prose.
pub(super) fn parse_editor_close_item<'a>(
    item: &CaptureItem<'a>,
    occurrences: &[super::directive::DirectiveOccurrence],
) -> Option<EditorItemOutcome<'a>> {
    let parent = item.lines.first().expect("nonempty item");
    let parent_text = parent.raw.text;
    let parent_trimmed = parent_text.trim();
    let token = session_equals_token(parent_trimmed)?;
    match token {
        EqualsToken::Start {
            suffix,
            counted,
            len,
            name,
            name_spelling,
            name_is_literal,
            drop,
            timing,
            doubled,
        } => {
            let claimed = counted
                || name.is_some()
                || drop.is_some()
                || timing.is_some()
                || parent_trimmed.len() == len;
            if doubled {
                if !claimed {
                    return None;
                }
                let token_text =
                    parent_trimmed.get(..len).unwrap_or(parent_trimmed);
                let token_start = parent_text.len()
                    - parent_text.trim_start().len()
                    + parent.raw.start;
                return Some(editor_start_invalid_outcome(
                    item,
                    parent_trimmed,
                    Span {
                        start: token_start,
                        end: token_start + len,
                        kind: SpanKind::PomodoroStart,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    },
                    pomodoro_double_start_error(token_text),
                    Some((token_start, token_start + len)),
                ));
            }
            if let Some(selector) = name {
                return parse_editor_named_start_item(
                    item,
                    parent_trimmed,
                    suffix,
                    selector,
                    name_is_literal,
                    len,
                    drop,
                    timing,
                    name_spelling.unwrap_or(NameSpelling::Hash),
                );
            }
            return parse_editor_start_item(
                item,
                parent_trimmed,
                suffix,
                counted,
                len,
                drop,
                timing,
            );
        }
        EqualsToken::Split {
            base,
            selectors,
            len,
        } => {
            return parse_editor_split_item(
                item,
                parent_trimmed,
                base,
                selectors,
                len,
            );
        }
        EqualsToken::Merge { src, dests, len } => {
            return parse_editor_merge_item(
                item,
                parent_trimmed,
                src,
                dests,
                len,
            );
        }
        EqualsToken::Past { len } => {
            return parse_editor_past_item(
                item,
                parent_trimmed,
                len,
                occurrences,
            );
        }
        EqualsToken::Close => {}
    }
    let first = parent_trimmed.split_whitespace().next()?;
    let leading = parent_text.len() - parent_text.trim_start().len();
    let token_start = parent.raw.start + leading;
    // A `==x`-family close shape is retired. The lexer only yields `Close`
    // here for a claimed close tail, so it gets the close migration message.
    if first.starts_with("==") {
        let close_spelling =
            retired_whole_item_close_rewrite(&first[1..]).unwrap_or_default();
        return Some(editor_start_invalid_outcome(
            item,
            parent_trimmed,
            Span {
                start: token_start,
                end: token_start + first.len(),
                kind: SpanKind::PomodoroStart,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            },
            pomodoro_double_close_error(first, &close_spelling),
            Some((token_start, token_start + first.len())),
        ));
    }
    // A retired `=x`/`=*`/`=!` close is claimed with a teaching error over
    // the whole typed token, whether or not the item carries extra text or
    // child lines. It used to close, and must never become a task.
    if let Some(rewritten) = retired_whole_item_close_rewrite(first) {
        let rewrite = format!("{rewritten}{}", &parent_trimmed[first.len()..]);
        return Some(editor_close_outcome(
            item,
            parent_trimmed,
            EditorMode::PomodoroClose,
            None,
            vec![Span {
                start: token_start,
                end: token_start + first.len(),
                kind: SpanKind::PomodoroClose,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            }],
            Vec::new(),
            vec![Diagnostic {
                severity: Severity::Error,
                code: "invalid_pomodoro_close",
                message: retired_whole_item_close_error(first, &rewrite),
                range: Some((token_start, token_start + first.len())),
                rewrite: None,
            }],
        ));
    }
    let prefix = match lex_close_prefix(
        first,
        ClosePrefixCase::WholeItem,
        token_start,
    ) {
        ClosePrefixOutcome::Error(error) => {
            let close_end = if error.kind == ClosePrefixErrorKind::Hash {
                error.range.0
            } else {
                error.range.1
            };
            return Some(editor_close_outcome(
                item,
                parent_trimmed,
                EditorMode::PomodoroClose,
                None,
                vec![Span {
                    start: token_start,
                    end: close_end.max(token_start),
                    kind: SpanKind::PomodoroClose,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                }],
                Vec::new(),
                vec![Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_pomodoro_close",
                    message: close_prefix_error_message(
                        first,
                        parent_trimmed,
                        &error,
                    ),
                    range: Some(error.range),
                    rewrite: None,
                }],
            ));
        }
        ClosePrefixOutcome::Prose => {
            if let Some(error) = lex_equals_sized_close(first, token_start) {
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroClose,
                    None,
                    vec![Span {
                        start: token_start,
                        end: token_start + first.len(),
                        kind: SpanKind::PomodoroClose,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    }],
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_close",
                        message: error.message,
                        range: Some(error.range),
                        rewrite: None,
                    }],
                ));
            }
            return None;
        }
        ClosePrefixOutcome::Valid(prefix) => prefix,
    };
    let size = prefix.size.clone();
    // The operator span covers `[N]x` (digits plus `x`).
    let close_span = Span {
        start: token_start,
        end: token_start + prefix.prefix_len,
        kind: SpanKind::PomodoroClose,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    };
    let selection_after_x = if prefix.after_x.is_empty() {
        None
    } else {
        Some(prefix.after_x)
    };
    let single_token_parent = parent_trimmed == first;
    if single_token_parent && item.lines.len() == 1 {
        // An exact close: plain `x`, a valid selection, or a dangling
        // separator (an editing state, never a mistake).
        let lexed = selection_after_x.map(|after_x| {
            let base = token_start + (first.len() - after_x.len());
            lex_close_selection(after_x, base, first)
        });
        match lexed {
            None => {
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroClose,
                    Some(
                        PomodoroCloseSpec::plain(first.to_string())
                            .with_size(size.clone()),
                    ),
                    vec![close_span.clone()],
                    Vec::new(),
                    Vec::new(),
                ));
            }
            Some(Ok(CloseSelectionOutcome::Valid(lex))) => {
                let mut spans = vec![close_span.clone()];
                if let Some((start, end)) = lex.in_progress_range {
                    spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::PomodoroCloseInProgress,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some((start, end)) = lex.park_range {
                    spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::PomodoroClosePark,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some((start, end)) = lex.complete_range {
                    spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::PomodoroCloseComplete,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some((start, end)) = lex.drop_range {
                    spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::PomodoroCloseDrop,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroClose,
                    Some(
                        close_spec_from_lex(first.to_string(), &lex)
                            .with_size(size.clone()),
                    ),
                    spans,
                    Vec::new(),
                    Vec::new(),
                ));
            }
            Some(Ok(CloseSelectionOutcome::Incomplete(incomplete))) => {
                let mut spans = vec![close_span.clone()];
                if let Some((start, end)) = incomplete.in_progress_range {
                    spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::PomodoroCloseInProgress,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some((start, end)) = incomplete.park_range {
                    spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::PomodoroClosePark,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some((start, end)) = incomplete.complete_range {
                    spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::PomodoroCloseComplete,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                if let Some((start, end)) = incomplete.drop_range {
                    spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::PomodoroCloseDrop,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                spans.push(Span {
                    start: incomplete.separator_range.0,
                    end: incomplete.separator_range.1,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::Incomplete,
                    Some(
                        close_spec_from_incomplete(
                            first.to_string(),
                            &incomplete,
                        )
                        .with_size(size.clone()),
                    ),
                    spans,
                    vec![Need::PomodoroCloseTask],
                    Vec::new(),
                ));
            }
            Some(Err(error)) => {
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroClose,
                    None,
                    vec![close_span.clone()],
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_close",
                        message: error.message,
                        range: Some(error.range),
                        rewrite: None,
                    }],
                ));
            }
        }
    }
    // Lex the selection once for every path below. A broken list reports
    // its own diagnostic; a dangling separator stays incomplete, and bullets
    // get no spans or diagnostics until the selection is complete.
    enum EditorSelection {
        Plain(CloseSelectionLex),
        Incomplete(CloseSelectionIncomplete, Vec<Span>),
        Err(String, (usize, usize)),
    }
    let editor_selection = match selection_after_x {
        None => EditorSelection::Plain(CloseSelectionLex {
            in_progress: None,
            park: Vec::new(),
            complete: Vec::new(),
            drop: Vec::new(),
            park_all: false,
            complete_all: false,
            in_progress_range: None,
            park_range: None,
            complete_range: None,
            drop_range: None,
        }),
        Some(after_x) => {
            let base = token_start + (first.len() - after_x.len());
            match lex_close_selection(after_x, base, first) {
                Ok(CloseSelectionOutcome::Valid(lex)) => {
                    EditorSelection::Plain(lex)
                }
                Ok(CloseSelectionOutcome::Incomplete(incomplete)) => {
                    let mut spans = vec![close_span.clone()];
                    if let Some((start, end)) = incomplete.in_progress_range {
                        spans.push(Span {
                            start,
                            end,
                            kind: SpanKind::PomodoroCloseInProgress,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                    if let Some((start, end)) = incomplete.park_range {
                        spans.push(Span {
                            start,
                            end,
                            kind: SpanKind::PomodoroClosePark,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                    if let Some((start, end)) = incomplete.complete_range {
                        spans.push(Span {
                            start,
                            end,
                            kind: SpanKind::PomodoroCloseComplete,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                    if let Some((start, end)) = incomplete.drop_range {
                        spans.push(Span {
                            start,
                            end,
                            kind: SpanKind::PomodoroCloseDrop,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                    spans.push(Span {
                        start: incomplete.separator_range.0,
                        end: incomplete.separator_range.1,
                        kind: SpanKind::InteractivePlaceholder,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                    EditorSelection::Incomplete(incomplete, spans)
                }
                Err(error) => EditorSelection::Err(error.message, error.range),
            }
        }
    };
    // Selection spans stay visible on every path below, including bullet
    // lines; the old child-line branch dropped them.
    let selection_spans = |lex: &CloseSelectionLex| {
        let mut spans = vec![close_span.clone()];
        if let Some((start, end)) = lex.in_progress_range {
            spans.push(Span {
                start,
                end,
                kind: SpanKind::PomodoroCloseInProgress,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        }
        if let Some((start, end)) = lex.park_range {
            spans.push(Span {
                start,
                end,
                kind: SpanKind::PomodoroClosePark,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        }
        if let Some((start, end)) = lex.complete_range {
            spans.push(Span {
                start,
                end,
                kind: SpanKind::PomodoroCloseComplete,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        }
        if let Some((start, end)) = lex.drop_range {
            spans.push(Span {
                start,
                end,
                kind: SpanKind::PomodoroCloseDrop,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        }
        spans
    };
    if single_token_parent {
        // A single-token parent with Work Log bullet child lines. Borrow
        // here: the parent-text path below matches `editor_selection` again.
        let lexed_selection: &CloseSelectionLex = match &editor_selection {
            EditorSelection::Plain(lex) => lex,
            EditorSelection::Incomplete(incomplete, spans) => {
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::Incomplete,
                    Some(
                        close_spec_from_incomplete(
                            first.to_string(),
                            incomplete,
                        )
                        .with_size(size.clone()),
                    ),
                    spans.clone(),
                    vec![Need::PomodoroCloseTask],
                    Vec::new(),
                ));
            }
            EditorSelection::Err(message, range) => {
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroClose,
                    None,
                    vec![close_span.clone()],
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_close",
                        message: message.clone(),
                        range: Some(*range),
                        rewrite: None,
                    }],
                ));
            }
        };
        let mut base_spans = selection_spans(lexed_selection);
        match lex_close_log_bullets_with_clips(
            &item.lines[1..],
            first,
            lexed_selection.in_progress.as_deref(),
            &lexed_selection.park,
            &lexed_selection.complete,
            &lexed_selection.drop,
            lexed_selection.park_all,
            lexed_selection.complete_all,
            occurrences,
        ) {
            Ok(lexed) => {
                for entry in &lexed.entries {
                    // Empty slot text_range covers the whole bullet,
                    // including `%c`; a summary span there would overlap
                    // the clip span and merge_spans would drop the clip.
                    if !entry.text.is_empty() && !entry.text.contains("[[") {
                        base_spans
                            .push(close_log_summary_span(entry.text_range));
                    }
                    // Positional entries carry no index range, like a
                    // defaulted inline entry: no index span.
                    if let Some((start, end)) = entry.index_range {
                        base_spans.push(Span {
                            start,
                            end,
                            kind: SpanKind::PomodoroCloseLogIndex,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                }
                if lexed.dangling.is_empty() {
                    base_spans.sort_by_key(|span| (span.start, span.end));
                    let mut spec =
                        close_spec_from_lex(first.to_string(), lexed_selection)
                            .with_size(size.clone());
                    spec.log = log_entries_from_lex(&lexed.entries);
                    return Some(editor_close_outcome(
                        item,
                        parent_trimmed,
                        EditorMode::PomodoroClose,
                        Some(spec),
                        base_spans,
                        Vec::new(),
                        Vec::new(),
                    ));
                }
                for dangling in &lexed.dangling {
                    base_spans.push(Span {
                        start: dangling.index_range.0,
                        end: dangling.index_range.1,
                        kind: SpanKind::InteractivePlaceholder,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                base_spans.sort_by_key(|span| (span.start, span.end));
                let mut spec =
                    close_spec_from_lex(first.to_string(), lexed_selection)
                        .with_size(size.clone());
                spec.log = log_entries_from_lex(&lexed.entries);
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::Incomplete,
                    Some(spec),
                    base_spans,
                    vec![Need::PomodoroCloseLogText],
                    Vec::new(),
                ));
            }
            Err(error) => {
                let spans = selection_spans(lexed_selection);
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroClose,
                    None,
                    spans,
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_close",
                        message: error.message,
                        range: Some(error.range),
                        rewrite: None,
                    }],
                ));
            }
        }
    }
    // A parent line with an inline Work Log entry: the text after the
    // close token lexes through the shared inline lexer, so the editor
    // reports the same message and byte range as execution. The draft split
    // already separated any trailing session chain.
    let lexed_selection = match editor_selection {
        EditorSelection::Incomplete(incomplete, spans) => {
            return Some(editor_close_outcome(
                item,
                parent_trimmed,
                EditorMode::Incomplete,
                Some(
                    close_spec_from_incomplete(first.to_string(), &incomplete)
                        .with_size(size.clone()),
                ),
                spans,
                vec![Need::PomodoroCloseTask],
                Vec::new(),
            ));
        }
        EditorSelection::Err(message, range) => {
            return Some(editor_close_outcome(
                item,
                parent_trimmed,
                EditorMode::PomodoroClose,
                None,
                vec![close_span.clone()],
                Vec::new(),
                vec![Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_pomodoro_close",
                    message,
                    range: Some(range),
                    rewrite: None,
                }],
            ));
        }
        EditorSelection::Plain(lex) => lex,
    };
    let mut base_spans = selection_spans(&lexed_selection);
    let parent_raw = &parent.raw;
    let line_tokens = super::editor_parse::tokenize_line_with_spans(parent_raw);
    let tail_tokens: Vec<Token<'_>> =
        if line_tokens.first().is_some_and(|token| token.text == first) {
            line_tokens[1..].to_vec()
        } else {
            let mut skipped = false;
            let mut tail = Vec::new();
            for token in line_tokens {
                if !skipped && token.text == first {
                    skipped = true;
                    continue;
                }
                if skipped {
                    tail.push(token);
                }
            }
            tail
        };
    let default_index = default_log_index_with_all(
        lexed_selection.in_progress.as_deref(),
        &lexed_selection.park,
        &lexed_selection.complete,
        &lexed_selection.drop,
        lexed_selection.park_all,
        lexed_selection.complete_all,
    );
    let has_bullet_child = item.lines[1..].iter().any(|line| {
        !matches!(
            classify_authored_line_capped(line.raw, TWO_LEVEL_CAP),
            AuthoredLineClass::EmptyOrPlaceholder
        )
    });
    match lex_close_inline_entry_with_all(
        &tail_tokens,
        first,
        lexed_selection.in_progress.as_deref(),
        &lexed_selection.park,
        &lexed_selection.complete,
        &lexed_selection.drop,
        lexed_selection.park_all,
        lexed_selection.complete_all,
    ) {
        Err(error) => {
            let spans = selection_spans(&lexed_selection);
            Some(editor_close_outcome(
                item,
                parent_trimmed,
                EditorMode::PomodoroClose,
                None,
                spans,
                Vec::new(),
                vec![Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_pomodoro_close",
                    message: error.message,
                    range: Some(error.range),
                    rewrite: None,
                }],
            ))
        }
        Ok(CloseInlineLex::Dangling { index, index_range }) => {
            if has_bullet_child {
                let bullet = match index {
                    Some(number) => format!("- {number}"),
                    None => "- *".to_string(),
                };
                let mut spans = selection_spans(&lexed_selection);
                spans.push(Span {
                    start: index_range.0,
                    end: index_range.1,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                spans.sort_by_key(|span| (span.start, span.end));
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroClose,
                    None,
                    spans,
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_close",
                        message: close_inline_mixing_error(&bullet),
                        range: Some(index_range),
                        rewrite: None,
                    }],
                ));
            }
            if let Some(clip) = super::clip_placement::clip_request_in_range(
                occurrences,
                parent.raw.start,
                parent.raw.end,
            ) {
                let mut spec =
                    close_spec_from_lex(first.to_string(), &lexed_selection)
                        .with_size(size.clone());
                spec.log = vec![inline_dangling_clip_slot(
                    index,
                    clip,
                    ClipSourceIdentity {
                        line: parent.line_number,
                        start: parent.raw.start,
                        end: parent.raw.end,
                        ordinal: 0,
                    },
                    first,
                    default_index,
                )];
                base_spans.sort_by_key(|span| (span.start, span.end));
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroClose,
                    Some(spec),
                    base_spans,
                    Vec::new(),
                    Vec::new(),
                ));
            }
            base_spans.push(Span {
                start: index_range.0,
                end: index_range.1,
                kind: SpanKind::InteractivePlaceholder,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            base_spans.sort_by_key(|span| (span.start, span.end));
            let mut spec =
                close_spec_from_lex(first.to_string(), &lexed_selection)
                    .with_size(size.clone());
            spec.log = Vec::new();
            Some(editor_close_outcome(
                item,
                parent_trimmed,
                EditorMode::Incomplete,
                Some(spec),
                base_spans,
                vec![Need::PomodoroCloseLogText],
                Vec::new(),
            ))
        }
        Ok(entry @ CloseInlineLex::Entry { .. }) => {
            let (index, index_range, text, text_range, all) = match &entry {
                CloseInlineLex::Entry {
                    index,
                    index_range,
                    text,
                    text_range,
                    all,
                } => (*index, *index_range, text.clone(), *text_range, *all),
                CloseInlineLex::Dangling { .. } => unreachable!(),
            };
            if has_bullet_child {
                // A star inline entry suggests the star bullet; a
                // defaulted inline entry beside unnumbered bullets
                // suggests the unnumbered form: a numbered suggestion
                // would itself fail as mixed numbering.
                let bullet = if all {
                    format!("- * {text}")
                } else if index_range.is_none()
                    && close_first_bullet_is_unnumbered(&item.lines[1..])
                {
                    format!("- {text}")
                } else {
                    format!("- {} {text}", index.unwrap_or(1))
                };
                let mut spans = selection_spans(&lexed_selection);
                if let Some((start, end)) = index_range {
                    spans.push(Span {
                        start,
                        end,
                        kind: SpanKind::PomodoroCloseLogIndex,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
                spans.sort_by_key(|span| (span.start, span.end));
                return Some(editor_close_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroClose,
                    None,
                    spans,
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_close",
                        message: close_inline_mixing_error(&bullet),
                        range: Some(text_range),
                        rewrite: None,
                    }],
                ));
            }
            if let Some((start, end)) = index_range {
                base_spans.push(Span {
                    start,
                    end,
                    kind: SpanKind::PomodoroCloseLogIndex,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            if !text.contains("[[") {
                base_spans.push(close_log_summary_span(text_range));
            }
            base_spans.sort_by_key(|span| (span.start, span.end));
            let mut spec =
                close_spec_from_lex(first.to_string(), &lexed_selection)
                    .with_size(size.clone());
            spec.log =
                vec![log_entry_from_inline(&entry, first, default_index)];
            Some(editor_close_outcome(
                item,
                first,
                EditorMode::PomodoroClose,
                Some(spec),
                base_spans,
                Vec::new(),
                Vec::new(),
            ))
        }
    }
}

/// Byte ranges for one cleanly lexed inline Work Log entry on a close or
/// past parent line. `entry_start`/`entry_end` cover the verbatim source
/// from the index token, `*`, or first text token through the last text
/// token. `token_end` is the owning close or past token's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CloseInlineEntrySite {
    pub(crate) token_end: usize,
    pub(crate) entry_start: usize,
    pub(crate) entry_end: usize,
    pub(crate) dangling: bool,
    /// True when the entry typed its index (not a defaulted or star entry).
    pub(crate) typed_index: bool,
}

/// How a parent line relates to an inline Work Log entry. `OtherTail`
/// covers a non-empty tail that is not a clean entry (all-link past tails
/// and lex errors), matching [`cursor_in_close_log_text`]'s early false.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineCloseParent {
    None,
    Entry(CloseInlineEntrySite),
    OtherTail,
}

fn site_from_lex(
    token_end: usize,
    lexed: CloseInlineLex,
) -> CloseInlineEntrySite {
    match lexed {
        CloseInlineLex::Entry {
            index_range,
            text_range,
            all,
            ..
        } => CloseInlineEntrySite {
            token_end,
            entry_start: index_range
                .map(|(start, _)| start)
                .unwrap_or(text_range.0),
            entry_end: text_range.1,
            dangling: false,
            typed_index: index_range.is_some() && !all,
        },
        CloseInlineLex::Dangling { index_range, .. } => CloseInlineEntrySite {
            token_end,
            entry_start: index_range.0,
            entry_end: index_range.1,
            dangling: true,
            typed_index: false,
        },
    }
}

/// Re-lex a parent line's inline Work Log entry the same way
/// [`cursor_in_close_log_text`] does. Chain owners pass their truncated
/// owner slice so a trailing session operator is not eaten as entry text.
pub(crate) fn inline_close_parent(parent: &RawLine<'_>) -> InlineCloseParent {
    let tokens = super::editor_parse::tokenize_line_with_spans(parent);
    if tokens.is_empty() {
        return InlineCloseParent::None;
    }
    let trimmed = parent.text.trim();
    let Some(head) = trimmed.split_whitespace().next() else {
        return InlineCloseParent::None;
    };
    // Past tokens (including spaced exact names) suppress completion
    // in their inline entries and child logs the same way closes do.
    // Check Past first so `x=` never falls through to the Close path
    // below (which would truncate a spaced literal at `head`).
    if let Some(past_len) = super::item::past_token_len(trimmed) {
        let raw_token = trimmed.get(..past_len).unwrap_or(trimmed);
        let Some(split) = super::past::split_past_token(raw_token) else {
            return InlineCloseParent::None;
        };
        match super::past::validate_past_e(raw_token, &split) {
            super::past::PastEOutcome::Valid(_) => {}
            _ => return InlineCloseParent::None,
        };
        let token_abs =
            parent.start + (parent.text.len() - parent.text.trim_start().len());
        let token_end = token_abs + raw_token.len();
        let close_base = token_abs + split.close_offset;
        let (in_progress, park, complete, drop, park_all, complete_all) =
            match super::close_selection::lex_close_selection(
                &split.close_text,
                close_base,
                raw_token,
            ) {
                Ok(super::close_selection::CloseSelectionOutcome::Valid(
                    lex,
                )) => (
                    lex.in_progress,
                    lex.park,
                    lex.complete,
                    lex.drop,
                    lex.park_all,
                    lex.complete_all,
                ),
                _ => return InlineCloseParent::None,
            };
        let tail_text = trimmed.get(raw_token.len()..).unwrap_or("");
        if tail_text.is_empty() {
            return InlineCloseParent::None;
        }
        let tail_start = token_abs + raw_token.len();
        let tail_raw = RawLine {
            text: tail_text,
            start: tail_start,
            end: tail_start + tail_text.len(),
        };
        let tail = tokenize_line_with_spans(&tail_raw);
        if tail.is_empty() {
            return InlineCloseParent::None;
        }
        // An all-link tail holds task links and `:` picker queries,
        // never Work Log text, so its tokens keep their completion.
        if tail
            .iter()
            .all(|token| is_past_task_link_tail_token(token.text))
        {
            return InlineCloseParent::OtherTail;
        }
        return match lex_close_inline_entry_with_all(
            &tail,
            raw_token,
            in_progress.as_deref(),
            &park,
            &complete,
            &drop,
            park_all,
            complete_all,
        ) {
            Ok(lexed) => {
                InlineCloseParent::Entry(site_from_lex(token_end, lexed))
            }
            Err(_) => InlineCloseParent::OtherTail,
        };
    }
    if !matches!(
        super::item::session_equals_token(head),
        Some(super::item::EqualsToken::Close)
    ) {
        return InlineCloseParent::None;
    }
    if super::close_selection::retired_whole_item_close_rewrite(head).is_some()
    {
        return InlineCloseParent::None;
    }
    let after_x = super::close_selection::whole_item_close_after_x(head);
    let (in_progress, park, complete, drop, park_all, complete_all) =
        match after_x {
            None => (None, Vec::new(), Vec::new(), Vec::new(), false, false),
            Some(after) => {
                let base = parent.start
                    + (parent.text.len() - parent.text.trim_start().len())
                    + (head.len() - after.len());
                match super::close_selection::lex_close_selection(
                    after, base, head,
                ) {
                    Ok(
                        super::close_selection::CloseSelectionOutcome::Valid(
                            lex,
                        ),
                    ) => (
                        lex.in_progress,
                        lex.park,
                        lex.complete,
                        lex.drop,
                        lex.park_all,
                        lex.complete_all,
                    ),
                    _ => return InlineCloseParent::None,
                }
            }
        };
    let tail: Vec<Token<'_>> =
        if tokens.first().is_some_and(|token| token.text == head) {
            tokens[1..].to_vec()
        } else {
            return InlineCloseParent::None;
        };
    if tail.is_empty() {
        return InlineCloseParent::None;
    }
    let token_end = tokens[0].end;
    match lex_close_inline_entry_with_all(
        &tail,
        head,
        in_progress.as_deref(),
        &park,
        &complete,
        &drop,
        park_all,
        complete_all,
    ) {
        Ok(lexed) => InlineCloseParent::Entry(site_from_lex(token_end, lexed)),
        Err(_) => InlineCloseParent::OtherTail,
    }
}

/// `true` when `cursor` sits in Work Log text: a bullet line (any physical
/// line after the parent line inside a close item) or an inline entry on
/// the close line itself (from the entry's first byte through the line end).
/// Line-based, so a chain close whose range contains later parent-line tokens
/// still matches for bullets. Entry text is literal for `@` / `:` / drawers;
/// `%` still opens the directive menu so `%c` can nest under an entry. Note
/// and heading wikilink completion keeps working. Named-start completion on
/// trail tokens keeps working because the owner's line ends at the entry.
pub(crate) fn cursor_in_close_log_text(raw_text: &str, cursor: usize) -> bool {
    let draft = super::draft::split_capture_draft(raw_text);
    for item in &draft.items {
        let Some(line_index) = item.lines.iter().position(|line| {
            cursor >= line.raw.start && cursor <= line.raw.end
        }) else {
            continue;
        };
        if line_index > 0 {
            return parse_editor_close_item(item, &[]).is_some();
        }
        // Parent line: suppress only inside an inline entry.
        let parent = &item.lines[0];
        match inline_close_parent(&parent.raw) {
            InlineCloseParent::Entry(site) => {
                return cursor >= site.entry_start && cursor <= parent.raw.end;
            }
            InlineCloseParent::OtherTail => return false,
            InlineCloseParent::None => {}
        }
    }
    false
}

/// Build a whole-item past outcome for the live editor.
fn editor_past_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    mode: EditorMode,
    pomodoro_past: Option<PomodoroPastSpec>,
    section: Option<String>,
    spans: Vec<Span>,
    needs: Vec<Need>,
    diagnostics: Vec<Diagnostic>,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode,
            route: None,
            section,
            block_id: None,
            needs,
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics,
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

/// Whole-item `x=` past Pomodoro for the live editor. Mirrors the execution
/// Past branch but never fails: valid tokens report `pomodoro_past` with the
/// spec and `section` set to the typed name, malformed `E` reports
/// `pomodoro_past` plus one `invalid_pomodoro_past` diagnostic, and unfinished
/// input reports `incomplete` with the existing needs. Spans cover exactly
/// the table in the plan: `pomodoro_past` over `x=` plus a leading count and
/// over a trailing count, `pomodoro_name` over the name only,
/// `pomodoro_past_repair` over the repair `!`, `pomodoro_close` over the
/// second `=`, plus the existing close selection/log spans.
fn parse_editor_past_item<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    len: usize,
    occurrences: &[super::directive::DirectiveOccurrence],
) -> Option<EditorItemOutcome<'a>> {
    use super::past::{
        split_past_token, validate_past_e, PastEOutcome, PastNeed,
    };
    let parent = item.lines.first().expect("nonempty item");
    let parent_text = parent.raw.text;
    let leading = parent_text.len() - parent_text.trim_start().len();
    let token_start = parent.raw.start + leading;
    let raw_token = parent_trimmed.get(..len).unwrap_or(parent_trimmed);
    let token_end = token_start + raw_token.len();
    let mk_span = |start: usize, end: usize, kind: SpanKind| Span {
        start,
        end,
        kind,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    };
    // Base Past spans for a valid `E` (leading count, name, repair,
    // second `=`). Used for valid outcomes; invalid outcomes use a single
    // token span plus a diagnostic.
    let past_token_spans = |valid: &super::past::PastEValid,
                            split: &super::past::PastSplit|
     -> Vec<Span> {
        let mut spans = Vec::new();
        // `x=` plus a leading count.
        let leading_end = if let Some((s, e)) = valid.blocks_range {
            if s == 2 {
                token_start + e
            } else {
                token_start + 2
            }
        } else {
            token_start + 2
        };
        spans.push(mk_span(token_start, leading_end, SpanKind::PomodoroPast));
        // Trailing count as a second `pomodoro_past` (glued digits only).
        if let Some((s, e)) = valid.blocks_range
            && s != 2
        {
            spans.push(mk_span(
                token_start + s,
                token_start + e,
                SpanKind::PomodoroPast,
            ));
        }
        // Name only.
        if let Some((s, e)) = valid.name_range {
            // For literals the range already covers quotes.
            spans.push(mk_span(
                token_start + s,
                token_start + e,
                SpanKind::PomodoroName,
            ));
        }
        // Segment suffix bytes (`~` through an optional `+`).
        if let Some((s, e)) = valid.segment_range {
            spans.push(mk_span(
                token_start + s,
                token_start + e,
                SpanKind::PomodoroPastSegment,
            ));
        }
        // Repair `!` only.
        if split.repair
            && let Some(off) = split.repair_offset
        {
            spans.push(mk_span(
                token_start + off,
                token_start + off + 1,
                SpanKind::PomodoroPastRepair,
            ));
        }
        // Second `=` only.
        if split.has_second_eq
            && let Some(off) = split.second_eq_offset
        {
            spans.push(mk_span(
                token_start + off,
                token_start + off + 1,
                SpanKind::PomodoroClose,
            ));
        }
        spans
    };
    let split = split_past_token(raw_token)?;
    let valid = match validate_past_e(raw_token, &split) {
        PastEOutcome::Invalid(message) => {
            return Some(editor_past_outcome(
                item,
                parent_trimmed,
                EditorMode::PomodoroPast,
                None,
                None,
                vec![mk_span(token_start, token_end, SpanKind::PomodoroPast)],
                Vec::new(),
                vec![Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_pomodoro_past",
                    message,
                    range: Some((token_start, token_end)),
                    rewrite: None,
                }],
            ));
        }
        PastEOutcome::Incomplete { need, message: _ } => {
            let needs = match need {
                PastNeed::Name => vec![Need::PomodoroName],
            };
            // Placeholder treatment mirrors named starts: an empty `#`
            // gets an interactive placeholder over `#`, and an unterminated
            // literal gets spans for what was typed.
            let mut spans =
                vec![mk_span(token_start, token_end, SpanKind::PomodoroPast)];
            if raw_token.ends_with('#') {
                let hash_at = token_end - 1;
                spans.push(mk_span(
                    hash_at,
                    hash_at + 1,
                    SpanKind::InteractivePlaceholder,
                ));
            }
            spans.sort_by_key(|s| (s.start, s.end));
            return Some(editor_past_outcome(
                item,
                parent_trimmed,
                EditorMode::Incomplete,
                None,
                None,
                spans,
                needs,
                Vec::new(),
            ));
        }
        PastEOutcome::Valid(valid) => valid,
    };
    let section = valid.name.clone();
    let base_past_spans = past_token_spans(&valid, &split);
    // Lex the close part after the second `=` with absolute offsets.
    let close_base = token_start + split.close_offset;
    let lexed_selection =
        match lex_close_selection(&split.close_text, close_base, raw_token) {
            Ok(CloseSelectionOutcome::Valid(lex)) => lex,
            Ok(CloseSelectionOutcome::Incomplete(incomplete)) => {
                // Dangling `,`/`~`/`@` in the close part: incomplete needing
                // `pomodoro_close_task` with a partial Past spec and a
                // placeholder over the separator.
                let mut spans = base_past_spans.clone();
                // Close sub-spans for what was typed.
                if let Some((s, e)) = incomplete.in_progress_range {
                    spans.push(mk_span(
                        s,
                        e,
                        SpanKind::PomodoroCloseInProgress,
                    ));
                }
                if let Some((s, e)) = incomplete.park_range {
                    spans.push(mk_span(s, e, SpanKind::PomodoroClosePark));
                }
                if let Some((s, e)) = incomplete.complete_range {
                    spans.push(mk_span(s, e, SpanKind::PomodoroCloseComplete));
                }
                if let Some((s, e)) = incomplete.drop_range {
                    spans.push(mk_span(s, e, SpanKind::PomodoroCloseDrop));
                }
                spans.push(mk_span(
                    incomplete.separator_range.0,
                    incomplete.separator_range.1,
                    SpanKind::InteractivePlaceholder,
                ));
                spans.sort_by_key(|s| (s.start, s.end));
                let partial_close = close_spec_from_incomplete(
                    split.close_text.clone(),
                    &incomplete,
                );
                let spec = PomodoroPastSpec {
                    raw: raw_token.to_string(),
                    name: valid.name.clone(),
                    name_is_literal: valid.name_is_literal,
                    blocks: valid.blocks,
                    blocks_typed: valid.blocks_typed,
                    repair: split.repair,
                    segment: valid.segment.clone(),
                    links: Vec::new(),
                    close: partial_close,
                    stack: PastStackPos {
                        index: 0,
                        size: 0,
                        offset_blocks: 0,
                        pin: None,
                        lead_blocks: None,
                    },
                };
                return Some(editor_past_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::Incomplete,
                    Some(spec),
                    section,
                    spans,
                    vec![Need::PomodoroCloseTask],
                    Vec::new(),
                ));
            }
            Err(error) => {
                let mut spans = base_past_spans.clone();
                spans.sort_by_key(|s| (s.start, s.end));
                return Some(editor_past_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroPast,
                    None,
                    None,
                    spans,
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_past",
                        message: error.message,
                        range: Some(error.range),
                        rewrite: None,
                    }],
                ));
            }
        };
    // Close sub-spans for the valid selection.
    let mut close_sub_spans = Vec::new();
    if let Some((s, e)) = lexed_selection.in_progress_range {
        close_sub_spans.push(mk_span(s, e, SpanKind::PomodoroCloseInProgress));
    }
    if let Some((s, e)) = lexed_selection.park_range {
        close_sub_spans.push(mk_span(s, e, SpanKind::PomodoroClosePark));
    }
    if let Some((s, e)) = lexed_selection.complete_range {
        close_sub_spans.push(mk_span(s, e, SpanKind::PomodoroCloseComplete));
    }
    if let Some((s, e)) = lexed_selection.drop_range {
        close_sub_spans.push(mk_span(s, e, SpanKind::PomodoroCloseDrop));
    }
    let single_token_parent = parent_trimmed == raw_token;
    if single_token_parent && item.lines.len() == 1 {
        let mut spans = base_past_spans.clone();
        spans.extend(close_sub_spans.clone());
        spans.sort_by_key(|s| (s.start, s.end));
        let close =
            close_spec_from_lex(split.close_text.clone(), &lexed_selection);
        let spec = PomodoroPastSpec {
            raw: raw_token.to_string(),
            name: valid.name.clone(),
            name_is_literal: valid.name_is_literal,
            blocks: valid.blocks,
            blocks_typed: valid.blocks_typed,
            repair: split.repair,
            segment: valid.segment.clone(),
            links: Vec::new(),
            close,
            stack: PastStackPos {
                index: 0,
                size: 0,
                offset_blocks: 0,
                pin: None,
                lead_blocks: None,
            },
        };
        return Some(editor_past_outcome(
            item,
            parent_trimmed,
            EditorMode::PomodoroPast,
            Some(spec),
            section,
            spans,
            Vec::new(),
            Vec::new(),
        ));
    }
    if single_token_parent {
        match lex_close_log_bullets_with_clips(
            &item.lines[1..],
            raw_token,
            lexed_selection.in_progress.as_deref(),
            &lexed_selection.park,
            &lexed_selection.complete,
            &lexed_selection.drop,
            lexed_selection.park_all,
            lexed_selection.complete_all,
            occurrences,
        ) {
            Ok(lexed) => {
                let mut spans = base_past_spans.clone();
                spans.extend(close_sub_spans.clone());
                for entry in &lexed.entries {
                    if !entry.text.is_empty() && !entry.text.contains("[[") {
                        spans.push(mk_span(
                            entry.text_range.0,
                            entry.text_range.1,
                            SpanKind::PomodoroCloseLogSummary,
                        ));
                    }
                    if let Some((s, e)) = entry.index_range {
                        spans.push(mk_span(
                            s,
                            e,
                            SpanKind::PomodoroCloseLogIndex,
                        ));
                    }
                }
                if lexed.dangling.is_empty() {
                    spans.sort_by_key(|s| (s.start, s.end));
                    let mut close = close_spec_from_lex(
                        split.close_text.clone(),
                        &lexed_selection,
                    );
                    close.log = log_entries_from_lex(&lexed.entries);
                    let spec = PomodoroPastSpec {
                        raw: raw_token.to_string(),
                        name: valid.name.clone(),
                        name_is_literal: valid.name_is_literal,
                        blocks: valid.blocks,
                        blocks_typed: valid.blocks_typed,
                        repair: split.repair,
                        segment: valid.segment.clone(),
                        links: Vec::new(),
                        close,
                        stack: PastStackPos {
                            index: 0,
                            size: 0,
                            offset_blocks: 0,
                            pin: None,
                            lead_blocks: None,
                        },
                    };
                    return Some(editor_past_outcome(
                        item,
                        parent_trimmed,
                        EditorMode::PomodoroPast,
                        Some(spec),
                        section,
                        spans,
                        Vec::new(),
                        Vec::new(),
                    ));
                }
                for dangling in &lexed.dangling {
                    spans.push(mk_span(
                        dangling.index_range.0,
                        dangling.index_range.1,
                        SpanKind::InteractivePlaceholder,
                    ));
                }
                spans.sort_by_key(|s| (s.start, s.end));
                let mut close = close_spec_from_lex(
                    split.close_text.clone(),
                    &lexed_selection,
                );
                close.log = log_entries_from_lex(&lexed.entries);
                let spec = PomodoroPastSpec {
                    raw: raw_token.to_string(),
                    name: valid.name.clone(),
                    name_is_literal: valid.name_is_literal,
                    blocks: valid.blocks,
                    blocks_typed: valid.blocks_typed,
                    repair: split.repair,
                    segment: valid.segment.clone(),
                    links: Vec::new(),
                    close,
                    stack: PastStackPos {
                        index: 0,
                        size: 0,
                        offset_blocks: 0,
                        pin: None,
                        lead_blocks: None,
                    },
                };
                return Some(editor_past_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::Incomplete,
                    Some(spec),
                    section,
                    spans,
                    vec![Need::PomodoroCloseLogText],
                    Vec::new(),
                ));
            }
            Err(error) => {
                let mut spans = base_past_spans.clone();
                spans.extend(close_sub_spans.clone());
                spans.sort_by_key(|s| (s.start, s.end));
                return Some(editor_past_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroPast,
                    None,
                    None,
                    spans,
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_past",
                        message: error.message,
                        range: Some(error.range),
                        rewrite: None,
                    }],
                ));
            }
        }
    }
    // Inline entry: tail after the Past token.
    let tail_text = parent_trimmed.get(raw_token.len()..).unwrap_or("");
    let tail_start = token_start + raw_token.len();
    let tail_raw = RawLine {
        text: tail_text,
        start: tail_start,
        end: tail_start + tail_text.len(),
    };
    let tail_tokens = tokenize_line_with_spans(&tail_raw);
    let has_bullet_child = item.lines[1..].iter().any(|line| {
        !matches!(
            classify_authored_line_capped(line.raw, TWO_LEVEL_CAP),
            AuthoredLineClass::EmptyOrPlaceholder
        )
    });
    match lex_past_task_link_tail(&tail_tokens) {
        Err(message) => {
            let mut spans = base_past_spans.clone();
            spans.extend(close_sub_spans.clone());
            spans.sort_by_key(|span| (span.start, span.end));
            let range = tail_tokens
                .first()
                .zip(tail_tokens.last())
                .map(|(first, last)| (first.start, last.end));
            return Some(editor_past_outcome(
                item,
                parent_trimmed,
                EditorMode::PomodoroPast,
                None,
                None,
                spans,
                Vec::new(),
                vec![Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_pomodoro_past",
                    message,
                    range,
                    rewrite: None,
                }],
            ));
        }
        Ok(Some(tail)) => {
            let links = tail.links;
            let mut spans = base_past_spans.clone();
            spans.extend(close_sub_spans.clone());
            for link in &tail.spans {
                let (route_kind, id_kind) = if link.active {
                    (SpanKind::ActiveTaskRoute, SpanKind::ActiveTaskBlockId)
                } else {
                    (SpanKind::PomodoroRoute, SpanKind::PomodoroBlockId)
                };
                spans.push(mk_span(link.route.0, link.route.1, route_kind));
                spans.push(mk_span(link.block_id.0, link.block_id.1, id_kind));
            }
            // A `:query` is the task picker for the next link: the item
            // stays incomplete until the user picks a task.
            for query in &tail.queries {
                spans.push(mk_span(
                    query.range.0,
                    query.range.1,
                    SpanKind::InteractivePlaceholder,
                ));
            }
            let mut close =
                close_spec_from_lex(split.close_text.clone(), &lexed_selection);
            let mut needs = Vec::new();
            if !tail.queries.is_empty() {
                needs.push(Need::TaskLink);
            }
            let mut diagnostics = Vec::new();
            if has_bullet_child {
                match lex_close_log_bullets_with_clips(
                    &item.lines[1..],
                    raw_token,
                    lexed_selection.in_progress.as_deref(),
                    &lexed_selection.park,
                    &lexed_selection.complete,
                    &lexed_selection.drop,
                    lexed_selection.park_all,
                    lexed_selection.complete_all,
                    occurrences,
                ) {
                    Ok(lexed) => {
                        for entry in &lexed.entries {
                            if !entry.text.is_empty()
                                && !entry.text.contains("[[")
                            {
                                spans.push(mk_span(
                                    entry.text_range.0,
                                    entry.text_range.1,
                                    SpanKind::PomodoroCloseLogSummary,
                                ));
                            }
                            if let Some((start, end)) = entry.index_range {
                                spans.push(mk_span(
                                    start,
                                    end,
                                    SpanKind::PomodoroCloseLogIndex,
                                ));
                            }
                        }
                        close.log = log_entries_from_lex(&lexed.entries);
                        if !lexed.dangling.is_empty() {
                            for dangling in &lexed.dangling {
                                spans.push(mk_span(
                                    dangling.index_range.0,
                                    dangling.index_range.1,
                                    SpanKind::InteractivePlaceholder,
                                ));
                            }
                            needs.push(Need::PomodoroCloseLogText);
                        }
                    }
                    Err(error) => diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_past",
                        message: error.message,
                        range: Some(error.range),
                        rewrite: None,
                    }),
                }
            }
            spans.sort_by_key(|span| (span.start, span.end));
            if !diagnostics.is_empty() {
                return Some(editor_past_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroPast,
                    None,
                    None,
                    spans,
                    Vec::new(),
                    diagnostics,
                ));
            }
            let spec = PomodoroPastSpec {
                raw: raw_token.to_string(),
                name: valid.name.clone(),
                name_is_literal: valid.name_is_literal,
                blocks: valid.blocks,
                blocks_typed: valid.blocks_typed,
                repair: split.repair,
                segment: valid.segment.clone(),
                links,
                close,
                stack: PastStackPos {
                    index: 0,
                    size: 0,
                    offset_blocks: 0,
                    pin: None,
                    lead_blocks: None,
                },
            };
            return Some(editor_past_outcome(
                item,
                parent_trimmed,
                if needs.is_empty() {
                    EditorMode::PomodoroPast
                } else {
                    EditorMode::Incomplete
                },
                Some(spec),
                section,
                spans,
                needs,
                Vec::new(),
            ));
        }
        Ok(None) => {}
    }
    let default_index = default_log_index_with_all(
        lexed_selection.in_progress.as_deref(),
        &lexed_selection.park,
        &lexed_selection.complete,
        &lexed_selection.drop,
        lexed_selection.park_all,
        lexed_selection.complete_all,
    );
    match lex_close_inline_entry_with_all(
        &tail_tokens,
        raw_token,
        lexed_selection.in_progress.as_deref(),
        &lexed_selection.park,
        &lexed_selection.complete,
        &lexed_selection.drop,
        lexed_selection.park_all,
        lexed_selection.complete_all,
    ) {
        Err(error) => {
            let mut spans = base_past_spans.clone();
            spans.extend(close_sub_spans.clone());
            spans.sort_by_key(|s| (s.start, s.end));
            Some(editor_past_outcome(
                item,
                parent_trimmed,
                EditorMode::PomodoroPast,
                None,
                None,
                spans,
                Vec::new(),
                vec![Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_pomodoro_past",
                    message: error.message,
                    range: Some(error.range),
                    rewrite: None,
                }],
            ))
        }
        Ok(CloseInlineLex::Dangling { index, index_range }) => {
            if has_bullet_child {
                let bullet = match index {
                    Some(number) => format!("- {number}"),
                    None => "- *".to_string(),
                };
                let mut spans = base_past_spans.clone();
                spans.extend(close_sub_spans.clone());
                spans.sort_by_key(|s| (s.start, s.end));
                return Some(editor_past_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroPast,
                    None,
                    None,
                    spans,
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_past",
                        message: close_inline_mixing_error(&bullet),
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    }],
                ));
            }
            if let Some(clip) = super::clip_placement::clip_request_in_range(
                occurrences,
                parent.raw.start,
                parent.raw.end,
            ) {
                let mut close = close_spec_from_lex(
                    split.close_text.clone(),
                    &lexed_selection,
                );
                close.log = vec![inline_dangling_clip_slot(
                    index,
                    clip,
                    ClipSourceIdentity {
                        line: parent.line_number,
                        start: parent.raw.start,
                        end: parent.raw.end,
                        ordinal: 0,
                    },
                    raw_token,
                    default_index,
                )];
                let spec = PomodoroPastSpec {
                    raw: raw_token.to_string(),
                    name: valid.name.clone(),
                    name_is_literal: valid.name_is_literal,
                    blocks: valid.blocks,
                    blocks_typed: valid.blocks_typed,
                    repair: split.repair,
                    segment: valid.segment.clone(),
                    links: Vec::new(),
                    close,
                    stack: PastStackPos {
                        index: 0,
                        size: 0,
                        offset_blocks: 0,
                        pin: None,
                        lead_blocks: None,
                    },
                };
                let mut spans = base_past_spans.clone();
                spans.extend(close_sub_spans.clone());
                spans.sort_by_key(|s| (s.start, s.end));
                return Some(editor_past_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroPast,
                    Some(spec),
                    section,
                    spans,
                    Vec::new(),
                    Vec::new(),
                ));
            }
            let mut spans = base_past_spans.clone();
            spans.extend(close_sub_spans.clone());
            spans.push(mk_span(
                index_range.0,
                index_range.1,
                SpanKind::PomodoroCloseLogIndex,
            ));
            spans.sort_by_key(|s| (s.start, s.end));
            let mut close =
                close_spec_from_lex(split.close_text.clone(), &lexed_selection);
            close.log = Vec::new();
            let spec = PomodoroPastSpec {
                raw: raw_token.to_string(),
                name: valid.name.clone(),
                name_is_literal: valid.name_is_literal,
                blocks: valid.blocks,
                blocks_typed: valid.blocks_typed,
                repair: split.repair,
                segment: valid.segment.clone(),
                links: Vec::new(),
                close,
                stack: PastStackPos {
                    index: 0,
                    size: 0,
                    offset_blocks: 0,
                    pin: None,
                    lead_blocks: None,
                },
            };
            Some(editor_past_outcome(
                item,
                parent_trimmed,
                EditorMode::Incomplete,
                Some(spec),
                section,
                spans,
                vec![Need::PomodoroCloseLogText],
                Vec::new(),
            ))
        }
        Ok(entry @ CloseInlineLex::Entry { .. }) => {
            let (index, index_range, text, text_range, all) = match &entry {
                CloseInlineLex::Entry {
                    index,
                    index_range,
                    text,
                    text_range,
                    all,
                } => (*index, *index_range, text.clone(), *text_range, *all),
                CloseInlineLex::Dangling { .. } => unreachable!(),
            };
            if has_bullet_child {
                let bullet = if all {
                    format!("- * {text}")
                } else if index_range.is_none()
                    && close_first_bullet_is_unnumbered(&item.lines[1..])
                {
                    format!("- {text}")
                } else {
                    format!("- {} {text}", index.unwrap_or(1))
                };
                let mut spans = base_past_spans.clone();
                spans.extend(close_sub_spans.clone());
                spans.sort_by_key(|s| (s.start, s.end));
                return Some(editor_past_outcome(
                    item,
                    parent_trimmed,
                    EditorMode::PomodoroPast,
                    None,
                    None,
                    spans,
                    Vec::new(),
                    vec![Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_past",
                        message: close_inline_mixing_error(&bullet),
                        range: Some((token_start, token_end)),
                        rewrite: None,
                    }],
                ));
            }
            let mut spans = base_past_spans.clone();
            spans.extend(close_sub_spans.clone());
            if let Some((s, e)) = index_range {
                spans.push(mk_span(s, e, SpanKind::PomodoroCloseLogIndex));
            }
            if !text.contains("[[") {
                spans.push(mk_span(
                    text_range.0,
                    text_range.1,
                    SpanKind::PomodoroCloseLogSummary,
                ));
            }
            spans.sort_by_key(|s| (s.start, s.end));
            let mut close =
                close_spec_from_lex(split.close_text.clone(), &lexed_selection);
            close.log =
                vec![log_entry_from_inline(&entry, raw_token, default_index)];
            let spec = PomodoroPastSpec {
                raw: raw_token.to_string(),
                name: valid.name.clone(),
                name_is_literal: valid.name_is_literal,
                blocks: valid.blocks,
                blocks_typed: valid.blocks_typed,
                repair: split.repair,
                segment: valid.segment.clone(),
                links: Vec::new(),
                close,
                stack: PastStackPos {
                    index: 0,
                    size: 0,
                    offset_blocks: 0,
                    pin: None,
                    lead_blocks: None,
                },
            };
            Some(editor_past_outcome(
                item,
                parent_trimmed,
                EditorMode::PomodoroPast,
                Some(spec),
                section,
                spans,
                Vec::new(),
                Vec::new(),
            ))
        }
    }
}

/// Build a whole-item close outcome for the live editor: the mode, the
/// additive spec (or none for a near miss), the `x`/list spans, the needs,
/// and at most one diagnostic.
#[allow(clippy::too_many_arguments)]
fn editor_close_outcome<'a>(
    item: &CaptureItem<'a>,
    parent_trimmed: &str,
    mode: EditorMode,
    pomodoro_close: Option<PomodoroCloseSpec>,
    spans: Vec<Span>,
    needs: Vec<Need>,
    diagnostics: Vec<Diagnostic>,
) -> EditorItemOutcome<'a> {
    EditorItemOutcome {
        item: EditorItemParse {
            index: item.index,
            start: item.start,
            end: item.end,
            line_start: item.line_start,
            line_end: item.line_end,
            body: parent_trimmed.to_string(),
            mode,
            route: None,
            section: None,
            block_id: None,
            needs,
            ref_listen: false,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close,
            pomodoro_past: None,
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: Vec::new(),
            dependency_target: None,
            task_complete: None,
            list: None,
            spans,
            diagnostics,
            sub_bullets: Vec::new(),
            has_local_destination: false,
            local_destination_markers: Vec::new(),
            drawer_bullet_target: None,
            targets: Vec::new(),
            merge_in: None,
            req_markers: Vec::new(),
            has_clip: false,
            sase_block: super::sase_block::SaseBlockIntent::NoEdit,
            copied_lines: Vec::new(),
        },
        declarations: Vec::new(),
    }
}

fn close_log_summary_span(range: (usize, usize)) -> Span {
    Span {
        start: range.0,
        end: range.1,
        kind: SpanKind::PomodoroCloseLogSummary,
        project_note: None,
        title: None,
        key: None,
        section_action: None,
    }
}
