//! Vault-resident GKeep import history.
//!
//! `pull` no longer emits `%%gkeep:…%%` markers. Import evidence lives in
//! versioned JSON files under `.bob/gkeep/imports/<transaction-id>.json`
//! inside the vault, so vault Git sync carries history between hosts with
//! no local state. Legacy markers remain compatibility inputs.
//!
//! Schema v1: one file per task-write batch with a shared transaction id
//! and vault-relative destination, per-entry `prepared`/`verified`
//! states, before/after file SHA-256 values, and baseline occurrence
//! counts for identical-rendering verification. Prepared entries hold the
//! intended task block; verified receipts are compact (ids, fingerprints,
//! source URLs, original paths, initial block digests, destination
//! digest) with the intended text removed. Completed entries never change
//! and fully completed files are immutable once committed.
//!
//! `attachments` names every Keep attachment the import settled, with the
//! vault copy when bob made one. It is optional: a receipt without it is an
//! older import that cannot say which attachments it saw.
//!
//! `handoff` marks a task `bob gkeep sync` wrote for an agent. It is in the
//! prepared record already, so a crash can never leave an armed task that
//! no receipt knows. Older versions of bob ignore it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::render::encode_source_url;
use crate::native::{
    capture_block_ids::is_valid_block_id,
    collect_done::trailing_block_id_in_line, vault_git::IgnoreQuiet,
};

/// Import-store schema version.
pub(super) const SCHEMA_VERSION: u32 = 1;

/// Vault-relative import-store directory.
pub(super) const IMPORTS_DIR: &str = ".bob/gkeep/imports";

/// Opens the transaction id of a `migrate-tasks` batch.
pub(super) const MIGRATION_PREFIX: &str = "mt-";

/// Every store file with its path.
pub(super) type Store = Vec<(PathBuf, TransactionFile)>;

/// Per-entry state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum EntryState {
    Prepared,
    Verified,
}

/// One Keep attachment an import settled: copied, or left in Keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ReceiptAttachment {
    /// The Keep attachment id.
    pub(super) id: String,
    /// The vault-relative copy; absent when the attachment stayed in Keep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) path: Option<String>,
    /// SHA-256 of that copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sha256: Option<String>,
}

impl ReceiptAttachment {
    /// The copy's path and hash, when bob made one.
    pub(super) fn copy(&self) -> Option<(&str, &str)> {
        Some((self.path.as_deref()?, self.sha256.as_deref()?))
    }

    /// Whether the copy, if any, still holds the bytes bob saved.
    fn is_intact(&self, bob_dir: &Path) -> bool {
        self.copy().is_none_or(|(path, sha256)| {
            crate::native::capture_clip::hash_file(&bob_dir.join(path))
                .is_ok_and(|(_, actual)| actual == sha256)
        })
    }
}

/// The armed task `bob gkeep sync` wrote for a note's agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Handoff {
    /// The task's block ID, which names it wherever it moves.
    pub(super) block_id: String,
    /// The machine whose agent the task is for.
    pub(super) machine: String,
    /// When the task was written, in UTC.
    pub(super) at: String,
}

/// What tells a handed-over task from every other line in the vault, wherever
/// it moves: its block ID, with the note's 💡 link on the same line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TaskKey<'a> {
    block_id: &'a str,
    link: String,
}

impl TaskKey<'_> {
    pub(super) fn is_on(&self, line: &str) -> bool {
        line.contains(&self.link)
            && trailing_block_id_in_line(line).as_deref() == Some(self.block_id)
    }
}

/// One import entry: prepared (with intended block) or verified receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ImportEntry {
    pub(super) id: String,
    pub(super) fp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) url: Option<String>,
    /// Vault-relative destination at import time (e.g. `gkeep_inbox.md`).
    pub(super) path: String,
    /// Digest of the rendered marker-free block at prepare time.
    pub(super) block_digest: String,
    /// Intended marker-free block; `None` once verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) intended: Option<String>,
    pub(super) state: EntryState,
    /// SHA-256 of the destination file after the verified write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) dest_digest: Option<String>,
    /// Every attachment the import settled; absent on older imports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) attachments: Option<Vec<ReceiptAttachment>>,
    /// Set when the task was written for an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) handoff: Option<Handoff>,
}

impl ImportEntry {
    /// How to find the task this entry handed over. `None` for any other
    /// import, and for a note without a URL.
    pub(super) fn task_key(&self) -> Option<TaskKey<'_>> {
        Some(TaskKey {
            block_id: &self.handoff.as_ref()?.block_id,
            link: format!("]({} ", encode_source_url(self.url.as_ref()?)),
        })
    }

    /// The vault copies this import made, as `(path, sha256)`.
    pub(super) fn copies(&self) -> impl Iterator<Item = (&str, &str)> {
        self.attachments
            .iter()
            .flatten()
            .filter_map(ReceiptAttachment::copy)
    }

    /// Whether every picture this import copied still holds its bytes.
    pub(super) fn copies_are_intact(&self, bob_dir: &Path) -> bool {
        self.attachments
            .iter()
            .flatten()
            .all(|attachment| attachment.is_intact(bob_dir))
    }

    /// Turn a prepared entry into a compact verified receipt.
    pub(super) fn finalize(&mut self, dest_digest: &str) {
        self.state = EntryState::Verified;
        self.intended = None;
        self.dest_digest = Some(dest_digest.to_string());
    }

    /// Drop attachments whose vault copy is gone or changed, so the planner
    /// sees an unlisted attachment and imports it again. Returns whether
    /// any was dropped.
    pub(super) fn forget_lost_copies(&mut self, bob_dir: &Path) -> bool {
        let Some(attachments) = self.attachments.as_mut() else {
            return false;
        };
        let before = attachments.len();
        attachments.retain(|attachment| attachment.is_intact(bob_dir));
        attachments.len() != before
    }
}

/// One batch file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct TransactionFile {
    pub(super) schema_version: u32,
    pub(super) transaction_id: String,
    /// Vault-relative destination (e.g. `gkeep_inbox.md`).
    pub(super) destination: String,
    /// Hex SHA-256 of the destination before the batch.
    pub(super) before_sha256: String,
    /// Hex SHA-256 of the intended destination after the batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) after_sha256: Option<String>,
    /// Baseline task-boundary occurrence counts by block digest.
    #[serde(default)]
    pub(super) baseline_counts: BTreeMap<String, usize>,
    pub(super) entries: Vec<ImportEntry>,
}

impl TransactionFile {
    /// Whether `migrate-tasks` wrote this batch. It rewrites tasks a note
    /// already has; a pull adds new ones.
    pub(super) fn is_migration(&self) -> bool {
        self.transaction_id.starts_with(MIGRATION_PREFIX)
    }
}

/// Actionable import-store failure.
#[derive(Debug, Clone)]
pub(super) struct ImportsError {
    pub(super) message: String,
}

