//! The close rule: a question becomes Done only after its answer is filed.
//!
//! A command that can finish tasks compares its notes before and after with
//! [`unfiled_closes`], just before it writes them. The rule and the list of
//! those commands are `docs/questions.md` §Closing a question.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;
use serde::Serialize;

use super::{
    check::repair_command,
    cli::{questions_off, refuse_agent},
    file::{plan_filing, FileInput, Form},
    lookup::{QuestionLookup, QuestionState},
    vault::{Question, QuestionNote, QuestionVault},
};
use crate::native::{
    agents::{
        bind::request_error,
        requests::{self, Lane},
        store::AgentsError,
    },
    capture::pair_task_lines,
    collect_done::has_task_tag,
    note_tasks::{self, NoteTask, NoteTaskScan, NoteTaskSettings},
    ref_tasks::{strip_blockquote_prefix, task_mark},
    task_answer::content::{read_answer, TaskAnswer},
    task_theme::{parse_task_theme, TaskThemeState},
    vault_links::NoteIndex,
};

/// The refusal of a write that would finish an unfiled question.
pub(crate) const ANSWER_REQUIRED: &str = "question_answer_required";

/// One note, before and after the write.
pub(crate) struct NoteChange<'a> {
    /// Vault-relative path.
    pub(crate) relative: &'a Path,
    /// Empty when the write creates the note.
    pub(crate) before: &'a str,
    pub(crate) after: &'a str,
}

/// Where a task was before the write: a changed note and a line in its
/// `before` text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskOrigin {
    relative: PathBuf,
    line: usize,
}

impl TaskOrigin {
    pub(crate) fn new(relative: &Path, line: usize) -> Self {
        Self {
            relative: relative.to_path_buf(),
            line,
        }
    }
}

/// The origin of each task of a note's `after` text, by line. A task that is
/// not listed is new.
pub(crate) type TaskOrigins = BTreeMap<usize, TaskOrigin>;

/// The origins of a write that moves no task to another note.
pub(crate) fn same_note_origins(
    change: &NoteChange<'_>,
    settings: &NoteTaskSettings,
) -> TaskOrigins {
    pair_task_lines(
        change.before,
        change.after,
        &note_tasks::scan(change.before, settings),
        &note_tasks::scan(change.after, settings),
    )
    .into_iter()
    .map(|(old, new)| (new, TaskOrigin::new(change.relative, old)))
    .collect()
}

/// A question the write would finish without filing its answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct UnfiledQuestion {
    /// The question as the vault holds it now. One that is not saved yet is
    /// described as the write would leave it.
    #[serde(flatten)]
    question: Question,
    /// The command that files its answer. Null when it is not saved yet.
    fix: Option<String>,
}

/// Why there is no form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct FormError {
    code: &'static str,
    message: String,
}

/// Every unfiled question one write would finish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct UnfiledCloses {
    questions: Vec<UnfiledQuestion>,
    /// What `bob questions file --dry-run` returns for a single question.
    form: Option<Form>,
    form_error: Option<FormError>,
}

