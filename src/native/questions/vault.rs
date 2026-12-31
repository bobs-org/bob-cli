//! The vault a `bob questions` command works in, and one question in it as
//! every form of the command reports it.

use std::path::{Path, PathBuf};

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
    note_queue::{projection::Projection, Queue},
    note_tasks::{self, NoteTask, NoteTaskScan, NoteTaskSettings},
    ob::{self, MaintenanceLock},
    ref_tasks::task_mark,
    task_answer::content::{read_answer, AnswerDetail, TaskAnswer},
    task_instants::task_instants,
    task_status_hooks::archived_markdown_files,
    vault_links::NoteIndex,
};

/// The command name in what waiting and recovering print.
const COMMAND: &str = "bob questions";

/// An open vault and its task settings.
///
/// On a server a claim, and the block ID it gives its task, can wait in the
/// note queue for days. A vault opened [`Self::with_queue`] finds every
/// question as it will be once the queue is empty, so the ID an agent was
/// told works at once. Only finding is done there: a write starts from
/// [`Self::in_its_file`], and every line number counts the lines of the file.
#[derive(Clone)]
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

impl Question {
    /// The locator a person types: `note:block-id` when the task has an ID.
    pub(super) fn short_locator(&self) -> String {
        match &self.block_id {
            Some(id) => format!(
                "{}:{id}",
                self.note.strip_suffix(".md").unwrap_or(&self.note)
            ),
            None => self.locator.clone(),
        }
    }
}

/// Every open question, plus the notes that could not be read.
#[derive(Debug, Default)]
pub(super) struct QuestionScan {
    pub(super) questions: Vec<Question>,
    pub(super) warnings: Vec<String>,
}

/// A note that holds questions, as one scan read it.
pub(super) struct QuestionNote<'a> {
    /// Every note of the scan, for resolving links.
    pub(super) index: &'a NoteIndex,
    pub(super) relative: &'a Path,
    pub(super) lines: &'a [&'a str],
    pub(super) scan: &'a NoteTaskScan,
}

impl QuestionVault {
    pub(super) fn open(root: PathBuf) -> Result<Self, AgentsError> {
        let agents = AgentsVault::open(root)?;
        let settings = note_tasks::read_settings(&agents.root);
        Ok(Self { agents, settings })
    }

    /// The same vault with everything queued by now already in its notes.
    pub(super) fn with_queue(&self) -> Result<Self, AgentsError> {
        Ok(Self {
            agents: self.agents.clone().with_queue()?,
            settings: self.settings.clone(),
        })
    }

    /// A form must not see half of a write even when no projection is needed.
    pub(super) fn settle(&self) -> Result<(), AgentsError> {
        self.agents.settle_for(COMMAND)
    }

    /// The disk lookup is authoritative only if the task is unique and no
    /// pending change can reach its note. A miss may itself be a queued ID.
    pub(super) fn filing_task(
        &self,
        questions: &mut QuestionLookup,
        locator: &str,
        live: Option<&NoteIndex>,
        queue: Queue,
    ) -> Result<(Self, ResolvedTask, Option<Queue>), AgentsError> {
        if let Some(index) = live
            && let Ok(found) = requests::resolve_task_indexed(
                self.agents.notes(),
                &self.settings,
                locator,
                index.clone(),
            )
            && queue.unrelated(
                &requests::slash_path(&found.relative),
                &found.contents,
            )
        {
            let asked = self.require_question(questions, found)?;
            return Ok((self.clone(), asked, Some(queue)));
        }
        let projection =
            Projection::from_queue(self.root(), &ob::child_env(), queue);
        let projected = Self {
            agents: self.agents.clone().with_projection(projection),
            settings: self.settings.clone(),
        };
        let asked = projected.resolve_in(questions, locator, live)?;
        Ok((projected, asked, None))
    }

    /// [`Self::with_queue`] for a command that only reads, which must not
    /// meet half of a write.
    pub(super) fn for_reading(&self) -> Result<Self, AgentsError> {
        self.settle()?;
        self.with_queue()
    }

