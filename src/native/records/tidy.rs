//! `bob records tidy`: nest the details of filed answers, restamp legacy
//! date-colon notes, remove empty `## Notes` sections, and remove redundant
//! H1s from record notes.

use std::{
    cell::RefCell,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::{json, Value};
use similar::TextDiff;

use super::notes_section::{
    restamp_dated_notes, strip_empty_notes_sections,
    strip_redundant_h1_for_album, H1Strip,
};
use crate::native::{
    albums::registry::{AlbumRegistry, DiscoveryHealth},
    host_catalog::{
        self, apply_and_commit, CommitInfo, FileEdit, PlannedTxn,
        ReadDependencies, TxnResult,
    },
    notebooks::snapshot::VaultSnapshot,
    ob::{self, ChildEnv},
    projects::{frontmatter_type_names, parse_frontmatter},
    questions::nest::{FiledAnswer, FiledAnswers},
    style::Styler,
    vault_rewrite::TxnFailure,
};

const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub(crate) struct ChangedFile {
    pub(crate) path: String,
    pub(crate) before: String,
    pub(crate) after: String,
    pub(crate) answers_nested: usize,
    pub(crate) notes_removed: bool,
    pub(crate) notes_restamped: usize,
    pub(crate) h1_removed: bool,
    pub(crate) h1_kept_reason: Option<String>,
}

impl ChangedFile {
    fn diff(&self) -> String {
        TextDiff::from_lines(&self.before, &self.after)
            .unified_diff()
            .context_radius(3)
            .header(&format!("a/{}", self.path), &format!("b/{}", self.path))
            .to_string()
    }
}

#[derive(Debug, Clone)]
struct TidyPlan {
    scanned: usize,
    changes: Vec<ChangedFile>,
    kept_h1: Vec<KeptH1>,
    edits: Vec<FileEdit>,
    verify_hosts: Vec<VerifyHost>,
    dependencies: ReadDependencies,
    io_errors: Vec<String>,
}

/// A rewritten note, and what its tidy pass needs once more.
#[derive(Debug, Clone)]
struct VerifyHost {
    path: PathBuf,
    dated: bool,
    answer: Option<FiledAnswer>,
}

#[derive(Debug, Clone)]
struct TidyContext {
    scanned: usize,
    changes: Vec<ChangedFile>,
    kept_h1: Vec<KeptH1>,
    io_errors: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct KeptH1 {
    pub(crate) path: String,
    pub(crate) reason: String,
}

#[derive(Debug)]
pub(crate) struct TidyReport {
    dry_run: bool,
    scanned: usize,
    changes: Vec<ChangedFile>,
    kept_h1: Vec<KeptH1>,
    commit: Option<CommitInfo>,
    sync_pre: Option<&'static str>,
    sync_post: Option<&'static str>,
    warnings: Vec<String>,
    io_errors: Vec<String>,
    failure: Option<TxnFailure>,
}

impl TidyReport {
    fn failed(dry_run: bool, failure: TxnFailure) -> Self {
        Self {
            dry_run,
            scanned: 0,
            changes: Vec::new(),
            kept_h1: Vec::new(),
            commit: None,
            sync_pre: None,
            sync_post: None,
            warnings: Vec::new(),
            io_errors: Vec::new(),
            failure: Some(failure),
        }
    }

    fn ok(&self) -> bool {
        self.failure.is_none() && self.io_errors.is_empty()
    }

    pub(crate) fn exit_code(&self) -> i32 {
        i32::from(!self.ok())
    }

    pub(crate) fn to_json(&self) -> Value {
        let h1_removed = self
            .changes
            .iter()
            .filter(|change| change.h1_removed)
            .count();
        let notes_restamped = self
            .changes
            .iter()
            .map(|change| change.notes_restamped)
            .sum::<usize>();
        let answers_nested = self
            .changes
            .iter()
            .map(|change| change.answers_nested)
            .sum::<usize>();
        let mut payload = json!({
            "schema_version": SCHEMA_VERSION,
            "ok": self.ok(),
            "command": "tidy",
            "dry_run": self.dry_run,
            "counts": {
                "scanned": self.scanned,
                "changed": self.changes.len(),
                "answers_nested": answers_nested,
                "notes_restamped": notes_restamped,
                "h1_removed": h1_removed,
                "h1_kept": self.kept_h1.len(),
            },
            "changes": self.changes.iter().map(|change| {
                let mut item = json!({
                    "path": change.path.clone(),
                    "answers_nested": change.answers_nested,
                    "notes_removed": change.notes_removed,
                    "notes_restamped": change.notes_restamped,
                    "h1_removed": change.h1_removed,
                    "h1_kept_reason": change.h1_kept_reason.clone(),
                });
                if self.dry_run {
                    item["diff"] = Value::String(change.diff());
                }
                item
            }).collect::<Vec<_>>(),
            "kept_h1": self.kept_h1.iter().map(|kept| {
                json!({"path": kept.path.clone(), "reason": kept.reason.clone()})
            }).collect::<Vec<_>>(),
            "commit": match &self.commit {
                Some(commit) => json!({"sha": commit.sha, "subject": commit.subject}),
                None => Value::Null,
            },
            "sync": match (self.sync_pre, self.sync_post) {
                (Some(pre), Some(post)) => json!({"pre": pre, "post": post}),
                _ => Value::Null,
            },
            "warnings": self.warnings,
            "io_errors": self.io_errors,
        });
        if let Some(failure) = &self.failure {
            let mut error = json!({
                "code": failure.code,
                "message": failure.message,
                "hint": failure.hint,
            });
            if let Some(kind) = failure.kind {
                error["kind"] = serde_json::Value::String(kind.to_string());
            }
            payload["error"] = error;
        }
        payload
    }

    pub(crate) fn print_human(&self) {
        let styler = Styler::detect();
        if let Some(failure) = &self.failure {
            eprintln!("{} {}", styler.red("✗"), failure.message);
            if let Some(hint) = &failure.hint {
                eprintln!("  {}", styler.dim(hint));
            }
        }
        for error in &self.io_errors {
            eprintln!("{} {error}", styler.red("✗"));
        }
        if self.dry_run {
            for change in &self.changes {
                print!("{}", color_diff(&change.diff(), &styler));
            }
            if self.changes.is_empty()
                && self.failure.is_none()
                && self.io_errors.is_empty()
            {
                println!(
                    "{} records are tidy: {} scanned, 0 tidied",
                    styler.green("✓"),
                    self.scanned
                );
            } else if !self.changes.is_empty() {
                println!(
                    "{} dry run: {} {} would change ({}); nothing was written",
                    styler.yellow("!"),
                    self.changes.len(),
                    if self.changes.len() == 1 {
                        "note"
                    } else {
                        "notes"
                    },
                    change_totals(&self.changes),
                );
            }
            self.print_kept(&styler);
            return;
        }
        if self.failure.is_some() {
            return;
        }
        match &self.commit {
            Some(commit) => {
                println!(
                    "{} tidied {} {} ({}): {} scanned, {}",
                    styler.green("✓"),
                    self.changes.len(),
                    if self.changes.len() == 1 {
                        "note"
                    } else {
                        "notes"
                    },
                    &commit.sha[..commit.sha.len().min(9)],
                    self.scanned,
                    change_totals(&self.changes),
                );
                for change in &self.changes {
                    println!("  {} ({})", change.path, change_names(change));
                }
            }
            None => {
                if self.io_errors.is_empty() {
                    println!(
                        "{} records are tidy: {} scanned, 0 tidied",
                        styler.green("✓"),
                        self.scanned
                    );
                }
            }
        }
        self.print_kept(&styler);
        for warning in &self.warnings {
            println!("{} {warning}", styler.yellow("!"));
        }
    }

    fn print_kept(&self, styler: &Styler) {
        if self.kept_h1.is_empty() {
            return;
        }
        println!(
            "{}",
            styler.dim(
                format!(
                    "{} {} keep{} {} H1:",
                    self.kept_h1.len(),
                    if self.kept_h1.len() == 1 {
                        "note"
                    } else {
                        "notes"
                    },
                    if self.kept_h1.len() == 1 { "s" } else { "" },
                    if self.kept_h1.len() == 1 {
                        "its"
                    } else {
                        "their"
                    },
                )
                .as_str()
            )
        );
        for kept in &self.kept_h1 {
            println!("  {} ({})", kept.path, styler.dim(&kept.reason));
        }
    }
}

/// `"N empty Notes sections"` / `"1 redundant H1"` for summary lines.
fn removal_summary(count: usize, kind: &str) -> String {
    format!("{count} {kind}{}", if count == 1 { "" } else { "s" })
}

fn restamp_summary(count: usize) -> String {
    format!(
        "restamped {count} note{}",
        if count == 1 { "" } else { "s" }
    )
}

fn nest_summary(count: usize) -> String {
    format!(
        "nested {count} answer detail{}",
        if count == 1 { "" } else { "s" }
    )
}

/// Totals for the summary line. Few vaults have answers to nest, so a zero
/// goes unsaid there.
fn change_totals(changes: &[ChangedFile]) -> String {
    let nested = changes.iter().map(|change| change.answers_nested).sum();
    let nested = match nested {
        0 => String::new(),
        count => format!("{}, ", nest_summary(count)),
    };
    format!(
        "{nested}{}, {}, {}",
        restamp_summary(
            changes.iter().map(|change| change.notes_restamped).sum(),
        ),
        removal_summary(
            changes.iter().filter(|change| change.notes_removed).count(),
            "empty Notes section",
        ),
        removal_summary(
            changes.iter().filter(|change| change.h1_removed).count(),
            "redundant H1",
        ),
    )
}

/// Name the work done to one changed note.
fn change_names(change: &ChangedFile) -> String {
    let mut kinds = Vec::new();
    if change.answers_nested > 0 {
        kinds.push(nest_summary(change.answers_nested));
    }
    if change.notes_restamped > 0 {
        kinds.push(restamp_summary(change.notes_restamped));
    }
    if change.notes_removed {
        kinds.push("empty Notes".to_owned());
    }
    if change.h1_removed {
        kinds.push("redundant H1".to_owned());
    }
    if kinds.is_empty() {
        kinds.push("unchanged".to_owned());
    }
    kinds.join(", ")
}

pub(crate) fn color_diff(diff: &str, styler: &Styler) -> String {
    let mut out = String::new();
    for line in diff.lines() {
        let painted = if line.starts_with("+++") || line.starts_with("---") {
            styler.bold(line)
        } else if line.starts_with('+') {
            styler.green(line)
        } else if line.starts_with('-') {
            styler.red(line)
        } else if line.starts_with("@@") {
            styler.cyan(line)
        } else {
            line.to_owned()
        };
        out.push_str(&painted);
        out.push('\n');
    }
    out
}

pub(crate) fn build_cli_tidy() -> ClapCommand {
    ClapCommand::new("bob records tidy")
        .about("Tidy Record Notes: nest filed answer details, remove empty `## Notes` sections, remove redundant H1s, and restamp date-colon notes")
        .long_about(
            "In the `questions.album`, move answer details that an older bob wrote as first-level bullets beneath their `Answers [[…]]` bullet. Only the unbroken run below that bullet moves, and only bullets that match the details on the linked task exactly. The answer's time and author move up to that bullet when nothing is lost by it. Restamp first-level date-colon bullets in `## Notes` sections of albums with `dated_notes: true` as `*YYYY-MM-DD HH:MM* — body`; date-only leads use `00:00`. Invalid dates, blank bodies, nested bullets, continuation lines, other sections, and fenced code stay unchanged. Remove every empty level-2 `## Notes` section: a Notes section is empty when every line after its heading until the next level-1 or level-2 heading (or EOF) is blank. Also remove a redundant H1: the first non-blank body line outside fenced code, when it is a level-1 heading whose text equals the frontmatter `title` exactly. A differing H1, an H1 that is not the first body content, and any later H1 are kept. Only record bodies change. A real run follows the shared maintenance lifecycle: it takes the shared vault lock, pre-syncs, guards each rewritten note by its full preimage, verifies that no flat answer detail, restampable date-colon note, empty Notes section, or redundant H1 remains, makes one scoped `records: tidy (N notes)` commit when any note changed, and post-syncs only when it committed. TYPE accepts a noun or album stem, as `bob records check` does.",
        )
        .after_help(
            "Examples:\n  bob records tidy\n  bob records tidy -d\n  bob records tidy eat -d\n  bob records tidy -f json\n\nSee docs/records.md for the Notes rule and lifecycle.",
        )
        .disable_help_flag(true)
        .arg(record_type_arg())
        .arg(bob_dir_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(help_arg())
}

fn record_type_arg() -> Arg {
    Arg::new("type")
        .value_name("TYPE")
        .required(false)
        .value_hint(clap::ValueHint::Other)
        .help("Record noun or album stem")
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .short('b')
        .long("bob-dir")
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .short('d')
        .long("dry-run")
        .action(ArgAction::SetTrue)
        .help("Print planned unified diffs; write nothing")
}

fn format_arg() -> Arg {
    Arg::new("format")
        .short('f')
        .long("format")
        .value_name("FORMAT")
        .default_value("human")
        .value_parser(["human", "json"])
        .help("Output format: human or json")
}

fn help_arg() -> Arg {
    Arg::new("help")
        .short('h')
        .long("help")
        .action(ArgAction::Help)
        .help("Show help")
}

pub(crate) fn run_tidy(args: Vec<OsString>) -> i32 {
    let mut command = build_cli_tidy();
    let name = command.get_name().to_owned();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(name)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => {
            let code = error.exit_code();
            if let Err(print_error) = error.print()
                && print_error.kind() != io::ErrorKind::BrokenPipe
            {
                eprintln!(
                    "bob records tidy: failed to print command-line error: {print_error}"
                );
            }
            return code;
        }
    };
    execute_tidy(&matches)
}

fn format_from(matches: &ArgMatches) -> bool {
    matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json")
}

fn vault_from(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .unwrap_or_else(crate::native::env::bob_dir)
}

fn execute_tidy(matches: &ArgMatches) -> i32 {
    let json_mode = format_from(matches);
    let vault = vault_from(matches);
    let selector = matches.get_one::<String>("type").map(String::as_str);
    let dry_run = matches.get_flag("dry-run");

    if dry_run {
        let report = dry_run_report(&vault, selector);
        if report
            .failure
            .as_ref()
            .is_some_and(|failure| failure.code == "unknown_type")
        {
            print_report(&report, json_mode);
            return 2;
        }
        print_report(&report, json_mode);
        return report.exit_code();
    }

    // Usage errors precede the lock lifecycle so an unknown TYPE exits 2
    // even when vault-sync would fail.
    if let Some(wanted) = selector {
        let snapshot = VaultSnapshot::load(&vault);
        let registry = AlbumRegistry::from_snapshot(&vault, &snapshot);
        if !matches!(registry.health, DiscoveryHealth::Partial(_))
            && let Err(failure) = check_selector(&registry, Some(wanted))
        {
            let report = TidyReport::failed(false, failure);
            print_report(&report, json_mode);
            return 2;
        }
    }

    // A real run takes the shared lock and pre/post-syncs around one
    // guarded transaction, mirroring `bob albums sync` standalone runs.
    let child_env = ob::child_env();
    let captured: RefCell<Option<TidyContext>> = RefCell::new(None);
    let selector_owned = selector.map(str::to_owned);
    let vault_clone = vault.clone();
    let result = host_catalog::run_locked(
        &vault,
        &child_env,
        json_mode,
        "record",
        || {
            let snapshot = VaultSnapshot::load(&vault_clone);
            let registry =
                AlbumRegistry::from_snapshot(&vault_clone, &snapshot);
            let plan = plan_tidy(
                &vault_clone,
                &registry,
                &snapshot,
                selector_owned.as_deref(),
            )?;
            *captured.borrow_mut() = Some(TidyContext {
                scanned: plan.scanned,
                changes: plan.changes.clone(),
                kept_h1: plan.kept_h1.clone(),
                io_errors: plan.io_errors.clone(),
            });
            Ok(planned_txn(&vault_clone, plan))
        },
    );
    let report = match result {
        Ok(result) => report_of(false, result),
        Err(failure) => {
            let mut report = TidyReport::failed(false, failure);
            if let Some(context) = captured.into_inner() {
                report.scanned = context.scanned;
                report.changes = context.changes;
                report.kept_h1 = context.kept_h1;
                report.io_errors = context.io_errors;
            }
            // A usage error for an unknown TYPE is reported as exit 2 by
            // the planner; surface it without a transaction failure shape.
            report
        }
    };
    // Unknown TYPE is a usage error (exit 2), not a runtime failure.
    // The planner reports it through the failure channel; remap the code
    // here so the exit status matches `records check`.
    if report
        .failure
        .as_ref()
        .is_some_and(|failure| failure.code == "unknown_type")
    {
        print_report(&report, json_mode);
        return 2;
    }
    print_report(&report, json_mode);
    report.exit_code()
}

fn print_report(report: &TidyReport, json_mode: bool) {
    if json_mode {
        println!("{}", report.to_json());
    } else {
        report.print_human();
    }
}

/// Read-only dry run: no lock, no Git, no vault-sync.
fn dry_run_report(vault: &Path, selector: Option<&str>) -> TidyReport {
    let snapshot = VaultSnapshot::load(vault);
    let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
    let plan = match plan_tidy(vault, &registry, &snapshot, selector) {
        Ok(plan) => plan,
        Err(failure) => {
            return TidyReport::failed(true, failure);
        }
    };
    TidyReport {
        dry_run: true,
        scanned: plan.scanned,
        changes: plan.changes,
        kept_h1: plan.kept_h1,
        commit: None,
        sync_pre: None,
        sync_post: None,
        warnings: Vec::new(),
        io_errors: plan.io_errors,
        failure: None,
    }
}

fn report_of(dry_run: bool, result: TxnResult<TidyContext>) -> TidyReport {
    TidyReport {
        dry_run,
        scanned: result.context.scanned,
        changes: result.context.changes,
        kept_h1: result.context.kept_h1,
        commit: result.commit,
        sync_pre: Some(result.sync_pre),
        sync_post: Some(result.sync_post),
        warnings: Vec::new(),
        io_errors: result.context.io_errors,
        failure: None,
    }
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn unknown_type_failure(wanted: &str) -> TxnFailure {
    TxnFailure::new(
        "unknown_type",
        format!("unknown record type `{wanted}`"),
        Some(
            "use a record noun or album stem from `bob records list`"
                .to_string(),
        ),
    )
}

fn check_selector(
    registry: &AlbumRegistry,
    selector: Option<&str>,
) -> Result<(), TxnFailure> {
    let Some(wanted) = selector else {
        return Ok(());
    };
    match registry.resolve_route(wanted) {
        crate::native::albums::registry::RouteResolution::AlbumValid {
            record_type,
            ..
        } => {
            let path = match &record_type.source {
                crate::native::albums::registry::RecordTypeSource::Album {
                    path,
                } => path,
            };
            if registry
                .albums
                .iter()
                .any(|entry| entry.declaration.path == *path)
            {
                Ok(())
            } else {
                Err(unknown_type_failure(wanted))
            }
        }
        crate::native::albums::registry::RouteResolution::AlbumInvalid {
            paths,
            ..
        } => {
            if paths.len() == 1
                && registry
                    .albums
                    .iter()
                    .any(|entry| entry.declaration.path == paths[0])
            {
                Ok(())
            } else {
                Err(unknown_type_failure(wanted))
            }
        }
        crate::native::albums::registry::RouteResolution::Unclaimed {
            ..
        } => Err(unknown_type_failure(wanted)),
        crate::native::albums::registry::RouteResolution::DiscoveryIncomplete {
            errors,
        } => {
            let first =
                errors.first().map(String::as_str).unwrap_or("unknown I/O error");
            Err(TxnFailure::new(
                "io",
                format!("the vault scan was incomplete: {first}"),
                Some(
                    "fix unreadable vault paths, then retry; nothing was written"
                        .to_string(),
                ),
            ))
        }
    }
}

fn plan_tidy(
    vault: &Path,
    registry: &AlbumRegistry,
    snapshot: &VaultSnapshot,
    selector: Option<&str>,
) -> Result<TidyPlan, TxnFailure> {
    if let DiscoveryHealth::Partial(errors) = &registry.health {
        let first = errors
            .first()
            .map(String::as_str)
            .unwrap_or("unknown I/O error");
        let more = errors.len().saturating_sub(1);
        return Err(TxnFailure::new(
            "io",
            if more == 0 {
                format!("the vault scan was incomplete: {first}")
            } else {
                format!("the vault scan was incomplete: {first} (+{more} more)")
            },
            Some(
                "fix unreadable vault paths, then retry; nothing was written"
                    .to_string(),
            ),
        ));
    }

    let selected: Vec<&crate::native::albums::registry::AlbumEntry> =
        match selector {
            Some(wanted) => {
                match registry.resolve_route(wanted) {
                    crate::native::albums::registry::RouteResolution::AlbumValid {
                        record_type,
                        ..
                    } => {
                        let path = match &record_type.source {
                            crate::native::albums::registry::RecordTypeSource::Album {
                                path,
                            } => path.clone(),
                        };
                        let Some(entry) = registry
                            .albums
                            .iter()
                            .find(|entry| entry.declaration.path == path)
                        else {
                            return Err(TxnFailure::new(
                                "unknown_type",
                                format!("unknown record type `{wanted}`"),
                                Some(
                                    "use a record noun or album stem from `bob records list`"
                                        .to_string(),
                                ),
                            ));
                        };
                        vec![entry]
                    }
                    crate::native::albums::registry::RouteResolution::AlbumInvalid {
                        paths,
                        ..
                    } => {
                        if paths.len() == 1 {
                            let Some(entry) = registry
                                .albums
                                .iter()
                                .find(|entry| {
                                    entry.declaration.path == paths[0]
                                })
                            else {
                                return Err(TxnFailure::new(
                                    "unknown_type",
                                    format!(
                                        "unknown record type `{wanted}`"
                                    ),
                                    Some(
                                        "use a record noun or album stem from `bob records list`"
                                            .to_string(),
                                    ),
                                ));
                            };
                            vec![entry]
                        } else {
                            return Err(TxnFailure::new(
                                "unknown_type",
                                format!(
                                    "unknown record type `{wanted}`"
                                ),
                                Some(
                                    "use a record noun or album stem from `bob records list`"
                                        .to_string(),
                                ),
                            ));
                        }
                    }
                    crate::native::albums::registry::RouteResolution::Unclaimed {
                        ..
                    } => {
                        return Err(TxnFailure::new(
                            "unknown_type",
                            format!("unknown record type `{wanted}`"),
                            Some(
                                "use a record noun or album stem from `bob records list`"
                                    .to_string(),
                            ),
                        ));
                    }
                    crate::native::albums::registry::RouteResolution::DiscoveryIncomplete {
                        errors,
                    } => {
                        let first = errors.first().map(String::as_str).unwrap_or(
                            "unknown I/O error",
                        );
                        return Err(TxnFailure::new(
                            "io",
                            format!(
                                "the vault scan was incomplete: {first}"
                            ),
                            Some(
                                "fix unreadable vault paths, then retry; nothing was written"
                                    .to_string(),
                            ),
                        ));
                    }
                }
            }
            None => registry.albums.iter().collect(),
        };

    let mut scanned = 0usize;
    let mut changes = Vec::new();
    let mut kept_h1 = Vec::new();
    let mut edits = Vec::new();
    let mut verify_hosts = Vec::new();
    let mut dependencies = ReadDependencies::default();
    let mut io_errors = Vec::new();
    let mut filed = FiledAnswers::open(vault);

    for album in selected {
        let folder = album.declaration.stem.clone();
        let mut accepted = vec!["record".to_string()];
        if let Some(record_type) = &album.declaration.record_type
            && !accepted.contains(&record_type.id)
        {
            accepted.push(record_type.id.clone());
        }
        if let Some(noun) = &album.declaration.noun_claim
            && !accepted.contains(noun)
        {
            accepted.push(noun.clone());
        }

        // Direct Markdown children of the album folder.
        let mut candidates: Vec<PathBuf> = snapshot
            .discovered
            .iter()
            .filter(|relative| {
                let Some(parent) = relative.parent() else {
                    return false;
                };
                if parent.to_string_lossy().replace('\\', "/") != folder {
                    return false;
                }
                relative
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                    && relative
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .is_some_and(|stem| !stem.is_empty())
            })
            .cloned()
            .collect();
        candidates.sort();
        // Never touch the album declaration itself (it lives at the vault
        // root, not in the folder, but guard anyway).
        for relative in candidates {
            let contents = match snapshot.contents(&relative) {
                Some(contents) => contents.to_owned(),
                None => match fs::read_to_string(vault.join(&relative)) {
                    Ok(contents) => contents,
                    Err(error) => {
                        io_errors.push(format!(
                            "{}: failed to read file: {error}",
                            slash(&relative)
                        ));
                        continue;
                    }
                },
            };
            // A BOM rides on the first line, so strip it for the
            // frontmatter probe while keeping the original bytes for the
            // guarded rewrite.
            let probe = contents
                .strip_prefix('\u{feff}')
                .unwrap_or(contents.as_str());
            let Some(frontmatter) = parse_frontmatter(probe) else {
                continue;
            };
            let names = frontmatter_type_names(&frontmatter);
            if !names.iter().any(|name| accepted.contains(name)) {
                continue;
            }
            scanned += 1;
            let dated = album
                .declaration
                .record_type
                .as_ref()
                .is_some_and(|record_type| record_type.dated_notes);
            let title = record_title(&contents);
            let answer = filed
                .as_mut()
                .filter(|filed| filed.album() == folder)
                .and_then(|filed| filed.find(&relative, &contents));
            let tidy = |contents: &str| {
                tidy_note(
                    contents,
                    title.as_deref(),
                    Some(&folder),
                    dated,
                    answer.as_ref(),
                )
            };
            let pass = tidy(&contents);
            if let Some(reason) = pass.kept {
                kept_h1.push(KeptH1 {
                    path: slash(&relative),
                    reason: reason.to_owned(),
                });
            }
            let Some(after) = pass.after else {
                continue;
            };
            // Defensive: a planned write must itself be clean.
            if tidy(&after).after.is_some() {
                continue;
            }
            changes.push(ChangedFile {
                path: slash(&relative),
                before: contents.clone(),
                answers_nested: pass.answers_nested,
                notes_removed: pass.notes_removed,
                notes_restamped: pass.notes_restamped,
                h1_removed: pass.h1_removed,
                h1_kept_reason: pass.kept.map(str::to_owned),
                after: after.clone(),
            });
            // What moved was matched against the task, so an edit there
            // makes this plan stale too.
            if pass.answers_nested > 0
                && let Some(answer) = &answer
            {
                dependencies
                    .insert(answer.note.clone(), Some(answer.contents.clone()));
            }
            verify_hosts.push(VerifyHost {
                path: relative.clone(),
                dated,
                answer,
            });
            edits.push(FileEdit {
                path: relative.clone(),
                before: contents.clone(),
                after,
            });
            dependencies.insert(relative, Some(contents));
        }
    }

    changes.sort_by(|left, right| left.path.cmp(&right.path));
    edits.sort_by(|left, right| left.path.cmp(&right.path));
    kept_h1.sort_by(|left, right| left.path.cmp(&right.path));

    Ok(TidyPlan {
        scanned,
        changes,
        kept_h1,
        edits,
        verify_hosts,
        dependencies,
        io_errors,
    })
}

/// One tidy pass over a single record note: the details of a filed `answer`
/// go beneath its Answers bullet first, then empty-`## Notes` removal,
/// restamping, and redundant-H1 removal. The H1 probe skips the album's walk
/// line and nav-like lines so an H1 directly below the walk line is still
/// redundant. Tidy never writes walk lines.
fn tidy_note(
    contents: &str,
    title: Option<&str>,
    album_stem: Option<&str>,
    dated_notes: bool,
    answer: Option<&FiledAnswer>,
) -> TidyPass {
    let mut answers_nested = 0usize;
    let mut notes_removed = false;
    let mut notes_restamped = 0usize;
    let mut current = contents.to_owned();
    if let Some((nested, count)) =
        answer.and_then(|answer| answer.nest_details(&current))
    {
        current = nested;
        answers_nested = count;
    }
    if let Some(stripped) = strip_empty_notes_sections(&current) {
        notes_removed = true;
        current = stripped;
    }
    if dated_notes
        && let Some((restamped, count)) = restamp_dated_notes(&current)
    {
        current = restamped;
        notes_restamped = count;
    }
    let mut h1_removed = false;
    let mut kept = None;
    if let Some(title) = title {
        let strip: H1Strip =
            strip_redundant_h1_for_album(&current, title, album_stem);
        if let Some(after) = strip.after {
            h1_removed = true;
            current = after;
        }
        kept = strip.kept;
    }
    let changed = answers_nested > 0
        || notes_removed
        || notes_restamped > 0
        || h1_removed;
    TidyPass {
        after: changed.then_some(current),
        answers_nested,
        notes_removed,
        notes_restamped,
        h1_removed,
        kept,
    }
}

#[derive(Debug)]
struct TidyPass {
    after: Option<String>,
    answers_nested: usize,
    notes_removed: bool,
    notes_restamped: usize,
    h1_removed: bool,
    kept: Option<&'static str>,
}

/// The record's frontmatter `title` as an exact string, for the redundant-H1
/// comparison. Quoted titles (including escapes) decode through YAML so
/// `"Ma \"Pa\" Deli"` matches its H1 `# Ma "Pa" Deli`.
fn record_title(contents: &str) -> Option<String> {
    let stripped = contents.strip_prefix('\u{feff}').unwrap_or(contents);
    let (front, _) =
        crate::native::highlights_ref::split_frontmatter(stripped)?;
    let value: serde_yaml::Value =
        serde_yaml::from_str(&front.join("\n")).ok()?;
    value.get("title")?.as_str().map(str::to_owned)
}

fn planned_txn(vault: &Path, plan: TidyPlan) -> PlannedTxn<TidyContext> {
    let hosts = plan.verify_hosts;
    let files = host_catalog::staged_rewrites(vault, &plan.edits);
    let count = files.len();
    let verify_vault = vault.to_path_buf();
    let verify = Box::new(move || verify_clean(&verify_vault, hosts));
    PlannedTxn {
        files,
        appends: Vec::new(),
        removals: Vec::new(),
        deps: plan.dependencies,
        subject: format!("records: tidy ({count} notes)"),
        verify,
        context: TidyContext {
            scanned: plan.scanned,
            changes: plan.changes,
            kept_h1: plan.kept_h1,
            io_errors: plan.io_errors,
        },
        kind: "record",
    }
}

fn verify_clean(vault: &Path, hosts: Vec<VerifyHost>) -> Result<(), String> {
    for host in hosts {
        let VerifyHost {
            path: relative,
            dated,
            answer,
        } = host;
        let contents =
            fs::read_to_string(vault.join(&relative)).map_err(|error| {
                format!("could not re-read {}: {error}", slash(&relative))
            })?;
        if strip_empty_notes_sections(&contents).is_some() {
            return Err(format!(
                "{} still holds an empty ## Notes section after the write",
                slash(&relative)
            ));
        }
        if dated && restamp_dated_notes(&contents).is_some() {
            return Err(format!(
                "{} still holds a date-colon note after the write",
                slash(&relative)
            ));
        }
        let title = record_title(&contents);
        let stem = relative
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|stem| stem.to_str());
        if tidy_note(&contents, title.as_deref(), stem, dated, answer.as_ref())
            .after
            .is_some()
        {
            return Err(format!(
                "{} still needs tidy after the write",
                slash(&relative)
            ));
        }
    }
    Ok(())
}

/// Lock-free core for nightly. The caller holds the shared vault lock and
/// owns the surrounding vault-sync cycles.
pub(crate) fn sync_with_existing_lock(
    vault: &Path,
    child_env: &ChildEnv,
) -> TidyReport {
    let snapshot = VaultSnapshot::load(vault);
    let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
    let plan = match plan_tidy(vault, &registry, &snapshot, None) {
        Ok(plan) => plan,
        Err(failure) => return TidyReport::failed(false, failure),
    };
    match apply_and_commit(vault, child_env, planned_txn(vault, plan)) {
        Ok((commit, context)) => report_of(
            false,
            TxnResult {
                commit,
                sync_pre: "skipped",
                sync_post: "skipped",
                post_sync_warning: None,
                context,
            },
        ),
        Err(failure) => TidyReport::failed(false, failure),
    }
}

/// Standalone real execution: shared lock, pre-sync, guarded transaction,
/// one scoped commit, then post-sync only when records changed.
pub(crate) fn run_standalone(vault: &Path, json_mode: bool) -> TidyReport {
    let child_env = ob::child_env();
    let captured: RefCell<Option<TidyContext>> = RefCell::new(None);
    let result = host_catalog::run_locked(
        vault,
        &child_env,
        json_mode,
        "record",
        || {
            let snapshot = VaultSnapshot::load(vault);
            let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
            let plan = plan_tidy(vault, &registry, &snapshot, None)?;
            *captured.borrow_mut() = Some(TidyContext {
                scanned: plan.scanned,
                changes: plan.changes.clone(),
                kept_h1: plan.kept_h1.clone(),
                io_errors: plan.io_errors.clone(),
            });
            Ok(planned_txn(vault, plan))
        },
    );
    match result {
        Ok(result) => report_of(false, result),
        Err(failure) => {
            let mut report = TidyReport::failed(false, failure);
            if let Some(context) = captured.into_inner() {
                report.scanned = context.scanned;
                report.changes = context.changes;
                report.kept_h1 = context.kept_h1;
                report.io_errors = context.io_errors;
            }
            report
        }
    }
}

pub(crate) fn nightly_step(vault: &Path, child_env: &ChildEnv) -> i32 {
    let report = sync_with_existing_lock(vault, child_env);
    report.print_human();
    report.exit_code()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::env::TestEnvGuard;
    use std::fs;

    fn album_note(noun: &str) -> String {
        album_note_with_dated_notes(noun, false)
    }

    fn album_note_with_dated_notes(noun: &str, dated_notes: bool) -> String {
        let dated = if dated_notes {
            "  dated_notes: true\n"
        } else {
            ""
        };
        format!(
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Test.\nrecord:\n  noun: {noun}\n{dated}  fields: {{}}\n---\n\n# Albums\n"
        )
    }

    fn fixture(
        noun: &str,
        records: &[(&str, &str)],
    ) -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path().join("vault");
        fs::create_dir_all(vault.join("eat")).expect("eat dir");
        fs::write(
            vault.join("body.md"),
            "---\ntype: [[area]]\n---\n\n# Body\n",
        )
        .expect("body");
        fs::write(vault.join("eat.md"), album_note(noun)).expect("album");
        for (stem, contents) in records {
            fs::write(vault.join("eat").join(format!("{stem}.md")), contents)
                .expect("record");
        }
        // Initialize a Git worktree so standalone runs can commit.
        let run = |args: &[&str]| {
            assert!(std::process::Command::new("git")
                .arg("-C")
                .arg(&vault)
                .args(args)
                .output()
                .expect("git runs")
                .status
                .success());
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        run(&["add", "-A"]);
        run(&["commit", "-qm", "init"]);
        (temp, vault)
    }

    fn record(title: &str, body: &str, extra_frontmatter: &str) -> String {
        format!(
            "---\ntype: \"[[record]]\"\ntitle: {title:?}\n{extra_frontmatter}---\n{body}"
        )
    }

    #[test]
    fn dry_run_plans_and_leaves_head_unchanged() {
        let (_temp, vault) = fixture(
            "restaurant",
            &[
                (
                    "one",
                    "---\ntype: \"[[record]]\"\ntitle: \"One\"\n---\n\n# One\n\n## Notes\n",
                ),
                (
                    "two",
                    "---\ntype: \"[[record]]\"\ntitle: \"Two\"\n---\n\n# Two\n\n## Notes\n\n- note\n",
                ),
                (
                    "skip",
                    "---\ntype: \"[[area]]\"\n---\n\n# Skip\n\n## Notes\n",
                ),
            ],
        );
        let head_before = git_head(&vault);
        let report = dry_run_report(&vault, None);
        assert!(report.failure.is_none(), "{:?}", report.failure);
        assert_eq!(report.scanned, 2);
        assert_eq!(report.changes.len(), 2);
        // `one` loses both its empty Notes and its redundant H1 in one
        // pass; `two` keeps its Notes and loses only the H1.
        assert_eq!(report.changes[0].path, "eat/one.md");
        assert!(report.changes[0].notes_removed);
        assert!(report.changes[0].h1_removed);
        assert_eq!(report.changes[0].h1_kept_reason, None);
        assert_eq!(report.changes[1].path, "eat/two.md");
        assert!(!report.changes[1].notes_removed);
        assert!(report.changes[1].h1_removed);
        assert!(report.kept_h1.is_empty());
        let payload = report.to_json();
        assert_eq!(payload["counts"]["scanned"], 2);
        assert_eq!(payload["counts"]["changed"], 2);
        assert_eq!(payload["counts"]["h1_removed"], 2);
        assert_eq!(payload["counts"]["h1_kept"], 0);
        assert_eq!(payload["changes"][0]["notes_removed"], true);
        assert_eq!(payload["changes"][0]["h1_removed"], true);
        assert!(payload["changes"][0]["h1_kept_reason"].is_null());
        assert!(payload["changes"][1].get("diff").is_some());
        assert_eq!(payload["kept_h1"].as_array().unwrap().len(), 0);
        assert_eq!(git_head(&vault), head_before);
        assert!(vault.join("eat/one.md").exists());
        let contents =
            fs::read_to_string(vault.join("eat/one.md")).expect("read");
        assert!(contents.contains("## Notes"));
        assert!(contents.contains("# One"));
    }

    #[test]
    fn kept_h1_cases_count_with_reasons() {
        let (_temp, vault) = fixture(
            "restaurant",
            &[
                (
                    "differing",
                    &record("Differing", "# Something Else\n\n- a\n", ""),
                ),
                ("buried", &record("Buried", "Intro.\n\n# Buried\n", "")),
                (
                    "fenced",
                    &record("Fenced", "```text\n# Fenced\n```\n\n- a\n", ""),
                ),
                ("later", &record("Later", "# Later\n\n# Other\n", "")),
                (
                    "quoted",
                    &record("Ma \"Pa\" Deli", "# Ma \"Pa\" Deli\n", ""),
                ),
            ],
        );
        let report = dry_run_report(&vault, None);
        assert!(report.failure.is_none(), "{:?}", report.failure);
        assert_eq!(report.scanned, 5);
        // Only `later` (H1 + trailing H1) and `quoted` (H1 only) change.
        let changed: Vec<&str> = report
            .changes
            .iter()
            .map(|change| change.path.as_str())
            .collect();
        assert_eq!(changed, vec!["eat/later.md", "eat/quoted.md"]);
        assert_eq!(
            report
                .changes
                .iter()
                .find(|change| change.path == "eat/quoted.md")
                .expect("quoted changes")
                .after,
            record("Ma \"Pa\" Deli", "", "")
        );
        let payload = report.to_json();
        assert_eq!(payload["counts"]["h1_removed"], 2);
        assert_eq!(payload["counts"]["h1_kept"], 3);
        let kept: Vec<(String, String)> = report
            .kept_h1
            .iter()
            .map(|kept| (kept.path.clone(), kept.reason.clone()))
            .collect();
        assert_eq!(
            kept,
            vec![
                (
                    "eat/buried.md".to_owned(),
                    "the H1 is not the first body content".to_owned(),
                ),
                (
                    "eat/differing.md".to_owned(),
                    "the H1 differs from the frontmatter title".to_owned(),
                ),
                ("eat/later.md".to_owned(), "a later H1 is kept".to_owned(),),
            ]
        );
        assert_eq!(payload["kept_h1"].as_array().unwrap().len(), 3);
        assert_eq!(
            payload["kept_h1"][1]["reason"],
            "the H1 differs from the frontmatter title"
        );
        // The kept-with-change note also carries its reason per note.
        let later = payload["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|change| change["path"] == "eat/later.md")
            .expect("later change");
        assert_eq!(later["h1_removed"], true);
        assert_eq!(later["h1_kept_reason"], "a later H1 is kept");
    }

    #[test]
    fn h1_only_body_ends_at_frontmatter_and_crlf_bom_survive() {
        let (_temp, vault) = fixture(
            "restaurant",
            &[
                (
                    "bare",
                    "---\ntype: \"[[record]]\"\ntitle: \"Bare\"\n---\n\n# Bare\n",
                ),
                (
                    "crlf",
                    "---\r\ntype: \"[[record]]\"\r\ntitle: \"Crlf\"\r\n---\r\n\r\n# Crlf\r\n\r\n## Notes\r\n\r\n- a\r\n",
                ),
                (
                    "bom",
                    "\u{feff}---\ntype: \"[[record]]\"\ntitle: \"Bom\"\n---\n\n# Bom\n\n## Notes\n\n- a\n",
                ),
            ],
        );
        let report = dry_run_report(&vault, None);
        assert!(report.failure.is_none(), "{:?}", report.failure);
        assert_eq!(report.scanned, 3);
        assert_eq!(report.changes.len(), 3);
        let bare = report
            .changes
            .iter()
            .find(|change| change.path == "eat/bare.md")
            .expect("bare changes");
        assert_eq!(
            bare.after,
            "---\ntype: \"[[record]]\"\ntitle: \"Bare\"\n---\n"
        );
        let crlf = report
            .changes
            .iter()
            .find(|change| change.path == "eat/crlf.md")
            .expect("crlf changes");
        assert!(!crlf.after.contains("# Crlf"));
        assert!(crlf.after.contains("## Notes\r\n"));
        assert!(
            crlf.after.match_indices('\n').all(|(index, _)| index > 0
                && crlf.after.as_bytes()[index - 1] == b'\r'),
            "CRLF preserved: {}",
            crlf.after.replace('\r', "\\r")
        );
        let bom = report
            .changes
            .iter()
            .find(|change| change.path == "eat/bom.md")
            .expect("bom changes");
        assert!(bom.after.starts_with('\u{feff}'));
        assert!(!bom.after.contains("# Bom"));
    }

    #[test]
    fn tidy_uses_one_scoped_commit() {
        let (_temp, vault) = fixture(
            "restaurant",
            &[(
                "one",
                "---\ntype: \"[[record]]\"\ntitle: \"One\"\n---\n\n# One\n\n## Notes\n",
            )],
        );
        let snapshot = VaultSnapshot::load(&vault);
        let registry = AlbumRegistry::from_snapshot(&vault, &snapshot);
        let plan =
            plan_tidy(&vault, &registry, &snapshot, None).expect("plans");
        assert_eq!(plan.changes.len(), 1);
        assert_eq!(
            planned_txn(&vault, plan).subject,
            "records: tidy (1 notes)"
        );
    }

    #[test]
    fn fingerprint_ignores_body_rewrites() {
        use super::super::fingerprint::{
            parse_frontmatter_mapping, record_fingerprint,
        };
        let before =
            "---\ntype: \"[[record]]\"\ntitle: \"One\"\n---\n\n# One\n\n## Notes\n";
        let after = tidy_note(before, Some("One"), Some("eat"), false, None)
            .after
            .expect("tidies");
        assert_ne!(before, after);
        let schema = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
        let left = parse_frontmatter_mapping(before).expect("frontmatter");
        let right = parse_frontmatter_mapping(&after).expect("frontmatter");
        assert_eq!(
            record_fingerprint(&left, schema),
            record_fingerprint(&right, schema),
            "frontmatter-only fingerprint survives tidy"
        );
    }

    #[test]
    fn restamps_only_when_album_record_type_is_dated() {
        let legacy = record("Call", "## Notes\n- 2026-11-15: From Pat\n", "");
        let (_temp, vault) = fixture("restaurant", &[("call", &legacy)]);

        let undated = dry_run_report(&vault, None);
        assert!(undated.changes.is_empty());

        fs::write(
            vault.join("eat.md"),
            album_note_with_dated_notes("restaurant", true),
        )
        .expect("enable dated notes");
        let dated = dry_run_report(&vault, None);
        assert_eq!(dated.changes.len(), 1);
        assert_eq!(dated.changes[0].notes_restamped, 1);
        assert!(dated.changes[0]
            .after
            .contains("- *2026-11-15 00:00* — From Pat\n"));
        let payload = dated.to_json();
        assert_eq!(payload["counts"]["notes_restamped"], 1);
        assert_eq!(payload["changes"][0]["notes_restamped"], 1);
        assert!(payload["changes"][0]["diff"]
            .as_str()
            .unwrap()
            .contains("*2026-11-15 00:00* — From Pat"));
    }

    #[test]
    fn unknown_type_is_usage_error() {
        let (_temp, vault) = fixture("restaurant", &[]);
        let snapshot = VaultSnapshot::load(&vault);
        let registry = AlbumRegistry::from_snapshot(&vault, &snapshot);
        let failure = plan_tidy(&vault, &registry, &snapshot, Some("nope"))
            .expect_err("unknown type refuses");
        assert_eq!(failure.code, "unknown_type");
    }

    const AGENT: &str = "*2026-12-21 08:00 · 🤖 athena.k3* — ";
    const FILED: &str = "*2026-12-22 19:30* — ";
    const PORT: &str = "question/port.md";

    /// A vault with one filed question, `dev#^port`, whose record holds
    /// `notes`. Question tasks are on.
    fn question_fixture(
        notes: &str,
    ) -> (tempfile::TempDir, PathBuf, TestEnvGuard) {
        let (temp, vault) = fixture("restaurant", &[]);
        let config = temp.path().join("config.yml");
        fs::write(&config, "questions:\n  type: QUESTION\n  album: question\n")
            .expect("config");
        let env =
            TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
        fs::create_dir_all(vault.join("question")).expect("folder");
        fs::create_dir_all(vault.join("done")).expect("archive");
        fs::write(
            vault.join("question.md"),
            album_note_with_dated_notes("question", true),
        )
        .expect("album");
        fs::write(
            vault.join("dev.md"),
            format!(
                "---\ntype: \"[[area]]\"\n---\n\
                 - [x] #task Which port? [type:: QUESTION] ^port\n\
                 \t- 🅰️ **ANSWER:** {AGENT}8080. · [[question/port|❓ record]]\n\
                 \t\t- Heat.\n\t\t\t- Deep.\n\t\t- Fans.\n"
            ),
        )
        .expect("task note");
        fs::write(vault.join(PORT), port_record(notes)).expect("record");
        (temp, vault, env)
    }

    fn port_record(notes: &str) -> String {
        record(
            "Which port?",
            &format!("\n## Notes\n\n{notes}"),
            "created: 2026-12-22T19:30:41-0500\n",
        )
    }

    fn flat_notes(note: &str) -> String {
        format!(
            "- {FILED}Answers [[{note}#^port]].\n\
             - {AGENT}Heat.\n  - Deep.\n- {AGENT}Fans.\n"
        )
    }

    fn nested_notes(note: &str) -> String {
        format!(
            "- {AGENT}Answers [[{note}#^port]].\n  \
               - Heat.\n    - Deep.\n  - Fans.\n"
        )
    }

    fn plan(vault: &Path) -> TidyPlan {
        let snapshot = VaultSnapshot::load(vault);
        let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
        plan_tidy(vault, &registry, &snapshot, None).expect("plans")
    }

    #[test]
    fn nesting_alone_is_a_change_and_is_done_once() {
        let (_temp, vault, _env) = question_fixture(&flat_notes("dev"));
        let report = dry_run_report(&vault, None);
        assert_eq!(report.changes.len(), 1);
        let change = &report.changes[0];
        assert_eq!(change.path, PORT);
        assert_eq!(change.after, port_record(&nested_notes("dev")));
        assert_eq!(change_names(change), "nested 2 answer details");
        assert_eq!(
            change_totals(&report.changes),
            "nested 2 answer details, restamped 0 notes, \
             0 empty Notes sections, 0 redundant H1s"
        );
        let payload = report.to_json();
        assert_eq!(payload["counts"]["answers_nested"], 2);
        assert_eq!(payload["counts"]["changed"], 1);
        assert_eq!(payload["changes"][0]["answers_nested"], 2);
        assert_eq!(payload["changes"][0]["notes_restamped"], 0);

        let host = || plan(&vault).verify_hosts;
        assert!(
            verify_clean(&vault, host()).is_err(),
            "nothing is written yet"
        );
        let hosts = host();
        fs::write(vault.join(PORT), &change.after).expect("write");
        assert_eq!(verify_clean(&vault, hosts), Ok(()));
        let again = dry_run_report(&vault, None);
        assert!(again.changes.is_empty());
        assert_eq!(again.to_json()["counts"]["answers_nested"], 0);
        assert_eq!(
            change_totals(&again.changes),
            "restamped 0 notes, 0 empty Notes sections, 0 redundant H1s"
        );
    }

    #[test]
    fn nesting_comes_before_the_other_rules_of_the_same_pass() {
        let later = "- 2026-12-23: Mine.\n";
        let (_temp, vault, _env) =
            question_fixture(&format!("{}{later}", flat_notes("dev")));
        let record = fs::read_to_string(vault.join(PORT)).expect("read");
        let headed =
            record.replacen("\n## Notes", "\n# Which port?\n\n## Notes", 1);
        fs::write(vault.join(PORT), &headed).expect("write");
        let report = dry_run_report(&vault, None);
        let change = &report.changes[0];
        assert_eq!(change.before, headed);
        assert_eq!(
            change.after.replacen("---\n## Notes", "---\n\n## Notes", 1),
            port_record(&format!(
                "{}- *2026-12-23 00:00* — Mine.\n",
                nested_notes("dev")
            ))
        );
        assert_eq!(
            change_names(change),
            "nested 2 answer details, restamped 1 note, redundant H1"
        );
    }

    #[test]
    fn an_archived_question_still_finds_its_record() {
        let (_temp, vault, _env) =
            question_fixture(&flat_notes("done/dev_done"));
        fs::rename(vault.join("dev.md"), vault.join("done/dev_done.md"))
            .expect("archive");
        let report = dry_run_report(&vault, None);
        assert_eq!(report.changes.len(), 1);
        assert_eq!(
            report.changes[0].after,
            port_record(&nested_notes("done/dev_done"))
        );
    }

    #[test]
    fn an_edit_of_the_task_makes_the_plan_stale() {
        let (_temp, vault, _env) = question_fixture(&flat_notes("dev"));
        let planned = plan(&vault);
        assert_eq!(planned.dependencies.validate(&vault), Ok(()));
        let task = fs::read_to_string(vault.join("dev.md")).expect("read");
        fs::write(vault.join("dev.md"), format!("{task}- More.\n"))
            .expect("edit");
        assert!(planned.dependencies.validate(&vault).is_err());
        let error = apply_and_commit(
            &vault,
            &ob::child_env(),
            planned_txn(&vault, planned),
        )
        .expect_err("the plan is stale");
        assert!(error.message.contains("dev.md"), "{}", error.message);
        assert_eq!(
            fs::read_to_string(vault.join(PORT)).expect("read"),
            port_record(&flat_notes("dev"))
        );
    }

    /// Whatever keeps an answer from being found, the other rules run.
    #[test]
    fn without_a_sure_answer_only_the_other_rules_run() {
        let off = "types: {}\n";
        let broken = "questions:\n  type: QUESTION\n";
        for (name, file, old, new) in [
            ("no task", "dev.md", "^port", "^other"),
            ("no question", "dev.md", "QUESTION", "BUILD"),
            ("another record", "dev.md", "[[question/port|", "[[eat/x|"),
            (
                "no record link",
                "dev.md",
                " · [[question/port|❓ record]]",
                "",
            ),
            (
                "two answers",
                "dev.md",
                "\t\t- Fans.\n",
                "\t\t- Fans.\n\t- 🅰️ **ANSWER:** Another.\n",
            ),
            ("no such note", PORT, "[[dev#^port]]", "[[gone#^port]]"),
            ("questions off", "../config.yml", "", off),
            ("broken config", "../config.yml", "", broken),
        ] {
            let (_temp, vault, _env) = question_fixture(&flat_notes("dev"));
            let edit = |file: &str, old: &str, new: &str| {
                let path = vault.join(file);
                let text = fs::read_to_string(&path).expect("read");
                let text = match old {
                    "" => new.to_owned(),
                    _ => {
                        assert!(text.contains(old), "{name}");
                        text.replacen(old, new, 1)
                    }
                };
                fs::write(path, text).expect("write");
            };
            edit(PORT, "\n## Notes", "\n# Which port?\n\n## Notes");
            edit(file, old, new);
            let report = dry_run_report(&vault, None);
            assert!(report.failure.is_none(), "{name}");
            assert_eq!(report.changes.len(), 1, "{name}");
            let change = &report.changes[0];
            assert!(change.h1_removed, "{name}");
            assert_eq!(change.answers_nested, 0, "{name}");
            assert!(
                change.after.contains(&format!("\n- {AGENT}Heat.\n")),
                "{name}: {}",
                change.after
            );
        }
    }

    #[test]
    fn only_the_selected_questions_album_is_nested() {
        let (_temp, vault, _env) = question_fixture(&flat_notes("dev"));
        // The same record in another album is not the one that is filed.
        fs::write(vault.join("eat/port.md"), port_record(&flat_notes("dev")))
            .expect("record");
        assert!(dry_run_report(&vault, Some("eat")).changes.is_empty());
        for selector in [None, Some("question")] {
            let report = dry_run_report(&vault, selector);
            let paths: Vec<&str> = report
                .changes
                .iter()
                .map(|change| change.path.as_str())
                .collect();
            assert_eq!(paths, [PORT]);
        }
    }

    fn git_head(vault: &Path) -> String {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(vault)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse runs");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }
}
