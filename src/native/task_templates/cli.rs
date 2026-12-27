//! The commands of `bob templates`. Only `add` writes.

use std::{ffi::OsString, io::Write, iter, path::Path, path::PathBuf};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;

use super::{
    add::add,
    report::{self, AddJson, CheckJson, ErrorJson, ListJson, Shelf, ShowJson},
    Planner, Problem, TemplatePlan,
};
use crate::native::{
    config::{
        self, task_templates::TaskTemplatesConfig, ConfigError, TaskTemplate,
    },
    env as bob_env,
    style::Styler,
};

const ADD: &str = "bob templates add";
const LIST: &str = "bob templates list";
const SHOW: &str = "bob templates show";
const CHECK: &str = "bob templates check";

const DATE_NAMES_HELP: &str = "\
Date names, as they read on Monday 2026-12-28:
  {today}                          2026-12-28
  {yesterday}                      2026-12-27
  {tomorrow}                       2026-12-29
  {this-week}, {last-week}         2026-W53, 2026-W52
  {last-week.sunday}               2026-12-27, or any other weekday
  {this-quarter}, {last-quarter}   2026-Q4, 2026-Q3
  {last-quarter.last-week}         2026-W39, the final week of that quarter
  {last-quarter.last-week.sunday}  2026-09-27
  {this-year}, {last-year}         2026, 2025
Double braces, such as {{ bead_id }} in a recipe, are never touched.";

const ENVIRONMENT_HELP: &str = "\
Environment:
  BOB_CONFIG_FILE  Exact Bob config file; defaults to ~/.config/bob/config.yml
  BOB_DIR          Bob vault root when --bob-dir is omitted
  BOB_NOW          Local datetime override that pins today
  NO_COLOR         Disable colored output";

/// A failure of one command, with its stable JSON code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Failure {
    pub(super) code: String,
    pub(super) message: String,
    pub(super) problems: Vec<Problem>,
    exit: i32,
}

impl Failure {
    pub(super) fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        exit: i32,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            problems: Vec::new(),
            exit,
        }
    }

    /// The template called `name` can't be used, for these reasons.
    pub(super) fn refused(name: &str, problems: &[Problem]) -> Self {
        let reasons: Vec<String> = problems
            .iter()
            .map(|problem| match problem.line {
                Some(line) => format!("line {line}: {}", problem.message),
                None => problem.message.clone(),
            })
            .collect();
        Self {
            problems: problems.to_vec(),
            ..Self::new(
                "template_refused",
                format!("{name} can't be added: {}", reasons.join("; ")),
                1,
            )
        }
    }
}

impl From<ConfigError> for Failure {
    fn from(error: ConfigError) -> Self {
        Self::new("config_invalid", error.to_string(), 1)
    }
}

/// What a command prints, and how it exits.
struct Output {
    text: String,
    note: Option<String>,
    exit: i32,
}

/// What the commands share.
struct Request {
    bob_dir: PathBuf,
    today: chrono::NaiveDate,
    config: PathBuf,
    is_json: bool,
    styler: Styler,
}

impl Request {
    fn from_matches(matches: &ArgMatches) -> Self {
        Self {
            bob_dir: matches
                .get_one::<OsString>("bob-dir")
                .map(|dir| bob_env::expand_tilde(Path::new(dir)))
                .unwrap_or_else(bob_env::bob_dir),
            today: bob_env::current_datetime().date(),
            config: config::config_path(),
            is_json: is_json(matches),
            styler: Styler::detect(),
        }
    }

    fn shelf<'a>(&'a self, config: &'a TaskTemplatesConfig) -> Shelf<'a> {
        Shelf {
            today: self.today,
            warnings: &config.warnings,
        }
    }
}

pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    run(LIST, build_cli_list(), args, |request, _| {
        let config = config::load_task_templates_config(&request.config)?;
        let plans = plan_all(request, &config);
        let shelf = request.shelf(&config);
        warn(LIST, request, &config);
        Ok(Output {
            text: if request.is_json {
                to_json(&ListJson::new(shelf, &plans))
            } else {
                report::list_text(shelf, &plans, &request.styler)
            },
            note: None,
            exit: 0,
        })
    })
}

pub(crate) fn run_check(args: Vec<OsString>) -> i32 {
    run(CHECK, build_cli_check(), args, |request, _| {
        let config = config::load_task_templates_config(&request.config)?;
        let plans = plan_all(request, &config);
        let shelf = request.shelf(&config);
        warn(CHECK, request, &config);
        Ok(Output {
            text: if request.is_json {
                to_json(&CheckJson::new(shelf, &plans))
            } else {
                report::check_text(shelf, &plans, &request.styler)
            },
            note: None,
            exit: i32::from(!report::is_clean(shelf, &plans)),
        })
    })
}

