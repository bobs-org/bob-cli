//! `bob agents refuse`: one self-clearing refusal row under a requested
//! task.
//!
//! When the dispatch bridge declines a request it says why, inline, as one
//! managed direct child of the task:
//!
//! ```text
//! - [ ] #task Water the plants #agent
//!     - ⚠️ AGENT: not open for dispatch · add Garden to dispatch_ok
//! ```
//!
//! One refuse is one guarded write planned under the vault lock against
//! bytes read under it. The row is the task's direct child list item whose
//! body opens with [`AGENT_REFUSAL_MARKER`]. A new row goes directly under
//! the task line; an existing one is replaced in place, and any duplicate
//! is deleted, so exactly one remains. `--clear` deletes it. The task line,
//! its tags, its lane, and every other row never change, so the task's
//! [`intent_digest`] is the same before and after. A row under a nested
//! child belongs to that child and is never touched.
//!
//! `bob task tidy` once took these rows for loose notes and filed them into
//! the task's Notes drawer. Such a copy still counts as the task's row
//! ([`filed_refusals`]): every write deletes it, and the digest skips it.
//!
//! Reason and fix text is rendered inert at the write boundary, like every
//! other agent-authored string.

use std::path::PathBuf;

use crate::native::{
    capture::line_spans,
    collect_done::leading_indent_len,
    gmail::body::inert_single_line,
    note_tasks::{self, NoteTask, NoteTaskSettings},
    task_block_layout::child_indent,
    task_children,
    task_warning_row::{self, filed_refusals, REASON_FIX_SEPARATOR},
};

use super::{
    bind::{logical_lines, request_error, slash_path},
    requests::{
        self, block_digest, intent_digest, is_refusal_row, note_revision,
        AGENT_REFUSAL_MARKER,
    },
    store::{AgentsError, AgentsVault},
};

/// Raw `bob agents refuse` input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefuseInput {
    pub(crate) locator: String,
    /// The refusal to show, or `None` (`--clear`) to delete the row.
    pub(crate) refusal: Option<Refusal>,
}

/// Why a request was refused and the exact fix, as the bridge wrote them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) reason: String,
    pub(crate) fix: String,
}

/// What one refuse did to the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefuseAction {
    /// A row was written where there was none.
    Added,
    /// An existing row now says something else, or a duplicate went away.
    Replaced,
    /// `--clear` deleted the row.
    Cleared,
    /// The note already said exactly this; nothing was written.
    Unchanged,
}

impl RefuseAction {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Replaced => "replaced",
            Self::Cleared => "cleared",
            Self::Unchanged => "unchanged",
        }
    }
}

/// What a refuse reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefuseReport {
    /// The residence note was written.
    pub(crate) changed: bool,
    pub(crate) action: RefuseAction,
    /// `path#^block-id` when the task has a block ID, else the locator as
    /// given (refuse never touches the task line, so it still resolves).
    pub(crate) locator: String,
    /// Vault-relative residence note.
    pub(crate) residence: String,
    /// One-based task line.
    pub(crate) line: usize,
    /// The row's text after the write, marker included and bullet and
    /// indentation dropped, or `None` when the task has no row.
    pub(crate) row: Option<String>,
    /// The block digest after the write.
    pub(crate) digest: String,
    /// The intent digest, unchanged by the refuse.
    pub(crate) intent_digest: String,
    /// The residence note's revision after the write.
    pub(crate) note_revision: String,
}

/// A planned refuse: the residence note's path, bytes as read, bytes to
/// write, and the report.
#[derive(Debug, Clone)]
pub(crate) struct RefusePlan {
    pub(crate) residence: (PathBuf, String, String),
    /// What the row says after its marker, when there is to be one.
    pub(crate) shown: Option<String>,
    pub(crate) report: RefuseReport,
}

