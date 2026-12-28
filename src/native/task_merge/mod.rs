//! Pure task-merge planning primitives.
//!
//! The module exposes a complete pure planner alongside the internal helpers
//! that prepare payloads, retire sources, and compose ledger offers.

mod command;
mod containers;
mod keyed;
mod note_place;
mod note_sections;
mod payload;
mod plain_rows;
mod plan;
mod question;
mod reading;
pub(crate) mod refusals;
mod retirement;
mod summary;
mod types;

#[cfg(test)]
mod tests;

// The planner integration phase will consume this preparation entry point.
pub(crate) use command::{build_cli, run};
pub(crate) use note_place::{
    is_album, note_holds_tasks, place_lines, record_album_folder,
    settle_container,
};
// Capture's `>` menus name places as the planner resolves them.
pub(crate) use note_sections::NoteSections;
#[allow(unused_imports)]
pub(crate) use payload::prepare_task_merge;
// Source eligibility shared with capture's `<` picker, pending context, and
// demote.
pub(crate) use payload::{
    open_subtask_count, open_subtasks, open_subtasks_refusal,
    project_open_work_refusal, source_can_merge, source_identity_refusal,
    source_indent_unit,
};
// The parent merge-label phase will call the planner through this module.
#[allow(unused_imports)]
pub(crate) use plan::plan_task_merge;
pub(crate) use question::target_is_question;
pub(crate) use reading::is_reading;
// Later planner phases consume these crate-internal preparation records.
#[allow(unused_imports)]
pub(crate) use retirement::{
    apply_retirement, classify_source, closed_source_refusal,
    configured_merge_label, normalize_merge_label, overlapping_effect_keys,
    section_provenance_reason, RetirementReports, SourceOutcome,
};
// One wording for `bob task merge` and capture.
pub(crate) use summary::{
    headline, source_detail, transfer_copy, TransferCopy,
};
#[allow(unused_imports)]
pub(crate) use types::{
    format_merge_origin, DailyNoteReadState, MergeConsequence, MergeContainer,
    MergeContext, MergeError, MergeGesture, MergeLineOrigin, MergeNoteKind,
    MergeOffer, MergeOutcome, MergePlan, MergeRecord, MergeRelationPolicy,
    MergeRequest, MergeTargetDescriptor, MergeTaskDescriptor, PayloadInsertion,
    PreparedContainer, PreparedContainerKind, PreparedMerge, PreparedPayload,
    PreparedSource, SourceDisposition,
};