pub(crate) fn run_show(args: Vec<OsString>) -> i32 {
    run(SHOW, build_cli_show(), args, |request, matches| {
        let config = config::load_task_templates_config(&request.config)?;
        warn(SHOW, request, &config);
        let template = chosen_template(matches, &config)?;
        let mut planner = Planner::new(&request.bob_dir, request.today);
        let (plan, draft) = planner.ready_draft(template, into(matches))?;
        let spans = planner.spans(&draft);
        let name = &plan.template.name;
        let dot = request.styler.separator();
        let note = draft
            .is_empty()
            .then(|| format!("✓ {name} {dot} already added"));
        Ok(if request.is_json {
            let shelf = request.shelf(&config);
            Output {
                text: to_json(&ShowJson::new(shelf, &plan, &draft, spans)),
                note: None,
                exit: 0,
            }
        } else {
            Output {
                text: report::draft_text(&draft, &spans, &request.styler),
                note,
                exit: 0,
            }
        })
    })
}

pub(crate) fn run_add(args: Vec<OsString>) -> i32 {
    run(ADD, build_cli_add(), args, |request, matches| {
        let config = config::load_task_templates_config(&request.config)?;
        warn(ADD, request, &config);
        let addition = add(
            &request.bob_dir,
            request.today,
            chosen_template(matches, &config)?,
            into(matches),
            matches.get_flag("dry-run"),
        )?;
        let text = if request.is_json {
            to_json(&AddJson::new(request.shelf(&config), &addition))
        } else {
            for warning in &addition.warnings {
                eprintln!("{ADD}: warning: {warning}");
            }
            report::add_text(&addition, &request.styler)
        };
        Ok(Output {
            text,
            note: None,
            exit: 0,
        })
    })
}

/// The template that the ID on the command line names.
fn chosen_template<'a>(
    matches: &ArgMatches,
    config: &'a TaskTemplatesConfig,
) -> Result<&'a TaskTemplate, Failure> {
    let id = matches
        .get_one::<String>("template")
        .map(String::as_str)
        .unwrap_or_default();
    config
        .templates
        .iter()
        .find(|template| template.id == id)
        .ok_or_else(|| unknown_template(id, config))
}

fn into(matches: &ArgMatches) -> Option<&str> {
    matches.get_one::<String>("into").map(String::as_str)
}

fn plan_all(
    request: &Request,
    config: &TaskTemplatesConfig,
) -> Vec<TemplatePlan> {
    if config.templates.is_empty() {
        return Vec::new();
    }
    let mut planner = Planner::new(&request.bob_dir, request.today);
    config
        .templates
        .iter()
        .map(|template| planner.plan(template, None))
        .collect()
}

/// JSON carries the config's warnings itself.
fn warn(command: &str, request: &Request, config: &TaskTemplatesConfig) {
    if !request.is_json {
        for warning in &config.warnings {
            eprintln!("{command}: warning: {warning}");
        }
    }
}

fn unknown_template(id: &str, config: &TaskTemplatesConfig) -> Failure {
    let ids: Vec<&str> =
        config.templates.iter().map(|entry| &*entry.id).collect();
    let known = match ids.as_slice() {
        [] => "the config has no templates".to_owned(),
        ids => format!("the templates are {}", ids.join(", ")),
    };
    Failure::new(
        "template_unknown",
        format!("there is no template {id:?}; {known}"),
        2,
    )
}

fn run(
    name: &'static str,
    mut command: ClapCommand,
    args: Vec<OsString>,
    execute: impl FnOnce(&Request, &ArgMatches) -> Result<Output, Failure>,
) -> i32 {
    let matches = match command
        .try_get_matches_from_mut(iter::once(OsString::from(name)).chain(args))
    {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(name, error),
    };
    let request = Request::from_matches(&matches);
    match execute(&request, &matches) {
        Ok(output) => {
            print_text(&output.text);
            if let Some(note) = output.note {
                eprintln!("{note}");
            }
            output.exit
        }
        Err(failure) => {
            if request.is_json {
                print_text(&to_json(&ErrorJson {
                    ok: false,
                    code: &failure.code,
                    error: &failure.message,
                    problems: &failure.problems,
                }));
            } else {
                eprintln!("{name}: {}", failure.message);
            }
            failure.exit
        }
    }
}

/// A reader that closed the pipe got what it asked for.
fn print_text(text: &str) {
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

fn to_json(value: &impl Serialize) -> String {
    let mut json =
        serde_json::to_string_pretty(value).expect("a report is plain JSON");
    json.push('\n');
    json
}

fn print_clap_error(name: &str, error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!("{name}: failed to print command-line error: {print_error}");
    }
    exit_code
}

