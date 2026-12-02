//! Shared `x` Work Log bullet lexer for Pomodoro closes.
//!
//! Both the execution parser (`bob capture`) and the editor parser
//! (`capture-parse`, completion, rewrite) lex a close's child bullet lines
//! through the shared close-log lexer, so a mistyped entry reports the same
//! message and byte range everywhere. Diagnostic text lives in [`markers`];
//! this module only decides which diagnostic applies and where it points.
//!
//! A whole-item close (`x` plus an optional selection, alone on its
//! parent line) takes Work Log bullets as its child lines, using exactly the
//! authored-bullet line rules. A first-level bullet is numbered when its
//! first whitespace-separated token is all ASCII digits; a leading number is
//! always the task number, so `- 2 bugs fixed` names task 2 and text that
//! starts with a number must number every bullet. A first-level bullet whose
//! first whitespace-separated body token is exactly `*` is a star bullet:
//! `- * <text>` logs the same entry to every worked task no other entry in
//! this close logs to. Every other first-level bullet is unnumbered and its
//! whole body is entry text. Star bullets are numbered all or none-neutral:
//! they never fix the list's kind. The first non-star first-level bullet
//! (placeholder rows skipped) fixes the list's kind, a later non-star bullet
//! of the other kind fails, and dangling bullets (`- 1`, `- *`) only occur
//! as numbered or star heads.
//!
//! Unnumbered bullets log in order to the close's worked tasks `W`: without
//! wildcard intent, any numbered list makes the close explicit and uses the
//! lexical `sorted(<N> ∪ *<P> ∪ !<M>)`; otherwise positions stay `None` for
//! `bob capture` to resolve against the running session. Wildcard positions
//! always wait for that staged lineup. The assignment rule
//! ([`assign_log_positions`]) is: no worked task is an error, one worked
//! task takes every bullet, otherwise bullet `i` logs to `W[i]`, and more
//! bullets than worked tasks is an error.
//!
//! A two-space nested bullet is a detail of the nearest preceding entry,
//! numbered or not, and its text is entirely literal. Loggability of
//! numbered bullets is purely lexical: in explicit mode only the numbers
//! in `<N>`, `*<P>`, or `!<M>` start entries; otherwise every number `>= 1`
//! starts one except those in `~<K>`. Every backslash is literal.

use super::close_selection::*;
use super::draft::*;
use super::item::{is_session_chain_token, session_equals_token};
use super::line::*;
use super::markers::*;
use super::model::*;
use super::tokens::{parse_caret_link_token, parse_pomodoro_route_token};
use crate::native::capture_pomodoro_close::wikilink_tokens;

/// Source ranges for one route and block ID inside an `x=` task-link tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PastTaskLinkSpan {
    pub(crate) route: (usize, usize),
    pub(crate) block_id: (usize, usize),
    pub(crate) active: bool,
}

/// One lexed all-link `x=` parent tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PastTaskLinkTail {
    /// Complete task links, in typed order.
    pub(crate) links: Vec<PomodoroPastTaskLink>,
    /// Source ranges of `links`, index for index.
    pub(crate) spans: Vec<PastTaskLinkSpan>,
    /// `:query` task-picker tokens still being typed, with absolute ranges.
    /// The editor reports them as incomplete; execution refuses them.
    pub(crate) queries: Vec<PastTaskLinkQuery>,
}

/// One unresolved `:query` token inside an `x=` task-link tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PastTaskLinkQuery {
    pub(crate) text: String,
    pub(crate) range: (usize, usize),
}

impl PastTaskLinkQuery {
    /// The commit refusal for a picker query that never became a link.
    pub(crate) fn error(&self) -> String {
        let query = self.text.strip_prefix(':').unwrap_or_default();
        if parse_caret_link_token(&format!("^{query}")).is_ok() {
            task_link_picker_at_error(&self.text, query)
        } else {
            task_link_picker_error(&self.text)
        }
    }
}

/// True for a token that may appear in an all-link `x=` tail: an
/// `@route:block-id` or `^route:block-id` link, or a `:query` picker token.
pub(crate) fn is_past_task_link_tail_token(text: &str) -> bool {
    text.starts_with('@') || text.starts_with('^') || text.starts_with(':')
}

/// Parse the additive all-link parent tail shared by execution and editor
/// parsing. Mixed prose is left to the established inline Work Log lexer.
/// A `:query` token is the task picker for the next link: it keeps the tail
/// a link tail, so completion can offer tasks and execution can refuse it.
pub(crate) fn lex_past_task_link_tail(
    tokens: &[Token<'_>],
) -> Result<Option<PastTaskLinkTail>, String> {
    if tokens.is_empty()
        || !tokens
            .iter()
            .all(|token| is_past_task_link_tail_token(token.text))
    {
        return Ok(None);
    }

    let mut links = Vec::with_capacity(tokens.len());
    let mut spans = Vec::with_capacity(tokens.len());
    let mut queries = Vec::new();
    for token in tokens {
        if token.text.starts_with(':') {
            queries.push(PastTaskLinkQuery {
                text: token.text.to_string(),
                range: (token.start, token.end),
            });
            continue;
        }
        let (route, block_id, active, has_extra) = if token
            .text
            .starts_with('^')
        {
            let (route, parts) = parse_caret_link_token(token.text)?;
            (
                route,
                parts.block_id,
                true,
                parts.pomodoro_name.is_some()
                    || parts.start.is_some()
                    || parts.close.is_some(),
            )
        } else {
            if token.text.starts_with("@!") {
                return Err(past_task_link_tail_error(token.text));
            }
            let parsed = parse_pomodoro_route_token(token.text)?;
            let Some(route) = parsed.route else {
                return Err(past_task_link_tail_error(token.text));
            };
            let CaptureKind::Pomodoro {
                block_id,
                pomodoro_name,
                start,
                close,
                ..
            } = parsed.kind
            else {
                return Err(past_task_link_tail_error(token.text));
            };
            (
                route,
                block_id,
                false,
                pomodoro_name.is_some() || start.is_some() || close.is_some(),
            )
        };
        if has_extra {
            return Err(past_task_link_tail_error(token.text));
        }
        let route_start = token.start + 1;
        let route_end = route_start + route.len();
        let id_start = route_end + 1;
        links.push(PomodoroPastTaskLink {
            route,
            block_id: block_id.clone(),
            active,
        });
        spans.push(PastTaskLinkSpan {
            route: (route_start, route_end),
            block_id: (id_start, id_start + block_id.len()),
            active,
        });
    }
    Ok(Some(PastTaskLinkTail {
        links,
        spans,
        queries,
    }))
}

fn past_task_link_tail_error(token: &str) -> String {
    format!(
        "`{token}` is not a bare task link; use only `@route:block-id` or `^route:block-id` after an `x=` recording (put session selection on `x=`)"
    )
}

/// One lexed Work Log entry: the numbered Task Link plus its literal text,
/// its nested detail lines, and the absolute byte ranges of the index token,
/// the entry text (first text token start through last text token end), and
/// each detail (first token start through last token end). Unnumbered
/// bullets report `index: None` (positional, resolved at execution when the
/// close names no selection) and `index_range: None` (no index span). Star
/// bullets report `all: true`, `index: None`, and `index_range` over the
/// `*` token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CloseLogEntryLex {
    pub(crate) index: Option<u32>,
    pub(crate) text: String,
    pub(crate) details: Vec<String>,
    pub(crate) index_range: Option<(usize, usize)>,
    pub(crate) text_range: (usize, usize),
    pub(crate) detail_ranges: Vec<(usize, usize)>,
    pub(crate) all: bool,
    pub(crate) clip: Option<ClipRequest>,
    pub(crate) source: Option<ClipSourceIdentity>,
    pub(crate) slot: bool,
    pub(crate) detail_clips: Vec<CloseLogDetailClip>,
}

/// One dangling Work Log bullet: a first-level bullet whose body is only a
/// task number, or a star head (`- *`) with `index: None`. The editor
/// reports it as an editing state; execution rejects it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CloseLogDanglingBullet {
    pub(crate) index: Option<u32>,
    pub(crate) index_range: (usize, usize),
}

/// A fully lexed bullet list: every complete entry in typed order plus every
/// dangling bullet in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CloseLogLexed {
    pub(crate) entries: Vec<CloseLogEntryLex>,
    pub(crate) dangling: Vec<CloseLogDanglingBullet>,
}

/// One lexical failure with its absolute byte range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CloseLogError {
    pub(crate) message: String,
    pub(crate) range: (usize, usize),
}

/// `true` when `index` can start a Work Log entry under these lists.
/// Without wildcard intent, any numbered list makes the close explicit:
/// only `<N>`, `*<P>`, and `!<M>` start entries. Otherwise every number
/// starts one except those in `~<K>`. Wildcard loggability is deferred to
/// the lineup.
fn is_loggable(
    index: u32,
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
    park_all: bool,
    complete_all: bool,
) -> bool {
    if park_all || complete_all {
        return !drop.contains(&index);
    }
    if close_selection_is_explicit(
        in_progress.is_some(),
        !park.is_empty(),
        !complete.is_empty(),
        !drop.is_empty(),
    ) {
        in_progress.is_some_and(|list| list.contains(&index))
            || park.contains(&index)
            || complete.contains(&index)
    } else {
        !drop.contains(&index)
    }
}

/// The default task number for an inline Work Log entry: the first task the
/// close works. In explicit mode, the smallest of `<N>` union `*<P>` union
/// `!<M>`; otherwise the smallest `n`
/// at or above 1 not in `~<K>`. `None` when the close works no task (for
/// example `x0`, `x0~2`). Whenever task 1 can take an entry, the default
/// is 1; in every case where a default of 1 would always fail, the default
/// moves to the first task that can. Wildcard-aware callers use
/// [`default_log_index_with_all`] and wait for the staged session lineup.
pub(crate) fn default_log_index(
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
) -> Option<u32> {
    if close_selection_is_explicit(
        in_progress.is_some(),
        !park.is_empty(),
        !complete.is_empty(),
        !drop.is_empty(),
    ) {
        in_progress
            .iter()
            .flat_map(|list| list.iter())
            .chain(park.iter())
            .chain(complete.iter())
            .min()
            .copied()
    } else {
        let mut candidate = 1u32;
        loop {
            if !drop.contains(&candidate) {
                return Some(candidate);
            }
            candidate = candidate.checked_add(1)?;
        }
    }
}

