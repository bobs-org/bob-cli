//! Durable intent journal for vault-rewrite transactions.
//!
//! A vault rewrite persists an intent under
//! `bob_cli_state_dir()/vault-rewrite/<vault-hash>/<run-id>/` (never in
//! the vault) before mutating the vault, so a crash mid-write cannot
//! leave half a rewrite that the next online sync would commit. The next
//! `vault_rewrite::run` recovers under the same lock before planning, and
//! the vault-sync pre-cycle recovers the same way. Recovery then:
//!
//! * the recorded rewrite commit is present → clear the intent;
//! * every file still holds its before- or after-image → roll back to
//!   the before-images, remove created files, move trashed files back,
//!   and clear the intent;
//! * anything else → refuse with `recovery_pending`, naming the manifest
//!   and every path holding neither image. Never commit half a rewrite.
//!
//! Both images of every file live beside `intent.json`, as `<index>.before`
//! and `<index>.after`, so recovery never trusts the planner's memory, only
//! the journal. So do the index entries of those paths, which a rollback
//! puts back too. Trash destinations are pre-assigned (Obsidian ` 2`
//! suffixes) and recorded in the intent before the first write.

use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    guarded::{self, CreateError, IndexEntries},
    TxnFailure,
};
use crate::native::{env as bob_env, ob};

/// Machine-readable failure code for a vault rewrite blocked by an
/// interrupted transaction that recovery could not roll back.
pub(crate) const RECOVERY_PENDING_CODE: &str = "recovery_pending";

/// Intent schema version; bump when the JSON shape changes. Version 1 has no
/// after-image copies, index entries, or deletes, and is still recovered.
const SCHEMA_VERSION: u32 = 2;

/// File holding the pending intent inside one run directory.
const INTENT_FILE: &str = "intent.json";

/// What one journaled path does: rewrite in place, create, delete, or move
/// to the vault trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum JournalAction {
    Rewrite,
    Create,
    Delete,
    Trash,
}

/// One journaled file: vault-relative path, action, before/after SHA-256
/// (`None` means absence: before for creates, after for deletes and trash),
/// the Unix mode of a deleted file, and the vault-relative trash destination
/// for trash actions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct JournalFile {
    pub(crate) path: String,
    pub(crate) action: JournalAction,
    pub(crate) before_sha256: Option<String>,
    pub(crate) after_sha256: Option<String>,
    #[serde(default)]
    pub(crate) mode: Option<u32>,
    #[serde(default)]
    pub(crate) trash_destination: Option<String>,
}

/// Durable record of one in-flight vault rewrite.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct VaultRewriteIntent {
    schema_version: u32,
    /// Canonical vault path string the intent was written for.
    pub(crate) vault: String,
    pub(crate) vault_hash: String,
    pub(crate) run_id: String,
    /// Expected transaction commit subject.
    pub(crate) subject: String,
    /// Clean HEAD before the first write; `None` on an unborn HEAD.
    pub(crate) base_head: Option<String>,
    /// Commit SHA the transaction created, recorded after the commit.
    pub(crate) expected_head: Option<String>,
    /// Never roll back through a symbolic link.
    #[serde(default)]
    exact: bool,
    /// The index entries of `files` before anything was staged.
    #[serde(default)]
    index: Option<IndexEntries>,
    pub(crate) files: Vec<JournalFile>,
}

/// Everything [`persist_intent`] records about a write that is about to start.
pub(super) struct NewIntent<'a> {
    pub(super) vault: &'a Path,
    pub(super) subject: &'a str,
    pub(super) base_head: Option<&'a str>,
    pub(super) exact: bool,
    pub(super) index: &'a IndexEntries,
    pub(super) files: &'a [PendingJournalFile<'a>],
}

/// One file handed to the journal: vault-relative path, action, and the
/// live before/after bytes (`None` before for creates, `None` after for
/// deletes and trash).
pub(crate) struct PendingJournalFile<'a> {
    pub(crate) path: &'a str,
    pub(crate) action: JournalAction,
    pub(crate) before_bytes: Option<&'a [u8]>,
    pub(crate) after_bytes: Option<&'a [u8]>,
}

