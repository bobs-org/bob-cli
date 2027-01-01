//! Request-local day-span evaluation for Stats Gap Time.
//!
//! One cache computes each day's geometry through the shared engine and
//! reuses it for metrics, window summaries, health, and JSON. Facts stay
//! derived at read time. Geometry unions both clocks and ignores the
//! stats clock lens.
//!
//! Today's RFC3339 `as_of` uses Bob's configured timezone, falling back to
//! the host zone. Ambiguous local times take the earlier offset (matching
//! snooze). Nonexistent wall times (DST spring-forward holes) fall back to
//! treating the naive wall clock as UTC — the same existing Bob limitation.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use chrono::{LocalResult, NaiveDate, NaiveDateTime, TimeZone, Timelike};

use super::homes::HomesEngine;
use super::index::{DailyNoteInputs, PomodoroSession, StatsIndex};
use super::metrics::{effective_since, MetricEvaluation};
use super::registry::{MetricDef, SpanMeasure};
use super::report::{
    GapHourBucket, GapHourDisplay, GapSizeBucket, GapTimeReport, GroupName,
    TopGap, TopGapNote, GAP_SIZE_SPECS,
};
use super::request::StatsRequest;
use super::series::{format_minutes, DateSpan, MetricSeries, ResolvedRange};
use super::value::{DailyValue, DataQuality};
use crate::native::config::themes::ThemeSources;
use crate::native::day_span::compute::{
    union_intervals, DaySpan, DaySpanPolicy, Segment,
};
use crate::native::day_span::schema;
use crate::native::env as bob_env;
use crate::native::pomodoro_themes::routing::type_components;
use crate::native::snooze;

/// At most this many day-span blocks appear in a report.
pub(crate) const DAY_SPAN_CAP: usize = 35;

/// Request-local DaySpan cache. Lives for one `compute` call.
pub(crate) struct SpanCache<'a> {
    index: &'a StatsIndex,
    today: NaiveDate,
    now_minutes: i64,
    as_of: Option<String>,
    threshold_minutes: i64,
    days: RefCell<BTreeMap<NaiveDate, DaySpan>>,
}

impl<'a> SpanCache<'a> {
    pub(crate) fn new(index: &'a StatsIndex, request: &StatsRequest) -> Self {
        let threshold_minutes = crate::native::gap_notes::threshold_minutes(
            crate::native::config::load_gaps_config(&request.config)
                .unwrap_or_default()
                .note_prompt,
        );
        Self {
            index,
            today: request.now.date(),
            now_minutes: minutes_from_midnight(request.now),
            as_of: as_of_rfc3339(request.now),
            threshold_minutes,
            days: RefCell::new(BTreeMap::new()),
        }
    }

    pub(crate) fn today(&self) -> NaiveDate {
        self.today
    }

    pub(crate) fn as_of(&self) -> Option<&str> {
        self.as_of.as_deref()
    }

    /// First day with a `## Pomodoros` heading, matching Worked adoption.
    pub(crate) fn inferred_since(&self) -> Option<NaiveDate> {
        self.index
            .daily_notes
            .iter()
            .filter(|(_, note)| note.has_pomodoros_heading)
            .map(|(date, _)| *date)
            .min()
    }

    pub(crate) fn get(&self, date: NaiveDate) -> DaySpan {
        if let Some(day) = self.days.borrow().get(&date) {
            return day.clone();
        }
        let day = compute_day(
            self.index,
            date,
            self.today,
            self.now_minutes,
            &self.as_of,
        );
        self.days.borrow_mut().insert(date, day.clone());
        day
    }

    /// Eligible day-span dates for JSON, newest 35, chronological.
    /// The 35-block cap never truncates metric or window computations.
    pub(crate) fn eligible_dates(
        &self,
        resolved: &ResolvedRange,
    ) -> (Vec<NaiveDate>, bool) {
        let Some(display) = resolved.display_span() else {
            return (Vec::new(), false);
        };
        let mut eligible = Vec::new();
        match resolved.group {
            GroupName::Day => {
                let mut date = display.start;
                loop {
                    let day = self.get(date);
                    let is_today = date == self.today;
                    if day.span.is_some() || (is_today && date <= display.end) {
                        eligible.push(date);
                    }
                    if date == display.end {
                        break;
                    }
                    let Some(next) = date.succ_opt() else {
                        break;
                    };
                    date = next;
                }
            }
            GroupName::Week | GroupName::Month | GroupName::Quarter => {
                if resolved.includes_today
                    && display.start <= self.today
                    && self.today <= display.end
                {
                    eligible.push(self.today);
                }
            }
        }
        let truncated = eligible.len() > DAY_SPAN_CAP;
        if truncated {
            let skip = eligible.len() - DAY_SPAN_CAP;
            eligible.drain(..skip);
        }
        (eligible, truncated)
    }

