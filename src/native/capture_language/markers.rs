//! Terminal-marker extraction, schedules, priorities, clips, and marker messages.

use super::bare_name::{can_spell_bare, start_name_spelling};
use super::editor_model::*;
use super::model::*;
use super::snooze::is_snooze_token;
use super::tokens::*;

/// Parse one whitespace-free token as a schedule offset (`s:<N>`), returning
/// the non-negative day count. Invalid or overflowing tokens stay literal.
pub(crate) fn parse_schedule_token(token: &str) -> Option<u64> {
    let digits = token.strip_prefix("s:")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()
}

/// Parse one whitespace-free token as a priority level (`$` or `$<N>`),
/// returning the 1-based level number. A bare `$` is level 1. Non-digit or
/// overflowing tokens stay literal.
pub(crate) fn parse_priority_token(token: &str) -> Option<u64> {
    let digits = token.strip_prefix('$')?;
    if digits.is_empty() {
        return Some(1);
    }
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()
}

/// Parse the retired `p:<digits>` spelling. Malformed tokens such as `p:x`
/// stay literal, matching the old parser.
pub(crate) fn parse_retired_priority_token(token: &str) -> Option<u64> {
    let digits = token.strip_prefix("p:")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()
}

/// True when the token is `$`/`$<N>` or the retired `p:<digits>` spelling.
pub(crate) fn is_priority_marker_token(token: &str) -> bool {
    parse_priority_token(token).is_some()
        || parse_retired_priority_token(token).is_some()
}

/// `\$` or `\$<digits>`: the escaped form of a priority marker.
pub(crate) fn is_escaped_priority_token(token: &str) -> bool {
    token
        .strip_prefix('\\')
        .is_some_and(|rest| parse_priority_token(rest).is_some())
}

/// Shared execution/editor message for a typed retired `p:<N>` or `$<N>`
/// token.
pub(crate) fn retired_priority_marker_error(token: &str) -> String {
    let replacement = retired_priority_replacement(token);
    let number = replacement.strip_prefix("%p").unwrap_or("1");
    if number.is_empty() || number == "1" {
        format!(
            "`{token}` is retired — write `{replacement}` for priority level 1 (a bare `%p` means `%p1`)"
        )
    } else {
        format!(
            "`{token}` is retired — write `{replacement}` for priority level {number} (a bare `%p` means `%p1`)"
        )
    }
}

pub(crate) fn retired_schedule_marker_error(token: &str) -> String {
    let replacement = retired_schedule_replacement(token);
    let example = replacement.strip_prefix("%s").unwrap_or("1");
    let example = if example.is_empty() { "1" } else { example };
    if example == "1" {
        format!(
            "`{token}` is retired — write `{replacement}` (1 day out; `%s` alone is tomorrow)"
        )
    } else {
        format!(
            "`{token}` is retired — write `{replacement}` ({example} days out; `%s` alone is tomorrow)"
        )
    }
}

pub(crate) fn retired_snooze_marker_error(token: &str) -> String {
    let replacement = retired_snooze_replacement(token);
    format!("`{token}` is retired — write `{replacement}`")
}

pub(crate) fn retired_marker_error(retired: &RetiredMarker) -> String {
    match retired.family {
        RetiredFamily::Schedule => {
            retired_schedule_marker_error(&retired.token)
        }
        RetiredFamily::Priority => {
            retired_priority_marker_error(&retired.token)
        }
        RetiredFamily::Snooze => retired_snooze_marker_error(&retired.token),
    }
}

pub(crate) fn retired_marker_code(family: RetiredFamily) -> &'static str {
    match family {
        RetiredFamily::Schedule => "retired_schedule_marker",
        RetiredFamily::Priority => "retired_priority_marker",
        RetiredFamily::Snooze => "retired_snooze_marker",
    }
}

pub(crate) fn retired_schedule_replacement(token: &str) -> String {
    let digits = token.strip_prefix("s:").unwrap_or("");
    if digits.is_empty() {
        "%s".to_string()
    } else {
        format!("%s{digits}")
    }
}

pub(crate) fn retired_priority_replacement(token: &str) -> String {
    if let Some(digits) = token.strip_prefix("p:") {
        return if digits.is_empty() {
            "%p".to_string()
        } else {
            format!("%p{digits}")
        };
    }
    let digits = token.strip_prefix('$').unwrap_or("");
    if digits.is_empty() {
        "%p".to_string()
    } else {
        format!("%p{digits}")
    }
}

pub(crate) fn retired_snooze_replacement(token: &str) -> String {
    let value = token.strip_prefix("z:").unwrap_or("");
    if value.is_empty() {
        "%z".to_string()
    } else {
        format!("%z{value}")
    }
}

/// Whether a `$` / `$<digits>` token is a retired priority marker under
/// the invocation's configured level count. `None` refuses every
/// digits-only `$` conservatively; a known count keeps `$0`, above-range
/// values, and non-digit tails as prose.
pub(crate) fn retired_dollar_level(
    token: &str,
    priority_level_count: Option<u32>,
) -> Option<u64> {
    let number = parse_priority_token(token)?;
    match priority_level_count {
        None => Some(number),
        Some(count) => {
            if number >= 1 && number <= u64::from(count) {
                Some(number)
            } else {
                None
            }
        }
    }
}

/// Drop the leading `\` of a terminal-region `\$`/`\$<N>` escape.
pub(crate) fn unescape_priority_text(
    text: &str,
    span: Option<(usize, usize)>,
    escapes: &[(usize, usize)],
) -> String {
    if span.is_some_and(|(start, _)| escapes.contains(&(start, start + 1))) {
        text.strip_prefix('\\').unwrap_or(text).to_string()
    } else {
        text.to_string()
    }
}

enum ExtractedTerminal {
    Retired,
}

/// Remove schedule markers from the terminal marker region.
/// Each marker kind is extracted at most once, in either order, on either
/// side of a trailing route token. A duplicate or non-marker stops parsing.
///
/// The returned span list records the byte range of every removed token that
/// carried one. `&str` tokens carry no position, so the flat execution path
/// always receives an empty list and discards it.
pub(crate) fn extract_terminal_markers<T: ParseToken>(
    tokens: &mut Vec<T>,
) -> (TerminalMarkers, Vec<(SpanKind, usize, usize)>) {
    extract_terminal_markers_with(tokens, None)
}