/// A persisted intent: its run directory plus the journaled files with
/// their assigned trash destinations.
pub(crate) struct PersistedIntent {
    pub(crate) run_dir: PathBuf,
    pub(crate) run_id: String,
    pub(crate) files: Vec<JournalFile>,
}

static RUN_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn new_run_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!(
        "{now:x}-{:x}-{:x}",
        std::process::id(),
        RUN_COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn vault_hash(canonical_vault: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        sha256_hex(canonical_vault.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        sha256_hex(canonical_vault.to_string_lossy().as_bytes())
    }
}

fn intent_root() -> PathBuf {
    bob_env::bob_cli_state_dir().join("vault-rewrite")
}

fn vault_intent_dir(canonical_vault: &Path) -> PathBuf {
    intent_root().join(vault_hash(canonical_vault))
}

/// Report whether this vault has an interrupted rewrite to recover. This is
/// the read-only half of `recover_pending`, used by vault-sync before it
/// decides whether to acquire the shared maintenance lock.
pub(crate) fn has_pending(vault: &Path) -> Result<bool, TxnFailure> {
    let canonical = match fs::canonicalize(vault) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(false);
        }
        Err(error) => {
            return Err(TxnFailure::new(
                "io",
                format!("could not resolve the vault path: {error}"),
                Some("check that the Bob vault exists and retry"),
            ));
        }
    };
    let dir = vault_intent_dir(&canonical);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(false);
        }
        Err(error) => {
            return Err(TxnFailure::new(
                "io",
                format!("could not read {}: {error}", dir.display()),
                Some("check the state directory and retry"),
            ));
        }
    };
    for entry in entries {
        let entry = entry.map_err(|error| {
            TxnFailure::new(
                "io",
                format!("could not read {}: {error}", dir.display()),
                Some("check the state directory and retry"),
            )
        })?;
        if entry.path().join(INTENT_FILE).exists() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn canonical_vault_string(vault: &Path) -> Result<String, TxnFailure> {
    fs::canonicalize(vault)
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|error| {
            TxnFailure::new(
                "io",
                format!("could not resolve the vault path: {error}"),
                Some("check that the Bob vault exists and retry"),
            )
        })
}

/// Reject absolute paths, parent escapes, and `.git/` targets before an
/// intent (or its recovery) touches the vault.
fn validated_relative(path: &str) -> Result<PathBuf, String> {
    let relative = PathBuf::from(path);
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(component, Component::ParentDir | Component::Prefix(_))
        })
    {
        return Err(format!("intent path escapes the vault: {path}"));
    }
    let text = path.replace('\\', "/");
    if text == ".git"
        || text.starts_with(".git/")
        || text.starts_with("./.git/")
    {
        return Err(format!("intent path targets .git: {path}"));
    }
    Ok(relative)
}

/// Write a new file and flush it to disk.
pub(super) fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use io::Write as _;

    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Flush the names in `dir` to disk where the platform supports it.
pub(super) fn sync_dir(dir: &Path) {
    if let Ok(handle) = fs::File::open(dir) {
        let _ = handle.sync_all();
    }
}

/// Write one file of a run directory, flushed to disk.
fn write_record(path: &Path, bytes: &[u8]) -> Result<(), TxnFailure> {
    write_synced(path, bytes).map_err(|error| {
        TxnFailure::new(
            "verify_failed",
            format!("could not write {}: {error}", path.display()),
            Some("check disk space and retry"),
        )
    })
}

fn before_copy(run_dir: &Path, index: usize) -> PathBuf {
    run_dir.join(format!("{index:04}.before"))
}

fn after_copy(run_dir: &Path, index: usize) -> PathBuf {
    run_dir.join(format!("{index:04}.after"))
}

