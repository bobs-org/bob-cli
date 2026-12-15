//! Prose snapshot history: kept prose versions joined with the reading
//! copies printed from them. The bytes themselves live in the shared
//! version store ([`crate::native::kept_versions`]), in its legacy prose
//! layout; this module derives everything else on read.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::native::kept_versions::{
    self, parse_timestamp, time_key, KeptVersion, Layout, Unresolved,
};
pub(crate) use crate::native::kept_versions::{
    captured_now, host_name, sha256_hex, LockError,
    ProseManifest as SnapshotManifest, Published, SnapshotMode,
    StoreLock as SnapshotLock, TextState,
};

const SOURCE_STORE_ROOT: &str = ".bob/ref-sources/";

/// Why a kept version that was sent to print has no reading copy here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PendingReading {
    /// Its PDF is in this host's intake queue, waiting to be filed.
    Queued,
    /// Another host printed it, and its reference hasn't synced here.
    Elsewhere,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SnapshotReading {
    pub(crate) path: String,
}

/// One history row. Reading-copy-only rows have no mode or word count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SnapshotVersion {
    pub(crate) id: String,
    pub(crate) ordinal: usize,
    pub(crate) captured: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) words: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) words_delta: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mode: Option<SnapshotMode>,
    pub(crate) text: TextState,
    pub(crate) readings: Vec<SnapshotReading>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pending: Option<PendingReading>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reference: Option<String>,
    #[serde(skip)]
    sha256: Option<String>,
    #[serde(skip)]
    pub(crate) host: Option<String>,
    #[serde(skip)]
    note: Option<String>,
    #[serde(skip)]
    pub(crate) bytes: Option<Vec<u8>>,
    #[serde(skip)]
    pub(crate) is_snapshot: bool,
}

impl SnapshotVersion {
    pub(crate) fn sha256(&self) -> Option<&str> {
        self.sha256.as_deref()
    }

