//! Shared dependency-move engine extracted from task merge.
//!
//! Discovery, graph checks, Depends-On rewrites, BLOCKS mirrors, target
//! `[id::]` stamping, and plain-link absorption live here. Merge calls
//! [`plan_dependent_moves`] with [`MovePolicy::MERGE`] and invokes
//! [`absorb_plain_links_between`] after source provenance (MG21). The
//! module never depends on merge payload, cancellation, command, or
//! report types, and never reads the filesystem, clock, or configuration.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

mod absorb;
mod discovery;
mod graph;
mod policy;
mod rewrite;
mod types;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod vector_tests;

pub(crate) use absorb::absorb_plain_links_between;
pub(crate) use discovery::{
    dependent_waits_on, find_open_dependents, resolve_dependency_identity,
};
pub(crate) use rewrite::remove_blocks_entry;
pub(crate) use types::{
    CyclePolicy, DependentMovePlan, MissingIdPolicy, MoveContext, MoveError,
    MovePolicy, MoveRequest, StayReason, TargetVerdict,
};

use graph::validate_repoint_cycles;
use rewrite::{repoint_dependents, stamp_target_dependency_id};

/// Plan and apply source-to-target dependency rewrites on `staged`.
///
/// Merge uses [`MovePolicy::MERGE`]: complete-batch cycle refusal,
/// missing-id refusal, and no MOVED records. Moving labels use
/// [`MovePolicy::LABEL`]: per-proposal stays, mint-on-accept, and frozen
/// MOVED records. Other policy combinations are rejected.
pub(crate) fn plan_dependent_moves(
    staged: &mut BTreeMap<PathBuf, String>,
    request: &MoveRequest,
    context: &MoveContext<'_>,
    policy: MovePolicy,
) -> Result<DependentMovePlan, MoveError> {
    match (policy.on_cycle, policy.missing_id, policy.record) {
        (CyclePolicy::Stay, MissingIdPolicy::Mint, true) => {
            policy::plan_label_moves(staged, request, context)
        }
        (CyclePolicy::Refuse, MissingIdPolicy::Refuse, false) => {
            plan_merge_moves(staged, request, context)
        }
        _ => Err(MoveError::new(
            "dependent_move_policy_unimplemented",
            "unsupported dependent-move policy combination",
        )),
    }
}

/// Merge retirement: complete-batch cycle refusal, missing-id refusal,
/// and no MOVED records. Byte-identical to the pre-extraction behavior.
fn plan_merge_moves(
    staged: &mut BTreeMap<PathBuf, String>,
    request: &MoveRequest,
    context: &MoveContext<'_>,
) -> Result<DependentMovePlan, MoveError> {
    let sources: BTreeSet<(PathBuf, String)> =
        request.sources.iter().cloned().collect();
    let dependents = find_open_dependents(staged, &sources, context);
    let Some(target) = request.targets.first() else {
        return Ok(DependentMovePlan {
            dependents,
            repointed: Vec::new(),
            warnings: Vec::new(),
            target_verdict: TargetVerdict::Accepts,
            targets: Vec::new(),
            moved: Vec::new(),
            stayed: Vec::new(),
            moved_lines: Vec::new(),
            stay_warnings: Vec::new(),
            skipped_sources: Vec::new(),
            absorbed_plain_links: Vec::new(),
        });
    };

    let repoints: Vec<((PathBuf, String), (PathBuf, String))> = dependents
        .iter()
        .filter_map(|dependent| {
            let block_id = dependent.block_id.as_ref()?;
            Some(((dependent.path.clone(), block_id.clone()), target.clone()))
        })
        .filter(|(dependent, _)| dependent != target)
        .collect();
    validate_repoint_cycles(staged, &repoints, &sources, context)?;

    let (repointed, warnings) =
        repoint_dependents(staged, &dependents, &sources, target, context)?;
    if !repointed.is_empty() {
        stamp_target_dependency_id(staged, target, context);
    }
    Ok(DependentMovePlan {
        dependents,
        repointed,
        warnings,
        target_verdict: TargetVerdict::Accepts,
        targets: Vec::new(),
        moved: Vec::new(),
        stayed: Vec::new(),
        moved_lines: Vec::new(),
        stay_warnings: Vec::new(),
        skipped_sources: Vec::new(),
        absorbed_plain_links: Vec::new(),
    })
}