/// Pick the trash destination for `file_name`: `.trash/<name>`, using
/// Obsidian's ` 2`, ` 3` suffixes on collision. Creates `.trash/`.
pub(crate) fn pick_trash_destination(
    vault: &Path,
    file_name: &str,
) -> Result<(PathBuf, String), TxnFailure> {
    let trash = vault.join(".trash");
    fs::create_dir_all(&trash).map_err(|error| {
        TxnFailure::new(
            "verify_failed",
            format!("could not create {}: {error}", trash.display()),
            Some("check vault permissions and retry"),
        )
    })?;
    let (stem, extension) = match file_name.rsplit_once('.') {
        Some((stem, extension))
            if !stem.is_empty() && !extension.is_empty() =>
        {
            (stem.to_string(), Some(extension.to_string()))
        }
        _ => (file_name.to_string(), None),
    };
    for attempt in 0.. {
        let candidate_name = if attempt == 0 {
            file_name.to_string()
        } else {
            match &extension {
                Some(extension) => {
                    format!(
                        "{} {}{}",
                        stem,
                        attempt + 1,
                        format!(".{extension}")
                    )
                }
                None => format!("{stem} {}", attempt + 1),
            }
        };
        let candidate = trash.join(&candidate_name);
        if !candidate.exists() {
            let relative = format!(".trash/{candidate_name}");
            return Ok((candidate, relative));
        }
    }
    unreachable!("trash suffix search always terminates")
}

fn write_intent_file(
    run_dir: &Path,
    intent: &VaultRewriteIntent,
) -> Result<(), TxnFailure> {
    let text = serde_json::to_string(intent).map_err(|error| {
        TxnFailure::new(
            "verify_failed",
            format!("could not serialize the vault-rewrite intent: {error}"),
            Some("check disk space and retry"),
        )
    })?;
    let temporary = run_dir.join(format!("{INTENT_FILE}.tmp"));
    write_record(&temporary, text.as_bytes())?;
    fs::rename(&temporary, run_dir.join(INTENT_FILE)).map_err(|error| {
        TxnFailure::new(
            "verify_failed",
            format!("could not install the vault-rewrite intent: {error}"),
            Some("check disk space and retry"),
        )
    })?;
    sync_dir(run_dir);
    Ok(())
}

/// Persist the intent before the first write: both images of every file
/// first, then `intent.json`, everything fsynced. Trash destinations are
/// pre-assigned so recovery can find trashed files after a crash.
pub(super) fn persist_intent(
    new: &NewIntent<'_>,
) -> Result<PersistedIntent, TxnFailure> {
    let NewIntent {
        vault,
        subject,
        base_head,
        exact,
        index: index_entries,
        files,
    } = *new;
    let canonical = canonical_vault_string(vault)?;
    let canonical_path = PathBuf::from(&canonical);
    let hash = vault_hash(&canonical_path);
    let run_id = new_run_id();
    let run_dir = intent_root().join(&hash).join(&run_id);
    fs::create_dir_all(&run_dir).map_err(|error| {
        TxnFailure::new(
            "verify_failed",
            format!("could not create {}: {error}", run_dir.display()),
            Some("check disk space and retry"),
        )
    })?;
    let mut journaled = Vec::with_capacity(files.len());
    for (index, file) in files.iter().enumerate() {
        validated_relative(file.path).map_err(|message| {
            TxnFailure::new(
                "verify_failed",
                format!("cannot journal {message}"),
                Some("retry the rewrite without that path"),
            )
        })?;
        if file.action == JournalAction::Trash && file.before_bytes.is_none() {
            return Err(TxnFailure::new(
                "verify_failed",
                format!("cannot trash {} without a before-image", file.path),
                Some("replan the rewrite and retry"),
            ));
        }
        if let Some(before) = file.before_bytes {
            write_record(&before_copy(&run_dir, index), before)?;
        }
        if let Some(after) = file.after_bytes {
            write_record(&after_copy(&run_dir, index), after)?;
        }
        let trash_destination = if file.action == JournalAction::Trash {
            let file_name = Path::new(file.path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("note.md");
            Some(pick_trash_destination(vault, file_name)?.1)
        } else {
            None
        };
        journaled.push(JournalFile {
            path: file.path.to_string(),
            action: file.action,
            before_sha256: file.before_bytes.map(sha256_hex),
            after_sha256: file.after_bytes.map(sha256_hex),
            mode: (file.action == JournalAction::Delete)
                .then(|| mode_of(&vault.join(file.path)))
                .flatten(),
            trash_destination,
        });
    }
    let intent = VaultRewriteIntent {
        schema_version: SCHEMA_VERSION,
        vault: canonical,
        vault_hash: hash,
        run_id: run_id.clone(),
        subject: subject.to_string(),
        base_head: base_head.map(str::to_string),
        expected_head: None,
        exact,
        index: Some(index_entries.clone()),
        files: journaled.clone(),
    };
    write_intent_file(&run_dir, &intent)?;
    if let Some(parent) = run_dir.parent() {
        sync_dir(parent);
    }
    Ok(PersistedIntent {
        run_dir,
        run_id,
        files: journaled,
    })
}

fn mode_of(path: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::metadata(path)
            .ok()
            .map(|metadata| metadata.permissions().mode())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

fn permissions_of(mode: Option<u32>) -> Option<fs::Permissions> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        mode.map(fs::Permissions::from_mode)
    }
    #[cfg(not(unix))]
    {
        let _ = mode;
        None
    }
}

