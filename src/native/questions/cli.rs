//! The `bob questions` commands.
//!
//! `list` and `check` are read-only. `answer` writes one answer bullet,
//! `decline` marks one as needing no record, and `file` writes an answer with
//! its record, all under the vault lock, and like the
//! `bob agents` writers they never sync or commit. The contract is
//! `docs/questions.md`.

use std::{ffi::OsString, io, path::Path};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::{json, Value};

use super::{
    answer::{write_answer, AnswerAction, AnswerInput, Author},
    lookup::{QuestionLookup, QuestionState},
    vault::{Question, QuestionAnswer, QuestionScan, QuestionVault},
};
use crate::native::{
    agent_signature::{
        resolve_agent_for_records, AgentSignature, AgentWarning,
    },
    agents::store::AgentsError,
    env as bob_env,
    style::{pad_right, terminal_width, truncate, Styler},
    task_log_stamp::task_log_stamp,
};

mod declining;
mod filing;

pub(super) use declining::refuse_agent_decline;
pub(crate) use declining::{decline_command, run_decline};
pub(super) use filing::refuse_agent;
pub(crate) use filing::{check_command, file_command, run_check, run_file};

const COMMAND_LIST: &str = "bob questions list";
const COMMAND_ANSWER: &str = "bob questions answer";
const SCHEMA_VERSION: u32 = 1;

const OFF_MESSAGE: &str = "question tasks are off; add a questions: block \
                           to Bob's config to turn them on (docs/questions.md)";

const ENVIRONMENT_HELP: &str = "Environment:\n  \
     BOB_DIR          Bob vault root when --bob-dir is omitted\n  \
     BOB_CONFIG_FILE  Config file with the questions: block\n  \
     NO_COLOR         Disable colored output";

/// Build the `bob questions list` command.
pub(crate) fn list_command() -> ClapCommand {
    ClapCommand::new(COMMAND_LIST)
        .about("List open questions, answered ones first (default)")
        .long_about(
            "List every open question task: answered ones first, then the \
             longest waiting. Each row shows the question's age, its note, \
             and its answer. --task shows one question in any lane, archived \
             ones included, with its full answer and the digest that \
             --replace needs. The command is read-only. Bare `bob questions` \
             runs it.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob questions\n  \
             bob questions list -f json\n  \
             bob questions list -t sase_bob:pair-gateway\n  \
             bob questions list -t '[[sase_bob#^pair-gateway]]' -f json\n\n\
             Locators (-t):\n  \
             note:block-id, [[note#^block-id]], path#^block-id, or path@hex8[~N]\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  listed (possibly empty), or found the question\n  \
             1  vault I/O failure, or a queued change is in the way\n  \
             2  usage or configuration error, or --task is not a question\n\n\
             See docs/questions.md."
        ))
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("task")
                .long("task")
                .short('t')
                .value_name("LOCATOR")
                .help("Show this one question with its full answer and digest"),
        )
}

/// Build the `bob questions answer` command.
pub(crate) fn answer_command() -> ClapCommand {
    ClapCommand::new(COMMAND_ANSWER)
        .about("Write the answer of one open question")
        .long_about(
            "Write one answer bullet on an open question task. The answer is \
             one line; each --note adds a detail beneath it. Links and code \
             spans stay as written, while tags, inline fields, and block IDs \
             become plain text. The bullet carries the time and, when an \
             agent runs the command, the agent's name. The task stays open: \
             only Bryan closes a question.\n\n\
             Sending the same answer again changes nothing. A different \
             answer needs --replace with the digest of the one you read, and \
             an agent can never replace an answer Bryan wrote.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob questions answer sase_bob:pair-gateway 'Run the pair command on athena.'\n  \
             bob questions answer sase_bob:pair-gateway 'Run `bob pair`.' \\\n    \
             -n 'Pairing is per device.' -n 'See [[gateway]].'\n  \
             bob questions list -t sase_bob:pair-gateway   (prints the digest)\n  \
             bob questions answer sase_bob:pair-gateway 'Use the app.' -r 1a2b3c4d5e6f\n\n\
             Locators:\n  \
             note:block-id, [[note#^block-id]], path#^block-id, or path@hex8[~N]\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n\n\
             Exit codes:\n  \
             0  answered, replaced, or already the same\n  \
             1  vault I/O failure, lock busy, the note kept changing, or a \
             queued change is in the way\n  \
             2  usage or configuration error, not an open question, or an \
             answer that may not be replaced\n  \
             3  --replace does not match the current answer\n\n\
             See docs/questions.md."
        ))
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("note")
                .long("note")
                .short('n')
                .value_name("TEXT")
                .action(ArgAction::Append)
                .allow_hyphen_values(true)
                .help("Add one detail beneath the answer; repeat for more"),
        )
        .arg(
            Arg::new("replace")
                .long("replace")
                .short('r')
                .value_name("DIGEST")
                .help(
                    "Replace the answer with this digest (12 or more hex \
                     digits)",
                ),
        )
        .arg(
            Arg::new("locator")
                .value_name("LOCATOR")
                .required(true)
                .help("The question to answer"),
        )
        .arg(
            Arg::new("text")
                .value_name("TEXT")
                .required(true)
                .help("The answer, in one line; put -- before one that starts with -"),
        )
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .default_value("human")
        .value_parser(["human", "json"])
        .help("Output format: human or json")
}

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

