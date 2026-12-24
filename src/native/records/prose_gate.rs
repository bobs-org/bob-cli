//! The prose-album side of a typed record write.
//!
//! One gate opens per album and write. It settles `order` when a record
//! changes sibling group, refuses what would strand a beat, and reports the
//! fresh beat plan. `bob records` and record capture share it, and an album
//! without a ready `prose:` block never opens one.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::{
    area::PlanVault,
    catalog::{staged_record, FolderIndex, IndexedRecord, RecordCatalog},
    context::{RecordContext, ResolvedRecordKind},
    fingerprint::{empty_record_fingerprint, record_fingerprint},
    plan::{PlanUpdateRequest, RecordUpdatePlan},
    render::RecordUpdateError,
    schema::{FieldInputState, RecordFieldInput},
};
use crate::native::albums::{
    grouping::GroupingRecord,
    prose_binding::ORDER_FIELD,
    prose_report::{project_prose, stray_json},
    prose_rules::{ProseRefusal, ProseRules},
    registry::AlbumEntry,
    report::schema_fingerprint,
    write::overlay_folder_members,
    AlbumDeclaration,
};

pub(crate) struct ProseGate<'a> {
    declaration: &'a AlbumDeclaration,
    folder: FolderIndex,
    /// The folder as it reads on disk.
    members: Vec<GroupingRecord>,
    /// `None` while the schema can't store roles and hosts.
    rules: Option<ProseRules<'a>>,
}

/// The album behind `kind` when its `prose:` binding is ready. A held
/// binding holds the prose behavior, so the album writes like any other.
pub(super) fn bound_album<'a>(
    context: &'a RecordContext,
    kind: &ResolvedRecordKind,
) -> Option<&'a AlbumEntry> {
    context
        .album_entry(kind)
        .filter(|entry| entry.prose_ready())
}

impl<'a> ProseGate<'a> {
    /// The caller answers for the binding being ready.
    pub(crate) fn open(
        declaration: &'a AlbumDeclaration,
        catalog: &mut RecordCatalog,
    ) -> Self {
        let folder = catalog.folder(&declaration.stem).clone();
        Self {
            declaration,
            members: members(folder.notes()),
            folder,
            rules: ProseRules::new(declaration),
        }
    }

