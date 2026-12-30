//! Notebook note planning: section resolution and guarded note writes.

use super::*;
use crate::native::capture_language::notebook::{
    NotebookRouteInfo, NotebookRoutePolicy,
};
use crate::native::projects::{frontmatter_is_notebook, parse_frontmatter};

/// Machine-readable notebook summary carried on each dry-run/success item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NotebookSummary {
    pub(crate) route: String,
    pub(crate) title: String,
    pub(crate) breadcrumb: Vec<String>,
    pub(crate) section: Option<String>,
    pub(crate) section_action: Option<&'static str>,
    pub(crate) block_id: Option<String>,
    pub(crate) parent_block_id: Option<String>,
    /// Planned create file collected into top-level `note_files`. Omitted
    /// on ordinary notebook notes so existing JSON stays byte-identical.
    #[serde(skip)]
    pub(crate) note_file: Option<super::output::NoteFileJson>,
}

/// Refuse a block that would repeat a live ID of the note or one of its own.
fn refuse_repeated_block_ids(
    contents: &str,
    block: &str,
    target: &Path,
) -> Result<(), CaptureError> {
    let mut seen: std::collections::HashSet<String> =
        notebook_place::block_ids(contents)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
    for (id, _) in notebook_place::block_ids(block) {
        if !seen.insert(id.clone()) {
            return Err(CaptureError::io(format!(
                "block ID ^{id} already exists in {}",
                target.display()
            )));
        }
    }
    Ok(())
}

