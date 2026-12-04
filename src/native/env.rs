use std::{
    env,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock},
    time::UNIX_EPOCH,
};

#[cfg(unix)]
use std::fs;

#[cfg(test)]
use std::{cell::RefCell, collections::HashMap};

use chrono::{
    DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime,
    TimeZone, Utc,
};
use chrono_tz::Tz;

// Thread-local test overrides for environment variables.
//
// Lib tests share one process, and process environment is process-global:
// one test's `std::env::set_var` is visible to every other test thread, so
// parallel `cargo test --lib` flakes whenever a writer and a reader overlap
// on `BOB_DAY_FILE` or `BOB_NOW` (bob-cli-2e, bob-cli-40, bob-cli-5c).
//
// Tests must never touch process environment. Instead they set overrides
// here through `TestEnvGuard`, which are visible only to the current
// thread and restored on drop (even on panic). Production code reads
// environment through `var` and `var_os`, which consult these overrides
// first in test builds and read the real process environment otherwise.
//
// A `None` entry unsets the variable for the current thread. Code that
// passes environment to a child process (or another thread) must forward
// the effective values explicitly with `inherit_overrides`, because a
// child only inherits process environment.
#[cfg(test)]
thread_local! {
    static TEST_OVERRIDES: RefCell<HashMap<String, Option<OsString>>> =
        RefCell::new(HashMap::new());
}

/// Read an environment variable, consulting the current thread's test
/// overrides first in test builds. Falls through to process environment
/// for keys no test overrides, so ambient reads are stable: no test can
/// mutate what they see anymore.
pub(crate) fn var(key: &str) -> Result<String, env::VarError> {
    #[cfg(test)]
    {
        if let Some(hit) = TEST_OVERRIDES
            .with(|overrides| overrides.borrow().get(key).cloned())
        {
            return match hit {
                Some(value) => {
                    value.into_string().map_err(env::VarError::NotUnicode)
                }
                None => Err(env::VarError::NotPresent),
            };
        }
    }
    env::var(key)
}

/// `OsString` variant of [`var`].
pub(crate) fn var_os(key: &str) -> Option<OsString> {
    #[cfg(test)]
    {
        if let Some(hit) = TEST_OVERRIDES
            .with(|overrides| overrides.borrow().get(key).cloned())
        {
            return hit;
        }
    }
    env::var_os(key)
}

/// Panic-safe scoped test environment override. Setting an override never
/// touches process environment: it is recorded in the current thread's
/// [`TEST_OVERRIDES`] map and the previous effective value is restored when
/// the guard drops. Hold the guard for the whole body of any test that
/// needs an override.
///
/// This guard is deliberately thread-local rather than a process-wide lock:
/// tests that override different keys (or the same key with the same
/// intent) still run in parallel, and ambient readers need no
/// synchronization because nothing mutates what they read.
#[cfg(test)]
pub(crate) struct TestEnvGuard {
    saved: Vec<(String, Option<OsString>)>,
}

#[cfg(test)]
impl TestEnvGuard {
    /// Override `vars` for the current thread until the guard drops. A
    /// `None` value unsets the variable. Values are `Option<&OsStr>` so
    /// both string literals (`Some(OsStr::new("..."))`) and paths
    /// (`Some(path.as_os_str())`) fit the same call.
    pub(crate) fn set(vars: &[(&str, Option<&OsStr>)]) -> Self {
        let saved = TEST_OVERRIDES.with(|overrides| {
            let mut overrides = overrides.borrow_mut();
            vars.iter()
                .map(|(key, value)| {
                    let old = overrides
                        .get(*key)
                        .cloned()
                        .unwrap_or_else(|| env::var_os(key));
                    overrides.insert(
                        (*key).to_string(),
                        value.map(|value| value.to_os_string()),
                    );
                    ((*key).to_string(), old)
                })
                .collect()
        });
        Self { saved }
    }
}

