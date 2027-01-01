use super::{
    adapters,
    config::Cadence,
    gates,
    receipt::{GateInfo, Outcome},
    schedule::Trigger,
    state::StepState,
};
use crate::native::subprocess_runner::RawRunOutput;
use chrono::{DateTime, Utc};
use std::{ffi::OsString, path::Path, time::Duration};

/// Inputs available to step safety/change gates. Gates never mutate scheduler state.
pub(super) struct StepContext<'a> {
    pub vault: &'a Path,
    pub now: DateTime<Utc>,
    pub trigger: Trigger,
    pub state: &'a StepState,
}
pub(super) struct GateResult {
    pub outcome: Outcome,
    pub reason: String,
    pub detail: String,
}
pub(super) struct Adapted {
    pub outcome: Outcome,
    pub reason: String,
    pub summary: String,
    pub detail: String,
    pub consumes_interval: bool,
}
pub(super) struct StepSpec {
    pub name: &'static str,
    pub intake: bool,
    pub follows_intake: bool,
    pub default: Cadence,
    pub ceiling: Duration,
    pub argv: &'static [&'static str],
    pub gate: fn(&StepContext<'_>) -> Option<(GateInfo, Option<GateResult>)>,
    pub adapter: fn(&RawRunOutput, &str) -> Adapted,
}
impl StepSpec {
    pub fn args(&self, vault: &Path) -> Vec<OsString> {
        let mut args: Vec<_> = self.argv.iter().map(OsString::from).collect();
        args.extend([
            OsString::from("--bob-dir"),
            vault.as_os_str().to_owned(),
        ]);
        args
    }
}
fn gcal_gate(
    context: &StepContext<'_>,
) -> Option<(GateInfo, Option<GateResult>)> {
    if let Some(block) = gates::readiness_gate(context.vault, context.now) {
        let detail = block.detail.clone();
        let reason = block.reason.clone();
        return Some((
            GateInfo {
                kind: "readiness".into(),
                open: false,
                reason,
                detail: detail.clone(),
                fingerprint_changed: None,
                hook: None,
                full_scan_due_at: None,
            },
            Some(block),
        ));
    }
    Some((
        GateInfo {
            kind: "readiness".into(),
            open: true,
            reason: "ready".into(),
            detail: "today's note is ready".into(),
            fingerprint_changed: None,
            hook: None,
            full_scan_due_at: None,
        },
        None,
    ))
}
fn tasks_gate(
    context: &StepContext<'_>,
) -> Option<(GateInfo, Option<GateResult>)> {
    let readiness = gcal_gate(context)?;
    if readiness.1.is_some() {
        return Some(readiness);
    }
    Some(gates::tick_change_gate(context, "tasks_change"))
}
fn projects_gate(
    context: &StepContext<'_>,
) -> Option<(GateInfo, Option<GateResult>)> {
    Some(gates::tick_change_gate(context, "projects_change"))
}
fn refs_gate(
    context: &StepContext<'_>,
) -> Option<(GateInfo, Option<GateResult>)> {
    Some(gates::refs_gate(context))
}
fn ideas_gate(
    context: &StepContext<'_>,
) -> Option<(GateInfo, Option<GateResult>)> {
    Some(gates::ideas_gate(context.vault))
}
fn no_gate(_: &StepContext<'_>) -> Option<(GateInfo, Option<GateResult>)> {
    None
}
const fn step_with(
    name: &'static str,
    intake: bool,
    follows_intake: bool,
    default: Cadence,
    ceiling_mins: u64,
    argv: &'static [&'static str],
    gate: fn(&StepContext<'_>) -> Option<(GateInfo, Option<GateResult>)>,
    adapter: fn(&RawRunOutput, &str) -> Adapted,
) -> StepSpec {
    StepSpec {
        name,
        intake,
        follows_intake,
        default,
        ceiling: Duration::from_secs(ceiling_mins * 60),
        argv,
        gate,
        adapter,
    }
}
pub(super) const STEPS: &[StepSpec] = &[
    step_with(
        "snooze",
        false,
        true,
        Cadence::Interval(5),
        2,
        &["snooze", "wake", "-q", "-f", "json"],
        gcal_gate,
        adapters::snooze,
    ),
    step_with(
        "agents",
        false,
        false,
        Cadence::Interval(5),
        2,
        &["agents", "today", "-w", "-q", "-f", "json"],
        gcal_gate,
        adapters::agents,
    ),
    step_with(
        "gcal",
        true,
        false,
        Cadence::Interval(60),
        10,
        &["gcal", "sync", "-q", "-f", "json"],
        gcal_gate,
        adapters::gcal,
    ),
    step_with(
        "gmail",
        true,
        false,
        Cadence::Interval(60),
        20,
        &["gmail", "sync", "-q", "-f", "json"],
        no_gate,
        adapters::gmail,
    ),
    step_with(
        "gkeep",
        true,
        false,
        Cadence::Manual,
        20,
        &["gkeep", "pull", "-f", "json"],
        no_gate,
        adapters::gkeep,
    ),
    step_with(
        "refs",
        true,
        false,
        Cadence::Interval(15),
        30,
        &["ref", "scan", "-w", "-f", "json"],
        refs_gate,
        adapters::refs,
    ),
    step_with(
        "projects",
        false,
        true,
        Cadence::Interval(15),
        10,
        &["projects", "sync", "-f", "json"],
        projects_gate,
        adapters::projects,
    ),
    step_with(
        "tasks",
        false,
        true,
        Cadence::Interval(15),
        10,
        &["task", "reconcile", "--retry-timeout", "120", "-f", "json"],
        tasks_gate,
        adapters::tasks,
    ),
    step_with(
        "ideas",
        false,
        false,
        Cadence::Interval(15),
        10,
        &["ideas", "sync", "--settle", "10m", "-f", "json"],
        ideas_gate,
        adapters::ideas,
    ),
    step_with(
        "tidy",
        false,
        false,
        Cadence::Interval(15),
        10,
        &["task", "tidy", "-a", "--settle", "10m", "-f", "json"],
        no_gate,
        adapters::tidy,
    ),
];
