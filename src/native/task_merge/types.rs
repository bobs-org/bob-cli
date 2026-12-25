use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;

use super::super::{
    capture_drawers::DrawerCatalogRecord,
    capture_language::DrawerSelector,
    config::relations::CancelLabel,
    note_tasks::NoteTaskSettings,
    records::{area::AreaLookup, FolderIndex},
    task_complete::SuccessorSelection,
    task_locator::{LocatedTask, TaskLocator},
    task_move::transplant::{RenameRecord, RepairedFile},
    task_relations::ties::AbsorbedPlainLink,
    vault_links::NoteIndex,
};

/// Whether this merge came from an explicit task gesture or a relation label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MergeGesture {
    Explicit,
    Label,
}

/// A concrete destination shape. Selectors retain whether the caller supplied
/// a slug or an exact literal/title through `DrawerSelector::exact`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MergeContainer {
    Task(TaskLocator),
    Drawer(TaskLocator, DrawerSelector),
    Section {
        note: String,
        selector: DrawerSelector,
    },
    /// A note named without a section. A record files it under `## Notes`
    /// and a notebook above its first section; every other note refuses and
    /// says what to name.
    Note {
        note: String,
    },
    /// The notebook note to file beneath. Its locator reads like a task's, so
    /// callers with a vault tell them apart with `settle_container`.
    NoteBullet(TaskLocator),
}

impl MergeContainer {
    /// Whether this is a place in a note rather than a task or its drawer.
    pub(crate) fn is_note(&self) -> bool {
        matches!(
            self,
            Self::Section { .. } | Self::Note { .. } | Self::NoteBullet(_)
        )
    }
}

/// The kinds of note that hold no tasks and still take a merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MergeNoteKind {
    Record,
    Notebook,
    Prose,
}

/// The complete input to the pure merge engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeRequest {
    pub(crate) sources: Vec<TaskLocator>,
    pub(crate) target: MergeContainer,
    pub(crate) label: String,
    pub(crate) gesture: MergeGesture,
    pub(crate) selection: SuccessorSelection,
}

/// Daily-note state captured by the command adapter. A required read failure
/// stays distinct from an absent daily note; the planner never performs I/O.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum DailyNoteReadState {
    NotRead,
    Missing,
    Read(String),
    Failed(String),
}

/// Relation rendering policy needed by merge provenance and mirrors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MergeRelationPolicy {
    pub(crate) linked_from_lines: bool,
    pub(crate) linked_from_mentions: bool,
}

impl Default for MergeRelationPolicy {
    fn default() -> Self {
        Self {
            linked_from_lines: true,
            linked_from_mentions: true,
        }
    }
}

