//! The album that keeps answers, and the topics a question can be filed
//! under. The rules are `docs/questions.md` §Topics.

use std::{
    cmp::Reverse,
    fs,
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;
use serde_json::json;

use crate::native::{
    agents::{requests::slash_path, store::AgentsError},
    albums::{
        registry::AlbumRegistry,
        update::{
            plan::{plan_single_op, UpdatePlanError},
            protocol::Op,
        },
        AlbumIssueSeverity,
    },
    areas::{graph::build_area_graph, AreaGraph},
    day_timezone,
    host_catalog::FileEdit,
    notebooks::snapshot::VaultSnapshot,
    records::{
        area::resolve_live_area_path_in,
        catalog::RecordCatalog,
        context::{RecordContext, RecordKindResolution, ResolvedRecordKind},
        stage::RecordStage,
        stem::normalize_stem,
        FolderIndex, IndexedFieldValue, IndexedRecord, RecordChoice,
        RecordScalar, RecordType, RecordValue,
    },
    task_complete::successors::is_inbox_note,
    vault_links::NoteIndex,
};

pub(super) const TOPIC: &str = "topic";
pub(super) const AREA: &str = "area";
pub(super) const ASK: &str = "ask";
pub(super) const ANSWER: &str = "answer";

/// The vault as filing sees it: the album, its schema, and every area.
pub(super) struct AnswerAlbum {
    snapshot: VaultSnapshot,
    /// Every note of `snapshot`, for resolving links.
    index: NoteIndex,
    graph: AreaGraph,
    stem: String,
    context: RecordContext,
    kind: ResolvedRecordKind,
    /// The edit that adds a new topic, when this album has one planned.
    edit: Option<FileEdit>,
}

/// A life area a topic files under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct TopicArea {
    /// The link a record stores, such as `[[dev]]`.
    pub(super) link: String,
    /// Vault-relative path of the area note.
    pub(super) note: String,
    pub(super) title: String,
}

/// One topic the form offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Topic {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) description: Option<String>,
    /// The area the topic's own rule sets.
    pub(super) area: Option<TopicArea>,
    /// The topic belongs to the area the question's task lives in.
    pub(super) own_area: bool,
    /// How many records are filed under it.
    pub(super) records: usize,
    /// The day the newest of them was created.
    pub(super) last_used: Option<NaiveDate>,
    /// The form starts on this topic. At most one topic is the default.
    pub(super) default: bool,
}

/// Whether this question may create a topic, and where it would go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct NewTopic {
    pub(super) allowed: bool,
    pub(super) area: Option<TopicArea>,
    /// Why no topic can be created here; null when one can.
    pub(super) reason: Option<String>,
}

/// The topic a filing uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ChosenTopic {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) description: Option<String>,
    pub(super) area: Option<TopicArea>,
    /// This filing creates the topic.
    pub(super) new: bool,
}

pub(super) fn album_invalid(stem: &str, problem: &str) -> AgentsError {
    AgentsError::refused(
        "question_album_invalid",
        format!("answers cannot be filed in {stem}.md: {problem}"),
    )
}

impl AnswerAlbum {
    /// Read `questions.album`, and refuse when it cannot hold an answer.
    pub(super) fn open(root: &Path, stem: &str) -> Result<Self, AgentsError> {
        let snapshot = VaultSnapshot::load(root);
        if let Some(error) = snapshot.io_errors.first() {
            return Err(AgentsError::io(
                "io_error",
                format!("the vault could not be read completely: {error}"),
            ));
        }
        let graph = build_area_graph(&snapshot);
        let album = Self::from_snapshot(root, snapshot, graph, stem)?;
        album.check_fields()?;
        Ok(album)
    }

    fn from_snapshot(
        root: &Path,
        snapshot: VaultSnapshot,
        graph: AreaGraph,
        stem: &str,
    ) -> Result<Self, AgentsError> {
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
        Ok(Self {
            index: snapshot.index(),
            snapshot,
            graph,
            stem: stem.to_owned(),
            context,
            kind,
            edit: None,
        })
    }

    pub(super) fn stem(&self) -> &str {
        &self.stem
    }

