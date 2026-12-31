//! The one writer of an answer that is not being filed: `bob questions
//! answer`. The rules are `docs/questions.md` §Writing an answer.
//!
//! A write is planned from the note's current bytes, checked against them
//! again, and then replaces the file in one rename. When an editor saves in
//! between, the plan is made again from the new bytes, so neither side's
//! text is lost. The caller holds the vault lock.
//!
//! The question is looked up with the note queue in the notes, so a task
//! whose claim is still queued has its new block ID here. The answer itself
//! goes straight into the file, and nothing queued goes in with it.

use std::{fs, io, path::PathBuf};

use super::{lookup::QuestionLookup, vault::QuestionVault};
use crate::native::{
    agents::{
        requests::{self, ResolvedTask},
        store::{atomic_write, AgentsError},
    },
    task_answer::{
        content::{
            digest_matches, inert_answer_text, inert_detail_text,
            parse_answer_digest, read_answer, render_answer, Answer, AnswerEnd,
            LineProblem, TaskAnswer,
        },
        DUPLICATE_ANSWER,
    },
    task_block_layout::{self, child_indent},
};

/// Exit status when the answer is not the one the caller read.
const EXIT_STALE_ANSWER: i32 = 3;

/// How often one call plans again after the note changed under it.
const MAX_ATTEMPTS: usize = 5;

/// One answer as the caller typed it.
#[derive(Debug, Clone, Default)]
pub(super) struct AnswerInput {
    pub(super) locator: String,
    pub(super) text: String,
    pub(super) details: Vec<String>,
    /// The digest of the answer this one replaces.
    pub(super) replace: Option<String>,
}

/// Who is answering, and when.
#[derive(Debug, Clone, Copy)]
pub(super) struct Author<'a> {
    pub(super) minute: &'a str,
    /// The agent's name. `None` is Bryan.
    pub(super) signer: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AnswerAction {
    Answered,
    Replaced,
    /// The task already holds exactly this answer.
    Unchanged,
}

impl AnswerAction {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::Replaced => "replaced",
            Self::Unchanged => "unchanged",
        }
    }
}

/// The checked parts of an [`AnswerInput`].
struct Prepared {
    text: String,
    details: Vec<String>,
    replace: Option<String>,
}

/// Write `input` and return what happened. `before_write` runs after a plan
/// is made and before the note is checked again; tests edit the note there.
pub(super) fn write_answer(
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    input: &AnswerInput,
    author: Author<'_>,
    mut before_write: impl FnMut(),
) -> Result<AnswerAction, AgentsError> {
    let prepared = prepare(input)?;
    let mut residence = String::new();
    for _ in 0..MAX_ATTEMPTS {
        let vault = vault.with_queue()?;
        let plan = plan(&vault, questions, &input.locator, &prepared, author)?;
        let Some(after) = plan.after else {
            return Ok(plan.action);
        };
        before_write();
        let live = match fs::read_to_string(&plan.path) {
            Ok(live) => Some(live),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(io_error("read", &plan.residence, &error));
            }
        };
        if live.as_deref() == Some(plan.before.as_str()) {
            atomic_write(&plan.path, &after)
                .map_err(|error| io_error("write", &plan.residence, &error))?;
            return Ok(plan.action);
        }
        residence = plan.residence;
    }
    Err(AgentsError::io(
        "stale_note",
        format!(
            "{residence} kept changing while Bob was writing; nothing was \
             written, run the command again"
        ),
    ))
}

fn io_error(verb: &str, path: &str, error: &io::Error) -> AgentsError {
    AgentsError::io("io_error", format!("{verb} {path}: {error}"))
}

fn prepare(input: &AnswerInput) -> Result<Prepared, AgentsError> {
    Ok(Prepared {
        text: prepare_text(&input.text)?,
        details: input
            .details
            .iter()
            .map(|detail| prepare_detail(detail))
            .collect::<Result<_, _>>()?,
        replace: input
            .replace
            .as_deref()
            .map(|digest| check_digest("--replace", digest, &input.locator))
            .transpose()?,
    })
}

/// A caller's answer as inert text.
pub(super) fn prepare_text(text: &str) -> Result<String, AgentsError> {
    inert_answer_text(text)
        .map_err(|problem| invalid_answer("the answer", problem))
}

/// A caller's detail as inert text.
pub(super) fn prepare_detail(detail: &str) -> Result<String, AgentsError> {
    inert_detail_text(detail)
        .map_err(|problem| invalid_answer("a --note", problem))
}

fn invalid_answer(what: &str, problem: LineProblem) -> AgentsError {
    AgentsError::refused(
        "invalid_answer",
        match problem {
            LineProblem::Blank => format!("{what} is empty"),
            LineProblem::SeveralLines => format!(
                "{what} has more than one line; answer in one line and pass \
                 each further line with its own --note"
            ),
        },
    )
}

/// The digest a caller passed with `option`, ready to compare.
pub(super) fn check_digest(
    option: &str,
    digest: &str,
    locator: &str,
) -> Result<String, AgentsError> {
    parse_answer_digest(digest).ok_or_else(|| {
        AgentsError::refused(
            "invalid_digest",
            format!(
                "`{digest}` is not an answer digest; copy the one for \
                 {option} from `{}`",
                read_command(locator)
            ),
        )
    })
}

