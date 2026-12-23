//! `bob agents bind`: the one task-line writer of the agent loop.
//!
//! The planner ([`super::bind`]) runs under the vault lock against bytes
//! read under it. The agent note is created first and the residence note
//! second, each with an atomic write; when the residence note changed after
//! it was read, or its write fails, the new agent note is removed again so a
//! failed bind leaves no trace. Like the other `bob agents` writers it never
//! runs vault-sync or commits.
//!
//! On a server the task line of a claim may be queued for the enrolled
//! machine ([`super::queued`]). The agent notes are the server's own, and are
//! written together with the queue or not at all.
//!
//! Claim mode (`--state claimed --origin dispatch --request --bead`, only
//! valid together) is a dispatch-origin write: it checks the owner from the
//! task bytes read under the vault lock.

use std::{ffi::OsString, fs, path::Path};

use clap::{
    builder::PossibleValuesParser, Arg, ArgMatches, Command as ClapCommand,
};
use serde_json::json;

use super::{
    bind::{
        plan_bind, slash_path, BindInput, BindPlan, BindReport, ClaimInput,
    },
    cli::{
        bob_dir_arg, format_arg, help_arg, note_json, open_for_writing,
        output_format, parse, report_error, OutputFormat, ENVIRONMENT_HELP,
    },
    model::{
        AgentMode, AgentOrigin, AgentSize, AgentState, AgentVisibility,
        SCHEMA_VERSION,
    },
    note::parse_note,
    ownership::{require_task_owner, MachineRouting},
    queued::{mark_queued, queued_text, Edit},
    store::{
        atomic_write, fault_point, read_note, AgentsError, AgentsVault, Located,
    },
};
use crate::native::{
    env as bob_env,
    gmail::body::inert_single_line,
    note_tasks::{self, NoteTaskSettings},
    style::Styler,
    vault_rewrite::FileChange,
    vault_sync::hostname_slug,
};

pub(crate) const COMMAND_BIND: &str = "bob agents bind";

/// The claim-mode flags; each requires the others.
const CLAIM_FLAGS: [&str; 4] = ["bead", "origin", "request", "state"];

fn claim_arg(id: &'static str) -> Arg {
    CLAIM_FLAGS
        .into_iter()
        .filter(|other| *other != id)
        .fold(Arg::new(id).long(id), Arg::requires)
}

