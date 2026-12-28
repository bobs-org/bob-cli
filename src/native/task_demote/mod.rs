//! Demote: a task becomes a requirement again, or the note it came from,
//! without losing its block ID (`docs/task-demote.md`).
//!
//! [`plan_task_demote`] is pure. It reads a vault snapshot and returns every
//! note it would change. `command` previews or writes those notes.
//!
//! - `source` holds the task's block and says what a link names.
//! - `refusals` lists the tasks that must stay tasks.
//! - `home` finds the row or the task that takes it back.
//! - `row` turns the task line into words, and names what it drops.
//! - `branch` lays the block out one level deeper.

mod branch;
mod command;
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

pub(crate) use command::{build_cli, run, subject_prefix};
use plan::plan_task_demote;
#[cfg(test)]
use types::DemoteError;
use types::{DemoteContext, DemotePlan, DemoteRequest, DemoteTarget};
