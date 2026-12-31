//! Filing an answer: `bob questions file`. The rules are
//! `docs/questions.md` §Filing an answer.
//!
//! [`plan_filing`] reads the vault and returns the form plus every file the
//! write would change; it never writes. [`file_answer`] commits a complete
//! plan in one guarded write, so a failure at any file leaves all of them as
//! they were. The caller holds the vault lock.

use chrono::NaiveDateTime;
use serde::Serialize;

use super::{
    album::{AnswerAlbum, ChosenRoot, FiledRecord, OfferedRoot, RootSource},
    answer::duplicate_answer,
    lookup::{QuestionLookup, TaskRoot},
    vault::{Question, QuestionVault},
};
use crate::native::{
    agents::{
        bind::mint_id,
        requests::{self, Lane, ResolvedTask},
        store::AgentsError,
    },
    capture::{write_staged_files_guarded, CaptureFailureKind, StagedTextFile},
    host_catalog::ReadDependencies,
    note_queue::Queue,
    note_tasks::{self, BlockIdLookup},
    notebooks::snapshot::FilingInventory,
    projects::catalog::reduce_links,
    records::{
        catalog::{read_frontmatter_head, RecordCatalog},
        stage::StagedRecord,
    },
    task_answer::content::{
        read_answer, readable_text, render_record_link, Answer, AnswerDetail,
        TaskAnswer,
    },
    task_log_stamp::task_log_stamp,
};
use merge::{note_with_answer, NewAnswer};
use record::{record_fields, record_notes, Place, Planner, TaskRef};

mod merge;
mod record;

/// How often one call plans again after a note changed under it.
const MAX_ATTEMPTS: usize = 5;

/// One filing as the caller typed it. Everything but the locator is
/// optional: the form says what is still missing.
#[derive(Debug, Clone, Default)]
pub(super) struct FileInput {
    pub(super) locator: String,
    /// Replaces the answer's text.
    pub(super) answer: Option<String>,
    /// Added beneath the answer.
    pub(super) details: Vec<String>,
    /// The note name, title, or link of the root to file under.
    pub(super) root: Option<String>,
    pub(super) title: Option<String>,
    /// The digest of the answer the caller read, or `none`.
    pub(super) expect: Option<String>,
}

/// One thing a real run still needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Missing {
    Answer,
    Root,
    Title,
}

/// Where the form's answer text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AnswerSource {
    Input,
    Task,
    Record,
}

/// The answer as this filing would leave it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct FormAnswer {
    pub(super) text: String,
    pub(super) source: AnswerSource,
    pub(super) stamp: Option<String>,
    pub(super) signer: Option<String>,
    pub(super) details: Vec<AnswerDetail>,
}

/// The task and its record give different answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Difference {
    pub(super) task: String,
    pub(super) record: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RecordAction {
    Create,
    Update,
}

/// The record this filing writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct FormRecord {
    pub(super) action: RecordAction,
    pub(super) title: String,
    /// Null while the title makes no free filename.
    pub(super) path: Option<String>,
    /// The unrelated note that already has the filename.
    pub(super) taken_by: Option<String>,
    /// The whole record as it will read; null until nothing is missing.
    pub(super) markdown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct FileChange {
    pub(super) path: String,
    pub(super) action: RecordAction,
}

/// The form every client shows. Obsidian and capture share it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Form {
    /// Nothing is missing: the same arguments without a dry run file it.
    pub(super) ready: bool,
    pub(super) missing: Vec<Missing>,
    pub(super) answer: Option<FormAnswer>,
    pub(super) difference: Option<Difference>,
    pub(super) root: Option<ChosenRoot>,
    /// Why the task's own root cannot be used, while `root` is missing.
    pub(super) root_problem: Option<String>,
    /// Every root the caller can pick.
    pub(super) roots: Vec<OfferedRoot>,
    pub(super) record: FormRecord,
    /// The files the write changes; empty until nothing is missing.
    pub(super) files: Vec<FileChange>,
}

/// A form and the write behind it.
pub(super) struct Filing {
    /// The question as `vault` finds it.
    pub(super) asked: ResolvedTask,
    pub(super) form: Form,
    /// Names the question after the write, which may give it a block ID.
    locator: String,
    /// Empty when something is missing or nothing changes.
    pub(super) staged: Vec<StagedTextFile>,
    pub(super) deps: ReadDependencies,
}

