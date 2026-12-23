//! What is wrong with the vault's questions: `bob questions check`. The
//! rules are `docs/questions.md` §Checking questions. Nothing here writes.

use chrono::NaiveDate;
use serde::Serialize;

use super::{
    lookup::{QuestionLookup, QuestionState},
    vault::{Question, QuestionVault},
};
use crate::native::{
    agents::{requests::Lane, store::AgentsError},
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
    pub(super) locator: String,
    pub(super) block_id: Option<String>,
    pub(super) title: String,
    /// Vault-relative path of the note the task lives in.
    pub(super) note: String,
    /// One-based line of the task.
    pub(super) line: usize,
    pub(super) lane: &'static str,
}

/// Every problem, in note order, plus the notes that could not be read.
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
    today: NaiveDate,
) -> Result<CheckReport, AgentsError> {
    let mut problems = Vec::new();
    let warnings =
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
            let question = vault.question(questions, note, task, today);
            problems.extend(problem(
                vault,
                &answer,
                broken_link,
                question,
                lane,
            ));
        })?;
    problems.sort_by(|left, right| {
        (&left.note, left.line).cmp(&(&right.note, right.line))
    });
    Ok(CheckReport { problems, warnings })
}

/// The one thing to fix first on `question`, if anything is wrong.
/// `broken_link` is the target of a record link that reaches no record.
fn problem(
    vault: &QuestionVault,
    answer: &TaskAnswer,
    broken_link: Option<&str>,
    question: Question,
    lane: Lane,
) -> Option<Problem> {
    let (code, message) = match (question.state, broken_link) {
        (QuestionState::Filed, _) => return None,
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
    };
    let fix = repair_command(vault, &question, answer);
    Some(Problem {
        code,
        message,
        fix,
        locator: question.locator,
        block_id: question.block_id,
        title: question.title,
        note: question.note,
        line: question.line,
        lane: question.lane,
    })
}

/// The shell command that gets a question's `answer` filed. Words in capitals
/// are for the caller to fill in.
pub(super) fn repair_command(
    vault: &QuestionVault,
    question: &Question,
    answer: &TaskAnswer,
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
    let answer = match &question.answer {
        Some(answer) if !answer.text.is_empty() => "",
        _ => " -a ANSWER",
    };
    format!(
        "bob questions file {}{answer} -t TOPIC",
        shell_quote(&question.short_locator())
    )
}
