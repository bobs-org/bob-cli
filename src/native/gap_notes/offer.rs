//! Pure Gap Note offer engine.
//!
//! After a gesture's write lands, bob builds at most one offer from the
//! rows that gesture touched, against the post-write ledger at the exact
//! current minute. Offers exist for today only. The contract lives in
//! `docs/gap-notes.md`.

use chrono::NaiveDate;
use serde::Serialize;

use super::join::{self, Join};
use super::parse::GapNoteRow;
use crate::native::day_span::adapter::{RowClock, SpanRow};
use crate::native::day_span::compute::{compute, DaySpanPolicy};
use crate::native::day_span::interval;
use crate::native::day_span::stretch::{
    fill_stretches, start_token, stretch_role, uncovered_stretches, StretchMap,
    StretchRole, UncoveredStretch,
};

/// Ledger effect that can produce a Gap Note offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gesture {
    /// A start (`=`, `=name`, a link start, an Obsidian start snippet).
    Started,
    /// An unplaced `x=` tail record with no `~` placement.
    TailRecorded,
    /// A close (`x`, `Nx`, Obsidian Ctrl+Enter).
    Closed,
}

/// Neighbour session bead drawn on the note card. Clients render this
/// as-is and never recompute interval math.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OfferBead {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
    pub(crate) start: String,
    pub(crate) end: String,
    pub(crate) clock: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hue: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) running: bool,
}

/// Precomputed copy for the note card and the dim capture hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OfferDisplay {
    pub(crate) kicker: String,
    pub(crate) prompt: String,
    pub(crate) hint: String,
}

/// At most one offer, keyed by the stretch's start so a reset start or a
/// start after a prompted late close never asks twice on the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GapNoteOffer {
    pub(crate) key: String,
    pub(crate) date: String,
    pub(crate) pin: String,
    pub(crate) start: String,
    pub(crate) end: String,
    pub(crate) open: bool,
    pub(crate) minutes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) fill: Option<String>,
    pub(crate) before: Option<OfferBead>,
    pub(crate) after: Option<OfferBead>,
    pub(crate) display: OfferDisplay,
}

/// Infer the Obsidian protocol gesture from the row at `line`.
///
/// An open row that has started counts as [`Gesture::Started`]. A closed
/// row whose end is before `now` and is the day's latest occupied end
/// counts as [`Gesture::Closed`]. Anything else is silent.
pub(crate) fn infer_gesture(
    rows: &[SpanRow],
    line: usize,
    now: i64,
) -> Option<Gesture> {
    let row = rows.iter().find(|row| row.line == line)?;
    if row.malformed || row.canceled || row.start == row.end {
        return None;
    }
    if row.open {
        return (row.start <= now).then_some(Gesture::Started);
    }
    if row.end >= now {
        return None;
    }
    let latest_end = rows
        .iter()
        .filter(|candidate| {
            !candidate.malformed
                && !candidate.canceled
                && candidate.start != candidate.end
        })
        .map(|candidate| occupied_end(candidate, now))
        .max()?;
    (row.end == latest_end).then_some(Gesture::Closed)
}

/// Build at most one offer from the rows `touched` by a landed gesture.
///
/// `threshold` is already resolved (`off` is a caller skip). Head stretches
/// never offer. A candidate needs at least `threshold` minutes and no
/// attached note. Of the survivors, the latest end wins.
pub(crate) fn offer(
    rows: &[SpanRow],
    notes: &[GapNoteRow],
    date: NaiveDate,
    now: i64,
    threshold: i64,
    touched: &[(usize, Gesture)],
) -> Option<GapNoteOffer> {
    if threshold <= 0 || touched.is_empty() {
        return None;
    }
    let now = now.clamp(0, 1440);
    let map = uncovered_stretches(rows, now);
    if !map.has_timed {
        return None;
    }
    let day = compute(rows, &DaySpanPolicy::today(date, now, None));
    let notes_join = join::join(&day, notes, threshold);
    let mut candidates: Vec<UncoveredStretch> = Vec::new();

    for (line, gesture) in touched {
        if *gesture != Gesture::Started {
            continue;
        }
        let Some(row) = row_at(rows, *line) else {
            continue;
        };
        if let Some(stretch) = stretch_ending_at(&map, row.start) {
            push_candidate(&mut candidates, stretch);
        }
    }

    let earliest_tail = touched
        .iter()
        .filter(|(_, gesture)| *gesture == Gesture::TailRecorded)
        .filter_map(|(line, _)| row_at(rows, *line).map(|row| row.start))
        .min();
    if let Some(start) = earliest_tail
        && let Some(stretch) = stretch_ending_at(&map, start)
    {
        push_candidate(&mut candidates, stretch);
    }

    for (line, gesture) in touched {
        if *gesture != Gesture::Closed {
            continue;
        }
        let Some(row) = row_at(rows, *line) else {
            continue;
        };
        if row.end >= now {
            continue;
        }
        if let Some(stretch) = stretch_starting_at(&map, row.end)
            && stretch_role(&map, stretch) == StretchRole::OpenTail
        {
            push_candidate(&mut candidates, stretch);
        }
    }

    let fills = fill_stretches(&map);
    candidates
        .into_iter()
        .filter(|stretch| stretch.end - stretch.start >= threshold)
        .filter(|stretch| !has_attached_note(&notes_join, stretch, &map))
        .max_by_key(|stretch| stretch.end)
        .map(|stretch| build_offer(rows, &map, &fills, date, now, &stretch))
}