/// Remove retired trailing `s:<N>` / `$<N>` / `z:<when>` / `p:<N>` tokens
/// from the terminal marker region. Active schedule, priority, and snooze
/// values come from `%s` / `%p` / `%z` via [`super::directive`].
pub(crate) fn extract_terminal_markers_with<T: ParseToken>(
    tokens: &mut Vec<T>,
    priority_level_count: Option<u32>,
) -> (TerminalMarkers, Vec<(SpanKind, usize, usize)>) {
    let marker_like = |token: &str| {
        parse_schedule_token(token).is_some()
            || retired_dollar_level(token, priority_level_count).is_some()
            || parse_retired_priority_token(token).is_some()
            || is_snooze_token(token)
    };
    let route_index = if tokens
        .last()
        .is_some_and(|token| is_route_marker(token.text()))
    {
        Some(tokens.len() - 1)
    } else {
        let mut index = tokens.len();
        while index > 0 && marker_like(tokens[index - 1].text()) {
            index -= 1;
        }
        if index > 0 && is_route_marker(tokens[index - 1].text()) {
            Some(index - 1)
        } else {
            None
        }
    };
    let mut cursor = match route_index {
        Some(index) if index == tokens.len() - 1 => index,
        _ => tokens.len(),
    };
    let route_before_trailing_markers =
        route_index.is_some_and(|index| index < tokens.len() - 1);
    let mut markers = TerminalMarkers::default();
    let spans = Vec::new();
    let mut reached_route = false;

    while cursor > 0 {
        let index = cursor - 1;
        if route_index == Some(index) {
            reached_route = true;
            break;
        }
        match extract_terminal_marker(
            tokens[index].text(),
            tokens[index].span(),
            &mut markers,
            priority_level_count,
        ) {
            Some(ExtractedTerminal::Retired) => {
                tokens.remove(index);
                cursor -= 1;
            }
            None => {
                record_priority_escape(
                    tokens[index].text(),
                    tokens[index].span(),
                    &mut markers,
                    priority_level_count,
                );
                break;
            }
        }
    }

    if reached_route && route_before_trailing_markers {
        cursor = route_index.expect("reached route");
        while cursor > 0 {
            let index = cursor - 1;
            match extract_terminal_marker(
                tokens[index].text(),
                tokens[index].span(),
                &mut markers,
                priority_level_count,
            ) {
                Some(ExtractedTerminal::Retired) => {
                    tokens.remove(index);
                    cursor -= 1;
                }
                None => {
                    record_priority_escape(
                        tokens[index].text(),
                        tokens[index].span(),
                        &mut markers,
                        priority_level_count,
                    );
                    break;
                }
            }
        }
    }

    (markers, spans)
}

/// Consume one retired terminal marker token. Active schedule/priority/
/// snooze values are never assigned here.
fn extract_terminal_marker(
    token: &str,
    span: Option<(usize, usize)>,
    markers: &mut TerminalMarkers,
    priority_level_count: Option<u32>,
) -> Option<ExtractedTerminal> {
    if is_snooze_token(token) {
        if markers
            .retired
            .iter()
            .any(|retired| retired.family == RetiredFamily::Snooze)
        {
            return None;
        }
        markers.retired.push(RetiredMarker {
            token: token.to_string(),
            span,
            family: RetiredFamily::Snooze,
            replacement: retired_snooze_replacement(token),
        });
        return Some(ExtractedTerminal::Retired);
    }
    if parse_schedule_token(token).is_some() {
        if markers
            .retired
            .iter()
            .any(|retired| retired.family == RetiredFamily::Schedule)
        {
            return None;
        }
        markers.retired.push(RetiredMarker {
            token: token.to_string(),
            span,
            family: RetiredFamily::Schedule,
            replacement: retired_schedule_replacement(token),
        });
        return Some(ExtractedTerminal::Retired);
    }
    if retired_dollar_level(token, priority_level_count).is_some()
        || parse_retired_priority_token(token).is_some()
    {
        if markers
            .retired
            .iter()
            .any(|retired| retired.family == RetiredFamily::Priority)
        {
            return None;
        }
        markers.retired.push(RetiredMarker {
            token: token.to_string(),
            span,
            family: RetiredFamily::Priority,
            replacement: retired_priority_replacement(token),
        });
        return Some(ExtractedTerminal::Retired);
    }
    None
}

fn record_priority_escape(
    token: &str,
    span: Option<(usize, usize)>,
    markers: &mut TerminalMarkers,
    priority_level_count: Option<u32>,
) {
    if token.strip_prefix('\\').is_some_and(|rest| {
        retired_dollar_level(rest, priority_level_count).is_some()
    }) && let Some((start, _)) = span
    {
        markers.priority_escapes.push((start, start + 1));
    }
}

pub(super) fn is_route_marker(token: &str) -> bool {
    parse_route_token(token).is_some()
        || (is_sub_bullet_marker_candidate(token)
            && parse_sub_bullet_route_token(token).is_ok())
        || (is_task_block_id_marker_candidate(token)
            && parse_task_block_id_route_token(token).is_ok())
        || (is_pomodoro_marker_candidate(token)
            && parse_pomodoro_route_token(token).is_ok())
}

pub(super) fn normalize_forced_route(route: &str) -> Result<String, String> {
    if is_route_token(route) {
        return Ok(route.to_ascii_lowercase());
    }

    Err("--route must contain only A-Z, a-z, 0-9, '_' or '-'".to_string())
}

pub(crate) fn is_route_token(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
        })
}

pub(super) const GLOBAL_DESTINATION_SHAPE_ERROR: &str =
    "invalid `@@` declaration: `@@` takes a route (`@@foo`)";

pub(super) const GLOBAL_DESTINATION_ROUTE_ERROR: &str =
    "global destination route must contain only A-Z, a-z, 0-9, '_' or '-'";

pub(super) const MISSING_CAPTURE_ITEM_ERROR: &str =
    "global destination declaration has no capture item; add a capture item to this draft";

pub(super) const EXPLICIT_TOGGLE_ONLY_MARKER_ERROR: &str = "explicit toggle `!` is only valid on a marker-only `@<route>+<block-id>!` capture; it cannot be combined with body text, authored children, clipboard, schedule, or priority";

pub(super) const EXPLICIT_TOGGLE_REPEATED_ERROR: &str =
    "explicit toggle `!` cannot be repeated; use a single `@<route>+<block-id>!`";

pub(super) const EXPLICIT_TOGGLE_GLOBAL_ERROR: &str = "explicit toggle `!` cannot be used on a `@@` destination; use a marker-only `@<route>+<block-id>!` item";

pub(super) const SUB_BULLET_SHAPE_ERROR: &str =
    "sub-bullet capture markers must use @<route>+<block-id> or @<route>+<block-id>#<section>";

pub(super) const SUB_BULLET_ROUTE_ERROR: &str =
    "sub-bullet capture route must contain only A-Z, a-z, 0-9, '_' or '-'";

pub(super) const SUB_BULLET_BLOCK_ID_ERROR: &str =
    "sub-bullet capture block ID must be non-empty and contain only A-Z, a-z, 0-9 or '-'";

pub(super) const INVALID_DRAWER_ERROR: &str =
    "invalid drawer: use `#slug` (`#notes`, `#future-work`) or `#\"TITLE\"` (`#\"NON-GOALS\"`, `#\"Q&A\"`, `#\"API (V2)\"`)";

pub(super) const TASK_BLOCK_ID_ROUTE_ERROR: &str =
    "task block-ID capture route must contain only A-Z, a-z, 0-9, '_' or '-'";

