//! `bob prose snapshot --recover`: keep git bytes that match unread copies.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    path::{Path, PathBuf},
};

use chrono::{DateTime, FixedOffset, NaiveDateTime};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{
    outline, scan, snapshot_write,
    snapshots::{self, SnapshotMode, TextState},
    vault,
};
use crate::native::{ob, style::Styler};

const COMMAND: &str = "bob prose snapshot";

pub(super) struct Request<'a> {
    pub(super) bob_dir: &'a Path,
    pub(super) note: &'a str,
    pub(super) write: bool,
    pub(super) json: bool,
}

#[derive(Debug, Serialize)]
struct Report {
    schema_version: u8,
    command: &'static str,
    written: bool,
    note: Option<String>,
    version: Option<serde_json::Value>,
    reading: Option<serde_json::Value>,
    recover: RecoverReport,
    sync: snapshot_write::SyncState,
    warnings: Vec<String>,
    error: Option<super::plan::Refusal>,
}

#[derive(Debug, Serialize)]
struct RecoverReport {
    matched: Vec<Matched>,
    unmatched: Vec<Unmatched>,
}

#[derive(Debug, Serialize)]
struct Matched {
    reference: String,
    sha256: String,
    commit: String,
    id: String,
    ordinal: usize,
    created: bool,
    words: usize,
}

#[derive(Debug, Serialize)]
struct Unmatched {
    reference: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    reason: String,
}

struct Failure {
    note: Option<String>,
    refusal: super::plan::Refusal,
}

fn refuse(
    note: Option<&str>,
    code: &str,
    message: impl Into<String>,
) -> Failure {
    Failure {
        note: note.map(ToOwned::to_owned),
        refusal: super::plan::Refusal {
            code: code.to_string(),
            message: message.into(),
        },
    }
}

