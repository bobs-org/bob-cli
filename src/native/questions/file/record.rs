//! The record a filing writes: which note it is, its fields, and its notes.

use std::{
    collections::HashSet,
    fmt::Write as _,
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;

use super::{
    super::{
        album::{
            album_invalid, AnswerAlbum, ChosenTopic, FiledRecord, ANSWER, AREA,
            ASK, TOPIC,
        },
        vault::QuestionVault,
    },
    merge::NewAnswer,
    Form,
};
use crate::native::{
    agents::{requests, store::AgentsError},
    capture::list_item_body,
    markdown::fence_marker,
    note_stamp::{classify_note_text, strip_note_stamp, NoteLead},
    notebooks::scan::link_destination,
    records::{
        catalog::RecordCatalog,
        stage::{StageError, StagedRecord},
        FieldInputState, RecordFieldInput, RecordNoteInput,
    },
    task_answer::content::{inert_detail_text, readable_text, AnswerDetail},
    vault_links::NoteIndex,
};

/// What a record's link back to its question starts with.
const ANSWERS: &str = "Answers [[";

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

    /// Whether `record` links to this task on a line that `accepts`.
    fn is_linked_from(
        &self,
        record: &FiledRecord,
        accepts: impl Fn(&str) -> bool,
    ) -> bool {
        let is_task = |link: &str| {
            let target = link.split('|').next().unwrap_or(link);
            target.split_once("#^").is_some_and(|(note, id)| {
                id.trim() == self.block_id
                    && self
                        .index
                        .resolve_detailed(Some(&record.path), note.trim())
                        .path()
                        .is_some_and(|path| path == self.residence)
            })
        };
        record
            .contents
            .lines()
            .filter(|line| accepts(line))
            .flat_map(|line| line.split("[[").skip(1))
            .filter_map(|rest| rest.split_once("]]"))
            .any(|(link, _)| is_task(link))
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
            if task.is_linked_from(&record, |line| line.contains(ANSWERS)) {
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
        notes: &[RecordNoteInput],
    ) -> Result<StagedRecord, AgentsError> {
        let stage = album.stage(self.vault.root(), self.now)?;
        match record {
            Some(record) => {
                stage.stage_update(catalog, &record.stem, fields, notes)
            }
            None => stage
                .plan_new(catalog, title, fields, notes)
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
/// its answer and a topic the caller changed.
pub(super) fn record_fields(
    record: Option<&FiledRecord>,
    answer: &NewAnswer,
    question: &str,
    topic: &ChosenTopic,
    form: &Form,
) -> Vec<RecordFieldInput> {
    let field = |key: &str, value: &str| RecordFieldInput {
        key: key.to_owned(),
        state: FieldInputState::SuppliedLiteralValues(vec![value.to_owned()]),
        source_range: None,
    };
    let mut fields = Vec::new();
    if record.and_then(|record| record.topic.as_ref()) != Some(&topic.key) {
        fields.push(field(TOPIC, &topic.key));
        // The topic's own rule sets the area. An answer under a topic
        // without one goes to the question's area.
        if topic.area.is_none()
            && record.is_none()
            && let Some(area) = &form.new_topic.area
        {
            fields.push(field(AREA, &area.link));
        }
    }
    if !record.is_some_and(|record| record.has_ask) {
        fields.push(field(ASK, question));
    }
    fields.push(field(ANSWER, &readable_text(&answer.text)));
    fields
}

/// The bullets the record does not have yet: the link back to the task, then
/// one per detail, each with its own time and author.
pub(super) fn record_notes(
    record: Option<&FiledRecord>,
    answer: &NewAnswer,
    task: &TaskRef<'_>,
    minute: &str,
) -> Vec<RecordNoteInput> {
    let mut notes = Vec::new();
    if !record.is_some_and(|record| task.is_linked_from(record, |_| true)) {
        notes.push(format!("*{minute}* — Answers {}.", task.link()));
    }
    let held: HashSet<&str> = record
        .iter()
        .flat_map(|record| record.contents.lines())
        .filter_map(list_item_body)
        .map(|body| strip_note_stamp(body.trim()))
        .collect();
    let kept = detail_bullets(&answer.kept)
        .into_iter()
        .map(|bullet| (bullet, answer.kept_lead.text(minute)));
    let added = answer
        .added
        .iter()
        .map(|text| (text.clone(), format!("*{minute}* — ")));
    for (text, lead) in kept.chain(added) {
        let first = text.lines().next().unwrap_or_default();
        if held.contains(strip_note_stamp(first.trim())) {
            continue;
        }
        // The lead is written here because the album's own stamping would
        // read `2027-01-05: the release` as a date.
        notes.push(match classify_note_text(first) {
            Some(NoteLead::Canonical { .. }) => text,
            _ => format!("{lead}{text}"),
        });
    }
    notes.into_iter().map(RecordNoteInput::bullet).collect()
}

/// One record bullet per direct detail, with the rows beneath it. Lines
/// after the first are indented to sit below `- `.
fn detail_bullets(details: &[AnswerDetail]) -> Vec<String> {
    let mut bullets: Vec<String> = Vec::new();
    for detail in details {
        let depth = match bullets.is_empty() {
            true => 1,
            false => detail.depth,
        };
        // Where the text of the row above starts.
        let indent = "  ".repeat(depth - 1);
        let mut lines = detail.text.lines();
        let first = lines.next().unwrap_or_default();
        let mut row = String::new();
        if fence_marker(first).is_some() {
            // The closing line shows how far the block was indented.
            let shift = detail.text.lines().last().map_or(0, indent_len);
            let indent = match depth {
                1 => {
                    // A fence cannot follow the lead on one line.
                    row.push_str("Code:\n");
                    "  "
                }
                _ => &indent,
            };
            let _ = write!(row, "{indent}{first}");
            for line in lines {
                let line = &line[indent_len(line).min(shift)..];
                let _ = match line.is_empty() {
                    true => write!(row, "\n"),
                    false => write!(row, "\n{indent}{line}"),
                };
            }
        } else {
            // A hand-typed row can still hold a live tag or block ID.
            let body = strip_note_stamp(first);
            if depth > 1 {
                let _ = write!(row, "{indent}- ");
            }
            row.push_str(&first[..first.len() - body.len()]);
            row.push_str(&inert_detail_text(body).unwrap_or_default());
            for line in lines {
                let _ = write!(row, "\n{indent}  {}", line.trim_start());
            }
        }
        match bullets.last_mut() {
            Some(bullet) if depth > 1 => {
                let _ = write!(bullet, "\n{row}");
            }
            _ => bullets.push(row),
        }
    }
    bullets
}

fn indent_len(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}
