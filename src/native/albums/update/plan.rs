//! Read-only, snapshot-bound album schema and index planning.
//!
//! The planner resolves one root album by stem, checks the report's
//! semantic fingerprint, applies the typed operation batch, overlays the
//! edited declaration in memory, reruns registry validation, and composes
//! schema and generated-index changes into one album-file edit.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

use super::{
    ops::{self, ApplyInputs, IndexRefs, OpError, OpOutcome, OtherAlbumField},
    prose_op::ProseState,
    protocol::{Envelope, Op},
    spans::{self, SchemaSpanEdit, SpanError},
};
use crate::native::{
    albums::{
        catalog::catalog_read_dependencies,
        index::IndexState,
        registry::{
            confine_vault_file, AlbumEntry, AlbumRegistry, DiscoveryHealth,
        },
        report::{self, schema_fingerprint},
        walk::{self, WalkScope},
        write::{album_reads_areas, folder_complete, plan_album_write},
        AlbumFinding, AlbumIssueSeverity,
    },
    host_catalog::{FileEdit, ReadDependencies},
    notebooks::snapshot::VaultSnapshot,
    records::{
        area::AreaForest,
        catalog::{frontmatter_from_markdown, FolderIndex, RecordCatalog},
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpdatePlanError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) hint: Option<String>,
    pub(crate) path: Option<String>,
    pub(crate) line: Option<usize>,
    pub(crate) key_path: Option<String>,
    pub(crate) affected: Option<usize>,
    pub(crate) op_index: Option<usize>,
    pub(crate) field: Option<String>,
    pub(crate) choice: Option<String>,
}

impl std::fmt::Display for UpdatePlanError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "[{}]: {}", self.code, self.message)
    }
}

impl std::error::Error for UpdatePlanError {}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UpdatePlan {
    pub(crate) stem: String,
    pub(crate) path: PathBuf,
    pub(crate) before: String,
    pub(crate) after: String,
    pub(crate) before_fingerprint: String,
    pub(crate) after_fingerprint: String,
    pub(crate) changed: bool,
    pub(crate) op_outcome: OpOutcome,
    pub(crate) schema_edit: SchemaSpanEdit,
    pub(crate) edit: Option<FileEdit>,
    pub(crate) walk_edits: Vec<FileEdit>,
    pub(crate) walk_replanned: bool,
    pub(crate) deps: ReadDependencies,
    pub(crate) index_state: &'static str,
}

/// Plan one operation on the album as `registry` read it, for a command that
/// writes the result together with other notes.
#[allow(clippy::result_large_err)] // Structured refusals retain actionable fields.
pub(crate) fn plan_single_op(
    vault: &Path,
    snapshot: &VaultSnapshot,
    registry: &AlbumRegistry,
    stem: &str,
    op: Op,
    today: NaiveDate,
) -> Result<UpdatePlan, UpdatePlanError> {
    let expect = registry
        .albums
        .iter()
        .map(|entry| &entry.declaration)
        .find(|declaration| declaration.stem == stem)
        .and_then(|declaration| {
            Some(schema_fingerprint(
                declaration.record_type.as_ref()?,
                declaration.plural.as_deref(),
                &declaration.walk_by_selection(),
                &declaration.tracks,
                declaration.prose.as_ref(),
            ))
        })
        // An album without a schema is refused by name below.
        .unwrap_or_default();
    let envelope = Envelope {
        expect,
        ops: vec![op],
        restorations: vec![None],
    };
    plan_update(vault, snapshot, registry, stem, &envelope, today)
}