pub(super) const TASK_BLOCK_ID_ERROR: &str =
    "task block-ID capture block ID must be non-empty and contain only A-Z, a-z, 0-9 or '-'";

pub(super) const RETIRED_DOUBLE_COLON_ERROR: &str = "'@<route>::<block-id>' is no longer accepted; use '@<route>^<block-id>' to create an ordinary task with an authored block ID";

pub(super) const POMODORO_SHAPE_ERROR: &str =
    "Pomodoro capture markers must use @<route>:<block-id> or @<route>:<block-id>#<pomodoro>";

pub(super) const POMODORO_ROUTE_ERROR: &str =
    "Pomodoro capture route must contain only A-Z, a-z, 0-9, '_' or '-'";

pub(super) const POMODORO_BLOCK_ID_ERROR: &str =
    "Pomodoro capture block ID must be non-empty and contain only A-Z, a-z, 0-9 or '-'";

pub(super) const POMODORO_NAME_ERROR: &str =
    "Pomodoro capture name must contain only A-Z, a-z, 0-9 or \
`& ' ( ) + , . / -`";

pub(super) const POMODORO_NAME_REQUIRED_ERROR: &str = "Pomodoro capture requires a Pomodoro name: `@<route>:<block-id>#<pomodoro>` (run `bob capture-pomodoros` to list today's Pomodoros)";

/// Misordered project-note marker: the `@` seal must sit right after the
/// block ID, because an `@` after `#name` would be part of the Pomodoro
/// name. `separator` selects the `^` create form or the `:` offer form.
pub(super) fn project_note_misordered_error(
    route: &str,
    block_id: &str,
    name: &str,
) -> String {
    project_note_misordered_error_with(route, '^', block_id, name)
}

pub(super) fn project_note_misordered_error_with(
    route: &str,
    separator: char,
    block_id: &str,
    name: &str,
) -> String {
    format!(
        "put the project-note `@` right after the block ID: `@{route}{separator}{block_id}@#{name}` (an `@` after `#{name}` would be part of the Pomodoro name)"
    )
}

/// R3: a glued `#` after `^id` is never a drawer; type it separately.
pub(super) fn project_note_name_without_plus_error(
    route: &str,
    block_id: &str,
    name: &str,
) -> String {
    let _ = (route, block_id, name);
    "a new task has no drawers: type it with a separate `#fix` (`Fix the parser @sase^parser #fix`)".to_string()
}

/// Empty Pomodoro name on a `^` project-note marker (`@route^id@#`).
pub(super) fn project_note_name_required_error(
    route: &str,
    block_id: &str,
) -> String {
    project_note_name_required_error_with(route, '^', block_id)
}

pub(super) fn project_note_name_required_error_with(
    route: &str,
    separator: char,
    block_id: &str,
) -> String {
    format!(
        "project-note capture requires a Pomodoro name: `@{route}{separator}{block_id}@#<pomodoro>` (run `bob capture-pomodoros` to list today's Pomodoros)"
    )
}

/// Retired `+` project-note form. A project note is sealed with `@`; the
/// caller passes the typed token plus its route, block, and name parts so
/// the message can teach the sealed replacement. `:`-typed forms teach the
/// offer replacement first; `^`-typed forms teach create first.
pub(super) fn retired_project_note_marker_error(
    typed: &str,
    route: &str,
    block_id: &str,
    pomodoro_name: Option<&str>,
) -> String {
    let route_display = if route.is_empty() { "<route>" } else { route };
    let route_lower = route.to_ascii_lowercase();
    let route_shown = if route.is_empty() {
        "<route>".to_string()
    } else {
        route_lower
    };
    // `:`-typed retirements (`@r:id+`) are the offer form; `^`-typed ones
    // (`@r^id+`) are the create form. Caret `^r:id+` never reaches here.
    let is_offer = typed.contains(':');
    let (primary, secondary, secondary_hint) = match (is_offer, pomodoro_name) {
        (true, Some(name)) => (
            format!("@{route_display}:{block_id}@#{name}"),
            format!("@{route_display}^{block_id}@#{name}"),
            "to link none",
        ),
        (true, None) => (
            format!("@{route_display}:{block_id}@"),
            format!("@{route_display}^{block_id}@"),
            "to link none",
        ),
        (false, Some(name)) => (
            format!("@{route_display}^{block_id}@#{name}"),
            format!("@{route_display}:{block_id}@#{name}"),
            "to also choose which of its tasks to link",
        ),
        (false, None) => (
            format!("@{route_display}^{block_id}@"),
            format!("@{route_display}:{block_id}@"),
            "to also choose which of its tasks to link",
        ),
    };
    let mut message = if is_offer {
        match pomodoro_name {
            Some(_) => format!(
                "`{typed}` is retired: a project note is sealed with `@`. Write `{primary}` to choose which of its tasks to link, or `{secondary}` to link none"
            ),
            None => format!(
                "`{typed}` is retired: a project note is sealed with `@`. Write `{primary}` to choose which of its tasks to link, or `{secondary}` to link none"
            ),
        }
    } else {
        match pomodoro_name {
            Some(_) => format!(
                "`{typed}` is retired: a project note is sealed with `@`. Write `{primary}`, or `{secondary}` to also choose which of its tasks to link"
            ),
            None => format!(
                "`{typed}` is retired: a project note is sealed with `@`. Write `{primary}`, or `{secondary}` to also choose which of its tasks to link"
            ),
        }
    };
    let _ = secondary_hint;
    if pomodoro_name.is_none() {
        message.push_str(&format!(
            " (`@{route_shown}+{block_id}` adds a sub-bullet under that task)"
        ));
    }
    message
}

/// A sealed project-note marker must end at the `@` seal: anything after it
/// is never part of the marker. Defaults to the `^` create form.
pub(super) fn invalid_project_note_marker_error(
    route: &str,
    block_id: &str,
    pomodoro_name: Option<&str>,
) -> String {
    invalid_project_note_marker_error_with(route, '^', block_id, pomodoro_name)
}

pub(super) fn invalid_project_note_marker_error_with(
    route: &str,
    separator: char,
    block_id: &str,
    pomodoro_name: Option<&str>,
) -> String {
    let base = match pomodoro_name {
        Some(name) if !name.is_empty() => {
            format!("@{route}{separator}{block_id}@#{name}")
        }
        _ => format!("@{route}{separator}{block_id}@"),
    };
    format!(
        "the project-note `@` ends the marker: write `{base}` or `{base}#<pomodoro>`"
    )
}

/// A `+` after a sub-bullet block ID is a sub-bullet, never a seal. Teach
/// the sealed project-note spelling.
pub(super) fn sub_bullet_seal_hint_error(token: &str) -> String {
    format!(
        "`{token}` adds a sub-bullet under an existing task; a new project note is `@cash^goog-exit@` (or `@cash:goog-exit@`)"
    )
}

