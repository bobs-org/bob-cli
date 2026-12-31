//! Whether a task is a question, and how far its answer has come. Reads the
//! config once, so one command sees one set of rules.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::is_question_task;
use crate::native::{
    config::{self, load_questions_config, PlanConfig},
    note_tasks::NoteTaskScan,
    pomodoro_homes::{DiskHomeSource, HomeResolver},
    projects::{frontmatter_is_record, parse_frontmatter},
    records::root::storable_root,
    task_answer::content::{read_answer, Answer, TaskAnswer},
    vault_links::NoteIndex,
};

/// How far a question's answer has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QuestionState {
    Unanswered,
    Answered,
    /// The answer links to an existing record in `questions.album`.
    Filed,
    /// The answer says that it needs no record.
    Declined,
    /// Two or more answer bullets: nobody can say which one counts.
    DuplicateAnswer,
}

impl QuestionState {
    /// Whether the question may become Done.
    pub(super) fn is_settled(self) -> bool {
        matches!(self, Self::Filed | Self::Declined)
    }
}

/// What a request on a question says about its answer. Bead pages can be
/// public, so the answer's text never goes in here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RequestQuestion {
    pub(crate) state: QuestionState,
    /// The agent that signed the answer; null when Bryan wrote it.
    pub(crate) signer: Option<String>,
    /// `YYYY-MM-DD HH:MM` from the answer's lead.
    pub(crate) stamp: Option<String>,
    pub(crate) digest: Option<String>,
}

/// The root a question's answer is filed under when nobody names one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TaskRoot {
    /// Vault-relative path of the root note.
    pub(super) path: PathBuf,
    /// The notes whose frontmatter decided it, up to the top.
    pub(super) decided_by: Vec<PathBuf>,
}

/// The `questions:` rules for one vault.
pub(crate) struct QuestionLookup {
    root: PathBuf,
    config: PlanConfig,
    album: String,
    homes: HomeResolver<DiskHomeSource>,
    /// Notes a command is about to write, by vault-relative path.
    staged: HashMap<PathBuf, String>,
}

impl QuestionLookup {
    /// `Ok(None)` when question tasks are off. A broken block is an error.
    pub(crate) fn load(root: &Path) -> Result<Option<Self>, String> {
        let path = config::config_path();
        let Some(questions) =
            load_questions_config(&path).map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        let config = config::load_plan_config(&path)
            .map_err(|error| error.to_string())?;
        Ok(Some(Self::new(root, config, questions.album)))
    }

    /// [`Self::load`] for the close rule. A `questions:` block that names a
    /// type but no usable album still says which tasks are questions, so the
    /// lookup comes with what is wrong with the block.
    pub(super) fn load_for_close(
        root: &Path,
    ) -> Option<(Self, Option<String>)> {
        match Self::load(root) {
            Ok(questions) => Some((questions?, None)),
            Err(broken) => {
                let config =
                    config::load_plan_config(&config::config_path()).ok()?;
                config.question_type()?;
                Some((Self::new(root, config, String::new()), Some(broken)))
            }
        }
    }

    fn new(root: &Path, config: PlanConfig, album: String) -> Self {
        Self {
            root: root.to_path_buf(),
            config,
            album,
            homes: HomeResolver::new(DiskHomeSource::new(root)),
            staged: HashMap::new(),
        }
    }

    /// Read the note at `relative` as a command is about to write it.
    pub(super) fn stage(&mut self, relative: &Path, contents: &str) {
        self.staged
            .insert(relative.to_path_buf(), contents.to_owned());
    }

    /// The configured type name, such as `QUESTION`.
    pub(crate) fn task_type(&self) -> &str {
        self.config.question_type().unwrap_or_default()
    }

    /// The stem of the album that keeps answers.
    pub(super) fn album(&self) -> &str {
        &self.album
    }

