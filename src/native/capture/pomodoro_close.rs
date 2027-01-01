//! Pomodoro close planning, summaries, and link/task close items.
use super::*;
use crate::native::task_complete as engine;
use crate::native::task_log_stamp::task_log_stamp;
use crate::native::task_reqs;

pub(super) struct SnapshotCloseVault {
    pub(super) bob_dir: PathBuf,
    pub(super) resolver: vault_links::VaultLinkResolver,
    pub(super) staged: BTreeMap<PathBuf, Option<String>>,
}

impl SnapshotCloseVault {
    pub(super) fn from_planner(
        planner: &CaptureBatchPlanner,
        bob_dir: &Path,
    ) -> Self {
        Self {
            bob_dir: bob_dir.to_path_buf(),
            resolver: vault_links::VaultLinkResolver::new(
                bob_dir.to_path_buf(),
            ),
            staged: planner.staged_snapshot(),
        }
    }

    pub(super) fn from_staged(
        bob_dir: PathBuf,
        staged: BTreeMap<PathBuf, Option<String>>,
    ) -> Self {
        Self {
            resolver: vault_links::VaultLinkResolver::new(bob_dir.clone()),
            bob_dir,
            staged,
        }
    }

    pub(super) fn read_filesystem(
        path: &Path,
    ) -> Result<Option<String>, String> {
        if !path.is_file() {
            return Ok(None);
        }
        std::fs::read_to_string(path)
            .map(Some)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))
    }

    /// The staged-new file a `[[target#^id]]` link names, if exactly one
    /// exists. Only files absent from the filesystem qualify, so notes the
    /// resolver already sees keep their existing resolution.
    pub(super) fn staged_new_target(&self, target: &str) -> Option<PathBuf> {
        let direct = self.bob_dir.join(format!("{target}.md"));
        if self
            .staged
            .get(&direct)
            .is_some_and(|contents| contents.is_some())
            && !direct.is_file()
        {
            return Some(direct);
        }
        if target.contains('/') || target.contains('\\') {
            return None;
        }
        let mut matches = self
            .staged
            .iter()
            .filter(|(path, contents)| {
                contents.is_some()
                    && !path.is_file()
                    && path.file_stem().is_some_and(|stem| stem == target)
            })
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        if matches.len() == 1 {
            matches.pop()
        } else {
            None
        }
    }
}

impl capture_pomodoro_close::CloseVault for SnapshotCloseVault {
    fn bob_dir(&self) -> &Path {
        &self.bob_dir
    }

    fn resolve_target(
        &self,
        from_path: &Path,
        target: &str,
    ) -> vault_links::LinkResolution {
        if target.is_empty() {
            return vault_links::LinkResolution::Found(from_path.to_path_buf());
        }
        // A note created earlier in the same batch exists only in the
        // staged snapshot, where the filesystem resolver cannot see it.
        // Mirror the resolver's direct-join-then-basename order over those
        // staged-new files so same-draft tasks resolve.
        if let Some(path) = self.staged_new_target(target) {
            return vault_links::LinkResolution::Found(path);
        }
        match self.resolver.resolve(from_path, target) {
            vault_links::LinkResolution::Found(path) => {
                // Normalize to absolute so staged keys match the batch
                // planner's absolute paths.
                if path.is_absolute() {
                    vault_links::LinkResolution::Found(path)
                } else {
                    vault_links::LinkResolution::Found(self.bob_dir.join(path))
                }
            }
            other => other,
        }
    }

    fn read_latest(&self, path: &Path) -> Result<Option<String>, String> {
        if let Some(cached) = self.staged.get(path) {
            return Ok(cached.clone());
        }
        if path.is_relative()
            && let Some(cached) = self.staged.get(&self.bob_dir.join(path))
        {
            return Ok(cached.clone());
        }
        // Not yet loaded by the batch planner: the planner has staged
        // nothing for it, so the filesystem is current. A planner-keyed
        // path already carries the vault dir and must not be joined again.
        let filesystem_path =
            if path.is_absolute() || path.starts_with(&self.bob_dir) {
                path.to_path_buf()
            } else {
                self.bob_dir.join(path)
            };
        Self::read_filesystem(&filesystem_path)
    }
}

pub(super) fn format_close_hhmm(minutes: u64) -> String {
    format!("{:02}{:02}", minutes / 60, minutes % 60)
}

pub(super) fn close_day_relative(bob_dir: &Path, day_file: &Path) -> String {
    day_file
        .strip_prefix(bob_dir)
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| day_file.display().to_string())
}

pub(super) fn parse_close_hhmm_range(text: &str) -> Option<(u64, u64)> {
    let (start_text, end_text) = text.split_once('-')?;
    if start_text.len() != 4
        || end_text.len() != 4
        || !start_text.bytes().all(|byte| byte.is_ascii_digit())
        || !end_text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let start = start_text.parse::<u64>().ok()?;
    let end = end_text.parse::<u64>().ok()?;
    let start_minutes = (start / 100) * 60 + (start % 100);
    let end_minutes = (end / 100) * 60 + (end % 100);
    (start_minutes < 1440 && end_minutes < 1440)
        .then_some((start_minutes, end_minutes))
}

pub(super) fn signed_close_delta(end_minutes: u64, closed_at: u64) -> i64 {
    let mut delta = end_minutes as i64 - closed_at as i64;
    while delta <= -720 {
        delta += 1440;
    }
    while delta > 720 {
        delta -= 1440;
    }
    delta
}

pub(super) fn close_no_running_error(
    rel: &str,
    next_name: Option<&str>,
    next_line: Option<usize>,
    link_hint: Option<&str>,
) -> CaptureError {
    let mut message = format!(
        "no running Pomodoro to close: today's ledger (`{rel}`) has no open timed entry"
    );
    if let (Some(name), Some(line)) = (next_name, next_line) {
        let display = if name.is_empty() { "unnamed" } else { name };
        message.push_str(&format!("; next up is {display} at line {line}"));
    } else if let Some(line) = next_line {
        message.push_str(&format!("; next up at line {line}"));
    }
    if link_hint.is_none() && next_line.is_some() {
        message.push_str(" (start it with `=`)");
    }
    if let Some(hint) = link_hint {
        message.push_str(&format!(
            " (to start a session with this task instead, use `{hint}=`)"
        ));
    }
    CaptureError::io(message)
}

/// Pre-image running-entry diagnostics for link/body closes. The link step
/// inserts into _R_'s sub-bullet range, so a close planned afterwards would
/// report shifted line numbers; check before linking instead.
pub(super) fn pre_link_running_error(
    day_contents: &str,
    rel: &str,
    link_hint: &str,
) -> Option<CaptureError> {
    match capture_pomodoro_close::find_running_pomodoro(day_contents) {
        Ok(_) => None,
        Err(find_error) => Some(map_close_plan_error(
            capture_pomodoro_close::PomodoroClosePlanError::FindRunning(
                find_error,
            ),
            rel,
            Some(link_hint),
        )),
    }
}

/// Next-placeholder context from pre-link contents, so link forms keep the
/// "; next up is NAME at line N" tail of the none-running diagnostic.
pub(super) fn close_next_from_contents(
    day_contents: &str,
) -> (Option<String>, Option<usize>) {
    match capture_pomodoro_close::find_running_pomodoro(day_contents) {
        Err(capture_pomodoro_close::FindRunningError::NoneRunning {
            next_name,
            next_line,
        }) => (next_name, next_line),
        _ => (None, None),
    }
}

pub(super) fn map_close_plan_error(
    error: capture_pomodoro_close::PomodoroClosePlanError,
    rel: &str,
    link_hint: Option<&str>,
) -> CaptureError {
    match error {
        capture_pomodoro_close::PomodoroClosePlanError::FindRunning(
            capture_pomodoro_close::FindRunningError::NoSection,
        ) => CaptureError::io("Bob daily note has no Pomodoros section"),
        capture_pomodoro_close::PomodoroClosePlanError::FindRunning(
            capture_pomodoro_close::FindRunningError::NoneRunning {
                next_name,
                next_line,
            },
        ) => close_no_running_error(
            rel,
            next_name.as_deref(),
            next_line,
            link_hint,
        ),
        capture_pomodoro_close::PomodoroClosePlanError::FindRunning(
            capture_pomodoro_close::FindRunningError::Multiple(entries),
        ) => {
            let list = entries
                .iter()
                .map(|entry| {
                    let name = entry
                        .name
                        .as_deref()
                        .filter(|name| !name.is_empty())
                        .unwrap_or("unnamed");
                    format!("{name} at line {}", entry.line)
                })
                .collect::<Vec<_>>()
                .join(", ");
            CaptureError::io(format!(
                "multiple open timed Pomodoros ({list}); finish all but one before closing"
            ))
        }
        capture_pomodoro_close::PomodoroClosePlanError::VaultRead(message) => {
            CaptureError::io(message)
        }
        capture_pomodoro_close::PomodoroClosePlanError::Selection(error) => {
            CaptureError::io(error.to_string())
        }
        capture_pomodoro_close::PomodoroClosePlanError::Reset(message) => {
            CaptureError::io(message)
        }
    }
}

/// Clipboard lines for one close task's human output, aligned with its
/// typed entries and details. Matched from the expanded `CloseLogEntries`
/// (which carry `clip_lines`) by entry text containment and detail text
/// equality; slots that expanded into entries already print as entries.
fn close_task_clip_lines(
    typed_work_log: &[String],
    typed_work_log_details: &[Vec<String>],
    task_index: Option<u32>,
    log: &[capture_language::CloseLogEntry],
) -> (Vec<Vec<String>>, Vec<Vec<Vec<String>>>) {
    let mut entry_clips = Vec::new();
    let mut detail_clips = Vec::new();
    for (position, typed_entry) in typed_work_log.iter().enumerate() {
        // Find the log entry whose text appears in the dated typed entry.
        // Star entries (`all`) match every task by text.
        let mut matched: Option<&capture_language::CloseLogEntry> = None;
        for entry in log {
            if entry.clip_lines.is_empty() {
                // Slots that expanded have no clip_lines; they already
                // print as entries/details.
                let has_detail_clips = entry
                    .detail_clips
                    .iter()
                    .any(|detail| !detail.clip_lines.is_empty());
                if !has_detail_clips {
                    // Still check details below for non-slot details?
                    // For entries with no clips at all, skip unless this
                    // typed entry matches by text and has detail clips.
                    // Fall through to text matching to allow detail-only
                    // matches.
                    if entry.text.is_empty() {
                        continue;
                    }
                }
            }
            // Match by index when both sides name a task number, else by
            // text containment (dated typed entries contain the raw text).
            let index_matches = match (task_index, entry.index) {
                (Some(task_index), Some(entry_index)) => {
                    task_index == entry_index
                }
                _ => true,
            };
            if !index_matches {
                continue;
            }
            if typed_entry.contains(&entry.text)
                || entry.text.contains(typed_entry.as_str())
                || entry.all && typed_entry.contains(&entry.text)
            {
                matched = Some(entry);
                break;
            }
        }
        // Fall back to text-only matching when index matching found nothing
        // (e.g. star entries with no index).
        let matched = matched.or_else(|| {
            log.iter().find(|entry| {
                !entry.clip_lines.is_empty()
                    && !entry.text.is_empty()
                    && typed_entry.contains(&entry.text)
            })
        });
        let clips = matched
            .map(|entry| entry.clip_lines.clone())
            .unwrap_or_default();
        entry_clips.push(clips);
        let typed_details = typed_work_log_details
            .get(position)
            .cloned()
            .unwrap_or_default();
        let mut detail_row = Vec::new();
        for typed_detail in &typed_details {
            let mut found = Vec::new();
            if let Some(entry) = matched {
                for detail in &entry.detail_clips {
                    if detail.clip_lines.is_empty() {
                        continue;
                    }
                    if let Some(text) = entry.details.get(detail.index)
                        && (text == typed_detail
                            || typed_detail.contains(text.as_str()))
                    {
                        found = detail.clip_lines.clone();
                        break;
                    }
                }
                // Fall back to any detail in any log entry with matching
                // text and clips (for star/detail-only matches).
                if found.is_empty() {
                    for other in log {
                        for detail in &other.detail_clips {
                            if detail.clip_lines.is_empty() {
                                continue;
                            }
                            if let Some(text) = other.details.get(detail.index)
                                && text == typed_detail
                            {
                                found = detail.clip_lines.clone();
                                break;
                            }
                        }
                        if !found.is_empty() {
                            break;
                        }
                    }
                }
            }
            detail_row.push(found);
        }
        detail_clips.push(detail_row);
    }
    (entry_clips, detail_clips)
}

