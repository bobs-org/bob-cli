//! Shared note-stamp grammar.
//!
//! Dated notes carry the task-log minute as an italic lead:
//! `*YYYY-MM-DD HH:MM* — body` (human) or
//! `*YYYY-MM-DD HH:MM · 🤖 NAME* — body` (agent). Reuse
//! [`crate::native::task_log_stamp`] for formatting and validation; this
//! module adds the lead rules (canonical, date-colon, or plain) and
//! [`strip_note_stamp`] for readers that turn a stamped note into a task.
//!
//! [`stamp_task_note_text`] adds the birth-minute gate for notes filed on
//! an existing task (`docs/capture.md#task-note-stamps`): a plain note a
//! person writes in the minute the task's `created_at` records keeps no
//! automatic lead.

use chrono::{NaiveDateTime, Timelike};

use crate::native::task_instants::task_instants;
use crate::native::task_log_stamp::parse_task_log_stamp;

/// One gesture's write minute plus its optional agent signer. The minute and
/// the signer travel together so a gesture stamps every bullet with one
/// minute and one name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoteStamp<'a> {
    pub(crate) minute: &'a str,
    pub(crate) signer: Option<&'a str>,
}

impl<'a> NoteStamp<'a> {
    #[cfg(test)]
    pub(crate) fn human(minute: &'a str) -> Self {
        Self {
            minute,
            signer: None,
        }
    }
}

/// How one first-level note text presents its lead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoteLead {
    /// Already `*STAMP* — body` or `*STAMP · 🤖 NAME* — body` with a valid
    /// minute and nonblank body. The signer is the agent name, when present.
    Canonical { signer: Option<String> },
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

/// Stamp one first-level note text for a dated album. `minute` is the
/// gesture's write minute (`YYYY-MM-DD HH:MM`, as produced by
/// [`crate::native::task_log_stamp::task_log_stamp`]); `signer` is the
/// resolved agent name, when this run signs. An unsigned canonical lead
/// stays verbatim even on an agent run (no invention of provenance); a
/// signed lead is never signed twice.
pub(crate) fn stamp_note_text(
    text: &str,
    minute: &str,
    signer: Option<&str>,
) -> String {
    match classify_note_text(text) {
        Some(NoteLead::Canonical { .. }) => text.to_owned(),
        Some(NoteLead::DateColon { date, time, body }) => {
            let time = time.as_deref().unwrap_or("00:00");
            match signer {
                Some(name) => format!("*{date} {time} · 🤖 {name}* — {body}"),
                None => format!("*{date} {time}* — {body}"),
            }
        }
        None => match signer {
            Some(name) => format!("*{minute} · 🤖 {name}* — {text}"),
            None => format!("*{minute}* — {text}"),
        },
    }
}

/// The owning task's recorded birth minute: its valid `created_at`. A
/// legacy task, an invalid or misplaced companion, a recurring line, and a
/// non-task line all return `None` (`docs/task-instants.md` §Validity).
pub(crate) fn task_birth_minute(task_line: &str) -> Option<NaiveDateTime> {
    task_instants(task_line).created?.minute
}

/// True iff `minute`, the gesture's `YYYY-MM-DD HH:MM` write minute, is
/// exactly `birth`. The comparison is the full absolute minute, never the
/// day or the clock time alone, and an unknown birth never matches (it is
/// not `00:00`).
pub(crate) fn in_birth_minute(
    birth: Option<NaiveDateTime>,
    minute: &str,
) -> bool {
    matches!(
        parse_task_log_stamp(minute),
        Some((date, Some(time))) if is_birth_minute(birth, date.and_time(time))
    )
}

/// The one birth-minute comparison every gate shares (notes through
/// [`in_birth_minute`], requirements through
/// [`crate::native::req_instants::req_birth_stamp`]): true iff `minute` is
/// the same local minute as `birth`. Seconds never count, the comparison is
/// the full absolute minute (never the day or the clock time alone), and an
/// unknown birth never matches.
pub(crate) fn is_birth_minute(
    birth: Option<NaiveDateTime>,
    minute: NaiveDateTime,
) -> bool {
    birth.is_some_and(|birth| whole_minute(birth) == whole_minute(minute))
}

fn whole_minute(instant: NaiveDateTime) -> NaiveDateTime {
    instant
        .date()
        .and_hms_opt(instant.hour(), instant.minute(), 0)
        .unwrap_or(instant)
}

