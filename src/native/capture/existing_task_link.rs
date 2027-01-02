//! Crate-visible existing-task Pomodoro link for `bob ref today`.
//!
//! Plans one `(route, block_id)` link through the same planner, link
//! guard, dependency drop, and atomic commit as
//! `bob capture '^route:block-id[#name]'`.
use super::*;
use crate::native::capture_pomodoros_agenda;
use crate::native::capture_task_toggle::PomodoroLinkTarget;
use crate::native::style::Styler;
use crate::native::task_settle::SettleContext;
use chrono::NaiveDate;
use serde::Serialize;
use std::path::Path;

/// One open Pomodoro row in the `ref today` envelope. `homes` is the
/// derived R9 object for unnamed rows (forecast: open rows never carry
/// minutes); named rows do no resolution and omit it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TodayPomodoroRow {
    #[serde(rename = "ref")]
    pub pomodoro_ref: String,
    pub line: usize,
    pub name: Option<String>,
    pub slug: String,
    pub time_range: Option<String>,
    pub placeholder: bool,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub running: bool,
    pub default: bool,
    pub linked: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub suggested: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion_label: Option<String>,
    pub task_link_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub homes: Option<crate::native::pomodoro_homes::Homes>,
}

/// Result of planning (and optionally committing) one existing-task link.
#[derive(Debug, Clone)]
pub(crate) struct ExistingTaskLinkOutcome {
    pub capture: serde_json::Value,
    pub changed: bool,
    pub kind: String,
    pub human_details: String,
}

/// Plan one existing-task Pomodoro link and, unless `dry_run`, commit it.
pub(crate) fn link_existing_task(
    bob_dir: &Path,
    route: &str,
    block_id: &str,
    ledger_target: PomodoroLinkTarget<'_>,
    dry_run: bool,
    styler: &Styler,
) -> Result<ExistingTaskLinkOutcome, CaptureError> {
    let now = bob_env::current_datetime();
    let today = now.date();
    let relative = relative_target(Some(route));
    let target = bob_dir.join(&relative);
    let mut planner = CaptureBatchPlanner::default();
    if !dry_run {
        planner.id_reservations =
            crate::native::collect_done::BlockIdReservations::for_vault(
                bob_dir,
            );
    }
    let mut warnings = Vec::new();
    let mut dependency_ctx = DependencyContext::with_now(bob_dir, today, now);
    let mut task_theme_context =
        CaptureTaskThemeContext::new(bob_dir, today, now, None);
    planner.begin_item(None);
    let mut planned = plan_existing_task_pomodoro_link_item(
        &mut planner,
        bob_dir,
        dry_run,
        &target,
        route,
        block_id,
        ledger_target,
        None,
        now,
        today,
        &mut warnings,
        &mut dependency_ctx,
        Some(&mut task_theme_context),
        false,
    )?;
    // Settle every Markdown note exactly like capture so `bob ref today`
    // leaves byte-identical notes (status groups, badge row,
    // future-schedule `[?]`). Dry-run reports the settled outcome.
    {
        let changed_notes = planner.changed_notes();
        let staged = changed_notes.iter();
        let context = SettleContext::with_staged_files(
            bob_dir,
            staged.map(|(path, text)| (path.as_path(), text.as_str())),
        );
        for (target_path, contents) in changed_notes {
            let relative =
                target_path.strip_prefix(bob_dir).unwrap_or(&target_path);
            let settled = context.settle_written_note(relative, &contents);
            if !settled.changed {
                continue;
            }
            if Path::new(&planned.result.target) == target_path
                && let Some(parent_line) = planned.result.parent_line.as_mut()
                && let Some(mapped) =
                    settled.line_map.get(&parent_line.saturating_sub(1))
            {
                *parent_line = mapped + 1;
            }
            planner.stage(&target_path, settled.contents)?;
        }
        planner.guard_settle(&context);
    }
    let human_details =
        format_human_pomodoro_link_details(&planned.result, styler);
    let kind = planned.result.kind.to_string();
    let capture =
        serde_json::to_value(&planned.result).expect("capture item serializes");
    let read_guards = std::mem::take(&mut planner.read_guards);
    let text_files = planner.into_staged_files()?;
    let changed = !text_files.is_empty();
    if !dry_run && changed {
        let mut batch = PlannedCaptureBatch {
            held_instead: None,
            clip_sha256: None,
            items: vec![planned],
            text_files,
            read_guards,
            questions: Default::default(),
            global_destination: None,
            offer_closes: Vec::new(),
            warnings,
            plan_budget: None,
            pomodoro_blocks: Vec::new(),
            task_blocks: Vec::new(),
            section_blocks: Vec::new(),
            move_choice: super::move_choice::MoveChoiceReport::empty(),
            inbox_route: InboxRouteReport::empty(),
            routed_landings: Vec::new(),
            template: None,
            template_rows: Vec::new(),
            type_agreement: Vec::new(),
            staged_jobs: Vec::new(),
            #[cfg(test)]
            catalog_walks: 0,
            #[cfg(test)]
            snapshot_read_counts: BTreeMap::new(),
            #[cfg(test)]
            graph_builds: 0,
            #[cfg(test)]
            graph_scan_counts: BTreeMap::new(),
            #[cfg(test)]
            todo_reads: Vec::new(),
            #[cfg(test)]
            mark_stats: Default::default(),
            #[cfg(test)]
            note_opens: Vec::new(),
            #[cfg(test)]
            record_folders: Vec::new(),
            #[cfg(test)]
            record_files_opened: 0,
            album_files: Vec::new(),
            walk_files: Vec::new(),
            req_owners: Vec::new(),
            req_write_plan: Default::default(),
            req_jump: None,
            req_aware: false,
            req_outcomes: Vec::new(),
            close_after: None,
            mail_close: None,
            task_lineage: TaskLineage::default(),
            agent_needs: Default::default(),
            agent_links: Default::default(),
            agent: None,
        };
        commit_capture_batch(&mut batch, bob_dir)?;
    }
    Ok(ExistingTaskLinkOutcome {
        capture,
        changed,
        kind,
        human_details,
    })
}

