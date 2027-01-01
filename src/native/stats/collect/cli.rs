//! `bob stats collect`.

use std::{ffi::OsString, iter, path::PathBuf};

use chrono::NaiveDate;
use clap::{Arg, ArgAction, ArgMatches, Command as ClapCommand};

use super::{
    days::Window,
    output::{day_lines, report_json, summary_lines},
    run_standalone, wrong_host,
};
use crate::native::{
    config::{config_path, load_stats_config},
    env as bob_env, ob,
    stats::{
        cli::{
            bob_dir_arg, format_arg, help_arg, print_clap_error,
            print_stats_error, OutputFormat,
        },
        error::StatsError,
        range::parse_iso_date,
    },
    style::Styler,
    vault_sync::{hostname_slug, vault_identity_problem},
};

const NAME: &str = "bob stats collect";

const AFTER_HELP: &str = "\
Bob runs each source in stats.collect.sources once per day it needs, then
writes the tallies it could confirm. A tally it could not confirm stays
blank and is never written as zero, and its details stay blank with it. Today is never collected, and a missing
daily note is never created. `bob nightly` runs the same collection.

Without --range, Bob fills blanks in the last 7 finished days and counts the
last 2 again.

Examples:
  bob stats collect -n
  bob stats collect
  bob stats collect -r 2026-09-28..2026-12-30
  bob stats collect -r 2026-12-30 -R

Environment:
  BOB_CONFIG_FILE  Exact Bob config file; defaults to ~/.config/bob/config.yml
  BOB_DIR          Bob vault root when --bob-dir is omitted
  BOB_NOW          Local datetime override that pins today
  BOB_PROGRESS     Set to 1 to print progress when stderr is not a terminal
  NO_COLOR         Disable colored output

Exit codes:
  0  every wanted tally is present
  1  some tallies are still blank, or the write failed
  2  usage or config error, or the wrong host

See docs/stats.md for the config and the collection rules.";

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new(NAME)
        .about("Collect daily tallies into finished days' notes")
        .long_about(
            "Collect the tallies configured under stats.numbers and write \
            them as properties in each finished day's note. Only the host \
            named by stats.collect.host may write.",
        )
        .after_help(AFTER_HELP)
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg(false))
        .arg(help_arg())
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .short('n')
                .action(ArgAction::SetTrue)
                .help("Run the sources and show each change, writing nothing"),
        )
        .arg(
            Arg::new("range")
                .long("range")
                .short('r')
                .value_name("DAYS")
                .help("Fill blanks in one day or START..END (YYYY-MM-DD)"),
        )
        .arg(
            Arg::new("replace")
                .long("replace")
                .short('R')
                .action(ArgAction::SetTrue)
                .requires("range")
                .help("Count one day again and replace its values"),
        )
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let matches = match command()
        .try_get_matches_from(iter::once(OsString::from(NAME)).chain(args))
    {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error, NAME),
    };
    let format = OutputFormat::from_matches(&matches);
    match execute(&matches, format) {
        Ok(code) => code,
        Err(error) => print_stats_error(&error, format, NAME),
    }
}

