//! Write-once prose text snapshots and the derived reading-copy history.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

use chrono::{DateTime, FixedOffset, NaiveDateTime};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const STORE_ROOT: &str = ".bob/prose-snapshots";
const SCHEMA_VERSION: u8 = 1;
const SOURCE_STORE_ROOT: &str = ".bob/ref-sources/";
/// How long a second writer waits for another one to finish publishing.
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// The vault Git rules the store needs, so a version syncs byte for byte.
const IGNORE_RULE: &str = "!/.bob/prose-snapshots/**/*.json";
const ATTRIBUTES_RULE: &str = ".bob/prose-snapshots/**/original.md -text";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SnapshotMode {
    Reading,
    MarkdownOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SnapshotManifest {
    pub(crate) schema_version: u8,
    pub(crate) id: String,
    pub(crate) note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) note_created: Option<String>,
    pub(crate) captured: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    pub(crate) words: usize,
    pub(crate) sha256: String,
    pub(crate) host: String,
    pub(crate) mode: SnapshotMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) recovered: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TextState {
    Kept,
    Damaged,
    NotKept,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapshotHealth {
    pub(crate) damaged: Vec<String>,
    pub(crate) unattached: Vec<String>,
    pub(crate) ambiguous: Vec<(String, Vec<String>)>,
    pub(crate) staging: Vec<String>,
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
pub(crate) fn version_id(captured: &str, bytes: &[u8]) -> String {
    let minute = parse_timestamp(captured)
        .map(|time| time.format("%Y-%m-%d_%H%M").to_string())
        .unwrap_or_else(|| "1970-01-01_0000".to_string());
    format!("{minute}--{}", &sha256_hex(bytes)[..12])
}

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
    SnapshotManifest {
        schema_version: SCHEMA_VERSION,
        id: version_id(&captured, bytes),
        note: forward(note),
        note_created,
        captured,
        label,
        words,
        sha256: sha256_hex(bytes),
        host,
        mode,
        recovered: None,
    }
}

/// Capture time to the second, in the same configured zone as Bob's authored
/// `created` timestamps. Seconds keep two versions of one minute in the order
/// they were kept. This honors `BOB_NOW` for repeatable writes.
pub(crate) fn captured_now() -> String {
    crate::native::capture_project_note::format_timestamp_with_format(
        crate::native::env::current_datetime(),
        crate::native::env::configured_timezone(),
        "%Y-%m-%dT%H:%M:%S%z",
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

pub(crate) fn host_name() -> String {
    crate::native::vault_sync::hostname_slug()
}

/// A published version and whether this call made it. An identical version
/// that already exists is success, not a second copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Published {
    pub(crate) directory: PathBuf,
    pub(crate) created: bool,
}

/// A version's folder, relative to the vault, for people to read.
pub(crate) fn shown_directory(note: &str, id: &str) -> String {
    let stem = Path::new(note)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    format!("{STORE_ROOT}/{stem}/{id}")
}

/// The one store folder that holds a note's versions, named after its stem.
fn note_store(bob_dir: &Path, note: &str) -> Result<PathBuf, String> {
    let note = safe_relative(Path::new(note))?;
    let stem = note
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "snapshot note path has no UTF-8 stem".to_string())?;
    Ok(bob_dir.join(STORE_ROOT).join(stem))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LockError {
    /// Another writer still holds the note's store after the wait.
    Busy(String),
    Failed(String),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy(message) | Self::Failed(message) => {
                formatter.write_str(message)
            }
        }
    }
}

/// Serialize "check the latest version, then publish" for one note. The lock
/// is an OS file lock, so a killed process never leaves it held. It is short:
/// nothing renders while it is taken.
pub(crate) fn lock_note(
    bob_dir: &Path,
    note: &str,
) -> Result<SnapshotLock, LockError> {
    lock_note_waiting(bob_dir, note, LOCK_WAIT)
}

