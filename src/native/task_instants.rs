//! Task birth and close minutes: the `created_at` / `closed_at`
//! companion resolver and placement helper.
//!
//! `docs/task-instants.md` is the contract and
//! `tests/fixtures/task_instants/vectors.json` is the single source of
//! truth for its behavior; bob-plugins copies those vectors byte for
//! byte. A companion is an optional, Bob-owned `[key:: YYYY-MM-DDTHH:MM]`
//! field that refines its date-only Tasks partner (`created`, or
//! `completion` / `cancelled`) to the local wall-clock minute. The Tasks
//! fields themselves stay `YYYY-MM-DD` forever.
//!
//! Readers judge one line at a time and never infer a minute from
//! frontmatter, file times, git, or inherited page fields. Only a valid
//! companion yields a minute; anything else is absent plus one issue
//! code. [`place_instant`] writes through the resolver, so it can never
//! produce a companion the resolver rejects.

use std::sync::LazyLock;

use chrono::{NaiveDate, NaiveDateTime};
use regex::Regex;

use super::freshness::placement::{
    remove_ranges_collapsing, task_status, trailing_run, TrailingRun,
};
use super::task_fields::{
    all_inline_fields, format_local_minute, parse_strict_calendar_date,
    parse_strict_local_minute,
};

/// The birth-minute companion of `created`.
pub(crate) const CREATED_AT_KEY: &str = "created_at";
/// The close-minute companion of `completion` (done) or `cancelled`.
pub(crate) const CLOSED_AT_KEY: &str = "closed_at";

const CREATED_KEY: &str = "created";
const COMPLETION_KEY: &str = "completion";
const CANCELLED_KEY: &str = "cancelled";
const REPEAT_KEY: &str = "repeat";

/// A companion key, in canonical writer order (`closed_at` before
/// `created_at`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum InstantKey {
    ClosedAt,
    CreatedAt,
}

impl InstantKey {
    /// Both keys in canonical writer order.
    pub(crate) const CANONICAL_ORDER: [Self; 2] =
        [Self::ClosedAt, Self::CreatedAt];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ClosedAt => CLOSED_AT_KEY,
            Self::CreatedAt => CREATED_AT_KEY,
        }
    }

    pub(crate) fn parse(key: &str) -> Option<Self> {
        match key {
            CLOSED_AT_KEY => Some(Self::ClosedAt),
            CREATED_AT_KEY => Some(Self::CreatedAt),
            _ => None,
        }
    }
}

/// Why a companion is not valid. Variants are in rule order: the first
/// failing rule wins, and each key gets at most one issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstantIssueCode {
    /// More than one gated occurrence of the key.
    Duplicate,
    /// The single occurrence is not canonical, or its value is not a
    /// strict minute.
    Malformed,
    /// Not in the trailing run left of the Tasks suffix of a `#task`
    /// line.
    Misplaced,
    /// `created_at` on a line with a `repeat` occurrence.
    OnRecurring,
    /// `closed_at` on an open line.
    ClosedAtOnOpenTask,
    /// The partner is not valid, or its date differs from the
    /// companion's date part.
    Mismatch,
}

impl InstantIssueCode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Duplicate => "task_time_duplicate",
            Self::Malformed => "task_time_malformed",
            Self::Misplaced => "task_time_misplaced",
            Self::OnRecurring => "task_time_on_recurring",
            Self::ClosedAtOnOpenTask => "closed_at_on_open_task",
            Self::Mismatch => "task_time_mismatch",
        }
    }
}

/// A closed task line's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseStatus {
    /// `[x]` or `[X]`, partnered by `completion`.
    Done,
    /// `[-]`, partnered by `cancelled`.
    Cancelled,
}

impl CloseStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Cancelled => "cancelled",
        }
    }

    fn partner_key(self) -> &'static str {
        match self {
            Self::Done => COMPLETION_KEY,
            Self::Cancelled => CANCELLED_KEY,
        }
    }
}

/// A `#task` line's birth: its valid `created` date, refined by a valid
/// `created_at` minute when there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CreatedInstant {
    pub(crate) date: NaiveDate,
    pub(crate) minute: Option<NaiveDateTime>,
}

