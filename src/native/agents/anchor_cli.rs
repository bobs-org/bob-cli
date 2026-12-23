//! `bob agents anchor`: the dispatch bridge's twin-safe block-ID write.
//!
//! The command checks ownership from task bytes read under the vault lock.
//! A non-owner gets `wrong_machine`; a host outside the configured list
//! gets `not_writer`. The planner
//! ([`super::anchor`]) runs under the vault lock against bytes read under
//! it; the residence note is rewritten atomically only when it still holds
//! those bytes. On a server the edit may be queued for the enrolled machine
//! instead ([`super::queued`]). Like the other `bob agents` writers it never
//! runs vault-sync or commits.

use std::{ffi::OsString, fs};

use clap::{
    builder::PossibleValuesParser, value_parser, Arg, ArgMatches,
    Command as ClapCommand,
};
use serde_json::json;

use super::{
    anchor::{plan_anchor, AnchorInput, AnchorPlan, AnchorReport},
    cli::{
        bob_dir_arg, format_arg, help_arg, open_for_writing, output_format,
        parse, report_error, OutputFormat,
    },
    model::SCHEMA_VERSION,
    ownership::{require_task_owner, MachineRouting},
    queued::{mark_queued, queued_text, Edit},
    store::{atomic_write, fault_point, AgentsError, AgentsVault},
};
use crate::native::{
    env as bob_env,
    note_tasks::{self, NoteTaskSettings},
    style::Styler,
};

pub(crate) const COMMAND_ANCHOR: &str = "bob agents anchor";

/// Build the `bob agents anchor` command.
pub(crate) fn anchor_command() -> ClapCommand {
    ClapCommand::new(COMMAND_ANCHOR)
        .about("Anchor a requested task with a block ID for dispatch")
        .long_about(
            "Give one requested task a block ID in one guarded write under \
             the vault lock, so later dispatch writes name it as \
             path#^block-id. Pass the --expect, --revision, and \
             --occurrence values from the task's bob agents requests \
             record. When the note changed since that read, an id-less \
             locator is re-resolved by intent digest plus occurrence, so \
             identical twin lines are never confused; a task whose intent \
             changed writes nothing and exits 3. A task that already has a \
             block ID is reported unchanged, so a replay is a byte-identical \
             no-op. Only the task line's trailing block ID is written. \
             Dispatch writes require the request owner and an agents.writer \
             default. A machine in notes.servers queues the write for the \
             enrolled machine. See docs/agents.md.",
        )
        .after_help(
            "Examples:\n  \
             bob agents anchor -t 'work.md@1a2b3c4d~2' -e 3f2a9c01b7de -R 9c1e0a7b5d3f2e48 -n 1 -o dispatch\n  \
             bob agents anchor -t work.md#^gkeep-images -e 3f2a9c01b7de -R 9c1e0a7b5d3f2e48 -n 0 -o dispatch -f json\n\n\
             Environment:\n  \
             BOB_DIR          Bob vault root when --bob-dir is omitted\n  \
             BOB_CONFIG_FILE  Config file; agents.writer is the default owner\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${XDG_RUNTIME_DIR:-/tmp}/bob_sync.lock\n  \
             HOSTNAME         This host's name, compared with agents.machines\n  \
             NO_COLOR         Disable colored output\n\n\
             Exit codes:\n  \
             0  anchored, or already anchored\n  \
             1  vault I/O failure, lock busy, the note changed \
             mid-write, or a queued change is in the way\n  \
             2  usage or configuration error, not a configured machine or owner, \
             bad locator, or a missing or closed task\n  \
             3  the task's intent digest or occurrence no longer matches\n\n\
             See docs/agents.md.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(
            Arg::new("expect")
                .long("expect")
                .short('e')
                .value_name("DIGEST")
                .required(true)
                .help("The record's intent_digest; exit 3 when the task's differs"),
        )
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("occurrence")
                .long("occurrence")
                .short('n')
                .value_name("N")
                .required(true)
                .value_parser(value_parser!(usize))
                .help("The record's occurrence among identical task lines"),
        )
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
            Arg::new("revision")
                .long("revision")
                .short('R')
                .value_name("REVISION")
                .required(true)
                .help("The record's note_revision of the residence note"),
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

/// Run `bob agents anchor`.
pub(crate) fn run_anchor(args: Vec<OsString>) -> i32 {
    match parse(anchor_command(), COMMAND_ANCHOR, args) {
        Ok(matches) => execute(&matches),
        Err(code) => code,
    }
}