    /// Attribute emitted days so homes/type catalogs retain segment metadata.
    pub(crate) fn enrich(
        &self,
        dates: &[NaiveDate],
        homes: &HomesEngine<'_>,
        theme_sources: &ThemeSources,
    ) {
        for date in dates {
            let mut day = self.get(*date);
            enrich_day(&mut day, self.index, homes, theme_sources);
            self.days.borrow_mut().insert(*date, day);
        }
    }

    pub(crate) fn serialize(
        &self,
        dates: &[NaiveDate],
    ) -> Vec<serde_json::Value> {
        dates
            .iter()
            .map(|date| {
                let day = self.get(*date);
                let notes = self.join_for(*date, &day);
                schema::to_json_value_with_notes(
                    &day,
                    self.as_of.as_deref(),
                    *date == self.today,
                    notes.as_ref(),
                    None,
                )
            })
            .collect()
    }

    fn join_for(
        &self,
        date: NaiveDate,
        day: &DaySpan,
    ) -> Option<crate::native::gap_notes::join::Join> {
        self.index
            .daily_notes
            .get(&date)
            .and_then(|note| note.gap_notes.join(day, self.threshold_minutes))
    }

    /// Complete-window Gap Time summaries. Excludes today, prior, lead-in.
    pub(crate) fn gap_time(&self, resolved: &ResolvedRange) -> GapTimeReport {
        gap_time_report(self, resolved.complete)
    }
}

/// RFC3339 instant for today's `as_of`. Host zone when unconfigured.
///
/// DST: ambiguous times take the earlier offset; a spring-forward hole
/// labels the naive wall clock as UTC.
pub(crate) fn as_of_rfc3339(now: NaiveDateTime) -> Option<String> {
    let zone = bob_env::configured_timezone().or_else(snooze::host_timezone)?;
    Some(match zone.from_local_datetime(&now) {
        LocalResult::Single(value) => value.to_rfc3339(),
        LocalResult::Ambiguous(first, second) => {
            if first.timestamp() <= second.timestamp() {
                first.to_rfc3339()
            } else {
                second.to_rfc3339()
            }
        }
        LocalResult::None => now.and_utc().to_rfc3339(),
    })
}

fn minutes_from_midnight(now: NaiveDateTime) -> i64 {
    i64::from(now.hour()) * 60 + i64::from(now.minute())
}

fn policy_for(
    date: NaiveDate,
    today: NaiveDate,
    now_minutes: i64,
    as_of: &Option<String>,
) -> DaySpanPolicy {
    if date == today {
        DaySpanPolicy::today(date, now_minutes, as_of.clone())
    } else {
        DaySpanPolicy::past(date)
    }
}

fn compute_day(
    index: &StatsIndex,
    date: NaiveDate,
    today: NaiveDate,
    now_minutes: i64,
    as_of: &Option<String>,
) -> DaySpan {
    let rows = index
        .daily_notes
        .get(&date)
        .map(|note| note.span_rows.as_slice())
        .unwrap_or(&[]);
    crate::native::day_span::compute::compute(
        rows,
        &policy_for(date, today, now_minutes, as_of),
    )
}

pub(crate) fn evaluate_span(
    metric: &MetricDef,
    index: &StatsIndex,
    dates: &[NaiveDate],
    today: NaiveDate,
    global_since: Option<NaiveDate>,
    cache: &SpanCache<'_>,
    measure: SpanMeasure,
) -> MetricEvaluation {
    let inferred = cache.inferred_since();
    let since = effective_since(metric, inferred, global_since);
    let values = dates
        .iter()
        .map(|date| evaluate_day(index, cache, *date, today, since, measure))
        .collect();
    MetricEvaluation {
        since,
        values,
        warnings: Vec::new(),
    }
}

