//! Offset-preserving `%` directive lexer.
//!
//! Directives sit at either edge of any physical line of an item, with only
//! other markers between the token and that edge. The lexer is the sole
//! recognizer of `%` spellings: item directives (`%c` / `%c<N>`, `%n`,
//! `%t`, `%l`) and task directives (`%s` / `%s<N>`, `%p` / `%p<N>`,
//! `%z<when>`, `%f` / `%f0`, `%o`, `%a`). Every other `%…` token at an edge
//! is unknown, and a bare `%` is incomplete. Task occurrences never enter
//! item-wide [`resolve`].

use super::dependencies::{
    is_trailing_transparent, protected_ranges, scan_line_blocked_tasks,
    scan_line_dependencies, ScannedDependency,
};
use super::editor_model::{DiagnosticRewrite, SpanKind};
use super::editor_parse::tokenize_line_with_spans;
use super::model::{CaptureItem, ClipRequest, RawLine, TerminalMarkers, Token};
use super::relations::scan_line_relations;
use super::relations::ScannedRelation;
use super::snooze::SnoozeIntent;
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
        name: "Off-clock",
        summary: "Tag this task #off",
        duplicate_label: "directive (%o)",
        scope: DirectiveScope::Task,
    },
    DirectiveSpec {
        token: "%a",
        name: "Agent",
        summary: "Tag this task #agent",
        duplicate_label: "directive (%a)",
        scope: DirectiveScope::Task,
    },
];

pub(crate) fn registry() -> &'static [DirectiveSpec] {
    DIRECTIVE_SPECS
}

