//! Daily-note selection and task-status sync orchestration.
use super::*;

use super::super::capture_dependency_tasks::{
    has_hide_tag, has_prj_is_blocked_tag,
};
use super::super::freshness::placement::{
    clear_keeps, mark_unblocked, prune_unblocked, UnblockScope,
};
use super::super::project_cancel::pending_cascade_hold_indexes;
use super::super::project_dependencies::{
    blocking_open_dependency_ids, effective_block_reasons,
    filter_internal_project_ids, project_block_reasons, BlockReason,
    ProjectBlockReasons, ProjectContext, ProjectTree,
};
use super::super::projects::edits::normalize_prj_is_blocked_tag;
use super::super::task_complete::is_recurring_task_line;
use super::snapshot_inputs;
use crate::native::day_span::adapter::adapt_contents;
use crate::native::day_span::compute::{compute, DaySpanPolicy};
use crate::native::gap_notes::{
    follow::{self, FollowScope},
    offer::format_colon,
    sync::{self, SyncSettings},
};
use crate::native::ledger_place;
use crate::native::pomodoro_homes::HomeResolver;
use chrono::Timelike;

pub(crate) fn daily_anchor_date(
    daily_path: &Path,
    effective_date: NaiveDate,
) -> NaiveDate {
    daily_path
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(native_pomodoro::parse_day_file_date)
        .unwrap_or(effective_date)
}

pub(crate) fn canonical_daily_date(relative_path: &Path) -> Option<NaiveDate> {
    let mut components = relative_path.components();
    let Component::Normal(year_component) = components.next()? else {
        return None;
    };
    let Component::Normal(file_component) = components.next()? else {
        return None;
    };
    if components.next().is_some() {
        return None;
    }
    let year_text = year_component.to_str()?;
    let file_name = file_component.to_str()?;
    if year_text.len() != 4
        || !year_text.bytes().all(|byte| byte.is_ascii_digit())
        || file_name.len() != 11
        || !file_name.ends_with(".md")
    {
        return None;
    }
    let date = native_pomodoro::parse_day_file_date(file_name)?;
    (year_text.parse::<i32>().ok()? == date.year()).then_some(date)
}

pub(super) fn previous_daily_path(
    vault: &Path,
    markdown_files: &[PathBuf],
    anchor: NaiveDate,
) -> Option<PathBuf> {
    markdown_files
        .iter()
        .filter_map(|path| {
            let relative_path = path.strip_prefix(vault).ok()?;
            let date = canonical_daily_date(relative_path)?;
            (date < anchor).then_some((date, path))
        })
        .max_by_key(|(date, _)| *date)
        .map(|(_, path)| path.clone())
}

/// The multiple-open-timed guard names each conflicting entry so the
/// 15-minute failure is actionable: name (or `(unnamed)`), 1-based line,
/// and time range, plus how to leave exactly one entry open.
pub(super) fn multiple_timed_error(
    daily_contents: &str,
    model: &PomodoroModel,
) -> SyncError {
    const PREFIX: &str = "Bob daily note has multiple open timed Pomodoros";
    let scan = capture_pomodoros::scan(daily_contents);
    let mut details = Vec::new();
    for entry in &model.entries {
        if !(entry.open && entry.timed && entry.has_child) {
            continue;
        }
        let line = entry.line_index + 1;
        let scanned = scan.entries.iter().find(|scanned| scanned.line == line);
        let (mut name, mut range) = scanned
            .map(|scanned| (scanned.name.clone(), scanned.time_range.clone()))
            .unwrap_or((None, None));
        // The capture scan only recognizes leading ranges, while this
        // guard accepts a range anywhere in the entry. Fall back to the
        // ledger parse so legacy `First (0900-0930)` lines still name
        // their entry and range.
        if name.is_none() || range.is_none() {
            let (fallback_name, fallback_range) =
                native_entry_name_and_range(&entry.context);
            if name.is_none() {
                name = fallback_name;
            }
            if range.is_none() {
                range = fallback_range;
            }
        }
        let name =
            name.unwrap_or_else(|| plan_budget::UNNAMED_THEME.to_string());
        details.push(match range {
            Some(range) => format!("{name} (line {line}, {range})"),
            None => format!("{name} (line {line})"),
        });
    }
    if details.is_empty() {
        return SyncError::new(PREFIX);
    }
    SyncError::new(format!(
        "{PREFIX}: {}; close all but one with `bob capture x`, or mark it `[x]`",
        details.join(", ")
    ))
}

/// Entry name and time range from the hooks' own ledger parse: the
/// task text with its time range removed, minus a leading `()` placeholder
/// and `—` name marker. Returns `(None, range)` when only a range parses,
/// so the caller prints `(unnamed)` with the range.
fn native_entry_name_and_range(
    context: &str,
) -> (Option<String>, Option<String>) {
    let Some(task) = native_pomodoro::open_ledger_task(context) else {
        return (None, None);
    };
    let Some((raw_range, start, end)) = native_pomodoro::task_time_range(task)
    else {
        return (None, None);
    };
    let mut candidate = task.replacen(raw_range, "", 1).trim().to_string();
    if let Some(rest) = candidate.strip_prefix("()") {
        candidate = rest.trim().to_string();
    }
    if let Some(rest) = candidate.strip_prefix('—') {
        candidate = rest.trim().to_string();
    }
    let name = (!candidate.is_empty()).then_some(candidate);
    (name, Some(format!("{start}-{end}")))
}

/// The read-only plan budget for a successful sync: the pure ledger
/// half plus the Today rows and lane meters. It never changes the
/// exit code and never writes. An invalid plan config yields `None`
/// (JSON `null`) and a single stderr warning. A daily note without a
/// Pomodoros section yields `None` unless it has planned Snoozed rows,
/// which still publish the snoozed meter and forecast.
pub(super) fn plan_budget_for_sync(
    bob_dir: &Path,
    daily_contents: &str,
    anchor: NaiveDate,
    daily_path: &Path,
    captured: &snapshot_inputs::CapturedConfig,
    snapshot_catalog: &crate::native::pomodoro_themes::Catalog,
) -> Option<plan_budget::PlanReport> {
    // Snapshot-inputs: plan config comes from the captured bytes. An
    // invalid captured config still yields `None` with one warning,
    // matching the live loader.
    let config = captured.plan.clone();
    // Preserve the live invalid-config warning when the captured bytes
    // fail to parse, using the same message shape.
    {
        let path = &captured.snapshot.path;
        let text = captured
            .snapshot
            .utf8_contents()
            .ok()
            .flatten()
            .unwrap_or_default();
        if captured.snapshot.bytes().is_some()
            && bob_config::parse_plan_config(&text, path).is_err()
            && let Err(error) = bob_config::parse_plan_config(&text, path)
        {
            let message = match error {
                bob_config::ConfigError::Read(message)
                | bob_config::ConfigError::Invalid(message) => message,
            };
            eprintln!(
                    "{COMMAND_NAME}: warning: invalid plan config: {message}; plan_budget is null"
                );
            return None;
        }
    }
    let daily_file = daily_path
        .strip_prefix(bob_dir)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| daily_path.display().to_string());
    let vault =
        plan_budget::off_clock::DiskCloseVault::new(bob_dir.to_path_buf());
    let day_relative = daily_path
        .strip_prefix(bob_dir)
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|_| daily_path.to_path_buf());
    let ledger = plan_budget::off_clock::compute_for_daily_in_vault(
        &vault,
        &day_relative,
        daily_contents,
        &config,
        Some(&daily_file),
    );
    let lanes =
        plan_budget::count_lanes(bob_dir, anchor, &config, &captured.agents);
    let today_result =
        plan_budget::today::today_tasks(bob_dir, &daily_file, daily_contents);
    let report = plan_budget::assemble_report(
        anchor,
        &daily_file,
        &config,
        &ledger,
        &lanes,
        &today_result,
    );
    let report = plan_budget::with_snoozed_forecast(
        report,
        bob_dir,
        &daily_file,
        Some(daily_contents),
    );
    if !ledger.has_section && report.snoozed.count == 0 {
        return None;
    }
    let report =
        plan_budget::with_today_roots(report, bob_dir, Path::new(&daily_file));
    // Snapshot-inputs: one captured catalog version for every consumer.
    // Plan-budget enrichment never re-reads the vault for themes.
    Some(plan_budget::with_theme_refs(report, snapshot_catalog))
}

pub(super) fn note_kind(contents: &str) -> NoteKind {
    let Some(frontmatter) = projects::parse_frontmatter(contents) else {
        return NoteKind::Other;
    };
    if projects::frontmatter_is_area(&frontmatter) {
        NoteKind::Area
    } else if projects::frontmatter_is_project(&frontmatter) {
        NoteKind::Project
    } else {
        NoteKind::Other
    }
}

/// Files whose mtime is in the future or unreadable: the guarded write
/// would refuse them without waiting, so a mint on that note must not
/// be listed this run (BR5).
fn quiet_deferred_files(files: &[FileScan]) -> BTreeSet<usize> {
    let now = SystemTime::now();
    files
        .iter()
        .enumerate()
        .filter(|(_, file)| file_would_defer_quietly(&file.path, now))
        .map(|(index, _)| index)
        .collect()
}

fn file_would_defer_quietly(path: &Path, now: SystemTime) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return true;
    };
    let Some(mtime) = metadata.modified().ok() else {
        return true;
    };
    now.duration_since(mtime).is_err()
}

pub(super) struct PendingPlan {
    pub(super) inputs: Vec<InputSnapshot>,
    pub(super) scan_paths: Vec<PathBuf>,
    pub(super) journal_paths: Vec<PathBuf>,
    pub(super) outputs: Vec<ComposedOutput>,
    pub(super) result: SyncResult,
    pub(super) daily_contents: String,
    pub(super) daily_path: PathBuf,
    pub(super) captured_config: snapshot_inputs::CapturedConfig,
    pub(super) snapshot_catalog: crate::native::pomodoro_themes::Catalog,
    pub(super) planning_now: NaiveDateTime,
    pub(super) anchor: NaiveDate,
}

pub(super) fn sync_task_statuses(
    request: &Request,
) -> Result<SyncResult, SyncError> {
    let pending = plan_pending(request)?;
    complete_once(request, pending)
}

pub(super) fn complete_once(
    request: &Request,
    pending: PendingPlan,
) -> Result<SyncResult, SyncError> {
    if request.dry_run {
        return Ok(finish_with_budget(
            request,
            &pending,
            ApplyReport::default(),
            LockTimings::default(),
        ));
    }
    let env = RetryEnv::production_clocks();
    let mut timings = LockTimings::default();
    apply_pending_live(
        request,
        &pending,
        &env,
        LockPollBudget {
            window: Duration::ZERO,
            overall_remaining: Duration::ZERO,
        },
        &mut timings,
    )
}

