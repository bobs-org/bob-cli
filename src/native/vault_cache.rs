//! Shared per-file facts cache for read-only vault scans.
//!
//! Callers own membership and parsing. This module owns the sorted file
//! inventory, fingerprint validation, namespace identity, and best-effort
//! persistence shared by those callers.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{env as bob_env, ob};

const ENVELOPE_SCHEMA: u32 = 1;
const RACY_WINDOW: Duration = Duration::from_secs(2);
const STALE_TEMP_AGE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug)]
pub(crate) struct CacheError {
    pub(crate) path: PathBuf,
    pub(crate) error: io::Error,
}

impl CacheError {
    pub(crate) fn new(path: impl Into<PathBuf>, error: io::Error) -> Self {
        Self {
            path: path.into(),
            error,
        }
    }
}

/// Walk a caller-selected set of regular files. The directory predicate lets
/// consumers retain their own hidden-directory and archive policies.
pub(crate) fn inventory(
    vault: &Path,
    mut descend_directory: impl FnMut(&OsStr) -> bool,
    mut include_file: impl FnMut(&Path) -> bool,
) -> Result<Vec<PathBuf>, CacheError> {
    fn walk(
        directory: &Path,
        descend_directory: &mut impl FnMut(&OsStr) -> bool,
        include_file: &mut impl FnMut(&Path) -> bool,
        paths: &mut Vec<PathBuf>,
    ) -> Result<(), CacheError> {
        let entries = fs::read_dir(directory)
            .map_err(|error| CacheError::new(directory, error))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| CacheError::new(directory, error))?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|error| CacheError::new(&path, error))?;
            if kind.is_dir() {
                if descend_directory(&entry.file_name()) {
                    walk(&path, descend_directory, include_file, paths)?;
                }
            } else if kind.is_file() && include_file(&path) {
                paths.push(path);
            }
        }
        Ok(())
    }

    let mut paths = Vec::new();
    walk(vault, &mut descend_directory, &mut include_file, &mut paths)?;
    paths.sort();
    Ok(paths)
}

/// Whether `BOB_NO_CACHE=1` asks this command to leave cache files alone.
pub(crate) fn bypassed() -> bool {
    bob_env::var("BOB_NO_CACHE").is_ok_and(|value| value == "1")
}

pub(crate) fn markdown_file(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// Load one versioned namespace over a fresh caller-selected inventory.
/// Parser failures remain source errors; every cache failure is a silent miss.
pub(crate) fn load_namespace<T>(
    vault: &Path,
    paths: &[PathBuf],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    mut parse: impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<BTreeMap<String, Vec<T>>, CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    load_namespace_at(
        vault,
        paths,
        namespace,
        namespace_schema,
        input_fingerprint,
        SystemTime::now,
        ob::try_admit_cache_write,
        &mut parse,
    )
}

/// Captured-bytes variant for writers that already hold exact input bytes.
///
/// `captured` carries the absolute path, vault-relative slash path, and the
/// exact bytes the caller's read-set validation will check. The cache never
/// re-reads file contents: a hit reuses facts whose stored content digest
/// matches these bytes, a miss parses these bytes. One stat per file gates
/// persistence (trustworthy, size-matching, non-racy); a stat miss only
/// skips persistence for that file, never its parse.
pub(crate) fn load_namespace_captured<T>(
    vault: &Path,
    captured: &[(PathBuf, String, Vec<u8>)],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    mut parse: impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<BTreeMap<String, Vec<T>>, CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    load_namespace_captured_at(
        vault,
        captured,
        namespace,
        namespace_schema,
        input_fingerprint,
        SystemTime::now,
        ob::try_admit_cache_write,
        &mut parse,
    )
}

/// When to persist a lenient scan's validated per-file facts.
#[derive(Clone, Copy)]
pub(crate) enum CacheWrite {
    Refresh,
    ReadOnly,
    /// Fill an absent or invalid envelope, then read through local edits
    /// without serializing the whole namespace on each keystroke.
    ColdOnly,
}

/// Lenient variant for scanners with partial-snapshot error policies.
///
/// Per-file open, read, and parse failures are collected as [`CacheError`]
/// values in path order instead of aborting the whole scan. Only the
/// namespace itself is still fatal. Unreadable files leave no cache entry
/// so the next load retries the read and reproduces the diagnostic.
pub(crate) fn load_namespace_lenient<T>(
    vault: &Path,
    paths: &[PathBuf],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    parse: impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<(BTreeMap<String, Vec<T>>, Vec<CacheError>), CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    load_namespace_with_policy(
        vault,
        paths,
        namespace,
        namespace_schema,
        input_fingerprint,
        CacheWrite::Refresh,
        parse,
    )
}

pub(crate) fn load_namespace_with_policy<T>(
    vault: &Path,
    paths: &[PathBuf],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    policy: CacheWrite,
    parse: impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<(BTreeMap<String, Vec<T>>, Vec<CacheError>), CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    load_namespace_lenient_at(
        vault,
        paths,
        namespace,
        namespace_schema,
        input_fingerprint,
        SystemTime::now,
        ob::try_admit_cache_write,
        policy,
        false,
        parse,
    )
}

/// Subset-retaining lenient variant for callers that only need a slice of a
/// shared namespace (for example, linked agent notes of returned open rows).
///
/// Previously cached entries outside `paths` stay in the envelope instead of
/// being evicted, and an unchanged subset never triggers a cache rewrite.
pub(crate) fn load_namespace_subset_lenient<T>(
    vault: &Path,
    paths: &[PathBuf],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    parse: impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<(BTreeMap<String, Vec<T>>, Vec<CacheError>), CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    load_namespace_lenient_at(
        vault,
        paths,
        namespace,
        namespace_schema,
        input_fingerprint,
        SystemTime::now,
        ob::try_admit_cache_write,
        CacheWrite::Refresh,
        true,
        parse,
    )
}

/// Read-only variant of [`load_namespace_subset_lenient`]: reuses warm
/// entries and never writes cache files.
pub(crate) fn load_namespace_subset_lenient_read_only<T>(
    vault: &Path,
    paths: &[PathBuf],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    parse: impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<(BTreeMap<String, Vec<T>>, Vec<CacheError>), CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    load_namespace_lenient_at::<T, ()>(
        vault,
        paths,
        namespace,
        namespace_schema,
        input_fingerprint,
        SystemTime::now,
        || None,
        CacheWrite::ReadOnly,
        true,
        parse,
    )
}

/// Load cached facts for a read-only caller. Existing entries may be used,
/// but parsing a changed or uncached file never persists a replacement.
/// Because nothing is persisted, a file without a usable cached entry is
/// read and parsed exactly as under `BOB_NO_CACHE=1`: no content digest,
/// replacement entry, or envelope serialization is computed for it.
pub(crate) fn load_namespace_lenient_read_only<T>(
    vault: &Path,
    paths: &[PathBuf],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    parse: impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<(BTreeMap<String, Vec<T>>, Vec<CacheError>), CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    load_namespace_lenient_at::<T, ()>(
        vault,
        paths,
        namespace,
        namespace_schema,
        input_fingerprint,
        SystemTime::now,
        || None,
        CacheWrite::ReadOnly,
        false,
        parse,
    )
}

#[cfg(test)]
static NAMESPACE_BODY_OPENS: std::sync::LazyLock<
    std::sync::Mutex<BTreeMap<(PathBuf, String), Vec<String>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(BTreeMap::new()));

