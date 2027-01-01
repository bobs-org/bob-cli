//! The arguments of `bob ideas list`, `check`, and `sync`.

use std::{ffi::OsString, path::PathBuf};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::{json, Value};

use super::{check, list, sync};
use crate::native::{
    env as bob_env, task_tidy::SettleDuration, vault_rewrite::TxnFailure,
};

const COMMAND_NAME: &str = "bob ideas";

pub(crate) fn build_cli_check() -> ClapCommand {
    ClapCommand::new("bob ideas check")
        .about("Check the pairs and the tasks in them")
        .long_about(
            "Report what is wrong with idea notes. Errors are a pair whose two links do not agree and a block ID that both notes use. Warnings are a task with two priorities, a task Bob cannot move, and a task in the wrong note, which is normal until the next sync. Exits 1 only on errors. This command is read-only and runs on any machine.",
        )
        .after_help(
            "Examples:\n  bob ideas check\n  bob ideas check -f json\n\nSee docs/idea-notes.md for the reason codes.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_list() -> ClapCommand {
    ClapCommand::new("bob ideas list")
        .about("List each pair with its parked tasks (default)")
        .long_about(
            "List each note that has an idea note, with the open tasks per priority level, the tasks due today, and how many tasks wait to move. Below them are the areas and projects without one that hold 20 or more parked tasks. This command is read-only and runs on any machine. Bare `bob ideas` runs this command.",
        )
        .after_help(
            "Examples:\n  bob ideas\n  bob ideas list -f json\n\nSee docs/idea-notes.md for the idea note contract.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_sync() -> ClapCommand {
    ClapCommand::new("bob ideas sync")
        .about("Move parked tasks to the idea note and the others home")
        .long_about(
            "Move each task of a pair to the note it belongs in: Blocked tasks with one priority to the idea note, and the others home. Links and dependencies follow, and the idea note is grouped by priority. A run with nothing to do takes no lock and writes nothing. Otherwise it syncs, writes everything in one commit, and syncs again. Only the machine that is enrolled for the note queue moves tasks. Without one, a machine in notes.servers refuses. A preview runs anywhere. A task Bob cannot move stays where it is and is listed with the reason. Exits 0 even then, and 1 when the run failed.",
        )
        .after_help(
            "Examples:\n  bob ideas sync -n              Preview the moves\n  bob ideas sync                 Move the tasks in one commit\n  bob ideas sync -s 10m          Leave recently edited pairs for a later run\n  bob ideas sync -m 100          Allow more than 25 moves\n  bob ideas sync -f json         Print the result as JSON\n\nSee docs/idea-notes.md for where a task lives.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .short('n')
                .action(ArgAction::SetTrue)
                .help("Show what would move; take no lock and write nothing"),
        )
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("max")
                .long("max")
                .short('m')
                .value_name("N")
                .value_parser(clap::value_parser!(usize))
                .help(format!(
                    "Stop before writing when more than N tasks would move [default: {}]",
                    sync::DEFAULT_MAX
                )),
        )
        .arg(
            Arg::new("settle")
                .long("settle")
                .short('s')
                .value_name("DURATION")
                .value_parser(clap::value_parser!(SettleDuration))
                .help("Leave pairs changed within DURATION (e.g. 10m, 1h) for a later run"),
        )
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
        .default_value("human")
        .value_parser(["human", "json"])
        .help("Output format: human or json")
}

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

/// Parse, or print what clap has to say and return its exit code.
fn parse(
    mut command: ClapCommand,
    args: Vec<OsString>,
) -> Result<ArgMatches, i32> {
    let name = OsString::from(command.get_name());
    command
        .try_get_matches_from_mut(std::iter::once(name).chain(args))
        .map_err(|error| {
            let code = error.exit_code();
            if let Err(print_error) = error.print()
                && print_error.kind() != std::io::ErrorKind::BrokenPipe
            {
                eprintln!(
                    "{COMMAND_NAME}: failed to print command-line error: {print_error}"
                );
            }
            code
        })
}

fn vault_from(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(|path| bob_env::expand_tilde(&PathBuf::from(path)))
        .unwrap_or_else(bob_env::bob_dir)
}

fn is_json(matches: &ArgMatches) -> bool {
    matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json")
}

/// Show a report that could not be made.
fn fail(command: &str, json: bool, failure: &TxnFailure) -> i32 {
    if json {
        let payload: Value = json!({
            "schema_version": 1,
            "ok": false,
            "command": command,
            "error": sync::failure_json(failure),
        });
        println!("{payload}");
    } else {
        sync::print_failure(failure);
    }
    1
}

pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    let matches = match parse(build_cli_list(), args) {
        Ok(matches) => matches,
        Err(code) => return code,
    };
    let json = is_json(&matches);
    match list::read(&vault_from(&matches)) {
        Ok(report) if json => println!("{}", report.to_json()),
        Ok(report) => report.print(),
        Err(failure) => return fail("list", json, &failure),
    }
    0
}

pub(crate) fn run_check(args: Vec<OsString>) -> i32 {
    let matches = match parse(build_cli_check(), args) {
        Ok(matches) => matches,
        Err(code) => return code,
    };
    let json = is_json(&matches);
    match check::read(&vault_from(&matches)) {
        Ok(report) => {
            if json {
                println!("{}", report.to_json());
            } else {
                report.print();
            }
            report.exit_code()
        }
        Err(failure) => fail("check", json, &failure),
    }
}

pub(crate) fn run_sync(args: Vec<OsString>) -> i32 {
    let matches = match parse(build_cli_sync(), args) {
        Ok(matches) => matches,
        Err(code) => return code,
    };
    let json = is_json(&matches);
    let options = sync::Options {
        dry_run: matches.get_flag("dry-run"),
        max: matches
            .get_one::<usize>("max")
            .copied()
            .unwrap_or(sync::DEFAULT_MAX),
        settle: matches.get_one::<SettleDuration>("settle").cloned(),
        json,
    };
    let report = sync::run(&vault_from(&matches), &options);
    if json {
        println!("{}", report.to_json());
    } else {
        report.print();
    }
    report.exit_code()
}