pub(super) fn finish_with_budget(
    request: &Request,
    pending: &PendingPlan,
    apply_report: ApplyReport,
    timings: LockTimings,
) -> SyncResult {
    let plan_budget = plan_budget_for_sync(
        &request.bob_dir,
        &pending.daily_contents,
        pending.anchor,
        &pending.daily_path,
        &pending.captured_config,
        &pending.snapshot_catalog,
    );
    let mut result = pending.result.clone();
    result.applied_files = apply_report.applied_files;
    result.deferred_files = apply_report.deferred_files;
    result.recovery_directory = apply_report.recovery_directory;
    result.plan_budget = plan_budget;
    result.lock = timings;
    result
}

pub(super) fn apply_pending_live(
    request: &Request,
    pending: &PendingPlan,
    env: &RetryEnv,
    budget: LockPollBudget,
    timings: &mut LockTimings,
) -> Result<SyncResult, SyncError> {
    let sleep = Rc::clone(&env.sleep);
    let (plan, session) = write_plan_and_session(
        &request.bob_dir,
        &pending.inputs,
        &pending.scan_paths,
        &pending.journal_paths,
        pending.outputs.clone(),
        Box::new(move |duration| sleep(duration)),
    )?;

    let apply_started = (env.now)();
    wait_quiet_period(&plan, &session)
        .map_err(|error| SyncError::from_apply(error).with_lock(*timings))?;
    let spent = (env.now)().saturating_duration_since(apply_started);
    let lock_timeout = remaining_poll_timeout(budget, spent);

    let mut waited = Duration::ZERO;
    let mut probes = 0_u64;
    let acquired = ob::acquire_lock_waiting_with_clock(
        lock_timeout,
        || (env.now)(),
        |duration| (env.sleep)(duration),
        |event| match event {
            ob::LockWaitEvent::Acquired {
                waited: event_waited,
                probes: event_probes,
            }
            | ob::LockWaitEvent::TimedOut {
                waited: event_waited,
                probes: event_probes,
            }
            | ob::LockWaitEvent::Failed {
                waited: event_waited,
                probes: event_probes,
            } => {
                waited = event_waited;
                probes = event_probes;
            }
            ob::LockWaitEvent::Contended(_) => {}
        },
    );
    let lock = match acquired {
        Ok(guard) => {
            timings.add_wait(guard.waited, guard.probes);
            guard
        }
        Err(ob::LockWaitError::Timeout { .. }) => {
            timings.add_wait(waited, probes.max(1));
            return Err(SyncError::from_apply(ApplyError::lock_contention())
                .with_lock(*timings));
        }
        Err(ob::LockWaitError::Open { path, error })
        | Err(ob::LockWaitError::Acquire { path, error }) => {
            timings.add_wait(waited, probes);
            return Err(SyncError::from_apply(ApplyError::lock_io(
                &path, error,
            ))
            .with_lock(*timings));
        }
    };

    let hold_start = lock.acquired_at;
    let account_hold = |timings: &mut LockTimings| {
        timings.add_hold((env.now)().saturating_duration_since(hold_start));
    };

    #[cfg(test)]
    apply_phase_hooks::run_during_apply();

    if let Err(error) = verify_quiet_without_sleep(&plan, &session) {
        drop(lock);
        account_hold(timings);
        return Err(SyncError::from_apply(error).with_lock(*timings));
    }
    if snapshot_inputs::planning_clock_stale(
        pending.planning_now,
        bob_env::current_datetime_for_tick_boundary(
            bob_env::TickBoundaryKind::TaskReconcileDate,
        ),
        pending.result.next_boundary,
    ) {
        drop(lock);
        account_hold(timings);
        return Err(SyncError::from_apply(ApplyError::vault_changed(
            &plan,
            &[],
            None,
            "planning clock reached the plan's next time boundary",
        ))
        .with_lock(*timings));
    }

    let apply_result = apply_reconcile_plan(&plan, &session);
    drop(lock);
    account_hold(timings);
    #[cfg(test)]
    apply_phase_hooks::run_after_release();
    let apply_report = match apply_result {
        Ok(outcome) => apply_report_from_outcome(&request.bob_dir, outcome),
        Err(error) => {
            return Err(SyncError::from_apply_with_vault(
                error,
                &request.bob_dir,
            )
            .with_lock(*timings));
        }
    };
    Ok(finish_with_budget(request, pending, apply_report, *timings))
}

#[cfg(test)]
pub(super) mod apply_phase_hooks {
    use std::cell::RefCell;

    thread_local! {
        static DURING_PLANNING: RefCell<Option<Box<dyn Fn()>>> =
            RefCell::new(None);
        static DURING_APPLY: RefCell<Option<Box<dyn Fn()>>> =
            RefCell::new(None);
        static AFTER_RELEASE: RefCell<Option<Box<dyn Fn()>>> =
            RefCell::new(None);
    }

    pub(crate) fn set(
        during_planning: Option<Box<dyn Fn()>>,
        during_apply: Option<Box<dyn Fn()>>,
        after_release: Option<Box<dyn Fn()>>,
    ) {
        DURING_PLANNING.with(|slot| *slot.borrow_mut() = during_planning);
        DURING_APPLY.with(|slot| *slot.borrow_mut() = during_apply);
        AFTER_RELEASE.with(|slot| *slot.borrow_mut() = after_release);
    }

    pub(crate) fn clear() {
        set(None, None, None);
    }

    pub(super) fn run_during_planning() {
        DURING_PLANNING.with(|slot| {
            if let Some(hook) = slot.borrow().as_ref() {
                hook();
            }
        });
    }

    pub(super) fn run_during_apply() {
        DURING_APPLY.with(|slot| {
            if let Some(hook) = slot.borrow().as_ref() {
                hook();
            }
        });
    }

    pub(super) fn run_after_release() {
        AFTER_RELEASE.with(|slot| {
            if let Some(hook) = slot.borrow().as_ref() {
                hook();
            }
        });
    }
}