/// Record the commit SHA in the intent after the commit, before removing
/// the intent. A crash in between still proves the commit.
pub(crate) fn record_commit(
    run_dir: &Path,
    sha: &str,
) -> Result<(), TxnFailure> {
    let mut intent = read_intent(run_dir).map_err(|message| {
        TxnFailure::new(
            "verify_failed",
            format!("rewrite committed but {message}"),
            Some("the commit is safe; remove the manifest and retry"),
        )
    })?;
    intent.expected_head = Some(sha.to_string());
    write_intent_file(run_dir, &intent)
}

/// Update one trash destination after an install-time collision bump.
pub(crate) fn record_trash_destination(
    run_dir: &Path,
    index: usize,
    destination: &str,
) -> Result<(), TxnFailure> {
    let mut intent = read_intent(run_dir).map_err(|message| {
        TxnFailure::new(
            "verify_failed",
            format!("trashed a file but {message}"),
            Some("the trash copy is safe; remove the manifest and retry"),
        )
    })?;
    let Some(entry) = intent.files.get_mut(index) else {
        return Err(TxnFailure::new(
            "verify_failed",
            "trashed a file but the intent has no matching entry".to_string(),
            Some("the trash copy is safe; remove the manifest and retry"),
        ));
    };
    entry.trash_destination = Some(destination.to_string());
    write_intent_file(run_dir, &intent)
}

/// Remove a completed or rolled-back intent. The manifest goes first, so a
/// crash in between never leaves one whose copies are gone.
pub(crate) fn clear_intent(run_dir: &Path) {
    let _ = fs::remove_file(run_dir.join(INTENT_FILE));
    let _ = fs::remove_dir_all(run_dir);
}

fn read_intent(run_dir: &Path) -> Result<VaultRewriteIntent, String> {
    let path = run_dir.join(INTENT_FILE);
    let text = fs::read_to_string(&path).map_err(|error| {
        format!("could not read {}: {error}", path.display())
    })?;
    serde_json::from_str::<VaultRewriteIntent>(&text).map_err(|error| {
        format!("ignoring malformed intent at {} ({error})", path.display())
    })
}

fn recovery_hint() -> String {
    "run bob vault-sync on this host to recover the interrupted rewrite"
        .to_string()
}

fn pending_error(manifest: &Path, detail: impl Into<String>) -> TxnFailure {
    TxnFailure::new(
        RECOVERY_PENDING_CODE,
        format!(
            "interrupted vault rewrite is pending (manifest {}); {}; {}",
            manifest.display(),
            detail.into(),
            recovery_hint(),
        ),
        Some(recovery_hint()),
    )
}

