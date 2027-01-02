//! `bob agents capacity`: parallel gateway capacity polling, shared cache,
//! and Contract B projection; with `--day`, one recorded day across machines.
//!
//! Contract: `docs/agents.md#capacity`.

pub(crate) mod cache;
pub(crate) mod cli;
pub(crate) mod day;
pub(crate) mod fetch;
pub(crate) mod gauge;
pub(crate) mod model;
pub(crate) mod pick;
pub(crate) mod render;

use std::path::Path;

use chrono::{DateTime, Utc};

use crate::native::{config::AgentMachine, env as bob_env};

use self::{
    cache::{
        acquire_fetch_lock, cache_dir, covers_all, find_matching,
        fmt_fetched_at, is_fresh, load_doc, write_doc, CachedMachine,
        CapacityCacheDoc, FetchLock, CACHE_VERSION,
    },
    fetch::{fetch_all, FetchOutcome},
    model::{
        fmt_utc_sec, project_machine, truncate_to_second, CapacityReport,
        FailureReason, GatewayState, GoodReading, CAPACITY_SCHEMA_VERSION,
    },
};

/// The exact readings and clock used for both the table and the pick, even
/// when the cache could not be written or another caller has refreshed it.
pub(crate) struct CapacitySnapshot {
    pub(crate) doc: CapacityCacheDoc,
    pub(crate) now: DateTime<Utc>,
}

/// Collect capacity for every configured machine using the host-local shared
/// cache and single-flight fetch lock.
pub(crate) fn collect_capacity(
    machines: &[AgentMachine],
    refresh: bool,
) -> CapacitySnapshot {
    collect_capacity_in(&cache_dir(), machines, refresh, now_utc, fetch_all)
}

fn collect_capacity_in<ClockFn, FetchFn>(
    dir: &Path,
    machines: &[AgentMachine],
    refresh: bool,
    clock: ClockFn,
    fetcher: FetchFn,
) -> CapacitySnapshot
where
    ClockFn: Fn() -> DateTime<Utc>,
    FetchFn: Fn(&[AgentMachine]) -> Vec<FetchOutcome>,
{
    if machines.is_empty() {
        return CapacitySnapshot {
            doc: CapacityCacheDoc::default(),
            now: clock(),
        };
    }

    if !refresh {
        let now = clock();
        if let Some(doc) = load_doc(dir)
            && is_fresh(&doc, machines, now)
        {
            return CapacitySnapshot { doc, now };
        }
    }

    let before_gen = load_doc(dir).map(|doc| doc.generation);
    match acquire_fetch_lock(dir) {
        FetchLock::TimedOut => {
            let now = clock();
            let doc = load_doc(dir).unwrap_or_default();
            CapacitySnapshot { doc, now }
        }
        FetchLock::Acquired(lock_file) => {
            let mut prior = load_doc(dir);
            let now = clock();
            let refreshed_by_peer =
                prior.as_ref().map(|doc| doc.generation) != before_gen;
            if let Some(doc) = prior.take_if(|doc| {
                (refreshed_by_peer && covers_all(doc, machines))
                    || (!refresh && is_fresh(doc, machines, now))
            }) {
                return CapacitySnapshot { doc, now };
            }
            let outcomes = fetcher(machines);
            let finished = clock();
            let next = merge_fetch_results(
                prior.as_ref(),
                machines,
                outcomes,
                finished,
            );
            if let Err(error) = write_doc(dir, &next) {
                eprintln!(
                    "bob agents capacity: warning: could not update cache: {error}"
                );
            }
            drop(lock_file);
            CapacitySnapshot {
                doc: next,
                now: finished,
            }
        }
        FetchLock::Unavailable => {
            let prior = load_doc(dir);
            let outcomes = fetcher(machines);
            let finished = clock();
            let next = merge_fetch_results(
                prior.as_ref(),
                machines,
                outcomes,
                finished,
            );
            CapacitySnapshot {
                doc: next,
                now: finished,
            }
        }
    }
}

fn merge_fetch_results(
    prior: Option<&CapacityCacheDoc>,
    machines: &[AgentMachine],
    outcomes: Vec<FetchOutcome>,
    now: DateTime<Utc>,
) -> CapacityCacheDoc {
    let next_gen = prior.map_or(1, |doc| doc.generation.saturating_add(1));
    let mut cached_machines = Vec::with_capacity(machines.len());

    for (machine, outcome) in machines.iter().zip(outcomes) {
        let previous = prior.and_then(|doc| find_matching(doc, machine));
        let (last_good, last_error) = match outcome {
            FetchOutcome::Reading(reading) => {
                if reading.state == GatewayState::Unknown {
                    (None, Some(FailureReason::SaseUnknown))
                } else {
                    (GoodReading::from_gateway(reading, now), None)
                }
            }
            FetchOutcome::Failed(reason) => {
                // Keep the last good reading so a single failed fetch changes
                // nothing while that reading is younger than three minutes.
                let kept_good =
                    previous.and_then(|entry| entry.last_good.clone());
                (kept_good, Some(reason))
            }
        };
        cached_machines.push(CachedMachine {
            name: machine.name.clone(),
            gateway_url: machine.gateway_url.clone(),
            last_good,
            last_error,
        });
    }

    CapacityCacheDoc {
        cache_version: CACHE_VERSION,
        generation: next_gen,
        fetched_at: Some(fmt_fetched_at(now)),
        machines: cached_machines,
    }
}

/// `pacing` is separate from `auto`, which is also absent when every machine is
/// kept out of automatic picks.
fn project_report<'a>(
    snapshot: &CapacitySnapshot,
    machines: &[AgentMachine],
    pacing: bool,
    auto: Option<pick::MachinePick<'a>>,
) -> CapacityReport<'a> {
    let doc = &snapshot.doc;
    let now = snapshot.now;
    let rows = machines
        .iter()
        .map(|machine| {
            let entry = find_matching(doc, machine);
            let last_good = entry.and_then(|item| item.last_good.as_ref());
            let last_error = entry.and_then(|item| item.last_error);
            let mut row = project_machine(machine, last_good, last_error, now);
            if pacing {
                row.note_auto(machine, last_error);
            }
            row
        })
        .collect();

    CapacityReport {
        ok: true,
        schema_version: CAPACITY_SCHEMA_VERSION,
        now: fmt_utc_sec(truncate_to_second(now)),
        machines: rows,
        auto,
    }
}

/// Current UTC instant, honoring `BOB_NOW` when set.
pub(crate) fn now_utc() -> DateTime<Utc> {
    if let Some(raw) = bob_env::var("BOB_NOW").ok().filter(|v| !v.is_empty()) {
        if let Ok(parsed) = DateTime::parse_from_rfc3339(raw.trim()) {
            return parsed.with_timezone(&Utc);
        }
        if let Some(naive) = bob_env::parse_datetime_override(&raw)
            && let Some(utc) = bob_env::local_datetime_to_utc(naive)
        {
            return utc;
        }
    }
    Utc::now()
}

#[cfg(test)]
mod day_tests;
#[cfg(test)]
mod tests;