fn evaluate_day(
    index: &StatsIndex,
    cache: &SpanCache<'_>,
    date: NaiveDate,
    today: NaiveDate,
    since: Option<NaiveDate>,
    measure: SpanMeasure,
) -> DailyValue {
    let provisional = date == today;
    if since.is_some_and(|start| date < start) {
        return daily(
            date,
            None,
            None,
            None,
            DataQuality::NotTracked,
            Some("before tracking began".to_string()),
            provisional,
            BTreeMap::new(),
        );
    }
    let note = index.daily_notes.get(&date);
    if note.is_none() {
        return daily(
            date,
            None,
            None,
            None,
            DataQuality::Missing,
            Some("no daily note".to_string()),
            provisional,
            BTreeMap::new(),
        );
    }
    let note = note.expect("checked");
    if !note.has_pomodoros_heading {
        return daily(
            date,
            None,
            None,
            None,
            DataQuality::Missing,
            Some("no timed Pomodoros".to_string()),
            provisional,
            BTreeMap::new(),
        );
    }
    let day = cache.get(date);
    let warning_reason = warning_reason(&day);
    if day.span.is_none() {
        let reason = warning_reason
            .clone()
            .unwrap_or_else(|| "no timed Pomodoros".to_string());
        let quality = if warning_reason.is_some() {
            DataQuality::Partial
        } else {
            DataQuality::Missing
        };
        return daily(
            date,
            None,
            None,
            None,
            quality,
            Some(reason),
            provisional,
            BTreeMap::new(),
        );
    }
    let span = day.span.expect("checked");
    let quality = if day.warnings.is_empty() {
        DataQuality::Ok
    } else {
        DataQuality::Partial
    };
    match measure {
        SpanMeasure::Gaps => {
            let parts = gap_parts(&day);
            daily(
                date,
                Some(day.gaps_minutes),
                None,
                None,
                quality,
                warning_reason,
                provisional,
                parts,
            )
        }
        SpanMeasure::Coverage => daily(
            date,
            day.coverage_bp.map(i64::from),
            Some(day.tracked.minutes),
            Some(span.minutes),
            quality,
            warning_reason,
            provisional,
            BTreeMap::new(),
        ),
    }
}

fn warning_reason(day: &DaySpan) -> Option<String> {
    if day.warnings.is_empty() {
        return None;
    }
    Some(
        day.warnings
            .iter()
            .map(|warning| warning.message.as_str())
            .collect::<Vec<_>>()
            .join("; "),
    )
}

fn daily(
    date: NaiveDate,
    value: Option<i64>,
    num: Option<i64>,
    den: Option<i64>,
    quality: DataQuality,
    reason: Option<String>,
    provisional: bool,
    parts: BTreeMap<String, BTreeMap<String, i64>>,
) -> DailyValue {
    DailyValue {
        date,
        value,
        num,
        den,
        quality,
        reason,
        provisional,
        pending: false,
        parts,
        apportioned: BTreeMap::new(),
        checklist_state: None,
        off_clock: None,
        off_clock_parts: BTreeMap::new(),
        clock: None,
    }
}

fn gap_parts(day: &DaySpan) -> BTreeMap<String, BTreeMap<String, i64>> {
    let mut size = BTreeMap::new();
    let mut hour = BTreeMap::new();
    for spec in GAP_SIZE_SPECS {
        size.insert(spec.key.to_string(), 0);
    }
    for hour_key in 0..24_u8 {
        hour.insert(hour_key_for(hour_key), 0);
    }
    for (start, end, minutes) in settled_gaps(day) {
        let key = gap_size_key(minutes);
        *size.entry(key.to_string()).or_default() += minutes;
        for (hour_idx, part) in split_into_hours(start, end) {
            *hour.entry(hour_key_for(hour_idx)).or_default() += part;
        }
    }
    let mut parts = BTreeMap::new();
    parts.insert("gap_size".to_string(), size);
    parts.insert("hour".to_string(), hour);
    parts
}

fn gap_size_key(minutes: i64) -> &'static str {
    GAP_SIZE_SPECS
        .iter()
        .find(|spec| minutes < spec.max_exclusive)
        .map(|spec| spec.key)
        .unwrap_or("3h_plus")
}

pub(crate) fn hour_key_for(hour: u8) -> String {
    format!("{hour:02}")
}

pub(crate) fn hour_label_for(hour: u8) -> String {
    format!("{hour:02}:00")
}

pub(crate) fn gap_size_label(key: &str) -> Option<&'static str> {
    GAP_SIZE_SPECS
        .iter()
        .find(|spec| spec.key == key)
        .map(|spec| spec.label)
}

fn settled_gaps(day: &DaySpan) -> Vec<(i64, i64, i64)> {
    day.segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Gap(gap) => Some((gap.start, gap.end, gap.minutes)),
            Segment::Session(_) => None,
        })
        .collect()
}

fn split_into_hours(start: i64, end: i64) -> Vec<(u8, i64)> {
    let mut parts = Vec::new();
    let mut cursor = start.max(0);
    let end = end.min(1440);
    while cursor < end {
        let hour = u8::try_from(cursor / 60).unwrap_or(23).min(23);
        let hour_end = i64::from(hour + 1) * 60;
        let next = end.min(hour_end);
        parts.push((hour, next - cursor));
        cursor = next;
    }
    parts
}

