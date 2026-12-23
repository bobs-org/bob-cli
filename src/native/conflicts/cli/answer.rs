//! `bob conflicts resolve` and `bob conflicts undo`.
//!
//! Exit 0 when the answer is in the vault, or the preview printed; 1 when
//! something is in the way; 2 for a request that cannot be right; 3 when the
//! list or a note is not what the request was about. Nothing is written
//! unless the exit code is 0.

use std::{ffi::OsString, fmt::Write as _, iter};

use clap::{Arg, ArgAction, ArgGroup, ArgMatches, Command as ClapCommand};

use super::{
    bob_dir_arg, counted, format_arg, human_row, is_json, print_clap_error,
    print_error, vault_from_matches, vault_problem,
};
use crate::native::{
    conflicts::{
        answer::{
            self, Action, Answered, Failure, FileDiff, Outcome, Request,
            Selection,
        },
        note_name,
    },
    ob,
    style::Styler,
};

/// Rows of one file a preview or a receipt prints.
const MAX_ROWS: usize = 40;

const ENVIRONMENT_HELP: &str = "Environment:\n  BOB_DIR                    Bob vault root when --bob-dir is omitted\n  BOB_VAULT_SYNC_LOCK_FILE   Maintenance lock; defaults to ${XDG_RUNTIME_DIR:-/tmp}/bob_sync.lock\n  BOB_VAULT_SYNC_STATE_FILE  Vault-sync status record; nothing is written while sync is stopped\n  NO_COLOR                   Disable colored output";

const EXIT_HELP: &str = "Exit codes:\n  0  written, or the preview printed\n  1  something is in the way, such as a running sync\n  2  usage error, an agent asked, or that choice is not offered\n  3  the list or a note has changed since\n\nNothing is written unless the exit code is 0.";

pub(crate) fn build_cli_resolve() -> ClapCommand {
    ClapCommand::new("bob conflicts resolve")
        .about("Answer conflicts: put a change back, or keep the note as it is")
        .long_about(
            "Answer one or more conflicts from `bob conflicts`. The notes, the \
             answers, and what it takes to undo them land in one local commit, \
             or nothing changes. The next `bob vault-sync` publishes it.\n\n\
             Without --choice each conflict gets its default, which never \
             takes anything out of the vault. The choices are listed with each \
             conflict:\n  \
             restore  Put the change back where it belonged. An edit is applied \
             to the note as it is now, so later edits stay\n  \
             keep     Leave the note as it is\n  \
             delete   Take out what the other side had deleted\n  \
             retry    Let the next sync make a queued change that can be made \
             now\n  \
             dismiss  Drop a queued change, and the ones that wait for it\n\n\
             Several conflicts at once, and a choice that replaces or deletes \
             something, need the --revision that a preview or the list printed. \
             If anything has changed since, nothing is written.\n\n\
             Agents cannot answer conflicts.",
        )
        .after_help(format!(
            "Examples:\n  bob conflicts resolve -i c-4f1a90b2c7d3\n  bob conflicts resolve -i c-4f1a90b2c7d3 -c keep\n  bob conflicts resolve -A -d                      Preview every safe restore\n  bob conflicts resolve -A -R 5b0e7d2c9a1f4e63     Make them\n\n{ENVIRONMENT_HELP}\n\n{EXIT_HELP}\n\nSee docs/conflicts.md."
        ))
        .arg(
            Arg::new("all")
                .long("all")
                .short('A')
                .action(ArgAction::SetTrue)
                .conflicts_with("choice")
                .help(
                    "Restore every lost task that can go back unseen; what \
                     needs a decision stays open",
                ),
        )
        .arg(bob_dir_arg())
        .arg(
            Arg::new("choice")
                .long("choice")
                .short('c')
                .value_name("CHOICE")
                .help(
                    "The choice to make: restore, keep, delete, retry, or \
                     dismiss; defaults to each conflict's own",
                ),
        )
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .short('d')
                .action(ArgAction::SetTrue)
                .help("Show what would change and its revision; write nothing"),
        )
        .arg(format_arg())
        .arg(
            Arg::new("id")
                .long("id")
                .short('i')
                .value_name("ID")
                .action(ArgAction::Append)
                .help("The conflict to answer; repeat for more"),
        )
        .arg(
            Arg::new("revision")
                .long("revision")
                .short('R')
                .value_name("REVISION")
                .help(
                    "The list you saw; needed for several conflicts, for a \
                     choice that replaces or deletes, and with -f json",
                ),
        )
        .group(
            ArgGroup::new("selection")
                .args(["all", "id"])
                .required(true),
        )
}