    /// Whether this kept version's text is exactly the text with this digest.
    /// A damaged version matches nothing.
    pub(crate) fn holds(&self, sha256: &str) -> bool {
        self.sha256.as_deref() == Some(sha256)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SnapshotLive {
    pub(crate) changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) words_delta: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SnapshotData {
    pub(crate) versions: Vec<SnapshotVersion>,
    pub(crate) live: SnapshotLive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SnapshotHistory {
    pub(crate) note: String,
    pub(crate) versions: Vec<SnapshotVersion>,
}

#[derive(Debug, Clone)]
struct ReadingCopy {
    path: String,
    source_note: Option<String>,
    sha256: Option<String>,
    captured: String,
}

#[derive(Debug, Clone)]
struct StoredVersion {
    row: SnapshotVersion,
    note_created: Option<String>,
    folder_fallback: bool,
}

/// The version folder name: local capture time to the minute, then the first
/// 12 digits of the text's SHA-256. The note's stem is the folder above it.
#[cfg(test)]
pub(crate) fn version_id(captured: &str, bytes: &[u8]) -> String {
    kept_versions::version_id(captured, &sha256_hex(bytes))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn new_manifest(
    note: &Path,
    note_created: Option<String>,
    captured: String,
    label: Option<String>,
    words: usize,
    host: String,
    mode: SnapshotMode,
    bytes: &[u8],
) -> SnapshotManifest {
    SnapshotManifest::new(
        note,
        note_created,
        captured,
        label,
        words,
        host,
        mode,
        bytes,
    )
}

/// The capture time for the version that follows `rows`: now, or one second
/// past the newest kept version when that isn't later. Two versions of one
/// second, or a host whose clock runs behind, still sort in the order they
/// were kept.
pub(crate) fn captured_after(rows: &[SnapshotVersion]) -> String {
    let now = captured_now();
    let newest = rows
        .iter()
        .filter(|row| row.is_snapshot)
        .filter_map(|row| parse_timestamp(&row.captured))
        .max();
    match (parse_timestamp(&now), newest) {
        (Some(time), Some(newest)) if time <= newest => (newest
            + chrono::Duration::seconds(1))
        .with_timezone(time.offset())
        .format("%Y-%m-%dT%H:%M:%S%z")
        .to_string(),
        _ => now,
    }
}

/// A version's folder, relative to the vault, for people to read.
pub(crate) fn shown_directory(note: &str, id: &str) -> String {
    Layout::Prose.shown_directory(note, id)
}

/// Serialize "check the latest version, then publish" for one note.
pub(crate) fn lock_note(
    bob_dir: &Path,
    note: &str,
) -> Result<SnapshotLock, LockError> {
    kept_versions::lock_subject(bob_dir, Layout::Prose, note)
}

/// Keep only one reading-copy render active for a version on this host.
pub(crate) fn lock_reading(
    bob_dir: &Path,
    note: &str,
    id: &str,
) -> Result<SnapshotLock, LockError> {
    kept_versions::lock_reading(bob_dir, Layout::Prose, note, id)
}

/// Publish one prose version write-once. Hold [`lock_note`] across "check
/// the latest version, then publish".
pub(crate) fn publish(
    bob_dir: &Path,
    manifest: &SnapshotManifest,
    bytes: &[u8],
) -> Result<Published, String> {
    kept_versions::publish_prose(bob_dir, manifest, bytes)
}

/// All prose snapshot histories in the vault, sorted by stable note path.
pub(crate) fn histories(
    bob_dir: &Path,
) -> Result<Vec<SnapshotHistory>, String> {
    let notes = current_prose_notes(bob_dir)?;
    let stored = scan_stored_versions(bob_dir)?;
    let readings = scan_reading_copies(bob_dir);
    let mut by_note: BTreeMap<String, Vec<StoredVersion>> = BTreeMap::new();
    let mut unresolved = Vec::new();
    for version in stored {
        match resolve_note(&version, &notes) {
            NoteResolution::Matched(path) => {
                by_note.entry(path).or_default().push(version)
            }
            NoteResolution::Ambiguous(paths) => {
                // Keep an ambiguous archive visible in the aggregate report.
                unresolved.push((version, Some(paths)));
            }
            NoteResolution::Missing => unresolved.push((version, None)),
        }
    }
    for (version, _) in unresolved {
        if let Some(note) = version.row.note.clone() {
            by_note.entry(note).or_default().push(version);
        }
    }
    for note in notes.iter().map(|note| note.path.clone()) {
        by_note.entry(note).or_default();
    }

    let mut result = Vec::new();
    for (note, mut versions) in by_note {
        versions.sort_by(|left, right| row_order(&left.row, &right.row));
        let aliases = note_aliases(&note, &versions);
        let matching_readings = readings
            .iter()
            .filter(|reading| {
                aliases
                    .iter()
                    .any(|alias| reading_matches_note(reading, alias))
            })
            .cloned()
            .collect::<Vec<_>>();
        result.push(SnapshotHistory {
            note: note.clone(),
            versions: with_pending(
                bob_dir,
                combine_history(versions, matching_readings),
            ),
        });
    }
    Ok(result)
}

/// One note's kept versions and reading copies, read once so a writer can see
/// the history both before and after it publishes without a second scan.
pub(crate) struct NoteScan {
    pub(crate) note: String,
    created: Option<String>,
    stored: Vec<StoredVersion>,
    readings: Vec<ReadingCopy>,
}

/// A reading copy whose text was never kept, so recover can match git bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecoverableCopy {
    pub(crate) path: String,
    pub(crate) sha256: Option<String>,
    pub(crate) captured: String,
}

impl NoteScan {
    /// Read the same note's history again, to see what another process did
    /// since this scan.
    pub(crate) fn rescan(&self, bob_dir: &Path) -> Result<Self, String> {
        scan_current(
            bob_dir,
            CurrentNote {
                path: self.note.clone(),
                created: self.created.clone(),
            },
        )
    }

    /// The history as this scan read it.
    pub(crate) fn rows(&self) -> Vec<SnapshotVersion> {
        combine_history(self.stored.clone(), self.readings.clone())
    }

    /// Every reading copy's reference path, in capture order.
    pub(crate) fn reading_paths(&self) -> Vec<String> {
        self.readings
            .iter()
            .map(|reading| reading.path.clone())
            .collect()
    }

    /// Reading copies that still have no kept text, in capture order.
    pub(crate) fn recoverable(&self) -> Vec<RecoverableCopy> {
        let not_kept: std::collections::BTreeSet<String> = self
            .rows()
            .into_iter()
            .filter(|row| row.text == TextState::NotKept)
            .filter_map(|row| row.reference)
            .collect();
        self.readings
            .iter()
            .filter(|reading| not_kept.contains(&reading.path))
            .map(|reading| RecoverableCopy {
                path: reading.path.clone(),
                sha256: reading.sha256.clone(),
                captured: reading.captured.clone(),
            })
            .collect()
    }

    /// The history as it reads once `manifest` and `bytes` are published. A
    /// version folder that already exists keeps its own row.
    pub(crate) fn rows_with(
        &self,
        manifest: &SnapshotManifest,
        bytes: &[u8],
    ) -> Vec<SnapshotVersion> {
        self.rows_with_many(&[(manifest, bytes)])
    }

    /// The history as it reads once every extra version is published.
    pub(crate) fn rows_with_many(
        &self,
        extras: &[(&SnapshotManifest, &[u8])],
    ) -> Vec<SnapshotVersion> {
        let mut stored = self.stored.clone();
        for (manifest, bytes) in extras {
            if !stored.iter().any(|version| version.row.id == manifest.id) {
                stored.push(stored_from_manifest(manifest, bytes));
            }
        }
        combine_history(stored, self.readings.clone())
    }
}

pub(crate) fn scan_note(
    bob_dir: &Path,
    note_path: &Path,
    note_text: &str,
) -> Result<NoteScan, String> {
    if !super::post_outline::is_prose_note(note_path, note_text) {
        return Err(format!("{} is not a prose note", note_path.display()));
    }
    scan_current(
        bob_dir,
        CurrentNote {
            path: forward(note_path),
            created: note_created(note_text),
        },
    )
}

fn scan_current(
    bob_dir: &Path,
    current: CurrentNote,
) -> Result<NoteScan, String> {
    let stored =
        versions_of_note(bob_dir, &current, scan_stored_versions(bob_dir)?)?;
    let aliases = note_aliases(&current.path, &stored);
    let readings = scan_reading_copies(bob_dir)
        .into_iter()
        .filter(|reading| {
            aliases
                .iter()
                .any(|alias| reading_matches_note(reading, alias))
        })
        .collect::<Vec<_>>();
    Ok(NoteScan {
        note: current.path,
        created: current.created,
        stored,
        readings,
    })
}

/// The stored versions that belong to `current`. A version recorded at another
/// path is this note's only when no prose note is there now and this is the
/// one prose note with its `created:` stamp, so a copy of a note never takes
/// over the original's history. The vault is walked only for such a move.
fn versions_of_note(
    bob_dir: &Path,
    current: &CurrentNote,
    stored: Vec<StoredVersion>,
) -> Result<Vec<StoredVersion>, String> {
    let mut all_notes: Option<Vec<CurrentNote>> = None;
    let mut occupied: BTreeMap<String, bool> = BTreeMap::new();
    let mut mine = Vec::new();
    for version in stored {
        if !matches!(
            resolve_note(&version, std::slice::from_ref(current)),
            NoteResolution::Matched(_)
        ) {
            continue;
        }
        let recorded = version.row.note.clone().unwrap_or_default();
        if recorded != current.path {
            let taken =
                *occupied.entry(recorded.clone()).or_insert_with(|| {
                    fs::read_to_string(bob_dir.join(&recorded)).is_ok_and(
                        |text| {
                            super::post_outline::is_prose_note(
                                Path::new(&recorded),
                                &text,
                            )
                        },
                    )
                });
            if taken {
                continue;
            }
            if all_notes.is_none() {
                let mut notes = current_prose_notes(bob_dir)?;
                notes.retain(|note| note.path != current.path);
                notes.push(current.clone());
                all_notes = Some(notes);
            }
            let notes = all_notes.as_deref().unwrap_or_default();
            if !matches!(
                resolve_note(&version, notes),
                NoteResolution::Matched(path) if path == current.path
            ) {
                continue;
            }
        }
        mine.push(version);
    }
    Ok(mine)
}

pub(crate) fn history_for_note(
    bob_dir: &Path,
    note_path: &Path,
    note_text: &str,
) -> Result<SnapshotHistory, String> {
    let scan = scan_note(bob_dir, note_path, note_text)?;
    Ok(SnapshotHistory {
        versions: with_pending(bob_dir, scan.rows()),
        note: scan.note,
    })
}

fn with_pending(
    bob_dir: &Path,
    mut rows: Vec<SnapshotVersion>,
) -> Vec<SnapshotVersion> {
    for row in &mut rows {
        row.pending = pending_reading(bob_dir, row);
    }
    rows
}

/// Whether `row`'s reading copy exists but can't be seen yet. Only a kept
/// version with no reading copy is looked up, so a settled history costs
/// nothing here.
pub(crate) fn pending_reading(
    bob_dir: &Path,
    row: &SnapshotVersion,
) -> Option<PendingReading> {
    if !row.is_snapshot
        || row.text != TextState::Kept
        || !row.readings.is_empty()
    {
        return None;
    }
    if row
        .sha256()
        .is_some_and(|sha256| is_queued(bob_dir, sha256))
    {
        return Some(PendingReading::Queued);
    }
    (row.mode == Some(SnapshotMode::Reading)
        && row.host.as_deref() != Some(host_name().as_str()))
    .then_some(PendingReading::Elsewhere)
}

/// Whether this host's intake queue holds a PDF printed from this text. The
/// queue is small and its PDFs name their source-store entries, so it is
/// searched instead of the store. A queued PDF that a later print replaced
/// no longer matches its entry's digest.
fn is_queued(bob_dir: &Path, source_note_sha256: &str) -> bool {
    let queue =
        crate::native::highlights_ref::Config::for_vault(bob_dir).xlib_dir;
    let directories = |path: &Path| -> Vec<PathBuf> {
        fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect()
    };
    directories(&queue).iter().any(|ref_type| {
        let Some(type_name) = ref_type.file_name() else {
            return false;
        };
        let store = bob_dir.join(SOURCE_STORE_ROOT).join(type_name);
        directories(ref_type).iter().any(|pdf| {
            let Some(stem) = pdf
                .extension()
                .is_some_and(|extension| extension == "pdf")
                .then(|| pdf.file_stem()?.to_str())
                .flatten()
            else {
                return false;
            };
            let entry_prefix = format!("{stem}--");
            directories(&store)
                .iter()
                .filter(|entry| {
                    entry
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(&entry_prefix))
                })
                .filter_map(|entry| read_catalog(&entry.join("code.json")))
                .any(|catalog| {
                    catalog.source.source_note_sha256.as_deref()
                        == Some(source_note_sha256)
                        && fs::read(pdf).is_ok_and(|bytes| {
                            sha256_hex(&bytes) == catalog.pdf.sha256
                        })
                })
        })
    })
}

/// The few fields of a reference's `code.json` that say which text it
/// printed. The rest of the catalog is skipped, not decoded: a prose plan
/// reads one of these for every printed note in the vault.
#[derive(Deserialize)]
struct ReadingCatalog {
    version: u32,
    captured_at: String,
    source: ReadingCatalogSource,
    pdf: ReadingCatalogPdf,
}

#[derive(Deserialize)]
struct ReadingCatalogPdf {
    sha256: String,
}

#[derive(Deserialize)]
struct ReadingCatalogSource {
    #[serde(default)]
    source_note: Option<String>,
    #[serde(default)]
    source_note_sha256: Option<String>,
}

fn read_catalog(path: &Path) -> Option<ReadingCatalog> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// The row a freshly published manifest reads back as.
fn stored_from_manifest(
    manifest: &SnapshotManifest,
    bytes: &[u8],
) -> StoredVersion {
    StoredVersion {
        row: SnapshotVersion {
            id: manifest.id.clone(),
            ordinal: 0,
            captured: manifest.captured.clone(),
            label: manifest.label.clone(),
            words: Some(manifest.words),
            words_delta: None,
            mode: Some(manifest.mode),
            text: TextState::Kept,
            readings: Vec::new(),
            pending: None,
            reference: None,
            sha256: Some(manifest.sha256.clone()),
            host: Some(manifest.host.clone()),
            note: Some(manifest.note.clone()),
            bytes: Some(bytes.to_vec()),
            is_snapshot: true,
        },
        note_created: manifest.note_created.clone(),
        folder_fallback: false,
    }
}

/// Add the optional snapshot view to a formatted prose outline.
pub(crate) fn data_for_plan(
    bob_dir: &Path,
    note_path: &Path,
    note_text: &str,
    current_sha256: &str,
    current_words: usize,
) -> Result<Option<SnapshotData>, String> {
    let history = history_for_note(bob_dir, note_path, note_text)?;
    let latest = history
        .versions
        .iter()
        .filter(|version| version.is_snapshot)
        .max_by(|left, right| row_order(left, right));
    if history.versions.is_empty() {
        return Ok(None);
    }
    let mut versions = history.versions.clone();
    for (index, version) in versions.iter_mut().enumerate() {
        version.ordinal = index + 1;
    }
    let (changed, words_delta) = match latest {
        Some(latest) => (
            latest.sha256.as_deref() != Some(current_sha256),
            latest
                .words
                .map(|words| current_words as i64 - words as i64),
        ),
        None => (true, None),
    };
    // The serialized field is a position in history, not a mutation. Keep
    // each row's per-version delta relative to the previous kept version.
    let mut previous_words = None;
    for version in &mut versions {
        if version.is_snapshot {
            version.words_delta = match (previous_words, version.words) {
                (Some(previous), Some(words)) => {
                    Some(words as i64 - previous as i64)
                }
                _ => None,
            };
            previous_words = version.words;
        }
    }
    Ok(Some(SnapshotData {
        versions,
        live: SnapshotLive {
            changed,
            words_delta,
        },
    }))
}

fn current_prose_notes(bob_dir: &Path) -> Result<Vec<CurrentNote>, String> {
    let prose = super::vault::discover_prose(bob_dir)
        .map_err(|error| error.to_string())?;
    Ok(prose
        .into_iter()
        .map(|note| CurrentNote {
            path: forward(&note.path),
            created: note_created(&note.text),
        })
        .collect())
}

#[derive(Debug, Clone)]
struct CurrentNote {
    path: String,
    created: Option<String>,
}

enum NoteResolution {
    Matched(String),
    Ambiguous(Vec<String>),
    Missing,
}

fn resolve_note(
    version: &StoredVersion,
    notes: &[CurrentNote],
) -> NoteResolution {
    if let Some(note) = version.row.note.as_deref()
        && let Some(found) =
            notes.iter().find(|candidate| candidate.path == note)
    {
        return NoteResolution::Matched(found.path.clone());
    }
    // A manifest-less directory retains only the note stem in its parent
    // folder. It can still follow an unambiguous current note with that stem.
    if version.folder_fallback
        && let Some(stem) = version.row.note.as_deref()
        && !stem.contains('/')
    {
        let matches = notes
            .iter()
            .filter(|candidate| {
                Path::new(&candidate.path)
                    .file_stem()
                    .and_then(|value| value.to_str())
                    == Some(stem)
            })
            .map(|candidate| candidate.path.clone())
            .collect::<Vec<_>>();
        match matches.as_slice() {
            [path] => return NoteResolution::Matched(path.clone()),
            [] => {}
            _ => return NoteResolution::Ambiguous(matches),
        }
    }
    let Some(created) = version.note_created.as_deref() else {
        return NoteResolution::Missing;
    };
    let matches = notes
        .iter()
        .filter(|note| note.created.as_deref() == Some(created))
        .map(|note| note.path.clone())
        .collect::<Vec<_>>();
    match matches.as_slice() {
        [path] => NoteResolution::Matched(path.clone()),
        [] => NoteResolution::Missing,
        _ => NoteResolution::Ambiguous(matches),
    }
}

/// Every kept prose version, through the store's union reader.
fn scan_stored_versions(bob_dir: &Path) -> Result<Vec<StoredVersion>, String> {
    Ok(kept_versions::read_store(bob_dir, Layout::Prose)?
        .into_iter()
        .map(StoredVersion::from_kept)
        .collect())
}

impl StoredVersion {
    /// A history row for one kept prose version. A damaged version keeps
    /// its row, with no digest or text.
    fn from_kept(version: KeptVersion) -> Self {
        let kept = version.text == TextState::Kept;
        let bytes = if kept {
            version.subject_bytes().map(<[u8]>::to_vec)
        } else {
            None
        };
        Self {
            row: SnapshotVersion {
                id: version.id,
                ordinal: 0,
                captured: version.captured,
                label: version.label,
                words: version.measure.map(|measure| measure.value as usize),
                words_delta: None,
                mode: version.mode,
                text: version.text,
                readings: Vec::new(),
                pending: None,
                reference: None,
                sha256: if kept { version.digest } else { None },
                host: version.host,
                note: Some(version.subject),
                bytes,
                is_snapshot: true,
            },
            note_created: version.subject_created,
            folder_fallback: version.folder_fallback,
        }
    }
}

/// Fewer reference notes than this are read on the calling thread.
const PARALLEL_READING_THRESHOLD: usize = 64;

fn scan_reading_copies(bob_dir: &Path) -> Vec<ReadingCopy> {
    let ref_dir = crate::native::ref_library::configured_ref_dir(bob_dir);
    let mut paths = Vec::new();
    walk_markdown(&ref_dir, &mut paths);
    let read = |paths: &[PathBuf]| {
        paths
            .iter()
            .filter_map(|path| read_reading_copy(bob_dir, path))
            .collect::<Vec<_>>()
    };
    let mut readings = if paths.len() < PARALLEL_READING_THRESHOLD {
        read(&paths)
    } else {
        let workers = crate::native::worker_threads::available(1).clamp(1, 8);
        std::thread::scope(|scope| {
            let handles = paths
                .chunks(paths.len().div_ceil(workers))
                .map(|chunk| scope.spawn(move || read(chunk)))
                .collect::<Vec<_>>();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().expect("reading copy worker"))
                .collect()
        })
    };
    readings.sort_by(|left, right| {
        time_key(&left.captured)
            .cmp(&time_key(&right.captured))
            .then_with(|| left.path.cmp(&right.path))
    });
    readings
}

/// The reading copy a reference note describes, or `None` when the note was
/// not printed from a vault note.
fn read_reading_copy(bob_dir: &Path, path: &Path) -> Option<ReadingCopy> {
    let header = read_frontmatter_text(path)?;
    // Most references are web pages and papers. Only a header with one of
    // these keys can name a source note, so the others skip the YAML parser.
    if !header.contains("source_note") && !header.contains("source_markdown") {
        return None;
    }
    let front = parse_frontmatter(&header)?;
    let note_from_front = mapping_text(&front, "source_note");
    let pointer = mapping_text(&front, "source_markdown");
    let created = mapping_text(&front, "created")
        .or_else(|| mapping_text(&front, "captured"));
    let catalog = pointer
        .as_deref()
        .filter(|pointer| {
            pointer.starts_with(SOURCE_STORE_ROOT) && !pointer.contains("..")
        })
        .and_then(|pointer| {
            read_catalog(&bob_dir.join(pointer).with_file_name("code.json"))
        })
        .filter(|catalog| {
            catalog.version == 1
                && catalog
                    .source
                    .source_note_sha256
                    .as_deref()
                    .is_some_and(valid_sha256)
        });
    let source_note = catalog
        .as_ref()
        .and_then(|catalog| catalog.source.source_note.clone())
        .or(note_from_front)?;
    Some(ReadingCopy {
        path: path
            .strip_prefix(bob_dir)
            .map(forward)
            .unwrap_or_else(|_| forward(path)),
        source_note: Some(source_note),
        sha256: catalog
            .as_ref()
            .and_then(|catalog| catalog.source.source_note_sha256.clone()),
        captured: catalog
            .map(|catalog| catalog.captured_at)
            .or(created)
            .unwrap_or_default(),
    })
}

fn walk_markdown(directory: &Path, paths: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if !crate::native::is_always_excluded_note_directory_name(
                &entry.file_name(),
            ) {
                walk_markdown(&path, paths);
            }
        } else if kind.is_file()
            && path.extension().is_some_and(|ext| ext == "md")
        {
            paths.push(path);
        }
    }
}

