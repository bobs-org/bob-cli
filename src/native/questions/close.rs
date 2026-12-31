//! The close rule: a question becomes Done only after its answer is filed or
//! its record is declined.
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
    album::ALBUM_INVALID,
    check::{decline_command, likely_needs, repair_command},
    cli::{questions_off, refuse_agent},
    draft::{can_decline, ClosingItem, DraftEdit, DraftFiling, UnfiledAnswer},
    file::{plan_filing, FileInput, Form, Missing},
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
    /// The answer as the vault holds it now.
    #[serde(skip)]
    held: TaskAnswer,
}

impl UnfiledQuestion {
    /// Make the fix ask for just what the form of the saved question misses.
    fn fix_with(&mut self, vault: &QuestionVault, missing: &[Missing]) {
        if self.fix.is_some() {
            self.fix = Some(repair_command(
                vault,
                &self.question,
                &self.held,
                missing,
            ));
        }
    }
}

/// Why there is no form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct FormError {
    code: &'static str,
    message: String,
}

impl From<AgentsError> for FormError {
    fn from(error: AgentsError) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

/// Every unfiled question one write would finish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct UnfiledCloses {
    questions: Vec<UnfiledQuestion>,
    /// What `bob questions file --dry-run` returns for a single question.
    /// The bullets of a draft that answers it count as its arguments.
    form: Option<Form>,
    form_error: Option<FormError>,
    /// The change to a capture draft that adds what is missing.
    draft_edit: Option<DraftEdit>,
    /// The change to a capture draft that closes the question without a
    /// record instead.
    decline_edit: Option<DraftEdit>,
    /// The single question may close without a record.
    #[serde(skip)]
    can_decline: bool,
    /// A draft answers the question, so `form_error` is about its bullets.
    #[serde(skip)]
    typed: bool,
}

/// Find every question that `changes` turn Done while it is neither filed nor
/// declined. A record that is among `changes` counts as filed.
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
    unfiled_draft_closes(root, changes, now, None, origins)
}

/// The questions a write turns Done, and the rules that found them.
struct Finished<'c, 'a> {
    closes: Vec<Close<'c, 'a>>,
    questions: QuestionLookup,
    /// What is wrong with the `questions:` block.
    broken: Option<String>,
}

fn finished_questions<'c, 'a>(
    root: &Path,
    changes: &'c [NoteChange<'a>],
    origins: impl Fn(&NoteChange<'_>, &NoteTaskSettings) -> TaskOrigins,
) -> Option<Finished<'c, 'a>> {
    let finished = newly_finished(changes);
    if finished.is_empty() {
        return None;
    }
    let (mut questions, broken) = QuestionLookup::load_for_close(root)?;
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
    (!closes.is_empty()).then_some(Finished {
        closes,
        questions,
        broken,
    })
}

