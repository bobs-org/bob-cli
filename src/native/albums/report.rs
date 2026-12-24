//! Schema-version-1 album list/check report.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{
    catalog::{self, AlbumCatalogRecord},
    grouping::{
        group_album_records, index_roots, record_area_path, record_root,
        root_field, title_order, GroupingRecord, RecordGroup,
    },
    index::{self, IndexState},
    prose_binding::ProseBlock,
    prose_report::{self, ProseProjection},
    prose_story::Story,
    registry::{AlbumEntry, AlbumRegistry, DiscoveryHealth},
    tracks_sync::{self, AlbumTracksReport, TrackPlan},
    walk::{self, AlbumWalkState, WalkGroup, WalkLineState, WalkScope},
    write::folder_complete,
    AlbumDeclaration, AlbumFinding, AlbumIssueSeverity, TrackSelection,
    WalkBySelection,
};
use crate::native::records::{
    area::{
        area_outline_preorder, resolve_live_area_path, AreaContext, AreaForest,
        AreaLookup,
    },
    fingerprint::{
        empty_record_fingerprint, parse_frontmatter_mapping, record_fingerprint,
    },
    root::{RootNode, RootRow},
    schema::{
        album_label, album_schema_fingerprint, album_singular, FieldKind,
        RecordDiagnosticCode, RecordField, RecordType,
    },
    FolderIndex, RecordCatalog,
};
use crate::native::{
    host_catalog::FileEdit,
    notebooks::snapshot::{display_slash, VaultSnapshot},
    pomodoro_homes::{HomeResolver, IndexedHomeSource},
    projects::wikilink_path_target,
};
use sha2::{Digest, Sha256};

const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumIssue {
    pub(crate) code: &'static str,
    pub(crate) severity: AlbumIssueSeverity,
    pub(crate) path: String,
    pub(crate) line: Option<usize>,
    pub(crate) key_path: Option<String>,
    pub(crate) message: String,
    pub(crate) suggestions: Vec<String>,
}

