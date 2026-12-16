//! `bob gaps check`, `bob gaps list`, `bob gaps note`, `bob gaps offer`,
//! and `bob gaps sync`.

use std::{
    ffi::OsString,
    fs, iter,
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;
use serde_json::Value;

use super::{
    insight::GapNoteInsight,
    join::{AttachedNote, Join},
    offer::{self, GapNoteOffer},
    parse::parse_all_sections,
    sync::{self, SyncPlan, SyncSettings},
    GapNotesInputs,
};
use crate::native::{
    collect_done, config, day_span,
    day_span::compute::{DaySpan, DaySpanPolicy, LiveView, Segment},
    env as bob_env,
    intentions::subject::NoteSubject,
    stats::{self, request::MetricSelection},
    style::{self, Styler},
};

const LIST_NAME: &str = "bob gaps list";
const CHECK_NAME: &str = "bob gaps check";
const NOTE_NAME: &str = "bob gaps note";
const OFFER_NAME: &str = "bob gaps offer";
const SYNC_NAME: &str = "bob gaps sync";
const SCHEMA_VERSION: u32 = 1;

const LIST_AFTER_HELP: &str = "\
Examples:\n  \\
  bob gaps\n  \\
  bob gaps list -D yesterday\n  \\
  bob gaps list -u -f json\n  \\
  bob gaps list -r 30d\n\n\
See docs/gap-notes.md for the pin and read-time join contract.";

const CHECK_AFTER_HELP: &str = "\
Examples:\n  \\
  bob gaps check\n  \\
  bob gaps check -D yesterday -f json\n  \\
  bob gaps check -r 30d\n\n\
This command reads daily notes and never writes. See docs/gap-notes.md.";

const NOTE_AFTER_HELP: &str = "\
Examples:\n  \\
  bob gaps note -- lunch and school pickup\n  \\
  bob gaps note -a 1415 -- bob rabbit hole\n  \\
  bob gaps note -D yesterday -a 1210 -- lunch\n  \\
  bob gaps note -a 1155 -m 1210\n  \\
  bob gaps note -a 1415 -c\n  \\
  bob gaps note -a 1415 -d -- lunch\n\n\
Gap notes explain a gap; they never record or change time.";

const OFFER_AFTER_HELP: &str = "\
Examples:\n  \\
  bob gaps offer -l 12\n  \\
  bob gaps offer -l 12 -f json\n\n\
Client protocol for Obsidian. It never writes. See docs/gap-notes.md.";

const SYNC_AFTER_HELP: &str = "\
Examples:\n  \\
  bob gaps sync\n  \\
  bob gaps sync -D yesterday -d\n  \\
  bob gaps sync -r 2026-12-03..today\n  \\
  bob gaps sync -f json\n\n\
Inserts, prunes, and re-pins childless empty gap bullets. See docs/gap-notes.md.";

#[derive(Debug, Clone)]
struct GapTarget {
    start: i64,
    end: i64,
    open: bool,
}

#[derive(Debug, Clone, Serialize)]
struct GapListNote {
    at: String,
    text: String,
    line: usize,
    start: String,
    end: String,
    minutes: i64,
}

#[derive(Debug, Clone, Serialize)]
struct GapListEntry {
    start: String,
    end: String,
    minutes: i64,
    display: String,
    open: bool,
    noteworthy: bool,
    notes: Vec<GapListNote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    empty: Option<GapListEmpty>,
}

/// The needs-note bullet on a gap row, when one exists.
#[derive(Debug, Clone, Serialize)]
struct GapListEmpty {
    at: String,
    line: usize,
}

/// One stale empty bullet for the list report.
#[derive(Debug, Clone, Serialize)]
struct StaleEmptyEntry {
    at: String,
    line: usize,
    reason: String,
}

#[derive(Debug, Clone, Serialize)]
struct CoveredEntry {
    at: String,
    text: String,
    line: usize,
    session_start: String,
    session_end: String,
    session_name: Option<String>,
    session_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    move_to: Option<MoveTarget>,
}

#[derive(Debug, Clone, Serialize)]
struct MoveTarget {
    at: String,
    start: String,
    end: String,
    minutes: i64,
    open: bool,
}

impl MoveTarget {
    fn from_follow(movement: &super::follow::FollowMove) -> Self {
        Self {
            at: format_hhmm(movement.to),
            start: format_hhmm(movement.start),
            end: if movement.open {
                "now".to_string()
            } else {
                format_hhmm(movement.end)
            },
            minutes: movement.minutes,
            open: movement.open,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct CheckSession {
    name: Option<String>,
    start: String,
    end: String,
    line: usize,
}

#[derive(Debug, Clone, Serialize)]
struct CheckFinding {
    code: String,
    severity: String,
    line: usize,
    at: Option<String>,
    text: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<CheckSession>,
    #[serde(skip_serializing_if = "Option::is_none")]
    move_to: Option<MoveTarget>,
}

#[derive(Debug, Serialize)]
struct CheckDay {
    date: String,
    path: String,
    findings: Vec<CheckFinding>,
    #[serde(skip)]
    note_count: usize,
    #[serde(skip)]
    empty: usize,
}

#[derive(Debug, Serialize)]
struct CheckCounts {
    days_checked: usize,
    days_with_findings: usize,
    errors: usize,
    warnings: usize,
    movable: usize,
    empty: usize,
}

#[derive(Debug, Serialize)]
struct CheckReport {
    schema_version: u32,
    ok: bool,
    days: Vec<CheckDay>,
    counts: CheckCounts,
}

#[derive(Debug, Clone, Serialize)]
struct OutsideEntry {
    at: String,
    text: String,
    line: usize,
    reason: String,
}

#[derive(Debug, Clone, Serialize)]
struct GapWarning {
    code: String,
    line: Option<usize>,
    message: String,
}

#[derive(Debug, Serialize)]
struct ListReport {
    schema_version: u32,
    ok: bool,
    date: String,
    day_span: Value,
    gaps: Vec<GapListEntry>,
    covered: Vec<CoveredEntry>,
    outside: Vec<OutsideEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stale_empty: Vec<StaleEmptyEntry>,
    warnings: Vec<GapWarning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    by_note: Option<Vec<GapNoteInsight>>,
    #[serde(skip)]
    noted: u32,
    #[serde(skip)]
    noteworthy: u32,
    #[serde(skip)]
    noted_minutes: i64,
}

#[derive(Debug, Clone, Serialize)]
struct NoteReceipt {
    at: String,
    text: String,
    line: usize,
    start: String,
    end: String,
    minutes: i64,
    open: bool,
}

#[derive(Debug, Serialize)]
struct NoteReport {
    schema_version: u32,
    ok: bool,
    date: String,
    note: Option<NoteReceipt>,
    replaced: bool,
    cleared: bool,
    dry_run: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    moved_from: Option<String>,
}

#[derive(Debug, Serialize)]
struct OfferReport {
    schema_version: u32,
    ok: bool,
    threshold_minutes: i64,
    offer: Option<GapNoteOffer>,
}

#[derive(Debug, Clone, Serialize)]
struct SyncAddedEntry {
    at: String,
    start: String,
    end: String,
    minutes: i64,
}

#[derive(Debug, Clone, Serialize)]
struct SyncPrunedEntry {
    at: String,
    reason: String,
}

#[derive(Debug, Serialize)]
struct SyncDay {
    date: String,
    path: String,
    changed: bool,
    added: Vec<SyncAddedEntry>,
    pruned: Vec<SyncPrunedEntry>,
}

#[derive(Debug, Serialize)]
struct SyncReport {
    schema_version: u32,
    ok: bool,
    dry_run: bool,
    days: Vec<SyncDay>,
}

#[derive(Debug)]
struct GapError {
    code: String,
    message: String,
    hint: Option<String>,
    nearest: Vec<String>,
    exit_code: i32,
}

#[derive(Debug, Serialize)]
struct ErrorDetails {
    code: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    nearest: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ErrorReport {
    schema_version: u32,
    ok: bool,
    error: ErrorDetails,
}

impl GapError {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            hint: None,
            nearest: Vec::new(),
            exit_code: 2,
        }
    }

    fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn with_nearest(mut self, nearest: Vec<String>) -> Self {
        self.nearest = nearest;
        self
    }

    fn io(message: impl Into<String>) -> Self {
        let mut error = Self::new("vault_unavailable", message);
        error.exit_code = 1;
        error
    }
}

pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    let mut command = list_command();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(LIST_NAME)).chain(args.iter().cloned()),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let json_mode = asks_for_json(&args);
            let exit_code = error.exit_code();
            print_clap_error(error, LIST_NAME, json_mode);
            return exit_code;
        }
    };
    let json_mode = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    match execute_list(&matches) {
        Ok(report) => {
            if json_mode {
                print_json(&report);
            } else {
                print_list_human(&report);
            }
            0
        }
        Err(error) => {
            print_error(&error, LIST_NAME, json_mode);
            error.exit_code
        }
    }
}

pub(crate) fn run_check(args: Vec<OsString>) -> i32 {
    let mut command = check_command();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(CHECK_NAME)).chain(args.iter().cloned()),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let json_mode = asks_for_json(&args);
            let exit_code = error.exit_code();
            print_clap_error(error, CHECK_NAME, json_mode);
            return exit_code;
        }
    };
    let json_mode = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    match execute_check(&matches) {
        Ok(report) => {
            if json_mode {
                print_json(&report);
            } else {
                print_check_human(
                    &report,
                    matches.get_one::<String>("range").is_some(),
                );
            }
            if report.ok {
                0
            } else {
                1
            }
        }
        Err(error) => {
            print_error(&error, CHECK_NAME, json_mode);
            error.exit_code
        }
    }
}

