use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use clap::{Arg, ArgAction, Command as ClapCommand};

use super::{
    capture, capture_pomodoros, config, env as bob_env, plan_budget,
    pomodoro_homes,
};

pub(crate) use capture::session_clock;

#[derive(Debug)]
pub(crate) struct Error {
    code: i32,
    message: String,
}

impl Error {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Default)]
struct Options {
    show_stale: bool,
    verbose: bool,
    gaps: bool,
    worked: bool,
    last: bool,
}

#[derive(Debug)]
struct LedgerPomodoro {
    start: String,
    end: String,
    range: String,
    task: String,
    line: usize,
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let options = match parse_args(args) {
        ParseResult::Run(options) => options,
        ParseResult::Help => {
            print_help();
            return 0;
        }
        ParseResult::Error(error) => {
            print_error(&error);
            return error.code;
        }
    };

    match status(options.verbose, options.show_stale) {
        Ok(Some(output)) => {
            println!("{output}");
            0
        }
        Ok(None) if options.worked || options.gaps || options.last => {
            let day_file = day_file();
            match idle_line(
                &day_file,
                options.verbose,
                options.worked,
                options.gaps,
                options.last,
            ) {
                Ok(Some(line)) => {
                    println!("{line}");
                    0
                }
                Ok(None) => 0,
                Err(error) => {
                    let error = Error::new(
                        1,
                        format!(
                            "failed to read Bob day file {}: {error}",
                            day_file.display()
                        ),
                    );
                    print_error(&error);
                    error.code
                }
            }
        }
        Ok(None) => 0,
        Err(error) => {
            print_error(&error);
            error.code
        }
    }
}

fn idle_line(
    day_file: &Path,
    verbose: bool,
    worked: bool,
    gaps: bool,
    last: bool,
) -> io::Result<Option<String>> {
    let contents = match fs::read_to_string(day_file) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let scan = capture_pomodoros::scan(&contents);
    let minutes =
        capture_pomodoros::completed_summary_for(&scan.entries, &contents)
            .minutes;
    if worked {
        debug(verbose, format_args!("Worked Pomodoro total: {minutes}m"));
    }
    let gaps_text = if gaps {
        let date = day_date(day_file);
        let day_span = capture_pomodoros::day_span_value(
            &contents,
            &scan,
            date,
            bob_env::current_datetime(),
            &BTreeMap::new(),
            None,
        );
        match (
            day_span.get("span").filter(|span| !span.is_null()),
            day_span.get("gaps").and_then(|gaps| gaps.get("minutes")),
            day_span
                .get("display")
                .and_then(|display| display.get("coverage"))
                .and_then(serde_json::Value::as_str),
        ) {
            (Some(_), Some(minutes), Some(coverage)) => {
                let minutes = minutes.as_i64().unwrap_or_default();
                debug(
                    verbose,
                    format_args!("Gap Time: {minutes}m at {coverage} coverage"),
                );
                Some(format!("[GAPS {minutes}m {coverage}]"))
            }
            _ => None,
        }
    } else {
        None
    };
    let last_ledger = if last {
        last_closed_pomodoro(&scan, &contents)
    } else {
        None
    };
    if let Some(ledger) = last_ledger.as_ref() {
        debug(
            verbose,
            format_args!(
                "Last closed Pomodoro: {}-{} {}",
                ledger.start, ledger.end, ledger.task
            ),
        );
    }
    let last_text = last_ledger.as_ref().map(|ledger| {
        let formatted = format_status_task(day_file, &contents, ledger);
        let task_suffix = formatted
            .strip_prefix(&ledger.range)
            .unwrap_or("")
            .to_string();
        format!("[LAST {}]{task_suffix}", ledger.range)
    });
    let mut parts = Vec::new();
    if worked {
        parts.push(format!("[WORKED {minutes}m]"));
    }
    if let Some(gaps) = gaps_text {
        parts.push(gaps);
    }
    if let Some(last) = last_text {
        parts.push(last);
    }
    if parts.is_empty() {
        Ok(None)
    } else {
        Ok(Some(parts.join(" ")))
    }
}