/// Build a complete read-only plan from one snapshot, registry, and folder
/// catalog. The planner never writes or performs Git/sync operations.
#[allow(clippy::result_large_err)] // Structured refusals retain actionable fields.
pub(crate) fn plan_update(
    vault: &Path,
    snapshot: &VaultSnapshot,
    registry: &AlbumRegistry,
    requested_stem: &str,
    envelope: &Envelope,
    today: NaiveDate,
) -> Result<UpdatePlan, UpdatePlanError> {
    let stem = super::super::confined_album_route(requested_stem).ok_or_else(|| {
        plan_error(
            "album_stem_invalid",
            format!("album stem {requested_stem:?} is not a confined root route"),
            Some("use one root album stem such as `eat`".to_owned()),
        )
    })?;
    if !matches!(registry.health, DiscoveryHealth::Complete)
        || !snapshot.io_errors.is_empty()
    {
        return Err(plan_error(
            "discovery_incomplete",
            format!(
                "the vault scan is incomplete: {}",
                snapshot.io_errors.join("; ")
            ),
            Some("resolve the read errors, then retry the preview".to_owned()),
        ));
    }
    let relative = PathBuf::from(format!("{stem}.md"));
    let target = vault.join(&relative);
    confine_vault_file(vault, &target)
        .map_err(|message| plan_error("album_path_unsafe", message, None))?;
    let candidates = registry
        .albums
        .iter()
        .filter(|entry| entry.declaration.stem == stem)
        .collect::<Vec<_>>();
    let entry = match candidates.as_slice() {
        [entry] if entry.declaration.path == format!("{stem}.md") => *entry,
        [] => {
            return Err(plan_error(
                "album_not_found",
                format!("no root album named {stem:?} exists"),
                Some("a stem selects an album note; it does not fall back to a record noun".to_owned()),
            ));
        }
        _ => {
            return Err(plan_error(
                "album_ambiguous",
                format!("more than one album claims root stem {stem:?}"),
                Some(
                    "repair the competing album declarations first".to_owned(),
                ),
            ));
        }
    };
    if !entry.declaration.path.ends_with(".md") {
        return Err(plan_error(
            "album_path_unsafe",
            "album updates are limited to root Markdown notes",
            None,
        ));
    }
    let before = entry.contents.clone().ok_or_else(|| {
        plan_error(
            "album_unreadable",
            format!(
                "{} was not retained in the complete snapshot",
                entry.declaration.path
            ),
            None,
        )
    })?;
    if let Some(finding) = entry
        .findings
        .iter()
        .find(|finding| finding.severity == AlbumIssueSeverity::Error)
    {
        return Err(finding_error(finding));
    }
    let before_type =
        entry.declaration.record_type.as_ref().ok_or_else(|| {
            plan_error(
                "album_schema_invalid",
                "the selected album has no valid record schema",
                Some(
                    "repair the schema in YAML (`y`) before updating it"
                        .to_owned(),
                ),
            )
        })?;

    let mut catalog = RecordCatalog::new(vault);
    let folder = catalog.folder(&stem);
    if !folder_complete(folder) {
        return Err(plan_error(
            "incomplete_scan",
            format!("record folder {stem}/ could not be read completely"),
            Some(
                "resolve unreadable or missing record frontmatter, then retry"
                    .to_owned(),
            ),
        ));
    }
    let before_fingerprint = schema_fingerprint(
        before_type,
        entry.declaration.plural.as_deref(),
        &entry.declaration.walk_by_selection(),
        &entry.declaration.tracks,
        entry.declaration.prose.as_ref(),
    );
    if envelope.expect != before_fingerprint {
        return Err(plan_error(
            "stale_schema",
            format!(
                "schema fingerprint changed: expected {}, current {}",
                envelope.expect, before_fingerprint
            ),
            Some(
                "refresh the album report and preview the operation again"
                    .to_owned(),
            ),
        ));
    }

    let index_refs = IndexRefs {
        index_by: entry.declaration.index_by.clone(),
        index_group_by: entry.declaration.index_group_by.clone(),
        index_facets: entry.declaration.index_facets.clone(),
        walk_by: entry.declaration.walk_by_selection(),
        walk_by_authored: entry.declaration.walk_by_authored,
        prose: ProseState::new(
            entry.declaration.prose.as_ref(),
            entry.prose.as_ref().is_some_and(|binding| binding.ready),
        ),
        root_album: entry.parent_kind == Some("root"),
    };
    let other_fields =
        registry
            .albums
            .iter()
            .filter(|other| other.declaration.path != entry.declaration.path)
            .flat_map(|other| {
                other.declaration.record_type.iter().flat_map(
                    move |record_type| {
                        record_type.fields.iter().map(move |field| {
                            OtherAlbumField {
                                path: other.declaration.path.clone(),
                                key: field.key.clone(),
                                storage: field.kind.storage_kind(),
                                list: field.list,
                            }
                        })
                    },
                )
            })
            .collect::<Vec<_>>();
    let raw = spans::parse_record_mapping(&before).map_err(span_error)?.1;
    let inputs = ApplyInputs {
        before_raw: &raw,
        before_type,
        before_plural: entry.declaration.plural.as_deref(),
        stem: &stem,
        folder,
        index_refs: &index_refs,
        other_fields: &other_fields,
        today,
        tracks: &entry.declaration.tracks,
    };
    let op_outcome =
        ops::apply_ops(&envelope.ops, &inputs).map_err(op_error)?;
    let schema_edit = spans::apply_schema_ops(
        &before,
        &envelope.ops,
        &envelope.restorations,
        &op_outcome,
        &inputs,
    )
    .map_err(span_error)?;

    let mut deps = read_dependencies(
        vault, snapshot, registry, folder, &relative, &before,
    )?;
    let prose_op = envelope
        .ops
        .iter()
        .rposition(|op| matches!(op, Op::ProseSet { .. }));
    if !schema_edit.changed {
        check_prose_binding(prose_op, &op_outcome, entry, registry)?;
        // Semantic no-ops return before inspecting or repairing the current
        // index. In particular, an empty op list cannot become a sync path.
        // Walk lines are part of semantic identity, so an unchanged schema
        // edit implies no walk replanning either.
        let forest =
            report::album_needs_areas(entry).then(|| AreaForest::of(snapshot));
        return Ok(UpdatePlan {
            stem,
            path: relative,
            before: before.clone(),
            after: before,
            before_fingerprint: before_fingerprint.clone(),
            after_fingerprint: before_fingerprint,
            changed: false,
            op_outcome,
            schema_edit,
            edit: None,
            walk_edits: Vec::new(),
            walk_replanned: false,
            deps,
            index_state: report::project_album_from_folder_with_areas(
                entry,
                folder,
                vault,
                forest.as_ref().map(AreaForest::as_context),
            )
            .entry
            .index
            .as_str(),
        });
    }

    let overlay = snapshot
        .with_overlay([(relative.clone(), schema_edit.contents.clone())]);
    let overlay_registry = AlbumRegistry::from_snapshot(vault, &overlay);
    if !matches!(overlay_registry.health, DiscoveryHealth::Complete) {
        return Err(plan_error(
            "discovery_incomplete",
            "the proposed album overlay made registry discovery incomplete",
            None,
        ));
    }
    let proposed = overlay_registry
        .albums
        .iter()
        .find(|candidate| candidate.declaration.path == entry.declaration.path)
        .ok_or_else(|| {
            plan_error(
                "album_overlay_missing",
                "the proposed album declaration disappeared from registry validation",
                None,
            )
        })?;
    if let Some(finding) = proposed
        .findings
        .iter()
        .find(|finding| finding.severity == AlbumIssueSeverity::Error)
    {
        return Err(finding_error(finding));
    }
    check_prose_binding(prose_op, &op_outcome, proposed, &overlay_registry)?;
    // Binding rests on the note's own type, so the write does too.
    if prose_op.is_some()
        && let Some(note) =
            proposed.prose.as_ref().and_then(|prose| prose.note.clone())
        && let Some(file) = snapshot.files.get(&note)
    {
        deps.insert_frontmatter(note, frontmatter_from_markdown(&file.header));
    }
    let after_type =
        proposed.declaration.record_type.as_ref().ok_or_else(|| {
            plan_error(
                "album_schema_invalid",
                "the edited schema did not parse",
                None,
            )
        })?;
    let after_fingerprint = schema_fingerprint(
        after_type,
        proposed.declaration.plural.as_deref(),
        &proposed.declaration.walk_by_selection(),
        &proposed.declaration.tracks,
        proposed.declaration.prose.as_ref(),
    );
    let forest = album_reads_areas(&proposed.declaration)
        .then(|| AreaForest::of(&overlay));
    let areas = forest.as_ref().map(AreaForest::as_context);
    let index = plan_album_write(
        &proposed.declaration,
        &schema_edit.contents,
        folder,
        &[],
        proposed.prose_ready(),
        areas,
    );
    if index.state == IndexState::Damaged {
        let reason = index
            .findings
            .first()
            .map(|finding| finding.message.clone())
            .unwrap_or_else(|| {
                "records index cannot be rebuilt safely".to_owned()
            });
        return Err(plan_error(
            "album_index_damaged",
            reason,
            Some(
                "repair the records index markers in YAML/Markdown, then retry"
                    .to_owned(),
            ),
        ));
    }
    let after = index
        .edit
        .as_ref()
        .map(|edit| edit.after.clone())
        .unwrap_or_else(|| schema_edit.contents.clone());
    // Changing walk_by or the selected field's outline pre-order replans
    // the album's walk with full scope inside the same transaction.
    // Unrelated schema edits must not become an indiscriminate walk repair.
    let needs_replan = walk_needs_replan(
        &entry.declaration,
        &proposed.declaration,
        entry.parent_kind == Some("root"),
        proposed.parent_kind == Some("root"),
    );
    let walk_edits = if needs_replan {
        let walk_plan = walk::plan_album_walk(
            &proposed.declaration,
            folder,
            &[],
            |relative| fs::read_to_string(vault.join(relative)).ok(),
            WalkScope::All,
            areas,
        );
        walk_plan.edits
    } else {
        Vec::new()
    };
    let album_changed = after != before;
    let changed = album_changed || !walk_edits.is_empty();
    let edit = album_changed.then(|| FileEdit {
        path: relative.clone(),
        before: before.clone(),
        after: after.clone(),
    });
    // The staged album file is already guarded by the transaction path, but
    // keeping its exact preimage in dependencies makes a plan independently
    // auditable and protects read-only consumers of this structure too.
    deps.insert(relative.clone(), Some(before.clone()));
    Ok(UpdatePlan {
        stem,
        path: relative,
        before,
        after,
        before_fingerprint,
        after_fingerprint,
        changed,
        op_outcome,
        schema_edit,
        edit,
        walk_edits,
        walk_replanned: needs_replan,
        deps,
        index_state: index.state.as_str(),
    })
}

