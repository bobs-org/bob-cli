use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

use super::{
    facts::{NoteColor, NoteFacts},
    json::HomeHueSource,
    palette::{fallback_hue, Hue},
    NoteKind,
};
use crate::native::{
    notebooks::snapshot::VaultSnapshot,
    task_root::{parse_task_root, RootRepairKind, TaskRootState},
    vault_links::{LinkResolution, NoteIndex, VaultLinkResolver},
};

const MAX_PROJECT_DEPTH: usize = 16;

pub(crate) trait HomeSource {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution;
    fn read_facts(&self, path: &Path) -> Option<NoteFacts>;
}

/// Stats backend over one already-indexed pass of the vault.
pub(crate) struct IndexedHomeSource<'a> {
    note_index: &'a NoteIndex,
    contents: IndexedContents<'a>,
}

/// Where an [`IndexedHomeSource`] reads note headers from.
enum IndexedContents<'a> {
    /// Buffers materialized up front, keyed by vault-relative path.
    Buffers(HashMap<PathBuf, &'a str>),
    /// Headers borrowed lazily from an already-loaded vault snapshot, so a
    /// caller that walks a few parent chains never copies every header.
    Snapshot(&'a VaultSnapshot),
    /// Whole notes borrowed from a planner's snapshot.
    Notes(&'a BTreeMap<PathBuf, String>),
}

impl<'a> IndexedHomeSource<'a> {
    /// Read whole notes from a planner's snapshot on demand.
    pub(crate) fn from_notes(
        note_index: &'a NoteIndex,
        notes: &'a BTreeMap<PathBuf, String>,
    ) -> Self {
        Self {
            note_index,
            contents: IndexedContents::Notes(notes),
        }
    }

    /// Borrow the `(vault-relative path, markdown buffer)` rows already
    /// materialized by the Stats index pass.
    pub(crate) fn from_buffers(
        note_index: &'a NoteIndex,
        buffers: &'a [(String, String)],
    ) -> Self {
        Self {
            note_index,
            contents: IndexedContents::Buffers(
                buffers
                    .iter()
                    .map(|(path, contents)| {
                        (PathBuf::from(path), contents.as_str())
                    })
                    .collect(),
            ),
        }
    }

    /// Read headers straight from `snapshot` on demand. Facts come from the
    /// same reconstructed headers that [`Self::from_buffers`] receives from
    /// a snapshot, so both constructors resolve identical homes; this one
    /// only skips materializing a buffer per vault note.
    pub(crate) fn from_snapshot(
        note_index: &'a NoteIndex,
        snapshot: &'a VaultSnapshot,
    ) -> Self {
        Self {
            note_index,
            contents: IndexedContents::Snapshot(snapshot),
        }
    }
}

impl HomeSource for IndexedHomeSource<'_> {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        self.note_index.resolve_detailed(Some(current), target)
    }

    fn read_facts(&self, path: &Path) -> Option<NoteFacts> {
        let contents = match &self.contents {
            IndexedContents::Buffers(buffers) => buffers.get(path).copied(),
            IndexedContents::Snapshot(snapshot) => {
                snapshot.files.get(path).map(|file| file.header.as_str())
            }
            IndexedContents::Notes(notes) => {
                notes.get(path).map(String::as_str)
            }
        };
        contents.map(NoteFacts::parse)
    }
}

/// Live-surface backend: exact path first, then the shared lazy basename
/// resolver, with frontmatter read only for notes reached by a link chain.
pub(crate) struct DiskHomeSource {
    root: PathBuf,
    links: VaultLinkResolver,
}

impl DiskHomeSource {
    pub(crate) fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            links: VaultLinkResolver::new(&root),
            root,
        }
    }
}

