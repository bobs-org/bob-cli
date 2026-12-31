//! The album that keeps answers, and the roots a question can be filed
//! under. The rules are `docs/questions.md` §The root.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;
use serde::Serialize;

use crate::native::{
    agents::{requests::slash_path, store::AgentsError},
    albums::{registry::AlbumRegistry, AlbumIssueSeverity},
    day_timezone,
    notebooks::snapshot::FilingInventory,
    records::{
        area::{AreaLookup, PlanVault},
        catalog::RecordCatalog,
        context::{RecordContext, RecordKindResolution, ResolvedRecordKind},
        root::{RootNote, RootRow, ROOT_FIELD},
        stage::RecordStage,
        FieldKind, IndexedFieldValue, IndexedRecord, RecordType,
    },
};

pub(super) const ROOT: &str = ROOT_FIELD;
pub(super) const ASK: &str = "ask";
pub(super) const ANSWER: &str = "answer";

/// What answers were filed by before they had a root.
const TOPIC: &str = "topic";

/// The vault as filing sees it: the album, its schema, and every root.
pub(super) struct AnswerAlbum {
    /// Loaded once, for the album's schema and for its roots.
    areas: AreaLookup,
    stem: String,
    context: RecordContext,
    kind: ResolvedRecordKind,
}

/// One root the form offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct OfferedRoot {
    #[serde(flatten)]
    pub(super) row: RootRow,
    /// How many records are filed under it.
    pub(super) records: usize,
}

/// Where a filing's root came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RootSource {
    /// The caller named it.
    Input,
    /// The record already has it.
    Record,
    /// It is the task's root parent.
    Task,
}

/// The root a filing uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ChosenRoot {
    /// The link a record stores, such as `[[dev]]`.
    pub(super) link: String,
    /// Vault-relative path of the note.
    pub(super) note: String,
    pub(super) title: String,
    pub(super) source: RootSource,
}

impl ChosenRoot {
    fn new(root: RootNote, source: RootSource) -> Self {
        Self {
            note: slash_path(&root.path),
            link: root.link,
            title: root.title,
            source,
        }
    }
}

/// The refusal of an album that cannot hold an answer.
pub(super) const ALBUM_INVALID: &str = "question_album_invalid";

pub(super) fn album_invalid(stem: &str, problem: &str) -> AgentsError {
    AgentsError::refused(
        ALBUM_INVALID,
        format!("answers cannot be filed in {stem}.md: {problem}"),
    )
}

impl AnswerAlbum {
    /// Read `questions.album`, and refuse when it cannot hold an answer.
    pub(super) fn open(
        root: &Path,
        stem: &str,
        inventory: FilingInventory,
    ) -> Result<Self, AgentsError> {
        let snapshot = inventory.load(root);
        if let Some(error) = snapshot.io_errors.first() {
            return Err(AgentsError::io(
                "io_error",
                format!("the vault could not be read completely: {error}"),
            ));
        }
        let context = RecordContext::from_registry(
            AlbumRegistry::from_snapshot(root, &snapshot),
        );
        let kind = match context.lookup_stem(stem) {
            RecordKindResolution::Valid { kind, .. }
                if kind
                    .album
                    .as_ref()
                    .is_some_and(|album| album.stem == stem) =>
            {
                kind
            }
            RecordKindResolution::Invalid { findings, .. } => {
                let problem = findings
                    .iter()
                    .find(|finding| {
                        finding.severity == AlbumIssueSeverity::Error
                    })
                    .map_or("its schema is broken", |finding| &finding.message);
                return Err(album_invalid(stem, problem));
            }
            _ => {
                return Err(album_invalid(
                    stem,
                    "there is no album with that name; fix questions.album \
                     in Bob's config or create the album",
                ));
            }
        };
        check_fields(kind.record_type(), stem)?;
        Ok(Self {
            areas: AreaLookup::of(snapshot),
            stem: stem.to_owned(),
            context,
            kind,
        })
    }

    pub(super) fn stem(&self) -> &str {
        &self.stem
    }