pub(super) const UNUSED_PROJECT_NOTE_POMODORO_ERROR_PREFIX: &str =
    "picks the Pomodoro for ` :<id>` task links, but no task bullet ends with ` :<id>`";

/// A project-note `#pomodoro` name with no ` :` task to link.
pub(crate) fn unused_project_note_pomodoro_error(name: &str) -> String {
    format!(
        "`#{name}` {UNUSED_PROJECT_NOTE_POMODORO_ERROR_PREFIX}; add one or remove `#{name}`"
    )
}

/// Offer-form `#pomodoro` name with neither an open task to offer nor a
/// ` :` task to link.
pub(crate) fn unused_project_note_offer_pomodoro_error(name: &str) -> String {
    format!(
        "`#{name}` picks the Pomodoro for this project's task links, but it has no open task to offer or ` :` task to link; add a task bullet or remove `#{name}`"
    )
}

pub(super) const POMODORO_START_SHAPE_ERROR: &str = "Pomodoro start suffix must mirror se<X>: use `=<X>` where <X> is empty, digits, `-` or `+` with optional digits, or digits followed by one `-` or `+` and optional digits (for example `=`, `=3`, `=-2`, `=+2`, `=3+1`)";

pub(super) const POMODORO_START_OVERFLOW_ERROR: &str =
    "Pomodoro start suffix is too large; use a smaller duration or offset";

pub(super) const POMODORO_START_PROJECT_NOTE_ERROR: &str = "Pomodoro start suffix `=<X>` applies only to `@<route>:<block-id>` task captures, not project-note `@<route>^<block-id>@` forms";

pub(crate) const POMODORO_START_SCHEDULE_CONFLICT_ERROR: &str = "Pomodoro start suffix `=<X>` cannot be combined with `%s`; a scheduled Blocked task cannot start its session";

pub(crate) const POMODORO_START_PRIORITY_CONFLICT_ERROR: &str = "Pomodoro start suffix `=<X>` cannot be combined with `%p`; a scheduled Blocked task cannot start its session";

pub(crate) const POMODORO_LINK_SHAPE_ERROR: &str = "`^route:block-id` must be the whole capture item; to create a new Pomodoro-linked task use `<text> @route:block-id`";

pub(super) const POMODORO_LINK_INCOMPLETE_ERROR: &str = "incomplete Pomodoro link; finish the marker `^<route>:<block-id>` (for example `^sase:deep-fix`)";

pub(super) const POMODORO_LINK_NAME_INCOMPLETE_ERROR: &str = "incomplete Pomodoro link; finish the Pomodoro name `^<route>:<block-id>#<pomodoro>`";

pub(super) const POMODORO_LINK_PROJECT_ERROR: &str = "`^route:block-id@` is not a capture form; create a project note with `@route^block-id@`";

pub(super) const POMODORO_LINK_TOGGLE_ERROR: &str = "Pomodoro link `^route:block-id!` is a task toggle; use `@route+block-id!` for the explicit toggle";

/// T3: a whole-draft `/query` Go To picker search. The query only opens
/// the picker; it is never captured.
pub(super) fn task_goto_picker_error(token: &str) -> String {
    format!(
        "`{token}` opens the Go To picker; pick a task to open it in Obsidian — it never captures"
    )
}

/// T4: a whole-draft `//query` Go To Notes picker search. The query only
/// opens the picker; it is never captured.
pub(super) fn note_goto_picker_error(token: &str) -> String {
    format!(
        "`{token}` opens the Go To Notes picker; pick a note to open it in Obsidian — it never captures"
    )
}

/// T5: a whole-draft `@route^id` caret Go To. The address only opens the
/// named block in Obsidian; it is never captured. Lexical: the notebook
/// clause uses the notebook policy when it is already loaded.
pub(super) fn caret_goto_error(
    token: &str,
    route_label: &str,
    block_id: &str,
    notebook: bool,
) -> String {
    let kind = if notebook { "note" } else { "task" };
    format!(
        "`{token}` opens {route_label} at ^{block_id} in Obsidian — it never captures; add {kind} text after the ID to create a {kind} with this ID"
    )
}

/// T1: a `:` picker query whose suffix is not a complete caret link. The
/// query is only a picker search; it is never captured.
pub(super) fn task_link_picker_error(token: &str) -> String {
    format!(
        "`{token}` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"
    )
}

/// T2: a `:` picker query whose suffix parses as a complete caret link
/// (`route:block-id[#name][=<X>|=x…]`). It teaches the `@` spelling.
pub(super) fn task_link_picker_at_error(token: &str, query: &str) -> String {
    format!(
        "`{token}` opens the task picker; to link that task, write `@{query}`"
    )
}

/// A whole-item `!` query (`!`, `!fix`, `!sase:`): only a picker search,
/// never captured. It teaches the `!<note>:<block-id>` spelling.
pub(super) fn bang_picker_error(token: &str) -> String {
    format!(
        "`{token}` opens the task picker; pick a task to insert its `!<note>:<block-id>` token, or write one yourself (for example `!sase:fix-flaky`)"
    )
}

/// A claimed `!` item with extra text: a complete token must be the whole
/// capture item. `extra` names what to remove (`more`-text in backticks,
/// or `its child lines`).
pub(super) fn bang_invalid_error(raw: &str, extra: &str) -> String {
    format!(
        "`{raw}` completes an existing task and must be the whole capture item; remove {extra}"
    )
}

/// Hint appended when a claimed `!` token carries an `=` or `#` suffix.
pub(super) const BANG_SUFFIX_HINT: &str =
    "`!` takes no `=` or `#` suffix; to complete the running session's link while closing, use `x!N`";

/// Hint appended when one item holds two complete `!` tokens.
pub(super) const BANG_BULK_HINT: &str =
    "put each completion on its own item, separated by a blank line";

/// A terminal-plus selector is an editor-only task search gesture. It
/// cannot be captured until the user accepts a candidate, which supplies
/// the canonical `@route+block-id` parent marker.
pub(super) fn parent_task_picker_error(token: &str) -> String {
    format!(
        "`{token}` needs a task selection; choose a task to append to before capture"
    )
}

/// Same picker, when `+` sits beside `&`/`*` and is choosing the owner
/// to relate rather than a parent to append to.
pub(super) fn parent_task_relate_error(token: &str) -> String {
    format!(
        "`{token}` needs a task selection; choose the task to relate before capture"
    )
}

pub(super) const POMODORO_ADJUST_ZERO_ERROR: &str = "Pomodoro adjustment magnitude must be positive; `+0` and `-0` adjust nothing (for example `+5` extends by 25 minutes)";

pub(super) const POMODORO_ADJUST_OVERFLOW_ERROR: &str =
    "Pomodoro adjustment is too large; use a smaller unit count";

pub(super) const POMODORO_ADJUST_SHAPE_ERROR: &str = "Pomodoro adjustment items must contain only the signed count (for example `+5` or `-`); remove extra text, markers, or child lines";

pub(super) const POMODORO_ADJUST_FORCED_ERROR: &str = "Pomodoro adjustment `+N`/`-N` cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the adjustment alone";

