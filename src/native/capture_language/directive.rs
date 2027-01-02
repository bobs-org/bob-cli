//! Offset-preserving `%` directive lexer.
//!
//! Directives sit at either edge of any physical line of an item, with only
//! other markers between the token and that edge. The lexer is the sole
//! recognizer of `%` spellings: item directives (`%c[N][!][*]`,
//! `%c:<name>[!]`, `%n`, `%t`, `%l`) and task directives (`%s` / `%s<N>`,
//! `%p` / `%p<N>`, `%z<when>`, `%f` / `%f0`, `%o:<tag>`). Every other `%…`
//! token at an edge is unknown, and a bare `%` is incomplete. Task
//! occurrences never enter item-wide [`resolve`].
//!
//! The lexer stays config-free: `%o:<tag>` yields the raw typed name, and
//! the line layer resolves it against the task-tag catalog.

use super::dependencies::{
    is_trailing_transparent, protected_ranges, scan_line_blocked_tasks,
    scan_line_dependencies, ScannedDependency,
};
use super::editor_model::{DiagnosticRewrite, SpanKind};
use super::editor_parse::tokenize_line_with_spans;
use super::model::{
    CaptureItem, ClipRequest, ClipSource, RawLine, TaskTagIntent, TaskTagName,
    TerminalMarkers, Token,
};
use super::relations::scan_line_relations;
use super::relations::ScannedRelation;
use super::snooze::SnoozeIntent;
use crate::native::{capture_clip::ClipPinName, task_tag_policy, task_tags};
use std::num::NonZeroUsize;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirectiveScope {
    Item,
    Content,
    Task,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DirectiveSpec {
    pub(crate) token: &'static str,
    pub(crate) name: &'static str,
    pub(crate) summary: &'static str,
    pub(crate) duplicate_label: &'static str,
    pub(crate) scope: DirectiveScope,
}

const DIRECTIVE_SPECS: &[DirectiveSpec] = &[
    DirectiveSpec {
        token: "%c",
        name: "Clip",
        summary: "Paste clipboard content",
        duplicate_label: "directive (%c)",
        scope: DirectiveScope::Content,
    },
    DirectiveSpec {
        token: "%n",
        name: "Pomodoro note",
        summary: "Add a note to a Pomodoro",
        duplicate_label: "directive (%n)",
        scope: DirectiveScope::Item,
    },
    DirectiveSpec {
        token: "%t",
        name: "Template",
        summary: "Expand this draft once per row",
        duplicate_label: "directive (%t)",
        scope: DirectiveScope::Item,
    },
    DirectiveSpec {
        token: "%l",
        name: "Listen",
        summary: "Queue this URL with companion audio",
        duplicate_label: "directive (%l)",
        scope: DirectiveScope::Item,
    },
    DirectiveSpec {
        token: "%s",
        name: "Schedule",
        summary: "Defer by days",
        duplicate_label: "directive (%s)",
        scope: DirectiveScope::Task,
    },
    DirectiveSpec {
        token: "%z",
        name: "Snooze",
        summary: "Later today",
        duplicate_label: "directive (%z)",
        scope: DirectiveScope::Task,
    },
    DirectiveSpec {
        token: "%p",
        name: "Priority",
        summary: "Set a priority level",
        duplicate_label: "directive (%p)",
        scope: DirectiveScope::Task,
    },
    DirectiveSpec {
        token: "%f",
        name: "Fresh",
        summary: "Mark fresh Next or Ready",
        duplicate_label: "directive (%f)",
        scope: DirectiveScope::Task,
    },
    DirectiveSpec {
        token: "%o",
        name: "Tag",
        summary: "Add a tag to this task",
        duplicate_label: "directive (%o:<tag>)",
        scope: DirectiveScope::Task,
    },
];

pub(crate) fn registry() -> &'static [DirectiveSpec] {
    DIRECTIVE_SPECS
}

