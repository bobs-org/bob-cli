//! Read-time join of `## Gaps` pins onto a day's `DaySpan`.
//!
//! `compute()` stays note-blind. This pass classifies each pin against the
//! same snapshot the serializer reports: covered by a session, attached to
//! a settled gap or today's open tail, or outside. Attached notes partition
//! their gap; the first pin also takes the head so the slices cover it.

use super::parse::{GapNoteRow, GapRowKind, GapsSection};
use crate::native::day_span::compute::{DaySpan, LiveView, Segment, State};
use crate::native::day_span::stretch::MIN_FILL_GAP_MINUTES;

/// Offer / noteworthy floor when `gaps.note_prompt` is `off`.
pub(crate) const NUMBERING_THRESHOLD_MINUTES: i64 = MIN_FILL_GAP_MINUTES;

/// One attached note and the slice of its gap that it owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttachedNote {
    pub(crate) at: i64,
    pub(crate) text: String,
    pub(crate) line: usize,
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) minutes: i64,
}

/// A pin that a session interval covers. The follow engine may move
/// it forward to the rest of its stretch; otherwise it stays covered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CoveredNote {
    pub(crate) at: i64,
    pub(crate) text: String,
    pub(crate) line: usize,
    pub(crate) session_name: Option<String>,
    pub(crate) session_start: i64,
    pub(crate) session_end: i64,
    pub(crate) session_line: usize,
}

/// Why a pin sits outside every gap and session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutsideReason {
    BeforeSpan,
    AfterSpan,
    Future,
    NoSpan,
}

impl OutsideReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::BeforeSpan => "before_span",
            Self::AfterSpan => "after_span",
            Self::Future => "future",
            Self::NoSpan => "no_span",
        }
    }
}

/// A pin that did not land on a gap or a covering session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutsideNote {
    pub(crate) at: i64,
    pub(crate) text: String,
    pub(crate) line: usize,
    pub(crate) reason: OutsideReason,
}

/// A reported, unrepaired diagnostic from the section or a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JoinWarning {
    pub(crate) code: &'static str,
    pub(crate) line: usize,
    pub(crate) message: String,
}

/// Pure join result for one day. Counts are settled gaps plus today's
/// open tail when it qualifies; `noted_minutes` is settled only.
/// Empty bullets never enter the authored fields above: they land in
/// `empty` (needs a note) or `stale_empty`, and leave every other field
/// byte-identical to the bullet-free join.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Join {
    pub(crate) attached: Vec<(i64, i64, Vec<AttachedNote>)>,
    pub(crate) live: Vec<AttachedNote>,
    pub(crate) covered: Vec<CoveredNote>,
    pub(crate) outside: Vec<OutsideNote>,
    pub(crate) warnings: Vec<JoinWarning>,
    pub(crate) noted: u32,
    pub(crate) noteworthy: u32,
    pub(crate) noted_minutes: i64,
    pub(crate) threshold_minutes: i64,
    pub(crate) empty: Vec<EmptyBullet>,
    pub(crate) stale_empty: Vec<StaleEmpty>,
}

/// One empty bullet that needs a note: its pin lies in a settled gap
/// segment at or above the threshold with no attached authored note.
/// It carries that gap's geometry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EmptyBullet {
    pub(crate) at: i64,
    pub(crate) line: usize,
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) minutes: i64,
    pub(crate) has_children: bool,
}

/// Why an empty bullet is stale (never needs a note).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StaleEmptyReason {
    Duplicate,
    Noted,
    Covered,
    Open,
    Short,
    Outside,
}

impl StaleEmptyReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Duplicate => "duplicate",
            Self::Noted => "noted",
            Self::Covered => "covered",
            Self::Open => "open",
            Self::Short => "short",
            Self::Outside => "outside",
        }
    }
}

/// An empty bullet that needs no note, with its stale reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StaleEmpty {
    pub(crate) at: i64,
    pub(crate) line: usize,
    pub(crate) reason: StaleEmptyReason,
    pub(crate) has_children: bool,
}

impl Join {
    pub(crate) fn notes_for_gap(
        &self,
        start: i64,
        end: i64,
    ) -> &[AttachedNote] {
        self.attached
            .iter()
            .find(|(gap_start, gap_end, _)| {
                *gap_start == start && *gap_end == end
            })
            .map(|(_, _, notes)| notes.as_slice())
            .unwrap_or(&[])
    }

