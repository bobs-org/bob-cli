//! Shared half-open interval primitive for ledger time ranges.
//!
//! One parser returns raw `(start, end)` minutes with the overnight wrap
//! applied (`end += 1440` only when `end < start`). Equal endpoints occupy
//! no time. Day clipping stays with the caller, never inside this parser.

/// Parse a ledger range into raw half-open minutes.
///
/// Accepts compact `HHMM-HHMM` and colon-separated `HH:MM-HH:MM` forms
/// with surrounding spaces or tabs. Returns `None` for malformed input
/// or out-of-range hours/minutes without slicing non-ASCII boundaries.
pub(crate) fn parse_interval(range: &str) -> Option<(i64, i64)> {
    let (start_text, end_text) = range.split_once('-')?;
    let start = parse_hhmm_part(start_text.trim_matches([' ', '\t']))?;
    let end = parse_hhmm_part(end_text.trim_matches([' ', '\t']))?;
    let end = if end < start { end + 1440 } else { end };
    Some((start, end))
}

/// Parse a compact `HHMM` or colon-separated `HH:MM` clock.
pub(crate) fn parse_hhmm(text: &str) -> Option<i64> {
    parse_hhmm_part(text)
}

/// Format minutes from midnight as compact `HHMM`. `1440` is `0000`.
pub(crate) fn format_hhmm(minutes: i64) -> String {
    let minutes = minutes.clamp(0, 1440);
    if minutes == 1440 {
        "0000".to_string()
    } else {
        format!("{:02}{:02}", minutes / 60, minutes % 60)
    }
}

fn parse_hhmm_part(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() == 5
        && bytes[2] == b':'
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
    {
        let hour = i64::from(bytes[0] - b'0') * 10 + i64::from(bytes[1] - b'0');
        let minute =
            i64::from(bytes[3] - b'0') * 10 + i64::from(bytes[4] - b'0');
        if hour > 23 || minute > 59 {
            return None;
        }
        return Some(hour * 60 + minute);
    }
    if bytes.len() == 4 && bytes.iter().all(|byte| byte.is_ascii_digit()) {
        let hour = i64::from(bytes[0] - b'0') * 10 + i64::from(bytes[1] - b'0');
        let minute =
            i64::from(bytes[2] - b'0') * 10 + i64::from(bytes[3] - b'0');
        if hour > 23 || minute > 59 {
            return None;
        }
        return Some(hour * 60 + minute);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compact_colon_and_overnight_forms() {
        assert_eq!(parse_interval("0800-0825"), Some((480, 505)));
        assert_eq!(parse_interval("08:00 - 08:25"), Some((480, 505)));
        assert_eq!(parse_interval("0800 - 0825"), Some((480, 505)));
        assert_eq!(parse_interval("2200-0100"), Some((1320, 1500)));
        assert_eq!(parse_interval("22:00-01:00"), Some((1320, 1500)));
    }

    #[test]
    fn equal_endpoints_occupy_no_time() {
        assert_eq!(parse_interval("0900-0900"), Some((540, 540)));
        assert_eq!(parse_interval("09:00-09:00"), Some((540, 540)));
    }

    #[test]
    fn rejects_invalid_hours_minutes_and_malformed_input() {
        assert_eq!(parse_interval("25:00-2600"), None);
        assert_eq!(parse_interval("nope"), None);
        assert_eq!(parse_interval("0800-0861"), None);
        assert_eq!(parse_interval("2400-0100"), None);
        assert_eq!(parse_interval("0800"), None);
        assert_eq!(parse_interval("0800-"), None);
        assert_eq!(parse_interval("-0830"), None);
        assert_eq!(parse_interval(""), None);
        // Non-ASCII input must not panic and must not parse.
        assert_eq!(parse_interval("０８００-０８２５"), None);
        assert_eq!(parse_interval("0800–0830"), None);
        assert_eq!(parse_interval("08 00-08 25"), None);
    }
}
