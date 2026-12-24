//! Live area-field validation and completion over a vault snapshot.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use crate::native::{
    areas::{graph::build_area_graph, AreaGraph, AreaNode},
    notebooks::snapshot::{LiteKind, VaultSnapshot},
    projects::wikilink_path_target,
    records::schema::{
        FieldKind, RecordDiagnostic, RecordDiagnosticCode, RecordField,
        RecordScalar, RecordType, RecordValue,
    },
    task_complete::successors::is_inbox_note,
    vault_links::{LinkResolution, NoteIndex},
    vault_root,
};

use super::root::{RootNote, RootOutline};

/// Borrowed view of one snapshot's areas and roots, for grouping and
/// reporting `FieldKind::Area` and `FieldKind::Root` fields without
/// reloading or cloning the snapshot.
#[derive(Clone, Copy)]
pub(crate) struct AreaContext<'a> {
    pub(crate) snapshot: &'a VaultSnapshot,
    pub(crate) graph: &'a AreaGraph,
    roots: &'a OnceLock<RootOutline>,
}

impl<'a> AreaContext<'a> {
    /// Root order and the root of every link, worked out on first use and
    /// shared by everything that reads this snapshot.
    pub(crate) fn roots(self) -> &'a RootOutline {
        self.roots
            .get_or_init(|| RootOutline::build(self.snapshot, self.graph))
    }
}

/// The areas and roots of a snapshot the caller already holds.
pub(crate) struct AreaForest<'a> {
    snapshot: &'a VaultSnapshot,
    graph: AreaGraph,
    roots: OnceLock<RootOutline>,
}

impl<'a> AreaForest<'a> {
    pub(crate) fn of(snapshot: &'a VaultSnapshot) -> Self {
        Self {
            snapshot,
            graph: build_area_graph(snapshot),
            roots: OnceLock::new(),
        }
    }

    pub(crate) fn as_context(&self) -> AreaContext<'_> {
        AreaContext {
            snapshot: self.snapshot,
            graph: &self.graph,
            roots: &self.roots,
        }
    }
}

/// The vault that a plan checks its values against. Reading the areas and
/// roots means reading every note, so a plan does it only when it has to, and
/// not at all when its caller holds them already.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlanVault<'a> {
    pub(crate) root: &'a Path,
    held: Option<&'a AreaLookup>,
}

impl<'a> PlanVault<'a> {
    /// The vault at `root`, whose areas and roots are in `areas`.
    pub(crate) fn holding(root: &'a Path, areas: &'a AreaLookup) -> Self {
        Self {
            root,
            held: Some(areas),
        }
    }

    pub(crate) fn areas(self) -> Cow<'a, AreaLookup> {
        match self.held {
            Some(areas) => Cow::Borrowed(areas),
            None => Cow::Owned(AreaLookup::load(self.root)),
        }
    }
}

impl<'a> From<&'a Path> for PlanVault<'a> {
    fn from(root: &'a Path) -> Self {
        Self { root, held: None }
    }
}

/// Snapshot plus the area forest, loaded only when a schema has an Area or
/// Root field so ordinary capture stays off this path.
#[derive(Debug, Clone)]
pub(crate) struct AreaLookup {
    pub(crate) snapshot: VaultSnapshot,
    pub(crate) graph: AreaGraph,
    /// `snapshot.index()`, made once for however many values are checked.
    index: OnceLock<NoteIndex>,
    roots: OnceLock<RootOutline>,
}

impl AreaLookup {
    pub(crate) fn load(vault: &Path) -> Self {
        Self::of(VaultSnapshot::load_read_only(vault))
    }

    /// The areas and roots of a snapshot this lookup keeps.
    pub(crate) fn of(snapshot: VaultSnapshot) -> Self {
        let graph = build_area_graph(&snapshot);
        Self {
            snapshot,
            graph,
            index: OnceLock::new(),
            roots: OnceLock::new(),
        }
    }

