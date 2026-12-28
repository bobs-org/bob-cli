use std::{ffi::OsString, path::PathBuf};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;
use serde_json::json;

use crate::native::{
    config as bob_config, env as bob_env,
    style::{pad_right, Styler},
    task_complete::relation_successors::copy,
    task_relations::label::{collapse_label_text, inverse_phrase},
};

use super::{Catalog, HiddenFilter, LabelRecord, LabelSpelling};

const COMMAND_NAME: &str = "bob relations list";
const SCHEMA_VERSION: u32 = 1;

pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    let mut command = build_cli_list();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let format = OutputFormat::from_matches(&matches);
    let request = ListRequest::from_matches(&matches);
    match list_labels(&request) {
        Ok(report) => {
            print_success(&report, format);
            0
        }
        Err(error) => print_error(error, format),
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

pub(crate) fn build_cli_list() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("List relation labels in the vault (default)")
        .long_about(
            "List the relation-label vocabulary derived from every LINKS \
entry in the vault: open, closed, done/, daily notes, nested projects, \
and references. The catalog is read-only: it never writes the vault. \
Bare `bob relations` runs this command.\n\n\
By default the list shows visible labels, most-used first. Hidden \
labels stay out of the default list; they still label their links. \
Use --all to include every known label and zero-use configured effect \
labels, --hidden to show only hidden \
labels, --query to rank exact/prefix matches before substring matches. \
Each label's description prints on the line below it; the header counts \
the visible labels that still need one. \
Configured cancel, complete, successor, merge, and agent wait labels are marked on \
their rows. ⧗ holds agents means that a task with an #agent tag waits until the \
linked task lands. Moving cancel and complete labels also show that they move dependents; the header \
counts each configured effect and moving label.",
        )
        .after_help(
            "Examples:\n  \
bob relations\n  \
bob relations list\n  \
bob relations -q insp -f json\n  \
bob relations -a\n  \
bob relations -H\n  \
bob relations -n 10 -q dup\n\n\
Environment:\n  \
BOB_CONFIG_FILE         Exact Bob config file; defaults to ~/.config/bob/config.yml\n  \
BOB_DIR                   Bob vault root when --bob-dir is omitted\n  \
NO_COLOR                  Disable colored output\n\n\
Exit codes:\n  \
0  list\n  \
1  vault I/O failure\n  \
2  usage or config error\n\n\
See docs/task-relations.md for the label-vocabulary contract.",
        )
        .disable_help_flag(true)
        .arg(all_arg())
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(hidden_arg())
        .arg(limit_arg())
        .arg(query_arg())
}

