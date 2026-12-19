//! `bob agents list`, `bob agents show`, and `bob agents update`.
//!
//! `list` and `show` are read-only. `update` rewrites one agent note's
//! Bob-owned frontmatter and managed region under the vault lock and never
//! touches a task line. `update --origin dispatch` is the dispatch loop's
//! write: pinned to `agents.writer`, it may also write the reserved
//! dispatch states, a reason, `observed_at`, and host-attested facts. None
//! of them runs vault-sync or commits.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    io::Read,
};

use clap::{
    builder::{OsStringValueParser, PossibleValue, PossibleValuesParser},
    value_parser, Arg, ArgAction, ArgMatches, Command as ClapCommand,
};
use serde_json::{json, Map, Value};

use super::{
    model::{
        parse_gate_id, AgentOrigin, AgentOutcome, AgentSize, AgentState,
        AgentVisibility, HostOutcome, SCHEMA_VERSION,
    },
    note::{
        apply_update, parse_note, AgentNote, ChangeRequest, Evidence,
        EvidenceInput, RunFacts, UpdateError, UpdateRequest,
    },
    store::{
        atomic_write, clock_now, lock_vault, read_note,
        require_dispatch_writer, AgentsError, AgentsVault, Located,
    },
};
use crate::native::{
    env as bob_env,
    style::{pad_right, terminal_width, truncate, Styler},
};

pub(crate) const COMMAND_LIST: &str = "bob agents list";
pub(crate) const COMMAND_SHOW: &str = "bob agents show";
pub(crate) const COMMAND_UPDATE: &str = "bob agents update";

/// The longest `--reason`, in characters.
pub(crate) const REASON_MAX_CHARS: usize = 60;

/// The longest `--progress`, in characters.
pub(crate) const PROGRESS_MAX_CHARS: usize = 40;

/// The longest `--report-artifact`, in characters.
pub(crate) const REPORT_ARTIFACT_MAX_CHARS: usize = 160;

pub(super) const ENVIRONMENT_HELP: &str = "Environment:\n  \
     BOB_DIR          Bob vault root when --bob-dir is omitted\n  \
     BOB_CONFIG_FILE  Config file; agents.folder moves the notes (default agents)\n  \
     NO_COLOR         Disable colored output";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OutputFormat {
    Text,
    Json,
}

