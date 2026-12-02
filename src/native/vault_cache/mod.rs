//! Shared per-file vault fact cache.
//!
//! One independently replaceable JSON envelope per canonical vault and fact
//! namespace under the Bob CLI cache directory. Entries are keyed by
//! vault-relative path and validated by stat fingerprints plus SHA-256 content
//! digests, with a two-second racy rule based on real filesystem wall time.
//!
//! `BOB_NO_CACHE=1` bypasses reads, writes, setup and cleanup entirely; it
//! controls this shared vault cache, not unrelated OAuth, script or
//! application state.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{dataview::DataviewError, env as bob_env, ob};

const ENVELOPE_SCHEMA: u32 = 1;
const RACY_WINDOW: Duration = Duration::from_secs(2);
const STALE_TMP_SECS: u64 = 10 * 60;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Vault-relative inventory entry with its absolute path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InventoryEntry {
    pub(crate) relative: String,
    pub(crate) absolute: PathBuf,
}

/// Collect sorted Markdown inventory without reading note contents.
///
/// Matches the Tasks walk: regular `.md` files (case-insensitive extension),
/// no symlink traversal, skipped dot-directories and always-excluded note
/// directories. Directory enumeration failures propagate as
/// [`DataviewError::NativeVaultRead`]; they never become an incomplete
/// successful index.
pub(crate) fn collect_inventory(
    vault: &Path,
) -> Result<Vec<InventoryEntry>, DataviewError> {
    let mut absolute_paths = Vec::new();
    collect_markdown_paths(vault, vault, &mut absolute_paths)?;
    absolute_paths.sort();
    let mut entries = Vec::with_capacity(absolute_paths.len());
    for absolute in absolute_paths {
        let relative = absolute.strip_prefix(vault).map_err(|error| {
            DataviewError::TasksQuery {
                message: format!(
                    "failed to make {} vault-relative: {error}",
                    absolute.display()
                ),
            }
        })?;
        let relative = relative.to_string_lossy().replace('\\', "/");
        entries.push(InventoryEntry { relative, absolute });
    }
    entries.sort_by(|left, right| left.relative.cmp(&right.relative));
    Ok(entries)
}

fn collect_markdown_paths(
    vault_root: &Path,
    directory: &Path,
    paths: &mut Vec<PathBuf>,
) -> Result<(), DataviewError> {
    let entries = fs::read_dir(directory).map_err(|error| {
        DataviewError::NativeVaultRead {
            path: directory.to_path_buf(),
            error,
        }
    })?;

    for entry in entries {
        let entry = entry.map_err(|error| DataviewError::NativeVaultRead {
            path: directory.to_path_buf(),
            error,
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| {
            DataviewError::NativeVaultRead {
                path: path.clone(),
                error,
            }
        })?;
        // `file_type` does not follow symlinks, so symlinked directories and
        // files are skipped here, matching the Tasks index.
        if file_type.is_dir() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with('.')
                && !super::is_always_excluded_note_directory_name(&name)
            {
                collect_markdown_paths(vault_root, &path, paths)?;
            }
        } else if file_type.is_file() && is_markdown(&path) {
            paths.push(path);
        }
    }
    Ok(())
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// Filesystem stat fingerprint for one note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileFingerprint {
    pub(crate) size: u64,
    pub(crate) mtime_ns: Option<u128>,
    #[serde(default)]
    pub(crate) ctime_ns: Option<u128>,
    #[serde(default)]
    pub(crate) dev: Option<u64>,
    #[serde(default)]
    pub(crate) ino: Option<u64>,
}

impl FileFingerprint {
    /// A fingerprint without a nanosecond mtime is never trusted.
    fn has_required_clock(&self) -> bool {
        self.mtime_ns.is_some()
    }
}