/// A closed `#task` line's close: its valid partner date, refined by a
/// valid `closed_at` minute when there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClosedInstant {
    pub(crate) status: CloseStatus,
    pub(crate) date: NaiveDate,
    pub(crate) minute: Option<NaiveDateTime>,
}

/// One invalid companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InstantIssue {
    pub(crate) key: InstantKey,
    pub(crate) code: InstantIssueCode,
}

/// What [`task_instants`] read from one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskInstants {
    /// Set iff the line is a `#task` line with a valid `created`.
    pub(crate) created: Option<CreatedInstant>,
    /// Set iff the line is a closed `#task` line whose matching partner
    /// (`completion` or `cancelled`) is valid.
    pub(crate) closed: Option<ClosedInstant>,
    /// Invalid companions: `created_at` first, then `closed_at`.
    pub(crate) issues: Vec<InstantIssue>,
}

/// The result of [`place_instant`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InstantPlacement {
    /// The placed line, or the input unchanged when refused.
    pub(crate) line: String,
    /// Whether `line` differs from the input.
    pub(crate) changed: bool,
    /// The resolver's issue for the key when the placement would not be
    /// valid; the input is then returned unchanged.
    pub(crate) refused: Option<InstantIssueCode>,
}

/// Resolve the birth and close instants on one line.
pub(crate) fn task_instants(line: &str) -> TaskInstants {
    let view = LineView::new(line);
    let created_at = view.judge(InstantKey::CreatedAt);
    let closed_at = view.judge(InstantKey::ClosedAt);

    let mut issues = Vec::new();
    for (key, judgement) in [
        (InstantKey::CreatedAt, &created_at),
        (InstantKey::ClosedAt, &closed_at),
    ] {
        if let Err(code) = judgement {
            issues.push(InstantIssue { key, code: *code });
        }
    }

    let created = view
        .is_task
        .then(|| view.partner_date(CREATED_KEY))
        .flatten()
        .map(|date| CreatedInstant {
            date,
            minute: created_at.ok().flatten(),
        });
    let closed = view
        .close_status()
        .and_then(|status| {
            view.partner_date(status.partner_key())
                .map(|date| (status, date))
        })
        .map(|(status, date)| ClosedInstant {
            status,
            date,
            minute: closed_at.ok().flatten(),
        });

    TaskInstants {
        created,
        closed,
        issues,
    }
}

/// Write `[key:: minute]` in canonical position on `line`.
///
/// Every exact-key occurrence is removed first, then the trailing run
/// left of the Tasks suffix is re-emitted as the freshness group (bytes
/// and relative order kept), then both companions in canonical key order
/// (the other companion keeps its bytes), then the suffix bytes
/// unchanged. If the resolver would not accept `key` on the result, the
/// input comes back unchanged with `refused` set to the resolver's code.
pub(crate) fn place_instant(
    line: &str,
    key: InstantKey,
    minute: NaiveDateTime,
) -> InstantPlacement {
    let field = format!("[{}:: {}]", key.as_str(), format_local_minute(minute));
    let stripped = remove_instant(line, key);
    let candidate = match trailing_run(&stripped) {
        Some(run) if run.suffix_start.is_some() => {
            rebuild_run(&stripped, &run, key, &field)
        }
        // No Tasks suffix: the resolver refuses any placement, so the
        // candidate only has to carry the field.
        _ => format!("{} {field}", stripped.trim_end()),
    };
    let refusal = match LineView::new(&candidate).judge(key) {
        Ok(Some(_)) => {
            return InstantPlacement {
                changed: candidate != line,
                line: candidate,
                refused: None,
            };
        }
        Err(code) => code,
        // The field never lands inside inline code, so the resolver always
        // finds it; refuse rather than write if that ever stops holding.
        Ok(None) => InstantIssueCode::Misplaced,
    };
    InstantPlacement {
        line: line.to_string(),
        changed: false,
        refused: Some(refusal),
    }
}

