//! Canonical placement for `[fresh:: YYYY-MM-DD]`, `[refresh:: N]`,
//! `[keeps:: N]`, and `[unblocked:: YYYY-MM-DD]`.
//!
//! This is the Rust half of the one-helper-per-language rule owned by
//! `docs/freshness.md`. The JavaScript mirror is
//! `api.freshness.stampLine` / `setRefreshLine` / `keepLine` /
//! `markUnblockedLine` in bob-ledger-tools. Both sides run the
//! placement conformance vectors in that doc verbatim. Rust reads,
//! clears, and reports `keeps` and `unblocked`; it has no increment
//! path — the sole increment helper is JavaScript
//! `api.freshness.keepLine`.
//!
//! The vault uses Tasks' Dataview format, and both Rust parsers read
//! fields from the end of the line and stop at the first key they do
//! not recognize. Appending `fresh` at the end would therefore hide
//! `created`, `priority`, `scheduled`, `id` and `dependsOn`. The helper
//! inserts `fresh` (and `refresh`) immediately before the trailing
//! Tasks suffix instead, and never changes the suffix bytes themselves
//! except to remove a misplaced `fresh` / `refresh` / `keeps` /
//! `unblocked`.
//!
//! The minute companions `closed_at` and `created_at`
//! (`docs/task-instants.md`) also extend the trailing run without
//! joining the Tasks suffix. The canonical order is
//! `[fresh::] [refresh::] [keeps::] [unblocked::] [closed_at::]
//! [created_at::]`, then the suffix, so a freshness stamp or an
//! `[unblocked::]` write lands left of any trailing companions and
//! re-emits them with their bytes and relative order kept. Companions
//! inside the suffix or in the description stay where they are; this
//! module never repairs them. [`trailing_run`] is the one scan both
//! freshness placement and `task_instants` share.

use chrono::NaiveDate;

use super::super::task_fields::{
    format_calendar_date, inline_fields, parse_strict_calendar_date,
};
use super::super::task_instants::{CLOSED_AT_KEY, CREATED_AT_KEY};

/// Tasks keys recognized at the end of a Dataview task line, in the
/// order `docs/freshness.md` pins them.
const TASKS_KEYS: &[&str] = &[
    "priority",
    "start",
    "created",
    "scheduled",
    "due",
    "completion",
    "cancelled",
    "repeat",
    "onCompletion",
    "id",
    "dependsOn",
];

/// The freshness-group keys: they extend the trailing run but are not
/// Tasks suffix elements.
const FRESHNESS_RUN_KEYS: &[&str] = &["fresh", "refresh", "keeps", "unblocked"];

/// Whether `key` extends the trailing run without being a Tasks
/// suffix element: the freshness group plus the minute companions.
pub(crate) fn is_run_extending_key(key: &str) -> bool {
    FRESHNESS_RUN_KEYS.contains(&key) || is_companion_key(key)
}

/// Whether `key` is a minute companion (`closed_at` / `created_at`).
fn is_companion_key(key: &str) -> bool {
    key == CLOSED_AT_KEY || key == CREATED_AT_KEY
}

/// Why a line was left unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Not a task line (`- [x] …` shape).
    NotTask,
    /// A `repeat` field: recurrence resurfaces the task, and Tasks
    /// would copy the stamp into the next occurrence.
    Recurring,
    /// A done or cancelled task, which callers must not stamp.
    Closed,
}

impl Refusal {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NotTask => "not_task",
            Self::Recurring => "recurring",
            Self::Closed => "closed",
        }
    }
}

/// The result of stamping a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub(crate) line: String,
    pub(crate) changed: bool,
    pub(crate) refused: Option<Refusal>,
}

/// What `read_freshness` found on one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FreshRead {
    /// The latest valid `fresh` date not after `today`, if any.
    /// A future date is treated as none (plus a lint).
    pub(crate) fresh: Option<NaiveDate>,
    /// The first valid `[refresh:: N]` (1–365), if any.
    pub(crate) refresh: Option<u16>,
    /// The first valid `[keeps:: N]` (1–999) as a semantic count.
    /// Absence — or no valid value — means 0, and writers omit zero.
    pub(crate) keeps: u32,
    /// The latest valid `[unblocked:: YYYY-MM-DD]` date, if any.
    /// Unlike `fresh`, a future date is kept as written (plus no
    /// lint): the evaluator only treats dates on or before `today`
    /// as a return. Malformed values are ignored (plus a lint).
    pub(crate) unblocked: Option<NaiveDate>,
    /// Lint codes in first-seen order.
    pub(crate) lints: Vec<String>,
}