/// Refuse a binding the vault doesn't accept: the note must exist, be prose,
/// and have no other album. `entry` is the album as the batch leaves it.
#[allow(clippy::result_large_err)] // Structured refusals retain actionable fields.
fn check_prose_binding(
    prose_op: Option<usize>,
    outcome: &OpOutcome,
    entry: &AlbumEntry,
    registry: &AlbumRegistry,
) -> Result<(), UpdatePlanError> {
    let ready = entry.prose.as_ref().is_some_and(|binding| binding.ready);
    if prose_op.is_none() || ready == outcome.prose_after.bound {
        return Ok(());
    }
    let mut error = if ready {
        plan_error(
            "schema_restore_stale",
            "the prose block this undo puts back was unusable before, but works now",
            Some("refresh the album, then bind it with prose.set".to_owned()),
        )
    } else {
        refused_note(entry, registry)
    };
    error.op_index = prose_op;
    error.key_path = Some("prose.note".to_owned());
    Err(error)
}

/// Why the vault holds this album's binding, worded for a refused write.
fn refused_note(
    entry: &AlbumEntry,
    registry: &AlbumRegistry,
) -> UpdatePlanError {
    let note = entry.prose.as_ref().and_then(|prose| prose.note.as_ref());
    let owners = registry
        .albums
        .iter()
        .filter(|other| {
            other.declaration.path != entry.declaration.path
                && note.is_some()
                && other.prose.as_ref().and_then(|prose| prose.note.as_ref())
                    == note
        })
        .map(|other| other.declaration.path.as_str())
        .collect::<Vec<_>>();
    if let (Some(note), false) = (note, owners.is_empty()) {
        let owners = owners.join(", ");
        return plan_error(
            "album_prose_note_duplicate",
            format!(
                "{} already gets its beats from {owners}; a prose note has one album",
                note.display()
            ),
            Some(format!(
                "unbind {owners} first (prose.set with \"note\": null), or name another note"
            )),
        );
    }
    let finding = entry
        .findings
        .iter()
        .find(|finding| finding.code.starts_with("album_prose_note_"));
    match finding {
        Some(finding) => plan_error(finding.code, &finding.message, None),
        None => plan_error(
            "album_prose_invalid",
            "the edited prose block is not usable",
            Some("repair the block in YAML (`y`), then bind again".to_owned()),
        ),
    }
}

