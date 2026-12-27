use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    error::Error as StdError,
    ffi::{OsStr, OsString},
    fmt, fs, iter,
    path::{Component, Path, PathBuf},
    process::{self, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

use chrono::{SecondsFormat, Utc};
use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use lopdf::{
    decode_text_string, encode_utf16_be, Document, Object, ObjectId,
    StringFormat,
};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{
    config as bob_config, env as bob_env, markdown, ob,
    style::{display_width, pad_right, Styler},
};

pub(crate) mod create;
pub(crate) mod ingest;
pub(crate) mod intake;

mod agent_credit;
mod annotation_tasks;
mod arxiv;
mod attach;
pub(crate) mod audible;
pub(crate) mod audible_cli;
// The Audible book metadata ladder; the audiobook route consumes it.
// Remove the allow once `create/audiobook_route.rs` lands.
mod audio;
#[allow(dead_code)]
mod audiobook;
mod birth;
pub(crate) mod callouts;
pub(crate) mod cli;
mod clip;
mod clip_adapter;
mod clip_url;
pub(crate) mod code_blocks;
pub(crate) mod code_catalog;
mod collection;
mod collection_name;
mod companion;
mod continuation;
pub(crate) mod diagrams;
mod doctor;
pub(crate) mod duplicate;
mod fetch;
pub(super) mod force;
mod frontmatter;
mod guard;
mod hooks;
pub(crate) mod image_guard;
mod image_notes;
mod intake_status;
mod io;
pub(crate) mod link_gate;
pub(crate) mod local_links;
pub(crate) mod reparent;
pub(crate) use io::rename_no_replace;
mod book_birth;
mod listen;
mod listen_feed;
mod marker;
mod marker_write;
#[cfg_attr(not(test), allow(dead_code))]
pub(super) mod meet;
pub(crate) mod meet_cli;
mod meeting_birth;
#[allow(dead_code)]
pub(crate) mod meeting_profile;
mod model;
mod note;
// Model and serializer are intentionally defined before their production callers;
// the following snapshot phases wire these crate-visible seams into projection.
#[allow(dead_code)]
pub(crate) mod note_snapshot;
pub(crate) mod pdf_dests;
pub(crate) mod pdf_links;
mod pdf_meta;
mod pdf_target;
pub(crate) mod pdf_write_policy;
mod podcast;
mod projection;
mod publish;
mod reading_execute;
mod reading_plan;
mod reading_queue;
// The family-planning seam: read-only recapture classification and
// allocation, consumed by the single-source and collection reread writers.
pub(crate) mod recapture;
// Same-day names for queued vault-note prints: replace or reserve, under
// a per-stem lock from naming to install.
mod queued_names;
mod region;
// Lock, precondition, scoped-git, and rollback helpers shared by rename
// and the overwrite transaction.
pub(crate) mod reference_mutation;
// Staged in-place overwrite of unannotated references; recovery hooks run
// before create, scan, rename, and standalone vault-sync can commit.
pub(crate) mod overwrite;
// `ref rename` consumes the shared mutation helpers and recovers a pending
// overwrite intent before its pre-sync.
mod relate_to;
pub(crate) mod rename;
mod render_tex;
mod report;
// This phase defines the planner seam consumed by the later render phase.
pub(crate) mod return_links;
mod scan_apply;
mod scan_json;
mod scan_plan;
mod scan_receipt;
mod scan_test;
pub(crate) mod sections;
mod sidecar;
mod sidecar_render;
pub(crate) mod source_store;
mod sources;
pub(crate) mod spotify;
mod stamp;
mod sync;
pub(crate) mod youtube;
// Shared prose-table records and improved-grid pass for pandoc PDF renders.
#[allow(dead_code)]
pub(crate) mod table_layout;
pub(crate) mod target;
#[cfg(test)]
mod tests;
pub(crate) mod text;
mod underline;
mod web_source;
mod workdir;

use annotation_tasks::*;
use audio::*;
use birth::*;
use cli::*;
use clip::*;
use companion::*;
use continuation::*;
use doctor::*;
use frontmatter::*;
use guard::*;
use hooks::*;
use image_notes::*;
use io::*;
use listen::*;
use marker::*;
use marker_write::*;
use model::*;
use note::*;
use projection::*;
use reading_execute::*;
use reading_plan::*;
use report::*;
use scan_apply::*;
use scan_json::*;
use scan_plan::*;
use scan_receipt::*;
use sidecar::*;
use sidecar_render::*;
use stamp::*;
use sync::*;
use text::*;
use underline::*;
use workdir::*;

pub(crate) const COMMAND_NAME: &str = "bob ref";
const DEFAULT_LIB_DIR: &str = "lib";
const DEFAULT_REF_DIR: &str = "ref";
const DEFAULT_XLIB_DIR: &str = "xlib";

const ENV_LEGACY_PRE_SCAN_COMMAND: &str = "BOB_HIGHLIGHTS_PRE_SCAN_COMMAND";
const ENV_LIB_DIR: &str = "BOB_HIGHLIGHTS_LIB_DIR";
const ENV_PRE_SCAN_HOOK: &str = "BOB_HIGHLIGHTS_PRE_SCAN_HOOK";
const ENV_IN_PRE_SCAN_HOOK: &str = "BOB_HIGHLIGHTS_IN_PRE_SCAN_HOOK";
pub(crate) const ENV_REF_DIR: &str = "BOB_HIGHLIGHTS_REF_DIR";
pub(crate) const ENV_XLIB_DIR: &str = "BOB_HIGHLIGHTS_XLIB_DIR";

const FIELD_STATUS: &str = "status";
const FIELD_PARENT: &str = "parent";
const FIELD_ID: &str = "id";
const FIELD_SOURCE_NOTE: &str = "source_note";
const FIELD_AGENT: &str = "agent";
const FIELD_AGENT_URL: &str = "agent_url";
const FIELD_RESEARCH: &str = "research";
const FIELD_NOTE_TYPE: &str = "type";
const FIELD_REF_TYPE: &str = "ref_type";
const FIELD_AUDIO: &str = "audio";
pub(crate) const FIELD_SOURCE_MARKDOWN: &str = "source_markdown";
pub(crate) const FIELD_SOURCE_CHAPTERS: &str = "source_chapters";
const NOTE_TYPE_VALUE: &str = "[[ref]]";
const STATUS_READY: &str = "ready";
const STATUS_NEXT: &str = "next";
const STATUS_WIP: &str = "wip";
const STATUS_READ: &str = "read";
const STATUS_ABANDONED: &str = "abandoned";
const STATUS_LEGACY: &str = "legacy";
const DEPRECATED_STATUS_UNREAD: &str = "unread";
const DEPRECATED_STATUS_DONE: &str = "done";
const ALLOWED_STATUS_VALUES: &[&str] = &[
    STATUS_READY,
    STATUS_NEXT,
    STATUS_WIP,
    STATUS_READ,
    STATUS_ABANDONED,
    STATUS_LEGACY,
];
const MARKER_REQUIRED_KEYS: &[&str] = &[FIELD_STATUS, FIELD_PARENT];
const COMMAND_MANAGED_FIELDS: &[&str] =
    &[FIELD_NOTE_TYPE, FIELD_REF_TYPE, FIELD_AUDIO];
pub(crate) const MANAGED_BODY_BEGIN: &str = "<!-- highlights:begin -->";
pub(crate) const MANAGED_BODY_END: &str = "<!-- highlights:end -->";
// Narrow `index`-phase seams: the sibling `ref_library` module builds its
// read-only rows on these without exposing task-line or projection types.
pub(crate) use arxiv::ArxivPaper;
pub(crate) use cli::{bob_dir_arg, ref_dir_arg, xlib_dir_arg};
pub(crate) use clip_url::{humanize_stem, percent_decode, validate_and_clean};
pub(crate) use continuation::group_page_label;
pub(crate) use frontmatter::split_frontmatter;
pub(crate) use marker::{
    is_known_ref_task_mark, normalize_deprecated_status_str,
    ref_task_mark_status, ref_task_mark_target_status,
};
pub(crate) use model::{Config, Result, UnresolvedImageNoteState};
pub(crate) use note::{configured_path, configured_path_from};
pub(crate) use reading_plan::apply_v2_migration_note;
pub(crate) use region::{
    is_marker_mirror_text, parse_follow_up_task, parse_managed_region,
    split_note_body, RegionBlockKind,
};
pub(crate) const SOURCE_LINK_ALIAS: &str = "🔖";
pub(crate) use sidecar::is_wikilink;
pub(crate) use sources::{collect_intake_records, IntakeRecord};
pub(crate) use sources::{collect_recorded_source_urls, RecordedSource};
const TASKS_SECTION_TITLE: &str = "Tasks";
const TASKS_SECTION_HEADING: &str = "## Tasks";
const PDF_TASK_BLOCK_ID: &str = "^ref";
const PDF_TASK_HIDE_TAG: &str = "#hide";
const PDF_TASK_TAG: &str = "#task";
const PDF_TASK_KIND_TAG: &str = "#ref";
const HIGHLIGHT_TASK_FIELD: &str = "h";
const LEGACY_HIGHLIGHT_TASK_FIELD: &str = "highlight_task";
const HIGHLIGHT_TASK_ID_VERSION: &str = "v1";
const SOURCE_TASK_BLOCK_ID_PREFIX: &str = "ht-";
const PIPELINE_VERSION: &str = "highlights-ref-mvp-4";
const REMOVED_HIGHLIGHTS_HEADING: &str = "### Removed highlights";
const TEXTBUNDLE_TEXT_FILES: &[&str] = &["text.md", "text.markdown"];

const FIELD_CREATED: &str = "created";
const FIELD_SOURCE_PDF: &str = "source_pdf";
const FIELD_SOURCE_PDF_SHA256: &str = "source_pdf_sha256";
const FIELD_HIGHLIGHTS_SIDECAR: &str = "highlights_sidecar";
const FIELD_HIGHLIGHTS_COUNT: &str = "highlights_count";
const FIELD_HIGHLIGHTS_SYNCED_AT: &str = "highlights_synced_at";
const FIELD_MARKER_BASE: &str = "highlights_marker_base";
const FIELD_MARKER_REPLACED_HASH: &str = "highlights_marker_replaced_hash";
const FIELD_MARKER_HASH: &str = "highlights_marker_hash";
const FIELD_MARKER_FIELDS: &str = "highlights_marker_fields";
const FIELD_PIPELINE_VERSION: &str = "pipeline_version";

const PIPELINE_FIELDS: &[&str] = &[
    FIELD_SOURCE_PDF,
    FIELD_SOURCE_PDF_SHA256,
    FIELD_HIGHLIGHTS_SIDECAR,
    FIELD_HIGHLIGHTS_COUNT,
    FIELD_HIGHLIGHTS_SYNCED_AT,
    FIELD_MARKER_BASE,
    FIELD_MARKER_REPLACED_HASH,
    FIELD_MARKER_HASH,
    FIELD_MARKER_FIELDS,
    FIELD_PIPELINE_VERSION,
];

const FIELD_CAPTURED: &str = "captured";
const FIELD_RETURN_LINKS: &str = "return_links";
const FIELD_HIDDEN_NOTES: &str = "hidden_notes";
const COMMON_USER_FIELDS: &[&str] = &[
    FIELD_PARENT,
    "title",
    FIELD_ID,
    FIELD_RESEARCH,
    "aliases",
    "topics",
    "source_url",
    FIELD_SOURCE_NOTE,
    FIELD_AGENT,
    FIELD_AGENT_URL,
    "author",
    "published",
    "duration_seconds",
    "video_format",
    "shared_at_seconds",
    "summary",
    FIELD_CAPTURED,
    FIELD_RETURN_LINKS,
    FIELD_HIDDEN_NOTES,
];

/// A bare `bob ref jobs` (or bare flags) lists: rewrite to
/// `jobs list …` so `list` stays the flag-only, read-only default.
/// Help, explicit subcommands, and unknown words pass through. The
/// rewrite also applies when `bob ref`'s own flags (`-n`/`--no-hooks`)
/// come before `jobs`, so `bob ref -n jobs` lists.
fn default_jobs_args(args: Vec<OsString>) -> Vec<OsString> {
    let mut prefix = 0;
    while args.get(prefix).is_some_and(|arg| {
        arg == OsStr::new("-n") || arg == OsStr::new("--no-hooks")
    }) {
        prefix += 1;
    }
    let Some(first) = args.get(prefix) else {
        return args;
    };
    if first != OsStr::new("jobs") {
        return args;
    }
    let rest = &args[prefix + 1..];
    let Some(second) = rest.first() else {
        let mut out = args[..prefix].to_vec();
        out.push(OsString::from("jobs"));
        out.push(OsString::from("list"));
        return out;
    };
    if second == OsStr::new("-h")
        || second == OsStr::new("--help")
        || second == OsStr::new("list")
        || second == OsStr::new("run")
    {
        return args;
    }
    if second.to_string_lossy().starts_with('-') {
        let mut out = args[..prefix].to_vec();
        out.push(OsString::from("jobs"));
        out.push(OsString::from("list"));
        out.extend(rest.iter().cloned());
        return out;
    }
    args
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let args = default_jobs_args(args);
    // The force-mode decoder reads bareness from the raw argv (clap
    // indices alone cannot separate bare `-f` from an explicit
    // `--force=` value). Only the create path needs it. The subcommand
    // token sits after any top-level options (for example `-n` in
    // `bob ref -n create ...`), so locate it instead of assuming it is
    // first.
    let create_raw: Vec<OsString> = args
        .iter()
        .position(|arg| arg == "create" || arg == "clip")
        .map(|pos| args.iter().skip(pos + 1).cloned().collect())
        .unwrap_or_default();
    let matches = match build_cli().try_get_matches_from(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => {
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
            return exit_code;
        }
    };

    match matches.subcommand() {
        Some(("create", sub_matches)) => create::run(sub_matches, &create_raw),
        Some(("find", sub_matches)) => {
            crate::native::ref_library::cli::run_find(sub_matches)
        }
        Some(("list", sub_matches)) => {
            crate::native::ref_library::cli::run_list(sub_matches)
        }
        Some(("rename", sub_matches)) => rename::run(sub_matches),
        Some(("reparent", sub_matches)) => reparent::run(sub_matches),
        Some(("attach-source", sub_matches)) => {
            crate::native::ref_library::cli::run_attach_source(sub_matches)
        }
        Some(("code", sub_matches)) => {
            crate::native::ref_library::cli::run_code(sub_matches)
        }
        Some(("links", sub_matches)) => {
            crate::native::ref_library::cli::run_links(sub_matches)
        }
        Some(("recatalog", sub_matches)) => {
            crate::native::ref_library::cli::run_recatalog(sub_matches)
        }
        Some(("show", sub_matches)) => {
            crate::native::ref_library::cli::run_show(sub_matches)
        }
        Some(("today", sub_matches)) => {
            crate::native::ref_library::today::run_today(sub_matches)
        }
        Some(("migrate-tasks", sub_matches)) => {
            crate::native::ref_library::migrate_tasks::run_migrate_tasks(
                sub_matches,
            )
        }
        Some(("migrate-zorg", sub_matches)) => {
            crate::native::ref_library::migrate_zorg::run_migrate_zorg(
                sub_matches,
            )
        }
        Some(("jobs", sub_matches)) => {
            crate::native::ref_jobs::run(sub_matches)
        }
        Some(("scan", sub_matches)) => {
            run_scan(sub_matches, no_hooks_flag(&matches, sub_matches))
        }
        Some(("sync", sub_matches)) => run_sync(sub_matches),
        Some(("doctor", sub_matches)) => {
            run_doctor(sub_matches, no_hooks_flag(&matches, sub_matches))
        }
        Some(("marker", sub_matches)) => run_marker(sub_matches),
        Some(("meet", sub_matches)) => meet_cli::run(sub_matches),
        _ => 2,
    }
}

fn no_hooks_flag(root_matches: &ArgMatches, sub_matches: &ArgMatches) -> bool {
    root_matches.get_flag("no-hooks") || sub_matches.get_flag("no-hooks")
}

fn run_scan(matches: &ArgMatches, no_hooks: bool) -> i32 {
    let json = matches
        .get_one::<String>("format")
        .is_some_and(|format| format == "json");
    if json && matches.get_flag("verbose") {
        eprintln!(
            "error: the argument '--format <FORMAT>' cannot be used with '--verbose'\n\nUsage: bob ref scan [OPTIONS]\n\nFor more information, try '--help'."
        );
        return 2;
    }
    let config = Config::from_matches(matches);
    if matches.get_flag("intake-only") {
        let dry_run = matches.get_flag("dry-run");
        return if json {
            scan_intake_only_json(&config, dry_run)
        } else {
            intake::scan_intake_only(&config, dry_run)
        };
    }
    let options = SyncOptions {
        dry_run: matches.get_flag("dry-run"),
        write_pdf: matches.get_flag("write-pdfs"),
        prefer: None,
        ignore_unannotated_sidecar: false,
        book_birth: None,
        birth_minute: None,
    };
    let scope = match resolve_scan_scope(&config, matches) {
        Ok(scope) => scope,
        Err(error) => {
            if json {
                let mode = if options.dry_run { "dry_run" } else { "write" };
                let line = render_scan_error_envelope(
                    &config,
                    options,
                    mode,
                    None,
                    Vec::new(),
                    &error,
                    false,
                );
                println!("{line}");
                return 1;
            }
            return report_result(Err(error));
        }
    };
    let scoped = scope.is_scoped();
    let queued =
        (!options.dry_run && !scoped).then(|| queued_xlib_count(&config));
    if json {
        let code = scan_library_json(
            &config,
            options,
            jobs_from_matches(matches),
            no_hooks,
            matches.get_flag("attended"),
            scope,
        );
        if scoped {
            return code;
        }
        let failure = (code != 0).then(|| {
            format!("bob ref scan --format json exited with code {code}")
        });
        record_scan_status(
            queued,
            failure.map(|message| ("scan_failed", message)),
        );
        return code;
    }
    let result = scan_library(
        &config,
        options,
        jobs_from_matches(matches),
        matches.get_flag("verbose"),
        no_hooks,
        matches.get_flag("attended"),
        scope,
    );
    if scoped {
        return report_result(result);
    }
    let failure = result.as_ref().err().map(|error| {
        (error.code.unwrap_or("scan_failed"), error.message.clone())
    });
    record_scan_status(queued, failure);
    report_result(result)
}

/// `xlib/` PDFs waiting before a writing full scan, which files them.
fn queued_xlib_count(config: &Config) -> usize {
    let mut pending = Vec::new();
    if config.xlib_dir.is_dir()
        && collect_pdf_paths_from_dir(&config.xlib_dir, &mut pending).is_err()
    {
        return 0;
    }
    pending.len()
}

/// Record a writing full scan in the per-host intake status; `queued` is
/// `None` for a dry run, which records nothing.
fn record_scan_status(
    queued: Option<usize>,
    failure: Option<(&'static str, String)>,
) {
    const COMMAND: &str = "bob ref scan";
    let Some(queued) = queued else { return };
    match failure {
        None => {
            if let Some(warning) =
                intake_status::record_success(COMMAND, queued)
            {
                eprintln!("{warning}");
            }
        }
        Some((reason, message)) => {
            if let Some(warning) =
                intake_status::record_failure(COMMAND, reason, &message)
            {
                eprintln!("{warning}");
            }
        }
    }
}

/// Resolve the requested degree of cross-PDF parallelism for `scan`.
///
/// Defaults to the number of available CPU cores; `--jobs 1` forces the
/// original sequential behavior.
fn jobs_from_matches(matches: &ArgMatches) -> usize {
    matches
        .get_one::<u64>("jobs")
        .map(|jobs| *jobs as usize)
        .unwrap_or_else(default_jobs)
}

fn default_jobs() -> usize {
    crate::native::worker_threads::available(1)
}

fn run_sync(matches: &ArgMatches) -> i32 {
    let config = Config::from_matches(matches);
    let pdf = match resolve_pdf_argument(&config, matches) {
        Ok(pdf) => pdf,
        Err(error) => return report_result(Err(error)),
    };
    let options = SyncOptions {
        dry_run: matches.get_flag("dry-run"),
        write_pdf: matches.get_flag("write-pdf"),
        prefer: prefer_from_matches(matches),
        ignore_unannotated_sidecar: false,
        book_birth: None,
        birth_minute: None,
    };

    report_result(sync_pdf(&config, &pdf, options))
}

fn run_doctor(matches: &ArgMatches, no_hooks: bool) -> i32 {
    let config = Config::from_matches(matches);
    report_result(doctor_vault(&config, no_hooks))
}

fn run_marker(matches: &ArgMatches) -> i32 {
    let config = Config::from_matches(matches);
    let pdf = match resolve_pdf_argument(&config, matches) {
        Ok(pdf) => pdf,
        Err(error) => return report_result(Err(error)),
    };
    report_result(show_marker(&config, &pdf))
}

/// Resolve a `sync`/`marker` PDF argument against the cwd and normalize it
/// lexically, keeping the configured `lib/` or `xlib/` spelling when only a
/// symlinked directory separates them. The cwd is physical (macOS reports
/// `/private/var` for `/var`), so a relative path could otherwise miss the
/// library and plan a flat duplicate note.
fn resolve_pdf_argument(
    config: &Config,
    matches: &ArgMatches,
) -> Result<PathBuf> {
    let pdf = stamp::resolve_exact_output_path(&required_path(matches, "pdf"))?;
    Ok(rebase_onto_library(
        pdf,
        &[&config.lib_dir, &config.xlib_dir],
    ))
}

/// Resolve the repeatable `scan --pdf` selector into a [`ScanScope`].
/// `None` (no flag) is the full library. Each value reuses the
/// `sync`/`marker` resolution (cwd, tilde, lexical normalize, rebase onto
/// `lib/`/`xlib/`), then must land under the configured `lib_dir` as an
/// existing regular `.pdf` file. Any other path fails the whole run before
/// any lock or hook with coded error `pdf_not_in_library`.
fn resolve_scan_scope(
    config: &Config,
    matches: &ArgMatches,
) -> Result<ScanScope> {
    let Some(values) = matches.get_many::<OsString>("pdf") else {
        return Ok(ScanScope::Library);
    };
    let mut pdfs = Vec::new();
    for raw in values {
        pdfs.push(resolve_single_scan_pdf(config, Path::new(raw))?);
    }
    pdfs.sort();
    pdfs.dedup();
    if pdfs.is_empty() {
        return Ok(ScanScope::Library);
    }
    Ok(ScanScope::Pdfs(pdfs))
}

fn resolve_single_scan_pdf(config: &Config, raw: &Path) -> Result<PathBuf> {
    let resolved = stamp::resolve_exact_output_path(raw).map_err(|error| {
        CommandError::new(error.message.clone()).with_code("pdf_not_in_library")
    })?;
    let pdf =
        rebase_onto_library(resolved, &[&config.lib_dir, &config.xlib_dir]);
    if !is_pdf_path(&pdf) {
        return Err(CommandError::new(format!(
            "not a PDF: {} (expected a .pdf file)",
            pdf.display()
        ))
        .with_code("pdf_not_in_library"));
    }
    if pdf.starts_with(&config.xlib_dir) {
        return Err(CommandError::new(format!(
            "PDF is queued in xlib/: {} (hint: queued intake is filed by `bob ref scan` or `bob ref scan -i`)",
            pdf.display()
        ))
        .with_code("pdf_not_in_library"));
    }
    if !pdf.starts_with(&config.lib_dir) {
        return Err(CommandError::new(format!(
            "PDF is outside the library: {} (expected under {})",
            pdf.display(),
            config.lib_dir.display()
        ))
        .with_code("pdf_not_in_library"));
    }
    match fs::metadata(&pdf) {
        Ok(meta) if meta.is_file() => Ok(pdf),
        Ok(_) => Err(CommandError::new(format!(
            "PDF is not a regular file: {}",
            pdf.display()
        ))
        .with_code("pdf_not_in_library")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(
            CommandError::new(format!("PDF does not exist: {}", pdf.display()))
                .with_code("pdf_not_in_library"),
        ),
        Err(error) => Err(CommandError::new(format!(
            "cannot stat PDF {}: {error}",
            pdf.display()
        ))
        .with_code("pdf_not_in_library")),
    }
}

fn rebase_onto_library(pdf: PathBuf, roots: &[&Path]) -> PathBuf {
    if roots.iter().any(|root| pdf.starts_with(root)) {
        return pdf;
    }
    // Canonicalize directories only, so a symlinked PDF file keeps its own
    // path and identity.
    let (Some(parent), Some(name)) = (pdf.parent(), pdf.file_name()) else {
        return pdf;
    };
    let Ok(real_parent) = parent.canonicalize() else {
        return pdf;
    };
    for root in roots {
        if let Ok(real_root) = root.canonicalize()
            && let Ok(relative) = real_parent.strip_prefix(&real_root)
        {
            return root.join(relative).join(name);
        }
    }
    pdf
}

fn report_result(result: Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{COMMAND_NAME}: {error}");
            1
        }
    }
}
