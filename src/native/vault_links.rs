//! Shared Obsidian vault-note link resolution.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{Arc, OnceLock},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteIndex {
    relative_paths: Arc<BTreeSet<PathBuf>>,
    basename_paths: Arc<BTreeMap<String, Option<PathBuf>>>,
}

impl Default for NoteIndex {
    fn default() -> Self {
        Self::from_paths(std::iter::empty())
    }
}

fn is_isolated_track_path(
    path: &Path,
    relative_paths: &BTreeSet<PathBuf>,
) -> bool {
    // Tracks stay resolvable by exact path but never by bare name, so
    // `[[memory]]` keeps resolving to the record. Uses the shared
    // `albums::is_album_tracks_path` predicate: exactly `<stem>/tracks/…`
    // where `<stem>.md` is a root note, never any directory named tracks.
    crate::native::albums::tracks::is_album_tracks_path(path, |stem| {
        relative_paths.contains(&PathBuf::from(format!("{stem}.md")))
    })
}

impl NoteIndex {
    pub(crate) fn from_paths<I>(paths: I) -> Self
    where
        I: IntoIterator<Item = PathBuf>,
    {
        let relative_set: BTreeSet<PathBuf> = paths.into_iter().collect();
        let mut basename_paths = BTreeMap::new();
        for path in &relative_set {
            if is_isolated_track_path(path, &relative_set) {
                continue;
            }
            if let Some(name) = markdown_basename(path) {
                match basename_paths.entry(name.to_lowercase()) {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(Some(path.clone()));
                    }
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        if entry.get().as_ref() != Some(path) {
                            entry.insert(None);
                        }
                    }
                }
            }
        }
        Self {
            relative_paths: Arc::new(relative_set),
            basename_paths: Arc::new(basename_paths),
        }
    }

    /// Every indexed vault-relative note path, for staged planners that
    /// must union the on-disk index with batch-created notes.
    pub(crate) fn relative_paths(&self) -> impl Iterator<Item = &Path> {
        self.relative_paths.iter().map(PathBuf::as_path)
    }

    /// Whether this index knows the vault-relative path.
    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.relative_paths.contains(path)
    }

    /// Sorted vault-relative paths sharing one case-insensitive basename stem.
    /// Iteration follows the underlying sorted set, so diagnostics built from
    /// this list are deterministic across runs.
    pub(crate) fn basename_candidates(&self, stem: &str) -> Vec<PathBuf> {
        let needle =
            strip_markdown_suffix(target_basename(stem)).to_lowercase();
        self.relative_paths
            .iter()
            .filter(|path| {
                markdown_basename(path)
                    .is_some_and(|base| base.to_lowercase() == needle)
            })
            .cloned()
            .collect()
    }

    /// Every known case-insensitive basename stem, sorted. Used for
    /// deterministic near-miss suggestions on unresolved targets.
    pub(crate) fn known_stems(&self) -> Vec<String> {
        self.basename_paths.keys().cloned().collect()
    }

    /// This index plus a few extra paths (batch-staged notes), without
    /// rebuilding the whole basename map: the common successor-link
    /// case adds a handful of staged files to a vault-wide index.
    pub(crate) fn with_additional<I>(&self, extra: I) -> Self
    where
        I: IntoIterator<Item = PathBuf>,
    {
        self.clone().adding(extra)
    }

    /// Extend an owned index in place when its last reader has finished.
    pub(crate) fn adding(
        mut self,
        extra: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        let next = &mut self;
        for path in extra {
            if next.relative_paths.contains(&path) {
                continue;
            }
            // Tracks join `relative_paths` for exact-path resolution but
            // never enter `basename_paths` (see `from_paths`).
            let is_track = is_isolated_track_path(&path, &next.relative_paths);
            if !is_track && let Some(name) = markdown_basename(&path) {
                match Arc::make_mut(&mut next.basename_paths)
                    .entry(name.to_lowercase())
                {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(Some(path.clone()));
                    }
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        if entry.get().as_ref() != Some(&path) {
                            entry.insert(None);
                        }
                    }
                }
            }
            Arc::make_mut(&mut next.relative_paths).insert(path);
        }
        self
    }

    pub(crate) fn resolve(
        &self,
        current_path: Option<&Path>,
        target: &str,
    ) -> Option<PathBuf> {
        self.resolve_detailed(current_path, target)
            .path()
            .map(Path::to_path_buf)
    }

    pub(crate) fn resolve_detailed(
        &self,
        current_path: Option<&Path>,
        target: &str,
    ) -> LinkResolution {
        if target.is_empty() {
            return current_path
                .map(Path::to_path_buf)
                .map_or(LinkResolution::Missing, LinkResolution::Found);
        }
        let Some(candidate) = target_to_markdown_path(target) else {
            return LinkResolution::Missing;
        };
        if self.relative_paths.contains(&candidate) {
            return LinkResolution::Found(candidate);
        }
        let basename =
            strip_markdown_suffix(target_basename(target)).to_lowercase();
        match self.basename_paths.get(&basename) {
            Some(Some(path)) => LinkResolution::Found(path.clone()),
            Some(None) => LinkResolution::Ambiguous,
            None => LinkResolution::Missing,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkResolution {
    Found(PathBuf),
    Ambiguous,
    Missing,
}

impl LinkResolution {
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::Found(path) => Some(path),
            Self::Ambiguous | Self::Missing => None,
        }
    }
}

