//! Fast relation-label catalog scan (`docs/task-relations.md` §16,
//! RV2).
//!
//! One row per key counts every accepted LINKS entry with that label
//! across every scanned note: open, closed, `done/`, daily notes,
//! nested projects, and references. The walk reuses the dependency
//! note-path set (every `.md` note including `done/`, minus
//! dot-directories and the always-excluded names), caches each parsed
//! note by modification time and size, and rescans changed notes.
//! Malformed LINKS lines are skipped with a bounded warning;
//! completion tolerates them, rename must not. This scan never calls
//! `capture_dependency_tasks::discover`.

use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::native::{
    capture_dependency_tasks, collect_done, env as bob_env,
    markdown::fenced_lines,
    task_dependencies::blocks::has_task_tag,
    task_relations::{parse::links_children_of, LinksLine},
    worker_threads,
};

use super::{
    count_label, relation_label_key, sort_spellings, LabelRecord,
    LabelSpelling, MAX_LABEL_WARNINGS,
};

pub(crate) const CACHE_VERSION: u32 = 4;
const SNAPSHOT_TTL_SECS: u64 = 60;
const MAX_SCAN_WORKERS: usize = 8;
/// Below this many notes each, a worker thread costs more than it saves.
const MIN_NOTES_PER_WORKER: usize = 256;
/// Atomic-write `.tmp` files older than this are swept with the catalog.
const STALE_TMP_SECS: u64 = 10 * 60;

#[cfg(test)]
static NOTE_SCAN_COUNTS: std::sync::Mutex<Vec<(PathBuf, usize)>> =
    std::sync::Mutex::new(Vec::new());
#[cfg(test)]
static CACHE_WRITE_COUNTS: std::sync::Mutex<Vec<(PathBuf, usize)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn bump_count(counts: &std::sync::Mutex<Vec<(PathBuf, usize)>>, key: &Path) {
    let mut counts = counts.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((_, count)) = counts.iter_mut().find(|(path, _)| path == key) {
        *count += 1;
    } else {
        counts.push((key.to_path_buf(), 1));
    }
}