pub(super) fn build_close_summary_json(
    spec: &PomodoroCloseSpec,
    day_relative: &str,
    plan: &capture_pomodoro_close::PomodoroClosePlan,
    now: chrono::NaiveDateTime,
    types: Option<&CloseTypes>,
    sized: Option<&SizedCloseStaging>,
) -> (PomodoroCloseSummaryJson, Vec<String>) {
    use chrono::Timelike;
    let running = &plan.summary.running;
    let ledger = &plan.summary.ledger;
    let closed_at_minutes =
        u64::from(now.time().hour()) * 60 + u64::from(now.time().minute());
    let closed_at = format_close_hhmm(closed_at_minutes);
    let mut extra_warnings = Vec::new();
    let (planned, closed, remaining_minutes, decremented_minutes) =
        match &ledger.timing {
            Some(timing) => (
                PomodoroCloseTimingJson {
                    start: format_close_hhmm(timing.planned_start),
                    end: format_close_hhmm(timing.planned_end),
                    duration_minutes: timing.planned_duration,
                    time_range: format!(
                        "{}-{}",
                        format_close_hhmm(timing.planned_start),
                        format_close_hhmm(timing.planned_end)
                    ),
                },
                PomodoroCloseTimingJson {
                    start: format_close_hhmm(timing.closed_start),
                    end: format_close_hhmm(timing.closed_end),
                    duration_minutes: timing.closed_duration,
                    time_range: format!(
                        "{}-{}",
                        format_close_hhmm(timing.closed_start),
                        format_close_hhmm(timing.closed_end)
                    ),
                },
                timing.remaining_minutes,
                timing.decremented_minutes,
            ),
            None => {
                extra_warnings.push(
                    "running Pomodoro time range was left as written: it could not be parsed"
                        .to_string(),
                );
                let (planned_start, planned_end) =
                    parse_close_hhmm_range(&running.time_range)
                        .unwrap_or((0, 0));
                let duration = normalize_minutes(
                    planned_end as i64 - planned_start as i64,
                );
                let remaining =
                    signed_close_delta(planned_end, closed_at_minutes);
                let timing = PomodoroCloseTimingJson {
                    start: format_close_hhmm(planned_start),
                    end: format_close_hhmm(planned_end),
                    duration_minutes: duration,
                    time_range: format!(
                        "{}-{}",
                        format_close_hhmm(planned_start),
                        format_close_hhmm(planned_end)
                    ),
                };
                (timing.clone(), timing, remaining, 0)
            }
        };
    if let Some(timing) = &ledger.timing
        && timing.closed_duration == 0
        && timing.planned_duration > 0
        && signed_close_delta(timing.planned_start, closed_at_minutes) > 0
    {
        extra_warnings.push(format!(
            "{} has not started: it starts at {}, so closing now records a zero-length session; capture `x0` to reset it instead",
            running.name.as_deref().filter(|name| !name.is_empty()).unwrap_or("the running session"),
            format_close_hhmm(timing.planned_start),
        ));
    }
    let tasks = plan
        .summary
        .tasks
        .iter()
        .map(|task| {
            let (clips, detail_clips) = close_task_clip_lines(
                &task.typed_work_log,
                &task.typed_work_log_details,
                task.index,
                &spec.log,
            );
            PomodoroCloseTaskJson {
                role: task.role.as_str(),
                block_link: task.block_link.clone(),
                ledger_line: task.ledger_line,
                index: task.index,
                resolved: task.resolved,
                relative_target: task.relative_target.clone(),
                block_id: task.block_id.clone(),
                text: task.text.clone(),
                previous_status_symbol: task.previous_status_symbol,
                previous_status_name: task.previous_status_name.clone(),
                status_symbol: task.status_symbol,
                status_name: task.status_name.clone(),
                status_changed: task.status_changed,
                carried: task.carried,
                work_log: task.work_log.clone(),
                work_log_created: task.work_log_created,
                typed_work_log: task.typed_work_log.clone(),
                typed_work_log_details: task.typed_work_log_details.clone(),
                typed_work_log_clips: clips,
                typed_work_log_detail_clips: detail_clips,
                warning: task.warning.clone(),
                marks: Vec::new(),
                starts_agents: 0,
            }
        })
        .collect();
    let mut carried_links: Vec<_> = ledger
        .classified_links
        .iter()
        .filter(|link| link.carried)
        .collect();
    // Carry order: worked-on lines in source order, then deferred lines in
    // source order (matching the ledger's carried-lines order).
    carried_links.sort_by_key(|link| {
        let group = match link.role {
            capture_pomodoro_close::LedgerLinkRole::Worked
            | capture_pomodoro_close::LedgerLinkRole::Mentioned => 0,
            capture_pomodoro_close::LedgerLinkRole::Deferred => 1,
            capture_pomodoro_close::LedgerLinkRole::Struck
            | capture_pomodoro_close::LedgerLinkRole::Embedded
            | capture_pomodoro_close::LedgerLinkRole::Dropped => 2,
        };
        (group, link.line)
    });
    let carried = carried_links
        .iter()
        .map(|link| {
            let kind = match link.role {
                capture_pomodoro_close::LedgerLinkRole::Worked => "worked",
                capture_pomodoro_close::LedgerLinkRole::Mentioned => {
                    "mentioned"
                }
                capture_pomodoro_close::LedgerLinkRole::Deferred => "deferred",
                capture_pomodoro_close::LedgerLinkRole::Dropped => "dropped",
                capture_pomodoro_close::LedgerLinkRole::Struck => "struck",
                capture_pomodoro_close::LedgerLinkRole::Embedded => "embedded",
            };
            PomodoroCloseCarriedJson {
                kind,
                text: link.raw_target.clone(),
            }
        })
        .collect();
    let next_pomodoro =
        ledger
            .next_pomodoro
            .as_ref()
            .map(|next| PomodoroCloseNextJson {
                line: next.line,
                name: next.name.clone(),
                time_range: next.time_range.clone(),
                created: next.created,
                placed_last: next.placed_last,
                shed: shed_theme_refs(&ledger.shed, types),
            });
    let task_links: Vec<PomodoroCloseTaskLinkJson> = plan
        .summary
        .task_links
        .iter()
        .map(|link| PomodoroCloseTaskLinkJson {
            index: link.index,
            ledger_line: link.line,
            block_link: link.block_link.clone(),
            block_id: link.block_id.clone(),
            marker: link.marker.as_str(),
            outcome: link.outcome.as_str(),
            source: link.source.as_str(),
            clock: link.clock.map(|clock| PomodoroCloseTaskLinkClockJson {
                class: clock.class.as_str(),
                span: clock.span.text(),
            }),
        })
        .collect();
    // Wildcard selections are lexical intent until the staged lineup has
    // been resolved. Report their concrete selected indices in the close
    // summary while retaining the intent flags for tolerant clients.
    let resolved_park = if spec.park_all {
        task_links
            .iter()
            .filter(|link| link.outcome == "parked")
            .map(|link| link.index)
            .collect()
    } else {
        spec.park.clone()
    };
    let resolved_complete = if spec.complete_all {
        task_links
            .iter()
            .filter(|link| link.outcome == "complete")
            .map(|link| link.index)
            .collect()
    } else {
        spec.complete.clone()
    };
    let size = spec.size.as_ref().zip(sized).map(|(size, staging)| {
        PomodoroCloseSizeJson {
            raw: size.raw.clone(),
            blocks: size.blocks,
            minutes: size.minutes,
            from: PomodoroCloseSizeFromJson {
                time_range: staging.from_time_range.clone(),
                duration_minutes: staging.from_duration,
            },
            delta_minutes: staging.delta_minutes,
        }
    });
    let mut summary = PomodoroCloseSummaryJson {
        raw: spec.raw.clone(),
        size,
        in_progress: spec.in_progress.clone(),
        park: resolved_park,
        park_all: spec.park_all,
        complete: resolved_complete,
        complete_all: spec.complete_all,
        drop: spec.drop.clone(),
        log: plan
            .summary
            .log
            .iter()
            .map(|entry| PomodoroCloseLogEntryJson {
                // Entries resolve before the plan summary is built, so
                // every index is `Some`, including for unnumbered bullets
                // and expanded star copies.
                index: entry
                    .index
                    .expect("resolved close log entries carry an index"),
                text: entry.text.clone(),
                details: entry.details.clone(),
                all: entry.all,
            })
            .collect(),
        task_links,
        pomodoro_line: running.line,
        pomodoro_section_offset: plan.summary.pomodoro_section_offset,
        pomodoro_name: running.name.clone(),
        closed_name: ledger.closed_name.clone(),
        day_relative: day_relative.to_string(),
        entry_line: String::new(),
        planned,
        closed,
        closed_at,
        remaining_minutes,
        decremented_minutes,
        off_clock: plan.off_clock,
        clock_note: plan.clock_note.clone(),
        tasks,
        carried,
        notes: ledger.notes.clone(),
        next_pomodoro,
        unblocked: Vec::new(),
        keep_moving: Vec::new(),
        relation_successors: Vec::new(),
        relation_held: Vec::new(),
        relation_check: None,
        relation_groups: Vec::new(),
        still_blocked: Vec::new(),
        unblocked_check: "checked",
        project_folds: Vec::new(),
        keep_moving_folds: Vec::new(),
    };
    refresh_close_headline(&ledger.contents, &mut summary);
    (summary, extra_warnings)
}

fn emit_close_clock_warning(
    plan: &capture_pomodoro_close::PomodoroClosePlan,
    warnings: &mut Vec<CaptureWarning>,
) {
    if let Some(message) = plan.clock_warning.as_ref()
        && !warnings.iter().any(|warning| {
            matches!(
                warning,
                CaptureWarning::Structured(structured)
                    if structured.code == "pomodoro_clock_mixed"
            )
        })
    {
        warnings.push(CaptureWarning::Structured(StructuredCaptureWarning {
            code: "pomodoro_clock_mixed",
            label: None,
            count: None,
            message: message.clone(),
        }));
    }
    for (code, message) in &plan.clock_diagnostics {
        if warnings.iter().any(|warning| {
            matches!(
                warning,
                CaptureWarning::Structured(structured)
                    if structured.code == *code && structured.message == *message
            )
        }) {
            continue;
        }
        warnings.push(CaptureWarning::Structured(StructuredCaptureWarning {
            code,
            label: None,
            count: None,
            message: message.clone(),
        }));
    }
}

/// Refs for the types a created continuation shed, in name order. Refs
/// come from the catalog the close resolved its types with, so a close
/// planned without naming reports none.
fn shed_theme_refs(
    shed: &[(String, String)],
    types: Option<&CloseTypes>,
) -> Vec<crate::native::pomodoro_themes::ThemeRef> {
    let Some(types) = types else {
        return Vec::new();
    };
    shed.iter()
        .filter_map(|(key, _)| types.refs.iter().find(|r| &r.key == key))
        .cloned()
        .collect()
}

pub(super) fn reject_pomodoro_close_conflicts(
    parsed: &ParsedCaptureText,
    request: &CaptureRequest,
) -> Result<(), CaptureError> {
    if !request.forced_destination_flags.is_empty() {
        return Err(CaptureError::usage(format!(
            "Pomodoro close `=x` cannot be combined with {}; capture the close alone",
            request.forced_destination_flags.join(", ")
        )));
    }
    if request.forced_route.is_some()
        || request.forced_section.is_some()
        || request.forced_sub_bullet_target.is_some()
        || request.forced_drawer.is_some()
    {
        return Err(CaptureError::usage(
            "Pomodoro close `=x` cannot be combined with --route, --section, --task, --task-ref, --drawer, or --clip; capture the close alone",
        ));
    }
    if request.forced_clip.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro close `=x` cannot be combined with --clip; capture the close alone",
        ));
    }
    if parsed.scheduled_offset.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro close `=x` cannot be combined with %s; capture the close alone",
        ));
    }
    if parsed.priority_level.is_some() {
        return Err(CaptureError::usage(
            "Pomodoro close `=x` cannot be combined with %p; capture the close alone",
        ));
    }
    if !parsed.sub_bullets.is_empty() {
        return Err(CaptureError::usage(POMODORO_CLOSE_INTERNAL_BULLETS_ERROR));
    }
    Ok(())
}

pub(super) fn stage_close_plan(
    planner: &mut CaptureBatchPlanner,
    plan: &capture_pomodoro_close::PomodoroClosePlan,
) -> Result<(), CaptureError> {
    for (path, contents) in &plan.changed_files {
        planner.stage(path, contents.clone())?;
    }
    for spawn in &plan.recurring_spawns {
        planner.record_recurring_spawn(
            &spawn.path,
            &spawn.before,
            &spawn.after,
            spawn.line,
        );
    }
    Ok(())
}

/// Outcome of the close successor pass, ready for the summary JSON.
pub(super) struct CloseSuccessorOutcome {
    pub(super) unblocked: Vec<TaskCompleteUnblockedJson>,
    pub(super) keep_moving: Vec<TaskCompleteUnblockedJson>,
    pub(super) relation_successors: Vec<TaskCompleteUnblockedJson>,
    pub(super) relation_held: Vec<RelationHeldJson>,
    pub(super) relation_check: Option<&'static str>,
    pub(super) relation_groups:
        Vec<crate::native::task_complete::RelationOfferGroup>,
    pub(super) still_blocked: Vec<TaskCompleteStillBlockedJson>,
    pub(super) unblocked_check: &'static str,
    pub(super) project_folds: Vec<crate::native::task_complete::ProjectFold>,
    pub(super) keep_moving_folds:
        Vec<crate::native::task_complete::KeepMovingFold>,
    /// Pre-close requirement forests in close order. Attached even when
    /// successor pre-gates skip the dependents lookup.
    pub(super) req_owners:
        Vec<crate::native::task_complete::req_close::ReqCloseOwner>,
    /// Closing continuation for pulled requirement carries. Present
    /// when this close collected owners, including the no-successor
    /// early return.
    pub(super) req_closing: Option<ReqClosingPlacement>,
}

/// 0-based line of the closed entry in the post-close day text: the
/// completed entry with the closed name nearest the pre-image line. The
/// close rewrites the entry in place, so the hint is usually exact; the
/// name/state match keeps it right when lines above shifted.
fn close_entry_line(post_day: &str, closed_name: &str, hint: usize) -> usize {
    let scan = capture_pomodoros::scan(post_day);
    scan.entries
        .iter()
        .filter(|entry| {
            entry.name.as_deref().unwrap_or_default() == closed_name
                && entry.state == capture_pomodoros::PomodoroState::Completed
        })
        .min_by_key(|entry| entry.line.saturating_sub(1).abs_diff(hint))
        .map(|entry| entry.line.saturating_sub(1))
        .unwrap_or(hint)
}

/// Name the successor's continuation in the summary when successor
/// logic created it (§12.5): unless the close already named a created
/// continuation, the first linked row reporting a created entry becomes
/// `next_pomodoro` (`{line, name, time_range: None, created: true}`).
/// Remember a last-entry close that skipped its continuation, so a later
/// same-capture unnamed start can materialize it. Successor-created
/// continuations already leave an open placeholder, so they drop the hint.
fn remember_skipped_continuation(
    planner: &mut CaptureBatchPlanner,
    day_file: &Path,
    plan: &capture_pomodoro_close::PomodoroClosePlan,
    summary: &PomodoroCloseSummaryJson,
) {
    if summary
        .next_pomodoro
        .as_ref()
        .is_some_and(|next| next.created)
    {
        return;
    }
    if let Some(headline) = plan.summary.ledger.skipped_continuation.clone() {
        planner.set_skipped_continuation(day_file, headline);
    }
}

fn name_successor_continuation(
    summary: &mut PomodoroCloseSummaryJson,
    outcome: &CloseSuccessorOutcome,
) {
    if summary
        .next_pomodoro
        .as_ref()
        .is_some_and(|next| next.created)
    {
        return;
    }
    let Some(link) = outcome
        .unblocked
        .iter()
        .chain(outcome.relation_successors.iter())
        .chain(outcome.keep_moving.iter())
        .filter_map(|row| row.link.as_ref())
        .find(|link| link.entry_created)
    else {
        return;
    };
    summary.next_pomodoro = Some(PomodoroCloseNextJson {
        line: link.entry_line,
        name: if link.entry_name.is_empty() {
            None
        } else {
            Some(link.entry_name.clone())
        },
        time_range: None,
        created: true,
        placed_last: false,
        shed: Vec::new(),
    });
}

/// Parked relation events for one close plan
/// (`docs/task-dependencies.md` §12.18): every `parked` task-link outcome
/// whose target resolves, was live-linked on the baseline day, is Pending
/// `[/]` in staged text, and keeps no live link on the post-close day.
/// An unresolved row or a target with another live link raises no event.
/// A target already `[/]` parks again; a target the close completed
/// instead is `[x]`, never `[/]`, so the staged-status check excludes it,
/// and a park never enters C. `baseline` is the §12.2/§12.18 event
/// baseline: the day text after any explicit link step in the same item,
/// before the gesture strikes, moves, or drops links.
fn parked_relation_events(
    bob_dir: &Path,
    planner: &mut CaptureBatchPlanner,
    plan: &capture_pomodoro_close::PomodoroClosePlan,
    baseline: Option<&str>,
    post_day: Option<&str>,
    day_relative: &Path,
    index: &vault_links::NoteIndex,
) -> Vec<engine::RelationEvent> {
    let Some(baseline) = baseline else {
        return Vec::new();
    };
    let Some(post_day) = post_day else {
        return Vec::new();
    };
    let settings = note_tasks::read_settings(bob_dir);
    let baseline_day = engine::DayView::parse(baseline, day_relative, index);
    let post_close_day = engine::DayView::parse(post_day, day_relative, index);
    let mut events = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for link in &plan.summary.task_links {
        if link.outcome != capture_pomodoro_close::TaskLinkOutcome::Parked {
            continue;
        }
        if link.block_id.is_empty() {
            continue;
        }
        // Resolve through the staged note index, exactly as the day views
        // do, so baseline and post-close membership compare identical keys.
        let Some(relative) = index.resolve(Some(day_relative), &link.path_part)
        else {
            continue;
        };
        let key = (relative.clone(), link.block_id.clone());
        if !seen.insert(key.clone()) {
            continue;
        }
        if !baseline_day.live.contains_key(&key) {
            continue;
        }
        let absolute = bob_dir.join(&relative);
        let Ok(Some(contents)) = planner.current_contents(&absolute) else {
            continue;
        };
        let scan = note_tasks::scan(&contents, &settings);
        let BlockIdLookup::Found(task) = scan.by_block_id(&link.block_id)
        else {
            continue;
        };
        if task.status_symbol != '/' {
            continue;
        }
        if post_close_day.live.contains_key(&key) {
            continue;
        }
        let staged_line =
            contents.lines().nth(task.line_index).unwrap_or_default();
        events.push(engine::RelationEvent {
            target: engine::RelationTarget {
                note_path: relative,
                block_id: link.block_id.clone(),
                text: task_complete_display_text(
                    staged_line,
                    &settings.global_filter,
                    Some(&link.block_id),
                ),
            },
            kind: engine::RelationEventKind::Parked,
            slot: None,
        });
    }
    events
}

