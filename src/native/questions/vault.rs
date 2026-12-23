//! The vault a `bob questions` command works in, and one question in it as
//! every form of the command reports it.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use serde::Serialize;

use super::lookup::{QuestionLookup, QuestionState};
use crate::native::{
    agents::{
        bind::request_error,
        requests::{self, Lane, ResolvedTask},
        store::{AgentsError, AgentsVault},
    },
    collect_done::has_task_tag,
    note_tasks::{self, NoteTask, NoteTaskScan, NoteTaskSettings},
    ref_tasks::task_mark,
    task_answer::content::{read_answer, AnswerDetail, TaskAnswer},
    task_instants::task_instants,
    vault_links::NoteIndex,
};

/// An open vault and its task settings.
pub(super) struct QuestionVault {
    agents: AgentsVault,
    settings: NoteTaskSettings,
}

/// One question task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Question {
    /// Stable task key, as `bob agents requests` prints it.
    pub(super) locator: String,
    pub(super) block_id: Option<String>,
    pub(super) title: String,
    /// Vault-relative path of the note the task lives in.
    pub(super) note: String,
    /// One-based line of the task.
    pub(super) line: usize,
    pub(super) lane: &'static str,
    /// When it was asked: `YYYY-MM-DDTHH:MM`, or only the date.
    pub(super) created: Option<String>,
    pub(super) age_days: Option<i64>,
    pub(super) state: QuestionState,
    pub(super) answer: Option<QuestionAnswer>,
}

/// The one answer a question holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct QuestionAnswer {
    pub(super) text: String,
    pub(super) details: Vec<AnswerDetail>,
    pub(super) stamp: Option<String>,
    /// The agent that signed it; null when Bryan wrote it.
    pub(super) signer: Option<String>,
    pub(super) digest: String,
    /// Vault-relative path of the record it is filed as.
    pub(super) record: Option<String>,
}

/// Every open question, plus the notes that could not be read.
#[derive(Debug, Default)]
pub(super) struct QuestionScan {
    pub(super) questions: Vec<Question>,
    pub(super) warnings: Vec<String>,
}

impl QuestionVault {
    pub(super) fn open(root: PathBuf) -> Result<Self, AgentsError> {
        let agents = AgentsVault::open(root)?;
        let settings = note_tasks::read_settings(&agents.root);
        Ok(Self { agents, settings })
    }

    pub(super) fn root(&self) -> &Path {
        &self.agents.root
    }

    pub(super) fn settings(&self) -> &NoteTaskSettings {
        &self.settings
    }

    /// The question `locator` names, in any lane.
    pub(super) fn resolve_question(
        &self,
        questions: &mut QuestionLookup,
        locator: &str,
    ) -> Result<ResolvedTask, AgentsError> {
        let found =
            requests::resolve_task(self.root(), &self.settings, locator)
                .map_err(request_error)?;
        let line = found
            .contents
            .lines()
            .nth(found.task.line_index)
            .unwrap_or_default();
        if questions.is_question(&found.relative, line) {
            return Ok(found);
        }
        Err(AgentsError::refused(
            "not_a_question",
            format!(
                "the task at {} line {} is not a question; only a task of \
                 type {} can be answered",
                requests::slash_path(&found.relative),
                found.task.line_index + 1,
                questions.task_type()
            ),
        ))
    }

    /// Everything reported about one question.
    pub(super) fn describe(
        &self,
        questions: &QuestionLookup,
        found: &ResolvedTask,
        today: NaiveDate,
    ) -> Question {
        let lines: Vec<&str> = found.contents.lines().collect();
        self.question(
            questions,
            &found.note_index,
            &found.relative,
            (&lines, &found.scan),
            &found.task,
            today,
        )
    }

    /// Every open question in the vault: answered ones first, then the
    /// longest waiting.
    pub(super) fn open_questions(
        &self,
        questions: &mut QuestionLookup,
        today: NaiveDate,
    ) -> Result<QuestionScan, AgentsError> {
        let root = self.root();
        let paths = requests::live_notes(root).map_err(request_error)?;
        let relatives: Vec<PathBuf> = paths
            .iter()
            .map(|path| path.strip_prefix(root).unwrap_or(path).to_path_buf())
            .collect();
        let notes = NoteIndex::from_paths(relatives.iter().cloned());
        let mut found = QuestionScan::default();
        for (path, relative) in paths.iter().zip(&relatives) {
            let contents = match fs::read_to_string(path) {
                Ok(contents) => contents,
                Err(error) => {
                    found.warnings.push(format!(
                        "{}: {error}",
                        requests::slash_path(relative)
                    ));
                    continue;
                }
            };
            // Parse only the notes that hold an open question.
            if !contents.lines().any(|line| {
                is_open_task_text(line) && questions.is_question(relative, line)
            }) {
                continue;
            }
            let lines: Vec<&str> = contents.lines().collect();
            let scan = note_tasks::scan(&contents, &self.settings);
            for task in scan.tasks() {
                if !Lane::of(task.status_symbol, task.status_type).is_closed()
                    && lines.get(task.line_index).is_some_and(|line| {
                        questions.is_question(relative, line)
                    })
                {
                    found.questions.push(self.question(
                        questions,
                        &notes,
                        relative,
                        (&lines, &scan),
                        task,
                        today,
                    ));
                }
            }
        }
        found.questions.sort_by(|left, right| {
            let unanswered = |question: &Question| {
                question.state == QuestionState::Unanswered
            };
            unanswered(left)
                .cmp(&unanswered(right))
                .then_with(|| right.age_days.cmp(&left.age_days))
                .then_with(|| left.created.cmp(&right.created))
                .then_with(|| left.note.cmp(&right.note))
                .then_with(|| left.line.cmp(&right.line))
        });
        Ok(found)
    }

    fn question(
        &self,
        questions: &QuestionLookup,
        notes: &NoteIndex,
        relative: &Path,
        (lines, scan): (&[&str], &NoteTaskScan),
        task: &NoteTask,
        today: NaiveDate,
    ) -> Question {
        let line = lines.get(task.line_index).copied().unwrap_or_default();
        let created = task_instants(line).created;
        let answer = read_answer(lines, scan, task.line_index);
        let state = questions.state(notes, relative, &answer);
        let answer = match answer {
            TaskAnswer::One(answer) if !answer.is_blank() => {
                Some(QuestionAnswer {
                    record: questions
                        .record_path(notes, relative, &answer)
                        .map(|path| requests::slash_path(&path)),
                    text: answer.text,
                    details: answer.details,
                    stamp: answer.stamp,
                    signer: answer.signer,
                    digest: answer.digest,
                })
            }
            _ => None,
        };
        Question {
            locator: requests::stable_key(relative, scan, task, &self.settings),
            block_id: task.block_id.clone(),
            title: requests::snapshot_title(
                &task.description,
                &format!("{}/", self.agents.folder),
            ),
            note: requests::slash_path(relative),
            line: task.line_index + 1,
            lane: Lane::of(task.status_symbol, task.status_type).as_str(),
            created: created.as_ref().map(|created| match created.minute {
                Some(minute) => minute.format("%Y-%m-%dT%H:%M").to_string(),
                None => created.date.to_string(),
            }),
            age_days: created
                .map(|created| (today - created.date).num_days().max(0)),
            state,
            answer,
        }
    }
}

/// A cheap line test that every open task passes.
fn is_open_task_text(line: &str) -> bool {
    task_mark(line).is_some_and(|mark| !matches!(mark, 'x' | 'X' | '-'))
        && has_task_tag(line)
}
