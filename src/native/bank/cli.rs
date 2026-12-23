//! `bob bank` list, report, ensure, ack, and check.

use std::{
    collections::{BTreeSet, HashMap},
    ffi::OsString,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};

use super::{
    ack, charts, check, config_report, config_update, dates, ensure, flag,
    import_delete, import_run, list, output, report, scan, status,
    subscriptions_report,
};
use crate::native::{
    env as bob_env, host_paths,
    rerun_line::RerunLine,
    task_todos::confirm::{self, AgentTodoReport, Approval},
};

const COMMAND_NAME: &str = "bob bank";

fn print_clap_error(error: clap::Error) -> i32 {
    let code = error.exit_code();
    if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!(
            "{COMMAND_NAME}: failed to print command-line error: {print_error}"
        );
    }
    code
}

fn run_with(
    mut command: ClapCommand,
    args: Vec<OsString>,
    execute: fn(&ArgMatches) -> i32,
) -> i32 {
    let name = command.get_name().to_owned();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(name)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    execute(&matches)
}

pub(crate) fn run_check(args: Vec<OsString>) -> i32 {
    run_with(build_cli_check(), args, execute_check)
}

pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    run_with(build_cli_list(), args, execute_list)
}

pub(crate) fn run_report(args: Vec<OsString>) -> i32 {
    run_with(build_cli_report(), args, execute_report)
}

pub(crate) fn run_subscriptions(args: Vec<OsString>) -> i32 {
    run_with(build_cli_subscriptions(), args, execute_subscriptions)
}

pub(crate) fn run_config(args: Vec<OsString>) -> i32 {
    run_with(build_cli_config(), args, execute_config)
}

pub(crate) fn run_ensure(args: Vec<OsString>) -> i32 {
    run_with(build_cli_ensure(), args, execute_ensure)
}

pub(crate) fn run_ack(args: Vec<OsString>) -> i32 {
    run_with(build_cli_ack(), args, execute_ack)
}

pub(crate) fn run_flag(args: Vec<OsString>) -> i32 {
    run_with(build_cli_flag(), args, execute_flag)
}

pub(crate) fn run_import(args: Vec<OsString>) -> i32 {
    run_with(build_cli_import(), args, execute_import)
}

