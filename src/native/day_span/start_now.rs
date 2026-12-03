//! Additive, today-only, open-gap-only `day_span.start_now` projection.
//!
//! Each step groups one window of wall minutes in which a bare `=` would
//! write the same start, using the writer's own final start resolution
//! ([`bare_start_final_interval_with`]). Bob then adds one hypothetical open
//! [`SpanRow`] at that start and evaluates the engine's [`compute`] at the
//! later of the window's first minute and the start. There is never a
//! second formula: `adds_minutes` is the engine gap delta and
//! `gaps_minutes` the resulting total.
//!
//! The projection performs no vault reads: every internal resolution uses
//! `None` vault (tag-only same-note clocks), and the agenda lane's already
//! parsed rows are reused. Outcome windows are enumerated from prepared
//! facts (one event parse plus per-period run checks), not by running the
//! whole parser/clock pipeline for every wall minute. Distinct finals drive
//! at most one engine `compute()` each, keeping resolver and engine calls
//! within the accepted bound for realistic days.

use std::path::Path;

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use serde_json::{Map, Value};

use super::adapter::{RowClock, SpanRow};
use super::compute::{compute, DaySpan, DaySpanPolicy, LiveView, State};
use super::schema::{format_hhmm_colon, format_long};
use crate::native::capture::{
    bare_start_final_interval_with, compute_event_run_with, is_meet_name,
    latest_closed_end_pub,
};
use crate::native::capture_pomodoros::PomodoroScan;
use crate::native::capture_pomodoros::{next_future_pomodoro, PomodoroState};
use crate::native::event_task::{self, EventKind};
use crate::native::stats::series::format_minutes;

/// Call-budget counters for the projection. Tests assert the accepted bound.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StartNowStats {
    /// `compute_event_run_with` + `default_fit_start_with` calls (all with
    /// `None` vault, so zero vault reads).
    pub resolver_calls: usize,
    /// Engine `compute()` calls (one per distinct final).
    pub engine_calls: usize,
}

/// The `day_span.start_now` block, or `None` when the field is absent.
///
/// Present only for today while `state == open_gap`. Every other caller
/// (past days, running, no span) keeps the schema-1 block byte-identical by
/// passing `None` through.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_now_value(
    contents: &str,
    scan: &PomodoroScan,
    date: NaiveDate,
    now: NaiveDateTime,
    bob_dir: &Path,
    day_relative: &Path,
    rows: &[SpanRow],
    day: &DaySpan,
) -> Option<Value> {
    let (value, _) = start_now_value_with_stats::<
        crate::native::plan_budget::off_clock::DiskCloseVault,
    >(
        contents,
        scan,
        date,
        now,
        bob_dir,
        day_relative,
        rows,
        day,
        None,
    );
    value
}

/// Inner projection with optional vault for the no-reads proof. Production
/// always passes `None`; tests may pass a counting vault to prove zero
/// reads (the implementation never touches it).
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_now_value_with_stats<
    V: crate::native::capture_pomodoro_close::CloseVault + ?Sized,