/// Remove every exact-key `key` field outside inline code, collapsing
/// the whitespace each removal leaves to a single space. A field that
/// overlaps a code span stays, so a removal never re-pairs backticks. A
/// line without one comes back unchanged.
pub(crate) fn remove_instant(line: &str, key: InstantKey) -> String {
    let masked = mask_inline_code(line);
    let ranges: Vec<(usize, usize)> = all_inline_fields(&masked)
        .into_iter()
        .filter(|field| field.key == key.as_str())
        .filter(|field| {
            line.as_bytes()[field.start..field.end]
                == masked.as_bytes()[field.start..field.end]
        })
        .map(|field| (field.start, field.end))
        .collect();
    remove_ranges_collapsing(line, ranges)
}

/// Re-emit the run `[R, S)` of `line` canonically with `field` in its
/// key's slot.
fn rebuild_run(
    line: &str,
    run: &TrailingRun,
    key: InstantKey,
    field: &str,
) -> String {
    let suffix_start = run.suffix_start.unwrap_or(run.run_start);
    let trimmed_len = line.trim_end().len();
    let in_run: Vec<_> = run
        .fields
        .iter()
        .filter(|run_field| run_field.start < suffix_start)
        .collect();

    let mut output = String::with_capacity(line.len() + field.len() + 1);
    output.push_str(line[..run.run_start].trim_end());
    for run_field in &in_run {
        if InstantKey::parse(&run_field.key).is_none() {
            output.push(' ');
            output.push_str(&line[run_field.start..run_field.end]);
        }
    }
    for slot in InstantKey::CANONICAL_ORDER {
        // Same-key fields left here straddled inline code and survived
        // removal; keeping their bytes makes the resolver refuse.
        for run_field in &in_run {
            if run_field.key == slot.as_str() {
                output.push(' ');
                output.push_str(&line[run_field.start..run_field.end]);
            }
        }
        if slot == key {
            output.push(' ');
            output.push_str(field);
        }
    }
    output.push(' ');
    output.push_str(&line[suffix_start..trimmed_len]);
    output
}

/// One line prepared for judging: the raw text, its masked twin, and
/// the facts every rule shares.
struct LineView {
    masked: String,
    is_task: bool,
    status: Option<char>,
    run: Option<TrailingRun>,
}

/// A judged companion: `Ok(None)` absent, `Ok(Some)` valid, `Err` the
/// first failing rule.
type Judgement = Result<Option<NaiveDateTime>, InstantIssueCode>;

impl LineView {
    fn new(line: &str) -> Self {
        let status = task_status(line);
        let is_task = status.is_some()
            && line.split_whitespace().any(|token| token == "#task");
        Self {
            masked: mask_inline_code(line),
            is_task,
            status,
            run: trailing_run(line),
        }
    }

    fn close_status(&self) -> Option<CloseStatus> {
        if !self.is_task {
            return None;
        }
        match self.status? {
            'x' | 'X' => Some(CloseStatus::Done),
            '-' => Some(CloseStatus::Cancelled),
            _ => None,
        }
    }

    /// The date of a valid partner: exactly one gated occurrence, and
    /// that occurrence canonical with a strict calendar date.
    fn partner_date(&self, key: &str) -> Option<NaiveDate> {
        if gate_count(&self.masked, key) != 1 {
            return None;
        }
        canonical_field(&self.masked, key)
            .and_then(|field| parse_strict_calendar_date(field.value))
    }

    fn judge(&self, key: InstantKey) -> Judgement {
        let name = key.as_str();
        match gate_count(&self.masked, name) {
            0 => return Ok(None),
            1 => {}
            _ => return Err(InstantIssueCode::Duplicate),
        }
        let Some((start, minute)) = canonical_field(&self.masked, name)
            .and_then(|field| {
                parse_strict_local_minute(field.value)
                    .map(|minute| (field.start, minute))
            })
        else {
            return Err(InstantIssueCode::Malformed);
        };
        if !self.is_placed(start) {
            return Err(InstantIssueCode::Misplaced);
        }
        let partner = match key {
            InstantKey::CreatedAt => {
                if gate_count(&self.masked, REPEAT_KEY) > 0 {
                    return Err(InstantIssueCode::OnRecurring);
                }
                CREATED_KEY
            }
            InstantKey::ClosedAt => match self.close_status() {
                Some(status) => status.partner_key(),
                None => return Err(InstantIssueCode::ClosedAtOnOpenTask),
            },
        };
        match self.partner_date(partner) {
            Some(date) if date == minute.date() => Ok(Some(minute)),
            _ => Err(InstantIssueCode::Mismatch),
        }
    }

