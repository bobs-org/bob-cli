//! Derived per-subject history: every kept version of a subject, from both
//! store layouts, joined with the reading copies printed from it. Nothing
//! here is stored; history is read again on every call.
//!
//! A prose subject's rows come from the prose history engine unchanged, so
//! `bob snapshots list <prose note>` shows exactly the versions
//! `bob prose snapshots` shows. Every other subject reads the notes layout:
//! a version belongs to the note at its recorded path, or, once that path
//! is gone, to the one live note with its `created:` stamp. A copy of a
//! note never takes the original's history, and a manifest is never
//! rewritten. A reading copy joins the version whose digest it printed
//! when its target is in that subject's family (the album, its track
//! pages, and its records share one); one that joins nothing is a
//! `text not kept` row.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

use serde::Serialize;

use super::{
    drift::{is_track_target, Live, Scopes},
    eligibility::{self, route_of, Eligible},
    readings::{self, JoinVersion, ReadingCopy},
};
use crate::native::{
    highlights_ref::note_snapshot::{FilesystemSourceLoader, SourceStore},
    kept_versions::{
        self, host_name, time_key, DigestScheme, FileRole, KeptFile,
        KeptVersion, Layout, MeasureUnit, SnapshotMode, SubjectKind, TextState,
        Unresolved,
    },
    prose::snapshots::{self as prose_history, PendingReading},
};

/// One reading copy as a history row shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ReadingRow {
    /// The reference note, vault-relative.
    pub(crate) path: String,
    /// The print target's route: the subject, a track page, or a record.
    pub(crate) target: String,
    /// Print options, sorted; empty means the defaults.
    pub(crate) options: Vec<String>,
    /// The reference note's `status:` right now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) status: Option<String>,
    /// Album family only: this target's measure at the version it was
    /// printed from (track: records in scope; record: its words; album:
    /// the album measure). Single-note subjects omit it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) measure: Option<MeasureRow>,
}

impl ReadingRow {
    fn from_copy(copy: &ReadingCopy) -> Self {
        Self {
            path: copy.path.clone(),
            target: copy.target_route().unwrap_or_default(),
            options: copy.options.clone(),
            status: copy.status.clone(),
            measure: None,
        }
    }
}

/// A version's measure, with its change since the version before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct MeasureRow {
    pub(crate) unit: MeasureUnit,
    pub(crate) value: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) delta: Option<i64>,
}

/// How an album's records changed between two versions, by path and
/// digest. A moved record has the same bytes at a new path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub(crate) struct MemberChanges {
    pub(crate) added: usize,
    pub(crate) edited: usize,
    pub(crate) removed: usize,
    pub(crate) moved: usize,
}

impl MemberChanges {
    /// `2 new · 5 edited`, or `None` when nothing changed.
    pub(crate) fn shown(&self) -> Option<String> {
        let parts = [
            (self.added, "new"),
            (self.edited, "edited"),
            (self.moved, "moved"),
            (self.removed, "removed"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, word)| format!("{count} {word}"))
        .collect::<Vec<_>>();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// One history row: a kept version, or a reading copy whose text was
/// never kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct VersionRow {
    pub(crate) id: String,
    pub(crate) ordinal: usize,
    pub(crate) captured: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mode: Option<SnapshotMode>,
    pub(crate) text: TextState,
    /// The layout a kept version lives in; absent on `text not kept` rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) store: Option<Layout>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) measure: Option<MeasureRow>,
    /// Album family only: record changes since the version before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) members: Option<MemberChanges>,
    pub(crate) readings: Vec<ReadingRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pending: Option<PendingReading>,
    /// A `text not kept` row's reference note.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reference: Option<String>,
    /// The vault-Git commit a recovered version was kept from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) recovered: Option<String>,
    #[serde(skip)]
    pub(crate) digest: Option<String>,
    /// How `digest` is computed; absent on `text not kept` rows.
    #[serde(skip)]
    pub(crate) digest_scheme: Option<DigestScheme>,
    #[serde(skip)]
    pub(crate) host: Option<String>,
    /// The kept files, with verified bytes when the version is kept.
    #[serde(skip)]
    pub(crate) files: Vec<KeptFile>,
}

impl VersionRow {
    /// A kept version, damaged or not, as opposed to a reading copy.
    pub(crate) fn is_version(&self) -> bool {
        self.store.is_some()
    }

