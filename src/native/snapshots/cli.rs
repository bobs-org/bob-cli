//! `bob snapshots list`, `show`, and `check`: the read-only commands.

use std::{
    collections::BTreeSet,
    ffi::OsString,
    io::{self, Write},
    path::PathBuf,
};

use clap::{
    builder::{NonEmptyStringValueParser, OsStringValueParser},
    Arg, ArgAction, ArgMatches, Command as ClapCommand,
};
use serde::Serialize;

use super::{
    drift,
    eligibility::{self, route_of, Eligible, Refusal},
    history::{self, SubjectHistory, VersionRow},
    measure, CAPABILITIES,
};
use crate::native::{
    env as bob_env,
    kept_versions::{self, Finding, SnapshotMode, SubjectKind, TextState},
    prose::snapshots::PendingReading,
    style::Styler,
};

const COMMAND_NAME: &str = "bob snapshots";

pub(crate) fn build_cli_list() -> ClapCommand {
    ClapCommand::new("bob snapshots list")
        .about("List kept versions and their reading copies (default)")
        .long_about(
            "List snapshot history: each subject's kept versions, oldest first, with the reading copies printed from them and how the live note has drifted since the latest version. \
             Without NOTE, every subject with history is listed. With NOTE, only its subject is listed, even when it has no history yet. \
             A track page or record lists its album's history, because an album is one subject; the live drift then names that page's own target. \
             A reading copy whose text was never kept is a `text not kept` row. \
             Reference, daily, period, bank, vault-root, and mail notes keep no snapshots and are refused with `not-eligible` (exit 2). \
             This command is read-only. Bare `bob snapshots` runs it without NOTE.",
        )
        .after_help(
            "Examples:\n  bob snapshots                                     Every subject with history\n  bob snapshots list sase_blog_contents             One note's versions and drift\n  bob snapshots list sase_blog_zettel/tracks/section/close\n                                                    The album's history, drift for Close\n  bob snapshots list -f json                        snapshots_v1 JSON\n\nExit codes:\n  0 history listed\n  2 unknown or refused NOTE, or the store could not be read\n\nSee docs/snapshots.md for the history and JSON contract.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            note_arg()
                .help("A vault note path, route, or unique stem; omit to list every subject"),
        )
}

pub(crate) fn build_cli_show() -> ClapCommand {
    ClapCommand::new("bob snapshots show")
        .about("Print one kept version's exact bytes")
        .long_about(
            "Write one kept version's verified bytes to stdout, exactly as they were kept. \
             VERSION is `vN` (its place in the history), `latest` (the newest kept version), or the version's stable id. \
             The file printed is the page NOTE names when the version keeps it (a record), and otherwise the subject note; `-F` names any other kept file, such as an album record or an embedded note. \
             A damaged version, a `text not kept` row, or a file the version did not keep prints nothing and exits 2. Kept bytes are never rebuilt from live files or a PDF.",
        )
        .after_help(
            "Examples:\n  bob snapshots show sase_blog_contents v2 > draft.md\n  bob snapshots show sase_blog_zettel latest\n  bob snapshots show sase_blog_zettel v3 -F sase_blog_zettel/monorepo_tools_are_trending.md\n\nExit codes:\n  0 the bytes were written\n  2 unknown or refused NOTE, unknown VERSION, damaged or unkept text, or a file the version did not keep\n\nSee docs/snapshots.md for the version selectors.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(
            Arg::new("file")
                .short('F')
                .long("file")
                .value_name("PATH")
                .value_parser(NonEmptyStringValueParser::new())
                .help("Print this kept file (a vault path or route) instead of the default"),
        )
        .arg(help_arg())
        .arg(
            note_arg()
                .required(true)
                .help("A vault note path, route, or unique stem"),
        )
        .arg(
            Arg::new("version")
                .value_name("VERSION")
                .required(true)
                .value_parser(NonEmptyStringValueParser::new())
                .help("vN, latest, or a version id"),
        )
}

