//! Native adapter between capture parsing and the records engine.
//!
//! Parse and execution build one immutable route policy through
//! [`record_policy_for_draft`]. Parse resolves claimed intents through the
//! existing planner and one invocation-local folder catalog; ordinary task
//! drafts avoid record-index reads.

use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use super::agent_signature::{AgentSignature, AgentWarning};
use super::albums::registry::RecordTypeSource;
use super::records::context::{RecordContext, RecordKindResolution};
use super::{
    albums::{index::IndexState, write::album_reads_areas, AlbumDeclaration},
    capture_language::{
        candidate_collection_routes, candidate_dirs, AlbumRouteMeta,
        DiagnosticRewrite, PerRouteDecision, RecordRoutePolicy,
    },
};
use super::{
    capture_language::record::RecordNoteIntent,
    capture_language::record_ref::{
        expand_text, first_resolution_refusal, regions_for_intent,
        resolve_tokens, scan_record_refs, RecordRefHit, RecordRefLink,
    },
    records::{
        self, area::AreaLookup, FieldInputState, PlannedRecordProperty,
        PlannedUpdateProperty, RecordCatalog, RecordDiagnostic,
        RecordFieldInput, RecordNoteInput, RecordPlanError,
        RecordPlanErrorCode, RecordStemSource, RecordType,
        ResolvedUpdateTarget,
    },
};

/// Native state shared by every record item in one capture invocation.
/// The immutable route policy owns the already-loaded schema; the catalog
/// is constructed on first record execution and indexes each folder lazily.
pub(crate) struct CaptureRecordContext {
    policy: RecordRoutePolicy,
    vault_root: PathBuf,
    catalog: Option<RecordCatalog>,
    album_edits: Vec<AlbumIndexEdit>,
    created_records: HashMap<String, HashSet<String>>,
    /// Record-note signer, resolved by the first record item and shared by
    /// every later one. `None` until then, so drafts without record items
    /// never read the agent config.
    agent: Option<Option<AgentSignature>>,
    /// The signer that signed at least one bullet in this batch.
    signed_by: Option<AgentSignature>,
    /// Albums with a `prose:` block whose fields this batch set, each with
    /// whether the vault holds its binding ready once that was asked.
    prose_albums: BTreeMap<String, Option<bool>>,
    /// The vault's areas and roots, loaded by the first album whose index or
    /// walk groups by them and shared by the rest of the batch.
    areas: Option<Arc<AreaLookup>>,
}

/// One staged album records-index edit reported for batch output.
/// Repeated items re-render the same album; the latest postimage wins.
#[derive(Debug, Clone)]
pub(crate) struct AlbumIndexEdit {
    pub(crate) relative: PathBuf,
    pub(crate) state: IndexState,
    pub(crate) before: String,
    pub(crate) after: String,
}

impl CaptureRecordContext {
    pub(crate) fn new(policy: RecordRoutePolicy, vault_root: &Path) -> Self {
        Self {
            policy,
            vault_root: vault_root.to_path_buf(),
            catalog: None,
            album_edits: Vec::new(),
            created_records: HashMap::new(),
            agent: None,
            signed_by: None,
            prose_albums: BTreeMap::new(),
            areas: None,
        }
    }

    /// The areas and roots `declaration`'s index and walk group by, or
    /// `None` when they group by something else and nothing is read.
    pub(crate) fn album_areas(
        &mut self,
        declaration: &AlbumDeclaration,
    ) -> Option<Arc<AreaLookup>> {
        if !album_reads_areas(declaration) {
            return None;
        }
        let areas = self.areas.get_or_insert_with(|| {
            Arc::new(AreaLookup::load(&self.vault_root))
        });
        Some(Arc::clone(areas))
    }

    /// Remember that this batch set fields on an album with a `prose:` block.
    pub(crate) fn note_prose_album(&mut self, directory: &str) {
        self.prose_albums
            .entry(directory.to_owned())
            .or_insert(None);
    }

    pub(crate) fn prose_albums(&self) -> Vec<String> {
        self.prose_albums.keys().cloned().collect()
    }

    /// Whether the album's `prose:` binding holds across the vault: one
    /// prose note, named by no other album. It takes a whole-vault look, so
    /// only a capture about to be refused or rearranged asks, and asks once.
    pub(crate) fn prose_binding_ready(&mut self, directory: &str) -> bool {
        if let Some(Some(ready)) = self.prose_albums.get(directory) {
            return *ready;
        }
        let ready = RecordContext::discover_read_only(&self.vault_root)
            .album_claims()
            .iter()
            .any(|entry| {
                entry.declaration.stem == directory && entry.prose_ready()
            });
        self.prose_albums.insert(directory.to_owned(), Some(ready));
        ready
    }

    pub(crate) fn policy(&self) -> &RecordRoutePolicy {
        &self.policy
    }

    /// The batch's record-note signer. The first call resolves it (one
    /// agent-config read per capture request) and returns its `agent_*`
    /// warnings; later calls reuse the signer and return no warnings, so a
    /// batch reports them once and signs every record with one name.
    pub(crate) fn resolve_agent(
        &mut self,
    ) -> (Option<AgentSignature>, Vec<AgentWarning>) {
        if let Some(agent) = &self.agent {
            return (agent.clone(), Vec::new());
        }
        let (agent, warnings) =
            super::agent_signature::resolve_agent_for_request();
        self.agent = Some(agent.clone());
        (agent, warnings)
    }

    /// Remember that `agent` signed at least one staged bullet.
    pub(crate) fn note_signed(&mut self, agent: &AgentSignature) {
        self.signed_by.get_or_insert_with(|| agent.clone());
    }

    /// The signer that signed a bullet in this batch, if any. Feeds the
    /// additive capture JSON `agent` field and the human stderr line.
    pub(crate) fn signed_agent(&self) -> Option<&AgentSignature> {
        self.signed_by.as_ref()
    }

    pub(crate) fn catalog_mut(&mut self) -> &mut RecordCatalog {
        let vault_root = self.vault_root.clone();
        self.catalog
            .get_or_insert_with(|| RecordCatalog::new(&vault_root))
    }

    /// Usable album schema for one route. Every other route outcome returns
    /// `None`, so callers cannot plan against an unclaimed folder.
    pub(crate) fn route_kind_for(
        &self,
        dir: &str,
    ) -> Option<(RecordType, &'static str, Option<AlbumRouteMeta>)> {
        match self.policy.route_decision(dir) {
            Some(PerRouteDecision::AlbumValid { record_type, album }) => {
                Some((record_type.clone(), "album", Some(album.clone())))
            }
            Some(
                PerRouteDecision::AlbumInvalid { .. }
                | PerRouteDecision::AlbumValidForRewrite { .. }
                | PerRouteDecision::Unclaimed
                | PerRouteDecision::DiscoveryIncomplete { .. },
            )
            | None => None,
        }
    }

    /// Additive route warnings resolved alongside the album.
    pub(crate) fn route_warnings_for(
        &self,
        dir: &str,
    ) -> &[crate::native::albums::AlbumFinding] {
        self.policy.route_warnings(dir)
    }

    #[cfg(test)]
    pub(crate) fn catalog_is_loaded(&self, directory: &str) -> bool {
        self.catalog
            .as_ref()
            .is_some_and(|catalog| catalog.is_loaded(directory))
    }

    #[cfg(test)]
    pub(crate) fn catalog_files_opened(&self) -> usize {
        self.catalog.as_ref().map_or(0, RecordCatalog::files_opened)
    }

    #[cfg(test)]
    pub(crate) fn catalog_stats(&self) -> (Vec<String>, usize) {
        self.catalog.as_ref().map_or((Vec::new(), 0), |catalog| {
            (catalog.loaded_directories(), catalog.files_opened())
        })
    }

    /// Report one staged album edit, keeping the original disk preimage
    /// and state while advancing to the latest postimage, so the batch
    /// carries exactly one original-to-final edit per album.
    pub(crate) fn record_album_edit(&mut self, edit: AlbumIndexEdit) {
        if let Some(existing) = self
            .album_edits
            .iter_mut()
            .find(|existing| existing.relative == edit.relative)
        {
            existing.after = edit.after;
        } else {
            self.album_edits.push(edit);
        }
    }

    pub(crate) fn take_album_edits(&mut self) -> Vec<AlbumIndexEdit> {
        std::mem::take(&mut self.album_edits)
    }

    /// Remember record creates for one batch-final walk plan. Updates never
    /// enter this set, so they cannot change walk lines.
    pub(crate) fn record_created_record(
        &mut self,
        directory: &str,
        relative_path: &Path,
    ) {
        self.created_records
            .entry(directory.to_owned())
            .or_default()
            .insert(relative_path.to_string_lossy().replace('\\', "/"));
    }

    pub(crate) fn take_created_records(
        &mut self,
    ) -> HashMap<String, HashSet<String>> {
        std::mem::take(&mut self.created_records)
    }
}

