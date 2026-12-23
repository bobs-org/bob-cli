//! `bob questions file` and `bob questions check`.

use std::ffi::OsString;

use clap::{Arg, ArgAction, ArgMatches, Command as ClapCommand};
use serde_json::json;

use super::{
    super::{
        check::{check_questions, CheckReport},
        file::{
            file_answer, plan_filing, AnswerSource, FileAction, FileInput,
            Form, Missing, RecordAction,
        },
        vault::Question,
    },
    bob_dir_arg, format_arg, help_arg, load_questions, open_vault,
    questions_off, run, unknown_author, Output, ENVIRONMENT_HELP, OFF_MESSAGE,
    SCHEMA_VERSION,
};
use crate::native::{
    agent_signature::{agent_present, resolve_agent_for_records},
    agents::store::AgentsError,
    env as bob_env,
    style::{pad_right, terminal_width, truncate, Styler},
};

const COMMAND_CHECK: &str = "bob questions check";
const COMMAND_FILE: &str = "bob questions file";

/// Build the `bob questions check` command.
pub(crate) fn check_command() -> ClapCommand {
    ClapCommand::new(COMMAND_CHECK)
        .about("Find questions whose answers were not filed properly")
        .long_about(
            "Check every question in the vault, archived ones included: Done \
             questions with no record, record links that reach no record, \
             and questions with more than one answer. Each problem comes \
             with the command that fixes it; fill in the words in capitals. \
             The command is read-only.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob questions check\n  \
             bob questions check -f json\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  nothing to fix, or questions are off\n  \
             1  at least one problem, or a vault I/O failure\n  \
             2  usage or configuration error\n\n\
             See docs/questions.md."
        ))
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

/// Build the `bob questions file` command.
pub(crate) fn file_command() -> ClapCommand {
    let text = |name: &'static str, short: char, value: &'static str| {
        Arg::new(name)
            .long(name)
            .short(short)
            .value_name(value)
            .allow_hyphen_values(true)
    };
    ClapCommand::new(COMMAND_FILE)
        .about("File the answer of one question as a record")
        .long_about(
            "File a question's answer as a record in the questions album, and \
             link the two both ways. The record, the album's index and topic \
             list, and the question's note change in one write: if any part \
             fails, nothing changes. The task's checkbox stays as it is.\n\n\
             An answer already on the task is used as it stands. Filing the \
             same question again updates its record and never makes a second \
             one. --dry-run shows the form: the answer, the topics to choose \
             from, the record, and what is still missing. Agents cannot file \
             answers; they use `bob questions answer`.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob questions file sase_bob:pair-gateway -d\n  \
             bob questions file sase_bob:pair-gateway -t gateway\n  \
             bob questions file sase_bob:pair-gateway -t gateway \\\n    \
             -a 'Run `bob pair` on athena.' -n 'Pairing is per device.'\n  \
             bob questions file sase_bob:pair-gateway -t 'Phone setup' \\\n    \
             -D 'Getting Bob to work on a phone.'          (creates the topic)\n\n\
             Locators:\n  \
             note:block-id, [[note#^block-id]], path#^block-id, or path@hex8[~N]\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n\n\
             Exit codes:\n  \
             0  filed, updated, or nothing to change; or showed the form\n  \
             1  vault I/O failure, lock busy, a note kept changing, or a \
             queued change is in the way\n  \
             2  usage or configuration error, not a question, or something \
             is still missing\n  \
             3  --expect does not match the current answer\n\n\
             See docs/questions.md."
        ))
        .disable_help_flag(true)
        .arg(
            text("answer", 'a', "TEXT")
                .help("The answer, in one line; replaces the one on the task"),
        )
        .arg(bob_dir_arg())
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .short('d')
                .action(ArgAction::SetTrue)
                .help("Show the form and what is missing; write nothing"),
        )
        .arg(
            Arg::new("expect")
                .long("expect")
                .short('e')
                .value_name("DIGEST")
                .help(
                    "Refuse unless the task's answer has this digest; `none` \
                     means no answer",
                ),
        )
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            text("note", 'n', "TEXT")
                .action(ArgAction::Append)
                .help("Add one detail to the answer; repeat for more"),
        )
        .arg(text("title", 'T', "TITLE").help(
            "The new record's title; defaults to the question. Needed only \
             when another note has its filename",
        ))
        .arg(text("topic", 't', "TOPIC").help(
            "A topic's key or label, or the label of a new one; needed for a \
             new record",
        ))
        .arg(
            text("topic-description", 'D', "TEXT")
                .help("One sentence that says what the new topic covers"),
        )
        .arg(
            Arg::new("locator")
                .value_name("LOCATOR")
                .required(true)
                .help("The question whose answer to file"),
        )
}

/// Run `bob questions check`.
pub(crate) fn run_check(args: Vec<OsString>) -> i32 {
    run(check_command(), COMMAND_CHECK, args, execute_check)
}

/// Run `bob questions file`.
pub(crate) fn run_file(args: Vec<OsString>) -> i32 {
    run(file_command(), COMMAND_FILE, args, execute_file)
}

