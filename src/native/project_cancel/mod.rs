//! Pure project-cancel cascade and restore planning.
//!
//! No function in this module reads or writes the vault. The projects sync
//! and gesture phases provide a complete snapshot and apply returned
//! postimages through their existing guarded transaction.

#![allow(dead_code, unused_imports)]

use std::{collections::BTreeMap, path::PathBuf};

use chrono::NaiveDate;

use crate::native::{
    note_tasks::NoteTaskSettings,
    task_cancel::DailyReadState,
    task_status_hooks::{FileScan, TasksSettings},
    vault_links::NoteIndex,
};

mod cascade;
mod entry;
mod hold;
mod membership;
mod restore;

#[cfg(test)]
mod tests;

pub(crate) use cascade::plan_cascade;
pub(crate) use entry::{
    format_cascade_entry, newest_pristine_cascade, CascadeEntry, CascadeKind,
    CascadeLane, PristineCascade,
};
pub(crate) use hold::{is_pending_cascade, pending_cascade_hold_indexes};
pub(crate) use membership::{plan_membership, Closure, Refusal, RefusalCode};
pub(crate) use restore::derive_reopened_prj_line;
pub(crate) use restore::plan_restore;

/// One optional staged edit to the root project's `^prj` line. Commands
/// use this to compose the user gesture with the cascade before committing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectPreEdit {
    pub(crate) path: PathBuf,
    pub(crate) line_index: usize,
    /// Replacement line without its line ending.
    pub(crate) line: String,
}

/// Input shared by the project lifecycle phases.
pub(crate) struct SnapshotInput<'a> {
    pub(crate) files: &'a [FileScan],
    pub(crate) note_index: &'a NoteIndex,
    pub(crate) today: NaiveDate,
    pub(crate) tasks_settings: &'a TasksSettings,
    pub(crate) note_settings: &'a NoteTaskSettings,
}

/// One staged project cancel. `roots` are the projects whose `^prj` edge
/// changed to Canceled, or a single project supplied by a command gesture.
pub(crate) struct CascadeInput<'a> {
    pub(crate) files: &'a [FileScan],
    pub(crate) note_index: &'a NoteIndex,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) today: NaiveDate,
    /// One local minute shared by every cascade entry.
    pub(crate) stamp: String,
    pub(crate) tasks_settings: &'a TasksSettings,
    pub(crate) note_settings: &'a NoteTaskSettings,
    pub(crate) daily_path: PathBuf,
    pub(crate) daily_state: DailyReadState,
    pub(crate) pre_edit: Option<ProjectPreEdit>,
}

/// One per-task cascade row, before notes are written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CascadeRow {
    pub(crate) path: PathBuf,
    /// 1-based source line.
    pub(crate) line: usize,
    pub(crate) block_id: Option<String>,
    pub(crate) text: String,
    pub(crate) lane: &'static str,
    pub(crate) project: bool,
    pub(crate) gmail: bool,
    pub(crate) reference: bool,
}

/// Pure result of a cascade, including all composed side effects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CascadePlan {
    pub(crate) postimages: Postimages,
    pub(crate) rows: Vec<CascadeRow>,
    pub(crate) subprojects: Vec<PathBuf>,
    pub(crate) task_count: usize,
    pub(crate) in_progress_count: usize,
    pub(crate) next_count: usize,
    pub(crate) note_count: usize,
    pub(crate) pomodoro_links_removed: usize,
    pub(crate) dependents_unblocked: usize,
}

/// Input for the always-on cascade restore invariant.
pub(crate) struct RestoreInput<'a> {
    pub(crate) files: &'a [FileScan],
    pub(crate) note_index: &'a NoteIndex,
    pub(crate) today: NaiveDate,
    pub(crate) tasks_settings: &'a TasksSettings,
    pub(crate) note_settings: &'a NoteTaskSettings,
}

/// One restored or rescued row reported by the planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RestoreRow {
    pub(crate) path: PathBuf,
    /// 1-based source line.
    pub(crate) line: usize,
    pub(crate) block_id: Option<String>,
    pub(crate) text: String,
    pub(crate) status: char,
}

/// Pure result of one restore pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RestorePlan {
    pub(crate) postimages: Postimages,
    pub(crate) rows: Vec<RestoreRow>,
    pub(crate) still_blocked: usize,
    pub(crate) cleared: Vec<RestoreRow>,
}

/// A changed note, keyed by vault-relative path.
pub(crate) type Postimages = BTreeMap<PathBuf, String>;