pub(super) fn plan_pending(
    request: &Request,
) -> Result<PendingPlan, SyncError> {
    // Snapshot-inputs: one effective planning clock for the whole run.
    // A new attempt refreshes it; a plan is rejected across a relevant
    // clock boundary before writing.
    let planning_now = bob_env::current_datetime_for_tick_boundary(
        bob_env::TickBoundaryKind::TaskReconcileDate,
    );
    // Configuration captured once, then parsed from those bytes for
    // every planning consumer (dependencies, relations, plan config,
    // type sources, resolver type rules). A controlled edit after the
    // first read cannot affect the plan without invalidating the set.
    let captured_config = snapshot_inputs::capture_config()?;

    let daily_path = native_pomodoro::day_file_for(&request.bob_dir);
    let daily_snapshot = match capture_required(&daily_path, InputKind::Daily) {
        Ok(snapshot) => snapshot,
        Err(CaptureError::NotFound(_)) => {
            return Err(SyncError::new(format!(
                "daily note does not exist: {}",
                daily_path.display()
            )));
        }
        Err(error) => {
            return Err(capture_to_sync("read daily note", error));
        }
    };
    let daily_contents = required_utf8(&daily_snapshot)
        .map_err(|error| capture_to_sync("read daily note", error))?;
    let mut inputs = vec![daily_snapshot.clone()];
    snapshot_inputs::push_snapshot_input(
        &mut inputs,
        captured_config.snapshot.clone(),
    );
    let daily_lines = logical_lines(&daily_contents);
    let section = native_pomodoro::pomodoros_section_range(&daily_lines)
        .ok_or_else(|| {
            SyncError::new(format!(
                "daily note has no Pomodoros section: {}",
                daily_path.display()
            ))
        })?;
    let pomodoro_model = scan_pomodoros(&daily_lines, section.clone());
    let timed_open = pomodoro_model
        .entries
        .iter()
        .filter(|entry| entry.open && entry.timed && entry.has_child)
        .count();
    if timed_open > 1 {
        return Err(multiple_timed_error(&daily_contents, &pomodoro_model));
    }

    let settings_path = request.bob_dir.join(TASKS_SETTINGS);
    let settings_snapshot =
        capture_optional(&settings_path, InputKind::TasksSettings)
            .map_err(|error| capture_to_sync("read Tasks settings", error))?;
    let settings = parse_tasks_settings(
        &settings_path,
        settings_snapshot
            .utf8_contents()
            .map_err(|error| capture_to_sync("read Tasks settings", error))?
            .as_deref(),
    );
    // Raw settings bytes fingerprint the cached facts. Copy them before
    // the snapshot moves into the read-set.
    let settings_bytes_owned: Option<Vec<u8>> =
        settings_snapshot.bytes().map(|bytes| bytes.to_vec());
    push_unique_input(&mut inputs, settings_snapshot);
    let markdown_files = markdown_files(&request.bob_dir).map_err(|error| {
        SyncError::io("scan vault", &request.bob_dir, error)
    })?;
    let now = planning_now;
    let anchor = daily_anchor_date(&daily_path, now.date());
    let previous_daily_path =
        previous_daily_path(&request.bob_dir, &markdown_files, anchor);
    let canonical_daily_path = daily_path.canonicalize().ok();
    // Snapshot-inputs: capture every note's exact bytes first for the
    // guarded read-set, exactly as before (membership, UTF-8, and error
    // behavior unchanged). File-local grammar then hydrates from the
    // reconcile-facts cache keyed by those exact bytes, never by a second
    // disk read that could race the captured snapshot.
    let mut captured_strings: Vec<(PathBuf, PathBuf, String)> =
        Vec::with_capacity(markdown_files.len());
    for path in markdown_files {
        let same_as_daily = path == daily_path
            || canonical_daily_path.as_ref().is_some_and(|daily| {
                path.canonicalize().ok().as_ref() == Some(daily)
            });
        let contents = if same_as_daily {
            daily_contents.clone()
        } else {
            let snapshot = capture_required(&path, InputKind::Note)
                .map_err(|error| capture_to_sync("read note", error))?;
            let contents = required_utf8(&snapshot)
                .map_err(|error| capture_to_sync("read note", error))?;
            push_unique_input(&mut inputs, snapshot);
            contents
        };
        let relative_path = path
            .strip_prefix(&request.bob_dir)
            .map(Path::to_path_buf)
            .map_err(|_| {
                SyncError::new(format!(
                    "note is not under the vault root: {}",
                    path.display()
                ))
            })?;
        captured_strings.push((path, relative_path, contents));
    }
    let captured_bytes: Vec<(PathBuf, String, Vec<u8>)> = captured_strings
        .iter()
        .map(|(path, relative, contents)| {
            (
                path.clone(),
                relative.to_string_lossy().replace('\\', "/"),
                contents.as_bytes().to_vec(),
            )
        })
        .collect();
    let cached_facts = super::facts::load_reconcile_facts(
        &request.bob_dir,
        &captured_bytes,
        &settings,
        settings_bytes_owned.as_deref(),
    )
    .map_err(|error| {
        SyncError::io("read note", &error.path.clone(), error.error)
    })?;
    let mut files = Vec::with_capacity(captured_strings.len());
    for (path, relative_path, contents) in captured_strings {
        let relative_slash = relative_path.to_string_lossy().replace('\\', "/");
        // Every captured note was just validated as UTF-8 above, so its
        // cached fact is always present; the fallback re-parses the same
        // captured bytes and never touches disk.
        let tasks = cached_facts.get(&relative_slash).map_or_else(
            || parse_tasks(&contents, &settings),
            super::facts::hydrate_tasks,
        );
        files.push(FileScan {
            path,
            relative_path,
            contents,
            tasks,
        });
    }

    let original_note_index = NoteIndex::from_paths(
        files.iter().map(|file| file.relative_path.clone()),
    );
    let snoozed = super::super::snooze::read::planned_from_snapshot(
        &daily_contents,
        daily_path
            .strip_prefix(&request.bob_dir)
            .unwrap_or(&daily_path),
        anchor,
        now.date(),
        &original_note_index,
        &settings,
        |path| {
            files
                .iter()
                .find(|file| file.relative_path == path)
                .map(|file| file.contents.as_str())
        },
    );
    let original_task_blocks = task_blocks(&files);
    let daily_relative = daily_path.strip_prefix(&request.bob_dir).ok();
    let previous_daily_relative =
        previous_daily_path.as_ref().and_then(|path| {
            path.strip_prefix(&request.bob_dir)
                .ok()
                .map(Path::to_path_buf)
        });
    let previous_daily_references = previous_daily_path
        .as_ref()
        .and_then(|path| files.iter().find(|file| &file.path == path))
        .and_then(|file| {
            let lines = logical_lines(&file.contents);
            let section = native_pomodoro::pomodoros_section_range(&lines)?;
            Some(scan_pomodoros(&lines, section).recent_references)
        })
        .unwrap_or_default();
    if let Some(path) = &previous_daily_path {
        if let Some(existing) =
            inputs.iter_mut().find(|input| input.path == *path)
        {
            existing.kind = InputKind::PreviousDaily;
        } else {
            let snapshot = capture_required(path, InputKind::PreviousDaily)
                .map_err(|error| {
                    capture_to_sync("read previous daily note", error)
                })?;
            push_unique_input(&mut inputs, snapshot);
        }
    }
    let archive_catalog = archive_reference_catalog(
        &request.bob_dir,
        &settings,
        pomodoro_model
            .all_references
            .iter()
            .chain(previous_daily_references.iter()),
        &mut inputs,
    )?;
    let original_reference_resolver = TaskReferenceResolver {
        note_index: &original_note_index,
        task_blocks: &original_task_blocks,
        archive_catalog: &archive_catalog,
    };
    let mut structural_unresolved = Vec::new();
    let mut original_resolved_references = BTreeMap::new();
    for reference in &pomodoro_model.all_references {
        let Some(resolved) = resolve_task_reference(
            reference,
            daily_relative,
            &original_reference_resolver,
            ReferenceContext::CurrentDaily,
            &settings,
            &mut structural_unresolved,
        ) else {
            continue;
        };
        original_resolved_references.insert(reference.clone(), resolved);
    }

    let removed_duplicate_lines = plan_duplicate_line_removals(
        &daily_lines,
        &pomodoro_model,
        &original_resolved_references,
    );
    let deleted_lines = removed_duplicate_lines
        .iter()
        .map(|item| item.line_number - 1)
        .collect::<BTreeSet<_>>();
    let mut display_texts =
        task_display_texts(&files, &original_resolved_references, &settings);
    display_texts.extend(archive_catalog.display_texts.clone());
    let structural_plan = plan_structural_changes(
        &daily_lines,
        &pomodoro_model,
        &original_resolved_references,
        &settings.done_statuses,
        &settings.status_types,
        &deleted_lines,
        true,
        &display_texts,
    );
    let structurally_updated_daily = apply_structural_plan(
        &daily_contents,
        &pomodoro_model,
        &structural_plan,
    );
    let empty_pomodoro_plan = plan_empty_pomodoro_removals_with_options(
        &structurally_updated_daily,
        &pomodoro_model,
        true,
    );
    let mut normalized_daily = apply_empty_pomodoro_plan(
        &structurally_updated_daily,
        &empty_pomodoro_plan,
    );
    let mut updated_lines = logical_lines(&normalized_daily);
    let mut updated_section =
        native_pomodoro::pomodoros_section_range(&updated_lines)
            .expect("the structural rewrite preserves the Pomodoros section");
    let mut updated_pomodoro_model =
        scan_pomodoros(&updated_lines, updated_section.clone());
    // Settle ended off-clock Event Tasks into closed off-clock MEETs.
    // Runs on the structurally normalized ledger at now, before status
    // derivation, so completed rows and new MEETs flow through the rest
    // of this pass. Same-note links resolve locally; explicit paths to
    // the daily note resolve too.
    let home_store =
        snapshot_inputs::CapturedHomeStore::open(&request.bob_dir, &files)?;
    let mut home_resolver =
        home_store.resolver(captured_config.type_rules.clone());
    #[cfg(test)]
    apply_phase_hooks::run_during_planning();
    let mut settled_events: Vec<SettledEvent> = Vec::new();
    let mut settle_removed_empty: Vec<RemovedEmptyPomodoro> = Vec::new();
    let mut sorted_pomodoros = Vec::new();
    let mut closed_sort_changed = false;
    let mut next_boundary = bob_env::next_day_boundary_utc(planning_now);
    if let Some(daily_rel) = daily_relative {
        let daily_rel_buf = daily_rel.to_path_buf();
        let daily_stem = daily_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string();
        let daily_no_ext = daily_rel
            .to_string_lossy()
            .trim_end_matches(".md")
            .to_string();
        let mut settle_resolved: BTreeMap<RawReference, ResolvedReference> =
            BTreeMap::new();
        for reference in &updated_pomodoro_model.all_references {
            let target = reference.target.trim();
            if target.is_empty()
                || target == daily_stem
                || target == daily_no_ext
            {
                settle_resolved.insert(
                    reference.clone(),
                    ResolvedReference {
                        path: daily_rel_buf.clone(),
                        statuses: Vec::new(),
                    },
                );
            }
        }
        let now_dt = planning_now;
        let settle = plan_settle(
            &normalized_daily,
            &daily_rel_buf,
            anchor,
            now_dt,
            &settle_resolved,
            &settings.global_filter,
            &mut home_resolver,
        );
        if let Some(boundary) = settle
            .next_boundary
            .and_then(bob_env::local_datetime_to_utc)
        {
            next_boundary = Some(
                next_boundary.map_or(boundary, |current| current.min(boundary)),
            );
        }
        if !settle.settled.is_empty() || settle.contents != normalized_daily {
            normalized_daily = settle.contents;
            settled_events = settle.settled;
            settle_removed_empty = settle.removed_empty;
            updated_lines = logical_lines(&normalized_daily);
            updated_section =
                native_pomodoro::pomodoros_section_range(&updated_lines)
                    .expect("settle preserves the Pomodoros section");
            updated_pomodoro_model =
                scan_pomodoros(&updated_lines, updated_section.clone());
        }

        let sorted = ledger_place::sort_closed_pomodoros(&normalized_daily);
        if sorted.changed {
            for event in &mut settled_events {
                if let Some(mapped) =
                    sorted.line_map.get(&event.line_number.saturating_sub(1))
                {
                    event.line_number = mapped + 1;
                }
                if let Some(mapped) =
                    sorted.line_map.get(&event.entry_line.saturating_sub(1))
                {
                    event.entry_line = mapped + 1;
                }
            }
            normalized_daily = sorted.contents;
            updated_lines = logical_lines(&normalized_daily);
            updated_section =
                native_pomodoro::pomodoros_section_range(&updated_lines)
                    .expect("sorting preserves the Pomodoros section");
            updated_pomodoro_model =
                scan_pomodoros(&updated_lines, updated_section.clone());
            closed_sort_changed = true;
        }
        sorted_pomodoros = sorted
            .moved
            .into_iter()
            .map(|item| SortedPomodoro {
                name: item.name,
                span: item.span,
            })
            .collect();
    }
    if let Some(error) = home_store.take_error() {
        return Err(error);
    }
    // Coalesce credit-neutral continuous sessions after settle has produced
    // the final structural ledger and before any later stage reads it.
    let mut coalesced_pomodoros = Vec::new();
    if let Some(daily_rel) = daily_relative {
        let coalesced =
            plan_coalesce(&normalized_daily, daily_rel, &mut home_resolver);
        if coalesced.contents != normalized_daily {
            normalized_daily = coalesced.contents;
            updated_lines = logical_lines(&normalized_daily);
            updated_section =
                native_pomodoro::pomodoros_section_range(&updated_lines)
                    .expect("coalescing preserves the Pomodoros section");
            updated_pomodoro_model =
                scan_pomodoros(&updated_lines, updated_section.clone());
        }
        coalesced_pomodoros = coalesced.coalesced;
    }
    if let Some(error) = home_store.take_error() {
        return Err(error);
    }
    let mut files = files;
    let canonical_daily_path = daily_path.canonicalize().ok();
    if let Some(file) = files.iter_mut().find(|file| {
        file.path == daily_path
            || canonical_daily_path.as_ref().is_some_and(|daily| {
                file.path.canonicalize().ok().as_ref() == Some(daily)
            })
    }) {
        file.contents = normalized_daily.clone();
        file.tasks = parse_tasks(&file.contents, &settings);
    }
    let note_index = NoteIndex::from_paths(
        files.iter().map(|file| file.relative_path.clone()),
    );
    // Recognition and `parent:` do not change in R1–R10. Build the
    // hierarchy from this pre-reconcile scan so both dependency projection
    // and the later status pass share one resolution of the tree.
    let project_contexts: Vec<ProjectContext> =
        files.iter().map(ProjectContext::for_note).collect();
    let empty_project_reasons =
        vec![ProjectBlockReasons::default(); files.len()];
    let mut project_tree = ProjectTree::build(
        &files,
        &project_contexts,
        &empty_project_reasons,
        &note_index,
    );
    let task_counts: Vec<usize> =
        files.iter().map(|file| file.tasks.len()).collect();
    let reconcile = reconcile_dependencies(
        &request.bob_dir,
        &mut files,
        &note_index,
        &project_tree,
        &settings,
        previous_daily_path.as_deref(),
        &mut inputs,
    )?;
    for file_index in &reconcile.touched_files {
        let file = &mut files[*file_index];
        file.tasks = parse_tasks(&file.contents, &settings);
    }
    for (file_index, file) in files.iter().enumerate() {
        debug_assert_eq!(
            file.tasks.len(),
            task_counts[file_index],
            "R1–R10 never adds or removes task lines"
        );
    }
    let previous_daily_file = previous_daily_path
        .as_ref()
        .and_then(|path| files.iter().position(|file| &file.path == path));
    let quiet_deferred = quiet_deferred_files(&files);
    // Snapshot-inputs: dependencies/relations flags come from the captured
    // config bytes, never a second filesystem read. Warnings match the
    // live loaders' stderr behaviour.
    for warning in &captured_config.relation_warnings {
        eprintln!(
            "{COMMAND_NAME}: warning: invalid relations config: {warning}"
        );
    }
    let blocks_enabled = captured_config.blocks_enabled;
    let mut pre_reconcile = reconcile.original_contents;
    let relations_enabled = captured_config.relations_enabled;
    let mentions_enabled = captured_config.mentions_enabled;
    for snapshot in home_store.drain_extras() {
        snapshot_inputs::push_snapshot_input(&mut inputs, snapshot);
    }
    let relation_archives = load_relation_archives(
        &request.bob_dir,
        &settings,
        &files,
        &mut inputs,
        mentions_enabled,
    )?;
    home_store.ingest_scans(&relation_archives);
    home_resolver.refresh();
    // Even archives without relationship lines can own a colliding ID.
    // Use the full captured read set, including the archives excluded by
    // the relation prefilter, for both mirror passes.
    let mut reservations =
        crate::native::collect_done::BlockIdReservations::from_notes(
            inputs.iter().filter_map(|input| {
                if !matches!(
                    input.kind,
                    InputKind::Note
                        | InputKind::Daily
                        | InputKind::PreviousDaily
                        | InputKind::Archive
                ) {
                    return None;
                }
                Some((
                    input.path.strip_prefix(&request.bob_dir).ok()?,
                    std::str::from_utf8(input.bytes()?).ok()?,
                ))
            }),
        );
    let blocks = reconcile_blocks_lines(
        &mut files,
        &mut reservations,
        &note_index,
        &settings,
        &reconcile.explicit_edges,
        &reconcile.uncertain_dependents,
        previous_daily_file,
        &quiet_deferred,
        blocks_enabled,
    )?;
    for (file_index, original) in blocks.original_contents {
        pre_reconcile.entry(file_index).or_insert(original);
    }
    let mut reconcile_touched = reconcile.touched_files;
    reconcile_touched.extend(blocks.touched_files);
    for file_index in files.iter().enumerate().map(|(index, _)| index) {
        debug_assert_eq!(
            files[file_index].tasks.len(),
            task_counts[file_index],
            "BLOCKS projection never adds or removes task lines"
        );
    }
    let relations = reconcile_relation_lines(
        &mut files,
        &mut reservations,
        &note_index,
        &relation_archives,
        &settings,
        previous_daily_file,
        &quiet_deferred,
        &reconcile.uncertain_dependents,
        relations_enabled,
        mentions_enabled,
    )?;
    for (file_index, original) in relations.original_contents {
        pre_reconcile.entry(file_index).or_insert(original);
    }
    reconcile_touched.extend(relations.touched_files);
    for file_index in files.iter().enumerate().map(|(index, _)| index) {
        debug_assert_eq!(
            files[file_index].tasks.len(),
            task_counts[file_index],
            "LINKED FROM projection never adds or removes task lines"
        );
    }
    let mut dependency_warnings = reconcile.warnings;
    dependency_warnings.extend(blocks.warnings);
    let task_blocks = task_blocks(&files);
    let mut unresolved = Vec::new();
    let dependency_edges =
        dependency_edges(&files, &note_index, &task_blocks, &project_tree);
    let reference_resolver = TaskReferenceResolver {
        note_index: &note_index,
        task_blocks: &task_blocks,
        archive_catalog: &archive_catalog,
    };
    let mut resolved_references = BTreeMap::new();
    for reference in &updated_pomodoro_model.all_references {
        let Some(resolved) = resolve_task_reference(
            reference,
            daily_relative,
            &reference_resolver,
            ReferenceContext::CurrentDaily,
            &settings,
            &mut unresolved,
        ) else {
            continue;
        };
        resolved_references.insert(reference.clone(), resolved);
    }
    let direct_desired = updated_pomodoro_model
        .raw_references
        .iter()
        .filter_map(|reference| {
            resolved_references.get(reference).map(|resolved| {
                (resolved.path.clone(), reference.block_id.clone())
            })
        })
        .collect::<BTreeSet<_>>();
    // ADJ-11 limits dependency promotion: a `^prj` target reached
    // through a dep edge is never raised, but a directly linked `^prj`
    // is desired at Next like any linked task. The walk continues
    // through it either way.
    let project_task_identities = project_task_identities(&files);
    let desired = desired_statuses(
        &direct_desired,
        &dependency_edges,
        &task_blocks,
        &project_task_identities,
    );
    let dependency_desired = desired
        .keys()
        .filter(|identity| !direct_desired.contains(*identity))
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut recent_activity_roots = updated_pomodoro_model
        .recent_references
        .iter()
        .filter_map(|reference| {
            resolved_references.get(reference).map(|resolved| {
                (resolved.path.clone(), reference.block_id.clone())
            })
        })
        .collect::<BTreeSet<_>>();
    recent_activity_roots.extend(resolve_recent_references(
        &previous_daily_references,
        previous_daily_relative.as_deref(),
        &reference_resolver,
        &settings,
        &mut unresolved,
    ));
    let recent_activity_references = recent_activity_roots.len();
    let recovery_desired = desired_statuses(
        &recent_activity_roots,
        &dependency_edges,
        &task_blocks,
        &project_task_identities,
    );
    let task_dependency_states =
        task_dependency_states(&files, &reconcile.archive_closed_ids);
    let pending_holds = pending_cascade_hold_indexes(&files, &note_index);
    // Project blocking (`docs/task-dependencies.md` §13.3): derive own
    // reasons from the reconciled fields, then remove same-note and
    // descendant-internal targets before publishing them through the tree.
    let project_reasons: Vec<ProjectBlockReasons> = files
        .iter()
        .enumerate()
        .map(|(file_index, file)| {
            let context = &project_contexts[file_index];
            if !context.recognised {
                return ProjectBlockReasons::default();
            }
            let open_ids = context
                .project_task_index()
                .and_then(|task_index| {
                    task_dependency_states.get(&(file_index, task_index))
                })
                .map(|state| state.open_dependency_ids.clone())
                .unwrap_or_default();
            let open_ids = filter_internal_project_ids(file, &open_ids);
            let open_ids = project_tree
                .filter_descendant_ids(file_index, &files, &open_ids);
            project_block_reasons(context, &open_ids, anchor)
        })
        .collect();
    project_tree.set_project_reasons(&files, project_reasons);

    let mut marked_next = Vec::new();
    let mut marked_in_progress = Vec::new();
    let mut cleared = Vec::new();
    // Kept for JSON compatibility; sticky lanes never clear In Progress.
    let cleared_in_progress: Vec<ChangeItem> = Vec::new();
    let mut marked_blocked = Vec::new();
    let mut unblocked = Vec::new();
    let mut prj_is_blocked_tags_added = Vec::new();
    let mut prj_is_blocked_tags_stripped = Vec::new();
    let mut unblocked_fields_written = Vec::new();
    let mut unblocked_fields_pruned = Vec::new();
    let mut blocked_identities = BTreeSet::<(PathBuf, String)>::new();
    let mut blocked_reason_map =
        BTreeMap::<(PathBuf, String), Vec<BlockReason>>::new();
    let mut changes = Vec::new();
    let mut line_rewrite_files = BTreeSet::new();
    let mut kept_next = 0;
    let mut kept_in_progress = 0;
    for (file_index, file) in files.iter().enumerate() {
        if previous_daily_path
            .as_ref()
            .is_some_and(|path| file.path == *path)
        {
            continue;
        }
        let is_daily_note = canonical_daily_date(&file.relative_path).is_some()
            || file.path == daily_path;
        let file_lines = logical_lines(&file.contents);
        for (task_index, task) in file.tasks.iter().enumerate() {
            let task_identity = task.block_id.as_ref().map(|block_id| {
                super::super::snooze::state::TaskIdentity {
                    route: file.relative_path.clone(),
                    block_id: block_id.clone(),
                }
            });
            // Snoozed membership is read from the existing snapshot. It
            // contributes a recovery-only Next rank and daily Next grace,
            // never a promotion root or dependency edge.
            let directly_snoozed = task_identity
                .as_ref()
                .is_some_and(|identity| snoozed.contains(identity));
            let desired_status = task.block_id.as_ref().and_then(|block_id| {
                desired
                    .get(&(file.relative_path.clone(), block_id.clone()))
                    .copied()
            });
            let recovery_status = task.block_id.as_ref().and_then(|block_id| {
                let identity = (file.relative_path.clone(), block_id.clone());
                desired
                    .get(&identity)
                    .copied()
                    .into_iter()
                    .chain(recovery_desired.get(&identity).copied())
                    .chain(directly_snoozed.then_some(RankedStatus::Next))
                    .max()
            });
            let directly_recent = directly_snoozed
                || task.block_id.as_ref().is_some_and(|block_id| {
                    recent_activity_roots.contains(&(
                        file.relative_path.clone(),
                        block_id.clone(),
                    ))
                });
            let dependency_state = task_dependency_states
                .get(&(file_index, task_index))
                .cloned()
                .unwrap_or_default();
            // Effective blocking (§13.3): the task's own reasons plus
            // its project's `^prj` reasons when it is a resident. A
            // hand-set `[?]` on `^prj` is not a reason and blocks
            // nobody; recovery needs every reason gone. Same-note
            // ids on `^prj` stay off the live graph (PDR7).
            let open_ids = blocking_open_dependency_ids(
                file,
                task,
                &dependency_state.open_dependency_ids,
            );
            let open_ids = if project_tree.project_task_index(file_index)
                == Some(task_index)
            {
                let open_ids = filter_internal_project_ids(file, &open_ids);
                project_tree
                    .filter_descendant_ids(file_index, &files, &open_ids)
            } else {
                open_ids
            };
            let block_reasons = effective_block_reasons(
                task,
                &open_ids,
                &project_contexts[file_index],
                project_tree.own_reasons(file_index),
                project_tree.inherited(file_index),
                anchor,
            );
            let has_derived_block = !block_reasons.is_empty();
            let held = pending_holds.contains(&file_index);
            // Final Blocked set for consumption (§13.5): newly blocked
            // plus unchanged `[?]` with a remaining reason. Keyed by
            // identity, never by the `'?'` cache. A pending cascade
            // freezes already-Blocked residents so consume still sees them.
            if (has_derived_block
                || (held && task.status == '?' && task.status_type.is_open()))
                && task.status_recognized
                && task.status_type.is_open()
                && let Some(block_id) = &task.block_id
            {
                let identity = (file.relative_path.clone(), block_id.clone());
                blocked_identities.insert(identity.clone());
                blocked_reason_map.insert(identity, block_reasons.clone());
            }
            // Pending cascade: do not revive residents (or descendant
            // `^prj` lines) before sync writes the cascade. PDT4 canceled.
            let transition = if held {
                Transition::Unchanged
            } else {
                task_transition(
                    task,
                    desired_status,
                    recovery_status,
                    directly_recent,
                    has_derived_block,
                    is_daily_note,
                )
            };
            let replacement = match transition {
                Transition::MarkNext => Some('*'),
                Transition::MarkInProgress => Some('/'),
                Transition::Clear => Some(' '),
                Transition::MarkBlocked => Some('?'),
                Transition::Unblock(status) => Some(status.checkbox()),
                Transition::KeptNext
                | Transition::KeptInProgress
                | Transition::Unchanged => None,
            };
            match transition {
                Transition::MarkNext => {
                    let dependency =
                        task.block_id.as_ref().is_some_and(|block_id| {
                            dependency_desired.contains(&(
                                file.relative_path.clone(),
                                block_id.clone(),
                            ))
                        });
                    marked_next.push(change_item(file, task, dependency));
                }
                Transition::MarkInProgress => {
                    let dependency =
                        task.block_id.as_ref().is_some_and(|block_id| {
                            dependency_desired.contains(&(
                                file.relative_path.clone(),
                                block_id.clone(),
                            ))
                        });
                    marked_in_progress
                        .push(change_item(file, task, dependency));
                }
                Transition::Clear => {
                    cleared.push(change_item(file, task, false));
                }
                Transition::MarkBlocked => {
                    marked_blocked.push(dependency_status_change(
                        file,
                        task,
                        '?',
                        &dependency_state,
                        &block_reasons,
                    ));
                }
                Transition::Unblock(status) => {
                    unblocked.push(dependency_status_change(
                        file,
                        task,
                        status.checkbox(),
                        &dependency_state,
                        &block_reasons,
                    ));
                }
                Transition::KeptNext => kept_next += 1,
                Transition::KeptInProgress => kept_in_progress += 1,
                Transition::Unchanged => {}
            }
            // One line rewrite carries the status plus the derived
            // tag and `[unblocked::]` edits (§13.3, §13.7, UB vectors).
            // Closed lines are never edited.
            let task_open =
                task.status_recognized && task.status_type.is_open();
            let new_line = if task_open && !held {
                plan_task_line_rewrite(
                    file,
                    task,
                    file_lines.get(task.line_index).copied().unwrap_or(""),
                    replacement,
                    &project_contexts[file_index],
                    project_tree.own_reasons(file_index),
                    project_tree.inherited(file_index),
                    transition,
                    anchor,
                    is_daily_note,
                    &direct_desired,
                    directly_snoozed,
                    &mut prj_is_blocked_tags_added,
                    &mut prj_is_blocked_tags_stripped,
                    &mut unblocked_fields_written,
                    &mut unblocked_fields_pruned,
                )
            } else {
                None
            };
            if let Some(replacement) = replacement {
                // Status-only flips are the plain checkbox swap. Tag,
                // `[unblocked::]`, and prune rewrites are structural
                // and wait out the quiet period.
                let status_only = swap_status_byte(
                    file_lines.get(task.line_index).copied().unwrap_or(""),
                    task.status,
                    replacement,
                );
                if new_line.as_ref().is_some_and(|line| line != &status_only) {
                    line_rewrite_files.insert(file_index);
                }
                changes.push(PlannedChange {
                    file_index,
                    status_byte_offset: task.status_byte_offset,
                    replacement,
                    line_index: task.line_index,
                    new_line,
                });
            } else if let Some(new_line) = new_line {
                // Tag or prune edits with no status change still need
                // a plan entry so the rewrite reaches the write.
                // The byte swap is a no-op on the current status.
                line_rewrite_files.insert(file_index);
                changes.push(PlannedChange {
                    file_index,
                    status_byte_offset: task.status_byte_offset,
                    replacement: task.status,
                    line_index: task.line_index,
                    new_line: Some(new_line),
                });
            }
        }
    }

    if !marked_blocked.is_empty() || !unblocked.is_empty() {
        validate_blocked_status(&settings)?;
    }

    // Line rewrites (tag and `[unblocked::]` edits) are structural,
    // so their notes join the reconciled set for the quiet-period
    // guarded write.
    let mut structural_files = reconcile_touched;
    structural_files.extend(line_rewrite_files);
    // The scanned notes and the config are guarded already. An agent note the
    // scan did not have, usually a missing one, is one more input.
    let lanes = LaneFacts::with_notes(&request.bob_dir, |note| {
        let file = files.iter().find(|file| file.relative_path == note)?;
        Some(file.contents.clone())
    })
    .with_config(&captured_config.snapshot);
    let mut compose = compose_outputs(
        &files,
        &changes,
        ComposeContext {
            daily_path: &daily_path,
            daily_relative_path: daily_relative,
            previous_daily_path: previous_daily_path.as_deref(),
            today: anchor,
            daily_contents: &daily_contents,
            normalized_daily_contents: &normalized_daily,
            settings: &settings,
            layout: lanes.layout(),
            agents: &|note, line| lanes.answer(note, line),
        },
        &structural_files,
        &pre_reconcile,
    );
    push_new_inputs(&mut inputs, lanes.reads());
    if closed_sort_changed {
        if let Some(output) = compose.outputs.iter_mut().find(|output| {
            output.path == daily_path
                || canonical_daily_path.as_ref().is_some_and(|daily| {
                    output.path.canonicalize().ok().as_ref() == Some(daily)
                })
        }) {
            output.structural_regrouping = true;
        } else {
            compose.outputs.push(ComposedOutput {
                path: daily_path.clone(),
                contents: normalized_daily.clone(),
                structural_regrouping: true,
            });
        }
    }
    // Second rewrite pass after transitions (§13.5): consume live
    // links to the final Blocked set, then empty Pomodoros. Promotion
    // already seeded from those links via `direct_desired`.
    let (consumed_blocked_references, consumed_empty_pomodoros) =
        consume_blocked_links_after_compose(
            &mut compose,
            &files,
            &daily_path,
            canonical_daily_path.as_ref(),
            &daily_contents,
            &normalized_daily,
            daily_relative,
            &reference_resolver,
            &settings,
            &blocked_identities,
            &blocked_reason_map,
            &dependency_edges,
            &task_blocks,
            &project_task_identities,
        );
    let mut removed_empty_pomodoros = empty_pomodoro_plan.removed;
    removed_empty_pomodoros.extend(settle_removed_empty);
    removed_empty_pomodoros.extend(consumed_empty_pomodoros);
    // Snapshot-inputs: theme journals captured once, then folded from
    // those bytes. The catalog is built from captured daily-history /
    // root-area buffers plus the captured config and journal bytes, with
    // no cache and no filesystem read. Area/project notes are already in
    // `inputs`; journals join them here so the guarded write validates
    // the complete read set, including a journal directory appearing.
    let captured_journals =
        snapshot_inputs::capture_journals(&request.bob_dir)?;
    for snapshot in &captured_journals.snapshots {
        snapshot_inputs::push_snapshot_input(&mut inputs, snapshot.clone());
    }
    for warning in &captured_journals.warnings {
        // Journal warnings match the live reader's bounded phrasing.
        let _ = warning;
    }
    // Theme catalog from cached file-local facts. Planning projections
    // rewrite task lines and dependency metadata in memory, never pomodoro
    // entries or frontmatter, so cached theme/area inputs stay valid.
    let snapshot_catalog = super::facts::catalog_from_cached_facts(
        anchor,
        &captured_config.theme_sources,
        captured_journals.prefs.clone(),
        captured_journals.warnings.clone(),
        &files,
        &daily_contents,
        &cached_facts,
    );
    // Type-agreement pass: run the shared applier over today's open
    // entries after blocked-link consumption. Renaming never empties an
    // entry, so no later cleanup is needed.
    let (type_agreement, type_agreement_unrepaired) = apply_type_agreement(
        &mut compose,
        &files,
        &daily_path,
        canonical_daily_path.as_ref(),
        &daily_contents,
        &normalized_daily,
        daily_relative,
        &mut inputs,
        &settings,
        anchor,
        &request.bob_dir,
        &captured_config,
        snapshot_catalog.clone(),
        &relation_archives,
        home_resolver,
    );
    // Repair Gap Notes against the final composed ledger. Moves are
    // structural and share this plan's guarded snapshot, recovery,
    // dry-run, and quiet-period write path.
    let gap_notes = apply_gap_note_follow(
        &mut compose,
        &daily_path,
        canonical_daily_path.as_ref(),
        &daily_contents,
        &normalized_daily,
        anchor,
        planning_now,
    );
    if let Some(boundary) = gap_notes.next_boundary {
        next_boundary = Some(
            next_boundary.map_or(boundary, |current| current.min(boundary)),
        );
    }
    if let Some(error) = home_store.take_error() {
        return Err(error);
    }
    for snapshot in home_store.drain_extras() {
        snapshot_inputs::push_snapshot_input(&mut inputs, snapshot);
    }
    let journal_paths: Vec<PathBuf> = captured_journals
        .snapshots
        .iter()
        .map(|snapshot| snapshot.path.clone())
        .collect();
    let mut scan_paths =
        live_membership(&request.bob_dir).map_err(|error| {
            SyncError::io("scan reconcile membership", &request.bob_dir, error)
        })?;
    scan_paths.extend(journal_paths.iter().cloned());
    scan_paths.sort();
    scan_paths.dedup();
    Ok(PendingPlan {
        inputs,
        scan_paths,
        journal_paths,
        outputs: compose.outputs,
        result: SyncResult {
            ok: true,
            dry_run: request.dry_run,
            daily_file: daily_relative
                .map(display_path)
                .unwrap_or_else(|| daily_path.to_string_lossy().into_owned()),
            next_boundary,
            previous_daily_file: previous_daily_relative
                .as_deref()
                .map(display_path),
            open_pomodoros: pomodoro_model.open_pomodoros,
            references: pomodoro_model.raw_references.len(),
            previous_daily_references: previous_daily_references.len(),
            recent_activity_references,
            dependency_references: dependency_desired.len(),
            scanned_files: files.len(),
            marked_next,
            marked_in_progress,
            cleared,
            cleared_in_progress,
            marked_blocked,
            unblocked,
            struck_completed_references: structural_plan.struck,
            embedded_completed_references: Vec::new(),
            moved_completed_references: structural_plan.moved,
            marker_added_references: structural_plan.marker_added,
            marker_removed_references: structural_plan.marker_removed,
            removed_canceled_references: structural_plan.removed_canceled,
            consumed_blocked_references,
            removed_duplicate_lines,
            removed_empty_pomodoros,
            grouped_task_sections: compose.grouped_task_sections,
            grouping_warnings: compose.grouping_warnings,
            applied_files: Vec::new(),
            deferred_files: Vec::new(),
            recovery_directory: None,
            kept_next,
            kept_in_progress,
            unresolved_references: unresolved,
            dependency_projection_updates: reconcile.projection_updates,
            adopted_dependency_lines: reconcile.adopted,
            healed_dependency_links: reconcile.healed,
            canonicalized_dependency_lines: reconcile.canonicalized,
            dependency_warnings,
            blocks_line_updates: blocks.updates,
            minted_dependent_block_ids: blocks.mints,
            absorbed_plain_links: relations.absorbed_plain_links,
            linked_from_line_updates: relations.updates,
            minted_relation_source_block_ids: relations.mints,
            relation_warnings: relations.warnings,
            mention_edges: relations.mention_edges,
            prj_is_blocked_tags_added,
            prj_is_blocked_tags_stripped,
            unblocked_fields_written,
            unblocked_fields_pruned,
            plan_budget: None,
            settled: settled_events,
            sorted_pomodoros,
            coalesced_pomodoros,
            gap_notes_moved: gap_notes.moved,
            gap_bullets_added: gap_notes.bullets_added,
            gap_bullets_pruned: gap_notes.bullets_pruned,
            type_agreement,
            type_agreement_unrepaired,
            lock: LockTimings::default(),
        },
        daily_contents,
        daily_path,
        captured_config,
        snapshot_catalog,
        planning_now,
        anchor,
    })
}

