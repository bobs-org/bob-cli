//! The write-once version store: the exact bytes of every kept note version.
//!
//! Two layouts share one engine. The legacy prose layout
//! (`.bob/prose-snapshots/<stem>/<id>/`) keeps one note's text in
//! `original.md`, and its bytes and manifest never change. The notes layout
//! (`.bob/snapshots/<route>.snap/<id>/`) keeps a subject's whole source set
//! under `files/` with a schema 2 manifest.
//!
//! Publishing stages a sibling `.tmp` folder, reads every byte back, checks
//! each file's digest and recomputes the version digest by its scheme, then
//! renames the folder into place. A reader sees a complete version or none.
//! The union reader returns both layouts as one [`KeptVersion`] type and
//! marks any version it can't verify `damaged`; it never repairs a version
//! from live files. History, eligibility, and printing live elsewhere: this
//! module only keeps, reads, and checks bytes.

mod health;
mod layout;
mod lock;
mod manifest;
mod publish;
mod read;

pub(crate) use health::{
    append_doctor_rows, findings, missing_git_rules, Finding, Unresolved,
};
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use layout::version_id;
pub(crate) use layout::Layout;
pub(crate) use lock::{lock_reading, lock_subject, LockError, StoreLock};
// The notes-layout writer API is wired by `bob snapshots keep`; until then
// its tests are the only caller.
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use manifest::{
    DigestScheme, FileRole, Measure, MeasureUnit, NoteVersion, NoteVersionSpec,
    SourceFile, SubjectKind,
};
pub(crate) use manifest::{ProseManifest, SnapshotMode};
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use publish::publish_notes;
pub(crate) use publish::{publish_prose, Published};
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use read::read_all;
pub(crate) use read::{read_store, KeptFile, KeptVersion, TextState};

use chrono::{DateTime, FixedOffset, NaiveDateTime};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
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

/// The host slug a manifest records, so history can tell whose print it is.
pub(crate) fn host_name() -> String {
    crate::native::vault_sync::hostname_slug()
}

/// A manifest or capture timestamp with its offset.
pub(crate) fn parse_timestamp(value: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .or_else(|| DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M%z").ok())
        .or_else(|| DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%z").ok())
}

/// A sortable instant for any capture stamp Bob has written. Stamps without
/// an offset read as UTC; unreadable stamps sort first.
pub(crate) fn time_key(value: &str) -> i64 {
    parse_timestamp(value)
        .map(|time| time.timestamp())
        .unwrap_or_else(|| {
            parse_capture_naive(value)
                .map(|time| time.and_utc().timestamp())
                .unwrap_or(0)
        })
}

fn parse_capture_naive(value: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M")
        .ok()
        .or_else(|| {
            NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S").ok()
        })
}

/// The capture minute a version folder's name records, for a version whose
/// manifest can't be read.
pub(crate) fn captured_from_id(id: &str) -> String {
    let prefix = id.rsplit_once("--").map(|(prefix, _)| prefix).unwrap_or(id);
    let Some(suffix) = prefix.get(prefix.len().saturating_sub(15)..) else {
        return String::new();
    };
    let parsed = NaiveDateTime::parse_from_str(suffix, "%Y-%m-%d_%H%M").ok();
    parsed
        .map(|value| value.format("%Y-%m-%dT%H:%M").to_string())
        .unwrap_or_default()
}

fn forward(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests;
