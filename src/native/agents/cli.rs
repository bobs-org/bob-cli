//! `bob agents list`, `bob agents show`, and `bob agents update`.
//!
//! `list` and `show` are read-only. `update` rewrites one agent note's
//! Bob-owned frontmatter and managed region under the vault lock and never
//! touches a task line. `update --origin dispatch` is the dispatch loop's
//! write: checked against the claim note's `dispatch_host` (defaulting to
//! `agents.writer` for older notes), it may also write the reserved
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
    contributions::ContributionsInput,
    contributions_json,
    model::{
        parse_for_bead, parse_gate_id, AgentFacts, AgentOrigin, AgentOutcome,
        AgentSize, AgentState, AgentVisibility, ForBeadState, HostOutcome,
        TaskChangesReason, TaskChangesState, SCHEMA_VERSION,
    },
    note::{
        apply_update, parse_note, relink_evidence, AgentNote, ChangeRequest,
        Evidence, EvidenceInput, EvidenceLink, RelinkEntry, ResumeRefusal,
        RunFacts, TaskChanges, UpdateError, UpdateRequest,
    },
    ownership::MachineRouting,
    store::{
        atomic_write, clock_now, read_note, AgentsError, AgentsVault, Located,
    },
};
use crate::native::{
    env as bob_env,
    ob::MaintenanceLock,
    style::{pad_right, terminal_width, truncate, Styler},
};