fn last_closed_pomodoro(
    scan: &capture_pomodoros::PomodoroScan,
    contents: &str,
) -> Option<LedgerPomodoro> {
    let mut best: Option<(u32, usize, LedgerPomodoro)> = None;
    for entry in &scan.entries {
        if entry.state != capture_pomodoros::PomodoroState::Completed {
            continue;
        }
        let Some(time_range) = entry.time_range.as_deref() else {
            continue;
        };
        let Some((start, end)) = time_range.split_once('-') else {
            continue;
        };
        let Some(start_minutes) = hhmm_to_minutes(start) else {
            continue;
        };
        let Some(end_minutes) = hhmm_to_minutes(end) else {
            continue;
        };
        let end_key =
            end_minutes + if end_minutes < start_minutes { 1440 } else { 0 };
        let raw_line = contents
            .lines()
            .nth(entry.line.saturating_sub(1))
            .unwrap_or("");
        let Some(body) = completed_ledger_task(raw_line) else {
            continue;
        };
        let Some((raw_range, _, _)) = task_time_range(body) else {
            continue;
        };
        let ledger = LedgerPomodoro {
            start: start.to_string(),
            end: end.to_string(),
            range: time_range.to_string(),
            task: clean_task(body, raw_range),
            line: entry.line,
        };
        let candidate = (end_key, entry.line);
        let is_better = match &best {
            Some((best_end, best_line, _)) => {
                candidate.0 > *best_end
                    || (candidate.0 == *best_end && candidate.1 > *best_line)
            }
            None => true,
        };
        if is_better {
            best = Some((end_key, entry.line, ledger));
        }
    }
    best.map(|(_, _, ledger)| ledger)
}

fn hhmm_to_minutes(hhmm: &str) -> Option<u32> {
    if hhmm.len() != 4 || !hhmm.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let hour: u32 = hhmm[..2].parse().ok()?;
    let minute: u32 = hhmm[2..].parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(hour * 60 + minute)
}

pub(crate) fn run_tmux(args: Vec<OsString>) -> i32 {
    match parse_tmux_args(args) {
        ParseResult::Run(_) => {}
        ParseResult::Help => {
            print_tmux_help();
            return 0;
        }
        ParseResult::Error(error) => {
            print_tmux_error(&error);
            return error.code;
        }
    }

    let status = status_from_env()
        .ok()
        .flatten()
        .filter(|output| !output.is_empty())
        .map(|output| tmux_theme_swatches(&output));
    let meter = budget_meter();
    match (status, meter) {
        (Some(status), Some(meter)) => print!("{status} · {meter} | "),
        (Some(status), None) => print!("{status} | "),
        (None, Some(meter)) => print!("{meter} | "),
        (None, None) => {}
    }

    0
}

/// The plan-budget meter for the tmux segment, read-only and infallible:
/// a missing note or section reads as no meter, while a bad config falls
/// back to the defaults. `bob pomodoro` output is unchanged, and the
/// `BOB_CLI_USE_SCRIPT` script fallback stays budget-less.
fn budget_meter() -> Option<String> {
    let day_file = day_file();
    let contents = fs::read_to_string(&day_file).ok()?;
    // Errors stay swallowed: an invalid plan config falls back to the
    // defaults silently on this surface.
    let plan_config =
        config::load_plan_config(&config::config_path()).unwrap_or_default();
    let daily_key = plan_budget::daily_key_from_path(&day_file);
    let bob_dir = bob_env::bob_dir();
    let vault = plan_budget::off_clock::DiskCloseVault::new(bob_dir.clone());
    let day_relative = day_file
        .strip_prefix(&bob_dir)
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|_| day_file.clone());
    let ledger = plan_budget::off_clock::compute_for_daily_in_vault(
        &vault,
        &day_relative,
        &contents,
        &plan_config,
        daily_key.as_deref(),
    );
    if !ledger.has_section {
        return None;
    }
    let meter = format!("plan {}/{}", ledger.links.count, ledger.links.cap);
    if ledger.status == plan_budget::PlanStatus::Over {
        Some(format!("#[reverse]{meter}#[noreverse]"))
    } else {
        Some(meter)
    }
}

