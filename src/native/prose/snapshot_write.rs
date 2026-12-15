//! `bob prose snapshot`: keep a prose note's exact text as a version.
//!
//! The note is read once; its digest, word count and archive all come from
//! that read, and nothing here ever writes the note. A version counts as kept
//! only after the store has read it back. Committing it to vault Git is best
//! effort, since the next vault sync picks it up either way.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

use chrono::{DateTime, FixedOffset};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{
    outline,
    plan::Refusal,
    scan, snapshots,
    snapshots::{NoteScan, SnapshotMode, SnapshotVersion},
    vault,
};
use crate::native::{
    kept_versions::{self, Layout},
    ob,
    style::Styler,
};

const COMMAND: &str = "bob prose snapshot";

pub(super) struct Request<'a> {
    pub(super) bob_dir: &'a Path,
    pub(super) note: &'a str,
    pub(super) label: Option<&'a str>,
    pub(super) markdown_only: bool,
    pub(super) again: bool,
    pub(super) parent: Option<&'a str>,
    pub(super) snapshot: Option<&'a str>,
    pub(super) expect: Option<&'a str>,
    pub(super) write: bool,
    pub(super) json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReferenceArchive {
    pub(crate) id: String,
    pub(crate) ordinal: usize,
    pub(crate) created: bool,
    pub(crate) planned: bool,
    pub(crate) warnings: Vec<String>,
}

/// Keep the exact prose bytes when a plain reference create is about to
/// print them. This is best-effort for that route: callers may warn and
/// continue with PDF creation if archiving fails.
pub(crate) fn archive_reference_text(
    bob_dir: &Path,
    note_path: &Path,
    bytes: &[u8],
    dry_run: bool,
) -> Result<ReferenceArchive, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| format!("prose source is not UTF-8: {error}"))?;
    if !super::is_prose_note(note_path, text) {
        return Err(format!("{} is not a prose note", note_path.display()));
    }
    let shown = note_path.to_string_lossy().replace('\\', "/");
    let lock = if dry_run {
        None
    } else {
        Some(
            snapshots::lock_note(bob_dir, &shown)
                .map_err(|error| error.to_string())?,
        )
    };
    let history = snapshots::scan_note(bob_dir, note_path, text)?;
    let rows = history.rows();
    let latest = rows.iter().rev().find(|row| row.is_snapshot);
    if let Some(latest) =
        latest.filter(|row| row.holds(&hex::encode(Sha256::digest(bytes))))
    {
        return Ok(ReferenceArchive {
            id: latest.id.clone(),
            ordinal: latest.ordinal,
            created: false,
            planned: false,
            warnings: Vec::new(),
        });
    }

    let words = outline::document_words(&scan::classify(text));
    let manifest = snapshots::new_manifest(
        note_path,
        snapshots::note_created(text),
        snapshots::captured_after(&rows),
        None,
        words,
        snapshots::host_name(),
        SnapshotMode::Reading,
        bytes,
    );
    let rows = history.rows_with(&manifest, bytes);
    let ordinal = rows
        .iter()
        .find(|row| row.id == manifest.id)
        .map(|row| row.ordinal)
        .unwrap_or(0);
    if dry_run {
        return Ok(ReferenceArchive {
            id: manifest.id,
            ordinal,
            created: false,
            planned: true,
            warnings: Vec::new(),
        });
    }

    let published = snapshots::publish(bob_dir, &manifest, bytes)?;
    drop(lock);
    let mut warnings = Vec::new();
    let git = VaultGit::inspect(bob_dir, &mut warnings);
    let sync = git.commit_version(
        &published.directory,
        &commit_message(note_path, ordinal),
        &mut warnings,
    );
    if sync == SyncState::Pending {
        warnings.push(
            "the next vault sync will commit this prose snapshot".to_string(),
        );
    }
    Ok(ReferenceArchive {
        id: manifest.id,
        ordinal,
        created: published.created,
        planned: false,
        warnings,
    })
}

/// The one JSON shape for previews, writes and refusals.
#[derive(Debug, Serialize)]
struct Report {
    schema_version: u8,
    command: &'static str,
    /// Whether this run published a version.
    written: bool,
    note: Option<String>,
    version: Option<VersionReport>,
    reading: Option<ReadingReport>,
    sync: SyncState,
    warnings: Vec<String>,
    error: Option<Refusal>,
}

