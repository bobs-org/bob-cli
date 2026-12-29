//! Root-field validation, root order, and completion over a vault snapshot.
//!
//! A `values: root` field links to a **root parent**: an area, or a project
//! that groups its own work (`docs/pomodoro-homes.md`, R2). Whether a note
//! is its own root is decided by [`validate_root_with`], the same test
//! `[root::]` fields and calendar roots use. This module only adds what a
//! stored record needs on top: inboxes and the vault root are never valid.
//!
//! [`RootOutline`] is the one place that knows root order and which root a
//! stored link counts for. Walks, records indexes, Area Card slices, menus,
//! and printed albums all read it.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::native::{
    areas::{AreaGraph, AreaNode},
    gcal::root::validate_root_with,
    notebooks::{
        scan,
        snapshot::{LiteKind, VaultSnapshot},
    },
    pomodoro_homes::{path_string, Home, HomeResolver, IndexedHomeSource},
    records::schema::{
        FieldKind, RecordDiagnostic, RecordDiagnosticCode, RecordField,
        RecordType,
    },
    task_complete::successors::is_inbox_note,
    vault_links::{LinkResolution, NoteIndex},
    vault_root,
};

use super::area::{
    area_breadcrumb, area_outline_preorder, link_target, lite_kind_label,
    stem_of, AreaCandidate, AreaContext,
};

pub(crate) const ROOT_FIELD: &str = "root";

pub(crate) fn field_is_identity_root(field: &RecordField) -> bool {
    field.key == ROOT_FIELD
        && matches!(field.kind, FieldKind::Root)
        && field.required
        && !field.list
        && field.default.is_none()
}

pub(crate) fn has_identity_root(record_type: &RecordType) -> bool {
    record_type.fields.iter().any(field_is_identity_root)
}

pub(crate) fn root_field_count(record_type: &RecordType) -> usize {
    record_type
        .fields
        .iter()
        .filter(|field| matches!(field.kind, FieldKind::Root))
        .count()
}

const PICK: &str = "pick an area or a root project";

/// Why a link is not a usable root.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RootProblem {
    Missing { stem: String },
    Ambiguous { stem: String },
    AmbiguousTitle { title: String },
    Inbox { stem: String },
    VaultRoot,
    OtherNote { stem: String, kind: &'static str },
    SubProject { stem: String, root: String },
}

impl RootProblem {
    fn code(&self) -> RecordDiagnosticCode {
        match self {
            Self::Missing { .. }
            | Self::Ambiguous { .. }
            | Self::AmbiguousTitle { .. } => RecordDiagnosticCode::RootMissing,
            Self::Inbox { .. } => RecordDiagnosticCode::RootInboxForbidden,
            Self::VaultRoot | Self::OtherNote { .. } => {
                RecordDiagnosticCode::RootInvalid
            }
            Self::SubProject { .. } => RecordDiagnosticCode::RootNotRoot,
        }
    }

    fn message(&self) -> String {
        match self {
            Self::Missing { stem } => {
                format!("no note is named {stem:?} — {PICK}")
            }
            Self::Ambiguous { stem } => format!(
                "two or more notes are named {stem:?} — write the note's vault path"
            ),
            Self::AmbiguousTitle { title } => format!(
                "two or more roots are titled {title:?} — write the note's name"
            ),
            Self::Inbox { stem } => {
                format!("{stem} is an inbox note — {PICK}")
            }
            Self::VaultRoot => {
                format!(
                    "{} is the vault root, not an area — {PICK}",
                    vault_root::path()
                )
            }
            Self::OtherNote { stem, kind } => {
                let article = if kind.starts_with(['a', 'e', 'i', 'o', 'u']) {
                    "an"
                } else {
                    "a"
                };
                format!("{stem} is {article} {kind} — {PICK}")
            }
            Self::SubProject { stem, root } => format!(
                "{stem} is a sub-project — use its root [[{root}]], or set `root: true` on {stem}"
            ),
        }
    }
}

