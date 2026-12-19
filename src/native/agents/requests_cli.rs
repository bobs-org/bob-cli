//! `bob agents requests`: the read-only request contract.
//!
//! Prints every live task tagged with the reserved request family, or the
//! one task `--task` names, as `schema_version: 1` records. Nothing is
//! written: no vault byte, no vault-sync, no commit. See `docs/agents.md`.

use std::ffi::OsString;

use clap::{Arg, ArgMatches, Command as ClapCommand};
use serde_json::{json, Value};

use super::{
    cli::{
        bob_dir_arg, format_arg, help_arg, open_vault, output_format, parse,
        report_error, OutputFormat, ENVIRONMENT_HELP,
    },
    model::SCHEMA_VERSION,
    requests::{
        request_for_note_line, request_for_task, request_image_for_task,
        scan_requests, ChainEntry, Request, RequestError, RequestScan,
    },
    store::{require_dispatch_writer, AgentsError},
};
use crate::native::{
    req_instants::req_birth_suffix,
    style::{pad_right, terminal_width, truncate, Styler},
    task_fields::parse_strict_local_minute,
};

pub(crate) const COMMAND_REQUESTS: &str = "bob agents requests";

/// Build the `bob agents requests` command.
pub(crate) fn requests_command() -> ClapCommand {
    ClapCommand::new(COMMAND_REQUESTS)
        .about("List live tasks tagged #agent, #agent_plan, or #agent_research")
        .long_about(
            "List every live task whose own line carries a reserved request \
             tag (#agent, #agent_plan, #agent_research) as one record: a \
             stable locator, a digest of the task block, the lane, the \
             request mode, the residence note and its parent chain, a \
             quoted snapshot (title, requirements, notes, images), flags \
             (gmail, recurring, prj_line), and the agent links already on \
             the line. Ready, Next, and In Progress tasks are eligible; \
             Blocked tasks are listed with their reason but are not \
             eligible; Done and Cancelled tasks are never listed. --task \
             reports exactly one task, tagged or not; --note with --line \
             reports the task on one note line, tagged or not. On a targeted \
             JSON request, --image-index with --expect reads one bounded, \
             task-owned image only on the configured dispatch writer. The \
             command is read-only and knows nothing about SASE: routing a \
             request to a project is the bridge's job. See docs/agents.md.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents requests\n  \
             bob agents requests -f json\n  \
             bob agents requests -t bob:gkeep-images -f json\n  \
             bob agents requests -t bob:gkeep-images -f json -i 1 -e 1a2b3c4d5e6f\n  \
             bob agents requests -t 'work.md@1a2b3c4d'\n  \
             bob agents requests -n work.md -l 12 -f json\n\n\
             Locators (-t):\n  \
             note:block-id, [[note#^block-id]], path#^block-id, or path@hex8[~N]\n  \
             --note PATH with --line N names the task on line N of PATH\n\n\
             {ENVIRONMENT_HELP}\n\n\
             Exit codes:\n  \
             0  listed (possibly empty), or the task was found\n  \
             1  vault I/O failure\n  \
             2  usage or configuration error, or a bad, missing, or \
             ambiguous --task or --note/--line locator\n\n\
             3  --expect does not match the current task block digest\n\n\
             See docs/agents.md."
        ))
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(
            Arg::new("expect")
                .long("expect")
                .short('e')
                .value_name("DIGEST")
                .requires("image-index")
                .help("Require this current task block digest for an image read"),
        )
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("image-index")
                .long("image-index")
                .short('i')
                .value_name("N")
                .value_parser(clap::value_parser!(usize))
                .requires_all(["task", "expect"])
                .help("Read one 1-based image from this targeted task (JSON only)"),
        )
        .arg(
            Arg::new("line")
                .long("line")
                .short('l')
                .value_name("N")
                .value_parser(clap::value_parser!(usize))
                .requires("note")
                .conflicts_with("task")
                .help("1-based line of the task in --note"),
        )
        .arg(
            Arg::new("note")
                .long("note")
                .short('n')
                .value_name("PATH")
                .requires("line")
                .conflicts_with("task")
                .help("Vault-relative Markdown note holding the task"),
        )
        .arg(
            Arg::new("task")
                .long("task")
                .short('t')
                .value_name("LOCATOR")
                .conflicts_with("note")
                .conflicts_with("line")
                .help("Report this one task, tagged or not"),
        )
}

/// Run `bob agents requests`.
pub(crate) fn run_requests(args: Vec<OsString>) -> i32 {
    match parse(requests_command(), COMMAND_REQUESTS, args) {
        Ok(matches) => execute(&matches),
        Err(code) => code,
    }
}

fn agents_error(error: RequestError) -> AgentsError {
    AgentsError {
        code: error.code,
        message: error.message,
        exit_code: error.exit_code,
    }
}