/// Freshness scope inputs for [`mark_unblocked`]: the recovered line
/// must be an in-scope Ready row or the write is skipped (UB5, UB6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnblockScope {
    pub(crate) recurring: bool,
    pub(crate) hidden: bool,
    pub(crate) is_daily_note: bool,
    pub(crate) is_today: bool,
    pub(crate) is_snoozed_today: bool,
}

/// Stamp `line` with `date`, keeping the first valid existing
/// `[refresh:: N]` if there is one.
///
/// Every generic human stamp clears `keeps` and `unblocked`: the line
/// is rewritten without any `keeps` or `[unblocked::]` field, even
/// when `date` already equals today. Refusals (not a task, recurring,
/// done/cancelled) return the line unchanged with a reason. A line
/// already stamped with `date` in canonical position — and with no
/// `keeps` or `unblocked` to clear — is byte-identical with
/// `changed: false`.
pub(crate) fn stamp_fresh(line: &str, date: NaiveDate) -> Stamp {
    stamp_inner(line, date, RefreshEdit::Keep, KeepsEdit::Clear)
}

/// Stamp `line` with `date` while preserving the valid `keeps`
/// semantic value.
///
/// Two callers confirm a task without answering its decay question: the
/// cutover seed (`seed.rs::stamp_change`) and a Today link that leaves a
/// Next or WIP task's lane alone (`today_link.rs`). Neither may turn into
/// a resetter when the default stamp clears keeps. The preserved count
/// is canonicalized (first valid value, re-emitted in canonical
/// position and order); absent or invalid stays omitted. Like every
/// stamp, preserve mode still clears `[unblocked::]`.
pub(crate) fn stamp_fresh_preserve_keeps(line: &str, date: NaiveDate) -> Stamp {
    stamp_inner(line, date, RefreshEdit::Keep, KeepsEdit::Preserve)
}

/// Set or clear `[refresh:: N]` and stamp with `date`.
///
/// `Some(days)` must hold 1–365; out-of-range values clear the field
/// instead of writing an invalid one. `None` removes the field.
/// Like every generic stamp, this clears `keeps`.
// P12 vector helper: only the conformance tests exercise refresh edits.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn set_refresh(
    line: &str,
    days: Option<u16>,
    date: NaiveDate,
) -> Stamp {
    let edit = match days {
        Some(days) if (1..=365).contains(&days) => RefreshEdit::Set(days),
        Some(_) => RefreshEdit::Clear,
        None => RefreshEdit::Clear,
    };
    stamp_inner(line, date, edit, KeepsEdit::Clear)
}

#[derive(Debug, Clone, Copy)]
enum RefreshEdit {
    Keep,
    // P12 vector variants: only set_refresh (test-only) constructs these.
    #[cfg_attr(not(test), allow(dead_code))]
    Set(u16),
    #[cfg_attr(not(test), allow(dead_code))]
    Clear,
}

/// What a stamp does with `keeps`: generic stamps clear it;
/// only preserve mode keeps the valid semantic value.
#[derive(Debug, Clone, Copy)]
enum KeepsEdit {
    Clear,
    Preserve,
}

fn stamp_inner(
    line: &str,
    date: NaiveDate,
    refresh_edit: RefreshEdit,
    keeps_edit: KeepsEdit,
) -> Stamp {
    let Some(status) = task_status(line) else {
        return Stamp {
            line: line.to_string(),
            changed: false,
            refused: Some(Refusal::NotTask),
        };
    };
    if is_pomodoro_ledger_line(line) {
        return Stamp {
            line: line.to_string(),
            changed: false,
            refused: Some(Refusal::NotTask),
        };
    }
    if is_closed_status(status) {
        return Stamp {
            line: line.to_string(),
            changed: false,
            refused: Some(Refusal::Closed),
        };
    }
    if has_repeat_field(line) {
        return Stamp {
            line: line.to_string(),
            changed: false,
            refused: Some(Refusal::Recurring),
        };
    }

    let kept_refresh = match refresh_edit {
        RefreshEdit::Keep => first_valid_refresh(line),
        RefreshEdit::Set(days) => Some(days),
        RefreshEdit::Clear => None,
    };
    let kept_keeps = match keeps_edit {
        KeepsEdit::Clear => None,
        KeepsEdit::Preserve => first_valid_keeps(line),
    };

    let date_text = format_calendar_date(date);
    let output =
        rebuild_without_fields(line, &date_text, kept_refresh, kept_keeps);
    let changed = output != line;
    Stamp {
        line: output,
        changed,
        refused: None,
    }
}

