//! `bob gkeep list`: the Keep/vault reconciliation view (default subcommand).
//!
//! Two sections side by side: the Keep inbox (each note as `new`,
//! `pending`, `revised`, a skip, or how far its agent has got) and the open
//! tasks in the target note, plus a footer naming the next command.
//! `-s vault` reads no config and makes no adapter call, so it stays fast
//! enough for widgets; a Keep failure still prints the vault section and
//! exits 1.

use std::{collections::BTreeMap, fs, path::PathBuf, sync::LazyLock};

use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::{json, Value};

use super::{
    adapter::{AdapterClient, Credentials},
    cli::ListSource,
    config::{GkeepConfig, DEFAULT_TARGET},
    images::copy_count,
    ledger::{Journal, Ledger, VaultTask},
    model::{KeepNote, KeepNoteKind},
    plan::{NoteState, Plan, PlanAction, PlanOptions, PlannedNote},
    render::{display_title, note_counts},
    route::{NoteRoute, Routes},
    stage::{AgentTask, Progress, Reading, Stages},
    stage_report,
    ui::{format_age, report_error, warn},
};
use super::{GkeepError, ListArgs};
use crate::native::url_routing::library_verdicts;
use crate::native::{
    env as bob_env, note_tasks,
    style::{self, Styler},
};

/// Run the `list` subcommand (or the default top-level command).
pub(crate) fn run(args: &ListArgs) -> i32 {
    let bob_dir = args.bob_dir();
    let show_keep = args.source != ListSource::Vault;
    let show_vault = args.source != ListSource::Keep;
    let styler = Styler::detect();

    // The target name prefers the configured target, but `-s vault`
    // must work with no gkeep config at all, so a failed resolve falls
    // back to the default instead of exiting.
    let config = GkeepConfig::resolve(None);
    let target_rel = config
        .as_ref()
        .map(|config| config.target().to_string())
        .unwrap_or_else(|_| DEFAULT_TARGET.to_string());
    let config = match (show_keep, config) {
        (true, Ok(config)) => Some(config),
        (true, Err(error)) => {
            return report_error("list", &error, args.error_format());
        }
        (false, _) => None,
    };

    let vault = match read_vault(&bob_dir, &target_rel, args.all) {
        Ok(vault) => vault,
        Err(error) => {
            return report_error("list", &error, args.error_format());
        }
    };

    if !show_keep {
        if args.format.is_json() {
            print_json(args, &vault, None, None);
        } else {
            print_vault_table(&vault, None, args.all, &styler);
        }
        return 0;
    }
    let config = config.expect("config resolves when Keep is shown");

    let (token, _) = match config.read_token() {
        Ok(token) => token,
        Err(error) => {
            return report_error("list", &error, args.error_format());
        }
    };
    let client = match AdapterClient::resolve(&config) {
        Ok(client) => client,
        Err(error) => {
            return report_error("list", &error, args.error_format());
        }
    };
    let spinner_label = if args.format.is_json() {
        None
    } else {
        Some("Syncing Google Keep")
    };
    let credentials = Credentials::from_config(&config, &token);
    let started_at = super::ui::now_utc();
    let notes = match client.snapshot(&credentials, args.all, spinner_label) {
        Ok(notes) => notes,
        Err(error) => {
            super::status_cache::StatusCache::record_failure(
                &config,
                &error,
                Some(&credentials),
                started_at,
            );
            return print_keep_failure(args, &vault, &error);
        }
    };

    // Archived notes are listed only with `--all`, even if the adapter
    // returns them without being asked.
    let visible: Vec<KeepNote> = notes
        .into_iter()
        .filter(|note| args.all || !note.archived)
        .collect();
    // URL-only notes show a 🔗 ref hint; a config error warns and
    // lists without hints instead of failing.
    let routing = match super::plan::load_gkeep_routing(false) {
        Ok(routing) => routing,
        Err(error) => {
            warn(&format!("URL routing is off: {error:?}"));
            None
        }
    };
    let reading = Reading::of(
        &bob_dir,
        &visible,
        &vault.ledger,
        &vault.journal,
        &vault.store_files,
        &PlanOptions {
            routing,
            sync: config.sync(),
            ..PlanOptions::default()
        },
    );
    let Reading {
        plan,
        routes,
        stages,
    } = match reading {
        Ok(reading) => reading,
        Err(error) => {
            return report_error("list", &error, args.error_format());
        }
    };
    let fetched_at = super::ui::now_utc()
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let keep = KeepView {
        account: config.email().to_string(),
        fetched_at,
        plan,
        marks: config.marks(),
        now: started_at,
    };
    super::status_cache::StatusCache::record_observation(
        &config,
        super::status_cache::Observation::from_default_plan(
            &keep.plan, started_at, "list",
        ),
    );
    let hints = KeepHints {
        refs: ref_hint_map(&bob_dir, &keep.plan, &routes),
        routes,
        stages,
    };

    if args.format.is_json() {
        print_json(args, &vault, Some((&keep, &hints)), None);
    } else {
        print_keep_table(&keep, &hints, &styler);
        if show_vault {
            println!();
            print_vault_table(&vault, Some(&keep.plan), args.all, &styler);
        }
        println!();
        println!("{}", footer(&keep.plan));
    }
    0
}

