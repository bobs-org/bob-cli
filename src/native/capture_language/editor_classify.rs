//! Editor token classification and diagnostics.

use super::close_selection::*;
use super::editor_model::*;
use super::item::{effective_start_timing, session_equals_token};
use super::line::*;
use super::markers::*;
use super::model::*;
use super::place::quoted_after_hash;
use super::pomodoro_literal::opens_exact_name;
use super::tokens::*;

/// A lexed `@<route>:<block-id>=x…` close suffix: either a valid selection
/// with its list spans, or a dangling separator with the partial spec and
/// the spans typed so far. Ranges are absolute byte offsets.
enum EditorCloseSuffix {
    Valid {
        in_progress: Option<(usize, usize)>,
        park: Option<(usize, usize)>,
        complete: Option<(usize, usize)>,
        drop: Option<(usize, usize)>,
    },
    Incomplete {
        spec: PomodoroCloseSpec,
        in_progress: Option<(usize, usize)>,
        park: Option<(usize, usize)>,
        complete: Option<(usize, usize)>,
        drop: Option<(usize, usize)>,
        separator: (usize, usize),
    },
}

/// Mirror `parse_capture_text_with_options`'s precedence: the leading
/// token wins when `leading` is set (only ever true for the parent line),
/// and only a plain `@route` token needs body text on the other side before
/// it routes at all.
pub(super) fn select_marker_token(
    tokens: &[Token<'_>],
    leading: bool,
) -> Option<(usize, TokenParse)> {
    if leading
        && let Some(first) = tokens.first()
        && let Some(parse) = classify_editor_token(first)
    {
        let requires_body = matches!(
            &parse,
            TokenParse::Marker(marker) if marker.requires_body
        );
        if !(requires_body && tokens.len() == 1) {
            return Some((0, parse));
        }
    }

    if tokens.len() >= 2 {
        let last = tokens.len() - 1;
        if let Some(parse) = classify_editor_token(&tokens[last]) {
            return Some((last, parse));
        }
    }

    None
}

/// Classify one `@...` token, returning `None` when the token is not
/// route-shaped at all and therefore stays literal body text.
pub(super) fn classify_global_token(token: &Token<'_>) -> TokenParse {
    let rest = match token.text.strip_prefix("@@") {
        Some(rest) => rest,
        None => {
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_global_destination",
                GLOBAL_DESTINATION_SHAPE_ERROR,
            ));
        }
    };
    if rest.contains('+')
        || rest.contains('#')
        || rest.contains('^')
        || rest.contains(':')
    {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_global_destination",
            &invalid_global_destination_place_error(token.text),
        ));
    }
    if rest.ends_with('!') {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "unsupported_explicit_toggle",
            EXPLICIT_TOGGLE_GLOBAL_ERROR,
        ));
    }
    if rest.is_empty() {
        return TokenParse::Marker(MarkerParse {
            mode: EditorMode::Incomplete,
            route: None,
            section: None,
            block_id: None,
            needs: vec![Need::Route],
            spans: vec![Span {
                start: token.start,
                end: token.end,
                kind: SpanKind::InteractivePlaceholder,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            }],
            requires_body: false,
            pomodoro_start: None,
            pomodoro_close: None,
            diagnostic: None,
        });
    }
    if !is_route_token(rest) {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_global_destination",
            GLOBAL_DESTINATION_ROUTE_ERROR,
        ));
    }
    TokenParse::Marker(MarkerParse {
        mode: EditorMode::Task,
        route: Some(rest.to_ascii_lowercase()),
        section: None,
        block_id: None,
        needs: Vec::new(),
        spans: vec![Span {
            start: token.start,
            end: token.end,
            kind: SpanKind::GlobalRoute,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        }],
        requires_body: false,
        pomodoro_start: None,
        pomodoro_close: None,
        diagnostic: None,
    })
}

pub(super) fn classify_editor_token(token: &Token<'_>) -> Option<TokenParse> {
    let text = token.text;
    if !text.starts_with('@') || text.starts_with("@@") {
        return None;
    }
    if is_sub_bullet_marker_candidate(text) {
        return Some(classify_sub_bullet_token(token));
    }
    if is_task_block_id_marker_candidate(text) {
        return Some(classify_task_block_id_token(token));
    }
    if is_retired_double_colon_marker_candidate(text) {
        return Some(classify_retired_double_colon_token(token));
    }
    if is_pomodoro_marker_candidate(text)
        || is_incomplete_pomodoro_marker_candidate(text)
    {
        return Some(classify_pomodoro_token(token));
    }
    classify_route_token(token).map(TokenParse::Marker)
}

/// `@:` and `@:<block-id>` never route in execution because the route is
/// still empty, so `is_pomodoro_marker_candidate` rejects them. They are
/// valid interactive states while the user is picking a target.
pub(super) fn is_incomplete_pomodoro_marker_candidate(token: &str) -> bool {
    if token.starts_with("@!") {
        return false;
    }
    token
        .strip_prefix('@')
        .is_some_and(|marker| marker.starts_with(':'))
}

pub(super) fn classify_sub_bullet_token(token: &Token<'_>) -> TokenParse {
    // A glued `#drawer!` is a drawer error, not an explicit-toggle error.
    if token.text.contains('#')
        && token.text.ends_with('!')
        && !token.text.contains('"')
        && !token.text.contains('“')
    {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "drawer_toggle",
            "`!` takes no drawer: write `@route+id!` without a `#drawer`",
        ));
    }
    if let Some(message) = explicit_toggle_unsupported_message(token.text) {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "unsupported_explicit_toggle",
            message,
        ));
    }
    let (token_text, explicit_toggle) =
        match exact_explicit_toggle_prefix(token.text) {
            Some(prefix) => (prefix, true),
            None => (token.text, false),
        };
    let marker = &token_text[1..];
    let (route_part, rest) =
        marker.split_once('+').expect("sub-bullet candidate");
    let (block_part, section_part) = match rest.split_once('#') {
        Some((block, section)) => (block, Some(section)),
        None => (rest, None),
    };

    if !route_part.is_empty() && !is_route_token(route_part) {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_sub_bullet_route",
            SUB_BULLET_ROUTE_ERROR,
        ));
    }
    if !block_part.is_empty() && !is_block_id(block_part) {
        if block_part.contains('@') {
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_sub_bullet_block_id",
                &sub_bullet_seal_hint_error(token.text),
            ));
        }
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_sub_bullet_block_id",
            SUB_BULLET_BLOCK_ID_ERROR,
        ));
    }
    // Drawer validation: empty stays incomplete, `!` refuses, quoted
    // literals must be valid drawer titles, slugs must be letter-start
    // alnum/hyphen.
    if let Some(section) = section_part
        && !section.is_empty()
        && section.ends_with('!')
        && !section.starts_with('"')
        && !section.starts_with('“')
    {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "drawer_toggle",
            "`!` takes no drawer: write `@route+id!` without a `#drawer`",
        ));
    }
    if let Some(section) = section_part
        && !section.is_empty()
    {
        if section.starts_with('"') || section.starts_with('“') {
            if !opens_exact_name(section) {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_drawer",
                    INVALID_DRAWER_ERROR,
                ));
            }
            let Some(quoted) = quoted_after_hash(section) else {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_drawer",
                    INVALID_DRAWER_ERROR,
                ));
            };
            if !quoted.complete {
                // Partial quoted: stays incomplete, handled below.
            } else {
                let canonical =
                    crate::native::capture_drawers::normalize_drawer_literal(
                        &quoted.decoded,
                    );
                let Some(_canonical) = canonical else {
                    return TokenParse::Invalid(token_diagnostic(
                        token,
                        "invalid_drawer",
                        INVALID_DRAWER_ERROR,
                    ));
                };
                if section.len() != quoted.literal_len {
                    return TokenParse::Invalid(token_diagnostic(
                        token,
                        "invalid_drawer",
                        INVALID_DRAWER_ERROR,
                    ));
                }
            }
        } else if !crate::native::capture_drawers::is_drawer_slug(section) {
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_drawer",
                INVALID_DRAWER_ERROR,
            ));
        }
    }

    let (route_kind, right_kind, complete_mode, third_kind, third_need) =
        if explicit_toggle {
            (
                SpanKind::TaskToggleRoute,
                SpanKind::TaskToggleBlockId,
                EditorMode::TaskToggle,
                SpanKind::Drawer,
                Need::Drawer,
            )
        } else {
            (
                SpanKind::SubBulletRoute,
                SpanKind::SubBulletBlockId,
                EditorMode::SubBullet,
                SpanKind::Drawer,
                Need::Drawer,
            )
        };
    let mut parsed = marker_parse(
        token,
        MarkerShape {
            sigil_len: 1,
            route_part,
            separator_len: 1,
            right_part: block_part,
            route_kind,
            right_kind,
            complete_mode,
            right_need: Need::Task,
            third: section_part.map(|part| MarkerThird {
                separator_len: 1,
                part,
                kind: third_kind,
                need: third_need,
            }),
            suffix: explicit_toggle.then_some(MarkerSuffix {
                len: 1,
                kind: SpanKind::TaskToggleExplicitToggle,
            }),
        },
    );
    // Drawer spans carry title/key when the name is valid: a slug's
    // create-title, or a quoted literal's preserved title. Parsing stays
    // lexical.
    if let Some(section) = section_part
        && !section.is_empty()
    {
        let drawer_meta: Option<(String, String)> =
            if section.starts_with('"') || section.starts_with('“') {
                quoted_after_hash(section)
                .filter(|quoted| quoted.complete)
                .and_then(|quoted| {
                    crate::native::capture_drawers::normalize_drawer_literal(
                        &quoted.decoded,
                    )
                })
                .map(|title| {
                    let key =
                        crate::native::capture_drawers::drawer_key(&title);
                    (title, key)
                })
            } else if crate::native::capture_drawers::is_drawer_slug(section) {
                let title =
                    super::place::format_notebook_section_create_title(section);
                let key = crate::native::capture_drawers::drawer_key(&title);
                Some((title, key))
            } else {
                None
            };
        if let Some((title, key)) = drawer_meta {
            for span in parsed.spans.iter_mut() {
                if span.kind == SpanKind::Drawer {
                    span.title = Some(title.clone());
                    span.key = Some(key.clone());
                }
            }
        }
    }
    TokenParse::Marker(parsed)
}