pub(super) const POMODORO_SHIFT_ZERO_ERROR: &str = "Pomodoro shift magnitude must be positive; `++0` and `--0` move nothing (for example `++3` moves today's Pomodoro 15 minutes later)";

pub(super) const POMODORO_SHIFT_OVERFLOW_ERROR: &str =
    "Pomodoro shift is too large; use a smaller unit count";

pub(super) const POMODORO_SHIFT_SHAPE_ERROR: &str = "Pomodoro shift items must contain only the operator (for example `++3` or `--`); remove extra text, markers, or child lines";

pub(super) const POMODORO_SHIFT_FORCED_ERROR: &str = "Pomodoro shift `++N`/`--N` cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the shift alone";

pub(crate) const POMODORO_CLOSE_INTERNAL_BULLETS_ERROR: &str =
    "a close never carries authored sub-bullets";

pub(crate) const POMODORO_START_FORCED_ERROR: &str = "Pomodoro start `=<X>` cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the start alone";

pub(super) const POMODORO_CLOSE_FORCED_ERROR: &str = "Pomodoro close `x` cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the close alone";

pub(crate) const POMODORO_SPLIT_FORCED_ERROR: &str = "Pomodoro split `=/` cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the split alone";

pub(crate) const POMODORO_MERGE_FORCED_ERROR: &str = "Pomodoro merge `=*` cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the merge alone";

/// Whole-item split shape error, formatted with the typed token.
pub(super) fn pomodoro_split_shape_error(token: &str) -> String {
    format!(
        "Pomodoro split `{token}` must be the whole capture item; remove extra text, markers, or child lines"
    )
}

/// Split selector errors: empty, incomplete literal, or invalid characters.
pub(super) fn pomodoro_split_selector_error(
    token: &str,
    selector: &str,
) -> String {
    if selector.is_empty() {
        if token.ends_with('#') {
            return format!(
                "`{token}` is incomplete: type a task type after `#` (for example `{token}fix`)"
            );
        }
        return format!(
            "Pomodoro split `{token}` has an empty `#` selector; type a task type after each `#` (for example `=/build#fix`)"
        );
    }
    format!(
        "Pomodoro split selector `{selector}` in `{token}` may contain only A-Z, a-z, 0-9 or `& ' ( ) + , . / -`; write spaces as `-`"
    )
}

/// Whole-item merge shape error, formatted with the typed token.
pub(super) fn pomodoro_merge_shape_error(token: &str) -> String {
    format!(
        "Pomodoro merge `{token}` must be the whole capture item; remove extra text, markers, or child lines"
    )
}

/// Merge dest selector errors: empty, incomplete literal, or invalid characters.
pub(super) fn pomodoro_merge_selector_error(
    token: &str,
    selector: &str,
) -> String {
    if selector.is_empty() {
        if token.ends_with('#') {
            return format!(
                "`{token}` is incomplete: type a destination after `#` (for example `{token}fix`)"
            );
        }
        return format!(
            "Pomodoro merge `{token}` has an empty `#` selector; type a destination after each `#` (for example `=*build#fix`)"
        );
    }
    format!(
        "Pomodoro merge selector `{selector}` in `{token}` may contain only A-Z, a-z, 0-9 or `& ' ( ) + , . / -`; write spaces as `-`"
    )
}

/// Whole-item start shape error, formatted with the typed token: a counted
/// token with extra text, markers, or child lines, or an exact token with
/// child lines, is never a task.
pub(super) fn pomodoro_start_shape_error(token: &str, suffix: &str) -> String {
    format!(
        "Pomodoro start `{token}` must be the whole capture item; remove extra text, markers, or child lines (to start a task's session instead, use `^route:block-id={suffix}`)"
    )
}

/// A dash continued into letters is a bare-name spelling that must use `#`.
pub(super) fn pomodoro_glued_timing_error(
    token: &str,
    hash_form: &str,
) -> String {
    format!(
        "`{token}` puts `-` inside a bare Pomodoro name; write `{hash_form}` (bare names cannot contain `-`)"
    )
}

pub(super) fn pomodoro_named_start_close_error(
    token: &str,
    suggestion: &str,
) -> String {
    format!(
        "`{token}` has a close-shaped name; write `{suggestion}` to select it"
    )
}

/// Retired `@` timing separator or redundant `#` on a bare-spellable name.
pub(super) fn retired_start_spelling_error(
    token: &str,
    reason: &str,
    suggestion: &str,
) -> String {
    format!("`{token}` is retired: {reason}; write `{suggestion}`")
}

/// Named-start E1: `=#` / `=3#` with an empty name part.
pub(super) fn pomodoro_named_start_incomplete_error(token: &str) -> String {
    if token.contains("#“") {
        return format!(
            "`{token}` is incomplete: close the exact-name literal with `”` (for example `{token}”`)"
        );
    }
    if token.contains("#\"") {
        return format!(
            "`{token}` is incomplete: close the exact-name literal with `\"` (for example `{token}\"`)",
        );
    }
    format!(
        "`{token}` is incomplete: type a Pomodoro name after `#` (for example `{token}deep-work`)"
    )
}

/// Named-start E2: invalid name characters.
pub(super) fn pomodoro_named_start_name_error(
    name: &str,
    token: &str,
) -> String {
    // Inside a `#"…"` literal spaces are fine; only the charset applies.
    if token.contains("#\"") || token.contains("#“") {
        return format!(
            "Pomodoro name `{name}` in `{token}` may contain only A-Z, 0-9 or `& ' ( ) + , . / -` and spaces, and must start with a letter or digit"
        );
    }
    format!(
        "Pomodoro name `{name}` in `{token}` may contain only A-Z, a-z, 0-9 or `& ' ( ) + , . / -`; write spaces as `-`"
    )
}

/// Named-start E4 base: extra text or child lines on a named start.
pub(super) fn pomodoro_named_start_shape_error(
    token: &str,
    suffix: &str,
    name: &str,
) -> String {
    format!(
        "Pomodoro start `{token}` must be the whole capture item; remove extra text, markers, or child lines (to start a task's session in a named Pomodoro instead, use `^route:block-id#{name}={suffix}`)"
    )
}

/// Named-start E4 variant when the name is empty and extra text follows
/// (`=# bugs`): no space after `#`. `sigil` is the typed `=` prefix.
pub(super) fn pomodoro_named_start_nospace_error(
    sigil: &str,
    suffix: &str,
    word: &str,
) -> String {
    format!(
        "write the Pomodoro name right after `#`, with no space: `{sigil}{suffix}#{word}`"
    )
}

