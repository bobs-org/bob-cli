//! `bob agents place`: pick the machine of a task that no longer waits.
//!
//! A task that cannot start when it is saved keeps `sase @auto` in its block.
//! Once nothing holds it, the default machine picks, and the name takes the
//! place of the word `auto`. Nothing else in the note changes.
//!
//! The pick is made under the vault lock from a capacity reading that was
//! taken before it, by the rule that `bob capture` uses ([`pick_machine`]).
//! Every other task whose agent can start now and names a machine has one
//! unit promised there first. That is how agents released together spread
//! out, although no reading shows them yet.
//!
//! The name changes the task's [`intent_digest`], so dispatch sees an edited
//! task and launches it by the normal path.

use std::{collections::HashMap, path::PathBuf};

use crate::native::{
    agent_tags,
    config::{agents::CapacityPacing, AgentMachine, AgentsConfig},
    note_tasks::{self, NoteTaskSettings},
    sase_opener::AUTO_MACHINE,
};

use super::{
    bind::{request_error, slash_path},
    capacity::{
        pick::{fallback_machine, pick_machine, promise_unit, PickRefusal},
        CapacitySnapshot,
    },
    ownership::MachineRouting,
    requests::{
        self, block_digest, intent_digest, waiting, Lane, Request,
        ResolvedTask, EXIT_STALE_INTENT, NOTE_QUEUE_PENDING,
    },
    store::{AgentsError, AgentsVault},
    waits::{unfinished, WaitRule},
};

/// Something holds the task, so its machine is not to be picked yet.
pub(crate) const TASK_HELD: &str = "task_held";

/// Raw `bob agents place` input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlaceInput {
    pub(crate) locator: String,
    /// The record's `intent_digest`.
    pub(crate) expect: String,
}

/// What a pick rests on. All of it was read before the vault lock was taken.
pub(crate) struct PlaceContext<'a> {
    pub(crate) config: &'a AgentsConfig,
    pub(crate) routing: &'a MachineRouting,
    pub(crate) rule: &'a WaitRule,
    /// `None` while capacity pacing is off.
    pub(crate) reading: Option<&'a CapacitySnapshot>,
}

/// The machine Bob picked, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picked {
    pub(crate) machine: AgentMachine,
    /// `room`, `queue` or `unchecked` as everywhere, or `pacing_off`.
    pub(crate) reason: &'static str,
    pub(crate) summary: String,
}

/// What a place reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlaceReport {
    /// The block got its machine now.
    pub(crate) changed: bool,
    pub(crate) locator: String,
    /// The machine the block names afterwards.
    pub(crate) machine: String,
    /// `None` when the block named a machine already.
    pub(crate) pick: Option<Picked>,
    /// Vault-relative residence note.
    pub(crate) residence: String,
    /// One-based task line.
    pub(crate) line: usize,
    /// The block digest after the place.
    pub(crate) digest: String,
    /// The intent digest after the place.
    pub(crate) intent_digest: String,
}

/// A planned place: the residence note's path, bytes as read, bytes to write,
/// and the report.
#[derive(Debug, Clone)]
pub(crate) struct PlacePlan {
    pub(crate) residence: (PathBuf, String, String),
    /// Without the caret. `None` only when nothing changes.
    pub(crate) block_id: Option<String>,
    pub(crate) report: PlaceReport,
}

