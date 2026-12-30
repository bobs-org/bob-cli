//! Named-Pomodoro ledger scanner and read-only `bob capture-pomodoros` CLI.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fmt, fs, io, iter,
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime, TimeZone, Timelike};
use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::{Serialize, Serializer};
use serde_json::{json, Value};

use super::{
    capture::{
        leading_spaces_or_tabs_len, line_spans, list_item_body,
        nearest_shallower_list_item_parent, session_clock, LineSpan,
        SessionClock,
    },
    capture_drawers, capture_language, capture_pomodoro_close,
    capture_pomodoros_agenda, config, env as bob_env, markdown, note_tasks,
    plan_budget, pomodoro, pomodoro_homes,
    pomodoro_themes::{Catalog as ThemeCatalog, ThemeRef},
    snooze::{self, when::SnoozeClock},
    style::{display_width, pad_right, Styler},
    walks,
};

const COMMAND_NAME: &str = "bob capture-pomodoros";
pub(crate) const POMODORO_NAME_USAGE: &str =
    "Pomodoro name must contain only A-Z, 0-9 or \
`& ' ( ) + , . / -` and must start with a letter or digit";

/// Bump only for a breaking change to the JSON object below; new optional
/// fields keep version 1.
const SCHEMA_VERSION: u32 = 1;

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let output_format = OutputFormat::from_matches(&matches);
    let request = CapturePomodorosRequest::from_matches(&matches);

    match list_capture_pomodoros(&request) {
        Ok(result) => {
            print_success(&result, output_format);
            0
        }
        Err(error) => print_error(error, output_format),
    }
}

fn print_clap_error(error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print() {
        // A closed pipe renders nothing: stay quiet instead of
        // reporting the failed render, but keep clap's own exit
        // code so a usage error never reports success.
        if print_error.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!(
                "{COMMAND_NAME}: failed to print command-line error: {print_error}"
            );
        }
    }
    exit_code
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("List today's Pomodoro ledger entries")
        .long_about(
            "List Pomodoro entries from today's Bob daily note.\n\n\
The command is read-only and reports Pomodoros in document order with stable \
refs, names, selector slugs, time ranges, current-session status, child \
link counts, and the current entry's numbered Task Link count for picker callers. \
It also reports max_task_link_count, the largest numbered Task Link lineup among \
open entries. Open entries are listed by default; use \
--all to include completed entries. A missing daily note or missing \
Pomodoros section returns a successful empty list with a warning.\n\n\
With --tasks, the top-level intentions is today's array of display strings; \
headline remains the first intention's display text, or null when the list is empty. Human output prints \
it as one bold line under the header when present. Both keys are omitted without --tasks. Each listed entry also carries its agenda payload: the entry \
role, naive start/end datetimes, clock classification, the retired-link count, session \
notes, the resolved Task Link lineup with operator numbers, clean titles, \
statuses, task-block lines, each task's Obsidian marks, event chips for links to today's Event Tasks, and \
ledger notes, and a derived homes object from those Task Links. When the day \
has an `## Events` section, the response also includes its calendar rows and \
timing hints. With --tasks, the top level also adds \
`snoozed: {rows, next_wake_at}` for today's Asleep, Due, and Blocked Snoozed \
tasks. Snoozed rows include resolved routes, target and zoned wake instant, \
state, and authored notes; they stay separate from Pomodoro lineups. Matching \
struck history adds optional `woke_at` and `snoozed_target` to resolved open \
task items. Every named entry carries its component ThemeRefs in `themes`. \
Each selectable entry with a non-empty slug also carries Bob's canonical \
`start_token` so clients can render its start hint without composing the grammar. \
Human output appends a dim home chip with its forecast or attributed dot \
after each entry name. Its optional plan_budget is computed from the saved \
daily note and the configured plan limits. When today's links exceed that \
limit, today_walk carries the same Today attention object bob walks reports; \
otherwise the key is omitted.",
        )
        .after_help(
            "Examples:\n  bob capture-pomodoros --format json\n  bob capture-pomodoros\n  bob capture-pomodoros --all\n  bob capture-pomodoros -f json\n  bob capture-pomodoros -b ~/bob -a -f json\n  bob capture-pomodoros -t -f json\n\nEnvironment:\n  BOB_DAY_FILE              Daily note override; otherwise <bob-dir>/YYYY/YYYYMMDD.md\n  BOB_DIR                   Bob vault root when --bob-dir is omitted\n  BOB_NOW                   Local datetime override for default daily-note selection",
        )
        .disable_help_flag(true)
        .arg(all_arg())
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(tasks_arg())
}

