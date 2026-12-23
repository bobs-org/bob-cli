//! `!note:block-id` with bullets: file a question's answer in the same write
//! that finishes it. The rules are `docs/questions.md` §Answering in a draft.

use super::*;
use crate::native::{
    capture_language::question_answer::{AnswerTarget, QuestionAnswer},
    questions::draft::{ClosingItem, DraftFiling, FiledInDraft, UnfiledAnswer},
};

/// The `!note:block-id` items of one draft, and the answer it files.
#[derive(Default)]
pub(super) struct DraftQuestions {
    items: Vec<BangItem>,
    /// The answer that waits for the write.
    pub(super) filed: Option<FiledInDraft>,
    /// The answer that something is missing for, or that was refused.
    unfiled: Option<DraftFiling>,
}

/// One item that finishes an existing task.
pub(super) struct BangItem {
    start: usize,
    raw: String,
    block_id: String,
    answer: Option<QuestionAnswer>,
    /// Vault-relative path of the task's note, known once it is planned.
    note: String,
}

impl DraftQuestions {
    /// Plan the draft's answer, if it has one, and stage its files.
    ///
    /// It runs before any item is planned. The filing reads the vault from
    /// disk, so nothing may be staged for the notes it changes yet.
    pub(super) fn file(
        request: &CaptureRequest,
        parsed_items: &[ParsedCaptureItem],
        now: chrono::NaiveDateTime,
        planner: &mut CaptureBatchPlanner,
    ) -> Result<Self, CaptureError> {
        let mut questions = Self::default();
        for item in parsed_items {
            let CaptureKind::TaskComplete {
                raw,
                note,
                block_id,
                answer,
                ..
            } = &item.parsed.kind
            else {
                continue;
            };
            questions.items.push(BangItem {
                start: item.start,
                raw: raw.clone(),
                block_id: block_id.clone(),
                answer: answer.as_deref().cloned(),
                note: String::new(),
            });
            // The parser allows one answer in a draft.
            let Some(answer) = answer else { continue };
            let target = AnswerTarget {
                note: note.clone(),
                block_id: block_id.clone(),
            };
            let mut filing =
                DraftFiling::plan(&request.bob_dir, &target, answer, now);
            let Some(filed) = filing.filed() else {
                questions.unfiled = Some(filing);
                continue;
            };
            let (files, reads) = filing.take_writes();
            for file in files {
                planner.stage_snapshot_postimage(
                    &file.target,
                    file.target_existed.then_some(file.original_target),
                    file.updated_target,
                )?;
            }
            planner.guard_filing(reads);
            questions.filed = Some(filed);
        }
        Ok(questions)
    }

    /// Take the notes from the planned items, which come in the same order.
    pub(super) fn locate(&mut self, planned: &[PlannedCaptureItem]) {
        let notes = planned
            .iter()
            .filter(|item| item.result.kind == "task_complete")
            .map(|item| &item.result.relative_target);
        for (item, note) in self.items.iter_mut().zip(notes) {
            item.note.clone_from(note);
        }
    }

    /// The answer that could not be filed, once its note is known.
    pub(super) fn unfiled(&self) -> Option<UnfiledAnswer<'_>> {
        let item = self.items.iter().find(|item| item.answer.is_some())?;
        Some(UnfiledAnswer {
            filing: self.unfiled.as_ref()?,
            note: &item.note,
            block_id: &item.block_id,
        })
    }

    /// The items a [`crate::native::questions::draft::DraftEdit`] can add
    /// bullets to.
    pub(super) fn closing_items<'a>(
        &'a self,
        draft: &'a str,
    ) -> Vec<ClosingItem<'a>> {
        self.items
            .iter()
            .map(|item| ClosingItem {
                draft,
                start: item.start,
                note: &item.note,
                block_id: &item.block_id,
                raw: &item.raw,
                answer: item.answer.as_ref(),
            })
            .collect()
    }
}
