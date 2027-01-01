//! `bob agents capacity --day`: one local day across every machine.
//!
//! Each gateway serves the days SASE recorded (`GET /api/v1/capacity/days`).
//! Bob validates each reply and adds the machines up. A machine it cannot
//! trust adds nothing, and a number it cannot work out is `null`, never zero.
//!
//! Contract: `docs/agents.md#capacity-day`.

use std::collections::HashSet;

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::native::{config::AgentMachine, env as bob_env};

use super::{
    fetch::fetch_day_bodies,
    gauge::{self, Step},
    model::{FailureReason, CAPACITY_SCHEMA_VERSION},
    now_utc,
};

/// The share of a day a finished machine must have measured to be `ok`.
const MEASURED_SHARE_FLOOR: f64 = 0.75;

/// Slack for floating-point sums of measured seconds.
const SECONDS_EPS: f64 = 1e-3;

/// Whether the fleet's numbers for a day can be written down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DayStatus {
    Complete,
    Partial,
}

/// What one machine contributed to a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DayMachineStatus {
    /// A finished day with at least 75% of it measured.
    Ok,
    /// Unfinished, or measured for less than 75%. It still counts.
    Short,
    /// The machine answered without this day.
    Missing,
    /// No answer, or a reply Bob cannot trust.
    Unreachable,
}

impl DayMachineStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Short => "short",
            Self::Missing => "missing",
            Self::Unreachable => "unreachable",
        }
    }
}

/// One machine row of the day report.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct DayMachineRow {
    pub(crate) name: String,
    pub(crate) status: DayMachineStatus,
    pub(crate) percent: Option<u64>,
    /// Rounded down, so a `short` day never reads as `0.75`.
    pub(crate) measured_share: Option<f64>,
    pub(crate) queued: Option<u64>,
    pub(crate) queue_minutes: Option<u64>,
    pub(crate) note: Option<String>,
    /// The text renderer's color for `percent`.
    #[serde(skip)]
    pub(crate) step: Option<Step>,
}

/// `bob agents capacity --day DAY -f json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct DayReport {
    pub(crate) ok: bool,
    pub(crate) schema_version: u32,
    pub(crate) day: String,
    pub(crate) status: DayStatus,
    pub(crate) percent: Option<u64>,
    pub(crate) queued: Option<u64>,
    pub(crate) queue_minutes: Option<u64>,
    /// Machines that added nothing, in config order.
    pub(crate) without: Vec<String>,
    pub(crate) machines: Vec<DayMachineRow>,
}

/// The text renderer's extras, which are not part of the JSON.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DayOutcome {
    pub(crate) report: DayReport,
    /// Whether the day had ended on this host.
    pub(crate) finished: bool,
    /// The fleet's unit-second totals, for the gauge.
    pub(crate) used: f64,
    pub(crate) limit: f64,
}

/// The first instant of a day and of the next one.
pub(crate) type DayBounds = (DateTime<Utc>, DateTime<Utc>);

/// Ask every machine for `day` at once and add up their answers.
pub(crate) fn collect_day(
    machines: &[AgentMachine],
    day: NaiveDate,
) -> DayOutcome {
    let replies = fetch_day_bodies(machines);
    combine_day(machines, day, replies, now_utc(), host_day_bounds(day))
}

/// This host's day, in the configured zone or its own.
fn host_day_bounds(day: NaiveDate) -> Option<DayBounds> {
    let start = |date: NaiveDate| {
        bob_env::local_datetime_to_utc(date.and_hms_opt(0, 0, 0)?)
    };
    Some((start(day)?, start(day.succ_opt()?)?))
}

/// A day in a machine's zone. A skipped midnight starts at the first minute
/// after it, and a repeated one at its first occurrence.
pub(crate) fn zone_day_bounds(day: NaiveDate, zone: Tz) -> Option<DayBounds> {
    let start = |date: NaiveDate| {
        let midnight = date.and_hms_opt(0, 0, 0)?;
        (0..=24 * 60).find_map(|minute| {
            zone.from_local_datetime(&(midnight + Duration::minutes(minute)))
                .earliest()
                .map(|local| local.with_timezone(&Utc))
        })
    };
    Some((start(day)?, start(day.succ_opt()?)?))
}

#[derive(Debug, Deserialize)]
struct RawDays {
    timezone: String,
    days: Vec<Value>,
}

