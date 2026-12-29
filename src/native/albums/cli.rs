//! `bob albums` list and check commands.

use std::{ffi::OsString, path::PathBuf};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};

use super::{
    create::CreateRequest, create_run, output, registry::AlbumRegistry, report,
    sync, update::run as update_run,
};
use crate::native::{
    env as bob_env, notebooks::snapshot::VaultSnapshot,
    records::cli::open_in_obsidian,
};

const COMMAND_NAME: &str = "bob albums";

fn print_clap_error(error: clap::Error) -> i32 {
    let code = error.exit_code();
    if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!(
            "{COMMAND_NAME}: failed to print command-line error: {print_error}"
        );
    }
    code
}

pub(crate) fn run_list(args: Vec<OsString>) -> i32 {
    let mut command = build_cli_list();
    let name = command.get_name().to_owned();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(name)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    execute_list(&matches)
}

pub(crate) fn run_check(args: Vec<OsString>) -> i32 {
    let mut command = build_cli_check();
    let name = command.get_name().to_owned();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(name)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    execute_check(&matches)
}

pub(crate) fn run_sync(args: Vec<OsString>) -> i32 {
    let mut command = build_cli_sync();
    let name = command.get_name().to_owned();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(name)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    execute_sync(&matches)
}

pub(crate) fn run_create(args: Vec<OsString>) -> i32 {
    let mut command = build_cli_create();
    let name = command.get_name().to_owned();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(name)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    execute_create(&matches)
}

pub(crate) fn run_update(args: Vec<OsString>) -> i32 {
    let mut command = build_cli_update();
    let name = command.get_name().to_owned();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(name)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    execute_update(&matches)
}

pub(crate) fn build_cli_list() -> ClapCommand {
    ClapCommand::new("bob albums list")
        .about("List albums grouped by root (default)")
        .long_about(
            "Albums grouped by root (and a group for vault-root albums), with titles, record counts, group counts, freshness, and issue markers. Pass `-a/--area` to show owned albums plus root-album slices for one area. The report also includes health for each generated `## Albums` owner catalog, including stale catalogs whose last album was removed. Run `bob albums sync` to repair catalog findings. This command is read-only. Bare `bob albums` runs this command.",
        )
        .after_help(
            "Examples:\n  bob albums\n  bob albums list\n  bob albums list -a dev\n  bob albums list -r body -f json\n\nSee docs/records.md for the album contract.",
        )
        .disable_help_flag(true)
        .arg(area_arg())
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(root_arg())
}

