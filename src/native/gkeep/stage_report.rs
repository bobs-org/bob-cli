//! How a note's [`Stage`](super::stage::Stage) reads, for every command.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};

use super::{
    imports::Handoff,
    marks,
    plan::AgentSummary,
    stage::{AgentTask, Launch, Progress},
    status_cache::parse_utc,
    sync,
};
use crate::native::{style::Styler, vault_sync::hostname_slug};

/// About a note that no sync has taken yet.
pub(super) const NOT_TAKEN: &str = "not picked up yet";

/// About a note whose title has a mark that no receipt explains.
pub(super) const HELD: &str =
    "its title is marked, but this vault has no task for it";

/// `dev#^rotate-relay`.
pub(super) fn task_link(dest: &str, handoff: &Handoff) -> String {
    let note = dest.strip_suffix(".md").unwrap_or(dest);
    format!("{note}#^{}", handoff.block_id)
}

/// `dev#^rotate-relay · @apollo`.
pub(super) fn place(dest: &str, handoff: &Handoff, styler: &Styler) -> String {
    let link = styler.cyan(&task_link(dest, handoff));
    format!("{link} · @{}", handoff.machine)
}

/// `tailnet-3p @apollo · Dec 23 20:14`. The machine is left out here at home.
pub(super) fn started(launch: &Launch) -> String {
    let machine = launch
        .elsewhere(&hostname_slug())
        .map(|machine| format!(" @{machine}"))
        .unwrap_or_default();
    format!("{}{machine} · {}", launch.agent, marks::clock(launch.at))
}

/// `queued 20:31 · no agent yet`.
pub(super) fn queued(handoff: &Handoff, now: DateTime<Utc>) -> String {
    let at = parse_utc(&handoff.at)
        .map(|at| format!(" {}", marks::recent_clock(at, now)))
        .unwrap_or_default();
    format!("queued{at} · no agent yet")
}

/// `Not launched: daily cap of 12 reached · raise it`.
pub(super) fn refused(reason: &str, fix: Option<&str>) -> String {
    let fix = fix.map(|fix| format!(" · {fix}")).unwrap_or_default();
    format!("Not launched: {reason}{fix}")
}

/// `2 already with an agent · 1 waiting`, one part per kind.
pub(super) fn counts(agents: &AgentSummary) -> Vec<String> {
    let fix = if agents.problem == 1 {
        "needs a fix"
    } else {
        "need a fix"
    };
    [
        (agents.launched, "already with an agent"),
        (agents.refused, "not launched"),
        (agents.withdrawn, "withdrawn"),
        (agents.waiting + agents.queued, "waiting"),
        (agents.problem, fix),
        (agents.held, "held"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, label)| format!("{count} {label}"))
    .collect()
}

/// The line about notes that no sync got to in time, or nothing.
pub(super) fn overdue(stuck: usize) -> Option<String> {
    let notes = match stuck {
        0 => return None,
        1 => "1 note has".to_string(),
        count => format!("{count} notes have"),
    };
    let host = sync::configured_writer()
        .ok()
        .flatten()
        .unwrap_or_else(|| "the agents.writer host".to_string());
    Some(format!(
        "{notes} waited over 30 minutes for a sync · run `bob gkeep doctor` on {host}"
    ))
}

/// Say in `value` which task a note became and what its agent has done.
pub(super) fn add_agent_task(value: &mut Value, task: &AgentTask) {
    add_task(value, &task.note, Some(&task.handoff));
    match &task.progress {
        Progress::Queued => {}
        Progress::Launched(launch) => {
            value["agent"] = json!(launch.agent);
            value["launched_at"] =
                json!(launch.at.to_rfc3339_opts(SecondsFormat::Secs, true));
            value["launched_on"] = json!(launch.machine);
        }
        Progress::Refused { reason, fix } => {
            value["detail"] = json!(reason);
            value["hint"] = json!(fix);
        }
        Progress::Withdrawn(withdrawal) => {
            let (code, text) = withdrawal.describe();
            value["reason"] = json!(code);
            value["detail"] = json!(text);
        }
    }
}

pub(super) fn add_task(
    value: &mut Value,
    dest: &str,
    handoff: Option<&Handoff>,
) {
    value["destination"] = json!(dest);
    if let Some(handoff) = handoff {
        value["block_id"] = json!(handoff.block_id);
        value["machine"] = json!(handoff.machine);
        value["handed_over_at"] = json!(handoff.at);
    }
}

/// The `handoff` object of a note in `list` and `pull`: `null` for one that
/// was never handed over.
pub(super) fn json(task: Option<&AgentTask>) -> Value {
    task.map_or(Value::Null, |task| {
        let mut value = json!({});
        add_agent_task(&mut value, task);
        value
    })
}
