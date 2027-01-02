//! Resolve automatic SASE addresses before planning any writes. Replanning
//! shares the reading and its clock, but counts promises from zero again.
//!
//! With `agents.capacity_pacing_waits`, an agent that cannot start yet keeps
//! `@auto`, and its machine is picked later. Only the planned notes show what
//! holds an agent, so [`super::agent_waits::guess`] says it first, and the
//! planner plans again when [`super::agent_waits::judge`] disagrees.

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;

use super::{
    agent_needs, plan::existing_edit_target, request_context, CaptureError,
    ParsedCaptureItem, Styler,
};
use crate::native::{
    agents::capacity::{
        cache::{cache_dir, load_doc},
        collect_capacity, now_utc,
        pick::{pick_machine, promise_unit, PickReason},
        CapacitySnapshot,
    },
    capture_language::{SaseBlockIntent, SaseMachine},
    config::AgentsConfig,
    pomodoro_homes::Hue,
    sase_opener::AUTO_MACHINE,
    writer_pin::host_slug,
};

/// Flattened into the item so a manual selection still emits just `machine`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CaptureMachine {
    pub(super) machine: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) machine_pick: Option<MachinePickJson>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct MachinePickJson {
    source: &'static str,
    /// A [`PickReason`], or `waiting`.
    reason: &'static str,
    /// None until a machine is picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    hue: Option<Hue>,
    summary: String,
}

impl MachinePickJson {
    /// The pick of an agent that cannot start yet.
    fn later() -> Self {
        Self {
            source: "auto",
            reason: "waiting",
            hue: None,
            summary: "picked when it can start".to_owned(),
        }
    }
}

impl CaptureMachine {
    pub(super) fn print_pick(&self) {
        if let Some(pick) = &self.machine_pick {
            let styler = Styler::detect();
            let mark = match pick.hue {
                Some(hue) => styler.xterm256(hue.xterm(), "●"),
                None => styler.dim("○"),
            };
            println!(
                "  runs on {mark} {} · {}",
                self.machine,
                styler.dim(&pick.summary),
            );
        }
    }
}

fn snapshot(config: &AgentsConfig, preview: bool) -> CapacitySnapshot {
    let doc = load_doc(&cache_dir()).unwrap_or_default();
    let now = now_utc();
    // Usability does not depend on promises. Even one usable reading
    // (including a full machine) makes contacting gateways unnecessary.
    if !preview
        && let Some(rows) = config.machines.configured()
        && pick_machine(config, &doc, now, &HashMap::new())
            .is_ok_and(|pick| pick.reason == PickReason::Unchecked)
    {
        return collect_capacity(rows, false);
    }
    CapacitySnapshot { doc, now }
}

/// The draft positions of the agents that cannot start yet.
pub(super) type Held = BTreeSet<usize>;

fn wants_pick(item: &ParsedCaptureItem) -> bool {
    let set = item.parsed.sase_block.set();
    set.is_some_and(|set| set.machine == SaseMachine::Auto)
}

/// The draft positions whose agent may be held, which changes a pick. Empty
/// unless the setting is on and an item that may be tagged says `%sase:auto`.
/// An existing task can have its tag already, which only its note shows.
pub(super) fn may_be_held(
    items: &[ParsedCaptureItem],
    config: &AgentsConfig,
) -> Vec<usize> {
    let may_be_tagged = |item: &ParsedCaptureItem| {
        agent_needs::tags_agent(item)
            || existing_edit_target(&item.parsed).is_ok()
    };
    if !config.capacity_pacing_waits
        || !items.iter().any(|it| wants_pick(it) && may_be_tagged(it))
    {
        return Vec::new();
    }
    // An agent behind the last pick changes no pick.
    let last = items.iter().rposition(wants_pick).unwrap_or_default();
    (0..=last).filter(|at| may_be_tagged(&items[*at])).collect()
}

/// Keyed by draft position, before planning can expand or combine items.
/// The agents in `held` get no machine yet and take no room from the others.
pub(super) fn resolve(
    items: &mut [ParsedCaptureItem],
    config: &AgentsConfig,
    preview: bool,
    held: &Held,
    warnings: &mut Vec<String>,
) -> Result<HashMap<usize, MachinePickJson>, CaptureError> {
    let mut picks = HashMap::new();
    for &position in held {
        if let SaseBlockIntent::Set(set) =
            &mut items[position].parsed.sase_block
            && set.machine == SaseMachine::Auto
        {
            set.machine = SaseMachine::Named(AUTO_MACHINE.to_owned());
            picks.insert(position, MachinePickJson::later());
        }
    }
    let Some(last) = items.iter().rposition(wants_pick) else {
        return Ok(picks);
    };
    let reading = request_context::capacity(|| snapshot(config, preview));
    let default = config.writer.host().map(host_slug);
    let mut promised = HashMap::new();
    for (position, item) in items[..=last].iter_mut().enumerate() {
        if let SaseBlockIntent::Set(set) = &mut item.parsed.sase_block
            && set.machine == SaseMachine::Auto
        {
            let pick =
                pick_machine(config, &reading.doc, reading.now, &promised)
                    .map_err(|error| {
                        CaptureError::usage_code(
                            error.to_string(),
                            error.code(),
                        )
                    })?;
            let name = &pick.machine.name;
            if !preview && pick.reason == PickReason::Unchecked {
                let role = if default.as_ref() == Some(name) {
                    "the default machine"
                } else {
                    "the first machine that allows automatic work"
                };
                warnings.push(format!(
                    "couldn't check capacity, so this runs on {name}, {role}"
                ));
            }
            set.machine = SaseMachine::Named(name.clone());
            picks.insert(
                position,
                MachinePickJson {
                    source: "auto",
                    reason: pick.reason.as_str(),
                    hue: Some(pick.machine.color),
                    summary: pick.summary(preview),
                },
            );
        }
        if position < last
            && agent_needs::tags_agent(item)
            && !held.contains(&position)
        {
            let set = item.parsed.sase_block.set();
            let named = set.and_then(|set| set.machine.name());
            promise_unit(&mut promised, config, named);
        }
    }
    Ok(picks)
}
