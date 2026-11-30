//! Gap Time chart data for period reports.
//!
//! This is a thin projection of Stats' shared `day_span` blocks and daily
//! metrics. It never rebuilds session or gap geometry.

use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use serde_json::{json, Value};

use super::{
    calendar::{PeriodId, PeriodState},
    children::{column_specs, Span},
    labels,
    report::{combined_quality, DailyMetrics, MetricDays},
};
use crate::native::stats::{
    report::SeriesPoint,
    series::format_minutes,
    span::{coverage_bp, format_coverage},
};

const EMPTY_DISPLAY: &str = "–";

pub(super) fn build(
    id: PeriodId,
    span: Span,
    today: NaiveDate,
    state: PeriodState,
    daily: &DailyMetrics,
    now: NaiveDateTime,
) -> Value {
    match id {
        PeriodId::Week { .. } => json!({
            "kind": "weave",
            "axis": week_axis(id, daily, today, now),
            "rows": week_rows(id, today, state, daily),
        }),
        _ => json!({
            "kind": "spans",
            "columns": span_columns(id, span, today, state, daily),
        }),
    }
}

fn week_rows(
    id: PeriodId,
    today: NaiveDate,
    period_state: PeriodState,
    daily: &DailyMetrics,
) -> Vec<Value> {
    let PeriodId::Week { .. } = id else {
        return Vec::new();
    };
    id.week_dates()
        .into_iter()
        .map(|date| {
            let path = daily_path(date);
            let future = period_state == PeriodState::Future || date > today;
            if future {
                return json!({
                    "date": date_text(date),
                    "label": labels::day_label(date, date.weekday() == chrono::Weekday::Mon),
                    "path": path,
                    "state": "future",
                    "day_span": null,
                    "segments": [],
                    "display": empty_display(),
                });
            }
            if let Some(day_span) = daily.day_spans.get(&date) {
                let mut row = json!({
                    "date": date_text(date),
                    "label": labels::day_label(date, date.weekday() == chrono::Weekday::Mon),
                    "path": path,
                    "state": day_span.get("state").cloned().unwrap_or_else(|| json!("none")),
                    "day_span": day_span,
                    "segments": day_span.get("segments").cloned().unwrap_or_else(|| json!([])),
                    "display": day_span.get("display").cloned().unwrap_or_else(empty_display),
                    "quality": day_span.get("quality").cloned().unwrap_or(Value::Null),
                });
                if let Some(as_of) = day_span.get("as_of") {
                    row["as_of"] = as_of.clone();
                }
                if let Some(live) = day_span.get("live") {
                    row["live"] = live.clone();
                }
                row
            } else {
                let warnings = date_warnings(&daily.warnings, date);
                let mut row = json!({
                    "date": date_text(date),
                    "label": labels::day_label(date, date.weekday() == chrono::Weekday::Mon),
                    "path": path,
                    "state": "none",
                    "day_span": null,
                    "segments": [],
                    "display": empty_display(),
                });
                if let Some(quality) = metric_quality(daily, date) {
                    row["quality"] = quality;
                }
                if !warnings.is_empty() {
                    row["warnings"] = Value::Array(warnings);
                }
                row
            }
        })
        .collect()
}

fn week_axis(
    id: PeriodId,
    daily: &DailyMetrics,
    today: NaiveDate,
    now: NaiveDateTime,
) -> Value {
    let mut earliest: Option<i64> = None;
    let mut latest: Option<i64> = None;
    for date in id.week_dates() {
        if let Some(day_span) = daily.day_spans.get(&date) {
            if let Some(start) = day_span
                .get("span")
                .and_then(|span| span.get("start"))
                .and_then(Value::as_str)
                .and_then(parse_time)
            {
                earliest =
                    Some(earliest.map_or(start, |current| current.min(start)));
            }
            if let Some(end) = day_span
                .get("span")
                .and_then(|span| span.get("end"))
                .and_then(Value::as_str)
                .and_then(parse_time)
            {
                latest = Some(latest.map_or(end, |current| current.max(end)));
            }
            if date == today && day_span.get("live").is_some() {
                let live_edge =
                    i64::from(now.hour()) * 60 + i64::from(now.minute());
                latest = Some(
                    latest.map_or(live_edge, |current| current.max(live_edge)),
                );
            }
        }
    }
    let (start, end) = match (earliest, latest) {
        (Some(start), Some(end)) => {
            minimum_axis(floor_hour(start), ceil_hour(end))
        }
        _ => (480, 840),
    };
    json!({ "start": start, "end": end })
}