/// Check one stored or typed link against the root rule.
pub(super) fn validate_root_link(
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    field: &RecordField,
    link: &str,
) -> Result<(), RecordDiagnostic> {
    let target = link_target(link);
    let stem = stem_of(&target);
    let mut resolver = resolver(snapshot, index);
    let checked = match index.resolve_detailed(None, &target) {
        LinkResolution::Found(path) => {
            check_root_note(snapshot, index, &mut resolver, &path)
        }
        LinkResolution::Ambiguous => Err(RootProblem::Ambiguous { stem }),
        LinkResolution::Missing => Err(RootProblem::Missing { stem }),
    };
    checked.map_err(|problem| {
        RecordDiagnostic::value(field, problem.code(), problem.message())
    })
}

/// The root that work at `home` groups under, when a record can store it.
/// Otherwise one sentence says why not. `contents` reads a note.
///
/// A home's root parent is its own root by definition, so only what a record
/// needs on top is left to check.
pub(crate) fn storable_root(
    home: &Home,
    index: &NoteIndex,
    contents: impl FnOnce(&Path) -> Option<String>,
) -> Result<PathBuf, String> {
    if home.key.starts_with('@') {
        return Err(format!("the note is in no area or project — {PICK}"));
    }
    let path = PathBuf::from(&home.root_parent);
    let stem = stem_of(&home.root_parent);
    if vault_root::is_vault_root_path(&home.root_parent) {
        return Err(RootProblem::VaultRoot.message());
    }
    match contents(&path) {
        None => Err(RootProblem::Missing { stem }.message()),
        Some(text) if is_inbox_note(&path, &text, index) => {
            Err(RootProblem::Inbox { stem }.message())
        }
        Some(_) => Ok(path),
    }
}

/// An area or project that a record names as its root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RootNote {
    pub(crate) path: PathBuf,
    /// The value a record stores, such as `[[dev]]`.
    pub(crate) link: String,
    pub(crate) title: String,
}

impl RootNote {
    pub(super) fn at(
        snapshot: &VaultSnapshot,
        index: &NoteIndex,
        path: &Path,
    ) -> Self {
        Self {
            path: path.to_path_buf(),
            link: format!("[[{}]]", scan::link_destination(index, path)),
            title: note_title(snapshot, path),
        }
    }
}

/// The root that a typed `name` means: a note's name, path, or link, or else
/// the title of one root in `outline`.
pub(super) fn find_root(
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    outline: &RootOutline,
    field: &RecordField,
    name: &str,
) -> Result<RootNote, RecordDiagnostic> {
    let target = link_target(name);
    let stem = stem_of(&target);
    let found = match index.resolve_detailed(None, &target) {
        LinkResolution::Found(path) => {
            let mut resolver = resolver(snapshot, index);
            check_root_note(snapshot, index, &mut resolver, &path)
                .map(|()| path)
        }
        LinkResolution::Ambiguous => Err(RootProblem::Ambiguous { stem }),
        LinkResolution::Missing => {
            let title = name.trim();
            let wanted = title.to_lowercase();
            let mut titled = outline
                .nodes()
                .iter()
                .filter(|node| node.title.to_lowercase() == wanted);
            match (titled.next(), titled.next()) {
                (Some(node), None) => Ok(node.path.clone()),
                (Some(_), Some(_)) => Err(RootProblem::AmbiguousTitle {
                    title: title.to_owned(),
                }),
                (None, _) => Err(RootProblem::Missing { stem }),
            }
        }
    };
    found
        .map(|path| RootNote::at(snapshot, index, &path))
        .map_err(|problem| {
            RecordDiagnostic::value(field, problem.code(), problem.message())
        })
}

/// The root a record already stores. A project that has since moved under
/// another one still counts, because only its own record can say so. `None`
/// when the note is gone or can no longer be a root.
pub(super) fn stored_root(
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    link: &str,
) -> Option<RootNote> {
    let LinkResolution::Found(path) =
        index.resolve_detailed(None, &link_target(link))
    else {
        return None;
    };
    let mut resolver = resolver(snapshot, index);
    match check_root_note(snapshot, index, &mut resolver, &path) {
        Ok(()) | Err(RootProblem::SubProject { .. }) => {
            Some(RootNote::at(snapshot, index, &path))
        }
        Err(_) => None,
    }
}