#[derive(Debug, Serialize)]
struct VersionReport {
    /// `None` until the text is kept.
    id: Option<String>,
    ordinal: usize,
    /// This run made the version.
    created: bool,
    /// The note's text is already this version, so nothing new is kept.
    unchanged: bool,
    captured: Option<String>,
    sha256: String,
    words: usize,
    words_delta: Option<i64>,
    label: Option<String>,
    /// The kept version before this one.
    previous: Option<PreviousVersion>,
}

#[derive(Debug, Serialize)]
struct PreviousVersion {
    id: String,
    ordinal: usize,
    captured: String,
}

#[derive(Debug, Serialize)]
struct ReadingReport {
    state: &'static str,
    #[serde(rename = "ref")]
    reference: Option<String>,
    task: Option<serde_json::Value>,
    error: Option<Refusal>,
}

impl ReadingReport {
    fn skipped() -> Self {
        Self {
            state: "skipped",
            reference: None,
            task: None,
            error: None,
        }
    }

    /// A reading copy that could not be made, and why.
    fn stopped(state: &'static str, code: &str, message: String) -> Self {
        Self {
            state,
            error: Some(Refusal {
                code: code.to_string(),
                message,
            }),
            ..Self::skipped()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SyncState {
    /// Nothing was published.
    None,
    Committed,
    /// Kept, and left for the next vault sync to commit.
    Pending,
    NotGit,
}

struct Failure {
    note: Option<String>,
    refusal: Refusal,
}

fn refuse(
    note: Option<&str>,
    code: &str,
    message: impl Into<String>,
) -> Failure {
    Failure {
        note: note.map(ToOwned::to_owned),
        refusal: Refusal {
            code: code.to_string(),
            message: message.into(),
        },
    }
}

/// The note as it was read, once.
struct Frozen {
    path: PathBuf,
    shown: String,
    bytes: Vec<u8>,
    sha256: String,
    words: usize,
    created: Option<String>,
}

pub(super) fn run(request: &Request<'_>) -> i32 {
    match keep(request) {
        Ok((report, exit_code)) => {
            if request.json {
                print_json(&report);
            } else {
                print_human(&report, &Styler::detect());
            }
            exit_code
        }
        Err(failure) => {
            if request.json {
                print_json(&Report {
                    schema_version: 1,
                    command: "prose.snapshot",
                    written: false,
                    note: failure.note,
                    version: None,
                    reading: None,
                    sync: SyncState::None,
                    warnings: Vec::new(),
                    error: Some(failure.refusal),
                });
            } else {
                eprintln!("{COMMAND}: {}", failure.refusal.message);
            }
            2
        }
    }
}

fn keep(request: &Request<'_>) -> Result<(Report, i32), Failure> {
    let label = one_line_label(request.label)?;
    let frozen = freeze(request)?;
    let mut warnings = Vec::new();
    let lock = if request.write {
        Some(
            snapshots::lock_note(request.bob_dir, &frozen.shown).map_err(
                |error| {
                    let code = match error {
                        snapshots::LockError::Busy(_) => "store-busy",
                        snapshots::LockError::Failed(_) => "not-kept",
                    };
                    refuse(Some(&frozen.shown), code, error.to_string())
                },
            )?,
        )
    } else {
        None
    };
    let history = snapshots::scan_note(
        request.bob_dir,
        &frozen.path,
        std::str::from_utf8(&frozen.bytes).unwrap_or_default(),
    )
    .map_err(|message| {
        refuse(Some(&frozen.shown), "history-unreadable", message)
    })?;
    let rows = history.rows();

    if let Some(id) = request.snapshot {
        let version = rows
            .iter()
            .filter(|row| row.is_snapshot)
            .rev()
            .find(|row| {
                id == "latest"
                    || row.id == id
                    || id == format!("v{}", row.ordinal)
            })
            .cloned()
            .ok_or_else(|| {
                refuse(
                    Some(&frozen.shown),
                    "snapshot-not-found",
                    format!("no kept prose snapshot {id} for {}", frozen.shown),
                )
            })?;
        if version.text != snapshots::TextState::Kept {
            return Err(refuse(
                Some(&frozen.shown),
                "snapshot-damaged",
                format!("prose snapshot {id} is damaged and cannot be printed"),
            ));
        }
        let bytes = version.bytes.clone().ok_or_else(|| {
            refuse(
                Some(&frozen.shown),
                "snapshot-damaged",
                format!("prose snapshot {id} has no verified text"),
            )
        })?;
        let selected = Frozen {
            path: frozen.path.clone(),
            shown: frozen.shown.clone(),
            sha256: version
                .sha256()
                .map(str::to_owned)
                .unwrap_or_else(|| hex::encode(Sha256::digest(&bytes))),
            words: version.words.unwrap_or(frozen.words),
            created: snapshots::note_created(
                std::str::from_utf8(&bytes).unwrap_or_default(),
            ),
            bytes,
        };
        let summary = version_report(&rows, &version.id, &selected);
        let report = report(
            history.note.clone(),
            false,
            summary,
            SyncState::None,
            warnings,
        );
        drop(lock);
        return finish_reading_copy(
            request, report, &history, &version, &selected,
        );
    }

    let latest = rows.iter().rev().find(|row| row.is_snapshot);
    if let Some(latest) = latest.filter(|row| row.holds(&frozen.sha256)) {
        let version = version_report(&rows, &latest.id, &frozen);
        if label.is_some() {
            warnings.push(format!(
                "label not applied: v{} already holds this text, and a \
                 version's label can't be changed",
                version.ordinal
            ));
        }
        VaultGit::inspect(request.bob_dir, &mut warnings);
        let report = report(
            history.note.clone(),
            false,
            VersionReport {
                unchanged: true,
                ..version
            },
            SyncState::None,
            warnings,
        );
        let version = latest.clone();
        drop(lock);
        if request.markdown_only {
            return Ok((report, 0));
        }
        return finish_reading_copy(
            request, report, &history, &version, &frozen,
        );
    }

    let manifest = snapshots::new_manifest(
        &frozen.path,
        frozen.created.clone(),
        snapshots::captured_after(&rows),
        label,
        frozen.words,
        snapshots::host_name(),
        if request.markdown_only {
            SnapshotMode::MarkdownOnly
        } else {
            SnapshotMode::Reading
        },
        &frozen.bytes,
    );
    if !request.write {
        let rows = history.rows_with(&manifest, &frozen.bytes);
        let version = version_report(&rows, &manifest.id, &frozen);
        VaultGit::inspect(request.bob_dir, &mut warnings);
        let report = report(
            history.note.clone(),
            false,
            VersionReport {
                id: None,
                captured: None,
                ..version
            },
            SyncState::None,
            warnings,
        );
        if request.markdown_only {
            return Ok((report, 0));
        }
        let version = rows
            .iter()
            .find(|row| row.id == manifest.id)
            .expect("preview history includes the planned version");
        return finish_reading_copy(
            request, report, &history, version, &frozen,
        );
    }

    let published =
        snapshots::publish(request.bob_dir, &manifest, &frozen.bytes).map_err(
            |message| refuse(Some(&frozen.shown), "not-kept", message),
        )?;
    drop(lock);
    let rows = history.rows_with(&manifest, &frozen.bytes);
    let version = version_report(&rows, &manifest.id, &frozen);
    if request.json {
        // The text is verified: say so before Git, so a caller can too.
        let event = serde_json::json!({
            "event": "version_kept",
            "id": manifest.id,
            "ordinal": version.ordinal,
        });
        let _ = writeln!(io::stderr(), "{event}");
    }

    let git = VaultGit::inspect(request.bob_dir, &mut warnings);
    let sync = git.commit_version(
        &published.directory,
        &commit_message(&frozen.path, version.ordinal),
        &mut warnings,
    );
    let report = report(
        history.note.clone(),
        published.created,
        VersionReport {
            created: published.created,
            ..version
        },
        sync,
        warnings,
    );
    if request.markdown_only {
        return Ok((report, 0));
    }
    let version = rows
        .iter()
        .find(|row| row.id == manifest.id)
        .expect("published history includes the version");
    finish_reading_copy(request, report, &history, version, &frozen)
}

/// Print and file `version`'s reading copy, unless it already has one.
fn finish_reading_copy(
    request: &Request<'_>,
    mut report: Report,
    history: &NoteScan,
    version: &SnapshotVersion,
    frozen: &Frozen,
) -> Result<(Report, i32), Failure> {
    if !request.again
        && let Some(existing) = existing_reading(request.bob_dir, version)
    {
        report.reading = Some(existing);
        return Ok((report, 0));
    }

    let _reading_lock = if request.write {
        match snapshots::lock_reading(
            request.bob_dir,
            &frozen.shown,
            &version.id,
        ) {
            Ok(lock) => Some(lock),
            Err(error) => {
                let code = match error {
                    snapshots::LockError::Busy(_) => "reading_busy",
                    snapshots::LockError::Failed(_) => "reading_lock_failed",
                };
                report.reading = Some(ReadingReport::stopped(
                    "busy",
                    code,
                    error.to_string(),
                ));
                return Ok((report, 1));
            }
        }
    } else {
        None
    };

    // The look above was before the lock, so another process may have filed a
    // copy since. Only a look under the lock can rule that out, and only a
    // fresh one can name this copy. Versions are matched by id, because their
    // numbers can shift.
    let mut reading_paths = history.reading_paths();
    if request.write {
        let latest = match history.rescan(request.bob_dir) {
            Ok(latest) => latest,
            Err(message) => {
                report.reading = Some(ReadingReport::stopped(
                    "failed",
                    "history_unreadable",
                    message,
                ));
                return Ok((report, 1));
            }
        };
        if !request.again
            && let Some(existing) = latest
                .rows()
                .iter()
                .find(|row| row.id == version.id)
                .and_then(|row| existing_reading(request.bob_dir, row))
        {
            report.reading = Some(existing);
            return Ok((report, 0));
        }
        reading_paths = latest.reading_paths();
    }

    let result =
        crate::native::highlights_ref::create::create_prose_reading_copy(
            request.bob_dir,
            &frozen.path,
            &frozen.bytes,
            request.parent,
            &reading_paths,
            !request.write,
        );
    let exit_code = match result.state {
        "failed" | "busy" => 1,
        _ => 0,
    };
    report.warnings.extend(result.warnings);
    report.reading = Some(ReadingReport {
        state: result.state,
        reference: result.reference,
        task: result.task,
        error: result.error.map(|error| Refusal {
            code: error.code,
            message: error.message,
        }),
    });
    Ok((report, exit_code))
}

/// The reading copy this version already has: filed here, queued here, or
/// made on another host. `None` means it still has to be printed.
fn existing_reading(
    bob_dir: &Path,
    version: &SnapshotVersion,
) -> Option<ReadingReport> {
    if let Some(reading) = version.readings.first() {
        return Some(ReadingReport {
            state: "exists",
            reference: Some(reading.path.clone()),
            ..ReadingReport::skipped()
        });
    }
    let state = match snapshots::pending_reading(bob_dir, version)? {
        snapshots::PendingReading::Queued => "queued",
        snapshots::PendingReading::Elsewhere => "elsewhere",
    };
    Some(ReadingReport {
        state,
        ..ReadingReport::skipped()
    })
}

fn report(
    note: String,
    written: bool,
    version: VersionReport,
    sync: SyncState,
    warnings: Vec<String>,
) -> Report {
    Report {
        schema_version: 1,
        command: "prose.snapshot",
        written,
        note: Some(note),
        version: Some(version),
        reading: Some(ReadingReport::skipped()),
        sync,
        warnings,
        error: None,
    }
}

fn one_line_label(label: Option<&str>) -> Result<Option<String>, Failure> {
    let Some(label) = label else {
        return Ok(None);
    };
    if label.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return Err(refuse(
            None,
            "label-multiline",
            "a label is one line; remove the line break",
        ));
    }
    let label = label.trim();
    Ok((!label.is_empty()).then(|| label.to_string()))
}

/// Resolve the note and read it once, refusing anything that is not a prose
/// note or that is not the text the caller expected.
fn freeze(request: &Request<'_>) -> Result<Frozen, Failure> {
    let path = vault::resolve_note(request.bob_dir, request.note)
        .map_err(|message| refuse(None, "note-not-found", message))?;
    let shown = path.to_string_lossy().replace('\\', "/");
    if path
        .components()
        .any(|component| component.as_os_str() == "_conflicts")
    {
        return Err(refuse(
            Some(&shown),
            "conflict-copy",
            format!(
                "{shown} is a sync conflict copy; snapshot the note it was \
                 copied from"
            ),
        ));
    }
    let bytes = crate::native::saved_note::read(&request.bob_dir.join(&path))
        .map_err(|error| {
        refuse(Some(&shown), "unreadable", format!("read {shown}: {error}"))
    })?;
    let text = std::str::from_utf8(&bytes).map_err(|error| {
        refuse(Some(&shown), "unreadable", format!("read {shown}: {error}"))
    })?;
    if !super::is_prose_note(&path, text) {
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or(&shown);
        return Err(refuse(
            Some(&shown),
            "not-prose",
            format!(
                "{shown} is not a prose note; run `bob prose adopt {stem}` \
                 first"
            ),
        ));
    }
    let sha256 = hex::encode(Sha256::digest(&bytes));
    if let Some(expected) = request.expect
        && !expected.eq_ignore_ascii_case(&sha256)
    {
        return Err(refuse(
            Some(&shown),
            "stale-text",
            format!(
                "{shown} on disk isn't the expected text (it is {}, expected \
                 {}); save the note and try again",
                short(&sha256),
                short(expected)
            ),
        ));
    }
    let words = outline::document_words(&scan::classify(text));
    let created = snapshots::note_created(text);
    Ok(Frozen {
        path,
        shown,
        bytes,
        sha256,
        words,
        created,
    })
}

fn short(digest: &str) -> String {
    digest.chars().take(12).collect()
}

/// Describe the row `id` in `rows`, which always holds it.
fn version_report(
    rows: &[SnapshotVersion],
    id: &str,
    frozen: &Frozen,
) -> VersionReport {
    let index = rows
        .iter()
        .position(|row| row.id == id)
        .expect("the history holds the version being described");
    let row = &rows[index];
    let previous = rows[..index].iter().rev().find(|row| row.is_snapshot);
    let words = row.words.unwrap_or(frozen.words);
    VersionReport {
        id: Some(row.id.clone()),
        ordinal: row.ordinal,
        created: false,
        unchanged: false,
        captured: Some(row.captured.clone()),
        sha256: frozen.sha256.clone(),
        words,
        words_delta: previous
            .and_then(|row| row.words)
            .map(|before| words as i64 - before as i64),
        label: row.label.clone(),
        previous: previous.map(|row| PreviousVersion {
            id: row.id.clone(),
            ordinal: row.ordinal,
            captured: row.captured.clone(),
        }),
    }
}

fn commit_message(note: &Path, ordinal: usize) -> String {
    let stem = note
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("prose note");
    format!("prose: snapshot {stem} v{ordinal}")
}

/// The vault's Git state, as far as a version cares.
pub(crate) struct VaultGit<'a> {
    bob_dir: &'a Path,
    child_env: ob::ChildEnv,
    root: Result<ob::VaultGitRoot, String>,
    missing_rules: bool,
}

impl<'a> VaultGit<'a> {
    /// Look at the vault, adding a warning that names each missing line.
    pub(crate) fn inspect(
        bob_dir: &'a Path,
        warnings: &mut Vec<String>,
    ) -> Self {
        Self::inspect_store(bob_dir, Layout::Prose, warnings)
    }

