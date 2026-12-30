use std::{
    ffi::OsString,
    io::{self, Read},
    iter,
    path::{Path, PathBuf},
};

use clap::{value_parser, Arg, ArgAction, ArgGroup, ArgMatches, Command};
use serde_json::{json, Value};

use super::{
    place::{self, Insertion},
    saved, Draft, Note, Refusal,
};
use crate::native::{
    capture::request_context::RequestScope, capture_language::GRAMMAR_REVISION,
    env, note_tasks::TaskRef,
};

const NAME: &str = "bob capture-draft";

/// Bump only for a breaking change to the JSON object below; new optional
/// fields keep version 1.
const SCHEMA_VERSION: u32 = 1;

pub(crate) fn build_cli() -> Command {
    Command::new(NAME)
        .about("Turn one task into a reusable capture draft")
        .long_about("Print one task of a note as a new capture draft. Closed tasks and tasks without an ID work too.\n\n\
Name the task in one of two ways. With --line, pass the complete Markdown note on stdin and its one-based line. \
With --task-ref, Bob reads the saved note named by --note and takes a task picker's ref, so a task that only moved is still found.\n\n\
Keep notes, drawers and requirements. Omit task metadata, note stamps and managed rows. \
Human mode prints only the draft to stdout and reports omissions and moved bullets on stderr. \
If pasting could change the words or trigger another action, the command refuses.\n\n\
With --at, the copy is placed in DRAFT, the capture text being typed. It goes to the caret's empty line, \
or below the item or list that holds the caret. Bob reads both drafts and refuses if anything but the copy is new. \
Human mode then prints the whole resulting draft.\n\n\
It never writes the vault or accesses the clipboard.")
        .after_help("Examples:\n  bob capture-draft -l 12 -n work.md < work.md\n  bob capture-draft -f json -l 3 < inbox.md\n  bob capture-draft -n work.md -t 12:1a2b3c4d\n  bob capture-draft -f json -n work.md -t 12:1a2b3c4d -a 1 -- 'Buy milk @errands'")
        .disable_help_flag(true)
        .arg(Arg::new("at").long("at").short('a').value_name("LINE")
            .value_parser(value_parser!(usize)).requires("draft").help("One-based line of DRAFT that holds the caret; places the copy there"))
        .arg(Arg::new("bob-dir").long("bob-dir").short('b').value_name("DIR")
            .value_parser(value_parser!(PathBuf)).help("Vault root for notes and task settings (defaults to BOB_DIR or ~/bob)"))
        .arg(Arg::new("format").long("format").short('f').value_name("FORMAT")
            .value_parser(["human", "json"]).default_value("human").help("Output format"))
        .arg(Arg::new("help").long("help").short('h').action(ArgAction::Help).help("Show help"))
        .arg(Arg::new("line").long("line").short('l').value_name("LINE")
            .value_parser(value_parser!(usize)).help("One-based line of the task checkbox in the note on stdin"))
        .arg(Arg::new("note").long("note").short('n').value_name("NOTE")
            .value_parser(value_parser!(PathBuf)).help("Vault-relative source path; read with --task-ref, and qualifies same-note links"))
        .arg(Arg::new("task-ref").long("task-ref").short('t').value_name("REF")
            .value_parser(parse_task_ref).requires("note").help("Task picker ref, <line>:<digest>, of a task saved in NOTE"))
        .arg(Arg::new("draft").value_name("DRAFT").num_args(1..).last(true)
            .requires("at").help("Capture draft to place the copy in, after --; multiple args are joined with spaces"))
        .group(ArgGroup::new("source").args(["line", "task-ref"]).required(true))
}

fn parse_task_ref(value: &str) -> Result<TaskRef, String> {
    TaskRef::parse(value).ok_or_else(|| {
        "expected <line>:<digest>, for example 12:1a2b3c4d".into()
    })
}

/// A caret in the draft that the copy goes into.
struct Site {
    draft: String,
    /// Zero-based editor line.
    caret: usize,
}

