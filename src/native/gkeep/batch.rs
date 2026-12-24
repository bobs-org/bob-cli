//! One batch: some Keep notes written as tasks into one vault note.
//!
//! A batch owns one receipt file. The receipt is prepared before the note is
//! touched, the note is replaced only if nobody changed it meanwhile, and
//! the tasks are read back before the receipt calls them verified. A run
//! that fills several notes writes one batch per note, so a batch that fails
//! never costs another its tasks.
//!
//! [`recover`] settles the batches an interrupted run left behind.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use super::{
    images::{self, SavedPictures},
    imports::{
        self, EntryState, ImportEntry, ReceiptAttachment, Store,
        TransactionFile,
    },
    model::KeepNote,
    GkeepError,
};
use crate::native::{
    agent_tags, capture, env as bob_env, note_tasks, ob,
    task_settle::SettleContext,
};

/// One Keep note and the task block that settles it.
#[derive(Debug, Clone)]
pub(super) struct WriteItem {
    /// The note as Keep has it, tags included.
    pub(super) note: KeepNote,
    /// The vault-relative note that gets the task.
    pub(super) dest: String,
    pub(super) markdown: String,
    /// What the receipt will say about the note's attachments.
    pub(super) attachments: Option<Vec<ReceiptAttachment>>,
}

/// Task blocks as one insertion.
pub(super) fn joined_markdown(items: &[WriteItem]) -> String {
    items
        .iter()
        .map(|item| item.markdown.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Writes batches into one vault. The caller holds the vault lock.
pub(super) struct BatchWriter<'a> {
    bob_dir: &'a Path,
    /// Set when the run commits what it writes.
    git: Option<&'a ob::ChildEnv>,
    settings: note_tasks::NoteTaskSettings,
    settle: SettleContext,
}

/// A batch that is in its note, with its receipt on disk.
#[derive(Debug)]
pub(super) struct Batch {
    pub(super) dest: String,
    receipt: PathBuf,
    /// The tasks that were read back.
    pub(super) written: Vec<WriteItem>,
    /// Keep ids of the tasks that were not. Their entries stay prepared.
    pub(super) unverified: Vec<String>,
    pictures: Vec<PathBuf>,
    baseline: BTreeMap<String, usize>,
}

impl Batch {
    /// Every vault path the batch has to commit together.
    pub(super) fn paths(&self) -> impl Iterator<Item = PathBuf> + '_ {
        [PathBuf::from(&self.dest), self.receipt.clone()]
            .into_iter()
            .chain(self.pictures.iter().cloned())
    }
}

impl<'a> BatchWriter<'a> {
    pub(super) fn new(
        bob_dir: &'a Path,
        git: Option<&'a ob::ChildEnv>,
    ) -> Self {
        Self {
            bob_dir,
            git,
            settings: note_tasks::read_settings(bob_dir),
            settle: SettleContext::for_vault(bob_dir),
        }
    }

    /// Write `render`'s tasks into `dest`. It is called with the note's own
    /// indent unit, and again when the note changed before the swap.
    ///
    /// On an error nothing in the batch counts as written. What did reach
    /// the disk is settled by the next [`recover`]. Pictures the note now
    /// links are kept.
    pub(super) fn write(
        &self,
        dest: &str,
        pictures: &mut SavedPictures,
        render: impl Fn(&str) -> Vec<WriteItem>,
    ) -> Result<Batch, GkeepError> {
        let path = self.bob_dir.join(dest);
        let (mut receipt, mut file, items) =
            self.install(dest, &path, pictures, render)?;
        receipt.keep();
        fail_if_injected("BOB_GKEEP_TEST_FAIL_AFTER_TARGET", dest)?;

        // Verify: complete parsed blocks at task boundaries, open top-level
        // tasks, baseline-plus-inserted multiplicity. Never URL, substring,
        // or fingerprint presence alone. A task whose picture no longer
        // holds the saved bytes is not proven either.
        let contents = fs::read_to_string(&path)
            .map_err(|error| read_error("re-read", &path, &error))?;
        let mut proven = verify_writes(
            &contents,
            &items,
            &self.settings,
            &file.baseline_counts,
        );
        for (ok, entry) in proven.iter_mut().zip(&file.entries) {
            *ok = *ok && entry.copies_are_intact(self.bob_dir);
        }

        // Only proven entries become receipts. The others keep their
        // evidence and never inherit a sibling's state.
        let digest = imports::sha256_hex(contents.as_bytes());
        for (entry, ok) in file.entries.iter_mut().zip(&proven) {
            if *ok {
                entry.finalize(&digest);
            }
        }
        file.after_sha256 = Some(digest);
        fail_if_injected("BOB_GKEEP_TEST_FAIL_AFTER_VERIFY", dest)?;
        imports::persist_verified(&receipt.path, &file)
            .map_err(|error| store_error("persist", &error))?;
        images::record_origins(self.bob_dir, verified_entries(&file));
        fail_if_injected("BOB_GKEEP_TEST_FAIL_AFTER_RECEIPT", dest)?;

        let mut written = Vec::new();
        let mut unverified = Vec::new();
        for (item, ok) in items.into_iter().zip(proven) {
            if ok {
                written.push(item);
            } else {
                unverified.push(item.note.id);
            }
        }
        Ok(Batch {
            dest: dest.to_string(),
            receipt: imports::vault_rel(self.bob_dir, &receipt.path),
            written,
            unverified,
            pictures: verified_entries(&file)
                .flat_map(ImportEntry::copies)
                .map(|(path, _)| PathBuf::from(path))
                .collect(),
            baseline: file.baseline_counts,
        })
    }