pub(crate) fn build_cli_check() -> ClapCommand {
    ClapCommand::new("bob albums check")
        .about("Check albums against the contract")
        .long_about(
            "Findings grouped by album and by owner catalog, plus an album/record/error/warning summary. A prose album also reports beats that need attention and sections with no heading in its note. Catalog warnings and damaged-region errors appear after album findings. Exits 1 on any error, 0 otherwise. This command is read-only.",
        )
        .after_help(
            "Examples:\n  bob albums check\n  bob albums check -f json\n\nSee docs/records.md for the album contract.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_sync() -> ClapCommand {
    ClapCommand::new("bob albums sync")
        .about("Repair generated records indexes, record walks, album catalogs, and tracks")
        .long_about(
            "Repair each album's generated [!records] index and stored track pages, each record's walk line, and each owner's generated `## Albums` catalog from one snapshot. A parent track is a chapter: its own records, then each subtrack as a nested `↓` section assembled from source records. A real run takes the shared vault lock, pre-syncs, guards album declarations, full record bodies used by tracks, track-directory membership, and the owner/ancestor/declaration inputs catalog rows use, then makes one scoped commit `albums: sync (N notes)` when any projection changes. Hand-edited track pages are never overwritten; Bob-written obsolete tracks are deleted with their exact bytes guarded. A no-op writes and commits nothing and skips post-sync. `--dry-run` plans diffs without a lock or sync cycle. Damaged albums, damaged walk lines, and damaged catalogs are left intact, healthy regions continue, and any damaged region or runtime failure exits 1.",
        )
        .after_help(
            "Examples:\n  bob albums sync\n  bob albums sync -d\n  bob albums sync -b ~/bob-work -f json\n\nSee docs/records.md for the index, catalog, track, and sync contract.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(help_arg())
}

pub(crate) fn build_cli_create() -> ClapCommand {
    ClapCommand::new("bob albums create")
        .about("Create an album with its Base and catalog rows")
        .long_about(
            "Create STEM.md at the vault root as an album owned by PARENT (an area, a project of any status, or the vault root), with its starter STEM.base and every affected owner catalog row, in one guarded write and one scoped `albums: create <stem>.md` commit. A vault-root parent scaffolds a required area field and writes no catalog rows on the vault root. STEM is lower-cased to a vault-root capture route. `-n` is required and follows the record noun rule; `-s` is required and a summary over 140 characters only warns. The title defaults to the humanized stem and the label to the noun-derived label. Validation or refusal exits 2.",
        )
        .after_help(
            "Examples:\n  bob albums create body eat -n restaurant -s 'Places to eat around here.'\n  bob albums create fun movies -n movie -s 'Films.' -t Movies -e '🎬'\n  bob albums create root podcasts -n podcast -s 'Shows.'\n  bob albums create body eat -n restaurant -s 'Places.' -d\n  bob albums create body eat -n restaurant -s 'Places.' -o\n\nSee docs/records.md for the album creation contract.",
        )
        .disable_help_flag(true)
        .arg(
            Arg::new("parent")
                .value_name("PARENT")
                .required(true)
                .help("Parent area, project, or vault root (stem or path)"),
        )
        .arg(
            Arg::new("stem")
                .value_name("STEM")
                .required(true)
                .help("Album stem; names <stem>.md, <stem>.base, and <stem>/"),
        )
        .arg(bob_dir_arg())
        .arg(dry_run_arg())
        .arg(
            Arg::new("emoji")
                .long("emoji")
                .short('e')
                .value_name("EMOJI")
                .help("One-line emoji for the album and its rows"),
        )
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("label")
                .long("label")
                .short('l')
                .value_name("LABEL")
                .help("One-line record label; defaults to the noun-derived label"),
        )
        .arg(
            Arg::new("noun")
                .long("noun")
                .short('n')
                .value_name("NOUN")
                .required(true)
                .help("Record noun matching [a-z][a-z0-9_]*"),
        )
        .arg(
            Arg::new("open")
                .long("open")
                .short('o')
                .action(ArgAction::SetTrue)
                .help("Open the new album in Obsidian after creating it"),
        )
        .arg(
            Arg::new("summary")
                .long("summary")
                .short('s')
                .value_name("SUMMARY")
                .required(true)
                .help("One-line summary of what the album collects"),
        )
        .arg(
            Arg::new("title")
                .long("title")
                .short('t')
                .value_name("TITLE")
                .help("One-line title; defaults to the humanized stem"),
        )
}

pub(crate) fn build_cli_update() -> ClapCommand {
    ClapCommand::new("bob albums update")
        .about("Update an album record schema through a guarded JSON envelope")
        .long_about(
            "Apply an ordered JSON schema envelope to one root album: validate ordered schema edits, preserve unrelated bytes, rebuild the generated index, replan affected record walk lines in the same transaction, and return safe inverse operations for Undo. The `walk_by.set` operation selects a declared single-value choices field for the walk order or uses null to unset it; the index keeps its independent ordering. The `prose.set` operation binds the album to one prose note, adds the beat fields and choices it lacks in the same write, and locks them until a null note unbinds it. A stem selects one root album, never a record noun fallback or an arbitrary path. `-i -` reads stdin, and omitted `-i` has the same meaning. A schema no-op previews without a lock or sync; a changed apply takes the shared vault lock, pre-syncs, replans fresh, and makes one scoped `albums: update <stem>.md` commit. Validation or semantic refusal exits 2; runtime, lock, or transaction failures exit 1.",
        )
        .after_help(
            "Examples:\n  bob albums update eat -i envelope.json\n  cat envelope.json | bob albums update eat\n  bob albums update eat -d -i envelope.json\n  bob albums update eat -f json -i envelope.json\n\nSee docs/records.md for the update request and result contract.",
        )
        .disable_help_flag(true)
        .arg(
            Arg::new("stem")
                .value_name("STEM")
                .required(true)
                .help("Album stem; names the root <stem>.md note"),
        )
        .arg(bob_dir_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("input")
                .long("input")
                .short('i')
                .value_name("FILE")
                .value_parser(OsStringValueParser::new())
                .help("JSON envelope file; - reads stdin (default)"),
        )
}

fn area_arg() -> Arg {
    Arg::new("area")
        .long("area")
        .short('a')
        .value_name("AREA")
        .help("Filter to owned albums and root-album slices for one area")
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .long("dry-run")
        .short('d')
        .action(ArgAction::SetTrue)
        .help("Print planned unified diffs; write nothing")
}

fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .default_value("human")
        .value_parser(["human", "json"])
        .help("Output format: human or json")
}

fn root_arg() -> Arg {
    Arg::new("root")
        .long("root")
        .short('r')
        .value_name("ROOT")
        .help("Filter to one computed root identity")
}

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

