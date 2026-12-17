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
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Note-profile renders need the packages used by the complete Markdown
    /// render. Read the same declaration as `bob ref doctor`; keep this test
    /// gate from growing a second package list.
    fn missing_note_profile_packages(
    ) -> std::result::Result<Vec<String>, String> {
        let xelatex = crate::native::env::find_on_path("xelatex")
            .ok_or_else(|| "xelatex is required".to_string())?;
        let beside_xelatex =
            xelatex.parent().map(|dir| dir.join("kpsewhich")).filter(
                |candidate| crate::native::env::is_executable_file(candidate),
            );
        let kpsewhich = beside_xelatex
            .or_else(|| crate::native::env::find_on_path("kpsewhich"))
            .ok_or_else(|| {
                "kpsewhich is required to check TeX packages".to_string()
            })?;
        let packages = super::super::super::render_tex::RENDER_TEX_PACKAGES;
        let files: Vec<&str> =
            packages.iter().map(|package| package.file).collect();
        let output = std::process::Command::new(kpsewhich)
            .args(&files)
            .output()
            .map_err(|error| format!("kpsewhich failed: {error}"))?;
        let found: BTreeSet<String> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                std::path::Path::new(line.trim())
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
            })
            .collect();
        Ok(packages
            .iter()
            .filter(|package| !found.contains(package.file))
            .map(|package| package.file.to_string())
            .collect())
    }

    fn skip_if_missing_note_profile_packages(test_name: &str) -> bool {
        match missing_note_profile_packages() {
            Ok(missing) if missing.is_empty() => false,
            Ok(missing) => {
                eprintln!(
                    "skipping {test_name}: missing TeX packages: {}",
                    missing.join(", ")
                );
                true
            }
            Err(reason) => {
                eprintln!("skipping {test_name}: {reason}");
                true
            }
        }
    }

    fn write_executable(path: &Path, body: &str) {
        // Fork-safe scratch-then-copy writer: an in-place `fs::write`
        // leaves a writable fd a concurrently forked test thread inherits,
        // so exec-ing the stub can fail with ETXTBSY (bead `bob-cli-5l`).
        crate::native::test_stub::write_executable_stub(path, body);
    }

    fn test_meta() -> NoteMeta {
        NoteMeta {
            identity_title: "Harbor Cranes · 2026-10-16".to_string(),
            source_path: "harbor_cranes.md".to_string(),
            kind: "project".to_string(),
            listen_uri: None,
        }
    }

    fn test_filters(dir: &Path) -> super::super::super::create::RenderFilters {
        let (layout_default, prose_words) =
            super::super::super::create::default_table_settings();
        super::super::super::create::write_render_filters(
            dir,
            &layout_default,
            prose_words,
        )
        .expect("write render filters")
    }

    #[test]
    fn warnings_respect_the_20pt_boundary_and_deduplicate() {
        let log = "\
Missing character: There is no X in font serif!\n\
Missing character: There is no X in font serif!\n\
Overfull \\hbox (20pt too wide) in paragraph\n\
Overfull \\hbox (20.0pt too wide) in paragraph\n\
Overfull \\hbox (20.1pt too wide) in paragraph\n\
Overfull \\hbox (20.1pt too wide) in paragraph\n";
        let warnings = collect_warnings(log);
        assert_eq!(
            warnings.len(),
            2,
            "one missing + one overfull: {warnings:?}"
        );
        assert!(matches!(warnings[0], NoteWarning::MissingGlyph(_)));
        assert!(matches!(warnings[1], NoteWarning::Overfull(_)));
        assert!(warnings[1].message().contains("20.1pt"));
    }

    #[test]
    fn vertical_page_overflow_is_a_clip_error_above_two_points() {
        let log = "\\
Overfull \\vbox (2.0pt too high) has occurred while \\output is active\n\\
Overfull \\vbox (2.1pt too high) has occurred while \\output is active\n\\
[3]\n\\
Overfull \\vbox (9pt too high) detected at line 22\n\\
Overfull \\hbox (30pt too wide) in paragraph\n";
        let warnings = collect_warnings(log);
        assert_eq!(warnings.len(), 2, "warnings: {warnings:?}");
        assert!(matches!(
            &warnings[0],
            NoteWarning::ClippedPage {
                page: Some(3),
                detail
            } if detail.contains("2.1pt")
        ));
        assert!(matches!(&warnings[1], NoteWarning::Overfull(_)));
    }

    #[test]
    fn first_error_excerpt_takes_ten_context_lines() {
        let mut log = String::from("preamble\n");
        log.push_str("! LaTeX Error: File `titlesec.sty' not found.\n");
        for i in 1..=15 {
            log.push_str(&format!("context {i}\n"));
        }
        let excerpt = first_error_excerpt(&log).expect("excerpt");
        let lines: Vec<&str> = excerpt.lines().collect();
        assert_eq!(lines.len(), 11, "first ! plus ten: {excerpt}");
        assert!(lines[0].contains("titlesec.sty"));
        assert!(lines[10].contains("context 10"));
    }

    #[test]
    fn fake_commands_verify_flags_cwd_order_and_two_passes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let bin = temp.path().join("bin");
        fs::create_dir_all(&bin).expect("bin");
        let calls = temp.path().join("calls.log");
        let fake_pandoc = bin.join("fake-pandoc");
        write_executable(
            &fake_pandoc,
            &format!(
                "#!/bin/sh\necho \"pandoc-call cwd=$(pwd)\" >> \"{}\"\nfor a in \"$@\"; do printf '%s\\n' \"PANDOC-ARG:$a\" >> \"{}\"; done\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do if [ \"$prev\" = \"-o\" ]; then out=\"$a\"; fi; prev=\"$a\"; done\nprintf '\\\\documentclass{{article}}\\\\begin{{document}}Hi\\\\end{{document}}\\n' > \"$out\"\nfor a in \"$@\"; do case \"$a\" in *return-links.json*) printf '{{\"version\":1,\"enabled\":true,\"prefix\":\"bob:ret:\",\"paired\":0,\"targets\":0,\"untagged\":0,\"github\":0,\"dead\":[],\"duplicates\":[]}}' > \"$a\";; esac; done\nexit 0\n",
                calls.display(),
                calls.display()
            ),
        );
        let fake_xelatex = bin.join("fake-xelatex");
        write_executable(
            &fake_xelatex,
            &format!(
                "#!/bin/sh\necho \"xelatex-call cwd=$(pwd) args=$*\" >> \"{}\"\nprintf 'fake log\\n' > note.log\nprintf 'fake pdf' > note.pdf\nexit 0\n",
                calls.display()
            ),
        );
        let filters = test_filters(temp.path());
        let _guard = crate::native::env::TestEnvGuard::set(&[
            ("BOB_PANDOC_COMMAND", Some(fake_pandoc.as_os_str())),
            ("BOB_XELATEX_COMMAND", Some(fake_xelatex.as_os_str())),
        ]);
        let outcome =
            render_note_pdf("# Hi\n", &scratch, &filters, &test_meta(), None)
                .expect("fake render");
        assert_eq!(outcome.pdf, scratch.join("note.pdf"));
        assert!(scratch.join("projected.md").is_file());
        assert!(scratch.join("note-profile.tex").is_file());
        assert!(scratch.join("note.lua").is_file());
        assert!(scratch.join("fonts").is_dir());
        assert!(scratch.join("glyphs.lua").is_file());
        assert!(scratch.join("note.tex").is_file());
        let log = fs::read_to_string(&calls).expect("calls log");
        assert!(log.contains("pandoc-call"), "pandoc ran: {log}");
        assert!(
            log.contains("commonmark_x-tex_math_dollars-emoji"),
            "reader flags: {log}"
        );
        assert!(log.contains("--lua-filter"), "filters: {log}");
        assert!(
            !log.lines().any(|l| l == "PANDOC-ARG:--toc"),
            "no TOC: {log}"
        );
        assert!(
            !log.lines().any(|l| l == "PANDOC-ARG:--number-sections"),
            "no numbering: {log}"
        );
        assert!(
            !log.lines().any(|l| l == "PANDOC-ARG:--pdf-engine"),
            "no pdf-engine: {log}"
        );
        // Callouts run first so headings inside callouts become subheads
        // before the catalog records sections, matching the generic route;
        // the catalog report still runs last.
        let tables = log.find("table-layout.lua").expect("table-layout filter");
        let catalog = log.find("code-catalog.lua").expect("catalog filter");
        let cb = log.find("code-break.lua").expect("code-break");
        let rl = log.find("return-links.lua").expect("return-links");
        let callouts = log
            .find("scratch/callouts.lua")
            .or_else(|| log.find("/callouts.lua"))
            .expect("callouts.lua");
        // The note filter path ends with scratch/note.lua; avoid matching
        // return-links.lua's directory prefix by searching for the trailing
        // scratch filter name explicitly.
        let nl = log
            .find("scratch/note.lua")
            .or_else(|| log.find("/note.lua"))
            .expect("note.lua");
        let report = log
            .find("code-catalog-report.lua")
            .expect("catalog report filter");
        assert!(
            callouts < tables
                && tables < catalog
                && catalog < cb
                && cb < rl
                && rl < nl
                && nl < report,
            "filter order: {log}"
        );
        assert!(log.contains("--preserve-tabs"), "reader flags: {log}");
        // `code_blocks.tex` uses `framed`, which the callout header loads.
        let callout_header = log
            .find("% Shared callout renderer")
            .expect("callout header");
        let code_header = log
            .find("% bob ref create: page-safe code blocks")
            .expect("code-block header");
        assert!(callout_header < code_header, "header order: {log}");
        // Two xelatex passes, same cwd=scratch, no shell splitting.
        let xelatex_calls: Vec<&str> = log
            .lines()
            .filter(|l| l.starts_with("xelatex-call"))
            .collect();
        assert_eq!(xelatex_calls.len(), 2, "two passes: {log}");
        for call in &xelatex_calls {
            assert!(
                call.contains(&scratch.display().to_string()),
                "cwd=scratch: {call}"
            );
            assert!(
                call.contains("-interaction=nonstopmode -halt-on-error"),
                "{call}"
            );
        }
    }

    #[test]
    fn spaces_in_paths_remain_single_arguments() {
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch dir");
        fs::create_dir_all(&scratch).expect("scratch with space");
        let bin = temp.path().join("bin");
        fs::create_dir_all(&bin).expect("bin");
        let probe = temp.path().join("args.log");
        let fake_pandoc = bin.join("fake pandoc");
        write_executable(
            &fake_pandoc,
            &format!(
                "#!/bin/sh\nfor a in \"$@\"; do echo \"ARG:$a\" >> \"{}\"; done\nout=\"\"; prev=\"\"; for a in \"$@\"; do if [ \"$prev\" = \"-o\" ]; then out=\"$a\"; fi; prev=\"$a\"; done\nprintf 'x' > \"$out\"\nexit 0\n",
                probe.display()
            ),
        );
        let fake_xelatex = bin.join("fake-xelatex");
        write_executable(
            &fake_xelatex,
            "#!/bin/sh\nprintf 'x' > note.pdf\nprintf 'log' > note.log\nexit 0\n",
        );
        let filters = test_filters(temp.path());
        let _guard = crate::native::env::TestEnvGuard::set(&[
            ("BOB_PANDOC_COMMAND", Some(fake_pandoc.as_os_str())),
            ("BOB_XELATEX_COMMAND", Some(fake_xelatex.as_os_str())),
        ]);
        render_note_pdf("# Hi\n", &scratch, &filters, &test_meta(), None)
            .expect("render");
        let logged = fs::read_to_string(&probe).expect("args log");
        assert!(
            logged.lines().any(|l| l.contains("scratch dir")),
            "space path stays one arg: {logged}"
        );
    }

    #[test]
    fn third_pass_runs_only_on_rerun_and_stops_on_failure() {
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let bin = temp.path().join("bin");
        fs::create_dir_all(&bin).expect("bin");
        let count_file = temp.path().join("count");
        fs::write(&count_file, "0").expect("count");
        let fake_pandoc = bin.join("fake-pandoc");
        write_executable(
            &fake_pandoc,
            "#!/bin/sh\nout=\"\"; prev=\"\"; for a in \"$@\"; do if [ \"$prev\" = \"-o\" ]; then out=\"$a\"; fi; prev=\"$a\"; done\nprintf 'x' > \"$out\"\nexit 0\n",
        );
        // Fails on pass 2, should stop (no pass 3) and report the ! excerpt.
        let fake_xelatex = bin.join("fake-xelatex");
        write_executable(
            &fake_xelatex,
            &format!(
                "#!/bin/sh\nn=$(cat \"{}\"); n=$((n+1)); echo \"$n\" > \"{}\"\nif [ \"$n\" = \"2\" ]; then printf '! Fake error\\nline2\\n' > note.log\nexit 1\nfi\nprintf 'ok\\n' > note.log\nprintf 'pdf' > note.pdf\nexit 0\n",
                count_file.display(),
                count_file.display()
            ),
        );
        let filters = test_filters(temp.path());
        let _guard = crate::native::env::TestEnvGuard::set(&[
            ("BOB_PANDOC_COMMAND", Some(fake_pandoc.as_os_str())),
            ("BOB_XELATEX_COMMAND", Some(fake_xelatex.as_os_str())),
        ]);
        let err =
            render_note_pdf("# Hi\n", &scratch, &filters, &test_meta(), None)
                .expect_err("pass 2 fails");
        assert!(
            err.to_string().contains("xelatex failed on pass 2"),
            "{err}"
        );
        assert!(err.to_string().contains("! Fake error"), "{err}");
        assert_eq!(fs::read_to_string(&count_file).expect("count").trim(), "2");
    }

    #[test]
    fn missing_package_hint_and_absent_log_fallback() {
        // Hint path: log with a missing .sty error.
        let log =
            "! LaTeX Error: File `titlesec.sty' not found.\nType X to quit.\n";
        let output =
            std::process::Command::new("false").output().expect("false");
        let err = xelatex_failure(&output, log, "", "", 1);
        assert!(err.to_string().contains("titlesec.sty"), "{err}");
        assert!(err.to_string().contains("hint:"), "{err}");
        assert!(err.to_string().contains("tlmgr install titlesec"), "{err}");
        // Absent log: fall back to stderr/stdout.
        let err2 = xelatex_failure(&output, "", "out-diag", "err-diag", 1);
        assert!(err2.to_string().contains("err-diag"), "{err2}");
        let err3 = xelatex_failure_no_output("", "", "");
        assert!(err3.to_string().contains("no diagnostic output"), "{err3}");
    }

    fn contract_projected_md() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/note_snapshot/contract.projected.md");
        std::fs::read_to_string(&path).expect("contract fixture")
    }

    fn write_filters_for_render(
        dir: &Path,
    ) -> super::super::super::create::RenderFilters {
        let (layout_default, prose_words) =
            super::super::super::create::default_table_settings();
        super::super::super::create::write_render_filters(
            dir,
            &layout_default,
            prose_words,
        )
        .expect("write render filters")
    }

    fn stage_synthetic_image(scratch: &Path) {
        // 1x1 RGB PNG, staged for the fixture's assets/... reference.
        const PNG: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00,
            0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
            0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE,
            0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
            0x38, 0xD3, 0xD1, 0x01, 0x00, 0x04, 0x00, 0x01, 0xDD, 0x34, 0xAF,
            0x0D, 0xFB, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
            0x42, 0x60, 0x82,
        ];
        let assets = scratch.join("assets");
        fs::create_dir_all(&assets).expect("assets dir");
        fs::write(assets.join("quay_crane.png"), PNG).expect("synthetic image");
    }

    fn stage_tall_image(scratch: &Path) {
        use std::io::Cursor;

        let image =
            image::RgbImage::from_pixel(300, 3000, image::Rgb([46, 125, 79]));
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode 300x3000 PNG");
        let assets = scratch.join("assets");
        fs::create_dir_all(&assets).expect("assets dir");
        fs::write(assets.join("tall.png"), png.into_inner())
            .expect("write tall image");
    }

    #[test]
    fn pandoc_maps_every_contract_construct_to_tex() {
        let Some(pandoc) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping contract AST test: pandoc is required");
            return;
        };
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        // Minimal glyph table: fallback dice, per-role ▸ to mono.
        fs::write(
            scratch.join("glyphs.lua"),
            "return { [0x1F3B2] = true, serif_uncovered = { [0x25B8] = true, }, sans_uncovered = { [0x25B8] = true, }, mono_uncovered = { [0x1F3B2] = true, }, }\n",
        )
        .expect("glyphs");
        let header = scratch.join("note-profile.tex");
        fs::write(&header, NOTE_HEADER).expect("header");
        let note_filter = scratch.join("note.lua");
        fs::write(&note_filter, NOTE_FILTER).expect("note filter");
        let callouts_filter = scratch.join("callouts.lua");
        fs::write(&callouts_filter, super::super::super::callouts::FILTER)
            .expect("callouts filter");
        let code_break = scratch.join("code-break.lua");
        fs::write(
            &code_break,
            super::super::super::create::PANDOC_CODE_BREAK_FILTER,
        )
        .expect("code-break");
        let return_filter = scratch.join("return-links.lua");
        fs::write(&return_filter, super::super::super::return_links::FILTER)
            .expect("return-links");
        let source = scratch.join("contract.projected.md");
        let projected = super::super::serialize_projected_markdown(
            &super::super::tests::contract_view(),
        )
        .expect("serialize complete contract");
        assert_eq!(projected, contract_projected_md());
        fs::write(&source, &projected).expect("fixture");
        let out = scratch.join("contract.tex");
        let output = std::process::Command::new(&pandoc)
            .arg(&source)
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&out)
            .arg("--lua-filter")
            .arg(&code_break)
            .arg("--lua-filter")
            .arg(&return_filter)
            .arg("--lua-filter")
            .arg(&callouts_filter)
            .arg("--lua-filter")
            .arg(&note_filter)
            .arg("--include-in-header")
            .arg(&header)
            .arg("--metadata")
            .arg(format!(
                "bob-return-links-report={}",
                scratch.join("report.json").display()
            ))
            .arg("--metadata")
            .arg("bob-glyph-table=glyphs.lua")
            .current_dir(&scratch)
            .output()
            .expect("run pandoc");
        assert!(output.status.success(), "pandoc failed: {output:?}");
        let tex = fs::read_to_string(&out).expect("read TeX");
        for status in ["Open", "Next", "Wip", "Blocked", "Done", "Canceled"] {
            assert!(
                tex.contains(&format!("\\BobTask{{{status}}}")),
                "status {status}: {tex}"
            );
        }
        let open_task_start =
            tex.find("\\BobTask{Open}").expect("open task macro");
        let open_task_paragraph = tex[open_task_start..]
            .split("\n\n")
            .next()
            .expect("open task paragraph");
        assert!(
            open_task_paragraph.contains("Open task"),
            "task text follows its status without a blank paragraph: {open_task_paragraph}"
        );
        let document_start =
            tex.find("\\begin{document}").expect("document body")
                + "\\begin{document}".len();
        let document_tex = &tex[document_start..];
        let image_begin =
            document_tex.find("\\BobImageBegin{}").expect("image begin");
        let image = document_tex.find("\\includegraphics").expect("AST image");
        let image_end =
            document_tex.find("\\BobImageEnd{}").expect("image end");
        assert!(
            image_begin < image && image < image_end,
            "fixed frame wrappers surround the AST image"
        );
        assert_eq!(document_tex.matches("\\BobImageBegin{}").count(), 1);
        assert_eq!(document_tex.matches("\\vspace{6pt}").count(), 2);
        for marker in [
            "\\begin{BobTasks}",
            "\\BobChipBegin{}",
            "\\BobChipAccentBegin{}",
            "\\BobLabelBegin{}",
            "\\BobMutedBegin{}",
            "\\BobMissingBegin{}",
            "\\begin{BobEmbed}",
            "\\begin{BobLiveQuery}",
            "\\begin{BobCallout}",
            "\\begin{BobCompact}",
            "\\BobMastheadBegin{}",
            "\\BobNavBegin{}",
            "\\label{bobsec",
            "\\BobNavPage{bobsec",
            "\\needspace{4\\baselineskip}",
            "\\allowbreak{}",
        ] {
            assert!(tex.contains(marker), "missing {marker}");
        }
        let scheduled_source = scratch.join("scheduled.projected.md");
        fs::write(
            &scheduled_source,
            "## Scheduled {#scheduled .lane}\n\n### This month {#scheduled-this-month}\n\n- []{.st .st-blocked} A compact row\n",
        )
        .expect("scheduled fixture");
        let scheduled_out = scratch.join("scheduled.tex");
        let scheduled_run = std::process::Command::new(&pandoc)
            .arg(&scheduled_source)
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&scheduled_out)
            .arg("--lua-filter")
            .arg(&note_filter)
            .arg("--metadata")
            .arg("bob-glyph-table=glyphs.lua")
            .current_dir(&scratch)
            .output()
            .expect("run scheduled fixture through pandoc");
        assert!(
            scheduled_run.status.success(),
            "scheduled pandoc fixture: {scheduled_run:?}"
        );
        let scheduled_tex =
            fs::read_to_string(&scheduled_out).expect("read scheduled TeX");
        let scheduled_lane = scheduled_tex
            .find("\\BobLaneBegin{}")
            .expect("scheduled lane label");
        assert!(
            scheduled_tex[..scheduled_lane]
                .rfind("\\needspace{8\\baselineskip}")
                .is_some(),
            "Scheduled reserves space for the first date group: {scheduled_tex}"
        );
        // Glyph fallbacks on focused inputs (dice needs Noto, ▸ needs mono).
        for (text, marker) in [
            ("Dice 🎲 here", "\\BobFallbackBegin{}"),
            ("Arrow ▸ here", "\\BobMonoGlyphBegin{}"),
        ] {
            let mini = scratch.join("glyph-mini.md");
            fs::write(
                &mini,
                format!("---\nbob-glyph-table: glyphs.lua\n---\n\n{text}\n"),
            )
            .expect("mini");
            let mini_tex = scratch.join("glyph-mini.tex");
            let mini_out = std::process::Command::new(&pandoc)
                .arg(&mini)
                .arg("-f")
                .arg(SNAPSHOT_PANDOC_READER)
                .arg("-t")
                .arg("latex")
                .arg("-o")
                .arg(&mini_tex)
                .arg("--lua-filter")
                .arg(&note_filter)
                .arg("--metadata")
                .arg("bob-glyph-table=glyphs.lua")
                .current_dir(&scratch)
                .output()
                .expect("mini pandoc");
            assert!(
                mini_out.status.success(),
                "mini pandoc {text}: {mini_out:?}"
            );
            let mini_tex_text =
                fs::read_to_string(&mini_tex).expect("mini tex");
            assert!(
                mini_tex_text.contains(marker),
                "glyph {text} needs {marker}"
            );
        }
        // Anchors preserved, return-link opt-out respected in a second run.
        assert!(
            tex.contains("\\label{t-next}") || tex.contains("t-next"),
            "anchor"
        );
        // Strike formatting survives while lifted links stay after the strike.
        let strike = tex.find("\\st{struck").expect("strike formatting");
        let lifted_link = tex
            .find("\\hyperlink{t-next}{visible")
            .or_else(|| tex.find("\\hyperref[t-next]{visible link\\BobTag{ᵇ}}"))
            .expect("lifted link");
        assert!(
            tex[lifted_link..].contains("\\BobTag{ᵇ}"),
            "the lifted link keeps its return tag: {tex}"
        );
        assert!(strike < lifted_link, "{tex}");
        assert!(
            !tex[strike..lifted_link].contains("\\hyperref"),
            "a link entered strike formatting: {tex}"
        );
        assert!(tex.contains("\\%"), "percent literal");
        assert!(tex.contains("\\&"), "ampersand literal");
        assert!(tex.contains("\\$"), "dollar literal");
        assert!(tex.contains("@BANK"), "@BANK survives");
        assert!(
            tex.contains("69,044.29") || tex.contains("69{,}044"),
            "$ amount survives"
        );
        assert!(tex.contains(":shortcode:"), ":shortcode: survives");
        let image_list = scratch.join("image-list.md");
        fs::write(
            &image_list,
            "---\nbob-glyph-table: glyphs.lua\n---\n\n- []{.st .st-open} []{#task-anchor} Task image ![diagram](<assets/quay_crane.png>)\n",
        )
        .expect("write image-list fixture");
        let image_list_tex = scratch.join("image-list.tex");
        let image_list_output = std::process::Command::new(&pandoc)
            .arg(&image_list)
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&image_list_tex)
            .arg("--lua-filter")
            .arg(&note_filter)
            .arg("--metadata")
            .arg("bob-glyph-table=glyphs.lua")
            .current_dir(&scratch)
            .output()
            .expect("pandoc list image");
        assert!(
            image_list_output.status.success(),
            "pandoc list image: {image_list_output:?}"
        );
        let image_list_tex =
            fs::read_to_string(image_list_tex).expect("read list image TeX");
        let image_list_document_start = image_list_tex
            .find("\\begin{document}")
            .expect("image-list document body")
            + "\\begin{document}".len();
        let image_list_document = &image_list_tex[image_list_document_start..];
        let task_start = image_list_document
            .find("\\BobTask{Open}")
            .expect("task row start");
        let task_paragraph = image_list_document[task_start..]
            .split("\n\n")
            .next()
            .expect("task row paragraph");
        assert!(
            task_paragraph.contains("\\phantomsection\\label{task-anchor}")
                && task_paragraph.contains("Task image"),
            "task ID anchor and text stay on the status row: {task_paragraph}"
        );
        let image_begin = image_list_document
            .find("\\BobImageBegin{}")
            .expect("task image begin");
        let image = image_list_document
            .find("\\includegraphics")
            .expect("task AST image");
        let image_end = image_list_document
            .find("\\BobImageEnd{}")
            .expect("task image end");
        assert!(
            task_start < image_begin && image_begin < image && image < image_end,
            "image stays inside its AST wrapper on a task row: {image_list_tex}"
        );
        // Opt-out: bob-return-links:false leaves doc unchanged but still converts.
        let opt_out = scratch.join("optout.md");
        fs::write(&opt_out, "---\nbob-return-links: false\nbob-glyph-table: glyphs.lua\n---\n\n# Hi {#hi}\n\nA [link](#hi).\n")
            .expect("optout");
        let opt_tex = scratch.join("optout.tex");
        let opt_out = std::process::Command::new(&pandoc)
            .arg(&opt_out)
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&opt_tex)
            .arg("--lua-filter")
            .arg(&code_break)
            .arg("--lua-filter")
            .arg(&return_filter)
            .arg("--lua-filter")
            .arg(&note_filter)
            .arg("--include-in-header")
            .arg(&header)
            .arg("--metadata")
            .arg(format!(
                "bob-return-links-report={}",
                scratch.join("report2.json").display()
            ))
            .current_dir(&scratch)
            .output()
            .expect("optout pandoc");
        assert!(opt_out.status.success(), "optout pandoc: {opt_out:?}");
        let opt_tex_text = fs::read_to_string(&opt_tex).expect("optout tex");
        assert!(
            opt_tex_text.contains("\\BobMastheadBegin{}"),
            "masthead with opt-out"
        );
    }

    #[test]
    fn pandoc_keeps_struck_code_and_fallback_glyphs_renderable() {
        let Some(pandoc) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping strike fallback test: pandoc is required");
            return;
        };
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        fs::write(
            scratch.join("glyphs.lua"),
            "return { [0x1F3B2] = true, serif_uncovered = {}, sans_uncovered = {}, mono_uncovered = {}, }\n",
        )
        .expect("glyphs");
        fs::write(scratch.join("note.lua"), NOTE_FILTER).expect("filter");
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/note_snapshot/strike-fallback.projected.md");
        let output_path = scratch.join("strike-fallback.tex");
        let output = std::process::Command::new(&pandoc)
            .arg(&source)
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&output_path)
            .arg("--lua-filter")
            .arg(scratch.join("note.lua"))
            .arg("--metadata")
            .arg("bob-glyph-table=glyphs.lua")
            .current_dir(&scratch)
            .output()
            .expect("run pandoc");
        assert!(output.status.success(), "pandoc failed: {output:?}");
        let tex = fs::read_to_string(output_path).expect("read generated TeX");
        for expected in [
            "\\st{Read the }",
            "\\texttt{models}",
            "\\st{ config",
            "\\BobFallbackBegin{}🎲\\BobFallbackEnd{}",
            "\\st{ safely.}",
        ] {
            assert!(tex.contains(expected), "missing {expected}: {tex}");
        }
    }

    #[test]
    fn renders_contract_with_clean_text_layer_and_metadata() {
        let Some(_) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping real render: pandoc is required");
            return;
        };
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping real render: xelatex is required");
            return;
        }
        if skip_if_missing_note_profile_packages("real render") {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        stage_synthetic_image(&scratch);
        let filters = write_filters_for_render(&scratch);
        let meta = test_meta();
        let outcome = render_note_pdf(
            &contract_projected_md(),
            &scratch,
            &filters,
            &meta,
            Some(temp.path()),
        )
        .expect("real render");
        assert!(outcome.pdf.is_file(), "PDF exists");
        let super::super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
            &outcome.code_catalog
        else {
            panic!("snapshot render should produce a catalog: {outcome:?}");
        };
        assert_eq!(catalog.blocks.len(), 1);
        assert!(catalog.blocks[0].text.contains("println!"));
        assert!(catalog.blocks[0].page.is_some());
        assert_eq!(
            catalog.blocks[0]
                .section
                .as_ref()
                .and_then(|section| section.number.as_deref()),
            None,
            "snapshot routes do not number sections"
        );
        assert!(
            outcome.warnings.is_empty(),
            "zero missing glyphs and no >20pt overfull: {:?}",
            outcome.warnings
        );
        let list_image_scratch = temp.path().join("list-image");
        fs::create_dir_all(&list_image_scratch).expect("list image scratch");
        stage_synthetic_image(&list_image_scratch);
        let list_image_filters = write_filters_for_render(&list_image_scratch);
        let list_image = render_note_pdf(
            "---\nbob-snapshot: true\nbob-kicker: NOTE\nbob-display-title: Image row\nbob-snapshot-line: Snapshot\nbob-footer: Image row\nbob-glyph-table: glyphs.lua\nbob-return-links: false\n---\n\n- []{.st .st-open} Task with ![diagram](assets/quay_crane.png)\n",
            &list_image_scratch,
            &list_image_filters,
            &NoteMeta {
                identity_title: "Image row · 2026-10-16".to_string(),
                source_path: "image_row.md".to_string(),
                kind: "note".to_string(),
                listen_uri: None,
            },
            Some(temp.path()),
        )
        .expect("real render of image in task row");
        assert!(
            list_image.warnings.is_empty(),
            "framed list image has no >20pt overfull: {:?}",
            list_image.warnings
        );
        // Zero Type 3 fonts via lopdf font dictionaries.
        let document = lopdf::Document::load(&outcome.pdf).expect("load PDF");
        for object in document.objects.values() {
            let debug = format!("{object:?}");
            assert!(!debug.contains("Type3"), "no Type 3 fonts: {debug}");
        }
        if std::process::Command::new("pdffonts")
            .arg("--version")
            .output()
            .is_ok()
        {
            let out = std::process::Command::new("pdffonts")
                .arg(&outcome.pdf)
                .output()
                .expect("pdffonts");
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(!text.contains("Type 3"), "pdffonts Type 3: {text}");
        }
        // PDF Info via lopdf trailer (UTF-16BE decoded, like outlines).
        let info_id = document
            .trailer
            .get(b"Info")
            .expect("Info")
            .as_reference()
            .expect("Info ref");
        let info_obj = document.get_object(info_id).expect("Info object");
        let lopdf::Object::Dictionary(info_dict) = info_obj else {
            panic!("Info is not a dictionary: {info_obj:?}");
        };
        let title =
            lopdf::decode_text_string(info_dict.get(b"Title").expect("Title"))
                .expect("decode Title");
        let subject = lopdf::decode_text_string(
            info_dict.get(b"Subject").expect("Subject"),
        )
        .expect("decode Subject");
        assert!(title.contains("Harbor Cranes"), "Title in Info: {title}");
        assert!(
            subject.contains("harbor_cranes.md"),
            "Subject path: {subject}"
        );
        // Bookmarks exist (H1 + appendix).
        let catalog = document.catalog().expect("catalog");
        assert!(catalog.get(b"Outlines").is_ok(), "outlines exist");
        // Obsidian URI annotations exist (via lopdf objects, like the
        // listen-card test, since page streams may be compressed).
        let has_obsidian = document
            .objects
            .values()
            .any(|object| format!("{object:?}").contains("obsidian://"));
        assert!(has_obsidian, "obsidian URIs in annotations");
        // Return-link report: internal #closed link pairs.
        match &outcome.report {
            super::super::super::return_links::ReportOutcome::Report(
                report,
            ) => {
                assert!(report.paired >= 1, "paired return links: {report:?}");
            }
            other => panic!("expected return-link report, got {other:?}"),
        }
        if std::process::Command::new("pdftotext")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("skipping pdftotext checks: pdftotext is required");
            return;
        }
        let text_out = std::process::Command::new("pdftotext")
            .arg("-layout")
            .arg(&outcome.pdf)
            .arg("-")
            .output()
            .expect("pdftotext");
        assert!(text_out.status.success(), "{text_out:?}");
        let text = String::from_utf8_lossy(&text_out.stdout).into_owned();
        let footer_text = std::process::Command::new("mutool")
            .args(["draw", "-F", "text", "-o", "-"])
            .arg(&outcome.pdf)
            .output()
            .expect("mutool text extraction");
        assert!(footer_text.status.success(), "mutool: {footer_text:?}");
        let footer_text =
            String::from_utf8_lossy(&footer_text.stdout).into_owned();
        assert!(
            footer_text.contains("Snapshot-Contract"),
            "display title in footer text layer: {footer_text:?}"
        );
        assert!(
            footer_text.contains("Dec 3, 2026"),
            "human date in footer text layer: {footer_text:?}"
        );
        assert!(
            !footer_text.contains("Source:"),
            "footer is decoupled from the source route: {footer_text:?}"
        );
        assert!(text.contains("Open task"), "task words");
        assert!(text.contains("sched Oct 17"), "chip text");
        let open_task_line = text
            .lines()
            .find(|line| line.contains("Open task"))
            .expect("task text line");
        assert!(
            open_task_line.contains("sched Oct 17"),
            "short task text and chip share one line: {open_task_line}"
        );
        for symbol in ["○", "◉", "◐", "⊘", "✓", "⊗"] {
            assert!(
                !text.contains(symbol),
                "no status symbol {symbol} in text layer"
            );
        }
        assert!(text.contains("office"), "ligature-safe office");
        assert!(text.contains("%") && text.contains("&"), "literal specials");
        assert!(text.contains("@BANK"), "@BANK preserved");
        assert!(text.contains("69,044.29"), "$ amount preserved");
        assert!(text.contains(":shortcode:"), ":shortcode: preserved");
        // Footer 1 / N on first page.
        let footer_out = std::process::Command::new("pdftotext")
            .arg("-layout")
            .arg("-f")
            .arg("1")
            .arg("-l")
            .arg("1")
            .arg(&outcome.pdf)
            .arg("-")
            .output()
            .expect("footer pdftotext");
        let footer = String::from_utf8_lossy(&footer_out.stdout).into_owned();
        assert!(
            footer.contains("1 /") || footer.contains("1/"),
            "footer 1 / N: {footer}"
        );
        // Corpus glyphs and ▸ in metadata/code render without missing glyphs.
        let corpus = "→ · — – • ” “ ’ … ≤ ▸ ¶ á ķ 🎲";
        let corpus_md = format!(
            "---\ntitle: Corpus\nbob-snapshot: true\nbob-kicker: NOTE\nbob-display-title: Corpus ▸ check\nbob-meta:\n  - \"Meta ▸ arrow\"\nbob-stats:\n  - status: open\n    count: 1\nbob-snapshot-line: Snapshot\nbob-footer: Corpus\nbob-glyph-table: glyphs.lua\nbob-return-links: false\n---\n\n# Corpus {{#corpus}}\n\nCorpus line: {corpus}.\n\nInline code `code ▸ mono` and `emoji 🎲 code`.\n"
        );
        let scratch2 = temp.path().join("scratch2");
        fs::create_dir_all(&scratch2).expect("scratch2");
        let filters2 = write_filters_for_render(&scratch2);
        let outcome2 = render_note_pdf(
            &corpus_md,
            &scratch2,
            &filters2,
            &NoteMeta {
                identity_title: "Corpus · 2026-10-16".to_string(),
                source_path: "corpus.md".to_string(),
                kind: "note".to_string(),
                listen_uri: None,
            },
            Some(temp.path()),
        )
        .expect("corpus render");
        assert!(
            outcome2.warnings.is_empty(),
            "corpus warnings: {:?}",
            outcome2.warnings
        );
        let corpus_text_out = std::process::Command::new("pdftotext")
            .arg("-layout")
            .arg(&outcome2.pdf)
            .arg("-")
            .output()
            .expect("corpus pdftotext");
        let corpus_text =
            String::from_utf8_lossy(&corpus_text_out.stdout).into_owned();
        assert!(corpus_text.contains("→"), "corpus arrow in text");
        assert!(corpus_text.contains("▸"), "▸ per-role regression in text");
    }

    #[test]
    fn tall_callouts_and_embeds_break_across_pages_with_all_text_present() {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping framed render: pandoc is required");
            return;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping framed render: xelatex is required");
            return;
        }
        if skip_if_missing_note_profile_packages("framed render") {
            return;
        }

        let callout = (0..120)
            .map(|index| format!("CALLOUTLINE{index:03}"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let embed = (0..120)
            .map(|index| format!("EMBEDLINE{index:03}"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let projected = format!(
            "---\n\
             bob-snapshot: true\n\
             bob-kicker: NOTE\n\
             bob-display-title: Framed content\n\
             bob-snapshot-line: Snapshot\n\
             bob-footer: Framed content\n\
             bob-glyph-table: glyphs.lua\n\
             bob-return-links: false\n\
             ---\n\n\
             # Framed content\n\n\
             :::: {{.callout kind=\"mail\"}}\n\
             ::: {{.callout-title}}\n\
             Mail _sent_ with code [reference](<https://example.test/mail>) [tag]{{.chip}}\n\
             :::\n\n\
             {callout}\n\
             :::: {{.callout kind=\"tip\"}}\n\
             ::: {{.callout-title}}\n\
             Nested _tip_\n\
             :::\n\n\
             NESTED_CALLOUT\n\
             ::::\n\n\
             :::: {{.callout kind=\"projects\"}}\n\
             ::: {{.callout-title}}\n\
             Projects catalog\n\
             :::\n\n\
             CATALOG_CALLOUT\n\
             ::::\n\n\
             ::::\n\n\
             ::: {{.embed source=\"Long embedded note\"}}\n\
             {embed}\n\
             :::\n"
        );
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let filters = write_filters_for_render(&scratch);
        let outcome = render_note_pdf(
            &projected,
            &scratch,
            &filters,
            &NoteMeta {
                identity_title: "Framed content · 2026-12-03".to_string(),
                source_path: "framed.md".to_string(),
                kind: "note".to_string(),
                listen_uri: None,
            },
            Some(temp.path()),
        )
        .expect("render tall framed blocks");
        assert!(
            outcome.warnings.is_empty(),
            "framed blocks should not clip: {:?}",
            outcome.warnings
        );
        let text = std::process::Command::new("pdftotext")
            .args(["-layout"])
            .arg(&outcome.pdf)
            .arg("-")
            .output()
            .expect("extract framed text");
        assert!(text.status.success(), "pdftotext: {text:?}");
        let text = String::from_utf8_lossy(&text.stdout).into_owned();
        for index in 0..120 {
            for marker in ["CALLOUTLINE", "EMBEDLINE"] {
                let expected = format!("{marker}{index:03}");
                assert!(text.contains(&expected), "missing {expected}");
            }
        }
        for marker in [
            "Mail sent",
            "code",
            "reference",
            "tag",
            "Nested tip",
            "NESTED_CALLOUT",
            "Projects catalog",
            "CATALOG_CALLOUT",
        ] {
            assert!(text.contains(marker), "missing {marker}");
        }
        let document = lopdf::Document::load(&outcome.pdf).expect("load PDF");
        assert!(
            document.get_pages().len() >= 6,
            "each framed block should exceed two pages; got {} pages",
            document.get_pages().len()
        );
    }

    #[test]
    fn snapshot_code_blocks_stay_inside_the_text_area() {
        use super::super::super::code_blocks::test_support::{
            assert_code_inside_text_area, TextArea,
        };

        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping snapshot code render: pandoc is required");
            return;
        }
        if std::process::Command::new("pdftotext")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("skipping snapshot code render: pdftotext is required");
            return;
        }
        if skip_if_missing_note_profile_packages("snapshot code render") {
            return;
        }

        let tokens = |prefix: &str, count: usize, separator: &str| {
            (0..count)
                .map(|index| format!("{prefix}{index:04}"))
                .collect::<Vec<_>>()
                .join(separator)
        };
        let wrapped = tokens("wrap", 600, " ");
        let quoted = tokens("quote", 120, "\n");
        let projected = format!(
            "---\nbob-snapshot: true\nbob-kicker: NOTE\nbob-display-title: Code\nbob-snapshot-line: Snapshot\nbob-footer: Code\nbob-glyph-table: glyphs.lua\nbob-return-links: false\n---\n\n# Code\n\n```\n{wrapped}\n```\n\n::: {{.quote}}\nA plain quote.\n\n```text\n{quoted}\n```\n:::\n\nEnd.\n"
        );
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let filters = write_filters_for_render(&scratch);
        let outcome = render_note_pdf(
            &projected,
            &scratch,
            &filters,
            &NoteMeta {
                identity_title: "Code · 2026-12-12".to_string(),
                source_path: "code.md".to_string(),
                kind: "note".to_string(),
                listen_uri: None,
            },
            Some(temp.path()),
        )
        .expect("render snapshot code blocks");
        assert!(
            outcome.warnings.is_empty(),
            "code blocks neither clip nor overflow: {:?}",
            outcome.warnings
        );
        // The snapshot geometry: 0.9in top, 1in bottom, 1.1in sides.
        assert_code_inside_text_area(
            &outcome.pdf,
            TextArea {
                left: 1.1 * 72.0,
                right: 612.0 - 1.1 * 72.0,
                top: 0.9 * 72.0,
                bottom: 792.0 - 72.0,
            },
            &[
                ("line taller than a page", &wrapped),
                ("120-line fence in a quote", &quoted),
            ],
        );
    }

    #[test]
    fn tall_photo_is_capped_before_the_page_clip_tripwire() {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping tall image render: pandoc is required");
            return;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping tall image render: xelatex is required");
            return;
        }
        if skip_if_missing_note_profile_packages("tall image render") {
            return;
        }

        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        stage_tall_image(&scratch);
        let filters = write_filters_for_render(&scratch);
        let projected = "---\nbob-snapshot: true\nbob-kicker: NOTE\nbob-display-title: Tall image\nbob-snapshot-line: Snapshot\nbob-footer: Tall image · Dec 3, 2026\nbob-glyph-table: glyphs.lua\nbob-return-links: false\n---\n\n# Tall image\n\n![tall image](assets/tall.png)\n";
        let outcome = render_note_pdf(
            projected,
            &scratch,
            &filters,
            &NoteMeta {
                identity_title: "Tall image · 2026-12-03".to_string(),
                source_path: "tall_image.md".to_string(),
                kind: "note".to_string(),
                listen_uri: None,
            },
            Some(temp.path()),
        )
        .expect("render tall image");
        assert!(
            outcome.warnings.is_empty(),
            "tall image is bounded including its frame: {:?}",
            outcome.warnings
        );
        assert!(outcome.pdf.is_file());
    }

    #[test]
    fn clipped_page_refuses_snapshot_with_plain_markdown_hint() {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping clip render: pandoc is required");
            return;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping clip render: xelatex is required");
            return;
        }
        if skip_if_missing_note_profile_packages("clip render") {
            return;
        }

        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let filters = write_filters_for_render(&scratch);
        let projected = "---\nbob-snapshot: true\nbob-kicker: NOTE\nbob-display-title: Clipped page\nbob-snapshot-line: Snapshot\nbob-footer: Clipped page\nbob-glyph-table: glyphs.lua\nbob-return-links: false\n---\n\n# Clipped page\n\n```{=latex}\n\\rule{1pt}{900pt}\n```\n";
        let error = render_note_pdf(
            projected,
            &scratch,
            &filters,
            &NoteMeta {
                identity_title: "Clipped page · 2026-12-03".to_string(),
                source_path: "clipped.md".to_string(),
                kind: "note".to_string(),
                listen_uri: None,
            },
            Some(temp.path()),
        )
        .expect_err("a tall unbreakable page box must refuse");
        let message = error.to_string();
        assert!(message.contains("clipped page content"), "{message}");
        assert!(message.contains("-M/--plain"), "{message}");
    }

    #[test]
    fn navigation_shows_page_numbers_only_above_eight_pages() {
        let Some(_) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping nav test: pandoc is required");
            return;
        };
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping nav test: xelatex is required");
            return;
        }
        if std::process::Command::new("pdftotext")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("skipping nav test: pdftotext is required");
            return;
        }
        if skip_if_missing_note_profile_packages("nav render") {
            return;
        }
        // Short doc: two H1 sections, one wrapped task with children.
        let short_md = "---\ntitle: Short\nbob-snapshot: true\nbob-kicker: NOTE\nbob-display-title: Short doc\nbob-snapshot-line: Snapshot\nbob-footer: Short\nbob-glyph-table: glyphs.lua\nbob-return-links: false\n---\n\n# Alpha {#alpha}\n\nA short paragraph.\n\n# Beta {#beta}\n\n- []{.st .st-open} []{#t-wrap} A wrapped task with children that spans lines and keeps its first child nearby\n  - child one with a [link](https://example.com)\n  - child two with `code` and *emphasis*\n".to_string();
        // Long doc: same plus enough filler H1 sections to exceed eight pages.
        let mut long_md = short_md.clone();
        for i in 3..=14 {
            long_md.push_str(&format!("\n# Section {i} {{#sec{i}}}\n\n"));
            for _ in 0..30 {
                long_md.push_str("Filler paragraph pads the document so return pills span several pages and page labels vary across the eight-page navigation threshold. ");
            }
            long_md.push('\n');
        }
        for (name, md, expect_pages) in
            [("short", short_md, false), ("long", long_md, true)]
        {
            let temp = tempfile::tempdir().expect("tempdir");
            let scratch = temp.path().join("scratch");
            fs::create_dir_all(&scratch).expect("scratch");
            let filters = write_filters_for_render(&scratch);
            let outcome = render_note_pdf(
                &md,
                &scratch,
                &filters,
                &NoteMeta {
                    identity_title: format!("Nav {name} · 2026-10-16"),
                    source_path: format!("nav_{name}.md"),
                    kind: "note".to_string(),
                    listen_uri: None,
                },
                Some(temp.path()),
            )
            .expect("nav render");
            assert!(
                outcome.warnings.is_empty(),
                "nav {name} warnings: {:?}",
                outcome.warnings
            );
            let text_out = std::process::Command::new("pdftotext")
                .arg("-layout")
                .arg("-f")
                .arg("1")
                .arg("-l")
                .arg("1")
                .arg(&outcome.pdf)
                .arg("-")
                .output()
                .expect("nav pdftotext");
            let first_page =
                String::from_utf8_lossy(&text_out.stdout).into_owned();
            assert!(
                first_page.contains("In this note"),
                "nav present ({name})"
            );
            assert!(first_page.contains("Alpha"), "nav Alpha ({name})");
            if expect_pages {
                assert!(
                    first_page.contains("p."),
                    "long nav shows page numbers ({name}): {first_page}"
                );
            } else {
                assert!(
                    !first_page.contains("p. "),
                    "short nav hides page numbers ({name}): {first_page}"
                );
            }
            // Wrapped task with children survives on the short doc.
            if !expect_pages {
                let full_out = std::process::Command::new("pdftotext")
                    .arg("-layout")
                    .arg(&outcome.pdf)
                    .arg("-")
                    .output()
                    .expect("full pdftotext");
                let full =
                    String::from_utf8_lossy(&full_out.stdout).into_owned();
                assert!(full.contains("wrapped task"), "wrapped task ({name})");
                assert!(full.contains("child one"), "task child ({name})");
            }
        }
    }

    const MERMAID_FLOW: &str = "flowchart LR\n  A --> B\n";

    fn mermaid_projected() -> String {
        format!(
            "---\n\
             bob-snapshot: true\n\
             bob-kicker: NOTE\n\
             bob-display-title: Diagrams\n\
             bob-snapshot-line: Snapshot\n\
             bob-footer: Diagrams\n\
             bob-glyph-table: glyphs.lua\n\
             bob-return-links: false\n\
             ---\n\n\
             ``` {{#fig-flow .mermaid}}\n{MERMAID_FLOW}```\n"
        )
    }

    fn pdf_haystack(path: &Path) -> String {
        // Callers gate on `skip_real_diagram_render`, which requires
        // pdftotext. There is no raw-bytes fallback: searching compressed
        // PDF bytes for visible text is not a valid extraction and lets
        // negative assertions pass falsely.
        let output = std::process::Command::new("pdftotext")
            .arg("-layout")
            .arg(path)
            .arg("-")
            .output()
            .expect("pdftotext is required for PDF text assertions");
        assert!(
            output.status.success(),
            "pdftotext failed on {}: {output:?}",
            path.display()
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn skip_real_diagram_render(test_name: &str) -> bool {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping {test_name}: pandoc/xelatex is required");
            return true;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping {test_name}: pandoc/xelatex is required");
            return true;
        }
        if std::process::Command::new("pdftotext")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("skipping {test_name}: pdftotext is required");
            return true;
        }
        skip_if_missing_note_profile_packages(test_name)
    }

    fn filters_with_diagrams(
        dir: &Path,
        results: &Path,
    ) -> super::super::super::create::RenderFilters {
        let mut filters = write_filters_for_render(dir);
        let swap = dir.join("diagrams.lua");
        fs::write(&swap, super::super::super::diagrams::SWAP_FILTER)
            .expect("write swap");
        filters.diagrams = Some(super::super::super::diagrams::DiagramFilter {
            filter: swap,
            results: results.to_path_buf(),
        });
        filters
    }

    fn collected_snapshot_id(source: &Path, workdir: &Path) -> String {
        let pandoc = super::super::super::create::pandoc_command()
            .expect("pandoc checked above");
        let blocks = super::super::super::diagrams::collect(
            &pandoc,
            source,
            super::super::super::diagrams::DiagramReader::Snapshot,
            workdir,
        )
        .expect("collect");
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        blocks[0].id.clone()
    }

    #[test]
    fn diagrams_swap_snapshot_centers_image_and_drops_source() {
        if skip_real_diagram_render("diagrams snapshot swap") {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let source = temp.path().join("doc.md");
        fs::write(&source, mermaid_projected()).expect("write source");
        let id = collected_snapshot_id(&source, &temp.path().join("collect"));
        let pdf = scratch.join("fig.pdf");
        super::super::super::diagrams::write_one_page_pdf(&pdf);
        let results_path = scratch.join("results.json");
        let mut diagrams = std::collections::BTreeMap::new();
        diagrams.insert(
            id,
            super::super::super::diagrams::DiagramOutcome::Pdf {
                pdf: pdf.display().to_string(),
            },
        );
        super::super::super::diagrams::write_results(
            &results_path,
            &super::super::super::diagrams::DiagramResults {
                diagrams,
                fallback_error: None,
            },
        )
        .expect("write results");
        let filters = filters_with_diagrams(&scratch, &results_path);
        let outcome = render_note_pdf(
            &mermaid_projected(),
            &scratch,
            &filters,
            &test_meta(),
            Some(temp.path()),
        )
        .expect("snapshot swap render");
        let text = pdf_haystack(&outcome.pdf);
        assert!(!text.contains("flowchart LR"), "source gone: {text}");
        assert!(!text.contains("Figure 1"), "no implicit caption: {text}");
        let tex = fs::read_to_string(scratch.join("note.tex"))
            .expect("read generated TeX");
        assert!(
            tex.contains("\\begin{center}"),
            "snapshot image is centered: {tex}"
        );
    }

    #[test]
    fn diagrams_swap_snapshot_error_keeps_note_and_source() {
        if skip_real_diagram_render("diagrams snapshot error") {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let source = temp.path().join("doc.md");
        fs::write(&source, mermaid_projected()).expect("write source");
        let id = collected_snapshot_id(&source, &temp.path().join("collect"));
        let results_path = scratch.join("results.json");
        let mut diagrams = std::collections::BTreeMap::new();
        diagrams.insert(
            id,
            super::super::super::diagrams::DiagramOutcome::Error {
                error: "Parse error on line 4: bad".to_string(),
            },
        );
        super::super::super::diagrams::write_results(
            &results_path,
            &super::super::super::diagrams::DiagramResults {
                diagrams,
                fallback_error: None,
            },
        )
        .expect("write results");
        let filters = filters_with_diagrams(&scratch, &results_path);
        let outcome = render_note_pdf(
            &mermaid_projected(),
            &scratch,
            &filters,
            &test_meta(),
            Some(temp.path()),
        )
        .expect("snapshot error render");
        let text = pdf_haystack(&outcome.pdf);
        assert!(
            text.contains(
                "Mermaid diagram not rendered: Parse error on line 4"
            ),
            "{text}"
        );
        assert!(text.contains("flowchart LR"), "source kept: {text}");
    }

    #[test]
    fn diagrams_filter_runs_first_on_snapshot_route() {
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let bin = temp.path().join("bin");
        fs::create_dir_all(&bin).expect("bin");
        let calls = temp.path().join("calls.log");
        let fake_pandoc = bin.join("fake-pandoc");
        write_executable(
            &fake_pandoc,
            &format!(
                "#!/bin/sh\nfor a in \"$@\"; do echo \"PANDOC-ARG:$a\" >> \"{}\"; done\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do if [ \"$prev\" = \"-o\" ]; then out=\"$a\"; fi; prev=\"$a\"; done\nprintf '\\\\documentclass{{article}}\\\\begin{{document}}Hi\\\\end{{document}}\\n' > \"$out\"\nexit 0\n",
                calls.display()
            ),
        );
        let fake_xelatex = bin.join("fake-xelatex");
        write_executable(
            &fake_xelatex,
            "#!/bin/sh\nprintf 'fake log\\n' > note.log\nprintf 'fake pdf' > note.pdf\nexit 0\n",
        );
        let mut filters = test_filters(temp.path());
        let swap = temp.path().join("diagrams.lua");
        fs::write(&swap, "-- swap").expect("write swap");
        let results = temp.path().join("results.json");
        fs::write(&results, "{}").expect("write results");
        filters.diagrams = Some(super::super::super::diagrams::DiagramFilter {
            filter: swap,
            results,
        });
        let _guard = crate::native::env::TestEnvGuard::set(&[
            ("BOB_PANDOC_COMMAND", Some(fake_pandoc.as_os_str())),
            ("BOB_XELATEX_COMMAND", Some(fake_xelatex.as_os_str())),
        ]);
        render_note_pdf("# Hi\n", &scratch, &filters, &test_meta(), None)
            .expect("fake render");
        let log = fs::read_to_string(&calls).expect("calls log");
        let tables = log.find("table-layout.lua").expect("table-layout filter");
        let catalog = log.find("code-catalog.lua").expect("catalog filter");
        let diagrams = log.find("diagrams.lua").expect("diagrams filter");
        let cb = log.find("code-break.lua").expect("code-break");
        let rl = log.find("return-links.lua").expect("return-links");
        let report = log
            .find("code-catalog-report.lua")
            .expect("catalog report filter");
        assert!(
            tables < catalog
                && catalog < diagrams
                && diagrams < cb
                && cb < rl
                && rl < report,
            "table layout first, catalog before diagrams and report last: {log}"
        );
        assert!(
            log.contains("bob-diagrams-results="),
            "results metadata: {log}"
        );
    }

    #[test]
    fn snapshot_diagram_text_box_matches_note_geometry() {
        assert!((SNAPSHOT_DIAGRAM_TEXT_WIDTH_PT - 453.6).abs() < 1e-9);
        assert!((SNAPSHOT_DIAGRAM_TEXT_HEIGHT_PT - 655.2).abs() < 1e-9);
    }

    const TALL_SNAPSHOT_FLOW: &str = "flowchart TB\n  A --> B\n  B --> C\n";

    fn tall_snapshot_projected() -> String {
        format!(
            "---\n\
             bob-snapshot: true\n\
             bob-kicker: NOTE\n\
             bob-display-title: Tall diagram\n\
             bob-snapshot-line: Snapshot\n\
             bob-footer: Tall diagram\n\
             bob-glyph-table: glyphs.lua\n\
             ---\n\n\
             # Tall exercise\n\n\
             A [model](#data-model-and-ownership) opens the exercise.\n\n\
             ### Data model and ownership\n\n\
             ``` {{#fig-tall .mermaid}}\n{TALL_SNAPSHOT_FLOW}```\n\n\
             Caption paragraph that follows the diagram.\n"
        )
    }

    fn snapshot_page_text(pdf: &Path, page: u32) -> String {
        let output = std::process::Command::new("pdftotext")
            .arg("-layout")
            .arg("-f")
            .arg(page.to_string())
            .arg("-l")
            .arg(page.to_string())
            .arg(pdf)
            .arg("-")
            .output()
            .expect("run pdftotext");
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn snapshot_body_empty(text: &str) -> bool {
        let footer_words = ["Tall", "diagram"];
        let kept: Vec<&str> = text
            .split_whitespace()
            .filter(|token| {
                if token.chars().all(|c| c.is_ascii_digit()) {
                    return false;
                }
                if *token == "/" || *token == "·" {
                    return false;
                }
                if footer_words.contains(token) {
                    return false;
                }
                true
            })
            .collect();
        kept.join(" ").trim().is_empty()
    }

    #[test]
    fn tall_snapshot_diagram_shares_page_with_heading_without_vbox_overflow() {
        if skip_real_diagram_render("tall snapshot fit") {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let projected = tall_snapshot_projected();
        let source = temp.path().join("doc.md");
        fs::write(&source, &projected).expect("write source");
        let id = collected_snapshot_id(&source, &temp.path().join("collect"));
        let pdf = scratch.join("fig.pdf");
        super::super::super::diagrams::write_sized_pdf(&pdf, 514.5, 714.75);
        let results_path = scratch.join("results.json");
        let mut diagrams = std::collections::BTreeMap::new();
        diagrams.insert(
            id,
            super::super::super::diagrams::DiagramOutcome::Pdf {
                pdf: pdf.display().to_string(),
            },
        );
        super::super::super::diagrams::write_results(
            &results_path,
            &super::super::super::diagrams::DiagramResults {
                diagrams,
                fallback_error: None,
            },
        )
        .expect("write results");
        let filters = filters_with_diagrams(&scratch, &results_path);
        let outcome = render_note_pdf(
            &projected,
            &scratch,
            &filters,
            &test_meta(),
            Some(temp.path()),
        )
        .expect("tall snapshot render");
        let tex = fs::read_to_string(scratch.join("note.tex"))
            .expect("read note.tex");
        assert!(tex.contains("\\BobFitBegin{}"), "fit wrapper: {tex}");
        assert!(tex.contains("\\BobImageBegin{}"), "frame wrapper: {tex}");
        assert!(tex.contains("\\begin{center}"), "centered: {tex}");
        let log = fs::read_to_string(scratch.join("note.log"))
            .expect("read note.log");
        assert!(
            !log.contains("Overfull \\vbox"),
            "no vertical overflow: {}",
            log.lines()
                .filter(|l| l.contains("Overfull"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let document =
            lopdf::Document::load(&outcome.pdf).expect("load snapshot PDF");
        let pages = document.get_pages().len() as u32;
        for page in 1..=pages {
            let text = snapshot_page_text(&outcome.pdf, page);
            assert!(
                !snapshot_body_empty(&text),
                "page {page} must not be body-empty: {text:?}"
            );
        }
        let mut heading_page = 0;
        let mut top_page = 0;
        for page in 1..=pages {
            let text = snapshot_page_text(&outcome.pdf, page);
            if text.contains("Data model") {
                heading_page = page;
            }
            if text.contains("diagramtop") {
                top_page = page;
            }
        }
        assert_ne!(heading_page, 0, "heading must render");
        assert_ne!(top_page, 0, "diagramtop must render");
        assert_eq!(
            heading_page, top_page,
            "heading and diagramtop share a page"
        );
    }

    const SNAPSHOT_TABLE_PROSE: &str =
        "one two three four five six seven eight nine ten eleven twelve";

    fn snapshot_table_projected(frontmatter_extra: &str) -> String {
        format!(
            "---\n\
             bob-snapshot: true\n\
             bob-kicker: NOTE\n\
             bob-display-title: Tables\n\
             bob-snapshot-line: Snapshot\n\
             bob-footer: Tables\n\
             bob-glyph-table: glyphs.lua\n\
             {frontmatter_extra}\
             ---\n\n\
             # Tables\n\n\
             A [return](#tables) target stays.\n\n\
             | Name | Notes |\n\
             |---|---|\n\
             | Harbor | {prose} with a [return](#tables) link |\n\
             | Crane | {prose} with a [site](https://example.com/crane) link |\n\n\
             | A | B |\n\
             |---|---|\n\
             | 1 | 2 |\n\
             | 3 | 4 |\n",
            frontmatter_extra = frontmatter_extra,
            prose = SNAPSHOT_TABLE_PROSE
        )
    }

    // The outcome holds parsed reports plus scratch paths, and the kept
    // TeX is returned as an owned string, so the tempdir can drop while
    // the caller keeps asserting.
    fn render_snapshot_tables(
        frontmatter_extra: &str,
    ) -> (RenderOutcome, String) {
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let filters = write_filters_for_render(&scratch);
        let outcome = render_note_pdf(
            &snapshot_table_projected(frontmatter_extra),
            &scratch,
            &filters,
            &test_meta(),
            Some(temp.path()),
        )
        .expect("snapshot tables render");
        let tex = fs::read_to_string(scratch.join("note.tex"))
            .expect("read note.tex");
        (outcome, tex)
    }

    #[test]
    fn table_layout_records_prose_tables_on_snapshot_route() {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping snapshot tables: pandoc is required");
            return;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping snapshot tables: xelatex is required");
            return;
        }
        if skip_if_missing_note_profile_packages("snapshot tables") {
            return;
        }
        let (outcome, tex) = render_snapshot_tables("");
        assert!(
            tex.contains("\\begin{BobTableRecords}"),
            "prose table becomes records on the snapshot chain"
        );
        assert_eq!(
            tex.matches("\\begin{longtable}").count(),
            1,
            "only the data table stays a longtable"
        );
        match &outcome.table_layout {
            super::super::super::table_layout::ReportOutcome::Report(
                report,
            ) => {
                assert_eq!(report.tables, 2);
                assert_eq!(report.records, 1);
                assert_eq!(report.grids, 1);
                assert_eq!(
                    super::super::super::table_layout::tables_line(report),
                    Some("tables: 1 record · 1 grid".to_string())
                );
            }
            other => panic!("expected table-layout report, got {other:?}"),
        }
        match &outcome.report {
            super::super::super::return_links::ReportOutcome::Report(
                report,
            ) => {
                assert!(
                    report.paired >= 1,
                    "the # link in the prose cell still pairs: {report:?}"
                );
            }
            other => panic!("expected return-link report, got {other:?}"),
        }
        let super::super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
            &outcome.code_catalog
        else {
            panic!(
                "snapshot render should produce a catalog: {:?}",
                outcome.code_catalog
            );
        };
        let links = catalog.links.as_deref().expect("links recorded");
        let crane: Vec<_> = links
            .iter()
            .filter(|link| link.url == "https://example.com/crane")
            .collect();
        assert_eq!(crane.len(), 1, "prose-cell URI link recorded");
        assert!(
            crane[0].page.is_some(),
            "prose-cell URI link lands with a page: {:?}",
            crane[0]
        );

        let (grid_outcome, grid_tex) =
            render_snapshot_tables("bob-tables: grid\n");
        assert!(
            !grid_tex.contains("\\begin{BobTableRecords}"),
            "frontmatter grid keeps the prose table a grid"
        );
        assert_eq!(
            grid_tex.matches("\\begin{longtable}").count(),
            2,
            "both tables stay longtables"
        );
        match &grid_outcome.table_layout {
            super::super::super::table_layout::ReportOutcome::Report(
                report,
            ) => {
                assert_eq!(report.records, 0);
                assert_eq!(report.grids, 2);
            }
            other => panic!("expected table-layout report, got {other:?}"),
        }
    }

    fn album_contract_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/note_snapshot/album-contract.projected.md")
    }

    fn album_record_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/note_snapshot/album-record.projected.md")
    }

    fn album_synthetic_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/note_snapshot/album-synthetic.projected.md")
    }

    fn album_fixture_ids(path: &Path) -> (Vec<String>, Vec<String>) {
        let text = fs::read_to_string(path).expect("read album fixture");
        let mut groups = Vec::new();
        let mut records = Vec::new();
        for line in text.lines() {
            let mut rest = line;
            while let Some(start) = rest.find("{#") {
                rest = &rest[start + 2..];
                let Some(end) = rest.find([' ', '}', '\t']) else {
                    break;
                };
                let id = &rest[..end];
                if id.starts_with("grp-") && !groups.contains(&id.to_string()) {
                    groups.push(id.to_string());
                } else if id.starts_with("rec-")
                    && !records.contains(&id.to_string())
                {
                    // Strip any --suffix (body anchors live in micro spans,
                    // not record headings).
                    if !id.contains("--") {
                        records.push(id.to_string());
                    }
                }
                rest = &rest[end..];
            }
        }
        groups.sort();
        records.sort();
        (groups, records)
    }

    fn album_record_titles(path: &Path) -> Vec<String> {
        let text = fs::read_to_string(path).expect("read album fixture");
        let mut titles = Vec::new();
        for line in text.lines() {
            // Contents entries: `- [Title](#id)`.
            let trimmed = line.trim_start();
            if !(trimmed.starts_with("- [") || trimmed.starts_with("* [")) {
                continue;
            }
            let Some(open) = trimmed.find('[') else {
                continue;
            };
            let Some(close) = trimmed[open..].find("](#") else {
                continue;
            };
            let title = trimmed[open + 1..open + close].to_string();
            // Unescape CommonMark punctuation (`\<` -> `<`, etc.).
            let mut plain = String::new();
            let mut chars = title.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '\\'
                    && chars.peek().is_some_and(|n| n.is_ascii_punctuation())
                {
                    plain.push(chars.next().expect("escaped punct"));
                } else {
                    plain.push(c);
                }
            }
            titles.push(plain);
        }
        titles
    }

    #[test]
    fn album_contract_tex_uses_album_profile() {
        let Some(pandoc) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping album AST test: pandoc is required");
            return;
        };
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        fs::write(scratch.join("glyphs.lua"), "return {}\n").expect("glyphs");
        fs::write(scratch.join("note.lua"), NOTE_FILTER).expect("filter");
        fs::write(scratch.join("note-profile.tex"), NOTE_HEADER)
            .expect("header");
        let out = scratch.join("album.tex");
        let output = std::process::Command::new(&pandoc)
            .arg(album_contract_path())
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&out)
            .arg("--lua-filter")
            .arg(scratch.join("note.lua"))
            .arg("--include-in-header")
            .arg(scratch.join("note-profile.tex"))
            .arg("--metadata")
            .arg("bob-glyph-table=glyphs.lua")
            .current_dir(&scratch)
            .output()
            .expect("run pandoc");
        assert!(output.status.success(), "pandoc failed: {output:?}");
        let tex = fs::read_to_string(&out).expect("read album TeX");
        // Album switch at document start, no H1 nav line.
        assert!(tex.contains("\\BobAlbumMode{}"), "album mode");
        assert!(
            !tex.contains("\\BobNavBegin{}"),
            "album suppresses the H1 nav line"
        );
        for marker in [
            "\\begin{BobContents}",
            "\\BobContentsKicker{}",
            "\\begin{multicols}{2}",
            "\\BobContentsPage{bobalbum",
            "\\BobContentsEmptyBegin{}",
            "\\BobGroupKickerBegin{}",
            "\\BobSubgroupBegin{}",
            "\\BobRecordMetaBegin{}",
            "\\BobLabelBegin{}",
            "\\begin{BobRuled}",
            "\\BobFieldBegin{}",
            "\\BobMissingBegin{}",
            "\\BobMicroBegin{}",
            "\\BobRecordStyle{2}{full}",
            "\\BobRecordStyle{2}{row}",
            "\\BobGroupStyle{1}{0}",
            "\\BobAlbumHairline{}",
            "~\\BobArrowBegin{}",
        ] {
            assert!(tex.contains(marker), "missing {marker}");
        }
        // Exactly one album switch, style switches only on change.
        assert_eq!(tex.matches("\\BobAlbumMode{}").count(), 1);
        assert!(!tex.contains("\\pdfbookmark"), "no raw pdfbookmark text");
        // Safe labels for every group and record heading.
        let (groups, records) = album_fixture_ids(&album_contract_path());
        assert_eq!(groups.len(), 4, "four groups: {groups:?}");
        assert_eq!(records.len(), 40, "forty records: {records:?}");
        for (index, _) in groups.iter().chain(records.iter()).enumerate() {
            let safe = format!("bobalbum{}", index + 1);
            assert!(
                tex.contains(&format!("\\label{{{safe}}}")),
                "safe label {safe}"
            );
        }
    }

    #[test]
    fn omitted_without_stats_prints_and_combined_notes_are_stable() {
        let Some(pandoc) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping omitted AST test: pandoc is required");
            return;
        };
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        fs::write(scratch.join("glyphs.lua"), "return {}\n").expect("glyphs");
        fs::write(scratch.join("note.lua"), NOTE_FILTER).expect("filter");
        fs::write(scratch.join("note-profile.tex"), NOTE_HEADER)
            .expect("header");
        let render = |name: &str, frontmatter: &str| -> String {
            let input = scratch.join(format!("{name}.projected.md"));
            fs::write(
                &input,
                format!("{frontmatter}\n# Body {{#body}}\n\nBody text.\n"),
            )
            .expect("write fixture");
            let out = scratch.join(format!("{name}.tex"));
            let output = std::process::Command::new(&pandoc)
                .arg(&input)
                .arg("-f")
                .arg(SNAPSHOT_PANDOC_READER)
                .arg("-t")
                .arg("latex")
                .arg("-s")
                .arg("-o")
                .arg(&out)
                .arg("--lua-filter")
                .arg(scratch.join("note.lua"))
                .arg("--include-in-header")
                .arg(scratch.join("note-profile.tex"))
                .arg("--metadata")
                .arg("bob-glyph-table=glyphs.lua")
                .current_dir(&scratch)
                .output()
                .expect("run pandoc");
            assert!(output.status.success(), "pandoc failed: {output:?}");
            fs::read_to_string(&out).expect("read TeX")
        };
        let edition_frontmatter = concat!(
            "---\n",
            "title: Album · 2026-12-03\n",
            "bob-snapshot: true\n",
            "bob-kicker: ALBUM · FOOD\n",
            "bob-display-title: Album\n",
            "bob-meta:\n- 1 zettel\n",
            "bob-stats: []\n",
            "bob-omitted: '1 legacy Source sections (-C restores)'\n",
            "bob-snapshot-line: Snapshot of Album · eat · Dec 3, 2026\n",
            "bob-footer: Album · Dec 3, 2026\n",
            "bob-glyph-table: glyphs.lua\n",
            "bob-return-links: true\n",
            "bob-kind: album\n",
            "---\n",
        );
        let edition_tex = render("edition-omitted", edition_frontmatter);
        let stats_at = edition_tex
            .find("\\BobStatsBegin{}")
            .expect("omitted stats block");
        let omitted_at = edition_tex[stats_at..]
            .find("legacy Source sections")
            .expect("omitted text");
        let end_at = edition_tex[stats_at..]
            .find("\\BobStatsEnd{}")
            .expect("stats end");
        assert!(
            omitted_at < end_at,
            "omitted text prints inside the stats block:\n{edition_tex}"
        );
        assert!(
            !edition_tex.contains("\\BobStOpen{}"),
            "no status glyph without stats:\n{edition_tex}"
        );
        let bare_tex = render(
            "edition-bare",
            &edition_frontmatter.replace(
                "bob-omitted: '1 legacy Source sections (-C restores)'\n",
                "",
            ),
        );
        assert!(
            !bare_tex.contains("\\BobStatsBegin{}"),
            "empty stats without omitted print no block:\n{bare_tex}"
        );
        let note_tex = render(
            "note-combined",
            concat!(
                "---\n",
                "title: Note · 2026-12-03\n",
                "bob-snapshot: true\n",
                "bob-kicker: NOTE\n",
                "bob-display-title: Note\n",
                "bob-stats:\n- status: open\n  count: 2\n",
                "bob-omitted: '8 closed not shown'\n",
                "bob-snapshot-line: Snapshot\n",
                "bob-footer: Note\n",
                "bob-glyph-table: glyphs.lua\n",
                "bob-return-links: true\n",
                "---\n",
            ),
        );
        let note_stats_at = note_tex
            .find("\\BobStatsBegin{}")
            .expect("combined stats block");
        let glyph_at = note_tex[note_stats_at..]
            .find("\\BobStOpen{}")
            .expect("status glyph");
        let note_omitted_at = note_tex[note_stats_at..]
            .find("8 closed not shown")
            .expect("combined omitted text");
        assert!(
            glyph_at < note_omitted_at,
            "stats keep leading the combined block:\n{note_tex}"
        );
    }

    #[test]
    fn bob_contents_definition_keeps_shrinkable_paragraph_gaps() {
        assert!(
            NOTE_HEADER.contains(
                r"\newenvironment{BobContents}{\par\vspace{4pt}\begin{multicols}{2}\raggedcolumns\setlength{\parskip}{5pt minus 1.5pt}}"
            ),
            "BobContents keeps natural spacing and enough shrink to absorb balancing overflow"
        );
    }

    #[test]
    fn nested_group_opener_never_runin_and_level_three_records_restyle() {
        let Some(pandoc) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping nested album AST test: pandoc is required");
            return;
        };
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        fs::write(scratch.join("glyphs.lua"), "return {}\n").expect("glyphs");
        fs::write(scratch.join("note.lua"), NOTE_FILTER).expect("filter");
        fs::write(scratch.join("note-profile.tex"), NOTE_HEADER)
            .expect("header");
        let projected = concat!(
            "---\n",
            "title: Nested · 2026-12-03\n",
            "bob-snapshot: true\n",
            "bob-kicker: ALBUM · AREA\n",
            "bob-display-title: Nested\n",
            "bob-meta:\n- 2 zettels\n",
            "bob-stats: []\n",
            "bob-snapshot-line: Snapshot of Nested · nested · Dec 3, 2026\n",
            "bob-footer: Nested · Dec 3, 2026\n",
            "bob-glyph-table: glyphs.lua\n",
            "bob-return-links: true\n",
            "bob-kind: album\n",
            "---\n\n",
            "# Parent {#grp-parent .bob-group depth=\"0\" kicker=\"Section 1 of 1 · 2 zettels\"}\n\n",
            "## Row {#rec-row .bob-record .bob-row}\n\n",
            "::: {.bob-record-meta}\nRow meta\n:::\n\n",
            "## Child {#grp-child .bob-group depth=\"1\" kicker=\"Parent › 1 of 1 · 1 zettels\"}\n\n",
            "### Nested Record {#rec-nested .bob-record}\n\n",
            "::: {.bob-record-meta}\nNested meta\n:::\n",
        );
        let input = scratch.join("nested.projected.md");
        fs::write(&input, projected).expect("write nested fixture");
        let out = scratch.join("nested.tex");
        let output = std::process::Command::new(&pandoc)
            .arg(&input)
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&out)
            .arg("--lua-filter")
            .arg(scratch.join("note.lua"))
            .arg("--include-in-header")
            .arg(scratch.join("note-profile.tex"))
            .arg("--metadata")
            .arg("bob-glyph-table=glyphs.lua")
            .current_dir(&scratch)
            .output()
            .expect("run pandoc");
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("alerts is not supported") {
                eprintln!(
                    "skipping nested album AST test: pandoc >= 3.1.11 is required"
                );
                return;
            }
            panic!("pandoc failed: {output:?}");
        }
        let tex = fs::read_to_string(&out).expect("read nested TeX");
        assert!(
            tex.contains("\\BobGroupStyle{2}{1}"),
            "nested group restyles its heading level:\n{tex}"
        );
        let child_at = tex
            .find("\\BobGroupStyle{2}{1}")
            .expect("nested group style");
        let after_child = &tex[child_at..];
        let runin_before_record = after_child
            .find("\\BobRecordStyle{3}{full}")
            .map(|end| after_child[..end].contains("[runin]"))
            .unwrap_or(true);
        assert!(
            !runin_before_record,
            "nested group opener must not inherit [runin] from the preceding row:\n{after_child}"
        );
        assert!(
            tex.contains("\\BobRecordStyle{3}{full}"),
            "level-3 records get \\BobRecordStyle:\n{tex}"
        );
        assert!(
            tex.contains("\\hypersetup{bookmarksdepth=5}"),
            "album mode raises bookmark depth:\n{tex}"
        );
    }

    #[test]
    fn described_print_wrappers_render_rule_lede_abstracts_and_key() {
        let Some(pandoc) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping described print AST test: pandoc is required");
            return;
        };
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        fs::write(scratch.join("glyphs.lua"), "return {}\n").expect("glyphs");
        fs::write(scratch.join("note.lua"), NOTE_FILTER).expect("filter");
        fs::write(scratch.join("note-profile.tex"), NOTE_HEADER)
            .expect("header");
        let projected = concat!(
            "---\n",
            "title: Described · 2026-12-03\n",
            "bob-snapshot: true\n",
            "bob-kicker: ALBUM · AREA\n",
            "bob-display-title: Described\n",
            "bob-meta:\n- 2 zettels\n",
            "bob-stats: []\n",
            "bob-snapshot-line: Snapshot of Described · eat · Dec 3, 2026\n",
            "bob-footer: Described · Dec 3, 2026\n",
            "bob-glyph-table: glyphs.lua\n",
            "bob-return-links: true\n",
            "bob-kind: album\n",
            "---\n\n",
            "::: {.bob-contents}\n",
            "[Pick the section]{.bob-contents-rule}\n",
            "- [Memory](<#grp-memory>)\n",
            "  [How agents remember]{.bob-contents-lede}\n",
            "  - [Long Claim](<#rec-r1>)\n",
            ":::\n\n",
            "::: {.bob-key}\n",
            "::: {.bob-key-field label=\"Status\" rule=\"Climb 100% when due\"}\n",
            "[[Seed › ]{.bob-crumb}Draft]{.chip} Prose exists\n",
            ":::\n",
            ":::\n\n",
            "# Memory {#grp-memory .bob-group depth=\"0\" kicker=\"Section 1 of 1 · 2 zettels\"}\n\n",
            "[How agents remember]{.bob-lede}\n\n",
            "## Long Claim {#rec-r1 .bob-record}\n\n",
            "::: {.bob-record-meta}\n[DLead]{.chip}\n:::\n",
        );
        let input = scratch.join("described.projected.md");
        fs::write(&input, projected).expect("write described fixture");
        let out = scratch.join("described.tex");
        let output = std::process::Command::new(&pandoc)
            .arg(&input)
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&out)
            .arg("--lua-filter")
            .arg(scratch.join("note.lua"))
            .arg("--include-in-header")
            .arg(scratch.join("note-profile.tex"))
            .arg("--metadata")
            .arg("bob-glyph-table=glyphs.lua")
            .current_dir(&scratch)
            .output()
            .expect("run pandoc");
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("alerts is not supported") {
                eprintln!(
                    "skipping described print AST test: pandoc >= 3.1.11 is required"
                );
                return;
            }
            panic!("pandoc failed: {output:?}");
        }
        let tex = fs::read_to_string(&out).expect("read described TeX");
        for marker in [
            "\\BobContentsRuleBegin{}",
            "\\BobContentsRuleEnd{}",
            "\\BobContentsAbstractBegin{}",
            "\\BobContentsAbstractEnd{}",
            "\\BobLedeBegin{}",
            "\\BobLedeEnd{}",
            "\\BobKeyKicker{}",
            "\\BobKeyFieldLabelBegin{}",
            "\\BobKeyFieldLabelEnd{}",
            "\\BobKeyFieldRuleBegin{}",
            "\\BobKeyFieldRuleEnd{}",
            "\\BobKeyRowBegin{}",
            "\\BobKeyRowEnd{}",
            "\\BobChipBegin{}",
            "\\BobChipEnd{}",
            "\\BobFaintBegin{}",
            "\\hspace{0.6em}",
        ] {
            assert!(tex.contains(marker), "missing {marker}:\n{tex}");
        }
        assert!(
            tex.contains("STATUS"),
            "key field labels print in caps:\n{tex}"
        );
        assert!(
            tex.contains("100\\%"),
            "attribute user text stays AST and escapes for TeX:\n{tex}"
        );
        assert!(!tex.contains("100%"), "no raw percent reaches TeX:\n{tex}");
    }

    #[test]
    fn key_and_kicker_attribute_text_stays_literal() {
        let Some(pandoc) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping inert attribute TeX test: pandoc is required");
            return;
        };
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        fs::write(scratch.join("glyphs.lua"), "return {}\n").expect("glyphs");
        fs::write(scratch.join("note.lua"), NOTE_FILTER).expect("filter");
        fs::write(scratch.join("note-profile.tex"), NOTE_HEADER)
            .expect("header");
        let projected = concat!(
            "---\n",
            "title: Inert · 2026-12-03\n",
            "bob-snapshot: true\n",
            "bob-kicker: ALBUM · AREA\n",
            "bob-display-title: Inert\n",
            "bob-meta:\n- 1 zettels\n",
            "bob-stats: []\n",
            "bob-snapshot-line: Snapshot of Inert · eat · Dec 3, 2026\n",
            "bob-footer: Inert · Dec 3, 2026\n",
            "bob-glyph-table: glyphs.lua\n",
            "bob-return-links: true\n",
            "bob-kind: album\n",
            "---\n\n",
            "::: {.bob-key}\n",
            "::: {.bob-key-field label=\"*stars* $x$ \\emph{y} <b>b</b> 100% #tag {z}\" rule=\"Use *stars* $x$ \\emph{y} <b>b</b> 100% #tag {z}\"}\n",
            "[[Seed › ]{.bob-crumb}Draft]{.chip} Prose exists\n",
            ":::\n",
            ":::\n\n",
            "# Nested {#grp-nested .bob-group depth=\"1\" kicker=\"*em* › 1 of 1 · 1 zettels\"}\n\n",
            "## Long Claim {#rec-r1 .bob-record}\n\n",
            "::: {.bob-record-meta}\n[DLead]{.chip}\n:::\n",
        );
        let input = scratch.join("inert.projected.md");
        fs::write(&input, projected).expect("write inert fixture");
        let out = scratch.join("inert.tex");
        let output = std::process::Command::new(&pandoc)
            .arg(&input)
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&out)
            .arg("--lua-filter")
            .arg(scratch.join("note.lua"))
            .arg("--include-in-header")
            .arg(scratch.join("note-profile.tex"))
            .arg("--metadata")
            .arg("bob-glyph-table=glyphs.lua")
            .current_dir(&scratch)
            .output()
            .expect("run pandoc");
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("alerts is not supported") {
                eprintln!(
                    "skipping inert attribute TeX test: pandoc >= 3.1.11 is required"
                );
                return;
            }
            panic!("pandoc failed: {output:?}");
        }
        let tex = fs::read_to_string(&out).expect("read inert TeX");
        assert!(
            tex.contains("\\$x\\$") || tex.contains("\\$x$"),
            "dollar signs stay literal:\n{tex}"
        );
        assert!(
            tex.contains("\\textbackslash") || tex.contains("\\backslash"),
            "backslashes stay literal:\n{tex}"
        );
        assert!(
            tex.contains("\\%") || tex.contains("100\\%"),
            "percent stays literal:\n{tex}"
        );
        assert!(
            tex.contains("\\#tag") || tex.contains("\\#"),
            "hash stays literal:\n{tex}"
        );
        assert!(
            tex.contains("\\{z\\}") || tex.contains("\\{z}"),
            "braces stay literal:\n{tex}"
        );
        assert!(
            tex.contains("\\textless")
                || tex.contains("\\<")
                || tex.contains("<b>"),
            "HTML tags stay visible:\n{tex}"
        );
        assert!(
            !tex.contains("\\emph{stars}"),
            "stars must not become emphasis:\n{tex}"
        );
        assert!(
            !tex.contains("\\emph{em}"),
            "kicker stars must not become emphasis:\n{tex}"
        );
        assert!(
            !tex.contains("\\("),
            "dollar signs must not become math:\n{tex}"
        );
    }

    #[test]
    fn album_contract_renders_with_destinations_outline_and_clean_text() {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping album render: pandoc is required");
            return;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping album render: xelatex is required");
            return;
        }
        if std::process::Command::new("pdftotext")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("skipping album render: pdftotext is required");
            return;
        }
        if skip_if_missing_note_profile_packages("album render") {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        stage_synthetic_image(&scratch);
        let filters = write_filters_for_render(&scratch);
        let projected =
            fs::read_to_string(album_contract_path()).expect("album fixture");
        let outcome = render_note_pdf(
            &projected,
            &scratch,
            &filters,
            &test_meta(),
            Some(temp.path()),
        )
        .expect("render album fixture");
        assert!(
            outcome.warnings.is_empty(),
            "no overfull and no tripwire: {:?}",
            outcome.warnings
        );
        let document =
            lopdf::Document::load(&outcome.pdf).expect("load album PDF");
        let (groups, records) = album_fixture_ids(&album_contract_path());
        // Headings stay pandoc headers so bookmarks nest group -> record.
        // Hyperref auto-names the destinations (section*./subsection*.);
        // the contract is proven by the outline order plus the link report.
        let catalog = document.catalog().expect("catalog");
        assert!(catalog.get(b"Outlines").is_ok(), "outlines exist");
        let titles = album_outline_titles(&document);
        assert_eq!(
            titles.len(),
            groups.len() + records.len(),
            "outline has every group and record: {titles:?}"
        );
        // Group titles appear in edition order with their records nested after.
        let text = pdf_haystack(&outcome.pdf);
        assert!(!text.contains("??"), "no unresolved page refs: {text}");
        assert!(!text.contains("In this note"), "no H1 nav line in album");
        assert!(text.contains("CONTENTS"), "contents kicker");
        // Every record title appears once in Contents and once in the body.
        // pdftotext may hyphenate or wrap, so check distinctive words.
        for title in album_record_titles(&album_contract_path()) {
            let needle = title
                .split_whitespace()
                .find(|w| {
                    w.chars().filter(|c| c.is_alphanumeric()).count() >= 4
                })
                .unwrap_or(&title)
                .to_string();
            let count = text.matches(&needle).count();
            assert!(
                count >= 2,
                "title {title:?} (needle {needle:?}) in contents and body: {count}"
            );
        }
        // Return-link report: contents links are nav (untagged, no pills);
        // the same-album internal link earns one pill.
        match &outcome.report {
            super::super::super::return_links::ReportOutcome::Report(
                report,
            ) => {
                assert!(
                    report.paired >= 1,
                    "same-album link pairs: {report:?}"
                );
                assert!(
                    report.dead.is_empty(),
                    "no dead internal links: {report:?}"
                );
                assert!(
                    report.untagged as usize >= groups.len() + records.len(),
                    "contents links untagged: {report:?}"
                );
            }
            other => panic!("expected return-link report, got {other:?}"),
        }
        // Zero Type 3 fonts.
        for object in document.objects.values() {
            let debug = format!("{object:?}");
            assert!(!debug.contains("Type3"), "no Type 3 fonts: {debug}");
        }
        if std::process::Command::new("pdffonts")
            .arg("--version")
            .output()
            .is_ok()
        {
            let out = std::process::Command::new("pdffonts")
                .arg(&outcome.pdf)
                .output()
                .expect("pdffonts");
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(!text.contains("Type 3"), "pdffonts Type 3: {text}");
        }
    }

    #[test]
    fn album_contents_balance_renders_without_clipped_page_warning() {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping album balance render: pandoc is required");
            return;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping album balance render: xelatex is required");
            return;
        }
        if std::process::Command::new("pdftotext")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("skipping album balance render: pdftotext is required");
            return;
        }
        if skip_if_missing_note_profile_packages("album balance render") {
            return;
        }

        // This uses 14 groups, 70 records, and two-line abstracts, matching
        // the reported failure's Contents density. A development sweep of
        // nearby sizes did not reproduce the original clipping, so this is
        // retained as a real-render smoke test for the shrinkable layout.
        let mut projected = String::from(
            "---\ntitle: 'Album balance regression'\nbob-snapshot: true\nbob-kicker: 'ALBUM · TEST'\nbob-display-title: 'Album Balance Regression'\nbob-dek: 'Synthetic contents layout regression'\nbob-meta: []\nbob-stats: []\nbob-omitted: ''\nbob-snapshot-line: 'Synthetic album snapshot'\nbob-footer: 'Album Balance Regression'\nbob-glyph-table: glyphs.lua\nbob-return-links: true\nbob-kind: album\nbob-edition:\n  digest: 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'\n  members: 70\n  sources: []\n---\n\nA synthetic album with enough described contents to exercise two-column balancing.\n\n::: {.bob-contents}\n\n[Fourteen described groups in album order.]{.bob-contents-rule}\n\n",
        );
        let abstract_text = "Each described section introduces a distinct topic and keeps its records together in the printed album contents.";
        for group in 1..=14 {
            let group_id = format!("grp-balance-{group:02}");
            projected.push_str(&format!(
                "- [Section {group:02}](#{group_id}) [{abstract_text}]{{.bob-contents-lede}}\n"
            ));
            for record in 1..=5 {
                let record_id = format!("rec-balance-{group:02}-{record:02}");
                projected.push_str(&format!(
                    "  - [Record {group:02}-{record:02}](#{record_id})\n"
                ));
            }
        }
        projected.push_str(":::\n\n");
        for group in 1..=14 {
            let group_id = format!("grp-balance-{group:02}");
            projected.push_str(&format!(
                "# Section {group:02} {{#{group_id} .bob-group kicker=\"Section {group} of 14\"}}\n\n"
            ));
            for record in 1..=5 {
                let record_id = format!("rec-balance-{group:02}-{record:02}");
                projected.push_str(&format!(
                    "## Record {group:02}-{record:02} {{#{record_id} .bob-record}}\n\n"
                ));
            }
        }

        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        stage_synthetic_image(&scratch);
        let filters = write_filters_for_render(&scratch);
        let outcome = render_note_pdf(
            &projected,
            &scratch,
            &filters,
            &test_meta(),
            Some(temp.path()),
        )
        .expect("synthetic album Contents renders without clipping");
        assert!(
            !outcome.warnings.iter().any(|warning| matches!(
                warning,
                NoteWarning::ClippedPage { .. }
            )),
            "Contents does not clip a page: {:?}",
            outcome.warnings
        );
    }

    #[test]
    fn album_synthetic_renders_with_every_record_destination() {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping album synthetic render: pandoc is required");
            return;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping album synthetic render: xelatex is required");
            return;
        }
        if skip_if_missing_note_profile_packages("album synthetic render") {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        stage_synthetic_image(&scratch);
        let filters = write_filters_for_render(&scratch);
        let projected = fs::read_to_string(album_synthetic_path())
            .expect("album fixture")
            .replace("assets/1.svg", "assets/quay_crane.png");
        let outcome = render_note_pdf(
            &projected,
            &scratch,
            &filters,
            &test_meta(),
            Some(temp.path()),
        )
        .expect("render album synthetic fixture");
        assert!(
            outcome.warnings.is_empty(),
            "no overfull and no tripwire: {:?}",
            outcome.warnings
        );
        let document =
            lopdf::Document::load(&outcome.pdf).expect("load album PDF");
        let (_, records) = album_fixture_ids(&album_synthetic_path());
        let destinations =
            crate::native::highlights_ref::pdf_dests::named_dest_pages(
                &document,
            );
        for record in &records {
            assert!(
                destinations.contains_key(record),
                "record destination {record} exists: {destinations:?}"
            );
        }
        // Every record's source arrow is an Obsidian URI action: one per
        // record, read with lopdf. Titles earn no return pill. Field values
        // may add further Obsidian URIs (the synthetic district does).
        let obsidian_uris = document
            .objects
            .values()
            .filter(|object| format!("{object:?}").contains("obsidian://"))
            .count();
        assert!(
            obsidian_uris >= records.len(),
            "one Obsidian URI action per record: {obsidian_uris} vs {}",
            records.len()
        );
        match &outcome.report {
            super::super::super::return_links::ReportOutcome::Report(
                report,
            ) => {
                // Same-album body jumps earn pills; record titles do not.
                // Synthetic has two same-album jumps in r3 (r1 and r1#Details)
                // plus one same-album field jump (r1 district -> r2).
                assert!(
                    report.paired >= 2,
                    "same-album jumps pair: {report:?}"
                );
                assert!(
                    report.dead.is_empty(),
                    "no dead internal links: {report:?}"
                );
            }
            other => panic!("expected return-link report, got {other:?}"),
        }
    }

    fn album_outline_titles(document: &lopdf::Document) -> Vec<String> {
        fn walk(
            document: &lopdf::Document,
            dict: &lopdf::Dictionary,
            out: &mut Vec<String>,
        ) {
            let mut next =
                dict.get(b"First").ok().and_then(|o| o.as_reference().ok());
            while let Some(id) = next {
                let Ok(lopdf::Object::Dictionary(item)) =
                    document.get_object(id)
                else {
                    break;
                };
                if let Ok(title) = item.get(b"Title")
                    && let Ok(text) = lopdf::decode_text_string(title)
                {
                    out.push(text);
                }
                walk(document, item, out);
                next =
                    item.get(b"Next").ok().and_then(|o| o.as_reference().ok());
            }
        }
        let mut out = Vec::new();
        if let Ok(catalog) = document.catalog()
            && let Ok(lopdf::Object::Reference(outlines_id)) =
                catalog.get(b"Outlines")
            && let Ok(lopdf::Object::Dictionary(outlines)) =
                document.get_object(*outlines_id)
        {
            walk(document, outlines, &mut out);
        }
        out
    }

    #[test]
    fn album_group_subgroup_orphans_stay_with_first_record() {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping orphan render: pandoc is required");
            return;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping orphan render: xelatex is required");
            return;
        }
        if skip_if_missing_note_profile_packages("orphan render") {
            return;
        }
        if std::process::Command::new("pdftotext")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("skipping orphan render: pdftotext is required");
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        stage_synthetic_image(&scratch);
        let filters = write_filters_for_render(&scratch);
        // Many compact rows force group and subgroup openers near page
        // bottoms. One row per record keeps the fixture dense.
        let mut projected = String::from(
            "---\ntitle: Orphan Album · 2026-12-03\nbob-snapshot: true\nbob-kicker: ALBUM · AREA\nbob-display-title: Orphan Album\nbob-meta:\n- 30 rows\nbob-stats: []\nbob-snapshot-line: Snapshot of Orphan Album · orphan · Dec 3, 2026\nbob-footer: Orphan Album · Dec 3, 2026\nbob-glyph-table: glyphs.lua\nbob-return-links: true\nbob-kind: album\n---\n\n::: {.bob-contents}\n- [Group A](#grp-a)\n  - [Row 00](#rec-row-00)\n- [Group B](#grp-b)\n  - [Row 15](#rec-row-15)\n:::\n\n",
        );
        for (group, range) in [("A", 0..15), ("B", 15..30)] {
            projected.push_str(&format!(
                "# Group {group} {{#grp-{} .bob-group kicker=\"Section 1 of 2 · 15 rows\"}}\n\n",
                group.to_lowercase()
            ));
            for index in range {
                let subgroup = if index % 5 == 0 {
                    format!("[Sub {index:02}]{{.bob-subgroup}}\n\n")
                } else {
                    String::new()
                };
                projected.push_str(&subgroup);
                projected.push_str(&format!(
                    "## Row {index:02} {{#rec-row-{index:02} .bob-record .bob-row}}\n\n::: {{.bob-record-meta}} Row meta {index:02} · \u{a0}[\u{2197}](obsidian://open?vault=test&file=row.md) :::\n\n"
                ));
            }
        }
        let outcome = render_note_pdf(
            &projected,
            &scratch,
            &filters,
            &test_meta(),
            Some(temp.path()),
        )
        .expect("render orphan fixture");
        assert!(
            outcome.warnings.is_empty(),
            "no overfull and no tripwire: {:?}",
            outcome.warnings
        );
        let pages = crate::native::highlights_ref::pdf_dests::named_dest_pages(
            &lopdf::Document::load(&outcome.pdf).expect("load orphan PDF"),
        );
        assert!(!pages.is_empty(), "destinations exist");
        let page_count = std::process::Command::new("pdfinfo")
            .arg(&outcome.pdf)
            .output()
            .expect("pdfinfo");
        let info = String::from_utf8_lossy(&page_count.stdout).into_owned();
        let total: usize = info
            .lines()
            .find(|line| line.starts_with("Pages:"))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse().ok())
            .expect("page count");
        for page in 1..=total {
            let out = std::process::Command::new("pdftotext")
                .args([
                    "-layout",
                    "-f",
                    &page.to_string(),
                    "-l",
                    &page.to_string(),
                    outcome.pdf.to_string_lossy().as_ref(),
                    "-",
                ])
                .output()
                .expect("pdftotext page");
            assert!(out.status.success(), "pdftotext page {page}");
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let lines: Vec<&str> = text
                .lines()
                .map(str::trim_end)
                .filter(|line| !line.trim().is_empty())
                .collect();
            let Some(last) = lines.last() else {
                continue;
            };
            let upper = last.to_uppercase();
            assert!(
                !upper.starts_with("SECTION "),
                "page {page} ends with group kicker: {last:?}"
            );
            // Group headings are H1 (all caps in TeX); subgroup labels are
            // small muted labels like "SUB 00". A trailing group or subgroup
            // line is an orphan.
            assert!(
                !upper.starts_with("GROUP "),
                "page {page} ends with group heading: {last:?}"
            );
            assert!(
                !upper.starts_with("SUB "),
                "page {page} ends with subgroup label: {last:?}"
            );
        }
    }

    #[test]
    fn album_record_renders_without_contents() {
        if super::super::super::create::pandoc_command().is_none() {
            eprintln!("skipping record render: pandoc is required");
            return;
        }
        if std::process::Command::new("xelatex")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping record render: xelatex is required");
            return;
        }
        if skip_if_missing_note_profile_packages("record render") {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        let filters = write_filters_for_render(&scratch);
        let projected =
            fs::read_to_string(album_record_path()).expect("record fixture");
        let outcome = render_note_pdf(
            &projected,
            &scratch,
            &filters,
            &test_meta(),
            Some(temp.path()),
        )
        .expect("render record fixture");
        assert!(
            outcome.warnings.is_empty(),
            "record warnings: {:?}",
            outcome.warnings
        );
        let tex =
            fs::read_to_string(scratch.join("note.tex")).expect("note.tex");
        assert!(tex.contains("\\BobAlbumMode{}"), "record album mode");
        assert!(
            !tex.contains("\\begin{BobContents}"),
            "record has no contents"
        );
        assert!(!tex.contains("\\BobNavBegin{}"), "record has no nav");
        assert!(tex.contains("\\BobFieldBegin{}"), "featured field");
        assert!(tex.contains("\\BobMicroBegin{}"), "micro kicker");
        let document =
            lopdf::Document::load(&outcome.pdf).expect("load record PDF");
        let destinations =
            crate::native::highlights_ref::pdf_dests::named_dest_pages(
                &document,
            );
        assert!(
            destinations.contains_key("rec-memory"),
            "record destination exists: {destinations:?}"
        );
    }

    fn project_numbered_track_markdown() -> String {
        use super::super::{
            album_projection::project_album_snapshot, classify_target,
            project_obsidian_syntax, serialize_projected_markdown,
            AttachmentIndex, SnapshotSettings, SnapshotTarget, SourceStore,
        };
        use chrono::NaiveDate;
        let temp = tempfile::tempdir().expect("vault fixture");
        let files = [
            (
                "Area.md",
                "---\ntype: [[area]]\n---\n# Food\n",
            ),
            (
                "eat.md",
                "---\ntype: [[album]]\nparent: [[Area]]\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    section:\n      required: true\n      numbered: true\n      values:\n        what: {label: \"What\"}\n        macros: {label: \"Macros\", parent: what}\n        tools: {label: \"Tools\", parent: what}\n---\n# Nested Album\n",
            ),
            (
                "eat/r1.md",
                "---\ntype: [[record]]\ntitle: \"Lede Card\"\nparent: [[eat]]\nsection: what\nclaim: Lede claim is long enough to count as featured prose for the numbered track profile fixture.\n---\n## Notes\n\nKeep the lede.\n",
            ),
            (
                "eat/r2.md",
                "---\ntype: [[record]]\ntitle: \"1. Introduction\"\nparent: [[eat]]\nsection: macros\n---\n",
            ),
            (
                "eat/r3.md",
                "---\ntype: [[record]]\ntitle: \"Macros Two\"\nparent: [[eat]]\nsection: macros\n---\n",
            ),
            (
                "eat/r4.md",
                "---\ntype: [[record]]\ntitle: \"Tools One\"\nparent: [[eat]]\nsection: tools\n---\n",
            ),
            (
                "eat/r5.md",
                "---\ntype: [[record]]\ntitle: \"Tools Two\"\nparent: [[eat]]\nsection: tools\n---\n",
            ),
            (
                "eat/r6.md",
                "---\ntype: [[record]]\ntitle: \"Tools Three\"\nparent: [[eat]]\nsection: tools\n---\n",
            ),
            (
                "eat/tracks/section/what.md",
                "---\ntype: [[track]]\nparent: [[eat]]\nalbum: [[eat]]\ntrack_field: section\ntrack_value: what\ntitle: \"Stored what\"\nsummary: \"Stored summary.\"\n---\n# Stored what\n",
            ),
        ];
        for (relative, text) in files {
            let path = temp.path().join(relative);
            fs::create_dir_all(path.parent().expect("parent"))
                .expect("make parent");
            fs::write(path, text).expect("write fixture");
        }
        let root = temp.path().canonicalize().expect("canonical root");
        let mut store = SourceStore::open(&root).expect("open source store");
        let display_path = root
            .join("eat/tracks/section/what.md")
            .to_string_lossy()
            .into_owned();
        let note = match classify_target(&mut store, &display_path)
            .expect("classify")
        {
            SnapshotTarget::VaultNote(note) => note,
            other => panic!("expected vault note, got {other:?}"),
        };
        let mut attachments = AttachmentIndex::new(root.clone());
        let settings = SnapshotSettings::read(&root);
        let syntax = project_obsidian_syntax(
            &mut store,
            &mut attachments,
            &note.identity,
            &settings,
        )
        .expect("syntax");
        let date = NaiveDate::from_ymd_opt(2026, 12, 3).expect("date");
        let title = super::super::plan::select_title(&syntax, "what", None);
        let projection = project_album_snapshot(
            &mut store,
            &note,
            &settings,
            date,
            None,
            false,
            false,
            &[],
            &syntax,
            title,
        )
        .expect("project")
        .expect("edition route");
        serialize_projected_markdown(&projection.projection.view)
            .expect("serialize")
    }

    #[test]
    fn numbered_track_projection_maps_to_tex_without_second_numbering() {
        let Some(pandoc) = super::super::super::create::pandoc_command() else {
            eprintln!("skipping numbered track TeX test: pandoc is required");
            return;
        };
        let projected = project_numbered_track_markdown();
        assert!(projected.contains("bob-kind: track"), "{projected}");
        assert!(projected.contains("::: {.bob-contents}"), "{projected}");
        assert!(projected.contains("Lede Card"), "{projected}");
        assert!(projected.contains("1\\. Introduction"), "{projected}");
        let temp = tempfile::tempdir().expect("tempdir");
        let scratch = temp.path().join("scratch");
        fs::create_dir_all(&scratch).expect("scratch");
        fs::write(
            scratch.join("glyphs.lua"),
            "return { serif_uncovered = {}, sans_uncovered = {}, mono_uncovered = {}, }\n",
        )
        .expect("glyphs");
        let header = scratch.join("note-profile.tex");
        fs::write(&header, NOTE_HEADER).expect("header");
        let note_filter = scratch.join("note.lua");
        fs::write(&note_filter, NOTE_FILTER).expect("note filter");
        let callouts_filter = scratch.join("callouts.lua");
        fs::write(&callouts_filter, super::super::super::callouts::FILTER)
            .expect("callouts filter");
        let code_break = scratch.join("code-break.lua");
        fs::write(
            &code_break,
            super::super::super::create::PANDOC_CODE_BREAK_FILTER,
        )
        .expect("code-break");
        let return_filter = scratch.join("return-links.lua");
        fs::write(&return_filter, super::super::super::return_links::FILTER)
            .expect("return-links");
        let source = scratch.join("track.projected.md");
        fs::write(&source, &projected).expect("write projected");
        let out = scratch.join("track.tex");
        let output = std::process::Command::new(&pandoc)
            .arg(&source)
            .arg("-f")
            .arg(SNAPSHOT_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("-s")
            .arg("-o")
            .arg(&out)
            .arg("--lua-filter")
            .arg(&code_break)
            .arg("--lua-filter")
            .arg(&return_filter)
            .arg("--lua-filter")
            .arg(&callouts_filter)
            .arg("--lua-filter")
            .arg(&note_filter)
            .arg("--include-in-header")
            .arg(&header)
            .arg("--metadata")
            .arg(format!(
                "bob-return-links-report={}",
                scratch.join("report.json").display()
            ))
            .arg("--metadata")
            .arg("bob-glyph-table=glyphs.lua")
            .current_dir(&scratch)
            .output()
            .expect("run pandoc");
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("alerts is not supported") {
                eprintln!(
                    "skipping numbered track TeX test: pandoc >= 3.1.11 is required"
                );
                return;
            }
            panic!("pandoc failed: {output:?}");
        }
        let tex = fs::read_to_string(&out).expect("read TeX");
        assert!(
            tex.contains("Lede Card"),
            "own record appears in TeX: {tex}"
        );
        assert!(tex.contains("1. Introduction"), "literal title: {tex}");
        assert!(tex.contains("Macros"), "numbered section: {tex}");
        assert!(
            tex.contains("\\hypertarget{rec-r1}"),
            "record anchor: {tex}"
        );
        assert!(
            tex.contains("\\hypertarget{grp-macros}"),
            "group anchor: {tex}"
        );
        assert!(tex.contains("\\begin{BobContents}"), "contents: {tex}");
        assert!(
            tex.contains("{NOTES}"),
            "body heading stays a micro label: {tex}"
        );
        assert!(
            !tex.contains("\\subsection{Notes}")
                && !tex.contains("\\section{Notes}"),
            "body heading is not a numbered section: {tex}"
        );
        assert!(
            tex.contains("2. Macros") && tex.contains("2.1"),
            "contents labels carry the same tokens as headings: {tex}"
        );
        assert!(
            tex.contains("1. Lede Card"),
            "own record prints with its author number: {tex}"
        );
        assert!(
            !tex.contains("\\thesection"),
            "no second automatic numbering pass: {tex}"
        );
    }
}
