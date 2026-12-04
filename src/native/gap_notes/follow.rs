//! Pure follow engine: Gap Notes follow their stretch.
//!
//! Contract: `docs/gap-notes.md` § Following covered notes. A Gap Note's
//! time is where its stretch starts. When recorded time covers the pin,
//! the note moves forward to the first minute of its stretch that is
//! still unrecorded. When nothing of its stretch is left, the note is
//! spent: kept, shown muted, never deleted.
//!
//! `plan` is the single implementation of both rules: the exact write
//! basis (a writer that knows the day's ledger before and after its own
//! write) and the ledger-basis repair (proven from the current ledger
//! alone). No I/O, no clock reads.

use std::collections::{BTreeMap, BTreeSet};

use super::join::{self, Join};
use super::parse::{parse_all_sections, GapsSection};
use super::write;
use crate::native::day_span::adapter::adapt_contents;
use crate::native::day_span::compute::{
    DaySpan, DaySpanPolicy, LiveView, Segment,
};
use crate::native::day_span::stretch::MIN_FILL_GAP_MINUTES;

/// Floor a followed note must still own, unless it continues today's
/// live open tail.
pub(crate) const FOLLOW_FLOOR_MINUTES: i64 = MIN_FILL_GAP_MINUTES;

/// Which rule `plan` applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FollowScope {
    /// Exact rule only, for a writer that knows before and after.
    Write,
    /// Exact rule for notes attached before, then the ledger rule for
    /// every other covered note. Used by `bob task reconcile`.
    Repair,
}

/// Where a move was proven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FollowBasis {
    Write,
    Ledger,
}

impl FollowBasis {
    /// Basis name for JSON and vectors.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Write => "write",
            Self::Ledger => "ledger",
        }
    }
}

/// One planned move: the pin follows its stretch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FollowMove {
    pub(crate) from: i64,
    pub(crate) to: i64,
    pub(crate) text: String,
    pub(crate) line: usize,
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) minutes: i64,
    pub(crate) open: bool,
    pub(crate) basis: FollowBasis,
}

/// A write-basis note left covered: its stretch is spent or unmovable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FollowSpent {
    pub(crate) at: i64,
    pub(crate) text: String,
    pub(crate) line: usize,
}

/// The single follow result: the postimage plus every move and spent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FollowPlan {
    pub(crate) updated: String,
    pub(crate) moves: Vec<FollowMove>,
    pub(crate) spent: Vec<FollowSpent>,
}

/// Plan follows for `after`, optionally against `before`.
///
/// `policy` is the day's span policy at the pinned now both ledgers
/// share. `Write` applies the exact rule only; `Repair` applies the
/// exact rule to notes attached in `before`, then the ledger rule to
/// every other covered note.
pub(crate) fn plan(
    before: Option<&str>,
    after: &str,
    policy: &DaySpanPolicy,
    scope: FollowScope,
) -> FollowPlan {
    let (after_day, after_join, after_sections) = join_for(after, policy);
    let before_computed = before.map(|contents| join_for(contents, policy));
    let before_ref = before_computed.as_ref().map(|(day, join, _)| (day, join));
    plan_with_computed_ref(
        before_ref,
        after,
        &after_day,
        &after_join,
        &after_sections,
        scope,
    )
}

/// Plan with precomputed joins, sharing the caller's day-span work.
/// `before` carries the pre-write day and join under the same policy;
/// `after_*` are computed from `after` under that policy. Pin moves
/// never change sessions, so this reuses `after_day` without any new
/// day-span computation.
pub(crate) fn plan_with_joins(
    before: Option<(&DaySpan, &Join)>,
    after: &str,
    after_day: &DaySpan,
    after_join: &Join,
    after_sections: &[GapsSection],
    scope: FollowScope,
) -> FollowPlan {
    plan_with_computed_ref(
        before,
        after,
        after_day,
        after_join,
        after_sections,
        scope,
    )
}

/// The ledger-basis answer for one pin, proven from the current ledger
/// alone. Used by `bob gaps check` and `bob gaps list` without writing.
pub(crate) fn proven_move(
    contents: &str,
    policy: &DaySpanPolicy,
    pin: i64,
) -> Option<FollowMove> {
    plan(None, contents, policy, FollowScope::Repair)
        .moves
        .into_iter()
        .find(|candidate| {
            candidate.from == pin && candidate.basis == FollowBasis::Ledger
        })
}