    /// A version whose bytes verified.
    pub(crate) fn is_kept(&self) -> bool {
        self.is_version() && self.text == TextState::Kept
    }

    /// Whether VERSION (`vN` or the stable id) names this row.
    pub(crate) fn selected_by(&self, selector: &str) -> bool {
        selector == self.id || selector == format!("v{}", self.ordinal)
    }

    /// The verified bytes of one kept file.
    pub(crate) fn file_bytes(&self, path: &str) -> Option<&[u8]> {
        self.files
            .iter()
            .find(|file| file.path == path)?
            .bytes
            .as_deref()
    }

    pub(crate) fn subject_file(&self) -> Option<&KeptFile> {
        self.files
            .iter()
            .find(|file| file.role == FileRole::Subject)
    }
}

/// One subject's whole history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SubjectHistory {
    /// The note that owns the history, vault-relative.
    pub(crate) subject: String,
    pub(crate) kind: SubjectKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) created: Option<String>,
    pub(crate) versions: Vec<VersionRow>,
    /// Drift of the live note since the latest version; `null` when the
    /// subject is not in the vault or could not be read.
    pub(crate) live: Option<Live>,
}

impl SubjectHistory {
    fn empty(subject: String, kind: SubjectKind) -> Self {
        Self {
            subject,
            kind,
            created: None,
            versions: Vec::new(),
            live: None,
        }
    }

    /// The newest version whose bytes verified.
    pub(crate) fn latest_kept(&self) -> Option<&VersionRow> {
        self.versions.iter().rev().find(|row| row.is_kept())
    }

    /// Every print target this history has a reading copy for.
    pub(crate) fn reading_targets(&self) -> impl Iterator<Item = &str> {
        self.versions
            .iter()
            .flat_map(|row| row.readings.iter())
            .map(|reading| reading.target.as_str())
            .filter(|target| !target.is_empty())
    }
}

/// Every subject with history, sorted by subject path, without drift.
pub(crate) fn all(bob_dir: &Path) -> Result<Vec<SubjectHistory>, String> {
    let readings = readings::scan(bob_dir);
    let by_path = by_path(&readings);
    let mut subjects = BTreeMap::new();
    let mut consumed = HashSet::new();
    for prose in prose_history::histories_from(bob_dir, &readings)? {
        if prose.versions.is_empty() {
            continue;
        }
        consumed.extend(prose_reading_paths(&prose));
        let history = from_prose(bob_dir, prose, &by_path);
        subjects.insert(history.subject.clone(), history);
    }
    let remaining = readings
        .into_iter()
        .filter(|reading| !consumed.contains(&reading.path))
        .collect::<Vec<_>>();
    let mut store = open_store(bob_dir)?;
    for (subject, group) in notes_groups(bob_dir, &mut store, remaining, None)?
    {
        let notes = notes_history(bob_dir, &mut store, subject, group, None);
        match subjects.remove(&notes.subject) {
            Some(prose) => {
                subjects.insert(notes.subject.clone(), merge(prose, notes));
            }
            None => {
                subjects.insert(notes.subject.clone(), notes);
            }
        }
    }
    Ok(subjects
        .into_values()
        .filter(|history| !history.versions.is_empty())
        .collect())
}

