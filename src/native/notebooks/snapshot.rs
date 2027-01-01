//! Disk loading and in-memory overlays for the notebook scanner.
//!
//! One sorted discovery pass indexes every included note, reads its
//! frontmatter facts, and retains original bytes for notebooks, areas, albums,
//! projects, and the exact vault root (the catalogs and records
//! indexes read or rewrite).
//! Analysis then runs on the snapshot alone, so a caller can overlay staged
//! files (a new notebook, a changed host) and plan catalogs without touching
//! the filesystem.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde::{Deserialize, Serialize};

use crate::native::{
    albums::{parse_album_declaration, AlbumDeclaration},
    projects::{
        frontmatter_has_type, frontmatter_is_idea_note, frontmatter_type_names,
        frontmatter_value, is_excluded_directory, is_markdown_file,
        parse_frontmatter, project_name_aliases, ProjectStatus,
    },
    records::schema::RecordDiagnostic,
    vault_cache::{self, CacheError, CacheWrite},
    vault_links::NoteIndex,
};

pub(crate) const SNAPSHOT_NAMESPACE: &str = "snapshot-facts";
const SNAPSHOT_SCHEMA: u32 = 3;
const SNAPSHOT_INPUT: &[u8] = b"snapshot-facts-v3";

fn snapshot_input_fingerprint() -> Vec<u8> {
    let stem = crate::native::vault_root::stem().as_bytes();
    let mut input = Vec::with_capacity(SNAPSHOT_INPUT.len() + 1 + stem.len());
    input.extend_from_slice(SNAPSHOT_INPUT);
    input.push(0);
    input.extend_from_slice(stem);
    input
}