/// Add tmux-native theme swatches only to the tmux surface. The regular
/// `bob pomodoro status` string remains byte-for-byte unchanged.
fn tmux_theme_swatches(status: &str) -> String {
    let color_enabled = bob_env::var_os("NO_COLOR").is_none();
    if !color_enabled {
        return status.to_string();
    }
    let day_file = day_file();
    let Ok(contents) = fs::read_to_string(&day_file) else {
        return status.to_string();
    };
    let Some(ledger) = latest_ledger_pomodoro(&contents) else {
        return status.to_string();
    };
    let scan = capture_pomodoros::scan(&contents);
    let Some(name) = scan
        .entries
        .iter()
        .find(|entry| entry.line == ledger.line)
        .and_then(|entry| entry.name.as_deref())
    else {
        return status.to_string();
    };
    let bob_dir = bob_env::bob_dir();
    let today = day_date(&day_file);
    let Ok(catalog) =
        super::pomodoro_themes::Catalog::load(&bob_dir, today, false)
    else {
        return status.to_string();
    };
    let refs = catalog.theme_refs_for_name(name);
    render_tmux_theme_name(status, name, &refs, color_enabled)
}

fn render_tmux_theme_name(
    status: &str,
    name: &str,
    refs: &[super::pomodoro_themes::ThemeRef],
    color_enabled: bool,
) -> String {
    if !color_enabled
        || !refs.iter().any(|theme| theme.known && theme.hue.is_some())
    {
        return status.to_string();
    }
    let rendered = refs
        .iter()
        .map(|theme| match (theme.known, theme.hue) {
            (true, Some(hue)) => {
                format!("#[fg=colour{}]■#[default]{}", hue.xterm(), theme.name)
            }
            _ => theme.name.clone(),
        })
        .collect::<Vec<_>>()
        .join(" + ");
    let Some(index) = status.rfind(name) else {
        return status.to_string();
    };
    format!(
        "{}{}{}",
        &status[..index],
        rendered,
        &status[index + name.len()..]
    )
}

pub(crate) fn status_from_env() -> Result<Option<String>, Error> {
    status(false, false)
}

fn status(verbose: bool, show_stale: bool) -> Result<Option<String>, Error> {
    let day_file = day_file();
    if !day_file.is_file() {
        debug(
            verbose,
            format_args!("Bob day file does not exist: {}", day_file.display()),
        );
        return Ok(None);
    }

    let contents = fs::read_to_string(&day_file).map_err(|error| {
        Error::new(
            1,
            format!(
                "failed to read Bob day file {}: {error}",
                day_file.display()
            ),
        )
    })?;

    let Some(ledger_pomodoro) = latest_ledger_pomodoro(&contents) else {
        debug(
            verbose,
            format_args!(
                "No Bob ledger pomodoros found in {}",
                day_file.display()
            ),
        );
        return Ok(None);
    };

    debug(
        verbose,
        format_args!(
            "Latest Bob ledger pomodoro: {}-{} {}",
            ledger_pomodoro.start, ledger_pomodoro.end, ledger_pomodoro.task
        ),
    );

    let day_date = day_date(&day_file);
    let end_time = bob_env::parse_hhmm(&ledger_pomodoro.end)
        .ok_or_else(|| Error::new(1, "failed to parse Pomodoro end time"))?;
    let end_datetime = NaiveDateTime::new(day_date, end_time);
    let now = bob_env::current_datetime();
    let now_minus_end = now.signed_duration_since(end_datetime).num_seconds();
    let output = format_status_task(&day_file, &contents, &ledger_pomodoro);

    if now_minus_end > 0 {
        if show_stale || now_minus_end < 600 {
            let overdue_minutes = now_minus_end / 60;
            return Ok(Some(format!(
                "[OVERDUE by {overdue_minutes}m] {output}"
            )));
        }

        return Ok(None);
    }

    let end_minus_now = end_datetime.signed_duration_since(now).num_seconds();
    let minutes_until_due = (end_minus_now / 60) + 1;
    Ok(Some(format!("[<{minutes_until_due}m] {output}")))
}