struct AnswerPlan {
    path: PathBuf,
    residence: String,
    before: String,
    /// The new note, or `None` when nothing changes.
    after: Option<String>,
    action: AnswerAction,
}

fn plan(
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    locator: &str,
    answer: &Prepared,
    author: Author<'_>,
) -> Result<AnswerPlan, AgentsError> {
    let found = vault.resolve_question(questions, locator)?;
    let found = vault.in_its_file(&found)?;
    let residence = requests::slash_path(&found.relative);
    if found.lane().is_closed() {
        return Err(AgentsError::refused(
            "task_closed",
            format!(
                "the question at {residence} line {} is {}; reopen it before \
                 answering it",
                found.task.line_index + 1,
                found.lane().as_str()
            ),
        ));
    }
    let lines: Vec<&str> = found.contents.lines().collect();
    let held = match read_answer(&lines, &found.scan, found.task.line_index) {
        TaskAnswer::None => None,
        TaskAnswer::One(held) => Some(held),
        TaskAnswer::Duplicate(rows) => {
            return Err(duplicate_answer(&residence, &rows));
        }
    };
    let action = match &held {
        Some(held) if held.says(&answer.text, &answer.details) => {
            AnswerAction::Unchanged
        }
        Some(held) if !held.is_blank() => {
            check_replacement(held, answer, author, locator, &residence)?;
            AnswerAction::Replaced
        }
        _ if answer.replace.is_some() => {
            return Err(stale_answer(
                "the answer you read is gone",
                "to write a new one, run this again without --replace",
            ));
        }
        _ => AnswerAction::Answered,
    };
    let after = match action {
        AnswerAction::Unchanged => None,
        _ => Some(render(vault, &found, held.as_ref(), answer, author)?),
    };
    Ok(AnswerPlan {
        path: vault.root().join(&found.relative),
        residence,
        before: found.contents,
        after,
        action,
    })
}

/// Whether `author` may overwrite the answer already there.
fn check_replacement(
    held: &Answer,
    answer: &Prepared,
    author: Author<'_>,
    locator: &str,
    residence: &str,
) -> Result<(), AgentsError> {
    let read = read_command(locator);
    if author.signer.is_some() && held.signer.is_none() {
        return Err(AgentsError::refused(
            "answer_unsigned",
            format!(
                "Bryan wrote the answer at {residence} line {}, and an agent \
                 cannot replace it; read it with `{read}` and ask Bryan if \
                 it is wrong",
                held.lines.start() + 1
            ),
        ));
    }
    let Some(expected) = &answer.replace else {
        let signer = held.signer.as_deref().unwrap_or("Bryan");
        return Err(AgentsError::refused(
            "answer_exists",
            format!(
                "{signer} already answered this question; read the answer \
                 with `{read}`, then pass its digest with --replace to \
                 replace it"
            ),
        ));
    };
    if !digest_matches(&held.digest, expected) {
        return Err(stale_answer(
            "the answer changed since you read it",
            &format!(
                "read it again with `{read}` and pass the new digest if \
                 yours should still replace it"
            ),
        ));
    }
    if held.holds_task {
        return Err(AgentsError::refused(
            "answer_holds_task",
            format!(
                "a task sits beneath the answer at {residence} line {}; move \
                 it out from under the answer first",
                held.lines.start() + 1
            ),
        ));
    }
    Ok(())
}

fn render(
    vault: &QuestionVault,
    found: &ResolvedTask,
    held: Option<&Answer>,
    answer: &Prepared,
    author: Author<'_>,
) -> Result<String, AgentsError> {
    let contents = &found.contents;
    let indent = child_indent(
        &crate::native::capture::line_spans(contents),
        &found.task,
    );
    let unit = indent
        .strip_prefix(found.task.indentation.as_str())
        .filter(|unit| !unit.is_empty())
        .unwrap_or("\t");
    let block = render_answer(
        author.minute,
        author.signer,
        &answer.text,
        &answer.details,
        // A record outlives the answer it was filed with. A declined
        // record was about the old answer only.
        held.and_then(|held| held.record_link.as_deref())
            .map_or(AnswerEnd::Open, AnswerEnd::Record),
        unit,
    );
    let write = match held {
        Some(held) => task_block_layout::replace_answer(
            contents,
            held.lines.clone(),
            &block,
        ),
        None => task_block_layout::insert_answer(
            contents,
            found.task.line_index,
            &block,
            vault.settings(),
        )
        .map_err(|refusal| {
            AgentsError::refused(refusal.code, refusal.message)
        })?,
    };
    Ok(write.updated)
}

/// The command that shows a question's full answer and its digest.
fn read_command(locator: &str) -> String {
    format!("bob questions list -t '{}'", locator.trim())
}

pub(super) fn stale_answer(problem: &str, fix: &str) -> AgentsError {
    AgentsError {
        code: "digest_mismatch",
        message: format!("{problem}; {fix}"),
        exit_code: EXIT_STALE_ANSWER,
    }
}

pub(super) fn duplicate_answer(residence: &str, rows: &[usize]) -> AgentsError {
    let lines: Vec<String> =
        rows.iter().map(|row| (row + 1).to_string()).collect();
    AgentsError::refused(
        DUPLICATE_ANSWER,
        format!(
            "this question has {} answers, on lines {} of {residence}; \
             remove all but one, then run this again",
            rows.len(),
            lines.join(" and "),
        ),
    )
}

#[cfg(test)]
mod tests;