fn anchor_input(matches: &ArgMatches) -> AnchorInput {
    let text = |key: &str| {
        matches
            .get_one::<String>(key)
            .cloned()
            .expect("required option")
    };
    AnchorInput {
        locator: text("task"),
        expect: text("expect"),
        revision: text("revision"),
        occurrence: *matches
            .get_one::<usize>("occurrence")
            .expect("required occurrence"),
    }
}

fn execute(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let input = anchor_input(matches);
    let fail =
        |error: &AgentsError| report_error(COMMAND_ANCHOR, format, None, error);
    let (vault, _lock) = match open_for_writing(matches) {
        Ok(opened) => opened,
        Err(error) => return fail(&error),
    };
    let task_settings = note_tasks::read_settings(&vault.root);
    let mut plan = match plan_anchor(&vault, &task_settings, &input) {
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
    let queued = match carry_out(&vault, &task_settings, &plan) {
        Ok(queued) => queued,
        Err(error) => {
            return report_error(
                COMMAND_ANCHOR,
                format,
                Some(&plan.report.residence),
                &error,
            )
        }
    };
    plan.report.line =
        vault.file_line(&plan.report.residence, plan.report.line);
    if format == OutputFormat::Json {
        println!("{}", report_json(&plan.report, queued));
    } else {
        print!("{}", report_text(&plan.report, queued, &Styler::detect()));
    }
    0
}

/// Get the planned ID onto the task, and say whether it is only queued.
fn carry_out(
    vault: &AgentsVault,
    settings: &NoteTaskSettings,
    plan: &AnchorPlan,
) -> Result<bool, AgentsError> {
    let report = &plan.report;
    let (path, before, after) = &plan.residence;
    let edit = Edit {
        path: &report.residence,
        line: report.line - 1,
        before,
        after,
    };
    if before == after {
        return Ok(vault.is_queued(edit.path, edit.line));
    }
    let step = edit.anchor(settings, &vault.folder, &report.block_id)?;
    vault.carry_out(
        settings,
        &edit,
        vec![step],
        Vec::new(),
        bob_env::current_datetime(),
        |before, after| {
            install(&AnchorPlan {
                residence: (path.clone(), before, after),
                report: report.clone(),
            })
        },
    )
}

/// Write the residence note when the plan changed it and the note still
/// holds the bytes it was planned against. The debug-only fault points
/// `BOB_AGENTS_TEST_FAIL_BEFORE_TASK_WRITE` and
/// `BOB_AGENTS_TEST_FAIL_AFTER_ANCHOR_WRITE` stop on either side of the
/// write.
pub(super) fn install(plan: &AnchorPlan) -> Result<(), AgentsError> {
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
                "{} changed while anchor was planning; nothing was written, \
                 run anchor again",
                plan.report.residence
            ),
        ));
    }
    fault_point("BOB_AGENTS_TEST_FAIL_BEFORE_TASK_WRITE")?;
    atomic_write(path, after).map_err(|error| {
        AgentsError::io(
            "io_error",
            format!("write {}: {error}", path.display()),
        )
    })?;
    fault_point("BOB_AGENTS_TEST_FAIL_AFTER_ANCHOR_WRITE")
}

fn report_json(report: &AnchorReport, queued: bool) -> serde_json::Value {
    let mut value = json!({
        "ok": true,
        "schema_version": SCHEMA_VERSION,
        "changed": report.changed,
        "locator": report.locator,
        "block_id": report.block_id,
        "block_id_minted": report.block_id_minted,
        "path": report.residence,
        "line": report.line,
        "digest": report.digest,
        "intent_digest": report.intent_digest,
        "note_revision": report.note_revision,
    });
    mark_queued(&mut value, queued);
    value
}

fn report_text(report: &AnchorReport, queued: bool, styler: &Styler) -> String {
    let said = if report.changed {
        format!(
            "{} Anchored {} {}\n",
            styler.success_prefix(false),
            styler.bold(&report.locator),
            styler.dim(&format!(
                "(line {}, minted ^{})",
                report.line, report.block_id
            ))
        )
    } else {
        format!(
            "{} {} is already anchored; nothing to do\n",
            styler.success_prefix(false),
            report.locator
        )
    };
    said + &queued_text(queued, styler)
}