    pub(crate) fn spoken_noted(&self) -> u32 {
        self.noted
    }
}

/// Join `rows` onto `day`. `threshold` is already resolved (`off` →
/// [`NUMBERING_THRESHOLD_MINUTES`]).
pub(crate) fn join(day: &DaySpan, rows: &[GapNoteRow], threshold: i64) -> Join {
    join_with_warnings(day, rows, threshold, Vec::new())
}

/// Join every real `## Gaps` section, reporting extra headers as
/// `duplicate_section`.
pub(crate) fn join_sections(
    day: &DaySpan,
    sections: &[GapsSection],
    threshold: i64,
) -> Join {
    let mut warnings = Vec::new();
    for section in sections.iter().skip(1) {
        warnings.push(JoinWarning {
            code: "duplicate_section",
            line: section.header_number,
            message: "another ## Gaps section; writers use the first"
                .to_string(),
        });
    }
    let rows: Vec<&GapNoteRow> = sections
        .iter()
        .flat_map(|section| section.rows.iter())
        .collect();
    let owned: Vec<GapNoteRow> = rows.into_iter().cloned().collect();
    join_with_warnings(day, &owned, threshold, warnings)
}

fn join_with_warnings(
    day: &DaySpan,
    rows: &[GapNoteRow],
    threshold: i64,
    mut warnings: Vec<JoinWarning>,
) -> Join {
    let sessions: Vec<&crate::native::day_span::compute::SessionInfo> = day
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Session(session) => Some(session),
            Segment::Gap(_) => None,
        })
        .collect();
    let gaps: Vec<(i64, i64, i64)> = day
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Gap(gap) => Some((gap.start, gap.end, gap.minutes)),
            Segment::Session(_) => None,
        })
        .collect();
    let live_range = match &day.live {
        Some(LiveView::OpenGap { since, minutes, .. }) if *minutes >= 0 => {
            Some((*since, *since + *minutes))
        }
        _ => None,
    };
    let now = now_minutes(day);
    let today = matches!(
        day.state,
        State::NotStarted | State::Running | State::OpenGap
    );

    let mut attached: Vec<(i64, i64, Vec<Pending>)> = gaps
        .iter()
        .map(|(start, end, _)| (*start, *end, Vec::new()))
        .collect();
    let mut live_pending: Vec<Pending> = Vec::new();
    let mut covered = Vec::new();
    let mut outside = Vec::new();

    for row in rows {
        match row.kind {
            // Empty bullets never join as authored notes; the classifier
            // below sorts them into `empty` and `stale_empty`.
            GapRowKind::Empty => {}
            GapRowKind::Malformed => {
                let code = row.malformed_reason.unwrap_or("malformed");
                warnings.push(JoinWarning {
                    code,
                    line: row.line,
                    message: match code {
                        "indented" => {
                            "indented row-like text is not a Gap Note"
                                .to_string()
                        }
                        _ => "row-like text that is not a Gap Note".to_string(),
                    },
                });
            }
            GapRowKind::Note => {
                if row.too_long {
                    warnings.push(JoinWarning {
                        code: "too_long",
                        line: row.line,
                        message: "note text is over 200 characters".to_string(),
                    });
                }
                if row.duplicate_pin {
                    warnings.push(JoinWarning {
                        code: "duplicate_pin",
                        line: row.line,
                        message: "another note already uses this pin"
                            .to_string(),
                    });
                }
                let Some(pin) = row.minutes.map(i64::from) else {
                    continue;
                };
                let text = row.text.clone().unwrap_or_default();
                let pending = Pending {
                    at: pin,
                    text: text.clone(),
                    line: row.line,
                };
                if let Some(session) = sessions
                    .iter()
                    .find(|session| session.start <= pin && pin < session.end)
                {
                    covered.push(CoveredNote {
                        at: pin,
                        text,
                        line: row.line,
                        session_name: session.name.clone(),
                        session_start: session.start,
                        session_end: session.end,
                        session_line: session.line,
                    });
                    continue;
                }
                if let Some((_, _, bucket)) = attached
                    .iter_mut()
                    .find(|(start, end, _)| *start <= pin && pin < *end)
                {
                    bucket.push(pending);
                    continue;
                }
                if let Some((start, end)) = live_range
                    && start <= pin
                    && pin < end
                {
                    live_pending.push(pending);
                    continue;
                }
                let reason = if day.span.is_none() {
                    OutsideReason::NoSpan
                } else if today && now.is_some_and(|now| pin >= now) {
                    OutsideReason::Future
                } else if day.span.is_some_and(|span| pin < span.start) {
                    OutsideReason::BeforeSpan
                } else {
                    OutsideReason::AfterSpan
                };
                outside.push(OutsideNote {
                    at: pin,
                    text,
                    line: row.line,
                    reason,
                });
            }
        }
    }

    let mut noted = 0_u32;
    let mut noteworthy = 0_u32;
    let mut noted_minutes = 0_i64;
    let mut attached_out = Vec::new();
    for (start, end, minutes) in &gaps {
        let mut bucket = attached
            .iter_mut()
            .find(|(gap_start, gap_end, _)| {
                gap_start == start && gap_end == end
            })
            .map(|(_, _, notes)| std::mem::take(notes))
            .unwrap_or_default();
        let notes = assign_slices(*start, *end, &mut bucket);
        let has_note = !notes.is_empty();
        if has_note {
            noted = noted.saturating_add(1);
            noted_minutes = noted_minutes.saturating_add(*minutes);
        }
        if *minutes >= threshold || has_note {
            noteworthy = noteworthy.saturating_add(1);
        }
        if !notes.is_empty() {
            attached_out.push((*start, *end, notes));
        }
    }

    let live = live_range
        .map(|(start, end)| assign_slices(start, end, &mut live_pending))
        .unwrap_or_default();
    if let Some((start, end)) = live_range {
        let minutes = end - start;
        let has_note = !live.is_empty();
        if has_note {
            noted = noted.saturating_add(1);
        }
        if minutes >= threshold || has_note {
            noteworthy = noteworthy.saturating_add(1);
        }
    }

    let (empty, stale_empty) = classify_empty(day, rows, threshold);
    Join {
        attached: attached_out,
        live,
        covered,
        outside,
        warnings,
        noted,
        noteworthy,
        noted_minutes,
        threshold_minutes: threshold,
        empty,
        stale_empty,
    }
}

