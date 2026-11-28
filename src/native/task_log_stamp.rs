//! Shared task-log datetime stamps and Schedule lead parsing.

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

pub(crate) fn task_log_stamp(now: NaiveDateTime) -> String {
    now.format("%Y-%m-%d %H:%M").to_string()
}

/// Writers accept only the minute form so a date-only leftover from an
/// unconverted caller fails before it can land in a log.
pub(crate) fn require_minute_stamp(stamp: &str) -> &str {
    if parse_task_log_stamp(stamp).is_some_and(|(_, time)| time.is_some()) {
        stamp
    } else {
        panic!("task log stamp must be YYYY-MM-DD HH:MM, got {stamp:?}");
    }
}

/// Parsed date or minute stamp. The input grammar is deliberately narrower
/// than chrono's parser: only zero-padded ISO dates and local minutes qualify.
pub(crate) fn parse_task_log_stamp(
    value: &str,
) -> Option<(NaiveDate, Option<NaiveTime>)> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 && bytes.len() != 16 {
        return None;
    }
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 7) {
            continue;
        }
        if bytes.len() == 16 && index == 10 {
            if *byte != b' ' {
                return None;
            }
            continue;
        }
        if bytes.len() == 16 && matches!(index, 13) {
            if *byte != b':' {
                return None;
            }
            continue;
        }
        if !byte.is_ascii_digit() {
            return None;
        }
    }

    let date = NaiveDate::parse_from_str(&value[..10], "%Y-%m-%d").ok()?;
    let time = if bytes.len() == 16 {
        Some(NaiveTime::parse_from_str(&value[11..], "%H:%M").ok()?)
    } else {
        None
    };
    Some((date, time))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScheduleLogLead<'a> {
    /// Present only for the new `STAMP · TRANSITION` layout.
    pub(crate) stamp: Option<&'a str>,
    pub(crate) from: Option<&'a str>,
    pub(crate) to: Option<&'a str>,
}

/// Parse the chosen stamped Schedule layout and both legacy transition forms.
/// Invalid dates, extra arrows, and noncanonical stamps are rejected.
pub(crate) fn split_schedule_log_lead(
    value: &str,
) -> Option<ScheduleLogLead<'_>> {
    if let Some((stamp, transition)) = value.split_once(" · ")
        && parse_task_log_stamp(stamp).is_some_and(|(_, time)| time.is_some())
    {
        let (from, to) = parse_schedule_transition(transition)?;
        return Some(ScheduleLogLead {
            stamp: Some(stamp),
            from,
            to,
        });
    }

    if parse_task_log_stamp(value).is_some_and(|(_, time)| time.is_some()) {
        return Some(ScheduleLogLead {
            stamp: Some(value),
            from: None,
            to: None,
        });
    }

    let (from, to) = parse_schedule_transition(value)?;
    Some(ScheduleLogLead {
        stamp: None,
        from,
        to,
    })
}

fn parse_schedule_transition(
    value: &str,
) -> Option<(Option<&str>, Option<&str>)> {
    if let Some((from, to)) = value.split_once(" → ") {
        if to.contains('→') || !is_legacy_date(from) || !is_legacy_date(to) {
            return None;
        }
        Some((Some(from), Some(to)))
    } else if is_legacy_date(value) {
        Some((None, Some(value)))
    } else {
        None
    }
}

fn is_legacy_date(value: &str) -> bool {
    parse_task_log_stamp(value).is_some_and(|(_, time)| time.is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, Timelike};

    #[test]
    fn formatter_uses_zero_padded_local_minute_precision() {
        let cases = [
            ((2026, 11, 1, 14, 32, 59), "2026-11-01 14:32"),
            ((2026, 11, 1, 9, 5, 0), "2026-11-01 09:05"),
            ((2027, 1, 1, 0, 0, 0), "2027-01-01 00:00"),
        ];
        for ((year, month, day, hour, minute, second), expected) in cases {
            let now = NaiveDate::from_ymd_opt(year, month, day)
                .expect("valid date")
                .and_hms_opt(hour, minute, second)
                .expect("valid time");
            assert_eq!(task_log_stamp(now), expected);
        }
    }

    #[test]
    #[should_panic(expected = "task log stamp must be YYYY-MM-DD HH:MM")]
    fn writers_reject_a_date_only_stamp() {
        let _ = require_minute_stamp("2026-11-29");
    }

    #[test]
    fn stamp_reader_accepts_only_date_and_minute_forms() {
        let cases = [
            ("2026-10-25", Some((2026, 10, 25, None))),
            ("2026-11-28 14:32", Some((2026, 11, 28, Some((14, 32))))),
            ("2026-11-28 9:05", None),
            ("2026-11-28 14:32:10", None),
            ("2026-11-28T14:32", None),
            ("2026-02-30", None),
        ];
        for (input, expected) in cases {
            let actual = parse_task_log_stamp(input).map(|(date, time)| {
                (
                    date.year(),
                    date.month(),
                    date.day(),
                    time.map(|time| (time.hour(), time.minute())),
                )
            });
            assert_eq!(actual, expected, "{input}");
        }
    }

    #[test]
    fn schedule_reader_accepts_stamped_and_legacy_leads() {
        let cases = [
            (
                "2026-11-28 14:32 · 2026-11-18 → 2026-12-02",
                Some((
                    Some("2026-11-28 14:32"),
                    Some("2026-11-18"),
                    Some("2026-12-02"),
                )),
            ),
            (
                "2026-11-28 14:32 · 2026-12-01",
                Some((Some("2026-11-28 14:32"), None, Some("2026-12-01"))),
            ),
            (
                "2026-11-28 14:32",
                Some((Some("2026-11-28 14:32"), None, None)),
            ),
            (
                "2026-10-30 → 2026-11-18",
                Some((None, Some("2026-10-30"), Some("2026-11-18"))),
            ),
            ("2026-11-06", Some((None, None, Some("2026-11-06")))),
            ("2026-11-28 9:05 · 2026-11-06", None),
            ("2026-10-30 → 2026-11-18 → 2026-12-01", None),
        ];
        for (input, expected) in cases {
            let actual = split_schedule_log_lead(input)
                .map(|lead| (lead.stamp, lead.from, lead.to));
            assert_eq!(actual, expected, "{input}");
        }
    }
}