/// The fetched Keep side: the account, the fetch time, and the plan.
struct KeepView {
    account: String,
    fetched_at: String,
    plan: Plan,
    /// Whether a sync marks titles.
    marks: bool,
    now: DateTime<Utc>,
}

/// Offline verdicts for notes a pull would clip: note id to
/// `(url, display, verdict, resolved parent or None when a future
/// interactive pull will choose)`. Listing never prompts; resolution is
/// offline vault reads only.
type RefHints =
    BTreeMap<String, (String, String, String, Option<String>, bool)>;

/// Everything the Keep section says beyond the plan.
struct KeepHints {
    refs: RefHints,
    routes: Routes,
    stages: Stages,
}

impl KeepHints {
    /// Where the tags of a note send it, if it still has to go anywhere.
    fn route(&self, planned: &PlannedNote) -> Option<&NoteRoute> {
        planned
            .is_unfiled()
            .then(|| self.routes.of(&planned.note.id))
    }
}

/// Offline library verdicts plus the planned parent for every `CreateRef`
/// note in one scan.
fn ref_hint_map(
    bob_dir: &std::path::Path,
    plan: &Plan,
    routes: &Routes,
) -> RefHints {
    let targets: Vec<&super::plan::PlannedNote> = plan
        .notes
        .iter()
        .filter(|planned| {
            matches!(planned.action, PlanAction::CreateRef)
                && planned.ref_intent.is_some()
        })
        .collect();
    if targets.is_empty() {
        return BTreeMap::new();
    }
    let intents: Vec<&crate::native::url_routing::UrlIntent> = targets
        .iter()
        .filter_map(|planned| {
            planned.ref_intent.as_ref().map(|intent| &intent.intent)
        })
        .collect();
    let verdicts = library_verdicts(bob_dir, &intents);
    targets
        .iter()
        .zip(verdicts)
        .map(|(planned, verdict)| {
            let intent = planned.ref_intent.as_ref().expect("filtered intent");
            // A resolved `#+name` or note route names the parent; otherwise
            // a future interactive pull will choose (defaulting to the
            // inbox). Listing itself never prompts.
            let parent = match routes.of(&planned.note.id) {
                NoteRoute::To(to) => Some(to.parent.route.clone()),
                _ => planned.ref_route.as_deref().and_then(|token| {
                    crate::native::parent_notes::resolve_parent(bob_dir, token)
                        .ok()
                        .map(|resolved| resolved.route)
                }),
            };
            (
                planned.note.id.clone(),
                (
                    intent.cleaned.clone(),
                    intent.display.clone(),
                    verdict.verdict.as_str().to_string(),
                    parent,
                    intent.listen,
                ),
            )
        })
        .collect()
}

/// The vault side: target tasks plus the ledger, import store, and
/// journal behind them.
struct VaultData {
    target_rel: String,
    target_path: PathBuf,
    tasks: Vec<VaultTask>,
    ledger: Ledger,
    store_files: Vec<(PathBuf, super::imports::TransactionFile)>,
    journal: Journal,
    missing_target: bool,
}