    /// Prepare the receipt and swap the note, retrying once with the note's
    /// new content when someone saved it in between.
    fn install(
        &self,
        dest: &str,
        path: &Path,
        pictures: &mut SavedPictures,
        render: impl Fn(&str) -> Vec<WriteItem>,
    ) -> Result<(PreparedReceipt, TransactionFile, Vec<WriteItem>), GkeepError>
    {
        let mut before = fs::read(path).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                missing_note(dest)
            } else {
                read_error("read", path, &error)
            }
        })?;
        let mut receipt: Option<PreparedReceipt> = None;
        loop {
            let text = String::from_utf8_lossy(&before).into_owned();
            let indent =
                capture::dominant_indent_unit(&capture::line_spans(&text))
                    .unwrap_or("\t");
            let items = render(indent);
            let after = self.insert(dest, &text, &items);
            refuse_agent_requests(&text, &after)?;
            let file = TransactionFile {
                schema_version: imports::SCHEMA_VERSION,
                // A retry describes the same batch again.
                transaction_id: receipt
                    .as_ref()
                    .map_or_else(imports::new_transaction_id, |receipt| {
                        receipt.id.clone()
                    }),
                destination: dest.to_string(),
                before_sha256: imports::sha256_hex(&before),
                after_sha256: Some(imports::sha256_hex(after.as_bytes())),
                baseline_counts: baseline_counts(&text, &self.settings, &items),
                entries: items.iter().map(prepared_entry).collect(),
            };
            let retry = receipt.is_some();
            let prepared = match receipt.take() {
                Some(prepared) => {
                    imports::persist_verified(&prepared.path, &file)
                        .map_err(|error| store_error("update", &error))?;
                    prepared
                }
                None => self.prepare(&file)?,
            };
            let mut prepared = prepared;
            if !retry
                && let Err(error) =
                    fail_if_injected("BOB_GKEEP_TEST_FAIL_AFTER_PREPARE", dest)
            {
                // A crash here would leave the receipt behind.
                prepared.keep();
                return Err(error);
            }
            let temp = write_temp(path, &after)
                .map_err(|error| read_error("write", path, &error))?;
            maybe_run_before_rename_hook();
            let current = fs::read(path).map_err(|error| {
                let _ = fs::remove_file(&temp);
                read_error("re-read", path, &error)
            })?;
            if current == before {
                let renamed = finish_rename(&temp, path);
                if renamed.is_ok() || !temp.exists() {
                    // The note links the pictures now, even if syncing its
                    // directory failed: they belong to the vault.
                    prepared.keep();
                    pictures.keep(
                        self.bob_dir,
                        file.entries
                            .iter()
                            .flat_map(ImportEntry::copies)
                            .map(|(path, _)| path),
                    );
                }
                renamed.map_err(|error| {
                    let _ = fs::remove_file(&temp);
                    read_error("write", path, &error)
                })?;
                return Ok((prepared, file, items));
            }
            let _ = fs::remove_file(&temp);
            if retry {
                return Err(GkeepError::runtime(
                    "conflict",
                    format!(
                        "the target note {dest} changed during pull; re-run `bob gkeep pull`"
                    ),
                ));
            }
            before = current;
            receipt = Some(prepared);
        }
    }

    /// `text` with the tasks in place. Settling groups them with badges and
    /// applies the local future-schedule Blocked rule, so a later reconcile
    /// plans nothing note-local.
    fn insert(&self, dest: &str, text: &str, items: &[WriteItem]) -> String {
        let (inserted, _) =
            capture::insert_task_line(text, &joined_markdown(items));
        let settled =
            self.settle.settle_written_note(Path::new(dest), &inserted);
        if settled.changed {
            settled.contents
        } else {
            inserted
        }
    }

    fn prepare(
        &self,
        file: &TransactionFile,
    ) -> Result<PreparedReceipt, GkeepError> {
        if let Some(child_env) = self.git {
            let receipt = PathBuf::from(imports::IMPORTS_DIR)
                .join(format!("{}.json", file.transaction_id));
            imports::preflight_trackable(
                self.bob_dir,
                child_env,
                &[PathBuf::from(&file.destination), receipt],
            )
            .map_err(imports::TrackError::into_gkeep)?;
        }
        let path = imports::persist_prepared(self.bob_dir, file)
            .map_err(|error| store_error("persist", &error))?;
        Ok(PreparedReceipt {
            id: file.transaction_id.clone(),
            path,
            settled: false,
        })
    }

    /// Whether the commit holds the tasks that were verified, so an editor
    /// save in between can't be taken for the verified write.
    pub(super) fn confirm_committed(
        &self,
        batch: &Batch,
    ) -> Result<(), GkeepError> {
        let Some(child_env) = self.git else {
            return Ok(());
        };
        let committed = ob::git_command(self.bob_dir, child_env)
            .arg("show")
            .arg(format!("HEAD:{}", batch.dest))
            .output();
        let Ok(committed) = committed else {
            return Ok(());
        };
        let proven = !committed.status.success()
            || verify_writes(
                &String::from_utf8_lossy(&committed.stdout),
                &batch.written,
                &self.settings,
                &batch.baseline,
            )
            .into_iter()
            .all(|ok| ok);
        if proven {
            return Ok(());
        }
        Err(GkeepError::runtime(
            "vault",
            format!(
                "the target note {} changed during commit and the verified content cannot be established; evidence retained, Keep untouched",
                batch.dest
            ),
        ))
    }
}

