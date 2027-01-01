//! Pomodoro adjust/shift planning and adjustment-range parsing.
use super::*;
use crate::native::block_ids_in_use::BlockIdsInUse;

pub(super) fn reject_duplicate_block_id(
    in_use: &BlockIdsInUse,
    block_id: &str,
    target: &Path,
) -> Result<(), CaptureError> {
    if let Some(partner) = in_use.partner_with(block_id) {
        return Err(CaptureError::io(format!(
            "block ID ^{block_id} already exists in {}, which shares its IDs \
             with {}; use another ID",
            partner.display(),
            target.display()
        )));
    }
    if let Some(existing) = in_use.first_row(block_id) {
        // Teach the caret Go To: dropping the task text opens the
        // existing block instead of minting. The route is the target's
        // file stem, matching how minting resolved it, and the ID is
        // spelled as the note spells it.
        let block_id = &existing.id;
        let clause = target
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|route| !route.is_empty())
            .map(|route| {
                format!(
                    "; remove the task text to go to it with @{route}^{block_id}"
                )
            })
            .unwrap_or_default();
        return Err(CaptureError::io(format!(
            "block ID ^{block_id} already exists in {}{clause}",
            target.display()
        )));
    }
    Ok(())
}

pub(super) fn reject_task_toggle_conflicts(
    parsed: &ParsedCaptureText,
    request: &CaptureRequest,
) -> Result<(), CaptureError> {
    if !request.forced_destination_flags.is_empty() {
        return Err(CaptureError::usage(format!(
            "task toggle capture cannot be combined with {}",
            request.forced_destination_flags.join(", ")
        )));
    }
    if request.forced_clip.is_some() {
        return Err(CaptureError::usage(
            "task toggle capture cannot be combined with --clip",
        ));
    }
    if parsed.has_clip_site() {
        return Err(CaptureError::usage(
            "task toggle capture cannot be combined with %c",
        ));
    }
    if parsed.scheduled_offset.is_some() {
        return Err(CaptureError::usage(
            "task toggle capture cannot be combined with %s",
        ));
    }
    if parsed.priority_level.is_some() {
        return Err(CaptureError::usage(
            "task toggle capture cannot be combined with %p",
        ));
    }
    if !parsed.sub_bullets.is_empty() {
        return Err(CaptureError::usage(
            "task toggle capture cannot have authored child bullets",
        ));
    }
    Ok(())
}

pub(super) fn reject_pomodoro_adjust_conflicts(
    parsed: &ParsedCaptureText,
    request: &CaptureRequest,
) -> Result<(), CaptureError> {
    if !request.forced_destination_flags.is_empty() {
        return Err(CaptureError::usage(format!(
            "Pomodoro adjustment `+N`/`-N` cannot be combined with {}; capture the adjustment alone",
            request.forced_destination_flags.join(", ")
        )));
    }
    if request.forced_route.is_some()
        || request.forced_section.is_some()
        || request.forced_sub_bullet_target.is_some()
        || request.forced_drawer.is_some()
    {
        return Err(CaptureError::usage(
            "Pomodoro adjustment `+N`/`-N` cannot be combined with --route, --section, --task, --task-ref, or --drawer; capture the adjustment alone",
        ));
    }
    if request.forced_clip.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro adjustment `+N`/`-N` cannot be combined with --clip; capture the adjustment alone",
        ));
    }
    if parsed.route.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro adjustment items must contain only the signed count (for example `+5`); remove extra text, markers, or child lines",
        ));
    }
    if parsed.has_clip_site() {
        return Err(CaptureError::usage(
            "Pomodoro adjustment `+N`/`-N` cannot be combined with %c; capture the adjustment alone",
        ));
    }
    if parsed.scheduled_offset.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro adjustment `+N`/`-N` cannot be combined with %s; capture the adjustment alone",
        ));
    }
    if parsed.priority_level.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro adjustment `+N`/`-N` cannot be combined with %p; capture the adjustment alone",
        ));
    }
    if !parsed.sub_bullets.is_empty() {
        return Err(CaptureError::usage(
            "Pomodoro adjustment items must contain only the signed count (for example `+5`); remove extra text, markers, or child lines",
        ));
    }
    Ok(())
}

/// The running session both Pomodoro operators act on: today's single
/// open, timed, column-zero entry, plus its line span and parsed range.
pub(super) struct RunningSessionTarget {
    pub(super) day_file: PathBuf,
    pub(super) staged: String,
    pub(super) line: usize,
    pub(super) name: Option<String>,
    pub(super) line_text: String,
    pub(super) segment_start: usize,
    pub(super) range: AdjustRange,
}