/// Run recovery and successor linking for a Pomodoro close
/// (`docs/task-dependencies.md` §12): derive C from the close plan's
/// embedded/subtask rows that moved open → Done, derive parked events from
/// `parked` task-link outcomes, run the shared planner once for both with
/// closing anchors on the post-close day text, stage the note edits
/// and successor bullets, and report the rows for the summary JSON.
/// `pre_day` is the §12.2/§12.18 baseline: the day text before this
/// gesture's strikes, moves, or retirement, but after any explicit link
/// step of the same item. A close that completed nothing stages
/// nothing here, so `x` closes that complete nothing stay
/// byte-identical.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_close_successors(
    request: &CaptureRequest,
    today: chrono::NaiveDate,
    planner: &mut CaptureBatchPlanner,
    dependency_ctx: &mut DependencyContext,
    plan: &capture_pomodoro_close::PomodoroClosePlan,
    pre_day: Option<String>,
    day_file: &Path,
    day_relative: &str,
    task_block_refs: &mut Vec<TaskBlockRef>,
) -> Result<CloseSuccessorOutcome, CaptureError> {
    let req_owners = plan.req_owners.clone();
    let empty = |check: &'static str,
                 req_closing: Option<ReqClosingPlacement>| {
        CloseSuccessorOutcome {
            unblocked: Vec::new(),
            keep_moving: Vec::new(),
            relation_successors: Vec::new(),
            relation_held: Vec::new(),
            relation_check: None,
            relation_groups: Vec::new(),
            still_blocked: Vec::new(),
            unblocked_check: check,
            project_folds: Vec::new(),
            keep_moving_folds: Vec::new(),
            req_owners: req_owners.clone(),
            req_closing,
        }
    };
    let bob_dir = &request.bob_dir;
    let settings = note_tasks::read_settings(bob_dir);
    // C: embedded roots plus closed subtasks this close moved open →
    // Done. Plain `x` keeps, parks, defers, and drops never land here.
    let mut predecessors: Vec<engine::CompletedTask> = Vec::new();
    for task in &plan.summary.tasks {
        if !matches!(task.role.as_str(), "embedded" | "subtask") {
            continue;
        }
        if task.status_symbol != Some('x') || !task.status_changed {
            continue;
        }
        if !task.resolved {
            continue;
        }
        let Some(absolute) = task.resolved_path() else {
            continue;
        };
        let Ok(Some(note_text)) = planner.current_contents(absolute) else {
            continue;
        };
        let scan = note_tasks::scan(&note_text, &settings);
        let BlockIdLookup::Found(note_task) = scan.by_block_id(&task.block_id)
        else {
            continue;
        };
        let staged_line = note_text
            .lines()
            .nth(note_task.line_index)
            .unwrap_or_default();
        // Keep root/ancestry data separate from the dependency-ID
        // gate, exactly as for `!`: an ID-less embedded root is retained
        // with an empty `task_id`. Matching still uses only nonempty
        // explicit IDs, and no dependency ID is ever minted here.
        let metadata = crate::native::task_status_hooks::task_metadata(
            staged_line,
            Some(&task.block_id),
        );
        let task_id = metadata.task_id.unwrap_or_default();
        predecessors.push(engine::CompletedTask {
            relative_path: absolute
                .strip_prefix(bob_dir)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| absolute.clone()),
            block_id: task.block_id.clone(),
            task_id,
            text: task_complete_display_text(
                staged_line,
                &settings.global_filter,
                Some(&task.block_id),
            ),
            is_root: task.role.as_str() == "embedded",
        });
    }
    // Trigger (a) reads the staged post-close text of C's notes; the
    // project note may not be in the filtered dependents snapshot.
    let mut note_texts = super::task_complete::staged_completed_note_texts(
        bob_dir,
        planner,
        &predecessors,
    )?;
    super::idea_pairs::add_partners(planner, bob_dir, &mut note_texts)?;
    let tasks_settings =
        crate::native::task_status_hooks::read_tasks_settings(bob_dir);
    // Trigger (c) preload: when C closed a sub-project's `^prj`, load
    // its parent N through the staged planner before the gate. The byte
    // prefilter keeps this (and the catalog index it needs, a full vault
    // walk) off every other close: one resolution plus one read of N,
    // and only for `^prj` closes with a `parent:`.
    let mut note_index = None;
    if engine::closed_prj_may_have_parent(&predecessors, &note_texts) {
        let index = super::task_complete::staged_note_index(
            bob_dir,
            planner,
            dependency_ctx,
        );
        let preload = engine::inspect_pull_ins(
            &predecessors,
            &note_texts,
            &tasks_settings,
            today,
            Some(&index),
        );
        for parent in preload.parent_notes {
            if note_texts.iter().any(|(path, _)| path == &parent) {
                continue;
            }
            let absolute = bob_dir.join(&parent);
            if let Some(contents) = planner.current_contents(&absolute)? {
                note_texts.push((parent, contents));
            }
        }
        super::idea_pairs::add_partners(planner, bob_dir, &mut note_texts)?;
        note_index = Some(index);
    }
    let gate = engine::inspect_pull_ins(
        &predecessors,
        &note_texts,
        &tasks_settings,
        today,
        note_index.as_ref(),
    );
    // Keep-moving G1-G3 pre-gate: no I/O, so a non-leaf close adds no
    // reads. Preserve `pre_day` versus `post_day` for Pomodoro closes.
    let held_notes: Vec<(PathBuf, String)> = note_texts.clone();
    // Both switches gate the trigger itself, so a disabled group costs the
    // close nothing (the config is read only after G1-G3 pass).
    let keep_moving_candidate =
        crate::native::task_complete::keep_moving::keep_moving_pre_gate(
            &predecessors,
            &held_notes,
            pre_day.as_deref(),
            today,
            &tasks_settings,
        ) && dependency_ctx.keep_moving()
            && dependency_ctx.link_unblocked();
    // Cheap relation gate (G0-G3): nonempty successor labels,
    // link_unblocked, and a Done block ID from C or a parked link block
    // ID. No catalog walk or note reads before this gate, so a parked-only
    // close bypasses the old no-successor early return while plain closes
    // that parked and completed nothing still add no reads (SA36).
    let relation_candidate = !dependency_ctx.successor_labels().is_empty()
        && dependency_ctx.link_unblocked()
        && (predecessors.iter().any(|task| !task.block_id.is_empty())
            || plan.summary.task_links.iter().any(|link| {
                link.outcome == capture_pomodoro_close::TaskLinkOutcome::Parked
                    && !link.block_id.is_empty()
            }));
    if !gate.has_candidates
        && !gate.needs_dependents
        && !keep_moving_candidate
        && !relation_candidate
    {
        if req_owners.is_empty() {
            return Ok(empty("checked", None));
        }
        let post_day = planner.current_contents(day_file)?;
        let day_text = post_day.clone().unwrap_or_default();
        let closing = closing_context_for(plan, &day_text);
        return Ok(empty(
            "checked",
            Some(ReqClosingPlacement { closing, day_text }),
        ));
    }
    // The snapshot proves prerequisites closed, so it is built only when a
    // candidate or `^prj` actually carries a `[dependsOn::]` (§12.15).
    let keep_moving_needs_proof = keep_moving_candidate
        && crate::native::task_complete::keep_moving::keep_moving_needs_dependents(
            &predecessors,
            &held_notes,
            &tasks_settings,
        );
    let needs_snapshot = gate.needs_dependents || keep_moving_needs_proof;
    if relation_candidate {
        let mut ids: Vec<&str> = predecessors
            .iter()
            .map(|task| task.block_id.as_str())
            .filter(|id| !id.is_empty())
            .collect();
        for link in &plan.summary.task_links {
            if link.outcome == capture_pomodoro_close::TaskLinkOutcome::Parked
                && !link.block_id.is_empty()
            {
                ids.push(link.block_id.as_str());
            }
        }
        dependency_ctx.remember_relation_event_ids(ids);
    }
    let mut unblocked_check = "checked";
    let snapshot = if needs_snapshot {
        let overlay =
            super::task_complete::staged_overlay_map(bob_dir, planner);
        if !dependency_ctx
            .dependents_snapshot()
            .snapshot_complete(&overlay)
        {
            // An incomplete snapshot is non-fatal: the close still
            // succeeds with legacy recovery suppressed, but KM31's
            // independently safe keep-moving rows still offer.
            unblocked_check = "unavailable";
            Vec::new()
        } else {
            staged_snapshot_for_recovery(bob_dir, planner, dependency_ctx)
        }
    } else {
        // Trigger (a) with no dependency fields needs only C's staged
        // project text, so skip the dependents snapshot entirely.
        Vec::new()
    };
    let post_day = planner.current_contents(day_file)?;
    let closing =
        closing_context_for(plan, post_day.as_deref().unwrap_or_default());
    let continuation_name = closing.continuation_name.clone();
    let closed_line = closing.closed_line;
    let continuation = closing.continuation.clone();
    if note_index.is_none() {
        note_index = Some(super::task_complete::staged_note_index(
            bob_dir,
            planner,
            dependency_ctx,
        ));
    }
    let index = note_index.as_ref().expect("index built above");
    // Parked events (§12.18) derive from `parked` task-link outcomes,
    // independently of C; Done events derive from C inside the engine.
    // Done plus parked share exactly one engine invocation and selection
    // space, with the closing continuation as the parked anchor.
    let mut relation = None;
    if relation_candidate {
        let parked_events = parked_relation_events(
            bob_dir,
            planner,
            plan,
            pre_day.as_deref(),
            post_day.as_deref(),
            Path::new(day_relative),
            index,
        );
        let done_events =
            engine::relation_events_for_planner(&predecessors, &[]);
        if let Some(read) = super::relation_sources::collect_relation_sources(
            dependency_ctx,
            planner,
            bob_dir,
            &done_events,
            &parked_events,
            &note_texts,
            &tasks_settings,
            index,
        )? {
            super::task_complete::overlay_note_texts(
                &mut note_texts,
                read.source_notes,
            );
            super::task_complete::overlay_note_texts(
                &mut note_texts,
                read.target_notes,
            );
            // Dependency proof already lives in `snapshot` on the
            // needs_snapshot path; overlay only paths the snapshot does
            // not already carry.
            let snapshot_paths: std::collections::BTreeSet<&PathBuf> =
                snapshot.iter().map(|(path, _)| path).collect();
            let missing_dependency_notes: Vec<(PathBuf, String)> = read
                .dependency_notes
                .into_iter()
                .filter(|(path, _)| !snapshot_paths.contains(path))
                .collect();
            super::task_complete::overlay_note_texts(
                &mut note_texts,
                missing_dependency_notes,
            );
            relation = Some(read.input);
        }
    }
    let input = engine::SuccessorInput {
        bob_dir: Some(bob_dir),
        completed: predecessors,
        snapshot,
        note_texts,
        pre_day: pre_day.clone(),
        post_day: post_day.clone(),
        closing: Some(engine::ClosingContext {
            continuation_name,
            closed_line,
            continuation,
        }),
        day_relative: PathBuf::from(day_relative),
        today,
        tasks_settings: &tasks_settings,
        note_settings: &settings,
        link_unblocked: dependency_ctx.link_unblocked(),
        keep_moving: dependency_ctx.keep_moving(),
        snapshot_complete: unblocked_check != "unavailable",
        relation,
        selection: request.selection.clone(),
        index,
    };
    let successor_plan =
        engine::plan_successors(input, &mut planner.id_reservations)
            .map_err(CaptureError::io)?;
    // The engine enforces the unavailable-snapshot boundary itself:
    // legacy verdicts are suppressed before writes, while KM31
    // keep-moving rows survive. No caller-side clearing.
    for (relative_path, text) in &successor_plan.changed_files {
        planner.stage(&bob_dir.join(relative_path), text.clone())?;
    }
    if let Some(updated_day) = successor_plan.new_day_text.clone() {
        planner.stage(day_file, updated_day)?;
    }
    let clean_row_text = |text: &str, block_id: &str| {
        note_tasks::clean_description(
            text,
            &settings.global_filter,
            if block_id.is_empty() {
                None
            } else {
                Some(block_id)
            },
        )
    };
    let map_row = |dependent: &engine::UnblockedRow| {
        unblocked_row_json(
            dependent,
            bob_dir,
            day_relative,
            &settings.global_filter,
        )
    };
    let unblocked = successor_plan
        .unblocked
        .iter()
        .map(&map_row)
        .collect::<Vec<_>>();
    let keep_moving = successor_plan
        .keep_moving
        .iter()
        .map(&map_row)
        .collect::<Vec<_>>();
    let relation_successors = successor_plan
        .relation_successors
        .iter()
        .map(&map_row)
        .collect::<Vec<_>>();
    let relation_held = successor_plan
        .relation_held
        .iter()
        .map(|held| {
            relation_held_row_json(held, bob_dir, &settings.global_filter)
        })
        .collect::<Vec<_>>();
    let relation_check = relation_check_json(
        successor_plan.relation_check,
        &relation_successors,
        &relation_held,
    );
    let still_blocked = successor_plan
        .still_blocked
        .iter()
        .map(|blocked| TaskCompleteStillBlockedJson {
            note_path: display_relative(&blocked.note_path),
            block_id: blocked.block_id.clone(),
            line: blocked.line,
            text: clean_row_text(&blocked.text, &blocked.block_id),
            agent_ids: crate::native::task_agent_ids::row_ids(
                bob_dir,
                &display_relative(&blocked.note_path),
                &blocked.block_id,
                &clean_row_text(&blocked.text, &blocked.block_id),
                None,
            ),
            status_symbol: blocked.status_symbol,
            status_name: status_name_for(bob_dir, blocked.status_symbol),
            reason: blocked.reason,
            waits_on: blocked.waits_on,
            scheduled: blocked.scheduled.clone(),
            project: blocked
                .project
                .as_ref()
                .map(|path| display_relative(path)),
            trigger: blocked.trigger,
            marks: Vec::new(),
        })
        .collect::<Vec<_>>();
    // Task blocks: successors keep the unblocked role, as for `!`;
    // keep-moving picks keep the keep-moving role.
    for dependent in &successor_plan.unblocked {
        let absolute_path = bob_dir.join(&dependent.note_path);
        let rel = display_relative(&dependent.note_path);
        let mut stem = dependent.note_path.clone();
        stem.set_extension("");
        push_unblocked_ref(
            task_block_refs,
            absolute_path,
            rel,
            display_relative(&stem),
            dependent.line.saturating_sub(1),
            if dependent.block_id.is_empty() {
                None
            } else {
                Some(dependent.block_id.clone())
            },
        );
    }
    for dependent in &successor_plan.keep_moving {
        if dependent.link.is_none() {
            continue;
        }
        let absolute_path = bob_dir.join(&dependent.note_path);
        let rel = display_relative(&dependent.note_path);
        let mut stem = dependent.note_path.clone();
        stem.set_extension("");
        super::task_complete::push_keep_moving_ref(
            task_block_refs,
            absolute_path,
            rel,
            display_relative(&stem),
            dependent.line.saturating_sub(1),
            if dependent.block_id.is_empty() {
                None
            } else {
                Some(dependent.block_id.clone())
            },
        );
    }
    for dependent in &successor_plan.relation_successors {
        if dependent.link.is_none() {
            continue;
        }
        let absolute_path = bob_dir.join(&dependent.note_path);
        let rel = display_relative(&dependent.note_path);
        let mut stem = dependent.note_path.clone();
        stem.set_extension("");
        super::task_complete::push_relation_successor_ref(
            task_block_refs,
            absolute_path,
            rel,
            display_relative(&stem),
            dependent.line.saturating_sub(1),
            if dependent.block_id.is_empty() {
                None
            } else {
                Some(dependent.block_id.clone())
            },
        );
    }
    let adjusted =
        crate::native::task_complete::req_placement::closing_after_successors(
            &closing,
            &successor_plan,
        );
    let day_text = successor_plan
        .new_day_text
        .clone()
        .or_else(|| post_day.clone())
        .unwrap_or_default();
    let req_closing = (!req_owners.is_empty()).then_some(ReqClosingPlacement {
        closing: adjusted,
        day_text,
    });
    Ok(CloseSuccessorOutcome {
        unblocked,
        keep_moving,
        relation_successors,
        relation_held,
        relation_check,
        relation_groups: successor_plan.relation_groups.clone(),
        still_blocked,
        unblocked_check,
        project_folds: successor_plan.project_folds.clone(),
        keep_moving_folds: successor_plan.keep_moving_folds.clone(),
        req_owners,
        req_closing,
    })
}