fn join_for(
    contents: &str,
    policy: &DaySpanPolicy,
) -> (DaySpan, Join, Vec<GapsSection>) {
    let rows = adapt_contents(contents);
    let day = crate::native::day_span::compute::compute(&rows, policy);
    let lines: Vec<&str> = contents.lines().collect();
    let sections = parse_all_sections(&lines);
    let join =
        join::join_sections(&day, &sections, join::NUMBERING_THRESHOLD_MINUTES);
    (day, join, sections)
}

#[derive(Debug, Clone)]
struct StretchInfo {
    end: i64,
    live: bool,
}

fn plan_with_computed_ref(
    before: Option<(&DaySpan, &Join)>,
    after: &str,
    after_day: &DaySpan,
    after_join: &Join,
    after_sections: &[GapsSection],
    scope: FollowScope,
) -> FollowPlan {
    let mut moves: Vec<(i64, i64, FollowBasis)> = Vec::new();
    let mut spent: Vec<FollowSpent> = Vec::new();
    // Pins attached before that are covered after: the exact rule owns
    // them in both scopes. Everything else covered after belongs to the
    // ledger rule in Repair scope only.
    let mut exact_pins: BTreeSet<i64> = BTreeSet::new();

    if let Some((before_day, before_join)) = before {
        let before_attached = attached_map(before_join);
        let before_live_end = live_end(before_day);
        for (pin, info) in &before_attached {
            let Some(covered) =
                after_join.covered.iter().find(|note| note.at == *pin)
            else {
                continue;
            };
            exact_pins.insert(*pin);
            let walk_end = walk_sessions(after_day, *pin);
            let Some(end) = walk_end else {
                // Pin is not covered after all (no containing session).
                continue;
            };
            if end >= info.end {
                spent.push(FollowSpent {
                    at: *pin,
                    text: covered.text.clone(),
                    line: covered.line,
                });
                continue;
            }
            if !pin_movable(after_sections, *pin) {
                spent.push(FollowSpent {
                    at: *pin,
                    text: covered.text.clone(),
                    line: covered.line,
                });
                continue;
            }
            // The slice the note would actually own after the write,
            // bounded by the next session, the next attached pin, and
            // the pre-write stretch end. Never skip a short gap to
            // reach a later one or move past the old stretch.
            let Some((slice_end, is_live_slice)) =
                write_slice_end(after_day, after_join, end, info.end)
            else {
                spent.push(FollowSpent {
                    at: *pin,
                    text: covered.text.clone(),
                    line: covered.line,
                });
                continue;
            };
            // The floor is exempt only when the note continues its
            // original live-edge stretch into the actual post-write
            // live tail.
            let continues_tail = info.live
                && before_live_end.is_some_and(|live_end| info.end == live_end)
                && is_live_slice
                && live_contains(after_day, end);
            let owns_floor =
                (slice_end - end) >= FOLLOW_FLOOR_MINUTES || continues_tail;
            if owns_floor {
                moves.push((*pin, end, FollowBasis::Write));
            } else {
                spent.push(FollowSpent {
                    at: *pin,
                    text: covered.text.clone(),
                    line: covered.line,
                });
            }
        }
        if scope == FollowScope::Write {
            return apply_moves(after, after_day, moves, spent);
        }
        // Repair scope continues to the ledger rule for the rest.
        let mut ledger = ledger_moves_for(
            after_day,
            after_join,
            after_sections,
            &exact_pins,
        );
        // Write-basis moves win; ledger never re-plans an exact pin.
        ledger.retain(|candidate| !exact_pins.contains(&candidate.from));
        for candidate in ledger {
            moves.push((candidate.from, candidate.to, FollowBasis::Ledger));
        }
        return apply_moves(after, after_day, moves, spent);
    }

    // No before ledger: Write scope plans nothing, Repair scope is
    // ledger-only over every covered note.
    if scope == FollowScope::Write {
        return FollowPlan {
            updated: after.to_string(),
            moves: Vec::new(),
            spent: Vec::new(),
        };
    }
    let ledger = ledger_moves(after_day, after_join, after_sections);
    for candidate in ledger {
        moves.push((candidate.from, candidate.to, FollowBasis::Ledger));
    }
    apply_moves(after, after_day, moves, spent)
}

fn attached_map(join: &Join) -> BTreeMap<i64, StretchInfo> {
    let mut map: BTreeMap<i64, StretchInfo> = BTreeMap::new();
    for (_, _, notes) in &join.attached {
        for note in notes {
            map.entry(note.at).or_insert_with(|| StretchInfo {
                end: note.end,
                live: false,
            });
        }
    }
    for note in &join.live {
        map.entry(note.at).or_insert_with(|| StretchInfo {
            end: note.end,
            live: true,
        });
    }
    map
}

