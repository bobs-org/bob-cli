//! What is wrong with the vault's questions: `bob questions check`. The
//! rules are `docs/questions.md` §Checking questions. Nothing here writes.

use chrono::NaiveDateTime;
use serde::Serialize;

use super::{
    album::ALBUM_INVALID,
    file::{filed_record, plan_filing_in, FileInput, Missing, RecordAction},
    lookup::{QuestionLookup, QuestionState},
    vault::{Question, QuestionNote, QuestionVault},
};
use crate::native::{
    agents::{requests::Lane, store::AgentsError},
    note_tasks::NoteTask,
    task_answer::content::{read_answer, TaskAnswer},
    vault_task_loss::shell_quote,
};

/// What is wrong with one question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ProblemCode {
    /// It is Done, and its answer was never filed.
    MissingRecord,
    /// Its answer links to a record that is not in the album.
    BrokenRecordLink,
    DuplicateAnswer,
}

/// One question that needs Bryan, and the command that fixes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Problem {
    pub(super) code: ProblemCode,
    pub(super) message: String,
    /// A shell command. Words in capitals are for the caller to fill in.
    pub(super) fix: String,
    /// The command that closes the question without a record instead. Null
    /// when it has a record already, or when that would not fix it.
    pub(super) decline: Option<String>,
    pub(super) locator: String,
    pub(super) block_id: Option<String>,
    pub(super) title: String,
    /// Vault-relative path of the note the task lives in.
    pub(super) note: String,
    /// One-based line of the task.
    pub(super) line: usize,
    pub(super) lane: &'static str,
}

/// Every problem, in note order, plus the notes that could not be read and
/// what keeps every answer from being filed.
#[derive(Debug, Default)]
pub(super) struct CheckReport {
    pub(super) problems: Vec<Problem>,
    pub(super) warnings: Vec<String>,
}

/// Check every question in the vault and its `done/` archive. A cancelled
/// question needs no record, so none of its bytes count.
pub(super) fn check_questions(
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    now: NaiveDateTime,
) -> Result<CheckReport, AgentsError> {
    let mut found = Vec::new();
    let mut warnings =
        vault.visit_all_questions(questions, |questions, note, task| {
            let lane = Lane::of(task.status_symbol, task.status_type);
            if lane == Lane::Cancelled {
                return;
            }
            let answer = read_answer(note.lines, note.scan, task.line_index);
            let broken_link = match &answer {
                TaskAnswer::One(held) => held.record_target().filter(|_| {
                    questions
                        .record_path(note.index, note.relative, held)
                        .is_none()
                }),
                _ => None,
            };
            let question = vault.question(questions, note, task, now.date());
            let Some((code, message)) =
                problem(vault, &answer, broken_link, &question, lane)
            else {
                return;
            };
            found.push(Found {
                code,
                message,
                needs: likely_needs(questions, note, task, &question),
                can_decline: false,
                answer,
                question,
            });
        })?;
    found.sort_by(|left, right| {
        (&left.question.note, left.question.line)
            .cmp(&(&right.question.note, right.question.line))
    });
    warnings.extend(plan_fixes(vault, questions, &mut found, now));
    let problems = found
        .into_iter()
        .map(|found| found.into_problem(vault))
        .collect();
    Ok(CheckReport { problems, warnings })
}

/// A problem whose fix is still being worked out.
struct Found {
    code: ProblemCode,
    message: String,
    question: Question,
    answer: TaskAnswer,
    /// What the caller has to give.
    needs: Vec<Missing>,
    can_decline: bool,
}

impl Found {
    fn into_problem(self, vault: &QuestionVault) -> Problem {
        let question = self.question;
        Problem {
            code: self.code,
            message: self.message,
            decline: self.can_decline.then(|| decline_command(&question)),
            fix: repair_command(vault, &question, &self.answer, &self.needs),
            locator: question.locator,
            block_id: question.block_id,
            title: question.title,
            note: question.note,
            line: question.line,
            lane: question.lane,
        }
    }
}