struct GapNoteFollowResult {
    moved: Vec<GapNoteMoved>,
    next_boundary: Option<DateTime<Utc>>,
    bullets_added: Vec<GapBulletAdded>,
    bullets_pruned: Vec<GapBulletPruned>,
}

/// Follow Gap Notes against the selected daily ledger's composed
/// postimage, or its normalized contents when no write has been staged.
/// The original bytes and composed postimage let the follow engine apply
/// exact write-basis moves first and ledger-basis repairs to other covered
/// notes. Any move makes the daily output structural. Today's ledger then
/// runs the empty-bullet planner; a bullets-only change still writes.
fn apply_gap_note_follow(
    compose: &mut ComposeResult,
    daily_path: &Path,
    canonical_daily_path: Option<&PathBuf>,
    daily_contents: &str,
    normalized_daily: &str,
    daily_date: NaiveDate,
    planning_now: NaiveDateTime,
) -> GapNoteFollowResult {
    let mut daily_output_index = compose.outputs.iter().position(|output| {
        output.path == daily_path
            || canonical_daily_path.is_some_and(|daily| {
                output.path.canonicalize().ok().as_ref() == Some(daily)
            })
    });
    let daily_text = daily_output_index
        .map(|index| compose.outputs[index].contents.clone())
        .unwrap_or_else(|| normalized_daily.to_string());
    let next_boundary =
        future_open_timed_row_start(&daily_text, daily_date, planning_now);
    let policy = if daily_date == planning_now.date() {
        DaySpanPolicy::today(
            daily_date,
            i64::from(planning_now.hour()) * 60
                + i64::from(planning_now.minute()),
            None,
        )
    } else {
        DaySpanPolicy::past(daily_date)
    };
    let planned = follow::plan(
        Some(daily_contents),
        &daily_text,
        &policy,
        FollowScope::Repair,
    );
    daily_output_index = stage_daily_structural(
        compose,
        daily_output_index,
        daily_path,
        daily_contents,
        &daily_text,
        planned.updated.clone(),
    );
    let moved = planned
        .moves
        .into_iter()
        .map(|item| GapNoteMoved {
            from: format_colon(item.from),
            at: format_colon(item.to),
            text: item.text,
            line: item.line,
            start: format_colon(item.start),
            end: format_colon(item.end),
            minutes: item.minutes,
            open: item.open,
            basis: item.basis.as_str().to_string(),
        })
        .collect();
    let (bullets_added, bullets_pruned) = if daily_date == planning_now.date() {
        apply_today_empty_bullets(
            compose,
            daily_output_index,
            daily_path,
            daily_contents,
            normalized_daily,
            &policy,
        )
    } else {
        (Vec::new(), Vec::new())
    };
    GapNoteFollowResult {
        moved,
        next_boundary,
        bullets_added,
        bullets_pruned,
    }
}

