//! Note snapshot print profile: pandoc-to-TeX then xelatex.
//!
//! Callable renderer for the later create-wiring phase. It turns already
//! serialized projected Markdown into a polished PDF, preserves links and
//! selectable text, and reports TeX failures and missing glyphs.
//!
//! Seam: `render_note_pdf(projected_md, scratch, filters, meta)` writes
//! `projected.md`, profile assets, `fonts/`, and `glyphs.lua` into the
//! caller-owned scratch directory, runs pandoc then xelatex with cwd=scratch,
//! and returns the scratch PDF path, typed warnings, and the return-link
//! report. It never stamps, installs, or creates the scratch directory; the
//! caller's `ScratchDir` keeps cleanup/debug ownership. The meeting dossier
//! profile reuses the same engine through [`render_profile_pdf`].
use std::{
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use super::super::{CommandError, Result};
use super::fonts::GlyphCoverage;

/// Embedded TeX header (distinct name `note-profile.tex` in scratch; the
/// pandoc-generated intermediate is `note.tex`).
pub(crate) const NOTE_HEADER: &str = include_str!("note.tex");
/// Embedded Lua contract filter (written as `note.lua` in scratch).
pub(crate) const NOTE_FILTER: &str = include_str!("note.lua");

/// Snapshot-route pandoc reader. Shared with the diagrams collect pass
/// so those two invocations cannot drift. `autolink_bare_uris` makes bare
/// URLs clickable links so `L` lists them too.
pub(crate) const SNAPSHOT_PANDOC_READER: &str =
    "commonmark_x-tex_math_dollars-emoji+autolink_bare_uris+alerts";
/// Text box for budgeted scale warnings. Matches
/// `-V geometry:top=0.9in,bottom=1in,left=1.1in,right=1.1in,letterpaper`
/// in [`render_note_pdf`]: `612 - 2×1.1×72` by `792 - (0.9+1)×72`.
const SNAPSHOT_LETTER_WIDTH_PT: f64 = 612.0;
const SNAPSHOT_LETTER_HEIGHT_PT: f64 = 792.0;
const SNAPSHOT_PT_PER_IN: f64 = 72.0;
const SNAPSHOT_SIDE_IN: f64 = 1.1;
const SNAPSHOT_TOP_IN: f64 = 0.9;
const SNAPSHOT_BOTTOM_IN: f64 = 1.0;
pub(crate) const SNAPSHOT_DIAGRAM_TEXT_WIDTH_PT: f64 =
    SNAPSHOT_LETTER_WIDTH_PT - 2.0 * SNAPSHOT_SIDE_IN * SNAPSHOT_PT_PER_IN;
pub(crate) const SNAPSHOT_DIAGRAM_TEXT_HEIGHT_PT: f64 =
    SNAPSHOT_LETTER_HEIGHT_PT
        - (SNAPSHOT_TOP_IN + SNAPSHOT_BOTTOM_IN) * SNAPSHOT_PT_PER_IN;
const ENV_XELATEX_COMMAND: &str = "BOB_XELATEX_COMMAND";
const GENERATED_TEX: &str = "note.tex";
const GENERATED_PDF: &str = "note.pdf";
const HEADER_NAME: &str = "note-profile.tex";
const FILTER_NAME: &str = "note.lua";
const PROJECTED_NAME: &str = "projected.md";
const GLYPHS_NAME: &str = "glyphs.lua";

/// Identity and vault context for PDF Info and the listen filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteMeta {
    /// Identity title (`Display · YYYY-MM-DD`) for PDF Info Title.
    pub(crate) identity_title: String,
    /// Vault-relative source path (e.g. `harbor_cranes.md`) for Subject.
    pub(crate) source_path: String,
    /// Note kind (`area`, `project`, or `note`) for Keywords.
    pub(crate) kind: String,
    /// Optional listen URI for the existing code-break/listen filter.
    pub(crate) listen_uri: Option<String>,
}

/// Typed render warnings (deduplicated).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoteWarning {
    /// A `Missing character` line from the xelatex log.
    MissingGlyph(String),
    /// An `Overfull` box wider than 20pt.
    Overfull(String),
    /// A page box taller than TeX's output area, with its page when known.
    ClippedPage { page: Option<u32>, detail: String },
}

