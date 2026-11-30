//! Uncovered clock-pin stretches for today's ledger.
//!
//! Clock pins resolve against every maximal uncovered interval from midnight
//! to the exact current minute, including the gap immediately before a
//! running row. Legacy numbered catalog gaps stay in [`super::catalog`].

use super::adapter::SpanRow;
use super::compute::{subtract_gaps, union_intervals};
use super::interval::format_hhmm;

/// One maximal uncovered interval `[start, end)` in minutes from midnight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UncoveredStretch {
    pub(crate) start: i64,
    pub(crate) end: i64,
}

/// One occupying session after eligibility, clipping, and overnight clamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OccupiedSession {
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) name: Option<String>,
    pub(crate) line: usize,
    pub(crate) open: bool,
}

/// Occupancy and uncovered stretches for one clock-pin resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StretchMap {
    pub(crate) now: i64,
    pub(crate) stretches: Vec<UncoveredStretch>,
    pub(crate) occupied: Vec<OccupiedSession>,
    pub(crate) has_timed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClockEdge {
    Start,
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClockPinError {
    NoTimedRows,
    AtOrBeyondHorizon {
        pin: i64,
        now: i64,
    },
    Occupied {
        pin: i64,
        session: OccupiedSession,
        before: Option<UncoveredStretch>,
        after: Option<UncoveredStretch>,
    },
    NoStretch {
        pin: i64,
        edge: ClockEdge,
        stretches: Vec<UncoveredStretch>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClockPin {
    pub(crate) at: i64,
    pub(crate) edge: ClockEdge,
    pub(crate) stretch: UncoveredStretch,
}

/// Build uncovered stretches from engine rows at the exact current minute.
pub(crate) fn uncovered_stretches(rows: &[SpanRow], now: i64) -> StretchMap {
    let now = now.clamp(0, 1440);
    let mut occupied = Vec::new();
    let mut intervals = Vec::new();
    for row in rows {
        if row.canceled || row.malformed || row.start == row.end {
            continue;
        }
        if row.start >= now {
            continue;
        }
        let start = row.start.max(0);
        let end = if row.open {
            now
        } else {
            row.end.min(1440).min(now)
        };
        if end <= start {
            continue;
        }
        occupied.push(OccupiedSession {
            start,
            end,
            name: row.name.clone(),
            line: row.line,
            open: row.open,
        });
        intervals.push((start, end));
    }
    let has_timed = !occupied.is_empty();
    let merged = union_intervals(&mut intervals);
    let stretches = if has_timed {
        subtract_gaps(0, now, &merged)
            .into_iter()
            .filter(|(start, end)| *end > *start)
            .map(|(start, end)| UncoveredStretch { start, end })
            .collect()
    } else {
        Vec::new()
    };
    StretchMap {
        now,
        stretches,
        occupied,
        has_timed,
    }
}

/// Resolve a four-digit clock pin against uncovered stretches.
pub(crate) fn resolve_clock_pin(
    map: &StretchMap,
    pin: i64,
    edge: ClockEdge,
) -> Result<ClockPin, ClockPinError> {
    if pin >= map.now {
        return Err(ClockPinError::AtOrBeyondHorizon { pin, now: map.now });
    }
    if !map.has_timed {
        return Err(ClockPinError::NoTimedRows);
    }
    if let Some(session) = occupying_session(&map.occupied, pin, edge) {
        let before = map
            .stretches
            .iter()
            .rev()
            .find(|stretch| stretch.end <= session.start)
            .cloned();
        let after = map
            .stretches
            .iter()
            .find(|stretch| stretch.start >= session.end)
            .cloned();
        return Err(ClockPinError::Occupied {
            pin,
            session,
            before,
            after,
        });
    }
    let stretch = map.stretches.iter().find(|stretch| match edge {
        ClockEdge::Start => pin >= stretch.start && pin < stretch.end,
        ClockEdge::End => pin > stretch.start && pin <= stretch.end,
    });
    match stretch {
        Some(stretch) => Ok(ClockPin {
            at: pin,
            edge,
            stretch: stretch.clone(),
        }),
        None => Err(ClockPinError::NoStretch {
            pin,
            edge,
            stretches: map.stretches.clone(),
        }),
    }
}

/// Where an uncovered stretch sits on today's timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StretchRole {
    /// Before the first timed row. Never offered as an automatic fill.
    Head,
    /// Between occupied intervals, including just before a running row.
    Internal,
    /// The open gap that ends at the exact current minute.
    OpenTail,
}

/// Internal stretches shorter than this are slivers, not fills. Matches the
/// day-span engine's gap rank threshold.
pub(crate) const MIN_FILL_GAP_MINUTES: i64 = 5;

/// One executable whole-stretch fill. Its start pin (`x=~HHMM` at `start`)
/// resolves through [`resolve_clock_pin`] to exactly this stretch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FillStretch {
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) role: StretchRole,
    /// The latest session ending exactly where this stretch starts.
    pub(crate) after: Option<OccupiedSession>,
    /// True when the far-edge end pin (`x=~HHMM+` at `end`) also resolves to
    /// this stretch. The open tail ends at now, so its end pin never does.
    pub(crate) end_pin: bool,
}