/// Build the `bob agents list` command.
pub(crate) fn list_command() -> ClapCommand {
    ClapCommand::new(COMMAND_LIST)
        .about("List agent notes with state, task, project, and run")
        .long_about(
            "List every agent note under <agents.folder>/<YYYY>/ (default \
             agents/), newest state change first: stem, state, \
             state_since, task, project, host, and run. Notes whose \
             frontmatter or managed region is damaged are reported as \
             warnings and skipped. The command is read-only. See \
             docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents list\n  \
             bob agents list -f json\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  listed (possibly empty)\n  \
             1  vault I/O failure\n  \
             2  usage or configuration error\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

/// Build the `bob agents show` command.
pub(crate) fn show_command() -> ClapCommand {
    ClapCommand::new(COMMAND_SHOW)
        .about("Show one agent note's facts, evidence, and timeline")
        .long_about(
            "Show one agent note: its v1 frontmatter facts, the evidence \
             the agent returned, and the stamped timeline. AGENT is the \
             note stem, looked up across every <agents.folder>/<YYYY>/ \
             folder; an ambiguous stem is refused. The command is \
             read-only. See docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents show -a bob-cli-k3\n  \
             bob agents show -a bob-cli-k3 -f json\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  shown\n  \
             1  vault I/O failure\n  \
             2  usage error, or a missing, ambiguous, or damaged note\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(agent_arg())
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

/// Build the `bob agents update` command.
pub(crate) fn update_command() -> ClapCommand {
    ClapCommand::new(COMMAND_UPDATE)
        .about("Record an agent run's state, return, and events")
        .long_about(
            "Record one agent run's progress in its agent note. Only the \
             Bob-owned frontmatter and the managed region change; the \
             user-owned ## Notes section and the task line are never \
             touched. Agent-authored text (summary, verify, evidence, \
             events) is rendered inert. The update is idempotent: \
             replaying it changes nothing. A --run that differs from the \
             note's run is an older generation: its event is appended to \
             the timeline and the state is never regressed; a note with a \
             request orders generations by --request instead of the run \
             key. Within one run, a terminal state never returns to \
             running. --host, --model, --project, --launched-at, and \
             --ended-at correct the run facts toward what the host saw. \
             --origin dispatch (pinned to agents.writer) also writes the \
             dispatch states claimed, queued, held, needs_you, and \
             dropped, a --reason, --observed-at, the host-attested \
             --host-outcome, --host-commits, and --host-artifacts, and \
             the sparse --size, --visibility, --next, --progress, \
             --report-artifact, and --gate-id keys. See docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents update -a bob-cli-k3 -r 202612141833 -s review -o done \\\n    \
             -S 'Pictures copy into img/' -v 'Run bob gkeep pull' -E @evidence.json\n  \
             bob agents update -a bob-cli-k3 -r 202612141833 -s failed -e 'agent exited 1'\n  \
             bob agents update -a bob-cli-k3 -r 202612141833 -e 'asked a question' -f json\n  \
             bob agents update -a sase-k3 -r 6f1c… -O dispatch -q 6f1c… -s held -R changed\n  \
             bob agents update -a sase-k3 -r 6f1c… -O dispatch -q 6f1c… -s running \\\n    \
             -w 2026-12-15T10:02:00-05:00 -H athena -M opus -l 2026-12-15T10:00:00-05:00\n\n\
             Evidence JSON (-E @FILE, FILE, or - for stdin):\n  \
             [\"<sha>\", \"<url>\"]  or  {{\"evidence\": [...]}}  or  \
             {{\"no_evidence\": \"<reason>\"}}\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n  \
             HOSTNAME         This host's name, compared with agents.writer for --origin dispatch\n\n\
             Exit codes:\n  \
             0  updated, or already up to date\n  \
             1  vault I/O failure or lock busy\n  \
             2  usage or configuration error, not the agents.writer host, \
             missing or damaged note, reserved state, or a terminal state \
             regressing to running\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(agent_arg())
        .arg(bob_dir_arg())
        .arg(
            Arg::new("ended-at")
                .long("ended-at")
                .short('d')
                .value_name("RFC3339")
                .help("When the host saw the run end; corrects ended_at"),
        )
        .arg(
            Arg::new("event")
                .long("event")
                .short('e')
                .value_name("TEXT")
                .help("Append one stamped timeline event"),
        )
        .arg(
            Arg::new("evidence-json")
                .long("evidence-json")
                .short('E')
                .value_name("FILE")
                .value_parser(OsStringValueParser::new())
                .help("Evidence JSON from @FILE, FILE, or - (stdin)"),
        )
        .arg(format_arg())
        .arg(
            dispatch_arg("gate-id")
                .short('g')
                .value_name("ID")
                .help(
                    "Pending SASE gate notification ID (1–128 safe \
                     characters); empty clears it",
                ),
        )
        .arg(help_arg())
        .arg(
            Arg::new("host")
                .long("host")
                .short('H')
                .value_name("HOST")
                .help("Host the run actually ran on; empty clears it"),
        )
        .arg(
            dispatch_arg("host-artifacts")
                .short('A')
                .value_name("N")
                .value_parser(value_parser!(u32))
                .help("Host-attested: artifacts the host saw the run produce"),
        )
        .arg(
            dispatch_arg("host-commits")
                .short('C')
                .value_name("N")
                .value_parser(value_parser!(u32))
                .help("Host-attested: commits the host saw the run make"),
        )
        .arg(
            dispatch_arg("host-outcome")
                .short('x')
                .value_name("OUTCOME")
                .value_parser(PossibleValuesParser::new(
                    HostOutcome::ALL.map(HostOutcome::as_str),
                ))
                .help("Host-attested result: completed, failed, or unknown"),
        )
        .arg(
            Arg::new("launched-at")
                .long("launched-at")
                .short('l')
                .value_name("RFC3339")
                .help("When the host launched the run; corrects launched_at"),
        )
        .arg(
            Arg::new("model")
                .long("model")
                .short('M')
                .value_name("MODEL")
                .help("Model the run actually used; empty clears it"),
        )
        .arg(
            dispatch_arg("next")
                .short('n')
                .value_name("STEM")
                .help(
                    "Stem of the generation that superseded this note; \
                     empty clears it",
                ),
        )
        .arg(
            dispatch_arg("observed-at")
                .short('w')
                .value_name("RFC3339")
                .help("When the host last saw the run alive"),
        )
        .arg(
            Arg::new("origin")
                .long("origin")
                .short('O')
                .value_name("ORIGIN")
                .value_parser(PossibleValuesParser::new([
                    AgentOrigin::Dispatch.as_str()
                ]))
                .help("Who writes: dispatch (pinned to agents.writer)"),
        )
        .arg(
            Arg::new("outcome")
                .long("outcome")
                .short('o')
                .value_name("OUTCOME")
                .value_parser(PossibleValuesParser::new(
                    AgentOutcome::ALL.map(AgentOutcome::as_str),
                ))
                .help("The agent's verdict: done, partial, or declined"),
        )
        .arg(
            dispatch_arg("progress")
                .short('P')
                .value_name("TEXT")
                .help(
                    "One-line dispatch progress (at most 40 characters); \
                     empty clears it",
                ),
        )
        .arg(
            Arg::new("project")
                .long("project")
                .short('p')
                .value_name("PROJECT")
                .help("Project the run actually ran in; empty clears it"),
        )
        .arg(
            dispatch_arg("reason")
                .short('R')
                .value_name("TEXT")
                .help(
                    "Why the run is held, failed, or declined (at most 60 \
                     characters); empty clears it",
                ),
        )
        .arg(
            dispatch_arg("report-artifact")
                .short('T')
                .value_name("REF")
                .help(
                    "Host-attested artifact (at most 160 characters); empty \
                     clears it",
                ),
        )
        .arg(
            dispatch_arg("request")
                .short('q')
                .value_name("ID")
                .help("Dispatch request this update reports for"),
        )
        .arg(
            Arg::new("run")
                .long("run")
                .short('r')
                .value_name("KEY")
                .required(true)
                .help("Run key of the reporting agent generation"),
        )
        .arg(
            dispatch_arg("size")
                .short('z')
                .value_name("SIZE")
                .value_parser(PossibleValuesParser::new(
                    AgentSize::ALL.map(AgentSize::as_str),
                ))
                .help("Effort size: xsmall, small, medium, large, or xlarge"),
        )
        .arg(
            Arg::new("state")
                .long("state")
                .short('s')
                .value_name("STATE")
                .value_parser(PossibleValuesParser::new(
                    AgentState::ALL.map(|state| {
                        PossibleValue::new(state.as_str())
                            .hide(!state.is_dispatch_writable())
                    }),
                ))
                .help(
                    "New state; claimed, queued, held, needs_you, and \
                     dropped need --origin dispatch",
                ),
        )
        .arg(
            Arg::new("summary")
                .long("summary")
                .short('S')
                .value_name("TEXT")
                .help("One-line return summary; empty clears it"),
        )
        .arg(
            Arg::new("verify")
                .long("verify")
                .short('v')
                .value_name("TEXT")
                .help("One line telling Bryan how to check the result"),
        )
        .arg(
            dispatch_arg("visibility")
                .short('V')
                .value_name("VISIBILITY")
                .value_parser(PossibleValuesParser::new(
                    AgentVisibility::ALL.map(AgentVisibility::as_str),
                ))
                .help("Who may see the note: private or public"),
        )
}

/// Run `bob agents list`.
pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    match parse(list_command(), COMMAND_LIST, args) {
        Ok(matches) => execute_list(&matches),
        Err(code) => code,
    }
}

/// Run `bob agents show`.
pub(crate) fn run_show(args: Vec<OsString>) -> i32 {
    match parse(show_command(), COMMAND_SHOW, args) {
        Ok(matches) => execute_show(&matches),
        Err(code) => code,
    }
}

/// Run `bob agents update`.
pub(crate) fn run_update(args: Vec<OsString>) -> i32 {
    match parse(update_command(), COMMAND_UPDATE, args) {
        Ok(matches) => execute_update(&matches),
        Err(code) => code,
    }
}

pub(super) fn parse(
    mut command: ClapCommand,
    name: &str,
    args: Vec<OsString>,
) -> Result<ArgMatches, i32> {
    command
        .try_get_matches_from_mut(
            std::iter::once(OsString::from(name)).chain(args),
        )
        .map_err(|error| {
            let code = error.exit_code();
            if let Err(print_error) = error.print()
                && print_error.kind() != io::ErrorKind::BrokenPipe
            {
                eprintln!(
                    "{name}: failed to print command-line error: {print_error}"
                );
            }
            code
        })
}

/// An `update` option only the dispatch loop writes: it requires
/// `--origin dispatch`.
fn dispatch_arg(id: &'static str) -> Arg {
    Arg::new(id).long(id).requires("origin")
}

pub(super) fn agent_arg() -> Arg {
    Arg::new("agent")
        .long("agent")
        .short('a')
        .value_name("STEM")
        .required(true)
        .help("Agent note stem (the agent name)")
}

pub(super) fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

pub(super) fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .value_parser(PossibleValuesParser::new([
            PossibleValue::new("text").alias("human"),
            PossibleValue::new("json"),
        ]))
        .default_value("text")
        .help("Output format: text or json")
}

pub(super) fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

pub(super) fn expect_state_arg() -> Arg {
    Arg::new("expect-state")
        .long("expect-state")
        .short('s')
        .value_name("STATE")
        .value_parser(PossibleValuesParser::new(
            AgentState::ALL.map(AgentState::as_str),
        ))
        .help(
            "Refuse unless the note is still in this state (ignored when \
             already settled)",
        )
}

pub(super) fn output_format(matches: &ArgMatches) -> OutputFormat {
    match matches.get_one::<String>("format").map(String::as_str) {
        Some("json") => OutputFormat::Json,
        _ => OutputFormat::Text,
    }
}

pub(super) fn open_vault(
    matches: &ArgMatches,
) -> Result<AgentsVault, AgentsError> {
    let root = matches
        .get_one::<OsString>("bob-dir")
        .map(|dir| bob_env::expand_tilde(std::path::Path::new(dir)))
        .unwrap_or_else(bob_env::bob_dir);
    AgentsVault::open(root)
}

pub(super) fn agent_stem(matches: &ArgMatches) -> String {
    let stem = matches
        .get_one::<String>("agent")
        .expect("required agent")
        .trim();
    stem.strip_suffix(".md").unwrap_or(stem).to_owned()
}

pub(super) fn report_error(
    command: &str,
    format: OutputFormat,
    path: Option<&str>,
    error: &AgentsError,
) -> i32 {
    report_error_with_schema(command, format, SCHEMA_VERSION, path, error)
}

/// Report an error using the JSON version owned by the calling command.
pub(super) fn report_error_with_schema(
    command: &str,
    format: OutputFormat,
    schema_version: u32,
    path: Option<&str>,
    error: &AgentsError,
) -> i32 {
    if format == OutputFormat::Json {
        let mut payload = Map::new();
        payload.insert("ok".to_owned(), json!(false));
        payload.insert("schema_version".to_owned(), json!(schema_version));
        if let Some(path) = path {
            payload.insert("path".to_owned(), json!(path));
        }
        payload.insert(
            "error".to_owned(),
            json!({"code": error.code, "message": error.message}),
        );
        println!("{}", Value::Object(payload));
    } else {
        eprintln!("{command}: {}", error.message);
    }
    error.exit_code
}

fn damaged(located: &Located, reason: &str) -> AgentsError {
    AgentsError::refused(
        "agent_note_damaged",
        format!("{} is damaged: {reason}", located.relative),
    )
}

// ---------------------------------------------------------------- list

struct ListRow {
    located: Located,
    note: AgentNote,
}

fn execute_list(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let vault = match open_vault(matches) {
        Ok(vault) => vault,
        Err(error) => return report_error(COMMAND_LIST, format, None, &error),
    };
    let notes = match vault.scan() {
        Ok(notes) => notes,
        Err(error) => return report_error(COMMAND_LIST, format, None, &error),
    };
    let mut rows = Vec::new();
    let mut warnings = Vec::new();
    for located in notes {
        let text = match fs::read_to_string(&located.absolute) {
            Ok(text) => text,
            Err(error) => {
                warnings.push(format!("{}: {error}", located.relative));
                continue;
            }
        };
        match parse_note(&text) {
            Ok(parsed) => rows.push(ListRow {
                located,
                note: parsed.note,
            }),
            Err(damage) => warnings
                .push(format!("{}: {}", located.relative, damage.reason)),
        }
    }
    rows.sort_by(|left, right| {
        right
            .note
            .facts
            .state_since
            .cmp(&left.note.facts.state_since)
            .then_with(|| left.located.relative.cmp(&right.located.relative))
    });
    if format == OutputFormat::Json {
        let agents: Vec<Value> = rows
            .iter()
            .map(|row| list_row_json(&row.located, &row.note))
            .collect();
        println!(
            "{}",
            json!({
                "ok": true,
                "schema_version": SCHEMA_VERSION,
                "folder": vault.folder,
                "count": agents.len(),
                "agents": agents,
                "warnings": warnings,
            })
        );
        return 0;
    }
    print!(
        "{}",
        list_text(&vault.folder, &rows, &warnings, &Styler::detect())
    );
    0
}

pub(super) fn list_row_json(located: &Located, note: &AgentNote) -> Value {
    let facts = &note.facts;
    json!({
        "stem": located.stem,
        "path": located.relative,
        "agent": facts.agent,
        "run": facts.run,
        "state": facts.state.as_str(),
        "state_since": facts.state_since,
        "terminal": facts.state.is_terminal(),
        "task": facts.task,
        "project": facts.project,
        "host": facts.host,
        "mode": facts.mode,
        "origin": facts.origin,
        "outcome": facts.outcome,
        "evidence": facts.evidence,
        "request": facts.request,
        "bead": facts.bead,
        "reason": facts.reason,
        "observed_at": facts.observed_at,
        "host_outcome": facts.host_outcome,
        "host_commits": facts.host_commits,
        "host_artifacts": facts.host_artifacts,
        "size": facts.size,
        "visibility": facts.visibility,
        "next": facts.next,
        "change_request": change_request_json(note),
        "progress": facts.progress,
        "report_artifact": facts.report_artifact,
        "gate_id": facts.gate_id,
    })
}

fn list_text(
    folder: &str,
    rows: &[ListRow],
    warnings: &[String],
    styler: &Styler,
) -> String {
    let mut out = String::new();
    if rows.is_empty() {
        out.push_str(&format!("No agent notes under {folder}/.\n"));
    } else {
        let state_width = rows
            .iter()
            .map(|row| state_label(row.note.facts.state).chars().count())
            .max()
            .unwrap_or(0);
        let stem_width = rows
            .iter()
            .map(|row| row.located.stem.chars().count())
            .max()
            .unwrap_or(0);
        let budget = terminal_width().saturating_sub(
            state_width + stem_width + "YYYY-MM-DD HH:MM".len() + 8,
        );
        for row in rows {
            let facts = &row.note.facts;
            let label = pad_right(state_label(facts.state), state_width);
            let since = facts
                .state_since
                .as_deref()
                .map_or_else(|| " ".repeat(16), short_instant);
            let mut detail = Vec::new();
            if let Some(project) = &facts.project {
                detail.push(project.clone());
            }
            if let Some(task) = &facts.task {
                detail.push(task.clone());
            }
            out.push_str(&format!(
                "{}  {}  {}  {}\n",
                paint_state(styler, facts.state, &label),
                styler.dim(&since),
                styler.bold(&pad_right(&row.located.stem, stem_width)),
                truncate(&detail.join(" · "), budget.max(12)),
            ));
        }
    }
    for warning in warnings {
        out.push_str(&format!("{}: {warning}\n", styler.warning_prefix()));
    }
    out
}

// ---------------------------------------------------------------- show

fn execute_show(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let stem = agent_stem(matches);
    let located = match open_vault(matches)
        .and_then(|vault| vault.locate(&stem))
    {
        Ok(located) => located,
        Err(error) => return report_error(COMMAND_SHOW, format, None, &error),
    };
    let text = match read_note(&located) {
        Ok(text) => text,
        Err(error) => {
            return report_error(
                COMMAND_SHOW,
                format,
                Some(&located.relative),
                &error,
            );
        }
    };
    let note = match parse_note(&text) {
        Ok(parsed) => parsed.note,
        Err(damage) => {
            return report_error(
                COMMAND_SHOW,
                format,
                Some(&located.relative),
                &damaged(&located, &damage.reason),
            );
        }
    };
    if format == OutputFormat::Json {
        println!(
            "{}",
            json!({
                "ok": true,
                "schema_version": SCHEMA_VERSION,
                "agent_note": note_json(&located, &note),
            })
        );
    } else {
        print!("{}", show_text(&located, &note, &Styler::detect()));
    }
    0
}

/// The full JSON view of one note, shared by `show` and `update`.
pub(super) fn note_json(located: &Located, note: &AgentNote) -> Value {
    let facts = &note.facts;
    let (items, no_evidence) = match &note.evidence {
        Evidence::Unreported => (Vec::new(), None),
        Evidence::Items(items) => (items.clone(), None),
        Evidence::Waived(reason) => (Vec::new(), Some(reason.clone())),
    };
    let timeline: Vec<Value> = note
        .timeline
        .iter()
        .map(|entry| json!({"at": entry.at(), "text": entry.text()}))
        .collect();
    json!({
        "stem": located.stem,
        "path": located.relative,
        "parent": facts.parent,
        "agent": facts.agent,
        "run": facts.run,
        "task": facts.task,
        "project": facts.project,
        "mode": facts.mode,
        "origin": facts.origin,
        "state": facts.state.as_str(),
        "state_since": facts.state_since,
        "terminal": facts.state.is_terminal(),
        "model": facts.model,
        "host": facts.host,
        "launched_at": facts.launched_at,
        "ended_at": facts.ended_at,
        "outcome": facts.outcome,
        "summary": facts.summary,
        "verify": facts.verify,
        "evidence": facts.evidence,
        "request": facts.request,
        "bead": facts.bead,
        "reason": facts.reason,
        "observed_at": facts.observed_at,
        "host_outcome": facts.host_outcome,
        "host_commits": facts.host_commits,
        "host_artifacts": facts.host_artifacts,
        "size": facts.size,
        "visibility": facts.visibility,
        "next": facts.next,
        "change_request": change_request_json(note),
        "progress": facts.progress,
        "report_artifact": facts.report_artifact,
        "gate_id": facts.gate_id,
        "evidence_reported": !matches!(note.evidence, Evidence::Unreported),
        "evidence_items": items,
        "no_evidence": no_evidence,
        "timeline": timeline,
    })
}

fn show_text(located: &Located, note: &AgentNote, styler: &Styler) -> String {
    let facts = &note.facts;
    let mut out = format!("{}\n", styler.bold(&located.relative));
    let state = match facts.state_since.as_deref() {
        Some(since) => {
            format!(
                "{} · since {}",
                state_label(facts.state),
                short_instant(since)
            )
        }
        None => state_label(facts.state).to_owned(),
    };
    let mut attested = Vec::new();
    if let Some(outcome) = &facts.host_outcome {
        attested.push(outcome.clone());
    }
    if let Some(commits) = facts.host_commits {
        attested.push(format!("{commits} commits"));
    }
    if let Some(artifacts) = facts.host_artifacts {
        attested.push(format!("{artifacts} artifacts"));
    }
    let rows: Vec<(&str, Option<String>)> = vec![
        ("agent", Some(facts.agent.clone())),
        ("state", Some(paint_state(styler, facts.state, &state))),
        ("reason", facts.reason.clone()),
        ("observed", facts.observed_at.as_deref().map(short_instant)),
        ("run", Some(facts.run.clone())),
        ("request", facts.request.clone()),
        ("bead", facts.bead.clone()),
        ("task", facts.task.clone()),
        ("parent", facts.parent.clone()),
        ("project", facts.project.clone()),
        ("mode", facts.mode.clone()),
        ("origin", facts.origin.clone()),
        ("model", facts.model.clone()),
        ("host", facts.host.clone()),
        ("launched", facts.launched_at.as_deref().map(short_instant)),
        ("ended", facts.ended_at.as_deref().map(short_instant)),
        (
            "attested",
            (!attested.is_empty()).then(|| attested.join(" · ")),
        ),
        ("outcome", facts.outcome.clone()),
        ("summary", facts.summary.clone()),
        ("verify", facts.verify.clone()),
        ("size", facts.size.clone()),
        ("visibility", facts.visibility.clone()),
        ("next", facts.next.clone()),
        ("progress", facts.progress.clone()),
        ("report_artifact", facts.report_artifact.clone()),
        ("gate_id", facts.gate_id.clone()),
        (
            "changes",
            note.change_request
                .as_ref()
                .map(|change| format!("{} · {}", change.id, change.feedback)),
        ),
    ];
    for (label, value) in rows {
        if let Some(value) = value {
            out.push_str(&format!(
                "  {} {value}\n",
                styler.dim(&pad_right(label, 9))
            ));
        }
    }
    match &note.evidence {
        Evidence::Unreported => {}
        Evidence::Items(items) => {
            out.push_str(&format!(
                "{}\n",
                styler.bold(&format!("Evidence ({})", items.len()))
            ));
            for item in items {
                out.push_str(&format!("  - {item}\n"));
            }
        }
        Evidence::Waived(reason) => {
            let reason = if reason.is_empty() {
                String::new()
            } else {
                format!(": {reason}")
            };
            out.push_str(&format!(
                "{}{reason}\n",
                styler.bold("Evidence · none")
            ));
        }
    }
    if !note.timeline.is_empty() {
        out.push_str(&format!("{}\n", styler.bold("Timeline")));
        for entry in &note.timeline {
            match entry.at() {
                Some(at) => out.push_str(&format!(
                    "  {}  {}\n",
                    styler.dim(at),
                    entry.text()
                )),
                None => out.push_str(&format!("  {}\n", entry.text())),
            }
        }
    }
    out
}

// -------------------------------------------------------------- update

fn execute_update(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let stem = agent_stem(matches);
    let request = match update_request(matches) {
        Ok(request) => request,
        Err(error) => {
            return report_error(COMMAND_UPDATE, format, None, &error)
        }
    };
    if request.dispatch
        && let Err(error) = require_dispatch_writer()
    {
        return report_error(COMMAND_UPDATE, format, None, &error);
    }
    let located =
        match open_vault(matches).and_then(|vault| vault.locate(&stem)) {
            Ok(located) => located,
            Err(error) => {
                return report_error(COMMAND_UPDATE, format, None, &error)
            }
        };
    let path = located.relative.clone();
    let _lock = match lock_vault() {
        Ok(lock) => lock,
        Err(error) => {
            return report_error(COMMAND_UPDATE, format, Some(&path), &error);
        }
    };
    let text = match read_note(&located) {
        Ok(text) => text,
        Err(error) => {
            return report_error(COMMAND_UPDATE, format, Some(&path), &error);
        }
    };
    let outcome = match apply_update(&text, &request, &clock_now()) {
        Ok(outcome) => outcome,
        Err(error) => {
            return report_error(
                COMMAND_UPDATE,
                format,
                Some(&path),
                &update_error(&located, error),
            );
        }
    };
    if outcome.changed
        && let Err(error) = atomic_write(&located.absolute, &outcome.text)
    {
        return report_error(
            COMMAND_UPDATE,
            format,
            Some(&path),
            &AgentsError::io(
                "io_error",
                format!("write {}: {error}", located.absolute.display()),
            ),
        );
    }
    if format == OutputFormat::Json {
        println!(
            "{}",
            json!({
                "ok": true,
                "schema_version": SCHEMA_VERSION,
                "path": path,
                "changed": outcome.changed,
                "stale_run": outcome.stale_run,
                "state_before": outcome.state_before.as_str(),
                "state": outcome.note.facts.state.as_str(),
                "events_added": outcome.events_added,
                "agent_note": note_json(&located, &outcome.note),
            })
        );
        return 0;
    }
    let styler = Styler::detect();
    let after = outcome.note.facts.state;
    let line = if !outcome.changed {
        format!("{path} is already up to date ({})", after.as_str())
    } else if outcome.stale_run {
        format!(
            "Recorded an older run's event in {path}; state stays {}",
            after.as_str()
        )
    } else if after != outcome.state_before {
        format!(
            "Updated {path}: {} → {}",
            outcome.state_before.as_str(),
            paint_state(&styler, after, after.as_str())
        )
    } else {
        format!("Updated {path} ({})", after.as_str())
    };
    println!("{} {line}", styler.success_prefix(false));
    0
}

fn update_request(matches: &ArgMatches) -> Result<UpdateRequest, AgentsError> {
    let run = matches
        .get_one::<String>("run")
        .expect("required run")
        .trim()
        .to_owned();
    if run.is_empty() {
        return Err(AgentsError::refused(
            "invalid_value",
            "--run must not be empty".to_owned(),
        ));
    }
    let state = matches
        .get_one::<String>("state")
        .map(|word| AgentState::parse(word).expect("clap-validated state"));
    let outcome = matches
        .get_one::<String>("outcome")
        .map(|word| AgentOutcome::parse(word).expect("clap-validated outcome"));
    let evidence = match matches.get_one::<OsString>("evidence-json") {
        Some(source) => Some(read_evidence(source)?),
        None => None,
    };
    let text = |key: &str| matches.get_one::<String>(key).cloned();
    let count = |key: &str| matches.get_one::<u32>(key).copied();
    let request = match text("request").map(|id| id.trim().to_owned()) {
        Some(id) if id.is_empty() => {
            return Err(AgentsError::refused(
                "invalid_value",
                "--request must not be empty".to_owned(),
            ));
        }
        request => request,
    };
    let reason = text("reason");
    if let Some(reason) = &reason
        && reason.trim().chars().count() > REASON_MAX_CHARS
    {
        return Err(AgentsError::refused(
            "invalid_value",
            format!(
                "--reason is {} characters; keep it to {REASON_MAX_CHARS}",
                reason.trim().chars().count()
            ),
        ));
    }
    let progress = text("progress");
    if let Some(progress) = &progress
        && progress.trim().chars().count() > PROGRESS_MAX_CHARS
    {
        return Err(AgentsError::refused(
            "invalid_value",
            format!(
                "--progress is {} characters; keep it to {PROGRESS_MAX_CHARS}",
                progress.trim().chars().count()
            ),
        ));
    }
    let report_artifact = text("report-artifact");
    if let Some(report_artifact) = &report_artifact
        && report_artifact.trim().chars().count() > REPORT_ARTIFACT_MAX_CHARS
    {
        return Err(AgentsError::refused(
            "invalid_value",
            format!(
                "--report-artifact is {} characters; keep it to \
                 {REPORT_ARTIFACT_MAX_CHARS}",
                report_artifact.trim().chars().count()
            ),
        ));
    }
    let gate_id = match text("gate-id") {
        None => None,
        Some(raw) => match parse_gate_id(&raw) {
            Ok(None) => Some(String::new()),
            Ok(Some(id)) => Some(id),
            Err(message) => {
                return Err(AgentsError::refused(
                    "invalid_value",
                    message.to_owned(),
                ));
            }
        },
    };
    Ok(UpdateRequest {
        run,
        dispatch: matches.contains_id("origin"),
        request,
        state,
        reason,
        outcome,
        summary: text("summary"),
        verify: text("verify"),
        evidence,
        event: text("event"),
        size: text("size")
            .map(|word| AgentSize::parse(&word).expect("clap-validated size")),
        visibility: text("visibility").map(|word| {
            AgentVisibility::parse(&word).expect("clap-validated visibility")
        }),
        next: text("next"),
        progress,
        report_artifact,
        gate_id,
        facts: RunFacts {
            host: text("host"),
            model: text("model"),
            project: text("project"),
            launched_at: instant_arg(matches, "launched-at")?,
            ended_at: instant_arg(matches, "ended-at")?,
            observed_at: instant_arg(matches, "observed-at")?,
            host_outcome: text("host-outcome").map(|word| {
                HostOutcome::parse(&word).expect("clap-validated outcome")
            }),
            host_commits: count("host-commits"),
            host_artifacts: count("host-artifacts"),
        },
    })
}

/// An RFC 3339 instant option, trimmed and validated.
fn instant_arg(
    matches: &ArgMatches,
    key: &str,
) -> Result<Option<String>, AgentsError> {
    let Some(raw) = matches.get_one::<String>(key) else {
        return Ok(None);
    };
    let instant = raw.trim();
    chrono::DateTime::parse_from_rfc3339(instant).map_err(|error| {
        AgentsError::refused(
            "invalid_value",
            format!(
                "--{key} {raw:?} is not an RFC 3339 instant such as \
                 2026-12-15T10:02:00-05:00 ({error})"
            ),
        )
    })?;
    Ok(Some(instant.to_owned()))
}

fn read_evidence(source: &OsStr) -> Result<EvidenceInput, AgentsError> {
    let text = if source == OsStr::new("-") {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map_err(|error| {
            AgentsError::io("io_error", format!("read stdin: {error}"))
        })?;
        text
    } else {
        let raw = source.to_string_lossy();
        let path = raw.strip_prefix('@').unwrap_or(&raw);
        fs::read_to_string(path).map_err(|error| {
            AgentsError::refused(
                "evidence_invalid",
                format!("could not read evidence JSON {path}: {error}"),
            )
        })?
    };
    parse_evidence_json(&text)
}

/// Parse `--evidence-json`: an array of strings, or an object with an
/// `evidence` (or `items`) array and/or a `no_evidence` reason.
pub(crate) fn parse_evidence_json(
    text: &str,
) -> Result<EvidenceInput, AgentsError> {
    let invalid = |detail: &str| {
        AgentsError::refused(
            "evidence_invalid",
            format!(
                "evidence JSON {detail}; expected [\"<item>\", …] or \
                 {{\"evidence\": [...]}} or {{\"no_evidence\": \"<reason>\"}}"
            ),
        )
    };
    let value: Value = serde_json::from_str(text)
        .map_err(|error| invalid(&format!("does not parse ({error})")))?;
    let strings = |value: &Value| -> Result<Vec<String>, AgentsError> {
        let Value::Array(items) = value else {
            return Err(invalid("items must be an array"));
        };
        items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("items must be strings"))
            })
            .collect()
    };
    match &value {
        Value::Array(_) => Ok(EvidenceInput {
            items: strings(&value)?,
            no_evidence: None,
        }),
        Value::Object(object) => {
            let items =
                match object.get("evidence").or_else(|| object.get("items")) {
                    None | Some(Value::Null) => Vec::new(),
                    Some(list) => strings(list)?,
                };
            let no_evidence = match object.get("no_evidence") {
                None | Some(Value::Null) => None,
                Some(Value::String(reason)) => Some(reason.clone()),
                Some(_) => return Err(invalid("no_evidence must be a string")),
            };
            Ok(EvidenceInput { items, no_evidence })
        }
        _ => Err(invalid("must be an array or an object")),
    }
}