fn parse_args(args: Vec<OsString>) -> ParseResult {
    let mut options = Options::default();

    for arg in args {
        let arg = bob_env::os_to_string(&arg);
        match arg.as_str() {
            "-h" | "--help" => return ParseResult::Help,
            "-d" | "--debug" | "-v" | "--verbose" => {
                options.verbose = true;
            }
            "-s" | "--show-stale" => {
                options.show_stale = true;
            }
            "-g" | "--gaps" => {
                options.gaps = true;
            }
            "-w" | "--worked" => {
                options.worked = true;
            }
            "-l" | "--last" => {
                options.last = true;
            }
            _ => {
                return ParseResult::Error(Error::new(
                    2,
                    format!("Unexpected argument: {arg}"),
                ));
            }
        }
    }

    ParseResult::Run(options)
}

fn parse_tmux_args(args: Vec<OsString>) -> ParseResult {
    if args.iter().any(|arg| {
        let value = arg.as_os_str();
        value == OsStr::new("--help") || value == OsStr::new("-h")
    }) {
        return ParseResult::Help;
    }

    if let Some(arg) = args.first() {
        return ParseResult::Error(Error::new(
            2,
            format!("Unexpected argument: {}", arg.to_string_lossy()),
        ));
    }

    ParseResult::Run(Options::default())
}

enum ParseResult {
    Run(Options),
    Help,
    Error(Error),
}

fn day_file() -> PathBuf {
    day_file_for(&bob_env::bob_dir())
}