fn closing_context_for(
    plan: &capture_pomodoro_close::PomodoroClosePlan,
    post_day: &str,
) -> engine::ClosingContext {
    let ledger = &plan.summary.ledger;
    let closed_name = ledger.closed_name.clone().unwrap_or_default();
    let continuation_name =
        ledger.continuation_name.clone().unwrap_or_default();
    let closed_line = close_entry_line(
        post_day,
        &closed_name,
        plan.summary.running.line.saturating_sub(1),
    );
    let continuation = ledger
        .next_pomodoro
        .as_ref()
        .filter(|next| next.created)
        .map(|next| engine::ClosingContinuation {
            line: next.line,
            created: true,
        });
    engine::ClosingContext {
        continuation_name,
        closed_line,
        continuation,
    }
}

/// BLOCKS-mirror rows for a close carrying new-task dependencies:
/// the projection rows plus the mint with its inserted line patched
/// (`docs/task-dependencies.md` §14.11).
fn close_dependencies_blocks(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    close_dependencies: &Option<(String, PlannedDependencyUpdateParts)>,
) -> (
    Vec<BlocksLineUpdateJson>,
    Option<MintedDependentBlockIdJson>,
) {
    let Some((task_line, parts)) = close_dependencies.as_ref() else {
        return (Vec::new(), None);
    };
    let minted = parts.blocks.minted.clone().map(|mint| {
        match locate_new_task_ref(planner, bob_dir, parts, task_line) {
            Some(tracked) => MintedDependentBlockIdJson {
                line: tracked.line + 1,
                ..mint
            },
            None => mint,
        }
    });
    (parts.blocks.updates.clone(), minted)
}

pub(super) fn build_reset_summary_json(
    raw: &str,
    day_relative: &str,
    reset: &capture_pomodoro_close::ResetPlan,
) -> PomodoroResetSummaryJson {
    PomodoroResetSummaryJson {
        raw: raw.to_string(),
        day_relative: day_relative.to_string(),
        pomodoro_name: reset.pomodoro_name.clone(),
        previous_pomodoro_line: reset.previous_pomodoro_line,
        pomodoro_line: reset.pomodoro_line,
        previous_entry_line: reset.previous_entry_line.clone(),
        entry_line: reset.entry_line.clone(),
        previous_time_range: reset.previous_time_range.clone(),
        time_range: None,
        created_pomodoro: false,
        moved: reset.moved,
    }
}

pub(super) fn stage_reset_plan(
    planner: &mut CaptureBatchPlanner,
    day_file: &Path,
    reset: &capture_pomodoro_close::ResetPlan,
) -> Result<(), CaptureError> {
    planner.stage(day_file, reset.contents.clone())?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn plan_reset_link_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    today: chrono::NaiveDate,
    planner: &mut CaptureBatchPlanner,
    _warnings: &mut Vec<CaptureWarning>,
    day_file: &Path,
    rel: &str,
    reset: &capture_pomodoro_close::ResetPlan,
    close_spec: &PomodoroCloseSpec,
    route: &str,
    block_id: &str,
    target: &Path,
    rel_target: &Path,
    staged_task_contents: &str,
    updated_task: &note_tasks::NoteTask,
    settings: &note_tasks::NoteTaskSettings,
    action: &'static str,
    source: Option<PomodoroLinkEndpoint>,
    _destination: PomodoroLinkEndpoint,
    link_placement: Option<Placement>,
    created: String,
    previous_task_line: String,
    previous_status_symbol: char,
    previous_status_name: String,
    schedule_log: Option<capture_schedule_log::ScheduleLog>,
    task_description: String,
    dropped_dependencies: Vec<DroppedDependencyJson>,
    task_block_ref: Option<TaskBlockRef>,
    blocks_updates: Vec<BlocksLineUpdateJson>,
) -> Result<PlannedCaptureItem, CaptureError> {
    stage_reset_plan(planner, day_file, reset)?;
    let summary = build_reset_summary_json(&close_spec.raw, rel, reset);
    let mut pomodoro_refs = vec![PomodoroBlockRef::at(
        PomodoroBlockRole::Reset,
        reset.previous_pomodoro_line.saturating_sub(1),
        reset.pomodoro_line.saturating_sub(1),
    )];
    if let Some(moved) = source.as_ref() {
        pomodoro_refs.push(PomodoroBlockRef::unlinked_before(
            moved.line.saturating_sub(1),
        ));
    }
    let final_task_line =
        final_task_line_for(planner, &request.bob_dir, route, block_id)
            .unwrap_or_else(|| {
                staged_task_contents
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string()
            });
    let (final_status_symbol, final_status_name) = {
        let target_path = request.bob_dir.join(rel_target);
        let contents = planner
            .current_contents(&target_path)
            .ok()
            .flatten()
            .unwrap_or_default();
        let scan = note_tasks::scan(&contents, settings);
        match scan.by_block_id(block_id) {
            BlockIdLookup::Found(task) => {
                (task.status_symbol, task.status_name.clone())
            }
            _ => (updated_task.status_symbol, updated_task.status_name.clone()),
        }
    };
    // Reset clears the timing payload: the link destination is untimed
    // (null), not the old closed range.
    let destination = PomodoroLinkEndpoint {
        line: reset.pomodoro_line,
        name: reset.pomodoro_name.clone(),
        time_range: None,
        role: Some("current"),
        placed_type: None,
        merged: None,
    };
    let block_link = format!("[[{route}#^{block_id}]]");
    let day_file_label = day_file.display().to_string();
    let _ = today;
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
            routed: true,
            route: Some(route.to_string()),
            route_label: route_label(route),
            relative_target: rel_target.to_string_lossy().into_owned(),
            target: target.display().to_string(),
            text: String::new(),
            task_line: final_task_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created,
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Linked,
            sub_bullets: Vec::new(),
            notes: Vec::new(),
            drawers: Vec::new(),
            clip: None,
            clips: Vec::new(),
            schedule_log,
            block_id: Some(block_id.to_string()),
            day_file: Some(day_file_label),
            block_link: Some(block_link),
            pomodoro_link_placement: link_placement,
            parent_line: None,
            parent_text: None,
            drawer: None,
            task_line_todos: Default::default(),
            marks: Vec::new(),
            preview_rows: Vec::new(),
            parent_status_symbol: None,
            parent_status_name: None,
            toggle_direction: None,
            previous_task_line: Some(previous_task_line),
            status_symbol: Some(final_status_symbol),
            status_name: Some(final_status_name),
            previous_status_symbol: Some(previous_status_symbol),
            previous_status_name: Some(previous_status_name),
            pomodoro_name: reset.pomodoro_name.clone(),
            creates_pomodoro: Some(false),
            pomodoro_already_linked: None,
            removed_pomodoro_links: None,
            removed_scheduled: None,
            pomodoro_selector_unused: None,
            toggle_behavior: None,
            status_changed: Some(previous_status_symbol != final_status_symbol),
            pomodoro_link_action: Some(action),
            pomodoro_link_source: source,
            pomodoro_link_destination: Some(destination),
            project_note: None,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            pomodoro_reset: Some(summary),
            dependency_update: None,
            consumed_links: Vec::new(),
            task_complete: None,
            took: None,
            past_record: None,
            toggle_task_description: Some(task_description),
            r#ref: None,
            gmail: Vec::new(),
            link_guard: None,
            dropped_dependencies,
            blocks_line_updates: blocks_updates,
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
        pomodoro_refs,
        task_block_refs: task_block_ref.into_iter().collect(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn plan_reset_task_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    today: chrono::NaiveDate,
    planner: &mut CaptureBatchPlanner,
    day_file: &Path,
    rel: &str,
    reset: &capture_pomodoro_close::ResetPlan,
    close_spec: &PomodoroCloseSpec,
    route: &str,
    block_id: &str,
    capture_block: &str,
    placement: Placement,
    close_dependencies: Option<(String, PlannedDependencyUpdateParts)>,
    link_source: Option<PomodoroLinkEndpoint>,
    running_dest: PomodoroLinkEndpoint,
) -> Result<PlannedCaptureItem, CaptureError> {
    stage_reset_plan(planner, day_file, reset)?;
    let summary = build_reset_summary_json(&close_spec.raw, rel, reset);
    let _ = running_dest;
    let mut pomodoro_refs = vec![PomodoroBlockRef::at(
        PomodoroBlockRole::Reset,
        reset.previous_pomodoro_line.saturating_sub(1),
        reset.pomodoro_line.saturating_sub(1),
    )];
    if let Some(moved) = link_source.as_ref() {
        pomodoro_refs.push(PomodoroBlockRef::unlinked_before(
            moved.line.saturating_sub(1),
        ));
    }
    let final_task_line =
        final_task_line_for(planner, &request.bob_dir, route, block_id)
            .unwrap_or_else(|| {
                capture_block.lines().next().unwrap_or("").to_string()
            });
    let (final_status_symbol, final_status_name) = {
        let target_path = request.bob_dir.join(relative_target(Some(route)));
        let contents = planner
            .current_contents(&target_path)
            .ok()
            .flatten()
            .unwrap_or_default();
        let settings = note_tasks::read_settings(&request.bob_dir);
        let scan = note_tasks::scan(&contents, &settings);
        match scan.by_block_id(block_id) {
            BlockIdLookup::Found(task) => {
                (Some(task.status_symbol), Some(task.status_name.clone()))
            }
            _ => (None, None),
        }
    };
    let day_file_label = day_file.display().to_string();
    let block_link = format!("[[{route}#^{block_id}]]");
    let destination = PomodoroLinkEndpoint {
        line: reset.pomodoro_line,
        name: reset.pomodoro_name.clone(),
        time_range: None,
        role: Some("current"),
        placed_type: None,
        merged: None,
    };
    let relative_target_path = relative_target(Some(route));
    let target_path = request.bob_dir.join(&relative_target_path);
    let (reset_blocks_updates, reset_blocks_minted) = close_dependencies_blocks(
        planner,
        &request.bob_dir,
        &close_dependencies,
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
            routed: true,
            route: Some(route.to_string()),
            route_label: route_label(route),
            relative_target: relative_target_path
                .to_string_lossy()
                .into_owned(),
            target: target_path.display().to_string(),
            text: parsed.body.clone(),
            task_line: final_task_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created: date_string(today),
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
            block_id: Some(block_id.to_string()),
            day_file: Some(day_file_label),
            block_link: Some(block_link),
            pomodoro_link_placement: Some(placement),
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
            status_symbol: final_status_symbol,
            status_name: final_status_name,
            previous_status_symbol: Some(' '),
            previous_status_name: Some("Ready".to_string()),
            pomodoro_name: reset.pomodoro_name.clone(),
            creates_pomodoro: None,
            pomodoro_already_linked: None,
            removed_pomodoro_links: None,
            removed_scheduled: None,
            pomodoro_selector_unused: None,
            toggle_behavior: None,
            status_changed: Some(true),
            pomodoro_link_action: Some("linked"),
            pomodoro_link_source: None,
            pomodoro_link_destination: Some(destination),
            project_note: None,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            pomodoro_reset: Some(summary),
            dependency_update: close_dependencies
                .as_ref()
                .map(|(_, parts)| parts.summary.clone()),
            consumed_links: Vec::new(),
            task_complete: None,
            took: None,
            past_record: None,
            toggle_task_description: None,
            r#ref: None,
            gmail: Vec::new(),
            link_guard: None,
            dropped_dependencies: Vec::new(),
            blocks_line_updates: reset_blocks_updates,
            minted_dependent_block_id: reset_blocks_minted,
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
        pomodoro_refs,
        task_block_refs: match close_dependencies.as_ref() {
            Some((task_line, parts)) => {
                let mut refs = parts.target_refs.clone();
                if let Some(tracked) = locate_new_task_ref(
                    planner,
                    &request.bob_dir,
                    parts,
                    task_line,
                ) {
                    refs.insert(0, tracked);
                }
                refs
            }
            None => Vec::new(),
        },
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn plan_reset_whole_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    spec: PomodoroCloseSpec,
    today: chrono::NaiveDate,
    planner: &mut CaptureBatchPlanner,
    day_file: &Path,
    rel: &str,
    reset: &capture_pomodoro_close::ResetPlan,
) -> Result<PlannedCaptureItem, CaptureError> {
    stage_reset_plan(planner, day_file, reset)?;
    let summary = build_reset_summary_json(&spec.raw, rel, reset);
    let pomodoro_refs = vec![PomodoroBlockRef::at(
        PomodoroBlockRole::Reset,
        reset.previous_pomodoro_line.saturating_sub(1),
        reset.pomodoro_line.saturating_sub(1),
    )];
    let relative_target = day_file
        .strip_prefix(&request.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.to_path_buf());
    let _ = parsed;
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
            task_line: summary.entry_line.clone(),
            kind: "pomodoro_reset",
            fanout: None,
            created: date_string(today),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Updated,
            sub_bullets: Vec::new(),
            notes: Vec::new(),
            drawers: Vec::new(),
            clip: None,
            clips: Vec::new(),
            schedule_log: None,
            block_id: None,
            day_file: Some(day_file.display().to_string()),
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
            pomodoro_name: summary.pomodoro_name.clone(),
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
            pomodoro_reset: Some(summary),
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
        pomodoro_refs,
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    })
}

pub(super) fn final_task_line_for(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    route: &str,
    block_id: &str,
) -> Option<String> {
    let target = bob_dir.join(relative_target(Some(route)));
    let contents = planner.current_contents(&target).ok()??;
    let settings = note_tasks::read_settings(bob_dir);
    let scan = note_tasks::scan(&contents, &settings);
    match scan.by_block_id(block_id) {
        BlockIdLookup::Found(task) => line_text_at(&contents, task.line_index)
            .ok()
            .map(str::to_string),
        _ => None,
    }
}

/// Convert a parsed `x[<N>][*<P>][!<M>][~<K>]` spec into the planner's
/// selection. Plain `x` yields `None`, so the close runs exactly as before
/// while still reporting the numbered lineup. A spec with lists or typed
/// Work Log entries yields a selection. `in_progress` stays `None` when no
/// `<N>` was typed, even for `x*2`; parked numbers are never unioned into
/// it.
fn selection_from_spec(
    spec: &PomodoroCloseSpec,
) -> Option<capture_pomodoro_close::CloseSelection> {
    if !spec.has_selection() && !spec.has_log() {
        return None;
    }
    Some(
        capture_pomodoro_close::CloseSelection::new(
            spec.in_progress
                .clone()
                .map(|numbers| numbers.into_iter().collect()),
            spec.park.iter().copied().collect(),
            spec.complete.iter().copied().collect(),
            spec.drop.iter().copied().collect(),
            spec.raw.clone(),
        )
        .with_all(spec.park_all, spec.complete_all)
        .with_log(spec.log.clone()),
    )
}

/// Sized-close staging: the sized day text, the close datetime `C`, and
/// the `size.from` / `delta_minutes` JSON inputs.
pub(super) struct SizedCloseStaging {
    pub(super) sized_contents: String,
    pub(super) close_now: chrono::NaiveDateTime,
    pub(super) from_time_range: String,
    pub(super) from_duration: u64,
    pub(super) delta_minutes: i64,
}

/// Pure sized-close timing for direct boundary and midnight tests.
/// `wall_minutes` is `T` (0..1440), `start_minutes` is `S`, `blocks` is `N`.
/// Returns `(elapsed `e`, fits, sized end `E'`, lag `e - m`)` with `e`
/// normalized into `(-720, 720]` exactly like `close_timing`.
pub(crate) fn sized_close_timing(
    start_minutes: u64,
    wall_minutes: u64,
    blocks: u32,
) -> (i64, u32, u64, i64) {
    let minutes = u64::from(blocks).saturating_mul(5);
    let elapsed = capture_pomodoro_close::signed_minute_delta(
        wall_minutes,
        start_minutes,
    );
    let fits = if elapsed <= 0 {
        0
    } else {
        u32::try_from((elapsed + 4) / 5).unwrap_or(u32::MAX)
    };
    let sized_end = (start_minutes + minutes) % 1440;
    let lag = elapsed - i64::try_from(minutes).unwrap_or(i64::MAX);
    (elapsed, fits, sized_end, lag)
}

