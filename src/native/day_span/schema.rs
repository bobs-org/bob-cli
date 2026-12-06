//! Shared schema-1 serializer for `day_span`.
//!
//! Independent of any command; surfaces consume it without new time math.
//! Today's executable fill tokens arrive precomputed on the engine's gaps
//! and open gap, so this writer only presents them: `segments[].fill`,
//! `live.fill`, and the `display.open_hint` teaching text for open gaps of
//! [`OPEN_HINT_MINUTES`] or more.

use serde_json::{Map, Value};

use super::compute::{DaySpan, LiveView, Segment, State};
use crate::native::gap_notes::join::{
    AttachedNote, CoveredNote, EmptyBullet, Join, JoinWarning, OutsideNote,
    StaleEmpty,
};
use crate::native::stats::series::format_minutes;

/// Open gaps this long or longer carry `display.open_hint`.
const OPEN_HINT_MINUTES: i64 = 15;

/// `display.open_hint` for an executable open gap of at least
/// [`OPEN_HINT_MINUTES`]; `None` below the threshold, while running, or
/// without a fill.
fn open_hint(day: &DaySpan) -> Option<String> {
    match &day.live {
        Some(LiveView::OpenGap {
            minutes,
            fill: Some(fill),
            ..
        }) if *minutes >= OPEN_HINT_MINUTES => Some(format!("{fill} fills it")),
        _ => None,
    }
}