pub(crate) fn day_file_for(bob_dir: &Path) -> PathBuf {
    bob_env::var_os("BOB_DAY_FILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| bob_env::default_day_file(bob_dir))
}

fn day_date(day_file: &Path) -> NaiveDate {
    if let Some(file_name) = day_file.file_name().and_then(|name| name.to_str())
        && let Some(date) = parse_day_file_date(file_name)
    {
        return date;
    }

    bob_env::current_datetime().date()
}

pub(crate) fn parse_day_file_date(file_name: &str) -> Option<NaiveDate> {
    let date_text = file_name.strip_suffix(".md")?;
    let date_text = date_text.strip_suffix("_day").unwrap_or(date_text);
    if date_text.len() != 8
        || !date_text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }

    let year = date_text[..4].parse().ok()?;
    let month = date_text[4..6].parse().ok()?;
    let day = date_text[6..8].parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

fn latest_ledger_pomodoro(contents: &str) -> Option<LedgerPomodoro> {
    let lines = contents.lines().collect::<Vec<_>>();
    let section = pomodoros_section_range(&lines)?;
    let mut last = None;
    let fenced = super::markdown::fenced_lines(&lines, section.clone());

    for (index, line) in lines
        .iter()
        .enumerate()
        .skip(section.start)
        .take(section.len())
    {
        if fenced.contains(&index) {
            continue;
        }
        if let Some(task) = open_ledger_task(line)
            && let Some((raw_range, start, end)) = task_time_range(task)
        {
            let cleaned_task = clean_task(task, raw_range);
            let range = format!("{start}-{end}");
            last = Some(LedgerPomodoro {
                start,
                end,
                range,
                task: cleaned_task,
                line: index + 1,
            });
        }
    }

    last
}

fn format_status_task(
    day_file: &Path,
    contents: &str,
    ledger: &LedgerPomodoro,
) -> String {
    if let Some(chip) = unnamed_home_chip(day_file, contents, ledger) {
        return format_pomodoro(&ledger.range, &chip);
    }
    format_pomodoro(&ledger.range, &ledger.task)
}

fn unnamed_home_chip(
    day_file: &Path,
    contents: &str,
    ledger: &LedgerPomodoro,
) -> Option<String> {
    let scan = capture_pomodoros::scan(contents);
    let entry = scan
        .entries
        .iter()
        .find(|entry| entry.line == ledger.line)?;
    if entry.name.is_some() {
        return None;
    }
    let bob_dir = bob_env::bob_dir();
    let daily_path = day_file.strip_prefix(&bob_dir).unwrap_or(day_file);
    let mut resolver = pomodoro_homes::HomeResolver::new(
        pomodoro_homes::DiskHomeSource::new(bob_dir),
    );
    let closed = entry.state == capture_pomodoros::PomodoroState::Completed;
    pomodoro_homes::attribute_ledger_entry(
        contents,
        entry.line,
        None,
        closed,
        None,
        daily_path,
        &mut resolver,
    )
    .homes
    .chip
}

pub(crate) fn pomodoros_section_range(lines: &[&str]) -> Option<Range<usize>> {
    let mut section_start = None;
    let frontmatter_end =
        super::markdown::strictly_closed_frontmatter_end(lines);
    let mut fence = None;

    for (index, line) in lines.iter().enumerate() {
        if frontmatter_end.is_some_and(|end| index <= end) {
            continue;
        }

        if let Some(open_fence) = fence {
            if super::markdown::closes_fence(line, open_fence) {
                fence = None;
            }
            continue;
        }
        if let Some(open_fence) = super::markdown::fence_marker(line) {
            fence = Some(open_fence);
            continue;
        }

        if let Some(start) = section_start {
            if is_level_two_heading(line) {
                return Some(start..index);
            }
        } else if is_pomodoros_heading(line) {
            section_start = Some(index + 1);
        }
    }

    section_start.map(|start| start..lines.len())
}

pub(crate) fn is_pomodoros_heading(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("##") else {
        return false;
    };
    let rest = trim_one_or_more_spaces(rest);
    let Some(rest) = rest.and_then(|text| text.strip_prefix("Pomodoros"))
    else {
        return false;
    };

    rest.is_empty() || rest.starts_with(char::is_whitespace)
}

pub(crate) fn is_level_two_heading(line: &str) -> bool {
    line.strip_prefix("##")
        .and_then(trim_one_or_more_spaces)
        .is_some()
}

fn trim_one_or_more_spaces(value: &str) -> Option<&str> {
    let trimmed = value.trim_start();
    (trimmed.len() < value.len()).then_some(trimmed)
}

pub(crate) fn open_ledger_task(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let rest = line.strip_prefix('-')?;
    let rest = trim_one_or_more_spaces(rest)?;

    if let Some(after_open) = rest.strip_prefix('[') {
        let close_index = after_open.find(']')?;
        let checkbox = &after_open[..close_index];
        let task = trim_one_or_more_spaces(&after_open[close_index + 1..])?;
        if checkbox.trim().eq_ignore_ascii_case("x") || checkbox.trim() == "-" {
            return None;
        }
        return Some(task.trim_end());
    }

    None
}

pub(crate) fn completed_ledger_task(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let rest = line.strip_prefix('-')?;
    let rest = trim_one_or_more_spaces(rest)?;
    let after_open = rest.strip_prefix('[')?;
    let close_index = after_open.find(']')?;
    let checkbox = &after_open[..close_index];
    if !checkbox.trim().eq_ignore_ascii_case("x") {
        return None;
    }
    trim_one_or_more_spaces(&after_open[close_index + 1..]).map(str::trim_end)
}

pub(crate) fn task_time_range(task: &str) -> Option<(&str, String, String)> {
    let mut search_start = 0;
    while let Some(open_offset) = task[search_start..].find('(') {
        let open = search_start + open_offset;
        let after_open = open + '('.len_utf8();
        let close_offset = task[after_open..].find(')')?;
        let close = after_open + close_offset;
        let inside = &task[after_open..close];

        if let Some((start, end)) = parse_parenthetical_time_range(inside) {
            let raw_range = &task[open..close + ')'.len_utf8()];
            return Some((raw_range, start, end));
        }

        search_start = close + ')'.len_utf8();
    }

    None
}

fn parse_parenthetical_time_range(inside: &str) -> Option<(String, String)> {
    let (raw_start, raw_end) = inside.split_once('-')?;
    let raw_start = raw_start.trim();
    let (raw_start, bold) = if let Some(start) = raw_start.strip_prefix("**") {
        (start, true)
    } else {
        (raw_start, false)
    };
    let start = normalized_hhmm(raw_start.trim())?;
    let end = normalized_leading_hhmm(raw_end, bold)?;

    Some((start, end))
}

fn normalized_hhmm(value: &str) -> Option<String> {
    let time = bob_env::parse_hhmm(value)?;
    Some(format!("{:02}{:02}", time.hour(), time.minute()))
}

fn normalized_leading_hhmm(value: &str, bold: bool) -> Option<String> {
    let trimmed = value.trim_start();
    let end = trimmed
        .find(|character: char| {
            !(character.is_ascii_digit() || character == ':')
        })
        .unwrap_or(trimmed.len());

    if end == 0 {
        return None;
    }

    let mut rest = &trimmed[end..];
    if bold {
        rest = rest.strip_prefix("**")?;
    } else if rest.starts_with("**") {
        return None;
    }

    if !rest.is_empty() && !rest.chars().next().is_some_and(char::is_whitespace)
    {
        return None;
    }

    normalized_hhmm(&trimmed[..end])
}

fn clean_task(task: &str, raw_range: &str) -> String {
    let without_range = task.replacen(raw_range, "", 1);
    let without_bracket_fields = remove_field_links(&without_range);
    compress_whitespace(&without_bracket_fields)
}

fn remove_field_links(task: &str) -> String {
    let mut output = String::with_capacity(task.len());
    let mut index = 0;

    while index < task.len() {
        let remaining = &task[index..];
        let Some(open_offset) = remaining.find('[') else {
            output.push_str(remaining);
            break;
        };

        let open = index + open_offset;
        output.push_str(&task[index..open]);

        let double_bracket = task[open..].starts_with("[[");
        let content_start = open + if double_bracket { 2 } else { 1 };
        let close_pattern = if double_bracket { "]]" } else { "]" };
        let Some(close_offset) = task[content_start..].find(close_pattern)
        else {
            output.push_str(&task[open..]);
            break;
        };

        let close = content_start + close_offset + close_pattern.len();
        let content = &task[content_start..content_start + close_offset];
        if is_field_link(content) {
            index = close;
        } else {
            output.push_str(&task[open..close]);
            index = close;
        }
    }

    output
}

fn is_field_link(content: &str) -> bool {
    let Some((name, _)) = content.split_once("::") else {
        return false;
    };

    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
        })
}