/// One eligible subject's history, empty when it has none, without drift.
pub(crate) fn for_subject(
    bob_dir: &Path,
    eligible: &Eligible,
) -> Result<SubjectHistory, String> {
    let readings = readings::scan(bob_dir);
    let mut consumed = HashSet::new();
    let mut history = if eligible.kind == SubjectKind::Prose {
        let path = bob_dir.join(&eligible.subject);
        let text = crate::native::saved_note::read_to_string(&path)
            .map_err(|error| format!("read {}: {error}", eligible.subject))?;
        let prose = prose_history::history_for_note_from(
            bob_dir,
            Path::new(&eligible.subject),
            &text,
            &readings,
        )?;
        consumed.extend(prose_reading_paths(&prose));
        from_prose(bob_dir, prose, &by_path(&readings))
    } else {
        let mut history =
            SubjectHistory::empty(eligible.subject.clone(), eligible.kind);
        history.created = live_created(bob_dir, &eligible.subject);
        history
    };
    let remaining = readings
        .into_iter()
        .filter(|reading| !consumed.contains(&reading.path))
        .collect::<Vec<_>>();
    let mut store = open_store(bob_dir)?;
    let mut groups =
        notes_groups(bob_dir, &mut store, remaining, Some(eligible))?;
    if let Some(group) = groups.remove(&eligible.subject) {
        let notes = notes_history(
            bob_dir,
            &mut store,
            eligible.subject.clone(),
            group,
            Some(eligible.kind),
        );
        history = if history.versions.is_empty() {
            SubjectHistory {
                kind: eligible.kind,
                created: history.created.or(notes.created.clone()),
                ..notes
            }
        } else {
            merge(history, notes)
        };
    }
    Ok(history)
}

fn open_store(
    bob_dir: &Path,
) -> Result<SourceStore<FilesystemSourceLoader>, String> {
    SourceStore::open(bob_dir)
        .map_err(|error| format!("open vault {}: {error}", bob_dir.display()))
}

fn by_path(readings: &[ReadingCopy]) -> HashMap<String, ReadingCopy> {
    readings
        .iter()
        .map(|reading| (reading.path.clone(), reading.clone()))
        .collect()
}

fn prose_reading_paths(
    history: &prose_history::SnapshotHistory,
) -> impl Iterator<Item = String> + '_ {
    history.versions.iter().flat_map(|row| {
        row.readings
            .iter()
            .map(|reading| reading.path.clone())
            .chain(row.reference.clone())
    })
}

fn live_created(bob_dir: &Path, subject: &str) -> Option<String> {
    readings::note_created(&fs::read_to_string(bob_dir.join(subject)).ok()?)
}

/// A prose history's rows, unchanged, in this module's shape.
fn from_prose(
    bob_dir: &Path,
    history: prose_history::SnapshotHistory,
    readings: &HashMap<String, ReadingCopy>,
) -> SubjectHistory {
    let reading_row = |path: &str| {
        readings
            .get(path)
            .map(ReadingRow::from_copy)
            .unwrap_or_else(|| ReadingRow {
                path: path.to_string(),
                target: String::new(),
                options: Vec::new(),
                status: None,
                measure: None,
            })
    };
    let subject = history.note;
    let mut rows = history
        .versions
        .into_iter()
        .map(|row| {
            let kept = row.is_snapshot && row.text == TextState::Kept;
            let digest = row
                .is_snapshot
                .then(|| row.sha256().map(str::to_string))
                .flatten();
            let files = match (kept, row.bytes) {
                (true, Some(bytes)) => vec![KeptFile {
                    path: subject.clone(),
                    stored: "original.md".into(),
                    role: FileRole::Subject,
                    sha256: digest.clone(),
                    bytes: Some(bytes),
                }],
                _ => Vec::new(),
            };
            let readings = if row.is_snapshot {
                row.readings
                    .iter()
                    .map(|reading| reading_row(&reading.path))
                    .collect()
            } else {
                row.reference.iter().map(|path| reading_row(path)).collect()
            };
            VersionRow {
                id: row.id,
                ordinal: row.ordinal,
                captured: row.captured,
                label: row.label,
                mode: row.mode,
                text: row.text,
                store: row.is_snapshot.then_some(Layout::Prose),
                measure: row.words.map(|words| MeasureRow {
                    unit: MeasureUnit::Words,
                    value: words as u64,
                    delta: None,
                }),
                members: None,
                readings,
                pending: row.pending,
                reference: row.reference,
                recovered: None,
                digest_scheme: row.is_snapshot.then_some(DigestScheme::Sha256),
                digest,
                host: row.host,
                files,
            }
        })
        .collect::<Vec<_>>();
    fill_changes(&mut rows, false);
    SubjectHistory {
        created: live_created(bob_dir, &subject),
        subject,
        kind: SubjectKind::Prose,
        versions: rows,
        live: None,
    }
}