pub(crate) fn format_hhmm_colon(minutes: i64) -> String {
    let minutes = minutes.clamp(0, 1440);
    if minutes == 1440 {
        return "24:00".to_string();
    }
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

pub(crate) fn format_long(minutes: i64) -> String {
    let minutes = minutes.max(0);
    let hours = minutes / 60;
    let rest = minutes % 60;
    match (hours, rest) {
        (0, 0) => "0 minutes".to_string(),
        (0, 1) => "1 minute".to_string(),
        (0, _) => format!("{rest} minutes"),
        (1, 0) => "1 hour".to_string(),
        (_, 0) if hours == 1 => "1 hour".to_string(),
        (_, 0) => format!("{hours} hours"),
        (1, 1) => "1 hour 1 minute".to_string(),
        (1, _) => format!("1 hour {rest} minutes"),
        (_, 1) => format!("{hours} hours 1 minute"),
        (_, _) => format!("{hours} hours {rest} minutes"),
    }
}

fn coverage_display(day: &DaySpan) -> Option<u32> {
    let bp = day.coverage_bp?;
    let mut percent = (bp + 50) / 100;
    if day.gaps_minutes > 0 && percent >= 100 {
        percent = 99;
    }
    if day.tracked.minutes > 0 && percent == 0 {
        percent = 1;
    }
    Some(percent)
}

fn summary_for(day: &DaySpan, notes: Option<&Join>) -> String {
    let date = day.date.format("%Y-%m-%d").to_string();
    let Some(span) = day.span else {
        return match day.state {
            State::NotStarted => {
                let mut text = format!("No timed Pomodoros yet on {date}.");
                if !day.warnings.is_empty() {
                    text.push_str(" Some rows need attention.");
                }
                text
            }
            _ => {
                let mut text = format!("No timed Pomodoros on {date}.");
                if !day.warnings.is_empty() {
                    text.push_str(" Some rows need attention.");
                }
                text
            }
        };
    };
    let start = format_hhmm_colon(span.start);
    let end = format_hhmm_colon(span.end);
    let coverage = coverage_display(day)
        .map_or("–".to_string(), |percent| format!("{percent} percent"));
    let mut text = format!(
        "Day span {start} to {end}, {}: {} tracked, {coverage}; {} in {} gaps",
        format_long(span.minutes),
        format_long(day.tracked.minutes),
        format_long(day.gaps_minutes),
        day.gaps_count,
    );
    let mut largest: Option<(i64, i64, i64)> = None;
    for segment in &day.segments {
        if let Segment::Gap(gap) = segment
            && let Some(current) = largest
        {
            if (gap.minutes, -gap.start) > (current.2, -current.0) {
                largest = Some((gap.start, gap.end, gap.minutes));
            }
        } else if let Segment::Gap(gap) = segment {
            largest = Some((gap.start, gap.end, gap.minutes));
        }
    }
    if let Some((start, end, minutes)) = largest.filter(|gap| gap.2 > 0) {
        text.push_str(&format!(
            "; largest {} to {}, {}",
            format_hhmm_colon(start),
            format_hhmm_colon(end),
            format_long(minutes),
        ));
    }
    match &day.live {
        Some(LiveView::Running { since, minutes, .. }) => {
            text.push_str(&format!(
                "; running since {}, {} so far",
                format_hhmm_colon(*since),
                format_long(*minutes),
            ));
        }
        Some(LiveView::OpenGap { since, minutes, .. }) => {
            text.push_str(&format!(
                "; open gap {} since {}",
                format_long(*minutes),
                format_hhmm_colon(*since),
            ));
        }
        None => {}
    }
    if let Some(notes) = notes {
        let counted = notes.spoken_noted();
        if counted > 0 {
            text.push_str(&format!(
                "; {counted} {}",
                if counted == 1 {
                    "gap noted"
                } else {
                    "gaps noted"
                }
            ));
        }
    }
    if !day.warnings.is_empty() {
        text.push_str(" Some rows need attention.");
    }
    text.push('.');
    text
}

/// Typed shared writer for schema 1. Without notes this is byte-identical
/// to the pre-Gap-Notes block.
pub(crate) fn to_json_value(
    day: &DaySpan,
    as_of: Option<&str>,
    is_today: bool,
) -> Value {
    to_json_value_with_notes(day, as_of, is_today, None, None)
}

/// Schema-1 writer with an optional read-time join. `notes` is `Some`
/// only when the daily note has a real `## Gaps` section; empty arrays
/// and empty note lists are omitted. `start_now` is `Some` only for today's
/// `open_gap` agenda block; it is omitted otherwise to keep every other
/// producer byte-identical.
pub(crate) fn to_json_value_with_notes(
    day: &DaySpan,
    as_of: Option<&str>,
    is_today: bool,
    notes: Option<&Join>,
    start_now: Option<&Value>,
) -> Value {
    let mut root = Map::new();
    root.insert("version".to_string(), Value::from(1));
    root.insert(
        "date".to_string(),
        Value::from(day.date.format("%Y-%m-%d").to_string()),
    );
    if is_today && let Some(as_of) = as_of {
        root.insert("as_of".to_string(), Value::from(as_of.to_string()));
    }
    root.insert(
        "state".to_string(),
        Value::from(day.state.as_str().to_string()),
    );
    root.insert(
        "quality".to_string(),
        Value::from(day.quality.as_str().to_string()),
    );
    match day.span {
        Some(span) => {
            let mut value = Map::new();
            value.insert(
                "start".to_string(),
                Value::from(format_hhmm_colon(span.start)),
            );
            value.insert(
                "end".to_string(),
                Value::from(format_hhmm_colon(span.end)),
            );
            value.insert("minutes".to_string(), Value::from(span.minutes));
            root.insert("span".to_string(), Value::Object(value));
        }
        None => {
            root.insert("span".to_string(), Value::Null);
        }
    }
    let mut tracked = Map::new();
    tracked.insert("minutes".to_string(), Value::from(day.tracked.minutes));
    tracked.insert("worked".to_string(), Value::from(day.tracked.worked));
    tracked.insert("off_clock".to_string(), Value::from(day.tracked.off_clock));
    tracked.insert("overlap".to_string(), Value::from(day.tracked.overlap));
    root.insert("tracked".to_string(), Value::Object(tracked));
    let mut gaps = Map::new();
    gaps.insert("minutes".to_string(), Value::from(day.gaps_minutes));
    gaps.insert(
        "count".to_string(),
        Value::from(i64::try_from(day.gaps_count).unwrap_or(i64::MAX)),
    );
    gaps.insert(
        "numbered".to_string(),
        Value::from(i64::try_from(day.gaps_numbered).unwrap_or(i64::MAX)),
    );
    root.insert("gaps".to_string(), Value::Object(gaps));
    match day.coverage_bp {
        Some(bp) => {
            root.insert("coverage_bp".to_string(), Value::from(i64::from(bp)));
        }
        None => {
            root.insert("coverage_bp".to_string(), Value::Null);
        }
    }

    let mut segments = Vec::new();
    for segment in &day.segments {
        match segment {
            Segment::Session(session) => {
                let mut value = Map::new();
                value.insert(
                    "kind".to_string(),
                    Value::from("session".to_string()),
                );
                value.insert(
                    "start".to_string(),
                    Value::from(format_hhmm_colon(session.start)),
                );
                value.insert(
                    "end".to_string(),
                    Value::from(format_hhmm_colon(session.end)),
                );
                value.insert(
                    "minutes".to_string(),
                    Value::from(session.minutes),
                );
                value.insert(
                    "clock".to_string(),
                    Value::from(match session.clock {
                        super::adapter::RowClock::Worked => "worked",
                        super::adapter::RowClock::OffClock => "off_clock",
                    }),
                );
                match &session.name {
                    Some(name) => {
                        value.insert(
                            "name".to_string(),
                            Value::from(name.clone()),
                        );
                    }
                    None => {
                        value.insert("name".to_string(), Value::Null);
                    }
                }
                value.insert(
                    "line".to_string(),
                    Value::from(i64::try_from(session.line).unwrap_or(0)),
                );
                match &session.hue {
                    Some(hue) => {
                        value.insert(
                            "hue".to_string(),
                            Value::from(hue.clone()),
                        );
                    }
                    None => {
                        value.insert("hue".to_string(), Value::Null);
                    }
                }
                if let Some(root_name) = &session.root {
                    value.insert(
                        "root".to_string(),
                        Value::from(root_name.clone()),
                    );
                }
                if let Some(session_type) = &session.session_type {
                    value.insert(
                        "type".to_string(),
                        Value::from(session_type.clone()),
                    );
                }
                if session.running {
                    value.insert("running".to_string(), Value::from(true));
                }
                segments.push(Value::Object(value));
            }
            Segment::Gap(gap) => {
                let mut value = Map::new();
                value
                    .insert("kind".to_string(), Value::from("gap".to_string()));
                value.insert(
                    "start".to_string(),
                    Value::from(format_hhmm_colon(gap.start)),
                );
                value.insert(
                    "end".to_string(),
                    Value::from(format_hhmm_colon(gap.end)),
                );
                value.insert("minutes".to_string(), Value::from(gap.minutes));
                if let Some(rank) = gap.rank {
                    value.insert(
                        "rank".to_string(),
                        Value::from(i64::from(rank)),
                    );
                }
                if let Some(segment) = &gap.segment {
                    value.insert(
                        "segment".to_string(),
                        Value::from(segment.clone()),
                    );
                }
                value.insert("labelled".to_string(), Value::from(gap.labelled));
                if let Some(fill) = &gap.fill {
                    value.insert("fill".to_string(), Value::from(fill.clone()));
                }
                if let Some(notes) = notes {
                    let attached = notes.notes_for_gap(gap.start, gap.end);
                    if !attached.is_empty() {
                        value.insert(
                            "notes".to_string(),
                            Value::Array(
                                attached
                                    .iter()
                                    .map(attached_note_value)
                                    .collect(),
                            ),
                        );
                    }
                }
                segments.push(Value::Object(value));
            }
        }
    }
    root.insert("segments".to_string(), Value::Array(segments));

    if let Some(live) = &day.live {
        let mut value = Map::new();
        match live {
            LiveView::Running {
                since,
                minutes,
                line,
            } => {
                value.insert(
                    "kind".to_string(),
                    Value::from("running".to_string()),
                );
                value.insert(
                    "since".to_string(),
                    Value::from(format_hhmm_colon(*since)),
                );
                value.insert("minutes".to_string(), Value::from(*minutes));
                value.insert(
                    "line".to_string(),
                    Value::from(i64::try_from(*line).unwrap_or(0)),
                );
            }
            LiveView::OpenGap {
                since,
                minutes,
                fill,
            } => {
                value.insert(
                    "kind".to_string(),
                    Value::from("open_gap".to_string()),
                );
                value.insert(
                    "since".to_string(),
                    Value::from(format_hhmm_colon(*since)),
                );
                value.insert("minutes".to_string(), Value::from(*minutes));
                if let Some(fill) = fill {
                    value.insert("fill".to_string(), Value::from(fill.clone()));
                }
            }
        }
        if let Some(notes) = notes
            && !notes.live.is_empty()
        {
            value.insert(
                "notes".to_string(),
                Value::Array(
                    notes.live.iter().map(attached_note_value).collect(),
                ),
            );
        }
        root.insert("live".to_string(), Value::Object(value));
    }

    let display_span = day
        .span
        .map_or("–".to_string(), |span| format_minutes(span.minutes));
    let display_tracked = day
        .span
        .map_or("–".to_string(), |_| format_minutes(day.tracked.minutes));
    let display_gaps = day
        .span
        .map_or("–".to_string(), |_| format_minutes(day.gaps_minutes));
    let display_open =
        day.live
            .as_ref()
            .map_or("–".to_string(), |live| match live {
                LiveView::Running { minutes, .. }
                | LiveView::OpenGap { minutes, .. } => format_minutes(*minutes),
            });
    let display_coverage = coverage_display(day)
        .map_or("–".to_string(), |percent| format!("{percent}%"));
    let mut display = Map::new();
    display.insert("span".to_string(), Value::from(display_span));
    display.insert("tracked".to_string(), Value::from(display_tracked));
    display.insert("gaps".to_string(), Value::from(display_gaps));
    display.insert("open".to_string(), Value::from(display_open));
    display.insert("coverage".to_string(), Value::from(display_coverage));
    display.insert("summary".to_string(), Value::from(summary_for(day, notes)));
    if let Some(hint) = open_hint(day) {
        display.insert("open_hint".to_string(), Value::from(hint));
    }
    root.insert("display".to_string(), Value::Object(display));

    let warnings: Vec<Value> = day
        .warnings
        .iter()
        .map(|warning| {
            let mut value = Map::new();
            value.insert(
                "code".to_string(),
                Value::from(warning.code.as_str().to_string()),
            );
            match warning.line {
                Some(line) => {
                    value.insert(
                        "line".to_string(),
                        Value::from(i64::try_from(line).unwrap_or(0)),
                    );
                }
                None => {
                    value.insert("line".to_string(), Value::Null);
                }
            }
            value.insert(
                "message".to_string(),
                Value::from(warning.message.clone()),
            );
            Value::Object(value)
        })
        .collect();
    root.insert("warnings".to_string(), Value::Array(warnings));

    if let Some(notes) = notes {
        root.insert("gap_notes".to_string(), gap_notes_value(day, notes));
    }

    if let Some(start_now) = start_now {
        root.insert("start_now".to_string(), start_now.clone());
    }

    Value::Object(root)
}

fn attached_note_value(note: &AttachedNote) -> Value {
    let mut value = Map::new();
    value.insert("at".to_string(), Value::from(format_hhmm_colon(note.at)));
    value.insert("text".to_string(), Value::from(note.text.clone()));
    value.insert(
        "line".to_string(),
        Value::from(i64::try_from(note.line).unwrap_or(0)),
    );
    value.insert(
        "start".to_string(),
        Value::from(format_hhmm_colon(note.start)),
    );
    value.insert("end".to_string(), Value::from(format_hhmm_colon(note.end)));
    value.insert("minutes".to_string(), Value::from(note.minutes));
    Value::Object(value)
}

fn covered_note_value(note: &CoveredNote) -> Value {
    let mut value = Map::new();
    value.insert("at".to_string(), Value::from(format_hhmm_colon(note.at)));
    value.insert("text".to_string(), Value::from(note.text.clone()));
    value.insert(
        "line".to_string(),
        Value::from(i64::try_from(note.line).unwrap_or(0)),
    );
    let mut session = Map::new();
    match &note.session_name {
        Some(name) => {
            session.insert("name".to_string(), Value::from(name.clone()));
        }
        None => {
            session.insert("name".to_string(), Value::Null);
        }
    }
    session.insert(
        "start".to_string(),
        Value::from(format_hhmm_colon(note.session_start)),
    );
    session.insert(
        "end".to_string(),
        Value::from(format_hhmm_colon(note.session_end)),
    );
    session.insert(
        "line".to_string(),
        Value::from(i64::try_from(note.session_line).unwrap_or(0)),
    );
    value.insert("session".to_string(), Value::Object(session));
    Value::Object(value)
}

fn outside_note_value(note: &OutsideNote) -> Value {
    let mut value = Map::new();
    value.insert("at".to_string(), Value::from(format_hhmm_colon(note.at)));
    value.insert("text".to_string(), Value::from(note.text.clone()));
    value.insert(
        "line".to_string(),
        Value::from(i64::try_from(note.line).unwrap_or(0)),
    );
    value.insert(
        "reason".to_string(),
        Value::from(note.reason.as_str().to_string()),
    );
    Value::Object(value)
}

fn warning_value(warning: &JoinWarning) -> Value {
    let mut value = Map::new();
    value.insert("code".to_string(), Value::from(warning.code.to_string()));
    value.insert(
        "line".to_string(),
        Value::from(i64::try_from(warning.line).unwrap_or(0)),
    );
    value.insert("message".to_string(), Value::from(warning.message.clone()));
    Value::Object(value)
}

fn gap_notes_value(day: &DaySpan, notes: &Join) -> Value {
    let mut value = Map::new();
    value.insert("noted".to_string(), Value::from(i64::from(notes.noted)));
    value.insert(
        "noteworthy".to_string(),
        Value::from(i64::from(notes.noteworthy)),
    );
    value.insert(
        "noted_minutes".to_string(),
        Value::from(notes.noted_minutes),
    );
    value.insert(
        "threshold_minutes".to_string(),
        Value::from(notes.threshold_minutes),
    );
    if !notes.empty.is_empty() {
        value.insert(
            "empty_count".to_string(),
            Value::from(i64::try_from(notes.empty.len()).unwrap_or(0)),
        );
        value.insert(
            "empty".to_string(),
            Value::Array(notes.empty.iter().map(empty_bullet_value).collect()),
        );
    }
    if !notes.stale_empty.is_empty() {
        value.insert(
            "stale_empty".to_string(),
            Value::Array(
                notes.stale_empty.iter().map(stale_empty_value).collect(),
            ),
        );
    }
    if !notes.covered.is_empty() {
        value.insert(
            "covered".to_string(),
            Value::Array(
                notes.covered.iter().map(covered_note_value).collect(),
            ),
        );
    }
    if !notes.outside.is_empty() {
        value.insert(
            "outside".to_string(),
            Value::Array(
                notes.outside.iter().map(outside_note_value).collect(),
            ),
        );
    }
    if !notes.warnings.is_empty() {
        value.insert(
            "warnings".to_string(),
            Value::Array(notes.warnings.iter().map(warning_value).collect()),
        );
    }
    let noted_display = format_minutes(notes.noted_minutes);
    let gaps_display = day
        .span
        .map_or_else(|| "–".to_string(), |_| format_minutes(day.gaps_minutes));
    let mut display = Map::new();
    let mut summary = format!(
        "◦ {} of {} noted · {noted_display} of {gaps_display}",
        notes.noted, notes.noteworthy
    );
    if !notes.empty.is_empty() {
        summary.push_str(&format!(" · {} needs note", notes.empty.len()));
    }
    display.insert("summary".to_string(), Value::from(summary));
    value.insert("display".to_string(), Value::Object(display));
    Value::Object(value)
}

fn empty_bullet_value(bullet: &EmptyBullet) -> Value {
    let mut value = Map::new();
    value.insert("at".to_string(), Value::from(format_hhmm_colon(bullet.at)));
    value.insert(
        "line".to_string(),
        Value::from(i64::try_from(bullet.line).unwrap_or(0)),
    );
    value.insert(
        "start".to_string(),
        Value::from(format_hhmm_colon(bullet.start)),
    );
    value.insert(
        "end".to_string(),
        Value::from(format_hhmm_colon(bullet.end)),
    );
    value.insert("minutes".to_string(), Value::from(bullet.minutes));
    Value::Object(value)
}

fn stale_empty_value(bullet: &StaleEmpty) -> Value {
    let mut value = Map::new();
    value.insert("at".to_string(), Value::from(format_hhmm_colon(bullet.at)));
    value.insert(
        "line".to_string(),
        Value::from(i64::try_from(bullet.line).unwrap_or(0)),
    );
    value.insert(
        "reason".to_string(),
        Value::from(bullet.reason.as_str().to_string()),
    );
    Value::Object(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::day_span::adapter::RowClock;
    use crate::native::day_span::compute::{
        GapInfo, Quality, SessionInfo, SpanInfo, State, TrackedInfo,
    };
    use chrono::NaiveDate;

    fn empty_day() -> DaySpan {
        DaySpan {
            date: NaiveDate::from_ymd_opt(2026, 11, 29).expect("date"),
            state: State::NoSpan,
            quality: Quality::Ok,
            span: None,
            tracked: TrackedInfo::default(),
            gaps_minutes: 0,
            gaps_count: 0,
            gaps_numbered: 0,
            coverage_bp: None,
            segments: Vec::new(),
            live: None,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn missing_values_display_dash() {
        let value = to_json_value(&empty_day(), None, false);
        assert_eq!(value["span"], Value::Null);
        assert_eq!(value["display"]["span"], "–");
        assert_eq!(value["display"]["coverage"], "–");
    }

    #[test]
    fn span_end_of_day_renders_24h00() {
        let mut day = empty_day();
        day.span = Some(SpanInfo {
            start: 1320,
            end: 1440,
            minutes: 120,
        });
        day.tracked = TrackedInfo {
            minutes: 60,
            worked: 60,
            off_clock: 0,
            overlap: 0,
        };
        day.gaps_minutes = 60;
        day.gaps_count = 1;
        day.gaps_numbered = 1;
        day.coverage_bp = Some(5000);
        day.segments = vec![Segment::Session(SessionInfo {
            start: 1320,
            end: 1440,
            minutes: 120,
            clock: RowClock::Worked,
            name: Some("LATE".to_string()),
            line: 2,
            hue: None,
            root: None,
            session_type: None,
            running: false,
        })];
        let value = to_json_value(&day, None, false);
        assert_eq!(value["span"]["end"], "24:00");
        assert_eq!(value["display"]["coverage"], "50%");
        assert!(value.get("live").is_none());
        assert!(value
            .get("display")
            .and_then(|display| display.get("open_hint"))
            .is_none());
    }

    #[test]
    fn coverage_display_clamps_below_100_and_above_0() {
        let mut day = empty_day();
        day.span = Some(SpanInfo {
            start: 480,
            end: 540,
            minutes: 60,
        });
        day.tracked = TrackedInfo {
            minutes: 59,
            worked: 59,
            off_clock: 0,
            overlap: 0,
        };
        day.gaps_minutes = 1;
        day.gaps_count = 1;
        day.gaps_numbered = 0;
        day.coverage_bp = Some(9999);
        let value = to_json_value(&day, None, false);
        assert_eq!(value["display"]["coverage"], "99%");

        let mut thin = empty_day();
        thin.span = Some(SpanInfo {
            start: 480,
            end: 1440,
            minutes: 960,
        });
        thin.tracked = TrackedInfo {
            minutes: 1,
            worked: 1,
            off_clock: 0,
            overlap: 0,
        };
        thin.gaps_minutes = 959;
        thin.coverage_bp = Some(10);
        let thin_value = to_json_value(&thin, None, false);
        assert_eq!(thin_value["display"]["coverage"], "1%");
    }

    #[test]
    fn gap_segments_omit_rank_and_segment_for_slivers() {
        let mut day = empty_day();
        day.span = Some(SpanInfo {
            start: 480,
            end: 510,
            minutes: 30,
        });
        day.tracked = TrackedInfo {
            minutes: 28,
            worked: 28,
            off_clock: 0,
            overlap: 0,
        };
        day.gaps_minutes = 2;
        day.gaps_count = 1;
        day.coverage_bp = Some(9333);
        day.segments = vec![Segment::Gap(GapInfo {
            start: 500,
            end: 502,
            minutes: 2,
            rank: None,
            segment: None,
            labelled: false,
            fill: None,
        })];
        let value = to_json_value(&day, None, false);
        let gap = &value["segments"][0];
        assert!(gap.get("rank").is_none());
        assert!(gap.get("segment").is_none());
        assert!(gap.get("fill").is_none());
        assert_eq!(gap["labelled"], false);
    }

    fn open_gap_day(minutes: i64, fill: Option<&str>) -> DaySpan {
        let mut day = empty_day();
        day.state = State::OpenGap;
        day.span = Some(SpanInfo {
            start: 480,
            end: 510,
            minutes: 30,
        });
        day.tracked = TrackedInfo {
            minutes: 30,
            worked: 30,
            off_clock: 0,
            overlap: 0,
        };
        day.coverage_bp = Some(10000);
        day.live = Some(LiveView::OpenGap {
            since: 510,
            minutes,
            fill: fill.map(str::to_string),
        });
        day
    }

    #[test]
    fn open_hint_starts_at_fifteen_minutes_and_needs_a_fill() {
        let at = to_json_value(&open_gap_day(15, Some("x=~0830")), None, true);
        assert_eq!(at["live"]["fill"], "x=~0830");
        assert_eq!(at["display"]["open_hint"], "x=~0830 fills it");
        let below =
            to_json_value(&open_gap_day(14, Some("x=~0830")), None, true);
        assert_eq!(below["live"]["fill"], "x=~0830");
        assert!(below["display"].get("open_hint").is_none());
        let unfillable = to_json_value(&open_gap_day(40, None), None, true);
        assert!(unfillable["live"].get("fill").is_none());
        assert!(unfillable["display"].get("open_hint").is_none());
    }

    #[test]
    fn running_live_never_carries_fill_or_hint() {
        let mut day = open_gap_day(40, Some("x=~0830"));
        day.state = State::Running;
        day.live = Some(LiveView::Running {
            since: 510,
            minutes: 40,
            line: 3,
        });
        let value = to_json_value(&day, None, true);
        assert!(value["live"].get("fill").is_none());
        assert!(value["display"].get("open_hint").is_none());
    }

    #[test]
    fn notes_argument_none_matches_to_json_value() {
        let day = open_gap_day(40, Some("x=~0830"));
        let plain =
            to_json_value(&day, Some("2026-11-29T08:30:00-05:00"), true);
        let wrapped = to_json_value_with_notes(
            &day,
            Some("2026-11-29T08:30:00-05:00"),
            true,
            None,
            None,
        );
        assert_eq!(plain, wrapped);
        assert!(plain.get("gap_notes").is_none());
        assert!(plain["live"].get("notes").is_none());
    }
}