/// Keep only one reading-copy render active for a version on this host.
/// This lock lives in bob-cli's machine-local state, never in the synced
/// write-once archive.
pub(crate) fn lock_reading(
    bob_dir: &Path,
    note: &str,
    id: &str,
) -> Result<SnapshotLock, LockError> {
    let vault = bob_dir.canonicalize().map_err(|error| {
        LockError::Failed(format!("resolve vault for reading lock: {error}"))
    })?;
    let identity = format!("{}\0{note}\0{id}", vault.display());
    let digest = hex::encode(Sha256::digest(identity.as_bytes()));
    let directory =
        crate::native::env::bob_cli_state_dir().join("prose-snapshot-readings");
    let file = crate::native::env::create_state_lock_file(
        &directory,
        &format!("{digest}.lock"),
    )
    .map_err(|error| {
        LockError::Failed(format!("open reading-copy lock: {error}"))
    })?;
    match file.try_lock_exclusive() {
        Ok(()) => Ok(SnapshotLock { _file: file }),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            Err(LockError::Busy(format!(
                "reading copy for {id} is already being made on this host"
            )))
        }
        Err(error) => Err(LockError::Failed(format!(
            "lock reading copy for {id}: {error}"
        ))),
    }
}

fn lock_note_waiting(
    bob_dir: &Path,
    note: &str,
    wait: Duration,
) -> Result<SnapshotLock, LockError> {
    let failed = |error: std::io::Error| {
        LockError::Failed(format!("lock snapshot store: {error}"))
    };
    let parent = note_store(bob_dir, note).map_err(LockError::Failed)?;
    fs::create_dir_all(&parent).map_err(failed)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(parent.join(".write.lock"))
        .map_err(failed)?;
    let started = Instant::now();
    loop {
        match file.try_lock_exclusive() {
            Ok(()) => return Ok(SnapshotLock { _file: file }),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() >= wait {
                    return Err(LockError::Busy(format!(
                        "snapshot store {} is busy",
                        parent.display()
                    )));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(failed(error)),
        }
    }
}

/// Publish one version through a sibling `.tmp` directory, verifying the
/// bytes before the atomic rename. Published versions are never replaced.
/// Hold [`lock_note`] across "check the latest version, then publish".
pub(crate) fn publish(
    bob_dir: &Path,
    manifest: &SnapshotManifest,
    bytes: &[u8],
) -> Result<Published, String> {
    publish_with(bob_dir, manifest, bytes, |_| Ok(()))
}

fn publish_with(
    bob_dir: &Path,
    manifest: &SnapshotManifest,
    bytes: &[u8],
    mut checkpoint: impl FnMut(PublishStep) -> Result<(), String>,
) -> Result<Published, String> {
    validate_manifest(manifest, bytes)?;
    let parent = note_store(bob_dir, &manifest.note)?;
    fs::create_dir_all(&parent).map_err(|error| {
        format!("create snapshot store {}: {error}", parent.display())
    })?;
    let final_dir = parent.join(&manifest.id);
    if final_dir.exists() {
        return verify_existing(&final_dir, manifest, bytes);
    }

    let temp_dir =
        parent.join(format!("{}.{}.tmp", manifest.id, std::process::id()));
    fs::create_dir(&temp_dir).map_err(|error| {
        format!(
            "create snapshot staging directory {}: {error}",
            temp_dir.display()
        )
    })?;
    checkpoint(PublishStep::Directory)?;

    let original_path = temp_dir.join("original.md");
    write_synced(&original_path, bytes).map_err(|error| {
        format!("write snapshot text {}: {error}", original_path.display())
    })?;
    checkpoint(PublishStep::Text)?;

    let manifest_path = temp_dir.join("snapshot.json");
    let encoded = serde_json::to_vec_pretty(manifest)
        .map_err(|error| format!("encode snapshot manifest: {error}"))?;
    write_synced(&manifest_path, &encoded).map_err(|error| {
        format!(
            "write snapshot manifest {}: {error}",
            manifest_path.display()
        )
    })?;
    checkpoint(PublishStep::Manifest)?;

    sync_directory(&temp_dir)
        .map_err(|error| format!("sync snapshot staging directory: {error}"))?;
    checkpoint(PublishStep::Synced)?;

    let readback = fs::read(&original_path)
        .map_err(|error| format!("read back snapshot text: {error}"))?;
    let read_manifest = fs::read(&manifest_path)
        .map_err(|error| format!("read back snapshot manifest: {error}"))?;
    let decoded: SnapshotManifest = serde_json::from_slice(&read_manifest)
        .map_err(|error| format!("read back snapshot manifest: {error}"))?;
    if readback != bytes
        || sha256_hex(&readback) != manifest.sha256
        || decoded != *manifest
    {
        return Err(
            "snapshot read-back did not match the requested bytes and manifest"
                .to_string(),
        );
    }
    checkpoint(PublishStep::Verified)?;

    match fs::rename(&temp_dir, &final_dir) {
        Ok(()) => {
            sync_directory(&parent).map_err(|error| {
                format!("sync snapshot store directory: {error}")
            })?;
            Ok(Published {
                directory: final_dir,
                created: true,
            })
        }
        Err(_error) if final_dir.exists() => {
            verify_existing(&final_dir, manifest, bytes)
        }
        Err(error) => {
            Err(format!("publish snapshot {}: {error}", final_dir.display()))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PublishStep {
    Directory,
    Text,
    Manifest,
    Synced,
    Verified,
}

/// Held while one writer checks the latest version and publishes. Closing the
/// file releases the OS lock.
pub(crate) struct SnapshotLock {
    _file: File,
}

fn verify_existing(
    directory: &Path,
    manifest: &SnapshotManifest,
    bytes: &[u8],
) -> Result<Published, String> {
    let existing = read_version_directory(directory);
    if existing.as_ref().is_some_and(|version| {
        version.row.sha256.as_deref() == Some(&manifest.sha256)
            && version.row.bytes.as_deref() == Some(bytes)
            && version.row.id == manifest.id
            && version.row.note.as_deref() == Some(&manifest.note)
    }) {
        Ok(Published {
            directory: directory.to_path_buf(),
            created: false,
        })
    } else {
        Err(format!(
            "snapshot {} already exists with different or damaged content",
            manifest.id
        ))
    }
}

fn validate_manifest(
    manifest: &SnapshotManifest,
    bytes: &[u8],
) -> Result<(), String> {
    if manifest.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "unsupported prose snapshot schema {}",
            manifest.schema_version
        ));
    }
    let note = safe_relative(Path::new(&manifest.note))?;
    if note.extension().and_then(|value| value.to_str()) != Some("md") {
        return Err("snapshot note must be a Markdown path".to_string());
    }
    if manifest.id.is_empty()
        || manifest.id.contains('/')
        || manifest.id.contains('\\')
        || manifest.id.ends_with(".tmp")
    {
        return Err("snapshot id is not a safe directory name".to_string());
    }
    let digest = sha256_hex(bytes);
    if manifest.sha256 != digest || !manifest.id.ends_with(&digest[..12]) {
        return Err("snapshot manifest digest does not match its text and id"
            .to_string());
    }
    Ok(())
}

fn safe_relative(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir
                    | Component::RootDir
                    | Component::Prefix(_)
            )
        })
    {
        return Err("snapshot note path must be vault-relative".to_string());
    }
    Ok(path.to_path_buf())
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file =
        OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn sync_directory(path: &Path) -> std::io::Result<()> {
    File::open(path)?.sync_all()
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

fn scan_stored_versions(bob_dir: &Path) -> Result<Vec<StoredVersion>, String> {
    let root = bob_dir.join(STORE_ROOT);
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Vec::new())
        }
        Err(error) => {
            return Err(format!(
                "read snapshot store {}: {error}",
                root.display()
            ))
        }
    };
    let mut result = Vec::new();
    for note_entry in entries {
        let note_entry = note_entry
            .map_err(|error| format!("read snapshot store entry: {error}"))?;
        if !note_entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_dir()
        {
            continue;
        }
        let versions = fs::read_dir(note_entry.path()).map_err(|error| {
            format!(
                "read snapshot directory {}: {error}",
                note_entry.path().display()
            )
        })?;
        for version_entry in versions {
            let version_entry =
                version_entry.map_err(|error| error.to_string())?;
            if !version_entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                continue;
            }
            let name = version_entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".tmp") || name == ".write.lock" {
                continue;
            }
            if let Some(version) = read_version_directory(&version_entry.path())
            {
                result.push(version);
            } else {
                // An unreadable directory still has a stable visible row.
                result.push(StoredVersion {
                    row: inferred_damaged_row(
                        &note_entry.file_name().to_string_lossy(),
                        &name,
                    ),
                    note_created: None,
                    folder_fallback: true,
                });
            }
        }
    }
    result.sort_by(|left, right| row_order(&left.row, &right.row));
    Ok(result)
}

