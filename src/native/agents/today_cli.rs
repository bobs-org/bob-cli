//! `bob agents today`: the tasks agents picked up today, and their links in
//! today's note.
//!
//! Contract: `docs/agents.md` § Today links. The rule is in [`super::today`].
//! This side reads the vault, and writes through the snooze shell: vault
//! lock, preimage check, one replan, then `deferred`. It only ever changes
//! today's note.

use std::{
    collections::BTreeSet,
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::NaiveDate;
use clap::{Arg, ArgAction, ArgMatches, Command as ClapCommand};
use serde_json::{json, Value};

use crate::native::{
    agent_tags,
    config::{self, PlanConfig},
    note_tasks::{self, BlockIdLookup, NoteTaskSettings, TaskStatusType},
    snooze::{
        cli::{self as snooze_cli, CliError, ClockNow, Day},
        plan::FilePostimage,
        shell::{self, InputSnapshot, InstallError, LockOutcome},
        state::TaskIdentity,
    },
    style::{display_width, pad_right, terminal_width, truncate, Styler},
    task_locator::{self, TaskLocator},
    vault_links::{LinkResolution, NoteIndex},
    vault_sync::hostname_slug,
};

use super::{
    actor::refuse_agent_actor_saying,
    cli::{
        bob_dir_arg, format_arg, help_arg, open_vault, output_format, parse,
        report_error, OutputFormat, ENVIRONMENT_HELP,
    },
    links::agent_link_spans,
    model::SCHEMA_VERSION,
    note::{parse_note, PICKUP_EVENT},
    requests::{snapshot_title, task_ids},
    store::{AgentsError, AgentsVault},
    today::{
        self, Candidate, DayLink, Outcome, Standing, TodayInput, TodayPlan,
    },
    today_receipt::{self, Recorder},
};

pub(crate) const COMMAND_TODAY: &str = "bob agents today";
const LOCK_TIMEOUT: Duration =
    Duration::from_secs(if cfg!(test) { 0 } else { 10 });
const AGENT_REFUSED: &str =
    "agents cannot add links to today's note · ask Bryan";

/// Build the `bob agents today` command.
pub(crate) fn today_command() -> ClapCommand {
    ClapCommand::new(COMMAND_TODAY)
        .about("Show or link the tasks agents picked up today")
        .long_about(
            "List the tasks that agents picked up today and whether today's \
             note has them. With --write, add the missing Task Links, each \
             under the first open untimed Pomodoro of its type or a new one, \
             never in a running session. Bob links a task at most once a \
             day, so a link you remove stays removed. Only today's note \
             changes. Blocked tasks wait until their agent starts. Agents \
             and hosts in notes.servers cannot use --write. See \
             docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents today\n  \
             bob agents today -w\n  \
             bob agents today -w -t garden:water-beds\n  \
             bob agents today -f json\n\n\
             {ENVIRONMENT_HELP}\n  \
             BOB_DAY_FILE     Daily note override\n  \
             BOB_NOW          Local datetime override for today and the clock\n  \
             BOB_VAULT_SYNC_LOCK_FILE  Maintenance lock; defaults to \
             ${{XDG_RUNTIME_DIR:-/tmp}}/bob_sync.lock\n\n\
             Exit codes:\n  \
             0  listed or linked, nothing to link, deferred, or skipped\n  \
             1  vault I/O failure\n  \
             2  usage error, an agent or server that asked to write, or a \
             TASK that is not an agent task\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("quiet")
                .long("quiet")
                .short('q')
                .action(ArgAction::SetTrue)
                .help("Suppress successful text output"),
        )
        .arg(
            Arg::new("task")
                .long("task")
                .short('t')
                .value_name("LOCATOR")
                .help(
                    "Only this task, picked up or not: note:block-id or \
                     [[note#^block-id]]. It needs #agent or an agent link",
                ),
        )
        .arg(
            Arg::new("write")
                .long("write")
                .short('w')
                .action(ArgAction::SetTrue)
                .help("Add the missing links to today's note"),
        )
}

/// Run `bob agents today`.
pub(crate) fn run_today(args: Vec<OsString>) -> i32 {
    let matches = match parse(today_command(), COMMAND_TODAY, args) {
        Ok(matches) => matches,
        Err(code) => return code,
    };
    let format = output_format(&matches);
    let report = Request::of(&matches).and_then(|request| {
        if matches.get_flag("write") {
            write(&request)
        } else {
            list(&request)
        }
    });
    match report {
        Ok(report) => {
            if format == OutputFormat::Json {
                println!("{}", report.json());
            } else if !matches.get_flag("quiet") {
                print!("{}", report.human(&Styler::detect()));
            }
            0
        }
        Err(error) => report_error(COMMAND_TODAY, format, None, &error),
    }
}

struct Request {
    vault: AgentsVault,
    task: Option<String>,
}

impl Request {
    fn of(matches: &ArgMatches) -> Result<Self, AgentsError> {
        let vault = open_vault(matches)?;
        // Nobody should meet half of a write that a crash cut short.
        vault.settle_for(COMMAND_TODAY)?;
        Ok(Self {
            vault,
            task: matches.get_one::<String>("task").cloned(),
        })
    }

    fn recorder(&self) -> Recorder {
        match self.task {
            Some(_) => Recorder::Task,
            None => Recorder::Pickup,
        }
    }
}

impl From<CliError> for AgentsError {
    fn from(error: CliError) -> Self {
        Self {
            code: error.kind,
            message: error.message,
            exit_code: error.code,
        }
    }
}

// ------------------------------------------------------------- the vault

/// An agent that took its task today.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pickup {
    /// `HH:MM` in Bob's day zone.
    at: String,
    stem: String,
}