pub(crate) fn build_cli_undo() -> ClapCommand {
    ClapCommand::new("bob conflicts undo")
        .about("Take back the last answer given on this machine")
        .long_about(
            "Take back the last answer given on this machine, with every \
             conflict it was about. The notes read as they did before, byte for \
             byte, and the conflicts are open again. Later edits elsewhere in \
             a note stay. If one is in the same place, nothing is written.\n\n\
             Run it again to take back the answer before that. Agents cannot \
             undo answers.",
        )
        .after_help(format!(
            "Examples:\n  bob conflicts undo\n  bob conflicts undo -r r-7c1f04a9d2be\n\n{ENVIRONMENT_HELP}\n\n{EXIT_HELP}\n\nSee docs/conflicts.md."
        ))
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(
            Arg::new("receipt")
                .long("receipt")
                .short('r')
                .value_name("RECEIPT")
                .help(
                    "Refuse unless this is the last answer; needed with \
                     -f json",
                ),
        )
}

pub(crate) fn run_resolve(args: Vec<OsString>) -> i32 {
    run(build_cli_resolve(), "bob conflicts resolve", args, |it| {
        let text = |name: &str| it.get_one::<String>(name).cloned();
        let selection = if it.get_flag("all") {
            Selection::AllSafe
        } else {
            Selection::Ids(
                it.get_many::<String>("id")
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect(),
            )
        };
        let request = Request {
            selection,
            choice: text("choice"),
            revision: text("revision"),
            is_client: is_json(it),
            dry_run: it.get_flag("dry-run"),
        };
        answer::resolve(&vault_from_matches(it), &ob::child_env(), &request)
    })
}

pub(crate) fn run_undo(args: Vec<OsString>) -> i32 {
    run(build_cli_undo(), "bob conflicts undo", args, |it| {
        let receipt = it.get_one::<String>("receipt").map(String::as_str);
        let vault = vault_from_matches(it);
        answer::undo(&vault, &ob::child_env(), receipt, is_json(it))
    })
}

fn run(
    command: ClapCommand,
    name: &str,
    args: Vec<OsString>,
    act: impl FnOnce(&ArgMatches) -> Result<Outcome, Failure>,
) -> i32 {
    let matches = match command
        .try_get_matches_from(iter::once(OsString::from(name)).chain(args))
    {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    let is_json = is_json(&matches);
    if let Some(problem) = vault_problem(&vault_from_matches(&matches)) {
        return print_error(is_json, "vault_unusable", &problem);
    }
    let outcome = match act(&matches) {
        Ok(outcome) => outcome,
        Err(failure) => {
            print_error(is_json, failure.code, &failure.message);
            return failure.exit_code;
        }
    };
    if is_json {
        match serde_json::to_string(&outcome) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                return print_error(is_json, "internal", &error.to_string());
            }
        }
    } else {
        print!("{}", human(&outcome, Styler::detect()));
    }
    0
}

fn human(outcome: &Outcome, styler: Styler) -> String {
    let mut out = String::new();
    let head = if outcome.dry_run {
        styler.bold(&format!("Preview · {}", outcome.label))
    } else {
        styler.green(&format!("✓ {}", outcome.label))
    };
    let _ = writeln!(out, "{head}");
    if outcome.answered.len() > 1 {
        for answered in &outcome.answered {
            out.push_str(&human_answered(answered, styler));
        }
    }
    for file in &outcome.files {
        out.push_str(&human_file(file, styler));
    }
    if outcome.files.is_empty() {
        let _ = writeln!(out, "  {}", styler.dim("No note changes."));
    }
    let _ = writeln!(
        out,
        "{}",
        match outcome.remaining {
            0 => styler.green("Nothing left to answer"),
            count => styler.yellow(&format!(
                "{} left to answer",
                counted(count, "conflict")
            )),
        }
    );
    let next = match (&outcome.revision, &outcome.receipt) {
        (Some(revision), _) if outcome.dry_run => {
            Some(format!("To do this, replace -d with: -R {revision}"))
        }
        (_, Some(receipt)) => {
            Some(format!("Undo: bob conflicts undo -r {receipt}"))
        }
        _ => None,
    };
    if let Some(next) = next {
        let _ = writeln!(out, "{}", styler.dim(&next));
    }
    out
}

fn human_answered(answered: &Answered, styler: Styler) -> String {
    let choice = answered.choice.as_deref().unwrap_or("reopened");
    let line = answered
        .line
        .map(|line| format!(":{line}"))
        .unwrap_or_default();
    format!(
        "  {}  {} {}\n",
        styler.yellow(choice),
        answered.title,
        styler.dim(&format!("· {}{line}", note_name(&answered.path)))
    )
}

fn human_file(file: &FileDiff, styler: Styler) -> String {
    let mut out = String::new();
    let action = match file.action {
        Action::Create => "create",
        Action::Update => "update",
        Action::Delete => "delete",
    };
    let _ = writeln!(
        out,
        "  {} {}",
        styler.bold(note_name(&file.path)),
        styler.dim(action)
    );
    for row in file.rows.iter().take(MAX_ROWS) {
        let _ = writeln!(out, "    {}", human_row(row, styler));
    }
    if file.rows.len() > MAX_ROWS {
        let more = counted(file.rows.len() - MAX_ROWS, "more line");
        let _ = writeln!(out, "    {}", styler.dim(&format!("… {more}")));
    }
    out
}