/// Build the `bob agents bind` command.
pub(crate) fn bind_command() -> ClapCommand {
    ClapCommand::new(COMMAND_BIND)
        .about("Bind an agent run to its task: one guarded task-line write")
        .long_about(
            "Bind one agent run to a Bob task in one guarded write under the \
             vault lock. bind creates the agent note \
             (<agents.folder>/<YYYY>/<stem>.md, state running), then \
             rewrites the task line once: it consumes #agent, puts \
             [[<folder>/<YYYY>/<stem>|🤖 <name>]] before the trailing \
             fields and block ID (replacing a link to a different agent \
             note), mints a block ID when the task has none, raises Ready \
             [ ] or Next [*] to In Progress [/] (Blocked [?] keeps its \
             checkbox), and stamps one Work Log entry. A retired \
             #agent_plan or #agent_research tag, even beside #agent, \
             refuses (retired_agent_tag) and writes nothing. A stale \
             --expect digest or a closed task also writes nothing. \
             Rebinding the same agent and run is a no-op. Later state \
             changes go to the agent note through bob agents update. Claim \
             mode (--state claimed --origin dispatch --request ID --bead \
             ID, only valid together) is the dispatch bridge's bind: it \
             checks the task owner, stamps dispatch_host, and writes a \
             claimed note with the request and bead, run set to the request, \
             and no worker host; the same \
             request replays byte-identically, a later manual bind of that \
             agent to the same task adopts the claimed note, and another \
             request for the same task and agent refuses unless \
             --supersedes names the prior stem, which swaps the one agent \
             link, stamps one Work Log line, and sets next: on the prior \
             note. A machine in notes.servers queues the task-line write of \
             a claim for the enrolled machine. See docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents bind -t work:gkeep-images -a bob-cli-k3 -r 202612141833 -H athena\n  \
             bob agents bind -t '[[work#^gkeep-images]]' -a bob-cli-k3 -e 3f2a9c01b7de -f json\n  \
             bob agents bind -t work.md@1a2b3c4d -a research.6t.final -m research\n  \
             bob agents bind -t work.md#^gkeep-images -a sase-k3 -e 3f2a9c01b7de -m direct \\\n    \
             -s claimed -o dispatch -q 6f1c… -B sase-k3 -p 'Bob CLI' -f json\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n  \
             HOSTNAME         Claiming machine, compared with agents.machines\n\n\
             Exit codes:\n  \
             0  bound, already bound, or claimed\n  \
             1  vault I/O failure, lock busy, the note changed \
             mid-write, or a queued change is in the way\n  \
             2  usage or configuration error, not a configured machine or owner, \
             bad locator, missing or closed task, a retired request tag, \
             invalid agent, damaged note, a run already bound to another \
             task, or a conflicting request\n  \
             3  --expect does not match the task block's digest\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(
            Arg::new("agent")
                .long("agent")
                .short('a')
                .value_name("NAME")
                .required(true)
                .help("Agent name; the note stem is its filename-safe form"),
        )
        .arg(
            claim_arg("bead")
                .short('B')
                .value_name("BEAD")
                .help("Claim mode: the bead the request was drafted as"),
        )
        .arg(bob_dir_arg())
        .arg(
            Arg::new("expect")
                .long("expect")
                .short('e')
                .value_name("DIGEST")
                .help("Refuse (exit 3) unless the task block still has this digest"),
        )
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("host")
                .long("host")
                .short('H')
                .value_name("HOST")
                .conflicts_with("state")
                .help("Host the agent runs on; defaults to this host (never set by a claim)"),
        )
        .arg(
            Arg::new("mode")
                .long("mode")
                .short('m')
                .value_name("MODE")
                .value_parser(PossibleValuesParser::new(
                    AgentMode::ALL.map(AgentMode::as_str),
                ))
                .help("Launch mode; defaults to direct when consuming #agent, else manual"),
        )
        .arg(
            Arg::new("model")
                .long("model")
                .short('M')
                .value_name("MODEL")
                .help("Model the agent runs on"),
        )
        .arg(
            claim_arg("origin")
                .short('o')
                .value_name("ORIGIN")
                .value_parser(PossibleValuesParser::new([
                    AgentOrigin::Dispatch.as_str()
                ]))
                .help("Claim mode: dispatch (checked against the task owner)"),
        )
        .arg(
            Arg::new("project")
                .long("project")
                .short('p')
                .value_name("PROJECT")
                .help("Project the agent runs in"),
        )
        .arg(
            claim_arg("request")
                .short('q')
                .value_name("ID")
                .help("Claim mode: the dispatch request ID; the run defaults to it"),
        )
        .arg(
            Arg::new("run")
                .long("run")
                .short('r')
                .value_name("KEY")
                .help("Run key of this agent generation; defaults to the name"),
        )
        .arg(
            Arg::new("size")
                .long("size")
                .short('z')
                .value_name("SIZE")
                .value_parser(PossibleValuesParser::new(
                    AgentSize::ALL.map(AgentSize::as_str),
                ))
                .help("Effort size: xsmall, small, medium, large, or xlarge"),
        )
        .arg(
            claim_arg("state")
                .short('s')
                .value_name("STATE")
                .value_parser(PossibleValuesParser::new([
                    AgentState::Claimed.as_str()
                ]))
                .help("Claim mode: claimed (the default writes running)"),
        )
        .arg(
            Arg::new("supersedes")
                .long("supersedes")
                .short('U')
                .value_name("STEM")
                .requires("origin")
                .help(
                    "Claim mode: replace this stem's agent link with the \
                     new generation and set next: on the prior note",
                ),
        )
        .arg(
            Arg::new("task")
                .long("task")
                .short('t')
                .value_name("LOCATOR")
                .required(true)
                .help(
                    "Task: note:block-id, [[note#^block-id]], or a stable key \
                     (path#^id, path@hex8)",
                ),
        )
        .arg(
            Arg::new("visibility")
                .long("visibility")
                .short('V')
                .value_name("VISIBILITY")
                .value_parser(PossibleValuesParser::new(
                    AgentVisibility::ALL.map(AgentVisibility::as_str),
                ))
                .help("Who may see the note: private or public"),
        )
}

/// Run `bob agents bind`.
pub(crate) fn run_bind(args: Vec<OsString>) -> i32 {
    match parse(bind_command(), COMMAND_BIND, args) {
        Ok(matches) => execute_bind(&matches),
        Err(code) => code,
    }
}