fn resolver<'a>(
    snapshot: &'a VaultSnapshot,
    index: &'a NoteIndex,
) -> HomeResolver<IndexedHomeSource<'a>> {
    HomeResolver::new(IndexedHomeSource::from_snapshot(index, snapshot))
}

/// Whether the note at `path` can be stored as a root, open or closed.
fn check_root_note(
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    resolver: &mut HomeResolver<IndexedHomeSource<'_>>,
    path: &Path,
) -> Result<(), RootProblem> {
    let Some(file) = snapshot.files.get(path) else {
        return Err(RootProblem::Missing {
            stem: stem_of(&path_string(path)),
        });
    };
    let stem = file.lite.stem.clone();
    if vault_root::is_vault_root_path(&path.to_string_lossy()) {
        return Err(RootProblem::VaultRoot);
    }
    if is_inbox_note(path, snapshot.contents(path).unwrap_or(""), index) {
        return Err(RootProblem::Inbox { stem });
    }
    let other_note = |stem| RootProblem::OtherNote {
        stem,
        kind: lite_kind_label(file.lite.kind),
    };
    // A reference note takes its parent's home, so the shared test would
    // call it a sub-project. It is not a project at all.
    if !matches!(file.lite.kind, LiteKind::Area | LiteKind::Project { .. }) {
        return Err(other_note(stem));
    }
    match validate_root_with(resolver, Path::new(""), &path_string(path)) {
        Ok(_) => Ok(()),
        Err(rejection) if rejection.reason == "root_field_not_root" => {
            let root = resolver.resolve_note(path).root_parent;
            Err(RootProblem::SubProject {
                stem,
                root: scan::link_destination(index, Path::new(&root)),
            })
        }
        Err(_) => Err(other_note(stem)),
    }
}

/// One accepted root, with what menus and reports show about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RootNode {
    pub(crate) path: PathBuf,
    /// Shortest link target that resolves to the note.
    pub(crate) link: String,
    pub(crate) title: String,
    /// False for a done or canceled project.
    pub(crate) open: bool,
    /// Titles from the top area down to this note.
    pub(crate) crumbs: Vec<String>,
    /// One-based outline depth: a project sits one below its area.
    pub(crate) depth: usize,
    /// The nearest area at or above this root, or `None` when the only one
    /// is an inbox or there is none.
    pub(crate) area: Option<RootArea>,
    kind: RootKind,
}

/// The area a root counts for on Area Cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RootArea {
    pub(crate) path: PathBuf,
    pub(crate) title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RootKind {
    Area,
    Project,
}

/// One row of a report's `roots[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RootRow {
    /// The value a record stores, such as `[[dev]]`.
    pub(crate) link: String,
    /// Vault-relative path of the note.
    pub(crate) note: String,
    pub(crate) title: String,
    pub(crate) kind: RootKind,
    /// The nearest area's title.
    pub(crate) area: Option<String>,
}

impl RootNode {
    /// The value a record stores, such as `[[dev]]`.
    pub(crate) fn value(&self) -> String {
        format!("[[{}]]", self.link)
    }

    pub(crate) fn row(&self) -> RootRow {
        RootRow {
            link: self.value(),
            note: path_string(&self.path),
            title: self.title.clone(),
            kind: self.kind,
            area: self.area.as_ref().map(|area| area.title.clone()),
        }
    }
}

/// Every accepted root in **root order**, and the root that any stored link
/// counts for. It owns what it needs, so it outlives the snapshot.
///
/// Root order is areas in outline order, each followed by the root projects
/// whose nearest area it is, by title. Projects with no listed area come
/// last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RootOutline {
    nodes: Vec<RootNode>,
    /// Positions in `nodes`: every accepted root by its own path, and every
    /// sub-project by its root's.
    positions: HashMap<PathBuf, usize>,
    index: NoteIndex,
}

