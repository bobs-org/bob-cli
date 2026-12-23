//! The last-gate question check of `bob capture` and `bob task relate`.
//!
//! The final staged notes are compared with the originals, so every way a
//! draft can finish a task is covered: a toggle, a counted Pomodoro close, a
//! relation, and a subtask closed with its parent. The rule itself is
//! [`crate::native::questions::close`].

use super::*;
use crate::native::questions::close::{
    unfiled_draft_answer, unfiled_draft_closes, NoteChange, TaskOrigin,
    UnfiledCloses, ANSWER_REQUIRED,
};

/// Refuse a real run that would finish a question whose answer is not
/// filed. A dry run gets the report instead.
///
/// Unlike the confirmations around it, no flag skips this one.
pub(super) fn gate_question_closes(
    request: &CaptureRequest,
    batch: &PlannedCaptureBatch,
) -> Result<Option<UnfiledCloses>, CaptureError> {
    let bob_dir = request.bob_dir.as_path();
    let changes: Vec<NoteChange<'_>> = batch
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
        .collect();
    let now = bob_env::current_datetime();
    let typed = batch.questions.unfiled();
    let report = unfiled_draft_closes(
        bob_dir,
        &changes,
        now,
        typed,
        |change, settings| {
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
        },
    )
    .and_then(|report| match (report, typed) {
        (None, Some(typed)) => {
            unfiled_draft_answer(bob_dir, typed.filing, now).map(Some)
        }
        (report, _) => Ok(report),
    })
    .map_err(|error| CaptureError::io_code(error.message, error.code))?;
    let Some(mut report) = report else {
        return Ok(None);
    };
    // A template's items are not in the draft, so no edit can reach them.
    if batch.template.is_none() {
        report.offer_draft_edit(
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