fn update_error(located: &Located, error: UpdateError) -> AgentsError {
    match error {
        UpdateError::Damaged(damage) => damaged(located, &damage.reason),
        UpdateError::ReservedState(state) if state.is_dispatch_writable() => {
            AgentsError::refused(
                "reserved_state",
                format!(
                    "state `{}` is reserved for the dispatch loop: only \
                     --origin dispatch on the agents.writer host writes \
                     {}; every writer may write {}",
                    state.as_str(),
                    AgentState::dispatch_only_words().join(", "),
                    AgentState::writable_words().join(", ")
                ),
            )
        }
        UpdateError::ReservedState(state) => AgentsError::refused(
            "reserved_state",
            format!(
                "state `{}` is reserved for a later release; this release \
                 writes {}, and --origin dispatch also writes {}",
                state.as_str(),
                AgentState::writable_words().join(", "),
                AgentState::dispatch_only_words().join(", ")
            ),
        ),
        UpdateError::Regression { from, to } => AgentsError::refused(
            "state_regression",
            format!(
                "{} is already `{}`; within one run a terminal state never \
                 returns to `{}`",
                located.relative,
                from.as_str(),
                to.as_str()
            ),
        ),
        UpdateError::InvalidValue(message) => {
            AgentsError::refused("invalid_value", message.to_owned())
        }
    }
}