/// Wildcards need the runtime lineup to identify their first worked task.
pub(crate) fn default_log_index_with_all(
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
    park_all: bool,
    complete_all: bool,
) -> Option<u32> {
    if park_all || complete_all {
        None
    } else {
        default_log_index(in_progress, park, complete, drop)
    }
}

/// Build the `list it` and `complete it` suggestions for a not-worked index.
pub(crate) fn not_worked_suggestions(
    index: u32,
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
) -> (String, String) {
    let drop_suffix = if drop.is_empty() {
        String::new()
    } else {
        format!(
            "~{}",
            drop.iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let complete_suffix = |list: &[u32]| {
        if list.is_empty() {
            String::new()
        } else {
            format!(
                "!{}",
                list.iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
    };
    let park_suffix = |list: &[u32]| {
        if list.is_empty() {
            String::new()
        } else {
            format!(
                "*{}",
                list.iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
    };
    match in_progress {
        Some(list) if list.is_empty() => {
            let mut with_complete: Vec<u32> = complete.to_vec();
            if !with_complete.contains(&index) {
                with_complete.push(index);
                with_complete.sort_unstable();
            }
            // With a zero-selection close, "list it" parks when a park selection exists,
            // otherwise it continues as `<N>`.
            if park.is_empty() {
                (
                    format!(
                        "x{index}{}{}",
                        park_suffix(park),
                        complete_suffix(complete)
                    ),
                    format!(
                        "x0{}{}{}",
                        park_suffix(park),
                        drop_suffix,
                        complete_suffix(&with_complete)
                    ),
                )
            } else {
                let mut parked: Vec<u32> = park.to_vec();
                if !parked.contains(&index) {
                    parked.push(index);
                    parked.sort_unstable();
                }
                (
                    format!(
                        "x0{}{}{}",
                        park_suffix(&parked),
                        drop_suffix,
                        complete_suffix(complete)
                    ),
                    format!(
                        "x0{}{}{}",
                        park_suffix(park),
                        drop_suffix,
                        complete_suffix(&with_complete)
                    ),
                )
            }
        }
        Some(list) => {
            let mut listed: Vec<u32> = list.to_vec();
            if !listed.contains(&index) {
                listed.push(index);
                listed.sort_unstable();
            }
            let listed_text = listed
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let mut completed: Vec<u32> = complete.to_vec();
            if !completed.contains(&index) {
                completed.push(index);
                completed.sort_unstable();
            }
            (
                format!(
                    "x{listed_text}{}{}{drop_suffix}",
                    park_suffix(park),
                    complete_suffix(complete)
                ),
                format!(
                    "x{listed_text}{}{}{drop_suffix}",
                    park_suffix(park),
                    complete_suffix(&completed)
                ),
            )
        }
        None if !park.is_empty() => {
            let mut parked: Vec<u32> = park.to_vec();
            if !parked.contains(&index) {
                parked.push(index);
                parked.sort_unstable();
            }
            let mut completed: Vec<u32> = complete.to_vec();
            if !completed.contains(&index) {
                completed.push(index);
                completed.sort_unstable();
            }
            (
                format!(
                    "x{}{}{drop_suffix}",
                    park_suffix(&parked),
                    complete_suffix(complete)
                ),
                format!(
                    "x{}{}{drop_suffix}",
                    park_suffix(park),
                    complete_suffix(&completed)
                ),
            )
        }
        None => {
            let mut completed: Vec<u32> = complete.to_vec();
            if !completed.contains(&index) {
                completed.push(index);
            }
            completed.sort_unstable();
            (
                format!("x{index}{}{drop_suffix}", complete_suffix(complete)),
                format!(
                    "x!{}{drop_suffix}",
                    completed
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                ),
            )
        }
    }
}

/// Failure to assign unnumbered Work Log bullets to worked tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PositionalLogError {
    /// The close works no task, so no bullet has one to log to.
    NoWorkedTask,
    /// More bullets than worked tasks: `worked` is the worked-task count.
    TooManyBullets { worked: usize },
}

/// Assign `count` unnumbered Work Log bullets in typed order to `worked`
/// (ascending task numbers). One worked task takes every bullet; otherwise
/// bullet `i` logs to `worked[i]`, so a single bullet logs to the first
/// worked task. Shared by the lexer (lexical `worked`) and the runtime
/// (session `worked`).
pub(crate) fn assign_log_positions(
    worked: &[u32],
    count: usize,
) -> Result<Vec<u32>, PositionalLogError> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if worked.is_empty() {
        return Err(PositionalLogError::NoWorkedTask);
    }
    if worked.len() == 1 {
        return Ok(vec![worked[0]; count]);
    }
    if count <= worked.len() {
        return Ok(worked[..count].to_vec());
    }
    Err(PositionalLogError::TooManyBullets {
        worked: worked.len(),
    })
}

/// The close's lexical worked tasks `W = sorted(<N> ∪ *<P> ∪ !<M>)` when a
/// non-wildcard selection is active (any numbered list or an empty `x0`);
/// `None` otherwise, including wildcard intent, when positions resolve
/// against the staged running session at execution.
pub(crate) fn lexical_worked_tasks(
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
) -> Option<Vec<u32>> {
    if !close_selection_is_explicit(
        in_progress.is_some(),
        !park.is_empty(),
        !complete.is_empty(),
        !drop.is_empty(),
    ) {
        return None;
    }
    let mut worked: Vec<u32> = in_progress
        .iter()
        .flat_map(|list| list.iter())
        .chain(park.iter())
        .chain(complete.iter())
        .copied()
        .collect();
    worked.sort_unstable();
    worked.dedup();
    Some(worked)
}

pub(crate) fn lexical_worked_tasks_with_all(
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
    park_all: bool,
    complete_all: bool,
) -> Option<Vec<u32>> {
    if park_all || complete_all {
        return None;
    }
    lexical_worked_tasks(in_progress, park, complete, drop)
}

/// `true` when the bullet's first token is all ASCII digits, making it a
/// numbered bullet whose leading number is always a task number (`0`,
/// `007`, and overflow still report the index errors).
fn is_numbered_bullet_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// `true` when the bullet's first whitespace-separated body token is
/// exactly `*`, making it a star bullet (`- * <text>`). Glued forms such
/// as `*foo`, `*bold*`, and `**x**` stay ordinary unnumbered text.
fn is_star_bullet_token(text: &str) -> bool {
    text == "*"
}

/// `true` when the close item's first first-level child bullet is
/// unnumbered. Placeholder rows and star bullets (complete or dangling)
/// are skipped; anything else (no children, an invalid line, a
/// nested-first list, a list of only stars) reports `false`. The
/// inline-mixing suggestion uses it to avoid proposing a numbered bullet
/// that would itself fail as mixed numbering.
pub(crate) fn close_first_bullet_is_unnumbered(
    child_lines: &[ItemLine<'_>],
) -> bool {
    for line in child_lines {
        match classify_authored_line_capped(line.raw, TWO_LEVEL_CAP) {
            AuthoredLineClass::EmptyOrPlaceholder => continue,
            AuthoredLineClass::Invalid => return false,
            AuthoredLineClass::Item(authored) => {
                if authored.depth != AuthoredDepth::FIRST {
                    return false;
                }
                let tokens = body_tokens(authored.body, authored.body_start);
                let Some(first) = tokens.first() else {
                    return false;
                };
                if is_star_bullet_token(first.text) {
                    continue;
                }
                return !is_numbered_bullet_token(first.text);
            }
        }
    }
    false
}

/// Tokenize a bullet body with absolute byte ranges. `body` is the text after
/// the bullet marker and `body_start` is its absolute start offset.
fn body_tokens(body: &str, body_start: usize) -> Vec<Token<'_>> {
    tokenize_with_spans(body)
        .into_iter()
        .map(|token| Token {
            text: token.text,
            start: token.start + body_start,
            end: token.end + body_start,
        })
        .collect()
}

/// Validate one bullet's literal text words: fences first, then block links.
/// Returns the whitespace-normalized text.
fn check_bullet_text(words: &[Token<'_>]) -> Result<String, CloseLogError> {
    let Some(first) = words.first() else {
        return Ok(String::new());
    };
    if first.text.starts_with("```") || first.text.starts_with("~~~") {
        return Err(CloseLogError {
            message: close_log_fence_error(),
            range: (first.start, first.end),
        });
    }
    for word in words {
        let hits = wikilink_tokens(word.text);
        if let Some(hit) = hits.first() {
            let link = word
                .text
                .get(
                    hit.start.min(word.text.len())
                        ..hit.end.min(word.text.len()),
                )
                .unwrap_or(word.text);
            // `wikilink_tokens` excludes a leading `!` from `token` but
            // includes it in the range; show what the user typed.
            let display = if word.text.as_bytes().get(hit.start) == Some(&b'!')
            {
                link.to_string()
            } else {
                hit.token.clone()
            };
            let display = if display.is_empty() {
                link.to_string()
            } else {
                display
            };
            return Err(CloseLogError {
                message: close_log_block_link_error(&display),
                range: (word.start, word.end),
            });
        }
    }
    Ok(words
        .iter()
        .map(|word| word.text)
        .collect::<Vec<_>>()
        .join(" "))
}

/// Parse one first-level bullet's index token. Returns the index on success.
fn parse_bullet_index(token: &Token<'_>) -> Result<u32, CloseLogError> {
    let text = token.text;
    if text == "0" || (text.len() > 1 && text.starts_with('0')) {
        return Err(CloseLogError {
            message: close_selection_starts_at_one_error(),
            range: (token.start, token.end),
        });
    }
    match text.parse::<u32>() {
        Ok(number) => Ok(number),
        Err(_) => Err(CloseLogError {
            message: close_selection_too_large_error(text),
            range: (token.start, token.end),
        }),
    }
}

/// Check one parsed index against the lexed selection lists.
fn check_index_loggable(
    index: u32,
    index_range: (usize, usize),
    close_token: &str,
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
    park_all: bool,
    complete_all: bool,
) -> Result<(), CloseLogError> {
    if is_loggable(
        index,
        in_progress,
        park,
        complete,
        drop,
        park_all,
        complete_all,
    ) {
        return Ok(());
    }
    if drop.contains(&index) {
        let drop_text = format!(
            "~{}",
            drop.iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
        return Err(CloseLogError {
            message: close_log_dropped_error(index, &drop_text),
            range: index_range,
        });
    }
    let (listed, completed) =
        not_worked_suggestions(index, in_progress, park, complete, drop);
    Err(CloseLogError {
        message: close_log_not_worked_error(
            index,
            close_token,
            &listed,
            &completed,
        ),
        range: index_range,
    })
}

/// One lexed inline Work Log entry on the close line itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CloseInlineLex {
    /// A complete entry: the resolved task index, its range when typed
    /// (`None` for the default number, which gets no index span), the
    /// whitespace-normalized text, and the text byte range. A star entry
    /// (`x * <text>`) reports `all: true`, `index: None`, and
    /// `index_range` over the `*` token.
    Entry {
        index: Option<u32>,
        index_range: Option<(usize, usize)>,
        text: String,
        text_range: (usize, usize),
        all: bool,
    },
    /// A dangling number: the entry holds only a task number so far. A
    /// dangling star head (`x *`) reports `index: None`.
    Dangling {
        index: Option<u32>,
        index_range: (usize, usize),
    },
}

fn is_plain_positive_int(text: &str) -> bool {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    if text == "0" {
        return false;
    }
    !(text.len() > 1 && text.starts_with('0'))
}

fn is_task_link_token(text: &str) -> bool {
    if text.starts_with('^') {
        parse_caret_link_token(text).is_ok()
    } else if text.starts_with('@') && text.contains(':') {
        parse_pomodoro_route_token(text).is_ok()
    } else {
        false
    }
}

/// Validate inline entry literal text: fences first, then block links.
/// Returns the whitespace-normalized text. Messages say "entry", not
/// "bullet".
fn check_inline_text(words: &[Token<'_>]) -> Result<String, CloseLogError> {
    let Some(first) = words.first() else {
        return Ok(String::new());
    };
    if first.text.starts_with("```") || first.text.starts_with("~~~") {
        return Err(CloseLogError {
            message: close_entry_fence_error(),
            range: (first.start, first.end),
        });
    }
    for word in words {
        let hits = wikilink_tokens(word.text);
        if let Some(hit) = hits.first() {
            let link = word
                .text
                .get(
                    hit.start.min(word.text.len())
                        ..hit.end.min(word.text.len()),
                )
                .unwrap_or(word.text);
            let display = if word.text.as_bytes().get(hit.start) == Some(&b'!')
            {
                link.to_string()
            } else {
                hit.token.clone()
            };
            let display = if display.is_empty() {
                link.to_string()
            } else {
                display
            };
            return Err(CloseLogError {
                message: close_entry_block_link_error(&display),
                range: (word.start, word.end),
            });
        }
    }
    Ok(words
        .iter()
        .map(|word| word.text)
        .collect::<Vec<_>>()
        .join(" "))
}

fn inline_entry_joined(tokens: &[Token<'_>]) -> String {
    tokens
        .iter()
        .map(|token| token.text)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Lex one inline Work Log entry: the whitespace tokens after the close
/// token on its line (before any trailing session-operator chain).
/// `close_token` is the display token (`x`, `x1,3,4`) interpolated into
/// diagnostics; the lists are the lexed selection. Checks run in the
/// plan's order; the first failure wins. Loggability is checked before
/// dangling, as for bullets.
#[cfg(test)]
pub(crate) fn lex_close_inline_entry(
    entry_tokens: &[Token<'_>],
    close_token: &str,
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
) -> Result<CloseInlineLex, CloseLogError> {
    lex_close_inline_entry_with_all(
        entry_tokens,
        close_token,
        in_progress,
        park,
        complete,
        drop,
        false,
        false,
    )
}

pub(crate) fn lex_close_inline_entry_with_all(
    entry_tokens: &[Token<'_>],
    close_token: &str,
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
    park_all: bool,
    complete_all: bool,
) -> Result<CloseInlineLex, CloseLogError> {
    let Some(first) = entry_tokens.first() else {
        unreachable!("inline entry tokens are never empty");
    };
    // 3. A leading start or close token belongs at the end of the line.
    // A sized `Nx` in log text (`x 2x faster`) is not a session operator
    // in trail position, so skip the reorder.
    if session_equals_token(first.text).is_some()
        && !is_sized_whole_item_close_shape(first.text)
    {
        let leading_count = entry_tokens
            .iter()
            .take_while(|token| is_session_chain_token(token.text))
            .count()
            .max(1);
        let (leading, rest) = entry_tokens.split_at(leading_count);
        let leading_text = inline_entry_joined(leading);
        let fixed = if rest.is_empty() {
            format!("{close_token} {leading_text}")
        } else {
            format!(
                "{close_token} {} {leading_text}",
                inline_entry_joined(rest)
            )
        };
        let range = (
            leading
                .first()
                .map(|token| token.start)
                .unwrap_or(first.start),
            leading.last().map(|token| token.end).unwrap_or(first.end),
        );
        return Err(CloseLogError {
            message: close_inline_reorder_error(&fixed),
            range,
        });
    }
    // 4. A lone marker before the entry is stray (`-`, `+`, `--`, `++`;
    // `*` heads the inline star below). `-2` and `+1` are entry text,
    // never stray.
    if matches!(first.text, "-" | "+" | "--" | "++") {
        let rest = &entry_tokens[1..];
        let fixed = if rest.is_empty() {
            close_token.to_string()
        } else {
            format!("{close_token} {}", inline_entry_joined(rest))
        };
        return Err(CloseLogError {
            message: close_inline_stray_error(first.text, &fixed),
            range: (first.start, first.end),
        });
    }
    // 4b. A leading `*` token makes the entry a star: it logs to every
    // worked task. Only the exact whitespace-separated `*` counts; `*2`,
    // `*bold*`, and `**` keep their current paths.
    if first.text == "*" {
        let rest = &entry_tokens[1..];
        // Loggability before dangling, as for bullets: a close that works
        // no task fails even for a lone `*`.
        if default_log_index_with_all(
            in_progress,
            park,
            complete,
            drop,
            park_all,
            complete_all,
        )
        .is_none()
            && !park_all
            && !complete_all
        {
            let (listed, completed) =
                not_worked_suggestions(1, in_progress, park, complete, drop);
            let range = (
                first.start,
                entry_tokens
                    .last()
                    .map(|token| token.end)
                    .unwrap_or(first.end),
            );
            return Err(CloseLogError {
                message: close_inline_no_default_error(
                    close_token,
                    &listed,
                    &completed,
                ),
                range,
            });
        }
        if rest.is_empty() {
            return Ok(CloseInlineLex::Dangling {
                index: None,
                index_range: (first.start, first.end),
            });
        }
        // Text after the star is literal, with no index parsing.
        if let Some(last) = rest.last()
            && is_task_link_token(last.text)
        {
            return Err(CloseLogError {
                message: close_inline_task_link_error(last.text),
                range: (last.start, last.end),
            });
        }
        let text = check_inline_text(rest)?;
        let text_range = (
            rest.first().map(|token| token.start).unwrap_or(first.end),
            rest.last().map(|token| token.end).unwrap_or(first.end),
        );
        return Ok(CloseInlineLex::Entry {
            index: None,
            index_range: Some((first.start, first.end)),
            text,
            text_range,
            all: true,
        });
    }
    // 5. No-spaces hint: the spaceless join lexes as a selection. A
    // plain-integer first token is always a task number, never this hint.
    if !is_plain_positive_int(first.text) {
        let nospace = format!("{close_token}{}", first.text);
        if whole_item_close_after_x(&nospace).is_some_and(|after_x| {
            lex_close_selection(after_x, 0, &nospace).is_ok()
        }) {
            let escape = if entry_tokens.len() > 1 {
                default_log_index_with_all(
                    in_progress,
                    park,
                    complete,
                    drop,
                    park_all,
                    complete_all,
                )
                .map(|default| {
                    format!(
                        "{close_token} {default} {}",
                        inline_entry_joined(entry_tokens)
                    )
                })
            } else {
                None
            };
            return Err(CloseLogError {
                message: close_inline_no_spaces_error(
                    &nospace,
                    first.text,
                    escape.as_deref(),
                ),
                range: (first.start, first.end),
            });
        }
    }
    // 6-7. An all-digit first token names the task. Invalid numbers report
    // the shared index errors; a valid number must be loggable (with the
    // escape clause for a mistyped leading number).
    if !first.text.is_empty()
        && first.text.bytes().all(|byte| byte.is_ascii_digit())
    {
        let index = parse_bullet_index(first)?;
        if let Err(mut error) = check_index_loggable(
            index,
            (first.start, first.end),
            close_token,
            in_progress,
            park,
            complete,
            drop,
            park_all,
            complete_all,
        ) {
            if let Some(default) = default_log_index_with_all(
                in_progress,
                park,
                complete,
                drop,
                park_all,
                complete_all,
            ) {
                let joined = inline_entry_joined(entry_tokens);
                error.message.push_str(&format!(
                    "; to log text that starts with `{}`, put the task number first: `{close_token} {default} {joined}`",
                    first.text
                ));
            }
            return Err(error);
        }
        let rest = &entry_tokens[1..];
        if rest.is_empty() {
            return Ok(CloseInlineLex::Dangling {
                index: Some(index),
                index_range: (first.start, first.end),
            });
        }
        // 9. The entry never ends with a Task Link form.
        if let Some(last) = rest.last()
            && is_task_link_token(last.text)
        {
            return Err(CloseLogError {
                message: close_inline_task_link_error(last.text),
                range: (last.start, last.end),
            });
        }
        // 10. Fences and block links, with entry wording.
        let text = check_inline_text(rest)?;
        let text_range = (
            rest.first().map(|token| token.start).unwrap_or(first.end),
            rest.last().map(|token| token.end).unwrap_or(first.end),
        );
        return Ok(CloseInlineLex::Entry {
            index: Some(index),
            index_range: Some((first.start, first.end)),
            text,
            text_range,
            all: false,
        });
    }
    // 8. No default: the close works no task.
    let default = default_log_index_with_all(
        in_progress,
        park,
        complete,
        drop,
        park_all,
        complete_all,
    );
    if default.is_none() && !park_all && !complete_all {
        let (listed, completed) =
            not_worked_suggestions(1, in_progress, park, complete, drop);
        let range = (
            first.start,
            entry_tokens
                .last()
                .map(|token| token.end)
                .unwrap_or(first.end),
        );
        return Err(CloseLogError {
            message: close_inline_no_default_error(
                close_token,
                &listed,
                &completed,
            ),
            range,
        });
    };
    // 9. The entry never ends with a Task Link form.
    if let Some(last) = entry_tokens.last()
        && is_task_link_token(last.text)
    {
        return Err(CloseLogError {
            message: close_inline_task_link_error(last.text),
            range: (last.start, last.end),
        });
    }
    // 10. Fences and block links, with entry wording.
    let text = check_inline_text(entry_tokens)?;
    let text_range = (
        first.start,
        entry_tokens
            .last()
            .map(|token| token.end)
            .unwrap_or(first.end),
    );
    Ok(CloseInlineLex::Entry {
        index: default,
        index_range: None,
        text,
        text_range,
        all: false,
    })
}

/// Lex a close's Work Log bullets: the close item's child `ItemLine`s.
/// `close_token` is the display token (`x`, `x2`, `x1*2!3`) interpolated
/// into not-worked diagnostics; `in_progress`/`park`/`complete`/`drop` are
/// the lexed selection lists.
///
/// Placeholder rows are skipped. Invalid and orphaned lines report the
/// existing authored-bullet messages. Bullets are checked top to bottom and
/// the first error wins, including the two mixed-numbering errors; any
/// error outranks a dangling bullet.
#[cfg(test)]
pub(crate) fn lex_close_log_bullets(
    child_lines: &[ItemLine<'_>],
    close_token: &str,
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
) -> Result<CloseLogLexed, CloseLogError> {
    lex_close_log_bullets_with_all(
        child_lines,
        close_token,
        in_progress,
        park,
        complete,
        drop,
        false,
        false,
    )
}

pub(crate) fn lex_close_log_bullets_with_all(
    child_lines: &[ItemLine<'_>],
    close_token: &str,
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
    park_all: bool,
    complete_all: bool,
) -> Result<CloseLogLexed, CloseLogError> {
    let mut entries: Vec<CloseLogEntryLex> = Vec::new();
    let mut dangling: Vec<CloseLogDanglingBullet> = Vec::new();
    // Nearest preceding first-level bullet: `Some(entry_index)` for a
    // complete entry, `None` for a dangling bullet, with `seen_first_level`
    // tracking whether any first-level bullet precedes (for orphaned
    // detection). Details under a dangling bullet are validated and dropped:
    // the spec holds only complete entries.
    let mut seen_first_level = false;
    let mut last_entry: Option<Option<usize>> = None;
    // All or none: the first first-level bullet fixes the list's kind
    // (`true` = numbered). Unnumbered bullets never dangle: their whole
    // body is entry text, even a lone `- foo`.
    let mut numbered_list: Option<bool> = None;

    for line in child_lines {
        let authored =
            match classify_authored_line_capped(line.raw, TWO_LEVEL_CAP) {
                AuthoredLineClass::EmptyOrPlaceholder => continue,
                AuthoredLineClass::Invalid => {
                    return Err(CloseLogError {
                        message: invalid_child_line_error(line.line_number),
                        range: (line.raw.start, line.raw.end),
                    });
                }
                AuthoredLineClass::Item(authored) => authored,
            };
        if authored.depth == AuthoredDepth::NESTED && !seen_first_level {
            return Err(CloseLogError {
                message: orphaned_nested_bullet_error(line.line_number),
                range: (line.raw.start, line.raw.end),
            });
        }
        let tokens = body_tokens(authored.body, authored.body_start);
        // The classifier guarantees non-empty bodies for items, but guard
        // against an all-whitespace body anyway.
        if tokens.is_empty() {
            continue;
        }
        if authored.depth == AuthoredDepth::NESTED {
            let text = check_bullet_text(&tokens)?;
            let detail_range = (
                tokens
                    .first()
                    .map(|token| token.start)
                    .unwrap_or(authored.body_start),
                tokens
                    .last()
                    .map(|token| token.end)
                    .unwrap_or(authored.body_start),
            );
            match last_entry {
                Some(Some(entry_index)) => {
                    entries[entry_index].details.push(text);
                    entries[entry_index].detail_ranges.push(detail_range);
                }
                // Validated but dropped: the owning bullet is dangling, so
                // no complete entry carries it yet.
                Some(None) => {}
                None => {
                    return Err(CloseLogError {
                        message: orphaned_nested_bullet_error(line.line_number),
                        range: (line.raw.start, line.raw.end),
                    });
                }
            }
            continue;
        }
        // First-level bullet: all or none among non-star bullets. Star
        // bullets never fix the list's kind. The first non-star one
        // does; a later non-star bullet of the other kind fails before
        // any index or loggability check on that bullet.
        seen_first_level = true;
        let first = &tokens[0];
        if is_star_bullet_token(first.text) {
            if tokens.len() == 1 {
                dangling.push(CloseLogDanglingBullet {
                    index: None,
                    index_range: (first.start, first.end),
                });
                last_entry = Some(None);
                continue;
            }
            let text = check_bullet_text(&tokens[1..])?;
            let text_range = (
                tokens[1].start,
                tokens.last().map(|token| token.end).unwrap_or(first.end),
            );
            entries.push(CloseLogEntryLex {
                index: None,
                text,
                details: Vec::new(),
                index_range: Some((first.start, first.end)),
                text_range,
                detail_ranges: Vec::new(),
                all: true,
                clip: None,
                source: None,
                slot: false,
                detail_clips: Vec::new(),
            });
            last_entry = Some(Some(entries.len() - 1));
            continue;
        }
        let numbered = is_numbered_bullet_token(first.text);
        match numbered_list {
            Some(kind) if kind != numbered => {
                if kind {
                    let normalized = normalize_task_text(authored.body);
                    let smallest = default_log_index_with_all(
                        in_progress,
                        park,
                        complete,
                        drop,
                        park_all,
                        complete_all,
                    )
                    .unwrap_or(1);
                    let example = if normalized.is_empty() {
                        format!("- {smallest}")
                    } else {
                        format!("- {smallest} {normalized}")
                    };
                    return Err(CloseLogError {
                        message: close_log_missing_number_error(&example),
                        range: (first.start, first.end),
                    });
                }
                let default = default_log_index_with_all(
                    in_progress,
                    park,
                    complete,
                    drop,
                    park_all,
                    complete_all,
                )
                .unwrap_or(1);
                let body = normalize_task_text(authored.body);
                let suggestion = format!("- {default} {body}");
                return Err(CloseLogError {
                    message: close_log_mixed_number_error(
                        first.text,
                        &suggestion,
                    ),
                    range: (first.start, first.end),
                });
            }
            _ => {}
        }
        numbered_list = Some(numbered);
        if !numbered {
            let text = check_bullet_text(&tokens)?;
            let text_range = (
                first.start,
                tokens.last().map(|token| token.end).unwrap_or(first.end),
            );
            entries.push(CloseLogEntryLex {
                index: None,
                text,
                details: Vec::new(),
                index_range: None,
                text_range,
                detail_ranges: Vec::new(),
                all: false,
                clip: None,
                source: None,
                slot: false,
                detail_clips: Vec::new(),
            });
            last_entry = Some(Some(entries.len() - 1));
            continue;
        }
        let index = parse_bullet_index(first)?;
        check_index_loggable(
            index,
            (first.start, first.end),
            close_token,
            in_progress,
            park,
            complete,
            drop,
            park_all,
            complete_all,
        )?;
        if tokens.len() == 1 {
            dangling.push(CloseLogDanglingBullet {
                index: Some(index),
                index_range: (first.start, first.end),
            });
            last_entry = Some(None);
            continue;
        }
        let text = check_bullet_text(&tokens[1..])?;
        let text_range = (
            tokens[1].start,
            tokens.last().map(|token| token.end).unwrap_or(first.end),
        );
        entries.push(CloseLogEntryLex {
            index: Some(index),
            text,
            details: Vec::new(),
            index_range: Some((first.start, first.end)),
            text_range,
            detail_ranges: Vec::new(),
            all: false,
            clip: None,
            source: None,
            slot: false,
            detail_clips: Vec::new(),
        });
        last_entry = Some(Some(entries.len() - 1));
    }

    // Unnumbered (non-star) bullets resolve positions lexically for explicit
    // numbered lists; otherwise every positional index stays `None` for
    // execution to resolve against the running session. Star bullets stay
    // unexpanded (`index: None`) through parsing.
    let positional: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.index.is_none() && !entry.all)
        .map(|(index, _)| index)
        .collect();
    let lexical_worked = lexical_worked_tasks_with_all(
        in_progress,
        park,
        complete,
        drop,
        park_all,
        complete_all,
    );
    if !positional.is_empty()
        && let Some(worked) = lexical_worked.as_deref()
    {
        match assign_log_positions(worked, positional.len()) {
            Ok(resolved) => {
                for (entry_index, index) in positional.iter().zip(resolved) {
                    entries[*entry_index].index = Some(index);
                }
            }
            Err(PositionalLogError::NoWorkedTask) => {
                let (listed, completed) = not_worked_suggestions(
                    1,
                    in_progress,
                    park,
                    complete,
                    drop,
                );
                let range = positional
                    .first()
                    .and_then(|index| entries.get(*index))
                    .map(|entry| entry.text_range)
                    .unwrap_or((0, 0));
                return Err(CloseLogError {
                    message: close_log_positional_none_error(
                        close_token,
                        &listed,
                        &completed,
                    ),
                    range,
                });
            }
            Err(PositionalLogError::TooManyBullets { .. }) => {
                let excess = &entries[positional[worked.len()]];
                let suggestion = format!("- {} {}", worked[0], excess.text);
                return Err(CloseLogError {
                    message: close_log_positional_too_many_error(
                        close_token,
                        worked,
                        positional.len(),
                        &suggestion,
                    ),
                    range: excess.text_range,
                });
            }
        }
    }

    if entries.iter().any(|entry| entry.all)
        && let Some(worked) = lexical_worked.as_deref()
    {
        let range = entries
            .iter()
            .find(|entry| entry.all)
            .and_then(|entry| entry.index_range)
            .unwrap_or((0, 0));
        if worked.is_empty() {
            let (listed, completed) =
                not_worked_suggestions(1, in_progress, park, complete, drop);
            return Err(CloseLogError {
                message: close_log_positional_none_error(
                    close_token,
                    &listed,
                    &completed,
                ),
                range,
            });
        }
        let covered: Vec<u32> = entries
            .iter()
            .filter(|entry| !entry.all)
            .filter_map(|entry| entry.index)
            .collect();
        let remaining = worked
            .iter()
            .copied()
            .filter(|index| !covered.contains(index))
            .count();
        if remaining == 0 {
            return Err(CloseLogError {
                message: close_log_star_covered_error(close_token, worked),
                range,
            });
        }
    }

    Ok(CloseLogLexed { entries, dangling })
}

/// Lex Work Log bullets, then recover `%c` slots from masked placeholders
/// and dangling numbered/star heads.
pub(crate) fn lex_close_log_bullets_with_clips(
    child_lines: &[ItemLine<'_>],
    close_token: &str,
    in_progress: Option<&[u32]>,
    park: &[u32],
    complete: &[u32],
    drop: &[u32],
    park_all: bool,
    complete_all: bool,
    occurrences: &[super::directive::DirectiveOccurrence],
) -> Result<CloseLogLexed, CloseLogError> {
    let lexed = lex_close_log_bullets_with_all(
        child_lines,
        close_token,
        in_progress,
        park,
        complete,
        drop,
        park_all,
        complete_all,
    )?;
    attach_close_log_clips(lexed, child_lines, occurrences)
}

fn range_on_line(range: (usize, usize), line: &ItemLine<'_>) -> bool {
    range.0 >= line.raw.start && range.1 <= line.raw.end
}

fn clip_source_for_line(
    line: &ItemLine<'_>,
    ordinal: usize,
) -> ClipSourceIdentity {
    ClipSourceIdentity {
        line: line.line_number,
        start: line.raw.start,
        end: line.raw.end,
        ordinal,
    }
}

fn slot_entry_lex(
    index: Option<u32>,
    all: bool,
    index_range: Option<(usize, usize)>,
    line: &ItemLine<'_>,
    ordinal: usize,
    clip: ClipRequest,
) -> CloseLogEntryLex {
    CloseLogEntryLex {
        index,
        text: String::new(),
        details: Vec::new(),
        index_range,
        text_range: (line.raw.start, line.raw.end),
        detail_ranges: Vec::new(),
        all,
        clip: Some(clip),
        source: Some(clip_source_for_line(line, ordinal)),
        slot: true,
        detail_clips: Vec::new(),
    }
}

/// Recover `%c` slots the lexer skipped (masked placeholders) or left
/// dangling (`- 1`, `- *`), and stamp clip requests onto matching entries
/// and details. Slot-with-children refusals stay in the shared resolver.
fn attach_close_log_clips(
    mut lexed: CloseLogLexed,
    child_lines: &[ItemLine<'_>],
    occurrences: &[super::directive::DirectiveOccurrence],
) -> Result<CloseLogLexed, CloseLogError> {
    if occurrences
        .iter()
        .all(|occurrence| occurrence.clip_request().is_none())
    {
        return Ok(lexed);
    }
    let mut rebuilt: Vec<CloseLogEntryLex> = Vec::new();
    let mut remaining_dangling = Vec::new();
    let mut used_entries = vec![false; lexed.entries.len()];
    let mut used_dangling = vec![false; lexed.dangling.len()];
    let numbered_list = lexed.entries.iter().any(|entry| {
        entry.index_range.is_some() && !entry.all && !entry.text.is_empty()
    }) || lexed
        .dangling
        .iter()
        .any(|dangling| dangling.index.is_some());
    let unnumbered_list = lexed.entries.iter().any(|entry| {
        entry.index_range.is_none() && !entry.all && !entry.text.is_empty()
    });

    for line in child_lines {
        let clip = super::clip_placement::clip_request_in_range(
            occurrences,
            line.raw.start,
            line.raw.end,
        );
        let authored =
            match classify_authored_line_capped(line.raw, TWO_LEVEL_CAP) {
                AuthoredLineClass::EmptyOrPlaceholder => {
                    let Some(clip) = clip else {
                        continue;
                    };
                    let Some(depth) =
                        super::clip_placement::placeholder_bullet_depth(
                            line.raw.text,
                        )
                    else {
                        continue;
                    };
                    if depth.is_nested() {
                        let ordinal = rebuilt.len().saturating_add(1);
                        let Some(last) = rebuilt.last_mut() else {
                            return Err(CloseLogError {
                                message: orphaned_nested_bullet_error(
                                    line.line_number,
                                ),
                                range: (line.raw.start, line.raw.end),
                            });
                        };
                        let index = last.details.len();
                        last.details.push(String::new());
                        last.detail_ranges.push((line.raw.start, line.raw.end));
                        last.detail_clips.push(CloseLogDetailClip {
                            index,
                            clip: Some(clip),
                            source: Some(clip_source_for_line(line, ordinal)),
                            slot: true,
                            clip_lines: Vec::new(),
                        });
                        continue;
                    }
                    if numbered_list {
                        let smallest = 1;
                        return Err(CloseLogError {
                            message: close_log_missing_number_error(&format!(
                                "- {smallest}"
                            )),
                            range: (line.raw.start, line.raw.end),
                        });
                    }
                    rebuilt.push(slot_entry_lex(
                        None,
                        false,
                        None,
                        line,
                        rebuilt.len() + 1,
                        clip,
                    ));
                    continue;
                }
                AuthoredLineClass::Invalid => continue,
                AuthoredLineClass::Item(authored) => authored,
            };
        if authored.depth == AuthoredDepth::NESTED {
            if let Some(entry_index) = rebuilt.len().checked_sub(1)
                && let Some(entry) = rebuilt.get_mut(entry_index)
            {
                if let Some(detail_index) = entry
                    .detail_ranges
                    .iter()
                    .position(|range| range_on_line(*range, line))
                    && let Some(clip) = clip.clone()
                {
                    if !entry
                        .detail_clips
                        .iter()
                        .any(|detail| detail.index == detail_index)
                    {
                        entry.detail_clips.push(CloseLogDetailClip {
                            index: detail_index,
                            clip: Some(clip),
                            source: Some(clip_source_for_line(
                                line,
                                entry_index + 1,
                            )),
                            slot: false,
                            clip_lines: Vec::new(),
                        });
                    }
                }
            }
            continue;
        }
        if let Some((dangling_index, dangling)) =
            lexed.dangling.iter().enumerate().find(|(index, dangling)| {
                !used_dangling[*index]
                    && range_on_line(dangling.index_range, line)
            })
        {
            used_dangling[dangling_index] = true;
            if let Some(clip) = clip {
                if unnumbered_list && dangling.index.is_some() {
                    remaining_dangling.push(dangling.clone());
                    continue;
                }
                rebuilt.push(slot_entry_lex(
                    dangling.index,
                    dangling.index.is_none(),
                    Some(dangling.index_range),
                    line,
                    rebuilt.len() + 1,
                    clip,
                ));
            } else {
                remaining_dangling.push(dangling.clone());
            }
            continue;
        }
        if let Some((entry_index, entry)) =
            lexed.entries.iter().enumerate().find(|(index, entry)| {
                !used_entries[*index]
                    && (range_on_line(entry.text_range, line)
                        || entry
                            .index_range
                            .is_some_and(|range| range_on_line(range, line)))
            })
        {
            used_entries[entry_index] = true;
            let mut entry = entry.clone();
            if let Some(clip) = clip {
                entry.clip = Some(clip);
                entry.source =
                    Some(clip_source_for_line(line, rebuilt.len() + 1));
            }
            rebuilt.push(entry);
            continue;
        }
    }
    for (index, entry) in lexed.entries.iter().enumerate() {
        if !used_entries[index] {
            rebuilt.push(entry.clone());
        }
    }
    for (index, dangling) in lexed.dangling.iter().enumerate() {
        if !used_dangling[index] {
            remaining_dangling.push(dangling.clone());
        }
    }
    lexed.entries = rebuilt;
    lexed.dangling = remaining_dangling;
    Ok(lexed)
}

/// A parent-line dangling `x 1 %c` / `x * %c` recovered as an entry slot.
pub(crate) fn inline_dangling_clip_slot(
    index: Option<u32>,
    clip: ClipRequest,
    source: ClipSourceIdentity,
    close_token: &str,
    default_index: Option<u32>,
) -> CloseLogEntry {
    let star = index.is_none();
    CloseLogEntry {
        index,
        text: String::new(),
        details: Vec::new(),
        all: star,
        origin: if star {
            CloseLogOrigin::InlineStar {
                close_token: close_token.to_string(),
            }
        } else {
            CloseLogOrigin::Inline {
                close_token: close_token.to_string(),
                explicit: true,
                default_index,
            }
        },
        clip: Some(clip),
        source: Some(source),
        slot: true,
        detail_clips: Vec::new(),
        clip_lines: Vec::new(),
    }
}

/// Attach a parent-line `%c` to the inline Work Log entry, or create a
/// default-task entry slot when the close has no log yet.
pub(crate) fn attach_inline_close_clip(
    log: &mut Vec<CloseLogEntry>,
    parent_clip: Option<ClipRequest>,
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
    parent_text: &str,
    close_token: &str,
    default_index: Option<u32>,
) {
    let Some(clip) = parent_clip else {
        return;
    };
    let source = ClipSourceIdentity {
        line: parent_line,
        start: parent_start,
        end: parent_end,
        ordinal: 0,
    };
    if let Some(entry) = log.iter_mut().find(|entry| {
        matches!(
            entry.origin,
            CloseLogOrigin::Inline { .. } | CloseLogOrigin::InlineStar { .. }
        )
    }) {
        if entry.clip.is_none() {
            entry.clip = Some(clip);
            entry.source = Some(source);
        }
        return;
    }
    if !log.is_empty() {
        // Child bullets already own the log; a parent `%c` on a
        // single-token close is an extra entry slot at the front.
        let slot = CloseLogEntry {
            index: default_index,
            text: String::new(),
            details: Vec::new(),
            all: false,
            origin: CloseLogOrigin::Inline {
                close_token: close_token.to_string(),
                explicit: false,
                default_index,
            },
            clip: Some(clip),
            source: Some(source),
            slot: true,
            detail_clips: Vec::new(),
            clip_lines: Vec::new(),
        };
        log.insert(0, slot);
        return;
    }
    let star = parent_text
        .split_whitespace()
        .nth(1)
        .is_some_and(|token| token == "*");
    log.push(CloseLogEntry {
        index: if star { None } else { default_index },
        text: String::new(),
        details: Vec::new(),
        all: star,
        origin: if star {
            CloseLogOrigin::InlineStar {
                close_token: close_token.to_string(),
            }
        } else {
            CloseLogOrigin::Inline {
                close_token: close_token.to_string(),
                explicit: false,
                default_index,
            }
        },
        clip: Some(clip),
        source: Some(source),
        slot: true,
        detail_clips: Vec::new(),
        clip_lines: Vec::new(),
    });
}

/// Convert lexed entries into the execution/editor model entries.
/// Numbered entries (an authored index range exists) use
/// [`CloseLogOrigin::Bullet`]; unnumbered entries use
/// [`CloseLogOrigin::PositionalBullet`] with their 1-based typed position,
/// whether the lexer already resolved an index (explicit numbered lists) or left it
/// `None` for execution to resolve. Star entries use
/// [`CloseLogOrigin::StarBullet`] with `all: true` and keep `index: None`.
pub(crate) fn log_entries_from_lex(
    entries: &[CloseLogEntryLex],
) -> Vec<CloseLogEntry> {
    entries
        .iter()
        .enumerate()
        .map(|(ordinal, entry)| {
            let position = ordinal as u32 + 1;
            let origin = if entry.all {
                CloseLogOrigin::StarBullet { position }
            } else if entry.index_range.is_some() {
                CloseLogOrigin::Bullet
            } else {
                CloseLogOrigin::PositionalBullet { position }
            };
            CloseLogEntry {
                index: entry.index,
                text: entry.text.clone(),
                details: entry.details.clone(),
                all: entry.all,
                origin,
                clip: entry.clip.clone(),
                source: entry.source.clone(),
                slot: entry.slot,
                detail_clips: entry.detail_clips.clone(),
                clip_lines: Vec::new(),
            }
        })
        .collect()
}

/// Convert one lexed inline entry into the execution/editor model entry.
/// `close_token` is the typed close token; `default_index` is the lexical
/// default used for execution escapes.
pub(crate) fn log_entry_from_inline(
    lexed: &CloseInlineLex,
    close_token: &str,
    default_index: Option<u32>,
) -> CloseLogEntry {
    match lexed {
        CloseInlineLex::Entry {
            index,
            index_range,
            text,
            all,
            ..
        } => {
            if *all {
                CloseLogEntry {
                    index: None,
                    text: text.clone(),
                    details: Vec::new(),
                    all: true,
                    origin: CloseLogOrigin::InlineStar {
                        close_token: close_token.to_string(),
                    },
                    ..Default::default()
                }
            } else {
                CloseLogEntry {
                    index: *index,
                    text: text.clone(),
                    details: Vec::new(),
                    all: false,
                    origin: CloseLogOrigin::Inline {
                        close_token: close_token.to_string(),
                        explicit: index_range.is_some(),
                        default_index,
                    },
                    ..Default::default()
                }
            }
        }
        CloseInlineLex::Dangling { .. } => {
            unreachable!("dangling inline entries never become specs")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection_lists(
        close: &str,
    ) -> (Option<Vec<u32>>, Vec<u32>, Vec<u32>, Vec<u32>) {
        let after_x = whole_item_close_after_x(close).unwrap_or("");
        let base = close.len() - after_x.len();
        match lex_close_selection(after_x, base, close)
            .expect("valid selection")
        {
            CloseSelectionOutcome::Valid(lex) => {
                (lex.in_progress, lex.park, lex.complete, lex.drop)
            }
            CloseSelectionOutcome::Incomplete(_) => {
                panic!("{close}: expected valid selection")
            }
        }
    }

    fn lex_bullets(
        close: &str,
        draft: &str,
    ) -> Result<CloseLogLexed, CloseLogError> {
        let lines = split_physical_lines(draft);
        let item_lines: Vec<ItemLine<'_>> = lines
            .into_iter()
            .enumerate()
            .map(|(index, raw)| ItemLine {
                raw,
                line_number: index + 1,
            })
            .collect();
        let (in_progress, park, complete, drop) = selection_lists(close);
        lex_close_log_bullets(
            &item_lines[1..],
            close,
            in_progress.as_deref(),
            &park,
            &complete,
            &drop,
        )
    }

    fn valid_entries(
        close: &str,
        draft: &str,
    ) -> Vec<(Option<u32>, String, Vec<String>)> {
        match lex_bullets(close, draft).expect("valid bullets") {
            CloseLogLexed { entries, dangling } => {
                assert!(dangling.is_empty(), "unexpected dangling");
                entries
                    .into_iter()
                    .map(|entry| (entry.index, entry.text, entry.details))
                    .collect()
            }
        }
    }

    #[test]
    fn lexes_entries_and_details() {
        assert_eq!(
            valid_entries("x", "x\n- 1 wired the lexer"),
            vec![(Some(1), "wired the lexer".to_string(), Vec::new())]
        );
        assert_eq!(
            valid_entries("x1,2", "x1,2\n- 1 wired the lexer\n  - chose a hand-rolled lexer\n- 2 sketched the URL parser"),
            vec![
                (
                    Some(1),
                    "wired the lexer".to_string(),
                    vec!["chose a hand-rolled lexer".to_string()]
                ),
                (Some(2), "sketched the URL parser".to_string(), Vec::new()),
            ]
        );
        // Only the first token is an index: later numbers stay text.
        assert_eq!(
            valid_entries("x1", "x1\n- 1 fixed 3 bugs"),
            vec![(Some(1), "fixed 3 bugs".to_string(), Vec::new())]
        );
        // Markers stay literal in bullets.
        assert_eq!(
            valid_entries("x", "x\n- 1 moved @@inbox s:3"),
            vec![(Some(1), "moved @@inbox s:3".to_string(), Vec::new())]
        );
        // Backslashes stay literal: no escape.
        assert_eq!(
            valid_entries("x", "x\n- 1 fixed \\3 bugs"),
            vec![(Some(1), "fixed \\3 bugs".to_string(), Vec::new())]
        );
        // Placeholders are skipped.
        assert_eq!(
            valid_entries("x", "x\n- 1 wired the lexer\n- "),
            vec![(Some(1), "wired the lexer".to_string(), Vec::new())]
        );
    }

    #[test]
    fn rejects_bad_bullets() {
        // A numbered list rejects a later unnumbered bullet.
        let missing = lex_bullets("x", "x\n- 1 ok\n- wired the lexer")
            .expect_err("missing number");
        assert!(
            missing.message.contains("start each Work Log bullet"),
            "{}",
            missing.message
        );
        assert!(
            missing.message.contains("numbered all or none"),
            "{}",
            missing.message
        );
        let not_worked =
            lex_bullets("x1", "x1\n- 2 foo").expect_err("not worked");
        assert!(
            not_worked.message.contains("isn't worked by `x1`"),
            "{}",
            not_worked.message
        );
        let dropped = lex_bullets("x~2", "x~2\n- 2 foo").expect_err("dropped");
        assert!(
            dropped.message.contains("is dropped by `~2`"),
            "{}",
            dropped.message
        );
        let zero = lex_bullets("x", "x\n- 0 foo").expect_err("zero");
        assert!(zero.message.contains("start at 1"), "{}", zero.message);
        let block = lex_bullets("x", "x\n- 1 see [[bob#^web-capture]]")
            .expect_err("block link");
        assert!(
            block.message.contains("can't contain the block link"),
            "{}",
            block.message
        );
        let fence = lex_bullets("x", "x\n- 1 ```rust").expect_err("fence");
        assert!(
            fence.message.contains("can't start with a code fence"),
            "{}",
            fence.message
        );
        let detail_block = lex_bullets("x", "x\n- 1 ok\n  - ![[bob#^x]]")
            .expect_err("detail block");
        assert!(
            detail_block
                .message
                .contains("can't contain the block link"),
            "{}",
            detail_block.message
        );
    }

    #[test]
    fn reports_dangling() {
        match lex_bullets("x", "x\n- 1").expect("dangling") {
            CloseLogLexed { entries, dangling } => {
                assert!(entries.is_empty());
                assert_eq!(dangling.len(), 1);
                assert_eq!(dangling[0].index, Some(1));
            }
        }
    }

    fn lex_inline(
        close: &str,
        entry: &str,
    ) -> Result<CloseInlineLex, CloseLogError> {
        let (in_progress, park, complete, drop) = selection_lists(close);
        let tokens = tokenize_with_spans(entry);
        lex_close_inline_entry(
            &tokens,
            close,
            in_progress.as_deref(),
            &park,
            &complete,
            &drop,
        )
    }

    fn inline_entry(
        close: &str,
        entry: &str,
    ) -> (u32, Option<(usize, usize)>, String) {
        match lex_inline(close, entry).expect("valid inline entry") {
            CloseInlineLex::Entry {
                index,
                index_range,
                text,
                ..
            } => (
                index.expect("explicit non-wildcard test index"),
                index_range,
                text,
            ),
            CloseInlineLex::Dangling { .. } => {
                panic!("{close} {entry}: dangling")
            }
        }
    }

    #[test]
    fn default_log_index_covers_every_close_shape() {
        for (close, expected) in [
            ("x", Some(1)),
            ("x1,3,4", Some(1)),
            ("x2", Some(2)),
            ("x3,4", Some(3)),
            ("x*2", Some(2)),
            ("x0!2", Some(2)),
            ("x~1", None),
            ("x!2", Some(2)),
            ("x!2~3", Some(2)),
            ("x0", None),
            ("x0~2", None),
        ] {
            let (in_progress, park, complete, drop) = selection_lists(close);
            assert_eq!(
                default_log_index(
                    in_progress.as_deref(),
                    &park,
                    &complete,
                    &drop
                ),
                expected,
                "{close}"
            );
        }
        // A numbered worked task still supplies the positional suggestion
        // while preserving a separate drop list.
        match lex_bullets("x1~2", "x1~2\n- 1 ok\n- wired").expect_err("missing")
        {
            error => assert!(
                error.message.contains("- 1 wired"),
                "{}",
                error.message
            ),
        }
    }

    #[test]
    fn inline_entry_defaults_and_leading_numbers() {
        assert_eq!(
            inline_entry("x", "wired the lexer"),
            (1, None, "wired the lexer".to_string())
        );
        assert_eq!(
            inline_entry("x1,3,4", "3 boom"),
            (3, Some((0, 1)), "boom".to_string())
        );
        assert_eq!(
            inline_entry("x!2", "wired it"),
            (2, None, "wired it".to_string())
        );
        // Only the first token is an index; later numbers stay text.
        assert_eq!(
            inline_entry("x", "1 3 bugs fixed"),
            (1, Some((0, 1)), "3 bugs fixed".to_string())
        );
        // Markers stay literal; wikilinks are allowed.
        assert_eq!(
            inline_entry("x", "moved @@inbox s:3"),
            (1, None, "moved @@inbox s:3".to_string())
        );
        assert_eq!(
            inline_entry("x", "see [[Design notes]]"),
            (1, None, "see [[Design notes]]".to_string())
        );
        // A trailing adjust token with no start/close before it stays text.
        assert_eq!(
            inline_entry("x", "got a +1"),
            (1, None, "got a +1".to_string())
        );
        // Tabs and Unicode whitespace-normalize with exact ranges.
        match lex_inline("x", "wired\tthé lexer").expect("unicode") {
            CloseInlineLex::Entry {
                text, text_range, ..
            } => {
                assert_eq!(text, "wired thé lexer");
                assert_eq!(text_range, (0, "wired\tthé lexer".len()));
            }
            CloseInlineLex::Dangling { .. } => panic!("dangling"),
        }
    }

    #[test]
    fn inline_entry_reports_diagnostics_in_order() {
        // Reorder: leading operators move to the end.
        let reorder = lex_inline("x", "= wired").expect_err("reorder");
        assert!(
            reorder.message.contains("`x wired =`"),
            "{}",
            reorder.message
        );
        assert_eq!(reorder.range, (0, 1));
        // Stray marker.
        let stray = lex_inline("x", "- wired the lexer").expect_err("stray");
        assert!(
            stray.message.contains("drop the stray `-`"),
            "{}",
            stray.message
        );
        // No-spaces join with the escape.
        let nospace = lex_inline("x", "!2 shipped").expect_err("no-spaces");
        assert!(nospace.message.contains("(`x!2`)"), "{}", nospace.message);
        assert!(
            nospace.message.contains("`x 1 !2 shipped`"),
            "{}",
            nospace.message
        );
        // Bad numbers (the spaceless join must not lex, else the
        // no-spaces hint wins first).
        let zero = lex_inline("x", "00 foo").expect_err("zero");
        assert!(zero.message.contains("start at 1"), "{}", zero.message);
        // Not worked with the escape.
        let worked = lex_inline("x1", "2 foo").expect_err("not worked");
        assert!(
            worked.message.contains("isn't worked by `x1`"),
            "{}",
            worked.message
        );
        assert!(
            worked.message.contains("`x1 1 2 foo`"),
            "{}",
            worked.message
        );
        // No default.
        let none = lex_inline("x0", "wired it").expect_err("no default");
        assert!(none.message.contains("works no task"), "{}", none.message);
        // Task Link ending.
        let link = lex_inline("x", "^bob:ready=").expect_err("link");
        assert!(
            link.message.contains("can't end with the Task Link"),
            "{}",
            link.message
        );
        // Block link and fence say entry, not bullet.
        let block =
            lex_inline("x", "see [[bob#^web-capture]]").expect_err("block");
        assert!(
            block.message.contains("a Work Log entry can't contain"),
            "{}",
            block.message
        );
        let fence = lex_inline("x", "```rust").expect_err("fence");
        assert!(
            fence.message.contains("a Work Log entry can't start"),
            "{}",
            fence.message
        );
    }

    #[test]
    fn inline_entry_reports_dangling() {
        match lex_inline("x", "2").expect("dangling") {
            CloseInlineLex::Dangling { index, index_range } => {
                assert_eq!(index, Some(2));
                assert_eq!(index_range, (0, 1));
            }
            CloseInlineLex::Entry { .. } => panic!("entry"),
        }
        // Loggability wins over dangling, as for bullets.
        let bad = lex_inline("x1", "2").expect_err("not worked");
        assert!(bad.message.contains("isn't worked by"), "{}", bad.message);
    }

    fn positional_entries(close: &str, draft: &str) -> Vec<CloseLogEntryLex> {
        let CloseLogLexed { entries, dangling } =
            lex_bullets(close, draft).expect("valid bullets");
        assert!(dangling.is_empty(), "unexpected dangling");
        entries
    }

    #[test]
    fn unnumbered_bullets_resolve_positionally_in_selection_mode() {
        // The user's example: identical to the numbered form, with no
        // index ranges.
        let entries = positional_entries("x3,4", "x3,4\n- foo bar\n- baz bam");
        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.index, entry.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(Some(3), "foo bar"), (Some(4), "baz bam"),]
        );
        assert!(
            entries.iter().all(|entry| entry.index_range.is_none()),
            "no index spans"
        );
        // A single worked task takes every bullet.
        assert_eq!(
            positional_entries("x2", "x2\n- a\n- b")
                .iter()
                .map(|entry| entry.index)
                .collect::<Vec<_>>(),
            vec![Some(2), Some(2)]
        );
        // Unions resolve in ascending order.
        assert_eq!(
            positional_entries("x1!3", "x1!3\n- a\n- b")
                .iter()
                .map(|entry| entry.index)
                .collect::<Vec<_>>(),
            vec![Some(1), Some(3)]
        );
        assert_eq!(
            positional_entries("x1*2", "x1*2\n- a\n- b")
                .iter()
                .map(|entry| entry.index)
                .collect::<Vec<_>>(),
            vec![Some(1), Some(2)]
        );
        // A single bullet logs to the first worked task.
        assert_eq!(
            positional_entries("x3,4", "x3,4\n- a")
                .iter()
                .map(|entry| entry.index)
                .collect::<Vec<_>>(),
            vec![Some(3)]
        );
        // Details attach to positional entries.
        let entries =
            positional_entries("x1,2", "x1,2\n- foo\n  - chose a lexer\n- bar");
        assert_eq!(entries[0].index, Some(1));
        assert_eq!(entries[0].details, vec!["chose a lexer".to_string()]);
        assert_eq!(entries[1].index, Some(2));
        // A lone leading number is always a task number.
        let entries = positional_entries("x", "x\n- 2 bugs fixed");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].index, Some(2));
        assert_eq!(entries[0].text, "bugs fixed");
    }

    #[test]
    fn unnumbered_bullets_resolve_for_explicit_lists() {
        let entries = positional_entries("x", "x\n- foo");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].index, None);
        assert_eq!(entries[0].index_range, None);
        assert_eq!(entries[0].text, "foo");

        let entries = positional_entries("x!2", "x!2\n- foo");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].index, Some(2));
        assert_eq!(entries[0].text, "foo");

        let no_work = lex_bullets("x~2", "x~2\n- foo")
            .expect_err("drop-only close has no worked task");
        assert!(no_work.message.contains("works no task"), "{no_work:?}");
    }

    #[test]
    fn not_worked_suggestions_keep_complete_and_drop_lists() {
        let error = lex_bullets("x!2~3", "x!2~3\n- 1 note")
            .expect_err("task 1 is not worked");
        assert!(error.message.contains("`x1!2~3`"), "{error:?}");
        assert!(error.message.contains("`x!1,2~3`"), "{error:?}");
    }

    #[test]
    fn unnumbered_bullets_report_lexical_failures() {
        // Too many: the message names the close, the counts, and the fix;
        // the range covers the first excess bullet's text.
        let too_many =
            lex_bullets("x3,4", "x3,4\n- a\n- b\n- c").expect_err("too many");
        assert!(
            too_many.message.contains(
                "`x3,4` works 2 tasks (3 and 4) but has 3 unnumbered Work Log bullets"
            ),
            "{}",
            too_many.message
        );
        assert!(too_many.message.contains("`- 3 c`"), "{}", too_many.message);
        assert_eq!(too_many.range, (15, 16));
        // None: `x0` works no task.
        let none = lex_bullets("x0", "x0\n- a").expect_err("no worked task");
        assert!(
            none.message.contains(
                "`x0` works no task, so its Work Log bullets have none to log to"
            ),
            "{}",
            none.message
        );
        assert!(none.message.contains("`x1`"), "{}", none.message);
        assert!(none.message.contains("`x0!1`"), "{}", none.message);
        assert_eq!(none.range, (5, 6));
    }

    #[test]
    fn mixed_numbering_fails_both_orders() {
        // Numbered list, later unnumbered bullet: the missing-number error
        // with the all-or-none rule.
        let missing = lex_bullets("x", "x\n- 1 a\n- b").expect_err("missing");
        assert!(
            missing.message.contains("start each Work Log bullet"),
            "{}",
            missing.message
        );
        assert!(
            missing.message.contains("numbered all or none"),
            "{}",
            missing.message
        );
        assert_eq!(missing.range, (10, 11));
        // Unnumbered list, later numbered bullet: the mixed-numbering
        // error on the index token, before any index or loggability check.
        let mixed = lex_bullets("x", "x\n- a\n- 2 b").expect_err("mixed");
        assert!(
            mixed.message.contains("numbered all or none"),
            "{}",
            mixed.message
        );
        assert!(
            mixed.message.contains("to log text that starts with `2`"),
            "{}",
            mixed.message
        );
        assert!(mixed.message.contains("`- 1 2 b`"), "{}", mixed.message);
        assert_eq!(mixed.range, (8, 9));
        // The mixed check wins over a bad number on that bullet.
        let zero = lex_bullets("x", "x\n- a\n- 0 b").expect_err("mixed zero");
        assert!(
            zero.message.contains("numbered all or none"),
            "{}",
            zero.message
        );
    }

    #[test]
    fn positional_entries_carry_their_typed_position() {
        let lexed = lex_bullets("x", "x\n- foo\n- bar").expect("valid bullets");
        let entries = log_entries_from_lex(&lexed.entries);
        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.index, entry.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(None, "foo"), (None, "bar")]
        );
        assert_eq!(
            entries[0].origin,
            CloseLogOrigin::PositionalBullet { position: 1 }
        );
        assert_eq!(
            entries[1].origin,
            CloseLogOrigin::PositionalBullet { position: 2 }
        );
        // Selection-mode unnumbered bullets resolve an index lexically but
        // keep the positional origin with the 1-based typed position.
        let lexed =
            lex_bullets("x1,2", "x1,2\n- foo\n- bar").expect("valid bullets");
        assert_eq!(
            lexed
                .entries
                .iter()
                .map(|entry| (entry.index, entry.index_range))
                .collect::<Vec<_>>(),
            vec![(Some(1), None), (Some(2), None)]
        );
        let entries = log_entries_from_lex(&lexed.entries);
        assert_eq!(
            entries.iter().map(|entry| entry.index).collect::<Vec<_>>(),
            vec![Some(1), Some(2)]
        );
        assert_eq!(
            entries[0].origin,
            CloseLogOrigin::PositionalBullet { position: 1 }
        );
        assert_eq!(
            entries[1].origin,
            CloseLogOrigin::PositionalBullet { position: 2 }
        );
        // Numbered entries keep the bullet origin.
        let lexed = lex_bullets("x1,2", "x1,2\n- 1 foo\n- 2 bar")
            .expect("valid bullets");
        let entries = log_entries_from_lex(&lexed.entries);
        assert_eq!(entries[0].origin, CloseLogOrigin::Bullet);
        assert_eq!(entries[1].origin, CloseLogOrigin::Bullet);
        assert_eq!(
            entries.iter().map(|entry| entry.index).collect::<Vec<_>>(),
            vec![Some(1), Some(2)]
        );
    }

    #[test]
    fn assign_log_positions_follows_the_assignment_rule() {
        use super::PositionalLogError;
        assert_eq!(assign_log_positions(&[], 0), Ok(vec![]));
        assert_eq!(
            assign_log_positions(&[], 2),
            Err(PositionalLogError::NoWorkedTask)
        );
        assert_eq!(assign_log_positions(&[2], 2), Ok(vec![2, 2]));
        assert_eq!(assign_log_positions(&[1, 3], 2), Ok(vec![1, 3]));
        assert_eq!(assign_log_positions(&[1, 2], 1), Ok(vec![1]));
        assert_eq!(assign_log_positions(&[3, 4], 2), Ok(vec![3, 4]));
        assert_eq!(
            assign_log_positions(&[3, 4], 3),
            Err(PositionalLogError::TooManyBullets { worked: 2 })
        );
        assert_eq!(assign_log_positions(&[1, 2, 3], 3), Ok(vec![1, 2, 3]));
    }

    #[test]
    fn first_bullet_kind_detection_skips_placeholders() {
        use super::super::draft::split_physical_lines;
        use super::super::model::ItemLine;
        fn child_lines(draft: &str) -> Vec<ItemLine<'_>> {
            split_physical_lines(draft)
                .into_iter()
                .enumerate()
                .map(|(index, raw)| ItemLine {
                    raw,
                    line_number: index + 1,
                })
                .collect()
        }
        let lines = child_lines("x\n- \n- foo");
        assert!(close_first_bullet_is_unnumbered(&lines[1..]));
        let lines = child_lines("x\n- \n- 1 foo");
        assert!(!close_first_bullet_is_unnumbered(&lines[1..]));
        let lines = child_lines("x");
        assert!(!close_first_bullet_is_unnumbered(&lines[1..]));
        let lines = child_lines("x\n- * foo\n- bar");
        assert!(close_first_bullet_is_unnumbered(&lines[1..]));
        let lines = child_lines("x\n- * foo\n- 1 bar");
        assert!(!close_first_bullet_is_unnumbered(&lines[1..]));
        let lines = child_lines("x\n- *\n- bar");
        assert!(close_first_bullet_is_unnumbered(&lines[1..]));
        let lines = child_lines("x\n- * foo");
        assert!(!close_first_bullet_is_unnumbered(&lines[1..]));
    }

    #[test]
    fn star_bullets_are_recognized_and_stay_unexpanded() {
        let entries = positional_entries("x", "x\n- * code review");
        assert_eq!(entries.len(), 1);
        assert!(entries[0].all);
        assert_eq!(entries[0].index, None);
        assert_eq!(entries[0].text, "code review");
        assert!(entries[0].index_range.is_some());
        // A `*` marker child with a `*` body token is still a star.
        let entries = positional_entries("x", "x\n* * foo");
        assert_eq!(entries.len(), 1);
        assert!(entries[0].all);
        assert_eq!(entries[0].text, "foo");
        // Glued forms stay ordinary unnumbered text.
        for draft in ["x\n- *foo", "x\n- *bold* x", "x\n- **x**"] {
            let entries = positional_entries("x", draft);
            assert_eq!(entries.len(), 1, "{draft}");
            assert!(!entries[0].all, "{draft}");
            assert_eq!(entries[0].index, None, "{draft}");
        }
        assert_eq!(positional_entries("x", "x\n- *foo")[0].text, "*foo");
        assert_eq!(
            positional_entries("x", "x\n- *bold* x")[0].text,
            "*bold* x"
        );
        assert_eq!(positional_entries("x", "x\n- **x**")[0].text, "**x**");
        // A leading number after the star is text.
        let entries = positional_entries("x", "x\n- * 2 bugs");
        assert!(entries[0].all);
        assert_eq!(entries[0].text, "2 bugs");
    }

    #[test]
    fn star_bullets_mix_with_either_list_kind() {
        let entries = positional_entries("x1,2,3", "x1,2,3\n- a\n- * b");
        assert_eq!(entries.len(), 2);
        assert!(!entries[0].all);
        assert_eq!(entries[0].index, Some(1));
        assert_eq!(entries[0].text, "a");
        assert!(entries[1].all);
        assert_eq!(entries[1].index, None);
        assert_eq!(entries[1].text, "b");
        let entries = positional_entries("x1,2,3", "x1,2,3\n- * b\n- a");
        assert!(entries[0].all);
        assert_eq!(entries[0].index, None);
        assert!(!entries[1].all);
        assert_eq!(entries[1].index, Some(1));
        let entries = positional_entries("x1,2,3", "x1,2,3\n- 1 a\n- * b");
        assert_eq!(entries[0].index, Some(1));
        assert!(!entries[0].all);
        assert!(entries[1].all);
        assert_eq!(entries[1].index, None);
        let entries =
            positional_entries("x1,2,3", "x1,2,3\n- 1 a\n- * b\n- 3 c");
        assert_eq!(entries[0].index, Some(1));
        assert!(entries[1].all);
        assert_eq!(entries[2].index, Some(3));
        // Mixed numbering still fires among non-star bullets.
        let missing =
            lex_bullets("x", "x\n- * skip\n- 1 a\n- b").expect_err("missing");
        assert!(
            missing.message.contains("numbered all or none"),
            "{}",
            missing.message
        );
        let mixed =
            lex_bullets("x", "x\n- * skip\n- a\n- 2 b").expect_err("mixed");
        assert!(
            mixed.message.contains("numbered all or none"),
            "{}",
            mixed.message
        );
        // Too-many counts only unnumbered bullets.
        let too_many =
            lex_bullets("x1,2,3", "x1,2,3\n- a\n- b\n- c\n- d\n- * e")
                .expect_err("too many");
        assert!(
            too_many
                .message
                .contains("has 4 unnumbered Work Log bullets"),
            "{}",
            too_many.message
        );
        assert!(too_many.message.contains("`- 1 d`"), "{}", too_many.message);
    }

    #[test]
    fn star_bullets_carry_details_and_dangle() {
        let entries = positional_entries(
            "x",
            "x\n- * code review\n  - cleaned the lexer",
        );
        assert!(entries[0].all);
        assert_eq!(entries[0].details, vec!["cleaned the lexer".to_string()]);
        match lex_bullets("x", "x\n- *").expect("dangling star") {
            CloseLogLexed { entries, dangling } => {
                assert!(entries.is_empty());
                assert_eq!(dangling.len(), 1);
                assert_eq!(dangling[0].index, None);
            }
        }
        match lex_bullets("x", "x\n- *\n  - dropped").expect("dangling details")
        {
            CloseLogLexed { entries, dangling } => {
                assert!(entries.is_empty());
                assert_eq!(dangling.len(), 1);
                assert_eq!(dangling[0].index, None);
            }
        }
    }

    #[test]
    fn star_bullets_report_selection_mode_failures() {
        let none =
            lex_bullets("x0", "x0\n- * foo").expect_err("no worked task");
        assert!(
            none.message.contains(
                "`x0` works no task, so its Work Log bullets have none to log to"
            ),
            "{}",
            none.message
        );
        let covered = lex_bullets("x2", "x2\n- a\n- * b").expect_err("covered");
        assert_eq!(
            covered.message,
            "every task `x2` works (1 task: 2) already has its own Work Log entry, so `- *` has no task left to log to; drop the `- *` bullet"
        );
        // The diagnostic points at the star token.
        let draft = "x2\n- a\n- * b";
        let star_at = draft.find('*').expect("star");
        assert_eq!(covered.range, (star_at, star_at + 1));
    }

    #[test]
    fn log_entries_from_lex_marks_star_origin() {
        let lexed =
            lex_bullets("x", "x\n- foo\n- * bar").expect("valid bullets");
        let entries = log_entries_from_lex(&lexed.entries);
        assert!(!entries[0].all);
        assert_eq!(
            entries[0].origin,
            CloseLogOrigin::PositionalBullet { position: 1 }
        );
        assert!(entries[1].all);
        assert_eq!(entries[1].index, None);
        assert_eq!(
            entries[1].origin,
            CloseLogOrigin::StarBullet { position: 2 }
        );
        let lexed =
            lex_bullets("x1,2", "x1,2\n- 1 foo\n- * bar").expect("valid");
        let entries = log_entries_from_lex(&lexed.entries);
        assert_eq!(entries[0].origin, CloseLogOrigin::Bullet);
        assert_eq!(
            entries[1].origin,
            CloseLogOrigin::StarBullet { position: 2 }
        );
        assert!(entries[1].all);
    }
}