fn compress_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_pomodoro(range: &str, task: &str) -> String {
    if task.is_empty() {
        range.to_string()
    } else {
        format!("{range} {task}")
    }
}

fn debug(enabled: bool, args: std::fmt::Arguments<'_>) {
    if enabled {
        eprintln!("bob pomodoro status: debug: {args}");
    }
}

fn print_error(error: &Error) {
    eprintln!("bob pomodoro status: error: {}", error.message);
}

fn print_tmux_error(error: &Error) {
    eprintln!("bob pomodoro tmux: error: {}", error.message);
    eprintln!("Try 'bob pomodoro tmux --help' for more information.");
}

pub(crate) fn completion_descriptor() -> ClapCommand {
    ClapCommand::new("bob pomodoro status")
        .about("Show the current Pomodoro status")
        .disable_help_flag(true)
        .arg(
            Arg::new("debug")
                .long("debug")
                .short('d')
                .action(ArgAction::SetTrue)
                .help("Enable debug tracing"),
        )
        .arg(
            Arg::new("gaps")
                .long("gaps")
                .short('g')
                .action(ArgAction::SetTrue)
                .help("Print today's settled Gap Time when no Pomodoro status prints"),
        )
        .arg(
            Arg::new("help")
                .long("help")
                .short('h')
                .action(ArgAction::Help)
                .help("Show this help message and exit"),
        )
        .arg(
            Arg::new("last")
                .long("last")
                .short('l')
                .action(ArgAction::SetTrue)
                .help(
                    "Print today's last closed Pomodoro when no status line prints",
                ),
        )
        .arg(
            Arg::new("show-stale")
                .long("show-stale")
                .short('s')
                .action(ArgAction::SetTrue)
                .help("Show open Pomodoros after the stale cutoff"),
        )
        .arg(
            Arg::new("verbose")
                .long("verbose")
                .short('v')
                .action(ArgAction::SetTrue)
                .help("Enable verbose debug output"),
        )
        .arg(
            Arg::new("worked")
                .long("worked")
                .short('w')
                .action(ArgAction::SetTrue)
                .help("Print today's worked minutes when no Pomodoro status prints"),
        )
}