/// Plan one refuse against the vault as it is now. Reads only.
pub(crate) fn plan_refuse(
    vault: &AgentsVault,
    settings: &NoteTaskSettings,
    input: &RefuseInput,
) -> Result<RefusePlan, AgentsError> {
    let row = input.refusal.as_ref().map(refusal_row).transpose()?;
    let resolved =
        requests::resolve_task(vault.notes(), settings, &input.locator)
            .map_err(request_error)?;
    let residence = slash_path(&resolved.relative);
    let task = &resolved.task;
    let lane = resolved.lane();
    if lane.is_closed() {
        return Err(AgentsError::refused(
            "task_closed",
            format!(
                "the task at {residence} line {} is {}; only a live task \
                 carries a refusal row",
                task.line_index + 1,
                lane.as_str()
            ),
        ));
    }
    let contents = &resolved.contents;
    let after = show_row(contents, task, settings, row.as_deref());
    let changed = after != *contents;
    if changed
        && let Err(message) =
            crate::native::agent_tags::check_sase_block_preservation(
                [(contents.as_str(), after.as_str())],
                settings,
            )
    {
        return Err(AgentsError::refused(
            crate::native::agent_tags::AGENT_REQUEST_REFUSED,
            message,
        ));
    }
    let had_row = !ShownRows::read(contents, task, settings).is_empty();
    let action = match (changed, row.is_some(), had_row) {
        (false, _, _) => RefuseAction::Unchanged,
        (true, true, false) => RefuseAction::Added,
        (true, true, true) => RefuseAction::Replaced,
        (true, false, _) => RefuseAction::Cleared,
    };
    let rescanned = note_tasks::scan(&after, settings);
    let task_after = rescanned.task_at(task.line_index).unwrap_or(task);
    let locator = match &task.block_id {
        Some(id) => format!("{residence}#^{id}"),
        None => input.locator.trim().to_owned(),
    };
    let report = RefuseReport {
        changed,
        action,
        locator,
        line: task.line_index + 1,
        row: row
            .as_ref()
            .map(|row| format!("{AGENT_REFUSAL_MARKER} {row}")),
        digest: block_digest(&after, task_after, &rescanned),
        intent_digest: intent_digest(
            &after,
            task_after,
            &vault.folder,
            &rescanned,
        ),
        note_revision: note_revision(&after),
        residence,
    };
    Ok(RefusePlan {
        residence: (
            vault.root.join(&resolved.relative),
            resolved.contents,
            after,
        ),
        shown: row,
        report,
    })
}

/// Where a note shows `task`'s refusal, as zero-based lines in document
/// order.
struct ShownRows {
    /// Direct children of the task. The first one keeps its place.
    direct: Vec<usize>,
    /// Copies in its Notes drawer. None of them stays.
    filed: Vec<usize>,
}

impl ShownRows {
    fn read(
        contents: &str,
        task: &NoteTask,
        settings: &NoteTaskSettings,
    ) -> Self {
        let scan = note_tasks::scan(contents, settings);
        Self {
            direct: refusal_rows(contents, task, settings),
            filed: filed_refusals(contents, &scan)
                .into_iter()
                .filter(|&(_, owner)| owner == task.line_index)
                .map(|(line, _)| line)
                .collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.direct.is_empty() && self.filed.is_empty()
    }
}

/// `contents` with `row` as the only refusal row of `task`, or with none.
pub(crate) fn show_row(
    contents: &str,
    task: &NoteTask,
    settings: &NoteTaskSettings,
    row: Option<&str>,
) -> String {
    let rows = ShownRows::read(contents, task, settings);
    let wanted = row.map(|row| {
        let indent = match rows.direct.first() {
            Some(&at) => {
                let line = logical_lines(contents)[at];
                line[..leading_indent_len(line)].to_owned()
            }
            None => child_indent(&line_spans(contents), task),
        };
        task_warning_row::warning_child(&indent, AGENT_REFUSAL_MARKER, row)
    });
    task_warning_row::edit_rows(
        contents,
        task.line_index,
        &rows.direct,
        &rows.filed,
        wanted.as_deref(),
    )
    .unwrap_or_else(|| contents.to_owned())
}

/// The row body after the marker, `<reason> · <fix>`, both inert. Either
/// part empty once rendered refuses.
fn refusal_row(refusal: &Refusal) -> Result<String, AgentsError> {
    let reason = inert_single_line(&refusal.reason);
    let fix = inert_single_line(&refusal.fix);
    for (flag, text) in [("--reason", &reason), ("--fix", &fix)] {
        if text.is_empty() {
            return Err(AgentsError::refused(
                "invalid_value",
                format!("{flag} must not be empty"),
            ));
        }
    }
    Ok(format!("{reason}{REASON_FIX_SEPARATOR}{fix}"))
}

/// Zero-based line indexes of `task`'s refusal rows: its direct child list
/// items that [`is_refusal_row`] recognizes, in document order. Rows under a
/// nested subtask or note belong to it, not to `task`.
pub(crate) fn refusal_rows(
    contents: &str,
    task: &NoteTask,
    settings: &NoteTaskSettings,
) -> Vec<usize> {
    let lines = logical_lines(contents);
    task_children::classify_direct_children_by_filter(
        contents,
        task,
        &settings.global_filter,
        &settings.gmail_folder,
    )
    .into_iter()
    .map(|child| child.line_index)
    .filter(|&at| lines.get(at).is_some_and(|line| is_refusal_row(line)))
    .collect()
}
