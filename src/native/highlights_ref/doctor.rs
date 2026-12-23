//! Vault doctor checks and xlib intake.
use super::intake_status;
use super::*;
use crate::native::{env as bob_env, ref_jobs::age_short_secs};
use std::time::SystemTime;

pub(super) fn show_marker(config: &Config, pdf: &Path) -> Result<()> {
    let marker = read_pdf_marker(pdf)?;
    let marker_input = parse_marker_with_normalization(&marker.contents)?;
    print_config_report("marker", config);
    println!("pdf: {}", pdf.display());
    println!("marker_page: {}", marker.page_number);
    println!("marker_note: {}", marker.note_number);
    if let Some(label) = status_normalization_label(StatusNormalization {
        marker: marker_input.status_normalized,
        ..StatusNormalization::default()
    }) {
        println!("status_normalization: {label}");
    }
    println!("marker_raw:");
    print!("{}", marker.contents);
    if !marker.contents.ends_with('\n') {
        println!();
    }
    println!("marker_rendered:");
    print!("{}", render_marker(&marker_input.projection)?);
    println!("writes: none");
    Ok(())
}

/// A queued `xlib/` PDF older than this makes `doctor` warn.
const XLIB_STALE_SECS: i64 = 3600;

/// Age of the oldest file by modification time; `None` when no mtime reads.
fn oldest_age_secs(paths: &[PathBuf]) -> Option<i64> {
    let now = SystemTime::now();
    paths
        .iter()
        .filter_map(|path| fs::metadata(path).ok()?.modified().ok())
        .filter_map(|modified| now.duration_since(modified).ok())
        .map(|age| age.as_secs() as i64)
        .max()
}

