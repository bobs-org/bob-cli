//! Line resolution and error constructors.

use super::draft::*;
use super::markers::*;
use super::model::*;
use super::tokens::*;

/// One physical line's resolved item-wide markers and (when a route was
/// recognized on this line) its route/mode token. `body` is the line's
/// remaining text after every recognized marker is removed; it is empty
/// exactly when the line held no non-marker tokens.
pub(super) struct LineOutcome<'a> {
    pub(super) body: String,
    pub(super) markers: TerminalMarkers,
    pub(super) route: Option<LineRoute>,
    pub(super) declarations: Vec<Token<'a>>,
}

pub(super) struct LineRoute {
    pub(super) token: RouteToken,
    pub(super) marker_text: String,
}

/// Resolve one physical line's whitespace tokens exactly like the original
/// single-line grammar resolved the whole draft. `leading` allows a
/// first-token route to win and is only ever set for the parent line, which
/// is the only line that preserves the established leading-route form.
/// `detect_route` is false whenever `--route`/`--section` already fixed the
/// route, in which case every `@...`-shaped token stays literal on every
/// line, exactly like the single-line forced-route path did.
pub(super) fn resolve_line<'a>(
    tokens: Vec<Token<'a>>,
    leading: bool,
    detect_route: bool,
) -> Result<LineOutcome<'a>, String> {
    resolve_line_with(tokens, leading, detect_route, None)
}

pub(super) fn resolve_line_with<'a>(
    tokens: Vec<Token<'a>>,
    leading: bool,
    detect_route: bool,
    priority_level_count: Option<u32>,
) -> Result<LineOutcome<'a>, String> {
    resolve_line_inner(tokens, leading, detect_route, priority_level_count)
}

fn resolve_line_inner<'a>(
    mut tokens: Vec<Token<'a>>,
    leading: bool,
    detect_route: bool,
    priority_level_count: Option<u32>,
) -> Result<LineOutcome<'a>, String> {
    let declarations = take_global_declarations(&mut tokens);
    let (markers, _) =
        extract_terminal_markers_with(&mut tokens, priority_level_count);
    if let Some(retired) = markers.retired.first() {
        return Err(retired_marker_error(retired));
    }
    if tokens.is_empty() {
        return Ok(LineOutcome {
            body: String::new(),
            markers,
            route: None,
            declarations,
        });
    }

    let token_texts = tokens.iter().map(|token| token.text).collect::<Vec<_>>();

    if !detect_route {
        return Ok(LineOutcome {
            body: join_parse_tokens(&tokens, &markers.priority_escapes),
            markers,
            route: None,
            declarations,
        });
    }

    // A remaining solo `^route:id` (leading or trailing after relationship
    // modifiers leave) is the same Pomodoro-link owner as `@route:id`.
    if leading
        && tokens.len() == 1
        && let Ok((route, parts)) = parse_caret_link_token(tokens[0].text)
    {
        return Ok(LineOutcome {
            body: String::new(),
            markers,
            route: Some(LineRoute {
                token: RouteToken {
                    route: Some(route),
                    kind: CaptureKind::Pomodoro {
                        block_id: parts.block_id,
                        pomodoro_name: parts.pomodoro_name,
                        pomodoro_name_is_literal: parts
                            .pomodoro_name_is_literal,
                        start: parts.start,
                        close: parts.close,
                    },
                },
                marker_text: tokens[0].text.to_string(),
            }),
            declarations,
        });
    }

    // Leading route wins: when the first token is a route token followed by
    // body text, route by it and do not inspect later route-looking tokens.
    if leading && let Some(token) = parse_terminal_route_token(tokens[0].text)?
    {
        let rest = &tokens[1..];
        if rest.is_empty() {
            if matches!(token.kind, CaptureKind::Task) {
                // A bare `@foo` with no body stays literal task text.
            } else if matches!(
                token.kind,
                CaptureKind::SubBullet {
                    target: SubBulletTarget::BlockId(_),
                    ..
                } | CaptureKind::TaskToggle { .. }
                    | CaptureKind::Pomodoro { .. }
            ) {
                // A bare `@route+block-id[#<type>]`, `@route+block-id!`, or
                // `@route:block-id[#pomodoro][=<X>]` routes with an empty
                // body; `parse_capture_item` decides whether the finished
                // item qualifies as a task-toggle or Pomodoro-link operation
                // once children and other item-wide markers are known.
                return Ok(LineOutcome {
                    body: String::new(),
                    markers,
                    route: Some(LineRoute {
                        token,
                        marker_text: tokens[0].text.to_string(),
                    }),
                    declarations,
                });
            } else {
                return Err(missing_text_error());
            }
        } else {
            return Ok(LineOutcome {
                body: join_parse_tokens(rest, &markers.priority_escapes),
                markers,
                route: Some(LineRoute {
                    token,
                    marker_text: tokens[0].text.to_string(),
                }),
                declarations,
            });
        }
    }

    validate_special_terminal_markers_line(&token_texts, leading)?;

    // Otherwise a trailing route token routes the body that precedes it.
    if let Some((last, rest)) = tokens.split_last()
        && !rest.is_empty()
        && let Some(token) = parse_terminal_route_token(last.text)?
    {
        return Ok(LineOutcome {
            body: join_parse_tokens(rest, &markers.priority_escapes),
            markers,
            route: Some(LineRoute {
                token,
                marker_text: last.text.to_string(),
            }),
            declarations,
        });
    }

    Ok(LineOutcome {
        body: join_parse_tokens(&tokens, &markers.priority_escapes),
        markers,
        route: None,
        declarations,
    })
}

