use std::{ffi::OsString, iter, path::PathBuf};

use clap::{value_parser, Arg, ArgAction, Command};
use serde_json::{json, Value};

use super::{Chosen, Refusal, Split};
use crate::native::{
    capture::request_context::RequestScope,
    capture_flag_guard,
    capture_language::{
        missing_text_error, normalize_task_text, GRAMMAR_REVISION,
    },
    capture_parse::{raw_text_from_matches, text_arg, ParseConfig},
    env,
    style::Styler,
};

const NAME: &str = "bob capture-split";

/// Bump only for a breaking change to the JSON object below; new optional
/// fields keep version 1.
const SCHEMA_VERSION: u32 = 1;

pub(crate) fn build_cli() -> Command {
    Command::new(NAME)
        .about("Take the capture at the cursor off a bulk draft")
        .long_about(
            "Split TEXT into the one capture that holds byte --cursor and the \
rest of the draft. Both come back as drafts that work on their own.\n\n\
The capture takes the shared lines it needs with it: a `@@route` line, its \
list's `@file` line, or its `%t` template. The rest keeps every other byte as \
typed. On a blank line, --cursor means the capture above.\n\n\
Bob parses both drafts again and refuses, with exit status 1, when one would \
change meaning, when two captures name each other, or when sending this one \
first would swap two changes.\n\n\
Read-only: it never writes the vault or reads the clipboard.",
        )
        .after_help(
            "Examples:\n  \
printf 'Buy milk\\n\\nCall the bank @cash\\n' | bob capture-split -c 12\n  \
bob capture-split -c 0 -f json < draft.txt",
        )
        .override_usage("bob capture-split --cursor <BYTE> [OPTIONS] [TEXT]...")
        .disable_help_flag(true)
        .arg(
            Arg::new("bob-dir")
                .long("bob-dir")
                .short('b')
                .value_name("DIR")
                .value_parser(value_parser!(PathBuf))
                .help(
                    "Vault root for route lookups (defaults to BOB_DIR or ~/bob)",
                ),
        )
        .arg(
            Arg::new("cursor")
                .long("cursor")
                .short('c')
                .value_name("BYTE")
                .required(true)
                .value_parser(value_parser!(usize))
                .help("Zero-based UTF-8 byte offset in TEXT"),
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
        .arg(text_arg())
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    if let Some(hit) = capture_flag_guard::find_unknown_flag(
        &args,
        &capture_flag_guard::capture_split_spec(),
    ) {
        let message =
            capture_flag_guard::unexpected_argument_message(&hit.flag);
        if hit.format_json {
            return usage_error(&message, true);
        }
        return print_clap_error(
            command.error(clap::error::ErrorKind::UnknownArgument, message),
        );
    }
    let matches = match command
        .try_get_matches_from_mut(iter::once(OsString::from(NAME)).chain(args))
    {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    let is_json = matches
        .get_one::<String>("format")
        .is_some_and(|it| it == "json");
    let text = match raw_text_from_matches(&matches) {
        Ok(text) => text,
        Err(error) => return usage_error(&error, is_json),
    };
    if normalize_task_text(&text).is_empty() {
        return usage_error(&missing_text_error(), is_json);
    }
    let cursor = *matches.get_one::<usize>("cursor").expect("required");
    if !text.is_char_boundary(cursor) {
        return usage_error(
            "--cursor must be a UTF-8 byte boundary within TEXT",
            is_json,
        );
    }

    // The draft and its two parts share this command's lookups.
    let _request_scope = RequestScope::enter();
    let bob_dir = matches
        .get_one::<PathBuf>("bob-dir")
        .cloned()
        .unwrap_or_else(env::bob_dir);
    let config = ParseConfig::load(false);
    config.print_warnings(NAME);
    match super::split(&text, cursor, &config, &bob_dir) {
        Ok(split) => {
            if is_json {
                println!("{}", split_json(&split));
            } else {
                print!("{}", human(&split, &Styler::detect()));
            }
            0
        }
        Err(refusal) => {
            if is_json {
                println!("{}", refusal_json(&refusal));
            } else {
                eprintln!("{NAME}: {}", refusal.message);
            }
            1
        }
    }
}

pub(super) fn split_json(split: &Split) -> Value {
    json!({
        "ok": true,
        "schema_version": SCHEMA_VERSION,
        "grammar": GRAMMAR_REVISION,
        "count": split.count,
        "item": {
            "index": split.chosen.index,
            "range": range_json(&split.chosen),
            "context": split.context,
            "text": split.text,
            "cursor": split.cursor,
        },
        "rest": split.rest.as_ref().map(|rest| json!({
            "text": rest.text,
            "cursor": rest.cursor,
            "count": rest.count,
        })),
    })
}

pub(super) fn refusal_json(refusal: &Refusal) -> Value {
    json!({
        "ok": false,
        "schema_version": SCHEMA_VERSION,
        "grammar": GRAMMAR_REVISION,
        "count": refusal.count,
        "item": refusal.chosen.as_ref().map(|chosen| json!({
            "index": chosen.index,
            "range": range_json(chosen),
        })),
        "code": refusal.code.as_str(),
        "message": refusal.message,
    })
}

fn range_json(chosen: &Chosen) -> Value {
    json!({ "start": chosen.range.start, "end": chosen.range.end })
}

pub(super) fn human(split: &Split, styler: &Styler) -> String {
    let title = format!("Item {} of {}", split.chosen.index, split.count);
    let rest = match &split.rest {
        Some(rest) => rest.text.clone(),
        None => styler.dim("(nothing)"),
    };
    format!(
        "{}\n{}\n\n{}\n{}\n",
        styler.bold(&styler.cyan(&title)),
        split.text.trim_end_matches(['\n', '\r']),
        styler.bold(&styler.cyan("Rest")),
        rest.trim_end_matches(['\n', '\r']),
    )
}

fn usage_error(message: &str, is_json: bool) -> i32 {
    if is_json {
        println!("{}", json!({ "ok": false, "error": message }));
    } else {
        eprintln!("{NAME}: {message}");
    }
    2
}

fn print_clap_error(error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!("{NAME}: failed to print command-line error: {print_error}");
    }
    exit_code
}