    pub(crate) fn as_context(&self) -> AreaContext<'_> {
        AreaContext {
            snapshot: &self.snapshot,
            graph: &self.graph,
            roots: &self.roots,
        }
    }

    pub(crate) fn needed_for(record_type: &RecordType) -> bool {
        record_type
            .fields
            .iter()
            .any(|field| field.kind.needs_vault_notes())
    }

    pub(crate) fn load_if_needed(
        vault: &Path,
        record_type: &RecordType,
    ) -> Option<Self> {
        Self::needed_for(record_type).then(|| Self::load(vault))
    }

    /// The lookup a plan reads for `vault`, when `record_type` needs one.
    pub(crate) fn for_plan<'a>(
        vault: PlanVault<'a>,
        record_type: &RecordType,
    ) -> Option<Cow<'a, Self>> {
        Self::needed_for(record_type).then(|| vault.areas())
    }

    pub(crate) fn validate_record_value(
        &self,
        field: &RecordField,
        value: &RecordValue,
    ) -> Result<(), RecordDiagnostic> {
        validate_record_value(&self.snapshot, self.index(), field, value)
    }

    fn index(&self) -> &NoteIndex {
        self.index.get_or_init(|| self.snapshot.index())
    }

    /// The root that a typed `name` means for `field`: a note's name, path,
    /// or link, or else the title of one root.
    pub(crate) fn find_root(
        &self,
        field: &RecordField,
        name: &str,
    ) -> Result<RootNote, RecordDiagnostic> {
        super::root::find_root(
            &self.snapshot,
            self.index(),
            self.as_context().roots(),
            field,
            name,
        )
    }

    /// The root that a record's stored `link` names, while it still is one.
    pub(crate) fn stored_root(&self, link: &str) -> Option<RootNote> {
        super::root::stored_root(&self.snapshot, self.index(), link)
    }

    /// What a record stores for the root note at `path`.
    pub(crate) fn root_note(&self, path: &Path) -> RootNote {
        RootNote::at(&self.snapshot, self.index(), path)
    }

    pub(crate) fn is_live_area_link(&self, link: &str) -> bool {
        is_live_area_link(&self.snapshot, link)
    }

    /// The notes a menu offers for a field of `kind`: every live area, or
    /// every open root. Other kinds do not name one of these notes.
    pub(crate) fn completion_candidates(
        &self,
        kind: &FieldKind,
    ) -> Vec<AreaCandidate> {
        match kind {
            FieldKind::Area => {
                completion_candidates(&self.snapshot, &self.graph)
            }
            FieldKind::Root => {
                super::root::completion_candidates(self.as_context())
            }
            _ => Vec::new(),
        }
    }
}

pub(crate) fn field_is_identity_area(field: &RecordField) -> bool {
    field.key == "area"
        && matches!(field.kind, FieldKind::Area)
        && field.required
        && !field.list
        && field.default.is_none()
}

pub(crate) fn has_identity_area(record_type: &RecordType) -> bool {
    record_type.fields.iter().any(field_is_identity_area)
}

pub(crate) fn has_any_area_field(record_type: &RecordType) -> bool {
    record_type
        .fields
        .iter()
        .any(|field| matches!(field.kind, FieldKind::Area))
}

pub(crate) fn parent_raw_targets_vault_root(raw: &str) -> bool {
    wikilink_path_target(raw)
        .is_some_and(|target| vault_root::is_vault_root_link_target(&target))
}

/// Required scalar `area` field scaffolded onto a root album.
pub(crate) fn identity_area_field() -> RecordField {
    RecordField {
        key: "area".to_owned(),
        label: "Area".to_owned(),
        kind: FieldKind::Area,
        required: true,
        list: false,
        default: None,
        suggest: false,
        min: None,
        max: None,
        description: Some("The life area this record belongs to.".to_owned()),
        numbered: None,
        always_sets: Vec::new(),
    }
}