fn row_at(rows: &[SpanRow], line: usize) -> Option<&SpanRow> {
    rows.iter().find(|row| row.line == line)
}

fn occupied_end(row: &SpanRow, now: i64) -> i64 {
    if row.open && row.start <= now {
        now
    } else {
        row.end.min(1440)
    }
}

fn stretch_ending_at(map: &StretchMap, end: i64) -> Option<&UncoveredStretch> {
    map.stretches.iter().find(|stretch| stretch.end == end)
}

fn stretch_starting_at(
    map: &StretchMap,
    start: i64,
) -> Option<&UncoveredStretch> {
    map.stretches.iter().find(|stretch| stretch.start == start)
}

fn push_candidate(
    candidates: &mut Vec<UncoveredStretch>,
    stretch: &UncoveredStretch,
) {
    if stretch.start <= 0 {
        return;
    }
    if candidates.iter().any(|seen| seen == stretch) {
        return;
    }
    candidates.push(stretch.clone());
}

fn has_attached_note(
    notes: &Join,
    stretch: &UncoveredStretch,
    map: &StretchMap,
) -> bool {
    if !notes.notes_for_gap(stretch.start, stretch.end).is_empty() {
        return true;
    }
    stretch_role(map, stretch) == StretchRole::OpenTail
        && !notes.live.is_empty()
}

fn build_offer(
    rows: &[SpanRow],
    map: &StretchMap,
    fills: &[crate::native::day_span::stretch::FillStretch],
    date: NaiveDate,
    now: i64,
    stretch: &UncoveredStretch,
) -> GapNoteOffer {
    let before = neighbour_before(rows, map, stretch, now);
    let after = neighbour_after(rows, stretch, now);
    let open =
        stretch_role(map, stretch) == StretchRole::OpenTail && after.is_none();
    let minutes = stretch.end - stretch.start;
    let pin = interval::format_hhmm(stretch.start);
    let date_text = date.format("%Y-%m-%d").to_string();
    let start = format_colon(stretch.start);
    let end = format_colon(stretch.end);
    let duration = format_duration(minutes);
    let fill = fills
        .iter()
        .find(|fill| fill.start == stretch.start && fill.end == stretch.end)
        .map(|fill| start_token(fill.start));
    let (kicker, hint) = if open {
        (
            format!("OPEN GAP · since {start} · {duration}"),
            format!(
                "◦ open gap since {start} · {duration} · note it: bob gaps note -- <what filled it>"
            ),
        )
    } else {
        (
            format!("GAP · {start}–{end} · {duration}"),
            format!(
                "◦ gap {start}–{end} · {duration} · note it: bob gaps note -- <what filled it>"
            ),
        )
    };
    GapNoteOffer {
        key: format!("{date_text}@{pin}"),
        date: date_text,
        pin,
        start,
        end,
        open,
        minutes,
        fill,
        before,
        after,
        display: OfferDisplay {
            kicker,
            prompt: "What filled it?".to_string(),
            hint,
        },
    }
}

fn neighbour_before(
    rows: &[SpanRow],
    map: &StretchMap,
    stretch: &UncoveredStretch,
    now: i64,
) -> Option<OfferBead> {
    if let Some(session) = map
        .occupied
        .iter()
        .filter(|session| session.end == stretch.start)
        .max_by_key(|session| (session.start, session.line))
    {
        if let Some(row) = row_at(rows, session.line) {
            return Some(bead_from_row(row, now));
        }
        return Some(OfferBead {
            name: session.name.clone(),
            start: format_colon(session.start),
            end: format_colon(session.end),
            clock: "worked",
            hue: None,
            running: session.open,
        });
    }
    rows.iter()
        .filter(|row| {
            !row.malformed
                && !row.canceled
                && !row.open
                && row.end == stretch.start
        })
        .max_by_key(|row| (row.start, row.line))
        .map(|row| bead_from_row(row, now))
}