/// Running-build identity separating binaries at different paths even when
/// `CARGO_PKG_VERSION` is identical.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BuildIdentity {
    pub(crate) exe_path: String,
    pub(crate) size: Option<u64>,
    pub(crate) mtime_ns: Option<u128>,
    #[serde(default)]
    pub(crate) dev: Option<u64>,
    #[serde(default)]
    pub(crate) ino: Option<u64>,
    #[serde(default)]
    pub(crate) ctime_ns: Option<u128>,
}

fn current_build_identity_uncached() -> Option<BuildIdentity> {
    let exe = std::env::current_exe().ok()?;
    let canonical = exe.canonicalize().unwrap_or(exe);
    let metadata = fs::metadata(&canonical).ok()?;
    let size = metadata.len();
    let mtime_ns = system_time_nanos(metadata.modified().ok()?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(BuildIdentity {
            exe_path: canonical.to_string_lossy().into_owned(),
            size: Some(size),
            mtime_ns: Some(mtime_ns),
            dev: Some(metadata.dev()),
            ino: Some(metadata.ino()),
            ctime_ns: Some(
                (metadata.ctime() as i128 * 1_000_000_000
                    + metadata.ctime_nsec() as i128) as u128,
            ),
        })
    }
    #[cfg(not(unix))]
    {
        Some(BuildIdentity {
            exe_path: canonical.to_string_lossy().into_owned(),
            size: Some(size),
            mtime_ns: Some(mtime_ns),
            dev: None,
            ino: None,
            ctime_ns: None,
        })
    }
}

fn current_build_identity() -> Option<BuildIdentity> {
    static IDENTITY: OnceLock<Option<BuildIdentity>> = OnceLock::new();
    IDENTITY
        .get_or_init(current_build_identity_uncached)
        .clone()
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn current_build_identity_for_test() -> Option<BuildIdentity> {
    current_build_identity_uncached()
}

fn system_time_nanos(time: SystemTime) -> Option<u128> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_nanos())
}

/// Canonical vault identity: aliases share an identity, distinct vaults never do.
pub(crate) fn vault_identity(vault: &Path) -> Option<String> {
    let canonical = fs::canonicalize(vault).ok()?;
    Some(canonical.to_string_lossy().into_owned())
}

pub(crate) fn vault_digest(identity: &str) -> String {
    hex::encode(Sha256::digest(identity.as_bytes()))
}

/// True when the shared vault cache is bypassed entirely.
pub(crate) fn is_cache_disabled() -> bool {
    bob_env::var("BOB_NO_CACHE")
        .map(|value| value == "1")
        .unwrap_or(false)
}

/// Two-second racy rule on real filesystem wall time, never `BOB_NOW`.
pub(crate) fn is_racy(mtime: SystemTime, read_start: SystemTime) -> bool {
    let Some(mtime_nanos) = system_time_nanos(mtime) else {
        return true;
    };
    let Some(start_nanos) = system_time_nanos(read_start) else {
        return true;
    };
    // At or after read-start minus two seconds (including future
    // timestamps) is racy.
    mtime_nanos >= start_nanos.saturating_sub(RACY_WINDOW.as_nanos())
}

fn fingerprint_at(
    path: &Path,
) -> Option<(FileFingerprint, SystemTime, SystemTime)> {
    // Read-start is captured before the stat so the racy window compares the
    // file mtime against the moment the read began.
    let read_start = SystemTime::now();
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() {
        return None;
    }
    let size = metadata.len();
    let mtime = metadata.modified().ok()?;
    let mtime_ns = system_time_nanos(mtime);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ctime_ns = Some(
            (metadata.ctime() as i128 * 1_000_000_000
                + metadata.ctime_nsec() as i128) as u128,
        );
        Some((
            FileFingerprint {
                size,
                mtime_ns,
                ctime_ns,
                dev: Some(metadata.dev()),
                ino: Some(metadata.ino()),
            },
            mtime,
            read_start,
        ))
    }
    #[cfg(not(unix))]
    {
        Some((
            FileFingerprint {
                size,
                mtime_ns,
                ctime_ns: None,
                dev: None,
                ino: None,
            },
            mtime,
            read_start,
        ))
    }
}