/// Stamp one first-level note filed on an existing task, through the
/// birth-minute gate. Callers apply the written-with-its-task exemption
/// first; then, in order:
///
/// 1. a date-colon backdate or an existing canonical lead keeps its
///    information, and an agent run signs (`signer`), exactly as
///    [`stamp_note_text`];
/// 2. a task with no valid `created_at` (`birth` is `None`) is stamped;
/// 3. a plain note written in the task's recorded birth minute stays as
///    typed;
/// 4. anything else is stamped with `minute`.
pub(crate) fn stamp_task_note_text(
    text: &str,
    minute: &str,
    signer: Option<&str>,
    birth: Option<NaiveDateTime>,
) -> String {
    if signer.is_none()
        && classify_note_text(text).is_none()
        && in_birth_minute(birth, minute)
    {
        return text.to_owned();
    }
    stamp_note_text(text, minute, signer)
}

/// Drop a canonical lead, signed or not, and leave anything else untouched.
/// Date-colon leads and malformed stamps stay; only
/// [`NoteLead::Canonical`] is removed.
pub(crate) fn strip_note_stamp(text: &str) -> &str {
    if !matches!(classify_note_text(text), Some(NoteLead::Canonical { .. })) {
        return text;
    }
    match text.find(EM_DASH_LEAD) {
        Some(index) => &text[index + EM_DASH_LEAD.len()..],
        None => text,
    }
}

const EM_DASH_LEAD: &str = " — ";
const SIGNER_SEP: &str = " · \u{1f916} ";

