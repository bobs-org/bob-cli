//! Shared Git plumbing used by vault maintenance commands.
//!
//! This module owns the exclusive maintenance lock plus the child environment
//! and `git -C <vault>` command builder used for unattended commits and pushes.

#[cfg(not(test))]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(test)]
use std::{cell::Cell, collections::HashMap};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};

use chrono::{DateTime, SecondsFormat, Utc};
use fs2::FileExt;
use serde::{Deserialize, Serialize};

use super::env as bob_env;

/// Environment variables injected into every `git` child process.
pub(crate) type ChildEnv = Vec<(OsString, OsString)>;

pub(crate) const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(150);
const LOCK_OWNER_RECORD_LIMIT: usize = 2048;
const LOCK_OWNER_HOST_LIMIT: usize = 128;
const LOCK_OWNER_COMMAND_LIMIT: usize = 200;

#[cfg(not(test))]
type ActiveLocks = usize;

#[cfg(test)]
type ActiveLocks = HashMap<std::thread::ThreadId, usize>;

static CACHE_WRITE_STATE: OnceLock<Mutex<ActiveLocks>> = OnceLock::new();

#[cfg(not(test))]
static COMPLETION_READ_ONLY: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
thread_local! {
    static COMPLETION_READ_ONLY_TEST: Cell<usize> = const { Cell::new(0) };
}