fn execute_check(matches: &ArgMatches) -> Result<Output, AgentsError> {
    let vault = open_vault(matches)?;
    let questions = load_questions(&vault)?;
    let enabled = questions.is_some();
    let report = match questions {
        Some(mut questions) => check_questions(
            &vault.for_reading()?,
            &mut questions,
            bob_env::current_datetime().date(),
        )?,
        None => CheckReport::default(),
    };
    let human = if enabled {
        check_text(&report, &Styler::detect())
    } else {
        format!("Nothing to check: {OFF_MESSAGE}.\n")
    };
    Ok(Output {
        exit_code: i32::from(!report.problems.is_empty()),
        json: json!({
            "ok": true,
            "schema_version": SCHEMA_VERSION,
            "enabled": enabled,
            "count": report.problems.len(),
            "problems": report.problems,
            "warnings": report.warnings,
        }),
        human,
    })
}

fn execute_file(matches: &ArgMatches) -> Result<Output, AgentsError> {
    let text = |key: &str| matches.get_one::<String>(key).cloned();
    let input = FileInput {
        locator: text("locator").expect("required locator"),
        answer: text("answer"),
        details: matches
            .get_many::<String>("note")
            .map(|notes| notes.cloned().collect())
            .unwrap_or_default(),
        topic: text("topic"),
        topic_description: text("topic-description"),
        title: text("title"),
        expect: text("expect"),
    };
    let vault = open_vault(matches)?;
    let mut questions = load_questions(&vault)?.ok_or_else(questions_off)?;
    refuse_agent()?;
    let styler = Styler::detect();
    if matches.get_flag("dry-run") {
        let vault = vault.for_reading()?;
        let now = bob_env::current_datetime();
        let filing = plan_filing(&vault, &mut questions, &input, now)?;
        let question = vault.describe(&questions, &filing.asked, now.date());
        let human = form_text(&filing.form, &question, &styler);
        return Ok(Output::done(
            json!({
                "ok": true,
                "schema_version": SCHEMA_VERSION,
                "dry_run": true,
                "question": question,
                "form": filing.form,
            }),
            human,
        ));
    }
    let _lock = vault.lock()?;
    let now = bob_env::current_datetime();
    let filed = file_answer(&vault, &mut questions, &input, now, || {})?;
    let vault = vault.with_queue()?;
    let found =
        vault.resolve_question_anywhere(&mut questions, &filed.locator)?;
    let question = vault.describe(&questions, &found, now.date());
    let human = filed_text(filed.action, &filed.form, &question, &styler);
    Ok(Output::done(
        json!({
            "ok": true,
            "schema_version": SCHEMA_VERSION,
            "dry_run": false,
            "changed": filed.action != FileAction::Unchanged,
            "action": filed.action.as_str(),
            "question": question,
            "form": filed.form,
        }),
        human,
    ))
}

/// Filing says Bryan accepts the answer, so an agent cannot do it.
pub(in crate::native::questions) fn refuse_agent() -> Result<(), AgentsError> {
    let (agent, warnings) = resolve_agent_for_records();
    if agent_present(agent.as_ref(), &warnings) {
        return Err(AgentsError::refused(
            "agent_refused",
            "agents cannot file answers, because filing means Bryan accepts \
             one; write yours with `bob questions answer` and leave the \
             question open"
                .to_owned(),
        ));
    }
    match warnings.first() {
        Some(warning) => Err(unknown_author(warning)),
        None => Ok(()),
    }
}

// ------------------------------------------------------------------ text

fn check_text(report: &CheckReport, styler: &Styler) -> String {
    let mut out = String::new();
    match report.problems.len() {
        0 => out.push_str(&format!(
            "{} every finished question has its record\n",
            styler.success_prefix(false)
        )),
        1 => out.push_str(&format!("{}\n", styler.bold("1 problem"))),
        count => out.push_str(&format!(
            "{}\n",
            styler.bold(&format!("{count} problems"))
        )),
    }
    for problem in &report.problems {
        let room = terminal_width().saturating_sub(4).max(24);
        out.push_str(&format!(
            "  {} {}\n    {}\n    {}\n    {} {}\n",
            styler.yellow("!"),
            truncate(&problem.title, room),
            problem.message,
            styler.dim(&format!("{}:{}", problem.note, problem.line)),
            styler.dim("fix"),
            styler.cyan(&problem.fix),
        ));
    }
    for warning in &report.warnings {
        out.push_str(&format!("{}: {warning}\n", styler.warning_prefix()));
    }
    out
}