    /// Hold the vault lock for one write, and undo one that was cut short.
    pub(super) fn lock(&self) -> Result<MaintenanceLock, AgentsError> {
        self.agents.lock_for(COMMAND)
    }

    /// `found` as its file has it.
    pub(super) fn in_its_file(
        &self,
        found: &ResolvedTask,
    ) -> Result<ResolvedTask, AgentsError> {
        self.agents.in_its_file(found, &self.settings)
    }

    pub(super) fn root(&self) -> &Path {
        &self.agents.root
    }

    pub(super) fn settings(&self) -> &NoteTaskSettings {
        &self.settings
    }

    pub(super) fn agents(&self) -> &AgentsVault {
        &self.agents
    }

    /// The task's title without tags, fields, and agent links.
    pub(super) fn title(&self, task: &NoteTask) -> String {
        requests::snapshot_title(
            &task.description,
            &format!("{}/", self.agents.folder),
        )
    }

    /// The question `locator` names, in any lane.
    pub(super) fn resolve_question(
        &self,
        questions: &mut QuestionLookup,
        locator: &str,
    ) -> Result<ResolvedTask, AgentsError> {
        let found = requests::resolve_task(
            self.agents.notes(),
            &self.settings,
            locator,
        )
        .map_err(request_error)?;
        self.require_question(questions, found)
    }

    /// [`Self::resolve_question`] that also finds questions in the `done/`
    /// archive, where `bob nightly` moves closed tasks.
    pub(super) fn resolve_question_anywhere(
        &self,
        questions: &mut QuestionLookup,
        locator: &str,
    ) -> Result<ResolvedTask, AgentsError> {
        self.resolve_in(questions, locator, None)
    }

    /// Search live notes first. Only a miss permits an archive lookup.
    pub(super) fn resolve_in(
        &self,
        questions: &mut QuestionLookup,
        locator: &str,
        live: Option<&NoteIndex>,
    ) -> Result<ResolvedTask, AgentsError> {
        let notes = self.agents.notes();
        let live = match live {
            Some(index) => index.clone(),
            None => NoteIndex::from_paths(
                requests::live_notes(self.root())
                    .map_err(request_error)?
                    .into_iter()
                    .map(|path| {
                        path.strip_prefix(self.root())
                            .unwrap_or(&path)
                            .to_path_buf()
                    }),
            ),
        };
        let resolve = |index| {
            requests::resolve_task_indexed(
                notes,
                &self.settings,
                locator,
                index,
            )
        };
        let found = match resolve(live.clone()) {
            Err(error) if error.code == "task_not_found" => {
                let archive = self.archived_notes()?;
                let all = live.adding(archive.iter().map(|path| {
                    path.strip_prefix(self.root()).unwrap_or(path).to_path_buf()
                }));
                resolve(all).map_err(|_| error)
            }
            found => found,
        };
        self.require_question(questions, found.map_err(request_error)?)
    }

    fn archived_notes(&self) -> Result<Vec<PathBuf>, AgentsError> {
        archived_markdown_files(self.root()).map_err(|error| {
            AgentsError::io("io_error", format!("read done/: {error}"))
        })
    }

