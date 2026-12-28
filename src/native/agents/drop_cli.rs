//! `bob agents drop`: human-only abandon of an agent run. Never touches
//! the bound task.

use std::ffi::OsString;

use clap::{ArgMatches, Command as ClapCommand};
use serde_json::json;

use super::{
    accept::AcceptReport,
    actor::{check_expect_state, refuse_agent_actor, settle_error},
    cli::{
        agent_arg, agent_stem, bob_dir_arg, expect_state_arg, format_arg,
        help_arg, note_json, open_vault, output_format, parse, report_error,
        OutputFormat, ENVIRONMENT_HELP,
    },
    model::{AgentState, SCHEMA_VERSION},
    note::{apply_drop, parse_note},
    store::{atomic_write, clock_now, read_note, AgentsError},
};
use crate::native::style::Styler;

pub(crate) const COMMAND_DROP: &str = "bob agents drop";

/// Build the `bob agents drop` command.
pub(crate) fn drop_command() -> ClapCommand {
    ClapCommand::new(COMMAND_DROP)
        .about("Drop an agent run without touching its bound task")
        .long_about(
            "Set one agent note to dropped and append a timeline entry. \
             Allowed from every state except running and accepted. The \
             bound task line never changes. An already-dropped note is a \
             no-op (changed: false), even when --expect-state still names \
             the pre-drop state. Agents cannot run this command. See \
             docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents drop -a bob-cli-k3\n  \
             bob agents drop -a bob-cli-k3 -s review -f json\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n\n\
             Exit codes:\n  \
             0  dropped, or already dropped\n  \
             1  vault I/O failure or lock busy\n  \
             2  usage error, an agent signature, a missing or damaged \
             note, or a state conflict\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(agent_arg())
        .arg(bob_dir_arg())
        .arg(expect_state_arg())
        .arg(format_arg())
        .arg(help_arg())
}

/// Run `bob agents drop`.
pub(crate) fn run_drop(args: Vec<OsString>) -> i32 {
    match parse(drop_command(), COMMAND_DROP, args) {
        Ok(matches) => execute(&matches),
        Err(code) => code,
    }
}

fn execute(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let fail =
        |error: &AgentsError| report_error(COMMAND_DROP, format, None, error);
    if let Err(error) = refuse_agent_actor() {
        return fail(&error);
    }
    let stem = agent_stem(matches);
    let expect = super::accept_cli::expect_state(matches);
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
    let state_before = parsed.note.facts.state;
    let already = state_before == AgentState::Dropped;
    if let Err(error) =
        check_expect_state(state_before, expect, already, &located.relative)
    {
        return fail(&error);
    }
    let outcome = match apply_drop(&text, &clock_now()) {
        Ok(outcome) => outcome,
        Err(error) => return fail(&settle_error("drop", &located, error)),
    };
    if outcome.changed
        && let Err(error) = atomic_write(&located.absolute, &outcome.text)
    {
        return fail(&AgentsError::io(
            "io_error",
            format!("write {}: {error}", located.absolute.display()),
        ));
    }
    let report = AcceptReport {
        changed: outcome.changed,
        state_before,
        note: outcome.note,
        located,
        task_changed: false,
        task_left_open: None,
        close_after: None,
    };
    print_drop(format, &report)
}

fn print_drop(format: OutputFormat, report: &AcceptReport) -> i32 {
    let path = report.located.relative.clone();
    if format == OutputFormat::Json {
        println!(
            "{}",
            json!({
                "ok": true,
                "schema_version": SCHEMA_VERSION,
                "path": path,
                "changed": report.changed,
                "state_before": report.state_before.as_str(),
                "state": report.note.facts.state.as_str(),
                "agent_note": note_json(&report.located, &report.note),
            })
        );
        return 0;
    }
    let styler = Styler::detect();
    let after = report.note.facts.state;
    let line = if !report.changed {
        format!("{path} is already dropped")
    } else {
        format!(
            "Updated {path}: {} → {}",
            report.state_before.as_str(),
            after.as_str()
        )
    };
    println!("{} {line}", styler.success_prefix(false));
    0
}