/// Classify every [`GapRowKind::Empty`] row against `day`. A bullet is
/// needs-note when its pin is not a duplicate, lies inside a settled gap
/// segment (never today's live open tail), that gap is at least
/// `threshold` long, and the gap holds no attached authored note.
/// Everything else is stale with one reason. Authored rows are never
/// consulted for counts: this pass only reads them for `noted`.
///
/// The sync planner reuses this exact function, so the writer side and
/// the read side can never disagree about which bullets are valid.
pub(crate) fn classify_empty(
    day: &DaySpan,
    rows: &[GapNoteRow],
    threshold: i64,
) -> (Vec<EmptyBullet>, Vec<StaleEmpty>) {
    let sessions: Vec<(i64, i64)> = day
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Session(session) => Some((session.start, session.end)),
            Segment::Gap(_) => None,
        })
        .collect();
    let gaps: Vec<(i64, i64, i64)> = day
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Gap(gap) => Some((gap.start, gap.end, gap.minutes)),
            Segment::Session(_) => None,
        })
        .collect();
    let live_range = match &day.live {
        Some(LiveView::OpenGap { since, minutes, .. }) if *minutes >= 0 => {
            Some((*since, *since + *minutes))
        }
        _ => None,
    };
    let mut empty = Vec::new();
    let mut stale = Vec::new();
    for row in rows {
        if row.kind != GapRowKind::Empty {
            continue;
        }
        let Some(pin) = row.minutes.map(i64::from) else {
            continue;
        };
        let has_children = row.children_end > row.line_index + 1;
        let stale_row = |reason| StaleEmpty {
            at: pin,
            line: row.line,
            reason,
            has_children,
        };
        if row.duplicate_pin {
            stale.push(stale_row(StaleEmptyReason::Duplicate));
            continue;
        }
        if sessions
            .iter()
            .any(|(start, end)| *start <= pin && pin < *end)
        {
            stale.push(stale_row(StaleEmptyReason::Covered));
            continue;
        }
        if let Some((start, end)) = live_range
            && start <= pin
            && pin < end
        {
            stale.push(stale_row(StaleEmptyReason::Open));
            continue;
        }
        match gaps
            .iter()
            .find(|(start, end, _)| *start <= pin && pin < *end)
        {
            None => stale.push(stale_row(StaleEmptyReason::Outside)),
            Some((start, end, minutes)) => {
                let gap_noted = rows.iter().any(|other| {
                    other.kind == GapRowKind::Note
                        && other.minutes.is_some_and(|other_pin| {
                            i64::from(other_pin) >= *start
                                && i64::from(other_pin) < *end
                        })
                });
                if gap_noted {
                    stale.push(stale_row(StaleEmptyReason::Noted));
                } else if *minutes < threshold {
                    stale.push(stale_row(StaleEmptyReason::Short));
                } else {
                    empty.push(EmptyBullet {
                        at: pin,
                        line: row.line,
                        start: *start,
                        end: *end,
                        minutes: *minutes,
                        has_children,
                    });
                }
            }
        }
    }
    (empty, stale)
}