/// A receipt whose tasks are not in the note yet. Dropping it takes it back:
/// left behind, a write that never happened reads as one nobody can prove as
/// soon as the note is edited.
struct PreparedReceipt {
    id: String,
    path: PathBuf,
    settled: bool,
}

impl PreparedReceipt {
    /// The note has the tasks, so the receipt stays.
    fn keep(&mut self) {
        self.settled = true;
    }
}

impl Drop for PreparedReceipt {
    fn drop(&mut self) {
        if !self.settled {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// The error for a destination that is not in the vault.
pub(super) fn missing_note(dest: &str) -> GkeepError {
    GkeepError::setup("target", format!("target note {dest} does not exist"))
        .with_hint("create it or set gkeep.target")
}

fn read_error(verb: &str, path: &Path, error: &io::Error) -> GkeepError {
    GkeepError::runtime("vault", format!("{verb} {}: {error}", path.display()))
}

fn store_error(verb: &str, error: &imports::ImportsError) -> GkeepError {
    GkeepError::runtime(
        "vault",
        format!("{verb} the gkeep import store: {error}"),
    )
}

/// Agents cannot request agents: a write that would add a live `#agent`
/// family tag or a `sase` block refuses while `agent.name_env` names an
/// agent, dry runs included.
pub(super) fn refuse_agent_requests(
    before: &str,
    after: &str,
) -> Result<(), GkeepError> {
    agent_tags::refuse_added_for_agent([(before, after)]).map_err(|message| {
        GkeepError::setup(agent_tags::AGENT_REQUEST_REFUSED, message).with_hint(
            "only Bryan adds agent requests; run `bob gkeep pull` yourself",
        )
    })
}

/// Undocumented test hook (debug builds only): a shell snippet run just
/// before each compare-and-swap re-read so tests can simulate Obsidian
/// racing the rename.
#[cfg(debug_assertions)]
fn maybe_run_before_rename_hook() {
    if let Ok(script) = bob_env::var("BOB_GKEEP_TEST_BEFORE_RENAME")
        && !script.trim().is_empty()
    {
        let _ = std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .status();
    }
}

#[cfg(not(debug_assertions))]
fn maybe_run_before_rename_hook() {}

/// Debug-only fault injection for transaction and recovery tests.
///
/// The variable is `1` to stop every batch at this step, or one destination
/// to stop only that note's batch.
#[cfg(debug_assertions)]
pub(super) fn fail_if_injected(
    name: &str,
    dest: &str,
) -> Result<(), GkeepError> {
    match bob_env::var(name) {
        Ok(value) if value.trim() == "1" || value.trim() == dest => Err(
            GkeepError::runtime("vault", format!("injected failure: {name}")),
        ),
        _ => Ok(()),
    }
}

#[cfg(not(debug_assertions))]
pub(super) fn fail_if_injected(
    _name: &str,
    _dest: &str,
) -> Result<(), GkeepError> {
    Ok(())
}

/// Write `contents` to a synced temp file beside `target`, with the target's
/// permissions. The caller re-reads the target and renames with
/// [`finish_rename`] immediately after.
fn write_temp(target: &Path, contents: &str) -> io::Result<PathBuf> {
    let permissions = fs::metadata(target)?.permissions();
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "gkeep_inbox.md".to_string());
    let mut attempt = 0;
    let temp = loop {
        let candidate = parent
            .join(format!(".{file_name}.tmp.{}-{attempt}", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                drop(file);
                break candidate;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                attempt += 1;
                if attempt > 100 {
                    return Err(error);
                }
            }
            Err(error) => return Err(error),
        }
    };
    let outcome = (|| -> io::Result<()> {
        fs::write(&temp, contents)?;
        fs::set_permissions(&temp, permissions)?;
        File::open(&temp)?.sync_all()
    })();
    if outcome.is_err() {
        let _ = fs::remove_file(&temp);
    }
    outcome.map(|()| temp)
}

/// Rename a synced temp file onto `target` and fsync the parent dir.
fn finish_rename(temp: &Path, target: &Path) -> io::Result<()> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::rename(temp, target)?;
    File::open(parent)?.sync_all()
}

/// The receipt entry that says what is about to be written.
fn prepared_entry(item: &WriteItem) -> ImportEntry {
    ImportEntry {
        id: item.note.id.clone(),
        fp: item.note.content.fingerprint(),
        url: item.note.url.clone().filter(|url| !url.trim().is_empty()),
        path: item.dest.clone(),
        block_digest: imports::block_digest(&item.markdown),
        intended: Some(item.markdown.clone()),
        state: EntryState::Prepared,
        dest_digest: None,
        attachments: item.attachments.clone(),
    }
}

fn verified_entries(
    file: &TransactionFile,
) -> impl Iterator<Item = &ImportEntry> {
    file.entries
        .iter()
        .filter(|entry| entry.state == EntryState::Verified)
}

/// Which unfinished batches a command settles.
#[derive(Debug, Clone, Copy)]
pub(super) enum RecoveryScope<'a> {
    /// A pull: every batch a pull left, whatever note it was for, because
    /// its tasks are missing from the history until then. A `migrate-tasks`
    /// batch waits for its own command, unless this pull is about to write
    /// the same note.
    Pull { writing: &'a BTreeSet<String> },
    /// `migrate-tasks`: everything left in one note.
    Note(&'a str),
}

impl RecoveryScope<'_> {
    fn covers(self, file: &TransactionFile) -> bool {
        match self {
            Self::Pull { writing } => {
                !file.is_migration() || writing.contains(&file.destination)
            }
            Self::Note(dest) => file.destination == dest,
        }
    }
}

/// The import store after recovery.
#[derive(Debug)]
pub(super) struct Recovery {
    pub(super) store: Store,
    /// Batches that could not be settled. Their evidence stays.
    pub(super) stuck: Vec<StuckBatch>,
}

/// An unfinished batch nobody can prove or rule out.
#[derive(Debug)]
pub(super) struct StuckBatch {
    pub(super) dest: String,
    /// The Keep notes it may or may not have written.
    pub(super) notes: Vec<String>,
    pub(super) error: GkeepError,
}

impl Recovery {
    /// The store, or the first batch that could not be settled.
    pub(super) fn complete(self) -> Result<Store, GkeepError> {
        match self.stuck.into_iter().next() {
            Some(stuck) => Err(stuck.error),
            None => Ok(self.store),
        }
    }
}

/// Settle the unfinished batches in `scope`, under the vault lock.
///
/// - Prepared, and the note still equals its before-image: no import
///   happened; the stale receipt is removed so the batch safely retries.
/// - Installed, and the receipt still prepared: the recorded tasks are
///   verified and the receipt finished, without appending again.
/// - Verified but not committed: the caller commits before any archive.
/// - The note was edited or moved, and the recorded tasks cannot be proven:
///   the batch is stuck, with its evidence and the Keep notes retained.
pub(super) fn recover(
    bob_dir: &Path,
    scope: RecoveryScope,
    settings: &note_tasks::NoteTaskSettings,
) -> Result<Recovery, GkeepError> {
    let files = imports::read_all(bob_dir)
        .map_err(|error| store_error("read", &error))?;
    let mut recovery = Recovery {
        store: Vec::with_capacity(files.len()),
        stuck: Vec::new(),
    };
    for (path, file) in files {
        if imports::is_completed(&file) || !scope.covers(&file) {
            recovery.store.push((path, file));
            continue;
        }
        match recover_batch(bob_dir, &path, &file, settings) {
            Ok(Some(settled)) => recovery.store.push((path, settled)),
            Ok(None) => {}
            Err(error) => {
                recovery.stuck.push(StuckBatch {
                    dest: file.destination.clone(),
                    notes: file
                        .entries
                        .iter()
                        .filter(|entry| entry.state == EntryState::Prepared)
                        .map(|entry| entry.id.clone())
                        .collect(),
                    error,
                });
                recovery.store.push((path, file));
            }
        }
    }
    Ok(recovery)
}

/// Settle one unfinished batch. `None` means it never happened.
fn recover_batch(
    bob_dir: &Path,
    tx_path: &Path,
    file: &TransactionFile,
    settings: &note_tasks::NoteTaskSettings,
) -> Result<Option<TransactionFile>, GkeepError> {
    let dest_path = bob_dir.join(&file.destination);
    let current_bytes = fs::read(&dest_path).map_err(|error| {
        if error.kind() != io::ErrorKind::NotFound {
            return read_error("read", &dest_path, &error);
        }
        GkeepError::runtime(
            "vault",
            format!(
                "unresolved gkeep import {}: destination {} is missing ({error}); evidence retained at {}; Keep content untouched",
                file.transaction_id,
                file.destination,
                tx_path.display()
            ),
        )
    })?;
    let current_sha = imports::sha256_hex(&current_bytes);
    if current_sha == file.before_sha256 {
        // No import happened; safely retry with current inputs.
        fs::remove_file(tx_path).map_err(|error| {
            GkeepError::runtime(
                "vault",
                format!(
                    "remove stale gkeep import {}: {error}",
                    tx_path.display()
                ),
            )
        })?;
        return Ok(None);
    }
    // Offline visual migrations prepare an exact file post-image before
    // removing a legacy marker. If that whole post-image is installed, it is
    // stronger recovery proof than a top-level task-boundary scan (which
    // intentionally does not model nested task ownership).
    if file.after_sha256.as_deref() == Some(current_sha.as_str()) {
        return finish_recovery(bob_dir, tx_path, file, &current_sha).map(Some);
    }
    // Installed, then edited elsewhere: count the recorded tasks at task
    // boundaries without appending again.
    let mut blocks = BTreeMap::new();
    let mut inserted: BTreeMap<String, usize> = BTreeMap::new();
    for entry in &file.entries {
        if entry.state == EntryState::Prepared
            && let Some(intended) = &entry.intended
        {
            blocks.insert(entry.block_digest.clone(), intended.clone());
            *inserted.entry(entry.block_digest.clone()).or_default() += 1;
        }
    }
    let contents = String::from_utf8_lossy(&current_bytes);
    let found = task_boundary_counts(&contents, settings, &blocks);
    let count = |counts: &BTreeMap<String, usize>, digest: &str| {
        counts.get(digest).copied().unwrap_or(0)
    };
    let proven = inserted.iter().all(|(digest, inserted)| {
        count(&found, digest) == count(&file.baseline_counts, digest) + inserted
    });
    if proven {
        return finish_recovery(bob_dir, tx_path, file, &current_sha).map(Some);
    }
    // Never overwrite edits, or guess that the URL proves the write.
    Err(GkeepError::runtime(
        "vault",
        format!(
            "unresolved gkeep import {}: destination {} changed and the intended task blocks cannot be proven (expected baseline-plus-inserted multiplicity not found); evidence retained at {}; resolve manually and re-run `bob gkeep pull`",
            file.transaction_id,
            file.destination,
            tx_path.display()
        ),
    ))
}

/// Finish a recovered transaction: its prepared entries become receipts. A
/// picture that did not survive is left off, so the next plan imports it
/// again instead of every pull stopping on it.
fn finish_recovery(
    bob_dir: &Path,
    tx_path: &Path,
    file: &TransactionFile,
    current_sha: &str,
) -> Result<TransactionFile, GkeepError> {
    let mut finalized = file.clone();
    finalized.after_sha256 = Some(current_sha.to_string());
    let mut recovered = Vec::new();
    for entry in &mut finalized.entries {
        if entry.state == EntryState::Prepared {
            entry.finalize(current_sha);
            entry.forget_lost_copies(bob_dir);
            recovered.push(entry.clone());
        }
    }
    imports::persist_verified(tx_path, &finalized)
        .map_err(|error| store_error("finalize", &error))?;
    images::record_origins(bob_dir, recovered.iter());
    Ok(finalized)
}

/// Take lost pictures off receipts that never reached Git.
///
/// The crash that left a receipt uncommitted can also cost it a picture,
/// and archiving its note would hide the only other copy. A committed
/// receipt never changes: there, a missing picture was deleted on purpose.
pub(super) fn reopen_uncommitted_losses(
    bob_dir: &Path,
    child_env: &ob::ChildEnv,
    store: &mut Store,
    notes: &[KeepNote],
) -> Result<(), GkeepError> {
    for (tx_path, file) in store {
        let lost_one = |entry: &ImportEntry| {
            notes.iter().any(|note| note.id == entry.id)
                && entry.copies().any(|(path, _)| !bob_dir.join(path).exists())
        };
        if !verified_entries(file).any(lost_one) {
            continue;
        }
        let receipt_rel = imports::vault_rel(bob_dir, tx_path);
        if imports::matches_head(bob_dir, child_env, &receipt_rel)
            .map_err(|error| GkeepError::runtime("commit", error))?
        {
            continue;
        }
        for entry in &mut file.entries {
            if entry.state == EntryState::Verified {
                entry.forget_lost_copies(bob_dir);
            }
        }
        imports::persist_verified(tx_path, file)
            .map_err(|error| store_error("update", &error))?;
    }
    Ok(())
}

/// Commit `extra` plus every receipt of `notes` that is not in `HEAD` yet,
/// each with its recorded destination and pictures, in one scoped commit.
///
/// Other dirty or staged files remain untouched. A receipt already unchanged
/// in `HEAD` is skipped, so a repeat pull cannot create an empty commit.
pub(super) fn commit_imports<'a>(
    bob_dir: &Path,
    child_env: &ob::ChildEnv,
    message: &str,
    store: &Store,
    notes: impl Iterator<Item = &'a KeepNote>,
    extra: impl Iterator<Item = PathBuf>,
) -> Result<Option<String>, GkeepError> {
    let mut paths: BTreeSet<PathBuf> = extra.collect();
    for note in notes {
        let fp = note.content.fingerprint();
        for (tx_path, file) in imports::verified_files_for(store, &note.id, &fp)
        {
            let receipt_rel = imports::vault_rel(bob_dir, tx_path);
            if paths.contains(&receipt_rel)
                || imports::matches_head(bob_dir, child_env, &receipt_rel)
                    .map_err(|error| GkeepError::runtime("commit", error))?
            {
                continue;
            }
            let dest_rel = PathBuf::from(&file.destination);
            if !bob_dir.join(&dest_rel).is_file() {
                return Err(GkeepError::runtime(
                    "vault",
                    format!(
                        "cannot finish GKeep import {}: destination {} is missing; evidence retained at {}; Keep content untouched",
                        file.transaction_id,
                        file.destination,
                        tx_path.display()
                    ),
                ));
            }
            paths.insert(receipt_rel);
            paths.insert(dest_rel);
            // The pictures travel with the receipt that names them.
            paths.extend(
                verified_entries(file)
                    .flat_map(ImportEntry::copies)
                    .map(|(path, _)| PathBuf::from(path))
                    .filter(|path| bob_dir.join(path).is_file()),
            );
        }
    }
    if paths.is_empty() {
        return Ok(None);
    }
    let paths: Vec<PathBuf> = paths.into_iter().collect();
    imports::preflight_trackable(bob_dir, child_env, &paths)
        .map_err(imports::TrackError::into_gkeep)?;
    ob::commit_paths(bob_dir, child_env, message, &paths).map_err(|error| {
        GkeepError::runtime("commit", format!("commit the vault: {error}"))
    })
}

