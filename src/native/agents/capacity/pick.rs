//! One automatic machine choice from one snapshot. No cache or gateway I/O.

use std::{collections::HashMap, fmt};

use chrono::{DateTime, Duration, Utc};
use serde::{ser::SerializeStruct, Serialize, Serializer};

use crate::native::{
    config::{agents::CapacityPacing, AgentMachine, AgentsConfig, MachinesPin},
    writer_pin::host_slug,
};

use super::{
    cache::{find_matching, CapacityCacheDoc},
    gauge::free_percent,
    model::{
        fmt_utc_sec, project_machine, truncate_to_second, MachineStatus, Tone,
        STALE_AFTER_SECS,
    },
};

/// What a list of machines says about one that `%sase:auto` never picks.
pub(crate) const NOT_AUTOMATIC: &str = "not automatic";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PickRefusal<'a> {
    Off,
    AllExcluded,
    Invalid(&'a str),
}

impl PickRefusal<'_> {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Off => "capacity_pacing_off",
            Self::AllExcluded => "capacity_pacing_excluded",
            Self::Invalid(_) => "config_invalid",
        }
    }
}

impl fmt::Display for PickRefusal<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Off => "Set agents.capacity_pacing to true to use %sase:auto",
            Self::AllExcluded => {
                "Set capacity_pacing to true on at least one agents.machines row to use %sase:auto"
            }
            Self::Invalid(message) => message,
        })
    }
}

/// In order of preference. Even the shortest queue loses to available room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PickReason {
    Room,
    Queue,
    Unchecked,
}

impl PickReason {
    /// As it is in JSON.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Room => "room",
            Self::Queue => "queue",
            Self::Unchecked => "unchecked",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MachinePick<'a> {
    pub(crate) machine: &'a AgentMachine,
    pub(crate) reason: PickReason,
    /// When clients stop showing this pick: with the reading behind it. An
    /// unchecked pick rests on no reading, so it lasts as long as a new one.
    pub(crate) stale_at: String,
    /// The unrounded share that ranks it: free for room, load for a queue.
    ratio: f64,
    /// The share free after the draft's promises, as a row shows it.
    free_percent: u64,
}

/// The capacity command has already checked, so it uses the save wording.
impl Serialize for MachinePick<'_> {
    fn serialize<S: Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("MachinePick", 5)?;
        fields.serialize_field("machine", &self.machine.name)?;
        fields.serialize_field("reason", &self.reason)?;
        fields.serialize_field("summary", &self.summary(false))?;
        // A room pick's percentage is already on the machine's own row.
        let note =
            (self.reason != PickReason::Room).then(|| self.detail(false));
        fields.serialize_field("note", &note)?;
        fields.serialize_field("stale_at", &self.stale_at)?;
        fields.end()
    }
}

impl MachinePick<'_> {
    pub(crate) fn summary(&self, preview: bool) -> String {
        format!("auto · {}", self.detail(preview))
    }

    pub(crate) fn detail(&self, preview: bool) -> String {
        match self.reason {
            PickReason::Room => format!("{}% free", self.free_percent),
            PickReason::Queue => "all full, shortest line".into(),
            PickReason::Unchecked if preview => {
                "checks again when you save".into()
            }
            PickReason::Unchecked => "couldn't check capacity".into(),
        }
    }
}

/// Validate the switch and the machine list without consulting capacity.
/// The grammar uses this same check before the planner has a snapshot.
pub(crate) fn pacing_machines(
    config: &AgentsConfig,
) -> Result<&[AgentMachine], PickRefusal<'_>> {
    match &config.capacity_pacing {
        CapacityPacing::Off => return Err(PickRefusal::Off),
        CapacityPacing::Invalid(message) => {
            return Err(PickRefusal::Invalid(message))
        }
        CapacityPacing::On => {}
    }
    automatic_machines(config)
}