fn live_end(day: &DaySpan) -> Option<i64> {
    match &day.live {
        Some(LiveView::OpenGap { since, minutes, .. }) => {
            Some(*since + *minutes)
        }
        _ => None,
    }
}

fn sessions_of(day: &DaySpan) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    for segment in &day.segments {
        if let Segment::Session(session) = segment {
            out.push((session.start, session.end));
        }
    }
    out
}

/// Walk chained sessions: while some post-write session contains `m`,
/// set `m` to that session's end. Returns the first minute outside
/// every session, or `None` when no session contains the pin.
fn walk_sessions(day: &DaySpan, pin: i64) -> Option<i64> {
    let sessions = sessions_of(day);
    if !sessions
        .iter()
        .any(|(start, end)| *start <= pin && pin < *end)
    {
        return None;
    }
    let mut cursor = pin;
    loop {
        let mut next: Option<i64> = None;
        for (start, end) in &sessions {
            if *start <= cursor && cursor < *end {
                next = Some(next.map_or(*end, |best: i64| best.max(*end)));
            }
        }
        match next {
            Some(end) if end > cursor => cursor = end,
            _ => break,
        }
    }
    Some(cursor)
}

fn pin_movable(sections: &[GapsSection], pin: i64) -> bool {
    let needle = u16::try_from(pin).ok();
    let Some(needle) = needle else {
        return false;
    };
    let mut hits = Vec::new();
    for (section_index, section) in sections.iter().enumerate() {
        for row in &section.rows {
            if row.kind == super::parse::GapRowKind::Note
                && row.minutes == Some(needle)
            {
                if row.duplicate_pin {
                    return false;
                }
                hits.push(section_index);
            }
        }
    }
    hits.len() == 1 && hits[0] == 0 && !sections.is_empty()
}

fn live_contains(day: &DaySpan, at: i64) -> bool {
    match &day.live {
        Some(LiveView::OpenGap { since, minutes, .. }) => {
            *since <= at && at < *since + *minutes
        }
        _ => false,
    }
}

fn next_session_start(sessions: &[(i64, i64)], after: i64) -> Option<i64> {
    sessions
        .iter()
        .filter_map(|(start, _)| (*start > after).then_some(*start))
        .min()
}

/// The slice a write-basis candidate at `candidate` would actually own
/// after the write: from `candidate` to the next session, the next
/// attached pin in the same post-write gap or live tail, and the
/// pre-write stretch end. Returns the slice end and whether the slice
/// is the live tail.
fn write_slice_end(
    after_day: &DaySpan,
    after_join: &Join,
    candidate: i64,
    pre_end: i64,
) -> Option<(i64, bool)> {
    if live_contains(after_day, candidate) {
        let live_end = match &after_day.live {
            Some(LiveView::OpenGap { since, minutes, .. }) => *since + *minutes,
            _ => return None,
        };
        let next_pin = after_join
            .live
            .iter()
            .filter_map(|note| (note.at > candidate).then_some(note.at))
            .min();
        let mut slice_end = live_end.min(pre_end);
        if let Some(pin) = next_pin {
            slice_end = slice_end.min(pin);
        }
        return Some((slice_end, true));
    }
    // A session end is the next gap's start; fall back to containing
    // the candidate when the ledger merged or trimmed around it.
    let mut gap_hit: Option<(i64, i64)> = None;
    for segment in &after_day.segments {
        if let Segment::Gap(gap) = segment {
            if gap.start == candidate {
                gap_hit = Some((gap.start, gap.end));
                break;
            }
            if gap_hit.is_none()
                && gap.start <= candidate
                && candidate < gap.end
            {
                gap_hit = Some((gap.start, gap.end));
            }
        }
    }
    let (gap_start, gap_end) = gap_hit?;
    let next_pin = after_join
        .notes_for_gap(gap_start, gap_end)
        .iter()
        .filter_map(|note| (note.at > candidate).then_some(note.at))
        .min();
    let sessions = sessions_of(after_day);
    let next_session = next_session_start(&sessions, candidate);
    let mut slice_end = gap_end.min(pre_end);
    if let Some(start) = next_session {
        slice_end = slice_end.min(start);
    }
    if let Some(pin) = next_pin {
        slice_end = slice_end.min(pin);
    }
    Some((slice_end, false))
}

