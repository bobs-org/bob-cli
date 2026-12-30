//! Record-note planning: engine create and update plans staged through
//! the capture batch overlay.

use std::collections::{HashMap, HashSet};

use super::*;
use crate::native::agent_signature::AgentSignature;
use crate::native::albums::{
    parse_album_declaration,
    prose_binding::{is_bound_on_disk, HOST_FIELD, ROLE_FIELD, STATUS_FIELD},
    write as album_write, AlbumDeclaration,
};
use crate::native::capture_language::record::RecordNoteIntent;
use crate::native::capture_language::record_ref::RecordRefLink;
use crate::native::capture_record::{
    collision_message, field_inputs_from_intent,
    record_note_inputs_with_sections, record_value_json, resolve_intent_refs,
    CaptureRecordContext,
};
use crate::native::records::prose_gate::{
    plan_record_update, refusal_extra, ProseGate,
};
use crate::native::records::{
    self, FieldKind, PlanUpdateRequest, RecordCatalog, RecordCreatePlan,
    RecordCreateRequest, RecordDiagnostic, RecordPlanErrorCode,
    RecordPropertySource, RecordType, RecordUpdatePlan, ResolvedUpdateTarget,
};
use serde_json::{json, Map};

pub(super) fn plan_record_note_item(
    request: &CaptureRequest,
    parsed_item: ParsedCaptureItem,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut plan::ClipSnapshot,
    record_context: &mut CaptureRecordContext,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<PlannedCaptureItem, CaptureError> {
    let intent = match parsed_item.parsed.kind.clone() {
        CaptureKind::RecordNote { intent }
        | CaptureKind::RecordUpdate { intent } => intent,
        _ => {
            return Err(CaptureError::io(
                "record-note capture invariant failed: wrong capture kind",
            ));
        }
    };
    let (clip_sites, clip_rows) = plan_record_clip_sites(
        request,
        &intent,
        now,
        clip_reservations,
        clip_snapshot,
        warnings,
    )?;
    match parsed_item.parsed.kind.clone() {
        CaptureKind::RecordNote { intent } => plan_record_create_item(
            request,
            intent,
            clip_sites,
            clip_rows,
            now,
            today,
            planner,
            record_context,
            warnings,
        ),
        CaptureKind::RecordUpdate { intent } => plan_record_update_item(
            request,
            intent,
            clip_sites,
            clip_rows,
            now,
            today,
            planner,
            record_context,
            warnings,
        ),
        _ => Err(CaptureError::io(
            "record-note capture invariant failed: wrong capture kind",
        )),
    }
}

fn plan_record_create_item(
    request: &CaptureRequest,
    intent: RecordNoteIntent,
    clip_sites: Vec<PlannedClipSite>,
    clip_rows: HashMap<usize, Vec<String>>,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    record_context: &mut CaptureRecordContext,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<PlannedCaptureItem, CaptureError> {
    let Some((record_type, source, album)) =
        record_context.route_kind_for(&intent.dir)
    else {
        return Err(CaptureError::usage(format!(
            "`{}/` is not an album record folder",
            intent.dir
        )));
    };
    for finding in record_context.route_warnings_for(&intent.dir) {
        warnings.push(CaptureWarning::Text(format!(
            "{}: {}",
            finding.code, finding.message
        )));
    }
    let render_identity = records::RecordRenderIdentity::Album;
    let agent = batch_agent(record_context, warnings);
    // The records planner consumes a single-type schema view supplied by the
    // album route.
    let synthetic;
    synthetic = records::RecordsConfig {
        types: vec![record_type.clone()],
    };
    let config = &synthetic;
    let catalog = record_context.catalog_mut();
    let field_inputs = field_inputs_from_intent(&intent);
    let current_stem = intent
        .explicit_stem
        .clone()
        .or_else(|| crate::native::records::stem::record_stem(&intent.title));
    let (notes, links) = expanded_notes_or_refuse(
        &intent,
        catalog,
        &clip_rows,
        current_stem.as_deref(),
        None,
    )?;
    let reserved_paths = reserved_paths(planner, &request.bob_dir);
    let timezone = crate::native::day_timezone().ok().flatten();
    let plan = match records::plan_create_with_identity(
        RecordCreateRequest {
            config,
            record_type: &record_type.id,
            title: &intent.title,
            explicit_stem: intent.explicit_stem.as_deref(),
            fields: &field_inputs,
            notes: &notes,
            now,
            timezone,
            vault_root: &request.bob_dir,
            reserved_paths: &reserved_paths,
            agent: agent.as_ref(),
        },
        catalog,
        render_identity,
    ) {
        Ok(plan) => plan,
        Err(error) => {
            let message = match error.code {
                RecordPlanErrorCode::PathCollision => {
                    collision_message(&error, &intent, &record_type)
                }
                _ => error.message.clone(),
            };
            return Err(CaptureError::usage_code(
                message,
                error.code.diagnostic_code(),
            ));
        }
    };

    let Some(markdown) = plan.markdown.clone() else {
        return Err(incomplete_error(&intent, &record_type, &plan, catalog));
    };
    let target = request.bob_dir.join(&plan.path);
    planner.stage(&target, markdown.clone())?;
    note_signed_notes(record_context, &record_type, &notes, agent.as_ref());
    if source == "album" {
        record_context.record_created_record(&record_type.dir, &plan.path);
        stage_album_index(request, planner, record_context, &record_type)?;
        // Filled defaults count too, so read the planned values.
        let keys = plan
            .properties
            .iter()
            .filter(|property| property.value.is_some())
            .map(|property| property.key.as_str());
        note_prose_album(request, planner, record_context, &record_type, keys)?;
    }
    let relative = plan.path.display().to_string().replace('\\', "/");
    let properties = plan
        .properties
        .iter()
        .map(note_file_property)
        .collect::<Vec<_>>();
    let note_count = ordinary_note_count(&intent);
    let body = plan.body.clone().unwrap_or_default();
    let album_json = album.as_ref().map(|album| {
        crate::native::capture::output::RecordAlbumJson {
            stem: album.stem.clone(),
            title: album.title.clone(),
            owner: album.owner.clone(),
            breadcrumb: album.breadcrumb.clone(),
        }
    });
    let source_json = (source == "album").then_some(source);
    let note_file = NoteFileJson {
        path: relative.clone(),
        action: "create",
        record_type: plan.record_type.clone(),
        source: source_json,
        album: album_json.clone(),
        properties: properties.clone(),
        body,
        markdown: markdown.clone(),
        lines: Vec::new(),
        links: links.clone(),
        links_copy:
            crate::native::capture_language::record_ref::links_success_copy(
                &links,
            ),
    };
    let summary = RecordNoteSummary {
        action: "create",
        emoji: record_type.emoji.clone(),
        label: record_type.label.clone(),
        path: relative.clone(),
        notes: note_count,
        properties,
        source: source_json,
        album: album_json,
        markdown,
        note_file,
        links_copy:
            crate::native::capture_language::record_ref::links_success_copy(
                &links,
            ),
        links,
    };
    let mut result = record_item_result(
        request,
        &intent,
        &plan.title,
        &target,
        &relative,
        summary,
        today,
        "record_note",
        Placement::Created,
    );
    let (clip, clips) = clip_site_outputs(&clip_sites);
    result.clip = clip;
    result.clips = clips;
    Ok(PlannedCaptureItem {
        result,
        clip_plans: into_clip_plans(clip_sites),
        pomodoro_refs: Vec::new(),
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

/// The batch's record-note signer. The first record item resolves it —
/// one agent-config read per capture request, never on drafts without
/// record items — and reports `agent_*` warnings once.
pub(super) fn batch_agent(
    record_context: &mut CaptureRecordContext,
    warnings: &mut Vec<CaptureWarning>,
) -> Option<AgentSignature> {
    let (agent, agent_warnings) = record_context.resolve_agent();
    warnings.extend(agent_warnings.into_iter().map(|warning| {
        CaptureWarning::Structured(StructuredCaptureWarning {
            code: warning.code,
            label: None,
            count: None,
            message: warning.message,
        })
    }));
    agent
}

/// Record that this staged item signed a bullet, so the batch reports its
/// signer. Mirrors the renderer: dated albums sign ordinary first-level
/// notes that are not already canonical.
fn note_signed_notes(
    record_context: &mut CaptureRecordContext,
    record_type: &RecordType,
    notes: &[records::RecordNoteInput],
    agent: Option<&AgentSignature>,
) {
    if let Some(agent) = agent
        && record_type.dated_notes
        && records::notes_take_signature(notes)
    {
        record_context.note_signed(agent);
    }
}

/// Plan the final radius once per album after every capture item has
/// contributed its postimage. All edits join the batch planner, so the new
/// records and their changed neighbours commit or roll back together.
pub(super) fn stage_record_walks(
    request: &CaptureRequest,
    planner: &mut CaptureBatchPlanner,
    record_context: &mut CaptureRecordContext,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<Vec<super::output::WalkFileJson>, CaptureError> {
    let mut created_by_album: Vec<_> =
        record_context.take_created_records().into_iter().collect();
    created_by_album.sort_by(|left, right| left.0.cmp(&right.0));
    let mut walk_files = Vec::new();

    for (directory, created) in created_by_album {
        let Some((record_type, source, _)) =
            record_context.route_kind_for(&directory)
        else {
            continue;
        };
        if source != "album" {
            continue;
        }

        let album_relative = PathBuf::from(format!("{directory}.md"));
        let album_path = request.bob_dir.join(&album_relative);
        let Some((album_before, _)) = planner.loaded_texts(&album_path) else {
            return Err(stale_album_error(
                &album_relative,
                "was not guarded while planning its record walk",
            ));
        };
        let declaration =
            parse_album_declaration(&album_relative, &album_before)
                .filter(|declaration| {
                    declaration.record_type.as_ref() == Some(&record_type)
                })
                .ok_or_else(|| {
                    stale_album_error(
                        &album_relative,
                        "changed after its record walk was planned",
                    )
                })?;

        let folder = record_context.catalog_mut().folder(&directory).clone();
        if !album_write::folder_complete(&folder) {
            continue;
        }
        let overlays = record_overlays(planner, &request.bob_dir);
        let mut text_by_path = std::collections::HashMap::new();
        let mut text_unavailable = false;
        for member in folder.notes() {
            let relative =
                member.relative_path.to_string_lossy().replace('\\', "/");
            let absolute = request.bob_dir.join(&member.relative_path);
            let contents = match planner.current_contents(&absolute) {
                Ok(Some(contents)) => contents,
                Ok(None) | Err(_) => {
                    text_unavailable = true;
                    break;
                }
            };
            text_by_path.insert(relative, contents);
        }
        if text_unavailable {
            continue;
        }
        let areas = record_context.album_areas(&declaration);
        let walk = album_write::plan_album_walk_radius(
            &declaration,
            &folder,
            &overlays,
            created.clone(),
            |relative| text_by_path.get(relative).cloned(),
            areas.as_ref().map(|lookup| lookup.as_context()),
        );

        for damaged in &walk.warnings {
            warnings.push(CaptureWarning::Structured(
                super::output::StructuredCaptureWarning {
                    code: "record_walk_damaged",
                    label: Some(damaged.path.clone()),
                    count: None,
                    message: format!(
                        "{}: left damaged record walk line untouched ({})",
                        damaged.path,
                        damaged.reason.as_str(),
                    ),
                },
            ));
        }

        for edit in walk.edits {
            let relative = edit.path.to_string_lossy().replace('\\', "/");
            let absolute = request.bob_dir.join(&edit.path);
            planner.stage(&absolute, edit.after)?;
            if created.contains(&relative) {
                continue;
            }
            if let Some((before, after)) = planner.loaded_texts(&absolute)
                && before != after
            {
                walk_files.push(super::output::WalkFileJson {
                    path: relative,
                    before,
                    after,
                });
            }
        }
    }
    walk_files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(walk_files)
}

/// Update record previews with the final Bob-owned walk line. Each item keeps
/// its own property/body postimage when a later item updates that record.
pub(super) fn refresh_record_markdown(
    items: &mut [PlannedCaptureItem],
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
) {
    for item in items {
        let Some(record) = item.result.record_note.as_mut() else {
            continue;
        };
        let path = bob_dir.join(&record.path);
        let Some(contents) = planner.peek_text(&path) else {
            continue;
        };
        let Some(line) = walk_line_in_body(&contents) else {
            continue;
        };
        let Some(album_stem) =
            record.album.as_ref().map(|album| album.stem.as_str())
        else {
            continue;
        };
        // The item Markdown is its own postimage; only the Bob-owned walk
        // line comes from the batch's final staged bytes. This also inserts
        // the line into new records, whose engine-rendered Markdown has none.
        let had_walk_line = walk_line_in_body(&record.markdown).is_some();
        let Some(markdown) = crate::native::albums::walk::plan_line_edit(
            &record.markdown,
            album_stem,
            &line,
        ) else {
            continue;
        };
        record.markdown = markdown.clone();
        record.note_file.markdown = markdown;
        if !had_walk_line {
            record.note_file.lines.push(BlockLineJson::new(
                line,
                0,
                BlockLineChange::Added,
                None,
            ));
        }
    }
}

fn walk_line_in_body(markdown: &str) -> Option<String> {
    let (_, body) = crate::native::highlights_ref::split_frontmatter(markdown)?;
    body.lines()
        .find(|line| line.contains("|↑ ") && line.starts_with("[["))
        .map(str::to_owned)
}

fn plan_record_update_item(
    request: &CaptureRequest,
    intent: RecordNoteIntent,
    clip_sites: Vec<PlannedClipSite>,
    clip_rows: HashMap<usize, Vec<String>>,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    record_context: &mut CaptureRecordContext,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<PlannedCaptureItem, CaptureError> {
    let Some((record_type, source, album)) =
        record_context.route_kind_for(&intent.dir)
    else {
        return Err(CaptureError::usage(format!(
            "`{}/` is not an album record folder",
            intent.dir
        )));
    };
    for finding in record_context.route_warnings_for(&intent.dir) {
        warnings.push(CaptureWarning::Text(format!(
            "{}: {}",
            finding.code, finding.message
        )));
    }
    let agent = batch_agent(record_context, warnings);
    let synthetic = records::RecordsConfig {
        types: vec![record_type.clone()],
    };
    let config = &synthetic;
    let catalog = record_context.catalog_mut();
    let stem = intent.update_stem.as_deref().unwrap_or_default();
    let (target, original) = match staged_update_snapshot(
        planner,
        &request.bob_dir,
        &record_type,
        stem,
    ) {
        Some(snapshot) => snapshot,
        None => {
            let target = match records::resolve_update_target(
                config,
                catalog,
                &record_type.id,
                stem,
            ) {
                Ok(target) => target,
                Err(error) => {
                    return Err(CaptureError::usage_code(
                        error.message,
                        error.code.diagnostic_code(),
                    ));
                }
            };
            let absolute = request.bob_dir.join(&target.path);
            let original = planner.read_existing(&absolute)?;
            (target, original)
        }
    };
    let field_inputs = field_inputs_from_intent(&intent);
    let (notes, links) = expanded_notes_or_refuse(
        &intent,
        catalog,
        &clip_rows,
        intent.update_stem.as_deref(),
        Some(&original),
    )?;
    let update = PlanUpdateRequest {
        target: &target,
        original: &original,
        fields: &field_inputs,
        notes: &notes,
        now,
        agent: agent.as_ref(),
    };
    let keys = field_inputs.iter().map(|input| input.key.as_str());
    let planned = if source == "album"
        && note_prose_album(
            request,
            planner,
            record_context,
            &record_type,
            keys,
        )? {
        plan_beat_update(request, planner, record_context, &update)?
    } else {
        records::plan_update_with_vault(
            update,
            Some(request.bob_dir.as_path().into()),
        )
    };
    let catalog = record_context.catalog_mut();
    let plan = match planned {
        Ok(plan) => plan,
        Err(error) => {
            return Err(CaptureError::usage_code(
                error.to_string(),
                "record_invalid_value",
            ));
        }
    };
    let Some(markdown) = plan.markdown.clone() else {
        return Err(incomplete_update_error(
            &intent,
            &record_type,
            &plan,
            catalog,
        ));
    };
    for warning in &plan.warnings {
        warnings.push(CaptureWarning::Text(existing_record_warning(warning)));
    }
    let absolute = request.bob_dir.join(&plan.path);
    if markdown != original {
        planner.stage(&absolute, markdown.clone())?;
    } else {
        let _ = planner.ensure_loaded(&absolute)?;
    }
    note_signed_notes(record_context, &record_type, &notes, agent.as_ref());
    if source == "album" {
        stage_album_index(request, planner, record_context, &record_type)?;
    }
    let relative = plan.path.display().to_string().replace('\\', "/");
    let properties = plan
        .properties
        .iter()
        .map(update_note_file_property)
        .collect::<Vec<_>>();
    let note_count =
        ordinary_note_count(&intent) + usize::from(!intent.title.is_empty());
    let body = plan.body.clone().unwrap_or_default();
    let settings = note_tasks::read_settings(&request.bob_dir);
    let lines = record_update_lines(&original, &markdown, &settings);
    let album_json = album.as_ref().map(|album| {
        crate::native::capture::output::RecordAlbumJson {
            stem: album.stem.clone(),
            title: album.title.clone(),
            owner: album.owner.clone(),
            breadcrumb: album.breadcrumb.clone(),
        }
    });
    let source_json = (source == "album").then_some(source);
    let note_file = NoteFileJson {
        path: relative.clone(),
        action: "update",
        record_type: plan.record_type.clone(),
        source: source_json,
        album: album_json.clone(),
        properties: properties.clone(),
        body,
        markdown: markdown.clone(),
        lines,
        links: links.clone(),
        links_copy:
            crate::native::capture_language::record_ref::links_success_copy(
                &links,
            ),
    };
    let summary = RecordNoteSummary {
        action: "update",
        emoji: record_type.emoji.clone(),
        label: record_type.label.clone(),
        path: relative.clone(),
        notes: note_count,
        properties,
        source: source_json,
        album: album_json,
        markdown,
        note_file,
        links_copy:
            crate::native::capture_language::record_ref::links_success_copy(
                &links,
            ),
        links,
    };
    let mut result = record_item_result(
        request,
        &intent,
        &plan.title,
        &absolute,
        &relative,
        summary,
        today,
        "record_update",
        Placement::Updated,
    );
    let (clip, clips) = clip_site_outputs(&clip_sites);
    result.clip = clip;
    result.clips = clips;
    Ok(PlannedCaptureItem {
        result,
        clip_plans: into_clip_plans(clip_sites),
        pomodoro_refs: Vec::new(),
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

fn expanded_notes_or_refuse(
    intent: &RecordNoteIntent,
    catalog: &mut RecordCatalog,
    clip_rows: &HashMap<usize, Vec<String>>,
    current_stem: Option<&str>,
    existing_markdown: Option<&str>,
) -> Result<(Vec<records::RecordNoteInput>, Vec<RecordRefLink>), CaptureError> {
    let (hits, links, issue) =
        resolve_intent_refs(intent, catalog, current_stem);
    if let Some(issue) = issue {
        return Err(CaptureError::usage_code(issue.message, issue.code));
    }
    let notes = record_note_inputs_with_sections(
        intent,
        &hits,
        clip_rows,
        existing_markdown,
    )
    .map_err(|issue| CaptureError::usage_code(issue.message, issue.code))?;
    Ok((notes, links))
}

#[derive(Clone)]
struct RecordClipSpec {
    owner: ClipSiteOwner,
    request: ClipRequest,
    source: capture_language::ClipSourceIdentity,
    anchor: capture_language::ClipAnchor,
    target: String,
    indent: String,
}

fn plan_record_clip_sites(
    request: &CaptureRequest,
    intent: &RecordNoteIntent,
    now: chrono::NaiveDateTime,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut plan::ClipSnapshot,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<(Vec<PlannedClipSite>, HashMap<usize, Vec<String>>), CaptureError> {
    let specs = record_clip_specs(intent, request.forced_clip.as_ref());
    let mut planned = Vec::with_capacity(specs.len());
    let mut clip_rows = HashMap::new();
    for spec in specs {
        let clip_plan = plan_one_clip(
            &spec.request,
            &spec.indent,
            capture_clip::ClipRowStyle::NewAnchor,
            clip_snapshot,
            clip_reservations,
            &request.bob_dir,
            now,
            request.no_clip,
            request.dry_run,
            warnings,
        )?;
        clip_rows.insert(
            spec.source.ordinal,
            record_clip_row_texts(&clip_plan.output.lines),
        );
        planned.push(PlannedClipSite {
            site: EffectiveClipSite {
                owner: spec.owner,
                request: spec.request,
                row_units: 0,
            },
            plan: clip_plan,
            source: spec.source,
            anchor: spec.anchor,
            target: spec.target,
        });
    }
    Ok((planned, clip_rows))
}

fn record_clip_specs(
    intent: &RecordNoteIntent,
    forced_clip: Option<&ClipRequest>,
) -> Vec<RecordClipSpec> {
    let mut specs = Vec::new();
    let has_explicit_clip = intent.clip.is_some()
        || intent.notes.iter().any(|group| {
            group.section_clip.is_some()
                || group.lines.iter().any(record_line_has_clip)
        });
    if let Some(clip) = intent.clip.clone().or_else(|| {
        (!has_explicit_clip).then(|| forced_clip.cloned()).flatten()
    }) {
        specs.push(RecordClipSpec {
            owner: ClipSiteOwner::Parent,
            request: clip,
            source: intent.parent_source.clone(),
            anchor: capture_language::ClipAnchor {
                line: intent.parent_source.line,
                kind: capture_language::ClipAnchorKind::Note,
                text: intent.title.clone(),
            },
            target: "record Notes".to_string(),
            indent: String::new(),
        });
    }
    for group in &intent.notes {
        if let (Some(section), Some(request), Some(source)) = (
            group.section.as_deref(),
            group.section_clip.clone(),
            group.section_source.as_ref(),
        ) {
            specs.push(RecordClipSpec {
                owner: ClipSiteOwner::Child {
                    ordinal: source.ordinal,
                },
                request,
                source: source.clone(),
                anchor: capture_language::ClipAnchor {
                    line: source.line,
                    kind: capture_language::ClipAnchorKind::Drawer,
                    text: section.to_string(),
                },
                target: format!("under the {section} section"),
                indent: String::new(),
            });
        }
        for line in &group.lines {
            push_record_line_clip_specs(
                &mut specs,
                line,
                1,
                group.section.as_deref(),
            );
            if group.section.is_some() {
                for child in &line.children {
                    push_record_line_clip_specs(
                        &mut specs,
                        child,
                        1,
                        group.section.as_deref(),
                    );
                }
            } else {
                for child in &line.children {
                    push_record_line_clip_specs(&mut specs, child, 2, None);
                }
            }
        }
    }
    specs.sort_by_key(|spec| spec.source.ordinal);
    specs
}

fn record_line_has_clip(
    line: &crate::native::capture_language::record::RecordNoteLine,
) -> bool {
    line.clip.is_some() || line.children.iter().any(record_line_has_clip)
}

fn push_record_line_clip_specs(
    specs: &mut Vec<RecordClipSpec>,
    line: &crate::native::capture_language::record::RecordNoteLine,
    output_depth: usize,
    section: Option<&str>,
) {
    let Some(request) = line.clip.clone() else {
        return;
    };
    let row_depth = if line.slot {
        output_depth.saturating_sub(1)
    } else {
        output_depth
    };
    let prefix = "  ".repeat(row_depth);
    let anchor_kind = if line.slot {
        capture_language::ClipAnchorKind::Slot
    } else {
        capture_language::ClipAnchorKind::Note
    };
    let target = match section {
        Some(section) => format!("under {} in {section}", line.text),
        None if line.text.is_empty() => "record Notes".to_string(),
        None => format!("under {}", line.text),
    };
    specs.push(RecordClipSpec {
        owner: ClipSiteOwner::Child {
            ordinal: line.source.ordinal,
        },
        request,
        source: line.source.clone(),
        anchor: capture_language::ClipAnchor {
            line: line.source.line,
            kind: anchor_kind,
            text: line.text.clone(),
        },
        target,
        indent: prefix,
    });
}

fn record_clip_row_texts(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            line.trim_start()
                .strip_prefix("- ")
                .unwrap_or(line.trim_start())
                .to_string()
        })
        .collect()
}

fn staged_update_snapshot(
    planner: &CaptureBatchPlanner,
    vault: &Path,
    record_type: &RecordType,
    stem: &str,
) -> Option<(ResolvedUpdateTarget, String)> {
    let folded = stem.to_lowercase();
    let mut matches = Vec::new();
    for (path, contents) in planner.staged_snapshot() {
        let Some(contents) = contents else {
            continue;
        };
        let Ok(relative) = path.strip_prefix(vault) else {
            continue;
        };
        let Some(parent) = relative.parent() else {
            continue;
        };
        if parent != Path::new(&record_type.dir) {
            continue;
        }
        if relative.extension().and_then(|ext| ext.to_str()) != Some("md") {
            continue;
        }
        let Some(file_stem) =
            relative.file_stem().and_then(|name| name.to_str())
        else {
            continue;
        };
        if file_stem.to_lowercase() != folded {
            continue;
        }
        matches.push((relative.to_path_buf(), file_stem.to_owned(), contents));
    }
    let (path, stem, markdown) = match matches.len() {
        1 => matches.pop()?,
        _ => return None,
    };
    Some((
        ResolvedUpdateTarget {
            record_type: record_type.clone(),
            path,
            stem,
            title: String::new(),
        },
        markdown,
    ))
}

fn record_update_lines(
    original: &str,
    updated: &str,
    settings: &note_tasks::NoteTaskSettings,
) -> Vec<BlockLineJson> {
    let before: Vec<String> = original.lines().map(str::to_owned).collect();
    let after: Vec<String> = updated.lines().map(str::to_owned).collect();
    let before_refs: Vec<&str> = before.iter().map(String::as_str).collect();
    let after_refs: Vec<&str> = after.iter().map(String::as_str).collect();
    let before_depths = block_depths(&before_refs, 0, 0..before.len());
    let after_depths = block_depths(&after_refs, 0, 0..after.len());
    let mut lines =
        pair_lines(&before, &before_depths, &after, &after_depths, false);
    let original = NoteSnapshot::new(original, settings);
    let updated = NoteSnapshot::new(updated, settings);
    annotate_req_lines(
        &mut lines,
        Some(BlockSide {
            note: &original,
            start: 0,
        }),
        Some(BlockSide {
            note: &updated,
            start: 0,
        }),
    );
    lines
}

fn existing_record_warning(warning: &RecordDiagnostic) -> String {
    let field = warning
        .field
        .as_deref()
        .map(|field| format!(" `{field}`"))
        .unwrap_or_default();
    format!(
        "existing record{field}: {}; review it with `bob records check`",
        warning.message
    )
}

/// Render the album's records index from the current batch overlay and
/// stage the single final album edit. Repeated items re-render from the
/// same in-memory postimages, so `into_staged_files` emits one album file
/// change per affected album. Every record route belongs to an album, so the
/// record write and index stay in the same transaction.
fn stage_album_index(
    request: &CaptureRequest,
    planner: &mut CaptureBatchPlanner,
    record_context: &mut CaptureRecordContext,
    record_type: &RecordType,
) -> Result<(), CaptureError> {
    let dir = record_type.dir.as_str();
    let album_relative = PathBuf::from(format!("{dir}.md"));
    let album_absolute = request.bob_dir.join(&album_relative);
    // Load through the planner so this exact preimage guards the commit
    // and survives repeated batch stages unchanged.
    let before = match planner.current_contents(&album_absolute)? {
        Some(contents) => contents,
        None => {
            return Err(stale_album_error(
                &album_relative,
                "was deleted on disk after planning",
            ));
        }
    };
    let declaration = match parse_album_declaration(&album_relative, &before) {
        Some(declaration) => declaration,
        None => {
            return Err(stale_album_error(
                &album_relative,
                "is no longer a readable album declaration",
            ));
        }
    };
    // Bind the schema to this same preimage: a declaration change after
    // route resolution refuses instead of rendering with a stale schema.
    if declaration.record_type.as_ref() != Some(record_type) {
        return Err(stale_album_error(
            &album_relative,
            "changed on disk after planning",
        ));
    }
    let overlays = record_overlays(planner, &request.bob_dir);
    let areas = record_context.album_areas(&declaration);
    let catalog = record_context.catalog_mut();
    let folder = catalog.folder(dir);
    let planned = album_write::plan_album_write(
        &declaration,
        &before,
        folder,
        &overlays,
        is_bound_on_disk(&request.bob_dir, &declaration),
        areas.as_ref().map(|lookup| lookup.as_context()),
    );
    if planned.state == crate::native::albums::index::IndexState::Damaged {
        let reason = planned
            .findings
            .first()
            .map(|finding| finding.message.clone())
            .unwrap_or_else(|| {
                format!(
                    "{}: records index is damaged; the records index was left unchanged",
                    album_relative.display()
                )
            });
        return Err(CaptureError::io(reason));
    }
    match planned.edit {
        Some(edit) => {
            debug_assert_eq!(edit.before, before);
            record_context.record_album_edit(
                crate::native::capture_record::AlbumIndexEdit {
                    relative: album_relative.clone(),
                    state: planned.state,
                    before: before.clone(),
                    after: edit.after.clone(),
                },
            );
            planner.stage(&album_absolute, edit.after)?;
        }
        None => planner.guard_merge_read(&album_absolute, None),
    }
    Ok(())
}

/// The album's declaration as this batch sees it, bound to the schema its
/// records were planned with.
fn staged_declaration(
    request: &CaptureRequest,
    planner: &mut CaptureBatchPlanner,
    record_type: &RecordType,
) -> Result<AlbumDeclaration, CaptureError> {
    let relative = PathBuf::from(format!("{}.md", record_type.dir));
    planner
        .current_contents(&request.bob_dir.join(&relative))?
        .and_then(|contents| parse_album_declaration(&relative, &contents))
        .filter(|declaration| {
            declaration.record_type.as_ref() == Some(record_type)
        })
        .ok_or_else(|| {
            stale_album_error(&relative, "changed on disk after planning")
        })
}

/// Note an item that sets a field the beat rules read, and say whether it
/// does. A schema with no roles or hosts has no beats, so every other album
/// stops there. The album note is part of this batch either way, so nothing
/// extra is read.
fn note_prose_album<'k>(
    request: &CaptureRequest,
    planner: &mut CaptureBatchPlanner,
    record_context: &mut CaptureRecordContext,
    record_type: &RecordType,
    mut keys: impl Iterator<Item = &'k str>,
) -> Result<bool, CaptureError> {
    if [ROLE_FIELD, HOST_FIELD]
        .iter()
        .any(|key| record_type.field(key).is_none())
    {
        return Ok(false);
    }
    let declaration = staged_declaration(request, planner, record_type)?;
    let Some(block) = declaration.prose.filter(|block| block.valid) else {
        return Ok(false);
    };
    let judged = keys.any(|key| {
        [STATUS_FIELD, ROLE_FIELD, HOST_FIELD, &block.section_field]
            .contains(&key)
    });
    if judged {
        record_context.note_prose_album(&record_type.dir);
    }
    Ok(judged)
}

/// Plan an update that may move a beat to new siblings, which clears its
/// stale `order`. A held binding plans like any other album.
fn plan_beat_update(
    request: &CaptureRequest,
    planner: &mut CaptureBatchPlanner,
    record_context: &mut CaptureRecordContext,
    update: &PlanUpdateRequest<'_>,
) -> Result<Result<RecordUpdatePlan, records::RecordUpdateError>, CaptureError>
{
    let record_type = &update.target.record_type;
    let declaration = staged_declaration(request, planner, record_type)?;
    let gate = ProseGate::open(&declaration, record_context.catalog_mut());
    let planned = plan_record_update(
        Some(&gate),
        update,
        Some(request.bob_dir.as_path().into()),
    );
    if planned.as_ref().is_ok_and(|plan| plan.left_siblings)
        && !record_context.prose_binding_ready(&record_type.dir)
    {
        return Ok(records::plan_update_with_vault(
            *update,
            Some(request.bob_dir.as_path().into()),
        ));
    }
    Ok(planned)
}

/// Refuse a batch that would strand a beat. Every item is staged by now, so
/// the rules see the final state, as they do for one `bob records` envelope.
pub(super) fn refuse_stranded_beats(
    request: &CaptureRequest,
    planner: &mut CaptureBatchPlanner,
    record_context: &mut CaptureRecordContext,
) -> Result<(), CaptureError> {
    for directory in record_context.prose_albums() {
        let Some((record_type, ..)) = record_context.route_kind_for(&directory)
        else {
            continue;
        };
        let declaration = staged_declaration(request, planner, &record_type)?;
        let gate = ProseGate::open(&declaration, record_context.catalog_mut());
        let overlays = record_overlays(planner, &request.bob_dir);
        if let Some(refusal) = gate.refusals(&overlays).first()
            && record_context.prose_binding_ready(&directory)
        {
            let mut error = CaptureError::usage_code(
                format!("{}; {}", refusal.message, refusal.hint),
                refusal.code,
            );
            error.extra = Some(refusal_extra(&gate, refusal));
            return Err(error);
        }
    }
    Ok(())
}

/// Staged record postimages keyed by vault-relative path for the album
/// overlay. The planner already holds every item staged so far, so a
/// create followed by an update renders the final fields exactly once.
fn record_overlays(
    planner: &CaptureBatchPlanner,
    vault: &Path,
) -> Vec<(PathBuf, String)> {
    planner
        .staged_snapshot()
        .into_iter()
        .filter_map(|(absolute, contents)| {
            let contents = contents?;
            let relative = absolute.strip_prefix(vault).ok()?.to_path_buf();
            Some((relative, contents))
        })
        .collect()
}

fn stale_album_error(relative: &Path, detail: &str) -> CaptureError {
    CaptureError::io(format!(
        "refusing to update records index in {}: album {detail}",
        relative.display(),
    ))
    .with_typed(CaptureFailureKind::NoteChanged)
}

fn reserved_paths(planner: &CaptureBatchPlanner, vault: &Path) -> Vec<PathBuf> {
    planner
        .staged_snapshot()
        .into_iter()
        .filter_map(|(path, contents)| {
            contents?;
            path.strip_prefix(vault)
                .ok()
                .map(|relative| relative.to_path_buf())
        })
        .collect()
}

fn ordinary_note_count(intent: &RecordNoteIntent) -> usize {
    intent
        .notes
        .iter()
        .filter(|group| group.section.is_none())
        .map(|group| group.lines.len())
        .sum()
}

fn note_file_property(
    property: &records::PlannedRecordProperty,
) -> NoteFilePropertyJson {
    NoteFilePropertyJson {
        key: property.key.clone(),
        label: property.label.clone(),
        value: property.value.as_ref().map(record_value_json),
        display: property.display.clone(),
        source: property.source.map(|source| match source {
            RecordPropertySource::Typed => "typed",
            RecordPropertySource::Default => "default",
            RecordPropertySource::Rule => "rule",
        }),
        before: None,
        before_display: None,
    }
}

fn update_note_file_property(
    property: &records::PlannedUpdateProperty,
) -> NoteFilePropertyJson {
    NoteFilePropertyJson {
        key: property.key.clone(),
        label: property.label.clone(),
        value: property.value.as_ref().map(record_value_json),
        display: property.display.clone(),
        source: property.source.map(|source| match source {
            RecordPropertySource::Rule => "rule",
            _ => "typed",
        }),
        before: property.current.as_ref().map(record_value_json),
        before_display: property.current_display.clone(),
    }
}

fn incomplete_error(
    intent: &RecordNoteIntent,
    record_type: &RecordType,
    plan: &RecordCreatePlan,
    catalog: &mut RecordCatalog,
) -> CaptureError {
    incomplete_plan_error(
        intent,
        record_type,
        &plan.title,
        &plan.missing,
        &plan.invalid,
        catalog,
    )
}

fn incomplete_update_error(
    intent: &RecordNoteIntent,
    record_type: &RecordType,
    plan: &RecordUpdatePlan,
    catalog: &mut RecordCatalog,
) -> CaptureError {
    incomplete_plan_error(
        intent,
        record_type,
        &plan.title,
        &plan.missing,
        &plan.invalid,
        catalog,
    )
}

fn incomplete_plan_error(
    intent: &RecordNoteIntent,
    record_type: &RecordType,
    title: &str,
    missing: &[String],
    invalid: &[RecordDiagnostic],
    catalog: &mut RecordCatalog,
) -> CaptureError {
    let draft = incomplete_draft(intent, record_type, title, missing, catalog);
    let label = record_type.label.as_str();
    let message = if !missing.is_empty() {
        format!(
            "a {label} note needs {} more required field{}",
            missing.len(),
            if missing.len() == 1 { "" } else { "s" },
        )
    } else {
        format!("the {label} note has invalid field values")
    };
    let mut extra = Map::new();
    extra.insert("draft".to_string(), json!(draft));
    extra.insert("missing".to_string(), json!(missing));
    extra.insert(
        "invalid".to_string(),
        json!(invalid.iter().map(invalid_json).collect::<Vec<_>>()),
    );
    let mut error = match invalid.first() {
        Some(diagnostic) => {
            CaptureError::usage_code(message, diagnostic.diagnostic_code())
        }
        None => CaptureError::usage(message),
    };
    error.extra = Some(extra);
    error
}

fn invalid_json(diagnostic: &RecordDiagnostic) -> serde_json::Value {
    json!({
        "field": diagnostic.field,
        "code": diagnostic.diagnostic_code(),
        "message": diagnostic.message,
    })
}

fn incomplete_draft(
    intent: &RecordNoteIntent,
    record_type: &RecordType,
    title: &str,
    missing: &[String],
    catalog: &mut RecordCatalog,
) -> String {
    let is_update = matches!(
        intent.action,
        crate::native::capture_language::record::RecordAction::Update
    );
    let mut draft = match intent.action {
        crate::native::capture_language::record::RecordAction::Update => {
            let stem = intent.update_stem.as_deref().unwrap_or_default();
            let route = format!("@{}/{}", record_type.dir, stem);
            if intent.title.is_empty() {
                route
            } else {
                format!("{} {route}", intent.title)
            }
        }
        crate::native::capture_language::record::RecordAction::Create => {
            if let Some(stem) = intent.explicit_stem.as_deref() {
                format!("{} @{}/^{stem}", title, record_type.dir)
            } else {
                format!("{} @{}/", title, record_type.dir)
            }
        }
    };
    let mut written = HashSet::new();
    for field in &intent.fields {
        written.insert(field.key.clone());
        let hint = record_type
            .field(&field.key)
            .map(field_hint)
            .unwrap_or_default();
        if field.value.is_empty() {
            draft.push_str(&format!("\n- {}:: …", field.key));
            if !hint.is_empty() {
                draft.push_str(&format!("    {hint}"));
            }
        } else {
            draft.push_str(&format!("\n- {}:: {}", field.key, field.value));
        }
    }
    for key in missing {
        if !written.insert(key.clone()) {
            continue;
        }
        let hint = record_type.field(key).map(field_hint).unwrap_or_default();
        draft.push_str(&format!("\n- {key}:: …"));
        if !hint.is_empty() {
            draft.push_str(&format!("    {hint}"));
        }
    }
    // On an update, an unsupplied optional `suggest` line would overwrite
    // stored data once filled in, so only supplied fields and missing keys
    // are offered.
    if !is_update {
        let folder = catalog.folder(&record_type.dir);
        for field in &record_type.fields {
            if field.required || written.contains(&field.key) || !field.suggest
            {
                continue;
            }
            let suggestions = folder.value_suggestions(&field.key);
            if suggestions.is_empty() {
                continue;
            }
            let hint = suggestions
                .iter()
                .map(|suggestion| suggestion.insert.as_str())
                .take(5)
                .collect::<Vec<_>>()
                .join(" · ");
            draft.push_str(&format!("\n- {}:: …    {hint}", field.key));
            written.insert(field.key.clone());
        }
    }
    for group in &intent.notes {
        if let Some(section) = &group.section {
            draft.push_str(&format!("\n- {section}"));
        }
        for line in &group.lines {
            draft.push_str(&format!("\n- {}", line.text));
            append_nested_notes(&mut draft, &line.children, 1);
        }
    }
    draft
}

fn append_nested_notes(
    draft: &mut String,
    lines: &[crate::native::capture_language::record::RecordNoteLine],
    depth: usize,
) {
    for line in lines {
        draft.push_str(&format!("\n{}- {}", "\t".repeat(depth), line.text));
        append_nested_notes(draft, &line.children, depth + 1);
    }
}

fn field_hint(field: &records::RecordField) -> String {
    match &field.kind {
        FieldKind::Choices(values) => values
            .iter()
            .map(|choice| choice.value.as_str())
            .collect::<Vec<_>>()
            .join(" · "),
        FieldKind::Date => "today · yesterday".to_string(),
        _ => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn record_item_result(
    request: &CaptureRequest,
    intent: &RecordNoteIntent,
    title: &str,
    target: &Path,
    relative: &str,
    summary: RecordNoteSummary,
    today: NaiveDate,
    kind: &'static str,
    placement: Placement,
) -> CaptureItemResult {
    CaptureItemResult {
        existing_sase_block: None,
        task_edit: None,
        machine: None,
        inferred_route: None,
        snooze: None,
        note_pull: None,
        record_note: Some(summary),
        notebook: None,
        requirements: Vec::new(),
        task_theme: None,
        type_relocation: None,
        ok: true,
        dry_run: request.dry_run,
        routed: true,
        route: Some(intent.dir.clone()),
        route_label: relative.to_string(),
        relative_target: relative.to_string(),
        target: target.display().to_string(),
        text: title.to_owned(),
        task_line: String::new(),
        kind,
        fanout: None,
        created: super::plan::date_string(today),
        scheduled: None,
        priority: None,
        priority_label: None,
        fresh: None,
        fresh_lane: None,
        placement,
        sub_bullets: Vec::new(),
        notes: Vec::new(),
        drawers: Vec::new(),
        clip: None,
        clips: Vec::new(),
        schedule_log: None,
        block_id: None,
        day_file: None,
        block_link: None,
        pomodoro_link_placement: None,
        parent_line: None,
        parent_text: None,
        drawer: None,
        task_line_todos: Default::default(),
        marks: Vec::new(),
        preview_rows: Vec::new(),
        parent_status_symbol: None,
        parent_status_name: None,
        toggle_direction: None,
        previous_task_line: None,
        status_symbol: None,
        status_name: None,
        previous_status_symbol: None,
        previous_status_name: None,
        pomodoro_name: None,
        creates_pomodoro: None,
        pomodoro_already_linked: None,
        removed_pomodoro_links: None,
        removed_scheduled: None,
        pomodoro_selector_unused: None,
        toggle_behavior: None,
        status_changed: None,
        pomodoro_link_action: None,
        pomodoro_link_source: None,
        pomodoro_link_destination: None,
        project_note: None,
        pomodoro_start: None,
        pomodoro_adjust: None,
        pomodoro_shift: None,
        pomodoro_split: None,
        pomodoro_merge: None,
        pomodoro_close: None,
        pomodoro_past: None,
        pomodoro_reset: None,
        dependency_update: None,
        consumed_links: Vec::new(),
        task_complete: None,
        took: None,
        past_record: None,
        r#ref: None,
        gmail: Vec::new(),
        toggle_task_description: None,
        link_guard: None,
        dropped_dependencies: Vec::new(),
        blocks_line_updates: Vec::new(),
        minted_dependent_block_id: None,
        dependency_updates: Vec::new(),
        minted_blocker_block_id: None,
        relation_updates: Vec::new(),
        relation_cancels: Vec::new(),
        relation_completes: Vec::new(),
        relation_merge_output: Default::default(),
        transfer_move_output: Default::default(),
        linked_from_line_updates: Vec::new(),
        minted_relation_block_ids: Vec::new(),
        mirror_skipped: Vec::new(),
        list: None,
        relation_label_hides: Vec::new(),
        relation_successors: Vec::new(),
        relation_held: Vec::new(),
        relation_check: None,
        relation_groups: Vec::new(),
    }
}
