//! Write-once prose text snapshots and the derived reading-copy history.

// The publish API is consumed by the following `snapshot_write` phase; this
// phase exposes and verifies the store before adding the writer command.
#![allow(dead_code)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Component, Path, PathBuf},
};

use chrono::{DateTime, FixedOffset, NaiveDateTime};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const STORE_ROOT: &str = ".bob/prose-snapshots";
const SCHEMA_VERSION: u8 = 1;
const SOURCE_STORE_ROOT: &str = ".bob/ref-sources/";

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
    pub(crate) reference: Option<String>,
    #[serde(skip)]
    sha256: Option<String>,
    #[serde(skip)]
    note: Option<String>,
    #[serde(skip)]
    pub(crate) bytes: Option<Vec<u8>>,
    #[serde(skip)]
    pub(crate) is_snapshot: bool,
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

/// Return the stable id component described by the archive contract.
pub(crate) fn version_id(note: &Path, captured: &str, bytes: &[u8]) -> String {
    let stem = note
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("prose");
    let minute = parse_timestamp(captured)
        .map(|time| time.format("%Y-%m-%d_%H%M").to_string())
        .unwrap_or_else(|| "1970-01-01_0000".to_string());
    format!("{stem}_{minute}--{}", &sha256_hex(bytes)[..12])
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
        id: version_id(note, &captured, bytes),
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

/// Minute-resolution capture time in the same configured zone as Bob's
/// authored `created` timestamps. This honors `BOB_NOW` for repeatable writes.
pub(crate) fn captured_now() -> String {
    crate::native::capture_project_note::format_captured_timestamp(
        crate::native::env::current_datetime(),
        crate::native::env::configured_timezone(),
    )
}

pub(crate) fn host_name() -> String {
    crate::native::vault_sync::hostname_slug()
}

/// Publish one version through a sibling `.tmp` directory, verifying the
/// bytes before the atomic rename. Published versions are never replaced.
pub(crate) fn publish(
    bob_dir: &Path,
    manifest: &SnapshotManifest,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    publish_with(bob_dir, manifest, bytes, |_| Ok(()))
}

fn publish_with(
    bob_dir: &Path,
    manifest: &SnapshotManifest,
    bytes: &[u8],
    mut checkpoint: impl FnMut(PublishStep) -> Result<(), String>,
) -> Result<PathBuf, String> {
    validate_manifest(manifest, bytes)?;
    let note = safe_relative(Path::new(&manifest.note))?;
    let stem = note
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "snapshot note path has no UTF-8 stem".to_string())?;
    let parent = bob_dir.join(STORE_ROOT).join(stem);
    fs::create_dir_all(&parent).map_err(|error| {
        format!("create snapshot store {}: {error}", parent.display())
    })?;
    let final_dir = parent.join(&manifest.id);
    if final_dir.exists() {
        return verify_existing(&final_dir, manifest, bytes);
    }

    let lock_path = parent.join(".write.lock");
    let _lock = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
    {
        Ok(file) => SnapshotLock {
            path: lock_path,
            _file: file,
        },
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(format!("snapshot store for {stem} is busy"));
        }
        Err(error) => return Err(format!("lock snapshot store: {error}")),
    };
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
            Ok(final_dir)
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

struct SnapshotLock {
    path: PathBuf,
    _file: File,
}

impl Drop for SnapshotLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn verify_existing(
    directory: &Path,
    manifest: &SnapshotManifest,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let existing = read_version_directory(directory);
    if existing.as_ref().is_some_and(|version| {
        version.row.sha256.as_deref() == Some(&manifest.sha256)
            && version.row.bytes.as_deref() == Some(bytes)
            && version.row.id == manifest.id
            && version.row.note.as_deref() == Some(&manifest.note)
    }) {
        Ok(directory.to_path_buf())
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
        let hashes = versions
            .iter()
            .filter_map(|version| version.row.sha256.clone())
            .collect::<BTreeSet<_>>();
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
            versions: combine_history(versions, matching_readings, &hashes),
        });
    }
    Ok(result)
}