/// A claimed doubled start spelling. The single `=` rewrite is computed by
/// removing one leading `=` from the typed token.
pub(super) fn pomodoro_double_start_error(token: &str) -> String {
    let single = token.strip_prefix('=').unwrap_or(token);
    let rewrite = match super::item::session_equals_token(single) {
        Some(super::item::EqualsToken::Start {
            suffix,
            len,
            name: Some(name),
            name_spelling: Some(super::bare_name::NameSpelling::Hash),
            name_is_literal: false,
            ..
        }) if super::bare_name::can_spell_bare(&name) => {
            let trailing = single
                .get(len..)
                .and_then(|rest| rest.strip_prefix('='))
                .filter(|rest| {
                    !rest.is_empty()
                        && rest
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || byte == b'-')
                });
            if suffix.is_empty() {
                format!("={name}{}", trailing.unwrap_or_default())
            } else if trailing.is_none() {
                format!("={suffix}{name}")
            } else {
                single.to_string()
            }
        }
        _ => single.to_string(),
    };
    format!(
        "`{token}` is retired: `=` restarts or swaps the running Pomodoro by itself; write `{rewrite}`"
    )
}

/// Retired `==x`-family close shape (`==x`, `==X1`, `==*`, `==!2`).
/// `close_spelling` is the bare rewrite of the typed tail (`x`, `x1`, `x*`).
pub(super) fn pomodoro_double_close_error(
    token: &str,
    close_spelling: &str,
) -> String {
    format!(
        "`{token}` is not a close: close the running Pomodoro with `{close_spelling}`"
    )
}

/// A retired whole-item `=`-prefixed close (`=x`, `=X2`, `=x wired`, `=*1`,
/// `=!`, `=x#bugs`). `token` is the typed token and `rewrite` the same line
/// spelled with the bare `x` close.
pub(super) fn retired_whole_item_close_error(
    token: &str,
    rewrite: &str,
) -> String {
    format!(
        "`{token}` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `{rewrite}`"
    )
}

/// A retired `=*…`/`=!…` link-suffix alias (`^bob:stop=*`, `@r:id=!2`).
/// `token` is the typed suffix and `rewrite` its `=x…` spelling.
pub(super) fn retired_link_close_alias_error(
    token: &str,
    rewrite: &str,
) -> String {
    format!(
        "`{token}` is retired: a link or task close spells the `x`; write `{rewrite}`"
    )
}

/// Named-start E5: `x#…` close near miss. `close` is the typed close
/// operator (`x`, `2x`) so a sized prefix teaches `2x =bugs`.
pub(super) fn pomodoro_close_hash_error(close: &str, name: &str) -> String {
    if name.is_empty() {
        format!("`{close}` always closes the running Pomodoro; remove `#`")
    } else {
        let start = super::bare_name::named_start_token(name);
        format!(
            "`{close}` always closes the running Pomodoro; remove `#{name}`, or write `{close} {start}` to close it and then start that Pomodoro; `{start}` swaps it in without closing the running session"
        )
    }
}

/// `0x` / `00x`: a close size must be at least one block.
pub(super) fn pomodoro_close_size_zero_error(token: &str) -> String {
    format!(
        "`{token}` needs at least 1 block: write `1x` to close at 5 minutes, or `x0` to reset the session"
    )
}

/// Three or more digits before `x`, reserved even when leading zeros would
/// make the numeric value small.
pub(super) fn pomodoro_close_size_too_large_error(token: &str) -> String {
    format!(
        "`{token}` is too large: a close size is 1–99 five-minute blocks (`12x` is an hour)"
    )
}

/// Whole-item `=2x`: not a start, and not the retired `=x` rewrite.
pub(super) fn pomodoro_equals_sized_close_error(
    token: &str,
    close: &str,
    minutes: u32,
    digits: &str,
) -> String {
    format!(
        "`{token}` is not a start: write `{close}` to close at {minutes} minutes, or `={digits}#x` to start a Pomodoro named X"
    )
}

/// `2x=3`: a close size glued to a past record. `past` is the `x=…`
/// spelling, `past_minutes` describes that record when `E` is a count.
pub(super) fn pomodoro_sized_past_error(
    token: &str,
    past: &str,
    past_minutes: Option<u32>,
    close: &str,
    close_minutes: u32,
    start: &str,
) -> String {
    let past_clause = match past_minutes {
        Some(minutes) => format!("write `{past}` to record {minutes} minutes"),
        None => format!("write `{past}`"),
    };
    format!(
        "`{token}` mixes a close size with a past record: `x=` takes its size after `=`; {past_clause}, or `{close} {start}` to close at {close_minutes} minutes and then start"
    )
}

pub(super) const POMODORO_CLOSE_PROJECT_NOTE_ERROR: &str = "Pomodoro close suffix `=x` applies only to `@<route>:<block-id>` task captures, not project-note `@<route>^<block-id>@` forms";

pub(crate) const POMODORO_CLOSE_SCHEDULE_CONFLICT_ERROR: &str = "Pomodoro close suffix `=x` cannot be combined with `%s`; a scheduled task starts Blocked and cannot be worked in the closing session";

pub(crate) const POMODORO_CLOSE_PRIORITY_CONFLICT_ERROR: &str = "Pomodoro close suffix `=x` cannot be combined with `%p`; a scheduled task starts Blocked and cannot be worked in the closing session";

// ---------------------------------------------------------------------------
// `x[<N>][*<P>][!<M>][~<K>]` selection diagnostics
// ---------------------------------------------------------------------------

/// One shared source for every selection-list diagnostic, used by both the
/// execution and editor parsers so `bob capture` and `capture-parse` agree.
pub(super) fn close_selection_duplicate_error(
    number: u32,
    token: &str,
) -> String {
    format!("task {number} is listed twice in `{token}`")
}

pub(super) fn close_selection_overlap_error(
    number: u32,
    token: &str,
) -> String {
    format!(
        "task {number} cannot both stay in progress and complete in `{token}`"
    )
}

pub(super) fn close_selection_overlap_in_progress_drop_error(
    number: u32,
    token: &str,
) -> String {
    format!("task {number} cannot both stay in progress and drop in `{token}`")
}

pub(super) fn close_selection_overlap_complete_drop_error(
    number: u32,
    token: &str,
) -> String {
    format!("task {number} cannot both complete and drop in `{token}`")
}

pub(super) fn close_selection_overlap_in_progress_park_error(
    number: u32,
    token: &str,
) -> String {
    format!("task {number} cannot both stay in progress and park in `{token}`")
}

pub(super) fn close_selection_overlap_park_complete_error(
    number: u32,
    token: &str,
) -> String {
    format!("task {number} cannot both park and complete in `{token}`")
}

pub(super) fn close_selection_overlap_park_drop_error(
    number: u32,
    token: &str,
) -> String {
    format!("task {number} cannot both park and drop in `{token}`")
}

pub(super) fn close_selection_competing_wildcards_error(token: &str) -> String {
    format!(
        "`{token}` has competing park-all and complete-all groups; add task numbers to at least one group"
    )
}

pub(super) fn close_selection_zero_alone_error() -> String {
    "`0` means no task stays in progress; use it alone, as `x0`, `x0*2`, `x0!2`, or `x0~2`"
        .to_string()
}