#[cfg(test)]
impl Drop for TestEnvGuard {
    fn drop(&mut self) {
        TEST_OVERRIDES.with(|overrides| {
            let mut overrides = overrides.borrow_mut();
            for (key, old) in self.saved.drain(..) {
                match old {
                    Some(old) => {
                        overrides.insert(key, Some(old));
                    }
                    None => {
                        overrides.remove(&key);
                    }
                }
            }
        });
    }
}

/// Clone the current thread's test overrides.
///
/// Thread-local overrides do not cross thread boundaries: a thread spawned
/// while overrides are active starts with an empty map. When the test itself
/// spawns the thread that must observe the overrides (for example the lock
/// waiter in `ob::tests::lock_wait_behavior`), capture them here and
/// re-apply them on the new thread with [`TestEnvGuard::set`]:
///
/// ```ignore
/// let snapshot = snapshot_overrides();
/// std::thread::spawn(move || {
///     let scoped: Vec<(&str, Option<&OsStr>)> = snapshot
///         .iter()
///         .map(|(key, value)| (key.as_str(), value.as_deref()))
///         .collect();
///     let _guard = TestEnvGuard::set(&scoped);
///     // ... work that reads overridden variables ...
/// });
/// ```
#[cfg(test)]
pub(crate) fn snapshot_overrides() -> Vec<(String, Option<OsString>)> {
    TEST_OVERRIDES.with(|overrides| {
        overrides
            .borrow()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    })
}

/// Run `f` with one test override set, restoring afterwards. Thin wrapper
/// over [`TestEnvGuard`] for the common single-key case.
#[cfg(test)]
pub(crate) fn with_var<T>(
    key: &str,
    value: impl Into<OsString>,
    f: impl FnOnce() -> T,
) -> T {
    let owned = value.into();
    let _guard = TestEnvGuard::set(&[(key, Some(owned.as_os_str()))]);
    f()
}

/// Forward the current thread's test overrides to a child process.
///
/// A spawned child inherits process environment, which tests never mutate,
/// so without this the child would miss every override. Call it on the
/// [`Command`] before spawning whenever the child (or the code it runs)
/// reads a variable a test may override. In non-test builds this is a
/// no-op.
pub(crate) fn inherit_overrides(command: &mut Command) {
    #[cfg(test)]
    {
        TEST_OVERRIDES.with(|overrides| {
            for (key, value) in overrides.borrow().iter() {
                match value {
                    Some(value) => {
                        command.env(key, value);
                    }
                    None => {
                        command.env_remove(key);
                    }
                }
            }
        });
    }
    #[cfg(not(test))]
    {
        let _ = command;
    }
}

/// Pin `TZ=UTC0` for timestamp-determinism tests.
///
/// `TZ` is read by libc, not by Rust code, so a thread-local override
/// cannot pin it; and unlike every other test variable it is always set to
/// the same value and never restored. Setting it exactly once per process
/// keeps that behavior while removing the repeated racy mutation.
#[cfg(test)]
pub(crate) fn pin_tz_utc0_for_test() {
    use std::sync::Once;
    static PIN: Once = Once::new();
    PIN.call_once(|| {
        #[allow(clippy::disallowed_methods)]
        unsafe {
            env::set_var("TZ", "UTC0");
        }
    });
}

pub fn bob_dir() -> PathBuf {
    var_os("BOB_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|path| expand_tilde(&path))
        .unwrap_or_else(|| home_dir().join("bob"))
}

pub fn plugins_dir() -> PathBuf {
    var_os("BOB_PLUGINS_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|path| expand_tilde(&path))
        .unwrap_or_else(|| {
            home_dir().join("projects/github/bobs-org/bob-plugins")
        })
}

pub fn plugin_backups_dir() -> PathBuf {
    var_os("BOB_PLUGIN_BACKUPS_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|path| expand_tilde(&path))
        .unwrap_or_else(|| {
            home_dir().join(".local/state/bob-cli/plugin-backups")
        })
}

pub fn home_dir() -> PathBuf {
    var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn state_home() -> PathBuf {
    var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".local/state"))
        })
        .unwrap_or_else(|| env::temp_dir().join("bob-cli-state"))
}