impl NoteWarning {
    /// Human-readable warning line.
    pub(crate) fn message(&self) -> String {
        match self {
            NoteWarning::MissingGlyph(detail) => {
                format!("missing glyph: {detail}")
            }
            NoteWarning::Overfull(detail) => {
                format!("overfull: {detail}")
            }
            NoteWarning::ClippedPage { page, detail } => match page {
                Some(page) => format!("clipped page {page}: {detail}"),
                None => format!("clipped page: {detail}"),
            },
        }
    }
}

/// What the two-step render produced.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RenderOutcome {
    /// Scratch PDF path (`<scratch>/note.pdf`).
    pub(crate) pdf: PathBuf,
    /// Deduplicated `Missing character` and `>20pt Overfull` warnings.
    pub(crate) warnings: Vec<NoteWarning>,
    /// Return-link report for create-wiring to stamp its marker correctly.
    pub(crate) report: super::super::return_links::ReportOutcome,
    /// Render-time code catalog, with page ranges resolved from the PDF.
    pub(crate) code_catalog: super::super::code_catalog::CatalogOutcome,
    /// Table-layout report, printed beside the return-link outcome.
    pub(crate) table_layout: super::super::table_layout::ReportOutcome,
}

/// Shared print-profile inputs for the pandoc-then-xelatex engine.
///
/// Snapshot and meeting profiles pass their own header, contract filter,
/// reader, and PDF Info strings; fonts, glyph coverage, xelatex, and
/// warning parsing stay here so the two profiles cannot drift.
pub(crate) struct PdfProfile<'a> {
    pub header: &'a str,
    pub header_name: &'a str,
    pub filter: &'a str,
    pub filter_name: &'a str,
    pub reader: &'a str,
    pub title: &'a str,
    pub subject: &'a str,
    pub keywords: &'a str,
    pub creator: &'a str,
    pub extra_metadata: &'a [(&'a str, String)],
}

