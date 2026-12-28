//! Read-only `bob freshness list` and the guarded cutover
//! `bob freshness seed`, as human output or JSON.
//!
//! The contract lives in `docs/freshness.md` §7. Exit codes: 0 on
//! success; 1 for I/O errors and seed refusals; 2 for an invalid
//! `freshness:` block or a non-Dataview task format.

use std::{ffi::OsString, fmt::Write as _, iter, path::PathBuf};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::json;

use super::super::{
    agents::links::strip_agent_links,
    config::{self, freshness::DecayLimit},
    daily_headline::display_text,
    env as bob_env,
    plan_budget::LINT_AGENTS_CONFIG_INVALID,
    style::{pad_right, Styler},
    task_instants::task_instants,
    walks::agents::{AgentNotes, WaitingAgent},
};
use super::{
    in_review,
    mail::{phrase, MailReason, RowMail},
    scan::{
        collect_warnings, lint_message, review_counts, review_rows, scan,
        RowCtx, ScanError, Snapshot, Warning,
    },
    seed::{run_seed, SeedError, SeedReport},
    state::{bucket_for_state, evaluate, queue, Counts, Evaluated, FreshState},
};

const COMMAND_NAME: &str = "bob freshness";

/// Bump only for a breaking change to the JSON objects below; new
/// optional fields keep the current version.
///
/// Schema 19 adds the REF review group: `by_tier.ref` and `ref_due`. A due
/// reading task that GMAIL and REVIEW left alone now has `tier` `ref`, and
/// its old group is its `base_tier`.
/// Schema 18 adds the REVIEW review group: `by_tier.in_review`,
/// `in_review_due`, and per-row `agent`. A due PENDING task whose agent
/// waits now has `tier` `in_review`, and `pending` counts only the rest.
/// Schema 17 adds the GMAIL review group: `by_tier.gmail`, `gmail_due`,
/// and per-row `base_tier` and `mail`. A due email task's `tier` is now
/// `gmail`, and its old group is its `base_tier`. Schema 16 adds
/// checklist stages (`config.pre_stages` /
/// `post_stages` plus per-row `stage`, `stage_rank`, `stage_total`;
/// PRE/POST sort by stage, then path and line). Schema 15 adds
/// per-rung decay limits (`config.decay.limits`) and
/// lets `decide` be true on due PENDING and NEXT rows. Schema 14
/// adds the `[unblocked::]` tickler: queue rows gain `returned_by`
/// (`scheduled` | `unblocked`) and, when present, `unblocked_on`.
/// Schema 13 removes reference cadence, tier, and count fields;
/// references now use ordinary freshness and review groups. Schema 12
/// re-keyed ref identity while reference-specific review was active.
/// Schemas 7–12 historically carried a REFERENCES tier; schema 13
/// removes it.
///
/// Schema 11 adds recurring review, schema 10 renames returned to tickler,
/// and schema 9 adds PRE/POST checklist tiers. Schema 8 removes the decay
/// calendar gate. Earlier versions introduced project tracking and decoupled
/// state totals from tier totals. The seed envelope shares this constant;
/// seed contents are otherwise unchanged.
const SCHEMA_VERSION: u32 = 19;

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let argv: Vec<OsString> = iter::once(OsString::from(COMMAND_NAME))
        .chain(args)
        .collect();
    let first = argv.get(1).and_then(|arg| arg.to_str()).unwrap_or("");

    if first == "list" || first == "seed" {
        let mut command = build_cli();
        let matches = match command.try_get_matches_from_mut(argv) {
            Ok(matches) => matches,
            Err(error) => return print_clap_error(error),
        };
        return match matches.subcommand() {
            Some(("list", sub_matches)) => run_list(sub_matches),
            Some(("seed", sub_matches)) => run_seed_command(sub_matches),
            Some((name, _)) => {
                eprintln!("{COMMAND_NAME}: unknown subcommand: {name}");
                2
            }
            None => 2,
        };
    }

    if first == "--help" || first == "-h" {
        // Top-level help names both subcommands.
        let mut command = build_cli();
        return match command.try_get_matches_from_mut(argv) {
            Ok(_) => 0,
            Err(error) => print_clap_error(error),
        };
    }

    // Bare `bob freshness` is `list`: re-parse the trailing args as
    // list options so `bob freshness -f json` works.
    let mut command = list_command();
    let list_argv: Vec<OsString> =
        vec![OsString::from(COMMAND_NAME), OsString::from("list")]
            .into_iter()
            .chain(argv.into_iter().skip(1))
            .collect();
    match command.try_get_matches_from_mut(list_argv) {
        Ok(matches) => {
            let (_, sub_matches) = matches
                .subcommand()
                .expect("list argv parses as the list subcommand");
            run_list(sub_matches)
        }
        Err(error) => print_clap_error(error),
    }
}