/// A capture item's record metadata after the existing planner has resolved
/// its schema fields, defaults, stem, and destination. Album-backed items
/// carry their source and album presentation so parse, execution, item
/// JSON, note_files, previews, and human success lines agree.
#[derive(Debug, Clone)]
pub(crate) struct RecordParseEntry {
    pub(crate) index: usize,
    pub(crate) intent: RecordNoteIntent,
    pub(crate) action: RecordParseAction,
    pub(crate) record_type: RecordType,
    pub(crate) source: &'static str,
    pub(crate) album: Option<AlbumRouteMeta>,
    pub(crate) title: Option<String>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) stem: Option<String>,
    pub(crate) stem_source: Option<RecordStemSource>,
    pub(crate) properties: Vec<PlannedRecordProperty>,
    pub(crate) update_properties: Vec<PlannedUpdateProperty>,
    pub(crate) missing: Vec<String>,
    pub(crate) invalid: Vec<RecordDiagnostic>,
    pub(crate) warnings: Vec<RecordDiagnostic>,
    pub(crate) plan_issue: Option<RecordParseIssue>,
    pub(crate) near_values: Vec<records::NearValueHint>,
    /// Exact existing or staged target for a safe `record_exists` rewrite.
    pub(crate) duplicate_target_stem: Option<String>,
    /// Resolved `+stem` links for parse / dry-run / commit JSON.
    pub(crate) links: Vec<RecordRefLink>,
    /// Lexer hits including unresolved states, for span stamping.
    pub(crate) ref_hits: Vec<RecordRefHit>,
}