fn cache_write_state() -> MutexGuard<'static, ActiveLocks> {
    CACHE_WRITE_STATE
        .get_or_init(|| Mutex::new(ActiveLocks::default()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn record_active_lock(active_locks: &mut ActiveLocks) {
    #[cfg(not(test))]
    {
        *active_locks += 1;
    }
    #[cfg(test)]
    {
        *active_locks.entry(std::thread::current().id()).or_insert(0) += 1;
    }
}

fn has_active_lock(active_locks: &ActiveLocks) -> bool {
    #[cfg(not(test))]
    {
        *active_locks > 0
    }
    #[cfg(test)]
    {
        active_locks
            .get(&std::thread::current().id())
            .copied()
            .unwrap_or(0)
            > 0
    }
}

/// Held for the whole `bob __complete` request so vault-cache scans can
/// reuse a warm envelope without creating directories or writing one.
#[must_use]
pub(crate) struct CompletionReadOnlyGuard {
    _private: (),
}

impl Drop for CompletionReadOnlyGuard {
    fn drop(&mut self) {
        #[cfg(not(test))]
        COMPLETION_READ_ONLY.fetch_sub(1, Ordering::SeqCst);
        #[cfg(test)]
        COMPLETION_READ_ONLY_TEST
            .with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

pub(crate) fn enter_completion_read_only() -> CompletionReadOnlyGuard {
    #[cfg(not(test))]
    COMPLETION_READ_ONLY.fetch_add(1, Ordering::SeqCst);
    #[cfg(test)]
    COMPLETION_READ_ONLY_TEST.with(|depth| depth.set(depth.get() + 1));
    CompletionReadOnlyGuard { _private: () }
}

/// Whether a `bob __complete` request is running, which must not write caches.
pub(crate) fn completion_is_read_only() -> bool {
    #[cfg(not(test))]
    {
        COMPLETION_READ_ONLY.load(Ordering::SeqCst) > 0
    }
    #[cfg(test)]
    {
        COMPLETION_READ_ONLY_TEST.with(|depth| depth.get() > 0)
    }
}

/// Admission held for the full duration of a cache persistence operation.
/// Maintenance lock acquisition takes the same mutex around the OS-lock
/// attempt and ownership mark, making the two transitions mutually exclusive.
pub(crate) struct CacheWriteAdmission {
    _state: MutexGuard<'static, ActiveLocks>,
}

pub(crate) fn try_admit_cache_write() -> Option<CacheWriteAdmission> {
    if completion_is_read_only() {
        return None;
    }
    let state = match CACHE_WRITE_STATE
        .get_or_init(|| Mutex::new(ActiveLocks::default()))
        .try_lock()
    {
        Ok(state) => state,
        Err(std::sync::TryLockError::Poisoned(poisoned)) => {
            poisoned.into_inner()
        }
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    (!has_active_lock(&state)).then_some(CacheWriteAdmission { _state: state })
}

/// An owning guard for the shared vault-maintenance lock.
///
/// The guard keeps the lock-file inode open for the whole critical section.
/// Acquisition timing and probe count travel with the ownership so callers can
/// report contention without maintaining a separate timer.
pub(crate) struct MaintenanceLock {
    file: File,
    pub(crate) acquired_at: Instant,
    pub(crate) waited: Duration,
    pub(crate) probes: u64,
    #[cfg(test)]
    owner_thread: std::thread::ThreadId,
}

impl std::fmt::Debug for MaintenanceLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaintenanceLock")
            .field("acquired_at", &self.acquired_at)
            .field("waited", &self.waited)
            .field("probes", &self.probes)
            .finish_non_exhaustive()
    }
}

impl Drop for MaintenanceLock {
    fn drop(&mut self) {
        let mut active_locks = cache_write_state();
        // Owner data is diagnostic only. A failed clear must never turn a
        // successful acquisition into a reported contention or release the
        // operating-system lock early.
        clear_owner_record(&mut self.file);
        let _ = FileExt::unlock(&self.file);
        #[cfg(not(test))]
        {
            *active_locks = active_locks.saturating_sub(1);
        }
        #[cfg(test)]
        {
            if let Some(count) = active_locks.get_mut(&self.owner_thread) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    active_locks.remove(&self.owner_thread);
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LockOwnerRecord {
    pub(crate) version: u8,
    pub(crate) pid: u32,
    pub(crate) host: String,
    pub(crate) command: String,
    pub(crate) acquired_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockOwnerDiagnostic {
    pub(crate) owner: Option<LockOwnerRecord>,
    pub(crate) held_for: Option<Duration>,
    pub(crate) liveness: OwnerLiveness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerLiveness {
    Alive,
    Stale,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LockWaitEvent {
    Contended(LockOwnerDiagnostic),
    Acquired { waited: Duration, probes: u64 },
    TimedOut { waited: Duration, probes: u64 },
    Failed { waited: Duration, probes: u64 },
}

impl LockOwnerDiagnostic {
    pub(crate) fn summary(&self) -> Option<String> {
        let owner = self.owner.as_ref()?;
        let held = self
            .held_for
            .map(|duration| format!(" held for {} ms", duration.as_millis()))
            .unwrap_or_default();
        Some(format!(
            "owner pid={} host={} command={}{} ({:?})",
            owner.pid, owner.host, owner.command, held, self.liveness
        ))
    }
}

/// Bounded stderr line for a waiter event. Uncontended first-probe success
/// is silent. Fail-fast (`timeout == 0`) callers skip this so JSON stdout
/// stays a single document without wait noise.
pub(crate) fn format_lock_wait_event(event: &LockWaitEvent) -> Option<String> {
    match event {
        LockWaitEvent::Contended(diagnostic) => {
            Some(match diagnostic.summary() {
                Some(summary) => {
                    format!(
                        "waiting for another vault maintenance run; {summary}"
                    )
                }
                None => {
                    "waiting for another vault maintenance run…".to_string()
                }
            })
        }
        LockWaitEvent::Acquired { waited, probes }
            if *probes > 1 || !waited.is_zero() =>
        {
            Some(format!(
                "acquired vault lock after {} ms ({} probes)",
                waited.as_millis(),
                probes
            ))
        }
        LockWaitEvent::TimedOut { waited, probes } => Some(format!(
            "timed out waiting for vault lock after {} ms ({} probes)",
            waited.as_millis(),
            probes
        )),
        LockWaitEvent::Failed { waited, probes } => Some(format!(
            "failed waiting for vault lock after {} ms ({} probes)",
            waited.as_millis(),
            probes
        )),
        LockWaitEvent::Acquired { .. } => None,
    }
}

pub(crate) fn report_lock_wait_event(event: &LockWaitEvent) {
    if let Some(line) = format_lock_wait_event(event) {
        eprintln!("bob: {line}");
    }
}

fn emit_lock_wait_event(
    timeout: Duration,
    event: LockWaitEvent,
    on_event: &mut impl FnMut(LockWaitEvent),
) {
    if !timeout.is_zero() {
        report_lock_wait_event(&event);
    }
    on_event(event);
}

fn parse_owner_record(bytes: &[u8]) -> Option<LockOwnerRecord> {
    if bytes.is_empty() || bytes.len() > LOCK_OWNER_RECORD_LIMIT {
        return None;
    }
    let record: LockOwnerRecord = serde_json::from_slice(bytes).ok()?;
    if record.version != 1
        || record.pid == 0
        || record.host.is_empty()
        || record.host.len() > LOCK_OWNER_HOST_LIMIT
        || !record
            .host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        || record.command.len() > LOCK_OWNER_COMMAND_LIMIT
        || !record
            .command
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.- ".contains(&byte))
        || DateTime::parse_from_rfc3339(&record.acquired_at)
            .map_or(true, |timestamp| timestamp.offset().local_minus_utc() != 0)
    {
        return None;
    }
    Some(record)
}

fn bounded_owner_record(file: &mut File) -> Option<LockOwnerRecord> {
    let length = file.metadata().ok()?.len();
    if length == 0 || length > LOCK_OWNER_RECORD_LIMIT as u64 {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut bytes = vec![0; length as usize];
    file.read_exact(&mut bytes).ok()?;
    parse_owner_record(&bytes)
}

fn diagnose_owner_record(
    owner: Option<LockOwnerRecord>,
    local_host: &str,
    now: DateTime<Utc>,
    mut check_liveness: impl FnMut(u32) -> OwnerLiveness,
) -> LockOwnerDiagnostic {
    let Some(record) = owner.as_ref() else {
        return LockOwnerDiagnostic {
            owner: None,
            held_for: None,
            liveness: OwnerLiveness::Unknown,
        };
    };
    let acquired = DateTime::parse_from_rfc3339(&record.acquired_at)
        .ok()
        .map(|timestamp| timestamp.with_timezone(&Utc));
    let held_for = acquired.and_then(|at| {
        let elapsed = now.signed_duration_since(at);
        (elapsed >= chrono::Duration::zero())
            .then(|| elapsed.to_std().ok())
            .flatten()
    });
    let liveness = if record.host != local_host {
        OwnerLiveness::Unknown
    } else {
        check_liveness(record.pid)
    };
    LockOwnerDiagnostic {
        owner: owner.clone(),
        held_for,
        liveness,
    }
}

fn lock_owner_diagnostic(file: &mut File) -> LockOwnerDiagnostic {
    lock_owner_diagnostic_for_host(file, &super::vault_sync::hostname_slug())
}

fn lock_owner_diagnostic_for_host(
    file: &mut File,
    local_host: &str,
) -> LockOwnerDiagnostic {
    diagnose_owner_record(
        bounded_owner_record(file),
        local_host,
        Utc::now(),
        process_liveness,
    )
}

fn process_liveness(pid: u32) -> OwnerLiveness {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return OwnerLiveness::Unknown;
        };
        if pid <= 0 {
            return OwnerLiveness::Unknown;
        }
        // SAFETY: kill(pid, 0) performs no signal delivery and only probes
        // whether this process can address the specified PID.
        let result = unsafe { libc::kill(pid, 0) };
        if result == 0 {
            OwnerLiveness::Alive
        } else if io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            OwnerLiveness::Stale
        } else {
            OwnerLiveness::Unknown
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        OwnerLiveness::Unknown
    }
}

fn current_command_prefix() -> String {
    let executable = std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .map(|name| {
            name.chars()
                .filter(|ch| ch.is_ascii_alphanumeric() || "_.-".contains(*ch))
                .take(64)
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "bob".to_string());
    let routing_word = std::env::args_os().nth(1).and_then(|word| {
        let word = word.to_string_lossy();
        (!word.is_empty()
            && word.len() <= LOCK_OWNER_COMMAND_LIMIT
            && word.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || b"_-".contains(&byte)
            }))
        .then(|| word.into_owned())
    });
    match routing_word {
        Some(word) => format!("{executable} {word}"),
        None => executable,
    }
}

fn write_owner_record(file: &mut File) {
    let host = super::vault_sync::hostname_slug();
    let host = host.chars().take(LOCK_OWNER_HOST_LIMIT).collect::<String>();
    let record = LockOwnerRecord {
        version: 1,
        pid: std::process::id(),
        host,
        command: current_command_prefix(),
        acquired_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    };
    let Ok(bytes) = serde_json::to_vec(&record) else {
        return;
    };
    if bytes.len() > LOCK_OWNER_RECORD_LIMIT {
        return;
    }
    // We hold the OS lock while replacing the whole bounded record.
    if file.set_len(0).is_ok()
        && file.seek(SeekFrom::Start(0)).is_ok()
        && file.write_all(&bytes).is_ok()
    {
        let _ = file.flush();
    }
}

fn clear_owner_record(file: &mut File) {
    let _ = file.set_len(0);
    let _ = file.seek(SeekFrom::Start(0));
    let _ = file.flush();
}

/// Build a `git -C <vault>` command carrying the shared child environment so
/// pushes are non-interactive under cron.
///
/// This builder does not pass `--literal-pathspecs`. `git check-ignore`
/// rejects pathspec magic (`fatal: ... pathspec magic not supported ...
/// 'literal'`), and callers that pass glob pathspecs such as `*.md` need
/// globbing. Use [`git_command_literal`] when the args are real filenames
/// that may contain `*?[]`.
pub(crate) fn git_command(vault: &Path, child_env: &ChildEnv) -> Command {
    git_command_with(vault, child_env, false)
}

/// Like [`git_command`], but `--literal-pathspecs` so names such as
/// `What is Rust?.png` or `Screenshot [2].png` never glob.
pub(crate) fn git_command_literal(
    vault: &Path,
    child_env: &ChildEnv,
) -> Command {
    git_command_with(vault, child_env, true)
}

fn git_command_with(
    vault: &Path,
    child_env: &ChildEnv,
    literal_pathspecs: bool,
) -> Command {
    let mut command = Command::new("git");
    // Keep auto-maintenance in this process: a detached maintenance child can
    // hold HEAD.lock while the next vault operation updates refs.
    command
        .arg("-c")
        .arg("maintenance.autoDetach=false")
        .arg("-c")
        .arg("gc.autoDetach=false");
    if literal_pathspecs {
        command.arg("--literal-pathspecs");
    }
    command.arg("-C").arg(vault).envs(child_env.iter().cloned());
    command
}

/// Build a `git -C <vault> ... check-ignore` command.
///
/// `git check-ignore` rejects `--literal-pathspecs` (`pathspec magic not
/// supported`). [`git_command`] already omits that flag; this builder also
/// passes `--no-literal-pathspecs` so a later global literal setting cannot
/// win. `check-ignore` treats each argument as a plain path string and never
/// glob-expands, so wildcard vault names stay safe without literal mode.
pub(crate) fn git_check_ignore_command(
    vault: &Path,
    child_env: &ChildEnv,
) -> Command {
    let mut command = git_command(vault, child_env);
    // QuotePath would octal-escape non-ASCII paths in verbose output and
    // break ignore matching; keep them raw UTF-8.
    command
        .arg("-c")
        .arg("core.quotePath=false")
        .arg("--no-literal-pathspecs")
        .arg("check-ignore");
    command
}

/// Collect the environment injected into every child process: the ssh-agent
/// variables plus a non-interactive `GIT_SSH_COMMAND` (unless one is already
/// set).
pub(crate) fn child_env() -> ChildEnv {
    let mut values = source_ssh_agent_env();

    if bob_env::var_os("GIT_SSH_COMMAND").is_none()
        && !values
            .iter()
            .any(|(key, _)| key == OsStr::new("GIT_SSH_COMMAND"))
    {
        values.push((
            OsString::from("GIT_SSH_COMMAND"),
            OsString::from("ssh -o BatchMode=yes"),
        ));
    }

    values
}

fn source_ssh_agent_env() -> ChildEnv {
    let source_file = bob_env::home_dir().join(".ssh-agent-thing");
    if fs::metadata(&source_file).is_err() {
        return Vec::new();
    }

    let script = r#"
set +u
. "$1" >/dev/null
env -0
"#;

    let output = Command::new("bash")
        .arg("-c")
        .arg(script)
        .arg("bob-sync")
        .arg(&source_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();

    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }

    output
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let equals = entry.iter().position(|byte| *byte == b'=')?;
            let key = OsString::from(
                String::from_utf8_lossy(&entry[..equals]).into_owned(),
            );
            let value = OsString::from(
                String::from_utf8_lossy(&entry[equals + 1..]).into_owned(),
            );
            Some((key, value))
        })
        .collect()
}

/// The one line Bob prints when a vault sits inside another repository's
/// worktree: its writes stay on disk and no Git command touches that
/// repository.
pub(crate) const NOT_OWN_REPOSITORY: &str =
    "vault is not its own Git repository; kept locally, nothing committed";

/// Where a vault directory sits relative to Git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VaultGitRoot {
    /// The vault is the top level of its own worktree. Symlinked vault paths
    /// and linked worktrees count.
    Root,
    /// Git finds no worktree at the vault.
    NotWorktree,
    /// The vault is a subdirectory of another repository's worktree. Every
    /// commit, push or sync there would land in that repository, so Bob
    /// treats the vault as local-only.
    Nested { toplevel: PathBuf },
}

impl VaultGitRoot {
    pub(crate) fn is_root(&self) -> bool {
        matches!(self, Self::Root)
    }
}

/// Decide whether `vault` is its own Git worktree.
///
/// Runs `git rev-parse --show-toplevel` in the vault and requires the
/// canonical vault path to equal the canonical top level (or name the same
/// directory). `--is-inside-work-tree` alone also succeeds in any directory
/// nested inside an unrelated repository, which let fixture vaults commit
/// and push into their enclosing checkout.
///
/// Returns `Err` only when `git` cannot be started (`ErrorKind::NotFound`
/// when it is missing) or a path Git reported cannot be resolved; callers
/// treat that as "not proven", never as a root.
pub(crate) fn vault_git_root(
    vault: &Path,
    child_env: &ChildEnv,
) -> io::Result<VaultGitRoot> {
    let output = git_command(vault, child_env)
        .arg("rev-parse")
        .arg("--show-toplevel")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()?;
    if !output.status.success() {
        return Ok(VaultGitRoot::NotWorktree);
    }
    let mut raw = output.stdout;
    while matches!(raw.last(), Some(b'\n' | b'\r')) {
        raw.pop();
    }
    if raw.is_empty() {
        return Ok(VaultGitRoot::NotWorktree);
    }
    let toplevel = path_from_bytes(raw);
    let resolve = |path: &Path| {
        fs::canonicalize(path).map_err(|error| {
            io::Error::other(format!("resolve {}: {error}", path.display()))
        })
    };
    let vault_real = resolve(vault)?;
    let toplevel_real = resolve(&toplevel)?;
    if vault_real == toplevel_real
        || same_directory(&vault_real, &toplevel_real)
    {
        Ok(VaultGitRoot::Root)
    } else {
        Ok(VaultGitRoot::Nested {
            toplevel: toplevel_real,
        })
    }
}

#[cfg(unix)]
fn path_from_bytes(raw: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(OsString::from_vec(raw))
}

#[cfg(not(unix))]
fn path_from_bytes(raw: Vec<u8>) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&raw).into_owned())
}

/// Whether two resolved paths name one directory, for filesystems whose
/// canonical spellings can differ (case-insensitive volumes, bind mounts).
#[cfg(unix)]
fn same_directory(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(left), fs::metadata(right)) {
        (Ok(left), Ok(right)) => {
            left.dev() == right.dev() && left.ino() == right.ino()
        }
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_directory(_left: &Path, _right: &Path) -> bool {
    false
}

pub(crate) fn verify_bob_worktree(
    bob_dir: &Path,
    child_env: &ChildEnv,
) -> Result<(), String> {
    if !bob_dir.is_dir() {
        return Err(format!(
            "Bob directory does not exist: {}",
            bob_dir.display()
        ));
    }

    match vault_git_root(bob_dir, child_env)
        .map_err(|error| format!("failed to run git rev-parse: {error}"))?
    {
        VaultGitRoot::Root => Ok(()),
        VaultGitRoot::NotWorktree => Err(format!(
            "Bob directory is not a Git worktree: {}",
            bob_dir.display()
        )),
        VaultGitRoot::Nested { toplevel } => Err(format!(
            "Bob directory is not its own Git repository: {} sits inside {}; \
             nothing committed or pushed",
            bob_dir.display(),
            toplevel.display()
        )),
    }
}

/// Outcome of acquiring the shared vault-maintenance lock without printing.
#[derive(Debug)]
pub(crate) enum LockAcquireError {
    Contended { diagnostic: LockOwnerDiagnostic },
    Open { path: PathBuf, error: io::Error },
    Acquire { path: PathBuf, error: io::Error },
}

/// Acquire the exclusive run lock shared by vault maintenance commands.
///
/// Returns `Ok(Some(file))` on success (hold the guard for the duration of the
/// run), `Err(0)` when another run already holds the lock, and `Err(1)` on an
/// unexpected I/O error.
pub(crate) fn acquire_lock() -> Result<Option<MaintenanceLock>, i32> {
    report_lock(try_acquire_lock(), false)
}

pub(crate) fn acquire_lock_quiet_if_held(
) -> Result<Option<MaintenanceLock>, i32> {
    report_lock(try_acquire_lock(), true)
}

/// Acquire the shared lock without printing so callers can format contention
/// in their own output. `BOB_VAULT_SYNC_LOCK_FILE` is still honored.
pub(crate) fn try_acquire_lock() -> Result<MaintenanceLock, LockAcquireError> {
    let lock_file = lock_file_from_env().unwrap_or_else(default_lock_file);

    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_file)
        .map_err(|error| LockAcquireError::Open {
            path: lock_file.clone(),
            error,
        })?;

    let acquisition = {
        let mut active_locks = cache_write_state();
        match file.try_lock_exclusive() {
            Ok(()) => {
                record_active_lock(&mut active_locks);
                Ok(())
            }
            Err(error) => Err(error),
        }
    };
    match acquisition {
        Ok(()) => {
            let acquired_at = Instant::now();
            let mut file = file;
            write_owner_record(&mut file);
            Ok(MaintenanceLock {
                file,
                acquired_at,
                waited: Duration::ZERO,
                probes: 1,
                #[cfg(test)]
                owner_thread: std::thread::current().id(),
            })
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
            let mut file = file;
            Err(LockAcquireError::Contended {
                diagnostic: lock_owner_diagnostic(&mut file),
            })
        }
        Err(error) => Err(LockAcquireError::Acquire {
            path: lock_file,
            error,
        }),
    }
}

fn report_lock(
    result: Result<MaintenanceLock, LockAcquireError>,
    quiet_if_held: bool,
) -> Result<Option<MaintenanceLock>, i32> {
    match result {
        Ok(file) => Ok(Some(file)),
        Err(LockAcquireError::Contended { diagnostic }) => {
            if !quiet_if_held {
                let owner = diagnostic
                    .summary()
                    .map(|summary| format!("; {summary}"))
                    .unwrap_or_default();
                eprintln!("bob: another Bob vault maintenance run is already active{owner}; exiting.");
            }
            Err(0)
        }
        Err(LockAcquireError::Open { path, error }) => {
            eprintln!(
                "bob: could not open lock file {}: {error}",
                path.display()
            );
            Err(1)
        }
        Err(LockAcquireError::Acquire { path, error }) => {
            eprintln!(
                "bob: could not acquire lock file {}: {error}",
                path.display()
            );
            Err(1)
        }
    }
}

/// Failure modes for the bounded maintenance-lock wait.
#[derive(Debug)]
pub(crate) enum LockWaitError {
    Timeout { path: PathBuf },
    Open { path: PathBuf, error: io::Error },
    Acquire { path: PathBuf, error: io::Error },
}

impl std::fmt::Display for LockWaitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout { path } => write!(
                f,
                "another Bob vault maintenance run is already active (waited on {})",
                path.display()
            ),
            Self::Open { path, error } => write!(
                f,
                "could not open lock file {}: {error}",
                path.display()
            ),
            Self::Acquire { path, error } => write!(
                f,
                "could not acquire lock file {}: {error}",
                path.display()
            ),
        }
    }
}

