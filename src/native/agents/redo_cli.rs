//! `bob agents redo`: human-only change request on a returned agent run.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    io::Read,
};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::json;

use super::{
    actor::{
        check_expect_state, refuse_agent_actor, refuse_logged, settle_error,
    },
    cli::{
        agent_arg, agent_stem, bob_dir_arg, expect_state_arg, format_arg,
        help_arg, note_json, open_vault, output_format, parse, report_error,
        OutputFormat, ENVIRONMENT_HELP,
    },
    model::SCHEMA_VERSION,
    note::{apply_redo, parse_note},
    store::{atomic_write, clock_now, read_note, AgentsError},
};
use crate::native::style::Styler;

pub(crate) const COMMAND_REDO: &str = "bob agents redo";

/// Build the `bob agents redo` command.
pub(crate) fn redo_command() -> ClapCommand {
    ClapCommand::new(COMMAND_REDO)
        .about("Request changes on a returned agent run")
        .long_about(
            "Write a change-request block (a UUID, requested_at, and the \
             feedback rendered inert) into the managed region of one \
             agent note, plus the sparse key change_request: <uuid>. \
             Allowed from review, review_thin, failed, or declined. \
             Feedback is at most 2000 characters; empty feedback is \
             refused. Repeating the same feedback returns the same UUID \
             with changed: false. Different feedback while one request \
             is pending needs --replace. Agents cannot run this command. \
             See docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents redo -a bob-cli-k3 -F notes.txt\n  \
             bob agents redo -a bob-cli-k3 -F - -R -f json\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n\n\
             Exit codes:\n  \
             0  recorded, or already recorded with this feedback\n  \
             1  vault I/O failure or lock busy\n  \
             2  usage error, an agent signature, a missing or damaged \
             note, empty or too-long feedback, a pending request without \
             --replace, or a state conflict\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(agent_arg())
        .arg(bob_dir_arg())
        .arg(expect_state_arg())
        .arg(
            Arg::new("feedback-file")
                .long("feedback-file")
                .short('F')
                .value_name("PATH")
                .required(true)
                .value_parser(OsStringValueParser::new())
                .help(
                    "Feedback text from PATH, or - for stdin (at most 2000 \
                     characters)",
                ),
        )
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("replace")
                .long("replace")
                .short('R')
                .action(ArgAction::SetTrue)
                .help(
                    "Replace a pending change request whose feedback \
                     differs",
                ),
        )
}

/// Run `bob agents redo`.
pub(crate) fn run_redo(args: Vec<OsString>) -> i32 {
    match parse(redo_command(), COMMAND_REDO, args) {
        Ok(matches) => execute(&matches),
        Err(code) => code,
    }
}

fn execute(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let fail =
        |error: &AgentsError| report_error(COMMAND_REDO, format, None, error);
    if let Err(error) = refuse_agent_actor() {
        return fail(&error);
    }
    let stem = agent_stem(matches);
    let expect = super::accept_cli::expect_state(matches);
    let replace = matches.get_flag("replace");
    let source = matches
        .get_one::<OsString>("feedback-file")
        .expect("required feedback-file");
    let feedback = match read_feedback(source) {
        Ok(text) => text,
        Err(error) => return fail(&error),
    };
    let vault = match open_vault(matches) {
        Ok(vault) => vault,
        Err(error) => return fail(&error),
    };
    let _lock = match vault.lock() {
        Ok(lock) => lock,
        Err(error) => return fail(&error),
    };
    let located = match vault.locate(&stem) {
        Ok(located) => located,
        Err(error) => return fail(&error),
    };
    let text = match read_note(&located) {
        Ok(text) => text,
        Err(error) => return fail(&error),
    };
    let parsed = match parse_note(&text) {
        Ok(parsed) => parsed,
        Err(damage) => {
            return fail(&AgentsError::refused(
                "agent_note_damaged",
                format!("{} is damaged: {}", located.relative, damage.reason),
            ));
        }
    };
    if let Err(error) = refuse_logged("redo", &located, &parsed.note.facts) {
        return fail(&error);
    }
    if let Err(error) = check_expect_state(
        parsed.note.facts.state,
        expect,
        false,
        &located.relative,
    ) {
        return fail(&error);
    }
    let outcome = match apply_redo(
        &text,
        &located.stem,
        &feedback,
        replace,
        &clock_now(),
    ) {
        Ok(outcome) => outcome,
        Err(error) => return fail(&settle_error("redo", &located, error)),
    };
    if outcome.changed
        && let Err(error) = atomic_write(&located.absolute, &outcome.text)
    {
        return fail(&AgentsError::io(
            "io_error",
            format!("write {}: {error}", located.absolute.display()),
        ));
    }
    let path = located.relative.clone();
    if format == OutputFormat::Json {
        let change = outcome.note.change_request.as_ref();
        println!(
            "{}",
            json!({
                "ok": true,
                "schema_version": SCHEMA_VERSION,
                "path": path,
                "changed": outcome.changed,
                "state": outcome.note.facts.state.as_str(),
                "change_request": change.map(|change| json!({
                    "id": change.id,
                    "requested_at": change.requested_at,
                    "feedback": change.feedback,
                })),
                "agent_note": note_json(&located, &outcome.note, &vault.routing),
            })
        );
        return 0;
    }
    let styler = Styler::detect();
    let line = if !outcome.changed {
        format!("{path} already has this change request")
    } else {
        format!("Recorded a change request on {path}")
    };
    println!("{} {line}", styler.success_prefix(false));
    0
}

fn read_feedback(source: &OsStr) -> Result<String, AgentsError> {
    if source == OsStr::new("-") {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map_err(|error| {
            AgentsError::io("io_error", format!("read stdin: {error}"))
        })?;
        return Ok(text);
    }
    fs::read_to_string(source).map_err(|error| {
        AgentsError::refused(
            "invalid_value",
            format!(
                "could not read --feedback-file {}: {error}",
                PathDisplay(source)
            ),
        )
    })
}

struct PathDisplay<'a>(&'a OsStr);

impl std::fmt::Display for PathDisplay<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0.to_string_lossy())
    }
}