pub fn bob_cli_state_dir() -> PathBuf {
    state_home().join("bob-cli")
}

/// Create (but do not lock) a machine-wide state lock file: the directory
/// is mode 0700 and the file mode 0600. Shared by the ingest lock and the
/// `ref scan` writer lock so both serialize on the same permissions.
pub(crate) fn create_state_lock_file(
    dir: &Path,
    file_name: &str,
) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        let _ = builder.create(dir);
        let _ = std::fs::set_permissions(
            dir,
            std::fs::Permissions::from_mode(0o700),
        );
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(file_name))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            dir.join(file_name),
            std::fs::Permissions::from_mode(0o600),
        );
    }
    Ok(file)
}

pub fn bob_cli_cache_dir() -> PathBuf {
    cache_home_path().join("bob-cli")
}

/// The cache home is checked on the shared-temp fallback before script
/// materialization. Explicit user cache locations retain their existing rules.
pub(crate) fn ensure_bob_cli_cache_home() -> Result<PathBuf, String> {
    if let Some(home) = configured_cache_home() {
        return Ok(home);
    }
    let home = fallback_cache_home();
    #[cfg(unix)]
    {
        ensure_owned_private_dir(&home, effective_uid())?;
        Ok(home)
    }
    #[cfg(not(unix))]
    {
        let _ = home;
        Err(
            "secure temporary cache fallback requires a Unix user id; set HOME or XDG_CACHE_HOME".to_string(),
        )
    }
}

/// Prepare and validate the directory used for Bob state under the cache.
pub(crate) fn ensure_bob_cli_cache_dir() -> Result<PathBuf, String> {
    let home = ensure_bob_cli_cache_home()?;
    let cache = home.join("bob-cli");
    if configured_cache_home().is_none() {
        #[cfg(unix)]
        {
            ensure_owned_private_dir(&cache, effective_uid())?;
        }
        #[cfg(not(unix))]
        {
            return Err(
                "secure temporary cache fallback requires a Unix user id; set HOME or XDG_CACHE_HOME".to_string(),
            );
        }
    }
    Ok(cache)
}

fn configured_cache_home() -> Option<PathBuf> {
    var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".cache"))
        })
}

fn cache_home_path() -> PathBuf {
    configured_cache_home().unwrap_or_else(fallback_cache_home)
}

fn fallback_cache_home() -> PathBuf {
    #[cfg(unix)]
    {
        env::temp_dir().join(format!("bob-cli-cache-{}", effective_uid()))
    }
    #[cfg(not(unix))]
    {
        env::temp_dir().join(format!("bob-cli-cache-{}", std::process::id()))
    }
}

#[cfg(unix)]
fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and returns the process' effective uid.
    unsafe { libc::geteuid() }
}

#[cfg(unix)]
fn ensure_owned_private_dir(path: &Path, uid: u32) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    match builder.create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            return Err(format!(
                "create secure cache directory {}: {error}",
                path.display()
            ));
        }
    }

    let metadata = fs::symlink_metadata(path).map_err(|error| {
        format!("inspect cache directory {}: {error}", path.display())
    })?;
    if !metadata.file_type().is_dir() {
        return Err(format!(
            "refusing insecure cache directory {}: expected a real directory",
            path.display()
        ));
    }
    if metadata.uid() != uid {
        return Err(format!(
            "refusing insecure cache directory {}: owned by uid {}, expected uid {uid}",
            path.display(),
            metadata.uid()
        ));
    }
    if metadata.permissions().mode() & 0o022 != 0 {
        return Err(format!(
            "refusing insecure cache directory {}: group or other users can write to it",
            path.display()
        ));
    }
    if metadata.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(
            |error| {
                format!("secure cache directory {}: {error}", path.display())
            },
        )?;
    }

    let verified = fs::symlink_metadata(path).map_err(|error| {
        format!("verify cache directory {}: {error}", path.display())
    })?;
    if !verified.file_type().is_dir()
        || verified.uid() != uid
        || verified.permissions().mode() & 0o022 != 0
    {
        return Err(format!(
            "refusing insecure cache directory {}: ownership or permissions changed during validation",
            path.display()
        ));
    }
    Ok(())
}