impl FillStretch {
    pub(crate) fn minutes(&self) -> i64 {
        self.end - self.start
    }
}

/// Classify one stretch from `map`. A stretch starting at midnight has no
/// session before it; one ending at the exact current minute is open.
pub(crate) fn stretch_role(
    map: &StretchMap,
    stretch: &UncoveredStretch,
) -> StretchRole {
    if stretch.start <= 0 {
        StretchRole::Head
    } else if stretch.end >= map.now {
        StretchRole::OpenTail
    } else {
        StretchRole::Internal
    }
}

/// Every executable whole-stretch fill, in chronological order.
///
/// Completion and fill tokens share this one list so a suggested clock is
/// always a clock `x=` can fill. Head stretches are never suggested,
/// internal stretches need [`MIN_FILL_GAP_MINUTES`], and the open tail needs
/// only a positive length. Every entry is proven through
/// [`resolve_clock_pin`] rather than assumed.
pub(crate) fn fill_stretches(map: &StretchMap) -> Vec<FillStretch> {
    map.stretches
        .iter()
        .filter_map(|stretch| {
            let role = stretch_role(map, stretch);
            let minutes = stretch.end - stretch.start;
            let eligible = match role {
                StretchRole::Head => false,
                StretchRole::Internal => minutes >= MIN_FILL_GAP_MINUTES,
                StretchRole::OpenTail => minutes > 0,
            };
            if !eligible {
                return None;
            }
            let resolves_here = |pin: i64, edge: ClockEdge| {
                resolve_clock_pin(map, pin, edge)
                    .is_ok_and(|clock| clock.stretch == *stretch)
            };
            if !resolves_here(stretch.start, ClockEdge::Start) {
                return None;
            }
            let after = map
                .occupied
                .iter()
                .filter(|session| session.end == stretch.start)
                .max_by_key(|session| (session.start, session.line))
                .cloned();
            Some(FillStretch {
                start: stretch.start,
                end: stretch.end,
                role,
                after,
                end_pin: resolves_here(stretch.end, ClockEdge::End),
            })
        })
        .collect()
}

fn occupying_session(
    occupied: &[OccupiedSession],
    pin: i64,
    edge: ClockEdge,
) -> Option<OccupiedSession> {
    occupied
        .iter()
        .filter(|session| match edge {
            ClockEdge::Start => pin >= session.start && pin < session.end,
            ClockEdge::End => pin > session.start && pin < session.end,
        })
        .max_by_key(|session| (session.start, session.line))
        .cloned()
}

/// Start-edge fill token `x=~HHMM`.
pub(crate) fn start_token(minutes: i64) -> String {
    format!("x=~{}", format_hhmm(minutes))
}