impl Finished<'_, '_> {
    /// Drop the questions that are settled once `changes` land. Returns the
    /// notes of the vault after them.
    fn drop_settled(
        &mut self,
        root: &Path,
        changes: &[NoteChange<'_>],
    ) -> Result<NoteIndex, AgentsError> {
        for change in changes {
            self.questions.stage(change.relative, change.after);
        }
        let mut paths: Vec<PathBuf> = requests::live_notes(root)
            .map_err(request_error)?
            .iter()
            .map(|path| path.strip_prefix(root).unwrap_or(path).to_path_buf())
            .collect();
        paths
            .extend(changes.iter().map(|change| change.relative.to_path_buf()));
        let index = NoteIndex::from_paths(paths);
        // With a broken config Bob cannot tell what is filed.
        self.closes.retain(|close| {
            self.broken.is_some()
                || !close.state(&self.questions, &index).is_settled()
        });
        Ok(index)
    }
}

/// Whether `changes`, which file the answer of the question `^block_id` in
/// `note` without being asked to, finish that question and no other unfiled
/// one. Closing several at once needs each answer filed first, and a task
/// that is no question any more needs no record.
pub(crate) fn finishes_only(
    root: &Path,
    changes: &[NoteChange<'_>],
    note: &str,
    block_id: &str,
    origins: impl Fn(&NoteChange<'_>, &NoteTaskSettings) -> TaskOrigins,
) -> Result<bool, AgentsError> {
    let Some(mut finished) = finished_questions(root, changes, origins) else {
        return Ok(false);
    };
    let count = finished.closes.len();
    finished.closes.retain(|close| !close.was(note, block_id));
    if finished.closes.len() == count {
        return Ok(false);
    }
    if !finished.closes.is_empty() {
        finished.drop_settled(root, changes)?;
    }
    Ok(finished.closes.is_empty())
}

/// [`unfiled_closes`] for a capture that planned to file one answer.
/// `planned` is that answer when it could not be filed.
pub(crate) fn unfiled_draft_closes(
    root: &Path,
    changes: &[NoteChange<'_>],
    now: NaiveDateTime,
    planned: Option<UnfiledAnswer<'_>>,
    origins: impl Fn(&NoteChange<'_>, &NoteTaskSettings) -> TaskOrigins,
) -> Result<Option<UnfiledCloses>, AgentsError> {
    let Some(mut finished) = finished_questions(root, changes, origins) else {
        return Ok(None);
    };
    let index = finished.drop_settled(root, changes)?;
    let Finished {
        closes,
        mut questions,
        broken,
    } = finished;
    if closes.is_empty() {
        return Ok(None);
    }

    let vault = QuestionVault::open(root.to_path_buf())?;
    let mut unfiled: Vec<UnfiledQuestion> = closes
        .iter()
        .map(|close| close.describe(&vault, &mut questions, &index, now))
        .collect();
    unfiled.sort_by(|left, right| {
        let place = |close: &UnfiledQuestion| {
            (close.question.note.clone(), close.question.line)
        };
        place(left).cmp(&place(right))
    });
    // One draft can answer one question and finish another.
    let planned = planned.filter(|planned| {
        matches!(unfiled.as_slice(), [only] if planned.is_for(&only.question))
    });
    let (form, form_error) = match (unfiled.as_slice(), broken) {
        (_, Some(message)) => (
            None,
            Some(FormError {
                code: "config_invalid",
                message,
            }),
        ),
        ([only], None) => match planned {
            // Planning it again would double the slowest part of a preview.
            Some(planned) => split_form(&planned.filing.form),
            None => single_form(&vault, root, only, now),
        },
        _ => (None, None),
    };
    // The bullets of a draft are no arguments of the command.
    if let (Some(form), false) =
        (&form, planned.is_some_and(|planned| planned.typed))
    {
        unfiled[0].fix_with(&vault, &form.missing);
    }
    let can_decline = matches!(unfiled.as_slice(), [only]
        if may_decline(root, &only.question, &form, &form_error, now));
    Ok(Some(UnfiledCloses {
        typed: planned.is_some_and(|planned| planned.typed),
        questions: unfiled,
        form,
        form_error,
        draft_edit: None,
        decline_edit: None,
        can_decline,
    }))
}

/// Whether `question` may close without a record. Its form knows. Without
/// one, only an album that cannot hold an answer leaves that open.
fn may_decline(
    root: &Path,
    question: &Question,
    form: &Option<Form>,
    form_error: &Option<FormError>,
    now: NaiveDateTime,
) -> bool {
    match (form, form_error) {
        (Some(form), _) => form.can_decline(),
        (None, Some(error)) => {
            [ALBUM_INVALID, "task_in_album"].contains(&error.code)
                && can_decline(root, question.locator.clone(), now)
        }
        (None, None) => false,
    }
}

/// The report about an answer that a draft could not file. The close rule has
/// nothing to say when the question is Done already, but its bullets must not
/// be dropped in silence.
pub(crate) fn unfiled_draft_answer(
    root: &Path,
    typed: &DraftFiling,
    now: NaiveDateTime,
) -> Result<UnfiledCloses, AgentsError> {
    let vault = QuestionVault::open(root.to_path_buf())?;
    let mut questions = QuestionLookup::load(root)
        .map_err(|message| AgentsError::refused("config_invalid", message))?
        .ok_or_else(questions_off)?;
    let found = vault.resolve_question(&mut questions, &typed.locator)?;
    let question = vault.describe(&questions, &found, now.date());
    let lines: Vec<&str> = found.contents.lines().collect();
    let note = QuestionNote {
        index: &found.note_index,
        relative: &found.relative,
        lines: &lines,
        scan: &found.scan,
    };
    let needs = likely_needs(&mut questions, &note, &found.task, &question);
    let held = read_answer(&lines, &found.scan, found.task.line_index);
    let (form, form_error) = split_form(&typed.form);
    Ok(UnfiledCloses {
        can_decline: may_decline(root, &question, &form, &form_error, now),
        questions: vec![UnfiledQuestion {
            fix: Some(repair_command(&vault, &question, &held, &needs)),
            question,
            held,
        }],
        form,
        form_error,
        draft_edit: None,
        decline_edit: None,
        typed: true,
    })
}

fn split_form(
    form: &Result<Form, FormError>,
) -> (Option<Form>, Option<FormError>) {
    match form {
        Ok(form) => (Some(form.clone()), None),
        Err(error) => (None, Some(error.clone())),
    }
}

impl UnfiledCloses {
    /// Add the edits that put the missing bullets in the draft, or decline
    /// the record, when one of its `items` finishes the question.
    pub(crate) fn offer_draft_edits(&mut self, items: &[ClosingItem<'_>]) {
        let [only] = self.questions.as_slice() else {
            return;
        };
        if self.can_decline
            && let Some(block_id) = &only.question.block_id
        {
            self.decline_edit =
                DraftEdit::declining(items, &only.question.note, block_id);
        }
        let Some(form) = &self.form else {
            return;
        };
        let item = items.iter().find(|item| {
            item.note == only.question.note
                && Some(item.block_id) == only.question.block_id.as_deref()
        });
        self.draft_edit = item.and_then(|item| DraftEdit::new(item, form));
    }

    /// The refusal of a real run: every question with its note and what to
    /// do about it.
    pub(crate) fn message(&self) -> String {
        let mut text = match self.questions.as_slice() {
            [_] => "a question becomes Done only after its answer is filed \
                    or its record is declined; do that first, or cancel the \
                    question"
                .to_owned(),
            many => format!(
                "{} questions become Done only after their answers are \
                 filed or their records are declined; do that for each one \
                 first, or cancel it",
                many.len()
            ),
        };
        for unfiled in &self.questions {
            text.push_str(&format!("\n  {}", unfiled.line()));
        }
        match &self.form_error {
            Some(error) if error.code == "config_invalid" => {
                text.push_str(&format!(
                    "\n  fix the config: {}",
                    error.message
                ));
            }
            Some(error) if self.typed || error.code == ALBUM_INVALID => {
                text.push_str(&format!("\n  {}", error.message));
            }
            _ => {}
        }
        if let Some(edit) = &self.draft_edit {
            text.push_str(&format!("\n  {}", edit.help));
        }
        match (&self.decline_edit, self.questions.as_slice()) {
            (Some(edit), _) => text.push_str(&format!("\n  {}", edit.help)),
            (None, [only]) if self.can_decline => {
                text.push_str(&format!(
                    "\n  or close it without a record: {}",
                    decline_command(&only.question)
                ));
            }
            _ => {}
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
            QuestionState::Answered => "has an answer that is not filed",
            QuestionState::Filed => "has a record",
            QuestionState::Declined => "says that it needs no record",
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
        Err(error) => (None, Some(FormError::from(error))),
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
    /// Whether this was the question `^block_id` in `note` before the write.
    fn was(&self, note: &str, block_id: &str) -> bool {
        self.before.as_ref().is_some_and(|before| {
            requests::slash_path(before.change.relative) == note
                && before.task.block_id.as_deref() == Some(block_id)
        })
    }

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
        questions: &mut QuestionLookup,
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
        let held = read_answer(&lines, scan, task.line_index);
        let fix = self.before.is_some().then(|| {
            let needs = likely_needs(questions, &note, task, &question);
            repair_command(vault, &question, &held, &needs)
        });
        UnfiledQuestion {
            fix,
            question,
            held,
        }
    }
}

#[cfg(test)]
mod tests;