fn token_matches(spec: &DirectiveSpec, token: &str) -> bool {
    match spec.token {
        "%c" => {
            token == spec.token
                || token.strip_prefix(spec.token).is_some_and(|suffix| {
                    !suffix.is_empty()
                        && suffix.bytes().all(|byte| byte.is_ascii_digit())
                })
        }
        "%s" | "%p" | "%z" | "%f" | "%o" | "%a" => {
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
    },
    Escaped {
        span: Range<usize>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DirectiveKind {
    Clip { count: NonZeroUsize },
    Note,
    Template,
    Listen,
    Schedule { offset: u64 },
    Priority { level: u64 },
    Snooze { raw: String },
    Fresh { ready: bool },
    OffClock,
    AgentRequest,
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
                kind: DirectiveKind::Clip { count },
                ..
            } => Some(ClipRequest::from_count(*count)),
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
        .map(|spec| format!("`{}`", spec.token))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn directive_not_applicable_error() -> String {
    "`%l` queues companion audio for a bare URL".to_string()
}

pub(crate) fn template_directive_misplaced_error() -> String {
    "`%t` marks the first item as the template".to_string()
}

pub(crate) fn invalid_clip_count_error(token: &str) -> String {
    if token
        .strip_prefix("%c")
        .is_some_and(|digits| digits.starts_with('0') && digits.len() > 1)
    {
        let rest = token.trim_start_matches("%c0");
        let example = if rest.is_empty() { "3" } else { rest };
        return format!(
            "`{token}` is invalid: don't pad the count with zeros (`%c{example}`)"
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
    let (body_start, body) = match child_cap {
        Some(max_level) => authored_body(line, max_level),
        None => (0, line),
    };
    let protected = protected_ranges(body);
    let dependency_scans = scan_line_dependencies(body, 0)
        .into_iter()
        .chain(scan_line_blocked_tasks(body, 0))
        .collect::<Vec<_>>();
    let relation_scans = scan_line_relations(body, 0);
    let modifier_protected = dependency_scans
        .iter()
        .map(|scan| scan.start()..scan.end())
        .chain(relation_scans.iter().map(|scan| scan.start()..scan.end()))
        .collect::<Vec<_>>();

    let mut candidates = Vec::new();
    for (start, end) in whitespace_tokens(body) {
        let token = &body[start..end];
        if !is_directive_token(token)
            || protected.iter().any(|(protected_start, protected_end)| {
                *protected_start < end && start < *protected_end
            })
            || modifier_protected
                .iter()
                .any(|span| span.start < end && start < span.end)
        {
            continue;
        }
        candidates.push(Candidate {
            occurrence: classify_token(token, start..end),
            edge_start: start,
            edge_end: end,
        });
    }

    let mut allowed = Vec::<Range<usize>>::new();
    for candidate in &candidates {
        allowed.push(candidate.edge_start..candidate.edge_end);
    }
    for (start, end) in whitespace_tokens(body) {
        if is_trailing_transparent(&body[start..end]) {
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
            ScannedRelation::Invalid(_) | ScannedRelation::Escaped { .. } => {}
        }
    }

    candidates
        .into_iter()
        .filter_map(|mut candidate| {
            let leading = edge_run_is_transparent(
                body,
                0,
                candidate.edge_start,
                &allowed,
            );
            let trailing = edge_run_is_transparent(
                body,
                candidate.edge_end,
                body.len(),
                &allowed,
            );
            if !leading && !trailing {
                return None;
            }
            shift_occurrence(&mut candidate.occurrence, base + body_start);
            Some(candidate.occurrence)
        })
        .collect()
}

struct Candidate {
    occurrence: DirectiveOccurrence,
    edge_start: usize,
    edge_end: usize,
}

fn classify_token(token: &str, span: Range<usize>) -> DirectiveOccurrence {
    if let Some(rest) = token.strip_prefix('\\')
        && rest.starts_with('%')
    {
        return DirectiveOccurrence::Escaped { span };
    }
    if token == "%" {
        return DirectiveOccurrence::Incomplete { span };
    }
    if let Some(spec) =
        registry().iter().find(|spec| token_matches(spec, token))
    {
        return match spec.token {
            "%c" => classify_clip(
                token,
                token.strip_prefix("%c").unwrap_or(""),
                span,
            ),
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
            "%o" => classify_offclock(
                token,
                token.strip_prefix("%o").unwrap_or(""),
                span,
            ),
            "%a" => classify_agent_request(
                token,
                token.strip_prefix("%a").unwrap_or(""),
                span,
            ),
            _ => unreachable!("registry token has a classifier"),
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
pub(crate) fn occurrence_family(
    occurrence: &DirectiveOccurrence,
) -> Option<&'static str> {
    match occurrence {
        DirectiveOccurrence::Complete { kind, .. } => match kind {
            DirectiveKind::Fresh { .. } => Some("fresh"),
            DirectiveKind::Schedule { .. } => Some("schedule"),
            DirectiveKind::Snooze { .. } => Some("snooze"),
            DirectiveKind::Priority { .. } => Some("priority"),
            DirectiveKind::OffClock => Some("off_clock"),
            DirectiveKind::AgentRequest => Some("agent_request"),
            _ => None,
        },
        DirectiveOccurrence::Invalid { raw, .. }
        | DirectiveOccurrence::Unknown { raw, .. } => {
            ["%f", "%s", "%z", "%p", "%o", "%a"].into_iter().find_map(
                |prefix| {
                    raw.starts_with(prefix).then_some(match prefix {
                        "%f" => "fresh",
                        "%s" => "schedule",
                        "%z" => "snooze",
                        "%p" => "priority",
                        "%o" => "off_clock",
                        "%a" => "agent_request",
                        _ => unreachable!(),
                    })
                },
            )
        }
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

/// Capture's duplicate-marker teaching copy for a repeated task directive
/// family, shared with the completion menu's disabled rows.
pub(crate) fn duplicate_task_family_message(family: &str) -> Option<String> {
    let token = match family {
        "fresh" => "%f",
        "schedule" => "%s",
        "snooze" => "%z",
        "priority" => "%p",
        "off_clock" => "%o",
        "agent_request" => "%a",
        _ => return None,
    };
    Some(super::line::duplicate_marker_error(
        duplicate_label_for_token(token),
    ))
}

fn classify_clip(
    token: &str,
    rest: &str,
    span: Range<usize>,
) -> DirectiveOccurrence {
    if rest.is_empty() {
        return DirectiveOccurrence::Complete {
            kind: DirectiveKind::Clip {
                count: NonZeroUsize::MIN,
            },
            span,
        };
    }
    if !rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return DirectiveOccurrence::Unknown {
            span,
            raw: token.to_string(),
        };
    }
    if rest.starts_with('0') {
        return DirectiveOccurrence::Invalid {
            span,
            raw: token.to_string(),
            message: invalid_clip_count_error(token),
            rewrite: None,
        };
    }
    match rest.parse::<usize>().ok().and_then(NonZeroUsize::new) {
        Some(count) => DirectiveOccurrence::Complete {
            kind: DirectiveKind::Clip { count },
            span,
        },
        None => DirectiveOccurrence::Invalid {
            span,
            raw: token.to_string(),
            message: invalid_clip_count_error(token),
            rewrite: None,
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

fn classify_offclock(
    token: &str,
    rest: &str,
    span: Range<usize>,
) -> DirectiveOccurrence {
    if rest.is_empty() {
        return DirectiveOccurrence::Complete {
            kind: DirectiveKind::OffClock,
            span,
        };
    }
    if token == "%on" {
        return invalid_directive(
            token,
            span,
            "`%on` is not a capture directive: `%o` tags a new task `#off`; write `#on` to keep a task on the clock".to_string(),
            None,
        );
    }
    invalid_directive(
        token,
        span,
        format!(
            "`{token}` is invalid: `%o` takes no argument and writes `#off`"
        ),
        Some("%o".to_string()),
    )
}

fn classify_agent_request(
    token: &str,
    rest: &str,
    span: Range<usize>,
) -> DirectiveOccurrence {
    if rest.is_empty() {
        return DirectiveOccurrence::Complete {
            kind: DirectiveKind::AgentRequest,
            span,
        };
    }
    invalid_directive(
        token,
        span,
        format!(
            "`{token}` is invalid: `%a` takes no argument and writes `#agent`"
        ),
        Some("%a".to_string()),
    )
}

/// Existing-task refusal copy owned by the registry for `%a`.
pub(crate) fn agent_request_existing_task_error() -> String {
    "`%a` tags a new task #agent; this item edits an existing task — edit the task line to add #agent".to_string()
}

/// Child-line refusal copy owned by the registry for `%a`.
pub(crate) fn agent_request_child_line_error() -> String {
    "`%a` tags the task its own line writes — put it on the task's line"
        .to_string()
}

/// Duplicate request-tag copy owned by the registry for `%a`.
pub(crate) fn agent_request_duplicate_error(tag: &str) -> String {
    format!(
        "`%a` writes `#agent`, but this line already has `{tag}` — keep one"
    )
}

/// Project-capture refusal copy owned by the registry for `%a`.
pub(crate) fn agent_request_project_error() -> String {
    "`%a` tags a new task #agent; this item creates a project — add #agent to a task in the new project note".to_string()
}

/// The first request-family tag already on a line's writable text, as the
/// vault reads it (code spans and Markdown links ignored).
pub(crate) fn existing_agent_request_tag(body: &str) -> Option<String> {
    crate::native::agent_tags::line_tags(body)
        .first()
        .map(|entry| {
            let lower = entry.tag;
            body.split_whitespace()
                .map(|token| {
                    token.trim_end_matches([
                        ']', ')', '}', ':', '.', ',', ';', '!', '?',
                    ])
                })
                .find(|token| token.eq_ignore_ascii_case(lower))
                .unwrap_or(lower)
                .to_string()
        })
}

/// Line-level `%a` error: child-line refusal plus a request-family
/// duplicate check against the owning line's writable text.
pub(crate) fn agent_request_line_error(
    body: &str,
    occurrence: &DirectiveOccurrence,
    child_line: bool,
) -> Option<LineTaskError> {
    let span = occurrence.span().clone();
    if child_line {
        return Some(LineTaskError {
            message: agent_request_child_line_error(),
            code: "unknown_directive",
            span,
            rewrite: None,
        });
    }
    existing_agent_request_tag(body).map(|tag| LineTaskError {
        message: agent_request_duplicate_error(&tag),
        code: "duplicate_capture_marker",
        span,
        rewrite: None,
    })
}

/// Existing-task refusal copy owned by the registry for `%o`.
pub(crate) fn off_clock_existing_task_error() -> String {
    "`%o` tags a new task off-clock; this item edits an existing task — edit the task line to add #off".to_string()
}

/// Child-line refusal copy owned by the registry for `%o`.
pub(crate) fn off_clock_child_line_error() -> String {
    "`%o` tags the task its own line writes — put it on the task's line"
        .to_string()
}

/// Duplicate clock-tag conflict copy owned by the registry for `%o`.
pub(crate) fn off_clock_duplicate_error(tag: &str) -> String {
    format!("`%o` writes `#off`, but this line already has `{tag}` — keep one")
}

/// `#on` conflict copy owned by the registry for `%o`.
pub(crate) fn off_clock_conflict_error() -> String {
    "`%o` makes this task off-clock, but `#on` keeps it on the clock — keep one"
        .to_string()
}

/// Project-capture refusal copy owned by the registry for `%o`.
pub(crate) fn off_clock_project_error() -> String {
    "`%o` tags a new task off-clock; this item creates a project — set `offclock: true` in the new project note to default its tasks off-clock".to_string()
}

/// Line-level `%o` error: child-line refusal plus clock-tag duplicate and
/// conflict checks against the owning line's writable text. Returns the
/// first error, if any. Uses `clock_tags::line_clock_tag` so the check
/// matches how the vault reads that line (code spans and Markdown links
/// stay ignored; child lines never count).
pub(crate) fn off_clock_line_error(
    body: &str,
    occurrence: &DirectiveOccurrence,
    child_line: bool,
) -> Option<LineTaskError> {
    let span = occurrence.span().clone();
    if child_line {
        return Some(LineTaskError {
            message: off_clock_child_line_error(),
            code: "unknown_directive",
            span,
            rewrite: None,
        });
    }
    match crate::native::clock_tags::line_clock_tag(body) {
        crate::native::clock_tags::ClockTag::Off { deprecated } => {
            let tag = if deprecated.is_empty() {
                "#off".to_string()
            } else {
                deprecated
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "#off".to_string())
            };
            Some(LineTaskError {
                message: off_clock_duplicate_error(&tag),
                code: "duplicate_capture_marker",
                span,
                rewrite: None,
            })
        }
        crate::native::clock_tags::ClockTag::On => Some(LineTaskError {
            message: off_clock_conflict_error(),
            code: "off_clock_conflict",
            span,
            rewrite: None,
        }),
        crate::native::clock_tags::ClockTag::Conflict { .. } => {
            // `#on` wins the vault read; report the `#on` conflict copy.
            Some(LineTaskError {
                message: off_clock_conflict_error(),
                code: "off_clock_conflict",
                span,
                rewrite: None,
            })
        }
        crate::native::clock_tags::ClockTag::None => None,
    }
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
        DirectiveKind::OffClock => Some(SpanKind::OffClock),
        DirectiveKind::AgentRequest => Some(SpanKind::AgentRequest),
        _ => None,
    }
}

pub(crate) fn is_task_occurrence(occurrence: &DirectiveOccurrence) -> bool {
    match occurrence {
        DirectiveOccurrence::Complete { kind, .. } => {
            task_span_kind(kind).is_some()
        }
        DirectiveOccurrence::Invalid { raw, .. } => {
            registry().iter().any(|spec| {
                spec.scope == DirectiveScope::Task && token_matches(spec, raw)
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
            DirectiveKind::OffClock => "%o".to_string(),
            DirectiveKind::AgentRequest => "%a".to_string(),
            DirectiveKind::Clip { count } if count.get() == 1 => {
                "%c".to_string()
            }
            DirectiveKind::Clip { count } => format!("%c{}", count.get()),
            DirectiveKind::Note => "%n".to_string(),
            DirectiveKind::Template => "%t".to_string(),
            DirectiveKind::Listen => "%l".to_string(),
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

/// Project complete `%s` / `%p` / `%z` / `%f` / `%o` / `%a` occurrences
/// on one physical line onto [`TerminalMarkers`]. Invalid tokens and
/// same-family duplicates become [`LineTaskError`]s; child-line `%z`,
/// `%o`, and `%a` always refuse. `%f` conflicts with `%s` / `%p` / `%z`
/// are validated after gathering the whole line so token order cannot
/// change the result.
pub(crate) fn apply_line_task_directives(
    markers: &mut TerminalMarkers,
    occurrences: &[DirectiveOccurrence],
    line_start: usize,
    line_end: usize,
    child_line: bool,
) -> (Vec<(SpanKind, usize, usize)>, Vec<LineTaskError>) {
    let mut spans = Vec::new();
    let mut errors = Vec::new();
    let mut seen_schedule = markers.scheduled_offset.is_some();
    let mut seen_priority = markers.priority_level.is_some();
    let mut seen_snooze = markers.snooze.is_some();
    let mut seen_fresh = markers.fresh.is_some();
    let mut seen_off_clock = markers.off_clock.is_some();
    let mut seen_agent_request = markers.agent_request.is_some();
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
                DirectiveKind::OffClock => {
                    if child_line {
                        errors.push(LineTaskError {
                            message: off_clock_child_line_error(),
                            code: "unknown_directive",
                            span: span.clone(),
                            rewrite: None,
                        });
                        continue;
                    }
                    if seen_off_clock {
                        errors.push(duplicate_task_error("%o", span.clone()));
                        continue;
                    }
                    seen_off_clock = true;
                    markers.off_clock =
                        Some(super::model::OffClockIntent::new(Some((
                            span.start, span.end,
                        ))));
                    spans.push((SpanKind::OffClock, span.start, span.end));
                }
                DirectiveKind::AgentRequest => {
                    if child_line {
                        errors.push(LineTaskError {
                            message: agent_request_child_line_error(),
                            code: "unknown_directive",
                            span: span.clone(),
                            rewrite: None,
                        });
                        continue;
                    }
                    if seen_agent_request {
                        errors.push(duplicate_task_error("%a", span.clone()));
                        continue;
                    }
                    seen_agent_request = true;
                    markers.agent_request =
                        Some(super::model::AgentRequestIntent::new(Some((
                            span.start, span.end,
                        ))));
                    spans.push((SpanKind::AgentRequest, span.start, span.end));
                }
                _ => {}
            },
            DirectiveOccurrence::Invalid {
                span,
                raw,
                message,
                rewrite,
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
                if child_line && raw.starts_with("%o") {
                    errors.push(LineTaskError {
                        message: off_clock_child_line_error(),
                        code: "unknown_directive",
                        span: span.clone(),
                        rewrite: None,
                    });
                    continue;
                }
                if child_line && raw.starts_with("%a") {
                    errors.push(LineTaskError {
                        message: agent_request_child_line_error(),
                        code: "unknown_directive",
                        span: span.clone(),
                        rewrite: None,
                    });
                    continue;
                }
                errors.push(LineTaskError {
                    message: message.clone(),
                    code: "unknown_directive",
                    span: span.clone(),
                    rewrite: rewrite.clone(),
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
    scan_line_inner(
        line.text,
        line.start,
        child_line.then_some(super::draft::TWO_LEVEL_CAP),
    )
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

pub(crate) fn collect_item(item: &CaptureItem<'_>) -> Vec<DirectiveOccurrence> {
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
            scan_line_inner(item_line.raw.text, item_line.raw.start, child)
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
            | DirectiveKind::OffClock
            | DirectiveKind::AgentRequest => None,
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
        .filter(|occurrence| !is_task_occurrence(occurrence))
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
            DirectiveOccurrence::Invalid { message, .. } => {
                (message.clone(), "unknown_directive")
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
                | DirectiveKind::OffClock
                | DirectiveKind::AgentRequest => {}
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
            DirectiveOccurrence::Invalid { span, message, .. } => {
                return Err((
                    message.clone(),
                    "unknown_directive",
                    span.clone(),
                ));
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
        DirectiveOccurrence::Complete { span, .. }
        | DirectiveOccurrence::Incomplete { span }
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
            vec!["%c", "%n", "%t", "%l", "%s", "%z", "%p", "%f", "%o", "%a"],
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
        assert_eq!(incomplete_directive_error(), "`%` is incomplete: add a directive (`%c`, `%n`, `%t`, `%l`, `%s`, `%z`, `%p`, `%f`, `%o`, `%a`), or write `\\%` to keep a literal `%`");
        assert_eq!(unknown_directive_error("%x"), "`%x` is not a capture directive; write `%c`, `%n`, `%t`, `%l`, `%s`, `%z`, `%p`, `%f`, `%o`, `%a`, or `\\%x` to keep the text");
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