pub(crate) fn build_cli_add() -> ClapCommand {
    command(ADD)
        .about("Add the tasks of a template that are missing")
        .long_about(
            "Add the tasks of one template that do not exist yet.\n\n\
             The command captures the draft that `bob templates show` prints, \
             in one write: all of it lands or none does. A task whose block \
             ID exists is left alone, so running the command again adds \
             nothing and still succeeds. Tasks that start an agent are linked \
             in today's note, as in any capture. An agent can't add them.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob templates add week-review\n  \
             bob templates add week-review --dry-run\n  \
             bob templates add walk --into health\n  \
             bob templates add week-review -f json\n\n\
             {DATE_NAMES_HELP}\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  added, also when nothing was missing\n  \
             1  nothing was added: the template or a note does not allow it, \
             or the config can't be read\n  \
             2  usage error, or no such template\n\n\
             See docs/task-templates.md for the rules and the JSON."
        ))
        .arg(into_arg())
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .short('n')
                .action(ArgAction::SetTrue)
                .help("Say what would be added, and write nothing"),
        )
        .arg(template_arg())
}

pub(crate) fn build_cli_list() -> ClapCommand {
    command(LIST)
        .about("List task templates and what each would add today (default)")
        .long_about(
            "List the task templates in the config, with the letter, name and \
             state of each, and every task it stands for.\n\n\
             A template is a named capture draft under `task_templates`. A \
             task whose block ID exists in its note, or in the archive that \
             the note's `done_tasks` property names, is not added again. The \
             command only reads. Bare `bob templates` runs it.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob templates\n  \
             bob templates -f json\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  listed, also when a template has a problem\n  \
             1  the config can't be read\n  \
             2  usage error\n\n\
             See docs/task-templates.md for the rules and the JSON."
        ))
}

pub(crate) fn build_cli_show() -> ClapCommand {
    command(SHOW)
        .about("Print a template as the draft that adds what is missing")
        .long_about(
            "Print one template as an ordinary capture draft, as it would be \
             added now.\n\n\
             Its dates are filled in. Tasks that exist are left out, and a \
             \"starts after\" link to one of them points at the open task, or \
             goes away when that task is finished. `bob capture` accepts the \
             draft unchanged. When every task exists the draft is empty, and \
             a note on stderr says so. The command only reads.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob templates show week-review\n  \
             bob templates show week-review | bob capture --dry-run\n  \
             bob templates show walk --into health\n  \
             bob templates show week-review -f json\n\n\
             {DATE_NAMES_HELP}\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  printed, also when nothing is missing\n  \
             1  the template can't be used, or the config can't be read\n  \
             2  usage error, or no such template\n\n\
             See docs/task-templates.md for the rules and the JSON."
        ))
        .arg(into_arg())
        .arg(template_arg())
}

fn into_arg() -> Arg {
    Arg::new("into")
        .long("into")
        .short('i')
        .value_name("NOTE")
        .help(
            "Note at the top of the vault for tasks that name none; defaults \
             to capture's inbox",
        )
}

fn template_arg() -> Arg {
    Arg::new("template")
        .value_name("ID")
        .required(true)
        .help("The template's `id` in the config")
}

pub(crate) fn build_cli_check() -> ClapCommand {
    command(CHECK)
        .about("Find mistakes in every task template")
        .long_about(
            "Read every task template as it would be used today, and say what \
             is wrong with it.\n\n\
             A template is refused when an item does anything other than \
             create a new task, when a marker would end up in a title, when a \
             link means \"the task before\" (`-`), when an `#agent` task has \
             no home or no block ID, or when a name in braces is no date. A \
             block ID without a date warns, because that task could be added \
             only once, ever. The command only reads.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob templates check\n  \
             bob templates check -f json\n\n\
             {DATE_NAMES_HELP}\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  no mistakes; warnings about a template do not count\n  \
             1  a template is refused, an entry is skipped, or the config \
             can't be read\n  \
             2  usage error\n\n\
             See docs/task-templates.md for the rules and the JSON."
        ))
}

fn command(name: &'static str) -> ClapCommand {
    ClapCommand::new(name)
        .disable_help_flag(true)
        .arg(
            Arg::new("bob-dir")
                .long("bob-dir")
                .short('b')
                .value_name("DIR")
                .value_parser(OsStringValueParser::new())
                .help("Bob vault root; defaults to BOB_DIR or ~/bob"),
        )
        .arg(
            Arg::new("format")
                .long("format")
                .short('f')
                .value_name("FORMAT")
                .value_parser(["human", "json"])
                .default_value("human")
                .help("Output format: human or json"),
        )
        .arg(
            Arg::new("help")
                .long("help")
                .short('h')
                .action(ArgAction::Help)
                .help("Show help"),
        )
}

fn is_json(matches: &ArgMatches) -> bool {
    matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json")
}
