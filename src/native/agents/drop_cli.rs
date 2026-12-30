//! `bob agents drop`: human-only abandon of an agent run. Never touches
//! the bound task, except with `--log`, which files the run in the task's
//! Agent Log ([`super::log_run`]).

use std::ffi::OsString;

use clap::{Arg, ArgAction, ArgMatches, Command as ClapCommand};
use serde_json::json;

use super::{
    accept::AcceptReport,
    actor::{check_expect_state, refuse_agent_actor, settle_error},
    cli::{
        agent_arg, agent_stem, bob_dir_arg, expect_state_arg, format_arg,
        help_arg, note_json, open_for_writing, open_vault, output_format,
        parse, report_error, OutputFormat, ENVIRONMENT_HELP,
    },
    log_run::{log_run, EntryChange, LogInput, LogReport, TaskRecipe},
    model::{AgentState, SCHEMA_VERSION},
    note::{apply_drop, parse_note},
    ownership::MachineRouting,
    store::{atomic_write, clock_now, read_note, AgentsError},
};
use crate::native::style::Styler;

pub(crate) const COMMAND_DROP: &str = "bob agents drop";

/// Build the `bob agents drop` command.
pub(crate) fn drop_command() -> ClapCommand {
    ClapCommand::new(COMMAND_DROP)
        .about("Drop an agent run, or file it in its task's Agent Log")
        .long_about(
            "Set one agent note to dropped and append a timeline entry. \
             Allowed from every state except running and accepted. The \
             bound task line never changes. An already-dropped note is a \
             no-op (changed: false), even when --expect-state still names \
             the pre-drop state.\n\n\
             With --log, file a run that is over in its task's Agent Log \
             instead, so that the task is free for the next one. The \
             entry keeps the result, summary, check, evidence, and the \
             SASE block that ran. The run's link leaves the task line, and \
             the task's SASE block goes too if it is the one that ran. The \
             agent note gets logged_at and keeps its state until the \
             machine that owns the run has stopped what is left of it. \
             --log needs `run_log: true` in the agents: config block. \
             Repeating it finishes an interrupted write and never adds a \
             second entry.\n\n\
             Agents cannot run this command. See docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents drop -a bob-cli-k3\n  \
             bob agents drop -a bob-cli-k3 -s review -f json\n  \
             bob agents drop -a bob-cli-k3 --log\n  \
             bob agents drop -a bob-cli-k3 --log --keep-recipe\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n\n\
             Exit codes:\n  \
             0  dropped or logged, or already so\n  \
             1  vault I/O failure, lock busy, or, with --log, a queued \
             change is in the way or the task note changed mid-write\n  \
             2  usage or configuration error, an agent signature, a missing \
             or damaged note, a state conflict, or, with --log, the switch \
             is off, the run never started or was bound by hand, a change \
             request is pending, or the task is closed, missing, \
             ambiguous, or no longer links the run\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(agent_arg())
        .arg(bob_dir_arg())
        .arg(expect_state_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("keep-recipe")
                .long("keep-recipe")
                .short('k')
                .action(ArgAction::SetTrue)
                .requires("log")
                .help(
                    "With --log, leave the task's SASE block where it is, \
                     even if it is the one that ran",
                ),
        )
        .arg(
            Arg::new("log")
                .long("log")
                .short('l')
                .action(ArgAction::SetTrue)
                .help(
                    "File the run in its task's Agent Log and take its link \
                     off the task line (needs agents.run_log)",
                ),
        )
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
    if matches.get_flag("log") {
        let input = LogInput {
            stem: &stem,
            expect,
            keep_recipe: matches.get_flag("keep-recipe"),
        };
        return match execute_log(matches, input) {
            Ok((report, routing)) => print_log(format, &report, &routing),
            Err(error) => fail(&error),
        };
    }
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
    print_drop(format, &report, &vault.routing)
}

fn print_drop(
    format: OutputFormat,
    report: &AcceptReport,
    routing: &MachineRouting,
) -> i32 {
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
                "agent_note": note_json(&report.located, &report.note, routing),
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

fn execute_log(
    matches: &ArgMatches,
    input: LogInput<'_>,
) -> Result<(LogReport, MachineRouting), AgentsError> {
    let (vault, _lock) = open_for_writing(matches)?;
    let report = log_run(&vault, &vault.routing, input, &clock_now())?;
    Ok((report, vault.routing))
}

fn print_log(
    format: OutputFormat,
    report: &LogReport,
    routing: &MachineRouting,
) -> i32 {
    if format == OutputFormat::Json {
        println!("{}", log_json(report, routing));
    } else {
        print!("{}", log_text(report, &Styler::detect()));
    }
    0
}

/// The drop payload plus `log`.
fn log_json(report: &LogReport, routing: &MachineRouting) -> serde_json::Value {
    json!({
        "ok": true,
        "schema_version": SCHEMA_VERSION,
        "path": report.located.relative,
        "changed": report.changed,
        "state_before": report.state_before.as_str(),
        "state": report.note.facts.state.as_str(),
        "log": {
            "task": report.task,
            "line": report.line,
            "stamp": report.stamp,
            "result": report.result.as_str(),
            "entry": report.entry.as_str(),
            "recipe": report.recipe_logged.as_str(),
            "task_recipe": report.task_recipe.as_str(),
            "may_be_running": report.may_be_running,
            "owner": report.owner,
        },
        "agent_note": note_json(&report.located, &report.note, routing),
    })
}

fn log_text(report: &LogReport, styler: &Styler) -> String {
    let ok = styler.success_prefix(false);
    let path = &report.located.relative;
    if !report.changed {
        return format!("{ok} {path} is already logged on {}\n", report.task);
    }
    let mut out = format!(
        "{ok} Logged {path} on {}: {}\n",
        report.task,
        report.result.label()
    );
    let mut details = Vec::new();
    if report.entry == EntryChange::Added {
        details.push(match report.task_recipe {
            TaskRecipe::Removed => "the SASE block moved to the Agent Log",
            TaskRecipe::Kept => "the task keeps its SASE block",
            TaskRecipe::None => "the task has no SASE block",
        });
    }
    let settles = report.owner.as_ref().map(|owner| {
        if report.may_be_running {
            format!("{owner} stops what is left of the run")
        } else {
            format!("{owner} settles the run")
        }
    });
    if report.note.facts.log_settled_at.is_none() {
        details.extend(settles.as_deref());
    }
    if !details.is_empty() {
        out.push_str(&format!("  {}\n", styler.dim(&details.join(" · "))));
    }
    out
}