/// Keep the projection and its line map with the plan that used them.
/// Each retry reads a fresh inventory, queue and album.
pub(super) struct Attempt {
    pub(super) vault: QuestionVault,
    pub(super) filing: Filing,
    skipped: Option<Queue>,
}

impl Attempt {
    pub(super) fn plan(
        vault: &QuestionVault,
        questions: &mut QuestionLookup,
        input: &FileInput,
        now: NaiveDateTime,
    ) -> Result<Self, AgentsError> {
        // Folding the journals is independent of walking note paths.
        // Finish both before reading the task, within this attempt.
        let root = vault.root();
        let (inventory, queue) =
            if crate::native::worker_threads::available(1) > 1 {
                std::thread::scope(|scope| {
                    let queue = scope.spawn(|| Queue::read(root));
                    let inventory = FilingInventory::discover(root);
                    (inventory, queue.join().expect("queue reader panicked"))
                })
            } else {
                (FilingInventory::discover(root), Queue::read(root))
            };
        let queue = queue.map_err(|error| {
            AgentsError::io(
                "io_error",
                format!("cannot read the note queue: {error}"),
            )
        })?;
        let (vault, asked, skipped) = vault.filing_task(
            questions,
            &input.locator,
            inventory.live(),
            queue,
        )?;
        let filing = plan_resolved(
            &mut None,
            Some(inventory),
            &vault,
            questions,
            input,
            now,
            asked,
        )?;
        Ok(Self {
            vault,
            filing,
            skipped,
        })
    }

    fn finish(
        self,
        action: FileAction,
        questions: &mut QuestionLookup,
        now: NaiveDateTime,
    ) -> Result<Filed, AgentsError> {
        let Self {
            vault,
            mut filing,
            skipped,
        } = self;
        // A changed note can affect where a queued edit lands, or why it
        // is held. Reproject those cases against the committed bytes.
        let question = match skipped.and_then(|queue| {
            filing.after_write(&vault, questions, now, &queue)
        }) {
            Some(question) => question,
            None => {
                let projected = vault.with_queue()?;
                let found = projected
                    .resolve_question_anywhere(questions, &filing.locator)?;
                projected.describe(questions, &found, now.date())
            }
        };
        Ok(Filed {
            action,
            form: filing.form,
            question,
        })
    }
}

impl Filing {
    /// Describe the successful postimage, including any minted ID and the
    /// new record path. Never use projected bytes as the task's postimage.
    fn after_write(
        &mut self,
        vault: &QuestionVault,
        questions: &QuestionLookup,
        now: NaiveDateTime,
        queue: &Queue,
    ) -> Option<Question> {
        let asked = &mut self.asked;
        let target = vault.root().join(&asked.relative);
        // Unchanged filings skip the guarded write. Reuse the plan only
        // while the task is still exactly as we read it.
        if self.staged.is_empty()
            && std::fs::read_to_string(&target).ok()? != asked.contents
        {
            return None;
        }
        let text = self
            .staged
            .iter()
            .find(|file| file.target == target)
            .map_or(&asked.contents, |file| &file.updated_target);
        if !queue.unrelated(&requests::slash_path(&asked.relative), text) {
            return None;
        }
        let index = std::mem::take(&mut asked.note_index).adding(
            self.staged
                .iter()
                .filter(|file| !file.target_existed)
                .filter_map(|file| {
                    file.target
                        .strip_prefix(vault.root())
                        .ok()
                        .map(std::path::Path::to_path_buf)
                }),
        );
        let scan = note_tasks::scan(text, vault.settings());
        let (_, id) = self.locator.rsplit_once("#^")?;
        let BlockIdLookup::Found(task) = scan.by_block_id(id) else {
            return None;
        };
        let lines = text.lines().collect::<Vec<_>>();
        let note = super::vault::QuestionNote {
            index: &index,
            relative: &asked.relative,
            lines: &lines,
            scan: &scan,
        };
        Some(vault.question(questions, &note, task, now.date()))
    }
}