pub(crate) fn build_cli_check() -> ClapCommand {
    ClapCommand::new("bob bank check")
        .about("Check bank notes against the contract")
        .long_about(
            "Findings grouped by note, then day, plus an error/warning summary. Exits 1 on any error, 0 otherwise. This command is read-only. With no bank.md and no bank/ folder, prints a teaching empty state and exits 0.",
        )
        .after_help(
            "Examples:\n  bob bank check\n  bob bank check -f json\n\nSee docs/bank.md for the bank contract.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_list() -> ClapCommand {
    ClapCommand::new("bob bank list")
        .about("List waiting bank rows (default)")
        .long_about(
            "The waiting queue across every month, grouped by day, oldest first. Bare `bob bank` runs this command. `-a` shows all rows; `-F` shows actively flagged rows oldest first; `-m` limits the output to one month. This command is read-only. With no bank.md and no bank/ folder, prints a teaching empty state and exits 0.",
        )
        .after_help(
            "Examples:\n  bob bank\n  bob bank list\n  bob bank list -a\n  bob bank list -F\n  bob bank list -m 2026-11 -f json\n\nSee docs/bank.md for the bank contract.",
        )
        .disable_help_flag(true)
        .arg(all_arg())
        .arg(bob_dir_arg())
        .arg(flagged_arg())
        .arg(format_arg())
        .arg(month_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_report() -> ClapCommand {
    ClapCommand::new("bob bank report")
        .about("Report bank totals for a day, week, month, quarter, year, or all time")
        .long_about(
            "Every total is computed from rows at read time; rows on cash-kind accounts and rows with [cat:: transfer] are kept apart. Takes at most one of -D/--day, -m/--month, -p/--period, -w/--week, -y/--year and defaults to the current month. `-D` yields one day; `-p` reports one stats-strip period (a day, an ISO week, a quarter, an ISO week-year, or all time over the bank's own history). `-p 2026` is the ISO week-year; `-y 2026` is the calendar year. `-s` omits per-day rows. `-c` adds `charts`, the child-period cashflow and category aggregate on the period's Stats Strip axis (days of a week, weeks of a quarter or ISO week-year, quarters of all time); it needs `-w` or a `-p` week, quarter, ISO week-year, or all, and exits 2 otherwise. This command is read-only. With no bank.md and no bank/ folder, prints a teaching empty state and exits 0.",
        )
        .after_help(
            "Examples:\n  bob bank report\n  bob bank report -m 2026-11\n  bob bank report -w 2026-W46 -f json\n  bob bank report -D 2026-11-14\n  bob bank report -p 2026-Q4 -s -f json\n  bob bank report -p 2026-Q4 -s -c -f json\n  bob bank report -p all -s\n\nSee docs/bank.md for the totals contract.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(charts_arg())
        .arg(day_arg())
        .arg(format_arg())
        .arg(month_arg())
        .arg(period_arg())
        .arg(summary_arg())
        .arg(week_arg())
        .arg(year_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_subscriptions() -> ClapCommand {
    ClapCommand::new("bob bank subscriptions")
        .about("Report subscription records with their charge ledgers")
        .long_about(
            "Every discretionary recurring charge with its ledger: status groups in action order, the monthly and yearly estimates, and the subscription findings. Cancelled records stay hidden unless -a is given or a finding names them. This command is read-only. With no subscription album yet, prints a teaching empty state and exits 0.",
        )
        .after_help(
            "Examples:\n  bob bank subscriptions\n  bob bank subscriptions -a\n  bob bank subscriptions -f json\n\nSee docs/bank.md for the subscriptions contract.",
        )
        .disable_help_flag(true)
        .arg(show_all_arg())
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_config() -> ClapCommand {
    ClapCommand::new("bob bank config")
        .about("Show or update the bank configuration")
        .long_about(
            "Read or write the bank: mapping. Bare `bob bank config` runs the read-only `show`. `update` applies a guarded JSON envelope of category and group ops: dry-run takes no lock, apply re-plans inside the vault lock, writes one file, verifies the post-image fingerprint, and makes one scoped `bank: config` commit. Labels never reach argv.",
        )
        .after_help(
            "Examples:\n  bob bank config\n  bob bank config -f json\n  bob bank config show -b ~/bob -f json\n  bob bank config update -d -i envelope.json\n  cat envelope.json | bob bank config update -f json\n\nSee docs/bank.md for the setup and JSON contract.",
        )
        .disable_help_flag(true)
        .subcommand_required(false)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .subcommand(
            ClapCommand::new("show")
                .about("Show the effective bank setup (default)")
                .disable_help_flag(true)
                .arg(bob_dir_arg())
                .arg(format_arg())
                .arg(help_arg()),
        )
        .subcommand(
            ClapCommand::new("update")
                .about("Apply a guarded JSON envelope to bank:")
                .long_about(
                    "Apply ordered category and group ops from a JSON envelope: {schema_version, expect, ops}. `-i -` reads stdin, and omitted `-i` has the same meaning. An empty ops list is a valid no-op. Dry run (`-d`) previews diffs without a lock, commit, or sync. Apply takes the shared vault lock, pre-syncs, replans fresh, writes bank.md, verifies the installed fingerprint, and makes one scoped `bank: config (…)` commit. Validation or semantic refusal exits 2; runtime, lock, or transaction failures exit 1.",
                )
                .after_help(
                    "Examples:\n  bob bank config update -d -i envelope.json\n  cat envelope.json | bob bank config update -f json\n  bob bank config update -i envelope.json\n\nSee docs/bank.md for the update envelope, ops, and refusal codes.",
                )
                .disable_help_flag(true)
                .arg(bob_dir_arg())
                .arg(dry_run_arg())
                .arg(format_arg())
                .arg(help_arg())
                .arg(input_arg()),
        )
}

pub(crate) fn build_cli_ensure() -> ClapCommand {
    ClapCommand::new("bob bank ensure")
        .about("Ensure the month note and day heading exist")
        .long_about(
            "Creates the folder, month note, and day heading on demand; idempotent. Prints the path and the line where the next row goes (after the day's last row, or the blank line under the heading). A guarded write with no commit. Exits 2 on an invalid day or configuration.",
        )
        .after_help(
            "Examples:\n  bob bank ensure\n  bob bank ensure -D 2026-11-14\n  bob bank ensure -D today -o\n\nSee docs/bank.md for the bank contract.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(day_arg_default_today())
        .arg(format_arg())
        .arg(open_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_ack() -> ClapCommand {
    ClapCommand::new("bob bank ack")
        .about("Acknowledge waiting bank rows")
        .long_about(
            "Ticks the named waiting rows, every waiting row of -D DAY, or both. A guarded, capture-style write with no commit. A row that is already ticked is a no-op. Refuses unknown IDs with exit 2 and changes nothing on a refusal. `-d` previews diffs without writing.",
        )
        .after_help(
            "Examples:\n  bob bank ack 8f3a2c1d\n  bob bank ack -D 2026-11-10\n  bob bank ack -d -D today -f json\n\nSee docs/bank.md for the bank contract.",
        )
        .disable_help_flag(true)
        .arg(ids_arg())
        .arg(bob_dir_arg())
        .arg(day_arg_optional())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_flag() -> ClapCommand {
    ClapCommand::new("bob bank flag")
        .about("Flag bank rows for a follow-up task")
        .long_about(
            "Create one ordinary Ready task in a valid task home and link the selected bank rows to it, or append rows to an existing open flag task with -a. Row links are bidirectional and active status is resolved at read time. The write is planned in memory, round-trip checked, and applied atomically under the vault maintenance lock. Refusals exit 2 without writing; runtime failures exit 1. Dry run takes no lock and prints unified diffs.\n\nA title or note that carries #agent can make the task a live agent request. When that task still has TODOs, a live run writes nothing and exits 1 until --agent-todos gets the digest that --dry-run or the refusal prints.",
        )
        .after_help(
            "Examples:\n  bob bank flag 8f3a2c1d\n  bob bank flag bank/2026-11.md:24 -r kelly\n  bob bank flag 8f3a2c1d 0ca11fee -n \"Ask merchant about both charges\" -d\n  bob bank flag 8f3a2c1d -a cash#^flag-a1b2c3d4\n  cat request.json | bob bank flag -i - -f json\n  bob bank flag 8f3a2c1d -t 'Call the bank #agent TODO: which card?' -d\n                                 See what a live run would ask, and its digest\n\nSee docs/bank.md for bank-row selectors and docs/capture.md for task homes.",
        )
        .disable_help_flag(true)
        .arg(flag_ids_arg())
        .arg(confirm::digest_arg())
        .arg(flag_append_arg())
        .arg(bob_dir_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(flag_input_arg())
        .arg(flag_note_arg())
        .arg(flag_route_arg())
        .arg(flag_title_arg())
}

pub(crate) fn build_cli_import() -> ClapCommand {
    ClapCommand::new("bob bank import")
        .about("Import posted bank transactions from QFX, OFX, or Wells Fargo CSV")
        .long_about(
            "Plans the whole batch before writing. Existing rows are matched only by account, exact signed cents, and the documented posted-date window; new rows and the private bank journal commit together. `-F` deliberately restores journaled transactions whose rows were deleted. An ignored journal destination is refused before rows are installed. FILE accepts `~` and glob patterns (`*`, `?`, `[...]`), which bob expands itself, so callers without a shell, such as Command Mode, can pass `~/Downloads/*.qfx`; an existing file always wins over pattern interpretation, and a pattern that matches nothing is refused. `-D` permanently deletes every FILE only after the whole batch is recorded (committed, or already seen) and only while the file still matches what bob read; a refused or failed import keeps every file, and a file bob could not delete is reported and exits 1. Refused input exits 2; runtime failures exit 1.",
        )
        .after_help(
            "Examples:\n  bob bank import ~/Downloads/*.qfx\n  bob bank import -D ~/Downloads/*.qfx\n  bob bank import -d ~/Downloads/checking.qfx\n  bob bank import -a checking -f json ~/Downloads/export.csv\n  bob bank import -F\n\nSee docs/bank.md for import matching and recovery behavior.",
        )
        .disable_help_flag(true)
        .arg(
            Arg::new("files")
                .value_name("FILE")
                .num_args(0..)
                .value_parser(OsStringValueParser::new())
                .help("QFX/OFX or the supported Wells Fargo CSV export; repeatable; ~ and glob patterns expand"),
        )
        .arg(
            Arg::new("account")
                .long("account")
                .short('a')
                .value_name("ALIAS")
                .value_parser(OsStringValueParser::new())
                .help("Choose a configured importable account"),
        )
        .arg(bob_dir_arg())
        .arg(delete_arg())
        .arg(dry_run_arg())
        .arg(restore_missing_arg())
        .arg(format_arg())
        .arg(help_arg())
}

fn delete_arg() -> Arg {
    Arg::new("delete")
        .long("delete")
        .short('D')
        .action(ArgAction::SetTrue)
        .help("Delete each FILE after the whole batch is recorded")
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

fn execute_config(matches: &ArgMatches) -> i32 {
    match matches.subcommand() {
        Some(("show", sub_matches)) => execute_config_show(sub_matches),
        Some(("update", sub_matches)) => execute_config_update(sub_matches),
        None => execute_config_show(matches),
        Some((name, _)) => {
            eprintln!("bob bank config: unknown subcommand: {name}");
            2
        }
    }
}

fn execute_config_update(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let dry_run = matches.get_flag("dry-run");
    let input = matches.get_one::<OsString>("input").cloned();
    let envelope_text = match config_update::read_envelope_text(input.as_ref())
    {
        Ok(text) => text,
        Err(failure) => {
            let report = config_update::failed_from_read(dry_run, failure);
            if json {
                println!("{}", report.to_json());
            } else {
                config_update::print_human(&report);
            }
            return report.exit_code();
        }
    };
    let report = if dry_run {
        config_update::dry_run(&bob_dir, &envelope_text)
    } else {
        config_update::run_standalone(&bob_dir, &envelope_text, json)
    };
    if json {
        println!("{}", report.to_json());
    } else {
        config_update::print_human(&report);
    }
    report.exit_code()
}

fn execute_config_show(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let today = bob_env::current_datetime().date();
    let scan = scan::scan_bank(&bob_dir);
    print_io_errors(&scan.io_errors);
    if !scan.io_errors.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "status": "error",
                    "error": scan.io_errors.join("; "),
                })
            );
        }
        return 1;
    }
    let journal = super::journal::load(&bob_dir).unwrap_or_default();
    let report = config_report::ConfigReport::build(&scan, &journal, today);
    if json {
        println!("{}", report.to_json());
    } else {
        config_report::print_human(&report);
    }
    if report.to_json()["ok"] == false {
        1
    } else {
        0
    }
}

fn all_arg() -> Arg {
    Arg::new("all")
        .long("all")
        .short('a')
        .action(ArgAction::SetTrue)
        .help("Show all rows, not only waiting rows")
}

fn show_all_arg() -> Arg {
    Arg::new("all")
        .long("all")
        .short('a')
        .action(ArgAction::SetTrue)
        .help("Show cancelled records, not only live ones")
}

fn flagged_arg() -> Arg {
    Arg::new("flagged")
        .long("flagged")
        .short('F')
        .action(ArgAction::SetTrue)
        .help("Show actively flagged rows, oldest first")
}

fn month_arg() -> Arg {
    Arg::new("month")
        .long("month")
        .short('m')
        .value_name("MONTH")
        .value_parser(OsStringValueParser::new())
        .help("Limit to one month: YYYY-MM")
}

fn week_arg() -> Arg {
    Arg::new("week")
        .long("week")
        .short('w')
        .value_name("WEEK")
        .value_parser(OsStringValueParser::new())
        .help("Report one ISO week: YYYY-Www (Monday first)")
}

fn year_arg() -> Arg {
    Arg::new("year")
        .long("year")
        .short('y')
        .value_name("YEAR")
        .value_parser(OsStringValueParser::new())
        .help("Report one year: YYYY")
}

fn period_arg() -> Arg {
    Arg::new("period")
        .long("period")
        .short('p')
        .value_name("PERIOD")
        .value_parser(OsStringValueParser::new())
        .help("Report one stats-strip period: YYYY-MM-DD, GGGG-Www, GGGG-Qn, GGGG (ISO week-year), all, last-week, last-quarter, last-year, or a period-note path")
}

fn charts_arg() -> Arg {
    Arg::new("charts")
        .long("charts")
        .short('c')
        .action(ArgAction::SetTrue)
        .help("Add the child-period cashflow and category chart aggregate")
}

fn summary_arg() -> Arg {
    Arg::new("summary")
        .long("summary")
        .short('s')
        .action(ArgAction::SetTrue)
        .help("Omit per-day rows; totals, breakdown, waiting, coverage, and navigation remain")
}

fn day_arg() -> Arg {
    Arg::new("day")
        .long("day")
        .short('D')
        .value_name("DAY")
        .value_parser(OsStringValueParser::new())
        .help("Report one day: today, yesterday, tomorrow, or YYYY-MM-DD")
}

fn day_arg_default_today() -> Arg {
    Arg::new("day")
        .long("day")
        .short('D')
        .value_name("DAY")
        .default_value("today")
        .value_parser(OsStringValueParser::new())
        .help("Day to ensure: today, yesterday, tomorrow, or YYYY-MM-DD")
}

fn day_arg_optional() -> Arg {
    Arg::new("day")
        .long("day")
        .short('D')
        .value_name("DAY")
        .value_parser(OsStringValueParser::new())
        .help("Acknowledge every waiting row of this day")
}

fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .long("dry-run")
        .short('d')
        .action(ArgAction::SetTrue)
        .help("Preview diffs without writing")
}

fn input_arg() -> Arg {
    Arg::new("input")
        .long("input")
        .short('i')
        .value_name("FILE")
        .value_parser(OsStringValueParser::new())
        .help("JSON envelope file; - reads stdin (default)")
}

fn restore_missing_arg() -> Arg {
    Arg::new("restore-missing")
        .long("force")
        .short('F')
        .action(ArgAction::SetTrue)
        .help("Restore journaled transactions whose rows are missing")
}

fn open_arg() -> Arg {
    Arg::new("open")
        .long("open")
        .short('o')
        .action(ArgAction::SetTrue)
        .help("Open the note in Obsidian after ensuring")
}

fn ids_arg() -> Arg {
    Arg::new("ids")
        .value_name("ID")
        .num_args(0..)
        .value_parser(OsStringValueParser::new())
        .help("Bank row IDs to acknowledge (^bank-hex, bank-hex, or hex)")
}

fn flag_ids_arg() -> Arg {
    Arg::new("ids")
        .value_name("ID|PATH:LINE")
        .num_args(0..)
        .value_parser(OsStringValueParser::new())
        .help("Bank row IDs or bank/YYYY-MM.md:LINE selectors for typed rows")
}

fn flag_append_arg() -> Arg {
    Arg::new("append")
        .long("append")
        .short('a')
        .value_name("TASK")
        .value_parser(OsStringValueParser::new())
        .help("Append rows to an open task: HOME#^TASK-ID")
}

fn flag_input_arg() -> Arg {
    Arg::new("input")
        .long("input")
        .short('i')
        .value_name("FILE")
        .value_parser(OsStringValueParser::new())
        .help("Versioned JSON request; - reads stdin")
}

fn flag_note_arg() -> Arg {
    Arg::new("note")
        .long("note")
        .short('n')
        .value_name("NOTE")
        .value_parser(OsStringValueParser::new())
        .help("Add one line of context to the task")
}

fn flag_route_arg() -> Arg {
    Arg::new("route")
        .long("route")
        .short('r')
        .value_name("HOME")
        .value_parser(OsStringValueParser::new())
        .help("Task home; defaults to bank.md parent")
}

fn flag_title_arg() -> Arg {
    Arg::new("title")
        .long("title")
        .short('t')
        .value_name("TITLE")
        .value_parser(OsStringValueParser::new())
        .help("Explicit single-line task title")
}

fn vault_from(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

fn format_is_json(matches: &ArgMatches) -> bool {
    matches.get_one::<String>("format").map(String::as_str) == Some("json")
}

fn opt_string(matches: &ArgMatches, key: &str) -> Option<String> {
    matches
        .get_one::<OsString>(key)
        .map(|value| value.to_string_lossy().into_owned())
}

fn print_io_errors(errors: &[String]) {
    for error in errors {
        eprintln!("{COMMAND_NAME}: {error}");
    }
}

fn execute_import(matches: &ArgMatches) -> i32 {
    let vault = vault_from(matches);
    let json = format_is_json(matches);
    let dry_run = matches.get_flag("dry-run");
    let delete = matches.get_flag("delete");
    let force_restore = matches.get_flag("restore-missing");
    let now = bob_env::current_datetime();
    let today = now.date();
    let now_stamp = import_run::now_stamp(now);
    let operands = matches
        .get_many::<OsString>("files")
        .map(|files| files.cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let requested_account = opt_string(matches, "account");
    if delete && operands.is_empty() {
        let mut report = import_run::ImportReport::failed(
            dry_run,
            today,
            import_delete::missing_files_failure(),
        );
        report.delete = Some(import_delete::DeleteReport::empty());
        if json {
            println!("{}", report.to_json());
        } else {
            import_run::print_human(&report);
        }
        return report.exit_code();
    }
    if operands.is_empty() && !force_restore {
        let report = import_run::ImportReport::failed(
            dry_run,
            today,
            import_run::missing_files_failure(),
        );
        if json {
            println!("{}", report.to_json());
        } else {
            import_run::print_human(&report);
        }
        return report.exit_code();
    }
    let paths = match host_paths::expand_operands(&operands) {
        Ok(paths) => paths,
        Err(error) => {
            let mut report = import_run::ImportReport::failed(
                dry_run,
                today,
                import_run::operand_error_failure(error),
            );
            if delete {
                report.delete = Some(import_delete::DeleteReport::empty());
            }
            if json {
                println!("{}", report.to_json());
            } else {
                import_run::print_human(&report);
            }
            return report.exit_code();
        }
    };
    if delete
        && let Err(failure) =
            import_delete::check_delete_supported(&paths, &vault)
    {
        let mut report =
            import_run::ImportReport::failed(dry_run, today, failure);
        report.delete =
            Some(import_delete::DeleteReport::kept_import_failed(&paths));
        if json {
            println!("{}", report.to_json());
        } else {
            import_run::print_human(&report);
        }
        return report.exit_code();
    }
    let prepared = match import_run::prepare_sources(&paths) {
        Ok(prepared) => prepared,
        Err(error) => {
            let mut report = import_run::ImportReport::failed(
                dry_run,
                today,
                import_run::source_error_failure(error),
            );
            if delete {
                report.delete = Some(
                    import_delete::DeleteReport::kept_import_failed(&paths),
                );
            }
            if json {
                println!("{}", report.to_json());
            } else {
                import_run::print_human(&report);
            }
            return report.exit_code();
        }
    };
    let mut report = if dry_run {
        import_run::dry_run_with_restore(
            &vault,
            &prepared,
            requested_account.as_deref(),
            &now_stamp,
            today,
            force_restore,
        )
    } else {
        import_run::apply_with_restore(
            &vault,
            &prepared,
            requested_account.as_deref(),
            &now_stamp,
            today,
            json,
            force_restore,
        )
    };
    if delete {
        if report.failure.is_some() {
            report.delete =
                Some(import_delete::DeleteReport::kept_import_failed(&paths));
        } else if dry_run {
            report.delete =
                Some(import_delete::DeleteReport::would_delete(&paths));
        } else {
            let sources: Vec<PathBuf> =
                prepared.iter().map(|source| source.path.clone()).collect();
            let cleanup = import_delete::remove_sources(&prepared);
            if cleanup.has_kept() {
                let kept: Vec<import_delete::DeleteFileOutcome> = cleanup
                    .files
                    .iter()
                    .filter(|file| {
                        file.status == import_delete::DeleteStatus::Kept
                    })
                    .cloned()
                    .collect();
                report.delete_error =
                    Some(import_delete::delete_failed_failure(&kept));
                let _ = sources;
            }
            report.delete = Some(cleanup);
        }
    }
    if !dry_run && report.failure.is_none() {
        import_run::refresh_accounts(&mut report, &vault, today);
    }
    if json {
        println!("{}", report.to_json());
    } else {
        import_run::print_human(&report);
    }
    report.exit_code()
}

fn execute_check(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let scan = scan::scan_bank(&bob_dir);
    print_io_errors(&scan.io_errors);
    if !scan.io_errors.is_empty() && !json {
        return 1;
    }
    let today = bob_env::current_datetime().date();
    let report = check::lint(&bob_dir, &scan, today);
    if json {
        println!("{}", report.to_json());
    } else if scan.io_errors.is_empty() {
        output::print_check(&report);
    }
    report.exit_code()
}

fn load_config(
    scan: &scan::BankScan,
) -> Result<super::config::BankConfig, ConfigLoadError> {
    let Some(hub) = &scan.hub else {
        return Err(ConfigLoadError {
            message: "bank.md is missing".to_owned(),
            diagnostics: Vec::new(),
        });
    };
    match super::config::parse_bank_config(&hub.contents) {
        super::config::ConfigParse::Ok(config) => Ok(config),
        super::config::ConfigParse::MissingMapping => Err(ConfigLoadError {
            message: "bank.md has no bank: mapping".to_owned(),
            diagnostics: Vec::new(),
        }),
        super::config::ConfigParse::Invalid { diagnostics, .. } => {
            let first = diagnostics
                .first()
                .map(|diagnostic| {
                    format!("{}: {}", diagnostic.key_path, diagnostic.message)
                })
                .unwrap_or_else(|| "invalid bank configuration".to_owned());
            Err(ConfigLoadError {
                message: first,
                diagnostics,
            })
        }
    }
}

struct ConfigLoadError {
    message: String,
    diagnostics: Vec<super::config::ConfigDiagnostic>,
}

fn config_load_error_json(
    today: chrono::NaiveDate,
    error: &ConfigLoadError,
    fingerprint: Option<String>,
    include_fingerprint: bool,
) -> serde_json::Value {
    let mut value = serde_json::json!({
        "ok": false,
        "schema_version": 1,
        "today": today.format("%Y-%m-%d").to_string(),
        "error": error.message,
    });
    if !error.diagnostics.is_empty() {
        value["findings"] = serde_json::json!(error
            .diagnostics
            .iter()
            .map(|item| {
                serde_json::json!({
                    "code": "bank_config_invalid",
                    "severity": "error",
                    "path": "bank.md",
                    "line": item.line,
                    "key_path": item.key_path,
                    "message": item.message,
                    "hint": item.hint,
                })
            })
            .collect::<Vec<_>>());
    }
    if include_fingerprint {
        value["config_fingerprint"] = serde_json::json!(fingerprint);
    }
    value
}

fn execute_list(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let today = bob_env::current_datetime().date();
    let scan = scan::scan_bank(&bob_dir);
    print_io_errors(&scan.io_errors);
    if !scan.io_errors.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "error": scan.io_errors.join("; "),
                })
            );
        }
        return 1;
    }
    if scan::is_teaching_empty(&scan) {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "teaching_empty": true,
                })
            );
        } else {
            output::print_teaching_empty(today);
        }
        return 0;
    }
    let month_filter = match opt_string(matches, "month") {
        None => None,
        Some(raw) => match list::parse_month_filter(Some(&raw)) {
            Ok(filter) => filter,
            Err(message) => {
                report_option_error("bob bank list", json, today, &message);
                return 2;
            }
        },
    };
    let config = match load_config(&scan) {
        Ok(config) => Some(config),
        Err(error) => {
            if json {
                let fingerprint = scan.hub.as_ref().and_then(|hub| {
                    super::config::config_fingerprint(&hub.contents)
                });
                println!(
                    "{}",
                    config_load_error_json(today, &error, fingerprint, true)
                );
            } else {
                eprintln!("bob bank list: {}", error.message);
            }
            return 1;
        }
    };
    let categories = config
        .as_ref()
        .map(|config| config.categories.clone())
        .unwrap_or_default();
    let journal = super::journal::load(&bob_dir).unwrap_or_default();
    let registry =
        super::subscriptions::registry::SubscriptionRegistry::load(&bob_dir);
    let subscription_warning =
        super::subscriptions::projection::album_invalid_warning(&registry);
    let mut rows =
        super::model::collect_rows(&scan, config.as_ref(), Some(&journal));
    super::subscriptions::projection::enrich_rows(
        &mut rows,
        &registry,
        &journal,
        config.as_ref(),
        today,
    );
    super::flag_resolve::attach_flag_tasks(&bob_dir, &mut rows);
    let accounts = config
        .as_ref()
        .map(|config| {
            status::accounts_with_evidence(config, &journal, &rows, today).0
        })
        .unwrap_or_default();
    let default_alias = config
        .as_ref()
        .and_then(|config| config.default_account())
        .map(|account| account.alias.clone())
        .unwrap_or_else(|| "checking".to_owned());
    let heading_lines = list::collect_heading_lines(&scan);
    let report = list::build(
        rows,
        today,
        list::ListFilter {
            all: matches.get_flag("all"),
            flagged: matches.get_flag("flagged"),
            month: month_filter,
        },
        categories,
        accounts,
        heading_lines,
    );
    if json {
        let mut payload = list::to_json(&report, &default_alias);
        payload["config_fingerprint"] = serde_json::json!(scan
            .hub
            .as_ref()
            .and_then(|hub| super::config::config_fingerprint(&hub.contents)));
        if let Some(warning) = subscription_warning.clone() {
            payload["warnings"] = serde_json::json!([warning]);
            payload["findings"] = serde_json::json!([{
                "code": "bank_subscription_album_invalid",
                "path": registry.album.as_ref().map(|album| album.path.as_str()).unwrap_or(""),
                "line": serde_json::Value::Null,
                "message": warning,
            }]);
            payload["issues"]["warnings"] = serde_json::json!(1);
        } else {
            payload["warnings"] = serde_json::json!([]);
            payload["findings"] = serde_json::json!([]);
        }
        println!("{payload}");
    } else {
        if let Some(warning) = subscription_warning {
            eprintln!("bob bank list: {warning}");
        }
        output::print_list(&report, today);
    }
    0
}