pub(crate) fn history_for_note(
    bob_dir: &Path,
    note_path: &Path,
    note_text: &str,
) -> Result<SnapshotHistory, String> {
    if !super::post_outline::is_prose_note(note_path, note_text) {
        return Err(format!("{} is not a prose note", note_path.display()));
    }
    let current = CurrentNote {
        path: forward(note_path),
        created: note_created(note_text),
    };
    let stored = scan_stored_versions(bob_dir)?
        .into_iter()
        .filter(|version| {
            match resolve_note(version, std::slice::from_ref(&current)) {
                NoteResolution::Matched(path) => path == current.path,
                NoteResolution::Ambiguous(_) | NoteResolution::Missing => false,
            }
        })
        .collect::<Vec<_>>();
    let aliases = note_aliases(&current.path, &stored);
    let readings = scan_reading_copies(bob_dir)
        .into_iter()
        .filter(|reading| {
            aliases
                .iter()
                .any(|alias| reading_matches_note(reading, alias))
        })
        .collect::<Vec<_>>();
    let hashes = stored
        .iter()
        .filter_map(|version| version.row.sha256.clone())
        .collect::<BTreeSet<_>>();
    Ok(SnapshotHistory {
        note: current.path,
        versions: combine_history(stored, readings, &hashes),
    })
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
    let (captured, label, words, mode, note, note_created, expected) =
        match manifest {
            Some(manifest) => (
                manifest.captured,
                manifest.label,
                Some(manifest.words),
                Some(manifest.mode),
                Some(manifest.note),
                manifest.note_created,
                Some(manifest.sha256),
            ),
            None => (captured_from_id(&id), None, None, None, None, None, None),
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
        reference: None,
        sha256: if text == TextState::Kept { sha } else { None },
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
        reference: None,
        sha256: None,
        note: Some(note_stem.to_string()),
        bytes: None,
        is_snapshot: true,
    }
}

