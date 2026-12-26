//! The record a filing writes: which note it is, its fields, and its notes.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;

use super::{
    super::{
        album::{
            album_invalid, AnswerAlbum, ChosenRoot, FiledRecord, ANSWER, ASK,
            ROOT,
        },
        answers_block::{
            detail_bullets, Lead, RecordDetail, RecordText, ANSWERS,
        },
        vault::QuestionVault,
    },
    merge::NewAnswer,
};
use crate::native::{
    agents::{requests, store::AgentsError},
    capture::list_item_body,
    note_stamp::strip_note_stamp,
    notebooks::scan::link_destination,
    records::{
        catalog::RecordCatalog,
        stage::{RecordSnapshot, StageError, StagedRecord},
        FieldInputState, RecordFieldInput, RecordNoteInput,
    },
    task_answer::content::readable_text,
    vault_links::NoteIndex,
};

/// The question's task as its record names it.
pub(super) struct TaskRef<'a> {
    pub(super) index: &'a NoteIndex,
    pub(super) residence: &'a Path,
    pub(super) block_id: &'a str,
}

impl TaskRef<'_> {
    fn link(&self) -> String {
        let note = link_destination(self.index, self.residence);
        format!("[[{note}#^{}]]", self.block_id)
    }

    /// Whether `link`, the text between its brackets in the note at `from`,
    /// leads to this task.
    fn is_target(&self, from: &Path, link: &str) -> bool {
        let target = link.split('|').next().unwrap_or(link);
        target.split_once("#^").is_some_and(|(note, id)| {
            id.trim() == self.block_id
                && self
                    .index
                    .resolve_detailed(Some(from), note.trim())
                    .path()
                    .is_some_and(|path| path == self.residence)
        })
    }

    /// Whether `record` says that it answers this task.
    fn is_answered_by(&self, record: &FiledRecord) -> bool {
        RecordText::parse(&record.contents)
            .links()
            .any(|(line, link)| {
                line.contains(ANSWERS) && self.is_target(&record.path, link)
            })
    }
}

/// Where the record goes.
pub(super) enum Place {
    /// The record this question already has.
    Existing(FiledRecord),
    New(PathBuf),
    /// An unrelated note has the filename.
    Taken(PathBuf),
    /// The title has no letters or digits to make a filename from.
    NoFilename,
}

impl Place {
    pub(super) fn record(&self) -> Option<&FiledRecord> {
        match self {
            Self::Existing(record) => Some(record),
            _ => None,
        }
    }

    pub(super) fn path(&self) -> Option<&Path> {
        match self {
            Self::Existing(record) => Some(&record.path),
            Self::New(path) => Some(path),
            Self::Taken(_) | Self::NoFilename => None,
        }
    }
}

pub(super) struct Planner<'a> {
    pub(super) vault: &'a QuestionVault,
    pub(super) now: NaiveDateTime,
}

impl Planner<'_> {
    /// Find the question's record: the one its answer links to, or else one
    /// in the album that says it answers this very task, which finds it
    /// again after its link was lost or it was renamed. A matching title
    /// alone never counts.
    pub(super) fn place(
        &self,
        album: &AnswerAlbum,
        catalog: &mut RecordCatalog,
        linked: Option<&Path>,
        task: &TaskRef<'_>,
        title: &str,
    ) -> Result<Place, AgentsError> {
        let root = self.vault.root();
        if let Some(path) = linked {
            return album.record(root, catalog, path).map(Place::Existing);
        }
        for path in album.record_paths(catalog) {
            let record = album.record(root, catalog, &path)?;
            if task.is_answered_by(&record) {
                return Ok(Place::Existing(record));
            }
        }
        let stage = album.stage(root, self.now)?;
        match stage.plan_new(catalog, title, &[], &[]) {
            Ok(plan) => Ok(Place::New(plan.path)),
            Err(StageError::Taken(path)) => Ok(Place::Taken(path)),
            Err(StageError::NeedsTitle) => Ok(Place::NoFilename),
            Err(error) => Err(stage_refused(album, error)),
        }
    }

    /// Plan the write of `record`, or of a new one titled `title`.
    pub(super) fn stage(
        &self,
        album: &AnswerAlbum,
        catalog: &mut RecordCatalog,
        title: &str,
        record: Option<&FiledRecord>,
        fields: &[RecordFieldInput],
        notes: &NoteChanges,
    ) -> Result<StagedRecord, AgentsError> {
        let stage = album.stage(self.vault.root(), self.now)?;
        match record {
            Some(record) => {
                let read = RecordSnapshot {
                    path: &record.path,
                    original: &record.contents,
                    revised: notes
                        .revised
                        .as_deref()
                        .unwrap_or(&record.contents),
                };
                stage.stage_update(catalog, read, fields, &notes.appended)
            }
            None => stage
                .plan_new(catalog, title, fields, &notes.appended)
                .and_then(|plan| stage.stage_new(catalog, &plan)),
        }
        .map_err(|error| stage_refused(album, error))
    }
}