fn execute_subscriptions(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let show_all = matches.get_flag("all");
    let today = bob_env::current_datetime().date();
    let scan = scan::scan_bank(&bob_dir);
    print_io_errors(&scan.io_errors);
    if !scan.io_errors.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "error": scan.io_errors.join("; "),
                })
            );
        }
        return 1;
    }
    if scan::is_teaching_empty(&scan) {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "teaching_empty": true,
                })
            );
        } else {
            output::print_teaching_empty(today);
        }
        return 0;
    }
    let report = subscriptions_report::SubscriptionsReport::build(
        &bob_dir, &scan, today, show_all,
    );
    if json {
        println!("{}", report.to_json());
    } else {
        subscriptions_report::print_human(&report);
    }
    report.exit_code()
}

fn execute_report(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let today = bob_env::current_datetime().date();
    let scan = scan::scan_bank(&bob_dir);
    print_io_errors(&scan.io_errors);
    if !scan.io_errors.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "error": scan.io_errors.join("; "),
                })
            );
        }
        return 1;
    }
    if scan::is_teaching_empty(&scan) {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "teaching_empty": true,
                })
            );
        } else {
            output::print_teaching_empty(today);
        }
        return 0;
    }
    let day = opt_string(matches, "day");
    let month = opt_string(matches, "month");
    let week = opt_string(matches, "week");
    let year = opt_string(matches, "year");
    let period_arg = opt_string(matches, "period");
    let summary = matches.get_flag("summary");
    let with_charts = matches.get_flag("charts");
    let mut period = match report::resolve_period(
        day.as_deref(),
        month.as_deref(),
        week.as_deref(),
        year.as_deref(),
        period_arg.as_deref(),
        today,
    ) {
        Ok(period) => period,
        Err(message) => {
            report_option_error("bob bank report", json, today, &message);
            return 2;
        }
    };
    if with_charts && charts::period_id_for(&period).is_none() {
        report_option_error(
            "bob bank report",
            json,
            today,
            charts::PERIOD_ERROR,
        );
        return 2;
    }
    let config = match load_config(&scan) {
        Ok(config) => Some(config),
        Err(error) => {
            if json {
                let fingerprint = scan.hub.as_ref().and_then(|hub| {
                    super::config::config_fingerprint(&hub.contents)
                });
                println!(
                    "{}",
                    config_load_error_json(today, &error, fingerprint, true)
                );
            } else {
                eprintln!("bob bank report: {}", error.message);
            }
            return 1;
        }
    };
    let categories = config
        .as_ref()
        .map(|config| config.categories.clone())
        .unwrap_or_default();
    let default_alias = config
        .as_ref()
        .and_then(|config| config.default_account())
        .map(|account| account.alias.clone())
        .unwrap_or_else(|| "checking".to_owned());
    let journal = super::journal::load(&bob_dir).unwrap_or_default();
    let registry =
        super::subscriptions::registry::SubscriptionRegistry::load(&bob_dir);
    let subscription_warning =
        super::subscriptions::projection::album_invalid_warning(&registry);
    let mut rows =
        super::model::collect_rows(&scan, config.as_ref(), Some(&journal));
    super::subscriptions::projection::enrich_rows(
        &mut rows,
        &registry,
        &journal,
        config.as_ref(),
        today,
    );
    super::flag_resolve::attach_flag_tasks(&bob_dir, &mut rows);
    if period.kind == report::PeriodKind::AllTime {
        period = report::all_time_period(config.as_ref(), &rows, today);
    }
    let accounts = config
        .as_ref()
        .map(|config| {
            status::accounts_with_evidence(config, &journal, &rows, today).0
        })
        .unwrap_or_default();
    let heading_lines = list::collect_heading_lines(&scan);
    let month_notes = scan
        .months
        .iter()
        .map(|month| month.path.clone())
        .collect::<BTreeSet<_>>();
    let built = report::build_with_month_notes(
        rows,
        today,
        period,
        config.as_ref(),
        categories,
        accounts,
        default_alias,
        &heading_lines,
        &month_notes,
        &journal,
        summary,
        with_charts,
    );
    if json {
        let mut payload = report::to_json(&built);
        payload["config_fingerprint"] = serde_json::json!(scan
            .hub
            .as_ref()
            .and_then(|hub| super::config::config_fingerprint(&hub.contents)));
        if let Some(warning) = subscription_warning.clone() {
            payload["warnings"] = serde_json::json!([warning]);
            payload["findings"] = serde_json::json!([{
                "code": "bank_subscription_album_invalid",
                "path": registry.album.as_ref().map(|album| album.path.as_str()).unwrap_or(""),
                "line": serde_json::Value::Null,
                "message": warning,
            }]);
            payload["issues"]["warnings"] = serde_json::json!(1);
        } else {
            payload["warnings"] = serde_json::json!([]);
            payload["findings"] = serde_json::json!([]);
        }
        println!("{payload}");
    } else {
        if let Some(warning) = subscription_warning {
            eprintln!("bob bank report: {warning}");
        }
        output::print_report(&built);
    }
    0
}