impl ImportsError {
    fn new(message: String) -> Self {
        Self { message }
    }
}

impl std::fmt::Display for ImportsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl From<ImportsError> for io::Error {
    fn from(error: ImportsError) -> io::Error {
        io::Error::other(error.message)
    }
}

/// Vault store directory.
pub(super) fn imports_dir(bob_dir: &Path) -> PathBuf {
    bob_dir.join(IMPORTS_DIR)
}

/// Unique transaction id per batch: nanos + pid + counter.
pub(super) fn new_transaction_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut hasher = Sha256::new();
    hasher.update(format!("{nanos}-{pid}-{count}").as_bytes());
    hex::encode(hasher.finalize())[..16].to_string()
}

/// Hex SHA-256 of bytes.
pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Digest of a rendered marker-free block (LF-normalized).
pub(super) fn block_digest(markdown: &str) -> String {
    sha256_hex(markdown.replace("\r\n", "\n").as_bytes())
}

/// Validate a vault-relative path: non-empty, relative, no `..`, no
/// absolute, no symlink escape via components.
fn validate_relative_path(value: &str) -> Result<String, ImportsError> {
    if value.trim().is_empty() {
        return Err(ImportsError::new(
            "import record has an empty path; repair or remove the file before pulling"
                .to_string(),
        ));
    }
    let path = Path::new(value);
    if path.is_absolute() {
        return Err(ImportsError::new(format!(
            "import record escapes the vault: `{value}` is absolute; repair or remove the file before pulling"
        )));
    }
    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir => {}
            _ => {
                return Err(ImportsError::new(format!(
                    "import record escapes the vault: `{value}` leaves the vault; repair or remove the file before pulling"
                )));
            }
        }
    }
    // Normalized forward-slash form for comparison.
    Ok(value.replace('\\', "/"))
}

fn validate_hex_digest(value: &str, what: &str) -> Result<(), ImportsError> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ImportsError::new(format!(
            "import record has an invalid {what} `{value}`; repair or remove the file before pulling"
        )));
    }
    Ok(())
}

fn validate_fp(value: &str) -> Result<(), ImportsError> {
    if value.len() != 12
        || !value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(ImportsError::new(format!(
            "import record has an invalid fingerprint `{value}`; repair or remove the file before pulling"
        )));
    }
    Ok(())
}

/// Validate one loaded transaction file.
fn validate_transaction(
    file: &TransactionFile,
    source: &Path,
) -> Result<(), ImportsError> {
    if file.schema_version != SCHEMA_VERSION {
        return Err(ImportsError::new(format!(
            "unsupported import-store version {} in {}; upgrade bob before pulling",
            file.schema_version,
            source.display()
        )));
    }
    if file.transaction_id.trim().is_empty() {
        return Err(ImportsError::new(format!(
            "import record {} has an empty transaction id; repair or remove the file before pulling",
            source.display()
        )));
    }
    validate_relative_path(&file.destination).map(|_| ())?;
    validate_hex_digest(&file.before_sha256, "before_sha256")?;
    if let Some(after) = file.after_sha256.as_deref() {
        validate_hex_digest(after, "after_sha256")?;
    }
    if file.entries.is_empty() {
        return Err(ImportsError::new(format!(
            "import record {} has no entries; repair or remove the file before pulling",
            source.display()
        )));
    }
    for entry in &file.entries {
        if entry.id.trim().is_empty() {
            return Err(ImportsError::new(format!(
                "import record {} has an empty Keep id; repair or remove the file before pulling",
                source.display()
            )));
        }
        validate_fp(&entry.fp)?;
        validate_relative_path(&entry.path).map(|_| ())?;
        validate_hex_digest(&entry.block_digest, "block_digest")?;
        for attachment in entry.attachments.iter().flatten() {
            if attachment.id.trim().is_empty() {
                return Err(ImportsError::new(format!(
                    "import record {} has an empty attachment id; repair or remove the file before pulling",
                    source.display()
                )));
            }
            if attachment.path.is_some() != attachment.sha256.is_some() {
                return Err(ImportsError::new(format!(
                    "import record {} has an attachment with only one of path and sha256; repair or remove the file before pulling",
                    source.display()
                )));
            }
            if let Some((path, sha256)) = attachment.copy() {
                validate_relative_path(path).map(|_| ())?;
                validate_hex_digest(sha256, "attachment sha256")?;
            }
        }
        if let Some(handoff) = &entry.handoff
            && !is_valid_block_id('^', &handoff.block_id)
        {
            return Err(ImportsError::new(format!(
                "import record {} has an invalid handoff block ID `{}`; repair or remove the file before pulling",
                source.display(),
                handoff.block_id
            )));
        }
        match entry.state {
            EntryState::Prepared => {
                let Some(intended) = entry.intended.as_deref() else {
                    return Err(ImportsError::new(format!(
                        "import record {} has a prepared entry without intended block; repair or remove the file before pulling",
                        source.display()
                    )));
                };
                if block_digest(intended) != entry.block_digest {
                    return Err(ImportsError::new(format!(
                        "import record {} has a prepared entry whose block digest mismatches; repair or remove the file before pulling",
                        source.display()
                    )));
                }
                if entry.dest_digest.is_some() {
                    return Err(ImportsError::new(format!(
                        "import record {} has a prepared entry with a destination digest; repair or remove the file before pulling",
                        source.display()
                    )));
                }
            }
            EntryState::Verified => {
                if entry.intended.is_some() {
                    return Err(ImportsError::new(format!(
                        "import record {} has a verified entry that still carries intended text; repair or remove the file before pulling",
                        source.display()
                    )));
                }
                let Some(dest) = entry.dest_digest.as_deref() else {
                    return Err(ImportsError::new(format!(
                        "import record {} has a verified entry without a destination digest; repair or remove the file before pulling",
                        source.display()
                    )));
                };
                validate_hex_digest(dest, "dest_digest")?;
            }
        }
    }
    Ok(())
}