impl Site {
    fn from_matches(matches: &ArgMatches) -> Result<Option<Self>, String> {
        let Some(&at) = matches.get_one::<usize>("at") else {
            return Ok(None);
        };
        let draft = matches
            .get_many::<String>("draft")
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        let lines = place::editor_lines(&draft).len();
        if at == 0 || at > lines {
            return Err(format!(
                "--at must be a line of the draft, from 1 to {lines}"
            ));
        }
        Ok(Some(Self {
            draft,
            caret: at - 1,
        }))
    }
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
    let is_json = matches
        .get_one::<String>("format")
        .is_some_and(|v| v == "json");
    let site = match Site::from_matches(&matches) {
        Ok(site) => site,
        Err(message) => {
            if is_json {
                println!("{}", json!({ "ok": false, "error": message }));
            } else {
                eprintln!("{NAME}: {message}");
            }
            return 2;
        }
    };
    let vault = matches
        .get_one::<PathBuf>("bob-dir")
        .cloned()
        .unwrap_or_else(env::bob_dir);

    // The note and up to four drafts share this command's lookups.
    let _request_scope = RequestScope::enter();
    let (line, result) = copy(&matches, &vault);
    let result = result.and_then(|copy| {
        let placed = site
            .as_ref()
            .map(|site| {
                place::place(&site.draft, site.caret, &copy.text, &vault)
            })
            .transpose()?;
        Ok((copy, placed))
    });
    match result {
        Ok((copy, placed)) => {
            if is_json {
                println!("{}", success_json(line, &copy, placed.as_ref()));
            } else {
                match (&site, &placed) {
                    (Some(site), Some(placed)) => {
                        println!("{}", placed.apply(&site.draft));
                    }
                    _ => println!("{}", copy.text),
                }
                for notice in copy.notices() {
                    eprintln!("{notice}");
                }
            }
            0
        }
        Err(error) => {
            if is_json {
                println!(
                    "{}",
                    json!({"ok":false, "schema_version":SCHEMA_VERSION, "grammar":GRAMMAR_REVISION,
                    "line":line, "code":error.code,"message":error.message})
                );
            } else {
                eprintln!("{NAME}: {}", error.message);
            }
            1
        }
    }
}

/// The copy, and the line it came from as far as that is known.
fn copy(matches: &ArgMatches, vault: &Path) -> (usize, Result<Draft, Refusal>) {
    let path = matches.get_one::<PathBuf>("note").map(PathBuf::as_path);
    let wanted = matches.get_one::<TaskRef>("task-ref");
    let line = wanted.map_or_else(
        || *matches.get_one::<usize>("line").expect("a required source"),
        |wanted| wanted.line,
    );
    let contents = match wanted {
        Some(_) => saved::read(vault, path.expect("required by --task-ref")),
        None => read_stdin(),
    };
    let contents = match contents {
        Ok(contents) => contents,
        Err(refusal) => return (line, Err(refusal)),
    };
    let note = Note::new(&contents, vault);
    match wanted.map_or(Ok(line), |wanted| note.line_of(wanted)) {
        Ok(line) => (line, note.draft(line, path)),
        Err(refusal) => (line, Err(refusal)),
    }
}

fn read_stdin() -> Result<String, Refusal> {
    let mut buffer = String::new();
    io::stdin()
        .read_to_string(&mut buffer)
        .map_err(|e| Refusal {
            code: "read_failed",
            message: format!("Cannot read note from stdin. {e}"),
        })?;
    Ok(buffer)
}

fn success_json(
    line: usize,
    copy: &Draft,
    placed: Option<&Insertion>,
) -> Value {
    let mut value = json!({
        "ok": true,
        "schema_version": SCHEMA_VERSION,
        "grammar": GRAMMAR_REVISION,
        "line": line,
        "text": copy.text,
        "left_out": copy.left_out,
        "raised": copy.raised,
        "notices": copy.notices(),
    });
    if let Some(placed) = placed {
        value["insert"] = json!({
            "after_line": placed.after_line,
            "text": placed.text,
            "caret_line": placed.caret_line,
        });
    }
    value
}