#[derive(Debug, Clone)]
struct Pending {
    at: i64,
    text: String,
    line: usize,
}

fn assign_slices(
    gap_start: i64,
    gap_end: i64,
    notes: &mut [Pending],
) -> Vec<AttachedNote> {
    notes.sort_by(|left, right| {
        left.at.cmp(&right.at).then(left.line.cmp(&right.line))
    });
    let mut unique = Vec::new();
    for (index, _) in notes.iter().enumerate() {
        if index == 0 || notes[index].at != notes[index - 1].at {
            unique.push(index);
        }
    }
    let mut out = Vec::with_capacity(notes.len());
    for (order, &index) in unique.iter().enumerate() {
        let start = if order == 0 {
            gap_start
        } else {
            notes[index].at
        };
        let end = unique
            .get(order + 1)
            .map(|&next| notes[next].at)
            .unwrap_or(gap_end);
        let note = &notes[index];
        out.push(AttachedNote {
            at: note.at,
            text: note.text.clone(),
            line: note.line,
            start,
            end,
            minutes: (end - start).max(0),
        });
        let mut follow = index + 1;
        while follow < notes.len() && notes[follow].at == note.at {
            let dup = &notes[follow];
            out.push(AttachedNote {
                at: dup.at,
                text: dup.text.clone(),
                line: dup.line,
                start: dup.at,
                end: dup.at,
                minutes: 0,
            });
            follow += 1;
        }
    }
    out
}