pub(crate) fn build_cli_check() -> ClapCommand {
    ClapCommand::new("bob snapshots check")
        .about("Check the snapshot stores for damage and leftovers")
        .long_about(
            "Check both snapshot stores (the legacy prose store and the notes store): damaged versions whose bytes no longer match their manifest, kept versions no live note claims (unattached or ambiguous), half-published `.tmp` folders left by an interrupted keep, and missing vault Git rules a store needs to sync byte for byte. \
             Nothing is repaired. Exits 1 when anything is found, 0 when the stores are clean. This command is read-only.",
        )
        .after_help(
            "Examples:\n  bob snapshots check\n  bob snapshots check -f json\n\nExit codes:\n  0 no problems found\n  1 at least one finding\n  2 usage error\n\nSee docs/snapshots.md for each finding.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    parse(build_cli_list(), args).map_or_else(|code| code, |m| list(&m))
}

pub(crate) fn run_show(args: Vec<OsString>) -> i32 {
    parse(build_cli_show(), args).map_or_else(|code| code, |m| show(&m))
}

pub(crate) fn run_check(args: Vec<OsString>) -> i32 {
    parse(build_cli_check(), args).map_or_else(|code| code, |m| check(&m))
}

pub(super) fn parse(
    mut command: ClapCommand,
    args: Vec<OsString>,
) -> Result<ArgMatches, i32> {
    let name = command.get_name().to_owned();
    command
        .try_get_matches_from_mut(
            std::iter::once(OsString::from(name)).chain(args),
        )
        .map_err(print_clap_error)
}

#[derive(Serialize)]
struct ListReport {
    schema_version: u8,
    command: &'static str,
    capabilities: &'static [&'static str],
    /// The page NOTE named, vault-relative.
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    /// That page's route: the print target `keep` would print.
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    subjects: Vec<SubjectHistory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ErrorReport>,
}

#[derive(Serialize)]
struct ErrorReport {
    code: &'static str,
    message: String,
    /// The refused kind, for `not-eligible`.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
}

impl ErrorReport {
    fn from_refusal(refusal: &Refusal) -> Self {
        Self {
            code: refusal.code(),
            message: refusal.message(),
            kind: refusal.refused_kind().map(|kind| kind.key()),
        }
    }
}

fn list(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = is_json(matches);
    let report = |subjects, note: Option<&Eligible>, error| ListReport {
        schema_version: 1,
        command: "snapshots.list",
        capabilities: CAPABILITIES,
        note: note.map(|eligible| eligible.target.clone()),
        target: note.map(|eligible| eligible.target_route().to_string()),
        subjects,
        error,
    };
    let fail = |error: ErrorReport| {
        if json {
            print_json(&report(Vec::new(), None, Some(error)));
        } else {
            eprintln!("{COMMAND_NAME}: {}", error.message);
        }
        2
    };
    let read_failure = |message: String| ErrorReport {
        code: "history-unreadable",
        message,
        kind: None,
    };
    let (subjects, eligible) = match matches.get_one::<String>("note") {
        Some(note) => {
            let eligible = match eligibility::resolve(&bob_dir, note) {
                Ok(eligible) => eligible,
                Err(refusal) => {
                    return fail(ErrorReport::from_refusal(&refusal))
                }
            };
            let mut history = match history::for_subject(&bob_dir, &eligible) {
                Ok(history) => history,
                Err(message) => return fail(read_failure(message)),
            };
            let mut targets = targets_of(&history);
            targets.insert(eligible.target_route().to_string());
            history.live = drift::live(&bob_dir, &history, &targets);
            (vec![history], Some(eligible))
        }
        None => {
            let mut histories = match history::all(&bob_dir) {
                Ok(histories) => histories,
                Err(message) => return fail(read_failure(message)),
            };
            for history in &mut histories {
                let targets = targets_of(history);
                history.live = drift::live(&bob_dir, history, &targets);
            }
            (histories, None)
        }
    };
    if json {
        print_json(&report(subjects, eligible.as_ref(), None));
    } else {
        print_human(&subjects, eligible.as_ref(), &Styler::detect());
    }
    0
}

/// The subject itself and every target it has printed.
fn targets_of(history: &SubjectHistory) -> BTreeSet<String> {
    std::iter::once(route_of(&history.subject))
        .chain(history.reading_targets())
        .map(str::to_string)
        .collect()
}

fn print_human(
    subjects: &[SubjectHistory],
    eligible: Option<&Eligible>,
    styler: &Styler,
) {
    if subjects.is_empty() {
        println!("{}", styler.dim("No snapshot history yet."));
        return;
    }
    for (index, history) in subjects.iter().enumerate() {
        if index > 0 {
            println!();
        }
        print_subject(history, eligible, styler);
    }
}

fn print_subject(
    history: &SubjectHistory,
    eligible: Option<&Eligible>,
    styler: &Styler,
) {
    println!(
        "{}  {}",
        styler.bold(&history.subject),
        styler.dim(kind_label(history.kind))
    );
    if history.versions.is_empty() {
        println!("  {}", styler.dim("no versions or reading copies yet"));
    }
    for row in &history.versions {
        print_row(row, styler);
    }
    print_live(history, eligible, styler);
}