pub(crate) fn run_note(args: Vec<OsString>) -> i32 {
    let mut command = note_command();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(NOTE_NAME)).chain(args.iter().cloned()),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let json_mode = asks_for_json(&args);
            let exit_code = error.exit_code();
            print_clap_error(error, NOTE_NAME, json_mode);
            return exit_code;
        }
    };
    let json_mode = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    match execute_note(&matches) {
        Ok((report, message)) => {
            if json_mode {
                print_json(&report);
            } else {
                println!("{}", Styler::detect().success_prefix(report.dry_run));
                println!("{message}");
            }
            0
        }
        Err(error) => {
            print_error(&error, NOTE_NAME, json_mode);
            error.exit_code
        }
    }
}

pub(crate) fn run_offer(args: Vec<OsString>) -> i32 {
    let mut command = offer_command();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(OFFER_NAME)).chain(args.iter().cloned()),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let json_mode = asks_for_json(&args);
            let exit_code = error.exit_code();
            print_clap_error(error, OFFER_NAME, json_mode);
            return exit_code;
        }
    };
    let json_mode = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    match execute_offer(&matches) {
        Ok(report) => {
            if json_mode {
                print_json(&report);
            } else {
                print_offer_human(&report);
            }
            0
        }
        Err(error) => {
            print_error(&error, OFFER_NAME, json_mode);
            error.exit_code
        }
    }
}

pub(crate) fn run_sync(args: Vec<OsString>) -> i32 {
    let mut command = sync_command();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(SYNC_NAME)).chain(args.iter().cloned()),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let json_mode = asks_for_json(&args);
            let exit_code = error.exit_code();
            print_clap_error(error, SYNC_NAME, json_mode);
            return exit_code;
        }
    };
    let json_mode = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    match execute_sync(&matches) {
        Ok(report) => {
            if json_mode {
                print_json(&report);
            } else {
                print_sync_human(&report);
            }
            0
        }
        Err(error) => {
            print_error(&error, SYNC_NAME, json_mode);
            error.exit_code
        }
    }
}