fn gap_time_report(
    cache: &SpanCache<'_>,
    complete: Option<DateSpan>,
) -> GapTimeReport {
    let mut tracked = [0_i64; 24];
    let mut gaps = [0_i64; 24];
    let mut size_minutes = [0_i64; 4];
    let mut size_count = [0_u32; 4];
    let mut top = Vec::new();
    let mut by_note =
        crate::native::gap_notes::insight::GapNoteInsightBuilder::default();
    let Some(span) = complete else {
        return GapTimeReport::empty();
    };
    let mut date = span.start;
    loop {
        if date > span.end {
            break;
        }
        let day = cache.get(date);
        if day.span.is_some() {
            let notes = cache.join_for(date, &day);
            by_note.add_day(&day, notes.as_ref());
            accumulate_window_day(
                &day,
                notes.as_ref(),
                &mut tracked,
                &mut gaps,
                &mut size_minutes,
                &mut size_count,
                &mut top,
            );
        }
        let Some(next) = date.succ_opt() else {
            break;
        };
        date = next;
    }
    top.sort_by(|left, right| {
        right
            .minutes
            .cmp(&left.minutes)
            .then_with(|| left.date.cmp(&right.date))
            .then_with(|| left.start.cmp(&right.start))
    });
    top.truncate(5);
    GapTimeReport {
        by_hour: (0..24)
            .map(|hour| {
                hour_bucket(hour, tracked[hour as usize], gaps[hour as usize])
            })
            .collect(),
        by_size: GAP_SIZE_SPECS
            .iter()
            .enumerate()
            .map(|(index, spec)| GapSizeBucket {
                key: spec.key.to_string(),
                label: spec.label.to_string(),
                minutes: size_minutes[index],
                count: size_count[index],
                display: format_minutes(size_minutes[index]),
            })
            .collect(),
        top_gaps: top,
        by_note: by_note.finish(Some(10)),
    }
}

fn accumulate_window_day(
    day: &DaySpan,
    notes: Option<&crate::native::gap_notes::join::Join>,
    tracked: &mut [i64; 24],
    gaps: &mut [i64; 24],
    size_minutes: &mut [i64; 4],
    size_count: &mut [u32; 4],
    top: &mut Vec<TopGap>,
) {
    let mut occupied = Vec::new();
    for segment in &day.segments {
        match segment {
            Segment::Session(session) => {
                occupied.push((session.start, session.end));
            }
            Segment::Gap(gap) => {
                for (hour, minutes) in split_into_hours(gap.start, gap.end) {
                    gaps[usize::from(hour)] =
                        gaps[usize::from(hour)].saturating_add(minutes);
                }
                if let Some(index) = GAP_SIZE_SPECS
                    .iter()
                    .position(|spec| gap.minutes < spec.max_exclusive)
                {
                    size_minutes[index] =
                        size_minutes[index].saturating_add(gap.minutes);
                    size_count[index] = size_count[index].saturating_add(1);
                }
                if gap.minutes > 0 {
                    let attached = notes
                        .map(|join| join.notes_for_gap(gap.start, gap.end))
                        .unwrap_or(&[]);
                    top.push(TopGap {
                        date: day.date,
                        start: format_hhmm_colon(gap.start),
                        end: format_hhmm_colon(gap.end),
                        minutes: gap.minutes,
                        display: format_minutes(gap.minutes),
                        notes: attached
                            .iter()
                            .map(|note| TopGapNote {
                                at: format_hhmm_colon(note.at),
                                text: note.text.clone(),
                                line: i64::try_from(note.line).unwrap_or(0),
                                start: format_hhmm_colon(note.start),
                                end: format_hhmm_colon(note.end),
                                minutes: note.minutes,
                            })
                            .collect(),
                    });
                }
            }
        }
    }
    for (start, end) in union_intervals(&mut occupied) {
        for (hour, minutes) in split_into_hours(start, end) {
            tracked[usize::from(hour)] =
                tracked[usize::from(hour)].saturating_add(minutes);
        }
    }
}

fn hour_bucket(hour: u8, tracked: i64, gaps: i64) -> GapHourBucket {
    let den = tracked.saturating_add(gaps);
    let coverage_bp = coverage_bp(tracked, den);
    let coverage = match coverage_bp {
        Some(bp) => format!("{}%", clamp_coverage_percent(tracked, den, bp)),
        None => "–".to_string(),
    };
    GapHourBucket {
        hour,
        tracked,
        gaps,
        coverage_bp,
        display: GapHourDisplay {
            tracked: format_minutes(tracked),
            gaps: format_minutes(gaps),
            coverage,
        },
    }
}

pub(crate) fn coverage_bp(tracked: i64, span: i64) -> Option<u32> {
    if span <= 0 {
        return None;
    }
    let tracked_u = u64::try_from(tracked).ok()?;
    let span_u = u64::try_from(span).ok()?;
    let bp = (tracked_u * 20_000 + span_u) / (2 * span_u);
    u32::try_from(bp).ok()
}