fn execute(matches: &ArgMatches) -> i32 {
    let format = output_format(matches);
    let vault = match open_vault(matches) {
        Ok(vault) => vault,
        Err(error) => {
            return report_error(COMMAND_REQUESTS, format, None, &error)
        }
    };
    if let Some(index) = matches.get_one::<usize>("image-index") {
        if format != OutputFormat::Json {
            return report_error(
                COMMAND_REQUESTS,
                format,
                None,
                &AgentsError::refused(
                    "image_json_required",
                    "--image-index requires --format json".to_owned(),
                ),
            );
        }
        if let Err(error) = require_dispatch_writer() {
            return report_error(COMMAND_REQUESTS, format, None, &error);
        }
        let locator = matches
            .get_one::<String>("task")
            .expect("clap requires --task with --image-index");
        let expect = matches
            .get_one::<String>("expect")
            .expect("clap requires --expect with --image-index");
        let (request, warnings, image) = match request_image_for_task(
            &vault.root,
            &vault.folder,
            locator,
            expect,
            *index,
        ) {
            Ok(result) => result,
            Err(error) => {
                return report_error(
                    COMMAND_REQUESTS,
                    format,
                    None,
                    &agents_error(error),
                );
            }
        };
        println!(
            "{}",
            json!({
                "ok": true,
                "schema_version": SCHEMA_VERSION,
                "request": request,
                "image": image,
                "warnings": warnings,
            })
        );
        return 0;
    }
    if let Some(locator) = matches.get_one::<String>("task") {
        let (request, warnings) =
            match request_for_task(&vault.root, &vault.folder, locator) {
                Ok(found) => found,
                Err(error) => {
                    return report_error(
                        COMMAND_REQUESTS,
                        format,
                        None,
                        &agents_error(error),
                    );
                }
            };
        if format == OutputFormat::Json {
            println!(
                "{}",
                json!({
                    "ok": true,
                    "schema_version": SCHEMA_VERSION,
                    "request": request,
                    "warnings": warnings,
                })
            );
        } else {
            print!("{}", detail_text(&request, &warnings, &Styler::detect()));
        }
        return 0;
    }
    if let (Some(note), Some(line)) = (
        matches.get_one::<String>("note"),
        matches.get_one::<usize>("line"),
    ) {
        let (request, warnings) = match request_for_note_line(
            &vault.root,
            &vault.folder,
            note,
            *line,
        ) {
            Ok(found) => found,
            Err(error) => {
                return report_error(
                    COMMAND_REQUESTS,
                    format,
                    None,
                    &agents_error(error),
                );
            }
        };
        if format == OutputFormat::Json {
            println!(
                "{}",
                json!({
                    "ok": true,
                    "schema_version": SCHEMA_VERSION,
                    "request": request,
                    "warnings": warnings,
                })
            );
        } else {
            print!("{}", detail_text(&request, &warnings, &Styler::detect()));
        }
        return 0;
    }
    let scan = match scan_requests(&vault.root, &vault.folder) {
        Ok(scan) => scan,
        Err(error) => {
            return report_error(
                COMMAND_REQUESTS,
                format,
                None,
                &agents_error(error),
            );
        }
    };
    if format == OutputFormat::Json {
        let requests: Vec<Value> =
            scan.requests.iter().map(|request| json!(request)).collect();
        println!(
            "{}",
            json!({
                "ok": true,
                "schema_version": SCHEMA_VERSION,
                "count": scan.requests.len(),
                "eligible": eligible_count(&scan),
                "requests": requests,
                "warnings": scan.warnings,
            })
        );
        return 0;
    }
    print!("{}", list_text(&scan, &Styler::detect()));
    0
}

fn eligible_count(scan: &RequestScan) -> usize {
    scan.requests
        .iter()
        .filter(|request| request.eligible)
        .count()
}

// ------------------------------------------------------------------ text

fn lane_label(request: &Request) -> String {
    let base = match request.lane {
        "ready" => "○ ready",
        "next" => "● next",
        "in_progress" => "◑ in progress",
        "blocked" => "? blocked",
        "done" => "✓ done",
        "cancelled" => "⊘ cancelled",
        _ => "· other",
    };
    match request.blocked_reason {
        Some(reason) => format!("{base} · {reason}"),
        None => base.to_owned(),
    }
}

fn paint_lane(styler: &Styler, request: &Request, text: &str) -> String {
    match request.lane {
        "in_progress" => styler.cyan(text),
        "next" => styler.green(text),
        "blocked" => styler.yellow(text),
        "ready" => text.to_owned(),
        _ => styler.dim(text),
    }
}

/// `gmail`, `recurring`, and `^prj` for one request.
fn flag_words(request: &Request) -> Vec<String> {
    let mut words = Vec::new();
    if request.flags.gmail {
        words.push("gmail".to_owned());
    }
    if request.flags.recurring {
        words.push("recurring".to_owned());
    }
    if request.flags.prj_line {
        words.push("^prj".to_owned());
    }
    words
}

/// `🤖 stem` for every agent link already on the line.
fn agent_words(request: &Request) -> Vec<String> {
    request
        .agent_links
        .iter()
        .map(|link| format!("🤖 {}", link.stem))
        .collect()
}

/// Flags then agent links, for the one-line list row.
fn extras(request: &Request) -> Vec<String> {
    let mut extras = flag_words(request);
    extras.extend(agent_words(request));
    extras
}