impl HomeSource for DiskHomeSource {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        self.links.resolve(current, target)
    }

    fn read_facts(&self, path: &Path) -> Option<NoteFacts> {
        let contents = fs::read_to_string(self.root.join(path)).ok()?;
        Some(NoteFacts::parse(&contents))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Home {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) kind: super::HomeKind,
    pub(crate) area: String,
    pub(crate) area_label: String,
    pub(crate) subarea: Option<String>,
    /// R8: the nearest area or project `color:` slot, else the top-level
    /// area stem hash. `None` for buckets, arealess homes, and grey.
    pub(crate) hue: Option<Hue>,
    /// Where `hue` came from; `None` for buckets and arealess homes
    /// without a slot.
    pub(crate) hue_source: Option<HomeHueSource>,
    /// The hue resolved for the root parent note itself (R7): the walk
    /// from the root's chain index. Equals `hue` for an area home.
    pub(crate) root_hue: Option<Hue>,
    /// Full residence chain from the linked note through its ancestors.
    pub(crate) residence_chain: Vec<String>,
    /// Root parent grouping for stats: the area the task lives in, else
    /// the nearest project marked `root: true` on the walk up to that area,
    /// else the top-level project above its project note. Buckets are their
    /// own root.
    pub(crate) root_parent: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteLint {
    pub(crate) path: String,
    pub(crate) raw: String,
    /// The frontmatter key that caused the lint (`offclock` or
    /// `offclock_types`). `None` for lints that predate key naming.
    pub(crate) key: Option<String>,
}

/// Type rules for the catalog-free effective-type walk shared by type
/// suggestions and the clock. Loaded lazily from the plan config on
/// the first list hit so the ~44 `HomeResolver::new` call sites stay
/// untouched; tests inject rules explicitly and never read the
/// developer's real config.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TypeRules {
    pub(crate) reading: Option<String>,
    pub(crate) default: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RootFieldInvalidLint {
    pub(crate) path: String,
    pub(crate) line: usize,
    pub(crate) raw: String,
    pub(crate) reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RootFieldNotRootLint {
    pub(crate) path: String,
    pub(crate) line: usize,
    pub(crate) raw: String,
    pub(crate) root: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ResolverHealth {
    pub(crate) unfiled_links: u32,
    pub(crate) ambiguous_links: u32,
    pub(crate) unresolved_links: u32,
    pub(crate) area_color_invalid: Vec<NoteLint>,
    pub(crate) note_offclock_invalid: Vec<NoteLint>,
    pub(crate) note_offclock_ignored: Vec<NoteLint>,
    pub(crate) note_offclock_shadowed: Vec<NoteLint>,
    pub(crate) root_field_invalid: Vec<RootFieldInvalidLint>,
    pub(crate) root_field_not_root: Vec<RootFieldNotRootLint>,
}

pub(crate) struct HomeResolver<S> {
    source: S,
    homes: HashMap<PathBuf, Home>,
    facts: HashMap<PathBuf, Option<NoteFacts>>,
    color_linted: BTreeSet<PathBuf>,
    offclock_invalid_linted: BTreeSet<(PathBuf, String)>,
    offclock_ignored_linted: BTreeSet<(PathBuf, String)>,
    offclock_shadowed_linted: BTreeSet<PathBuf>,
    root_invalid_linted: BTreeSet<(String, usize)>,
    root_not_root_linted: BTreeSet<(String, usize)>,
    type_rules: Option<TypeRules>,
    health: ResolverHealth,
}

impl<S: HomeSource> HomeResolver<S> {
    pub(crate) fn new(source: S) -> Self {
        Self {
            source,
            homes: HashMap::new(),
            facts: HashMap::new(),
            color_linted: BTreeSet::new(),
            offclock_invalid_linted: BTreeSet::new(),
            offclock_ignored_linted: BTreeSet::new(),
            offclock_shadowed_linted: BTreeSet::new(),
            root_invalid_linted: BTreeSet::new(),
            root_not_root_linted: BTreeSet::new(),
            type_rules: None,
            health: ResolverHealth::default(),
        }
    }

    pub(crate) fn health(&self) -> &ResolverHealth {
        &self.health
    }

    /// Explicit type rules. Commands that already hold a
    /// `PlanConfig` may inject it here instead of relying on the lazy
    /// config load. Reconcile planning always injects captured rules so
    /// a config edit cannot change decisions mid-plan.
    pub(crate) fn set_type_rules(&mut self, rules: TypeRules) {
        self.type_rules = Some(rules);
    }

    /// Type rules for the effective-type walk, loaded lazily once on
    /// the first list hit via `load_plan_config(config_path())` with
    /// `unwrap_or_default()`. Tests must inject rules and never read
    /// the developer's real config.
    pub(crate) fn type_rules(&mut self) -> TypeRules {
        if self.type_rules.is_none() {
            let plan = crate::native::config::load_plan_config(
                &crate::native::config::config_path(),
            )
            .unwrap_or_default();
            self.type_rules = Some(TypeRules {
                reading: plan.reading_theme().map(str::to_string),
                default: plan.default_type().map(str::to_string),
            });
        }
        self.type_rules.clone().expect("type rules loaded")
    }

    /// Clear derived note facts and homes after the source's snapshot has
    /// changed. Keep the source's lazy link index so a multi-item batch does
    /// not rescan the vault for every capture.
    pub(crate) fn refresh(&mut self) {
        self.homes.clear();
        self.facts.clear();
        self.color_linted.clear();
        self.offclock_invalid_linted.clear();
        self.offclock_ignored_linted.clear();
        self.offclock_shadowed_linted.clear();
        self.root_invalid_linted.clear();
        self.root_not_root_linted.clear();
        self.health = ResolverHealth::default();
    }

    pub(crate) fn source_mut(&mut self) -> &mut S {
        &mut self.source
    }

    pub(crate) fn facts(&mut self, path: &Path) -> Option<NoteFacts> {
        self.facts_for(path)
    }

    pub(crate) fn resolve_target(
        &self,
        current: &Path,
        target: &str,
    ) -> LinkResolution {
        self.source.resolve(current, target)
    }

    /// The PT13 note walk start: use a resolvable task `[root::]` target
    /// with a home, otherwise fall back to the task's residence note.
    pub(crate) fn root_walk_start(
        &mut self,
        residence_path: &Path,
        line: &str,
    ) -> Option<PathBuf> {
        let TaskRootState::Set { raw } = parse_task_root(line) else {
            return None;
        };
        match self.source.resolve(residence_path, &raw) {
            LinkResolution::Found(path) => {
                let home = self.resolve_note(&path);
                (home.key != "@unfiled").then_some(path)
            }
            LinkResolution::Ambiguous | LinkResolution::Missing => None,
        }
    }

    pub(crate) fn lint_note_offclock_invalid(
        &mut self,
        path: &Path,
        raw: &str,
        key: &str,
    ) {
        if self
            .offclock_invalid_linted
            .insert((path.to_path_buf(), key.to_string()))
        {
            self.health.note_offclock_invalid.push(NoteLint {
                path: path_string(path),
                raw: raw.to_string(),
                key: Some(key.to_string()),
            });
        }
    }

    pub(crate) fn lint_note_offclock_ignored(
        &mut self,
        path: &Path,
        raw: &str,
        key: &str,
    ) {
        if self
            .offclock_ignored_linted
            .insert((path.to_path_buf(), key.to_string()))
        {
            self.health.note_offclock_ignored.push(NoteLint {
                path: path_string(path),
                raw: raw.to_string(),
                key: Some(key.to_string()),
            });
        }
    }

    /// Stats-health-only lint for a dual-key note: `offclock:` is
    /// present but `offclock_types:` decides the clock. Never a
    /// per-capture warning.
    pub(crate) fn lint_note_offclock_shadowed(
        &mut self,
        path: &Path,
        raw: &str,
    ) {
        if self.offclock_shadowed_linted.insert(path.to_path_buf()) {
            self.health.note_offclock_shadowed.push(NoteLint {
                path: path_string(path),
                raw: raw.to_string(),
                key: Some("offclock".to_string()),
            });
        }
    }

    pub(crate) fn home_for_link(
        &mut self,
        _current: &Path,
        resolution: LinkResolution,
        block_id: &str,
    ) -> Home {
        match resolution {
            LinkResolution::Found(path) => {
                if let Some(home) = self.apply_block_root(&path, block_id) {
                    if home.key == "@unfiled" {
                        self.health.unfiled_links += 1;
                    }
                    return home;
                }
                let home = self.resolve_note(&path);
                if home.key == "@unfiled" {
                    self.health.unfiled_links += 1;
                }
                home
            }
            LinkResolution::Ambiguous => {
                self.health.ambiguous_links += 1;
                self.health.unfiled_links += 1;
                unfiled_home()
            }
            LinkResolution::Missing => {
                self.health.unresolved_links += 1;
                self.health.unfiled_links += 1;
                unfiled_home()
            }
        }
    }

    pub(crate) fn home_for_task(
        &mut self,
        path: &Path,
        line_number: usize,
        line: &str,
    ) -> Home {
        let state = parse_task_root(line);
        if let Some(home) = self.apply_root_state(path, line_number, &state) {
            return home;
        }
        self.resolve_note(path)
    }

    fn apply_block_root(
        &mut self,
        path: &Path,
        block_id: &str,
    ) -> Option<Home> {
        let fact = self
            .facts_for(path)
            .and_then(|facts| facts.task_roots.get(block_id).cloned())?;
        self.apply_root_state(path, fact.line_number, &fact.state)
    }

    fn apply_root_state(
        &mut self,
        path: &Path,
        line_number: usize,
        state: &TaskRootState,
    ) -> Option<Home> {
        match state {
            TaskRootState::None => None,
            TaskRootState::Repair { kind, raw } => {
                let reason = match kind {
                    RootRepairKind::Duplicate => "duplicate",
                    RootRepairKind::Invalid => "invalid",
                };
                self.lint_root_invalid(path, line_number, raw, reason);
                None
            }
            TaskRootState::Set { raw } => {
                match self.source.resolve(path, raw) {
                    LinkResolution::Found(target) if target == path => None,
                    LinkResolution::Found(target) => {
                        let home = self.resolve_note(&target);
                        if home.key == "@unfiled" {
                            self.lint_root_invalid(
                                path,
                                line_number,
                                raw,
                                "no_home",
                            );
                            None
                        } else {
                            if home.root_parent != path_string(&target) {
                                self.lint_root_not_root(
                                    path,
                                    line_number,
                                    raw,
                                    &home.root_parent,
                                );
                            }
                            Some(home)
                        }
                    }
                    LinkResolution::Missing => {
                        self.lint_root_invalid(
                            path,
                            line_number,
                            raw,
                            "missing",
                        );
                        None
                    }
                    LinkResolution::Ambiguous => {
                        self.lint_root_invalid(
                            path,
                            line_number,
                            raw,
                            "ambiguous",
                        );
                        None
                    }
                }
            }
        }
    }

    pub(crate) fn resolve_note(&mut self, path: &Path) -> Home {
        // Daily notes walk like any other note: without an area, project,
        // or root field, their tasks attribute as `@unfiled`.
        if let Some(home) = self.homes.get(path) {
            return home.clone();
        }

        let mut chain = Vec::<(PathBuf, NoteFacts)>::new();
        let mut visited = BTreeSet::new();
        let mut current = path.to_path_buf();
        for _ in 0..MAX_PROJECT_DEPTH {
            if !visited.insert(current.clone()) {
                break;
            }
            let Some(facts) = self.facts_for(&current) else {
                break;
            };
            let parent = facts.parent.clone();
            chain.push((current.clone(), facts));
            let Some(parent) = parent else {
                break;
            };
            match self.source.resolve(&current, &parent) {
                LinkResolution::Found(parent_path)
                    if parent_path != current =>
                {
                    current = parent_path;
                }
                _ => break,
            }
        }

        let nearest_home = chain.iter().position(|(_, facts)| {
            matches!(facts.kind, NoteKind::Area | NoteKind::Project)
        });
        let Some(nearest_home) = nearest_home else {
            let home = unfiled_at(
                chain.iter().map(|(path, _)| path_string(path)).collect(),
            );
            self.homes.insert(path.to_path_buf(), home.clone());
            return home;
        };

        // The home is the nearest area or project. The full residence
        // chain stays attached to the home for later `in:` filtering.
        let (home_path, home_facts) = &chain[nearest_home];

        let area_indices = chain
            .iter()
            .enumerate()
            .filter(|(_, (_, facts))| facts.kind == NoteKind::Area)
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let top_area_index = area_indices.last().copied();
        let top_area = top_area_index.map(|index| &chain[index].0);
        let subarea = area_indices
            .first()
            .filter(|index| Some(**index) != top_area_index)
            .map(|index| path_string(&chain[*index].0));
        let (area, area_label) = match top_area {
            Some(area_path) => (path_string(area_path), note_stem(area_path)),
            None => ("@unfiled".to_string(), "unfiled".to_string()),
        };
        // R8: every invalid `color:` on the walked area and project notes
        // lints once per path, whichever note ends up deciding the hue.
        for (note_path, facts) in &chain[nearest_home..] {
            if let (
                NoteKind::Area | NoteKind::Project,
                Some(NoteColor::Invalid(raw)),
            ) = (facts.kind, &facts.color)
            {
                self.lint_color(note_path, raw);
            }
        }
        let fallback =
            top_area.map(|area_path| fallback_hue(&note_stem(area_path)));
        let (hue, hue_source) = chain_hue(&chain[nearest_home..], fallback);

        let root_parent = match home_facts.kind {
            NoteKind::Area => path_string(home_path),
            NoteKind::Project => {
                let end = chain[nearest_home + 1..]
                    .iter()
                    .position(|(_, facts)| facts.kind == NoteKind::Area)
                    .map(|offset| nearest_home + 1 + offset)
                    .unwrap_or(chain.len());
                chain[nearest_home..end]
                    .iter()
                    .filter(|(_, facts)| facts.kind == NoteKind::Project)
                    .find(|(_, facts)| facts.root)
                    .or_else(|| {
                        chain[nearest_home..end]
                            .iter()
                            .filter(|(_, facts)| {
                                facts.kind == NoteKind::Project
                            })
                            .last()
                    })
                    .map(|(path, _)| path_string(path))
                    .unwrap_or_else(|| path_string(home_path))
            }
            NoteKind::Other => unreachable!("home kind was selected"),
        };
        // R7/R8: a root wears its own hue, which a nearer sub-project's
        // `color:` must not change.
        let root_index = chain
            .iter()
            .position(|(path, _)| path_string(path) == root_parent)
            .unwrap_or(nearest_home);
        let (root_hue, _) = chain_hue(&chain[root_index..], fallback);

        let home = Home {
            key: path_string(home_path),
            label: note_stem(home_path),
            kind: match home_facts.kind {
                NoteKind::Project => super::HomeKind::Project,
                NoteKind::Area => super::HomeKind::Area,
                NoteKind::Other => unreachable!("home kind was selected"),
            },
            area,
            area_label,
            subarea,
            hue,
            hue_source,
            root_hue,
            residence_chain: chain
                .iter()
                .map(|(path, _)| path_string(path))
                .collect(),
            root_parent,
        };

        self.homes.insert(path.to_path_buf(), home.clone());
        home
    }

    fn facts_for(&mut self, path: &Path) -> Option<NoteFacts> {
        if let Some(facts) = self.facts.get(path) {
            return facts.clone();
        }
        let facts = self.source.read_facts(path);
        self.facts.insert(path.to_path_buf(), facts.clone());
        facts
    }

    fn lint_color(&mut self, path: &Path, raw: &str) {
        if self.color_linted.insert(path.to_path_buf()) {
            self.health.area_color_invalid.push(NoteLint {
                path: path_string(path),
                raw: raw.to_string(),
                key: None,
            });
        }
    }

    fn lint_root_invalid(
        &mut self,
        path: &Path,
        line: usize,
        raw: &str,
        reason: &str,
    ) {
        let path_key = path_string(path);
        if self.root_invalid_linted.insert((path_key.clone(), line)) {
            self.health.root_field_invalid.push(RootFieldInvalidLint {
                path: path_key,
                line,
                raw: raw.to_string(),
                reason: reason.to_string(),
            });
        }
    }

    fn lint_root_not_root(
        &mut self,
        path: &Path,
        line: usize,
        raw: &str,
        root: &str,
    ) {
        let path_key = path_string(path);
        if self.root_not_root_linted.insert((path_key.clone(), line)) {
            self.health.root_field_not_root.push(RootFieldNotRootLint {
                path: path_key,
                line,
                raw: raw.to_string(),
                root: root.to_string(),
            });
        }
    }
}

/// R8: the first valid `color:` slot on `chain`'s area and project notes,
/// nearest first, else `fallback` (the top-level area stem hash). Daily,
/// reference, `done/`, and other non-home notes never count; invalid
/// values inherit.
fn chain_hue(
    chain: &[(PathBuf, NoteFacts)],
    fallback: Option<Hue>,
) -> (Option<Hue>, Option<HomeHueSource>) {
    for (_, facts) in chain {
        if !matches!(facts.kind, NoteKind::Area | NoteKind::Project) {
            continue;
        }
        match facts.color {
            Some(NoteColor::Hue(hue)) => {
                return (Some(hue), Some(HomeHueSource::Color));
            }
            Some(NoteColor::Grey) => return (None, Some(HomeHueSource::Muted)),
            Some(NoteColor::Invalid(_)) | None => {}
        }
    }
    (fallback, fallback.map(|_| HomeHueSource::Hash))
}

pub(crate) fn path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn note_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .to_lowercase()
}

/// The lowercase label of a root parent (R7): the note stem for a real root,
/// `unfiled` / `unlinked` for the reserved buckets.
pub(crate) fn root_label(root_parent: &str) -> String {
    match root_parent.strip_prefix('@') {
        Some(bucket) => bucket.to_lowercase(),
        None => note_stem(Path::new(root_parent)),
    }
}

pub(crate) fn unfiled_home() -> Home {
    unfiled_at(Vec::new())
}

fn unfiled_at(residence_chain: Vec<String>) -> Home {
    Home {
        key: "@unfiled".to_string(),
        label: "unfiled".to_string(),
        kind: super::HomeKind::Bucket,
        area: "@unfiled".to_string(),
        area_label: "unfiled".to_string(),
        subarea: None,
        hue: None,
        hue_source: None,
        root_hue: None,
        residence_chain,
        root_parent: "@unfiled".to_string(),
    }
}

pub(crate) fn unlinked_home() -> Home {
    Home {
        key: "@unlinked".to_string(),
        label: "unlinked".to_string(),
        kind: super::HomeKind::Bucket,
        area: "@unlinked".to_string(),
        area_label: "unlinked".to_string(),
        subarea: None,
        hue: None,
        hue_source: None,
        root_hue: None,
        residence_chain: Vec::new(),
        root_parent: "@unlinked".to_string(),
    }
}
