//! YouTube chapter extraction: creator `DESCRIPTION_CHAPTERS`,
//! `AUTO_CHAPTERS`, with a timestamp-line fallback over the plain
//! description.
//!
//! Never fails: no chapters is an empty list with source `"none"`.

use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

use super::YoutubeChapter;

/// Chapters plus their source label for `video.json`.
pub(crate) fn chapters_from_initial_data(
    value: &Value,
) -> (Vec<YoutubeChapter>, Option<String>) {
    if let Some(chapters) = chapters_at_path(value, "DESCRIPTION_CHAPTERS") {
        return (chapters, Some("description".to_string()));
    }
    if let Some(chapters) = chapters_at_path(value, "AUTO_CHAPTERS") {
        return (chapters, Some("auto".to_string()));
    }
    (Vec::new(), None)
}

fn chapters_at_path(
    value: &Value,
    marker: &str,
) -> Option<Vec<YoutubeChapter>> {
    let mut out = Vec::new();
    collect_marker_chapters(value, marker, &mut out);
    (!out.is_empty()).then_some(out)
}

fn collect_marker_chapters(
    value: &Value,
    marker: &str,
    out: &mut Vec<YoutubeChapter>,
) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_marker_chapters(item, marker, out);
            }
        }
        Value::Object(map) => {
            if let Some(markers) = map.get("markersMap")
                && let Some(arr) = markers.as_array()
            {
                for entry in arr {
                    // Some watch pages wrap the key and value in a marker.
                    let entry = entry.get("marker").unwrap_or(entry);
                    let key = entry
                        .get("key")
                        .or_else(|| entry.get("markerKey"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if key != marker {
                        continue;
                    }
                    if let Some(chapters) = entry
                        .get("value")
                        .and_then(|v| v.get("chapters"))
                        .and_then(Value::as_array)
                    {
                        for chapter_entry in chapters {
                            if let Some(chapter) =
                                parse_chapter_entry(chapter_entry)
                            {
                                if out.last().is_some_and(
                                    |last: &YoutubeChapter| {
                                        last.start_secs >= chapter.start_secs
                                    },
                                ) {
                                    continue;
                                }
                                out.push(chapter);
                            }
                        }
                        if !out.is_empty() {
                            return;
                        }
                    }
                }
            }
            for child in map.values() {
                if !out.is_empty() {
                    // Keep gathering only until the first matching markersMap
                    // yields chapters; other subtrees are still searched when
                    // empty so far.
                }
                collect_marker_chapters(child, marker, out);
                if !out.is_empty() {
                    return;
                }
            }
        }
        _ => {}
    }
}

fn parse_chapter_entry(entry: &Value) -> Option<YoutubeChapter> {
    let renderer = entry
        .get("chapterRenderer")
        .or_else(|| entry.get("macroMarkersListItemRenderer"))
        .unwrap_or(entry);
    let title = extract_title(renderer)?;
    let start_secs = extract_start_secs(renderer)?;
    let title = title.trim().to_string();
    (!title.is_empty()).then_some(YoutubeChapter { start_secs, title })
}

