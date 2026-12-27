//! Demote: a task becomes a requirement again, or the note it came from,
//! without losing its block ID (`docs/task-demote.md`).
//!
//! [`plan_task_demote`] is pure. It reads a vault snapshot and returns every
//! note it would change; the command that writes them comes later.
//!
//! - `source` holds the task's block and says what a link names.
//! - `refusals` lists the tasks that must stay tasks.
//! - `home` finds the row or the task that takes it back.
//! - `row` turns the task line into words, and names what it drops.
//! - `branch` lays the block out one level deeper.

mod branch;
mod home;
mod plan;
mod refusals;
mod row;
mod source;
mod types;

#[cfg(test)]
mod round_trip;
#[cfg(test)]
mod tests;

// `bob task demote` is the caller; until it lands only tests plan demotes.
#[allow(unused_imports)]
pub(crate) use plan::plan_task_demote;
#[allow(unused_imports)]
pub(crate) use types::{
    DemoteContext, DemoteError, DemoteHome, DemoteHomeKind, DemoteHomeOwner,
    DemotePlan, DemoteRequest, DemoteTarget, DemotedTask, DroppedKind,
    DroppedPart,
};
