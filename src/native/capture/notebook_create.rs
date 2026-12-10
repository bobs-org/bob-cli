//! Capture `@parent^id@ %n` notebook creation, composed into the batch.

use super::output::NoteFileJson;
use super::*;
use crate::native::capture_language::notebook::{
    notebook_create_seed_sections, NotebookRouteInfo, NotebookRoutePolicy,
    NotebookSection,
};
use crate::native::capture_language::section_bullet::{
    plan_from_sub_bullets, NotebookPlannedNote,
};
use crate::native::notebooks::{plan_create, CreateRefusal, CreateRequest};

pub(super) fn plan_notebook_create_item(
    request: &CaptureRequest,
    parsed_item: ParsedCaptureItem,
    now: chrono::NaiveDateTime,
    timezone: Option<chrono_tz::Tz>,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    policy: &mut NotebookRoutePolicy,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut plan::ClipSnapshot,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<PlannedCaptureItem, CaptureError> {
    let clip_parent_line = parsed_item.line_start;
    let clip_parent_start = parsed_item.start;
    let clip_parent_end = parsed_item.end;
    let mut parsed = parsed_item.parsed;
    let CaptureKind::NotebookCreate {
        parent,
        notebook_id,
    } = parsed.kind.clone()
    else {
        return Err(CaptureError::io(
            "notebook-create capture invariant failed: wrong capture kind",
        ));
    };
    let created = plan::date_string(today);
    stamp_child_site_sources(&mut parsed.sub_bullets);
    let mut clip_sites = plan_clip_sites(
        &effective_clip_sites(&parsed, request.forced_clip.as_ref()),
        "",
        "\t",
        "",
        clip_snapshot,
        clip_reservations,
        &request.bob_dir,
        now,
        request.no_clip,
        request.dry_run,
        warnings,
    )?;
    attach_clip_site_wires(
        &mut clip_sites,
        &parsed,
        clip_parent_line,
        clip_parent_start,
        clip_parent_end,
    );
    let rows = seed_rows(&parsed, &clip_sites, &created)?;
    let seed = seed_from_rows(&rows);
    if crate::native::notebooks::rules::contains_checkbox_rows(&seed) {
        return Err(CaptureError::usage_code(
            capture_language::notebook_holds_no_tasks_error(
                &parent,
                policy.get(&parent).and_then(|info| info.owner.as_deref()),
            ),
            "notebook_holds_no_tasks",
        ));
    }
    let snapshot = planner.overlay_notebook_snapshot(&request.bob_dir)?;
    let plan = plan_create(
        &snapshot,
        &CreateRequest {
            parent: parent.clone(),
            id: notebook_id.clone(),
            summary: parsed.body.clone(),
            title: None,
            body: (!seed.trim().is_empty()).then_some(seed.clone()),
            now,
            timezone,
        },
    )
    .map_err(map_create_refusal)?;
    for warning in &plan.warnings {
        warnings.push(CaptureWarning::Text(warning.clone()));
    }

    let new_abs = request.bob_dir.join(&plan.path);
    planner.stage_snapshot_postimage(&new_abs, None, plan.contents.clone())?;
    for edit in &plan.edits {
        let abs = request.bob_dir.join(&edit.path);
        let before = planner
            .peek_text(&abs)
            .or_else(|| Some(edit.before.clone()));
        planner.stage_snapshot_postimage(&abs, before, edit.after.clone())?;
    }
    for (relative, expected) in plan.deps.iter() {
        planner.guard_merge_read(
            &request.bob_dir.join(relative),
            expected.and_then(|bytes| {
                std::str::from_utf8(bytes).ok().map(str::to_owned)
            }),
        );
    }

    let relative = plan.path.to_string_lossy().replace('\\', "/");
    let sections = seed_sections(&parsed.sub_bullets);
    let parent_info = policy.get(&parent);
    let owner = parent_info
        .and_then(|info| info.owner.clone())
        .or_else(|| Some(parent.clone()));
    let breadcrumb = match parent_info {
        Some(info) => {
            let mut crumb = info.breadcrumb.clone();
            crumb.push(plan.title.clone());
            crumb
        }
        None => vec![parent.clone(), plan.title.clone()],
    };
    policy.insert_staged(
        plan.stem.clone(),
        NotebookRouteInfo {
            title: plan.title.clone(),
            summary: Some(plan.summary.clone()),
            owner,
            breadcrumb: breadcrumb.clone(),
            sections,
        },
    );

    let note_file = NoteFileJson {
        path: relative.clone(),
        action: "create",
        record_type: String::new(),
        source: None,
        album: None,
        properties: Vec::new(),
        body: seed.clone(),
        markdown: plan.contents.clone(),
        lines: Vec::new(),
        links: Vec::new(),
        links_copy: None,
    };
    let summary = super::notebook_note::NotebookSummary {
        route: plan.stem.clone(),
        title: plan.title.clone(),
        breadcrumb,
        section: None,
        section_action: None,
        block_id: Some(notebook_id.clone()),
        parent_block_id: None,
        note_file: Some(note_file),
    };
    let preview_roles: Vec<_> = rows.iter().map(|row| row.role).collect();
    let block = rows
        .iter()
        .map(|row| row.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let preview_rows =
        crate::native::capture::output::PreviewRowJson::from_block(
            &block,
            &preview_roles,
        );
    let (clip_output, clips) = clip_site_outputs(&clip_sites);
    let clip_plans = into_clip_plans(clip_sites);
    let mut result = super::notebook_note::notebook_item_result(
        request,
        &plan.stem,
        &relative,
        &new_abs,
        &parsed.body,
        &parsed.body,
        preview_rows,
        Vec::new(),
        clip_output,
        clips,
        summary,
        "notebook_create",
    );
    result.placement = Placement::Created;
    result.created = created;
    Ok(PlannedCaptureItem {
        result,
        clip_plans,
        pomodoro_refs: Vec::new(),
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

pub(super) fn refresh_create_markdown(
    items: &mut [PlannedCaptureItem],
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
) {
    for item in items {
        let Some(notebook) = item.result.notebook.as_mut() else {
            continue;
        };
        let Some(note_file) = notebook.note_file.as_mut() else {
            continue;
        };
        let path = bob_dir.join(&note_file.path);
        if let Some(contents) = planner.peek_text(&path) {
            note_file.markdown = contents;
        }
    }
}

fn map_create_refusal(refusal: CreateRefusal) -> CaptureError {
    let message = if refusal.code == "notebook_summary_required" {
        "a notebook needs a one-line summary".to_string()
    } else {
        refusal.message
    };
    CaptureError::usage_code(message, refusal.code)
}

fn seed_from_rows(rows: &[BlockRow]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let mut out = rows
        .iter()
        .map(|row| row.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    out.push('\n');
    out
}

fn seed_rows(
    parsed: &ParsedCaptureText,
    clip_sites: &[PlannedClipSite],
    created: &str,
) -> Result<Vec<BlockRow>, CaptureError> {
    let plan = plan_from_sub_bullets(&parsed.sub_bullets, true);
    let mut placed = vec![false; clip_sites.len()];
    let mut rows = Vec::new();
    for note in &plan.top_notes {
        rows.extend(seed_note_rows(
            note,
            true,
            clip_sites,
            &mut placed,
            created,
        )?);
    }
    if let Some(index) = clip_sites
        .iter()
        .position(|planned| planned.site.owner == ClipSiteOwner::Parent)
    {
        if std::mem::replace(&mut placed[index], true) {
            return Err(CaptureError::io(
                "clip placement invariant failed: the parent `%c` was placed twice",
            ));
        }
        rows.extend(stamp_clip_rows(
            &clip_sites[index].plan.output.lines,
            created,
        ));
    }
    for section in &plan.sections {
        if rows.last().is_some_and(|row| !row.text.is_empty()) {
            rows.push(BlockRow::new(
                String::new(),
                output::PreviewRowRole::Authored,
            ));
        }
        rows.push(BlockRow::new(
            format!("## {}", section.selector),
            output::PreviewRowRole::Managed,
        ));
        rows.push(BlockRow::new(
            String::new(),
            output::PreviewRowRole::Authored,
        ));
        for note in &section.notes {
            rows.extend(seed_note_rows(
                note,
                true,
                clip_sites,
                &mut placed,
                created,
            )?);
        }
        if let Some(ordinal) = section.clip_ordinal {
            rows.extend(stamp_clip_rows(
                take_child_clip(clip_sites, &mut placed, ordinal)?,
                created,
            ));
        }
    }
    for (planned, placed) in clip_sites.iter().zip(&placed) {
        if let ClipSiteOwner::Child { ordinal } = planned.site.owner
            && !placed
        {
            return Err(CaptureError::io(format!(
                "clip placement invariant failed: the `%c` on child {ordinal} has no anchor in this block"
            )));
        }
    }
    Ok(rows)
}

fn seed_note_rows(
    note: &NotebookPlannedNote,
    stamp: bool,
    clip_sites: &[PlannedClipSite],
    placed: &mut [bool],
    created: &str,
) -> Result<Vec<BlockRow>, CaptureError> {
    if note.slot {
        let ordinal = note.clip_ordinal.ok_or_else(|| {
            CaptureError::io(
                "clip placement invariant failed: a slot carries no `%c`",
            )
        })?;
        let lines = take_child_clip(clip_sites, placed, ordinal)?;
        return Ok(if stamp {
            stamp_clip_rows(lines, created)
        } else {
            nest_clip_rows(lines, 1)
        });
    }
    let mut rows = vec![BlockRow::new(
        format_note_line(note, created, stamp),
        output::PreviewRowRole::Authored,
    )];
    for child in &note.detail {
        rows.extend(seed_note_rows(child, false, clip_sites, placed, created)?);
    }
    if let Some(ordinal) = note.clip_ordinal {
        let lines = take_child_clip(clip_sites, placed, ordinal)?;
        let units = if stamp { 1 } else { 2 };
        rows.extend(nest_clip_rows(lines, units));
    }
    Ok(rows)
}

fn format_note_line(
    note: &NotebookPlannedNote,
    created: &str,
    stamp: bool,
) -> String {
    let mut line = if stamp {
        format!("- {} [created::{created}]", note.text)
    } else {
        format!("\t- {}", note.text)
    };
    if let Some(block_id) = &note.block_id {
        plan::append_block_id(&mut line, block_id);
    }
    line
}

fn clip_item_text(line: &str) -> &str {
    let trimmed = line.trim_start();
    trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("-\t"))
        .unwrap_or(trimmed)
}

fn stamp_clip_rows(lines: &[String], created: &str) -> Vec<BlockRow> {
    lines
        .iter()
        .map(|line| {
            BlockRow::new(
                format!("- {} [created::{created}]", clip_item_text(line)),
                output::PreviewRowRole::Clip,
            )
        })
        .collect()
}

fn nest_clip_rows(lines: &[String], units: usize) -> Vec<BlockRow> {
    let indent = "\t".repeat(units);
    lines
        .iter()
        .map(|line| {
            BlockRow::new(
                format!("{indent}- {}", clip_item_text(line)),
                output::PreviewRowRole::Clip,
            )
        })
        .collect()
}

fn take_child_clip<'a>(
    sites: &'a [PlannedClipSite],
    placed: &mut [bool],
    ordinal: usize,
) -> Result<&'a [String], CaptureError> {
    let index = sites
        .iter()
        .position(|planned| {
            planned.site.owner == ClipSiteOwner::Child { ordinal }
        })
        .ok_or_else(|| {
            CaptureError::io(format!(
                "clip placement invariant failed: the `%c` on child {ordinal} was not planned"
            ))
        })?;
    if std::mem::replace(&mut placed[index], true) {
        return Err(CaptureError::io(format!(
            "clip placement invariant failed: the `%c` on child {ordinal} was placed twice"
        )));
    }
    Ok(sites[index].plan.output.lines.as_slice())
}

fn seed_sections(sub_bullets: &[AuthoredSubBullet]) -> Vec<NotebookSection> {
    notebook_create_seed_sections(sub_bullets)
}
