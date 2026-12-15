//! `bob agents list`, `bob agents show`, and `bob agents update`.
//!
//! `list` and `show` are read-only. `update` rewrites one agent note's
//! Bob-owned frontmatter and managed region under the vault lock and never
//! touches a task line. None of them runs vault-sync or commits.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    io::Read,
};

use clap::{
    builder::{OsStringValueParser, PossibleValue, PossibleValuesParser},
    Arg, ArgAction, ArgMatches, Command as ClapCommand,
};
use serde_json::{json, Map, Value};

use super::{
    model::{AgentOutcome, AgentState, SCHEMA_VERSION},
    note::{
        apply_update, parse_note, AgentNote, Evidence, EvidenceInput,
        UpdateError, UpdateRequest,
    },
    store::{
        atomic_write, clock_now, lock_vault, read_note, AgentsError,
        AgentsVault, Located,
    },
};
use crate::native::{
    env as bob_env,
    style::{pad_right, terminal_width, truncate, Styler},
};

pub(crate) const COMMAND_LIST: &str = "bob agents list";
pub(crate) const COMMAND_SHOW: &str = "bob agents show";
pub(crate) const COMMAND_UPDATE: &str = "bob agents update";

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
             the timeline and the state is never regressed. Within one \
             run, a terminal state never returns to running. See \
             docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents update -a bob-cli-k3 -r 202612141833 -s review -o done \\\n    \
             -S 'Pictures copy into img/' -v 'Run bob gkeep pull' -E @evidence.json\n  \
             bob agents update -a bob-cli-k3 -r 202612141833 -s failed -e 'agent exited 1'\n  \
             bob agents update -a bob-cli-k3 -r 202612141833 -e 'asked a question' -f json\n\n\
             Evidence JSON (-E @FILE, FILE, or - for stdin):\n  \
             [\"<sha>\", \"<url>\"]  or  {{\"evidence\": [...]}}  or  \
             {{\"no_evidence\": \"<reason>\"}}\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n\n\
             Exit codes:\n  \
             0  updated, or already up to date\n  \
             1  vault I/O failure or lock busy\n  \
             2  usage error, missing or damaged note, reserved state, or \
             a terminal state regressing to running\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(agent_arg())
        .arg(bob_dir_arg())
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
        .arg(help_arg())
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
            Arg::new("run")
                .long("run")
                .short('r')
                .value_name("KEY")
                .required(true)
                .help("Run key of the reporting agent generation"),
        )
        .arg(
            Arg::new("state")
                .long("state")
                .short('s')
                .value_name("STATE")
                .value_parser(PossibleValuesParser::new(
                    AgentState::ALL.map(|state| {
                        PossibleValue::new(state.as_str())
                            .hide(!state.is_writable())
                    }),
                ))
                .help("New state"),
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

fn agent_arg() -> Arg {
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

fn agent_stem(matches: &ArgMatches) -> String {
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
    if format == OutputFormat::Json {
        let mut payload = Map::new();
        payload.insert("ok".to_owned(), json!(false));
        payload.insert("schema_version".to_owned(), json!(SCHEMA_VERSION));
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

fn list_row_json(located: &Located, note: &AgentNote) -> Value {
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
    let rows: Vec<(&str, Option<String>)> = vec![
        ("agent", Some(facts.agent.clone())),
        ("state", Some(paint_state(styler, facts.state, &state))),
        ("run", Some(facts.run.clone())),
        ("task", facts.task.clone()),
        ("parent", facts.parent.clone()),
        ("project", facts.project.clone()),
        ("mode", facts.mode.clone()),
        ("origin", facts.origin.clone()),
        ("model", facts.model.clone()),
        ("host", facts.host.clone()),
        ("launched", facts.launched_at.as_deref().map(short_instant)),
        ("ended", facts.ended_at.as_deref().map(short_instant)),
        ("outcome", facts.outcome.clone()),
        ("summary", facts.summary.clone()),
        ("verify", facts.verify.clone()),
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
    Ok(UpdateRequest {
        run,
        state,
        outcome,
        summary: matches.get_one::<String>("summary").cloned(),
        verify: matches.get_one::<String>("verify").cloned(),
        evidence,
        event: matches.get_one::<String>("event").cloned(),
    })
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
        UpdateError::ReservedState(state) => AgentsError::refused(
            "reserved_state",
            format!(
                "state `{}` is reserved for a later release; this release \
                 writes {}",
                state.as_str(),
                AgentState::writable_words().join(", ")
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
    }
}

// ------------------------------------------------------------- shared

fn state_label(state: AgentState) -> &'static str {
    match state {
        AgentState::Claimed => "◌ claimed",
        AgentState::Queued => "◌ queued",
        AgentState::Held => "◌ held",
        AgentState::Running => "● running",
        AgentState::NeedsYou => "? asks you",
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

/// `YYYY-MM-DD HH:MM` for display, or the stored text when unparsable.
fn short_instant(instant: &str) -> String {
    match (instant.get(..10), instant.get(11..16)) {
        (Some(date), Some(time)) => format!("{date} {time}"),
        _ => instant.to_owned(),
    }
}