impl AlbumIssue {
    fn from_finding(finding: &AlbumFinding) -> Self {
        Self {
            code: finding.code,
            severity: finding.severity,
            path: finding.path.clone(),
            line: finding.line_number,
            key_path: finding.key_path.clone(),
            message: finding.message.clone(),
            suggestions: finding.suggestions.clone(),
        }
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({
            "code": self.code,
            "severity": severity_name(self.severity),
            "path": self.path,
            "line": self.line,
            "key_path": self.key_path,
            "message": self.message,
            "suggestions": self.suggestions,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumField {
    value: Value,
}

impl AlbumField {
    fn from_record_field(
        field: &RecordField,
        line: Option<usize>,
        folder: &FolderIndex,
    ) -> Self {
        let choice_values: Vec<String> = match &field.kind {
            crate::native::records::schema::FieldKind::Choices(choices) => {
                choices.iter().map(|choice| choice.value.clone()).collect()
            }
            _ => Vec::new(),
        };
        let (filled, choice_counts) =
            folder.field_usage(&field.key, &choice_values);
        Self {
            value: field.schema_json(line, filled, &choice_counts),
        }
    }

    pub(crate) fn to_json(&self) -> Value {
        self.value.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumSliceLead {
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) count: usize,
    pub(crate) peek: Vec<String>,
}

impl AlbumSliceLead {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "value": self.value,
            "label": self.label,
            "count": self.count,
            "peek": self.peek,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumAreaSlice {
    pub(crate) area_path: String,
    pub(crate) area_stem: String,
    pub(crate) area_title: String,
    pub(crate) count: usize,
    pub(crate) last_record: Option<String>,
    pub(crate) lead: Option<AlbumSliceLead>,
    pub(crate) first_record_path: String,
}

impl AlbumAreaSlice {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "area_path": self.area_path,
            "area_stem": self.area_stem,
            "area_title": self.area_title,
            "count": self.count,
            "last_record": self.last_record,
            "lead": self.lead.as_ref().map(AlbumSliceLead::to_json),
            "first_record_path": self.first_record_path,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumReportEntry {
    pub(crate) stem: String,
    pub(crate) path: String,
    pub(crate) title: String,
    pub(crate) emoji: Option<String>,
    pub(crate) summary: Option<String>,
    pub(crate) noun: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) plural: Option<String>,
    pub(crate) singular: Option<String>,
    pub(crate) dated_notes: Option<bool>,
    pub(crate) legacy: Option<Vec<String>>,
    pub(crate) schema_fingerprint: Option<String>,
    pub(crate) parent: Option<String>,
    pub(crate) parent_kind: Option<&'static str>,
    pub(crate) root_album: bool,
    pub(crate) owner: Option<String>,
    pub(crate) root: Option<String>,
    pub(crate) breadcrumb: Vec<String>,
    pub(crate) fields: Vec<AlbumField>,
    pub(crate) group_field: Option<String>,
    /// The album files its records by a `values: root` field.
    pub(crate) root_field: Option<String>,
    pub(crate) index_by: Option<String>,
    pub(crate) walk_by: Option<String>,
    pub(crate) walk_by_effective: Option<String>,
    pub(crate) walk_by_origin: &'static str,
    /// Effective `[!records]` heading field, or `None` when unset or invalid.
    pub(crate) index_group_by: Option<String>,
    pub(crate) index_facets: Vec<String>,
    pub(crate) records: usize,
    pub(crate) groups: Vec<RecordGroup>,
    pub(crate) needs_status: usize,
    pub(crate) needs_area: usize,
    pub(crate) slices: Vec<AlbumAreaSlice>,
    pub(crate) last_record: Option<String>,
    pub(crate) index: IndexState,
    pub(crate) walk: AlbumWalkReport,
    pub(crate) tracks: AlbumTracksReport,
    /// The `prose` object, present only on an album with a `prose:` block.
    pub(crate) prose: Option<Value>,
    pub(crate) issues: Vec<AlbumIssue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumWalkCounts {
    pub(crate) current: usize,
    pub(crate) missing: usize,
    pub(crate) stale: usize,
    pub(crate) damaged: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumWalkReport {
    pub(crate) state: AlbumWalkState,
    pub(crate) total: usize,
    pub(crate) counts: AlbumWalkCounts,
    pub(crate) order: Vec<String>,
    pub(crate) groups: Vec<WalkGroup>,
}

impl AlbumWalkReport {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "state": self.state.as_str(),
            "total": self.total,
            "counts": {
                "current": self.counts.current,
                "missing": self.counts.missing,
                "stale": self.counts.stale,
                "damaged": self.counts.damaged,
            },
            "order": self.order,
            "groups": self.groups.iter().map(walk_group_json).collect::<Vec<_>>(),
        })
    }
}

fn walk_group_json(group: &WalkGroup) -> Value {
    json!({
        "value": group.value,
        "label": group.label,
        "count": group.count,
        "head": {
            "stem": group.head.stem,
            "path": group.head.path,
            "title": group.head.title,
        },
    })
}

impl AlbumReportEntry {
    pub(crate) fn to_json(&self) -> Value {
        let mut entry = json!({
            "stem": self.stem,
            "path": self.path,
            "title": self.title,
            "emoji": self.emoji,
            "summary": self.summary,
            "noun": self.noun,
            "label": self.label,
            "plural": self.plural,
            "singular": self.singular,
            "dated_notes": self.dated_notes,
            "legacy": self.legacy,
            "schema_fingerprint": self.schema_fingerprint,
            "parent": self.parent,
            "parent_kind": self.parent_kind,
            "root_album": self.root_album,
            "owner": self.owner,
            "root": self.root,
            "breadcrumb": self.breadcrumb,
            "fields": self.fields.iter().map(AlbumField::to_json).collect::<Vec<_>>(),
            "group_field": self.group_field,
            "index_by": self.index_by,
            "walk_by": self.walk_by,
            "walk_by_effective": self.walk_by_effective,
            "walk_by_origin": self.walk_by_origin,
            "index_group_by": self.index_group_by,
            "index_facets": self.index_facets,
            "records": self.records,
            "groups": self.groups.iter().map(|group| json!({
                "value": group.value,
                "label": group.label,
                "count": group.count,
                "peek": group.peek,
            })).collect::<Vec<_>>(),
            "needs_status": self.needs_status,
            "needs_area": self.needs_area,
            "slices": self.slices.iter().map(AlbumAreaSlice::to_json).collect::<Vec<_>>(),
            "last_record": self.last_record,
            "index": { "state": self.index.as_str() },
            "walk": self.walk.to_json(),
            "tracks": self.tracks.to_json(),
            "issues": self.issues.iter().map(AlbumIssue::to_json).collect::<Vec<_>>(),
        });
        if let Some(prose) = &self.prose {
            entry["prose"] = prose.clone();
        }
        entry
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumCounts {
    pub(crate) albums: usize,
    pub(crate) records: usize,
    pub(crate) roots: usize,
    pub(crate) errors: usize,
    pub(crate) warnings: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumReport {
    pub(crate) albums: Vec<AlbumReportEntry>,
    pub(crate) catalogs: Vec<AlbumCatalogRecord>,
    pub(crate) counts: AlbumCounts,
    /// What a `root` field can be set to, in root order: `roots[]` rows.
    /// Filled when a discovered album has such a field.
    pub(crate) roots: Vec<RootRow>,
    pub(crate) io_errors: Vec<String>,
}

pub(crate) struct AlbumProjection {
    pub(crate) entry: AlbumReportEntry,
    pub(crate) index_plan: index::IndexPlan,
    pub(crate) walk_edits: Vec<FileEdit>,
    pub(crate) track_plan: TrackPlan,
    /// What `entry.prose` was built from, for a reader that needs part of
    /// the plan.
    pub(crate) prose: Option<ProseProjection>,
    /// Record path to the fingerprint a guarded update expects. Filled only
    /// for a bound album.
    pub(crate) fingerprints: HashMap<String, String>,
    pub(crate) io_errors: Vec<String>,
}

impl AlbumReport {
    pub(crate) fn ok(&self) -> bool {
        self.counts.errors == 0 && self.io_errors.is_empty()
    }

    pub(crate) fn filter_root(&mut self, root: &str) {
        self.albums
            .retain(|entry| entry.root.as_deref() == Some(root));
        self.catalogs
            .retain(|catalog| catalog.root.as_deref() == Some(root));
        self.recount();
    }

    /// Filter to owned albums structurally under `area_query` plus root
    /// albums carrying a direct slice for that area. Returns the matched
    /// vault-relative area path when `area_query` resolves to a live non-inbox
    /// area.
    pub(crate) fn filter_area(
        &mut self,
        area_query: &str,
        snapshot: &VaultSnapshot,
    ) -> Option<String> {
        let target = resolve_area_filter_target(area_query, snapshot);
        let Some(target_path) = target else {
            self.albums.clear();
            self.catalogs.clear();
            self.recount();
            return None;
        };
        let target_slash = display_slash(&target_path);
        let index = snapshot.index();
        let buffers = snapshot
            .files
            .iter()
            .map(|(path, file)| (display_slash(path), file.header.clone()))
            .collect::<Vec<_>>();
        let source = IndexedHomeSource::from_buffers(&index, &buffers);
        let mut resolver = HomeResolver::new(source);
        self.albums.retain(|entry| {
            if entry.root_album {
                entry
                    .slices
                    .iter()
                    .any(|slice| slice.area_path == target_slash)
            } else {
                let home = resolver.resolve_note(Path::new(&entry.path));
                home.key != "@unfiled"
                    && home
                        .residence_chain
                        .iter()
                        .any(|path| path == &target_slash)
            }
        });
        self.catalogs.retain(|catalog| {
            if catalog.path == target_slash {
                return true;
            }
            let home = resolver.resolve_note(Path::new(&catalog.path));
            home.key != "@unfiled"
                && home
                    .residence_chain
                    .iter()
                    .any(|path| path == &target_slash)
        });
        self.recount();
        Some(target_slash)
    }

    fn recount(&mut self) {
        let roots = self
            .albums
            .iter()
            .filter_map(|entry| entry.root.clone())
            .collect::<BTreeSet<_>>()
            .len();
        let records = self.albums.iter().map(|entry| entry.records).sum();
        let (mut errors, mut warnings) = (0, 0);
        for issue in self.albums.iter().flat_map(|entry| entry.issues.iter()) {
            match issue.severity {
                AlbumIssueSeverity::Error => errors += 1,
                AlbumIssueSeverity::Warning => warnings += 1,
                AlbumIssueSeverity::Info => {}
            }
        }
        for issue in self
            .catalogs
            .iter()
            .flat_map(|catalog| catalog.issues.iter())
        {
            match issue.severity {
                AlbumIssueSeverity::Error => errors += 1,
                AlbumIssueSeverity::Warning => warnings += 1,
                AlbumIssueSeverity::Info => {}
            }
        }
        self.counts = AlbumCounts {
            albums: self.albums.len(),
            records,
            roots,
            errors,
            warnings,
        };
    }

    pub(crate) fn to_json(&self) -> Value {
        let mut report = json!({
            "ok": self.ok(),
            "schema_version": SCHEMA_VERSION,
            "capabilities": super::ALBUM_SCHEMA_CAPABILITIES_V1
                .iter()
                .copied()
                .chain(["prose_albums_v1", "prose_align_v1"])
                .collect::<Vec<_>>(),
            "albums": self.albums.iter().map(AlbumReportEntry::to_json).collect::<Vec<_>>(),
            "catalogs": self.catalogs.iter().map(AlbumCatalogRecord::to_json).collect::<Vec<_>>(),
            "counts": {
                "albums": self.counts.albums,
                "records": self.counts.records,
                "roots": self.counts.roots,
                "errors": self.counts.errors,
                "warnings": self.counts.warnings,
            },
        });
        if self.albums.iter().any(|entry| entry.root_field.is_some()) {
            report["roots"] = json!(self.roots);
        }
        report
    }
}

/// Build the shared list/check report from a discovered registry.
pub(crate) fn build_report(
    registry: &AlbumRegistry,
    snapshot: &VaultSnapshot,
) -> AlbumReport {
    let mut catalog = RecordCatalog::new(&registry.vault_root);
    let mut folder_io = Vec::new();
    let forest =
        registry_needs_areas(registry).then(|| AreaForest::of(snapshot));
    let areas = forest.as_ref().map(AreaForest::as_context);
    let mut albums = registry
        .albums
        .iter()
        .map(|entry| {
            let folder = catalog.folder(&entry.declaration.stem).clone();
            let projection = project_album_from_folder_with_areas(
                entry,
                &folder,
                &registry.vault_root,
                areas,
            );
            folder_io.extend(projection.io_errors);
            projection.entry
        })
        .collect::<Vec<_>>();
    albums.sort_by(|left, right| left.path.cmp(&right.path));
    let catalogs = catalog::plan_catalogs(snapshot, registry).records();
    let mut io_errors = match &registry.health {
        DiscoveryHealth::Partial(errors) => errors.clone(),
        DiscoveryHealth::Complete | DiscoveryHealth::TargetOnly => Vec::new(),
    };
    io_errors.extend(folder_io);
    let roots = areas
        .filter(|_| albums.iter().any(|entry| entry.root_field.is_some()))
        .map(|areas| areas.roots().open().map(RootNode::row).collect())
        .unwrap_or_default();
    let mut report = AlbumReport {
        albums,
        catalogs,
        counts: AlbumCounts {
            albums: 0,
            records: 0,
            roots: 0,
            errors: 0,
            warnings: 0,
        },
        roots,
        io_errors,
    };
    report.recount();
    report
}

pub(crate) fn registry_needs_areas(registry: &AlbumRegistry) -> bool {
    registry.albums.iter().any(album_needs_areas)
}

/// Whether an album's report reads the vault's areas and roots.
pub(crate) fn album_needs_areas(entry: &AlbumEntry) -> bool {
    entry.parent_kind == Some("root")
        || entry
            .declaration
            .record_type
            .as_ref()
            .is_some_and(AreaLookup::needed_for)
}

pub(crate) fn project_album(
    entry: &AlbumEntry,
    catalog: &mut RecordCatalog,
) -> AlbumProjection {
    let vault_root = catalog.vault_root().to_path_buf();
    let folder = catalog.folder(&entry.declaration.stem);
    let folder_owned = folder.clone();
    let lookup =
        album_needs_areas(entry).then(|| AreaLookup::load(&vault_root));
    project_album_from_folder_with_areas(
        entry,
        &folder_owned,
        &vault_root,
        lookup.as_ref().map(|lookup| lookup.as_context()),
    )
}

pub(crate) fn project_album_from_folder_with_areas(
    entry: &AlbumEntry,
    folder: &FolderIndex,
    vault_root: &Path,
    areas: Option<AreaContext<'_>>,
) -> AlbumProjection {
    let declaration = &entry.declaration;
    let record_type = declaration.record_type.as_ref().or_else(|| {
        entry
            .usable_type
            .as_ref()
            .map(|sourced| &sourced.record_type)
    });
    let mut io_errors = folder
        .diagnostics()
        .iter()
        .map(|diagnostic| {
            format!("{}: {}", declaration.path, diagnostic.message)
        })
        .collect::<Vec<_>>();
    for note in folder.notes() {
        for diagnostic in &note.diagnostics {
            if diagnostic.code == RecordDiagnosticCode::NoteRead {
                io_errors.push(format!(
                    "{}: {}",
                    note.relative_path.to_string_lossy().replace('\\', "/"),
                    diagnostic.message
                ));
            }
        }
    }
    let members: Vec<GroupingRecord> = folder
        .notes()
        .iter()
        .map(GroupingRecord::from_indexed)
        .collect();
    let mut member_texts = HashMap::new();
    for note in folder.notes() {
        let path = note.relative_path.to_string_lossy().replace('\\', "/");
        match std::fs::read_to_string(vault_root.join(&note.relative_path)) {
            Ok(text) => {
                member_texts.insert(path, text);
            }
            Err(error) => {
                if !note.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code == RecordDiagnosticCode::NoteRead
                }) {
                    io_errors
                        .push(format!("{path}: failed to read file: {error}"));
                }
            }
        }
    }
    let fields: Vec<AlbumField> = record_type
        .map(|record_type| {
            record_type
                .fields
                .iter()
                .map(|field| {
                    AlbumField::from_record_field(
                        field,
                        declaration.schema_field_lines.get(&field.key).copied(),
                        folder,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let schema_fields: &[RecordField] = record_type
        .map(|record_type| record_type.fields.as_slice())
        .unwrap_or(&[]);
    let story = Story::of(declaration, entry.prose_ready(), &members);
    let grouping = group_album_records(
        declaration,
        schema_fields,
        &members,
        story.as_ref(),
        index_roots(schema_fields, areas),
    );
    let complete = folder_complete(folder);
    let plural = resolved_plural(declaration);
    let singular = resolved_singular(declaration);
    let nouns = index::RecordNouns {
        singular: &singular,
        plural: &plural,
    };
    let mut plan = index::plan_index(
        &declaration.path,
        entry.contents.as_deref(),
        &declaration.stem,
        &nouns,
        schema_fields,
        &grouping,
        declaration.index_by.as_deref(),
        members.len(),
        complete,
    );
    let album_invalid = entry
        .findings
        .iter()
        .any(|finding| finding.severity == AlbumIssueSeverity::Error);
    if album_invalid {
        plan.state = IndexState::Damaged;
        plan.edit = None;
        plan.findings
            .retain(|finding| finding.code != "album_index_stale");
        if !plan
            .findings
            .iter()
            .any(|finding| finding.code == "album_index_damaged")
        {
            plan.findings.push(AlbumFinding {
                code: "album_index_damaged",
                severity: AlbumIssueSeverity::Error,
                path: declaration.path.clone(),
                line_number: None,
                key_path: None,
                message: format!(
                    "{}: album is invalid; the records index was left unchanged",
                    declaration.path
                ),
                suggestions: vec![
                    "repair the album findings, then run `bob albums sync`".to_owned(),
                ],
            });
        }
    }
    let walk_plan = walk::plan_album_walk(
        declaration,
        folder,
        &[],
        |relative| member_texts.get(&relative.replace('\\', "/")).cloned(),
        WalkScope::All,
        areas,
    );
    let track_plan = tracks_sync::plan_tracks(
        declaration,
        &members,
        &member_texts,
        vault_root,
        album_invalid || !complete,
        story.as_ref(),
        areas,
    );
    io_errors.extend(track_plan.io_errors.iter().cloned());
    let prose = prose_report::project_prose(entry, &members, vault_root);
    let prose_findings: &[AlbumFinding] =
        prose.as_ref().map_or(&[], |prose| &prose.findings);
    io_errors.extend(prose.iter().flat_map(|prose| prose.io_errors.clone()));
    let mut walk_counts = AlbumWalkCounts {
        current: 0,
        missing: 0,
        stale: 0,
        damaged: 0,
    };
    for record in &walk_plan.records {
        match record.state {
            WalkLineState::Current => walk_counts.current += 1,
            WalkLineState::Missing => walk_counts.missing += 1,
            WalkLineState::Stale => walk_counts.stale += 1,
            WalkLineState::Damaged => walk_counts.damaged += 1,
        }
    }
    let walk_report = AlbumWalkReport {
        state: walk_plan.state,
        total: walk_plan.total,
        counts: walk_counts,
        order: walk_plan.order.clone(),
        groups: walk_plan.groups.clone(),
    };
    let mut walk_findings: Vec<AlbumFinding> = Vec::new();
    match walk_plan.state {
        AlbumWalkState::Stale => {
            let pending = walk_report.counts.missing + walk_report.counts.stale;
            walk_findings.push(AlbumFinding {
                code: "album_walk_stale",
                severity: AlbumIssueSeverity::Warning,
                path: declaration.path.clone(),
                line_number: None,
                key_path: None,
                message: format!(
                    "the record walk in {} is stale ({pending} of {} need lines); run `bob albums sync`",
                    declaration.path,
                    walk_report.total,
                ),
                suggestions: vec!["bob albums sync".to_owned()],
            });
        }
        AlbumWalkState::Damaged => {
            let first = walk_plan
                .warnings
                .first()
                .map(|warning| warning.path.as_str())
                .or_else(|| {
                    walk_plan.records.iter().find_map(|record| {
                        (record.state == WalkLineState::Damaged)
                            .then_some(record.slot.member.path.as_str())
                    })
                })
                .unwrap_or("unknown");
            walk_findings.push(AlbumFinding {
                code: "album_walk_damaged",
                severity: AlbumIssueSeverity::Warning,
                path: declaration.path.clone(),
                line_number: None,
                key_path: None,
                message: format!(
                    "{} has {} records with damaged walk lines (first: {first}); delete the offending lines and run `bob albums sync`",
                    declaration.path, walk_report.counts.damaged,
                ),
                suggestions: vec!["bob albums sync".to_owned()],
            });
        }
        AlbumWalkState::Held
        | AlbumWalkState::Empty
        | AlbumWalkState::Current => {}
    }
    let mut issues: Vec<AlbumIssue> = entry
        .findings
        .iter()
        .chain(plan.findings.iter())
        .chain(walk_findings.iter())
        .chain(track_plan.findings.iter())
        .chain(prose_findings)
        .map(AlbumIssue::from_finding)
        .collect();
    issues.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.line.cmp(&right.line))
            .then_with(|| left.code.cmp(right.code))
            .then_with(|| left.message.cmp(&right.message))
    });
    let schema_fingerprint = record_type.map(|record_type| {
        schema_fingerprint(
            record_type,
            declaration.plural.as_deref(),
            &declaration.walk_by_selection(),
            &declaration.tracks,
            declaration.prose.as_ref(),
        )
    });
    let fingerprints = match (&prose, &schema_fingerprint) {
        (Some(_), Some(schema_fingerprint)) => member_texts
            .iter()
            .map(|(path, text)| {
                let fingerprint = match parse_frontmatter_mapping(text) {
                    Some(mapping) => {
                        record_fingerprint(&mapping, schema_fingerprint)
                    }
                    None => empty_record_fingerprint(schema_fingerprint),
                };
                (path.clone(), fingerprint)
            })
            .collect(),
        _ => HashMap::new(),
    };
    let prose_json = prose
        .as_ref()
        .map(|prose| prose.to_json(&|path| fingerprints.get(path).cloned()));
    let singular = declaration
        .plural
        .as_ref()
        .map(|_| resolved_singular(declaration));
    let root_album = entry.parent_kind == Some("root");
    let (walk_by_effective, walk_by_origin) =
        declaration.resolve_effective_walk(root_album);
    let (slices, needs_area) = compute_area_slices(
        entry,
        declaration,
        schema_fields,
        &members,
        story.as_ref(),
        &walk_plan,
        areas,
    );
    AlbumProjection {
        entry: AlbumReportEntry {
            stem: declaration.stem.clone(),
            path: declaration.path.clone(),
            title: declaration.title.clone(),
            emoji: declaration.emoji.clone(),
            summary: declaration.summary.clone(),
            noun: declaration.noun_claim.clone(),
            label: declaration.label.clone(),
            plural: declaration.plural.clone(),
            singular,
            dated_notes: record_type.map(|record_type| record_type.dated_notes),
            legacy: record_type.map(|record_type| record_type.legacy.clone()),
            schema_fingerprint,
            parent: stem_of_parent(entry.parent_path.as_deref()),
            parent_kind: entry.parent_kind,
            root_album,
            owner: entry.owner.clone(),
            root: entry.root.clone(),
            breadcrumb: entry.breadcrumb.clone(),
            fields,
            group_field: grouping.group_field,
            root_field: root_field(schema_fields)
                .map(|field| field.key.clone()),
            index_by: declaration.index_by.clone(),
            walk_by: declaration.walk_by.clone(),
            walk_by_effective: walk_by_effective.map(str::to_owned),
            walk_by_origin,
            index_group_by: declaration.index_group_by.clone(),
            index_facets: grouping.index_facets,
            records: members.len(),
            groups: grouping.groups,
            needs_status: grouping.needs_status,
            needs_area,
            slices,
            last_record: grouping.last_record,
            index: plan.state,
            walk: walk_report,
            tracks: track_plan.report.clone(),
            prose: prose_json,
            issues,
        },
        index_plan: plan,
        walk_edits: walk_plan.edits,
        track_plan,
        prose,
        fingerprints,
        io_errors,
    }
}

fn resolve_area_filter_target(
    query: &str,
    snapshot: &VaultSnapshot,
) -> Option<PathBuf> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })
        .unwrap_or(trimmed)
        .trim();
    let target = wikilink_path_target(unquoted).unwrap_or_else(|| {
        unquoted
            .strip_suffix(".md")
            .or_else(|| unquoted.strip_suffix(".MD"))
            .unwrap_or(unquoted)
            .to_owned()
    });
    if target.is_empty() {
        return None;
    }
    let link = format!("[[{target}]]");
    resolve_live_area_path(snapshot, &link)
}

/// The area each record counts for on Area Cards: the one its `area` field
/// names, or the nearest one at or above its root.
fn record_slice_area(
    field: &RecordField,
    record: &GroupingRecord,
    areas: AreaContext<'_>,
) -> Option<PathBuf> {
    match field.kind {
        FieldKind::Root => record_root(field, record, areas.roots())?
            .area
            .as_ref()
            .map(|area| area.path.clone()),
        _ => record_area_path(field, record, areas),
    }
}

fn compute_area_slices(
    entry: &AlbumEntry,
    declaration: &AlbumDeclaration,
    schema_fields: &[RecordField],
    members: &[GroupingRecord],
    story: Option<&Story>,
    walk_plan: &walk::AlbumWalkPlan,
    areas: Option<AreaContext<'_>>,
) -> (Vec<AlbumAreaSlice>, usize) {
    if entry.parent_kind != Some("root") {
        return (Vec::new(), 0);
    }
    let area_field = schema_fields.iter().find(|field| {
        field.key == "area"
            && matches!(field.kind, FieldKind::Area)
            && !field.list
    });
    let Some(area_field) = area_field.or_else(|| root_field(schema_fields))
    else {
        return (Vec::new(), members.len());
    };
    let Some(areas) = areas else {
        return (Vec::new(), members.len());
    };
    let mut by_area: HashMap<PathBuf, Vec<&GroupingRecord>> = HashMap::new();
    let mut needs_area = 0usize;
    for member in members {
        match record_slice_area(area_field, member, areas) {
            Some(area_path) => {
                by_area.entry(area_path).or_default().push(member);
            }
            None => {
                needs_area += 1;
            }
        }
    }
    let walk_order: Vec<String> = if !walk_plan.records.is_empty() {
        walk_plan
            .records
            .iter()
            .map(|record| record.slot.member.path.clone())
            .collect()
    } else {
        walk::album_walk_order(declaration, members, Some(areas))
    };
    let mut slices = Vec::new();
    for node in area_outline_preorder(areas.snapshot, areas.graph) {
        let Some(slice_members) = by_area.remove(&node.path) else {
            continue;
        };
        let slice_paths: HashSet<&str> = slice_members
            .iter()
            .map(|member| member.path.as_str())
            .collect();
        let first_record_path = walk_order
            .iter()
            .find(|path| slice_paths.contains(path.as_str()))
            .cloned()
            .unwrap_or_else(|| {
                let mut sorted = slice_members.clone();
                sorted.sort_by(|l, r| title_order(l, r));
                sorted[0].path.clone()
            });
        let last_record = slice_members
            .iter()
            .filter_map(|member| member.created)
            .max()
            .map(|date| date.format("%Y-%m-%d").to_string());
        let slice_owned: Vec<GroupingRecord> =
            slice_members.iter().copied().cloned().collect();
        let slice_grouping = group_album_records(
            declaration,
            schema_fields,
            &slice_owned,
            story,
            index_roots(schema_fields, Some(areas)),
        );
        let lead = slice_grouping.groups.first().map(|group| AlbumSliceLead {
            value: group.value.clone(),
            label: group.label.clone(),
            count: group.count,
            peek: group.peek.clone(),
        });
        slices.push(AlbumAreaSlice {
            area_path: display_slash(&node.path),
            area_stem: node.stem.clone(),
            area_title: node.title.clone(),
            count: slice_members.len(),
            last_record,
            lead,
            first_record_path,
        });
    }
    needs_area += by_area.values().map(Vec::len).sum::<usize>();
    (slices, needs_area)
}

/// Shared report and writer fingerprint calculation. A missing plural uses
/// the same empty-string argument as the schema's semantic hash. The
/// authored `walk_by` selection binds into the fingerprint: `Absent` keeps
/// the hash byte-identical to the schema-only hash, `Disabled` (`walk_by:
/// false`) binds distinctly from `Absent`, and `Field(field)` derives an
/// opaque hash from that base plus the field key with an unambiguous,
/// domain-separated encoding. The `tracks:` selection binds the same way: an
/// unset or default selection keeps the walk hash byte-identical (YAML
/// formatting and source lines never affect it), while an explicit list,
/// `false`, or invalid value derives an opaque hash. So does the `prose:`
/// block: an album without one keeps its hash exactly.
pub(crate) fn schema_fingerprint(
    record_type: &RecordType,
    plural: Option<&str>,
    walk_by: &WalkBySelection,
    tracks: &TrackSelection,
    prose: Option<&ProseBlock>,
) -> String {
    let base = album_schema_fingerprint(
        &record_type.id,
        &record_type.label,
        plural.unwrap_or(""),
        record_type,
    );
    let walked = match walk_by {
        WalkBySelection::Absent => base,
        WalkBySelection::Disabled => {
            let bytes = serde_json::to_vec(&serde_json::json!([
                "bob-album-walk-by-v1",
                base,
                false,
            ]))
            .expect("walk fingerprint model is serializable");
            format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
        }
        WalkBySelection::Field(selected) => {
            let bytes = serde_json::to_vec(&serde_json::json!([
                "bob-album-walk-by-v1",
                base,
                selected,
            ]))
            .expect("walk fingerprint model is serializable");
            format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
        }
    };
    let tracked = match tracks {
        TrackSelection::Default => walked,
        TrackSelection::Off | TrackSelection::Invalid => {
            let tag = match tracks {
                TrackSelection::Off => "off",
                _ => "invalid",
            };
            let bytes = serde_json::to_vec(&serde_json::json!([
                "bob-album-tracks-v1",
                walked,
                tag,
            ]))
            .expect("tracks fingerprint model is serializable");
            format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
        }
        TrackSelection::Listed(keys) => {
            let mut ordered = keys.clone();
            ordered.sort();
            let bytes = serde_json::to_vec(&serde_json::json!([
                "bob-album-tracks-v1",
                walked,
                "listed",
                ordered,
            ]))
            .expect("tracks fingerprint model is serializable");
            format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
        }
    };
    let Some(block) = prose else {
        return tracked;
    };
    // `sections` is a mapping, so its authored order means nothing.
    let sections = block
        .sections
        .iter()
        .map(|(choice, heading)| (choice.as_str(), heading.as_str()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let bytes = serde_json::to_vec(&json!([
        "bob-album-prose-v1",
        tracked,
        block.valid,
        block.note,
        block.section_field,
        sections,
    ]))
    .expect("prose fingerprint model is serializable");
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

pub(crate) fn resolved_plural(declaration: &AlbumDeclaration) -> String {
    declaration
        .plural
        .clone()
        .or_else(|| {
            declaration
                .noun_claim
                .as_deref()
                .map(|noun| format!("{noun}s"))
        })
        .unwrap_or_else(|| "records".to_owned())
}

pub(crate) fn resolved_singular(declaration: &AlbumDeclaration) -> String {
    if let Some(label) = declaration.label.as_deref() {
        return album_singular(label);
    }
    if let Some(noun) = declaration.noun_claim.as_deref() {
        return album_singular(&album_label(noun));
    }
    "record".to_owned()
}

fn stem_of_parent(path: Option<&Path>) -> Option<String> {
    path.and_then(|path| path.file_stem())
        .and_then(|stem| stem.to_str())
        .map(str::to_owned)
}

fn severity_name(severity: AlbumIssueSeverity) -> &'static str {
    match severity {
        AlbumIssueSeverity::Error => "error",
        AlbumIssueSeverity::Warning => "warning",
        AlbumIssueSeverity::Info => "info",
    }
}

#[cfg(test)]
mod tests {
    use super::album_schema_fingerprint;
    use crate::native::albums::parse_album_declaration;
    use std::path::Path;

    const SCHEMA: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "record:\n",
        "  noun: restaurant\n",
        "  label: Restaurant\n",
        "  plural: restaurants\n",
        "  dated_notes: true\n",
        "  fields:\n",
        "    status:\n",
        "      required: true\n",
        "      values:\n",
        "        to_try: Try\n",
        "        liked: Like\n",
        "    category: {suggest: true}\n",
        "  legacy: [lid, source_*]\n",
        "---\n",
    );

    fn fingerprint(source: &str) -> String {
        let declaration = parse_album_declaration(Path::new("eat.md"), source)
            .expect("album declaration");
        let record_type = declaration.record_type.as_ref().expect("schema");
        album_schema_fingerprint(
            &record_type.id,
            &record_type.label,
            declaration.plural.as_deref().expect("resolved plural"),
            record_type,
        )
    }

    #[test]
    fn album_schema_fingerprint_ignores_yaml_formatting() {
        let flow_style = concat!(
            "---\n",
            "type: [[album]]\n",
            "record: {noun: restaurant, label: Restaurant, plural: restaurants, ",
            "dated_notes: true, fields: {status: {required: true, values: ",
            "{to_try: Try, liked: Like}}, category: {suggest: true}}, ",
            "legacy: [lid, source_*]}\n",
            "---\n",
        );
        assert_eq!(fingerprint(SCHEMA), fingerprint(flow_style));
    }

    #[test]
    fn album_schema_fingerprint_tracks_order_and_semantic_changes() {
        let baseline = fingerprint(SCHEMA);
        let reordered = SCHEMA.replace(
            "    status:\n      required: true\n      values:\n        to_try: Try\n        liked: Like\n    category: {suggest: true}\n",
            "    category: {suggest: true}\n    status:\n      required: true\n      values:\n        to_try: Try\n        liked: Like\n",
        );
        assert_ne!(baseline, fingerprint(&reordered));

        assert_ne!(
            baseline,
            fingerprint(&SCHEMA.replace("label: Restaurant", "label: Eatery"))
        );
        assert_ne!(
            baseline,
            fingerprint(&SCHEMA.replace("required: true", "required: false"))
        );
        assert_ne!(
            baseline,
            fingerprint(&SCHEMA.replace("liked: Like", "enjoyed: Like"))
        );
        assert_ne!(
            baseline,
            fingerprint(&SCHEMA.replace("liked: Like", "liked: Love"))
        );
        assert_ne!(
            baseline,
            fingerprint(&SCHEMA.replace(
                "        liked: Like\n",
                "        liked: Like\n      numbered: true\n",
            ))
        );
        assert_ne!(
            baseline,
            fingerprint(&SCHEMA.replace(
                "        liked: Like\n",
                "        liked: Like\n      numbered: false\n",
            ))
        );
    }

    #[test]
    fn undescribed_fixture_fingerprint_is_pinned() {
        const UNDESCRIBED: &str =
            "sha256:e3dd827af81199e7b11972cef7a4b58755ce0701e6ee773551b8baa6461540a2";
        assert_eq!(fingerprint(SCHEMA), UNDESCRIBED);
        let mapping_form = SCHEMA
            .replace("        to_try: Try\n", "        to_try: {label: Try}\n");
        assert_eq!(fingerprint(SCHEMA), fingerprint(&mapping_form));
        let described = SCHEMA.replace(
            "        to_try: Try\n",
            "        to_try:\n          label: Try\n          description: On the list, not eaten yet.\n",
        );
        assert_ne!(fingerprint(SCHEMA), fingerprint(&described));
    }
}