/// Read every store file; a genuinely absent store is valid.
///
/// Malformed, unreadable, or unsupported files are an actionable error:
/// history must never be silently lost before task writes or archives.
pub(super) fn read_all(bob_dir: &Path) -> Result<Store, ImportsError> {
    let dir = imports_dir(bob_dir);
    let read_dir = match fs::read_dir(&dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(error) => {
            return Err(ImportsError::new(format!(
                "read the gkeep import store {}: {error}; repair permissions before pulling",
                dir.display()
            )));
        }
        Ok(dir) => dir,
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in read_dir {
        let entry = entry.map_err(|error| {
            ImportsError::new(format!(
                "read the gkeep import store {}: {error}; repair permissions before pulling",
                dir.display()
            ))
        })?;
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            paths.push(path);
        }
    }
    paths.sort();
    let mut out = Vec::new();
    for path in paths {
        let bytes = fs::read(&path).map_err(|error| {
            ImportsError::new(format!(
                "read the gkeep import store {}: {error}; repair or remove the file before pulling",
                path.display()
            ))
        })?;
        let text = String::from_utf8(bytes).map_err(|_| {
            ImportsError::new(format!(
                "import record {} is not valid UTF-8; repair or remove the file before pulling",
                path.display()
            ))
        })?;
        let file: TransactionFile = serde_json::from_str(&text)
            .map_err(|error| {
                ImportsError::new(format!(
                    "import record {} is malformed ({error}); repair or remove the file before pulling",
                    path.display()
                ))
            })?;
        validate_transaction(&file, &path)?;
        // Reject symlink escapes: the file itself must not be a symlink
        // leaving the vault (IDs never become filename components, so the
        // only path risk is the store file itself).
        if fs::symlink_metadata(&path)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(ImportsError::new(format!(
                "import record {} is a symlink; remove it before pulling",
                path.display()
            )));
        }
        out.push((path, file));
    }
    Ok(out)
}

/// Whether every entry in the file is verified.
pub(super) fn is_completed(file: &TransactionFile) -> bool {
    file.entries
        .iter()
        .all(|entry| entry.state == EntryState::Verified)
}

/// Whether this vault path is one of the files in the store.
pub(in crate::native) fn is_import_record(path: &str) -> bool {
    is_import_receipt_path(Path::new(path))
}

/// Merge what two machines made of one record: its text before they parted,
/// here, and on the remote. `None` when the record goes.
///
/// Any machine can settle a run that stopped, so two of them can do it at
/// once, and each names the digest of its own copy of the note. A finished
/// record is right whoever wrote it: the task is in the vault. That also
/// outranks a machine that dropped the record because it saw no task.
pub(in crate::native) fn merge_record<'a>(
    base: Option<&'a [u8]>,
    local: Option<&'a [u8]>,
    remote: Option<&'a [u8]>,
) -> Option<&'a [u8]> {
    if local == remote || remote == base {
        return local;
    }
    if local == base {
        return remote;
    }
    let is_finished = |text: &&[u8]| {
        serde_json::from_slice(text).is_ok_and(|file| is_completed(&file))
    };
    let versions = || [local, remote].into_iter().flatten();
    versions().find(is_finished).or_else(|| versions().next())
}

/// Verified `(id, fp)` pairs across the store.
pub(super) fn verified_pairs(
    files: &[(PathBuf, TransactionFile)],
) -> BTreeSet<(String, String)> {
    let mut set = BTreeSet::new();
    for (_, file) in files {
        for entry in &file.entries {
            if entry.state == EntryState::Verified {
                set.insert((entry.id.clone(), entry.fp.clone()));
            }
        }
    }
    set
}

/// Whether a verified receipt covers the exact `(id, fp)` pair.
pub(super) fn has_verified(
    files: &[(PathBuf, TransactionFile)],
    id: &str,
    fp: &str,
) -> bool {
    files.iter().any(|(_, file)| {
        file.entries.iter().any(|entry| {
            entry.state == EntryState::Verified
                && entry.id == id
                && entry.fp == fp
        })
    })
}

/// Whether a verified receipt covers the exact `(id, fp)` pair and every
/// attachment the note has now. Text alone is not proof: a picture added
/// after the import leaves the fingerprint unchanged. A receipt without an
/// attachment list, or a note whose ids are unknown, can only compare text.
pub(super) fn covers(
    files: &[(PathBuf, TransactionFile)],
    id: &str,
    fp: &str,
    attachment_ids: Option<&[String]>,
) -> bool {
    files
        .iter()
        .flat_map(|(_, file)| &file.entries)
        .filter(|entry| {
            entry.state == EntryState::Verified
                && entry.id == id
                && entry.fp == fp
        })
        .any(|entry| match (entry.attachments.as_ref(), attachment_ids) {
            (Some(listed), Some(ids)) => ids
                .iter()
                .all(|id| listed.iter().any(|known| known.id == *id)),
            _ => true,
        })
}

/// Whether any verified receipt knows `id`.
pub(super) fn has_verified_id(
    files: &[(PathBuf, TransactionFile)],
    id: &str,
) -> bool {
    files.iter().any(|(_, file)| {
        file.entries
            .iter()
            .any(|entry| entry.state == EntryState::Verified && entry.id == id)
    })
}

/// The verified receipt that says `id` was handed to an agent.
pub(super) fn handoff_of<'a>(
    files: &'a [(PathBuf, TransactionFile)],
    id: &str,
) -> Option<(&'a ImportEntry, &'a Handoff)> {
    files
        .iter()
        .flat_map(|(_, file)| &file.entries)
        .filter(|entry| entry.state == EntryState::Verified && entry.id == id)
        .find_map(|entry| Some((entry, entry.handoff.as_ref()?)))
}

/// Every store file that holds a verified `(id, fp)` receipt. There can be
/// two: a picture added after an import is a second import of one text.
pub(super) fn verified_files_for<'a>(
    files: &'a [(PathBuf, TransactionFile)],
    id: &str,
    fp: &str,
) -> impl Iterator<Item = &'a (PathBuf, TransactionFile)> {
    files.iter().filter(move |(_, file)| {
        file.entries.iter().any(|entry| {
            entry.state == EntryState::Verified
                && entry.id == id
                && entry.fp == fp
        })
    })
}

/// Vault-relative form of `path` under `bob_dir`.
pub(super) fn vault_rel(bob_dir: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(bob_dir)
        .map(|relative| relative.to_path_buf())
        .unwrap_or_else(|_| {
            PathBuf::from(IMPORTS_DIR)
                .join(path.file_name().unwrap_or_default())
        })
}

/// Unfinished (prepared-entry) transactions.
pub(super) fn unfinished<'a>(
    files: &'a [(PathBuf, TransactionFile)],
) -> Vec<&'a (PathBuf, TransactionFile)> {
    files
        .iter()
        .filter(|(_, file)| !is_completed(file))
        .collect()
}

/// Atomically persist a prepared transaction: same-dir temp, fsync,
/// atomic rename, directory fsync.
pub(super) fn persist_prepared(
    bob_dir: &Path,
    file: &TransactionFile,
) -> Result<PathBuf, ImportsError> {
    validate_transaction(file, Path::new("<new>"))?;
    let dir = imports_dir(bob_dir);
    fs::create_dir_all(&dir).map_err(|error| {
        ImportsError::new(format!(
            "create the gkeep import store {}: {error}",
            dir.display()
        ))
    })?;
    let name = format!("{}.json", file.transaction_id);
    // Transaction ids are JSON data, never raw filename components beyond
    // this hex charset; reject anything else defensively.
    if !file
        .transaction_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(ImportsError::new(
            "refusing to persist an import transaction with a non-file-safe id"
                .to_string(),
        ));
    }
    let dest = dir.join(name);
    write_atomic(&dest, &serde_json::to_string_pretty(file).expect("json"))?;
    Ok(dest)
}