    /// Plan records as they are after this album's own edit.
    pub(super) fn stage<'a>(
        &'a self,
        root: &'a Path,
        now: NaiveDateTime,
    ) -> Result<RecordStage<'a>, AgentsError> {
        let timezone = day_timezone().map_err(|error| {
            AgentsError::refused("config_invalid", error.to_string())
        })?;
        Ok(RecordStage {
            vault: root,
            context: &self.context,
            kind: &self.kind,
            album_edit: self.edit.as_ref(),
            now,
            timezone,
        })
    }

    fn record_type(&self) -> &RecordType {
        self.kind.record_type()
    }

    /// The four fields every answer uses, each of the kind Bob writes.
    fn check_fields(&self) -> Result<(), AgentsError> {
        use crate::native::records::FieldKind;
        let is_right = |key: &str, kind: &FieldKind| match key {
            TOPIC => matches!(kind, FieldKind::Choices(_)),
            AREA => matches!(kind, FieldKind::Area),
            _ => matches!(kind, FieldKind::Text),
        };
        for (key, wanted) in [
            (TOPIC, "a list of choices"),
            (AREA, "an area"),
            (ASK, "text"),
            (ANSWER, "text"),
        ] {
            let problem = match self.record_type().field(key) {
                None => format!("its schema has no `{key}` field"),
                Some(field) if field.list || !is_right(key, &field.kind) => {
                    format!("its `{key}` field must hold one value: {wanted}")
                }
                Some(_) => continue,
            };
            return Err(album_invalid(
                &self.stem,
                &format!(
                    "{problem}; `bob albums update {}` can change it",
                    self.stem
                ),
            ));
        }
        Ok(())
    }

    fn choices(&self) -> &[RecordChoice] {
        topic_choices(self.record_type())
    }

    fn area_at(&self, path: &Path) -> Option<TopicArea> {
        let node = self.graph.areas.get(path)?;
        Some(TopicArea {
            link: format!("[[{}]]", node.link),
            note: slash_path(path),
            title: node.title.clone(),
        })
    }

    /// The area `choice`'s own rule sets.
    fn choice_area(&self, choice: &RecordChoice) -> Option<TopicArea> {
        let link = choice_area_link(choice)?;
        let path =
            resolve_live_area_path_in(&self.snapshot, &self.index, link)?;
        Some(TopicArea {
            link: link.to_owned(),
            ..self.area_at(&path)?
        })
    }

    fn is_inbox(&self, path: &Path) -> bool {
        self.snapshot
            .contents(path)
            .is_some_and(|contents| is_inbox_note(path, contents, &self.index))
    }

    /// Whether a question in the note `residence`, whose area is `home`,
    /// can create a topic.
    pub(super) fn new_topic(
        &self,
        residence: &Path,
        home: Option<&Path>,
    ) -> NewTopic {
        let area = home.and_then(|path| self.area_at(path));
        let inbox = [Some(residence), home]
            .into_iter()
            .flatten()
            .find(|path| self.is_inbox(path));
        let reason = match (inbox, &area) {
            (Some(inbox), _) => Some(format!(
                "{} is an inbox, and an inbox cannot be a topic's area",
                slash_path(inbox)
            )),
            (None, None) => Some(
                "its note belongs to no area, and a topic needs one".to_owned(),
            ),
            (None, Some(_)) => None,
        };
        NewTopic {
            allowed: reason.is_none(),
            area: area.filter(|_| reason.is_none()),
            reason,
        }
    }

    /// Every topic: the ones in the question's own area first, then the
    /// most recently used. `current` is the topic the question is already
    /// filed under.
    pub(super) fn topics(
        &self,
        catalog: &mut RecordCatalog,
        home: Option<&Path>,
        current: Option<&str>,
    ) -> Vec<Topic> {
        let home = home.map(slash_path);
        let folder = catalog.folder(&self.record_type().dir);
        ranked_topics(self.record_type(), folder, current, |choice| {
            let area = self.choice_area(choice);
            let own_area = area.is_some()
                && area.as_ref().map(|area| &area.note) == home.as_ref();
            (area, own_area)
        })
    }

    /// The topic named `name`, by its key or its label.
    pub(super) fn find_topic(&self, name: &str) -> Option<ChosenTopic> {
        let wanted = normalize_stem(name)?;
        let choices = self.choices();
        let choice = choices
            .iter()
            .find(|choice| choice.value == wanted)
            .or_else(|| {
                choices.iter().find(|choice| {
                    normalize_stem(&choice.label).as_ref() == Some(&wanted)
                })
            })?;
        Some(ChosenTopic {
            key: choice.value.clone(),
            label: choice.label.clone(),
            description: description(choice),
            area: self.choice_area(choice),
            new: false,
        })
    }

    /// This album with a new topic whose rule sets `area`. Nothing is
    /// written: the returned album carries the edit.
    pub(super) fn with_topic(
        &self,
        root: &Path,
        label: &str,
        sentence: &str,
        area: &TopicArea,
        today: NaiveDate,
    ) -> Result<(Self, ChosenTopic), AgentsError> {
        let plan = plan_single_op(
            root,
            &self.snapshot,
            self.context.registry(),
            &self.stem,
            Op::ChoiceAdd {
                field: TOPIC.to_owned(),
                label: label.trim().to_owned(),
                emoji: None,
                description: Some(Some(sentence.to_owned())),
                rules: Some(json!({"set": {AREA: area.link}})),
                parent: None,
                position: None,
                restore_value: None,
            },
            today,
        )
        .map_err(topic_refused)?;
        let snapshot = self
            .snapshot
            .with_overlay([(plan.path.clone(), plan.after.clone())]);
        let mut album = Self::from_snapshot(
            root,
            snapshot,
            self.graph.clone(),
            &self.stem,
        )?;
        album.edit = Some(FileEdit {
            path: plan.path,
            before: plan.before,
            after: plan.after,
        });
        let topic = album.find_topic(label).ok_or_else(|| {
            album_invalid(&self.stem, "the new topic was not added")
        })?;
        Ok((album, ChosenTopic { new: true, ..topic }))
    }
}