#[cfg(test)]
fn count(
    counts: &std::sync::Mutex<Vec<(PathBuf, usize)>>,
    key: &Path,
) -> usize {
    counts
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .find_map(|(path, count)| (path == key).then_some(*count))
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn test_note_scan_count(path: &Path) -> usize {
    count(&NOTE_SCAN_COUNTS, path)
}

#[cfg(test)]
pub(crate) fn test_cache_write_count(vault: &Path) -> usize {
    count(&CACHE_WRITE_COUNTS, &cache_path(vault))
}

#[derive(Default, Serialize, Deserialize)]
struct ScanCache {
    version: u32,
    vault: String,
    #[serde(default)]
    last_scan_unix: u64,
    #[serde(default)]
    files: BTreeMap<String, CachedNote>,
    #[serde(default)]
    records: BTreeMap<String, LabelRecord>,
    #[serde(default)]
    warnings: Vec<String>,
    #[serde(default)]
    missed_notes: bool,
    #[serde(default)]
    stale_paths: BTreeSet<String>,
}

impl ScanCache {
    /// Whether the note's file still matches what the scan read. A note it
    /// could not read never does.
    fn is_unchanged(&self, vault: &Path, relative: &str) -> bool {
        !self.stale_paths.contains(relative)
            && self.files.get(relative).is_some_and(|note| {
                !note.unread
                    && fingerprint(&vault.join(relative))
                        == Some((note.mtime_ns, note.size))
            })
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct CachedNote {
    mtime_ns: u64,
    size: u64,
    labels: Vec<LabelSpelling>,
    warnings: Vec<String>,
    malformed_count: usize,
    /// The note's text could not be read, so `labels` proves nothing.
    #[serde(default)]
    unread: bool,
}

/// One scan's label rows.
#[derive(Debug)]
pub(crate) struct LabelScan {
    pub(crate) records: BTreeMap<String, LabelRecord>,
    pub(crate) warnings: Vec<String>,
    /// Some note was not read, so a label without a row may still be in use.
    pub(crate) missed_notes: bool,
}

fn read_cache(vault: &Path, cache_path: &Path) -> Option<ScanCache> {
    let text = fs::read_to_string(cache_path).ok()?;
    serde_json::from_str::<ScanCache>(&text)
        .ok()
        .filter(|cache| {
            cache.version == CACHE_VERSION && cache.vault == vault_key(vault)
        })
}

/// The last scan, read once, to settle whether a label is in use without
/// building the catalog again. It writes nothing.
pub(crate) struct LinkProbe {
    vault: PathBuf,
    cache: Option<ScanCache>,
    is_current: OnceCell<bool>,
}

impl LinkProbe {
    /// Read the last scan on its own thread while `meanwhile` runs here.
    pub(crate) fn open_during(vault: &Path, meanwhile: impl FnOnce()) -> Self {
        let cache_path = cache_path(vault);
        let cache = std::thread::scope(|scope| {
            let reader = scope.spawn(|| read_cache(vault, &cache_path));
            meanwhile();
            reader.join().expect("label cache reader")
        });
        Self {
            vault: vault.to_path_buf(),
            cache,
            is_current: OnceCell::new(),
        }
    }

    /// Whether a note links with this label. One unchanged note proves that
    /// it does. Only a scan that still matches every note proves that none
    /// does; `note_paths` is a walk that reached them all. `None` means the
    /// vault has moved on, and [`load_scan`] has to answer.
    pub(crate) fn is_linked(
        &self,
        key: &str,
        note_paths: impl FnOnce() -> Option<Vec<PathBuf>>,
    ) -> Option<bool> {
        let cache = self.cache.as_ref()?;
        let vault = self.vault.as_path();
        let is_used = cache.files.iter().any(|(relative, note)| {
            note.labels
                .iter()
                .any(|spelling| relation_label_key(&spelling.name) == key)
                && cache.is_unchanged(vault, relative)
        });
        if is_used {
            return Some(true);
        }
        let is_current = *self.is_current.get_or_init(|| {
            cache.stale_paths.is_empty()
                && note_paths().is_some_and(|note_paths| {
                    note_paths.len() == cache.files.len()
                        && for_each_note(&note_paths, |relative| {
                            cache.is_unchanged(
                                vault,
                                &display_relative(relative),
                            )
                        })
                        .into_iter()
                        .all(|unchanged| unchanged)
                })
        });
        is_current.then_some(false)
    }
}

/// A picker may need a unique basename for a link or its replacement.
/// Use the label scan it just warmed, never another walk of the vault.
pub(crate) fn cached_note_index(
    vault: &Path,
) -> Option<crate::native::vault_links::NoteIndex> {
    let cache = read_cache(vault, &cache_path(vault))?;
    if cache.missed_notes || !cache.stale_paths.is_empty() {
        return None;
    }
    Some(crate::native::vault_links::NoteIndex::from_paths(
        cache.files.into_keys().map(PathBuf::from),
    ))
}

/// Scan the vault into label rows in sorted path order, plus bounded
/// walk warnings.
pub(crate) fn load_scan(vault: &Path) -> io::Result<LabelScan> {
    load_scan_with_refresh(vault, false, None)
}

/// [`load_scan`] over a vault walk the caller just made. It checks every
/// note in the walk, so it never answers from a snapshot that is still inside
/// its TTL. The walk must have reached every note: a note missing from it
/// reads as deleted.
pub(crate) fn load_scan_of(
    vault: &Path,
    note_paths: Vec<PathBuf>,
) -> io::Result<LabelScan> {
    load_scan_with_refresh(vault, false, Some(note_paths))
}

/// Read every note before a relation rename plan so the command sees edits
/// made outside Bob even when the cached scan is still inside its TTL.
/// Existing cache entries stay in place and are refreshed only when their
/// parsed facts actually differ.
pub(crate) fn load_scan_fresh(vault: &Path) -> io::Result<LabelScan> {
    load_scan_with_refresh(vault, true, None)
}

fn load_scan_with_refresh(
    vault: &Path,
    force_refresh: bool,
    walked: Option<Vec<PathBuf>>,
) -> io::Result<LabelScan> {
    let cache_path = cache_path(vault);
    let mut cache =
        read_cache(vault, &cache_path).unwrap_or_else(|| ScanCache {
            version: CACHE_VERSION,
            vault: vault_key(vault),
            last_scan_unix: 0,
            files: BTreeMap::new(),
            records: BTreeMap::new(),
            warnings: Vec::new(),
            missed_notes: false,
            stale_paths: BTreeSet::new(),
        });
    if !force_refresh
        && walked.is_none()
        && cache.stale_paths.is_empty()
        && cache.last_scan_unix > 0
        && now_unix().saturating_sub(cache.last_scan_unix) < SNAPSHOT_TTL_SECS
    {
        return Ok(LabelScan {
            records: cache.records,
            warnings: cache.warnings,
            missed_notes: cache.missed_notes,
        });
    }
    let (mut relative_paths, mut warnings) = walked.map_or_else(
        || capture_dependency_tasks::vault_note_paths(vault),
        |note_paths| (note_paths, Vec::new()),
    );
    relative_paths.sort();
    // The walk warns only about places it could not read.
    let mut missed_notes = !warnings.is_empty();
    let previous = std::mem::take(&mut cache.files);
    let mut next = BTreeMap::new();
    let mut cache_dirty = cache.last_scan_unix == 0;
    let mut rows: BTreeMap<String, LabelRecord> = BTreeMap::new();
    let mut seen: Vec<String> = Vec::new();
    let mut malformed = 0usize;
    let fingerprints = for_each_note(&relative_paths, |relative| {
        fingerprint(&vault.join(relative))
    });
    for (relative, found) in relative_paths.iter().zip(fingerprints) {
        let absolute = vault.join(relative);
        let Some((mtime_ns, size)) = found else {
            cache_dirty = true;
            missed_notes = true;
            push_warning(
                &mut warnings,
                &mut malformed,
                format!(
                    "skipping unreadable note {}",
                    display_relative(relative)
                ),
            );
            continue;
        };
        let key = display_relative(relative);
        let stale = cache.stale_paths.contains(&key);
        let note = match previous.get(&key) {
            Some(note)
                if !force_refresh
                    && !stale
                    && !note.unread
                    && note.mtime_ns == mtime_ns
                    && note.size == size =>
            {
                note.clone()
            }
            known => {
                let scanned = scan_note(&absolute, relative, mtime_ns, size)?;
                if known != Some(&scanned) {
                    cache_dirty = true;
                }
                scanned
            }
        };
        missed_notes |= note.unread;
        warnings.extend(
            note.warnings
                .iter()
                .take(MAX_LABEL_WARNINGS.saturating_sub(malformed))
                .cloned(),
        );
        malformed = malformed.saturating_add(note.malformed_count);
        for spelling in &note.labels {
            for _ in 0..spelling.count {
                count_label(&mut rows, &mut seen, &spelling.name);
            }
        }
        next.insert(key, note);
    }
    if previous.len() != next.len() || !cache.stale_paths.is_empty() {
        cache_dirty = true;
    }
    if malformed > MAX_LABEL_WARNINGS {
        warnings.push(format!(
            "skipped {malformed} unreadable or malformed relation lines"
        ));
    }
    for record in rows.values_mut() {
        sort_spellings(record);
    }
    cache.files = next;
    cache.stale_paths.clear();
    cache.last_scan_unix = now_unix();
    cache.records = rows.clone();
    cache.warnings = warnings.clone();
    cache.missed_notes = missed_notes;
    if cache_dirty {
        if let Ok(text) = serde_json::to_string(&cache)
            && collect_done::atomic_write(&cache_path, &text).is_ok()
        {
            #[cfg(test)]
            bump_count(&CACHE_WRITE_COUNTS, &cache_path);
        }
        // Bound the cache the way the theme catalog does: one file per
        // vault would otherwise grow without bound. A failed sweep never
        // fails the scan, and the 60 s snapshot TTL already bounds how
        // often a full rescan (and so this sweep) runs.
        sweep_catalog_cache(&cache.vault);
    }
    Ok(LabelScan {
        records: rows,
        warnings,
        missed_notes,
    })
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn scan_note(
    absolute: &Path,
    relative: &Path,
    mtime_ns: u64,
    size: u64,
) -> io::Result<CachedNote> {
    #[cfg(test)]
    bump_count(&NOTE_SCAN_COUNTS, absolute);
    let contents = match fs::read(absolute) {
        Ok(contents) => contents,
        Err(error) => {
            return Ok(CachedNote {
                mtime_ns,
                size,
                labels: Vec::new(),
                warnings: vec![format!(
                    "skipping unreadable note {}: {error}",
                    display_relative(relative)
                )],
                malformed_count: 1,
                unread: true,
            });
        }
    };
    // Byte-prefilter before parsing: most notes carry no LINKS.
    if !contents.windows(7).any(|window| window == b"**LINKS") {
        return Ok(CachedNote {
            mtime_ns,
            size,
            labels: Vec::new(),
            warnings: Vec::new(),
            malformed_count: 0,
            unread: false,
        });
    }
    let Ok(text) = std::str::from_utf8(&contents) else {
        return Ok(CachedNote {
            mtime_ns,
            size,
            labels: Vec::new(),
            warnings: vec![format!(
                "skipping non-UTF8 note {}",
                display_relative(relative)
            )],
            malformed_count: 1,
            unread: true,
        });
    };
    let lines: Vec<&str> = text.lines().collect();
    let fenced = fenced_lines(&lines, 0..lines.len());
    let mut labels: Vec<LabelSpelling> = Vec::new();
    let mut warnings = Vec::new();
    let mut malformed = 0;
    for (task_line, line) in lines.iter().enumerate() {
        if !has_task_tag(line) || fenced.contains(&task_line) {
            continue;
        }
        for child in links_children_of(&lines, &fenced, task_line) {
            match child.parsed {
                LinksLine::Accepted { entries, .. } => {
                    for entry in &entries {
                        if let Some(label) = entry.label.as_deref() {
                            if let Some(spelling) = labels
                                .iter_mut()
                                .find(|item| item.name == label)
                            {
                                spelling.count =
                                    spelling.count.saturating_add(1);
                            } else {
                                labels.push(LabelSpelling {
                                    name: label.to_string(),
                                    count: 1,
                                });
                            }
                        }
                    }
                }
                LinksLine::Malformed => push_warning(
                    &mut warnings,
                    &mut malformed,
                    format!(
                        "skipping malformed LINKS line {}:{}",
                        display_relative(relative),
                        child.line_index + 1
                    ),
                ),
                LinksLine::Empty | LinksLine::NotALine => {}
            }
        }
    }
    Ok(CachedNote {
        mtime_ns,
        size,
        labels,
        warnings,
        malformed_count: malformed,
        unread: false,
    })
}

/// One result per note, in path order, from a few worker threads. Checking
/// every note's file is most of a warm scan, and capture does it while a new
/// label is being typed.
fn for_each_note<T: Send>(
    relative_paths: &[PathBuf],
    check: impl Fn(&Path) -> T + Sync,
) -> Vec<T> {
    let check_all = |paths: &[PathBuf]| -> Vec<T> {
        paths.iter().map(|relative| check(relative)).collect()
    };
    let workers = worker_threads::available(MAX_SCAN_WORKERS)
        .min(MAX_SCAN_WORKERS)
        .min(relative_paths.len() / MIN_NOTES_PER_WORKER)
        .max(1);
    if workers == 1 {
        return check_all(relative_paths);
    }
    let share = relative_paths.len().div_ceil(workers);
    let check_all = &check_all;
    std::thread::scope(|scope| {
        let handles: Vec<_> = relative_paths
            .chunks(share)
            .map(|paths| scope.spawn(move || check_all(paths)))
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("note check worker"))
            .collect()
    })
}

fn fingerprint(path: &Path) -> Option<(u64, u64)> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((u64::try_from(modified.as_nanos()).ok()?, metadata.len()))
}

pub(crate) fn relations_dir() -> PathBuf {
    bob_env::bob_cli_cache_dir().join("relations")
}

pub(crate) fn cache_path(vault: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let key = vault_key(vault);
    let digest = hex::encode(Sha256::digest(key.as_bytes()));
    relations_dir().join(format!("catalog-v{CACHE_VERSION}-{digest}.json"))
}

/// Sweep sibling cache files after a full rescan stores, modeled on the
/// theme catalog's `sweep_orphaned_files`:
/// - remove a `catalog-v{CACHE_VERSION}-<64 hex>.json` whose stored
///   `vault` path is no longer a directory (except the vault just
///   written);
/// - remove `catalog-v<older version>-<64 hex>.json` files; preserve
///   future versions and malformed catalog names;
/// - remove owned atomic-write `.catalog-v<current-or-older>-<64
///   hex>.json.<pid>.tmp` files older than 10 minutes; preserve
///   future-version, malformed, and unrelated `.tmp` names;
/// - leave unparseable current-version files and unrelated files alone.
/// Every I/O failure is ignored: the sweep never fails a scan.
fn parse_catalog_version_and_hash(
    version_and_hash: &str,
) -> Option<(u32, &str)> {
    let (version_text, hash) = version_and_hash.split_once('-')?;
    let version: u32 = version_text.parse().ok()?;
    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some((version, hash))
}

/// Recognize the atomic-write name produced by
/// `collect_done::temporary_write_path` for a catalog file:
/// `.catalog-v<version>-<64 hex>.json.<pid>.tmp` with a numeric PID.
fn owned_temp_version(name: &str) -> Option<u32> {
    let inner = name.strip_prefix('.')?.strip_suffix(".tmp")?;
    let (catalog_part, pid_text) = inner.rsplit_once('.')?;
    if pid_text.is_empty()
        || !pid_text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let _: u32 = pid_text.parse().ok()?;
    let rest = catalog_part
        .strip_suffix(".json")?
        .strip_prefix("catalog-v")?;
    let (version, _) = parse_catalog_version_and_hash(rest)?;
    Some(version)
}

fn sweep_catalog_cache(keep_vault: &str) {
    let Ok(entries) = fs::read_dir(relations_dir()) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if let Some(rest) = name
            .strip_prefix("catalog-v")
            .and_then(|name| name.strip_suffix(".json"))
        {
            sweep_catalog_file(&path, rest, keep_vault);
            continue;
        }
        if let Some(version) = owned_temp_version(name) {
            if version > CACHE_VERSION {
                continue;
            }
            let stale = fs::metadata(&path)
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age.as_secs() >= STALE_TMP_SECS);
            if stale {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn sweep_catalog_file(path: &Path, version_and_hash: &str, keep_vault: &str) {
    let Some((version, _hash)) =
        parse_catalog_version_and_hash(version_and_hash)
    else {
        return;
    };
    if version < CACHE_VERSION {
        // An obsolete-version file matches the generated catalog basename,
        // so it goes even when its body no longer parses.
        let _ = fs::remove_file(path);
        return;
    }
    if version > CACHE_VERSION {
        return;
    }
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    let Ok(stored) = serde_json::from_str::<ScanCache>(&text) else {
        // Unparseable current-version files stay: only the exact
        // vanished-vault and stale-version patterns are removed.
        return;
    };
    if stored.version != CACHE_VERSION
        || stored.vault == keep_vault
        || Path::new(&stored.vault).is_dir()
    {
        return;
    }
    let _ = fs::remove_file(path);
}

/// Mark only paths a vault writer changed. The next scan re-reads those
/// notes and recomputes the aggregate from the retained per-note facts.
pub(crate) fn mark_stale(vault: &Path, paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    let path = cache_path(vault);
    let Ok(text) = fs::read_to_string(&path) else {
        return;
    };
    let Ok(mut cache) = serde_json::from_str::<ScanCache>(&text) else {
        return;
    };
    if cache.version != CACHE_VERSION || cache.vault != vault_key(vault) {
        return;
    }
    let mut changed = false;
    for written in paths {
        let relative = written.strip_prefix(vault).unwrap_or(written);
        changed |= cache.stale_paths.insert(display_relative(relative));
    }
    if !changed {
        return;
    }
    if let Ok(text) = serde_json::to_string(&cache)
        && collect_done::atomic_write(&path, &text).is_ok()
    {
        #[cfg(test)]
        bump_count(&CACHE_WRITE_COUNTS, &path);
    }
}

pub(crate) fn vault_key(vault: &Path) -> String {
    fs::canonicalize(vault)
        .unwrap_or_else(|_| vault.to_path_buf())
        .display()
        .to_string()
}

fn push_warning(
    warnings: &mut Vec<String>,
    malformed: &mut usize,
    warning: String,
) {
    *malformed += 1;
    if *malformed <= MAX_LABEL_WARNINGS {
        warnings.push(warning);
    }
}

fn display_relative(relative: &Path) -> String {
    relative.to_string_lossy().replace('\\', "/")
}