fn stage_daily_structural(
    compose: &mut ComposeResult,
    daily_output_index: Option<usize>,
    daily_path: &Path,
    daily_contents: &str,
    current: &str,
    updated: String,
) -> Option<usize> {
    if updated == current {
        return daily_output_index;
    }
    if let Some(index) = daily_output_index {
        compose.outputs[index].contents = updated;
        compose.outputs[index].structural_regrouping = true;
        return Some(index);
    }
    if updated != daily_contents {
        compose.outputs.push(ComposedOutput {
            path: daily_path.to_path_buf(),
            contents: updated,
            structural_regrouping: true,
        });
        return Some(compose.outputs.len() - 1);
    }
    daily_output_index
}

fn apply_today_empty_bullets(
    compose: &mut ComposeResult,
    daily_output_index: Option<usize>,
    daily_path: &Path,
    daily_contents: &str,
    normalized_daily: &str,
    policy: &DaySpanPolicy,
) -> (Vec<GapBulletAdded>, Vec<GapBulletPruned>) {
    let Some(settings) = SyncSettings::load() else {
        return (Vec::new(), Vec::new());
    };
    let current = daily_output_index
        .map(|index| compose.outputs[index].contents.clone())
        .unwrap_or_else(|| normalized_daily.to_string());
    let day = compute(&adapt_contents(&current), policy);
    let planned = sync::plan(&current, &day, settings);
    if planned.is_noop() {
        return (Vec::new(), Vec::new());
    }
    stage_daily_structural(
        compose,
        daily_output_index,
        daily_path,
        daily_contents,
        &current,
        planned.updated,
    );
    let added = planned
        .added
        .into_iter()
        .map(|item| GapBulletAdded {
            at: format_colon(item.at),
            start: format_colon(item.start),
            end: format_colon(item.end),
            minutes: item.minutes,
        })
        .collect();
    let pruned = planned
        .pruned
        .into_iter()
        .map(|item| GapBulletPruned {
            at: format_colon(item.at),
            reason: item.reason.to_string(),
        })
        .collect();
    (added, pruned)
}

