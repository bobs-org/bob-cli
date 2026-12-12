//! The finished catalog that keystroke callers may reuse for a few seconds.
//!
//! A snapshot holds results computed for one Bob day, unlike the date-free
//! note facts in the shared vault cache. It therefore names that day, and it
//! follows the same bypass, build, and write-admission rules as those facts.

use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::native::{
    env as bob_env, ob,
    vault_cache::{self, BuildIdentity},
};

use super::LogCatalog;

/// Keystroke callers accept a snapshot for seconds, so one this old is left
/// over from a vault nobody is typing in.
const STALE_FILE_AGE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Serialize, Deserialize)]
struct Snapshot<'a> {
    vault: String,
    build: BuildIdentity,
    day: NaiveDate,
    catalog: Cow<'a, LogCatalog>,
}

/// One vault's snapshot location and the identity its contents must match.
pub(super) struct SnapshotFile {
    vault: String,
    build: BuildIdentity,
    path: PathBuf,
}

impl SnapshotFile {
    /// `None` under `BOB_NO_CACHE=1`, or when the vault or executable cannot
    /// be identified; the caller then neither reads nor writes a snapshot.
    pub(super) fn locate(vault: &Path) -> Option<Self> {
        if vault_cache::bypassed() {
            return None;
        }
        let vault = fs::canonicalize(vault).ok()?;
        let vault = vault.to_string_lossy().into_owned();
        let build = BuildIdentity::current()?;
        let digest = hex::encode(Sha256::digest(vault.as_bytes()));
        let path = bob_env::bob_cli_cache_dir()
            .join("log-history")
            .join(format!("snapshot-{digest}.json"));
        Some(Self { vault, build, path })
    }

    /// The catalog scanned on Bob's day `day` within the last `max_age`.
    pub(super) fn read(
        &self,
        day: NaiveDate,
        max_age: Duration,
    ) -> Option<LogCatalog> {
        let bytes = fs::read(&self.path).ok()?;
        let snapshot = serde_json::from_slice::<Snapshot>(&bytes).ok()?;
        // A scan time ahead of the clock has no known age, so it is a miss.
        let age = now_unix().checked_sub(snapshot.catalog.scanned_unix)?;
        (snapshot.vault == self.vault
            && snapshot.build == self.build
            && snapshot.day == day
            && age < max_age.as_secs())
        .then(|| snapshot.catalog.into_owned())
    }

    /// Publish `catalog` when cache writes are admitted, then clear files
    /// nobody reads any more. Every failure is silent: the scan already has
    /// its answer.
    pub(super) fn write(self, day: NaiveDate, catalog: &LogCatalog) {
        let snapshot = Snapshot {
            vault: self.vault,
            build: self.build,
            day,
            catalog: Cow::Borrowed(catalog),
        };
        let (Ok(bytes), Some(directory)) =
            (serde_json::to_vec(&snapshot), self.path.parent())
        else {
            return;
        };
        let Some(_admission) = ob::try_admit_cache_write() else {
            return;
        };
        if bob_env::ensure_bob_cli_cache_dir().is_err()
            || fs::create_dir_all(directory).is_err()
        {
            return;
        }
        vault_cache::set_private_directory_permissions(directory);
        vault_cache::replace_private_file(
            directory, &self.path, "snapshot", &bytes,
        );
        sweep(directory);
    }
}

pub(super) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Remove the retired per-vault catalogs, and the snapshots and temporary
/// files past [`STALE_FILE_AGE`]. Only exact Bob-written names qualify.
fn sweep(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let stale = || {
            entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age >= STALE_FILE_AGE)
        };
        if entry.file_type().is_ok_and(|kind| kind.is_file())
            && (is_retired_catalog(name)
                || (is_snapshot(name) || is_retired_temp(name)) && stale())
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// `snapshot-<hash>.json`
fn is_snapshot(name: &str) -> bool {
    name.strip_prefix("snapshot-")
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(is_hash)
}

/// `catalog-v<version>-<hash>.json`, which no current Bob reads
fn is_retired_catalog(name: &str) -> bool {
    name.strip_prefix("catalog-v")
        .and_then(|rest| rest.strip_suffix(".json"))
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(version, hash)| is_number(version) && is_hash(hash))
}

/// `.catalog-v<version>-<hash>.json.<pid>.tmp`
fn is_retired_temp(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .and_then(|rest| rest.rsplit_once('.'))
        .is_some_and(|(catalog, pid)| {
            is_retired_catalog(catalog) && is_number(pid)
        })
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}