fn classify_canonical(text: &str) -> Option<NoteLead> {
    let rest = text.strip_prefix('*')?;
    let stamp = rest.get(..16)?;
    if parse_task_log_stamp(stamp).is_some_and(|(_, time)| time.is_some()) {
        let after = rest.get(16..)?;
        // Signed lead first: ` · 🤖 NAME* — body`.
        if let Some(signed) = after.strip_prefix(SIGNER_SEP)
            && let Some(star) = signed.find('*')
            && let (name, after_star) = signed.split_at(star)
            && crate::native::agent_signature::is_valid_agent_name(name)
            && let Some(body) =
                after_star.strip_prefix('*')?.strip_prefix(EM_DASH_LEAD)
            && !body.trim().is_empty()
        {
            return Some(NoteLead::Canonical {
                signer: Some(name.to_owned()),
            });
        }
        let body = after.strip_prefix('*')?.strip_prefix(EM_DASH_LEAD)?;
        if !body.trim().is_empty() {
            return Some(NoteLead::Canonical { signer: None });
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

    const MINUTE: &str = "2026-12-11 08:13";
    const NAME: &str = "research.91.grk";

    fn signed(body: &str) -> String {
        format!("*{MINUTE} · 🤖 {NAME}* — {body}")
    }

    #[test]
    fn writer_conformance_vectors() {
        let cases = [
            ("Spicy tuna", "*2026-12-11 08:13* — Spicy tuna".to_owned(), signed("Spicy tuna")),
            (
                "2025-07-03: Lunch",
                "*2025-07-03 00:00* — Lunch".to_owned(),
                "*2025-07-03 00:00 · 🤖 research.91.grk* — Lunch".to_owned(),
            ),
            (
                "2025-07-03 18:30: Dinner",
                "*2025-07-03 18:30* — Dinner".to_owned(),
                "*2025-07-03 18:30 · 🤖 research.91.grk* — Dinner".to_owned(),
            ),
            // Unsigned canonical input stays verbatim even on agent runs.
            (
                "*2025-07-03 18:30* — Dinner",
                "*2025-07-03 18:30* — Dinner".to_owned(),
                "*2025-07-03 18:30* — Dinner".to_owned(),
            ),
            // Signed canonical input is never signed twice.
            (
                "*2025-07-03 18:30 · 🤖 x.y.z* — Dinner",
                "*2025-07-03 18:30 · 🤖 x.y.z* — Dinner".to_owned(),
                "*2025-07-03 18:30 · 🤖 x.y.z* — Dinner".to_owned(),
            ),
            // Invalid leads take a fresh stamp; agent runs add the signer.
            (
                "*2025-02-30 18:30* — Typo",
                "*2026-12-11 08:13* — *2025-02-30 18:30* — Typo".to_owned(),
                "*2026-12-11 08:13 · 🤖 research.91.grk* — *2025-02-30 18:30* — Typo".to_owned(),
            ),
        ];
        for (input, human, agent) in cases {
            assert_eq!(stamp_note_text(input, MINUTE, None), human, "{input}");
            assert_eq!(
                stamp_note_text(input, MINUTE, Some(NAME)),
                agent,
                "{input}"
            );
        }
    }

    #[test]
    fn reader_accepts_signed_leads_and_rejects_malformed_interiors() {
        assert_eq!(
            classify_note_text("*2026-12-11 08:13* — body"),
            Some(NoteLead::Canonical { signer: None }),
        );
        assert_eq!(
            classify_note_text(
                "*2026-12-11 08:13 · 🤖 research.91.grk* — body"
            ),
            Some(NoteLead::Canonical {
                signer: Some("research.91.grk".to_owned()),
            }),
        );
        // Multibyte body right next to the dash still classifies.
        assert_eq!(
            classify_note_text("*2026-12-11 08:13 · 🤖 a.b* — é✅"),
            Some(NoteLead::Canonical {
                signer: Some("a.b".to_owned()),
            }),
        );
        // Malformed interiors stay non-canonical.
        for text in [
            "*2026-12-11 08:13 · research.91.grk* — body",
            "*2026-12-11 08:13 · 🤖 * — body",
            "*2026-12-11 08:13 · 🤖* — body",
            "*2026-12-11 08:13 · 🤖 1* — body",
            &format!("*2026-12-11 08:13 · 🤖 {}* — body", "a".repeat(65)),
            "*2026-12-11 08:13 · 🤖 a*b* — body",
            "*2026-12-11 08:13 · 🤖 research.91.grk* — ",
            "*2026-12-11 08:13 · 🤖 research.91.grk* —    ",
        ] {
            assert_eq!(
                classify_note_text(text),
                classify_date_colon(text),
                "malformed interior is not a lead: {text}"
            );
            assert!(
                classify_note_text(text).is_none_or(|lead| !matches!(
                    lead,
                    NoteLead::Canonical { .. }
                )),
                "malformed interior: {text}"
            );
        }
    }

    #[test]
    fn invalid_canonical_falls_back_to_the_write_minute() {
        assert_eq!(
            stamp_note_text(
                "*2025-02-30 18:30* — Typo",
                "2026-12-03 12:59",
                None
            ),
            "*2026-12-03 12:59* — *2025-02-30 18:30* — Typo",
        );
        assert_eq!(
            stamp_note_text("*2026-11-08* — Dinner", "2026-12-03 12:59", None),
            "*2026-12-03 12:59* — *2026-11-08* — Dinner",
        );
        assert_eq!(
            stamp_note_text("2025-07-03:", "2026-12-03 12:59", None),
            "*2026-12-03 12:59* — 2025-07-03:",
        );
    }

    #[test]
    fn shared_note_stamp_vectors() {
        let vectors: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/note_stamp/vectors.json"
        ))
        .expect("note_stamp vectors parse");
        let default_minute =
            vectors["minute"].as_str().expect("fixture minute");
        for case in vectors["cases"].as_array().expect("cases") {
            let id = case["id"].as_str().expect("case id");
            let op = case["op"].as_str().expect("case op");
            // `owner` cases pin how a note line in a document finds its
            // task. Only the plugins resolve a note's owner from its line
            // (the `o` / `O` note scaffold); capture names its owner by the
            // block ID or task ref it targets, so Rust has no line resolver
            // to run them against.
            if op == "owner" {
                continue;
            }
            let input = case["input"].as_str().expect("case input");
            let expect = case["expect"].as_str().expect("case expect");
            match op {
                "stamp" => {
                    let minute =
                        case["minute"].as_str().unwrap_or(default_minute);
                    let signer = case["signer"].as_str();
                    assert_eq!(
                        stamp_note_text(input, minute, signer),
                        expect,
                        "{id}"
                    );
                }
                "strip" => {
                    assert_eq!(strip_note_stamp(input), expect, "{id}");
                }
                "gate" => {
                    let minute =
                        case["minute"].as_str().unwrap_or(default_minute);
                    let signer = case["signer"].as_str();
                    let birth =
                        case["task"].as_str().and_then(task_birth_minute);
                    assert_eq!(
                        stamp_task_note_text(input, minute, signer, birth),
                        expect,
                        "{id}"
                    );
                }
                other => panic!("{id}: unknown op {other}"),
            }
        }
    }
}