fn list_text(scan: &RequestScan, styler: &Styler) -> String {
    let mut out = String::new();
    if scan.requests.is_empty() {
        out.push_str(
            "No agent requests: no live task carries #agent, #agent_plan, \
             or #agent_research.\n",
        );
    } else {
        out.push_str(&format!(
            "{}\n",
            styler.bold(&format!(
                "{} {} · {} eligible",
                scan.requests.len(),
                if scan.requests.len() == 1 {
                    "request"
                } else {
                    "requests"
                },
                eligible_count(scan)
            ))
        ));
        let lane_width = scan
            .requests
            .iter()
            .map(|request| lane_label(request).chars().count())
            .max()
            .unwrap_or(0);
        let mode_width = scan
            .requests
            .iter()
            .map(|request| request.mode.unwrap_or("—").chars().count())
            .max()
            .unwrap_or(0);
        for request in &scan.requests {
            let extras = extras(request).join(" · ");
            let suffix = if extras.is_empty() {
                String::new()
            } else {
                format!("  {extras}")
            };
            let budget = terminal_width().saturating_sub(
                lane_width
                    + mode_width
                    + request.locator.chars().count()
                    + suffix.chars().count()
                    + 8,
            );
            out.push_str(&format!(
                "  {}  {}  {}  {}{}\n",
                paint_lane(
                    styler,
                    request,
                    &pad_right(&lane_label(request), lane_width)
                ),
                pad_right(request.mode.unwrap_or("—"), mode_width),
                truncate(&request.snapshot.title, budget.max(16)),
                styler.dim(&request.locator),
                styler.yellow(&suffix),
            ));
        }
    }
    for warning in &scan.warnings {
        out.push_str(&format!("{}: {warning}\n", styler.warning_prefix()));
    }
    out
}

fn chain_text(chain: &[ChainEntry]) -> String {
    chain
        .iter()
        .map(|entry| {
            let mut facts = vec![entry.kind.to_owned()];
            if !entry.project_name_aliases.is_empty() {
                facts.push(format!(
                    "aka {}",
                    entry.project_name_aliases.join(", ")
                ));
            }
            if let Some(project) = &entry.sase_project {
                facts.push(format!("sase_project {project}"));
            }
            format!("{} ({})", entry.stem, facts.join(", "))
        })
        .collect::<Vec<_>>()
        .join(" → ")
}

fn detail_text(
    request: &Request,
    warnings: &[String],
    styler: &Styler,
) -> String {
    let mut out = format!("{}\n", styler.bold(&request.locator));
    let flags = flag_words(request);
    let agents = agent_words(request);
    let rows: Vec<(&str, Option<String>)> = vec![
        ("title", Some(request.snapshot.title.clone())),
        (
            "lane",
            Some(paint_lane(styler, request, &lane_label(request))),
        ),
        (
            "eligible",
            Some(if request.eligible { "yes" } else { "no" }.to_owned()),
        ),
        (
            "mode",
            Some(request.mode.unwrap_or("— (untagged)").to_owned()),
        ),
        (
            "line",
            Some(format!("{}:{}", request.residence, request.line)),
        ),
        ("digest", Some(request.digest.clone())),
        ("chain", Some(chain_text(&request.parent_chain))),
        ("flags", (!flags.is_empty()).then(|| flags.join(" · "))),
        ("agents", (!agents.is_empty()).then(|| agents.join(" · "))),
    ];
    for (label, value) in rows {
        if let Some(value) = value {
            out.push_str(&format!(
                "  {} {value}\n",
                styler.dim(&pad_right(label, 9))
            ));
        }
    }
    let snapshot = &request.snapshot;
    if !snapshot.reqs.is_empty() {
        // Req birth-minute labels read from the current Bob day.
        let today = crate::native::env::current_datetime().date();
        out.push_str(&format!("{}\n", styler.bold("Requirements")));
        for req in &snapshot.reqs {
            let indent = "  ".repeat(req.depth);
            let state = if req.state == "pending" {
                String::new()
            } else {
                styler.dim(&format!(" ({})", req.state))
            };
            let added = req_birth_suffix(
                req.created_at
                    .as_deref()
                    .and_then(parse_strict_local_minute),
                today,
            )
            .map(|added| styler.dim(&added))
            .unwrap_or_default();
            out.push_str(&format!(
                "{indent}{}. {}{added}{state}\n",
                req.n, req.text
            ));
        }
    }
    if !snapshot.notes.is_empty() {
        out.push_str(&format!("{}\n", styler.bold("Notes")));
        for note in &snapshot.notes {
            let indent = "  ".repeat(note.depth);
            let stamp = note
                .stamp
                .as_deref()
                .map(|stamp| format!("{} ", styler.dim(stamp)))
                .unwrap_or_default();
            out.push_str(&format!("{indent}- {stamp}{}\n", note.text));
        }
    }
    if !snapshot.images.is_empty() {
        out.push_str(&format!("{}\n", styler.bold("Images")));
        for image in &snapshot.images {
            out.push_str(&format!("  - {image}\n"));
        }
    }
    for warning in warnings {
        out.push_str(&format!("{}: {warning}\n", styler.warning_prefix()));
    }
    out
}