fn execute_ensure(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let today = bob_env::current_datetime().date();
    let scan = scan::scan_bank(&bob_dir);
    print_io_errors(&scan.io_errors);
    if !scan.io_errors.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "error": scan.io_errors.join("; "),
                })
            );
        }
        return 1;
    }
    if scan::is_teaching_empty(&scan) {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "teaching_empty": true,
                })
            );
        } else {
            output::print_teaching_empty(today);
        }
        return 0;
    }
    let raw_day = opt_string(matches, "day");
    let day = match ensure::resolve_ensure_day(raw_day.as_deref(), today) {
        Ok(day) => day,
        Err(message) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": false,
                        "schema_version": 1,
                        "today": today.format("%Y-%m-%d").to_string(),
                        "error": message,
                    })
                );
            } else {
                eprintln!("bob bank ensure: {message}");
            }
            return 2;
        }
    };
    let config = match load_config(&scan) {
        Ok(config) => config,
        Err(error) => {
            if json {
                println!(
                    "{}",
                    config_load_error_json(today, &error, None, false)
                );
            } else {
                eprintln!("bob bank ensure: {}", error.message);
            }
            return 2;
        }
    };
    let hub_contents = scan
        .hub
        .as_ref()
        .map(|hub| hub.contents.as_str())
        .unwrap_or("");
    let plan = match ensure::plan(&bob_dir, day, hub_contents, &config) {
        Ok(plan) => plan,
        Err(message) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": false,
                        "schema_version": 1,
                        "today": today.format("%Y-%m-%d").to_string(),
                        "error": message,
                    })
                );
            } else {
                eprintln!("bob bank ensure: {message}");
            }
            return 1;
        }
    };
    if let Some(updated) = &plan.updated_contents {
        let staged = crate::native::capture::StagedTextFile {
            target: plan.target.clone(),
            target_existed: plan.existed,
            original_target: plan.original.clone(),
            updated_target: updated.clone(),
        };
        if let Err(error) = crate::native::capture::write_staged_files_guarded(
            std::slice::from_ref(&staged),
            || Ok(()),
        ) {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": false,
                        "schema_version": 1,
                        "today": today.format("%Y-%m-%d").to_string(),
                        "error": error.message,
                    })
                );
            } else {
                eprintln!("bob bank ensure: {}", error.message);
            }
            return 1;
        }
    }
    if matches.get_flag("open") {
        let relative = std::path::Path::new(&plan.path);
        if let Err(message) = ensure::open_in_obsidian(&bob_dir, relative) {
            eprintln!("bob bank ensure: warning: {message}");
        }
    }
    if json {
        let categories = config.categories.clone();
        let journal = super::journal::load(&bob_dir).unwrap_or_default();
        let rows =
            super::model::collect_rows(&scan, Some(&config), Some(&journal));
        let accounts =
            status::accounts_with_evidence(&config, &journal, &rows, today).0;
        println!("{}", ensure::to_json(&plan, today, &categories, &accounts));
    } else {
        output::print_ensure(
            &plan.path,
            plan.line,
            plan.day,
            plan.created_note,
            plan.created_heading,
        );
    }
    0
}