/// Set `[unblocked:: today]` on a recovered Blocked → Ready line.
///
/// Implements the `docs/freshness.md` §5 WRITE rule: returns `None`
/// (no write) when any skip holds — the row is outside freshness
/// scope, the line has no `[fresh::]` (UB2: NEW is already due), the
/// task is already a scheduled tickler (`fresh < scheduled ≤ today`,
/// UB3), or the recovery lands in Next or Pending (UB4) — and
/// otherwise returns the line with `[unblocked:: today]`, replacing
/// any older value. The existing `fresh` / `refresh` / `keeps` group
/// is preserved as written; in particular this never writes
/// `[fresh::]`. Closed recoveries never reach here as Ready rows, but
/// a closed `recovered_status` is still refused defensively.
///
/// `recovered_status` is the Tasks status symbol after recovery
/// (`' '` Ready, `'/'` Pending, `'*'` Next). `scope` carries the
/// freshness out-of-scope signals (UB5 recurring, UB6 hidden, plus
/// daily-note and Today membership).
pub(crate) fn mark_unblocked(
    line: &str,
    today: NaiveDate,
    recovered_status: char,
    scope: &UnblockScope,
) -> Option<String> {
    if scope.recurring
        || scope.hidden
        || scope.is_daily_note
        || scope.is_today
        || scope.is_snoozed_today
    {
        return None;
    }
    if matches!(recovered_status, '/' | '*' | 'x' | 'X' | '-') {
        return None;
    }
    let read = read_freshness(line, today);
    let fresh = read.fresh?;
    if let Some(scheduled) = first_valid_scheduled(line)
        && fresh < scheduled
        && scheduled <= today
    {
        return None;
    }
    let stripped = remove_unblocked_field(line);
    let suffix_start = tasks_suffix_start(&stripped);
    let trimmed_len = stripped.trim_end().len();
    let suffix_start = suffix_start.min(trimmed_len);
    let (head, companions) =
        peel_trailing_companions(stripped[..suffix_start].trim_end());
    let suffix = stripped[suffix_start..trimmed_len]
        .trim()
        .trim_start_matches([' ', '\t']);

    let mut output = String::with_capacity(stripped.len() + 24);
    output.push_str(head);
    output.push(' ');
    output.push_str("[unblocked:: ");
    output.push_str(&format_calendar_date(today));
    output.push(']');
    push_companions(&mut output, &companions);
    if !suffix.is_empty() {
        output.push(' ');
        output.push_str(suffix);
    }
    Some(output)
}

/// Split the trailing minute companions (`closed_at` / `created_at`)
/// off the end of `head`, which must already be right-trimmed and free
/// of freshness-group fields. Returns the remaining head (right-trimmed)
/// and the companion fields' bytes in their original relative order.
/// The scan never moves left of the task's scan floor.
fn peel_trailing_companions(head: &str) -> (&str, Vec<&str>) {
    let Some(floor) = scan_floor(head) else {
        return (head, Vec::new());
    };
    let mut rest = head;
    let mut companions = Vec::new();
    while let Some(field) = trailing_field(rest) {
        if field.start < floor || !is_companion_key(&field.key) {
            break;
        }
        companions.push(&rest[field.start..field.end]);
        rest = rest[..field.start].trim_end();
    }
    companions.reverse();
    (rest, companions)
}

/// Append each companion after one space.
fn push_companions(output: &mut String, companions: &[&str]) {
    for companion in companions {
        output.push(' ');
        output.push_str(companion);
    }
}

/// Drop a stale `[unblocked:: U]` when `fresh > U` (UB8): returns the
/// pruned line, or `None` when there is nothing to prune.
pub(crate) fn prune_unblocked(line: &str, today: NaiveDate) -> Option<String> {
    let read = read_freshness(line, today);
    match (read.fresh, read.unblocked) {
        (Some(fresh), Some(unblocked)) if fresh > unblocked => {
            Some(remove_unblocked_field(line))
        }
        _ => None,
    }
}

/// Strip every `keeps` field from `line` without touching `fresh`,
/// `refresh`, `unblocked`, or the Tasks suffix. Reconcile lane raises
/// use this so a Ready streak cannot leak into Next or WIP.
pub(crate) fn clear_keeps(line: &str) -> String {
    remove_named_field(line, "keeps")
}

/// The first valid `[scheduled:: YYYY-MM-DD]` date on `line` in line
/// order, approximating what both Rust Tasks parsers extract from a
/// well-formed line. `mark_unblocked` only needs the UB3 comparison,
/// where well-formed lines carry exactly one schedule.
fn first_valid_scheduled(line: &str) -> Option<NaiveDate> {
    inline_fields(line, "scheduled")
        .iter()
        .find_map(|field| parse_strict_calendar_date(&field.value))
}

/// Remove every `unblocked` field from `text`, collapsing the
/// whitespace each removal leaves to a single space.
fn remove_unblocked_field(text: &str) -> String {
    remove_named_field(text, "unblocked")
}