fn apply_project_note_create(
    spans: &mut Vec<Span>,
    exclude_last_placeholder: bool,
) {
    let len = spans.len();
    for (index, span) in spans.iter_mut().enumerate() {
        if span.kind == SpanKind::PomodoroName {
            continue;
        }
        // The trailing placeholder for a missing `#name` belongs to the
        // Pomodoro name, not to the sealed marker, so it keeps no modifier.
        if exclude_last_placeholder
            && index + 1 == len
            && span.kind == SpanKind::InteractivePlaceholder
        {
            continue;
        }
        span.project_note = Some(ProjectNoteForm::Create);
    }
}

fn insert_caret_separator_span(
    token: &Token<'_>,
    route_part: &str,
    marker_parse: &mut MarkerParse,
) {
    if route_part.is_empty() {
        return;
    }
    // Only insert when both route and block ID are present: otherwise the
    // placeholder already covers the `^` byte.
    let has_right = marker_parse
        .block_id
        .as_ref()
        .is_some_and(|id| !id.is_empty());
    if !has_right {
        return;
    }
    let sep_start = token.start + 1 + route_part.len();
    let sep_span = Span {
        start: sep_start,
        end: sep_start + 1,
        kind: SpanKind::ProjectNoteSeparator,
        project_note: Some(ProjectNoteForm::Create),
        title: None,
        key: None,
        section_action: None,
    };
    // Route span is first when present; separator sits right after it.
    if marker_parse
        .spans
        .first()
        .is_some_and(|span| span.kind == SpanKind::TaskBlockIdRoute)
    {
        marker_parse.spans.insert(1, sep_span);
    }
}

fn apply_project_note_offer(
    spans: &mut Vec<Span>,
    exclude_last_placeholder: bool,
) {
    let len = spans.len();
    for (index, span) in spans.iter_mut().enumerate() {
        if span.kind == SpanKind::PomodoroName {
            continue;
        }
        // The trailing placeholder for a missing `#name` belongs to the
        // Pomodoro name, not to the sealed marker, so it keeps no modifier.
        if exclude_last_placeholder
            && index + 1 == len
            && span.kind == SpanKind::InteractivePlaceholder
        {
            continue;
        }
        span.project_note = Some(ProjectNoteForm::Offer);
    }
}

/// Insert the `:` separator span for a sealed offer marker. Mirrors
/// [`insert_caret_separator_span`]: only when both route and block ID are
/// present, with the offer modifier. `sigil_len` is 1, or 2 for legacy
/// `@!` markers.
fn insert_offer_separator_span(
    token: &Token<'_>,
    sigil_len: usize,
    route_part: &str,
    marker_parse: &mut MarkerParse,
) {
    if route_part.is_empty() {
        return;
    }
    let has_right = marker_parse
        .block_id
        .as_ref()
        .is_some_and(|id| !id.is_empty());
    if !has_right {
        return;
    }
    let sep_start = token.start + sigil_len + route_part.len();
    let sep_span = Span {
        start: sep_start,
        end: sep_start + 1,
        kind: SpanKind::ProjectNoteSeparator,
        project_note: Some(ProjectNoteForm::Offer),
        title: None,
        key: None,
        section_action: None,
    };
    // Route span is first when present; separator sits right after it.
    if marker_parse
        .spans
        .first()
        .is_some_and(|span| span.kind == SpanKind::PomodoroRoute)
    {
        marker_parse.spans.insert(1, sep_span);
    }
}

