//! `bob agents refuse`: the dispatch bridge's self-clearing refusal row.
//!
//! The command checks ownership from task bytes read under the vault lock.
//! A non-owner gets `wrong_machine`; a host outside the configured list
//! gets `not_writer`. The planner
//! ([`super::refuse`]) runs under the vault lock against bytes read under
//! it; the residence note is rewritten atomically only when it still holds
//! those bytes. Like the other `bob agents` writers it never runs
//! vault-sync or commits.

use std::{ffi::OsString, fs};

use clap::{
    builder::PossibleValuesParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::json;

use super::{
    cli::{
        bob_dir_arg, format_arg, help_arg, open_vault, output_format, parse,
        report_error, OutputFormat,
    },
    model::SCHEMA_VERSION,
    ownership::{require_task_owner, MachineRouting},
    refuse::{
        plan_refuse, Refusal, RefuseAction, RefuseInput, RefusePlan,
        RefuseReport,
    },
    store::{atomic_write, lock_vault, AgentsError},
};
use crate::native::{note_tasks, style::Styler};

pub(crate) const COMMAND_REFUSE: &str = "bob agents refuse";

/// Build the `bob agents refuse` command.
pub(crate) fn refuse_command() -> ClapCommand {
    ClapCommand::new(COMMAND_REFUSE)
        .about("Show or clear why dispatch refused a requested task")
        .long_about(
            "Write one managed refusal row, '- ⚠️ AGENT: <reason> · <fix>', \
             as a direct child of a requested task, in one guarded write \
             under the vault lock. A new row goes directly under the task \
             line; an existing row is replaced in place and any duplicate \
             is deleted, so exactly one remains. --clear deletes it. A \
             replay is a byte-identical no-op. The task line, its tags, \
             its lane, and every other row never change, so the task's \
             intent_digest stays the same; a row under a nested subtask \
             belongs to that subtask. Reason and fix text is rendered \
             inert: tags, links, fields, and Templater openers stay plain \
             text. A Done or Cancelled task refuses. Dispatch writes are \
             checked against the request owner, and an unset agents.writer \
             default refuses. See docs/agents.md.",
        )
        .after_help(
            "Examples:\n  \
             bob agents refuse -t 'work.md@1a2b3c4d' -r 'not open for dispatch' -F 'add Garden to dispatch_ok, or remove the tag' -o dispatch\n  \
             bob agents refuse -t work.md#^gkeep-images -c -o dispatch -f json\n\n\
             Environment:\n  \
             BOB_DIR          Bob vault root when --bob-dir is omitted\n  \
             BOB_CONFIG_FILE  Config file; agents.writer is the default owner\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${XDG_RUNTIME_DIR:-/tmp}/bob_sync.lock\n  \
             HOSTNAME         This host's name, compared with agents.machines\n  \
             NO_COLOR         Disable colored output\n\n\
             Exit codes:\n  \
             0  the row was written, cleared, or already right\n  \
             1  vault I/O failure, lock busy, or the note changed mid-write\n  \
             2  usage or configuration error, not a configured machine or owner, \
             bad locator, empty text, or a missing or closed task\n\n\
             See docs/agents.md.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(
            Arg::new("clear")
                .long("clear")
                .short('c')
                .action(ArgAction::SetTrue)
                .help(
                    "Delete the refusal row instead; --reason and --fix may \
                     be omitted and are ignored",
                ),
        )
        .arg(
            Arg::new("fix")
                .long("fix")
                .short('F')
                .value_name("TEXT")
                .required_unless_present("clear")
                .help("The exact fix, shown after the reason"),
        )
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("origin")
                .long("origin")
                .short('o')
                .value_name("ORIGIN")
                .required(true)
                .value_parser(PossibleValuesParser::new(["dispatch"]))
                .help("Who writes: dispatch (checked against the task owner)"),
        )
        .arg(
            Arg::new("reason")
                .long("reason")
                .short('r')
                .value_name("TEXT")
                .required_unless_present("clear")
                .help("Why the request was refused"),
        )
        .arg(
            Arg::new("task")
                .long("task")
                .short('t')
                .value_name("LOCATOR")
                .required(true)
                .help(
                    "Task: the record's locator (path@hex8[~N] or \
                     path#^id), note:block-id, or [[note#^block-id]]",
                ),
        )
}