thread_local! {
    /// Per-thread request-scoped resolver index. One `capture --dry-run`
    /// shares a single lazily built basename index across the budget's
    /// before/after close vaults and every `SnapshotCloseVault` the
    /// planner builds, while separate batches and threads never share.
    /// Serve and store only while a `RequestScope` is active; outside a
    /// scope every resolver builds its own index and stores nothing.
    /// Staged-batch overlays stay in the vault structs; this index is
    /// disk-only, so sharing it never hides staged text.
    static REQUEST_RESOLVER_INDEX: std::cell::RefCell<
        Option<(PathBuf, std::sync::Arc<NoteIndex>)>,
    > = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
static RESOLVER_INDEX_BUILD_COUNTS: std::sync::Mutex<Vec<(PathBuf, usize)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
pub(crate) fn test_resolver_index_build_count(vault: &Path) -> usize {
    RESOLVER_INDEX_BUILD_COUNTS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .find_map(|(path, count)| (path == vault).then_some(*count))
        .unwrap_or(0)
}

#[cfg(test)]
fn bump_resolver_index_build_count(vault: &Path) {
    let mut counts = RESOLVER_INDEX_BUILD_COUNTS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if let Some((_, count)) = counts.iter_mut().find(|(path, _)| path == vault)
    {
        *count += 1;
    } else {
        counts.push((vault.to_path_buf(), 1));
    }
}

/// Clear the per-thread request resolver index. Called once at the start
/// of every capture batch.
pub(crate) fn clear_request_resolver_index() {
    REQUEST_RESOLVER_INDEX.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

fn shared_resolver_index(root: &Path) -> Option<std::sync::Arc<NoteIndex>> {
    if !crate::native::request_scope::is_active() {
        return None;
    }
    REQUEST_RESOLVER_INDEX.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(path, _)| path == root)
            .map(|(_, index)| std::sync::Arc::clone(index))
    })
}

fn store_shared_resolver_index(
    root: &Path,
    index: NoteIndex,
) -> std::sync::Arc<NoteIndex> {
    let shared = std::sync::Arc::new(index);
    if crate::native::request_scope::is_active() {
        REQUEST_RESOLVER_INDEX.with(|slot| {
            *slot.borrow_mut() =
                Some((root.to_path_buf(), std::sync::Arc::clone(&shared)));
        });
    }
    shared
}

/// Resolves a link's exact path without walking the vault. The basename index
/// is built only when that exact path is absent and a basename fallback can
/// apply.
pub(crate) struct VaultLinkResolver {
    root: PathBuf,
    index: OnceLock<std::sync::Arc<NoteIndex>>,
    #[cfg(test)]
    index_builds: std::sync::atomic::AtomicUsize,
}

impl VaultLinkResolver {
    pub(crate) fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            index: OnceLock::new(),
            #[cfg(test)]
            index_builds: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// The vault this resolver reads.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Return the same vault-wide note index used for basename fallback.
    /// Callers that need to resolve several links can share the scanned index
    /// rather than duplicating the resolver's visibility and ordering rules.
    /// One `capture --dry-run` shares a single request-scoped index across
    /// every resolver; staged overlays stay in the vault structs.
    pub(crate) fn note_index(&self) -> &NoteIndex {
        self.index.get_or_init(|| self.shared_or_build_index())
    }