    /// Plan records in this album.
    pub(super) fn stage<'a>(
        &'a self,
        root: &'a Path,
        now: NaiveDateTime,
    ) -> Result<RecordStage<'a>, AgentsError> {
        let timezone = day_timezone().map_err(|error| {
            AgentsError::refused("config_invalid", error.to_string())
        })?;
        Ok(RecordStage {
            vault: PlanVault::holding(root, &self.areas),
            context: &self.context,
            kind: &self.kind,
            now,
            timezone,
        })
    }

    fn record_type(&self) -> &RecordType {
        self.kind.record_type()
    }

    /// Every open root, in root order.
    pub(super) fn roots(
        &self,
        catalog: &mut RecordCatalog,
    ) -> Vec<OfferedRoot> {
        let outline = self.areas.as_context().roots();
        let mut records = vec![0; outline.nodes().len()];
        for note in catalog.folder(&self.record_type().dir).notes() {
            let position =
                scalar(note, ROOT).and_then(|link| outline.position(link));
            if let Some(position) = position {
                records[position] += 1;
            }
        }
        outline
            .nodes()
            .iter()
            .zip(records)
            .filter(|(node, _)| node.open)
            .map(|(node, records)| OfferedRoot {
                row: node.row(),
                records,
            })
            .collect()
    }

    /// The root the caller typed.
    pub(super) fn named_root(
        &self,
        name: &str,
    ) -> Result<ChosenRoot, AgentsError> {
        let field = self
            .record_type()
            .field(ROOT)
            .expect("`check_fields` found the root field");
        self.areas
            .find_root(field, name)
            .map(|root| ChosenRoot::new(root, RootSource::Input))
            .map_err(|refusal| {
                AgentsError::refused(
                    refusal.diagnostic_code(),
                    refusal.message.clone(),
                )
            })
    }

    /// The root in a record's `link`, or `None` when its note is gone.
    pub(super) fn stored_root(&self, link: &str) -> Option<ChosenRoot> {
        let root = self.areas.stored_root(link)?;
        Some(ChosenRoot::new(root, RootSource::Record))
    }

    /// The task's root parent, whose note is at `path`.
    pub(super) fn task_root(&self, path: &Path) -> ChosenRoot {
        ChosenRoot::new(self.areas.root_note(path), RootSource::Task)
    }
}

/// The fields every answer uses, each of the kind Bob writes.
fn check_fields(
    record_type: &RecordType,
    stem: &str,
) -> Result<(), AgentsError> {
    if record_type.field(ROOT).is_none() && record_type.field(TOPIC).is_some() {
        return Err(album_invalid(
            stem,
            "it still files answers by `topic`, and it has not been switched \
             to `root` yet; until then a question stays open and keeps its \
             answer",
        ));
    }
    for (key, wanted) in [
        (ROOT, "an area or root project (`values: root`)"),
        (ASK, "text"),
        (ANSWER, "text"),
    ] {
        let is_right = |kind: &FieldKind| match key {
            ROOT => matches!(kind, FieldKind::Root),
            _ => matches!(kind, FieldKind::Text),
        };
        let problem = match record_type.field(key) {
            None => format!("its schema has no `{key}` field"),
            Some(field) if field.list || !is_right(&field.kind) => {
                format!("its `{key}` field must hold one value: {wanted}")
            }
            Some(_) => continue,
        };
        // `bob albums update` adds no root field: a root album has one from
        // the start.
        let fix = match key {
            ROOT => "set it by hand in the album's frontmatter".to_owned(),
            _ => format!("`bob albums update {stem}` can change it"),
        };
        return Err(album_invalid(stem, &format!("{problem}; {fix}")));
    }
    Ok(())
}

fn scalar<'a>(note: &'a IndexedRecord, key: &str) -> Option<&'a str> {
    note.fields
        .iter()
        .find(|field| field.key == key)
        .and_then(|field| match &field.value {
            IndexedFieldValue::Scalar(value) => Some(value.as_str()),
            _ => None,
        })
}

/// What a record in the album says now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FiledRecord {
    /// Vault-relative path.
    pub(super) path: PathBuf,
    pub(super) title: String,
    /// The link in its `root` field.
    pub(super) root: Option<String>,
    pub(super) has_ask: bool,
    pub(super) answer: Option<String>,
    pub(super) contents: String,
}

impl AnswerAlbum {
    /// A valid forward link wins. Otherwise search the album in its
    /// existing order, reading each body once and parsing a backlink only
    /// if it could mention this ID.
    pub(super) fn find_record(
        &self,
        root: &Path,
        catalog: &mut RecordCatalog,
        linked: Option<(PathBuf, String)>,
        answers: impl Fn(&Path, &str) -> bool,
    ) -> Result<Option<FiledRecord>, AgentsError> {
        let notes = catalog.folder(&self.record_type().dir).notes();
        if let Some((path, contents)) = linked {
            let note = notes.iter().find(|note| note.relative_path == path);
            return Ok(Some(FiledRecord::new(&path, contents, note)));
        }
        for note in notes {
            let path = &note.relative_path;
            let contents =
                fs::read_to_string(root.join(path)).map_err(|error| {
                    AgentsError::io(
                        "io_error",
                        format!("read {}: {error}", slash_path(path)),
                    )
                })?;
            if answers(path, &contents) {
                return Ok(Some(FiledRecord::new(path, contents, Some(note))));
            }
        }
        Ok(None)
    }
}

impl FiledRecord {
    fn new(
        path: &Path,
        contents: String,
        note: Option<&IndexedRecord>,
    ) -> Self {
        let text = |key: &str| {
            note.and_then(|note| scalar(note, key))
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        Self {
            path: path.to_path_buf(),
            title: note.and_then(|note| note.title.clone()).unwrap_or(stem),
            root: text(ROOT),
            has_ask: text(ASK).is_some(),
            answer: text(ANSWER),
            contents,
        }
    }
}
