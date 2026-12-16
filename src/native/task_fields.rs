//! Shared Obsidian inline-field scanning for task lines.
//!
//! Task lines carry `[key:: value]` and `(key:: value)` fields anywhere on
//! the line, with any spacing around `::`. This is the same recognition the
//! `<ctrl+shift+enter>` toggle, `bob projects sync`, and the picker use.
//! The scanner generalizes the `scheduled` matching formerly owned by
//! `capture_task_toggle` so every consumer shares one implementation.

#![allow(dead_code)]

use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use regex::Regex;

/// Any `[key:: value]` or `(key:: value)` field, with the key matched
/// case-sensitively and any spacing allowed around `::`.
static INLINE_FIELD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\[([A-Za-z][A-Za-z0-9_-]*)\s*::\s*([^\]\n]*)\]|\(([A-Za-z][A-Za-z0-9_-]*)\s*::\s*([^)\n]*)\)",
    )
    .expect("valid inline field regex")
});

/// One recognized inline field on a task line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InlineField {
    /// Byte range of the whole field, delimiters included.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// Byte range of the trimmed value inside the field.
    pub(crate) value_start: usize,
    pub(crate) value_end: usize,
    /// Case-sensitive key, without delimiters or `::`.
    pub(crate) key: String,
    /// The trimmed value.
    pub(crate) value: String,
}

/// Every recognized `[key:: value]` / `(key:: value)` field on `line`.
pub(crate) fn all_inline_fields(line: &str) -> Vec<InlineField> {
    INLINE_FIELD_RE
        .captures_iter(line)
        .filter_map(|captures| {
            let whole = captures.get(0).expect("whole match");
            let (matched_key, raw) = captures
                .get(1)
                .and_then(|group| {
                    captures.get(2).map(|value| (group.as_str(), value))
                })
                .or_else(|| {
                    captures.get(3).and_then(|group| {
                        captures.get(4).map(|value| (group.as_str(), value))
                    })
                })?;
            let raw_text = raw.as_str();
            let leading = raw_text
                .len()
                .saturating_sub(raw_text.trim_start_matches([' ', '\t']).len());
            let trimmed = raw_text.trim_start_matches([' ', '\t']);
            let trailing = trimmed
                .len()
                .saturating_sub(trimmed.trim_end_matches([' ', '\t']).len());
            let value_start = raw.start() + leading;
            let value_end = raw.end() - trailing;
            Some(InlineField {
                start: whole.start(),
                end: whole.end(),
                value_start,
                value_end,
                key: matched_key.to_string(),
                value: line[value_start..value_end].to_string(),
            })
        })
        .collect()
}

/// Every `key` field on `line`, in line order.
pub(crate) fn inline_fields(line: &str, key: &str) -> Vec<InlineField> {
    all_inline_fields(line)
        .into_iter()
        .filter(|field| field.key == key)
        .collect()
}

/// Whether `line` carries any field named by `keys`.
pub(crate) fn has_any_field(line: &str, keys: &[&str]) -> bool {
    all_inline_fields(line)
        .iter()
        .any(|field| keys.contains(&field.key.as_str()))
}

/// Per-occurrence companions the spawn strips and that must not leak onto
/// an open recurring row: `[fresh::]`, `[keeps::]`, `[unblocked::]`, and
/// `[created_at::]`. `bob task tidy` removes them; `recurring_stale_fields`
/// reports them.
pub(crate) const RECURRING_STALE_FIELDS: &[&str] =
    &["fresh", "keeps", "unblocked", "created_at"];

/// The subset of [`RECURRING_STALE_FIELDS`] present on `line`, in that
/// order, so lints and tidy reports name the same keys.
pub(crate) fn present_fields<'a>(line: &str, keys: &[&'a str]) -> Vec<&'a str> {
    keys.iter()
        .copied()
        .filter(|key| !inline_fields(line, key).is_empty())
        .collect()
}

/// A strict `YYYY-MM-DD` calendar date; anything else (including
/// out-of-range months and days) is `None`.
pub(crate) fn parse_strict_calendar_date(value: &str) -> Option<NaiveDate> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let all_digits = |range: std::ops::Range<usize>| {
        bytes[range].iter().all(u8::is_ascii_digit)
    };
    if !all_digits(0..4) || !all_digits(5..7) || !all_digits(8..10) {
        return None;
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()
}

