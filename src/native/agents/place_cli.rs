//! `bob agents place`: the dispatch bridge's request for a machine.
//!
//! Only the default machine may pick, because two servers could pick
//! differently and both launch. That, the note queue, and capacity are looked
//! at before the vault lock is taken, so a slow gateway holds nobody up. The
//! planner ([`super::place`]) then runs under the lock against the notes with
//! everything queued in them. On a server the name is always queued for the
//! enrolled machine ([`super::queued`]) and never written directly. Like the
//! other `bob agents` writers it never runs vault-sync or commits.

use std::{ffi::OsString, fs};

use clap::{
    builder::PossibleValuesParser, Arg, ArgMatches, Command as ClapCommand,
};
use serde_json::json;

use super::{
    capacity::{collect_capacity, pick::pacing_machines},
    cli::{
        bob_dir_arg, format_arg, help_arg, open_vault, output_format, parse,
        report_error, OutputFormat,
    },
    model::SCHEMA_VERSION,
    ownership::MachineRouting,
    place::{plan_place, PlaceContext, PlaceInput, PlacePlan, PlaceReport},
    queued::{queued_text, Edit},
    store::{atomic_write, AgentsError, AgentsVault},
    waits::WaitRule,
};
use crate::native::{
    config, env as bob_env,
    note_tasks::{self, NoteTaskSettings},
    style::Styler,
    vault_sync::hostname_slug,
};

pub(crate) const COMMAND_PLACE: &str = "bob agents place";
pub(crate) const PLACE_ABOUT: &str =
    "Pick a machine for a requested task that says @auto";

/// Build the `bob agents place` command.
pub(crate) fn place_command() -> ClapCommand {
    ClapCommand::new(COMMAND_PLACE)
        .about(PLACE_ABOUT)
        .long_about(
            "Pick the machine for one requested task whose sase block says \
             @auto, and write its name in place of auto, in one guarded \
             write under the vault lock. The task must have a block ID, be \
             tagged #agent, be open and not Blocked, and wait for nothing \
             that is unfinished. Pass its intent_digest from bob agents \
             requests as --expect. An open TODO does not matter. The pick is \
             the one %sase:auto makes in bob capture, from a capacity \
             reading at most 20 seconds old, after one unit is promised for \
             every other task whose agent can start now on a machine it \
             names. With agents.capacity_pacing off, or without a usable \
             reading, the default machine gets the task, or the first one \
             that allows automatic work. A block that names a machine \
             already is reported unchanged. Only the default machine \
             (agents.writer) may pick. A machine in notes.servers queues the \
             name for the enrolled machine, and refuses while that machine \
             cannot make a place_task change. See docs/agents.md#place.",
        )
        .after_help(
            "Examples:\n  \
             bob agents place -t work.md#^gkeep-images -e 3f2a9c01b7de -o dispatch\n  \
             bob agents place -t work.md#^gkeep-images -e 3f2a9c01b7de -o dispatch -f json\n\n\
             Environment:\n  \
             BOB_AGENTS_CURL  Replace curl for gateway requests \
             (default: curl on PATH)\n  \
             BOB_DIR          Bob vault root when --bob-dir is omitted\n  \
             BOB_CONFIG_FILE  Config file; agents.writer is the default \
             machine, agents.machines lists the ones to pick from\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${XDG_RUNTIME_DIR:-/tmp}/bob_sync.lock\n  \
             HOSTNAME         This host's name, compared with agents.machines\n  \
             NO_COLOR         Disable colored output\n  \
             XDG_STATE_HOME   Capacity cache base (default ~/.local/state)\n\n\
             Exit codes:\n  \
             0  placed, or the block names a machine already\n  \
             1  vault I/O failure, lock busy, the note changed \
             mid-write, or a queued change is in the way\n  \
             2  usage or configuration error, not the default machine, every \
             machine excluded, an enrolled machine that is too old, bad \
             locator, or a task that is missing, closed, held, or not @auto\n  \
             3  the task's intent digest no longer matches\n\n\
             See docs/agents.md#place.",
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
            Arg::new("origin")
                .long("origin")
                .short('o')
                .value_name("ORIGIN")
                .required(true)
                .value_parser(PossibleValuesParser::new(["dispatch"]))
                .help("Who writes: dispatch (only on the default machine)"),
        )
        .arg(
            Arg::new("task")
                .long("task")
                .short('t')
                .value_name("LOCATOR")
                .required(true)
                .help(
                    "Task: path#^id, note:block-id, or [[note#^block-id]]",
                ),
        )
}