/// Acquire the shared vault-maintenance lock, waiting up to `timeout` while
/// another run holds it.
///
/// Opens the lock file once and retries [`FileExt::try_lock_exclusive`] on
/// that fd with sleeps capped at 150 ms, so the same open handle is retained
/// for the whole wait. `on_first_wait` runs exactly once, when the
/// first poll finds the lock contended, so callers can print a single
/// "waiting…" line. A zero `timeout` fails fast without waiting.
pub(crate) fn acquire_lock_waiting(
    timeout: Duration,
    on_first_wait: impl FnOnce(),
) -> Result<MaintenanceLock, LockWaitError> {
    let mut callback = Some(on_first_wait);
    acquire_lock_waiting_with_diagnostics(timeout, move |event| {
        if matches!(event, LockWaitEvent::Contended(_))
            && let Some(callback) = callback.take()
        {
            callback();
        }
    })
}

/// Wait for the shared lock and report bounded ownership transitions.
///
/// The callback sees the first contention, an owner/liveness change, and one
/// terminal outcome. It is never called for every polling interval.
pub(crate) fn acquire_lock_waiting_with_diagnostics(
    timeout: Duration,
    on_event: impl FnMut(LockWaitEvent),
) -> Result<MaintenanceLock, LockWaitError> {
    acquire_lock_waiting_with_clock(
        timeout,
        Instant::now,
        std::thread::sleep,
        on_event,
    )
}