    /// [`Self::inspect`] for the store a version is published in: each
    /// store has its own vault Git rules.
    pub(crate) fn inspect_store(
        bob_dir: &'a Path,
        layout: Layout,
        warnings: &mut Vec<String>,
    ) -> Self {
        let child_env = ob::child_env();
        let root = ob::vault_git_root(bob_dir, &child_env)
            .map_err(|error| format!("failed to run git rev-parse: {error}"));
        let mut missing_rules = false;
        if matches!(root, Ok(ob::VaultGitRoot::Root)) {
            let missing = kept_versions::missing_git_rules(bob_dir, layout);
            missing_rules = !missing.is_empty();
            warnings.extend(missing);
        }
        Self {
            bob_dir,
            child_env,
            root,
            missing_rules,
        }
    }

    /// The sync state that stops a commit before it starts, if any.
    ///
    /// Only a vault that is its own repository's top level commits: a vault
    /// nested inside another checkout keeps its files and commits nothing,
    /// so no Git command ever reaches the enclosing repository.
    fn blocked(&self, warnings: &mut Vec<String>) -> Option<SyncState> {
        match &self.root {
            Ok(ob::VaultGitRoot::NotWorktree) => Some(SyncState::NotGit),
            Ok(ob::VaultGitRoot::Nested { .. }) => {
                let line = ob::NOT_OWN_REPOSITORY.to_string();
                if !warnings.contains(&line) {
                    warnings.push(line);
                }
                Some(SyncState::NotGit)
            }
            Err(error) => {
                warnings.push(format!("kept but not committed: {error}"));
                Some(SyncState::Pending)
            }
            // Committing without both rules would fail, or store changed text.
            Ok(ob::VaultGitRoot::Root) if self.missing_rules => {
                Some(SyncState::Pending)
            }
            Ok(ob::VaultGitRoot::Root) => None,
        }
    }