fn all_arg() -> Arg {
    Arg::new("all")
        .long("all")
        .short('a')
        .action(ArgAction::SetTrue)
        .help("List every known label, flagging hidden ones")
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

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

fn hidden_arg() -> Arg {
    Arg::new("hidden")
        .long("hidden")
        .short('H')
        .action(ArgAction::SetTrue)
        .help("List only hidden labels")
}

fn limit_arg() -> Arg {
    Arg::new("limit")
        .long("limit")
        .short('n')
        .value_name("N")
        .value_parser(clap::value_parser!(usize))
        .help("Show at most N labels after filtering and ranking")
}

fn query_arg() -> Arg {
    Arg::new("query")
        .long("query")
        .short('q')
        .value_name("Q")
        .help("Rank exact and prefix matches first, then substring matches")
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

#[derive(Debug, Clone)]
struct ListRequest {
    bob_dir: PathBuf,
    all: bool,
    hidden_only: bool,
    limit: Option<usize>,
    query: Option<String>,
}

impl ListRequest {
    fn from_matches(matches: &ArgMatches) -> Self {
        Self {
            bob_dir: matches
                .get_one::<OsString>("bob-dir")
                .map(PathBuf::from)
                .map(|path| bob_env::expand_tilde(&path))
                .unwrap_or_else(bob_env::bob_dir),
            all: matches.get_flag("all"),
            hidden_only: matches.get_flag("hidden"),
            limit: matches.get_one::<usize>("limit").copied(),
            query: matches.get_one::<String>("query").cloned(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct ListLabel {
    key: String,
    name: String,
    count: u64,
    hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    inverse: Option<String>,
    spellings: Vec<LabelSpelling>,
    replacement: String,
    hide_replacement: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    /// A known, visible label with no sentence yet.
    #[serde(skip_serializing_if = "is_false")]
    undescribed: bool,
    #[serde(skip_serializing_if = "is_false")]
    cancels_source: bool,
    #[serde(skip_serializing_if = "is_false")]
    completes_source: bool,
    /// The source waits for the target to finish (§25).
    #[serde(skip_serializing_if = "is_false")]
    closes_after: bool,
    #[serde(skip_serializing_if = "is_false")]
    moves_dependents: bool,
    #[serde(skip_serializing_if = "is_false")]
    merges_source: bool,
    #[serde(skip_serializing_if = "is_false")]
    offers_source: bool,
    #[serde(skip_serializing_if = "is_false")]
    holds_agent: bool,
    #[serde(skip_serializing_if = "is_false")]
    configured: bool,
}

impl ListLabel {
    /// One row, whether it came from the catalog or only from config.
    fn new(
        record: &LabelRecord,
        catalog: &Catalog,
        policy: &bob_config::RelationsConfig,
    ) -> Self {
        let key = record.key.as_str();
        Self {
            key: record.key.clone(),
            name: record.name.clone(),
            count: record.count,
            hidden: catalog.is_hidden(key),
            inverse: record.inverse.clone(),
            spellings: record.spellings.clone(),
            replacement: record.replacement(),
            hide_replacement: record.hide_replacement(),
            description: catalog.description(key).map(str::to_string),
            undescribed: catalog.is_undescribed(key, policy),
            cancels_source: policy.is_cancel_label(key),
            completes_source: policy.is_complete_label(key),
            closes_after: policy.is_close_after_label(key),
            moves_dependents: policy.moves_dependents(key),
            merges_source: policy.is_merge_label(key),
            offers_source: policy.is_successor_label(key),
            holds_agent: policy.is_agent_wait_label(key),
            configured: record.count == 0 && policy.has_effect(key),
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize)]
struct ListCounts {
    labels: usize,
    links: u64,
    hidden: usize,
    undescribed: usize,
}

#[derive(Debug, Clone, Serialize)]
struct ListReport {
    schema_version: u32,
    ok: bool,
    counts: ListCounts,
    labels: Vec<ListLabel>,
    renamed_reappeared: Vec<serde_json::Value>,
    warnings: Vec<String>,
    #[serde(skip_serializing_if = "is_zero")]
    cancel_labels: usize,
    #[serde(skip_serializing_if = "is_zero")]
    complete_labels: usize,
    #[serde(skip_serializing_if = "is_zero")]
    close_after_labels: usize,
    #[serde(skip_serializing_if = "is_zero")]
    successor_labels: usize,
    #[serde(skip_serializing_if = "is_zero")]
    agent_wait_labels: usize,
    #[serde(skip_serializing_if = "is_zero")]
    merge_labels: usize,
    #[serde(skip_serializing_if = "is_zero")]
    moving_labels: usize,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

enum ListError {
    Io(String),
}

fn list_labels(request: &ListRequest) -> Result<ListReport, ListError> {
    let catalog = Catalog::load(&request.bob_dir).map_err(|error| {
        ListError::Io(format!(
            "read relation catalog in {}: {error}",
            request.bob_dir.display()
        ))
    })?;
    let relations_config = load_close_policy();
    Ok(build_report(request, &catalog, &relations_config))
}

/// Best-effort cancel-label policy: a broken config never fails the
/// read-only list. Warnings surface through the report instead.
fn load_close_policy() -> bob_config::RelationsConfig {
    match bob_config::load_relations_config(&bob_config::config_path()) {
        Ok(loaded) => loaded,
        Err(error) => bob_config::RelationsConfig {
            linked_from_mentions: false,
            warnings: vec![format!(
                "invalid relations config: {error}; no relation effects apply"
            )],
            ..Default::default()
        },
    }
}

fn build_report(
    request: &ListRequest,
    catalog: &Catalog,
    policy: &bob_config::RelationsConfig,
) -> ListReport {
    let hidden_filter = if request.hidden_only {
        HiddenFilter::Only
    } else if request.all {
        HiddenFilter::Include
    } else {
        HiddenFilter::Exclude
    };
    let query = request
        .query
        .as_deref()
        .map(str::trim)
        .filter(|query| !query.is_empty())
        .unwrap_or("");
    let selected = catalog.rank_for_query(query, hidden_filter);
    let mut labels = selected
        .iter()
        .map(|record| ListLabel::new(record, catalog, policy))
        .collect::<Vec<_>>();
    append_configured_overlay(&mut labels, catalog, policy, request, query);
    if let Some(limit) = request.limit {
        labels.truncate(limit);
    }
    let mut warnings = catalog.warnings().to_vec();
    warnings.extend(policy.warnings.iter().cloned());
    ListReport {
        schema_version: SCHEMA_VERSION,
        ok: true,
        counts: ListCounts {
            labels: catalog.known_count(),
            links: catalog.links_total(),
            hidden: catalog.hidden_count(),
            undescribed: undescribed_count(catalog, policy),
        },
        cancel_labels: policy.cancel_labels.len(),
        complete_labels: policy.complete_labels.len(),
        close_after_labels: policy.close_after_labels.len(),
        successor_labels: policy.successor_labels.len(),
        agent_wait_labels: policy.agent_wait_labels.len(),
        merge_labels: policy.merge_labels.len(),
        moving_labels: policy
            .cancel_labels
            .iter()
            .chain(&policy.complete_labels)
            .filter(|label| policy.moves_dependents(&label.key))
            .count(),
        labels,
        renamed_reappeared: super::rename::renamed_reappeared(
            &request.bob_dir,
            catalog,
        ),
        warnings,
    }
}

/// Configured effect labels with no catalog row, in config order by effect.
/// A hidden or described one already has a row of its own.
fn unlisted_effect_labels(
    catalog: &Catalog,
    policy: &bob_config::RelationsConfig,
) -> Vec<LabelRecord> {
    let mut seen = std::collections::BTreeSet::new();
    policy
        .effect_labels()
        .filter(|label| {
            catalog.get(&label.key).is_none() && seen.insert(&label.key)
        })
        .map(|label| LabelRecord {
            key: label.key.clone(),
            name: label.name.clone(),
            count: 0,
            spellings: Vec::new(),
            inverse: inverse_phrase(&label.name),
        })
        .collect()
}

/// Every visible label that is used or has an effect, and has no sentence.
fn undescribed_count(
    catalog: &Catalog,
    policy: &bob_config::RelationsConfig,
) -> usize {
    let unlisted = unlisted_effect_labels(catalog, policy);
    catalog
        .records()
        .chain(&unlisted)
        .filter(|record| catalog.is_undescribed(&record.key, policy))
        .count()
}

/// Zero-use configured effect labels, ranked last. They appear only with
/// `--all`, respect the query, and never boost above used rows. A hidden one
/// has a catalog row, so `--hidden` already lists it.
fn append_configured_overlay(
    labels: &mut Vec<ListLabel>,
    catalog: &Catalog,
    policy: &bob_config::RelationsConfig,
    request: &ListRequest,
    query: &str,
) {
    if !request.all || request.hidden_only {
        return;
    }
    let query = collapse_label_text(query).to_lowercase();
    labels.extend(
        unlisted_effect_labels(catalog, policy)
            .iter()
            .filter(|record| record.key.contains(&query))
            .map(|record| ListLabel::new(record, catalog, policy)),
    );
}

fn print_success(report: &ListReport, format: OutputFormat) {
    match format {
        OutputFormat::Json => match serde_json::to_string(report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("{COMMAND_NAME}: failed to serialize JSON: {error}");
            }
        },
        OutputFormat::Human => print_human(report),
    }
}

fn print_human(report: &ListReport) {
    let styler = Styler::detect();
    let heading = if styler.is_color() {
        styler.paint("38;5;121", "RELATIONS")
    } else {
        "RELATIONS".to_string()
    };
    let mut counts = format!(
        "{} {} {} {} {} {}",
        report.counts.labels,
        label_word(report.counts.labels),
        styler.separator(),
        format!("{} {}", report.counts.links, link_word(report.counts.links)),
        styler.separator(),
        format!("{} hidden", report.counts.hidden,),
    );
    counts.push_str(&format!(
        " {} {} undescribed",
        styler.separator(),
        report.counts.undescribed,
    ));
    if report.cancel_labels > 0 {
        counts.push_str(&format!(
            " {} {} cancel",
            styler.separator(),
            report.cancel_labels,
        ));
    }
    if report.complete_labels > 0 {
        counts.push_str(&format!(
            " {} {} complete",
            styler.separator(),
            report.complete_labels,
        ));
    }
    if report.close_after_labels > 0 {
        counts.push_str(&format!(
            " {} {} complete later",
            styler.separator(),
            report.close_after_labels,
        ));
    }
    if report.successor_labels > 0 {
        counts.push_str(&format!(
            " {} {} offer",
            styler.separator(),
            report.successor_labels,
        ));
    }
    if report.agent_wait_labels > 0 {
        counts.push_str(&format!(
            " {} {} hold",
            styler.separator(),
            report.agent_wait_labels,
        ));
    }
    if report.merge_labels > 0 {
        counts.push_str(&format!(
            " {} {} merge",
            styler.separator(),
            report.merge_labels,
        ));
    }
    if report.moving_labels > 0 {
        counts.push_str(&format!(
            " {} {} move",
            styler.separator(),
            report.moving_labels,
        ));
    }
    println!("{heading}  {counts}");
    if report.labels.is_empty() {
        println!("  (no relation labels)");
    } else {
        let name_width = report
            .labels
            .iter()
            .map(|label| label.name.chars().count())
            .max()
            .unwrap_or(8)
            .clamp(8, 24);
        for label in &report.labels {
            let links = format!("{} {}", label.count, link_word(label.count));
            let mut meta = if styler.is_color() {
                styler.dim(&links)
            } else {
                links
            };
            if label.cancels_source {
                meta.push_str("     ⊘ cancels source");
            }
            if label.completes_source {
                meta.push_str("     ✓ completes source");
            }
            if label.closes_after {
                meta.push_str("     ");
                meta.push_str(
                    crate::native::task_complete::close_after::words::BADGE,
                );
            }
            if label.moves_dependents {
                meta.push_str("     ⛓ moves dependents");
            }
            if label.merges_source {
                meta.push_str("     ⤵ merges");
            }
            if label.offers_source {
                meta.push_str("     🪢 offers source");
            }
            if label.holds_agent {
                meta.push_str(&format!("     {}", copy::HOLDS_AGENTS));
            }
            if label.configured {
                meta.push_str("     configured");
            }
            if let Some(inverse) = label.inverse.as_deref() {
                meta.push_str(&format!("     ⇄ {inverse}"));
            }
            if label.hidden {
                meta.push_str("     ◌ hidden");
            }
            println!("  {}  {meta}", pad_right(&label.name, name_width));
            // The meaning sits under its label, one step quieter.
            let meaning = label
                .description
                .as_deref()
                .or(label.undescribed.then_some("no description yet"));
            if let Some(meaning) = meaning {
                println!("    {}", styler.dim(meaning));
            }
        }
    }
    for warning in &report.warnings {
        eprintln!("{COMMAND_NAME}: {warning}");
    }
}

fn label_word(count: usize) -> &'static str {
    if count == 1 {
        "label"
    } else {
        "labels"
    }
}

fn link_word(count: u64) -> &'static str {
    if count == 1 {
        "link"
    } else {
        "links"
    }
}

fn print_error(error: ListError, format: OutputFormat) -> i32 {
    let ListError::Io(message) = error;
    match format {
        OutputFormat::Json => {
            println!(
                "{}",
                json!({
                    "ok": false,
                    "code": "io",
                    "message": message,
                })
            );
        }
        OutputFormat::Human => {
            eprintln!("{COMMAND_NAME}: {message}");
        }
    }
    1
}