fn print_clap_error(error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print() {
        // A closed pipe renders nothing: stay quiet instead of
        // reporting the failed render, but keep clap's own exit
        // code so a usage error never reports success.
        if print_error.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!(
                "{COMMAND_NAME}: failed to print command-line error: {print_error}"
            );
        }
    }
    exit_code
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Walk the tiered freshness review queue")
        .long_about(
            "Walk the tiered freshness review queue: list the tasks due \
            for review in tier order PRE → GMAIL → NEW → PROJECTS → \
            REVIEW → REF → PENDING → NEXT → RECURRING → TICKLER → \
            ROTTEN → POST.\n\n\
            The list subcommand is read-only: it evaluates every visible, \
            non-recurring Ready, Pending, and Next task at read time — \
            never stored — and shows the tiered walk queue with counts. \
            Pending and Next tasks come due for a daily review set by \
            freshness.pending_interval / next_interval. The hidden `seed` \
            subcommand stamped the one-time cutover. Do not re-run it. See \
            docs/freshness.md for the full definition.",
        )
        .after_help(
            "Examples:\n  bob freshness\n  bob freshness list -f json\n  bob freshness list --limit 10",
        )
        .subcommand_required(false)
        .arg_required_else_help(false)
        .arg(bob_dir_arg())
        .subcommand(list_command_inner())
        .subcommand(seed_command())
}

fn list_command() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("List the tiered freshness review queue")
        .subcommand_required(true)
        .subcommand(list_command_inner())
}