    /// R ≤ `start` < S on a `#task` line that has a Tasks suffix.
    fn is_placed(&self, start: usize) -> bool {
        self.is_task
            && self.run.as_ref().is_some_and(|run| {
                run.suffix_start.is_some_and(|suffix_start| {
                    run.run_start <= start && start < suffix_start
                })
            })
    }
}

/// A canonical `[key:: value]` / `(key:: value)` occurrence.
struct CanonicalField<'a> {
    start: usize,
    value: &'a str,
}

/// The canonical form of the single gated occurrence of `key` on the
/// masked line: a matching bracket pair, ASCII-space padding only, and
/// the lowercase key touching `::`. The value is returned unparsed.
fn canonical_field<'a>(
    masked: &'a str,
    key: &str,
) -> Option<CanonicalField<'a>> {
    let captures = gate_regex(key).captures(masked)?;
    let key_match = captures.get(1)?;
    let spacing = captures.get(2)?;
    if key_match.as_str() != key || !spacing.as_str().is_empty() {
        return None;
    }
    let before = masked[..key_match.start()].trim_end_matches(' ');
    let (open, close) = match before.as_bytes().last()? {
        b'[' => ('[', ']'),
        b'(' => ('(', ')'),
        _ => return None,
    };
    let start = before.len() - open.len_utf8();
    let value_start = spacing.end() + "::".len();
    let close_at = value_start + masked[value_start..].find(close)?;
    let value = masked[value_start..close_at].trim_matches(' ');
    Some(CanonicalField { start, value })
}

/// Count `(^|[^A-Za-z0-9_-])key\s*::` (ASCII case-insensitive) on the
/// masked line: the date-mark occurrence gate.
fn gate_count(masked: &str, key: &str) -> usize {
    gate_regex(key).find_iter(masked).count()
}

/// The occurrence gate for one of the six keys the resolver reads.
/// Group 1 is the key as written and group 2 the spacing before `::`.
fn gate_regex(key: &str) -> &'static Regex {
    static GATES: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        [
            CREATED_AT_KEY,
            CLOSED_AT_KEY,
            CREATED_KEY,
            COMPLETION_KEY,
            CANCELLED_KEY,
            REPEAT_KEY,
        ]
        .into_iter()
        .map(|key| {
            let pattern: String = key
                .chars()
                .map(|ch| {
                    if ch.is_ascii_alphabetic() {
                        format!(
                            "[{}{}]",
                            ch.to_ascii_lowercase(),
                            ch.to_ascii_uppercase()
                        )
                    } else {
                        regex::escape(&ch.to_string())
                    }
                })
                .collect();
            let regex =
                Regex::new(&format!(r"(?:^|[^A-Za-z0-9_-])({pattern})(\s*)::"))
                    .expect("valid occurrence gate");
            (key, regex)
        })
        .collect()
    });
    GATES
        .iter()
        .find_map(|(name, regex)| (*name == key).then_some(regex))
        .expect("gate for a resolver key")
}

/// Replace every inline code span with NUL bytes, keeping byte offsets.
///
/// A run of N backticks opens a span that the next run of exactly N
/// backticks closes; an unmatched run is literal text. NUL is neither a
/// key character, a bracket, nor padding, so masked bytes never form or
/// complete a field.
fn mask_inline_code(line: &str) -> String {
    let bytes = line.as_bytes();
    let run_len = |at: usize| {
        bytes[at..].iter().take_while(|byte| **byte == b'`').count()
    };
    let mut masked = bytes.to_vec();
    let mut cursor = 0;
    while let Some(offset) = line[cursor..].find('`') {
        let open = cursor + offset;
        let width = run_len(open);
        let mut search = open + width;
        let mut close_end = None;
        while let Some(offset) = line[search..].find('`') {
            let tick = search + offset;
            let run = run_len(tick);
            if run == width {
                close_end = Some(tick + run);
                break;
            }
            search = tick + run;
        }
        match close_end {
            Some(end) => {
                masked[open..end].fill(0);
                cursor = end;
            }
            None => cursor = open + width,
        }
    }
    String::from_utf8(masked).expect("masking keeps UTF-8 valid")
}

#[cfg(test)]
mod tests;
