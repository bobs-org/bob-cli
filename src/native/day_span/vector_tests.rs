//! Conformance vectors, metamorphic identities, and timeline parity.
//!
//! Vectors are hand-calculated in `tests/fixtures/day_span/vectors.json`
//! and loaded here with `include_str!`. Metamorphic checks prove the
//! union identities; the parity test proves the legacy catalog matches
//! `Timeline` gap segments through the last closed end.

use chrono::NaiveDate;
use serde::Deserialize;
use std::collections::BTreeMap;

use super::adapter::{RowClock, SpanRow};
use super::compute::{compute, DaySpanPolicy, LiveView, Segment};
use super::interval::parse_interval;

const VECTORS: &str =
    include_str!("../../../tests/fixtures/day_span/vectors.json");

#[derive(Debug, Deserialize)]
struct VectorFile {
    version: u32,
    cases: Vec<VectorCase>,
}

#[derive(Debug, Deserialize)]
struct VectorCase {
    name: String,
    date: String,
    is_today: bool,
    now: i64,
    rows: Vec<VectorRow>,
    expected: VectorExpected,
}

#[derive(Debug, Deserialize)]
struct VectorRow {
    line: usize,
    start: Option<String>,
    end: Option<String>,
    open: Option<bool>,
    canceled: Option<bool>,
    malformed: Option<bool>,
    clock: Option<String>,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VectorExpected {
    state: String,
    quality: String,
    span: Option<VectorSpan>,
    tracked: VectorTracked,
    gaps: VectorGaps,
    coverage_bp: Option<u32>,
    warnings: Vec<VectorWarning>,
    live: Option<VectorLive>,
    #[serde(default)]
    gap_details: Vec<VectorGapDetail>,
}

#[derive(Debug, Deserialize)]
struct VectorSpan {
    start: String,
    end: String,
    minutes: i64,
}

#[derive(Debug, Deserialize)]
struct VectorTracked {
    minutes: i64,
    worked: i64,
    off_clock: i64,
    overlap: i64,
}

#[derive(Debug, Deserialize)]
struct VectorGaps {
    minutes: i64,
    count: usize,
    numbered: usize,
}

#[derive(Debug, Deserialize)]
struct VectorWarning {
    code: String,
    line: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct VectorLive {
    kind: String,
    since: String,
    minutes: i64,
    line: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct VectorGapDetail {
    start: String,
    end: String,
    minutes: i64,
    rank: Option<u32>,
    labelled: bool,
    segment: Option<String>,
}

fn hhmm_to_minutes(text: &str) -> i64 {
    if text == "24:00" {
        return 1440;
    }
    let (hour, minute) = if let Some((hour, minute)) = text.split_once(':') {
        (
            hour.parse::<i64>().expect("vector hour"),
            minute.parse::<i64>().expect("vector minute"),
        )
    } else {
        (
            text[..2].parse::<i64>().expect("vector hour"),
            text[2..].parse::<i64>().expect("vector minute"),
        )
    };
    hour * 60 + minute
}

fn vector_row_to_span(row: &VectorRow) -> SpanRow {
    if row.malformed.unwrap_or(false) || row.start.is_none() {
        // Malformed rows and placeholder-only inputs surface as warnings,
        // never as silent empty days.
        if row.start.is_none() && row.malformed != Some(true) {
            // A row with no range that is not marked malformed would be a
            // placeholder in the adapter; compute never sees placeholders.
            // Represent it as malformed so vectors stay explicit.
            return SpanRow::malformed(row.line);
        }
        return SpanRow::malformed(row.line);
    }
    let start_text = row.start.as_deref().expect("vector start");
    let end_text = row.end.as_deref().expect("vector end");
    let (mut start, mut end) =
        parse_interval(&format!("{start_text}-{end_text}"))
            .expect("vector range parses");
    // `parse_interval` already applies the overnight wrap.
    let _ = (&mut start, &mut end);
    let clock = match row.clock.as_deref().unwrap_or("worked") {
        "off_clock" => RowClock::OffClock,
        _ => RowClock::Worked,
    };
    let mut span = SpanRow::timed(
        row.line,
        start,
        end,
        row.open.unwrap_or(false),
        clock,
        row.name.clone(),
    );
    span.canceled = row.canceled.unwrap_or(false);
    span
}

fn load_vectors() -> VectorFile {
    let file: VectorFile =
        serde_json::from_str(VECTORS).expect("vectors.json parses");
    assert_eq!(file.version, 1, "vector schema version");
    file
}

#[test]
fn vectors_match_hand_calculated_expectations() {
    let file = load_vectors();
    assert!(!file.cases.is_empty(), "vectors are not empty");
    for case in &file.cases {
        let date = NaiveDate::parse_from_str(&case.date, "%Y-%m-%d")
            .expect("vector date parses");
        let policy = DaySpanPolicy {
            date,
            is_today: case.is_today,
            now_minutes: case.now,
            as_of: None,
        };
        let rows: Vec<SpanRow> =
            case.rows.iter().map(vector_row_to_span).collect();
        let span = compute(&rows, &policy);
        assert_eq!(
            span.state.as_str(),
            case.expected.state,
            "state for {}",
            case.name
        );
        assert_eq!(
            span.quality.as_str(),
            case.expected.quality,
            "quality for {}",
            case.name
        );
        match &case.expected.span {
            Some(expected) => {
                let actual = span.span.as_ref().expect("span exists");
                assert_eq!(
                    actual.start,
                    hhmm_to_minutes(&expected.start),
                    "span start for {}",
                    case.name
                );
                assert_eq!(
                    actual.end,
                    hhmm_to_minutes(&expected.end),
                    "span end for {}",
                    case.name
                );
                assert_eq!(
                    actual.minutes, expected.minutes,
                    "span minutes for {}",
                    case.name
                );
            }
            None => {
                assert!(span.span.is_none(), "span is null for {}", case.name);
            }
        }
        assert_eq!(
            span.tracked.minutes, case.expected.tracked.minutes,
            "tracked for {}",
            case.name
        );
        assert_eq!(
            span.tracked.worked, case.expected.tracked.worked,
            "worked for {}",
            case.name
        );
        assert_eq!(
            span.tracked.off_clock, case.expected.tracked.off_clock,
            "off_clock for {}",
            case.name
        );
        assert_eq!(
            span.tracked.overlap, case.expected.tracked.overlap,
            "overlap for {}",
            case.name
        );
        assert_eq!(
            span.gaps_minutes, case.expected.gaps.minutes,
            "gaps minutes for {}",
            case.name
        );
        assert_eq!(
            span.gaps_count, case.expected.gaps.count,
            "gaps count for {}",
            case.name
        );
        assert_eq!(
            span.gaps_numbered, case.expected.gaps.numbered,
            "gaps numbered for {}",
            case.name
        );
        assert_eq!(
            span.coverage_bp, case.expected.coverage_bp,
            "coverage_bp for {}",
            case.name
        );
        let mut actual_warnings: Vec<(String, Option<usize>)> = span
            .warnings
            .iter()
            .map(|warning| (warning.code.as_str().to_string(), warning.line))
            .collect();
        actual_warnings.sort();
        let mut expected_warnings: Vec<(String, Option<usize>)> = case
            .expected
            .warnings
            .iter()
            .map(|warning| (warning.code.clone(), warning.line))
            .collect();
        expected_warnings.sort();
        assert_eq!(
            actual_warnings, expected_warnings,
            "warnings for {}",
            case.name
        );
        match &case.expected.live {
            Some(expected) => {
                let actual = span.live.as_ref().expect("live exists");
                match (actual, expected.kind.as_str()) {
                    (
                        LiveView::Running {
                            since,
                            minutes,
                            line,
                        },
                        "running",
                    ) => {
                        assert_eq!(
                            *since,
                            hhmm_to_minutes(&expected.since),
                            "live since for {}",
                            case.name
                        );
                        assert_eq!(
                            *minutes, expected.minutes,
                            "live minutes for {}",
                            case.name
                        );
                        assert_eq!(
                            Some(*line),
                            expected.line,
                            "live line for {}",
                            case.name
                        );
                    }
                    (LiveView::OpenGap { since, minutes }, "open_gap") => {
                        assert_eq!(
                            *since,
                            hhmm_to_minutes(&expected.since),
                            "live since for {}",
                            case.name
                        );
                        assert_eq!(
                            *minutes, expected.minutes,
                            "live minutes for {}",
                            case.name
                        );
                    }
                    _ => panic!("live kind mismatch for {}", case.name),
                }
            }
            None => {
                assert!(
                    span.live.is_none(),
                    "live is absent for {}",
                    case.name
                );
            }
        }
        let mut actual_gaps: Vec<(
            i64,
            i64,
            i64,
            Option<u32>,
            bool,
            Option<String>,
        )> = Vec::new();
        for segment in &span.segments {
            if let Segment::Gap(gap) = segment {
                actual_gaps.push((
                    gap.start,
                    gap.end,
                    gap.minutes,
                    gap.rank,
                    gap.labelled,
                    gap.segment.clone(),
                ));
            }
        }
        actual_gaps.sort();
        let mut expected_gaps: Vec<(
            i64,
            i64,
            i64,
            Option<u32>,
            bool,
            Option<String>,
        )> = case
            .expected
            .gap_details
            .iter()
            .map(|gap| {
                (
                    hhmm_to_minutes(&gap.start),
                    hhmm_to_minutes(&gap.end),
                    gap.minutes,
                    gap.rank,
                    gap.labelled,
                    gap.segment.clone(),
                )
            })
            .collect();
        expected_gaps.sort();
        assert_eq!(actual_gaps, expected_gaps, "gap details for {}", case.name);
        // Union identity: settled totals never go negative and always sum.
        assert!(
            span.tracked.minutes >= 0 && span.gaps_minutes >= 0,
            "nonnegative totals for {}",
            case.name
        );
        if let Some(span_info) = span.span {
            assert_eq!(
                span.tracked.minutes + span.gaps_minutes,
                span_info.minutes,
                "tracked + gaps = span for {}",
                case.name
            );
        }
    }
}

#[test]
fn geometric_totals_are_invariant_to_permutation_duplication_and_split() {
    use super::compute::DaySpanPolicy;
    let date = NaiveDate::from_ymd_opt(2026, 11, 28).expect("fixture date");
    let policy = DaySpanPolicy::past(date);
    let base = [
        SpanRow::timed(
            2,
            450,
            480,
            false,
            RowClock::Worked,
            Some("PLAN".to_string()),
        ),
        SpanRow::timed(
            3,
            510,
            540,
            false,
            RowClock::Worked,
            Some("BUILD".to_string()),
        ),
    ];
    let base_span = compute(&base, &policy);
    // Permutation.
    let permuted = [base[1].clone(), base[0].clone()];
    let permuted_span = compute(&permuted, &policy);
    assert_eq!(base_span.tracked.minutes, permuted_span.tracked.minutes);
    assert_eq!(base_span.gaps_minutes, permuted_span.gaps_minutes);
    assert_eq!(base_span.coverage_bp, permuted_span.coverage_bp);
    // Duplication does not change geometric totals. Overlap diagnostics are
    // explicitly not invariant: the duplicate adds covered-twice minutes.
    let mut duplicated = base.to_vec();
    duplicated.push(base[0].clone());
    let duplicated_span = compute(&duplicated, &policy);
    assert_eq!(base_span.tracked.minutes, duplicated_span.tracked.minutes);
    assert_eq!(base_span.gaps_minutes, duplicated_span.gaps_minutes);
    // Splitting one session into adjacent pieces does not change totals.
    let split = [
        SpanRow::timed(
            2,
            450,
            465,
            false,
            RowClock::Worked,
            Some("PLAN".to_string()),
        ),
        SpanRow::timed(
            3,
            465,
            480,
            false,
            RowClock::Worked,
            Some("PLAN".to_string()),
        ),
        SpanRow::timed(
            4,
            510,
            540,
            false,
            RowClock::Worked,
            Some("BUILD".to_string()),
        ),
    ];
    let split_span = compute(&split, &policy);
    assert_eq!(base_span.tracked.minutes, split_span.tracked.minutes);
    assert_eq!(base_span.gaps_minutes, split_span.gaps_minutes);
    assert_eq!(base_span.coverage_bp, split_span.coverage_bp);
}

#[test]
fn engine_catalog_matches_timeline_gaps_through_last_closed_end() {
    use super::catalog::legacy_catalog;
    use crate::native::capture::pomodoro_timeline::Timeline;

    let pinned_now = 553;
    let rounded_t = 555;
    let cases = [
        (
            "ordinary",
            "## Pomodoros\n- [x] (0730-0800) — PLAN\n- [x] (0830-0900) — BUILD\n- [ ] () — CHORE\n",
        ),
        (
            "overlap",
            "## Pomodoros\n- [x] (0800-0830) — A\n- [x] (0810-0840) — B\n",
        ),
        (
            "sliver",
            "## Pomodoros\n- [x] (0800-0825) — A\n- [x] (0827-0900) — B\n",
        ),
        (
            "stale_wall",
            "## Pomodoros\n- [ ] (0700-0800) — OLD\n- [x] (0800-0830) — BUILD\n",
        ),
        (
            "running_wall",
            "## Pomodoros\n- [x] (0830-0900) — BUILD\n- [ ] (0905-0925) — WORK\n",
        ),
        (
            "future_around_t",
            "## Pomodoros\n- [x] (0830-0900) — BUILD\n- [ ] (0915-0930) — FUTURE\n",
        ),
        (
            "tied_ends",
            "## Pomodoros\n- [x] (0800-0830) — A\n- [x] (0810-0830) — B\n",
        ),
        (
            "midnight",
            "## Pomodoros\n- [x] (2330-0000) — LATE\n",
        ),
    ];
    for (name, contents) in cases {
        let timeline = Timeline::build(contents, pinned_now, rounded_t);
        let scan = crate::native::capture_pomodoros::scan(contents);
        let rows = super::adapter::adapt_scan(contents, &scan);
        // The engine catalog shares the timeline's window (first start
        // through the last closed end, open-wall cutoff `t`).
        let catalog = legacy_catalog(&rows, rounded_t);
        let mut catalog_gaps: BTreeMap<(i64, i64), (u32, String)> =
            BTreeMap::new();
        for entry in &catalog {
            if entry.kind == super::catalog::CatalogKind::Gap {
                catalog_gaps.insert(
                    (entry.start, entry.end),
                    (entry.index, entry.label()),
                );
            }
        }
        let last_closed_end = timeline
            .numbered
            .iter()
            .filter(|segment| {
                segment.kind
                    == crate::native::capture::pomodoro_timeline::SegmentKind::Pomodoro
            })
            .map(|segment| segment.end)
            .max();
        for segment in timeline.numbered.iter().filter(|segment| {
            segment.kind
                == crate::native::capture::pomodoro_timeline::SegmentKind::Gap
        }) {
            // Gaps past the last closed end belong to the reporting
            // envelope only; the parity holds through the closed end.
            if let Some(last) = last_closed_end
                && segment.end > last
            {
                continue;
            }
            let (index, label) = catalog_gaps
                .get(&(segment.start, segment.end))
                .unwrap_or_else(|| {
                    panic!(
                        "catalog covers timeline gap {name} {}-{}",
                        segment.start, segment.end
                    )
                });
            assert_eq!(
                Some(*index),
                segment.index,
                "catalog index matches timeline for {name}"
            );
            assert_eq!(
                *label,
                segment.label(),
                "catalog label matches timeline for {name}"
            );
        }
    }

    // The plan's pinned example keeps `~2 gap 0800-0830`.
    let example = "## Pomodoros\n- [x] (0730-0800) — PLAN\n- [x] (0830-0900) — BUILD\n- [ ] () — CHORE\n- [ ] () — READ\n";
    let day = Timeline::build(example, pinned_now, rounded_t);
    assert_eq!(
        day.numbered
            .iter()
            .map(|segment| segment.label())
            .collect::<Vec<_>>(),
        [
            "~1 BUILD 0830-0900",
            "~2 gap 0800-0830",
            "~3 PLAN 0730-0800",
        ]
    );
}