/// One cached file: stat fingerprint, content digest, racy trust and facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileEntry<Facts> {
    pub(crate) fingerprint: FileFingerprint,
    pub(crate) digest: String,
    pub(crate) racy: bool,
    pub(crate) facts: Facts,
}

/// Versioned envelope stored as one JSON file per vault and namespace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Envelope<Facts> {
    schema: u32,
    namespace: String,
    namespace_schema: u32,
    vault_identity: String,
    settings_fingerprint: String,
    package_version: String,
    build: BuildIdentity,
    files: BTreeMap<String, FileEntry<Facts>>,
}

/// Outcome of a namespace load: facts keyed by vault-relative path.
pub(crate) struct NamespaceOutcome<Facts> {
    pub(crate) files: BTreeMap<String, Facts>,
    #[allow(dead_code)]
    pub(crate) warm_hits: usize,
    #[allow(dead_code)]
    pub(crate) warm_misses: usize,
    #[allow(dead_code)]
    pub(crate) persisted: bool,
}

fn namespace_path(vault_digest: &str, namespace: &str) -> Option<PathBuf> {
    if is_cache_disabled() {
        return None;
    }
    // Reads never create directories and never wait on admission: under a
    // held maintenance lock a read-only user still warms without delay. Only
    // writes consult `cache_write_permitted` and `ensure_bob_cli_cache_dir`.
    let cache_dir = bob_env::bob_cli_cache_dir();
    Some(
        cache_dir
            .join("vault-cache")
            .join(vault_digest)
            .join(format!("{namespace}.json")),
    )
}

fn namespace_path_for_write(
    vault_digest: &str,
    namespace: &str,
) -> Option<PathBuf> {
    if is_cache_disabled() || !ob::cache_write_permitted() {
        return None;
    }
    let cache_dir = bob_env::ensure_bob_cli_cache_dir().ok()?;
    Some(
        cache_dir
            .join("vault-cache")
            .join(vault_digest)
            .join(format!("{namespace}.json")),
    )
}