/// Earliest future start of a valid open timed row that today's follow
/// policy currently skips. Its start can change whether a Gap Note is
/// covered without any file edit, so reconcile publishes this tick edge.
/// The other time-dependent input is today's live open-gap tail: as now
/// advances, newly attached notes can only make a ledger move unsafe, which
/// the follow unit test proves does not require another boundary.
fn future_open_timed_row_start(
    contents: &str,
    daily_date: NaiveDate,
    planning_now: NaiveDateTime,
) -> Option<DateTime<Utc>> {
    if daily_date != planning_now.date() {
        return None;
    }
    let now_minutes =
        i64::from(planning_now.hour()) * 60 + i64::from(planning_now.minute());
    crate::native::day_span::adapter::adapt_contents(contents)
        .into_iter()
        .filter(|row| {
            row.open
                && !row.canceled
                && !row.malformed
                && row.start > now_minutes
                && row.start < 24 * 60
        })
        .filter_map(|row| {
            let boundary = daily_date
                .and_hms_opt(0, 0, 0)?
                .checked_add_signed(chrono::Duration::minutes(row.start))?;
            bob_env::local_datetime_to_utc(boundary)
        })
        .min()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TaskDependencyState {
    pub(crate) open_dependency_ids: Vec<String>,
    pub(crate) unresolved_dependency_ids: Vec<String>,
}

pub(crate) fn task_dependency_states(
    files: &[FileScan],
    archive_closed_ids: &BTreeSet<String>,
) -> BTreeMap<(usize, usize), TaskDependencyState> {
    let mut identities = BTreeMap::<String, bool>::new();
    for file in files {
        for task in &file.tasks {
            let Some(task_id) = &task.task_id else {
                continue;
            };
            let is_open = identities.entry(task_id.clone()).or_default();
            *is_open |= task.status_recognized && task.status_type.is_open();
        }
    }

    let mut states = BTreeMap::new();
    for (file_index, file) in files.iter().enumerate() {
        for (task_index, task) in file.tasks.iter().enumerate() {
            let mut state = TaskDependencyState::default();
            for dependency in &task.depends_on {
                if archive_closed_ids.contains(dependency) {
                    // Archive prerequisites are closed history: kept,
                    // never warned about, never blocking.
                    continue;
                }
                match identities.get(dependency) {
                    Some(true) => {
                        state.open_dependency_ids.push(dependency.clone())
                    }
                    None => {
                        state.unresolved_dependency_ids.push(dependency.clone())
                    }
                    Some(false) => {}
                }
            }
            state.open_dependency_ids.sort();
            state.open_dependency_ids.dedup();
            state.unresolved_dependency_ids.sort();
            state.unresolved_dependency_ids.dedup();
            states.insert((file_index, task_index), state);
        }
    }
    states
}

/// One full line rewrite for an open task: the status swap plus the
/// derived `#prj_is_blocked` tag edit and the `[unblocked::]` write or
/// prune (`docs/task-dependencies.md` §13.3, §13.7, UB vectors).
/// Returns `None` when the line is already right. Closed lines never
/// reach here; fenced lines keep their tag state untouched.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_task_line_rewrite(
    file: &FileScan,
    task: &TaskLine,
    raw_line: &str,
    replacement: Option<char>,
    context: &ProjectContext,
    project_reasons: &ProjectBlockReasons,
    inherited_reasons: &[(PathBuf, ProjectBlockReasons)],
    transition: Transition,
    anchor: NaiveDate,
    is_daily_note: bool,
    direct_desired: &BTreeSet<(PathBuf, String)>,
    is_snoozed_today: bool,
    tags_added: &mut Vec<ProjectBlockedTagChange>,
    tags_stripped: &mut Vec<ProjectBlockedTagChange>,
    fields_written: &mut Vec<UnblockedFieldChange>,
    fields_pruned: &mut Vec<UnblockedFieldChange>,
) -> Option<String> {
    let mut line = raw_line.to_string();
    if let Some(to) = replacement {
        line = swap_status_byte(&line, task.status, to);
    }
    // Residents carry the tag when their project has any own or inherited
    // reason. A project's `^prj` carries it only for inherited reasons.
    if !context.is_fenced(task.line_index) {
        let want_tag = if context.is_project_task(task) {
            !inherited_reasons.is_empty()
        } else {
            context.is_resident(task)
                && (!project_reasons.is_empty()
                    || !inherited_reasons.is_empty())
        };
        let tagged = normalize_prj_is_blocked_tag(&line, want_tag);
        if tagged != line {
            let change = ProjectBlockedTagChange {
                path: display_path(&file.relative_path),
                line_number: task.line_index + 1,
                block_id: task.block_id.clone().unwrap_or_default(),
            };
            if want_tag {
                // Count only real additions: moving a misplaced
                // existing tag is a rewrite, not an add.
                if !has_prj_is_blocked_tag(raw_line) {
                    tags_added.push(change);
                }
            } else {
                tags_stripped.push(change);
            }
            line = tagged;
        }
    }
    let mut wrote_unblocked = false;
    if matches!(transition, Transition::Unblock(RankedStatus::Ready)) {
        let is_today = task.block_id.as_ref().is_some_and(|block_id| {
            direct_desired
                .contains(&(file.relative_path.clone(), block_id.clone()))
        });
        let scope = UnblockScope {
            recurring: is_recurring_task_line(&line),
            hidden: has_hide_tag(&line),
            is_daily_note,
            is_today,
            is_snoozed_today,
        };
        if let Some(marked) = mark_unblocked(
            &line,
            anchor,
            RankedStatus::Ready.checkbox(),
            &scope,
        ) {
            fields_written.push(UnblockedFieldChange {
                path: display_path(&file.relative_path),
                line_number: task.line_index + 1,
                block_id: task.block_id.clone().unwrap_or_default(),
                date: anchor.to_string(),
            });
            line = marked;
            wrote_unblocked = true;
        }
    }
    if !wrote_unblocked && let Some(pruned) = prune_unblocked(&line, anchor) {
        fields_pruned.push(UnblockedFieldChange {
            path: display_path(&file.relative_path),
            line_number: task.line_index + 1,
            block_id: task.block_id.clone().unwrap_or_default(),
            date: unblocked_field_date(&line)
                .unwrap_or_else(|| anchor.to_string()),
        });
        line = pruned;
    }
    // Lane raises clear the keep streak so a Ready count cannot leak
    // into Next or WIP and open a false decay card. Unblock(Ready)
    // preserves it (`unblock_keeps`).
    if matches!(
        transition,
        Transition::MarkNext
            | Transition::MarkInProgress
            | Transition::Unblock(RankedStatus::Next)
            | Transition::Unblock(RankedStatus::InProgress)
    ) {
        line = clear_keeps(&line);
    }
    (line != raw_line).then_some(line)
}