pub(super) fn classify_task_block_id_token(token: &Token<'_>) -> TokenParse {
    let marker = &token.text[1..];
    let (route_part, block_part) =
        marker.split_once('^').expect("task block-ID candidate");

    if !route_part.is_empty() && !is_route_token(route_part) {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_task_block_id_route",
            TASK_BLOCK_ID_ROUTE_ERROR,
        ));
    }
    // Mirror the execution grammar: split the part after `^` at the first
    // `#` into the block part and an optional Pomodoro name. The
    // project-note `@` seal sits immediately after the block ID: a trailing
    // `@` after `#name` is a misordered seal, and a bare `#name` without
    // the seal is missing it. A trailing `+` is the retired form.
    if let Some((block_before_hash, name)) = block_part.split_once('#') {
        if let Some(retired_core) = block_before_hash.strip_suffix('+') {
            return TokenParse::Invalid(token_diagnostic(
                token,
                "retired_project_note_marker",
                &retired_project_note_marker_error(
                    token.text,
                    route_part,
                    retired_core,
                    Some(name),
                ),
            ));
        }
        if let Some(sealed_core) = block_before_hash.strip_suffix('@') {
            if sealed_core.ends_with('@')
                || sealed_core.ends_with('+')
                || sealed_core.contains('@')
            {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_project_note_marker",
                    &invalid_project_note_marker_error(
                        route_part,
                        sealed_core,
                        Some(name),
                    ),
                ));
            }
            // Mirror execution: once `#` is typed the block ID is finished, so
            // an empty one is an error, not an incomplete state.
            if sealed_core.is_empty() {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_task_block_id",
                    TASK_BLOCK_ID_ERROR,
                ));
            }
            // A `=` anywhere after the seal is a session suffix on a
            // project note, which stays rejected.
            if block_part.contains('=') {
                let raw = block_part
                    .split_once('=')
                    .map(|(_, raw)| raw)
                    .unwrap_or_default();
                let message = if is_link_close_suffix(raw) {
                    POMODORO_CLOSE_PROJECT_NOTE_ERROR
                } else {
                    POMODORO_START_PROJECT_NOTE_ERROR
                };
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_project_note_marker",
                    message,
                ));
            }
            if !is_block_id(sealed_core) {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_task_block_id",
                    TASK_BLOCK_ID_ERROR,
                ));
            }
            if let Some(name_core) = name.strip_suffix('@') {
                if !name_core.is_empty() {
                    return TokenParse::Invalid(token_diagnostic(
                        token,
                        "invalid_project_note_marker",
                        &project_note_misordered_error(
                            route_part,
                            sealed_core,
                            name_core,
                        ),
                    ));
                }
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_project_note_marker",
                    &invalid_project_note_marker_error(
                        route_part,
                        sealed_core,
                        Some(name_core),
                    ),
                ));
            }
            // A `#"…"` literal resolves below: a complete one reports its
            // canonical name; an unterminated one is an editing state.
            let literal_name: Option<&str> =
                if super::pomodoro_literal::opens_exact_name(name) {
                    Some(name)
                } else {
                    None
                };
            if !name.is_empty()
                && !is_pomodoro_selector_component(name)
                && literal_name.is_none()
            {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_pomodoro_name",
                    POMODORO_NAME_ERROR,
                ));
            }
            let mut marker_parse = marker_parse(
                token,
                MarkerShape {
                    sigil_len: 1,
                    route_part,
                    separator_len: 1,
                    right_part: sealed_core,
                    route_kind: SpanKind::TaskBlockIdRoute,
                    right_kind: SpanKind::TaskBlockId,
                    complete_mode: EditorMode::ProjectNote,
                    right_need: Need::BlockId,
                    third: Some(MarkerThird {
                        // `@#` spans two bytes; the `@` seal gets its own
                        // span below and the `#` stays unspanned.
                        separator_len: 2,
                        part: name,
                        kind: SpanKind::PomodoroName,
                        need: Need::PomodoroName,
                    }),
                    suffix: None,
                },
            );
            // `marker_parse` leaves the `@#` separator bytes uncovered, so
            // span the `@` seal explicitly: ahead of the Pomodoro name, or
            // split out of the `#` placeholder when the name is still
            // missing.
            let seal_start =
                token.start + 1 + route_part.len() + 1 + sealed_core.len();
            let seal_span = Span {
                start: seal_start,
                end: seal_start + 1,
                kind: SpanKind::ProjectNoteMarker,
                project_note: Some(ProjectNoteForm::Create),
                title: None,
                key: None,
                section_action: None,
            };
            if !name.is_empty() {
                marker_parse.spans.insert(
                    marker_parse.spans.len().saturating_sub(1),
                    seal_span,
                );
            } else if marker_parse.spans.pop().is_some() {
                marker_parse.spans.push(seal_span);
                marker_parse.spans.push(Span {
                    start: seal_start + 1,
                    end: seal_start + 2,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            insert_caret_separator_span(token, route_part, &mut marker_parse);
            apply_project_note_create(&mut marker_parse.spans, true);
            // Resolve a `#"…"` literal name like the `@route:id#` path: a
            // complete one reports its canonical name; an invalid one is an
            // error; an unterminated one is an editing state.
            if let Some(raw) = literal_name {
                match super::pomodoro_literal::lex_exact_name_after_hash(
                    raw,
                    raw.len(),
                ) {
                    Some(lex) if lex.complete => {
                        match super::pomodoro_literal::canonicalize_exact_name(
                            &lex.decoded,
                        ) {
                            Some(canonical) => {
                                marker_parse.section = Some(canonical);
                            }
                            None => {
                                return TokenParse::Invalid(token_diagnostic(
                                    token,
                                    "invalid_pomodoro_name",
                                    POMODORO_NAME_ERROR,
                                ));
                            }
                        }
                    }
                    _ => {
                        marker_parse.section = None;
                        marker_parse.mode = EditorMode::Incomplete;
                        if !marker_parse.needs.contains(&Need::PomodoroName) {
                            marker_parse.needs.push(Need::PomodoroName);
                        }
                    }
                }
            }
            return TokenParse::Marker(marker_parse);
        }
        // No seal on the block part.
        if let Some(name_core) = name.strip_suffix('@') {
            if !name_core.is_empty() {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_project_note_marker",
                    &project_note_misordered_error(
                        route_part,
                        block_before_hash,
                        name_core,
                    ),
                ));
            }
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_project_note_marker",
                &invalid_project_note_marker_error(
                    route_part,
                    block_before_hash,
                    Some(name_core),
                ),
            ));
        }
        if block_before_hash.ends_with('@') || block_before_hash.contains('@') {
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_project_note_marker",
                &invalid_project_note_marker_error(
                    route_part,
                    block_before_hash.trim_end_matches('@'),
                    Some(name),
                ),
            ));
        }
        // A retired `+` without a seal is handled above; any other `#`
        // without a seal is missing it.
        if let Some(retired_core) = block_before_hash.strip_suffix('+') {
            return TokenParse::Invalid(token_diagnostic(
                token,
                "retired_project_note_marker",
                &retired_project_note_marker_error(
                    token.text,
                    route_part,
                    retired_core,
                    Some(name),
                ),
            ));
        }
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_project_note_marker",
            &project_note_name_without_plus_error(
                route_part,
                block_before_hash,
                name,
            ),
        ));
    }
    if block_part.contains('=') {
        let (before_eq, raw) = block_part.split_once('=').unwrap_or_default();
        if before_eq.ends_with('@') {
            let message = if is_link_close_suffix(raw) {
                POMODORO_CLOSE_PROJECT_NOTE_ERROR
            } else {
                POMODORO_START_PROJECT_NOTE_ERROR
            };
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_project_note_marker",
                message,
            ));
        }
        if before_eq.ends_with('+') {
            let message = if is_link_close_suffix(raw) {
                POMODORO_CLOSE_PROJECT_NOTE_ERROR
            } else {
                POMODORO_START_PROJECT_NOTE_ERROR
            };
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_project_note_marker",
                message,
            ));
        }
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_task_block_id",
            TASK_BLOCK_ID_ERROR,
        ));
    }
    if block_part.contains('!') {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_task_block_id",
            TASK_BLOCK_ID_ERROR,
        ));
    }
    if let Some(retired_core) = block_part.strip_suffix('+') {
        if retired_core.is_empty() || !is_block_id(retired_core) {
            if retired_core.contains('@') {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_project_note_marker",
                    &invalid_project_note_marker_error(
                        route_part,
                        retired_core.trim_matches('@'),
                        None,
                    ),
                ));
            }
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_task_block_id",
                TASK_BLOCK_ID_ERROR,
            ));
        }
        return TokenParse::Invalid(token_diagnostic(
            token,
            "retired_project_note_marker",
            &retired_project_note_marker_error(
                token.text,
                route_part,
                retired_core,
                None,
            ),
        ));
    }
    if let Some(sealed_core) = block_part.strip_suffix('@') {
        if sealed_core.is_empty() {
            // `@dev^@` is an incomplete block ID with a typed seal: keep
            // the placeholder path below.
            let mut marker_parse = marker_parse(
                token,
                MarkerShape {
                    sigil_len: 1,
                    route_part,
                    separator_len: 1,
                    right_part: "",
                    route_kind: SpanKind::TaskBlockIdRoute,
                    right_kind: SpanKind::TaskBlockId,
                    complete_mode: EditorMode::ProjectNote,
                    right_need: Need::BlockId,
                    third: None,
                    suffix: Some(MarkerSuffix {
                        len: 1,
                        kind: SpanKind::ProjectNoteMarker,
                    }),
                },
            );
            apply_project_note_create(&mut marker_parse.spans, false);
            return TokenParse::Marker(marker_parse);
        }
        if !is_block_id(sealed_core) {
            if sealed_core.contains('@')
                || sealed_core.ends_with('+')
                || block_part.contains("@@")
            {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_project_note_marker",
                    &invalid_project_note_marker_error(
                        route_part,
                        sealed_core.trim_matches(['@', '+']),
                        None,
                    ),
                ));
            }
            if block_part.matches('@').count() > 1 {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_project_note_marker",
                    &invalid_project_note_marker_error(
                        route_part,
                        sealed_core.trim_matches('@'),
                        None,
                    ),
                ));
            }
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_task_block_id",
                TASK_BLOCK_ID_ERROR,
            ));
        }
        let mut marker_parse = marker_parse(
            token,
            MarkerShape {
                sigil_len: 1,
                route_part,
                separator_len: 1,
                right_part: sealed_core,
                route_kind: SpanKind::TaskBlockIdRoute,
                right_kind: SpanKind::TaskBlockId,
                complete_mode: EditorMode::ProjectNote,
                right_need: Need::BlockId,
                third: None,
                suffix: Some(MarkerSuffix {
                    len: 1,
                    kind: SpanKind::ProjectNoteMarker,
                }),
            },
        );
        insert_caret_separator_span(token, route_part, &mut marker_parse);
        apply_project_note_create(&mut marker_parse.spans, false);
        if !sealed_core.is_empty() && route_part.is_empty() {
            marker_parse.mode = EditorMode::ProjectNote;
        }
        return TokenParse::Marker(marker_parse);
    }
    if block_part.contains('@') {
        if block_part.trim_matches('@').is_empty() {
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_task_block_id",
                TASK_BLOCK_ID_ERROR,
            ));
        }
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_project_note_marker",
            &invalid_project_note_marker_error(
                route_part,
                block_part.trim_matches('@'),
                None,
            ),
        ));
    }
    if !block_part.is_empty() && !is_block_id(block_part) {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_task_block_id",
            TASK_BLOCK_ID_ERROR,
        ));
    }

    let marker_parse = marker_parse(
        token,
        MarkerShape {
            sigil_len: 1,
            route_part,
            separator_len: 1,
            right_part: block_part,
            route_kind: SpanKind::TaskBlockIdRoute,
            right_kind: SpanKind::TaskBlockId,
            complete_mode: EditorMode::Task,
            right_need: Need::BlockId,
            third: None,
            suffix: None,
        },
    );
    TokenParse::Marker(marker_parse)
}