/// Remove every field named `key` from `text`, collapsing the
/// whitespace each removal leaves to a single space. Placement of
/// other freshness and Tasks fields is unchanged.
fn remove_named_field(text: &str, key: &str) -> String {
    let ranges: Vec<(usize, usize)> = inline_fields(text, key)
        .iter()
        .map(|field| (field.start, field.end))
        .collect();
    remove_ranges_collapsing(text, ranges)
}

/// Remove each `(start, end)` byte range from `text`, collapsing the
/// whitespace each removal leaves to a single space and dropping
/// trailing whitespace a final removal leaves. Ranges must not overlap.
pub(crate) fn remove_ranges_collapsing(
    text: &str,
    mut ranges: Vec<(usize, usize)>,
) -> String {
    if ranges.is_empty() {
        return text.to_string();
    }
    ranges.sort();

    let mut output = String::new();
    let mut cursor = 0;
    for (start, end) in ranges {
        let before = &text[cursor..start];
        let before_trimmed = before.trim_end_matches([' ', '\t']);
        output.push_str(before_trimmed);
        // Adjacent removals leave nothing between them: keep one gap,
        // not the previous removal's gap plus this one's.
        while output.ends_with([' ', '\t']) {
            output.pop();
        }
        let mut next = end;
        while text[next..]
            .chars()
            .next()
            .is_some_and(|c| c == ' ' || c == '\t')
        {
            next += 1;
        }
        if !output.is_empty() && next < text.len() {
            output.push(' ');
        }
        cursor = next;
    }
    output.push_str(&text[cursor..]);
    if text[cursor..].chars().all(|c| c == ' ' || c == '\t') {
        while output.ends_with([' ', '\t']) {
            output.pop();
        }
    }
    output
}

/// Read the `fresh` / `refresh` / `keeps` / `unblocked` fields on `line`.
///
/// - Malformed `fresh` values report `fresh_malformed`.
/// - `fresh` dates after `today` report `fresh_future` and are treated
///   as none.
/// - More than one `fresh` field reports `fresh_duplicate`; the latest
///   valid date wins.
/// - A `fresh` / `refresh` / `keeps` / `unblocked` field inside the
///   Tasks suffix reports `fresh_misplaced`; the next stamp repairs it.
/// - An invalid `[refresh:: N]` reports `refresh_invalid` and falls
///   through.
/// - `keeps` is a decimal integer 1–999; absence — or no valid value
///   — means 0 and writers omit zero. The first valid value wins; an
///   invalid value reports `keeps_invalid`, and more than one `keeps`
///   field reports `keeps_duplicate`.
/// - A malformed `[unblocked:: …]` reports `unblocked_malformed` and
///   is ignored. More than one `unblocked` field reports
///   `unblocked_duplicate`; the latest valid date wins.
pub(crate) fn read_freshness(line: &str, today: NaiveDate) -> FreshRead {
    let fresh_fields = inline_fields(line, "fresh");
    let refresh_fields = inline_fields(line, "refresh");
    let keeps_fields = inline_fields(line, "keeps");
    let unblocked_fields = inline_fields(line, "unblocked");
    let mut lints = Vec::new();

    let mut best: Option<NaiveDate> = None;
    let mut seen_valid = 0;
    for field in &fresh_fields {
        match parse_strict_calendar_date(&field.value) {
            Some(date) if date > today => {
                push_lint(&mut lints, "fresh_future");
            }
            Some(date) => {
                seen_valid += 1;
                if best.is_none_or(|current| date > current) {
                    best = Some(date);
                }
            }
            None => {
                push_lint(&mut lints, "fresh_malformed");
            }
        }
    }
    let _ = seen_valid;
    if fresh_fields.len() > 1 {
        push_lint(&mut lints, "fresh_duplicate");
    }

    let mut refresh = None;
    let mut refresh_invalid_seen = false;
    for field in &refresh_fields {
        match parse_refresh_value(&field.value) {
            Some(days) => {
                if refresh.is_none() {
                    refresh = Some(days);
                }
            }
            None => {
                refresh_invalid_seen = true;
            }
        }
    }
    if refresh_invalid_seen {
        push_lint(&mut lints, "refresh_invalid");
    }

    let mut keeps = None;
    let mut keeps_invalid_seen = false;
    for field in &keeps_fields {
        match parse_keeps_value(&field.value) {
            Some(count) => {
                if keeps.is_none() {
                    keeps = Some(count);
                }
            }
            None => {
                keeps_invalid_seen = true;
            }
        }
    }
    if keeps_invalid_seen {
        push_lint(&mut lints, "keeps_invalid");
    }
    if keeps_fields.len() > 1 {
        push_lint(&mut lints, "keeps_duplicate");
    }

    let mut unblocked: Option<NaiveDate> = None;
    let mut unblocked_invalid_seen = false;
    for field in &unblocked_fields {
        match parse_strict_calendar_date(&field.value) {
            Some(date) => {
                if unblocked.is_none_or(|current| date > current) {
                    unblocked = Some(date);
                }
            }
            None => {
                unblocked_invalid_seen = true;
            }
        }
    }
    if unblocked_invalid_seen {
        push_lint(&mut lints, "unblocked_malformed");
    }
    if unblocked_fields.len() > 1 {
        push_lint(&mut lints, "unblocked_duplicate");
    }

    if has_misplaced_field(line) {
        push_lint(&mut lints, "fresh_misplaced");
    }

    FreshRead {
        fresh: best,
        refresh,
        keeps: keeps.unwrap_or(0),
        unblocked,
        lints,
    }
}

