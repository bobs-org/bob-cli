//! Neutral types for the shared dependency-move engine.

use std::path::{Path, PathBuf};

use crate::native::{note_tasks::NoteTaskSettings, vault_links::NoteIndex};

/// One open task that waits on a move source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct OpenDependent {
    pub(crate) path: PathBuf,
    pub(crate) block_id: Option<String>,
    pub(crate) description: String,
    pub(crate) line_index: usize,
}

/// Cycle handling for a proposed `(D, T)` replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CyclePolicy {
    /// Refuse the whole batch, matching merge MG7.
    Refuse,
    /// Keep D on S and continue. Label path in bob-cli-sd.4.1.2.
    #[allow(dead_code)]
    Stay,
}

/// Missing-block-id handling for an open dependent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MissingIdPolicy {
    /// Refuse the whole batch, matching merge's idless dependent error.
    Refuse,
    /// Mint a block id when a move is accepted. Label path in
    /// bob-cli-sd.4.1.2.
    #[allow(dead_code)]
    Mint,
}

/// Policy knobs for [`super::plan_dependent_moves`].
///
/// Merge uses [`MovePolicy::MERGE`] (`Refuse` / `Refuse` / `false`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MovePolicy {
    pub(crate) on_cycle: CyclePolicy,
    pub(crate) missing_id: MissingIdPolicy,
    pub(crate) record: bool,
}

impl MovePolicy {
    /// Merge retirement: refuse cycles and missing ids, write no MOVED.
    pub(crate) const MERGE: Self = Self {
        on_cycle: CyclePolicy::Refuse,
        missing_id: MissingIdPolicy::Refuse,
        record: false,
    };
}

/// Ordered sources and targets for one planning invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MoveRequest {
    pub(crate) sources: Vec<(PathBuf, String)>,
    pub(crate) targets: Vec<(PathBuf, String)>,
}

/// Caller-supplied facts. The planner never reads disk, config, or a clock.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MoveContext<'a> {
    pub(crate) task_settings: &'a NoteTaskSettings,
    pub(crate) note_index: &'a NoteIndex,
}

/// Shared-engine failure. Merge maps `code`/`message` onto `MergeError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MoveError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl MoveError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Result of a refusing-policy planning pass over a staged note map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DependentMovePlan {
    /// Open dependents discovered against the pre-edit staged bytes.
    pub(crate) dependents: Vec<OpenDependent>,
    /// Deduplicated `path#^id` identities that were rewritten.
    pub(crate) repointed: Vec<String>,
    pub(crate) warnings: Vec<String>,
}

/// Display `note#^id` the way merge error copy already does.
pub(crate) fn display_identity(identity: &(PathBuf, String)) -> String {
    format!("{}#^{}", identity.0.display(), identity.1)
}

/// Join staged note lines while preserving CRLF and the final newline.
pub(crate) fn join_note_lines(contents: &str, lines: &[String]) -> String {
    let ending =
        crate::native::task_dependencies::format::note_line_ending(contents);
    let final_newline =
        crate::native::task_dependencies::format::has_final_newline(contents);
    let mut updated = lines.join(ending);
    if final_newline && !lines.is_empty() {
        updated.push_str(ending);
    }
    updated
}

/// Vault-relative path as a stable string for reports.
pub(crate) fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