pub(super) fn classify_retired_double_colon_token(
    token: &Token<'_>,
) -> TokenParse {
    TokenParse::Invalid(token_diagnostic(
        token,
        "retired_task_block_id_marker",
        RETIRED_DOUBLE_COLON_ERROR,
    ))
}

pub(super) fn classify_pomodoro_token(token: &Token<'_>) -> TokenParse {
    let legacy = token.text.starts_with("@!");
    let sigil_len = if legacy { 2 } else { 1 };
    let marker = &token.text[sigil_len..];
    let (route_part, rest, separator) = match marker.split_once(':') {
        Some((route, rest)) => (route, rest, true),
        None => (marker, "", false),
    };
    // A `=` inside a `#"…"` literal never separates the session suffix.
    let literal_span: Option<(usize, usize)> =
        rest.find('#').and_then(|hash| {
            let after_hash = &rest[hash + 1..];
            if !super::pomodoro_literal::opens_exact_name(after_hash) {
                return None;
            }
            super::pomodoro_literal::lex_exact_name_after_hash(
                after_hash,
                after_hash.len(),
            )
            .and_then(|lex| {
                lex.complete.then(|| (hash + 1, hash + 1 + lex.literal_len))
            })
        });
    let split_at = match literal_span {
        Some((start, end)) => rest[..start]
            .find('=')
            .or_else(|| rest[end..].find('=').map(|offset| end + offset)),
        None => rest.find('='),
    };
    let (rest_before_start, start_part) = match split_at {
        Some(index) => (&rest[..index], Some(&rest[index + 1..])),
        None => (rest, None),
    };
    let (block_part, name_part) = match rest_before_start.split_once('#') {
        Some((block, name)) => (block, Some(name)),
        None => (rest_before_start, None),
    };
    // A `#"…"` literal is validated and resolved after the marker parse:
    // a complete one reports its canonical name (the span still covers
    // the quotes via `content_end`); an unterminated one is an editing
    // state, never a mistake.
    let literal_name_part: Option<&str> = match name_part {
        Some(name) if super::pomodoro_literal::opens_exact_name(name) => {
            Some(name)
        }
        _ => None,
    };

    if legacy && separator && route_part.is_empty() {
        // `@!:id` has never been a legal shorthand: the Hammerspoon grammar
        // and `bob capture` both require a route before the colon.
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_pomodoro_route",
            POMODORO_ROUTE_ERROR,
        ));
    }
    if !route_part.is_empty() && !is_route_token(route_part) {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_pomodoro_route",
            POMODORO_ROUTE_ERROR,
        ));
    }
    // A `+` immediately after the block ID is the retired project-note
    // sigil: the whole token teaches the `^` replacement. A `+` anywhere
    // else -- notably inside the Pomodoro name -- is ordinary
    // Pomodoro-name charset, so `@sase:deep-fix#bugs+` keeps naming the
    // Pomodoro `bugs+`. An empty block ID stays an ordinary incomplete
    // state, mirroring the execution grammar's family wording.
    if let Some(stripped) = block_part.strip_suffix('+')
        && !stripped.is_empty()
    {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "retired_project_note_marker",
            &retired_project_note_marker_error(
                token.text, route_part, stripped, name_part,
            ),
        ));
    }
    let block_part = match block_part.strip_suffix('+') {
        Some(stripped) => stripped,
        None => block_part,
    };
    // Sealed offer `@r:id@`, `@r:id@#name`, `@r:id@#"Lit Name"`: the `@`
    // seal right after the block ID names the offer form, always in
    // `pomodoro_project_note` mode. A seal with a session suffix, junk
    // after the seal, or a misordered `#name@` is an error. The retired
    // `+` teaching above already ran, so a `+` here is ordinary name
    // charset, never a seal. A trailing `@` on the name without a block
    // seal is the same misordered shape.
    if block_part.contains('@')
        || name_part.is_some_and(|name| name.ends_with('@'))
    {
        if let Some(raw) = start_part {
            let message = if is_link_close_suffix(raw) {
                POMODORO_CLOSE_PROJECT_NOTE_ERROR
            } else {
                POMODORO_START_PROJECT_NOTE_ERROR
            };
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_project_note_marker",
                message,
            ));
        }
        return classify_pomodoro_offer_token(
            token,
            sigil_len,
            route_part,
            block_part,
            name_part,
            literal_name_part,
        );
    }
    if !block_part.is_empty() && !is_block_id(block_part) {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_pomodoro_block_id",
            POMODORO_BLOCK_ID_ERROR,
        ));
    }
    if name_part.is_some_and(|name| {
        !name.is_empty()
            && !is_pomodoro_selector_component(name)
            && literal_name_part.is_none()
    }) {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_pomodoro_name",
            POMODORO_NAME_ERROR,
        ));
    }
    if let Some(raw) = start_part
        && !is_link_close_suffix(raw)
        // Preserve the editor's incomplete block-ID state for the legacy
        // unnamed timing form (`@route:=3`). The shared link-start parser
        // requires a block ID for execution and would otherwise turn this
        // useful partial input into an invalid marker.
        && !(block_part.is_empty() && parse_pomodoro_start_suffix(raw).is_ok())
    {
        return classify_pomodoro_link_start_suffix(
            token, sigil_len, route_part, rest,
        );
    }
    let mut close_spec = None;
    let mut close_suffix: Option<EditorCloseSuffix> = None;
    let start_spec = match start_part {
        None => None,
        Some(raw) if is_link_close_suffix(raw) => {
            // A close-shaped suffix lexes through the shared selection
            // lexer: a valid selection reports the spec plus list spans, a
            // dangling separator reports the partial spec as an incomplete
            // state below, and a malformed list is an
            // `invalid_pomodoro_close` diagnostic with its precise range.
            let display = format!("={raw}");
            let eq_rel = token.text.find('=').unwrap_or(token.text.len());
            // The retired `=*`/`=!` aliases are an error over the whole
            // suffix.
            if let Some(rewrite) = retired_link_alias_rewrite(raw) {
                return TokenParse::Invalid(Diagnostic {
                    severity: Severity::Error,
                    code: "invalid_pomodoro_close",
                    message: retired_link_close_alias_error(&display, &rewrite),
                    range: Some((
                        token.start + eq_rel,
                        token.start + token.text.len(),
                    )),
                    rewrite: None,
                });
            }
            match lex_link_close_selection(
                raw,
                &display,
                token.start + eq_rel + 1,
            ) {
                Ok(CloseSelectionOutcome::Valid(lex)) => {
                    close_suffix = Some(EditorCloseSuffix::Valid {
                        in_progress: lex.in_progress_range,
                        park: lex.park_range,
                        complete: lex.complete_range,
                        drop: lex.drop_range,
                    });
                    close_spec = Some(
                        close_spec_from_lex(display, &lex)
                            .with_size(link_close_size(raw)),
                    );
                }
                Ok(CloseSelectionOutcome::Incomplete(incomplete)) => {
                    close_suffix = Some(EditorCloseSuffix::Incomplete {
                        spec: close_spec_from_incomplete(display, &incomplete)
                            .with_size(link_close_size(raw)),
                        in_progress: incomplete.in_progress_range,
                        park: incomplete.park_range,
                        complete: incomplete.complete_range,
                        drop: incomplete.drop_range,
                        separator: incomplete.separator_range,
                    });
                }
                Err(error) => {
                    return TokenParse::Invalid(Diagnostic {
                        severity: Severity::Error,
                        code: "invalid_pomodoro_close",
                        message: error.message,
                        range: Some(error.range),
                        rewrite: None,
                    });
                }
            }
            None
        }
        Some(raw) => match parse_pomodoro_start_suffix(raw) {
            Ok(spec) => Some(spec),
            Err(message) => {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_pomodoro_start",
                    &message,
                ));
            }
        },
    };
    if let (Some(name), Some(_)) = (name_part, close_spec.as_ref())
        && !name.is_empty()
    {
        // `#name=x`: the `#name` component is the precise range.
        let hash = token.text.find('#').unwrap_or(token.text.len());
        let eq = token.text.find('=').unwrap_or(token.text.len());
        return TokenParse::Invalid(Diagnostic {
            severity: Severity::Error,
            code: "invalid_pomodoro_close",
            message: format!(
                "`=x` always closes the running Pomodoro; remove `#{name}` (drop `=x` to link under a named Pomodoro instead)"
            ),
            range: Some((token.start + hash, token.start + eq)),
            rewrite: None,
        });
    }

    let separator_len = usize::from(separator);
    // The session suffix is a trailing component like the project-note `+`
    // sigil: `marker_parse` ends the Pomodoro-name span before it and emits
    // the `pomodoro_start`/`pomodoro_close` span itself, so the name and
    // suffix spans never overlap (and `merge_spans` never drops the span).
    let start_suffix = start_spec.as_ref().map(|spec| MarkerSuffix {
        len: 1 + spec.raw.len(),
        kind: SpanKind::PomodoroStart,
    });
    // The typed suffix length: the full `=x…` selection for a valid close,
    // or what was typed so far for a dangling separator.
    let close_suffix_len = match &close_suffix {
        Some(EditorCloseSuffix::Valid { .. }) => {
            close_spec.as_ref().map(|spec| spec.raw.len())
        }
        Some(EditorCloseSuffix::Incomplete { spec, .. }) => {
            Some(spec.raw.len())
        }
        None => None,
    };
    let close_suffix_span = close_suffix_len.map(|len| MarkerSuffix {
        len,
        kind: SpanKind::PomodoroClose,
    });
    let mut marker_parse = marker_parse(
        token,
        MarkerShape {
            sigil_len,
            route_part,
            separator_len,
            right_part: block_part,
            route_kind: SpanKind::PomodoroRoute,
            right_kind: SpanKind::PomodoroBlockId,
            complete_mode: EditorMode::PomodoroTask,
            right_need: Need::PomodoroId,
            third: name_part.map(|part| MarkerThird {
                separator_len: 1,
                part,
                kind: SpanKind::PomodoroName,
                need: Need::PomodoroName,
            }),
            suffix: start_suffix.or(close_suffix_span),
        },
    );
    marker_parse.pomodoro_start = start_spec;
    // Resolve a `#"…"` literal name: a complete one reports its canonical
    // name (the span already covers the quotes); an invalid one is an
    // error; an unterminated one is an editing state with a Pomodoro-name
    // need, never a mistake.
    if let Some(raw) = literal_name_part {
        match super::pomodoro_literal::lex_exact_name_after_hash(raw, raw.len())
        {
            Some(lex) if lex.complete => {
                match super::pomodoro_literal::canonicalize_exact_name(
                    &lex.decoded,
                ) {
                    Some(canonical) => {
                        marker_parse.section = Some(canonical);
                    }
                    None => {
                        return TokenParse::Invalid(token_diagnostic(
                            token,
                            "invalid_pomodoro_name",
                            POMODORO_NAME_ERROR,
                        ));
                    }
                }
            }
            _ => {
                marker_parse.section = None;
                marker_parse.mode = EditorMode::Incomplete;
                if !marker_parse.needs.contains(&Need::PomodoroName) {
                    marker_parse.needs.push(Need::PomodoroName);
                }
            }
        }
    }
    match close_suffix {
        Some(EditorCloseSuffix::Valid {
            in_progress,
            park,
            complete,
            drop,
        }) => {
            // Split the whole-suffix `pomodoro_close` span into `=[N]x` plus
            // the list spans. (A plain `=x` re-emits the identical single
            // span.)
            let spec = close_spec.expect("valid close spec");
            let suffix_start = token.end - spec.raw.len();
            if marker_parse
                .spans
                .last()
                .is_some_and(|span| span.kind == SpanKind::PomodoroClose)
            {
                marker_parse.spans.pop();
            }
            marker_parse.spans.push(Span {
                start: suffix_start,
                end: suffix_start + 1 + spec.operator_len(),
                kind: SpanKind::PomodoroClose,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            if let Some((start, end)) = in_progress {
                marker_parse.spans.push(Span {
                    start,
                    end,
                    kind: SpanKind::PomodoroCloseInProgress,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            if let Some((start, end)) = park {
                marker_parse.spans.push(Span {
                    start,
                    end,
                    kind: SpanKind::PomodoroClosePark,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            if let Some((start, end)) = complete {
                marker_parse.spans.push(Span {
                    start,
                    end,
                    kind: SpanKind::PomodoroCloseComplete,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            if let Some((start, end)) = drop {
                marker_parse.spans.push(Span {
                    start,
                    end,
                    kind: SpanKind::PomodoroCloseDrop,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            marker_parse.pomodoro_close = Some(spec);
        }
        Some(EditorCloseSuffix::Incomplete {
            spec,
            in_progress,
            park,
            complete,
            drop,
            separator,
        }) => {
            // The dangling separator is an editing state: the partial spec,
            // the spans typed so far, and one `interactive_placeholder`
            // span over the separator.
            let suffix_start = token.end - spec.raw.len();
            if marker_parse
                .spans
                .last()
                .is_some_and(|span| span.kind == SpanKind::PomodoroClose)
            {
                marker_parse.spans.pop();
            }
            marker_parse.spans.push(Span {
                start: suffix_start,
                end: suffix_start + 1 + spec.operator_len(),
                kind: SpanKind::PomodoroClose,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            if let Some((start, end)) = in_progress {
                marker_parse.spans.push(Span {
                    start,
                    end,
                    kind: SpanKind::PomodoroCloseInProgress,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            if let Some((start, end)) = park {
                marker_parse.spans.push(Span {
                    start,
                    end,
                    kind: SpanKind::PomodoroClosePark,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            if let Some((start, end)) = complete {
                marker_parse.spans.push(Span {
                    start,
                    end,
                    kind: SpanKind::PomodoroCloseComplete,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            if let Some((start, end)) = drop {
                marker_parse.spans.push(Span {
                    start,
                    end,
                    kind: SpanKind::PomodoroCloseDrop,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            marker_parse.spans.push(Span {
                start: separator.0,
                end: separator.1,
                kind: SpanKind::InteractivePlaceholder,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
            marker_parse.pomodoro_close = Some(spec);
            marker_parse.mode = EditorMode::Incomplete;
            if !marker_parse.needs.contains(&Need::PomodoroCloseTask) {
                marker_parse.needs.push(Need::PomodoroCloseTask);
            }
        }
        None => {
            marker_parse.pomodoro_close = close_spec;
        }
    }
    TokenParse::Marker(marker_parse)
}

/// Classify a sealed offer `@r:id@` token (with optional `#name`):
/// the `@` seal right after the block ID names the offer form, always in
/// `pomodoro_project_note` mode with the offer span modifier. Mirrors the
/// `^`-form seal handling in [`classify_task_block_id_token`]: the seal is
/// a suffix span without a name, or an explicit span ahead of the name.
fn classify_pomodoro_offer_token(
    token: &Token<'_>,
    sigil_len: usize,
    route_part: &str,
    block_part: &str,
    name_part: Option<&str>,
    literal_name_part: Option<&str>,
) -> TokenParse {
    // A trailing `@` on the name is a misordered seal, with or without a
    // block seal.
    if let Some(name) = name_part
        && let Some(name_core) = name.strip_suffix('@')
    {
        let core = block_part.strip_suffix('@').unwrap_or(block_part);
        if !name_core.is_empty() {
            return TokenParse::Invalid(token_diagnostic(
                token,
                "invalid_project_note_marker",
                &project_note_misordered_error_with(
                    route_part, ':', core, name_core,
                ),
            ));
        }
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_project_note_marker",
            &invalid_project_note_marker_error_with(
                route_part,
                ':',
                core,
                Some(name_core),
            ),
        ));
    }
    // A clean seal ends the block part; anything else holding `@` is
    // trailing junk after the seal.
    let Some(sealed_core) = block_part.strip_suffix('@') else {
        let junk_core = block_part.split('@').next().unwrap_or("");
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_project_note_marker",
            &invalid_project_note_marker_error_with(
                route_part, ':', junk_core, name_part,
            ),
        ));
    };
    if sealed_core.is_empty() && name_part.is_none() {
        // `@r:@` is an incomplete block ID with a typed seal: keep the
        // placeholder path, mirroring the `^` form. A `#name` after the
        // empty ID takes the named path below so the seal span stays on the
        // seal byte instead of the token's last byte.
        let mut marker_parse = marker_parse(
            token,
            MarkerShape {
                sigil_len,
                route_part,
                separator_len: 1,
                right_part: "",
                route_kind: SpanKind::PomodoroRoute,
                right_kind: SpanKind::PomodoroBlockId,
                complete_mode: EditorMode::PomodoroProjectNote,
                right_need: Need::PomodoroId,
                third: None,
                suffix: Some(MarkerSuffix {
                    len: 1,
                    kind: SpanKind::ProjectNoteOfferMarker,
                }),
            },
        );
        apply_project_note_offer(&mut marker_parse.spans, false);
        // The seal names the offer form even while the route or ID is
        // missing; the needs keep the draft from submitting.
        marker_parse.mode = EditorMode::PomodoroProjectNote;
        return TokenParse::Marker(marker_parse);
    }
    if !sealed_core.is_empty()
        && (sealed_core.contains('@')
            || sealed_core.contains('+')
            || !is_block_id(sealed_core))
    {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_project_note_marker",
            &invalid_project_note_marker_error_with(
                route_part,
                ':',
                sealed_core.trim_matches(['@', '+']),
                name_part,
            ),
        ));
    }
    let Some(name) = name_part else {
        let mut marker_parse = marker_parse(
            token,
            MarkerShape {
                sigil_len,
                route_part,
                separator_len: 1,
                right_part: sealed_core,
                route_kind: SpanKind::PomodoroRoute,
                right_kind: SpanKind::PomodoroBlockId,
                complete_mode: EditorMode::PomodoroProjectNote,
                right_need: Need::PomodoroId,
                third: None,
                suffix: Some(MarkerSuffix {
                    len: 1,
                    kind: SpanKind::ProjectNoteOfferMarker,
                }),
            },
        );
        insert_offer_separator_span(
            token,
            sigil_len,
            route_part,
            &mut marker_parse,
        );
        apply_project_note_offer(&mut marker_parse.spans, false);
        marker_parse.mode = EditorMode::PomodoroProjectNote;
        return TokenParse::Marker(marker_parse);
    };
    if !name.is_empty()
        && !is_pomodoro_selector_component(name)
        && literal_name_part.is_none()
    {
        return TokenParse::Invalid(token_diagnostic(
            token,
            "invalid_pomodoro_name",
            POMODORO_NAME_ERROR,
        ));
    }
    let mut marker_parse = marker_parse(
        token,
        MarkerShape {
            sigil_len,
            route_part,
            separator_len: 1,
            right_part: sealed_core,
            route_kind: SpanKind::PomodoroRoute,
            right_kind: SpanKind::PomodoroBlockId,
            complete_mode: EditorMode::PomodoroProjectNote,
            right_need: Need::PomodoroId,
            third: Some(MarkerThird {
                // `@#` spans two bytes; the `@` seal gets its own span
                // below and the `#` stays unspanned.
                separator_len: 2,
                part: name,
                kind: SpanKind::PomodoroName,
                need: Need::PomodoroName,
            }),
            suffix: None,
        },
    );
    // `marker_parse` leaves the `@#` separator bytes uncovered, so span
    // the `@` seal explicitly: ahead of the Pomodoro name, or split out of
    // the `#` placeholder when the name is still missing.
    let seal_start =
        token.start + sigil_len + route_part.len() + 1 + sealed_core.len();
    let seal_span = Span {
        start: seal_start,
        end: seal_start + 1,
        kind: SpanKind::ProjectNoteOfferMarker,
        project_note: Some(ProjectNoteForm::Offer),
        title: None,
        key: None,
        section_action: None,
    };
    if !name.is_empty() {
        marker_parse
            .spans
            .insert(marker_parse.spans.len().saturating_sub(1), seal_span);
    } else if marker_parse.spans.pop().is_some() {
        marker_parse.spans.push(seal_span);
        marker_parse.spans.push(Span {
            start: seal_start + 1,
            end: seal_start + 2,
            kind: SpanKind::InteractivePlaceholder,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
    insert_offer_separator_span(
        token,
        sigil_len,
        route_part,
        &mut marker_parse,
    );
    apply_project_note_offer(&mut marker_parse.spans, true);
    // Every recognized sealed offer keeps the project-note mode, whatever
    // route, ID, or name is still missing; the needs report what is.
    marker_parse.mode = EditorMode::PomodoroProjectNote;
    // Resolve a `#"…"` literal name like the `@route:id#` path: a complete
    // one reports its canonical name; an invalid one is an error; an
    // unterminated one is an editing state.
    if let Some(raw) = literal_name_part {
        match super::pomodoro_literal::lex_exact_name_after_hash(raw, raw.len())
        {
            Some(lex) if lex.complete => {
                match super::pomodoro_literal::canonicalize_exact_name(
                    &lex.decoded,
                ) {
                    Some(canonical) => {
                        marker_parse.section = Some(canonical);
                    }
                    None => {
                        return TokenParse::Invalid(token_diagnostic(
                            token,
                            "invalid_pomodoro_name",
                            POMODORO_NAME_ERROR,
                        ));
                    }
                }
            }
            _ => {
                // An unfinished name is an editing state: the offer mode
                // stays, and the name need blocks submission.
                marker_parse.section = None;
                if !marker_parse.needs.contains(&Need::PomodoroName) {
                    marker_parse.needs.push(Need::PomodoroName);
                }
            }
        }
    }
    TokenParse::Marker(marker_parse)
}

/// Classify a Pomodoro link's non-close `=` suffix with the shared start
/// lexer. Names may sit after `=` (`=bugs`, `=3#deep-work`) or before it
/// (`#bugs=3`); the returned token-relative offsets keep their spans and
/// completion fields aligned with execution.
fn classify_pomodoro_link_start_suffix(
    token: &Token<'_>,
    sigil_len: usize,
    route_part: &str,
    rest: &str,
) -> TokenParse {
    match parse_colon_link_tail(token.text, route_part, rest, false) {
        Ok(parts) => {
            let mut parsed = marker_parse(
                token,
                MarkerShape {
                    sigil_len,
                    route_part,
                    separator_len: 1,
                    right_part: &parts.block_id,
                    route_kind: SpanKind::PomodoroRoute,
                    right_kind: SpanKind::PomodoroBlockId,
                    complete_mode: EditorMode::PomodoroTask,
                    right_need: Need::PomodoroId,
                    third: None,
                    suffix: None,
                },
            );
            parsed.section = parts.pomodoro_name;
            parsed.pomodoro_start = parts.start;
            for (start, end) in parts.start_ranges {
                if end > start {
                    parsed.spans.push(Span {
                        start: token.start + start,
                        end: token.start + end,
                        kind: SpanKind::PomodoroStart,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
            }
            if let Some((start, end)) = parts.name_range
                && end > start
            {
                parsed.spans.push(Span {
                    start: token.start + start,
                    end: token.start + end,
                    kind: SpanKind::PomodoroName,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            parsed.spans.sort_by_key(|span| (span.start, span.end));
            TokenParse::Marker(parsed)
        }
        Err(message) if message == POMODORO_NAME_REQUIRED_ERROR => {
            let (before_eq, raw_suffix) = match rest.split_once('=') {
                Some((before, suffix)) => (before, Some(suffix)),
                None => (rest, None),
            };
            let block_id = before_eq
                .split_once('#')
                .map(|(block, _)| block)
                .unwrap_or(before_eq);
            if block_id.is_empty() || !is_block_id(block_id) {
                return TokenParse::Invalid(token_diagnostic(
                    token,
                    "invalid_pomodoro_block_id",
                    POMODORO_BLOCK_ID_ERROR,
                ));
            }
            let mut parsed = marker_parse(
                token,
                MarkerShape {
                    sigil_len,
                    route_part,
                    separator_len: 1,
                    right_part: block_id,
                    route_kind: SpanKind::PomodoroRoute,
                    right_kind: SpanKind::PomodoroBlockId,
                    complete_mode: EditorMode::PomodoroTask,
                    right_need: Need::PomodoroId,
                    third: None,
                    suffix: None,
                },
            );
            // An empty name must not discard a valid timing prefix or
            // suffix. Lex the `=` suffix for its `<X>` parts so the typed
            // timing stays visible and the partial spec is retained,
            // mirroring the pre-links `MarkerThird` plus start-suffix
            // preservation for legacy `@!` shapes.
            let equals_rel = token.text.find('=').unwrap_or(token.text.len());
            let mut partial_spec = None;
            let mut extra_spans: Vec<Span> = Vec::new();
            // Prefix empty (`#=3`): placeholder on the prefix `#`, timing
            // span for the `=<X>` suffix.
            let prefix_empty = before_eq
                .split_once('#')
                .is_some_and(|(_, name)| name.is_empty())
                && before_eq.contains('#');
            if prefix_empty {
                let prefix_hash_rel =
                    token.text.find('#').unwrap_or(token.text.len());
                extra_spans.push(Span {
                    start: token.start + prefix_hash_rel,
                    end: token.start + prefix_hash_rel + 1,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
            }
            if let Some(raw) = raw_suffix {
                let start_token = format!("={raw}");
                if let Some(super::item::EqualsToken::Start {
                    suffix,
                    timing,
                    ..
                }) = session_equals_token(&start_token)
                {
                    // Typed timing prefix (`=3`) stays visible.
                    if !suffix.is_empty() {
                        extra_spans.push(Span {
                            start: token.start + equals_rel,
                            end: token.start + equals_rel + 1 + suffix.len(),
                            kind: SpanKind::PomodoroStart,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    } else if raw.starts_with('#')
                        || raw.starts_with('@')
                        || raw.is_empty()
                    {
                        // Bare `=` with no leading timing still paints `=`
                        // when the name is empty after it (`=#`, `=#@3`).
                        // A prefix-empty `#=3` already paints `=3` above;
                        // avoid duplicating it here.
                        if !prefix_empty {
                            extra_spans.push(Span {
                                start: token.start + equals_rel,
                                end: token.start + equals_rel + 1,
                                kind: SpanKind::PomodoroStart,
                                project_note: None,
                                title: None,
                                key: None,
                                section_action: None,
                            });
                        }
                    }
                    // Trailing X stays visible as its own start span.
                    if let Some((timing_offset, timing_text)) = timing.as_ref()
                        && !timing_text.is_empty()
                    {
                        extra_spans.push(Span {
                            start: token.start + equals_rel + timing_offset,
                            end: token.start
                                + equals_rel
                                + timing_offset
                                + timing_text.len(),
                            kind: SpanKind::PomodoroStart,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                    let effective = effective_start_timing(&suffix, &timing);
                    // An empty effective (`=#`) still yields the default
                    // 25-minute spec, like standalone `=3#` keeps `3`.
                    partial_spec = parse_pomodoro_start_suffix(&effective).ok();
                }
                // Suffix empty (`=3#`, `=#`, `=#@3`): placeholder on its `#`.
                // The lexer reports `Some("")` for these; a missing `#`
                // (prefix-only `#=3`) has no suffix placeholder.
                let suffix_has_hash = raw.contains('#');
                if suffix_has_hash {
                    // The suffix `#` is the last `#` when both prefix and
                    // suffix contain one; otherwise it is the only one.
                    let hash_rel = if prefix_empty {
                        token.text.rfind('#').unwrap_or(token.text.len())
                    } else {
                        token.text.find('#').unwrap_or(token.text.len())
                    };
                    // Avoid double-pushing the prefix placeholder when the
                    // token holds a single `#` (prefix-only `#=3` has no
                    // suffix `#` beyond the prefix one).
                    let already = extra_spans.iter().any(|span| {
                        span.kind == SpanKind::InteractivePlaceholder
                            && span.start == token.start + hash_rel
                    });
                    if !already {
                        extra_spans.push(Span {
                            start: token.start + hash_rel,
                            end: token.start + hash_rel + 1,
                            kind: SpanKind::InteractivePlaceholder,
                            project_note: None,
                            title: None,
                            key: None,
                            section_action: None,
                        });
                    }
                }
            }
            // Fallback for shapes without a lexable suffix (prefix-only
            // `#=` with no raw, or unlexable): keep the old single
            // placeholder so missing-route/block states stay intact.
            if extra_spans
                .iter()
                .all(|span| span.kind != SpanKind::InteractivePlaceholder)
            {
                let hash = token.text.rfind('#').unwrap_or(token.text.len());
                extra_spans.push(Span {
                    start: token.start + hash,
                    end: token.start + hash + 1,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                });
                if equals_rel < hash && raw_suffix.is_none() {
                    extra_spans.push(Span {
                        start: token.start + equals_rel,
                        end: token.start + hash,
                        kind: SpanKind::PomodoroStart,
                        project_note: None,
                        title: None,
                        key: None,
                        section_action: None,
                    });
                }
            }
            for span in extra_spans {
                if span.end > span.start {
                    parsed.spans.push(span);
                }
            }
            parsed.spans.sort_by_key(|span| (span.start, span.end));
            parsed.mode = EditorMode::Incomplete;
            parsed.section = None;
            parsed.block_id = Some(block_id.to_string());
            parsed.pomodoro_start = partial_spec;
            parsed.needs = vec![Need::PomodoroName];
            // Keep spans disjoint: the `#` placeholder never overlaps a
            // `pomodoro_start` span, and `merge_spans` never drops one.
            TokenParse::Marker(parsed)
        }
        Err(message) => {
            let code = if message == POMODORO_BLOCK_ID_ERROR {
                "invalid_pomodoro_block_id"
            } else if message == POMODORO_NAME_ERROR {
                "invalid_pomodoro_name"
            } else {
                "invalid_pomodoro_start"
            };
            if (message.contains("`+0` moves nothing")
                || message.contains("takes one offset"))
                && let Some((start, end)) = pomodoro_link_start_timing_range(
                    token.text, route_part, rest,
                )
            {
                return TokenParse::Invalid(Diagnostic {
                    severity: Severity::Error,
                    code,
                    message,
                    range: Some((token.start + start, token.start + end)),
                    rewrite: None,
                });
            }
            // A doubled-plus near miss is still a Pomodoro link: keep the
            // marker so a solo `@route:id=c++` reports `pomodoro_link`
            // with `invalid_pomodoro_link`, matching execution and the
            // caret path, instead of dropping to a new task.
            if message.contains("ends in two `+`") {
                let before_eq =
                    rest.split_once('=').map_or(rest, |(before, _)| before);
                let block_id = before_eq
                    .split_once('#')
                    .map(|(block, _)| block)
                    .unwrap_or(before_eq);
                let mut parsed = marker_parse(
                    token,
                    MarkerShape {
                        sigil_len,
                        route_part,
                        separator_len: 1,
                        right_part: block_id,
                        route_kind: SpanKind::PomodoroRoute,
                        right_kind: SpanKind::PomodoroBlockId,
                        complete_mode: EditorMode::PomodoroTask,
                        right_need: Need::PomodoroId,
                        third: None,
                        suffix: None,
                    },
                );
                parsed.diagnostic = Some(token_diagnostic(
                    token,
                    "invalid_pomodoro_link",
                    &message,
                ));
                return TokenParse::Marker(parsed);
            }
            TokenParse::Invalid(token_diagnostic(token, code, &message))
        }
    }
}

/// Classify the remaining `@` forms: a bare `@`, the `@#`/`@#prefix` target
/// pickers, `@route#`/`@route#prefix` bullets, and a plain `@route` task.
pub(super) fn classify_route_token(token: &Token<'_>) -> Option<MarkerParse> {
    let rest = token.text.strip_prefix('@')?;

    let Some((route_part, prefix)) = rest.split_once('#') else {
        if rest.is_empty() {
            return Some(MarkerParse {
                mode: EditorMode::Incomplete,
                route: None,
                section: None,
                block_id: None,
                needs: vec![Need::Route],
                spans: vec![Span {
                    start: token.start,
                    end: token.end,
                    kind: SpanKind::InteractivePlaceholder,
                    project_note: None,
                    title: None,
                    key: None,
                    section_action: None,
                }],
                requires_body: false,
                pomodoro_start: None,
                pomodoro_close: None,
                diagnostic: None,
            });
        }
        if !is_route_token(rest) {
            return None;
        }
        return Some(MarkerParse {
            mode: EditorMode::Task,
            route: Some(rest.to_ascii_lowercase()),
            section: None,
            block_id: None,
            needs: Vec::new(),
            spans: vec![Span {
                start: token.start,
                end: token.end,
                kind: SpanKind::Route,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            }],
            requires_body: true,
            pomodoro_start: None,
            pomodoro_close: None,
            diagnostic: None,
        });
    };

    if !route_part.is_empty() && !is_route_token(route_part) {
        // `@bad.route#x` never routed and is not an interactive state either,
        // so it stays literal exactly like `bob capture` leaves it.
        return None;
    }

    let parsed_hash = super::tokens::parse_hash_section_and_id(prefix);
    let (right_part, third) = if parsed_hash.has_caret {
        (
            prefix.get(..parsed_hash.section_len).unwrap_or(""),
            Some(MarkerThird {
                separator_len: 1,
                part: prefix.get(parsed_hash.section_len + 1..).unwrap_or(""),
                kind: SpanKind::TaskBlockId,
                need: Need::BlockId,
            }),
        )
    } else {
        (prefix, None)
    };
    let mut parsed = marker_parse(
        token,
        MarkerShape {
            sigil_len: 1,
            route_part,
            separator_len: 1,
            right_part,
            route_kind: SpanKind::Route,
            right_kind: SpanKind::Section,
            complete_mode: EditorMode::Bullet,
            right_need: Need::Section,
            third,
            suffix: None,
        },
    );
    // `#section^id` puts the ID on `block_id`; marker_parse would otherwise
    // treat a third component as a drawer section.
    if parsed_hash.has_caret {
        parsed.section = parsed_hash.section.clone();
        parsed.block_id = parsed_hash.block_id.clone();
        if parsed_hash.incomplete_block_id
            && !parsed.needs.contains(&Need::BlockId)
        {
            parsed.needs.push(Need::BlockId);
            parsed.mode = EditorMode::Incomplete;
        }
        if parsed_hash.incomplete_section
            && !parsed.needs.contains(&Need::Section)
        {
            parsed.needs.push(Need::Section);
            parsed.mode = EditorMode::Incomplete;
        }
    }
    // A `#"…"` section literal: a complete one reports the decoded name
    // (the span already covers the quotes); an unterminated one is an
    // editing state with a section need, never a mistake.
    if !route_part.is_empty() && parsed_hash.exact {
        parsed.section = parsed_hash.section.clone();
        if parsed_hash.quoted_incomplete {
            parsed.section = None;
            parsed.mode = EditorMode::Incomplete;
            if !parsed.needs.contains(&Need::Section) {
                parsed.needs.push(Need::Section);
            }
        }
    }
    Some(parsed)
}

/// The shared shape of every `@<route><separator><right>` marker, with an
/// optional third component for `@route+block-id#section` and
/// `@route:id#pomodoro`.
pub(super) struct MarkerShape<'a> {
    pub(super) sigil_len: usize,
    pub(super) route_part: &'a str,
    pub(super) separator_len: usize,
    pub(super) right_part: &'a str,
    pub(super) route_kind: SpanKind,
    pub(super) right_kind: SpanKind,
    pub(super) complete_mode: EditorMode,
    pub(super) right_need: Need,
    pub(super) third: Option<MarkerThird<'a>>,
    pub(super) suffix: Option<MarkerSuffix>,
}

pub(super) struct MarkerThird<'a> {
    pub(super) separator_len: usize,
    pub(super) part: &'a str,
    pub(super) kind: SpanKind,
    pub(super) need: Need,
}

pub(super) struct MarkerSuffix {
    pub(super) len: usize,
    pub(super) kind: SpanKind,
}

/// Build the mode, needs, and spans for one marker from its component parts.
///
/// Spans never overlap and always sit on `char` boundaries. When a component
/// is still empty its sigil and separator become one
/// `interactive_placeholder` span so an editor can highlight the caret
/// position the user still has to fill in.
pub(super) fn marker_parse(
    token: &Token<'_>,
    shape: MarkerShape<'_>,
) -> MarkerParse {
    let suffix_len =
        shape.suffix.as_ref().map(|suffix| suffix.len).unwrap_or(0);
    let content_end = token.end - suffix_len;
    let route_end = token.start + shape.sigil_len + shape.route_part.len();
    let has_route = !shape.route_part.is_empty();
    let has_right = !shape.right_part.is_empty();
    let has_third_sep = shape.third.is_some();
    let third_part = shape.third.as_ref().map(|third| third.part).unwrap_or("");
    let third_sep_len = shape
        .third
        .as_ref()
        .map(|third| third.separator_len)
        .unwrap_or(0);
    let has_third = has_third_sep && !third_part.is_empty();
    let right_start = route_end + shape.separator_len;
    let right_end = right_start + shape.right_part.len();
    let third_start = right_end + third_sep_len;

    let mut spans = Vec::new();
    if has_route {
        spans.push(Span {
            start: token.start,
            end: route_end,
            kind: shape.route_kind,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
        if !has_right && shape.separator_len > 0 {
            spans.push(Span {
                start: route_end,
                end: right_start,
                kind: SpanKind::InteractivePlaceholder,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        }
    } else {
        let placeholder_end = route_end + shape.separator_len;
        spans.push(Span {
            start: token.start,
            end: placeholder_end,
            kind: SpanKind::InteractivePlaceholder,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
    if has_right {
        spans.push(Span {
            start: right_start,
            end: right_end,
            kind: shape.right_kind,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }
    if let Some(third) = shape.third.as_ref() {
        if third.part.is_empty() {
            spans.push(Span {
                start: right_end,
                end: third_start,
                kind: SpanKind::InteractivePlaceholder,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        } else {
            spans.push(Span {
                start: third_start,
                end: content_end,
                kind: third.kind,
                project_note: None,
                title: None,
                key: None,
                section_action: None,
            });
        }
    }
    if let Some(suffix) = shape.suffix.as_ref() {
        spans.push(Span {
            start: content_end,
            end: token.end,
            kind: suffix.kind,
            project_note: None,
            title: None,
            key: None,
            section_action: None,
        });
    }

    // A `@route#` bullet is executable today (it means "any non-Tasks
    // section"), so it keeps its complete mode while still reporting the
    // section it could still resolve. A section can only be offered once the
    // route that owns its headings is known. A trailing `#` on a sub-bullet
    // marker is required once typed: `@route+id#` is incomplete.
    let section_is_optional =
        shape.right_need == Need::Section && !has_third_sep;
    let third_ok = !has_third_sep || has_third;

    let mut needs = Vec::new();
    if !has_route {
        needs.push(Need::Route);
    }
    if !has_right && (has_route || !section_is_optional) {
        needs.push(shape.right_need);
    }
    if let Some(third) = shape.third.as_ref()
        && third.part.is_empty()
    {
        needs.push(third.need);
    }

    let mode = if has_route && (has_right || section_is_optional) && third_ok {
        shape.complete_mode
    } else {
        EditorMode::Incomplete
    };

    let section = if has_third {
        Some(third_part.to_string())
    } else if shape.right_need == Need::Section && has_right {
        Some(shape.right_part.to_string())
    } else {
        None
    };

    MarkerParse {
        mode,
        route: has_route.then(|| shape.route_part.to_ascii_lowercase()),
        section,
        block_id: (shape.right_need != Need::Section && has_right)
            .then(|| shape.right_part.to_string()),
        needs,
        spans,
        requires_body: false,
        pomodoro_start: None,
        pomodoro_close: None,
        diagnostic: None,
    }
}

pub(super) fn token_diagnostic(
    token: &Token<'_>,
    code: &'static str,
    message: &str,
) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        code,
        message: message.to_string(),
        range: Some((token.start, token.end)),
        rewrite: None,
    }
}

/// Surface retired trailing markers as diagnostics. The rule itself is
/// the shared retirement copy, so the editor and `bob capture` never
/// disagree about which inputs are affected.
pub(super) fn retired_marker_diagnostics(
    markers: &TerminalMarkers,
) -> Vec<Diagnostic> {
    markers
        .retired
        .iter()
        .map(|retired| Diagnostic {
            severity: Severity::Error,
            code: super::markers::retired_marker_code(retired.family),
            message: super::markers::retired_marker_error(retired),
            range: retired.span,
            rewrite: retired.span.map(|(start, end)| DiagnosticRewrite {
                start,
                end,
                replacement: retired.replacement.clone(),
                label: format!("use {}", retired.replacement),
            }),
        })
        .collect()
}

/// Compatibility wrapper used by older call sites that only expected one
/// retired-priority diagnostic.
pub(super) fn retired_priority_marker_diagnostic(
    markers: &TerminalMarkers,
) -> Option<Diagnostic> {
    retired_marker_diagnostics(markers).into_iter().next()
}

// ---------------------------------------------------------------------------
// Cursor-aware completion
// ---------------------------------------------------------------------------