/// Byte offset where the trailing Tasks suffix starts.
///
/// The suffix starts at the leftmost Tasks element (a Tasks-key field,
/// a trailing tag, or `^id`) of the run scanned from the end of the
/// line. `fresh` / `refresh` / `keeps` / `unblocked` fields and the
/// minute companions `closed_at` / `created_at` extend the run but are
/// not part of the suffix: they are run-extending non-Tasks keys and
/// are never added to the Tasks key registry. Returns `trimmed_len`
/// when there is no suffix.
pub(crate) fn tasks_suffix_start(line: &str) -> usize {
    trailing_run(line)
        .and_then(|run| run.suffix_start)
        .unwrap_or_else(|| line.trim_end().len())
}

/// One run-extending non-Tasks field (`fresh`, `refresh`, `keeps`,
/// `unblocked`, `closed_at`, or `created_at`) found by
/// [`trailing_run`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunField {
    /// Byte range of the field, delimiters included.
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) key: String,
}

/// The trailing run of a task line, scanned from the end
/// (`docs/freshness.md` §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrailingRun {
    /// R: the start of the leftmost run element, or the trimmed line
    /// length when the run is empty.
    pub(crate) run_start: usize,
    /// S: the start of the leftmost Tasks element (a Tasks-key field,
    /// a trailing tag, or `^id`), or `None` when the line has no Tasks
    /// suffix.
    pub(crate) suffix_start: Option<usize>,
    /// Every run-extending non-Tasks field in the run, in line order.
    /// Fields at or after `suffix_start` sit inside the suffix.
    pub(crate) fields: Vec<RunField>,
}

/// Scan the trailing run of `line`. Returns `None` when the line has no
/// list-item scan floor.
pub(crate) fn trailing_run(line: &str) -> Option<TrailingRun> {
    let floor = scan_floor(line)?;
    let trimmed_len = line.trim_end().len();
    let mut cursor = trimmed_len;
    let mut leftmost: Option<usize> = None;
    let mut run_start = trimmed_len;
    let mut fields = Vec::new();

    // An optional trailing ` ^id` block link opens the run.
    if let Some(block_start) = trailing_block_start(&line[..cursor])
        && block_start >= floor
    {
        leftmost = Some(block_start);
        run_start = block_start;
        cursor = block_start;
        cursor = trim_end_to(&line[..cursor], cursor);
    }

    loop {
        if cursor <= floor {
            break;
        }
        let slice = &line[..cursor];
        let trimmed = slice.trim_end();
        let end = trimmed.len();
        if end <= floor {
            break;
        }
        // A trailing tag continues the run and is a suffix element.
        if let Some(tag_start) = trailing_tag_start(trimmed, floor) {
            leftmost = Some(tag_start);
            run_start = tag_start;
            cursor = tag_start;
            cursor = trim_end_to(&line[..cursor], cursor);
            continue;
        }
        // A trailing inline field continues the run. Tasks keys are
        // suffix elements; the freshness group and the companions only
        // extend the run.
        let Some(field) = trailing_field(trimmed) else {
            break;
        };
        if field.start < floor {
            break;
        }
        if TASKS_KEYS.contains(&field.key.as_str()) {
            leftmost = Some(field.start);
        } else if is_run_extending_key(&field.key) {
            fields.push(RunField {
                start: field.start,
                end: field.end,
                key: field.key,
            });
        } else {
            break;
        }
        run_start = field.start;
        cursor = field.start;
        cursor = trim_end_to(&line[..cursor], cursor);
    }

    fields.reverse();
    Some(TrailingRun {
        run_start,
        suffix_start: leftmost,
        fields,
    })
}