fn read_version_directory(directory: &Path) -> Option<StoredVersion> {
    let id = directory.file_name()?.to_str()?.to_string();
    let manifest_path = directory.join("snapshot.json");
    let original_path = directory.join("original.md");
    let bytes = fs::read(&original_path).ok();
    let manifest = fs::read(&manifest_path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<SnapshotManifest>(&raw).ok());
    let folder_fallback = manifest.is_none();
    let (captured, label, words, mode, host, note, note_created, expected) =
        match manifest {
            Some(manifest) => (
                manifest.captured,
                manifest.label,
                Some(manifest.words),
                Some(manifest.mode),
                Some(manifest.host),
                Some(manifest.note),
                manifest.note_created,
                Some(manifest.sha256),
            ),
            None => (
                captured_from_id(&id),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
        };
    let sha = bytes.as_deref().map(sha256_hex);
    let expected_path_hash = id.rsplit_once("--").map(|(_, hash)| hash);
    let text = match (sha.as_deref(), expected.as_deref(), expected_path_hash) {
        (Some(actual), Some(expected), Some(path_hash))
            if actual == expected && expected.starts_with(path_hash) =>
        {
            TextState::Kept
        }
        (Some(actual), None, Some(path_hash))
            if actual.starts_with(path_hash) =>
        {
            TextState::Kept
        }
        _ => TextState::Damaged,
    };
    let row = SnapshotVersion {
        id,
        ordinal: 0,
        captured,
        label,
        words,
        words_delta: None,
        mode,
        text,
        readings: Vec::new(),
        pending: None,
        reference: None,
        sha256: if text == TextState::Kept { sha } else { None },
        host,
        note: note.or_else(|| Some(note_entry_stem(directory))),
        bytes: if text == TextState::Kept { bytes } else { None },
        is_snapshot: true,
    };
    Some(StoredVersion {
        row,
        note_created,
        folder_fallback,
    })
}

fn note_entry_stem(directory: &Path) -> String {
    directory
        .parent()
        .and_then(Path::file_name)
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_string()
}

fn inferred_damaged_row(note_stem: &str, id: &str) -> SnapshotVersion {
    SnapshotVersion {
        id: id.to_string(),
        ordinal: 0,
        captured: captured_from_id(id),
        label: None,
        words: None,
        words_delta: None,
        mode: None,
        text: TextState::Damaged,
        readings: Vec::new(),
        pending: None,
        reference: None,
        sha256: None,
        host: None,
        note: Some(note_stem.to_string()),
        bytes: None,
        is_snapshot: true,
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

fn time_key(value: &str) -> i64 {
    parse_timestamp(value)
        .map(|time| time.timestamp())
        .unwrap_or_else(|| {
            parse_capture_naive(value)
                .map(|time| time.and_utc().timestamp())
                .unwrap_or(0)
        })
}

fn parse_timestamp(value: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .or_else(|| DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M%z").ok())
        .or_else(|| DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%z").ok())
}

fn parse_capture_naive(value: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M")
        .ok()
        .or_else(|| {
            NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S").ok()
        })
}

fn captured_from_id(id: &str) -> String {
    let prefix = id.rsplit_once("--").map(|(prefix, _)| prefix).unwrap_or(id);
    let Some(suffix) = prefix.get(prefix.len().saturating_sub(15)..) else {
        return String::new();
    };
    let parsed = NaiveDateTime::parse_from_str(suffix, "%Y-%m-%d_%H%M").ok();
    parsed
        .map(|value| value.format("%Y-%m-%dT%H:%M").to_string())
        .unwrap_or_default()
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

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(crate) fn inspect(bob_dir: &Path) -> SnapshotHealth {
    let root = bob_dir.join(STORE_ROOT);
    let notes = current_prose_notes(bob_dir).unwrap_or_default();
    let mut health = SnapshotHealth {
        damaged: Vec::new(),
        unattached: Vec::new(),
        ambiguous: Vec::new(),
        staging: Vec::new(),
    };
    let mut stack = vec![root.clone()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && name.ends_with(".tmp") {
                let relative = path.strip_prefix(bob_dir).unwrap_or(&path);
                health.staging.push(forward(relative));
            } else if kind.is_dir() {
                stack.push(path);
            }
        }
    }
    if let Ok(versions) = scan_stored_versions(bob_dir) {
        for version in versions {
            if version.row.text == TextState::Damaged {
                health.damaged.push(version.row.id.clone());
            }
            match resolve_note(&version, &notes) {
                NoteResolution::Matched(_) => {}
                NoteResolution::Missing => {
                    health.unattached.push(version.row.id.clone())
                }
                NoteResolution::Ambiguous(paths) => {
                    health.ambiguous.push((version.row.id.clone(), paths))
                }
            }
        }
    }
    health.damaged.sort();
    health.unattached.sort();
    health.ambiguous.sort_by(|left, right| left.0.cmp(&right.0));
    health.staging.sort();
    health
}

pub(crate) fn append_doctor_rows(bob_dir: &Path, warnings: &mut Vec<String>) {
    let health = inspect(bob_dir);
    if !health.damaged.is_empty() {
        warnings.push(format!(
            "prose snapshots: {} damaged text version(s): {}",
            health.damaged.len(),
            health.damaged.join(", ")
        ));
    }
    if !health.unattached.is_empty() {
        warnings.push(format!(
            "prose snapshots: {} unattached version(s): {}",
            health.unattached.len(),
            health.unattached.join(", ")
        ));
    }
    if !health.ambiguous.is_empty() {
        warnings.push(format!(
            "prose snapshots: {} ambiguous version(s): {}",
            health.ambiguous.len(),
            health
                .ambiguous
                .iter()
                .map(|(id, paths)| format!("{id} → {}", paths.join(" / ")))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !health.staging.is_empty() {
        warnings.push(format!(
            "prose snapshots: {} leftover staging folder(s): {}",
            health.staging.len(),
            health.staging.join(", ")
        ));
    }
    warnings.extend(
        missing_git_rules(bob_dir)
            .into_iter()
            .map(|warning| format!("prose snapshots: {warning}")),
    );
}

/// The vault Git rules that are missing, each naming the exact line to add.
/// Without them a version stays on this host or its text changes in Git.
pub(crate) fn missing_git_rules(bob_dir: &Path) -> Vec<String> {
    let has_line = |file: &str, rule: &str| {
        fs::read_to_string(bob_dir.join(file)).is_ok_and(|contents| {
            contents.lines().any(|line| line.trim() == rule)
        })
    };
    [
        (".gitignore", IGNORE_RULE),
        (".gitattributes", ATTRIBUTES_RULE),
    ]
    .into_iter()
    .filter(|(file, rule)| !has_line(file, rule))
    .map(|(file, rule)| format!("missing vault {file} line `{rule}`"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
    fn publishes_verifies_reads_and_never_replaces_a_version() {
        let temp = tempfile::tempdir().unwrap();
        let text = b"# One\r\nExact bytes\r\n";
        let manifest = manifest(
            "post.md",
            &format!("2026-12-13_2012--{}", &sha256_hex(text)[..12]),
            "2026-12-13T20:12-0400",
            text,
            None,
        );
        let first = publish(temp.path(), &manifest, text).unwrap();
        assert!(first.created);
        assert_eq!(
            fs::read(first.directory.join("original.md")).unwrap(),
            text
        );
        let again = publish(temp.path(), &manifest, text).unwrap();
        assert!(!again.created);
        assert_eq!(again.directory, first.directory);
        assert!(publish(temp.path(), &manifest, b"changed").is_err());
    }

    #[test]
    fn capture_timestamp_honors_bob_now() {
        let _guard = crate::native::env::TestEnvGuard::set(&[(
            "BOB_NOW",
            Some(OsStr::new("2026-12-13 20:12:00")),
        )]);
        assert!(captured_now().starts_with("2026-12-13T20:12"));
    }

    #[test]
    fn every_interrupted_publish_step_leaves_no_visible_version() {
        for stop_after in 0..5 {
            let temp = tempfile::tempdir().unwrap();
            let text = b"# saved";
            let manifest = manifest(
                "post.md",
                &format!("2026-12-13_2012--{}", &sha256_hex(text)[..12]),
                "2026-12-13T20:12-0400",
                text,
                None,
            );
            let calls = AtomicUsize::new(0);
            let result = publish_with(temp.path(), &manifest, text, |_| {
                let index = calls.fetch_add(1, Ordering::SeqCst);
                if index == stop_after {
                    Err("simulated process stop".to_string())
                } else {
                    Ok(())
                }
            });
            assert!(result.is_err());
            let note_store = temp.path().join(STORE_ROOT).join("post");
            assert!(!note_store.join(&manifest.id).exists());
            assert!(fs::read_dir(note_store).unwrap().flatten().any(|entry| {
                entry.file_name().to_string_lossy().ends_with(".tmp")
            }));
        }
    }

    #[test]
    fn text_that_reads_back_differently_is_never_published() {
        let temp = tempfile::tempdir().unwrap();
        let text = b"# saved";
        let manifest = manifest(
            "post.md",
            &format!("2026-12-13_2012--{}", &sha256_hex(text)[..12]),
            "2026-12-13T20:12-0400",
            text,
            None,
        );
        let note_store = temp.path().join(STORE_ROOT).join("post");
        let staged = note_store.join(format!(
            "{}.{}.tmp",
            manifest.id,
            std::process::id()
        ));
        let mut verified = false;
        let error = publish_with(temp.path(), &manifest, text, |step| {
            // The last step before the read-back.
            if step == PublishStep::Synced {
                fs::write(staged.join("original.md"), b"# saveD").unwrap();
            }
            verified |= step == PublishStep::Verified;
            Ok(())
        })
        .unwrap_err();
        assert!(error.contains("read-back did not match"), "{error}");
        assert!(!verified);
        assert!(!note_store.join(&manifest.id).exists());
        assert!(scan_stored_versions(temp.path()).unwrap().is_empty());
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
    fn a_held_store_lock_reports_busy_and_a_leftover_file_does_not() {
        let temp = tempfile::tempdir().unwrap();
        let held = lock_note(temp.path(), "post.md").unwrap();
        let busy = lock_note_waiting(
            temp.path(),
            "post.md",
            Duration::from_millis(20),
        );
        assert!(matches!(busy, Err(LockError::Busy(_))));
        drop(held);
        // The lock file stays behind, as it would after a kill.
        assert!(temp
            .path()
            .join(STORE_ROOT)
            .join("post/.write.lock")
            .exists());
        lock_note(temp.path(), "post.md").unwrap();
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