/// Format a date as `YYYY-MM-DD`.
pub(crate) fn format_calendar_date(date: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

/// A strict `YYYY-MM-DDTHH:MM` local minute (the `created_at` /
/// `closed_at` companion value in `docs/task-instants.md`): 16 bytes,
/// zero-padded, a capital `T`, hour `00`–`23`, minute `00`–`59`, and a
/// valid calendar date. Seconds, offsets, and padding are rejected.
/// `T00:00` is real midnight, never a "no time" sentinel.
pub(crate) fn parse_strict_local_minute(value: &str) -> Option<NaiveDateTime> {
    let bytes = value.as_bytes();
    if bytes.len() != 16 || bytes[10] != b'T' || bytes[13] != b':' {
        return None;
    }
    let date = parse_strict_calendar_date(&value[..10])?;
    let two_digits = |index: usize| -> Option<u32> {
        let pair = bytes.get(index..index + 2)?;
        pair.iter()
            .all(u8::is_ascii_digit)
            .then(|| u32::from(pair[0] - b'0') * 10 + u32::from(pair[1] - b'0'))
    };
    let hour = two_digits(11)?;
    let minute = two_digits(14)?;
    date.and_hms_opt(hour, minute, 0)
}

/// Format a local minute as `YYYY-MM-DDTHH:MM`, truncating seconds.
pub(crate) fn format_local_minute(instant: NaiveDateTime) -> String {
    format!(
        "{}T{:02}:{:02}",
        format_calendar_date(instant.date()),
        instant.hour(),
        instant.minute()
    )
}

/// Canonical single-component theme name: trimmed, nonempty, no `+`,
/// and accepted by [`super::capture_pomodoros::canonicalize_pomodoro_name`].
pub(crate) fn canonical_theme_name(raw: &str) -> Option<String> {
    if raw.contains('+') {
        return None;
    }
    super::capture_pomodoros::canonicalize_pomodoro_name(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_bracket_and_paren_forms() {
        let line = "- [ ] A [priority:: high] (scheduled:: 2026-09-10) #task";
        let fields = inline_fields(line, "priority");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].value, "high");
        let scheduled = inline_fields(line, "scheduled");
        assert_eq!(scheduled.len(), 1);
        assert_eq!(scheduled[0].value, "2026-09-10");
    }

    #[test]
    fn matches_with_no_space_after_the_colons() {
        let line = "- [ ] A [scheduled::2026-09-10] #task";
        let fields = inline_fields(line, "scheduled");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].value, "2026-09-10");
        assert_eq!(
            &line[fields[0].start..fields[0].end],
            "[scheduled::2026-09-10]"
        );
        assert_eq!(
            &line[fields[0].value_start..fields[0].value_end],
            "2026-09-10"
        );
    }

    #[test]
    fn matches_with_spacing_around_the_colons() {
        let line = "- [ ] A [scheduled ::  2026-09-10 ] #task";
        let fields = inline_fields(line, "scheduled");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].value, "2026-09-10");
        assert_eq!(
            &line[fields[0].value_start..fields[0].value_end],
            "2026-09-10"
        );
    }

    #[test]
    fn reports_exact_byte_ranges() {
        let line = "- [ ] Do it [priority:: high] #task";
        let fields = inline_fields(line, "priority");
        assert_eq!(fields.len(), 1);
        let field = &fields[0];
        assert_eq!(&line[field.start..field.end], "[priority:: high]");
        assert_eq!(&line[field.value_start..field.value_end], "high");
        assert_eq!(field.start, 12);
        assert_eq!(field.end, 29);
        assert_eq!(field.value_start, 24);
        assert_eq!(field.value_end, 28);
    }

    #[test]
    fn reports_duplicate_fields_in_order() {
        let line = "- [ ] A [scheduled:: 2026-09-10] (scheduled:: 2026-09-11)";
        let fields = inline_fields(line, "scheduled");
        assert_eq!(
            fields
                .iter()
                .map(|field| field.value.as_str())
                .collect::<Vec<_>>(),
            vec!["2026-09-10", "2026-09-11"]
        );
        assert!(fields[0].end <= fields[1].start);
    }

    #[test]
    fn filters_by_key() {
        let line = "- [ ] A [priority:: high] [scheduled:: 2026-09-10]";
        assert_eq!(inline_fields(line, "due").len(), 0);
        assert_eq!(inline_fields(line, "priority").len(), 1);
        assert_eq!(inline_fields(line, "scheduled").len(), 1);
    }

    #[test]
    fn key_match_is_case_sensitive() {
        let line = "- [ ] A [Scheduled:: 2026-09-10]";
        assert_eq!(inline_fields(line, "scheduled").len(), 0);
        assert_eq!(inline_fields(line, "Scheduled").len(), 1);
    }

    #[test]
    fn has_any_field_checks_several_keys() {
        let line = "- [ ] A [due:: 2026-09-10] #task";
        assert!(has_any_field(line, &["due", "repeat"]));
        assert!(has_any_field(line, &["due"]));
        assert!(!has_any_field(line, &["repeat", "scheduled"]));
        assert!(!has_any_field(
            "- [ ] Plain #task",
            &["due", "repeat", "priority", "scheduled"]
        ));
    }

    #[test]
    fn strict_date_rejects_non_dates() {
        assert!(parse_strict_calendar_date("2026-09-10").is_some());
        assert!(parse_strict_calendar_date("2026-9-10").is_none());
        assert!(parse_strict_calendar_date("2026-13-10").is_none());
        assert!(parse_strict_calendar_date("2026-09-32").is_none());
        assert!(parse_strict_calendar_date("tomorrow").is_none());
        assert!(parse_strict_calendar_date(" 2026-09-10").is_none());
        assert!(parse_strict_calendar_date("2026-09-10 ").is_none());
    }

    #[test]
    fn strict_date_rejects_impossible_february() {
        assert!(parse_strict_calendar_date("2026-02-29").is_none());
        assert!(parse_strict_calendar_date("2024-02-29").is_some());
    }

    #[test]
    fn format_round_trips_through_strict_parse() {
        let date = parse_strict_calendar_date("2026-03-05").expect("valid");
        assert_eq!(format_calendar_date(date), "2026-03-05");
    }

    fn minute(value: &str) -> NaiveDateTime {
        parse_strict_local_minute(value).expect("valid minute")
    }

    #[test]
    fn strict_minute_round_trips() {
        for value in
            ["2026-12-14T19:15", "2026-12-14T00:00", "2024-02-29T23:59"]
        {
            assert_eq!(format_local_minute(minute(value)), value);
        }
    }

    #[test]
    fn strict_minute_rejects_every_other_shape() {
        for value in [
            "2026-12-14 19:15",
            "2026-12-14t19:15",
            "2026-12-14T19:15:05",
            "2026-12-14T7:15",
            "2026-12-14T07:5",
            "2026-12-14T24:00",
            "2026-12-14T19:60",
            "2026-02-29T19:15",
            "2026-02-30T19:15",
            "2026-12-14T19:15Z",
            "2026-12-14T19:15-05:00",
            " 2026-12-14T19:15",
            "2026-12-14T19:15 ",
            "2026-12-14T+1:15",
            "2026-12-14",
            "",
        ] {
            assert_eq!(parse_strict_local_minute(value), None, "{value:?}");
        }
    }

    #[test]
    fn format_truncates_seconds() {
        let instant = NaiveDate::from_ymd_opt(2026, 12, 14)
            .and_then(|date| date.and_hms_opt(19, 15, 59))
            .expect("valid instant");
        assert_eq!(format_local_minute(instant), "2026-12-14T19:15");
    }

    #[test]
    fn format_reads_the_bob_now_override() {
        use std::ffi::OsStr;

        use crate::native::env::{current_datetime, TestEnvGuard};

        let _env = TestEnvGuard::set(&[
            ("BOB_NOW", Some(OsStr::new("2026-12-14T19:15:42"))),
            ("DATE", None),
        ]);
        assert_eq!(format_local_minute(current_datetime()), "2026-12-14T19:15");
    }

    #[test]
    fn canonical_theme_name_accepts_a_single_component() {
        assert_eq!(canonical_theme_name(" write "), Some("WRITE".into()));
        assert_eq!(
            canonical_theme_name("Deep  Work"),
            Some("DEEP WORK".into())
        );
        assert_eq!(canonical_theme_name("BUILD + FIX"), None);
        assert_eq!(canonical_theme_name(""), None);
        assert_eq!(canonical_theme_name("+++"), None);
        assert_eq!(canonical_theme_name("??"), None);
    }

    #[test]
    fn all_inline_fields_reports_keys_and_spaced_separators() {
        let line =
            "- [ ] A [created :: 2026-10-28] (mood:: grumpy) [bad key:: x]";
        let fields = all_inline_fields(line);
        assert_eq!(
            fields
                .iter()
                .map(|field| field.key.as_str())
                .collect::<Vec<_>>(),
            vec!["created", "mood"]
        );
        assert_eq!(
            &line[fields[0].start..fields[0].end],
            "[created :: 2026-10-28]"
        );
        assert_eq!(fields[0].value, "2026-10-28");
        assert_eq!(inline_fields(line, "created").len(), 1);
        assert!(has_any_field(line, &["mood"]));
        assert!(!has_any_field(line, &["bad"]));
    }
}