/// Round half up from basis points, never 100% with remaining gap or 0%
/// with tracked minutes.
pub(crate) fn clamp_coverage_percent(num: i64, den: i64, bp: u32) -> u32 {
    let mut percent = ((u64::from(bp) + 50) / 100) as u32;
    if den > num && percent >= 100 {
        percent = 99;
    }
    if num > 0 && percent == 0 {
        percent = 1;
    }
    percent
}

pub(crate) fn clamp_metric_series(series: &mut MetricSeries) {
    clamp_points(&mut series.points);
    clamp_points(&mut series.prior_points);
    clamp_points(&mut series.daily_points);
    let (num, den) = pooled_ratio(&series.points, &series.daily_points);
    series.summary.headline.display =
        format_coverage(series.summary.headline.value, Some(num), Some(den));
    if let Some(prior) = &mut series.summary.prior {
        let (num, den) = pooled_ratio(&series.prior_points, &[]);
        prior.headline.display =
            format_coverage(prior.headline.value, Some(num), Some(den));
    }
}

fn clamp_points(points: &mut [super::report::SeriesPoint]) {
    for point in points {
        if point.num.is_none() && point.den.is_none() {
            continue;
        }
        point.display = format_coverage(point.value, point.num, point.den);
    }
}

fn pooled_ratio(
    points: &[super::report::SeriesPoint],
    daily: &[super::report::SeriesPoint],
) -> (i64, i64) {
    let source = if daily.is_empty() { points } else { daily };
    source
        .iter()
        .filter(|point| !point.provisional && point.value.is_some())
        .fold((0_i64, 0_i64), |acc, point| {
            (
                acc.0.saturating_add(point.num.unwrap_or(0)),
                acc.1.saturating_add(point.den.unwrap_or(0)),
            )
        })
}

pub(crate) fn format_coverage(
    value: Option<i64>,
    num: Option<i64>,
    den: Option<i64>,
) -> String {
    let Some(value) = value else {
        return "–".to_string();
    };
    let Ok(bp) = u32::try_from(value) else {
        return format!("{value}%");
    };
    format!(
        "{}%",
        clamp_coverage_percent(num.unwrap_or(0), den.unwrap_or(0), bp)
    )
}

