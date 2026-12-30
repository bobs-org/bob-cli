use std::{
    ffi::OsString,
    io::{self, Read},
    iter,
    path::PathBuf,
};

use clap::{value_parser, Arg, ArgAction, Command};
use serde_json::json;

use super::{render, Refusal};
use crate::native::{capture_language::GRAMMAR_REVISION, env};

const NAME: &str = "bob capture-draft";

pub(crate) fn build_cli() -> Command {
    Command::new(NAME)
        .about("Turn one task from stdin into a reusable capture draft")
        .long_about("Read a complete Markdown note from stdin and print one task as a new capture draft. \
Select the task by its one-based line number, even if it is closed or has no ID.\n\n\
Keep notes, drawers and requirements. Omit task metadata, note stamps and managed rows. \
Human mode prints only the draft to stdout and reports omissions and moved bullets on stderr. \
If pasting could change the words or trigger another action, the command refuses. \
It never writes the vault or accesses the clipboard.")
        .after_help("Examples:\n  bob capture-draft -l 12 -n work.md < work.md\n  bob capture-draft -f json -l 3 < inbox.md")
        .disable_help_flag(true)
        .arg(Arg::new("bob-dir").long("bob-dir").short('b').value_name("DIR")
            .value_parser(value_parser!(PathBuf)).help("Vault root for task settings (defaults to BOB_DIR or ~/bob)"))
        .arg(Arg::new("format").long("format").short('f').value_name("FORMAT")
            .value_parser(["human", "json"]).default_value("human").help("Output format"))
        .arg(Arg::new("help").long("help").short('h').action(ArgAction::Help).help("Show help"))
        .arg(Arg::new("line").long("line").short('l').value_name("LINE")
            .required(true).value_parser(value_parser!(usize)).help("One-based line of the task checkbox"))
        .arg(Arg::new("note").long("note").short('n').value_name("NOTE")
            .value_parser(value_parser!(PathBuf)).help("Vault-relative source path to qualify same-note links"))
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let matches = match build_cli()
        .try_get_matches_from(iter::once(OsString::from(NAME)).chain(args))
    {
        Ok(matches) => matches,
        Err(error) => {
            let _ = error.print();
            return error.exit_code();
        }
    };
    let json = matches
        .get_one::<String>("format")
        .is_some_and(|v| v == "json");
    let line = *matches.get_one::<usize>("line").expect("required line");
    let vault = matches
        .get_one::<PathBuf>("bob-dir")
        .cloned()
        .unwrap_or_else(env::bob_dir);
    let note = matches.get_one::<PathBuf>("note").map(PathBuf::as_path);
    let mut buffer = String::new();
    let result = io::stdin()
        .read_to_string(&mut buffer)
        .map_err(|e| Refusal {
            code: "read_failed",
            message: format!("Cannot read note from stdin. {e}"),
        })
        .and_then(|_| render(&buffer, line, note, &vault));
    match result {
        Ok(draft) => {
            if json {
                println!(
                    "{}",
                    json!({"ok":true, "schema_version":1, "grammar":GRAMMAR_REVISION,
                    "line":line, "text":draft.text, "left_out":draft.left_out, "raised":draft.raised})
                );
            } else {
                println!("{}", draft.text);
                for omission in draft.left_out {
                    eprintln!("Left out {omission}");
                }
                if draft.raised > 0 {
                    let noun = if draft.raised == 1 {
                        "bullet"
                    } else {
                        "bullets"
                    };
                    eprintln!("{} {noun} moved up", draft.raised);
                }
            }
            0
        }
        Err(error) => {
            if json {
                println!(
                    "{}",
                    json!({"ok":false, "schema_version":1, "grammar":GRAMMAR_REVISION,
                    "line":line, "code":error.code,"message":error.message})
                );
            } else {
                eprintln!("{NAME}: {}", error.message);
            }
            1
        }
    }
}