#[cfg(test)]
fn record_body_open(vault: &Path, namespace: &str, relative: &str) {
    let key_vault =
        fs::canonicalize(vault).unwrap_or_else(|_| vault.to_path_buf());
    let mut map = NAMESPACE_BODY_OPENS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    map.entry((key_vault, namespace.to_owned()))
        .or_default()
        .push(relative.to_owned());
}

#[cfg(test)]
pub(crate) fn reset_namespace_body_opens(vault: &Path, namespace: &str) {
    let key_vault =
        fs::canonicalize(vault).unwrap_or_else(|_| vault.to_path_buf());
    let mut map = NAMESPACE_BODY_OPENS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    map.remove(&(key_vault, namespace.to_owned()));
}

#[cfg(test)]
pub(crate) fn namespace_body_opens(
    vault: &Path,
    namespace: &str,
) -> Vec<String> {
    let key_vault =
        fs::canonicalize(vault).unwrap_or_else(|_| vault.to_path_buf());
    let map = NAMESPACE_BODY_OPENS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    map.get(&(key_vault, namespace.to_owned()))
        .cloned()
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
fn load_namespace_lenient_at<T, Admission>(
    vault: &Path,
    paths: &[PathBuf],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    mut clock: impl FnMut() -> SystemTime,
    mut admit_cache_write: impl FnMut() -> Option<Admission>,
    policy: CacheWrite,
    retain_unrequested: bool,
    mut parse: impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<(BTreeMap<String, Vec<T>>, Vec<CacheError>), CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    if namespace.is_empty()
        || !namespace
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return Err(CacheError::new(
            vault,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid cache namespace",
            ),
        ));
    }

    if bypassed() {
        return Ok(parse_inventory_lenient(
            vault, paths, namespace, &mut parse,
        ));
    }

    let canonical_vault = fs::canonicalize(vault).ok();
    let build = BuildIdentity::current();
    let (Some(canonical_vault), Some(build)) = (canonical_vault, build) else {
        return Ok(parse_inventory_lenient(
            vault, paths, namespace, &mut parse,
        ));
    };
    let vault_identity = canonical_vault.to_string_lossy().into_owned();
    let input_sha256 = digest(input_fingerprint);
    let vault_key = digest(vault_identity.as_bytes());
    let cache_root = bob_env::bob_cli_cache_dir()
        .join("vault-cache")
        .join(vault_key);
    let cache_path = cache_root.join(format!("{namespace}.json"));

    let old_envelope = load_valid_envelope(
        &cache_path,
        namespace,
        namespace_schema,
        &vault_identity,
        &input_sha256,
        &build,
    );
    let read_only = match policy {
        CacheWrite::Refresh => false,
        CacheWrite::ReadOnly => true,
        CacheWrite::ColdOnly => old_envelope.is_some(),
    };
    let mut session = EnvelopeSession::new(old_envelope);
    let mut output = BTreeMap::new();
    let mut errors = Vec::new();
    for path in paths {
        let relative_path = match path.strip_prefix(vault) {
            Ok(relative) => relative,
            Err(error) => {
                errors.push(CacheError::new(
                    path,
                    io::Error::new(io::ErrorKind::InvalidInput, error),
                ));
                continue;
            }
        };
        let relative = relative_path.to_string_lossy().replace('\\', "/");
        if read_only {
            let cached = session.peek(&relative);
            if cached.is_none() {
                // Nothing can be reused or persisted: parse exactly as bypass.
                #[cfg(test)]
                record_body_open(vault, namespace, &relative);
                match fs::read(path) {
                    Ok(contents) => match parse(path, &relative, &contents) {
                        Ok(facts) => {
                            output.insert(relative, facts);
                        }
                        Err(error) => errors.push(error),
                    },
                    Err(error) => errors.push(CacheError::new(path, error)),
                }
                continue;
            }
            let before = Fingerprint::from_path(path);
            if let (Some(fingerprint), Some(cached)) = (before.as_ref(), cached)
                && fingerprint.is_trustworthy()
                && !cached.racy
                && &cached.fingerprint == fingerprint
            {
                output.insert(relative, cached.facts.clone());
                continue;
            }

            #[cfg(test)]
            record_body_open(vault, namespace, &relative);
            let contents = match fs::read(path) {
                Ok(contents) => contents,
                Err(error) => {
                    errors.push(CacheError::new(path, error));
                    continue;
                }
            };
            let content_sha256 = digest(&contents);
            let facts = if let Some(cached) = cached
                && cached.content_sha256 == content_sha256
            {
                cached.facts.clone()
            } else {
                match parse(path, &relative, &contents) {
                    Ok(facts) => facts,
                    Err(error) => {
                        errors.push(error);
                        continue;
                    }
                }
            };
            output.insert(relative, facts);
            continue;
        }

        let cached = session.take(&relative);
        let before = Fingerprint::from_path(path);
        if is_stat_hit(before.as_ref(), cached.as_ref()) {
            let cached = cached.expect("stat hit");
            output.insert(relative.clone(), session.reuse(relative, cached));
            continue;
        }

        let read_started = clock();
        #[cfg(test)]
        record_body_open(vault, namespace, &relative);
        let contents = (|| -> Result<Vec<u8>, CacheError> {
            let mut file = File::open(path)
                .map_err(|error| CacheError::new(path, error))?;
            let mut contents = Vec::new();
            file.read_to_end(&mut contents)
                .map_err(|error| CacheError::new(path, error))?;
            Ok(contents)
        })();
        let contents = match contents {
            Ok(contents) => contents,
            Err(error) => {
                errors.push(error);
                continue;
            }
        };
        let content_sha256 = digest(&contents);

        let facts = if let Some(cached) = cached.as_ref()
            && cached.content_sha256 == content_sha256
        {
            cached.facts.clone()
        } else {
            match parse(path, &relative, &contents) {
                Ok(facts) => facts,
                Err(error) => {
                    errors.push(error);
                    continue;
                }
            }
        };
        let after = Fingerprint::from_path(path);
        output.insert(relative.clone(), facts.clone());

        if let (Some(before), Some(after)) = (before, after)
            && before.is_trustworthy()
            && after.is_trustworthy()
            && before == after
        {
            let racy = is_racy(after.mtime_ns, read_started);
            session.store_reread(
                relative,
                cached.as_ref(),
                CacheEntry {
                    fingerprint: after,
                    content_sha256,
                    racy,
                    facts,
                },
            );
        } else if cached.is_some() {
            session.dropped_cached_entry();
        }
    }

    if read_only {
        return Ok((output, errors));
    }

    persist_session_with_policy(
        session,
        namespace,
        namespace_schema,
        vault_identity,
        input_sha256,
        build,
        &cache_root,
        &cache_path,
        retain_unrequested,
        &mut admit_cache_write,
    );
    Ok((output, errors))
}