pub(crate) fn tmux_completion_descriptor() -> ClapCommand {
    ClapCommand::new("bob pomodoro tmux")
        .about("Print Pomodoro status for tmux")
        .disable_help_flag(true)
        .arg(
            Arg::new("help")
                .long("help")
                .short('h')
                .action(ArgAction::Help)
                .help("Show this help message and exit"),
        )
}

pub(crate) fn help_text() -> String {
    "\
usage: bob pomodoro [status] [-d|--debug] [-g|--gaps] [-l|--last]
       [-s|--show-stale] [-v|--verbose] [-w|--worked]
       bob pomodoro status -h

Show the current Pomodoro status from today's Bob daily note.

The command prints the latest open Pomodoro ledger entry with the remaining
time or recent overdue status. It exits successfully with no output when the
daily note is missing, has no open Pomodoro, or the Pomodoro is more than nine
minutes overdue. Pass --show-stale when a consumer needs to distinguish an old
open Pomodoro from no open Pomodoro.

Pass --worked when a consumer wants today's worked time instead of empty output:
whenever no status line would print, the command prints `[WORKED <minutes>m]`,
the minutes in today's closed worked Pomodoros (each row's recorded `[t:: ]`
or stopwatch duration). Off-clock rows (`[off:: Nm]`) are omitted; older bare
timed rows keep their off-clock meaning. A missing daily note reports
`[WORKED 0m]`. `--worked` is native-only; the `BOB_CLI_USE_SCRIPT` script
fallback rejects it.

Pass --gaps when a consumer wants today's settled Gap Time instead of empty
output. When a timed session gives the day a span, the command prints
`[GAPS <minutes>m <coverage>%]`; it omits the token when there is no span.
Coverage counts both worked and off-clock timed rows, while the open gap is
reported separately and is not included in Gap Time. `--gaps` is native-only;
the `BOB_CLI_USE_SCRIPT` script fallback rejects it.

Pass --last when a consumer wants today's last closed Pomodoro instead of empty
output: whenever no status line would print, the command appends
`[LAST HHMM-HHMM] TASK`, where TASK is the status line's task text for that row
(the cleaned `— NAME`, the derived home chip for an unnamed linked session, or
nothing). With --worked and --last, both print on one line, worked first:
`[WORKED 80m] [LAST 1430-1530] — GYM`. `--gaps` appears between WORKED and
LAST when those flags are combined. Last means the latest end time in today's
note (a midnight-wrapped range ends the next day, so it sorts last; equal ends go
to the later line); canceled rows and placeholders never count. Any closed timed
row counts, including off-clock sessions. A missing daily note behaves the same
way. --last is native-only; the `BOB_CLI_USE_SCRIPT` script fallback rejects it.