/// Swap the checkbox byte on a parsed task line. The checkbox is the
/// first `[<status>]` group on the line, so a first-occurrence swap
/// hits it and never body text.
fn swap_status_byte(line: &str, from: char, to: char) -> String {
    if from == to {
        return line.to_string();
    }
    let mut output = line.to_string();
    let needle = format!("[{from}]");
    if let Some(start) = output.find(&needle) {
        output.replace_range(
            start + 1..start + 1 + from.len_utf8(),
            &to.to_string(),
        );
    }
    output
}

/// The date carried by the first `[unblocked:: …]` field on the line.
fn unblocked_field_date(line: &str) -> Option<String> {
    let start = line.find("[unblocked::")? + "[unblocked::".len();
    let end = line[start..].find(']')?;
    Some(line[start..start + end].trim().to_string())
}

pub(super) fn task_transition(
    task: &TaskLine,
    desired: Option<RankedStatus>,
    recovery_desired: Option<RankedStatus>,
    directly_recent: bool,
    has_derived_block: bool,
    is_daily_note: bool,
) -> Transition {
    if task.status_type.is_terminal()
        || !task.status_type.is_open()
        || !task.status_recognized
    {
        return Transition::Unchanged;
    }
    if has_derived_block {
        return if task.status == '?' {
            Transition::Unchanged
        } else {
            Transition::MarkBlocked
        };
    }
    if task.status == '?' {
        return Transition::Unblock(
            recovery_desired.unwrap_or(RankedStatus::Ready),
        );
    }
    // Sticky lanes: an unlinked Next outside daily notes stays Next without
    // counting as kept_next. Inside daily notes the old policy holds: a
    // directly recent Next is kept, otherwise it clears.
    if task.status == '*' && desired.is_none() {
        if !is_daily_note {
            return Transition::Unchanged;
        }
        if directly_recent {
            return Transition::KeptNext;
        }
    }
    transition(task.status, desired)
}

pub(super) fn transition(
    status: char,
    desired: Option<RankedStatus>,
) -> Transition {
    let Some(desired) = desired else {
        return if status == '*' {
            Transition::Clear
        } else {
            Transition::Unchanged
        };
    };
    let Some(current) = RankedStatus::from_checkbox(status) else {
        return Transition::Unchanged;
    };
    if current < desired {
        return match desired {
            RankedStatus::Next => Transition::MarkNext,
            RankedStatus::InProgress => Transition::MarkInProgress,
            RankedStatus::Ready => Transition::Unchanged,
        };
    }
    match current {
        RankedStatus::Next => Transition::KeptNext,
        RankedStatus::InProgress => Transition::KeptInProgress,
        RankedStatus::Ready => Transition::Unchanged,
    }
}

/// Clean text of every resolved reference's task, for the bullets that keep
/// authored notes after losing their link.
fn task_display_texts(
    files: &[FileScan],
    resolved: &BTreeMap<RawReference, ResolvedReference>,
    settings: &TasksSettings,
) -> BTreeMap<(PathBuf, String), String> {
    let mut display_texts = BTreeMap::new();
    for (reference, resolved) in resolved {
        let Some(file) = files
            .iter()
            .find(|file| file.relative_path == resolved.path)
        else {
            continue;
        };
        let Some(task) = file.tasks.iter().find(|task| {
            task.block_id.as_deref() == Some(reference.block_id.as_str())
        }) else {
            continue;
        };
        let task_lines = logical_lines(&file.contents);
        let Some(task_line) = task_lines.get(task.line_index).copied() else {
            continue;
        };
        display_texts
            .entry((resolved.path.clone(), reference.block_id.clone()))
            .or_insert_with(|| {
                kept_notes_display_text(
                    task_line,
                    &settings.global_filter,
                    Some(&reference.block_id),
                )
            });
    }
    display_texts
}

fn consume_blocked_links_after_compose(
    compose: &mut ComposeResult,
    files: &[FileScan],
    daily_path: &Path,
    canonical_daily_path: Option<&PathBuf>,
    daily_contents: &str,
    normalized_daily: &str,
    daily_relative: Option<&Path>,
    reference_resolver: &TaskReferenceResolver<'_>,
    settings: &TasksSettings,
    blocked: &BTreeSet<(PathBuf, String)>,
    blocked_reasons: &BTreeMap<(PathBuf, String), Vec<BlockReason>>,
    edges: &BTreeMap<(PathBuf, String), BTreeSet<(PathBuf, String)>>,
    task_blocks: &BTreeMap<(PathBuf, String), Vec<char>>,
    project_tasks: &BTreeSet<(PathBuf, String)>,
) -> (Vec<ConsumedBlockedReference>, Vec<RemovedEmptyPomodoro>) {
    if blocked.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let daily_output_index = compose.outputs.iter().position(|output| {
        output.path == daily_path
            || canonical_daily_path.is_some_and(|daily| {
                output.path.canonicalize().ok().as_ref() == Some(daily)
            })
    });
    let daily_text = daily_output_index
        .map(|index| compose.outputs[index].contents.clone())
        .or_else(|| {
            files.iter().find_map(|file| {
                (file.path == daily_path
                    || canonical_daily_path.is_some_and(|daily| {
                        file.path.canonicalize().ok().as_ref() == Some(daily)
                    }))
                .then(|| file.contents.clone())
            })
        })
        .unwrap_or_else(|| normalized_daily.to_string());
    let consume_lines = logical_lines(&daily_text);
    let mut consume_resolved = BTreeMap::new();
    let mut consume_unresolved = Vec::new();
    if let Some(section) =
        native_pomodoro::pomodoros_section_range(&consume_lines)
    {
        let consume_model = scan_pomodoros(&consume_lines, section);
        for reference in &consume_model.all_references {
            if let Some(resolved) = resolve_task_reference(
                reference,
                daily_relative,
                reference_resolver,
                ReferenceContext::CurrentDaily,
                settings,
                &mut consume_unresolved,
            ) {
                consume_resolved.insert(reference.clone(), resolved);
            }
        }
    }
    let display_texts = task_display_texts(files, &consume_resolved, settings);
    let consumption = apply_blocked_consumption_with_options(
        &daily_text,
        &consume_resolved,
        blocked,
        &BlockedConsumptionOptions {
            keep_notes: true,
            only_emptied: true,
            display_texts,
        },
    );
    if consumption.contents != daily_text {
        if let Some(index) = daily_output_index {
            compose.outputs[index].contents = consumption.contents;
        } else if consumption.contents != daily_contents {
            compose.outputs.push(ComposedOutput {
                path: daily_path.to_path_buf(),
                contents: consumption.contents,
                structural_regrouping: false,
            });
        }
    }
    let daily_display = daily_relative
        .map(display_path)
        .unwrap_or_else(|| daily_path.to_string_lossy().into_owned());
    let consumed = enrich_consumed_blocked(
        &daily_display,
        consumption.consumed,
        blocked_reasons,
        edges,
        task_blocks,
        project_tasks,
    );
    (consumed, consumption.removed_empty)
}