/// Whether the album walk must be replanned with full scope: the effective
/// `walk_by` changed, the selected field's outline pre-order changed, or the
/// rendered album title changed. Display-label edits, outline-neutral
/// declared moves, and unrelated schema operations return false so they
/// never become an indiscriminate repair.
fn walk_needs_replan(
    before_decl: &crate::native::albums::AlbumDeclaration,
    proposed_decl: &crate::native::albums::AlbumDeclaration,
    before_root: bool,
    proposed_root: bool,
) -> bool {
    let before_effective = before_decl.resolve_effective_walk(before_root).0;
    let after_effective = proposed_decl.resolve_effective_walk(proposed_root).0;
    if before_effective != after_effective {
        return true;
    }
    if before_decl.title != proposed_decl.title {
        return true;
    }
    let Some(selected) = after_effective else {
        return false;
    };
    walk_field_preorder(before_decl, selected)
        != walk_field_preorder(proposed_decl, selected)
}

/// The choice order the grouped walk follows for the selected field:
/// outline pre-order when the field carries a valid nested outline, else
/// declared choice order. This is the same order the walk planner
/// projects, so an outline-neutral declared move (a tidy) never replans
/// while any pre-order change does.
fn walk_field_preorder(
    declaration: &crate::native::albums::AlbumDeclaration,
    selected: &str,
) -> Vec<String> {
    if let Some(outline) = declaration.effective_outline(selected) {
        return outline
            .preorder()
            .iter()
            .map(|node| node.key.clone())
            .collect();
    }
    declaration
        .record_type
        .as_ref()
        .and_then(|record_type| record_type.field(selected))
        .and_then(|field| match &field.kind {
            crate::native::records::schema::FieldKind::Choices(choices) => {
                Some(
                    choices
                        .iter()
                        .map(|choice| choice.value.clone())
                        .collect::<Vec<_>>(),
                )
            }
            _ => None,
        })
        .unwrap_or_default()
}