/// Recover every pending intent for this vault. Runs under the caller's
/// lock: `vault_rewrite::run` before planning, and the vault-sync
/// pre-cycle. Returns one warning when intents rolled back.
pub(crate) fn recover_pending(
    vault: &Path,
    child_env: &ob::ChildEnv,
) -> Result<Option<String>, TxnFailure> {
    let canonical = match fs::canonicalize(vault) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => {
            return Err(TxnFailure::new(
                "io",
                format!("could not resolve the vault path: {error}"),
                Some("check that the Bob vault exists and retry"),
            ));
        }
    };
    let dir = vault_intent_dir(&canonical);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => {
            return Err(TxnFailure::new(
                "io",
                format!("could not read {}: {error}", dir.display()),
                Some("check the state directory and retry"),
            ));
        }
    };
    let (mut run_dirs, abandoned): (Vec<PathBuf>, Vec<PathBuf>) = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .partition(|path| path.join(INTENT_FILE).exists());
    // Nothing was written before the manifest existed, and nothing is left to
    // undo after it is gone. Every writer holds the lock this runs under.
    for run_dir in abandoned {
        let _ = fs::remove_dir_all(run_dir);
    }
    run_dirs.sort();
    let mut notices = Vec::new();
    for run_dir in run_dirs {
        if let Some(notice) =
            recover_one(vault, child_env, &canonical, &run_dir)?
        {
            notices.push(notice);
        }
    }
    Ok(notices.into_iter().next())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileState {
    Before,
    After,
    Neither,
}

fn live_state(vault: &Path, file: &JournalFile, exact: bool) -> FileState {
    if exact && guarded::refuse_links(vault, &file.path).is_err() {
        return FileState::Neither;
    }
    let live = fs::read(vault.join(&file.path)).ok();
    let live_sha = live.as_deref().map(sha256_hex);
    match file.action {
        // Absence is one image of a create or delete, and has no hash.
        JournalAction::Rewrite
        | JournalAction::Create
        | JournalAction::Delete => {
            if live_sha == file.before_sha256 {
                FileState::Before
            } else if live_sha == file.after_sha256 {
                FileState::After
            } else {
                FileState::Neither
            }
        }
        JournalAction::Trash => {
            if live_sha == file.before_sha256 {
                return FileState::Before;
            }
            if live.is_some() {
                return FileState::Neither;
            }
            let Some(destination) = file.trash_destination.as_deref() else {
                return FileState::Neither;
            };
            let dest_bytes = fs::read(vault.join(destination)).ok();
            if dest_bytes.as_deref().map(sha256_hex) == file.before_sha256 {
                FileState::After
            } else {
                FileState::Neither
            }
        }
    }
}