/// Rebuild `line` with `fresh:: date_text` (plus `refresh` and
/// `keeps` when kept) immediately before the Tasks suffix. Stamps
/// never keep `unblocked`: every stamp clears the field.
///
/// Output order is `fresh`, optional `refresh`, optional `keeps`, the
/// trailing `closed_at` / `created_at` companions peeled off the head
/// (bytes and relative order kept), then the existing Tasks suffix,
/// tags, and block ID.
fn rebuild_without_fields(
    line: &str,
    date_text: &str,
    kept_refresh: Option<u16>,
    kept_keeps: Option<u32>,
) -> String {
    let suffix_start = tasks_suffix_start(line);
    let trimmed_len = line.trim_end().len();
    let suffix_start = suffix_start.min(trimmed_len);
    let head_raw = &line[..suffix_start];
    let suffix_raw = &line[suffix_start..trimmed_len];

    let head_clean = remove_fields(head_raw);
    let suffix_clean = remove_fields(suffix_raw);

    let (head, companions) = peel_trailing_companions(head_clean.trim_end());
    let suffix = suffix_clean.trim().trim_start_matches([' ', '\t']);

    let mut output = String::with_capacity(line.len() + 24);
    output.push_str(head);
    output.push(' ');
    output.push_str("[fresh:: ");
    output.push_str(date_text);
    output.push(']');
    if let Some(days) = kept_refresh {
        output.push_str(" [refresh:: ");
        output.push_str(&days.to_string());
        output.push(']');
    }
    if let Some(count) = kept_keeps {
        output.push_str(" [keeps:: ");
        output.push_str(&count.to_string());
        output.push(']');
    }
    push_companions(&mut output, &companions);
    if !suffix.is_empty() {
        output.push(' ');
        output.push_str(suffix);
    }
    output
}

/// Remove every `fresh`, `refresh`, `keeps`, and `unblocked` field
/// from `text`, collapsing the whitespace each removal leaves to a
/// single space.
fn remove_fields(text: &str) -> String {
    let mut ranges = Vec::new();
    for field in inline_fields(text, "fresh") {
        ranges.push((field.start, field.end));
    }
    for field in inline_fields(text, "refresh") {
        ranges.push((field.start, field.end));
    }
    for field in inline_fields(text, "keeps") {
        ranges.push((field.start, field.end));
    }
    for field in inline_fields(text, "unblocked") {
        ranges.push((field.start, field.end));
    }
    if ranges.is_empty() {
        return text.to_string();
    }
    ranges.sort();

    let mut output = String::new();
    let mut cursor = 0;
    for (start, end) in ranges {
        let before = &text[cursor..start];
        // Collapse whitespace around the removal to one gap.
        let before_trimmed = before.trim_end_matches([' ', '\t']);
        output.push_str(before_trimmed);
        // Skip whitespace after the field.
        let mut next = end;
        while text[next..]
            .chars()
            .next()
            .is_some_and(|c| c == ' ' || c == '\t')
        {
            next += 1;
        }
        if !output.is_empty() && next < text.len() {
            output.push(' ');
        }
        cursor = next;
    }
    output.push_str(&text[cursor..]);
    output
}

/// Drop leading `>` quote markers the way the vault scanner does
/// (`strip_blockquote_prefixes` in `dataview::tasks`): up to three
/// spaces, `>`, one optional space, repeated. Both Rust parsers read
/// quoted tasks, so the stamper must recognize the same lines the
/// seed scans — otherwise the cutover refuses on the first quoted
/// task in the vault.
pub(crate) fn strip_blockquote_prefix(mut line: &str) -> &str {
    loop {
        let spaces = line.bytes().take_while(|byte| *byte == b' ').count();
        if spaces > 3 || line.as_bytes().get(spaces) != Some(&b'>') {
            return line;
        }
        line = &line[spaces + 1..];
        if let Some(rest) = line.strip_prefix(' ') {
            line = rest;
        }
    }
}

/// The checkbox status on a task line, if `line` is a task line.
pub(crate) fn task_status(line: &str) -> Option<char> {
    let line = strip_blockquote_prefix(line);
    let bytes = line.as_bytes();
    let mut index = bytes
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    index = after_list_marker(line, index)?;
    while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
        index += 1;
    }
    if bytes.get(index) != Some(&b'[') {
        return None;
    }
    let close = line[index + 1..].find(']')?;
    let status_text = &line[index + 1..index + 1 + close];
    let mut chars = status_text.chars();
    let status = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let after = &line[index + 1 + close + 1..];
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return None;
    }
    Some(status)
}

/// The task body after its list checkbox, preserving the accepted
/// indentation and blockquote prefixes. Freshness placement must be safe
/// without a file or heading context, so the ledger signature is anchored
/// at this body boundary rather than searched for in task prose.
fn checkbox_body(line: &str) -> Option<&str> {
    let line = strip_blockquote_prefix(line);
    let bytes = line.as_bytes();
    let mut index = bytes
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    index = after_list_marker(line, index)?;
    while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
        index += 1;
    }
    if bytes.get(index) != Some(&b'[') {
        return None;
    }
    let close = index + 1 + line[index + 1..].find(']')?;
    if line[index + 1..close].chars().count() != 1 {
        return None;
    }
    let after = &line[close + 1..];
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return None;
    }
    let mut body_start = close + 1;
    while matches!(bytes.get(body_start), Some(b' ' | b'\t')) {
        body_start += 1;
    }
    Some(&line[body_start..])
}