fn all_arg() -> Arg {
    Arg::new("all")
        .long("all")
        .short('a')
        .action(ArgAction::SetTrue)
        .help("Include completed Pomodoro entries")
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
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

fn tasks_arg() -> Arg {
    Arg::new("tasks")
        .long("tasks")
        .short('t')
        .action(ArgAction::SetTrue)
        .help(
            "Resolve each open entry's Task Links into tasks for agenda \
views (roles, operator numbers, task blocks)",
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Human,
    Json,
}

impl OutputFormat {
    fn from_matches(matches: &ArgMatches) -> Self {
        match matches
            .get_one::<String>("format")
            .map(String::as_str)
            .unwrap_or("human")
        {
            "json" => Self::Json,
            _ => Self::Human,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapturePomodorosRequest {
    bob_dir: PathBuf,
    include_all: bool,
    include_tasks: bool,
}

impl CapturePomodorosRequest {
    fn from_matches(matches: &ArgMatches) -> Self {
        Self {
            bob_dir: bob_dir_from_matches(matches),
            include_all: matches.get_flag("all"),
            include_tasks: matches.get_flag("tasks"),
        }
    }
}

fn bob_dir_from_matches(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct CapturePomodorosResult {
    ok: bool,
    schema_version: u32,
    day_file: String,
    relative_day_file: String,
    count: usize,
    max_task_link_count: usize,
    pomodoros: Vec<CapturePomodorosOutputEntry>,
    warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    day_span: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    headline: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    intentions: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    completed_summary: Option<capture_pomodoros_agenda::CompletedSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plan_budget: Option<CapturePomodorosPlanBudget>,
    /// The lit `t` family from `bob walks`, projected from the same meter as
    /// `plan_budget`. Absent when calm, unavailable, or not today.
    #[serde(skip_serializing_if = "Option::is_none")]
    today_walk: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    events: Option<capture_pomodoros_agenda::AgendaEvents>,
    #[serde(skip_serializing_if = "Option::is_none")]
    snoozed: Option<capture_pomodoros_agenda::AgendaSnoozed>,
}

/// Saved daily-plan budget for idle agenda clients. Capture's before/after
/// budget is mutation-specific, so the agenda exposes only the shared engine's
/// status and the current link meter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct CapturePomodorosPlanBudget {
    status: plan_budget::PlanStatus,
    links: plan_budget::PlanMeter,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct CapturePomodorosOutputEntry {
    #[serde(flatten)]
    entry: PomodoroEntry,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_token: Option<String>,
    themes: Vec<ThemeRef>,
    task_link_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<capture_pomodoros_agenda::AgendaRole>,
    #[serde(skip_serializing_if = "Option::is_none")]
    starts_at: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ends_at: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retired_link_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<Vec<capture_pomodoros_agenda::AgendaLine>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    items: Option<Vec<capture_pomodoros_agenda::AgendaItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    homes: Option<CapturePomodoroHomes>,
    #[serde(skip_serializing_if = "is_false")]
    off_clock: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    tracked: Option<bool>,
}

/// Capture-pomodoros adds the new clock field while `Homes` keeps its
/// deprecated `untracked` wire field for stats compatibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct CapturePomodoroHomes {
    #[serde(flatten)]
    homes: pomodoro_homes::Homes,
    #[serde(skip_serializing_if = "is_false")]
    off_clock: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn list_capture_pomodoros(
    request: &CapturePomodorosRequest,
) -> Result<CapturePomodorosResult, CapturePomodorosError> {
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let relative_day_file = relative_day_file(&day_file, &request.bob_dir);
    let mut warnings = Vec::new();
    let agenda_date = capture_pomodoros_agenda::agenda_date(&day_file);
    let now = bob_env::current_datetime();
    let empty_summary = || {
        request.include_tasks.then_some(
            capture_pomodoros_agenda::CompletedSummary {
                count: 0,
                minutes: 0,
                untracked_count: 0,
                off_clock: None,
            },
        )
    };
    let contents = match fs::read_to_string(&day_file) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            warnings.push(bounded_warning(format!(
                "Bob daily note does not exist: {}",
                day_file.display()
            )));
            let empty_scan = scan("");
            return Ok(CapturePomodorosResult {
                ok: true,
                schema_version: SCHEMA_VERSION,
                day_file: day_file.display().to_string(),
                relative_day_file,
                count: 0,
                max_task_link_count: 0,
                pomodoros: Vec::new(),
                warnings,
                date: request.include_tasks.then(|| agenda_date.to_string()),
                day_span: request.include_tasks.then(|| {
                    day_span_value(
                        "",
                        &empty_scan,
                        agenda_date,
                        now,
                        &BTreeMap::new(),
                        None,
                    )
                }),
                headline: request.include_tasks.then_some(None),
                intentions: request.include_tasks.then_some(Vec::new()),
                completed_summary: empty_summary(),
                plan_budget: None,
                today_walk: None,
                events: None,
                snoozed: request
                    .include_tasks
                    .then(capture_pomodoros_agenda::AgendaSnoozed::empty),
            });
        }
        Err(error) => {
            return Err(CapturePomodorosError::io(format!(
                "read daily note {}: {error}",
                day_file.display()
            )));
        }
    };

    let scan = scan(&contents);
    let theme_catalog = if scan.entries.iter().any(|entry| entry.name.is_some())
    {
        ThemeCatalog::load(&request.bob_dir, agenda_date, false).ok()
    } else {
        None
    };
    if !scan.has_section {
        warnings.push(bounded_warning(format!(
            "Bob daily note has no Pomodoros section: {}",
            day_file.display()
        )));
    }
    warnings.extend(scan.warnings.iter().cloned());
    let plan_config = if request.include_tasks {
        match config::load_plan_config(&config::config_path()) {
            Ok(config) => Some(config),
            Err(error) => {
                let message = match error {
                    config::ConfigError::Read(message)
                    | config::ConfigError::Invalid(message) => message,
                };
                warnings.push(bounded_warning(format!(
                    "plan budget unavailable: {message}"
                )));
                None
            }
        }
    } else {
        None
    };
    let plan_budget = if request.include_tasks && scan.has_section {
        plan_config.as_ref().map(|config| {
            let budget = plan_budget::off_clock::compute_for_saved_day(
                &request.bob_dir,
                &day_file,
                &contents,
                config,
            );
            CapturePomodorosPlanBudget {
                status: budget.status,
                links: budget.links,
            }
        })
    } else {
        None
    };
    let today_walk = plan_budget.as_ref().and_then(|budget| {
        walks::lit_today_json(&budget.links, &day_file, now.date())
    });
    let current_count = current_task_link_count(&contents, &scan.entries);
    let max_task_link_count = scan
        .entries
        .iter()
        .filter(|entry| entry.state == PomodoroState::Open)
        .map(|entry| task_link_count(&contents, entry))
        .max()
        .unwrap_or(0);
    let listed: Vec<PomodoroEntry> = scan
        .entries
        .iter()
        .filter(|entry| {
            request.include_all || entry.state == PomodoroState::Open
        })
        .cloned()
        .collect();
    let daily_path = PathBuf::from(&relative_day_file);
    let snooze_clock = request.include_tasks.then(snooze_clock);
    let mut agenda_notes = snooze_clock.map(|clock| {
        capture_pomodoros_agenda::AgendaNotes::new(
            &request.bob_dir,
            &day_file,
            &contents,
            clock.zone,
        )
    });
    let snoozed_view = match (agenda_notes.as_mut(), snooze_clock.as_ref()) {
        (Some(notes), Some(clock)) => {
            Some(notes.snoozed_view(&contents, &daily_path, agenda_date, clock))
        }
        _ => None,
    };
    let agenda = if request.include_tasks {
        let next_line = next_future_pomodoro(&scan).map(|entry| entry.line);
        Some(capture_pomodoros_agenda::agenda_entries(
            agenda_notes.as_mut().expect("agenda notes for --tasks"),
            &contents,
            &listed,
            next_line,
            agenda_date,
            &day_file,
            snoozed_view.as_ref(),
            snooze_clock.is_some_and(|clock| clock.date == agenda_date),
        ))
    } else {
        None
    };
    let events = agenda.as_deref().and_then(|entries| {
        capture_pomodoros_agenda::agenda_events_payload(
            &request.bob_dir,
            &contents,
            &listed,
            entries,
            agenda_date,
            bob_env::current_datetime(),
            &day_file,
        )
    });
    let snoozed = agenda_notes
        .as_mut()
        .zip(snooze_clock.as_ref())
        .zip(snoozed_view.as_ref())
        .map(|((notes, clock), view)| {
            notes.snoozed_payload(&contents, agenda_date, clock, view)
        });
    let completed_summary = request
        .include_tasks
        .then(|| completed_summary_for(&scan.entries, &contents));
    let mut homes_resolver = request.include_tasks.then(|| {
        pomodoro_homes::HomeResolver::new(pomodoro_homes::DiskHomeSource::new(
            &request.bob_dir,
        ))
    });
    let mut pomodoros = Vec::with_capacity(listed.len());
    for (position, entry) in listed.into_iter().enumerate() {
        let task_link_count = if entry.is_current {
            current_count
        } else {
            None
        };
        let agenda_entry =
            agenda.as_ref().and_then(|entries| entries.get(position));
        let homes = homes_resolver.as_mut().map(|resolver| {
            let homes = pomodoro_homes::attribute_ledger_entry(
                &contents,
                entry.line,
                entry.name.as_deref(),
                entry.state == PomodoroState::Completed,
                attributed_minutes(&entry, &contents),
                &daily_path,
                resolver,
            )
            .homes;
            let raw_line = contents
                .lines()
                .nth(entry.line.saturating_sub(1))
                .unwrap_or("");
            CapturePomodoroHomes {
                off_clock: matches!(
                    session_clock(raw_line),
                    SessionClock::OffClock { .. }
                ),
                homes,
            }
        });
        let themes = entry
            .name
            .as_deref()
            .and_then(|name| {
                theme_catalog
                    .as_ref()
                    .map(|catalog| catalog.theme_refs_for_name(name))
            })
            .unwrap_or_default();
        let (tracked, off_clock) = if request.include_tasks {
            let raw_line = contents
                .lines()
                .nth(entry.line.saturating_sub(1))
                .unwrap_or("");
            match session_clock(raw_line) {
                SessionClock::OffClock { .. } => (Some(false), true),
                _ => (None, false),
            }
        } else {
            (None, false)
        };
        pomodoros.push(CapturePomodorosOutputEntry {
            start_token: (entry.selectable && !entry.slug.is_empty())
                .then(|| capture_language::named_start_token(&entry.slug)),
            entry,
            themes,
            task_link_count,
            role: agenda_entry.map(|agenda| agenda.role),
            starts_at: agenda_entry.map(|agenda| agenda.starts_at.clone()),
            ends_at: agenda_entry.map(|agenda| agenda.ends_at.clone()),
            retired_link_count: agenda_entry
                .map(|agenda| agenda.retired_link_count),
            notes: agenda_entry.map(|agenda| agenda.notes.clone()),
            items: agenda_entry.map(|agenda| agenda.items.clone()),
            homes,
            tracked,
            off_clock,
        });
    }

    let day_span = request.include_tasks.then(|| {
        let hues_by_line = pomodoros
            .iter()
            .filter_map(|output| {
                let hue = output.homes.as_ref()?.homes.hue?;
                Some((output.entry.line, hue.name().to_string()))
            })
            .collect::<BTreeMap<_, _>>();
        day_span_value(
            &contents,
            &scan,
            agenda_date,
            now,
            &hues_by_line,
            Some((request.bob_dir.as_path(), day_file.as_path())),
        )
    });

    let subject = crate::native::intentions::NoteSubject::resolve(
        &agenda_date.format("%Y-%m-%d").to_string(),
        agenda_date,
    )
    .map(|info| info.subject)
    .unwrap_or(crate::native::intentions::NoteSubject::Day(agenda_date));
    let intentions: Vec<String> =
        crate::native::intentions::read(&contents, subject)
            .intentions
            .value
            .unwrap_or_default()
            .iter()
            .map(|value| crate::native::daily_headline::display_text(value))
            .collect();

    Ok(CapturePomodorosResult {
        ok: true,
        schema_version: SCHEMA_VERSION,
        day_file: day_file.display().to_string(),
        relative_day_file,
        count: pomodoros.len(),
        max_task_link_count,
        pomodoros,
        warnings,
        date: request.include_tasks.then(|| agenda_date.to_string()),
        day_span,
        headline: request.include_tasks.then(|| intentions.first().cloned()),
        intentions: request.include_tasks.then_some(intentions),
        completed_summary,
        plan_budget,
        today_walk,
        events,
        snoozed,
    })
}

/// Build the shared Gap Time block from the daily note and its existing
/// Pomodoro scan. `hues_by_line` is sourced from the agenda's already-resolved
/// home chips; closed rows intentionally keep a null hue on this lightweight
/// path. `start_now_context` is `Some((bob_dir, day_file))` only for the
/// `--tasks` agenda path, where today's open-gap block gains the additive
/// `start_now` projection; every other caller passes `None` to keep the
/// schema-1 block byte-identical.
#[allow(clippy::too_many_arguments)]
pub(crate) fn day_span_value(
    contents: &str,
    scan: &PomodoroScan,
    date: NaiveDate,
    now: NaiveDateTime,
    hues_by_line: &BTreeMap<usize, String>,
    start_now_context: Option<(&Path, &Path)>,
) -> Value {
    let is_today = date == now.date();
    let as_of = is_today.then(|| wall_rfc3339_now(now));
    let mut rows = crate::native::day_span::adapter::adapt_scan(contents, scan);
    for row in &mut rows {
        if let Some(hue) = hues_by_line.get(&row.line) {
            row.hue = Some(hue.clone());
        }
    }
    let policy = if is_today {
        crate::native::day_span::compute::DaySpanPolicy::today(
            date,
            i64::from(now.hour() * 60 + now.minute()),
            as_of.clone(),
        )
    } else {
        crate::native::day_span::compute::DaySpanPolicy::past(date)
    };
    let day = crate::native::day_span::compute::compute(&rows, &policy);
    let threshold = crate::native::gap_notes::threshold_minutes(
        crate::native::config::load_gaps_config(
            &crate::native::config::config_path(),
        )
        .unwrap_or_default()
        .note_prompt,
    );
    let notes =
        crate::native::gap_notes::join_contents(&day, contents, threshold);
    let start_now = start_now_context.and_then(|(bob_dir, day_file)| {
        let day_relative = day_file
            .strip_prefix(bob_dir)
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|_| day_file.to_path_buf());
        crate::native::day_span::start_now::start_now_value(
            contents,
            scan,
            date,
            now,
            bob_dir,
            &day_relative,
            &rows,
            &day,
        )
    });
    crate::native::day_span::schema::to_json_value_with_notes(
        &day,
        as_of.as_deref(),
        is_today,
        notes.as_ref(),
        start_now.as_ref(),
    )
}

fn wall_rfc3339<Tz>(zone: Tz, wall: NaiveDateTime) -> Option<String>
where
    Tz: TimeZone,
    Tz::Offset: fmt::Display,
{
    match zone.from_local_datetime(&wall) {
        chrono::LocalResult::Single(value) => Some(value.to_rfc3339()),
        chrono::LocalResult::Ambiguous(first, second) => Some(
            if first.timestamp() <= second.timestamp() {
                first
            } else {
                second
            }
            .to_rfc3339(),
        ),
        chrono::LocalResult::None => None,
    }
}

fn wall_rfc3339_now(wall: NaiveDateTime) -> String {
    if let Some(zone) =
        bob_env::configured_timezone().or_else(snooze::host_timezone)
    {
        return wall_rfc3339(zone, wall)
            .unwrap_or_else(|| wall.and_utc().to_rfc3339());
    }
    wall_rfc3339(chrono::Local, wall)
        .unwrap_or_else(|| wall.and_utc().to_rfc3339())
}

fn snooze_clock() -> SnoozeClock {
    let wall = bob_env::current_datetime();
    let zone = bob_env::configured_timezone()
        .or_else(snooze::host_timezone)
        .unwrap_or(chrono_tz::UTC);
    SnoozeClock {
        date: wall.date(),
        now_minutes: u16::try_from(wall.hour() * 60 + wall.minute())
            .unwrap_or(u16::MAX),
        zone,
    }
}

fn attributed_minutes(entry: &PomodoroEntry, contents: &str) -> Option<u32> {
    if entry.state != PomodoroState::Completed {
        return None;
    }
    let raw_line = entry
        .line
        .checked_sub(1)
        .and_then(|index| contents.lines().nth(index))
        .unwrap_or("");
    match session_clock(raw_line) {
        SessionClock::Worked { minutes }
        | SessionClock::OffClock { minutes, .. } => u32::try_from(minutes).ok(),
        SessionClock::Placeholder => None,
    }
}

pub(crate) fn completed_summary_for(
    entries: &[PomodoroEntry],
    contents: &str,
) -> capture_pomodoros_agenda::CompletedSummary {
    let ledger_lines: Vec<&str> = contents.lines().collect();
    let mut count = 0;
    let mut minutes = 0;
    let mut untracked_count = 0;
    let mut off_clock_count = 0;
    let mut off_clock_minutes = 0;
    for entry in entries {
        if entry.state != PomodoroState::Completed {
            continue;
        }
        let raw_line = entry
            .line
            .checked_sub(1)
            .and_then(|index| ledger_lines.get(index).copied())
            .unwrap_or("");
        match session_clock(raw_line) {
            SessionClock::OffClock { minutes, .. } => {
                untracked_count += 1;
                off_clock_count += 1;
                off_clock_minutes += minutes;
            }
            SessionClock::Worked { minutes: duration } => {
                count += 1;
                minutes += duration;
            }
            SessionClock::Placeholder => {
                count += 1;
            }
        }
    }
    capture_pomodoros_agenda::CompletedSummary {
        count,
        minutes,
        untracked_count,
        off_clock: (off_clock_count > 0).then_some(
            capture_pomodoros_agenda::OffClockSummary {
                count: off_clock_count,
                minutes: off_clock_minutes,
            },
        ),
    }
}

fn current_task_link_count(
    contents: &str,
    entries: &[PomodoroEntry],
) -> Option<usize> {
    let current = entries.iter().find(|entry| entry.is_current)?;
    Some(task_link_count(contents, current))
}

fn task_link_count(contents: &str, entry: &PomodoroEntry) -> usize {
    let running = capture_pomodoro_close::RunningPomodoro {
        line: entry.line,
        name: entry.name.clone(),
        time_range: entry.time_range.clone().unwrap_or_default(),
    };
    capture_pomodoro_close::number_task_links(contents, &running).len()
}

pub(crate) fn relative_day_file(day_file: &Path, bob_dir: &Path) -> String {
    day_file
        .strip_prefix(bob_dir)
        .unwrap_or(day_file)
        .display()
        .to_string()
}

pub(crate) fn bounded_warning(message: String) -> String {
    const LIMIT: usize = 300;
    if message.chars().count() <= LIMIT {
        return message;
    }
    let mut truncated = message.chars().take(LIMIT - 3).collect::<String>();
    truncated.push_str("...");
    truncated
}

pub(crate) fn canonicalize_pomodoro_name(raw: &str) -> Option<String> {
    let name = capture_language::normalize_task_text(raw).to_ascii_uppercase();
    capture_drawers::is_pomodoro_name(&name).then_some(name)
}

/// Canonical name for a decoded exact-name literal (`#"NAME"`): collapse
/// whitespace, uppercase, and validate with [`is_pomodoro_name`]. `None`
/// when the literal names nothing valid.
pub(crate) fn canonicalize_exact_name(decoded: &str) -> Option<String> {
    capture_language::canonicalize_exact_name(decoded)
}

/// Resolve a capture name: slug-then-prefix for plain selectors, key
/// equality for `#"…"` literal canonicals (which the lexer already
/// canonicalized).
pub(crate) fn select_capture_name<'a>(
    scan: &'a PomodoroScan,
    name: &str,
    is_literal: bool,
) -> NamedSelection<'a> {
    if is_literal {
        match canonicalize_exact_name(name) {
            Some(canonical) => select_named_literal(scan, &canonical),
            // Unreachable through the lexer (it validates literals), but
            // never refuse worse than the slug path does.
            None => select_named(scan, name),
        }
    } else {
        select_named(scan, name)
    }
}

/// Resolve a decoded exact-name literal by **key equality**, never by slug
/// or prefix: `SASE V18` and `SASE-V18` stay distinct, and `#"BOB"` never
/// prefix-matches an open `BOB BUILD`. An open entry with an equal key is
/// `Found`; else a completed entry with an equal key is `CompletedOnly`
/// (create a new entry with that entry's spelling); else `Missing` (create
/// with the literal's canonical name).
pub(crate) fn select_named_literal<'a>(
    scan: &'a PomodoroScan,
    canonical: &str,
) -> NamedSelection<'a> {
    let found = scan.entries.iter().find(|entry| {
        entry.state == PomodoroState::Open
            && entry.selectable
            && entry.name.as_deref().is_some_and(|name| {
                canonicalize_pomodoro_name(name).as_deref() == Some(canonical)
            })
    });
    if let Some(entry) = found {
        return NamedSelection::Found(entry);
    }
    let completed = scan.entries.iter().find(|entry| {
        entry.state == PomodoroState::Completed
            && entry.selectable
            && entry.name.as_deref().is_some_and(|name| {
                canonicalize_pomodoro_name(name).as_deref() == Some(canonical)
            })
    });
    if let Some(entry) = completed {
        return NamedSelection::CompletedOnly(entry);
    }
    NamedSelection::Missing { suggestion: None }
}