    fn shared_or_build_index(&self) -> std::sync::Arc<NoteIndex> {
        if let Some(shared) = shared_resolver_index(&self.root) {
            return shared;
        }
        #[cfg(test)]
        bump_resolver_index_build_count(&self.root);
        #[cfg(test)]
        self.index_builds
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut paths = Vec::new();
        collect_markdown_paths(&self.root, &self.root, &mut paths);
        store_shared_resolver_index(&self.root, NoteIndex::from_paths(paths))
    }

    pub(crate) fn resolve(
        &self,
        current_path: &Path,
        target: &str,
    ) -> LinkResolution {
        if target.is_empty() {
            return LinkResolution::Found(current_path.to_path_buf());
        }
        let Some(candidate) = target_to_markdown_path(target) else {
            return LinkResolution::Missing;
        };
        if self.root.join(&candidate).is_file() {
            return LinkResolution::Found(candidate);
        }
        self.index
            .get_or_init(|| self.shared_or_build_index())
            .resolve_detailed(Some(current_path), target)
    }

    /// Every vault-relative path that could answer `target`, sorted: the exact
    /// vault-relative hit when it exists on disk, otherwise every note sharing
    /// the target's case-insensitive basename stem. Mirrors `resolve` without
    /// collapsing ambiguity, so diagnostics can list complete candidates.
    /// A missing exact path falls back to every note sharing the final path
    /// component's case-insensitive basename stem.
    pub(crate) fn candidates(&self, target: &str) -> Vec<PathBuf> {
        let Some(candidate) = target_to_markdown_path(target) else {
            return Vec::new();
        };
        if self.root.join(&candidate).is_file() {
            return vec![candidate];
        }
        self.index
            .get_or_init(|| self.shared_or_build_index())
            .basename_candidates(target)
    }

    /// Up to `limit` known basename stems near `target`, ordered by
    /// (edit distance, stem) for deterministic missing-target hints.
    /// Only stems within a small distance qualify; unrelated names are
    /// omitted rather than suggested.
    pub(crate) fn near_stems(&self, target: &str, limit: usize) -> Vec<String> {
        let needle = strip_markdown_suffix(target_basename(target.trim()))
            .to_lowercase();
        if needle.is_empty() || limit == 0 {
            return Vec::new();
        }
        let threshold = (needle.chars().count() / 3).max(2);
        let index = self.index.get_or_init(|| self.shared_or_build_index());
        let mut scored = index
            .known_stems()
            .into_iter()
            .map(|stem| {
                let distance = levenshtein(&needle, &stem);
                (distance, stem)
            })
            .filter(|(distance, _)| *distance <= threshold)
            .collect::<Vec<_>>();
        scored.sort();
        scored
            .into_iter()
            .take(limit)
            .map(|(_, stem)| stem)
            .collect()
    }

    #[cfg(test)]
    fn index_was_built(&self) -> bool {
        self.index_builds.load(std::sync::atomic::Ordering::Relaxed) > 0
    }
}

/// Vault-relative Markdown paths visible to [`VaultLinkResolver`] basename
/// fallback: every non-hidden directory, including `done/`. Scan failures
/// return `Err` instead of an empty inventory so a reconcile snapshot cannot
/// validate an accidentally empty resolver set.
pub(crate) fn resolver_visible_markdown(
    root: &Path,
) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    collect_markdown_paths_strict(root, root, &mut paths)?;
    Ok(paths)
}

/// Absolute paths for the same inventory as [`resolver_visible_markdown`].
pub(crate) fn resolver_visible_markdown_abs(
    root: &Path,
) -> io::Result<Vec<PathBuf>> {
    Ok(resolver_visible_markdown(root)?
        .into_iter()
        .map(|relative| root.join(relative))
        .collect())
}

fn collect_markdown_paths(
    root: &Path,
    directory: &Path,
    paths: &mut Vec<PathBuf>,
) {
    let Ok(()) = collect_markdown_paths_strict(root, directory, paths) else {
        return;
    };
}

fn collect_markdown_paths_strict(
    root: &Path,
    directory: &Path,
    paths: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let mut entries =
        fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with('.'))
            {
                continue;
            }
            collect_markdown_paths_strict(root, &path, paths)?;
        } else if file_type.is_file()
            && path
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            && let Ok(relative) = path.strip_prefix(root)
        {
            paths.push(relative.to_path_buf());
        }
    }
    Ok(())
}