impl RootOutline {
    pub(crate) fn build(snapshot: &VaultSnapshot, graph: &AreaGraph) -> Self {
        let index = snapshot.index();
        let mut resolver = resolver(snapshot, &index);
        let outline = area_outline_preorder(snapshot, graph);
        let mut by_area: HashMap<&Path, Vec<RootNode>> = outline
            .iter()
            .map(|node| (node.path.as_path(), Vec::new()))
            .collect();
        let mut without_area = Vec::new();
        let mut sub_projects = Vec::new();
        for (path, file) in &snapshot.files {
            let LiteKind::Project { terminal } = file.lite.kind else {
                continue;
            };
            let checked =
                check_root_note(snapshot, &index, &mut resolver, path);
            let home = resolver.resolve_note(path);
            match checked {
                Ok(()) => {}
                Err(RootProblem::SubProject { .. }) => {
                    sub_projects
                        .push((path.clone(), PathBuf::from(home.root_parent)));
                    continue;
                }
                Err(_) => continue,
            }
            let nearest = nearest_area(&home);
            let area_node =
                nearest.as_ref().and_then(|area| graph.areas.get(area));
            let mut node = RootNode {
                path: path.clone(),
                link: scan::link_destination(&index, path),
                title: note_title(snapshot, path),
                open: !terminal,
                crumbs: home_crumbs(snapshot, &home),
                depth: area_node.map_or(0, |node| node.depth.unwrap_or(1)) + 1,
                area: None,
                kind: RootKind::Project,
            };
            let siblings = area_node
                .and_then(|area| Some((area, by_area.get_mut(&*area.path)?)));
            match siblings {
                Some((area, projects)) => {
                    node.area = Some(RootArea::of(area));
                    projects.push(node);
                }
                None => without_area.push(node),
            }
        }

        let mut nodes = Vec::new();
        for area in outline {
            nodes.push(RootNode {
                path: area.path.clone(),
                link: area.link.clone(),
                title: area.title.clone(),
                open: true,
                crumbs: area_breadcrumb(graph, area),
                depth: area.depth.unwrap_or(1),
                area: Some(RootArea::of(area)),
                kind: RootKind::Area,
            });
            nodes.extend(by_title(
                by_area.remove(area.path.as_path()).unwrap_or_default(),
            ));
        }
        nodes.extend(by_title(without_area));

        let mut positions: HashMap<PathBuf, usize> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (node.path.clone(), position))
            .collect();
        for (path, root) in sub_projects {
            if let Some(position) = positions.get(&root).copied() {
                positions.insert(path, position);
            }
        }
        Self {
            nodes,
            positions,
            index,
        }
    }

    /// Every accepted root in root order, open and closed.
    pub(crate) fn nodes(&self) -> &[RootNode] {
        &self.nodes
    }

    /// The roots a menu offers: open ones only, in root order.
    pub(crate) fn open(&self) -> impl Iterator<Item = &RootNode> {
        self.nodes.iter().filter(|node| node.open)
    }

    /// Where the root of a stored link sits in [`Self::nodes`]. A project
    /// that has since moved under another one counts for its root today.
    /// `None` when no root can be found: the note is gone, ambiguous, an
    /// inbox, or not an area or project.
    pub(crate) fn position(&self, link: &str) -> Option<usize> {
        let target = link_target(link);
        match self.index.resolve_detailed(None, &target) {
            LinkResolution::Found(path) => self.positions.get(&path).copied(),
            LinkResolution::Ambiguous | LinkResolution::Missing => None,
        }
    }
}

impl RootArea {
    fn of(node: &AreaNode) -> Self {
        Self {
            path: node.path.clone(),
            title: node.title.clone(),
        }
    }
}

fn by_title(mut nodes: Vec<RootNode>) -> Vec<RootNode> {
    nodes.sort_by_cached_key(|node| {
        (node.title.to_lowercase(), node.path.clone())
    });
    nodes
}

/// The first area at or above a home, or `None` when there is none.
fn nearest_area(home: &Home) -> Option<PathBuf> {
    let area = home.subarea.as_deref().unwrap_or(&home.area);
    (!area.starts_with('@')).then(|| PathBuf::from(area))
}