/// Scan the ledger, vault import store, and journal, warn about
/// integrity issues, and read the target note's tasks (open only, unless
/// `--all`). Read-only: never creates the store directory, writes
/// receipts, takes mutation locks, or cleans old markers. An unresolved
/// transaction is explained, never presented as safely archived.
fn read_vault(
    bob_dir: &std::path::Path,
    target_rel: &str,
    show_all: bool,
) -> Result<VaultData, GkeepError> {
    use super::ledger::read_target_tasks_with_imports;
    let ledger = Ledger::scan(bob_dir).map_err(|error| {
        GkeepError::setup("vault", format!("scan the vault: {error}"))
    })?;
    let store_files = super::imports::read_all(bob_dir).map_err(|error| {
        GkeepError::setup(
            "vault",
            format!("read the gkeep import store: {error}"),
        )
    })?;
    if !super::imports::unfinished(&store_files).is_empty() {
        warn(
            "unresolved gkeep import transaction(s) present; a real pull recovers them (list changes nothing)",
        );
    }
    let journal_path = bob_env::bob_cli_state_dir()
        .join("gkeep")
        .join("journal.jsonl");
    let journal = Journal::read(&journal_path).map_err(|error| {
        GkeepError::setup("vault", format!("read the journal: {error}"))
    })?;
    if journal.skipped > 0 {
        warn(&format!(
            "skipped {} corrupt journal lines in {}",
            journal.skipped,
            journal_path.display()
        ));
    }
    for group in ledger.duplicates() {
        warn(&format!(
            "duplicate gkeep marker {}:{} at {}",
            group.id,
            group.fp,
            group.locations.join(", ")
        ));
    }
    let target_path = bob_dir.join(target_rel);
    let (contents, missing_target) = match fs::read_to_string(&target_path) {
        Ok(contents) => (contents, false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (String::new(), true)
        }
        Err(_) => (String::new(), false),
    };
    let settings = note_tasks::read_settings(bob_dir);
    let mut tasks =
        read_target_tasks_with_imports(&contents, &settings, &store_files);
    if !show_all {
        tasks.retain(|task| super::ledger::is_open_status(task.status_symbol));
    }
    // Vault rows oldest first: by `created`, then line. Rows without
    // `created` go last, in file order.
    tasks.sort_by(|a, b| match (a.created, b.created) {
        (Some(da), Some(db)) => (da, a.line).cmp(&(db, b.line)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.line.cmp(&b.line),
    });
    Ok(VaultData {
        target_rel: target_rel.to_string(),
        target_path,
        tasks,
        ledger,
        store_files,
        journal,
        missing_target,
    })
}

/// A Keep failure still prints the vault section (unless `-s keep`),
/// with the red error and hint in the Keep section. Always exits 1.
fn print_keep_failure(
    args: &ListArgs,
    vault: &VaultData,
    error: &GkeepError,
) -> i32 {
    if args.format.is_json() {
        print_json(args, vault, None, Some(error));
        return 1;
    }
    let styler = Styler::detect();
    println!("{}", styler.cyan("Google Keep"));
    println!();
    println!("  {}: {}", styler.red("error"), error.message());
    if let Some(hint) = error.hint() {
        println!("{}", styler.dim(&format!("  hint: {hint}")));
    }
    if args.source != ListSource::Keep {
        println!();
        print_vault_table(vault, None, args.all, &styler);
    }
    1
}

/// The Keep section: one row per planned note, oldest first.
fn print_keep_table(keep: &KeepView, hints: &KeepHints, styler: &Styler) {
    let rows: Vec<KeepRow> = keep
        .plan
        .notes
        .iter()
        .map(|planned| {
            let parent = hints
                .refs
                .get(&planned.note.id)
                .map(|(_, _, _, parent, _)| parent.clone());
            KeepRow::new(planned, parent, hints, keep.now)
        })
        .collect();
    let inbox = rows
        .iter()
        .filter(|row| row.state != NoteState::Archived)
        .count();
    let archived = rows.len() - inbox;
    let mut title = format!("Google Keep · {inbox} in inbox");
    if archived > 0 {
        title.push_str(&format!(" · {archived} archived"));
    }
    title.push_str(&format!(" · {}", keep.account));
    println!("{}", styler.cyan(&title));
    println!();
    if rows.is_empty() {
        println!("{}", styler.dim("  Keep inbox is empty ✓"));
        return;
    }

    let ref_width = 7;
    let age_width = rows
        .iter()
        .map(|row| style::display_width(&row.age))
        .max()
        .unwrap_or(3)
        .max(3);
    let kind_width = rows
        .iter()
        .map(|row| style::display_width(row.kind))
        .max()
        .unwrap_or(4)
        .max(4);
    let state_width = rows
        .iter()
        .map(|row| style::display_width(row.state.as_str()))
        .max()
        .unwrap_or(5)
        .max(5);
    println!(
        "  {}  {}  {}  {}  NOTE",
        style::pad_right("REF", ref_width),
        style::pad_right("AGE", age_width),
        style::pad_right("KIND", kind_width),
        style::pad_right("STATE", state_width),
    );
    let prefix_width =
        2 + ref_width + 2 + age_width + 2 + kind_width + 2 + state_width + 2;
    let available = style::terminal_width().saturating_sub(prefix_width);
    for row in &rows {
        let state_text = style::pad_right(row.state.as_str(), state_width);
        let state = match row.state {
            NoteState::New | NoteState::Launched => styler.green(&state_text),
            NoteState::Waiting | NoteState::Queued => styler.cyan(&state_text),
            NoteState::Pending
            | NoteState::Revised
            | NoteState::Refused
            | NoteState::Problem
            | NoteState::Held => styler.yellow(&state_text),
            NoteState::Withdrawn
            | NoteState::Empty
            | NoteState::Pinned
            | NoteState::Shared
            | NoteState::Archived => styler.dim(&state_text),
        };
        println!(
            "  {}  {}  {}  {state}  {}",
            styler.dim(&style::pad_right(&row.ref_, ref_width)),
            style::pad_right(&row.age, age_width),
            style::pad_right(row.kind, kind_width),
            row.note_cell(available, styler),
        );
    }
    let stuck = keep.plan.stuck(keep.marks, keep.now);
    if let Some(line) = stage_report::overdue(stuck) {
        println!();
        println!("  {}", styler.yellow(&line));
    }
}

/// One Keep table row, precomputed for width layout.
struct KeepRow {
    ref_: String,
    age: String,
    kind: &'static str,
    state: NoteState,
    title: String,
    route: RouteCell,
    /// What a narrow terminal shows instead of `route`.
    short_route: Option<RouteCell>,
    hints: String,
}

impl KeepRow {
    fn new(
        planned: &PlannedNote,
        ref_parent: Option<Option<String>>,
        keep_hints: &KeepHints,
        now: DateTime<Utc>,
    ) -> Self {
        let note = &planned.note;
        let route = keep_hints.route(planned);
        let task = keep_hints
            .stages
            .task(&note.id)
            .filter(|_| planned.state.is_with_agent());
        let age = match note.created_local() {
            Some(created) => format_age(now.timestamp(), created.timestamp()),
            None => "—".to_string(),
        };
        let kind = match note.kind {
            KeepNoteKind::Note => "note",
            KeepNoteKind::List => "list",
        };
        let counts = note_counts(note);
        let mut hints = Vec::new();
        hints.extend(match planned.state {
            NoteState::Waiting => Some(stage_report::NOT_TAKEN.to_string()),
            NoteState::Held => Some(stage_report::HELD.to_string()),
            _ if task.is_some() && route.is_some() => {
                Some("edited since".to_string())
            }
            _ => None,
        });
        hints.extend(route.and_then(NoteRoute::hint).map(str::to_string));
        if let Some(parent) = ref_parent {
            if planned.titled_video_candidate {
                let target =
                    parent.unwrap_or_else(|| "asks · gkeep_inbox".to_string());
                hints.push(format!(
                    "Check video title → {target} · otherwise task"
                ));
            } else {
                match parent {
                    Some(route) => hints.push(format!("🔗 ref → {route}")),
                    None => {
                        hints.push("🔗 ref → asks · gkeep_inbox".to_string())
                    }
                }
            }
            if planned
                .ref_intent
                .as_ref()
                .is_some_and(|intent| intent.listen)
            {
                hints.push("🎧 listen".to_string());
            }
        }
        if counts.extra_lines > 0 {
            hints.push(if counts.extra_lines == 1 {
                "+1 line".to_string()
            } else {
                format!("+{} lines", counts.extra_lines)
            });
        }
        let mut boxes = Vec::new();
        if counts.open_items > 0 {
            boxes.push(format!("☐ {}", counts.open_items));
        }
        if counts.checked_items > 0 {
            boxes.push(format!("☑ {}", counts.checked_items));
        }
        if !boxes.is_empty() {
            hints.push(boxes.join(" "));
        }
        let images = copy_count(planned);
        if images > 0 {
            hints.push(format!("🖼 {images}"));
        }
        let staying = note.attachments.len() - images;
        if staying > 0 {
            hints.push(format!("📎 {staying}"));
        }
        Self {
            ref_: planned.ref_.clone(),
            age,
            kind,
            state: planned.state,
            title: display_title(note),
            route: match (task, route) {
                (Some(task), _) => RouteCell::of_task(task, now, true),
                (None, Some(route)) => RouteCell::new(route),
                (None, None) => RouteCell::None,
            },
            short_route: task.map(|task| RouteCell::of_task(task, now, false)),
            hints: if hints.is_empty() {
                String::new()
            } else {
                format!("  {}", hints.join("  "))
            },
        }
    }

    /// The NOTE cell: the title, where the note goes, then dim hints. A
    /// narrow terminal shortens the title before it hides the destination, but
    /// an agent's task goes before the title does.
    fn note_cell(&self, available: usize, styler: &Styler) -> String {
        let fits = |cell: &RouteCell| {
            style::display_width(&self.title)
                + style::display_width(cell.text())
                <= available
        };
        let cell = match &self.short_route {
            Some(short) if !fits(&self.route) => short,
            _ => &self.route,
        };
        let route = cell.text();
        let plain = format!("{}{route}{}", self.title, self.hints);
        if style::display_width(&plain) <= available {
            return format!(
                "{}{}{}",
                self.title,
                cell.paint(styler),
                styler.dim(&self.hints)
            );
        }
        let room = available.saturating_sub(style::display_width(route));
        if route.is_empty() || room < MIN_TITLE_WIDTH {
            return style::truncate(&plain, available);
        }
        let title = style::truncate(&self.title, room);
        let left = room - style::display_width(&title);
        // Two spaces and an ellipsis say nothing.
        let hints = if left > 3 {
            style::truncate(&self.hints, left)
        } else {
            String::new()
        };
        format!("{title}{}{}", cell.paint(styler), styler.dim(&hints))
    }
}

/// The least of a title worth keeping beside its destination.
const MIN_TITLE_WIDTH: usize = 12;

/// Where a note's tags send it, or what became of its task, as the NOTE cell
/// shows it. The text starts with its own two-space gap.
#[derive(Debug)]
enum RouteCell {
    None,
    To(String),
    Problem(String),
    /// Nothing to do, and nothing to look at.
    Over(String),
}

impl RouteCell {
    fn new(route: &NoteRoute) -> Self {
        match route {
            NoteRoute::Plain { .. } => Self::None,
            NoteRoute::Problem(problem) => {
                Self::Problem(format!("  ⚠️ {}", problem.title))
            }
            NoteRoute::To(to) => {
                let mut text = format!("  → {}", to.parent.label);
                if to.tags.agent {
                    text.push_str("  🤖");
                }
                if let Some(machine) = &to.machine {
                    text.push_str(&format!(" @{machine}"));
                }
                Self::To(text)
            }
        }
    }

    /// The agent and when it started, and then the task `with_link`.
    fn of_task(task: &AgentTask, now: DateTime<Utc>, with_link: bool) -> Self {
        let link = if with_link {
            let link = stage_report::task_link(&task.note, &task.handoff);
            format!(" · {link}")
        } else {
            String::new()
        };
        match &task.progress {
            Progress::Queued => {
                let queued = stage_report::queued(&task.handoff, now);
                Self::To(format!("  ⏳ {queued}{link}"))
            }
            Progress::Launched(launch) => {
                let started = stage_report::started(launch);
                Self::To(format!("  🤖 {started}{link}"))
            }
            Progress::Refused { reason, fix } => {
                let why = stage_report::refused(reason, fix.as_deref());
                Self::Problem(format!("  ⚠️ {why}{link}"))
            }
            Progress::Withdrawn(withdrawal) => {
                Self::Over(format!("  {}{link}", withdrawal.describe().1))
            }
        }
    }

    fn text(&self) -> &str {
        match self {
            Self::None => "",
            Self::To(text) | Self::Problem(text) | Self::Over(text) => text,
        }
    }

    fn paint(&self, styler: &Styler) -> String {
        match self {
            Self::None => String::new(),
            Self::To(text) => styler.cyan(text),
            Self::Problem(text) => styler.yellow(text),
            Self::Over(text) => styler.dim(text),
        }
    }
}

/// The vault section: one row per target-note task, oldest first.
fn print_vault_table(
    vault: &VaultData,
    plan: Option<&Plan>,
    show_all: bool,
    styler: &Styler,
) {
    let active: BTreeMap<&str, NoteState> = plan
        .map(|plan| {
            plan.notes
                .iter()
                .map(|planned| (planned.note.id.as_str(), planned.state))
                .collect()
        })
        .unwrap_or_default();
    let count = vault.tasks.len();
    // `read_vault` already filters to open tasks unless `--all`, so the
    // title counts what is shown.
    let title = format!(
        "{} · {count} {} · {}",
        vault.target_rel,
        if show_all { "tasks" } else { "open" },
        display_path(&vault.target_path),
    );
    println!("{}", styler.cyan(&title));
    println!();
    if vault.tasks.is_empty() {
        if vault.missing_target {
            println!(
                "{}",
                styler.dim(&format!(
                    "  {} not found · create it or set gkeep.target",
                    vault.target_rel
                ))
            );
        } else if show_all {
            println!("{}", styler.dim("  No tasks"));
        } else {
            println!("{}", styler.dim("  No open tasks"));
        }
        return;
    }
    let now = super::ui::now_utc().timestamp();
    let ages: Vec<String> = vault
        .tasks
        .iter()
        .map(|task| vault_age(task, now))
        .collect();
    let age_width = ages
        .iter()
        .map(|age| style::display_width(age))
        .max()
        .unwrap_or(3)
        .max(3);
    println!("  {}  STATUS  TASK", style::pad_right("AGE", age_width));
    let prefix_width = 2 + age_width + 2 + 6 + 2;
    let available = style::terminal_width().saturating_sub(prefix_width);
    for (task, age) in vault.tasks.iter().zip(&ages) {
        let mut hints = Vec::new();
        let mut boxes = Vec::new();
        if task.open_items > 0 {
            boxes.push(format!("☐ {}", task.open_items));
        }
        if task.checked_items > 0 {
            boxes.push(format!("☑ {}", task.checked_items));
        }
        if !boxes.is_empty() {
            hints.push(boxes.join(" "));
        }
        if active
            .get(task.source_id().unwrap_or(""))
            .is_some_and(|state| *state != NoteState::Archived)
        {
            hints.push("↺ still in Keep".to_string());
        }
        let suffix = if hints.is_empty() {
            String::new()
        } else {
            format!("  {}", hints.join("  "))
        };
        let description = if task.source_id().is_some() {
            collapse_keep_source_link(&task.description)
        } else {
            task.description.clone()
        };
        let plain = format!("{}{}", description, suffix);
        let cell = if style::display_width(&plain) <= available {
            format!("{}{}", description, styler.dim(&suffix))
        } else if suffix.is_empty() {
            style::truncate(&description, available)
        } else {
            style::truncate(&plain, available)
        };
        // Pad after painting: the header is 6 wide while `[ ]` is 3.
        let status_plain = format!("[{}]", task.status_symbol);
        let status_cell = format!(
            "{}{}",
            super::ui::paint_status_symbol(styler, task.status_symbol),
            " ".repeat(
                6usize.saturating_sub(style::display_width(&status_plain))
            ),
        );
        println!(
            "  {}  {status_cell}  {cell}",
            style::pad_right(age, age_width),
        );
    }
}

/// Hide the generated Keep URL and tooltip in the compact human table.
/// JSON descriptions retain the ordinary Markdown link.
fn collapse_keep_source_link(description: &str) -> String {
    static KEEP_SOURCE_LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\[💡\]\([^()\s\"<>]+ \"Open in Google Keep\"\)"#)
            .expect("valid generated Keep source-link regex")
    });
    KEEP_SOURCE_LINK.replace_all(description, "💡").into_owned()
}

/// The vault task's age from its `[created::…]` date, else `—`.
fn vault_age(task: &VaultTask, now: i64) -> String {
    match task.created {
        Some(date) => {
            let then = date
                .and_hms_opt(0, 0, 0)
                .map(|start| super::ui::local_naive_to_utc(&start).timestamp())
                .unwrap_or(now);
            format_age(now, then)
        }
        None => "—".to_string(),
    }
}

/// Collapse a `$HOME` prefix to `~` for section titles.
fn display_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    let home = bob_env::home_dir();
    if let Some(home) = home.to_str()
        && !home.is_empty()
        && let Some(rest) = text.strip_prefix(home)
    {
        if rest.is_empty() {
            return "~".to_string();
        }
        if rest.starts_with('/') {
            return format!("~{rest}");
        }
    }
    text.into_owned()
}