pub(crate) fn list_command() -> ClapCommand {
    ClapCommand::new(LIST_NAME)
        .about("List today's Gap Time and pinned notes (default)")
        .long_about(
            "Show the day's read-time Gap Time ribbon and one row per gap. A note is attached by its HHMM pin; covered and outside notes remain visible under Not on a gap. Use --date for another day and --range for phrase totals over the complete days in a Stats range.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(date_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(range_arg())
        .arg(unnoted_arg())
        .after_help(LIST_AFTER_HELP)
}

pub(crate) fn check_command() -> ClapCommand {
    ClapCommand::new(CHECK_NAME)
        .about("Check Gap Notes against the daily ledger")
        .long_about(
            "Read Gap Notes for one day or a Stats range. Error findings include exact fix commands; proven covered notes can move to the remaining part of their gap. Exits 1 on errors, 0 when clean or warning-only, and never writes.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(date_arg().conflicts_with("range"))
        .arg(format_arg())
        .arg(help_arg())
        .arg(range_arg().conflicts_with("date"))
        .after_help(CHECK_AFTER_HELP)
}

pub(crate) fn note_command() -> ClapCommand {
    ClapCommand::new(NOTE_NAME)
        .about("Write or replace a Gap Note")
        .long_about(
            "Write one short phrase on a gap in a daily note. Without --at, Bob picks the day's latest unnoted gap, including today's open tail. With --at, the pin must fall inside a gap. The final -- separates the phrase from options. Use --clear with --at to remove the note slice at that pin.",
        )
        .disable_help_flag(true)
        .arg(at_arg())
        .arg(bob_dir_arg())
        .arg(clear_arg())
        .arg(date_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(move_to_arg())
        .arg(text_arg())
        .after_help(NOTE_AFTER_HELP)
}

pub(crate) fn offer_command() -> ClapCommand {
    ClapCommand::new(OFFER_NAME)
        .about("Client protocol: offer a Gap Note for a ledger line")
        .long_about(
            "Read today's daily note and, for the 1-based ledger LINE, offer at most one Gap Note. An open row that has started offers the settled back-gap. A closed row whose end is the day's latest end and is before now offers the open tail. Anything else returns offer: null. Clients remember dismissals by offer.key. This command never writes.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(line_arg())
        .after_help(OFFER_AFTER_HELP)
}

pub(crate) fn sync_command() -> ClapCommand {
    ClapCommand::new(SYNC_NAME)
        .about("Insert, prune, and re-pin empty gap bullets")
        .long_about(
            "Keep childless empty gap bullets true to the ledger: insert a pin-only row at the start of each settled unnoted noteworthy gap, prune childless bullets that are stale, duplicate, or off-start, and drop an emptied ## Gaps heading. Today uses the today policy; past days use the past policy. A missing daily note is skipped in a range and refused for today or -D. Dry-run previews without writing.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(date_arg().conflicts_with("range"))
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            range_arg()
                .help("Every existing daily note in a Stats range")
                .conflicts_with("date"),
        )
        .after_help(SYNC_AFTER_HELP)
}

fn execute_offer(matches: &ArgMatches) -> Result<OfferReport, GapError> {
    let now = bob_env::current_datetime();
    let today = now.date();
    let vault = bob_dir(matches);
    let path = vault.join(NoteSubject::day_path(today));
    let contents = read_daily(&path)?;
    let gaps = config::load_gaps_config(&config::config_path())
        .map_err(|error| GapError::new("config", error.to_string()))?;
    let threshold = super::threshold_minutes(gaps.note_prompt);
    let line = *matches.get_one::<usize>("line").expect("required --line");
    let offer = if gaps.note_prompt.minutes().is_none() {
        None
    } else {
        let rows = day_span::adapter::adapt_contents(&contents);
        let notes = parse_all_sections(&contents.lines().collect::<Vec<_>>())
            .into_iter()
            .flat_map(|section| section.rows)
            .collect::<Vec<_>>();
        let now_minutes = now_minutes(now);
        offer::infer_gesture(&rows, line, now_minutes).and_then(|gesture| {
            offer::offer(
                &rows,
                &notes,
                today,
                now_minutes,
                threshold,
                &[(line, gesture)],
            )
        })
    };
    Ok(OfferReport {
        schema_version: SCHEMA_VERSION,
        ok: true,
        threshold_minutes: threshold,
        offer,
    })
}

fn execute_sync(matches: &ArgMatches) -> Result<SyncReport, GapError> {
    let now = bob_env::current_datetime();
    let today = now.date();
    let vault = bob_dir(matches);
    let dry_run = matches.get_flag("dry-run");
    let require_existing = matches.get_one::<String>("range").is_none();
    let dates = if let Some(range) = matches.get_one::<String>("range") {
        range_dates(&vault, range, today, now)?
    } else {
        vec![resolve_day(matches, today)?]
    };
    let gaps = config::load_gaps_config(&config::config_path())
        .map_err(|error| GapError::new("config", error.to_string()))?;
    let settings = SyncSettings {
        track_empty: gaps.track_empty,
        note_prompt: gaps.note_prompt,
    };
    let threshold = settings.threshold();
    let mut days = Vec::new();
    for date in dates {
        let relative = NoteSubject::day_path(date);
        let path = vault.join(&relative);
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if require_existing {
                    return Err(GapError::new(
                        "no_daily_note",
                        format!(
                            "daily note does not exist: {}",
                            path.display()
                        ),
                    ));
                }
                continue;
            }
            Err(error) => {
                return Err(GapError::io(format!(
                    "read {}: {error}",
                    path.display()
                )));
            }
        };
        let (day, _, _) = read_day(&contents, date, today, now, threshold);
        let planned = sync::plan(&contents, &day, settings);
        commit_note(&path, &contents, &planned.updated, dry_run)?;
        days.push(sync_day_entry(date, &relative, &planned));
    }
    Ok(SyncReport {
        schema_version: SCHEMA_VERSION,
        ok: true,
        dry_run,
        days,
    })
}

fn range_dates(
    vault: &Path,
    range: &str,
    today: NaiveDate,
    now: chrono::NaiveDateTime,
) -> Result<Vec<NaiveDate>, GapError> {
    let mut request =
        stats::StatsRequest::new(vault.to_path_buf(), config::config_path())
            .with_now(now);
    request.range = Some(range.to_string());
    request.selection = MetricSelection::Overview;
    let report = stats::compute(&request).map_err(|error| {
        GapError::new("range_invalid", error.to_string())
            .with_hint("use a Stats range such as 7d, 4w, all, or START..END")
    })?;
    let mut dates = Vec::new();
    if report.range.days > 0 {
        let mut date = report.range.start;
        while date <= report.range.end {
            dates.push(date);
            let Some(next) = date.succ_opt() else {
                break;
            };
            date = next;
        }
    }
    if report.range.includes_today && !dates.contains(&today) {
        dates.push(today);
    }
    Ok(dates)
}

fn sync_day_entry(
    date: NaiveDate,
    relative: &Path,
    planned: &SyncPlan,
) -> SyncDay {
    SyncDay {
        date: date.format("%Y-%m-%d").to_string(),
        path: relative.to_string_lossy().replace('\\', "/"),
        changed: !planned.is_noop(),
        added: planned
            .added
            .iter()
            .map(|added| SyncAddedEntry {
                at: format_hhmm(added.at),
                start: format_hhmm(added.start),
                end: format_hhmm(added.end),
                minutes: added.minutes,
            })
            .collect(),
        pruned: planned
            .pruned
            .iter()
            .map(|pruned| SyncPrunedEntry {
                at: format_hhmm(pruned.at),
                reason: pruned.reason.to_string(),
            })
            .collect(),
    }
}

fn execute_list(matches: &ArgMatches) -> Result<ListReport, GapError> {
    let now = bob_env::current_datetime();
    let today = now.date();
    let date = resolve_day(matches, today)?;
    let vault = bob_dir(matches);
    let path = vault.join(NoteSubject::day_path(date));
    let contents = read_daily(&path)?;
    let threshold = load_threshold()?;
    let (day, join, as_of) = read_day(&contents, date, today, now, threshold);
    let policy = day_policy(date, today, now);
    let display_join = join
        .clone()
        .unwrap_or_else(|| super::join::join(&day, &[], threshold));
    let gaps = gap_entries(
        &day,
        Some(&display_join),
        threshold,
        matches.get_flag("unnoted"),
    );
    let covered = join
        .as_ref()
        .map(|join| {
            join.covered
                .iter()
                .map(|note| CoveredEntry {
                    at: format_hhmm(note.at),
                    text: note.text.clone(),
                    line: note.line,
                    session_start: format_hhmm(note.session_start),
                    session_end: format_hhmm(note.session_end),
                    session_name: note.session_name.clone(),
                    session_line: note.session_line,
                    move_to: super::follow::proven_move(
                        &contents, &policy, note.at,
                    )
                    .as_ref()
                    .map(MoveTarget::from_follow),
                })
                .collect()
        })
        .unwrap_or_default();
    let outside = join
        .as_ref()
        .map(|join| {
            join.outside
                .iter()
                .map(|note| OutsideEntry {
                    at: format_hhmm(note.at),
                    text: note.text.clone(),
                    line: note.line,
                    reason: note.reason.as_str().to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    let stale_empty = join
        .as_ref()
        .map(|join| {
            join.stale_empty
                .iter()
                .map(|bullet| StaleEmptyEntry {
                    at: format_hhmm(bullet.at),
                    line: bullet.line,
                    reason: bullet.reason.as_str().to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    let mut warnings = day
        .warnings
        .iter()
        .map(|warning| GapWarning {
            code: warning.code.as_str().to_string(),
            line: warning.line,
            message: warning.message.clone(),
        })
        .collect::<Vec<_>>();
    if let Some(join) = &join {
        warnings.extend(join.warnings.iter().map(|warning| GapWarning {
            code: warning.code.to_string(),
            line: Some(warning.line),
            message: warning.message.clone(),
        }));
    }

    let range = matches.get_one::<String>("range").cloned();
    let by_note = range
        .as_deref()
        .map(|range| range_insight(&vault, range))
        .transpose()?;
    let day_span = day_span::schema::to_json_value_with_notes(
        &day,
        as_of.as_deref(),
        date == today,
        join.as_ref(),
        None,
    );
    Ok(ListReport {
        schema_version: SCHEMA_VERSION,
        ok: true,
        date: date.format("%Y-%m-%d").to_string(),
        day_span,
        gaps,
        covered,
        outside,
        stale_empty,
        warnings,
        range,
        by_note,
        noted: display_join.noted,
        noteworthy: display_join.noteworthy,
        noted_minutes: display_join.noted_minutes,
    })
}

fn execute_check(matches: &ArgMatches) -> Result<CheckReport, GapError> {
    let now = bob_env::current_datetime();
    let today = now.date();
    let vault = bob_dir(matches);
    let dates = if let Some(range) = matches.get_one::<String>("range") {
        range_dates(&vault, range, today, now)?
    } else {
        vec![resolve_day(matches, today)?]
    };

    let threshold = load_threshold()?;
    let mut days = Vec::new();
    for date in dates {
        let relative = NoteSubject::day_path(date);
        let path = vault.join(&relative);
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(error) => {
                return Err(GapError::io(format!(
                    "read {}: {error}",
                    path.display()
                )));
            }
        };
        let sections =
            parse_all_sections(&contents.lines().collect::<Vec<_>>());
        let note_count = sections
            .iter()
            .flat_map(|section| &section.rows)
            .filter(|row| row.kind == super::parse::GapRowKind::Note)
            .count();
        let (day, join, _) = read_day(&contents, date, today, now, threshold);
        let policy = day_policy(date, today, now);
        let vault_flag = matches
            .get_one::<OsString>("bob-dir")
            .is_some()
            .then(|| vault.clone());
        let findings = check_findings(
            &contents,
            &sections,
            &day,
            join.as_ref(),
            &policy,
            date,
            today,
            vault_flag.as_deref(),
        );
        let empty = join.as_ref().map(|join| join.empty.len()).unwrap_or(0);
        days.push(CheckDay {
            date: date.format("%Y-%m-%d").to_string(),
            path: relative.to_string_lossy().replace('\\', "/"),
            findings,
            note_count,
            empty,
        });
    }

    let errors = days
        .iter()
        .flat_map(|day| &day.findings)
        .filter(|finding| finding.severity == "error")
        .count();
    let warnings = days
        .iter()
        .flat_map(|day| &day.findings)
        .filter(|finding| finding.severity == "warning")
        .count();
    let movable = days
        .iter()
        .flat_map(|day| &day.findings)
        .filter(|finding| finding.move_to.is_some())
        .count();
    let days_with_findings =
        days.iter().filter(|day| !day.findings.is_empty()).count();
    let empty = days.iter().map(|day| day.empty).sum();
    Ok(CheckReport {
        schema_version: SCHEMA_VERSION,
        ok: errors == 0,
        counts: CheckCounts {
            days_checked: days.len(),
            days_with_findings,
            errors,
            warnings,
            movable,
            empty,
        },
        days,
    })
}

fn check_findings(
    contents: &str,
    sections: &[super::parse::GapsSection],
    _day: &DaySpan,
    join: Option<&Join>,
    policy: &DaySpanPolicy,
    date: NaiveDate,
    today: NaiveDate,
    vault: Option<&Path>,
) -> Vec<CheckFinding> {
    let mut findings = Vec::new();
    let source_lines = contents.lines().collect::<Vec<_>>();
    if let Some(join) = join {
        for note in &join.covered {
            let proven = super::follow::proven_move(contents, policy, note.at);
            let move_to = proven.as_ref().map(MoveTarget::from_follow);
            let session_name =
                note.session_name.as_deref().unwrap_or("session");
            let mut message = format!(
                "covered by {session_name} {}–{}",
                format_hhmm(note.session_start),
                format_hhmm(note.session_end)
            );
            if let Some(movement) = &move_to {
                message.push_str(&format!("; can move to {}", movement.at));
            }
            // A fix command must address the exact inspected row. Rows
            // that `bob gaps note` cannot target (duplicates or later
            // sections) get hand-edit guidance instead of a command.
            let writable =
                finding_row_is_writable(sections, note.at, note.line);
            let fix = if writable {
                if let Some(movement) = &move_to {
                    Some(fix_move_command(
                        date,
                        today,
                        note.at,
                        movement.at.as_str(),
                        vault,
                    ))
                } else {
                    Some(fix_clear_command(date, today, note.at, vault))
                }
            } else {
                message.push_str(&format!(
                    "; {} — edit line {} by hand",
                    unwritable_reason(sections, note.at),
                    note.line
                ));
                None
            };
            findings.push(CheckFinding {
                code: "covered".to_string(),
                severity: "error".to_string(),
                line: note.line,
                at: Some(format_hhmm(note.at)),
                text: note.text.clone(),
                message,
                fix,
                session: Some(CheckSession {
                    name: note.session_name.clone(),
                    start: format_hhmm(note.session_start),
                    end: format_hhmm(note.session_end),
                    line: note.session_line,
                }),
                move_to,
            });
        }
        for note in &join.outside {
            let code = note.reason.as_str();
            let severity = if code == "future" { "warning" } else { "error" };
            let writable =
                finding_row_is_writable(sections, note.at, note.line);
            let (message, fix) = if writable {
                (
                    outside_reason(code).to_string(),
                    Some(fix_clear_command(date, today, note.at, vault)),
                )
            } else {
                (
                    format!(
                        "{}; {} — edit line {} by hand",
                        outside_reason(code),
                        unwritable_reason(sections, note.at),
                        note.line
                    ),
                    None,
                )
            };
            findings.push(CheckFinding {
                code: code.to_string(),
                severity: severity.to_string(),
                line: note.line,
                at: Some(format_hhmm(note.at)),
                text: note.text.clone(),
                message,
                fix,
                session: None,
                move_to: None,
            });
        }
        for bullet in &join.stale_empty {
            let reason = bullet.reason.as_str();
            let fix = stale_empty_fix(sections, bullet)
                .map(|()| fix_sync_command(date, today, vault));
            let message = match fix {
                Some(_) => format!("stale empty bullet ({reason})"),
                None if bullet.has_children => format!(
                    "stale empty bullet ({reason}); it holds prose — edit line {} by hand",
                    bullet.line
                ),
                None => format!(
                    "stale empty bullet ({reason}); {} — edit line {} by hand",
                    stale_empty_unwritable_reason(sections, bullet),
                    bullet.line
                ),
            };
            findings.push(CheckFinding {
                code: "stale_empty".to_string(),
                severity: "warning".to_string(),
                line: bullet.line,
                at: Some(format_hhmm(bullet.at)),
                text: String::new(),
                message,
                fix,
                session: None,
                move_to: None,
            });
        }
        for warning in &join.warnings {
            let row = sections
                .iter()
                .flat_map(|section| &section.rows)
                .find(|row| row.line == warning.line);
            let severity = match warning.code {
                "duplicate_section" | "too_long" => "warning",
                _ => "error",
            };
            findings.push(CheckFinding {
                code: warning.code.to_string(),
                severity: severity.to_string(),
                line: warning.line,
                at: row
                    .and_then(|row| row.minutes)
                    .map(i64::from)
                    .map(format_hhmm),
                text: row.and_then(|row| row.text.clone()).unwrap_or_else(
                    || {
                        source_lines
                            .get(warning.line.saturating_sub(1))
                            .copied()
                            .unwrap_or_default()
                            .to_string()
                    },
                ),
                message: warning.message.clone(),
                fix: None,
                session: None,
                move_to: None,
            });
        }
    }
    findings.sort_by(|left, right| {
        left.line
            .cmp(&right.line)
            .then_with(|| left.code.cmp(&right.code))
    });
    findings
}

/// Whether `bob gaps note -a PIN` addresses the exact inspected row:
/// the pin is unique across every `## Gaps` section, lives in the first
/// section, is not a duplicate, and the finding line is that row.
fn finding_row_is_writable(
    sections: &[super::parse::GapsSection],
    pin: i64,
    line: usize,
) -> bool {
    let Ok(needle) = u16::try_from(pin) else {
        return false;
    };
    let Some(first) = sections.first() else {
        return false;
    };
    let Some(hit) = first.rows.iter().find(|row| {
        row.kind == super::parse::GapRowKind::Note
            && row.minutes == Some(needle)
    }) else {
        return false;
    };
    if hit.duplicate_pin || hit.line != line {
        return false;
    }
    let mut count = 0;
    for section in sections {
        for row in &section.rows {
            if row.kind == super::parse::GapRowKind::Note
                && row.minutes == Some(needle)
            {
                count += 1;
            }
        }
    }
    count == 1
}

/// Line-specific reason when a row cannot be addressed safely.
fn unwritable_reason(
    sections: &[super::parse::GapsSection],
    pin: i64,
) -> &'static str {
    let Ok(needle) = u16::try_from(pin) else {
        return "unaddressable pin";
    };
    for (index, section) in sections.iter().enumerate() {
        for row in &section.rows {
            if row.kind == super::parse::GapRowKind::Note
                && row.minutes == Some(needle)
                && (row.duplicate_pin || index != 0)
            {
                if row.duplicate_pin {
                    return "duplicate pin";
                }
                return "row is in a later ## Gaps section";
            }
        }
    }
    "row is not in the first ## Gaps section"
}

/// Whether `bob gaps sync` can address this stale empty bullet: it holds
/// no children, lives in the first section, and no authored Note owns
/// the pin. The check offers the day-level sync command, never a
/// per-pin clear.
fn stale_empty_fix(
    sections: &[super::parse::GapsSection],
    bullet: &super::join::StaleEmpty,
) -> Option<()> {
    if bullet.has_children {
        return None;
    }
    let needle = u16::try_from(bullet.at).ok()?;
    let prose_owns =
        sections
            .iter()
            .flat_map(|section| &section.rows)
            .any(|row| {
                row.kind == super::parse::GapRowKind::Note
                    && row.minutes == Some(needle)
            });
    if prose_owns {
        return None;
    }
    let first = sections.first()?;
    first
        .rows
        .iter()
        .any(|row| {
            row.kind == super::parse::GapRowKind::Empty
                && row.minutes == Some(needle)
                && row.line == bullet.line
        })
        .then_some(())
}

/// Line-specific reason when a stale empty bullet cannot be cleared.
fn stale_empty_unwritable_reason(
    sections: &[super::parse::GapsSection],
    bullet: &super::join::StaleEmpty,
) -> &'static str {
    let Ok(needle) = u16::try_from(bullet.at) else {
        return "unaddressable pin";
    };
    let prose_owns =
        sections
            .iter()
            .flat_map(|section| &section.rows)
            .any(|row| {
                row.kind == super::parse::GapRowKind::Note
                    && row.minutes == Some(needle)
            });
    if prose_owns {
        return "a note already owns this pin";
    }
    for (index, section) in sections.iter().enumerate() {
        for row in &section.rows {
            if row.kind == super::parse::GapRowKind::Empty
                && row.minutes == Some(needle)
                && (row.duplicate_pin || index != 0)
            {
                if row.duplicate_pin {
                    return "duplicate pin";
                }
                return "row is in a later ## Gaps section";
            }
        }
    }
    "row is not in the first ## Gaps section"
}

fn shell_quote(value: &str) -> String {
    let is_safe = !value.is_empty()
        && value.bytes().all(|byte| {
            matches!(
                byte,
                b'A'..=b'Z'
                    | b'a'..=b'z'
                    | b'0'..=b'9'
                    | b'_'
                    | b'.'
                    | b'/'
                    | b':'
                    | b'@'
                    | b'%'
                    | b'+'
                    | b'='
                    | b','
                    | b'-'
            )
        });
    if is_safe {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn vault_flag(vault: Option<&Path>) -> String {
    match vault {
        Some(path) => {
            format!(" -b {}", shell_quote(&path.to_string_lossy()))
        }
        None => String::new(),
    }
}

fn fix_clear_command(
    date: NaiveDate,
    today: NaiveDate,
    at: i64,
    vault: Option<&Path>,
) -> String {
    let mut command = String::from("bob gaps note");
    command.push_str(&vault_flag(vault));
    if date != today {
        command.push_str(&format!(" -D {}", date.format("%Y-%m-%d")));
    }
    command.push_str(&format!(" -a {} -c", compact_hhmm(&format_hhmm(at))));
    command
}

fn fix_sync_command(
    date: NaiveDate,
    today: NaiveDate,
    vault: Option<&Path>,
) -> String {
    let mut command = String::from("bob gaps sync");
    command.push_str(&vault_flag(vault));
    if date != today {
        command.push_str(&format!(" -D {}", date.format("%Y-%m-%d")));
    }
    command
}

fn fix_move_command(
    date: NaiveDate,
    today: NaiveDate,
    from: i64,
    to: &str,
    vault: Option<&Path>,
) -> String {
    let mut command = String::from("bob gaps note");
    command.push_str(&vault_flag(vault));
    if date != today {
        command.push_str(&format!(" -D {}", date.format("%Y-%m-%d")));
    }
    command.push_str(&format!(
        " -a {} -m {}",
        compact_hhmm(&format_hhmm(from)),
        compact_hhmm(to)
    ));
    command
}

fn execute_note(
    matches: &ArgMatches,
) -> Result<(NoteReport, String), GapError> {
    let now = bob_env::current_datetime();
    let today = now.date();
    let date = resolve_day(matches, today)?;
    let vault = bob_dir(matches);
    let path = vault.join(NoteSubject::day_path(date));
    let before = read_daily(&path)?;
    let threshold = load_threshold()?;
    let (day, join, _) = read_day(&before, date, today, now, threshold);
    let clear = matches.get_flag("clear");
    let dry_run = matches.get_flag("dry-run");
    let requested_pin = matches
        .get_one::<String>("at")
        .map(|text| parse_pin(text))
        .transpose()?;

    if date > today {
        return Err(GapError::new(
            "gap_note_future",
            "future daily notes cannot hold Gap Notes",
        ));
    }

    if clear {
        let pin = requested_pin.expect("clap requires --at for --clear");
        let source_lines = before.lines().collect::<Vec<_>>();
        let sections = super::parse::parse_all_sections(&source_lines);
        let clear_pin = clear_target_pin(
            &day,
            join.as_ref(),
            &sections,
            pin,
            date == today,
            now_minutes(now),
        )?;
        let (after, cleared) = match clear_pin {
            Some(clear_pin) => {
                let after = super::write::clear(&before, clear_pin);
                let cleared = after != before;
                (after, cleared)
            }
            None => (before.clone(), false),
        };
        commit_note(&path, &before, &after, dry_run)?;
        let receipt = NoteReport {
            schema_version: SCHEMA_VERSION,
            ok: true,
            date: date.format("%Y-%m-%d").to_string(),
            note: None,
            replaced: false,
            cleared,
            dry_run,
            moved_from: None,
        };
        let message = if cleared {
            format!("Cleared the Gap Note at {}.", format_hhmm(i64::from(pin)))
        } else {
            format!("No Gap Note to clear at {}.", format_hhmm(i64::from(pin)))
        };
        return Ok((receipt, message));
    }

    if let Some(to_text) = matches.get_one::<String>("move-to") {
        let from = requested_pin.expect("clap requires --at for --move-to");
        let source_exists =
            super::parse::parse_section(&before.lines().collect::<Vec<_>>())
                .is_some_and(|section| {
                    section.rows.iter().any(|row| {
                        row.kind == super::parse::GapRowKind::Note
                            && row.minutes == Some(from)
                    })
                });
        if !source_exists {
            return Err(GapError::new(
                "gap_note_missing",
                "no gap note owns that pin",
            ));
        }
        let to = parse_move_pin(to_text)?;
        validate_pin(&day, i64::from(to), date == today, now_minutes(now))?;
        let after =
            super::write::move_pin(&before, from, to).map_err(|refusal| {
                GapError::new(
                    match refusal {
                        super::write::MoveRefusal::Missing => {
                            "gap_note_missing"
                        }
                        super::write::MoveRefusal::Taken => {
                            "gap_note_pin_taken"
                        }
                    },
                    refusal.message(),
                )
            })?;
        commit_note(&path, &before, &after, dry_run)?;
        let (_post_day, post_join, _) =
            read_day(&after, date, today, now, threshold);
        let note = post_join
            .as_ref()
            .and_then(|join| receipt_for_pin(join, i64::from(to)))
            .ok_or_else(|| {
                GapError::new(
                    "gap_note_outside_span",
                    "the moved pin did not join to a gap",
                )
            })?;
        let action = if dry_run { "Would move" } else { "Moved" };
        let message = format!(
            "{action} {} → {} ({}–{} · {}): {}",
            format_hhmm(i64::from(from)),
            format_hhmm(i64::from(to)),
            note.start,
            note.end,
            format_minutes(note.minutes),
            note.text,
        );
        return Ok((
            NoteReport {
                schema_version: SCHEMA_VERSION,
                ok: true,
                date: date.format("%Y-%m-%d").to_string(),
                note: Some(note),
                replaced: false,
                cleared: false,
                dry_run,
                moved_from: Some(format_hhmm(i64::from(from))),
            },
            message,
        ));
    }

    let text = matches
        .get_many::<String>("text")
        .map(|values| values.cloned().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    if text.trim().is_empty() {
        return Err(GapError::new(
            "gap_note_empty",
            "a gap note needs one line of text",
        ));
    }

    let pin = match requested_pin {
        Some(pin) => pin,
        None => latest_unnoted_gap(&day, join.as_ref()).ok_or_else(|| {
            GapError::new(
                "gap_note_no_gap",
                "there is no unnoted gap to choose",
            )
            .with_hint("pass --at HHMM to choose a gap explicitly")
        })?,
    };
    validate_pin(&day, i64::from(pin), date == today, now_minutes(now))?;
    let source_lines = before.lines().collect::<Vec<_>>();
    let replaced =
        super::parse::parse_section(&source_lines).is_some_and(|section| {
            section.rows.iter().any(|row| {
                row.kind == super::parse::GapRowKind::Note
                    && row.minutes == Some(pin)
            })
        });
    let after =
        super::write::upsert(&before, pin, &text).map_err(|refusal| {
            GapError::new(
                format!("gap_note_{}", refusal.as_str()),
                refusal.message(),
            )
        })?;
    commit_note(&path, &before, &after, dry_run)?;

    let (_post_day, post_join, _) =
        read_day(&after, date, today, now, threshold);
    let note = post_join
        .as_ref()
        .and_then(|join| receipt_for_pin(join, i64::from(pin)));
    let note = note.ok_or_else(|| {
        GapError::new(
            "gap_note_outside_span",
            "the saved pin did not join to a gap",
        )
    })?;
    let action = if replaced { "Updated" } else { "Added" };
    let message = format!(
        "{action} {}–{} ({}): {}",
        note.start,
        note.end,
        format_minutes(note.minutes),
        note.text,
    );
    Ok((
        NoteReport {
            schema_version: SCHEMA_VERSION,
            ok: true,
            date: date.format("%Y-%m-%d").to_string(),
            note: Some(note),
            replaced,
            cleared: false,
            dry_run,
            moved_from: None,
        },
        message,
    ))
}

fn read_day(
    contents: &str,
    date: NaiveDate,
    today: NaiveDate,
    now: NaiveDateTime,
    threshold: i64,
) -> (DaySpan, Option<Join>, Option<String>) {
    let rows = day_span::adapter::adapt_contents(contents);
    let policy = day_policy(date, today, now);
    let as_of = policy.as_of.clone();
    let day = day_span::compute::compute(&rows, &policy);
    let inputs = GapNotesInputs::from_contents(contents);
    let join = inputs.join(&day, threshold);
    (day, join, as_of)
}

fn day_policy(
    date: NaiveDate,
    today: NaiveDate,
    now: NaiveDateTime,
) -> DaySpanPolicy {
    if date == today {
        DaySpanPolicy::today(
            date,
            now_minutes(now),
            stats::span::as_of_rfc3339(now),
        )
    } else {
        DaySpanPolicy::past(date)
    }
}

fn range_insight(
    vault: &Path,
    range: &str,
) -> Result<Vec<GapNoteInsight>, GapError> {
    let mut request =
        stats::StatsRequest::new(vault.to_path_buf(), config::config_path());
    request.range = Some(range.to_string());
    request.selection = MetricSelection::Overview;
    stats::compute(&request)
        .map(|report| report.gap_time.by_note)
        .map_err(|error| {
            GapError::new("range_invalid", error.to_string()).with_hint(
                "use a Stats range such as 7d, 4w, all, or START..END",
            )
        })
}

fn read_daily(path: &Path) -> Result<String, GapError> {
    fs::read_to_string(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            GapError::new(
                "no_daily_note",
                format!("daily note does not exist: {}", path.display()),
            )
        } else {
            GapError::io(format!("read {}: {error}", path.display()))
        }
    })
}

fn commit_note(
    path: &Path,
    before: &str,
    after: &str,
    dry_run: bool,
) -> Result<(), GapError> {
    // Agents cannot request agents: a Gap Note (or a sync rewrite) that
    // adds an `#agent` family tag refuses while `agent.name_env` names an
    // agent. Dry runs refuse too, so a preview never shows a write the
    // commit would refuse.
    crate::native::agent_tags::refuse_added_for_agent([(before, after)])
        .map_err(|message| {
            GapError::new(
                crate::native::agent_tags::AGENT_REQUEST_REFUSED,
                message,
            )
        })?;
    if dry_run || before == after {
        return Ok(());
    }
    let current = fs::read_to_string(path).map_err(|error| {
        GapError::io(format!(
            "re-read {} before write: {error}",
            path.display()
        ))
    })?;
    if current != before {
        return Err(GapError::new(
            "stale_note",
            "the daily note changed while the Gap Note was being prepared",
        )
        .with_hint("review the current note, then retry"));
    }
    collect_done::atomic_write(path, after).map_err(|error| {
        GapError::io(format!("write {}: {error}", path.display()))
    })
}

fn resolve_day(
    matches: &ArgMatches,
    today: NaiveDate,
) -> Result<NaiveDate, GapError> {
    let Some(value) = matches.get_one::<String>("date") else {
        return Ok(today);
    };
    let info = NoteSubject::resolve(value, today).map_err(|message| {
        GapError::new("date_invalid", message)
            .with_hint("pass today, yesterday, YYYY-MM-DD, YYYYMMDD, or a canonical daily-note path")
    })?;
    match info.subject {
        NoteSubject::Day(date) => Ok(date),
        NoteSubject::Period(_) => Err(GapError::new(
            "date_invalid",
            "bob gaps accepts a daily note, not a period note",
        )),
    }
}

fn bob_dir(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

fn load_threshold() -> Result<i64, GapError> {
    let gaps = config::load_gaps_config(&config::config_path())
        .map_err(|error| GapError::new("config", error.to_string()))?;
    Ok(super::threshold_minutes(gaps.note_prompt))
}

fn latest_unnoted_gap(day: &DaySpan, join: Option<&Join>) -> Option<u16> {
    let mut gaps = Vec::new();
    for segment in &day.segments {
        let Segment::Gap(gap) = segment else {
            continue;
        };
        if join
            .map(|join| join.notes_for_gap(gap.start, gap.end).is_empty())
            .unwrap_or(true)
        {
            gaps.push((gap.start, gap.end));
        }
    }
    if let Some(LiveView::OpenGap { since, minutes, .. }) = &day.live {
        let end = *since + *minutes;
        if join.is_none_or(|join| join.live.is_empty()) {
            gaps.push((*since, end));
        }
    }
    gaps.into_iter()
        .filter(|(start, end)| start < end)
        .max_by_key(|(start, end)| (*end, *start))
        .and_then(|(start, _)| {
            u16::try_from(start).ok().filter(|pin| *pin < 24 * 60)
        })
}

fn validate_pin(
    day: &DaySpan,
    pin: i64,
    is_today: bool,
    now: i64,
) -> Result<GapTarget, GapError> {
    if is_today && pin >= now {
        return Err(GapError::new(
            "gap_note_future",
            format!(
                "{} is not an elapsed part of today's ledger",
                format_hhmm(pin)
            ),
        )
        .with_hint("choose a pin before now"));
    }
    if let Some(target) = gap_at(day, pin) {
        return Ok(target);
    }
    let nearest = nearest_gaps(day, pin);
    if day.span.is_none() {
        return Err(GapError::new(
            "gap_note_no_gap",
            "this day has no timed span to annotate",
        )
        .with_nearest(nearest));
    }
    if let Some(Segment::Session(session)) = day.segments.iter().find(|segment| {
        matches!(segment, Segment::Session(session) if session.start <= pin && pin < session.end)
    }) {
        return Err(GapError::new(
            "gap_note_pin_covered",
            format!(
                "{} is covered by the session at line {}",
                format_hhmm(pin),
                session.line
            ),
        )
        .with_hint("choose one of the nearby gaps")
        .with_nearest(nearest));
    }
    Err(GapError::new(
        "gap_note_outside_span",
        format!("{} is outside a gap in this day's span", format_hhmm(pin)),
    )
    .with_hint("choose a pin inside one of the nearby gaps")
    .with_nearest(nearest))
}

fn clear_target_pin(
    day: &DaySpan,
    join: Option<&Join>,
    sections: &[super::parse::GapsSection],
    pin: u16,
    is_today: bool,
    now: i64,
) -> Result<Option<u16>, GapError> {
    let inputs = join;
    // Exact-pin rows can be retired even when a later fill covered them or
    // moved them outside the current span.
    if inputs.is_some_and(|join| {
        join.covered.iter().any(|note| note.at == i64::from(pin))
            || join.outside.iter().any(|note| note.at == i64::from(pin))
            || join.attached.iter().any(|(_, _, notes)| {
                notes.iter().any(|note| note.at == i64::from(pin))
            })
            || join.live.iter().any(|note| note.at == i64::from(pin))
    }) {
        return Ok(Some(pin));
    }
    // An exact-pin Empty bullet clears like a note row.
    if sections
        .iter()
        .flat_map(|section| &section.rows)
        .any(|row| {
            (row.kind == super::parse::GapRowKind::Note
                || row.kind == super::parse::GapRowKind::Empty)
                && row.minutes == Some(pin)
        })
    {
        return Ok(Some(pin));
    }
    if is_today && i64::from(pin) >= now {
        return Err(GapError::new(
            "gap_note_future",
            format!("{} is at or after now", format_hhmm(i64::from(pin))),
        ));
    }
    if let Some(gap) = gap_at(day, i64::from(pin)) {
        let notes = if gap.open {
            join.map(|join| join.live.as_slice()).unwrap_or_default()
        } else {
            join.map(|join| join.notes_for_gap(gap.start, gap.end))
                .unwrap_or_default()
        };
        if let Some(note) = notes.iter().find(|note| {
            note.start <= i64::from(pin) && i64::from(pin) < note.end
        }) {
            return u16::try_from(note.at).map(Some).map_err(|_| {
                GapError::new("gap_note_outside_span", "invalid Gap Note pin")
            });
        }
        return Ok(None);
    }
    validate_pin(day, i64::from(pin), is_today, now).map(|_| None)
}

fn gap_at(day: &DaySpan, pin: i64) -> Option<GapTarget> {
    for segment in &day.segments {
        if let Segment::Gap(gap) = segment
            && gap.start <= pin
            && pin < gap.end
        {
            return Some(GapTarget {
                start: gap.start,
                end: gap.end,
                open: false,
            });
        }
    }
    if let Some(LiveView::OpenGap { since, minutes, .. }) = &day.live
        && *since <= pin
        && pin < *since + *minutes
    {
        return Some(GapTarget {
            start: *since,
            end: *since + *minutes,
            open: true,
        });
    }
    None
}

fn nearest_gaps(day: &DaySpan, pin: i64) -> Vec<String> {
    let mut candidates = day
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Gap(gap) => Some(GapTarget {
                start: gap.start,
                end: gap.end,
                open: false,
            }),
            Segment::Session(_) => None,
        })
        .collect::<Vec<_>>();
    if let Some(LiveView::OpenGap { since, minutes, .. }) = &day.live {
        candidates.push(GapTarget {
            start: *since,
            end: *since + *minutes,
            open: true,
        });
    }
    candidates.sort_by_key(|gap| {
        let distance = if pin < gap.start {
            gap.start - pin
        } else if pin >= gap.end {
            pin - gap.end + 1
        } else {
            0
        };
        (distance, gap.start)
    });
    candidates
        .into_iter()
        .take(3)
        .map(|gap| {
            format!("{}–{}", format_hhmm(gap.start), format_hhmm(gap.end))
        })
        .collect()
}

fn receipt_for_pin(join: &Join, pin: i64) -> Option<NoteReceipt> {
    let (note, open) = join
        .attached
        .iter()
        .flat_map(|(_, _, notes)| notes.iter().map(|note| (note, false)))
        .chain(join.live.iter().map(|note| (note, true)))
        .find(|(note, _)| note.at == pin)?;
    Some(NoteReceipt {
        at: format_hhmm(note.at),
        text: note.text.clone(),
        line: note.line,
        start: format_hhmm(note.start),
        end: if open {
            "now".to_string()
        } else {
            format_hhmm(note.end)
        },
        minutes: note.minutes,
        open,
    })
}

fn gap_entries(
    day: &DaySpan,
    join: Option<&Join>,
    threshold: i64,
    unnoted_only: bool,
) -> Vec<GapListEntry> {
    let mut entries = day
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Gap(gap) => {
                let notes = join
                    .map(|join| join.notes_for_gap(gap.start, gap.end))
                    .unwrap_or_default();
                let bullet = join
                    .and_then(|join| {
                        join.empty.iter().find(|bullet| {
                            gap.start <= bullet.at && bullet.at < gap.end
                        })
                    })
                    .map(|bullet| GapListEmpty {
                        at: format_hhmm(bullet.at),
                        line: bullet.line,
                    });
                let entry = gap_entry(
                    gap.start,
                    gap.end,
                    gap.minutes,
                    false,
                    notes,
                    threshold,
                    bullet,
                );
                (!unnoted_only
                    || (notes.is_empty() && gap.minutes >= threshold))
                    .then_some(entry)
            }
            Segment::Session(_) => None,
        })
        .collect::<Vec<_>>();
    if let Some(LiveView::OpenGap { since, minutes, .. }) = &day.live {
        let notes = join.map(|join| join.live.as_slice()).unwrap_or_default();
        let entry = gap_entry(
            *since,
            *since + *minutes,
            *minutes,
            true,
            notes,
            threshold,
            None,
        );
        if !unnoted_only || (notes.is_empty() && *minutes >= threshold) {
            entries.push(entry);
        }
    }
    entries
}

fn gap_entry(
    start: i64,
    end: i64,
    minutes: i64,
    open: bool,
    notes: &[AttachedNote],
    threshold: i64,
    empty: Option<GapListEmpty>,
) -> GapListEntry {
    GapListEntry {
        start: format_hhmm(start),
        end: if open {
            "now".to_string()
        } else {
            format_hhmm(end)
        },
        minutes,
        display: format_minutes(minutes),
        open,
        noteworthy: minutes >= threshold || !notes.is_empty(),
        notes: notes.iter().map(list_note).collect(),
        empty,
    }
}

fn list_note(note: &AttachedNote) -> GapListNote {
    GapListNote {
        at: format_hhmm(note.at),
        text: note.text.clone(),
        line: note.line,
        start: format_hhmm(note.start),
        end: format_hhmm(note.end),
        minutes: note.minutes,
    }
}

fn print_offer_human(report: &OfferReport) {
    let styler = Styler::detect();
    match &report.offer {
        Some(offer) => {
            println!("{}", offer.display.kicker);
            println!("{}", offer.display.prompt);
            println!("{}", styler.dim(&offer.display.hint));
        }
        None => println!("no offer"),
    }
}

fn print_sync_human(report: &SyncReport) {
    let styler = Styler::detect();
    println!("{}", styler.success_prefix(report.dry_run));
    let show_dates = report.days.len() > 1;
    let mut added = 0_usize;
    let mut pruned = 0_usize;
    let mut changed = 0_usize;
    for day in &report.days {
        added += day.added.len();
        pruned += day.pruned.len();
        if day.changed {
            changed += 1;
        }
        if !day.changed {
            continue;
        }
        if show_dates {
            println!("{}", styler.bold(&day.date));
        }
        for bullet in &day.added {
            let line = format!(
                "+ {} needs note · {}–{} · {}",
                bullet.at,
                bullet.start,
                bullet.end,
                format_minutes(bullet.minutes)
            );
            println!("{}", styler.green(&line));
        }
        for bullet in &day.pruned {
            let line = format!("− {} pruned ({})", bullet.at, bullet.reason);
            println!("{}", styler.dim(&line));
        }
    }
    if changed == 0 {
        println!("{}", styler.dim("no empty-bullet changes"));
        return;
    }
    println!(
        "{}",
        styler.dim(&format!(
            "{added} added · {pruned} pruned · {changed} day{}",
            if changed == 1 { "" } else { "s" }
        ))
    );
}

fn print_check_human(report: &CheckReport, is_range: bool) {
    let styler = Styler::detect();
    if is_range {
        for day in &report.days {
            if day.findings.is_empty() {
                continue;
            }
            println!("\n{}", styler.bold(&day.date));
            print_check_findings(day, &styler);
        }
        println!(
            "{} days · {} errors · {} warnings · {} movable",
            report.counts.days_checked,
            report.counts.errors,
            report.counts.warnings,
            report.counts.movable
        );
        return;
    }

    let Some(day) = report.days.first() else {
        println!("✓ Gap Notes check · no daily notes in this range");
        return;
    };
    let label = NaiveDate::parse_from_str(&day.date, "%Y-%m-%d")
        .map(|date| date.format("%a %b %-d").to_string())
        .unwrap_or_else(|_| day.date.clone());
    if day.findings.is_empty() {
        println!(
            "{}",
            styler.green(&format!(
                "✓ Gap Notes check · {label} · {} notes, all on their gaps",
                day.note_count
            ))
        );
        return;
    }
    println!("{}", styler.bold(&format!("Gap Notes check · {label}")));
    print_check_findings(day, &styler);
    print_check_summary(&report.counts, &styler);
}

fn print_check_findings(day: &CheckDay, styler: &Styler) {
    let today = bob_env::current_datetime().date();
    let is_today = NaiveDate::parse_from_str(&day.date, "%Y-%m-%d")
        .is_ok_and(|date| date == today);
    for finding in &day.findings {
        let marker = if finding.severity == "error" {
            styler.red("✗")
        } else {
            styler.yellow("!")
        };
        let where_at = finding
            .at
            .as_deref()
            .map(|at| styler.bold(at))
            .unwrap_or_else(|| format!("line {}", finding.line));
        if finding.text.is_empty() {
            println!("  {marker} {where_at}");
        } else {
            println!("  {marker} {where_at}  {}", finding.text);
        }
        if let Some(session) = &finding.session {
            let name = session.name.as_deref().unwrap_or("session");
            let mut detail =
                format!("covered by {name} {}–{}", session.start, session.end);
            if let Some(movement) = &finding.move_to {
                detail.push_str(&format!(
                    " → moves to {} · {}–{} · {}",
                    movement.at,
                    movement.start,
                    movement.end,
                    format_minutes(movement.minutes)
                ));
            }
            println!("      {}", styler.dim(&detail));
        } else {
            println!("      {}", styler.dim(&finding.message));
        }
        if let Some(fix) = &finding.fix {
            if is_today && finding.move_to.is_some() {
                println!(
                    "      {}   {}",
                    styler.cyan(fix),
                    styler.dim("· reconcile moves it on its next run")
                );
            } else {
                println!("      {}", styler.cyan(fix));
            }
        }
    }
}

fn print_check_summary(counts: &CheckCounts, styler: &Styler) {
    let summary = format!(
        "{} error{} · {} warning{} · {} movable",
        counts.errors,
        if counts.errors == 1 { "" } else { "s" },
        counts.warnings,
        if counts.warnings == 1 { "" } else { "s" },
        counts.movable
    );
    if counts.errors > 0 {
        println!("{}", styler.red(&format!("✗ {summary}")));
    } else {
        println!("{}", styler.green(&format!("✓ {summary}")));
    }
}

fn print_list_human(report: &ListReport) {
    let styler = Styler::detect();
    let day = serde_json::from_value::<Value>(report.day_span.clone()).ok();
    let total = day
        .as_ref()
        .and_then(|value| value.pointer("/gaps/minutes"))
        .and_then(Value::as_i64)
        .unwrap_or_default();
    let settled_count = day
        .as_ref()
        .and_then(|value| value.pointer("/gaps/count"))
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let has_open_gap = report
        .day_span
        .pointer("/live/kind")
        .and_then(Value::as_str)
        == Some("open_gap");
    let count = settled_count + if has_open_gap { 1 } else { 0 };
    let date = NaiveDate::parse_from_str(&report.date, "%Y-%m-%d").ok();
    let label = date.map_or_else(
        || report.date.clone(),
        |date| date.format("%a %b %-d").to_string(),
    );
    let mut heading = format!(
        "Gaps {} {} · {} in {} gaps",
        styler.separator(),
        label,
        format_minutes(total),
        count
    );
    if report.noteworthy > 0 {
        heading.push_str(&format!(
            " · ◦ {} of {} noted ({})",
            report.noted,
            report.noteworthy,
            format_minutes(report.noted_minutes)
        ));
    }
    println!("{}", styler.bold(&heading));
    if let Some((start, end, ribbon)) = render_ribbon(&report.day_span, &styler)
    {
        println!("{} {} {}", styler.dim(&start), ribbon, styler.dim(&end));
    }

    let mut hinted = false;
    for gap in &report.gaps {
        let marker = if gap.open {
            "┄"
        } else if gap.notes.is_empty() {
            "·"
        } else {
            "◦"
        };
        let range = format!("{}–{}", gap.start, gap.end);
        let minutes = format_minutes(gap.minutes);
        let detail = if gap.open && gap.notes.is_empty() {
            "open".to_string()
        } else if gap.notes.is_empty() {
            if gap.empty.is_some() {
                let teach = if !hinted {
                    hinted = true;
                    format!(
                        " · bob gaps note -a {} -- …",
                        compact_hhmm(&gap.start)
                    )
                } else {
                    String::new()
                };
                format!("needs note{teach}")
            } else if !hinted {
                hinted = true;
                format!("bob gaps note -a {} -- …", compact_hhmm(&gap.start))
            } else {
                String::new()
            }
        } else {
            gap.notes
                .iter()
                .map(|note| note.text.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        };
        println!(
            "  {} {}  {}  {}",
            marker,
            styler.dim(&style::pad_right(&range, 13)),
            styler.dim(&style::pad_right(&minutes, 7)),
            detail
        );
    }

    if !report.covered.is_empty()
        || !report.outside.is_empty()
        || !report.stale_empty.is_empty()
    {
        println!("\n{}", styler.dim("Not on a gap"));
        for note in &report.covered {
            let session = note.session_name.as_deref().unwrap_or("session");
            let hint = note
                .move_to
                .as_ref()
                .map(|movement| format!(" → {}", movement.at))
                .unwrap_or_default();
            println!(
                "  ◦ {} {} — covered by {}–{} {}{}",
                note.at,
                note.text,
                note.session_start,
                note.session_end,
                session,
                hint
            );
        }
        for note in &report.outside {
            println!(
                "  ◦ {} {} — {}",
                note.at,
                note.text,
                outside_reason(&note.reason)
            );
        }
        for bullet in &report.stale_empty {
            println!("  ◦ {} — stale ({})", bullet.at, bullet.reason);
        }
        println!(
            "  {}",
            styler.dim("bob gaps check explains and fixes these")
        );
    }
    for warning in &report.warnings {
        let line = warning
            .line
            .map_or_else(String::new, |line| format!(" line {line}"));
        println!("  {}{}: {}", styler.warning_prefix(), line, warning.message);
    }

    if let (Some(range), Some(by_note)) =
        (report.range.as_deref(), report.by_note.as_ref())
    {
        println!(
            "\n{}",
            styler.bold(&format!("Where the gaps went · {range}"))
        );
        print_insight_rows(by_note, &styler);
    }
}

fn render_ribbon(
    day_span: &Value,
    styler: &Styler,
) -> Option<(String, String, String)> {
    let start = day_span.pointer("/span/start")?.as_str()?.to_string();
    let end = day_span.pointer("/span/end")?.as_str()?.to_string();
    let start_min = parse_pin_or_24(&start)?;
    let end_min = parse_pin_or_24(&end)?;
    if end_min <= start_min {
        return None;
    }
    let segments = day_span.get("segments")?.as_array()?;
    let mut cells = Vec::new();
    let width = 48_i64;
    for index in 0..width {
        let from = start_min + (end_min - start_min) * index / width;
        let to = start_min + (end_min - start_min) * (index + 1) / width;
        let middle = from + (to - from) / 2;
        let noted_in_segments = segments.iter().any(|segment| {
            segment.get("notes").and_then(Value::as_array).is_some_and(
                |notes| {
                    notes.iter().any(|note| {
                        note.get("at")
                            .and_then(Value::as_str)
                            .and_then(parse_pin_or_24)
                            .is_some_and(|pin| from <= pin && pin < to)
                    })
                },
            )
        });
        let noted_in_live = day_span
            .pointer("/live/notes")
            .and_then(Value::as_array)
            .is_some_and(|notes| {
                notes.iter().any(|note| {
                    note.get("at")
                        .and_then(Value::as_str)
                        .and_then(parse_pin_or_24)
                        .is_some_and(|pin| from <= pin && pin < to)
                })
            });
        let noted = noted_in_segments || noted_in_live;
        let session = segments.iter().any(|segment| {
            segment.get("kind").and_then(Value::as_str) == Some("session")
                && segment
                    .get("start")
                    .and_then(Value::as_str)
                    .and_then(parse_pin_or_24)
                    .is_some_and(|at| at <= middle)
                && segment
                    .get("end")
                    .and_then(Value::as_str)
                    .and_then(parse_pin_or_24)
                    .is_some_and(|at| middle < at)
        });
        let glyph = if noted {
            styler.cyan("◦")
        } else if session {
            styler.green("█")
        } else {
            styler.dim("·")
        };
        cells.push(glyph);
    }
    Some((start, end, cells.join("")))
}

fn print_insight_rows(rows: &[GapNoteInsight], styler: &Styler) {
    for row in rows {
        println!(
            "  {}  {}  {}",
            style::pad_right(&row.phrase, 28),
            style::pad_right(&row.count.to_string(), 5),
            format_minutes(row.minutes)
        );
    }
    let _ = styler;
}

fn outside_reason(reason: &str) -> &'static str {
    match reason {
        "before_span" => "before the span",
        "after_span" => "after the span",
        "future" => "in the future",
        _ => "no timed span",
    }
}

fn compact_hhmm(text: &str) -> String {
    text.chars().filter(|ch| ch.is_ascii_digit()).collect()
}

fn parse_pin(text: &str) -> Result<u16, GapError> {
    parse_pin_named(text, "--at")
}

fn parse_move_pin(text: &str) -> Result<u16, GapError> {
    parse_pin_named(text, "--move-to")
}

fn parse_pin_named(text: &str, option: &str) -> Result<u16, GapError> {
    if text.len() != 4 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(GapError::new(
            "pin_invalid",
            format!("{option} expects a four-digit HHMM clock pin"),
        ));
    }
    day_span::interval::parse_hhmm(text)
        .and_then(|value| u16::try_from(value).ok())
        .ok_or_else(|| {
            GapError::new(
                "pin_invalid",
                format!("{option} must be a valid time from 0000 to 2359"),
            )
        })
}

fn parse_pin_or_24(text: &str) -> Option<i64> {
    if text == "24:00" {
        Some(1440)
    } else {
        day_span::interval::parse_hhmm(text)
    }
}

fn format_hhmm(minutes: i64) -> String {
    let minutes = minutes.clamp(0, 1440);
    if minutes == 1440 {
        return "24:00".to_string();
    }
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn format_minutes(minutes: i64) -> String {
    let minutes = minutes.max(0);
    let hours = minutes / 60;
    let rest = minutes % 60;
    if hours == 0 {
        format!("{rest}m")
    } else {
        format!("{hours}h {rest:02}m")
    }
}

fn now_minutes(now: NaiveDateTime) -> i64 {
    i64::from(now.hour()) * 60 + i64::from(now.minute())
}

fn print_json<T: Serialize>(value: &T) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => println!("{text}"),
        Err(error) => eprintln!("failed to encode JSON: {error}"),
    }
}

fn print_error(error: &GapError, command: &str, json_mode: bool) {
    if json_mode {
        print_json(&ErrorReport {
            schema_version: SCHEMA_VERSION,
            ok: false,
            error: ErrorDetails {
                code: error.code.clone(),
                message: error.message.clone(),
                hint: error.hint.clone(),
                nearest: error.nearest.clone(),
            },
        });
    } else {
        eprintln!("{command}: {}", error.message);
        if let Some(hint) = &error.hint {
            eprintln!("  {hint}");
        }
        if !error.nearest.is_empty() {
            eprintln!("  Nearby gaps: {}", error.nearest.join(", "));
        }
    }
}

fn print_clap_error(error: clap::Error, command: &str, json_mode: bool) {
    if json_mode {
        print_json(&ErrorReport {
            schema_version: SCHEMA_VERSION,
            ok: false,
            error: ErrorDetails {
                code: "usage".to_string(),
                message: error.to_string(),
                hint: None,
                nearest: Vec::new(),
            },
        });
    } else if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!(
            "{command}: failed to print command-line error: {print_error}"
        );
    }
}

fn asks_for_json(args: &[OsString]) -> bool {
    args.iter().enumerate().any(|(index, arg)| {
        let text = arg.to_string_lossy();
        text == "--format=json"
            || (text == "-f"
                && args.get(index + 1).is_some_and(|value| value == "json"))
    })
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

fn date_arg() -> Arg {
    Arg::new("date")
        .long("date")
        .short('D')
        .value_name("DAY")
        .help("Daily note: today, yesterday, YYYY-MM-DD, YYYYMMDD, or path")
}

fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .value_parser(["human", "json"])
        .default_value("human")
        .help("Output format: human or json")
}

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

fn range_arg() -> Arg {
    Arg::new("range")
        .long("range")
        .short('r')
        .value_name("RANGE")
        .help("Add phrase totals over a Stats range")
}

fn line_arg() -> Arg {
    Arg::new("line")
        .long("line")
        .short('l')
        .value_name("LINE")
        .value_parser(clap::value_parser!(usize))
        .required(true)
        .help("1-based ledger line whose start or late close may offer a note")
}

fn unnoted_arg() -> Arg {
    Arg::new("unnoted")
        .long("unnoted")
        .short('u')
        .action(ArgAction::SetTrue)
        .help("Keep unnoted gaps at or above the offer threshold")
}

fn at_arg() -> Arg {
    Arg::new("at")
        .long("at")
        .short('a')
        .value_name("HHMM")
        .help("Pin the note to this clock time")
}

fn move_to_arg() -> Arg {
    Arg::new("move-to")
        .long("move-to")
        .short('m')
        .value_name("HHMM")
        .requires("at")
        .conflicts_with("clear")
        .conflicts_with("text")
        .help("Move the note at --at to this pin")
}

fn clear_arg() -> Arg {
    Arg::new("clear")
        .long("clear")
        .short('c')
        .action(ArgAction::SetTrue)
        .requires("at")
        .conflicts_with("text")
        .conflicts_with("move-to")
        .help("Remove the note slice at --at")
}

fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .long("dry-run")
        .short('d')
        .action(ArgAction::SetTrue)
        .help("Preview the write without changing the daily note")
}

fn text_arg() -> Arg {
    Arg::new("text")
        .value_name("TEXT")
        .num_args(0..)
        .allow_hyphen_values(true)
        .last(true)
        .conflicts_with("clear")
        .help("One-line note text after --; multiple words are joined")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::env::TestEnvGuard;
    use std::ffi::OsStr;

    #[test]
    fn list_and_note_help_are_built_with_sorted_public_options() {
        let list = list_command();
        let check = check_command();
        let note = note_command();
        let offer = offer_command();
        let sync = sync_command();
        list.clone().debug_assert();
        check.clone().debug_assert();
        note.clone().debug_assert();
        offer.clone().debug_assert();
        sync.clone().debug_assert();
        assert_eq!(list.get_name(), LIST_NAME);
        assert_eq!(check.get_name(), CHECK_NAME);
        assert_eq!(note.get_name(), NOTE_NAME);
        assert_eq!(offer.get_name(), OFFER_NAME);
        assert_eq!(sync.get_name(), SYNC_NAME);
        assert!(list
            .get_arguments()
            .any(|arg| arg.get_long() == Some("range")));
        assert!(note.get_arguments().any(|arg| arg.get_short() == Some('a')));
        assert!(note
            .get_arguments()
            .any(|arg| arg.get_long() == Some("move-to")
                && arg.get_short() == Some('m')));
        assert!(check
            .get_arguments()
            .any(|arg| arg.get_long() == Some("range")));
        assert!(offer
            .get_arguments()
            .any(|arg| arg.get_short() == Some('l')));
        assert!(sync
            .get_arguments()
            .any(|arg| arg.get_long() == Some("dry-run")
                && arg.get_short() == Some('d')));
        assert!(sync
            .get_arguments()
            .any(|arg| arg.get_long() == Some("range")));
    }

    #[test]
    fn latest_unnoted_gap_includes_the_live_open_tail() {
        let day = day(
            "- [x] (**0800-0830** [t:: 30m])\n- [x] (**0900-0930** [t:: 30m])\n",
            10 * 60,
        );
        assert_eq!(latest_unnoted_gap(&day, None), Some(570));
    }

    #[test]
    fn explicit_pin_distinguishes_covered_future_and_outside() {
        let day = day(
            "- [x] (**0800-0830** [t:: 30m])\n- [x] (**0900-0930** [t:: 30m])\n",
            10 * 60,
        );
        assert_eq!(validate_pin(&day, 530, true, 600).unwrap().start, 510);
        assert_eq!(
            validate_pin(&day, 490, true, 600).unwrap_err().code,
            "gap_note_pin_covered"
        );
        assert_eq!(
            validate_pin(&day, 600, true, 600).unwrap_err().code,
            "gap_note_future"
        );
        assert_eq!(
            validate_pin(&day, 700, false, 0).unwrap_err().code,
            "gap_note_outside_span"
        );
    }

    #[test]
    fn note_command_requires_explicit_separator_before_free_text() {
        let matches = note_command()
            .try_get_matches_from([
                NOTE_NAME, "-a", "1415", "--", "lunch", "with", "Sam",
            ])
            .unwrap();
        let text = matches
            .get_many::<String>("text")
            .unwrap()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(text, "lunch with Sam");
    }

    #[test]
    fn dry_run_does_not_write_the_note() {
        let temp = tempfile::tempdir().unwrap();
        let relative = NoteSubject::day_path(
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
        );
        let path = temp.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "- [x] (**0800-0830** [t:: 30m])\n- [x] (**0900-0930** [t:: 30m])\n").unwrap();
        let before = fs::read_to_string(&path).unwrap();
        commit_note(&path, &before, "changed", true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    fn day(contents: &str, now: i64) -> DaySpan {
        let date = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let contents = format!("## Pomodoros\n\n{contents}");
        let rows = day_span::adapter::adapt_contents(&contents);
        day_span::compute::compute(
            &rows,
            &DaySpanPolicy::today(date, now, None),
        )
    }

    #[allow(dead_code)]
    fn set_now_for_test() -> TestEnvGuard {
        TestEnvGuard::set(&[(
            "BOB_NOW",
            Some(OsStr::new("2026-12-02 10:00:00")),
        )])
    }
}