fn neighbour_after(
    rows: &[SpanRow],
    stretch: &UncoveredStretch,
    now: i64,
) -> Option<OfferBead> {
    rows.iter()
        .filter(|row| {
            !row.malformed && !row.canceled && row.start == stretch.end
        })
        .max_by_key(|row| (row.open, row.line))
        .map(|row| bead_from_row(row, now))
}

fn bead_from_row(row: &SpanRow, now: i64) -> OfferBead {
    let end = if row.open {
        now.max(row.start)
    } else {
        row.end.min(1440)
    };
    OfferBead {
        name: row.name.clone(),
        start: format_colon(row.start),
        end: format_colon(end),
        clock: match row.clock {
            RowClock::Worked => "worked",
            RowClock::OffClock => "off_clock",
        },
        hue: row.hue.clone(),
        running: row.open,
    }
}

pub(crate) fn format_colon(minutes: i64) -> String {
    let minutes = minutes.clamp(0, 1440);
    if minutes == 1440 {
        return "24:00".to_string();
    }
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn format_duration(minutes: i64) -> String {
    let minutes = minutes.max(0);
    let hours = minutes / 60;
    let rest = minutes % 60;
    if hours == 0 {
        format!("{rest}m")
    } else {
        format!("{hours}h {rest:02}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::day_span::adapter::adapt_contents;
    use crate::native::gap_notes::parse::parse_all_sections;

    const DATE: &str = "2026-12-01";

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()
    }

    fn pin(text: &str) -> i64 {
        let (hour, minute) = text.split_once(':').expect("HH:MM");
        hour.parse::<i64>().unwrap() * 60 + minute.parse::<i64>().unwrap()
    }

    fn rows_and_notes(note: &str) -> (Vec<SpanRow>, Vec<GapNoteRow>) {
        let lines: Vec<&str> = note.lines().collect();
        let notes = parse_all_sections(&lines)
            .into_iter()
            .flat_map(|section| section.rows)
            .collect();
        (adapt_contents(note), notes)
    }

    fn run(
        note: &str,
        now: &str,
        threshold: i64,
        touched: &[(usize, Gesture)],
    ) -> Option<GapNoteOffer> {
        let (rows, notes) = rows_and_notes(note);
        offer(&rows, &notes, date(), pin(now), threshold, touched)
    }

    #[test]
    fn start_offers_the_settled_back_gap_and_not_the_head() {
        let note = "## Pomodoros\n\
- [x] (**0800-0830** [t:: 30m]) — MEET\n\
- [ ] (**1000-1025** [t:: 25m]) — BUILD\n";
        let offer = run(note, "10:00", 15, &[(3, Gesture::Started)]).unwrap();
        assert_eq!(offer.key, "2026-12-01@0830");
        assert_eq!(offer.pin, "0830");
        assert_eq!(offer.start, "08:30");
        assert_eq!(offer.end, "10:00");
        assert!(!offer.open);
        assert_eq!(offer.minutes, 90);
        assert_eq!(offer.fill.as_deref(), Some("x=~0830"));
        assert_eq!(
            offer.before.as_ref().unwrap().name.as_deref(),
            Some("MEET")
        );
        assert_eq!(
            offer.after.as_ref().unwrap().name.as_deref(),
            Some("BUILD")
        );
        assert!(offer.after.as_ref().unwrap().running);
        assert_eq!(offer.display.kicker, "GAP · 08:30–10:00 · 1h 30m");
        assert_eq!(offer.display.prompt, "What filled it?");

        let first = "## Pomodoros\n- [ ] (**0800-0825** [t:: 25m]) — BUILD\n";
        assert!(run(first, "08:00", 15, &[(2, Gesture::Started)]).is_none());
    }

    #[test]
    fn threshold_edge_is_fifteen_minutes() {
        let fourteen = "## Pomodoros\n\
- [x] (**0800-0830** [t:: 30m]) — MEET\n\
- [ ] (**0844-0909** [t:: 25m]) — BUILD\n";
        assert!(run(fourteen, "08:44", 15, &[(3, Gesture::Started)]).is_none());
        let fifteen = "## Pomodoros\n\
- [x] (**0800-0830** [t:: 30m]) — MEET\n\
- [ ] (**0845-0910** [t:: 25m]) — BUILD\n";
        let offer =
            run(fifteen, "08:45", 15, &[(3, Gesture::Started)]).unwrap();
        assert_eq!(offer.minutes, 15);
        assert_eq!(offer.key, "2026-12-01@0830");
    }

    #[test]
    fn already_noted_back_gap_is_silent() {
        let note = "## Pomodoros\n\
- [x] (**0800-0830** [t:: 30m]) — MEET\n\
- [ ] (**1000-1025** [t:: 25m]) — BUILD\n\
## Gaps\n\
- **0845** lunch\n";
        assert!(run(note, "10:00", 15, &[(3, Gesture::Started)]).is_none());
    }

    #[test]
    fn late_close_offers_the_open_tail_and_on_time_close_is_silent() {
        let late = "## Pomodoros\n- [x] (**0800-0830** [t:: 30m]) — MEET\n";
        let offer = run(late, "09:00", 15, &[(2, Gesture::Closed)]).unwrap();
        assert_eq!(offer.key, "2026-12-01@0830");
        assert!(offer.open);
        assert_eq!(offer.minutes, 30);
        assert!(offer.after.is_none());
        assert_eq!(offer.display.kicker, "OPEN GAP · since 08:30 · 30m");

        let on_time = "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n";
        assert!(run(on_time, "09:00", 15, &[(2, Gesture::Closed)]).is_none());
    }

    #[test]
    fn tail_recorded_uses_the_stack_earliest_start() {
        let note = "## Pomodoros\n\
- [x] (**0800-0830** [t:: 30m]) — MEET\n\
- [x] (**1200-1230** [t:: 30m]) — BUILD\n\
- [x] (**1230-1300** [t:: 30m]) — FIX\n";
        let offer = run(
            note,
            "13:00",
            15,
            &[(3, Gesture::TailRecorded), (4, Gesture::TailRecorded)],
        )
        .unwrap();
        assert_eq!(offer.key, "2026-12-01@0830");
        assert_eq!(offer.end, "12:00");
        assert!(!offer.open);
        assert_eq!(
            offer.after.as_ref().unwrap().name.as_deref(),
            Some("BUILD")
        );
    }

    #[test]
    fn latest_end_wins_and_empty_touched_is_silent() {
        let note = "## Pomodoros\n\
- [x] (**0800-0830** [t:: 30m]) — MEET\n\
- [x] (**0900-1100** [t:: 120m]) — BUILD\n\
- [x] (**1120-1130** [t:: 10m]) — FIX\n";
        let offer = run(
            note,
            "12:00",
            15,
            &[(3, Gesture::Started), (4, Gesture::Closed)],
        )
        .unwrap();
        assert_eq!(offer.start, "11:30");
        assert_eq!(offer.end, "12:00");
        assert!(offer.open);
        assert!(run(note, "12:00", 15, &[]).is_none());
    }

    #[test]
    fn infer_started_and_latest_closed_only() {
        let note = "## Pomodoros\n\
- [x] (**0800-0830** [t:: 30m]) — MEET\n\
- [ ] (**1000-1025** [t:: 25m]) — BUILD\n";
        let rows = adapt_contents(note);
        assert_eq!(
            infer_gesture(&rows, 3, pin("10:00")),
            Some(Gesture::Started)
        );
        assert_eq!(infer_gesture(&rows, 2, pin("10:00")), None);

        let closed = "## Pomodoros\n\
- [x] (**0800-0830** [t:: 30m]) — MEET\n\
- [x] (**0900-0930** [t:: 30m]) — BUILD\n";
        let rows = adapt_contents(closed);
        assert_eq!(
            infer_gesture(&rows, 3, pin("10:00")),
            Some(Gesture::Closed)
        );
        assert_eq!(infer_gesture(&rows, 2, pin("10:00")), None);
        assert_eq!(infer_gesture(&rows, 3, pin("09:30")), None);
    }

    #[test]
    fn start_after_a_late_close_reuses_the_same_key() {
        let closed = "## Pomodoros\n- [x] (**0800-1000** [t:: 120m]) — MEET\n";
        let close = run(closed, "12:00", 15, &[(2, Gesture::Closed)]).unwrap();
        let started = "## Pomodoros\n\
- [x] (**0800-1000** [t:: 120m]) — MEET\n\
- [ ] (**1200-1225** [t:: 25m]) — BUILD\n";
        let start =
            run(started, "12:00", 15, &[(3, Gesture::Started)]).unwrap();
        assert_eq!(close.key, start.key);
        assert_eq!(close.key, format!("{DATE}@1000"));
        assert!(close.open);
        assert!(!start.open);
    }
}