    fn require_question(
        &self,
        questions: &mut QuestionLookup,
        found: ResolvedTask,
    ) -> Result<ResolvedTask, AgentsError> {
        let line = found
            .contents
            .lines()
            .nth(found.task.line_index)
            .unwrap_or_default();
        if questions.is_question(&found.relative, line) {
            return Ok(found);
        }
        let note = requests::slash_path(&found.relative);
        Err(AgentsError::refused(
            "not_a_question",
            format!(
                "the task at {note} line {} is not a question; only a task \
                 of type {} can be answered",
                self.agents.file_line(&note, found.task.line_index + 1),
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
        let note = QuestionNote {
            index: &found.note_index,
            relative: &found.relative,
            lines: &lines,
            scan: &found.scan,
        };
        self.question(questions, &note, &found.task, today)
    }

    /// Every open question in the vault: answered ones first, then the
    /// longest waiting.
    pub(super) fn open_questions(
        &self,
        questions: &mut QuestionLookup,
        today: NaiveDate,
    ) -> Result<QuestionScan, AgentsError> {
        let paths = requests::live_notes(self.root()).map_err(request_error)?;
        let mut found = QuestionScan::default();
        found.warnings = self.visit_questions(
            questions,
            &paths,
            is_open_task_text,
            |questions, note, task| {
                if !Lane::of(task.status_symbol, task.status_type).is_closed() {
                    let question = self.question(questions, note, task, today);
                    found.questions.push(question);
                }
            },
        );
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

    /// Every closed and open question, archived ones included. Returns a
    /// warning for each note that could not be read.
    pub(super) fn visit_all_questions(
        &self,
        questions: &mut QuestionLookup,
        visit: impl FnMut(&mut QuestionLookup, &QuestionNote<'_>, &NoteTask),
    ) -> Result<Vec<String>, AgentsError> {
        let mut paths =
            requests::live_notes(self.root()).map_err(request_error)?;
        paths.extend(self.archived_notes()?);
        let is_task =
            |line: &str| task_mark(line).is_some() && has_task_tag(line);
        Ok(self.visit_questions(questions, &paths, is_task, visit))
    }

    /// Visit every question in the notes at the absolute `paths`. A note is
    /// parsed only when it has a question on a line that `may_match`.
    fn visit_questions(
        &self,
        questions: &mut QuestionLookup,
        paths: &[PathBuf],
        may_match: impl Fn(&str) -> bool,
        mut visit: impl FnMut(&mut QuestionLookup, &QuestionNote<'_>, &NoteTask),
    ) -> Vec<String> {
        let root = self.root();
        let relatives: Vec<PathBuf> = paths
            .iter()
            .map(|path| path.strip_prefix(root).unwrap_or(path).to_path_buf())
            .collect();
        let index = NoteIndex::from_paths(relatives.iter().cloned());
        let mut warnings = Vec::new();
        for (path, relative) in paths.iter().zip(&relatives) {
            let contents = match self.agents.notes().read_at(relative, path) {
                Ok(contents) => contents,
                Err(error) => {
                    warnings.push(format!(
                        "{}: {error}",
                        requests::slash_path(relative)
                    ));
                    continue;
                }
            };
            if !contents.lines().any(|line| {
                may_match(line) && questions.is_question(relative, line)
            }) {
                continue;
            }
            let lines: Vec<&str> = contents.lines().collect();
            let scan = note_tasks::scan(&contents, &self.settings);
            let note = QuestionNote {
                index: &index,
                relative,
                lines: &lines,
                scan: &scan,
            };
            for task in scan.tasks() {
                if lines
                    .get(task.line_index)
                    .is_some_and(|line| questions.is_question(relative, line))
                {
                    visit(questions, &note, task);
                }
            }
        }
        warnings
    }

    /// Everything reported about the question `task` in `note`.
    pub(super) fn question(
        &self,
        questions: &QuestionLookup,
        note: &QuestionNote<'_>,
        task: &NoteTask,
        today: NaiveDate,
    ) -> Question {
        let QuestionNote {
            index: notes,
            relative,
            lines,
            scan,
        } = *note;
        let line = lines.get(task.line_index).copied().unwrap_or_default();
        let created = task_instants(line).created;
        let answer = read_answer(lines, scan, task.line_index);
        let (state, record) =
            questions.state_and_record(notes, relative, &answer);
        let answer = match answer {
            TaskAnswer::One(answer) if !answer.is_blank() => {
                Some(QuestionAnswer {
                    record: record.map(|path| requests::slash_path(&path)),
                    text: answer.text,
                    details: answer.details,
                    stamp: answer.stamp,
                    signer: answer.signer,
                    digest: answer.digest,
                })
            }
            _ => None,
        };
        let note = requests::slash_path(relative);
        Question {
            locator: requests::stable_key(relative, scan, task, &self.settings),
            block_id: task.block_id.clone(),
            title: self.title(task),
            line: self.agents.file_line(&note, task.line_index + 1),
            note,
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