environment:
  BOB_DAY_FILE  exact daily note path to read
  BOB_DIR       Bob vault root used to find the default daily note
  BOB_NOW       override the current timestamp for status calculations

options:
  -d, --debug       enable debug tracing
  -g, --gaps        print today's settled Gap Time when no Pomodoro status prints
  -h, --help        show this help message and exit
  -l, --last        print today's last closed Pomodoro when no status line prints
  -s, --show-stale  show open Pomodoros after the stale cutoff
  -v, --verbose     enable verbose debug output
  -w, --worked      print today's worked minutes when no Pomodoro status prints"
        .to_string()
}

pub(crate) fn tmux_help_text() -> String {
    "\
usage: bob pomodoro tmux
       bob pomodoro tmux -h

Print the current Pomodoro status in tmux status-line format.

When an active or recently overdue Pomodoro exists, the output is the regular
Pomodoro status followed by ` | `. Missing or stale Pomodoros produce no
status. When today's daily note has a Pomodoros section, the plan-budget
meter `plan L/Lc` is appended after the status (or alone when there
is no status), wrapped in `#[reverse]...#[noreverse]` when over the cap.
With `BOB_CLI_USE_SCRIPT=1` the script fallback stays budget-less.
Each known, non-exempt name component gets a tmux `■` swatch; `NO_COLOR`
leaves the status text unchanged.

environment:
  BOB_CONFIG_FILE  exact Bob config file; defaults to ~/.config/bob/config.yml
  BOB_DAY_FILE  exact daily note path to read
  BOB_DIR       Bob vault root used to find the default daily note
  BOB_NOW       override the current timestamp for status calculations
  NO_COLOR      disable theme swatches

options:
  -h, --help     show this help message and exit"
        .to_string()
}

fn print_help() {
    println!("{}", help_text());
}

fn print_tmux_help() {
    println!("{}", tmux_help_text());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_ledger_parser_only_accepts_x_checkbox_entries() {
        assert_eq!(
            completed_ledger_task("- [x] Finished (0900-0930)"),
            Some("Finished (0900-0930)")
        );
        assert_eq!(completed_ledger_task("- [X] Finished"), Some("Finished"));
        for line in ["- [ ] Open", "- [-] Canceled", "- Plain entry"] {
            assert_eq!(completed_ledger_task(line), None);
        }
    }

    #[test]
    fn open_ledger_parser_requires_an_open_checkbox() {
        assert_eq!(
            open_ledger_task("- [ ] Open (0900-0930)"),
            Some("Open (0900-0930)")
        );
        for line in ["- [-] Canceled", "- [x] Done", "- Plain note"] {
            assert_eq!(open_ledger_task(line), None);
        }
    }

    #[test]
    fn unclosed_frontmatter_delimiter_is_content() {
        let lines = ["---", "## Pomodoros", "- [ ] Open"];
        assert_eq!(pomodoros_section_range(&lines), Some(2..3));
    }

    #[test]
    fn tmux_theme_swatches_are_additive_and_no_color_is_byte_identical() {
        let theme = super::super::pomodoro_themes::ThemeRef {
            key: "bob".to_string(),
            name: "BOB".to_string(),
            hue: Some(super::super::pomodoro_homes::Hue::Aqua),
            hue_source: super::super::pomodoro_themes::HueSource::Area,
            known: true,
            configured: None,
            start: None,
            end: None,
        };
        let status = "[<5m] 0900-0925 Build BOB — BOB";
        assert_eq!(
            render_tmux_theme_name(status, "BOB", &[theme.clone()], true),
            "[<5m] 0900-0925 Build BOB — #[fg=colour36]■#[default]BOB"
        );
        assert_eq!(
            render_tmux_theme_name(status, "BOB", &[theme], false),
            status
        );
    }
}