// ------------------------------------------------------------- shared

fn state_label(state: AgentState) -> &'static str {
    match state {
        AgentState::Claimed => "◌ claimed",
        AgentState::Queued => "◌ queued",
        AgentState::Held => "◌ held",
        AgentState::Running => "● running",
        AgentState::NeedsYou => "? needs you",
        AgentState::Review => "✓ review",
        AgentState::ReviewThin => "✓ review · no evidence",
        AgentState::Declined => "⊘ declined",
        AgentState::Failed => "✕ failed",
        AgentState::Unknown => "? unknown",
        AgentState::Accepted => "✓ accepted",
        AgentState::Dropped => "– dropped",
    }
}

fn paint_state(styler: &Styler, state: AgentState, text: &str) -> String {
    match state {
        AgentState::Running => styler.cyan(text),
        AgentState::Review | AgentState::Accepted => styler.green(text),
        AgentState::ReviewThin | AgentState::NeedsYou | AgentState::Unknown => {
            styler.yellow(text)
        }
        AgentState::Failed => styler.red(text),
        AgentState::Claimed
        | AgentState::Queued
        | AgentState::Held
        | AgentState::Declined
        | AgentState::Dropped => styler.dim(text),
    }
}

fn change_request_json(note: &AgentNote) -> Value {
    match &note.change_request {
        Some(ChangeRequest {
            id,
            requested_at,
            feedback,
        }) => json!({
            "id": id,
            "requested_at": requested_at,
            "feedback": feedback,
        }),
        None => match &note.facts.change_request {
            Some(id) => json!({
                "id": id,
                "requested_at": Value::Null,
                "feedback": Value::Null,
            }),
            None => Value::Null,
        },
    }
}