/// Plan the filing behind each fix, because only a plan sees everything that
/// is missing, such as a title when the filename is taken. Returns why no
/// answer can be filed at all, if that is so.
fn plan_fixes(
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    found: &mut [Found],
    now: NaiveDateTime,
) -> Option<String> {
    let mut album = None;
    let mut broken_album = None;
    for problem in found {
        if problem.code == ProblemCode::DuplicateAnswer {
            continue;
        }
        let input = FileInput {
            locator: problem.question.locator.clone(),
            ..FileInput::default()
        };
        let mut filing = None;
        if broken_album.is_none() {
            match plan_filing_in(&mut album, vault, questions, &input, now) {
                Ok(planned) => filing = Some(planned),
                Err(error) if error.code == ALBUM_INVALID => {
                    broken_album = Some(error.message);
                }
                Err(_) => {}
            }
        }
        let has_record = match &filing {
            Some(filing) => filing.form.record.action == RecordAction::Update,
            None => has_record(vault, questions, &problem.question),
        };
        problem.can_decline =
            problem.code == ProblemCode::MissingRecord && !has_record;
        // Without a plan the likely needs stay.
        if let Some(filing) = filing {
            problem.needs = filing.form.missing;
        }
    }
    broken_album
}

/// Whether `question` has a record, for a problem whose filing could not be
/// planned. When nobody can tell, it might have one.
fn has_record(
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    question: &Question,
) -> bool {
    vault
        .resolve_question_anywhere(questions, &question.locator)
        .and_then(|found| {
            let lines: Vec<&str> = found.contents.lines().collect();
            let answer =
                read_answer(&lines, &found.scan, found.task.line_index);
            let held = match &answer {
                TaskAnswer::One(held) => Some(held),
                _ => None,
            };
            let block_id = found.task.block_id.as_deref();
            filed_record(vault.root(), questions, &found, block_id, held)
        })
        .map_or(true, |record| record.is_some())
}

/// The one thing to fix first on `question`, if anything is wrong.
/// `broken_link` is the target of a record link that reaches no record.
fn problem(
    vault: &QuestionVault,
    answer: &TaskAnswer,
    broken_link: Option<&str>,
    question: &Question,
    lane: Lane,
) -> Option<(ProblemCode, String)> {
    Some(match (question.state, broken_link) {
        (QuestionState::Filed | QuestionState::Declined, _) => return None,
        (QuestionState::DuplicateAnswer, _) => {
            let TaskAnswer::Duplicate(rows) = answer else {
                return None;
            };
            let lines: Vec<String> = rows
                .iter()
                .map(|row| {
                    vault
                        .agents()
                        .file_line(&question.note, row + 1)
                        .to_string()
                })
                .collect();
            (
                ProblemCode::DuplicateAnswer,
                format!(
                    "it has {} answers, on lines {}; keep one",
                    rows.len(),
                    lines.join(" and ")
                ),
            )
        }
        (_, Some(target)) => (
            ProblemCode::BrokenRecordLink,
            format!("its record link reaches no record: [[{target}]]"),
        ),
        (_, None) if lane == Lane::Done => (
            ProblemCode::MissingRecord,
            match question.answer {
                Some(_) => "it is done, but its answer was never filed",
                None => "it is done, but it has no answer",
            }
            .to_owned(),
        ),
        (_, None) => return None,
    })
}

/// What filing the answer of `question` most likely still needs. It opens no
/// album, so a taken filename goes unseen: a form knows better.
pub(super) fn likely_needs(
    questions: &mut QuestionLookup,
    note: &QuestionNote<'_>,
    task: &NoteTask,
    question: &Question,
) -> Vec<Missing> {
    let line = note.lines.get(task.line_index).copied().unwrap_or_default();
    let answered = question
        .answer
        .as_ref()
        .is_some_and(|answer| !answer.text.is_empty());
    let has_root = questions
        .task_root(note.index, note.relative, task.line_index + 1, line)
        .is_ok();
    [
        (!answered).then_some(Missing::Answer),
        (!has_root).then_some(Missing::Root),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The shell command that gets a question's `answer` filed. Words in capitals
/// are for the caller to fill in, one for each of `needs`.
pub(super) fn repair_command(
    vault: &QuestionVault,
    question: &Question,
    answer: &TaskAnswer,
    needs: &[Missing],
) -> String {
    if let TaskAnswer::Duplicate(rows) = answer {
        let path = vault.root().join(&question.note);
        return format!(
            "${{EDITOR:-vi}} +{} {}",
            rows.last().map_or(question.line, |row| {
                vault.agents().file_line(&question.note, row + 1)
            }),
            shell_quote(&path.to_string_lossy())
        );
    }
    let options: String = needs
        .iter()
        .map(|need| match need {
            Missing::Answer => " -a ANSWER",
            Missing::Root => " -r ROOT",
            Missing::Title => " -T TITLE",
        })
        .collect();
    format!(
        "bob questions file {}{options}",
        shell_quote(&question.short_locator())
    )
}

/// The shell command that closes `question` without a record.
pub(super) fn decline_command(question: &Question) -> String {
    format!(
        "bob questions decline {}",
        shell_quote(&question.short_locator())
    )
}