fn gap_at_start(day: &DaySpan, at: i64) -> Option<(i64, i64, i64)> {
    for segment in &day.segments {
        if let Segment::Gap(gap) = segment
            && gap.start == at
        {
            return Some((gap.start, gap.end, gap.minutes));
        }
    }
    None
}

fn live_since(day: &DaySpan) -> Option<i64> {
    match &day.live {
        Some(LiveView::OpenGap { since, .. }) => Some(*since),
        _ => None,
    }
}

fn ledger_moves(
    day: &DaySpan,
    join: &Join,
    sections: &[GapsSection],
) -> Vec<FollowMove> {
    ledger_moves_for(day, join, sections, &BTreeSet::new())
}

fn ledger_moves_for(
    day: &DaySpan,
    join: &Join,
    sections: &[GapsSection],
    exclude: &BTreeSet<i64>,
) -> Vec<FollowMove> {
    let sessions = sessions_of(day);
    // Group covered pins by their proving session so the latest pin
    // inside one session wins.
    let mut by_session: BTreeMap<(i64, i64, usize), Vec<i64>> = BTreeMap::new();
    let mut session_of: BTreeMap<i64, (i64, i64, usize)> = BTreeMap::new();
    for note in &join.covered {
        if exclude.contains(&note.at) {
            continue;
        }
        let containing: Vec<(i64, i64, usize)> = day
            .segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Session(session)
                    if session.start <= note.at && note.at < session.end =>
                {
                    Some((session.start, session.end, session.line))
                }
                _ => None,
            })
            .collect();
        if containing.is_empty() {
            continue;
        }
        let latest = containing
            .into_iter()
            .max_by(|left, right| {
                left.1.cmp(&right.1).then(left.0.cmp(&right.0))
            })
            .expect("containing session");
        session_of.insert(note.at, latest);
        by_session.entry(latest).or_default().push(note.at);
    }

    let mut winners: BTreeSet<i64> = BTreeSet::new();
    for (session_key, pins) in &by_session {
        let (_, session_end, _) = *session_key;
        let mut qualified: Vec<i64> = pins
            .iter()
            .copied()
            .filter(|pin| {
                ledger_proven(*pin, session_end, &sessions, day, join, sections)
            })
            .collect();
        qualified.sort_unstable();
        if let Some(latest) = qualified.into_iter().next_back() {
            winners.insert(latest);
        }
    }

    winners
        .into_iter()
        .filter_map(|pin| {
            let (_, end, _) =
                session_of.get(&pin).copied().unwrap_or((pin, pin, 0));
            Some(FollowMove {
                from: pin,
                to: end,
                text: join
                    .covered
                    .iter()
                    .find(|note| note.at == pin)?
                    .text
                    .clone(),
                line: 0,
                start: end,
                end,
                minutes: 0,
                open: false,
                basis: FollowBasis::Ledger,
            })
        })
        .collect()
}

fn ledger_proven(
    pin: i64,
    session_end: i64,
    sessions: &[(i64, i64)],
    day: &DaySpan,
    join: &Join,
    sections: &[GapsSection],
) -> bool {
    let destination = session_end;
    // No session starts strictly inside (pin, destination). Stacked or
    // swallowed sessions stay unproven.
    if sessions
        .iter()
        .any(|(start, _)| *start > pin && *start < destination)
    {
        return false;
    }
    // The destination starts a gap segment or today's live tail.
    let gap = gap_at_start(day, destination);
    let live = live_since(day);
    let starts_gap = gap.is_some();
    let starts_live = live.is_some_and(|since| since == destination);
    if !starts_gap && !starts_live {
        return false;
    }
    // The destination pin is not taken by any note row. The follow
    // engine never plans onto a taken pin; the CLI refuses instead.
    if let Ok(dest_u16) = u16::try_from(destination) {
        let taken =
            sections
                .iter()
                .flat_map(|section| &section.rows)
                .any(|row| {
                    row.kind == super::parse::GapRowKind::Note
                        && row.minutes == Some(dest_u16)
                });
        if taken {
            return false;
        }
    }
    // The destination gap holds no attached notes anywhere inside it,
    // including a later first pin that owns its head and any notes in
    // the live tail. Stealing that time would hide another note's
    // stretch.
    if starts_gap {
        let (gap_start, gap_end, minutes) =
            gap.expect("starting gap has geometry");
        if !join.notes_for_gap(gap_start, gap_end).is_empty() {
            return false;
        }
        if minutes < MIN_FILL_GAP_MINUTES {
            return false;
        }
    } else if !join.live.is_empty() {
        return false;
    }
    // The pin is unique and lives in the first section.
    pin_movable(sections, pin)
}