/// Render projected Markdown to PDF via pandoc then xelatex.
///
/// `scratch` is the caller-owned work directory (already created). This
/// writes `projected.md`, the profile header and Lua filter, `fonts/`, and
/// `glyphs.lua`, runs pandoc in scratch to `note.tex`, then xelatex (twice,
/// plus a bounded third pass when the second log requests `Rerun`) to
/// `note.pdf`. It returns the PDF path, typed warnings, and the return-link
/// report without stamping or installing.
pub(crate) fn render_profile_pdf(
    projected_md: &str,
    scratch: &Path,
    filters: &super::super::create::RenderFilters,
    profile: &PdfProfile<'_>,
    vault_root: Option<&Path>,
) -> Result<RenderOutcome> {
    let projected_path = scratch.join(PROJECTED_NAME);
    fs::write(&projected_path, projected_md).map_err(|error| {
        CommandError::new(format!(
            "write {}: {error}",
            projected_path.display()
        ))
    })?;
    let header_path = scratch.join(profile.header_name);
    fs::write(&header_path, profile.header).map_err(|error| {
        CommandError::new(format!("write {}: {error}", header_path.display()))
    })?;
    let note_filter_path = scratch.join(profile.filter_name);
    fs::write(&note_filter_path, profile.filter).map_err(|error| {
        CommandError::new(format!(
            "write {}: {error}",
            note_filter_path.display()
        ))
    })?;
    GlyphCoverage::write_fonts(&scratch.join("fonts")).map_err(|error| {
        CommandError::new(format!("write scratch fonts/: {error}"))
    })?;
    let coverage = GlyphCoverage::new().map_err(|error| {
        CommandError::new(format!("read bundled fonts: {error}"))
    })?;
    coverage
        .write_glyph_table(&scratch.join(GLYPHS_NAME))
        .map_err(|error| {
            CommandError::new(format!("write scratch {GLYPHS_NAME}: {error}"))
        })?;

    let pandoc = super::super::create::pandoc_command().ok_or_else(|| {
        CommandError::new(
            "pandoc command not found; install pandoc or set BOB_PANDOC_COMMAND",
        )
    })?;
    let xelatex = xelatex_command().ok_or_else(|| {
        let off_path = super::super::render_tex::xelatex_off_path();
        CommandError::new(format!(
            "xelatex command not found; {}",
            super::super::render_tex::xelatex_missing_hint(off_path.as_deref())
        ))
    })?;
    // Resolve relative executable/filter/report paths before switching cwd
    // so cwd=scratch still finds them. Bare names stay for PATH lookup.
    // Every argument stays a single Command arg (no shell), so spaces are
    // preserved.
    let pandoc_path = resolve_for_cwd(&pandoc);
    let xelatex_path = resolve_for_cwd(&xelatex);
    let table_layout = resolve_path_for_cwd(&filters.table_layout);
    let table_layout_report =
        resolve_path_for_cwd(&filters.table_layout_report);
    let code_catalog = resolve_path_for_cwd(&filters.code_catalog);
    let code_break = resolve_path_for_cwd(&filters.code_break);
    let return_links = resolve_path_for_cwd(&filters.return_links);
    let callouts = resolve_path_for_cwd(&filters.callouts);
    let code_catalog_report_filter =
        resolve_path_for_cwd(&filters.code_catalog_report_filter);
    let report = resolve_path_for_cwd(&filters.report);
    let code_catalog_report =
        resolve_path_for_cwd(&filters.code_catalog_report);

    let tex_path = scratch.join(GENERATED_TEX);
    let mut pandoc_cmd = Command::new(&pandoc_path);
    pandoc_cmd
        .arg(&projected_path)
        .arg("-f")
        .arg(profile.reader)
        .arg("-t")
        .arg("latex")
        .arg("-s")
        .arg("-o")
        .arg(&tex_path)
        .arg("--preserve-tabs")
        .arg("--lua-filter")
        .arg(&callouts)
        .arg("--lua-filter")
        .arg(&table_layout)
        .arg("--lua-filter")
        .arg(&code_catalog);
    if let Some(diagrams) = &filters.diagrams {
        super::super::diagrams::apply_swap_filter_args(
            &mut pandoc_cmd,
            &resolve_path_for_cwd(&diagrams.filter),
            &resolve_path_for_cwd(&diagrams.results),
        );
    }
    pandoc_cmd
        .arg("--lua-filter")
        .arg(&code_break)
        .arg("--lua-filter")
        .arg(&return_links)
        .arg("--lua-filter")
        .arg(&note_filter_path)
        .arg("--lua-filter")
        .arg(&code_catalog_report_filter)
        .arg("--include-in-header")
        .arg(&header_path)
        .arg("--highlight-style=tango")
        .arg("-V")
        .arg("colorlinks=true")
        .arg("-V")
        .arg("linkcolor=BobLinkInk")
        .arg("-V")
        .arg("urlcolor=BobLinkInk")
        .arg("-V")
        .arg("filecolor=BobLinkInk")
        .arg("-V")
        .arg("citecolor=BobLinkInk")
        .arg("-V")
        .arg("geometry:top=0.9in,bottom=1in,left=1.1in,right=1.1in,letterpaper")
        .arg("-V")
        .arg(format!(
            "header-includes={}\n{}\n{}\n{}\n{}\n{}\n{}",
            super::super::create::PANDOC_HEADER_INCLUDES,
            super::super::return_links::HEADER_INCLUDES,
            super::super::diagrams::HEADER_INCLUDES,
            super::super::code_catalog::HEADER_INCLUDES,
            super::super::table_layout::HEADER_INCLUDES,
            super::super::callouts::HEADER_INCLUDES,
            super::super::code_blocks::HEADER_INCLUDES
        ))
        .arg("--metadata")
        .arg(format!("title={}", profile.title))
        .arg("--metadata")
        .arg(format!("subject={}", profile.subject))
        .arg("--metadata")
        .arg(format!("keywords={}", profile.keywords))
        .arg("--metadata")
        .arg(format!("creator={}", profile.creator))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::return_links::REPORT_METADATA_KEY,
            report.display()
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::code_catalog::REPORT_METADATA_KEY,
            code_catalog_report.display()
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::table_layout::TABLES_DEFAULT_METADATA_KEY,
            filters.layout_default
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::table_layout::PROSE_WORDS_METADATA_KEY,
            filters.prose_words
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::table_layout::LINE_CHARS_METADATA_KEY,
            super::super::table_layout::SNAPSHOT_LINE_CHARS
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::table_layout::REPORT_METADATA_KEY,
            table_layout_report.display()
        ))
        .arg("--metadata")
        .arg(format!("bob-glyph-table={GLYPHS_NAME}"));
    for (key, value) in profile.extra_metadata {
        pandoc_cmd.arg("--metadata").arg(format!("{key}={value}"));
    }
    pandoc_cmd.current_dir(scratch);
    let pandoc_out = pandoc_cmd.output().map_err(|error| {
        CommandError::new(format!(
            "run pandoc command {}: {error}",
            pandoc_path.display()
        ))
    })?;
    if !pandoc_out.status.success() {
        let stderr = String::from_utf8_lossy(&pandoc_out.stderr)
            .trim()
            .to_string();
        let stdout = String::from_utf8_lossy(&pandoc_out.stdout)
            .trim()
            .to_string();
        let detail = match (stderr.is_empty(), stdout.is_empty()) {
            (false, false) => format!("{stderr}\n{stdout}"),
            (false, true) => stderr,
            (true, false) => stdout,
            (true, true) => "pandoc produced no diagnostic output".to_string(),
        };
        let base = format!(
            "pandoc failed while rendering {} (exit {}):\n{}",
            projected_path.display(),
            pandoc_out
                .status
                .code()
                .map_or_else(|| "signal".to_string(), |code| code.to_string()),
            detail
        );
        if let Some(hint) =
            super::super::render_tex::render_failure_hint(&detail)
        {
            return Err(CommandError::new(format!("{base}\nhint: {hint}")));
        }
        return Err(CommandError::new(base));
    }

    let pdf_path = scratch.join(GENERATED_PDF);
    let mut last_log = String::new();
    let mut last_stdout = String::new();
    let mut last_stderr = String::new();
    let mut passes = 0;
    for pass in 1..=3 {
        let out = Command::new(&xelatex_path)
            .arg("-interaction=nonstopmode")
            .arg("-halt-on-error")
            .arg(GENERATED_TEX)
            .current_dir(scratch)
            .output()
            .map_err(|error| {
                CommandError::new(format!(
                    "run xelatex command {}: {error}",
                    xelatex_path.display()
                ))
            })?;
        passes = pass;
        last_stdout = String::from_utf8_lossy(&out.stdout).to_string();
        last_stderr = String::from_utf8_lossy(&out.stderr).to_string();
        last_log =
            fs::read_to_string(scratch.join("note.log")).unwrap_or_default();
        if !out.status.success() {
            return Err(xelatex_failure(
                &out,
                &last_log,
                &last_stdout,
                &last_stderr,
                pass,
            ));
        }
        if pass == 1 {
            continue;
        }
        if pass == 2 && last_log.contains("Rerun") {
            continue;
        }
        break;
    }
    let _ = passes;
    if !pdf_path.is_file() {
        return Err(xelatex_failure_no_output(
            &last_log,
            &last_stdout,
            &last_stderr,
        ));
    }
    // Post-render link gate: strip unopenable annotations before the
    // catalog maps pages, so copy equals click. A snapshot Play URI is
    // expected even though stamp copies the audio after the gate.
    let mut removed: Vec<super::super::link_gate::GateFinding> = Vec::new();
    if let Some(vault_root) = vault_root {
        let play_expected: Vec<std::path::PathBuf> = profile
            .extra_metadata
            .iter()
            .find(|(key, _)| *key == "bob-listen-uri")
            .and_then(|(_, uri)| {
                super::super::link_gate::rel_path_from_open_uri(uri)
            })
            .into_iter()
            .collect();
        let ctx = super::super::link_gate::GateContext::for_render(
            vault_root,
            &play_expected,
        );
        removed = super::super::link_gate::apply_gate(&pdf_path, &ctx)
            .map_err(CommandError::new)?;
    }
    let warnings = collect_warnings(&last_log);
    let report_outcome =
        super::super::return_links::read_report(&filters.report);
    let mut code_catalog_outcome =
        super::super::code_catalog::build(&code_catalog_report, &pdf_path);
    if !removed.is_empty()
        && let super::super::code_catalog::CatalogOutcome::Catalog(mut catalog) =
            code_catalog_outcome
    {
        if let Some(links) = catalog.links.take() {
            catalog.links =
                Some(super::super::link_gate::filter_catalog(links, &removed));
        }
        code_catalog_outcome =
            super::super::code_catalog::CatalogOutcome::Catalog(catalog);
    }
    let table_layout_outcome =
        super::super::table_layout::read_report(&filters.table_layout_report);
    Ok(RenderOutcome {
        pdf: pdf_path,
        warnings,
        report: report_outcome,
        code_catalog: code_catalog_outcome,
        table_layout: table_layout_outcome,
    })
}