fn scan_reading_copies(bob_dir: &Path) -> Vec<ReadingCopy> {
    let ref_dir = crate::native::ref_library::configured_ref_dir(bob_dir);
    let mut paths = Vec::new();
    walk_markdown(&ref_dir, &mut paths);
    let mut readings = Vec::new();
    for path in paths {
        let Some(front) = read_yaml_frontmatter(&path) else {
            continue;
        };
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
                let code_path = bob_dir.join(pointer).with_file_name("code.json");
                fs::read(code_path).ok().and_then(|raw| {
                    serde_json::from_slice::<
                        crate::native::highlights_ref::source_store::StoredCatalog,
                    >(&raw)
                    .ok()
                })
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
            .or(note_from_front);
        let Some(source_note) = source_note else {
            continue;
        };
        let relative = path
            .strip_prefix(bob_dir)
            .map(forward)
            .unwrap_or_else(|_| forward(&path));
        readings.push(ReadingCopy {
            path: relative,
            source_note: Some(source_note),
            sha256: catalog
                .as_ref()
                .and_then(|catalog| catalog.source.source_note_sha256.clone()),
            captured: catalog
                .map(|catalog| catalog.captured_at)
                .or(created)
                .unwrap_or_default(),
        });
    }
    readings.sort_by(|left, right| {
        time_key(&left.captured)
            .cmp(&time_key(&right.captured))
            .then_with(|| left.path.cmp(&right.path))
    });
    readings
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
    _hashes: &BTreeSet<String>,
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
        reference: Some(reading.path),
        sha256: None,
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

fn read_yaml_frontmatter(path: &Path) -> Option<serde_yaml::Mapping> {
    let file = File::open(path).ok()?;
    let mut lines = BufReader::new(file).lines();
    let first = lines.next()?.ok()?;
    if first.trim_start_matches('\u{feff}').trim() != "---" {
        return None;
    }
    let mut body = String::new();
    for line in lines {
        let line = line.ok()?;
        if matches!(line.trim(), "---" | "...") {
            return serde_yaml::from_str::<serde_yaml::Value>(&body)
                .ok()?
                .as_mapping()
                .cloned();
        }
        body.push_str(&line);
        body.push('\n');
    }
    None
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

fn sha256_hex(bytes: &[u8]) -> String {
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
    let ignore = bob_dir.join(".gitignore");
    let attributes = bob_dir.join(".gitattributes");
    let ignore_line = "!/.bob/prose-snapshots/**/*.json";
    let attributes_line = ".bob/prose-snapshots/**/original.md -text";
    if !fs::read_to_string(&ignore).is_ok_and(|contents| {
        contents.lines().any(|line| line.trim() == ignore_line)
    }) {
        warnings.push(format!(
            "prose snapshots: missing vault .gitignore line `{ignore_line}`"
        ));
    }
    if !fs::read_to_string(&attributes).is_ok_and(|contents| {
        contents.lines().any(|line| line.trim() == attributes_line)
    }) {
        warnings.push(format!("prose snapshots: missing vault .gitattributes line `{attributes_line}`"));
    }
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

    fn stored(manifest: &SnapshotManifest, bytes: &[u8]) -> StoredVersion {
        let directory = Path::new("/unused").join(&manifest.id);
        let row = SnapshotVersion {
            id: manifest.id.clone(),
            ordinal: 0,
            captured: manifest.captured.clone(),
            label: manifest.label.clone(),
            words: Some(manifest.words),
            words_delta: None,
            mode: Some(manifest.mode),
            text: TextState::Kept,
            readings: Vec::new(),
            reference: None,
            sha256: Some(sha256_hex(bytes)),
            note: Some(manifest.note.clone()),
            bytes: Some(bytes.to_vec()),
            is_snapshot: true,
        };
        let _ = directory;
        StoredVersion {
            row,
            note_created: manifest.note_created.clone(),
            folder_fallback: false,
        }
    }

    #[test]
    fn publishes_verifies_reads_and_never_replaces_a_version() {
        let temp = tempfile::tempdir().unwrap();
        let text = b"# One\r\nExact bytes\r\n";
        let manifest = manifest(
            "post.md",
            &format!("post_2026-12-13_2012--{}", &sha256_hex(text)[..12]),
            "2026-12-13T20:12-0400",
            text,
            None,
        );
        let path = publish(temp.path(), &manifest, text).unwrap();
        assert_eq!(fs::read(path.join("original.md")).unwrap(), text);
        assert_eq!(publish(temp.path(), &manifest, text).unwrap(), path);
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
                &format!("post_2026-12-13_2012--{}", &sha256_hex(text)[..12]),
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
    fn history_is_independent_of_host_sync_order_and_attaches_to_latest_prior_match(
    ) {
        let a = b"same text";
        let b = b"other text";
        let v1 = manifest(
            "post.md",
            "post_2026-12-13_0800--111111111111",
            "2026-12-13T08:00-0400",
            a,
            None,
        );
        let v2 = manifest(
            "post.md",
            "post_2026-12-13_0900--222222222222",
            "2026-12-13T09:00-0400",
            b,
            None,
        );
        let v3 = manifest(
            "post.md",
            "post_2026-12-13_1000--333333333333",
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
            vec![stored(&v2, b), stored(&v1, a), stored(&v3, a)],
            vec![reading.clone()],
            &BTreeSet::new(),
        );
        let second = combine_history(
            vec![stored(&v3, a), stored(&v1, a), stored(&v2, b)],
            vec![reading],
            &BTreeSet::new(),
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
            "post_2026-12-13_1000--111111111111",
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
            vec![stored(&future, text)],
            vec![reading.clone()],
            &BTreeSet::new(),
        );
        assert_eq!(attached[0].readings.len(), 1);
        let intervening = manifest(
            "post.md",
            "post_2026-12-13_0930--222222222222",
            "2026-12-13T09:30-0400",
            b"other",
            None,
        );
        let detached = combine_history(
            vec![stored(&future, text), stored(&intervening, b"other")],
            vec![reading.clone()],
            &BTreeSet::new(),
        );
        assert!(detached.iter().any(|row| row.text == TextState::NotKept));
        let intervening_reading = ReadingCopy {
            path: "ref/notes/middle.md".to_string(),
            source_note: Some("post".to_string()),
            sha256: Some(sha256_hex(b"middle")),
            captured: "2026-12-13T09:30-0400".to_string(),
        };
        let detached = combine_history(
            vec![stored(&future, text)],
            vec![reading, intervening_reading],
            &BTreeSet::new(),
        );
        assert!(detached.iter().any(|row| row.text == TextState::NotKept));
    }

    #[test]
    fn moved_note_resolves_by_created_stamp_and_ambiguous_created_is_reported()
    {
        let bytes = b"text";
        let archive = manifest(
            "old/post.md",
            "post_2026-12-13_1000--111111111111",
            "2026-12-13T10:00-0400",
            bytes,
            Some("2026-10-01T09:00-0400"),
        );
        let version = stored(&archive, bytes);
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
    fn notes_without_created_stay_path_bound() {
        let bytes = b"text";
        let archive = manifest(
            "old/post.md",
            "post_2026-12-13_1000--111111111111",
            "2026-12-13T10:00-0400",
            bytes,
            None,
        );
        let version = stored(&archive, bytes);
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