/// The machine list, once at least one row allows automatic work.
fn automatic_machines(
    config: &AgentsConfig,
) -> Result<&[AgentMachine], PickRefusal<'_>> {
    let machines = match &config.machines {
        MachinesPin::Configured(rows) => rows,
        MachinesPin::Invalid(message) => {
            return Err(PickRefusal::Invalid(message))
        }
        MachinesPin::Unset => return Err(PickRefusal::AllExcluded),
    };
    if !machines.iter().any(|machine| machine.capacity_pacing) {
        return Err(PickRefusal::AllExcluded);
    }
    Ok(machines)
}

/// The machine for a task that has to go somewhere while pacing is off: the
/// default one when it allows automatic work, else the first that does. An
/// unchecked [`pick_machine`] comes to the same.
pub(crate) fn fallback_machine(
    config: &AgentsConfig,
) -> Result<&AgentMachine, PickRefusal<'_>> {
    let default = config.writer.host().map(host_slug);
    let machines = automatic_machines(config)?;
    let mut allowed = machines.iter().filter(|it| it.capacity_pacing);
    allowed
        .clone()
        .find(|it| default.as_deref() == Some(it.name.as_str()))
        .or_else(|| allowed.next())
        .ok_or(PickRefusal::AllExcluded)
}

/// Count one earlier agent of the draft against the machine it names, or
/// against the default machine when it names none.
pub(crate) fn promise_unit(
    promised: &mut HashMap<String, u64>,
    config: &AgentsConfig,
    named: Option<&str>,
) {
    let machine = named
        .map(str::to_owned)
        .or_else(|| config.writer.host().map(host_slug));
    if let Some(machine) = machine {
        *promised.entry(machine).or_default() += 1;
    }
}

/// Each earlier agent in this draft promises one unit on its machine.
/// An unchecked result is also the signal to try a fetch on save.
pub(crate) fn pick_machine<'a>(
    config: &'a AgentsConfig,
    doc: &CapacityCacheDoc,
    now: DateTime<Utc>,
    promised: &HashMap<String, u64>,
) -> Result<MachinePick<'a>, PickRefusal<'a>> {
    let machines = pacing_machines(config)?;
    let default = config.writer.host().map(host_slug);
    let is_default = |pick: &MachinePick<'_>| {
        default.as_deref() == Some(pick.machine.name.as_str())
    };

    machines
        .iter()
        .filter(|machine| machine.capacity_pacing)
        .map(|machine| {
            let units = promised.get(&machine.name).copied().unwrap_or(0);
            reading(machine, doc, now, units).unwrap_or_else(|| MachinePick {
                machine,
                reason: PickReason::Unchecked,
                stale_at: fmt_utc_sec(
                    truncate_to_second(now)
                        + Duration::seconds(STALE_AFTER_SECS),
                ),
                ratio: 0.0,
                free_percent: 0,
            })
        })
        // min_by keeps the first row when both the score and default tie.
        .min_by(|a, b| {
            a.reason
                .cmp(&b.reason)
                .then_with(|| match a.reason {
                    PickReason::Room => b.ratio.total_cmp(&a.ratio),
                    _ => a.ratio.total_cmp(&b.ratio),
                })
                .then_with(|| is_default(b).cmp(&is_default(a)))
        })
        .ok_or(PickRefusal::AllExcluded)
}

fn reading<'a>(
    machine: &'a AgentMachine,
    doc: &CapacityCacheDoc,
    now: DateTime<Utc>,
    promised: u64,
) -> Option<MachinePick<'a>> {
    let entry = find_matching(doc, machine)?;
    // A failed check can leave the last good reading on display.
    if entry.last_error.is_some() {
        return None;
    }
    let row = project_machine(machine, entry.last_good.as_ref(), None, now);
    let limit = row.limit?;
    if row.status != MachineStatus::Live || row.tone == Tone::Blocked {
        return None;
    }
    let free = row.free? - promised as f64;
    let free_percent = free_percent(free, limit)?;
    let (reason, ratio) = if row.room? > promised {
        (PickReason::Room, free / limit)
    } else {
        let load = row.used? + promised as f64 + row.queued? as f64;
        (PickReason::Queue, load / limit)
    };
    Some(MachinePick {
        machine,
        reason,
        stale_at: row.stale_at?,
        ratio,
        free_percent,
    })
}