/// One task, with the agents that took it today.
struct Row {
    link: DayLink,
    title: Option<String>,
    pickups: Vec<Pickup>,
}

/// Everything one look at the vault found, and the plan for it.
struct Reading {
    snapshot: InputSnapshot,
    now: ClockNow,
    day: Day,
    config: PlanConfig,
    /// The receipt as it was.
    had: BTreeSet<TaskIdentity>,
    plan: TodayPlan,
    rows: Vec<Row>,
    warnings: Vec<String>,
}

impl Reading {
    fn take(
        request: &Request,
        snapshot: InputSnapshot,
    ) -> Result<Self, AgentsError> {
        let root = request.vault.root.as_path();
        let now = snooze_cli::clock_now()?;
        let day = snooze_cli::day(root, &snapshot, &now)?;
        let today = now.clock.date;
        let config = snooze_cli::load_plan_config()?;
        let settings = note_tasks::read_settings(root);
        let index = snapshot.note_index();
        let mut warnings = Vec::new();
        let mut found = pickups_on(
            today,
            &snapshot,
            &request.vault.folder,
            &index,
            &mut warnings,
        );
        if let Some(locator) = &request.task {
            let task = agent_task(
                &snapshot,
                locator,
                &settings,
                &request.vault.folder,
            )?;
            let pickups = found
                .into_iter()
                .find(|(identity, _)| *identity == task)
                .map(|(_, pickups)| pickups)
                .unwrap_or_default();
            found = vec![(task, pickups)];
        }

        let agent_prefix = format!("{}/", request.vault.folder);
        let (tasks, titles): (Vec<_>, Vec<_>) = found
            .iter()
            .map(|(identity, _)| {
                candidate(
                    root,
                    &snapshot,
                    &day.relative,
                    today,
                    identity,
                    &settings,
                    &config,
                    &agent_prefix,
                )
            })
            .unzip();
        let had = today_receipt::had(root, today);
        let plan = today::plan(&TodayInput {
            day_path: &day.relative,
            day: snapshot.notes.get(&day.relative).map(String::as_str),
            notes: &index,
            exempt: config.exempt(),
            had: &had,
            tasks: &tasks,
        });
        let rows = plan
            .links
            .iter()
            .zip(titles)
            .zip(found)
            .map(|((link, title), (_, pickups))| Row {
                link: link.clone(),
                title,
                pickups,
            })
            .collect();
        Ok(Self {
            snapshot,
            now,
            day,
            config,
            had,
            plan,
            rows,
            warnings,
        })
    }

    /// Refuse a `BOB_DAY_FILE` that names another day.
    fn check_day(self) -> Result<Self, AgentsError> {
        if self.day.date == self.now.clock.date {
            return Ok(self);
        }
        Err(AgentsError::refused(
            "not_today",
            format!("{} is not today's note", self.day.relative.display()),
        ))
    }