fn stage_refused(album: &AnswerAlbum, error: StageError) -> AgentsError {
    match error {
        StageError::Unreadable(message) => AgentsError::io("io_error", message),
        StageError::Invalid(message) => album_invalid(album.stem(), &message),
        StageError::Taken(path) => album_invalid(
            album.stem(),
            &format!("{} already exists", requests::slash_path(&path)),
        ),
        StageError::NeedsTitle => {
            album_invalid(album.stem(), "the title makes no filename")
        }
    }
}

/// The fields this filing sets. What the record already says stays, except
/// its answer and a `new_root`.
pub(super) fn record_fields(
    record: Option<&FiledRecord>,
    answer: &NewAnswer,
    question: &str,
    new_root: Option<&ChosenRoot>,
) -> Vec<RecordFieldInput> {
    let field = |key: &str, value: &str| RecordFieldInput {
        key: key.to_owned(),
        state: FieldInputState::SuppliedLiteralValues(vec![value.to_owned()]),
        source_range: None,
    };
    let mut fields = Vec::new();
    if let Some(root) = new_root {
        fields.push(field(ROOT, &root.link));
    }
    if !record.is_some_and(|record| record.has_ask) {
        fields.push(field(ASK, question));
    }
    fields.push(field(ANSWER, &readable_text(&answer.text)));
    fields
}

/// What a filing changes under a record's `## Notes`.
#[derive(Default)]
pub(super) struct NoteChanges {
    /// The record with new rows beneath its Answers bullet.
    revised: Option<String>,
    /// First-level bullets that go below the others.
    appended: Vec<RecordNoteInput>,
}

/// Add the details the record does not have yet beneath its link back to
/// the task, and that link when the record has none.
pub(super) fn record_notes(
    record: Option<&FiledRecord>,
    answer: &NewAnswer,
    task: &TaskRef<'_>,
    minute: &str,
) -> NoteChanges {
    let details = new_details(record, answer, minute);
    if let Some(record) = record {
        let text = RecordText::parse(&record.contents);
        let is_task = |link: &str| task.is_target(&record.path, link);
        if let Some(bullet) = text.answers(is_task) {
            return NoteChanges {
                revised: (!details.is_empty())
                    .then(|| text.with_details(&bullet, &details)),
                ..NoteChanges::default()
            };
        }
        if text.links().any(|(_, link)| is_task(link)) {
            // Bryan wrote the link into a note of his own, which gets no
            // details from Bob.
            return NoteChanges {
                appended: details
                    .iter()
                    .map(|detail| RecordNoteInput::bullet(detail.with_lead()))
                    .collect(),
                ..NoteChanges::default()
            };
        }
    }
    // The leads are written here because the album's own stamping would read
    // `2027-01-05: the release` as a date.
    let lead = answer.lead().text(minute);
    let rows = details
        .iter()
        .flat_map(|detail| detail.rows(&lead, "  "))
        .collect();
    let answers =
        RecordNoteInput::bullet(format!("{lead}Answers {}.", task.link()));
    NoteChanges {
        appended: vec![answers.with_nested(rows)],
        ..NoteChanges::default()
    }
}

/// The answer's direct details that no bullet of the record starts with.
fn new_details(
    record: Option<&FiledRecord>,
    answer: &NewAnswer,
    minute: &str,
) -> Vec<RecordDetail> {
    let held: HashSet<&str> = record
        .iter()
        .flat_map(|record| record.contents.lines())
        .filter_map(list_item_body)
        .map(|body| strip_note_stamp(body.trim()))
        .collect();
    let kept_lead = answer.kept_lead.text(minute);
    let added_lead = Lead::default().text(minute);
    let kept = detail_bullets(&answer.kept)
        .into_iter()
        .map(|text| RecordDetail::new(&text, &kept_lead));
    let added = answer
        .added
        .iter()
        .map(|text| RecordDetail::new(text, &added_lead));
    kept.chain(added)
        .filter(|detail| !held.contains(detail.first_line()))
        .collect()
}