/// Injectable polling variant for callers that share a larger retry budget.
pub(crate) fn acquire_lock_waiting_with_clock(
    timeout: Duration,
    now: impl FnMut() -> Instant,
    sleep: impl FnMut(Duration),
    mut on_event: impl FnMut(LockWaitEvent),
) -> Result<MaintenanceLock, LockWaitError> {
    let path = lock_file_from_env().unwrap_or_else(default_lock_file);
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|error| LockWaitError::Open {
            path: path.clone(),
            error,
        })?;
    let local_host = super::vault_sync::hostname_slug();
    let mut last_owner: Option<(Option<LockOwnerRecord>, OwnerLiveness)> = None;
    let outcome = poll_lock(
        timeout,
        || {
            let acquisition = {
                let mut active_locks = cache_write_state();
                match file.try_lock_exclusive() {
                    Ok(()) => {
                        record_active_lock(&mut active_locks);
                        Ok(Some(()))
                    }
                    Err(error) => Err(error),
                }
            };
            match acquisition {
                Ok(acquired) => Ok(acquired),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    let diagnostic =
                        lock_owner_diagnostic_for_host(&mut file, &local_host);
                    let key = (diagnostic.owner.clone(), diagnostic.liveness);
                    if last_owner.as_ref() != Some(&key) {
                        last_owner = Some(key);
                        emit_lock_wait_event(
                            timeout,
                            LockWaitEvent::Contended(diagnostic),
                            &mut on_event,
                        );
                    }
                    Ok(None)
                }
                Err(error) => Err(error),
            }
        },
        now,
        sleep,
    );
    match outcome {
        Ok(((), waited, probes, acquired_at)) => {
            write_owner_record(&mut file);
            let guard = MaintenanceLock {
                file,
                acquired_at,
                waited,
                probes,
                #[cfg(test)]
                owner_thread: std::thread::current().id(),
            };
            emit_lock_wait_event(
                timeout,
                LockWaitEvent::Acquired { waited, probes },
                &mut on_event,
            );
            Ok(guard)
        }
        Err(PollLockError::Timeout { waited, probes }) => {
            emit_lock_wait_event(
                timeout,
                LockWaitEvent::TimedOut { waited, probes },
                &mut on_event,
            );
            Err(LockWaitError::Timeout { path })
        }
        Err(PollLockError::Io {
            error,
            waited,
            probes,
        }) => {
            emit_lock_wait_event(
                timeout,
                LockWaitEvent::Failed { waited, probes },
                &mut on_event,
            );
            Err(LockWaitError::Acquire { path, error })
        }
    }
}