fn execute_ack(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let dry_run = matches.get_flag("dry-run");
    let today = bob_env::current_datetime().date();
    let scan = scan::scan_bank(&bob_dir);
    print_io_errors(&scan.io_errors);
    if !scan.io_errors.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "error": scan.io_errors.join("; "),
                })
            );
        }
        return 1;
    }
    if scan::is_teaching_empty(&scan) {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "teaching_empty": true,
                })
            );
        } else {
            output::print_teaching_empty(today);
        }
        return 0;
    }
    let ids: Vec<String> = matches
        .get_many::<OsString>("ids")
        .map(|values| {
            values
                .map(|value| value.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let day = match opt_string(matches, "day") {
        None => None,
        Some(raw) => match dates::resolve_day(&raw, today) {
            Ok(day) => Some(day),
            Err(message) => {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "ok": false,
                            "schema_version": 1,
                            "today": today.format("%Y-%m-%d").to_string(),
                            "error": message,
                        })
                    );
                } else {
                    eprintln!("bob bank ack: {message}");
                }
                return 2;
            }
        },
    };
    if ids.is_empty() && day.is_none() {
        let message = "pass at least one ID or -D/--day".to_owned();
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "schema_version": 1,
                    "today": today.format("%Y-%m-%d").to_string(),
                    "error": message,
                })
            );
        } else {
            eprintln!("bob bank ack: {message}");
        }
        return 2;
    }
    let config = match load_config(&scan) {
        Ok(config) => Some(config),
        Err(error) => {
            if json {
                println!(
                    "{}",
                    config_load_error_json(today, &error, None, false)
                );
            } else {
                eprintln!("bob bank ack: {}", error.message);
            }
            return 1;
        }
    };
    let journal = super::journal::load(&bob_dir).ok();
    let rows =
        super::model::collect_rows(&scan, config.as_ref(), journal.as_ref());
    let mut file_contents: HashMap<String, String> = HashMap::new();
    for month in &scan.months {
        file_contents.insert(month.path.clone(), month.contents.clone());
    }
    let selection = ack::AckSelection { ids, day };
    let plan = ack::plan_ack(&rows, &selection, &file_contents);
    let categories = config
        .as_ref()
        .map(|config| config.categories.clone())
        .unwrap_or_default();
    let accounts = config.as_ref().map(status::accounts).unwrap_or_default();
    if !plan.unknown.is_empty() {
        if json {
            let diffs = HashMap::new();
            println!(
                "{}",
                ack::to_json(
                    &plan,
                    today,
                    dry_run,
                    false,
                    &diffs,
                    &categories,
                    &accounts
                )
            );
        } else {
            output::print_ack(
                &plan.acknowledged,
                &plan.already,
                &plan.unknown,
                dry_run,
            );
        }
        return 2;
    }
    if plan.acknowledged.is_empty() {
        if json {
            let diffs = HashMap::new();
            println!(
                "{}",
                ack::to_json(
                    &plan,
                    today,
                    dry_run,
                    false,
                    &diffs,
                    &categories,
                    &accounts
                )
            );
        } else {
            output::print_ack(&plan.acknowledged, &plan.already, &[], dry_run);
        }
        return 0;
    }
    let mut diffs: HashMap<String, String> = HashMap::new();
    if dry_run {
        for (path, updated) in &plan.edits {
            let before = plan.originals.get(path).cloned().unwrap_or_default();
            diffs.insert(
                path.clone(),
                similar::TextDiff::from_lines(&before, updated)
                    .unified_diff()
                    .context_radius(3)
                    .header(&format!("a/{path}"), &format!("b/{path}"))
                    .to_string(),
            );
        }
    } else {
        let files = ack::staged_files(&bob_dir, &plan);
        if let Err(error) = crate::native::capture::write_staged_files_guarded(
            &files,
            || Ok(()),
        ) {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": false,
                        "schema_version": 1,
                        "today": today.format("%Y-%m-%d").to_string(),
                        "error": error.message,
                    })
                );
            } else {
                eprintln!("bob bank ack: {}", error.message);
            }
            return 1;
        }
    }
    // Re-read to guard against two writers ticking the same row: the
    // guarded writer already refused a changed preimage above.
    let _ = fs::read_to_string(bob_dir.join("bank.md"));
    if json {
        println!(
            "{}",
            ack::to_json(
                &plan,
                today,
                dry_run,
                true,
                &diffs,
                &categories,
                &accounts
            )
        );
    } else {
        output::print_ack(&plan.acknowledged, &plan.already, &[], dry_run);
    }
    0
}