/// Open top-level Pomodoro rows in document order, with `running` /
/// `default` / `linked` flags from the same rules as the write path.
/// Unnamed rows also carry their derived forecast `homes`; named rows
/// do no resolution. `daily_path` is the vault-relative day file.
pub(crate) fn list_today_link_pomodoros(
    bob_dir: &Path,
    daily_path: &Path,
    day_contents: &str,
    block_link: &str,
    today: NaiveDate,
) -> Vec<TodayPomodoroRow> {
    let mut resolver = crate::native::pomodoro_homes::HomeResolver::new(
        crate::native::pomodoro_homes::DiskHomeSource::new(bob_dir),
    );
    let scan = capture_pomodoros::scan(day_contents);
    if !scan.has_section {
        return Vec::new();
    }
    let lines = line_spans(day_contents);
    let line_texts = lines.iter().map(|line| line.text).collect::<Vec<_>>();
    let Some(section) = pomodoro::pomodoros_section_range(&line_texts) else {
        return Vec::new();
    };
    let movable = capture_task_toggle::find_movable_task_links(
        &lines, &scan, section, block_link,
    );
    let queue_line = match movable.as_slice() {
        [source] => Some(source.owner.line),
        _ => None,
    };
    let default_line = capture_task_toggle::default_pomodoro_link_destination(
        &scan, queue_line,
    )
    .map(|entry| entry.line);
    let open_links = capture_task_toggle::list_open_entry_links(day_contents);
    scan.entries
        .iter()
        .filter(|entry| entry.state == capture_pomodoros::PomodoroState::Open)
        .map(|entry| {
            let (starts_at, ends_at) =
                capture_pomodoros_agenda::agenda_datetimes(
                    today,
                    entry.time_range.as_deref(),
                );
            let task_link_count = open_links
                .iter()
                .find(|open| open.line == entry.line)
                .map(|open| open.links.len())
                .unwrap_or(0);
            let named =
                entry.name.as_deref().is_some_and(|name| !name.is_empty());
            let homes = (!named).then(|| {
                crate::native::pomodoro_homes::attribute_ledger_entry(
                    day_contents,
                    entry.line,
                    None,
                    false,
                    None,
                    daily_path,
                    &mut resolver,
                )
                .homes
            });
            TodayPomodoroRow {
                pomodoro_ref: entry.pomodoro_ref.to_string(),
                line: entry.line,
                name: entry.name.clone(),
                slug: entry.slug.clone(),
                time_range: entry.time_range.clone(),
                placeholder: entry.placeholder,
                starts_at,
                ends_at,
                running: entry.is_current,
                default: default_line == Some(entry.line),
                linked: queue_line == Some(entry.line),
                suggested: false,
                suggestion_label: None,
                task_link_count,
                homes,
            }
        })
        .collect()
}

fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) fn today_error_code(error: &CaptureError) -> &'static str {
    match error.typed {
        Some(CaptureFailureKind::NoDailyNote) => "no_daily_note",
        Some(CaptureFailureKind::NoPomodorosSection) => "no_pomodoros_section",
        Some(CaptureFailureKind::NoOpenPomodoro) => "no_open_pomodoro",
        Some(CaptureFailureKind::MultipleRunning) => "multiple_running",
        Some(CaptureFailureKind::InvalidPomodoroName) => {
            "invalid_pomodoro_name"
        }
        Some(CaptureFailureKind::StalePomodoro) => "stale_pomodoro",
        Some(CaptureFailureKind::PomodoroClosed) => "pomodoro_closed",
        Some(CaptureFailureKind::LedgerInvariant) => "ledger_invariant",
        Some(CaptureFailureKind::NoteChanged) => "note_changed",
        None => "io",
    }
}
