//! Shared policy-adjacent types and copy for relation-successor planning.
//!
//! The classifier phase consumes these types; this phase establishes its
//! target/event/held vocabulary and the single presentation API.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::native::agent_tags;
use crate::native::agents::links::agent_link_spans;
use crate::native::config::relations::CancelLabel;
use crate::native::vault_links::NoteIndex;
use crate::native::walks::agents::{AgentNotes, Reading};

pub(crate) mod classify;
pub(crate) mod copy;

// Public to the remaining relation-successor phases through this module.
#[allow(unused_imports)]
pub(crate) use classify::*;
#[allow(unused_imports)]
pub(crate) use copy::*;

pub(crate) use copy::{
    EventKind as RelationEventKind, FoldCopy as RelationFoldCopy,
    GroupCopy as RelationGroupCopy, HeldNoticeCopy as RelationHeldCopy,
    HeldReason as RelationHeldCopyReason,
    PickedNoticeCopy as RelationPickedNoticeCopy, ReleaseState,
    StructuredWarning,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct RelationTarget {
    pub(crate) note_path: PathBuf,
    pub(crate) block_id: String,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// A successor insertion coordinate in the post-gesture day text.
/// `line` is a 0-based logical line, normally the position where the
/// parked target's first removed Task Link bullet stood. `note_path`
/// identifies that day note and is checked against the planner's day.
pub(crate) struct RelationSlotAnchor {
    pub(crate) note_path: PathBuf,
    pub(crate) line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RelationEvent {
    pub(crate) target: RelationTarget,
    pub(crate) kind: RelationEventKind,
    /// Explicit only for gestures that name a placement slot (for example,
    /// a capture unlink); ordinary close gestures use their context.
    pub(crate) slot: Option<RelationSlotAnchor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RelationHeldReason {
    AlreadyPlanned,
    AlreadyStarted,
    /// The source carries `#agent`, or an agent it links is not over yet.
    HasAgent {
        /// The task whose landing starts the agent, when one of the
        /// source's own labels holds it.
        starts_after: Option<RelationTarget>,
    },
    WaitsFor(Vec<RelationTarget>),
    Blocked {
        waits_on: Vec<RelationTarget>,
        scheduled: Option<String>,
        project: Option<PathBuf>,
    },
    #[allow(dead_code)] // Copy builders still match these held reasons.
    Scheduled(String),
    #[allow(dead_code)] // Copy builders still match these held reasons.
    Project,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RelationHeldRow {
    pub(crate) source: RelationTarget,
    pub(crate) source_line: usize,
    pub(crate) status_symbol: char,
    pub(crate) reason: RelationHeldReason,
    pub(crate) triggering_targets: Vec<RelationTarget>,
    pub(crate) label: String,
    pub(crate) key: String,
    pub(crate) event: RelationEventKind,
}

/// What the classifier knows about the agents of relation sources.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RelationAgents {
    /// `agents.folder`, where every agent note is.
    pub(crate) folder: String,
    /// The linked agent notes whose run is not over, without `.md`.
    pub(crate) working: BTreeSet<String>,
    /// Keys of the labels that hold an agent.
    pub(crate) wait_labels: BTreeSet<String>,
}

impl RelationAgents {
    /// Read every agent that a line of `source_texts` links.
    pub(crate) fn read<'a>(
        source_texts: impl Iterator<Item = &'a str>,
        notes: &mut AgentNotes<'_>,
        folder: &str,
        wait_labels: BTreeSet<String>,
    ) -> Self {
        let working = source_texts
            .flat_map(str::lines)
            .flat_map(|line| agent_link_spans(line, folder))
            .filter(|link| {
                matches!(
                    notes.reading(link),
                    Reading::Run(run) if !run.is_over()
                )
            })
            .map(|link| link.note_path().to_owned())
            .collect();
        Self {
            folder: folder.to_owned(),
            working,
            wait_labels,
        }
    }

    /// The task asks for an agent, or has one that is not over yet.
    pub(crate) fn has_agent(&self, task_line: &str) -> bool {
        Self::is_tagged(task_line)
            || agent_link_spans(task_line, &self.folder)
                .iter()
                .any(|link| self.working.contains(link.note_path()))
    }

    pub(crate) fn is_tagged(task_line: &str) -> bool {
        !agent_tags::line_tags(task_line).is_empty()
    }
}

/// Optional relation-successor engine input for [`plan_successors`].
///
/// Capture `!`, complete-label, Pomodoro-close, and unlink callers pass
/// `Some` after the cheap gate.
/// Source texts and the narrow target reader are derived from the
/// planner's held snapshot (`snapshot` + `note_texts`); this struct
/// supplies the remaining relation facts: effective labels, parked-only
/// events (Done events are derived from `completed`), relation-snapshot
/// completeness, previous-daily identity, and any targets to report as
/// explicitly unavailable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RelationSuccessorInput {
    pub(crate) labels: Vec<CancelLabel>,
    pub(crate) parked: Vec<RelationEvent>,
    pub(crate) relation_snapshot_complete: bool,
    /// Completeness of the dependency proof included for relation-source
    /// R4. It remains independent of `SuccessorInput.snapshot_complete`,
    /// which controls normal recovery and pull-ins.
    pub(crate) dependency_snapshot_complete: bool,
    pub(crate) previous_daily: Option<PathBuf>,
    pub(crate) unavailable_targets: BTreeSet<PathBuf>,
    pub(crate) agents: RelationAgents,
}

/// Combine Done events derived from `completed` with caller-supplied
/// parked events. Callers supply parked-only gestures; the planner derives
/// Done events from every completed task with a block ID.
pub(crate) fn relation_events_for_planner(
    completed: &[crate::native::task_complete::successors::CompletedTask],
    parked: &[RelationEvent],
) -> Vec<RelationEvent> {
    let mut events = Vec::new();
    for task in completed {
        if task.block_id.is_empty() {
            continue;
        }
        events.push(RelationEvent {
            target: RelationTarget {
                note_path: task.relative_path.clone(),
                block_id: task.block_id.clone(),
                text: task.text.clone(),
            },
            kind: copy::EventKind::Done,
            slot: None,
        });
    }
    events.extend(parked.iter().cloned());
    events
}

/// Event-time helper for SA20, reusable by the later capture phase: the
/// shared `relation_successor_already_released` warning to emit when an
/// edge is authored after its target was already parked or done. Planning
/// the event with its then-current texts (no edge) yields no offer; this
/// warning is the only output for the late edge.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn edge_added_after_release_warning(
    label: &str,
    source_text: &str,
    target_text: &str,
) -> StructuredWarning {
    copy::already_released_warning(label, source_text, target_text)
}

/// Net-revalidation helper for SA21/SL20, reusable by the later capture
/// phase: whether a previously offered relation row survives the final
/// state after later items ran.
///
/// A row survives only when its source is still offerable (Ready or Next,
/// no live link today, not blocked or hidden) and its event still holds:
/// Done events survive (the target stays terminal) while parked events
/// require the target to still be Pending with no live link today.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn relation_offer_survives_final_state(
    source_status: char,
    source_live: bool,
    source_blocked: bool,
    source_hidden: bool,
    event: copy::EventKind,
    target_status: char,
    target_live: bool,
) -> bool {
    if !matches!(source_status, ' ' | '*') {
        return false;
    }
    if source_live || source_blocked || source_hidden {
        return false;
    }
    match event {
        copy::EventKind::Done => true,
        copy::EventKind::Parked => target_status == '/' && !target_live,
    }
}

