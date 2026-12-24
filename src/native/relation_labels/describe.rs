//! `bob relations describe`: one sentence saying what a label means
//! (`docs/task-relations.md` §16, RV11).

use std::{ffi::OsString, path::PathBuf};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::json;

use crate::native::{
    config as bob_config, env as bob_env,
    records::schema::{DESCRIPTION_AIM, DESCRIPTION_LIMIT},
    task_relations::is_chain_label,
};

use super::{
    journal::{self, EventPayload},
    relation_label_key,
    write::{checked_label, lock_journal, WriteError},
    Catalog,
};

const COMMAND_NAME: &str = "bob relations describe";
const SCHEMA_VERSION: u32 = 1;

pub(crate) fn run_describe(args: Vec<OsString>) -> i32 {
    let mut command = build_cli_describe();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(&error),
    };
    let json_mode =
        matches.get_one::<String>("format").map(String::as_str) == Some("json");
    match describe(&Request::from_matches(&matches)) {
        Ok(report) => {
            print_success(&report, json_mode);
            0
        }
        Err(error) => print_error(&error, json_mode),
    }
}

fn print_clap_error(error: &clap::Error) -> i32 {
    // A closed pipe renders nothing: stay quiet, but keep clap's own exit
    // code so a usage error never reports success.
    if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!(
            "{COMMAND_NAME}: failed to print command-line error: {print_error}"
        );
    }
    error.exit_code()
}

pub(crate) fn build_cli_describe() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Say in one sentence what a relation label means")
        .long_about(
            "Give a relation label one short sentence saying what it means. \
`bob relations` and shell completion show it beside the label.\n\n\
Write it from the side of the task that holds the link: “it” is that task, \
and the other one is “the other task”. Say what the label means, not what \
bob does with it; effects come from config.yml and are shown separately.\n\n\
Describing a label again replaces its sentence and prints the old one. A \
label can be described before its first use. The sentence is one line of \
plain text, at most 140 characters; aim for 100. Whitespace is collapsed.\n\n\
Each description appends one relation_label.describe event to \
.bob/relations/<host>.jsonl under bob_sync.lock (wait at most 3s). Notes \
never change.",
        )
        .after_help(
            "Examples:\n  \
bob relations describe \"builds on\" \"It starts from the other task's result.\"\n  \
bob relations describe see \"Worth reading next to the other task.\" -f json\n  \
bob relations describe -- see \"- a sentence that starts with a dash\"\n\n\
Environment:\n  \
BOB_CONFIG_FILE         Exact Bob config file; defaults to ~/.config/bob/config.yml\n  \
BOB_DIR                   Bob vault root when --bob-dir is omitted\n  \
HOSTNAME                  Host label for the journal file; same slug vault-sync uses\n  \
BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to ${XDG_RUNTIME_DIR:-/tmp}/bob_sync.lock\n\n\
Exit codes:\n  \
0  wrote the description\n  \
1  invalid label, invalid description, reserved label, unchanged, lock busy, or I/O failure\n  \
2  usage error\n\n\
See docs/task-relations.md for the description rules and the journal contract.",
        )
        .disable_help_flag(true)
        .arg(
            Arg::new("bob-dir")
                .long("bob-dir")
                .short('b')
                .value_name("DIR")
                .value_parser(OsStringValueParser::new())
                .help("Bob vault root; defaults to BOB_DIR or ~/bob"),
        )
        .arg(
            Arg::new("format")
                .long("format")
                .short('f')
                .value_name("FORMAT")
                .value_parser(["human", "json"])
                .default_value("human")
                .help("Output format: human or json"),
        )
        .arg(
            Arg::new("help")
                .long("help")
                .short('h')
                .action(ArgAction::Help)
                .help("Show help"),
        )
        .arg(
            Arg::new("via")
                .long("via")
                .value_name("CLIENT")
                .hide(true)
                .help("Internal client id written on the journal event"),
        )
        .arg(
            Arg::new("label")
                .value_name("LABEL")
                .required(true)
                .help("Relation label to describe, used or not"),
        )
        .arg(
            Arg::new("description")
                .value_name("DESCRIPTION")
                .required(true)
                .help("One sentence saying what the label means"),
        )
}

struct Request {
    bob_dir: PathBuf,
    label: String,
    description: String,
    via: String,
}

impl Request {
    fn from_matches(matches: &ArgMatches) -> Self {
        let text = |name: &str| {
            matches.get_one::<String>(name).cloned().unwrap_or_default()
        };
        Self {
            bob_dir: matches
                .get_one::<OsString>("bob-dir")
                .map(PathBuf::from)
                .map(|path| bob_env::expand_tilde(&path))
                .unwrap_or_else(bob_env::bob_dir),
            label: text("label"),
            description: text("description"),
            via: Some(text("via").trim().to_string())
                .filter(|via| !via.is_empty())
                .unwrap_or_else(|| "bob-cli".to_string()),
        }
    }
}