/// Plan one place against the vault as it is now. Reads only.
pub(crate) fn plan_place(
    vault: &AgentsVault,
    settings: &NoteTaskSettings,
    context: &PlaceContext<'_>,
    input: &PlaceInput,
) -> Result<PlacePlan, AgentsError> {
    let found = requests::resolve_task(vault.notes(), settings, &input.locator)
        .map_err(request_error)?;
    let residence = slash_path(&found.relative);
    let line = found.task.line_index;
    let refuse = |code, problem: String| {
        let at = format!("the task at {residence} line {}", line + 1);
        AgentsError::refused(code, format!("{at} {problem}"))
    };
    let lane = found.lane();
    if lane.is_closed() {
        return Err(refuse(
            "task_closed",
            format!("is {}; only a live task gets a machine", lane.as_str()),
        ));
    }
    let block = found.scan.sase_block(line);
    let named = block.machine().filter(|name| *name != AUTO_MACHINE);
    if let Some(written) = named {
        // An old name means the machine it stands for.
        let owned = context.routing.for_block(block).name;
        let machine = owned.unwrap_or_else(|| written.to_owned());
        let after = found.contents.clone();
        return Ok(planned(vault, settings, found, after, machine, None));
    }
    let Some(block_id) = found.task.block_id.clone() else {
        return Err(refuse(
            "task_not_anchored",
            "has no block ID; run bob agents anchor first".to_owned(),
        ));
    };
    let now =
        intent_digest(&found.contents, &found.task, &vault.folder, &found.scan);
    if now != input.expect.trim().to_ascii_lowercase() {
        return Err(AgentsError {
            exit_code: EXIT_STALE_INTENT,
            ..refuse(
                "digest_mismatch",
                format!(
                    "changed since it was read (expected intent digest {}, now {now}); read it again with `bob agents requests`",
                    input.expect.trim()
                ),
            )
        });
    }
    if block.machine().is_none() {
        return Err(refuse(
            "not_auto",
            "does not say `sase @auto`, so there is no machine to pick"
                .to_owned(),
        ));
    }
    let task_line = found.contents.lines().nth(line).unwrap_or_default();
    let tags = agent_tags::line_tags(task_line);
    if tags.is_empty() || tags.iter().any(|tag| tag.is_retired()) {
        return Err(refuse(
            TASK_HELD,
            format!("is not tagged {}", agent_tags::AGENT_TAG),
        ));
    }
    if lane == Lane::Blocked {
        return Err(refuse(TASK_HELD, "is Blocked".to_owned()));
    }

    let scan =
        requests::scan_requests(vault.notes(), &vault.folder, context.rule)
            .map_err(request_error)?;
    let (own, others): (Vec<&Request>, Vec<&Request>) =
        scan.requests.iter().partition(|request| {
            request.residence == residence
                && request.block_id.as_deref() == Some(&block_id)
        });
    let Some(own) = own.first() else {
        return Err(AgentsError::io(
            NOTE_QUEUE_PENDING,
            waiting("Dispatch has answered this request.", false),
        ));
    };
    let waits = own.waits_for.as_deref().unwrap_or_default();
    if let Some((first, more)) = unfinished(waits).split_first() {
        let more = match more.len() {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        return Err(refuse(
            TASK_HELD,
            format!("waits for “{}”{more}", first.title),
        ));
    }

    let picked = pick(context, &promised(context.config, &others))?;
    let machine = picked.machine.name.clone();
    let after = found
        .scan
        .place_machine(&found.contents, line, &machine)
        .ok_or_else(|| {
            refuse("not_auto", "has no readable `sase @auto` block".to_owned())
        })?;
    agent_tags::check_sase_block_preservation_with_machine(
        &found.contents,
        &after,
        line,
        &machine,
        settings,
    )
    .map_err(|message| {
        AgentsError::refused(agent_tags::AGENT_REQUEST_REFUSED, message)
    })?;
    Ok(planned(
        vault,
        settings,
        found,
        after,
        machine,
        Some(picked),
    ))
}

/// One unit per agent that is about to start on a machine its task names.
fn promised(
    config: &AgentsConfig,
    others: &[&Request],
) -> HashMap<String, u64> {
    let mut units = HashMap::new();
    for request in others {
        let machine = &request.machine;
        if request.starts_now && machine.known && machine.source == "block" {
            promise_unit(&mut units, config, machine.name.as_deref());
        }
    }
    units
}

fn pick(
    context: &PlaceContext<'_>,
    promised: &HashMap<String, u64>,
) -> Result<Picked, AgentsError> {
    let refused = |refusal: PickRefusal<'_>| {
        AgentsError::refused(refusal.code(), refusal.to_string())
    };
    let config = context.config;
    if config.capacity_pacing == CapacityPacing::Off {
        return Ok(Picked {
            machine: fallback_machine(config).map_err(refused)?.clone(),
            reason: "pacing_off",
            summary: "auto · capacity pacing is off".to_owned(),
        });
    }
    let unread;
    let reading = match context.reading {
        Some(reading) => reading,
        None => {
            unread = CapacitySnapshot {
                doc: Default::default(),
                now: super::capacity::now_utc(),
            };
            &unread
        }
    };
    let pick = pick_machine(config, &reading.doc, reading.now, promised)
        .map_err(refused)?;
    Ok(Picked {
        machine: pick.machine.clone(),
        reason: pick.reason.as_str(),
        summary: pick.summary(false),
    })
}

fn planned(
    vault: &AgentsVault,
    settings: &NoteTaskSettings,
    found: ResolvedTask,
    after: String,
    machine: String,
    pick: Option<Picked>,
) -> PlacePlan {
    let residence = slash_path(&found.relative);
    let line = found.task.line_index;
    let scan = note_tasks::scan(&after, settings);
    let task = scan.task_at(line).unwrap_or(&found.task);
    let report = PlaceReport {
        changed: after != found.contents,
        locator: requests::stable_key(&found.relative, &scan, task, settings),
        machine,
        pick,
        line: line + 1,
        digest: block_digest(&after, task, &scan),
        intent_digest: intent_digest(&after, task, &vault.folder, &scan),
        residence,
    };
    PlacePlan {
        residence: (vault.root.join(&found.relative), found.contents, after),
        block_id: found.task.block_id,
        report,
    }
}