    /// Today's note with its new links, when there are any.
    fn new_day(&self) -> Option<&str> {
        let day = self.plan.day.as_deref()?;
        (day != self.day.contents).then_some(day)
    }

    fn has_work(&self) -> bool {
        self.new_day().is_some()
            || self
                .plan
                .had()
                .any(|link| !self.had.contains(&link.identity))
    }

    fn report(self, root: &Path, end: End) -> Report {
        let count = |contents: &str| {
            snooze_cli::ledger_count(
                root,
                &self.day.relative,
                contents,
                &self.config,
            )
        };
        let before = count(&self.day.contents);
        let is_postponed = matches!(end, End::Deferred(_));
        let after = match self.new_day() {
            Some(day) if !is_postponed => count(day),
            _ => before,
        };
        let cap = self.config.max_links as usize;
        let mut rows = self.rows;
        let mut warnings = self.warnings;
        if let End::Deferred(reason) = end {
            for row in &mut rows {
                if row.link.outcome == Outcome::Linked {
                    row.link = row.link.deferred(reason);
                }
            }
        }
        if after > cap && after > before {
            warnings.push(format!(
                "today's plan has {after} links, over the limit of {cap}"
            ));
        }
        let waits_for = |reason: &str| {
            rows.iter().any(|row| row.link.reason == Some(reason))
        };
        if waits_for("multiple_open_timed") {
            warnings.push(
                "today's note has more than one running Pomodoro; close one \
                 so Bob can add a Pomodoro"
                    .to_owned(),
            );
        }
        let (status, reason) = match end {
            End::Planned => ("planned", None),
            End::Skipped(reason) => ("skipped", Some(reason)),
            End::Deferred(reason) => ("deferred", Some(reason)),
            End::Written => {
                let is_linked =
                    rows.iter().any(|row| row.link.outcome == Outcome::Linked);
                let waits = rows.iter().find_map(|row| row.link.reason);
                match waits {
                    _ if is_linked => ("linked", None),
                    Some(reason) => ("deferred", Some(reason)),
                    None => ("nothing_to_link", None),
                }
            }
        };
        Report {
            date: self.now.clock.date,
            now: self.now.rfc3339,
            daily_file: self.day.relative,
            status,
            reason,
            rows,
            links_before: before,
            links: after,
            cap,
            warnings,
        }
    }
}