/// `YYYY-MM-DD HH:MM` for display, or the stored text when unparsable.
fn short_instant(instant: &str) -> String {
    match (instant.get(..10), instant.get(11..16)) {
        (Some(date), Some(time)) => format!("{date} {time}"),
        _ => instant.to_owned(),
    }
}

#[cfg(test)]
mod dispatch_sparse_field_tests {
    use super::{update_command, update_request};

    fn request(
        progress: &str,
        report_artifact: &str,
    ) -> Result<super::UpdateRequest, super::AgentsError> {
        let matches = update_command()
            .try_get_matches_from([
                "bob agents update",
                "--agent",
                "sase-k3",
                "--run",
                "run-1",
                "--origin",
                "dispatch",
                "--progress",
                progress,
                "--report-artifact",
                report_artifact,
            ])
            .expect("valid update args");
        update_request(&matches)
    }

    #[test]
    fn sparse_dispatch_fields_enforce_their_character_limits() {
        assert_eq!(
            request(&"p".repeat(40), &"r".repeat(160))
                .unwrap()
                .progress
                .unwrap()
                .len(),
            40
        );
        assert_eq!(
            request(&"p".repeat(40), &"r".repeat(160))
                .unwrap()
                .report_artifact
                .unwrap()
                .len(),
            160
        );
        assert_eq!(
            request(&"p".repeat(41), "ref").unwrap_err().code,
            "invalid_value"
        );
        assert_eq!(
            request("progress", &"r".repeat(161)).unwrap_err().code,
            "invalid_value"
        );
    }