pub(crate) fn format_named_placeholder_line(name: &str) -> String {
    format!("- [ ] () — {name}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PomodoroScan {
    pub(crate) has_section: bool,
    pub(crate) entries: Vec<PomodoroEntry>,
    pub(crate) warnings: Vec<String>,
}

/// The source selected by the shared "current Pomodoro" rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CurrentPomodoro {
    Running(usize),
    NextUp(usize),
    Ambiguous,
    Missing,
}

/// Resolve the running Pomodoro, or the next planned placeholder when no
/// session is running. Both capture execution and completion use this so
/// their implied source stays in sync.
pub(crate) fn current_pomodoro(scan: &PomodoroScan) -> CurrentPomodoro {
    let timed_open: Vec<usize> = scan
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry.state == PomodoroState::Open && entry.time_range.is_some()
        })
        .map(|(index, _)| index)
        .collect();
    match timed_open.as_slice() {
        [index] => CurrentPomodoro::Running(*index),
        [_, _, ..] => CurrentPomodoro::Ambiguous,
        [] => next_future_pomodoro(scan)
            .and_then(|next| {
                scan.entries.iter().position(|entry| {
                    entry.line == next.line
                        && entry.name == next.name
                        && entry.state == next.state
                })
            })
            .map_or(CurrentPomodoro::Missing, CurrentPomodoro::NextUp),
    }
}

impl PomodoroScan {
    /// Resolve a Pomodoro ref whose line component is one-based.
    pub(crate) fn by_ref(
        &self,
        pomodoro_ref: &PomodoroRef,
    ) -> PomodoroRefLookup<'_> {
        if pomodoro_ref.line > 0
            && let Some(entry) = self
                .entries
                .iter()
                .find(|entry| entry.line == pomodoro_ref.line)
            && entry.pomodoro_ref.digest == pomodoro_ref.digest
        {
            return PomodoroRefLookup::Found(entry);
        }

        let mut matches = self
            .entries
            .iter()
            .filter(|entry| entry.pomodoro_ref.digest == pomodoro_ref.digest);
        match (matches.next(), matches.next()) {
            (Some(entry), None) => PomodoroRefLookup::Found(entry),
            (None, _) => PomodoroRefLookup::Stale,
            (Some(_), Some(_)) => PomodoroRefLookup::Ambiguous,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PomodoroRefLookup<'a> {
    Found(&'a PomodoroEntry),
    Stale,
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PomodoroEntry {
    #[serde(rename = "ref")]
    pub(crate) pomodoro_ref: PomodoroRef,
    pub(crate) line: usize,
    pub(crate) state: PomodoroState,
    pub(crate) status_symbol: char,
    pub(crate) name: Option<String>,
    pub(crate) slug: String,
    pub(crate) selectable: bool,
    pub(crate) time_range: Option<String>,
    pub(crate) placeholder: bool,
    pub(crate) is_current: bool,
    pub(crate) child_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PomodoroRef {
    pub(crate) line: usize,
    pub(crate) digest: String,
}

impl PomodoroRef {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let (line, digest) = value.split_once(':')?;
        let line = line.parse::<usize>().ok().filter(|line| *line > 0)?;
        let valid_digest = digest.len() == 8
            && digest.bytes().all(|byte| {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            });
        valid_digest.then(|| Self {
            line,
            digest: digest.to_string(),
        })
    }
}

impl fmt::Display for PomodoroRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.line, self.digest)
    }
}

impl Serialize for PomodoroRef {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PomodoroState {
    Open,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NamedSelection<'a> {
    Found(&'a PomodoroEntry),
    CompletedOnly(&'a PomodoroEntry),
    Missing {
        suggestion: Option<&'a PomodoroEntry>,
    },
}

pub(crate) fn scan(contents: &str) -> PomodoroScan {
    let lines = line_spans(contents);
    let line_text = lines.iter().map(|line| line.text).collect::<Vec<_>>();
    let Some(section) = pomodoro::pomodoros_section_range(&line_text) else {
        return PomodoroScan {
            has_section: false,
            entries: Vec::new(),
            warnings: Vec::new(),
        };
    };
    let fenced = markdown::fenced_lines(&line_text, section.clone());
    let mut entries = Vec::new();

    for index in section.clone() {
        if fenced.contains(&index) {
            continue;
        }
        let line = lines[index].text;
        if leading_spaces_or_tabs_len(line) > 0 {
            continue;
        }
        let Some((state, status_symbol, body)) = parse_ledger_task(line) else {
            continue;
        };
        let parts = parse_entry_body(body);
        let slug = parts
            .name
            .as_deref()
            .map(capture_language::selector_slug)
            .unwrap_or_default();
        let selectable = parts.name.is_some()
            && capture_language::is_pomodoro_selector_component(&slug);
        entries.push(PomodoroEntry {
            pomodoro_ref: PomodoroRef {
                line: index + 1,
                digest: note_tasks::line_digest(line),
            },
            line: index + 1,
            state,
            status_symbol,
            name: parts.name,
            slug,
            selectable,
            time_range: parts.time_range,
            placeholder: parts.placeholder,
            is_current: false,
            child_count: direct_child_count(
                &lines,
                index,
                section.end,
                &fenced,
            ),
        });
    }

    let timed_open = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry.state == PomodoroState::Open && entry.time_range.is_some()
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let mut warnings = Vec::new();
    if timed_open.len() == 1 {
        entries[timed_open[0]].is_current = true;
    } else if timed_open.len() > 1 {
        warnings.push(
            "Bob daily note has multiple open timed Pomodoros".to_string(),
        );
    }

    PomodoroScan {
        has_section: true,
        entries,
        warnings,
    }
}

/// The next future Pomodoro in document order: the first entry the scan
/// reports as open, a placeholder, and untimed. This rule selects the
/// unnamed link start's target and the `x` diagnostic's "next up" entry.
/// Whole-item unnamed `=` starts use [`crate::native::capture::unnamed_start_target`],
/// which prefers a MEET whose event run occupies the start block.
pub(crate) fn next_future_pomodoro(
    scan: &PomodoroScan,
) -> Option<&PomodoroEntry> {
    scan.entries.iter().find(|entry| {
        entry.state == PomodoroState::Open
            && entry.placeholder
            && entry.time_range.is_none()
    })
}

pub(crate) fn select_named<'a>(
    scan: &'a PomodoroScan,
    selector: &str,
) -> NamedSelection<'a> {
    let open = scan
        .entries
        .iter()
        .filter(|entry| entry.state == PomodoroState::Open && entry.selectable)
        .collect::<Vec<_>>();
    if let Some(entry) = select_by_slug(&open, selector) {
        return NamedSelection::Found(entry);
    }

    let completed = scan
        .entries
        .iter()
        .filter(|entry| {
            entry.state == PomodoroState::Completed && entry.selectable
        })
        .collect::<Vec<_>>();
    if let Some(entry) = select_by_slug(&completed, selector) {
        return NamedSelection::CompletedOnly(entry);
    }

