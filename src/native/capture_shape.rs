//! Directive-neutral capture shape helper: which writer a capture item is.
//!
//! Owned here so the `%f` freshness policy and the `%o:<tag>` task-tag policy
//! share one `CaptureKind`/`EditorMode` mapping and cannot drift.

use crate::native::capture_language::{CaptureKind, EditorMode};

/// Writer shape of a capture item: what the owning line writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureShape {
    NewTask,
    ExistingTask,
    Bullet,
    SubBullet,
    Transfer,
    Reference,
    Record,
    Note,
    Project,
    NotePull,
}

/// Map a strict capture value to its writer shape. `body_empty` decides
/// whether a Pomodoro kind is a new-task link (body-bearing) or an
/// existing-task selector (solo link).
pub(crate) fn shape_of_kind(
    kind: &CaptureKind,
    body_empty: bool,
) -> CaptureShape {
    match kind {
        CaptureKind::Task | CaptureKind::TaskWithBlockId { .. } => {
            CaptureShape::NewTask
        }
        CaptureKind::Pomodoro { .. } if !body_empty => CaptureShape::NewTask,
        CaptureKind::Pomodoro { .. }
        | CaptureKind::TaskToggle { .. }
        | CaptureKind::TaskTag { .. }
        | CaptureKind::TaskSaseBlock { .. }
        | CaptureKind::TaskComplete { .. }
        | CaptureKind::PomodoroLink { .. }
        | CaptureKind::PomodoroAdjust { .. }
        | CaptureKind::PomodoroShift { .. }
        | CaptureKind::PomodoroClose { .. }
        | CaptureKind::PomodoroStart { .. }
        | CaptureKind::PomodoroPast { .. }
        | CaptureKind::PomodoroSplit { .. }
        | CaptureKind::PomodoroMerge { .. } => CaptureShape::ExistingTask,
        CaptureKind::Bullet { .. } => CaptureShape::Bullet,
        CaptureKind::SubBullet { .. } => CaptureShape::SubBullet,
        CaptureKind::Transfer { .. } => CaptureShape::Transfer,
        CaptureKind::Ref(_) => CaptureShape::Reference,
        CaptureKind::RecordNote { .. } | CaptureKind::RecordUpdate { .. } => {
            CaptureShape::Record
        }
        CaptureKind::NotebookNote { .. }
        | CaptureKind::NotebookSubNote { .. }
        | CaptureKind::NotebookCreate { .. }
        | CaptureKind::PomodoroNote { .. } => CaptureShape::Note,
        CaptureKind::ProjectNote { .. } => CaptureShape::Project,
        CaptureKind::NotePull { .. } => CaptureShape::NotePull,
    }
}

/// Map an editor probe to its writer shape. Returns `None` for the
/// incomplete mode, whose caller reports its own "complete the marker"
/// teaching copy.
pub(crate) fn shape_of_editor(
    mode: EditorMode,
    body_empty: bool,
) -> Option<CaptureShape> {
    match mode {
        EditorMode::Task => Some(CaptureShape::NewTask),
        EditorMode::PomodoroTask if !body_empty => Some(CaptureShape::NewTask),
        EditorMode::PomodoroTask
        | EditorMode::TaskToggle
        | EditorMode::TaskTag
        | EditorMode::TaskSaseBlock
        | EditorMode::TaskComplete
        | EditorMode::PomodoroLink
        | EditorMode::PomodoroAdjust
        | EditorMode::PomodoroShift
        | EditorMode::PomodoroClose
        | EditorMode::PomodoroPast
        | EditorMode::PomodoroSplit
        | EditorMode::PomodoroMerge
        | EditorMode::PomodoroStart
        | EditorMode::TaskDependency
        | EditorMode::TaskGoto => Some(CaptureShape::ExistingTask),
        EditorMode::Bullet => Some(CaptureShape::Bullet),
        EditorMode::SubBullet => Some(CaptureShape::SubBullet),
        EditorMode::TaskMove | EditorMode::TaskMerge => {
            Some(CaptureShape::Transfer)
        }
        EditorMode::Ref => Some(CaptureShape::Reference),
        EditorMode::RecordNote | EditorMode::RecordUpdate => {
            Some(CaptureShape::Record)
        }
        EditorMode::NotebookNote
        | EditorMode::NotebookSubNote
        | EditorMode::NotebookCreate
        | EditorMode::PomodoroNote => Some(CaptureShape::Note),
        EditorMode::ProjectNote | EditorMode::PomodoroProjectNote => {
            Some(CaptureShape::Project)
        }
        EditorMode::NotePull => Some(CaptureShape::NotePull),
        EditorMode::Incomplete => None,
    }
}
