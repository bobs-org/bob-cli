//! Host-local capacity cache (`bob_cli_state_dir()/agents/capacity.json`) and
//! single-flight fetch lock (`capacity.lock`).
//!
//! Follows `gkeep/status_cache.rs`: directory mode `0700`, file mode `0600`,
//! replaced atomically via a same-directory temp file so lock-free readers
//! always observe either the old or the new document.

use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use chrono::{DateTime, Duration as TimeDelta, SecondsFormat, Utc};
use fs2::FileExt;
use serde::{Deserialize, Serialize};

use crate::native::{config::AgentMachine, env as bob_env};

use super::model::{parse_utc, FailureReason, GoodReading};

pub(crate) const CACHE_VERSION: u32 = 1;

/// Cache entries younger than this are served without hitting any gateway.
pub(crate) const CACHE_FRESH_SECS: i64 = 20;

/// Maximum time a second caller waits for an in-flight fetch to finish.
pub(crate) const LOCK_WAIT_TIMEOUT: Duration = Duration::from_secs(3);

const LOCK_WAIT_POLL: Duration = Duration::from_millis(10);

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Persisted capacity cache document (`cache_version: 1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct CapacityCacheDoc {
    pub(crate) cache_version: u32,
    #[serde(default)]
    pub(crate) generation: u64,
    pub(crate) fetched_at: Option<String>,
    #[serde(default)]
    pub(crate) machines: Vec<CachedMachine>,
}

/// Cached state for one configured machine, keyed by `(name, gateway_url)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CachedMachine {
    pub(crate) name: String,
    pub(crate) gateway_url: Option<String>,
    pub(crate) last_good: Option<GoodReading>,
    #[serde(default)]
    pub(crate) last_error: Option<FailureReason>,
}

/// Result of attempting to acquire the shared fetch lock.
pub(crate) enum FetchLock {
    /// This caller holds the exclusive lock.
    Acquired(fs::File),
    /// Another fetch stayed active past the 3-second limit.
    TimedOut,
    /// The lock file could not be created or locked.
    Unavailable,
}

pub(crate) fn cache_dir() -> PathBuf {
    bob_env::bob_cli_state_dir().join("agents")
}

pub(crate) fn cache_path(dir: &Path) -> PathBuf {
    dir.join("capacity.json")
}

/// Lock-free load of `capacity.json`. Missing, unreadable, corrupt, or
/// version-mismatched files return `None`.
pub(crate) fn load_doc(dir: &Path) -> Option<CapacityCacheDoc> {
    let text = fs::read_to_string(cache_path(dir)).ok()?;
    let doc: CapacityCacheDoc = serde_json::from_str(&text).ok()?;
    (doc.cache_version == CACHE_VERSION).then_some(doc)
}

/// Find the cached entry whose `name` and `gateway_url` both match `machine`.
pub(crate) fn find_matching<'a>(
    doc: &'a CapacityCacheDoc,
    machine: &AgentMachine,
) -> Option<&'a CachedMachine> {
    doc.machines.iter().find(|entry| {
        entry.name == machine.name && entry.gateway_url == machine.gateway_url
    })
}

/// Whether `doc` has a matching `(name, gateway_url)` row for every configured
/// machine.
pub(crate) fn covers_all(
    doc: &CapacityCacheDoc,
    machines: &[AgentMachine],
) -> bool {
    machines
        .iter()
        .all(|machine| find_matching(doc, machine).is_some())
}

/// Whether `doc` is younger than 20 seconds relative to `now` (and not in the
/// future from a backward clock jump) and covers every configured machine.
pub(crate) fn is_fresh(
    doc: &CapacityCacheDoc,
    machines: &[AgentMachine],
    now: DateTime<Utc>,
) -> bool {
    let Some(fetched_at) = doc.fetched_at.as_deref().and_then(parse_utc) else {
        return false;
    };
    let age = now - fetched_at;
    if age < TimeDelta::zero() || age >= TimeDelta::seconds(CACHE_FRESH_SECS) {
        return false;
    }
    covers_all(doc, machines)
}

pub(crate) fn fmt_fetched_at(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Atomically write `capacity.json` with `0700` dir and `0600` file modes.
pub(crate) fn write_doc(dir: &Path, doc: &CapacityCacheDoc) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        let _ = builder.create(dir);
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    let path = cache_path(dir);
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp =
        dir.join(format!(".capacity.json.{}.{seq}.tmp", std::process::id()));
    let mut text =
        serde_json::to_string_pretty(doc).map_err(io::Error::other)?;
    text.push('\n');
    fs::write(&temp, &text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temp, &path).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// Acquire the single-flight fetch lock, waiting at most `LOCK_WAIT_TIMEOUT`.
pub(crate) fn acquire_fetch_lock(dir: &Path) -> FetchLock {
    acquire_fetch_lock_with_timeout(dir, LOCK_WAIT_TIMEOUT)
}

pub(crate) fn acquire_fetch_lock_with_timeout(
    dir: &Path,
    timeout: Duration,
) -> FetchLock {
    let file = match bob_env::create_state_lock_file(dir, "capacity.lock") {
        Ok(file) => file,
        Err(_) => return FetchLock::Unavailable,
    };
    match file.try_lock_exclusive() {
        Ok(()) => return FetchLock::Acquired(file),
        Err(error) if error.kind() == ErrorKind::WouldBlock => {}
        Err(_) => return FetchLock::Unavailable,
    }

    let start = Instant::now();
    loop {
        if start.elapsed() >= timeout {
            return FetchLock::TimedOut;
        }
        thread::sleep(LOCK_WAIT_POLL);
        match file.try_lock_exclusive() {
            Ok(()) => return FetchLock::Acquired(file),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(_) => return FetchLock::Unavailable,
        }
    }
}