fn combine_history(
    mut versions: Vec<StoredVersion>,
    readings: Vec<ReadingCopy>,
) -> Vec<SnapshotVersion> {
    versions.sort_by(|left, right| row_order(&left.row, &right.row));
    let mut unattached = Vec::new();
    for reading in &readings {
        if reading.sha256.is_none() || reading.source_note.is_none() {
            unattached.push(reading.clone());
            continue;
        }
        let hash = reading.sha256.as_deref().unwrap_or_default();
        let candidates = versions
            .iter()
            .enumerate()
            .filter(|(_, version)| {
                version.row.is_snapshot
                    && version.row.sha256.as_deref() == Some(hash)
                    && version.row.text == TextState::Kept
            })
            .map(|(index, version)| (index, &version.row))
            .collect::<Vec<_>>();
        let reading_time = time_key(&reading.captured);
        let preceding = candidates
            .iter()
            .filter(|(_, version)| time_key(&version.captured) <= reading_time)
            .max_by(|(_, left), (_, right)| row_order(left, right))
            .map(|(index, _)| *index);
        let attached_index = preceding.or_else(|| {
            let next = candidates
                .iter()
                .filter(|(_, version)| {
                    time_key(&version.captured) > reading_time
                })
                .min_by(|(_, left), (_, right)| row_order(left, right))
                .map(|(index, _)| *index)?;
            let next_time = time_key(&versions[next].row.captured);
            let intervening_version = versions.iter().any(|version| {
                version.row.is_snapshot
                    && time_key(&version.row.captured) > reading_time
                    && time_key(&version.row.captured) < next_time
            }) || readings.iter().any(|other| {
                other.path != reading.path
                    && time_key(&other.captured) > reading_time
                    && time_key(&other.captured) < next_time
            });
            (!intervening_version).then_some(next)
        });
        if let Some(index) = attached_index {
            versions[index].row.readings.push(SnapshotReading {
                path: reading.path.clone(),
            });
        } else {
            unattached.push(reading.clone());
        }
    }

    for version in &mut versions {
        version
            .row
            .readings
            .sort_by(|left, right| left.path.cmp(&right.path));
    }
    let mut rows = versions
        .into_iter()
        .map(|version| version.row)
        .collect::<Vec<_>>();
    rows.extend(unattached.into_iter().map(|reading| SnapshotVersion {
        id: format!("ref:{}", reading.path),
        ordinal: 0,
        captured: reading.captured,
        label: None,
        words: None,
        words_delta: None,
        mode: None,
        text: TextState::NotKept,
        readings: Vec::new(),
        pending: None,
        reference: Some(reading.path.clone()),
        sha256: reading.sha256,
        host: None,
        note: None,
        bytes: None,
        is_snapshot: false,
    }));
    rows.sort_by(row_order);
    for (index, row) in rows.iter_mut().enumerate() {
        row.ordinal = index + 1;
    }
    rows
}