/// One subject's notes-layout versions and the reading copies printed
/// from its family.
#[derive(Debug, Default)]
struct Group {
    versions: Vec<KeptVersion>,
    readings: Vec<ReadingCopy>,
}

/// Where a kept version belongs now.
enum Resolution {
    Subject(String),
    Unattached,
    Ambiguous(Vec<String>),
}

/// Live notes by `created:` stamp, walked only when a version's recorded
/// path is gone.
struct LiveNotes<'a> {
    bob_dir: &'a Path,
    by_created: Option<HashMap<String, Vec<String>>>,
}

impl<'a> LiveNotes<'a> {
    fn new(bob_dir: &'a Path) -> Self {
        Self {
            bob_dir,
            by_created: None,
        }
    }

    fn resolve(&mut self, version: &KeptVersion) -> Resolution {
        if self.bob_dir.join(&version.subject).is_file() {
            return Resolution::Subject(version.subject.clone());
        }
        let Some(created) = version.subject_created.as_deref() else {
            return Resolution::Unattached;
        };
        let bob_dir = self.bob_dir;
        let index = self
            .by_created
            .get_or_insert_with(|| created_index(bob_dir));
        match index.get(created).map(Vec::as_slice).unwrap_or_default() {
            [] => Resolution::Unattached,
            [path] => Resolution::Subject(path.clone()),
            paths => Resolution::Ambiguous(paths.to_vec()),
        }
    }
}

