//! `bob prose snapshot`: keep a prose note's exact text as a version.
//!
//! The note is read once; its digest, word count and archive all come from
//! that read, and nothing here ever writes the note. A version counts as kept
//! only after the store has read it back. Committing it to vault Git is best
//! effort, since the next vault sync picks it up either way.

use std::{
    fs,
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
    snapshots::{SnapshotMode, SnapshotVersion},
    vault,
};
use crate::native::{ob, style::Styler};

const COMMAND: &str = "bob prose snapshot";

pub(super) struct Request<'a> {
    pub(super) bob_dir: &'a Path,
    pub(super) note: &'a str,
    pub(super) label: Option<&'a str>,
    pub(super) markdown_only: bool,
    pub(super) expect: Option<&'a str>,
    pub(super) write: bool,
    pub(super) json: bool,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SyncState {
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
        Ok(report) => {
            if request.json {
                print_json(&report);
            } else {
                print_human(&report, &Styler::detect());
            }
            0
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

fn keep(request: &Request<'_>) -> Result<Report, Failure> {
    if !request.markdown_only {
        return Err(refuse(
            None,
            "reading-unavailable",
            "reading copies aren't available yet; pass -m/--markdown-only to \
             keep the text alone",
        ));
    }
    let label = one_line_label(request.label)?;
    let frozen = freeze(request)?;
    // Git is looked at only after the text is safe: it never delays "kept".
    let mut warnings = Vec::new();

    // A preview reads the history; a write holds the note's store so that
    // "is this the latest text?" and publishing are one step.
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
        return Ok(report(
            history.note,
            false,
            VersionReport {
                unchanged: true,
                ..version
            },
            SyncState::None,
            warnings,
        ));
    }

    let manifest = snapshots::new_manifest(
        &frozen.path,
        frozen.created.clone(),
        snapshots::captured_now(),
        label,
        frozen.words,
        snapshots::host_name(),
        SnapshotMode::MarkdownOnly,
        &frozen.bytes,
    );
    if !request.write {
        let rows = history.rows_with(&manifest, &frozen.bytes);
        let version = version_report(&rows, &manifest.id, &frozen);
        VaultGit::inspect(request.bob_dir, &mut warnings);
        return Ok(report(
            history.note,
            false,
            VersionReport {
                id: None,
                captured: None,
                ..version
            },
            SyncState::None,
            warnings,
        ));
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
    Ok(report(
        history.note,
        published.created,
        VersionReport {
            created: published.created,
            ..version
        },
        sync,
        warnings,
    ))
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
    let bytes = fs::read(request.bob_dir.join(&path)).map_err(|error| {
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
pub(super) struct VaultGit<'a> {
    bob_dir: &'a Path,
    child_env: ob::ChildEnv,
    worktree: Result<bool, String>,
    missing_rules: bool,
}

impl<'a> VaultGit<'a> {
    /// Look at the vault, adding a warning that names each missing line.
    pub(super) fn inspect(
        bob_dir: &'a Path,
        warnings: &mut Vec<String>,
    ) -> Self {
        let child_env = ob::child_env();
        let worktree = ob::detect_git_worktree(bob_dir, &child_env);
        let mut missing_rules = false;
        if matches!(worktree, Ok(true)) {
            let missing = snapshots::missing_git_rules(bob_dir);
            missing_rules = !missing.is_empty();
            warnings.extend(missing);
        }
        Self {
            bob_dir,
            child_env,
            worktree,
            missing_rules,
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
        match &self.worktree {
            Ok(false) => return SyncState::NotGit,
            Err(error) => {
                warnings.push(format!("kept but not committed: {error}"));
                return SyncState::Pending;
            }
            // Committing without both rules would fail, or store changed text.
            Ok(true) if self.missing_rules => return SyncState::Pending,
            Ok(true) => {}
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
    pub(super) fn commit_paths(
        &self,
        message: &str,
        paths: &[PathBuf],
        warnings: &mut Vec<String>,
    ) -> SyncState {
        match &self.worktree {
            Ok(false) => return SyncState::NotGit,
            Err(error) => {
                warnings.push(format!("kept but not committed: {error}"));
                return SyncState::Pending;
            }
            Ok(true) if self.missing_rules => return SyncState::Pending,
            Ok(true) => {}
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
        lines.push("  Text only: no PDF, reference note or task.".to_string());
        lines.push(styler.dim("  Preview. Add -w to keep it."));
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