fn token_matches(spec: &DirectiveSpec, token: &str) -> bool {
    match spec.token {
        "%c" => parse_clip_token(token).is_some(),
        "%s" | "%p" | "%z" | "%f" | "%o" => {
            token == spec.token || token.starts_with(spec.token)
        }
        _ => token == spec.token,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Directives {
    pub(crate) clip: Option<ClipRequest>,
    pub(crate) note: bool,
    pub(crate) template: bool,
    pub(crate) listen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DirectiveOccurrence {
    Complete {
        kind: DirectiveKind,
        span: Range<usize>,
    },
    Incomplete {
        span: Range<usize>,
    },
    Unknown {
        span: Range<usize>,
        raw: String,
    },
    Invalid {
        span: Range<usize>,
        raw: String,
        message: String,
        rewrite: Option<String>,
        /// Diagnostic code: `unknown_directive` for malformed spellings,
        /// `retired_agent_marker` for the retired `%a`.
        code: &'static str,
    },
    Escaped {
        span: Range<usize>,
    },
}

/// `TaskTag` writes `#<name>` onto the new task its line creates. Grammar
/// 50 spells it `%o:<name>`; `name` is the raw typed name, resolved against
/// the task-tag catalog by the line layer. `name: None` is the incomplete
/// form: bare `%o` (`bare: true`, which gets the `%o:off` transition
/// rewrite) or `%o:` (`bare: false`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DirectiveKind {
    Clip {
        request: ClipRequest,
    },
    Note,
    Template,
    Listen,
    Schedule {
        offset: u64,
    },
    Priority {
        level: u64,
    },
    Snooze {
        raw: String,
    },
    Fresh {
        ready: bool,
    },
    TaskTag {
        name: Option<TaskTagName>,
        bare: bool,
    },
    /// Exact unescaped `%sase:` tail consuming remainder of the line verbatim.
    SaseSet {
        delimiter_end: usize,
        payload_start: usize,
    },
    /// Standalone unescaped `%sase!` clear marker.
    SaseClear,
    /// Bare incomplete `%sa` / `%sas` / `%sase` token before `:` or `!`.
    SaseIncomplete,
}

/// Raw `%sase:` delimiter and verbatim tail bounds discovered on one line body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawSaseTail {
    pub(crate) delimiter_start: usize,
    pub(crate) delimiter_end: usize,
    pub(crate) payload_start: usize,
    pub(crate) line_end: usize,
}

/// Scan one physical line body for exact unescaped `%sase:` at a token boundary
/// outside protected Markdown (`[[...]]` and `` `...` ``). Consumes the
/// remainder of that physical line verbatim after at most one separating space.
pub(crate) fn scan_sase_tail_in_line(
    body: &str,
    base: usize,
) -> Option<RawSaseTail> {
    let protected = protected_ranges(body);
    let bytes = body.as_bytes();
    let mut index = 0usize;
    while index < body.len() {
        let at_boundary = index == 0
            || body[..index]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        if at_boundary
            && body[index..].starts_with("%sase:")
            && !overlaps_any(&protected, index, index + 6)
        {
            let payload_rel = if bytes.get(index + 6) == Some(&b' ') {
                index + 7
            } else {
                index + 6
            };
            return Some(RawSaseTail {
                delimiter_start: base + index,
                delimiter_end: base + index + 6,
                payload_start: base + payload_rel,
                line_end: base + body.len(),
            });
        }
        let ch = body[index..].chars().next().expect("valid utf8 boundary");
        index += ch.len_utf8();
    }
    None
}

impl DirectiveOccurrence {
    pub(crate) fn span(&self) -> &Range<usize> {
        match self {
            Self::Complete { span, .. }
            | Self::Incomplete { span }
            | Self::Unknown { span, .. }
            | Self::Invalid { span, .. }
            | Self::Escaped { span } => span,
        }
    }

    pub(crate) fn is_marker(&self) -> bool {
        !matches!(self, Self::Escaped { .. })
    }

    pub(crate) fn clip_request(&self) -> Option<ClipRequest> {
        match self {
            Self::Complete {
                kind: DirectiveKind::Clip { request },
                ..
            } => Some(request.clone()),
            _ => None,
        }
    }
}

/// True when a whitespace-delimited token is claimed as a `%` directive
/// (complete, incomplete, unknown, invalid, or escaped) at an item edge.
pub(crate) fn is_directive_token(text: &str) -> bool {
    text.starts_with('%')
        || text
            .strip_prefix('\\')
            .is_some_and(|rest| rest.starts_with('%'))
}

pub(crate) fn incomplete_directive_error() -> String {
    format!("`%` is incomplete: add a directive ({}), or write `\\%` to keep a literal `%`", directive_list())
}

pub(crate) fn unknown_directive_error(token: &str) -> String {
    format!("`{token}` is not a capture directive; write {}, or `\\{token}` to keep the text", directive_list())
}

fn directive_list() -> String {
    registry()
        .iter()
        .map(|spec| match spec.token {
            BARE_TASK_TAG_TOKEN => format!("`{TASK_TAG_PREFIX}<tag>`"),
            token => format!("`{token}`"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn directive_not_applicable_error() -> String {
    "`%l` queues companion audio for a bare URL".to_string()
}

pub(crate) fn template_directive_misplaced_error() -> String {
    "`%t` marks the first item as the template".to_string()
}

/// A whole `%c…` token as the grammar reads it: the one recognizer behind
/// the lexer, duplicate checks, stripping, spans, templates, completion,
/// and rewrites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClipToken {
    /// `%c[N][!][*]`, or a saved clip's `%c:<name>[!]`.
    Complete(ClipRequest),
    /// Only counts, `!`, and `*` follow `%c`, but not as one count, one `!`,
    /// then one `*`; or a `:` does, but not as one saved clip's name then one
    /// `!`.
    Invalid {
        message: String,
        rewrite: Option<String>,
    },
}

/// Read a whole token as a clip directive. `None` for any other word,
/// including `%clip`. A saved clip is recognized by the shape of its name;
/// nothing here looks for its file.
pub(crate) fn parse_clip_token(token: &str) -> Option<ClipToken> {
    let rest = token.strip_prefix("%c")?;
    if let Some(rest) = rest.strip_prefix(':') {
        return Some(parse_pin_token(token, rest));
    }
    if !rest
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'!' | b'*'))
    {
        return None;
    }
    let as_file = rest.contains('!');
    let starred = rest.contains('*');
    let mut counts = rest.split(['!', '*']).filter(|part| !part.is_empty());
    let digits = counts.next();
    if counts.next().is_some() {
        // `%c3!4` names two counts; neither is the obvious one to keep.
        let example = if starred { "%c3*" } else { "%c3!" };
        return Some(ClipToken::Invalid {
            message: clip_order_error(token, example, starred),
            rewrite: None,
        });
    }
    let request = match digits {
        None => ClipRequest::current(),
        Some(digits) => {
            let count = digits
                .parse::<usize>()
                .ok()
                .and_then(NonZeroUsize::new)
                .filter(|_| !digits.starts_with('0'));
            let Some(count) = count else {
                return Some(ClipToken::Invalid {
                    message: invalid_clip_count_error(
                        token, digits, as_file, starred,
                    ),
                    rewrite: None,
                });
            };
            ClipRequest::from_count(count)
        }
    }
    .with_as_file(as_file);
    let request = if starred { request.pending() } else { request };
    // Accept the canonical order, plus the `%c1` spellings of one value.
    let ordered = rest
        == format!("{}{}", digits.unwrap_or(""), {
            match (as_file, starred) {
                (true, true) => "!*",
                (true, false) => "!",
                (false, true) => "*",
                (false, false) => "",
            }
        });
    if !ordered {
        let replacement = request.token();
        return Some(ClipToken::Invalid {
            message: clip_order_error(token, &replacement, starred),
            rewrite: Some(replacement),
        });
    }
    Some(ClipToken::Complete(request))
}

/// Read `token`, whose text after `%c:` is `rest`, as a saved clip.
fn parse_pin_token(token: &str, rest: &str) -> ClipToken {
    let name = rest.trim_end_matches(['!', '*']);
    let marks = &rest[name.len()..];
    let Some(pin) = ClipPinName::parse(name) else {
        let message = if name.is_empty() {
            format!(
                "`{token}` names no saved clip: type `%c*` to save this clip and use it here"
            )
        } else {
            format!(
                "`{token}` is not a saved clip's name: type `%c*` to save this clip and use it here"
            )
        };
        return ClipToken::Invalid {
            message,
            rewrite: None,
        };
    };
    let request = ClipRequest::pinned(pin).with_as_file(marks.contains('!'));
    let replacement = request.token();
    let message = match marks {
        "" | "!" => return ClipToken::Complete(request),
        _ if marks.contains('*') => format!(
            "`{token}` is invalid: a saved clip takes no `*` (`{replacement}`)"
        ),
        _ => format!(
            "`{token}` is invalid: write one `!` after the name (`{replacement}`)"
        ),
    };
    ClipToken::Invalid {
        message,
        rewrite: Some(replacement),
    }
}

/// Order copy for `token`; `starred` adds where the typed `*` belongs.
fn clip_order_error(token: &str, replacement: &str, starred: bool) -> String {
    let order = if starred {
        "one `!`, then one `*`"
    } else {
        "then one `!`"
    };
    format!("`{token}` is invalid: write the count, {order} (`{replacement}`)")
}

/// Whether a whole token is a well-formed `%c[N][!]*`.
pub(crate) fn is_pending_clip_token(token: &str) -> bool {
    matches!(
        parse_clip_token(token),
        Some(ClipToken::Complete(request)) if request.is_pending()
    )
}

/// Why a complete `%c[N][!]*` can't be captured: the star asked for text
/// while drafting, so capture never reads a later clipboard for it.
pub(crate) fn clip_not_expanded_error(token: &str) -> String {
    format!(
        "`{token}` isn't expanded yet: retype the star to expand it now, or remove it to read the clipboard at capture"
    )
}

pub(crate) const CLIP_NOT_EXPANDED_CODE: &str = "clip_not_expanded";

/// Count copy for `token`, whose digit run is `digits`; `as_file` and
/// `starred` keep the typed `!` and `*` in the examples.
fn invalid_clip_count_error(
    token: &str,
    digits: &str,
    as_file: bool,
    starred: bool,
) -> String {
    let file = if as_file { "!" } else { "" };
    let star = if starred { "*" } else { "" };
    if digits.starts_with('0') && digits.len() > 1 {
        let rest = digits.trim_start_matches('0');
        let example = if rest.is_empty() { "3" } else { rest };
        return format!(
            "`{token}` is invalid: don't pad the count with zeros (`%c{example}{file}{star}`)"
        );
    }
    format!(
        "`{token}` is invalid: `%c` reads the clipboard once; `%c3` reads three values"
    )
}

pub(crate) fn clip_not_read_error() -> String {
    "`%c` reads the clipboard, but --no-clip forbids reading it: drop --no-clip, or write `\\%c` to keep the text"
        .to_string()
}

/// Scan one physical line for edge `%` directives. Child bullet prefixes
/// are excluded from edge checks; returned ranges stay absolute.
#[allow(dead_code)]
pub(crate) fn scan_line(line: &str, base: usize) -> Vec<DirectiveOccurrence> {
    scan_line_inner(line, base, None)
}

/// `child_cap` is `None` for an item line and, for an authored child
/// line, the deepest level whose bullet prefix leaves the edge checks.
fn scan_line_inner(
    line: &str,
    base: usize,
    child_cap: Option<u8>,
) -> Vec<DirectiveOccurrence> {
    scan_line_with_sase(line, base, child_cap, false)
}

pub(crate) fn scan_line_with_sase(
    line: &str,
    base: usize,
    child_cap: Option<u8>,
    sase_blocks: bool,
) -> Vec<DirectiveOccurrence> {
    let scan = LineEdgeScan::new_with_sase(line, child_cap, sase_blocks);
    let shift = base + scan.body_start;
    let LineEdgeScan {
        body,
        candidates,
        allowed,
        ..
    } = scan;
    candidates
        .into_iter()
        .filter_map(|mut candidate| {
            if !candidate.is_at_edge(body, &allowed) {
                return None;
            }
            shift_occurrence(&mut candidate.occurrence, shift);
            Some(candidate.occurrence)
        })
        .collect()
}

/// One physical line's edge scan, shared by the lexer and the mixed-order
/// guard: the line's body (child bullet prefix excluded), its `%`
/// candidates in line order, and every range an edge run may cross.
/// Offsets are body-relative.
struct LineEdgeScan<'l> {
    body_start: usize,
    body: &'l str,
    protected: Vec<(usize, usize)>,
    candidates: Vec<Candidate>,
    allowed: Vec<Range<usize>>,
}

impl<'l> LineEdgeScan<'l> {
    fn new(line: &'l str, child_cap: Option<u8>) -> Self {
        Self::new_with_sase(line, child_cap, false)
    }

    fn new_with_sase(
        line: &'l str,
        child_cap: Option<u8>,
        sase_blocks: bool,
    ) -> Self {
        let (body_start, body) = match child_cap {
            Some(max_level) => authored_body(line, max_level),
            None => (0, line),
        };
        let sase_tail = if sase_blocks {
            scan_sase_tail_in_line(body, 0)
        } else {
            None
        };
        let prefix = match sase_tail {
            Some(tail) => &body[..tail.delimiter_start],
            None => body,
        };
        let protected = protected_ranges(prefix);
        let dependency_scans = scan_line_dependencies(prefix, 0)
            .into_iter()
            .chain(scan_line_blocked_tasks(prefix, 0))
            .collect::<Vec<_>>();
        let relation_scans = scan_line_relations(prefix, 0);
        let modifier_protected = dependency_scans
            .iter()
            .map(|scan| scan.start()..scan.end())
            .chain(relation_scans.iter().map(|scan| scan.start()..scan.end()))
            .collect::<Vec<_>>();

        let mut candidates = Vec::new();
        for (start, end) in whitespace_tokens(prefix) {
            let token = &prefix[start..end];
            if !is_directive_token(token)
                || overlaps_any(&protected, start, end)
                || modifier_protected
                    .iter()
                    .any(|span| span.start < end && start < span.end)
            {
                continue;
            }
            candidates.push(Candidate {
                occurrence: classify_token_with_sase(
                    token,
                    start..end,
                    sase_blocks,
                ),
                edge_start: start,
                edge_end: end,
            });
        }
        if let Some(tail) = sase_tail {
            candidates.push(Candidate {
                occurrence: DirectiveOccurrence::Complete {
                    kind: DirectiveKind::SaseSet {
                        delimiter_end: tail.delimiter_end,
                        payload_start: tail.payload_start,
                    },
                    span: tail.delimiter_start..tail.line_end,
                },
                edge_start: tail.delimiter_start,
                edge_end: tail.line_end,
            });
        }

        let mut allowed = Vec::<Range<usize>>::new();
        for candidate in &candidates {
            allowed.push(candidate.edge_start..candidate.edge_end);
        }
        for (start, end) in whitespace_tokens(prefix) {
            if is_trailing_transparent(&prefix[start..end]) {
                allowed.push(start..end);
            }
        }
        for found in &dependency_scans {
            match found {
                ScannedDependency::Complete(entry) => {
                    allowed.push(entry.start..entry.end)
                }
                ScannedDependency::Partial { start, end, .. } => {
                    allowed.push(*start..*end)
                }
                _ => {}
            }
        }
        for found in &relation_scans {
            match found {
                ScannedRelation::Complete(entry) => {
                    allowed.push(entry.start..entry.end)
                }
                ScannedRelation::PartialTarget { start, end, .. }
                | ScannedRelation::PartialLabel { start, end, .. } => {
                    allowed.push(*start..*end)
                }
                ScannedRelation::Invalid(_)
                | ScannedRelation::Escaped { .. } => {}
            }
        }
        Self {
            body_start,
            body,
            protected,
            candidates,
            allowed,
        }
    }
}

fn overlaps_any(ranges: &[(usize, usize)], start: usize, end: usize) -> bool {
    ranges.iter().any(|(range_start, range_end)| {
        *range_start < end && start < *range_end
    })
}

struct Candidate {
    occurrence: DirectiveOccurrence,
    edge_start: usize,
    edge_end: usize,
}

impl Candidate {
    /// Whether only `allowed` ranges sit between this token and either
    /// edge of `body`.
    fn is_at_edge(&self, body: &str, allowed: &[Range<usize>]) -> bool {
        edge_run_is_transparent(body, 0, self.edge_start, allowed)
            || edge_run_is_transparent(body, self.edge_end, body.len(), allowed)
    }
}

fn classify_token(token: &str, span: Range<usize>) -> DirectiveOccurrence {
    classify_token_with_sase(token, span, false)
}

fn classify_token_with_sase(
    token: &str,
    span: Range<usize>,
    sase_blocks: bool,
) -> DirectiveOccurrence {
    if let Some(rest) = token.strip_prefix('\\')
        && rest.starts_with('%')
    {
        return DirectiveOccurrence::Escaped { span };
    }
    if token == "%" {
        return DirectiveOccurrence::Incomplete { span };
    }
    if sase_blocks {
        if token == "%sase!" {
            return DirectiveOccurrence::Complete {
                kind: DirectiveKind::SaseClear,
                span,
            };
        }
        if matches!(token, "%sa" | "%sas" | "%sase") {
            return DirectiveOccurrence::Complete {
                kind: DirectiveKind::SaseIncomplete,
                span,
            };
        }
        if token.starts_with("%sase!") {
            return invalid_directive_coded(
                token,
                span,
                super::sase_block::invalid_sase_clear_extra_error(token),
                super::sase_block::INVALID_SASE_BLOCK_CODE,
            );
        }
    }
    if let Some(spec) =
        registry().iter().find(|spec| token_matches(spec, token))
    {
        return match spec.token {
            "%c" => classify_clip(token, span),
            "%n" => DirectiveOccurrence::Complete {
                kind: DirectiveKind::Note,
                span,
            },
            "%t" => DirectiveOccurrence::Complete {
                kind: DirectiveKind::Template,
                span,
            },
            "%l" => DirectiveOccurrence::Complete {
                kind: DirectiveKind::Listen,
                span,
            },
            "%s" => classify_schedule(
                token,
                token.strip_prefix("%s").unwrap_or(""),
                span,
            ),
            "%p" => classify_priority(
                token,
                token.strip_prefix("%p").unwrap_or(""),
                span,
            ),
            "%z" => classify_snooze(
                token,
                token.strip_prefix("%z").unwrap_or(""),
                span,
            ),
            "%f" => classify_fresh(
                token,
                token.strip_prefix("%f").unwrap_or(""),
                span,
            ),
            "%o" => classify_task_tag(token, span),
            _ => unreachable!("registry token has a classifier"),
        };
    }
    if token == RETIRED_AGENT_TOKEN {
        return DirectiveOccurrence::Invalid {
            span,
            raw: token.to_string(),
            message: retired_agent_marker_error(),
            rewrite: Some(task_tag_token(task_tags::AGENT)),
            code: RETIRED_AGENT_MARKER_CODE,
        };
    }
    DirectiveOccurrence::Unknown {
        span,
        raw: token.to_string(),
    }
}

/// Classify a complete token through the capture grammar for completion's
/// dynamic value stage. The synthetic span keeps the result self-contained.
pub(crate) fn classify_completion_token(token: &str) -> DirectiveOccurrence {
    classify_token(token, 0..token.len())
}

/// Semantic family of one shared-lexer result. Completion uses this to keep
/// duplicate explanations local to the physical line under the cursor.
/// Task tags have no directive family: several distinct tags compose, and
/// the resolver keys their conflicts off catalog groups.
pub(crate) fn occurrence_family(
    occurrence: &DirectiveOccurrence,
) -> Option<&'static str> {
    match occurrence {
        DirectiveOccurrence::Complete { kind, .. } => match kind {
            DirectiveKind::Fresh { .. } => Some("fresh"),
            DirectiveKind::Schedule { .. } => Some("schedule"),
            DirectiveKind::Snooze { .. } => Some("snooze"),
            DirectiveKind::Priority { .. } => Some("priority"),
            _ => None,
        },
        DirectiveOccurrence::Invalid { code, raw, .. } => {
            if *code == super::sase_block::INVALID_SASE_BLOCK_CODE {
                None
            } else {
                task_directive_family(raw)
            }
        }
        DirectiveOccurrence::Unknown { raw, .. } => task_directive_family(raw),
        DirectiveOccurrence::Incomplete { .. }
        | DirectiveOccurrence::Escaped { .. } => None,
    }
}

/// Whether the physical line contains another recognized occurrence of a
/// task-directive family. Offsets are absolute UTF-8 byte ranges.
pub(crate) fn has_other_task_family_on_line(
    line: &str,
    base: usize,
    current: Range<usize>,
    family: &str,
) -> bool {
    scan_line(line, base).iter().any(|occurrence| {
        occurrence.span() != &current
            && occurrence_family(occurrence) == Some(family)
    })
}