/// Atomically replace one transaction file after verification: only the
/// successful entries become compact verified receipts; failed entries
/// keep their prepared evidence and never inherit a sibling's state.
pub(super) fn persist_verified(
    tx_path: &Path,
    file: &TransactionFile,
) -> Result<(), ImportsError> {
    validate_transaction(file, tx_path)?;
    write_atomic(tx_path, &serde_json::to_string_pretty(file).expect("json"))
}

fn write_atomic(dest: &Path, contents: &str) -> Result<(), ImportsError> {
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let tmp_name = format!(
        ".{}.tmp.{}",
        dest.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "imports".to_string()),
        std::process::id()
    );
    let tmp = parent.join(tmp_name);
    fs::write(&tmp, contents).map_err(|error| {
        ImportsError::new(format!(
            "write the gkeep import store {}: {error}",
            dest.display()
        ))
    })?;
    File::open(&tmp)
        .and_then(|f| f.sync_all())
        .map_err(|error| {
            ImportsError::new(format!(
                "sync the gkeep import store {}: {error}",
                dest.display()
            ))
        })?;
    fs::rename(&tmp, dest).map_err(|error| {
        let _ = fs::remove_file(&tmp);
        ImportsError::new(format!(
            "install the gkeep import store {}: {error}",
            dest.display()
        ))
    })?;
    File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|error| {
            ImportsError::new(format!(
                "sync the gkeep import store directory {}: {error}",
                parent.display()
            ))
        })?;
    Ok(())
}

/// Actionable Git-ignore preflight failure. Callers map this onto the
/// existing `GkeepError` envelope (`kind`, `message`, `hint`).
#[derive(Debug, Clone)]
pub(super) struct TrackError {
    pub(super) message: String,
    pub(super) hint: Option<String>,
}

impl TrackError {
    fn new(message: String, hint: Option<String>) -> Self {
        Self { message, hint }
    }

    pub(super) fn into_gkeep(self) -> super::GkeepError {
        let mut error = super::GkeepError::runtime("commit", self.message);
        if let Some(hint) = self.hint {
            error = error.with_hint(&hint);
        }
        error
    }
}

/// Preflight that paths can be tracked in a Git vault: if any is ignored,
/// fail with the matching rule instead of force-adding or editing
/// `.gitignore`. Tracked paths stay trackable even when an ignore pattern
/// would match an untracked counterpart (`--no-index` is never used).
pub(super) fn preflight_trackable(
    bob_dir: &Path,
    child_env: &crate::native::ob::ChildEnv,
    paths: &[PathBuf],
) -> Result<(), TrackError> {
    for rel in paths {
        // Metadata callers sometimes pass a directory before its first
        // receipt exists. Probe a representative JSON child so an explicit
        // file allowlist can make the directory trackable.
        let check_path = if is_gkeep_metadata_directory(rel) {
            rel.join(".bob-trackability-probe.json")
        } else {
            rel.clone()
        };
        match check_ignore_quiet(bob_dir, child_env, &check_path)? {
            IgnoreQuiet::Trackable => {}
            IgnoreQuiet::Ignored => {
                return Err(ignored_path_error(
                    bob_dir,
                    child_env,
                    rel,
                    &check_path,
                ));
            }
        }
    }
    Ok(())
}

/// Whether `rel` is present in `HEAD` with the same blob as the worktree.
/// The index alone is not proof of a commit. A missing HEAD path is
/// `Ok(false)`; a Git inspection failure is an error.
pub(super) fn matches_head(
    bob_dir: &Path,
    child_env: &crate::native::ob::ChildEnv,
    rel: &Path,
) -> Result<bool, String> {
    let spec = format!("HEAD:{}", rel.to_string_lossy().replace('\\', "/"));
    let verify = crate::native::ob::git_command(bob_dir, child_env)
        .arg("rev-parse")
        .arg("--verify")
        .arg("--quiet")
        .arg(&spec)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| {
            format!("failed to run git rev-parse --verify {spec}: {error}")
        })?;
    match verify.code() {
        Some(0) => {}
        Some(1) => return Ok(false),
        Some(code) => {
            return Err(format!(
                "git rev-parse --verify {spec} failed (exit {code})"
            ));
        }
        None => {
            return Err(format!(
                "git rev-parse --verify {spec} terminated by signal"
            ));
        }
    }
    let head = crate::native::ob::git_command(bob_dir, child_env)
        .arg("rev-parse")
        .arg("--verify")
        .arg(&spec)
        .output()
        .map_err(|error| {
            format!("failed to run git rev-parse {spec}: {error}")
        })?;
    if !head.status.success() {
        return Err(format!(
            "git rev-parse {spec} failed: {}",
            String::from_utf8_lossy(&head.stderr).trim()
        ));
    }
    let worktree = crate::native::ob::git_command(bob_dir, child_env)
        .arg("hash-object")
        .arg("--")
        .arg(rel)
        .output()
        .map_err(|error| {
            format!(
                "failed to run git hash-object -- {}: {error}",
                rel.display()
            )
        })?;
    if !worktree.status.success() {
        return Err(format!(
            "git hash-object -- {} failed: {}",
            rel.display(),
            String::from_utf8_lossy(&worktree.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&head.stdout).trim()
        == String::from_utf8_lossy(&worktree.stdout).trim())
}

fn check_ignore_quiet(
    bob_dir: &Path,
    child_env: &crate::native::ob::ChildEnv,
    rel: &Path,
) -> Result<IgnoreQuiet, TrackError> {
    crate::native::vault_git::check_ignore_quiet(bob_dir, child_env, rel)
        .map_err(|message| {
            TrackError::new(message, Some(inspect_hint(bob_dir, rel)))
        })
}

fn ignored_path_error(
    bob_dir: &Path,
    child_env: &crate::native::ob::ChildEnv,
    rel: &Path,
    check_path: &Path,
) -> TrackError {
    let inspect = inspect_hint(bob_dir, check_path);
    let fallback = TrackError::new(
        format!(
            "{}\nGit ignore inspection failed after the path was ignored; run: {inspect}",
            cannot_track_line(rel)
        ),
        Some(repair_hint(bob_dir, rel, check_path, None)),
    );
    match check_ignore_verbose(bob_dir, child_env, check_path) {
        Ok(Some(diag)) => {
            if diag.pattern.starts_with('!') {
                // Quiet said ignored; a negated last match means the
                // rule changed between queries. Stay failed.
                return fallback;
            }
            let message = format!(
                "{}\nignored by {}:{} (pattern: {})",
                cannot_track_line(rel),
                diag.source,
                diag.line,
                diag.pattern
            );
            TrackError::new(
                message,
                Some(repair_hint(bob_dir, rel, check_path, Some(&diag))),
            )
        }
        Ok(None) | Err(_) => fallback,
    }
}

struct IgnoreDiag {
    source: String,
    line: String,
    pattern: String,
}

fn check_ignore_verbose(
    bob_dir: &Path,
    child_env: &crate::native::ob::ChildEnv,
    rel: &Path,
) -> Result<Option<IgnoreDiag>, TrackError> {
    let mut child =
        crate::native::ob::git_check_ignore_command(bob_dir, child_env)
            .arg("--stdin")
            .arg("-z")
            .arg("-v")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                TrackError::new(
                    format!("failed to run git check-ignore: {error}"),
                    None,
                )
            })?;
    {
        let stdin = child.stdin.as_mut().ok_or_else(|| {
            TrackError::new("git check-ignore has no stdin".to_string(), None)
        })?;
        let mut payload = rel.to_string_lossy().into_owned().into_bytes();
        payload.push(0);
        stdin.write_all(&payload).map_err(|error| {
            TrackError::new(
                format!("write git check-ignore stdin: {error}"),
                None,
            )
        })?;
    }
    let output = child.wait_with_output().map_err(|error| {
        TrackError::new(
            format!("failed to wait for git check-ignore: {error}"),
            None,
        )
    })?;
    match output.status.code() {
        Some(0) => Ok(parse_check_ignore_z(&output.stdout)),
        Some(1) => Ok(None),
        _ => Ok(None),
    }
}