/// End-edge fill token `x=~HHMM+`.
pub(crate) fn end_token(minutes: i64) -> String {
    format!("x=~{}+", format_hhmm(minutes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::day_span::adapter::{RowClock, SpanRow};

    fn timed(
        line: usize,
        start: i64,
        end: i64,
        open: bool,
        name: &str,
    ) -> SpanRow {
        SpanRow::timed(
            line,
            start,
            end,
            open,
            RowClock::Worked,
            Some(name.to_string()),
        )
    }

    fn example_rows() -> Vec<SpanRow> {
        vec![
            timed(2, 7 * 60 + 30, 8 * 60, false, "PLAN"),
            timed(3, 8 * 60 + 30, 9 * 60, false, "BUILD"),
        ]
    }

    const NOW_0913: i64 = 9 * 60 + 13;

    #[test]
    fn fill_tokens_use_compact_hhmm() {
        assert_eq!(start_token(8 * 60), "x=~0800");
        assert_eq!(end_token(8 * 60 + 30), "x=~0830+");
    }

    #[test]
    fn example_day_has_head_gap_and_open_tail() {
        let map = uncovered_stretches(&example_rows(), NOW_0913);
        assert_eq!(
            map.stretches,
            vec![
                UncoveredStretch {
                    start: 0,
                    end: 7 * 60 + 30
                },
                UncoveredStretch {
                    start: 8 * 60,
                    end: 8 * 60 + 30
                },
                UncoveredStretch {
                    start: 9 * 60,
                    end: NOW_0913
                },
            ]
        );
    }

    #[test]
    fn start_pin_in_gap_and_end_pin_at_next_session_start() {
        let map = uncovered_stretches(&example_rows(), NOW_0913);
        let start = resolve_clock_pin(&map, 8 * 60, ClockEdge::Start).unwrap();
        assert_eq!(start.stretch.start, 8 * 60);
        assert_eq!(start.stretch.end, 8 * 60 + 30);
        let end = resolve_clock_pin(&map, 8 * 60 + 30, ClockEdge::End).unwrap();
        assert_eq!(end.stretch.start, 8 * 60);
        assert_eq!(end.stretch.end, 8 * 60 + 30);
    }

    #[test]
    fn start_pin_at_session_start_is_occupied() {
        let map = uncovered_stretches(&example_rows(), NOW_0913);
        let err =
            resolve_clock_pin(&map, 8 * 60 + 30, ClockEdge::Start).unwrap_err();
        match err {
            ClockPinError::Occupied {
                session,
                before,
                after,
                ..
            } => {
                assert_eq!(session.name.as_deref(), Some("BUILD"));
                assert_eq!(before.unwrap().start, 8 * 60);
                assert_eq!(after.unwrap().start, 9 * 60);
            }
            other => panic!("expected occupied, got {other:?}"),
        }
    }

    #[test]
    fn midnight_start_and_horizon_and_no_stretch_end_at_gap_start() {
        let map = uncovered_stretches(&example_rows(), NOW_0913);
        let head = resolve_clock_pin(&map, 0, ClockEdge::Start).unwrap();
        assert_eq!(head.stretch.end, 7 * 60 + 30);
        assert!(matches!(
            resolve_clock_pin(&map, NOW_0913, ClockEdge::Start),
            Err(ClockPinError::AtOrBeyondHorizon { pin, now })
                if pin == NOW_0913 && now == NOW_0913
        ));
        assert!(matches!(
            resolve_clock_pin(&map, 23 * 60 + 59, ClockEdge::Start),
            Err(ClockPinError::AtOrBeyondHorizon { .. })
        ));
        assert!(matches!(
            resolve_clock_pin(&map, 8 * 60, ClockEdge::End),
            Err(ClockPinError::NoStretch { .. })
        ));
    }

    #[test]
    fn no_timed_rows_refuses_without_inventing_a_day_stretch() {
        let map = uncovered_stretches(&[], NOW_0913);
        assert!(!map.has_timed);
        assert!(map.stretches.is_empty());
        assert!(matches!(
            resolve_clock_pin(&map, 8 * 60, ClockEdge::Start),
            Err(ClockPinError::NoTimedRows)
        ));
    }

    #[test]
    fn running_row_occupies_until_now_and_leaves_the_preceding_gap() {
        let mut rows = example_rows();
        rows.push(timed(4, 9 * 60 + 5, 9 * 60 + 30, true, "WORK"));
        let map = uncovered_stretches(&rows, NOW_0913);
        assert_eq!(
            map.stretches.last(),
            Some(&UncoveredStretch {
                start: 9 * 60,
                end: 9 * 60 + 5
            })
        );
        let pin = resolve_clock_pin(&map, 9 * 60, ClockEdge::Start).unwrap();
        assert_eq!(pin.stretch.end, 9 * 60 + 5);
        assert!(matches!(
            resolve_clock_pin(&map, 9 * 60 + 6, ClockEdge::Start),
            Err(ClockPinError::Occupied { session, .. })
                if session.name.as_deref() == Some("WORK")
        ));
    }

    #[test]
    fn canceled_and_malformed_rows_do_not_occupy() {
        let mut canceled = timed(2, 8 * 60, 8 * 60 + 30, false, "SKIP");
        canceled.canceled = true;
        let rows = vec![
            canceled,
            SpanRow::malformed(3),
            timed(4, 8 * 60 + 30, 9 * 60, false, "BUILD"),
        ];
        let map = uncovered_stretches(&rows, NOW_0913);
        let pin = resolve_clock_pin(&map, 8 * 60, ClockEdge::Start).unwrap();
        assert_eq!(pin.stretch.end, 8 * 60 + 30);
    }

    #[test]
    fn overlapping_closed_rows_union_and_overnight_clamps_to_now() {
        let rows = vec![
            timed(2, 8 * 60, 9 * 60, false, "A"),
            timed(3, 8 * 60 + 30, 9 * 60 + 30, false, "B"),
        ];
        let map = uncovered_stretches(&rows, NOW_0913);
        assert!(map
            .stretches
            .iter()
            .all(|stretch| stretch.start == 0 || stretch.start >= 9 * 60 + 30));
        let overnight = vec![timed(2, 22 * 60, 25 * 60, false, "LATE")];
        let evening = uncovered_stretches(&overnight, 23 * 60 + 30);
        assert_eq!(
            evening.occupied[0].end,
            23 * 60 + 30,
            "overnight closed clips to now"
        );
        let morning = uncovered_stretches(&overnight, NOW_0913);
        assert!(
            !morning.has_timed,
            "an evening overnight row does not occupy the morning"
        );
    }

    #[test]
    fn fill_stretches_skip_the_head_and_prove_both_edges() {
        let map = uncovered_stretches(&example_rows(), NOW_0913);
        let fills = fill_stretches(&map);
        let shape: Vec<(i64, i64, StretchRole, bool)> = fills
            .iter()
            .map(|fill| (fill.start, fill.end, fill.role, fill.end_pin))
            .collect();
        assert_eq!(
            shape,
            vec![
                (8 * 60, 8 * 60 + 30, StretchRole::Internal, true),
                (9 * 60, NOW_0913, StretchRole::OpenTail, false),
            ],
            "head 0000-0730 is never suggested; the open tail ends at now"
        );
        assert_eq!(
            fills[0].after.as_ref().unwrap().name.as_deref(),
            Some("PLAN")
        );
        assert_eq!(
            fills[1].after.as_ref().unwrap().name.as_deref(),
            Some("BUILD")
        );
        assert_eq!(fills[1].minutes(), 13);
        for fill in &fills {
            let pin =
                resolve_clock_pin(&map, fill.start, ClockEdge::Start).unwrap();
            assert_eq!(
                (pin.stretch.start, pin.stretch.end),
                (fill.start, fill.end)
            );
        }
    }

    #[test]
    fn fill_stretches_keep_the_gap_before_a_running_row() {
        let mut rows = example_rows();
        rows.push(timed(4, 9 * 60 + 5, 9 * 60 + 30, true, "WORK"));
        let map = uncovered_stretches(&rows, NOW_0913);
        let fills = fill_stretches(&map);
        let last = fills.last().unwrap();
        assert_eq!((last.start, last.end), (9 * 60, 9 * 60 + 5));
        assert_eq!(last.role, StretchRole::Internal);
        assert!(last.end_pin, "x=~0905+ ends at the running wall");
    }

    #[test]
    fn fill_stretches_drop_internal_slivers_but_keep_a_short_open_tail() {
        let rows = vec![
            timed(2, 8 * 60, 8 * 60 + 30, false, "A"),
            timed(3, 8 * 60 + 33, 9 * 60 + 10, false, "B"),
        ];
        let map = uncovered_stretches(&rows, NOW_0913);
        let fills = fill_stretches(&map);
        assert_eq!(fills.len(), 1, "{fills:?}");
        assert_eq!((fills[0].start, fills[0].end), (9 * 60 + 10, NOW_0913));
        assert_eq!(fills[0].role, StretchRole::OpenTail);
        assert!(fill_stretches(&uncovered_stretches(&[], NOW_0913)).is_empty());
    }

    #[test]
    fn multiple_running_rows_union_until_now() {
        let rows = vec![
            timed(2, 8 * 60, 8 * 60 + 25, true, "ONE"),
            timed(3, 9 * 60, 9 * 60 + 25, true, "TWO"),
        ];
        let map = uncovered_stretches(&rows, NOW_0913);
        assert_eq!(
            map.stretches,
            vec![UncoveredStretch {
                start: 0,
                end: 8 * 60
            }]
        );
        assert!(matches!(
            resolve_clock_pin(&map, 8 * 60 + 10, ClockEdge::Start),
            Err(ClockPinError::Occupied { .. })
        ));
    }
}