fn print_row(row: &VersionRow, styler: &Styler) {
    let mut facts = vec![row.captured.clone()];
    if let Some(label) = &row.label {
        facts.push(format!("“{label}”"));
    }
    if let Some(measure_row) = row.measure {
        let mut shown = measure::shown(kept_versions::Measure {
            unit: measure_row.unit,
            value: measure_row.value,
        });
        if let Some(delta) = measure_row.delta.filter(|delta| *delta != 0) {
            shown.push_str(&format!(
                " ({})",
                measure::shown_delta(measure_row.unit, delta)
            ));
        }
        facts.push(shown);
    }
    if let Some(changes) = row.members.and_then(|members| members.shown()) {
        facts.push(changes);
    }
    if row.mode == Some(SnapshotMode::MarkdownOnly) {
        facts.push("md only".to_string());
    }
    facts.push(match row.text {
        TextState::Kept => styler.green("text kept"),
        TextState::Damaged => styler.red("damaged"),
        TextState::NotKept => styler.yellow("text not kept"),
    });
    println!(
        "  {}  {}",
        styler.bold(&format!("v{}", row.ordinal)),
        facts.join(&styler.dim(" · "))
    );
    for reading in &row.readings {
        let mut about = vec![reading.target.clone()];
        about.extend(reading.status.clone());
        if !reading.options.is_empty() {
            about.push(reading.options.join(", "));
        }
        println!(
            "      {}  {}  {}",
            styler.dim("reading"),
            reading.path,
            styler.dim(&about.join(" · "))
        );
    }
    match row.pending {
        Some(PendingReading::Queued) => println!(
            "      {}  waiting to file on this host",
            styler.dim("reading"),
        ),
        Some(PendingReading::Elsewhere) => println!(
            "      {}  made on another host, not here yet",
            styler.dim("reading"),
        ),
        None => {}
    }
}

fn print_live(
    history: &SubjectHistory,
    eligible: Option<&Eligible>,
    styler: &Styler,
) {
    let label = styler.dim("live");
    let Some(live) = &history.live else {
        println!("  {label}  {}", styler.dim("not in the vault"));
        return;
    };
    let ordinal_of = |id: &str| {
        history
            .versions
            .iter()
            .find(|row| row.id == id)
            .map(|row| format!("v{}", row.ordinal))
            .unwrap_or_else(|| id.to_string())
    };
    let Some(latest) = history.latest_kept() else {
        println!("  {label}  {}", styler.yellow("no kept version yet"));
        return;
    };
    let latest_name = format!("v{}", latest.ordinal);
    let mut facts = Vec::new();
    if live.changed {
        facts.push(styler.yellow(&format!("changed since {latest_name}")));
    } else {
        facts.push(styler.green(&format!("unchanged since {latest_name}")));
    }
    if let (Some(delta), Some(unit)) = (
        live.measure_delta.filter(|delta| *delta != 0),
        latest.measure.map(|measure| measure.unit),
    ) {
        facts.push(measure::shown_delta(unit, delta));
    }
    if let Some(changes) = live.members.and_then(|members| members.shown()) {
        facts.push(changes);
    }
    println!("  {label}  {}", facts.join(&styler.dim(" · ")));
    let subject_route = route_of(&history.subject);
    let focus = eligible.map(Eligible::target_route);
    for (target, drift) in &live.targets {
        if target == subject_route && focus != Some(target.as_str()) {
            continue;
        }
        let state = match (&drift.unchanged_since, drift.changed) {
            (Some(since), false) => {
                styler.green(&format!("unchanged since {}", ordinal_of(since)))
            }
            _ => styler.yellow(&format!("changed since {latest_name}")),
        };
        println!("        {target}  {state}");
    }
}

fn kind_label(kind: SubjectKind) -> &'static str {
    match kind {
        SubjectKind::Prose => "prose",
        SubjectKind::Album => "album",
        SubjectKind::Project => "project",
        SubjectKind::Area => "area",
        SubjectKind::Notebook => "notebook",
        SubjectKind::Note => "note",
        SubjectKind::Unknown => "unknown kind",
    }
}