/// The task-directive family a typed token belongs to, matched by prefix so
/// malformed spellings (`%s:3`) still find theirs. `%o:<tag>` has none.
pub(crate) fn task_directive_family(token: &str) -> Option<&'static str> {
    [
        ("%f", "fresh"),
        ("%s", "schedule"),
        ("%z", "snooze"),
        ("%p", "priority"),
    ]
    .into_iter()
    .find_map(|(prefix, family)| token.starts_with(prefix).then_some(family))
}

/// Capture's duplicate-marker teaching copy for a repeated task directive
/// family, shared with the completion menu's disabled rows.
pub(crate) fn duplicate_task_family_message(family: &str) -> Option<String> {
    let token = match family {
        "fresh" => "%f",
        "schedule" => "%s",
        "snooze" => "%z",
        "priority" => "%p",
        _ => return None,
    };
    Some(super::line::duplicate_marker_error(
        duplicate_label_for_token(token),
    ))
}

/// The resolver code for a strict task-tag refusal message. The line layer
/// reports strict refusals as plain messages, so capture recovers their
/// codes from the copy this module and `task_tag_policy` own.
pub(crate) fn task_tag_code_for_message(message: &str) -> Option<&'static str> {
    if message.starts_with(&format!("`{RETIRED_AGENT_TOKEN}` is now ")) {
        Some(RETIRED_AGENT_MARKER_CODE)
    } else if message.starts_with("`#agent_plan` is retired —")
        || message.starts_with("`#agent_research` is retired —")
    {
        Some(crate::native::agent_tags::RETIRED_AGENT_TAG)
    } else if message.contains(" needs a tag — write `%o:<tag>`") {
        Some(INCOMPLETE_TASK_TAG_CODE)
    } else if message.contains(" is not a configured tag — ") {
        Some(TAG_NOT_CONFIGURED_CODE)
    } else if message.contains(" names a tag Bob owns — ")
        || message.contains(" names a deprecated tag — ")
    {
        Some(TAG_BOB_OWNED_CODE)
    } else if message.starts_with("`%o:")
        && (message.contains(" tags — keep one")
            || message.contains(" already has the agent tag ")
            || message.contains(" keeps it on the clock — keep one")
            || message.contains(" makes it off-clock — keep one"))
    {
        Some(TAG_CONFLICT_CODE)
    } else {
        None
    }
}

/// The task-tag directive prefix: `%o:` then the tag name.
pub(crate) const TASK_TAG_PREFIX: &str = "%o:";

/// The bare grammar-49 spelling grammar 50 retires: `%o` alone is
/// incomplete and rewrites to `%o:off`.
pub(crate) const BARE_TASK_TAG_TOKEN: &str = "%o";

/// The task-tag prefix typed with the unshifted `;`. It is invalid in
/// capture (rewrites to `%o:`); the editor's `task_tag_colon` alias turns
/// a just-typed `;` into `:`, and the TAGS menu still opens on it.
pub(crate) const TASK_TAG_COLON_TYPO: &str = "%o;";

/// The retired grammar-49 agent directive.
const RETIRED_AGENT_TOKEN: &str = "%a";

/// Refusal code for the retired `%a`.
pub(crate) const RETIRED_AGENT_MARKER_CODE: &str = "retired_agent_marker";

/// Code for `%o` / `%o:` with no tag name: an editor need, a strict
/// refusal.
pub(crate) const INCOMPLETE_TASK_TAG_CODE: &str = "incomplete_task_tag";

/// Code for a `%o:<name>` the catalog does not list.
pub(crate) const TAG_NOT_CONFIGURED_CODE: &str = "tag_not_configured";

/// Code for a `%o:<name>` naming a tag Bob's own writers own.
pub(crate) const TAG_BOB_OWNED_CODE: &str = "tag_bob_owned";

/// Editor code for a `%o:<tag>` on an existing task whose item does
/// something a tag never shares an item with.
pub(crate) const TASK_TAG_NOT_APPLICABLE_CODE: &str = "task_tag_not_applicable";

/// Code for two tags from one conflict group on a line.
pub(crate) const TAG_CONFLICT_CODE: &str = "tag_conflict";

/// The directive token that writes `name`: `%o:<name>`.
pub(crate) fn task_tag_token(name: &str) -> String {
    format!("{TASK_TAG_PREFIX}{name}")
}

fn retired_agent_marker_error() -> String {
    format!(
        "`{RETIRED_AGENT_TOKEN}` is now `{}` — write `{}` to tag this task #agent",
        task_tag_token(task_tags::AGENT),
        task_tag_token(task_tags::AGENT),
    )
}

/// Strict refusal copy for an incomplete task tag. Bare `%o` names the
/// grammar-49 meaning it lost.
pub(crate) fn incomplete_task_tag_error(token: &str) -> String {
    format!(
        "`{token}` needs a tag — write `{TASK_TAG_PREFIX}<tag>` (`{}` keeps a task off the clock)",
        task_tag_token(task_tags::OFF)
    )
}

/// Editor copy for bare `%o`: an info diagnostic whose rewrite is the
/// one-click `%o:off` transition fix.
pub(crate) fn bare_task_tag_info() -> String {
    format!(
        "`{BARE_TASK_TAG_TOKEN}` needs a tag now — `{}` writes #off",
        task_tag_token(task_tags::OFF)
    )
}

/// The transition rewrite for bare `%o`.
pub(crate) fn bare_task_tag_rewrite() -> String {
    task_tag_token(task_tags::OFF)
}

/// The tag-name remainder of a malformed `%o` spelling, syntactically:
/// `%o<rest>` with no colon and `%o:#<rest>`. The resolver offers the
/// `%o:<tag>` rewrite only when the remainder names a catalog tag.
pub(crate) fn malformed_task_tag_remainder(raw: &str) -> Option<&str> {
    let rest = raw.strip_prefix(BARE_TASK_TAG_TOKEN)?;
    let rest = match rest.strip_prefix(':') {
        Some(after_colon) => after_colon.strip_prefix('#')?,
        None if rest.starts_with(';') => return None,
        None => rest,
    };
    (!rest.is_empty()).then_some(rest)
}

/// Teaching copy and rewrite for a malformed `%o` spelling whose remainder
/// names a catalog tag (`%oagent`, `%o:#agent`).
pub(crate) fn malformed_task_tag_teaching(
    raw: &str,
    catalog: &task_tags::TaskTagCatalog,
) -> Option<(String, String)> {
    let entry = catalog.lookup(malformed_task_tag_remainder(raw)?)?;
    let replacement = task_tag_token(&entry.name);
    Some((
        format!("`{raw}` is invalid: write `{replacement}`"),
        replacement,
    ))
}

/// Teaching copy and rewrite for an unclaimed `%<word>` whose word names a
/// catalog tag (`%hide`, `%agent`): the tag directive is `%o:<tag>`.
pub(crate) fn unknown_task_tag_teaching(
    raw: &str,
    catalog: &task_tags::TaskTagCatalog,
) -> Option<(String, String)> {
    let entry = catalog.lookup(raw.strip_prefix('%')?)?;
    Some(tag_word_teaching(raw, &entry.name))
}

fn tag_word_teaching(raw: &str, name: &str) -> (String, String) {
    let replacement = task_tag_token(name);
    (
        format!(
            "`{raw}` is not a capture directive — write `{replacement}` to tag this task"
        ),
        replacement,
    )
}

/// Teaching copy and rewrite for an edge `#<name>` that failed as a task
/// type but names a catalog tag (`#hide`): `(message, replacement)`, where
/// the replacement `%o:<tag>` takes the place of the whole `#<name>`
/// token. Draft meaning never depends on the catalog: the marker stays a
/// type marker, and only its refusal teaches.
pub(crate) fn edge_tag_teaching(
    authored: &str,
    name: &str,
    catalog: &task_tags::TaskTagCatalog,
) -> Option<(String, String)> {
    let entry = catalog.lookup(name)?;
    let replacement = task_tag_token(&entry.name);
    Some((
        format!(
            "`{authored}` is a tag, not a task type — write `{replacement}`"
        ),
        replacement,
    ))
}

/// The spelling a malformed directive at `span` was meant to be
/// (`%c!3` → `%c3!`), when the lexer knows one.
pub(crate) fn invalid_directive_rewrite(
    occurrences: &[DirectiveOccurrence],
    span: &Range<usize>,
) -> Option<String> {
    occurrences.iter().find_map(|occurrence| match occurrence {
        DirectiveOccurrence::Invalid {
            span: found,
            rewrite,
            ..
        } if found == span => rewrite.clone(),
        _ => None,
    })
}

/// The teaching for an item-scoped unknown-directive refusal at `span`,
/// when its token names a catalog tag: `(message, rewrite)`.
pub(crate) fn taught_unknown_directive(
    occurrences: &[DirectiveOccurrence],
    span: &Range<usize>,
    catalog: &task_tags::TaskTagCatalog,
) -> Option<(String, String)> {
    occurrences.iter().find_map(|occurrence| match occurrence {
        DirectiveOccurrence::Unknown { span: found, raw } if found == span => {
            unknown_task_tag_teaching(raw, catalog)
        }
        _ => None,
    })
}

fn classify_clip(token: &str, span: Range<usize>) -> DirectiveOccurrence {
    match parse_clip_token(token) {
        Some(ClipToken::Complete(request)) => DirectiveOccurrence::Complete {
            kind: DirectiveKind::Clip { request },
            span,
        },
        Some(ClipToken::Invalid { message, rewrite }) => {
            invalid_directive(token, span, message, rewrite)
        }
        None => DirectiveOccurrence::Unknown {
            span,
            raw: token.to_string(),
        },
    }
}

fn classify_schedule(
    token: &str,
    rest: &str,
    span: Range<usize>,
) -> DirectiveOccurrence {
    if rest.is_empty() {
        return DirectiveOccurrence::Complete {
            kind: DirectiveKind::Schedule { offset: 1 },
            span,
        };
    }
    if let Some(digits) = rest.strip_prefix(':')
        && !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && !digits.starts_with('0')
    {
        return invalid_directive(
            token,
            span,
            colon_typo_error(token, &format!("%s{digits}")),
            Some(format!("%s{digits}")),
        );
    }
    if rest.starts_with('0')
        && rest.len() > 1
        && rest.bytes().all(|byte| byte.is_ascii_digit())
    {
        let example = rest.trim_start_matches('0');
        let example = if example.is_empty() { "0" } else { example };
        return invalid_directive(
            token,
            span,
            padded_count_error(token, "%s", example),
            Some(format!("%s{example}")),
        );
    }
    if rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return match rest.parse::<u64>() {
            Ok(offset) => DirectiveOccurrence::Complete {
                kind: DirectiveKind::Schedule { offset },
                span,
            },
            Err(_) => invalid_directive(
                token,
                span,
                schedule_expects_count_error(token),
                None,
            ),
        };
    }
    invalid_directive(token, span, schedule_expects_count_error(token), None)
}

fn classify_priority(
    token: &str,
    rest: &str,
    span: Range<usize>,
) -> DirectiveOccurrence {
    if rest.is_empty() {
        return DirectiveOccurrence::Complete {
            kind: DirectiveKind::Priority { level: 1 },
            span,
        };
    }
    if rest == "0" {
        return invalid_directive(token, span, priority_zero_error(), None);
    }
    if let Some(digits) = rest.strip_prefix(':')
        && !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && !digits.starts_with('0')
    {
        return invalid_directive(
            token,
            span,
            colon_typo_error(token, &format!("%p{digits}")),
            Some(format!("%p{digits}")),
        );
    }
    if rest.starts_with('0')
        && rest.len() > 1
        && rest.bytes().all(|byte| byte.is_ascii_digit())
    {
        let example = rest.trim_start_matches('0');
        let example = if example.is_empty() { "1" } else { example };
        return invalid_directive(
            token,
            span,
            padded_count_error(token, "%p", example),
            Some(format!("%p{example}")),
        );
    }
    if rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return match rest.parse::<u64>() {
            Ok(0) => {
                invalid_directive(token, span, priority_zero_error(), None)
            }
            Ok(level) => DirectiveOccurrence::Complete {
                kind: DirectiveKind::Priority { level },
                span,
            },
            Err(_) => invalid_directive(
                token,
                span,
                priority_expects_level_error(token),
                None,
            ),
        };
    }
    invalid_directive(token, span, priority_expects_level_error(token), None)
}

