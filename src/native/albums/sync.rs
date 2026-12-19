//! `bob albums sync`: rebuild stale records indexes and owner catalogs
//! through one guarded host-catalog transaction.
//!
//! Planning composes the album-index projection with the owner-catalog
//! planner from one snapshot. Standalone execution uses the shared
//! lock/pre-sync/commit/post-sync lifecycle; nightly calls the lock-free
//! core while its outer runner owns those steps.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use serde_json::{json, Value};
use similar::TextDiff;

use super::{
    catalog::{self, AlbumCatalogRecord, CatalogState},
    index::IndexState,
    registry::{AlbumRegistry, DiscoveryHealth},
    report::{self, AlbumIssue, AlbumReportEntry},
    tracks_sync::TrackEdit,
    walk::{plan_album_walk, WalkScope},
};
use crate::native::{
    capture::StagedTextFile,
    host_catalog::txn::PlannedRemoval,
    host_catalog::{
        self, apply_and_commit, CommitInfo, FileEdit, PlannedTxn,
        ReadDependencies, TxnResult,
    },
    notebooks::snapshot::VaultSnapshot,
    ob::{self, ChildEnv},
    records::RecordCatalog,
    style::Styler,
    vault_rewrite::TxnFailure,
};

const SCHEMA_VERSION: u32 = 1;

fn only_known_album_member_read_errors(
    errors: &[String],
    registry: &AlbumRegistry,
) -> bool {
    !errors.is_empty()
        && errors.iter().all(|error| {
            let Some((path, _)) = error.split_once(": failed to read file:")
            else {
                return false;
            };
            let path = Path::new(path);
            registry.albums.iter().any(|album| {
                path.parent() == Some(Path::new(&album.declaration.stem))
            })
        })
}

#[derive(Debug, Clone)]
pub(crate) struct ChangedFile {
    pub(crate) path: String,
    pub(crate) before: String,
    pub(crate) after: String,
    pub(crate) kind: &'static str,
    pub(crate) action: &'static str,
}

impl ChangedFile {
    fn diff(&self) -> String {
        TextDiff::from_lines(&self.before, &self.after)
            .unified_diff()
            .context_radius(3)
            .header(&format!("a/{}", self.path), &format!("b/{}", self.path))
            .to_string()
    }
}