/// Note-local facts cached per file. Cross-note classification (the
/// whole-vault `record_ids` set) is rebuilt after loading, so an album noun
/// change reclassifies unchanged record notes without re-reading them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct SnapshotFileFact {
    pub(crate) header: String,
    pub(crate) retained_body: Option<String>,
    pub(crate) parent_raw: Option<String>,
    pub(crate) parent_line: Option<usize>,
    pub(crate) parent_count: usize,
    pub(crate) summary_raw: Option<String>,
    pub(crate) aliases_first: Option<String>,
    pub(crate) project_status: ProjectStatus,
    pub(crate) project_name_aliases: Vec<String>,
    pub(crate) project_alias_warnings: Vec<String>,
    pub(crate) type_names: Vec<String>,
    pub(crate) has_album: bool,
    pub(crate) has_area: bool,
    pub(crate) has_project: bool,
    pub(crate) project_terminal: bool,
    pub(crate) has_notebook: bool,
    pub(crate) has_record: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct NoteFactsLite {
    pub(crate) relative: PathBuf,
    pub(crate) relative_slash: String,
    pub(crate) stem: String,
    pub(crate) kind: LiteKind,
    pub(crate) has_area: bool,
    pub(crate) has_project: bool,
    pub(crate) has_notebook: bool,
    pub(crate) project_status: ProjectStatus,
    pub(crate) project_name_aliases: Vec<String>,
    pub(crate) project_alias_warnings: Vec<String>,
    pub(crate) parent_raw: Option<String>,
    pub(crate) parent_line: Option<usize>,
    pub(crate) parent_count: usize,
    pub(crate) summary_raw: Option<String>,
    pub(crate) aliases_first: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiteKind {
    Area,
    Project { terminal: bool },
    Notebook,
    Prose,
    Album,
    Ref,
    RecordInstance,
    Other,
    Untyped,
}

/// One indexed note: its facts, the minimal frontmatter header the home
/// resolver parses, and the original bytes for notebooks, areas, and
/// projects.
#[derive(Debug, Clone)]
pub(crate) struct SnapshotFile {
    pub(crate) lite: NoteFactsLite,
    pub(crate) header: String,
    pub(crate) contents: Option<String>,
}

/// Everything one analysis pass reads, detached from the filesystem.
#[derive(Debug, Clone)]
pub(crate) struct VaultSnapshot {
    /// Every discovered included path, readable or not, for link indexing.
    pub(crate) discovered: BTreeSet<PathBuf>,
    index: OnceLock<NoteIndex>,
    pub(crate) files: BTreeMap<PathBuf, SnapshotFile>,
    pub(crate) record_ids: BTreeSet<String>,
    /// Parsed album claims and schema findings are independent of filesystem
    /// errors, so a broken declaration never turns a readable vault partial.
    pub(crate) album_declarations: BTreeMap<PathBuf, AlbumDeclaration>,
    #[allow(dead_code)] // Consumed by album diagnostics and report adapters.
    pub(crate) album_schema_diagnostics: Vec<RecordDiagnostic>,
    /// Failures from discovery or reads. A snapshot with I/O errors is a
    /// partial view: writers must refuse to plan from it.
    pub(crate) io_errors: Vec<String>,
}

/// One walk for a question's task lookup and the album snapshot. Task
/// readers include upper-case extensions but skip hidden directories.
/// On a traversal error the task reader runs its own strict walk so it
/// reports exactly the same failures as other task commands.
pub(crate) struct FilingInventory {
    paths: Vec<PathBuf>,
    errors: Vec<String>,
    live: Option<NoteIndex>,
    shared: bool,
}

impl FilingInventory {
    pub(crate) fn discover(root: &Path) -> Self {
        let mut paths = Vec::new();
        let mut errors = Vec::new();
        collect_markdown(
            root,
            root,
            &mut paths,
            &mut errors,
            vault_cache::markdown_file,
        );
        paths.sort();
        paths.dedup();
        let live = errors.is_empty().then(|| {
            NoteIndex::from_paths(
                paths
                    .iter()
                    .filter(|path| {
                        !path.parent().is_some_and(|parent| {
                            parent.iter().any(|part| {
                                part.to_str()
                                    .is_some_and(|name| name.starts_with('.'))
                            })
                        })
                    })
                    .cloned(),
            )
        });
        let count = paths.len();
        paths.retain(|path| is_markdown_file(path));
        let shared = count == paths.len()
            && live
                .as_ref()
                .is_some_and(|index| index.relative_paths().count() == count);
        Self {
            paths,
            errors,
            live,
            shared,
        }
    }

    pub(crate) fn live(&self) -> Option<&NoteIndex> {
        self.live.as_ref()
    }

    pub(crate) fn load(self, root: &Path) -> VaultSnapshot {
        let snapshot = VaultSnapshot::load_paths(
            root,
            self.paths,
            self.errors,
            CacheWrite::ColdOnly,
        );
        if self.shared
            && let Some(index) = self.live
        {
            let _ = snapshot.index.set(index);
        }
        snapshot
    }
}

impl VaultSnapshot {
    /// One sorted vault walk plus cached per-note facts.
    ///
    /// Discovery stays fresh on every load; per-file frontmatter facts and
    /// retained bodies come from the shared vault cache when the file is
    /// unchanged. Album declarations and role classification are rebuilt
    /// from current inputs after loading, so an album-only edit
    /// reclassifies unchanged record notes.
    pub(crate) fn load(bob_dir: &Path) -> Self {
        Self::load_with_cache_policy(bob_dir, CacheWrite::Refresh)
    }

    /// Load for a read-only surface such as shell completion. A valid cache
    /// can still accelerate the scan, but misses never write it.
    pub(crate) fn load_read_only(bob_dir: &Path) -> Self {
        Self::load_with_cache_policy(bob_dir, CacheWrite::ReadOnly)
    }

    fn load_with_cache_policy(bob_dir: &Path, policy: CacheWrite) -> Self {
        let mut relative_paths: Vec<PathBuf> = Vec::new();
        let mut io_errors = Vec::new();
        collect_markdown(
            bob_dir,
            bob_dir,
            &mut relative_paths,
            &mut io_errors,
            is_markdown_file,
        );
        relative_paths.sort();
        relative_paths.dedup();

        Self::load_paths(bob_dir, relative_paths, io_errors, policy)
    }

    fn load_paths(
        bob_dir: &Path,
        relative_paths: Vec<PathBuf>,
        mut io_errors: Vec<String>,
        policy: CacheWrite,
    ) -> Self {
        let absolute_paths: Vec<PathBuf> = relative_paths
            .iter()
            .map(|relative| bob_dir.join(relative))
            .collect();
        let snapshot_input = snapshot_input_fingerprint();
        let load_facts = vault_cache::load_namespace_with_policy(
            bob_dir,
            &absolute_paths,
            SNAPSHOT_NAMESPACE,
            SNAPSHOT_SCHEMA,
            &snapshot_input,
            policy,
            parse_snapshot_fact,
        );
        let (facts_by_path, cache_errors) =
            load_facts.unwrap_or_else(|error| {
                // Only the hardcoded namespace validation can fail here.
                // Fall back to an empty fact set and surface the diagnostic
                // as an I/O error rather than aborting the snapshot.
                (BTreeMap::new(), vec![error])
            });
        for error in cache_errors {
            let slash = error
                .path
                .strip_prefix(bob_dir)
                .map(display_slash)
                .unwrap_or_else(|_| {
                    error.path.to_string_lossy().replace('\\', "/")
                });
            io_errors
                .push(format!("{slash}: failed to read file: {}", error.error));
        }

        let mut facts: BTreeMap<PathBuf, SnapshotFileFact> = BTreeMap::new();
        for (relative_slash, mut fact_vec) in facts_by_path {
            if fact_vec.len() == 1
                && let Some(fact) = fact_vec.pop()
            {
                facts.insert(PathBuf::from(relative_slash), fact);
            }
        }
        let mut snapshot = Self {
            discovered: relative_paths.into_iter().collect(),
            index: OnceLock::new(),
            files: BTreeMap::new(),
            record_ids: BTreeSet::new(),
            album_declarations: BTreeMap::new(),
            album_schema_diagnostics: Vec::new(),
            io_errors,
        };
        snapshot.rebuild_from_facts(facts);
        snapshot
    }

    /// This snapshot with staged `(vault-relative path, contents)` files
    /// added or replaced, as if they had already been written.
    pub(crate) fn with_overlay(
        &self,
        staged: impl IntoIterator<Item = (PathBuf, String)>,
    ) -> Self {
        let mut next = self.clone();
        next.index = OnceLock::new();
        let mut contents_by_path = next
            .files
            .iter()
            .filter_map(|(path, file)| {
                file.contents
                    .as_ref()
                    .map(|contents| (path.clone(), contents.clone()))
            })
            .collect::<BTreeMap<_, _>>();
        for (relative, contents) in staged {
            next.discovered.insert(relative.clone());
            contents_by_path.insert(relative, contents);
        }
        // Headers for non-album files are sufficient for classification;
        // retain their prior body state while declarations are reparsed.
        for (relative, file) in &next.files {
            if file.contents.is_none() {
                contents_by_path
                    .entry(relative.clone())
                    .or_insert_with(|| file.header.clone());
            }
        }
        next.rebuild_classification(contents_by_path);
        next
    }

    pub(crate) fn index(&self) -> NoteIndex {
        self.index
            .get_or_init(|| {
                NoteIndex::from_paths(self.discovered.iter().cloned())
            })
            .clone()
    }

    /// Original bytes for a retained note (notebook, area, album, project, or
    /// idea note).
    pub(crate) fn contents(&self, relative: &Path) -> Option<&str> {
        self.files
            .get(relative)
            .and_then(|file| file.contents.as_deref())
    }

    /// Text sufficient for notebook route policy. Notebook, area, and project
    /// notes retain their body; other notes need only the parsed header to
    /// decide that they are not a notebook owner.
    pub(crate) fn policy_source(&self, relative: &Path) -> Option<&str> {
        let file = self.files.get(relative)?;
        Some(file.contents.as_deref().unwrap_or(&file.header))
    }

    /// A snapshot over already-read buffers (for example frontmatter
    /// prefixes) without touching the filesystem. Paths in `discovered`
    /// without a buffer stay discovered but unclassified, mirroring
    /// unreadable files in [`Self::load`].
    pub(crate) fn from_prefixes(
        discovered: BTreeSet<PathBuf>,
        contents_by_path: BTreeMap<PathBuf, String>,
    ) -> Self {
        let mut snapshot = Self {
            discovered,
            index: OnceLock::new(),
            files: BTreeMap::new(),
            record_ids: BTreeSet::new(),
            album_declarations: BTreeMap::new(),
            album_schema_diagnostics: Vec::new(),
            io_errors: Vec::new(),
        };
        snapshot.rebuild_classification(contents_by_path);
        snapshot
    }

    /// Whether any discovered path equals `relative` ignoring ASCII case.
    pub(crate) fn contains_ignore_case(&self, relative: &Path) -> bool {
        let wanted = display_slash(relative).to_lowercase();
        self.discovered
            .iter()
            .any(|path| display_slash(path).to_lowercase() == wanted)
    }

    fn rebuild_classification(
        &mut self,
        contents_by_path: BTreeMap<PathBuf, String>,
    ) {
        let mut facts = BTreeMap::new();
        for (relative, contents) in &contents_by_path {
            facts
                .insert(relative.clone(), parse_local_fact(relative, contents));
        }
        self.rebuild_from_facts(facts);
    }

    /// Rebuild album claims and role classification from cached or freshly
    /// parsed note-local facts. Album declarations are reparsed from the
    /// retained bodies of album notes (their full contents are part of the
    /// cached facts), so the whole-vault `record_ids` set is always current.
    /// Overlays never publish: they build an in-memory snapshot only.
    fn rebuild_from_facts(
        &mut self,
        facts: BTreeMap<PathBuf, SnapshotFileFact>,
    ) {
        let mut declarations = BTreeMap::new();
        let mut schema_diagnostics = Vec::new();
        for (path, fact) in &facts {
            if !fact.has_album {
                continue;
            }
            let Some(body) = fact.retained_body.as_deref() else {
                continue;
            };
            if let Some(declaration) = parse_album_declaration(path, body) {
                if let Some(diagnostic) = declaration.schema_diagnostic.clone()
                {
                    schema_diagnostics.push(diagnostic);
                }
                declarations.insert(path.clone(), declaration);
            }
        }
        self.record_ids.clear();
        self.record_ids.extend(
            declarations
                .values()
                .filter_map(|declaration| declaration.noun_claim.clone()),
        );
        self.album_declarations = declarations;
        self.album_schema_diagnostics = schema_diagnostics;

        // Preserve unreadable paths in `discovered`; every readable file is
        // reconstructed from its cached header or full retained body with
        // the new album claims. This also removes stale classifications on
        // overlays.
        self.files = facts
            .into_iter()
            .filter(|(path, _)| self.discovered.contains(path))
            .map(|(path, fact)| {
                let file =
                    SnapshotFile::from_fact(&path, fact, &self.record_ids);
                (path, file)
            })
            .collect();
    }
}

fn parse_snapshot_fact(
    path: &Path,
    relative: &str,
    bytes: &[u8],
) -> Result<Vec<SnapshotFileFact>, CacheError> {
    let contents = std::str::from_utf8(bytes).map_err(|error| {
        CacheError::new(path, io::Error::new(io::ErrorKind::InvalidData, error))
    })?;
    Ok(vec![parse_local_fact(Path::new(relative), contents)])
}

/// Parse note-local facts from one file's bytes. No cross-note inputs are
/// consulted: classification waits for the whole-vault `record_ids` set.
pub(crate) fn parse_local_fact(
    relative: &Path,
    contents: &str,
) -> SnapshotFileFact {
    let is_vault_root =
        crate::native::vault_root::is_vault_root_path(&display_slash(relative));
    let Some(frontmatter) = parse_frontmatter(contents) else {
        return SnapshotFileFact {
            header: "---\n---\n".to_string(),
            retained_body: is_vault_root.then(|| contents.to_string()),
            parent_raw: None,
            parent_line: None,
            parent_count: 0,
            summary_raw: None,
            aliases_first: None,
            project_status: ProjectStatus::Wip,
            project_name_aliases: Vec::new(),
            project_alias_warnings: Vec::new(),
            type_names: Vec::new(),
            has_album: false,
            has_area: false,
            has_project: false,
            project_terminal: false,
            has_notebook: false,
            has_record: false,
        };
    };
    let has_album = frontmatter_has_type(&frontmatter, "[[album]]");
    let has_area = frontmatter_has_type(&frontmatter, "[[area]]");
    let has_project = frontmatter_has_type(&frontmatter, "[[project]]");
    let has_notebook = frontmatter_has_type(&frontmatter, "[[notebook]]");
    let has_record = frontmatter_has_type(&frontmatter, "[[record]]");
    let type_names = frontmatter_type_names(&frontmatter);
    let project_terminal = crate::native::projects::ProjectStatus::parse(
        frontmatter_value(&frontmatter, "status"),
    )
    .is_terminal();
    let project_status =
        ProjectStatus::parse(frontmatter_value(&frontmatter, "status"));
    let (project_name_aliases, project_alias_warnings) =
        project_name_aliases(&frontmatter);
    let (parent_raw, parent_line, parent_count) = parent_info(&frontmatter);
    let summary_raw =
        frontmatter_value(&frontmatter, "summary").map(str::to_string);
    let aliases_first = first_alias(contents);
    let header = reconstruct_header(&frontmatter);
    let retain = is_vault_root
        || (!has_album && has_area)
        || (!has_album && has_project)
        || has_album
        || (!has_album && has_notebook)
        || frontmatter_is_idea_note(&frontmatter);
    SnapshotFileFact {
        header,
        retained_body: retain.then(|| contents.to_string()),
        parent_raw,
        parent_line,
        parent_count,
        summary_raw,
        aliases_first,
        project_status,
        project_name_aliases,
        project_alias_warnings,
        type_names,
        has_album,
        has_area,
        has_project,
        project_terminal,
        has_notebook,
        has_record,
    }
}

/// Rebuild one note's role classification from cached facts and the current
/// whole-vault `record_ids` set, without reparsing frontmatter, so
/// album-only edits reclassify unchanged notes.
pub(crate) fn kind_from_fact(
    fact: &SnapshotFileFact,
    record_ids: &BTreeSet<String>,
) -> LiteKind {
    if !fact.has_album && fact.has_area {
        return LiteKind::Area;
    }
    if !fact.has_album && fact.has_project {
        return LiteKind::Project {
            terminal: fact.project_terminal,
        };
    }
    if fact.has_album {
        return LiteKind::Album;
    }
    if !fact.has_album && fact.has_notebook {
        return LiteKind::Notebook;
    }
    if !fact.has_album
        && fact
            .type_names
            .iter()
            .any(|name| name == "prose" || name == "article")
    {
        return LiteKind::Prose;
    }
    if fact.type_names.iter().any(|name| name == "ref") {
        return LiteKind::Ref;
    }
    if fact.has_record
        || fact.type_names.iter().any(|name| record_ids.contains(name))
    {
        return LiteKind::RecordInstance;
    }
    if fact.type_names.is_empty() {
        return LiteKind::Untyped;
    }
    LiteKind::Other
}

impl SnapshotFile {
    fn from_fact(
        relative: &Path,
        fact: SnapshotFileFact,
        record_ids: &BTreeSet<String>,
    ) -> Self {
        let slash = display_slash(relative);
        let stem = stem_of(relative);
        let kind = kind_from_fact(&fact, record_ids);
        Self {
            lite: NoteFactsLite {
                relative: relative.to_path_buf(),
                relative_slash: slash,
                stem,
                kind,
                has_area: fact.has_area,
                has_project: fact.has_project,
                has_notebook: fact.has_notebook,
                project_status: fact.project_status,
                project_name_aliases: fact.project_name_aliases,
                project_alias_warnings: fact.project_alias_warnings,
                parent_raw: fact.parent_raw,
                parent_line: fact.parent_line,
                parent_count: fact.parent_count,
                summary_raw: fact.summary_raw,
                aliases_first: fact.aliases_first,
            },
            header: fact.header,
            contents: fact.retained_body,
        }
    }
}

fn collect_markdown(
    root: &Path,
    directory: &Path,
    out: &mut Vec<PathBuf>,
    io_errors: &mut Vec<String>,
    include: fn(&Path) -> bool,
) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries.collect::<Result<Vec<_>, _>>(),
        Err(error) => {
            io_errors.push(format!(
                "{}: failed to read directory: {error}",
                display_slash(&relative_or(root, directory))
            ));
            return;
        }
    };
    let Ok(mut entries) = entries else {
        io_errors.push(format!(
            "{}: failed to read directory entries",
            display_slash(&relative_or(root, directory))
        ));
        return;
    };
    entries.sort_by_cached_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                io_errors.push(format!(
                    "{}: failed to inspect path: {error}",
                    display_slash(&relative_or(root, &path))
                ));
                continue;
            }
        };
        if file_type.is_dir() {
            if is_excluded_directory(&path)
                || crate::native::done_archive::skip_archive_directory(
                    root, &path,
                )
            {
                continue;
            }
            // Tracks are bob-owned projections under `<album>/tracks/`;
            // notebook snapshots never descend into them.
            if let Ok(relative_dir) = path.strip_prefix(root)
                && crate::native::albums::tracks::is_album_tracks_dir_in_vault(
                    root,
                    relative_dir,
                )
            {
                continue;
            }
            // `_templates/` is already excluded via ALWAYS_EXCLUDED, but
            // keep the explicit guard for the notebook contract.
            if path.file_name().and_then(|name| name.to_str())
                == Some("_templates")
            {
                continue;
            }
            collect_markdown(root, &path, out, io_errors, include);
            continue;
        }
        if file_type.is_file() && include(&path) {
            let relative = relative_or(root, &path);
            if crate::native::albums::tracks::is_album_tracks_path_in_vault(
                root, &relative,
            ) {
                continue;
            }
            out.push(relative);
        }
    }
}

