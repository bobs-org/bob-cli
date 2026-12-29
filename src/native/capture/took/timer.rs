//! Running timers and what `0` does while one is open.
//!
//! The dry-run offer and the settle step both read [`zero_plan`], so the
//! footer that Bryan saw and the write that follows name one destination.

use std::path::Path;

use chrono::{NaiveDateTime, Timelike};
use sha2::{Digest, Sha256};

use crate::native::{
    capture_pomodoros::{self, PomodoroState},
    day_span::adapter::{adapt_contents, SpanRow},
    pomodoro, task_status_hooks,
};

pub(super) fn minute_of_day(now: NaiveDateTime) -> i64 {
    i64::from(now.hour()) * 60 + i64::from(now.minute())
}

fn format_hhmm(minutes: i64) -> String {
    let wrapped = minutes.rem_euclid(1440);
    format!("{:02}{:02}", wrapped / 60, wrapped % 60)
}

/// True for an open row that started before the current minute. It stays
/// running after its planned end, until it is closed.
pub(super) fn is_running(row: &SpanRow, now_min: i64) -> bool {
    row.open
        && !row.canceled
        && !row.malformed
        && row.start < row.end
        && row.start < now_min
}

/// The running Pomodoro that `0` moves the link into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JoinTarget {
    /// Zero-based headline line.
    pub(super) entry_line: usize,
    pub(crate) name: Option<String>,
    /// Canonical `HHMM-HHMM` planned span.
    pub(crate) window: String,
}

/// What `0` does on one day's ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZeroPlan {
    /// `None` consumes the link.
    pub(crate) join: Option<JoinTarget>,
    pub(crate) label: String,
    /// Opaque digest of the disposition and destination.
    pub(crate) guard: String,
}

impl ZeroPlan {
    pub(crate) fn disposition(&self) -> &'static str {
        if self.join.is_some() {
            "joined"
        } else {
            "consumed"
        }
    }
}

/// Plan `0` for one day. `day_relative` is the vault-relative ledger path.
///
/// The destination is exactly the entry that ordinary retirement would pick,
/// and only when it is running. A future first timer is never skipped to find
/// another one, and a closed row is never a fallback: both consume instead.
pub(crate) fn zero_plan(
    day_relative: &Path,
    day_contents: &str,
    now: NaiveDateTime,
) -> ZeroPlan {
    let rows = adapt_contents(day_contents);
    let target = join_target(day_contents, &rows, minute_of_day(now));
    let day = day_relative.to_string_lossy().replace('\\', "/");
    let Some(join) = target else {
        return ZeroPlan {
            join: None,
            label: "no session".to_string(),
            guard: guard_digest(&["consumed", &day]),
        };
    };
    // Rows with the same name and span differ only by their order.
    let twin = rows
        .iter()
        .filter(|row| {
            row.open
                && row.line <= join.entry_line
                && row.name == join.name
                && window_of(row) == join.window
        })
        .count()
        .to_string();
    let guard = guard_digest(&[
        "joined",
        &day,
        join.name.as_deref().unwrap_or(""),
        &join.window,
        &twin,
    ]);
    let label = format!(
        "no new session \u{b7} joins {}",
        join_label(&join, day_contents)
    );
    ZeroPlan {
        join: Some(join),
        label,
        guard,
    }
}

fn join_target(
    day_contents: &str,
    rows: &[SpanRow],
    now_min: i64,
) -> Option<JoinTarget> {
    let lines = task_status_hooks::logical_lines(day_contents);
    let section = pomodoro::pomodoros_section_range(&lines)?;
    let model = task_status_hooks::scan_pomodoros(&lines, section);
    let entry = &model.entries[task_status_hooks::joinable_entry(&model)?];
    let row = rows.iter().find(|row| row.line == entry.line_index + 1)?;
    is_running(row, now_min).then(|| JoinTarget {
        entry_line: entry.line_index,
        name: row.name.clone().filter(|name| !name.trim().is_empty()),
        window: window_of(row),
    })
}

/// The name alone when only one open Pomodoro has it, else with its times.
fn join_label(join: &JoinTarget, day_contents: &str) -> String {
    let clock = display_window(&join.window);
    let Some(name) = join.name.as_deref() else {
        return clock;
    };
    let namesakes = capture_pomodoros::scan(day_contents)
        .entries
        .iter()
        .filter(|entry| {
            entry.state == PomodoroState::Open
                && entry
                    .name
                    .as_deref()
                    .is_some_and(|other| other.eq_ignore_ascii_case(name))
        })
        .count();
    if namesakes > 1 {
        format!("{name} {clock}")
    } else {
        name.to_string()
    }
}

fn window_of(row: &SpanRow) -> String {
    format!("{}-{}", format_hhmm(row.start), format_hhmm(row.end))
}

/// `1025-1050` as `10:25–10:50`.
pub(crate) fn display_window(window: &str) -> String {
    match window.split_once('-') {
        Some((start, end)) if start.len() == 4 && end.len() == 4 => format!(
            "{}:{}\u{2013}{}:{}",
            &start[..2],
            &start[2..],
            &end[..2],
            &end[2..]
        ),
        _ => window.to_string(),
    }
}

fn guard_digest(parts: &[&str]) -> String {
    let digest = Sha256::digest(parts.join("\n").as_bytes());
    hex::encode(&digest[..6])
}