fn classify_snooze(
    token: &str,
    rest: &str,
    span: Range<usize>,
) -> DirectiveOccurrence {
    if let Some(value) = rest.strip_prefix(':') {
        let replacement = if value.is_empty() {
            "%z".to_string()
        } else {
            format!("%z{value}")
        };
        return invalid_directive(
            token,
            span,
            colon_typo_error(token, &replacement),
            Some(replacement),
        );
    }
    DirectiveOccurrence::Complete {
        kind: DirectiveKind::Snooze {
            raw: rest.to_string(),
        },
        span,
    }
}

fn classify_fresh(
    token: &str,
    rest: &str,
    span: Range<usize>,
) -> DirectiveOccurrence {
    if rest.is_empty() {
        return DirectiveOccurrence::Complete {
            kind: DirectiveKind::Fresh { ready: false },
            span,
        };
    }
    if rest == "0" {
        return DirectiveOccurrence::Complete {
            kind: DirectiveKind::Fresh { ready: true },
            span,
        };
    }
    // `%f1` through `%f9` teach the fresh/priority split.
    if rest.len() == 1 && rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return invalid_directive(
            token,
            span,
            format!(
                "`{token}` isn't a fresh lane: `%f` is fresh Next, `%f0` is fresh Ready — for a priority write `%p{rest}`"
            ),
            None,
        );
    }
    // Padded zeroes (`%f00`, `%f01`) and any other suffix refuse.
    invalid_directive(
        token,
        span,
        format!(
            "`{token}` isn't a fresh lane: write `%f` for fresh Next or `%f0` for fresh Ready"
        ),
        None,
    )
}

/// Classify the `%o` family. Config-free: a complete form carries the raw
/// typed name; incomplete and malformed forms are syntactic.
fn classify_task_tag(token: &str, span: Range<usize>) -> DirectiveOccurrence {
    if token == BARE_TASK_TAG_TOKEN {
        return DirectiveOccurrence::Complete {
            kind: DirectiveKind::TaskTag {
                name: None,
                bare: true,
            },
            span,
        };
    }
    // `%off` / `%on` read as the two clock tags.
    if let Some(name) = [task_tags::OFF, task_tags::ON]
        .into_iter()
        .find(|name| token == format!("%{name}"))
    {
        let (message, rewrite) = tag_word_teaching(token, name);
        return invalid_directive(token, span, message, Some(rewrite));
    }
    let rest = &token[BARE_TASK_TAG_TOKEN.len()..];
    if let Some(name) = rest.strip_prefix(';') {
        let replacement = task_tag_token(name);
        return invalid_directive(
            token,
            span,
            colon_typo_error(token, &replacement),
            Some(replacement),
        );
    }
    let Some(name) = rest.strip_prefix(':') else {
        return invalid_directive(
            token,
            span,
            malformed_task_tag_error(token),
            None,
        );
    };
    if name.is_empty() {
        return DirectiveOccurrence::Complete {
            kind: DirectiveKind::TaskTag {
                name: None,
                bare: false,
            },
            span,
        };
    }
    if name.starts_with('#') {
        return invalid_directive(
            token,
            span,
            format!(
                "`{token}` is invalid: write the tag without `#` (`{TASK_TAG_PREFIX}<tag>`)"
            ),
            None,
        );
    }
    DirectiveOccurrence::Complete {
        kind: DirectiveKind::TaskTag {
            name: Some(TaskTagName::new(name)),
            bare: false,
        },
        span,
    }
}

fn malformed_task_tag_error(token: &str) -> String {
    format!("`{token}` is invalid: write `{TASK_TAG_PREFIX}<tag>`")
}

/// Line-level task-tag error: the child-line refusal, plus duplicate and
/// conflict checks against the tags the owning line's writable text
/// already carries, read the way the vault reads that line (code spans and
/// Markdown links ignored; child lines never count). Returns the first
/// error, if any.
pub(crate) fn task_tag_line_error(
    body: &str,
    occurrence: &DirectiveOccurrence,
    child_line: bool,
    catalog: &task_tags::TaskTagCatalog,
) -> Option<LineTaskError> {
    let DirectiveOccurrence::Complete {
        kind:
            DirectiveKind::TaskTag {
                name: Some(name), ..
            },
        span,
    } = occurrence
    else {
        return None;
    };
    let token = task_tag_token(name.as_str());
    if child_line {
        return Some(LineTaskError {
            message: task_tag_policy::child_line_error(&token),
            code: "unknown_directive",
            span: span.clone(),
            rewrite: None,
        });
    }
    let tag = catalog.lookup(name.as_str())?;
    task_tag_policy::line_conflict(&token, tag, body).map(|conflict| {
        LineTaskError {
            message: conflict.message,
            code: conflict.code,
            span: span.clone(),
            rewrite: None,
        }
    })
}

/// The editor spans of one `%o` family occurrence: `task_tag_sigil` over
/// `%o:` (or the whole incomplete / malformed token) and `task_tag` over a
/// typed name. Other occurrences have none.
pub(crate) fn task_tag_spans(
    occurrence: &DirectiveOccurrence,
) -> Vec<(SpanKind, usize, usize)> {
    match occurrence {
        DirectiveOccurrence::Complete {
            kind: DirectiveKind::TaskTag { name: Some(_), .. },
            span,
        } => {
            let sigil_end = span.start + TASK_TAG_PREFIX.len();
            vec![
                (SpanKind::TaskTagSigil, span.start, sigil_end),
                (SpanKind::TaskTag, sigil_end, span.end),
            ]
        }
        DirectiveOccurrence::Complete {
            kind: DirectiveKind::TaskTag { name: None, .. },
            span,
        } => vec![(SpanKind::TaskTagSigil, span.start, span.end)],
        DirectiveOccurrence::Invalid { raw, span, .. }
            if raw.starts_with(BARE_TASK_TAG_TOKEN) =>
        {
            vec![(SpanKind::TaskTagSigil, span.start, span.end)]
        }
        _ => Vec::new(),
    }
}

/// Resolve a typed `%o:<name>` against `catalog` (the resolver's second
/// question). Lookup ignores ASCII case; the entry carries the canonical
/// spelling Bob writes. A miss refuses: Bob-owned names (and the
/// deprecated clock aliases, which rewrite to `%o:off`) with
/// `tag_bob_owned`, anything else with `tag_not_configured` and up to two
/// near names.
pub(crate) fn resolve_task_tag<'c>(
    name: &str,
    span: &Range<usize>,
    catalog: &'c task_tags::TaskTagCatalog,
) -> Result<&'c task_tags::TaskTagEntry, LineTaskError> {
    if let Some(entry) = catalog.lookup(name) {
        return Ok(entry);
    }
    let token = task_tag_token(name);
    if let Some(owned) = task_tags::bob_owned_tag(name) {
        return Err(LineTaskError {
            message: task_tag_policy::bob_owned_error(&token, &owned),
            code: TAG_BOB_OWNED_CODE,
            span: span.clone(),
            rewrite: owned.rewrite.map(task_tag_token),
        });
    }
    if let Some(retired) = task_tags::retired_agent_tag(name) {
        return Err(LineTaskError {
            message: crate::native::agent_tags::retired_capture_message(
                retired,
            ),
            code: crate::native::agent_tags::RETIRED_AGENT_TAG,
            span: span.clone(),
            rewrite: None,
        });
    }
    let near = catalog.near_names(name, 2);
    Err(LineTaskError {
        message: task_tag_policy::not_configured_error(&token, &near, catalog),
        code: TAG_NOT_CONFIGURED_CODE,
        span: span.clone(),
        rewrite: match near.as_slice() {
            [only] => Some(task_tag_token(only)),
            _ => None,
        },
    })
}

/// Clock-free conflict copy owned by the registry: two task directives
/// that both decide when the task returns.
pub(crate) fn fresh_conflict_error(
    fresh_token: &str,
    other_token: &str,
) -> String {
    format!(
        "`{fresh_token}` and `{other_token}` both decide when this task returns — keep one"
    )
}

/// Existing-task refusal copy owned by the registry. `fresh_token` is the
/// typed `%f` / `%f0` token.
pub(crate) fn fresh_existing_task_error(fresh_token: &str) -> String {
    format!(
        "`{fresh_token}` marks a new task fresh; this item edits an existing task — press Alt+F on it in Obsidian"
    )
}

/// List-header refusal copy owned by the registry.
#[allow(dead_code)]
pub(crate) fn fresh_list_header_error() -> String {
    "put `%f` on each bullet, not the list header".to_string()
}

fn invalid_directive(
    token: &str,
    span: Range<usize>,
    message: String,
    rewrite: Option<String>,
) -> DirectiveOccurrence {
    DirectiveOccurrence::Invalid {
        span,
        raw: token.to_string(),
        message,
        rewrite,
        code: "unknown_directive",
    }
}

fn invalid_directive_coded(
    token: &str,
    span: Range<usize>,
    message: String,
    code: &'static str,
) -> DirectiveOccurrence {
    DirectiveOccurrence::Invalid {
        span,
        raw: token.to_string(),
        message,
        rewrite: None,
        code,
    }
}

pub(crate) fn colon_typo_error(token: &str, replacement: &str) -> String {
    format!("`{token}` is invalid: write `{replacement}`")
}

pub(crate) fn padded_count_error(
    token: &str,
    prefix: &str,
    example: &str,
) -> String {
    format!(
        "`{token}` is invalid: don't pad the count with zeros (`{prefix}{example}`)"
    )
}

pub(crate) fn schedule_expects_count_error(token: &str) -> String {
    format!("`{token}` is invalid: `%s` takes a day count (`%s3`, or `%s` for tomorrow)")
}

pub(crate) fn priority_expects_level_error(token: &str) -> String {
    format!(
        "`{token}` is invalid: `%p` takes a priority level (`%p2`, or `%p` for level 1)"
    )
}

pub(crate) fn priority_zero_error() -> String {
    "P0 means no priority level — drop `%p0`, or write `%f0` for a fresh Ready task"
        .to_string()
}

pub(crate) fn child_snooze_error() -> String {
    "`%z` snoozes the item's task — put it on the first line".to_string()
}

pub(crate) fn task_span_kind(kind: &DirectiveKind) -> Option<SpanKind> {
    match kind {
        DirectiveKind::Schedule { .. } => Some(SpanKind::Schedule),
        DirectiveKind::Priority { .. } => Some(SpanKind::Priority),
        DirectiveKind::Snooze { .. } => Some(SpanKind::Snooze),
        DirectiveKind::Fresh { .. } => Some(SpanKind::Fresh),
        DirectiveKind::TaskTag { .. } => Some(SpanKind::TaskTagSigil),
        _ => None,
    }
}

pub(crate) fn is_sase_occurrence(occurrence: &DirectiveOccurrence) -> bool {
    match occurrence {
        DirectiveOccurrence::Complete { kind, .. } => matches!(
            kind,
            DirectiveKind::SaseSet { .. }
                | DirectiveKind::SaseClear
                | DirectiveKind::SaseIncomplete
        ),
        DirectiveOccurrence::Invalid { code, .. } => {
            *code == super::sase_block::INVALID_SASE_BLOCK_CODE
        }
        _ => false,
    }
}

pub(crate) fn is_task_occurrence(occurrence: &DirectiveOccurrence) -> bool {
    if is_sase_occurrence(occurrence) {
        return false;
    }
    match occurrence {
        DirectiveOccurrence::Complete { kind, .. } => {
            task_span_kind(kind).is_some()
        }
        DirectiveOccurrence::Invalid { raw, code, .. } => {
            *code == RETIRED_AGENT_MARKER_CODE
                || registry().iter().any(|spec| {
                    spec.scope == DirectiveScope::Task
                        && token_matches(spec, raw)
                })
        }
        _ => false,
    }
}

fn occurrence_on_line(
    occurrence: &DirectiveOccurrence,
    line_start: usize,
    line_end: usize,
) -> bool {
    let span = occurrence.span();
    span.start >= line_start && span.end <= line_end
}

