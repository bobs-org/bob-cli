//! Resolve automatic SASE addresses before planning any writes. Replanning
//! shares the reading and its clock, but counts promises from zero again.

use std::collections::HashMap;

use serde::Serialize;

use super::{
    agent_needs, request_context, CaptureError, ParsedCaptureItem, Styler,
};
use crate::native::{
    agents::capacity::{
        cache::{cache_dir, load_doc},
        collect_capacity, now_utc,
        pick::{pick_machine, PickReason},
        CapacitySnapshot,
    },
    capture_language::{SaseBlockIntent, SaseMachine},
    config::AgentsConfig,
    pomodoro_homes::Hue,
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
    reason: PickReason,
    hue: Hue,
    summary: String,
}

impl CaptureMachine {
    pub(super) fn print_pick(&self) {
        if let Some(pick) = &self.machine_pick {
            let styler = Styler::detect();
            println!(
                "  runs on {} {} · {}",
                styler.xterm256(pick.hue.xterm(), "●"),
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

/// Keyed by draft position, before planning can expand or combine items.
pub(super) fn resolve(
    items: &mut [ParsedCaptureItem],
    config: &AgentsConfig,
    preview: bool,
    warnings: &mut Vec<String>,
) -> Result<HashMap<usize, MachinePickJson>, CaptureError> {
    let mut picks = HashMap::new();
    let Some(last) = items.iter().rposition(|item| {
        item.parsed
            .sase_block
            .set()
            .is_some_and(|set| set.machine == SaseMachine::Auto)
    }) else {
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
                    reason: pick.reason,
                    hue: pick.machine.color,
                    summary: pick.summary(preview),
                },
            );
        }
        if position < last
            && agent_needs::tags_agent(item)
            && let Some(name) = item
                .parsed
                .sase_block
                .set()
                .and_then(|set| set.machine.name())
                .or(default.as_deref())
        {
            *promised.entry(name.to_owned()).or_default() += 1;
        }
    }
    Ok(picks)
}
