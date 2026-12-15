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

pub(super) const CREATED_KEY: &str = "created";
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

impl InstantIssue {
    /// Human lint text naming the key (`docs/task-instants.md`
    /// §Validity).
    pub(crate) fn message(&self) -> String {
        let key = self.key.as_str();
        match self.code {
            InstantIssueCode::Duplicate => {
                format!("more than one {key} field; every one is ignored")
            }
            InstantIssueCode::Malformed => format!(
                "{key} is not a [{key}:: YYYY-MM-DDTHH:MM] field; ignored"
            ),
            InstantIssueCode::Misplaced => format!(
                "{key} is not in the fields just left of the Tasks suffix; ignored"
            ),
            InstantIssueCode::OnRecurring => format!(
                "{key} on a recurring task; ignored, since Tasks would copy it into the next occurrence"
            ),
            InstantIssueCode::ClosedAtOnOpenTask => {
                format!("{key} on an open task; ignored")
            }
            InstantIssueCode::Mismatch => {
                let partner = match self.key {
                    InstantKey::CreatedAt => "created",
                    InstantKey::ClosedAt => "completion or cancelled",
                };
                format!(
                    "{key} does not match the line's one valid {partner} date; ignored"
                )
            }
        }
    }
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

impl TaskInstants {
    /// The valid `created_at` minute, as stored (`YYYY-MM-DDTHH:MM`),
    /// when its date equals `created_on` (the created date a caller
    /// already reports).
    pub(crate) fn created_minute_text_on(
        &self,
        created_on: Option<NaiveDate>,
    ) -> Option<String> {
        let minute = self.created.as_ref()?.minute?;
        (created_on == Some(minute.date())).then(|| format_local_minute(minute))
    }

    /// The valid `closed_at` minute, as stored, when its date equals
    /// `closed_on` (the close date a caller already reports). A caller
    /// that read the close date its own way never pairs it with a minute
    /// from a different day.
    pub(crate) fn closed_minute_text_on(
        &self,
        closed_on: Option<&str>,
    ) -> Option<String> {
        let closed = self.closed.as_ref()?;
        let minute = closed.minute?;
        let date = closed_on.and_then(parse_strict_calendar_date)?;
        (date == minute.date()).then(|| format_local_minute(minute))
    }
}

/// How [`repair_open_instants`] handled one companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstantRepairAction {
    /// Moved to its canonical slot with its minute kept.
    Placed,
    /// Removed from the line.
    Dropped,
}

impl InstantRepairAction {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Placed => "placed",
            Self::Dropped => "dropped",
        }
    }
}

/// One companion [`repair_open_instants`] changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InstantFix {
    pub(crate) key: InstantKey,
    /// The resolver's issue for the key, or `None` for a valid
    /// companion that was only out of canonical order.
    pub(crate) code: Option<InstantIssueCode>,
    pub(crate) action: InstantRepairAction,
}

/// The repaired line and what changed on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InstantRepair {
    pub(crate) line: String,
    pub(crate) fixes: Vec<InstantFix>,
}

/// Repair the companions on one **open** `#task` line, the
/// `bob task tidy` rule in `docs/task-instants.md`:
///
/// - a valid companion out of canonical order moves to its slot;
/// - a misplaced companion, or duplicates that all carry one strict
///   minute, is placed again when the resolver accepts the result;
/// - any other invalid companion (malformed, mismatched, on a
///   recurring line, `closed_at` on an open line) is dropped.
///
/// A companion that cannot be removed exactly (another key spelling,
/// a field straddling inline code, or a value holding a bracket, which
/// could swallow a neighbouring field) stays as it is. Nothing but
/// companion fields and the spacing around them ever changes. Returns
/// `None` when nothing changes, and always for closed and non-`#task`
/// lines: closed lines are history and are never rewritten.
pub(crate) fn repair_open_instants(line: &str) -> Option<InstantRepair> {
    let view = LineView::new(line);
    if !view.is_task || view.close_status().is_some() {
        return None;
    }
    let initial = InstantKey::CANONICAL_ORDER.map(|key| view.judge(key));
    let mut current = line.to_string();
    let mut fixes = Vec::new();
    for key in InstantKey::CANONICAL_ORDER {
        let view = LineView::new(&current);
        let fix = match view.judge(key) {
            Ok(None) => None,
            Ok(Some(minute)) => {
                if out_of_canonical_order(&view, key) {
                    replace_valid(&current, key, minute)
                        .map(|line| (line, None, InstantRepairAction::Placed))
                } else {
                    None
                }
            }
            Err(code) => {
                let placed = matches!(
                    code,
                    InstantIssueCode::Misplaced | InstantIssueCode::Duplicate
                )
                .then(|| view.shared_minute(key))
                .flatten()
                .and_then(|minute| replace_valid(&current, key, minute))
                .map(|line| (line, Some(code), InstantRepairAction::Placed));
                placed.or_else(|| {
                    if !self_contained(&current, key) {
                        return None;
                    }
                    let removed = remove_instant(&current, key);
                    let cleared =
                        LineView::new(&removed).judge(key) == Ok(None);
                    cleared.then_some((
                        removed,
                        Some(code),
                        InstantRepairAction::Dropped,
                    ))
                })
            }
        };
        if let Some((line, code, action)) = fix {
            current = line;
            fixes.push(InstantFix { key, code, action });
        }
    }
    // Only companion fields changed, and repairing one key never
    // changes the other key's judgement.
    if without_companions(&current) != without_companions(line) {
        return None;
    }
    let view = LineView::new(&current);
    for (index, key) in InstantKey::CANONICAL_ORDER.into_iter().enumerate() {
        if !fixes.iter().any(|fix| fix.key == key)
            && view.judge(key) != initial[index]
        {
            return None;
        }
    }
    (current != line).then_some(InstantRepair {
        line: current,
        fixes,
    })
}