/// Run `bob questions list`.
pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    run(list_command(), COMMAND_LIST, args, execute_list)
}

/// Run `bob questions answer`.
pub(crate) fn run_answer(args: Vec<OsString>) -> i32 {
    run(answer_command(), COMMAND_ANSWER, args, execute_answer)
}

/// What a command prints: JSON fields, or text for a person.
struct Output {
    json: Value,
    human: String,
    exit_code: i32,
}

impl Output {
    /// A command that did what it was asked.
    fn done(json: Value, human: String) -> Self {
        Self {
            json,
            human,
            exit_code: 0,
        }
    }
}

fn run(
    mut command: ClapCommand,
    name: &str,
    args: Vec<OsString>,
    execute: impl FnOnce(&ArgMatches) -> Result<Output, AgentsError>,
) -> i32 {
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(name)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let code = error.exit_code();
            if let Err(print_error) = error.print()
                && print_error.kind() != io::ErrorKind::BrokenPipe
            {
                eprintln!(
                    "{name}: failed to print command-line error: {print_error}"
                );
            }
            return code;
        }
    };
    let as_json =
        matches.get_one::<String>("format").map(String::as_str) == Some("json");
    match execute(&matches) {
        Ok(output) if as_json => {
            println!("{}", output.json);
            output.exit_code
        }
        Ok(output) => {
            print!("{}", output.human);
            output.exit_code
        }
        Err(error) => {
            if as_json {
                println!(
                    "{}",
                    json!({
                        "ok": false,
                        "schema_version": SCHEMA_VERSION,
                        "error": {
                            "code": error.code,
                            "message": error.message,
                        },
                    })
                );
            } else {
                eprintln!("{name}: {}", error.message);
            }
            error.exit_code
        }
    }
}

fn open_vault(matches: &ArgMatches) -> Result<QuestionVault, AgentsError> {
    let root = matches
        .get_one::<OsString>("bob-dir")
        .map(|dir| bob_env::expand_tilde(Path::new(dir)))
        .unwrap_or_else(bob_env::bob_dir);
    QuestionVault::open(root)
}

fn load_questions(
    vault: &QuestionVault,
) -> Result<Option<QuestionLookup>, AgentsError> {
    QuestionLookup::load(vault.root())
        .map_err(|message| AgentsError::refused("config_invalid", message))
}

pub(super) fn questions_off() -> AgentsError {
    AgentsError::refused("questions_off", OFF_MESSAGE.to_owned())
}