pub(super) fn close_selection_starts_at_one_error() -> String {
    "task numbers start at 1".to_string()
}

pub(super) fn close_selection_expected_number_error() -> String {
    "expected a task number before `,`".to_string()
}

pub(super) fn close_selection_expected_number_after_error() -> String {
    "expected a task number after `,`".to_string()
}

pub(super) fn close_selection_one_bang_error() -> String {
    "use one `!` list: `x1!2,3`".to_string()
}

pub(super) fn close_selection_one_tilde_error() -> String {
    "use one `~` list: `x1~2,3`".to_string()
}

pub(super) fn close_selection_one_star_error() -> String {
    "use one `*` list: `x1*2,3`".to_string()
}

pub(super) fn close_selection_bad_list_error(token: &str) -> String {
    format!(
        "`{token}` is not a task list: write `x`, then comma-separated task numbers, then optionally `*` and the numbers to park, `!` and the numbers to complete, and `~` and the numbers to drop (for example `x1*2!3~4`)"
    )
}

pub(super) fn close_selection_too_large_error(number_text: &str) -> String {
    format!("task number {number_text} is too large")
}

/// Execution rejection for a dangling separator: `separator` is the `,`,
/// `!`, `~`, or `*` the user still has to follow with a task number.
pub(super) fn close_selection_incomplete_error(
    token: &str,
    separator: char,
) -> String {
    format!("`{token}` is incomplete: type a task number after `{separator}`")
}

// ---------------------------------------------------------------------------
// `x` Work Log bullet diagnostics (shared by `bob capture` and `capture-parse`)
// ---------------------------------------------------------------------------

/// A Work Log bullet whose first token is not a task number, in a
/// numbered bullet list. `example` is the `- <n> <text>` fix that echoes
/// the bullet's own text with the smallest loggable number.
pub(super) fn close_log_missing_number_error(example: &str) -> String {
    format!(
        "start each Work Log bullet with the number of the task it logs to; bullets are numbered all or none: `{example}`"
    )
}

/// A numbered bullet inside an unnumbered bullet list. `number` is the
/// bullet's own first token; `suggestion` is the `- <default> <body>`
/// fix that numbers every bullet.
pub(super) fn close_log_mixed_number_error(
    number: &str,
    suggestion: &str,
) -> String {
    format!(
        "Work Log bullets are numbered all or none, and the first one has no task number; to log text that starts with `{number}`, number every bullet: `{suggestion}`"
    )
}