/// Select today's running session through the staged daily file: day-file
/// existence, `## Pomodoros` section, exactly one open timed entry, line
/// span/segment start, and parsed range. `verb` is `adjust` or `shift` and
/// only changes the error copy.
pub(super) fn select_running_session(
    request: &CaptureRequest,
    planner: &mut CaptureBatchPlanner,
    verb: &str,
) -> Result<RunningSessionTarget, CaptureError> {
    let invariant = if verb == "shift" {
        "Pomodoro shift invariant failed: target line is out of range"
    } else {
        "Pomodoro adjustment invariant failed: target line is out of range"
    };
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    if !planner.currently_exists(&day_file)? {
        return Err(CaptureError::io(format!(
            "Bob daily note does not exist: {}",
            day_file.display()
        )));
    }
    let staged = planner.read_existing(&day_file)?;
    let scan = capture_pomodoros::scan(&staged);
    if !scan.has_section {
        return Err(CaptureError::io(
            "Bob daily note has no Pomodoros section",
        ));
    }
    let timed_open = scan
        .entries
        .iter()
        .filter(|entry| {
            entry.state == capture_pomodoros::PomodoroState::Open
                && entry.time_range.is_some()
        })
        .collect::<Vec<_>>();
    if timed_open.is_empty() {
        let mut message =
            format!("Bob daily note has no open timed Pomodoro to {verb}");
        if let Some(next) = capture_pomodoros::next_future_pomodoro(&scan) {
            match next.name.as_deref().filter(|name| !name.is_empty()) {
                Some(name) => message.push_str(&format!(
                    "; next up is {name} at line {} (start it with `=`)",
                    next.line,
                )),
                None => message.push_str(&format!(
                    "; next up at line {} (start it with `=`)",
                    next.line,
                )),
            }
        }
        return Err(CaptureError::io(message));
    }
    if timed_open.len() > 1 {
        return Err(CaptureError::io(format!(
            "Bob daily note has multiple open timed Pomodoros; finish all but one before {verb}ing"
        )));
    }
    let target = timed_open[0];
    let line_index = target
        .line
        .checked_sub(1)
        .ok_or_else(|| CaptureError::io(invariant))?;
    let lines = line_spans(&staged);
    let line = lines
        .get(line_index)
        .ok_or_else(|| CaptureError::io(invariant))?;
    let line_text = line.text.to_string();
    let segment_start = if line_index == 0 {
        0
    } else {
        lines[line_index - 1].end
    };
    let range = parse_adjustment_range(&line_text).ok_or_else(|| {
        CaptureError::io(format!(
            "selected Pomodoro has an unparseable time range and cannot be {verb}ed"
        ))
    })?;
    Ok(RunningSessionTarget {
        day_file,
        staged,
        line: target.line,
        name: target.name.clone(),
        line_text,
        segment_start,
        range,
    })
}

pub(super) fn reject_pomodoro_shift_conflicts(
    parsed: &ParsedCaptureText,
    request: &CaptureRequest,
) -> Result<(), CaptureError> {
    if !request.forced_destination_flags.is_empty() {
        return Err(CaptureError::usage(format!(
            "Pomodoro shift `++N`/`--N` cannot be combined with {}; capture the shift alone",
            request.forced_destination_flags.join(", ")
        )));
    }
    if request.forced_route.is_some()
        || request.forced_section.is_some()
        || request.forced_sub_bullet_target.is_some()
        || request.forced_drawer.is_some()
    {
        return Err(CaptureError::usage(
            "Pomodoro shift `++N`/`--N` cannot be combined with --route, --section, --task, --task-ref, or --drawer; capture the shift alone",
        ));
    }
    if request.forced_clip.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro shift `++N`/`--N` cannot be combined with --clip; capture the shift alone",
        ));
    }
    if parsed.route.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro shift items must contain only the operator (for example `++3` or `--`); remove extra text, markers, or child lines",
        ));
    }
    if parsed.has_clip_site() {
        return Err(CaptureError::usage(
            "Pomodoro shift `++N`/`--N` cannot be combined with %c; capture the shift alone",
        ));
    }
    if parsed.scheduled_offset.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro shift `++N`/`--N` cannot be combined with %s; capture the shift alone",
        ));
    }
    if parsed.priority_level.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro shift `++N`/`--N` cannot be combined with %p; capture the shift alone",
        ));
    }
    if !parsed.sub_bullets.is_empty() {
        return Err(CaptureError::usage(
            "Pomodoro shift items must contain only the operator (for example `++3` or `--`); remove extra text, markers, or child lines",
        ));
    }
    Ok(())
}