    /// The root parent of the task on `line` in `residence`: its own
    /// `[root::]` note, or else the root of the note it lives in. When a
    /// record cannot store that root, one sentence says why.
    pub(super) fn task_root(
        &mut self,
        notes: &NoteIndex,
        residence: &Path,
        line_number: usize,
        line: &str,
    ) -> Result<TaskRoot, String> {
        let home = self.homes.home_for_task(residence, line_number, line);
        let path = storable_root(&home, notes, |path| {
            fs::read_to_string(self.root.join(path)).ok()
        })?;
        Ok(TaskRoot {
            path,
            decided_by: home
                .residence_chain
                .into_iter()
                .map(PathBuf::from)
                .collect(),
        })
    }

    /// Forget where every note lives, so that the next question sees a
    /// project that has moved since.
    pub(super) fn forget_homes(&mut self) {
        self.homes = HomeResolver::new(DiskHomeSource::new(&self.root));
    }

    pub(crate) fn is_question(&mut self, residence: &Path, line: &str) -> bool {
        is_question_task(&mut self.homes, &self.config, residence, line)
    }

    /// The record `answer` is filed as: its link must reach an existing
    /// record in the album. A matching title never counts.
    pub(crate) fn record_path(
        &self,
        notes: &NoteIndex,
        residence: &Path,
        answer: &Answer,
    ) -> Option<PathBuf> {
        self.read_record(notes, residence, answer)
            .map(|(path, _)| path)
    }

    /// Keep the bytes that proved the link was a record for the guarded
    /// update. A second read could plan a write against a different note.
    pub(super) fn read_record(
        &self,
        notes: &NoteIndex,
        residence: &Path,
        answer: &Answer,
    ) -> Option<(PathBuf, String)> {
        let target = answer.record_target()?;
        let target = target.split('#').next().unwrap_or(target);
        let path = notes
            .resolve_detailed(Some(residence), target)
            .path()?
            .to_path_buf();
        if path.parent() != Some(Path::new(&self.album)) {
            return None;
        }
        let contents = match self.staged.get(&path) {
            Some(contents) => contents.clone(),
            None => fs::read_to_string(self.root.join(&path)).ok()?,
        };
        parse_frontmatter(&contents)
            .is_some_and(|frontmatter| frontmatter_is_record(&frontmatter))
            .then_some((path, contents))
    }

    pub(crate) fn state(
        &self,
        notes: &NoteIndex,
        residence: &Path,
        answer: &TaskAnswer,
    ) -> QuestionState {
        self.state_and_record(notes, residence, answer).0
    }

    pub(super) fn state_and_record(
        &self,
        notes: &NoteIndex,
        residence: &Path,
        answer: &TaskAnswer,
    ) -> (QuestionState, Option<PathBuf>) {
        match answer {
            TaskAnswer::Duplicate(_) => (QuestionState::DuplicateAnswer, None),
            TaskAnswer::One(answer) => {
                let blank = answer.is_blank();
                match self.record_path(notes, residence, answer) {
                    Some(path) if !blank => (QuestionState::Filed, Some(path)),
                    _ if answer.declined => (QuestionState::Declined, None),
                    _ if blank => (QuestionState::Unanswered, None),
                    _ => (QuestionState::Answered, None),
                }
            }
            TaskAnswer::None => (QuestionState::Unanswered, None),
        }
    }

    /// The `question` object of a request, or `None` for any other task.
    pub(crate) fn request_question(
        &mut self,
        notes: &NoteIndex,
        residence: &Path,
        lines: &[&str],
        scan: &NoteTaskScan,
        task_line: usize,
    ) -> Option<RequestQuestion> {
        if !self.is_question(residence, lines.get(task_line)?) {
            return None;
        }
        let answer = read_answer(lines, scan, task_line);
        let state = self.state(notes, residence, &answer);
        let written = match answer {
            TaskAnswer::One(answer) if !answer.is_blank() => Some(answer),
            _ => None,
        };
        let (signer, stamp, digest) = written
            .map(|answer| (answer.signer, answer.stamp, Some(answer.digest)))
            .unwrap_or_default();
        Some(RequestQuestion {
            state,
            signer,
            stamp,
            digest,
        })
    }
}
