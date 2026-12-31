//! The last-gate question check of `bob capture` and `bob task relate`.
//!
//! The final staged notes are compared with the originals, so every way a
//! draft can finish a task is covered: a toggle, a counted Pomodoro close, a
//! relation, and a subtask closed with its parent. The rule itself is
//! [`crate::native::questions::close`].

use super::*;
pub(super) use crate::native::questions::close::NoteChange;
use crate::native::questions::close::{
    finishes_only, unfiled_draft_answer, unfiled_draft_closes, TaskOrigin,
    TaskOrigins, UnfiledCloses, ANSWER_REQUIRED,
};

/// Every note the batch writes, before and after.
pub(super) fn note_changes<'a>(
    bob_dir: &Path,
    batch: &'a PlannedCaptureBatch,
) -> Vec<NoteChange<'a>> {
    batch
        .text_files
        .iter()
        .filter(|file| {
            crate::native::agent_tags::is_markdown_path(&file.target)
        })
        .map(|file| NoteChange {
            relative: file.target.strip_prefix(bob_dir).unwrap_or(&file.target),
            before: &file.original_target,
            after: &file.updated_target,
        })
        .collect()
}

/// Where each task of a changed note was before the batch.
fn task_origins(
    bob_dir: &Path,
    batch: &PlannedCaptureBatch,
    change: &NoteChange<'_>,
    settings: &note_tasks::NoteTaskSettings,
) -> TaskOrigins {
    batch
        .task_lineage
        .origins(
            &bob_dir.join(change.relative),
            change.before,
            change.after,
            settings,
        )
        .into_iter()
        .map(|(line, (path, old_line))| {
            let relative = path.strip_prefix(bob_dir).unwrap_or(&path);
            (line, TaskOrigin::new(relative, old_line))
        })
        .collect()
}

/// Whether the batch may keep the answer it files for a `!note:block-id`
/// without bullets. Only the whole plan shows what else the draft finishes.
pub(super) fn keeps_bare_filing(
    request: &CaptureRequest,
    batch: &PlannedCaptureBatch,
) -> Result<bool, CaptureError> {
    let Some((note, block_id)) = batch.questions.filed_bare() else {
        return Ok(true);
    };
    let bob_dir = request.bob_dir.as_path();
    finishes_only(
        bob_dir,
        &note_changes(bob_dir, batch),
        note,
        block_id,
        |change, settings| task_origins(bob_dir, batch, change, settings),
    )
    .map_err(|error| CaptureError::io_code(error.message, error.code))
}

/// Refuse a real run that would finish a question whose answer is not
/// filed. A dry run gets the report instead.
///
/// Unlike the confirmations around it, no flag skips this one.
pub(super) fn gate_question_closes(
    request: &CaptureRequest,
    batch: &PlannedCaptureBatch,
) -> Result<Option<UnfiledCloses>, CaptureError> {
    let bob_dir = request.bob_dir.as_path();
    let now = bob_env::current_datetime();
    let planned = batch.questions.unfiled();
    let report = unfiled_draft_closes(
        bob_dir,
        &note_changes(bob_dir, batch),
        now,
        planned,
        |change, settings| task_origins(bob_dir, batch, change, settings),
    )
    .and_then(|report| match (report, planned) {
        (None, Some(planned)) if planned.typed => {
            unfiled_draft_answer(bob_dir, planned.filing, now).map(Some)
        }
        (report, _) => Ok(report),
    })
    .map_err(|error| CaptureError::io_code(error.message, error.code))?;
    let Some(mut report) = report else {
        return Ok(None);
    };
    // A template's items are not in the draft, so no edit can reach them.
    if batch.template.is_none() {
        report.offer_draft_edits(
            &batch.questions.closing_items(&request.raw_text),
        );
    }
    if request.dry_run {
        return Ok(Some(report));
    }
    let mut extra = serde_json::Map::new();
    extra.insert(
        "question_close".to_owned(),
        serde_json::to_value(&report).map_err(|error| {
            CaptureError::io(format!("could not report the question: {error}"))
        })?,
    );
    Err(CaptureError::io_code(report.message(), ANSWER_REQUIRED)
        .with_extra(extra))
}

/// The human lines a dry run adds.
pub(super) fn question_close_lines(
    report: &UnfiledCloses,
    styler: &Styler,
) -> Vec<String> {
    report
        .message()
        .lines()
        .enumerate()
        .map(|(index, line)| match index {
            0 => format!("{}  {line}", styler.orange("❓")),
            _ => format!("    {line}"),
        })
        .collect()
}