fn commit_subject(
    vault: &Path,
    child_env: &ob::ChildEnv,
    sha: &str,
) -> Option<String> {
    let output = ob::git_command(vault, child_env)
        .args(["log", "-1", "--format=%s", sha])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn is_ancestor(
    vault: &Path,
    child_env: &ob::ChildEnv,
    ancestor: &str,
    head: &str,
) -> bool {
    ob::git_command(vault, child_env)
        .args(["merge-base", "--is-ancestor", ancestor, head])
        .output()
        .is_ok_and(|output| output.status.success())
}

/// True when the recorded commit SHA exists with the expected subject
/// and is an ancestor of HEAD. A generic matching subject alone never
/// proves it.
fn commit_proves(
    vault: &Path,
    child_env: &ob::ChildEnv,
    intent: &VaultRewriteIntent,
    head: &str,
) -> bool {
    let Some(expected) = intent.expected_head.as_deref() else {
        return false;
    };
    commit_subject(vault, child_env, expected)
        .is_some_and(|subject| subject == intent.subject)
        && is_ancestor(vault, child_env, expected, head)
}

/// True when HEAD is a new commit that carries the expected subject and its
/// tree holds every after-image. Covers a crash between the commit and
/// recording the SHA.
fn head_tree_proves(
    vault: &Path,
    child_env: &ob::ChildEnv,
    intent: &VaultRewriteIntent,
    head: &str,
    run_dir: &Path,
) -> bool {
    if intent.base_head.as_deref() == Some(head)
        || commit_subject(vault, child_env, head)
            .is_none_or(|subject| subject != intent.subject)
    {
        return false;
    }
    intent.files.iter().enumerate().all(|(index, file)| {
        // `git show <head>:<path>` prints the committed bytes; deleted and
        // trashed paths must be absent from the tree.
        let committed = ob::git_command(vault, child_env)
            .args(["show", &format!("{head}:{}", file.path)])
            .output();
        match (committed, file.after_sha256.as_deref()) {
            (Ok(result), Some(sha)) if result.status.success() => {
                sha256_hex(&result.stdout) == sha
                    || commits_as(
                        vault,
                        child_env,
                        head,
                        &file.path,
                        &after_copy(run_dir, index),
                    )
            }
            (Ok(result), None) => !result.status.success(),
            _ => false,
        }
    })
}

/// Whether `head` holds at `path` what Git makes of the bytes in `copy`. The
/// two differ when attributes normalize line endings.
fn commits_as(
    vault: &Path,
    child_env: &ob::ChildEnv,
    head: &str,
    path: &str,
    copy: &Path,
) -> bool {
    let object = |command: &mut std::process::Command| {
        command
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| output.stdout)
    };
    let committed = object(
        ob::git_command(vault, child_env)
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("{head}:{path}")),
    );
    let expected = object(
        ob::git_command(vault, child_env)
            .arg("hash-object")
            .arg(format!("--path={path}"))
            .arg(copy),
    );
    committed.is_some() && committed == expected
}

fn recover_one(
    vault: &Path,
    child_env: &ob::ChildEnv,
    canonical: &Path,
    run_dir: &Path,
) -> Result<Option<String>, TxnFailure> {
    let manifest = run_dir.join(INTENT_FILE);
    let intent = read_intent(run_dir).map_err(|message| {
        pending_error(&manifest, format!("{message}; remove it to proceed"))
    })?;
    if !(1..=SCHEMA_VERSION).contains(&intent.schema_version) {
        return Err(pending_error(
            &manifest,
            format!(
                "unsupported intent schema {}; remove it to proceed",
                intent.schema_version
            ),
        ));
    }
    if Path::new(&intent.vault) != canonical {
        return Err(pending_error(
            &manifest,
            format!(
                "ignoring intent for another vault ({}); remove it to proceed",
                intent.vault
            ),
        ));
    }
    for file in &intent.files {
        if let Err(message) = validated_relative(&file.path) {
            return Err(pending_error(&manifest, message));
        }
        if let Some(destination) = file.trash_destination.as_deref()
            && let Err(message) = validated_relative(destination)
        {
            return Err(pending_error(&manifest, message));
        }
    }
    let head = super::git_head(vault, child_env).map_err(|detail| {
        pending_error(
            &manifest,
            format!("could not read the vault HEAD: {detail}"),
        )
    })?;
    if commit_proves(vault, child_env, &intent, &head)
        || head_tree_proves(vault, child_env, &intent, &head, run_dir)
    {
        remove_temporaries(vault, &intent);
        clear_intent(run_dir);
        return Ok(None);
    }
    if intent.base_head.as_deref() != Some(head.as_str()) {
        return Err(pending_error(
            &manifest,
            format!(
                "the vault moved since the rewrite began (HEAD {head} is not the recorded base {}); left the intent in place",
                intent.base_head.as_deref().unwrap_or("(unborn)"),
            ),
        ));
    }
    let states = intent
        .files
        .iter()
        .map(|file| live_state(vault, file, intent.exact))
        .collect::<Vec<_>>();
    let mut neither = intent
        .files
        .iter()
        .zip(&states)
        .filter(|(_, state)| **state == FileState::Neither)
        .map(|(file, _)| file.path.clone())
        .collect::<Vec<_>>();
    if !neither.is_empty() {
        neither.sort();
        return Err(pending_error(
            &manifest,
            format!(
                "{} path(s) hold neither the before- nor the after-image: {}",
                neither.len(),
                neither.join(", "),
            ),
        ));
    }
    let mut failures = Vec::new();
    for (index, (file, state)) in intent.files.iter().zip(states).enumerate() {
        if let Err(message) =
            rollback_file(vault, run_dir, &intent.run_id, index, file, state)
        {
            failures.push(format!("{}: {message}", file.path));
        }
    }
    if let Some(index) = &intent.index
        && let Err(message) = index.restore(vault, child_env)
    {
        failures.push(format!("the Git index: {message}"));
    }
    if !failures.is_empty() {
        failures.sort();
        return Err(pending_error(
            &manifest,
            format!("rollback failed: {}", failures.join("; ")),
        ));
    }
    remove_temporaries(vault, &intent);
    clear_intent(run_dir);
    Ok(Some(format!(
        "recovered: rolled back an interrupted vault rewrite '{}' ({} file(s))",
        intent.subject,
        intent.files.len(),
    )))
}

