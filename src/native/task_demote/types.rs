//! What demote is asked, what it needs, and what it plans.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;
use serde::Serialize;

use crate::native::{
    config::PlanConfig,
    note_tasks::NoteTaskSettings,
    task_move::{
        transplant::{OwnedRepairError, RenameRecord, RepairedFile},
        VaultSnapshot,
    },
    vault_links::NoteIndex,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DemoteRequest {
    /// The task, as `note:id` or `[[note#^id]]`.
    pub(crate) task: String,
    pub(crate) target: DemoteTarget,
}

/// Where the task should go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DemoteTarget {
    /// Back to the one `[>]` row that links to it.
    Home,
    /// Under this task, as `note:id` or `[[note#^id]]` (`--into`).
    Into(String),
    /// In place of exactly this row (`--row`). `line` counts from one.
    Row { note: String, line: usize },
}

/// What the planner cannot read from the snapshot's notes.
#[derive(Clone, Copy)]
pub(crate) struct DemoteContext<'a> {
    pub(crate) settings: &'a NoteTaskSettings,
    /// Every note of the snapshot.
    pub(crate) note_index: &'a NoteIndex,
    /// Which task type marks a question.
    pub(crate) config: &'a PlanConfig,
    pub(crate) mentions_enabled: bool,
    /// When the gesture ran: the birth minute of a requirement that gets a
    /// new home. Without one the requirement is written plain.
    pub(crate) minute: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DemoteError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    /// The task itself must stay one, but `bob task merge` would take it.
    /// `message` says so too.
    pub(crate) merge_works: bool,
}

impl DemoteError {
    pub(super) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            merge_works: false,
        }
    }
}

impl From<OwnedRepairError> for DemoteError {
    fn from(failed: OwnedRepairError) -> Self {
        Self::new(
            "demote_owned_repair",
            format!(
                "could not verify owned link repair in {}: {}",
                failed.path.display(),
                failed.detail
            ),
        )
    }
}

/// The task as it stood before the write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DemotedTask {
    pub(crate) path: PathBuf,
    /// Counts from one.
    pub(crate) line: usize,
    pub(crate) block_id: String,
    pub(crate) title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DemoteHomeKind {
    /// It took the place of a requirement row that linked to it.
    Row,
    /// It took the place of a plain link bullet, and is a note again.
    Note,
    /// It became the last requirement of the chosen task.
    Task,
}

/// The task that owns the row now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DemoteHomeOwner {
    /// After the write, counted from one.
    pub(crate) line: usize,
    pub(crate) block_id: Option<String>,
    pub(crate) title: String,
}

/// Where the task went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DemoteHome {
    pub(crate) kind: DemoteHomeKind,
    pub(crate) path: PathBuf,
    /// The row after the write, counted from one.
    pub(crate) line: usize,
    /// The ID the row ends in, which another note may have made longer.
    pub(crate) block_id: String,
    /// The row as it reads.
    pub(crate) text: String,
    /// `None` when a plain link bullet stood outside every task.
    pub(crate) owner: Option<DemoteHomeOwner>,
    /// The requirement's depth; `None` for a note.
    pub(crate) depth: Option<usize>,
}

/// One field of the task line that a requirement or a note cannot hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DroppedPart {
    pub(crate) kind: DroppedKind,
    /// The field's key, or `status` for a lane.
    pub(crate) name: String,
    pub(crate) value: String,
}

/// Reports list the parts in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DroppedKind {
    Priority,
    Schedule,
    Type,
    Lane,
    Freshness,
    Field,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DemotePlan {
    /// Every note the write changes.
    pub(crate) postimages: BTreeMap<PathBuf, String>,
    /// The order to write them in: the row's note first, and the note that
    /// loses the task last, so an interrupted write never loses the task.
    pub(crate) write_order: Vec<PathBuf>,
    pub(crate) task: DemotedTask,
    pub(crate) home: DemoteHome,
    /// The row and everything under it, as written, without line endings.
    pub(crate) rows: Vec<String>,
    /// Requirements that came along, at any depth.
    pub(crate) requirements: usize,
    /// Notes, drawers, and logs that came along directly under the row.
    pub(crate) notes: usize,
    pub(crate) dropped: Vec<DroppedPart>,
    /// Links to the row or anything in it that keep working.
    pub(crate) links_kept: usize,
    /// The new owner's own notes that moved into its `**Notes**` drawer,
    /// because this is its first requirement.
    pub(crate) owner_notes_filed: usize,
    pub(crate) renamed_block_ids: Vec<RenameRecord>,
    pub(crate) repaired_files: Vec<RepairedFile>,
}

pub(super) fn note_contents<'a>(
    snapshot: &'a VaultSnapshot,
    path: &Path,
) -> Result<&'a str, DemoteError> {
    snapshot.notes.get(path).map(String::as_str).ok_or_else(|| {
        DemoteError::new(
            "task_not_found",
            format!("no note matches `{}`", path.display()),
        )
    })
}