pub(crate) fn line_has_task_occurrence(
    occurrences: &[DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
) -> bool {
    first_task_occurrence_on_line(occurrences, line_start, line_end).is_some()
}

pub(crate) fn first_task_occurrence_on_line(
    occurrences: &[DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
) -> Option<&DirectiveOccurrence> {
    occurrences.iter().find(|occurrence| {
        is_task_occurrence(occurrence)
            && occurrence_on_line(occurrence, line_start, line_end)
    })
}

/// Reconstruct the typed token for diagnostics when the original source
/// has already been masked. Bare `%s` / `%p` are offset/level 1.
pub(crate) fn display_token(occurrence: &DirectiveOccurrence) -> String {
    match occurrence {
        DirectiveOccurrence::Complete { kind, .. } => match kind {
            DirectiveKind::Schedule { offset } => format!("%s{offset}"),
            DirectiveKind::Priority { level } => format!("%p{level}"),
            DirectiveKind::Snooze { raw } => format!("%z{raw}"),
            DirectiveKind::Fresh { ready } => {
                if *ready {
                    "%f0".to_string()
                } else {
                    "%f".to_string()
                }
            }
            DirectiveKind::TaskTag {
                name: Some(name), ..
            } => task_tag_token(name.as_str()),
            DirectiveKind::TaskTag {
                name: None,
                bare: true,
            } => BARE_TASK_TAG_TOKEN.to_string(),
            DirectiveKind::TaskTag {
                name: None,
                bare: false,
            } => TASK_TAG_PREFIX.to_string(),
            DirectiveKind::Clip { request } => request.token(),
            DirectiveKind::Note => "%n".to_string(),
            DirectiveKind::Template => "%t".to_string(),
            DirectiveKind::Listen => "%l".to_string(),
            DirectiveKind::SaseSet { .. } => "%sase:".to_string(),
            DirectiveKind::SaseClear => "%sase!".to_string(),
            DirectiveKind::SaseIncomplete => "%sase".to_string(),
        },
        DirectiveOccurrence::Unknown { raw, .. }
        | DirectiveOccurrence::Invalid { raw, .. } => raw.clone(),
        DirectiveOccurrence::Incomplete { .. } => "%".to_string(),
        DirectiveOccurrence::Escaped { .. } => String::new(),
    }
}

/// One per-line task-directive refusal: duplicates, malformed tokens,
/// child-line `%z`, or an incomplete snooze.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LineTaskError {
    pub(crate) message: String,
    pub(crate) code: &'static str,
    pub(crate) span: Range<usize>,
    pub(crate) rewrite: Option<String>,
}

impl LineTaskError {
    pub(crate) fn rewrite(&self) -> Option<DiagnosticRewrite> {
        let replacement = self.rewrite.as_ref()?;
        Some(DiagnosticRewrite {
            start: self.span.start,
            end: self.span.end,
            replacement: replacement.clone(),
            label: format!("use {replacement}"),
        })
    }
}

/// Project complete `%s` / `%p` / `%z` / `%f` / `%o:<tag>` occurrences on
/// one physical line onto [`TerminalMarkers`]. Invalid tokens and
/// same-family duplicates become [`LineTaskError`]s; child-line `%z` and
/// task-tag directives always refuse. `%f` conflicts with `%s` / `%p` / `%z`
/// are validated after gathering the whole line so token order cannot
/// change the result.
///
/// Task tags run the shared resolver in typed order, asking its questions
/// in turn: was a name typed (else `incomplete_task_tag`, which the editor
/// reports as a need), is it in `catalog`, is this the task's own line, and
/// does it repeat or conflict with an earlier tag on the line (same tag:
/// `duplicate_capture_marker`; same group: `tag_conflict`). The line's
/// typed tags are checked by [`task_tag_line_error`] once the body is
/// known.
pub(crate) fn apply_line_task_directives(
    markers: &mut TerminalMarkers,
    occurrences: &[DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
    child_line: bool,
    catalog: &task_tags::TaskTagCatalog,
) -> (Vec<(SpanKind, usize, usize)>, Vec<LineTaskError>) {
    let mut spans = Vec::new();
    let mut errors = Vec::new();
    let mut seen_schedule = markers.scheduled_offset.is_some();
    let mut seen_priority = markers.priority_level.is_some();
    let mut seen_snooze = markers.snooze.is_some();
    let mut seen_fresh = markers.fresh.is_some();
    // Line-local presence for order-independent `%f` conflict detection.
    let mut line_has_fresh = false;
    let mut line_has_schedule = false;
    let mut line_has_priority = false;
    let mut line_has_snooze = false;
    for occurrence in occurrences.iter().filter(|occurrence| {
        occurrence_on_line(occurrence, line_start, line_end)
    }) {
        match occurrence {
            DirectiveOccurrence::Complete { kind, span } => match kind {
                DirectiveKind::Schedule { offset } => {
                    line_has_schedule = true;
                    if seen_schedule {
                        errors.push(duplicate_task_error("%s", span.clone()));
                        continue;
                    }
                    seen_schedule = true;
                    markers.scheduled_offset = Some(*offset);
                    spans.push((SpanKind::Schedule, span.start, span.end));
                }
                DirectiveKind::Priority { level } => {
                    line_has_priority = true;
                    if seen_priority {
                        errors.push(duplicate_task_error("%p", span.clone()));
                        continue;
                    }
                    seen_priority = true;
                    markers.priority_level = Some(*level);
                    spans.push((SpanKind::Priority, span.start, span.end));
                }
                DirectiveKind::Snooze { raw } => {
                    if child_line {
                        errors.push(LineTaskError {
                            message: child_snooze_error(),
                            code: super::snooze::INVALID_SNOOZE_CODE,
                            span: span.clone(),
                            rewrite: None,
                        });
                        continue;
                    }
                    line_has_snooze = true;
                    if seen_snooze {
                        errors.push(duplicate_task_error("%z", span.clone()));
                        continue;
                    }
                    seen_snooze = true;
                    markers.snooze = Some(SnoozeIntent::add(
                        raw.clone(),
                        Some((span.start, span.end)),
                    ));
                    spans.push((SpanKind::Snooze, span.start, span.end));
                }
                DirectiveKind::Fresh { ready } => {
                    line_has_fresh = true;
                    if seen_fresh {
                        errors.push(duplicate_task_error("%f", span.clone()));
                        continue;
                    }
                    seen_fresh = true;
                    let intent = if *ready {
                        super::model::FreshIntent::ready(Some((
                            span.start, span.end,
                        )))
                    } else {
                        super::model::FreshIntent::next(Some((
                            span.start, span.end,
                        )))
                    };
                    markers.fresh = Some(intent);
                    spans.push((SpanKind::Fresh, span.start, span.end));
                }
                DirectiveKind::TaskTag { name: None, bare } => {
                    let token = display_token(occurrence);
                    errors.push(LineTaskError {
                        message: incomplete_task_tag_error(&token),
                        code: INCOMPLETE_TASK_TAG_CODE,
                        span: span.clone(),
                        rewrite: bare.then(bare_task_tag_rewrite),
                    });
                }
                DirectiveKind::TaskTag {
                    name: Some(name), ..
                } => {
                    let entry =
                        match resolve_task_tag(name.as_str(), span, catalog) {
                            Ok(entry) => entry,
                            Err(error) => {
                                errors.push(error);
                                continue;
                            }
                        };
                    let token = task_tag_token(name.as_str());
                    if child_line {
                        errors.push(LineTaskError {
                            message: task_tag_policy::child_line_error(&token),
                            code: "unknown_directive",
                            span: span.clone(),
                            rewrite: None,
                        });
                        continue;
                    }
                    if markers
                        .task_tags
                        .iter()
                        .any(|seen| seen.name.as_str() == entry.name)
                    {
                        errors.push(duplicate_task_tag_error(
                            &token,
                            span.clone(),
                        ));
                        continue;
                    }
                    if let Some(group) = entry.group
                        && let Some(seen) =
                            markers.task_tags.iter().find(|seen| {
                                seen.entry(catalog).is_some_and(|seen| {
                                    seen.group == Some(group)
                                })
                            })
                    {
                        errors.push(LineTaskError {
                            message: task_tag_policy::group_conflict_error(
                                &token,
                                &seen.token(),
                                group,
                            ),
                            code: TAG_CONFLICT_CODE,
                            span: span.clone(),
                            rewrite: None,
                        });
                        continue;
                    }
                    markers.task_tags.push(TaskTagIntent::new(
                        TaskTagName::new(entry.name.clone()),
                        Some((span.start, span.end)),
                    ));
                    spans.extend(task_tag_spans(occurrence));
                }
                _ => {}
            },
            DirectiveOccurrence::Invalid {
                span,
                raw,
                message,
                rewrite,
                code,
            } => {
                if !is_task_occurrence(occurrence) {
                    continue;
                }
                if child_line && raw.starts_with("%z") {
                    errors.push(LineTaskError {
                        message: child_snooze_error(),
                        code: super::snooze::INVALID_SNOOZE_CODE,
                        span: span.clone(),
                        rewrite: None,
                    });
                    continue;
                }
                // A malformed `%o` spelling whose remainder names a
                // catalog tag teaches the `%o:<tag>` it meant.
                let (message, rewrite) =
                    match malformed_task_tag_teaching(raw, catalog) {
                        Some((message, rewrite)) => (message, Some(rewrite)),
                        None => (message.clone(), rewrite.clone()),
                    };
                errors.push(LineTaskError {
                    message,
                    code,
                    span: span.clone(),
                    rewrite,
                });
            }
            _ => {}
        }
    }
    if line_has_fresh
        && (line_has_schedule || line_has_priority || line_has_snooze)
    {
        let fresh_token = markers
            .fresh
            .as_ref()
            .map(|fresh| fresh.token())
            .unwrap_or("%f");
        let mut other_token: Option<String> = None;
        let mut other_span: Option<Range<usize>> = None;
        for occurrence in occurrences.iter().filter(|occurrence| {
            occurrence_on_line(occurrence, line_start, line_end)
        }) {
            if let DirectiveOccurrence::Complete { kind, span } = occurrence {
                let is_other = matches!(
                    kind,
                    DirectiveKind::Schedule { .. }
                        | DirectiveKind::Priority { .. }
                        | DirectiveKind::Snooze { .. }
                );
                if is_other {
                    other_token = Some(display_token(occurrence));
                    other_span = Some(span.clone());
                    break;
                }
            }
        }
        if let (Some(other), Some(span)) = (other_token, other_span) {
            errors.push(LineTaskError {
                message: fresh_conflict_error(fresh_token, &other),
                code: "unknown_directive",
                span,
                rewrite: None,
            });
        }
    }
    (spans, errors)
}

/// The same tag twice on one line: grammar-49 duplicate copy, labeled
/// with the typed `%o:<tag>` token.
fn duplicate_task_tag_error(token: &str, span: Range<usize>) -> LineTaskError {
    LineTaskError {
        message: duplicate_task_tag_message(token),
        code: "duplicate_capture_marker",
        span,
        rewrite: None,
    }
}

/// The `duplicate_capture_marker` copy for a `%o:<tag>` token whose tag the
/// line already writes through another directive, shared with the TAGS
/// menu's disabled rows.
pub(crate) fn duplicate_task_tag_message(token: &str) -> String {
    super::line::duplicate_marker_error(&task_tag_duplicate_label(token))
}

/// The raw names of the complete `%o:<name>` directives on one physical
/// line, in typed order, skipping the occurrence at `current`. Offsets are
/// absolute UTF-8 byte ranges, as for [`has_other_task_family_on_line`].
/// The TAGS menu resolves them against the catalog to disable rows that
/// would repeat or conflict with a sibling directive. Recipe text after
/// `%sase:` is not a sibling, whatever it says.
pub(crate) fn other_task_tag_names_on_line(
    line: &str,
    base: usize,
    current: &Range<usize>,
) -> Vec<String> {
    scan_line(super::sase_block::before_sase_tail(line), base)
        .into_iter()
        .filter_map(|occurrence| match occurrence {
            DirectiveOccurrence::Complete {
                kind:
                    DirectiveKind::TaskTag {
                        name: Some(name), ..
                    },
                span,
            } if &span != current => Some(name.as_str().to_string()),
            _ => None,
        })
        .collect()
}

/// Duplicate-marker label for one task-tag directive (`directive
/// (%o:off)`).
pub(crate) fn task_tag_duplicate_label(token: &str) -> String {
    format!("directive ({token})")
}

fn duplicate_task_error(token: &str, span: Range<usize>) -> LineTaskError {
    LineTaskError {
        message: super::line::duplicate_marker_error(
            duplicate_label_for_token(token),
        ),
        code: "duplicate_capture_marker",
        span,
        rewrite: None,
    }
}

pub(crate) fn first_line_task_error(
    errors: &[LineTaskError],
) -> Result<(), String> {
    match errors.first() {
        Some(error) => Err(error.message.clone()),
        None => Ok(()),
    }
}

/// Byte ranges of every complete `%t` directive at an edge of `lines`, read
/// as one item: the first line is the parent line and the rest are
/// authored child lines.
pub(crate) fn template_tokens(lines: &[RawLine<'_>]) -> Vec<Range<usize>> {
    lines
        .iter()
        .enumerate()
        .flat_map(|(index, line)| template_tokens_in_line(line, index > 0))
        .collect()
}

pub(crate) fn template_tokens_in_line(
    line: &RawLine<'_>,
    child_line: bool,
) -> Vec<Range<usize>> {
    scan_template_line(line, child_line)
        .into_iter()
        .filter_map(|occurrence| match occurrence {
            DirectiveOccurrence::Complete {
                kind: DirectiveKind::Template,
                span,
            } => Some(span),
            _ => None,
        })
        .collect()
}

/// Every clip a saved template can't hold at an edge of one of its lines, as
/// its byte range and request: the shelf outlives a saved clip, and inserting
/// a template expands no star.
pub(crate) fn unsaveable_clips_in_template_line(
    line: &RawLine<'_>,
    child_line: bool,
) -> Vec<(Range<usize>, ClipRequest)> {
    scan_template_line(line, child_line)
        .into_iter()
        .filter_map(|occurrence| {
            let request = occurrence.clip_request()?;
            matches!(
                request.source,
                ClipSource::Pinned(_) | ClipSource::Pending { .. }
            )
            .then(|| (occurrence.span().clone(), request))
        })
        .collect()
}

fn scan_template_line(
    line: &RawLine<'_>,
    child_line: bool,
) -> Vec<DirectiveOccurrence> {
    scan_line_inner(
        line.text,
        line.start,
        child_line.then_some(super::model::AuthoredDepth::MAX_LEVEL),
    )
}

pub(crate) fn collect_item(item: &CaptureItem<'_>) -> Vec<DirectiveOccurrence> {
    collect_item_with_sase(item, false)
}

pub(crate) fn collect_item_with_sase(
    item: &CaptureItem<'_>,
    sase_blocks: bool,
) -> Vec<DirectiveOccurrence> {
    // Scan each item line's own text so a chain-split owner (`x Fixed %c`
    // truncated before a trailing `=`) still sees `%c` at its trailing
    // edge. The physical line from `item.source` keeps the later tokens.
    let mut found = Vec::new();
    let first_line_start = item
        .lines
        .first()
        .map(|line| line.raw.start)
        .unwrap_or(item.start);
    let admitted = super::req_bullets::admitted_authored_lines(item);
    for (index, item_line) in item.lines.iter().enumerate() {
        let child = (item_line.raw.start > first_line_start).then(|| {
            super::req_bullets::child_bullet_cap(admitted[index].is_some())
        });
        found.extend(
            scan_line_with_sase(
                item_line.raw.text,
                item_line.raw.start,
                child,
                sase_blocks,
            )
            .into_iter()
            .filter(|occurrence| {
                occurrence.span().start >= item.start
                    && occurrence.span().end <= item.end
            }),
        );
    }
    found.sort_by_key(|occurrence| occurrence.span().start);
    found.dedup_by(|left, right| left.span() == right.span());
    found
}

/// Code for a `%o:` token that stays task text only because raw reserved
/// tags sit between it and the end of its line.
pub(crate) const MISPLACED_TASK_TAG_CODE: &str = "misplaced_task_tag";

/// One `%o:` token the mixed-order guard catches: it would be a trailing
/// directive if the raw reserved tags after it (`#off`, `#on`, the
/// deprecated clock spellings, the agent request family) were not in the
/// way, as in `Review %o:agent #off`. The guard is diagnostics only: the
/// edge rule ([`is_trailing_transparent`]) is unchanged, and the rewrite
/// moves every such token on the line past the last reserved tag, in typed
/// order, so the fixed line reads `Review #off %o:agent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MisplacedTaskTag {
    /// The `%o:` token, as absolute UTF-8 byte offsets.
    pub(crate) span: Range<usize>,
    pub(crate) message: String,
    /// Shared by every misplaced token on one line.
    pub(crate) rewrite: DiagnosticRewrite,
}

/// The `%o:` tokens on a raw item's lines that the mixed-order guard
/// catches, in source order. Task-type markers are masked first, exactly
/// as they are before the lexer runs, so they stay transparent; the
/// rewrite still copies the raw text. `capture-parse`, dry run, and commit
/// all call this. Lines without both `%o:` and `#` skip the scan.
#[cfg(test)]
pub(crate) fn misplaced_task_tags_in_raw_item(
    item: &CaptureItem<'_>,
) -> Vec<MisplacedTaskTag> {
    misplaced_task_tags_in_raw_item_with_sase(item, false)
}

pub(crate) fn misplaced_task_tags_in_raw_item_with_sase(
    item: &CaptureItem<'_>,
    sase_blocks: bool,
) -> Vec<MisplacedTaskTag> {
    let scanned =
        |text: &str| text.contains(TASK_TAG_PREFIX) && text.contains('#');
    if !item.lines.iter().any(|line| scanned(line.raw.text)) {
        return Vec::new();
    }
    let sase_masked_source;
    let item_view = if sase_blocks {
        let pre = super::sase_block::pre_scan_and_mask_item_tails(item);
        sase_masked_source = pre.masked_source;
        Some(super::sase_block::masked_item_view(
            item,
            &sase_masked_source,
        ))
    } else {
        None
    };
    let item = item_view.as_ref().unwrap_or(item);
    let occurrences = super::type_marker::collect_item(item);
    let source = super::type_marker::masked_source(item, &occurrences);
    let masked = super::type_marker::masked_item(item, &source);
    let first_line_start = item
        .lines
        .first()
        .map(|line| line.raw.start)
        .unwrap_or(item.start);
    let mut found = Vec::new();
    let mut admitted = None;
    for (index, (raw_line, masked_line)) in
        item.lines.iter().zip(&masked.lines).enumerate()
    {
        if !scanned(raw_line.raw.text) {
            continue;
        }
        let child = (raw_line.raw.start > first_line_start).then(|| {
            let admitted = admitted.get_or_insert_with(|| {
                super::req_bullets::admitted_authored_lines(item)
            });
            super::req_bullets::child_bullet_cap(admitted[index].is_some())
        });
        found.extend(
            misplaced_in_line(
                masked_line.raw.text,
                raw_line.raw.text,
                raw_line.raw.start,
                child,
            )
            .into_iter()
            .filter(|misplaced| {
                misplaced.span.start >= item.start
                    && misplaced.span.end <= item.end
            }),
        );
    }
    found
}

/// `masked` is the type-masked copy of `raw` (same length, same
/// offsets): the scan reads `masked`, and the rewrite and copy read `raw`.
fn misplaced_in_line(
    masked: &str,
    raw: &str,
    base: usize,
    child_cap: Option<u8>,
) -> Vec<MisplacedTaskTag> {
    let scan = LineEdgeScan::new(masked, child_cap);
    let body = scan.body;
    let raw_body = &raw[scan.body_start..];
    let reserved = whitespace_tokens(body)
        .into_iter()
        .filter(|(start, end)| {
            !overlaps_any(&scan.protected, *start, *end)
                && crate::native::reserved_tags::capture_edge_tag(
                    &body[*start..*end],
                    0,
                )
                .is_some()
        })
        .map(|(start, end)| start..end)
        .collect::<Vec<_>>();
    if reserved.is_empty() {
        return Vec::new();
    }
    let crossable = scan
        .allowed
        .iter()
        .cloned()
        .chain(reserved.iter().cloned())
        .collect::<Vec<_>>();
    let misplaced = scan
        .candidates
        .iter()
        .filter(|candidate| {
            body[candidate.edge_start..candidate.edge_end]
                .starts_with(TASK_TAG_PREFIX)
                && !candidate.is_at_edge(body, &scan.allowed)
                && edge_run_is_transparent(
                    body,
                    candidate.edge_end,
                    body.len(),
                    &crossable,
                )
        })
        .map(|candidate| candidate.edge_start..candidate.edge_end)
        .collect::<Vec<_>>();
    let Some(first) = misplaced.first() else {
        return Vec::new();
    };
    // Every misplaced token precedes the last reserved tag (a token past
    // it would already sit at the edge), so the rewrite spans the first
    // misplaced token through that tag.
    let Some(last_reserved_end) = reserved
        .iter()
        .filter(|range| range.start > first.start)
        .map(|range| range.end)
        .max()
    else {
        return Vec::new();
    };
    let mut kept = String::new();
    let mut cursor = first.start;
    for range in &misplaced {
        kept.push_str(&raw_body[cursor..range.start]);
        cursor = range.end;
        while cursor < last_reserved_end
            && raw_body[cursor..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
        {
            cursor +=
                raw_body[cursor..].chars().next().map_or(1, char::len_utf8);
        }
    }
    kept.push_str(&raw_body[cursor..last_reserved_end]);
    let tokens = misplaced
        .iter()
        .map(|range| &raw_body[range.clone()])
        .collect::<Vec<_>>();
    let shift = base + scan.body_start;
    let rewrite = DiagnosticRewrite {
        start: shift + first.start,
        end: shift + last_reserved_end,
        replacement: format!("{} {}", kept.trim_end(), tokens.join(" ")),
        label: format!("put {} last", tokens.join(" ")),
    };
    misplaced
        .iter()
        .map(|range| {
            let blocker = reserved
                .iter()
                .find(|tag| tag.start > range.start)
                .map_or("", |tag| &raw_body[tag.clone()]);
            MisplacedTaskTag {
                span: shift + range.start..shift + range.end,
                message: misplaced_task_tag_error(
                    &raw_body[range.clone()],
                    blocker,
                ),
                rewrite: rewrite.clone(),
            }
        })
        .collect()
}

/// Mixed-order guard copy: `%o:<tag>` reads as a directive only at a line
/// edge, and a raw reserved tag after it keeps it task text.
pub(crate) fn misplaced_task_tag_error(token: &str, blocker: &str) -> String {
    format!(
        "`{token}` stays task text because `{blocker}` follows it — put the tag directive last"
    )
}

/// Same-length line copy with directive tokens blanked. Escapes lose only
/// their backslash, leaving the visible `%…` text in the body.
pub(crate) fn masked_source(
    item: &CaptureItem<'_>,
    occurrences: &[DirectiveOccurrence],
) -> String {
    let mut bytes = item.source.as_bytes().to_vec();
    mask_bytes(&mut bytes, occurrences);
    String::from_utf8(bytes).expect("directive masking preserves UTF-8")
}

/// Same-length line copy with `%` directives blanked. Escapes lose only
/// their backslash. Spans on the line stay valid after masking.
pub(crate) fn masked_line(line: &RawLine<'_>) -> String {
    let occurrences = scan_line(line.text, line.start);
    let mut bytes = line.text.as_bytes().to_vec();
    for occurrence in &occurrences {
        match occurrence {
            DirectiveOccurrence::Complete { span, .. }
            | DirectiveOccurrence::Incomplete { span }
            | DirectiveOccurrence::Unknown { span, .. }
            | DirectiveOccurrence::Invalid { span, .. } => {
                let start = span.start - line.start;
                let end = span.end - line.start;
                bytes[start..end].fill(b' ');
            }
            DirectiveOccurrence::Escaped { span } => {
                bytes[span.start - line.start] = b' ';
            }
        }
    }
    String::from_utf8(bytes).expect("directive masking preserves UTF-8")
}

pub(crate) fn mask_bytes(
    bytes: &mut [u8],
    occurrences: &[DirectiveOccurrence],
) {
    for occurrence in occurrences {
        match occurrence {
            DirectiveOccurrence::Complete { span, .. }
            | DirectiveOccurrence::Incomplete { span }
            | DirectiveOccurrence::Unknown { span, .. }
            | DirectiveOccurrence::Invalid { span, .. } => {
                bytes[span.clone()].fill(b' ');
            }
            DirectiveOccurrence::Escaped { span } => bytes[span.start] = b' ',
        }
    }
}

pub(crate) fn masked_item<'a>(
    item: &CaptureItem<'a>,
    source: &'a str,
) -> CaptureItem<'a> {
    super::type_marker::masked_item(item, source)
}

/// Tokenize the masked line but retain slices into the original line.
#[allow(dead_code)]
pub(crate) fn masked_tokens<'a>(line: &RawLine<'a>) -> Vec<Token<'a>> {
    let occurrences = scan_line(line.text, line.start);
    let mut bytes = line.text.as_bytes().to_vec();
    mask_bytes(&mut bytes, &occurrences);
    let masked =
        String::from_utf8(bytes).expect("directive masking preserves UTF-8");
    let view = RawLine {
        text: &masked,
        start: line.start,
        end: line.end,
    };
    tokenize_line_with_spans(&view)
        .into_iter()
        .map(|token| Token {
            text: &line.text[token.start - line.start..token.end - line.start],
            start: token.start,
            end: token.end,
        })
        .collect()
}