pub fn expand_tilde(path: &Path) -> PathBuf {
    let Some(path_text) = path.to_str() else {
        return path.to_path_buf();
    };

    if path_text == "~" {
        return home_dir();
    }

    if let Some(suffix) = path_text.strip_prefix("~/") {
        return home_dir().join(suffix);
    }

    path.to_path_buf()
}

pub fn current_datetime() -> NaiveDateTime {
    if let Some(override_value) =
        var("BOB_NOW").ok().filter(|value| !value.is_empty())
    {
        if let Some(parsed) = parse_offset_datetime_override(
            &override_value,
            configured_timezone(),
        ) {
            return parsed;
        }
        if let Some(parsed) = parse_datetime_override(&override_value) {
            return parsed;
        }
    }

    if let Some(date_value) = var("DATE").ok().filter(|value| !value.is_empty())
    {
        if let Some(parsed) = parse_datetime_override(&date_value) {
            return parsed;
        }

        // A date *command* (the dotfiles export `DATE=date` on every
        // host) reads the current time, so it runs in Bob's day zone. Bare
        // `date`/`gdate` names are aliases for Bob's live clock and need no
        // child process; custom commands keep their existing behavior.
        let timezone = configured_timezone();
        if !is_live_clock_command(&date_value)
            && let Some(parsed) = date_command_datetime(&date_value, timezone)
        {
            return parsed;
        }
        return localized_datetime(Utc::now(), timezone);
    }

    localized_datetime(Utc::now(), configured_timezone())
}

/// The tick-gated command whose clock read must carry a matching boundary.
/// Keep the sites explicit: the source guard below catches a raw
/// `current_datetime()` added to either command without a boundary kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TickBoundaryKind {
    ProjectsSyncDate,
    TaskReconcileDate,
}

/// Read the live Bob-local clock for a tick-gated command while naming the
/// time boundary its gate must observe.
pub(crate) fn current_datetime_for_tick_boundary(
    kind: TickBoundaryKind,
) -> NaiveDateTime {
    match kind {
        TickBoundaryKind::ProjectsSyncDate
        | TickBoundaryKind::TaskReconcileDate => current_datetime(),
    }
}

/// Resolve a Bob-zone wall time to UTC. If a daylight-saving gap makes the
/// requested wall time nonexistent, use the first valid minute after it; an
/// ambiguous wall time uses its first occurrence. This keeps reported
/// time-boundaries conservative for readers that compare local wall clocks.
pub(crate) fn local_datetime_to_utc(
    local: NaiveDateTime,
) -> Option<DateTime<Utc>> {
    let timezone = configured_timezone();
    for minute in 0..=24 * 60 {
        let candidate = local.checked_add_signed(Duration::minutes(minute))?;
        let resolved = match timezone {
            Some(timezone) => timezone
                .from_local_datetime(&candidate)
                .earliest()
                .map(|value| value.with_timezone(&Utc)),
            None => Local
                .from_local_datetime(&candidate)
                .earliest()
                .map(|value| value.with_timezone(&Utc)),
        };
        if let Some(resolved) = resolved {
            return Some(resolved);
        }
    }
    None
}

/// First instant of the next Bob-local day, represented in UTC.
pub(crate) fn next_day_boundary_utc(
    now: NaiveDateTime,
) -> Option<DateTime<Utc>> {
    let midnight = now.date().succ_opt()?.and_hms_opt(0, 0, 0)?;
    local_datetime_to_utc(midnight)
}

