//! Scan adapter from ledger entries to engine rows.
//!
//! The adapter preserves source line, name, and range information for
//! capture. It classifies clocks with the existing `session_clock`
//! (bare historical spans stay off-clock) and surfaces entries with
//! neither a valid range nor a real placeholder as malformed rows.

use crate::native::capture::{line_spans, session_clock, SessionClock};
use crate::native::capture_pomodoros::{PomodoroScan, PomodoroState};

use super::interval::parse_interval;

/// Which clock a timed row belongs to for geometry.
///
/// Credit amounts are ignored for geometry; only the clock matters.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
pub(crate) enum RowClock {
    Worked,
    OffClock,
}

/// One timed input row for [`super::compute::compute`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SpanRow {
    /// One-based source line.
    pub(crate) line: usize,
    /// Raw start minutes (overnight wrap already applied).
    pub(crate) start: i64,
    /// Raw end minutes (planned end for open rows).
    pub(crate) end: i64,
    /// True for open (running or future) timed rows.
    pub(crate) open: bool,
    /// True for synthetic canceled inputs; always ignored by compute.
    pub(crate) canceled: bool,
    /// True when the scan entry had neither a valid range nor a placeholder.
    pub(crate) malformed: bool,
    pub(crate) clock: RowClock,
    pub(crate) name: Option<String>,
    /// Already-resolved presentation metadata; never resolved here.
    pub(crate) hue: Option<String>,
    pub(crate) root: Option<String>,
    pub(crate) session_type: Option<String>,
}

impl SpanRow {
    pub(crate) fn timed(
        line: usize,
        start: i64,
        end: i64,
        open: bool,
        clock: RowClock,
        name: Option<String>,
    ) -> Self {
        Self {
            line,
            start,
            end,
            open,
            canceled: false,
            malformed: false,
            clock,
            name,
            hue: None,
            root: None,
            session_type: None,
        }
    }

    pub(crate) fn malformed(line: usize) -> Self {
        Self {
            line,
            start: 0,
            end: 0,
            open: false,
            canceled: false,
            malformed: true,
            clock: RowClock::Worked,
            name: None,
            hue: None,
            root: None,
            session_type: None,
        }
    }
}

fn row_clock_for_line(line_text: &str) -> RowClock {
    match session_clock(line_text) {
        SessionClock::Worked { .. } => RowClock::Worked,
        SessionClock::OffClock { .. } => RowClock::OffClock,
        SessionClock::Placeholder => RowClock::Worked,
    }
}

/// Adapt note contents plus an existing scan into engine rows.
pub(crate) fn adapt_scan(contents: &str, scan: &PomodoroScan) -> Vec<SpanRow> {
    let spans = line_spans(contents);
    let line_texts: Vec<&str> = spans.iter().map(|span| span.text).collect();
    let mut rows = Vec::new();
    for entry in &scan.entries {
        if entry.placeholder {
            continue;
        }
        let Some(range_text) = entry.time_range.as_deref() else {
            rows.push(SpanRow::malformed(entry.line));
            continue;
        };
        let Some((start, end)) = parse_interval(range_text) else {
            rows.push(SpanRow::malformed(entry.line));
            continue;
        };
        if start == end {
            continue;
        }
        let line_text = entry
            .line
            .checked_sub(1)
            .and_then(|index| line_texts.get(index).copied())
            .unwrap_or("");
        rows.push(SpanRow::timed(
            entry.line,
            start,
            end,
            entry.state == PomodoroState::Open,
            row_clock_for_line(line_text),
            entry.name.clone(),
        ));
    }
    rows
}

/// Convenience entry point for callers without an existing scan.
pub(crate) fn adapt_contents(contents: &str) -> Vec<SpanRow> {
    let scan = crate::native::capture_pomodoros::scan(contents);
    adapt_scan(contents, &scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan_and_adapt(contents: &str) -> Vec<SpanRow> {
        let scan = crate::native::capture_pomodoros::scan(contents);
        adapt_scan(contents, &scan)
    }

    #[test]
    fn excludes_placeholders_and_zero_length_without_warnings() {
        let contents = "## Pomodoros\n\
- [ ] () — CHORE\n\
- [x] (0800-0800) — ZERO\n\
- [x] (0800-0830) — BUILD\n";
        let rows = scan_and_adapt(contents);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].start, rows[0].end), (480, 510));
        assert!(!rows[0].malformed);
    }

    #[test]
    fn malformed_entries_are_surfaced_not_silent() {
        let contents =
            "## Pomodoros\n- [x] — PLAN\n- [x] (0800-0830) — BUILD\n";
        let rows = scan_and_adapt(contents);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|row| row.malformed));
    }

    #[test]
    fn bare_spans_stay_off_clock() {
        let contents = "## Pomodoros\n- [x] (0800-0830) — LEGACY\n";
        let rows = scan_and_adapt(contents);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].clock, RowClock::OffClock);
    }

    #[test]
    fn scan_once_entry_point_matches_scan_plus_adapt() {
        let contents = "## Pomodoros\n\
- [x] (0800-0830) — BUILD\n\
- [ ] () — CHORE\n";
        let scan = crate::native::capture_pomodoros::scan(contents);
        let via_scan = adapt_scan(contents, &scan);
        let via_once = adapt_contents(contents);
        assert_eq!(via_once, via_scan);
        assert_eq!(via_once.len(), 1);
    }
}