/// Run `bob agents refuse`.
pub(crate) fn run_refuse(args: Vec<OsString>) -> i32 {
    match parse(refuse_command(), COMMAND_REFUSE, args) {
        Ok(matches) => execute(&matches),
        Err(code) => code,
    }
}

fn refuse_input(matches: &ArgMatches) -> RefuseInput {
    let text =
        |key: &str| matches.get_one::<String>(key).cloned().unwrap_or_default();
    RefuseInput {
        locator: text("task"),
        refusal: (!matches.get_flag("clear")).then(|| Refusal {
            reason: text("reason"),
            fix: text("fix"),
        }),
    }
}

fn execute(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let input = refuse_input(matches);
    let fail =
        |error: &AgentsError| report_error(COMMAND_REFUSE, format, None, error);
    let vault = match open_vault(matches) {
        Ok(vault) => vault,
        Err(error) => return fail(&error),
    };
    let _lock = match lock_vault() {
        Ok(lock) => lock,
        Err(error) => return fail(&error),
    };
    let task_settings = note_tasks::read_settings(&vault.root);
    let plan = match plan_refuse(&vault, &task_settings, &input) {
        Ok(plan) => plan,
        Err(error) => return fail(&error),
    };
    let routing = match MachineRouting::load() {
        Ok(routing) => routing,
        Err(error) => return fail(&error),
    };
    if let Err(error) = require_task_owner(
        &routing,
        &plan.residence.1,
        plan.report.line,
        &task_settings,
    ) {
        return fail(&error);
    }
    if let Err(error) = install(&plan) {
        return report_error(
            COMMAND_REFUSE,
            format,
            Some(&plan.report.residence),
            &error,
        );
    }
    if format == OutputFormat::Json {
        println!("{}", report_json(&plan.report));
    } else {
        print!("{}", report_text(&plan.report, &Styler::detect()));
    }
    0
}

/// Write the residence note when the plan changed it and the note still
/// holds the bytes it was planned against.
pub(super) fn install(plan: &RefusePlan) -> Result<(), AgentsError> {
    let (path, before, after) = &plan.residence;
    if after == before {
        return Ok(());
    }
    let live = fs::read_to_string(path).map_err(|error| {
        AgentsError::io("io_error", format!("read {}: {error}", path.display()))
    })?;
    if live != *before {
        return Err(AgentsError::io(
            "stale_note",
            format!(
                "{} changed while refuse was planning; nothing was written, \
                 run refuse again",
                plan.report.residence
            ),
        ));
    }
    atomic_write(path, after).map_err(|error| {
        AgentsError::io(
            "io_error",
            format!("write {}: {error}", path.display()),
        )
    })
}

fn report_json(report: &RefuseReport) -> serde_json::Value {
    json!({
        "ok": true,
        "schema_version": SCHEMA_VERSION,
        "changed": report.changed,
        "action": report.action.as_str(),
        "locator": report.locator,
        "path": report.residence,
        "line": report.line,
        "row": report.row,
        "digest": report.digest,
        "intent_digest": report.intent_digest,
        "note_revision": report.note_revision,
    })
}

fn report_text(report: &RefuseReport, styler: &Styler) -> String {
    let prefix = styler.success_prefix(false);
    let task = styler.bold(&report.locator);
    let row = report.row.as_deref().unwrap_or_default();
    match report.action {
        RefuseAction::Added => {
            format!("{prefix} Refused {task}: {}\n", styler.dim(row))
        }
        RefuseAction::Replaced => {
            format!(
                "{prefix} Updated the refusal on {task}: {}\n",
                styler.dim(row)
            )
        }
        RefuseAction::Cleared => {
            format!("{prefix} Cleared the refusal on {task}\n")
        }
        RefuseAction::Unchanged if report.row.is_some() => format!(
            "{prefix} {} already shows this refusal; nothing to do\n",
            report.locator
        ),
        RefuseAction::Unchanged => format!(
            "{prefix} {} has no refusal row; nothing to do\n",
            report.locator
        ),
    }
}