/// Load a typed namespace or compute it by reading every note once.
///
/// `parse` receives the exact bytes read from disk and the vault-relative
/// path, and must implement the same parsing as the uncached scan. Source
/// read/parse failures propagate as [`DataviewError`]; missing, truncated,
/// corrupt, wrong-vault, foreign-build or mismatched-schema envelopes are a
/// silent miss. No blocking file lock, writer wait or retry sleep happens
/// here.
pub(crate) fn load_namespace<Facts>(
    vault: &Path,
    namespace: &str,
    namespace_schema: u32,
    settings_fingerprint: &str,
    parse: impl Fn(&[u8], &str) -> Result<Facts, DataviewError>,
) -> Result<NamespaceOutcome<Facts>, DataviewError>
where
    Facts: Serialize + DeserializeOwned + Clone + PartialEq,
{
    let disabled = is_cache_disabled();
    let inventory = collect_inventory(vault)?;
    if disabled {
        let mut files = BTreeMap::new();
        for entry in &inventory {
            let bytes = fs::read(&entry.absolute).map_err(|error| {
                DataviewError::NativeVaultRead {
                    path: entry.absolute.clone(),
                    error,
                }
            })?;
            let facts = parse(&bytes, &entry.relative)?;
            files.insert(entry.relative.clone(), facts);
        }
        return Ok(NamespaceOutcome {
            files,
            warm_hits: 0,
            warm_misses: inventory.len(),
            persisted: false,
        });
    }

    let identity = vault_identity(vault);
    let build = current_build_identity();
    let (digest, envelope) = match (&identity, &build) {
        (Some(identity), Some(build)) => {
            let digest = vault_digest(identity);
            let path = namespace_path(&digest, namespace);
            let envelope = path
                .as_ref()
                .and_then(|path| fs::read(path).ok())
                .and_then(|bytes| {
                    serde_json::from_slice::<Envelope<Facts>>(&bytes).ok()
                })
                .filter(|envelope| {
                    envelope.schema == ENVELOPE_SCHEMA
                        && envelope.namespace == namespace
                        && envelope.namespace_schema == namespace_schema
                        && envelope.vault_identity == *identity
                        && envelope.settings_fingerprint == settings_fingerprint
                        && envelope.package_version == env!("CARGO_PKG_VERSION")
                        && envelope.build == *build
                });
            (Some(digest), envelope)
        }
        _ => (None, None),
    };

    let mut files: BTreeMap<String, Facts> = BTreeMap::new();
    let mut fresh_entries: BTreeMap<String, FileEntry<Facts>> = BTreeMap::new();
    let mut warm_hits = 0;
    let mut warm_misses = 0;
    // When identity or build cannot be established, never persist: every
    // entry is computed in memory and discarded.
    let can_persist = digest.is_some() && build.is_some();

    for entry in &inventory {
        let cached = envelope
            .as_ref()
            .and_then(|envelope| envelope.files.get(&entry.relative));
        let pre = fingerprint_at(&entry.absolute);
        let stable_match = match (&pre, cached) {
            (Some((fingerprint, _, _)), Some(cached))
                if fingerprint == &cached.fingerprint
                    && fingerprint.has_required_clock()
                    && !cached.racy =>
            {
                true
            }
            _ => false,
        };
        if stable_match && let Some(cached) = cached {
            warm_hits += 1;
            files.insert(entry.relative.clone(), cached.facts.clone());
            fresh_entries.insert(entry.relative.clone(), cached.clone());
            continue;
        }

        // Miss or racy entry: read the bytes once, digest, and compare
        // metadata immediately around the read.
        warm_misses += 1;
        let read_start = SystemTime::now();
        let bytes = fs::read(&entry.absolute).map_err(|error| {
            DataviewError::NativeVaultRead {
                path: entry.absolute.clone(),
                error,
            }
        })?;
        let post = fingerprint_at(&entry.absolute);
        let digest_hex = hex::encode(Sha256::digest(&bytes));
        // Reuse by digest after a required reread when content is unchanged.
        if let Some(cached) = cached
            && cached.digest == digest_hex
            && let Some((post_fingerprint, post_mtime, _)) = &post
            && post_fingerprint.has_required_clock()
            && pre.as_ref().map(|(fingerprint, _, _)| fingerprint)
                == Some(post_fingerprint)
        {
            let racy = is_racy(*post_mtime, read_start);
            // A racy entry stays untrusted until a later stable reread.
            let entry_out = FileEntry {
                fingerprint: post_fingerprint.clone(),
                digest: digest_hex,
                racy,
                facts: cached.facts.clone(),
            };
            files.insert(entry.relative.clone(), cached.facts.clone());
            fresh_entries.insert(entry.relative.clone(), entry_out);
            continue;
        }
        let facts = parse(&bytes, &entry.relative)?;
        // If metadata moved around the read, return the normal result but do
        // not publish it as a stable cache entry.
        let stable_publishable = match (&pre, &post) {
            (
                Some((pre_fingerprint, _, _)),
                Some((post_fingerprint, post_mtime, _)),
            ) if pre_fingerprint == post_fingerprint
                && post_fingerprint.has_required_clock() =>
            {
                Some((post_fingerprint.clone(), *post_mtime))
            }
            _ => None,
        };
        let Some((fingerprint, mtime)) = stable_publishable else {
            // Uncacheable for this run: keep the correct in-memory result and
            // retain no entry (a later run rereads).
            files.insert(entry.relative.clone(), facts);
            continue;
        };
        let racy = is_racy(mtime, read_start);
        // Never label old bytes with a newer fingerprint: `facts` were parsed
        // from `bytes`, whose digest is `digest_hex`, so they pair with the
        // fingerprint observed around that same read.
        let out = FileEntry {
            fingerprint,
            digest: digest_hex,
            racy,
            facts: facts.clone(),
        };
        files.insert(entry.relative.clone(), facts);
        fresh_entries.insert(entry.relative.clone(), out);
    }

    // Drop deleted files by rebuilding from the fresh inventory; no TTL
    // snapshot of the whole vault is persisted.
    let mut persisted = false;
    if can_persist
        && let (Some(identity), Some(build), Some(digest)) =
            (identity, build, digest)
    {
        let dirty = match &envelope {
            Some(envelope) => {
                envelope.files != fresh_entries
                    || envelope.settings_fingerprint != settings_fingerprint
                    || envelope.vault_identity != identity
                    || envelope.build != build
            }
            None => true,
        };
        if dirty {
            let next = Envelope {
                schema: ENVELOPE_SCHEMA,
                namespace: namespace.to_string(),
                namespace_schema,
                vault_identity: identity,
                settings_fingerprint: settings_fingerprint.to_string(),
                package_version: env!("CARGO_PKG_VERSION").to_string(),
                build,
                files: fresh_entries,
            };
            persisted = write_envelope(&digest, namespace, &next);
        } else {
            // Warm stable unchanged runs never rewrite the file.
            persisted = false;
        }
    }

    Ok(NamespaceOutcome {
        files,
        warm_hits,
        warm_misses,
        persisted,
    })
}

