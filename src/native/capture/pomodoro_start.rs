//! Pomodoro start planning and placement.
use super::*;

/// Refuse a user-authored Pomodoro name that is not a configured type.
pub(super) fn refuse_unmintable_pomodoro_name(
    canonical: &str,
    selector: &str,
    is_literal: bool,
    form_prefix: &str,
) -> Result<(), CaptureError> {
    let authored = crate::native::pomodoro_themes::authored_pomodoro_token(
        form_prefix,
        selector,
        is_literal,
    );
    crate::native::pomodoro_themes::require_mintable_name(
        None,
        canonical,
        &authored,
        form_prefix,
        is_literal,
    )
    .map_err(|message| {
        CaptureError::usage_code(
            message,
            crate::native::pomodoro_themes::POMODORO_NAME_NOT_CONFIGURED,
        )
    })
}

/// Composed start token for a suggested existing Pomodoro, with timing
/// glued to bare names and before `#` names.
fn named_start_suggestion(raw: &str, slug: &str) -> String {
    if raw.is_empty() {
        crate::native::capture_language::named_start_token(slug)
    } else if crate::native::capture_language::can_spell_bare(slug) {
        format!("={raw}{slug}")
    } else {
        format!("={raw}#{slug}")
    }
}

pub(super) fn compute_pomodoro_start_range(
    now: chrono::NaiveDateTime,
    spec: &PomodoroStartSpec,
) -> Result<(String, String, u64, String), CaptureError> {
    let duration_minutes = spec.duration_units.checked_mul(5).ok_or_else(|| {
        CaptureError::usage("Pomodoro start suffix is too large; use a smaller duration or offset")
    })?;
    let duration_i64: i64 = duration_minutes.try_into().map_err(|_| {
        CaptureError::usage("Pomodoro start suffix is too large; use a smaller duration or offset")
    })?;
    let start_raw = start_block_minute(now, spec)?;
    if start_raw < 0 {
        return Err(refuse_past_midnight_start(now, spec, start_raw));
    }
    let end_raw = start_raw.checked_add(duration_i64).ok_or_else(|| {
        CaptureError::usage("Pomodoro start suffix is too large; use a smaller duration or offset")
    })?;
    let start_mod = ((start_raw % 1440) + 1440) % 1440;
    let end_mod = ((end_raw % 1440) + 1440) % 1440;
    let start = format!("{:02}{:02}", start_mod / 60, start_mod % 60);
    let end = format!("{:02}{:02}", end_mod / 60, end_mod % 60);
    let time_range = format!("(**{start}-{end}** [t:: {duration_minutes}m])");
    Ok((start, end, duration_minutes, time_range))
}

/// Refuse a start whose rounded block falls before today's midnight.
///
/// `start_raw` is the `ceil5(now - 5·offset + 5·later)` minute from
/// [`start_block_minute`]. A negative value is yesterday's clock misdated
/// into today's ledger, so refuse before any edit with the wrapped `HHMM`
/// and the largest offset that still stays today, derived from the same
/// rounded anchor. Future `+later` starts that cross midnight stay valid.
fn refuse_past_midnight_start(
    now: chrono::NaiveDateTime,
    spec: &PomodoroStartSpec,
    start_raw: i64,
) -> CaptureError {
    use chrono::Timelike;
    let wrapped = start_raw.rem_euclid(1440);
    let start_fmt = format!("{:02}{:02}", wrapped / 60, wrapped % 60);
    let now_minutes = (now.time().hour() * 60 + now.time().minute()) as i64;
    let later_minutes: i64 = spec
        .later_units
        .checked_mul(5)
        .and_then(|value| value.try_into().ok())
        .unwrap_or(i64::MAX);
    let base = now_minutes.saturating_add(later_minutes);
    let max_offset: i64 = if base <= 0 { 0 } else { (base + 4) / 5 };
    let duration_prefix: String = spec
        .raw
        .bytes()
        .take_while(u8::is_ascii_digit)
        .map(|byte| byte as char)
        .collect();
    let suggestion = if max_offset <= 0 {
        format!("={duration_prefix}")
    } else {
        format!("={duration_prefix}-{max_offset}")
    };
    let token = format!("={}", spec.raw);
    if max_offset <= 0 {
        CaptureError::usage(format!(
            "`{token}` timing would start before midnight ({start_fmt}); the offset reaches the previous day — starts must stay today: use `{suggestion}` timing with no offset today (keep any name)"
        ))
    } else {
        CaptureError::usage(format!(
            "`{token}` timing would start before midnight ({start_fmt}); the offset reaches the previous day — starts must stay today: use at most `{suggestion}` timing today (keep any name)"
        ))
    }
}

/// Low-level link/task start used by Pomodoro task and link captures.
/// The fourth tuple element is the block-tracker `before` for the started
/// entry: `At` of the pre-state headline the start moved, or `Created`
/// when the start created its entry.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_pomodoro_start(
    original_day: &str,
    block_link: &str,
    pomodoro_name: Option<&str>,
    pomodoro_name_is_literal: bool,
    spec: &PomodoroStartSpec,
    now: chrono::NaiveDateTime,
    typed: Option<&crate::native::capture_task_toggle::TypedImplicit<'_>>,
    day_relative: &Path,
    vault: Option<&dyn capture_pomodoro_close::CloseVault>,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<
    (String, Placement, PomodoroStartSummary, PomodoroBlockBefore),
    CaptureError,
> {
    let (updated_day, placement, mut summary, before) =
        plan_pomodoro_start_unruled(
            original_day,
            block_link,
            pomodoro_name,
            pomodoro_name_is_literal,
            spec,
            now,
            typed,
        )?;
    // A link start keeps its written span; a MEET start still follows its
    // event run's clock classification.
    let (updated_day, finish) = apply_meet_rule(
        updated_day,
        &MeetStartInput {
            day_relative,
            entry_index: summary.pomodoro_line.saturating_sub(1),
            spec,
            span_rule: SpanRule::Written,
            numbers: None,
            now,
            vault,
            use_event_run: true,
        },
    )?;
    if let Some(finish) = finish {
        warnings.extend(finish.apply(&mut summary));
    }
    attach_start_event_conflict_with(
        &mut summary,
        &updated_day,
        now.date(),
        spec,
        pomodoro_name,
        vault,
        Some(day_relative),
    );
    Ok((updated_day, placement, summary, before))
}

/// [`plan_pomodoro_start`] before the MEET clock rule.
fn plan_pomodoro_start_unruled(
    original_day: &str,
    block_link: &str,
    pomodoro_name: Option<&str>,
    pomodoro_name_is_literal: bool,
    spec: &PomodoroStartSpec,
    now: chrono::NaiveDateTime,
    typed: Option<&crate::native::capture_task_toggle::TypedImplicit<'_>>,
) -> Result<
    (String, Placement, PomodoroStartSummary, PomodoroBlockBefore),
    CaptureError,