/// The choices of an album's `topic` field.
fn topic_choices(record_type: &RecordType) -> &[RecordChoice] {
    use crate::native::records::FieldKind;
    match record_type.field(TOPIC).map(|field| &field.kind) {
        Some(FieldKind::Choices(choices)) => choices,
        _ => &[],
    }
}

/// The link a choice's own rule sets as its area, such as `[[dev]]`.
pub(super) fn choice_area_link(choice: &RecordChoice) -> Option<&str> {
    match choice.rules.set.get(AREA)? {
        RecordValue::Scalar(RecordScalar::Link(link)) => Some(link),
        _ => None,
    }
}

/// Every topic of `record_type` in the order [`AnswerAlbum::topics`] says.
/// `area_of` returns a topic's area, and whether it is the question's own.
pub(super) fn ranked_topics(
    record_type: &RecordType,
    folder: &FolderIndex,
    current: Option<&str>,
    area_of: impl Fn(&RecordChoice) -> (Option<TopicArea>, bool),
) -> Vec<Topic> {
    let mut topics: Vec<Topic> = topic_choices(record_type)
        .iter()
        .map(|choice| {
            let filed: Vec<&IndexedRecord> = folder
                .notes()
                .iter()
                .filter(|note| {
                    scalar(note, TOPIC) == Some(choice.value.as_str())
                })
                .collect();
            let (area, own_area) = area_of(choice);
            Topic {
                key: choice.value.clone(),
                label: choice.label.clone(),
                description: description(choice),
                own_area,
                area,
                records: filed.len(),
                last_used: filed.into_iter().filter_map(created_day).max(),
                default: false,
            }
        })
        .collect();
    topics.sort_by_key(|topic| (!topic.own_area, Reverse(topic.last_used)));
    // Guessing a topic from another area would misfile the answer without
    // anyone noticing, so then nothing is preselected.
    let default = match current {
        Some(current) => topics.iter().position(|topic| topic.key == current),
        None => topics.iter().position(|topic| topic.own_area),
    };
    if let Some(topic) = default.and_then(|at| topics.get_mut(at)) {
        topic.default = true;
    }
    topics
}

fn topic_refused(error: UpdatePlanError) -> AgentsError {
    AgentsError::refused(
        "invalid_topic",
        format!("the topic cannot be created: {}", error.message),
    )
}

/// A choice's sentence. A broken one is stored behind a NUL.
fn description(choice: &RecordChoice) -> Option<String> {
    choice
        .description
        .clone()
        .filter(|text| !text.starts_with('\0'))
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

fn created_day(note: &IndexedRecord) -> Option<NaiveDate> {
    scalar(note, "created")?.get(..10)?.parse().ok()
}

/// What a record in the album says now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FiledRecord {
    /// Vault-relative path.
    pub(super) path: PathBuf,
    pub(super) stem: String,
    pub(super) title: String,
    pub(super) topic: Option<String>,
    pub(super) has_ask: bool,
    pub(super) answer: Option<String>,
    pub(super) contents: String,
}

impl AnswerAlbum {
    /// Vault-relative paths of every record in the album.
    pub(super) fn record_paths(
        &self,
        catalog: &mut RecordCatalog,
    ) -> Vec<PathBuf> {
        catalog
            .folder(&self.record_type().dir)
            .notes()
            .iter()
            .map(|note| note.relative_path.clone())
            .collect()
    }

    /// Read the record at `path`, a note directly in the album's folder.
    pub(super) fn record(
        &self,
        root: &Path,
        catalog: &mut RecordCatalog,
        path: &Path,
    ) -> Result<FiledRecord, AgentsError> {
        let note = catalog
            .folder(&self.record_type().dir)
            .notes()
            .iter()
            .find(|note| note.relative_path == path)
            .cloned();
        let contents =
            fs::read_to_string(root.join(path)).map_err(|error| {
                AgentsError::io(
                    "io_error",
                    format!("read {}: {error}", slash_path(path)),
                )
            })?;
        let text = |key: &str| {
            note.as_ref()
                .and_then(|note| scalar(note, key))
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        Ok(FiledRecord {
            path: path.to_path_buf(),
            title: note
                .as_ref()
                .and_then(|note| note.title.clone())
                .unwrap_or_else(|| stem.clone()),
            stem,
            topic: text(TOPIC),
            has_ask: text(ASK).is_some(),
            answer: text(ANSWER),
            contents,
        })
    }
}