/// Parse NUL-delimited `git check-ignore --stdin -z -v` output:
/// `source NUL linenum NUL pattern NUL pathname NUL`.
fn parse_check_ignore_z(stdout: &[u8]) -> Option<IgnoreDiag> {
    let mut fields = stdout.split(|byte| *byte == 0);
    let source = std::str::from_utf8(fields.next()?).ok()?.to_string();
    let line = std::str::from_utf8(fields.next()?).ok()?.to_string();
    let pattern = std::str::from_utf8(fields.next()?).ok()?.to_string();
    let pathname = std::str::from_utf8(fields.next()?).ok()?.to_string();
    if source.is_empty() || line.is_empty() || pathname.is_empty() {
        return None;
    }
    if !line.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(IgnoreDiag {
        source,
        line,
        pattern,
    })
}

fn is_import_receipt_path(rel: &Path) -> bool {
    let text = rel.to_string_lossy().replace('\\', "/");
    text.starts_with(".bob/gkeep/imports/") && text.ends_with(".json")
}

fn is_import_history_path(rel: &Path) -> bool {
    is_import_receipt_path(rel)
        || rel.to_string_lossy().replace('\\', "/") == IMPORTS_DIR
}

fn is_gkeep_metadata_path(rel: &Path) -> bool {
    let text = rel.to_string_lossy().replace('\\', "/");
    text == ".bob/gkeep" || text.starts_with(".bob/gkeep/")
}

fn is_gkeep_metadata_directory(rel: &Path) -> bool {
    rel.extension().is_none() && is_gkeep_metadata_path(rel)
}

fn cannot_track_line(rel: &Path) -> String {
    if is_import_history_path(rel) {
        format!("cannot track GKeep import history: {}", rel.display())
    } else if is_gkeep_metadata_path(rel) {
        format!("cannot track GKeep metadata: {}", rel.display())
    } else if rel.extension().is_some_and(|ext| ext != "md") {
        format!("cannot track GKeep image: {}", rel.display())
    } else {
        format!("cannot track GKeep target note: {}", rel.display())
    }
}

fn inspect_hint(bob_dir: &Path, rel: &Path) -> String {
    format!(
        "git -C {} check-ignore -v -- {}",
        shell_quote(&bob_dir.display().to_string()),
        shell_quote(&rel.display().to_string())
    )
}

fn repair_hint(
    bob_dir: &Path,
    rel: &Path,
    check_path: &Path,
    diag: Option<&IgnoreDiag>,
) -> String {
    let inspect = inspect_hint(bob_dir, check_path);
    if is_import_history_path(rel) {
        if let Some(diag) = diag {
            if gitignore_star_rule(diag) {
                return "Allow /.bob/gkeep/imports/*.json in the vault's .gitignore, then retry. Import history must sync with the imported tasks.".to_string();
            }
            if pattern_excludes_ancestor(&diag.pattern, check_path) {
                return format!(
                    "{} excludes a parent directory; add traversal exceptions for each ancestor before allowing the receipt files. A leaf *.json exception alone is not enough. Import history must sync with the imported tasks. Inspect with: {inspect}",
                    diag.pattern
                );
            }
            return format!(
                "Allow the path in {}, then retry. Import history must sync with the imported tasks. Inspect with: {inspect}",
                diag.source
            );
        }
        return "Allow /.bob/gkeep/imports/*.json in the vault's .gitignore, then retry. Import history must sync with the imported tasks.".to_string();
    }
    if is_gkeep_metadata_path(rel) {
        if let Some(diag) = diag {
            return format!(
                "Allow the GKeep metadata path in {}, then retry. Metadata must sync with the vault. Inspect with: {inspect}",
                diag.source
            );
        }
        return format!(
            "Allow the GKeep metadata path in the vault's Git ignore rules, then retry. Metadata must sync with the vault. Inspect with: {inspect}"
        );
    }
    if let Some(diag) = diag {
        format!(
            "Allow the target note in {}, then retry. Inspect with: {inspect}",
            diag.source
        )
    } else {
        format!(
            "Allow the target note in the vault's Git ignore rules, then retry. Inspect with: {inspect}"
        )
    }
}

fn gitignore_star_rule(diag: &IgnoreDiag) -> bool {
    diag.pattern == "*"
        && Path::new(&diag.source)
            .file_name()
            .is_some_and(|name| name == ".gitignore")
}

fn pattern_excludes_ancestor(pattern: &str, rel: &Path) -> bool {
    let trimmed = pattern
        .trim_start_matches('!')
        .trim_start_matches('/')
        .trim_end_matches('/');
    if trimmed.is_empty() || trimmed.contains('*') || trimmed.contains('?') {
        return false;
    }
    let rel = rel.to_string_lossy().replace('\\', "/");
    rel == trimmed || rel.starts_with(&format!("{trimmed}/"))
}