pub(super) fn relative_or(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

pub(crate) fn display_slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub(super) fn stem_of(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .to_string()
}

pub(super) fn stem_of_path_str(value: &str) -> String {
    let trimmed = value.trim();
    let without_suffix = trimmed
        .strip_suffix(".md")
        .or_else(|| trimmed.strip_suffix(".MD"))
        .unwrap_or(trimmed);
    Path::new(without_suffix)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| without_suffix.to_string())
}

pub(super) fn parent_info(
    frontmatter: &crate::native::projects::Frontmatter<'_>,
) -> (Option<String>, Option<usize>, usize) {
    let mut count = 0;
    let mut first_raw = None;
    let mut first_line = None;
    for (index, line) in frontmatter.lines.iter().enumerate() {
        // Frontmatter lines are 2-based (line 1 is `---`).
        let number = index + 2;
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let Some(value) = line.strip_prefix("parent:") else {
            continue;
        };
        count += 1;
        if first_raw.is_none() {
            first_raw = Some(value.trim().to_string());
            first_line = Some(number);
        }
    }
    (
        first_raw.filter(|value| !value.is_empty()),
        first_line,
        count,
    )
}

pub(super) fn reconstruct_header(
    frontmatter: &crate::native::projects::Frontmatter<'_>,
) -> String {
    let mut header = String::from("---\n");
    for line in &frontmatter.lines {
        header.push_str(line);
        header.push('\n');
    }
    header.push_str("---\n");
    header
}

