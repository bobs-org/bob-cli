//! Mail facts behind the GMAIL review group (`docs/freshness.md` §4).
//!
//! An email task is a row wired to a mail note, and a reply is news by the
//! reply badge rule: both definitions live in `docs/mail-link-marks.md`.
//! This module applies them to one evaluated row and words the result. The
//! plugin twin is `gmailTasksClassify` in bob-ledger-tools; both run
//! `tests/fixtures/freshness_gmail/vectors.json`.

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};

use super::state::{Evaluated, FreshState, Lane, ReturnedBy};
use crate::native::{
    env as bob_env,
    gmail::{close_guard::predicate::MailNoteFacts, sync::hold::AWAITING_TAG},
};

/// One mail note a task row is wired to, with its sender safe to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MailWire {
    /// Vault-relative mail-note path.
    pub(crate) note: String,
    /// The sender, or `None` when the note names nobody.
    pub(crate) who: Option<String>,
    /// The mail note's `turn` is `yours`: they wrote last.
    pub(crate) yours: bool,
    /// The mail note's `turn_since`, exactly as written.
    pub(crate) turn_since: Option<String>,
}

impl MailWire {
    pub(crate) fn new(facts: MailNoteFacts) -> Self {
        Self {
            note: facts.note,
            who: sender(&facts.who),
            yours: facts.turn.as_deref() == Some("yours"),
            turn_since: facts.turn_since,
        }
    }

    /// When the turn began, or `None` when that is missing or unreadable.
    pub(crate) fn turn_at(&self) -> Option<DateTime<Utc>> {
        turn_instant(self.turn_since.as_deref()?)
    }

    /// The reply badge rule: they wrote last, after the row was confirmed.
    /// `turn_since` counts by the calendar date written in it. On the day of
    /// the stamp it is news only when the row was also unblocked today.
    fn is_newer_reply(
        &self,
        fresh: Option<NaiveDate>,
        unblocked: Option<NaiveDate>,
        today: NaiveDate,
    ) -> bool {
        if !self.yours {
            return false;
        }
        let Some(fresh) = fresh else {
            return true;
        };
        let written = self
            .turn_since
            .as_deref()
            .and_then(|text| text.trim().get(..10))
            .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok());
        written.is_some_and(|since| {
            since > fresh || (since == fresh && unblocked == Some(today))
        })
    }
}

/// Why a due row walks in GMAIL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MailReason {
    /// Never confirmed.
    New,
    /// Confirmed, and they have replied since.
    Replied,
    /// Confirmed and due again, with no newer reply.
    DueAgain,
}

/// The mail half of a GMAIL row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowMail {
    /// The wire that names the row: the first with a newer reply, else the
    /// first of all.
    pub(crate) wire: MailWire,
    pub(crate) reason: MailReason,
}

/// Why this wired row belongs in GMAIL, or `None` when it does not: a lane
/// row (null state) needs a newer reply.
pub(crate) fn classify(
    evaluated: &Evaluated,
    wires: &[MailWire],
    today: NaiveDate,
) -> Option<RowMail> {
    let reply = wires.iter().find(|wire| {
        wire.is_newer_reply(evaluated.fresh, evaluated.unblocked_on, today)
    });
    let reason = match evaluated.state {
        Some(FreshState::New) => MailReason::New,
        _ if reply.is_some() => MailReason::Replied,
        Some(FreshState::Resurfaced | FreshState::Rotten) => {
            MailReason::DueAgain
        }
        Some(FreshState::Fresh) | None => return None,
    };
    Some(RowMail {
        wire: reply.or(wires.first())?.clone(),
        reason,
    })
}

/// The words for a GMAIL row, to be joined by a separator: [`words`], then
/// `in NEXT` or `in WIP` on a lane row, because Alt+N applies there.
pub(crate) fn phrase(
    evaluated: &Evaluated,
    tags: &[String],
    today: NaiveDate,
    now: DateTime<Utc>,
) -> Vec<String> {
    let Some(mail) = &evaluated.mail else {
        return Vec::new();
    };
    let mut parts = words(evaluated, mail, tags, today, now);
    match evaluated.lane {
        Some(Lane::Next) => parts.push("in NEXT".to_string()),
        Some(Lane::Pending) => parts.push("in WIP".to_string()),
        Some(Lane::Ready) | None => {}
    }
    parts
}