/// Count task-boundary occurrences of each distinct block digest.
///
/// Only open top-level tasks count: the block's lines must exactly match
/// the file lines starting at a top-level open task. This proves complete
/// parsed blocks at task boundaries, not URL/substring/fingerprint
/// presence.
fn task_boundary_counts(
    file_contents: &str,
    settings: &note_tasks::NoteTaskSettings,
    block_by_digest: &BTreeMap<String, String>,
) -> BTreeMap<String, usize> {
    let normalized = file_contents.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let scan = note_tasks::scan(file_contents, settings);
    // Index open top-level tasks by line.
    let open_tops: BTreeSet<usize> = scan
        .tasks()
        .iter()
        .filter(|task| {
            task.indentation.is_empty() && task.status_type.is_open()
        })
        .map(|task| task.line_index)
        .collect();
    let blocks: Vec<(&String, Vec<String>)> = block_by_digest
        .iter()
        .map(|(digest, block)| {
            let block = block.replace("\r\n", "\n");
            (digest, block.lines().map(str::to_string).collect())
        })
        .collect();
    let mut counts: BTreeMap<String, usize> = block_by_digest
        .keys()
        .map(|digest| (digest.clone(), 0))
        .collect();
    for line_index in open_tops {
        for (digest, block) in &blocks {
            let found = lines
                .get(line_index..line_index + block.len())
                .is_some_and(|found| found == block.as_slice());
            if found {
                *counts.get_mut(*digest).expect("digest present") += 1;
            }
        }
    }
    counts
}

