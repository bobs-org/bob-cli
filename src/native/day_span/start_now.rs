//! Additive, today-only, open-gap-only `day_span.start_now` projection.
//!
//! Each step groups one window of wall minutes in which a bare `=` would
//! write the same start, using the writer's own start resolution
//! ([`bare_start_interval_with`]). Bob then adds one hypothetical open
//! [`SpanRow`] at that start and evaluates the engine's [`compute`] at the
//! later of the window's first minute and the start. There is never a
//! second formula: `adds_minutes` is the engine gap delta and
//! `gaps_minutes` the resulting total.

use std::path::Path;

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use serde_json::{Map, Value};

use super::adapter::{RowClock, SpanRow};
use super::compute::{compute, DaySpan, DaySpanPolicy, LiveView, State};
use super::schema::{format_hhmm_colon, format_long};
use crate::native::capture::bare_start_interval_with;
use crate::native::capture_pomodoros::PomodoroScan;
use crate::native::plan_budget::off_clock::DiskCloseVault;
use crate::native::stats::series::format_minutes;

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
    if date != now.date() || day.state != State::OpenGap {
        return None;
    }
    let since = match &day.live {
        Some(LiveView::OpenGap { since, .. }) => *since,
        _ => return None,
    };
    let now_minutes = i64::from(now.hour() * 60 + now.minute());
    let first_minute = now_minutes.clamp(0, 1439);
    let horizon = (first_minute + 60).min(1439);
    if first_minute > horizon {
        return None;
    }
    let vault = DiskCloseVault::new(bob_dir.to_path_buf());
    let mut groups: Vec<(i64, i64, Option<(i64, i64)>)> = Vec::new();
    for minute in first_minute..=horizon {
        let wall = date.and_hms_opt(
            u32::try_from(minute / 60).unwrap_or(0),
            u32::try_from(minute % 60).unwrap_or(0),
            0,
        )?;
        let resolved = bare_start_interval_with(
            day_relative,
            contents,
            scan,
            wall,
            Some(&vault),
        )
        .ok();
        let key = resolved.map(|(start, _)| start);
        if let Some(last) = groups.last_mut()
            && last.2.map(|(start, _)| start) == key
        {
            last.1 = minute;
            // Keep the first resolved end for the window; every minute in
            // one window resolves the same start, and the end comes with it.
            continue;
        }
        groups.push((minute, minute, resolved));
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
    Some(Value::Object(block))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::capture_pomodoros::{self};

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
        // Every wall minute whose ceil block overlaps the 09:30 run writes
        // the same run start, so the first window runs 09:27–09:55.
        assert_eq!(steps[0]["through"], "09:55");
        assert_eq!(steps[0]["start"], "09:30");
        assert_eq!(steps[0]["from"], "08:30");
        assert_eq!(steps[0]["adds_minutes"], 60);
        assert_eq!(steps[0]["gaps_minutes"], day.gaps_minutes + 60);
    }

    #[test]
    fn meet_clamped_to_last_end_reports_zero_added_gap() {
        // The run started before the last session ended: the writer clamps
        // to the last end, so starting now brackets no new gap.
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