fn execute_flag(matches: &ArgMatches) -> i32 {
    let vault = vault_from(matches);
    let json_output = format_is_json(matches);
    let dry_run = matches.get_flag("dry-run");
    let selectors = matches
        .get_many::<OsString>("ids")
        .map(|values| {
            values
                .map(|value| value.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let input_text = match opt_string(matches, "input") {
        Some(input) if input == "-" => {
            let mut text = String::new();
            if let Err(error) = std::io::stdin().read_to_string(&mut text) {
                return flag_error(
                    "input_read_failed",
                    error.to_string(),
                    json_output,
                    1,
                );
            }
            Some(text)
        }
        Some(input) => match fs::read_to_string(bob_env::expand_tilde(
            PathBuf::from(input).as_path(),
        )) {
            Ok(text) => Some(text),
            Err(error) => {
                return flag_error(
                    "input_read_failed",
                    error.to_string(),
                    json_output,
                    1,
                )
            }
        },
        None => None,
    };
    let request =
        match input_text.as_deref().map(flag::parse_request).transpose() {
            Ok(request) => request,
            Err(error) => {
                return flag_error(error.code, error.message, json_output, 2)
            }
        };
    let options = flag::Options {
        selectors,
        route: opt_string(matches, "route"),
        append: opt_string(matches, "append"),
        title: opt_string(matches, "title"),
        note: opt_string(matches, "note"),
    };
    let scan = scan::scan_bank(&vault);
    if !scan.io_errors.is_empty() {
        print_io_errors(&scan.io_errors);
        return flag_error(
            "bank_scan_failed",
            scan.io_errors.join("; "),
            json_output,
            1,
        );
    }
    let plan = match flag::plan(&vault, &scan, &options, request.as_ref()) {
        Ok(plan) => plan,
        Err(error) => {
            let exit_code = error.exit_code();
            return flag_error(
                error.code,
                error.message,
                json_output,
                exit_code,
            );
        }
    };
    let todos = match flag::agent_todos(&plan) {
        Ok(todos) => todos,
        Err(error) => {
            let exit_code = error.exit_code();
            return flag_error(
                error.code,
                error.message,
                json_output,
                exit_code,
            );
        }
    };
    let approval = Approval::new(
        matches.get_one::<String>("agent-todos").cloned(),
        flag_rerun_line(matches, &vault, &options),
    );
    let mut agent_todo = None;
    let mut diffs = HashMap::new();
    if dry_run {
        agent_todo = todos.map(|todos| approval.preview(todos));
        for file in &plan.files {
            diffs.insert(
                file.path.clone(),
                flag::diff(&file.before, &file.after, &file.path),
            );
        }
    } else {
        // The write below is exactly this plan, so the digest is checked
        // once, here.
        if let Some((todos, refusal)) =
            todos.and_then(|todos| approval.refuse(todos))
        {
            return flag_failure(
                refusal.code,
                refusal.message,
                Some(&todos),
                json_output,
                1,
            );
        }
        if let Err(message) = flag::execute_apply(&vault, &plan) {
            return flag_error("write_failed", message, json_output, 1);
        }
    }
    if json_output {
        println!(
            "{}",
            flag::to_json(&plan, dry_run, true, &diffs, agent_todo.as_ref())
        );
    } else {
        if dry_run {
            for file in &plan.files {
                print!(
                    "{}",
                    diffs.get(&file.path).map(String::as_str).unwrap_or("")
                );
            }
        }
        println!(
            "{} {} bank row{} {} {}#^{}{}",
            if dry_run { "would flag" } else { "flagged" },
            plan.rows.len(),
            if plan.rows.len() == 1 { "" } else { "s" },
            if plan.appended { "in" } else { "with" },
            plan.task_path.trim_end_matches(".md"),
            plan.task_id,
            if plan.appended { " (appended)" } else { "" },
        );
        if let Some(todos) = &agent_todo {
            confirm::print_block(todos, false);
        }
    }
    0
}

/// This flag's command line without its `--agent-todos` digest.
fn flag_rerun_line(
    matches: &ArgMatches,
    vault: &Path,
    options: &flag::Options,
) -> RerunLine {
    let mut rerun = RerunLine::new("bob bank flag");
    rerun.vault(vault);
    rerun.option("--append", options.append.as_deref());
    rerun.option("--note", options.note.as_deref());
    rerun.option("--route", options.route.as_deref());
    rerun.option("--title", options.title.as_deref());
    if format_is_json(matches) {
        rerun.value("--format", "json");
    }
    match opt_string(matches, "input") {
        // Nothing can name what came through the pipe: the caller sends the
        // same envelope again.
        Some(input) if input == "-" => rerun.switch("--input -", true),
        Some(input) => {
            rerun.path("--input", &bob_env::expand_tilde(Path::new(&input)));
        }
        None => {}
    }
    rerun.texts(&options.selectors);
    rerun
}

fn flag_error(
    code: &str,
    message: String,
    json_output: bool,
    exit: i32,
) -> i32 {
    flag_failure(code, message, None, json_output, exit)
}

/// Report a failure, with the question it comes from when there is one.
fn flag_failure(
    code: &str,
    message: String,
    agent_todo: Option<&AgentTodoReport>,
    json_output: bool,
    exit: i32,
) -> i32 {
    if json_output {
        let mut output = serde_json::json!({"ok":false,"schema_version":1,"error":{"code":code,"message":message}});
        if let Some(todos) = agent_todo {
            output["agent_todo"] = serde_json::json!(todos);
        }
        println!("{output}");
    } else {
        eprintln!("bob bank flag: {message} ({code})");
        if let Some(todos) = agent_todo {
            confirm::print_block(todos, true);
        }
    }
    exit
}

fn report_option_error(
    command: &str,
    json: bool,
    today: chrono::NaiveDate,
    message: &str,
) {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": false,
                "schema_version": 1,
                "today": today.format("%Y-%m-%d").to_string(),
                "error": message,
            })
        );
    } else {
        eprintln!("{command}: {message}");
    }
}