fn load_namespace_captured_at<T, Admission>(
    vault: &Path,
    captured: &[(PathBuf, String, Vec<u8>)],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    mut clock: impl FnMut() -> SystemTime,
    mut admit_cache_write: impl FnMut() -> Option<Admission>,
    parse: &mut impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<BTreeMap<String, Vec<T>>, CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    if namespace.is_empty()
        || !namespace
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return Err(CacheError::new(
            vault,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid cache namespace",
            ),
        ));
    }

    if bypassed() {
        let mut output = BTreeMap::new();
        for (path, relative, bytes) in captured {
            let facts = parse(path, relative, bytes)?;
            output.insert(relative.clone(), facts);
        }
        return Ok(output);
    }

    let canonical_vault = fs::canonicalize(vault).ok();
    let build = BuildIdentity::current();
    let (Some(canonical_vault), Some(build)) = (canonical_vault, build) else {
        let mut output = BTreeMap::new();
        for (path, relative, bytes) in captured {
            let facts = parse(path, relative, bytes)?;
            output.insert(relative.clone(), facts);
        }
        return Ok(output);
    };
    let vault_identity = canonical_vault.to_string_lossy().into_owned();
    let input_sha256 = digest(input_fingerprint);
    let vault_key = digest(vault_identity.as_bytes());
    let cache_root = bob_env::bob_cli_cache_dir()
        .join("vault-cache")
        .join(vault_key);
    let cache_path = cache_root.join(format!("{namespace}.json"));

    let old_envelope = load_valid_envelope(
        &cache_path,
        namespace,
        namespace_schema,
        &vault_identity,
        &input_sha256,
        &build,
    );
    let mut session = EnvelopeSession::new(old_envelope);
    let mut output = BTreeMap::new();
    for (path, relative, bytes) in captured {
        let content_sha256 = digest(bytes);
        let cached = session.take(relative);

        let persistable = Fingerprint::from_path(path).filter(|fingerprint| {
            fingerprint.is_trustworthy()
                && fingerprint.size == Some(bytes.len() as u64)
                && !is_racy(fingerprint.mtime_ns, clock())
        });

        // Persistence is gated by a current stat, never by a second read.
        // A file that changed after capture keeps this run's parsed facts
        // but leaves no entry: the size check rejects most post-capture
        // mutations, and any same-size slip heals on the next run when the
        // new captured digest misses.
        match (cached, persistable) {
            (Some(cached), Some(fingerprint))
                if cached.content_sha256 == content_sha256 =>
            {
                output.insert(relative.clone(), cached.facts.clone());
                if cached.fingerprint == fingerprint && !cached.racy {
                    session.keep(relative.clone(), cached);
                } else {
                    session.changed = true;
                    session.entries.insert(
                        relative.clone(),
                        CacheEntry {
                            fingerprint,
                            content_sha256,
                            racy: false,
                            facts: cached.facts,
                        },
                    );
                }
            }
            (cached, Some(fingerprint)) => {
                let facts = parse(path, relative, bytes)?;
                output.insert(relative.clone(), facts.clone());
                session.store_reread(
                    relative.clone(),
                    cached.as_ref(),
                    CacheEntry {
                        fingerprint,
                        content_sha256,
                        racy: false,
                        facts,
                    },
                );
            }
            (cached, None) => {
                let facts = if let Some(cached) = cached.as_ref()
                    && cached.content_sha256 == content_sha256
                {
                    cached.facts.clone()
                } else {
                    parse(path, relative, bytes)?
                };
                output.insert(relative.clone(), facts);
                if cached.is_some() {
                    session.dropped_cached_entry();
                }
            }
        }
    }

    persist_session(
        session,
        namespace,
        namespace_schema,
        vault_identity,
        input_sha256,
        build,
        &cache_root,
        &cache_path,
        &mut admit_cache_write,
    );
    Ok(output)
}

fn load_namespace_at<T, Admission>(
    vault: &Path,
    paths: &[PathBuf],
    namespace: &str,
    namespace_schema: u32,
    input_fingerprint: &[u8],
    mut clock: impl FnMut() -> SystemTime,
    mut admit_cache_write: impl FnMut() -> Option<Admission>,
    parse: &mut impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<BTreeMap<String, Vec<T>>, CacheError>
where
    T: Serialize + DeserializeOwned + Clone,
{
    if namespace.is_empty()
        || !namespace
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return Err(CacheError::new(
            vault,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid cache namespace",
            ),
        ));
    }

    if bypassed() {
        return parse_inventory(vault, paths, parse);
    }

    let canonical_vault = fs::canonicalize(vault).ok();
    let build = BuildIdentity::current();
    let (Some(canonical_vault), Some(build)) = (canonical_vault, build) else {
        return parse_inventory(vault, paths, parse);
    };
    let vault_identity = canonical_vault.to_string_lossy().into_owned();
    let input_sha256 = digest(input_fingerprint);
    let vault_key = digest(vault_identity.as_bytes());
    let cache_root = bob_env::bob_cli_cache_dir()
        .join("vault-cache")
        .join(vault_key);
    let cache_path = cache_root.join(format!("{namespace}.json"));

    let old_envelope = load_valid_envelope(
        &cache_path,
        namespace,
        namespace_schema,
        &vault_identity,
        &input_sha256,
        &build,
    );
    let mut session = EnvelopeSession::new(old_envelope);
    let mut output = BTreeMap::new();
    for path in paths {
        let relative_path = path.strip_prefix(vault).map_err(|error| {
            CacheError::new(
                path,
                io::Error::new(io::ErrorKind::InvalidInput, error),
            )
        })?;
        let relative = relative_path.to_string_lossy().replace('\\', "/");
        let before = Fingerprint::from_path(path);
        let cached = session.take(&relative);

        if is_stat_hit(before.as_ref(), cached.as_ref()) {
            let cached = cached.expect("stat hit");
            output.insert(relative.clone(), session.reuse(relative, cached));
            continue;
        }

        let read_started = clock();
        let mut file =
            File::open(path).map_err(|error| CacheError::new(path, error))?;
        let mut contents = Vec::new();
        file.read_to_end(&mut contents)
            .map_err(|error| CacheError::new(path, error))?;
        let content_sha256 = digest(&contents);
        let after = Fingerprint::from_path(path);

        let facts = if let Some(cached) = cached.as_ref()
            && cached.content_sha256 == content_sha256
        {
            cached.facts.clone()
        } else {
            parse(path, &relative, &contents)?
        };
        output.insert(relative.clone(), facts.clone());

        if let (Some(before), Some(after)) = (before, after)
            && before.is_trustworthy()
            && after.is_trustworthy()
            && before == after
        {
            let racy = is_racy(after.mtime_ns, read_started);
            session.store_reread(
                relative,
                cached.as_ref(),
                CacheEntry {
                    fingerprint: after,
                    content_sha256,
                    racy,
                    facts,
                },
            );
        } else if cached.is_some() {
            session.dropped_cached_entry();
        }
    }

    persist_session(
        session,
        namespace,
        namespace_schema,
        vault_identity,
        input_sha256,
        build,
        &cache_root,
        &cache_path,
        &mut admit_cache_write,
    );
    Ok(output)
}