/// Type-agreement pass over today's daily output.
///
/// Runs after blocked-link consumption (which deletes entries it empties,
/// so an earlier pass would grow names for links about to vanish) and
/// before the guarded write. Only today's daily note, only open entries.
/// Name-tail edits are structural: they obey the quiet period through
/// `structural_regrouping` and extend the guarded read-set to the type
/// configuration. Area and project notes are already in `inputs` because
/// every scanned vault file is snapshotted.
#[allow(clippy::too_many_arguments)]
fn apply_type_agreement(
    compose: &mut ComposeResult,
    files: &[FileScan],
    daily_path: &Path,
    canonical_daily_path: Option<&PathBuf>,
    daily_contents: &str,
    normalized_daily: &str,
    daily_relative: Option<&Path>,
    inputs: &mut Vec<InputSnapshot>,
    settings: &TasksSettings,
    anchor: NaiveDate,
    vault: &Path,
    captured: &snapshot_inputs::CapturedConfig,
    snapshot_catalog: crate::native::pomodoro_themes::Catalog,
    relation_archives: &[FileScan],
    resolver: HomeResolver<snapshot_inputs::CapturingHomeSource>,
) -> (Vec<TypeAgreementRename>, Vec<TypeAgreementUnrepaired>) {
    let daily_output_index = compose.outputs.iter().position(|output| {
        output.path == daily_path
            || canonical_daily_path.is_some_and(|daily| {
                output.path.canonicalize().ok().as_ref() == Some(daily)
            })
    });
    let daily_text = daily_output_index
        .map(|index| compose.outputs[index].contents.clone())
        .or_else(|| {
            files.iter().find_map(|file| {
                (file.path == daily_path
                    || canonical_daily_path.is_some_and(|daily| {
                        file.path.canonicalize().ok().as_ref() == Some(daily)
                    }))
                .then(|| file.contents.clone())
            })
        })
        .unwrap_or_else(|| normalized_daily.to_string());
    let daily_rel: PathBuf =
        daily_relative.map(Path::to_path_buf).unwrap_or_else(|| {
            daily_path
                .strip_prefix(vault)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| {
                    PathBuf::from(daily_path.to_string_lossy().into_owned())
                })
        });
    // Snapshot-inputs: theme sources, catalog, and plan config all come
    // from captured bytes. No filesystem or cache read happens here, so
    // one captured version is shared by every planning consumer.
    let sources = captured.theme_sources.clone();
    let catalog = snapshot_catalog;
    let plan_config = captured.plan.clone();
    let _ = anchor;
    // Staged post-images: this run's rewrites typed from the new line.
    // Each entry's own children are inspected; the deduplicated
    // `today_tasks` list is never used.
    let mut staged: BTreeMap<(PathBuf, String), String> = BTreeMap::new();
    for file in files {
        let contents = compose
            .outputs
            .iter()
            .find(|output| {
                output.path == file.path
                    || canonical_daily_path.is_some_and(|daily| {
                        output.path.canonicalize().ok().as_ref() == Some(daily)
                            && file.path == *daily_path
                    })
            })
            .map(|output| output.contents.clone())
            .unwrap_or_else(|| file.contents.clone());
        let lines = logical_lines(&contents);
        for task in parse_tasks(&contents, settings) {
            let Some(block_id) = task.block_id.clone() else {
                continue;
            };
            if let Some(line) = lines.get(task.line_index).copied() {
                staged.insert(
                    (file.relative_path.clone(), block_id),
                    line.to_string(),
                );
            }
        }
    }
    // The daily output itself may not be in `files` under the same path
    // (external daily); ensure its staged lines are present.
    {
        let lines = logical_lines(&daily_text);
        let daily_tasks = parse_tasks(&daily_text, settings);
        for task in daily_tasks {
            if let Some(block_id) = task.block_id.clone()
                && let Some(line) = lines.get(task.line_index).copied()
            {
                staged
                    .entry((daily_rel.clone(), block_id))
                    .or_insert_with(|| line.to_string());
            }
        }
    }
    // Snapshot-inputs: archives never written still contribute their
    // captured lines to type lookup, so no disk fallback is needed.
    for archive in relation_archives {
        let lines = logical_lines(&archive.contents);
        for task in parse_tasks(&archive.contents, settings) {
            let Some(block_id) = task.block_id.clone() else {
                continue;
            };
            if let Some(line) = lines.get(task.line_index).copied() {
                staged
                    .entry((archive.relative_path.clone(), block_id))
                    .or_insert_with(|| line.to_string());
            }
        }
    }
    let mut lookup = StagedAgreementLookup {
        daily_rel: daily_rel.clone(),
        daily_text: daily_text.clone(),
        staged,
        catalog,
        plan_config,
        resolver,
        settings: settings.clone(),
    };
    let outcome =
        crate::native::pomodoro_themes::agree_apply::agree_ledger_entries(
            &daily_text,
            &daily_rel,
            &crate::native::pomodoro_themes::agree_apply::EntrySelector::AllOpen,
            &mut lookup,
            &sources,
        );
    // Snapshot-inputs: the type configuration is already in the
    // guarded read-set from the initial capture (Config kind), so a run
    // changing it between planning and writing defers instead of
    // writing stale names. No second capture happens here.
    let _ = inputs;
    let mut renames = Vec::new();
    for entry in &outcome.entries {
        renames.push(TypeAgreementRename {
            line: entry.line,
            before: entry.before.clone(),
            after: entry.after.clone(),
            added: entry.added.clone(),
            removed: entry.removed.clone(),
            reason: agreement_reason(&entry.added, &entry.removed),
        });
    }
    let mut unrepaired = Vec::new();
    for item in &outcome.unrepaired {
        unrepaired.push(TypeAgreementUnrepaired {
            line: item.line,
            entry: item.entry.clone(),
            link: None,
            code: item.code.clone(),
            message: item.message.clone(),
        });
    }
    if outcome.changed {
        if let Some(index) = daily_output_index {
            compose.outputs[index].contents = outcome.contents;
            compose.outputs[index].structural_regrouping = true;
        } else if outcome.contents != daily_contents {
            compose.outputs.push(ComposedOutput {
                path: daily_path.to_path_buf(),
                contents: outcome.contents,
                structural_regrouping: true,
            });
        }
    }
    (renames, unrepaired)
}

fn agreement_reason(added: &[String], removed: &[String]) -> String {
    if !removed.is_empty() {
        let names: Vec<String> =
            removed.iter().map(|key| key.to_uppercase()).collect();
        format!("{} has no link", names.join(" + "))
    } else if !added.is_empty() {
        let names: Vec<String> =
            added.iter().map(|key| key.to_uppercase()).collect();
        format!("missing {}", names.join(" + "))
    } else {
        "agrees".to_string()
    }
}

/// Task-type lookup over staged post-images with one shared resolver.
/// Snapshot-inputs: the resolver reads captured buffers only, and the
/// lookup never touches the filesystem. Unrecorded disk fallbacks are
/// removed; missing inputs follow the existing unresolved contract.
struct StagedAgreementLookup {
    daily_rel: PathBuf,
    daily_text: String,
    staged: BTreeMap<(PathBuf, String), String>,
    catalog: crate::native::pomodoro_themes::Catalog,
    plan_config: crate::native::config::PlanConfig,
    resolver: HomeResolver<snapshot_inputs::CapturingHomeSource>,
    settings: crate::native::note_tasks::NoteTaskSettings,
}

impl crate::native::pomodoro_themes::agree_apply::TaskTypeLookup
    for StagedAgreementLookup
{
    fn resolve(
        &mut self,
        target: &str,
        block_id: &str,
    ) -> crate::native::pomodoro_themes::agree_apply::TaskResolution {
        use crate::native::pomodoro_themes::agree_apply::TaskResolution;
        use crate::native::vault_links::LinkResolution;
        let residence: PathBuf = if target.is_empty() {
            self.daily_rel.clone()
        } else {
            match self.resolver.resolve_target(&self.daily_rel, target) {
                LinkResolution::Found(path) => path,
                LinkResolution::Ambiguous => {
                    return TaskResolution::Ambiguous;
                }
                LinkResolution::Missing => {
                    return TaskResolution::Unresolved;
                }
            }
        };
        // Snapshot-inputs: staged post-images first, then the daily
        // buffer. Archives contribute their captured lines via `staged`.
        // No filesystem fallback: unrecorded reads would bypass the
        // guarded read-set, so missing inputs stay unresolved.
        let line_text: Option<String> = self
            .staged
            .get(&(residence.clone(), block_id.to_string()))
            .cloned()
            .or_else(|| {
                if residence == self.daily_rel {
                    let scan = crate::native::note_tasks::scan(
                        &self.daily_text,
                        &self.settings,
                    );
                    match scan.by_block_id(block_id) {
                        crate::native::note_tasks::BlockIdLookup::Found(
                            task,
                        ) => self
                            .daily_text
                            .lines()
                            .nth(task.line_index)
                            .map(str::to_string),
                        _ => None,
                    }
                } else {
                    None
                }
            });
        let Some(line) = line_text else {
            // Distinguish duplicate (ambiguous) from missing would need
            // a second scan; report unresolved so drops are blocked.
            return TaskResolution::Unresolved;
        };
        let is_open = !is_closed_task_line(&line);
        let result =
            crate::native::pomodoro_themes::suggest::suggest_for_task_as_if_open(
                &mut self.resolver,
                &self.catalog,
                &self.plan_config,
                &residence,
                &line,
            );
        let has_repair = result
            .suggestion
            .as_ref()
            .is_some_and(|suggestion| suggestion.repair.is_some());
        match result.suggestion {
            None => TaskResolution::Untyped { is_open },
            Some(suggestion) => TaskResolution::Typed {
                question: crate::native::questions::is_question_of_type(
                    &self.plan_config,
                    &residence,
                    &line,
                    Some(&suggestion.theme.key),
                ),
                key: suggestion.theme.key,
                name: suggestion.theme.name,
                is_open,
                has_repair,
            },
        }
    }
}

fn is_closed_task_line(line: &str) -> bool {
    use crate::native::ref_tasks::{strip_blockquote_prefix, task_mark};
    let stripped = strip_blockquote_prefix(line);
    matches!(task_mark(stripped), Some('x' | 'X' | '-'))
}

fn enrich_consumed_blocked(
    daily_path: &str,
    consumed: Vec<RemovedBlockedReference>,
    blocked_reasons: &BTreeMap<(PathBuf, String), Vec<BlockReason>>,
    edges: &BTreeMap<(PathBuf, String), BTreeSet<(PathBuf, String)>>,
    task_blocks: &BTreeMap<(PathBuf, String), Vec<char>>,
    project_tasks: &BTreeSet<(PathBuf, String)>,
) -> Vec<ConsumedBlockedReference> {
    consumed
        .into_iter()
        .map(|item| {
            let identity = (item.task_path.clone(), item.block_id.clone());
            let reasons = blocked_reasons
                .get(&identity)
                .map(|reasons| {
                    reasons
                        .iter()
                        .map(|reason| reason.kind().to_string())
                        .collect()
                })
                .unwrap_or_default();
            let seed = BTreeSet::from([identity.clone()]);
            let promoted =
                desired_statuses(&seed, edges, task_blocks, project_tasks)
                    .into_keys()
                    .filter(|promoted| promoted != &identity)
                    .map(|(path, block_id)| DuplicateTaskIdentity {
                        path: display_path(&path),
                        block_id,
                    })
                    .collect();
            ConsumedBlockedReference {
                path: daily_path.to_string(),
                line: item.line_number,
                pomodoro: item.pomodoro,
                task: DuplicateTaskIdentity {
                    path: display_path(&item.task_path),
                    block_id: item.block_id,
                },
                reasons,
                promoted,
            }
        })
        .collect()
}