fn show(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let note = matches.get_one::<String>("note").expect("NOTE is required");
    let selector = matches
        .get_one::<String>("version")
        .expect("VERSION is required");
    let refuse = |message: String| {
        eprintln!("{COMMAND_NAME}: {message}");
        2
    };
    let eligible = match eligibility::resolve(&bob_dir, note) {
        Ok(eligible) => eligible,
        Err(refusal) => return refuse(refusal.message()),
    };
    let history = match history::for_subject(&bob_dir, &eligible) {
        Ok(history) => history,
        Err(message) => return refuse(message),
    };
    let row = if selector == "latest" {
        history.latest_kept()
    } else {
        let mut hits = history
            .versions
            .iter()
            .filter(|row| row.selected_by(selector));
        match (hits.next(), hits.next()) {
            (Some(row), None) => Some(row),
            _ => None,
        }
    };
    let Some(row) = row else {
        return refuse(format!(
            "{selector:?} is not a kept version of {}; run `bob snapshots list {}`",
            history.subject,
            route_of(&history.subject)
        ));
    };
    if !row.is_kept() {
        let state = match row.text {
            TextState::Damaged => "damaged",
            _ => "text not kept",
        };
        return refuse(format!(
            "v{} of {} has no verified kept text ({state})",
            row.ordinal, history.subject
        ));
    }
    let path = match matches.get_one::<String>("file") {
        Some(file) => {
            let wanted = route_of(file.trim().trim_start_matches("./"));
            match row.files.iter().find(|kept| route_of(&kept.path) == wanted) {
                Some(kept) => kept.path.clone(),
                None => {
                    let kept = row
                        .files
                        .iter()
                        .map(|kept| kept.path.as_str())
                        .collect::<Vec<_>>();
                    return refuse(format!(
                        "v{} of {} did not keep {file}; it keeps {}",
                        row.ordinal,
                        history.subject,
                        kept.join(", ")
                    ));
                }
            }
        }
        None if row.file_bytes(&eligible.target).is_some() => {
            eligible.target.clone()
        }
        None => match row.subject_file() {
            Some(kept) => kept.path.clone(),
            None => {
                return refuse(format!(
                    "v{} of {} keeps no subject file",
                    row.ordinal, history.subject
                ))
            }
        },
    };
    let Some(bytes) = row.file_bytes(&path) else {
        return refuse(format!("v{} has no readable {path}", row.ordinal));
    };
    match io::stdout().write_all(bytes) {
        Ok(()) => 0,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(error) => refuse(format!("write kept text: {error}")),
    }
}

#[derive(Serialize)]
struct CheckReport {
    schema_version: u8,
    command: &'static str,
    ok: bool,
    findings: Vec<Finding>,
}

fn check(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let findings = kept_versions::findings(&bob_dir);
    let code = i32::from(!findings.is_empty());
    if is_json(matches) {
        print_json(&CheckReport {
            schema_version: 1,
            command: "snapshots.check",
            ok: findings.is_empty(),
            findings,
        });
        return code;
    }
    let styler = Styler::detect();
    if findings.is_empty() {
        println!("{}", styler.green("snapshots: no problems found"));
        return code;
    }
    for finding in &findings {
        let path = finding
            .path
            .as_deref()
            .map(|path| format!("  {path}"))
            .unwrap_or_default();
        println!(
            "{}  {}{path}\n    {}",
            styler.yellow(finding.code),
            styler.dim(finding.store_label()),
            finding.message
        );
    }
    println!(
        "{}",
        styler.dim(&format!(
            "{} finding(s); nothing was repaired",
            findings.len()
        ))
    );
    code
}

pub(super) fn print_json<T: Serialize>(value: &T) {
    match serde_json::to_string(value) {
        Ok(text) => println!("{text}"),
        Err(error) => eprintln!("{COMMAND_NAME}: serialize JSON: {error}"),
    }
}

pub(super) fn is_json(matches: &ArgMatches) -> bool {
    matches.get_one::<String>("format").map(String::as_str) == Some("json")
}

pub(super) fn vault_from(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

pub(super) fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .short('b')
        .long("bob-dir")
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

pub(super) fn format_arg() -> Arg {
    Arg::new("format")
        .short('f')
        .long("format")
        .value_name("FORMAT")
        .default_value("human")
        .value_parser(["human", "json"])
        .help("Output format: human or json")
}

pub(super) fn help_arg() -> Arg {
    Arg::new("help")
        .short('h')
        .long("help")
        .action(ArgAction::Help)
        .help("Show help")
}

pub(super) fn note_arg() -> Arg {
    Arg::new("note")
        .value_name("NOTE")
        .value_parser(NonEmptyStringValueParser::new())
        .value_hint(clap::ValueHint::Other)
}

pub(super) fn print_clap_error(error: clap::Error) -> i32 {
    let code = error.exit_code();
    if let Err(print_error) = error.print()
        && print_error.kind() != io::ErrorKind::BrokenPipe
    {
        eprintln!(
            "{COMMAND_NAME}: failed to print command-line error: {print_error}"
        );
    }
    code
}
