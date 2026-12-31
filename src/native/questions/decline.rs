//! Closing a question's answer without a record: `bob questions decline`.
//! The rules are `docs/questions.md` §Declining a record.
//!
//! The answer gets the no-record mark where its record link would be. Only
//! the question's note changes, so nothing here opens the album's schema or
//! asks for a root.

use chrono::NaiveDateTime;

use super::{
    file::{
        filed_record, held_answer, note_with_answer, FileInput, FormAnswer,
        Located, NewAnswer, MAX_ATTEMPTS,
    },
    lookup::QuestionLookup,
    note_edit::NoteEdit,
    vault::{Question, QuestionVault},
};
use crate::native::{
    agents::{
        requests::{slash_path, ResolvedTask},
        store::AgentsError,
    },
    capture::{write_staged_files_guarded, CaptureFailureKind, StagedTextFile},
    task_answer::content::AnswerEnd,
    task_log_stamp::task_log_stamp,
};

/// One decline, planned from the vault as it is.
pub(super) struct DeclinePlan {
    /// Finds the question as `asked` has it.
    pub(super) vault: QuestionVault,
    pub(super) asked: ResolvedTask,
    /// `None` when the question already says exactly this.
    pub(super) note_edit: Option<NoteEdit>,
    /// The answer that stays on the task, or `None` when it has none.
    pub(super) answer: Option<FormAnswer>,
    /// The question's note before and after.
    before: ResolvedTask,
    after: String,
}

/// What a real run did.
#[derive(Debug)]
pub(super) struct Declined {
    pub(super) note_edit: Option<NoteEdit>,
    pub(super) question: Question,
}

impl DeclinePlan {
    /// Plan to decline the record of `input`'s question. Its root and title
    /// are for filing only.
    pub(super) fn new(
        vault: &QuestionVault,
        questions: &mut QuestionLookup,
        input: &FileInput,
        now: NaiveDateTime,
    ) -> Result<Self, AgentsError> {
        let Located { vault, asked, .. } =
            Located::find(vault, questions, &input.locator)?;
        Self::of(vault, asked, questions, input, now)
    }

    /// The same plan for the question that `vault` finds as `asked`.
    pub(super) fn of(
        vault: QuestionVault,
        asked: ResolvedTask,
        questions: &QuestionLookup,
        input: &FileInput,
        now: NaiveDateTime,
    ) -> Result<Self, AgentsError> {
        let found = vault.in_its_file(&asked)?;
        let held = held_answer(&found, "needs no record")?;
        // A queued block ID counts: a record can link to it already.
        let block_id = asked.task.block_id.as_deref();
        if let Some(record) = filed_record(
            vault.root(),
            questions,
            &found,
            block_id,
            held.as_ref(),
        )? {
            return Err(AgentsError::refused(
                "answer_filed",
                format!(
                    "this question already has a record, {}; close the \
                     question as it is, or file it again to repair the link \
                     to its record",
                    slash_path(&record)
                ),
            ));
        }
        let answer = NewAnswer::merge(held.as_ref(), None, input)?
            .keeping_lead_of(held.as_ref());
        let minute = task_log_stamp(now);
        let after = note_with_answer(
            &vault,
            &found,
            held.as_ref(),
            &answer,
            AnswerEnd::NoRecord,
            None,
            &minute,
        )?;
        Ok(Self {
            note_edit: NoteEdit::of(&found, &after),
            answer: answer.form(&minute),
            vault,
            asked,
            before: found,
            after,
        })
    }

    /// The write behind [`Self::note_edit`].
    pub(super) fn staged(&self) -> StagedTextFile {
        StagedTextFile {
            target: self.vault.root().join(&self.before.relative),
            target_existed: true,
            original_target: self.before.contents.clone(),
            updated_target: self.after.clone(),
        }
    }
}

/// Decline the record and return what happened. The caller holds the vault
/// lock. `before_write` runs after each plan; tests edit the note there.
pub(super) fn decline_record(
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    input: &FileInput,
    now: NaiveDateTime,
    mut before_write: impl FnMut(),
) -> Result<Declined, AgentsError> {
    for _ in 0..MAX_ATTEMPTS {
        questions.forget_homes();
        let plan = DeclinePlan::new(vault, questions, input, now)?;
        before_write();
        if plan.note_edit.is_some() {
            match write_staged_files_guarded(&[plan.staged()], || Ok(())) {
                Ok(()) => {}
                Err(error)
                    if error.typed == Some(CaptureFailureKind::NoteChanged) =>
                {
                    continue;
                }
                Err(error) => {
                    return Err(AgentsError::io("io_error", error.message));
                }
            }
        }
        let projected = vault.with_queue()?;
        let found =
            projected.resolve_question_anywhere(questions, &input.locator)?;
        return Ok(Declined {
            question: projected.describe(questions, &found, now.date()),
            note_edit: plan.note_edit,
        });
    }
    Err(AgentsError::io(
        "stale_note",
        "the question's note kept changing while Bob was writing; nothing \
         was written, run the command again"
            .to_owned(),
    ))
}

#[cfg(test)]
mod tests;