/// One day of `~/.sase/machine_capacity_days.json` as the gateway serves it.
#[derive(Debug, Clone, Copy, Deserialize)]
struct RawDay {
    finished: bool,
    day_seconds: f64,
    measured_seconds: f64,
    used_unit_seconds: f64,
    limit_unit_seconds: f64,
    queued: u64,
    queue_wait_seconds: f64,
}

/// A reply that passed every check.
#[derive(Debug, Clone, Copy)]
struct Reply {
    zone: Tz,
    day: Option<RawDay>,
}

/// Why a reply cannot be used. The words finish the sentence `<name> …`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rejection {
    Unreadable,
    Schema,
    DuplicateDay,
    Coverage,
    Totals,
}

impl Rejection {
    fn note(self, name: &str) -> String {
        let problem = match self {
            Self::Unreadable => "sent a reply bob cannot read",
            Self::Schema => "sent a capacity schema bob does not know",
            Self::DuplicateDay => "listed a day twice",
            Self::Coverage => "reported impossible coverage",
            Self::Totals => "reported inconsistent totals",
        };
        format!("{name} {problem}")
    }
}

/// Parse one reply and check the asked day.
fn read_reply(body: &[u8], day: NaiveDate) -> Result<Reply, Rejection> {
    let value: Value =
        serde_json::from_slice(body).map_err(|_| Rejection::Unreadable)?;
    // Check the version first: a newer schema may not have these fields.
    match value.get("schema_version").and_then(Value::as_u64) {
        Some(version) if version == u64::from(CAPACITY_SCHEMA_VERSION) => {}
        Some(_) => return Err(Rejection::Schema),
        None => return Err(Rejection::Unreadable),
    }
    let raw: RawDays =
        serde_json::from_value(value).map_err(|_| Rejection::Unreadable)?;
    let zone: Tz = raw.timezone.parse().map_err(|_| Rejection::Unreadable)?;

    let wanted = day.format("%Y-%m-%d").to_string();
    let mut seen = HashSet::new();
    let mut asked = None;
    for entry in &raw.days {
        let date = entry
            .get("day")
            .and_then(Value::as_str)
            .ok_or(Rejection::Unreadable)?;
        if !seen.insert(date) {
            return Err(Rejection::DuplicateDay);
        }
        if date == wanted {
            asked = Some(
                RawDay::deserialize(entry)
                    .map_err(|_| Rejection::Unreadable)?,
            );
        }
    }
    if let Some(entry) = &asked {
        check_day(entry, day, zone)?;
    }
    Ok(Reply { zone, day: asked })
}

fn check_day(
    entry: &RawDay,
    day: NaiveDate,
    zone: Tz,
) -> Result<(), Rejection> {
    let (start, end) = zone_day_bounds(day, zone).ok_or(Rejection::Coverage)?;
    let length = (end - start).num_seconds() as f64;
    let covered = (entry.day_seconds - length).abs() <= SECONDS_EPS
        && entry.measured_seconds > 0.0
        && entry.measured_seconds <= entry.day_seconds + SECONDS_EPS;
    if !covered {
        return Err(Rejection::Coverage);
    }
    // A queued agent waited, and only a queued agent did.
    let queue_agrees = entry.queue_wait_seconds >= 0.0
        && (entry.queued == 0) == (entry.queue_wait_seconds == 0.0);
    let usable = entry.used_unit_seconds >= 0.0
        && gauge::whole_percent(
            entry.used_unit_seconds,
            entry.limit_unit_seconds,
        )
        .is_some();
    if !queue_agrees || !usable {
        return Err(Rejection::Totals);
    }
    Ok(())
}