/// Narrow in-memory target reader over held source texts plus an explicit
/// unavailable set. Staged texts win; unavailable paths report
/// `Unavailable` so R6 holds instead of releasing; unknown paths report
/// `Missing` so dangling edges are ignored. The caller-supplied note
/// index is borrowed so one vault index serves both classification and
/// target reads, and held file text is borrowed so the integrate phase
/// does not clone the recovery snapshot.
pub(crate) struct MapTargetReader<'a> {
    staged: BTreeMap<&'a Path, &'a str>,
    known: &'a NoteIndex,
    unavailable: BTreeSet<PathBuf>,
}

impl<'a> MapTargetReader<'a> {
    pub(crate) fn new(
        staged: BTreeMap<&'a Path, &'a str>,
        known: &'a NoteIndex,
        unavailable: BTreeSet<PathBuf>,
    ) -> Self {
        Self {
            staged,
            known,
            unavailable,
        }
    }
}

impl classify::TargetNoteReader for MapTargetReader<'_> {
    fn read_target(&mut self, path: &Path) -> classify::TargetNoteRead {
        if let Some(text) = self.staged.get(path) {
            return classify::TargetNoteRead::Text((*text).to_string());
        }
        if self.unavailable.contains(path) {
            return classify::TargetNoteRead::Unavailable;
        }
        if self.known.contains(path) {
            classify::TargetNoteRead::Unavailable
        } else {
            classify::TargetNoteRead::Missing
        }
    }
}