fn bind_input(matches: &ArgMatches) -> BindInput {
    let text = |key: &str| matches.get_one::<String>(key).cloned();
    let claim = text("request").map(|request| ClaimInput {
        request,
        bead: text("bead").expect("clap requires --bead with --request"),
    });
    let host = if claim.is_some() {
        None
    } else {
        text("host").or_else(|| Some(hostname_slug()))
    };
    BindInput {
        locator: text("task").expect("required task"),
        agent: text("agent").expect("required agent"),
        run: text("run"),
        expect: text("expect"),
        host,
        model: text("model"),
        project: text("project"),
        mode: matches
            .get_one::<String>("mode")
            .map(|word| AgentMode::parse(word).expect("clap-validated mode")),
        claim,
        supersedes: text("supersedes"),
        size: text("size")
            .map(|word| AgentSize::parse(&word).expect("clap-validated size")),
        visibility: text("visibility").map(|word| {
            AgentVisibility::parse(&word).expect("clap-validated visibility")
        }),
        pickup: None,
    }
}

fn execute_bind(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let mut input = bind_input(matches);
    let (vault, _lock) = match open_for_writing(matches) {
        Ok(opened) => opened,
        Err(error) => return report_error(COMMAND_BIND, format, None, &error),
    };
    if let Some(claim) = &input.claim {
        input.pickup = match vault.earlier_pickup(&claim.request) {
            Ok(pickup) => pickup,
            Err(error) => {
                return report_error(COMMAND_BIND, format, None, &error)
            }
        };
    }
    let settings = note_tasks::read_settings(&vault.root);
    let now = bob_env::current_datetime();
    let mut plan = match plan_bind(&vault, &settings, &input, now) {
        Ok(plan) => plan,
        Err(error) => return report_error(COMMAND_BIND, format, None, &error),
    };
    if input.claim.is_some() {
        let routing = match MachineRouting::load() {
            Ok(routing) => routing,
            Err(error) => {
                return report_error(COMMAND_BIND, format, None, &error)
            }
        };
        if let Err(error) = require_task_owner(
            &routing,
            &plan.residence.1,
            plan.report.line,
            &settings,
        ) {
            return report_error(COMMAND_BIND, format, None, &error);
        }
    }
    let queued = match carry_out(&vault, &settings, &plan, &input, now) {
        Ok(queued) => queued,
        Err(error) => {
            return report_error(
                COMMAND_BIND,
                format,
                Some(&plan.report.residence),
                &error,
            )
        }
    };
    plan.report.line =
        vault.file_line(&plan.report.residence, plan.report.line);
    if format == OutputFormat::Json {
        let agent_note = bound_note_json(&vault.root, &plan.report);
        println!("{}", report_json(&plan.report, agent_note, queued));
    } else {
        let styler = Styler::detect();
        print!(
            "{}{}",
            report_text(&plan.report, &styler),
            queued_text(queued, &styler)
        );
    }
    0
}

/// Get the agent onto its task's line and write its note, and say whether
/// the line is only queued.
fn carry_out(
    vault: &AgentsVault,
    settings: &NoteTaskSettings,
    plan: &BindPlan,
    input: &BindInput,
    now: chrono::NaiveDateTime,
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
        install(plan)?;
        return Ok(vault.is_queued(edit.path, edit.line));
    }
    let mut steps = Vec::new();
    let mut files = Vec::new();
    if let Some(claim) = &input.claim {
        vault.check_rival(&report.replaced, input.supersedes.as_deref())?;
        steps = edit.claim(
            settings,
            &vault.folder,
            plan,
            &inert_single_line(claim.request.trim()),
            &inert_single_line(claim.bead.trim()),
        )?;
        let file =
            |path: String, before: Option<&str>, after: &str| FileChange {
                path,
                before: before.map(|text| text.as_bytes().to_vec()),
                after: Some(after.as_bytes().to_vec()),
                force_add: false,
            };
        if let Some((_, text)) = &plan.note {
            files.push(file(report.note_path.clone(), None, text));
        }
        if let Some((path, before, after)) = &plan.prior {
            let path = path.strip_prefix(&vault.root).unwrap_or(path);
            files.push(file(slash_path(path), Some(before), after));
        }
    }
    vault.carry_out(settings, &edit, steps, files, now, |before, after| {
        install(&BindPlan {
            residence: (path.clone(), before, after),
            ..plan.clone()
        })
    })
}

