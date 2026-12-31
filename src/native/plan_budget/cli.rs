//! Read-only `bob plan` CLI: today's plan budget, Today's
//! tasks, and the REVIEW, PENDING, and NEXT lanes, as human output or JSON.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::json;

use super::super::pomodoro_themes::swatch_name;
use super::{
    super::{
        capture_pomodoros::homes_chip_suffix,
        config::{self, ConfigError, PlanConfig, SplitLaneSections},
        env as bob_env, pomodoro,
        pomodoro_themes::Catalog as ThemeCatalog,
        style::Styler,
        vault_links::VaultLinkResolver,
    },
    assemble_report, count_lanes,
    daily_refs::{daily_refs, DailyRef},
    roots::human_roots,
    snoozed::with_snoozed_rows,
    today::{today_tasks, TodayResult},
    with_configured_theme_lints, with_entry_homes, with_theme_refs,
    with_today_roots, with_type_mismatch_lints, Lanes, LedgerBudget,
    PlanReport, PlanStatus, UNNAMED_THEME,
};

const COMMAND_NAME: &str = "bob plan";

/// Bump only for a breaking change to the JSON object below; new
/// optional fields keep the current version.
const SCHEMA_VERSION: u32 = 3;

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let output_format = OutputFormat::from_matches(&matches);
    let request = PlanRequest::from_matches(&matches);

    match show_plan(&request, output_format) {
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
        .about(
            "Show today's plan budget, Today's tasks, and the task lanes",
        )
        .long_about(
            "Show today's Pomodoro plan budget from the daily note ledger, \
            Today's tasks with a dedicated Task Link under today's open \
            Pomodoros, and the REVIEW, PENDING, and NEXT lane counts from the \
            Tasks index. REVIEW counts In Progress tasks whose linked agent \
            is waiting on you, and PENDING counts the rest.\n\n\
            The command is read-only. Types are the distinct open Pomodoro \
            name components besides the exempt ones, listed as names only; the \
            budget caps links alone. A ROOTS line lists the root parents of \
            Today's tasks with their task counts; it is a view, never a \
            budget. See docs/plan.md for the full definition. A missing \
            daily note or missing Pomodoros section still reports TODAY 0 \
            and the lanes, and exits 0.",
        )
        .after_help(
            "Examples:\n  bob plan\n  bob plan -f json\n  bob plan -b ~/bob -f json\n\nEnvironment:\n  BOB_CONFIG_FILE         Exact Bob config file; defaults to ~/.config/bob/config.yml\n  BOB_DAY_FILE              Daily note override; otherwise <bob-dir>/YYYY/YYYYMMDD.md\n  BOB_DIR                   Bob vault root when --bob-dir is omitted\n  BOB_NOW                   Local datetime override for default daily-note selection\n  NO_COLOR                  Disable colored output",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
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
struct PlanRequest {
    bob_dir: PathBuf,
}

impl PlanRequest {
    fn from_matches(matches: &ArgMatches) -> Self {
        Self {
            bob_dir: matches
                .get_one::<OsString>("bob-dir")
                .map(PathBuf::from)
                .map(|path| bob_env::expand_tilde(&path))
                .unwrap_or_else(bob_env::bob_dir),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PlanSuccess {
    report: PlanReport,
    no_daily_note: bool,
    has_section: bool,
    /// JSON only. These stay outside [`PlanReport`], which capture and
    /// reconcile also print.
    daily: Option<DailyFields>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DailyFields {
    day_timezone: Option<&'static str>,
    daily_refs: Vec<DailyRef>,
}

impl DailyFields {
    fn new(daily_refs: Vec<DailyRef>) -> Self {
        Self {
            day_timezone: bob_env::configured_timezone()
                .map(|timezone| timezone.name()),
            daily_refs,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PlanError {
    Io(String),
    InvalidConfig(String),
}

fn show_plan(
    request: &PlanRequest,
    output_format: OutputFormat,
) -> Result<PlanSuccess, PlanError> {
    let is_json = output_format == OutputFormat::Json;
    let config =
        config::load_plan_config(&config::config_path()).map_err(|error| {
            match error {
                ConfigError::Read(message) => PlanError::Io(message),
                ConfigError::Invalid(message) => {
                    PlanError::InvalidConfig(message)
                }
            }
        })?;
    if let SplitLaneSections::Invalid(message) = config.split_lane_sections {
        return Err(PlanError::InvalidConfig(message));
    }

    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let relative_day_file = relative_day_file(&day_file, &request.bob_dir);
    let today = day_date(&day_file);
    let agents = config::load_agents_config(&config::config_path());
    let lanes = count_lanes(&request.bob_dir, today, &config, &agents);

    let contents = match fs::read_to_string(&day_file) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(PlanSuccess {
                report: report_without_ledger(
                    today,
                    &relative_day_file,
                    &config,
                    &lanes,
                ),
                no_daily_note: true,
                has_section: false,
                daily: is_json.then(|| DailyFields::new(Vec::new())),
            });
        }
        Err(error) => {
            return Err(PlanError::Io(format!(
                "read daily note {}: {error}",
                day_file.display()
            )));
        }
    };

    let vault = super::off_clock::DiskCloseVault::new(request.bob_dir.clone());
    let day_relative = day_file
        .strip_prefix(&request.bob_dir)
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|_| day_file.clone());
    let ledger = super::off_clock::compute_for_daily_in_vault(
        &vault,
        &day_relative,
        &contents,
        &config,
        Some(&relative_day_file),
    );
    let has_section = ledger.has_section;
    let today_result = if has_section {
        today_tasks(&request.bob_dir, &relative_day_file, &contents)
    } else {
        TodayResult {
            tasks: Vec::new(),
            warnings: Vec::new(),
        }
    };
    let report = assemble_report(
        today,
        &relative_day_file,
        &config,
        &ledger,
        &lanes,
        &today_result,
    );
    // Snoozed forecast runs outside the Pomodoros `has_section` guard: a
    // Snoozed section without a Pomodoros section still reads.
    let resolver = VaultLinkResolver::new(request.bob_dir.clone());
    let (report, snoozed_rows) = with_snoozed_rows(
        report,
        &request.bob_dir,
        &relative_day_file,
        Some(&contents),
        &resolver,
    );
    let daily = is_json.then(|| {
        DailyFields::new(daily_refs(
            &request.bob_dir,
            &relative_day_file,
            &contents,
            &resolver,
            &snoozed_rows,
        ))
    });
    let report = if has_section {
        with_today_roots(
            with_entry_homes(
                report,
                &request.bob_dir,
                Path::new(&relative_day_file),
                &contents,
                &config,
            ),
            &request.bob_dir,
            Path::new(&relative_day_file),
        )
    } else {
        report
    };
    let report = match ThemeCatalog::load(&request.bob_dir, today, false) {
        Ok(catalog) => with_type_mismatch_lints(
            with_configured_theme_lints(
                with_theme_refs(report, &catalog),
                &catalog,
                &config,
            ),
            &request.bob_dir,
            &today_result,
            &catalog,
            &config,
        ),
        Err(_) => report,
    };
    Ok(PlanSuccess {
        report,
        no_daily_note: false,
        has_section,
        daily,
    })
}

fn day_date(day_file: &Path) -> NaiveDate {
    if let Some(file_name) = day_file.file_name().and_then(|name| name.to_str())
        && let Some(date) = pomodoro::parse_day_file_date(file_name)
    {
        return date;
    }

    bob_env::current_datetime().date()
}

fn relative_day_file(day_file: &Path, bob_dir: &Path) -> String {
    day_file
        .strip_prefix(bob_dir)
        .unwrap_or(day_file)
        .display()
        .to_string()
        .trim_start_matches('/')
        .to_string()
}

fn report_without_ledger(
    today: NaiveDate,
    relative_day_file: &str,
    config: &PlanConfig,
    lanes: &Lanes,
) -> PlanReport {
    let ledger = LedgerBudget {
        has_section: false,
        links: super::PlanMeter {
            count: 0,
            cap: config.max_links(),
            over: false,
            off_clock: 0,
        },
        status: PlanStatus::Ok,
        theme_names: Vec::new(),
        entries: Vec::new(),
        warnings: Vec::new(),
    };
    let today_result = TodayResult {
        tasks: Vec::new(),
        warnings: Vec::new(),
    };
    assemble_report(
        today,
        relative_day_file,
        config,
        &ledger,
        lanes,
        &today_result,
    )
}

fn print_success(result: &PlanSuccess, output_format: OutputFormat) {
    match output_format {
        OutputFormat::Human => {
            let styler = Styler::detect();
            print!("{}", human_success(result, &styler));
        }
        OutputFormat::Json => {
            let mut value =
                serde_json::to_value(&result.report).unwrap_or(json!({}));
            value["ok"] = json!(true);
            value["schema_version"] = json!(SCHEMA_VERSION);
            if let Some(daily) = &result.daily {
                value["daily_refs"] = json!(daily.daily_refs);
                if let Some(timezone) = daily.day_timezone {
                    value["day_timezone"] = json!(timezone);
                }
            }
            println!("{value}");
        }
    }
}

fn human_success(result: &PlanSuccess, styler: &Styler) -> String {
    let report = &result.report;
    let weekday = report
        .date
        .parse::<NaiveDate>()
        .map(|date| date.format("%a").to_string())
        .unwrap_or_default();
    let mut output = String::new();
    if result.no_daily_note {
        output.push_str(&format!(
            "bob plan {sep} {weekday} {date} {sep} no daily note yet\n",
            sep = styler.separator(),
            date = report.date,
        ));
    } else if !result.has_section {
        output.push_str(&format!(
            "bob plan {sep} {weekday} {date} {sep} no Pomodoros section\n",
            sep = styler.separator(),
            date = report.date,
        ));
    } else {
        output.push_str(&format!(
            "bob plan {sep} {weekday} {date} {sep} {file}\n",
            sep = styler.separator(),
            date = report.date,
            file = report.daily_file,
        ));
    }
    output.push('\n');

    let paint_meter = |styler: &Styler, text: &str, over: bool| {
        if over {
            styler.red(text)
        } else {
            styler.green(text)
        }
    };
    let links_base =
        format!("{}/{} links", report.links.count, report.links.cap);
    let links_meter = format!(
        "{}{}",
        paint_meter(styler, &links_base, report.links.over),
        if report.links.off_clock > 0 {
            format!(
                " {}",
                styler.dim(&format!("· {} off-clock", report.links.off_clock))
            )
        } else {
            String::new()
        }
    );
    let today_meter = format!("TODAY {}", report.today.count);
    // `–` is an unavailable lane, never a zero.
    let review_meter = report.review.as_ref().map_or_else(
        || styler.dim("–"),
        |review| {
            let meter = format!("{}/{}", review.count, review.cap);
            paint_meter(styler, &meter, review.over)
        },
    );
    let pending_meter =
        format!("{}/{}", report.pending.count, report.pending.cap);
    let next_meter = format!("{}/{}", report.next.count, report.next.cap);
    output.push_str(&format!(
        "  PLAN  {}      {} {sep} REVIEW {} {sep} PENDING {} {sep} NEXT {}\n",
        links_meter,
        paint_meter(styler, &today_meter, false),
        review_meter,
        paint_meter(styler, &pending_meter, report.pending.over),
        paint_meter(styler, &next_meter, report.next.over),
        sep = styler.separator(),
    ));
    if !report.today_roots.is_empty() {
        output.push_str(&format!(
            "  ROOTS {}\n",
            human_roots(&report.today_roots, styler)
        ));
    }
    if let Some(line) = human_snoozed(report, styler) {
        output.push_str(&format!("  {line}\n"));
    }
    output.push('\n');

    if !report.entries.is_empty() {
        let name_width = report
            .entries
            .iter()
            .map(|entry| plan_entry_name(entry, styler).1)
            .max()
            .unwrap_or(0)
            .max(5);
        let max_range = report
            .entries
            .iter()
            .filter_map(|entry| entry.time_range.as_deref())
            .map(|range| range.len())
            .max()
            .unwrap_or(0);
        let time_width =
            (max_range + "▶ ".chars().count()).max("exempt".chars().count());
        for entry in &report.entries {
            let star = if entry.highlight {
                styler.yellow("★")
            } else {
                " ".to_string()
            };
            let time_cell = match entry.time_range.as_deref() {
                Some(range) => {
                    let cell = format!("{} {range}", styler.cyan("▶"));
                    let missing = time_width
                        .saturating_sub("▶ ".chars().count() + range.len());
                    format!("{cell}{}", " ".repeat(missing))
                }
                None if entry.exempt => styler.dim(&pad("exempt", time_width)),
                None => " ".repeat(time_width),
            };
            let (rendered_name, visible_name_width) =
                plan_entry_name(entry, styler);
            let name = format!(
                "{rendered_name}{}",
                " ".repeat(name_width.saturating_sub(visible_name_width))
            );
            // An unnamed entry still shows its derived homes: the same
            // dim chip with its dot that `capture-pomodoros --tasks`
            // uses. Named entries print exactly as before.
            let chip = if entry.name == UNNAMED_THEME {
                homes_chip_suffix(entry.homes.as_ref(), styler)
            } else {
                String::new()
            };
            let links = if entry.links == 1 {
                "1 link".to_string()
            } else {
                format!("{} links", entry.links)
            };
            let row = format!("  {star} {name}{chip}  {time_cell}  {links}\n");
            if entry.exempt {
                let row = row.replace("\u{1b}[0m", "\u{1b}[0m\u{1b}[2m");
                output.push_str(&styler.dim(&row));
            } else {
                output.push_str(&row);
            }
        }
        output.push('\n');
    }

    if !report.today_tasks.is_empty() {
        output.push_str("  TODAY\n");
        let key_width = report
            .today_tasks
            .iter()
            .map(|task| {
                format!("{}#^{}", task.path, task.block_id).chars().count()
            })
            .max()
            .unwrap_or(0);
        for task in &report.today_tasks {
            let key = format!("{}#^{}", task.path, task.block_id);
            output.push_str(&format!(
                "    [{}] {}  {}\n",
                task.status_symbol,
                pad(&key, key_width),
                task.text,
            ));
        }
        output.push('\n');
    }

    for warning in &report.warnings {
        let mut line = format!(
            "  {} {}",
            styler.warning_prefix(),
            styler.yellow(&warning.message)
        );
        if let Some(number) = warning.line {
            line.push_str(&format!(" (line {number})"));
        }
        line.push_str(&format!("  {}\n", styler.dim(&warning.code)));
        output.push_str(&line);
    }

    output
}

/// The additive `SNOOZED` meter line: `SNOOZED 2 · next 19:00 · TODAY
/// 11/13 when all wake`. Omitted when the meter is zero so existing
/// zero-snooze reports read exactly as before. Due text wears amber; a
/// blocked-only meter names its parked rows; a meter with no next wake omits
/// the `next` cell. `TODAY a/b` is current Today over Today plus the
/// on-clock forecast addition.
fn human_snoozed(report: &PlanReport, styler: &Styler) -> Option<String> {
    let snoozed = &report.snoozed;
    if snoozed.count == 0 {
        return None;
    }
    let sep = styler.separator();
    let mut cells = vec![format!("SNOOZED {}", snoozed.count)];
    if let Some(next) = snoozed
        .next_wake_at
        .as_deref()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|zoned| zoned.format("%H:%M").to_string())
    {
        cells.push(format!("next {next}"));
    }
    if snoozed.due > 0 {
        cells.push(styler.yellow(&format!("{} due", snoozed.due)));
    }
    if snoozed.blocked > 0 {
        cells.push(styler.dim(&format!("{} blocked", snoozed.blocked)));
    }
    let projected = report.today.count.saturating_add(snoozed.on_clock);
    cells.push(format!(
        "TODAY {}/{} when all wake",
        report.today.count, projected
    ));
    Some(cells.join(&format!(" {sep} ")))
}

fn pad(text: &str, width: usize) -> String {
    let missing = width.saturating_sub(text.chars().count());
    format!("{text}{}", " ".repeat(missing))
}

fn plan_entry_name(
    entry: &super::PlanEntry,
    styler: &Styler,
) -> (String, usize) {
    if let Some(rendered) = swatch_name(&entry.themes, " + ", styler) {
        let visible_width = entry
            .themes
            .iter()
            .map(|theme| theme.name.chars().count() + usize::from(theme.known))
            .sum::<usize>()
            + entry.themes.len().saturating_sub(1) * " + ".chars().count();
        (rendered, visible_width)
    } else {
        (entry.name.clone(), entry.name.chars().count())
    }
}

fn print_error(error: PlanError, output_format: OutputFormat) -> i32 {
    match error {
        PlanError::Io(message) => {
            if output_format == OutputFormat::Json {
                println!(
                    "{}",
                    json!({
                        "ok": false,
                        "schema_version": SCHEMA_VERSION,
                        "error": message,
                    })
                );
            } else {
                eprintln!("bob plan: {message}");
            }
            1
        }
        PlanError::InvalidConfig(message) => {
            if output_format == OutputFormat::Json {
                println!(
                    "{}",
                    json!({
                        "ok": false,
                        "schema_version": SCHEMA_VERSION,
                        "error": message,
                    })
                );
            } else {
                eprintln!("bob plan: invalid plan config: {message}");
            }
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{
        pomodoro_homes::Hue,
        pomodoro_themes::{HueSource, ThemeRef},
    };

    fn reference(name: &str, key: &str, hue: Hue) -> ThemeRef {
        ThemeRef {
            key: key.to_string(),
            name: name.to_string(),
            hue: Some(hue),
            hue_source: HueSource::Hash,
            known: true,
            configured: None,
            start: None,
            end: None,
        }
    }

    #[test]
    fn plan_name_swatches_leave_no_color_text_unchanged() {
        let entry = super::super::PlanEntry {
            line: 1,
            name: "BOB + DECKS".to_string(),
            components: vec!["BOB".to_string(), "DECKS".to_string()],
            themes: vec![
                reference("BOB", "bob", Hue::Magenta),
                reference("DECKS", "decks", Hue::Blue),
            ],
            exempt: false,
            running: false,
            highlight: false,
            time_range: None,
            links: 0,
            homes: None,
        };
        assert_eq!(
            plan_entry_name(&entry, &Styler::plain()),
            ("BOB + DECKS".to_string(), "BOB + DECKS".len())
        );
        let (colored, width) = plan_entry_name(&entry, &Styler::colored());
        assert!(colored.contains("38;5;211m■"));
        assert!(colored.contains(" + "));
        assert!(colored.contains("38;5;33m■"));
        assert_eq!(width, "■BOB + ■DECKS".chars().count());
    }
}