#[allow(clippy::result_large_err)] // Propagate the planner's structured refusal.
fn read_dependencies(
    vault: &Path,
    snapshot: &VaultSnapshot,
    registry: &AlbumRegistry,
    folder: &FolderIndex,
    album_path: &Path,
    album_before: &str,
) -> Result<ReadDependencies, UpdatePlanError> {
    let mut dependencies = catalog_read_dependencies(snapshot, registry);
    dependencies
        .insert(album_path.to_path_buf(), Some(album_before.to_owned()));
    dependencies.insert_directory_membership(
        PathBuf::from(folder.directory()),
        folder.present().then(|| folder.membership()),
    );
    for note in folder.notes() {
        dependencies.insert_frontmatter(
            note.relative_path.clone(),
            note.frontmatter.clone(),
        );
    }
    let namespace = fs::read_dir(vault)
        .map_err(|error| {
            plan_error(
                "dependency_read_failed",
                format!("could not read the album namespace: {error}"),
                None,
            )
        })?
        .map(|entry| {
            entry.map(|entry| entry.file_name().to_string_lossy().into_owned())
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
            plan_error(
                "dependency_read_failed",
                format!("could not read an album namespace entry: {error}"),
                None,
            )
        })?
        .into_iter()
        .filter(|name| {
            crate::native::host_catalog::txn::is_album_namespace_name(name)
        })
        .collect::<Vec<_>>();
    dependencies.insert_namespace(PathBuf::from("."), namespace);
    Ok(dependencies)
}

fn finding_error(finding: &AlbumFinding) -> UpdatePlanError {
    UpdatePlanError {
        code: finding.code,
        message: finding.message.clone(),
        hint: finding.suggestions.first().cloned(),
        path: Some(finding.path.clone()),
        line: finding.line_number,
        key_path: finding.key_path.clone(),
        affected: None,
        op_index: None,
        field: None,
        choice: None,
    }
}

fn op_error(error: OpError) -> UpdatePlanError {
    UpdatePlanError {
        code: error.code,
        message: error.message,
        hint: error.hint,
        path: None,
        line: None,
        key_path: error.key_path,
        affected: error.affected,
        op_index: error.op_index,
        field: error.field,
        choice: error.choice,
    }
}

fn span_error(error: SpanError) -> UpdatePlanError {
    UpdatePlanError {
        code: error.code,
        message: error.message,
        hint: Some("edit the schema in YAML (`y`) or simplify the unsupported YAML construct".to_owned()),
        path: None,
        line: error.line,
        key_path: error.key_path,
        affected: None,
        op_index: None,
        field: None,
        choice: None,
    }
}

