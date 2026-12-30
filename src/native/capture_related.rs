//! Read-only draft matcher and `--query` evaluation harness.

mod bands;
mod corpus;
mod draft;
mod records;
mod score;
#[cfg(test)]
mod tests;
mod tokenize;

use std::{
    ffi::OsString,
    iter,
    path::{Path, PathBuf},
};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;
use serde_json::json;

use super::{
    agents::requests::Lane,
    env as bob_env,
    note_tasks::{NoteTaskScan, RefLookup, TaskRef},
    style::Styler,
    task_link_marks::{
        picker::{current_agents_config, resolve_picker_marks},
        Mark, TaskAgentFacts,
    },
};

const COMMAND_NAME: &str = "bob capture-related";
const SCHEMA_VERSION: u32 = 1;

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let output_format = OutputFormat::from_matches(&matches);
    let request = match RelatedRequest::from_matches(&matches) {
        Ok(request) => request,
        Err(message) => return print_error(&message, output_format, 2),
    };

    match request {
        RelatedRequest::Query(query) => {
            let result = query_related(&query);
            print_success(&result, output_format);
            0
        }
        RelatedRequest::Draft(draft) => {
            let result = draft::draft_related(&draft);
            print_success(&result, output_format);
            0
        }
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
        .about(
            "List existing tasks and record notes a new capture may duplicate",
        )
        .long_about(
            "List existing tasks that each new task in a capture draft may \
duplicate or relate to, plus same-folder record notes for each new record \
item.\n\n\
The command is read-only and never writes the vault. Draft mode accepts \
capture text after --, checks task-creating and record-create items, and \
emits the additive schema_version 1 contract without scores. Record rows \
carry scope record with status and field displays and add_to/open/discard \
actions. The --query evaluation harness ranks TEXT as one task title and \
includes scores in JSON.\n\n\
Use --exclude to leave out a task you already know about, such as the one a \
draft was copied from. Repeat it for more tasks. With a picker's digest, \
NOTE:LINE:DIGEST, a task that only moved is still found, and a stale or \
ambiguous ref leaves out nothing. A task that the draft names stays under \
linked, and record rows are never left out.",
        )
        .after_help(
            "Examples:\n  \
bob capture-related --query \"Install UPS battery\"\n  \
bob capture-related -q \"Install UPS battery\" -f json\n  \
bob capture-related -q \"Install UPS battery\" -d 14 -l 3\n  \
bob capture-related -b ~/bob -q \"Install UPS battery\"\n  \
bob capture-related -e dev.md:42:1a2b3c4d -f json -- \"Install UPS battery\"\n\n\
Environment:\n  \
BOB_DIR                   Bob vault root when --bob-dir is omitted\n  \
BOB_NOW                   Local datetime override for the closed-task window",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(days_arg())
        .arg(exclude_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(limit_arg())
        .arg(query_arg())
        .arg(draft_arg())
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

fn days_arg() -> Arg {
    Arg::new("days")
        .long("days")
        .short('d')
        .value_name("N")
        .value_parser(clap::value_parser!(u32))
        .default_value("30")
        .help("Also match tasks closed in the last N days")
}

fn exclude_arg() -> Arg {
    Arg::new("exclude")
        .long("exclude")
        .short('e')
        .value_name("NOTE:LINE[:DIGEST]")
        .value_parser(parse_excluded_task)
        .action(ArgAction::Append)
        .help("Leave out the task on this line of a vault-relative note; repeatable")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExcludedTask {
    note_path: String,
    line: usize,
    /// With a digest, a line that moved is found again.
    digest: Option<String>,
}

impl ExcludedTask {
    /// The zero-based line of the task this names in `note_path`, if it
    /// still names one.
    fn line_index(
        &self,
        note_path: &str,
        scan: &NoteTaskScan,
    ) -> Option<usize> {
        if self.note_path != note_path {
            return None;
        }
        let Some(digest) = &self.digest else {
            return Some(self.line - 1);
        };
        match scan.by_ref(self.line, digest) {
            RefLookup::Found(task) => Some(task.line_index),
            RefLookup::Stale | RefLookup::Ambiguous => None,
        }
    }
}

fn parse_excluded_task(value: &str) -> Result<ExcludedTask, String> {
    let (rest, last) = value.rsplit_once(':').ok_or_else(|| {
        "expected NOTE:LINE or NOTE:LINE:DIGEST, for example dev.md:42"
            .to_string()
    })?;
    // A digest can be all digits, so try the longer form first.
    let picked = rest.rsplit_once(':').and_then(|(note, line)| {
        Some((note, TaskRef::parse(&format!("{line}:{last}"))?))
    });
    let (note, line, digest) = match picked {
        Some((note, task)) => (note, task.line, Some(task.digest)),
        None => {
            let line = last
                .parse::<usize>()
                .ok()
                .filter(|line| *line > 0)
                .ok_or_else(|| "LINE must be a positive integer".to_string())?;
            (rest, line, None)
        }
    };
    let path = Path::new(note);
    if note.is_empty()
        || note.split('/').any(|part| part == "." || part == "..")
        || path
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err("NOTE must be a vault-relative path without . or ..".into());
    }
    Ok(ExcludedTask {
        note_path: path.to_string_lossy().into_owned(),
        line,
        digest,
    })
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

fn limit_arg() -> Arg {
    Arg::new("limit")
        .long("limit")
        .short('l')
        .value_name("N")
        .value_parser(clap::value_parser!(usize))
        .default_value("5")
        .help("Matches per item")
}

fn query_arg() -> Arg {
    Arg::new("query")
        .long("query")
        .short('q')
        .value_name("TEXT")
        .allow_hyphen_values(true)
        .required_unless_present("draft")
        .conflicts_with("draft")
        .help("Rank TEXT as one new task title (evaluation harness)")
}

fn draft_arg() -> Arg {
    Arg::new("draft")
        .value_name("DRAFT")
        .num_args(1..)
        .trailing_var_arg(true)
        .allow_hyphen_values(true)
        .value_parser(OsStringValueParser::new())
        .required_unless_present("query")
        .conflicts_with("query")
        .help("Capture draft to check after --; multiple args are joined with spaces")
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum RelatedRequest {
    Query(QueryRequest),
    Draft(DraftRequest),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct QueryRequest {
    bob_dir: PathBuf,
    days: u32,
    limit: usize,
    query: String,
    exclude: Vec<ExcludedTask>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DraftRequest {
    bob_dir: PathBuf,
    days: u32,
    limit: usize,
    draft: String,
    exclude: Vec<ExcludedTask>,
}

impl RelatedRequest {
    fn from_matches(matches: &ArgMatches) -> Result<Self, String> {
        let bob_dir = bob_dir_from_matches(matches);
        let days = *matches.get_one::<u32>("days").unwrap_or(&30);
        let limit = *matches.get_one::<usize>("limit").unwrap_or(&5);
        let exclude = matches
            .get_many::<ExcludedTask>("exclude")
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        if let Some(query) = matches.get_one::<String>("query") {
            return Ok(Self::Query(QueryRequest {
                bob_dir,
                days,
                limit,
                query: query.clone(),
                exclude,
            }));
        }
        if let Some(values) = matches.get_many::<OsString>("draft") {
            return Ok(Self::Draft(DraftRequest {
                bob_dir,
                days,
                limit,
                draft: values
                    .map(|value| value.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(" "),
                exclude,
            }));
        }
        Err("pass --query TEXT or a capture draft after --".to_string())
    }
}

fn bob_dir_from_matches(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct CaptureRelatedResult {
    pub(super) ok: bool,
    pub(super) schema_version: u32,
    pub(super) warnings: Vec<String>,
    pub(super) items: Vec<RelatedItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct RelatedItem {
    pub(super) index: usize,
    pub(super) mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) range: Option<SourceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) marker_at: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) route_range: Option<SourceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) discard_range: Option<SourceRange>,
    pub(super) matches: Vec<RelatedMatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) linked: Option<Vec<LinkedMatch>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct RelatedMatch {
    pub(super) key: String,
    pub(super) band: String,
    pub(super) title: String,
    pub(super) matched_ranges: Vec<(usize, usize)>,
    pub(super) kind: String,
    pub(super) status_symbol: String,
    pub(super) status_name: String,
    pub(super) status_type: String,
    pub(super) closed: Option<ClosedJson>,
    /// The close minute (`YYYY-MM-DDTHH:MM`) beside `closed`, omitted
    /// when the task line carries no valid `closed_at`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) closed_at: Option<String>,
    pub(super) route: String,
    pub(super) locator: String,
    pub(super) note_path: String,
    pub(super) target: String,
    pub(super) line: usize,
    #[serde(rename = "ref")]
    pub(super) task_ref: String,
    pub(super) block_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) requires_block_id: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) block_id_suggestions: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) replacements: Option<Replacements>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) actions: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) default_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) score: Option<f64>,
    /// Present only on record rows (`"record"`). Task rows omit it so
    /// schema_version 1 stays additive for older clients.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) scope: Option<String>,
    /// Record type id (for example `"restaurant"`), record rows only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) record_type: Option<String>,
    /// Record stem (for example `"ninja_sushi"`), record rows only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) stem: Option<String>,
    /// Record status display (for example `"💚 Liked"`), record rows only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) status: Option<String>,
    /// Two suggest-field displays, record rows only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fields: Option<Vec<RecordFieldDisplay>>,
    /// Bob-authored create-to-update rewrite for `add_to`, record rows only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) add_to: Option<RecordAddTo>,
    /// Obsidian agent mark for an open task match; omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) marks: Vec<Mark>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordFieldDisplay {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RecordAddTo {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) replacement: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct SourceRange {
    pub(super) start: usize,
    pub(super) end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct LinkedMatch {
    pub(super) key: String,
    pub(super) link: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Replacements {
    pub(super) relation_to: String,
    pub(super) parent: String,
    pub(super) dependency: String,
    pub(super) blocked_task: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ClosedJson {
    pub(super) status: String,
    pub(super) date: String,
    pub(super) days_ago: i64,
}

fn query_related(request: &QueryRequest) -> CaptureRelatedResult {
    query_related_in(
        &request.bob_dir,
        &request.query,
        request.days,
        request.limit,
        &request.exclude,
    )
}

pub(super) fn query_related_in(
    bob_dir: &Path,
    query: &str,
    days: u32,
    limit: usize,
    exclude: &[ExcludedTask],
) -> CaptureRelatedResult {
    let agents_config = current_agents_config();
    let discovery =
        corpus::discover_in(bob_dir, days, &agents_config.folder, exclude);
    let title = tokenize::display_title_in(
        query,
        &discovery.global_filter,
        None,
        &agents_config.folder,
    );
    let query_tokens = tokenize::tokenize(&title);
    let scores = score::cosine_scores(&query_tokens, &discovery.candidates);
    let ranked = bands::rank(
        &title,
        &query_tokens,
        &discovery.candidates,
        &scores,
        None,
        limit,
    );
    let mark_inputs: Vec<(Lane, &TaskAgentFacts)> = ranked
        .iter()
        .map(|ranked| {
            let lane = if ranked.candidate.open {
                Lane::of(
                    ranked.candidate.status_symbol,
                    ranked.candidate.status_type_enum,
                )
            } else {
                Lane::Other { closed: true }
            };
            (lane, &ranked.candidate.agent)
        })
        .collect();
    let marks_by_row =
        resolve_picker_marks(bob_dir, &agents_config, &mark_inputs);
    let matches = ranked
        .into_iter()
        .zip(marks_by_row)
        .map(|(ranked, marks)| RelatedMatch {
            key: ranked.candidate.key.clone(),
            band: ranked.band.as_str().to_string(),
            title: ranked.candidate.title.clone(),
            matched_ranges: ranked.matched_ranges,
            kind: ranked.candidate.kind_name().to_string(),
            status_symbol: ranked.candidate.status_symbol.to_string(),
            status_name: ranked.candidate.status_name.clone(),
            status_type: ranked.candidate.status_type.to_string(),
            closed: ranked.candidate.closed.as_ref().map(|closed| ClosedJson {
                status: closed.status.as_str().to_string(),
                date: task_fields_date(closed.date),
                days_ago: closed.days_ago,
            }),
            closed_at: ranked
                .candidate
                .closed
                .as_ref()
                .and_then(|closed| closed.at.clone()),
            route: ranked.candidate.route.clone(),
            locator: ranked.candidate.locator.clone(),
            note_path: ranked.candidate.note_path.clone(),
            target: ranked.candidate.target.display().to_string(),
            line: ranked.candidate.line,
            task_ref: ranked.candidate.task_ref.clone(),
            block_id: ranked.candidate.block_id.clone(),
            requires_block_id: None,
            block_id_suggestions: None,
            replacements: None,
            actions: None,
            default_action: None,
            score: Some(ranked.score),
            scope: None,
            record_type: None,
            stem: None,
            status: None,
            fields: None,
            add_to: None,
            marks,
        })
        .collect();
    CaptureRelatedResult {
        ok: true,
        schema_version: SCHEMA_VERSION,
        warnings: discovery.warnings,
        items: vec![RelatedItem {
            index: 0,
            mode: "task".to_string(),
            range: None,
            marker_at: None,
            route_range: None,
            discard_range: None,
            matches,
            linked: None,
        }],
    }
}

fn task_fields_date(date: chrono::NaiveDate) -> String {
    super::task_fields::format_calendar_date(date)
}

fn print_success(result: &CaptureRelatedResult, output_format: OutputFormat) {
    match output_format {
        OutputFormat::Human => print_human(result, &Styler::detect()),
        OutputFormat::Json => {
            println!(
                "{}",
                serde_json::to_string(result)
                    .expect("serialize capture-related result")
            );
        }
    }
}

fn print_human(result: &CaptureRelatedResult, styler: &Styler) {
    if result.items.is_empty() {
        println!("{}", styler.dim("No similar tasks."));
        print_warnings(result, styler);
        return;
    }
    let item_count = result.items.len();
    for (position, item) in result.items.iter().enumerate() {
        println!(
            "{}  {}",
            styler.cyan(&format!("{}/{}", position + 1, item_count)),
            styler.dim(&item.mode)
        );
        if item.matches.is_empty() {
            println!("  {}", styler.dim("no matches"));
            continue;
        }
        for related in &item.matches {
            let title =
                bold_title(&related.title, &related.matched_ranges, styler);
            let tag = band_tag(related);
            let locator = if related.scope.as_deref() == Some("record") {
                let mut parts = vec![related.locator.clone()];
                if let Some(status) = related.status.as_deref()
                    && !status.is_empty()
                {
                    parts.push(status.to_string());
                }
                if let Some(fields) = related.fields.as_deref() {
                    for field in fields.iter().take(2) {
                        if !field.value.is_empty() {
                            parts.push(field.value.clone());
                        }
                    }
                }
                parts.join(" · ")
            } else if related.status_name.is_empty() {
                related.locator.clone()
            } else {
                format!("{} · {}", related.locator, related.status_name)
            };
            let score = related
                .score
                .map(|score| format!("   {}", styler.dim(&score_bar(score))))
                .unwrap_or_default();
            println!(
                "  {}  {}   ( {} )   {}{}",
                styler.cyan(&related.status_symbol),
                title,
                styler.yellow(&tag),
                styler.dim(&locator),
                score,
            );
        }
        println!();
    }
    print_warnings(result, styler);
}

fn print_warnings(result: &CaptureRelatedResult, styler: &Styler) {
    if result.warnings.is_empty() {
        return;
    }
    println!("  {}", styler.dim("Warnings"));
    for warning in &result.warnings {
        println!("    {}", styler.yellow(warning));
    }
}

fn band_tag(related: &RelatedMatch) -> String {
    match related.band.as_str() {
        "same_title" => "Same title".to_string(),
        "possible_duplicate" => "Possible duplicate".to_string(),
        "similar" => "Similar".to_string(),
        "closed_duplicate" => related
            .closed
            .as_ref()
            .map(|closed| {
                let status = if closed.status == "canceled" {
                    "Canceled"
                } else {
                    "Done"
                };
                format!("{status} {}d ago", closed.days_ago)
            })
            .unwrap_or_else(|| "Closed duplicate".to_string()),
        "hold" => "Hold".to_string(),
        other => other.to_string(),
    }
}

fn bold_title(
    title: &str,
    ranges: &[(usize, usize)],
    styler: &Styler,
) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    for &(start, end) in ranges {
        if start < cursor || end > title.len() || start >= end {
            continue;
        }
        if !title.is_char_boundary(start) || !title.is_char_boundary(end) {
            continue;
        }
        out.push_str(&title[cursor..start]);
        out.push_str(&styler.bold(&title[start..end]));
        cursor = end;
    }
    out.push_str(&title[cursor..]);
    out
}

fn score_bar(score: f64) -> String {
    let filled = ((score * 10.0).round() as usize).min(10);
    let bar: String = (0..10)
        .map(|index| if index < filled { '█' } else { '░' })
        .collect();
    format!("{bar}  {score:.3}")
}

fn print_error(message: &str, output_format: OutputFormat, code: i32) -> i32 {
    match output_format {
        OutputFormat::Human => eprintln!("{COMMAND_NAME}: {message}"),
        OutputFormat::Json => {
            println!("{}", json!({ "ok": false, "error": message }))
        }
    }
    code
}

#[cfg(test)]
pub(crate) fn draft_related_json_for_test(
    bob_dir: &Path,
    draft: &str,
    now: &str,
) -> serde_json::Value {
    let _now = super::env::TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(std::ffi::OsStr::new(now)),
    )]);
    let result = draft::draft_related(&DraftRequest {
        bob_dir: bob_dir.to_path_buf(),
        days: 30,
        limit: 5,
        draft: draft.to_string(),
        exclude: Vec::new(),
    });
    serde_json::to_value(result).expect("serialize draft related result")
}

#[cfg(test)]
pub(crate) fn query_related_json_for_test(
    bob_dir: &Path,
    query: &str,
    now: &str,
) -> serde_json::Value {
    let _now = super::env::TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(std::ffi::OsStr::new(now)),
    )]);
    let result = query_related_in(bob_dir, query, 30, 5, &[]);
    serde_json::to_value(result).expect("serialize query related result")
}

#[cfg(test)]
pub(crate) fn related_body_opens_reset(bob_dir: &Path) {
    corpus::RELATED_BODY_OPENS.reset(bob_dir);
}

#[cfg(test)]
pub(crate) fn related_body_opens_get(bob_dir: &Path) -> usize {
    corpus::RELATED_BODY_OPENS.get(bob_dir)
}