/// What the answer, the topic, and the record are: the part a dry run and a
/// real run share.
fn summary_text(form: &Form, question: &Question, styler: &Styler) -> String {
    let mut out = String::new();
    let mut row = |label: &str, value: &str| {
        out.push_str(&format!(
            "  {} {value}\n",
            styler.dim(&pad_right(label, 8))
        ));
    };
    row("task", &question.short_locator());
    if let Some(answer) = &form.answer {
        row("answer", &answer.text);
        let author = match (&answer.source, &answer.signer) {
            (AnswerSource::Input, None) => "Bryan".to_owned(),
            (AnswerSource::Record, None) => "from the record".to_owned(),
            (AnswerSource::Task, None) => "Bryan".to_owned(),
            (_, Some(signer)) => format!("🤖 {signer}"),
        };
        let author = match &answer.stamp {
            Some(stamp) => format!("{author} · {stamp}"),
            None => author,
        };
        for detail in &answer.details {
            let indent = "  ".repeat(detail.depth - 1);
            let text = detail
                .text
                .replace('\n', &format!("\n{}{indent}  ", " ".repeat(11)));
            row("", &format!("{indent}- {text}"));
        }
        row("", &styler.dim(&author));
    }
    if let Some(topic) = &form.topic {
        let area = topic
            .area
            .as_ref()
            .map(|area| format!(" · {}", area.link))
            .unwrap_or_default();
        let new = if topic.new { " · new topic" } else { "" };
        row(
            "topic",
            &format!("{}{}", topic.label, styler.dim(&format!("{area}{new}"))),
        );
    }
    if let Some(path) = &form.record.path {
        row("record", path);
    }
    out
}

fn form_text(form: &Form, question: &Question, styler: &Styler) -> String {
    let mut out = format!("{}\n", styler.bold(&question.title));
    out.push_str(&summary_text(form, question, styler));
    if let Some(difference) = &form.difference {
        out.push_str(&format!(
            "{}\n  {} {}\n  {} {}\n",
            styler.yellow("The task and its record differ"),
            styler.dim(&pad_right("task", 8)),
            difference.task,
            styler.dim(&pad_right("record", 8)),
            difference.record,
        ));
    }
    out.push_str(&topics_text(form, styler));
    if form.missing.is_empty() {
        let verb = match form.record.action {
            RecordAction::Create => "Ready to file",
            RecordAction::Update => "Ready to update",
        };
        let state = match form.files.is_empty() {
            true => "Already filed; nothing would change".to_owned(),
            false => format!("{verb}; these files would change:"),
        };
        out.push_str(&format!("{}\n", styler.green(&state)));
        for file in &form.files {
            let mark = match file.action {
                RecordAction::Create => "+",
                RecordAction::Update => "~",
            };
            out.push_str(&format!("  {} {}\n", styler.dim(mark), file.path));
        }
        return out;
    }
    out.push_str(&format!("{}\n", styler.yellow("Still needed")));
    for missing in &form.missing {
        let need = match missing {
            Missing::Answer if form.difference.is_some() => {
                "the answer to keep: -a TEXT".to_owned()
            }
            Missing::Answer => "an answer: -a TEXT".to_owned(),
            Missing::Topic => "a topic: -t TOPIC".to_owned(),
            Missing::TopicDescription => {
                "a sentence for the new topic: -D TEXT".to_owned()
            }
            Missing::Title => match &form.record.taken_by {
                Some(taken) => format!(
                    "another title: -T TITLE ({taken} has this one's filename)"
                ),
                None => "a title with letters or digits: -T TITLE".to_owned(),
            },
        };
        out.push_str(&format!("  - {need}\n"));
    }
    out
}

fn topics_text(form: &Form, styler: &Styler) -> String {
    let mut out = format!("{}\n", styler.bold("Topics"));
    let width = form
        .topics
        .iter()
        .map(|topic| topic.key.chars().count())
        .max()
        .unwrap_or(0);
    for topic in &form.topics {
        let mark = match topic.default {
            true => styler.green("●"),
            false => styler.dim("○"),
        };
        let mut facts = vec![topic.label.clone()];
        facts.extend(topic.area.as_ref().map(|area| area.link.clone()));
        facts.push(match topic.records {
            1 => "1 record".to_owned(),
            count => format!("{count} records"),
        });
        out.push_str(&format!(
            "  {mark} {}  {}\n",
            pad_right(&topic.key, width),
            styler.dim(&facts.join(" · "))
        ));
        if let Some(description) = &topic.description {
            let room = terminal_width().saturating_sub(width + 6).max(24);
            out.push_str(&format!(
                "  {}{}\n",
                " ".repeat(width + 4),
                truncate(description, room)
            ));
        }
    }
    let new_topic = match (&form.new_topic.area, &form.new_topic.reason) {
        (Some(area), _) => {
            format!("a new one goes under {}: -t LABEL -D TEXT", area.link)
        }
        (None, reason) => format!(
            "no new one here: {}",
            reason.as_deref().unwrap_or("no area")
        ),
    };
    out.push_str(&format!(
        "  {} {}\n",
        styler.dim("+"),
        styler.dim(&new_topic)
    ));
    out
}

fn filed_text(
    action: FileAction,
    form: &Form,
    question: &Question,
    styler: &Styler,
) -> String {
    let done = match action {
        FileAction::Filed => "filed the answer",
        FileAction::Updated => "updated the filed answer",
        FileAction::Unchanged => "already filed; nothing changed",
    };
    let mut out = format!("{} {done}\n", styler.success_prefix(false));
    out.push_str(&summary_text(form, question, styler));
    if !matches!(question.lane, "done" | "cancelled") {
        out.push_str(&format!(
            "  {}\n",
            styler.dim("The question is still open; you can close it now.")
        ));
    }
    out
}