/// The config `timezone` that defines Bob's day, or `None` for the host
/// zone. Startup validation already rejected an invalid name. The config
/// path and its length/mtime fingerprint keep repeated clock reads from
/// reparsing YAML while still observing in-process config changes.
pub fn configured_timezone() -> Option<Tz> {
    let path = super::config::config_path();
    let fingerprint = timezone_config_fingerprint(&path);
    static CACHE: OnceLock<Mutex<Option<CachedTimezone>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if let (Some(fingerprint), Some(entry)) =
        (fingerprint.as_ref(), cache.as_ref())
        && entry.path == path
        && entry.fingerprint == *fingerprint
    {
        return entry.timezone;
    }

    let timezone =
        super::config::load_day_timezone(&path).unwrap_or_else(|error| {
            panic!("invalid Bob timezone configuration: {error}")
        });
    if let Some(fingerprint) = fingerprint {
        *cache = Some(CachedTimezone {
            path,
            fingerprint,
            timezone,
        });
    }
    timezone
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum TimezoneConfigFingerprint {
    Missing,
    Present { len: u64, mtime_ns: u128 },
}

struct CachedTimezone {
    path: PathBuf,
    fingerprint: TimezoneConfigFingerprint,
    timezone: Option<Tz>,
}

fn timezone_config_fingerprint(
    path: &Path,
) -> Option<TimezoneConfigFingerprint> {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            let mtime_ns = metadata
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos();
            Some(TimezoneConfigFingerprint::Present {
                len: metadata.len(),
                mtime_ns,
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Some(TimezoneConfigFingerprint::Missing)
        }
        Err(_) => None,
    }
}

fn localized_datetime(
    now: DateTime<Utc>,
    timezone: Option<Tz>,
) -> NaiveDateTime {
    match timezone {
        Some(timezone) => now.with_timezone(&timezone).naive_local(),
        None => now.with_timezone(&Local).naive_local(),
    }
}

pub fn default_day_file(bob_dir: &Path) -> PathBuf {
    let today = current_datetime();
    bob_dir.join(format!("{:04}", today.year())).join(format!(
        "{:04}{:02}{:02}.md",
        today.year(),
        today.month(),
        today.day()
    ))
}

/// Parse an RFC 3339 `BOB_NOW` carrying an explicit offset (for example
/// `2026-11-11T10:00:00-05:00` or a `Z` suffix) into wall-clock time in
/// `timezone`, preserving the instant. Without a configured zone the host
/// zone applies. Values without an offset are not handled here; they fall
/// through to [`parse_datetime_override`].
fn parse_offset_datetime_override(
    value: &str,
    timezone: Option<Tz>,
) -> Option<NaiveDateTime> {
    let parsed = DateTime::parse_from_rfc3339(value.trim()).ok()?;
    Some(match timezone {
        Some(timezone) => parsed.with_timezone(&timezone).naive_local(),
        None => parsed.with_timezone(&Local).naive_local(),
    })
}

pub fn parse_datetime_override(value: &str) -> Option<NaiveDateTime> {
    let normalized = value.replace('T', " ");
    for format in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(parsed) = NaiveDateTime::parse_from_str(&normalized, format) {
            return Some(parsed);
        }
    }

    NaiveDate::parse_from_str(&normalized, "%Y-%m-%d")
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
}

pub fn parse_hhmm(value: &str) -> Option<NaiveTime> {
    let normalized = value.replace(':', "");
    if normalized.len() != 4
        || !normalized.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }

    let hour = normalized[..2].parse().ok()?;
    let minute = normalized[2..].parse().ok()?;
    NaiveTime::from_hms_opt(hour, minute, 0)
}

pub fn exit_code(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }

    1
}

pub fn os_to_string(value: &OsStr) -> String {
    value.to_string_lossy().into_owned()
}