/// The footer: non-zero state counts, then the next command when
/// anything is actionable, else the all-clear line.
fn footer(plan: &Plan) -> String {
    let summary = &plan.summary;
    let agents = stage_report::counts(&summary.agents);
    if !plan.notes.iter().any(|planned| planned.action.is_work()) {
        let mut line = if agents.is_empty() {
            "✓ Keep inbox is clear".to_string()
        } else {
            format!("✓ nothing to pull · {}", agents.join(" · "))
        };
        let pinned = plan
            .notes
            .iter()
            .filter(|planned| planned.state == NoteState::Pinned)
            .count();
        if pinned > 0 {
            line.push_str(&format!(" · {pinned} pinned stays in Keep"));
        }
        let shared = plan
            .notes
            .iter()
            .filter(|planned| planned.state == NoteState::Shared)
            .count();
        if shared > 0 {
            line.push_str(&format!(" · {shared} shared stays in Keep"));
        }
        return line;
    }
    let mut parts = Vec::new();
    if summary.new > 0 {
        parts.push(format!("{} new", summary.new));
    }
    if summary.pending > 0 {
        parts.push(format!("{} pending archive", summary.pending));
    }
    if summary.revised > 0 {
        parts.push(format!("{} revised", summary.revised));
    }
    parts.extend(agents);
    for state in [NoteState::Pinned, NoteState::Shared] {
        let count = plan
            .notes
            .iter()
            .filter(|planned| planned.state == state)
            .count();
        if count > 0 {
            parts.push(format!("{count} {} stays in Keep", state.as_str()));
        }
    }
    let empty = plan
        .notes
        .iter()
        .filter(|planned| planned.state == NoteState::Empty)
        .count();
    if empty > 0 {
        parts.push(format!("{empty} empty skipped"));
    }
    let archived = plan
        .notes
        .iter()
        .filter(|planned| planned.state == NoteState::Archived)
        .count();
    if archived > 0 {
        parts.push(format!("{archived} archived"));
    }
    format!("{}  →  bob gkeep pull", parts.join(" · "))
}