/// The `intake_last:` row: the recorded success and failure, newest first.
fn intake_last_summary() -> String {
    let status = intake_status::read().unwrap_or_default();
    let age = |at: &str| {
        intake_status::age_secs(at)
            .map_or_else(|| "time unknown".to_string(), age_short_secs)
    };
    let mut parts = Vec::new();
    if let Some(ok) = &status.last_success {
        parts.push((
            ok.at.clone(),
            format!(
                "ok {} ago ({}, {} filed)",
                age(&ok.at),
                ok.command,
                ok.filed
            ),
        ));
    }
    if let Some(fail) = &status.last_failure {
        parts.push((
            fail.at.clone(),
            format!(
                "failure {} ago ({}: {})",
                age(&fail.at),
                fail.reason,
                one_line_message(&fail.message)
            ),
        ));
    }
    if parts.is_empty() {
        return "none recorded".to_string();
    }
    parts.sort_by(|a, b| b.0.cmp(&a.0));
    parts
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// First non-empty line of a recorded failure, trimmed and capped so the
/// doctor row stays on one line.
fn one_line_message(message: &str) -> String {
    let line = message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    const MAX: usize = 120;
    let mut chars = line.chars();
    let truncated: String = chars.by_ref().take(MAX).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

pub(super) fn doctor_vault(config: &Config, no_hooks: bool) -> Result<()> {
    print_config_report("doctor", config);
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    if no_hooks {
        println!("pre_scan_hook: skipped (--no-hooks)");
    } else {
        match configured_pre_scan_hook(no_hooks) {
            Ok(pre_scan_hook) => {
                check_pre_scan_hook(pre_scan_hook.as_ref(), &mut failures);
            }
            Err(error) => {
                println!("pre_scan_hook: fail ({error})");
                failures.push(error.to_string());
            }
        }
    }
    let layout_valid = match validate_library_layout(config) {
        Ok(()) => true,
        Err(error) => {
            failures.push(error.to_string());
            false
        }
    };

    print_path_check("vault_path", &config.bob_dir, config.bob_dir.is_dir());
    if !config.bob_dir.is_dir() {
        failures.push(format!(
            "vault path does not exist or is not a directory: {}",
            config.bob_dir.display()
        ));
    }

    print_path_check("library_dir", &config.lib_dir, config.lib_dir.is_dir());
    if !config.lib_dir.is_dir() {
        failures.push(format!(
            "library directory does not exist or is not a directory: {}",
            config.lib_dir.display()
        ));
    }

    print_path_check("ref_dir", &config.ref_dir, config.ref_dir.is_dir());
    if !config.ref_dir.is_dir() {
        failures.push(format!(
            "reference directory does not exist or is not a directory: {}",
            config.ref_dir.display()
        ));
    }

    print_path_check("xlib_dir", &config.xlib_dir, config.xlib_dir.is_dir());
    if !config.xlib_dir.is_dir() {
        warnings.push(format!(
            "xlib intake directory does not exist: {} (bob ref create creates it on demand)",
            config.xlib_dir.display()
        ));
    }
    let mut xlib_oldest_secs = None;
    let xlib_pending = if layout_valid && config.xlib_dir.is_dir() {
        let mut pending = Vec::new();
        match collect_pdf_paths_from_dir(&config.xlib_dir, &mut pending) {
            Ok(()) => {
                xlib_oldest_secs = oldest_age_secs(&pending);
                pending.len()
            }
            Err(error) => {
                failures.push(error.to_string());
                0
            }
        }
    } else {
        0
    };
    match xlib_oldest_secs {
        Some(secs) if xlib_pending > 0 => {
            println!(
                "xlib_pending: {xlib_pending} · oldest {}",
                age_short_secs(secs)
            );
            if secs >= XLIB_STALE_SECS {
                warnings.push(format!(
                    "xlib intake: {xlib_pending} queued, oldest {} — run bob ref scan -i (the bob-ref-intake timer drains it on athena and apollo)",
                    age_short_secs(secs)
                ));
            }
        }
        _ => println!("xlib_pending: {xlib_pending}"),
    }
    println!("intake_last: {}", intake_last_summary());
    let orphan_audio = if layout_valid && config.xlib_dir.is_dir() {
        match collect_orphan_audio(config) {
            Ok(paths) => paths,
            Err(error) => {
                failures.push(error.to_string());
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    println!("xlib_orphan_audio: {}", orphan_audio.len());
    for path in &orphan_audio {
        warnings.push(format!(
            "orphan companion audio has no PDF in xlib or lib: {}",
            display_vault_relative_path(config, path)
        ));
    }
    if layout_valid && let Err(error) = plan_xlib_intake(config) {
        failures.push(error.to_string());
    }

    let pdfs = if config.lib_dir.is_dir() {
        match collect_pdf_paths(config, false) {
            Ok(pdfs) => pdfs,
            Err(error) => {
                failures.push(error.to_string());
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    println!("pdf_count: {}", pdfs.len());

    let mut sidecar_count = 0usize;
    let mut missing_sidecars = Vec::new();
    for pdf in &pdfs {
        match discover_sidecar_path(pdf) {
            Ok(Some(_)) => sidecar_count += 1,
            Ok(None) => missing_sidecars.push(pdf.clone()),
            Err(error) => failures.push(error.to_string()),
        }
    }
    println!("sidecars_found: {sidecar_count}");
    println!("sidecars_missing: {}", missing_sidecars.len());
    if !missing_sidecars.is_empty() {
        warnings.push(format!(
            "{} PDF(s) do not have a Highlights sidecar",
            missing_sidecars.len()
        ));
    }

    let mut readable_markers = 0usize;
    for pdf in &pdfs {
        match read_pdf_marker(pdf)
            .and_then(|marker| parse_marker(&marker.contents).map(|_| marker))
        {
            Ok(_) => readable_markers += 1,
            Err(error) => failures.push(format!("{}: {error}", pdf.display())),
        }
    }
    println!("pdf_markers_readable: {readable_markers}");
    println!(
        "pdf_marker_errors: {}",
        pdfs.len().saturating_sub(readable_markers)
    );

    append_pdf_write_coordination_row(&mut warnings);

    match git_status(config, &[])? {
        GitStatus::MissingCommand => {
            println!("git: fail (command not found)");
            failures.push("git command not found".to_string());
        }
        GitStatus::NotWorktree => {
            println!("git: fail (vault is not a worktree)");
            failures.push(format!(
                "vault is not a Git worktree: {}",
                config.bob_dir.display()
            ));
        }
        GitStatus::NotOwnRepository { toplevel } => {
            println!("git: fail (vault is not its own Git repository)");
            failures.push(format!(
                "vault {} is not its own Git repository: it sits inside {}",
                config.bob_dir.display(),
                toplevel.display()
            ));
        }
        GitStatus::Worktree { entries } if entries.is_empty() => {
            println!("git: ok (clean worktree)");
        }
        GitStatus::Worktree { entries } => {
            println!("git: fail (dirty worktree)");
            println!("git_dirty_count: {}", entries.len());
            for entry in entries.iter().take(20) {
                println!("  {}", entry.raw);
            }
            failures
                .push(format!("vault has {} dirty Git path(s)", entries.len()));
        }
    }

    match create::pandoc_command() {
        Some(command) => {
            println!("pandoc: available ({})", command.to_string_lossy());
        }
        None => {
            println!("pandoc: warn (command not found)");
            warnings.push(
                "pandoc command not found; Markdown PDF creation is unavailable"
                    .to_string(),
            );
        }
    }

    super::render_tex::append_tex_doctor_rows(&mut warnings);

    // The fetcher checks `BOB_HIGHLIGHTS_CURL` first, so doctor does too.
    if let Some(override_curl) =
        bob_env::var_os(super::fetch::ENV_CURL_OVERRIDE)
            .filter(|value| !value.is_empty())
            .map(std::path::PathBuf::from)
    {
        #[cfg(unix)]
        let usable = if override_curl.components().count() == 1 {
            super::clip_adapter::find_on_path(&override_curl.to_string_lossy())
                .is_some()
        } else {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::metadata(&override_curl).is_ok_and(|m| {
                m.is_file() && m.permissions().mode() & 0o111 != 0
            })
        };
        #[cfg(not(unix))]
        let usable = if override_curl.components().count() == 1 {
            super::clip_adapter::find_on_path(&override_curl.to_string_lossy())
                .is_some()
        } else {
            override_curl.is_file()
        };
        if usable {
            println!("curl: available ({})", override_curl.display());
        } else {
            println!(
                "curl: warn (override {} not found or not executable)",
                override_curl.display()
            );
            warnings.push(format!(
                "curl override {} does not exist or is not executable; PDF URL and arXiv targets are unavailable",
                override_curl.display()
            ));
        }
    } else {
        match super::clip_adapter::find_on_path("curl") {
            Some(path) => {
                println!("curl: available ({})", path.display());
            }
            None => {
                println!("curl: warn (command not found)");
                warnings.push(
                    "curl command not found; PDF URL and arXiv targets are unavailable"
                        .to_string(),
                );
            }
        }
    }

    append_web_clip_doctor_rows(&mut warnings);
    append_listen_doctor_row(&mut warnings);
    super::listen_feed::append_listen_feed_doctor_row(&mut warnings);
    append_url_routing_doctor_row(&mut warnings);
    crate::native::ref_jobs::append_ref_jobs_doctor_row(&mut warnings);
    append_library_doctor_rows(config, &mut warnings);
    crate::native::kept_versions::append_doctor_rows(
        &config.bob_dir,
        &mut warnings,
    );

    if !warnings.is_empty() {
        println!("warnings:");
        for warning in &warnings {
            println!("  {warning}");
        }
    }

    println!("writes: none");
    if failures.is_empty() {
        println!("result: ok");
        Ok(())
    } else {
        println!("result: failed");
        Err(CommandError::new(format!(
            "doctor found failing checks:\n  {}",
            failures.join("\n  ")
        )))
    }
}

/// macOS reports `on`/`off`; elsewhere the key is accepted and inert.
pub(super) struct PdfWriteCoordinationDoctor {
    pub line: &'static str,
    pub warning: Option<&'static str>,
}

/// Both branches stay compile-visible on Linux via `cfg!`.
pub(super) fn pdf_write_coordination_doctor(
    coordinate: bool,
) -> PdfWriteCoordinationDoctor {
    if cfg!(target_os = "macos") {
        if coordinate {
            PdfWriteCoordinationDoctor {
                line: "on",
                warning: None,
            }
        } else {
            PdfWriteCoordinationDoctor {
                line: "off",
                warning: Some(
                    "highlights.coordinate_pdf_writes is off: marker writes replace PDFs open in Highlights without asking it to save first",
                ),
            }
        }
    } else {
        PdfWriteCoordinationDoctor {
            line: "n/a (no OS file coordination)",
            warning: None,
        }
    }
}

fn append_pdf_write_coordination_row(warnings: &mut Vec<String>) {
    let coordinate =
        match bob_config::load_highlights_config(&bob_config::config_path()) {
            Ok(config) => config.coordinate_pdf_writes(),
            Err(error) => {
                let message = match error {
                    bob_config::ConfigError::Read(message)
                    | bob_config::ConfigError::Invalid(message) => message,
                };
                println!("pdf_write_coordination: warn ({message})");
                warnings.push(format!(
                "highlights.coordinate_pdf_writes could not be read: {message}"
            ));
                return;
            }
        };
    let status = pdf_write_coordination_doctor(coordinate);
    println!("pdf_write_coordination: {}", status.line);
    if let Some(warning) = status.warning {
        warnings.push(warning.to_string());
    }
}

/// URL-routing policy row: the effective toggles and exclusions.
/// A config error turns routing off with a warning; it never fails
/// the vault doctor.
fn append_url_routing_doctor_row(warnings: &mut Vec<String>) {
    match crate::native::url_routing::UrlRoutingPolicy::load() {
        Ok(policy) => {
            let excludes = if policy.exclude_hosts.is_empty() {
                "none".to_string()
            } else {
                policy.exclude_hosts.join(", ")
            };
            println!(
                "url routing: capture {} · gkeep {} · excludes {excludes}",
                if policy.capture { "on" } else { "off" },
                if policy.gkeep { "on" } else { "off" },
            );
        }
        Err(error) => {
            let message = match error {
                bob_config::ConfigError::Read(message)
                | bob_config::ConfigError::Invalid(message) => message,
            };
            println!("url routing: warn (off: {message})");
            warnings.push(format!("URL routing is off: {message}"));
        }
    }
}

/// Library health and coverage rows (phase `doctor` of
/// `plan:202610/bob_ref_reference_library.md`).
///
/// These rows read the vault through the read-only ref index and never fail
/// the command: every problem is a warning. The `library diagnostics` rollup
/// skips `marker_mirror_excluded`, which has its own `annotations` row.
fn append_library_doctor_rows(config: &Config, warnings: &mut Vec<String>) {
    let library = crate::native::ref_library::LibraryConfig {
        bob_dir: config.bob_dir.clone(),
        ref_dir: config.ref_dir.clone(),
        xlib_dir: config.xlib_dir.clone(),
    };
    let index = match crate::native::ref_library::build_index(&library) {
        Ok(index) => index,
        Err(error) => {
            println!("library: unavailable ({error})");
            warnings
                .push(format!("reference library index unavailable: {error}"));
            return;
        }
    };

    let counts = &index.counts;
    println!(
        "library: ok ({} · {} finished · {} started · {} queued · {} dropped · {} unknown)",
        plural_notes(counts.notes),
        counts.finished,
        counts.started,
        counts.queued,
        counts.dropped,
        counts.unknown,
    );

    append_library_diagnostics_row(&index.rows, warnings);
    append_ref_tasks_row(&index, warnings);
    append_parents_row(&config.bob_dir, warnings);
    append_library_identity_row(&index.rows, warnings);
    append_reference_ids_row(&index.rows, warnings);
    append_library_annotations_row(&index.rows, warnings);
    append_ref_sources_row(config, &index.rows, warnings);
    append_book_chains_row(config, &index.rows, warnings);
    append_pdf_links_row(config, &index.rows, warnings);

    let zorg: crate::native::ref_library::ZorgCoverage =
        crate::native::ref_library::count_zorg_records(
            &config.bob_dir,
            &config.ref_dir,
            &index.rows,
        );
    if zorg.total == 0 {
        println!(
            "coverage: ok (no unindexed zorg-era reading records outside ref/)"
        );
    } else {
        let mut entries = zorg
            .top_files()
            .iter()
            .map(|(path, count)| format!("{path} {count}"))
            .collect::<Vec<_>>();
        if zorg.per_file.len() > entries.len() {
            entries.push("…".to_string());
        }
        let record_word = if zorg.total == 1 {
            "record outside ref/ is"
        } else {
            "records outside ref/ are"
        };
        println!(
            "coverage: warn (~{} zorg-era reading {record_word} not indexed: {})",
            zorg.total,
            entries.join(", "),
        );
        warnings.push(format!(
            "{} unindexed zorg-era reading records outside ref/",
            zorg.total,
        ));
    }
}

/// Report damage to a stored book's project chapter chain. The catalog is a
/// scan-healed projection; chapter task identities and Depends-On edges are
/// authored project state and are only diagnosed here.
fn append_book_chains_row(
    config: &Config,
    rows: &[crate::native::ref_library::RefRow],
    warnings: &mut Vec<String>,
) {
    let mut checked = 0usize;
    let mut problems: Vec<(String, String)> = Vec::new();
    for row in rows
        .iter()
        .filter(|row| row.ref_type.as_deref() == Some("books"))
    {
        let note_path = config.bob_dir.join(&row.path);
        let note = match read_note(&note_path) {
            Ok(note) => note,
            Err(error) => {
                problems.push((row.path.clone(), error.to_string()));
                continue;
            }
        };
        let Some(pointer_value) = note.frontmatter_value(FIELD_SOURCE_CHAPTERS)
        else {
            // Classic and legacy book notes predate the chapter-project
            // contract and have no stored outline to validate.
            continue;
        };
        let Some(pointer) = pointer_value.as_string() else {
            problems.push((
                row.path.clone(),
                "source_chapters is not a string".to_string(),
            ));
            continue;
        };
        let stem = Path::new(&row.path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        if stem.is_empty() {
            problems.push((
                row.path.clone(),
                "reference note has no usable stem".to_string(),
            ));
            continue;
        }
        let outline = match crate::native::books::store::read_chapters_store(
            &config.bob_dir,
            stem,
            pointer,
        ) {
            Ok(outline) => outline,
            Err(error) => {
                problems.push((row.path.clone(), error));
                continue;
            }
        };
        checked += 1;
        let project_name =
            crate::native::books::plan::book_project_basename(stem);
        let project_path = config.bob_dir.join(&project_name);
        let project = match fs::read_to_string(&project_path) {
            Ok(project) => project,
            Err(error) => {
                problems.push((
                    row.path.clone(),
                    format!("cannot read {project_name}: {error}"),
                ));
                continue;
            }
        };
        for issue in crate::native::books::maintenance::chapter_chain_issues(
            &project, &outline,
        ) {
            problems.push((row.path.clone(), issue));
        }
    }

    if problems.is_empty() {
        println!("book chapters: ok ({checked} checked)");
        return;
    }
    let damaged_books = problems
        .iter()
        .map(|(path, _)| path)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let examples = problems
        .iter()
        .take(3)
        .map(|(path, issue)| format!("{path}: {issue}"))
        .collect::<Vec<_>>()
        .join("; ");
    println!(
        "book chapters: warn ({damaged_books} damaged · {examples} — bob ref scan restores the catalog; repair project Depends-On links)"
    );
    warnings.push(format!("{damaged_books} book chapter chains need repair"));
}

/// Link audit row (phase `audit` of `plan:202612/ref_pdf_local_links.md`).
///
/// For every bob-rendered reference (one with a `source_markdown` pointer),
/// classify its PDF's links with the read-only `gate` classifier. Prints
/// `pdf links: ok (N PDFs checked)` or
/// `pdf links: warn (B of N PDFs carry V links that cannot open (...))`,
/// plus one warning naming up to the 10 worst references. Carried-file drift
/// (bytes no longer matching the recorded `files[]` sha256) is a separate
/// warning. Never fails the command and never writes into the vault; the
/// per-host read cache lives under bob's cache directory and stores only
/// PDF-derived facts. Vault-dependent classes are re-classified every run.
fn append_pdf_links_row(
    config: &Config,
    rows: &[crate::native::ref_library::RefRow],
    warnings: &mut Vec<String>,
) {
    let outcome = audit_pdf_links(config, rows);
    println!("{}", pdf_links_row_line(&outcome));
    if let Some(warning) = pdf_links_warning(&outcome) {
        warnings.push(warning);
    }

    let drift = check_carried_drift(config, rows);
    if drift.is_empty() {
        if outcome.carried_checked == 0 {
            println!("carried files: ok (none recorded)");
        } else {
            println!("carried files: ok ({} checked)", outcome.carried_checked,);
        }
    } else {
        let examples: Vec<String> = drift.iter().take(3).cloned().collect();
        println!(
            "carried files: warn ({} drifted · e.g. {})",
            drift.len(),
            examples.join(", "),
        );
        warnings.push(format!(
            "{} carried files no longer match their recorded sha256: {}",
            drift.len(),
            drift
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
        ));
    }
}

/// Aggregated audit result, kept separate from printing so tests can assert
/// on it without capturing stdout.
struct PdfLinksOutcome {
    checked: usize,
    bad_pdfs: usize,
    total_violations: usize,
    scheme_less: usize,
    file_line: usize,
    goto_r: usize,
    launch: usize,
    missing: usize,
    unknown_scheme: usize,
    /// (vault-relative PDF display, violation count) for PDFs with violations.
    per_pdf: Vec<(String, usize)>,
    carried_checked: usize,
}

fn pdf_links_row_line(outcome: &PdfLinksOutcome) -> String {
    if outcome.checked == 0 {
        "pdf links: ok (no bob-rendered PDFs)".to_string()
    } else if outcome.bad_pdfs == 0 {
        format!("pdf links: ok ({} PDFs checked)", outcome.checked)
    } else {
        format!(
            "pdf links: warn ({} of {} PDFs carry {} links that cannot open ({}))",
            outcome.bad_pdfs,
            outcome.checked,
            outcome.total_violations,
            format_violation_breakdown(outcome),
        )
    }
}

fn pdf_links_warning(outcome: &PdfLinksOutcome) -> Option<String> {
    if outcome.bad_pdfs == 0 {
        return None;
    }
    let mut worst = outcome.per_pdf.clone();
    worst.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let listed: Vec<String> = worst
        .iter()
        .take(10)
        .map(|(path, count)| {
            format!(
                "{} ({})",
                path,
                plural_noun(*count, "dead link", "dead links"),
            )
        })
        .collect();
    Some(format!(
        "{} of {} bob-rendered PDFs carry {} links that cannot open: {}",
        outcome.bad_pdfs,
        outcome.checked,
        outcome.total_violations,
        listed.join(", "),
    ))
}

fn format_violation_breakdown(outcome: &PdfLinksOutcome) -> String {
    let mut parts = Vec::new();
    if outcome.scheme_less > 0 {
        parts.push(
            plural_noun(outcome.scheme_less, "relative", "relative")
                .to_string(),
        );
    }
    if outcome.file_line > 0 {
        parts.push(format!("{} file:line", outcome.file_line));
    }
    if outcome.goto_r > 0 {
        parts.push(format!("{} GoToR", outcome.goto_r));
    }
    if outcome.launch > 0 {
        parts.push(format!("{} launch", outcome.launch));
    }
    if outcome.missing > 0 {
        parts.push(format!("{} missing", outcome.missing));
    }
    if outcome.unknown_scheme > 0 {
        parts.push(format!("{} unknown scheme", outcome.unknown_scheme));
    }
    if parts.is_empty() {
        return "no classified links".to_string();
    }
    parts.join(" · ")
}

/// Scheme prefix before the first `:`, lowercased, when it has a valid
/// scheme shape.
fn uri_scheme(uri: &str) -> Option<String> {
    let (scheme, _) = uri.split_once(':')?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic())
        || !scheme.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')
        })
    {
        return None;
    }
    Some(scheme.to_ascii_lowercase())
}

/// An `unknown_scheme` violation whose scheme contains a dot is a bare
/// `file:line` autolink (e.g. `create.rs:7584`), not a real URI scheme.
fn is_file_line_uri(uri: &str) -> bool {
    uri_scheme(uri).is_some_and(|scheme| scheme.contains('.'))
}

fn audit_pdf_links(
    config: &Config,
    rows: &[crate::native::ref_library::RefRow],
) -> PdfLinksOutcome {
    let mut outcome = PdfLinksOutcome {
        checked: 0,
        bad_pdfs: 0,
        total_violations: 0,
        scheme_less: 0,
        file_line: 0,
        goto_r: 0,
        launch: 0,
        missing: 0,
        unknown_scheme: 0,
        per_pdf: Vec::new(),
        carried_checked: 0,
    };
    let ctx = super::link_gate::GateContext::for_vault(&config.bob_dir);
    let mut cache = load_pdf_links_cache();
    let mut cache_dirty = false;
    for row in rows.iter().filter(|row| row.source_markdown.is_some()) {
        let Some(pdf_rel) = row.source_pdf.as_deref() else {
            continue;
        };
        let pdf_abs = config.bob_dir.join(pdf_rel);
        let meta = std::fs::metadata(&pdf_abs).ok();
        let Some(meta) = meta.filter(|m| m.is_file()) else {
            continue;
        };
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|d| d.as_secs())
            })
            .unwrap_or(0);
        let display = pdf_rel.to_string();
        let facts =
            if let Some(cached) = cache_lookup(&cache, &display, size, mtime) {
                cached
            } else {
                match super::link_gate::extract_link_facts(&pdf_abs) {
                    Ok(facts) => {
                        cache_store(&mut cache, &display, size, mtime, &facts);
                        cache_dirty = true;
                        facts
                    }
                    Err(_) => continue,
                }
            };
        let stats = super::link_gate::stats_from_facts(&facts, &ctx);
        outcome.checked += 1;
        apply_gate_stats(&mut outcome, &display, &stats);
    }
    if cache_dirty {
        save_pdf_links_cache(&cache);
    }
    outcome.carried_checked = count_carried_records(config, rows);
    outcome
}

use super::link_gate::LinkClass;

/// Fold one inspected PDF's stats into the audit outcome.
fn apply_gate_stats(
    outcome: &mut PdfLinksOutcome,
    display: &str,
    stats: &super::link_gate::GateStats,
) {
    if stats.violations.is_empty() {
        return;
    }
    outcome.bad_pdfs += 1;
    outcome.total_violations += stats.violations.len();
    outcome
        .per_pdf
        .push((display.to_string(), stats.violations.len()));
    for finding in &stats.violations {
        match finding.class {
            LinkClass::SchemeLess => outcome.scheme_less += 1,
            LinkClass::GotoR => outcome.goto_r += 1,
            LinkClass::Launch => outcome.launch += 1,
            LinkClass::GotoMissing => outcome.missing += 1,
            LinkClass::UnknownScheme if is_file_line_uri(&finding.uri) => {
                outcome.file_line += 1;
            }
            LinkClass::UnknownScheme => outcome.unknown_scheme += 1,
            LinkClass::OkUri
            | LinkClass::ObsidianOpen
            | LinkClass::GotoOk
            | LinkClass::BobRef => {}
        }
    }
}

/// Per-host read cache for the audit row: 981 library PDFs take well over
/// the ~5 s cold budget with lopdf, so cache per-PDF PDF-derived facts
/// keyed by path, size, and mtime under bob's cache directory. Vault-
/// dependent classes are not stored. Never written into the vault;
/// failures are ignored so doctor never fails on cache I/O.
const PDF_LINKS_CACHE_VERSION: u32 = 2;

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct PdfLinksCacheFile {
    version: u32,
    entries: std::collections::BTreeMap<String, PdfLinksCacheEntry>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
struct PdfLinksCacheEntry {
    size: u64,
    mtime: u64,
    facts: Vec<CachedFact>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct CachedFact {
    uri: String,
    page: u32,
    action: String,
    dest_exists: bool,
}

fn pdf_links_cache_path() -> std::path::PathBuf {
    bob_env::bob_cli_cache_dir().join("ref-pdf-links.json")
}

fn load_pdf_links_cache() -> PdfLinksCacheFile {
    let path = pdf_links_cache_path();
    let raw = std::fs::read_to_string(&path).unwrap_or_default();
    if raw.is_empty() {
        return PdfLinksCacheFile::default();
    }
    let parsed: PdfLinksCacheFile =
        serde_json::from_str(&raw).unwrap_or_default();
    if parsed.version != PDF_LINKS_CACHE_VERSION {
        return PdfLinksCacheFile::default();
    }
    parsed
}

fn save_pdf_links_cache(cache: &PdfLinksCacheFile) {
    let mut cache = PdfLinksCacheFile {
        version: PDF_LINKS_CACHE_VERSION,
        entries: cache.entries.clone(),
    };
    cache.version = PDF_LINKS_CACHE_VERSION;
    let Ok(raw) = serde_json::to_string(&cache) else {
        return;
    };
    let path = pdf_links_cache_path();
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let _ = std::fs::write(&path, raw);
}

fn cache_store(
    cache: &mut PdfLinksCacheFile,
    display: &str,
    size: u64,
    mtime: u64,
    facts: &[super::link_gate::PdfLinkFact],
) {
    let facts = facts
        .iter()
        .map(|fact| CachedFact {
            uri: fact.uri.clone(),
            page: fact.page,
            action: fact.action.as_str().to_string(),
            dest_exists: fact.dest_exists,
        })
        .collect();
    cache.entries.insert(
        display.to_string(),
        PdfLinksCacheEntry { size, mtime, facts },
    );
}

fn cache_lookup(
    cache: &PdfLinksCacheFile,
    display: &str,
    size: u64,
    mtime: u64,
) -> Option<Vec<super::link_gate::PdfLinkFact>> {
    let entry = cache.entries.get(display)?;
    if entry.size != size || entry.mtime != mtime {
        return None;
    }
    let mut facts = Vec::with_capacity(entry.facts.len());
    for cached in &entry.facts {
        let action =
            super::link_gate::PdfLinkAction::from_label(&cached.action)?;
        facts.push(super::link_gate::PdfLinkFact {
            uri: cached.uri.clone(),
            page: cached.page,
            action,
            dest_exists: cached.dest_exists,
        });
    }
    Some(facts)
}

/// Count carried `files[]` records so the `carried files:` row can report
/// `none recorded` versus a checked count.
fn count_carried_records(
    config: &Config,
    rows: &[crate::native::ref_library::RefRow],
) -> usize {
    let mut count = 0usize;
    for row in rows.iter().filter(|row| row.source_markdown.is_some()) {
        let Some(pointer) = row.source_markdown.as_deref() else {
            continue;
        };
        let read = super::source_store::read_store(&config.bob_dir, pointer);
        let Some(catalog) = read.catalog else {
            continue;
        };
        let Some(files) = catalog.files else {
            continue;
        };
        count += files
            .iter()
            .filter(|file| {
                file.kind == super::local_links::FileKind::Carried
                    && file.path.is_some()
                    && file.sha256.is_some()
            })
            .count();
    }
    count
}

/// Vault-relative carried paths whose bytes no longer match the recorded
/// `files[]` sha256 (hand-edited copies), plus missing copies. This is how
/// drift in indexable carried Markdown surfaces
/// (decision `carried_md_indexing`).
fn check_carried_drift(
    config: &Config,
    rows: &[crate::native::ref_library::RefRow],
) -> Vec<String> {
    let mut drifted = Vec::new();
    for row in rows.iter().filter(|row| row.source_markdown.is_some()) {
        let Some(pointer) = row.source_markdown.as_deref() else {
            continue;
        };
        let read = super::source_store::read_store(&config.bob_dir, pointer);
        let Some(catalog) = read.catalog else {
            continue;
        };
        let Some(files) = catalog.files else {
            continue;
        };
        for file in &files {
            if file.kind != super::local_links::FileKind::Carried {
                continue;
            }
            let (Some(rel), Some(expected)) =
                (file.path.as_deref(), file.sha256.as_deref())
            else {
                continue;
            };
            let abs = config.bob_dir.join(rel);
            match std::fs::read(&abs) {
                Ok(bytes) => {
                    if super::source_store::sha256_hex(&bytes) != expected {
                        drifted.push(rel.to_string());
                    }
                }
                Err(_) => drifted.push(rel.to_string()),
            }
        }
    }
    drifted.sort();
    drifted.dedup();
    drifted
}

fn append_library_diagnostics_row(
    rows: &[crate::native::ref_library::RefRow],
    warnings: &mut Vec<String>,
) {
    let mut by_code: BTreeMap<&str, usize> = BTreeMap::new();
    let mut notes = 0usize;
    let mut examples: Vec<&str> = Vec::new();
    for row in rows {
        let mut row_codes = false;
        for diagnostic in &row.diagnostics {
            if diagnostic.code == "marker_mirror_excluded"
                || crate::native::ref_tasks::REF_TASK_DIAGNOSTIC_CODES
                    .contains(&diagnostic.code.as_str())
            {
                continue;
            }
            *by_code.entry(diagnostic.code.as_str()).or_default() += 1;
            row_codes = true;
        }
        if row_codes {
            notes += 1;
            if examples.len() < 3 {
                examples.push(row.path.as_str());
            }
        }
    }
    if notes == 0 {
        println!("library diagnostics: ok (no diagnostics)");
        return;
    }
    let mut summary = by_code
        .iter()
        .map(|(code, count)| format!("{count} {code}"))
        .collect::<Vec<_>>()
        .join(", ");
    summary.push_str(&format!(" · e.g. {}", examples.join(", ")));
    println!(
        "library diagnostics: warn ({}: {summary})",
        plural_notes(notes),
    );
    warnings.push(format!(
        "{} reference notes carry diagnostics",
        plural_notes(notes),
    ));
}

/// The `ref tasks` rollup: live/archived/open-v1 counts plus warn-level
/// ref-task codes in code order. `open_v1_tracker` is count-only and
/// expected until migration; it never warns.
fn append_ref_tasks_row(
    index: &crate::native::ref_library::RefIndex,
    warnings: &mut Vec<String>,
) {
    let rows = &index.rows;
    let live = rows
        .iter()
        .filter(|row| {
            row.task.as_ref().is_some_and(|task| {
                task.block_id.as_deref() != Some("ref")
                    && !task.archived
                    && task.queued.is_none()
            })
        })
        .count();
    let queued = rows
        .iter()
        .filter(|row| {
            row.task.as_ref().is_some_and(|task| task.queued.is_some())
        })
        .count();
    let archived = rows
        .iter()
        .filter(|row| {
            row.task.as_ref().is_some_and(|task| {
                task.block_id.as_deref() != Some("ref") && task.archived
            })
        })
        .count();
    let open_v1 = rows
        .iter()
        .filter(|row| {
            row.diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "open_v1_tracker")
        })
        .count();
    // Warn-level codes in REF_TASK_DIAGNOSTIC_CODES order, excluding the
    // count-only open_v1_tracker.
    let mut by_code: Vec<(&str, usize)> = Vec::new();
    let mut examples: Vec<String> = Vec::new();
    for code in crate::native::ref_tasks::REF_TASK_DIAGNOSTIC_CODES {
        if code == "open_v1_tracker" {
            continue;
        }
        if code == "orphan_ref_task" {
            let count = index.ref_tasks.orphans().len();
            if count > 0 {
                by_code.push((code, count));
                for orphan in index.ref_tasks.orphans().iter().take(3) {
                    if examples.len() < 3 {
                        examples.push(orphan.path.clone());
                    }
                }
            }
            continue;
        }
        let mut count = 0usize;
        for row in rows {
            if row
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == code)
            {
                count += 1;
                if examples.len() < 3 {
                    examples.push(row.path.clone());
                }
            }
        }
        if count > 0 {
            by_code.push((code, count));
        }
    }
    let mut base =
        format!("{live} live · {archived} archived · {open_v1} open v1");
    if queued > 0 {
        base.push_str(&format!(" · {queued} still queued"));
    }
    if by_code.is_empty() {
        println!("ref tasks: ok ({base})");
        return;
    }
    let summary = by_code
        .iter()
        .map(|(code, count)| format!("{count} {code}"))
        .collect::<Vec<_>>()
        .join(", ");
    println!(
        "ref tasks: warn ({base} · {summary} · e.g. {})",
        examples.join(", "),
    );
    if by_code.iter().any(|(code, _)| *code == "parent_mismatch")
        && let Some(detail) = rows.iter().find_map(|row| {
            row.diagnostics.iter().find_map(|diagnostic| {
                (diagnostic.code == "parent_mismatch")
                    .then_some(diagnostic.detail.as_str())
            })
        })
    {
        println!("hint: {detail}");
    }
    let total: usize = by_code.iter().map(|(_, count)| count).sum();
    warnings.push(format!("{total} reading-task problems"));
}

/// The `parents` rollup: parent-note and alias counts, or the structural
/// alias problems collected by `capture_targets`.
fn append_parents_row(bob_dir: &Path, warnings: &mut Vec<String>) {
    let report = crate::native::capture_targets::scan_capture_targets(bob_dir);
    let parent_targets = report.targets.iter().filter(|target| {
        !matches!(
            target.kind,
            crate::native::capture_targets::CaptureTargetKind::Record
                | crate::native::capture_targets::CaptureTargetKind::Notebook
        )
    });
    if report.alias_warnings.is_empty() {
        let notes = parent_targets.clone().count();
        let aliases: usize = parent_targets
            .map(|target| target.project_name_aliases.len())
            .sum();
        println!("parents: ok ({notes} parent notes · {aliases} aliases)",);
        return;
    }
    let problems: Vec<String> = report
        .alias_warnings
        .iter()
        .map(|note| note.display())
        .collect();
    let shown = problems
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    let mut line =
        format!("parents: warn ({} alias problems: {shown}", problems.len(),);
    if problems.len() > 3 {
        line.push_str("; …");
    }
    line.push(')');
    println!("{line}");
    warnings.push(format!("{} project_name_aliases problems", problems.len(),));
}

fn append_library_identity_row(
    rows: &[crate::native::ref_library::RefRow],
    warnings: &mut Vec<String>,
) {
    let mut by_key: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut by_path: BTreeMap<&str, &str> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.source_pdf.is_some()) {
        by_path.insert(row.path.as_str(), row.family.as_str());
        let mut seen = BTreeSet::new();
        for key in &row.identity.keys {
            if seen.insert(key.as_str()) {
                by_key
                    .entry(key.as_str())
                    .or_default()
                    .insert(row.path.as_str());
            }
        }
    }
    // Keys shared by several PDF-backed notes — unless every note sharing
    // the key is in one reading family, in which case the lineage explains
    // the sharing and the key stays quiet.
    let mut shared: Vec<&str> = by_key
        .iter()
        .filter_map(|(key, paths)| {
            if paths.len() <= 1 {
                return None;
            }
            let mut families = BTreeSet::new();
            for path in paths {
                families.insert(by_path.get(path).copied().unwrap_or(path));
            }
            (families.len() > 1).then_some(*key)
        })
        .collect();
    shared.sort();
    if !shared.is_empty() {
        let listed = shared.iter().take(3).collect::<Vec<_>>();
        let mut keys = listed
            .iter()
            .map(|key| key.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        if shared.len() > listed.len() {
            keys.push_str(", …");
        }
        println!(
            "identity: warn ({} shared by more than one PDF-backed note: {keys})",
            plural_noun(shared.len(), "identity key", "identity keys"),
        );
        warnings.push(format!(
            "{} shared by more than one PDF-backed note",
            plural_noun(shared.len(), "identity key", "identity keys"),
        ));
        return;
    }
    let superseded = rows
        .iter()
        .filter(|row| row.superseded_by.is_some())
        .count();
    if superseded == 0 {
        println!("identity: ok (no superseded notes)");
    } else if superseded == 1 {
        println!("identity: ok (1 legacy note superseded by a newer capture)");
    } else {
        println!(
            "identity: ok ({superseded} legacy notes superseded by newer captures)"
        );
    }
}

/// The `reference ids` rollup: frontmatter ids that differ from their note
/// stem (`id_stem_mismatch`) and ids recorded by more than one note
/// (`duplicate_ref_id`), both repaired through `bob ref rename` (phase
/// `ref-doctor-identity`). Like every library row it never fails the
/// command: problems are warnings.
fn append_reference_ids_row(
    rows: &[crate::native::ref_library::RefRow],
    warnings: &mut Vec<String>,
) {
    let mut mismatches: Vec<&str> = Vec::new();
    let mut duplicated: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for row in rows {
        let mut mismatch = false;
        let mut duplicate = false;
        for diagnostic in &row.diagnostics {
            match diagnostic.code.as_str() {
                "id_stem_mismatch" => mismatch = true,
                "duplicate_ref_id" => duplicate = true,
                _ => {}
            }
        }
        if mismatch {
            mismatches.push(row.path.as_str());
        }
        if duplicate && let Some(id) = row.id.as_deref() {
            duplicated
                .entry(id.to_ascii_lowercase())
                .or_default()
                .push(row.path.as_str());
        }
    }
    let with_ids = rows.iter().filter(|row| row.id.is_some()).count();
    if mismatches.is_empty() && duplicated.is_empty() {
        if with_ids == 0 {
            println!("reference ids: ok (no recorded ids)");
        } else {
            println!(
                "reference ids: ok ({} {}, all match stems)",
                with_ids,
                if with_ids == 1 {
                    "note with an id"
                } else {
                    "notes with ids"
                },
            );
        }
        return;
    }
    let mut parts: Vec<String> = Vec::new();
    if !duplicated.is_empty() {
        let notes: usize = duplicated.values().map(Vec::len).sum();
        if duplicated.len() == 1 {
            let (key, _) = duplicated.iter().next().expect("one duplicate id");
            let recorded = rows
                .iter()
                .find_map(|row| {
                    row.id
                        .as_deref()
                        .filter(|id| id.to_ascii_lowercase() == *key)
                })
                .unwrap_or(key);
            parts.push(format!(
                "1 duplicate id {recorded:?} across {}",
                plural_notes(notes),
            ));
        } else {
            parts.push(format!(
                "{} duplicate ids across {}",
                duplicated.len(),
                plural_notes(notes),
            ));
        }
    }
    if !mismatches.is_empty() {
        parts.push(if mismatches.len() == 1 {
            "1 id/stem mismatch".to_string()
        } else {
            format!("{} id/stem mismatches", mismatches.len())
        });
    }
    let mut examples: Vec<&str> = Vec::new();
    for path in &mismatches {
        if examples.len() >= 3 {
            break;
        }
        examples.push(path);
    }
    if examples.len() < 3 {
        for paths in duplicated.values() {
            for path in paths {
                if examples.len() >= 3 {
                    break;
                }
                if !examples.contains(path) {
                    examples.push(path);
                }
            }
        }
    }
    println!(
        "reference ids: warn ({} · e.g. {} — repair with bob ref rename <REF> <NAME>)",
        parts.join(" · "),
        examples.join(", "),
    );
    warnings.push(format!(
        "{}; repair with bob ref rename <REF> <NAME>",
        parts.join(" · "),
    ));
}

fn append_library_annotations_row(
    rows: &[crate::native::ref_library::RefRow],
    warnings: &mut Vec<String>,
) {
    let mirrors = rows
        .iter()
        .filter(|row| {
            row.diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "marker_mirror_excluded")
        })
        .count();
    if mirrors == 0 {
        println!("annotations: ok (no leaked marker mirrors)");
    } else if mirrors == 1 {
        println!(
            "annotations: warn (1 note still renders a leaked marker mirror; the next bob ref scan removes it)"
        );
        warnings.push(
            "1 reference note still renders a leaked marker mirror".to_string(),
        );
    } else {
        println!(
            "annotations: warn ({mirrors} notes still render a leaked marker mirror; the next bob ref scan removes them)"
        );
        warnings.push(format!(
            "{mirrors} reference notes still render a leaked marker mirror"
        ));
    }
}

fn append_ref_sources_row(
    config: &Config,
    rows: &[crate::native::ref_library::RefRow],
    warnings: &mut Vec<String>,
) {
    let health =
        super::source_store::inspect_source_stores(&config.bob_dir, rows);
    let links_hint = if health.without_links == 0 {
        String::new()
    } else {
        format!(
            " · {} without links — bob ref recatalog",
            format_count(health.without_links),
        )
    };
    let mut parts: Vec<String> = Vec::new();
    push_issue_part(&mut parts, health.dangling.len(), "dangling", "dangling");
    push_issue_part(
        &mut parts,
        health.digest_mismatch.len(),
        "digest mismatch",
        "digest mismatches",
    );
    push_issue_part(
        &mut parts,
        health.missing_catalog.len(),
        "missing catalog",
        "missing catalogs",
    );
    push_issue_part(
        &mut parts,
        health.missing_audible_snapshot.len(),
        "missing Audible snapshot",
        "missing Audible snapshots",
    );
    push_issue_part(
        &mut parts,
        health.missing_video_snapshot.len(),
        "missing video snapshot",
        "missing video snapshots",
    );
    push_issue_part(&mut parts, health.orphans.len(), "orphan", "orphans");
    if health.ignored_catalogs > 0 {
        parts.push(if health.ignored_catalogs == 1 {
            "ignored catalog".to_string()
        } else {
            format!("{} ignored catalogs", health.ignored_catalogs)
        });
    }
    if parts.is_empty() {
        println!(
            "ref sources: ok ({} saved · {} code blocks · {} links{links_hint})",
            format_count(health.saved),
            format_count(health.code_blocks),
            format_count(health.links),
        );
        return;
    }
    let mut examples: Vec<String> = Vec::new();
    for issue in health
        .dangling
        .iter()
        .chain(health.digest_mismatch.iter())
        .chain(health.missing_catalog.iter())
        .chain(health.missing_audible_snapshot.iter())
        .chain(health.missing_video_snapshot.iter())
        .chain(health.orphans.iter())
    {
        if examples.len() >= 3 {
            break;
        }
        let example = match issue {
            super::source_store::SourceStoreIssue::Dangling {
                note, ..
            }
            | super::source_store::SourceStoreIssue::DigestMismatch {
                note,
                ..
            }
            | super::source_store::SourceStoreIssue::MissingCatalog {
                note,
                ..
            }
            | super::source_store::SourceStoreIssue::MissingAudibleSnapshot {
                note,
                ..
            }
            | super::source_store::SourceStoreIssue::MissingVideoSnapshot {
                note,
                ..
            } => note.clone(),
            super::source_store::SourceStoreIssue::Orphan { store } => {
                store.clone()
            }
        };
        if !examples.contains(&example) {
            examples.push(example);
        }
    }
    let mut hint = String::new();
    if health.ignored_catalogs > 0 {
        hint.push_str(" — ");
        hint.push_str(
            "add \"!/.bob/ref-sources/**/*.json\" (docs/vault-git-sync.md#reference-sources)",
        );
    }
    if !health.dangling.is_empty()
        || !health.digest_mismatch.is_empty()
        || !health.orphans.is_empty()
    {
        hint.push_str(" — bob ref attach-source");
    }
    let example_text = if examples.is_empty() {
        String::new()
    } else {
        format!(" · e.g. {}", examples.join(", "))
    };
    println!(
        "ref sources: warn ({}{example_text}{hint}{links_hint})",
        parts.join(" · "),
    );
    warnings.push(format!("reference sources: {}{hint}", parts.join(" · "),));
}

fn push_issue_part(
    parts: &mut Vec<String>,
    count: usize,
    singular: &str,
    plural: &str,
) {
    if count == 0 {
        return;
    }
    if count == 1 {
        parts.push(format!("1 {singular}"));
    } else {
        parts.push(format!("{count} {plural}"));
    }
}

fn format_count(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn plural_notes(count: usize) -> String {
    plural_noun(count, "note", "notes")
}

fn plural_noun(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

pub(super) fn print_path_check(name: &str, path: &Path, ok: bool) {
    println!(
        "{name}: {} ({})",
        if ok { "ok" } else { "fail" },
        path.display()
    );
}

pub(super) fn validate_library_layout(config: &Config) -> Result<()> {
    if config.xlib_dir == config.lib_dir {
        return Err(CommandError::new(format!(
            "xlib_dir and lib_dir must be distinct: {}",
            config.lib_dir.display()
        )));
    }
    if config.xlib_dir.starts_with(&config.lib_dir) {
        return Err(CommandError::new(format!(
            "xlib_dir must not be inside lib_dir: {} is under {}",
            config.xlib_dir.display(),
            config.lib_dir.display()
        )));
    }
    if config.lib_dir.starts_with(&config.xlib_dir) {
        return Err(CommandError::new(format!(
            "lib_dir must not be inside xlib_dir: {} is under {}",
            config.lib_dir.display(),
            config.xlib_dir.display()
        )));
    }
    Ok(())
}

pub(super) fn plan_xlib_intake(config: &Config) -> Result<Vec<IntakeMove>> {
    if !config.xlib_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut pdfs = Vec::new();
    collect_pdf_paths_from_dir(&config.xlib_dir, &mut pdfs)?;
    pdfs.sort();

    let mut moves = Vec::new();
    let mut conflicts = Vec::new();
    let mut pdf_stems = BTreeSet::new();
    for source in pdfs {
        let intake_move = plan_single_xlib_pdf_intake(config, &source)?;
        let unit = super::intake::IntakeUnit::Pdf {
            source: intake_move.source.clone(),
            destination: intake_move.destination.clone(),
        };
        let occupants = super::intake::recheck_reread_occupancy(
            config,
            &intake_move.destination,
            &super::intake::reread_own_files(&unit),
        )?;
        conflicts.extend(
            occupants
                .into_iter()
                .map(|occupant| (intake_move.source.clone(), occupant)),
        );
        let mut stem = intake_move
            .source
            .strip_prefix(&config.xlib_dir)
            .expect("single-source planner returns an xlib path")
            .to_path_buf();
        stem.set_extension("");
        pdf_stems.insert(stem);

        if intake_move.destination.exists() {
            conflicts.push((
                intake_move.source.clone(),
                intake_move.destination.clone(),
            ));
        }
        for (companion_source, companion_destination) in &intake_move.companions
        {
            if companion_destination.exists() {
                conflicts.push((
                    companion_source.clone(),
                    companion_destination.clone(),
                ));
            }
        }

        moves.push(intake_move);
    }

    let mut audio_files = Vec::new();
    collect_audio_paths_from_dir(&config.xlib_dir, &mut audio_files)?;
    audio_files.sort();
    for source in audio_files {
        let relative =
            source.strip_prefix(&config.xlib_dir).map_err(|error| {
                CommandError::new(format!(
                    "derive xlib-relative path for {}: {error}",
                    source.display()
                ))
            })?;
        let mut stem = relative.to_path_buf();
        stem.set_extension("");
        if pdf_stems.contains(&stem) {
            continue;
        }
        if library_pdf_for_xlib_audio(config, &source).is_none() {
            continue;
        }
        let destination = config.lib_dir.join(relative);
        if destination.exists() {
            conflicts.push((source.clone(), destination.clone()));
        }
        moves.push(IntakeMove {
            source,
            destination,
            companions: Vec::new(),
        });
    }

    if !conflicts.is_empty() {
        let mut message =
            String::from("xlib intake collision(s) detected before writes:");
        let mut destinations = Vec::new();
        for (source, destination) in conflicts {
            message.push('\n');
            message.push_str("  ");
            message.push_str(&source.display().to_string());
            message.push_str(" -> ");
            message.push_str(&destination.display().to_string());
            destinations.push(destination);
        }
        message.push_str(
            "\nremove or rename the existing library destination(s) before rerunning scan",
        );
        return Err(CommandError::new(message)
            .with_code("intake_collision")
            .with_paths(destinations));
    }

    Ok(moves)
}

/// Plan one xlib PDF and only its same-stem companions. Shared with the
/// create-time intake session so an unrelated queued item cannot block a
/// successful `bob ref create`.
pub(super) fn plan_single_xlib_pdf_intake(
    config: &Config,
    source: &Path,
) -> Result<IntakeMove> {
    let relative = source.strip_prefix(&config.xlib_dir).map_err(|error| {
        CommandError::new(format!(
            "derive xlib-relative path for {}: {error}",
            source.display()
        ))
    })?;
    let destination = config.lib_dir.join(relative);
    let companions = intake_companion_moves(source, &destination)?;
    Ok(IntakeMove {
        source: source.to_path_buf(),
        destination,
        companions,
    })
}

pub(super) fn intake_companion_moves(
    source: &Path,
    destination: &Path,
) -> Result<Vec<(PathBuf, PathBuf)>> {
    let mut companions = Vec::new();

    let markdown = source.with_extension("md");
    if markdown.is_file() {
        companions.push((markdown, destination.with_extension("md")));
    }

    let textbundle = source.with_extension("textbundle");
    if textbundle.exists() {
        if !textbundle.is_dir() {
            return Err(CommandError::new(format!(
                "unsupported sidecar {}: expected a .textbundle directory",
                textbundle.display()
            )));
        }
        let has_text_file = TEXTBUNDLE_TEXT_FILES
            .iter()
            .any(|file_name| textbundle.join(file_name).is_file());
        if !has_text_file {
            return Err(CommandError::new(format!(
                "unsupported textbundle sidecar {}: expected text.md or text.markdown",
                textbundle.display()
            )));
        }
        companions.push((textbundle, destination.with_extension("textbundle")));
    }

    for extension in AUDIO_COMPANION_EXTENSIONS {
        let audio = source.with_extension(extension);
        if audio.is_file() {
            companions.push((audio, destination.with_extension(extension)));
        }
    }

    Ok(companions)
}

pub(super) fn collect_orphan_audio(config: &Config) -> Result<Vec<PathBuf>> {
    let mut audio_files = Vec::new();
    collect_audio_paths_from_dir(&config.xlib_dir, &mut audio_files)?;
    audio_files.sort();
    Ok(audio_files
        .into_iter()
        .filter(|path| {
            !same_stem_pdf_exists(path)
                && library_pdf_for_xlib_audio(config, path).is_none()
        })
        .collect())
}

/// Move every planned intake pair with non-clobber renames, reporting how
/// many top-level renames completed before the first error alongside that
/// error. A main rename counts immediately, before companions are
/// attempted, so an already moved PDF is still reported when a companion
/// fails. Non-clobbering keeps a stale destination list from overwriting
/// another writer's new bundle.
pub(super) fn execute_xlib_intake_counting(
    moves: &[IntakeMove],
) -> (usize, Result<()>) {
    let mut moved = 0usize;
    for intake_move in moves {
        if let Err(error) = execute_intake_move_no_replace(
            &intake_move.source,
            &intake_move.destination,
        ) {
            return (moved, Err(error));
        }
        moved += 1;
        for (source, destination) in &intake_move.companions {
            if let Err(error) =
                execute_intake_move_no_replace(source, destination)
            {
                return (moved, Err(error));
            }
        }
    }
    (moved, Ok(()))
}

pub(super) fn execute_intake_move_no_replace(
    source: &Path,
    destination: &Path,
) -> Result<()> {
    if let Some(parent) = destination.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| {
            CommandError::new(format!(
                "create parent directory {}: {error}",
                parent.display()
            ))
        })?;
    }
    rename_no_replace(source, destination).map_err(|error| {
        CommandError::new(format!(
            "move {} to {}: {error}",
            source.display(),
            destination.display()
        ))
    })
}

pub(super) fn collect_pdf_paths(
    config: &Config,
    include_xlib: bool,
) -> Result<Vec<PathBuf>> {
    if config.lib_dir.is_dir() {
        let mut paths = Vec::new();
        collect_pdf_paths_from_dir(&config.lib_dir, &mut paths)?;
        if include_xlib && config.xlib_dir.is_dir() {
            collect_pdf_paths_from_dir(&config.xlib_dir, &mut paths)?;
        }
        paths.sort();
        return Ok(paths);
    }

    if !include_xlib || !config.xlib_dir.is_dir() {
        return Err(CommandError::new(format!(
            "library directory does not exist or is not a directory: {}",
            config.lib_dir.display()
        )));
    }

    let mut paths = Vec::new();
    collect_pdf_paths_from_dir(&config.xlib_dir, &mut paths)?;
    paths.sort();
    Ok(paths)
}

pub(super) fn collect_pdf_paths_from_dir(
    directory: &Path,
    paths: &mut Vec<PathBuf>,
) -> Result<()> {
    let entries = fs::read_dir(directory).map_err(|error| {
        CommandError::new(format!("scan {}: {error}", directory.display()))
    })?;

    for entry in entries {
        let entry = entry.map_err(|error| {
            CommandError::new(format!("scan {}: {error}", directory.display()))
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| {
            CommandError::new(format!("stat {}: {error}", path.display()))
        })?;
        if file_type.is_dir() {
            if !should_skip_scan_dir(&path) {
                collect_pdf_paths_from_dir(&path, paths)?;
            }
        } else if file_type.is_file() && is_pdf_path(&path) {
            paths.push(path);
        }
    }

    Ok(())
}

pub(super) fn should_skip_scan_dir(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == OsStr::new(".git"))
}

pub(super) fn is_pdf_path(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
}

#[cfg(test)]
mod tests {
    use super::{
        audit_pdf_links, check_carried_drift, is_file_line_uri,
        pdf_links_row_line, pdf_links_warning, pdf_write_coordination_doctor,
    };

    #[test]
    fn pdf_write_coordination_doctor_keeps_both_cfg_branches() {
        let on = pdf_write_coordination_doctor(true);
        let off = pdf_write_coordination_doctor(false);
        if cfg!(target_os = "macos") {
            assert_eq!(on.line, "on");
            assert_eq!(on.warning, None);
            assert_eq!(off.line, "off");
            assert_eq!(
                off.warning,
                Some(
                    "highlights.coordinate_pdf_writes is off: marker writes replace PDFs open in Highlights without asking it to save first",
                )
            );
        } else {
            assert_eq!(on.line, "n/a (no OS file coordination)");
            assert_eq!(on.warning, None);
            assert_eq!(off.line, "n/a (no OS file coordination)");
            assert_eq!(off.warning, None);
        }
    }

    use crate::native::env::TestEnvGuard;
    use crate::native::ref_library::{RefIdentity, RefRow};
    use lopdf::{dictionary, Document, Object, Stream};

    fn audit_test_config(
        bob_dir: &std::path::Path,
    ) -> crate::native::highlights_ref::Config {
        crate::native::highlights_ref::Config::for_vault(bob_dir)
    }

    fn audit_row(path: &str, pdf: Option<&str>, store: Option<&str>) -> RefRow {
        RefRow {
            path: path.to_string(),
            link: format!("[[{path}]]"),
            title: "T".to_string(),
            marker_id: None,
            origin: "external".to_string(),
            ref_type: Some("papers".to_string()),
            era: "modern".to_string(),
            status: None,
            status_sync: "ok".to_string(),
            frontmatter_status: None,
            legacy_status: None,
            blocked: false,
            blocked_by: Vec::new(),
            reading_state: "queued".to_string(),
            reading_state_source: "ref_task:[?]".to_string(),
            parent: None,
            parent_chain: Vec::new(),
            task: None,
            book: None,
            urls: Vec::new(),
            earlier: Vec::new(),
            reading: None,
            identity: RefIdentity {
                keys: Vec::new(),
                arxiv: None,
                doi: None,
            },
            agent: None,
            agent_url: None,
            author: None,
            published: None,
            video_format: None,
            captured: None,
            added: None,
            added_source: None,
            added_at: None,
            finished: None,
            finished_source: None,
            source_pdf: pdf.map(str::to_string),
            audio: None,
            annotation_count: 0,
            comment_count: 0,
            snapshot: None,
            research_ref: None,
            source_markdown: store.map(str::to_string),
            superseded_by: None,
            diagnostics: Vec::new(),
            family: path.to_string(),
            family_rank: 2,
            has_later: false,
            id: None,
            source_block: None,
            source_path: None,
            source_id: None,
            source_blocks: Vec::new(),
            v2: false,
            task_line: None,
        }
    }

    /// Minimal one-page PDF with one link annotation per URI entry.
    fn write_link_pdf(path: &std::path::Path, uris: &[&str]) {
        let mut document = Document::with_version("1.5");
        let pages_id = document.new_object_id();
        let content =
            document.add_object(Stream::new(dictionary! {}, Vec::new()));
        let page_id = document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(612),
                Object::Integer(792),
            ],
            "Contents" => content,
        });
        document.set_object(
            pages_id,
            dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            },
        );
        let catalog_id = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        document.trailer.set("Root", catalog_id);
        let mut annots = Vec::new();
        for (i, uri) in uris.iter().enumerate() {
            let top = 700 - (i as i64 * 20);
            let action = if let Some(dest) = uri.strip_prefix("gotor:") {
                dictionary! {
                    "S" => "GoToR",
                    "F" => Object::string_literal(dest),
                }
            } else if let Some(dest) = uri.strip_prefix("launch:") {
                dictionary! {
                    "S" => "Launch",
                    "F" => Object::string_literal(dest),
                }
            } else {
                dictionary! {
                    "S" => "URI",
                    "URI" => Object::string_literal(*uri),
                }
            };
            annots.push(Object::Reference(document.add_object(dictionary! {
                "Type" => "Annot",
                "Subtype" => "Link",
                "Rect" => Object::Array(vec![
                    Object::Integer(100),
                    Object::Integer(top),
                    Object::Integer(200),
                    Object::Integer(top + 12),
                ]),
                "A" => action,
            })));
        }
        if let Ok(Object::Dictionary(dict)) = document.get_object_mut(page_id) {
            dict.set("Annots", Object::Array(annots));
        }
        std::fs::create_dir_all(path.parent().expect("parent"))
            .expect("mkdir pdf");
        document.save(path).expect("save fixture pdf");
    }

    fn isolated_cache(tag: &str) -> (tempfile::TempDir, TestEnvGuard) {
        let cache = tempfile::Builder::new()
            .prefix(&format!("bob-pdf-links-cache-{tag}-"))
            .tempdir()
            .expect("cache tempdir");
        let guard = TestEnvGuard::set(&[(
            "XDG_CACHE_HOME",
            Some(cache.path().as_os_str()),
        )]);
        (cache, guard)
    }

    #[test]
    fn file_line_detection_splits_bare_autolinks_from_schemes() {
        assert!(is_file_line_uri("create.rs:7584"));
        // A slash never forms a scheme, so this reads as a relative path.
        assert!(!is_file_line_uri("src/x.rs:12"));
        assert!(!is_file_line_uri("https://example.com/x"));
        assert!(!is_file_line_uri("mailto:a@b.c"));
        assert!(!is_file_line_uri("notes/hello.md"));
    }

    #[test]
    fn clean_pdf_reports_no_violations() {
        let vault = tempfile::tempdir().expect("vault");
        let (_cache, _guard) = isolated_cache("clean");
        let config = audit_test_config(vault.path());
        let pdf_rel = "lib/papers/clean.pdf";
        write_link_pdf(
            &vault.path().join(pdf_rel),
            &["https://example.com/ok"],
        );
        let rows = vec![audit_row(
            "ref/papers/clean.md",
            Some(pdf_rel),
            Some(".bob/ref-sources/papers/clean--0123456789ab/source.md"),
        )];
        let outcome = audit_pdf_links(&config, &rows);
        assert_eq!(outcome.checked, 1);
        assert_eq!(outcome.bad_pdfs, 0);
        assert_eq!(outcome.total_violations, 0);
        assert!(check_carried_drift(&config, &rows).is_empty());
    }

    #[test]
    fn dead_classes_are_classified_separately() {
        let vault = tempfile::tempdir().expect("vault");
        let (_cache, _guard) = isolated_cache("dead");
        let config = audit_test_config(vault.path());
        let pdf_rel = "lib/papers/dead.pdf";
        write_link_pdf(
            &vault.path().join(pdf_rel),
            &[
                "reports/sibling.md",
                "create.rs:7584",
                "gotor:other.pdf",
                "launch:run.sh",
                "#gone-dest",
                "ftp://files.example/a",
            ],
        );
        let rows = vec![audit_row(
            "ref/papers/dead.md",
            Some(pdf_rel),
            Some(".bob/ref-sources/papers/dead--0123456789ab/source.md"),
        )];
        let outcome = audit_pdf_links(&config, &rows);
        assert_eq!(outcome.checked, 1);
        assert_eq!(outcome.bad_pdfs, 1);
        assert_eq!(outcome.total_violations, 6);
        assert_eq!(outcome.scheme_less, 1);
        assert_eq!(outcome.file_line, 1);
        assert_eq!(outcome.goto_r, 1);
        assert_eq!(outcome.launch, 1);
        assert_eq!(outcome.missing, 1);
        assert_eq!(outcome.unknown_scheme, 1);
        assert_eq!(outcome.per_pdf.len(), 1);
        let line = pdf_links_row_line(&outcome);
        assert!(
            line.contains("1 missing") && line.contains("1 unknown scheme"),
            "{line}"
        );
    }

    #[test]
    fn missing_pdf_is_skipped_not_bad() {
        let vault = tempfile::tempdir().expect("vault");
        let (_cache, _guard) = isolated_cache("missing");
        let config = audit_test_config(vault.path());
        let rows = vec![audit_row(
            "ref/papers/gone.md",
            Some("lib/papers/gone.pdf"),
            Some(".bob/ref-sources/papers/gone--0123456789ab/source.md"),
        )];
        let outcome = audit_pdf_links(&config, &rows);
        assert_eq!(outcome.checked, 0);
        assert_eq!(outcome.bad_pdfs, 0);
    }

    #[test]
    fn carried_mismatch_and_missing_report_drift() {
        let vault = tempfile::tempdir().expect("vault");
        let (_cache, _guard) = isolated_cache("drift");
        let bob_dir = vault.path();
        let config = audit_test_config(bob_dir);
        let source_bytes = b"# Report\n";
        let digest = crate::native::highlights_ref::source_store::sha256_hex(
            source_bytes,
        );
        let hash12 = digest[..12].to_string();
        let store_dir = format!(".bob/ref-sources/papers/note--{hash12}");
        let pointer = format!("{store_dir}/source.md");
        std::fs::create_dir_all(bob_dir.join(&store_dir)).expect("store dir");
        std::fs::write(bob_dir.join(&pointer), source_bytes).expect("source");
        let carried_rel = "_generated/ref-files/papers/note--abc/fig.png";
        std::fs::create_dir_all(
            bob_dir.join(carried_rel).parent().expect("carried parent"),
        )
        .expect("carried dir");
        std::fs::write(bob_dir.join(carried_rel), b"edited-bytes")
            .expect("carried");
        let catalog = serde_json::json!({
            "version": 1,
            "captured_at": "2026-12-17T00:00:00Z",
            "route": "markdown",
            "source": {
                "sha256": digest,
                "bytes": source_bytes.len(),
                "origin": "/tmp/report.md",
            },
            "pdf": {"path": "lib/papers/note.pdf", "sha256": "00"},
            "renderer": {"bob": "test", "pandoc": "test"},
            "files": [
                {
                    "target": "fig.png",
                    "kind": "carried",
                    "path": carried_rel,
                    "sha256": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
                    "bytes": 12,
                },
                {
                    "target": "gone.png",
                    "kind": "carried",
                    "path": "_generated/ref-files/papers/note--abc/gone.png",
                    "sha256": "00",
                    "bytes": 2,
                },
            ],
        });
        std::fs::write(
            bob_dir.join(&store_dir).join("code.json"),
            serde_json::to_string_pretty(&catalog).expect("catalog json"),
        )
        .expect("code.json");
        let pdf_rel = "lib/papers/note.pdf";
        write_link_pdf(&bob_dir.join(pdf_rel), &["https://example.com/ok"]);
        let rows = vec![audit_row(
            "ref/papers/note.md",
            Some(pdf_rel),
            Some(&pointer),
        )];
        let drift = check_carried_drift(&config, &rows);
        assert_eq!(drift.len(), 2);
        assert!(drift.contains(&carried_rel.to_string()));
    }

    fn open_uri(vault: &std::path::Path, file: &str) -> String {
        let name = vault.file_name().and_then(|n| n.to_str()).unwrap();
        format!(
            "obsidian://open?vault={name}&file={}",
            crate::native::highlights_ref::note_snapshot::percent_encode(file)
        )
    }

    #[test]
    fn vault_target_deleted_after_cache_hit_is_reported() {
        let vault = tempfile::tempdir().expect("vault");
        let (_cache, _guard) = isolated_cache("live-class");
        let bob_dir = vault.path();
        let config = audit_test_config(bob_dir);
        let note_rel = "notes/hello.md";
        std::fs::create_dir_all(bob_dir.join("notes")).expect("notes dir");
        std::fs::write(bob_dir.join(note_rel), "# Hello\n").expect("note");
        let pdf_rel = "lib/papers/live.pdf";
        let uri = open_uri(bob_dir, note_rel);
        write_link_pdf(&bob_dir.join(pdf_rel), &[uri.as_str()]);
        let rows = vec![audit_row(
            "ref/papers/live.md",
            Some(pdf_rel),
            Some(".bob/ref-sources/papers/live--0123456789ab/source.md"),
        )];
        let first = audit_pdf_links(&config, &rows);
        assert_eq!(first.checked, 1);
        assert_eq!(first.bad_pdfs, 0, "existing vault target stays openable");
        std::fs::remove_file(bob_dir.join(note_rel)).expect("delete target");
        let second = audit_pdf_links(&config, &rows);
        assert_eq!(second.checked, 1);
        assert_eq!(second.bad_pdfs, 1);
        assert_eq!(second.missing, 1);
        assert_eq!(second.total_violations, 1);
    }

    #[test]
    fn warning_lists_the_ten_worst_pdfs() {
        let vault = tempfile::tempdir().expect("vault");
        let (_cache, _guard) = isolated_cache("top10");
        let config = audit_test_config(vault.path());
        let mut rows = Vec::new();
        for i in 0..11 {
            let pdf_rel = format!("lib/papers/w{i:02}.pdf");
            write_link_pdf(
                &vault.path().join(&pdf_rel),
                &["ftp://files.example/a"],
            );
            rows.push(audit_row(
                &format!("ref/papers/w{i:02}.md"),
                Some(&pdf_rel),
                Some(&format!(
                    ".bob/ref-sources/papers/w{i:02}--0123456789ab/source.md"
                )),
            ));
        }
        let outcome = audit_pdf_links(&config, &rows);
        assert_eq!(outcome.checked, 11);
        assert_eq!(outcome.bad_pdfs, 11);
        assert_eq!(outcome.unknown_scheme, 11);
        let line = pdf_links_row_line(&outcome);
        assert_eq!(
            line,
            "pdf links: warn (11 of 11 PDFs carry 11 links that cannot open (11 unknown scheme))"
        );
        let warning = pdf_links_warning(&outcome).expect("warning");
        assert!(
            warning.starts_with(
                "11 of 11 bob-rendered PDFs carry 11 links that cannot open: "
            ),
            "{warning}"
        );
        for i in 0..10 {
            assert!(
                warning
                    .contains(&format!("lib/papers/w{i:02}.pdf (1 dead link)")),
                "expected w{i:02} in top 10: {warning}"
            );
        }
        assert!(
            !warning.contains("lib/papers/w10.pdf"),
            "11th PDF stays off the top-10 list: {warning}"
        );
    }
}