/// Find every question that `changes` turn Done while its answer is not
/// filed. A record that is among `changes` counts as filed.
///
/// `origins` is asked only about a note with a newly finished task, and the
/// config is read only then, so other writes pay for one pass over their
/// lines.
pub(crate) fn unfiled_closes(
    root: &Path,
    changes: &[NoteChange<'_>],
    now: NaiveDateTime,
    origins: impl Fn(&NoteChange<'_>, &NoteTaskSettings) -> TaskOrigins,
) -> Result<Option<UnfiledCloses>, AgentsError> {
    let finished = newly_finished(changes);
    if finished.is_empty() {
        return Ok(None);
    }
    let Some((mut questions, broken)) = QuestionLookup::load_for_close(root)
    else {
        return Ok(None);
    };
    let settings = note_tasks::read_settings(root);
    let mut closes = Vec::new();
    for (change, lines) in finished {
        let scan = note_tasks::scan(change.after, &settings);
        let mut origins = origins(change, &settings);
        for line in lines {
            let Some(task) = scan.task_at(line) else {
                continue;
            };
            if Lane::of(task.status_symbol, task.status_type) != Lane::Done {
                continue;
            }
            let before = origins.remove(&line).and_then(|origin| {
                Before::find(changes, &origin, &settings, &mut questions)
            });
            if before.as_ref().is_some_and(|before| before.done) {
                continue;
            }
            let after = physical_line(change.after, line);
            // A move can leave behind the note that made it a question.
            // Only a type on the task itself says it is something else.
            let was_question =
                before.as_ref().is_some_and(|before| before.question)
                    && parse_task_theme(after) == TaskThemeState::None;
            if was_question || questions.is_question(change.relative, after) {
                closes.push(Close {
                    change,
                    scan: scan.clone(),
                    task: task.clone(),
                    before: before.filter(|before| before.question),
                });
            }
        }
    }
    if closes.is_empty() {
        return Ok(None);
    }

    for change in changes {
        questions.stage(change.relative, change.after);
    }
    let mut paths: Vec<PathBuf> = requests::live_notes(root)
        .map_err(request_error)?
        .iter()
        .map(|path| path.strip_prefix(root).unwrap_or(path).to_path_buf())
        .collect();
    paths.extend(changes.iter().map(|change| change.relative.to_path_buf()));
    let index = NoteIndex::from_paths(paths);
    // With a broken config Bob cannot tell what is filed.
    closes.retain(|close| {
        broken.is_some()
            || close.state(&questions, &index) != QuestionState::Filed
    });
    if closes.is_empty() {
        return Ok(None);
    }

    let vault = QuestionVault::open(root.to_path_buf())?;
    let mut unfiled: Vec<UnfiledQuestion> = closes
        .iter()
        .map(|close| close.describe(&vault, &questions, &index, now))
        .collect();
    unfiled.sort_by(|left, right| {
        let place = |close: &UnfiledQuestion| {
            (close.question.note.clone(), close.question.line)
        };
        place(left).cmp(&place(right))
    });
    let (form, form_error) = match (unfiled.as_slice(), broken) {
        (_, Some(message)) => (
            None,
            Some(FormError {
                code: "config_invalid",
                message,
            }),
        ),
        ([only], None) => single_form(&vault, root, only, now),
        _ => (None, None),
    };
    Ok(Some(UnfiledCloses {
        questions: unfiled,
        form,
        form_error,
    }))
}

impl UnfiledCloses {
    /// The refusal of a real run: every question with its note and what to
    /// do about it.
    pub(crate) fn message(&self) -> String {
        let mut text = match self.questions.as_slice() {
            [_] => "a question becomes Done only after its answer is filed; \
                    file it first, or cancel the question"
                .to_owned(),
            many => format!(
                "{} questions become Done only after their answers are \
                 filed; file each one first, or cancel it",
                many.len()
            ),
        };
        for unfiled in &self.questions {
            text.push_str(&format!("\n  {}", unfiled.line()));
        }
        if let Some(error) = &self.form_error
            && error.code == "config_invalid"
        {
            text.push_str(&format!("\n  fix the config: {}", error.message));
        }
        text
    }
}

impl UnfiledQuestion {
    fn line(&self) -> String {
        let question = &self.question;
        let place = format!("{} ({})", question.title, question.note);
        let Some(fix) = &self.fix else {
            return format!(
                "{place} is not saved as a question yet; save it open, then \
                 answer it"
            );
        };
        let problem = match question.state {
            QuestionState::Unanswered => "has no answer",
            QuestionState::DuplicateAnswer => {
                "has more than one answer; keep one"
            }
            QuestionState::Answered | QuestionState::Filed => {
                "has an answer that is not filed"
            }
        };
        format!("{place} {problem}: {fix}")
    }
}

/// The form for `only`, or why it cannot be shown.
fn single_form(
    vault: &QuestionVault,
    root: &Path,
    only: &UnfiledQuestion,
    now: NaiveDateTime,
) -> (Option<Form>, Option<FormError>) {
    if only.fix.is_none() {
        return (
            None,
            Some(FormError {
                code: "question_not_saved",
                message: "the question is not saved yet; save it open, then \
                          answer it"
                    .to_owned(),
            }),
        );
    }
    let input = FileInput {
        locator: only.question.locator.clone(),
        ..FileInput::default()
    };
    let form = refuse_agent().and_then(|()| {
        // The form is about the vault as it is, so it gets a lookup without
        // the staged notes.
        let mut questions = QuestionLookup::load(root)
            .map_err(|message| AgentsError::refused("config_invalid", message))?
            .ok_or_else(questions_off)?;
        plan_filing(vault, &mut questions, &input, now)
    });
    match form {
        Ok(filing) => (Some(filing.form), None),
        Err(error) => (
            None,
            Some(FormError {
                code: error.code,
                message: error.message,
            }),
        ),
    }
}

/// The finished `#task` lines of each note that no note held before. A line
/// that only moved is an old close.
fn newly_finished<'c, 'a>(
    changes: &'c [NoteChange<'a>],
) -> Vec<(&'c NoteChange<'a>, Vec<usize>)> {
    let finished = |line: &str| {
        let line = strip_blockquote_prefix(line);
        task_mark(line)
            .is_some_and(|mark| !matches!(mark, ' ' | '*' | '/' | '?' | '-'))
            && has_task_tag(line)
    };
    let known: HashSet<&str> = changes
        .iter()
        .flat_map(|change| change.before.lines())
        .filter(|line| finished(line))
        .map(str::trim)
        .collect();
    changes
        .iter()
        .filter_map(|change| {
            let lines: Vec<usize> = change
                .after
                .lines()
                .enumerate()
                .filter(|(_, line)| {
                    finished(line) && !known.contains(line.trim())
                })
                .map(|(index, _)| index)
                .collect();
            (!lines.is_empty()).then_some((change, lines))
        })
        .collect()
}

fn physical_line(text: &str, line: usize) -> &str {
    text.lines().nth(line).unwrap_or_default()
}

/// A finished question before the write.
struct Before<'c, 'a> {
    change: &'c NoteChange<'a>,
    scan: NoteTaskScan,
    task: NoteTask,
    done: bool,
    question: bool,
}

impl<'c, 'a> Before<'c, 'a> {
    fn find(
        changes: &'c [NoteChange<'a>],
        origin: &TaskOrigin,
        settings: &NoteTaskSettings,
        questions: &mut QuestionLookup,
    ) -> Option<Self> {
        let change = changes
            .iter()
            .find(|change| change.relative == origin.relative)?;
        let scan = note_tasks::scan(change.before, settings);
        let task = scan.task_at(origin.line)?.clone();
        let line = physical_line(change.before, origin.line);
        Some(Self {
            done: Lane::of(task.status_symbol, task.status_type) == Lane::Done,
            question: questions.is_question(change.relative, line),
            change,
            scan,
            task,
        })
    }
}