pub(super) fn plan_pomodoro_adjust_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    spec: PomodoroAdjustSpec,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
) -> Result<PlannedCaptureItem, CaptureError> {
    reject_pomodoro_adjust_conflicts(&parsed, request)?;
    let session = select_running_session(request, planner, "adjust")?;
    let day_file = session.day_file;
    let staged = session.staged;
    let target_line = session.line;
    let target_name = session.name;
    let line_text = session.line_text;
    let segment_start = session.segment_start;
    let range = session.range;
    let old_duration = adjustment_duration_minutes(&line_text, &range)
        .unwrap_or_else(|| {
            normalize_minutes(
                range.end_minutes as i64 - range.start_minutes as i64,
            )
        });
    let delta_requested = spec.units.checked_mul(5).ok_or_else(|| {
        CaptureError::usage(
            "Pomodoro adjustment is too large; use a smaller unit count",
        )
    })?;
    let new_duration = if spec.plus {
        old_duration.checked_add(delta_requested).ok_or_else(|| {
            CaptureError::usage(
                "Pomodoro adjustment is too large; use a smaller unit count",
            )
        })?
    } else {
        old_duration.saturating_sub(delta_requested)
    };
    let start_total = range
        .start_minutes
        .checked_add(new_duration)
        .ok_or_else(|| {
            CaptureError::usage(
                "Pomodoro adjustment is too large; use a smaller unit count",
            )
        })?;
    let new_end_minutes = (start_total % 1440) as u16;
    let requested_minutes: i64 = if spec.plus {
        delta_requested.try_into().map_err(|_| {
            CaptureError::usage(
                "Pomodoro adjustment is too large; use a smaller unit count",
            )
        })?
    } else {
        -(i64::try_from(delta_requested).map_err(|_| {
            CaptureError::usage(
                "Pomodoro adjustment is too large; use a smaller unit count",
            )
        })?)
    };
    let actual_minutes = new_duration as i64 - old_duration as i64;
    let new_range_text = format_adjusted_range(
        range.start_minutes,
        new_end_minutes,
        new_duration,
        &range.metadata,
    );
    let Some(updated) =
        splice_adjusted_range(&staged, segment_start, &range, &new_range_text)
    else {
        return Err(CaptureError::io(
            "Pomodoro adjustment invariant failed: target range is not on a character boundary",
        ));
    };
    planner.stage(&day_file, updated.clone())?;
    let before_start = format!(
        "{:02}{:02}",
        range.start_minutes / 60,
        range.start_minutes % 60
    );
    let before_end =
        format!("{:02}{:02}", range.end_minutes / 60, range.end_minutes % 60);
    let after_start = format!(
        "{:02}{:02}",
        range.start_minutes / 60,
        range.start_minutes % 60
    );
    let after_end =
        format!("{:02}{:02}", new_end_minutes / 60, new_end_minutes % 60);
    let new_line = format!(
        "{}{}{}",
        &line_text[..range.start_ch],
        new_range_text,
        &line_text[range.end_ch..]
    );
    let relative_target = day_file
        .strip_prefix(&request.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.clone());
    let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    let event_conflict = if spec.plus {
        let old_start = range.start_minutes as u16;
        let old_end = range.end_minutes as u16;
        let new_end = new_end_minutes;
        detect_event_conflict_with(
            &updated,
            now.date(),
            target_name.as_deref(),
            target_line.saturating_sub(1),
            old_start,
            new_end,
            Some((old_start, old_end)),
            &FitKind::AdjustPlus { old_end },
            Some(&vault),
            Some(relative_target.as_path()),
        )
    } else {
        None
    };
    let summary = PomodoroAdjustSummary {
        direction: if spec.plus { "plus" } else { "minus" },
        requested_units: spec.units,
        requested_minutes,
        delta_minutes: actual_minutes,
        before_start,
        before_end,
        before_duration_minutes: old_duration,
        after_start,
        after_end,
        after_duration_minutes: new_duration,
        pomodoro_line: target_line,
        pomodoro_name: target_name.clone(),
        time_range: new_range_text.clone(),
        clamped: actual_minutes != requested_minutes,
        event_conflict,
    };
    Ok(PlannedCaptureItem {
        result: CaptureItemResult {
            existing_sase_block: None,
            task_edit: None,
            machine: None,
            inferred_route: None,
            snooze: None,
            note_pull: None,
            record_note: None,
            notebook: None,
            requirements: Vec::new(),
            task_theme: None,
            type_relocation: None,
            ok: true,
            dry_run: request.dry_run,
            routed: false,
            route: None,
            route_label: String::new(),
            relative_target: relative_target.to_string_lossy().into_owned(),
            target: day_file.display().to_string(),
            text: spec.raw.clone(),
            task_line: new_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created: date_string(today),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Toggled,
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
            pomodoro_name: target_name.clone(),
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
            pomodoro_adjust: Some(summary),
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
            toggle_task_description: None,
            r#ref: None,
            gmail: Vec::new(),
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
        },
        clip_plans: Vec::new(),
        pomodoro_refs: vec![PomodoroBlockRef::at(
            PomodoroBlockRole::Adjusted,
            target_line.saturating_sub(1),
            target_line.saturating_sub(1),
        )],
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

pub(super) fn plan_pomodoro_shift_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    spec: PomodoroShiftSpec,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
) -> Result<PlannedCaptureItem, CaptureError> {
    reject_pomodoro_shift_conflicts(&parsed, request)?;
    let session = select_running_session(request, planner, "shift")?;
    let day_file = session.day_file;
    let staged = session.staged;
    let target_line = session.line;
    let target_name = session.name;
    let segment_start = session.segment_start;
    let line_text = session.line_text;
    let range = session.range;
    let duration = adjustment_duration_minutes(&line_text, &range)
        .unwrap_or_else(|| {
            normalize_minutes(
                range.end_minutes as i64 - range.start_minutes as i64,
            )
        });
    let units_delta = spec.units.checked_mul(5).ok_or_else(|| {
        CaptureError::usage(
            "Pomodoro shift is too large; use a smaller unit count",
        )
    })?;
    let delta_minutes: i64 = if spec.later {
        units_delta.try_into().map_err(|_| {
            CaptureError::usage(
                "Pomodoro shift is too large; use a smaller unit count",
            )
        })?
    } else {
        -(i64::try_from(units_delta).map_err(|_| {
            CaptureError::usage(
                "Pomodoro shift is too large; use a smaller unit count",
            )
        })?)
    };
    let new_start_minutes =
        (((range.start_minutes as i64 + delta_minutes) % 1440 + 1440) % 1440)
            as u64;
    let new_end_minutes = (((range.end_minutes as i64 + delta_minutes) % 1440
        + 1440)
        % 1440) as u64;
    let new_range_text = format_adjusted_range(
        new_start_minutes,
        new_end_minutes as u16,
        duration,
        &range.metadata,
    );
    let Some(updated) =
        splice_adjusted_range(&staged, segment_start, &range, &new_range_text)
    else {
        return Err(CaptureError::io(
            "Pomodoro shift invariant failed: target range is not on a character boundary",
        ));
    };
    planner.stage(&day_file, updated.clone())?;
    let before_start = format!(
        "{:02}{:02}",
        range.start_minutes / 60,
        range.start_minutes % 60
    );
    let before_end =
        format!("{:02}{:02}", range.end_minutes / 60, range.end_minutes % 60);
    let after_start =
        format!("{:02}{:02}", new_start_minutes / 60, new_start_minutes % 60);
    let after_end =
        format!("{:02}{:02}", new_end_minutes / 60, new_end_minutes % 60);
    let new_line = format!(
        "{}{}{}",
        &line_text[..range.start_ch],
        new_range_text,
        &line_text[range.end_ch..]
    );
    let relative_target = day_file
        .strip_prefix(&request.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.clone());
    let old_start = range.start_minutes as u16;
    let old_end = range.end_minutes as u16;
    let new_start = new_start_minutes as u16;
    let new_end = new_end_minutes as u16;
    let fit = if spec.later {
        FitKind::ShiftLater { old_end }
    } else {
        FitKind::ShiftEarlier { old_start }
    };
    let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    let event_conflict = detect_event_conflict_with(
        &updated,
        now.date(),
        target_name.as_deref(),
        target_line.saturating_sub(1),
        new_start,
        new_end,
        Some((old_start, old_end)),
        &fit,
        Some(&vault),
        Some(relative_target.as_path()),
    );
    let summary = PomodoroShiftSummary {
        direction: if spec.later { "later" } else { "earlier" },
        requested_units: spec.units,
        delta_minutes,
        before_start,
        before_end,
        after_start,
        after_end,
        duration_minutes: duration,
        pomodoro_line: target_line,
        pomodoro_name: target_name.clone(),
        time_range: new_range_text.clone(),
        event_conflict,
    };
    Ok(PlannedCaptureItem {
        result: CaptureItemResult {
            existing_sase_block: None,
            task_edit: None,
            machine: None,
            inferred_route: None,
            snooze: None,
            note_pull: None,
            record_note: None,
            notebook: None,
            requirements: Vec::new(),
            task_theme: None,
            type_relocation: None,
            ok: true,
            dry_run: request.dry_run,
            routed: false,
            route: None,
            route_label: String::new(),
            relative_target: relative_target.to_string_lossy().into_owned(),
            target: day_file.display().to_string(),
            text: spec.raw.clone(),
            task_line: new_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created: date_string(today),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Toggled,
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
            pomodoro_name: target_name.clone(),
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
            pomodoro_shift: Some(summary),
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
            toggle_task_description: None,
            r#ref: None,
            gmail: Vec::new(),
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
        },
        clip_plans: Vec::new(),
        pomodoro_refs: vec![PomodoroBlockRef::at(
            PomodoroBlockRole::Shifted,
            target_line.saturating_sub(1),
            target_line.saturating_sub(1),
        )],
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

#[derive(Debug, Clone)]
pub(crate) struct AdjustRange {
    pub(crate) start_ch: usize,
    pub(crate) end_ch: usize,
    pub(crate) start_minutes: u64,
    pub(crate) end_minutes: u64,
    pub(crate) metadata: String,
}

pub(crate) fn parse_adjustment_range(line: &str) -> Option<AdjustRange> {
    let bytes = line.as_bytes();
    let mut search = 0;
    while let Some(relative_open) = line[search..].find('(') {
        let open = search + relative_open;
        let relative_close = line[open..].find(')')?;
        let close = open + relative_close;
        if let Some(range) = parse_adjustment_inner(line, open, close) {
            return Some(range);
        }
        search = close + 1;
        if search >= bytes.len() {
            break;
        }
    }
    None
}

pub(super) fn parse_adjustment_inner(
    line: &str,
    open: usize,
    close: usize,
) -> Option<AdjustRange> {
    let inner = &line[open + 1..close];
    let (inner, bold) = match inner.strip_prefix("**") {
        Some(rest) => (rest, true),
        None => (inner, false),
    };
    let (start_minutes, start_len) = parse_adjustment_time(inner)?;
    let mut rest = &inner[start_len..];
    rest = rest.trim_start_matches([' ', '\t']);
    rest = rest.strip_prefix('-')?;
    rest = rest.trim_start_matches([' ', '\t']);
    let (end_minutes, end_len) = parse_adjustment_time(rest)?;
    rest = &rest[end_len..];
    if bold {
        rest = rest.strip_prefix("**")?;
    } else if rest.starts_with("**") {
        return None;
    }
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let start_ch = open;
    let end_ch = close + 1;
    Some(AdjustRange {
        start_ch,
        end_ch,
        start_minutes,
        end_minutes,
        metadata: rest.to_string(),
    })
}

pub(super) fn parse_adjustment_time(text: &str) -> Option<(u64, usize)> {
    let bytes = text.as_bytes();
    if bytes.len() >= 5
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b':'
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
    {
        let hour = ((bytes[0] - b'0') as u64) * 10 + (bytes[1] - b'0') as u64;
        let minute = ((bytes[3] - b'0') as u64) * 10 + (bytes[4] - b'0') as u64;
        if hour > 23 || minute > 59 {
            return None;
        }
        return Some((hour * 60 + minute, 5));
    }
    if bytes.len() >= 4
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2].is_ascii_digit()
        && bytes[3].is_ascii_digit()
    {
        let hour = ((bytes[0] - b'0') as u64) * 10 + (bytes[1] - b'0') as u64;
        let minute = ((bytes[2] - b'0') as u64) * 10 + (bytes[3] - b'0') as u64;
        if hour > 23 || minute > 59 {
            return None;
        }
        return Some((hour * 60 + minute, 4));
    }
    None
}

pub(crate) fn adjustment_duration_minutes(
    line: &str,
    range: &AdjustRange,
) -> Option<u64> {
    duration_from_range_text(&line[range.start_ch..range.end_ch])
}

pub(crate) fn adjustment_duration_for_range(range: &AdjustRange) -> u64 {
    duration_from_range_text(&range.metadata).unwrap_or_else(|| {
        normalize_minutes(range.end_minutes as i64 - range.start_minutes as i64)
    })
}

/// Which clock a timed ledger row belongs to. Bare historical spans are
/// off-clock and use their span as the recorded minutes until rewritten.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SessionClock {
    Worked {
        minutes: u64,
    },
    OffClock {
        minutes: u64,
        stamped: bool,
    },
    #[default]
    Placeholder,
}

/// Diagnostic for the explicit clock metadata on a ledger row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ClockStamp {
    Keyed,
    #[default]
    Bare,
    Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClockKind {
    Worked,
    OffClock,
}

pub(crate) fn clock_stamp(ledger_line: &str) -> ClockStamp {
    let metadata = parse_adjustment_range(ledger_line)
        .map(|range| range.metadata)
        .unwrap_or_default();
    let has_worked = duration_field_raw(&metadata, "t").is_some();
    let has_off_clock = duration_field_raw(&metadata, "off").is_some();
    match (has_worked, has_off_clock) {
        (true, true) => ClockStamp::Conflict,
        (true, false) | (false, true) => ClockStamp::Keyed,
        (false, false) if legacy_stopwatch_value(&metadata).is_some() => {
            ClockStamp::Keyed
        }
        (false, false) => ClockStamp::Bare,
    }
}

pub(crate) fn session_clock(ledger_line: &str) -> SessionClock {
    let Some(range) = parse_adjustment_range(ledger_line) else {
        return SessionClock::Placeholder;
    };
    let span_minutes = normalize_minutes(
        range.end_minutes as i64 - range.start_minutes as i64,
    );
    let metadata = range.metadata.as_str();
    let worked_value = duration_field_raw(metadata, "t");
    let off_clock_value = duration_field_raw(metadata, "off");
    let worked_minutes = worked_value
        .as_deref()
        .and_then(parse_adjustment_duration)
        .or_else(|| {
            legacy_stopwatch_value(metadata)
                .and_then(|value| parse_adjustment_duration(&value))
        });
    let off_clock_minutes = off_clock_value
        .as_deref()
        .and_then(parse_adjustment_duration);

    if worked_value.is_some() {
        return SessionClock::Worked {
            minutes: worked_minutes.unwrap_or(span_minutes),
        };
    }
    if off_clock_value.is_some() {
        return SessionClock::OffClock {
            minutes: off_clock_minutes.unwrap_or(span_minutes),
            stamped: true,
        };
    }
    if let Some(minutes) = worked_minutes {
        return SessionClock::Worked { minutes };
    }
    SessionClock::OffClock {
        minutes: span_minutes,
        stamped: false,
    }
}

pub(crate) fn duration_from_range_text(range_text: &str) -> Option<u64> {
    if let Some(value) = duration_field_value(range_text)
        && let Some(minutes) = parse_adjustment_duration(&value)
    {
        return Some(minutes);
    }
    if let Some(value) = off_clock_duration_field_value(range_text)
        && let Some(minutes) = parse_adjustment_duration(&value)
    {
        return Some(minutes);
    }
    if let Some(value) = legacy_stopwatch_value(range_text)
        && let Some(minutes) = parse_adjustment_duration(&value)
    {
        return Some(minutes);
    }
    None
}

pub(super) fn duration_field_value(range_text: &str) -> Option<String> {
    duration_field_raw(range_text, "t")
}

pub(super) fn off_clock_duration_field_value(
    range_text: &str,
) -> Option<String> {
    duration_field_raw(range_text, "off")
}

fn duration_field_raw(range_text: &str, key: &str) -> Option<String> {
    let needle = format!("[{key}::");
    let lower = range_text.to_ascii_lowercase();
    let relative = lower.find(&needle)?;
    let open = relative;
    let after = open + needle.len();
    let relative_close = range_text[after..].find(']')?;
    let close = after + relative_close;
    Some(range_text[after..close].to_string())
}

pub(super) fn legacy_stopwatch_value(range_text: &str) -> Option<String> {
    let stopwatch = '\u{23F1}';
    let mut search = 0;
    while let Some(relative) = range_text[search..].find(stopwatch) {
        let mut index = search + relative + stopwatch.len_utf8();
        if range_text[index..].starts_with('\u{FE0F}') {
            index += '\u{FE0F}'.len_utf8();
        }
        while range_text[index..].starts_with([' ', '\t']) {
            index += 1;
        }
        let rest = &range_text[index..];
        if let Some((value, _)) = parse_stopwatch_duration_prefix(rest) {
            return Some(value);
        }
        search = index.max(search + relative + 1);
        if search >= range_text.len() {
            break;
        }
    }
    None
}

pub(super) fn parse_stopwatch_duration_prefix(
    text: &str,
) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut hours: Option<u64> = None;
    let mut minutes: Option<u64> = None;
    let start = 0;
    let mut digits_start: Option<usize> = None;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        if digits_start.is_none() {
            digits_start = Some(index);
        }
        index += 1;
    }
    if let Some(begin) = digits_start {
        let number = text[begin..index].parse::<u64>().ok()?;
        let saved = index;
        while index < bytes.len() && matches!(bytes[index], b' ' | b'\t') {
            index += 1;
        }
        if index < bytes.len() && (bytes[index] == b'h' || bytes[index] == b'H')
        {
            hours = Some(number);
            index += 1;
            while index < bytes.len() && matches!(bytes[index], b' ' | b'\t') {
                index += 1;
            }
            let mut second_start: Option<usize> = None;
            let mut second_end = index;
            while second_end < bytes.len() && bytes[second_end].is_ascii_digit()
            {
                if second_start.is_none() {
                    second_start = Some(second_end);
                }
                second_end += 1;
            }
            if let Some(begin) = second_start {
                let mut probe = second_end;
                while probe < bytes.len()
                    && matches!(bytes[probe], b' ' | b'\t')
                {
                    probe += 1;
                }
                if probe < bytes.len()
                    && (bytes[probe] == b'm' || bytes[probe] == b'M')
                {
                    let second = text[begin..second_end].parse::<u64>().ok()?;
                    minutes = Some(second);
                    index = probe + 1;
                }
            }
        } else if index < bytes.len()
            && (bytes[index] == b'm' || bytes[index] == b'M')
        {
            minutes = Some(number);
            index += 1;
        } else {
            index = saved;
        }
    }
    match (hours, minutes) {
        (Some(h), Some(m)) => h
            .checked_mul(60)?
            .checked_add(m)
            .map(|_total| (text[start..index].to_string(), index)),
        (Some(h), None) => h
            .checked_mul(60)
            .map(|_total| (text[start..index].to_string(), index)),
        (None, Some(_m)) => Some((text[start..index].to_string(), index)),
        (None, None) => None,
    }
}

pub(super) fn parse_adjustment_duration(value: &str) -> Option<u64> {
    let text = value.trim().to_ascii_lowercase();
    if text.is_empty() {
        return None;
    }
    if let Some(number) = text.strip_suffix('m').and_then(|core| {
        let core = core.trim_end();
        (!core.is_empty() && core.bytes().all(|byte| byte.is_ascii_digit()))
            .then_some(core)
    }) {
        // Distinguish `30m` from `1h 30m`: the latter contains `h`.
        if !text.contains('h') {
            return number.parse::<u64>().ok();
        }
    }
    let (hours_part, minutes_part) = match text.split_once('h') {
        Some((hours, rest)) => (Some(hours), Some(rest)),
        None => (None, Some(text.as_str())),
    };
    let hours = match hours_part {
        Some(part) => {
            let part = part.trim();
            if part.is_empty() {
                0
            } else if part.bytes().all(|byte| byte.is_ascii_digit()) {
                part.parse::<u64>().ok()?
            } else {
                return None;
            }
        }
        None => 0,
    };
    let minutes = match minutes_part {
        Some(part) => {
            let part = part.trim();
            let core = part.strip_suffix('m')?;
            let core = core.trim_end();
            if core.is_empty() {
                return None;
            }
            if !core.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            core.parse::<u64>().ok()?
        }
        None => return None,
    };
    if hours_part.is_none() && minutes_part.is_none() {
        return None;
    }
    if hours == 0 && minutes == 0 && !text.contains(['h', 'm']) {
        return None;
    }
    hours.checked_mul(60)?.checked_add(minutes)
}

pub(super) fn remove_adjustment_duration_metadata(metadata: &str) -> String {
    let without_fields = remove_bracket_duration_fields(metadata);
    let without_legacy = remove_legacy_stopwatch_fields(&without_fields);
    without_legacy
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn remove_bracket_duration_fields(metadata: &str) -> String {
    let mut output = String::with_capacity(metadata.len());
    let mut index = 0;
    let lower = metadata.to_ascii_lowercase();
    while index < metadata.len() {
        let t_relative = lower[index..].find("[t::");
        let off_relative = lower[index..].find("[off::");
        if let Some(relative) =
            [t_relative, off_relative].into_iter().flatten().min()
        {
            let open = index + relative;
            output.push_str(&metadata[index..open]);
            let key_width = if lower[open..].starts_with("[off::") {
                "[off::".len()
            } else {
                "[t::".len()
            };
            let after = open + key_width;
            if let Some(relative_close) = metadata[after..].find(']') {
                index = after + relative_close + 1;
                continue;
            }
            output.push_str(&metadata[open..]);
            break;
        }
        output.push_str(&metadata[index..]);
        break;
    }
    output
}

pub(super) fn remove_legacy_stopwatch_fields(metadata: &str) -> String {
    let stopwatch = '\u{23F1}';
    let mut output = String::new();
    let mut index = 0;
    while index < metadata.len() {
        if let Some(relative) = metadata[index..].find(stopwatch) {
            let open = index + relative;
            output.push_str(&metadata[index..open]);
            let mut cursor = open + stopwatch.len_utf8();
            if metadata[cursor..].starts_with('\u{FE0F}') {
                cursor += '\u{FE0F}'.len_utf8();
            }
            let probe_start = cursor;
            while cursor < metadata.len()
                && metadata[cursor..].starts_with([' ', '\t'])
            {
                cursor += 1;
            }
            if let Some((_, length)) =
                parse_stopwatch_duration_prefix(&metadata[cursor..])
            {
                index = cursor + length;
                continue;
            }
            output.push_str(&metadata[open..probe_start.max(open + 1)]);
            index = probe_start.max(open + 1);
            continue;
        }
        output.push_str(&metadata[index..]);
        break;
    }
    output
}

pub(crate) fn format_adjusted_range(
    start_minutes: u64,
    end_minutes: u16,
    duration_minutes: u64,
    metadata: &str,
) -> String {
    let start = format!("{:02}{:02}", start_minutes / 60, start_minutes % 60);
    let end = format!("{:02}{:02}", end_minutes / 60, end_minutes % 60);
    let has_t = duration_field_raw(metadata, "t").is_some();
    let has_off = duration_field_raw(metadata, "off").is_some();
    let legacy_worked = legacy_stopwatch_value(metadata).is_some();
    let key = if has_t {
        "t"
    } else if has_off {
        "off"
    } else if legacy_worked {
        "t"
    } else {
        // The off-clock key is canonical for old bare spans and conflicts
        // have already selected the worked key above.
        "off"
    };
    let rest = remove_adjustment_duration_metadata(metadata);
    if rest.is_empty() {
        format!("(**{start}-{end}** [{key}:: {duration_minutes}m])")
    } else {
        format!("(**{start}-{end}** [{key}:: {duration_minutes}m] {rest})")
    }
}

pub(crate) fn normalize_minutes(value: i64) -> u64 {
    value.rem_euclid(1440) as u64
}

/// UTF-8-safe splice of a rewritten session range into staged daily text.
/// `segment_start` is the byte offset of the running headline within
/// `staged`, exactly as `select_running_session` computes it. Returns
/// `None` when the range is not on a character boundary, preserving every
/// surrounding byte and line ending.
pub(crate) fn splice_adjusted_range(
    staged: &str,
    segment_start: usize,
    range: &AdjustRange,
    new_range_text: &str,
) -> Option<String> {
    let global_start = segment_start.checked_add(range.start_ch)?;
    let global_end = segment_start.checked_add(range.end_ch)?;
    if !staged.is_char_boundary(global_start)
        || !staged.is_char_boundary(global_end)
    {
        return None;
    }
    let mut updated =
        String::with_capacity(staged.len() + new_range_text.len());
    updated.push_str(&staged[..global_start]);
    updated.push_str(new_range_text);
    updated.push_str(&staged[global_end..]);
    Some(updated)
}

/// Move a parenthesized session ledger between clocks, preserving its
/// recorded minutes and other metadata. A bare row takes its span as minutes.
pub(crate) fn set_ledger_clock(ledger: &str, clock: ClockKind) -> String {
    let Some(range) = parse_adjustment_range(ledger) else {
        return ledger.to_string();
    };
    let current = session_clock(ledger);
    if matches!(
        (current, clock),
        (SessionClock::Worked { .. }, ClockKind::Worked)
            | (
                SessionClock::OffClock { stamped: true, .. },
                ClockKind::OffClock
            )
    ) && clock_stamp(ledger) != ClockStamp::Conflict
    {
        return ledger.to_string();
    }
    let rest = remove_adjustment_duration_metadata(&range.metadata);
    let (start, end) = (range.start_minutes, range.end_minutes);
    let duration = match current {
        SessionClock::Worked { minutes }
        | SessionClock::OffClock { minutes, .. } => minutes,
        SessionClock::Placeholder => {
            normalize_minutes(end as i64 - start as i64)
        }
    };
    let end_minutes = u16::try_from(end).unwrap_or(0);
    let key = match clock {
        ClockKind::Worked => "t",
        ClockKind::OffClock => "off",
    };
    let metadata = format!("[{key}:: {duration}m] {rest}");
    let formatted = format_adjusted_range(
        start,
        end_minutes,
        duration,
        metadata.trim_end(),
    );
    let mut output = String::with_capacity(ledger.len() + 12);
    output.push_str(&ledger[..range.start_ch]);
    output.push_str(&formatted);
    output.push_str(&ledger[range.end_ch..]);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_ledger_clock_moves_the_recorded_duration_between_keys() {
        assert_eq!(
            set_ledger_clock("(**1200-1300** [t:: 60m])", ClockKind::OffClock),
            "(**1200-1300** [off:: 60m])"
        );
        assert_eq!(
            set_ledger_clock("(**1200-1300**)", ClockKind::Worked),
            "(**1200-1300** [t:: 60m])"
        );
        assert_eq!(
            set_ledger_clock(
                "(**1200-1300** [off:: 45m] extra)",
                ClockKind::Worked
            ),
            "(**1200-1300** [t:: 45m] extra)"
        );
        assert_eq!(
            set_ledger_clock("(**2330-0030** extra)", ClockKind::OffClock),
            "(**2330-0030** [off:: 60m] extra)"
        );
        assert_eq!(
            set_ledger_clock(
                "(**1200-1300** [t:: 60m] [off:: 30m])",
                ClockKind::Worked
            ),
            "(**1200-1300** [t:: 60m])"
        );
        assert_eq!(set_ledger_clock("()", ClockKind::Worked), "()");
    }

    #[test]
    fn session_clock_classifies_worked_off_clock_conflict_and_placeholder() {
        assert_eq!(
            session_clock("- [x] (**1100-1130** [t:: 30m]) — MEET"),
            SessionClock::Worked { minutes: 30 }
        );
        assert_eq!(
            session_clock("- [x] (**1200-1300**) — MEET"),
            SessionClock::OffClock {
                minutes: 60,
                stamped: false
            }
        );
        assert_eq!(
            session_clock("- [x] (**1200-1300** [off:: 42m]) — MEET"),
            SessionClock::OffClock {
                minutes: 42,
                stamped: true
            }
        );
        assert_eq!(
            session_clock("- [x] (**1200-1300** [t:: 25m] [off:: 60m]) — MEET"),
            SessionClock::Worked { minutes: 25 }
        );
        assert_eq!(session_clock("- [ ] () — MEET"), SessionClock::Placeholder);
        assert_eq!(
            session_clock("- [x] (**0900-0930** ⏱ 25m) — FOCUS"),
            SessionClock::Worked { minutes: 25 }
        );
        assert_eq!(
            session_clock("(**1200-1300** [off:: 42m] ⏱ 30m)"),
            SessionClock::OffClock {
                minutes: 42,
                stamped: true,
            }
        );
        assert_eq!(clock_stamp("(**1200-1300** [T:: 60m])"), ClockStamp::Keyed);
        assert_eq!(clock_stamp("(**1200-1300** )"), ClockStamp::Bare);
        assert_eq!(
            clock_stamp("(**1200-1300** [t:: 60m] [off:: 60m])"),
            ClockStamp::Conflict
        );
        assert_eq!(
            session_clock("(**1200-1230** [OFF:: 1h 30m])"),
            SessionClock::OffClock {
                minutes: 90,
                stamped: true,
            }
        );
    }

    #[test]
    fn format_adjusted_range_preserves_missing_duration() {
        assert_eq!(
            format_adjusted_range(12 * 60, 13 * 60, 60, ""),
            "(**1200-1300** [off:: 60m])"
        );
        assert_eq!(
            format_adjusted_range(12 * 60, 12 * 60 + 45, 45, " [t:: 60m]"),
            "(**1200-1245** [t:: 45m])"
        );
        assert_eq!(
            format_adjusted_range(9 * 60, 9 * 60 + 55, 55, " extra"),
            "(**0900-0955** [off:: 55m] extra)"
        );
        assert_eq!(
            format_adjusted_range(12 * 60, 13 * 60, 42, " [off:: 42m] ⏱ 30m"),
            "(**1200-1300** [off:: 42m])"
        );
    }
}