fn minimum_axis(mut start: i64, mut end: i64) -> (i64, i64) {
    const MINUTES: i64 = 360;
    if end.saturating_sub(start) < MINUTES {
        let need = MINUTES - end.saturating_sub(start);
        let later = need.min(1440_i64.saturating_sub(end));
        end += later;
        start -= need - later;
    }
    (start.max(0), end.min(1440))
}

fn floor_hour(minute: i64) -> i64 {
    minute.div_euclid(60) * 60
}

fn ceil_hour(minute: i64) -> i64 {
    minute
        .saturating_add(59)
        .div_euclid(60)
        .saturating_mul(60)
        .min(1440)
}

fn parse_time(value: &str) -> Option<i64> {
    if value == "24:00" {
        return Some(1440);
    }
    let (hour, minute) = value.split_once(':')?;
    let hour = hour.parse::<i64>().ok()?;
    let minute = minute.parse::<i64>().ok()?;
    (0..24).contains(&hour).then_some(())?;
    (0..60).contains(&minute).then_some(())?;
    Some(hour * 60 + minute)
}

fn span_columns(
    id: PeriodId,
    span: Span,
    today: NaiveDate,
    period_state: PeriodState,
    daily: &DailyMetrics,
) -> Vec<Value> {
    column_specs(id, span)
        .into_iter()
        .map(|spec| {
            let (key, label, path) = if let Some(day) = spec.day {
                (
                    date_text(day),
                    labels::day_label(day, day.weekday() == chrono::Weekday::Mon),
                    daily_path(day),
                )
            } else {
                let child = spec.id.expect("non-day column has a period id");
                (
                    child.to_string(),
                    labels::short_label(child),
                    child.path().to_string_lossy().replace('\\', "/"),
                )
            };
            let state = if period_state == PeriodState::Future {
                PeriodState::Future
            } else {
                child_state(spec.span, today)
            };
            let so_far = state == PeriodState::Current;
            let (quality, tracked, gaps, span_minutes, coverage) =
                if state == PeriodState::Future {
                    ("missing", None, None, None, None)
                } else {
                    column_values(daily, spec.span)
                };
            let coverage_display = match (coverage, tracked, span_minutes) {
                (Some(bp), Some(tracked), Some(span)) => format_coverage(
                    Some(i64::from(bp)),
                    Some(tracked),
                    Some(span),
                ),
                _ => EMPTY_DISPLAY.to_string(),
            };
            json!({
                "id": key,
                "label": label,
                "path": path,
                "start": date_text(spec.span.start),
                "end": date_text(spec.span.end),
                "state": state_name(state),
                "quality": quality,
                "so_far": so_far,
                "tracked": tracked,
                "gaps": gaps,
                "span": span_minutes,
                "coverage_bp": coverage.map(i64::from),
                "display": {
                    "tracked": tracked.map_or_else(|| EMPTY_DISPLAY.to_string(), format_minutes),
                    "gaps": gaps.map_or_else(|| EMPTY_DISPLAY.to_string(), format_minutes),
                    "span": span_minutes.map_or_else(|| EMPTY_DISPLAY.to_string(), format_minutes),
                    "coverage": coverage_display,
                },
            })
        })
        .collect()
}