enum PollLockError {
    Timeout {
        waited: Duration,
        probes: u64,
    },
    Io {
        error: io::Error,
        waited: Duration,
        probes: u64,
    },
}

fn poll_lock<T>(
    timeout: Duration,
    mut probe: impl FnMut() -> io::Result<Option<T>>,
    mut now: impl FnMut() -> Instant,
    mut sleep: impl FnMut(Duration),
) -> Result<(T, Duration, u64, Instant), PollLockError> {
    let started = now();
    let mut probes = 0_u64;
    let mut accounted_sleep = Duration::ZERO;
    loop {
        probes = probes.saturating_add(1);
        match probe() {
            Ok(Some(value)) => {
                let acquired_at = now();
                // A first successful probe is uncontended: do not count
                // scheduling delay between clock reads as wait time.
                let waited = if probes <= 1 {
                    Duration::ZERO
                } else {
                    acquired_at
                        .saturating_duration_since(started)
                        .saturating_add(accounted_sleep)
                };
                return Ok((value, waited, probes, acquired_at));
            }
            Ok(None) => {
                if probes <= 1 && timeout.is_zero() {
                    return Err(PollLockError::Timeout {
                        waited: Duration::ZERO,
                        probes,
                    });
                }
                let elapsed = now()
                    .saturating_duration_since(started)
                    .saturating_add(accounted_sleep);
                if elapsed >= timeout {
                    return Err(PollLockError::Timeout {
                        waited: elapsed,
                        probes,
                    });
                }
                let sleep_for = (timeout - elapsed).min(LOCK_POLL_INTERVAL);
                let before_sleep = now();
                sleep(sleep_for);
                let actual_sleep =
                    now().saturating_duration_since(before_sleep);
                if actual_sleep.is_zero() {
                    accounted_sleep = accounted_sleep.saturating_add(sleep_for);
                }
            }
            Err(error) => {
                return Err(PollLockError::Io {
                    error,
                    waited: now()
                        .saturating_duration_since(started)
                        .saturating_add(accounted_sleep),
                    probes,
                });
            }
        }
    }
}

/// Tell "not a Git worktree" apart from "git is missing".
///
/// Returns `Ok(true)` only when `vault` is the top level of its own worktree
/// (see [`vault_git_root`]), `Ok(false)` when git runs but the vault is not a
/// worktree or sits nested inside another repository's worktree, and `Err`
/// only when the git command itself cannot be started.
pub(crate) fn detect_git_worktree(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<bool, String> {
    vault_git_root(vault, child_env)
        .map(|root| root.is_root())
        .map_err(|error| format!("failed to run git rev-parse: {error}"))
}

/// Commit exactly `paths` with `message`, leaving other dirty or already-staged
/// files untouched.
///
/// Stages with `git add -- <paths>`, then checks the scoped cached diff:
/// returns `Ok(None)` when the listed paths hold no staged change. Otherwise
/// commits with `git commit -F - -- <paths>` (message on stdin) and returns
/// the new `HEAD` sha.
///
/// Refuses before staging anything unless `vault` is its own worktree root,
/// so a nested vault can never commit into an enclosing repository.
pub(crate) fn commit_paths(
    vault: &Path,
    child_env: &ChildEnv,
    message: &str,
    paths: &[PathBuf],
) -> Result<Option<String>, String> {
    commit_paths_with(vault, child_env, message, paths, &[])
}

/// [`commit_paths`] with the journals among `forced` in the same commit. The
/// vault ignores every kind of file its `.gitignore` does not name, so these
/// have to be staged by force.
pub(crate) fn commit_paths_with(
    vault: &Path,
    child_env: &ChildEnv,
    message: &str,
    paths: &[PathBuf],
    forced: &[PathBuf],
) -> Result<Option<String>, String> {
    stage_paths(vault, child_env, paths, false)?;
    stage_paths(vault, child_env, forced, true)?;
    let all = [paths, forced].concat();
    commit_staged_paths(vault, child_env, message, &all)
}

/// Stage exactly `paths`. `force` also stages paths the vault ignores.
pub(crate) fn stage_paths(
    vault: &Path,
    child_env: &ChildEnv,
    paths: &[PathBuf],
    force: bool,
) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    match vault_git_root(vault, child_env)
        .map_err(|error| format!("failed to run git rev-parse: {error}"))?
    {
        VaultGitRoot::Root => {}
        VaultGitRoot::NotWorktree => {
            return Err(format!(
                "{} is not a Git worktree; nothing committed",
                vault.display()
            ));
        }
        VaultGitRoot::Nested { .. } => return Err(NOT_OWN_REPOSITORY.into()),
    }

    let mut add = git_command_literal(vault, child_env);
    add.arg("add");
    if force {
        add.arg("--force");
    }
    let add_status = add
        .arg("--")
        .args(paths)
        .status()
        .map_err(|error| format!("failed to run git add: {error}"))?;
    if !add_status.success() {
        return Err(format!("git add -- <{} path(s)> failed", paths.len()));
    }
    Ok(())
}