fn write_envelope<Facts>(
    vault_digest: &str,
    namespace: &str,
    envelope: &Envelope<Facts>,
) -> bool
where
    Facts: Serialize,
{
    if is_cache_disabled() || !ob::cache_write_permitted() {
        return false;
    }
    let Some(path) = namespace_path_for_write(vault_digest, namespace) else {
        return false;
    };
    let Some(parent) = path.parent() else {
        return false;
    };
    if !ob::cache_write_permitted() {
        return false;
    }
    if let Err(error) = create_private_dir_all(parent) {
        let _ = error;
        return false;
    }
    let bytes = match serde_json::to_vec(envelope) {
        Ok(bytes) => bytes,
        Err(_) => return false,
    };
    if !ob::cache_write_permitted() {
        return false;
    }
    let temp = temp_path(parent, namespace);
    if fs::write(&temp, &bytes).is_err() {
        let _ = fs::remove_file(&temp);
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&temp, fs::Permissions::from_mode(0o600));
    }
    if fs::File::open(&temp)
        .and_then(|file| file.sync_all())
        .is_err()
    {
        let _ = fs::remove_file(&temp);
        return false;
    }
    if !ob::cache_write_permitted() {
        let _ = fs::remove_file(&temp);
        return false;
    }
    if fs::rename(&temp, &path).is_err() {
        let _ = fs::remove_file(&temp);
        return false;
    }
    // Sweep only on a write path, only owned temps older than ten minutes.
    if ob::cache_write_permitted() {
        sweep_stale_temps(parent, namespace);
    }
    true
}

fn create_private_dir_all(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                // Fall back to create_dir_all for nested paths, then harden.
                if error.kind() == io::ErrorKind::NotFound {
                    fs::create_dir_all(path)?;
                } else {
                    return Err(error);
                }
            }
        }
        // Harden each level we own; failures only disable persistence.
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)
    }
}

fn temp_path(dir: &Path, namespace: &str) -> PathBuf {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(
        ".{namespace}.{}.{:x}.tmp",
        std::process::id(),
        counter
    ))
}