/// Return the requested block IDs referenced anywhere in vault Markdown.
/// This shares the link resolver's deterministic, hidden-directory-aware walk.
pub(crate) fn markdown_links_to_block_ids(
    root: &Path,
    block_ids: &BTreeSet<String>,
) -> io::Result<BTreeSet<String>> {
    if block_ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut paths = Vec::new();
    collect_markdown_paths(root, root, &mut paths);
    let mut linked = BTreeSet::new();
    for relative_path in paths {
        let contents = fs::read(root.join(relative_path))?;
        let contents = String::from_utf8_lossy(&contents);
        for block_id in block_ids {
            if !linked.contains(block_id)
                && contains_block_reference(&contents, block_id)
            {
                linked.insert(block_id.clone());
            }
        }
        if linked.len() == block_ids.len() {
            break;
        }
    }
    Ok(linked)
}

fn contains_block_reference(contents: &str, block_id: &str) -> bool {
    let needle = format!("#^{block_id}");
    contents.match_indices(&needle).any(|(start, matched)| {
        let end = start + matched.len();
        contents[end..].chars().next().is_none_or(|character| {
            !character.is_ascii_alphanumeric() && character != '-'
        })
    })
}

pub(crate) fn markdown_basename(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    Some(strip_markdown_suffix(name))
}

fn strip_markdown_suffix(name: &str) -> &str {
    name.strip_suffix(".md")
        .or_else(|| name.strip_suffix(".MD"))
        .unwrap_or(name)
}

fn target_basename(target: &str) -> &str {
    target.rsplit(['/', '\\']).next().unwrap_or(target)
}

/// Case-sensitive Levenshtein distance over Unicode scalar values, for
/// near-miss stem suggestions. Callers lowercase both sides first.
fn levenshtein(first: &str, second: &str) -> usize {
    let first = first.chars().collect::<Vec<_>>();
    let second = second.chars().collect::<Vec<_>>();
    if first.is_empty() {
        return second.len();
    }
    if second.is_empty() {
        return first.len();
    }
    let mut row = (0..=second.len()).collect::<Vec<_>>();
    for (index, left) in first.iter().enumerate() {
        let mut previous = index;
        row[0] = index + 1;
        for (width, right) in second.iter().enumerate() {
            let substitution = previous + usize::from(left != right);
            previous = row[width + 1];
            row[width + 1] = substitution.min(row[width] + 1).min(previous + 1);
        }
    }
    row[second.len()]
}