fn execute_list(matches: &ArgMatches) -> Result<Output, AgentsError> {
    let styler = Styler::detect();
    let vault = open_vault(matches)?;
    let questions = load_questions(&vault)?;
    let today = bob_env::current_datetime().date();
    if let Some(locator) = matches.get_one::<String>("task") {
        let mut questions = questions.ok_or_else(questions_off)?;
        let vault = vault.for_reading()?;
        let found = vault.resolve_question_anywhere(&mut questions, locator)?;
        let question = vault.describe(&questions, &found, today);
        return Ok(Output::done(
            json!({
                "ok": true,
                "schema_version": SCHEMA_VERSION,
                "question": question,
            }),
            detail_text(&question, &styler),
        ));
    }
    let enabled = questions.is_some();
    let scan = match questions {
        Some(mut questions) => {
            vault.for_reading()?.open_questions(&mut questions, today)?
        }
        None => QuestionScan::default(),
    };
    let human = if enabled {
        list_text(&scan, &styler)
    } else {
        format!("No questions: {OFF_MESSAGE}.\n")
    };
    Ok(Output::done(
        json!({
            "ok": true,
            "schema_version": SCHEMA_VERSION,
            "enabled": enabled,
            "count": scan.questions.len(),
            "answered": answered_count(&scan),
            "questions": scan.questions,
            "warnings": scan.warnings,
        }),
        human,
    ))
}

fn execute_answer(matches: &ArgMatches) -> Result<Output, AgentsError> {
    let text = |key: &str| matches.get_one::<String>(key).cloned();
    let input = AnswerInput {
        locator: text("locator").expect("required locator"),
        text: text("text").expect("required answer"),
        details: matches
            .get_many::<String>("note")
            .map(|notes| notes.cloned().collect())
            .unwrap_or_default(),
        replace: text("replace"),
    };
    let vault = open_vault(matches)?;
    let mut questions = load_questions(&vault)?.ok_or_else(questions_off)?;
    let agent = answering_agent()?;
    let _lock = vault.lock()?;
    let now = bob_env::current_datetime();
    let author = Author {
        minute: &task_log_stamp(now),
        signer: agent.as_ref().map(|agent| agent.name.as_str()),
    };
    let action = write_answer(&vault, &mut questions, &input, author, || {})?;
    let vault = vault.with_queue()?;
    let found = vault.resolve_question(&mut questions, &input.locator)?;
    let question = vault.describe(&questions, &found, now.date());
    let human = answer_text(action, &question, &Styler::detect());
    Ok(Output::done(
        json!({
            "ok": true,
            "schema_version": SCHEMA_VERSION,
            "changed": action != AnswerAction::Unchanged,
            "action": action.as_str(),
            "question": question,
        }),
        human,
    ))
}

/// The agent running this command, or `None` for Bryan. An unsigned answer
/// means Bryan wrote it, so a run whose name cannot be read is refused
/// instead of being recorded as his.
fn answering_agent() -> Result<Option<AgentSignature>, AgentsError> {
    let (agent, warnings) = resolve_agent_for_records();
    match warnings.into_iter().next() {
        Some(warning) => Err(unknown_author(&warning)),
        None => Ok(agent),
    }
}

fn unknown_author(warning: &AgentWarning) -> AgentsError {
    AgentsError::refused(
        warning.code,
        format!(
            "Bob cannot tell who is answering ({}); fix the agent's name or \
             agent.name_env in Bob's config, then run this again",
            warning.message.trim_end_matches("; writing unattributed")
        ),
    )
}

// ------------------------------------------------------------------ text

fn answered_count(scan: &QuestionScan) -> usize {
    scan.questions
        .iter()
        .filter(|question| {
            let declined = question.state == QuestionState::Declined;
            question
                .answer
                .as_ref()
                .is_some_and(|answer| !(declined && answer.text.is_empty()))
        })
        .count()
}

fn state_label(state: QuestionState) -> &'static str {
    match state {
        QuestionState::Unanswered => "○ unanswered",
        QuestionState::Answered => "● answered",
        QuestionState::Filed => "✓ filed",
        QuestionState::Declined => "✓ no record",
        QuestionState::DuplicateAnswer => "! two answers",
    }
}

fn paint_state(styler: &Styler, state: QuestionState, text: &str) -> String {
    match state {
        QuestionState::Unanswered => styler.dim(text),
        QuestionState::Answered => styler.green(text),
        QuestionState::Filed | QuestionState::Declined => styler.cyan(text),
        QuestionState::DuplicateAnswer => styler.yellow(text),
    }
}

fn author_text(answer: &QuestionAnswer) -> String {
    let author = match &answer.signer {
        Some(signer) => format!("🤖 {signer}"),
        None => "Bryan".to_owned(),
    };
    match &answer.stamp {
        Some(stamp) => format!("{author} · {stamp}"),
        None => author,
    }
}

