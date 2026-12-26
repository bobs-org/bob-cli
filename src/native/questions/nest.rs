//! Records whose answer details an older Bob wrote beside the Answers
//! bullet instead of beneath it. `bob records tidy` brings them to the
//! shape that filing writes now (`docs/records.md` §Tidying record Notes).

use std::path::{Path, PathBuf};

use super::{
    answers_block::{detail_bullets, Lead, RecordText, TaskDetails},
    lookup::QuestionLookup,
    vault::QuestionVault,
};
use crate::native::task_answer::content::{read_answer, TaskAnswer};

/// The questions of one vault, opened once per run.
pub(crate) struct FiledAnswers {
    vault: QuestionVault,
    questions: QuestionLookup,
}

/// The answer that a record was filed from, as its task has it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FiledAnswer {
    details: TaskDetails,
    /// Vault-relative path of the note the task lives in.
    pub(crate) note: PathBuf,
    /// That note as it was read.
    pub(crate) contents: String,
}

impl FiledAnswers {
    /// `None` when question tasks are off or their config is broken. This
    /// takes no lock; a caller that writes holds it already.
    pub(crate) fn open(root: &Path) -> Option<Self> {
        let questions = QuestionLookup::load(root).ok()??;
        let vault = QuestionVault::open(root.to_path_buf()).ok()?;
        Some(Self { vault, questions })
    }

    /// The stem of the album that keeps answers.
    pub(crate) fn album(&self) -> &str {
        self.questions.album()
    }

    /// The answer behind the record at `path`, when its text may hold flat
    /// details. The task's answer must link back to this very record.
    pub(crate) fn find(
        &mut self,
        path: &Path,
        contents: &str,
    ) -> Option<FiledAnswer> {
        let link = RecordText::parse(contents).flat_answer_link()?;
        let found = self
            .vault
            .resolve_question_anywhere(
                &mut self.questions,
                &format!("[[{link}]]"),
            )
            .ok()?;
        let lines: Vec<&str> = found.contents.lines().collect();
        let TaskAnswer::One(answer) =
            read_answer(&lines, &found.scan, found.task.line_index)
        else {
            return None;
        };
        let record = self.questions.record_path(
            &found.note_index,
            &found.relative,
            &answer,
        );
        if answer.is_blank() || record.as_deref() != Some(path) {
            return None;
        }
        Some(FiledAnswer {
            details: TaskDetails {
                bullets: detail_bullets(&answer.details),
                lead: Lead {
                    stamp: answer.stamp,
                    signer: answer.signer,
                },
            },
            note: found.relative,
            contents: found.contents,
        })
    }
}

impl FiledAnswer {
    /// `record` with its flat details beneath the Answers bullet, and how
    /// many moved; `None` when there is nothing to move.
    pub(crate) fn nest_details(&self, record: &str) -> Option<(String, usize)> {
        RecordText::parse(record).nest_details(&self.details)
    }
}
