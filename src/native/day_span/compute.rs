//! Pure canonical computation for Gap Time.
//!
//! No I/O, no environment lookup, no wall-clock calls. Clocks arrive
//! with the rows; the policy carries the ledger date and the pinned
//! today instant.

use std::collections::BTreeMap;

use chrono::NaiveDate;

use super::adapter::{RowClock, SpanRow};
use super::catalog::legacy_catalog;
use super::stretch::{fill_stretches, start_token, uncovered_stretches};

/// Policy for one ledger date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DaySpanPolicy {
    pub(crate) date: NaiveDate,
    pub(crate) is_today: bool,
    /// Pinned now in minutes (clamped to 0..1440 by compute).
    pub(crate) now_minutes: i64,
    /// Today-only RFC3339 instant for the serializer.
    pub(crate) as_of: Option<String>,
}

impl DaySpanPolicy {
    pub(crate) fn past(date: NaiveDate) -> Self {
        Self {
            date,
            is_today: false,
            now_minutes: 0,
            as_of: None,
        }
    }

    pub(crate) fn today(
        date: NaiveDate,
        now_minutes: i64,
        as_of: Option<String>,
    ) -> Self {
        Self {
            date,
            is_today: true,
            now_minutes,
            as_of,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// Past day with no span.
    NoSpan,
    /// Today before any timed session starts.
    NotStarted,
    Running,
    OpenGap,
    Closed,
}

impl State {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NoSpan => "none",
            Self::NotStarted => "not_started",
            Self::Running => "running",
            Self::OpenGap => "open_gap",
            Self::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quality {
    Ok,
    Partial,
}

impl Quality {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Partial => "partial",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WarningCode {
    OpenPastPomodoro,
    MultipleOpenPomodoros,
    OverduePomodoro,
    MalformedRow,
}

impl WarningCode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::OpenPastPomodoro => "open_past_pomodoro",
            Self::MultipleOpenPomodoros => "multiple_open_pomodoros",
            Self::OverduePomodoro => "overdue_pomodoro",
            Self::MalformedRow => "malformed_row",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Warning {
    pub(crate) code: WarningCode,
    pub(crate) line: Option<usize>,
    pub(crate) message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpanInfo {
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) minutes: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct TrackedInfo {
    pub(crate) minutes: i64,
    pub(crate) worked: i64,
    pub(crate) off_clock: i64,
    pub(crate) overlap: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionInfo {
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) minutes: i64,
    pub(crate) clock: RowClock,
    pub(crate) name: Option<String>,
    pub(crate) line: usize,
    pub(crate) hue: Option<String>,
    pub(crate) root: Option<String>,
    pub(crate) session_type: Option<String>,
    pub(crate) running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GapInfo {
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) minutes: i64,
    pub(crate) rank: Option<u32>,
    pub(crate) segment: Option<String>,
    pub(crate) labelled: bool,
    /// Today's executable whole-gap token (`x=~HHMM`) for a ranked gap
    /// whose start pin resolves to exactly `[start, end)`.
    pub(crate) fill: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Segment {
    Session(SessionInfo),
    Gap(GapInfo),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LiveView {
    Running {
        since: i64,
        minutes: i64,
        line: usize,
    },
    OpenGap {
        since: i64,
        minutes: i64,
        /// Executable token (`x=~HHMM`) for a positive-length open gap
        /// whose start pin resolves to exactly `[since, now)`.
        fill: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DaySpan {
    pub(crate) date: NaiveDate,
    pub(crate) state: State,
    pub(crate) quality: Quality,
    pub(crate) span: Option<SpanInfo>,
    pub(crate) tracked: TrackedInfo,
    pub(crate) gaps_minutes: i64,
    /// All maximal uncovered intervals.
    pub(crate) gaps_count: usize,
    /// Gaps meeting the five-minute numbered rule.
    pub(crate) gaps_numbered: usize,
    pub(crate) coverage_bp: Option<u32>,
    pub(crate) segments: Vec<Segment>,
    pub(crate) live: Option<LiveView>,
    pub(crate) warnings: Vec<Warning>,
}

struct Eligible<'a> {
    row: &'a SpanRow,
    eff_start: i64,
    eff_end: i64,
}

/// Merge half-open intervals, collapsing adjacency.
pub(crate) fn union_intervals(
    intervals: &mut Vec<(i64, i64)>,
) -> Vec<(i64, i64)> {
    intervals.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (start, end) in intervals.drain(..) {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            if end > last.1 {
                last.1 = end;
            }
            continue;
        }
        merged.push((start, end));
    }
    merged
}

/// Maximal uncovered intervals inside `[span_start, span_end)`.
pub(crate) fn subtract_gaps(
    span_start: i64,
    span_end: i64,
    union: &[(i64, i64)],
) -> Vec<(i64, i64)> {
    let mut gaps = Vec::new();
    let mut cursor = span_start;
    for (start, end) in union {
        if *start > cursor {
            gaps.push((cursor, *start));
        }
        if *end > cursor {
            cursor = *end;
        }
        if cursor >= span_end {
            break;
        }
    }
    if span_end > cursor {
        gaps.push((cursor, span_end));
    }
    gaps
}

fn coverage_bp(tracked: i64, span: i64) -> Option<u32> {
    if span <= 0 {
        return None;
    }
    let tracked_u = u64::try_from(tracked).ok()?;
    let span_u = u64::try_from(span).ok()?;
    let bp = (tracked_u * 20_000 + span_u) / (2 * span_u);
    u32::try_from(bp).ok()
}

#[cfg(test)]
thread_local! {
    /// Day-span `compute` calls on this thread. The Gap Note follow
    /// stage reuses the caller's day and must not add to it.
    static COMPUTE_CALLS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Number of `compute` calls on this thread. Test-only guard for the
/// follow stage's zero-additional-work contract.
#[cfg(test)]
pub(crate) fn test_compute_calls() -> usize {
    COMPUTE_CALLS.with(|slot| slot.get())
}

/// Reset the thread-local `compute` counter. Test-only.
#[cfg(test)]
pub(crate) fn test_reset_compute_calls() {
    COMPUTE_CALLS.with(|slot| slot.set(0));
}

/// Canonical computation over explicit rows and policy.
pub(crate) fn compute(rows: &[SpanRow], policy: &DaySpanPolicy) -> DaySpan {
    #[cfg(test)]
    COMPUTE_CALLS.with(|slot| slot.set(slot.get().saturating_add(1)));
    let now = policy.now_minutes.clamp(0, 1440);
    let mut warnings: Vec<Warning> = Vec::new();

    let valid_open: Vec<&SpanRow> = rows
        .iter()
        .filter(|row| {
            !row.malformed && !row.canceled && row.start != row.end && row.open
        })
        .collect();
    if valid_open.len() > 1 {
        let mut lines: Vec<usize> =
            valid_open.iter().map(|row| row.line).collect();
        lines.sort_unstable();
        warnings.push(Warning {
            code: WarningCode::MultipleOpenPomodoros,
            line: lines.get(1).copied(),
            message: format!(
                "multiple open timed Pomodoros ({} rows)",
                valid_open.len()
            ),
        });
    }

    let mut eligible: Vec<Eligible<'_>> = Vec::new();
    for row in rows {
        if row.canceled {
            continue;
        }
        if row.malformed {
            warnings.push(Warning {
                code: WarningCode::MalformedRow,
                line: Some(row.line),
                message: format!("line {} has no usable time range", row.line),
            });
            continue;
        }
        if row.start == row.end {
            continue;
        }
        if row.open {
            if !policy.is_today {
                warnings.push(Warning {
                    code: WarningCode::OpenPastPomodoro,
                    line: Some(row.line),
                    message: format!(
                        "line {} is an open Pomodoro on a past day",
                        row.line
                    ),
                });
                continue;
            }
            if row.start > now {
                continue;
            }
            if now > row.end + 10 {
                warnings.push(Warning {
                    code: WarningCode::OverduePomodoro,
                    line: Some(row.line),
                    message: format!(
                        "line {} is overdue (planned end {}, now {})",
                        row.line,
                        format_hhmm(row.end.min(1440)),
                        format_hhmm(now),
                    ),
                });
            }
            let eff_start = row.start.clamp(0, 1440);
            let eff_end = now;
            // Zero-width running rows stay eligible for state/live.
            if eff_end < eff_start {
                continue;
            }
            eligible.push(Eligible {
                row,
                eff_start,
                eff_end,
            });
        } else {
            let eff_start = row.start.clamp(0, 1440);
            let eff_end = row.end.min(1440);
            if eff_end <= eff_start {
                continue;
            }
            eligible.push(Eligible {
                row,
                eff_start,
                eff_end,
            });
        }
    }

    // Deterministic source order for downstream segments.
    eligible.sort_by(|a, b| {
        a.eff_start
            .cmp(&b.eff_start)
            .then_with(|| a.eff_end.cmp(&b.eff_end))
            .then_with(|| a.row.line.cmp(&b.row.line))
    });

    if eligible.is_empty() {
        let (state, quality) = if policy.is_today {
            (State::NotStarted, quality_for(&warnings))
        } else {
            (State::NoSpan, quality_for(&warnings))
        };
        return DaySpan {
            date: policy.date,
            state,
            quality,
            span: None,
            tracked: TrackedInfo::default(),
            gaps_minutes: 0,
            gaps_count: 0,
            gaps_numbered: 0,
            coverage_bp: None,
            segments: Vec::new(),
            live: None,
            warnings: sorted_warnings(warnings),
        };
    }

    let span_start = eligible
        .iter()
        .map(|item| item.eff_start)
        .min()
        .unwrap_or(0);
    let span_end = eligible.iter().map(|item| item.eff_end).max().unwrap_or(0);
    let span_minutes = (span_end - span_start).max(0);

    let running: Vec<&Eligible<'_>> = eligible
        .iter()
        .filter(|item| item.row.open && policy.is_today)
        .collect();

    if span_minutes == 0 {
        let live = running
            .iter()
            .max_by_key(|item| (item.eff_start, item.row.line))
            .map(|item| LiveView::Running {
                since: item.eff_start,
                minutes: 0,
                line: item.row.line,
            });
        let segments = eligible
            .iter()
            .map(|item| {
                Segment::Session(SessionInfo {
                    start: item.eff_start,
                    end: item.eff_end,
                    minutes: 0,
                    clock: item.row.clock,
                    name: item.row.name.clone(),
                    line: item.row.line,
                    hue: item.row.hue.clone(),
                    root: item.row.root.clone(),
                    session_type: item.row.session_type.clone(),
                    running: true,
                })
            })
            .collect();
        return DaySpan {
            date: policy.date,
            state: State::Running,
            quality: quality_for(&warnings),
            span: Some(SpanInfo {
                start: span_start,
                end: span_end,
                minutes: 0,
            }),
            tracked: TrackedInfo::default(),
            gaps_minutes: 0,
            gaps_count: 0,
            gaps_numbered: 0,
            coverage_bp: None,
            segments,
            live,
            warnings: sorted_warnings(warnings),
        };
    }

    let mut intervals: Vec<(i64, i64)> = eligible
        .iter()
        .filter(|item| item.eff_end > item.eff_start)
        .map(|item| (item.eff_start, item.eff_end))
        .collect();
    let union = union_intervals(&mut intervals);
    let tracked_minutes: i64 = union.iter().map(|(s, e)| e - s).sum();
    let gap_ranges = subtract_gaps(span_start, span_end, &union);
    let gaps_minutes: i64 = gap_ranges.iter().map(|(s, e)| e - s).sum();

    let (worked, off_clock, overlap) =
        sweep_clocks(&eligible, span_start, span_end);

    // Rank eligible gaps longest-first, earlier start wins ties.
    let mut ranked_order: Vec<usize> = (0..gap_ranges.len()).collect();
    ranked_order.sort_by(|&a, &b| {
        let len_a = gap_ranges[a].1 - gap_ranges[a].0;
        let len_b = gap_ranges[b].1 - gap_ranges[b].0;
        len_b
            .cmp(&len_a)
            .then_with(|| gap_ranges[a].0.cmp(&gap_ranges[b].0))
    });
    let mut ranks: BTreeMap<usize, u32> = BTreeMap::new();
    let mut rank: u32 = 0;
    for index in ranked_order {
        let len = gap_ranges[index].1 - gap_ranges[index].0;
        if len >= 5 {
            rank += 1;
            ranks.insert(index, rank);
        }
    }
    let gaps_numbered = ranks.len();

    // Today's executable fills come from the same uncovered-stretch
    // resolver `x=~HHMM` executes against, at the same exact minute. A gap
    // gets a token only when that token fills exactly the reported
    // interval; nothing is manufactured for a gap the resolver would
    // place elsewhere.
    let fills = if policy.is_today {
        fill_stretches(&uncovered_stretches(rows, now))
    } else {
        Vec::new()
    };
    let fill_for = |start: i64, end: i64| {
        fills
            .iter()
            .find(|fill| fill.start == start && fill.end == end)
            .map(|fill| start_token(fill.start))
    };

    // Legacy catalog association for `~n` selectors.
    let catalog = legacy_catalog(rows, now);
    let mut catalog_by_span: BTreeMap<(i64, i64), String> = BTreeMap::new();
    for entry in catalog
        .iter()
        .filter(|entry| entry.kind == super::catalog::CatalogKind::Gap)
    {
        catalog_by_span
            .entry((entry.start, entry.end))
            .or_insert_with(|| format!("~{}", entry.index));
    }

    let mut gap_infos: Vec<GapInfo> = Vec::with_capacity(gap_ranges.len());
    for (index, (start, end)) in gap_ranges.iter().enumerate() {
        let minutes = end - start;
        let rank = ranks.get(&index).copied();
        let labelled = rank.is_some_and(|rank| rank <= 3 && minutes >= 30);
        let segment = if rank.is_some() {
            catalog_by_span.get(&(*start, *end)).cloned()
        } else {
            None
        };
        let fill = if rank.is_some() {
            fill_for(*start, *end)
        } else {
            None
        };
        gap_infos.push(GapInfo {
            start: *start,
            end: *end,
            minutes,
            rank,
            segment,
            labelled,
            fill,
        });
    }

    let mut session_infos: Vec<SessionInfo> = eligible
        .iter()
        .map(|item| SessionInfo {
            start: item.eff_start,
            end: item.eff_end,
            minutes: (item.eff_end - item.eff_start).max(0),
            clock: item.row.clock,
            name: item.row.name.clone(),
            line: item.row.line,
            hue: item.row.hue.clone(),
            root: item.row.root.clone(),
            session_type: item.row.session_type.clone(),
            running: item.row.open && policy.is_today,
        })
        .collect();
    session_infos.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| a.end.cmp(&b.end))
            .then_with(|| a.line.cmp(&b.line))
    });

    // Chronological segments: sessions and gaps interleaved by start.
    let mut segments: Vec<Segment> = Vec::new();
    let mut session_cursor = 0_usize;
    let mut gap_cursor = 0_usize;
    let mut ordered_gaps = gap_infos.clone();
    ordered_gaps.sort_by_key(|gap| (gap.start, gap.end));
    while session_cursor < session_infos.len()
        || gap_cursor < ordered_gaps.len()
    {
        let next_session = session_infos.get(session_cursor);
        let next_gap = ordered_gaps.get(gap_cursor);
        let take_gap = match (next_session, next_gap) {
            (Some(session), Some(gap)) => {
                (gap.start, gap.end) < (session.start, session.end)
            }
            (None, Some(_)) => true,
            _ => false,
        };
        if take_gap {
            segments.push(Segment::Gap(ordered_gaps[gap_cursor].clone()));
            gap_cursor += 1;
        } else {
            segments
                .push(Segment::Session(session_infos[session_cursor].clone()));
            session_cursor += 1;
        }
    }

    let (state, live) = if policy.is_today {
        if let Some(choice) = running
            .iter()
            .max_by_key(|item| (item.eff_start, item.row.line))
        {
            (
                State::Running,
                Some(LiveView::Running {
                    since: choice.eff_start,
                    minutes: (now - choice.eff_start).max(0),
                    line: choice.row.line,
                }),
            )
        } else {
            let latest_end = eligible
                .iter()
                .map(|item| item.eff_end)
                .max()
                .unwrap_or(now);
            let minutes = (now - latest_end).max(0);
            let fill = if minutes > 0 {
                fill_for(latest_end, now)
            } else {
                None
            };
            (
                State::OpenGap,
                Some(LiveView::OpenGap {
                    since: latest_end,
                    minutes,
                    fill,
                }),
            )
        }
    } else {
        (State::Closed, None)
    };

    DaySpan {
        date: policy.date,
        state,
        quality: quality_for(&warnings),
        span: Some(SpanInfo {
            start: span_start,
            end: span_end,
            minutes: span_minutes,
        }),
        tracked: TrackedInfo {
            minutes: tracked_minutes,
            worked,
            off_clock,
            overlap,
        },
        gaps_minutes,
        gaps_count: gap_ranges.len(),
        gaps_numbered,
        coverage_bp: coverage_bp(tracked_minutes, span_minutes),
        segments,
        live,
        warnings: sorted_warnings(warnings),
    }
}

fn quality_for(warnings: &[Warning]) -> Quality {
    if warnings.is_empty() {
        Quality::Ok
    } else {
        Quality::Partial
    }
}

fn sorted_warnings(mut warnings: Vec<Warning>) -> Vec<Warning> {
    warnings.sort_by(|a, b| {
        a.code.as_str().cmp(b.code.as_str()).then_with(|| {
            a.line
                .unwrap_or(usize::MAX)
                .cmp(&b.line.unwrap_or(usize::MAX))
        })
    });
    warnings
}

/// Boundary sweep for per-clock geometry.
///
/// A minute covered by both clocks counts once in `worked`; remaining
/// covered minutes count in `off_clock`. Overlap counts minutes covered
/// by two or more sessions once, even for triple overlaps.
fn sweep_clocks(
    eligible: &[Eligible<'_>],
    span_start: i64,
    span_end: i64,
) -> (i64, i64, i64) {
    let mut points: Vec<i64> = Vec::new();
    points.push(span_start);
    points.push(span_end);
    for item in eligible {
        if item.eff_end > item.eff_start {
            points.push(item.eff_start);
            points.push(item.eff_end);
        }
    }
    points.sort_unstable();
    points.dedup();
    let mut worked = 0_i64;
    let mut off_clock = 0_i64;
    let mut overlap = 0_i64;
    for window in points.windows(2) {
        let (start, end) = (window[0], window[1]);
        if end <= start {
            continue;
        }
        let mut worked_cover = 0_i64;
        let mut off_cover = 0_i64;
        for item in eligible {
            if item.eff_start <= start && start < item.eff_end {
                match item.row.clock {
                    RowClock::Worked => worked_cover += 1,
                    RowClock::OffClock => off_cover += 1,
                }
            }
        }
        let covering = worked_cover + off_cover;
        if covering == 0 {
            continue;
        }
        let len = end - start;
        if worked_cover > 0 {
            worked += len;
        } else {
            off_clock += len;
        }
        if covering >= 2 {
            overlap += len;
        }
    }
    (worked, off_clock, overlap)
}

fn format_hhmm(minutes: i64) -> String {
    let minutes = minutes.clamp(0, 1440);
    format!("{:02}{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 29).expect("fixture date")
    }

    fn closed(line: usize, start: i64, end: i64, clock: RowClock) -> SpanRow {
        SpanRow::timed(line, start, end, false, clock, Some(format!("S{line}")))
    }

    #[test]
    fn tracked_plus_gaps_equals_span() {
        let rows = [
            closed(2, 450, 480, RowClock::Worked),
            closed(3, 510, 540, RowClock::Worked),
        ];
        let span = compute(&rows, &DaySpanPolicy::past(date()));
        assert_eq!(span.state, State::Closed);
        assert_eq!(span.span.unwrap().minutes, 90);
        assert_eq!(span.tracked.minutes, 60);
        assert_eq!(span.gaps_minutes, 30);
        assert_eq!(
            span.tracked.minutes + span.gaps_minutes,
            span.span.unwrap().minutes
        );
        assert_eq!(span.coverage_bp, Some(6667));
    }

    #[test]
    fn overlap_counts_once_and_does_not_lower_quality() {
        let rows = [
            closed(2, 480, 540, RowClock::Worked),
            closed(3, 510, 570, RowClock::Worked),
        ];
        let span = compute(&rows, &DaySpanPolicy::past(date()));
        assert_eq!(span.tracked.minutes, 90);
        assert_eq!(span.tracked.overlap, 30);
        assert_eq!(span.quality, Quality::Ok);
    }

    #[test]
    fn today_open_tail_is_live_but_not_settled() {
        let rows = [closed(2, 450, 480, RowClock::Worked)];
        let policy = DaySpanPolicy::today(
            date(),
            510,
            Some("2026-11-29T08:30:00-05:00".to_string()),
        );
        let span = compute(&rows, &policy);
        assert_eq!(span.state, State::OpenGap);
        assert_eq!(span.tracked.minutes, 30);
        assert_eq!(span.gaps_minutes, 0);
        assert_eq!(
            span.live,
            Some(LiveView::OpenGap {
                since: 480,
                minutes: 30,
                fill: Some("x=~0800".to_string()),
            })
        );
    }
}