/// Remove new bytes that a crash left waiting beside the files.
fn remove_temporaries(vault: &Path, intent: &VaultRewriteIntent) {
    for (index, file) in intent.files.iter().enumerate() {
        let _ = fs::remove_file(guarded::temporary_path(
            &vault.join(&file.path),
            &intent.run_id,
            index,
        ));
    }
}

fn rollback_file(
    vault: &Path,
    run_dir: &Path,
    run_id: &str,
    index: usize,
    file: &JournalFile,
    state: FileState,
) -> Result<(), String> {
    let absolute = vault.join(&file.path);
    let temporary = guarded::temporary_path(&absolute, run_id, index);
    let before = || {
        let copy = before_copy(run_dir, index);
        fs::read(&copy).map_err(|error| {
            format!("could not read {}: {error}", copy.display())
        })
    };
    match (file.action, state) {
        (_, FileState::Before) => Ok(()),
        (JournalAction::Rewrite, FileState::After) => {
            guarded::restore(&absolute, &temporary, &before()?)
                .map_err(|error| format!("could not restore: {error}"))
        }
        (JournalAction::Delete, FileState::After) => guarded::put_deleted_back(
            &absolute,
            &temporary,
            &before()?,
            permissions_of(file.mode),
        )
        .map_err(|error| match error {
            CreateError::Appeared => {
                "a new file appeared at the deleted path".to_string()
            }
            CreateError::Failed(detail) => {
                format!("could not restore: {detail}")
            }
        }),
        (JournalAction::Create, FileState::After) => fs::remove_file(&absolute)
            .map_err(|error| format!("could not remove: {error}")),
        (JournalAction::Trash, FileState::After) => {
            let destination =
                file.trash_destination.as_deref().ok_or_else(|| {
                    "the trash destination was never recorded".to_string()
                })?;
            let absolute_dest = vault.join(destination);
            let before = file.before_sha256.as_deref().ok_or_else(|| {
                "the trash before-image is missing".to_string()
            })?;
            if absolute.exists() {
                return Err(
                    "a new file appeared at the trashed path".to_string()
                );
            }
            let current = fs::read(&absolute_dest).map_err(|error| {
                format!("could not read {}: {error}", absolute_dest.display())
            })?;
            if sha256_hex(&current) != *before {
                return Err(format!(
                    "the trash copy at {destination} no longer holds the before-image"
                ));
            }
            fs::rename(&absolute_dest, &absolute).map_err(|error| {
                format!("could not move back from {destination}: {error}")
            })
        }
        (_, FileState::Neither) => {
            Err("the file holds neither image".to_string())
        }
    }
}