/// Render a note snapshot through the shared print engine.
pub(crate) fn render_note_pdf(
    projected_md: &str,
    scratch: &Path,
    filters: &super::super::create::RenderFilters,
    meta: &NoteMeta,
    vault_root: Option<&Path>,
) -> Result<RenderOutcome> {
    let mut extra = Vec::new();
    if let Some(uri) = &meta.listen_uri {
        extra.push(("bob-listen-uri", uri.clone()));
    }
    let subject = format!("Snapshot of {}", meta.source_path);
    let keywords = format!("bob,snapshot,{}", meta.kind);
    let rendered = render_profile_pdf(
        projected_md,
        scratch,
        filters,
        &PdfProfile {
            header: NOTE_HEADER,
            header_name: HEADER_NAME,
            filter: NOTE_FILTER,
            filter_name: FILTER_NAME,
            reader: SNAPSHOT_PANDOC_READER,
            title: &meta.identity_title,
            subject: &subject,
            keywords: &keywords,
            creator: "bob ref create (note snapshot)",
            extra_metadata: &extra,
        },
        vault_root,
    )?;
    if let Some(NoteWarning::ClippedPage { page, detail }) = rendered
        .warnings
        .iter()
        .find(|warning| matches!(warning, NoteWarning::ClippedPage { .. }))
    {
        let page = page
            .map(|page| format!(" on page {page}"))
            .unwrap_or_default();
        return Err(CommandError::new(format!(
            "clipped page content detected{page} ({detail}); hint: use -M/--plain to render the vault note without the snapshot profile"
        )));
    }
    Ok(rendered)
}

