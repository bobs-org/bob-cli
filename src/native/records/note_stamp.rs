//! Shared record-note stamp grammar.
//!
//! Dated record notes carry the task-log minute as an italic lead:
//! `*YYYY-MM-DD HH:MM* — body`. Reuse
//! [`crate::native::task_log_stamp`] for formatting and validation; this
//! module adds only the record-note lead rules (canonical, date-colon
//! backdate, or plain).

use crate::native::task_log_stamp::parse_task_log_stamp;

/// How one first-level note text presents its lead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoteLead {
    /// Already `*STAMP* — body` with a valid minute and nonblank body.
    Canonical,
    /// A backdateable `YYYY-MM-DD: body` or `YYYY-MM-DD HH:MM: body` lead
    /// with a valid calendar date (and time, when present) and a nonblank
    /// body. The time defaults to `00:00` when the author typed a date only.
    DateColon {
        date: String,
        time: Option<String>,
        body: String,
    },
}

/// Classify one first-level note text. Anything that is neither canonical
/// nor a valid date-colon lead returns `None` and is stamped with the
/// write minute instead.
pub(crate) fn classify_note_text(text: &str) -> Option<NoteLead> {
    if let Some(canonical) = classify_canonical(text) {
        return Some(canonical);
    }
    classify_date_colon(text)
}

/// Stamp one first-level note text for a dated album. `stamp` is the
/// gesture's write minute (`YYYY-MM-DD HH:MM`, as produced by
/// [`crate::native::task_log_stamp::task_log_stamp`]).
pub(crate) fn stamp_note_text(text: &str, stamp: &str) -> String {
    match classify_note_text(text) {
        Some(NoteLead::Canonical) => text.to_owned(),
        Some(NoteLead::DateColon { date, time, body }) => {
            let time = time.as_deref().unwrap_or("00:00");
            format!("*{date} {time}* — {body}")
        }
        None => format!("*{stamp}* — {text}"),
    }
}

const EM_DASH_LEAD: &str = " — ";

fn classify_canonical(text: &str) -> Option<NoteLead> {
    let rest = text.strip_prefix('*')?;
    let stamp = rest.get(..16)?;
    if parse_task_log_stamp(stamp).is_some_and(|(_, time)| time.is_some()) {
        let after = rest.get(16..)?;
        let body = after.strip_prefix('*')?.strip_prefix(EM_DASH_LEAD)?;
        if !body.trim().is_empty() {
            return Some(NoteLead::Canonical);
        }
    }
    None
}

fn classify_date_colon(text: &str) -> Option<NoteLead> {
    // Minute form first: `YYYY-MM-DD HH:MM: body`.
    if let Some(stamp) = text.get(..16)
        && parse_task_log_stamp(stamp).is_some_and(|(_, time)| time.is_some())
        && let Some(body) = text.get(16..)?.strip_prefix(": ")
        && !body.trim().is_empty()
    {
        let (date, time) = stamp.split_at(10);
        return Some(NoteLead::DateColon {
            date: date.to_owned(),
            time: Some(time.trim_start().to_owned()),
            body: body.to_owned(),
        });
    }
    // Date-only form: `YYYY-MM-DD: body`.
    if let Some(date) = text.get(..10)
        && parse_task_log_stamp(date).is_some_and(|(_, time)| time.is_none())
        && let Some(body) = text.get(10..)?.strip_prefix(": ")
        && !body.trim().is_empty()
    {
        return Some(NoteLead::DateColon {
            date: date.to_owned(),
            time: None,
            body: body.to_owned(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_conformance_vectors() {
        let now = "2026-12-03 12:59";
        let cases = [
            (
                "Spicy tuna was great",
                "- *2026-12-03 12:59* — Spicy tuna was great",
            ),
            (
                "*2025-07-03 18:30* — Dinner",
                "- *2025-07-03 18:30* — Dinner",
            ),
            ("2025-07-03: Lunch", "- *2025-07-03 00:00* — Lunch"),
            ("2025-07-03 18:30: Dinner", "- *2025-07-03 18:30* — Dinner"),
            (
                "2025-02-30: Typo",
                "- *2026-12-03 12:59* — 2025-02-30: Typo",
            ),
            (
                "2025-07-03 24:10: Late",
                "- *2026-12-03 12:59* — 2025-07-03 24:10: Late",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(
                format!("- {}", stamp_note_text(input, now)),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn invalid_canonical_falls_back_to_the_write_minute() {
        assert_eq!(
            stamp_note_text("*2025-02-30 18:30* — Typo", "2026-12-03 12:59"),
            "*2026-12-03 12:59* — *2025-02-30 18:30* — Typo",
        );
        assert_eq!(
            stamp_note_text("*2026-11-08* — Dinner", "2026-12-03 12:59"),
            "*2026-12-03 12:59* — *2026-11-08* — Dinner",
        );
        assert_eq!(
            stamp_note_text("2025-07-03:", "2026-12-03 12:59"),
            "*2026-12-03 12:59* — 2025-07-03:",
        );
    }
}