fn age_text(question: &Question) -> String {
    match question.age_days {
        Some(0) => "today".to_owned(),
        Some(days) => format!("{days}d"),
        None => "age unknown".to_owned(),
    }
}

fn list_text(scan: &QuestionScan, styler: &Styler) -> String {
    let mut out = String::new();
    if scan.questions.is_empty() {
        out.push_str("No open questions.\n");
    } else {
        let count = scan.questions.len();
        out.push_str(&format!(
            "{}\n",
            styler.bold(&format!(
                "{count} open question{} · {} answered",
                if count == 1 { "" } else { "s" },
                answered_count(scan)
            ))
        ));
        let label_width = scan
            .questions
            .iter()
            .map(|question| state_label(question.state).chars().count())
            .max()
            .unwrap_or(0);
        let budget = terminal_width().saturating_sub(label_width + 4).max(24);
        let gutter = " ".repeat(label_width + 4);
        for question in &scan.questions {
            let label = pad_right(state_label(question.state), label_width);
            out.push_str(&format!(
                "  {}  {}\n",
                paint_state(styler, question.state, &label),
                truncate(&question.title, budget),
            ));
            if let Some(answer) = &question.answer {
                let details = match answer.details.len() {
                    0 => String::new(),
                    1 => " (+1 detail)".to_owned(),
                    more => format!(" (+{more} details)"),
                };
                let author = author_text(answer);
                let room =
                    budget.saturating_sub(details.chars().count() + 2).max(16);
                out.push_str(&format!(
                    "{gutter}→ {}{}\n",
                    truncate(&answer.text, room),
                    styler.dim(&details)
                ));
                out.push_str(&format!("{gutter}  {}\n", styler.dim(&author)));
            }
            out.push_str(&format!(
                "{gutter}{}\n",
                styler.dim(&format!(
                    "{} · {}",
                    question.short_locator(),
                    age_text(question)
                ))
            ));
        }
    }
    for warning in &scan.warnings {
        out.push_str(&format!("{}: {warning}\n", styler.warning_prefix()));
    }
    out
}

fn detail_text(question: &Question, styler: &Styler) -> String {
    let mut out = format!("{}\n", styler.bold(&question.title));
    let mut row = |label: &str, value: &str| {
        out.push_str(&format!(
            "  {} {value}\n",
            styler.dim(&pad_right(label, 8))
        ));
    };
    row("task", &question.short_locator());
    row("line", &format!("{}:{}", question.note, question.line));
    row("lane", &question.lane.replace('_', " "));
    row(
        "asked",
        &match &question.created {
            Some(created) => format!(
                "{} · {}",
                created.replace('T', " "),
                age_text(question)
            ),
            None => age_text(question),
        },
    );
    let label = state_label(question.state);
    row("state", &paint_state(styler, question.state, label));
    if let Some(answer) = &question.answer {
        row("by", &author_text(answer));
        if let Some(record) = &answer.record {
            row("record", record);
        }
        row("digest", &answer.digest);
        out.push_str(&format!("{}\n", styler.bold("Answer")));
        out.push_str(&format!("  {}\n", answer.text));
        for detail in &answer.details {
            let indent = "  ".repeat(detail.depth);
            let text = detail.text.replace('\n', &format!("\n{indent}  "));
            out.push_str(&format!("{indent}- {text}\n"));
        }
    }
    out
}

fn answer_text(
    action: AnswerAction,
    question: &Question,
    styler: &Styler,
) -> String {
    let task = question.short_locator();
    let mut out = match action {
        AnswerAction::Answered => {
            format!("{} answered {task}\n", styler.success_prefix(false))
        }
        AnswerAction::Replaced => format!(
            "{} replaced the answer of {task}\n",
            styler.success_prefix(false)
        ),
        AnswerAction::Unchanged => format!(
            "{} {task} already has this answer; nothing changed\n",
            styler.success_prefix(false)
        ),
    };
    if let Some(answer) = &question.answer {
        out.push_str(&format!("  {}\n", answer.text));
        for detail in &answer.details {
            out.push_str(&format!(
                "  {}- {}\n",
                "  ".repeat(detail.depth - 1),
                detail.text
            ));
        }
        out.push_str(&format!(
            "  {}\n",
            styler.dim(&format!("{} · {}", author_text(answer), answer.digest))
        ));
    }
    out
}
