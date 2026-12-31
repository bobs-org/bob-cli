//! `bob questions decline`.

use std::ffi::OsString;

use clap::{Arg, ArgAction, ArgMatches, Command as ClapCommand};
use serde_json::json;

use super::{
    super::{
        decline::{decline_record, DeclinePlan},
        file::FileInput,
        note_edit::NoteEdit,
        vault::Question,
    },
    author_text, bob_dir_arg,
    filing::refuse_agent_who,
    format_arg, help_arg, load_questions, open_vault, questions_off, run,
    Output, ENVIRONMENT_HELP, SCHEMA_VERSION,
};
use crate::native::{
    agents::store::AgentsError, env as bob_env, style::Styler,
};

const COMMAND_DECLINE: &str = "bob questions decline";

/// Build the `bob questions decline` command.
pub(crate) fn decline_command() -> ClapCommand {
    let text = |name: &'static str, short: char, value: &'static str| {
        Arg::new(name)
            .long(name)
            .short(short)
            .value_name(value)
            .allow_hyphen_values(true)
    };
    ClapCommand::new(COMMAND_DECLINE)
        .about("Say that one question needs no record")
        .long_about(
            "Mark a question's answer as needing no record, so that the \
             question can be closed without filing it. The answer and its \
             details stay on the task, and only the question's note changes. \
             The task's checkbox stays as it is.\n\n\
             No answer is needed. A question without one gets a bullet with \
             the time and the mark.\n\n\
             You can change your mind: `bob questions file` still files the \
             answer, and its record link replaces the mark. A question that \
             already has a record is refused. Agents cannot decline a \
             record; they use `bob questions answer`.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob questions decline sase_bob:pair-gateway\n  \
             bob questions decline sase_bob:pair-gateway -d -f json\n  \
             bob questions decline sase_bob:pair-gateway \\\n    \
             -a 'Run `bob pair` on athena.' -n 'Pairing is per device.'\n\n\
             Locators:\n  \
             note:block-id, [[note#^block-id]], path#^block-id, or path@hex8[~N]\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n\n\
             Exit codes:\n  \
             0  declined, or nothing to change; or showed the change\n  \
             1  vault I/O failure, lock busy, the note kept changing, or a \
             queued change is in the way\n  \
             2  usage or configuration error, not a question, or it already \
             has a record\n  \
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
                .help("Show the change to the note; write nothing"),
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
        .arg(
            Arg::new("locator")
                .value_name("LOCATOR")
                .required(true)
                .help("The question that needs no record"),
        )
}

/// Run `bob questions decline`.
pub(crate) fn run_decline(args: Vec<OsString>) -> i32 {
    run(decline_command(), COMMAND_DECLINE, args, execute_decline)
}

fn execute_decline(matches: &ArgMatches) -> Result<Output, AgentsError> {
    let text = |key: &str| matches.get_one::<String>(key).cloned();
    let input = FileInput {
        locator: text("locator").expect("required locator"),
        answer: text("answer"),
        details: matches
            .get_many::<String>("note")
            .map(|notes| notes.cloned().collect())
            .unwrap_or_default(),
        expect: text("expect"),
        ..FileInput::default()
    };
    let vault = open_vault(matches)?;
    let mut questions = load_questions(&vault)?.ok_or_else(questions_off)?;
    refuse_agent_decline()?;
    let dry_run = matches.get_flag("dry-run");
    let (question, note_edit) = if dry_run {
        vault.settle()?;
        let now = bob_env::current_datetime();
        let plan = DeclinePlan::new(&vault, &mut questions, &input, now)?;
        let question = plan.vault.describe(&questions, &plan.asked, now.date());
        (question, plan.note_edit)
    } else {
        let _lock = vault.lock()?;
        let now = bob_env::current_datetime();
        let done = decline_record(&vault, &mut questions, &input, now, || {})?;
        (done.question, done.note_edit)
    };
    let human = declined_text(
        dry_run,
        &question,
        note_edit.as_ref(),
        &Styler::detect(),
    );
    Ok(Output::done(
        json!({
            "ok": true,
            "schema_version": SCHEMA_VERSION,
            "dry_run": dry_run,
            "changed": note_edit.is_some(),
            "action": match note_edit {
                Some(_) => "declined",
                None => "unchanged",
            },
            "question": question,
            "note_edit": note_edit,
        }),
        human,
    ))
}

/// Whether an answer is kept is Bryan's choice, so an agent cannot make it.
pub(in crate::native::questions) fn refuse_agent_decline(
) -> Result<(), AgentsError> {
    refuse_agent_who(
        "agents cannot close a question without a record, because that is \
         Bryan's choice; write your answer with `bob questions answer` and \
         leave the question open",
    )
}

fn declined_text(
    dry_run: bool,
    question: &Question,
    note_edit: Option<&NoteEdit>,
    styler: &Styler,
) -> String {
    let task = question.short_locator();
    let Some(note_edit) = note_edit else {
        return format!(
            "{} {task} already says that it needs no record; nothing \
             changed\n",
            styler.success_prefix(false)
        );
    };
    if dry_run {
        let mut out = format!(
            "{}\n  {}\n{}\n",
            styler.bold(&question.title),
            styler.dim(&task),
            styler.green(&format!("{} would change:", question.note)),
        );
        for (mark, line) in note_edit.changed_lines() {
            let line = format!("{mark} {line}");
            let line = match mark {
                '-' => styler.red(&line),
                _ => styler.green(&line),
            };
            out.push_str(&format!("  {line}\n"));
        }
        return out;
    }
    let mut out =
        format!("{} {task} needs no record\n", styler.success_prefix(false));
    if let Some(answer) = &question.answer {
        out.push_str(&format!(
            "  {}\n  {}\n",
            answer.text,
            styler.dim(&author_text(answer))
        ));
    }
    if !matches!(question.lane, "done" | "cancelled") {
        out.push_str(&format!(
            "  {}\n",
            styler.dim("The question is still open; you can close it now.")
        ));
    }
    out
}