/// Resolve the `uv` binary shared by the web-clip and Keep adapters.
///
/// Returns the path plus whether it was found outside `PATH`. `PATH` is
/// checked first; then `$HOME/.local/bin/uv`, `$HOME/.cargo/bin/uv`,
/// `/opt/homebrew/bin/uv`, and `/usr/local/bin/uv`, in that order. The
/// Mac app environment sees only `~/.local/bin`, so the fallbacks keep
/// `bob ref create` and `bob gkeep` working there.
pub fn resolve_uv() -> Option<(PathBuf, bool)> {
    if let Some(path) = find_on_path("uv") {
        return Some((path, false));
    }
    let home = home_dir();
    let mut candidates = vec![
        home.join(".local/bin/uv"),
        home.join(".cargo/bin/uv"),
        PathBuf::from("/opt/homebrew/bin/uv"),
        PathBuf::from("/usr/local/bin/uv"),
    ];
    candidates.retain(|path| is_executable_file(path));
    candidates.into_iter().next().map(|path| (path, true))
}

/// Look `name` up on `PATH`, returning an executable file if found.
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    let paths = var_os("PATH")?;
    env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|path| is_executable_file(path))
}

#[cfg(unix)]
pub fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && path
            .metadata()
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

#[cfg(not(unix))]
pub fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

fn date_command_datetime(
    date_command: &str,
    timezone: Option<Tz>,
) -> Option<NaiveDateTime> {
    let output =
        run_date_command(date_command, ["+%Y-%m-%d %H:%M:%S"], timezone)?;
    parse_datetime_override(output.trim())
}