/// Pomodoro headlines have either a leading empty placeholder or a
/// leading compact/colon time range in parentheses. Keep this lexical
/// guard independent of the daily-note heading so every placement caller
/// gets the same protection, including injected/older stampers upstream.
fn is_pomodoro_ledger_line(line: &str) -> bool {
    let Some(body) = checkbox_body(line) else {
        return false;
    };
    let Some(inside) = body.strip_prefix('(') else {
        return false;
    };
    let placeholder_end = inside.find(')');
    if placeholder_end.is_some_and(|end| inside[..end].trim().is_empty()) {
        return true;
    }

    let opening_bold = inside.starts_with("**");
    let time = if opening_bold { &inside[2..] } else { inside };
    let Some((after_start, colon_format)) = take_clock(time) else {
        return false;
    };
    let after_dash = after_start.trim_start_matches(char::is_whitespace);
    let Some(after_dash) = after_dash.strip_prefix('-') else {
        return false;
    };
    let after_dash = after_dash.trim_start_matches(char::is_whitespace);
    let Some((after_end, end_colon_format)) = take_clock(after_dash) else {
        return false;
    };
    if colon_format != end_colon_format {
        return false;
    }
    let after_end = if opening_bold {
        let Some(rest) = after_end.strip_prefix("**") else {
            return false;
        };
        rest
    } else if after_end.starts_with("**") {
        return false;
    } else {
        after_end
    };
    let Some(close) = after_end.find(')') else {
        return false;
    };
    close == 0 || after_end[..close].starts_with(char::is_whitespace)
}

/// Consume a compact `HHMM` or colon `HH:MM` prefix.
fn take_clock(text: &str) -> Option<(&str, bool)> {
    let bytes = text.as_bytes();
    let digits = |range: std::ops::Range<usize>| {
        bytes
            .get(range)
            .is_some_and(|part| part.iter().all(u8::is_ascii_digit))
    };
    if bytes.get(2) == Some(&b':') && digits(0..2) && digits(3..5) {
        return Some((&text[5..], true));
    }
    if digits(0..4) {
        return Some((&text[4..], false));
    }
    None
}

fn after_list_marker(line: &str, index: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    if matches!(bytes.get(index), Some(b'-' | b'*' | b'+')) {
        return bytes
            .get(index + 1)
            .is_some_and(u8::is_ascii_whitespace)
            .then_some(index + 1);
    }
    let digits = bytes[index..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 || !matches!(bytes.get(index + digits), Some(b'.' | b')')) {
        return None;
    }
    bytes
        .get(index + digits + 1)
        .is_some_and(u8::is_ascii_whitespace)
        .then_some(index + digits + 1)
}

/// Done (`x`/`X`) or cancelled (`-`) checkbox symbols.
fn is_closed_status(status: char) -> bool {
    matches!(status, 'x' | 'X' | '-')
}

fn has_repeat_field(line: &str) -> bool {
    !inline_fields(line, "repeat").is_empty()
}

fn first_valid_refresh(line: &str) -> Option<u16> {
    inline_fields(line, "refresh")
        .iter()
        .find_map(|field| parse_refresh_value(&field.value))
}

fn first_valid_keeps(line: &str) -> Option<u32> {
    inline_fields(line, "keeps")
        .iter()
        .find_map(|field| parse_keeps_value(&field.value))
}

/// A `[keeps:: N]` value: a decimal integer 1–999, nothing else.
/// Absence means 0 and writers omit zero; increment saturates at 999
/// on the JavaScript side (Rust has no increment path).
fn parse_keeps_value(value: &str) -> Option<u32> {
    let trimmed = value.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let number: i64 = trimmed.parse().ok()?;
    if (1..=999).contains(&number) {
        Some(number as u32)
    } else {
        None
    }
}

/// A `[refresh:: N]` value: an integer 1–365, nothing else.
fn parse_refresh_value(value: &str) -> Option<u16> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 3 {
        // 1–365 is at most 3 digits; longer can only be invalid.
        // Fall through to the strict parse which rejects it.
    }
    let number: i64 = trimmed.parse().ok()?;
    if (1..=365).contains(&number) {
        Some(number as u16)
    } else {
        None
    }
}