/// Discover xelatex through `BOB_XELATEX_COMMAND` then PATH, mirroring the
/// `BOB_PANDOC_COMMAND` override conventions.
fn xelatex_command() -> Option<OsString> {
    if let Some(command) = crate::native::env::var_os(ENV_XELATEX_COMMAND)
        .filter(|value| !value.is_empty())
    {
        return Some(command);
    }
    crate::native::env::find_on_path("xelatex").map(PathBuf::into_os_string)
}

/// Resolve an executable for a cwd=scratch Command: bare names stay for PATH
/// lookup, while relative paths with a separator become absolute via the
/// current directory before the switch.
fn resolve_for_cwd(command: &OsStr) -> PathBuf {
    let path = Path::new(command);
    if path.components().count() > 1
        && path.is_relative()
        && let Ok(cwd) = std::env::current_dir()
    {
        return cwd.join(path);
    }
    path.to_path_buf()
}

/// Resolve a file path for cwd=scratch: relative paths become absolute via
/// the current directory; absolute paths pass through.
fn resolve_path_for_cwd(path: &Path) -> PathBuf {
    if path.is_relative()
        && let Ok(cwd) = std::env::current_dir()
    {
        return cwd.join(path);
    }
    path.to_path_buf()
}

/// Typed, deduplicated diagnostics from a xelatex log. Vertical page overflow
/// above 2pt is clipping and refuses note snapshots; horizontal boxes keep the
/// existing >20pt warning threshold.
fn collect_warnings(log: &str) -> Vec<NoteWarning> {
    use std::collections::BTreeSet;
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let lines = log.lines().collect::<Vec<_>>();
    for (index, line) in lines.iter().enumerate() {
        if line.contains("Missing character") {
            let key = format!("missing:{line}");
            if seen.insert(key) {
                out.push(NoteWarning::MissingGlyph(line.trim().to_string()));
            }
        } else if let Some(height) = clipped_vbox_height_pt(line)
            && height > 2.0
        {
            let page = lines[index..(index + 5).min(lines.len())]
                .iter()
                .find_map(|candidate| page_number_in_line(candidate));
            let detail = format!(
                "{height}pt too high while the output page was assembled"
            );
            let key = format!("clipped:{page:?}:{detail}");
            if seen.insert(key) {
                out.push(NoteWarning::ClippedPage { page, detail });
            }
        } else if line.contains("Overfull")
            && let Some(width) = overfull_width_pt(line)
            && width > 20.0
        {
            let key = format!("overfull:{line}");
            if seen.insert(key) {
                out.push(NoteWarning::Overfull(line.trim().to_string()));
            }
        }
    }
    out
}