fn sized_close_extra(
    size: &crate::native::capture_language::CloseSize,
    elapsed: Option<i64>,
    fits: Option<u32>,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let mut size_map = serde_json::Map::new();
    size_map.insert(
        "raw".to_string(),
        serde_json::Value::String(size.raw.clone()),
    );
    size_map.insert(
        "blocks".to_string(),
        serde_json::Value::Number(size.blocks.into()),
    );
    size_map.insert(
        "minutes".to_string(),
        serde_json::Value::Number(size.minutes.into()),
    );
    if let Some(elapsed) = elapsed {
        size_map.insert(
            "elapsed_minutes".to_string(),
            serde_json::Value::Number(elapsed.into()),
        );
    }
    if let Some(fits) = fits {
        size_map.insert(
            "fits_blocks".to_string(),
            serde_json::Value::Number(fits.into()),
        );
    }
    let mut extra = serde_json::Map::new();
    extra.insert(
        "close_size".to_string(),
        serde_json::Value::Object(size_map),
    );
    Some(extra)
}

fn sized_not_elapsed_error(
    spec_raw: &str,
    size: &crate::native::capture_language::CloseSize,
    running_name: Option<&str>,
    start_minutes: u64,
    elapsed: i64,
    fits: u32,
) -> CaptureError {
    let display = running_name
        .filter(|name| !name.is_empty())
        .unwrap_or("the running session");
    let start_text = format_close_hhmm(start_minutes);
    let minutes = size.minutes;
    let first = if elapsed == 0 {
        format!(
            "`{spec_raw}` asks for {minutes}m, but {display} started at {start_text} and has run 0m; nothing was written"
        )
    } else {
        format!(
            "`{spec_raw}` asks for {minutes}m, but {display} has run {elapsed}m since {start_text}; nothing was written"
        )
    };
    let second = if fits == 0 {
        "`x0` resets it".to_string()
    } else {
        let at = format_close_hhmm(
            (start_minutes + u64::from(fits).saturating_mul(5)) % 1440,
        );
        format!("`{fits}x` closes at {at} · `x` closes now")
    };
    let message = format!("{first}\n  {second}");
    let mut error =
        CaptureError::usage_code(message, "pomodoro_close_size_not_elapsed");
    error.extra = sized_close_extra(size, Some(elapsed), Some(fits));
    error
}

fn sized_not_started_error(
    spec_raw: &str,
    size: &crate::native::capture_language::CloseSize,
    running_name: Option<&str>,
    start_minutes: u64,
) -> CaptureError {
    let display = running_name
        .filter(|name| !name.is_empty())
        .unwrap_or("the running session");
    let start_text = format_close_hhmm(start_minutes);
    let message = format!(
        "`{spec_raw}` cannot size {display}: it starts at {start_text} and has not begun; nothing was written\n  `x0` resets it"
    );
    let mut error =
        CaptureError::usage_code(message, "pomodoro_close_size_not_started");
    error.extra = sized_close_extra(size, None, None);
    error
}

fn sized_unparseable_error(
    spec_raw: &str,
    size: &crate::native::capture_language::CloseSize,
    running_name: Option<&str>,
) -> CaptureError {
    let display = running_name
        .filter(|name| !name.is_empty())
        .map(|name| format!("{name}'s"))
        .unwrap_or_else(|| "the running session's".to_string());
    let message = format!(
        "`{spec_raw}` needs {display} time range, but it could not be parsed; nothing was written\n  fix the range, or close with `x`"
    );
    let mut error =
        CaptureError::usage_code(message, "pomodoro_close_size_unparseable");
    error.extra = sized_close_extra(size, None, None);
    error
}

/// Stage exactly `5N` minutes from the running session start on staged
/// daily text, returning the sized text, the close datetime `C`, and the
/// `size.from` / delta inputs. Refuses without writing on unparseable,
/// not-started, or not-elapsed ranges. For unsized specs the contents and
/// `now` pass through untouched.
pub(super) fn stage_sized_pomodoro_close(
    staged: &str,
    running_line: usize,
    running_name: Option<&str>,
    spec_raw: &str,
    size: Option<&crate::native::capture_language::CloseSize>,
    now: chrono::NaiveDateTime,
) -> Result<Option<SizedCloseStaging>, CaptureError> {
    use chrono::Timelike;
    let Some(size) = size else {
        return Ok(None);
    };
    let spans = line_spans(staged);
    let line_texts = spans.iter().map(|span| span.text).collect::<Vec<_>>();
    let entry_index = running_line.saturating_sub(1);
    let headline = line_texts.get(entry_index).copied().unwrap_or("");
    let Some(range) = parse_adjustment_range(headline) else {
        return Err(sized_unparseable_error(spec_raw, size, running_name));
    };
    let start_minutes = range.start_minutes;
    let wall_minutes = u64::from(now.hour()) * 60 + u64::from(now.minute());
    let minutes = u64::from(size.minutes);
    let (elapsed, fits, sized_end, lag) =
        sized_close_timing(start_minutes, wall_minutes, size.blocks);
    if elapsed < 0 {
        return Err(sized_not_started_error(
            spec_raw,
            size,
            running_name,
            start_minutes,
        ));
    }
    if i64::try_from(minutes).unwrap_or(i64::MAX) - elapsed >= 5 {
        return Err(sized_not_elapsed_error(
            spec_raw,
            size,
            running_name,
            start_minutes,
            elapsed,
            fits,
        ));
    }
    let from_duration = adjustment_duration_for_range(&range);
    let from_time_range = format!(
        "{}-{}",
        format_close_hhmm(range.start_minutes),
        format_close_hhmm(range.end_minutes)
    );
    let delta_minutes =
        i64::try_from(minutes).unwrap_or(i64::MAX) - from_duration as i64;
    let new_end = u16::try_from(sized_end).unwrap_or(0);
    let new_range_text =
        format_adjusted_range(start_minutes, new_end, minutes, &range.metadata);
    let segment_start = if entry_index == 0 {
        0
    } else {
        spans.get(entry_index - 1).map(|span| span.end).unwrap_or(0)
    };
    let Some(sized_contents) =
        splice_adjusted_range(staged, segment_start, &range, &new_range_text)
    else {
        return Err(CaptureError::io(
            "Pomodoro close invariant failed: target range is not on a character boundary",
        ));
    };
    let base = now
        .with_second(0)
        .and_then(|value| value.with_nanosecond(0))
        .unwrap_or(now);
    let lag_minutes = lag.max(0);
    let close_now = if lag_minutes > 0 {
        base.checked_sub_signed(chrono::Duration::minutes(lag_minutes))
            .unwrap_or(base)
    } else {
        base
    };
    Ok(Some(SizedCloseStaging {
        sized_contents,
        close_now,
        from_time_range,
        from_duration,
        delta_minutes,
    }))
}

pub(super) struct CloseLogClipOutcome {
    pub(super) clip: Option<capture_clip::ClipOutput>,
    pub(super) clips: Vec<ClipSiteJson>,
    pub(super) clip_plans: Vec<capture_clip::ClipPlan>,
}

fn clip_body_lines(output: &capture_clip::ClipOutput) -> Vec<String> {
    output
        .lines
        .iter()
        .map(|line| {
            let trimmed = line.trim_start();
            trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
                .unwrap_or(trimmed)
                .to_string()
        })
        .collect()
}

/// Work Log `clips[].target` via the shared menu destination core.
/// Detail slots replace their bullet (`here, in place of this bullet`);
/// entry slots and empty parents name the one-entry-per-line destination;
/// entries name `Work Log · <label>`; details name `under … · Work Log`.
fn worklog_site_target(
    site: &capture_language::clip_placement::ClipLineSite,
    log: &[capture_language::CloseLogEntry],
) -> String {
    use capture_language::clip_placement as placement;
    // Detail sites carry depth 2 and their detail text in `site.text`.
    if site.depth == 2 {
        if site.is_slot {
            return placement::IN_PLACE_DESTINATION.to_string();
        }
        return placement::worklog_detail_destination(&site.text);
    }
    // Entry sites match an entry source; slots name the one-entry
    // destination, others name `Work Log · <label>`.
    for entry in log {
        if entry.source.as_ref() == Some(&site.source) {
            if site.is_slot || entry.slot {
                return placement::worklog_parent_destination("");
            }
            let label = placement::work_log_entry_label(entry);
            return placement::worklog_entry_destination(&label);
        }
        for detail in &entry.detail_clips {
            if detail.source.as_ref() == Some(&site.source) {
                if site.is_slot || detail.slot {
                    return placement::IN_PLACE_DESTINATION.to_string();
                }
                if let Some(text) = entry.details.get(detail.index) {
                    return placement::worklog_detail_destination(text);
                }
                return placement::worklog_detail_destination(&site.text);
            }
        }
    }
    // No entry or detail owns this site: it is the parent line.
    placement::worklog_parent_destination(&site.text)
}

pub(super) fn plan_and_expand_close_log_clips(
    log: &mut Vec<capture_language::CloseLogEntry>,
    body: &str,
    _kind: &CaptureKind,
    parent_clip: Option<ClipRequest>,
    request: &CaptureRequest,
    clip_snapshot: &mut ClipSnapshot,
    clip_reservations: &mut capture_clip::ClipReservations,
    now: chrono::NaiveDateTime,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<CloseLogClipOutcome, CaptureError> {
    if !log.iter().any(capture_language::CloseLogEntry::has_clip) {
        return Ok(CloseLogClipOutcome {
            clip: None,
            clips: Vec::new(),
            clip_plans: Vec::new(),
        });
    }
    let sites = capture_language::clip_placement::collect_work_log_clip_sites(
        1,
        0,
        0,
        body,
        parent_clip,
        log,
    );
    let mut planned_sites = Vec::new();
    for site in sites {
        let Some(clip_request) = site.request.clone() else {
            continue;
        };
        let plan = plan_one_clip(
            &clip_request,
            "",
            capture_clip::ClipRowStyle::NewAnchor,
            clip_snapshot,
            clip_reservations,
            &request.bob_dir,
            now,
            request.no_clip,
            request.dry_run,
            warnings,
        )?;
        planned_sites.push((site, plan));
    }
    apply_close_log_clip_bodies(log, &planned_sites);
    let planned_for_json: Vec<PlannedClipSite> = planned_sites
        .into_iter()
        .map(|(site, plan)| {
            let source = site.source.clone();
            let anchor = capture_language::ClipAnchor {
                line: source.line,
                kind: if site.is_slot {
                    capture_language::ClipAnchorKind::Slot
                } else {
                    capture_language::ClipAnchorKind::WorkLog
                },
                text: site.text.clone(),
            };
            let target = worklog_site_target(&site, log);
            PlannedClipSite {
                site: EffectiveClipSite {
                    owner: if source.ordinal == 0 {
                        ClipSiteOwner::Parent
                    } else {
                        ClipSiteOwner::Child {
                            ordinal: source.ordinal,
                        }
                    },
                    request: site
                        .request
                        .clone()
                        .unwrap_or(ClipRequest::current()),
                    row_units: site.depth as usize,
                },
                plan,
                source,
                anchor,
                target,
            }
        })
        .collect();
    let (clip, clips) = clip_site_outputs(&planned_for_json);
    Ok(CloseLogClipOutcome {
        clip,
        clips,
        clip_plans: into_clip_plans(planned_for_json),
    })
}

/// File each read site's lines into `log`: a slot becomes its lines, and any
/// other bullet keeps them nested below it. A site that was not read
/// (`--no-clip`) leaves its bullet as typed.
fn apply_close_log_clip_bodies(
    log: &mut Vec<capture_language::CloseLogEntry>,
    planned: &[(
        capture_language::clip_placement::ClipLineSite,
        capture_clip::ClipPlan,
    )],
) {
    fn plan_for_source<'a>(
        planned: &'a [(
            capture_language::clip_placement::ClipLineSite,
            capture_clip::ClipPlan,
        )],
        source: Option<&capture_language::ClipSourceIdentity>,
    ) -> Option<&'a capture_clip::ClipPlan> {
        let source = source?;
        planned.iter().find_map(|(site, plan)| {
            (site.source.line == source.line
                && site.source.start == source.start
                && site.source.end == source.end
                && plan.output.status == capture_clip::ClipStatus::Read)
                .then_some(plan)
        })
    }

    let mut expanded = Vec::new();
    for mut entry in log.drain(..) {
        let mut details = Vec::new();
        let mut detail_clips = Vec::new();
        for (index, detail) in entry.details.iter().enumerate() {
            let Some(info) =
                entry.detail_clips.iter().find(|clip| clip.index == index)
            else {
                details.push(detail.clone());
                continue;
            };
            let plan = plan_for_source(planned, info.source.as_ref());
            if info.slot
                && let Some(plan) = plan
            {
                details.extend(clip_body_lines(&plan.output));
                continue;
            }
            let mut info = info.clone();
            info.index = details.len();
            if let Some(plan) = plan {
                info.clip_lines = clip_body_lines(&plan.output);
            }
            details.push(detail.clone());
            detail_clips.push(info);
        }
        entry.details = details;
        entry.detail_clips = detail_clips;
        if let Some(plan) = plan_for_source(planned, entry.source.as_ref()) {
            let bodies = clip_body_lines(&plan.output);
            if entry.slot {
                for body in bodies {
                    let mut clone = entry.clone();
                    clone.text = body;
                    clone.slot = false;
                    clone.clip = None;
                    clone.clip_lines = Vec::new();
                    expanded.push(clone);
                }
                continue;
            }
            entry.clip_lines = bodies;
        }
        expanded.push(entry);
    }
    *log = expanded;
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_pomodoro_close_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    mut spec: PomodoroCloseSpec,
    now: chrono::NaiveDateTime,
    today: chrono::NaiveDate,
    planner: &mut CaptureBatchPlanner,
    warnings: &mut Vec<CaptureWarning>,
    dependency_ctx: &mut DependencyContext,
    task_theme_context: &mut CaptureTaskThemeContext,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut ClipSnapshot,
    preview_marks: &mut PreviewMarks,
) -> Result<PlannedCaptureItem, CaptureError> {
    reject_pomodoro_close_conflicts(&parsed, request)?;
    let clip_outcome = plan_and_expand_close_log_clips(
        &mut spec.log,
        &parsed.body,
        &parsed.kind,
        parsed.clip.clone(),
        request,
        clip_snapshot,
        clip_reservations,
        now,
        warnings,
    )?;
    let selection = selection_from_spec(&spec);
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let rel = close_day_relative(&request.bob_dir, &day_file);
    if !planner.currently_exists(&day_file)? {
        return Err(CaptureError::io(format!(
            "no running Pomodoro to close: today's daily note `{rel}` does not exist"
        )));
    }
    let day_contents = planner.read_existing(&day_file)?;
    // Already-planned baseline for successor linking (§12.2): the day
    // text before this item struck, moved, or retired anything.
    let pre_day_baseline = Some(day_contents.clone());
    if spec.size.is_some() {
        let running =
            capture_pomodoro_close::find_running_pomodoro(&day_contents)
                .map_err(|error| {
                    map_close_plan_error(
                capture_pomodoro_close::PomodoroClosePlanError::FindRunning(
                    error,
                ),
                &rel,
                None,
            )
                })?;
        let staging = stage_sized_pomodoro_close(
            &day_contents,
            running.line,
            running.name.as_deref(),
            &spec.raw,
            spec.size.as_ref(),
            now,
        )?
        .ok_or_else(|| {
            CaptureError::io(
                "pomodoro close capture invariant failed: missing sized staging",
            )
        })?;
        let close_now = staging.close_now;
        planner.stage(&day_file, staging.sized_contents.clone())?;
        let sized_contents = staging.sized_contents.clone();
        let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
        let types = task_theme_context.close_types(
            planner,
            &vault,
            &day_file,
            &sized_contents,
            warnings,
        );
        let plan = capture_pomodoro_close::plan_pomodoro_close(
            &day_file,
            &sized_contents,
            close_now,
            // The draft minute, not the sized session end: the
            // tasks close at the gesture.
            Some(dependency_ctx.now),
            &vault,
            selection.as_ref(),
            types.as_ref().map(|types| &types.naming),
        )
        .map_err(|error| map_close_plan_error(error, &rel, None))?;
        let (mut summary, extra_warnings) = build_close_summary_json(
            &spec,
            &rel,
            &plan,
            close_now,
            types.as_ref(),
            Some(&staging),
        );
        emit_close_clock_warning(&plan, warnings);
        warnings
            .extend(plan.warnings.iter().cloned().map(CaptureWarning::from));
        warnings
            .extend(extra_warnings.iter().cloned().map(CaptureWarning::from));
        let mut all_warnings = plan.warnings.clone();
        all_warnings.extend(extra_warnings);
        for warning in &all_warnings {
            if !warnings
                .iter()
                .any(|known| known.as_text() == Some(warning.as_str()))
            {
                warnings.push(warning.clone().into());
            }
        }
        preview_marks.mark_close_tasks(&mut summary.tasks, planner);
        stage_close_plan(planner, &plan)?;
        // Recovery plus successor linking on the post-close day text
        // (§12): successors land in the closed entry's continuation.
        let mut task_block_refs = Vec::new();
        let successors = plan_close_successors(
            request,
            today,
            planner,
            dependency_ctx,
            &plan,
            pre_day_baseline,
            &day_file,
            &rel,
            &mut task_block_refs,
        )?;
        name_successor_continuation(&mut summary, &successors);
        remember_skipped_continuation(planner, &day_file, &plan, &summary);
        summary.unblocked = successors.unblocked;
        summary.keep_moving = successors.keep_moving;
        summary.relation_successors = successors.relation_successors;
        summary.relation_held = successors.relation_held;
        summary.relation_check = successors.relation_check;
        summary.relation_groups = successors.relation_groups;
        summary.still_blocked = successors.still_blocked;
        summary.unblocked_check = successors.unblocked_check;
        summary.project_folds = successors.project_folds;
        summary.keep_moving_folds = successors.keep_moving_folds;
        let post_day = planner.read_existing(&day_file)?;
        let closed_line = refresh_close_headline(&post_day, &mut summary);
        let mut pomodoro_refs = vec![PomodoroBlockRef::at(
            PomodoroBlockRole::Closed,
            plan.summary.running.line.saturating_sub(1),
            closed_line,
        )];
        if let Some(next) = summary.next_pomodoro.as_ref() {
            let after = locate_next_headline(&post_day, next);
            pomodoro_refs.push(if next.created {
                PomodoroBlockRef::created(PomodoroBlockRole::Next, after)
            } else {
                PomodoroBlockRef::resolved(PomodoroBlockRole::Next, after)
            });
        }
        let relative_target = day_file
            .strip_prefix(&request.bob_dir)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| day_file.clone());
        return Ok(PlannedCaptureItem {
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
                task_line: summary.entry_line.clone(),
                kind: capture_kind_label(&parsed.kind),
                fanout: None,
                created: date_string(today),
                scheduled: None,
                priority: None,
                priority_label: None,
                fresh: None,
                fresh_lane: None,
                placement: Placement::Closed,
                sub_bullets: Vec::new(),
                notes: Vec::new(),
                drawers: Vec::new(),
                clip: clip_outcome.clip.clone(),
                clips: clip_outcome.clips.clone(),
                schedule_log: None,
                block_id: None,
                day_file: Some(day_file.display().to_string()),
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
                pomodoro_name: summary.pomodoro_name.clone(),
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
                pomodoro_close: Some(summary),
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
            clip_plans: clip_outcome.clip_plans.clone(),
            pomodoro_refs,
            task_block_refs,
            project_move_landings: Vec::new(),
            req_owners: successors.req_owners,
            req_closing: successors.req_closing,
        });
    }
    let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    let types = task_theme_context.close_types(
        planner,
        &vault,
        &day_file,
        &day_contents,
        warnings,
    );
    let outcome = capture_pomodoro_close::plan_pomodoro_close_outcome(
        &day_file,
        &day_contents,
        now,
        // The draft minute every task this close completes shares.
        Some(dependency_ctx.now),
        &vault,
        selection.as_ref(),
        types.as_ref().map(|types| &types.naming),
    )
    .map_err(|error| map_close_plan_error(error, &rel, None))?;
    if let capture_pomodoro_close::PomodoroCloseOutcome::Reset(reset) = outcome
    {
        return plan_reset_whole_item(
            request, parsed, spec, today, planner, &day_file, &rel, &reset,
        );
    }
    let capture_pomodoro_close::PomodoroCloseOutcome::Close(plan) = outcome
    else {
        return Err(CaptureError::io(
            "pomodoro close capture invariant failed: missing close plan",
        ));
    };
    let (mut summary, extra_warnings) =
        build_close_summary_json(&spec, &rel, &plan, now, types.as_ref(), None);
    emit_close_clock_warning(&plan, warnings);
    warnings.extend(plan.warnings.iter().cloned().map(CaptureWarning::from));
    warnings.extend(extra_warnings.iter().cloned().map(CaptureWarning::from));
    // Surface close warnings at the top level as well.
    let mut all_warnings = plan.warnings.clone();
    all_warnings.extend(extra_warnings);
    for warning in &all_warnings {
        if !warnings
            .iter()
            .any(|known| known.as_text() == Some(warning.as_str()))
        {
            warnings.push(warning.clone().into());
        }
    }
    preview_marks.mark_close_tasks(&mut summary.tasks, planner);
    stage_close_plan(planner, &plan)?;
    // Recovery plus successor linking on the post-close day text
    // (§12): successors land in the closed entry's continuation.
    let mut task_block_refs = Vec::new();
    let successors = plan_close_successors(
        request,
        today,
        planner,
        dependency_ctx,
        &plan,
        pre_day_baseline,
        &day_file,
        &rel,
        &mut task_block_refs,
    )?;
    name_successor_continuation(&mut summary, &successors);
    remember_skipped_continuation(planner, &day_file, &plan, &summary);
    summary.unblocked = successors.unblocked;
    summary.keep_moving = successors.keep_moving;
    summary.relation_successors = successors.relation_successors;
    summary.relation_held = successors.relation_held;
    summary.relation_check = successors.relation_check;
    summary.relation_groups = successors.relation_groups;
    summary.still_blocked = successors.still_blocked;
    summary.unblocked_check = successors.unblocked_check;
    summary.project_folds = successors.project_folds;
    summary.keep_moving_folds = successors.keep_moving_folds;
    let post_day = planner.read_existing(&day_file)?;
    let closed_line = refresh_close_headline(&post_day, &mut summary);
    let mut pomodoro_refs = vec![PomodoroBlockRef::at(
        PomodoroBlockRole::Closed,
        plan.summary.running.line.saturating_sub(1),
        closed_line,
    )];
    // The next entry is named by the close card, so the preview shows it
    // even when the close left it byte-identical.
    if let Some(next) = summary.next_pomodoro.as_ref() {
        let after = locate_next_headline(&post_day, next);
        pomodoro_refs.push(if next.created {
            PomodoroBlockRef::created(PomodoroBlockRole::Next, after)
        } else {
            PomodoroBlockRef::resolved(PomodoroBlockRole::Next, after)
        });
    }
    let relative_target = day_file
        .strip_prefix(&request.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| day_file.clone());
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
            task_line: summary.entry_line.clone(),
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created: date_string(today),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Closed,
            sub_bullets: Vec::new(),
            notes: Vec::new(),
            drawers: Vec::new(),
            clip: clip_outcome.clip.clone(),
            clips: clip_outcome.clips.clone(),
            schedule_log: None,
            block_id: None,
            day_file: Some(day_file.display().to_string()),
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
            pomodoro_name: summary.pomodoro_name.clone(),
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
            pomodoro_close: Some(summary),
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
        clip_plans: clip_outcome.clip_plans,
        pomodoro_refs,
        task_block_refs,
        project_move_landings: Vec::new(),
        req_owners: successors.req_owners,
        req_closing: successors.req_closing,
    })
}