fn plan_error(
    code: &'static str,
    message: impl Into<String>,
    hint: Option<String>,
) -> UpdatePlanError {
    UpdatePlanError {
        code,
        message: message.into(),
        hint,
        path: None,
        line: None,
        key_path: None,
        affected: None,
        op_index: None,
        field: None,
        choice: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "parent: \"[[body]]\"\n",
        "record:\n",
        "  noun: restaurant\n",
        "  label: Restaurant\n",
        "  fields:\n",
        "    status:\n",
        "      values:\n",
        "        ready: Ready\n",
        "---\n\n",
        "# Restaurants\n",
    );

    fn setup() -> (tempfile::TempDir, PathBuf, VaultSnapshot, AlbumRegistry) {
        let temp = tempfile::tempdir().expect("temporary vault");
        let vault = temp.path().to_path_buf();
        fs::create_dir_all(vault.join("eat")).expect("record folder");
        fs::write(
            vault.join("body.md"),
            "---\ntype: [[area]]\n---\n\n# Body\n",
        )
        .expect("area");
        fs::write(vault.join("eat.md"), SCHEMA).expect("album");
        fs::write(
            vault.join("eat/ninja.md"),
            "---\nstatus: ready\n---\n\n# Ninja\n",
        )
        .expect("record");
        let snapshot = VaultSnapshot::load(&vault);
        assert!(snapshot.io_errors.is_empty(), "{:?}", snapshot.io_errors);
        let registry = AlbumRegistry::from_snapshot(&vault, &snapshot);
        (temp, vault, snapshot, registry)
    }

    const NESTED_WALK_SCHEMA: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "parent: \"[[body]]\"\n",
        "walk_by: section\n",
        "record:\n",
        "  noun: zettel\n",
        "  label: Zettel\n",
        "  fields:\n",
        "    section:\n",
        "      values:\n",
        "        what: What\n",
        "        macros:\n",
        "          label: Macros\n",
        "          parent: what\n",
        "        tools:\n",
        "          label: Tools\n",
        "          parent: what\n",
        "        how: How\n",
        "---\n\n",
        "# Eat\n",
    );

    fn setup_nested_walk(
    ) -> (tempfile::TempDir, PathBuf, VaultSnapshot, AlbumRegistry) {
        let temp = tempfile::tempdir().expect("temporary vault");
        let vault = temp.path().to_path_buf();
        fs::create_dir_all(vault.join("eat")).expect("record folder");
        fs::write(
            vault.join("body.md"),
            "---\ntype: [[area]]\n---\n\n# Body\n",
        )
        .expect("area");
        fs::write(vault.join("eat.md"), NESTED_WALK_SCHEMA).expect("album");
        let snapshot = VaultSnapshot::load(&vault);
        assert!(snapshot.io_errors.is_empty(), "{:?}", snapshot.io_errors);
        let registry = AlbumRegistry::from_snapshot(&vault, &snapshot);
        (temp, vault, snapshot, registry)
    }

    fn walk_plan(
        vault: &Path,
        snapshot: &VaultSnapshot,
        registry: &AlbumRegistry,
        ops_json: &str,
    ) -> super::UpdatePlan {
        let record_type =
            registry.albums[0].declaration.record_type.as_ref().unwrap();
        let expect = schema_fingerprint(
            record_type,
            registry.albums[0].declaration.plural.as_deref(),
            &registry.albums[0].declaration.walk_by_selection(),
            &registry.albums[0].declaration.tracks,
            None,
        );
        let request = format!(
            r#"{{"schema_version":1,"expect":"{expect}","ops":[{ops_json}]}}"#
        );
        let envelope =
            super::super::protocol::parse_envelope(&request).unwrap();
        super::plan_update(
            vault,
            snapshot,
            registry,
            "eat",
            &envelope,
            NaiveDate::from_ymd_opt(2026, 11, 12).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn walk_replans_when_reparent_changes_preorder() {
        let (_temp, vault, snapshot, registry) = setup_nested_walk();
        let plan = walk_plan(
            &vault,
            &snapshot,
            &registry,
            r#"{"op":"choice.set","field":"section","value":"macros","set":{"parent":"how"}}"#,
        );
        assert!(plan.changed);
        assert!(plan.walk_replanned, "reparent changes pre-order");
        assert!(!plan.op_outcome.tracks.is_empty());
    }

    #[test]
    fn walk_skips_replan_for_outline_neutral_declared_move() {
        let (_temp, vault, snapshot, registry) = setup_nested_walk();
        // Moving the `how` root between `what` and its children keeps every
        // sibling ring in declared-relative order: a tidy, not a regroup.
        let plan = walk_plan(
            &vault,
            &snapshot,
            &registry,
            r#"{"op":"choice.move","field":"section","value":"how","position":1}"#,
        );
        assert!(plan.changed);
        assert!(
            !plan.walk_replanned,
            "outline-neutral declared move keeps pre-order"
        );
        assert!(plan.op_outcome.tracks.is_empty());
    }

    #[test]
    fn schema_change_composes_with_index_and_guards_record_inputs() {
        let (_temp, vault, snapshot, registry) = setup();
        let record_type =
            registry.albums[0].declaration.record_type.as_ref().unwrap();
        let expect = schema_fingerprint(
            record_type,
            registry.albums[0].declaration.plural.as_deref(),
            &registry.albums[0].declaration.walk_by_selection(),
            &registry.albums[0].declaration.tracks,
            None,
        );
        let request = format!(
            r#"{{"schema_version":1,"expect":"{expect}","ops":[{{"op":"choice.set","field":"status","value":"ready","set":{{"label":"Available"}}}}]}}"#
        );
        let envelope =
            super::super::protocol::parse_envelope(&request).unwrap();
        let plan = plan_update(
            &vault,
            &snapshot,
            &registry,
            "eat",
            &envelope,
            NaiveDate::from_ymd_opt(2026, 11, 12).unwrap(),
        )
        .unwrap();
        assert!(plan.changed);
        assert!(plan.after.contains("Available"));
        assert!(plan.after.contains("[!records]"));
        plan.deps.validate(&vault).expect("fresh dependencies");
        fs::write(vault.join("eat/ninja.md"), "---\nstatus: other\n---\n")
            .unwrap();
        assert!(plan
            .deps
            .validate(&vault)
            .unwrap_err()
            .message
            .contains("frontmatter changed"));
    }

    #[test]
    fn empty_operations_do_not_repair_a_missing_index() {
        let (_temp, vault, snapshot, registry) = setup();
        let record_type =
            registry.albums[0].declaration.record_type.as_ref().unwrap();
        let expect = schema_fingerprint(
            record_type,
            registry.albums[0].declaration.plural.as_deref(),
            &registry.albums[0].declaration.walk_by_selection(),
            &registry.albums[0].declaration.tracks,
            None,
        );
        let request =
            format!(r#"{{"schema_version":1,"expect":"{expect}","ops":[]}}"#);
        let envelope =
            super::super::protocol::parse_envelope(&request).unwrap();
        let plan = plan_update(
            &vault,
            &snapshot,
            &registry,
            "eat",
            &envelope,
            NaiveDate::from_ymd_opt(2026, 11, 12).unwrap(),
        )
        .unwrap();
        assert!(!plan.changed);
        assert!(plan.edit.is_none());
        assert_eq!(plan.after, SCHEMA);
    }

    #[test]
    fn incomplete_record_scan_refuses_before_index_planning() {
        let (_temp, vault, _snapshot, _registry) = setup();
        fs::write(vault.join("eat/bad.md"), [0xff, 0xfe]).unwrap();
        let snapshot = VaultSnapshot::load(&vault);
        let registry = AlbumRegistry::from_snapshot(&vault, &snapshot);
        let record_type =
            registry.albums[0].declaration.record_type.as_ref().unwrap();
        let expect = schema_fingerprint(
            record_type,
            None,
            &crate::native::albums::WalkBySelection::Absent,
            &crate::native::albums::TrackSelection::Default,
            None,
        );
        let request =
            format!(r#"{{"schema_version":1,"expect":"{expect}","ops":[]}}"#);
        let envelope =
            super::super::protocol::parse_envelope(&request).unwrap();
        let error = plan_update(
            &vault,
            &snapshot,
            &registry,
            "eat",
            &envelope,
            NaiveDate::from_ymd_opt(2026, 11, 12).unwrap(),
        )
        .unwrap_err();
        assert_eq!(error.code, "discovery_incomplete");
    }
}