pub(super) fn join_parse_tokens<T: ParseToken>(
    tokens: &[T],
    priority_escapes: &[(usize, usize)],
) -> String {
    tokens
        .iter()
        .map(|token| {
            unescape_priority_text(token.text(), token.span(), priority_escapes)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Accumulate the four item-wide marker slots (route/mode, schedule,
/// priority, clipboard) across every physical line. Each slot may be set by
/// at most one line; a second line that resolves the same slot is ambiguous.
#[derive(Default)]
pub(super) struct AggregateMarkers {
    pub(super) clip: Option<ClipRequest>,
    pub(super) scheduled_offset: Option<u64>,
    pub(super) priority_level: Option<u64>,
    pub(super) snooze: Option<super::snooze::SnoozeIntent>,
    pub(super) fresh: Option<super::model::FreshIntent>,
    pub(super) task_tags: Vec<super::model::TaskTagIntent>,
    pub(super) route: Option<LineRoute>,
}

impl AggregateMarkers {
    pub(super) fn absorb(
        &mut self,
        markers: TerminalMarkers,
        route: Option<LineRoute>,
    ) -> Result<(), String> {
        if let Some(clip) = markers.clip {
            if self.clip.is_some() {
                return Err(duplicate_marker_error("directive (%c)"));
            }
            self.clip = Some(clip);
        }
        if let Some(offset) = markers.scheduled_offset {
            if self.scheduled_offset.is_some() {
                return Err(duplicate_marker_error("directive (%s)"));
            }
            self.scheduled_offset = Some(offset);
        }
        if let Some(level) = markers.priority_level {
            if self.priority_level.is_some() {
                return Err(duplicate_marker_error("directive (%p)"));
            }
            self.priority_level = Some(level);
        }
        if let Some(snooze) = markers.snooze {
            if self.snooze.is_some() {
                return Err(duplicate_marker_error(
                    super::snooze::SNOOZE_MARKER_LABEL,
                ));
            }
            self.snooze = Some(snooze);
        }
        if let Some(fresh) = markers.fresh {
            if self.fresh.is_some() {
                return Err(duplicate_marker_error("directive (%f)"));
            }
            self.fresh = Some(fresh);
        }
        absorb_task_tags(&mut self.task_tags, &markers.task_tags)?;
        if let Some(route) = route {
            if self.route.is_some() {
                return Err(duplicate_marker_error(
                    "route/mode marker (@route or #)",
                ));
            }
            self.route = Some(route);
        }
        Ok(())
    }
}

/// Absorb one line's task-tag intents into the item's. Each tag may come
/// from one line only; a repeat refuses with its directive's duplicate
/// label, in typed order.
pub(super) fn absorb_task_tags(
    destination: &mut Vec<super::model::TaskTagIntent>,
    tags: &[super::model::TaskTagIntent],
) -> Result<(), String> {
    for intent in tags {
        if destination.iter().any(|seen| seen.name == intent.name) {
            return Err(duplicate_marker_error(
                &super::directive::task_tag_duplicate_label(&intent.token()),
            ));
        }
    }
    destination.extend(tags.iter().cloned());
    Ok(())
}

pub(super) fn duplicate_marker_error(kind: &str) -> String {
    format!(
        "a {kind} may appear on only one line of the capture; found a \
second one"
    )
}

pub(super) fn invalid_child_line_error(line_number: usize) -> String {
    format!(
        "capture line {line_number} must be a column-zero bullet or a \
two-space nested bullet using \"-\", \"*\", or \"+\" followed by a space or \
tab, or be left blank"
    )
}

/// The end of [`malformed_child_line_error`], which
/// `req_bullets::code_for_message` recognizes.
const MALFORMED_CHILD_LINE_TAIL: &str = "must be a bullet using \"-\", \"*\", \
or \"+\" followed by a space or tab, indented two spaces per level, or be left \
blank";

/// The end of [`skipped_level_error`], which
/// `req_bullets::code_for_message` recognizes.
const SKIPPED_LEVEL_TAIL: &str =
    "skips a level; indent it at most two spaces past the bullet above it";

/// A continuation line that is no bullet at any level, under a host whose
/// bullets nest freely. [`invalid_child_line_error`] is the sentence of the
/// hosts that stop at two levels.
pub(super) fn malformed_child_line_error(line_number: usize) -> String {
    format!("capture line {line_number} {MALFORMED_CHILD_LINE_TAIL}")
}

/// A bullet more than one level below the bullet above it.
pub(super) fn skipped_level_error(line_number: usize) -> String {
    format!("capture line {line_number} {SKIPPED_LEVEL_TAIL}")
}

/// Whether `message` is one of the two free-nesting `invalid_child_line`
/// sentences, possibly behind an item prefix.
pub(super) fn is_free_nesting_child_line_error(message: &str) -> bool {
    message.ends_with(SKIPPED_LEVEL_TAIL)
        || message.ends_with(MALFORMED_CHILD_LINE_TAIL)
}

pub(super) fn empty_child_after_markers_error(line_number: usize) -> String {
    format!(
        "capture line {line_number} has no text left after its capture \
markers were removed"
    )
}

pub(super) fn orphaned_nested_bullet_error(line_number: usize) -> String {
    format!(
        "capture line {line_number} is a nested bullet but has no preceding \
first-level authored bullet to attach to"
    )
}

pub(crate) fn missing_text_error() -> String {
    "task text is required; pass TEXT or pipe it on stdin".to_string()
}

pub(super) fn missing_capture_item_error() -> String {
    MISSING_CAPTURE_ITEM_ERROR.to_string()
}

/// `@@nb#…` / `@@nb^…` / `@@nb+…`: `@@` names only the draft-wide route.
pub(super) fn invalid_global_destination_place_error(token: &str) -> String {
    let rest = token.strip_prefix("@@").unwrap_or(token);
    let route: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
        .collect();
    let route = if route.is_empty() {
        "nb".to_string()
    } else {
        route.to_ascii_lowercase()
    };
    format!(
        "`@@` declares a draft-wide route and takes no place; put it on the item: `@{route}#sec`"
    )
}

pub(crate) fn notebook_holds_no_tasks_error(
    route: &str,
    owner: Option<&str>,
) -> String {
    match owner {
        Some(owner) => format!(
            "{route}.md is a notebook and holds no tasks — use its owner @{owner}"
        ),
        None => format!(
            "{route}.md is a notebook and holds no tasks — choose an area or project and run `bob notebooks check`"
        ),
    }
}

pub(crate) fn album_holds_no_tasks_error(
    stem: &str,
    noun: &str,
    owner: Option<&str>,
) -> String {
    match owner.filter(|owner| !is_vault_root_route(owner)) {
        Some(owner) => format!(
            "{stem}.md is an album and holds no tasks — @{stem}/ adds a {noun}; tasks go to @{owner}"
        ),
        None => format!(
            "{stem}.md is an album and holds no tasks — @{stem}/ adds a {noun}; choose an area or project for tasks"
        ),
    }
}

pub(crate) fn bank_holds_no_tasks_error() -> String {
    "bank.md is the bank hub and holds no tasks — capture money tasks with @cash"
        .to_owned()
}

/// The vault-root bank hub route (`bank.md`), whatever its frontmatter says.
/// Bank identity is path-canonical, never type-based.
pub(crate) fn is_bank_hub_route(route: &str) -> bool {
    route.eq_ignore_ascii_case("bank")
}

pub(crate) fn root_holds_no_tasks_error() -> String {
    format!(
        "{} is the vault root and holds no tasks — capture to an area, a project, or @mac_inbox",
        crate::native::vault_root::path(),
    )
}

pub(crate) fn prose_holds_no_tasks_error(route: &str) -> String {
    format!(
        "{route}.md is a prose note and holds no tasks — capture a section bullet with @{route}#section <text>"
    )
}

/// The configured vault-root route, whatever its file's frontmatter says
/// and whether or not the file exists. Root identity is path-canonical,
/// never type-based, so it can never fall through to a nested namesake.
pub(crate) fn is_vault_root_route(route: &str) -> bool {
    crate::native::vault_root::is_vault_root_route(route)
}

pub(super) fn notebook_marker_unsupported_error(
    marker: &str,
    route: &str,
    owner: Option<&str>,
) -> String {
    match owner {
        Some(owner) => format!(
            "notebook notes do not take `{marker}`; capture the note on @{route} and use its owner @{owner} for tasks"
        ),
        None => format!(
            "notebook notes do not take `{marker}`; capture the note on @{route} and choose an area or project for tasks"
        ),
    }
}

pub(super) fn notebook_project_seal_error(
    route: &str,
    block_id: &str,
) -> String {
    format!(
        "`@{route}^{block_id}@` creates a child notebook; add `%n` to create it, or drop the trailing `@` to name a note"
    )
}

pub(super) fn notebook_used_before_created_error(
    route: &str,
    marker_text: &str,
) -> String {
    format!(
        "`{route}.md` is created later in this draft; move `{marker_text}` above this item"
    )
}

pub(super) fn notebook_create_marker_unsupported_error(marker: &str) -> String {
    format!("notebook creation does not take `{marker}`")
}

pub(super) fn notebook_create_task_id_error() -> String {
    "notebook creation does not take task-ID bullets; drop ` :id`".to_string()
}

pub(super) fn notebook_create_move_error() -> String {
    "notebook creation does not take move bullets; drop `- ^id`, `- :id`, or `- ^^`"
        .to_string()
}

pub(super) fn notebook_no_drawers_error(route: &str) -> String {
    format!("notebook notes have no drawers; drop `#drawer` on @{route}")
}

pub(super) fn pomodoro_note_route_conflict_error() -> String {
    "`%n` cannot be combined with an @route marker".to_string()
}

pub(super) fn pomodoro_note_forced_route_conflict_error() -> String {
    "`%n` cannot be combined with --route".to_string()
}

pub(super) fn pomodoro_note_schedule_conflict_error() -> String {
    "`%n` cannot be combined with '%s'".to_string()
}

pub(super) fn pomodoro_note_priority_conflict_error() -> String {
    "`%n` cannot be combined with '%p'".to_string()
}

pub(crate) fn normalize_task_text(raw_text: &str) -> String {
    raw_text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Canonical whitespace-free selector slug for drawer and Pomodoro-name
/// third components: trim, collapse internal whitespace to one space,
/// ASCII-lowercase, then replace each remaining space with `-`.
pub(crate) fn selector_slug(text: &str) -> String {
    let mut result = String::new();
    for word in text.split_whitespace() {
        if !result.is_empty() {
            result.push('-');
        }
        result.push_str(&word.to_ascii_lowercase());
    }
    result
}