/// Post-state headline index for the closed entry. Map its original
/// section-relative position first: Work Log insertion can shift the whole
/// Pomodoros section, and names/time ranges alone do not identify repeated
/// sessions. Fall back to the closed name, range, and nearest source line if
/// another close edit changes the section's internal lineup.
fn locate_close_headline(
    post_day: &str,
    summary: &PomodoroCloseSummaryJson,
) -> usize {
    let line_spans = crate::native::capture::line_spans(post_day);
    let line_text = line_spans.iter().map(|line| line.text).collect::<Vec<_>>();
    let candidate = pomodoro::pomodoros_section_range(&line_text)
        .map(|section| section.start + summary.pomodoro_section_offset)
        .unwrap_or_else(|| summary.pomodoro_line.saturating_sub(1));
    let scan = capture_pomodoros::scan(post_day);
    if scan.entries.iter().any(|entry| {
        entry.line.saturating_sub(1) == candidate
            && entry.state == capture_pomodoros::PomodoroState::Completed
            && entry.name == summary.closed_name
    }) {
        return candidate;
    }
    let closed_range =
        format!("{}-{}", summary.closed.start, summary.closed.end);
    let mut named = scan
        .entries
        .iter()
        .filter(|entry| {
            entry.state == capture_pomodoros::PomodoroState::Completed
                && entry.name == summary.closed_name
        })
        .collect::<Vec<_>>();
    named.sort_by_key(|entry| entry.line.saturating_sub(1).abs_diff(candidate));
    if let Some(entry) = named
        .iter()
        .find(|entry| entry.time_range.as_deref() == Some(&closed_range))
        .or_else(|| named.first())
    {
        return entry.line.saturating_sub(1);
    }
    candidate
}

/// Record-path headline refresh: same as the ordinary close refresh.
/// Exposed under a record-specific name so the record planner's call site
/// reads as the specified pipeline step.
pub(super) fn refresh_close_headline_for_record(
    post_day: &str,
    summary: &mut PomodoroCloseSummaryJson,
) -> usize {
    refresh_close_headline(post_day, summary)
}

/// Keep the JSON headline and its preview reference on the same resolved
/// post-edit ledger row.
pub(super) fn refresh_close_headline(
    post_day: &str,
    summary: &mut PomodoroCloseSummaryJson,
) -> usize {
    let index = locate_close_headline(post_day, summary);
    summary.entry_line = post_day.lines().nth(index).unwrap_or("").to_string();
    index
}

/// Post-state headline index for the next entry, matched by name and time
/// range against the post-state scan (nearest to the ledger-reported line
/// wins), with the ledger line as fallback.
pub(super) fn locate_next_headline(
    post_day: &str,
    next: &PomodoroCloseNextJson,
) -> usize {
    let fallback = next.line.saturating_sub(1);
    let scan = capture_pomodoros::scan(post_day);
    scan.entries
        .iter()
        .filter(|entry| {
            entry.name == next.name && entry.time_range == next.time_range
        })
        .min_by_key(|entry| entry.line.abs_diff(next.line))
        .map(|entry| entry.line.saturating_sub(1))
        .unwrap_or(fallback)
}

pub(super) fn close_link_hint_for_solo(
    spelling: &str,
    route: &str,
    block_id: &str,
) -> String {
    match spelling {
        "^" => format!("^{route}:{block_id}"),
        _ => format!("@{route}:{block_id}"),
    }
}

pub(super) fn append_link_to_running(
    day_contents: &str,
    running_line: usize,
    block_link: &str,
) -> Result<(String, Placement), CaptureError> {
    let lines = line_spans(day_contents);
    let line_texts = lines.iter().map(|line| line.text).collect::<Vec<_>>();
    let entry_index = running_line.saturating_sub(1);
    if entry_index >= line_texts.len() {
        return Err(CaptureError::io(
            "pomodoro close capture invariant failed: running entry is out of range",
        ));
    }
    let range =
        capture_pomodoro_close::sub_bullet_range(&line_texts, entry_index);
    // Child indentation: first direct child's indent, else two spaces.
    let mut indent = "  ".to_string();
    for index in range.clone() {
        let text = line_texts.get(index).copied().unwrap_or("");
        let len = leading_spaces_or_tabs_len(text);
        if len > 0 && len < text.len() {
            indent = text[..len].to_string();
            break;
        }
    }
    let block = format!("- {block_link}");
    let indented = format!("{indent}{block}");
    // Insert after the contiguous sub-bullet range, preserving line endings.
    let spans = line_spans(day_contents);
    let insertion_index = if range.end < spans.len() {
        // Start offset of line range.end (i.e. end offset of range.end - 1).
        if range.end == 0 {
            0
        } else {
            spans[range.end - 1].end
        }
    } else if spans.is_empty() {
        0
    } else {
        spans[spans.len() - 1].end
    };
    let addition = insertion_text_preserving_line_endings(
        day_contents,
        insertion_index,
        &indented,
    );
    let placement = if insertion_index >= day_contents.len() {
        Placement::Appended
    } else {
        Placement::Inserted
    };
    Ok((
        insert_at(day_contents, insertion_index, &addition),
        placement,
    ))
}

/// Outcome of linking an existing task into the running Pomodoro: the
/// updated day contents, the link action, the move source, the destination,
/// and the ledger placement.
pub(super) type RunningLinkOutcome = (
    String,
    &'static str,
    Option<PomodoroLinkEndpoint>,
    PomodoroLinkEndpoint,
    Option<Placement>,
);

