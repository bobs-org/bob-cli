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

/// Temporary label-policy surface: constructed by the Stay/Mint/record
/// path and its tests now, and by capture/relate once bob-cli-sd.5 wires
/// `MovePolicy::LABEL`. Remove each `not(test)` allowance below when that
/// phase lands its first production caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CyclePolicy {
    /// Refuse the whole batch, matching merge MG7.
    Refuse,
    /// Keep D on S and continue. Label path in bob-cli-sd.4.1.2.
    #[cfg_attr(not(test), allow(dead_code))]
    Stay,
}

/// Missing-block-id handling for an open dependent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MissingIdPolicy {
    /// Refuse the whole batch, matching merge's idless dependent error.
    Refuse,
    /// Mint a block id when a move is accepted. Label path in
    /// bob-cli-sd.4.1.2.
    #[cfg_attr(not(test), allow(dead_code))]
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

    /// Moving close labels: per-proposal stay reasons, mint-on-accept,
    /// and one frozen MOVED line per source and accepting target.
    /// `docs/task-relations.md` MD3/MD5.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const LABEL: Self = Self {
        on_cycle: CyclePolicy::Stay,
        missing_id: MissingIdPolicy::Mint,
        record: true,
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
    /// Vault-relative previous-daily note, when the caller knows it.
    /// Dependents that live there are read-only: untouched and warned.
    /// Merge passes `None`, preserving its existing behavior.
    pub(crate) previous_daily: Option<&'a Path>,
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

/// Whether one label-move target can hold dependents.
/// `docs/task-relations.md` MD3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetVerdict {
    /// Open, writable, live, and not an Event Task.
    Accepts,
    /// Target task is closed or missing.
    Closed,
    /// Target note lives under the top-level `done/` archive.
    Archived,
    /// Target is an Event Task in a canonical daily `## Events` section.
    EventTask,
    /// Target lives in the caller-supplied previous-daily note.
    ReadOnly,
}

impl TargetVerdict {
    /// Stable MD7 contract code.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Accepts => "accepts",
            Self::Closed => "closed",
            Self::Archived => "archived",
            Self::EventTask => "event_task",
            Self::ReadOnly => "read_only",
        }
    }
}

/// Why one open dependent stays on its source. MD3 reason codes are final.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StayReason {
    /// D is one of the close targets.
    IsTarget,
    /// T waits on D against the proposed batch graph.
    Cycle,
    /// D waits on its own project task, or D is a `^prj` task and T
    /// sits inside its project.
    ProjectInternal,
    /// No target could hold D.
    TargetUnavailable,
    /// D's Depends-On line is malformed or uncertain; untouched.
    MalformedLine,
    /// D lives in the read-only previous-daily note; untouched.
    ReadOnly,
}

impl StayReason {
    /// Stable MD3 contract code.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::IsTarget => "is_target",
            Self::Cycle => "cycle",
            Self::ProjectInternal => "project_internal",
            Self::TargetUnavailable => "target_unavailable",
            Self::MalformedLine => "malformed_line",
            Self::ReadOnly => "read_only",
        }
    }
}

/// One target's eligibility, classified once per invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct MoveTarget {
    pub(crate) identity: (PathBuf, String),
    pub(crate) verdict: TargetVerdict,
}

/// One dependent that now waits on a target.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct MovedRow {
    pub(crate) path: PathBuf,
    /// One-based line in the final staged text.
    pub(crate) line: usize,
    pub(crate) block_id: Option<String>,
    pub(crate) text: String,
    pub(crate) target: (PathBuf, String),
    pub(crate) target_text: String,
    /// True only when this invocation minted D's `^id`.
    pub(crate) minted_block_id: bool,
}

/// One open dependent left on its source.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct StayedRow {
    pub(crate) path: PathBuf,
    /// One-based line in the final staged text.
    pub(crate) line: usize,
    pub(crate) block_id: Option<String>,
    pub(crate) text: String,
    pub(crate) reason: StayReason,
}

/// Structured warning for untouched dependents. Merge-style plain-string
/// warnings keep flowing through `warnings`; these carry the MD7 code
/// for `malformed_line` and `read_only` stays.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct StayWarning {
    pub(crate) code: &'static str,
    pub(crate) reason: StayReason,
    pub(crate) message: String,
}

/// Result of a planning pass over a staged note map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DependentMovePlan {
    /// Open dependents discovered against the pre-edit staged bytes.
    pub(crate) dependents: Vec<OpenDependent>,
    /// Deduplicated `path#^id` identities that were rewritten.
    pub(crate) repointed: Vec<String>,
    /// Plain-string warnings (merge unresolved-link keeps and their
    /// label-policy equivalents).
    pub(crate) warnings: Vec<String>,
    /// Overall verdict: `accepts` when any target accepts, else the
    /// first target's verdict in authored order.
    pub(crate) target_verdict: TargetVerdict,
    /// Per-target eligibility in authored target order.
    pub(crate) targets: Vec<MoveTarget>,
    /// Aggregate deduplicated `(D, T)` moves.
    pub(crate) moved: Vec<MovedRow>,
    /// Open dependents left on their source.
    pub(crate) stayed: Vec<StayedRow>,
    /// Exact MOVED line texts written on sources, in source order then
    /// authored target order.
    pub(crate) moved_lines: Vec<String>,
    /// Structured warnings for untouched dependents.
    pub(crate) stay_warnings: Vec<StayWarning>,
    /// Requested sources skipped without writes, as `path#^id` strings.
    pub(crate) skipped_sources: Vec<String>,
    /// Plain LINKS entries absorbed between each moved `(D, T)` pair,
    /// both directions, per MG21.
    pub(crate) absorbed_plain_links:
        Vec<crate::native::task_relations::ties::AbsorbedPlainLink>,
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