fn parse_inventory<T>(
    vault: &Path,
    paths: &[PathBuf],
    parse: &mut impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> Result<BTreeMap<String, Vec<T>>, CacheError> {
    let mut output = BTreeMap::new();
    for path in paths {
        let relative_path = path.strip_prefix(vault).map_err(|error| {
            CacheError::new(
                path,
                io::Error::new(io::ErrorKind::InvalidInput, error),
            )
        })?;
        let relative = relative_path.to_string_lossy().replace('\\', "/");
        let contents =
            fs::read(path).map_err(|error| CacheError::new(path, error))?;
        let facts = parse(path, &relative, &contents)?;
        output.insert(relative, facts);
    }
    Ok(output)
}

fn parse_inventory_lenient<T>(
    vault: &Path,
    paths: &[PathBuf],
    namespace: &str,
    parse: &mut impl FnMut(&Path, &str, &[u8]) -> Result<Vec<T>, CacheError>,
) -> (BTreeMap<String, Vec<T>>, Vec<CacheError>) {
    let mut output = BTreeMap::new();
    let mut errors = Vec::new();
    for path in paths {
        let relative_path = match path.strip_prefix(vault) {
            Ok(relative) => relative,
            Err(error) => {
                errors.push(CacheError::new(
                    path,
                    io::Error::new(io::ErrorKind::InvalidInput, error),
                ));
                continue;
            }
        };
        let relative = relative_path.to_string_lossy().replace('\\', "/");
        #[cfg(test)]
        record_body_open(vault, namespace, &relative);
        let _ = namespace;
        let contents = match fs::read(path) {
            Ok(contents) => contents,
            Err(error) => {
                errors.push(CacheError::new(path, error));
                continue;
            }
        };
        match parse(path, &relative, &contents) {
            Ok(facts) => {
                output.insert(relative, facts);
            }
            Err(error) => errors.push(error),
        }
    }
    (output, errors)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Envelope<T> {
    schema: u32,
    namespace: String,
    namespace_schema: u32,
    vault_identity: String,
    input_sha256: String,
    package_version: String,
    build: BuildIdentity,
    files: BTreeMap<String, CacheEntry<T>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct CacheEntry<T> {
    fingerprint: Fingerprint,
    content_sha256: String,
    racy: bool,
    facts: T,
}

impl<T> CacheEntry<T> {
    fn same_identity(&self, other: &Self) -> bool {
        self.fingerprint == other.fingerprint
            && self.content_sha256 == other.content_sha256
            && self.racy == other.racy
    }
}

/// Tracks whether a rebuilt envelope differs from a valid previous one
/// without serializing the facts. A pure stat hit moves the cached entry
/// so facts are cloned once, into the caller's output.
struct EnvelopeSession<T> {
    leftover: BTreeMap<String, CacheEntry<Vec<T>>>,
    entries: BTreeMap<String, CacheEntry<Vec<T>>>,
    changed: bool,
}

impl<T> EnvelopeSession<T> {
    fn new(old: Option<Envelope<Vec<T>>>) -> Self {
        match old {
            Some(envelope) => Self {
                leftover: envelope.files,
                entries: BTreeMap::new(),
                changed: false,
            },
            None => Self {
                leftover: BTreeMap::new(),
                entries: BTreeMap::new(),
                changed: true,
            },
        }
    }

    fn peek(&self, relative: &str) -> Option<&CacheEntry<Vec<T>>> {
        self.leftover.get(relative)
    }

    fn take(&mut self, relative: &str) -> Option<CacheEntry<Vec<T>>> {
        self.leftover.remove(relative)
    }

    fn reuse(&mut self, relative: String, cached: CacheEntry<Vec<T>>) -> Vec<T>
    where
        T: Clone,
    {
        let facts = cached.facts.clone();
        self.entries.insert(relative, cached);
        facts
    }

    fn keep(&mut self, relative: String, cached: CacheEntry<Vec<T>>) {
        self.entries.insert(relative, cached);
    }

    fn store_reread(
        &mut self,
        relative: String,
        previous: Option<&CacheEntry<Vec<T>>>,
        entry: CacheEntry<Vec<T>>,
    ) {
        let unchanged = previous.is_some_and(|old| old.same_identity(&entry));
        if !unchanged {
            self.changed = true;
        }
        self.entries.insert(relative, entry);
    }

    fn dropped_cached_entry(&mut self) {
        self.changed = true;
    }

    fn needs_persist(&self) -> bool {
        self.changed || !self.leftover.is_empty()
    }
}

fn is_stat_hit<T>(
    fingerprint: Option<&Fingerprint>,
    cached: Option<&CacheEntry<T>>,
) -> bool {
    matches!(
        (fingerprint, cached),
        (Some(fingerprint), Some(cached))
            if fingerprint.is_trustworthy()
                && !cached.racy
                && &cached.fingerprint == fingerprint
    )
}

fn load_valid_envelope<T: DeserializeOwned>(
    cache_path: &Path,
    namespace: &str,
    namespace_schema: u32,
    vault_identity: &str,
    input_sha256: &str,
    build: &BuildIdentity,
) -> Option<Envelope<Vec<T>>> {
    let bytes = fs::read(cache_path).ok()?;
    let envelope = serde_json::from_slice::<Envelope<Vec<T>>>(&bytes).ok()?;
    (envelope.schema == ENVELOPE_SCHEMA
        && envelope.namespace == namespace
        && envelope.namespace_schema == namespace_schema
        && envelope.vault_identity == vault_identity
        && envelope.input_sha256 == input_sha256
        && envelope.package_version == env!("CARGO_PKG_VERSION")
        && envelope.build == *build)
        .then_some(envelope)
}

#[allow(clippy::too_many_arguments)]
fn persist_session<T, Admission>(
    session: EnvelopeSession<T>,
    namespace: &str,
    namespace_schema: u32,
    vault_identity: String,
    input_sha256: String,
    build: BuildIdentity,
    cache_root: &Path,
    cache_path: &Path,
    admit_cache_write: &mut impl FnMut() -> Option<Admission>,
) where
    T: Serialize,
{
    persist_session_with_policy(
        session,
        namespace,
        namespace_schema,
        vault_identity,
        input_sha256,
        build,
        cache_root,
        cache_path,
        false,
        admit_cache_write,
    );
}

#[allow(clippy::too_many_arguments)]
fn persist_session_with_policy<T, Admission>(
    session: EnvelopeSession<T>,
    namespace: &str,
    namespace_schema: u32,
    vault_identity: String,
    input_sha256: String,
    build: BuildIdentity,
    cache_root: &Path,
    cache_path: &Path,
    retain_unrequested: bool,
    admit_cache_write: &mut impl FnMut() -> Option<Admission>,
) where
    T: Serialize,
{
    let needs_persist = if retain_unrequested {
        session.changed
    } else {
        session.needs_persist()
    };
    if !needs_persist {
        return;
    }
    let mut files = session.entries;
    if retain_unrequested {
        for (path, entry) in session.leftover {
            files.entry(path).or_insert(entry);
        }
    }
    let envelope = Envelope {
        schema: ENVELOPE_SCHEMA,
        namespace: namespace.to_string(),
        namespace_schema,
        vault_identity,
        input_sha256,
        package_version: env!("CARGO_PKG_VERSION").to_string(),
        build,
        files,
    };
    let Ok(bytes) = serialize_envelope(&envelope) else {
        return;
    };
    if let Some(admission) = admit_cache_write() {
        let _admission = admission;
        persist(cache_root, cache_path, namespace, &bytes);
    }
}

fn serialize_envelope<T: Serialize>(
    envelope: &Envelope<T>,
) -> serde_json::Result<Vec<u8>> {
    #[cfg(test)]
    SERIALIZE_COUNT.with(|count| count.set(count.get() + 1));
    serde_json::to_vec(envelope)
}

#[cfg(test)]
thread_local! {
    static SERIALIZE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn reset_serialize_count() {
    SERIALIZE_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
fn serialize_count() -> usize {
    SERIALIZE_COUNT.with(std::cell::Cell::get)
}

/// The running executable, so another build never reuses stored results.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct BuildIdentity {
    executable: String,
    fingerprint: Fingerprint,
}

impl BuildIdentity {
    pub(crate) fn current() -> Option<Self> {
        let executable =
            fs::canonicalize(std::env::current_exe().ok()?).ok()?;
        let fingerprint = Fingerprint::from_path(&executable)?;
        fingerprint.is_trustworthy().then(|| Self {
            executable: executable.to_string_lossy().into_owned(),
            fingerprint,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Fingerprint {
    size: Option<u64>,
    mtime_ns: Option<i128>,
    #[serde(default)]
    device: Option<u64>,
    #[serde(default)]
    inode: Option<u64>,
    #[serde(default)]
    ctime_ns: Option<i128>,
}

impl Fingerprint {
    fn from_path(path: &Path) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        let modified = metadata.modified().ok()?;
        let mtime_ns = system_time_ns(modified);
        #[cfg(unix)]
        let (device, inode, ctime_ns) = {
            use std::os::unix::fs::MetadataExt;
            (
                Some(metadata.dev()),
                Some(metadata.ino()),
                Some(
                    i128::from(metadata.ctime()) * 1_000_000_000
                        + i128::from(metadata.ctime_nsec()),
                ),
            )
        };
        #[cfg(not(unix))]
        let (device, inode, ctime_ns) = (None, None, None);
        Some(Self {
            size: Some(metadata.len()),
            mtime_ns,
            device,
            inode,
            ctime_ns,
        })
    }

    fn is_trustworthy(&self) -> bool {
        if self.size.is_none() || self.mtime_ns.is_none() {
            return false;
        }
        #[cfg(unix)]
        if self.device.is_none()
            || self.inode.is_none()
            || self.ctime_ns.is_none()
        {
            return false;
        }
        true
    }
}

fn is_racy(mtime_ns: Option<i128>, read_started: SystemTime) -> bool {
    let Some(mtime_ns) = mtime_ns else {
        return true;
    };
    let Some(read_started_ns) = system_time_ns(read_started) else {
        return true;
    };
    let window_ns = i128::try_from(RACY_WINDOW.as_nanos()).unwrap_or(i128::MAX);
    mtime_ns >= read_started_ns.saturating_sub(window_ns)
}

fn system_time_ns(value: SystemTime) -> Option<i128> {
    match value.duration_since(UNIX_EPOCH) {
        Ok(duration) => Some(
            i128::from(duration.as_secs()) * 1_000_000_000
                + i128::from(duration.subsec_nanos()),
        ),
        Err(error) => {
            let duration = error.duration();
            Some(
                -(i128::from(duration.as_secs()) * 1_000_000_000
                    + i128::from(duration.subsec_nanos())),
            )
        }
    }
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn persist(
    cache_root: &Path,
    cache_path: &Path,
    namespace: &str,
    bytes: &[u8],
) {
    if bob_env::ensure_bob_cli_cache_dir().is_err() {
        return;
    }
    if fs::create_dir_all(cache_root).is_err() {
        return;
    }
    set_private_directory_permissions(cache_root);
    if let Some(parent) = cache_root.parent() {
        set_private_directory_permissions(parent);
        if let Some(app_cache_dir) = parent.parent() {
            set_private_directory_permissions(app_cache_dir);
        }
    }
    replace_private_file(cache_root, cache_path, namespace, bytes);
}

/// Atomically replace one private cache file in an existing directory.
/// Failures leave the previous file in place. `name` labels the temporary
/// files, whose abandoned copies are swept first.
pub(crate) fn replace_private_file(
    directory: &Path,
    path: &Path,
    name: &str,
    bytes: &[u8],
) {
    sweep_stale_temps(directory, name);

    for attempt in 0..8_u8 {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let temp_path = directory.join(format!(
            ".{name}.tmp-{}-{unique}-{attempt}",
            std::process::id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        set_private_file_mode(&mut options);
        let Ok(mut file) = options.open(&temp_path) else {
            continue;
        };
        if file.write_all(bytes).is_err() || file.flush().is_err() {
            let _ = fs::remove_file(&temp_path);
            return;
        }
        set_private_file_permissions(&file);
        drop(file);
        if fs::rename(&temp_path, path).is_ok() {
            return;
        }
        let _ = fs::remove_file(&temp_path);
        return;
    }
}

fn sweep_stale_temps(cache_root: &Path, namespace: &str) {
    let prefix = format!(".{namespace}.tmp-");
    let now = SystemTime::now();
    let Ok(entries) = fs::read_dir(cache_root) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= STALE_TEMP_AGE);
        if stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(unix)]
pub(crate) fn set_private_directory_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
pub(crate) fn set_private_directory_permissions(_path: &Path) {}

#[cfg(unix)]
fn set_private_file_mode(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn set_private_file_mode(_options: &mut OpenOptions) {}

#[cfg(unix)]
fn set_private_file_permissions(file: &File) {
    use std::os::unix::fs::PermissionsExt;
    let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn set_private_file_permissions(_file: &File) {}

#[cfg(test)]
mod tests {
    use std::{
        ffi::OsStr,
        fs,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc, Mutex, MutexGuard,
        },
        time::{Duration, Instant},
    };

    use super::*;
    use crate::native::{env::TestEnvGuard, ob};

    fn serial_cache_test() -> MutexGuard<'static, ()> {
        static TEST_LOCK: Mutex<()> = Mutex::new(());
        let guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reset_serialize_count();
        guard
    }

    fn scoped_cache_env(cache_home: &Path) -> TestEnvGuard {
        TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
            ("BOB_NO_CACHE", None),
        ])
    }

    fn markdown_paths(vault: &Path) -> Vec<PathBuf> {
        inventory(
            vault,
            |name| {
                !name.to_string_lossy().starts_with('.')
                    && !crate::native::is_always_excluded_note_directory_name(
                        name,
                    )
            },
            markdown_file,
        )
        .unwrap()
    }

    fn load_strings(
        vault: &Path,
        paths: &[PathBuf],
        parser_calls: Arc<AtomicUsize>,
        clock: SystemTime,
    ) -> BTreeMap<String, Vec<String>> {
        load_strings_with(
            vault,
            paths,
            parser_calls,
            clock,
            "test",
            1,
            b"settings",
        )
    }

    fn load_strings_with(
        vault: &Path,
        paths: &[PathBuf],
        parser_calls: Arc<AtomicUsize>,
        clock: SystemTime,
        namespace: &str,
        schema: u32,
        input: &[u8],
    ) -> BTreeMap<String, Vec<String>> {
        load_strings_using_admission(
            vault,
            paths,
            parser_calls,
            clock,
            namespace,
            schema,
            input,
            || Some(()),
        )
    }

    fn load_strings_with_real_admission(
        vault: &Path,
        paths: &[PathBuf],
        parser_calls: Arc<AtomicUsize>,
        clock: SystemTime,
    ) -> BTreeMap<String, Vec<String>> {
        load_strings_using_admission(
            vault,
            paths,
            parser_calls,
            clock,
            "test",
            1,
            b"settings",
            ob::try_admit_cache_write,
        )
    }

    fn load_strings_using_admission<Admission>(
        vault: &Path,
        paths: &[PathBuf],
        parser_calls: Arc<AtomicUsize>,
        clock: SystemTime,
        namespace: &str,
        schema: u32,
        input: &[u8],
        admit_cache_write: impl FnMut() -> Option<Admission>,
    ) -> BTreeMap<String, Vec<String>> {
        load_namespace_at(
            vault,
            paths,
            namespace,
            schema,
            input,
            || clock,
            admit_cache_write,
            &mut |path, _, bytes| {
                parser_calls.fetch_add(1, Ordering::SeqCst);
                let text = std::str::from_utf8(bytes).map_err(|error| {
                    CacheError::new(
                        path,
                        io::Error::new(io::ErrorKind::InvalidData, error),
                    )
                })?;
                Ok(vec![text.to_string()])
            },
        )
        .unwrap()
    }

    #[test]
    fn inventory_is_sorted_and_keeps_caller_membership_policy() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        fs::create_dir_all(vault.join("B")).unwrap();
        fs::create_dir_all(vault.join(".hidden")).unwrap();
        fs::create_dir_all(vault.join("_conflicts")).unwrap();
        fs::write(vault.join("B/z.MD"), "z").unwrap();
        fs::write(vault.join("a.md"), "a").unwrap();
        fs::write(vault.join(".hidden/n.md"), "hidden").unwrap();
        fs::write(vault.join("_conflicts/n.md"), "conflict").unwrap();

        let paths = markdown_paths(&vault);
        let relative = paths
            .iter()
            .map(|path| path.strip_prefix(&vault).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(relative, [Path::new("B/z.MD"), Path::new("a.md")]);

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                vault.join("a.md"),
                vault.join("link.md"),
            )
            .unwrap();
            assert_eq!(markdown_paths(&vault).len(), 2);
        }
    }

    #[test]
    fn warm_hit_avoids_parser_and_does_not_rewrite_cache() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("Note.md"), "stable input").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let paths = markdown_paths(&vault);
        let calls = Arc::new(AtomicUsize::new(0));
        let safe_time = SystemTime::now() + Duration::from_secs(5);

        let first = load_strings(&vault, &paths, calls.clone(), safe_time);
        assert_eq!(first["Note.md"], ["stable input"]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(serialize_count(), 1, "cold load serializes the envelope");
        let cache_path = cache_file(&cache_home, &vault, "test");
        let before_bytes = fs::read(&cache_path).unwrap();
        let before_metadata = fs::metadata(&cache_path).unwrap();

        let second = load_strings(&vault, &paths, calls.clone(), safe_time);
        assert_eq!(second, first);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            serialize_count(),
            1,
            "unchanged warm load skips envelope serialization"
        );
        assert_eq!(fs::read(&cache_path).unwrap(), before_bytes);
        assert_eq!(
            fs::metadata(&cache_path).unwrap().modified().unwrap(),
            before_metadata.modified().unwrap()
        );
    }

    #[test]
    fn deleting_a_cached_file_rewrites_the_envelope_without_it() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("Keep.md"), "keep").unwrap();
        fs::write(vault.join("Drop.md"), "drop").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let safe_time = SystemTime::now() + Duration::from_secs(5);
        let calls = Arc::new(AtomicUsize::new(0));

        let first = load_strings(
            &vault,
            &markdown_paths(&vault),
            calls.clone(),
            safe_time,
        );
        assert_eq!(first.len(), 2);
        assert_eq!(serialize_count(), 1);
        let cache_path = cache_file(&cache_home, &vault, "test");
        let envelope: serde_json::Value =
            serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
        assert!(envelope["files"].get("Drop.md").is_some());

        fs::remove_file(vault.join("Drop.md")).unwrap();
        let second = load_strings(
            &vault,
            &markdown_paths(&vault),
            calls.clone(),
            safe_time,
        );
        assert_eq!(second.len(), 1);
        assert!(second.contains_key("Keep.md"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            serialize_count(),
            2,
            "a deleted file must rewrite the envelope"
        );
        let envelope: serde_json::Value =
            serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
        assert!(envelope["files"].get("Drop.md").is_none());
        assert!(envelope["files"].get("Keep.md").is_some());
    }

    #[test]
    fn captured_bytes_hit_without_rereading_disk() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("Note.md"), "stable input").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let calls = Arc::new(AtomicUsize::new(0));
        let safe_time = SystemTime::now() + Duration::from_secs(5);
        let captured = |bytes: &[u8]| {
            vec![(vault.join("Note.md"), "Note.md".to_string(), bytes.to_vec())]
        };
        let load = |captured: &[(PathBuf, String, Vec<u8>)]| {
            load_namespace_captured_at(
                &vault,
                captured,
                "captured-test",
                1,
                b"settings",
                || safe_time,
                || Some(()),
                &mut |path, _, bytes| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    let text = std::str::from_utf8(bytes).map_err(|error| {
                        CacheError::new(
                            path,
                            io::Error::new(io::ErrorKind::InvalidData, error),
                        )
                    })?;
                    Ok(vec![text.to_string()])
                },
            )
            .unwrap()
        };

        let first = load(&captured(b"stable input"));
        assert_eq!(first["Note.md"], ["stable input"]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Mutate the file on disk without changing the captured bytes:
        // the digest hit must reuse facts without a second content read.
        fs::write(vault.join("Note.md"), "changed on disk").unwrap();
        let second = load(&captured(b"stable input"));
        assert_eq!(second, first);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // New captured bytes miss by digest and reparse exactly those bytes.
        let third = load(&captured(b"changed on disk"));
        assert_eq!(third["Note.md"], ["changed on disk"]);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn captured_refused_admission_keeps_results_without_persisting() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("Note.md"), "source").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let captured = vec![(
            vault.join("Note.md"),
            "Note.md".to_string(),
            b"source".to_vec(),
        )];
        let output = load_namespace_captured_at(
            &vault,
            &captured,
            "captured-lock-test",
            1,
            b"settings",
            SystemTime::now,
            || None::<()>,
            &mut |path, _, bytes| {
                let text = std::str::from_utf8(bytes).map_err(|error| {
                    CacheError::new(
                        path,
                        io::Error::new(io::ErrorKind::InvalidData, error),
                    )
                })?;
                Ok(vec![text.to_string()])
            },
        )
        .unwrap();
        assert_eq!(output["Note.md"], ["source"]);
        assert!(
            !cache_home.join("bob-cli/vault-cache").exists(),
            "refused admission must skip persistence"
        );
    }

    #[test]
    fn racy_entries_are_reread_until_a_stable_reread() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("Note.md"), "new file").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let paths = markdown_paths(&vault);
        let calls = Arc::new(AtomicUsize::new(0));
        let early = SystemTime::now();

        load_strings(&vault, &paths, calls.clone(), early);
        let cache_path = cache_file(&cache_home, &vault, "test");
        let envelope: serde_json::Value =
            serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
        assert_eq!(envelope["files"]["Note.md"]["racy"], true);
        assert_eq!(serialize_count(), 1);

        let stable = SystemTime::now() + Duration::from_secs(5);
        load_strings(&vault, &paths, calls.clone(), stable);
        let envelope: serde_json::Value =
            serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
        assert_eq!(envelope["files"]["Note.md"]["racy"], false);
        assert_eq!(
            serialize_count(),
            2,
            "a racy-to-stable flip must persist the new entry"
        );
        let calls_after_reread = calls.load(Ordering::SeqCst);
        load_strings(&vault, &paths, calls.clone(), stable);
        assert_eq!(calls.load(Ordering::SeqCst), calls_after_reread);
        assert_eq!(serialize_count(), 2);
    }

    #[test]
    fn input_schema_file_and_vault_changes_invalidate_the_right_facts() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let cache_home = temp.path().join("cache");
        let vault = temp.path().join("vault");
        let other_vault = temp.path().join("other-vault");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&other_vault).unwrap();
        let note = vault.join("Note.md");
        let other_note = other_vault.join("Note.md");
        fs::write(&note, "one").unwrap();
        fs::write(&other_note, "two").unwrap();
        let original_mtime = fs::metadata(&note).unwrap().modified().unwrap();
        let safe_time = SystemTime::now() + Duration::from_secs(5);
        let _env = scoped_cache_env(&cache_home);
        let paths = markdown_paths(&vault);
        let other_paths = markdown_paths(&other_vault);
        let calls = Arc::new(AtomicUsize::new(0));

        load_strings(&vault, &paths, calls.clone(), safe_time);
        let first_cache = cache_file(&cache_home, &vault, "test");
        load_strings(&other_vault, &other_paths, calls.clone(), safe_time);
        let other_cache = cache_file(&cache_home, &other_vault, "test");
        assert_ne!(first_cache, other_cache);

        load_strings_with(
            &vault,
            &paths,
            calls.clone(),
            safe_time,
            "test",
            1,
            b"different settings",
        );
        load_strings_with(
            &vault,
            &paths,
            calls.clone(),
            safe_time,
            "test",
            2,
            b"different settings",
        );
        fs::write(&first_cache, b"corrupt JSON").unwrap();
        load_strings_with(
            &vault,
            &paths,
            calls.clone(),
            safe_time,
            "test",
            2,
            b"different settings",
        );
        assert_eq!(calls.load(Ordering::SeqCst), 5);

        let original = Fingerprint::from_path(&note).unwrap();
        let replacement = vault.join("replacement.tmp");
        fs::write(&replacement, "two").unwrap();
        let file = OpenOptions::new().write(true).open(&replacement).unwrap();
        file.set_times(fs::FileTimes::new().set_modified(original_mtime))
            .unwrap();
        fs::rename(replacement, &note).unwrap();
        assert_ne!(Fingerprint::from_path(&note).unwrap(), original);
        let edited = load_strings_with(
            &vault,
            &paths,
            calls.clone(),
            safe_time,
            "test",
            2,
            b"different settings",
        );
        assert_eq!(edited["Note.md"], ["two"]);
        assert_eq!(calls.load(Ordering::SeqCst), 6);

        let created = vault.join("Created.md");
        fs::write(&created, "created").unwrap();
        let paths = markdown_paths(&vault);
        let with_create = load_strings_with(
            &vault,
            &paths,
            calls.clone(),
            safe_time,
            "test",
            2,
            b"different settings",
        );
        assert_eq!(with_create["Created.md"], ["created"]);
        assert_eq!(calls.load(Ordering::SeqCst), 7);

        fs::rename(&created, vault.join("Renamed.md")).unwrap();
        fs::remove_file(&note).unwrap();
        let paths = markdown_paths(&vault);
        let after_rename_delete = load_strings_with(
            &vault,
            &paths,
            calls.clone(),
            safe_time,
            "test",
            2,
            b"different settings",
        );
        assert!(!after_rename_delete.contains_key("Note.md"));
        assert!(!after_rename_delete.contains_key("Created.md"));
        assert!(after_rename_delete.contains_key("Renamed.md"));
        assert_eq!(calls.load(Ordering::SeqCst), 8);

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let alias = temp.path().join("vault-alias");
            symlink(&other_vault, &alias).unwrap();
            let alias_paths = markdown_paths(&alias);
            load_strings(&alias, &alias_paths, calls.clone(), safe_time);
            assert_eq!(calls.load(Ordering::SeqCst), 8);
            assert_eq!(cache_file(&cache_home, &alias, "test"), other_cache);
        }
    }

    #[test]
    fn unavailable_storage_falls_back_without_changing_scan_results() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&cache_home).unwrap();
        fs::write(vault.join("Note.md"), "source").unwrap();
        fs::write(cache_home.join("bob-cli"), "not a directory").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let paths = markdown_paths(&vault);
        let calls = Arc::new(AtomicUsize::new(0));
        let result = load_strings(
            &vault,
            &paths,
            calls.clone(),
            SystemTime::now() + Duration::from_secs(5),
        );
        assert_eq!(result["Note.md"], ["source"]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn bypass_does_not_read_repair_or_create_cache_state() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("Note.md"), "source").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let paths = markdown_paths(&vault);
        let calls = Arc::new(AtomicUsize::new(0));
        let normal_time = SystemTime::now() + Duration::from_secs(5);
        load_strings(&vault, &paths, calls.clone(), normal_time);
        let cache_path = cache_file(&cache_home, &vault, "test");
        fs::write(&cache_path, b"corrupt").unwrap();
        let corrupt_bytes = fs::read(&cache_path).unwrap();
        let corrupt_metadata = fs::metadata(&cache_path).unwrap();

        let _bypass =
            TestEnvGuard::set(&[("BOB_NO_CACHE", Some(OsStr::new("1")))]);
        let result = load_strings(&vault, &paths, calls, normal_time);
        assert_eq!(result["Note.md"], ["source"]);
        assert_eq!(fs::read(&cache_path).unwrap(), corrupt_bytes);
        assert_eq!(
            fs::metadata(&cache_path).unwrap().modified().unwrap(),
            corrupt_metadata.modified().unwrap()
        );
    }

    #[test]
    fn maintenance_lock_suppresses_all_cache_mutation_but_keeps_results() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        let lock_file = temp.path().join("maintenance.lock");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("Note.md"), "source").unwrap();
        let _env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
            ("BOB_NO_CACHE", None),
            ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock_file.as_os_str())),
        ]);
        let paths = markdown_paths(&vault);
        let calls = Arc::new(AtomicUsize::new(0));
        let lock = ob::try_acquire_lock().expect("acquire maintenance lock");
        let result = load_strings_with_real_admission(
            &vault,
            &paths,
            calls.clone(),
            SystemTime::now() + Duration::from_secs(5),
        );
        assert_eq!(result["Note.md"], ["source"]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!cache_home.join("bob-cli/vault-cache").exists());
        assert!(ob::try_admit_cache_write().is_none());
        drop(lock);
    }

    #[test]
    fn waiting_maintenance_lock_also_suppresses_cache_mutation() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        let lock_file = temp.path().join("maintenance.lock");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("Note.md"), "source").unwrap();
        let _env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
            ("BOB_NO_CACHE", None),
            ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock_file.as_os_str())),
        ]);
        let paths = markdown_paths(&vault);
        let calls = Arc::new(AtomicUsize::new(0));
        let lock = ob::acquire_lock_waiting_with_clock(
            Duration::from_secs(1),
            Instant::now,
            |_| {},
            |_| {},
        )
        .expect("acquire maintenance lock through wait path");
        let result = load_strings_with_real_admission(
            &vault,
            &paths,
            calls.clone(),
            SystemTime::now() + Duration::from_secs(5),
        );
        assert_eq!(result["Note.md"], ["source"]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!cache_home.join("bob-cli/vault-cache").exists());
        drop(lock);
    }

    #[test]
    fn completion_read_only_suppresses_cache_mutation_but_keeps_results() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("Note.md"), "source").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let paths = markdown_paths(&vault);
        let calls = Arc::new(AtomicUsize::new(0));
        let _read_only = ob::enter_completion_read_only();
        let result = load_strings_with_real_admission(
            &vault,
            &paths,
            calls.clone(),
            SystemTime::now() + Duration::from_secs(5),
        );
        assert_eq!(result["Note.md"], ["source"]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!cache_home.join("bob-cli/vault-cache").exists());
        assert!(ob::try_admit_cache_write().is_none());
    }

    fn load_lenient_strings(
        vault: &Path,
        paths: &[PathBuf],
        parser_calls: &AtomicUsize,
        clock: SystemTime,
        read_only: bool,
    ) -> (BTreeMap<String, Vec<String>>, Vec<CacheError>) {
        load_namespace_lenient_at(
            vault,
            paths,
            "lenient",
            1,
            b"settings",
            || clock,
            || Some(()),
            if read_only {
                CacheWrite::ReadOnly
            } else {
                CacheWrite::Refresh
            },
            false,
            |path, _, bytes| {
                parser_calls.fetch_add(1, Ordering::SeqCst);
                let text = std::str::from_utf8(bytes).map_err(|error| {
                    CacheError::new(
                        path,
                        io::Error::new(io::ErrorKind::InvalidData, error),
                    )
                })?;
                Ok(vec![text.to_string()])
            },
        )
        .unwrap()
    }

    #[test]
    fn subset_lenient_retains_unrequested_entries_and_avoids_rewrites() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("A.md"), "alpha").unwrap();
        fs::write(vault.join("B.md"), "beta").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let later = SystemTime::now() + Duration::from_secs(5);
        let load = |paths: &[PathBuf], clock: SystemTime| {
            load_namespace_lenient_at(
                &vault,
                paths,
                "subset",
                1,
                b"subset-v1",
                || clock,
                || Some(()),
                CacheWrite::Refresh,
                true,
                |path, _, bytes| {
                    let text = std::str::from_utf8(bytes).map_err(|error| {
                        CacheError::new(
                            path,
                            io::Error::new(io::ErrorKind::InvalidData, error),
                        )
                    })?;
                    Ok(vec![text.to_string()])
                },
            )
            .unwrap()
        };

        reset_namespace_body_opens(&vault, "subset");
        let (both, errors) =
            load(&[vault.join("A.md"), vault.join("B.md")], later);
        assert!(errors.is_empty());
        assert_eq!(both["A.md"], ["alpha"]);
        assert_eq!(both["B.md"], ["beta"]);
        assert_eq!(
            namespace_body_opens(&vault, "subset"),
            vec!["A.md", "B.md"]
        );

        // Requesting only A.md hits cache, opens zero bodies, and writes nothing.
        reset_serialize_count();
        reset_namespace_body_opens(&vault, "subset");
        let (only_a, errors) = load(&[vault.join("A.md")], later);
        assert!(errors.is_empty());
        assert_eq!(only_a.len(), 1);
        assert_eq!(only_a["A.md"], ["alpha"]);
        assert!(namespace_body_opens(&vault, "subset").is_empty());
        assert_eq!(serialize_count(), 0);

        // Requesting B.md afterward still hits cache (was not evicted).
        reset_namespace_body_opens(&vault, "subset");
        let (only_b, errors) = load(&[vault.join("B.md")], later);
        assert!(errors.is_empty());
        assert_eq!(only_b["B.md"], ["beta"]);
        assert!(namespace_body_opens(&vault, "subset").is_empty());

        // Editing only A.md reopens only A.md and keeps B.md cached.
        fs::write(vault.join("A.md"), "alpha, edited").unwrap();
        let later = SystemTime::now() + Duration::from_secs(5);
        reset_namespace_body_opens(&vault, "subset");
        let (refreshed, errors) = load(&[vault.join("A.md")], later);
        assert!(errors.is_empty());
        assert_eq!(refreshed["A.md"], ["alpha, edited"]);
        assert_eq!(namespace_body_opens(&vault, "subset"), vec!["A.md"]);

        reset_namespace_body_opens(&vault, "subset");
        let (still_b, errors) = load(&[vault.join("B.md")], later);
        assert!(errors.is_empty());
        assert_eq!(still_b["B.md"], ["beta"]);
        assert!(namespace_body_opens(&vault, "subset").is_empty());
    }

    #[test]
    fn lenient_read_only_reuses_valid_entries_and_never_persists() {
        let _serial = serial_cache_test();
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("A.md"), "alpha").unwrap();
        fs::write(vault.join("B.md"), "beta").unwrap();
        let _env = scoped_cache_env(&cache_home);
        let calls = AtomicUsize::new(0);
        let later = SystemTime::now() + Duration::from_secs(5);

        // No envelope: parse every file as bypass would, and create nothing.
        let paths = markdown_paths(&vault);
        let (cold, errors) =
            load_lenient_strings(&vault, &paths, &calls, later, true);
        assert!(errors.is_empty());
        assert_eq!(cold["A.md"], ["alpha"]);
        assert_eq!(cold["B.md"], ["beta"]);
        assert_eq!(calls.swap(0, Ordering::SeqCst), 2);
        assert!(!cache_home.join("bob-cli/vault-cache").exists());

        // A writable load persists; a read-only load then hits every entry.
        let (written, _) =
            load_lenient_strings(&vault, &paths, &calls, later, false);
        assert_eq!(written, cold);
        assert_eq!(calls.swap(0, Ordering::SeqCst), 2);
        let cache = cache_file(&cache_home, &vault, "lenient");
        let persisted = fs::read(&cache).unwrap();
        let (warm, _) =
            load_lenient_strings(&vault, &paths, &calls, later, true);
        assert_eq!(warm, cold);
        assert_eq!(calls.swap(0, Ordering::SeqCst), 0);

        // A changed file and a new file parse fresh without a rewrite.
        fs::write(vault.join("B.md"), "beta, edited").unwrap();
        fs::write(vault.join("C.md"), "gamma").unwrap();
        let paths = markdown_paths(&vault);
        let later = SystemTime::now() + Duration::from_secs(5);
        let (changed, errors) =
            load_lenient_strings(&vault, &paths, &calls, later, true);
        assert!(errors.is_empty());
        assert_eq!(changed["A.md"], ["alpha"]);
        assert_eq!(changed["B.md"], ["beta, edited"]);
        assert_eq!(changed["C.md"], ["gamma"]);
        assert_eq!(calls.swap(0, Ordering::SeqCst), 2);
        assert_eq!(fs::read(&cache).unwrap(), persisted);

        // An unreadable path is reported, never cached, in both modes.
        let missing = vault.join("Missing.md");
        let mut with_missing = paths.clone();
        with_missing.push(missing.clone());
        let (_, errors) =
            load_lenient_strings(&vault, &with_missing, &calls, later, true);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].path, missing);
        assert_eq!(fs::read(&cache).unwrap(), persisted);
    }

    fn cache_file(cache_home: &Path, vault: &Path, namespace: &str) -> PathBuf {
        let vault_identity = fs::canonicalize(vault).unwrap();
        let key = digest(vault_identity.to_string_lossy().as_bytes());
        cache_home
            .join("bob-cli/vault-cache")
            .join(key)
            .join(format!("{namespace}.json"))
    }
}