/// Whether any `fresh` / `refresh` / `keeps` / `unblocked` field
/// sits at or after the suffix start (inside the Tasks suffix run).
fn has_misplaced_field(line: &str) -> bool {
    let start = tasks_suffix_start(line);
    let trimmed_len = line.trim_end().len();
    if start >= trimmed_len {
        return false;
    }
    inline_fields(line, "fresh")
        .iter()
        .chain(inline_fields(line, "refresh").iter())
        .chain(inline_fields(line, "keeps").iter())
        .chain(inline_fields(line, "unblocked").iter())
        .any(|field| field.start >= start)
}

/// The scan floor: the start of the task body, or the end of a
/// leading `#task` global-filter token. The suffix scan never moves
/// left of it.
pub(crate) fn scan_floor(line: &str) -> Option<usize> {
    // Quote markers are detection-only: strip them, then shift the
    // floor back into the original line's coordinates.
    let stripped = strip_blockquote_prefix(line);
    let offset = line.len() - stripped.len();
    let line = stripped;
    let bytes = line.as_bytes();
    let mut index = bytes
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    index = after_list_marker(line, index)?;
    while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
        index += 1;
    }
    // Skip `[x]`.
    let close = line[index..].find(']')?;
    let mut body_start = index + close + 1;
    while line[body_start..].starts_with([' ', '\t']) {
        body_start += 1;
    }
    let body = &line[body_start..];
    if body == "#task"
        || body.starts_with("#task ")
        || body.starts_with("#task\t")
    {
        Some(offset + body_start + "#task".len())
    } else {
        Some(offset + body_start)
    }
}

fn trim_end_to(text: &str, mut cursor: usize) -> usize {
    cursor = cursor.min(text.len());
    while cursor > 0 && text[..cursor].ends_with([' ', '\t']) {
        cursor -= 1;
    }
    cursor
}

/// Start of a trailing ` ^id` block link, if `text` ends with one.
/// The id is ASCII alphanumeric plus `-`, matching `BLOCK_LINK`.
fn trailing_block_start(text: &str) -> Option<usize> {
    let trimmed = text.trim_end();
    let token_start = trimmed
        .rfind([' ', '\t'])
        .map(|index| index + 1)
        .unwrap_or(0);
    let token = &trimmed[token_start..];
    let id = token.strip_prefix('^')?;
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    // Require whitespace before the `^` (or start of the scanned
    // slice, which only happens for degenerate lines).
    if token_start > 0 {
        let before = trimmed[..token_start].chars().next_back()?;
        if before != ' ' && before != '\t' {
            return None;
        }
    }
    // Map back to the untrimmed text: the token ends at the trim end.
    let end = text.trim_end().len();
    Some(end - token.len())
}

/// Start of a trailing `#tag`, if `trimmed` (already right-trimmed)
/// ends with one starting at or after `floor`.
fn trailing_tag_start(trimmed: &str, floor: usize) -> Option<usize> {
    let token_start = trimmed
        .rfind([' ', '\t'])
        .map(|index| index + 1)
        .unwrap_or(0);
    let start = token_start.max(floor);
    let token = trimmed.get(start..)?;
    // The last token must start with `#` exactly at a token boundary:
    // either at the floor or right after whitespace.
    if !token.starts_with('#') {
        return None;
    }
    if start > floor {
        let before = trimmed[..start].chars().next_back()?;
        if before != ' ' && before != '\t' {
            return None;
        }
    }
    let value = token.strip_prefix('#')?;
    if value.is_empty()
        || value
            .chars()
            .any(|c| c.is_whitespace() || "!@#$%^&*(),.?\":{}|<>".contains(c))
    {
        return None;
    }
    Some(start)
}

/// A trailing `[k:: v]` / `(k:: v)` field found by [`trailing_field`].
struct TrailingField {
    start: usize,
    /// End of the field, just past its closing bracket (before any
    /// trailing comma).
    end: usize,
    key: String,
}

/// The trailing `[k:: v]` / `(k:: v)` field of `trimmed`, in
/// `trailing_inline_field` grammar: the key must equal its trim.
fn trailing_field(trimmed: &str) -> Option<TrailingField> {
    let mut end = trimmed.len();
    if trimmed[..end].ends_with(',') {
        end -= 1;
        end = trimmed[..end].trim_end().len();
    }
    let close = trimmed[..end].chars().next_back()?;
    let open = match close {
        ']' => '[',
        ')' => '(',
        _ => return None,
    };
    let without_close = &trimmed[..end - close.len_utf8()];
    let start = without_close.rfind(open)?;
    let inner = without_close[start + open.len_utf8()..].trim();
    let (key, _) = inner.split_once("::")?;
    (key == key.trim()).then(|| TrailingField {
        start,
        end,
        key: key.trim().to_string(),
    })
}

fn push_lint(lints: &mut Vec<String>, code: &str) {
    if !lints.iter().any(|lint| lint == code) {
        lints.push(code.to_string());
    }
}

#[cfg(test)]
#[path = "placement_tests.rs"]
mod placement_tests;