fn vault_from(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

fn format_is_json(matches: &ArgMatches) -> bool {
    matches.get_one::<String>("format").map(String::as_str) == Some("json")
}

fn root_filter(matches: &ArgMatches) -> Option<String> {
    matches
        .get_one::<String>("root")
        .map(|value| normalize_root(value))
}

fn area_filter(matches: &ArgMatches) -> Option<String> {
    matches.get_one::<String>("area").cloned()
}

fn normalize_root(value: &str) -> String {
    let trimmed = value.trim();
    let without_md = trimmed
        .strip_suffix(".md")
        .or_else(|| trimmed.strip_suffix(".MD"))
        .unwrap_or(trimmed);
    without_md.to_string()
}

fn load_report_with_snapshot(
    bob_dir: &std::path::Path,
) -> (report::AlbumReport, VaultSnapshot) {
    let snapshot = VaultSnapshot::load(bob_dir);
    let registry = AlbumRegistry::from_snapshot(bob_dir, &snapshot);
    let report = report::build_report(&registry, &snapshot);
    (report, snapshot)
}

fn print_io_errors(errors: &[String]) {
    for error in errors {
        eprintln!("{COMMAND_NAME}: {error}");
    }
}

fn execute_list(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let (mut report, snapshot) = load_report_with_snapshot(&bob_dir);
    print_io_errors(&report.io_errors);
    if !report.io_errors.is_empty() && !json {
        return 1;
    }
    if let Some(root) = root_filter(matches) {
        report.filter_root(&root);
    }
    let matched_area = area_filter(matches)
        .and_then(|area| report.filter_area(&area, &snapshot));
    if !report.io_errors.is_empty() {
        println!("{}", report.to_json());
        return 1;
    }
    if json {
        println!("{}", report.to_json());
        0
    } else {
        output::print_list(&report, &bob_dir, matched_area.as_deref());
        0
    }
}

fn execute_check(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let (report, _) = load_report_with_snapshot(&bob_dir);
    print_io_errors(&report.io_errors);
    if !report.io_errors.is_empty() && !json {
        return 1;
    }
    if !report.io_errors.is_empty() {
        println!("{}", report.to_json());
        return 1;
    }
    if json {
        println!("{}", report.to_json());
    } else {
        output::print_check(&report);
    }
    if report.counts.errors > 0 {
        1
    } else {
        0
    }
}

fn execute_sync(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let report = if matches.get_flag("dry-run") {
        sync::dry_run(&bob_dir)
    } else {
        sync::run_standalone(&bob_dir, json)
    };
    if json {
        println!("{}", report.to_json());
    } else {
        sync::print_human(&report);
    }
    report.exit_code()
}

fn execute_create(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let dry_run = matches.get_flag("dry-run");
    let text = |name: &str| {
        matches.get_one::<String>(name).cloned().unwrap_or_default()
    };
    let request = CreateRequest {
        parent: text("parent"),
        stem: text("stem"),
        noun: text("noun"),
        summary: text("summary"),
        title: matches.get_one::<String>("title").cloned(),
        label: matches.get_one::<String>("label").cloned(),
        emoji: matches.get_one::<String>("emoji").cloned(),
        now: bob_env::current_datetime(),
        timezone: bob_env::configured_timezone(),
    };
    let mut report = if dry_run {
        create_run::dry_run(&bob_dir, &request)
    } else {
        create_run::run_standalone(&bob_dir, &request, json)
    };
    // Open only after a committed creation; failure to open is a warning
    // and never rolls the file back.
    if matches.get_flag("open")
        && !dry_run
        && report.failure.is_none()
        && let Some(plan) = &report.plan
        && let Err(message) = open_in_obsidian(&bob_dir, &plan.path)
    {
        report.warnings.push(message);
    }
    if json {
        println!("{}", report.to_json());
    } else {
        create_run::print_human(&report);
    }
    report.exit_code()
}

fn execute_update(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let json = format_is_json(matches);
    let dry_run = matches.get_flag("dry-run");
    let stem = matches
        .get_one::<String>("stem")
        .cloned()
        .unwrap_or_default();
    let input = matches.get_one::<OsString>("input").cloned();
    let envelope_text = match update_run::read_envelope_text(input.as_ref()) {
        Ok(text) => text,
        Err(failure) => {
            let report = update_run_error_report(&stem, dry_run, failure);
            if json {
                println!("{}", report.to_json());
            } else {
                update_run::print_human(&report);
            }
            return report.exit_code();
        }
    };
    let report = if dry_run {
        update_run::dry_run(&bob_dir, &stem, &envelope_text)
    } else {
        update_run::run_standalone(&bob_dir, &stem, &envelope_text, json)
    };
    if json {
        println!("{}", report.to_json());
    } else {
        update_run::print_human(&report);
    }
    report.exit_code()
}

fn update_run_error_report(
    stem: &str,
    dry_run: bool,
    failure: update_run::UpdateFailure,
) -> update_run::UpdateReport {
    update_run::UpdateReport {
        dry_run,
        stem: stem.to_owned(),
        path: format!("{stem}.md"),
        changed: false,
        before_fingerprint: String::new(),
        after_fingerprint: String::new(),
        consequence: String::new(),
        group_before: None,
        group_after: None,
        per_op: Vec::new(),
        derived_keys: Vec::new(),
        inverse_ops: Vec::new(),
        changes: Vec::new(),
        commit: None,
        sync_pre: None,
        sync_post: None,
        warnings: Vec::new(),
        failure: Some(failure),
        tracks: Vec::new(),
    }
}