/// Add up the replies, in the config order of `machines`.
///
/// `host` is this host's idea of `day`. The first valid reply from a machine
/// that does not sleep names the fleet's zone, or else the first valid one.
pub(crate) fn combine_day(
    machines: &[AgentMachine],
    day: NaiveDate,
    replies: Vec<Result<Vec<u8>, FailureReason>>,
    now: DateTime<Utc>,
    host: Option<DayBounds>,
) -> DayOutcome {
    let replies: Vec<Result<Reply, String>> = machines
        .iter()
        .zip(replies)
        .map(|(machine, reply)| match reply {
            Ok(body) => read_reply(&body, day)
                .map_err(|rejection| rejection.note(&machine.name)),
            Err(reason) => Err(reason
                .note(&machine.name)
                .unwrap_or_else(|| "No answer".to_owned())),
        })
        .collect();

    let valid = || {
        machines
            .iter()
            .zip(&replies)
            .filter_map(|(machine, reply)| {
                reply.as_ref().ok().map(|reply| (machine, reply.zone))
            })
    };
    let reference = valid()
        .find(|(machine, _)| !machine.sleeps)
        .or_else(|| valid().next())
        .map(|(_, zone)| zone);
    let host_agrees = host.is_some()
        && reference.is_some_and(|zone| zone_day_bounds(day, zone) == host);
    let finished = host.is_some_and(|(_, end)| now >= end);

    let mut used = 0.0;
    let mut limit = 0.0;
    let mut queued: u64 = 0;
    let mut wait_seconds = 0.0;
    let mut counted = false;
    let mut rows = Vec::with_capacity(machines.len());
    for (machine, reply) in machines.iter().zip(replies) {
        let reply = reply.and_then(|reply| {
            let name = &machine.name;
            let zone = reply.zone.name();
            match reference {
                Some(fleet) if fleet != reply.zone => Err(format!(
                    "{name} counts days in {zone}, not {}",
                    fleet.name()
                )),
                _ if !host_agrees => Err(format!(
                    "{name} counts days in {zone}, unlike this host"
                )),
                _ => Ok(reply),
            }
        });
        let empty = |status, note| DayMachineRow {
            name: machine.name.clone(),
            status,
            percent: None,
            measured_share: None,
            queued: None,
            queue_minutes: None,
            note: Some(note),
            step: None,
        };
        let entry = match reply {
            Err(note) => {
                rows.push(empty(DayMachineStatus::Unreachable, note));
                continue;
            }
            Ok(Reply { day: None, .. }) => {
                rows.push(empty(
                    DayMachineStatus::Missing,
                    "No record of this day".to_owned(),
                ));
                continue;
            }
            Ok(Reply {
                day: Some(entry), ..
            }) => entry,
        };

        used += entry.used_unit_seconds;
        limit += entry.limit_unit_seconds;
        queued = queued.saturating_add(entry.queued);
        wait_seconds += entry.queue_wait_seconds;
        counted = true;

        let share = entry.measured_seconds / entry.day_seconds;
        let (status, note) = if !entry.finished || !finished {
            (DayMachineStatus::Short, Some("Day not finished".to_owned()))
        } else if entry.measured_seconds
            < MEASURED_SHARE_FLOOR * entry.day_seconds
        {
            (
                DayMachineStatus::Short,
                Some("Under 75% of the day was measured".to_owned()),
            )
        } else {
            (DayMachineStatus::Ok, None)
        };
        rows.push(DayMachineRow {
            name: machine.name.clone(),
            status,
            percent: gauge::whole_percent(
                entry.used_unit_seconds,
                entry.limit_unit_seconds,
            ),
            measured_share: Some(
                (share * 100.0 + 1e-9).floor().min(100.0) / 100.0,
            ),
            queued: Some(entry.queued),
            queue_minutes: Some(minutes(entry.queue_wait_seconds)),
            note,
            step: gauge::gauge(
                entry.used_unit_seconds,
                entry.limit_unit_seconds,
            )
            .map(|gauge| gauge.step),
        });
    }

    let percent = gauge::whole_percent(used, limit).filter(|_| counted);
    let every_needed_machine_is_ok =
        machines.iter().zip(&rows).all(|(machine, row)| {
            machine.sleeps || row.status == DayMachineStatus::Ok
        });
    let status = if finished && every_needed_machine_is_ok && percent.is_some()
    {
        DayStatus::Complete
    } else {
        DayStatus::Partial
    };
    let without = rows
        .iter()
        .filter(|row| {
            matches!(
                row.status,
                DayMachineStatus::Missing | DayMachineStatus::Unreachable
            )
        })
        .map(|row| row.name.clone())
        .collect();

    DayOutcome {
        report: DayReport {
            ok: true,
            schema_version: CAPACITY_SCHEMA_VERSION,
            day: day.format("%Y-%m-%d").to_string(),
            status,
            percent,
            queued: percent.map(|_| queued),
            queue_minutes: percent.map(|_| minutes(wait_seconds)),
            without,
            machines: rows,
        },
        finished,
        used,
        limit,
    }
}

/// Whole minutes, ties up. Callers add seconds first and round once.
fn minutes(seconds: f64) -> u64 {
    (seconds / 60.0).round() as u64
}