pub(super) fn run(request: &Request<'_>) -> i32 {
    match recover(request) {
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
                    recover: RecoverReport {
                        matched: Vec::new(),
                        unmatched: Vec::new(),
                    },
                    sync: snapshot_write::SyncState::None,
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

fn recover(request: &Request<'_>) -> Result<Report, Failure> {
    let path = vault::resolve_note(request.bob_dir, request.note)
        .map_err(|message| refuse(None, "note-not-found", message))?;
    let shown = path.to_string_lossy().replace('\\', "/");
    let text =
        crate::native::saved_note::read_to_string(&request.bob_dir.join(&path))
            .map_err(|error| {
                refuse(
                    Some(&shown),
                    "unreadable",
                    format!("read {shown}: {error}"),
                )
            })?;
    if !super::is_prose_note(&path, &text) {
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or(&shown);
        return Err(refuse(
            Some(&shown),
            "not-prose",
            format!(
                "{shown} is not a prose note; run `bob prose adopt {stem}` first"
            ),
        ));
    }

    let lock = if request.write {
        Some(snapshots::lock_note(request.bob_dir, &shown).map_err(
            |error| {
                let code = match error {
                    snapshots::LockError::Busy(_) => "store-busy",
                    snapshots::LockError::Failed(_) => "not-kept",
                };
                refuse(Some(&shown), code, error.to_string())
            },
        )?)
    } else {
        None
    };

    let scan = snapshots::scan_note(request.bob_dir, &path, &text).map_err(
        |message| refuse(Some(&shown), "history-unreadable", message),
    )?;
    let copies = scan.recoverable();
    if copies.is_empty()
        && scan.rows().iter().all(|row| row.text != TextState::NotKept)
    {
        drop(lock);
        let mut warnings = Vec::new();
        snapshot_write::VaultGit::inspect(request.bob_dir, &mut warnings);
        return Ok(Report {
            schema_version: 1,
            command: "prose.snapshot",
            written: false,
            note: Some(shown),
            version: None,
            reading: None,
            recover: RecoverReport {
                matched: Vec::new(),
                unmatched: Vec::new(),
            },
            sync: snapshot_write::SyncState::None,
            warnings,
            error: None,
        });
    }

    let blobs = match note_blobs(request.bob_dir, &path) {
        Ok(blobs) => blobs,
        Err(reason) => {
            drop(lock);
            return Ok(unmatched_all(shown, &copies, &reason, request.bob_dir));
        }
    };

    let mut groups: BTreeMap<String, Vec<snapshots::RecoverableCopy>> =
        BTreeMap::new();
    let mut unmatched = Vec::new();
    for copy in copies {
        match copy.sha256.clone() {
            Some(hash) => groups.entry(hash).or_default().push(copy),
            None => unmatched.push(Unmatched {
                reference: copy.path,
                sha256: None,
                reason: "no recorded source digest".to_string(),
            }),
        }
    }

    let mut matched = Vec::new();
    let mut warnings = Vec::new();
    let mut created_dirs = Vec::new();
    let mut any_created = false;
    let mut extras: Vec<(snapshots::SnapshotManifest, Vec<u8>)> = Vec::new();

    for (hash, group) in &groups {
        let Some(blob) = blobs.get(hash) else {
            for copy in group {
                unmatched.push(Unmatched {
                    reference: copy.path.clone(),
                    sha256: Some(hash.clone()),
                    reason: "no git blob matches".to_string(),
                });
            }
            continue;
        };
        let captured = earliest_captured(group);
        let words = word_count(&blob.bytes);
        let mut manifest = snapshots::new_manifest(
            &path,
            snapshots::note_created(&text),
            captured,
            None,
            words,
            snapshots::host_name(),
            SnapshotMode::Reading,
            &blob.bytes,
        );
        manifest.recovered = Some(blob.commit.clone());

        let created = if request.write {
            let published =
                snapshots::publish(request.bob_dir, &manifest, &blob.bytes)
                    .map_err(|message| {
                        refuse(Some(&shown), "not-kept", message)
                    })?;
            any_created |= published.created;
            if published.created {
                created_dirs.push(published.directory);
            }
            published.created
        } else {
            false
        };

        extras.push((manifest.clone(), blob.bytes.clone()));
        for copy in group {
            matched.push(Matched {
                reference: copy.path.clone(),
                sha256: hash.clone(),
                commit: blob.commit.clone(),
                id: manifest.id.clone(),
                ordinal: 0,
                created,
                words,
            });
        }
    }

    let extra_refs: Vec<_> = extras
        .iter()
        .map(|(manifest, bytes)| (manifest, bytes.as_slice()))
        .collect();
    let rows = scan.rows_with_many(&extra_refs);
    for row in &mut matched {
        row.ordinal = rows
            .iter()
            .find(|version| version.id == row.id)
            .map(|version| version.ordinal)
            .unwrap_or(0);
    }

    drop(lock);
    let git = snapshot_write::VaultGit::inspect(request.bob_dir, &mut warnings);
    let sync = if request.write && !created_dirs.is_empty() {
        commit_recovered(
            &git,
            request.bob_dir,
            &path,
            &created_dirs,
            &mut warnings,
        )
    } else {
        snapshot_write::SyncState::None
    };

    Ok(Report {
        schema_version: 1,
        command: "prose.snapshot",
        written: request.write && any_created,
        note: Some(shown),
        version: None,
        reading: None,
        recover: RecoverReport { matched, unmatched },
        sync,
        warnings,
        error: None,
    })
}

fn unmatched_all(
    note: String,
    copies: &[snapshots::RecoverableCopy],
    reason: &str,
    bob_dir: &Path,
) -> Report {
    let mut warnings = Vec::new();
    snapshot_write::VaultGit::inspect(bob_dir, &mut warnings);
    Report {
        schema_version: 1,
        command: "prose.snapshot",
        written: false,
        note: Some(note),
        version: None,
        reading: None,
        recover: RecoverReport {
            matched: Vec::new(),
            unmatched: copies
                .iter()
                .map(|copy| Unmatched {
                    reference: copy.path.clone(),
                    sha256: copy.sha256.clone(),
                    reason: reason.to_string(),
                })
                .collect(),
        },
        sync: snapshot_write::SyncState::None,
        warnings,
        error: None,
    }
}

struct GitBlob {
    commit: String,
    bytes: Vec<u8>,
}

fn note_blobs(
    bob_dir: &Path,
    note: &Path,
) -> Result<BTreeMap<String, GitBlob>, String> {
    let child_env = ob::child_env();
    match ob::detect_git_worktree(bob_dir, &child_env) {
        Ok(true) => {}
        Ok(false) => return Err("vault is not a git repository".to_string()),
        Err(error) => return Err(error),
    }
    let shown = note.to_string_lossy().replace('\\', "/");
    let mut command = ob::git_command_literal(bob_dir, &child_env);
    command.args([
        "log",
        "--follow",
        "--pretty=format:%H",
        "--name-only",
        "--",
        &shown,
    ]);
    let output = command
        .output()
        .map_err(|error| format!("could not run git log: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git log --follow failed: {}", stderr.trim()));
    }
    let records = parse_follow_log(&String::from_utf8_lossy(&output.stdout));
    let mut blobs = BTreeMap::new();
    for (commit, path) in records {
        let Some(bytes) = blob_at(bob_dir, &child_env, &commit, &path) else {
            continue;
        };
        let hash = hex::encode(Sha256::digest(&bytes));
        blobs.entry(hash).or_insert(GitBlob { commit, bytes });
    }
    Ok(blobs)
}

fn parse_follow_log(text: &str) -> Vec<(String, String)> {
    let mut records = Vec::new();
    let mut commit = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.len() == 40 && line.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            commit = Some(line.to_string());
            continue;
        }
        if let Some(hash) = commit.take() {
            records.push((hash, line.to_string()));
        }
    }
    records
}