/// Shared album-index plan exported for the owner-catalog phase. It carries
/// the same edits and input guards used by standalone and nightly sync.
#[derive(Debug, Clone)]
pub(crate) struct IndexSyncPlan {
    pub(crate) albums: Vec<AlbumReportEntry>,
    pub(crate) edits: Vec<FileEdit>,
    pub(crate) walk_edits: Vec<FileEdit>,
    pub(crate) track_edits: Vec<TrackEdit>,
    pub(crate) removals: Vec<PlannedRemoval>,
    pub(crate) dependencies: ReadDependencies,
    pub(crate) io_errors: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct CombinedSyncPlan {
    pub(crate) albums: Vec<AlbumReportEntry>,
    pub(crate) catalogs: Vec<AlbumCatalogRecord>,
    pub(crate) changes: Vec<ChangedFile>,
    pub(crate) edits: Vec<PreparedEdit>,
    pub(crate) removals: Vec<PlannedRemoval>,
    pub(crate) dependencies: ReadDependencies,
    pub(crate) io_errors: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedEdit {
    edit: FileEdit,
    kind: &'static str,
    action: &'static str,
    target_existed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct SyncContext {
    pub(crate) albums: Vec<AlbumReportEntry>,
    pub(crate) catalogs: Vec<AlbumCatalogRecord>,
    pub(crate) changes: Vec<ChangedFile>,
    pub(crate) io_errors: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct SyncReport {
    pub(crate) dry_run: bool,
    pub(crate) albums: Vec<AlbumReportEntry>,
    pub(crate) catalogs: Vec<AlbumCatalogRecord>,
    pub(crate) changes: Vec<ChangedFile>,
    pub(crate) commit: Option<CommitInfo>,
    pub(crate) sync_pre: Option<&'static str>,
    pub(crate) sync_post: Option<&'static str>,
    pub(crate) warnings: Vec<String>,
    pub(crate) io_errors: Vec<String>,
    pub(crate) failure: Option<TxnFailure>,
}

impl SyncReport {
    fn failed(dry_run: bool, failure: TxnFailure) -> Self {
        Self {
            dry_run,
            albums: Vec::new(),
            catalogs: Vec::new(),
            changes: Vec::new(),
            commit: None,
            sync_pre: None,
            sync_post: None,
            warnings: Vec::new(),
            io_errors: Vec::new(),
            failure: Some(failure),
        }
    }

    fn damaged(&self) -> bool {
        self.albums
            .iter()
            .any(|album| album.index == IndexState::Damaged)
            || self
                .catalogs
                .iter()
                .any(|catalog| catalog.state == CatalogState::Damaged)
    }

    fn ok(&self) -> bool {
        self.failure.is_none() && self.io_errors.is_empty() && !self.damaged()
    }

    pub(crate) fn exit_code(&self) -> i32 {
        i32::from(!self.ok())
    }

    pub(crate) fn to_json(&self) -> Value {
        let findings = self
            .albums
            .iter()
            .flat_map(|album| album.issues.iter().map(AlbumIssue::to_json))
            .chain(self.catalogs.iter().flat_map(|catalog| {
                catalog.issues.iter().map(AlbumIssue::to_json)
            }))
            .collect::<Vec<_>>();
        let records =
            self.albums.iter().map(|album| album.records).sum::<usize>();
        let roots = self
            .albums
            .iter()
            .filter_map(|album| album.root.as_deref())
            .collect::<BTreeSet<_>>()
            .len();
        let mut errors = 0usize;
        let mut warnings = 0usize;
        for issue in self
            .albums
            .iter()
            .flat_map(|album| album.issues.iter())
            .chain(
                self.catalogs
                    .iter()
                    .flat_map(|catalog| catalog.issues.iter()),
            )
        {
            match issue.severity {
                super::AlbumIssueSeverity::Error => errors += 1,
                super::AlbumIssueSeverity::Warning => warnings += 1,
                super::AlbumIssueSeverity::Info => {}
            }
        }
        let mut payload = json!({
            "schema_version": SCHEMA_VERSION,
            "ok": self.ok(),
            "command": "sync",
            "dry_run": self.dry_run,
            "capabilities": super::ALBUM_SCHEMA_CAPABILITIES_V1,
            "changed": self.changes.iter().map(|change| change.path.clone()).collect::<Vec<_>>(),
            "changes": self.changes.iter().map(|change| {
                let mut item = json!({"path": change.path, "action": change.action, "kind": change.kind});
                if self.dry_run {
                    item["diff"] = Value::String(change.diff());
                }
                item
            }).collect::<Vec<_>>(),
            // The entries are the same deterministic index/catalog report used
            // by `albums list` and `albums check`.
            "albums": self.albums.iter().map(AlbumReportEntry::to_json).collect::<Vec<_>>(),
            "catalogs": self.catalogs.iter().map(AlbumCatalogRecord::to_json).collect::<Vec<_>>(),
            "counts": {
                "albums": self.albums.len(),
                "records": records,
                "roots": roots,
                "damaged": self.albums.iter().filter(|album| album.index == IndexState::Damaged).count(),
                "errors": errors,
                "warnings": warnings,
                "walk_lines": self.changes.iter().filter(|change| change.kind == "walk").count(),
                "tracks": self.changes.iter().filter(|change| change.kind == "track").count(),
            },
            "findings": findings,
            "io_errors": self.io_errors,
            "commit": commit_json(self.commit.as_ref()),
            "sync": sync_json(self.sync_pre, self.sync_post),
            "warnings": self.warnings,
        });
        if let Some(failure) = &self.failure {
            payload["error"] = json!({
                "code": failure.code,
                "message": failure.message,
                "hint": failure.hint,
            });
        }
        payload
    }
}

/// Build the shared index plan from one coherent album registry and vault
/// snapshot. Every declaration is guarded by its full preimage; record
/// members are guarded by frontmatter plus direct Markdown folder membership.
pub(crate) fn plan_indexes(
    vault: &Path,
    registry: &AlbumRegistry,
    snapshot: &VaultSnapshot,
) -> Result<IndexSyncPlan, TxnFailure> {
    if let DiscoveryHealth::Partial(errors) = &registry.health {
        if only_known_album_member_read_errors(errors, registry) {
            // A known album's folder projection marks that album held and
            // skips its walk/index edits. Other complete albums remain safe
            // to plan and write independently.
        } else {
            let first = errors
                .first()
                .map(String::as_str)
                .unwrap_or("unknown I/O error");
            let more = errors.len().saturating_sub(1);
            return Err(TxnFailure::new(
            "io",
            if more == 0 {
                format!("the vault scan was incomplete: {first}")
            } else {
                format!("the vault scan was incomplete: {first} (+{more} more)")
            },
            Some(
                "fix unreadable vault paths, then retry; no index was written",
            ),
        ));
        }
    }

    let mut catalog = RecordCatalog::new(vault);
    let area_graph = report::registry_needs_area_graph(registry)
        .then(|| crate::native::areas::graph::build_area_graph(snapshot));
    let areas = area_graph.as_ref().map(|graph| {
        crate::native::records::area::AreaContext { snapshot, graph }
    });
    let mut dependencies = ReadDependencies::default();
    let mut albums = Vec::with_capacity(registry.albums.len());
    let mut edits = Vec::new();
    let mut walk_edits = Vec::new();
    let mut track_edits = Vec::new();
    let mut removals = Vec::new();
    let mut io_errors = Vec::new();
    for album in &registry.albums {
        if let Some(contents) = &album.contents {
            dependencies.insert(
                PathBuf::from(&album.declaration.path),
                Some(contents.clone()),
            );
        }
        let folder = catalog.folder(&album.declaration.stem);
        if folder.diagnostics().is_empty() {
            let members = folder.membership();
            if folder.present() {
                dependencies.insert_directory_membership(
                    PathBuf::from(folder.directory()),
                    Some(members),
                );
            } else {
                dependencies.insert_directory_membership_with_postimage(
                    PathBuf::from(folder.directory()),
                    None,
                    Some(Vec::new()),
                );
            }
        }
        for note in folder.notes() {
            if !note.diagnostics.iter().any(|diagnostic| {
                diagnostic.code
                    == crate::native::records::RecordDiagnosticCode::NoteRead
            }) {
                dependencies.insert_frontmatter(
                    note.relative_path.clone(),
                    note.frontmatter.clone(),
                );
            }
        }
        let projection = report::project_album_from_folder_with_areas(
            album, folder, vault, areas,
        );
        io_errors.extend(projection.io_errors);
        dependencies.extend(projection.track_plan.dependencies.clone());
        track_edits.extend(projection.track_plan.edits.clone());
        removals.extend(projection.track_plan.removals.clone());
        if let Some(edit) = projection.index_plan.edit {
            edits.push(edit);
        }
        walk_edits.extend(projection.walk_edits);
        albums.push(projection.entry);
    }
    albums.sort_by(|left, right| left.path.cmp(&right.path));
    edits.sort_by(|left, right| left.path.cmp(&right.path));
    walk_edits.sort_by(|left, right| left.path.cmp(&right.path));

    // The snapshot is the discovery source for album declarations; require
    // it to contain each declaration preimage used above.
    for album in &registry.albums {
        let path = Path::new(&album.declaration.path);
        if snapshot.contents(path).is_none() {
            return Err(TxnFailure::new(
                "io",
                format!(
                    "{} was not retained for index planning",
                    album.declaration.path
                ),
                Some("repair the unreadable album note, then retry"),
            ));
        }
    }

    Ok(IndexSyncPlan {
        albums,
        edits,
        walk_edits,
        track_edits,
        removals,
        dependencies,
        io_errors,
    })
}

/// Compose index and catalog plans from one snapshot/registry. Edits share
/// one final preimage and postimage per path.
pub(crate) fn plan_sync(
    vault: &Path,
    registry: &AlbumRegistry,
    snapshot: &VaultSnapshot,
) -> Result<CombinedSyncPlan, TxnFailure> {
    let indexes = plan_indexes(vault, registry, snapshot)?;
    let catalogs = catalog::plan_catalogs(snapshot, registry);
    let mut dependencies = indexes.dependencies;
    dependencies.extend(catalog::catalog_read_dependencies(snapshot, registry));
    let catalog_edits = catalogs
        .edits()
        .into_iter()
        .cloned()
        .collect::<Vec<FileEdit>>();
    let tagged: Vec<PreparedEdit> = indexes
        .edits
        .into_iter()
        .map(|edit| PreparedEdit {
            edit,
            kind: "index",
            action: "update",
            target_existed: true,
        })
        .chain(indexes.walk_edits.into_iter().map(|edit| PreparedEdit {
            edit,
            kind: "walk",
            action: "update",
            target_existed: true,
        }))
        .chain(catalog_edits.into_iter().map(|edit| PreparedEdit {
            edit,
            kind: "catalog",
            action: "update",
            target_existed: true,
        }))
        .chain(indexes.track_edits.into_iter().map(|track| PreparedEdit {
            edit: track.edit,
            kind: "track",
            action: track.action,
            target_existed: track.target_existed,
        }))
        .collect();
    let (edits, mut changes) = merge_edits(tagged);
    let removals = indexes.removals;
    for removal in &removals {
        let path = removal
            .target
            .strip_prefix(vault)
            .unwrap_or(&removal.target);
        changes.push(ChangedFile {
            path: slash(path),
            before: String::from_utf8_lossy(&removal.original).into_owned(),
            after: String::new(),
            kind: "track",
            action: "delete",
        });
    }
    changes.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(CombinedSyncPlan {
        albums: indexes.albums,
        catalogs: catalogs.records(),
        changes,
        edits,
        removals,
        dependencies,
        io_errors: indexes.io_errors,
    })
}

fn merge_edits(
    tagged: Vec<PreparedEdit>,
) -> (Vec<PreparedEdit>, Vec<ChangedFile>) {
    let mut by_path: BTreeMap<PathBuf, PreparedEdit> = BTreeMap::new();
    for prepared in tagged {
        let edit = prepared.edit;
        match by_path.remove(&edit.path) {
            None => {
                by_path.insert(
                    edit.path.clone(),
                    PreparedEdit { edit, ..prepared },
                );
            }
            Some(existing) => {
                debug_assert_eq!(
                    existing.kind, prepared.kind,
                    "different sync edit kinds never share a host path"
                );
                debug_assert!(
                    !(is_record_path(&existing.edit.path)
                        && !is_record_path(&edit.path)
                        || !is_record_path(&existing.edit.path)
                            && is_record_path(&edit.path)),
                    "record walk hosts never collide with index/catalog hosts"
                );
                let merged_kind = if existing.kind == prepared.kind {
                    prepared.kind
                } else {
                    // Index and catalog hosts are distinct vault roots, and
                    // walk hosts are always record files, so a collision
                    // across kinds cannot happen; keep the first kind.
                    existing.kind
                };
                let merged = if existing.edit.after == edit.before {
                    FileEdit {
                        path: existing.edit.path,
                        before: existing.edit.before,
                        after: edit.after,
                    }
                } else if edit.after == existing.edit.before {
                    FileEdit {
                        path: existing.edit.path,
                        before: edit.before,
                        after: existing.edit.after,
                    }
                } else {
                    FileEdit {
                        path: existing.edit.path,
                        before: existing.edit.before,
                        after: edit.after,
                    }
                };
                by_path.insert(
                    merged.path.clone(),
                    PreparedEdit {
                        edit: merged,
                        kind: merged_kind,
                        action: existing.action,
                        target_existed: existing.target_existed,
                    },
                );
            }
        }
    }
    let mut edits = Vec::with_capacity(by_path.len());
    let mut changes = Vec::with_capacity(by_path.len());
    for prepared in by_path.into_values() {
        let edit = &prepared.edit;
        changes.push(ChangedFile {
            path: slash(&edit.path),
            before: if prepared.action == "create" {
                String::new()
            } else {
                edit.before.clone()
            },
            after: edit.after.clone(),
            kind: prepared.kind,
            action: prepared.action,
        });
        edits.push(prepared);
    }
    edits.sort_by(|left, right| left.edit.path.cmp(&right.edit.path));
    changes.sort_by(|left, right| left.path.cmp(&right.path));
    (edits, changes)
}

fn is_record_path(path: &Path) -> bool {
    slash(path).contains('/')
}

fn planned_txn(
    vault: &Path,
    plan: CombinedSyncPlan,
) -> PlannedTxn<SyncContext> {
    let verify_changes = plan.changes.clone();
    let files = plan
        .edits
        .iter()
        .map(|prepared| StagedTextFile {
            target: vault.join(&prepared.edit.path),
            target_existed: prepared.target_existed,
            original_target: prepared.edit.before.clone(),
            updated_target: prepared.edit.after.clone(),
        })
        .collect::<Vec<_>>();
    let count = files.len() + plan.removals.len();
    let verify_vault = vault.to_path_buf();
    let verify =
        Box::new(move || verify_current_hosts(&verify_vault, verify_changes));
    PlannedTxn {
        files,
        appends: Vec::new(),
        removals: plan.removals,
        deps: plan.dependencies,
        subject: format!("albums: sync ({count} notes)"),
        verify,
        context: SyncContext {
            albums: plan.albums,
            catalogs: plan.catalogs,
            changes: plan.changes,
            io_errors: plan.io_errors,
        },
        kind: "album",
    }
}

fn verify_current_hosts(
    vault: &Path,
    changes: Vec<ChangedFile>,
) -> Result<(), String> {
    let snapshot = VaultSnapshot::load(vault);
    let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
    if let Some(error) = snapshot.io_errors.first()
        && !only_known_album_member_read_errors(&snapshot.io_errors, &registry)
    {
        return Err(error.clone());
    }
    let report = report::build_report(&registry, &snapshot);
    let catalogs = catalog::plan_catalogs(&snapshot, &registry);
    let mut record_hosts: Vec<String> = Vec::new();
    for change in changes {
        let key = change.path;
        if change.kind == "track" {
            if change.action == "delete" {
                if vault.join(&key).exists() {
                    return Err(format!("{key} still exists after the write"));
                }
            } else if !report
                .albums
                .iter()
                .any(|album| album.tracks.item_state(&key) == Some("current"))
            {
                return Err(format!(
                    "{key} is still not current after the write"
                ));
            }
            continue;
        }
        if let Some(album) =
            report.albums.iter().find(|album| album.path == key)
        {
            if album.index != IndexState::Current {
                return Err(format!(
                    "{key} is still not current after the write"
                ));
            }
            continue;
        }
        if catalog::host_catalog_is_current(catalogs.host(Path::new(&key))) {
            continue;
        }
        // Not an album or a current catalog host: it must be a record walk
        // host. Catalog misses include absent hosts, so only treat slash
        // paths as walk hosts and fail anything else.
        if !key.contains('/') {
            return Err(format!("{key} is still not current after the write"));
        }
        record_hosts.push(key);
    }
    if !record_hosts.is_empty() {
        let mut catalog = crate::native::records::RecordCatalog::new(vault);
        for key in record_hosts {
            let stem = Path::new(&key)
                .parent()
                .and_then(|parent| parent.file_name())
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_owned();
            let Some(album) = registry
                .albums
                .iter()
                .find(|entry| entry.declaration.stem == stem)
            else {
                return Err(format!(
                    "{key} is still not current after the write"
                ));
            };
            let folder = catalog.folder(&album.declaration.stem);
            let walk_areas =
                crate::native::albums::walk::load_area_lookup_for_walk(
                    vault,
                    &album.declaration,
                );
            let plan = plan_album_walk(
                &album.declaration,
                folder,
                &[],
                |relative| std::fs::read_to_string(vault.join(relative)).ok(),
                WalkScope::All,
                walk_areas.as_ref().map(|lookup| lookup.as_context()),
            );
            let stale = plan.edits.iter().any(|edit| {
                edit.path.to_string_lossy().replace('\\', "/") == key
            });
            if stale {
                return Err(format!(
                    "{key} is still not current after the write"
                ));
            }
        }
    }
    Ok(())
}

/// Read-only combined plan. It takes no lock and runs no Git or sync command.
pub(crate) fn dry_run(vault: &Path) -> SyncReport {
    let snapshot = VaultSnapshot::load(vault);
    let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
    let plan = match plan_sync(vault, &registry, &snapshot) {
        Ok(plan) => plan,
        Err(failure) => return SyncReport::failed(true, failure),
    };
    SyncReport {
        dry_run: true,
        albums: plan.albums,
        catalogs: plan.catalogs,
        changes: plan.changes,
        commit: None,
        sync_pre: None,
        sync_post: None,
        warnings: Vec::new(),
        io_errors: plan.io_errors,
        failure: None,
    }
}

fn report_of(result: TxnResult<SyncContext>) -> SyncReport {
    let mut albums = result.context.albums;
    let mut catalogs = result.context.catalogs;
    if result.commit.is_some() {
        for album in &mut albums {
            album.tracks.reconcile(&result.context.changes);
            album.issues.retain(|issue| match issue.code {
                "album_tracks_stale" => album.tracks.has_stale_work(),
                "album_track_orphan" => {
                    album.tracks.has_handmade_orphan(&issue.path)
                }
                "album_track_edited" => album.tracks.is_edited(&issue.path),
                _ => true,
            });
            if result
                .context
                .changes
                .iter()
                .any(|change| change.path == album.path)
            {
                album.index = IndexState::Current;
                album
                    .issues
                    .retain(|issue| issue.code != "album_index_stale");
            }
            let walk_repaired = result.context.changes.iter().any(|change| {
                change.kind == "walk"
                    && Path::new(&change.path)
                        .parent()
                        .and_then(|parent| parent.file_name())
                        .and_then(|name| name.to_str())
                        == Some(album.stem.as_str())
            });
            if walk_repaired && album.walk.state.as_str() == "stale" {
                album.walk.state =
                    crate::native::albums::walk::AlbumWalkState::Current;
                album.walk.counts.current = album.walk.total;
                album.walk.counts.missing = 0;
                album.walk.counts.stale = 0;
                album
                    .issues
                    .retain(|issue| issue.code != "album_walk_stale");
            }
        }
        for catalog in &mut catalogs {
            if result
                .context
                .changes
                .iter()
                .any(|change| change.path == catalog.path)
            {
                catalog.state = CatalogState::Current;
                catalog
                    .issues
                    .retain(|issue| issue.code != "album_catalog_stale");
            }
        }
    }
    SyncReport {
        dry_run: false,
        albums,
        catalogs,
        changes: result.context.changes,
        commit: result.commit,
        sync_pre: Some(result.sync_pre),
        sync_post: Some(result.sync_post),
        warnings: result.post_sync_warning.into_iter().collect(),
        io_errors: result.context.io_errors,
        failure: None,
    }
}

/// Lock-free core for nightly. The caller holds the shared vault lock and
/// owns the surrounding vault-sync cycles.
pub(crate) fn sync_with_existing_lock(
    vault: &Path,
    child_env: &ChildEnv,
) -> SyncReport {
    let snapshot = VaultSnapshot::load(vault);
    let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
    let plan = match plan_sync(vault, &registry, &snapshot) {
        Ok(plan) => plan,
        Err(failure) => return SyncReport::failed(false, failure),
    };
    match apply_and_commit(vault, child_env, planned_txn(vault, plan)) {
        Ok((commit, context)) => report_of(TxnResult {
            commit,
            sync_pre: "skipped",
            sync_post: "skipped",
            post_sync_warning: None,
            context,
        }),
        Err(failure) => SyncReport::failed(false, failure),
    }
}

/// Standalone real execution: shared lock, pre-sync, guarded transaction,
/// one scoped commit, then post-sync only when an index or catalog changed.
pub(crate) fn run_standalone(vault: &Path, json_mode: bool) -> SyncReport {
    let child_env = ob::child_env();
    let captured: RefCell<Option<SyncContext>> = RefCell::new(None);
    let result =
        host_catalog::run_locked(vault, &child_env, json_mode, "album", || {
            let snapshot = VaultSnapshot::load(vault);
            let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
            let plan = plan_sync(vault, &registry, &snapshot)?;
            *captured.borrow_mut() = Some(SyncContext {
                albums: plan.albums.clone(),
                catalogs: plan.catalogs.clone(),
                changes: plan.changes.clone(),
                io_errors: plan.io_errors.clone(),
            });
            Ok(planned_txn(vault, plan))
        });
    match result {
        Ok(result) => report_of(result),
        Err(failure) => {
            let mut report = SyncReport::failed(false, failure);
            if let Some(context) = captured.into_inner() {
                report.albums = context.albums;
                report.catalogs = context.catalogs;
                report.changes = context.changes;
                report.io_errors = context.io_errors;
            }
            report
        }
    }
}

fn commit_json(commit: Option<&CommitInfo>) -> Value {
    match commit {
        Some(commit) => json!({"sha": commit.sha, "subject": commit.subject}),
        None => Value::Null,
    }
}

fn sync_json(pre: Option<&'static str>, post: Option<&'static str>) -> Value {
    match (pre, post) {
        (Some(pre), Some(post)) => json!({"pre": pre, "post": post}),
        _ => Value::Null,
    }
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub(crate) fn print_human(report: &SyncReport) {
    let styler = Styler::detect();
    if let Some(failure) = &report.failure {
        eprintln!("{} {}", styler.red("✗"), failure.message);
        if let Some(hint) = &failure.hint {
            eprintln!("  {}", styler.dim(hint));
        }
    }
    for error in &report.io_errors {
        eprintln!("{} {error}", styler.red("✗"));
    }
    for album in &report.albums {
        if album.index == IndexState::Damaged {
            for issue in &album.issues {
                if issue.severity == super::AlbumIssueSeverity::Error {
                    println!(
                        "{} {} [{}] {}",
                        styler.red("✗"),
                        issue.path,
                        issue.code,
                        issue.message
                    );
                }
            }
        }
    }
    for catalog in &report.catalogs {
        if catalog.state == CatalogState::Damaged {
            for issue in &catalog.issues {
                if issue.severity == super::AlbumIssueSeverity::Error {
                    let line = issue
                        .line
                        .map(|line| format!(":{line}"))
                        .unwrap_or_default();
                    println!(
                        "{} {}{line} [{}] {}",
                        styler.red("✗"),
                        issue.path,
                        issue.code,
                        issue.message
                    );
                }
            }
        }
    }
    print_track_findings(report, &styler);
    if report.dry_run {
        for change in &report.changes {
            print!("{}", color_diff(&change.diff(), &styler));
        }
        print_track_summaries(&report.changes);
        if report.changes.is_empty()
            && report.failure.is_none()
            && !report.damaged()
        {
            println!(
                "{} album indexes, catalogs, and tracks are current",
                styler.green("✓")
            );
        } else if !report.changes.is_empty() {
            println!(
                "{} dry run: {} {} would change; nothing was written",
                styler.yellow("!"),
                report.changes.len(),
                if report.changes.len() == 1 {
                    "note"
                } else {
                    "notes"
                }
            );
        }
        return;
    }
    if report.failure.is_some() {
        return;
    }
    match &report.commit {
        Some(commit) => {
            println!(
                "{} synced {} {} ({})",
                styler.green("✓"),
                report.changes.len(),
                if report.changes.len() == 1 {
                    "note"
                } else {
                    "notes"
                },
                &commit.sha[..commit.sha.len().min(9)]
            );
            for change in
                report.changes.iter().filter(|change| change.kind != "walk")
            {
                println!("  {}", change.path);
            }
            print_track_summaries(&report.changes);
            let mut walk_by_album: BTreeMap<&str, usize> = BTreeMap::new();
            for change in
                report.changes.iter().filter(|change| change.kind == "walk")
            {
                let album = Path::new(&change.path)
                    .parent()
                    .and_then(|parent| parent.to_str())
                    .unwrap_or(&change.path);
                *walk_by_album.entry(album).or_default() += 1;
            }
            for (album, count) in walk_by_album {
                println!(
                    "  {album} — {count} walk {}",
                    if count == 1 { "line" } else { "lines" },
                );
            }
        }
        None if !report.damaged() => {
            println!(
                "{} album indexes, catalogs, and tracks are current",
                styler.green("✓")
            );
        }
        None => {}
    }
    for warning in &report.warnings {
        println!("{} {warning}", styler.yellow("!"));
    }
}

fn print_track_findings(report: &SyncReport, styler: &Styler) {
    for issue in report.albums.iter().flat_map(|album| &album.issues) {
        if issue.code.starts_with("album_track")
            && issue.severity == super::AlbumIssueSeverity::Warning
        {
            println!(
                "{} {} [{}] {}",
                styler.yellow("!"),
                issue.path,
                issue.code,
                issue.message
            );
        }
    }
}

fn print_track_summaries(changes: &[ChangedFile]) {
    let mut by_album: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    for change in changes.iter().filter(|change| change.kind == "track") {
        let album =
            change.path.split("/tracks/").next().unwrap_or(&change.path);
        let counts = by_album.entry(album).or_default();
        match change.action {
            "create" => counts[0] += 1,
            "update" => counts[1] += 1,
            "delete" => counts[2] += 1,
            _ => {}
        }
    }
    for (album, counts) in by_album {
        let total = counts.iter().sum::<usize>();
        let mut details = Vec::new();
        for (count, verb) in
            counts.into_iter().zip(["created", "updated", "deleted"])
        {
            if count > 0 {
                details.push(format!("{count} {verb}"));
            }
        }
        println!("  {album} — {total} tracks ({})", details.join(", "));
    }
}

fn color_diff(diff: &str, styler: &Styler) -> String {
    let mut out = String::new();
    for line in diff.lines() {
        let painted = if line.starts_with("+++") || line.starts_with("---") {
            styler.bold(line)
        } else if line.starts_with('+') {
            styler.green(line)
        } else if line.starts_with('-') {
            styler.red(line)
        } else if line.starts_with("@@") {
            styler.cyan(line)
        } else {
            line.to_owned()
        };
        out.push_str(&painted);
        out.push('\n');
    }
    out
}

pub(crate) fn nightly_step(vault: &Path, child_env: &ChildEnv) -> i32 {
    let report = sync_with_existing_lock(vault, child_env);
    print_human(&report);
    report.exit_code()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const ALBUM: &str = "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Places.\nrecord:\n  noun: restaurant\n  fields:\n    status:\n      values: {to_try: To try, liked: Liked}\n---\n\n# Restaurants\n";
    const RECORD: &str = "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: One\nstatus: to_try\n---\n\n# One\n";

    fn planned(vault: &Path) -> CombinedSyncPlan {
        let snapshot = VaultSnapshot::load(vault);
        let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
        plan_sync(vault, &registry, &snapshot).expect("combined plan")
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path().join("vault");
        fs::create_dir_all(vault.join("eat")).expect("eat directory");
        fs::write(
            vault.join("body.md"),
            "---\ntype: [[area]]\n---\n\n# Body\n",
        )
        .expect("owner");
        fs::write(vault.join("eat.md"), ALBUM).expect("album");
        fs::write(vault.join("eat/one.md"), RECORD).expect("record");
        (temp, vault)
    }

    #[test]
    fn full_record_bytes_and_frontmatter_are_guarded() {
        let (_temp, vault) = fixture();
        let transaction = planned_txn(&vault, planned(&vault));
        fs::write(
            vault.join("eat/one.md"),
            RECORD.replace("# One", "A longer body\n# One"),
        )
        .expect("body edit");
        let error = apply_and_commit(&vault, &Vec::new(), transaction)
            .expect_err("body edit invalidates the full-byte track input");
        assert_eq!(error.code, "stale_note");
        assert!(!vault.join("eat/tracks/status/to_try.md").exists());

        let plan = planned(&vault);
        fs::write(
            vault.join("eat/one.md"),
            RECORD.replace("status: to_try", "status: liked"),
        )
        .expect("frontmatter edit");
        let error = plan.dependencies.validate(&vault).unwrap_err();
        assert_eq!(
            error.typed,
            Some(crate::native::capture::CaptureFailureKind::NoteChanged)
        );
    }

    #[test]
    fn album_preimage_and_folder_membership_are_guarded() {
        let (_temp, vault) = fixture();
        let plan = planned(&vault);
        fs::write(
            vault.join("eat.md"),
            ALBUM.replace("Places.", "New places."),
        )
        .expect("album edit");
        assert!(plan.dependencies.validate(&vault).is_err());

        let plan = planned(&vault);
        fs::write(vault.join("eat/two.md"), RECORD.replace("One", "Two"))
            .expect("new member");
        assert!(plan.dependencies.validate(&vault).is_err());

        let plan = planned(&vault);
        fs::remove_file(vault.join("eat/one.md")).expect("remove member");
        let error = plan.dependencies.validate(&vault).unwrap_err();
        assert_eq!(
            error.typed,
            Some(crate::native::capture::CaptureFailureKind::NoteChanged)
        );
    }

    #[test]
    fn owner_preimage_and_new_album_membership_are_guarded() {
        let (_temp, vault) = fixture();
        let plan = planned(&vault);
        fs::write(
            vault.join("body.md"),
            "---\ntype: [[area]]\n---\n\n# Body\n\nAuthored.\n",
        )
        .expect("owner edit");
        assert!(plan.dependencies.validate(&vault).is_err());

        let plan = planned(&vault);
        fs::write(
            vault.join("movies.md"),
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Films.\nrecord:\n  noun: movie\n---\n\n# Movies\n",
        )
        .expect("new album");
        let error = plan.dependencies.validate(&vault).unwrap_err();
        assert_eq!(
            error.typed,
            Some(crate::native::capture::CaptureFailureKind::NoteChanged)
        );
    }

    #[test]
    fn combined_plan_includes_the_owner_catalog_edit() {
        let (_temp, vault) = fixture();
        let plan = planned(&vault);
        let paths = plan
            .changes
            .iter()
            .map(|change| change.path.as_str())
            .collect::<Vec<_>>();
        assert!(paths.contains(&"eat.md"), "{paths:?}");
        assert!(paths.contains(&"body.md"), "{paths:?}");
        let body = plan
            .changes
            .iter()
            .find(|change| change.path == "body.md")
            .unwrap();
        assert!(body.after.contains("> [!albums]"), "{}", body.after);
        assert!(body.after.contains("[[eat|Restaurants]]"), "{}", body.after);
    }

    #[test]
    fn walk_member_body_edit_after_planning_refuses_and_writes_nothing() {
        let (_temp, vault) = fixture();
        let plan = planned(&vault);
        let txn = planned_txn(&vault, plan);
        assert!(
            txn.files
                .iter()
                .any(|file| file.target == vault.join("eat/one.md")),
            "the missing walk line is staged"
        );

        let album_path = vault.join("eat.md");
        let owner_path = vault.join("body.md");
        let member_path = vault.join("eat/one.md");
        let album_before = fs::read(&album_path).expect("album preimage");
        let owner_before = fs::read(&owner_path).expect("owner preimage");
        let mut member_edited =
            fs::read(&member_path).expect("member preimage");
        member_edited.extend_from_slice(b"Foreign body edit\n");
        fs::write(&member_path, &member_edited).expect("concurrent body edit");

        let error = crate::native::capture::write_staged_files_guarded(
            &txn.files,
            || txn.deps.validate(&vault),
        )
        .expect_err("stale walk host refuses before installing any edit");
        assert_eq!(
            error.typed,
            Some(crate::native::capture::CaptureFailureKind::NoteChanged)
        );
        assert!(
            error.message.contains("eat/one.md"),
            "names the edited record: {}",
            error.message
        );
        assert_eq!(fs::read(&album_path).unwrap(), album_before);
        assert_eq!(fs::read(&owner_path).unwrap(), owner_before);
        assert_eq!(fs::read(&member_path).unwrap(), member_edited);
    }
}
