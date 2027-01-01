//! `!note:block-id` on a question: file its answer, or decline its record,
//! in the same write that finishes it. The rules are `docs/questions.md` §Closing a question.

use super::*;
use crate::native::{
    capture_language::question_answer::{AnswerTarget, QuestionAnswer},
    questions::{
        draft::{
            unfiled_question, ClosingItem, DeclinedInDraft, DraftDecline,
            DraftFiling, FiledInDraft, UnfiledAnswer,
        },
        lookup::QuestionLookup,
    },
};

/// What a `!note:block-id` without bullets does for a question whose answer
/// is not filed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BareClose {
    /// File the answer when nothing is missing.
    File,
    /// Leave the question to [`gate_question_closes`], which refuses it.
    Refuse,
}

/// The `!note:block-id` items of one draft, and the answer it files.
#[derive(Default)]
pub(super) struct DraftQuestions {
    items: Vec<BangItem>,
    /// The item whose answer was planned. A draft files one at most.
    planned: Option<usize>,
    /// The answer that waits for the write.
    pub(super) filed: Option<FiledInDraft>,
    /// The answer that waits for the write and needs no record.
    pub(super) declined: Option<DeclinedInDraft>,
    /// The answer that something is missing for, or that was refused.
    unfiled: Option<DraftFiling>,
}

/// One item that finishes an existing task.
pub(super) struct BangItem {
    start: usize,
    raw: String,
    /// The task as typed.
    target: AnswerTarget,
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
        bare: BareClose,
        now: chrono::NaiveDateTime,
        dependency_ctx: &DependencyContext,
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
                target: AnswerTarget {
                    note: note.clone(),
                    block_id: block_id.clone(),
                },
                answer: answer.as_deref().cloned(),
                note: String::new(),
            });
        }
        let root = &request.bob_dir;
        // The parser allows one answer in a draft.
        let typed =
            questions.items.iter().enumerate().find_map(|(at, item)| {
                Some((at, &item.target, item.answer.as_ref()?))
            });
        if let Some((at, target, answer)) = typed
            && answer.declines()
        {
            let decline = DraftDecline::plan(root, target, answer, now);
            questions.planned = Some(at);
            match decline {
                Ok(decline) => {
                    if let Some(file) = decline.staged {
                        planner.stage_snapshot_postimage(
                            &file.target,
                            Some(file.original_target),
                            file.updated_target,
                        )?;
                    }
                    planner.guard_filing(decline.deps);
                    questions.declined = Some(decline.declined);
                }
                Err(refused) => questions.unfiled = Some(refused),
            }
            return Ok(questions);
        }
        let typed = typed.map(|(at, target, answer)| {
            (at, DraftFiling::typed(root, target, answer, now))
        });
        let planned = match (typed, bare) {
            (Some(typed), _) => Some(typed),
            (None, BareClose::File) => questions
                .only_unfiled(root, dependency_ctx, planner)
                .map(|(at, locator)| {
                    (at, DraftFiling::untyped(root, locator, now))
                }),
            (None, BareClose::Refuse) => None,
        };
        let Some((at, mut filing)) = planned else {
            return Ok(questions);
        };
        questions.planned = Some(at);
        let Some(filed) = filing.filed() else {
            questions.unfiled = Some(filing);
            return Ok(questions);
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
        Ok(questions)
    }

    /// The item and the locator of the only question among the items whose
    /// answer is not filed. `None` when there are more, because closing
    /// several at once needs each answer filed first.
    fn only_unfiled(
        &self,
        root: &Path,
        dependency_ctx: &DependencyContext,
        planner: &CaptureBatchPlanner,
    ) -> Option<(usize, String)> {
        if self.items.is_empty() {
            return None;
        }
        // The last gate reports a broken `questions:` block.
        let mut lookup = QuestionLookup::load(root).ok()??;
        let mut only: Option<(usize, String)> = None;
        for (at, BangItem { target, .. }) in self.items.iter().enumerate() {
            // Completing the task walks the same notes, so this is free, and
            // it says what is wrong with a note that is not found.
            let Ok(note) = resolve_typed_task(
                dependency_ctx,
                planner,
                root,
                &target.note,
                &target.block_id,
            ) else {
                continue;
            };
            let Some(locator) = unfiled_question(
                &mut lookup,
                &dependency_ctx.catalog().index,
                dependency_ctx.settings(),
                root,
                &note,
                &target.block_id,
            ) else {
                continue;
            };
            match &only {
                Some((_, first)) if *first != locator => return None,
                Some(_) => {}
                None => only = Some((at, locator)),
            }
        }
        only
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

    /// The note and block ID of a question without bullets whose answer this
    /// draft files.
    pub(super) fn filed_bare(&self) -> Option<(&str, &str)> {
        self.filed.as_ref()?;
        let item = self.items.get(self.planned?)?;
        item.answer
            .is_none()
            .then_some((item.note.as_str(), item.target.block_id.as_str()))
    }

    /// The answer that could not be filed, once its note is known.
    pub(super) fn unfiled(&self) -> Option<UnfiledAnswer<'_>> {
        let item = self.items.get(self.planned?)?;
        Some(UnfiledAnswer {
            filing: self.unfiled.as_ref()?,
            note: &item.note,
            block_id: &item.target.block_id,
            typed: item.answer.is_some(),
        })
    }

    /// Offer to close the filed question without a record instead.
    pub(super) fn offer_decline(&mut self, draft: &str) {
        let Some(mut filed) = self.filed.take() else {
            return;
        };
        if let Some(item) = self.planned.and_then(|at| self.items.get(at)) {
            filed.offer_decline(
                &self.closing_items(draft),
                &item.note,
                &item.target.block_id,
            );
        }
        self.filed = Some(filed);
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
                block_id: &item.target.block_id,
                raw: &item.raw,
                answer: item.answer.as_ref(),
            })
            .collect()
    }
}