fn apply_moves(
    after: &str,
    after_day: &DaySpan,
    planned: Vec<(i64, i64, FollowBasis)>,
    mut spent: Vec<FollowSpent>,
) -> FollowPlan {
    // Write-basis decisions are authoritative: two accepted moves never
    // claim one destination. Keep the write move on a collision.
    let mut by_destination: BTreeMap<i64, (i64, FollowBasis)> = BTreeMap::new();
    for (from, to, basis) in planned {
        if from == to {
            continue;
        }
        match by_destination.get(&to) {
            None => {
                by_destination.insert(to, (from, basis));
            }
            Some((_, existing)) => {
                if *existing == FollowBasis::Ledger
                    && basis == FollowBasis::Write
                {
                    by_destination.insert(to, (from, basis));
                }
            }
        }
    }
    let mut ordered: Vec<(i64, i64, FollowBasis)> = by_destination
        .into_iter()
        .map(|(to, (from, basis))| (from, to, basis))
        .collect();
    ordered.sort_by_key(|left| left.0);
    if ordered.is_empty() {
        spent.sort_by_key(|entry| entry.at);
        return FollowPlan {
            updated: after.to_string(),
            moves: Vec::new(),
            spent,
        };
    }
    let mut updated = after.to_string();
    let mut accepted: Vec<(i64, i64, FollowBasis)> = Vec::new();
    for (from, to, basis) in ordered {
        let Ok(from_u16) = u16::try_from(from) else {
            continue;
        };
        let Ok(to_u16) = u16::try_from(to) else {
            continue;
        };
        match write::move_pin(&updated, from_u16, to_u16) {
            Ok(next) => {
                updated = next;
                accepted.push((from, to, basis));
            }
            Err(_) => {
                // Stretches are disjoint, so a refusal means the ledger
                // changed under the plan. A taken destination keeps a
                // write-basis note spent; ledger-basis notes just drop.
                if basis == FollowBasis::Write {
                    let text =
                        final_text(&updated, from).unwrap_or_else(|| {
                            format!("gap note at {}", format_pin(from))
                        });
                    let line = cover_line(&updated, from);
                    if !spent.iter().any(|entry| entry.at == from) {
                        spent.push(FollowSpent {
                            at: from,
                            text,
                            line,
                        });
                    }
                }
            }
        }
    }
    // Re-join the postimage reusing the caller's day: pin moves never
    // change sessions, so no new day-span computation is needed. Only
    // the note rows are reparsed for final line and slice receipts.
    let mut moves: Vec<FollowMove> = Vec::new();
    let updated_lines: Vec<&str> = updated.lines().collect();
    let updated_sections = parse_all_sections(&updated_lines);
    let final_join = join::join_sections(
        after_day,
        &updated_sections,
        join::NUMBERING_THRESHOLD_MINUTES,
    );
    let mut final_slices: BTreeMap<i64, (usize, i64, i64, i64, bool)> =
        BTreeMap::new();
    for (_, _, notes) in &final_join.attached {
        for note in notes {
            final_slices.entry(note.at).or_insert((
                note.line,
                note.start,
                note.end,
                note.minutes,
                false,
            ));
        }
    }
    for note in &final_join.live {
        final_slices.entry(note.at).or_insert((
            note.line,
            note.start,
            note.end,
            note.minutes,
            true,
        ));
    }
    // Fall back to the gap geometry when a moved pin is somehow not
    // attached after the move (defensive; disjoint stretches forbid it).
    for (from, to, basis) in accepted {
        let text = final_text(&updated, to).unwrap_or_default();
        if let Some((line, start, end, minutes, open)) =
            final_slices.get(&to).copied()
        {
            moves.push(FollowMove {
                from,
                to,
                text,
                line,
                start,
                end,
                minutes,
                open,
                basis,
            });
        } else {
            let (start, end, open) =
                gap_geometry(after_day, to).unwrap_or((to, to, false));
            moves.push(FollowMove {
                from,
                to,
                text,
                line: 0,
                start,
                end,
                minutes: (end - start).max(0),
                open,
                basis,
            });
        }
    }
    moves.sort_by_key(|left| left.from);
    let mut spent_sorted = spent;
    spent_sorted.sort_by_key(|left| left.at);
    FollowPlan {
        updated,
        moves,
        spent: spent_sorted,
    }
}

fn format_pin(pin: i64) -> String {
    format!("{:02}:{:02}", pin.div_euclid(60), pin.rem_euclid(60))
}