fn note_title(snapshot: &VaultSnapshot, path: &Path) -> String {
    let Some(file) = snapshot.files.get(path) else {
        return stem_of(&path_string(path));
    };
    scan::derive_title(
        snapshot.contents(path).unwrap_or(""),
        file.lite.aliases_first.as_deref(),
        &file.lite.stem,
    )
}

/// Titles of the areas and projects on a home's chain, outermost first.
fn home_crumbs(snapshot: &VaultSnapshot, home: &Home) -> Vec<String> {
    home.residence_chain
        .iter()
        .rev()
        .filter(|path| !vault_root::is_vault_root_path(path))
        .map(Path::new)
        .filter(|path| {
            snapshot.files.get(*path).is_some_and(|file| {
                matches!(
                    file.lite.kind,
                    LiteKind::Area | LiteKind::Project { .. }
                )
            })
        })
        .map(|path| note_title(snapshot, path))
        .collect()
}

/// Menu rows for a root field: open roots only, in root order.
pub(crate) fn completion_candidates(
    areas: AreaContext<'_>,
) -> Vec<AreaCandidate> {
    areas
        .roots()
        .open()
        .cloned()
        .map(|node| {
            let lite = areas.snapshot.files.get(&node.path).map(|f| &f.lite);
            let breadcrumb = node.crumbs.join(" › ");
            AreaCandidate {
                insert: node.value(),
                display: node.title.clone(),
                detail: (node.crumbs.len() > 1).then(|| breadcrumb.clone()),
                description: lite
                    .and_then(|lite| lite.summary_raw.as_deref())
                    .map(|raw| scan::decode_summary(raw).trim().to_owned())
                    .filter(|summary| !summary.is_empty()),
                depth: (node.depth > 1).then_some(node.depth),
                stem: stem_of(&path_string(&node.path)),
                title: node.title,
                breadcrumb,
                alias: lite.and_then(|lite| lite.aliases_first.clone()),
                path: node.path,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::native::records::{
        area::{query_matches_area, AreaLookup},
        schema::{RecordScalar, RecordValue},
    };

    fn write(vault: &Path, relative: &str, contents: &str) {
        let path = vault.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent"))
            .expect("create folder");
        std::fs::write(path, contents).expect("write note");
    }

    fn vault() -> (tempfile::TempDir, AreaLookup) {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path();
        for (relative, frontmatter, title) in [
            ("root.md", "title: Root", "Root"),
            (
                "dev.md",
                "type: [[area]]\nparent: \"[[root]]\"\nsummary: Software.",
                "Dev",
            ),
            ("gtd.md", "type: [[area]]\nparent: \"[[root]]\"", "GTD"),
            (
                "gtd_daily.md",
                "type: [[area]]\nparent: \"[[gtd]]\"",
                "Daily",
            ),
            ("inbox.md", "type: [[area]]\nparent: \"[[root]]\"", "Inbox"),
            (
                "mac_inbox.md",
                "type: [[area]]\nparent: \"[[inbox]]\"",
                "Mac inbox",
            ),
            (
                "sase.md",
                "type: [[project]]\nparent: \"[[dev]]\"\nsummary: Agents.\naliases: [Swarm]",
                "SASE",
            ),
            (
                "sase_goals.md",
                "type: [[project]]\nparent: \"[[sase]]\"",
                "Goals",
            ),
            (
                "sase_blog.md",
                "type: [[project]]\nparent: \"[[sase]]\"\nroot: true",
                "Blog",
            ),
            (
                "sase_draft.md",
                "type: [[project]]\nparent: \"[[sase_blog]]\"",
                "Draft",
            ),
            (
                "old.md",
                "type: [[project]]\nparent: \"[[dev]]\"\nstatus: done",
                "Attic",
            ),
            (
                "planner.md",
                "type: [[project]]\nparent: \"[[gtd_daily]]\"",
                "Planner",
            ),
            ("orphan.md", "type: [[project]]", "Orphan"),
            ("ref/paper.md", "type: [[ref]]\nparent: \"[[sase]]\"", "Paper"),
            (
                "done/sase_done.md",
                "type: [[done]]\nparent: \"[[sase]]\"",
                "SASE archive",
            ),
            ("plain.md", "title: Plain", "Plain"),
            ("a/twin.md", "title: One", "One"),
            ("b/twin.md", "title: Two", "Two"),
            (
                "topics.md",
                "type: [[album]]\nparent: \"[[root]]\"\nrecord: {noun: topic}",
                "Topics",
            ),
        ] {
            write(
                vault,
                relative,
                &format!("---\n{frontmatter}\n---\n# {title}\n"),
            );
        }
        let lookup = AreaLookup::load(vault);
        (temp, lookup)
    }

    fn field() -> RecordField {
        RecordField {
            key: "root".to_owned(),
            label: "Root".to_owned(),
            kind: FieldKind::Root,
            required: true,
            list: false,
            default: None,
            suggest: false,
            min: None,
            max: None,
            description: None,
            numbered: None,
            always_sets: Vec::new(),
        }
    }

    fn check(lookup: &AreaLookup, link: &str) -> Result<(), RecordDiagnostic> {
        lookup.validate_record_value(
            &field(),
            &RecordValue::Scalar(RecordScalar::Link(link.to_owned())),
        )
    }

    #[test]
    fn accepts_areas_and_projects_that_are_their_own_root() {
        let (_temp, lookup) = vault();
        for (link, why) in [
            ("[[dev]]", "area"),
            ("[[gtd_daily]]", "sub-area"),
            ("[[sase]]", "top project"),
            ("[[sase_blog]]", "`root: true` project"),
            ("[[old]]", "closed project"),
            ("[[orphan]]", "project with no area above it"),
            ("[[sase|SASE]]", "aliased link"),
        ] {
            assert_eq!(check(&lookup, link), Ok(()), "{why}: {link}");
        }
    }

    #[test]
    fn refuses_every_other_note_with_its_own_code() {
        use RecordDiagnosticCode as Code;
        let (_temp, lookup) = vault();
        for (link, code, diagnostic, says) in [
            (
                "[[inbox]]",
                Code::RootInboxForbidden,
                "record_root_inbox_forbidden",
                "inbox is an inbox note",
            ),
            (
                "[[mac_inbox]]",
                Code::RootInboxForbidden,
                "record_root_inbox_forbidden",
                "mac_inbox is an inbox note",
            ),
            (
                "[[nowhere]]",
                Code::RootMissing,
                "record_root_missing",
                "no note is named \"nowhere\"",
            ),
            (
                "[[twin]]",
                Code::RootMissing,
                "record_root_missing",
                "two or more notes are named \"twin\"",
            ),
            (
                "[[root]]",
                Code::RootInvalid,
                "record_root_invalid",
                "root.md is the vault root",
            ),
            (
                "[[plain]]",
                Code::RootInvalid,
                "record_root_invalid",
                "plain is a note",
            ),
            (
                "[[topics]]",
                Code::RootInvalid,
                "record_root_invalid",
                "topics is an album",
            ),
            // It takes its parent's home, but it is not a sub-project.
            (
                "[[ref/paper]]",
                Code::RootInvalid,
                "record_root_invalid",
                "paper is a ref",
            ),
            // Snapshots leave out the archive folder, which holds no roots.
            (
                "[[done/sase_done]]",
                Code::RootMissing,
                "record_root_missing",
                "no note is named \"sase_done\"",
            ),
            (
                "[[sase_goals]]",
                Code::RootNotRoot,
                "record_root_not_root",
                "use its root [[sase]]",
            ),
            (
                "[[sase_draft]]",
                Code::RootNotRoot,
                "record_root_not_root",
                "use its root [[sase_blog]]",
            ),
        ] {
            let error = check(&lookup, link).expect_err(link);
            assert_eq!(error.code, code, "{link}");
            assert_eq!(error.diagnostic_code(), diagnostic, "{link}");
            assert_eq!(error.field.as_deref(), Some("root"), "{link}");
            assert!(error.message.contains(says), "{link}: {}", error.message);
        }
    }

    #[test]
    fn a_typed_root_is_a_note_name_a_link_or_a_title() {
        let (_temp, lookup) = vault();
        let find = |name: &str| {
            lookup
                .find_root(&field(), name)
                .map(|root| (root.link, root.title))
                .map_err(|error| (error.code, error.message))
        };
        for (name, link, title) in [
            ("sase", "[[sase]]", "SASE"),
            ("SASE.md", "[[sase]]", "SASE"),
            ("[[sase|the project]]", "[[sase]]", "SASE"),
            ("[[old]]", "[[old]]", "Attic"),
            // No note has these names, so they are titles.
            ("attic", "[[old]]", "Attic"),
            (" Daily ", "[[gtd_daily]]", "Daily"),
        ] {
            let wanted = (link.to_owned(), title.to_owned());
            assert_eq!(find(name), Ok(wanted), "{name}");
        }
        use RecordDiagnosticCode as Code;
        for (name, code, says) in [
            ("nowhere", Code::RootMissing, "no note is named \"nowhere\""),
            ("", Code::RootMissing, "no note is named"),
            ("twin", Code::RootMissing, "write the note's vault path"),
            ("mac_inbox", Code::RootInboxForbidden, "is an inbox note"),
            // Only a root's title counts, and a sub-project is none.
            ("Goals", Code::RootMissing, "no note is named \"Goals\""),
            ("sase_goals", Code::RootNotRoot, "use its root [[sase]]"),
            ("root", Code::RootInvalid, "root.md is the vault root"),
        ] {
            let (found, message) = find(name).expect_err(name);
            assert_eq!(found, code, "{name}");
            assert!(message.contains(says), "{name}: {message}");
        }
    }

    #[test]
    fn two_roots_with_one_title_need_a_note_name() {
        let (temp, _) = vault();
        write(
            temp.path(),
            "attic.md",
            "---\ntype: [[project]]\nparent: \"[[gtd]]\"\n---\n# Blog\n",
        );
        let lookup = AreaLookup::load(temp.path());
        let error = lookup.find_root(&field(), "blog").expect_err("two");
        assert_eq!(error.code, RecordDiagnosticCode::RootMissing);
        assert!(error.message.contains("write the note's name"), "{error:?}");
    }

    #[test]
    fn a_stored_root_counts_until_its_note_stops_being_one() {
        let (_temp, lookup) = vault();
        let stored = |link: &str| Some(lookup.stored_root(link)?.link);
        for (link, wanted) in [
            ("[[dev]]", Some("[[dev]]")),
            ("[[old|Attic]]", Some("[[old]]")),
            // It moved under another project after the record was written.
            ("[[sase_goals]]", Some("[[sase_goals]]")),
            ("[[nowhere]]", None),
            ("[[inbox]]", None),
            ("[[plain]]", None),
            ("[[twin]]", None),
        ] {
            assert_eq!(stored(link).as_deref(), wanted, "{link}");
        }
    }

    #[test]
    fn root_order_follows_each_area_with_its_root_projects_by_title() {
        let (_temp, lookup) = vault();
        let order = lookup.as_context().roots().nodes();
        let links: Vec<&str> =
            order.iter().map(|node| node.link.as_str()).collect();
        assert_eq!(
            links,
            [
                "dev",
                "old",
                "sase_blog",
                "sase",
                "gtd",
                "gtd_daily",
                "planner",
                "orphan",
            ]
        );
        // Every row must itself be storable, or a menu would offer a refusal.
        for node in order {
            assert_eq!(check(&lookup, &node.value()), Ok(()));
        }
    }

    #[test]
    fn a_stored_link_counts_for_its_root_and_that_roots_nearest_area() {
        let (_temp, lookup) = vault();
        let roots = lookup.as_context().roots();
        let placed = |link: &str| {
            let node = &roots.nodes()[roots.position(link)?];
            let area = node.area.as_ref().map(|area| area.title.as_str());
            Some((node.link.as_str(), area))
        };
        for (link, expected, why) in [
            ("[[dev]]", Some(("dev", Some("Dev"))), "area"),
            (
                "[[gtd_daily]]",
                Some(("gtd_daily", Some("Daily"))),
                "sub-area",
            ),
            ("[[sase|SASE]]", Some(("sase", Some("Dev"))), "aliased link"),
            (
                "[[sase_blog]]",
                Some(("sase_blog", Some("Dev"))),
                "`root: true`",
            ),
            ("[[old]]", Some(("old", Some("Dev"))), "closed project"),
            (
                "[[planner]]",
                Some(("planner", Some("Daily"))),
                "nearest area",
            ),
            ("[[orphan]]", Some(("orphan", None)), "no area above it"),
            // A project can move after a record named it.
            ("[[sase_goals]]", Some(("sase", Some("Dev"))), "sub-project"),
            (
                "[[sase_draft]]",
                Some(("sase_blog", Some("Dev"))),
                "below `root: true`",
            ),
            ("[[inbox]]", None, "inbox"),
            ("[[nowhere]]", None, "deleted note"),
            ("[[twin]]", None, "ambiguous"),
            ("[[root]]", None, "vault root"),
            ("[[plain]]", None, "ordinary note"),
            ("[[ref/paper]]", None, "ref"),
            ("", None, "blank"),
        ] {
            assert_eq!(placed(link), expected, "{why}: {link}");
        }
    }

    #[test]
    fn report_rows_name_the_link_note_kind_and_nearest_area() {
        let (_temp, lookup) = vault();
        let rows: Vec<Value> = lookup
            .as_context()
            .roots()
            .open()
            .map(|node| json!(node.row()))
            .collect();
        let row = |note: &str| {
            rows.iter().find(|row| row["note"] == note).expect("row")
        };
        assert_eq!(
            row("gtd_daily.md"),
            &json!({
                "link": "[[gtd_daily]]", "note": "gtd_daily.md",
                "title": "Daily", "kind": "area", "area": "Daily",
            })
        );
        assert_eq!(
            row("sase.md"),
            &json!({
                "link": "[[sase]]", "note": "sase.md",
                "title": "SASE", "kind": "project", "area": "Dev",
            })
        );
        assert_eq!(row("orphan.md")["area"], Value::Null);
        assert!(rows.iter().all(|row| row["note"] != "old.md"), "closed");
    }

    #[test]
    fn menus_offer_open_roots_and_match_name_title_alias_and_breadcrumb() {
        let (_temp, lookup) = vault();
        let rows = lookup.completion_candidates(&FieldKind::Root);
        let stems = |query: &str| -> Vec<&str> {
            rows.iter()
                .filter(|row| query_matches_area(query, row))
                .map(|row| row.stem.as_str())
                .collect()
        };
        assert_eq!(
            stems(""),
            [
                "dev",
                "sase_blog",
                "sase",
                "gtd",
                "gtd_daily",
                "planner",
                "orphan"
            ]
        );
        assert_eq!(stems("gtd_d"), ["gtd_daily"], "note name");
        assert_eq!(stems("orph"), ["orphan"], "title");
        assert_eq!(stems("swarm"), ["sase"], "alias");
        assert_eq!(stems("GTD › Daily"), ["gtd_daily", "planner"], "crumbs");

        let row = |stem: &str| {
            rows.iter().find(|row| row.stem == stem).expect("menu row")
        };
        assert_eq!(row("sase").insert, "[[sase]]");
        assert_eq!(row("sase").display, "SASE");
        assert_eq!(row("sase").detail.as_deref(), Some("Dev › SASE"));
        assert_eq!(row("sase").description.as_deref(), Some("Agents."));
        assert_eq!(row("sase").depth, Some(2));
        assert_eq!(
            row("sase_blog").detail.as_deref(),
            Some("Dev › SASE › Blog")
        );
        assert_eq!(row("planner").depth, Some(3));
        assert_eq!(row("dev").description.as_deref(), Some("Software."));
        for top in ["dev", "orphan"] {
            assert_eq!(row(top).detail, None, "{top}");
            assert_eq!(row(top).depth, None, "{top}");
        }
    }
}
