//! `bob agents accept`: human-only settle of a returned agent run.

use std::ffi::OsString;

use clap::{ArgMatches, Command as ClapCommand};
use serde_json::json;

use super::{
    accept::{accept, AcceptReport},
    actor::refuse_agent_actor,
    cli::{
        agent_arg, agent_stem, bob_dir_arg, expect_state_arg, format_arg,
        help_arg, note_json, open_for_writing, output_format, parse,
        report_error, OutputFormat, ENVIRONMENT_HELP,
    },
    model::{AgentState, SCHEMA_VERSION},
    ownership::MachineRouting,
    store::{clock_now, AgentsError},
};
use crate::native::style::Styler;

pub(crate) const COMMAND_ACCEPT: &str = "bob agents accept";

/// Build the `bob agents accept` command.
pub(crate) fn accept_command() -> ClapCommand {
    ClapCommand::new(COMMAND_ACCEPT)
        .about("Accept a returned agent run and complete its bound task")
        .long_about(
            "Settle one agent run that has returned: complete the bound \
             task through the same engine as bob capture '!note:…', then \
             set the agent note to accepted, with a timeline entry and \
             state_since. Allowed only from review or review_thin. An open \
             Gmail Task stays open: only the note is accepted, and you \
             close the task yourself. A Gmail Task embedded under the \
             bound task refuses until you close it; a recurring task \
             refuses like capture; a question refuses until its answer is \
             filed. An already-accepted note is a no-op (changed: false), \
             even when --expect-state still names the pre-accept state. \
             Agents cannot run this command. See docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents accept -a bob-cli-k3\n  \
             bob agents accept -a bob-cli-k3 -s review -f json\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n\n\
             Exit codes:\n  \
             0  accepted, or already accepted\n  \
             1  vault I/O failure, lock busy, or a queued change is in the \
             way\n  \
             2  usage error, an agent signature, a missing or damaged \
             note, a state conflict, a recurring task, an open Gmail Task \
             under the bound task, or a question whose answer is not \
             filed\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(agent_arg())
        .arg(bob_dir_arg())
        .arg(expect_state_arg())
        .arg(format_arg())
        .arg(help_arg())
}

/// Run `bob agents accept`.
pub(crate) fn run_accept(args: Vec<OsString>) -> i32 {
    match parse(accept_command(), COMMAND_ACCEPT, args) {
        Ok(matches) => execute(&matches),
        Err(code) => code,
    }
}

fn execute(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let fail =
        |error: &AgentsError| report_error(COMMAND_ACCEPT, format, None, error);
    if let Err(error) = refuse_agent_actor() {
        return fail(&error);
    }
    let stem = agent_stem(matches);
    let expect = expect_state(matches);
    let (vault, _lock) = match open_for_writing(matches) {
        Ok(opened) => opened,
        Err(error) => return fail(&error),
    };
    let report = match accept(&vault, &stem, expect, &clock_now()) {
        Ok(report) => report,
        Err(error) => return fail(&error),
    };
    print_settle(format, &report, &vault.routing, "accepted")
}

pub(super) fn expect_state(matches: &ArgMatches) -> Option<AgentState> {
    matches
        .get_one::<String>("expect-state")
        .map(|word| AgentState::parse(word).expect("clap-validated state"))
}

pub(super) fn print_settle(
    format: OutputFormat,
    report: &AcceptReport,
    routing: &MachineRouting,
    done_word: &str,
) -> i32 {
    let path = report.located.relative.clone();
    if format == OutputFormat::Json {
        let mut payload = json!({
            "ok": true,
            "schema_version": SCHEMA_VERSION,
            "path": path,
            "changed": report.changed,
            "state_before": report.state_before.as_str(),
            "state": report.note.facts.state.as_str(),
            "task_changed": report.task_changed,
            "agent_note": note_json(&report.located, &report.note, routing),
        });
        if let Some(kind) = report.task_left_open {
            payload["task_left_open"] = json!(kind);
        }
        if let Some(plan) = &report.close_after {
            payload["close_after"] = json!({
                "closed": plan.closed,
                "held": plan.held,
                "message": plan.message,
            });
        }
        println!("{payload}");
        return 0;
    }
    let styler = Styler::detect();
    let after = report.note.facts.state;
    let line = if !report.changed {
        format!("{path} is already {done_word}")
    } else if after != report.state_before {
        format!(
            "Updated {path}: {} → {}",
            report.state_before.as_str(),
            after.as_str()
        )
    } else {
        format!("Updated {path} ({})", after.as_str())
    };
    println!("{} {line}", styler.success_prefix(false));
    if let Some(plan) = &report.close_after {
        println!("  {}", plan.message);
    }
    if report.task_left_open.is_some() {
        println!(
            "  The email task is still open. Close it yourself when you are \
             done with the thread."
        );
    }
    0
}
