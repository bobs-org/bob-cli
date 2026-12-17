//! Bob's shorthand for recurrence rules, shared with the future `%r`
//! capture directive.
//!
//! Shorthand (case-insensitive, optional trailing `!` for `when done`):
//! `Nd`/`Nw`/`Nm`/`Ny` (`1d` is `every day`), weekday lists such as
//! `mon,fri` (`weekdays` for Monday to Friday), month ordinals such as
//! `1st`, `15th`, or `last`. Full Tasks English passes through unchanged.

use super::rule::{parse_rule, RuleError};

/// Normalize shorthand (or full Tasks English) to canonical Tasks English.
///
/// The Rust half of `api.taskRecur.normalizeShorthand`. The Task Card
/// Repeat stage calls the JS twin, and the shared vectors pin both. Capture
/// `%r` (a follow-up) is the first planned Rust caller.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn normalize_shorthand(input: &str) -> Result<String, RuleError> {
    let unsupported = || RuleError::Unsupported {
        text: input.trim().to_string(),
    };
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(unsupported());
    }
    let (core, bang) = trimmed
        .strip_suffix('!')
        .map(|stem| (stem.trim(), true))
        .unwrap_or((trimmed, false));
    if core.is_empty() {
        return Err(unsupported());
    }
    if let Some(canonical) = short_form(core) {
        let with_done = if bang {
            format!("{canonical} when done")
        } else {
            canonical
        };
        let rule = parse_rule(&with_done)?;
        return Ok(rule.canonical);
    }
    let rule = parse_rule(trimmed)?;
    if bang && !rule.canonical.ends_with(" when done") {
        return Ok(format!("{} when done", rule.canonical));
    }
    Ok(rule.canonical)
}

/// Expand one shorthand form to canonical Tasks English.
fn short_form(core: &str) -> Option<String> {
    let lower = core.to_ascii_lowercase();
    if let Some(canonical) = duration_shorthand(&lower) {
        return Some(canonical);
    }
    if lower == "weekdays" || lower == "weekday" {
        return Some("every weekday".to_string());
    }
    if lower == "last" {
        return Some("every month on the last".to_string());
    }
    if let Some(canonical) = ordinal_shorthand(&lower) {
        return Some(canonical);
    }
    weekday_list_shorthand(&lower)
}

/// `Nd`/`Nw`/`Nm`/`Ny` to Tasks English.
fn duration_shorthand(lower: &str) -> Option<String> {
    let (digits, unit) = lower.split_at(lower.len().saturating_sub(1));
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let count = digits.parse::<u32>().ok()?;
    if count == 0 {
        return None;
    }
    let single = count == 1;
    match unit {
        "d" => Some(if single {
            "every day".to_string()
        } else {
            format!("every {count} days")
        }),
        "w" => Some(if single {
            "every week".to_string()
        } else {
            format!("every {count} weeks")
        }),
        "m" => Some(if single {
            "every month".to_string()
        } else {
            format!("every {count} months")
        }),
        "y" => Some(if single {
            "every year".to_string()
        } else {
            format!("every {count} years")
        }),
        _ => None,
    }
}

/// `1st`/`15th` to `every month on the 1st`; any st/nd/rd/th suffix reads
/// leniently and the output carries the correct suffix.
fn ordinal_shorthand(lower: &str) -> Option<String> {
    for suffix in ["st", "nd", "rd", "th"] {
        if let Some(digits) = lower.strip_suffix(suffix) {
            if digits.is_empty()
                || !digits.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            let number = digits.parse::<u32>().ok()?;
            if !(1..=31).contains(&number) {
                return None;
            }
            let fixed = match number % 100 {
                11..=13 => "th",
                _ => match number % 10 {
                    1 => "st",
                    2 => "nd",
                    3 => "rd",
                    _ => "th",
                },
            };
            return Some(format!("every month on the {number}{fixed}"));
        }
    }
    None
}

/// `mon,fri` (commas or spaces, full names accepted) to a weekly rule.
fn weekday_list_shorthand(lower: &str) -> Option<String> {
    let mut days = Vec::new();
    for token in lower
        .split([',', ' ', '\t'])
        .filter(|part| !part.is_empty())
    {
        days.push(match token {
            "mon" | "monday" => "Monday",
            "tue" | "tues" | "tuesday" => "Tuesday",
            "wed" | "wednesday" => "Wednesday",
            "thu" | "thur" | "thurs" | "thursday" => "Thursday",
            "fri" | "friday" => "Friday",
            "sat" | "saturday" => "Saturday",
            "sun" | "sunday" => "Sunday",
            _ => return None,
        });
    }
    if days.is_empty() {
        return None;
    }
    Some(format!("every week on {}", days.join(", ")))
}