fn column_values(
    daily: &DailyMetrics,
    span: Span,
) -> (
    &'static str,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<u32>,
) {
    let Some(coverage) = daily.metrics.get("coverage") else {
        return ("not_tracked", None, None, None, None);
    };
    let gaps = daily.metrics.get("gaps");
    let all_points = points_in_span(coverage, gaps, span);
    let quality = combined_quality(&all_points);
    let Some(gaps) = gaps else {
        return (quality, None, None, None, None);
    };
    let mut tracked_total = 0_i64;
    let mut span_total = 0_i64;
    let mut has_span = false;
    for (date, point) in coverage.points.range(span.start..=span.end) {
        let Some(gap_point) = gaps.points.get(date) else {
            continue;
        };
        if gap_point.value.is_none() || point.value.is_none() {
            continue;
        }
        let (Some(tracked), Some(day_span)) = (point.num, point.den) else {
            continue;
        };
        if day_span <= 0 {
            continue;
        }
        tracked_total = tracked_total.saturating_add(tracked);
        span_total = span_total.saturating_add(day_span);
        has_span = true;
    }
    if !has_span {
        return (quality, None, None, None, None);
    }
    let gaps_total = span_total.saturating_sub(tracked_total).max(0);
    let coverage_bp = coverage_bp(tracked_total, span_total);
    (
        quality,
        Some(tracked_total),
        Some(gaps_total),
        Some(span_total),
        coverage_bp,
    )
}

fn points_in_span<'a>(
    coverage: &'a MetricDays,
    gaps: Option<&'a MetricDays>,
    span: Span,
) -> Vec<&'a SeriesPoint> {
    let mut points: Vec<&SeriesPoint> = coverage
        .points
        .range(span.start..=span.end)
        .map(|(_, point)| point)
        .collect();
    if let Some(gaps) = gaps {
        points.extend(
            gaps.points
                .range(span.start..=span.end)
                .map(|(_, point)| point),
        );
    }
    points
}

fn child_state(span: Span, today: NaiveDate) -> PeriodState {
    if today < span.start {
        PeriodState::Future
    } else if today > span.end {
        PeriodState::Closed
    } else {
        PeriodState::Current
    }
}

fn state_name(state: PeriodState) -> &'static str {
    match state {
        PeriodState::Future => "future",
        PeriodState::Current => "current",
        PeriodState::Closed => "closed",
    }
}

fn metric_quality(daily: &DailyMetrics, date: NaiveDate) -> Option<Value> {
    let point = daily
        .metrics
        .get("gaps")
        .and_then(|metric| metric.points.get(&date))
        .or_else(|| {
            daily
                .metrics
                .get("coverage")
                .and_then(|metric| metric.points.get(&date))
        })?;
    serde_json::to_value(point.quality).ok()
}

fn date_warnings(warnings: &Value, date: NaiveDate) -> Vec<Value> {
    let expected = date_text(date);
    warnings
        .as_array()
        .into_iter()
        .flatten()
        .filter(|warning| {
            warning.get("date").and_then(Value::as_str)
                == Some(expected.as_str())
        })
        .cloned()
        .collect()
}

fn empty_display() -> Value {
    json!({
        "span": EMPTY_DISPLAY,
        "tracked": EMPTY_DISPLAY,
        "gaps": EMPTY_DISPLAY,
        "open": EMPTY_DISPLAY,
        "coverage": EMPTY_DISPLAY,
    })
}

fn daily_path(date: NaiveDate) -> String {
    format!(
        "{}/{:04}{:02}{:02}.md",
        date.format("%Y"),
        date.year(),
        date.month(),
        date.day()
    )
}

fn date_text(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_minimum_extends_later_then_earlier_at_midnight() {
        assert_eq!(minimum_axis(480, 540), (480, 840));
        assert_eq!(minimum_axis(1380, 1440), (1080, 1440));
        assert_eq!(minimum_axis(0, 60), (0, 360));
    }

    #[test]
    fn axis_rounding_keeps_the_24_hour_boundary() {
        assert_eq!(floor_hour(1439), 1380);
        assert_eq!(ceil_hour(1439), 1440);
        assert_eq!(parse_time("24:00"), Some(1440));
    }
}