#[allow(clippy::too_many_arguments)]
pub(super) fn link_existing_task_into_running(
    _planner: &mut CaptureBatchPlanner,
    _bob_dir: &Path,
    _target: &Path,
    _route: &str,
    _block_id: &str,
    _today: chrono::NaiveDate,
    _warnings: &mut Vec<CaptureWarning>,
    _day_file: &Path,
    day_contents: &str,
    block_link: &str,
) -> Result<RunningLinkOutcome, CaptureError> {
    let scan = capture_pomodoros::scan(day_contents);
    let running = scan
        .entries
        .iter()
        .find(|entry| {
            entry.state == capture_pomodoros::PomodoroState::Open
                && entry.time_range.is_some()
        })
        .ok_or_else(|| {
            CaptureError::io(
                "pomodoro close capture invariant failed: running entry disappeared",
            )
        })?;
    let running_line = running.line;
    let running_index = running_line.saturating_sub(1);
    let lines = line_spans(day_contents);
    let line_texts = lines.iter().map(|line| line.text).collect::<Vec<_>>();
    let section =
        pomodoro::pomodoros_section_range(&line_texts).ok_or_else(|| {
            CaptureError::io("Bob daily note has no Pomodoros section")
        })?;
    let movable = capture_task_toggle::find_movable_task_links(
        &lines, &scan, section, block_link,
    );
    if movable.len() > 1 {
        return Err(CaptureError::io(format!(
            "found more than one movable open Pomodoro Task Link for {block_link}; make the dedicated Task Link unique before capturing"
        )));
    }
    if let Some(source) = movable.first() {
        if source.owner.line == running_line {
            let dest = PomodoroLinkEndpoint {
                line: running.line,
                name: running.name.clone(),
                time_range: running.time_range.clone(),
                role: Some("current"),
                placed_type: None,
                merged: None,
            };
            return Ok((
                day_contents.to_string(),
                "already_current",
                None,
                dest,
                None,
            ));
        }
        let source_endpoint = PomodoroLinkEndpoint {
            line: source.owner.line,
            name: source.owner.name.clone(),
            time_range: source.owner.time_range.clone(),
            role: None,
            placed_type: None,
            merged: None,
        };
        let (moved_day, placement) =
            capture_task_toggle::move_subtree_to_entry(
                day_contents,
                source.line_index,
                source.subtree_end,
                running_index,
            )
            .map_err(|_| {
                CaptureError::io(
                    "pomodoro close capture invariant failed: queued link could not be moved",
                )
            })?;
        let dest = PomodoroLinkEndpoint {
            line: running.line,
            name: running.name.clone(),
            time_range: running.time_range.clone(),
            role: Some("current"),
            placed_type: None,
            merged: None,
        };
        let placement = Some(match placement {
            capture_task_toggle::LinkPlacement::Inserted => Placement::Inserted,
            capture_task_toggle::LinkPlacement::Appended => Placement::Appended,
        });
        return Ok((
            moved_day,
            "moved",
            Some(source_endpoint),
            dest,
            placement,
        ));
    }
    let (updated_day, placement) =
        append_link_to_running(day_contents, running_line, block_link)?;
    let dest = PomodoroLinkEndpoint {
        line: running.line,
        name: running.name.clone(),
        time_range: running.time_range.clone(),
        role: Some("current"),
        placed_type: None,
        merged: None,
    };
    Ok((updated_day, "linked", None, dest, Some(placement)))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_pomodoro_close_link_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    now: chrono::NaiveDateTime,
    today: chrono::NaiveDate,
    planner: &mut CaptureBatchPlanner,
    warnings: &mut Vec<CaptureWarning>,
    block_id: &str,
    close_spec: PomodoroCloseSpec,
    dependency_ctx: &mut DependencyContext,
    task_theme_context: &mut CaptureTaskThemeContext,
    preview_marks: &mut PreviewMarks,
) -> Result<PlannedCaptureItem, CaptureError> {
    reject_pomodoro_link_conflicts(&parsed, request)?;
    let selection = selection_from_spec(&close_spec);
    let route = parsed.route.clone().ok_or_else(|| {
        CaptureError::io(
            "pomodoro link capture invariant failed: route is missing",
        )
    })?;
    let spelling_hint = match &parsed.kind {
        CaptureKind::PomodoroLink { spelling, .. } => match spelling {
            capture_language::PomodoroLinkSpelling::Caret => "^",
            capture_language::PomodoroLinkSpelling::At => "@",
        },
        _ => "@",
    };
    let link_hint = close_link_hint_for_solo(spelling_hint, &route, block_id);
    let created = date_string(today);
    let rel_target = relative_target(Some(&route));
    let target = request.bob_dir.join(&rel_target);
    // Resolve and gate exactly like the solo link.
    let contents = planner.read_existing(&target).map_err(|_| {
        CaptureError::io(format!(
            "no task with block ID ^{block_id} in {route}.md (run 'bob capture-tasks -r {route}' to list task block IDs)"
        ))
    })?;
    let settings = note_tasks::read_settings(&request.bob_dir);
    let scan = note_tasks::scan(&contents, &settings);
    let task = match scan.by_block_id(block_id) {
        BlockIdLookup::Found(task) => task.clone(),
        BlockIdLookup::NotATask {
            line_index,
            excerpt,
        } => {
            if let Some(owner) =
                task_reqs::req_anchor_owner(&contents, block_id, &settings)
            {
                return Err(CaptureError::usage_code(
                    task_reqs::req_link_message(&owner),
                    "req_link",
                ));
            }
            return Err(CaptureError::io(format!(
                "^{block_id} in {route}.md is not a task (line {}: {excerpt})",
                line_index + 1
            )));
        }
        BlockIdLookup::Duplicate(count) => {
            return Err(CaptureError::io(format!(
                "block ID ^{block_id} appears {count} times in {route}.md; make it unique before capturing"
            )));
        }
        BlockIdLookup::Missing => {
            if let Some(owner) =
                task_reqs::req_anchor_owner(&contents, block_id, &settings)
            {
                return Err(CaptureError::usage_code(
                    task_reqs::req_link_message(&owner),
                    "req_link",
                ));
            }
            let choices = format!(
                "run 'bob capture-tasks -r {route}' to list task block IDs"
            );
            let hint = format!(
                "to create a new Pomodoro-linked task, add text: `@{route}:{block_id} <text>`"
            );
            let message = match scan.suggest_block_id(block_id) {
                Some(suggestion) => format!(
                    "no task with block ID ^{block_id} in {route}.md; did you mean ^{suggestion}? ({choices}; {hint})"
                ),
                None => format!(
                    "no task with block ID ^{block_id} in {route}.md ({choices}; {hint})"
                ),
            };
            return Err(CaptureError::io(message));
        }
    };
    let previous_status_symbol = task.status_symbol;
    let previous_status_name = task.status_name.clone();
    let task_description = task.description.clone();
    let previous_task_line =
        line_text_at(&contents, task.line_index)?.to_string();
    match previous_status_symbol {
        ' ' | '?' | '*' | '/' => {}
        _ => {
            return Err(CaptureError::io(format!(
                "task ^{block_id} is {previous_status_name}; only Ready, Blocked, Next, and In Progress tasks can be linked to a Pomodoro"
            )));
        }
    }
    // Link guard (§13.5 gesture rule, PDG1–PDG3, PDG6, PDG18–PDG27):
    // an eligible own-dependency drop runs first and the link then
    // proceeds exactly like an unblocked target. A refused drop keeps
    // the Blocked status (no Next flip) but the link still lands under
    // the closing entry: links under a Pomodoro the same gesture closes
    // are history, not live links. Only the seeds rise, and the result
    // reports `not_linked`.
    let target_rel = relative_target(Some(&route));
    let verdict = assess_link_target(
        dependency_ctx,
        planner,
        &request.bob_dir,
        &target_rel,
        block_id,
        today,
    )?;
    let resolution = resolve_link_guard(
        dependency_ctx,
        planner,
        &request.bob_dir,
        &target_rel,
        block_id,
        verdict,
        warnings,
    )?;
    let (
        close_link_guard,
        dropped_dependencies,
        close_task_block_ref,
        close_blocks_updates,
        guard_pomodoro_refs,
    ) = match resolution {
        ResolvedLinkGuard::Proceed {
            dropped,
            task_block_ref,
            blocks_updates,
        } => (None, dropped, task_block_ref, blocks_updates, Vec::new()),
        ResolvedLinkGuard::Consume(plan) => {
            let dependent_desc = format!("pomodoro close link ^{block_id}");
            let reasons = plan.reasons.clone();
            let drop_refused = plan.drop_refused;
            let target_identity_path = target
                .strip_prefix(&request.bob_dir)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| target_rel.clone());
            let identities = std::collections::BTreeSet::from([(
                target_identity_path,
                block_id.to_string(),
            )]);
            let consumption = consume_live_links(
                planner,
                &request.bob_dir,
                &identities,
                now,
                warnings,
            )?;
            append_consumption_warning(warnings, consumption.removed_links);
            let promoted = promote_consume_plan(
                dependency_ctx,
                planner,
                &request.bob_dir,
                *plan,
                &dependent_desc,
            )?;
            let mut link_guard =
                LinkGuardJson::not_linked(&reasons, promoted, drop_refused);
            if consumption.removed_links > 0 {
                link_guard.removed_pomodoro_links =
                    Some(consumption.removed_links);
                link_guard.day_file = Some(
                    pomodoro::day_file_for(&request.bob_dir)
                        .display()
                        .to_string(),
                );
            }
            (
                Some(link_guard),
                Vec::new(),
                None,
                Vec::new(),
                consumption.pomodoro_refs,
            )
        }
    };
    // Re-read through the staged snapshot: a dependency drop staged
    // above rewrote the task line, so the link write must build on the
    // post-drop text.
    let staged_contents = current_note_text(planner, &target)?;
    let staged_scan = note_tasks::scan(&staged_contents, &settings);
    let staged_task = match staged_scan.by_block_id(block_id) {
        BlockIdLookup::Found(task) => task.clone(),
        _ => {
            return Err(CaptureError::io(
                "pomodoro link capture invariant failed: linked task disappeared after dependency drop",
            ));
        }
    };
    let task_plan = if close_link_guard.is_some() {
        // Keep `[?]` (and any future schedule): the history link must
        // never promote a Blocked task into a lane.
        capture_task_toggle::TaskTogglePlan {
            content: staged_contents.clone(),
            previous_status_symbol,
            new_status_symbol: previous_status_symbol,
            removed_scheduled: None,
            schedule_log: None,
        }
    } else {
        capture_task_toggle::plan_task_link(
            &staged_contents,
            &target_rel,
            staged_task.line_index,
            today,
            &task_log_stamp(now),
        )
        .ok_or_else(|| {
            CaptureError::io(
                "pomodoro link capture invariant failed: task line could not be updated",
            )
        })?
    };
    let staged_task_contents = task_plan.content.clone();
    let updated_scan = note_tasks::scan(&staged_task_contents, &settings);
    let updated_task = match updated_scan.by_block_id(block_id) {
        BlockIdLookup::Found(task) => task.clone(),
        _ => {
            return Err(CaptureError::io(
                "pomodoro link capture invariant failed: linked task disappeared",
            ));
        }
    };
    // No `[dependsOn::` text warning: the link guard above is
    // authoritative (see `plan_task_toggle_capture`). A Blocked target
    // keeps `[?]` with no status change, so there is nothing to warn
    // about either way.
    if staged_task_contents != contents {
        planner.stage(&target, staged_task_contents.clone())?;
    }
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let rel = close_day_relative(&request.bob_dir, &day_file);
    if paths_refer_to_same_file(&target, &day_file) {
        return Err(CaptureError::io(
            "routed note and Bob daily note must be different files",
        ));
    }
    if !planner.currently_exists(&day_file)? {
        return Err(CaptureError::io(format!(
            "no running Pomodoro to close: today's daily note `{rel}` does not exist"
        )));
    }
    let mut day_contents = planner.read_existing(&day_file)?;
    // Surface section, none-running, and multiple-entry diagnostics from
    // pre-image lines before the link step shifts them. The successor
    // baseline is the post-link text, passed at the close call below.
    if let Some(error) = pre_link_running_error(&day_contents, &rel, &link_hint)
    {
        return Err(error);
    }
    let block_link = format!("[[{route}#^{block_id}]]");
    let day_file_label = day_file.display().to_string();
    // Link into _R_ (destination always the running entry).
    let (linked_day, action, source, mut destination, link_placement) =
        link_existing_task_into_running(
            planner,
            &request.bob_dir,
            &target,
            &route,
            block_id,
            today,
            warnings,
            &day_file,
            &day_contents,
            &block_link,
        )
        .map_err(|error| {
            // Attach the start-hint to the none-running case, keeping the
            // next-placeholder tail from the pre-link contents.
            let message = error.message.clone();
            if message.contains("has no open timed entry")
                || message.contains("running entry disappeared")
            {
                let (next_name, next_line) =
                    close_next_from_contents(&day_contents);
                close_no_running_error(
                    &rel,
                    next_name.as_deref(),
                    next_line,
                    Some(&link_hint),
                )
            } else {
                error
            }
        })?;
    // The running entry must exist; surface the full none-running diagnostic.
    if linked_day.is_empty() {
        let (next_name, next_line) = close_next_from_contents(&day_contents);
        return Err(close_no_running_error(
            &rel,
            next_name.as_deref(),
            next_line,
            Some(&link_hint),
        ));
    }
    planner.stage(&day_file, linked_day.clone())?;
    day_contents = linked_day;
    let (sized_staging, effective_contents, effective_now) = if close_spec
        .size
        .is_some()
    {
        let running =
            capture_pomodoro_close::find_running_pomodoro(&day_contents)
                .map_err(|error| {
                    map_close_plan_error(
                capture_pomodoro_close::PomodoroClosePlanError::FindRunning(
                    error,
                ),
                &rel,
                Some(&link_hint),
            )
                })?;
        let staging = stage_sized_pomodoro_close(
                &day_contents,
                running.line,
                running.name.as_deref(),
                &close_spec.raw,
                close_spec.size.as_ref(),
                now,
            )?
            .ok_or_else(|| {
                CaptureError::io(
                    "pomodoro close capture invariant failed: missing sized staging",
                )
            })?;
        let close_now = staging.close_now;
        let sized_contents = staging.sized_contents.clone();
        planner.stage(&day_file, sized_contents.clone())?;
        (Some(staging), sized_contents, close_now)
    } else {
        (None, day_contents.clone(), now)
    };
    // Close _R_ on the staged ledger (or reset it when note-free).
    let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    let types = task_theme_context.close_types(
        planner,
        &vault,
        &day_file,
        &effective_contents,
        warnings,
    );
    let (plan, sized_for_summary) = if let Some(staging) = &sized_staging {
        let plan = capture_pomodoro_close::plan_pomodoro_close(
            &day_file,
            &effective_contents,
            effective_now,
            // The draft minute, not the sized session end: the
            // tasks close at the gesture.
            Some(dependency_ctx.now),
            &vault,
            selection.as_ref(),
            types.as_ref().map(|types| &types.naming),
        )
        .map_err(|error| map_close_plan_error(error, &rel, Some(&link_hint)))?;
        (plan, Some(staging as &SizedCloseStaging))
    } else {
        let outcome = capture_pomodoro_close::plan_pomodoro_close_outcome(
            &day_file,
            &effective_contents,
            effective_now,
            // The draft minute every task this close completes shares.
            Some(dependency_ctx.now),
            &vault,
            selection.as_ref(),
            types.as_ref().map(|types| &types.naming),
        )
        .map_err(|error| map_close_plan_error(error, &rel, Some(&link_hint)))?;
        if let capture_pomodoro_close::PomodoroCloseOutcome::Reset(reset) =
            outcome
        {
            return plan_reset_link_item(
                request,
                parsed,
                today,
                planner,
                warnings,
                &day_file,
                &rel,
                &reset,
                &close_spec,
                &route,
                block_id,
                &target,
                &rel_target,
                &staged_task_contents,
                &updated_task,
                &settings,
                action,
                source,
                destination,
                link_placement,
                created,
                previous_task_line.clone(),
                previous_status_symbol,
                previous_status_name.clone(),
                task_plan.schedule_log.clone(),
                task_description.clone(),
                dropped_dependencies,
                close_task_block_ref,
                close_blocks_updates,
            );
        }
        let capture_pomodoro_close::PomodoroCloseOutcome::Close(plan) = outcome
        else {
            return Err(CaptureError::io(
                "pomodoro close capture invariant failed: missing close plan",
            ));
        };
        (plan, None)
    };
    let (mut summary, extra_warnings) = build_close_summary_json(
        &close_spec,
        &rel,
        &plan,
        effective_now,
        types.as_ref(),
        sized_for_summary,
    );
    emit_close_clock_warning(&plan, warnings);
    for warning in plan.warnings.iter().chain(extra_warnings.iter()) {
        if !warnings
            .iter()
            .any(|known| known.as_text() == Some(warning.as_str()))
        {
            warnings.push(warning.clone().into());
        }
    }
    preview_marks.mark_close_tasks(&mut summary.tasks, planner);
    stage_close_plan(planner, &plan)?;
    // Recovery plus successor linking on the post-close day text
    // (§12): successors land in the closed entry's continuation.
    let mut task_block_refs = Vec::new();
    let successors = plan_close_successors(
        request,
        today,
        planner,
        dependency_ctx,
        &plan,
        // §12.2/§12.18 baseline: post-link (this is `linked_day`),
        // pre-strike text.
        Some(day_contents.clone()),
        &day_file,
        &rel,
        &mut task_block_refs,
    )?;
    name_successor_continuation(&mut summary, &successors);
    remember_skipped_continuation(planner, &day_file, &plan, &summary);
    summary.unblocked = successors.unblocked;
    summary.keep_moving = successors.keep_moving;
    summary.relation_successors = successors.relation_successors;
    summary.relation_held = successors.relation_held;
    summary.relation_check = successors.relation_check;
    summary.relation_groups = successors.relation_groups;
    summary.still_blocked = successors.still_blocked;
    summary.unblocked_check = successors.unblocked_check;
    summary.project_folds = successors.project_folds;
    summary.keep_moving_folds = successors.keep_moving_folds;
    task_block_refs.extend(close_task_block_ref);
    // Block refs: the closed entry was the pre-link running entry
    // (`destination` still carries its pre-link line); a moved source
    // resolves through the item's line map; the next entry is named by
    // the close card, so it shows even when byte-identical.
    let post_day = planner.read_existing(&day_file)?;
    let closed_line = refresh_close_headline(&post_day, &mut summary);
    let mut pomodoro_refs = vec![PomodoroBlockRef::at(
        PomodoroBlockRole::Closed,
        destination.line.saturating_sub(1),
        closed_line,
    )];
    if let Some(moved) = source.as_ref() {
        pomodoro_refs.push(PomodoroBlockRef::unlinked_before(
            moved.line.saturating_sub(1),
        ));
    }
    if let Some(next) = summary.next_pomodoro.as_ref() {
        let after = locate_next_headline(&post_day, next);
        pomodoro_refs.push(if next.created {
            PomodoroBlockRef::created(PomodoroBlockRole::Next, after)
        } else {
            PomodoroBlockRef::resolved(PomodoroBlockRole::Next, after)
        });
    }
    pomodoro_refs.extend(guard_pomodoro_refs);
    // Final post-image for the linked task (close starts it to [/]).
    let final_task_line =
        final_task_line_for(planner, &request.bob_dir, &route, block_id)
            .unwrap_or_else(|| {
                staged_task_contents
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string()
            });
    let (final_status_symbol, final_status_name) = {
        let target_path = request.bob_dir.join(rel_target.clone());
        let contents = planner
            .current_contents(&target_path)
            .ok()
            .flatten()
            .unwrap_or_default();
        let scan = note_tasks::scan(&contents, &settings);
        match scan.by_block_id(block_id) {
            BlockIdLookup::Found(task) => {
                (task.status_symbol, task.status_name.clone())
            }
            _ => (updated_task.status_symbol, updated_task.status_name.clone()),
        }
    };
    destination.time_range =
        Some(format!("{}-{}", summary.closed.start, summary.closed.end));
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
            routed: true,
            route: Some(route.clone()),
            route_label: route_label(&route),
            relative_target: rel_target.to_string_lossy().into_owned(),
            target: target.display().to_string(),
            text: String::new(),
            task_line: final_task_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created,
            scheduled: None,
            priority: None,
            priority_label: None,
            // Link forms stay strictly additive: keep the non-close
            // counterpart's placement. Only whole-item `x` is "closed".
            fresh: None,
            fresh_lane: None,
            placement: Placement::Linked,
            sub_bullets: Vec::new(),
            notes: Vec::new(),
            drawers: Vec::new(),
            clip: None,
            clips: Vec::new(),
            schedule_log: task_plan.schedule_log.clone(),
            block_id: Some(block_id.to_string()),
            day_file: Some(day_file_label),
            block_link: Some(block_link),
            pomodoro_link_placement: link_placement,
            parent_line: None,
            parent_text: None,
            drawer: None,
            task_line_todos: Default::default(),
            marks: Vec::new(),
            preview_rows: Vec::new(),
            parent_status_symbol: None,
            parent_status_name: None,
            toggle_direction: None,
            previous_task_line: Some(previous_task_line),
            status_symbol: Some(final_status_symbol),
            status_name: Some(final_status_name),
            previous_status_symbol: Some(previous_status_symbol),
            previous_status_name: Some(previous_status_name),
            pomodoro_name: destination.name.clone(),
            creates_pomodoro: Some(false),
            pomodoro_already_linked: None,
            removed_pomodoro_links: None,
            removed_scheduled: task_plan.removed_scheduled.clone(),
            pomodoro_selector_unused: None,
            toggle_behavior: None,
            status_changed: Some(previous_status_symbol != final_status_symbol),
            pomodoro_link_action: Some(action),
            pomodoro_link_source: source,
            pomodoro_link_destination: Some(destination),
            project_note: None,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: Some(summary),
            pomodoro_past: None,
            pomodoro_reset: None,
            dependency_update: None,
            consumed_links: Vec::new(),
            task_complete: None,
            took: None,
            past_record: None,
            toggle_task_description: Some(task_description),
            r#ref: None,
            gmail: Vec::new(),
            link_guard: close_link_guard,
            dropped_dependencies,
            blocks_line_updates: close_blocks_updates,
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
        pomodoro_refs,
        task_block_refs,
        project_move_landings: Vec::new(),
        req_owners: successors.req_owners,
        req_closing: successors.req_closing,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_pomodoro_close_task_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    now: chrono::NaiveDateTime,
    today: chrono::NaiveDate,
    planner: &mut CaptureBatchPlanner,
    warnings: &mut Vec<CaptureWarning>,
    route: &str,
    block_id: &str,
    close_spec: &PomodoroCloseSpec,
    capture_block: &str,
    close_dependencies: Option<(String, PlannedDependencyUpdateParts)>,
    dependency_ctx: &mut DependencyContext,
    task_theme_context: &mut CaptureTaskThemeContext,
    preview_marks: &mut PreviewMarks,
) -> Result<PlannedCaptureItem, CaptureError> {
    let selection = selection_from_spec(close_spec);
    // Body-bearing `<text> @route:block-id=x`: today's `:` new-task capture
    // forced into _R_, then close. This helper stages the new task and the
    // link into _R_, then returns a write plan; the caller closes afterwards.
    // To keep the planner atomic, we stage here and let the caller run the
    // close over the staged snapshot.
    let target = request.bob_dir.join(relative_target(Some(route)));
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let rel = close_day_relative(&request.bob_dir, &day_file);
    // Name the item's own spelling in the start-hint, not the solo form
    // that would fail with a missing-ID error.
    let body_text = parsed.body.trim();
    let link_hint = if body_text.is_empty() {
        format!("@{route}:{block_id}")
    } else {
        format!("{body_text} @{route}:{block_id}")
    };
    if paths_refer_to_same_file(&target, &day_file) {
        return Err(CaptureError::io(
            "routed note and Bob daily note must be different files",
        ));
    }
    if !planner.currently_exists(&day_file)? {
        return Err(CaptureError::io(format!(
            "no running Pomodoro to close: today's daily note `{rel}` does not exist"
        )));
    }
    let target_existed = planner.currently_exists(&target)?;
    let original_target =
        planner.current_contents(&target)?.unwrap_or_default();
    let in_use =
        planner.ids_in_use(&request.bob_dir, &target, &original_target);
    reject_duplicate_block_id(&in_use, block_id, &target)?;
    let (updated_target, placement) = if target_existed {
        insert_task_line(&original_target, capture_block)
    } else {
        validate_target_parent(&target)?;
        (format!("{capture_block}\n"), Placement::Created)
    };
    planner.stage(&target, updated_target)?;
    let day_contents = planner.read_existing(&day_file)?;
    // Surface section, none-running, and multiple-entry diagnostics from
    // pre-image lines before the link step shifts them. The successor
    // baseline is the post-link text, passed at the close call below.
    if let Some(error) = pre_link_running_error(&day_contents, &rel, &link_hint)
    {
        return Err(error);
    }
    let block_link = format!("[[{route}#^{block_id}]]");
    let (linked_day, _action, link_source, running_dest, _placement) =
        link_existing_task_into_running(
            planner,
            &request.bob_dir,
            &target,
            route,
            block_id,
            today,
            warnings,
            &day_file,
            &day_contents,
            &block_link,
        )
        .map_err(|error| {
            let message = error.message.clone();
            if message.contains("has no open timed entry")
                || message.contains("running entry disappeared")
            {
                let (next_name, next_line) =
                    close_next_from_contents(&day_contents);
                close_no_running_error(
                    &rel,
                    next_name.as_deref(),
                    next_line,
                    Some(&link_hint),
                )
            } else {
                error
            }
        })?;
    planner.stage(&day_file, linked_day.clone())?;
    let (sized_staging, effective_contents, effective_now) = if close_spec
        .size
        .is_some()
    {
        let running =
            capture_pomodoro_close::find_running_pomodoro(&linked_day)
                .map_err(|error| {
                    map_close_plan_error(
                capture_pomodoro_close::PomodoroClosePlanError::FindRunning(
                    error,
                ),
                &rel,
                Some(&link_hint),
            )
                })?;
        let staging = stage_sized_pomodoro_close(
                &linked_day,
                running.line,
                running.name.as_deref(),
                &close_spec.raw,
                close_spec.size.as_ref(),
                now,
            )?
            .ok_or_else(|| {
                CaptureError::io(
                    "pomodoro close capture invariant failed: missing sized staging",
                )
            })?;
        let close_now = staging.close_now;
        let sized_contents = staging.sized_contents.clone();
        planner.stage(&day_file, sized_contents.clone())?;
        (Some(staging), sized_contents, close_now)
    } else {
        (None, linked_day.clone(), now)
    };
    let vault = SnapshotCloseVault::from_planner(planner, &request.bob_dir);
    let types = task_theme_context.close_types(
        planner,
        &vault,
        &day_file,
        &effective_contents,
        warnings,
    );
    let (plan, sized_for_summary) = if let Some(staging) = &sized_staging {
        let plan = capture_pomodoro_close::plan_pomodoro_close(
            &day_file,
            &effective_contents,
            effective_now,
            // The draft minute, not the sized session end: the
            // tasks close at the gesture.
            Some(dependency_ctx.now),
            &vault,
            selection.as_ref(),
            types.as_ref().map(|types| &types.naming),
        )
        .map_err(|error| map_close_plan_error(error, &rel, Some(&link_hint)))?;
        (plan, Some(staging as &SizedCloseStaging))
    } else {
        let outcome = capture_pomodoro_close::plan_pomodoro_close_outcome(
            &day_file,
            &effective_contents,
            effective_now,
            // The draft minute every task this close completes shares.
            Some(dependency_ctx.now),
            &vault,
            selection.as_ref(),
            types.as_ref().map(|types| &types.naming),
        )
        .map_err(|error| map_close_plan_error(error, &rel, Some(&link_hint)))?;
        if let capture_pomodoro_close::PomodoroCloseOutcome::Reset(reset) =
            outcome
        {
            return plan_reset_task_item(
                request,
                parsed,
                today,
                planner,
                &day_file,
                &rel,
                &reset,
                close_spec,
                route,
                block_id,
                capture_block,
                placement,
                close_dependencies,
                link_source,
                running_dest,
            );
        }
        let capture_pomodoro_close::PomodoroCloseOutcome::Close(plan) = outcome
        else {
            return Err(CaptureError::io(
                "pomodoro close capture invariant failed: missing close plan",
            ));
        };
        (plan, None)
    };
    let (mut summary, extra_warnings) = build_close_summary_json(
        close_spec,
        &rel,
        &plan,
        effective_now,
        types.as_ref(),
        sized_for_summary,
    );
    emit_close_clock_warning(&plan, warnings);
    for warning in plan.warnings.iter().chain(extra_warnings.iter()) {
        if !warnings
            .iter()
            .any(|known| known.as_text() == Some(warning.as_str()))
        {
            warnings.push(warning.clone().into());
        }
    }
    preview_marks.mark_close_tasks(&mut summary.tasks, planner);
    stage_close_plan(planner, &plan)?;
    // Recovery plus successor linking on the post-close day text
    // (§12): successors land in the closed entry's continuation.
    let mut task_block_refs = Vec::new();
    let successors = plan_close_successors(
        request,
        today,
        planner,
        dependency_ctx,
        &plan,
        // §12.2/§12.18 baseline: post-link, pre-strike text.
        Some(linked_day.clone()),
        &day_file,
        &rel,
        &mut task_block_refs,
    )?;
    name_successor_continuation(&mut summary, &successors);
    remember_skipped_continuation(planner, &day_file, &plan, &summary);
    summary.unblocked = successors.unblocked;
    summary.keep_moving = successors.keep_moving;
    summary.relation_successors = successors.relation_successors;
    summary.relation_held = successors.relation_held;
    summary.relation_check = successors.relation_check;
    summary.relation_groups = successors.relation_groups;
    summary.still_blocked = successors.still_blocked;
    summary.unblocked_check = successors.unblocked_check;
    summary.project_folds = successors.project_folds;
    summary.keep_moving_folds = successors.keep_moving_folds;
    // Block refs: the closed entry was the pre-link running entry; a
    // moved source resolves through the item's line map; the next entry
    // is named by the close card, so it shows even when byte-identical.
    let post_day = planner.read_existing(&day_file)?;
    let closed_line = refresh_close_headline(&post_day, &mut summary);
    let mut pomodoro_refs = vec![PomodoroBlockRef::at(
        PomodoroBlockRole::Closed,
        running_dest.line.saturating_sub(1),
        closed_line,
    )];
    if let Some(moved) = link_source.as_ref() {
        pomodoro_refs.push(PomodoroBlockRef::unlinked_before(
            moved.line.saturating_sub(1),
        ));
    }
    if let Some(next) = summary.next_pomodoro.as_ref() {
        let after = locate_next_headline(&post_day, next);
        pomodoro_refs.push(if next.created {
            PomodoroBlockRef::created(PomodoroBlockRole::Next, after)
        } else {
            PomodoroBlockRef::resolved(PomodoroBlockRole::Next, after)
        });
    }
    let final_task_line =
        final_task_line_for(planner, &request.bob_dir, route, block_id)
            .unwrap_or_else(|| {
                capture_block.lines().next().unwrap_or("").to_string()
            });
    let (final_status_symbol, final_status_name) = {
        let target_path = request.bob_dir.join(relative_target(Some(route)));
        let contents = planner
            .current_contents(&target_path)
            .ok()
            .flatten()
            .unwrap_or_default();
        let settings = note_tasks::read_settings(&request.bob_dir);
        let scan = note_tasks::scan(&contents, &settings);
        match scan.by_block_id(block_id) {
            BlockIdLookup::Found(task) => {
                (Some(task.status_symbol), Some(task.status_name.clone()))
            }
            _ => (None, None),
        }
    };
    let day_file_label = day_file.display().to_string();
    let block_link = format!("[[{route}#^{block_id}]]");
    let destination = summary
        .next_pomodoro
        .as_ref()
        .map(|_| PomodoroLinkEndpoint {
            line: summary.pomodoro_line,
            name: summary.pomodoro_name.clone(),
            time_range: Some(format!(
                "{}-{}",
                summary.closed.start, summary.closed.end
            )),
            role: Some("current"),
            placed_type: None,
            merged: None,
        })
        .unwrap_or(PomodoroLinkEndpoint {
            line: summary.pomodoro_line,
            name: summary.pomodoro_name.clone(),
            time_range: Some(format!(
                "{}-{}",
                summary.closed.start, summary.closed.end
            )),
            role: Some("current"),
            placed_type: None,
            merged: None,
        });
    let relative_target_path = relative_target(Some(route));
    let target_path = request.bob_dir.join(&relative_target_path);
    let (close_task_blocks_updates, close_task_blocks_minted) =
        close_dependencies_blocks(
            planner,
            &request.bob_dir,
            &close_dependencies,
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
            routed: true,
            route: Some(route.to_string()),
            route_label: route_label(route),
            relative_target: relative_target_path
                .to_string_lossy()
                .into_owned(),
            target: target_path.display().to_string(),
            text: parsed.body.clone(),
            task_line: final_task_line,
            kind: capture_kind_label(&parsed.kind),
            fanout: None,
            created: date_string(today),
            scheduled: None,
            priority: None,
            priority_label: None,
            // Body-bearing closes keep the new-task placement, like the
            // non-close counterpart. Only whole-item `x` is "closed".
            fresh: None,
            fresh_lane: None,
            placement,
            sub_bullets: Vec::new(),
            notes: Vec::new(),
            drawers: Vec::new(),
            clip: None,
            clips: Vec::new(),
            schedule_log: None,
            block_id: Some(block_id.to_string()),
            day_file: Some(day_file_label),
            block_link: Some(block_link),
            pomodoro_link_placement: Some(placement),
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
            status_symbol: final_status_symbol,
            status_name: final_status_name,
            previous_status_symbol: Some(' '),
            previous_status_name: Some("Ready".to_string()),
            pomodoro_name: summary.pomodoro_name.clone(),
            creates_pomodoro: None,
            pomodoro_already_linked: None,
            removed_pomodoro_links: None,
            removed_scheduled: None,
            pomodoro_selector_unused: None,
            toggle_behavior: None,
            status_changed: Some(true),
            pomodoro_link_action: Some("linked"),
            pomodoro_link_source: None,
            pomodoro_link_destination: Some(destination),
            project_note: None,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: Some(summary),
            pomodoro_past: None,
            pomodoro_reset: None,
            dependency_update: close_dependencies
                .as_ref()
                .map(|(_, parts)| parts.summary.clone()),
            consumed_links: Vec::new(),
            task_complete: None,
            took: None,
            past_record: None,
            toggle_task_description: None,
            r#ref: None,
            gmail: Vec::new(),
            link_guard: None,
            dropped_dependencies: Vec::new(),
            blocks_line_updates: close_task_blocks_updates,
            minted_dependent_block_id: close_task_blocks_minted,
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
        pomodoro_refs,
        task_block_refs: match close_dependencies.as_ref() {
            Some((task_line, parts)) => {
                let mut refs = parts.target_refs.clone();
                if let Some(tracked) = locate_new_task_ref(
                    planner,
                    &request.bob_dir,
                    parts,
                    task_line,
                ) {
                    refs.insert(0, tracked);
                }
                refs.extend(task_block_refs);
                refs
            }
            None => task_block_refs,
        },
        project_move_landings: Vec::new(),
        req_owners: successors.req_owners,
        req_closing: successors.req_closing,
    })
}