fn now_minutes(day: &DaySpan) -> Option<i64> {
    match &day.live {
        Some(LiveView::Running { since, minutes, .. })
        | Some(LiveView::OpenGap { since, minutes, .. }) => {
            Some(*since + *minutes)
        }
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::day_span::adapter::adapt_contents;
    use crate::native::day_span::compute::{compute, DaySpanPolicy};
    use crate::native::gap_notes::parse::{parse_all_sections, parse_section};
    use chrono::NaiveDate;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 1).expect("date")
    }

    fn span(note: &str, is_today: bool, now: i64) -> DaySpan {
        let rows = adapt_contents(note);
        let policy = if is_today {
            DaySpanPolicy::today(date(), now, None)
        } else {
            DaySpanPolicy::past(date())
        };
        compute(&rows, &policy)
    }

    fn rows(note: &str) -> Vec<GapNoteRow> {
        let lines: Vec<&str> = note.lines().collect();
        parse_all_sections(&lines)
            .into_iter()
            .flat_map(|section| section.rows)
            .collect()
    }

    fn joined(note: &str, is_today: bool, now: i64) -> Join {
        let day = span(note, is_today, now);
        let lines: Vec<&str> = note.lines().collect();
        join_sections(&day, &parse_all_sections(&lines), 15)
    }

    #[test]
    fn pin_in_settled_gap_attaches_and_first_note_takes_the_head() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**1000-1030**) — B\n",
            "## Gaps\n",
            "- **0845** coffee\n",
            "- **0930** email\n",
        );
        let join = joined(note, false, 0);
        let notes = join.notes_for_gap(8 * 60 + 30, 10 * 60);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].at, 8 * 60 + 45);
        assert_eq!(notes[0].start, 8 * 60 + 30);
        assert_eq!(notes[0].end, 9 * 60 + 30);
        assert_eq!(notes[0].minutes, 60);
        assert_eq!(notes[1].at, 9 * 60 + 30);
        assert_eq!(notes[1].start, 9 * 60 + 30);
        assert_eq!(notes[1].end, 10 * 60);
        assert_eq!(notes[1].minutes, 30);
        assert_eq!(join.noted, 1);
        assert_eq!(join.noted_minutes, 90);
    }

    #[test]
    fn pin_at_session_start_is_covered_and_pin_at_end_attaches() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**0900-0930**) — B\n",
            "## Gaps\n",
            "- **0800** covered\n",
            "- **0830** attached\n",
        );
        let join = joined(note, false, 0);
        assert_eq!(join.covered.len(), 1);
        assert_eq!(join.covered[0].at, 8 * 60);
        assert_eq!(join.covered[0].session_start, 8 * 60);
        let notes = join.notes_for_gap(8 * 60 + 30, 9 * 60);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].at, 8 * 60 + 30);
    }

    #[test]
    fn fill_that_splits_a_gap_leaves_the_note_on_its_piece() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**0830-0900**) — FILL\n",
            "- [x] (**1000-1030**) — B\n",
            "## Gaps\n",
            "- **0915** leftover\n",
        );
        let join = joined(note, false, 0);
        assert!(join.notes_for_gap(8 * 60 + 30, 10 * 60).is_empty());
        let notes = join.notes_for_gap(9 * 60, 10 * 60);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].at, 9 * 60 + 15);
        assert_eq!(notes[0].start, 9 * 60);
        assert_eq!(notes[0].end, 10 * 60);
    }

    #[test]
    fn deleted_session_merges_noted_gaps_and_both_pins_partition() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**1000-1030**) — C\n",
            "## Gaps\n",
            "- **0845** first\n",
            "- **0945** second\n",
        );
        let join = joined(note, false, 0);
        let notes = join.notes_for_gap(8 * 60 + 30, 10 * 60);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].start, 8 * 60 + 30);
        assert_eq!(notes[0].end, 9 * 60 + 45);
        assert_eq!(notes[1].start, 9 * 60 + 45);
        assert_eq!(notes[1].end, 10 * 60);
    }

    #[test]
    fn covering_edit_keeps_the_note_covered() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-1000**) — LONG\n",
            "## Gaps\n",
            "- **0845** coffee\n",
        );
        let join = joined(note, false, 0);
        assert_eq!(join.covered.len(), 1);
        assert_eq!(join.covered[0].at, 8 * 60 + 45);
        assert!(join.attached.is_empty());
    }

    #[test]
    fn unbracketed_open_tail_on_a_past_day_is_after_span() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "## Gaps\n",
            "- **0900** evening\n",
        );
        let join = joined(note, false, 0);
        assert_eq!(join.outside.len(), 1);
        assert_eq!(join.outside[0].reason, OutsideReason::AfterSpan);
        assert!(join.live.is_empty());
    }

    #[test]
    fn today_open_gap_attaches_and_future_pins_stay_outside() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "## Gaps\n",
            "- **0845** open\n",
            "- **1200** later\n",
        );
        let join = joined(note, true, 10 * 60);
        assert_eq!(join.live.len(), 1);
        assert_eq!(join.live[0].at, 8 * 60 + 45);
        assert_eq!(join.live[0].start, 8 * 60 + 30);
        assert_eq!(join.live[0].end, 10 * 60);
        assert_eq!(join.outside.len(), 1);
        assert_eq!(join.outside[0].reason, OutsideReason::Future);
        assert_eq!(join.noted, 1);
    }

    #[test]
    fn before_span_and_no_span_reasons() {
        let with_span = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**0900-0930**) — B\n",
            "## Gaps\n",
            "- **0700** early\n",
        );
        let join = joined(with_span, false, 0);
        assert_eq!(join.outside[0].reason, OutsideReason::BeforeSpan);

        let empty = "## Gaps\n- **0845** coffee\n";
        let join = joined(empty, false, 0);
        assert_eq!(join.outside[0].reason, OutsideReason::NoSpan);
    }

    #[test]
    fn duplicate_pin_keeps_zero_minutes_on_the_later_row() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**1000-1030**) — B\n",
            "## Gaps\n",
            "- **0845** coffee\n",
            "- **0845** tea\n",
        );
        let join = joined(note, false, 0);
        let notes = join.notes_for_gap(8 * 60 + 30, 10 * 60);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].minutes, 90);
        assert_eq!(notes[1].minutes, 0);
        assert_eq!(notes[1].text, "tea");
        assert!(join
            .warnings
            .iter()
            .any(|warning| warning.code == "duplicate_pin"));
    }

    #[test]
    fn noteworthy_counts_threshold_gaps_and_smaller_noted_gaps() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0810**) — A\n",
            "- [x] (**0815-0830**) — B\n",
            "- [x] (**1000-1030**) — C\n",
            "## Gaps\n",
            "- **0812** tiny\n",
        );
        let day = span(note, false, 0);
        let join = join(&day, &rows(note), 15);
        // 5-minute sliver with a note is noteworthy; 90-minute gap is too.
        assert_eq!(join.noteworthy, 2);
        assert_eq!(join.noted, 1);
        assert_eq!(join.noted_minutes, 5);
    }

    #[test]
    fn duplicate_section_is_warned_and_rows_still_join() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**1000-1030**) — B\n",
            "## Gaps\n",
            "- **0845** coffee\n",
            "## Gaps\n",
            "- **0930** extra\n",
        );
        let join = joined(note, false, 0);
        assert!(join
            .warnings
            .iter()
            .any(|warning| warning.code == "duplicate_section"));
        assert_eq!(join.notes_for_gap(8 * 60 + 30, 10 * 60).len(), 2);
    }

    #[test]
    fn parse_section_none_means_no_join() {
        let note = "## Pomodoros\n- [x] (**0800-0830**) — A\n";
        let lines: Vec<&str> = note.lines().collect();
        assert!(parse_section(&lines).is_none());
    }

    #[test]
    fn empty_bullets_leave_every_authored_field_unchanged() {
        let bare = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**0900-0930**) — B\n",
            "- [x] (**1000-1030**) — C\n",
            "## Gaps\n",
            "- **0845** coffee\n",
        );
        let bulleted = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**0900-0930**) — B\n",
            "- [x] (**1000-1030**) — C\n",
            "## Gaps\n",
            "- **0845** coffee\n",
            "- **0850**\n",
            "- **0945**\n",
        );
        let plain = joined(bare, false, 0);
        let with_bullets = joined(bulleted, false, 0);
        assert_eq!(with_bullets.attached, plain.attached);
        assert_eq!(with_bullets.live, plain.live);
        assert_eq!(with_bullets.covered, plain.covered);
        assert_eq!(with_bullets.outside, plain.outside);
        assert_eq!(with_bullets.warnings, plain.warnings);
        assert_eq!(with_bullets.noted, plain.noted);
        assert_eq!(with_bullets.noteworthy, plain.noteworthy);
        assert_eq!(with_bullets.noted_minutes, plain.noted_minutes);
        // The 08:50 bullet is stale (noted) and 09:45 needs a note.
        assert_eq!(with_bullets.empty.len(), 1);
        assert_eq!(with_bullets.empty[0].at, 9 * 60 + 45);
        assert_eq!(with_bullets.empty[0].start, 9 * 60 + 30);
        assert_eq!(with_bullets.empty[0].end, 10 * 60);
        assert_eq!(with_bullets.stale_empty.len(), 1);
        assert_eq!(with_bullets.stale_empty[0].reason, StaleEmptyReason::Noted);
    }

    #[test]
    fn empty_at_fourteen_minutes_is_short_at_fifteen_needs_note() {
        let note = concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0830**) — A\n",
            "- [x] (**0844-0915**) — B\n",
            "- [x] (**0930-1000**) — C\n",
            "## Gaps\n",
            "- **0832**\n",
            "- **0920**\n",
        );
        let join = joined(note, false, 0);
        assert_eq!(join.empty.len(), 1);
        assert_eq!(join.empty[0].at, 9 * 60 + 20);
        assert_eq!(join.stale_empty.len(), 1);
        assert_eq!(join.stale_empty[0].at, 8 * 60 + 32);
        assert_eq!(join.stale_empty[0].reason, StaleEmptyReason::Short);
        assert_eq!(join.noted, 0);
        assert_eq!(join.noteworthy, 1);
    }
}
