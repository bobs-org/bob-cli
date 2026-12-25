//! Agent facts behind the REVIEW review group (`docs/freshness.md` §4).
//!
//! A due PENDING row whose agent waits on Bryan walks in REVIEW. Which agent
//! waits is `walks::agents::waiting_on`'s answer. This module orders those
//! rows as `]a` does and words them. The machine name is `in_review`, because
//! `review` is already a group of the agent walk. Bob and bob-ledger-tools
//! both run `tests/fixtures/freshness_in_review/vectors.json`.

use std::cmp::{Ordering, Reverse};

use chrono::{DateTime, Utc};

use super::mail::note_instant;
use crate::native::walks::agents::WaitingAgent;

/// How far ahead an agent note's clock may run and still read as now.
const CLOCK_SKEW_MINUTES: i64 = 5;

/// Order of two waiting agents: the most urgent group, then the newest
/// `state_since`, with a missing or unreadable one last. Callers break ties
/// by path and line.
pub(super) fn compare(
    a: Option<&WaitingAgent>,
    b: Option<&WaitingAgent>,
) -> Ordering {
    let key = |agent: Option<&WaitingAgent>| {
        agent.map(|agent| (agent.group, Reverse(since(agent))))
    };
    key(a).cmp(&key(b))
}

/// Who waits and why, to be joined by a separator: `bob-cli-16i`,
/// `to review`, `9h`. The age is left out when the time is unusable.
pub(crate) fn words(agent: &WaitingAgent, now: DateTime<Utc>) -> Vec<String> {
    let mut parts = vec![agent.name.clone(), agent.group.words().to_string()];
    parts.extend(since(agent).and_then(|since| elapsed(since, now)));
    parts
}

fn since(agent: &WaitingAgent) -> Option<DateTime<Utc>> {
    note_instant(agent.since.as_deref()?)
}

/// Time since `then` as the agent chip prints it: `<1m`, `12m`, `2h 5m`,
/// `3d 4h`. `None` for a time in the future.
fn elapsed(then: DateTime<Utc>, now: DateTime<Utc>) -> Option<String> {
    let passed = now.signed_duration_since(then);
    if passed < -chrono::Duration::minutes(CLOCK_SKEW_MINUTES) {
        return None;
    }
    let minutes = passed.num_minutes().max(0);
    let (hours, days) = (minutes / 60, minutes / (24 * 60));
    let pair = |whole: i64, unit: &str, rest: i64, rest_unit: &str| {
        if rest == 0 {
            format!("{whole}{unit}")
        } else {
            format!("{whole}{unit} {rest}{rest_unit}")
        }
    };
    Some(match (days, hours, minutes) {
        (0, 0, 0) => "<1m".to_string(),
        (0, 0, _) => format!("{minutes}m"),
        (0, _, _) => pair(hours, "h", minutes % 60, "m"),
        _ => pair(days, "d", hours % 24, "h"),
    })
}

#[cfg(test)]
#[path = "in_review_tests.rs"]
mod in_review_tests;