/// All changing environment/configuration facts are supplied by the caller.
/// This value contains no filesystem handles and reads no clock or catalog.
#[derive(Debug, Clone)]
pub(crate) struct MergeContext<'a> {
    pub(crate) today: NaiveDate,
    /// Minute stamp for Cancel Log entries written by this merge.
    pub(crate) stamp: String,
    /// The merge's one witnessed minute, from the same clock as `stamp`:
    /// the `[closed_at::]` of every source it retires and the req
    /// `[created_at::]` its new requirement head may gain on a task
    /// target. `None` writes the close date alone and no req field.
    pub(crate) close_minute: Option<NaiveDateTime>,
    /// The task target was created by the same gesture (a capture draft
    /// that wrote it), so a requirement merged into it is born with it and
    /// its head stays plain.
    pub(crate) target_born_in_gesture: bool,
    /// The task target is a question task. Only a question with no answer
    /// adopts a source's answer; `false` copies every answer as a note.
    pub(crate) target_is_question: bool,
    pub(crate) daily_path: PathBuf,
    pub(crate) daily_read: DailyNoteReadState,
    pub(crate) task_settings: &'a NoteTaskSettings,
    pub(crate) note_index: &'a NoteIndex,
    pub(crate) drawer_catalog: &'a BTreeMap<String, DrawerCatalogRecord>,
    pub(crate) relation_policy: MergeRelationPolicy,
    /// Configured successor labels, already normalized by the caller.
    pub(crate) successor_labels: &'a [CancelLabel],
    /// The agent that signs a dated record note. `None` when a person runs
    /// the merge.
    pub(crate) signer: Option<&'a str>,
    /// The destination record's album folder as the vault holds it
    /// ([`super::record_album_folder`]). `None` indexes the snapshot's notes.
    pub(crate) record_folder: Option<&'a FolderIndex>,
    /// The vault's areas and roots, when the destination record's album
    /// groups its index by root ([`load_album_areas`]).
    ///
    /// [`load_album_areas`]: crate::native::albums::write::load_album_areas
    pub(crate) record_areas: Option<&'a AreaLookup>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl MergeError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceDisposition {
    Open,
    Closed,
    /// A reading task bound for a note section: linked there, never retired.
    Linked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedSource {
    pub(crate) locator: TaskLocator,
    pub(crate) path: PathBuf,
    /// Original one-based line; later stages re-resolve the stable identity
    /// against staged bytes before writing.
    pub(crate) line: usize,
    pub(crate) block_id: String,
    pub(crate) title: String,
    pub(crate) previous_status: char,
    pub(crate) disposition: SourceDisposition,
    pub(crate) moved_lines: usize,
    pub(crate) moved_notes: usize,
    /// Notes that stay with a linked reading.
    pub(crate) kept_notes: usize,
    /// Copied checkbox rows written as plain bullets.
    pub(crate) plain_checkboxes: usize,
    /// Zero-based line of this source's new bullet in the destination's
    /// postimage. `None` when it wrote none.
    pub(crate) landing_line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreparedContainerKind {
    Task,
    Drawer {
        title: String,
        created: bool,
    },
    Section {
        title: String,
        created: bool,
    },
    /// The notes above a notebook's first section.
    Notebook,
    /// The notes beneath the notebook note that `block_id` names.
    NoteBullet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedContainer {
    pub(crate) path: PathBuf,
    pub(crate) kind: PreparedContainerKind,
    pub(crate) block_id: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) insertion_offset: usize,
    pub(crate) empty_heading: bool,
}

impl PreparedContainer {
    /// What a retired source's Cancel Log links, such as `lab#Ideas`. `None`
    /// for a task or its drawer, which get a relation instead.
    pub(crate) fn provenance_link(&self) -> Option<String> {
        let note = self.path.with_extension("").to_string_lossy().into_owned();
        match &self.kind {
            PreparedContainerKind::Task
            | PreparedContainerKind::Drawer { .. } => None,
            PreparedContainerKind::Section { title, .. } => {
                Some(format!("{note}#{title}"))
            }
            PreparedContainerKind::Notebook => Some(note),
            PreparedContainerKind::NoteBullet => {
                let block_id = self.block_id.as_deref()?;
                Some(format!("{note}#^{block_id}"))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedPayload {
    pub(crate) source_index: usize,
    pub(crate) source_path: PathBuf,
    pub(crate) contents: String,
}

/// One inserted payload group's source identity and its exact destination
/// extent in `PreparedMerge::postimages` coordinates (0-based lines).
/// Internal only: never serialized, never written to vault bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PayloadInsertion {
    pub(crate) source_path: PathBuf,
    pub(crate) source_block_id: String,
    pub(crate) start_line: usize,
    pub(crate) line_count: usize,
}

/// One final merged line's provenance in `MergePlan::postimages`
/// coordinates (0-based line). `origin` is
/// `"<relative_path>#^<block_id>"` matching `merges[].source`.
/// Internal only: never serialized as a separate key; the capture
/// adapter folds it into `task_blocks[].lines[].origin`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeLineOrigin {
    pub(crate) path: PathBuf,
    pub(crate) line: usize,
    pub(crate) origin: String,
}

/// Format a merge origin identity: vault-relative path with `/`
/// separators plus `#^block`.
pub(crate) fn format_merge_origin(path: &PathBuf, block_id: &str) -> String {
    let relative = path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/");
    format!("{relative}#^{block_id}")
}

/// Internal preparation stage. It carries payload postimages and the complete
/// consulted note set, but is not a successful public merge plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedMerge {
    pub(crate) container: Option<PreparedContainer>,
    pub(crate) sources: Vec<PreparedSource>,
    pub(crate) payloads: Vec<PreparedPayload>,
    pub(crate) postimages: BTreeMap<PathBuf, String>,
    pub(crate) renamed_block_ids: Vec<RenameRecord>,
    pub(crate) repaired_files: Vec<RepairedFile>,
    pub(crate) read_paths: BTreeSet<PathBuf>,
    pub(crate) warnings: Vec<String>,
    pub(crate) insertion_dest: Option<PathBuf>,
    pub(crate) insertion_origins: Vec<PayloadInsertion>,
}

/// Fully composed pure merge plan. Only changed postimages are present;
/// `write_order` keeps destination-before-source staging deterministic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergePlan {
    pub(crate) postimages: BTreeMap<PathBuf, String>,
    pub(crate) write_order: Vec<PathBuf>,
    pub(crate) records: Vec<MergeRecord>,
    pub(crate) renamed_block_ids: Vec<RenameRecord>,
    pub(crate) repaired_files: Vec<RepairedFile>,
    pub(crate) warnings: Vec<String>,
    /// Every note consulted from the supplied snapshot. The adapter adds
    /// its vault scan-path set to this read set before guarded writes.
    pub(crate) read_paths: BTreeSet<PathBuf>,
    #[serde(skip)]
    pub(crate) merge_line_origins: Vec<MergeLineOrigin>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MergeOutcome {
    Merged,
    /// A reading task was linked in a note section and stays as it was.
    Linked,
    Unchanged,
    AlreadyClosed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MergeTaskDescriptor {
    pub(crate) path: PathBuf,
    /// Empty for a source named by its stable key.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) block_id: String,
    /// The stable key (`path@hex8[~N]`) that named a source with no ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) key: Option<String>,
    pub(crate) line: usize,
    pub(crate) title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MergeTargetDescriptor {
    pub(crate) path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) block_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) drawer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) section: Option<String>,
    pub(crate) kind: String,
    /// Set for a record, notebook, or prose note, together with the note's
    /// `title`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) note_kind: Option<MergeNoteKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) line: Option<usize>,
    pub(crate) created: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) status_symbol: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) status_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MergeConsequence {
    pub(crate) kind: String,
    pub(crate) tone: String,
    pub(crate) text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MergeOffer {
    pub(crate) key: String,
    pub(crate) n: usize,
    pub(crate) group: String,
    pub(crate) selected: bool,
    pub(crate) entry_name: String,
    pub(crate) entry_role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) merged_from: Option<String>,
}

