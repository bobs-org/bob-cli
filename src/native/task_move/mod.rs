//! Pure snapshot planner for `bob task move`.
//!
//! Selection, block movement, identity validation, collision renaming, and
//! vault-wide link repair run against in-memory note postimages. Filesystem
//! writes belong to the command adapter.

pub(crate) mod command;
pub(crate) mod plan;
pub(crate) mod restore;
#[cfg(test)]
mod tests;
pub(crate) mod transplant;

pub(crate) use command::{
    build_cli, compute_move_relocation, rescan_markdown_paths, run,
    scan_snapshot, SnapshotScan,
};
#[cfg(test)]
pub(crate) use plan::load_vault_snapshot;
pub(crate) use plan::{
    list_task_move_destinations, movable_roots, plan_task_move,
    plan_task_move_with, reopen_task_root_line, resolve_movable,
    task_block_has_merge_tombstone, trim_emptied_month_headings,
    IdCollisionPolicy, Ineligible, MovableRoot, MovePlacement, MovePlan,
    MoveRecord, MoveRequest, MoveSelector, PlanError, TaskCandidate,
    TaskMoveDestination, VaultSnapshot,
};
pub(crate) use restore::{build_cli as build_restore_cli, run as run_restore};
