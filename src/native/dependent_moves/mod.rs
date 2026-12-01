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
mod rewrite;
mod types;

#[cfg(test)]
mod tests;

pub(crate) use absorb::absorb_plain_links_between;
pub(crate) use discovery::{
    dependent_waits_on, find_open_dependents, resolve_dependency_identity,
};
pub(crate) use rewrite::remove_blocks_entry;
pub(crate) use types::{
    CyclePolicy, DependentMovePlan, MissingIdPolicy, MoveContext, MoveError,
    MovePolicy, MoveRequest,
};

use graph::validate_repoint_cycles;
use rewrite::{repoint_dependents, stamp_target_dependency_id};

/// Plan and apply source-to-target dependency rewrites on `staged`.
///
/// Merge uses [`MovePolicy::MERGE`]: complete-batch cycle refusal,
/// missing-id refusal, and no MOVED records. Label Stay/Mint/record
/// handling lands in bob-cli-sd.4.1.2.
pub(crate) fn plan_dependent_moves(
    staged: &mut BTreeMap<PathBuf, String>,
    request: &MoveRequest,
    context: &MoveContext<'_>,
    policy: MovePolicy,
) -> Result<DependentMovePlan, MoveError> {
    let sources: BTreeSet<(PathBuf, String)> =
        request.sources.iter().cloned().collect();
    let dependents = find_open_dependents(staged, &sources, context);
    let Some(target) = request.targets.first() else {
        return Ok(DependentMovePlan {
            dependents,
            repointed: Vec::new(),
            warnings: Vec::new(),
        });
    };

    match policy.on_cycle {
        CyclePolicy::Refuse => {
            let repoints: Vec<((PathBuf, String), (PathBuf, String))> =
                dependents
                    .iter()
                    .filter_map(|dependent| {
                        let block_id = dependent.block_id.as_ref()?;
                        Some((
                            (dependent.path.clone(), block_id.clone()),
                            target.clone(),
                        ))
                    })
                    .filter(|(dependent, _)| dependent != target)
                    .collect();
            validate_repoint_cycles(staged, &repoints, &sources, context)?;
        }
        CyclePolicy::Stay => {
            return Err(MoveError::new(
                "dependent_move_policy_unimplemented",
                "Stay cycle policy is implemented in a later phase",
            ));
        }
    }

    match policy.missing_id {
        MissingIdPolicy::Refuse => {}
        MissingIdPolicy::Mint => {
            return Err(MoveError::new(
                "dependent_move_policy_unimplemented",
                "Mint missing-id policy is implemented in a later phase",
            ));
        }
    }
    if policy.record {
        return Err(MoveError::new(
            "dependent_move_policy_unimplemented",
            "MOVED recording is implemented in a later phase",
        ));
    }

    let (repointed, warnings) =
        repoint_dependents(staged, &dependents, &sources, target, context)?;
    if !repointed.is_empty() {
        stamp_target_dependency_id(staged, target, context);
    }
    Ok(DependentMovePlan {
        dependents,
        repointed,
        warnings,
    })
}