fn list_command_inner() -> ClapCommand {
    ClapCommand::new("list")
        .about("List the tiered freshness review queue (default)")
        .long_about(
            "List the tiered freshness review queue: every task with a \
            walk tier, ordered PRE → GMAIL → NEW → PROJECTS → REVIEW → \
            REF → PENDING → NEXT → RECURRING → TICKLER → ROTTEN → POST \
            with each tier's comparator, with whole-vault counts. GMAIL gathers \
            the due tasks wired to a mail note; a Pending or Next one joins \
            only when a newer reply is waiting. REVIEW gathers the due \
            Pending tasks whose agent is waiting on you. REF gathers the \
            due reading tasks (#ref or ^ref) that those two groups leave. \
            TICKLER covers scheduled returns and \
            automatic Blocked → Ready recoveries (unblocked date). The \
            command is read-only. Counts always \
            cover the whole vault; --limit truncates the queue rows \
            only. See docs/freshness.md for the full definition.",
        )
        .after_help(
            "Examples:\n  bob freshness list\n  bob freshness list -f json\n  bob freshness list -b ~/bob --limit 10\n\nEnvironment:\n  BOB_CONFIG_FILE         Exact Bob config file; defaults to ~/.config/bob/config.yml\n  BOB_DAY_FILE              Daily note override; otherwise <bob-dir>/YYYY/YYYYMMDD.md\n  BOB_DIR                   Bob vault root when --bob-dir is omitted\n  BOB_NOW                   Local datetime override for review date selection\n  NO_COLOR                  Disable colored output",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(limit_arg())
}

fn seed_command() -> ClapCommand {
    ClapCommand::new("seed")
        .about("Stamp the one-time freshness cutover seed")
        .hide(true)
        .long_about(
            "Stamp the one-time freshness cutover seed: in-scope Ready \
            tasks without a valid fresh are bin-packed by note into 7 \
            buckets (bucket k lands on today − 7 + k, raised so nothing \
            is due on cutover day), and every other open, non-recurring \
            task gets today. The seed refuses when any task already \
            carries a fresh date before today (pass --force to override; \
            seeding after cutover would mark every capture since then as \
            reviewed), aborts with no writes when any changed line would \
            parse differently, and refuses when a file changed since the \
            scan. A same-day rerun is an idempotent no-op. See \
            docs/freshness.md for the full definition.",
        )
        .after_help(
            "Examples:\n  bob freshness seed --dry-run\n  bob freshness seed --dry-run -f json\n  bob freshness seed\n\nEnvironment:\n  BOB_CONFIG_FILE         Exact Bob config file; defaults to ~/.config/bob/config.yml\n  BOB_DAY_FILE              Daily note override; otherwise <bob-dir>/YYYY/YYYYMMDD.md\n  BOB_DIR                   Bob vault root when --bob-dir is omitted\n  BOB_NOW                   Local datetime override for review date selection\n  NO_COLOR                  Disable colored output",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(dry_run_arg())
        .arg(force_arg())
        .arg(format_arg())
        .arg(help_arg())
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
        .value_parser(["human", "json"])
        .default_value("human")
        .help("Output format: human or json")
}

fn limit_arg() -> Arg {
    Arg::new("limit")
        .long("limit")
        .short('l')
        .value_name("N")
        .value_parser(clap::value_parser!(usize))
        .help("Show at most N queue rows; counts always cover the vault")
}

fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .long("dry-run")
        .short('d')
        .action(ArgAction::SetTrue)
        .help("Preview the seed without writing files")
}

fn force_arg() -> Arg {
    Arg::new("force")
        .long("force")
        .short('F')
        .action(ArgAction::SetTrue)
        .help("Seed even when stamps dated before today exist")
}

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

/// Completion-only entry: the runtime `build_cli()` plus the default
/// `list` options mounted on the parent so bare
/// `bob freshness [list options]` parses for completion.
pub(crate) fn completion_command() -> ClapCommand {
    build_cli()
        .disable_help_flag(true)
        .arg(format_arg())
        .arg(limit_arg())
        .arg(help_arg())
        .args_conflicts_with_subcommands(true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Human,
    Json,
}

impl OutputFormat {
    fn from_matches(matches: &ArgMatches) -> Self {
        match matches
            .get_one::<String>("format")
            .map(String::as_str)
            .unwrap_or("human")
        {
            "json" => Self::Json,
            _ => Self::Human,
        }
    }
}

fn bob_dir_from_matches(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

/// One evaluated queue row with everything both outputs need.
struct ListedRow {
    rank: u32,
    tier: String,
    /// The group whose answers apply; differs from `tier` only in GMAIL,
    /// REVIEW, and REF.
    base_tier: String,
    /// Why the row walks in GMAIL (`None` elsewhere).
    mail: Option<RowMail>,
    /// The words for that reason (`↩ Ada`, `9d`); empty elsewhere.
    mail_phrase: Vec<String>,
    /// Who waits on a REVIEW row (`None` elsewhere).
    agent: Option<WaitingAgent>,
    /// The words for that (`bob-cli-16i`, `to review`, `9h`).
    agent_words: Vec<String>,
    lane: Option<String>,
    state: Option<FreshState>,
    /// Resolved checklist stage (`None` when unstaged or outside
    /// PRE/POST).
    stage: Option<String>,
    /// 1-based position among rows of the same tier and stage.
    stage_rank: Option<u32>,
    /// Number of rows of the same tier and stage.
    stage_total: Option<u32>,
    /// Stable read-time bucket (`new`, `rotten`, or null) for
    /// dashboard gating. Lane rows carry null.
    bucket: Option<&'static str>,
    path: String,
    line: u32,
    block_id: Option<String>,
    status_symbol: String,
    text: String,
    created: Option<String>,
    /// The valid `created_at` minute beside `created`
    /// (`docs/task-instants.md`); the JSON key is omitted when absent.
    created_at: Option<String>,
    fresh: Option<String>,
    interval: u16,
    interval_source: String,
    due_on: Option<String>,
    days_overdue: Option<i64>,
    scheduled: Option<String>,
    /// The valid `[keeps:: N]` semantic count (0 when absent).
    keeps: u32,
    /// A choice is due for this row — not permission to act.
    decide: bool,
    /// The return source for RESURFACED rows (`scheduled` | `unblocked`).
    returned_by: Option<String>,
    /// The valid `[unblocked::]` date on the line, when present.
    unblocked_on: Option<String>,
}

struct ListReport {
    date: String,
    weekday: String,
    pre_stages: Vec<String>,
    post_stages: Vec<String>,
    interval: u16,
    pending_interval: Option<u16>,
    next_interval: Option<u16>,
    project_interval: Option<u16>,
    budget: Option<u32>,
    decay_enabled: bool,
    decay_keeps: u16,
    decay_pending: DecayLimit,
    decay_next: DecayLimit,
    decay_ready: DecayLimit,
    decay_enter: Option<String>,
    counts: Counts,
    rows: Vec<ListedRow>,
    warnings: Vec<Warning>,
}

fn collect_list(snapshot: &Snapshot) -> ListReport {
    let today = snapshot.today;
    let freshness = &snapshot.config;
    // The engine applied `is not blocked` to every lane query row;
    // the field stays on RichTask for the seed's contract.
    debug_assert!(
        snapshot.ready.iter().all(|row| !row.task.is_blocked),
        "READY_QUERY rows must never be blocked"
    );
    // The review input is ready ∪ pending ∪ next plus checklist
    // candidates (`[?]` and other tagged rows the lane queries
    // miss). Hidden tasks never enter here.
    let config_path = config::config_path();
    let mut agent_notes = config::load_agents_config(&config_path)
        .map(|agents| AgentNotes::new(&snapshot.bob_dir, &agents.folder));
    let review = review_rows(snapshot, agent_notes.as_mut().ok());
    let queue_entries = queue(&review.rows, today, freshness);
    // Look rows up by (path, line): the same task cannot appear in
    // two lane queries (status symbols are disjoint), so the first
    // write wins.
    let mut evaluated: std::collections::HashMap<
        (String, u32),
        (RowCtx, Evaluated),
    > = std::collections::HashMap::new();
    for (ctx, row) in review.contexts.iter().zip(&review.rows) {
        let key = (ctx.task.path.clone(), ctx.task.line);
        if evaluated.contains_key(&key) {
            continue;
        }
        let result = evaluate(row, today, freshness);
        evaluated.insert(key, ((*ctx).clone(), result));
    }

    let now = bob_env::local_datetime_to_utc(snapshot.now)
        .unwrap_or_else(chrono::Utc::now);
    let mut rows = Vec::with_capacity(queue_entries.len());
    for entry in &queue_entries {
        if let Some((ctx, evaluated)) =
            evaluated.get(&(entry.path.clone(), entry.line))
        {
            rows.push(ListedRow {
                rank: entry.rank,
                tier: entry.tier.as_str().to_string(),
                base_tier: entry.base_tier.as_str().to_string(),
                mail: entry.mail.clone(),
                mail_phrase: phrase(evaluated, &ctx.task.tags, today, now),
                agent: entry.agent.clone(),
                agent_words: entry
                    .agent
                    .as_ref()
                    .map(|agent| in_review::words(agent, now))
                    .unwrap_or_default(),
                lane: entry.lane.map(|lane| lane.as_str().to_string()),
                state: entry.state,
                stage: entry.stage.clone(),
                stage_rank: entry.stage_rank,
                stage_total: entry.stage_total,
                bucket: bucket_for_state(entry.state),
                path: entry.path.clone(),
                line: entry.line,
                block_id: ctx.task.block_id.clone(),
                status_symbol: ctx.task.status_symbol.clone(),
                text: strip_agent_links(&ctx.task.text),
                created: ctx
                    .task
                    .created
                    .map(|date| date.format("%Y-%m-%d").to_string()),
                created_at: task_instants(&ctx.task.original_markdown)
                    .created_minute_text_on(ctx.task.created),
                fresh: evaluated
                    .fresh
                    .map(|date| date.format("%Y-%m-%d").to_string()),
                interval: evaluated.interval_days,
                interval_source: evaluated.interval_source.as_str().to_string(),
                due_on: evaluated
                    .due_on
                    .map(|date| date.format("%Y-%m-%d").to_string()),
                days_overdue: evaluated.days_overdue,
                scheduled: ctx
                    .task
                    .scheduled
                    .map(|date| date.format("%Y-%m-%d").to_string()),
                keeps: evaluated.keeps,
                decide: evaluated.decide,
                returned_by: evaluated
                    .returned_by
                    .map(|source| source.as_str().to_string()),
                unblocked_on: evaluated
                    .unblocked_on
                    .map(|date| date.format("%Y-%m-%d").to_string()),
            });
        }
    }

    let counts = review_counts(snapshot, &review);

    let mut warnings = collect_warnings(
        &snapshot.all,
        today,
        freshness,
        &snapshot.file_contents,
    );
    // One deprecation diagnostic per loaded config — never one per
    // task — when the removed `stale_daily_budget` key supplied the
    // budget or was ignored beside the canonical key.
    let config_path = config_path.display().to_string();
    if freshness.stale_budget_deprecated {
        warnings.push(Warning {
            code: "freshness_stale_daily_budget_deprecated".to_string(),
            path: config_path.clone(),
            line: None,
            message: lint_message("freshness_stale_daily_budget_deprecated"),
        });
    }
    if let Err(error) = &agent_notes {
        warnings.push(Warning {
            code: LINT_AGENTS_CONFIG_INVALID.to_string(),
            path: config_path.clone(),
            line: None,
            message: format!("REVIEW is unavailable: {error}"),
        });
    }
    warnings.extend(super::scan::stage_list_warnings(freshness, &config_path));
    warnings.extend(super::scan::unused_stage_warnings(
        &snapshot.all,
        freshness,
        &config_path,
    ));
    warnings.extend(snapshot.today_warnings.clone());

    ListReport {
        date: today.format("%Y-%m-%d").to_string(),
        weekday: snapshot.weekday.clone(),
        pre_stages: freshness.pre_stages.clone(),
        post_stages: freshness.post_stages.clone(),
        interval: freshness.interval,
        pending_interval: freshness.pending_interval,
        next_interval: freshness.next_interval,
        project_interval: freshness.project_interval,
        budget: freshness.rotten_daily_budget,
        decay_enabled: freshness.decay.enabled,
        decay_keeps: freshness.decay.keeps,
        decay_pending: freshness.decay.pending,
        decay_next: freshness.decay.next,
        decay_ready: freshness.decay.ready,
        decay_enter: freshness.decay.enter.clone(),
        counts,
        rows,
        warnings,
    }
}

fn run_list(matches: &ArgMatches) -> i32 {
    let bob_dir = bob_dir_from_matches(matches);
    let format = OutputFormat::from_matches(matches);
    let limit = matches.get_one::<usize>("limit").copied();

    let snapshot = match scan(&bob_dir) {
        Ok(snapshot) => snapshot,
        Err(error) => return print_scan_error(&error, format),
    };
    let mut report = collect_list(&snapshot);
    if let Some(limit) = limit {
        report.rows.truncate(limit);
    }

    match format {
        OutputFormat::Human => {
            let styler = Styler::detect();
            print!("{}", human_list(&report, &styler));
            0
        }
        OutputFormat::Json => {
            println!("{}", json_list(&report));
            0
        }
    }
}

fn today_meter(report: &ListReport) -> String {
    match report.budget {
        Some(goal) => {
            format!("✓ {}/{} today", report.counts.upkeep_today, goal)
        }
        None => format!("✓ {} today", report.counts.upkeep_today),
    }
}

fn lane_meter(interval: Option<u16>) -> String {
    match interval {
        Some(days) => format!("{days}d"),
        None => "off".to_string(),
    }
}

fn format_decay_limit(limit: DecayLimit) -> String {
    match limit {
        DecayLimit::AskAt(n) => n.to_string(),
        DecayLimit::NeverAsk => "off".to_string(),
    }
}

/// The keep-streak threshold segment of the human header: the
/// threshold always shows; the off state says so explicitly instead
/// of promising a decision. Equal rungs collapse to `keeps N`; mixed
/// rungs spell each one.
fn decay_meter(report: &ListReport) -> String {
    let pending = report.decay_pending;
    let next = report.decay_next;
    let ready = report.decay_ready;
    let equal = pending == next && next == ready;
    let threshold = if equal {
        format!("keeps {}", format_decay_limit(pending))
    } else {
        format!(
            "keeps WIP {} · Next {} · Ready {}",
            format_decay_limit(pending),
            format_decay_limit(next),
            format_decay_limit(ready),
        )
    };
    if !report.decay_enabled {
        format!("{threshold} · decay off")
    } else if equal && pending == DecayLimit::AskAt(0) {
        "keeps 0 · asks every review".to_string()
    } else {
        threshold
    }
}

/// The configured stage order suffix for a PRE/POST tier heading
/// (`PRE 9 · terminal → periods → browser`): empty when the tier has
/// no configured stages.
fn stage_heading_suffix(stages: &[String], styler: &Styler) -> String {
    if stages.is_empty() {
        return String::new();
    }
    format!(" {} {}", styler.separator(), stages.join(" → "))
}

/// Uppercase stage lead for a staged checklist row (`TERMINAL 1/2`,
/// or `PERIODS` when the stage holds one row): `None` unstaged.
/// The count appears only for stages with two or more due rows.
fn stage_lead(row: &ListedRow) -> Option<String> {
    let stage = row.stage.as_ref()?;
    let mut lead = stage.to_uppercase();
    if let (Some(rank), Some(total)) = (row.stage_rank, row.stage_total)
        && total >= 2
    {
        lead.push_str(&format!(" {rank}/{total}"));
    }
    Some(lead)
}

fn human_list(report: &ListReport, styler: &Styler) -> String {
    let mut output = String::new();
    let _ = writeln!(
        output,
        "bob freshness {sep} {weekday} {date} {sep} every {interval}d {sep} pending {pending} {sep} next {next} {sep} {decay}",
        sep = styler.separator(),
        weekday = report.weekday,
        date = report.date,
        interval = report.interval,
        pending = lane_meter(report.pending_interval),
        next = lane_meter(report.next_interval),
        decay = decay_meter(report),
    );
    output.push('\n');
    let _ = writeln!(
        output,
        "  REVIEW {walk} due {sep} {pre} pre {sep} {gmail} gmail {sep} {new} new {sep} {projects} projects {sep} {in_review} in review {sep} {reading} ref {sep} {pending} pending {sep} {next} next {sep} {recurring} recurring {sep} {tickler} tickler {sep} {rotten} rotten {sep} {post} post {sep} {today}",
        walk = report.counts.walk,
        sep = styler.separator(),
        pre = report.counts.by_tier.pre,
        gmail = report.counts.by_tier.gmail,
        new = report.counts.by_tier.new,
        projects = report.counts.by_tier.projects,
        in_review = report.counts.by_tier.in_review,
        reading = report.counts.by_tier.reading,
        pending = report.counts.by_tier.pending,
        next = report.counts.by_tier.next,
        recurring = report.counts.by_tier.recurring,
        tickler = report.counts.by_tier.tickler,
        rotten = report.counts.by_tier.rotten,
        post = report.counts.by_tier.post,
        today = today_meter(report),
    );

    let tiers: [(&str, &str); 12] = [
        ("pre", "PRE"),
        ("gmail", "GMAIL"),
        ("new", "NEW"),
        ("projects", "PROJECTS"),
        ("in_review", "REVIEW"),
        ("ref", "REF"),
        ("pending", "PENDING"),
        ("next", "NEXT"),
        ("recurring", "RECURRING"),
        ("tickler", "TICKLER"),
        ("rotten", "ROTTEN"),
        ("post", "POST"),
    ];
    let mut commitment_rows = 0;
    let mut rotten_rows = 0;
    for (tier, heading) in &tiers {
        let tier_rows: Vec<&ListedRow> =
            report.rows.iter().filter(|row| row.tier == *tier).collect();
        if tier_rows.is_empty() {
            continue;
        }
        // The divider splits commitments from upkeep: it sits
        // between the last commitment tier and the ROTTEN heading,
        // only when rows exist on both sides.
        if *tier == "rotten" && commitment_rows > 0 {
            output.push_str(&format!(
                "\n  {}\n",
                styler.dim("── commitments done above · upkeep below ──"),
            ));
        }
        if *tier == "post" && (commitment_rows > 0 || rotten_rows > 0) {
            output.push_str(&format!(
                "\n  {}\n",
                styler.dim("── review closeout ──"),
            ));
        }
        if *tier == "rotten" {
            rotten_rows = tier_rows.len();
        } else if *tier != "post" {
            commitment_rows += tier_rows.len();
        }
        // Staged tiers name their configured order on the heading.
        let suffix = match *tier {
            "pre" => stage_heading_suffix(&report.pre_stages, styler),
            "post" => stage_heading_suffix(&report.post_stages, styler),
            _ => String::new(),
        };
        output.push_str(&format!(
            "\n  {} {}{}\n",
            styler.yellow(heading),
            tier_rows.len(),
            suffix,
        ));
        for row in tier_rows {
            output.push_str(&human_row(row, styler));
        }
    }
    let _ = (commitment_rows, rotten_rows);
    if !report.warnings.is_empty() {
        output.push_str(&format!("\n  {}\n", styler.yellow("LINTS")));
        for warning in &report.warnings {
            let _ = writeln!(
                output,
                "    {}:{} {} {}",
                warning.path,
                warning
                    .line
                    .map(|line| line.to_string())
                    .unwrap_or_default(),
                styler.cyan(&warning.code),
                warning.message,
            );
        }
    }
    output
}

fn human_row(row: &ListedRow, styler: &Styler) -> String {
    let reference = format!("{}:{}", row.path, row.line);
    // An email task is often nothing but its mail link, so print the label.
    let text = match &row.mail {
        Some(_) => display_text(&row.text),
        None => row.text.clone(),
    };
    let sep = styler.separator();
    // A staged row names its stage instead of the generic first
    // word (`TERMINAL 1/2`, or `PERIODS` for a one-row stage);
    // staged POST rows use the PRE action, unstaged rows keep the
    // generic detail.
    let lead = stage_lead(row);
    let mut detail = match row.tier.as_str() {
        "ref" => ref_detail(row, sep),
        tier => tier_detail(tier, row, sep),
    };
    // CLI human rows show `kept N×` and `· decide` where true; the
    // header carries the threshold or the off state.
    if row.keeps > 0 {
        detail.push_str(&format!(" {sep} kept {}×", row.keeps));
    }
    if row.decide {
        detail.push_str(&format!(" {sep} decide"));
    }
    // The stage word stays bold against the dim remainder, so it is
    // distinct with and without color (NO_COLOR-safe via uppercase).
    let rendered = match lead {
        Some(lead) => format!(
            "{} {}",
            styler.bold(&lead),
            styler.dim(&format!("{sep} {detail}")),
        ),
        None => styler.dim(&detail),
    };
    format!(
        "    {}  {}  {}\n",
        styler.cyan(&pad_right(&reference, 30)),
        pad_right(&text, 40),
        rendered,
    )
}

/// Why a REF row is due: its base group's lead word, then that group's own
/// text. TICKLER and ROTTEN text already leads with the reason.
fn ref_detail(row: &ListedRow, sep: &str) -> String {
    let base = tier_detail(&row.base_tier, row, sep);
    let lead = match row.base_tier.as_str() {
        "new" => "New",
        "pending" => "in WIP",
        "next" => "in NEXT",
        _ => return base,
    };
    format!("{lead} {sep} {base}")
}

/// The words of `row` as a member of `tier`.
fn tier_detail(tier: &str, row: &ListedRow, sep: &str) -> String {
    let every = format!(
        "{sep} every {interval}d ({source})",
        interval = row.interval,
        source = row.interval_source,
    );
    match tier {
        "pre" => {
            if row.stage.is_some() {
                "complete to resolve".to_string()
            } else {
                "Checklist · complete to resolve".to_string()
            }
        }
        "post" => {
            if row.stage.is_some() {
                "complete to resolve".to_string()
            } else {
                "Closeout · complete last".to_string()
            }
        }
        "gmail" => {
            let mut parts = row.mail_phrase.clone();
            let is_new = row
                .mail
                .as_ref()
                .is_some_and(|mail| mail.reason == MailReason::New);
            match (&row.fresh, &row.created) {
                (Some(fresh), _) => parts.push(format!("fresh {fresh}")),
                (None, created) => {
                    if !is_new || created.is_none() {
                        parts.push("never confirmed".to_string());
                    }
                    if let Some(created) = created {
                        parts.push(format!("created {created}"));
                    }
                }
            }
            parts.join(&format!(" {sep} "))
        }
        "in_review" => {
            let mut parts = row.agent_words.clone();
            match (&row.fresh, &row.created) {
                (Some(fresh), _) => parts.push(format!("fresh {fresh}")),
                (None, created) => {
                    parts.push("never confirmed".to_string());
                    parts.extend(
                        created
                            .as_ref()
                            .map(|created| format!("created {created}")),
                    );
                }
            }
            parts.join(&format!(" {sep} "))
        }
        "new" => match &row.created {
            Some(created) => format!("created {created}"),
            None => "never confirmed".to_string(),
        },
        "projects" => match &row.fresh {
            None => match &row.created {
                Some(created) => {
                    format!(
                        "Empty project {sep} never confirmed {sep} created {created}"
                    )
                }
                None => "Empty project · never confirmed".to_string(),
            },
            Some(fresh) => {
                let lead = match row.days_overdue {
                    Some(0) => "due today".to_string(),
                    Some(days) => format!("{days}d overdue"),
                    None => match &row.due_on {
                        Some(due) => format!("due {due}"),
                        None => "due".to_string(),
                    },
                };
                format!("Empty project {sep} {lead} {sep} fresh {fresh}{every}")
            }
        },
        "pending" | "next" => match &row.fresh {
            None => match &row.created {
                Some(created) => {
                    format!("never confirmed {sep} created {created}")
                }
                None => "never confirmed".to_string(),
            },
            Some(fresh) => {
                let lead = match row.days_overdue {
                    Some(0) => "due today".to_string(),
                    Some(days) => format!("{days}d overdue"),
                    None => match &row.due_on {
                        Some(due) => format!("due {due}"),
                        None => "due".to_string(),
                    },
                };
                format!("{lead} {sep} fresh {fresh}{every}")
            }
        },
        "tickler" => match row.returned_by.as_deref() {
            Some("unblocked") => format!(
                "tickler {sep} unblocked {unblocked} {sep} fresh {fresh}",
                unblocked = row.unblocked_on.as_deref().unwrap_or("?"),
                fresh = row.fresh.as_deref().unwrap_or("?"),
            ),
            _ => format!(
                "tickler {sep} scheduled {scheduled} {sep} fresh {fresh}",
                scheduled = row.scheduled.as_deref().unwrap_or("?"),
                fresh = row.fresh.as_deref().unwrap_or("?"),
            ),
        },
        "recurring" => match row.days_overdue {
            Some(0) => "Recurring · due today".to_string(),
            Some(days) => format!(
                "Recurring · {days}d overdue · since {}",
                row.due_on.as_deref().unwrap_or("?"),
            ),
            None => match &row.due_on {
                Some(due) => format!("Recurring · due {due}"),
                None => "Recurring".to_string(),
            },
        },
        _ => {
            let lead = match row.days_overdue {
                Some(0) => "due today".to_string(),
                Some(days) => format!("rotten {days}d"),
                None => "rotten".to_string(),
            };
            match &row.fresh {
                Some(fresh) => format!("{lead} {sep} fresh {fresh}{every}"),
                None => lead,
            }
        }
    }
}

fn lane_json(interval: Option<u16>) -> serde_json::Value {
    match interval {
        Some(days) => json!(days),
        None => json!(false),
    }
}

fn tracker_json(interval: Option<u16>) -> serde_json::Value {
    match interval {
        Some(days) => json!(days),
        None => json!(null),
    }
}

fn decay_limit_json(limit: DecayLimit) -> serde_json::Value {
    match limit {
        DecayLimit::AskAt(n) => json!(n),
        DecayLimit::NeverAsk => json!(false),
    }
}

fn json_list(report: &ListReport) -> serde_json::Value {
    json!({
        "ok": true,
        "schema_version": SCHEMA_VERSION,
        "date": report.date,
        "config": {
            "interval": report.interval,
            "pending_interval": lane_json(report.pending_interval),
            "next_interval": lane_json(report.next_interval),
            "project_interval": tracker_json(report.project_interval),
            "rotten_daily_budget": report.budget,
            "pre_stages": report.pre_stages,
            "post_stages": report.post_stages,
            "decay": {
                "enabled": report.decay_enabled,
                "keeps": report.decay_keeps,
                "enter": report.decay_enter,
                "limits": {
                    "pending": decay_limit_json(report.decay_pending),
                    "next": decay_limit_json(report.decay_next),
                    "ready": decay_limit_json(report.decay_ready),
                },
            },
        },
        "counts": {
            "due": report.counts.due,
            "new": report.counts.new,
            "resurfaced": report.counts.resurfaced,
            "rotten": report.counts.rotten,
            "fresh": report.counts.fresh,
            "in_review_due": report.counts.in_review_due,
            "ref_due": report.counts.ref_due,
            "pending_due": report.counts.pending_due,
            "next_due": report.counts.next_due,
            "projects_due": report.counts.projects_due,
            "pre_due": report.counts.pre_due,
            "post_due": report.counts.post_due,
            "recurring_due": report.counts.recurring_due,
            "gmail_due": report.counts.gmail_due,
            "by_tier": {
                "pre": report.counts.by_tier.pre,
                "gmail": report.counts.by_tier.gmail,
                "new": report.counts.by_tier.new,
                "projects": report.counts.by_tier.projects,
                "in_review": report.counts.by_tier.in_review,
                "ref": report.counts.by_tier.reading,
                "pending": report.counts.by_tier.pending,
                "next": report.counts.by_tier.next,
                "recurring": report.counts.by_tier.recurring,
                "tickler": report.counts.by_tier.tickler,
                "rotten": report.counts.by_tier.rotten,
                "post": report.counts.by_tier.post,
            },
            "walk": report.counts.walk,
            "decide": report.counts.decide,
            "refreshed_today": report.counts.refreshed_today,
            "upkeep_today": report.counts.upkeep_today,
            "budget": report.counts.budget,
            "budget_met": report.counts.budget_met,
        },
        "queue": report.rows.iter().map(|row| {
            let mut queued = json!({
            "rank": row.rank,
            "tier": row.tier,
            "base_tier": row.base_tier,
            "lane": row.lane,
            "state": row.state.map(|state| state.as_str()),
            "bucket": row.bucket,
            "path": row.path,
            "line": row.line,
            "block_id": row.block_id,
            "status_symbol": row.status_symbol,
            "text": row.text,
            "created": row.created,
            "fresh": row.fresh,
            "interval": row.interval,
            "interval_source": row.interval_source,
            "due_on": row.due_on,
            "days_overdue": row.days_overdue,
            "scheduled": row.scheduled,
            "keeps": row.keeps,
            "decide": row.decide,
            "returned_by": row.returned_by,
            "unblocked_on": row.unblocked_on,
            "stage": row.stage,
            "stage_rank": row.stage_rank,
            "stage_total": row.stage_total,
            "mail": row.mail.as_ref().map(|mail| json!({
                "note": mail.wire.note,
                "who": mail.wire.who,
                "turn_since": mail.wire.turn_since,
                "reply": mail.reason == MailReason::Replied,
            })),
            "agent": row.agent.as_ref().map(|agent| json!({
                "note": agent.note(),
                "name": agent.name,
                "group": agent.group.as_str(),
                "since": agent.since,
            })),
            });
            // Additive and optional: rows without a valid companion keep
            // the key out.
            if let Some(created_at) = &row.created_at {
                queued["created_at"] = json!(created_at);
            }
            queued
        }).collect::<Vec<_>>(),
        "warnings": report.warnings.iter().map(|warning| json!({
            "code": warning.code,
            "path": warning.path,
            "line": warning.line,
            "message": warning.message,
        })).collect::<Vec<_>>(),
    })
}

fn run_seed_command(matches: &ArgMatches) -> i32 {
    let bob_dir = bob_dir_from_matches(matches);
    let format = OutputFormat::from_matches(matches);
    let dry_run = matches.get_flag("dry-run");
    let force = matches.get_flag("force");

    let snapshot = match scan(&bob_dir) {
        Ok(snapshot) => snapshot,
        Err(error) => return print_scan_error(&error, format),
    };
    let warnings = {
        let mut warnings = collect_warnings(
            &snapshot.all,
            snapshot.today,
            &snapshot.config,
            &snapshot.file_contents,
        );
        warnings.extend(snapshot.today_warnings.clone());
        warnings
    };
    match run_seed(&snapshot, &bob_dir, dry_run, force) {
        Ok(report) => {
            match format {
                OutputFormat::Human => {
                    let styler = Styler::detect();
                    print!(
                        "{}",
                        human_seed(&snapshot, &report, &warnings, &styler)
                    );
                }
                OutputFormat::Json => {
                    println!("{}", json_seed(&report, &warnings));
                }
            }
            0
        }
        Err(error) => print_seed_error(&error, format),
    }
}

fn human_seed(
    snapshot: &Snapshot,
    report: &SeedReport,
    warnings: &[Warning],
    styler: &Styler,
) -> String {
    let mut output = String::new();
    let _ = writeln!(
        output,
        "bob freshness seed {sep} {weekday} {date} {sep} every {interval}d",
        sep = styler.separator(),
        weekday = snapshot.weekday,
        date = report.date,
        interval = snapshot.config.interval,
    );
    output.push('\n');
    if report.dry_run {
        output.push_str("  dry run: no files written\n");
    }
    let _ = writeln!(
        output,
        "  stamped {ready} ready {sep} {other} other {sep} skipped {stamped} already stamped {sep} {recurring} recurring {sep} {scope} out of scope",
        ready = report.stamped_ready,
        sep = styler.separator(),
        other = report.stamped_other,
        stamped = report.skipped_already_stamped,
        recurring = report.skipped_recurring,
        scope = report.skipped_out_of_scope,
    );
    output.push_str("  buckets:\n");
    for bucket in &report.buckets {
        let _ = writeln!(
            output,
            "    {} → due {} {sep} {} tasks {sep} {} notes",
            bucket.fresh,
            bucket.due_on,
            bucket.count,
            bucket.notes.len(),
            sep = styler.separator(),
        );
        let mut notes: Vec<(&String, &u32)> = bucket.notes.iter().collect();
        notes.sort();
        for (path, count) in notes {
            let _ = writeln!(output, "      {path} ×{count}");
        }
    }
    if report.files.is_empty() {
        output.push_str("  files: none\n");
    } else {
        let _ = writeln!(output, "  files ({}):", report.files.len());
        for path in &report.files {
            let _ = writeln!(output, "    {path}");
        }
    }
    if !warnings.is_empty() {
        output.push_str(&format!("\n  {}\n", styler.yellow("LINTS")));
        for warning in warnings {
            let _ = writeln!(
                output,
                "    {}:{} {} {}",
                warning.path,
                warning
                    .line
                    .map(|line| line.to_string())
                    .unwrap_or_default(),
                styler.cyan(&warning.code),
                warning.message,
            );
        }
    }
    output
}

fn json_seed(report: &SeedReport, warnings: &[Warning]) -> serde_json::Value {
    json!({
        "ok": true,
        "schema_version": SCHEMA_VERSION,
        "date": report.date,
        "dry_run": report.dry_run,
        "stamped": {
            "ready": report.stamped_ready,
            "other": report.stamped_other,
        },
        "buckets": report.buckets,
        "skipped": {
            "already_stamped": report.skipped_already_stamped,
            "recurring": report.skipped_recurring,
            "out_of_scope": report.skipped_out_of_scope,
        },
        "files": report.files,
        "warnings": warnings.iter().map(|warning| json!({
            "code": warning.code,
            "path": warning.path,
            "line": warning.line,
            "message": warning.message,
        })).collect::<Vec<_>>(),
    })
}

fn print_scan_error(error: &ScanError, format: OutputFormat) -> i32 {
    let message = error.message().to_string();
    let exit_code = error.exit_code();
    match format {
        OutputFormat::Human => {
            eprintln!("bob freshness: {message}");
        }
        OutputFormat::Json => {
            println!(
                "{}",
                json!({
                    "ok": false,
                    "schema_version": SCHEMA_VERSION,
                    "error": message,
                })
            );
        }
    }
    exit_code
}

fn print_seed_error(error: &SeedError, format: OutputFormat) -> i32 {
    let message = error.message();
    match format {
        OutputFormat::Human => {
            eprintln!("{message}");
        }
        OutputFormat::Json => {
            println!(
                "{}",
                json!({
                    "ok": false,
                    "schema_version": SCHEMA_VERSION,
                    "error": message,
                })
            );
        }
    }
    1
}