/// Quote one value for `sh`: bare when every byte is shell-safe,
/// otherwise single-quoted with embedded quotes escaped.
fn shell_quote(value: &str) -> String {
    let is_safe = !value.is_empty()
        && value.bytes().all(|byte| {
            matches!(
                byte,
                b'A'..=b'Z'
                    | b'a'..=b'z'
                    | b'0'..=b'9'
                    | b'_'
                    | b'.'
                    | b'/'
                    | b':'
                    | b'@'
                    | b'%'
                    | b'+'
                    | b'='
                    | b','
                    | b'-'
            )
        });
    if is_safe {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_then_verified_round_trip() {
        let dir = tempfile::tempdir().expect("temp");
        let block = "- [ ] #task Call dentist [created::2026-10-10]";
        let file = TransactionFile {
            schema_version: SCHEMA_VERSION,
            transaction_id: new_transaction_id(),
            destination: "gkeep_inbox.md".to_string(),
            before_sha256: sha256_hex(b"before"),
            after_sha256: Some(sha256_hex(b"after")),
            baseline_counts: BTreeMap::from([(block_digest(block), 0)]),
            entries: vec![ImportEntry {
                id: "note-1".to_string(),
                fp: "0123456789ab".to_string(),
                url: Some(
                    "https://keep.google.com/u/0/#NOTE/note-1".to_string(),
                ),
                path: "gkeep_inbox.md".to_string(),
                block_digest: block_digest(block),
                intended: Some(block.to_string()),
                state: EntryState::Prepared,
                dest_digest: None,
                attachments: None,
                handoff: None,
            }],
        };
        let dest =
            persist_prepared(dir.path(), &file).expect("persist prepared");
        let loaded = read_all(dir.path()).expect("read");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].1.entries[0].state, EntryState::Prepared);
        assert!(!has_verified(&loaded, "note-1", "0123456789ab"));

        let mut verified = loaded[0].1.clone();
        verified.entries[0].state = EntryState::Verified;
        verified.entries[0].intended = None;
        verified.entries[0].dest_digest = Some(sha256_hex(b"after"));
        persist_verified(&dest, &verified).expect("persist verified");
        let reloaded = read_all(dir.path()).expect("reread");
        assert!(has_verified(&reloaded, "note-1", "0123456789ab"));
        assert!(has_verified_id(&reloaded, "note-1"));
        assert!(!has_verified(&reloaded, "note-1", "ffffffffffff"));
        assert!(is_completed(&reloaded[0].1));
        let _ = dest;
    }

    #[test]
    fn a_handoff_survives_the_receipt_and_older_ones_have_none() {
        let handoff = Handoff {
            block_id: "rotate-relay".to_string(),
            machine: "apollo".to_string(),
            at: "2026-12-23T20:02:00Z".to_string(),
        };
        let dir = tempfile::tempdir().expect("temp");
        let mut store = picture_store(ImportEntry {
            handoff: Some(handoff.clone()),
            state: EntryState::Prepared,
            intended: Some("- [ ] #task Go ^rotate-relay".to_string()),
            block_digest: block_digest("- [ ] #task Go ^rotate-relay"),
            dest_digest: None,
            ..picture_entry(None)
        });
        let file = &mut store[0].1;
        let path = persist_prepared(dir.path(), file).expect("prepare");
        // Only a finished import counts as a handoff.
        let read = || read_all(dir.path()).expect("read");
        assert!(handoff_of(&read(), "note-1").is_none());
        file.entries[0].finalize(&"b".repeat(64));
        persist_verified(&path, file).expect("verify");
        let loaded = read();
        let (entry, found) = handoff_of(&loaded, "note-1").expect("handoff");
        assert_eq!(found, &handoff);
        assert_eq!(entry.path, "gkeep_inbox.md");
        assert!(handoff_of(&loaded, "note-2").is_none());

        // An older receipt has no such field, and none is written for it.
        let plain = serde_json::to_value(picture_entry(None)).expect("json");
        assert!(plain.get("handoff").is_none());
        let old: ImportEntry = serde_json::from_value(plain).expect("parse");
        assert_eq!(old.handoff, None);

        file.entries[0].handoff = Some(Handoff {
            block_id: "not an id".to_string(),
            ..handoff
        });
        let error = persist_verified(&path, file).expect_err("invalid ID");
        assert!(
            error.message.contains("invalid handoff block ID"),
            "{}",
            error.message
        );
    }

    #[test]
    fn a_finished_record_wins_a_merge() {
        let record = |state: &str, digest: &str| {
            serde_json::json!({
                "schema_version": 1,
                "transaction_id": "t1",
                "destination": "dev.md",
                "before_sha256": digest,
                "entries": [{
                    "id": "n1",
                    "fp": "0123456789ab",
                    "path": "dev.md",
                    "block_digest": digest,
                    "state": state,
                }],
            })
            .to_string()
            .into_bytes()
        };
        let [open, other, done, also] = [
            record("prepared", "a"),
            record("prepared", "b"),
            record("verified", "a"),
            record("verified", "b"),
        ];
        let [open, other, done, also] =
            [&open, &other, &done, &also].map(|text| Some(text.as_slice()));
        for (what, base, local, remote, kept) in [
            ("both finished it", open, done, also, done),
            ("only this one finished it", open, done, other, done),
            ("only that one finished it", open, other, done, done),
            ("finished here, dropped there", open, done, None, done),
            ("dropped here, finished there", open, None, done, done),
            ("nobody else touched it", open, done, open, done),
            ("dropped here only", open, None, open, None),
            ("dropped there only", open, open, None, None),
            ("dropped by both", open, None, None, None),
            ("new here", None, done, None, done),
            ("new there", None, None, done, done),
            ("changed by neither", open, open, open, open),
        ] {
            assert_eq!(merge_record(base, local, remote), kept, "{what}");
        }
        assert!(is_import_record(".bob/gkeep/imports/t1.json"));
        assert!(!is_import_record(".bob/gkeep/migrate-tasks/t1.json"));
        assert!(!is_import_record("dev.md"));
    }

    #[test]
    fn malformed_store_is_actionable() {
        let dir = tempfile::tempdir().expect("temp");
        let store = imports_dir(dir.path());
        fs::create_dir_all(&store).expect("mkdir");
        fs::write(store.join("bad.json"), "{not json").expect("write");
        let error = read_all(dir.path()).expect_err("must fail");
        assert!(error.message.contains("malformed"), "{}", error.message);
    }

    #[test]
    fn unsafe_paths_rejected() {
        assert!(validate_relative_path("../escape.md").is_err());
        assert!(validate_relative_path("/abs.md").is_err());
        assert!(validate_relative_path("ok/note.md").is_ok());
    }

    fn picture_entry(
        attachments: Option<Vec<ReceiptAttachment>>,
    ) -> ImportEntry {
        ImportEntry {
            id: "note-1".to_string(),
            fp: "0123456789ab".to_string(),
            url: None,
            path: "gkeep_inbox.md".to_string(),
            block_digest: "a".repeat(64),
            intended: None,
            state: EntryState::Verified,
            dest_digest: Some("b".repeat(64)),
            attachments,
            handoff: None,
        }
    }

    fn picture_store(entry: ImportEntry) -> Vec<(PathBuf, TransactionFile)> {
        vec![(
            PathBuf::from("tx.json"),
            TransactionFile {
                schema_version: SCHEMA_VERSION,
                transaction_id: new_transaction_id(),
                destination: "gkeep_inbox.md".to_string(),
                before_sha256: sha256_hex(b"before"),
                after_sha256: Some("b".repeat(64)),
                baseline_counts: BTreeMap::new(),
                entries: vec![entry],
            },
        )]
    }

    fn copied(id: &str, path: &str, bytes: &[u8]) -> ReceiptAttachment {
        ReceiptAttachment {
            id: id.to_string(),
            path: Some(path.to_string()),
            sha256: Some(sha256_hex(bytes)),
        }
    }

    #[test]
    fn covers_needs_every_attachment_the_note_has_now() {
        let stays = ReceiptAttachment {
            id: "att-2".to_string(),
            path: None,
            sha256: None,
        };
        let listed = picture_store(picture_entry(Some(vec![
            copied("att-1", "img/a.png", b"a"),
            stays,
        ])));
        let ids = |ids: &[&str]| -> Vec<String> {
            ids.iter().map(|id| (*id).to_string()).collect()
        };
        let fp = "0123456789ab";
        assert!(covers(
            &listed,
            "note-1",
            fp,
            Some(&ids(&["att-1", "att-2"]))
        ));
        assert!(covers(&listed, "note-1", fp, Some(&ids(&["att-1"]))));
        assert!(!covers(
            &listed,
            "note-1",
            fp,
            Some(&ids(&["att-1", "att-3"]))
        ));
        assert!(!covers(&listed, "note-1", "ffffffffffff", Some(&[])));
        // Unknown ids on either side fall back to comparing text.
        assert!(covers(&listed, "note-1", fp, None));
        let older = picture_store(picture_entry(None));
        assert!(covers(&older, "note-1", fp, Some(&ids(&["att-9"]))));
    }

    #[test]
    fn lost_copies_are_forgotten_and_fail_verification() {
        let dir = tempfile::tempdir().expect("temp");
        fs::create_dir_all(dir.path().join("img")).expect("img");
        fs::write(dir.path().join("img/a.png"), b"a").expect("a");
        fs::write(dir.path().join("img/b.png"), b"changed").expect("b");
        let mut entry = picture_entry(Some(vec![
            copied("att-1", "img/a.png", b"a"),
            copied("att-2", "img/b.png", b"b"),
            copied("att-3", "img/c.png", b"c"),
        ]));
        assert!(!entry.copies_are_intact(dir.path()));
        assert_eq!(entry.copies().count(), 3);
        assert!(entry.forget_lost_copies(dir.path()));
        let kept: Vec<&str> = entry
            .attachments
            .iter()
            .flatten()
            .map(|attachment| attachment.id.as_str())
            .collect();
        assert_eq!(kept, ["att-1"]);
        assert!(entry.copies_are_intact(dir.path()));
        assert!(!entry.forget_lost_copies(dir.path()));
        assert!(!picture_entry(None).forget_lost_copies(dir.path()));
    }

    #[test]
    fn finalize_makes_a_compact_receipt() {
        let mut entry = picture_entry(None);
        entry.state = EntryState::Prepared;
        entry.intended = Some("- [ ] #task Hi".to_string());
        entry.dest_digest = None;
        entry.finalize(&"c".repeat(64));
        assert_eq!(entry.state, EntryState::Verified);
        assert_eq!(entry.intended, None);
        assert_eq!(entry.dest_digest, Some("c".repeat(64)));
    }

    #[test]
    fn attachment_lists_round_trip_and_reject_half_copies() {
        let dir = tempfile::tempdir().expect("temp");
        let (_, mut file) = picture_store(picture_entry(Some(vec![copied(
            "att-1",
            "img/a.png",
            b"a",
        )])))
        .remove(0);
        let dest = persist_prepared(dir.path(), &file).expect("persist");
        let loaded = read_all(dir.path()).expect("read");
        assert_eq!(
            loaded[0].1.entries[0].attachments,
            file.entries[0].attachments
        );
        let text = fs::read_to_string(&dest).expect("receipt text");
        assert!(text.contains("\"attachments\""), "{text}");

        // Older receipts have no list and never gain an empty one.
        file.entries[0].attachments = None;
        persist_verified(&dest, &file).expect("persist older");
        let text = fs::read_to_string(&dest).expect("receipt text");
        assert!(!text.contains("attachments"), "{text}");

        for broken in [
            ReceiptAttachment {
                id: "att-1".to_string(),
                path: Some("img/a.png".to_string()),
                sha256: None,
            },
            ReceiptAttachment {
                id: " ".to_string(),
                path: None,
                sha256: None,
            },
            copied("att-1", "../escape.png", b"a"),
        ] {
            file.entries[0].attachments = Some(vec![broken]);
            fs::write(&dest, serde_json::to_string(&file).expect("json"))
                .expect("write broken receipt");
            assert!(read_all(dir.path()).is_err(), "{:?}", file.entries[0]);
        }
    }

    #[test]
    fn absent_store_is_valid() {
        let dir = tempfile::tempdir().expect("temp");
        let loaded = read_all(dir.path()).expect("absent ok");
        assert!(loaded.is_empty());
    }

    fn isolated_env() -> crate::native::ob::ChildEnv {
        vec![
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
            ("GIT_CONFIG_SYSTEM".into(), "/dev/null".into()),
        ]
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = crate::native::ob::git_command(dir, &isolated_env())
            .args(args)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed");
    }

    fn init_git_repo(dir: &Path) {
        git(dir, &["init"]);
        git(dir, &["config", "user.email", "test@example.com"]);
        git(dir, &["config", "user.name", "Test"]);
        git(dir, &["config", "commit.gpgsign", "false"]);
        git(dir, &["config", "core.excludesFile", "/dev/null"]);
    }

    fn production_allowlist() -> &'static str {
        "*\n!.gitignore\n!*/\n!*.md\n!.obsidian/\n!.obsidian/**/*.json\n"
    }

    #[test]
    fn parse_nul_verbose_ignore_handles_spaces_and_colons() {
        let mut raw = Vec::new();
        for field in [".gitignore", "3", "*", ".bob/gkeep/imports/a: b.json"] {
            raw.extend(field.as_bytes());
            raw.push(0);
        }
        let diag = parse_check_ignore_z(&raw).expect("parse");
        assert_eq!(diag.source, ".gitignore");
        assert_eq!(diag.line, "3");
        assert_eq!(diag.pattern, "*");
    }

    #[test]
    fn preflight_names_star_gitignore_rule() {
        let dir = tempfile::tempdir().expect("temp");
        init_git_repo(dir.path());
        fs::write(dir.path().join(".gitignore"), production_allowlist())
            .expect("gitignore");
        let rel = PathBuf::from(".bob/gkeep/imports/09b30c84e9c330f2.json");
        let error = preflight_trackable(dir.path(), &isolated_env(), &[rel])
            .expect_err("ignored");
        assert!(
            error.message.contains("cannot track GKeep import history"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("ignored by .gitignore:"),
            "{}",
            error.message
        );
        assert!(error.message.contains("pattern: *"), "{}", error.message);
        let hint = error.hint.expect("hint");
        assert!(hint.contains("Allow /.bob/gkeep/imports/*.json"), "{hint}");
        assert!(hint.contains("must sync"), "{hint}");
    }

    #[test]
    fn preflight_allows_receipts_after_star_exception() {
        let dir = tempfile::tempdir().expect("temp");
        init_git_repo(dir.path());
        fs::write(
            dir.path().join(".gitignore"),
            format!("{}!/.bob/gkeep/imports/*.json\n", production_allowlist()),
        )
        .expect("gitignore");
        let rel = PathBuf::from(".bob/gkeep/imports/09b30c84e9c330f2.json");
        preflight_trackable(dir.path(), &isolated_env(), &[rel])
            .expect("trackable");
    }

    #[test]
    fn preflight_negated_allowance_is_trackable() {
        let dir = tempfile::tempdir().expect("temp");
        init_git_repo(dir.path());
        fs::write(
            dir.path().join(".gitignore"),
            "*.json\n!/.bob/gkeep/imports/*.json\n",
        )
        .expect("gitignore");
        let rel = PathBuf::from(".bob/gkeep/imports/abc.json");
        preflight_trackable(dir.path(), &isolated_env(), &[rel])
            .expect("negated allowance is not ignored");
    }

    #[test]
    fn preflight_tracked_path_is_trackable_despite_ignore() {
        let dir = tempfile::tempdir().expect("temp");
        init_git_repo(dir.path());
        let rel = PathBuf::from(".bob/gkeep/imports/tracked.json");
        fs::create_dir_all(dir.path().join(".bob/gkeep/imports"))
            .expect("mkdir");
        fs::write(dir.path().join(&rel), "{}\n").expect("write");
        git(dir.path(), &["add", "-f", rel.to_str().unwrap()]);
        git(dir.path(), &["commit", "-m", "track"]);
        fs::write(dir.path().join(".gitignore"), "*.json\n").expect("ignore");
        preflight_trackable(dir.path(), &isolated_env(), &[rel])
            .expect("tracked remains trackable");
    }

    #[test]
    fn preflight_fatal_is_an_error() {
        let dir = tempfile::tempdir().expect("temp");
        let rel = PathBuf::from(".bob/gkeep/imports/abc.json");
        let error = preflight_trackable(dir.path(), &isolated_env(), &[rel])
            .expect_err("not a repo");
        assert!(
            error.message.contains("cannot inspect Git ignore rules"),
            "{}",
            error.message
        );
    }

    #[test]
    fn preflight_parent_exclusion_names_the_rule() {
        let dir = tempfile::tempdir().expect("temp");
        init_git_repo(dir.path());
        fs::write(dir.path().join(".gitignore"), ".bob/\n").expect("gitignore");
        let rel = PathBuf::from(".bob/gkeep/imports/abc.json");
        let error = preflight_trackable(dir.path(), &isolated_env(), &[rel])
            .expect_err("ignored");
        assert!(
            error.message.contains("pattern: .bob/"),
            "{}",
            error.message
        );
        let hint = error.hint.expect("hint");
        assert!(hint.contains("parent directory"), "{hint}");
        assert!(hint.contains("leaf"), "{hint}");
    }

    #[test]
    fn preflight_ignored_target_is_called_a_note() {
        let dir = tempfile::tempdir().expect("temp");
        init_git_repo(dir.path());
        fs::write(dir.path().join(".gitignore"), "inbox.md\n")
            .expect("gitignore");
        let rel = PathBuf::from("inbox.md");
        let error = preflight_trackable(dir.path(), &isolated_env(), &[rel])
            .expect_err("ignored");
        assert!(
            error.message.contains("cannot track GKeep target note"),
            "{}",
            error.message
        );
        assert!(
            !error.message.contains("import history"),
            "{}",
            error.message
        );
        let hint = error.hint.expect("hint");
        assert!(hint.contains("target note"), "{hint}");
    }

    #[test]
    fn preflight_custom_excludes_file_is_named() {
        let dir = tempfile::tempdir().expect("temp");
        init_git_repo(dir.path());
        let excludes = dir.path().join("custom.excludes");
        fs::write(&excludes, "secret.md\n").expect("excludes");
        git(
            dir.path(),
            &["config", "core.excludesFile", excludes.to_str().unwrap()],
        );
        let rel = PathBuf::from("secret.md");
        let error = preflight_trackable(dir.path(), &isolated_env(), &[rel])
            .expect_err("ignored");
        assert!(
            error.message.contains("custom.excludes"),
            "{}",
            error.message
        );
    }

    #[test]
    fn matches_head_detects_committed_unchanged_receipt() {
        let dir = tempfile::tempdir().expect("temp");
        init_git_repo(dir.path());
        let rel = PathBuf::from(".bob/gkeep/imports/abc.json");
        fs::create_dir_all(dir.path().join(".bob/gkeep/imports"))
            .expect("mkdir");
        fs::write(dir.path().join(&rel), "{}\n").expect("write");
        git(dir.path(), &["add", "-f", rel.to_str().unwrap()]);
        git(dir.path(), &["commit", "-m", "receipt"]);
        assert!(matches_head(dir.path(), &isolated_env(), &rel).expect("head"));
        fs::write(dir.path().join(&rel), "{changed}\n").expect("edit");
        assert!(
            !matches_head(dir.path(), &isolated_env(), &rel).expect("dirty")
        );
        let missing = PathBuf::from(".bob/gkeep/imports/nope.json");
        assert!(!matches_head(dir.path(), &isolated_env(), &missing)
            .expect("missing"));
    }

    #[test]
    fn preflight_metadata_directories_probe_json_entries() {
        let dir = tempfile::tempdir().expect("temp repo");
        init_git_repo(dir.path());
        fs::write(
            dir.path().join(".gitignore"),
            "*\n!*/\n!/.bob/gkeep/imports/*.json\n!*.md\n",
        )
        .expect("write ignore rules");

        let child_env = isolated_env();
        assert!(preflight_trackable(
            dir.path(),
            &child_env,
            &[PathBuf::from(IMPORTS_DIR)],
        )
        .is_ok());
        let error = preflight_trackable(
            dir.path(),
            &child_env,
            &[PathBuf::from(".bob/gkeep/migrate-tasks")],
        )
        .expect_err("migration metadata ignored");
        assert!(error.message.contains("cannot track GKeep metadata"));
        assert!(error
            .hint
            .as_deref()
            .unwrap_or_default()
            .contains("must sync"));
    }
}
