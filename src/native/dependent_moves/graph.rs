//! Graph reachability and merge's all-proposals cycle refusal.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use super::types::{display_identity, MoveContext, MoveError};
use crate::native::task_status_hooks;

/// Whether `from` reaches `to` following `edges`.
pub(crate) fn reaches(
    edges: &BTreeMap<(PathBuf, String), BTreeSet<(PathBuf, String)>>,
    from: &(PathBuf, String),
    to: &(PathBuf, String),
) -> bool {
    let mut visited: BTreeSet<(PathBuf, String)> = BTreeSet::new();
    let mut stack = vec![from.clone()];
    while let Some(node) = stack.pop() {
        if node == *to && node != *from {
            return true;
        }
        if !visited.insert(node.clone()) {
            continue;
        }
        if let Some(next) = edges.get(&node) {
            for target in next {
                if target == to {
                    return true;
                }
                if !visited.contains(target) {
                    stack.push(target.clone());
                }
            }
        }
    }
    false
}

/// Validate the proposed batch graph: every `D -> T` repoint must not
/// let `T` reach `D`. Existing unrelated cycles never refuse an
/// unchanged repeat because only proposed edges are tested.
pub(crate) fn validate_repoint_cycles(
    notes: &BTreeMap<PathBuf, String>,
    repoints: &[((PathBuf, String), (PathBuf, String))],
    sources: &BTreeSet<(PathBuf, String)>,
    context: &MoveContext<'_>,
) -> Result<(), MoveError> {
    let mut edges =
        task_status_hooks::merge_dependency_edges(notes, context.task_settings);
    for (dependent, target) in repoints {
        let targets = edges.entry(dependent.clone()).or_default();
        targets.retain(|current| !sources.contains(current));
        targets.insert(target.clone());
    }
    for (dependent, target) in repoints {
        if reaches(&edges, target, dependent) {
            return Err(MoveError::new(
                "merge_dependency_cycle",
                format!(
                    "“{}” would wait on “{}”, which already waits on it",
                    display_identity(dependent),
                    display_identity(target),
                ),
            ));
        }
    }
    Ok(())
}
