//! `bob conflicts`: list what sync set aside, and answer it.
//!
//! The contract is `docs/conflicts.md`. The list is read-only. It exits 0
//! whenever the report prints, also with open conflicts or a stopped sync; 1
//! when the vault or a journal cannot be read; 2 for usage errors. [`answer`]
//! has the two commands that write.

use std::{
    ffi::OsString,
    fmt::Write as _,
    iter,
    path::{Path, PathBuf},
};

use chrono::{DateTime, FixedOffset, Local};
use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::json;

use super::{
    build_report, note_name,
    report::{Item, Report, Row, SCHEMA_VERSION},
};
use crate::native::{
    env as bob_env, ob, pref_journal, style::Styler, vault_block_merge::Side,
    vault_sync::SyncState,
};

mod answer;

pub(crate) use answer::{
    build_cli_resolve, build_cli_undo, run_resolve, run_undo,
};

const COMMAND_NAME: &str = "bob conflicts";
/// Rows of one change the human list prints.
const MAX_ROWS: usize = 12;

pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    let matches = match build_cli_list().try_get_matches_from(
        iter::once(OsString::from("bob conflicts list")).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    let is_json = is_json(&matches);
    let vault = vault_from_matches(&matches);
    if let Some(problem) = vault_problem(&vault) {
        return print_error(is_json, "vault_unusable", &problem);
    }
    let with_removed = matches.get_flag("removed");
    match build_report(&vault, &ob::child_env(), with_removed) {
        Ok(report) if is_json => match serde_json::to_string(&report) {
            Ok(text) => {
                println!("{text}");
                0
            }
            Err(error) => print_error(is_json, "internal", &error.to_string()),
        },
        Ok(report) => {
            for warning in &report.warnings {
                eprintln!("{COMMAND_NAME}: {warning}");
            }
            print!("{}", human(&report, with_removed, Styler::detect()));
            0
        }
        Err(error) => print_error(
            is_json,
            "journal_unreadable",
            &format!("cannot read the conflict journal: {error}"),
        ),
    }
}

fn is_json(matches: &ArgMatches) -> bool {
    matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json")
}

fn vault_problem(vault: &Path) -> Option<String> {
    (!vault.is_dir())
        .then(|| format!("vault root is not a directory: {}", vault.display()))
}

fn print_clap_error(error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!(
            "{COMMAND_NAME}: failed to print command-line error: {print_error}"
        );
    }
    exit_code
}

fn print_error(is_json: bool, code: &str, message: &str) -> i32 {
    if is_json {
        println!(
            "{}",
            json!({
                "ok": false,
                "schema_version": SCHEMA_VERSION,
                "error": {"code": code, "message": message},
            })
        );
    } else {
        eprintln!("{COMMAND_NAME}: {message}");
    }
    1
}