> {
    let (start, end, duration_minutes, time_range) =
        compute_pomodoro_start_range(now, spec)?;
    let lines = line_spans(original_day);
    let line_text = lines.iter().map(|line| line.text).collect::<Vec<_>>();
    let section =
        pomodoro::pomodoros_section_range(&line_text).ok_or_else(|| {
            CaptureError::io("Bob daily note has no Pomodoros section")
        })?;
    let scan = capture_pomodoros::scan(original_day);
    if !scan.has_section {
        return Err(CaptureError::io(
            "Bob daily note has no Pomodoros section",
        ));
    }
    if scan.entries.iter().any(|entry| {
        entry.state == capture_pomodoros::PomodoroState::Open
            && entry.time_range.is_some()
    }) {
        return Err(CaptureError::io(
            "Bob daily note has an active timed Pomodoro; finish the current Pomodoro first (close it with `x`)",
        ));
    }
    if let Some(selector) = pomodoro_name {
        match capture_pomodoros::select_capture_name(
            &scan,
            selector,
            pomodoro_name_is_literal,
        ) {
            capture_pomodoros::NamedSelection::Found(entry) => {
                if !(entry.state == capture_pomodoros::PomodoroState::Open
                    && entry.placeholder
                    && entry.time_range.is_none())
                {
                    return Err(CaptureError::io(format!(
                        "selected Pomodoro `#{}` is not an untimed open placeholder; finish the current Pomodoro first or choose an untimed placeholder",
                        entry.slug
                    )));
                }
                let index = entry.line.checked_sub(1).ok_or_else(|| {
                    CaptureError::io("Pomodoro capture invariant failed: named entry has no line")
                })?;
                let (started_day, moved_index) = start_existing_pomodoro_entry(
                    original_day,
                    index,
                    &time_range,
                )?;
                let (updated_day, placement) = append_pomodoro_child_link(
                    &started_day,
                    moved_index,
                    &section,
                    block_link,
                )?;
                let resolved_name = started_day
                    .lines()
                    .nth(moved_index)
                    .and_then(|_| {
                        capture_pomodoros::scan(&started_day)
                            .entries
                            .iter()
                            .find(|candidate| candidate.line == moved_index + 1)
                            .and_then(|candidate| candidate.name.clone())
                    })
                    .or_else(|| {
                        scan.entries
                            .iter()
                            .find(|candidate| candidate.line == entry.line)
                            .and_then(|candidate| candidate.name.clone())
                    });
                return Ok((
                    updated_day,
                    placement,
                    PomodoroStartSummary {
                        start,
                        end,
                        duration_minutes,
                        offset_units: spec.offset_units,
                        later_units: spec.later_units,
                        pomodoro_name: resolved_name,
                        pomodoro_line: moved_index + 1,
                        created_pomodoro: false,
                        time_range,
                        tasks: None,
                        drop: Vec::new(),
                        dropped: Vec::new(),
                        r#override: None,
                        tracked: true,
                        off_clock: false,
                        clock_note: None,
                        event_run: None,
                        default_fit: None,
                        event_conflict: None,
                        event_in_progress: None,
                    },
                    PomodoroBlockBefore::At(index),
                ));
            }
            capture_pomodoros::NamedSelection::CompletedOnly(entry) => {
                // Lossless reuse: a plain selector matching a completed
                // entry reuses its spelling; a literal's canonical name
                // is final.
                let canonical = if pomodoro_name_is_literal {
                    capture_pomodoros::canonicalize_exact_name(selector)
                } else {
                    entry.name.clone().or_else(|| {
                        capture_pomodoros::canonicalize_pomodoro_name(selector)
                    })
                }
                .ok_or_else(|| {
                    CaptureError::usage(capture_pomodoros::POMODORO_NAME_USAGE)
                })?;
                refuse_unmintable_pomodoro_name(
                    &canonical,
                    selector,
                    pomodoro_name_is_literal,
                    "=",
                )?;
                let (updated_day, placement, created_line) =
                    create_started_pomodoro_entry(
                        original_day,
                        &lines,
                        &section,
                        Some(&canonical),
                        &time_range,
                        block_link,
                    )?;
                return Ok((
                    updated_day,
                    placement,
                    PomodoroStartSummary {
                        start,
                        end,
                        duration_minutes,
                        offset_units: spec.offset_units,
                        later_units: spec.later_units,
                        pomodoro_name: Some(canonical),
                        pomodoro_line: created_line + 1,
                        created_pomodoro: true,
                        time_range,
                        tasks: None,
                        drop: Vec::new(),
                        dropped: Vec::new(),
                        r#override: None,
                        tracked: true,
                        off_clock: false,
                        clock_note: None,
                        event_run: None,
                        default_fit: None,
                        event_conflict: None,
                        event_in_progress: None,
                    },
                    PomodoroBlockBefore::Created,
                ));
            }
            capture_pomodoros::NamedSelection::Missing { .. } => {
                let canonical = if pomodoro_name_is_literal {
                    capture_pomodoros::canonicalize_exact_name(selector)
                } else {
                    capture_pomodoros::canonicalize_pomodoro_name(selector)
                }
                .ok_or_else(|| {
                    CaptureError::usage(capture_pomodoros::POMODORO_NAME_USAGE)
                })?;
                refuse_unmintable_pomodoro_name(
                    &canonical,
                    selector,
                    pomodoro_name_is_literal,
                    "=",
                )?;
                let (updated_day, placement, created_line) =
                    create_started_pomodoro_entry(
                        original_day,
                        &lines,
                        &section,
                        Some(&canonical),
                        &time_range,
                        block_link,
                    )?;
                return Ok((
                    updated_day,
                    placement,
                    PomodoroStartSummary {
                        start,
                        end,
                        duration_minutes,
                        offset_units: spec.offset_units,
                        later_units: spec.later_units,
                        pomodoro_name: Some(canonical),
                        pomodoro_line: created_line + 1,
                        created_pomodoro: true,
                        time_range,
                        tasks: None,
                        drop: Vec::new(),
                        dropped: Vec::new(),
                        r#override: None,
                        tracked: true,
                        off_clock: false,
                        clock_note: None,
                        event_run: None,
                        default_fit: None,
                        event_conflict: None,
                        event_in_progress: None,
                    },
                    PomodoroBlockBefore::Created,
                ));
            }
        }
    }
    if let Some(resolved) = typed {
        return plan_typed_pomodoro_start(
            original_day,
            block_link,
            &lines,
            &section,
            &scan,
            &time_range,
            start,
            end,
            duration_minutes,
            spec.offset_units,
            spec.later_units,
            resolved,
        );
    }
    if let Some(entry) = capture_pomodoros::next_future_pomodoro(&scan) {
        let index = entry.line.checked_sub(1).ok_or_else(|| {
            CaptureError::io("Pomodoro capture invariant failed: placeholder entry has no line")
        })?;
        if line_text
            .get(index)
            .is_some_and(|text| pomodoro::completed_ledger_task(text).is_some())
        {
            return Err(CaptureError::io(
                "selected Pomodoro is not an untimed open placeholder",
            ));
        }
        let (started_day, moved_index) =
            start_existing_pomodoro_entry(original_day, index, &time_range)?;
        let (updated_day, placement) = append_pomodoro_child_link(
            &started_day,
            moved_index,
            &section,
            block_link,
        )?;
        let resolved_name = capture_pomodoros::scan(&started_day)
            .entries
            .iter()
            .find(|candidate| candidate.line == moved_index + 1)
            .and_then(|candidate| candidate.name.clone())
            .or_else(|| {
                scan.entries
                    .iter()
                    .find(|candidate| candidate.line == entry.line)
                    .and_then(|candidate| candidate.name.clone())
            });
        return Ok((
            updated_day,
            placement,
            PomodoroStartSummary {
                start,
                end,
                duration_minutes,
                offset_units: spec.offset_units,
                later_units: spec.later_units,
                pomodoro_name: resolved_name,
                pomodoro_line: moved_index + 1,
                created_pomodoro: false,
                time_range,
                tasks: None,
                drop: Vec::new(),
                dropped: Vec::new(),
                r#override: None,
                tracked: true,
                off_clock: false,
                clock_note: None,
                event_run: None,
                default_fit: None,
                event_conflict: None,
                event_in_progress: None,
            },
            PomodoroBlockBefore::At(index),
        ));
    }
    let (updated_day, placement, created_line) = create_started_pomodoro_entry(
        original_day,
        &lines,
        &section,
        None,
        &time_range,
        block_link,
    )?;
    Ok((
        updated_day,
        placement,
        PomodoroStartSummary {
            start,
            end,
            duration_minutes,
            offset_units: spec.offset_units,
            later_units: spec.later_units,
            pomodoro_name: None,
            pomodoro_line: created_line + 1,
            created_pomodoro: true,
            time_range,
            tasks: None,
            drop: Vec::new(),
            dropped: Vec::new(),
            r#override: None,
            tracked: true,
            off_clock: false,
            clock_note: None,
            event_run: None,
            default_fit: None,
            event_conflict: None,
            event_in_progress: None,
        },
        PomodoroBlockBefore::Created,
    ))
}