fn directive_discriminant(occurrence: &DirectiveOccurrence) -> Option<u8> {
    match occurrence {
        DirectiveOccurrence::Complete { kind, .. } => match kind {
            DirectiveKind::Clip { .. } => Some(0),
            DirectiveKind::Note => Some(1),
            DirectiveKind::Listen => Some(2),
            DirectiveKind::Template => Some(3),
            DirectiveKind::Schedule { .. }
            | DirectiveKind::Priority { .. }
            | DirectiveKind::Snooze { .. }
            | DirectiveKind::Fresh { .. }
            | DirectiveKind::TaskTag { .. }
            | DirectiveKind::SaseSet { .. }
            | DirectiveKind::SaseClear
            | DirectiveKind::SaseIncomplete => None,
        },
        _ => None,
    }
}

fn duplicate_label(discriminant: u8) -> &'static str {
    let token = match discriminant {
        0 => "%c",
        1 => "%n",
        2 => "%l",
        _ => "%t",
    };
    duplicate_label_for_token(token)
}

pub(crate) fn duplicate_label_for_token(token: &str) -> &'static str {
    registry()
        .iter()
        .find(|spec| spec.token == token)
        .map(|spec| spec.duplicate_label)
        .unwrap_or("directive")
}

pub(crate) fn registry_index(token: &str) -> Option<usize> {
    registry()
        .iter()
        .position(|spec| token_matches(spec, token))
}