fn run_date_command<const N: usize>(
    date_command: &str,
    args: [&str; N],
    timezone: Option<Tz>,
) -> Option<String> {
    let parts = split_command(date_command);
    let (program, command_args) = parts.split_first()?;
    let mut command = Command::new(program);
    command.args(command_args).args(args);
    if let Some(timezone) = timezone {
        command.env("TZ", timezone.name());
    }
    let output = command.output().ok()?;

    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn split_command(command: &str) -> Vec<OsString> {
    command.split_whitespace().map(OsString::from).collect()
}

fn is_live_clock_command(command: &str) -> bool {
    let parts = split_command(command);
    if parts.len() != 1 {
        return false;
    }
    Path::new(&parts[0])
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| matches!(name, "date" | "gdate"))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use chrono::{Duration, TimeZone, Timelike, Utc};

    use super::{
        configured_timezone, current_datetime, ensure_bob_cli_cache_dir,
        is_live_clock_command, localized_datetime, TestEnvGuard,
    };

    #[cfg(unix)]
    use super::ensure_owned_private_dir;

    #[test]
    fn tick_gated_clock_reads_declare_their_boundary_kind() {
        for (name, source, boundary_kind) in [
            (
                "projects sync",
                include_str!("projects/sync_engine.rs"),
                "TickBoundaryKind::ProjectsSyncDate",
            ),
            (
                "task reconcile",
                include_str!("task_status_hooks/sync.rs"),
                "TickBoundaryKind::TaskReconcileDate",
            ),
        ] {
            let reads = source
                .matches("current_datetime_for_tick_boundary(")
                .count();
            assert!(reads > 0, "{name} has no boundary-typed clock read");
            assert_eq!(
                source.matches("bob_env::current_datetime()").count(),
                0,
                "{name} has an untyped clock read",
            );
            assert_eq!(
                source.matches(boundary_kind).count(),
                reads,
                "each {name} clock read must name {boundary_kind}",
            );
        }

        let reconcile = include_str!("task_status_hooks/sync.rs");
        let follow_call = reconcile
            .split("let (gap_notes_moved, gap_note_boundary) = apply_gap_note_follow(")
            .nth(1)
            .expect("reconcile's Gap Note follow call");
        assert!(
            follow_call.lines().take(10).any(|line| line.trim() == "planning_now,"),
            "Gap Note follow must use reconcile's boundary-typed planning clock"
        );
    }

    #[test]
    fn configured_timezone_keeps_the_eastern_day_through_utc_midnight() {
        let eastern: chrono_tz::Tz = "America/New_York".parse().unwrap();

        for (hour, minute, expected_hour, expected_minute) in
            [(0, 0, 20, 0), (1, 0, 21, 0), (2, 0, 22, 0), (3, 59, 23, 59)]
        {
            let utc =
                Utc.with_ymd_and_hms(2026, 10, 24, hour, minute, 0).unwrap();
            let local = localized_datetime(utc, Some(eastern));
            assert_eq!(local.date().to_string(), "2026-10-23");
            assert_eq!(
                (local.time().hour(), local.time().minute()),
                (expected_hour, expected_minute)
            );
        }

        let eastern_midnight =
            Utc.with_ymd_and_hms(2026, 10, 24, 4, 0, 0).unwrap();
        assert_eq!(
            localized_datetime(eastern_midnight, Some(eastern))
                .date()
                .to_string(),
            "2026-10-24"
        );
    }

    #[test]
    fn no_configured_timezone_uses_the_host_timezone() {
        let utc = Utc.with_ymd_and_hms(2026, 10, 24, 0, 0, 0).unwrap();
        let host_local = utc.with_timezone(&chrono::Local).naive_local();
        assert_eq!(localized_datetime(utc, None), host_local);
    }

    #[test]
    fn date_command_override_runs_in_the_configured_timezone() {
        // The dotfiles export `DATE=date` on every host. UTC+14 is ahead of
        // every host zone, so only the configured zone can produce it.
        let dir = tempfile::tempdir().expect("config dir");
        let config = dir.path().join("config.yml");
        std::fs::write(&config, "timezone: Pacific/Kiritimati\n")
            .expect("config");
        let _guard = TestEnvGuard::set(&[
            ("BOB_NOW", None),
            ("DATE", Some(OsStr::new("date"))),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ]);
        let kiritimati: chrono_tz::Tz = "Pacific/Kiritimati".parse().unwrap();
        let local_now = || Utc::now().with_timezone(&kiritimati).naive_local();

        let before = local_now() - Duration::seconds(1);
        let reported = current_datetime();
        let after = local_now();
        assert!(
            before <= reported && reported <= after,
            "{reported} not within {before}..={after}"
        );
    }

    #[test]
    fn configured_timezone_cache_observes_config_edits_and_path_switches() {
        let dir = tempfile::tempdir().expect("config dir");
        let first = dir.path().join("first.yml");
        let second = dir.path().join("second.yml");
        std::fs::write(&first, "timezone: Pacific/Kiritimati\n")
            .expect("first config");
        std::fs::write(&second, "timezone: Europe/Paris\n")
            .expect("second config");
        let _first_guard = TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(first.as_os_str())),
            ("BOB_NOW", None),
            ("DATE", None),
        ]);

        assert_eq!(configured_timezone(), Some(chrono_tz::Pacific::Kiritimati));
        std::fs::write(&first, "timezone: America/New_York\n")
            .expect("rewrite config");
        assert_eq!(configured_timezone(), Some(chrono_tz::America::New_York));

        {
            let _second_guard = TestEnvGuard::set(&[(
                "BOB_CONFIG_FILE",
                Some(second.as_os_str()),
            )]);
            assert_eq!(configured_timezone(), Some(chrono_tz::Europe::Paris));
        }
        assert_eq!(configured_timezone(), Some(chrono_tz::America::New_York));
    }

    #[test]
    fn date_command_names_are_live_clock_aliases_only_without_arguments() {
        assert!(is_live_clock_command("date"));
        assert!(is_live_clock_command("gdate"));
        assert!(is_live_clock_command("/opt/homebrew/bin/gdate"));
        assert!(!is_live_clock_command("gdate --utc"));
        assert!(!is_live_clock_command("some-command gdate"));
    }

    #[cfg(unix)]
    #[test]
    fn bare_gdate_path_skips_spawn_but_gdate_with_arguments_still_runs() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("date command dir");
        let config = dir.path().join("config.yml");
        let date_program = dir.path().join("gdate");
        let marker = dir.path().join("spawned");
        std::fs::write(&config, "timezone: America/New_York\n")
            .expect("config");
        std::fs::write(
            &date_program,
            format!(
                "#!/bin/sh\nprintf 'spawned\\n' >> '{}'\nprintf '2026-11-11 10:00:00\\n'\n",
                marker.display()
            ),
        )
        .expect("fake gdate");
        let mut permissions = std::fs::metadata(&date_program)
            .expect("gdate metadata")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&date_program, permissions)
            .expect("make gdate executable");

        let _guard = TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_NOW", None),
            ("DATE", Some(date_program.as_os_str())),
        ]);
        let timezone = chrono_tz::America::New_York;
        let before = Utc::now().with_timezone(&timezone).naive_local()
            - Duration::seconds(1);
        let reported = current_datetime();
        let after = Utc::now().with_timezone(&timezone).naive_local()
            + Duration::seconds(1);
        assert!(before <= reported && reported <= after);
        assert!(!marker.exists(), "bare gdate unexpectedly spawned");

        let command = format!("{} --utc", date_program.display());
        let _args_guard =
            TestEnvGuard::set(&[("DATE", Some(OsStr::new(&command)))]);
        assert_eq!(current_datetime().to_string(), "2026-11-11 10:00:00");
        assert_eq!(
            std::fs::read_to_string(marker)
                .expect("spawn marker")
                .trim(),
            "spawned"
        );
    }

    #[test]
    fn bob_now_with_an_explicit_offset_is_honored() {
        // `BOB_NOW=2026-11-11T10:00:00-05:00` used to fall back to the
        // clock; the offset form must win and name the same wall time in
        // the configured zone.
        let dir = tempfile::tempdir().expect("config dir");
        let config = dir.path().join("config.yml");
        std::fs::write(&config, "timezone: America/New_York\n")
            .expect("config");
        let _guard = TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_NOW", Some(OsStr::new("2026-11-11T10:00:00-05:00"))),
            ("DATE", None),
        ]);
        assert_eq!(current_datetime().to_string(), "2026-11-11 10:00:00");
        // The same instant expressed in UTC lands on Eastern wall time.
        let _utc_guard = TestEnvGuard::set(&[(
            "BOB_NOW",
            Some(OsStr::new("2026-11-11T15:00:00Z")),
        )]);
        assert_eq!(current_datetime().to_string(), "2026-11-11 10:00:00");
    }

    #[cfg(unix)]
    #[test]
    fn secure_temp_cache_directory_is_private_and_owned() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let directory = tempfile::tempdir().expect("temp parent");
        let path = directory.path().join("cache");
        let uid = unsafe { libc::geteuid() };
        ensure_owned_private_dir(&path, uid).expect("secure cache directory");
        let metadata = std::fs::metadata(&path).expect("cache metadata");
        assert_eq!(metadata.uid(), uid);
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn secure_temp_cache_refuses_group_or_other_writable_directories() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().expect("temp parent");
        let path = directory.path().join("cache");
        std::fs::create_dir(&path).expect("cache directory");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o770))
            .expect("permissive mode");

        let error = ensure_owned_private_dir(&path, unsafe { libc::geteuid() })
            .expect_err("writable cache must be refused");
        assert!(error.contains("group or other users can write"));
    }

    #[test]
    fn cache_dir_uses_configured_home_without_secure_temp_setup() {
        let directory = tempfile::tempdir().expect("cache parent");
        let cache_home = directory.path().join("xdg-cache");
        let _guard = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
            ("HOME", None),
        ]);
        assert_eq!(
            ensure_bob_cli_cache_dir().expect("configured cache"),
            cache_home.join("bob-cli")
        );
    }
}
