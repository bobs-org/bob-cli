//! Guarded note writes for `bob task reconcile` and later archive apply.
//!
//! Snapshot the planning read-set, stage replacements and creates as uniquely
//! created temporaries, apply explicit removals as a missing postimage, retain
//! recoverable originals (including original absence and proposed absence),
//! and refuse to overwrite a vault that changed underfoot.

#![allow(clippy::result_large_err, clippy::type_complexity)]

mod apply;
mod model;
mod preflight;
mod recovery;
mod snapshot;
mod staging;
#[cfg(test)]
mod tests;

pub(crate) use apply::{
    apply_plan, apply_reconcile_plan, refuse_agent_requests,
};
pub(crate) use model::{
    new_run_id, ApplyError, ApplyOutcome, ApplySession, CaptureError,
    InputKind, InputSnapshot, PlannedWrite, ReasonCode, WritePlan,
};
pub(crate) use preflight::{verify_quiet_without_sleep, wait_quiet_period};
pub(crate) use snapshot::{
    capture_optional, capture_required, planned_write, push_new_inputs,
    snapshot_for_path,
};
// Archive rename-following is the first production caller.
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use snapshot::planned_remove;