    let requested = capture_language::selector_slug(selector);
    let suggestion = if requested.is_empty() {
        None
    } else {
        let mut close = open.into_iter().filter(|entry| {
            note_tasks::bounded_levenshtein(&requested, &entry.slug, 2)
                .is_some()
        });
        match (close.next(), close.next()) {
            (Some(entry), None) => Some(entry),
            _ => None,
        }
    };
    NamedSelection::Missing { suggestion }
}

/// Canonical name for a future Pomodoro `bob capture` would create for
/// `selector`, if that selector is valid and today's ledger can uniquely
/// place the new entry. `None` when an open exact/prefix name would win,
/// the name is empty or invalid, the Pomodoros section is missing, or
/// multiple open timed Pomodoros make the insertion anchor ambiguous.
pub(crate) fn named_creation_name(
    scan: &PomodoroScan,
    selector: &str,
) -> Option<String> {
    if selector.is_empty() {
        return None;
    }
    let name = canonicalize_pomodoro_name(selector)?;
    if !scan.has_section {
        return None;
    }
    let timed_open = scan
        .entries
        .iter()
        .filter(|entry| {
            entry.state == PomodoroState::Open && entry.time_range.is_some()
        })
        .count();
    if timed_open > 1 {
        return None;
    }
    match select_named(scan, selector) {
        NamedSelection::Found(_) => None,
        NamedSelection::CompletedOnly(entry) => {
            Some(entry.name.clone().unwrap_or(name))
        }
        NamedSelection::Missing { .. } => Some(name),
    }
}

fn select_by_slug<'a>(
    entries: &[&'a PomodoroEntry],
    selector: &str,
) -> Option<&'a PomodoroEntry> {
    let needle = capture_language::selector_slug(selector);
    if needle.is_empty() {
        return None;
    }
    entries
        .iter()
        .copied()
        .find(|entry| entry.slug == needle)
        .or_else(|| {
            entries
                .iter()
                .copied()
                .find(|entry| entry.slug.starts_with(&needle))
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedEntryBody {
    name: Option<String>,
    time_range: Option<String>,
    placeholder: bool,
}

fn parse_entry_body(body: &str) -> ParsedEntryBody {
    let range = leading_range(body);
    let name = range
        .range_len
        .and_then(|range_len| parse_name_tail(&body[range_len..]));
    ParsedEntryBody {
        name,
        time_range: range.time_range,
        placeholder: range.placeholder,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LeadingRange {
    range_len: Option<usize>,
    time_range: Option<String>,
    placeholder: bool,
}

fn leading_range(body: &str) -> LeadingRange {
    if let Some(range_len) = placeholder_range_len(body) {
        return LeadingRange {
            range_len: Some(range_len),
            time_range: None,
            placeholder: true,
        };
    }

    if let Some((raw_range, start, end)) = pomodoro::task_time_range(body)
        && body.starts_with(raw_range)
    {
        return LeadingRange {
            range_len: Some(raw_range.len()),
            time_range: Some(format!("{start}-{end}")),
            placeholder: false,
        };
    }

    LeadingRange {
        range_len: None,
        time_range: None,
        placeholder: false,
    }
}

fn placeholder_range_len(body: &str) -> Option<usize> {
    let rest = body.strip_prefix('(')?;
    let whitespace_len = rest
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    rest[whitespace_len..]
        .strip_prefix(')')
        .map(|_| '('.len_utf8() + whitespace_len + ')'.len_utf8())
}

pub(crate) fn parse_name_tail(remaining_body: &str) -> Option<String> {
    let trimmed = remaining_body.trim_start_matches([' ', '\t']);
    let rest = trimmed.strip_prefix('—')?;
    let name = rest.trim_start_matches([' ', '\t']).trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Strip a parsed em-dash name tail from a physical Pomodoro line.
pub(crate) fn without_name_tail(line: &str) -> &str {
    let Some((_, _, body)) = parse_ledger_task(line) else {
        return line;
    };
    let Some(range_len) = leading_range(body).range_len else {
        return line;
    };
    let remaining = &body[range_len..];
    if parse_name_tail(remaining).is_none() {
        return line;
    }
    line.strip_suffix(remaining).unwrap_or(line)
}

/// Rewrite a physical Pomodoro line's em-dash name tail to `name`.
pub(crate) fn with_name_tail(line: &str, name: &str) -> String {
    format!(
        "{} — {name}",
        without_name_tail(line).trim_end_matches([' ', '\t'])
    )
}

fn parse_ledger_task(line: &str) -> Option<(PomodoroState, char, &str)> {
    let status_symbol = checkbox_status_symbol(line)?;
    if let Some(body) = pomodoro::completed_ledger_task(line) {
        return Some((PomodoroState::Completed, status_symbol, body));
    }
    pomodoro::open_ledger_task(line)
        .map(|body| (PomodoroState::Open, status_symbol, body))
}

fn checkbox_status_symbol(line: &str) -> Option<char> {
    let rest = line.strip_prefix("- [")?;
    let mut chars = rest.chars();
    let status_symbol = chars.next()?;
    let after_status = &rest[status_symbol.len_utf8()..];
    after_status.strip_prefix(']')?;
    Some(status_symbol)
}

/// Block extent for a Pomodoro headline: the headline plus every
/// following line up to, but not including, the first non-blank
/// zero-indent line or `section_end`. Trailing blank lines are trimmed.
/// This shares its boundary walk with [`direct_child_count`] but keeps
/// fenced lines and interior blanks verbatim, since blocks render exact
/// bytes. `headline_index` and `section_end` are 0-based line indices.
pub(crate) fn pomodoro_block_range(
    lines: &[&str],
    headline_index: usize,
    section_end: usize,
) -> std::ops::Range<usize> {
    let mut end = headline_index + 1;
    while end < section_end && end < lines.len() {
        let line = lines[end];
        if !line.trim().is_empty() && leading_spaces_or_tabs_len(line) == 0 {
            break;
        }
        end += 1;
    }
    while end > headline_index + 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    headline_index..end
}

fn direct_child_count(
    lines: &[LineSpan<'_>],
    parent_index: usize,
    section_end: usize,
    fenced: &BTreeSet<usize>,
) -> usize {
    let mut count = 0;
    for index in parent_index + 1..section_end {
        let line = lines[index].text;
        if !line.trim().is_empty() && leading_spaces_or_tabs_len(line) == 0 {
            break;
        }
        if fenced.contains(&index) {
            continue;
        }
        if list_item_body(line).is_some()
            && nearest_shallower_list_item_parent(lines, index)
                == Some(parent_index)
        {
            count += 1;
        }
    }
    count
}

fn print_success(result: &CapturePomodorosResult, output_format: OutputFormat) {
    match output_format {
        OutputFormat::Human => print_human_success(result),
        OutputFormat::Json => println!("{}", success_json(result)),
    }
}

fn print_human_success(result: &CapturePomodorosResult) {
    let styler = Styler::detect();
    print!("{}", human_success(result, &styler));
}

fn human_success(result: &CapturePomodorosResult, styler: &Styler) -> String {
    let mut header = format!(
        "Capture Pomodoros {} {}",
        styler.separator(),
        styler.cyan(&result.relative_day_file)
    );
    if let (Some(date), Some(summary)) =
        (result.date.as_deref(), result.completed_summary.as_ref())
    {
        header.push_str(&format!(
            " {} {} {} {}",
            styler.separator(),
            agenda_day_label(date),
            styler.separator(),
            styler.dim(&format!(
                "{} done ({})",
                summary.count,
                agenda_minutes_label(summary.minutes)
            )),
        ));
    }
    let mut output = format!("{header}\n");
    if let Some(Some(headline)) = &result.headline {
        output.push_str(&format!("{}\n", styler.bold(headline)));
    }
    if let Some(day_span) = &result.day_span {
        output.push_str(&human_day_span_line(day_span, styler));
    }
    output.push('\n');

    for warning in &result.warnings {
        output.push_str(&format!(
            "  {} {} {}\n",
            styler.warning_prefix(),
            styler.separator(),
            warning
        ));
    }
    if !result.warnings.is_empty() {
        output.push('\n');
    }

    if let Some(events) = result.events.as_ref() {
        output.push_str(&human_events_block(events, styler));
    }

    if result.pomodoros.is_empty() {
        output.push_str("  No Pomodoros found.\n");
    } else if result.date.is_some() {
        for item in &result.pomodoros {
            output.push_str(&human_agenda_entry(item, styler));
        }
    } else {
        let name_width = result
            .pomodoros
            .iter()
            .map(|output| {
                display_width(output.entry.name.as_deref().unwrap_or("unnamed"))
            })
            .max()
            .unwrap_or(0);
        let slug_width = result
            .pomodoros
            .iter()
            .map(|output| display_width(slug_label(&output.entry)))
            .max()
            .unwrap_or(0);
        let time_width = result
            .pomodoros
            .iter()
            .map(|output| display_width(time_label(&output.entry)))
            .max()
            .unwrap_or(0);

        for item in &result.pomodoros {
            let entry = &item.entry;
            let raw_name = entry.name.as_deref().unwrap_or("unnamed");
            let name = if entry.name.is_some() && entry.selectable {
                styler.cyan(&pad_right(raw_name, name_width))
            } else {
                styler.dim(&pad_right(raw_name, name_width))
            };
            let slug = styler.dim(&pad_right(slug_label(entry), slug_width));
            let time = pad_right(time_label(entry), time_width);
            let badges = entry_badges(entry).join(" ");
            output.push_str(&format!("  {name}  {slug}  {time}  {badges}\n"));
        }
    }

    output.push('\n');
    output.push_str(&format!(
        "{} {}\n",
        result.count,
        plural(result.count, "Pomodoro", "Pomodoros")
    ));
    output
}

fn agenda_day_label(date: &str) -> String {
    match chrono::NaiveDate::parse_from_str(date, "%F") {
        Ok(day) => day.format("%a %F").to_string(),
        Err(_) => date.to_string(),
    }
}

fn agenda_minutes_label(minutes: u64) -> String {
    if minutes >= 60 {
        format!("{}h {}m", minutes / 60, minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RibbonCell {
    Gap,
    Worked,
    OffClock,
    Open,
    Noted,
}

const DAY_RIBBON_CELLS: usize = 28;

fn human_day_span_line(day_span: &Value, styler: &Styler) -> String {
    let display = day_span.get("display").unwrap_or(&Value::Null);
    let Some(span) = day_span.get("span").filter(|span| !span.is_null()) else {
        let summary = display
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("No timed Pomodoros for this day.");
        return format!("  {}\n", styler.dim(summary));
    };
    let Some(start) = span.get("start").and_then(Value::as_str) else {
        return String::new();
    };
    let Some(end) = span.get("end").and_then(Value::as_str) else {
        return String::new();
    };
    let Some(start_minutes) = clock_minutes(start) else {
        return String::new();
    };
    let Some(end_minutes) = clock_minutes(end) else {
        return String::new();
    };

    let live = day_span.get("live").filter(|live| live.is_object());
    let live_kind = live
        .and_then(|live| live.get("kind"))
        .and_then(Value::as_str);
    let now_label = day_span
        .get("as_of")
        .and_then(Value::as_str)
        .and_then(|as_of| as_of.split_once('T').map(|(_, time)| time))
        .and_then(|time| time.get(..5));
    let visual_end = if live_kind == Some("open_gap") {
        now_label
            .and_then(clock_minutes)
            .unwrap_or(end_minutes)
            .max(end_minutes)
    } else {
        end_minutes
    };
    let total = visual_end - start_minutes;
    if total <= 0 {
        return String::new();
    }

    let mut cells = [RibbonCell::Gap; DAY_RIBBON_CELLS];
    if let Some(segments) = day_span.get("segments").and_then(Value::as_array) {
        for segment in segments {
            let Some(kind) = segment.get("kind").and_then(Value::as_str) else {
                continue;
            };
            let Some(segment_start) = segment
                .get("start")
                .and_then(Value::as_str)
                .and_then(clock_minutes)
            else {
                continue;
            };
            let Some(segment_end) = segment
                .get("end")
                .and_then(Value::as_str)
                .and_then(clock_minutes)
            else {
                continue;
            };
            let glyph = match kind {
                "gap" => RibbonCell::Gap,
                "session" => match segment.get("clock").and_then(Value::as_str)
                {
                    Some("off_clock") => RibbonCell::OffClock,
                    _ => RibbonCell::Worked,
                },
                _ => continue,
            };
            fill_ribbon_cells(
                &mut cells,
                glyph,
                segment_start,
                segment_end,
                start_minutes,
                total,
            );
        }
    }
    if live_kind == Some("open_gap") {
        fill_ribbon_cells(
            &mut cells,
            RibbonCell::Open,
            end_minutes,
            visual_end,
            start_minutes,
            total,
        );
    }
    overlay_note_rings(&mut cells, day_span, start_minutes, total);

    let mut ribbon = String::new();
    let mut index = 0;
    while index < cells.len() {
        let cell = cells[index];
        let mut end_index = index + 1;
        while end_index < cells.len() && cells[end_index] == cell {
            end_index += 1;
        }
        let text: String = std::iter::repeat_n(
            match cell {
                RibbonCell::Gap => '·',
                RibbonCell::Worked => '█',
                RibbonCell::OffClock => '▒',
                RibbonCell::Open => '┄',
                RibbonCell::Noted => '◦',
            },
            end_index - index,
        )
        .collect();
        ribbon.push_str(&match cell {
            RibbonCell::Worked => styler.green(&text),
            RibbonCell::OffClock => styler.blue(&text),
            RibbonCell::Gap | RibbonCell::Open | RibbonCell::Noted => {
                styler.dim(&text)
            }
        });
        index = end_index;
    }
    if live.is_some() {
        ribbon.push_str(&styler.cyan("│"));
    }

    let span_display =
        display.get("span").and_then(Value::as_str).unwrap_or("–");
    let coverage = display
        .get("coverage")
        .and_then(Value::as_str)
        .unwrap_or("–");
    let gaps = display.get("gaps").and_then(Value::as_str).unwrap_or("–");
    let mut line = format!(
        "  {start} {ribbon} {end} · span {span_display} · {coverage} tracked · {gaps} gaps"
    );
    match live_kind {
        Some("open_gap") => {
            let open =
                display.get("open").and_then(Value::as_str).unwrap_or("–");
            if let Some(now) = now_label {
                line.push_str(&format!(" · ┄ {open} open · so far {now}"));
            } else {
                line.push_str(&format!(" · ┄ {open} open"));
            }
        }
        Some("running") => {
            let running =
                display.get("open").and_then(Value::as_str).unwrap_or("–");
            if let Some(now) = now_label {
                line.push_str(&format!(" · running {running} · so far {now}"));
            } else {
                line.push_str(&format!(" · running {running}"));
            }
        }
        _ => {}
    }
    if day_span.get("quality").and_then(Value::as_str) == Some("partial") {
        line.push_str(" · ◆");
    }
    line.push('\n');
    line
}

fn clock_minutes(value: &str) -> Option<i64> {
    let (hour, minute) = value.split_once(':')?;
    let hour = hour.parse::<i64>().ok()?;
    let minute = minute.parse::<i64>().ok()?;
    (hour <= 24 && minute < 60).then_some(hour * 60 + minute)
}

fn overlay_note_rings(
    cells: &mut [RibbonCell],
    day_span: &Value,
    span_start: i64,
    total: i64,
) {
    if total <= 0 || cells.is_empty() {
        return;
    }
    let mut mids = Vec::new();
    if let Some(segments) = day_span.get("segments").and_then(Value::as_array) {
        for segment in segments {
            collect_note_midpoints(segment.get("notes"), &mut mids);
        }
    }
    if let Some(live) = day_span.get("live") {
        collect_note_midpoints(live.get("notes"), &mut mids);
    }
    let width = cells.len() as i64;
    for mid in mids {
        let offset = (mid - span_start).clamp(0, total);
        let index = if offset >= total {
            cells.len() - 1
        } else {
            ((offset * width) / total).clamp(0, width - 1) as usize
        };
        if matches!(
            cells[index],
            RibbonCell::Gap | RibbonCell::Open | RibbonCell::Noted
        ) {
            cells[index] = RibbonCell::Noted;
        }
    }
}

fn collect_note_midpoints(notes: Option<&Value>, mids: &mut Vec<i64>) {
    let Some(notes) = notes.and_then(Value::as_array) else {
        return;
    };
    for note in notes {
        let Some(start) = note
            .get("start")
            .and_then(Value::as_str)
            .and_then(clock_minutes)
        else {
            continue;
        };
        let Some(end) = note
            .get("end")
            .and_then(Value::as_str)
            .and_then(clock_minutes)
        else {
            continue;
        };
        if end <= start {
            continue;
        }
        mids.push(start + (end - start) / 2);
    }
}

fn fill_ribbon_cells(
    cells: &mut [RibbonCell],
    glyph: RibbonCell,
    start: i64,
    end: i64,
    span_start: i64,
    total: i64,
) {
    if total <= 0 || end <= start {
        return;
    }
    let width = cells.len() as i64;
    let start = (start - span_start).clamp(0, total);
    let end = (end - span_start).clamp(0, total);
    let first = (start * width / total).clamp(0, width - 1) as usize;
    let mut after =
        ((end * width + total - 1) / total).clamp(0, width) as usize;
    if after <= first {
        after = (first + 1).min(cells.len());
    }
    for cell in &mut cells[first..after] {
        *cell = glyph;
    }
}

fn human_events_block(
    events: &capture_pomodoros_agenda::AgendaEvents,
    styler: &Styler,
) -> String {
    use capture_pomodoros_agenda::{AgendaEventKind, AgendaEventPhase};

    let visible = events
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            row.buffered_phase.or(row.phase) != Some(AgendaEventPhase::Ended)
                && (row.kind == AgendaEventKind::TimedContext
                    || (row.kind == AgendaEventKind::Task
                        && (row.buffer.is_some()
                            || row.status_symbol.is_some_and(|symbol| {
                                !matches!(symbol, 'x' | 'X' | '-')
                            }))))
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let synced = events
        .synced_at
        .as_deref()
        .and_then(|value| value.split_once('T').map(|(_, time)| time))
        .map(|time| format!(" {}", styler.dim(&format!("↻ {time}"))))
        .unwrap_or_default();
    let mut output = format!("  {} Calendar{synced}\n", styler.cyan("📅"));
    if visible.is_empty() && events.all_day.is_empty() {
        output
            .push_str(&format!("    {}\n", styler.dim("No upcoming events.")));
    }
    for (index, row) in events.rows.iter().enumerate() {
        if !visible.contains(&index) {
            continue;
        }
        let time = row
            .time_range
            .as_deref()
            .map(|range| agenda_time_label(Some(range)))
            .unwrap_or_else(|| "all day".to_string());
        let marker = if events.focus == Some(index) {
            "▶"
        } else {
            "·"
        };
        let buffer_label = row
            .buffer
            .as_ref()
            .and_then(|buffer| buffer.label())
            .map(|label| format!(" {}", styler.dim(&label)))
            .unwrap_or_default();
        let mut detail = format!("{marker} {time}{buffer_label} {}", row.title);
        if row.off_clock {
            detail.push_str(" · off-clock");
        }
        if events.focus == Some(index)
            && let Some(hint) = events.start_hint.as_deref()
        {
            detail.push_str(&format!(" · {hint}"));
        }
        output.push_str(&format!("    {detail}\n"));
    }
    for row in &events.all_day {
        let qualifier = row
            .qualifier
            .as_deref()
            .map(|value| format!(" · {value}"))
            .unwrap_or_default();
        output.push_str(&format!("    · {}{qualifier}\n", row.title));
    }
    if let Some(gap) = events.gap.as_ref() {
        let fit = gap
            .fits
            .as_deref()
            .map(|value| format!(" · {value} fits"))
            .unwrap_or_default();
        output.push_str(&format!(
            "    {} free{fit}\n",
            styler.dim(&format!("{}m", gap.minutes)),
        ));
    }
    if let Some(conflict) = events.conflict.as_ref() {
        output.push_str(&format!(
            "    {} running session overlaps its event by {}m\n",
            styler.yellow("⚠"),
            conflict.overlap_minutes,
        ));
    }
    output.push('\n');
    output
}

/// `HHMM-HHMM` ledger range for human eyes.
fn agenda_time_label(time_range: Option<&str>) -> String {
    let Some(range) = time_range else {
        return "planned".to_string();
    };
    let Some((start, end)) = range.split_once('-') else {
        return range.to_string();
    };
    if start.len() == 4
        && end.len() == 4
        && start.bytes().all(|byte| byte.is_ascii_digit())
        && end.bytes().all(|byte| byte.is_ascii_digit())
    {
        format!(
            "{}:{}-{}:{}",
            &start[..2],
            &start[2..],
            &end[..2],
            &end[2..]
        )
    } else {
        range.to_string()
    }
}

fn human_agenda_entry(
    item: &CapturePomodorosOutputEntry,
    styler: &Styler,
) -> String {
    use capture_pomodoros_agenda::AgendaRole;
    let entry = &item.entry;
    let name = entry.name.as_deref().unwrap_or("unnamed");
    let time = agenda_time_label(entry.time_range.as_deref());
    let chip = homes_chip_suffix(
        item.homes.as_ref().map(|homes| &homes.homes),
        styler,
    );
    let mut output = match item.role {
        Some(AgendaRole::Current) => format!(
            "  {} {name}{chip} {time} {}\n",
            styler.green("▶"),
            styler.dim("now"),
        ),
        Some(AgendaRole::Next) => format!(
            "  {} {name}{chip} {} {}\n",
            styler.cyan("◌"),
            styler.dim("next"),
            styler.dim("= starts it"),
        ),
        Some(AgendaRole::Later) => {
            let trail = if entry.selectable && !entry.slug.is_empty() {
                format!(
                    " {}",
                    styler
                        .dim(&capture_language::named_start_token(&entry.slug))
                )
            } else {
                String::new()
            };
            format!(
                "  {} {name}{chip} {}{trail}\n",
                styler.dim("◌"),
                styler.dim("later"),
            )
        }
        Some(AgendaRole::Open) => format!(
            "  {} {name}{chip} {time} {}\n",
            styler.yellow("◆"),
            styler.dim("open"),
        ),
        Some(AgendaRole::Completed) | None => {
            format!("  {}{chip} {time}\n", styler.dim(name),)
        }
    };
    if let Some(notes) = item.notes.as_deref() {
        for note in notes {
            output.push_str(&format!(
                "    {} {}\n",
                styler.dim("·"),
                styler.dim(&note.text)
            ));
        }
    }
    if let Some(items) = item.items.as_deref() {
        let width = items
            .iter()
            .filter_map(|item| item.index)
            .map(|index| index.to_string().len())
            .max()
            .unwrap_or(1)
            .max(1);
        for agenda_item in items {
            if agenda_item.resolution
                != capture_pomodoros_agenda::AgendaResolution::Resolved
            {
                let detail = agenda_item.warning.as_deref().unwrap_or("");
                if detail.is_empty() {
                    output.push_str(&format!(
                        "    {} {} {}\n",
                        styler.yellow("!"),
                        agenda_item.block_link,
                        styler.dim("unresolved"),
                    ));
                } else {
                    output.push_str(&format!(
                        "    {} {}\n",
                        styler.yellow("!"),
                        styler.dim(detail),
                    ));
                }
            } else {
                let number = agenda_item
                    .index
                    .map(|index| {
                        let text = index.to_string();
                        format!("{}{text}", " ".repeat(width - text.len()))
                    })
                    .unwrap_or_else(|| " ".repeat(width));
                let symbol = agenda_item
                    .status_symbol
                    .map(|symbol| symbol.to_string())
                    .unwrap_or_else(|| " ".to_string());
                let target = match (
                    agenda_item.relative_target.as_deref(),
                    agenda_item.line,
                ) {
                    (Some(target), Some(line)) => {
                        format!(" {}", styler.dim(&format!("{target}:{line}")))
                    }
                    (Some(target), None) => {
                        format!(" {}", styler.dim(target))
                    }
                    (None, _) => String::new(),
                };
                let summary = agenda_item_summary(agenda_item);
                let summary = if summary.is_empty() {
                    String::new()
                } else {
                    format!("  {}", styler.dim(&summary))
                };
                output.push_str(&format!(
                    "    {number} [{symbol}] {}{target}{summary}\n",
                    agenda_item.text.as_deref().unwrap_or(""),
                ));
            }
            for note in agenda_item.ledger_notes.iter() {
                output.push_str(&format!(
                    "      {} {}\n",
                    styler.dim("·"),
                    styler.dim(&note.text)
                ));
            }
        }
    }
    if item.retired_link_count.unwrap_or(0) > 0 {
        output.push_str(&format!(
            "    {}\n",
            styler.dim(&format!(
                "✓ {} done",
                item.retired_link_count.unwrap_or(0)
            ))
        ));
    }
    output
}

fn agenda_item_summary(item: &capture_pomodoros_agenda::AgendaItem) -> String {
    use capture_pomodoros_agenda::AgendaLog;
    let mut parts = Vec::new();
    if !item.lines.is_empty() {
        parts.push(format!("+{} lines", item.lines.len()));
    }
    let work = item
        .lines
        .iter()
        .filter(|line| line.log == Some(AgendaLog::Work))
        .count();
    if work > 0 {
        parts.push(format!("work log {work}"));
    }
    let schedule = item
        .lines
        .iter()
        .filter(|line| line.log == Some(AgendaLog::Schedule))
        .count();
    if schedule > 0 {
        parts.push(format!("schedule log {schedule}"));
    }
    parts.join(" · ")
}

pub(crate) fn homes_chip_suffix(
    homes: Option<&pomodoro_homes::Homes>,
    styler: &Styler,
) -> String {
    let Some(homes) = homes else {
        return String::new();
    };
    let Some(chip) = homes.chip.as_deref() else {
        return String::new();
    };
    let dot = match homes.state {
        pomodoro_homes::SessionState::Attributed => "●",
        pomodoro_homes::SessionState::Forecast => "○",
    };
    let painted_dot = match homes.hue {
        Some(hue) => styler.xterm256(hue.xterm(), dot),
        None => styler.dim(dot),
    };
    format!(" {painted_dot} {}", styler.dim(chip))
}

fn slug_label(entry: &PomodoroEntry) -> &str {
    if entry.slug.is_empty() {
        "-"
    } else {
        &entry.slug
    }
}

fn time_label(entry: &PomodoroEntry) -> &str {
    entry.time_range.as_deref().unwrap_or("planned")
}

fn entry_badges(entry: &PomodoroEntry) -> Vec<String> {
    let mut badges = Vec::new();
    if entry.is_current {
        badges.push("current".to_string());
    }
    if entry.state == PomodoroState::Completed {
        badges.push("completed".to_string());
    }
    if entry.child_count == 0 {
        badges.push("empty".to_string());
    } else {
        badges.push(format!(
            "{} {}",
            entry.child_count,
            plural(entry.child_count, "link", "links")
        ));
    }
    badges
}

fn plural<'a>(count: usize, singular: &'a str, plural: &'a str) -> &'a str {
    if count == 1 {
        singular
    } else {
        plural
    }
}

fn success_json(result: &CapturePomodorosResult) -> String {
    serde_json::to_string(result).expect("serialize capture pomodoros result")
}

fn print_error(
    error: CapturePomodorosError,
    output_format: OutputFormat,
) -> i32 {
    match output_format {
        OutputFormat::Human => eprintln!("{COMMAND_NAME}: {}", error.message),
        OutputFormat::Json => {
            println!("{}", json!({ "ok": false, "error": error.message }))
        }
    }
    error.kind.exit_code()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapturePomodorosError {
    kind: CapturePomodorosErrorKind,
    message: String,
}

impl CapturePomodorosError {
    fn io(message: impl Into<String>) -> Self {
        Self {
            kind: CapturePomodorosErrorKind::Io,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapturePomodorosErrorKind {
    Io,
}

impl CapturePomodorosErrorKind {
    fn exit_code(self) -> i32 {
        match self {
            Self::Io => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn entries(contents: &str) -> Vec<PomodoroEntry> {
        scan(contents).entries
    }

    fn entry_named<'a>(
        entries: &'a [PomodoroEntry],
        name: &str,
    ) -> &'a PomodoroEntry {
        entries
            .iter()
            .find(|entry| entry.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("missing {name:?}: {entries:#?}"))
    }

    #[test]
    fn scans_timed_placeholder_and_range_less_entries() {
        let entries = entries(concat!(
            "# Day\n",
            "## Pomodoros\n",
            "- [ ] (**09:20 - 09:50** [t:: 30m]) — CURRENT\n",
            "- [ ] () — PLANNED\n",
            "- [ ] plain checklist item — NOT A NAME\n",
        ));
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].time_range.as_deref(), Some("0920-0950"));
        assert!(!entries[0].placeholder);
        assert_eq!(entries[0].name.as_deref(), Some("CURRENT"));
        assert_eq!(entries[1].time_range, None);
        assert!(entries[1].placeholder);
        assert_eq!(entries[1].name.as_deref(), Some("PLANNED"));
        assert_eq!(entries[2].time_range, None);
        assert!(!entries[2].placeholder);
        assert_eq!(entries[2].name, None);
    }

    #[test]
    fn parses_names_after_range_tail_only() {
        let entries = entries(concat!(
            "## Pomodoros\n",
            "- [ ] (0920-0950)  —  DEEP  WORK  \n",
            "- [ ] () — NAME — WITH DASH\n",
            "- [ ] (0955-1025) stray — NOPE\n",
            "- [ ] (1030-1100) —   \n",
        ));
        assert_eq!(entries[0].name.as_deref(), Some("DEEP  WORK"));
        assert_eq!(entries[0].slug, "deep-work");
        assert_eq!(entries[1].name.as_deref(), Some("NAME — WITH DASH"));
        assert_eq!(entries[2].name, None);
        assert_eq!(entries[3].name, None);
    }

    #[test]
    fn includes_completed_entries_and_status_symbols() {
        let entries = entries(concat!(
            "## Pomodoros\n",
            "- [x] (0900-0930) — DONE\n",
            "- [/] (0935-1005) — ACTIVE\n",
            "- [-] (1010-1040) — CANCELED\n",
        ));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].state, PomodoroState::Completed);
        assert_eq!(entries[0].status_symbol, 'x');
        assert_eq!(entries[1].state, PomodoroState::Open);
        assert_eq!(entries[1].status_symbol, '/');
    }

    #[test]
    fn ignores_nested_and_fenced_lookalikes() {
        let entries = entries(concat!(
            "## Pomodoros\n",
            "- [ ] (0900-0930) — REAL\n",
            "\t- [ ] (0935-1005) — NESTED\n",
            "```md\n",
            "- [ ] (1010-1040) — FENCED\n",
            "```\n",
            "- [ ] () — AFTER\n",
        ));
        assert_eq!(
            entries
                .iter()
                .filter_map(|entry| entry.name.as_deref())
                .collect::<Vec<_>>(),
            ["REAL", "AFTER"]
        );
        assert_eq!(entry_named(&entries, "REAL").child_count, 1);
    }

    #[test]
    fn current_requires_exactly_one_open_timed_entry() {
        let none = entries("## Pomodoros\n- [ ] ()\n");
        assert!(!none[0].is_current);

        let one = entries(concat!(
            "## Pomodoros\n",
            "- [x] (0800-0830) — DONE\n",
            "- [ ] (0900-0930) — ONE\n",
            "- [ ] () — LATER\n",
        ));
        assert!(entry_named(&one, "ONE").is_current);
        assert!(!entry_named(&one, "LATER").is_current);

        let two = scan(concat!(
            "## Pomodoros\n",
            "- [ ] (0900-0930) — ONE\n",
            "- [ ] (0935-1005) — TWO\n",
        ));
        assert!(two.entries.iter().all(|entry| !entry.is_current));
        assert_eq!(
            two.warnings,
            ["Bob daily note has multiple open timed Pomodoros"]
        );
    }

    #[test]
    fn classifies_slugs_and_selectability() {
        let entries = entries(concat!(
            "## Pomodoros\n",
            "- [ ] () — Q&A (DRAFT), V2.0/OK-GO\n",
            "- [ ] () — SNAKE_CASE\n",
            "- [ ] () — NAME — WITH DASH\n",
            "- [ ] ()\n",
        ));
        assert_eq!(entries[0].slug, "q&a-(draft),-v2.0/ok-go");
        assert!(entries[0].selectable);
        assert_eq!(entries[1].slug, "snake_case");
        assert!(!entries[1].selectable);
        assert_eq!(entries[2].slug, "name-—-with-dash");
        assert!(!entries[2].selectable);
        assert_eq!(entries[3].slug, "");
        assert!(!entries[3].selectable);
    }

    #[test]
    fn plus_names_are_selectable_and_prefix_matched() {
        let existing = scan(concat!(
            "## Pomodoros\n",
            "- [ ] () — C++\n",
            "- [ ] () — BOB+SASE\n",
        ));
        assert_eq!(existing.entries[0].slug, "c++");
        assert!(existing.entries[0].selectable);
        assert_eq!(existing.entries[1].slug, "bob+sase");
        assert!(existing.entries[1].selectable);
        assert!(matches!(
            select_named(&existing, "c++"),
            NamedSelection::Found(entry) if entry.name.as_deref() == Some("C++")
        ));
        assert!(matches!(
            select_named(&existing, "c+"),
            NamedSelection::Found(entry) if entry.name.as_deref() == Some("C++")
        ));
        assert!(matches!(
            select_named(&existing, "bob+sase"),
            NamedSelection::Found(entry)
                if entry.name.as_deref() == Some("BOB+SASE")
        ));
        assert_eq!(named_creation_name(&existing, "c++"), None);

        let novel = scan("## Pomodoros\n- [ ] () — MEMORY\n");
        assert_eq!(named_creation_name(&novel, "c++").as_deref(), Some("C++"));
        assert_eq!(
            named_creation_name(&novel, "bob+sase").as_deref(),
            Some("BOB+SASE")
        );
    }

    #[test]
    fn selection_uses_whole_slug_before_earlier_prefix() {
        let scan = scan(concat!(
            "## Pomodoros\n",
            "- [ ] () — MEMORY WORK\n",
            "- [ ] () — MEMORY\n",
        ));
        assert!(matches!(
            select_named(&scan, "memory"),
            NamedSelection::Found(entry) if entry.name.as_deref() == Some("MEMORY")
        ));
        assert!(matches!(
            select_named(&scan, "mem"),
            NamedSelection::Found(entry) if entry.name.as_deref() == Some("MEMORY WORK")
        ));
    }

    #[test]
    fn selection_reports_completed_only_and_unique_suggestion() {
        let scan = scan(concat!(
            "## Pomodoros\n",
            "- [x] () — BUGS\n",
            "- [ ] () — MEMORY\n",
            "- [ ] () — FOCUS\n",
        ));
        assert!(matches!(
            select_named(&scan, "bugs"),
            NamedSelection::CompletedOnly(entry) if entry.name.as_deref() == Some("BUGS")
        ));
        assert!(matches!(
            select_named(&scan, "memry"),
            NamedSelection::Missing { suggestion: Some(entry) }
                if entry.name.as_deref() == Some("MEMORY")
        ));
        assert!(matches!(
            select_named(&scan, "zzzz"),
            NamedSelection::Missing { suggestion: None }
        ));
        assert_eq!(named_creation_name(&scan, "bugs").as_deref(), Some("BUGS"));
        assert_eq!(named_creation_name(&scan, "zzzz").as_deref(), Some("ZZZZ"));
        assert_eq!(named_creation_name(&scan, "mem"), None);
        assert_eq!(named_creation_name(&scan, ""), None);
        assert_eq!(named_creation_name(&scan, "bad_id"), None);
    }

    #[test]
    fn refs_resolve_exact_shifted_stale_and_ambiguous() {
        let original = scan(concat!(
            "## Pomodoros\n",
            "- [ ] () — SAME\n",
            "- [ ] () — UNIQUE\n",
        ));
        let same_ref = original.entries[0].pomodoro_ref.clone();
        let unique_ref = original.entries[1].pomodoro_ref.clone();
        assert!(matches!(
            original.by_ref(&same_ref),
            PomodoroRefLookup::Found(_)
        ));

        let shifted = scan(concat!(
            "## Pomodoros\n",
            "Intro\n",
            "- [ ] () — SAME\n",
            "- [ ] () — UNIQUE\n",
        ));
        assert!(
            matches!(shifted.by_ref(&unique_ref), PomodoroRefLookup::Found(entry) if entry.line == 4)
        );
        assert_eq!(
            shifted.by_ref(&PomodoroRef {
                line: 2,
                digest: "deadbeef".to_string(),
            }),
            PomodoroRefLookup::Stale
        );

        let ambiguous = scan(concat!(
            "## Pomodoros\n",
            "- [ ] () — SAME\n",
            "- [ ] () — SAME\n",
        ));
        assert_eq!(
            ambiguous.by_ref(&PomodoroRef {
                line: 99,
                digest: same_ref.digest,
            }),
            PomodoroRefLookup::Ambiguous
        );
    }

    #[test]
    fn json_success_shape_is_stable() {
        let result = CapturePomodorosResult {
            ok: true,
            schema_version: 1,
            day_file: "/tmp/bob/2026/20260828.md".to_string(),
            relative_day_file: "2026/20260828.md".to_string(),
            count: 1,
            max_task_link_count: 3,
            pomodoros: vec![CapturePomodorosOutputEntry {
                entry: PomodoroEntry {
                    pomodoro_ref: PomodoroRef {
                        line: 31,
                        digest: "1a2b3c4d".to_string(),
                    },
                    line: 31,
                    state: PomodoroState::Open,
                    status_symbol: ' ',
                    name: Some("MEMORY".to_string()),
                    slug: "memory".to_string(),
                    selectable: true,
                    time_range: Some("1205-1230".to_string()),
                    placeholder: false,
                    is_current: true,
                    child_count: 5,
                },
                start_token: Some("=memory".to_string()),
                themes: Vec::new(),
                task_link_count: Some(3),
                role: None,
                starts_at: None,
                ends_at: None,
                retired_link_count: None,
                notes: None,
                items: None,
                homes: None,
                off_clock: false,
                tracked: None,
            }],
            warnings: Vec::new(),
            date: None,
            day_span: None,
            headline: None,
            intentions: None,
            completed_summary: None,
            plan_budget: None,
            today_walk: None,
            events: None,
            snoozed: None,
        };

        let value: serde_json::Value =
            serde_json::from_str(&success_json(&result)).expect("json");
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["day_file"], "/tmp/bob/2026/20260828.md");
        assert_eq!(value["relative_day_file"], "2026/20260828.md");
        assert_eq!(value["count"], 1);
        assert_eq!(value["max_task_link_count"], 3);
        assert_eq!(value["pomodoros"][0]["ref"], "31:1a2b3c4d");
        assert_eq!(value["pomodoros"][0]["line"], 31);
        assert_eq!(value["pomodoros"][0]["state"], "open");
        assert_eq!(value["pomodoros"][0]["status_symbol"], " ");
        assert_eq!(value["pomodoros"][0]["name"], "MEMORY");
        assert_eq!(value["pomodoros"][0]["start_token"], "=memory");
        assert_eq!(value["pomodoros"][0]["themes"], serde_json::json!([]));
        assert_eq!(value["pomodoros"][0]["slug"], "memory");
        assert_eq!(value["pomodoros"][0]["selectable"], true);
        assert_eq!(value["pomodoros"][0]["time_range"], "1205-1230");
        assert_eq!(value["pomodoros"][0]["placeholder"], false);
        assert_eq!(value["pomodoros"][0]["is_current"], true);
        assert_eq!(value["pomodoros"][0]["child_count"], 5);
        assert_eq!(value["pomodoros"][0]["task_link_count"], 3);
        for key in [
            "role",
            "starts_at",
            "ends_at",
            "retired_link_count",
            "notes",
            "items",
            "homes",
            "off_clock",
            "tracked",
        ] {
            assert!(
                value["pomodoros"][0].get(key).is_none(),
                "agenda key {key:?} must stay absent without --tasks",
            );
        }
        assert!(value.get("date").is_none());
        assert!(value.get("headline").is_none());
        assert!(value.get("completed_summary").is_none());
        assert!(value.get("plan_budget").is_none());
        assert!(value.get("today_walk").is_none());
        assert!(value.get("events").is_none());
        assert_eq!(value["warnings"].as_array().expect("warnings").len(), 0);
    }

    #[test]
    fn missing_note_and_missing_section_are_warning_successes() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-missing");
        let missing = list_capture_pomodoros(&CapturePomodorosRequest {
            bob_dir: temp.path().to_path_buf(),
            include_all: false,
            include_tasks: false,
        })
        .expect("missing note success");
        assert_eq!(missing.count, 0);
        assert_eq!(missing.max_task_link_count, 0);
        assert!(missing.warnings[0].contains("does not exist"));

        write_file(&temp.path().join("2026/20260828.md"), "# Day\n");
        let sectionless = crate::native::env::with_var(
            "BOB_DAY_FILE",
            temp.path().join("2026/20260828.md"),
            || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: false,
                })
            },
        )
        .expect("missing section success");
        assert_eq!(sectionless.count, 0);
        assert_eq!(sectionless.max_task_link_count, 0);
        assert!(sectionless.warnings[0].contains("no Pomodoros section"));
        assert_eq!(sectionless.headline, None);
    }

    #[test]
    fn tasks_headline_is_display_null_or_omitted() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-headline");
        let day_path = temp.path().join("2026/20260828.md");
        write_file(
            &day_path,
            concat!(
                "# Day\n\n",
                "**Headline:** Ship [[bob#^x|the alias]]\n\n",
                "## Pomodoros\n",
                "- [ ] () — LATER\n",
            ),
        );
        let with_tasks =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: true,
                })
            })
            .expect("headline success");
        assert_eq!(
            with_tasks.headline,
            Some(Some("Ship the alias".to_string()))
        );
        assert_eq!(
            with_tasks.intentions,
            Some(vec!["Ship the alias".to_string()])
        );
        assert!(with_tasks.day_span.is_some());
        let value: serde_json::Value =
            serde_json::from_str(&success_json(&with_tasks)).expect("json");
        assert_eq!(value["headline"], "Ship the alias");
        assert_eq!(value["intentions"], serde_json::json!(["Ship the alias"]));
        assert!(value.get("day_span").is_some());

        let without_tasks =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: false,
                })
            })
            .expect("no-tasks success");
        assert_eq!(without_tasks.headline, None);
        assert_eq!(without_tasks.intentions, None);
        let omitted: serde_json::Value =
            serde_json::from_str(&success_json(&without_tasks)).expect("json");
        assert!(omitted.get("headline").is_none());
        assert!(omitted.get("intentions").is_none());
        assert!(omitted.get("day_span").is_none());

        write_file(&day_path, "# Day\n\n**Headline:**\n\n## Pomodoros\n");
        let empty =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: true,
                })
            })
            .expect("empty slot success");
        assert_eq!(empty.headline, Some(None));
        assert_eq!(empty.intentions, Some(vec![]));
        let empty_json: serde_json::Value =
            serde_json::from_str(&success_json(&empty)).expect("json");
        assert!(empty_json["headline"].is_null());
        assert_eq!(empty_json["intentions"], serde_json::json!([]));

        let missing = list_capture_pomodoros(&CapturePomodorosRequest {
            bob_dir: temp.path().join("missing"),
            include_all: false,
            include_tasks: true,
        })
        .expect("missing note success");
        assert_eq!(missing.headline, Some(None));
        assert_eq!(missing.intentions, Some(vec![]));
        let human = human_success(&with_tasks, &Styler::plain());
        assert!(
            human.contains("Ship the alias"),
            "human prints the headline:\n{human}"
        );
    }

    #[test]
    fn human_output_is_plain_and_lists_badges() {
        let result = CapturePomodorosResult {
            ok: true,
            schema_version: 1,
            day_file: "/tmp/bob/2026/20260828.md".to_string(),
            relative_day_file: "2026/20260828.md".to_string(),
            count: 2,
            max_task_link_count: 1,
            pomodoros: vec![
                CapturePomodorosOutputEntry {
                    entry: PomodoroEntry {
                        pomodoro_ref: PomodoroRef {
                            line: 2,
                            digest: "11111111".to_string(),
                        },
                        line: 2,
                        state: PomodoroState::Open,
                        status_symbol: ' ',
                        name: Some("MEMORY".to_string()),
                        slug: "memory".to_string(),
                        selectable: true,
                        time_range: Some("0900-0930".to_string()),
                        placeholder: false,
                        is_current: true,
                        child_count: 1,
                    },
                    start_token: Some("=memory".to_string()),
                    themes: Vec::new(),
                    task_link_count: Some(1),
                    role: None,
                    starts_at: None,
                    ends_at: None,
                    retired_link_count: None,
                    notes: None,
                    items: None,
                    homes: None,
                    off_clock: false,
                    tracked: None,
                },
                CapturePomodorosOutputEntry {
                    entry: PomodoroEntry {
                        pomodoro_ref: PomodoroRef {
                            line: 3,
                            digest: "22222222".to_string(),
                        },
                        line: 3,
                        state: PomodoroState::Completed,
                        status_symbol: 'x',
                        name: None,
                        slug: String::new(),
                        selectable: false,
                        time_range: None,
                        placeholder: true,
                        is_current: false,
                        child_count: 0,
                    },
                    start_token: None,
                    themes: Vec::new(),
                    task_link_count: None,
                    role: None,
                    starts_at: None,
                    ends_at: None,
                    retired_link_count: None,
                    notes: None,
                    items: None,
                    homes: None,
                    off_clock: false,
                    tracked: None,
                },
            ],
            warnings: vec!["watch out".to_string()],
            date: None,
            day_span: None,
            headline: None,
            intentions: None,
            completed_summary: None,
            plan_budget: None,
            today_walk: None,
            events: None,
            snoozed: None,
        };
        let human = human_success(&result, &Styler::plain());
        assert!(human.contains("warning - watch out"));
        assert!(human.contains("MEMORY"));
        assert!(human.contains("memory"));
        assert!(human.contains("0900-0930"));
        assert!(human.contains("current 1 link"));
        assert!(human.contains("unnamed"));
        assert!(human.contains("planned"));
        assert!(human.contains("completed empty"));
        assert!(!human.contains('\u{1b}'));
    }

    #[test]
    fn task_link_count_numbers_only_numbered_links() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-task-links");
        let day_path = temp.path().join("2026/20260828.md");
        write_file(
            &day_path,
            concat!(
                "## Pomodoros\n",
                "- [ ] (0900-0930) — MEMORY\n",
                "\t- [[bob#^plain]]\n",
                "\t- [[bob#^deferred]]#\n",
                "\t- ![[bob#^embedded]]\n",
                "\t- ~~[[bob#^struck]]~~\n",
                "\t- quick note\n",
                "\t\t- nested detail under note\n",
                "- [ ] () — LATER\n",
            ),
        );
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: false,
                })
            })
            .expect("task link count success");
        assert_eq!(result.count, 2);
        let current = result
            .pomodoros
            .iter()
            .find(|output| output.entry.is_current)
            .expect("current entry");
        assert_eq!(current.task_link_count, Some(3));
        let later = result
            .pomodoros
            .iter()
            .find(|output| !output.entry.is_current)
            .expect("non-current entry");
        assert_eq!(later.task_link_count, None);
    }

    #[test]
    fn task_link_count_is_null_without_a_current_session() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-no-current");
        let day_path = temp.path().join("2026/20260828.md");
        write_file(
            &day_path,
            concat!(
                "## Pomodoros\n",
                "- [ ] () — LATER\n",
                "\t- [[bob#^plain]]\n",
            ),
        );
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: false,
                })
            })
            .expect("no-current success");
        assert!(result
            .pomodoros
            .iter()
            .all(|output| !output.entry.is_current));
        assert!(result
            .pomodoros
            .iter()
            .all(|output| output.task_link_count.is_none()));
    }

    #[test]
    fn max_task_link_count_uses_the_largest_placeholder_lineup() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-max-placeholders");
        let day_path = temp.path().join("2026/20260828.md");
        write_file(
            &day_path,
            concat!(
                "## Pomodoros\n",
                "- [ ] () — SMALL\n",
                "\t- [[bob#^small-1]]\n",
                "\t- [[bob#^small-2]]\n",
                "\t- ~~[[bob#^struck]]~~\n",
                "\t- prose note\n",
                "- [ ] () — LARGE\n",
                "\t- [[bob#^large-1]]\n",
                "\t- [[bob#^large-2]]\n",
                "\t- [[bob#^large-3]]\n",
            ),
        );
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: false,
                })
            })
            .expect("placeholder lineups success");
        assert!(result
            .pomodoros
            .iter()
            .all(|output| !output.entry.is_current));
        assert_eq!(result.max_task_link_count, 3);
    }

    #[test]
    fn max_task_link_count_includes_running_and_placeholder_entries() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-max-running");
        let day_path = temp.path().join("2026/20260828.md");
        write_file(
            &day_path,
            concat!(
                "## Pomodoros\n",
                "- [ ] (0900-0930) — RUNNING\n",
                "\t- [[bob#^running-1]]\n",
                "\t- [[bob#^running-2]]\n",
                "\t- [[bob#^running-3]]\n",
                "\t- [[bob#^running-4]]\n",
                "- [ ] () — LATER\n",
                "\t- [[bob#^later-1]]\n",
                "\t- [[bob#^later-2]]\n",
            ),
        );
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: false,
                })
            })
            .expect("running and placeholder success");
        assert_eq!(result.max_task_link_count, 4);
    }

    #[test]
    fn max_task_link_count_ignores_completed_entries_with_or_without_all() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-max-completed");
        let day_path = temp.path().join("2026/20260828.md");
        let mut contents =
            String::from("## Pomodoros\n- [x] (0800-0830) — DONE\n");
        for index in 1..=12 {
            contents.push_str(&format!("\t- [[bob#^done-{index}]]\n"));
        }
        contents.push_str(
            "- [ ] () — LATER\n\t- [[bob#^later-1]]\n\t- [[bob#^later-2]]\n",
        );
        write_file(&day_path, &contents);

        for include_all in [false, true] {
            let result =
                crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                    list_capture_pomodoros(&CapturePomodorosRequest {
                        bob_dir: temp.path().to_path_buf(),
                        include_all,
                        include_tasks: false,
                    })
                })
                .expect("completed entry success");
            assert_eq!(result.max_task_link_count, 2);
        }
    }

    #[test]
    fn max_task_link_count_is_zero_without_open_entries() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-max-empty");
        let day_path = temp.path().join("2026/20260828.md");
        let mut contents =
            String::from("## Pomodoros\n- [x] (0800-0830) — DONE\n");
        for index in 1..=12 {
            contents.push_str(&format!("\t- [[bob#^done-{index}]]\n"));
        }
        write_file(&day_path, &contents);
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: true,
                    include_tasks: false,
                })
            })
            .expect("completed-only success");
        assert_eq!(result.max_task_link_count, 0);
    }

    #[test]
    fn max_task_link_count_reports_twelve_for_an_open_placeholder() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-max-twelve");
        let day_path = temp.path().join("2026/20260828.md");
        let mut contents = String::from("## Pomodoros\n- [ ] () — LATER\n");
        for index in 1..=12 {
            contents.push_str(&format!("\t- [[bob#^later-{index}]]\n"));
        }
        write_file(&day_path, &contents);
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: false,
                })
            })
            .expect("large placeholder success");
        assert_eq!(result.max_task_link_count, 12);
    }

    #[test]
    fn task_link_count_is_null_with_multiple_open_timed_entries() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-multiple");
        let day_path = temp.path().join("2026/20260828.md");
        write_file(
            &day_path,
            concat!(
                "## Pomodoros\n",
                "- [ ] (0900-0930) — ONE\n",
                "\t- [[bob#^one]]\n",
                "- [ ] (0935-1005) — TWO\n",
                "\t- [[bob#^two]]\n",
            ),
        );
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: false,
                })
            })
            .expect("multiple success");
        assert!(result
            .pomodoros
            .iter()
            .all(|output| !output.entry.is_current));
        assert!(result
            .pomodoros
            .iter()
            .all(|output| output.task_link_count.is_none()));
    }

    #[test]
    fn task_link_count_reports_ten_or_more_links() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-many");
        let day_path = temp.path().join("2026/20260828.md");
        let mut contents =
            String::from("## Pomodoros\n- [ ] (0900-0930) — MANY\n");
        for index in 1..=12 {
            contents.push_str(&format!("\t- [[bob#^task-{index}]]\n"));
        }
        write_file(&day_path, &contents);
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: false,
                })
            })
            .expect("many-links success");
        let current = result
            .pomodoros
            .iter()
            .find(|output| output.entry.is_current)
            .expect("current entry");
        assert_eq!(current.task_link_count, Some(12));
    }

    #[test]
    fn task_link_count_is_null_for_completed_entries() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-completed");
        let day_path = temp.path().join("2026/20260828.md");
        write_file(
            &day_path,
            concat!(
                "## Pomodoros\n",
                "- [x] (0800-0830) — DONE\n",
                "\t- [[bob#^done]]\n",
                "- [ ] (0900-0930) — MEMORY\n",
                "\t- [[bob#^plain]]\n",
                "\t- [[bob#^second]]\n",
            ),
        );
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: true,
                    include_tasks: false,
                })
            })
            .expect("completed success");
        let done = result
            .pomodoros
            .iter()
            .find(|output| output.entry.name.as_deref() == Some("DONE"))
            .expect("done entry");
        assert_eq!(done.task_link_count, None);
        let current = result
            .pomodoros
            .iter()
            .find(|output| output.entry.is_current)
            .expect("current entry");
        assert_eq!(current.task_link_count, Some(2));
    }

    #[test]
    fn completed_summary_prefers_recorded_duration() {
        let contents = concat!(
            "## Pomodoros\n",
            "- [x] (**08:00 - 09:00** [t:: 25m]) — FIX\n",
            "- [x] (0900-0930) — PLAIN\n",
        );
        let found = scan(contents);
        let summary = completed_summary_for(&found.entries, contents);
        assert_eq!(summary.count, 1);
        assert_eq!(summary.minutes, 25);
    }

    #[test]
    fn tasks_human_output_has_agenda_rows() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-tasks-human");
        write_file(
            &temp
                .path()
                .join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
            r##"{
      "globalFilter": "#task",
      "statusSettings": {
        "coreStatuses": [
          {"symbol":" ","name":"Todo","type":"TODO"},
          {"symbol":"x","name":"Done","type":"DONE"}
        ],
        "customStatuses": []
      }
    }"##,
        );
        write_file(
            &temp.path().join("tasks.md"),
            concat!(
                "## Tasks\n",
                "- [ ] #task Alpha ^alpha\n",
                "- [ ] #task Beta ^beta\n",
            ),
        );
        let day_path = temp.path().join("2026/20260828.md");
        write_file(
            &day_path,
            concat!(
                "## Pomodoros\n",
                "- [x] (0700-0730 [t:: 30m]) — EARLY\n",
                "- [ ] (**08:00 - 08:30** [t:: 30m]) — FIX\n",
                "\t- [[tasks#^alpha]]\n",
                "\t- [[missing#^nope]]\n",
                "\t- ~~[[tasks#^alpha]]~~\n",
            ),
        );
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: false,
                    include_tasks: true,
                })
            })
            .expect("tasks human success");
        let human = human_success(&result, &Styler::plain());
        assert!(human.contains("- Fri 2026-08-28 - 1 done (30m)"), "{human}");
        assert!(human.contains("▶ FIX ○ unfiled 08:00-08:30 now"), "{human}");
        assert!(human.contains("[ ] Alpha"), "{human}");
        assert!(human.contains("! [[missing#^nope]]"), "{human}");
        assert!(!human.contains("[[missing#^nope]] [[missing#^nope]]"));
        assert!(human.contains("✓ 1 done"), "{human}");
        assert!(
            human.contains("span ") && human.contains("tracked"),
            "{human}"
        );
        assert!(!human.contains('\u{1b}'));
    }

    #[test]
    fn tasks_json_includes_derived_homes() {
        let temp = TempDir::new("bob-cli-capture-pomodoros-homes");
        write_file(
            &temp.path().join("gtd.md"),
            concat!("---\n", "type: [[area]]\n", "color: orange\n", "---\n"),
        );
        write_file(
            &temp.path().join("sase.md"),
            concat!(
                "---\n",
                "type: [[project]]\n",
                "parent: [[gtd]]\n",
                "---\n",
                "- [ ] #task Alpha ^alpha\n",
            ),
        );
        let day_path = temp.path().join("2026/20260828.md");
        write_file(
            &day_path,
            concat!(
                "## Pomodoros\n",
                "- [x] (0700-0730 [t:: 30m]) — EARLY\n",
                "\t- [[sase#^alpha]]\n",
                "- [ ] (**08:00 - 08:30** [t:: 30m]) — FIX\n",
                "\t- [[sase#^alpha]]\n",
                "- [ ] ()\n",
                "\t- [[sase#^alpha]]\n",
            ),
        );
        let result =
            crate::native::env::with_var("BOB_DAY_FILE", &day_path, || {
                list_capture_pomodoros(&CapturePomodorosRequest {
                    bob_dir: temp.path().to_path_buf(),
                    include_all: true,
                    include_tasks: true,
                })
            })
            .expect("homes success");
        let early = result
            .pomodoros
            .iter()
            .find(|item| item.entry.name.as_deref() == Some("EARLY"))
            .expect("early entry");
        let early_homes = early.homes.as_ref().expect("early homes");
        assert_eq!(
            early_homes.homes.state,
            pomodoro_homes::SessionState::Attributed
        );
        assert_eq!(early_homes.homes.kind, pomodoro_homes::SessionKind::Work);
        assert_eq!(early_homes.homes.label, "sase");
        assert_eq!(early_homes.homes.chip.as_deref(), Some("sase"));
        assert_eq!(early_homes.homes.hue, Some(pomodoro_homes::Hue::Orange));
        assert!(!early_homes.homes.untracked);
        assert_eq!(early_homes.homes.parts[0].minutes, Some(30));
        let named = result
            .pomodoros
            .iter()
            .find(|item| item.entry.name.as_deref() == Some("FIX"))
            .expect("named entry");
        let named_homes = named.homes.as_ref().expect("named homes");
        assert_eq!(
            named_homes.homes.state,
            pomodoro_homes::SessionState::Forecast
        );
        assert_eq!(named_homes.homes.chip.as_deref(), Some("sase"));
        assert!(named_homes.homes.parts[0].minutes.is_none());
        let unnamed = result
            .pomodoros
            .iter()
            .find(|item| item.entry.name.is_none())
            .expect("unnamed entry");
        assert_eq!(
            unnamed
                .homes
                .as_ref()
                .expect("unnamed homes")
                .homes
                .chip
                .as_deref(),
            Some("sase")
        );
        let human = human_success(&result, &Styler::plain());
        assert!(human.contains("▶ FIX ○ sase"), "{human}");
        assert!(human.contains("EARLY ● sase"), "{human}");
    }

    fn write_file(path: &Path, contents: &str) {
        fs::create_dir_all(path.parent().expect("file parent"))
            .expect("create file parent");
        fs::write(path, contents).expect("write file");
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock before epoch")
                .as_nanos();
            let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "{prefix}-{}-{nonce}-{sequence}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.path) {
                eprintln!("failed to remove {}: {error}", self.path.display());
            }
        }
    }
}
