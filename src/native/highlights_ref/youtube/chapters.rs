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
    let text = value.to_string();
    let pos = text.find(marker)?;
    // The chapter renderer list follows the marker; scan the next
    // 64 KiB for `{"startTimeText":{"simpleText":"1:23"},"title":...}`.
    let window = &text[pos..(pos + 64 * 1024).min(text.len())];
    let chapters = parse_macro_markers(window);
    (!chapters.is_empty()).then_some(chapters)
}

fn parse_macro_markers(window: &str) -> Vec<YoutubeChapter> {
    static TIME_RE: OnceLock<Regex> = OnceLock::new();
    let time_re = TIME_RE.get_or_init(|| {
        Regex::new(r#""simpleText":"([0-9]{1,2}:[0-9]{2}(?::[0-9]{2})?)""#)
            .expect("valid time regex")
    });
    // Titles ride alongside as `"title":{"runs":[{"text":"..."}]}` or
    // `"title":{"simpleText":"..."}`; take them in document order and
    // zip with the times in order.
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    let title_re = TITLE_RE.get_or_init(|| {
        Regex::new(r#""title":\{"(?:simpleText":"([^"]+)"|runs":\[\{"text":"([^"]+)")"#)
            .expect("valid title regex")
    });
    let times: Vec<u32> = time_re
        .captures_iter(window)
        .filter_map(|capture| parse_timestamp(&capture[1]))
        .collect();
    let titles: Vec<String> = title_re
        .captures_iter(window)
        .map(|capture| {
            capture
                .get(1)
                .or_else(|| capture.get(2))
                .map(|text| text.as_str().to_string())
                .unwrap_or_default()
        })
        .collect();
    let mut chapters = Vec::new();
    for (index, start_secs) in times.into_iter().enumerate() {
        let Some(title) = titles
            .get(index)
            .cloned()
            .filter(|title| !title.trim().is_empty())
        else {
            continue;
        };
        if chapters
            .last()
            .is_some_and(|last: &YoutubeChapter| last.start_secs >= start_secs)
        {
            continue;
        }
        chapters.push(YoutubeChapter {
            start_secs,
            title: title.trim().to_string(),
        });
    }
    chapters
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