    /// Make one local commit of the version's two files, unless vault sync is
    /// running. Nothing here waits, pushes or touches any other file.
    fn commit_version(
        &self,
        directory: &Path,
        message: &str,
        warnings: &mut Vec<String>,
    ) -> SyncState {
        if let Some(state) = self.blocked(warnings) {
            return state;
        }
        let _lock = match ob::try_acquire_lock() {
            Ok(lock) => lock,
            Err(ob::LockAcquireError::Contended { .. }) => {
                return SyncState::Pending
            }
            Err(
                ob::LockAcquireError::Open { path, error }
                | ob::LockAcquireError::Acquire { path, error },
            ) => {
                warnings.push(format!(
                    "kept but not committed: vault sync lock {}: {error}",
                    path.display()
                ));
                return SyncState::Pending;
            }
        };
        let directory =
            directory.strip_prefix(self.bob_dir).unwrap_or(directory);
        let paths = [
            directory.join("original.md"),
            directory.join("snapshot.json"),
        ];
        match ob::commit_paths(self.bob_dir, &self.child_env, message, &paths) {
            Ok(_) => SyncState::Committed,
            Err(error) => {
                warnings.push(format!("kept but not committed: {error}"));
                SyncState::Pending
            }
        }
    }

    /// Commit already-published snapshot files, unless vault sync is running.
    pub(crate) fn commit_paths(
        &self,
        message: &str,
        paths: &[PathBuf],
        warnings: &mut Vec<String>,
    ) -> SyncState {
        if let Some(state) = self.blocked(warnings) {
            return state;
        }
        let _lock = match ob::try_acquire_lock() {
            Ok(lock) => lock,
            Err(ob::LockAcquireError::Contended { .. }) => {
                return SyncState::Pending
            }
            Err(
                ob::LockAcquireError::Open { path, error }
                | ob::LockAcquireError::Acquire { path, error },
            ) => {
                warnings.push(format!(
                    "kept but not committed: vault sync lock {}: {error}",
                    path.display()
                ));
                return SyncState::Pending;
            }
        };
        match ob::commit_paths(self.bob_dir, &self.child_env, message, paths) {
            Ok(_) => SyncState::Committed,
            Err(error) => {
                warnings.push(format!("kept but not committed: {error}"));
                SyncState::Pending
            }
        }
    }
}

fn print_json(report: &Report) {
    match serde_json::to_string(report) {
        Ok(json) => {
            let _ = writeln!(io::stdout(), "{json}");
        }
        Err(error) => eprintln!("{COMMAND}: encode report: {error}"),
    }
}

fn print_human(report: &Report, styler: &Styler) {
    let (Some(note), Some(version)) = (&report.note, &report.version) else {
        return;
    };
    let dot = styler.separator();
    let ordinal = format!("v{}", version.ordinal);
    let mut lines = Vec::new();
    let mut facts = vec![format!("{} words", grouped(version.words))];
    if let (Some(delta), Some(previous)) =
        (version.words_delta, &version.previous)
    {
        facts.push(drift(delta, previous.ordinal));
    }
    if let Some(label) = &version.label {
        facts.push(styler.cyan(label));
    }
    let facts = facts.join(&format!(" {dot} "));
    if version.unchanged {
        lines.push(format!(
            "{} {dot} {note}",
            styler.bold(&format!("Unchanged since {ordinal}"))
        ));
        if let Some(captured) = &version.captured {
            lines.push(format!("  kept {} {dot} {facts}", when(captured)));
        }
        lines.push(styler.dim("  Nothing new to keep."));
    } else if let Some(id) = &version.id {
        let head = if report.written {
            format!("{ordinal} kept")
        } else {
            format!("{ordinal} already kept")
        };
        lines.push(format!("{} {dot} {note}", styler.green(&head)));
        lines.push(format!("  {facts}"));
        lines.push(
            styler.dim(&format!("  {}", snapshots::shown_directory(note, id))),
        );
        let sync = match report.sync {
            SyncState::Committed => Some("Committed to vault Git."),
            SyncState::Pending => Some("The next vault sync commits it."),
            SyncState::NotGit | SyncState::None => None,
        };
        lines.extend(sync.map(|sync| styler.dim(&format!("  {sync}"))));
    } else {
        lines.push(format!(
            "{} {dot} {note}",
            styler.bold(&format!("Would keep {ordinal}"))
        ));
        lines.push(format!("  {facts}"));
        lines.push(styler.dim("  Preview. Add -w to keep it."));
    }
    if let Some(reading) = &report.reading {
        match reading.state {
            "skipped" => lines.push(
                "  Text only: no PDF, reference note or task.".to_string(),
            ),
            "would_file" => {
                lines.push(
                    "  Preview: would print a reading copy from the kept text."
                        .to_string(),
                );
                lines.extend(
                    reading
                        .task
                        .as_ref()
                        .and_then(|task| task["note"].as_str())
                        .map(|note| format!("  Reading task goes to {note}.")),
                );
            }
            "filed" => lines.push(format!(
                "  Reading copy filed{}.",
                reading
                    .reference
                    .as_deref()
                    .map(|path| format!(": {path}"))
                    .unwrap_or_default()
            )),
            "queued" => lines.push("  Kept · waiting to file.".to_string()),
            "exists" => {
                lines.push("  A reading copy already exists.".to_string())
            }
            "elsewhere" => {
                lines.push("  Not here yet; another host made it.".to_string())
            }
            "busy" => {
                lines.push("  Reading copy is already being made.".to_string())
            }
            "failed" => {
                lines.push("  Reading copy failed; retry with -s.".to_string())
            }
            _ => {}
        }
        if let Some(error) = &reading.error {
            lines.push(format!("  {}", error.message));
        }
    }
    let _ = writeln!(io::stdout(), "{}", lines.join("\n"));
    let warning = Styler::detect_stderr().warning_prefix();
    for message in &report.warnings {
        eprintln!("{warning}: {message}");
    }
}

fn drift(delta: i64, previous: usize) -> String {
    let count = grouped(delta.unsigned_abs() as usize);
    match delta {
        0 => format!("same word count as v{previous}"),
        _ if delta > 0 => format!("{count} more than v{previous}"),
        _ => format!("{count} fewer than v{previous}"),
    }
}

fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// A capture time as people read it, in the offset it was recorded with.
fn when(captured: &str) -> String {
    DateTime::<FixedOffset>::parse_from_str(captured, "%Y-%m-%dT%H:%M:%S%z")
        .or_else(|_| {
            DateTime::<FixedOffset>::parse_from_str(
                captured,
                "%Y-%m-%dT%H:%M%z",
            )
        })
        .map(|time| time.format("%b %-d %H:%M").to_string())
        .unwrap_or_else(|_| captured.to_string())
}

#[cfg(test)]
mod tests {
    use super::{drift, grouped, when};

    #[test]
    fn counts_and_times_read_naturally() {
        assert_eq!(grouped(7), "7");
        assert_eq!(grouped(1435), "1,435");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(drift(-1, 3), "1 fewer than v3");
        assert_eq!(drift(39, 2), "39 more than v2");
        assert_eq!(drift(0, 1), "same word count as v1");
        assert_eq!(when("2026-12-13T14:55:09-0500"), "Dec 13 14:55");
        assert_eq!(when("2026-12-13T08:37-0500"), "Dec 13 08:37");
        assert_eq!(when("unknown"), "unknown");
    }
}