    fn gate_id_request(
        id: &str,
    ) -> Result<super::UpdateRequest, super::AgentsError> {
        let matches = update_command()
            .try_get_matches_from([
                "bob agents update",
                "--agent",
                "sase-k3",
                "--run",
                "run-1",
                "--origin",
                "dispatch",
                "--gate-id",
                id,
            ])
            .expect("valid update args");
        update_request(&matches)
    }

    #[test]
    fn gate_id_requires_dispatch_origin() {
        let error = update_command()
            .try_get_matches_from([
                "bob agents update",
                "--agent",
                "sase-k3",
                "--run",
                "run-1",
                "--gate-id",
                "ntf-1",
            ])
            .expect_err("requires origin");
        let rendered = error.to_string();
        assert!(
            rendered.contains("--origin") || rendered.contains("origin"),
            "{rendered}"
        );
    }

    #[test]
    fn gate_id_enforces_the_opaque_id_charset_and_length() {
        use super::super::model::{GATE_ID_INVALID, GATE_ID_MAX_CHARS};

        let id = format!("ntf:{}", "a".repeat(GATE_ID_MAX_CHARS - 4));
        assert_eq!(id.chars().count(), GATE_ID_MAX_CHARS);
        assert_eq!(
            gate_id_request(&id).unwrap().gate_id.as_deref(),
            Some(id.as_str())
        );
        assert_eq!(gate_id_request("").unwrap().gate_id.as_deref(), Some(""));
        assert_eq!(gate_id_request("  ").unwrap().gate_id.as_deref(), Some(""));
        for invalid in [
            "https://example.com/gate",
            "agents/2026/sase-k3.md",
            "ntf id",
            "ntf/id",
            "ntf id\n",
            &"a".repeat(GATE_ID_MAX_CHARS + 1),
        ] {
            let error = gate_id_request(invalid).unwrap_err();
            assert_eq!(error.code, "invalid_value", "{invalid}");
            assert_eq!(error.message, GATE_ID_INVALID, "{invalid}");
        }
    }
}