fn cover_line(updated: &str, pin: i64) -> usize {
    let needle = u16::try_from(pin).ok();
    let Some(needle) = needle else {
        return 0;
    };
    let lines: Vec<&str> = updated.lines().collect();
    for section in parse_all_sections(&lines) {
        for row in &section.rows {
            if row.kind == super::parse::GapRowKind::Note
                && row.minutes == Some(needle)
            {
                return row.line;
            }
        }
    }
    0
}

fn final_text(updated: &str, pin: i64) -> Option<String> {
    let needle = u16::try_from(pin).ok()?;
    let lines: Vec<&str> = updated.lines().collect();
    for section in parse_all_sections(&lines) {
        for row in &section.rows {
            if row.kind == super::parse::GapRowKind::Note
                && row.minutes == Some(needle)
            {
                return row.text.clone();
            }
        }
    }
    None
}

fn gap_geometry(day: &DaySpan, at: i64) -> Option<(i64, i64, bool)> {
    for segment in &day.segments {
        if let Segment::Gap(gap) = segment
            && gap.start <= at
            && at < gap.end
        {
            return Some((gap.start, gap.end, false));
        }
    }
    if let Some(LiveView::OpenGap { since, minutes, .. }) = &day.live
        && *since <= at
    {
        return Some((*since, *since + *minutes, true));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn policy_today(now: i64) -> DaySpanPolicy {
        DaySpanPolicy::today(
            NaiveDate::from_ymd_opt(2026, 12, 1).expect("date"),
            now,
            None,
        )
    }

    #[test]
    fn write_basis_moves_to_session_end() {
        let before = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "## Gaps\n",
            "- **0900** lunch\n",
        );
        let after = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "- [x] (**0900-0910** [t:: 10m]) — READ\n",
            "## Gaps\n",
            "- **0900** lunch\n",
        );
        let plan = plan(
            Some(before),
            after,
            &policy_today(12 * 60),
            FollowScope::Write,
        );
        assert_eq!(plan.moves.len(), 1);
        assert_eq!((plan.moves[0].from, plan.moves[0].to), (540, 550));
        assert!(plan.spent.is_empty());
        assert!(plan.updated.contains("- **0910** lunch"));
    }

    #[test]
    fn whole_gap_fill_is_spent() {
        let before = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "## Gaps\n",
            "- **0900** lunch\n",
        );
        let after = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "- [x] (**0900-1200** [t:: 180m]) — READ\n",
            "## Gaps\n",
            "- **0900** lunch\n",
        );
        let plan = plan(
            Some(before),
            after,
            &policy_today(12 * 60),
            FollowScope::Write,
        );
        assert!(plan.moves.is_empty());
        assert_eq!(plan.spent.len(), 1);
    }

    #[test]
    fn ledger_basis_repairs_a_covered_pin() {
        let contents = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "- [x] (**0900-0910** [t:: 10m]) — READ\n",
            "## Gaps\n",
            "- **0900** lunch\n",
        );
        let proven = proven_move(contents, &policy_today(12 * 60), 540);
        assert!(proven.is_some());
        assert_eq!(proven.expect("move").to, 550);
    }

    #[test]
    fn a_growing_open_tail_can_only_block_a_ledger_move() {
        let contents = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "## Gaps\n",
            "- **0830** covered note\n",
            "- **0905** later live note\n",
        );

        // Before the tail reaches the second pin, the first note can
        // follow its session to the open gap. As now advances, that pin
        // joins the same live tail and makes the move unsafe.
        let before_pin = plan(
            None,
            contents,
            &policy_today(9 * 60 + 3),
            FollowScope::Repair,
        );
        assert_eq!(before_pin.moves.len(), 1);
        assert_eq!(
            (before_pin.moves[0].from, before_pin.moves[0].to),
            (510, 540)
        );

        let after_pin = plan(
            None,
            contents,
            &policy_today(9 * 60 + 6),
            FollowScope::Repair,
        );
        assert!(
            after_pin.moves.is_empty(),
            "a later live-tail boundary may refuse an earlier move, not require a new one"
        );
    }

    fn hhmm_to_minutes(id: &str, text: &str) -> i64 {
        let (left, right) = text
            .split_once(':')
            .unwrap_or_else(|| panic!("{id}: expected HH:MM, got {text:?}"));
        left.parse::<i64>().expect("hour") * 60
            + right.parse::<i64>().expect("minute")
    }

    fn str_field<'a>(
        id: &str,
        value: &'a serde_json::Value,
        field: &str,
    ) -> &'a str {
        value
            .get(field)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("{id}: expected string field {field:?}"))
    }

    #[test]
    fn move_vectors_match_writer() {
        use super::super::follow_vectors::{
            load_follow_fixture, rust_follow_vectors,
        };
        use super::super::write;
        let fixture = load_follow_fixture().expect("load follow fixture");
        let vectors =
            rust_follow_vectors(&fixture, "move").expect("move group");
        assert!(!vectors.is_empty(), "move group must carry cases");
        for vector in vectors {
            let id = vector.id.as_str();
            assert_eq!(vector.mode, "apply", "{id}: move mode is apply");
            let op = str_field(id, &vector.input, "op");
            assert_eq!(op, "move", "{id}: unknown op {op:?}");
            let note = str_field(id, &vector.input, "note");
            let from =
                hhmm_to_minutes(id, str_field(id, &vector.input, "from"));
            let to = hhmm_to_minutes(
                id,
                vector.input["to"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{id}: missing to")),
            );
            let from_u16 = u16::try_from(from).expect("from pin");
            let to_u16 = u16::try_from(to).expect("to pin");
            let expected = &vector.expected;
            let refusal = expected["refusal"].as_str();
            match write::move_pin(note, from_u16, to_u16) {
                Ok(postimage) => {
                    assert!(
                        refusal.is_none(),
                        "{id}: expected refusal, got postimage"
                    );
                    assert_eq!(
                        postimage,
                        str_field(id, expected, "note"),
                        "{id}: postimage"
                    );
                }
                Err(refused) => {
                    assert_eq!(
                        refused.as_str(),
                        refusal.expect("{id}: refusal"),
                        "{id}: refusal"
                    );
                }
            }
        }
    }

    #[test]
    fn follow_vectors_match_planner() {
        use super::super::follow_vectors::{
            load_follow_fixture, rust_follow_vectors,
        };
        use chrono::NaiveDate;
        let fixture = load_follow_fixture().expect("load follow fixture");
        let vectors =
            rust_follow_vectors(&fixture, "follow").expect("follow group");
        assert!(!vectors.is_empty(), "follow group must carry cases");
        for vector in vectors {
            let id = vector.id.as_str();
            assert_eq!(vector.mode, "plan", "{id}: follow mode is plan");
            let before = vector.input["before"].as_str().map(str::to_string);
            let after = str_field(id, &vector.input, "after");
            let date_text = str_field(id, &vector.input, "date");
            let date = NaiveDate::parse_from_str(date_text, "%Y-%m-%d")
                .unwrap_or_else(|_| panic!("{id}: bad date"));
            let now = hhmm_to_minutes(id, str_field(id, &vector.input, "now"));
            let is_today = vector.input["is_today"]
                .as_bool()
                .unwrap_or_else(|| panic!("{id}: missing is_today"));
            let scope_text = str_field(id, &vector.input, "scope");
            let scope = match scope_text {
                "write" => FollowScope::Write,
                "repair" => FollowScope::Repair,
                other => panic!("{id}: unknown scope {other:?}"),
            };
            let policy = if is_today {
                DaySpanPolicy::today(date, now, None)
            } else {
                DaySpanPolicy::past(date)
            };
            let plan = plan(before.as_deref(), after, &policy, scope);
            let expected = &vector.expected;
            assert_eq!(
                plan.updated,
                str_field(id, expected, "updated"),
                "{id}: updated"
            );
            let expected_moves =
                expected["moves"].as_array().expect("{id}: moves array");
            assert_eq!(
                plan.moves.len(),
                expected_moves.len(),
                "{id}: move count"
            );
            for (actual, expected_move) in
                plan.moves.iter().zip(expected_moves.iter())
            {
                assert_eq!(
                    actual.from,
                    hhmm_to_minutes(id, str_field(id, expected_move, "from")),
                    "{id}: move from"
                );
                assert_eq!(
                    actual.to,
                    hhmm_to_minutes(id, str_field(id, expected_move, "to")),
                    "{id}: move to"
                );
                assert_eq!(
                    actual.text,
                    str_field(id, expected_move, "text"),
                    "{id}: move text"
                );
                assert_eq!(
                    actual.line,
                    expected_move["line"].as_u64().expect("{id}: line")
                        as usize,
                    "{id}: move line"
                );
                assert_eq!(
                    actual.start,
                    hhmm_to_minutes(id, str_field(id, expected_move, "start")),
                    "{id}: move start"
                );
                assert_eq!(
                    actual.end,
                    hhmm_to_minutes(id, str_field(id, expected_move, "end")),
                    "{id}: move end"
                );
                assert_eq!(
                    actual.minutes,
                    expected_move["minutes"].as_i64().expect("{id}: minutes"),
                    "{id}: move minutes"
                );
                assert_eq!(
                    actual.open,
                    expected_move["open"].as_bool().unwrap_or(false),
                    "{id}: move open"
                );
                let basis = str_field(id, expected_move, "basis");
                assert_eq!(actual.basis.as_str(), basis, "{id}: basis");
            }
            let expected_spent =
                expected["spent"].as_array().expect("{id}: spent array");
            assert_eq!(
                plan.spent.len(),
                expected_spent.len(),
                "{id}: spent count"
            );
            for (actual, expected_spent) in
                plan.spent.iter().zip(expected_spent.iter())
            {
                assert_eq!(
                    actual.at,
                    hhmm_to_minutes(id, str_field(id, expected_spent, "at")),
                    "{id}: spent at"
                );
                assert_eq!(
                    actual.text,
                    str_field(id, expected_spent, "text"),
                    "{id}: spent text"
                );
                assert_eq!(
                    actual.line,
                    expected_spent["line"].as_u64().expect("{id}: line")
                        as usize,
                    "{id}: spent line"
                );
            }
        }
    }

    fn join_with_policy(
        contents: &str,
        policy: &DaySpanPolicy,
    ) -> (DaySpan, Join, Vec<GapsSection>) {
        use crate::native::day_span::adapter::adapt_contents;
        use crate::native::day_span::compute::compute;
        let rows = adapt_contents(contents);
        let day = compute(&rows, policy);
        let lines: Vec<&str> = contents.lines().collect();
        let sections = parse_all_sections(&lines);
        let join = join::join_sections(
            &day,
            &sections,
            join::NUMBERING_THRESHOLD_MINUTES,
        );
        (day, join, sections)
    }

    #[test]
    fn plan_with_joins_adds_no_day_span_work_on_no_move_path() {
        use crate::native::day_span::compute::{
            test_compute_calls, test_reset_compute_calls,
        };
        let before = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "## Gaps\n",
            "- **0900** lunch\n",
        );
        let after = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "- [x] (**0900-1200** [t:: 180m]) — READ\n",
            "## Gaps\n",
            "- **0900** lunch\n",
        );
        let policy = policy_today(12 * 60);
        let (after_day, after_join, after_sections) =
            join_with_policy(after, &policy);
        let (before_day, before_join, _) = join_with_policy(before, &policy);
        test_reset_compute_calls();
        let planned = plan_with_joins(
            Some((&before_day, &before_join)),
            after,
            &after_day,
            &after_join,
            &after_sections,
            FollowScope::Write,
        );
        assert!(planned.moves.is_empty());
        assert_eq!(
            test_compute_calls(),
            0,
            "follow must reuse the caller day span on a no-move path"
        );
    }

    #[test]
    fn plan_with_joins_adds_no_day_span_work_on_moving_path() {
        use crate::native::day_span::compute::{
            test_compute_calls, test_reset_compute_calls,
        };
        let before = concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1155** [t:: 115m]) — MEET\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "## Gaps\n",
            "- **1155** lunch\n",
        );
        let after = concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1155** [t:: 115m]) — MEET\n",
            "- [x] (**1155-1210** [t:: 15m]) — READ\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "## Gaps\n",
            "- **1155** lunch\n",
        );
        let policy = policy_today(13 * 60 + 30);
        let (after_day, after_join, after_sections) =
            join_with_policy(after, &policy);
        let (before_day, before_join, _) = join_with_policy(before, &policy);
        test_reset_compute_calls();
        let planned = plan_with_joins(
            Some((&before_day, &before_join)),
            after,
            &after_day,
            &after_join,
            &after_sections,
            FollowScope::Write,
        );
        assert_eq!(planned.moves.len(), 1);
        assert_eq!(
            test_compute_calls(),
            0,
            "follow must reuse the caller day span on a moving path"
        );
    }

    #[test]
    fn write_and_ledger_plans_are_idempotent() {
        let after = concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1155** [t:: 115m]) — MEET\n",
            "- [x] (**1155-1210** [t:: 15m]) — READ\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "## Gaps\n",
            "- **1210** lunch\n",
        );
        let policy = policy_today(13 * 60 + 30);
        let first = plan(None, after, &policy, FollowScope::Repair);
        assert!(first.moves.is_empty());
        assert!(first.spent.is_empty());
        assert_eq!(first.updated, after);
    }
}