/// Commit exactly `paths`, which [`stage_paths`] staged. `None` means they
/// already match `HEAD`.
pub(crate) fn commit_staged_paths(
    vault: &Path,
    child_env: &ChildEnv,
    message: &str,
    paths: &[PathBuf],
) -> Result<Option<String>, String> {
    if paths.is_empty() {
        return Ok(None);
    }
    let diff_status = git_command_literal(vault, child_env)
        .arg("diff")
        .arg("--cached")
        .arg("--quiet")
        .arg("--")
        .args(paths)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("failed to run git diff --cached: {error}"))?;
    if diff_status.success() {
        return Ok(None);
    }

    let mut commit = git_command_literal(vault, child_env);
    commit
        .arg("commit")
        .arg("-F")
        .arg("-")
        .arg("--")
        .args(paths)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = commit
        .spawn()
        .map_err(|error| format!("failed to run git commit: {error}"))?;
    child
        .stdin
        .take()
        .ok_or_else(|| "git commit has no stdin".to_string())?
        .write_all(message.as_bytes())
        .map_err(|error| format!("failed to write commit message: {error}"))?;
    let output = child
        .wait_with_output()
        .map_err(|error| format!("failed to wait for git commit: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git commit failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }

    let sha_output = git_command(vault, child_env)
        .arg("rev-parse")
        .arg("HEAD")
        .output()
        .map_err(|error| {
            format!("failed to run git rev-parse HEAD: {error}")
        })?;
    if !sha_output.status.success() {
        return Err(format!(
            "git rev-parse HEAD failed: {}",
            String::from_utf8_lossy(&sha_output.stderr).trim()
        ));
    }
    Ok(Some(
        String::from_utf8_lossy(&sha_output.stdout)
            .trim()
            .to_string(),
    ))
}

fn lock_file_from_env() -> Option<PathBuf> {
    bob_env::var_os("BOB_VAULT_SYNC_LOCK_FILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn default_lock_file() -> PathBuf {
    bob_env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("bob_sync.lock")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[test]
    fn cache_write_admission_never_waits_for_another_admission_transition() {
        let state = cache_write_state();
        let (started, started_rx) = std::sync::mpsc::channel();
        let (finished, finished_rx) = std::sync::mpsc::channel();
        let admission_thread = std::thread::spawn(move || {
            started.send(()).unwrap();
            let admitted = try_admit_cache_write().is_some();
            finished.send(admitted).unwrap();
            admitted
        });

        started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("admission thread started");
        let attempt = finished_rx.recv_timeout(Duration::from_secs(1));
        drop(state);
        let joined_attempt = admission_thread.join().unwrap();

        assert_eq!(attempt, Ok(false));
        assert!(!joined_attempt);
    }

    #[test]
    fn git_command_runs_auto_maintenance_in_foreground() {
        let child_env: ChildEnv = Vec::new();
        let command = git_command(Path::new("/tmp/vault"), &child_env);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            &args[..4],
            [
                "-c",
                "maintenance.autoDetach=false",
                "-c",
                "gc.autoDetach=false"
            ]
        );
        assert!(
            !args.iter().any(|arg| arg == "--literal-pathspecs"),
            "git_command must omit --literal-pathspecs so check-ignore and `*.md` globs keep working: {args:?}"
        );
        let literal = git_command_literal(Path::new("/tmp/vault"), &child_env);
        let literal_args: Vec<_> = literal
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            literal_args.iter().any(|arg| arg == "--literal-pathspecs"),
            "git_command_literal must pass --literal-pathspecs so `[`/`?` vault names never glob: {literal_args:?}"
        );
    }

    #[test]
    fn git_check_ignore_command_disables_literal_pathspecs_after_enabling_them()
    {
        let child_env: ChildEnv = Vec::new();
        let command =
            git_check_ignore_command(Path::new("/tmp/vault"), &child_env);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            !args.iter().any(|arg| arg == "--literal-pathspecs"),
            "git_command omits --literal-pathspecs; check-ignore must not re-enable it: {args:?}"
        );
        let no_literal = args
            .iter()
            .position(|arg| arg == "--no-literal-pathspecs")
            .unwrap();
        let check_ignore =
            args.iter().position(|arg| arg == "check-ignore").unwrap();
        assert!(no_literal < check_ignore, "{args:?}");
    }

    #[test]
    fn commit_paths_handles_wildcard_filenames_literally() {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path().join("vault");
        fs::create_dir(&vault).unwrap();
        init_repo(&vault);
        let env = git_env();

        // A literal `[2]` name: without `--literal-pathspecs` git reads it
        // as a bracket expression and stages nothing.
        let bracketed = PathBuf::from("Screenshot [2].png");
        fs::write(vault.join(&bracketed), "pixels\n").unwrap();
        let status = Command::new("git")
            .arg("-C")
            .arg(&vault)
            .args(["add", "-A"])
            .status()
            .expect("git add");
        assert!(status.success());
        let status = Command::new("git")
            .arg("-C")
            .arg(&vault)
            .args(["commit", "-m", "seed wildcards", "--quiet"])
            .status()
            .expect("git commit");
        assert!(status.success());

        fs::write(vault.join(&bracketed), "pixels-changed\n").unwrap();
        let sha =
            commit_paths(&vault, &env, "bracket change", &[bracketed.clone()])
                .expect("commit")
                .expect("bracketed file must commit literally");
        assert!(!sha.is_empty());
        assert_eq!(
            git_names(&vault, &["show", "--name-only", "--format="]),
            ["Screenshot [2].png"]
        );

        // A literal `?` name must not over-match its `X` sibling.
        for name in ["What is Rust?.png", "What is RustX.png"] {
            fs::write(vault.join(name), "v1\n").unwrap();
        }
        let status = Command::new("git")
            .arg("-C")
            .arg(&vault)
            .args(["add", "-A"])
            .status()
            .expect("git add");
        assert!(status.success());
        let status = Command::new("git")
            .arg("-C")
            .arg(&vault)
            .args(["commit", "-m", "seed question", "--quiet"])
            .status()
            .expect("git commit");
        assert!(status.success());

        fs::write(vault.join("What is Rust?.png"), "v2\n").unwrap();
        let sha = commit_paths(
            &vault,
            &env,
            "question change",
            &[PathBuf::from("What is Rust?.png")],
        )
        .expect("commit")
        .expect("question-mark file must commit literally");
        assert!(!sha.is_empty());
        assert_eq!(
            git_names(&vault, &["show", "--name-only", "--format="]),
            ["What is Rust?.png"]
        );
        assert_eq!(
            fs::read_to_string(vault.join("What is RustX.png")).unwrap(),
            "v1\n"
        );
    }

    /// Run `f` with the lock file pointed at a unique temp path.
    ///
    /// This is the only test in the suite that writes
    /// `BOB_VAULT_SYNC_LOCK_FILE`, so no concurrent test can disagree on it.
    fn with_test_lock_file(tag: &str, f: impl FnOnce(&Path)) {
        let path = std::env::temp_dir().join(format!(
            "bob-ob-lock-test-{}-{tag}.lock",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        // Thread-local override: parallel tests never observe it.
        let _guard = crate::native::env::TestEnvGuard::set(&[(
            "BOB_VAULT_SYNC_LOCK_FILE",
            Some(path.as_os_str()),
        )]);
        f(&path);
        let _ = fs::remove_file(&path);
    }

    // One test (not three) touches `BOB_VAULT_SYNC_LOCK_FILE`, so its
    // override stays unique even though overrides are thread-local.
    //
    // Setup acquires poll briefly instead of expecting the lock free on
    // the first try: a parallel test's forked-but-not-yet-exec'd child
    // inherits our open lock fd across fork (CLOEXEC clears it at exec),
    // so the file can look transiently contended under load. The hold is
    // always short-lived; a lock held past the deadline still fails.
    fn acquire_test_lock() -> MaintenanceLock {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match try_acquire_lock() {
                Ok(file) => return file,
                Err(LockAcquireError::Contended { .. })
                    if Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(error) => panic!("setup acquire lock: {error:?}"),
            }
        }
    }

    fn owner_record(
        host: &str,
        pid: u32,
        acquired_at: DateTime<Utc>,
    ) -> LockOwnerRecord {
        LockOwnerRecord {
            version: 1,
            pid,
            host: host.to_string(),
            command: "bob test".to_string(),
            acquired_at: acquired_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        }
    }

    #[test]
    fn owner_record_is_visible_while_locked_and_cleared_on_drop() {
        with_test_lock_file("owner", |path| {
            let lock = acquire_test_lock();
            assert_eq!(lock.probes, 1);
            assert_eq!(lock.waited, Duration::ZERO);
            let bytes = fs::read(path).expect("read owner record");
            let record =
                parse_owner_record(&bytes).expect("valid owner record");
            assert_eq!(record.version, 1);
            assert_eq!(record.pid, std::process::id());
            assert!(!record.host.is_empty());
            assert!(
                DateTime::parse_from_rfc3339(&record.acquired_at).is_ok(),
                "acquisition timestamp must be UTC RFC3339"
            );

            match try_acquire_lock() {
                Err(LockAcquireError::Contended { diagnostic }) => {
                    assert_eq!(diagnostic.owner, Some(record));
                    assert_eq!(diagnostic.liveness, OwnerLiveness::Alive);
                    assert!(diagnostic.held_for.is_some());
                }
                other => {
                    panic!("second open must observe contention: {other:?}")
                }
            }

            drop(lock);
            assert!(fs::read(path).expect("read cleared record").is_empty());
            let next = try_acquire_lock().expect("lock released on drop");
            drop(next);

            let unwind =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _guard =
                        try_acquire_lock().expect("lock for unwind test");
                    panic!("exercise guard drop while unwinding");
                }));
            assert!(unwind.is_err());
            assert!(
                fs::read(path).expect("read record after unwind").is_empty(),
                "Drop clears owner metadata during unwinding"
            );
        });
    }

    #[test]
    fn malformed_owner_records_are_ignored_and_liveness_is_injectable() {
        assert!(parse_owner_record(b"").is_none());
        assert!(parse_owner_record(b"not json").is_none());
        assert!(parse_owner_record(&vec![b'x'; LOCK_OWNER_RECORD_LIMIT + 1])
            .is_none());

        let now = Utc::now();
        let stale =
            owner_record("test-host", 42, now - chrono::Duration::seconds(9));
        let diagnostic = diagnose_owner_record(
            Some(stale.clone()),
            "test-host",
            now,
            |pid| {
                assert_eq!(pid, 42);
                OwnerLiveness::Stale
            },
        );
        assert_eq!(diagnostic.owner, Some(stale));
        assert_eq!(diagnostic.liveness, OwnerLiveness::Stale);
        assert!(diagnostic.held_for.unwrap() >= Duration::from_secs(9));

        let remote = owner_record("other-host", 99, now);
        let diagnostic =
            diagnose_owner_record(Some(remote), "test-host", now, |_| {
                panic!("remote host PID must not be probed")
            });
        assert_eq!(diagnostic.liveness, OwnerLiveness::Unknown);

        let future =
            owner_record("test-host", 99, now + chrono::Duration::seconds(1));
        let diagnostic =
            diagnose_owner_record(Some(future), "test-host", now, |_| {
                OwnerLiveness::Alive
            });
        assert_eq!(diagnostic.liveness, OwnerLiveness::Alive);
        assert_eq!(diagnostic.held_for, None);
    }

    #[test]
    fn polling_clamps_to_the_deadline_and_counts_the_final_probe() {
        let base = Instant::now();
        let elapsed = std::cell::Cell::new(Duration::ZERO);
        let probes = std::cell::Cell::new(0_u64);
        let mut sleeps = Vec::new();
        let result = poll_lock(
            Duration::from_millis(325),
            || {
                probes.set(probes.get() + 1);
                Ok::<Option<()>, io::Error>(None)
            },
            || base + elapsed.get(),
            |duration| {
                sleeps.push(duration);
                elapsed.set(elapsed.get() + duration);
            },
        );
        match result {
            Err(PollLockError::Timeout {
                waited,
                probes: count,
            }) => {
                assert_eq!(waited, Duration::from_millis(325));
                assert_eq!(count, 4);
            }
            _ => panic!("poll should time out exactly at its deadline"),
        }
        assert_eq!(probes.get(), 4);
        assert_eq!(
            sleeps,
            [
                Duration::from_millis(150),
                Duration::from_millis(150),
                Duration::from_millis(25)
            ]
        );
    }

    #[test]
    fn first_successful_probe_reports_zero_wait_despite_clock_advance() {
        let base = Instant::now();
        let ticks = std::cell::Cell::new(0_u32);
        let result = poll_lock(
            Duration::from_secs(1),
            || Ok::<Option<()>, io::Error>(Some(())),
            || {
                ticks.set(ticks.get() + 1);
                base + Duration::from_millis(10 * u64::from(ticks.get()))
            },
            |_| {},
        );
        match result {
            Ok((_, waited, probes, _)) => {
                assert_eq!(waited, Duration::ZERO);
                assert_eq!(probes, 1);
            }
            Err(_) => panic!("uncontended first probe must succeed"),
        }
    }

    #[test]
    fn format_lock_wait_event_names_owner_and_skips_uncontended_acquire() {
        let diagnostic = LockOwnerDiagnostic {
            owner: Some(LockOwnerRecord {
                version: 1,
                pid: 42,
                host: "athena".to_string(),
                command: "bob task".to_string(),
                acquired_at: "2026-11-30T00:00:00Z".to_string(),
            }),
            held_for: Some(Duration::from_millis(450)),
            liveness: OwnerLiveness::Alive,
        };
        let contended = format_lock_wait_event(&LockWaitEvent::Contended(
            diagnostic.clone(),
        ))
        .expect("contended wait names the owner");
        assert!(contended.contains("owner pid=42"));
        assert!(contended.contains("host=athena"));
        assert!(contended.contains("held for 450 ms"));
        assert!(format_lock_wait_event(&LockWaitEvent::Acquired {
            waited: Duration::ZERO,
            probes: 1,
        })
        .is_none());
        assert!(format_lock_wait_event(&LockWaitEvent::Acquired {
            waited: Duration::from_millis(150),
            probes: 2,
        })
        .is_some());
    }

    #[test]
    fn diagnostics_notify_on_contention_and_once_at_the_terminal_outcome() {
        with_test_lock_file("events", |_| {
            let held = acquire_test_lock();
            // The contention is real; only the clock is fake. Real sleeps
            // overshoot on loaded hosts (macOS runners routinely wake
            // 50-150 ms late), so a wall clock fits a varying number of
            // probes into the budget. Advancing a fake clock by exactly
            // each requested sleep pins the schedule the poller promises.
            let base = Instant::now();
            let elapsed = std::cell::Cell::new(Duration::ZERO);
            let mut sleeps = Vec::new();
            let mut events = Vec::new();
            let result = acquire_lock_waiting_with_clock(
                Duration::from_millis(325),
                || base + elapsed.get(),
                |duration| {
                    sleeps.push(duration);
                    elapsed.set(elapsed.get() + duration);
                },
                |event| events.push(event),
            );
            assert!(matches!(result, Err(LockWaitError::Timeout { .. })));
            assert_eq!(
                sleeps,
                [
                    Duration::from_millis(150),
                    Duration::from_millis(150),
                    Duration::from_millis(25)
                ]
            );
            assert_eq!(events.len(), 2, "polls must not emit repeated notices");
            assert!(matches!(
                events.first(),
                Some(LockWaitEvent::Contended(LockOwnerDiagnostic {
                    owner: Some(_),
                    ..
                }))
            ));
            assert!(matches!(
                events.get(1),
                Some(LockWaitEvent::TimedOut { waited, probes: 4 })
                    if *waited == Duration::from_millis(325)
            ));
            drop(held);
        });
    }

    #[test]
    fn lock_wait_behavior() {
        with_test_lock_file("wait", |path| {
            let waits = Arc::new(AtomicUsize::new(0));

            // While held, a short budget times out and the callback fires once.
            let held = acquire_test_lock();
            let waits_before = Arc::clone(&waits);
            let result = acquire_lock_waiting(Duration::from_millis(400), {
                let waits_before = Arc::clone(&waits_before);
                move || {
                    waits_before.fetch_add(1, Ordering::SeqCst);
                }
            });
            assert!(
                matches!(result, Err(LockWaitError::Timeout { .. })),
                "expected timeout, got {result:?}"
            );
            assert_eq!(waits_before.load(Ordering::SeqCst), 1);
            assert!(
                parse_owner_record(
                    &fs::read(path).expect("owner remains held")
                )
                .is_some(),
                "a failed waiter must not clear the active owner's record"
            );
            drop(held);

            // A waiter blocked while held acquires after release, firing the
            // callback exactly once more. Thread-local overrides do not
            // cross threads, so the waiter re-applies this thread's
            // snapshot: without it the waiter would resolve a different
            // lock file and never contend.
            let held = acquire_test_lock();
            let snapshot = crate::native::env::snapshot_overrides();
            let handle = std::thread::spawn({
                let waits = Arc::clone(&waits);
                move || {
                    let scoped: Vec<(&str, Option<&std::ffi::OsStr>)> =
                        snapshot
                            .iter()
                            .map(|(key, value)| {
                                (key.as_str(), value.as_deref())
                            })
                            .collect();
                    let _guard = crate::native::env::TestEnvGuard::set(&scoped);
                    acquire_lock_waiting(Duration::from_secs(10), move || {
                        waits.fetch_add(1, Ordering::SeqCst);
                    })
                }
            });
            std::thread::sleep(Duration::from_millis(500));
            drop(held);
            let acquired = handle.join().expect("waiter thread").expect("lock");
            drop(acquired);
            assert_eq!(
                waits.load(Ordering::SeqCst),
                2,
                "callback must fire exactly once per wait"
            );

            // Uncontended, the lock is acquired without waiting or calling back.
            // Poll briefly first: like the setup path above, a parallel
            // test's forked-but-not-yet-exec'd child can inherit our lock fd
            // across fork and hold it transiently after we drop our copy.
            // Each attempt uses its own callback counter so a transient
            // timeout never pollutes the shared count; the winning attempt
            // must fire no callback.
            let deadline = Instant::now() + Duration::from_secs(10);
            let _guard = loop {
                let fired = Arc::new(AtomicUsize::new(0));
                let on_wait = {
                    let fired = Arc::clone(&fired);
                    move || {
                        fired.fetch_add(1, Ordering::SeqCst);
                    }
                };
                match acquire_lock_waiting(Duration::ZERO, on_wait) {
                    Ok(guard) => {
                        assert_eq!(guard.probes, 1);
                        assert!(guard.waited < Duration::from_millis(1));
                        assert_eq!(
                            fired.load(Ordering::SeqCst),
                            0,
                            "uncontended acquire must not wait"
                        );
                        break guard;
                    }
                    Err(LockWaitError::Timeout { .. })
                        if Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(error) => panic!("uncontended acquire: {error:?}"),
                }
            };
            assert_eq!(waits.load(Ordering::SeqCst), 2);
        });
    }

    fn git_env() -> ChildEnv {
        Vec::new()
    }

    fn init_repo(vault: &Path) {
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(vault)
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("git");
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "commit.gpgsign", "false"]);
        fs::write(vault.join("a.md"), "a\n").unwrap();
        fs::write(vault.join("b.md"), "b\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-m", "initial"]);
    }

    fn git_names(vault: &Path, args: &[&str]) -> Vec<String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(vault)
            .args(args)
            .output()
            .expect("git");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn commit_paths_scopes_to_listed_paths() {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path().join("vault");
        fs::create_dir(&vault).unwrap();
        init_repo(&vault);
        let env = git_env();

        assert!(detect_git_worktree(&vault, &env).expect("worktree check"));

        // a.md dirty, b.md staged, c.md dirty and untracked.
        fs::write(vault.join("a.md"), "a-changed\n").unwrap();
        fs::write(vault.join("b.md"), "b-changed\n").unwrap();
        fs::write(vault.join("c.md"), "c\n").unwrap();
        assert!(git_names(&vault, &["add", "b.md"]).is_empty());

        let sha = commit_paths(
            &vault,
            &env,
            "scoped commit",
            &[PathBuf::from("a.md")],
        )
        .expect("commit")
        .expect("sha");
        assert!(!sha.is_empty());

        assert_eq!(
            git_names(&vault, &["show", "--name-only", "--format="]),
            ["a.md"]
        );
        // The staged b.md change and the dirty c.md file stay uncommitted.
        assert_eq!(
            git_names(&vault, &["diff", "--cached", "--name-only"]),
            ["b.md"]
        );
        assert_eq!(fs::read_to_string(vault.join("c.md")).unwrap(), "c\n");
        assert_eq!(
            fs::read_to_string(vault.join("b.md")).unwrap(),
            "b-changed\n"
        );

        // Nothing left to commit for a.md.
        assert_eq!(
            commit_paths(&vault, &env, "noop", &[PathBuf::from("a.md")])
                .expect("noop"),
            None
        );
        assert_eq!(
            commit_paths(&vault, &env, "empty", &[]).expect("empty"),
            None
        );
    }

    #[test]
    fn detect_git_worktree_reports_non_worktree() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert!(!detect_git_worktree(temp.path(), &git_env()).expect("check"));
    }

    #[test]
    fn vault_git_root_accepts_only_the_worktree_top_level() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("repo");
        fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let env = git_env();
        assert_eq!(vault_git_root(&repo, &env).unwrap(), VaultGitRoot::Root);

        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&repo, &link).unwrap();
        assert_eq!(vault_git_root(&link, &env).unwrap(), VaultGitRoot::Root);

        let nested = repo.join("notes/vault");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(
            vault_git_root(&nested, &env).unwrap(),
            VaultGitRoot::Nested {
                toplevel: fs::canonicalize(&repo).unwrap()
            }
        );
        assert!(!detect_git_worktree(&nested, &env).unwrap());
        let refused = verify_bob_worktree(&nested, &env).unwrap_err();
        assert!(refused.contains("not its own Git repository"), "{refused}");
        assert!(verify_bob_worktree(&repo, &env).is_ok());

        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        assert_eq!(
            vault_git_root(&outside, &env).unwrap(),
            VaultGitRoot::NotWorktree
        );
    }

    #[test]
    fn commit_paths_refuses_a_vault_nested_in_another_repository() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("repo");
        fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let nested = repo.join("vault");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join("note.md"), "note\n").unwrap();
        let head = git_names(&repo, &["rev-parse", "HEAD"]);
        let index = fs::read(repo.join(".git/index")).unwrap();

        let error = commit_paths(
            &nested,
            &git_env(),
            "escape",
            &[PathBuf::from("note.md")],
        )
        .unwrap_err();
        assert_eq!(error, NOT_OWN_REPOSITORY);
        assert_eq!(git_names(&repo, &["rev-parse", "HEAD"]), head);
        assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    }
}