pub(crate) fn build_cli_list() -> ClapCommand {
    ClapCommand::new("bob conflicts list")
        .about("List changes that sync set aside (default)")
        .long_about(
            "List every change that is waiting for you: a change that vault \
             sync set aside when two machines disagreed, a note that was \
             overwritten, a lost task that something still links to, and a \
             change a server queued that could not be made safely.\n\n\
             A change leaves the list when you answer it with `bob conflicts \
             resolve`, or when the vault has it again by any route. Sync \
             remembers that, so later edits do not bring it back.\n\n\
             Tasks you took out yourself are not conflicts. --removed also \
             lists the ones from the last 14 days.\n\n\
             The command is read-only.",
        )
        .after_help(
            "Examples:\n  bob conflicts\n  bob conflicts -r\n  bob conflicts -f json\n\nEnvironment:\n  BOB_DIR                    Bob vault root when --bob-dir is omitted\n  BOB_VAULT_SYNC_STATE_FILE  Vault-sync status record; tells whether sync has stopped\n  NO_COLOR                   Disable colored output\n\nSee docs/conflicts.md for what counts as a conflict and the JSON contract.",
        )
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(
            Arg::new("removed")
                .long("removed")
                .short('r')
                .action(ArgAction::SetTrue)
                .help("Also list tasks removed in the last 14 days"),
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
        .value_parser(["human", "json"])
        .default_value("human")
        .help("Output format: human or json")
}

fn vault_from_matches(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

fn human(report: &Report, with_removed: bool, styler: Styler) -> String {
    let mut out = String::new();
    let sync = &report.sync;
    let reason = sync.reason.as_deref().unwrap_or("no reason recorded");
    match sync.state {
        SyncState::Halted => {
            let _ = writeln!(
                out,
                "{}\n  {reason}",
                styler.red("⚠ Sync stopped until you finish a merge by hand"),
            );
            if let Some(runbook) = &sync.runbook {
                let _ = writeln!(out, "  {runbook}");
            }
            out.push('\n');
        }
        SyncState::Failed => {
            let _ = writeln!(
                out,
                "{} {reason}\n",
                styler.yellow("The last sync failed:")
            );
        }
        SyncState::Offline => {
            let _ = writeln!(
                out,
                "{}\n",
                styler.dim("The last sync could not reach the remote.")
            );
        }
        SyncState::Ok | SyncState::Unknown => {}
    }
    match report.items.len() {
        0 => {
            let _ = writeln!(out, "{}", styler.green("No conflicts"));
        }
        count => {
            let _ = writeln!(
                out,
                "{}",
                styler.red(&format!("⚠ {}", counted(count, "conflict")))
            );
            for item in &report.items {
                out.push('\n');
                out.push_str(&human_item(item, styler));
            }
            let _ = writeln!(
                out,
                "\n{}",
                styler.dim("Answer one: bob conflicts resolve -i ID [-c CHOICE]. Preview it with -d.")
            );
        }
    }
    if let Some(undo) = &report.undo {
        let _ = writeln!(
            out,
            "{}",
            styler.dim(&format!(
                "Last answer: {}. Take it back: bob conflicts undo",
                undo.label
            ))
        );
    }
    if with_removed {
        let title = match report.removed.len() {
            0 => "No tasks removed in the last 14 days".to_string(),
            count => format!("Recently removed: {}", counted(count, "task")),
        };
        let _ = writeln!(out, "\n{}", styler.bold(&title));
        for item in &report.removed {
            out.push('\n');
            out.push_str(&human_item(item, styler));
        }
    } else if report.counts.removed > 0 {
        let _ = writeln!(
            out,
            "{}",
            styler.dim(&format!(
                "{} removed in the last 14 days: bob conflicts -r",
                counted(report.counts.removed, "task")
            ))
        );
    }
    out
}

fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

fn human_item(item: &Item, styler: Styler) -> String {
    let mut out = String::new();
    let mut place = styler.bold(note_name(&item.path));
    for above in [&item.place, &item.parent].into_iter().flatten() {
        let _ = write!(place, " › {above}");
    }
    let mut facts = vec![when(&item.at)];
    match (item.cause.as_str(), item.kept) {
        ("merge", Side::Local) => {
            facts.push(format!("{}'s version kept", item.host));
        }
        ("merge", Side::Remote) => facts.push("remote version kept".into()),
        _ => facts.push(format!("on {}", item.host)),
    }
    facts.push(item.id.clone());
    let _ = writeln!(
        out,
        "{place} {}",
        styler.dim(&format!("· {}", facts.join(" · ")))
    );
    let _ = writeln!(
        out,
        "  {}  {}",
        styler.yellow(&item.label.to_uppercase()),
        item.title
    );
    for row in item.rows.iter().take(MAX_ROWS) {
        let _ = writeln!(out, "  {}", human_row(row, styler));
    }
    if item.rows.len() > MAX_ROWS {
        let _ = writeln!(
            out,
            "  {}",
            styler.dim(&format!(
                "… {}",
                counted(item.rows.len() - MAX_ROWS, "more line")
            ))
        );
    }
    let mut detail = |text: String| {
        let _ = writeln!(out, "  {text}");
    };
    if let Some(place) = &item.set_aside_where {
        detail(format!("Wanted in {place}"));
    }
    if !item.linked_from.is_empty() {
        let notes = item
            .linked_from
            .iter()
            .map(|path| note_name(path))
            .collect::<Vec<_>>();
        detail(format!("Still linked from {}", notes.join(", ")));
    }
    if let Some(reason) = &item.reason {
        detail(reason.clone());
    }
    for warning in item.choices.iter().filter_map(|c| c.warning.as_ref()) {
        detail(format!("{warning} if you put it back"));
    }
    let choices = item
        .choices
        .iter()
        .map(|choice| {
            let is_default = choice.key == item.default;
            let mark = if is_default { " (default)" } else { "" };
            format!("{} = {}{mark}", choice.key, choice.label)
        })
        .collect::<Vec<_>>();
    detail(choices.join(" · "));
    match (&item.copy, &item.inspect) {
        (Some(copy), _) => detail(styler.dim(&format!("Copy: {copy}"))),
        (None, Some(command)) => detail(styler.dim(command)),
        (None, None) => {}
    }
    out
}

fn human_row(row: &Row, styler: Styler) -> String {
    let text = format!("{} {}", row.mark, row.text);
    match row.mark.as_str() {
        "+" => styler.green(&text),
        "-" => styler.red(&text),
        _ => styler.dim(&text),
    }
}

/// A journal time the way a person says it, in this machine's zone.
fn when(at: &str) -> String {
    let Ok(at) = DateTime::parse_from_rfc3339(at) else {
        return at.to_string();
    };
    let here: DateTime<FixedOffset> = match bob_env::configured_timezone() {
        Some(zone) => at.with_timezone(&zone).fixed_offset(),
        None => at.with_timezone(&Local).fixed_offset(),
    };
    if here.date_naive() == pref_journal::event_timestamp().date_naive() {
        here.format("today %H:%M").to_string()
    } else {
        here.format("%Y-%m-%d %H:%M").to_string()
    }
}