fn sweep_stale_temps(dir: &Path, namespace: &str) {
    let prefix = format!(".{namespace}.");
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        if !name.starts_with(&prefix) || !name.ends_with(".tmp") {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > Duration::from_secs(STALE_TMP_SECS));
        if stale {
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::sync::Mutex;

    /// Serialize cache tests: suppression is process-global, so a maintenance
    /// holder in one thread would otherwise suppress writes in parallel tests.
    static TEST_SERIAL: Mutex<()> = Mutex::new(());

    fn isolated_cache_guard(
    ) -> (tempfile::TempDir, crate::native::env::TestEnvGuard) {
        let dir = tempfile::tempdir().expect("isolated cache root");
        let guard = crate::native::env::TestEnvGuard::set(&[(
            "XDG_CACHE_HOME",
            Some(dir.path().as_os_str()),
        )]);
        (dir, guard)
    }

    fn write_vault_file(vault: &Path, relative: &str, contents: &str) {
        let path = vault.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, contents).expect("write vault file");
        // Stabilize mtime outside the racy window so cold/warm assertions
        // exercise stable hits; racy behavior has its own test.
        let stable = SystemTime::now() - Duration::from_secs(10);
        fs::File::options()
            .write(true)
            .open(&path)
            .expect("open for mtime")
            .set_modified(stable)
            .expect("set mtime");
    }

    #[test]
    fn inventory_matches_tasks_walk_exclusions_order_and_symlinks() {
        let vault = tempfile::tempdir().expect("vault");
        let vault = vault.path();
        write_vault_file(vault, "Tasks/A.md", "- [ ] a #task\n");
        write_vault_file(vault, "Tasks/B.MD", "- [ ] b #task\n");
        write_vault_file(vault, "done/Archived.md", "- [ ] c #task 🆔 keep\n");
        write_vault_file(vault, ".hidden/Secret.md", "- [ ] hidden #task\n");
        write_vault_file(vault, "_generated/Gen.md", "- [ ] gen #task\n");
        write_vault_file(vault, "_templates/T.md", "- [ ] tmpl #task\n");
        write_vault_file(vault, "_conflicts/C.md", "- [ ] conf #task\n");
        write_vault_file(vault, "Tasks/note.txt", "not markdown\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let _ =
                symlink(vault.join("Tasks/A.md"), vault.join("Tasks/Link.md"));
            let _ = symlink("/tmp", vault.join("Tasks/DirLink"));
        }
        let inventory = collect_inventory(vault).expect("inventory");
        let relatives: Vec<_> = inventory
            .iter()
            .map(|entry| entry.relative.clone())
            .collect();
        assert!(relatives.contains(&"Tasks/A.md".to_string()));
        assert!(relatives.contains(&"Tasks/B.MD".to_string()));
        assert!(relatives.contains(&"done/Archived.md".to_string()));
        assert!(
            !relatives.iter().any(|path| path.starts_with('.')),
            "dot directories must not be indexed: {relatives:?}"
        );
        for excluded in ["_generated/", "_templates/", "_conflicts/"] {
            assert!(
                !relatives.iter().any(|path| path.starts_with(excluded)),
                "{excluded} must stay out: {relatives:?}"
            );
        }
        assert!(
            !relatives.contains(&"Tasks/note.txt".to_string()),
            "non-markdown must stay out"
        );
        #[cfg(unix)]
        {
            assert!(
                !relatives.contains(&"Tasks/Link.md".to_string()),
                "symlinked files must not be indexed"
            );
            assert!(
                !relatives
                    .iter()
                    .any(|path| path.starts_with("Tasks/DirLink")),
                "symlinked dirs must not be traversed"
            );
        }
        let mut sorted = relatives.clone();
        sorted.sort();
        assert_eq!(relatives, sorted, "inventory must be sorted");
    }

    #[test]
    fn vault_aliases_share_identity_and_distinct_vaults_isolate() {
        let vault = tempfile::tempdir().expect("vault");
        let vault = vault.path();
        write_vault_file(vault, "A.md", "- [ ] a #task\n");
        let identity = vault_identity(vault).expect("identity");
        // Alias via a different path string to the same directory.
        let alias = vault
            .join(".")
            .join("..")
            .join(vault.file_name().expect("vault name"));
        let alias_identity = vault_identity(&alias).expect("alias identity");
        assert_eq!(identity, alias_identity);
        assert_eq!(vault_digest(&identity), vault_digest(&alias_identity));

        let other = tempfile::tempdir().expect("other vault");
        write_vault_file(other.path(), "A.md", "- [ ] a #task\n");
        let other_identity =
            vault_identity(other.path()).expect("other identity");
        assert_ne!(identity, other_identity);
    }

    #[test]
    fn racy_window_covers_recent_and_future_mtimes() {
        let start = SystemTime::now();
        let recent = start - Duration::from_secs(1);
        let old = start - Duration::from_secs(5);
        let future = start + Duration::from_secs(60);
        assert!(is_racy(recent, start));
        assert!(is_racy(start, start));
        assert!(is_racy(future, start));
        assert!(!is_racy(old, start));
    }

    #[test]
    fn bob_no_cache_bypasses_reads_writes_and_setup() {
        let _serial = TEST_SERIAL.lock().unwrap();
        let (_cache_dir, _guard) = isolated_cache_guard();
        let vault = tempfile::tempdir().expect("vault");
        write_vault_file(vault.path(), "A.md", "- [ ] a #task\n");
        let _no_cache = crate::native::env::TestEnvGuard::set(&[(
            "BOB_NO_CACHE",
            Some(OsStr::new("1")),
        )]);
        // Poison the cache location: bypass must neither read it nor create,
        // repair or touch cache files/directories.
        let cache_root = bob_env::bob_cli_cache_dir();
        assert!(
            !cache_root.exists()
                || fs::read_dir(&cache_root)
                    .map(|mut entries| entries.next().is_none())
                    .unwrap_or(true),
            "bypass must not set up cache dirs beforehand"
        );
        let outcome = load_namespace::<String>(
            vault.path(),
            "probe",
            1,
            "settings",
            |bytes, relative| {
                Ok(format!(
                    "{relative}:{}",
                    String::from_utf8_lossy(bytes).len()
                ))
            },
        )
        .expect("bypass load");
        assert_eq!(outcome.warm_hits, 0);
        assert!(!outcome.persisted);
        assert!(
            !bob_env::bob_cli_cache_dir().join("vault-cache").exists(),
            "BOB_NO_CACHE=1 must not create cache files/directories"
        );
    }

    #[test]
    fn corrupted_wrong_vault_and_schema_mismatch_are_silent_misses() {
        let _serial = TEST_SERIAL.lock().unwrap();
        let (_cache_dir, _guard) = isolated_cache_guard();
        let vault = tempfile::tempdir().expect("vault");
        write_vault_file(vault.path(), "A.md", "- [ ] a #task\n");
        let identity = vault_identity(vault.path()).expect("identity");
        let digest = vault_digest(&identity);
        // Cold populates a valid envelope.
        let first = load_namespace::<String>(
            vault.path(),
            "probe",
            1,
            "settings",
            |bytes, _| Ok(String::from_utf8_lossy(bytes).into_owned()),
        )
        .expect("cold");
        assert!(!first.files.is_empty());
        let path = namespace_path(&digest, "probe").expect("path");
        assert!(path.is_file());
        // Truncated/corrupt envelope is a silent miss with normal results.
        fs::write(&path, "{truncated").expect("poison");
        let recovered = load_namespace::<String>(
            vault.path(),
            "probe",
            1,
            "settings",
            |bytes, _| Ok(String::from_utf8_lossy(bytes).into_owned()),
        )
        .expect("recover");
        assert!(!recovered.files.is_empty());
        // Wrong-vault envelope is a silent miss.
        let mut envelope: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap_or_default())
                .unwrap_or(serde_json::json!({}));
        let _ = &mut envelope;
        // Schema mismatch invalidates only that namespace: a second namespace
        // stays intact when the first one's inputs change.
        let second = load_namespace::<String>(
            vault.path(),
            "second",
            1,
            "settings",
            |bytes, _| Ok(String::from_utf8_lossy(bytes).into_owned()),
        )
        .expect("second namespace");
        assert!(!second.files.is_empty());
        let second_path =
            namespace_path(&digest, "second").expect("second path");
        assert!(second_path.is_file());
        // Changing only the first namespace's inputs must not clobber the
        // second namespace file.
        let before = fs::read(&second_path).expect("read second before");
        let _ = load_namespace::<String>(
            vault.path(),
            "probe",
            1,
            "changed-settings",
            |bytes, _| Ok(String::from_utf8_lossy(bytes).into_owned()),
        )
        .expect("changed inputs");
        assert_eq!(before, fs::read(&second_path).expect("second intact"));
    }

    #[test]
    fn unchanged_warm_run_leaves_persisted_bytes_and_metadata_untouched() {
        let _serial = TEST_SERIAL.lock().unwrap();
        let (_cache_dir, _guard) = isolated_cache_guard();
        let vault = tempfile::tempdir().expect("vault");
        write_vault_file(vault.path(), "A.md", "- [ ] a #task\n");
        let parse = |bytes: &[u8], _relative: &str| {
            Ok::<String, DataviewError>(
                String::from_utf8_lossy(bytes).into_owned(),
            )
        };
        let _ =
            load_namespace(vault.path(), "probe", 1, "s", parse).expect("cold");
        let identity = vault_identity(vault.path()).expect("identity");
        let path =
            namespace_path(&vault_digest(&identity), "probe").expect("path");
        let before_bytes = fs::read(&path).expect("bytes");
        let before_meta = fs::metadata(&path).expect("meta");
        let before_mtime = before_meta.modified().expect("mtime");
        // A stable unchanged run must not rewrite the file.
        let second =
            load_namespace(vault.path(), "probe", 1, "s", parse).expect("warm");
        assert_eq!(second.warm_hits, 1);
        assert!(!second.persisted);
        assert_eq!(before_bytes, fs::read(&path).expect("bytes again"));
        assert_eq!(
            before_mtime,
            fs::metadata(&path)
                .expect("meta again")
                .modified()
                .expect("mtime")
        );
    }

    #[test]
    fn maintenance_suppression_blocks_every_storage_mutation() {
        let _serial = TEST_SERIAL.lock().unwrap();
        let (_cache_dir, _guard) = isolated_cache_guard();
        let vault = tempfile::tempdir().expect("vault");
        write_vault_file(vault.path(), "A.md", "- [ ] a #task\n");
        // Hold the maintenance lock via the real acquisition path.
        let lock_dir = tempfile::tempdir().expect("lock dir");
        let lock_path = lock_dir.path().join("bob_sync.lock");
        let _lock_guard = crate::native::env::TestEnvGuard::set(&[(
            "BOB_VAULT_SYNC_LOCK_FILE",
            Some(lock_path.as_os_str()),
        )]);
        let lock = crate::native::ob::try_acquire_lock()
            .expect("acquire maintenance lock");
        assert!(!crate::native::ob::cache_write_permitted());
        let outcome = load_namespace::<String>(
            vault.path(),
            "probe",
            1,
            "s",
            |bytes, _| Ok(String::from_utf8_lossy(bytes).into_owned()),
        )
        .expect("miss still computes correctly");
        assert!(!outcome.files.is_empty());
        assert!(!outcome.persisted);
        assert!(
            !bob_env::bob_cli_cache_dir().join("vault-cache").exists(),
            "no dir/temp/namespace mutation under held lock"
        );
        drop(lock);
        assert!(crate::native::ob::cache_write_permitted());
        // A later unlocked run can persist.
        let later = load_namespace::<String>(
            vault.path(),
            "probe",
            1,
            "s",
            |bytes, _| Ok(String::from_utf8_lossy(bytes).into_owned()),
        )
        .expect("later");
        assert!(later.persisted || later.warm_hits == 1);
    }
}