/// Join task numbers the way close diagnostics do (`3 and 4`,
/// `1, 2 and 4`).
fn join_task_numbers(numbers: &[u32]) -> String {
    match numbers {
        [] => String::new(),
        [single] => single.to_string(),
        [first, second] => format!("{first} and {second}"),
        _ => {
            let (last, rest) = numbers.split_last().expect("non-empty");
            format!(
                "{} and {last}",
                rest.iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
}

/// Too many unnumbered bullets for the close's worked tasks, resolved
/// lexically. `raw` is the typed close token, `worked` the worked tasks
/// in ascending order, `bullets` the bullet count, and `suggestion` the
/// `- <n> <text>` fix for the first excess bullet.
pub(super) fn close_log_positional_too_many_error(
    raw: &str,
    worked: &[u32],
    bullets: usize,
    suggestion: &str,
) -> String {
    let tasks = if worked.len() == 1 {
        format!("1 task ({})", worked[0])
    } else {
        format!("{} tasks ({})", worked.len(), join_task_numbers(worked))
    };
    format!(
        "`{raw}` works {tasks} but has {bullets} unnumbered Work Log bullets; start each bullet with the number of the task it logs to: `{suggestion}`"
    )
}

/// Unnumbered bullets on a close that works no task (`x0`, `x0~2`).
/// `close_token` is the typed close token; `listed`/`completed` are the
/// `not_worked_suggestions(1, …)` pair.
pub(super) fn close_log_positional_none_error(
    close_token: &str,
    listed: &str,
    completed: &str,
) -> String {
    format!(
        "`{close_token}` works no task, so its Work Log bullets have none to log to; list one (`{listed}`) or complete one (`{completed}`)"
    )
}

/// A tail index that is not worked by this close. `list_suggestion` adds the
/// index to `<N>` (for example `x2,3`) and `complete_suggestion` adds it to
/// `!<M>` (for example `x2!3`).
pub(super) fn close_log_not_worked_error(
    index: u32,
    token: &str,
    list_suggestion: &str,
    complete_suggestion: &str,
) -> String {
    format!(
        "task {index} isn't worked by `{token}`; list it (`{list_suggestion}`) or complete it (`{complete_suggestion}`) to log to it"
    )
}

/// A tail index that is dropped by `~<K>`: `drop` renders the typed drop
/// list including the `~` (for example `~2`).
pub(super) fn close_log_dropped_error(index: u32, drop: &str) -> String {
    format!("task {index} is dropped by `{drop}`, so it can't take a Work Log entry")
}

/// A dangling bullet at execution: the bullet head (for example `- 1`).
pub(super) fn close_log_dangling_error(
    bullet_head: &str,
    index: u32,
) -> String {
    format!(
        "`{bullet_head}` is incomplete: type the Work Log text after task {index}"
    )
}

/// A dangling `- *` star bullet at execution.
pub(super) fn close_log_star_dangling_error() -> String {
    "`- *` is incomplete: type the Work Log text after `*`".to_string()
}

/// A star bullet whose remaining set is empty: every worked task already
/// has its own Work Log entry. `raw` is the typed close token and
/// `worked` the close's worked tasks in ascending order.
pub(super) fn close_log_star_covered_error(
    raw: &str,
    worked: &[u32],
) -> String {
    let tasks = if worked.len() == 1 {
        format!("1 task: {}", worked[0])
    } else {
        format!("{} tasks: {}", worked.len(), join_task_numbers(worked))
    };
    format!(
        "every task `{raw}` works ({tasks}) already has its own Work Log entry, so `- *` has no task left to log to; drop the `- *` bullet"
    )
}

/// A block link inside a Work Log bullet.
pub(super) fn close_log_block_link_error(link: &str) -> String {
    format!("a Work Log bullet can't contain the block link `{link}`; put task links alone on the `x=` parent line and Work Log text in child bullets")
}

/// Bullet text that starts with a code fence.
pub(super) fn close_log_fence_error() -> String {
    "a Work Log bullet can't start with a code fence".to_string()
}

/// A block link inside an inline Work Log entry.
pub(super) fn close_entry_block_link_error(link: &str) -> String {
    format!("a Work Log entry can't contain the block link `{link}`; put task links alone on the `x=` parent line and Work Log text in child bullets")
}

/// Inline entry text that starts with a code fence.
pub(super) fn close_entry_fence_error() -> String {
    "a Work Log entry can't start with a code fence".to_string()
}

/// An inline entry whose first token is a start or close token: the entry
/// must sit right after the close, with session operators trailing.
/// `fixed` is the corrected line (for example `x wired =`).
pub(super) fn close_inline_reorder_error(fixed: &str) -> String {
    format!(
        "write the Work Log entry right after `x`, then the session operators: `{fixed}`"
    )
}

/// An inline entry with a stray lone marker before it.
/// `marker` is the stray token (`-`), `fixed` is the corrected line.
pub(super) fn close_inline_stray_error(marker: &str, fixed: &str) -> String {
    format!("drop the stray `{marker}` before the Work Log entry: `{fixed}`")
}

/// The no-spaces hint for an inline entry: the spaceless join `nospace`
/// (for example `x!2`) lexes as a selection. `first` is the entry's first
/// token text; `escape` is the `put the task number first` suggestion, or
/// `None` when the entry holds no further text.
pub(super) fn close_inline_no_spaces_error(
    nospace: &str,
    first: &str,
    escape: Option<&str>,
) -> String {
    let base = format!(
        "write the task numbers right after `x`, with no spaces (`{nospace}`)"
    );
    match escape {
        Some(suggestion) => format!(
            "{base}; to log text that starts with `{first}`, put the task number first: `{suggestion}`"
        ),
        None => base,
    }
}

/// An inline entry on a close that works no task (`x0`, `x0~2`).
/// `close_token` is the typed close token; `listed`/`completed` are the
/// `not_worked_suggestions(1, …)` pair.
pub(super) fn close_inline_no_default_error(
    close_token: &str,
    listed: &str,
    completed: &str,
) -> String {
    format!(
        "`{close_token}` works no task, so the Work Log entry has none to log to; list one (`{listed}`) or complete one (`{completed}`)"
    )
}

/// An inline entry ending with a Task Link form. `link` is the typed link
/// token (for example `^bob:ready=`).
pub(super) fn close_inline_task_link_error(link: &str) -> String {
    format!(
        "a Work Log entry can't end with the Task Link `{link}`; capture it as its own item after a blank line"
    )
}

/// An inline entry plus child bullets. `bullet` is the resolved
/// `- <n> <text>` bullet for the inline entry.
pub(super) fn close_inline_mixing_error(bullet: &str) -> String {
    format!(
        "an inline Work Log entry can't be combined with Work Log bullets; for several entries, put this one on its own bullet too: `{bullet}`"
    )
}

/// A dangling inline star at execution: the close head (for example
/// `x *`) with no spacing hint.
pub(super) fn close_inline_star_dangling_error(head: &str) -> String {
    format!("`{head}` is incomplete: type the Work Log text after `*`")
}

/// A dangling inline number at execution: the close head (for example
/// `x 2`) plus the task index. A plain `x` close appends the `x2` spacing
/// hint.
pub(super) fn close_inline_dangling_error(
    head: &str,
    index: u32,
    plain_close: bool,
) -> String {
    let base = format!(
        "`{head}` is incomplete: type the Work Log text after task {index}"
    );
    if plain_close {
        format!(
            "{base}, or write `x{index}` (no space) to keep only task {index} in progress"
        )
    } else {
        base
    }
}

// ---------------------------------------------------------------------------
// `=[<X>][#name]~<K>` start-drop diagnostics
// ---------------------------------------------------------------------------

/// A second `~` in a start drop list points at the second tilde.
pub(super) fn start_drop_one_tilde_error() -> String {
    "use one `~` list: `=~2,3`".to_string()
}

/// A bad byte in a start drop list fails from that byte through the token end.
pub(super) fn start_drop_bad_list_error(token: &str) -> String {
    format!(
        "`{token}` is not a drop list: write `~`, then comma-separated task numbers (for example `=~2,3`)"
    )
}

/// `!` never belongs on a start: it completes links when closing.
pub(super) fn start_drop_bang_error() -> String {
    "a start can only drop Task Links; `!` completes them when you close (`x!3`)".to_string()
}

/// A `#name` typed after the drop list belongs before it. `suggestion` keeps
/// the typed `<X>` (for example `=3#deep-work~2`).
pub(super) fn start_drop_hash_error(suggestion: &str, token: &str) -> String {
    format!(
        "write the drop list after the name: `{suggestion}` instead of `{token}`"
    )
}

/// A spaceless join that lexes as a start drop list gets this hint instead
/// of the shape error.
pub(super) fn start_drop_no_spaces_error() -> String {
    "write the task numbers right after `~`, with no spaces (for example `=~2,3`)".to_string()
}

/// The keep list typed both ways: leading `<N>` plus `@<N>`.
pub(super) fn close_selection_keep_twice_error(token: &str) -> String {
    format!(
        "`{token}` lists the in-progress tasks twice; type them once, right after `x` or after `@` (for example `x2,3` or `x@2,3`)"
    )
}

/// A second `@` in a close selection points at the second `@`.
pub(super) fn close_selection_one_at_error() -> String {
    "use one `@` list: `x!1@2,3`".to_string()
}

/// An empty `@` group directly before another marker.
pub(super) fn close_selection_expected_number_after_at_error() -> String {
    "expected a task number after `@`".to_string()
}

/// Both timings typed around a name. Suggestions use the final glued
/// spelling: `#` only when the name cannot be written bare, and trailing
/// timing in front of `#` for those names.
pub(super) fn start_timing_twice_error(
    token: &str,
    leading: &str,
    trailing: &str,
    name: &str,
) -> String {
    let drop_suffix = "";
    start_timing_twice_error_with_drop(
        token,
        leading,
        trailing,
        name,
        drop_suffix,
    )
}

pub(super) fn start_timing_twice_error_with_drop(
    token: &str,
    leading: &str,
    trailing: &str,
    name: &str,
    drop_suffix: &str,
) -> String {
    let keep_leading = format!(
        "{}{drop_suffix}",
        super::bare_name::glued_named_start(leading, name, "")
    );
    let keep_trailing = if trailing.is_empty() {
        format!("={}{drop_suffix}", start_name_spelling(name))
    } else if can_spell_bare(name) {
        format!("={name}{trailing}{drop_suffix}")
    } else {
        format!("={trailing}#{name}{drop_suffix}")
    };
    format!(
        "`{token}` gives the timing twice; keep one: `{keep_leading}` or `{keep_trailing}`"
    )
}

/// Both timings typed on an unnamed drop start.
pub(super) fn start_timing_twice_unnamed_error(
    token: &str,
    sigil: &str,
    effective: &str,
    drop_text: &str,
) -> String {
    let drop_suffix = if drop_text.is_empty() {
        String::new()
    } else {
        format!("~{drop_text}")
    };
    format!("`{token}` gives the timing twice; write `{sigil}{effective}{drop_suffix}`")
}

/// A spaceless join that lexes as a start timing gets this hint instead of
/// the shape error.
pub(super) fn start_timing_no_spaces_error(suggestion: &str) -> String {
    format!(
        "write the timing right after the name, with no space: `{suggestion}`"
    )
}

// ---------------------------------------------------------------------------
// Editor-facing parse
// ---------------------------------------------------------------------------