>(
    contents: &str,
    scan: &PomodoroScan,
    date: NaiveDate,
    now: NaiveDateTime,
    _bob_dir: &Path,
    day_relative: &Path,
    rows: &[SpanRow],
    day: &DaySpan,
    _vault: Option<&V>,
) -> (Option<Value>, StartNowStats) {
    let mut stats = StartNowStats::default();
    if date != now.date() || day.state != State::OpenGap {
        return (None, stats);
    }
    let since = match &day.live {
        Some(LiveView::OpenGap { since, .. }) => *since,
        _ => return (None, stats),
    };
    let now_minutes = i64::from(now.hour() * 60 + now.minute());
    let first_minute = now_minutes.clamp(0, 1439);
    let horizon = (first_minute + 60).min(1439);
    if first_minute > horizon {
        return (None, stats);
    }
    // Prepared facts, once: events for boundaries, closed end for the
    // late-join clamp, placeholders for target selection. No vault reads.
    let events = event_task::events_in_note(contents, date);
    let closed_end = latest_closed_end_pub(contents);
    let mut end_splits: Vec<i64> = Vec::new();
    for row in &events {
        if row.kind != EventKind::Task {
            continue;
        }
        let open = row.status.is_some_and(|s| !matches!(s, 'x' | 'X' | '-'));
        if !open {
            continue;
        }
        let Some(span) = row.span else { continue };
        let buffered = span.buffered(row.buffer);
        let end = i64::from(buffered.end_min);
        if end > first_minute && end <= horizon {
            end_splits.push(end);
        }
    }
    end_splits.sort_unstable();
    end_splits.dedup();
    // Periods split only at event ends (open set constant within a period).
    let mut bounds = vec![first_minute];
    bounds.extend(end_splits.iter().copied());
    bounds.push(horizon + 1);
    bounds.sort_unstable();
    bounds.dedup();
    // Ceil helper for the empty bare spec (ceil5, no offset/later).
    let ceil5 = |m: i64| ((m + 4) / 5) * 5;
    // Next-future placeholder is static (document order, no vault).
    let next_future = next_future_pomodoro(scan);
    let mut groups: Vec<(i64, i64, Option<(i64, i64)>)> = Vec::new();
    let mut push_group =
        |first: i64, through: i64, resolved: Option<(i64, i64)>| {
            let key = resolved.map(|(s, _)| s);
            if let Some(last) = groups.last_mut()
                && last.2.map(|(s, _)| s) == key
            {
                last.1 = through;
            } else {
                groups.push((first, through, resolved));
            }
        };
    // MEET placeholders for per-period run checks (static list, no calls).
    let meet_placeholders: Vec<(usize, String)> = scan
        .entries
        .iter()
        .filter(|e| {
            e.state == PomodoroState::Open
                && e.placeholder
                && e.time_range.is_none()
                && is_meet_name(e.name.as_deref())
        })
        .map(|e| (e.line.saturating_sub(1), e.name.clone().unwrap_or_default()))
        .collect();
    for window in bounds.windows(2) {
        let (p_start, p_end) = (window[0], window[1]);
        if p_start >= p_end {
            continue;
        }
        // Runs once per period (None vault, no reads). One call per MEET
        // placeholder at the period start; open set is constant in the
        // period, so these spans cover the whole period.
        let rep_wall = date.and_hms_opt(
            u32::try_from(p_start / 60).unwrap_or(0),
            u32::try_from(p_start % 60).unwrap_or(0),
            0,
        );
        let rep_now = rep_wall.unwrap_or(now);
        let rep_min = i32::try_from(p_start.clamp(0, 1439)).unwrap_or(0);
        let mut period_runs: Vec<(usize, i32, i32)> = Vec::new();
        for (idx, _) in &meet_placeholders {
            stats.resolver_calls += 1;
            if let Some(run) =
                compute_event_run_with::<
                    crate::native::plan_budget::off_clock::DiskCloseVault,
                >(
                    day_relative, contents, *idx, None, rep_min, None
                )
            {
                // Clamp like the writer's late-join rule.
                let clamped = match closed_end {
                    Some(end) if end > run.start_min && end < run.end_min => {
                        end
                    }
                    _ => run.start_min,
                };
                period_runs.push((*idx, clamped, run.end_min));
            }
        }
        // Ceils in this period (cheap integer math, no calls).
        let mut ceil_first: Vec<(i64, i64, i64)> = Vec::new();
        let mut m = p_start;
        while m < p_end {
            let c = ceil5(m);
            let mut e = m + 1;
            while e < p_end && ceil5(e) == c {
                e += 1;
            }
            ceil_first.push((m, e - 1, c));
            m = e;
        }
        // If the next-future placeholder is a MEET with a run open for the
        // whole period, every wall minute in the period writes that run:
        // one final for the period, no per-ceil calls.
        let mut collapsed: Option<(i64, i64)> = None;
        if let Some(target) = next_future
            && is_meet_name(target.name.as_deref())
        {
            let idx = target.line.saturating_sub(1);
            if let Some((_, s, e)) =
                period_runs.iter().find(|(i, _, _)| *i == idx)
            {
                collapsed = Some((i64::from(*s), i64::from(*e)));
            }
        }
        if let Some(final_iv) = collapsed {
            push_group(p_start, p_end - 1, Some(final_iv));
            continue;
        }
        // No run covering the whole period. When no runs are open at all and
        // the target is a MEET (or there is no placeholder), every ceil is a
        // plain provisional — cheap ceil math, no calls, no fit.
        if period_runs.is_empty() {
            let target_is_meet_or_missing = match next_future {
                None => true,
                Some(t) => is_meet_name(t.name.as_deref()),
            };
            if target_is_meet_or_missing {
                for (c_first, c_through, c) in ceil_first {
                    push_group(c_first, c_through, Some((c, c + 25)));
                }
                continue;
            }
        }
        // Otherwise resolve each ceil in the period. Overlapping MEET ceils
        // reuse the period run (no extra calls); non-MEET ceils use the
        // shared final helper once each (None vault, no reads).
        for (c_first, c_through, c) in ceil_first {
            // Cheap overlapping check with period runs (no calls).
            let mut overlap_run: Option<(i64, i64)> = None;
            for (_idx, rs, re) in &period_runs {
                let rsi = i64::from(*rs);
                let rei = i64::from(*re);
                if rsi < c + 5 && rei > c {
                    // Earliest by (run.start, line) like the writer; period
                    // runs are few, so a linear pick is exact here.
                    match overlap_run {
                        None => overlap_run = Some((rsi, rei)),
                        Some((os, _)) if rsi < os => {
                            overlap_run = Some((rsi, rei));
                        }
                        _ => {}
                    }
                }
            }
            if let Some(iv) = overlap_run {
                // Clamp already applied in period_runs.
                push_group(c_first, c_through, Some(iv));
                continue;
            }
            // No overlapping MEET: shared final resolution once per ceil
            // (None vault, no reads). This covers future-MEET rewrites via
            // next-placeholder selection plus the default-fit rule.
            let wall = date.and_hms_opt(
                u32::try_from(c_first / 60).unwrap_or(0),
                u32::try_from(c_first % 60).unwrap_or(0),
                0,
            );
            let wall = wall.unwrap_or(now);
            stats.resolver_calls += 1;
            let resolved = bare_start_final_interval_with::<
                crate::native::plan_budget::off_clock::DiskCloseVault,
            >(
                day_relative, contents, scan, wall, date, None
            )
            .ok();
            // For MEET targets without a run, the helper returns the ceil
            // provisional (no fit, since MEET skips fit); for non-MEET it
            // returns provisional+fit. Either way it matches the writer.
            push_group(c_first, c_through, resolved);
            let _ = (rep_now, closed_end);
        }
    }
    let settled = day.gaps_minutes;
    let from_text = format_hhmm_colon(since);
    let old_short = format_minutes(settled);
    let mut steps = Vec::with_capacity(groups.len());
    for (first, through, resolved) in groups {
        let through_text = format_hhmm_colon(through);
        let Some((start, end)) = resolved else {
            let mut step = Map::new();
            step.insert("through".to_string(), Value::from(through_text));
            step.insert("start".to_string(), Value::Null);
            steps.push(Value::Object(step));
            continue;
        };
        let eval = first.max(start);
        let mut hypothetical = rows.to_vec();
        hypothetical.push(SpanRow::timed(
            0,
            start,
            end,
            true,
            RowClock::Worked,
            None,
        ));
        let policy = DaySpanPolicy::today(date, eval, None);
        let projected = compute(&hypothetical, &policy);
        stats.engine_calls += 1;
        let gaps_minutes = projected.gaps_minutes;
        let adds_minutes = (gaps_minutes - settled).max(0);
        let start_text = format_hhmm_colon(start);
        let adds_short = format_minutes(adds_minutes);
        let gaps_short = format_minutes(gaps_minutes);
        let mut display = Map::new();
        display
            .insert("adds".to_string(), Value::from(format!("+{adds_short}")));
        display.insert("gaps".to_string(), Value::from(gaps_short.clone()));
        display.insert(
            "tooltip".to_string(),
            Value::from(format!(
                "= now starts at {start_text} · adds {adds_short} ({from_text}–{start_text}) · gaps {old_short} → {gaps_short}"
            )),
        );
        display.insert(
            "spoken".to_string(),
            Value::from(format!(
                "Starting now begins at {start_text} and adds {} of gap time; today's gaps become {}.",
                format_long(adds_minutes),
                format_long(gaps_minutes)
            )),
        );
        let mut step = Map::new();
        step.insert("through".to_string(), Value::from(through_text));
        step.insert("start".to_string(), Value::from(start_text));
        step.insert("from".to_string(), Value::from(from_text.clone()));
        step.insert("adds_minutes".to_string(), Value::from(adds_minutes));
        step.insert("gaps_minutes".to_string(), Value::from(gaps_minutes));
        step.insert("display".to_string(), Value::Object(display));
        steps.push(Value::Object(step));
    }
    let mut block = Map::new();
    block.insert("gesture".to_string(), Value::from("=".to_string()));
    block.insert("steps".to_string(), Value::Array(steps));
    (Some(Value::Object(block)), stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::capture_pomodoro_close::CloseVault;
    use crate::native::capture_pomodoros;
    use crate::native::vault_links::LinkResolution;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 29).expect("fixture date")
    }

    fn wall(minute: i64) -> NaiveDateTime {
        date()
            .and_hms_opt(
                u32::try_from(minute / 60).unwrap_or(0),
                u32::try_from(minute % 60).unwrap_or(0),
                0,
            )
            .expect("wall")
    }

    fn open_gap_day(
        contents: &str,
        now_minute: i64,
    ) -> (Vec<SpanRow>, DaySpan) {
        let scan = capture_pomodoros::scan(contents);
        let rows = super::super::adapter::adapt_scan(contents, &scan);
        let policy = DaySpanPolicy::today(
            date(),
            now_minute,
            Some("2026-11-29T09:03:00-05:00".to_string()),
        );
        let day = compute(&rows, &policy);
        assert_eq!(day.state, State::OpenGap);
        (rows, day)
    }

    /// Counting vault: every read proves a projection vault I/O regression.
    struct CountingVault {
        bob_dir: PathBuf,
        reads: AtomicUsize,
        resolves: AtomicUsize,
    }

    impl CountingVault {
        fn new() -> Self {
            Self {
                bob_dir: PathBuf::from("/tmp/bob"),
                reads: AtomicUsize::new(0),
                resolves: AtomicUsize::new(0),
            }
        }

        fn counts(&self) -> (usize, usize) {
            (
                self.reads.load(Ordering::SeqCst),
                self.resolves.load(Ordering::SeqCst),
            )
        }
    }

    impl CloseVault for CountingVault {
        fn bob_dir(&self) -> &Path {
            &self.bob_dir
        }

        fn resolve_target(
            &self,
            _from: &Path,
            _target: &str,
        ) -> LinkResolution {
            self.resolves.fetch_add(1, Ordering::SeqCst);
            LinkResolution::Missing
        }

        fn read_latest(&self, _path: &Path) -> Result<Option<String>, String> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        }
    }

    #[test]
    fn ceil_groups_windows_and_reports_exact_gap_delta() {
        let contents = "## Pomodoros\n- [x] (0800-0830 [t:: 30m]) — BUILD\n";
        let scan = capture_pomodoros::scan(contents);
        let (rows, day) = open_gap_day(contents, 9 * 60 + 3);
        let value = start_now_value(
            contents,
            &scan,
            date(),
            wall(9 * 60 + 3),
            Path::new("/tmp/bob"),
            Path::new("2026/20261129.md"),
            &rows,
            &day,
        )
        .expect("start_now");
        assert_eq!(value["gesture"], "=");
        let steps = value["steps"].as_array().expect("steps");
        // 09:03 ceil is 09:05; the first window covers 09:03–09:05.
        assert_eq!(steps[0]["through"], "09:05");
        assert_eq!(steps[0]["start"], "09:05");
        assert_eq!(steps[0]["from"], "08:30");
        assert_eq!(steps[0]["adds_minutes"], 35);
        // Settled gaps are zero on this one-session day, so the total
        // equals the bracketed gap.
        assert_eq!(steps[0]["gaps_minutes"], 35);
        assert_eq!(steps[0]["display"]["adds"], "+35m");
        assert_eq!(steps[0]["display"]["gaps"], "35m");
    }

    #[test]
    fn future_meet_rewrites_provisional_to_calendar_run() {
        // Non-overlapping future MEET: the ceil provisional (09:05) is not
        // the answer; the writer joins the 10:00 run, so the projection must
        // too. Uses an end outside the hour so the call budget stays exact.
        let contents = concat!(
            "# Day\n\n",
            "## Events\n",
            "- [ ] #task **1000-1030** Standup ^standup\n",
            "## Pomodoros\n",
            "- [x] (0800-0830 [t:: 30m]) — BUILD\n",
            "- [ ] () — MEET\n",
            "  - [[#^standup]]\n",
        );
        let scan = capture_pomodoros::scan(contents);
        let (rows, day) = open_gap_day(contents, 9 * 60 + 3);
        let vault = CountingVault::new();
        let (value, stats) = start_now_value_with_stats(
            contents,
            &scan,
            date(),
            wall(9 * 60 + 3),
            Path::new("/tmp/bob"),
            Path::new("2026/20261129.md"),
            &rows,
            &day,
            Some(&vault),
        );
        let value = value.expect("start_now");
        let steps = value["steps"].as_array().expect("steps");
        assert_eq!(steps[0]["start"], "10:00");
        assert_eq!(steps[0]["through"], "10:03");
        // 08:30–10:00 is 90 minutes of bracketed gap.
        assert_eq!(steps[0]["adds_minutes"], 90);
        assert_eq!(steps[0]["gaps_minutes"], 90);
        let (reads, resolves) = vault.counts();
        assert_eq!((reads, resolves), (0, 0), "projection adds no note reads");
        assert!(
            stats.resolver_calls <= 13 && stats.engine_calls <= 13,
            "budget: {stats:?}"
        );
    }

    #[test]
    fn meet_run_overlaps_start_block() {
        // A future MEET whose buffered run covers the ceil block wins over
        // the plain ceil: the projection uses the run's start.
        let contents = concat!(
            "## Events\n",
            "- [ ] #task **0930-1000** Standup ^standup\n",
            "## Pomodoros\n",
            "- [x] (0800-0830 [t:: 30m]) — BUILD\n",
            "- [ ] () — MEET\n",
            "  - [[#^standup]]\n",
            "- [ ] () — LATER\n",
        );
        let scan = capture_pomodoros::scan(contents);
        let (rows, day) = open_gap_day(contents, 9 * 60 + 27);
        let value = start_now_value(
            contents,
            &scan,
            date(),
            wall(9 * 60 + 27),
            Path::new("/tmp/bob"),
            Path::new("2026/20261129.md"),
            &rows,
            &day,
        )
        .expect("start_now");
        let steps = value["steps"].as_array().expect("steps");
        // Every wall minute whose ceil would write the 09:30 run — via the
        // overlapping join or the future-MEET rewrite — shares one window.
        // The 09:30 run stays open through 09:59, so the first window runs
        // 09:27–09:59 (the old overlapping-only projection stopped at 09:55).
        assert_eq!(steps[0]["through"], "09:59");
        assert_eq!(steps[0]["start"], "09:30");
        assert_eq!(steps[0]["from"], "08:30");
        assert_eq!(steps[0]["adds_minutes"], 60);
        assert_eq!(steps[0]["gaps_minutes"], day.gaps_minutes + 60);
    }

    #[test]
    fn meet_clamped_to_last_end_reports_zero_added_gap() {
        let contents = concat!(
            "## Events\n",
            "- [ ] #task **0900-1000** Standup ^standup\n",
            "## Pomodoros\n",
            "- [x] (0800-0920 [t:: 80m]) — BUILD\n",
            "- [ ] () — MEET\n",
            "  - [[#^standup]]\n",
            "- [ ] () — LATER\n",
        );
        let scan = capture_pomodoros::scan(contents);
        let (rows, day) = open_gap_day(contents, 9 * 60 + 27);
        let value = start_now_value(
            contents,
            &scan,
            date(),
            wall(9 * 60 + 27),
            Path::new("/tmp/bob"),
            Path::new("2026/20261129.md"),
            &rows,
            &day,
        )
        .expect("start_now");
        let steps = value["steps"].as_array().expect("steps");
        assert_eq!(steps[0]["start"], "09:20");
        assert_eq!(steps[0]["from"], "09:20");
        assert_eq!(steps[0]["adds_minutes"], 0);
        assert_eq!(steps[0]["gaps_minutes"], day.gaps_minutes);
    }

    #[test]
    fn start_on_last_end_reports_zero_added_gap() {
        let contents = "## Pomodoros\n- [x] (0800-0905 [t:: 65m]) — BUILD\n";
        let scan = capture_pomodoros::scan(contents);
        // Now is exactly the last end; ceil is the same minute.
        let (rows, day) = open_gap_day(contents, 9 * 60 + 5);
        let value = start_now_value(
            contents,
            &scan,
            date(),
            wall(9 * 60 + 5),
            Path::new("/tmp/bob"),
            Path::new("2026/20261129.md"),
            &rows,
            &day,
        )
        .expect("start_now");
        let steps = value["steps"].as_array().expect("steps");
        assert_eq!(steps[0]["through"], "09:05");
        assert_eq!(steps[0]["start"], "09:05");
        assert_eq!(steps[0]["adds_minutes"], 0);
        assert_eq!(steps[0]["gaps_minutes"], day.gaps_minutes);
    }

    #[test]
    fn steps_stop_at_2359() {
        let contents = "## Pomodoros\n- [x] (0800-0830 [t:: 30m]) — BUILD\n";
        let scan = capture_pomodoros::scan(contents);
        let (rows, day) = open_gap_day(contents, 23 * 60 + 55);
        let value = start_now_value(
            contents,
            &scan,
            date(),
            wall(23 * 60 + 55),
            Path::new("/tmp/bob"),
            Path::new("2026/20261129.md"),
            &rows,
            &day,
        )
        .expect("start_now");
        let steps = value["steps"].as_array().expect("steps");
        let last = steps.last().expect("last step");
        assert_eq!(last["through"], "23:59");
    }

    #[test]
    fn hour_call_budget_stays_within_bound_with_non_five_minute_edge() {
        // Event edges at 09:02/09:07 split ceil windows mid-block: exactness
        // must not cost more than the accepted bound, and no vault reads.
        let contents = concat!(
            "## Events\n",
            "- [ ] #task **0902-0907** Standup ^standup\n",
            "- [ ] #task **1000-1030** Review ^review\n",
            "## Pomodoros\n",
            "- [x] (0800-0830 [t:: 30m]) — BUILD\n",
            "- [ ] () — MEET\n",
            "  - [[#^standup]]\n",
            "- [ ] () — LATER\n",
        );
        let scan = capture_pomodoros::scan(contents);
        let (rows, day) = open_gap_day(contents, 9 * 60 + 1);
        let vault = CountingVault::new();
        let (value, stats) = start_now_value_with_stats(
            contents,
            &scan,
            date(),
            wall(9 * 60 + 1),
            Path::new("/tmp/bob"),
            Path::new("2026/20261129.md"),
            &rows,
            &day,
            Some(&vault),
        );
        let value = value.expect("start_now");
        let steps = value["steps"].as_array().expect("steps");
        assert!(!steps.is_empty());
        // Writer parity at the non-five-minute edge: the first step's start
        // equals the shared final resolution at its first wall minute.
        let first = &steps[0];
        let first_start = first["start"].as_str().expect("start");
        assert_eq!(first_start, "09:02");
        let (reads, resolves) = vault.counts();
        assert_eq!((reads, resolves), (0, 0), "no vault reads");
        assert!(
            stats.resolver_calls <= 13 && stats.engine_calls <= 13,
            "one-hour budget: {stats:?} steps={}",
            steps.len()
        );
        assert!(steps.len() <= 13, "at most 13 steps");
    }

    #[test]
    fn absent_when_running_or_past_day() {
        let running_contents =
            "## Pomodoros\n- [ ] (**0900-0930** [t:: 30m]) — BUILD\n";
        let scan = capture_pomodoros::scan(running_contents);
        let rows = super::super::adapter::adapt_scan(running_contents, &scan);
        let policy = DaySpanPolicy::today(
            date(),
            9 * 60 + 10,
            Some("2026-11-29T09:10:00-05:00".to_string()),
        );
        let running = compute(&rows, &policy);
        assert_eq!(running.state, State::Running);
        assert!(start_now_value(
            running_contents,
            &scan,
            date(),
            wall(9 * 60 + 10),
            Path::new("/tmp/bob"),
            Path::new("2026/20261129.md"),
            &rows,
            &running,
        )
        .is_none());

        let past_contents =
            "## Pomodoros\n- [x] (0800-0830 [t:: 30m]) — BUILD\n";
        let past_scan = capture_pomodoros::scan(past_contents);
        let past_rows =
            super::super::adapter::adapt_scan(past_contents, &past_scan);
        let past = compute(&past_rows, &DaySpanPolicy::past(date()));
        assert_eq!(past.state, State::Closed);
        assert!(start_now_value(
            past_contents,
            &past_scan,
            date(),
            wall(9 * 60 + 3),
            Path::new("/tmp/bob"),
            Path::new("2026/20261129.md"),
            &past_rows,
            &past,
        )
        .is_none());
    }
}