/// What a real run did.
#[derive(Debug)]
pub(super) struct Filed {
    pub(super) action: FileAction,
    pub(super) form: Form,
    pub(super) question: Question,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileAction {
    Filed,
    Updated,
    Unchanged,
}

impl FileAction {
    /// What filing a complete `form` does.
    pub(super) fn of(form: &Form, changes_nothing: bool) -> Self {
        match form.record.action {
            _ if changes_nothing => Self::Unchanged,
            RecordAction::Create => Self::Filed,
            RecordAction::Update => Self::Updated,
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Filed => "filed",
            Self::Updated => "updated",
            Self::Unchanged => "unchanged",
        }
    }
}

/// File the answer and return what happened. `before_write` runs after each
/// plan is made and before anything is checked again; tests edit notes there.
pub(super) fn file_answer(
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    input: &FileInput,
    now: NaiveDateTime,
    mut before_write: impl FnMut(),
) -> Result<Filed, AgentsError> {
    let mut changed = String::new();
    for _ in 0..MAX_ATTEMPTS {
        questions.forget_homes();
        let attempt = Attempt::plan(vault, questions, input, now)?;
        let filing = &attempt.filing;
        refuse_incomplete(filing)?;
        before_write();
        let action = FileAction::of(&filing.form, filing.staged.is_empty());
        if action == FileAction::Unchanged {
            return attempt.finish(action, questions, now);
        }
        match write_staged_files_guarded(&filing.staged, || {
            filing.deps.validate(vault.root())
        }) {
            Ok(()) => return attempt.finish(action, questions, now),
            Err(error)
                if error.typed == Some(CaptureFailureKind::NoteChanged) =>
            {
                changed = error.message;
            }
            Err(error) => {
                return Err(AgentsError::io("io_error", error.message));
            }
        }
    }
    Err(AgentsError::io(
        "stale_note",
        format!(
            "the vault kept changing while Bob was writing ({changed}); \
             nothing was written, run the command again"
        ),
    ))
}

/// Turn what a form still needs into a refusal that says how to give it.
fn refuse_incomplete(filing: &Filing) -> Result<(), AgentsError> {
    let form = &filing.form;
    if form.missing.is_empty() {
        return Ok(());
    }
    if let Some(taken) = &form.record.taken_by {
        return Err(AgentsError::refused(
            "title_taken",
            format!(
                "{taken} already has this question's filename and is not its \
                 record; pass another title with --title"
            ),
        ));
    }
    if let Some(difference) = &form.difference
        && form.missing.contains(&Missing::Answer)
    {
        return Err(AgentsError::refused(
            "answer_differs",
            format!(
                "the task and its record give different answers; pass the \
                 one to keep with --answer\n  task:   {}\n  record: {}",
                difference.task, difference.record
            ),
        ));
    }
    let needs: Vec<String> = form
        .missing
        .iter()
        .map(|missing| match missing {
            Missing::Answer => "an answer (--answer TEXT)".to_owned(),
            Missing::Root => format!(
                "a root (--root ROOT), because {}",
                form.root_problem.as_deref().unwrap_or("the task has none")
            ),
            Missing::Title => "a title with letters or digits for the \
                               filename (--title TEXT)"
                .to_owned(),
        })
        .collect();
    Err(AgentsError::refused(
        "form_incomplete",
        format!("filing this answer still needs {}", needs.join(", and ")),
    ))
}

#[cfg(test)]
thread_local! {
    /// How often this thread planned a filing, for the tests that show a
    /// capture never plans one for nothing.
    pub(crate) static FILINGS_PLANNED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Read everything filing needs and plan the whole write.
pub(super) fn plan_filing(
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    input: &FileInput,
    now: NaiveDateTime,
) -> Result<Filing, AgentsError> {
    plan_filing_in(&mut None, vault, questions, input, now)
}

/// [`plan_filing`] for one of several questions. `album` keeps the opened
/// album for the next one, since opening it reads the whole vault.
pub(super) fn plan_filing_in(
    album: &mut Option<AnswerAlbum>,
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    input: &FileInput,
    now: NaiveDateTime,
) -> Result<Filing, AgentsError> {
    let inventory = album
        .is_none()
        .then(|| FilingInventory::discover(vault.root()));
    let asked = vault.resolve_in(
        questions,
        &input.locator,
        inventory.as_ref().and_then(FilingInventory::live),
    )?;
    plan_resolved(album, inventory, vault, questions, input, now, asked)
}

fn plan_resolved(
    album: &mut Option<AnswerAlbum>,
    inventory: Option<FilingInventory>,
    vault: &QuestionVault,
    questions: &mut QuestionLookup,
    input: &FileInput,
    now: NaiveDateTime,
    asked: ResolvedTask,
) -> Result<Filing, AgentsError> {
    #[cfg(test)]
    FILINGS_PLANNED.with(|planned| planned.set(planned.get() + 1));
    let found = vault.in_its_file(&asked)?;
    vault.agents().check_no_id_queued(&asked, &found)?;
    let held = held_answer(&found)?;
    let block_id = match &found.task.block_id {
        Some(id) => id.clone(),
        None => mint_id(&found, vault.settings(), vault.agents())?,
    };
    let locator =
        format!("{}#^{block_id}", requests::slash_path(&found.relative));
    let task = TaskRef {
        index: &found.note_index,
        residence: &found.relative,
        block_id: &block_id,
    };
    let question = question_text(&vault.title(&found.task));
    let title = title_text(input.title.as_deref(), &question)?;
    let question = Some(question).filter(|text| !text.is_empty());
    let question = question.as_ref().unwrap_or(&title);
    let planner = Planner { vault, now };

    let album = match album {
        Some(album) => album,
        None => album.insert(AnswerAlbum::open(
            vault.root(),
            questions.album(),
            inventory.expect("new album has an inventory"),
        )?),
    };
    let mut catalog = RecordCatalog::new(vault.root());
    let linked = held.as_ref().and_then(|held| {
        questions.read_record(&found.note_index, &found.relative, held)
    });
    let has_link = linked.is_some();
    let place = planner.place(album, &mut catalog, linked, &task, &title)?;
    let record = place.record();
    if let Some(record) = record
        && input.title.is_some()
        && title != record.title
    {
        return Err(AgentsError::refused(
            "title_fixed",
            format!(
                "this answer is already filed as {}, titled \"{}\"; leave \
                 the title out",
                requests::slash_path(&record.path),
                record.title
            ),
        ));
    }

    let minute = task_log_stamp(now);
    let answer = NewAnswer::merge(held.as_ref(), record, input)?;
    let of_task = questions.task_root(
        &found.note_index,
        &found.relative,
        found.task.line_index + 1,
        found
            .contents
            .lines()
            .nth(found.task.line_index)
            .unwrap_or_default(),
    );
    let choice = choose_root(album, input, record, of_task.as_ref().ok())?;
    let missing: Vec<Missing> = [
        answer.missing.then_some(Missing::Answer),
        choice.is_none().then_some(Missing::Root),
        place.path().is_none().then_some(Missing::Title),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut form = Form {
        ready: missing.is_empty(),
        missing,
        answer: answer.form(&minute),
        difference: answer.difference.clone(),
        root: choice.as_ref().map(|choice| choice.root.clone()),
        root_problem: match &choice {
            None => of_task.as_ref().err().cloned(),
            Some(_) => None,
        },
        roots: album.roots(&mut catalog),
        record: FormRecord {
            action: match record {
                Some(_) => RecordAction::Update,
                None => RecordAction::Create,
            },
            title: record.map_or(&title, |record| &record.title).clone(),
            path: place.path().map(requests::slash_path),
            taken_by: match &place {
                Place::Taken(path) => Some(requests::slash_path(path)),
                _ => None,
            },
            markdown: None,
        },
        files: Vec::new(),
    };
    let (true, Some(choice), Some(path)) = (form.ready, &choice, place.path())
    else {
        return Ok(Filing {
            asked,
            form,
            locator,
            staged: Vec::new(),
            deps: ReadDependencies::default(),
        });
    };

    let new_root = (!choice.stored).then_some(&choice.root);
    let fields = record_fields(record, &answer, question, new_root);
    let notes = record_notes(record, &answer, &task, &minute);
    let staged =
        planner.stage(album, &mut catalog, &title, record, &fields, &notes)?;
    let link = match (has_link, &held) {
        // A link that already reaches the record keeps its spelling.
        (true, Some(held)) => held.record_link.clone(),
        _ => None,
    }
    .unwrap_or_else(|| {
        let path = requests::slash_path(path);
        render_record_link(path.strip_suffix(".md").unwrap_or(&path))
    });
    let note = note_with_answer(
        vault,
        &found,
        held.as_ref(),
        &answer,
        &link,
        &block_id,
        &minute,
    )?;

    let StagedRecord {
        markdown,
        files: mut staged,
        mut deps,
        ..
    } = staged;
    if choice.root.source == RootSource::Task
        && let Ok(of_task) = &of_task
    {
        // The project may move while the write is being prepared.
        for note in &of_task.decided_by {
            let head = read_frontmatter_head(&vault.root().join(note));
            deps.insert_frontmatter(note.clone(), head.ok().flatten());
        }
    }
    let target = vault.root().join(&found.relative);
    if staged.iter().any(|file| file.target == target) {
        return Err(AgentsError::refused(
            "task_in_album",
            format!(
                "the question sits in {}, which filing also rewrites; move \
                 the question to another note first",
                requests::slash_path(&found.relative)
            ),
        ));
    }
    if note == found.contents {
        deps.insert(found.relative.clone(), Some(note));
    } else {
        staged.push(StagedTextFile {
            target,
            target_existed: true,
            original_target: found.contents.clone(),
            updated_target: note,
        });
    }
    form.record.markdown = Some(markdown);
    form.files = staged
        .iter()
        .map(|file| FileChange {
            path: requests::slash_path(
                file.target
                    .strip_prefix(vault.root())
                    .unwrap_or(&file.target),
            ),
            action: match file.target_existed {
                true => RecordAction::Update,
                false => RecordAction::Create,
            },
        })
        .collect();
    Ok(Filing {
        asked,
        form,
        locator,
        staged,
        deps,
    })
}

/// The question's one answer. Filing works on a Done question too, because
/// that is how a close without a record is repaired.
fn held_answer(found: &ResolvedTask) -> Result<Option<Answer>, AgentsError> {
    let residence = requests::slash_path(&found.relative);
    if found.lane() == Lane::Cancelled {
        return Err(AgentsError::refused(
            "task_closed",
            format!(
                "the question at {residence} line {} is cancelled, and a \
                 cancelled question files nothing; reopen it first",
                found.task.line_index + 1
            ),
        ));
    }
    let lines: Vec<&str> = found.contents.lines().collect();
    match read_answer(&lines, &found.scan, found.task.line_index) {
        TaskAnswer::None => Ok(None),
        TaskAnswer::One(held) => Ok(Some(held)),
        TaskAnswer::Duplicate(rows) => Err(duplicate_answer(&residence, &rows)),
    }
}

/// The question as plain text: no tags, links, or escapes.
fn question_text(title: &str) -> String {
    let words: Vec<String> = reduce_links(title)
        .split_whitespace()
        .map(|word| match word.strip_prefix('#') {
            Some(tag) if tag.starts_with(char::is_alphabetic) => tag.to_owned(),
            _ => word.to_owned(),
        })
        .collect();
    readable_text(&words.join(" "))
}

fn title_text(
    given: Option<&str>,
    question: &str,
) -> Result<String, AgentsError> {
    let Some(title) = given.map(str::trim) else {
        return Ok(question.to_owned());
    };
    if title.is_empty() || title.contains(char::is_control) {
        return Err(AgentsError::refused(
            "invalid_title",
            "--title must be one line of text".to_owned(),
        ));
    }
    Ok(title.to_owned())
}

/// The root a filing stores.
struct RootChoice {
    root: ChosenRoot,
    /// The record has it already, however its link is spelled.
    stored: bool,
}

/// The root the caller names, or else the one the record has, or else the
/// task's. Filing again never moves a record by itself. `None` means that
/// the caller has to name one.
fn choose_root(
    album: &AnswerAlbum,
    input: &FileInput,
    record: Option<&FiledRecord>,
    of_task: Option<&TaskRoot>,
) -> Result<Option<RootChoice>, AgentsError> {
    let stored = record
        .and_then(|record| record.root.as_deref())
        .and_then(|link| album.stored_root(link));
    if let Some(name) = &input.root {
        // A client can send back the root it was shown. That is no edit,
        // even when the project has moved under another one since.
        if let Some(stored) = stored
            && album
                .stored_root(name)
                .is_some_and(|named| named.note == stored.note)
        {
            return Ok(Some(RootChoice {
                root: ChosenRoot {
                    source: RootSource::Input,
                    ..stored
                },
                stored: true,
            }));
        }
        return Ok(Some(RootChoice {
            root: album.named_root(name)?,
            stored: false,
        }));
    }
    Ok(match (stored, of_task) {
        (Some(root), _) => Some(RootChoice { root, stored: true }),
        (None, Some(root)) => Some(RootChoice {
            root: album.task_root(&root.path),
            stored: false,
        }),
        (None, None) => None,
    })
}

#[cfg(test)]
mod tests;