fn format_hhmm_colon(minutes: i64) -> String {
    let minutes = minutes.clamp(0, 1440);
    if minutes == 1440 {
        return "24:00".to_string();
    }
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn enrich_day(
    day: &mut DaySpan,
    index: &StatsIndex,
    homes: &HomesEngine<'_>,
    theme_sources: &ThemeSources,
) {
    let Some(note) = index.daily_notes.get(&day.date) else {
        return;
    };
    let daily_path = Path::new(&note.path);
    for segment in &mut day.segments {
        let Segment::Session(session) = segment else {
            continue;
        };
        let Some(source) = session_for_line(note, session.line) else {
            continue;
        };
        let attributed =
            homes.attribute(source, daily_path, source.counted_minutes());
        if let Some(home) = &attributed.lead_home {
            session.root = Some(home.root_parent.clone());
            session.hue =
                home.root_hue.or(home.hue).map(|hue| hue.name().to_string());
        }
        session.session_type = lead_type(source.name.as_deref(), theme_sources);
    }
}

fn session_for_line(
    note: &DailyNoteInputs,
    line: usize,
) -> Option<&PomodoroSession> {
    let line = u32::try_from(line).ok()?;
    note.closed_pomodoros
        .iter()
        .find(|session| session.line == line)
        .or_else(|| note.open_timed.iter().find(|session| session.line == line))
}

fn lead_type(name: Option<&str>, sources: &ThemeSources) -> Option<String> {
    type_components(name, sources)
        .into_iter()
        .find(|component| component.is_type)
        .map(|component| component.key)
}

/// Collect home keys referenced by emitted day-span session segments.
pub(crate) fn day_span_home_keys(
    day_spans: &[serde_json::Value],
) -> Vec<String> {
    let mut keys = Vec::new();
    for block in day_spans {
        let Some(segments) =
            block.get("segments").and_then(|value| value.as_array())
        else {
            continue;
        };
        for segment in segments {
            if let Some(root) =
                segment.get("root").and_then(|value| value.as_str())
            {
                keys.push(root.to_string());
            }
        }
    }
    keys
}

/// Collect type keys referenced by emitted day-span session segments.
pub(crate) fn day_span_type_keys(
    day_spans: &[serde_json::Value],
) -> Vec<String> {
    let mut keys = Vec::new();
    for block in day_spans {
        let Some(segments) =
            block.get("segments").and_then(|value| value.as_array())
        else {
            continue;
        };
        for segment in segments {
            if let Some(kind) =
                segment.get("type").and_then(|value| value.as_str())
            {
                keys.push(kind.to_string());
            }
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::day_span::adapter::{RowClock, SpanRow};
    use crate::native::day_span::compute::State;
    use crate::native::stats::index::DailyNoteInputs;
    use crate::native::stats::range::RangeSpec;
    use crate::native::stats::registry::{
        Direction, MetricOrigin, MetricSource, MetricSpec, MetricUnit,
        PaletteSlot,
    };
    use crate::native::stats::request::Grouping;
    use crate::native::stats::series::resolve_range;
    use chrono::NaiveDate;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn timed(
        line: usize,
        start: i64,
        end: i64,
        open: bool,
        clock: RowClock,
    ) -> SpanRow {
        SpanRow::timed(line, start, end, open, clock, None)
    }

    fn index_with(days: &[(NaiveDate, Vec<SpanRow>, bool)]) -> StatsIndex {
        let mut index = StatsIndex::default();
        for (day, rows, heading) in days {
            index.daily_notes.insert(
                *day,
                DailyNoteInputs {
                    path: format!("{}.md", day.format("%Y%m%d")),
                    has_pomodoros_heading: *heading,
                    span_rows: rows.clone(),
                    ..DailyNoteInputs::default()
                },
            );
        }
        index
    }

    fn request_at(now: NaiveDateTime) -> StatsRequest {
        StatsRequest::at(
            std::path::PathBuf::from("/vault"),
            std::path::PathBuf::from("/config.yml"),
            now,
        )
    }

    fn gaps_def() -> MetricDef {
        MetricDef {
            id: "gaps".to_string(),
            label: "Gaps".to_string(),
            spec: MetricSpec::Span {
                measure: SpanMeasure::Gaps,
            },
            unit: MetricUnit::Minutes,
            direction: Direction::Down,
            color: PaletteSlot::Gray,
            source: MetricSource::Derived,
            origin: MetricOrigin::Builtin,
            since: None,
            definition: String::new(),
            limits: Vec::new(),
            collected_from: None,
        }
    }

    fn coverage_def() -> MetricDef {
        let mut def = gaps_def();
        def.id = "coverage".to_string();
        def.label = "Coverage".to_string();
        def.spec = MetricSpec::Span {
            measure: SpanMeasure::Coverage,
        };
        def.unit = MetricUnit::Ratio;
        def.direction = Direction::Up;
        def.color = PaletteSlot::Green;
        def
    }

    #[test]
    fn day_a_and_b_pool_coverage_not_mean_of_percentages() {
        let day_a = date(2026, 11, 28);
        let day_b = date(2026, 11, 29);
        let today = date(2026, 11, 30);
        let index = index_with(&[
            (
                day_a,
                vec![
                    timed(2, 480, 540, false, RowClock::Worked),
                    timed(3, 600, 660, false, RowClock::OffClock),
                ],
                true,
            ),
            (
                day_b,
                vec![timed(2, 480, 510, false, RowClock::Worked)],
                true,
            ),
        ]);
        let request = request_at(today.and_hms_opt(12, 0, 0).unwrap());
        let cache = SpanCache::new(&index, &request);
        let a = cache.get(day_a);
        assert_eq!(a.span.map(|span| span.minutes), Some(180));
        assert_eq!(a.tracked.minutes, 120);
        assert_eq!(a.gaps_minutes, 60);
        assert_eq!(a.coverage_bp, Some(6667));
        let b = cache.get(day_b);
        assert_eq!(b.span.map(|span| span.minutes), Some(30));
        assert_eq!(b.tracked.minutes, 30);
        assert_eq!(b.gaps_minutes, 0);
        let eval = evaluate_span(
            &coverage_def(),
            &index,
            &[day_a, day_b],
            today,
            None,
            &cache,
            SpanMeasure::Coverage,
        );
        let num: i64 = eval.values.iter().filter_map(|value| value.num).sum();
        let den: i64 = eval.values.iter().filter_map(|value| value.den).sum();
        assert_eq!((num, den), (150, 210));
        let pooled = coverage_bp(num, den);
        assert_eq!(pooled, Some(7143));
        assert_ne!(pooled, Some(8334));
    }

    #[test]
    fn empty_heading_and_pre_adoption_and_one_session() {
        let adopted = date(2026, 11, 28);
        let today = date(2026, 11, 30);
        let empty = date(2026, 11, 29);
        let before = date(2026, 11, 27);
        let index = index_with(&[
            (
                adopted,
                vec![timed(2, 480, 510, false, RowClock::Worked)],
                true,
            ),
            (empty, vec![], true),
            (before, vec![], false),
        ]);
        let request = request_at(today.and_hms_opt(12, 0, 0).unwrap());
        let cache = SpanCache::new(&index, &request);
        let eval = evaluate_span(
            &gaps_def(),
            &index,
            &[before, adopted, empty],
            today,
            None,
            &cache,
            SpanMeasure::Gaps,
        );
        assert_eq!(eval.since, Some(adopted));
        assert_eq!(eval.values[0].quality, DataQuality::NotTracked);
        assert_eq!(eval.values[1].value, Some(0));
        assert_eq!(eval.values[1].quality, DataQuality::Ok);
        assert_eq!(eval.values[2].value, None);
        assert_eq!(
            eval.values[2].reason.as_deref(),
            Some("no timed Pomodoros")
        );
        let coverage = evaluate_span(
            &coverage_def(),
            &index,
            &[adopted],
            today,
            None,
            &cache,
            SpanMeasure::Coverage,
        );
        assert_eq!(coverage.values[0].value, Some(10_000));
        assert_eq!(coverage.values[0].num, Some(30));
        assert_eq!(coverage.values[0].den, Some(30));
    }

    #[test]
    fn open_gap_is_excluded_and_today_is_provisional() {
        let today = date(2026, 11, 30);
        let index = index_with(&[(
            today,
            vec![timed(2, 480, 540, false, RowClock::Worked)],
            true,
        )]);
        let request = request_at(today.and_hms_opt(10, 30, 0).unwrap());
        let cache = SpanCache::new(&index, &request);
        let day = cache.get(today);
        assert_eq!(day.state, State::OpenGap);
        assert_eq!(day.gaps_minutes, 0);
        assert_eq!(day.tracked.minutes, 60);
        let eval = evaluate_span(
            &gaps_def(),
            &index,
            &[today],
            today,
            None,
            &cache,
            SpanMeasure::Gaps,
        );
        assert!(eval.values[0].provisional);
        assert_eq!(eval.values[0].value, Some(0));
    }

    #[test]
    fn running_edge_advances_with_pinned_now() {
        let today = date(2026, 11, 30);
        let index = index_with(&[(
            today,
            vec![timed(2, 600, 720, true, RowClock::Worked)],
            true,
        )]);
        let early = SpanCache::new(
            &index,
            &request_at(today.and_hms_opt(10, 15, 0).unwrap()),
        );
        let later = SpanCache::new(
            &index,
            &request_at(today.and_hms_opt(10, 40, 0).unwrap()),
        );
        assert_eq!(early.get(today).tracked.minutes, 15);
        assert_eq!(later.get(today).tracked.minutes, 40);
    }

    #[test]
    fn gap_size_boundaries_and_hour_split_conserve() {
        let day = date(2026, 11, 28);
        let today = date(2026, 11, 30);
        let index = index_with(&[(
            day,
            vec![
                timed(2, 480, 510, false, RowClock::Worked),
                timed(3, 524, 540, false, RowClock::Worked),
                timed(4, 555, 570, false, RowClock::Worked),
                timed(5, 749, 760, false, RowClock::Worked),
            ],
            true,
        )]);
        let cache = SpanCache::new(
            &index,
            &request_at(today.and_hms_opt(12, 0, 0).unwrap()),
        );
        let eval = evaluate_span(
            &gaps_def(),
            &index,
            &[day],
            today,
            None,
            &cache,
            SpanMeasure::Gaps,
        );
        let parts = &eval.values[0].parts;
        let size = &parts["gap_size"];
        assert_eq!(size["under_15m"], 14);
        assert_eq!(size["15m_to_1h"], 15);
        assert_eq!(size["1h_to_3h"], 179);
        assert_eq!(size["3h_plus"], 0);
        let hour_total: i64 = parts["hour"].values().sum();
        let size_total: i64 = size.values().sum();
        assert_eq!(hour_total, eval.values[0].value.unwrap());
        assert_eq!(size_total, eval.values[0].value.unwrap());
    }

    #[test]
    fn hour_union_under_overlap_and_absent_hours_are_null() {
        let day = date(2026, 11, 28);
        let today = date(2026, 11, 30);
        let index = index_with(&[(
            day,
            vec![
                timed(2, 480, 540, false, RowClock::Worked),
                timed(3, 510, 570, false, RowClock::OffClock),
            ],
            true,
        )]);
        let cache = SpanCache::new(
            &index,
            &request_at(today.and_hms_opt(12, 0, 0).unwrap()),
        );
        let resolved = resolve_range(
            &RangeSpec::parse("2026-11-28..2026-11-28").unwrap(),
            today,
            0,
            Grouping::Day,
            false,
            None,
        )
        .unwrap();
        let report = cache.gap_time(&resolved);
        assert_eq!(report.by_hour[8].tracked, 60);
        assert_eq!(report.by_hour[9].tracked, 30);
        assert_eq!(report.by_hour[8].gaps, 0);
        assert_eq!(report.by_hour[0].coverage_bp, None);
        assert_eq!(report.by_hour[0].display.coverage, "–");
        assert_eq!(report.by_hour.len(), 24);
        assert_eq!(report.by_size.len(), 4);
    }

    #[test]
    fn coverage_display_clamps_below_100_and_above_0() {
        assert_eq!(clamp_coverage_percent(59, 60, 9999), 99);
        assert_eq!(clamp_coverage_percent(1, 960, 10), 1);
        assert_eq!(clamp_coverage_percent(60, 60, 10_000), 100);
        assert_eq!(format_coverage(None, None, None), "–");
        assert_eq!(format_coverage(Some(9999), Some(59), Some(60)), "99%");
    }

    #[test]
    fn day_span_cap_keeps_newest_thirty_five() {
        let today = date(2026, 12, 10);
        let mut days = Vec::new();
        let mut cursor = date(2026, 11, 1);
        for _ in 0..40 {
            days.push((
                cursor,
                vec![timed(2, 480, 510, false, RowClock::Worked)],
                true,
            ));
            cursor = cursor.succ_opt().unwrap();
        }
        let index = index_with(&days);
        let cache = SpanCache::new(
            &index,
            &request_at(today.and_hms_opt(12, 0, 0).unwrap()),
        );
        let resolved = resolve_range(
            &RangeSpec::parse("2026-11-01..2026-12-10").unwrap(),
            today,
            0,
            Grouping::Day,
            false,
            None,
        )
        .unwrap();
        let (eligible, truncated) = cache.eligible_dates(&resolved);
        assert!(truncated);
        assert_eq!(eligible.len(), 35);
        assert_eq!(eligible[0], date(2026, 11, 6));
        assert_eq!(*eligible.last().unwrap(), date(2026, 12, 10));
    }

    #[test]
    fn coarser_grouping_emits_only_today() {
        let today = date(2026, 11, 30);
        let past = date(2026, 11, 28);
        let index = index_with(&[
            (
                past,
                vec![timed(2, 480, 510, false, RowClock::Worked)],
                true,
            ),
            (today, vec![], true),
        ]);
        let cache = SpanCache::new(
            &index,
            &request_at(today.and_hms_opt(8, 0, 0).unwrap()),
        );
        let resolved = resolve_range(
            &RangeSpec::parse("7d").unwrap(),
            today,
            0,
            Grouping::Week,
            false,
            None,
        )
        .unwrap();
        let (eligible, truncated) = cache.eligible_dates(&resolved);
        assert!(!truncated);
        assert_eq!(eligible, vec![today]);
        assert_eq!(cache.get(today).state, State::NotStarted);
    }

    #[test]
    fn as_of_uses_configured_timezone() {
        use crate::native::env::TestEnvGuard;
        let dir = tempfile::TempDir::new().unwrap();
        let config = dir.path().join("config.yml");
        std::fs::write(&config, "timezone: America/New_York\n").unwrap();
        let _guard =
            TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
        let now = date(2026, 11, 30).and_hms_opt(12, 0, 0).unwrap();
        let as_of = as_of_rfc3339(now).expect("configured zone");
        assert!(
            as_of.starts_with("2026-11-30T12:00:00-05:00")
                || as_of.starts_with("2026-11-30T12:00:00-04:00"),
            "{as_of}"
        );
        assert!(!as_of.ends_with('Z'), "{as_of}");
    }

    #[test]
    fn sub_five_minute_gaps_count_in_totals() {
        let day = date(2026, 11, 28);
        let today = date(2026, 11, 30);
        let index = index_with(&[(
            day,
            vec![
                timed(2, 480, 510, false, RowClock::Worked),
                timed(3, 512, 542, false, RowClock::Worked),
            ],
            true,
        )]);
        let cache = SpanCache::new(
            &index,
            &request_at(today.and_hms_opt(12, 0, 0).unwrap()),
        );
        let eval = evaluate_span(
            &gaps_def(),
            &index,
            &[day],
            today,
            None,
            &cache,
            SpanMeasure::Gaps,
        );
        assert_eq!(eval.values[0].value, Some(2));
        assert_eq!(eval.values[0].parts["gap_size"]["under_15m"], 2);
        let resolved = resolve_range(
            &RangeSpec::parse("2026-11-28..2026-11-28").unwrap(),
            today,
            0,
            Grouping::Day,
            false,
            None,
        )
        .unwrap();
        let report = cache.gap_time(&resolved);
        assert_eq!(report.by_size[0].minutes, 2);
        assert_eq!(report.by_size[0].count, 1);
        assert_eq!(report.top_gaps.len(), 1);
        assert_eq!(report.top_gaps[0].minutes, 2);
    }
}