fn blocks_by_digest(items: &[WriteItem]) -> BTreeMap<String, String> {
    items
        .iter()
        .map(|item| {
            (imports::block_digest(&item.markdown), item.markdown.clone())
        })
        .collect()
}

/// Baseline occurrence counts for the distinct write digests in the
/// before-image, needed to verify identical-rendering insertion.
fn baseline_counts(
    before_contents: &str,
    settings: &note_tasks::NoteTaskSettings,
    items: &[WriteItem],
) -> BTreeMap<String, usize> {
    task_boundary_counts(before_contents, settings, &blocks_by_digest(items))
}

/// Whether each item is proven in the note. Identical Markdown (distinct
/// Keep ids, especially URL-less) shares one multiplicity check, so one
/// preexisting identical task can't prove two new imports.
fn verify_writes(
    file_contents: &str,
    items: &[WriteItem],
    settings: &note_tasks::NoteTaskSettings,
    baseline: &BTreeMap<String, usize>,
) -> Vec<bool> {
    let digests: Vec<String> = items
        .iter()
        .map(|item| imports::block_digest(&item.markdown))
        .collect();
    let found =
        task_boundary_counts(file_contents, settings, &blocks_by_digest(items));
    digests
        .iter()
        .map(|digest| {
            let inserted =
                digests.iter().filter(|other| *other == digest).count();
            let before = baseline.get(digest).copied().unwrap_or(0);
            found.get(digest).copied().unwrap_or(0) == before + inserted
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_that_add_a_live_family_tag_refuse_for_an_agent() {
        let temp = tempfile::tempdir().expect("temp dir");
        let config = temp.path().join("config.yml");
        fs::write(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n")
            .expect("write config");
        let _env = crate::native::env::TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            (
                "BOB_TEST_AGENT_NAME",
                Some(std::ffi::OsStr::new("worker.7")),
            ),
        ]);
        let live = "- [ ] #task Fix the build #agent\n";
        let error = refuse_agent_requests("", live).expect_err("refuses");
        assert_eq!(error.kind(), "agent_request_refused");
        assert_eq!(
            error.message(),
            "agents cannot request agents — ask Bryan to add `#agent`"
        );
        assert_eq!(error.exit_code(), 2);
        // Escaped Keep text, or a tag that was already there, adds nothing.
        refuse_agent_requests("", "- [ ] #task Fix the build \\#agent\n")
            .expect("escaped tag passes");
        refuse_agent_requests(live, live).expect("no new tag passes");
    }
}