fn extract_title(renderer: &Value) -> Option<String> {
    let title = renderer.get("title")?;
    if let Some(simple) = title.get("simpleText").and_then(Value::as_str) {
        let trimmed = simple.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(runs) = title.get("runs").and_then(Value::as_array) {
        let joined: String = runs
            .iter()
            .filter_map(|run| run.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        let trimmed = joined.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

fn extract_start_secs(renderer: &Value) -> Option<u32> {
    if let Some(millis) = renderer.get("timeRangeStartMillis") {
        if let Some(n) = millis.as_u64() {
            return Some((n / 1000).min(u64::from(u32::MAX)) as u32);
        }
        if let Some(s) = millis.as_str()
            && let Ok(n) = s.trim().parse::<u64>()
        {
            return Some((n / 1000).min(u64::from(u32::MAX)) as u32);
        }
        if let Some(n) = millis.as_i64() {
            let n = u64::try_from(n).ok()?;
            return Some((n / 1000).min(u64::from(u32::MAX)) as u32);
        }
    }
    for key in ["startTimeText", "timeDescription"] {
        if let Some(obj) = renderer.get(key) {
            if let Some(simple) = obj.get("simpleText").and_then(Value::as_str)
                && let Some(secs) = parse_timestamp(simple)
            {
                return Some(secs);
            }
            if let Some(runs) = obj.get("runs").and_then(Value::as_array) {
                let joined: String = runs
                    .iter()
                    .filter_map(|run| run.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("");
                if let Some(secs) = parse_timestamp(&joined) {
                    return Some(secs);
                }
            }
        }
    }
    // Backward compatibility: fixtures that store the timestamp directly
    // as `simpleText` on the renderer.
    if let Some(simple) = renderer.get("simpleText").and_then(Value::as_str) {
        return parse_timestamp(simple);
    }
    None
}

/// Timestamp-line fallback: lines reading `[(]m:ss[)] [-–—:|] Title`
/// (or `h:mm:ss`), strictly increasing, first at most 10:00.
pub(crate) fn chapters_from_description(
    description: &str,
    duration_seconds: Option<u32>,
) -> Vec<YoutubeChapter> {
    static LINE_RE: OnceLock<Regex> = OnceLock::new();
    let line_re = LINE_RE.get_or_init(|| {
        Regex::new(
            r"(?m)^\s*\(?([0-9]{1,2}:[0-9]{2}(?::[0-9]{2})?)\)?\s*[-–—:|]?\s*(.+?)\s*$",
        )
        .expect("valid line regex")
    });
    let mut chapters = Vec::new();
    for capture in line_re.captures_iter(description) {
        let Some(start_secs) = parse_timestamp(&capture[1]) else {
            continue;
        };
        let title = capture[2].trim().to_string();
        if title.is_empty() {
            continue;
        }
        if chapters
            .last()
            .is_some_and(|last: &YoutubeChapter| last.start_secs >= start_secs)
        {
            continue;
        }
        if chapters.is_empty() && start_secs > 600 {
            continue;
        }
        if let Some(duration) = duration_seconds
            && start_secs >= duration
        {
            continue;
        }
        chapters.push(YoutubeChapter { start_secs, title });
    }
    // A chapter run needs at least three lines to count.
    if chapters.len() < 3 {
        Vec::new()
    } else {
        chapters
    }
}

pub(crate) fn parse_timestamp(raw: &str) -> Option<u32> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    match parts.as_slice() {
        [minutes, seconds] => {
            let minutes: u32 = minutes.parse().ok()?;
            let seconds: u32 = seconds.parse().ok()?;
            if seconds >= 60 {
                return None;
            }
            minutes.checked_mul(60)?.checked_add(seconds)
        }
        [hours, minutes, seconds] => {
            let hours: u32 = hours.parse().ok()?;
            let minutes: u32 = minutes.parse().ok()?;
            let seconds: u32 = seconds.parse().ok()?;
            if minutes >= 60 || seconds >= 60 {
                return None;
            }
            hours
                .checked_mul(3600)?
                .checked_add(minutes.checked_mul(60)?)?
                .checked_add(seconds)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_lines_need_three_strictly_increasing_runs() {
        let description = "Intro\n00:00 Intro\n01:23 Middle\n02:34 End\n";
        let chapters = chapters_from_description(description, Some(300));
        assert_eq!(chapters.len(), 3);
        assert_eq!(chapters[1].start_secs, 83);

        let short = "00:00 Intro\n01:23 Middle\n";
        assert!(chapters_from_description(short, Some(300)).is_empty());

        let late = "11:00 Late\n12:00 Later\n13:00 Latest\n";
        assert!(chapters_from_description(late, Some(1200)).is_empty());
    }

    #[test]
    fn timestamps_parse_minutes_and_hours() {
        assert_eq!(parse_timestamp("1:23"), Some(83));
        assert_eq!(parse_timestamp("1:02:03"), Some(3723));
        assert_eq!(parse_timestamp("1:99"), None);
    }
}