    pub(super) fn rules(&self) -> Option<&ProseRules<'a>> {
        self.rules.as_ref()
    }

    /// Whether an edit leaves the record's `order` behind.
    fn leaves_siblings(
        &self,
        relative: &Path,
        stem: &str,
        before: &str,
        after: &str,
    ) -> bool {
        let Some(rules) = &self.rules else {
            return false;
        };
        let record = |markdown: &str| {
            GroupingRecord::from_indexed(&staged_record(
                relative.to_path_buf(),
                stem.to_owned(),
                markdown,
            ))
        };
        rules.leaves_siblings(&self.members, &record(before), &record(after))
    }

    /// Everything this write breaks, once every record in it is planned.
    pub(crate) fn refusals(
        &self,
        overlays: &[(PathBuf, String)],
    ) -> Vec<ProseRefusal> {
        self.rules.as_ref().map_or_else(Vec::new, |rules| {
            rules.check(&self.members, &self.after(overlays))
        })
    }

    /// What undoing this write would break, as the same refusals.
    pub(super) fn undo_refusals(
        &self,
        overlays: &[(PathBuf, String)],
    ) -> Vec<ProseRefusal> {
        self.rules.as_ref().map_or_else(Vec::new, |rules| {
            rules.check(&self.after(overlays), &self.members)
        })
    }

    /// The album's records once the write lands.
    pub(super) fn after(
        &self,
        overlays: &[(PathBuf, String)],
    ) -> Vec<GroupingRecord> {
        members(&overlay_folder_members(&self.folder, overlays))
    }

    /// The `affected` rows of a refusal. They read as the disk does, with
    /// fingerprints, so a client can send the follow-up write from them.
    pub(crate) fn affected_json(&self, refusal: &ProseRefusal) -> Vec<Value> {
        let fingerprint = self.fingerprints(self.folder.notes());
        refusal
            .affected
            .iter()
            .map(|beat| stray_json(beat, &fingerprint))
            .collect()
    }

    /// The fresh `albums[].prose` object for the album after this write.
    pub(super) fn plan_json(
        &self,
        entry: &AlbumEntry,
        vault: &Path,
        overlays: &[(PathBuf, String)],
    ) -> Option<Value> {
        let notes = overlay_folder_members(&self.folder, overlays);
        let projection = project_prose(entry, &members(&notes), vault)?;
        Some(projection.to_json(&self.fingerprints(&notes)))
    }

    fn fingerprints<'n>(
        &self,
        notes: &'n [IndexedRecord],
    ) -> impl Fn(&str) -> Option<String> + 'n {
        let declaration = self.declaration;
        let schema = declaration.record_type.as_ref().map(|record_type| {
            schema_fingerprint(
                record_type,
                declaration.plural.as_deref(),
                &declaration.walk_by_selection(),
                &declaration.tracks,
                declaration.prose.as_ref(),
            )
        });
        move |path| {
            let schema = schema.as_deref()?;
            let note = notes
                .iter()
                .find(|note| note.relative_path == Path::new(path))?;
            let mapping = note
                .frontmatter
                .as_deref()
                .and_then(|yaml| {
                    serde_yaml::from_str::<serde_yaml::Value>(yaml).ok()
                })
                .and_then(|value| value.as_mapping().cloned());
            Some(match mapping {
                Some(mapping) => record_fingerprint(&mapping, schema),
                None => empty_record_fingerprint(schema),
            })
        }
    }
}

fn members(notes: &[IndexedRecord]) -> Vec<GroupingRecord> {
    notes.iter().map(GroupingRecord::from_indexed).collect()
}

/// Plan one record update. On a prose album, an edit that moves the record
/// to new siblings also clears its stale `order`, unless it says where to
/// put it.
pub(crate) fn plan_record_update(
    gate: Option<&ProseGate<'_>>,
    request: &PlanUpdateRequest<'_>,
    vault: Option<PlanVault<'_>>,
) -> Result<RecordUpdatePlan, RecordUpdateError> {
    let mut plan = super::plan::plan_update_with_vault(*request, vault)?;
    let (Some(gate), Some(markdown)) = (gate, plan.markdown.as_deref()) else {
        return Ok(plan);
    };
    if plan.changed.is_empty()
        || !gate.leaves_siblings(
            &plan.path,
            &plan.stem,
            request.original,
            markdown,
        )
    {
        return Ok(plan);
    }
    let placed = request.fields.iter().any(|field| field.key == ORDER_FIELD);
    if !placed {
        let mut fields = request.fields.to_vec();
        fields.push(RecordFieldInput {
            key: ORDER_FIELD.to_owned(),
            state: FieldInputState::SuppliedEmpty,
            source_range: None,
        });
        plan = super::plan::plan_update_with_vault(
            PlanUpdateRequest {
                fields: &fields,
                ..*request
            },
            vault,
        )?;
    }
    plan.left_siblings = true;
    Ok(plan)
}

/// The keys a prose refusal adds to an error object.
pub(crate) fn refusal_extra(
    gate: &ProseGate<'_>,
    refusal: &ProseRefusal,
) -> Map<String, Value> {
    let mut extra = Map::new();
    extra.insert("field".to_owned(), json!(refusal.field));
    extra.insert("hint".to_owned(), json!(refusal.hint));
    extra.insert("stem".to_owned(), json!(refusal.stem));
    if !refusal.affected.is_empty() {
        extra.insert("affected".to_owned(), json!(gate.affected_json(refusal)));
    }
    extra
}