/// Build the item-scoped create-to-update fix shared by `record_exists` and
/// the similar-record picker. The splice covers only the create route and
/// title on the parent line, leaving bullets and surrounding draft bytes
/// untouched. An explicit-new route is a create too, so it is rewritten in
/// exactly the same way when its target is known.
pub(crate) fn create_to_update_rewrite(
    input: &str,
    intent: &RecordNoteIntent,
    target_dir: &str,
    target_stem: &str,
) -> Option<DiagnosticRewrite> {
    if intent.action != super::capture_language::record::RecordAction::Create
        || !intent.dir.eq_ignore_ascii_case(target_dir)
        || !super::capture_language::is_addressable_update_stem(target_stem)
    {
        return None;
    }
    let title = intent.title_range?;
    let (start, end) = (
        intent.route_range.0.min(title.0),
        intent.route_range.1.max(title.1),
    );
    if start > end
        || end > input.len()
        || !input.is_char_boundary(start)
        || !input.is_char_boundary(end)
        || input[start..end].contains('\r')
        || input[start..end].contains('\n')
    {
        return None;
    }
    Some(DiagnosticRewrite {
        start,
        end,
        replacement: format!("@{target_dir}/{target_stem}"),
        label: "Add to it".to_owned(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordParseAction {
    Create,
    Update,
}

#[derive(Debug, Clone)]
pub(crate) struct RecordParseIssue {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) range: Option<Range<usize>>,
}

/// Build the album route policy for one draft from lexical candidates.
/// No candidates means no filesystem reads, so ordinary task drafts pay
/// nothing for record support.
pub(crate) fn record_policy_for_draft(
    vault_root: &Path,
    raw_text: &str,
) -> RecordRoutePolicy {
    record_policy_for_draft_with_presentation(vault_root, raw_text, true)
}

/// Build the minimal route policy used by capture-rewrite's comma and plus
/// assists. It proves album claim and schema validity without loading album
/// owners, breadcrumbs, or record-folder indexes.
pub(crate) fn record_policy_for_rewrite_draft(
    vault_root: &Path,
    raw_text: &str,
) -> RecordRoutePolicy {
    record_policy_for_draft_with_presentation(vault_root, raw_text, false)
}

fn record_policy_for_draft_with_presentation(
    vault_root: &Path,
    raw_text: &str,
    include_presentation: bool,
) -> RecordRoutePolicy {
    let visible =
        super::capture_language::sase_block::mask_sase_blocks_in_raw(raw_text);
    let folder_candidates = candidate_dirs(&visible);
    let mut candidates = folder_candidates.clone();
    for candidate in candidate_collection_routes(&visible) {
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    if candidates.is_empty() {
        return RecordRoutePolicy::absent().with_vault_root(vault_root);
    }
    let mut merged = RecordRoutePolicy::absent().with_vault_root(vault_root);
    for candidate in &candidates {
        let resolution = if include_presentation {
            RecordContext::resolve_route_head(vault_root, candidate, None)
        } else {
            RecordContext::resolve_route_head_for_claim(
                vault_root, candidate, None,
            )
        };
        let (mut decision, warnings) = match resolution {
            Ok(RecordKindResolution::Valid { kind, warnings, .. }) => {
                if kind.source_name() == "album" {
                    match (include_presentation, kind.album.clone()) {
                        (true, Some(identity)) => (
                            PerRouteDecision::AlbumValid {
                                record_type: kind.record_type().clone(),
                                album: AlbumRouteMeta {
                                    stem: identity.stem,
                                    title: identity.title,
                                    owner: identity.owner,
                                    breadcrumb: identity.breadcrumb,
                                },
                            },
                            warnings,
                        ),
                        (false, None) => {
                            let folder_stem = match &kind.sourced.source {
                                RecordTypeSource::Album { path } => {
                                    Path::new(path)
                                        .file_stem()
                                        .and_then(|stem| stem.to_str())
                                        .map(str::to_owned)
                                        .unwrap_or_else(|| candidate.clone())
                                }
                            };
                            (
                                PerRouteDecision::AlbumValidForRewrite {
                                    record_type: kind.record_type().clone(),
                                    folder_stem,
                                },
                                warnings,
                            )
                        }
                        _ => (PerRouteDecision::Unclaimed, Vec::new()),
                    }
                } else {
                    (PerRouteDecision::Unclaimed, Vec::new())
                }
            }
            Ok(RecordKindResolution::Invalid {
                paths, findings, ..
            }) => (
                PerRouteDecision::AlbumInvalid { paths, findings },
                Vec::new(),
            ),
            Ok(RecordKindResolution::Unclaimed { .. }) => {
                (PerRouteDecision::Unclaimed, Vec::new())
            }
            Ok(RecordKindResolution::DiscoveryIncomplete { errors }) => (
                PerRouteDecision::DiscoveryIncomplete {
                    errors: errors.clone(),
                },
                Vec::new(),
            ),
            Err(error) => (
                PerRouteDecision::DiscoveryIncomplete {
                    errors: vec![format!(
                        "could not read album head for `{candidate}`: {error}"
                    )],
                },
                Vec::new(),
            ),
        };
        let alias_stem = match &decision {
            PerRouteDecision::AlbumValid { album, .. } => {
                Some(album.stem.clone())
            }
            PerRouteDecision::AlbumValidForRewrite { folder_stem, .. } => {
                Some(folder_stem.clone())
            }
            _ => None,
        };
        let alias_type = match &decision {
            PerRouteDecision::AlbumValid { record_type, .. }
            | PerRouteDecision::AlbumValidForRewrite { record_type, .. } => {
                Some(record_type)
            }
            _ => None,
        };
        if let (Some(record_type), Some(stem)) = (alias_type, alias_stem)
            && candidate.eq_ignore_ascii_case(&record_type.id)
            && !candidate.eq_ignore_ascii_case(&record_type.dir)
        {
            merged = merged.insert_type_alias(candidate.clone(), stem);
            decision = PerRouteDecision::Unclaimed;
        }
        merged = merged
            .insert_route(candidate.clone(), decision)
            .insert_route_warnings(candidate.clone(), warnings);
    }
    let mut existing = HashSet::new();
    for dir in &folder_candidates {
        if merged.is_usable_record_route(dir) {
            continue;
        }
        if vault_root.join(dir).is_dir() {
            existing.insert(dir.clone());
        }
    }
    merged.with_existing(existing)
}

/// Resolve claimed record items through the records engine. A single lazy
/// folder catalog is shared across this parse invocation, and earlier
/// planned paths reserve their stems for later items in the same draft.
/// Ordinary task drafts return before creating or reading a catalog.
pub(crate) fn resolve_record_intents(
    intents: &[(usize, RecordNoteIntent)],
    policy: Option<&RecordRoutePolicy>,
) -> Vec<RecordParseEntry> {
    if intents.is_empty() {
        return Vec::new();
    }
    let Some(policy) = policy else {
        return Vec::new();
    };
    let Some(vault_root) = policy.vault_root() else {
        return Vec::new();
    };

    let mut catalog = RecordCatalog::new(vault_root);
    resolve_record_intents_with_catalog(intents, Some(policy), &mut catalog)
}

/// Resolve record intents against a caller-owned catalog so a parse or
/// capture invocation can share the same lazy folder indexes.
pub(crate) fn resolve_record_intents_with_catalog(
    intents: &[(usize, RecordNoteIntent)],
    policy: Option<&RecordRoutePolicy>,
    catalog: &mut RecordCatalog,
) -> Vec<RecordParseEntry> {
    if intents.is_empty() {
        return Vec::new();
    }
    let Some(policy) = policy else {
        return Vec::new();
    };
    if !policy.has_route_decisions() {
        return Vec::new();
    }
    let Some(vault_root) = policy.vault_root() else {
        return Vec::new();
    };

    let now = super::env::current_datetime();
    let timezone = super::day_timezone().ok().flatten();
    // One gesture, one minute, one signer: parse and complete preview the
    // same signed bytes the commit writes. Warnings surface on the commit.
    let (agent, _) = super::agent_signature::resolve_agent_for_request();
    let today = now.date();
    let mut reserved_paths = Vec::new();
    let mut overlay = HashMap::new();
    let mut entries = Vec::with_capacity(intents.len());

    for (index, intent) in intents {
        // Only explicitly resolved album routes can create record notes.
        let (record_type_owned, source, album, render_identity): (
            RecordType,
            &'static str,
            Option<AlbumRouteMeta>,
            super::records::RecordRenderIdentity,
        ) = match policy.route_decision(&intent.dir) {
            Some(PerRouteDecision::AlbumValid { record_type, album }) => (
                record_type.clone(),
                "album",
                Some(album.clone()),
                super::records::RecordRenderIdentity::Album,
            ),
            Some(PerRouteDecision::AlbumInvalid { .. })
            | Some(PerRouteDecision::AlbumValidForRewrite { .. })
            | Some(PerRouteDecision::Unclaimed)
            | Some(PerRouteDecision::DiscoveryIncomplete { .. }) => {
                // The grammar already refused these routes; no intent
                // should exist.
                continue;
            }
            None => continue,
        };
        let record_type = &record_type_owned;
        // Adapt the album schema to the shared planner's single-type input so
        // its catalog, overlay, and collision logic stay in one place.
        let synthetic;
        synthetic = records::RecordsConfig {
            types: vec![record_type.clone()],
        };
        let config: &records::RecordsConfig = &synthetic;
        let field_inputs = field_inputs_from_intent(intent);
        let predicted_stem = match intent.action {
            super::capture_language::record::RecordAction::Create => {
                resolved_destination(intent, record_type).0
            }
            super::capture_language::record::RecordAction::Update => {
                intent.update_stem.clone()
            }
        };
        let (ref_hits, links, ref_issue) =
            resolve_intent_refs(intent, catalog, predicted_stem.as_deref());
        let near_values =
            collect_near_value_hints(catalog, record_type, intent);
        match intent.action {
            super::capture_language::record::RecordAction::Create => {
                let note_hits = if ref_issue.is_none() {
                    ref_hits.as_slice()
                } else {
                    &[]
                };
                let (notes, section_issue) =
                    match record_note_inputs_with_sections(
                        intent,
                        note_hits,
                        &HashMap::new(),
                        None,
                    ) {
                        Ok(notes) => (notes, None),
                        Err(issue) => (record_note_inputs(intent), Some(issue)),
                    };
                let request = records::RecordCreateRequest {
                    config,
                    record_type: &record_type.id,
                    title: &intent.title,
                    explicit_stem: intent.explicit_stem.as_deref(),
                    fields: &field_inputs,
                    notes: &notes,
                    now,
                    timezone,
                    vault_root,
                    reserved_paths: &reserved_paths,
                    agent: agent.as_ref(),
                };
                match records::plan_create_with_identity(
                    request,
                    catalog,
                    render_identity,
                ) {
                    Ok(plan) => {
                        reserved_paths.push(plan.path.clone());
                        if let Some(markdown) = plan.markdown.as_ref() {
                            overlay.insert(
                                overlay_key(&intent.dir, &plan.stem),
                                OverlaySnapshot {
                                    path: plan.path.clone(),
                                    stem: plan.stem.clone(),
                                    title: plan.title.clone(),
                                    markdown: markdown.clone(),
                                },
                            );
                        }
                        entries.push(RecordParseEntry {
                            index: *index,
                            intent: intent.clone(),
                            action: RecordParseAction::Create,
                            record_type: record_type.clone(),
                            source,
                            album: album.clone(),
                            title: Some(plan.title.clone()),
                            path: Some(plan.path),
                            stem: Some(plan.stem),
                            stem_source: Some(plan.stem_source),
                            properties: plan.properties,
                            update_properties: Vec::new(),
                            missing: plan.missing,
                            invalid: plan.invalid,
                            warnings: Vec::new(),
                            plan_issue: section_issue,
                            near_values,
                            duplicate_target_stem: None,
                            links: links.clone(),
                            ref_hits: ref_hits.clone(),
                        });
                    }
                    Err(error) => {
                        let field_plan = records::plan_fields_with_vault(
                            record_type,
                            &field_inputs,
                            today,
                            Some(vault_root.into()),
                        );
                        let (stem, stem_source, path) =
                            resolved_destination(intent, record_type);
                        let duplicate_target_stem = safe_duplicate_target_stem(
                            config,
                            catalog,
                            vault_root,
                            record_type,
                            intent,
                            stem.as_deref(),
                            &error,
                            &overlay,
                        );
                        if error.code != RecordPlanErrorCode::PathCollision
                            && let Some(path) = path.as_ref()
                        {
                            reserved_paths.push(path.clone());
                        }
                        entries.push(RecordParseEntry {
                            index: *index,
                            intent: intent.clone(),
                            action: RecordParseAction::Create,
                            record_type: record_type.clone(),
                            source,
                            album: album.clone(),
                            title: Some(intent.title.clone()),
                            path,
                            stem,
                            stem_source,
                            properties: field_plan.properties,
                            update_properties: Vec::new(),
                            missing: field_plan.missing,
                            invalid: field_plan.invalid,
                            warnings: Vec::new(),
                            plan_issue: Some(section_issue.unwrap_or_else(
                                || plan_issue(error, intent, record_type),
                            )),
                            near_values,
                            duplicate_target_stem,
                            links: links.clone(),
                            ref_hits: ref_hits.clone(),
                        });
                    }
                }
            }
            super::capture_language::record::RecordAction::Update => {
                let stem = intent.update_stem.as_deref().unwrap_or_default();
                let resolved = match resolve_update_snapshot(
                    config,
                    catalog,
                    record_type,
                    vault_root,
                    &overlay,
                    stem,
                ) {
                    Ok(resolved) => resolved,
                    Err(error) => {
                        entries.push(RecordParseEntry {
                            index: *index,
                            intent: intent.clone(),
                            action: RecordParseAction::Update,
                            record_type: record_type.clone(),
                            source,
                            album: album.clone(),
                            title: error.title,
                            path: error.path,
                            stem: Some(
                                error.stem.unwrap_or_else(|| stem.to_owned()),
                            ),
                            stem_source: Some(RecordStemSource::Existing),
                            properties: Vec::new(),
                            update_properties: Vec::new(),
                            missing: Vec::new(),
                            invalid: Vec::new(),
                            warnings: Vec::new(),
                            plan_issue: Some(RecordParseIssue {
                                code: error.code,
                                message: error.message,
                                range: intent
                                    .stem_range
                                    .map(|(start, end)| start..end),
                            }),
                            near_values,
                            duplicate_target_stem: None,
                            links: links.clone(),
                            ref_hits: ref_hits.clone(),
                        });
                        overlay_ref_issue(
                            entries.last_mut(),
                            *index,
                            ref_issue,
                        );
                        continue;
                    }
                };
                let note_hits = if ref_issue.is_none() {
                    ref_hits.as_slice()
                } else {
                    &[]
                };
                let (notes, section_issue) =
                    match record_note_inputs_with_sections(
                        intent,
                        note_hits,
                        &HashMap::new(),
                        Some(&resolved.original),
                    ) {
                        Ok(notes) => (notes, None),
                        Err(issue) => (record_note_inputs(intent), Some(issue)),
                    };
                match records::plan_update_with_vault(
                    records::PlanUpdateRequest {
                        target: &resolved.target,
                        original: &resolved.original,
                        fields: &field_inputs,
                        notes: &notes,
                        now,
                        agent: agent.as_ref(),
                    },
                    Some(vault_root.into()),
                ) {
                    Ok(plan) => {
                        if let Some(markdown) = plan.markdown.as_ref() {
                            overlay.insert(
                                overlay_key(&intent.dir, &plan.stem),
                                OverlaySnapshot {
                                    path: plan.path.clone(),
                                    stem: plan.stem.clone(),
                                    title: plan.title.clone(),
                                    markdown: markdown.clone(),
                                },
                            );
                        }
                        entries.push(RecordParseEntry {
                            index: *index,
                            intent: intent.clone(),
                            action: RecordParseAction::Update,
                            record_type: record_type.clone(),
                            source,
                            album: album.clone(),
                            title: Some(plan.title.clone()),
                            path: Some(plan.path),
                            stem: Some(plan.stem),
                            stem_source: Some(RecordStemSource::Existing),
                            properties: Vec::new(),
                            update_properties: plan.properties,
                            missing: plan.missing,
                            invalid: plan.invalid,
                            warnings: plan.warnings,
                            plan_issue: section_issue,
                            near_values,
                            duplicate_target_stem: None,
                            links: links.clone(),
                            ref_hits: ref_hits.clone(),
                        });
                    }
                    Err(error) => {
                        let range = error
                            .field
                            .as_deref()
                            .and_then(|key| {
                                intent
                                    .fields
                                    .iter()
                                    .find(|field| field.key == key)
                                    .map(|field| field.value_range)
                            })
                            .or(intent.stem_range);
                        entries.push(RecordParseEntry {
                            index: *index,
                            intent: intent.clone(),
                            action: RecordParseAction::Update,
                            record_type: record_type.clone(),
                            source,
                            album: album.clone(),
                            title: Some(resolved.target.title),
                            path: Some(resolved.target.path),
                            stem: Some(resolved.target.stem),
                            stem_source: Some(RecordStemSource::Existing),
                            properties: Vec::new(),
                            update_properties: Vec::new(),
                            missing: Vec::new(),
                            invalid: Vec::new(),
                            warnings: Vec::new(),
                            plan_issue: Some(section_issue.unwrap_or_else(
                                || RecordParseIssue {
                                    code: "record_invalid_value",
                                    message: error.to_string(),
                                    range: range.map(|(start, end)| start..end),
                                },
                            )),
                            near_values,
                            duplicate_target_stem: None,
                            links: links.clone(),
                            ref_hits: ref_hits.clone(),
                        });
                    }
                }
            }
        }
        overlay_ref_issue(entries.last_mut(), *index, ref_issue);
    }
    entries
}

fn overlay_ref_issue(
    entry: Option<&mut RecordParseEntry>,
    index: usize,
    issue: Option<RecordParseIssue>,
) {
    let Some(entry) = entry else {
        return;
    };
    if entry.index == index && entry.plan_issue.is_none() {
        entry.plan_issue = issue;
    }
}

pub(crate) fn record_note_inputs_with_sections(
    intent: &RecordNoteIntent,
    hits: &[RecordRefHit],
    clip_rows: &HashMap<usize, Vec<String>>,
    existing_markdown: Option<&str>,
) -> Result<Vec<RecordNoteInput>, RecordParseIssue> {
    let headings = existing_markdown
        .map(super::capture_language::notebook::notebook_sections)
        .unwrap_or_default();
    let mut resolved = intent.clone();
    for group in &mut resolved.notes {
        let Some(section) = group.section.clone() else {
            continue;
        };
        // A section without a selector keeps the title it already has.
        let exact = group
            .section_selector
            .as_ref()
            .is_none_or(|selector| selector.exact);
        let place = resolve_record_section(
            &headings,
            &section,
            exact,
            &record_target_label(intent),
            "capture",
        )
        .map_err(|refusal| RecordParseIssue {
            code: refusal.code,
            message: refusal.message,
            range: group.section_range.map(|(start, end)| start..end),
        })?;
        group.section = Some(place.title);
    }
    Ok(record_note_inputs_expanded(&resolved, clip_rows, hits))
}

/// The `##` section of one record that a selector names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordSection {
    /// The heading as the record has it, or the title a write creates.
    pub(crate) title: String,
    /// The heading's line, or `None` when the record has no such section.
    pub(crate) line_index: Option<usize>,
}

/// Why a selector names no single record section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordSectionRefusal {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

/// Find or name the section a record bullet goes to. A quoted (`exact`)
/// selector is taken as written; any other reads each hyphen as a space and
/// refuses a near miss. `label` names the record, and `retry` the action to
/// repeat once two equal headings are told apart.
pub(crate) fn resolve_record_section(
    headings: &[super::capture_language::notebook::NotebookSection],
    section: &str,
    exact: bool,
    label: &str,
    retry: &str,
) -> Result<RecordSection, RecordSectionRefusal> {
    use super::{
        capture_language::place,
        capture_project_note::normalize_project_section_title,
    };

    let key = if exact {
        normalize_project_section_title(section)
    } else {
        normalize_project_section_title(&section.replace('-', " "))
    };
    let matches = headings
        .iter()
        .filter(|heading| {
            normalize_project_section_title(&heading.title) == key
        })
        .collect::<Vec<_>>();
    match matches.as_slice() {
        [] => {}
        [heading] => {
            return Ok(RecordSection {
                title: heading.title.clone(),
                line_index: Some(heading.line_index),
            });
        }
        [first, ..] => {
            let lines = matches
                .iter()
                .map(|heading| (heading.line_index + 1).to_string())
                .collect::<Vec<_>>()
                .join(" and ");
            return Err(RecordSectionRefusal {
                code: "record_section_ambiguous",
                message: format!(
                    "{label} has {} sections titled “{}” (lines {lines}); rename one, then {retry} again",
                    matches.len(),
                    first.title,
                ),
            });
        }
    }
    if exact {
        return Ok(RecordSection {
            title: section.to_owned(),
            line_index: None,
        });
    }
    let places = headings
        .iter()
        .map(|heading| {
            place::PlaceCandidate::from_heading(
                &heading.title,
                heading.line_index,
            )
        })
        .collect::<Vec<_>>();
    let created = place::format_notebook_section_create_title(section);
    if let Some(near) = place::find_key_near_duplicate(&places, section) {
        let suggestion = if place::is_place_slug(&near.slug) {
            format!("#{}", near.slug)
        } else {
            format!("#\"{}\"", near.title.replace('"', "\\\""))
        };
        return Err(RecordSectionRefusal {
            code: "record_section_near_miss",
            message: format!(
                "did you mean `{suggestion}`? write `#\"{created}\"` to create {created}"
            ),
        });
    }
    Ok(RecordSection {
        title: created,
        line_index: None,
    })
}

fn record_target_label(intent: &RecordNoteIntent) -> String {
    match intent.action {
        super::capture_language::record::RecordAction::Create => {
            format!("{}/{}.md", intent.dir, intent.title)
        }
        super::capture_language::record::RecordAction::Update => format!(
            "{}/{}.md",
            intent.dir,
            intent.update_stem.as_deref().unwrap_or_default()
        ),
    }
}

pub(crate) fn resolve_intent_refs(
    intent: &RecordNoteIntent,
    catalog: &mut RecordCatalog,
    current_stem: Option<&str>,
) -> (
    Vec<RecordRefHit>,
    Vec<RecordRefLink>,
    Option<RecordParseIssue>,
) {
    let tokens = scan_record_refs("", &regions_for_intent(intent));
    if tokens.is_empty() {
        return (Vec::new(), Vec::new(), None);
    }
    let folder = catalog.folder(&intent.dir).clone();
    let hits = resolve_tokens(&tokens, &folder, current_stem);
    let issue =
        first_resolution_refusal(&hits).map(|diagnostic| RecordParseIssue {
            code: diagnostic.code,
            message: diagnostic.message,
            range: diagnostic.range.map(|(start, end)| start..end),
        });
    let links = hits.iter().filter_map(RecordRefHit::link).collect();
    (hits, links, issue)
}

#[derive(Clone)]
struct OverlaySnapshot {
    path: PathBuf,
    stem: String,
    title: String,
    markdown: String,
}

struct OverlayResolveError {
    code: &'static str,
    message: String,
    title: Option<String>,
    path: Option<PathBuf>,
    stem: Option<String>,
}

struct OverlayResolved {
    target: ResolvedUpdateTarget,
    original: String,
}

fn overlay_key(dir: &str, stem: &str) -> String {
    format!("{}/{}", dir.to_lowercase(), stem.to_lowercase())
}

fn safe_duplicate_target_stem(
    config: &records::RecordsConfig,
    catalog: &mut RecordCatalog,
    vault_root: &Path,
    record_type: &RecordType,
    intent: &RecordNoteIntent,
    stem: Option<&str>,
    error: &RecordPlanError,
    overlay: &HashMap<String, OverlaySnapshot>,
) -> Option<String> {
    if error.code != RecordPlanErrorCode::PathCollision {
        return None;
    }
    let [collision_path] = error.paths.as_slice() else {
        return None;
    };
    let stem = stem?;
    // The rewrite drops the draft's title. A shortened title can collide
    // with a different one, so then only the same title is safe to drop.
    let shortened = intent.explicit_stem.is_none()
        && records::stem::is_shortened_title(&intent.title);
    let title_is_safe =
        |existing: Option<&str>| !shortened || existing == Some(&intent.title);
    if let Some(snapshot) = overlay.get(&overlay_key(&record_type.dir, stem))
        && snapshot.path == *collision_path
    {
        if !title_is_safe(Some(&snapshot.title)) {
            return None;
        }
        let candidate = snapshot.stem.clone();
        if !super::capture_language::is_addressable_update_stem(&candidate) {
            return None;
        }
        // A staged target that shadows a symlinked note is not a safe
        // update: the real update would refuse the alias.
        if let Ok(meta) =
            std::fs::symlink_metadata(vault_root.join(collision_path))
            && meta.file_type().is_symlink()
        {
            return None;
        }
        return Some(candidate);
    }
    let candidate = match catalog.folder(&record_type.dir).lookup_stem(stem) {
        records::StemLookup::Exact(note)
            if note.relative_path == *collision_path
                && title_is_safe(note.title.as_deref()) =>
        {
            note.stem.clone()
        }
        records::StemLookup::Exact(_)
        | records::StemLookup::Ambiguous(_)
        | records::StemLookup::None => return None,
    };
    if !super::capture_language::is_addressable_update_stem(&candidate) {
        return None;
    }
    // Offer the rewrite only when a real update resolves to the same path,
    // so symlinked aliases and other unsafe targets have no rewrite.
    match records::resolve_update_target(
        config,
        catalog,
        &record_type.id,
        &candidate,
    ) {
        Ok(target) if target.path == *collision_path => Some(candidate),
        Ok(_) | Err(_) => None,
    }
}

fn resolve_update_snapshot(
    config: &records::RecordsConfig,
    catalog: &mut RecordCatalog,
    record_type: &RecordType,
    vault_root: &Path,
    overlay: &HashMap<String, OverlaySnapshot>,
    stem: &str,
) -> Result<OverlayResolved, OverlayResolveError> {
    if let Some(snapshot) = overlay.get(&overlay_key(&record_type.dir, stem)) {
        return Ok(OverlayResolved {
            target: ResolvedUpdateTarget {
                record_type: record_type.clone(),
                path: snapshot.path.clone(),
                stem: snapshot.stem.clone(),
                title: snapshot.title.clone(),
            },
            original: snapshot.markdown.clone(),
        });
    }
    let target = match records::resolve_update_target(
        config,
        catalog,
        &record_type.id,
        stem,
    ) {
        Ok(target) => target,
        Err(error) => {
            return Err(OverlayResolveError {
                code: error.code.diagnostic_code(),
                message: error.message,
                title: None,
                path: None,
                stem: Some(stem.to_owned()),
            });
        }
    };
    match std::fs::read_to_string(vault_root.join(&target.path)) {
        Ok(original) => Ok(OverlayResolved { target, original }),
        Err(error) => Err(OverlayResolveError {
            code: "record_invalid_value",
            message: format!(
                "cannot read existing record {}: {error}",
                target.path.display()
            ),
            title: Some(target.title),
            path: Some(target.path),
            stem: Some(target.stem),
        }),
    }
}

fn collect_near_value_hints(
    catalog: &mut RecordCatalog,
    record_type: &RecordType,
    intent: &RecordNoteIntent,
) -> Vec<records::NearValueHint> {
    let needs_index = record_type.fields.iter().any(|field| {
        field.suggest && matches!(field.kind, records::FieldKind::Text)
    });
    if !needs_index {
        return Vec::new();
    }
    let folder = catalog.folder(&intent.dir);
    let mut hints = Vec::new();
    for field in &intent.fields {
        let Some(schema) = record_type.field(&field.key) else {
            continue;
        };
        if !schema.suggest || !matches!(schema.kind, records::FieldKind::Text) {
            continue;
        }
        if field.value.is_empty() {
            continue;
        }
        if schema.list {
            for (member, range) in
                list_member_ranges(&field.value, field.value_range.0)
            {
                if let Some(hint) =
                    folder.near_value_hint(&field.key, &member, range)
                {
                    hints.push(hint);
                }
            }
        } else if let Some(hint) = folder.near_value_hint(
            &field.key,
            &field.value,
            field.value_range.0..field.value_range.1,
        ) {
            hints.push(hint);
        }
    }
    hints
}

fn list_member_ranges(
    value: &str,
    value_start: usize,
) -> Vec<(String, std::ops::Range<usize>)> {
    let Ok(members) = records::schema::split_list_members(value) else {
        return vec![(
            value.to_string(),
            value_start..value_start + value.len(),
        )];
    };
    let mut ranges = Vec::new();
    let mut search_from = 0;
    for member in members {
        let Some(relative) = value[search_from..].find(&member) else {
            continue;
        };
        let start = value_start + search_from + relative;
        ranges.push((member.clone(), start..start + member.len()));
        search_from += relative + member.len();
    }
    ranges
}

fn resolved_destination(
    intent: &RecordNoteIntent,
    record_type: &RecordType,
) -> (Option<String>, Option<RecordStemSource>, Option<PathBuf>) {
    let stem = if let Some(explicit) = intent.explicit_stem.as_deref() {
        (records::stem::is_valid_explicit_stem(explicit)
            && records::stem::explicit_stem_length_error(explicit).is_none())
        .then(|| explicit.to_owned())
    } else {
        records::stem::record_stem(&intent.title)
    };
    let source = stem.as_ref().map(|_| {
        if intent.explicit_stem.is_some() {
            RecordStemSource::Explicit
        } else {
            RecordStemSource::Title
        }
    });
    let path = stem
        .as_ref()
        .map(|stem| PathBuf::from(&record_type.dir).join(format!("{stem}.md")));
    (stem, source, path)
}

/// Convert parsed field bullets into engine inputs. Repeated list
/// bullets stay separate so `plan_create` can combine them.
pub(crate) fn field_inputs_from_intent(
    intent: &RecordNoteIntent,
) -> Vec<RecordFieldInput> {
    intent
        .fields
        .iter()
        .map(|field| RecordFieldInput {
            key: field.key.clone(),
            state: if field.value.is_empty() {
                FieldInputState::SuppliedEmpty
            } else {
                FieldInputState::SuppliedValues(vec![field.value.clone()])
            },
            source_range: Some(field.value_range.0..field.value_range.1),
        })
        .collect()
}

/// Convert grouped capture notes into engine note inputs. Explicit bold
/// section groups become one section input with flattened children;
/// ordinary groups become one input per first-level line.
pub(crate) fn record_note_inputs(
    intent: &RecordNoteIntent,
) -> Vec<RecordNoteInput> {
    record_note_inputs_with_clip_rows(intent, &HashMap::new())
}

/// Convert record-note content to engine inputs, inserting clipboard rows
/// at their owning line. `clip_rows` is keyed by per-item source ordinal.
pub(crate) fn record_note_inputs_with_clip_rows(
    intent: &RecordNoteIntent,
    clip_rows: &HashMap<usize, Vec<String>>,
) -> Vec<RecordNoteInput> {
    record_note_inputs_expanded(intent, clip_rows, &[])
}

/// Same as [`record_note_inputs_with_clip_rows`], expanding resolved
/// `+stem` tokens into titled wikilinks.
pub(crate) fn record_note_inputs_expanded(
    intent: &RecordNoteIntent,
    clip_rows: &HashMap<usize, Vec<String>>,
    hits: &[RecordRefHit],
) -> Vec<RecordNoteInput> {
    let mut inputs = Vec::new();
    if intent.action == super::capture_language::record::RecordAction::Update
        && !intent.title.is_empty()
    {
        let base = intent.title_range.map(|(start, _)| start).unwrap_or(0);
        inputs.push(RecordNoteInput {
            text: expand_text(&intent.title, hits, base),
            children: Vec::new(),
            section: false,
            nested: Vec::new(),
        });
    }
    if let Some(rows) = clip_rows.get(&intent.parent_source.ordinal) {
        inputs.extend(rows.iter().map(RecordNoteInput::bullet));
    }
    for group in &intent.notes {
        if let Some(section) = group.section.as_deref() {
            let mut children = Vec::new();
            for line in &group.lines {
                append_section_line(&mut children, line, clip_rows, hits);
                for child in &line.children {
                    append_section_line(&mut children, child, clip_rows, hits);
                }
            }
            if let Some(source) = &group.section_source
                && let Some(rows) = clip_rows.get(&source.ordinal)
            {
                children.extend(rows.iter().cloned());
            }
            inputs.push(RecordNoteInput::section(section, children));
        } else {
            for line in &group.lines {
                if line.slot {
                    if let Some(rows) = clip_rows.get(&line.source.ordinal) {
                        inputs.extend(rows.iter().map(RecordNoteInput::bullet));
                    }
                    continue;
                }
                let mut children = Vec::new();
                for child in &line.children {
                    append_note_child(&mut children, child, clip_rows, hits);
                }
                if let Some(rows) = clip_rows.get(&line.source.ordinal) {
                    children.extend(rows.iter().cloned());
                }
                inputs.push(RecordNoteInput {
                    text: expand_text(&line.text, hits, line.range.0),
                    children,
                    section: false,
                    nested: Vec::new(),
                });
            }
        }
    }
    inputs
}

fn append_section_line(
    children: &mut Vec<String>,
    line: &super::capture_language::record::RecordNoteLine,
    clip_rows: &HashMap<usize, Vec<String>>,
    hits: &[RecordRefHit],
) {
    if line.slot {
        if let Some(rows) = clip_rows.get(&line.source.ordinal) {
            children.extend(rows.iter().cloned());
        }
        return;
    }
    let mut rendered = expand_text(&line.text, hits, line.range.0);
    if let Some(rows) = clip_rows.get(&line.source.ordinal) {
        for row in rows {
            rendered.push_str("\n  - ");
            rendered.push_str(row);
        }
    }
    children.push(rendered);
}

fn append_note_child(
    children: &mut Vec<String>,
    line: &super::capture_language::record::RecordNoteLine,
    clip_rows: &HashMap<usize, Vec<String>>,
    hits: &[RecordRefHit],
) {
    if line.slot {
        if let Some(rows) = clip_rows.get(&line.source.ordinal) {
            children.extend(rows.iter().cloned());
        }
        return;
    }
    let mut rendered = expand_text(&line.text, hits, line.range.0);
    if let Some(rows) = clip_rows.get(&line.source.ordinal) {
        for row in rows {
            rendered.push_str("\n    - ");
            rendered.push_str(row);
        }
    }
    children.push(rendered);
}

/// Convert an engine value to its machine-readable JSON form. Parse output
/// and `capture` note_files share this so canonical values retain their
/// numeric, list, choice, date, and explicit-none representations.
pub(crate) fn record_value_json(
    value: &super::records::RecordValue,
) -> serde_json::Value {
    use super::records::{RecordDate, RecordScalar, RecordValue};

    fn scalar(value: &RecordScalar) -> serde_json::Value {
        match value {
            RecordScalar::Text(value) | RecordScalar::Choice(value) => {
                json!(value)
            }
            RecordScalar::Date(RecordDate::Resolved(date)) => {
                json!(date.format("%Y-%m-%d").to_string())
            }
            RecordScalar::Date(RecordDate::Today) => json!("today"),
            RecordScalar::Date(RecordDate::Yesterday) => json!("yesterday"),
            RecordScalar::Link(value) => json!(value),
            RecordScalar::Url(value) => json!(value.to_string()),
            RecordScalar::Number(value) => json!(value),
        }
    }

    match value {
        RecordValue::Scalar(value) => scalar(value),
        RecordValue::List(values) => {
            serde_json::Value::Array(values.iter().map(scalar).collect())
        }
    }
}

/// Teaching copy for a path collision: name the existing file and offer
/// the working update spelling.
pub(crate) fn collision_message(
    error: &RecordPlanError,
    intent: &RecordNoteIntent,
    record_type: &RecordType,
) -> String {
    let path = error
        .paths
        .first()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "the requested path".to_string());
    let stem = error
        .paths
        .first()
        .and_then(|path| path.file_stem())
        .and_then(|stem| stem.to_str())
        .or(intent.explicit_stem.as_deref())
        .unwrap_or("<stem>");
    let mut message = format!(
        "record already exists: {path}; add to it with `@{}/{stem}`",
        record_type.dir,
    );
    if intent.explicit_stem.is_none()
        && records::stem::is_shortened_title(&intent.title)
    {
        message.push_str(&format!(
            ", or, since the title was shortened to fit a filename, name a different record with `@{}/^<stem>`",
            record_type.dir,
        ));
    }
    message
}

fn plan_issue(
    error: RecordPlanError,
    intent: &RecordNoteIntent,
    record_type: &RecordType,
) -> RecordParseIssue {
    let code = error.code.diagnostic_code();
    let message = match error.code {
        RecordPlanErrorCode::PathCollision => {
            collision_message(&error, intent, record_type)
        }
        _ => error.message,
    };
    let range = match error.code {
        RecordPlanErrorCode::PathCollision
        | RecordPlanErrorCode::ExplicitStemRequired => intent.title_range,
        RecordPlanErrorCode::EmptyTitle
        | RecordPlanErrorCode::FolderUnavailable => Some(intent.route_range),
        RecordPlanErrorCode::InvalidExplicitStem
        | RecordPlanErrorCode::ReservedStem => intent.stem_range,
        RecordPlanErrorCode::UnknownRecordType => intent.route_range.into(),
    };
    RecordParseIssue {
        code,
        message,
        range: range.map(|(start, end)| start..end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::albums::registry;
    use crate::native::capture_language::{
        rewrite_draft_with, sigil_alias_tip_with, AlbumRouteMeta,
        PerRouteDecision, RewritePolicies, RewriteRule,
    };
    use crate::native::records::context;
    use crate::native::records::{
        FieldInputState, RecordCreateRequest, RecordsConfig,
    };
    use chrono::NaiveDate;

    fn no_clip_source() -> crate::native::capture_language::ClipSourceIdentity {
        crate::native::capture_language::ClipSourceIdentity {
            line: 1,
            start: 0,
            end: 0,
            ordinal: 0,
        }
    }

    const CONFIG: &str = r#"records:
  restaurant:
    dir: eat
    label: Restaurant
    fields:
      status:
        required: true
        values: {liked: Liked}
"#;

    #[test]
    fn invocation_context_reuses_schema_and_folder_index() {
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        std::fs::create_dir_all(root.join("eat")).expect("record folder");
        std::fs::write(
            root.join("eat/existing.md"),
            "---\ntitle: Existing\nstatus: liked\n---\n# Existing\n",
        )
        .expect("existing record");
        let config_path = root.join("config.yml");
        std::fs::write(&config_path, CONFIG).expect("config");
        let config = crate::native::records::schema::parse_records_config(
            CONFIG,
            &config_path,
        )
        .expect("valid config");
        let record_type = config.record_type("restaurant").unwrap().clone();
        let route_config = RecordsConfig {
            types: vec![record_type.clone()],
        };
        let policy = RecordRoutePolicy::absent()
            .insert_route(
                "eat".to_owned(),
                PerRouteDecision::AlbumValid {
                    record_type,
                    album: AlbumRouteMeta {
                        stem: "eat".to_owned(),
                        title: "Restaurants".to_owned(),
                        owner: Some("body".to_owned()),
                        breadcrumb: vec![
                            "Body".to_owned(),
                            "Restaurants".to_owned(),
                        ],
                    },
                },
            )
            .with_vault_root(root);
        let mut context = CaptureRecordContext::new(policy, root);
        assert_eq!(context.catalog_files_opened(), 0);
        assert!(!context.catalog_is_loaded("eat"));

        let fields = vec![RecordFieldInput {
            key: "status".to_string(),
            state: FieldInputState::SuppliedValues(vec!["liked".to_string()]),
            source_range: None,
        }];
        let now = NaiveDate::from_ymd_opt(2026, 10, 7)
            .unwrap()
            .and_hms_opt(13, 40, 0)
            .unwrap();
        {
            let config = &route_config;
            let catalog = context.catalog_mut();
            let catalog_address = catalog as *mut _;
            let first = records::plan_create(
                RecordCreateRequest {
                    config,
                    record_type: "restaurant",
                    title: "Ramen",
                    explicit_stem: None,
                    fields: &fields,
                    notes: &[],
                    now,
                    timezone: None,
                    vault_root: root,
                    reserved_paths: &[],
                    agent: None,
                },
                catalog,
            )
            .expect("first record plan");
            assert_eq!(first.path, PathBuf::from("eat/ramen.md"));
            assert_eq!(catalog.files_opened(), 1);
            assert!(catalog.is_loaded("eat"));

            let same_catalog = context.catalog_mut();
            assert_eq!(same_catalog as *mut _, catalog_address);
        }
        {
            let config = &route_config;
            let catalog = context.catalog_mut();
            let second = records::plan_create(
                RecordCreateRequest {
                    config,
                    record_type: "restaurant",
                    title: "Udon",
                    explicit_stem: None,
                    fields: &fields,
                    notes: &[],
                    now,
                    timezone: None,
                    vault_root: root,
                    reserved_paths: &[],
                    agent: None,
                },
                catalog,
            )
            .expect("second record plan");
            assert_eq!(second.path, PathBuf::from("eat/udon.md"));
            assert_eq!(catalog.files_opened(), 1);
        }
        assert!(context.catalog_is_loaded("eat"));
        assert_eq!(context.catalog_files_opened(), 1);

        // An ordinary-task lexical preflight returns before album or index
        // reads, leaving its invocation context catalog completely lazy.
        let absent = record_policy_for_draft(root, "Buy milk");
        assert!(!absent.has_route_decisions());
        let task_context = CaptureRecordContext::new(absent, root);
        assert!(!task_context.catalog_is_loaded("eat"));
        assert_eq!(task_context.catalog_files_opened(), 0);
    }

    fn album_vault(root: &std::path::Path) {
        std::fs::write(
            root.join("body.md"),
            "---\ntype: [[area]]\n---\n# Body\n",
        )
        .expect("area note");
        std::fs::write(
            root.join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Places\nrecord:\n  noun: restaurant\n  label: Restaurant\n  fields: {}\n---\n# Restaurants and Cafes\n",
        )
        .expect("album note");
        std::fs::create_dir_all(root.join("eat")).expect("record folder");
    }

    fn add_drink_album(root: &std::path::Path) {
        std::fs::write(
            root.join("drink.md"),
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nrecord:\n  noun: drink\n  label: Drink\n  fields: {}\n---\n# Drinks\n",
        )
        .expect("drink album");
        std::fs::create_dir_all(root.join("drink"))
            .expect("drink record folder");
    }

    fn create_intent(dir: &str, title: &str) -> RecordNoteIntent {
        RecordNoteIntent {
            action:
                super::super::capture_language::record::RecordAction::Create,
            dir: dir.to_owned(),
            title: title.to_owned(),
            explicit_stem: None,
            update_stem: None,
            fields: Vec::new(),
            notes: Vec::new(),
            clip: None,
            clip_range: None,
            parent_source: no_clip_source(),
            route_range: (0, 5),
            title_range: Some((6, 6 + title.len())),
            stem_range: None,
        }
    }

    #[test]
    fn album_create_carries_source_metadata_and_canonical_storage() {
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        album_vault(root);
        // Album schemas resolve without a host-config record registry.
        let policy = record_policy_for_draft(root, "Ani Ramen House @eat/");
        let entries = resolve_record_intents(
            &[(0, create_intent("eat", "Ani Ramen House"))],
            Some(&policy),
        );
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.source, "album");
        assert_eq!(entry.record_type.id, "restaurant");
        assert_eq!(entry.record_type.dir, "eat");
        let album = entry.album.as_ref().expect("album metadata");
        assert_eq!(album.stem, "eat");
        assert_eq!(album.title, "Restaurants and Cafes");
        assert_eq!(album.owner.as_deref(), Some("body"));
        assert!(album.breadcrumb.contains(&album.title));
        // Byte-exact storage spelling: album parent plus canonical type.
        let synthetic = records::RecordsConfig {
            types: vec![entry.record_type.clone()],
        };
        let mut catalog = RecordCatalog::new(root);
        let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 7)
            .unwrap()
            .and_hms_opt(13, 40, 0)
            .unwrap();
        let plan = records::plan_create_with_identity(
            records::RecordCreateRequest {
                config: &synthetic,
                record_type: "restaurant",
                title: "Ani Ramen House",
                explicit_stem: None,
                fields: &[],
                notes: &[],
                now,
                timezone: None,
                vault_root: root,
                reserved_paths: &[],
                agent: None,
            },
            &mut catalog,
            records::RecordRenderIdentity::Album,
        )
        .expect("album plan");
        let markdown = plan.markdown.expect("complete plan renders");
        assert!(markdown.contains("parent: \"[[eat]]\""));
        assert!(markdown.contains("type: \"[[record]]\""));
        assert!(!markdown.contains("[[restaurant]]"));
        // Parse and execution share the same resolution: re-resolving with
        // a caller-owned catalog agrees byte for byte.
        let mut catalog = RecordCatalog::new(root);
        let again = resolve_record_intents_with_catalog(
            &[(0, create_intent("eat", "Ani Ramen House"))],
            Some(&policy),
            &mut catalog,
        );
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].source, "album");
        assert_eq!(again[0].path, entries[0].path);
        assert_eq!(again[0].stem, entries[0].stem);
    }

    #[test]
    fn broken_album_never_falls_back_to_config() {
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        std::fs::write(
            root.join("body.md"),
            "---\ntype: [[area]]\n---\n# Body\n",
        )
        .expect("area note");
        std::fs::write(
            root.join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nrecord: {noun: restaurant, fields: []}\n---\n# Restaurants\n",
        )
        .expect("broken album");
        std::fs::write(
            root.join("drink.md"),
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Drinks\nrecord:\n  noun: drink\n  fields: {}\n---\n# Drinks\n",
        )
        .expect("healthy album");
        std::fs::create_dir_all(root.join("drink")).expect("record folder");
        let config_path = root.join("config.yml");
        std::fs::write(
            &config_path,
            "records:\n  restaurant:\n    dir: eat\n    label: Restaurant\n    fields: {}\n",
        )
        .expect("config");
        let policy =
            record_policy_for_draft(root, "Ramen @eat/\n\nCola @drink/");
        // The broken album owns its noun and folder: no config fallback.
        assert!(matches!(
            policy.route_decision("eat"),
            Some(PerRouteDecision::AlbumInvalid { .. })
        ));
        assert!(matches!(
            policy.route_decision("drink"),
            Some(PerRouteDecision::AlbumValid { .. })
        ));
        // The grammar already refused the broken route, so execution sees
        // no intent for it; the healthy album still plans.
        let entries = resolve_record_intents(
            &[
                (0, create_intent("eat", "Ramen")),
                (1, create_intent("drink", "Cola")),
            ],
            Some(&policy),
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].intent.dir, "drink");
        assert_eq!(entries[0].source, "album");
    }

    #[test]
    fn staged_create_then_update_shares_one_batch_overlay() {
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        album_vault(root);
        let policy = record_policy_for_draft(
            root,
            "Ramen Shop @eat/^ramen\n\n@eat/ramen",
        );
        let create = RecordNoteIntent {
            action:
                super::super::capture_language::record::RecordAction::Create,
            dir: "eat".to_owned(),
            title: "Ramen Shop".to_owned(),
            explicit_stem: Some("ramen".to_owned()),
            update_stem: None,
            fields: Vec::new(),
            notes: Vec::new(),
            clip: None,
            clip_range: None,
            parent_source: no_clip_source(),
            route_range: (0, 5),
            title_range: Some((6, 16)),
            stem_range: None,
        };
        let update = RecordNoteIntent {
            action:
                super::super::capture_language::record::RecordAction::Update,
            dir: "eat".to_owned(),
            title: String::new(),
            explicit_stem: None,
            update_stem: Some("ramen".to_owned()),
            fields: Vec::new(),
            notes: Vec::new(),
            clip: None,
            clip_range: None,
            parent_source: no_clip_source(),
            route_range: (0, 5),
            title_range: None,
            stem_range: Some((6, 11)),
        };
        let mut catalog = RecordCatalog::new(root);
        let entries = resolve_record_intents_with_catalog(
            &[(0, create), (1, update)],
            Some(&policy),
            &mut catalog,
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].source, "album");
        assert_eq!(
            entries[0].path.as_ref().expect("create path"),
            &PathBuf::from("eat/ramen.md")
        );
        // The later update resolves against the staged create, so one
        // draft can add a record and then amend it atomically.
        assert!(matches!(entries[1].action, RecordParseAction::Update));
        assert_eq!(entries[1].source, "album");
        assert_eq!(
            entries[1].path.as_ref().expect("update path"),
            &PathBuf::from("eat/ramen.md")
        );
        assert_eq!(entries[1].stem.as_deref(), Some("ramen"));
    }

    #[test]
    fn ordinary_drafts_do_no_album_or_folder_reads() {
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        album_vault(root);
        registry::reset_frontmatter_head_read_count();
        context::reset_presentation_head_read_count();
        let policy = record_policy_for_draft(root, "Buy milk");
        assert!(!policy.has_route_decisions());
        assert!(policy.route_decision("eat").is_none());
        let context = CaptureRecordContext::new(policy, root);
        assert!(!context.catalog_is_loaded("eat"));
        assert_eq!(registry::frontmatter_head_read_count(), 0);
        assert_eq!(context::presentation_head_read_count(), 0);

        registry::reset_frontmatter_head_read_count();
        context::reset_presentation_head_read_count();
        let rewrite_policy = record_policy_for_rewrite_draft(root, "Buy milk");
        assert!(!rewrite_policy.has_route_decisions());
        assert_eq!(registry::frontmatter_head_read_count(), 0);
        assert_eq!(context::presentation_head_read_count(), 0);
    }

    #[test]
    fn recipe_routes_never_open_record_heads() {
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        album_vault(root);
        registry::reset_frontmatter_head_read_count();
        for draft in [
            "Buy milk %sase: @eat/nagi @eat",
            "Buy milk\n```sase\n@eat/\n@eat\n```",
        ] {
            assert!(!record_policy_for_draft(root, draft).has_route_decisions());
            assert!(!record_policy_for_rewrite_draft(root, draft)
                .has_route_decisions());
        }
        assert_eq!(registry::frontmatter_head_read_count(), 0);
    }

    #[test]
    fn rewrite_route_policy_reads_only_claim_heads_and_scales_by_candidates() {
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        album_vault(root);

        registry::reset_frontmatter_head_read_count();
        context::reset_presentation_head_read_count();
        let policy = record_policy_for_rewrite_draft(root, "Ramen @eat/");
        assert_eq!(registry::frontmatter_head_read_count(), 1);
        assert_eq!(context::presentation_head_read_count(), 0);
        assert!(matches!(
            policy.route_decision("eat"),
            Some(PerRouteDecision::AlbumValidForRewrite { .. })
        ));
        assert!(
            policy.usable_record_type_for_route("eat").is_none(),
            "completion callers cannot use a claim-only rewrite policy"
        );
        assert!(CaptureRecordContext::new(policy.clone(), root)
            .route_kind_for("eat")
            .is_none());
        assert!(
            resolve_record_intents(
                &[(0, create_intent("eat", "Ramen"))],
                Some(&policy),
            )
            .is_empty(),
            "claim-only policies cannot plan record writes"
        );

        let full = record_policy_for_draft(root, "Ramen @eat/");
        assert!(matches!(
            full.route_decision("eat"),
            Some(PerRouteDecision::AlbumValid { .. })
        ));
        assert!(context::presentation_head_read_count() > 0);

        add_drink_album(root);
        for index in 0..128 {
            std::fs::write(
                root.join(format!("unrelated-{index}.md")),
                "---\ntype: [[prose]]\n---\nUnrelated body\n",
            )
            .expect("unrelated note");
        }
        let raw = "Ramen @eat/nagi\n- note ,\n\nTea @drink/oolong\n- note +";
        registry::reset_frontmatter_head_read_count();
        context::reset_presentation_head_read_count();
        let policy = record_policy_for_rewrite_draft(root, raw);
        assert_eq!(registry::frontmatter_head_read_count(), 2,
            "the read count follows the two route candidates, not unrelated vault size");
        assert_eq!(context::presentation_head_read_count(), 0);
        for route in ["eat", "drink"] {
            assert!(
                matches!(
                    policy.route_decision(route),
                    Some(PerRouteDecision::AlbumValidForRewrite { .. })
                ),
                "{route} remains a claim in a multi-route draft"
            );
        }

        let policies = RewritePolicies {
            notebook: None,
            record: Some(&policy),
            task_tags: None,
        };
        let comma_cursor = raw.find(',').expect("comma") + 1;
        let comma = rewrite_draft_with(raw, Some(comma_cursor), policies);
        assert_eq!(comma.rule, Some(RewriteRule::ExpandSigilAlias));
        assert_eq!(comma.text, raw.replacen("note ,", "note +", 1));
        assert_eq!(
            comma.alias.as_ref().map(|stamp| stamp.id.code()),
            Some("record_ref")
        );

        let plus_cursor = raw.rfind('+').expect("plus") + 1;
        let tip = sigil_alias_tip_with(raw, plus_cursor, policies)
            .expect("the later drink item owns the plus tip at its cursor");
        assert_eq!(tip.id.code(), "record_ref");
    }

    #[test]
    fn legacy_config_never_resurrects_a_record_route() {
        for broken in [false, true] {
            for with_legacy_folder in [false, true] {
                let temp = tempfile::tempdir().expect("temporary vault");
                let root = temp.path();
                std::fs::write(
                    root.join("body.md"),
                    "---\ntype: [[area]]\n---\n# Body\n",
                )
                .expect("area note");
                let album_frontmatter = if broken {
                    "---\ntype: [[album]]\nparent: \"[[body]]\"\nrecord: {noun: restaurant, fields: []}\n---\n"
                } else {
                    "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Places\nrecord:\n  noun: restaurant\n  label: Restaurant\n  fields: {}\n---\n"
                };
                std::fs::write(
                    root.join("eat.md"),
                    format!("{album_frontmatter}# Eat\n"),
                )
                .expect("claiming album");
                if with_legacy_folder {
                    std::fs::create_dir_all(root.join("old_eat"))
                        .expect("legacy folder");
                }
                let config_path = root.join("config.yml");
                std::fs::write(
                    &config_path,
                    "records:\n  restaurant:\n    dir: old_eat\n    label: Restaurant\n    fields: {}\n",
                )
                .expect("legacy config fixture");
                let policy = record_policy_for_draft(root, "Place @old_eat/");
                // The old config key never supplies a route, regardless of
                // whether an album claims the related noun.
                assert!(
                    policy.route_decision("old_eat").is_none()
                        || matches!(
                            policy.route_decision("old_eat"),
                            Some(PerRouteDecision::Unclaimed { .. })
                        ),
                    "legacy route stays unclaimed (broken={broken}, folder={with_legacy_folder}): {:?}",
                    policy.route_decision("old_eat"),
                );
                assert!(
                    CaptureRecordContext::new(policy, root)
                        .route_kind_for("old_eat")
                        .is_none(),
                    "no fallback schema for suppressed kind (broken={broken})",
                );
            }
        }
        // Ordinary unknown routes keep their literal meaning (unclaimed,
        // never a fallback schema).
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        album_vault(root);
        let policy = record_policy_for_draft(root, "Buy milk @nowhere/");
        assert!(matches!(
            policy.route_decision("nowhere"),
            Some(PerRouteDecision::Unclaimed { .. }) | None
        ));
        assert!(CaptureRecordContext::new(policy, root)
            .route_kind_for("nowhere")
            .is_none());
    }

    #[test]
    fn bad_byte_album_head_is_explicit_discovery_incomplete() {
        // Deterministic bad-byte fixture (works as root, unlike
        // permission-only tests): invalid UTF-8 in the album head makes
        // route-local resolution return an I/O error, which the policy keeps
        // as explicit `DiscoveryIncomplete` instead of unclaimed fallback.
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        std::fs::write(
            root.join("body.md"),
            "---\ntype: [[area]]\n---\n# Body\n",
        )
        .expect("area note");
        std::fs::write(
            root.join("eat.md"),
            b"---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: \xff\xfe places\nrecord:\n  noun: restaurant\n  fields: {}\n---\n# Eat\n",
        )
        .expect("bad-byte album");
        std::fs::create_dir_all(root.join("eat")).expect("record folder");
        let policy = record_policy_for_draft(root, "Ramen @eat/");
        assert!(
            matches!(
                policy.route_decision("eat"),
                Some(PerRouteDecision::DiscoveryIncomplete { .. })
            ),
            "bad-byte head is incomplete, not unclaimed: {:?}",
            policy.route_decision("eat")
        );
        // No fallback schema and no planned intent for the incomplete route.
        assert!(CaptureRecordContext::new(policy, root)
            .route_kind_for("eat")
            .is_none());
        let entries = resolve_record_intents(
            &[(0, create_intent("eat", "Ramen"))],
            Some(&record_policy_for_draft(root, "Ramen @eat/")),
        );
        assert!(entries.is_empty(), "incomplete route plans nothing");
    }

    #[test]
    fn healthy_album_stays_usable_despite_unrelated_bad_file() {
        // A healthy directly resolved album remains usable even when an
        // unrelated file has bad bytes, as long as the bounded route does
        // not need global discovery.
        let temp = tempfile::tempdir().expect("temporary vault");
        let root = temp.path();
        album_vault(root);
        std::fs::create_dir_all(root.join("eat")).expect("record folder");
        std::fs::write(root.join("unrelated.md"), b"\xff\xfe bad\n")
            .expect("unrelated bad file");
        let policy = record_policy_for_draft(root, "Ramen @eat/");
        assert!(matches!(
            policy.route_decision("eat"),
            Some(PerRouteDecision::AlbumValid { .. })
        ));
        let entries = resolve_record_intents(
            &[(0, create_intent("eat", "Ramen"))],
            Some(&policy),
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source, "album");
    }

    #[test]
    fn create_to_update_rewrite_is_item_scoped_for_both_route_positions() {
        let cases = [
            (
                "@eat/^ninja_sushi Ninja Sushi\n- keep Café\n\nSibling",
                "@eat/^ninja_sushi",
                "Ninja Sushi",
                "ninja_sushi",
                "@eat/ninja_sushi\n- keep Café\n\nSibling",
            ),
            (
                "Café Nagi @eat/^nagi-shop\n- keep this bullet\n\nNext item",
                "@eat/^nagi-shop",
                "Café Nagi",
                "nagi-shop",
                "@eat/nagi-shop\n- keep this bullet\n\nNext item",
            ),
        ];
        for (input, route, title, target_stem, expected) in cases {
            let route_start = input.find(route).expect("route");
            let title_start = input.find(title).expect("title");
            let intent = RecordNoteIntent {
                action:
                    super::super::capture_language::record::RecordAction::Create,
                dir: "eat".to_owned(),
                title: title.to_owned(),
                explicit_stem: Some("new-stem".to_owned()),
                update_stem: None,
                fields: Vec::new(),
                notes: Vec::new(),
                clip: None,
                clip_range: None,
                parent_source: no_clip_source(),
                route_range: (route_start, route_start + route.len()),
                title_range: Some((title_start, title_start + title.len())),
                stem_range: None,
            };
            let rewrite =
                create_to_update_rewrite(input, &intent, "eat", target_stem)
                    .expect("target rewrite");
            assert_eq!(rewrite.label, "Add to it");
            let result = format!(
                "{}{}{}",
                &input[..rewrite.start],
                rewrite.replacement,
                &input[rewrite.end..]
            );
            assert_eq!(result, expected);
        }
    }
}