/// `line` as whitespace-separated tokens with every self-contained
/// companion field (exact key, outside inline code, no bracket in its
/// value) removed: what a companion repair must leave unchanged.
pub(crate) fn without_companions(line: &str) -> Vec<String> {
    let masked = mask_inline_code(line);
    let ranges: Vec<(usize, usize)> = all_inline_fields(&masked)
        .into_iter()
        .filter(|field| InstantKey::parse(&field.key).is_some())
        .filter(|field| bracket_free(&field.value))
        .filter(|field| {
            line.as_bytes()[field.start..field.end]
                == masked.as_bytes()[field.start..field.end]
        })
        .map(|field| (field.start, field.end))
        .collect();
    remove_ranges_collapsing(line, ranges)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// Whether every exact-key `key` field [`remove_instant`] would remove
/// has a bracket-free value, so removing it cannot take a neighbouring
/// field with it.
pub(super) fn self_contained(line: &str, key: InstantKey) -> bool {
    all_inline_fields(&mask_inline_code(line))
        .iter()
        .filter(|field| field.key == key.as_str())
        .all(|field| bracket_free(&field.value))
}

fn bracket_free(value: &str) -> bool {
    !value.contains(['[', ']', '(', ')'])
}

/// Place `minute` for `key` and return the line only when the resolver
/// accepts it there.
fn replace_valid(
    line: &str,
    key: InstantKey,
    minute: NaiveDateTime,
) -> Option<String> {
    let placed = place_instant(line, key, minute);
    (placed.refused.is_none() && placed.changed).then_some(placed.line)
}

/// Whether a placed `key` has a freshness-group field, or a companion
/// that belongs left of it, after it inside the run.
fn out_of_canonical_order(view: &LineView, key: InstantKey) -> bool {
    let Some(run) = view.run.as_ref() else {
        return false;
    };
    let Some(suffix_start) = run.suffix_start else {
        return false;
    };
    let in_run: Vec<_> = run
        .fields
        .iter()
        .filter(|field| field.start < suffix_start)
        .collect();
    let Some(position) =
        in_run.iter().position(|field| field.key == key.as_str())
    else {
        return false;
    };
    in_run[position + 1..].iter().any(|field| {
        InstantKey::parse(&field.key).is_none_or(|other| other < key)
    })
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

/// Witness-rule birth stamp (docs/task-instants.md §Witness rule).
/// `None` (a reconstruction or an ambiguous writer) and every resolver
/// refusal (recurring, `created` missing or on another day, no Tasks
/// suffix, not a `#task` line) return `line` unchanged.
///
/// A line that already carries a `created_at` occurrence (an authored
/// body) also comes back unchanged: a birth writer adds the companion,
/// it never rewrites one. One trailing `\n` / `\r\n` is preserved.
pub(crate) fn stamp_birth(line: &str, birth: Option<NaiveDateTime>) -> String {
    let Some(minute) = birth else {
        return line.to_string();
    };
    let body = line
        .strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .unwrap_or(line);
    if gate_count(&mask_inline_code(body), CREATED_AT_KEY) > 0 {
        return line.to_string();
    }
    let placement = place_instant(body, InstantKey::CreatedAt, minute);
    if placement.refused.is_some() {
        return line.to_string();
    }
    let mut stamped = placement.line;
    stamped.push_str(&line[body.len()..]);
    stamped
}

/// True iff `line` has a gated `repeat` occurrence outside inline code:
/// the recurrence test behind `task_time_on_recurring`, shared by every
/// writer that never stamps a recurring line or anything it owns.
pub(crate) fn is_recurring_line(line: &str) -> bool {
    gate_count(&mask_inline_code(line), REPEAT_KEY) > 0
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

    /// The one strict minute that every gated occurrence of `key`
    /// carries, when each occurrence is an exact-key field outside
    /// inline code.
    fn shared_minute(&self, key: InstantKey) -> Option<NaiveDateTime> {
        let values: Vec<String> = all_inline_fields(&self.masked)
            .into_iter()
            .filter(|field| field.key == key.as_str())
            .map(|field| field.value)
            .collect();
        if values.is_empty()
            || values.len() != gate_count(&self.masked, key.as_str())
        {
            return None;
        }
        let minute = parse_strict_local_minute(&values[0])?;
        values
            .iter()
            .all(|value| parse_strict_local_minute(value) == Some(minute))
            .then_some(minute)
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
pub(super) struct CanonicalField<'a> {
    /// Byte offset of the opening bracket.
    pub(super) start: usize,
    /// Byte offset just past the closing bracket.
    pub(super) end: usize,
    pub(super) value: &'a str,
}

/// The canonical form of the single gated occurrence of `key` on the
/// masked line: a matching bracket pair, ASCII-space padding only, and
/// the lowercase key touching `::`. The value is returned unparsed.
pub(super) fn canonical_field<'a>(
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
    Some(CanonicalField {
        start,
        end: close_at + close.len_utf8(),
        value,
    })
}

/// Count `(^|[^A-Za-z0-9_-])key\s*::` (ASCII case-insensitive) on the
/// masked line: the date-mark occurrence gate.
pub(super) fn gate_count(masked: &str, key: &str) -> usize {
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
pub(super) fn mask_inline_code(line: &str) -> String {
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
