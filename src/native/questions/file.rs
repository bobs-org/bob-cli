//! Filing an answer: `bob questions file`. The rules are
//! `docs/questions.md` §Filing an answer.
//!
//! [`plan_filing`] reads the vault and returns the form plus every file the
//! write would change; it never writes. [`file_answer`] commits a complete
//! plan in one guarded write, so a failure at any file leaves all of them as
//! they were. The caller holds the vault lock.

use std::path::Path;

use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;

use super::{
    album::{AnswerAlbum, ChosenTopic, NewTopic, Topic},
    answer::duplicate_answer,
    lookup::QuestionLookup,
    vault::QuestionVault,
};
use crate::native::{
    agents::{
        bind::mint_id,
        requests::{self, Lane, ResolvedTask},
        store::AgentsError,
    },
    capture::{write_staged_files_guarded, CaptureFailureKind, StagedTextFile},
    host_catalog::ReadDependencies,
    projects::catalog::reduce_links,
    records::{
        catalog::RecordCatalog, stage::StagedRecord, stem::normalize_stem,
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
    /// A topic's key or label, or the label of a new one.
    pub(super) topic: Option<String>,
    /// The new topic's sentence.
    pub(super) topic_description: Option<String>,
    pub(super) title: Option<String>,
    /// The digest of the answer the caller read, or `none`.
    pub(super) expect: Option<String>,
}

/// One thing a real run still needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Missing {
    Answer,
    Topic,
    TopicDescription,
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
    pub(super) topic: Option<ChosenTopic>,
    pub(super) topics: Vec<Topic>,
    pub(super) new_topic: NewTopic,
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

impl Filing {
    fn into_filed(self, action: FileAction) -> Filed {
        Filed {
            action,
            form: self.form,
            locator: self.locator,
        }
    }
}

/// What a real run did.
#[derive(Debug)]
pub(super) struct Filed {
    pub(super) action: FileAction,
    pub(super) form: Form,
    pub(super) locator: String,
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
        let vault = &vault.with_queue()?;
        let filing = plan_filing(vault, questions, input, now)?;
        refuse_incomplete(&filing, input)?;
        before_write();
        let action = FileAction::of(&filing.form, filing.staged.is_empty());
        if action == FileAction::Unchanged {
            return Ok(filing.into_filed(action));
        }
        match write_staged_files_guarded(&filing.staged, || {
            filing.deps.validate(vault.root())
        }) {
            Ok(()) => return Ok(filing.into_filed(action)),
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
fn refuse_incomplete(
    filing: &Filing,
    input: &FileInput,
) -> Result<(), AgentsError> {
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
    let topics = topic_keys(&form.topics);
    let needs: Vec<String> = form
        .missing
        .iter()
        .map(|missing| match missing {
            Missing::Answer => "an answer (--answer TEXT)".to_owned(),
            Missing::Topic => format!("a topic (--topic: {topics})"),
            Missing::TopicDescription => format!(
                "a sentence for the new topic `{}` (--topic-description \
                 TEXT), or an existing topic ({topics})",
                input.topic.as_deref().unwrap_or_default().trim()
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
    #[cfg(test)]
    FILINGS_PLANNED.with(|planned| planned.set(planned.get() + 1));
    let asked = vault.resolve_question_anywhere(questions, &input.locator)?;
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

    let album = AnswerAlbum::open(vault.root(), questions.album())?;
    let mut catalog = RecordCatalog::new(vault.root());
    let linked = held.as_ref().and_then(|held| {
        questions.record_path(&found.note_index, &found.relative, held)
    });
    let place = planner.place(
        &album,
        &mut catalog,
        linked.as_deref(),
        &task,
        &title,
    )?;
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
    let home = questions.nearest_area(&found.relative);
    let new_topic = album.new_topic(&found.relative, home.as_deref());
    let topics = album.topics(
        &mut catalog,
        home.as_deref(),
        record.and_then(|record| record.topic.as_deref()),
    );
    let choice = choose_topic(
        vault.root(),
        &album,
        input,
        record.and_then(|record| record.topic.as_deref()),
        &new_topic,
        &topics,
        now.date(),
    )?;
    let missing: Vec<Missing> = [
        answer.missing.then_some(Missing::Answer),
        choice.missing,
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
        topic: choice.topic,
        topics,
        new_topic,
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
    let (true, Some(topic), Some(path)) =
        (form.ready, &form.topic, place.path())
    else {
        return Ok(Filing {
            asked,
            form,
            locator,
            staged: Vec::new(),
            deps: ReadDependencies::default(),
        });
    };

    let fields = record_fields(record, &answer, question, topic, &form);
    let notes = record_notes(record, &answer, &task, &minute);
    let staged = planner.stage(
        choice.album.as_ref().unwrap_or(&album),
        &mut catalog,
        &title,
        record,
        &fields,
        &notes,
    )?;
    let link = match (&linked, &held) {
        // A link that already reaches the record keeps its spelling.
        (Some(_), Some(held)) => held.record_link.clone(),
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

/// The topic a filing uses, or what is missing to know it.
#[derive(Default)]
struct TopicChoice {
    topic: Option<ChosenTopic>,
    /// The album with the new topic in it, when this filing creates one.
    album: Option<AnswerAlbum>,
    missing: Option<Missing>,
}

/// `current` is the topic the record already has. It stays when the caller
/// names none. A topic that exists is used as it is, so repeating the call
/// that created it changes nothing.
fn choose_topic(
    root: &Path,
    album: &AnswerAlbum,
    input: &FileInput,
    current: Option<&str>,
    new_topic: &NewTopic,
    topics: &[Topic],
    today: NaiveDate,
) -> Result<TopicChoice, AgentsError> {
    let missing = |missing| {
        Ok(TopicChoice {
            missing: Some(missing),
            ..TopicChoice::default()
        })
    };
    let given = input.topic.as_deref().map(str::trim);
    let Some(name) = given.or(current) else {
        return missing(Missing::Topic);
    };
    if let Some(topic) = album.find_topic(name) {
        return Ok(TopicChoice {
            topic: Some(topic),
            ..TopicChoice::default()
        });
    }
    let Some(label) = given else {
        // The album no longer has the record's topic.
        return missing(Missing::Topic);
    };
    if normalize_stem(label).is_none() {
        return Err(AgentsError::refused(
            "invalid_topic",
            "a topic's name needs letters or digits".to_owned(),
        ));
    }
    let Some(area) = &new_topic.area else {
        let reason = new_topic.reason.as_deref().unwrap_or_default();
        return Err(AgentsError::refused(
            "no_new_topic",
            format!(
                "there is no topic `{label}`, and this question cannot \
                 create one: {reason}; use an existing topic ({}), or move \
                 the question to another note first",
                topic_keys(topics)
            ),
        ));
    };
    let sentence = input.topic_description.as_deref().map(str::trim);
    let Some(sentence) = sentence.filter(|text| !text.is_empty()) else {
        return missing(Missing::TopicDescription);
    };
    let (album, topic) =
        album.with_topic(root, label, sentence, area, today)?;
    Ok(TopicChoice {
        topic: Some(topic),
        album: Some(album),
        missing: None,
    })
}

pub(super) fn topic_keys(topics: &[Topic]) -> String {
    if topics.is_empty() {
        return "the album has none yet".to_owned();
    }
    let keys: Vec<&str> =
        topics.iter().map(|topic| topic.key.as_str()).collect();
    format!("one of {}", keys.join(", "))
}

#[cfg(test)]
mod tests;