pub(crate) fn target_to_markdown_path(target: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for component in Path::new(target).components() {
        match component {
            Component::Normal(part) => path.push(part),
            _ => return None,
        }
    }
    if !path
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
    {
        let file_name = path.file_name()?.to_os_string();
        path.set_file_name(format!("{}.md", file_name.to_string_lossy()));
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn resolves_exact_path_before_unique_case_insensitive_basename() {
        let root = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(root.path().join("Projects")).expect("directory");
        fs::create_dir_all(root.path().join("Archive")).expect("directory");
        fs::write(root.path().join("Projects/Alpha.md"), "").expect("note");
        fs::write(root.path().join("Archive/alpha.md"), "").expect("note");
        fs::write(root.path().join("Solo.md"), "").expect("note");
        let resolver = VaultLinkResolver::new(root.path());
        let day = Path::new("Daily/20260928.md");

        assert_eq!(
            resolver.resolve(day, "Projects/Alpha"),
            LinkResolution::Found(PathBuf::from("Projects/Alpha.md"))
        );
        assert_eq!(
            resolver.resolve(day, "missing-directory/Solo"),
            LinkResolution::Found(PathBuf::from("Solo.md"))
        );
        assert_eq!(
            resolver.candidates("missing-directory/Solo.md"),
            vec![PathBuf::from("Solo.md")]
        );
        assert_eq!(
            resolver.resolve(day, "missing-directory/Alpha"),
            LinkResolution::Ambiguous
        );
        assert_eq!(
            resolver.resolve(day, "missing-directory/NotHere"),
            LinkResolution::Missing
        );
        assert_eq!(resolver.resolve(day, "Alpha"), LinkResolution::Ambiguous);
        match resolver.resolve(day, "solo") {
            LinkResolution::Found(path) => {
                assert!(
                    path.as_os_str().eq_ignore_ascii_case("Solo.md"),
                    "solo should resolve to Solo.md (any case): {}",
                    path.display()
                );
            }
            other => panic!("expected Found(Solo.md), got {other:?}"),
        }
    }

    #[test]
    fn with_additional_unions_staged_notes_without_rebuilding() {
        let base = NoteIndex::from_paths([
            PathBuf::from("sase.md"),
            PathBuf::from("20261005.md"),
        ]);
        let union = base.with_additional([PathBuf::from("fresh.md")]);
        assert!(union.contains(Path::new("fresh.md")));
        assert!(!union.contains(Path::new("missing.md")));
        assert_eq!(
            union.resolve(None, "fresh"),
            Some(PathBuf::from("fresh.md"))
        );
        assert_eq!(union.resolve(None, "sase"), Some(PathBuf::from("sase.md")));
        // A staged twin flips a basename to ambiguous, exactly as a
        // rebuilt index would (no exact root hit either way).
        let nested = NoteIndex::from_paths([PathBuf::from("docs/sase.md")]);
        let ambiguous = nested.with_additional([PathBuf::from("sub/sase.md")]);
        assert_eq!(ambiguous.resolve(None, "sase"), None);
        assert_eq!(
            ambiguous.resolve(None, "sub/sase"),
            Some(PathBuf::from("sub/sase.md"))
        );
        // The base index is untouched.
        assert_eq!(base.resolve(None, "sase"), Some(PathBuf::from("sase.md")));
    }

    #[test]
    fn exact_root_note_does_not_build_the_vault_index() {
        let root = tempfile::tempdir().expect("temp vault");
        fs::write(root.path().join("route.md"), "").expect("note");
        let resolver = VaultLinkResolver::new(root.path());

        assert_eq!(
            resolver.resolve(Path::new("daily.md"), "route"),
            LinkResolution::Found(PathBuf::from("route.md"))
        );
        assert!(!resolver.index_was_built());
        assert_eq!(
            resolver.resolve(Path::new("daily.md"), "missing"),
            LinkResolution::Missing
        );
        assert!(resolver.index_was_built());
    }

    #[test]
    fn basename_walk_skips_hidden_directories() {
        let root = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(root.path().join(".hidden")).expect("hidden dir");
        fs::write(root.path().join(".hidden/Secret.md"), "")
            .expect("hidden note");
        let resolver = VaultLinkResolver::new(root.path());

        assert_eq!(
            resolver.resolve(Path::new("daily.md"), "Secret"),
            LinkResolution::Missing
        );
    }

    #[test]
    fn track_paths_stay_out_of_bare_name_resolution() {
        // `sase_blog_zettel/tracks/section/memory.md` must not steal
        // `[[memory]]` from the record, but the exact track path still
        // resolves. A non-album `tracks/` directory never counts.
        let index = NoteIndex::from_paths([
            PathBuf::from("sase_blog_zettel.md"),
            PathBuf::from("sase_blog_zettel/memory.md"),
            PathBuf::from("sase_blog_zettel/tracks/section/memory.md"),
            PathBuf::from("notes/tracks/other.md"),
        ]);
        assert!(index
            .contains(Path::new("sase_blog_zettel/tracks/section/memory.md")));
        assert_eq!(
            index.resolve(None, "memory"),
            Some(PathBuf::from("sase_blog_zettel/memory.md"))
        );
        assert_eq!(
            index.resolve(None, "sase_blog_zettel/tracks/section/memory"),
            Some(PathBuf::from("sase_blog_zettel/tracks/section/memory.md"))
        );
        // A non-album tracks dir keeps its basename entry.
        assert_eq!(
            index.resolve(None, "other"),
            Some(PathBuf::from("notes/tracks/other.md"))
        );
        // Staged tracks also stay out of the basename map.
        let base = NoteIndex::from_paths([
            PathBuf::from("eat.md"),
            PathBuf::from("eat/liked.md"),
        ]);
        let union =
            base.with_additional([PathBuf::from("eat/tracks/status/liked.md")]);
        assert!(union.contains(Path::new("eat/tracks/status/liked.md")));
        assert_eq!(
            union.resolve(None, "liked"),
            Some(PathBuf::from("eat/liked.md"))
        );
        assert_eq!(
            union.resolve(None, "eat/tracks/status/liked"),
            Some(PathBuf::from("eat/tracks/status/liked.md"))
        );
    }
}