/// Every vault note with a `created:` stamp, by stamp. Dot folders and
/// excluded folders are not notes.
fn created_index(bob_dir: &Path) -> HashMap<String, Vec<String>> {
    let mut index: HashMap<String, Vec<String>> = HashMap::new();
    let mut stack = vec![bob_dir.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                let hidden = name.to_string_lossy().starts_with('.');
                if !hidden
                    && !crate::native::is_always_excluded_note_directory_name(
                        &name,
                    )
                {
                    stack.push(path);
                }
            } else if kind.is_file()
                && path.extension().is_some_and(|ext| ext == "md")
                && let Some(created) = readings::read_frontmatter_text(&path)
                    .and_then(|body| readings::parse_frontmatter(&body))
                    .and_then(|front| readings::mapping_text(&front, "created"))
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                && let Ok(relative) = path.strip_prefix(bob_dir)
            {
                index
                    .entry(created)
                    .or_default()
                    .push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    for paths in index.values_mut() {
        paths.sort();
    }
    index
}

/// Notes-layout versions no live note claims, for `bob snapshots check`
/// and `bob ref doctor`.
pub(crate) fn unresolved_notes(
    bob_dir: &Path,
    versions: &[KeptVersion],
) -> Unresolved {
    let mut live = LiveNotes::new(bob_dir);
    let mut result = Unresolved::default();
    for version in versions {
        match live.resolve(version) {
            Resolution::Subject(_) => {}
            Resolution::Unattached => {
                result.unattached.push(version.id.clone())
            }
            Resolution::Ambiguous(paths) => {
                result.ambiguous.push((version.id.clone(), paths))
            }
        }
    }
    result.unattached.sort();
    result.ambiguous.sort_by(|left, right| left.0.cmp(&right.0));
    result
}

/// Group notes-layout versions and the remaining reading copies by
/// subject. With `only`, keep just that subject's.
fn notes_groups(
    bob_dir: &Path,
    store: &mut SourceStore<FilesystemSourceLoader>,
    readings: Vec<ReadingCopy>,
    only: Option<&Eligible>,
) -> Result<BTreeMap<String, Group>, String> {
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let mut live = LiveNotes::new(bob_dir);
    for version in kept_versions::read_store(bob_dir, Layout::Notes)? {
        let subject = match live.resolve(&version) {
            Resolution::Subject(path) => path,
            // An orphan stays visible under the path it recorded.
            Resolution::Unattached | Resolution::Ambiguous(_) => {
                version.subject.clone()
            }
        };
        if only.is_some_and(|eligible| eligible.subject != subject) {
            continue;
        }
        groups.entry(subject).or_default().versions.push(version);
    }
    let mut live_targets: HashMap<String, Option<String>> = HashMap::new();
    for reading in readings {
        // Only a print of a vault note is a reading copy. References that
        // merely name a `source_note` hub stay out, as they always have.
        let Some(target) =
            reading.target_route().filter(|_| reading.is_note_print())
        else {
            continue;
        };
        let joined = reading.sha256.as_deref().and_then(|digest| {
            groups.iter().find_map(|(subject, group)| {
                group
                    .versions
                    .iter()
                    .any(|version| {
                        version.digest.as_deref() == Some(digest)
                            && in_family(version, subject, &target)
                    })
                    .then(|| subject.clone())
            })
        });
        let subject = match joined {
            Some(subject) => Some(subject),
            None => {
                if only.is_some_and(|eligible| !could_belong(eligible, &target))
                {
                    continue;
                }
                live_targets
                    .entry(target.clone())
                    .or_insert_with(|| live_subject(bob_dir, store, &target))
                    .clone()
            }
        };
        let Some(subject) = subject else {
            continue;
        };
        if only.is_some_and(|eligible| eligible.subject != subject) {
            continue;
        }
        groups.entry(subject).or_default().readings.push(reading);
    }
    Ok(groups)
}

/// Whether a print of `target` reads this version's subject: the subject
/// itself, or, for an album, any page under its folder.
fn in_family(version: &KeptVersion, subject: &str, target: &str) -> bool {
    let album = version.digest_scheme == Some(DigestScheme::AlbumEditionV1);
    [route_of(subject), route_of(&version.subject)]
        .into_iter()
        .any(|route| {
            target == route
                || (album
                    && target
                        .strip_prefix(route)
                        .is_some_and(|rest| rest.starts_with('/')))
        })
}

/// A cheap test before classifying a target live: only the subject, a page
/// under an album's folder, or the subject's bare stem can join it.
fn could_belong(eligible: &Eligible, target: &str) -> bool {
    let route = eligible.subject_route();
    let stem = route.rsplit('/').next().unwrap_or(route);
    target == route
        || target
            .strip_prefix(route)
            .is_some_and(|rest| rest.starts_with('/'))
        || (!target.contains('/') && target == stem)
}

/// The subject a print target belongs to now, when it is an eligible
/// vault note.
fn live_subject(
    bob_dir: &Path,
    store: &mut SourceStore<FilesystemSourceLoader>,
    target: &str,
) -> Option<String> {
    let relative =
        crate::native::prose::resolve_vault_note(bob_dir, target).ok()?;
    eligibility::classify(store, bob_dir, &relative)
        .ok()
        .map(|eligible| eligible.subject)
}

/// A notes-layout subject's history.
fn notes_history(
    bob_dir: &Path,
    store: &mut SourceStore<FilesystemSourceLoader>,
    subject: String,
    group: Group,
    kind: Option<SubjectKind>,
) -> SubjectHistory {
    let mut versions = group.versions;
    versions.sort_by(|left, right| {
        time_key(&left.captured)
            .cmp(&time_key(&right.captured))
            .then_with(|| left.id.cmp(&right.id))
    });
    let newest = versions.last();
    let kind = kind
        .or_else(|| {
            bob_dir.join(&subject).is_file().then(|| {
                eligibility::classify(store, bob_dir, Path::new(&subject))
                    .ok()
                    .map(|eligible| eligible.kind)
            })?
        })
        .or_else(|| newest.and_then(|version| version.subject_kind))
        .unwrap_or(SubjectKind::Unknown);
    let created = live_created(bob_dir, &subject)
        .or_else(|| newest.and_then(|version| version.subject_created.clone()));
    let album = kind == SubjectKind::Album
        || versions.iter().any(|version| {
            version.digest_scheme == Some(DigestScheme::AlbumEditionV1)
        });
    let rows = rows_from(bob_dir, &subject, versions, group.readings, album);
    SubjectHistory {
        subject,
        kind,
        created,
        versions: rows,
        live: None,
    }
}

/// Join reading copies to kept versions and number the rows.
fn rows_from(
    bob_dir: &Path,
    subject: &str,
    versions: Vec<KeptVersion>,
    readings: Vec<ReadingCopy>,
    album: bool,
) -> Vec<VersionRow> {
    let joined = versions
        .iter()
        .map(|version| JoinVersion {
            id: &version.id,
            captured: &version.captured,
            digest: version.digest.as_deref(),
        })
        .collect::<Vec<_>>();
    let attached = readings::attach(&joined, &readings);
    let mut rows = versions.into_iter().map(row_from_kept).collect::<Vec<_>>();
    let mut unattached = Vec::new();
    for (reading, slot) in readings.iter().zip(attached) {
        match slot {
            Some(index) => {
                rows[index].readings.push(ReadingRow::from_copy(reading))
            }
            None => unattached.push(reading),
        }
    }
    for row in &mut rows {
        row.readings
            .sort_by(|left, right| left.path.cmp(&right.path));
    }
    rows.extend(unattached.into_iter().map(|reading| VersionRow {
        id: format!("ref:{}", reading.path),
        ordinal: 0,
        captured: reading.captured.clone(),
        label: None,
        mode: None,
        text: TextState::NotKept,
        store: None,
        measure: None,
        members: None,
        readings: vec![ReadingRow::from_copy(reading)],
        pending: None,
        reference: Some(reading.path.clone()),
        recovered: None,
        digest: None,
        digest_scheme: None,
        host: None,
        files: Vec::new(),
    }));
    number(&mut rows);
    fill_changes(&mut rows, album);
    if album {
        fill_reading_measures(bob_dir, subject, &mut rows);
    }
    for row in &mut rows {
        row.pending = pending(bob_dir, row);
    }
    rows
}

/// Each album-family reading's target-scoped measure at its version: the
/// album's record count, a track's records in scope, or a record's words.
/// Single-note subjects omit the field.
fn fill_reading_measures(
    bob_dir: &Path,
    subject: &str,
    rows: &mut [VersionRow],
) {
    let subject_route = route_of(subject).to_string();
    let scopes = Scopes::new(bob_dir, route_of(subject), true);
    for row in rows.iter_mut() {
        if !row.is_kept() {
            continue;
        }
        let album_measure = row.measure;
        for reading in row.readings.iter_mut() {
            if reading.measure.is_some() {
                continue;
            }
            let target = reading.target.clone();
            if target.is_empty() {
                continue;
            }
            if target.eq_ignore_ascii_case(&subject_route) {
                reading.measure = album_measure.map(|measure| MeasureRow {
                    delta: None,
                    ..measure
                });
                continue;
            }
            if is_track_target(&target) {
                let scope = scopes.files(&row.files, &target);
                if let Some(scope) = scope {
                    let records = scope
                        .keys()
                        .filter(|route| {
                            !route.eq_ignore_ascii_case(&subject_route)
                        })
                        .count() as u64;
                    reading.measure = Some(MeasureRow {
                        unit: MeasureUnit::Records,
                        value: records,
                        delta: None,
                    });
                }
                continue;
            }
            let path = format!("{target}.md");
            if let Some(file) = row.files.iter().find(|file| file.path == path)
                && let Some(bytes) = file.bytes.as_deref()
            {
                let text = String::from_utf8_lossy(bytes);
                reading.measure = Some(MeasureRow {
                    unit: MeasureUnit::Words,
                    value: crate::native::prose::note_words(&text) as u64,
                    delta: None,
                });
            }
        }
    }
}

fn row_from_kept(version: KeptVersion) -> VersionRow {
    VersionRow {
        id: version.id,
        ordinal: 0,
        captured: version.captured,
        label: version.label,
        mode: version.mode,
        text: version.text,
        store: Some(version.layout),
        measure: version.measure.map(|measure| MeasureRow {
            unit: measure.unit,
            value: measure.value,
            delta: None,
        }),
        members: None,
        readings: Vec::new(),
        pending: None,
        reference: None,
        recovered: version.recovered,
        digest: version.digest,
        digest_scheme: version.digest_scheme,
        host: version.host,
        files: version.files,
    }
}

fn number(rows: &mut [VersionRow]) {
    rows.sort_by(|left, right| {
        time_key(&left.captured)
            .cmp(&time_key(&right.captured))
            .then_with(|| left.id.cmp(&right.id))
    });
    for (index, row) in rows.iter_mut().enumerate() {
        row.ordinal = index + 1;
    }
}

/// Each version's measure change and, for an album, its record changes,
/// both relative to the version before it.
fn fill_changes(rows: &mut [VersionRow], album: bool) {
    let mut previous: Option<usize> = None;
    for index in 0..rows.len() {
        if !rows[index].is_version() {
            continue;
        }
        if let Some(before) = previous {
            let delta = match (rows[before].measure, rows[index].measure) {
                (Some(before), Some(after)) if before.unit == after.unit => {
                    Some(after.value as i64 - before.value as i64)
                }
                _ => None,
            };
            if let Some(measure) = &mut rows[index].measure {
                measure.delta = delta;
            }
            if album && rows[before].is_kept() && rows[index].is_kept() {
                rows[index].members = Some(member_changes(
                    &member_digests(&rows[before].files),
                    &member_digests(&rows[index].files),
                ));
            }
        }
        previous = Some(index);
    }
}

/// An album version's records by path.
pub(crate) fn member_digests(files: &[KeptFile]) -> BTreeMap<String, String> {
    files
        .iter()
        .filter(|file| file.role == FileRole::Member)
        .filter_map(|file| Some((file.path.clone(), file.sha256.clone()?)))
        .collect()
}

/// Added, edited, removed, and moved records between two record sets. A
/// record that left one path and appeared at another with the same bytes
/// moved.
pub(crate) fn member_changes(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> MemberChanges {
    let mut changes = MemberChanges::default();
    let mut gone = before
        .iter()
        .filter(|(path, _)| !after.contains_key(*path))
        .map(|(_, sha)| sha.as_str())
        .collect::<Vec<_>>();
    for (path, sha) in after {
        match before.get(path) {
            Some(old) if old != sha => changes.edited += 1,
            Some(_) => {}
            None => match gone.iter().position(|old| *old == sha) {
                Some(index) => {
                    gone.swap_remove(index);
                    changes.moved += 1;
                }
                None => changes.added += 1,
            },
        }
    }
    changes.removed = gone.len();
    changes
}

/// Whether a kept version's reading copy exists but can't be seen yet. Only
/// a kept version with no reading copy is looked up.
fn pending(bob_dir: &Path, row: &VersionRow) -> Option<PendingReading> {
    if !row.is_kept() || !row.readings.is_empty() {
        return None;
    }
    if row
        .digest
        .as_deref()
        .is_some_and(|digest| prose_history::is_queued(bob_dir, digest))
    {
        return Some(PendingReading::Queued);
    }
    (row.mode == Some(SnapshotMode::Reading)
        && row.host.as_deref() != Some(host_name().as_str()))
    .then_some(PendingReading::Elsewhere)
}

/// A prose subject that also has notes-layout versions: both sets of
/// rows, renumbered in capture order.
fn merge(mut prose: SubjectHistory, notes: SubjectHistory) -> SubjectHistory {
    prose.versions.extend(notes.versions);
    number(&mut prose.versions);
    for row in &mut prose.versions {
        row.members = None;
        if let Some(measure) = &mut row.measure {
            measure.delta = None;
        }
    }
    fill_changes(&mut prose.versions, false);
    prose.created = prose.created.or(notes.created);
    prose
}