/// Parse only the page-box overflow that means TeX clipped content at shipout.
fn clipped_vbox_height_pt(line: &str) -> Option<f64> {
    if !line.contains("Overfull \\vbox")
        || !line.contains("too high")
        || !line.contains("has occurred while \\output is active")
    {
        return None;
    }
    let start = line.find('(')?;
    let rest = line.get(start + 1..)?;
    let end = rest.find("pt too high")?;
    rest.get(..end)?.trim().parse::<f64>().ok()
}

/// TeX may print the shipout page marker on the overflow line or in the next
/// few log lines. The page is optional because some output routines omit it.
fn page_number_in_line(line: &str) -> Option<u32> {
    if let Some(position) = line.find("page ") {
        let digits = line[position + 5..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>();
        if !digits.is_empty() {
            return digits.parse().ok();
        }
    }
    for (position, _) in line.match_indices('[') {
        let rest = &line[position + 1..];
        let digits = rest
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>();
        if !digits.is_empty() && rest[digits.len()..].starts_with(']') {
            return digits.parse().ok();
        }
    }
    None
}

/// Parse `Overfull \hbox (12.3pt too wide)` width, if present.
fn overfull_width_pt(line: &str) -> Option<f64> {
    let start = line.find('(')?;
    let rest = line.get(start + 1..)?;
    let end = rest.find("pt")?;
    rest.get(..end)?.trim().parse::<f64>().ok()
}

/// Failure after a failed xelatex pass: first `!` diagnostic plus ten context
/// lines, exit information, and a missing-package hint when applicable. Falls
/// back to captured stderr/stdout when the log has no useful diagnostic.
fn xelatex_failure(
    output: &std::process::Output,
    log: &str,
    stdout: &str,
    stderr: &str,
    pass: u32,
) -> CommandError {
    let excerpt = first_error_excerpt(log).unwrap_or_else(|| {
        let combined = format!("{stderr}\n{stdout}");
        let trimmed = combined.trim();
        if trimmed.is_empty() {
            "xelatex produced no diagnostic output".to_string()
        } else {
            trimmed.to_string()
        }
    });
    let base = format!(
        "xelatex failed on pass {pass} (exit {}):\n{}",
        output
            .status
            .code()
            .map_or_else(|| "signal".to_string(), |code| code.to_string()),
        excerpt
    );
    if let Some(hint) = super::super::render_tex::render_failure_hint(&excerpt)
    {
        return CommandError::new(format!("{base}\nhint: {hint}"));
    }
    CommandError::new(base)
}

/// Success exit but no PDF: same excerpt/hint handling without pass info.
fn xelatex_failure_no_output(
    log: &str,
    stdout: &str,
    stderr: &str,
) -> CommandError {
    let excerpt = first_error_excerpt(log).unwrap_or_else(|| {
        let combined = format!("{stderr}\n{stdout}");
        let trimmed = combined.trim();
        if trimmed.is_empty() {
            "xelatex succeeded but note.pdf is missing with no diagnostic output"
                .to_string()
        } else {
            format!("xelatex succeeded but note.pdf is missing:\n{trimmed}")
        }
    });
    if let Some(hint) = super::super::render_tex::render_failure_hint(&excerpt)
    {
        return CommandError::new(format!("{excerpt}\nhint: {hint}"));
    }
    CommandError::new(excerpt)
}

/// First `!` line plus ten following context lines from the log, if any.
fn first_error_excerpt(log: &str) -> Option<String> {
    let lines: Vec<&str> = log.lines().collect();
    let start = lines.iter().position(|line| line.starts_with('!'))?;
    let end = (start + 11).min(lines.len());
    Some(lines[start..end].join("\n"))
}

#[cfg(test)]
mod tests;