/// Write the planned files: the new agent note, then the residence note.
///
/// The debug-only fault points `BOB_AGENTS_TEST_FAIL_AFTER_NOTE_WRITE`
/// (between the two writes) and `BOB_AGENTS_TEST_FAIL_BEFORE_TASK_WRITE`
/// stop here without removing the new note, as a crash would; a replay of
/// the same bind heals the orphan.
pub(super) fn install(plan: &BindPlan) -> Result<(), AgentsError> {
    let io = |path: &std::path::Path, error: std::io::Error| {
        AgentsError::io(
            "io_error",
            format!("write {}: {error}", path.display()),
        )
    };
    if let Some((path, text)) = &plan.note {
        if fs::symlink_metadata(path).is_ok() {
            return Err(AgentsError::io(
                "stale_note",
                format!(
                    "{} appeared while bind was planning; run bind again",
                    plan.report.note_path
                ),
            ));
        }
        atomic_write(path, text).map_err(|error| io(path, error))?;
        fault_point("BOB_AGENTS_TEST_FAIL_AFTER_NOTE_WRITE")?;
    }
    let (path, before, after) = &plan.residence;
    if after != before {
        let undo_note = || {
            if let Some((note, _)) = &plan.note {
                let _ = fs::remove_file(note);
            }
        };
        let live = fs::read_to_string(path).map_err(|error| {
            undo_note();
            AgentsError::io(
                "io_error",
                format!("read {}: {error}", path.display()),
            )
        })?;
        if live != *before {
            undo_note();
            return Err(AgentsError::io(
                "stale_note",
                format!(
                    "{} changed while bind was planning; nothing was written, \
                     run bind again",
                    plan.report.residence
                ),
            ));
        }
        fault_point("BOB_AGENTS_TEST_FAIL_BEFORE_TASK_WRITE")?;
        atomic_write(path, after).map_err(|error| {
            undo_note();
            io(path, error)
        })?;
    }
    if let Some((path, _, text)) = &plan.prior {
        atomic_write(path, text).map_err(|error| io(path, error))?;
    }
    Ok(())
}

/// The bind payload. `agent_note` is the full note view `show` and
/// `update` print, read back after the write.
fn report_json(
    report: &BindReport,
    agent_note: Option<serde_json::Value>,
    queued: bool,
) -> serde_json::Value {
    let mut value = json!({
        "ok": true,
        "schema_version": SCHEMA_VERSION,
        "changed": report.changed,
        "path": report.residence,
        "task": report.locator,
        "line": report.line,
        "block_id": report.block_id,
        "block_id_minted": report.block_id_minted,
        "task_link": report.task_link,
        "lane_before": report.lane_before,
        "lane": report.lane,
        "lane_raised": report.lane_raised,
        "digest_before": report.digest_before,
        "digest": report.digest,
        "link": report.link,
        "consumed_tags": report.consumed_tags,
        "replaced": report.replaced.first(),
        "work_log": report.work_log,
        "note_created": report.note_created,
        "adopted": report.adopted,
        "agent_note": agent_note,
    });
    mark_queued(&mut value, queued);
    value
}

/// Read the bound agent note back for the JSON payload.
fn bound_note_json(
    root: &Path,
    report: &BindReport,
) -> Option<serde_json::Value> {
    let located = Located {
        stem: report.stem.clone(),
        relative: report.note_path.clone(),
        absolute: root.join(&report.note_path),
    };
    let text = read_note(&located).ok()?;
    let parsed = parse_note(&text).ok()?;
    Some(note_json(&located, &parsed.note))
}

fn report_text(report: &BindReport, styler: &Styler) -> String {
    let task = format!("{}#^{}", report.residence, report.block_id);
    if !report.changed {
        let adopted = if report.adopted {
            ", adopting its claim"
        } else {
            ""
        };
        return format!(
            "{} {task} already links 🤖 {} ({}{adopted}); nothing to do\n",
            styler.success_prefix(false),
            report.name,
            report.note_path
        );
    }
    let (verb, joiner) = if report.claimed {
        ("Claimed", "for")
    } else {
        ("Bound", "to")
    };
    let mut out = format!(
        "{} {verb} {} {joiner} {task} → {}\n",
        styler.success_prefix(false),
        styler.bold(&format!("🤖 {}", report.name)),
        report.note_path
    );
    let mut details = Vec::new();
    if report.lane_raised {
        details.push(format!(
            "lane {} → {}",
            report.lane_before,
            styler.cyan(report.lane)
        ));
    }
    if !report.consumed_tags.is_empty() {
        details.push(format!("consumed {}", report.consumed_tags.join(" ")));
    }
    if report.block_id_minted {
        details.push(format!("minted ^{}", report.block_id));
    }
    if !report.replaced.is_empty() {
        details.push(format!("replaced {}", report.replaced.join(", ")));
    }
    if report.adopted {
        details.push("adopted the claimed agent note".to_owned());
    } else if !report.note_created {
        details.push("reused the existing agent note".to_owned());
    }
    if !details.is_empty() {
        out.push_str(&format!("  {}\n", styler.dim(&details.join(" · "))));
    }
    out
}