/// Render authored child bullets verbatim beneath a note, without task or
/// drawer interpretation.
#[allow(clippy::too_many_arguments)]
fn plan_notebook_clip_sites(
    request: &CaptureRequest,
    parsed: &mut ParsedCaptureText,
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
    parent_indent: &str,
    indent_unit: &str,
    child_prefix: &str,
    clip_snapshot: &mut plan::ClipSnapshot,
    clip_reservations: &mut capture_clip::ClipReservations,
    now: chrono::NaiveDateTime,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<Vec<PlannedClipSite>, CaptureError> {
    stamp_child_site_sources(&mut parsed.sub_bullets);
    let mut sites = plan_clip_sites(
        &effective_clip_sites(parsed, request.forced_clip.as_ref()),
        parent_indent,
        indent_unit,
        child_prefix,
        clip_snapshot,
        clip_reservations,
        &request.bob_dir,
        now,
        request.no_clip,
        request.dry_run,
        warnings,
    )?;
    attach_clip_site_wires(
        &mut sites,
        parsed,
        parent_line,
        parent_start,
        parent_end,
    );
    Ok(sites)
}

fn notebook_bodyless_parent_clip(parsed: &ParsedCaptureText) -> bool {
    parsed.body.trim().is_empty()
        && parsed.sub_bullets.iter().all(|bullet| bullet.slot)
        && parsed.clip.is_some()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_notebook_note_item(
    request: &CaptureRequest,
    parsed_item: ParsedCaptureItem,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    policy: &NotebookRoutePolicy,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut plan::ClipSnapshot,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<PlannedCaptureItem, CaptureError> {
    let clip_parent_line = parsed_item.line_start;
    let clip_parent_start = parsed_item.start;
    let clip_parent_end = parsed_item.end;
    let parsed = parsed_item.parsed;
    let route = parsed.route.clone().ok_or_else(|| {
        CaptureError::io("notebook capture invariant failed: route is missing")
    })?;
    let info = policy.get(&route).ok_or_else(|| {
        CaptureError::io(format!(
            "notebook capture invariant failed: @{route} is not a notebook"
        ))
    })?;
    let relative = plan::relative_target(Some(&route));
    let target = request.bob_dir.join(&relative);
    // Staged bytes win so later items see earlier notes; the first read
    // records the disk preimage for the commit-time drift check.
    let contents = planner.read_existing(&target)?;
    // Policy/planner preimage: classification read these bytes, so a
    // retype between classification and planning aborts the whole draft.
    // Compare against the planner's original disk snapshot, not the staged
    // current bytes, so later items in the same draft (which see earlier
    // staged notes) do not trip the guard.
    if let Some(expected) = policy.source(&route)
        && let Some((original, _)) = planner.loaded_texts(&target)
        && expected != original
    {
        return Err(CaptureError::io(format!(
            "refusing to overwrite {}: note changed on disk after planning",
            target.display()
        ))
        .with_typed(CaptureFailureKind::NoteChanged));
    }
    // A retype that drops the notebook frontmatter keeps the route but
    // must never write a note into it.
    let is_notebook = parse_frontmatter(&contents)
        .is_some_and(|frontmatter| frontmatter_is_notebook(&frontmatter));
    if !is_notebook {
        return Err(CaptureError::usage(format!(
            "{route}.md is no longer a notebook; run `bob notebooks check`"
        )));
    }
    match parsed.kind.clone() {
        CaptureKind::NotebookNote {
            section,
            exact_section,
            block_id,
        } => plan_notebook_note(
            request,
            parsed,
            clip_parent_line,
            clip_parent_start,
            clip_parent_end,
            route,
            info,
            section,
            exact_section,
            block_id,
            today,
            contents,
            now,
            planner,
            clip_reservations,
            clip_snapshot,
            warnings,
            &target,
            &relative,
        ),
        CaptureKind::NotebookSubNote { parent_block_id } => {
            plan_notebook_sub_note(
                request,
                parsed,
                clip_parent_line,
                clip_parent_start,
                clip_parent_end,
                route,
                info,
                parent_block_id,
                contents,
                now,
                planner,
                clip_reservations,
                clip_snapshot,
                warnings,
                &target,
                &relative,
            )
        }
        _ => Err(CaptureError::io(
            "notebook-note capture invariant failed: wrong capture kind",
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_notebook_note(
    request: &CaptureRequest,
    mut parsed: ParsedCaptureText,
    clip_parent_line: usize,
    clip_parent_start: usize,
    clip_parent_end: usize,
    route: String,
    info: &NotebookRouteInfo,
    section: Option<String>,
    exact_section: bool,
    block_id: Option<String>,
    today: NaiveDate,
    contents: String,
    now: chrono::NaiveDateTime,
    planner: &mut CaptureBatchPlanner,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut plan::ClipSnapshot,
    warnings: &mut Vec<CaptureWarning>,
    target: &Path,
    relative: &Path,
) -> Result<PlannedCaptureItem, CaptureError> {
    let section = section
        .as_deref()
        .map(|selector| {
            notebook_place::resolve_section(
                &contents,
                &route,
                selector,
                exact_section,
            )
        })
        .transpose()?;
    // Note line through the shared bullet formatter, plus the named ID.
    let mut note_line = notebook_place::note_line(&parsed.body, today);
    if let Some(block_id) = block_id.as_deref() {
        plan::append_block_id(&mut note_line, block_id);
    }
    let child_indent = super::sub_bullet::child_indent_unit(planner, target)
        .unwrap_or_else(|_| "\t".to_string());
    // Bodyless parent clips file directly with no empty wrapper. Slots are
    // not authored children, so they do not keep the wrapper around.
    let is_bodyless = notebook_bodyless_parent_clip(&parsed);
    let clip_parent_indent = if is_bodyless {
        String::new()
    } else {
        child_indent.clone()
    };
    let clip_sites = plan_notebook_clip_sites(
        request,
        &mut parsed,
        clip_parent_line,
        clip_parent_start,
        clip_parent_end,
        &clip_parent_indent,
        &child_indent,
        "",
        clip_snapshot,
        clip_reservations,
        now,
        warnings,
    )?;
    let child_rows =
        assemble_child_rows(&parsed.sub_bullets, &clip_sites, |bullet| {
            format!(
                "{}- {}",
                child_indent.repeat(bullet.depth.indent_units()),
                bullet.body
            )
        })?;
    let mut parent_clip_rows = rows_with_role(
        parent_site_lines(&clip_sites),
        output::PreviewRowRole::Clip,
    );
    if is_bodyless {
        for (index, row) in parent_clip_rows.iter_mut().enumerate() {
            let mut stamped = format!(
                "{} [created::{}]",
                row.text.trim_end(),
                plan::date_string(today)
            );
            if index == 0
                && let Some(block_id) = block_id.as_deref()
            {
                plan::append_block_id(&mut stamped, block_id);
            }
            row.text = stamped;
        }
    }
    let mut rows = Vec::new();
    if !is_bodyless {
        rows.push(BlockRow::new(
            note_line.clone(),
            output::PreviewRowRole::Parent,
        ));
    }
    rows.extend(child_rows.iter().cloned());
    rows.extend(parent_clip_rows);
    if rows.is_empty() {
        rows.push(BlockRow::new(
            note_line.clone(),
            output::PreviewRowRole::Parent,
        ));
    }
    let (mut clip_output, clips) = clip_site_outputs(&clip_sites);
    let clip_plans = into_clip_plans(clip_sites);
    let block: Vec<String> = rows.iter().map(|row| row.text.clone()).collect();
    if is_bodyless && let Some(output) = clip_output.as_mut() {
        output.lines = block.clone();
    }
    let block_text = block.join("\n");
    if crate::native::notebooks::rules::contains_checkbox_rows(&block_text) {
        return Err(CaptureError::usage_code(
            capture_language::notebook_holds_no_tasks_error(
                &route,
                info.owner.as_deref(),
            ),
            "notebook_holds_no_tasks",
        ));
    }
    // Duplicate IDs across earlier writes in the same draft: the staged
    // `contents` already include them, and the new block must not repeat
    // any live ID either.
    refuse_repeated_block_ids(&contents, &block_text, target)?;
    let updated = notebook_place::insert_notes(
        &contents,
        section.as_ref(),
        std::slice::from_ref(&block),
    );
    planner.stage(target, updated)?;
    let relative_str = relative.to_string_lossy().replace('\\', "/");
    let summary = NotebookSummary {
        route: route.clone(),
        title: info.title.clone(),
        breadcrumb: info.breadcrumb.clone(),
        section_action: section.as_ref().map(|section| {
            if section.heading_line.is_some() {
                "existing"
            } else {
                "create"
            }
        }),
        section: section.map(|section| section.title),
        block_id: block_id.clone(),
        parent_block_id: None,
        note_file: None,
    };
    // Bodyless clips follow the clipboard-notes precedent: `task_line` stays
    // empty and the clip carries the content, so human output prints once.
    let task_line = if is_bodyless {
        String::new()
    } else {
        block.first().cloned().unwrap_or_default()
    };
    let preview_roles: Vec<_> = rows.iter().map(|row| row.role).collect();
    let preview_rows =
        crate::native::capture::output::PreviewRowJson::from_block(
            &block.join("\n"),
            &preview_roles,
        );
    let sub_bullets: Vec<String> = child_rows
        .iter()
        .filter(|row| row.role != output::PreviewRowRole::Clip)
        .map(|row| row.text.clone())
        .collect();
    Ok(PlannedCaptureItem {
        result: notebook_item_result(
            request,
            &route,
            &relative_str,
            target,
            &parsed.body,
            &task_line,
            preview_rows,
            sub_bullets,
            clip_output,
            clips,
            summary,
            "notebook_note",
        ),
        clip_plans,
        pomodoro_refs: Vec::new(),
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn plan_notebook_sub_note(
    request: &CaptureRequest,
    mut parsed: ParsedCaptureText,
    clip_parent_line: usize,
    clip_parent_start: usize,
    clip_parent_end: usize,
    route: String,
    info: &NotebookRouteInfo,
    parent_block_id: String,
    contents: String,
    now: chrono::NaiveDateTime,
    planner: &mut CaptureBatchPlanner,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut plan::ClipSnapshot,
    warnings: &mut Vec<CaptureWarning>,
    target: &Path,
    relative: &Path,
) -> Result<PlannedCaptureItem, CaptureError> {
    let (parent_line, parent_indent) = notebook_place::find_notebook_parent(
        &contents,
        &parent_block_id,
        &route,
    )?;
    // Child indent: parent indent plus the file's dominant unit.
    let unit = super::sub_bullet::child_indent_unit(planner, target)
        .unwrap_or_else(|_| "\t".to_string());
    let child_indent = format!("{parent_indent}{unit}");
    let is_bodyless = notebook_bodyless_parent_clip(&parsed);
    let clip_parent_indent = if is_bodyless {
        child_indent.clone()
    } else {
        format!("{child_indent}{unit}")
    };
    let clip_sites = plan_notebook_clip_sites(
        request,
        &mut parsed,
        clip_parent_line,
        clip_parent_start,
        clip_parent_end,
        &clip_parent_indent,
        &unit,
        &child_indent,
        clip_snapshot,
        clip_reservations,
        now,
        warnings,
    )?;
    let child_rows =
        assemble_child_rows(&parsed.sub_bullets, &clip_sites, |bullet| {
            format!(
                "{}{}- {}",
                child_indent,
                unit.repeat(bullet.depth.indent_units()),
                bullet.body
            )
        })?;
    let parent_clip_rows = rows_with_role(
        parent_site_lines(&clip_sites),
        output::PreviewRowRole::Clip,
    );
    let note_line = format!("{child_indent}- {}", parsed.body);
    let mut rows = Vec::new();
    if !is_bodyless {
        rows.push(BlockRow::new(
            note_line.clone(),
            output::PreviewRowRole::Parent,
        ));
    }
    rows.extend(child_rows.iter().cloned());
    rows.extend(parent_clip_rows);
    if rows.is_empty() {
        rows.push(BlockRow::new(note_line, output::PreviewRowRole::Parent));
    }
    let (clip_output, clips) = clip_site_outputs(&clip_sites);
    let clip_plans = into_clip_plans(clip_sites);
    let block: Vec<String> = rows.iter().map(|row| row.text.clone()).collect();
    let block_text = block.join("\n");
    if crate::native::notebooks::rules::contains_checkbox_rows(&block_text) {
        return Err(CaptureError::usage_code(
            capture_language::notebook_holds_no_tasks_error(
                &route,
                info.owner.as_deref(),
            ),
            "notebook_holds_no_tasks",
        ));
    }
    // Duplicate check for any new IDs (terminal IDs on sub-note bodies
    // count, even though the kind carries no block_id).
    refuse_repeated_block_ids(&contents, &block_text, target)?;
    let updated =
        notebook_place::insert_sub_notes(&contents, parent_line, &block);
    planner.stage(target, updated)?;
    let relative_str = relative.to_string_lossy().replace('\\', "/");
    let summary = NotebookSummary {
        route: route.clone(),
        title: info.title.clone(),
        breadcrumb: info.breadcrumb.clone(),
        section: None,
        section_action: None,
        block_id: None,
        parent_block_id: Some(parent_block_id.clone()),
        note_file: None,
    };
    // Bodyless clips follow the clipboard-notes precedent: `task_line` stays
    // empty and the clip carries the content, so human output prints once.
    let task_line = if is_bodyless {
        String::new()
    } else {
        block.first().cloned().unwrap_or_default()
    };
    let preview_roles: Vec<_> = rows.iter().map(|row| row.role).collect();
    let preview_rows =
        crate::native::capture::output::PreviewRowJson::from_block(
            &block.join("\n"),
            &preview_roles,
        );
    let sub_bullets: Vec<String> = child_rows
        .iter()
        .filter(|row| row.role != output::PreviewRowRole::Clip)
        .map(|row| row.text.clone())
        .collect();
    Ok(PlannedCaptureItem {
        result: notebook_item_result(
            request,
            &route,
            &relative_str,
            target,
            &parsed.body,
            &task_line,
            preview_rows,
            sub_bullets,
            clip_output,
            clips,
            summary,
            "notebook_sub_note",
        ),
        clip_plans,
        pomodoro_refs: Vec::new(),
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

pub(super) fn notebook_item_result(
    request: &CaptureRequest,
    route: &str,
    relative_str: &str,
    target: &Path,
    body: &str,
    task_line: &str,
    preview_rows: Vec<crate::native::capture::output::PreviewRowJson>,
    sub_bullets: Vec<String>,
    clip: Option<capture_clip::ClipOutput>,
    clips: Vec<crate::native::capture::output::ClipSiteJson>,
    notebook: NotebookSummary,
    kind: &'static str,
) -> crate::native::capture::output::CaptureItemResult {
    crate::native::capture::output::CaptureItemResult {
        existing_sase_block: None,
        task_edit: None,
        machine: None,
        inferred_route: None,
        snooze: None,
        ok: true,
        dry_run: request.dry_run,
        routed: true,
        route: Some(route.to_string()),
        route_label: plan::route_label(route),
        relative_target: relative_str.to_string(),
        target: target.display().to_string(),
        text: body.to_string(),
        task_line: task_line.to_string(),
        task_line_todos: Default::default(),
        marks: Vec::new(),
        preview_rows,
        task_theme: None,
        type_relocation: None,
        kind,
        fanout: None,
        created: String::new(),
        scheduled: None,
        priority: None,
        priority_label: None,
        fresh: None,
        fresh_lane: None,
        placement: crate::native::capture::Placement::Appended,
        sub_bullets,
        notes: Vec::new(),
        drawers: Vec::new(),
        clip,
        clips,
        schedule_log: None,
        block_id: notebook
            .block_id
            .clone()
            .or_else(|| notebook.parent_block_id.clone()),
        day_file: None,
        block_link: None,
        pomodoro_link_placement: None,
        parent_line: None,
        parent_text: None,
        drawer: None,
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
        relation_label_hides: Vec::new(),
        linked_from_line_updates: Vec::new(),
        minted_relation_block_ids: Vec::new(),
        mirror_skipped: Vec::new(),
        list: None,
        relation_successors: Vec::new(),
        relation_held: Vec::new(),
        relation_check: None,
        relation_groups: Vec::new(),
        note_pull: None,
        record_note: None,
        notebook: Some(notebook),
        requirements: Vec::new(),
    }
}