/// One source result in source argument order, shared by command and
/// capture adapters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MergeRecord {
    pub(crate) source: MergeTaskDescriptor,
    pub(crate) target: MergeTargetDescriptor,
    pub(crate) label: String,
    pub(crate) outcome: MergeOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) previous_status: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) previous_status_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) status_symbol: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) status_name: Option<String>,
    pub(crate) moved_lines: usize,
    pub(crate) moved_notes: usize,
    pub(crate) dependents_repointed: Vec<String>,
    pub(crate) prerequisites_left: Vec<String>,
    pub(crate) successors_orphaned: Vec<String>,
    pub(crate) links_pruned: usize,
    pub(crate) absorbed_plain_links: Vec<AbsorbedPlainLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) consequences: Vec<MergeConsequence>,
    pub(crate) offers: Vec<MergeOffer>,
    pub(crate) message: String,
    /// The source is a reading task that this merge links instead of
    /// retiring. The outcome alone cannot say so once it is `unchanged`.
    #[serde(skip)]
    pub(crate) is_reading: bool,
    /// Zero-based line of the new bullet in the target note's postimage, and
    /// of the cancelled original in the source note's. `None` when this merge
    /// wrote no bullet or cancelled nothing. Settling can move both, so
    /// `bob task merge` reports them only after it has settled the notes.
    #[serde(skip)]
    pub(crate) landing_line: Option<usize>,
    #[serde(skip)]
    pub(crate) retired_line: Option<usize>,
}

impl From<&LocatedTask> for SourceDisposition {
    fn from(task: &LocatedTask) -> Self {
        if task.task.status_type.is_open() {
            Self::Open
        } else {
            Self::Closed
        }
    }
}

/// Re-resolve a stable locator to the canonical `note:block-id` spelling.
pub(crate) fn locator_text(locator: &TaskLocator) -> String {
    format!("{}:{}", locator.note, locator.block_id)
}