/// Item-scoped `%n`/`%t`/`%l` plus invalid markers. `%c` is content
/// scoped: one `%c` may appear per physical line, so the item resolver
/// never refuses it and each line's request attaches to its own site.
pub(crate) fn resolve_item_scoped(
    occurrences: &[DirectiveOccurrence],
) -> Result<Directives, (String, &'static str, Range<usize>)> {
    let markers = occurrences
        .iter()
        .filter(|occurrence| occurrence.is_marker())
        .filter(|occurrence| {
            !is_task_occurrence(occurrence) && !is_sase_occurrence(occurrence)
        })
        .collect::<Vec<_>>();
    // Each item-scoped directive appears at most once per item; different
    // directives compose (`%n %t`). A repeated letter refuses as a
    // duplicate. `%c` is content scoped, so repeats across lines are
    // allowed here and refused per line instead.
    let mut seen: Vec<u8> = Vec::new();
    for marker in &markers {
        if let Some(discriminant) = directive_discriminant(marker) {
            if discriminant == 0 {
                continue;
            }
            if seen.contains(&discriminant) {
                let span = marker.span().clone();
                return Err((
                    super::line::duplicate_marker_error(duplicate_label(
                        discriminant,
                    )),
                    "duplicate_capture_marker",
                    span,
                ));
            }
            seen.push(discriminant);
        }
    }
    if markers.len() > 1
        && let Some(marker) = markers
            .iter()
            .find(|marker| directive_discriminant(marker).is_none())
    {
        let span = marker.span().clone();
        let (message, code) = match marker {
            DirectiveOccurrence::Incomplete { .. } => {
                (incomplete_directive_error(), "incomplete_directive")
            }
            DirectiveOccurrence::Unknown { raw, .. } => {
                (unknown_directive_error(raw), "unknown_directive")
            }
            DirectiveOccurrence::Invalid { message, code, .. } => {
                (message.clone(), *code)
            }
            _ => unreachable!("escaped markers are filtered out"),
        };
        return Err((message, code, span));
    }
    let mut directives = Directives {
        clip: None,
        note: false,
        template: false,
        listen: false,
    };
    for occurrence in markers {
        match occurrence {
            DirectiveOccurrence::Complete { kind, .. } => match kind {
                DirectiveKind::Clip { .. } => {
                    directives.clip = occurrence.clip_request();
                }
                DirectiveKind::Note => directives.note = true,
                DirectiveKind::Template => directives.template = true,
                DirectiveKind::Listen => directives.listen = true,
                DirectiveKind::Schedule { .. }
                | DirectiveKind::Priority { .. }
                | DirectiveKind::Snooze { .. }
                | DirectiveKind::Fresh { .. }
                | DirectiveKind::TaskTag { .. }
                | DirectiveKind::SaseSet { .. }
                | DirectiveKind::SaseClear
                | DirectiveKind::SaseIncomplete => {}
            },
            DirectiveOccurrence::Incomplete { span } => {
                return Err((
                    incomplete_directive_error(),
                    "incomplete_directive",
                    span.clone(),
                ));
            }
            DirectiveOccurrence::Unknown { span, raw } => {
                return Err((
                    unknown_directive_error(raw),
                    "unknown_directive",
                    span.clone(),
                ));
            }
            DirectiveOccurrence::Invalid {
                span,
                message,
                code,
                ..
            } => {
                return Err((message.clone(), *code, span.clone()));
            }
            DirectiveOccurrence::Escaped { .. } => {}
        }
    }
    Ok(directives)
}