/// One question the write finishes.
struct Close<'c, 'a> {
    change: &'c NoteChange<'a>,
    scan: NoteTaskScan,
    task: NoteTask,
    /// The question as the vault holds it, or `None` when it is only one
    /// after the write.
    before: Option<Before<'c, 'a>>,
}

impl Close<'_, '_> {
    /// How far the answer has come once the write lands.
    fn state(
        &self,
        questions: &QuestionLookup,
        index: &NoteIndex,
    ) -> QuestionState {
        let lines: Vec<&str> = self.change.after.lines().collect();
        let answer = read_answer(&lines, &self.scan, self.task.line_index);
        questions.state(index, self.change.relative, &answer)
    }

    fn describe(
        &self,
        vault: &QuestionVault,
        questions: &QuestionLookup,
        index: &NoteIndex,
        now: NaiveDateTime,
    ) -> UnfiledQuestion {
        let (relative, text, scan, task) = match &self.before {
            Some(before) => (
                before.change.relative,
                before.change.before,
                &before.scan,
                &before.task,
            ),
            None => (
                self.change.relative,
                self.change.after,
                &self.scan,
                &self.task,
            ),
        };
        let lines: Vec<&str> = text.lines().collect();
        let note = QuestionNote {
            index,
            relative,
            lines: &lines,
            scan,
        };
        let question = vault.question(questions, &note, task, now.date());
        let answer: TaskAnswer = read_answer(&lines, scan, task.line_index);
        UnfiledQuestion {
            fix: self
                .before
                .is_some()
                .then(|| repair_command(vault.root(), &question, &answer)),
            question,
        }
    }
}

#[cfg(test)]
mod tests;