/// The `schema_version: 1` JSON document for `-f json`.
fn print_json(
    args: &ListArgs,
    vault: &VaultData,
    keep: Option<(&KeepView, &KeepHints)>,
    keep_error: Option<&GkeepError>,
) {
    let keep_value = match (keep, keep_error) {
        (Some((keep, hints)), _) => {
            let notes: Vec<Value> = keep
                .plan
                .notes
                .iter()
                .map(|planned| {
                    let counts = note_counts(&planned.note);
                    let kind = match planned.note.kind {
                        KeepNoteKind::Note => "note",
                        KeepNoteKind::List => "list",
                    };
                    // `ref` stays the short selection id; a note a
                    // pull would clip carries its offline verdict as
                    // `clip`.
                    let mut note = json!({
                        "id": planned.note.id,
                        "ref": planned.ref_,
                        "kind": kind,
                        "title": display_title(&planned.note),
                        "state": planned.state.as_str(),
                        "stuck": planned.is_stuck(keep.marks, keep.now),
                        "handoff": stage_report::json(
                            hints.stages.task(&planned.note.id),
                        ),
                        "pinned": planned.note.pinned,
                        "shared": planned.note.shared,
                        "archived": planned.note.archived,
                        "labels": planned.note.labels,
                        "created": planned.note.created,
                        "edited": planned.note.edited,
                        "url": planned.note.url,
                        "fingerprint": planned.note.content.fingerprint(),
                        "lines": counts.extra_lines,
                        "items_open": counts.open_items,
                        "items_checked": counts.checked_items,
                        "attachments": planned.note.attachments.len(),
                        "images": copy_count(planned),
                    });
                    if let Some((url, display, verdict, parent, listen)) =
                        hints.refs.get(&planned.note.id)
                    {
                        let mut clip = json!({
                            "url": url,
                            "display": display,
                            "verdict": verdict,
                            "parent": parent.clone().unwrap_or_else(|| "gkeep_inbox".to_string()),
                        });
                        if *listen {
                            clip["listen"] = json!(true);
                        }
                        if planned.titled_video_candidate {
                            clip["titled_video_candidate"] = json!(true);
                        }
                        note["clip"] = clip;
                    }
                    if let Some(route) = hints
                        .route(planned)
                        .and_then(|route| route.json(&planned.note))
                    {
                        note["route"] = route;
                    }
                    note
                })
                .collect();
            json!({
                "account": keep.account,
                "fetched_at": keep.fetched_at,
                "notes": notes,
            })
        }
        (None, Some(error)) => json!({
            "error": {
                "kind": error.kind(),
                "message": error.message(),
                "hint": error.hint(),
            },
        }),
        (None, None) => Value::Null,
    };
    let states: BTreeMap<&str, &str> = keep
        .map(|(keep, _)| {
            keep.plan
                .notes
                .iter()
                .map(|planned| {
                    (planned.note.id.as_str(), planned.state.as_str())
                })
                .collect()
        })
        .unwrap_or_default();
    let vault_value = if args.source == ListSource::Keep {
        Value::Null
    } else {
        let tasks: Vec<Value> = vault
            .tasks
            .iter()
            .map(|task| {
                // Legacy markers stay authoritative; otherwise the
                // receipt-backed source identity supplies keep_id, and
                // unknown/ambiguous associations stay null (never
                // guessed). Link recognition never creates history.
                let (keep_id, keep_state): (Option<&str>, Option<&str>) =
                    match task.source_id() {
                        Some(id) => (
                            Some(id),
                            states.get(id).copied(),
                        ),
                        None => (None, None),
                    };
                json!({
                    "line": task.line,
                    "status": format!("[{}]", task.status_symbol),
                    "description": task.description,
                    "created": task.created.map(|date| date.format("%Y-%m-%d").to_string()),
                    "keep_id": keep_id,
                    "keep_state": keep_state,
                })
            })
            .collect();
        json!({
            "path": vault.target_rel,
            "tasks": tasks,
        })
    };
    let counts = keep
        .map(|(keep, _)| keep.plan.summary.clone())
        .unwrap_or_default();
    let document = json!({
        "schema_version": 1,
        "ok": keep_error.is_none(),
        "keep": keep_value,
        "vault": vault_value,
        "summary": {
            "new": counts.new,
            "pending": counts.pending,
            "revised": counts.revised,
            "skipped": counts.skipped,
            "agents": counts.agents,
            "duplicates": vault.ledger.duplicates().len(),
        },
    });
    println!("{document}");
}

#[cfg(test)]
mod source_link_tests {
    use super::collapse_keep_source_link;

    #[test]
    fn collapses_only_the_generated_keep_link_shape() {
        assert_eq!(
            collapse_keep_source_link(
                "Call [💡](https://keep.google.com/u/0/#NOTE/id \"Open in Google Keep\") then [site](https://example.test)"
            ),
            "Call 💡 then [site](https://example.test)",
        );
        for lookalike in [
            "[💡](https://example.test \"Open in Keep\")",
            "[💡](https://example.test \"Open in Google Keep\"",
            "[💡](https://example.test (broken) \"Open in Google Keep\")",
        ] {
            assert_eq!(collapse_keep_source_link(lookalike), lookalike);
        }
    }
}