struct Report {
    key: String,
    name: String,
    description: String,
    previous: Option<String>,
    via: String,
    warnings: Vec<String>,
}

fn describe(request: &Request) -> Result<Report, WriteError> {
    let label = checked_label(&request.label)?;
    let key = relation_label_key(&label);
    if is_chain_label(&key) {
        return Err(WriteError::ReservedLabel(format!(
            "\u{201c}{key}\u{201d} is written by bob and already has a fixed description"
        )));
    }
    let description = clean_description(&request.description)
        .map_err(WriteError::InvalidDescription)?;
    let vault = &request.bob_dir;
    let name = canonical_name(
        &Catalog::load(vault)
            .map_err(|error| WriteError::catalog_unreadable(vault, &error))?,
        &key,
    )
    .unwrap_or(label);

    // Compare under the lock, so the replaced sentence printed below is the
    // one this write really replaced.
    let _lock = lock_journal()?;
    let (prefs, _) = journal::load_prefs(vault)
        .map_err(|error| WriteError::catalog_unreadable(vault, &error))?;
    let previous = prefs.description(&key).map(str::to_string);
    if previous.as_deref() == Some(description.as_str()) {
        return Err(WriteError::Unchanged(format!(
            "{name} already has that description"
        )));
    }
    journal::append_event_at(
        vault,
        &journal::host_label(),
        &EventPayload::Describe {
            key: key.clone(),
            name: name.clone(),
            description: description.clone(),
        },
        &request.via,
        journal::event_timestamp(),
    )
    .map_err(|error| WriteError::append_failed(vault, &error))?;

    let length = description.chars().count();
    let warnings = (length > DESCRIPTION_AIM)
        .then(|| {
            format!(
                "the description is {length} characters; lists cut long ones, so aim for {DESCRIPTION_AIM}"
            )
        })
        .into_iter()
        .collect();
    Ok(Report {
        key,
        name,
        description,
        previous,
        via: request.via.clone(),
        warnings,
    })
}

/// The spelling already on screen: the catalog's, or the configured one
/// for an effect label nothing uses yet.
fn canonical_name(catalog: &Catalog, key: &str) -> Option<String> {
    if let Some(record) = catalog.get(key) {
        return Some(record.name.clone());
    }
    bob_config::load_relations_config(&bob_config::config_path())
        .unwrap_or_default()
        .effect_labels()
        .find(|label| label.key == key)
        .map(|label| label.name.clone())
}

/// One line of plain text: collapse whitespace, then refuse blank text,
/// control characters, and anything past the limit.
fn clean_description(raw: &str) -> Result<String, String> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(
            "the description is blank; write one sentence saying what the label means"
                .to_string(),
        );
    }
    if text.chars().any(char::is_control) {
        return Err(
            "the description contains a control character; use plain text"
                .to_string(),
        );
    }
    let length = text.chars().count();
    if length > DESCRIPTION_LIMIT {
        return Err(format!(
            "the description is {length} characters; keep it to one short sentence of at most {DESCRIPTION_LIMIT}"
        ));
    }
    Ok(text)
}

fn print_success(report: &Report, json_mode: bool) {
    if json_mode {
        let mut payload = json!({
            "schema_version": SCHEMA_VERSION,
            "ok": true,
            "label": report.name,
            "key": report.key,
            "description": report.description,
            "via": report.via,
            "warnings": report.warnings,
        });
        if let Some(previous) = &report.previous {
            payload["previous_description"] = json!(previous);
        }
        println!("{payload}");
        return;
    }
    println!(
        "🪢 Described \u{201c}{}\u{201d} · {}",
        report.name, report.description
    );
    if let Some(previous) = &report.previous {
        println!("   replaced: {previous}");
    }
    for warning in &report.warnings {
        eprintln!("{COMMAND_NAME}: {warning}");
    }
}

fn print_error(error: &WriteError, json_mode: bool) -> i32 {
    if json_mode {
        println!(
            "{}",
            json!({
                "ok": false,
                "code": error.code(),
                "message": error.message(),
            })
        );
    } else {
        eprintln!("{COMMAND_NAME}: {}", error.message());
    }
    error.exit_code()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_collapse_whitespace_and_refuse_unusable_text() {
        assert_eq!(
            clean_description("  It\tstarts \n here. ").unwrap(),
            "It starts here."
        );
        for blank in ["", "   ", "\n\t"] {
            assert!(clean_description(blank).unwrap_err().contains("blank"));
        }
        assert!(clean_description("bell \u{7} here")
            .unwrap_err()
            .contains("control character"));
        // The limit counts characters, not bytes.
        let longest = "é".repeat(DESCRIPTION_LIMIT);
        assert_eq!(clean_description(&longest).unwrap(), longest);
        assert!(clean_description(&format!("{longest}é"))
            .unwrap_err()
            .contains("141 characters"));
    }
}