/// Why an email task needs a look: `↩ Ada`, `9d`. `mail` comes from
/// [`classify`]; `evaluated.mail` stays empty for a reply outside GMAIL,
/// which the Gmail task indicator still counts.
pub(crate) fn words(
    evaluated: &Evaluated,
    mail: &RowMail,
    tags: &[String],
    today: NaiveDate,
    now: DateTime<Utc>,
) -> Vec<String> {
    let who = mail.wire.who.as_deref();
    let mut parts = Vec::new();
    match mail.reason {
        MailReason::Replied => {
            let age = mail.wire.turn_at().map(|at| age_label(at, now));
            match (who, age) {
                (Some(who), age) => {
                    parts.push(format!("↩ {who}"));
                    parts.extend(age);
                }
                (None, Some(age)) => parts.push(format!("↩ {age}")),
                (None, None) => parts.push("↩".to_string()),
            }
        }
        MailReason::New => parts.push("New".to_string()),
        MailReason::DueAgain => parts.push(due_again(evaluated, tags, today)),
    }
    if mail.reason != MailReason::Replied {
        parts.extend(who.map(str::to_string));
    }
    parts
}

fn due_again(
    evaluated: &Evaluated,
    tags: &[String],
    today: NaiveDate,
) -> String {
    if evaluated.state == Some(FreshState::Resurfaced) {
        let nudge = evaluated.returned_by == Some(ReturnedBy::Scheduled)
            && tags.iter().any(|tag| tag == AWAITING_TAG);
        let days = evaluated
            .due_on
            .map_or(0, |due| today.signed_duration_since(due).num_days());
        return match days {
            _ if nudge => "Follow-up due".to_string(),
            1.. => format!("Returned {days}d ago"),
            _ => "Returned today".to_string(),
        };
    }
    match evaluated.days_overdue {
        Some(days) if days > 0 => format!("Stale {days}d"),
        _ => "Stale".to_string(),
    }
}

/// A sender as plain text: the first line, without the control and
/// direction characters an email could smuggle in, and with `::` folded so
/// it never reads as an inline field.
fn sender(raw: &str) -> Option<String> {
    let line: String = raw
        .lines()
        .next()?
        .chars()
        .filter(|character| {
            !character.is_control()
                && !matches!(
                    character,
                    '\u{061c}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .collect();
    let line = line.replace("::", ":");
    let name = line.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// `turn_since` as an instant. Bob writes an offset; without one the time
/// is local, and a bare date is UTC midnight, as in the plugin.
fn turn_instant(raw: &str) -> Option<DateTime<Utc>> {
    let text = raw.trim().replacen(' ', "T", 1);
    if let Ok(instant) = DateTime::parse_from_rfc3339(&text) {
        return Some(instant.with_timezone(&Utc));
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(local) = NaiveDateTime::parse_from_str(&text, format) {
            return bob_env::local_datetime_to_utc(local);
        }
    }
    NaiveDate::parse_from_str(&text, "%Y-%m-%d")
        .ok()?
        .and_hms_opt(0, 0, 0)
        .map(|midnight| midnight.and_utc())
}

/// Time since `then`, rounded like the reply badge: `now`, `5m`, `2h`, `9d`.
fn age_label(then: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let millis = now.signed_duration_since(then).num_milliseconds().max(0);
    let minutes = (millis + 30_000) / 60_000;
    let hours = (minutes + 30) / 60;
    let days = (hours + 12) / 24;
    match (minutes, hours) {
        (0, _) => "now".to_string(),
        (1..60, _) => format!("{minutes}m"),
        (_, ..24) => format!("{hours}h"),
        _ => format!("{days}d"),
    }
}

#[cfg(test)]
#[path = "mail_tests.rs"]
mod mail_tests;