pub(crate) fn first_alias(contents: &str) -> Option<String> {
    let start = contents.find("---")?;
    let rest = &contents[start + 3..];
    let end = rest.find("---")?;
    let block = &rest[..end];
    let parsed: serde_yaml::Value = serde_yaml::from_str(block).ok()?;
    let mapping = parsed.as_mapping()?;
    let key = serde_yaml::Value::String("aliases".to_string());
    let value = mapping.get(&key)?;
    match value {
        serde_yaml::Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        serde_yaml::Value::Sequence(items) => items.iter().find_map(|item| {
            item.as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn filing_shares_discovery_but_respects_each_readers_paths() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for path in [
            "work.md",
            "upper.MD",
            "notes/.hidden/a.md",
            "done/work.md",
            "_templates/b.md",
            "work/tracks/x.md",
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "# A").unwrap();
        }
        let inventory = FilingInventory::discover(root);
        let tasks = crate::native::agents::requests::live_notes(root).unwrap();
        let expected = NoteIndex::from_paths(
            tasks
                .iter()
                .map(|path| path.strip_prefix(root).unwrap().to_owned()),
        );
        assert_eq!(inventory.live(), Some(&expected));
        let snapshot = inventory.load(root);
        assert_eq!(
            snapshot.index(),
            VaultSnapshot::load_read_only(root).index()
        );
        let next =
            snapshot.with_overlay([(PathBuf::from("added.md"), String::new())]);
        assert!(next.index().contains(Path::new("added.md")));
        assert!(!snapshot.index().contains(Path::new("added.md")));
    }

    #[test]
    fn filing_fills_a_cold_cache_and_reads_edits_without_rewriting_it() {
        let vault = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let _env = crate::native::env::TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache.path().as_os_str())),
            ("BOB_NO_CACHE", None),
        ]);
        let root = vault.path();
        let note = Path::new("work.md");
        let kind = || {
            let snapshot = FilingInventory::discover(root).load(root);
            snapshot.files[note].lite.kind
        };
        let file = || {
            let vaults = cache.path().join("bob-cli/vault-cache");
            let dir = fs::read_dir(vaults).ok()?.next()?.ok()?.path();
            Some(dir.join(format!("{SNAPSHOT_NAMESPACE}.json")))
        };
        let cached = || fs::read(file()?).ok();
        // A load skips its write while another test holds the lock that
        // admits cache writes, so load until the cache is filled.
        let fill = |expected: LiteKind| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                assert_eq!(kind(), expected);
                match cached() {
                    Some(bytes) if bytes != b"invalid" => return bytes,
                    _ => assert!(Instant::now() < deadline, "no cache"),
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        fs::write(root.join(note), "# One").unwrap();
        let cold = fill(LiteKind::Untyped);
        fs::write(root.join(note), "---\ntype: \"[[area]]\"\n---\n# Two")
            .unwrap();
        assert_eq!(kind(), LiteKind::Area);
        assert_eq!(cached().unwrap(), cold);
        fs::write(file().unwrap(), "invalid").unwrap();
        fill(LiteKind::Area);
    }

    #[test]
    fn flipping_only_vault_root_updates_retained_body_across_warm_loads() {
        let vault = tempfile::tempdir().expect("vault");
        let cache = tempfile::tempdir().expect("cache");
        let _env = crate::native::env::TestEnvGuard::set(&[(
            "XDG_CACHE_HOME",
            Some(cache.path().as_os_str()),
        )]);
        fs::write(vault.path().join("root.md"), "# Root\n").unwrap();
        fs::write(vault.path().join("life.md"), "# Life\n").unwrap();

        let root_rw = VaultSnapshot::load(vault.path());
        assert_eq!(root_rw.contents(Path::new("root.md")), Some("# Root\n"));
        assert_eq!(root_rw.contents(Path::new("life.md")), None);
        let root_ro = VaultSnapshot::load_read_only(vault.path());
        assert_eq!(root_ro.contents(Path::new("root.md")), Some("# Root\n"));
        assert_eq!(root_ro.contents(Path::new("life.md")), None);

        {
            let _life =
                crate::native::vault_root::TestVaultRootGuard::set("life");
            // Read-only load against a cache warmed under `root` must miss
            // on the augmented SNAPSHOT_INPUT and retain `life.md` live.
            let life_ro = VaultSnapshot::load_read_only(vault.path());
            assert_eq!(
                life_ro.contents(Path::new("life.md")),
                Some("# Life\n")
            );
            assert_eq!(life_ro.contents(Path::new("root.md")), None);

            let life_rw = VaultSnapshot::load(vault.path());
            assert_eq!(
                life_rw.contents(Path::new("life.md")),
                Some("# Life\n")
            );
            assert_eq!(life_rw.contents(Path::new("root.md")), None);
        }

        let back_ro = VaultSnapshot::load_read_only(vault.path());
        assert_eq!(back_ro.contents(Path::new("root.md")), Some("# Root\n"));
        assert_eq!(back_ro.contents(Path::new("life.md")), None);
    }
}