fn blob_at(
    bob_dir: &Path,
    child_env: &ob::ChildEnv,
    commit: &str,
    path: &str,
) -> Option<Vec<u8>> {
    let spec = format!("{commit}:{path}");
    let mut command = ob::git_command_literal(bob_dir, child_env);
    command.args(["cat-file", "blob", &spec]);
    let output = command.output().ok()?;
    output.status.success().then_some(output.stdout)
}

fn earliest_captured(group: &[snapshots::RecoverableCopy]) -> String {
    group
        .iter()
        .map(|copy| snapshot_captured(&copy.captured))
        .min_by(|left, right| snapshots_time(left).cmp(&snapshots_time(right)))
        .unwrap_or_else(snapshots::captured_now)
}

fn snapshot_captured(raw: &str) -> String {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .or_else(|| DateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%z").ok())
        .or_else(|| DateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M%z").ok())
        .map(|time| time.format("%Y-%m-%dT%H:%M:%S%z").to_string())
        .unwrap_or_else(|| raw.to_string())
}

fn snapshots_time(value: &str) -> i64 {
    DateTime::<FixedOffset>::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%z")
        .ok()
        .or_else(|| {
            DateTime::<FixedOffset>::parse_from_str(value, "%Y-%m-%dT%H:%M%z")
                .ok()
        })
        .map(|time| time.timestamp())
        .unwrap_or_else(|| {
            NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M")
                .ok()
                .map(|time| time.and_utc().timestamp())
                .unwrap_or(0)
        })
}

fn word_count(bytes: &[u8]) -> usize {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return 0;
    };
    outline::document_words(&scan::classify(text))
}

fn commit_recovered(
    git: &snapshot_write::VaultGit<'_>,
    bob_dir: &Path,
    note: &Path,
    directories: &[PathBuf],
    warnings: &mut Vec<String>,
) -> snapshot_write::SyncState {
    let stem = note
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("prose note");
    let message = format!(
        "prose: recover {stem} ({} version{})",
        directories.len(),
        if directories.len() == 1 { "" } else { "s" }
    );
    let mut paths = Vec::new();
    for directory in directories {
        let relative = directory.strip_prefix(bob_dir).unwrap_or(directory);
        paths.push(relative.join("original.md"));
        paths.push(relative.join("snapshot.json"));
    }
    git.commit_paths(&message, &paths, warnings)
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
    let Some(note) = &report.note else {
        return;
    };
    if report.recover.matched.is_empty() && report.recover.unmatched.is_empty()
    {
        let _ =
            writeln!(io::stdout(), "{}", styler.bold("Nothing to recover."));
        let _ = writeln!(
            io::stdout(),
            "{}",
            styler.dim("  Every reading copy already has saved text.")
        );
        return;
    }
    let verb = if report.written {
        "Recovered"
    } else {
        "Would recover"
    };
    if !report.recover.matched.is_empty() {
        let unique: BTreeSet<&str> = report
            .recover
            .matched
            .iter()
            .map(|row| row.id.as_str())
            .collect();
        let _ = writeln!(
            io::stdout(),
            "{} {} version{} · {note}",
            styler.green(verb),
            unique.len(),
            if unique.len() == 1 { "" } else { "s" }
        );
        for row in &report.recover.matched {
            let short: String = row.commit.chars().take(9).collect();
            let _ = writeln!(
                io::stdout(),
                "  v{} · {} words · {} · {short}",
                row.ordinal,
                row.words,
                row.reference
            );
        }
        if !report.written {
            let _ = writeln!(
                io::stdout(),
                "{}",
                styler.dim("  Preview. Add -w to keep these versions.")
            );
        }
    }
    if !report.recover.unmatched.is_empty() {
        let _ = writeln!(io::stdout(), "{}", styler.yellow("Unmatched"));
        for row in &report.recover.unmatched {
            let _ =
                writeln!(io::stdout(), "  {} · {}", row.reference, row.reason);
        }
    }
    let warning = Styler::detect_stderr().warning_prefix();
    for message in &report.warnings {
        eprintln!("{warning}: {message}");
    }
}

#[cfg(test)]
mod tests {
    use super::parse_follow_log;

    #[test]
    fn follow_log_pairs_commit_and_path() {
        let text = "\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa

post.md
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb

old/post.md
";
        assert_eq!(
            parse_follow_log(text),
            vec![
                (
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
                    "post.md".to_string()
                ),
                (
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
                    "old/post.md".to_string()
                ),
            ]
        );
    }
}