fn reading_matches_note(reading: &ReadingCopy, note: &str) -> bool {
    let Some(source_note) = reading.source_note.as_deref() else {
        return false;
    };
    let normalized = normalize_note_route(source_note);
    let target = normalize_note_route(note);
    normalized == target
        || normalized
            == Path::new(&target)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default()
}

fn note_aliases(note: &str, versions: &[StoredVersion]) -> BTreeSet<String> {
    let mut aliases = BTreeSet::from([note.to_string()]);
    aliases.extend(
        versions
            .iter()
            .filter_map(|version| version.row.note.clone()),
    );
    aliases
}

fn normalize_note_route(route: &str) -> String {
    route
        .trim()
        .trim_start_matches("[[")
        .trim_end_matches("]]")
        .split('|')
        .next()
        .unwrap_or(route)
        .trim()
        .trim_end_matches(".md")
        .replace('\\', "/")
}

fn row_order(
    left: &SnapshotVersion,
    right: &SnapshotVersion,
) -> std::cmp::Ordering {
    time_key(&left.captured)
        .cmp(&time_key(&right.captured))
        .then_with(|| left.id.cmp(&right.id))
}

pub(crate) fn note_created(text: &str) -> Option<String> {
    mapping_text(&yaml_frontmatter(text)?, "created")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn mapping_text(mapping: &serde_yaml::Mapping, key: &str) -> Option<String> {
    mapping
        .get(serde_yaml::Value::String(key.to_string()))
        .and_then(yaml_scalar)
}

/// The YAML between a note's opening and closing fences. Reads no further.
fn read_frontmatter_text(path: &Path) -> Option<String> {
    let mut reader = BufReader::new(File::open(path).ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    if line.trim_start_matches('\u{feff}').trim() != "---" {
        return None;
    }
    let mut body = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if matches!(line.trim(), "---" | "...") {
            return Some(body);
        }
        body.push_str(&line);
    }
}

fn parse_frontmatter(body: &str) -> Option<serde_yaml::Mapping> {
    serde_yaml::from_str::<serde_yaml::Value>(body)
        .ok()?
        .as_mapping()
        .cloned()
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn yaml_frontmatter(text: &str) -> Option<serde_yaml::Mapping> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut body = String::new();
    for line in lines {
        if matches!(line.trim(), "---" | "...") {
            return serde_yaml::from_str::<serde_yaml::Value>(&body)
                .ok()?
                .as_mapping()
                .cloned();
        }
        body.push_str(line);
        body.push('\n');
    }
    None
}

fn yaml_scalar(value: &serde_yaml::Value) -> Option<String> {
    match value {
        serde_yaml::Value::String(value) => Some(value.clone()),
        serde_yaml::Value::Number(value) => Some(value.to_string()),
        serde_yaml::Value::Sequence(values) if values.len() == 1 => {
            yaml_scalar(&values[0]).map(|value| format!("[[{value}]]"))
        }
        serde_yaml::Value::Tagged(value) => yaml_scalar(&value.value),
        _ => None,
    }
}

fn forward(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Kept prose versions that no current prose note claims, for
/// `bob ref doctor`: unattached when none matches, ambiguous when several do.
pub(crate) fn unresolved(
    bob_dir: &Path,
    versions: &[KeptVersion],
) -> Unresolved {
    let notes = current_prose_notes(bob_dir).unwrap_or_default();
    let mut result = Unresolved::default();
    for version in versions {
        let version = StoredVersion::from_kept(version.clone());
        match resolve_note(&version, &notes) {
            NoteResolution::Matched(_) => {}
            NoteResolution::Missing => {
                result.unattached.push(version.row.id.clone())
            }
            NoteResolution::Ambiguous(paths) => {
                result.ambiguous.push((version.row.id.clone(), paths))
            }
        }
    }
    result.unattached.sort();
    result.ambiguous.sort_by(|left, right| left.0.cmp(&right.0));
    result
}

/// The prose store's missing vault Git rules, each naming the exact line.
pub(crate) fn missing_git_rules(bob_dir: &Path) -> Vec<String> {
    kept_versions::missing_git_rules(bob_dir, Layout::Prose)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(
        note: &str,
        id: &str,
        captured: &str,
        text: &[u8],
        created: Option<&str>,
    ) -> SnapshotManifest {
        SnapshotManifest {
            schema_version: 1,
            id: id.to_string(),
            note: note.to_string(),
            note_created: created.map(ToOwned::to_owned),
            captured: captured.to_string(),
            label: None,
            words: 2,
            sha256: sha256_hex(text),
            host: "test".to_string(),
            mode: SnapshotMode::MarkdownOnly,
            recovered: None,
        }
    }

    #[test]
    fn history_is_independent_of_host_sync_order_and_attaches_to_latest_prior_match(
    ) {
        let a = b"same text";
        let b = b"other text";
        let v1 = manifest(
            "post.md",
            "2026-12-13_0800--111111111111",
            "2026-12-13T08:00-0400",
            a,
            None,
        );
        let v2 = manifest(
            "post.md",
            "2026-12-13_0900--222222222222",
            "2026-12-13T09:00-0400",
            b,
            None,
        );
        let v3 = manifest(
            "post.md",
            "2026-12-13_1000--333333333333",
            "2026-12-13T10:00-0400",
            a,
            None,
        );
        let reading = ReadingCopy {
            path: "ref/notes/first.md".to_string(),
            source_note: Some("post".to_string()),
            sha256: Some(sha256_hex(a)),
            captured: "2026-12-13T10:30-0400".to_string(),
        };
        let first = combine_history(
            vec![
                stored_from_manifest(&v2, b),
                stored_from_manifest(&v1, a),
                stored_from_manifest(&v3, a),
            ],
            vec![reading.clone()],
        );
        let second = combine_history(
            vec![
                stored_from_manifest(&v3, a),
                stored_from_manifest(&v1, a),
                stored_from_manifest(&v2, b),
            ],
            vec![reading],
        );
        assert_eq!(first, second);
        let attached = first.iter().find(|row| row.id == v3.id).unwrap();
        assert_eq!(attached.readings.len(), 1);
        assert!(first.iter().all(|row| row.reference.is_none()));
    }

    #[test]
    fn same_hash_fallback_attaches_only_when_no_version_intervenes() {
        let text = b"future";
        let future = manifest(
            "post.md",
            "2026-12-13_1000--111111111111",
            "2026-12-13T10:00-0400",
            text,
            None,
        );
        let reading = ReadingCopy {
            path: "ref/notes/early.md".to_string(),
            source_note: Some("post".to_string()),
            sha256: Some(sha256_hex(text)),
            captured: "2026-12-13T09:00-0400".to_string(),
        };
        let attached = combine_history(
            vec![stored_from_manifest(&future, text)],
            vec![reading.clone()],
        );
        assert_eq!(attached[0].readings.len(), 1);
        let intervening = manifest(
            "post.md",
            "2026-12-13_0930--222222222222",
            "2026-12-13T09:30-0400",
            b"other",
            None,
        );
        let detached = combine_history(
            vec![
                stored_from_manifest(&future, text),
                stored_from_manifest(&intervening, b"other"),
            ],
            vec![reading.clone()],
        );
        assert!(detached.iter().any(|row| row.text == TextState::NotKept));
        let intervening_reading = ReadingCopy {
            path: "ref/notes/middle.md".to_string(),
            source_note: Some("post".to_string()),
            sha256: Some(sha256_hex(b"middle")),
            captured: "2026-12-13T09:30-0400".to_string(),
        };
        let detached = combine_history(
            vec![stored_from_manifest(&future, text)],
            vec![reading, intervening_reading],
        );
        assert!(detached.iter().any(|row| row.text == TextState::NotKept));
    }

    #[test]
    fn moved_note_resolves_by_created_stamp_and_ambiguous_created_is_reported()
    {
        let bytes = b"text";
        let archive = manifest(
            "old/post.md",
            "2026-12-13_1000--111111111111",
            "2026-12-13T10:00-0400",
            bytes,
            Some("2026-10-01T09:00-0400"),
        );
        let version = stored_from_manifest(&archive, bytes);
        let notes = [CurrentNote {
            path: "new/post.md".to_string(),
            created: Some("2026-10-01T09:00-0400".to_string()),
        }];
        assert!(
            matches!(resolve_note(&version, &notes), NoteResolution::Matched(path) if path == "new/post.md")
        );
        let notes = [
            notes[0].clone(),
            CurrentNote {
                path: "copy.md".to_string(),
                created: notes[0].created.clone(),
            },
        ];
        assert!(
            matches!(resolve_note(&version, &notes), NoteResolution::Ambiguous(paths) if paths.len() == 2)
        );
    }

    #[test]
    fn a_copy_of_a_note_does_not_take_over_its_history() {
        let temp = tempfile::tempdir().unwrap();
        let text =
            "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\nWords.\n";
        fs::write(temp.path().join("post.md"), text).unwrap();
        fs::write(temp.path().join("post_v2.md"), text).unwrap();
        let captured = "2026-12-13T10:00-0400";
        let archive = manifest(
            "post.md",
            &version_id(captured, text.as_bytes()),
            captured,
            text.as_bytes(),
            Some("2026-10-01"),
        );
        publish(temp.path(), &archive, text.as_bytes()).unwrap();

        let rows = |note: &str| {
            history_for_note(temp.path(), Path::new(note), text)
                .unwrap()
                .versions
                .len()
        };
        assert_eq!(rows("post.md"), 1);
        assert_eq!(rows("post_v2.md"), 0);
        // With the original gone, two notes still share the stamp.
        fs::remove_file(temp.path().join("post.md")).unwrap();
        fs::write(temp.path().join("post_v3.md"), text).unwrap();
        assert_eq!(rows("post_v2.md"), 0);
        // The only note left with the stamp is the moved one.
        fs::remove_file(temp.path().join("post_v3.md")).unwrap();
        assert_eq!(rows("post_v2.md"), 1);
    }

    #[test]
    fn notes_without_created_stay_path_bound() {
        let bytes = b"text";
        let archive = manifest(
            "old/post.md",
            "2026-12-13_1000--111111111111",
            "2026-12-13T10:00-0400",
            bytes,
            None,
        );
        let version = stored_from_manifest(&archive, bytes);
        let notes = [CurrentNote {
            path: "new/post.md".to_string(),
            created: None,
        }];
        assert!(matches!(
            resolve_note(&version, &notes),
            NoteResolution::Missing
        ));
    }
}