fn execute(
    matches: &ArgMatches,
    format: OutputFormat,
) -> Result<i32, StatsError> {
    let json = format == OutputFormat::Json;
    let dry_run = matches.get_flag("dry-run");
    let vault = matches
        .get_one::<OsString>("bob-dir")
        .map(|path| bob_env::expand_tilde(&PathBuf::from(path)))
        .unwrap_or_else(bob_env::bob_dir);
    let today = bob_env::current_datetime().date();
    let window = window_from(
        matches.get_one::<String>("range").map(String::as_str),
        matches.get_flag("replace"),
        today,
    )?;
    let config = load_stats_config(&config_path())?;
    if !config.numbers.problems.is_empty() {
        let problems: Vec<_> = config
            .numbers
            .problems
            .iter()
            .map(|problem| problem.message.as_str())
            .collect();
        return Err(StatsError::config(format!(
            "{}; nothing was collected",
            problems.join("; ")
        )));
    }
    let host = hostname_slug();
    let styler = Styler::detect();
    let mut warnings = Vec::new();
    let configured = config.numbers.collected().next().is_some();
    if configured && let Some(reason) = wrong_host(&config, &host) {
        if !dry_run {
            return Err(StatsError::usage(format!(
                "{reason}; run this command there, or add -n to preview"
            )));
        }
        warnings.push(format!("{reason}; these counts may be incomplete"));
    }
    if !vault.is_dir() {
        return Err(StatsError::io(format!(
            "no Bob vault at {}",
            vault.display()
        )));
    }
    // Refuse a vault the write could not sync before the slow part.
    if !dry_run && let Some(problem) = vault_identity_problem(&vault) {
        return Err(StatsError::usage(format!(
            "{problem}; point BOB_DIR at the vault passed with -b"
        )));
    }
    if !json {
        for warning in &warnings {
            println!("{} {warning}", styler.yellow("!"));
        }
        if !configured {
            println!("no collected tallies are configured");
            return Ok(0);
        }
    }
    let mut report = run_standalone(
        &vault,
        &config,
        window,
        today,
        dry_run,
        json,
        &ob::child_env(),
        |days| {
            if !json {
                for day in days {
                    print!("{}", day_lines(day, dry_run, &styler));
                }
            }
        },
    );
    if json {
        warnings.append(&mut report.warnings);
        report.warnings = warnings;
        println!("{}", report_json(&report, &host));
    } else {
        print!("{}", summary_lines(&report, &styler));
        for warning in &report.warnings {
            println!("{} {warning}", styler.yellow("!"));
        }
        if let Some(failure) = &report.failure {
            eprintln!("{NAME}: {}", failure.message);
            if let Some(hint) = &failure.hint {
                eprintln!("  {hint}");
            }
        }
    }
    Ok(report.exit_code())
}

fn window_from(
    range: Option<&str>,
    replace: bool,
    today: NaiveDate,
) -> Result<Window, StatsError> {
    let Some(range) = range else {
        return Ok(Window::Nightly);
    };
    let (start, end) = range.split_once("..").unwrap_or((range, range));
    let (Some(start), Some(end)) = (parse_iso_date(start), parse_iso_date(end))
    else {
        return Err(StatsError::usage(format!(
            "--range must be YYYY-MM-DD or YYYY-MM-DD..YYYY-MM-DD; got {range:?}"
        )));
    };
    if end < start {
        return Err(StatsError::usage(format!(
            "--range ends before it starts: {range}"
        )));
    }
    if start >= today {
        return Err(StatsError::usage(format!(
            "--range has no finished day; today is {today}"
        )));
    }
    match (replace, start == end) {
        (false, _) => Ok(Window::Fill { start, end }),
        (true, true) => Ok(Window::Replace(start)),
        (true, false) => {
            Err(StatsError::usage("--replace needs a one-day --range"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    #[test]
    fn ranges_name_finished_days() {
        let window = |range, replace| window_from(range, replace, day(31));
        assert_eq!(window(None, false), Ok(Window::Nightly));
        assert_eq!(
            window(Some("2026-12-30"), false),
            Ok(Window::Fill {
                start: day(30),
                end: day(30)
            })
        );
        assert_eq!(
            window(Some("2026-12-01..2026-12-30"), false),
            Ok(Window::Fill {
                start: day(1),
                end: day(30)
            })
        );
        assert_eq!(
            window(Some("2026-12-30"), true),
            Ok(Window::Replace(day(30)))
        );
        for (range, replace) in [
            ("7d", false),
            ("2026-12-30..2026-12-01", false),
            ("2026-12-31", false),
            ("2026-12-01..2026-12-30", true),
        ] {
            let error = window(Some(range), replace).unwrap_err();
            assert_eq!(error.exit_code(), 2, "{range}");
        }
    }
}