/// Line-owned clip duplicate check: `%c` may appear once per physical
/// line. `%n`/`%t`/`%l` stay item-scoped via [`resolve_item_scoped`].
pub(crate) fn refuse_same_line_clip_duplicate(
    occurrences: &[DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
) -> Result<(), (String, &'static str, Range<usize>)> {
    if let Some(span) = super::clip_placement::same_line_clip_duplicate_span(
        occurrences,
        line_start,
        line_end,
    ) {
        return Err((
            super::clip_placement::same_line_clip_duplicate_error(),
            "duplicate_capture_marker",
            span,
        ));
    }
    Ok(())
}

fn authored_body(line: &str, max_level: u8) -> (usize, &str) {
    super::draft::strip_authored_bullet(line, max_level)
        .map_or((0, line), |(_, body_start, body)| (body_start, body))
}

fn whitespace_tokens(line: &str) -> Vec<(usize, usize)> {
    let mut tokens = Vec::new();
    let mut start = None;
    for (index, character) in line.char_indices() {
        if character.is_whitespace() {
            if let Some(token_start) = start.take() {
                tokens.push((token_start, index));
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(token_start) = start {
        tokens.push((token_start, line.len()));
    }
    tokens
}

fn edge_run_is_transparent(
    line: &str,
    mut cursor: usize,
    limit: usize,
    allowed: &[Range<usize>],
) -> bool {
    while cursor < limit {
        while cursor < limit
            && line[cursor..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
        {
            cursor += line[cursor..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(1);
        }
        if cursor == limit {
            return true;
        }
        let Some(span) = allowed
            .iter()
            .filter(|span| span.start == cursor && span.end <= limit)
            .max_by_key(|span| span.end)
        else {
            return false;
        };
        cursor = span.end;
    }
    true
}

fn shift_occurrence(occurrence: &mut DirectiveOccurrence, base: usize) {
    let shift = |span: &mut Range<usize>| {
        span.start += base;
        span.end += base;
    };
    match occurrence {
        DirectiveOccurrence::Complete { kind, span } => {
            if let DirectiveKind::SaseSet {
                delimiter_end,
                payload_start,
            } = kind
            {
                *delimiter_end += base;
                *payload_start += base;
            }
            shift(span);
        }
        DirectiveOccurrence::Incomplete { span }
        | DirectiveOccurrence::Unknown { span, .. }
        | DirectiveOccurrence::Invalid { span, .. }
        | DirectiveOccurrence::Escaped { span } => shift(span),
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    #[test]
    fn directive_registry_drives_classification_and_error_copy() {
        assert_eq!(
            registry().iter().map(|spec| spec.token).collect::<Vec<_>>(),
            vec!["%c", "%n", "%t", "%l", "%s", "%z", "%p", "%f", "%o"],
        );
        assert!(matches!(
            classify_token("%n", 0..2),
            DirectiveOccurrence::Complete {
                kind: DirectiveKind::Note,
                ..
            }
        ));
        assert!(matches!(
            classify_token("%s3", 0..3),
            DirectiveOccurrence::Complete {
                kind: DirectiveKind::Schedule { offset: 3 },
                ..
            }
        ));
        assert!(matches!(
            classify_token("%p", 0..2),
            DirectiveOccurrence::Complete {
                kind: DirectiveKind::Priority { level: 1 },
                ..
            }
        ));
        assert!(matches!(
            classify_token("%z1530", 0..6),
            DirectiveOccurrence::Complete {
                kind: DirectiveKind::Snooze { .. },
                ..
            }
        ));
        assert_eq!(incomplete_directive_error(), "`%` is incomplete: add a directive (`%c`, `%n`, `%t`, `%l`, `%s`, `%z`, `%p`, `%f`, `%o:<tag>`), or write `\\%` to keep a literal `%`");
        assert_eq!(unknown_directive_error("%x"), "`%x` is not a capture directive; write `%c`, `%n`, `%t`, `%l`, `%s`, `%z`, `%p`, `%f`, `%o:<tag>`, or `\\%x` to keep the text");
        let tag = registry().iter().find(|spec| spec.token == "%o").unwrap();
        assert_eq!((tag.name, tag.summary), ("Tag", "Add a tag to this task"));
    }

    fn task_tag(name: Option<&str>, bare: bool) -> DirectiveKind {
        DirectiveKind::TaskTag {
            name: name.map(TaskTagName::new),
            bare,
        }
    }

    fn invalid(token: &str) -> (String, Option<String>, &'static str) {
        match classify_token(token, 0..token.len()) {
            DirectiveOccurrence::Invalid {
                message,
                rewrite,
                code,
                ..
            } => (message, rewrite, code),
            other => panic!("{token}: expected invalid, got {other:?}"),
        }
    }

    #[test]
    fn clip_tokens_read_one_count_then_one_file_mark() {
        for (token, count, as_file) in [
            ("%c", 1, false),
            ("%c1", 1, false),
            ("%c20", 20, false),
            ("%c!", 1, true),
            ("%c1!", 1, true),
            ("%c3!", 3, true),
        ] {
            let span = 0..token.len();
            let occurrence = classify_token(token, span.clone());
            let request = occurrence.clip_request().expect(token);
            assert_eq!(request.count(), Some(count), "{token}");
            assert_eq!(request.as_file, as_file, "{token}");
            assert_eq!(
                display_token(&occurrence),
                token.replacen("%c1", "%c", 1),
                "{token}"
            );
        }
        for (token, rewrite) in [
            ("%c!3", Some("%c3!")),
            ("%c!1", Some("%c!")),
            ("%c!!", Some("%c!")),
            ("%c!3!", Some("%c3!")),
            ("%c3!4", None),
            ("%c0", None),
            ("%c0!", None),
            ("%c!03", None),
            ("%c18446744073709551616!", None),
        ] {
            let (_, found, code) = invalid(token);
            assert_eq!(found.as_deref(), rewrite, "{token}");
            assert_eq!(code, "unknown_directive", "{token}");
        }
        for token in [
            "%clip",
            "%clip!",
            "%c3x",
            "%cx*",
            "%c3:text-0123456789abcdef",
            "%C!",
            "%C:text-0123456789abcdef",
        ] {
            assert_eq!(parse_clip_token(token), None, "{token}");
            assert!(
                matches!(
                    classify_token(token, 0..token.len()),
                    DirectiveOccurrence::Unknown { .. }
                ),
                "{token}"
            );
        }
    }

    #[test]
    fn a_final_star_asks_for_the_clip_while_drafting() {
        for (token, canonical, count, as_file) in [
            ("%c*", "%c*", 1, false),
            ("%c1*", "%c*", 1, false),
            ("%c3*", "%c3*", 3, false),
            ("%c!*", "%c!*", 1, true),
            ("%c3!*", "%c3!*", 3, true),
        ] {
            let occurrence = classify_token(token, 0..token.len());
            let request = occurrence.clip_request().expect(token);
            assert!(request.is_pending(), "{token}");
            assert_eq!(request.count(), Some(count), "{token}");
            assert_eq!(request.as_file, as_file, "{token}");
            assert_eq!(display_token(&occurrence), canonical, "{token}");
            assert!(is_pending_clip_token(token), "{token}");
            let live = request.without_star();
            assert_eq!(live.token(), canonical.replace('*', ""), "{token}");
            assert!(!is_pending_clip_token(&live.token()), "{token}");
        }
        for (token, rewrite) in [
            ("%c**", Some("%c*")),
            ("%c*!", Some("%c!*")),
            ("%c*3", Some("%c3*")),
            ("%c!3*", Some("%c3!*")),
            ("%c*3!", Some("%c3!*")),
            ("%c3*4", None),
            ("%c0*", None),
            ("%c03*", None),
        ] {
            let (message, found, code) = invalid(token);
            assert_eq!(found.as_deref(), rewrite, "{token}");
            assert_eq!(code, "unknown_directive", "{token}");
            assert!(message.contains("*`"), "{message}");
            assert!(!is_pending_clip_token(token), "{token}");
        }
        assert_eq!(
            invalid("%c*!").0,
            "`%c*!` is invalid: write the count, one `!`, then one `*` (`%c!*`)"
        );
        assert_eq!(
            invalid("%c03!*").0,
            "`%c03!*` is invalid: don't pad the count with zeros (`%c3!*`)"
        );
    }

    #[test]
    fn a_saved_clip_token_is_one_whole_name_then_one_file_mark() {
        const NAME: &str = "image-7f3a9c124028b51e";
        for (token, as_file) in
            [(format!("%c:{NAME}"), false), (format!("%c:{NAME}!"), true)]
        {
            let occurrence = classify_token(&token, 0..token.len());
            let request = occurrence.clip_request().expect(&token);
            assert_eq!(
                request.source,
                ClipSource::Pinned(ClipPinName::parse(NAME).expect("name")),
            );
            assert_eq!(request.count(), None, "{token}");
            assert_eq!(request.as_file, as_file, "{token}");
            assert_eq!(display_token(&occurrence), token);
        }
        for (marks, fixed) in
            [("*", ""), ("!!", "!"), ("!*", "!"), ("*!", "!"), ("**", "")]
        {
            let token = format!("%c:{NAME}{marks}");
            let (message, rewrite, code) = invalid(&token);
            assert_eq!(rewrite, Some(format!("%c:{NAME}{fixed}")), "{token}");
            assert_eq!(code, "unknown_directive", "{token}");
            assert_eq!(
                message.contains("takes no `*`"),
                marks.contains('*'),
                "{message}"
            );
        }
        for token in [
            "%c:",
            "%c:!",
            "%c:*",
            "%c:x",
            "%c:audio-7f3a9c124028b51e",
            "%c:image-7f3a9c124028b51",
            "%c:image-7f3a9c124028b51e0",
            "%c:image-7F3A9C124028B51E",
            "%c:image-7f3a9c124028b51e,",
            "%c:../image-7f3a9c124028b51e",
        ] {
            let (message, rewrite, code) = invalid(token);
            assert!(message.contains("type `%c*`"), "{message}");
            assert_eq!(rewrite, None, "{token}");
            assert_eq!(code, "unknown_directive", "{token}");
        }
        // Only an edge token is a directive, and `\` keeps the text.
        let line = format!("%c:{NAME}");
        assert_eq!(scan_line(&format!("Use {line} here"), 0), []);
        let escaped = scan_line(&format!("Use \\{line}"), 0);
        assert!(
            matches!(escaped[..], [DirectiveOccurrence::Escaped { .. }]),
            "{escaped:?}"
        );
    }

    #[test]
    fn percent_o_family_lexes_without_config() {
        for (token, kind) in [
            ("%o", task_tag(None, true)),
            ("%o:", task_tag(None, false)),
            ("%o:agent", task_tag(Some("agent"), false)),
            ("%o:AGENT", task_tag(Some("AGENT"), false)),
            ("%o:area/sub-tag", task_tag(Some("area/sub-tag"), false)),
            ("%o:agnet", task_tag(Some("agnet"), false)),
        ] {
            assert_eq!(
                classify_token(token, 0..token.len()),
                DirectiveOccurrence::Complete {
                    kind,
                    span: 0..token.len()
                },
                "{token}"
            );
        }
        assert_eq!(
            invalid("%o;agent"),
            (
                "`%o;agent` is invalid: write `%o:agent`".to_string(),
                Some("%o:agent".to_string()),
                "unknown_directive"
            )
        );
        assert_eq!(invalid("%o;").1.as_deref(), Some("%o:"));
        for (token, rewrite) in [("%off", "%o:off"), ("%on", "%o:on")] {
            let (message, found, code) = invalid(token);
            assert_eq!(
                message,
                format!(
                    "`{token}` is not a capture directive — write `{rewrite}` to tag this task"
                )
            );
            assert_eq!(found.as_deref(), Some(rewrite));
            assert_eq!(code, "unknown_directive");
        }
        // Malformed remainders get no lexer rewrite: only the resolver
        // knows whether they name a catalog tag.
        assert_eq!(invalid("%oagent").1, None);
        assert_eq!(invalid("%o:#agent").1, None);
        assert_eq!(
            invalid("%a"),
            (
                "`%a` is now `%o:agent` — write `%o:agent` to tag this task #agent".to_string(),
                Some("%o:agent".to_string()),
                RETIRED_AGENT_MARKER_CODE
            )
        );
        for token in ["%agent", "%apple", "%A", "%hide", "%O"] {
            assert!(
                matches!(
                    classify_token(token, 0..token.len()),
                    DirectiveOccurrence::Unknown { .. }
                ),
                "{token}"
            );
        }
        assert!(is_task_occurrence(&classify_token("%a", 0..2)));
        assert!(!is_task_occurrence(&classify_token("%agent", 0..6)));
    }

    #[test]
    fn resolver_teaches_malformed_and_unclaimed_tag_spellings() {
        let catalog = task_tags::TaskTagCatalog::builtin_ref();
        assert_eq!(malformed_task_tag_remainder("%oagent"), Some("agent"));
        assert_eq!(malformed_task_tag_remainder("%o:#agent"), Some("agent"));
        assert_eq!(malformed_task_tag_remainder("%o:agent"), None);
        assert_eq!(malformed_task_tag_remainder("%o;agent"), None);
        assert_eq!(malformed_task_tag_remainder("%o"), None);
        assert_eq!(
            malformed_task_tag_teaching("%oAgent", catalog),
            Some((
                "`%oAgent` is invalid: write `%o:agent`".to_string(),
                "%o:agent".to_string()
            ))
        );
        assert_eq!(malformed_task_tag_teaching("%oapple", catalog), None);
        assert_eq!(
            unknown_task_tag_teaching("%agent", catalog),
            Some((
                "`%agent` is not a capture directive — write `%o:agent` to tag this task".to_string(),
                "%o:agent".to_string()
            ))
        );
        assert_eq!(
            unknown_task_tag_teaching("%Hide", catalog).map(|found| found.1),
            Some("%o:hide".to_string())
        );
        assert_eq!(unknown_task_tag_teaching("%apple", catalog), None);
    }

    #[test]
    fn line_resolver_asks_its_questions_in_typed_order() {
        let catalog = task_tags::TaskTagCatalog::builtin_ref();
        let resolve = |line: &str, child: bool| {
            let occurrences = scan_line(line, 0);
            let mut markers = TerminalMarkers::default();
            let (spans, errors) = apply_line_task_directives(
                &mut markers,
                &occurrences,
                0,
                line.len(),
                child,
                catalog,
            );
            let names = markers
                .task_tags
                .iter()
                .map(|intent| intent.name.as_str().to_string())
                .collect::<Vec<_>>();
            let errors = errors
                .into_iter()
                .map(|error| (error.code, error.rewrite))
                .collect::<Vec<_>>();
            (names, spans, errors)
        };
        let (names, spans, errors) = resolve("Fix %o:AGENT %o:off", false);
        assert_eq!(names, ["agent", "off"]);
        assert!(errors.is_empty());
        assert_eq!(
            spans,
            [
                (SpanKind::TaskTagSigil, 4, 7),
                (SpanKind::TaskTag, 7, 12),
                (SpanKind::TaskTagSigil, 13, 16),
                (SpanKind::TaskTag, 16, 19),
            ]
        );
        for (line, code, rewrite) in [
            ("Fix %o", INCOMPLETE_TASK_TAG_CODE, Some("%o:off")),
            ("Fix %o:", INCOMPLETE_TASK_TAG_CODE, None),
            ("Fix %o:agnet", TAG_NOT_CONFIGURED_CODE, Some("%o:agent")),
            ("Fix %o:of", TAG_NOT_CONFIGURED_CODE, None),
            ("Fix %o:ref", TAG_BOB_OWNED_CODE, None),
            ("Fix %o:untracked", TAG_BOB_OWNED_CODE, Some("%o:off")),
            ("Fix %oagent", "unknown_directive", Some("%o:agent")),
            ("Fix %oapple", "unknown_directive", None),
            ("Fix %a", RETIRED_AGENT_MARKER_CODE, Some("%o:agent")),
        ] {
            let (names, _, errors) = resolve(line, false);
            assert!(names.is_empty(), "{line}");
            assert_eq!(errors, [(code, rewrite.map(str::to_string))], "{line}");
        }
        // Same tag twice: a duplicate; same group: a conflict on the later
        // typed tag, whichever group member came first.
        let (names, _, errors) = resolve("Fix %o:hide %o:HIDE", false);
        assert_eq!(names, ["hide"]);
        assert_eq!(errors, [("duplicate_capture_marker", None)]);
        let (names, _, errors) = resolve("Fix %o:on %o:off", false);
        assert_eq!(names, ["on"]);
        assert_eq!(errors, [(TAG_CONFLICT_CODE, None)]);
        let (names, _, errors) = resolve("Fix %o:agent %o:hide", false);
        assert_eq!(names, ["agent", "hide"]);
        assert!(errors.is_empty());
        // Child lines refuse a resolved tag; an unresolved name reports
        // its catalog refusal first.
        let (_, _, errors) = resolve("note %o:off", true);
        assert_eq!(errors, [("unknown_directive", None)]);
        let (_, _, errors) = resolve("note %o:nope", true);
        assert_eq!(errors[0].0, TAG_NOT_CONFIGURED_CODE);
    }

    #[test]
    fn task_occurrences_skip_item_resolve() {
        let schedule = scan_line("%s3 Buy milk", 0);
        let resolved = resolve_item_scoped(&schedule)
            .expect("task directives skip resolve");
        assert!(resolved.clip.is_none());
        assert!(!resolved.note);

        let mixed = scan_line("%s3 Buy milk %c", 0);
        let resolved =
            resolve_item_scoped(&mixed).expect("task plus clip compose");
        assert!(resolved.clip.is_some());
    }

    #[test]
    fn malformed_schedule_and_priority_teach_replacements() {
        match classify_token("%s:3", 0..4) {
            DirectiveOccurrence::Invalid {
                message, rewrite, ..
            } => {
                assert!(message.contains("%s3"));
                assert_eq!(rewrite.as_deref(), Some("%s3"));
            }
            other => panic!("expected invalid, got {other:?}"),
        }
        match classify_token("%s01", 0..5) {
            DirectiveOccurrence::Invalid {
                message, rewrite, ..
            } => {
                assert!(message.contains("don't pad"));
                assert_eq!(rewrite.as_deref(), Some("%s1"));
            }
            other => panic!("expected invalid, got {other:?}"),
        }
        match classify_token("%p0", 0..3) {
            DirectiveOccurrence::Invalid {
                message, rewrite, ..
            } => {
                assert!(message.contains("%f0"));
                assert!(rewrite.is_none());
            }
            other => panic!("expected invalid, got {other:?}"),
        }
        match classify_token("%z:1530", 0..7) {
            DirectiveOccurrence::Invalid {
                message, rewrite, ..
            } => {
                assert!(message.contains("%z1530"));
                assert_eq!(rewrite.as_deref(), Some("%z1530"));
            }
            other => panic!("expected invalid, got {other:?}"),
        }
    }

    #[test]
    fn later_noncomplete_marker_keeps_its_own_diagnostic() {
        let incomplete = scan_line("Fix sink %c %", 0);
        let error = resolve_item_scoped(&incomplete).unwrap_err();
        assert_eq!(error.1, "incomplete_directive");
        assert_eq!(error.2, 12..13);

        let unknown = scan_line("Fix sink %c %x", 0);
        let error = resolve_item_scoped(&unknown).unwrap_err();
        assert_eq!(error.1, "unknown_directive");
        assert_eq!(error.2, 12..14);

        // `%c` is content scoped, so the item resolver allows repeats;
        // the same physical line refuses them per line instead.
        let same_line = scan_line("Fix sink %c %c", 0);
        let resolved =
            resolve_item_scoped(&same_line).expect("clip repeats allowed");
        assert!(resolved.clip.is_some());
        let error = refuse_same_line_clip_duplicate(&same_line, 0, 15)
            .expect_err("same line refuses");
        assert_eq!(error.1, "duplicate_capture_marker");
        assert!(error.0.contains("once per line"));
    }
}