/// How a run ended.
#[derive(Clone, Copy)]
enum End {
    /// It only looked.
    Planned,
    Written,
    /// Why this host leaves the note alone.
    Skipped(&'static str),
    /// Why the write has to wait for the next run.
    Deferred(&'static str),
}

fn snapshot_of(root: &Path) -> Result<InputSnapshot, AgentsError> {
    InputSnapshot::read(root).map_err(|error| {
        AgentsError::io("io_error", format!("read vault snapshot: {error}"))
    })
}

/// The day's tasks in the order agents took them, each once.
fn pickups_on(
    today: NaiveDate,
    snapshot: &InputSnapshot,
    folder: &str,
    index: &NoteIndex,
    warnings: &mut Vec<String>,
) -> Vec<(TaskIdentity, Vec<Pickup>)> {
    let today = today.to_string();
    let mut found = Vec::new();
    for (path, contents) in &snapshot.notes {
        let is_dated = contents.contains(PICKUP_EVENT)
            && contents.contains(&format!("*{today} "));
        if !is_dated || !is_agent_note(path, folder) {
            continue;
        }
        let note = match parse_note(contents) {
            Ok(parsed) => parsed.note,
            Err(damage) => {
                warnings.push(format!("{}: {}", path.display(), damage.reason));
                continue;
            }
        };
        let Some(at) = note
            .timeline
            .iter()
            .filter(|entry| entry.is_pickup())
            .filter_map(|entry| entry.at()?.strip_prefix(&today))
            .map(str::trim_start)
            .next()
        else {
            continue;
        };
        let task = note.facts.task.as_deref().and_then(TaskLocator::parse).map(
            |locator| TaskIdentity {
                route: match index.resolve_detailed(Some(path), &locator.note) {
                    LinkResolution::Found(route) => route,
                    LinkResolution::Ambiguous | LinkResolution::Missing => {
                        PathBuf::from(format!("{}.md", locator.note))
                    }
                },
                block_id: locator.block_id,
            },
        );
        let Some(task) = task else {
            warnings.push(format!("{}: it names no task", path.display()));
            continue;
        };
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        found.push((
            Pickup {
                at: at.to_owned(),
                stem,
            },
            task,
        ));
    }
    found.sort_by(|(left, _), (right, _)| {
        (&left.at, &left.stem).cmp(&(&right.at, &right.stem))
    });
    let mut tasks: Vec<(TaskIdentity, Vec<Pickup>)> = Vec::new();
    for (pickup, task) in found {
        match tasks.iter_mut().find(|(known, _)| *known == task) {
            Some((_, pickups)) => pickups.push(pickup),
            None => tasks.push((task, vec![pickup])),
        }
    }
    tasks
}

/// `<folder>/<YYYY>/<stem>.md`.
fn is_agent_note(path: &Path, folder: &str) -> bool {
    path.strip_prefix(folder).is_ok_and(|rest| {
        let year = rest.parent().and_then(Path::to_str).unwrap_or_default();
        year.len() == 4 && year.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// The one task somebody named, which has to be an agent's.
fn agent_task(
    snapshot: &InputSnapshot,
    locator: &str,
    settings: &NoteTaskSettings,
    folder: &str,
) -> Result<TaskIdentity, AgentsError> {
    let found = task_locator::resolve_task(&snapshot.notes, locator, settings)
        .map_err(|error| AgentsError::refused(error.code, error.message))?;
    let line = snapshot
        .notes
        .get(&found.path)
        .and_then(|contents| contents.lines().nth(found.task.line_index))
        .unwrap_or_default();
    if agent_tags::line_tag_spans(line).is_empty()
        && agent_link_spans(line, folder).is_empty()
    {
        return Err(AgentsError::refused(
            "not_agent_task",
            format!("`{locator}` has neither #agent nor an agent link"),
        ));
    }
    Ok(TaskIdentity {
        route: found.path,
        block_id: found.task.block_id.unwrap_or_default(),
    })
}

/// What the planner needs to know about one task, and its title.
fn candidate(
    root: &Path,
    snapshot: &InputSnapshot,
    day_path: &Path,
    today: NaiveDate,
    identity: &TaskIdentity,
    settings: &NoteTaskSettings,
    config: &PlanConfig,
    agent_prefix: &str,
) -> (Candidate, Option<String>) {
    let missing = Candidate {
        identity: identity.clone(),
        standing: Standing::Missing,
        link_text: String::new(),
        type_key: None,
        type_name: None,
    };
    let Some(contents) = snapshot.notes.get(&identity.route) else {
        return (missing, None);
    };
    let scan = note_tasks::scan(contents, settings);
    let BlockIdLookup::Found(task) = scan.by_block_id(&identity.block_id)
    else {
        return (missing, None);
    };
    if task.status_type == TaskStatusType::NonTask {
        return (missing, None);
    }
    let fact = snooze_cli::resolve_fact(
        root,
        contents,
        &identity.route,
        day_path,
        identity,
        task,
        settings,
        config,
    );
    let line = contents.lines().nth(task.line_index).unwrap_or_default();
    let standing = Standing::of(
        fact.state.status,
        line,
        &identity.block_id,
        today,
        |id| {
            snapshot.notes.values().any(|note| {
                note.contains(id)
                    && task_ids(note, settings, None)
                        .iter()
                        .any(|(known, open)| known == id && *open)
            })
        },
    );
    let candidate = Candidate {
        identity: identity.clone(),
        standing,
        link_text: fact.link_text,
        type_key: fact.type_key,
        type_name: fact.type_name,
    };
    (
        candidate,
        Some(snapshot_title(&task.description, agent_prefix)),
    )
}

// ---------------------------------------------------------- list and write

/// Only look. The notes are read with every queued change in them.
fn list(request: &Request) -> Result<Report, AgentsError> {
    let root = request.vault.root.as_path();
    let mut snapshot = snapshot_of(root)?;
    let queued = request.vault.clone().with_queue()?;
    for (path, contents) in queued.notes().changed() {
        snapshot
            .notes
            .insert(PathBuf::from(path), contents.to_owned());
    }
    let reading = Reading::take(request, snapshot)?.check_day()?;
    Ok(reading.report(root, End::Planned))
}

fn write(request: &Request) -> Result<Report, AgentsError> {
    refuse_agent_actor_saying(AGENT_REFUSED)?;
    refuse_server()?;
    let root = request.vault.root.as_path();
    let is_explicit = request.task.is_some();
    let initial = Reading::take(request, snapshot_of(root)?)?.check_day()?;
    if let Some(reason) = snooze_cli::automatic_sweep_skip_reason(is_explicit)?
    {
        return Ok(initial.report(root, End::Skipped(reason)));
    }
    if !initial.has_work() {
        return Ok(initial.report(root, End::Written));
    }

    let _lock = match shell::acquire(LOCK_TIMEOUT) {
        Ok(lock) => lock,
        Err(LockOutcome::Deferred) => {
            return Ok(initial.report(root, End::Deferred("lock_busy")));
        }
        Err(LockOutcome::Failed(message)) => {
            return Err(AgentsError::io("io_error", message));
        }
    };
    let mut is_retry = false;
    loop {
        let fresh = Reading::take(request, snapshot_of(root)?)?;
        if fresh.now.clock.date != initial.now.clock.date
            || fresh.day.absolute != initial.day.absolute
        {
            return Ok(initial.report(root, End::Deferred("day_changed")));
        }
        let files: Vec<FilePostimage> = fresh
            .new_day()
            .map(|contents| FilePostimage {
                path: fresh.day.relative.clone(),
                contents: contents.to_owned(),
            })
            .into_iter()
            .collect();
        match shell::install(root, &files, &fresh.snapshot) {
            Ok(()) => return Ok(finish(request, fresh)),
            Err(InstallError::Changed) if !is_retry => is_retry = true,
            Err(InstallError::Changed) => {
                return Ok(fresh.report(root, End::Deferred("note_changed")));
            }
            Err(InstallError::Failed(message)) => {
                return Err(AgentsError::io("io_error", message));
            }
        }
    }
}

#[cfg(test)]
pub(super) fn write_for_test(
    root: PathBuf,
    task: &str,
) -> Result<Value, AgentsError> {
    let request = Request {
        vault: AgentsVault::open(root)?,
        task: Some(task.to_owned()),
    };
    write(&request).map(|report| report.json())
}

/// The note is written. Remember what it has.
fn finish(request: &Request, mut reading: Reading) -> Report {
    let root = request.vault.root.as_path();
    let recorded = today_receipt::record(
        root,
        reading.now.clock.date,
        &reading.now.rfc3339,
        request.recorder(),
        reading.plan.had().map(|link| &link.identity),
    );
    if let Err(error) = recorded {
        reading.warnings.push(format!(
            "could not write {}: {error}; a link you remove today may come back",
            today_receipt::path().display()
        ));
    }
    reading.report(root, End::Written)
}

/// A server's changes to notes go through the queue, which has no such one.
fn refuse_server() -> Result<(), AgentsError> {
    let host = hostname_slug();
    let servers = config::load_notes_config(&config::config_path())
        .map_err(|error| {
            AgentsError::refused("config_invalid", error.to_string())
        })?
        .servers;
    if servers.contains(&host) {
        return Err(AgentsError::refused(
            "server_host",
            format!(
                "{host} is listed in notes.servers, so it leaves today's \
                 note to the machine you edit notes on; run this there"
            ),
        ));
    }
    Ok(())
}

// --------------------------------------------------------------- reports

struct Report {
    date: NaiveDate,
    now: String,
    daily_file: PathBuf,
    status: &'static str,
    /// Why the run was skipped or deferred.
    reason: Option<&'static str>,
    rows: Vec<Row>,
    links_before: usize,
    links: usize,
    cap: usize,
    warnings: Vec<String>,
}

fn locator(identity: &TaskIdentity) -> String {
    format!(
        "{}:{}",
        snooze_cli::route_target(&identity.route),
        identity.block_id
    )
}

impl Report {
    fn text_of(&self, link: &DayLink) -> Option<String> {
        link.text(self.status == "linked")
    }

    fn json(&self) -> Value {
        let tasks: Vec<Value> = self
            .rows
            .iter()
            .map(|row| {
                let link = &row.link;
                let agents: Vec<Value> = row
                    .pickups
                    .iter()
                    .map(|pickup| {
                        json!({
                            "stem": pickup.stem,
                            "picked_up_at": pickup.at,
                        })
                    })
                    .collect();
                json!({
                    "task": locator(&link.identity),
                    "route": link.identity.route,
                    "block_id": link.identity.block_id,
                    "title": row.title,
                    "outcome": link.outcome.as_str(),
                    "reason": link.reason,
                    "pomodoro": link.pomodoro,
                    "created": link.created,
                    "snoozed_until": link.snoozed_until,
                    "text": self.text_of(link),
                    "agents": agents,
                })
            })
            .collect();
        json!({
            "ok": true,
            "schema_version": SCHEMA_VERSION,
            "date": self.date.to_string(),
            "now": self.now,
            "daily_file": self.daily_file,
            "status": self.status,
            "reason": self.reason,
            "tasks": tasks,
            "plan": {
                "before": self.links_before,
                "count": self.links,
                "cap": self.cap,
                "over": self.links > self.cap,
            },
            "warnings": self.warnings,
        })
    }

    fn human(&self, styler: &Styler) -> String {
        let mut out = String::new();
        if self.rows.is_empty() {
            out.push_str("No agent has picked up a task today.\n");
        }
        let titles: Vec<String> = self
            .rows
            .iter()
            .map(|row| match &row.title {
                Some(title) => title.clone(),
                None => locator(&row.link.identity),
            })
            .collect();
        let notes: Vec<String> = self
            .rows
            .iter()
            .map(|row| self.note_of(&row.link))
            .collect();
        let note_width = notes
            .iter()
            .map(|note| display_width(note))
            .max()
            .unwrap_or(0);
        let title_width = titles
            .iter()
            .map(|title| display_width(title))
            .max()
            .unwrap_or(0)
            .min(terminal_width().saturating_sub(note_width + 11).max(24));
        for ((row, title), note) in self.rows.iter().zip(&titles).zip(&notes) {
            let at = row.pickups.first().map_or("", |pickup| &pickup.at);
            let note = match row.link.outcome {
                Outcome::Linked => styler.green(note),
                Outcome::Present => styler.cyan(note),
                Outcome::Blocked | Outcome::Deferred => styler.yellow(note),
                Outcome::Settled | Outcome::Closed | Outcome::Missing => {
                    styler.dim(note)
                }
            };
            out.push_str(&format!(
                "  {}  {}  {note}\n",
                styler.dim(&pad_right(at, 5)),
                pad_right(&truncate(title, title_width), title_width),
            ));
        }
        if self.links != self.links_before {
            let plan = format!(
                "plan {} → {} of {}",
                self.links_before, self.links, self.cap
            );
            let plan = if self.links > self.cap {
                styler.yellow(&plan)
            } else {
                styler.dim(&plan)
            };
            out.push_str(&format!("\n  {plan}\n"));
        }
        if let Some(line) = self.closing_line() {
            out.push_str(&format!("\n{}\n", styler.dim(&line)));
        }
        for warning in &self.warnings {
            out.push_str(&format!("{}: {warning}\n", styler.warning_prefix()));
        }
        out
    }

    /// The shared text, or why there is none.
    fn note_of(&self, link: &DayLink) -> String {
        self.text_of(link).unwrap_or_else(|| {
            match link.outcome {
                Outcome::Settled => "you took its link out today",
                Outcome::Closed => "already closed",
                _ => "task not found",
            }
            .to_owned()
        })
    }

    fn closing_line(&self) -> Option<String> {
        let to_link = self
            .rows
            .iter()
            .filter(|row| row.link.outcome == Outcome::Linked)
            .count();
        let line = match (self.status, self.reason) {
            ("planned", _) if to_link > 0 => {
                let links = if to_link == 1 { "link" } else { "links" };
                return Some(format!(
                    "Add {to_link} {links} with: {COMMAND_TODAY} -w"
                ));
            }
            ("skipped", Some("zone_unconfigured")) => {
                "Nothing written: set timezone in Bob's config."
            }
            ("skipped", _) => {
                "Nothing written: another host is the writer of today's note."
            }
            ("deferred", Some("lock_busy")) => {
                "Nothing written: another Bob command holds the vault. Try again."
            }
            ("deferred", Some("note_changed" | "day_changed")) => {
                "Nothing written: the vault kept changing. Try again."
            }
            _ => return None,
        };
        Some(line.to_owned())
    }
}