/// Check a value of an Area or Root field against the vault's notes.
///
/// `index` is `snapshot.index()`, which goes through every path. A
/// caller with many values makes it once.
pub(crate) fn validate_record_value(
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    field: &RecordField,
    value: &RecordValue,
) -> Result<(), RecordDiagnostic> {
    let validate_link = match field.kind {
        FieldKind::Area => validate_area_link,
        FieldKind::Root => super::root::validate_root_link,
        _ => return Ok(()),
    };
    match value {
        RecordValue::Scalar(RecordScalar::Link(link)) => {
            validate_link(snapshot, index, field, link)
        }
        RecordValue::List(items) => {
            for item in items {
                if let RecordScalar::Link(link) = item {
                    validate_link(snapshot, index, field, link)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub(crate) fn is_live_area_link(snapshot: &VaultSnapshot, link: &str) -> bool {
    resolve_live_area(snapshot, link).is_ok()
}

pub(crate) fn resolve_live_area_path(
    snapshot: &VaultSnapshot,
    link: &str,
) -> Option<PathBuf> {
    resolve_live_area(snapshot, link).ok()
}

/// [`resolve_live_area_path`] for a caller that resolves many links and
/// keeps the snapshot's index.
pub(crate) fn resolve_live_area_path_in(
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    link: &str,
) -> Option<PathBuf> {
    resolve_live_area_in(snapshot, index, link).ok()
}

/// Canonical `AreaGraph` outline pre-order of live non-inbox areas: rooted
/// areas in forest DFS pre-order, followed by any unrooted non-inbox live
/// areas in deterministic stem/path order.
pub(crate) fn area_outline_preorder<'a>(
    snapshot: &VaultSnapshot,
    graph: &'a AreaGraph,
) -> Vec<&'a AreaNode> {
    let index = snapshot.index();
    let mut ordered = Vec::new();
    let mut seen = std::collections::HashSet::new();
    fn visit<'a>(
        snapshot: &VaultSnapshot,
        index: &NoteIndex,
        graph: &'a AreaGraph,
        path: &Path,
        ordered: &mut Vec<&'a AreaNode>,
        seen: &mut std::collections::HashSet<PathBuf>,
    ) {
        if !seen.insert(path.to_path_buf()) {
            return;
        }
        let Some(node) = graph.areas.get(path) else {
            return;
        };
        let contents = snapshot.contents(path).unwrap_or("");
        if !is_inbox_note(path, contents, index) {
            ordered.push(node);
        }
        for child in &node.children {
            visit(snapshot, index, graph, child, ordered, seen);
        }
    }
    for path in &graph.root_children {
        visit(snapshot, &index, graph, path, &mut ordered, &mut seen);
    }
    let mut unrooted: Vec<&AreaNode> = graph
        .areas
        .iter()
        .filter(|(path, _)| !seen.contains(*path))
        .filter_map(|(path, node)| {
            let contents = snapshot.contents(path).unwrap_or("");
            (!is_inbox_note(path, contents, &index)).then_some(node)
        })
        .collect();
    unrooted.sort_by(|left, right| {
        left.stem
            .to_lowercase()
            .cmp(&right.stem.to_lowercase())
            .then_with(|| left.path.cmp(&right.path))
    });
    ordered.extend(unrooted);
    ordered
}

fn validate_area_link(
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    field: &RecordField,
    link: &str,
) -> Result<(), RecordDiagnostic> {
    match resolve_live_area_in(snapshot, index, link) {
        Ok(_) => Ok(()),
        Err(AreaResolveError::Inbox { stem }) => Err(RecordDiagnostic::value(
            field,
            RecordDiagnosticCode::AreaInboxForbidden,
            format!("{stem} is an inbox note — pick an area"),
        )),
        Err(AreaResolveError::NotArea { stem, kind }) => {
            Err(RecordDiagnostic::value(
                field,
                RecordDiagnosticCode::AreaInvalid,
                format!("{stem} is a {kind} — pick an area"),
            ))
        }
        Err(AreaResolveError::Missing { stem }) => {
            Err(RecordDiagnostic::value(
                field,
                RecordDiagnosticCode::AreaMissing,
                format!("{stem} is not a live area"),
            ))
        }
    }
}

enum AreaResolveError {
    Missing { stem: String },
    Inbox { stem: String },
    NotArea { stem: String, kind: &'static str },
}

pub(super) fn link_target(link: &str) -> String {
    wikilink_path_target(link)
        .or_else(|| {
            let trimmed = link.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        })
        .unwrap_or_default()
}

pub(super) fn stem_of(target: &str) -> String {
    Path::new(target)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(target)
        .to_owned()
}

fn resolve_live_area(
    snapshot: &VaultSnapshot,
    link: &str,
) -> Result<PathBuf, AreaResolveError> {
    resolve_live_area_in(snapshot, &snapshot.index(), link)
}

fn resolve_live_area_in(
    snapshot: &VaultSnapshot,
    index: &NoteIndex,
    link: &str,
) -> Result<PathBuf, AreaResolveError> {
    let target = link_target(link);
    let stem = stem_of(&target);
    if target.is_empty() {
        return Err(AreaResolveError::Missing { stem });
    }
    let path = match index.resolve_detailed(None, &target) {
        LinkResolution::Found(path) => path,
        LinkResolution::Missing | LinkResolution::Ambiguous => {
            return Err(AreaResolveError::Missing { stem });
        }
    };
    let Some(file) = snapshot.files.get(&path) else {
        return Err(AreaResolveError::Missing { stem });
    };
    let contents = snapshot.contents(&path).unwrap_or("");
    if is_inbox_note(&path, contents, index) {
        return Err(AreaResolveError::Inbox {
            stem: file.lite.stem.clone(),
        });
    }
    if vault_root::is_vault_root_path(&path.to_string_lossy()) {
        return Err(AreaResolveError::NotArea {
            stem: file.lite.stem.clone(),
            kind: "vault root",
        });
    }
    if file.lite.kind != LiteKind::Area {
        return Err(AreaResolveError::NotArea {
            stem: file.lite.stem.clone(),
            kind: lite_kind_label(file.lite.kind),
        });
    }
    Ok(path)
}

pub(super) fn lite_kind_label(kind: LiteKind) -> &'static str {
    match kind {
        LiteKind::Area => "area",
        LiteKind::Project { .. } => "project",
        LiteKind::Notebook => "notebook",
        LiteKind::Prose => "prose note",
        LiteKind::Album => "album",
        LiteKind::Ref => "ref",
        LiteKind::RecordInstance => "record",
        LiteKind::Other | LiteKind::Untyped => "note",
    }
}

/// One completion row for a live non-inbox area, or for a root.
pub(crate) struct AreaCandidate {
    pub(crate) insert: String,
    pub(crate) display: String,
    pub(crate) detail: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) depth: Option<usize>,
    pub(crate) stem: String,
    pub(crate) title: String,
    pub(crate) breadcrumb: String,
    pub(crate) alias: Option<String>,
    pub(crate) path: PathBuf,
}

/// Top-level life areas in forest order, then nested sub-areas in outline
/// pre-order. Inbox notes never appear.
pub(crate) fn completion_candidates(
    snapshot: &VaultSnapshot,
    graph: &AreaGraph,
) -> Vec<AreaCandidate> {
    let mut top = Vec::new();
    let mut nested = Vec::new();
    for path in &graph.root_children {
        if let Some(row) = candidate_for(snapshot, graph, path) {
            top.push(row);
        }
        walk_nested(snapshot, graph, path, &mut nested);
    }
    top.extend(nested);
    top
}

fn walk_nested(
    snapshot: &VaultSnapshot,
    graph: &AreaGraph,
    path: &Path,
    nested: &mut Vec<AreaCandidate>,
) {
    let Some(node) = graph.areas.get(path) else {
        return;
    };
    for child in &node.children {
        if let Some(row) = candidate_for(snapshot, graph, child) {
            nested.push(row);
        }
        walk_nested(snapshot, graph, child, nested);
    }
}

fn candidate_for(
    snapshot: &VaultSnapshot,
    graph: &AreaGraph,
    path: &Path,
) -> Option<AreaCandidate> {
    let node = graph.areas.get(path)?;
    let contents = snapshot.contents(path).unwrap_or("");
    let index = snapshot.index();
    if is_inbox_note(path, contents, &index) {
        return None;
    }
    let breadcrumb = area_breadcrumb(graph, node).join(" › ");
    let depth = node.depth.unwrap_or(1);
    let alias = snapshot
        .files
        .get(path)
        .and_then(|file| file.lite.aliases_first.clone());
    Some(AreaCandidate {
        insert: format!("[[{}]]", node.link),
        display: node.title.clone(),
        detail: (depth > 1).then_some(breadcrumb.clone()),
        description: node.summary.clone(),
        depth: (depth > 1).then_some(depth),
        stem: node.stem.clone(),
        title: node.title.clone(),
        breadcrumb,
        alias,
        path: path.to_path_buf(),
    })
}

/// Titles from the top area down to `node`.
pub(super) fn area_breadcrumb(
    graph: &AreaGraph,
    node: &AreaNode,
) -> Vec<String> {
    let mut titles = Vec::new();
    let mut current = Some(node.path.clone());
    for _ in 0..16 {
        let Some(path) = current else {
            break;
        };
        if vault_root::is_vault_root_path(&path.to_string_lossy()) {
            break;
        }
        let Some(item) = graph.areas.get(&path) else {
            break;
        };
        titles.push(item.title.clone());
        current = item.parent.clone();
    }
    titles.reverse();
    titles
}

pub(crate) fn query_matches_area(query: &str, row: &AreaCandidate) -> bool {
    if query.is_empty() {
        return true;
    }
    let needle = query.to_lowercase();
    let hit = |text: &str| text.to_lowercase().contains(&needle);
    hit(&row.stem)
        || hit(&row.title)
        || hit(&row.breadcrumb)
        || row.alias.as_deref().is_some_and(hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::records::schema::{RecordField, RecordScalar};

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, contents).expect("write");
    }

    fn field() -> RecordField {
        RecordField {
            key: "area".to_owned(),
            label: "Area".to_owned(),
            kind: FieldKind::Area,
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

    fn vault_with_areas() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path().join("vault");
        write(&vault, "root.md", "---\ntitle: Root\n---\n# Root\n");
        write(
            &vault,
            "love.md",
            "---\ntype: [[area]]\nparent: \"[[root]]\"\nsummary: Life outside work.\n---\n# Love\n",
        );
        write(
            &vault,
            "fun.md",
            "---\ntype: [[area]]\nparent: \"[[love]]\"\nsummary: Play.\naliases: [Play]\n---\n# Fun\n",
        );
        write(
            &vault,
            "inbox.md",
            "---\ntype: [[area]]\nparent: \"[[root]]\"\n---\n# Inbox\n",
        );
        write(
            &vault,
            "proj.md",
            "---\ntype: [[project]]\nparent: \"[[love]]\"\n---\n# Project\n",
        );
        (temp, vault)
    }

    #[test]
    fn live_area_accepts_nested_area_and_refuses_inbox_project_and_missing() {
        let (_temp, vault) = vault_with_areas();
        let lookup = AreaLookup::load(&vault);
        let area = field();
        lookup
            .validate_record_value(
                &area,
                &RecordValue::Scalar(RecordScalar::Link("[[fun]]".into())),
            )
            .expect("nested area");
        lookup
            .validate_record_value(
                &area,
                &RecordValue::Scalar(RecordScalar::Link("[[love]]".into())),
            )
            .expect("top-level area");

        let inbox = lookup
            .validate_record_value(
                &area,
                &RecordValue::Scalar(RecordScalar::Link("[[inbox]]".into())),
            )
            .expect_err("inbox");
        assert_eq!(inbox.code, RecordDiagnosticCode::AreaInboxForbidden);
        assert_eq!(inbox.diagnostic_code(), "record_area_inbox_forbidden");

        let project = lookup
            .validate_record_value(
                &area,
                &RecordValue::Scalar(RecordScalar::Link("[[proj]]".into())),
            )
            .expect_err("project");
        assert_eq!(project.code, RecordDiagnosticCode::AreaInvalid);
        assert!(
            project.message.contains("is a project — pick an area"),
            "{}",
            project.message
        );

        let missing = lookup
            .validate_record_value(
                &area,
                &RecordValue::Scalar(RecordScalar::Link(
                    "[[no-such-area]]".into(),
                )),
            )
            .expect_err("missing");
        assert_eq!(missing.code, RecordDiagnosticCode::AreaMissing);
    }

    #[test]
    fn completion_lists_top_level_then_nested_with_breadcrumb() {
        let (_temp, vault) = vault_with_areas();
        let lookup = AreaLookup::load(&vault);
        let rows = completion_candidates(&lookup.snapshot, &lookup.graph);
        let stems: Vec<&str> =
            rows.iter().map(|row| row.stem.as_str()).collect();
        assert!(stems.contains(&"love"), "top-level present: {stems:?}");
        assert!(stems.contains(&"fun"), "nested present: {stems:?}");
        assert!(!stems.contains(&"inbox"), "inbox excluded: {stems:?}");
        let love = rows.iter().position(|row| row.stem == "love").unwrap();
        let fun = rows.iter().position(|row| row.stem == "fun").unwrap();
        assert!(love < fun, "top-level before nested: {stems:?}");
        let fun = rows.iter().find(|row| row.stem == "fun").unwrap();
        assert_eq!(fun.detail.as_deref(), Some("Love › Fun"));
        assert!(query_matches_area("play", fun));
        assert!(query_matches_area("Love", fun));
    }
}