pub(crate) const COMMAND_LIST: &str = "bob agents list";
pub(crate) const COMMAND_SHOW: &str = "bob agents show";
pub(crate) const COMMAND_UPDATE: &str = "bob agents update";
pub(crate) const COMMAND_RELINK: &str = "bob agents relink";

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
             the agent returned, what other agents of its swarm \
             contributed, and the stamped timeline. AGENT is the note \
             stem, looked up across every <agents.folder>/<YYYY>/ folder; \
             an ambiguous stem is refused. The command is read-only. See \
             docs/agents.md.",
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
             running, except when --origin dispatch passes --resume AGENT \
             to move a failed run, or one declined without an outcome, back \
             to an active state for the same request (clearing ended_at, reason, and the old result and \
             recording who resumed it). --host, --model, --project, \
             --launched-at, and --ended-at correct the run facts toward \
             what the host saw. --origin dispatch (checked against the \
             claim note owner) also writes the dispatch states claimed, \
             queued, held, needs_you, and dropped, a --reason, \
             --observed-at, the host-attested --host-outcome, \
             --host-commits, and --host-artifacts, and the sparse --size, \
             --visibility, --next, --progress, --report-artifact, and \
             --gate-id keys. The --task-changes-* options and \
             --task-block-changed record what became of the changes made \
             to the task during the run, and --for-bead and \
             --for-bead-state which other bead the run works on and what \
             became of it; they add no timeline entry. \
             --contributions-json records what the other agents of a swarm \
             did and how many agents there were; it changes neither the \
             evidence nor the timeline. --log-settled \
             confirms that nothing is left of a run filed in its task's \
             Agent Log. See docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents update -a bob-cli-k3 -r 202612141833 -s review -o done \\\n    \
             -S 'Pictures copy into img/' -v 'Run bob gkeep pull' -E @evidence.json\n  \
             bob agents update -a bob-cli-k3 -r 202612141833 -s failed -e 'agent exited 1'\n  \
             bob agents update -a bob-cli-k3 -r 202612141833 -e 'asked a question' -f json\n  \
             bob agents update -a sase-k3 -r 6f1c… -O dispatch -q 6f1c… -s held -R changed\n  \
             bob agents update -a sase-k3 -r 6f1c… -O dispatch -q 6f1c… -s running \\\n    \
             -w 2026-12-15T10:02:00-05:00 -H athena -M opus -l 2026-12-15T10:00:00-05:00\n  \
             bob agents update -a sase-k3 -r 6f1c… -O dispatch -q 6f1c… -c sent -N 2 \\\n    \
             -u 2026-12-15T10:19:00-05:00\n  \
             bob agents update -a sase-k3 -r 6f1c… -O dispatch -q 6f1c… -F sase-7qd \\\n    \
             -B working\n  \
             bob agents update -a sase-k3 -r 6f1c… -O dispatch -q 6f1c… -s dropped \\\n    \
             --log-settled\n  \
             bob agents update -a sase-k3 -r 6f1c… -O dispatch -q 6f1c… -s running \\\n    \
             --resume coder-2\n\n\
             Evidence JSON (-E @FILE, FILE, or - for stdin):\n  \
             [\"<sha>\", \"<url>\"]  or  {{\"evidence\": [...]}}  or  \
             {{\"no_evidence\": \"<reason>\"}}\n\n\
             Contributions JSON (-j @FILE, FILE, or - for stdin):\n  \
             [{{\"name\": \"cdx\", \"outcome\": \"done\", \"model\": \"gpt\", \"duration\": \"6m\",\n    \
             \"tries\": 1, \"summary\": \"…\", \"refs\": [{{\"text\": \"…\", \"link\": {{…}}}}], \"more_refs\": 0}}]\n  \
             or  {{\"agent_count\": 7, \"contributions\": [...]}}\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n  \
             HOSTNAME         This host's name, compared with the claim note owner\n\n\
             Exit codes:\n  \
             0  updated, or already up to date\n  \
             1  vault I/O failure or lock busy\n  \
             2  usage or configuration error, not a configured machine or note owner, \
             missing or damaged note, reserved state, or a terminal state \
             regressing to running\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(agent_arg())
        .arg(bob_dir_arg())
        .arg(
            Arg::new("contributions-json")
                .long("contributions-json")
                .short('j')
                .value_name("FILE")
                .value_parser(OsStringValueParser::new())
                .help(
                    "What the swarm's other agents did, as JSON from @FILE, \
                     FILE, or - (stdin); an empty list clears it",
                ),
        )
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
        .arg(
            dispatch_arg("for-bead")
                .short('F')
                .value_name("ID")
                .help(
                    "Other bead this run works on (1–128 safe characters); \
                     empty clears it and its state",
                ),
        )
        .arg(
            dispatch_arg("for-bead-state")
                .short('B')
                .value_name("STATE")
                .value_parser(clearable_words(
                    ForBeadState::ALL.map(ForBeadState::as_str),
                ))
                .help("What became of the --for-bead bead; empty clears it"),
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
            dispatch_arg("log-settled")
                .short('L')
                .action(ArgAction::SetTrue)
                .help(
                    "Confirm that nothing is left of a logged run; stamps \
                     log_settled_at once",
                ),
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
                .help("Who writes: dispatch (checked against the claim note owner)"),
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
            dispatch_arg("resume")
                .short('U')
                .value_name("AGENT")
                .help(
                    "Resume a failed run, or one declined without an outcome, \
                     to an active state for the same request; clears ended_at, \
                     reason, and result, and names the resuming agent",
                ),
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
            dispatch_arg("task-block-changed")
                .short('k')
                .value_name("BOOL")
                .value_parser(value_parser!(bool))
                .help(
                    "Whether the task's sase block changed since the run \
                     started; false clears it",
                ),
        )
        .arg(
            dispatch_arg("task-changes-at")
                .short('u')
                .value_name("RFC3339")
                .help(
                    "When the last change to the task went to the bead; \
                     empty clears it",
                ),
        )
        .arg(
            dispatch_arg("task-changes-missed")
                .short('m')
                .value_name("N")
                .value_parser(value_parser!(u32))
                .help("Changes the run returned without; 0 clears it"),
        )
        .arg(
            dispatch_arg("task-changes-read-at")
                .short('D')
                .value_name("RFC3339")
                .help(
                    "When the agent had read every change sent; empty clears \
                     it",
                ),
        )
        .arg(
            dispatch_arg("task-changes-reason")
                .short('W')
                .value_name("CODE")
                .value_parser(clearable_words(
                    TaskChangesReason::ALL.map(TaskChangesReason::as_str),
                ))
                .help(
                    "Why a change could not go to the bead, with state \
                     blocked or missed; empty clears it",
                ),
        )
        .arg(
            dispatch_arg("task-changes-sent")
                .short('N')
                .value_name("N")
                .value_parser(value_parser!(u32))
                .help(
                    "Changes to the task sent to the bead during the run; 0 \
                     clears it",
                ),
        )
        .arg(
            dispatch_arg("task-changes-state")
                .short('c')
                .value_name("STATE")
                .value_parser(clearable_words(
                    TaskChangesState::ALL.map(TaskChangesState::as_str),
                ))
                .help(
                    "How far the changes to the task got; empty clears it \
                     and the reason",
                ),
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

/// Build the links-only `bob agents relink` command.
pub(crate) fn relink_command() -> ClapCommand {
    ClapCommand::new(COMMAND_RELINK)
        .about("Rewrite only the evidence links in one agent note")
        .long_about(
            "Rewrite renderer-owned evidence suffixes without changing the \
             note's state, timeline, generation, or evidence count. Each \
             entry carries an item index and exact expected inert text; \
             stale or out-of-range entries are skipped. A replay is a \
             byte-identical no-op. Link URLs follow \
             agents.evidence_link_hosts. See docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents relink -a bob-cli-k3 -L links.json\n  \
             bob agents relink -a bob-cli-k3 -L - -f json\n\n\
             Links JSON (-L FILE or - for stdin):\n  \
             [{{\"index\":0,\"expect\":\"research:202612/report.md\",\"link\":{{\"status\":\"linked\",\"url\":\"https://github.com/...\"}}}}]\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  rewritten, or already up to date\n  \
             1  vault I/O failure or lock busy\n  \
             2  usage or configuration error, or a missing or damaged note\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(agent_arg())
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("links-json")
                .long("links-json")
                .short('L')
                .value_name("FILE|-")
                .value_parser(OsStringValueParser::new())
                .required(true)
                .help("Guarded evidence links JSON from FILE or stdin"),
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

/// Run `bob agents relink`.
pub(crate) fn run_relink(args: Vec<OsString>) -> i32 {
    match parse(relink_command(), COMMAND_RELINK, args) {
        Ok(matches) => execute_relink(&matches),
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

/// These words, or an empty one that clears the fact.
fn clearable_words<const N: usize>(
    words: [&'static str; N],
) -> PossibleValuesParser {
    PossibleValuesParser::new(
        words
            .into_iter()
            .map(PossibleValue::new)
            .chain([PossibleValue::new("").hide(true)]),
    )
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

/// The vault without a write that was cut short, for a reader of agent notes.
fn open_settled(matches: &ArgMatches) -> Result<AgentsVault, AgentsError> {
    let vault = open_vault(matches)?;
    vault.settle()?;
    Ok(vault)
}

/// The same with everything queued already in its notes, for a reader of
/// tasks.
pub(super) fn open_for_reading(
    matches: &ArgMatches,
) -> Result<AgentsVault, AgentsError> {
    open_settled(matches)?.with_queue()
}

/// The same for a writer, who keeps the lock until the write is done.
pub(super) fn open_for_writing(
    matches: &ArgMatches,
) -> Result<(AgentsVault, MaintenanceLock), AgentsError> {
    let vault = open_vault(matches)?;
    let lock = vault.lock()?;
    Ok((vault.with_queue()?, lock))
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
    let vault = match open_settled(matches) {
        Ok(vault) => vault,
        Err(error) => return report_error(COMMAND_LIST, format, None, &error),
    };
    let notes = match vault.scan() {
        Ok(notes) => notes,
        Err(error) => return report_error(COMMAND_LIST, format, None, &error),
    };
    let mut rows = Vec::new();
    let mut warnings = Vec::new();
    if let Some(error) = vault.routing.config_error() {
        warnings.push(error.to_owned());
    }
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
            .map(|row| list_row_json(&row.located, &row.note, &vault.routing))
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
        list_text(
            &vault.folder,
            &rows,
            &vault.routing,
            &warnings,
            &Styler::detect()
        )
    );
    0
}

pub(super) fn list_row_json(
    located: &Located,
    note: &AgentNote,
    routing: &MachineRouting,
) -> Value {
    let facts = &note.facts;
    let view = json!({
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
        "for_bead": facts.for_bead,
        "for_bead_state": facts.for_bead_state,
        "agent_count": facts.agent_count,
    });
    with_owner(
        with_log(with_task_changes(view, facts), facts),
        facts,
        routing,
    )
}

fn list_text(
    folder: &str,
    rows: &[ListRow],
    routing: &MachineRouting,
    warnings: &[String],
    styler: &Styler,
) -> String {
    let mut out = String::new();
    if rows.is_empty() {
        out.push_str(&format!("No agent notes under {folder}/.\n"));
    } else {
        let show_owner = routing.has_multiple_machines();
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
            if show_owner && let Some(owner) = dispatch_owner(facts, routing) {
                detail.push(format!("@{owner}"));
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
    let vault = match open_settled(matches) {
        Ok(vault) => vault,
        Err(error) => return report_error(COMMAND_SHOW, format, None, &error),
    };
    let located = match vault.locate(&stem) {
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
                "agent_note": note_json(&located, &note, &vault.routing),
            })
        );
    } else {
        print!(
            "{}",
            show_text(&located, &note, &vault.routing, &Styler::detect())
        );
    }
    0
}

/// The full JSON view of one note, shared by `show`, `update`, `bind`,
/// `accept`, `drop`, and `redo`.
pub(super) fn note_json(
    located: &Located,
    note: &AgentNote,
    routing: &MachineRouting,
) -> Value {
    let facts = &note.facts;
    let (items, no_evidence) = match &note.evidence {
        Evidence::Unreported => (Vec::new(), None),
        Evidence::Items(items) => {
            (items.iter().map(|item| item.text.clone()).collect(), None)
        }
        Evidence::Waived(reason) => (Vec::new(), Some(reason.clone())),
    };
    let evidence_links: Vec<Value> = match &note.evidence {
        Evidence::Items(items) => items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                item.link.as_ref().map(|link| {
                    json!({
                        "index": index,
                        "status": link.status,
                        "url": link.url,
                        "label": link.label,
                        "project": link.project,
                    })
                })
            })
            .collect(),
        Evidence::Unreported | Evidence::Waived(_) => Vec::new(),
    };
    let timeline: Vec<Value> = note
        .timeline
        .iter()
        .map(|entry| json!({"at": entry.at(), "text": entry.text()}))
        .collect();
    let view = json!({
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
        "for_bead": facts.for_bead,
        "for_bead_state": facts.for_bead_state,
        "evidence_reported": !matches!(note.evidence, Evidence::Unreported),
        "evidence_items": items,
        "evidence_links": evidence_links,
        "no_evidence": no_evidence,
        "timeline": timeline,
    });
    let mut view = with_owner(
        with_log(with_task_changes(view, facts), facts),
        facts,
        routing,
    );
    view["saved_recipe"] = json!(note.saved_recipe().map(|recipe| json!({
        "text": recipe.text,
        "revision": recipe.revision(),
        "machine": recipe.machine,
    })));
    view["agent_count"] = json!(facts.agent_count);
    view["contributions"] =
        contributions_json::view(note.contributions.as_ref());
    view
}

/// Add `owner` and `owned` from machine routing to a view of a note.
fn with_owner(
    mut view: Value,
    facts: &AgentFacts,
    routing: &MachineRouting,
) -> Value {
    view["owner"] = json!(routing.note_owner(facts.dispatch_host.as_deref()));
    view["owned"] = json!(routing.note_owned(facts.dispatch_host.as_deref()));
    view
}

/// Add the revision of the saved `sase` block and what the Agent Log needs to
/// a view of a note.
fn with_log(mut view: Value, facts: &AgentFacts) -> Value {
    view["recipe"] = json!(facts.recipe);
    view["logged_at"] = json!(facts.logged_at);
    view["logged_state"] = json!(facts.logged_state);
    view["log_settled_at"] = json!(facts.log_settled_at);
    view
}

/// Add what became of changes to the task to a view of its agent's note.
fn with_task_changes(mut view: Value, facts: &AgentFacts) -> Value {
    view["task_changes_sent"] = json!(facts.task_changes_sent);
    view["task_changes_at"] = json!(facts.task_changes_at);
    view["task_changes_read_at"] = json!(facts.task_changes_read_at);
    view["task_changes_state"] = json!(facts.task_changes_state);
    view["task_changes_missed"] = json!(facts.task_changes_missed);
    view["task_changes_reason"] = json!(facts.task_changes_reason);
    view["task_block_changed"] = json!(facts.task_block_changed);
    view
}

/// `read · 2 sent · last 2026-12-15 10:19 · read 2026-12-15 10:21`.
fn task_changes_text(facts: &AgentFacts) -> Option<String> {
    let at = |label: &str, at: &Option<String>| {
        at.as_deref()
            .map(|at| format!("{label} {}", short_instant(at)))
    };
    let parts = [
        facts.task_changes_state.as_ref().map(|state| {
            match &facts.task_changes_reason {
                Some(reason) => format!("{state} ({reason})"),
                None => state.clone(),
            }
        }),
        facts.task_changes_sent.map(|sent| format!("{sent} sent")),
        facts
            .task_changes_missed
            .map(|missed| format!("{missed} missed")),
        at("last", &facts.task_changes_at),
        at("read", &facts.task_changes_read_at),
        (facts.task_block_changed == Some(true))
            .then(|| "sase block changed".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// `sase-7qd · closed`.
fn for_bead_text(facts: &AgentFacts) -> Option<String> {
    let bead = facts.for_bead.as_ref()?;
    Some(match &facts.for_bead_state {
        Some(state) => format!("{bead} · {state}"),
        None => bead.clone(),
    })
}

/// `2026-12-15 10:19 · was review · settled 2026-12-15 10:21`.
fn logged_text(facts: &AgentFacts) -> Option<String> {
    let mut parts = vec![short_instant(facts.logged_at.as_deref()?)];
    if let Some(state) = &facts.logged_state {
        parts.push(format!("was {state}"));
    }
    parts.push(match &facts.log_settled_at {
        Some(at) => format!("settled {}", short_instant(at)),
        None => "not settled".to_owned(),
    });
    Some(parts.join(" · "))
}

/// The owning machine to display in text views: only for dispatch notes,
/// since a manual bind's `owner` is only the default machine.
fn dispatch_owner(
    facts: &AgentFacts,
    routing: &MachineRouting,
) -> Option<String> {
    if facts.origin.as_deref() == Some(AgentOrigin::Dispatch.as_str()) {
        routing.note_owner(facts.dispatch_host.as_deref())
    } else {
        None
    }
}

fn show_text(
    located: &Located,
    note: &AgentNote,
    routing: &MachineRouting,
    styler: &Styler,
) -> String {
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
        ("for_bead", for_bead_text(facts)),
        ("task", facts.task.clone()),
        ("parent", facts.parent.clone()),
        ("project", facts.project.clone()),
        ("mode", facts.mode.clone()),
        ("origin", facts.origin.clone()),
        ("model", facts.model.clone()),
        ("host", facts.host.clone()),
        ("owner", dispatch_owner(facts, routing)),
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
        ("agents", facts.agent_count.map(|count| count.to_string())),
        ("report_artifact", facts.report_artifact.clone()),
        ("gate_id", facts.gate_id.clone()),
        ("task_changes", task_changes_text(facts)),
        ("logged", logged_text(facts)),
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
    if let Some(recipe) = note.saved_recipe() {
        let machine = recipe
            .machine
            .as_ref()
            .map_or_else(String::new, |name| format!(" @{name}"));
        out.push_str(&format!("{}{machine}\n", styler.bold("SASE block")));
        for line in recipe.text.lines() {
            out.push_str(&format!("  {line}\n"));
        }
    } else if facts.recipe.is_some() && !note.had_no_recipe() {
        out.push_str(&format!(
            "{} no longer the one that was saved\n",
            styler.bold("SASE block")
        ));
    }
    match &note.evidence {
        Evidence::Unreported => {}
        Evidence::Items(items) => {
            out.push_str(&format!(
                "{}\n",
                styler.bold(&format!("Evidence ({})", items.len()))
            ));
            for item in items {
                let suffix = item
                    .link
                    .as_ref()
                    .map_or_else(String::new, EvidenceLink::suffix);
                out.push_str(&format!("  - {}{suffix}\n", item.text));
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
    if let Some(contributions) = &note.contributions {
        // The callout as it stands in the note, without its head.
        let lines = contributions.lines("");
        out.push_str(&format!(
            "{}\n",
            styler.bold(&format!(
                "Contributions ({})",
                contributions.entries().len()
            ))
        ));
        for line in &lines[1..] {
            let body = line.text.trim_start_matches('>').trim();
            if !body.is_empty() {
                let indent = if body.starts_with("- ") { "    " } else { "  " };
                out.push_str(&format!("{indent}{body}\n"));
            }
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
    let vault = match open_vault(matches) {
        Ok(vault) => vault,
        Err(error) => {
            return report_error(COMMAND_UPDATE, format, None, &error);
        }
    };
    let request =
        match update_request_with_hosts(matches, &vault.evidence_link_hosts) {
            Ok(request) => request,
            Err(error) => {
                return report_error(COMMAND_UPDATE, format, None, &error)
            }
        };
    let located = match vault.locate(&stem) {
        Ok(located) => located,
        Err(error) => {
            return report_error(COMMAND_UPDATE, format, None, &error)
        }
    };
    let path = located.relative.clone();
    let _lock = match vault.lock() {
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
    if request.dispatch {
        let parsed = match parse_note(&text) {
            Ok(parsed) => parsed,
            Err(damage) => {
                return report_error(
                    COMMAND_UPDATE,
                    format,
                    Some(&path),
                    &damaged(&located, &damage.reason),
                )
            }
        };
        if let Err(error) = vault
            .routing
            .require_note_owner(parsed.note.facts.dispatch_host.as_deref())
        {
            return report_error(COMMAND_UPDATE, format, Some(&path), &error);
        }
    }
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
                "warnings": link_warnings(&request),
                "agent_note": note_json(&located, &outcome.note, &vault.routing),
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

fn execute_relink(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let stem = agent_stem(matches);
    let vault = match open_vault(matches) {
        Ok(vault) => vault,
        Err(error) => {
            return report_error(COMMAND_RELINK, format, None, &error);
        }
    };
    let source = matches
        .get_one::<OsString>("links-json")
        .expect("required links-json");
    let (entries, warnings) =
        match read_relink_entries(source, &vault.evidence_link_hosts) {
            Ok(entries) => entries,
            Err(error) => {
                return report_error(COMMAND_RELINK, format, None, &error)
            }
        };
    let located = match vault.locate(&stem) {
        Ok(located) => located,
        Err(error) => {
            return report_error(COMMAND_RELINK, format, None, &error)
        }
    };
    let path = located.relative.clone();
    let _lock = match vault.lock() {
        Ok(lock) => lock,
        Err(error) => {
            return report_error(COMMAND_RELINK, format, Some(&path), &error);
        }
    };
    let text = match read_note(&located) {
        Ok(text) => text,
        Err(error) => {
            return report_error(COMMAND_RELINK, format, Some(&path), &error);
        }
    };
    let outcome = match relink_evidence(&text, &entries) {
        Ok(outcome) => outcome,
        Err(damage) => {
            return report_error(
                COMMAND_RELINK,
                format,
                Some(&path),
                &damaged(&located, &damage.reason),
            );
        }
    };
    if outcome.changed
        && let Err(error) = atomic_write(&located.absolute, &outcome.text)
    {
        return report_error(
            COMMAND_RELINK,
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
                "skipped": outcome.skipped,
                "warnings": warnings,
            })
        );
    } else {
        let styler = Styler::detect();
        let action = if outcome.changed {
            "Updated"
        } else {
            "Already up to date"
        };
        println!(
            "{} {action} {path} ({} skipped)",
            styler.success_prefix(false),
            outcome.skipped.len()
        );
    }
    0
}

fn read_relink_entries(
    source: &OsStr,
    evidence_link_hosts: &[String],
) -> Result<(Vec<RelinkEntry>, Vec<String>), AgentsError> {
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
                format!("could not read links JSON {path}: {error}"),
            )
        })?
    };
    let invalid = |detail: &str| {
        AgentsError::refused(
            "evidence_invalid",
            format!(
                "links JSON {detail}; expected [{{\"index\":0,\"expect\":\"text\",\"link\":null}}]"
            ),
        )
    };
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| invalid(&format!("does not parse ({error})")))?;
    let Value::Array(items) = value else {
        return Err(invalid("must be an array"));
    };
    let mut entries = Vec::with_capacity(items.len());
    let mut warnings = Vec::new();
    for (position, item) in items.iter().enumerate() {
        let Value::Object(object) = item else {
            return Err(invalid("entries must be objects"));
        };
        let Some(index) = object.get("index").and_then(Value::as_u64) else {
            return Err(invalid("each index must be a nonnegative integer"));
        };
        let index = usize::try_from(index)
            .map_err(|_| invalid("index is too large"))?;
        let Some(Value::String(expect)) = object.get("expect") else {
            return Err(invalid("each expect must be a string"));
        };
        let Some(link_value) = object.get("link") else {
            return Err(invalid(
                "each entry must contain link, including null",
            ));
        };
        let link = match link_value {
            Value::Null => None,
            value => match validate_evidence_link(value, evidence_link_hosts) {
                Ok(link) => link,
                Err(reason) => {
                    warnings.push(format!(
                        "entry {position} (item {index}): link omitted ({reason})"
                    ));
                    None
                }
            },
        };
        entries.push(RelinkEntry {
            index,
            expect: expect.clone(),
            link,
        });
    }
    Ok((entries, warnings))
}

/// The links of an update that were left out, and why.
fn link_warnings(request: &UpdateRequest) -> Vec<String> {
    let evidence = request.evidence.iter().flat_map(|input| &input.warnings);
    let contributions = request
        .contributions
        .iter()
        .flat_map(|input| &input.warnings);
    evidence.chain(contributions).cloned().collect()
}

#[cfg(test)]
fn update_request(matches: &ArgMatches) -> Result<UpdateRequest, AgentsError> {
    update_request_with_hosts(matches, &["github.com".to_owned()])
}

fn update_request_with_hosts(
    matches: &ArgMatches,
    evidence_link_hosts: &[String],
) -> Result<UpdateRequest, AgentsError> {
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
        Some(source) => Some(read_evidence(source, evidence_link_hosts)?),
        None => None,
    };
    let contributions = match matches.get_one::<OsString>("contributions-json")
    {
        Some(source) => Some(read_contributions(source, evidence_link_hosts)?),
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
    let resume = match text("resume").map(|who| who.trim().to_owned()) {
        Some(who) if who.is_empty() => {
            return Err(AgentsError::refused(
                "invalid_value",
                "--resume must not be empty".to_owned(),
            ));
        }
        resume => resume,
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
    // An empty ID clears the fact.
    let id = |key: &str, parse: IdParser| {
        text(key)
            .map(|raw| parse(&raw).map(Option::unwrap_or_default))
            .transpose()
            .map_err(|message| {
                AgentsError::refused("invalid_value", message.to_owned())
            })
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
        contributions,
        event: text("event"),
        size: text("size")
            .map(|word| AgentSize::parse(&word).expect("clap-validated size")),
        visibility: text("visibility").map(|word| {
            AgentVisibility::parse(&word).expect("clap-validated visibility")
        }),
        next: text("next"),
        progress,
        report_artifact,
        gate_id: id("gate-id", parse_gate_id)?,
        for_bead: id("for-bead", parse_for_bead)?,
        for_bead_state: text("for-bead-state")
            .map(|word| ForBeadState::parse(&word)),
        log_settled: matches.get_flag("log-settled"),
        resume,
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
        task_changes: TaskChanges {
            sent: count("task-changes-sent"),
            at: clearable_instant_arg(matches, "task-changes-at")?,
            read_at: clearable_instant_arg(matches, "task-changes-read-at")?,
            // An empty word is no state and no reason, which clears it.
            state: text("task-changes-state")
                .map(|word| TaskChangesState::parse(&word)),
            missed: count("task-changes-missed"),
            reason: text("task-changes-reason")
                .map(|word| TaskChangesReason::parse(&word)),
            block_changed: matches
                .get_one::<bool>("task-block-changed")
                .copied(),
        },
    })
}

/// Reads an opaque ID; `None` for an empty one.
type IdParser = fn(&str) -> Result<Option<String>, &'static str>;

/// [`instant_arg`] for a fact that an empty value clears.
fn clearable_instant_arg(
    matches: &ArgMatches,
    key: &str,
) -> Result<Option<String>, AgentsError> {
    match matches.get_one::<String>(key) {
        Some(raw) if raw.trim().is_empty() => Ok(Some(String::new())),
        _ => instant_arg(matches, key),
    }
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

fn read_evidence(
    source: &OsStr,
    evidence_link_hosts: &[String],
) -> Result<EvidenceInput, AgentsError> {
    let text = read_json_source(source, |path, error| {
        AgentsError::refused(
            "evidence_invalid",
            format!("could not read evidence JSON {path}: {error}"),
        )
    })?;
    parse_evidence_json_with_hosts(&text, evidence_link_hosts)
}

fn read_contributions(
    source: &OsStr,
    evidence_link_hosts: &[String],
) -> Result<ContributionsInput, AgentsError> {
    let text = read_json_source(source, |path, error| {
        AgentsError::refused(
            "contributions_invalid",
            format!("could not read contributions JSON {path}: {error}"),
        )
    })?;
    contributions_json::parse(&text, evidence_link_hosts)
}

/// The text of `@FILE`, `FILE`, or `-` (stdin).
fn read_json_source(
    source: &OsStr,
    unreadable: impl Fn(&str, io::Error) -> AgentsError,
) -> Result<String, AgentsError> {
    if source == OsStr::new("-") {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map_err(|error| {
            AgentsError::io("io_error", format!("read stdin: {error}"))
        })?;
        return Ok(text);
    }
    let raw = source.to_string_lossy();
    let path = raw.strip_prefix('@').unwrap_or(&raw);
    fs::read_to_string(path).map_err(|error| unreadable(path, error))
}

/// Parse `--evidence-json`: an array of strings, or an object with an
/// `evidence` (or `items`) array and/or a `no_evidence` reason.
#[cfg(test)]
pub(crate) fn parse_evidence_json(
    text: &str,
) -> Result<EvidenceInput, AgentsError> {
    parse_evidence_json_with_hosts(text, &["github.com".to_owned()])
}

pub(crate) fn parse_evidence_json_with_hosts(
    text: &str,
    evidence_link_hosts: &[String],
) -> Result<EvidenceInput, AgentsError> {
    let invalid = |detail: &str| {
        AgentsError::refused(
            "evidence_invalid",
            format!(
                "evidence JSON {detail}; expected [\"<item>\", …] or \
                 {{\"evidence\": [\"<item>\"|{{\"text\":\"…\",\"link\":{{…}}}}, …]}} \
                 or {{\"no_evidence\": \"<reason>\"}}"
            ),
        )
    };
    let value: Value = serde_json::from_str(text)
        .map_err(|error| invalid(&format!("does not parse ({error})")))?;
    let items_from = |value: &Value| -> Result<EvidenceInput, AgentsError> {
        let Value::Array(items) = value else {
            return Err(invalid("items must be an array"));
        };
        parse_evidence_items(items, evidence_link_hosts, "evidence item")
            .map_err(invalid)
    };
    match &value {
        Value::Array(_) => items_from(&value),
        Value::Object(object) => {
            let mut parsed =
                match object.get("evidence").or_else(|| object.get("items")) {
                    None | Some(Value::Null) => EvidenceInput::default(),
                    Some(list) => items_from(list)?,
                };
            let no_evidence = match object.get("no_evidence") {
                None | Some(Value::Null) => None,
                Some(Value::String(reason)) => Some(reason.clone()),
                Some(_) => return Err(invalid("no_evidence must be a string")),
            };
            parsed.no_evidence = no_evidence;
            Ok(parsed)
        }
        _ => Err(invalid("must be an array or an object")),
    }
}

/// Read evidence items: strings, or objects with a text and perhaps a link.
/// A link that is not allowed is left out with a warning that names the item
/// by `label` and index.
pub(super) fn parse_evidence_items(
    items: &[Value],
    link_hosts: &[String],
    label: &str,
) -> Result<EvidenceInput, &'static str> {
    let mut parsed = EvidenceInput::default();
    for (index, item) in items.iter().enumerate() {
        let (text, link) = match item {
            Value::String(text) => (text, None),
            Value::Object(object) => {
                let Some(Value::String(text)) = object.get("text") else {
                    return Err("object items must have string text");
                };
                (text, object.get("link").filter(|link| !link.is_null()))
            }
            _ => {
                return Err("items must be strings or objects with string text")
            }
        };
        let link = link.and_then(|link| {
            validate_evidence_link(link, link_hosts).unwrap_or_else(|reason| {
                parsed
                    .warnings
                    .push(format!("{label} {index}: link omitted ({reason})"));
                None
            })
        });
        parsed.items.push(text.clone());
        parsed.links.push(link);
    }
    Ok(parsed)
}

fn validate_evidence_link(
    value: &Value,
    allowed_hosts: &[String],
) -> Result<Option<EvidenceLink>, &'static str> {
    let Value::Object(object) = value else {
        return Err("link must be an object");
    };
    let status = object
        .get("status")
        .and_then(Value::as_str)
        .ok_or("status must be a string")?;
    let project = match object.get("project") {
        None | Some(Value::Null) => None,
        Some(Value::String(project)) if valid_project_label(project) => {
            Some(project.clone())
        }
        Some(_) => return Err("project must be a safe project label"),
    };
    let target = object.get("target").and_then(Value::as_str);
    let raw_url = match object.get("url") {
        None | Some(Value::Null) => None,
        Some(Value::String(url)) => Some(url.as_str()),
        Some(_) => return Err("url must be a string or null"),
    };
    let (label, url) =
        match status {
            "linked" => (
                "open ↗".to_owned(),
                Some(validate_evidence_url(
                    raw_url.ok_or("linked status needs a url")?,
                    allowed_hosts,
                )?),
            ),
            "linked_other" => {
                let project = project
                    .as_ref()
                    .ok_or("linked_other needs a project label")?;
                (
                    format!("open in {project} ↗"),
                    Some(validate_evidence_url(
                        raw_url.ok_or("linked_other status needs a url")?,
                        allowed_hosts,
                    )?),
                )
            }
            "unverified" => {
                let label =
                    match target {
                        Some("document") => "current ↗",
                        Some("commit") => "unverified ↗",
                        _ => return Err(
                            "unverified status needs document or commit target",
                        ),
                    };
                (
                    label.to_owned(),
                    Some(validate_evidence_url(
                        raw_url.ok_or("unverified status needs a url")?,
                        allowed_hosts,
                    )?),
                )
            }
            "missing" if raw_url.is_none() => ("not found".to_owned(), None),
            "missing" => return Err("missing status must not have a url"),
            _ => return Err(
                "status must be linked, linked_other, unverified, or missing",
            ),
        };
    let project = if status == "linked_other" {
        project
    } else {
        None
    };
    Ok(Some(EvidenceLink {
        status: status.to_owned(),
        url,
        label,
        project,
    }))
}

fn validate_evidence_url(
    raw: &str,
    allowed_hosts: &[String],
) -> Result<String, &'static str> {
    if raw.len() > 2048
        || raw.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(
                    character,
                    '\u{061c}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
    {
        return Err("url has unsafe characters or exceeds 2048 bytes");
    }
    crate::native::agent_producer::validate_url(raw)
        .map_err(|_| "url is invalid")?;
    let parsed = url::Url::parse(raw).map_err(|_| "url is invalid")?;
    if parsed.scheme() != "https" {
        return Err("url must use https");
    }
    let authority = raw
        .strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .ok_or("url is invalid")?;
    if authority.contains(':') || parsed.port().is_some() {
        return Err("url must not specify a port");
    }
    let host = parsed.host_str().ok_or("url must have a host")?;
    if !allowed_hosts
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(host))
    {
        return Err("url host is not allowed");
    }
    Ok(raw.replace('(', "%28").replace(')', "%29"))
}

fn valid_project_label(project: &str) -> bool {
    (1..=64).contains(&project.len())
        && project.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
        })
}

fn update_error(located: &Located, error: UpdateError) -> AgentsError {
    match error {
        UpdateError::Damaged(damage) => damaged(located, &damage.reason),
        UpdateError::ReservedState(state) if state.is_dispatch_writable() => {
            AgentsError::refused(
                "reserved_state",
                format!(
                    "state `{}` is reserved for the dispatch loop: only \
                     --origin dispatch on the claim note's owner writes \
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
        UpdateError::ResumeRefused(refusal) => {
            resume_refusal_error(located, refusal)
        }
    }
}

fn resume_refusal_error(
    located: &Located,
    refusal: ResumeRefusal,
) -> AgentsError {
    let path = &located.relative;
    match refusal {
        ResumeRefusal::TerminalTarget(state) => AgentsError::refused(
            "invalid_value",
            format!(
                "--resume only moves a failed run, or one declined without \
                 an outcome, to an active state, not `{}`",
                state.as_str()
            ),
        ),
        ResumeRefusal::NoRequest => AgentsError::refused(
            "invalid_value",
            format!("{path} has no dispatch request and cannot be resumed"),
        ),
        ResumeRefusal::OtherRequest { stored, given } => AgentsError::refused(
            "request_conflict",
            format!(
                "{path} belongs to request `{stored}`, not `{given}`; \
                 --resume only applies to the same request"
            ),
        ),
        ResumeRefusal::Logged { logged_at } => AgentsError::refused(
            "run_logged",
            format!(
                "{path} was filed in its task's Agent Log at {logged_at} and \
                 cannot be resumed"
            ),
        ),
        ResumeRefusal::Replaced { next } => AgentsError::refused(
            "state_conflict",
            format!(
                "{path} was already replaced by `{next}` and cannot be resumed"
            ),
        ),
        ResumeRefusal::RedoPending { id } => AgentsError::refused(
            "redo_pending",
            format!(
                "{path} has pending change request `{id}` and cannot be \
                 resumed"
            ),
        ),
        ResumeRefusal::Dropped => AgentsError::refused(
            "state_conflict",
            format!(
                "{path} is `dropped` and cannot be resumed; only `failed`, \
                 or `declined` without an outcome, may be resumed"
            ),
        ),
        ResumeRefusal::DeclinedWithOutcome => AgentsError::refused(
            "state_conflict",
            format!(
                "{path} is `declined` with an outcome, so its agent declined \
                 the task and it cannot be resumed; --resume only applies to \
                 a run declined without an outcome"
            ),
        ),
        ResumeRefusal::WrongState(state) => AgentsError::refused(
            "state_conflict",
            format!(
                "{path} is `{}`; --resume only applies to a `failed` note, \
                 or a `declined` one without an outcome",
                state.as_str()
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
pub(super) fn short_instant(instant: &str) -> String {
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
        use super::super::model::{GATE_ID_INVALID, ID_MAX_CHARS};

        let id = format!("ntf:{}", "a".repeat(ID_MAX_CHARS - 4));
        assert_eq!(id.chars().count(), ID_MAX_CHARS);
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
            &"a".repeat(ID_MAX_CHARS + 1),
        ] {
            let error = gate_id_request(invalid).unwrap_err();
            assert_eq!(error.code, "invalid_value", "{invalid}");
            assert_eq!(error.message, GATE_ID_INVALID, "{invalid}");
        }
    }
}