/// D7 typed variant of the unnamed branch of [`plan_pomodoro_start`]: start
/// the first untimed open entry `place(T)` would choose, else create a
/// started `— T` entry. The timed-entry guard above already ran, so every
/// open entry here is untimed; a queued task still starts its own queue
/// through the caller's queue arm.
#[allow(clippy::too_many_arguments)]
fn plan_typed_pomodoro_start(
    original_day: &str,
    block_link: &str,
    lines: &[LineSpan<'_>],
    section: &std::ops::Range<usize>,
    scan: &capture_pomodoros::PomodoroScan,
    time_range: &str,
    start: String,
    end: String,
    duration_minutes: u64,
    offset_units: u64,
    later_units: u64,
    typed: &crate::native::capture_task_toggle::TypedImplicit<'_>,
) -> Result<
    (String, Placement, PomodoroStartSummary, PomodoroBlockBefore),
    CaptureError,
> {
    use crate::native::capture_task_toggle::{
        select_typed_implicit_entry, TypedImplicitOutcome,
    };
    let outcome = select_typed_implicit_entry(scan, typed)
        .map_err(typed_implicit_error)?;
    match outcome {
        TypedImplicitOutcome::Entry(index) => {
            let (started_day, moved_index) =
                start_existing_pomodoro_entry(original_day, index, time_range)?;
            let (updated_day, placement) = append_pomodoro_child_link(
                &started_day,
                moved_index,
                section,
                block_link,
            )?;
            let resolved_name = capture_pomodoros::scan(&started_day)
                .entries
                .iter()
                .find(|candidate| candidate.line == moved_index + 1)
                .and_then(|candidate| candidate.name.clone());
            Ok((
                updated_day,
                placement,
                PomodoroStartSummary {
                    start,
                    end,
                    duration_minutes,
                    offset_units,
                    later_units,
                    pomodoro_name: resolved_name,
                    pomodoro_line: moved_index + 1,
                    created_pomodoro: false,
                    time_range: time_range.to_string(),
                    tasks: None,
                    drop: Vec::new(),
                    dropped: Vec::new(),
                    r#override: None,
                    tracked: true,
                    off_clock: false,
                    clock_note: None,
                    event_run: None,
                    default_fit: None,
                    event_conflict: None,
                    event_in_progress: None,
                },
                PomodoroBlockBefore::At(index),
            ))
        }
        TypedImplicitOutcome::Create { name } => {
            let (updated_day, placement, created_line) =
                create_started_pomodoro_entry(
                    original_day,
                    lines,
                    section,
                    Some(&name),
                    time_range,
                    block_link,
                )?;
            Ok((
                updated_day,
                placement,
                PomodoroStartSummary {
                    start,
                    end,
                    duration_minutes,
                    offset_units,
                    later_units,
                    pomodoro_name: Some(name),
                    pomodoro_line: created_line + 1,
                    created_pomodoro: true,
                    time_range: time_range.to_string(),
                    tasks: None,
                    drop: Vec::new(),
                    dropped: Vec::new(),
                    r#override: None,
                    tracked: true,
                    off_clock: false,
                    clock_note: None,
                    event_run: None,
                    default_fit: None,
                    event_conflict: None,
                    event_in_progress: None,
                },
                PomodoroBlockBefore::Created,
            ))
        }
    }
}

pub(super) fn replace_placeholder_range(
    contents: &str,
    line_index: usize,
    time_range: &str,
) -> Result<(String, Placement), CaptureError> {
    let lines = line_spans(contents);
    let line = lines.get(line_index).ok_or_else(|| {
        CaptureError::io("Pomodoro capture invariant failed: placeholder line is out of range")
    })?;
    let line_start = if line_index == 0 {
        0
    } else {
        lines[line_index - 1].end
    };
    let text = line.text;
    let open_offset = text.find('(').ok_or_else(|| {
        CaptureError::io("selected Pomodoro is not an untimed open placeholder")
    })?;
    let after_open = open_offset + 1;
    let mut close_offset = None;
    for (offset, character) in text[after_open..].char_indices() {
        if character == ')' {
            close_offset = Some(after_open + offset);
            break;
        }
        if !matches!(character, ' ' | '\t') {
            return Err(CaptureError::io(
                "selected Pomodoro is not an untimed open placeholder",
            ));
        }
    }
    let close_offset = close_offset.ok_or_else(|| {
        CaptureError::io("selected Pomodoro is not an untimed open placeholder")
    })?;
    let global_open = line_start + open_offset;
    let global_close = line_start + close_offset + 1;
    if !contents[global_open..global_close]
        .chars()
        .all(|character| matches!(character, '(' | ')' | ' ' | '\t'))
    {
        return Err(CaptureError::io(
            "selected Pomodoro is not an untimed open placeholder",
        ));
    }
    let mut updated = String::with_capacity(contents.len() + time_range.len());
    updated.push_str(&contents[..global_open]);
    updated.push_str(time_range);
    updated.push_str(&contents[global_close..]);
    Ok((updated, Placement::Inserted))
}

pub(super) fn append_pomodoro_child_link(
    contents: &str,
    selected: usize,
    section: &std::ops::Range<usize>,
    block_link: &str,
) -> Result<(String, Placement), CaptureError> {
    let lines = line_spans(contents);
    let insertion_index = task_block_end(&lines, selected);
    let indentation =
        child_bullet_indentation(&lines, selected + 1, insertion_index)
            .or_else(|| {
                nearby_child_bullet_indentation(
                    &lines,
                    section.start,
                    section.end,
                )
            })
            .unwrap_or_else(|| "  ".to_string());
    let block = format!("- {block_link}");
    let indented_block = block
        .split('\n')
        .map(|line| format!("{indentation}{line}"))
        .collect::<Vec<_>>()
        .join("\n");
    let addition = insertion_text_preserving_line_endings(
        contents,
        insertion_index,
        &indented_block,
    );
    let placement = if insertion_index >= contents.len() {
        Placement::Appended
    } else {
        Placement::Inserted
    };
    Ok((insert_at(contents, insertion_index, &addition), placement))
}

pub(super) fn pomodoro_placement_scan(
    lines: &[LineSpan<'_>],
    section: &std::ops::Range<usize>,
) -> (Vec<usize>, Vec<usize>) {
    let line_text = lines.iter().map(|line| line.text).collect::<Vec<_>>();
    let fenced = super::markdown::fenced_lines(&line_text, section.clone());
    let mut completed = Vec::new();
    let mut opens = Vec::new();
    for index in section.clone() {
        if fenced.contains(&index) {
            continue;
        }
        if is_indented_line(lines[index].text) {
            continue;
        }
        if pomodoro::completed_ledger_task(lines[index].text).is_some() {
            completed.push(index);
        } else if pomodoro::open_ledger_task(lines[index].text).is_some() {
            opens.push(index);
        }
    }
    (completed, opens)
}

pub(super) fn move_started_pomodoro_to_current_slot(
    contents: &str,
    entry_index: usize,
) -> Result<(String, usize), CaptureError> {
    let (updated, moved_index, _) =
        move_started_pomodoro_to_current_slot_tracked(
            contents,
            entry_index,
            &[],
        )?;
    Ok((updated, moved_index))
}

/// Same current-slot move, additionally mapping caller-tracked headline
/// line indices through the move so a swap can keep following the
/// demoted session while the started session's block travels. Headlines
/// inside the moved block ride along; every other headline shifts around
/// the removal and insertion.
pub(super) fn move_started_pomodoro_to_current_slot_tracked(
    contents: &str,
    entry_index: usize,
    tracked: &[usize],
) -> Result<(String, usize, Vec<usize>), CaptureError> {
    let lines = line_spans(contents);
    let line_texts = lines.iter().map(|line| line.text).collect::<Vec<_>>();
    let section =
        pomodoro::pomodoros_section_range(&line_texts).ok_or_else(|| {
            CaptureError::io("Bob daily note has no Pomodoros section")
        })?;
    if entry_index >= lines.len() {
        return Err(CaptureError::io(
            "Pomodoro capture invariant failed: started entry is out of range",
        ));
    }
    let (completed, opens) = pomodoro_placement_scan(&lines, &section);
    if completed.iter().any(|index| *index > entry_index) {
        // A completed entry sits after the started one; fall through to move.
    } else {
        let anchor = completed.last().copied();
        let between = opens.iter().any(|index| {
            *index != entry_index
                && anchor.is_none_or(|anchor| *index > anchor)
                && *index < entry_index
        });
        if !between {
            return Ok((contents.to_string(), entry_index, tracked.to_vec()));
        }
    }
    let anchor = completed.last().copied();
    let first_other_open =
        opens.iter().find(|index| **index != entry_index).copied();
    let slot = new_pomodoro_insertion_index(
        &lines,
        &section,
        anchor,
        first_other_open,
    );
    let block_start = line_start(&lines, entry_index);
    let block_end = task_block_end(&lines, entry_index);
    let block_lines =
        line_index_at_offset(&lines, block_end).saturating_sub(entry_index);
    let (updated, new_index) = splice_block_to_slot(
        contents,
        entry_index,
        block_start,
        block_end,
        slot,
    );
    let mapped = tracked
        .iter()
        .map(|query| {
            map_headline_through_splice(
                entry_index,
                block_lines,
                new_index,
                *query,
            )
        })
        .collect();
    Ok((updated, new_index, mapped))
}

/// Splice the byte range `[block_start, block_end)` to byte `slot`,
/// preserving CRLF and a missing final newline. Returns the updated
/// contents and the block's new headline line index. A slot at either
/// block edge is a no-op returning the input unchanged.
fn splice_block_to_slot(
    contents: &str,
    entry_index: usize,
    block_start: usize,
    block_end: usize,
    slot: usize,
) -> (String, usize) {
    if slot == block_start || slot == block_end {
        return (contents.to_string(), entry_index);
    }
    let block_len = block_end - block_start;
    let block_text = contents[block_start..block_end].to_string();
    let without =
        format!("{}{}", &contents[..block_start], &contents[block_end..]);
    let slot_in_without = if slot <= block_start {
        slot
    } else {
        slot - block_len
    };
    let without_lines = line_spans(&without);
    let new_index = line_index_at_offset(&without_lines, slot_in_without);
    let ending = document_line_ending(contents);
    let has_final_newline = contents.ends_with('\n');
    let updated = if has_final_newline {
        format!(
            "{}{}{}",
            &without[..slot_in_without],
            block_text,
            &without[slot_in_without..]
        )
    } else {
        let block_at_eof = block_end == contents.len();
        let slot_at_eof = slot_in_without == without.len();
        if block_at_eof && !slot_at_eof {
            let mut moved = format!(
                "{}{}{}{}",
                &without[..slot_in_without],
                block_text,
                ending,
                &without[slot_in_without..]
            );
            if let Some(stripped) = moved.strip_suffix(ending) {
                moved = stripped.to_string();
            }
            moved
        } else if !block_at_eof && slot_at_eof {
            let mut moved = format!("{without}{ending}{block_text}");
            if let Some(stripped) = moved.strip_suffix(ending) {
                moved = stripped.to_string();
            }
            moved
        } else {
            format!(
                "{}{}{}",
                &without[..slot_in_without],
                block_text,
                &without[slot_in_without..]
            )
        }
    };
    (updated, new_index)
}

/// Map one pre-move headline line index through a block splice. The
/// block's own headlines ride along to `new_index`; headlines before
/// both the removal and the insertion stay; every other headline shifts
/// around exactly one block length. Line-based only: the splice tail
/// never adds or removes lines, only terminators.
fn map_headline_through_splice(
    block_first: usize,
    block_len: usize,
    new_index: usize,
    query: usize,
) -> usize {
    if query >= block_first && query < block_first + block_len {
        return new_index + (query - block_first);
    }
    let removed_before = if query >= block_first + block_len {
        block_len
    } else {
        0
    };
    let without = query.saturating_sub(removed_before);
    if without >= new_index {
        without + block_len
    } else {
        without
    }
}

pub(super) fn start_existing_pomodoro_entry(
    contents: &str,
    index: usize,
    time_range: &str,
) -> Result<(String, usize), CaptureError> {
    let (started, _) = replace_placeholder_range(contents, index, time_range)?;
    move_started_pomodoro_to_current_slot(&started, index)
}

/// Insert a skipped last-entry continuation headline after the last
/// completed Pomodoro block, with no blank child.
fn insert_skipped_continuation_headline(
    contents: &str,
    headline: &str,
) -> Result<String, CaptureError> {
    let lines = line_spans(contents);
    let line_text = lines.iter().map(|line| line.text).collect::<Vec<_>>();
    let section =
        pomodoro::pomodoros_section_range(&line_text).ok_or_else(|| {
            CaptureError::io("Bob daily note has no Pomodoros section")
        })?;
    let (completed, opens) = pomodoro_placement_scan(&lines, &section);
    let insertion_index = new_pomodoro_insertion_index(
        &lines,
        &section,
        completed.last().copied(),
        opens.first().copied(),
    );
    let addition = insertion_text_preserving_line_endings(
        contents,
        insertion_index,
        headline,
    );
    Ok(insert_at(contents, insertion_index, &addition))
}

pub(super) fn create_started_pomodoro_entry(
    contents: &str,
    lines: &[LineSpan<'_>],
    section: &std::ops::Range<usize>,
    name: Option<&str>,
    time_range: &str,
    block_link: &str,
) -> Result<(String, Placement, usize), CaptureError> {
    let (completed, opens) = pomodoro_placement_scan(lines, section);
    let insertion_index = new_pomodoro_insertion_index(
        lines,
        section,
        completed.last().copied(),
        opens.first().copied(),
    );
    let indentation = completed
        .last()
        .and_then(|index| {
            child_bullet_indentation(
                lines,
                index + 1,
                task_block_end(lines, *index),
            )
        })
        .or_else(|| {
            nearby_child_bullet_indentation(lines, section.start, section.end)
        })
        .unwrap_or_else(|| "  ".to_string());
    let ledger_line = match name {
        Some(resolved) => format!("- [ ] {time_range} — {resolved}"),
        None => format!("- [ ] {time_range}"),
    };
    let indented_block = format!("{indentation}- {block_link}");
    let entry_block = format!("{ledger_line}\n{indented_block}");
    let addition = insertion_text_preserving_line_endings(
        contents,
        insertion_index,
        &entry_block,
    );
    let placement = if insertion_index >= contents.len() {
        Placement::Appended
    } else {
        Placement::Inserted
    };
    let updated = insert_at(contents, insertion_index, &addition);
    let created_line = line_index_at_offset(lines, insertion_index);
    Ok((updated, placement, created_line))
}

pub(super) fn reject_pomodoro_start_conflicts(
    _parsed: &ParsedCaptureText,
    request: &CaptureRequest,
) -> Result<(), CaptureError> {
    if !request.forced_destination_flags.is_empty()
        || request.forced_route.is_some()
        || request.forced_section.is_some()
        || request.forced_sub_bullet_target.is_some()
        || request.forced_drawer.is_some()
        || request.forced_clip.is_some()
    {
        return Err(CaptureError::usage(
            POMODORO_START_FORCED_ERROR.to_string(),
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_pomodoro_start_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    spec: PomodoroStartSpec,
    pomodoro_name: Option<String>,
    pomodoro_name_is_literal: bool,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<PlannedCaptureItem, CaptureError> {
    reject_pomodoro_start_conflicts(&parsed, request)?;
    let (start, end, duration_minutes, time_range) =
        compute_pomodoro_start_range(now, &spec)?;
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let rel = close_day_relative(&request.bob_dir, &day_file);
    if let Some(selector) = pomodoro_name {
        return plan_named_pomodoro_start_item(
            request,
            parsed,
            &spec,
            &selector,
            pomodoro_name_is_literal,
            &start,
            &end,
            duration_minutes,
            &time_range,
            now,
            today,
            planner,
            warnings,
            &day_file,
            &rel,
        );
    }
    if !planner.currently_exists(&day_file)? {
        return Err(CaptureError::io(format!(
            "no future Pomodoro to start: today's daily note `{rel}` does not exist"
        )));
    }
    let mut staged = planner.read_existing(&day_file)?;
    let mut scan = capture_pomodoros::scan(&staged);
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
    if timed_open.len() == 1 {
        let running = timed_open[0];
        return plan_override_restart_item(
            request,
            parsed,
            &spec,
            running,
            &start,
            &end,
            duration_minutes,
            &time_range,
            now,
            today,
            planner,
            warnings,
            &day_file,
        );
    }
    if timed_open.len() > 1 {
        return Err(CaptureError::io(
            "cannot start the next Pomodoro: today's ledger has multiple open timed Pomodoros; finish all but one first",
        ));
    }
    let start_vault =
        SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    // Bare `=` shares its start resolution with the `day_span.start_now`
    // projection: the writer lays down the provisional interval plus the
    // calendar-run rewrite (`bare_start_interval_with` then `apply_meet_rule`
    // with `SpanRule::Calendar`), and `plan.rs` applies the default fit
    // afterwards. The projection's `bare_start_final_interval_with` composes
    // those same three steps (provisional, calendar run with late-join
    // clamp, default fit) so the ribbon promises exactly what `=` finally
    // writes. A missing placeholder still refuses here; the projection keeps
    // the ceil because the gap cost does not depend on which row starts.
    let (start, end, duration_minutes, time_range) = if spec.raw.is_empty() {
        let (raw_start, raw_end) = bare_start_interval_with(
            Path::new(&rel),
            &staged,
            &scan,
            now,
            Some(&start_vault),
        )?;
        let start_mod = raw_start.rem_euclid(1440);
        let end_mod = raw_end.rem_euclid(1440);
        let start_text = format!("{:02}{:02}", start_mod / 60, start_mod % 60);
        let end_text = format!("{:02}{:02}", end_mod / 60, end_mod % 60);
        let duration =
            u64::try_from((raw_end - raw_start).max(0)).unwrap_or(25);
        let range = format!("(**{start_text}-{end_text}** [t:: {duration}m])");
        (start_text, end_text, duration, range)
    } else {
        (start, end, duration_minutes, time_range)
    };
    let missing_placeholder = || {
        CaptureError::io(format!(
            "no future Pomodoro to start: today's ledger (`{rel}`) has no open `- [ ] ()` placeholder (start a new named session with `=<name>`, or a task's session with `^route:block-id=`)"
        ))
    };
    let mut materialized_continuation = false;
    if unnamed_start_target_with(
        Path::new(&rel),
        &staged,
        &scan,
        now,
        &spec,
        Some(&start_vault),
    )
    .is_none()
    {
        let Some(headline) = planner.take_skipped_continuation(&day_file)
        else {
            return Err(missing_placeholder());
        };
        staged = insert_skipped_continuation_headline(&staged, &headline)?;
        planner.stage(&day_file, staged.clone())?;
        scan = capture_pomodoros::scan(&staged);
        materialized_continuation = true;
    }
    let start_vault =
        SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    let Some(entry) = unnamed_start_target_with(
        Path::new(&rel),
        &staged,
        &scan,
        now,
        &spec,
        Some(&start_vault),
    ) else {
        return Err(missing_placeholder());
    };
    let index = entry.line.checked_sub(1).ok_or_else(|| {
        CaptureError::io(
            "Pomodoro capture invariant failed: started entry is out of range",
        )
    })?;
    let entry_name = entry.name.clone();
    // Drops apply after the guards above and before the start rewrite, on
    // the staged pre-image; removals sit after the entry line, so `index`
    // still points at the entry afterwards.
    let token = parsed.body.clone();
    let owner = match entry_name.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => capture_pomodoro_start::StartOwner::Named {
            name: name.to_string(),
        },
        None => capture_pomodoro_start::StartOwner::Next,
    };
    let drop_plan = capture_pomodoro_start::plan_start_drop(
        &staged, index, &spec.drop, &owner, &token,
    )
    .map_err(|error| CaptureError::io(error.to_string()))?;
    let (updated, moved_index) =
        start_existing_pomodoro_entry(&drop_plan.contents, index, &time_range)?;
    let (updated, meet_finish) = {
        let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
        apply_meet_rule(
            updated,
            &MeetStartInput {
                day_relative: Path::new(&rel),
                entry_index: moved_index,
                spec: &spec,
                span_rule: SpanRule::Calendar,
                numbers: Some(&drop_plan.kept),
                now,
                vault: Some(&vault),
                use_event_run: true,
            },
        )?
    };
    let task_line = line_spans(&updated)
        .get(moved_index)
        .map(|line| line.text.to_string())
        .ok_or_else(|| {
            CaptureError::io(
                "Pomodoro capture invariant failed: started entry is out of range",
            )
        })?;
    planner.stage(&day_file, updated)?;
    warnings.extend(drop_plan.warnings.into_iter().map(CaptureWarning::from));
    let relative_target = day_file
        .strip_prefix(&request.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.clone());
    // Queued-task lineup: zip the post-image day file's direct-child Task
    // Links with the kept pre-image numbers and resolve both kept and
    // dropped rows read-only through the batch planner's staged vault view,
    // so a task captured earlier in the same draft resolves.
    let staged_day = planner.read_existing(&day_file)?;
    let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    let (tasks, dropped) = plan_start_rows_json(
        &vault,
        &day_file,
        &staged_day,
        moved_index,
        &drop_plan.kept,
        &drop_plan.dropped,
    );
    let mut drop_list = spec.drop.clone();
    drop_list.sort_unstable();
    let mut summary = PomodoroStartSummary {
        start,
        end,
        duration_minutes,
        offset_units: spec.offset_units,
        later_units: spec.later_units,
        pomodoro_name: entry_name.clone(),
        pomodoro_line: moved_index + 1,
        created_pomodoro: materialized_continuation,
        time_range,
        tasks: Some(tasks),
        drop: drop_list,
        dropped,
        r#override: None,
        tracked: true,
        off_clock: false,
        clock_note: None,
        event_run: None,
        default_fit: None,
        event_conflict: None,
        event_in_progress: None,
    };
    if let Some(finish) = meet_finish {
        warnings.extend(finish.apply(&mut summary));
    }
    attach_start_event_conflict_with(
        &mut summary,
        &staged_day,
        today,
        &spec,
        None,
        Some(&vault),
        Some(relative_target.as_path()),
    );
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
            text: parsed.body.clone(),
            task_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created: date_string(today),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Started,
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
            pomodoro_name: entry_name,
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
            pomodoro_start: Some(summary),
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
        pomodoro_refs: vec![if materialized_continuation {
            PomodoroBlockRef::created(PomodoroBlockRole::Started, moved_index)
        } else {
            PomodoroBlockRef::at(PomodoroBlockRole::Started, index, moved_index)
        }],
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

/// Restart the running session in place with fresh `se<X>` timing.
///
/// Drops apply to R's lineup on the staged pre-image, then R's whole
/// parenthesized session ledger (the span `x0` clears) is spliced to the
/// canonical range, then R moves to the current slot exactly as any start
/// does. Unlike `x0`, a restart never closes a note-bearing session.
#[allow(clippy::too_many_arguments)]
fn plan_override_restart_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    spec: &PomodoroStartSpec,
    running: &capture_pomodoros::PomodoroEntry,
    start: &str,
    end: &str,
    duration_minutes: u64,
    time_range: &str,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    warnings: &mut Vec<CaptureWarning>,
    day_file: &Path,
) -> Result<PlannedCaptureItem, CaptureError> {
    let staged = planner.read_existing(day_file)?;
    let running_line = running.line;
    let running_index = running_line.checked_sub(1).ok_or_else(|| {
        CaptureError::io(
            "Pomodoro capture invariant failed: running entry is out of range",
        )
    })?;
    let running_name = running.name.clone();
    let running_range = running.time_range.clone().unwrap_or_default();
    let running_homes =
        override_running_homes(request, day_file, &staged, running);
    refuse_override_if_requested(
        request,
        &parsed,
        "restart",
        running_name.as_deref(),
        &running_range,
        running_homes.as_ref(),
    )?;
    let overdue = previous_session_is_overdue(&running_range, now, today);
    let (prev_start, prev_end) = running_range
        .split_once('-')
        .map(|(before, after)| (before.to_string(), after.to_string()))
        .unwrap_or_default();
    let previous_duration = previous_range_duration_minutes(&running_range);
    let previous = PomodoroStartPreviousJson {
        pomodoro_name: running_name.clone(),
        pomodoro_line: running_line,
        start: prev_start,
        end: prev_end,
        duration_minutes: previous_duration,
        time_range: running_range,
        overdue,
        homes: running_homes,
    };
    let token = parsed.body.clone();
    let owner = match running_name.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => capture_pomodoro_start::StartOwner::Named {
            name: name.to_string(),
        },
        None => capture_pomodoro_start::StartOwner::Next,
    };
    let drop_plan = capture_pomodoro_start::plan_start_drop(
        &staged,
        running_index,
        &spec.drop,
        &owner,
        &token,
    )
    .map_err(|error| CaptureError::io(error.to_string()))?;
    let restarted =
        splice_session_ledger(&drop_plan.contents, running_index, time_range)?;
    let (moved_contents, moved_index) =
        move_started_pomodoro_to_current_slot(&restarted, running_index)?;
    let rel = close_day_relative(&request.bob_dir, day_file);
    let (moved_contents, meet_finish) = {
        let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
        apply_meet_rule(
            moved_contents,
            &MeetStartInput {
                day_relative: Path::new(&rel),
                entry_index: moved_index,
                spec,
                span_rule: SpanRule::Calendar,
                numbers: Some(&drop_plan.kept),
                now,
                vault: Some(&vault),
                use_event_run: true,
            },
        )?
    };
    let task_line = line_spans(&moved_contents)
        .get(moved_index)
        .map(|line| line.text.to_string())
        .ok_or_else(|| {
            CaptureError::io(
                "Pomodoro capture invariant failed: restarted entry is out of range",
            )
        })?;
    planner.stage(day_file, moved_contents)?;
    warnings.extend(drop_plan.warnings.into_iter().map(CaptureWarning::from));
    let relative_target = day_file
        .strip_prefix(&request.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.to_path_buf());
    let staged_day = planner.read_existing(day_file)?;
    let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    let (tasks, dropped) = plan_start_rows_json(
        &vault,
        day_file,
        &staged_day,
        moved_index,
        &drop_plan.kept,
        &drop_plan.dropped,
    );
    let mut drop_list = spec.drop.clone();
    drop_list.sort_unstable();
    let mut summary = PomodoroStartSummary {
        start: start.to_string(),
        end: end.to_string(),
        duration_minutes,
        offset_units: spec.offset_units,
        later_units: spec.later_units,
        pomodoro_name: running_name.clone(),
        pomodoro_line: moved_index + 1,
        created_pomodoro: false,
        time_range: time_range.to_string(),
        tasks: Some(tasks),
        drop: drop_list,
        dropped,
        r#override: Some(PomodoroStartOverrideJson {
            action: "restart",
            ledger: "fresh",
            previous: Some(previous),
            demoted: None,
            close_first: format!("x {}", parsed.body),
        }),
        tracked: true,
        off_clock: false,
        clock_note: None,
        event_run: None,
        default_fit: None,
        event_conflict: None,
        event_in_progress: None,
    };
    if let Some(finish) = meet_finish {
        warnings.extend(finish.apply(&mut summary));
    }
    attach_start_event_conflict_with(
        &mut summary,
        &staged_day,
        today,
        spec,
        None,
        Some(&vault),
        Some(Path::new(&rel)),
    );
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
            text: parsed.body.clone(),
            task_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created: date_string(today),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Started,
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
            pomodoro_name: running_name,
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
            pomodoro_start: Some(summary),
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
            PomodoroBlockRole::Started,
            running_index,
            moved_index,
        )],
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

/// Swap another Pomodoro in as the running session.
///
/// Resolution matches `=<X>#name` exactly (open whole slug, else prefix;
/// then completed "again", else created). With an empty `<X>` the target
/// takes over the running session ledger byte-for-byte; otherwise it
/// starts with fresh `se<X>` timing. The old running block is demoted to
/// first future with its headline suffix and every child byte intact: no
/// note gate, no history row, no task-note writes, no Work Log. Later
/// batch items and chain tokens see the staged result.
#[allow(clippy::too_many_arguments)]
fn plan_override_swap_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    spec: &PomodoroStartSpec,
    selector: &str,
    selector_is_literal: bool,
    running: &capture_pomodoros::PomodoroEntry,
    fresh_start: &str,
    fresh_end: &str,
    fresh_duration: u64,
    fresh_time_range: &str,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    warnings: &mut Vec<CaptureWarning>,
    day_file: &Path,
    _rel: &str,
) -> Result<PlannedCaptureItem, CaptureError> {
    let fallback_name = capture_pomodoros::canonicalize_pomodoro_name(selector)
        .unwrap_or_else(|| format!("`#{selector}`"));
    let staged = planner.read_existing(day_file)?;
    let scan = capture_pomodoros::scan(&staged);
    let selection = capture_pomodoros::select_capture_name(
        &scan,
        selector,
        selector_is_literal,
    );
    let display_name = match &selection {
        capture_pomodoros::NamedSelection::Found(entry) => {
            entry.name.clone().unwrap_or_else(|| fallback_name.clone())
        }
        capture_pomodoros::NamedSelection::CompletedOnly(entry) => entry
            .name
            .as_deref()
            .and_then(capture_pomodoros::canonicalize_pomodoro_name)
            .or_else(|| capture_pomodoros::canonicalize_pomodoro_name(selector))
            .unwrap_or_else(|| format!("`#{selector}`")),
        capture_pomodoros::NamedSelection::Missing { .. } => {
            fallback_name.clone()
        }
    };
    let running_line = running.line;
    let running_index = running_line.checked_sub(1).ok_or_else(|| {
        CaptureError::io(
            "Pomodoro capture invariant failed: running entry is out of range",
        )
    })?;
    let running_name = running.name.clone();
    let running_range = running.time_range.clone().unwrap_or_default();
    let (prev_start, prev_end) = running_range
        .split_once('-')
        .map(|(before, after)| (before.to_string(), after.to_string()))
        .unwrap_or_default();
    let previous_duration = previous_range_duration_minutes(&running_range);
    // The demoted session is this same running block moved intact, so its
    // links — and therefore its homes — match `previous`.
    let running_homes =
        override_running_homes(request, day_file, &staged, running);
    let previous = PomodoroStartPreviousJson {
        pomodoro_name: running_name.clone(),
        pomodoro_line: running_line,
        start: prev_start.clone(),
        end: prev_end.clone(),
        duration_minutes: previous_duration,
        time_range: running_range.clone(),
        overdue: previous_session_is_overdue(&running_range, now, today),
        homes: running_homes.clone(),
    };
    let keeps_ledger = spec.raw.is_empty();
    let is_found_running = matches!(
        &selection,
        capture_pomodoros::NamedSelection::Found(entry)
            if entry.line == running_line
    );
    if is_found_running {
        if keeps_ledger {
            let subject =
                match running_name.as_deref().filter(|name| !name.is_empty()) {
                    Some(name) => format!("`{}` names {name}", parsed.body),
                    None => {
                        format!("`{}` names the current session", parsed.body)
                    }
                };
            let range = if running_range.is_empty() {
                "the running session".to_string()
            } else {
                running_range.clone()
            };
            return Err(CaptureError::io(format!(
                "{subject}, which is already running ({range}, line {running_line}): restart it with `=` or `=<X>`, close it with `x`, or name another Pomodoro to swap in"
            )));
        }
        return plan_override_restart_item(
            request,
            parsed,
            spec,
            running,
            fresh_start,
            fresh_end,
            fresh_duration,
            fresh_time_range,
            now,
            today,
            planner,
            warnings,
            day_file,
        );
    }
    // An empty `<X>` keeps the clock: read R's ledger bytes before any
    // rewrite. When they cannot be isolated the swap refuses rather than
    // inventing a timing.
    let kept_ledger = if keeps_ledger {
        let spans = line_spans(&staged);
        let headline = spans.get(running_index).map(|line| line.text);
        match headline.and_then(read_session_ledger_bytes) {
            Some(ledger) => Some(ledger),
            None => {
                let subject = match running_name
                    .as_deref()
                    .filter(|name| !name.is_empty())
                {
                    Some(name) => name.to_string(),
                    None => "the current session".to_string(),
                };
                return Err(CaptureError::io(format!(
                    "cannot read {subject}'s session ledger at line {running_line}; give the new session a timing instead (`=5#{selector}`)"
                )));
            }
        }
    } else {
        None
    };
    let target_ledger = kept_ledger
        .clone()
        .unwrap_or_else(|| fresh_time_range.to_string());
    refuse_override_if_requested(
        request,
        &parsed,
        "swap out",
        running_name.as_deref(),
        &running_range,
        running_homes.as_ref(),
    )?;
    // A created or "again" named session starts empty, so any drop list
    // fails before any rewrite with the created-session diagnostic.
    if !spec.drop.is_empty() {
        match &selection {
            capture_pomodoros::NamedSelection::Found(_) => {}
            _ => {
                let mut bad = spec.drop.clone();
                bad.sort_unstable();
                bad.dedup();
                return Err(CaptureError::io(
                    capture_pomodoro_start::StartDropError {
                        token: parsed.body.clone(),
                        bad_numbers: bad,
                        total: 0,
                        owner: capture_pomodoro_start::StartOwner::Created {
                            name: display_name.clone(),
                        },
                    }
                    .to_string(),
                ));
            }
        }
    }
    // Drops apply to the target's lineup on the staged pre-image, exactly
    // as the `=` start lineup numbers them.
    let mut contents = staged.clone();
    let mut drop_plan = None;
    let mut target_found_index = None;
    if let capture_pomodoros::NamedSelection::Found(entry) = &selection {
        if !(entry.state == capture_pomodoros::PomodoroState::Open
            && entry.placeholder
            && entry.time_range.is_none())
        {
            return Err(CaptureError::io(format!(
                "selected Pomodoro `#{}` is not an untimed open placeholder; finish the current Pomodoro first or choose an untimed placeholder",
                entry.slug
            )));
        }
        let index = entry.line.checked_sub(1).ok_or_else(|| {
            CaptureError::io(
                "Pomodoro capture invariant failed: started entry is out of range",
            )
        })?;
        let token = parsed.body.clone();
        let owner = capture_pomodoro_start::StartOwner::Named {
            name: display_name.clone(),
        };
        let plan = capture_pomodoro_start::plan_start_drop(
            &contents, index, &spec.drop, &owner, &token,
        )
        .map_err(|error| CaptureError::io(error.to_string()))?;
        contents = plan.contents.clone();
        drop_plan = Some(plan);
        target_found_index = Some(index);
    }
    let start_before = match &selection {
        capture_pomodoros::NamedSelection::Found(entry) => {
            PomodoroBlockBefore::At(entry.line.saturating_sub(1))
        }
        capture_pomodoros::NamedSelection::CompletedOnly(_)
        | capture_pomodoros::NamedSelection::Missing { .. } => {
            PomodoroBlockBefore::Created
        }
    };
    // Drops on an earlier target shift the running headline, so re-locate
    // R as the still-unique timed open entry.
    let running_after_drops = capture_pomodoros::scan(&contents)
        .entries
        .iter()
        .find(|entry| {
            entry.state == capture_pomodoros::PomodoroState::Open
                && entry.time_range.is_some()
        })
        .and_then(|entry| entry.line.checked_sub(1))
        .ok_or_else(|| {
            CaptureError::io(
                "Pomodoro capture invariant failed: running entry is out of range",
            )
        })?;
    // Demote R: clear its ledger to `()`, keeping the headline suffix and
    // every child byte. No note gate: a swap loses no bytes.
    let demoted = splice_session_ledger(&contents, running_after_drops, "()")?;
    let demoted_task_links =
        capture_pomodoro_start::list_queued_links(&staged, running_index).len();
    let demoted_has_notes =
        capture_pomodoro_close::has_standalone_note(&staged, running_line);
    // R travels to first future before the target starts, tracking a
    // found target's headline through the move.
    let track_target: Vec<usize> = target_found_index.into_iter().collect();
    let (after_demote, demoted_index, moved_target) =
        move_demoted_block_to_first_future(
            &demoted,
            running_after_drops,
            &track_target,
        )?;
    let target_after_demote =
        target_found_index.map(|_| moved_target.first().copied().unwrap_or(0));
    contents = after_demote;
    let mut running_final = demoted_index;
    // Start the target exactly as `=<X>#name` would with nothing running,
    // except that an empty `<X>` writes R's old ledger bytes verbatim.
    let (target_final, created, suggestion_warning) = match &selection {
        capture_pomodoros::NamedSelection::Found(_) => {
            let target_index =
                target_after_demote.ok_or_else(|| {
                    CaptureError::io(
                        "Pomodoro capture invariant failed: swap target is out of range",
                    )
                })?;
            let (replaced, _) = replace_placeholder_range(
                &contents,
                target_index,
                &target_ledger,
            )?;
            let (started, moved_index, mapped) =
                move_started_pomodoro_to_current_slot_tracked(
                    &replaced,
                    target_index,
                    &[running_final],
                )?;
            contents = started;
            running_final = mapped.first().copied().unwrap_or(running_final);
            (moved_index, false, None)
        }
        capture_pomodoros::NamedSelection::CompletedOnly(entry) => {
            let name = entry
                .name
                .as_deref()
                .and_then(capture_pomodoros::canonicalize_pomodoro_name)
                .or_else(|| {
                    capture_pomodoros::canonicalize_pomodoro_name(selector)
                })
                .ok_or_else(|| {
                    CaptureError::usage(format!(
                        "cannot create Pomodoro `#{selector}`: {}",
                        capture_pomodoros::POMODORO_NAME_USAGE
                    ))
                })?;
            let (with_placeholder, created_line, _) =
                capture_task_toggle::insert_user_named_placeholder(
                    &contents,
                    &name,
                    selector_is_literal,
                    "=",
                )
                .map_err(named_relocation_error)?;
            if created_line <= running_final {
                running_final += 1;
            }
            let (replaced, _) = replace_placeholder_range(
                &with_placeholder,
                created_line,
                &target_ledger,
            )?;
            let (started, moved_index, mapped) =
                move_started_pomodoro_to_current_slot_tracked(
                    &replaced,
                    created_line,
                    &[running_final],
                )?;
            contents = started;
            running_final = mapped.first().copied().unwrap_or(running_final);
            (moved_index, true, None)
        }
        capture_pomodoros::NamedSelection::Missing { suggestion } => {
            let name = capture_pomodoros::canonicalize_pomodoro_name(selector)
                .ok_or_else(|| {
                    CaptureError::usage(format!(
                        "cannot create Pomodoro `#{selector}`: {}",
                        capture_pomodoros::POMODORO_NAME_USAGE
                    ))
                })?;
            let warning = suggestion.map(|entry| {
                let suggestion_name = entry
                    .name
                    .clone()
                    .unwrap_or_else(|| entry.slug.clone());
                let slug = entry.slug.clone();
                let token = named_start_suggestion(&spec.raw, &slug);
                format!(
                    "no open Pomodoro matches `#{selector}`; created {name} (did you mean {suggestion_name}? use `{token}`)"
                )
            });
            let (with_placeholder, created_line, _) =
                capture_task_toggle::insert_user_named_placeholder(
                    &contents,
                    &name,
                    selector_is_literal,
                    "=",
                )
                .map_err(named_relocation_error)?;
            if created_line <= running_final {
                running_final += 1;
            }
            let (replaced, _) = replace_placeholder_range(
                &with_placeholder,
                created_line,
                &target_ledger,
            )?;
            let (started, moved_index, mapped) =
                move_started_pomodoro_to_current_slot_tracked(
                    &replaced,
                    created_line,
                    &[running_final],
                )?;
            contents = started;
            running_final = mapped.first().copied().unwrap_or(running_final);
            (moved_index, true, warning)
        }
    };
    let swap_rel = close_day_relative(&request.bob_dir, day_file);
    let (contents, meet_finish) = {
        let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
        apply_meet_rule(
            contents,
            &MeetStartInput {
                day_relative: Path::new(&swap_rel),
                entry_index: target_final,
                spec,
                span_rule: if keeps_ledger {
                    SpanRule::Written
                } else {
                    SpanRule::Calendar
                },
                numbers: drop_plan.as_ref().map(|plan| plan.kept.as_slice()),
                now,
                vault: Some(&vault),
                use_event_run: true,
            },
        )?
    };
    planner.stage(day_file, contents.clone())?;
    if let Some(warning) = suggestion_warning {
        warnings.push(warning.into());
    }
    let relative_target = day_file
        .strip_prefix(&request.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.to_path_buf());
    let staged_day = planner.read_existing(day_file)?;
    let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    let (kept, dropped_links) = match drop_plan.as_ref() {
        Some(plan) => (plan.kept.clone(), plan.dropped.clone()),
        None => (Vec::new(), Vec::new()),
    };
    let (tasks, dropped) = if drop_plan.is_some() {
        let (tasks, dropped) = plan_start_rows_json(
            &vault,
            day_file,
            &staged_day,
            target_final,
            &kept,
            &dropped_links,
        );
        if let Some(plan) = drop_plan.as_ref() {
            warnings.extend(
                plan.warnings.iter().cloned().map(CaptureWarning::from),
            );
        }
        (tasks, dropped)
    } else {
        let links = capture_pomodoro_start::list_queued_links(
            &staged_day,
            target_final,
        );
        let rows = capture_pomodoro_start::resolve_queued_links(
            &vault, day_file, &links,
        );
        let tasks = rows
            .iter()
            .map(|row| start_task_json(row, row.index, 0))
            .collect();
        (tasks, Vec::new())
    };
    let task_line = line_spans(&staged_day)
        .get(target_final)
        .map(|line| line.text.to_string())
        .ok_or_else(|| {
            CaptureError::io(
                "Pomodoro capture invariant failed: started entry is out of range",
            )
        })?;
    let mut drop_list = spec.drop.clone();
    drop_list.sort_unstable();
    let demoted_entry_line = line_spans(&staged_day)
        .get(running_final)
        .map(|line| line.text.to_string())
        .ok_or_else(|| {
            CaptureError::io(
                "Pomodoro capture invariant failed: demoted entry is out of range",
            )
        })?;
    let (
        summary_start,
        summary_end,
        summary_duration,
        summary_offset,
        summary_later,
    ) = if keeps_ledger {
        (prev_start, prev_end, previous_duration, 0, 0)
    } else {
        (
            fresh_start.to_string(),
            fresh_end.to_string(),
            fresh_duration,
            spec.offset_units,
            spec.later_units,
        )
    };
    let ledger = if keeps_ledger { "kept" } else { "fresh" };
    let mut summary = PomodoroStartSummary {
        start: summary_start,
        end: summary_end,
        duration_minutes: summary_duration,
        offset_units: summary_offset,
        later_units: summary_later,
        pomodoro_name: Some(display_name.clone()),
        pomodoro_line: target_final + 1,
        created_pomodoro: created,
        time_range: target_ledger,
        tasks: Some(tasks),
        drop: drop_list,
        dropped,
        r#override: Some(PomodoroStartOverrideJson {
            action: "swap",
            ledger,
            previous: Some(previous),
            demoted: Some(PomodoroStartDemotedJson {
                pomodoro_name: running_name,
                pomodoro_line: running_final + 1,
                entry_line: demoted_entry_line,
                task_links: demoted_task_links,
                has_notes: demoted_has_notes,
                homes: running_homes,
            }),
            close_first: format!("x {}", parsed.body),
        }),
        tracked: true,
        off_clock: false,
        clock_note: None,
        event_run: None,
        default_fit: None,
        event_conflict: None,
        event_in_progress: None,
    };
    if let Some(finish) = meet_finish {
        warnings.extend(finish.apply(&mut summary));
    }
    attach_start_event_conflict_with(
        &mut summary,
        &staged_day,
        today,
        spec,
        Some(selector),
        Some(&vault),
        Some(relative_target.as_path()),
    );
    let started_ref = match start_before {
        PomodoroBlockBefore::Created => {
            PomodoroBlockRef::created(PomodoroBlockRole::Started, target_final)
        }
        before => PomodoroBlockRef {
            role: PomodoroBlockRole::Started,
            before,
            after: Some(target_final),
        },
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
            text: parsed.body.clone(),
            task_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created: date_string(today),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Started,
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
            pomodoro_name: Some(display_name),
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
            pomodoro_start: Some(summary),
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
        pomodoro_refs: vec![
            started_ref,
            PomodoroBlockRef::at(
                PomodoroBlockRole::Reset,
                running_index,
                running_final,
            ),
        ],
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

/// Derived R9 homes for the running session an override replaces:
/// `Some` for unnamed sessions (forecast: the session is open), `None`
/// for named ones, which keep today's fields and do no resolution.
fn override_running_homes(
    request: &CaptureRequest,
    day_file: &Path,
    contents: &str,
    running: &capture_pomodoros::PomodoroEntry,
) -> Option<crate::native::pomodoro_homes::Homes> {
    if running.name.as_deref().is_some_and(|name| !name.is_empty()) {
        return None;
    }
    let daily_path = day_file
        .strip_prefix(&request.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.to_path_buf());
    let mut resolver = crate::native::pomodoro_homes::HomeResolver::new(
        crate::native::pomodoro_homes::DiskHomeSource::new(&request.bob_dir),
    );
    Some(
        crate::native::pomodoro_homes::attribute_ledger_entry(
            contents,
            running.line,
            None,
            false,
            None,
            &daily_path,
            &mut resolver,
        )
        .homes,
    )
}

/// Plain-text ` ○ chip` suffix for error strings, which travel in JSON as
/// well as human output and must never carry ANSI styling.
fn plain_homes_chip(
    homes: Option<&crate::native::pomodoro_homes::Homes>,
) -> String {
    let Some(homes) = homes else {
        return String::new();
    };
    let Some(chip) = homes.chip.as_deref() else {
        return String::new();
    };
    let dot = match homes.state {
        crate::native::pomodoro_homes::SessionState::Attributed => "●",
        crate::native::pomodoro_homes::SessionState::Forecast => "○",
    };
    format!(" {dot} {chip}")
}

fn refuse_override_if_requested(
    request: &CaptureRequest,
    parsed: &ParsedCaptureText,
    verb: &str,
    running_name: Option<&str>,
    running_range: &str,
    homes: Option<&crate::native::pomodoro_homes::Homes>,
) -> Result<(), CaptureError> {
    if !request.refuse_override {
        return Ok(());
    }
    let token = parsed.body.as_str();
    let subject = match running_name.filter(|name| !name.is_empty()) {
        Some(name) => format!("the running {name} ({running_range})"),
        None => {
            format!(
                "the running session ({running_range}{})",
                plain_homes_chip(homes)
            )
        }
    };
    Err(CaptureError::override_refused(format!(
        "refusing capture: `{token}` would {verb} {subject} and --refuse-override is set; capture `x {token}` to close it first"
    )))
}

/// True when `now` is at or after R's end: R's start is read on `today`
/// and R's end is that start plus R's duration. A start later than `now`,
/// a wrap past midnight that has not ended yet, and an unparsable range
/// are not overdue.
fn previous_session_is_overdue(
    range: &str,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
) -> bool {
    let Some((before, after)) = range.split_once('-') else {
        return false;
    };
    let parse_hhmm = |text: &str| -> Option<(u32, u32)> {
        let text = text.trim();
        if text.len() == 4 && text.bytes().all(|byte| byte.is_ascii_digit()) {
            let hour = text[..2].parse::<u32>().ok()?;
            let minute = text[2..].parse::<u32>().ok()?;
            (hour <= 23 && minute <= 59).then_some((hour, minute))
        } else if text.len() == 5 && text.as_bytes().get(2) == Some(&b':') {
            let hour = text[..2].parse::<u32>().ok()?;
            let minute = text[3..].parse::<u32>().ok()?;
            (hour <= 23 && minute <= 59).then_some((hour, minute))
        } else {
            None
        }
    };
    let Some((start_h, start_m)) = parse_hhmm(before) else {
        return false;
    };
    if parse_hhmm(after).is_none() {
        return false;
    }
    let Some(start_dt) = today.and_hms_opt(start_h, start_m, 0) else {
        return false;
    };
    if start_dt > now {
        return false;
    }
    let duration = previous_range_duration_minutes(range);
    let Some(end_dt) = start_dt.checked_add_signed(chrono::Duration::minutes(
        i64::try_from(duration).unwrap_or(i64::MAX),
    )) else {
        return false;
    };
    now >= end_dt
}

/// Duration of a plain `HHMM-HHMM` range in minutes, wrapping past
/// midnight. Falls back to 25 when the range does not parse.
fn previous_range_duration_minutes(range: &str) -> u64 {
    let Some((before, after)) = range.split_once('-') else {
        return 25;
    };
    let parse_hhmm = |text: &str| -> Option<u64> {
        let text = text.trim();
        if text.len() == 4 && text.bytes().all(|byte| byte.is_ascii_digit()) {
            let hour = text[..2].parse::<u64>().ok()?;
            let minute = text[2..].parse::<u64>().ok()?;
            (hour <= 23 && minute <= 59).then_some(hour * 60 + minute)
        } else if text.len() == 5 && text.as_bytes()[2] == b':' {
            let hour = text[..2].parse::<u64>().ok()?;
            let minute = text[3..].parse::<u64>().ok()?;
            (hour <= 23 && minute <= 59).then_some(hour * 60 + minute)
        } else {
            None
        }
    };
    let (Some(start_minutes), Some(end_minutes)) =
        (parse_hhmm(before), parse_hhmm(after))
    else {
        return 25;
    };
    end_minutes.wrapping_sub(start_minutes).wrapping_add(1440) % 1440
}

/// Replace the running entry's whole parenthesized session ledger with
/// the canonical range, splicing bytes so CRLF and a missing final
/// newline survive. Uses the adjustment span first (canonical and legacy
/// range spellings with any `[t:: ...]` or range-local metadata), then
/// the ledger's parenthetical time-range discovery.
pub(super) fn splice_session_ledger(
    contents: &str,
    entry_index: usize,
    time_range: &str,
) -> Result<String, CaptureError> {
    let spans = line_spans(contents);
    let line = spans.get(entry_index).ok_or_else(|| {
        CaptureError::io(
            "Pomodoro capture invariant failed: running entry is out of range",
        )
    })?;
    let segment_start = if entry_index == 0 {
        0
    } else {
        spans[entry_index - 1].end
    };
    if let Some(range) = parse_adjustment_range(line.text) {
        let mut updated =
            String::with_capacity(contents.len() + time_range.len());
        updated.push_str(&contents[..segment_start + range.start_ch]);
        updated.push_str(time_range);
        updated.push_str(&contents[segment_start + range.end_ch..]);
        return Ok(updated);
    }
    if let Some((raw_range, _, _)) = pomodoro::task_time_range(line.text) {
        let relative = line.text.find(raw_range).ok_or_else(|| {
            CaptureError::io(
                "running Pomodoro timing could not be safely identified",
            )
        })?;
        let mut updated =
            String::with_capacity(contents.len() + time_range.len());
        updated.push_str(&contents[..segment_start + relative]);
        updated.push_str(time_range);
        updated
            .push_str(&contents[segment_start + relative + raw_range.len()..]);
        return Ok(updated);
    }
    Err(CaptureError::io(
        "running Pomodoro timing could not be safely identified",
    ))
}

/// Read the running headline's whole parenthesized session ledger bytes
/// verbatim (the span `x0` clears, including `[t:: …]` and range-local
/// annotations), so a suffix-less swap can hand the clock to the incoming
/// session untouched. Same span discovery as the restart splice, so a
/// ledger a restart can replace is a ledger a swap can keep.
pub(super) fn read_session_ledger_bytes(headline: &str) -> Option<String> {
    if let Some(range) = parse_adjustment_range(headline) {
        return headline
            .get(range.start_ch..range.end_ch)
            .map(str::to_string);
    }
    if let Some((raw_range, _, _)) = pomodoro::task_time_range(headline) {
        return Some(raw_range.to_string());
    }
    None
}

/// Move an already-demoted (`()` ledger) block before the earliest other
/// open untimed placeholder, so the swapped-out session becomes first
/// future. Same block identity and placement rule as the `x0` reset
/// move, spliced byte-wise so CRLF and a missing final newline survive.
/// Caller-tracked headline indices are mapped through the move.
fn move_demoted_block_to_first_future(
    contents: &str,
    demoted_index: usize,
    tracked: &[usize],
) -> Result<(String, usize, Vec<usize>), CaptureError> {
    let lines = line_spans(contents);
    let line_texts: Vec<&str> = lines.iter().map(|line| line.text).collect();
    let section =
        pomodoro::pomodoros_section_range(&line_texts).ok_or_else(|| {
            CaptureError::io("Bob daily note has no Pomodoros section")
        })?;
    let scan = capture_pomodoros::scan(contents);
    let demoted_line = demoted_index + 1;
    let earliest_other = scan
        .entries
        .iter()
        .filter(|entry| {
            entry.state == capture_pomodoros::PomodoroState::Open
                && entry.placeholder
                && entry.time_range.is_none()
        })
        .map(|entry| entry.line)
        .filter(|line| *line != demoted_line)
        .min();
    let Some(target) = earliest_other else {
        return Ok((contents.to_string(), demoted_index, tracked.to_vec()));
    };
    if target > demoted_line {
        // Already first future; later placeholders stay.
        return Ok((contents.to_string(), demoted_index, tracked.to_vec()));
    }
    let refs: Vec<&str> = line_texts.clone();
    let block = capture_pomodoros::pomodoro_block_range(
        &refs,
        demoted_index,
        section.end,
    );
    let block_lines = block.len();
    let block_start = line_start(&lines, block.start);
    let block_end = if block.end < lines.len() {
        line_start(&lines, block.end)
    } else {
        contents.len()
    };
    let slot = line_start(&lines, target.saturating_sub(1));
    let (updated, new_index) = splice_block_to_slot(
        contents,
        demoted_index,
        block_start,
        block_end,
        slot,
    );
    let mapped = tracked
        .iter()
        .map(|query| {
            map_headline_through_splice(
                block.start,
                block_lines,
                new_index,
                *query,
            )
        })
        .collect();
    Ok((updated, new_index, mapped))
}

/// One lineup row as JSON, with the close's explicit-null convention:
/// unresolved rows carry `None` fields plus a `warning`.
fn start_task_json(
    task: &capture_pomodoro_start::StartTaskRow,
    index: u32,
    nested_lines: u32,
) -> PomodoroStartTaskJson {
    PomodoroStartTaskJson {
        index,
        block_link: task.block_link.clone(),
        embedded: task.embedded,
        ledger_line: task.ledger_line,
        resolved: task.resolved,
        relative_target: task.relative_target.clone(),
        block_id: task.block_id.clone(),
        text: task.text.clone(),
        status_symbol: task.status_symbol,
        status_name: task.status_name.clone(),
        warning: task.warning.clone(),
        nested_lines,
        marks: Vec::new(),
    }
}

/// Zip the post-image lineup at `moved_index` with the kept pre-image
/// numbers (in ledger order, so a drop leaves gaps) and resolve the
/// dropped rows, all through the same staged vault view.
fn plan_start_rows_json(
    vault: &SnapshotCloseVault,
    day_file: &Path,
    staged_day: &str,
    moved_index: usize,
    kept: &[u32],
    dropped: &[capture_pomodoro_start::StartDroppedLink],
) -> (Vec<PomodoroStartTaskJson>, Vec<PomodoroStartTaskJson>) {
    let links =
        capture_pomodoro_start::list_queued_links(staged_day, moved_index);
    let rows =
        capture_pomodoro_start::resolve_queued_links(vault, day_file, &links);
    let tasks = rows
        .iter()
        .zip(kept.iter().copied())
        .map(|(row, index)| start_task_json(row, index, 0))
        .collect();
    // Resolution maps each link to exactly one row, so the zip below
    // holds every dropped row.
    let dropped_links: Vec<capture_pomodoro_start::StartLink> =
        dropped.iter().map(|row| row.link.clone()).collect();
    let dropped_rows = capture_pomodoro_start::resolve_queued_links(
        vault,
        day_file,
        &dropped_links,
    );
    let dropped = dropped
        .iter()
        .zip(dropped_rows.iter())
        .map(|(row, task)| {
            start_task_json(task, row.link.index, row.nested_lines)
        })
        .collect();
    (tasks, dropped)
}

fn named_relocation_error(
    error: capture_task_toggle::LinkRelocationError,
) -> CaptureError {
    match error {
        capture_task_toggle::LinkRelocationError::NoPomodorosSection => {
            CaptureError::io("Bob daily note has no Pomodoros section")
        }
        capture_task_toggle::LinkRelocationError::NoEligibleOpenEntry => {
            CaptureError::io("Bob daily note has no eligible open Pomodoro")
        }
        capture_task_toggle::LinkRelocationError::MultipleOpenTimedEntries => {
            CaptureError::io(
                "Bob daily note has multiple open timed Pomodoros",
            )
        }
        capture_task_toggle::LinkRelocationError::InvalidPomodoroName => {
            CaptureError::usage(capture_pomodoros::POMODORO_NAME_USAGE)
        }
        capture_task_toggle::LinkRelocationError::PomodoroNameNotConfigured {
            message,
        } => CaptureError::usage_code(
            message,
            crate::native::pomodoro_themes::POMODORO_NAME_NOT_CONFIGURED,
        ),
        capture_task_toggle::LinkRelocationError::NoMovableLink
        | capture_task_toggle::LinkRelocationError::MultipleMovableLinks
        | capture_task_toggle::LinkRelocationError::StalePomodoro
        | capture_task_toggle::LinkRelocationError::PomodoroClosed => {
            CaptureError::io(
                "Pomodoro capture invariant failed: named start needs no movable link",
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_named_pomodoro_start_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    spec: &PomodoroStartSpec,
    selector: &str,
    selector_is_literal: bool,
    start: &str,
    end: &str,
    duration_minutes: u64,
    time_range: &str,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    warnings: &mut Vec<CaptureWarning>,
    day_file: &Path,
    rel: &str,
) -> Result<PlannedCaptureItem, CaptureError> {
    let fallback_name = capture_pomodoros::canonicalize_pomodoro_name(selector)
        .unwrap_or_else(|| format!("`#{selector}`"));
    if !planner.currently_exists(day_file)? {
        return Err(CaptureError::io(format!(
            "cannot start {fallback_name}: today's daily note `{rel}` does not exist"
        )));
    }
    let staged = planner.read_existing(day_file)?;
    let scan = capture_pomodoros::scan(&staged);
    if !scan.has_section {
        return Err(CaptureError::io(
            "Bob daily note has no Pomodoros section",
        ));
    }
    let selection = capture_pomodoros::select_capture_name(
        &scan,
        selector,
        selector_is_literal,
    );
    let display_name = match &selection {
        capture_pomodoros::NamedSelection::Found(entry) => {
            entry.name.clone().unwrap_or_else(|| fallback_name.clone())
        }
        capture_pomodoros::NamedSelection::CompletedOnly(entry) => entry
            .name
            .as_deref()
            .and_then(capture_pomodoros::canonicalize_pomodoro_name)
            .or_else(|| capture_pomodoros::canonicalize_pomodoro_name(selector))
            .unwrap_or_else(|| format!("`#{selector}`")),
        capture_pomodoros::NamedSelection::Missing { .. } => {
            fallback_name.clone()
        }
    };
    let timed_open = scan
        .entries
        .iter()
        .filter(|entry| {
            entry.state == capture_pomodoros::PomodoroState::Open
                && entry.time_range.is_some()
        })
        .collect::<Vec<_>>();
    if timed_open.len() > 1 {
        return Err(CaptureError::io(format!(
            "cannot start {display_name}: today's ledger has multiple open timed Pomodoros; finish all but one first"
        )));
    }
    if let Some(running) = timed_open.first() {
        return plan_override_swap_item(
            request,
            parsed,
            spec,
            selector,
            selector_is_literal,
            running,
            start,
            end,
            duration_minutes,
            time_range,
            now,
            today,
            planner,
            warnings,
            day_file,
            rel,
        );
    }
    let start_before = match &selection {
        capture_pomodoros::NamedSelection::Found(entry) => {
            PomodoroBlockBefore::At(entry.line.saturating_sub(1))
        }
        capture_pomodoros::NamedSelection::CompletedOnly(_)
        | capture_pomodoros::NamedSelection::Missing { .. } => {
            PomodoroBlockBefore::Created
        }
    };
    // A created or "again" named session starts empty, so any drop list
    // fails before insertion with the created-session diagnostic.
    if !spec.drop.is_empty() {
        match &selection {
            capture_pomodoros::NamedSelection::Found(_) => {}
            _ => {
                let mut bad = spec.drop.clone();
                bad.sort_unstable();
                bad.dedup();
                return Err(CaptureError::io(
                    capture_pomodoro_start::StartDropError {
                        token: parsed.body.clone(),
                        bad_numbers: bad,
                        total: 0,
                        owner: capture_pomodoro_start::StartOwner::Created {
                            name: display_name.clone(),
                        },
                    }
                    .to_string(),
                ));
            }
        }
    }
    let (updated, moved_index, created, suggestion_warning, drop_plan) =
        match selection {
            capture_pomodoros::NamedSelection::Found(entry) => {
                if !(entry.state == capture_pomodoros::PomodoroState::Open
                    && entry.placeholder
                    && entry.time_range.is_none())
                {
                    return Err(CaptureError::io(format!(
                        "selected Pomodoro `#{}` is not an untimed open placeholder; finish the current Pomodoro first or choose an untimed placeholder",
                        entry.slug
                    )));
                }
                let index = entry.line.checked_sub(1).ok_or_else(|| {
                    CaptureError::io(
                        "Pomodoro capture invariant failed: started entry is out of range",
                    )
                })?;
                // Drops apply after the guards above and before the start
                // rewrite, on the staged pre-image.
                let token = parsed.body.clone();
                let owner = capture_pomodoro_start::StartOwner::Named {
                    name: display_name.clone(),
                };
                let drop_plan = capture_pomodoro_start::plan_start_drop(
                    &staged, index, &spec.drop, &owner, &token,
                )
                .map_err(|error| CaptureError::io(error.to_string()))?;
                let (updated, moved_index) = start_existing_pomodoro_entry(
                    &drop_plan.contents,
                    index,
                    time_range,
                )?;
                (updated, moved_index, false, None, Some(drop_plan))
            }
            capture_pomodoros::NamedSelection::CompletedOnly(entry) => {
                let name = entry
                    .name
                    .as_deref()
                    .and_then(capture_pomodoros::canonicalize_pomodoro_name)
                    .or_else(|| {
                        capture_pomodoros::canonicalize_pomodoro_name(selector)
                    })
                    .ok_or_else(|| {
                        CaptureError::usage(format!(
                            "cannot create Pomodoro `#{selector}`: {}",
                            capture_pomodoros::POMODORO_NAME_USAGE
                        ))
                    })?;
                let (with_placeholder, created_line, _) =
                    capture_task_toggle::insert_user_named_placeholder(
                        &staged,
                        &name,
                        selector_is_literal,
                        "=",
                    )
                    .map_err(named_relocation_error)?;
                let (updated, moved_index) = start_existing_pomodoro_entry(
                    &with_placeholder,
                    created_line,
                    time_range,
                )?;
                (updated, moved_index, true, None, None)
            }
            capture_pomodoros::NamedSelection::Missing { suggestion } => {
                let name =
                    capture_pomodoros::canonicalize_pomodoro_name(selector)
                        .ok_or_else(|| {
                            CaptureError::usage(format!(
                                "cannot create Pomodoro `#{selector}`: {}",
                                capture_pomodoros::POMODORO_NAME_USAGE
                            ))
                        })?;
                let warning = suggestion.map(|entry| {
                    let suggestion_name = entry
                        .name
                        .clone()
                        .unwrap_or_else(|| entry.slug.clone());
                    let slug = entry.slug.clone();
                    let token = named_start_suggestion(&spec.raw, &slug);
                    format!(
                        "no open Pomodoro matches `#{selector}`; created {name} (did you mean {suggestion_name}? use `{token}`)"
                    )
                });
                let (with_placeholder, created_line, _) =
                    capture_task_toggle::insert_user_named_placeholder(
                        &staged,
                        &name,
                        selector_is_literal,
                        "=",
                    )
                    .map_err(named_relocation_error)?;
                let (updated, moved_index) = start_existing_pomodoro_entry(
                    &with_placeholder,
                    created_line,
                    time_range,
                )?;
                (updated, moved_index, true, warning, None)
            }
        };
    let (updated, meet_finish) = {
        let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
        apply_meet_rule(
            updated,
            &MeetStartInput {
                day_relative: Path::new(rel),
                entry_index: moved_index,
                spec,
                span_rule: SpanRule::Calendar,
                numbers: drop_plan.as_ref().map(|plan| plan.kept.as_slice()),
                now,
                vault: Some(&vault),
                use_event_run: true,
            },
        )?
    };
    planner.stage(day_file, updated)?;
    if let Some(warning) = suggestion_warning {
        warnings.push(warning.into());
    }
    let relative_target = day_file
        .strip_prefix(&request.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.to_path_buf());
    let staged_day = planner.read_existing(day_file)?;
    let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    // Zip the post-image lineup with the kept pre-image numbers; created
    // sessions keep the whole (empty) lineup.
    let (kept, dropped_links) = match drop_plan.as_ref() {
        Some(plan) => (plan.kept.clone(), plan.dropped.clone()),
        None => (Vec::new(), Vec::new()),
    };
    let (tasks, dropped) = if drop_plan.is_some() {
        let (tasks, dropped) = plan_start_rows_json(
            &vault,
            day_file,
            &staged_day,
            moved_index,
            &kept,
            &dropped_links,
        );
        if let Some(plan) = drop_plan.as_ref() {
            warnings.extend(
                plan.warnings.iter().cloned().map(CaptureWarning::from),
            );
        }
        (tasks, dropped)
    } else {
        let links =
            capture_pomodoro_start::list_queued_links(&staged_day, moved_index);
        let rows = capture_pomodoro_start::resolve_queued_links(
            &vault, day_file, &links,
        );
        let tasks = rows
            .iter()
            .map(|row| start_task_json(row, row.index, 0))
            .collect();
        (tasks, Vec::new())
    };
    let task_line = line_spans(&staged_day)
        .get(moved_index)
        .map(|line| line.text.to_string())
        .ok_or_else(|| {
            CaptureError::io(
                "Pomodoro capture invariant failed: started entry is out of range",
            )
        })?;
    let mut drop_list = spec.drop.clone();
    drop_list.sort_unstable();
    let mut summary = PomodoroStartSummary {
        start: start.to_string(),
        end: end.to_string(),
        duration_minutes,
        offset_units: spec.offset_units,
        later_units: spec.later_units,
        pomodoro_name: Some(display_name.clone()),
        pomodoro_line: moved_index + 1,
        created_pomodoro: created,
        time_range: time_range.to_string(),
        tasks: Some(tasks),
        drop: drop_list,
        dropped,
        r#override: None,
        tracked: true,
        off_clock: false,
        clock_note: None,
        event_run: None,
        default_fit: None,
        event_conflict: None,
        event_in_progress: None,
    };
    if let Some(finish) = meet_finish {
        warnings.extend(finish.apply(&mut summary));
    }
    attach_start_event_conflict_with(
        &mut summary,
        &staged_day,
        today,
        spec,
        Some(selector),
        Some(&vault),
        Some(relative_target.as_path()),
    );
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
            text: parsed.body.clone(),
            task_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created: date_string(today),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Started,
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
            pomodoro_name: Some(display_name),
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
            pomodoro_start: Some(summary),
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
        pomodoro_refs: vec![PomodoroBlockRef {
            role: PomodoroBlockRole::Started,
            before: start_before,
            after: Some(moved_index),
        }],
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, NaiveDateTime};

    fn at(date: &str, time: &str) -> (NaiveDateTime, NaiveDate) {
        let today = NaiveDate::parse_from_str(date, "%Y-%m-%d").expect("date");
        let now = NaiveDateTime::parse_from_str(
            &format!("{date} {time}"),
            "%Y-%m-%d %H:%M:%S",
        )
        .expect("datetime");
        (now, today)
    }

    #[test]
    fn previous_session_overdue_mid_session() {
        let (now, today) = at("2026-10-09", "09:32:00");
        assert!(!previous_session_is_overdue("0920-0945", now, today));
    }

    #[test]
    fn previous_session_overdue_exactly_at_end() {
        let (now, today) = at("2026-10-09", "09:45:00");
        assert!(previous_session_is_overdue("0920-0945", now, today));
    }

    #[test]
    fn previous_session_overdue_past_the_end() {
        let (now, today) = at("2026-10-09", "10:00:00");
        assert!(previous_session_is_overdue("0920-0945", now, today));
    }

    #[test]
    fn previous_session_overdue_overnight_wrap_is_not_overdue() {
        let (now, today) = at("2026-10-09", "23:55:00");
        assert!(!previous_session_is_overdue("2350-0015", now, today));
    }

    #[test]
    fn previous_session_overdue_start_later_than_now() {
        let (now, today) = at("2026-10-09", "09:32:00");
        assert!(!previous_session_is_overdue("1000-1025", now, today));
    }

    #[test]
    fn previous_session_overdue_unparsable_range() {
        let (now, today) = at("2026-10-09", "09:32:00");
        assert!(!previous_session_is_overdue("not-a-range", now, today));
        assert!(!previous_session_is_overdue("0920", now, today));
        assert!(!previous_session_is_overdue("abcd-efgh", now, today));
        assert!(!previous_session_is_overdue("0920-99xx", now, today));
    }
}