/// Run `bob agents place`.
pub(crate) fn run_place(args: Vec<OsString>) -> i32 {
    match parse(place_command(), COMMAND_PLACE, args) {
        Ok(matches) => execute(&matches),
        Err(code) => code,
    }
}

fn place_input(matches: &ArgMatches) -> PlaceInput {
    let text = |key: &str| {
        matches
            .get_one::<String>(key)
            .cloned()
            .expect("required option")
    };
    PlaceInput {
        locator: text("task"),
        expect: text("expect"),
    }
}

fn execute(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    match place(matches) {
        Ok((report, queued)) => {
            if format == OutputFormat::Json {
                println!("{}", report_json(&report, queued));
            } else {
                print!("{}", report_text(&report, queued, &Styler::detect()));
            }
            0
        }
        Err(error) => report_error(COMMAND_PLACE, format, None, &error),
    }
}

fn place(matches: &ArgMatches) -> Result<(PlaceReport, bool), AgentsError> {
    let settings = config::load_agents_config(&config::config_path()).map_err(
        |error| AgentsError::refused("config_invalid", error.to_string()),
    )?;
    let routing = MachineRouting::from_config(&settings, hostname_slug());
    routing.require_owner(routing.record.default.as_deref())?;
    let rule = WaitRule::load()?;
    let vault = open_vault(matches)?;
    vault.check_can_queue_place()?;
    // A refusal comes up again below, unless the task needs no pick.
    let reading = pacing_machines(&settings)
        .ok()
        .map(|machines| collect_capacity(machines, false));

    let _lock = vault.lock()?;
    let vault = vault.with_queue()?;
    // A sync may have brought another enrollment since.
    vault.check_can_queue_place()?;
    let task_settings = note_tasks::read_settings(&vault.root);
    let context = PlaceContext {
        config: &settings,
        routing: &routing,
        rule: &rule,
        reading: reading.as_ref(),
    };
    let input = place_input(matches);
    let mut plan = plan_place(&vault, &task_settings, &context, &input)?;
    let queued = carry_out(&vault, &task_settings, &plan)?;
    let report = &mut plan.report;
    report.line = vault.file_line(&report.residence, report.line);
    Ok((plan.report, queued))
}

/// Get the picked machine into the block, and say whether it is only queued.
fn carry_out(
    vault: &AgentsVault,
    settings: &NoteTaskSettings,
    plan: &PlacePlan,
) -> Result<bool, AgentsError> {
    let report = &plan.report;
    let (path, before, after) = &plan.residence;
    let edit = Edit {
        path: &report.residence,
        line: report.line - 1,
        before,
        after,
    };
    let Some(block_id) = plan.block_id.as_deref().filter(|_| report.changed)
    else {
        return Ok(vault.is_queued(edit.path, edit.line));
    };
    let step =
        edit.place(settings, &vault.folder, block_id, &report.machine)?;
    vault.carry_out(
        settings,
        &edit,
        vec![step],
        Vec::new(),
        bob_env::current_datetime(),
        |before, after| {
            let read = fs::read_to_string(path).map_err(|error| {
                AgentsError::io(
                    "io_error",
                    format!("read {}: {error}", path.display()),
                )
            })?;
            if read != before {
                return Err(AgentsError::io(
                    "stale_note",
                    format!(
                        "{} changed while place was planning; nothing was written, run place again",
                        report.residence
                    ),
                ));
            }
            atomic_write(path, &after).map_err(|error| {
                AgentsError::io(
                    "io_error",
                    format!("write {}: {error}", path.display()),
                )
            })
        },
    )
}

fn report_json(report: &PlaceReport, queued: bool) -> serde_json::Value {
    json!({
        "ok": true,
        "schema_version": SCHEMA_VERSION,
        "changed": report.changed,
        "queued": queued,
        "locator": report.locator,
        "machine": report.machine,
        "machine_pick": report.pick.as_ref().map(|pick| json!({
            "source": "auto",
            "reason": pick.reason,
            "hue": pick.machine.color,
            "summary": pick.summary,
        })),
        "path": report.residence,
        "line": report.line,
        "digest": report.digest,
        "intent_digest": report.intent_digest,
    })
}

fn report_text(report: &PlaceReport, queued: bool, styler: &Styler) -> String {
    let prefix = styler.success_prefix(false);
    let said = match &report.pick {
        Some(pick) => format!(
            "{prefix} {} runs on {} {} {}\n",
            styler.bold(&report.locator),
            styler.xterm256(pick.machine.color.xterm(), "●"),
            report.machine,
            styler.dim(&format!("· {}", pick.summary)),
        ),
        None => format!(
            "{prefix} {} already names {}; nothing to do\n",
            report.locator, report.machine
        ),
    };
    said + &queued_text(queued, styler)
}
