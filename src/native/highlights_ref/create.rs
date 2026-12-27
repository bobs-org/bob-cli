use crate::native::env as bob_env;
use std::{
    cmp::Ordering,
    env,
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// TTY-gated `fetching …` reporter; `BOB_PROGRESS=1` also prints on a
/// non-TTY stderr.
fn fetch_progress(line: &str) {
    crate::native::style::stderr_progress_line(line);
}

/// Unconditional warning reporter preserving the pre-ingest PDF warning.
fn pdf_progress(line: &str) {
    eprintln!("{line}");
}

use clap::{
    parser::ValueSource, Arg, ArgAction, ArgMatches, Command as ClapCommand,
};
use sha2::Digest;

use super::force::{is_overwrite, nothing_to_overwrite, triage_overwrite_url};
use super::note_snapshot;
use super::overwrite::execute::{StagedAudio, StagedOverwrite};
use super::overwrite::{OverwritePreflight, OverwriteRequest};
use super::recapture::{CaptureOutcome, OverwriteSelection, RereadPreflight};
use super::relate_to::{print_preview, Preview, RelateTo};
use super::{
    attach as attach_mod, companion as companion_mod,
    pdf_target as pdf_target_mod,
};
use super::{
    bob_dir_arg, compose_marker, dry_run_arg, lib_dir_arg, plan_default_target,
    plan_exact_output, print_next_step, ref_dir_arg,
    stamp_and_install_with_listen, validate_ref_type, xlib_dir_arg,
    AudioCopyPlan, CommandError, Config, DefaultTargetIdentity, MarkerValue,
    PdfInfo, RenamedFrom, Result, TargetPlan, TargetWorkflow, COMMAND_NAME,
};
use super::{sources as sources_mod, target as target_mod};
use super::{FIELD_CAPTURED, FIELD_HIDDEN_NOTES, FIELD_SOURCE_NOTE};
use crate::native::style::Styler;

pub(super) mod audiobook_route;
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod meet_route;
mod podcast_route;
mod snapshot_reading;
pub(super) mod youtube_route;

pub(crate) use snapshot_reading::{
    create_prose_reading_copy, create_snapshot_reading_copy, KeptPrint,
    KeptText,
};

const DEFAULT_MARKDOWN_REF_TYPE: &str = "chat";
const DEFAULT_NOTE_REF_TYPE: &str = "notes";
const DEFAULT_PDF_REF_TYPE: &str = "papers";
const DEFAULT_ARTICLE_REF_TYPE: &str = "blogs";
const DEFAULT_PODCAST_REF_TYPE: &str = "podcasts";
const DEFAULT_AUDIOBOOK_REF_TYPE: &str = "books";
const DEFAULT_VIDEO_REF_TYPE: &str = "videos";
const DEFAULT_STATUS: &str = "ready";
const ENV_PANDOC_COMMAND: &str = "BOB_PANDOC_COMMAND";
const ENV_AUDIO_LINK_TEMPLATE: &str = "BOB_HIGHLIGHTS_AUDIO_LINK_TEMPLATE";
const DEFAULT_AUDIO_LINK_TEMPLATE: &str =
    "obsidian://open?vault={vault}&file={path}";
/// LaTeX preamble that wraps long code blocks instead of overflowing the page.
///
/// Pandoc emits a code block with a class as a `Highlighting` environment,
/// which does not wrap by default, and one without classes as a plain
/// `verbatim`, which never wraps; [`PANDOC_CODE_BREAK_FILTER`] labels the
/// latter `text` so every block gets this environment. `code_blocks.tex`
/// replaces this definition with one that also breaks across pages; this one
/// is the fallback for fvextra older than 1.5.
pub(super) const PANDOC_HEADER_INCLUDES: &str = concat!(
    r"\usepackage{fvextra}",
    r"\DefineVerbatimEnvironment{Highlighting}{Verbatim}",
    r"{breaklines,breakanywhere,commandchars=\\\{\}}",
    r"\definecolor{BobListenRule}{HTML}{3B6EA8}",
    r"\definecolor{BobListenFill}{HTML}{EEF3FA}",
    r"\newcommand{\BobListenCard}[1]{\par\medskip\noindent\hbox{{\color{BobListenRule}\vrule width 2.5pt}\setlength{\fboxsep}{6pt}\colorbox{BobListenFill}{\parbox{\dimexpr\linewidth-2.5pt-12pt\relax}{\sffamily\small\raggedright #1}}}\par\medskip}",
    r"\newcommand{\BobListenPlay}{\colorbox{BobListenRule}{\textcolor{white}{\textbf{▶\,Play}}}}",
    r"\AtBeginDocument{\raggedright\hyphenpenalty=10000\exhyphenpenalty=10000}",
);
/// Pandoc Lua filter that gives long inline code somewhere to break, labels
/// unlabelled code blocks `text` for LaTeX so they wrap like the others (after
/// the code-catalog filter has recorded them without a language), renders
/// listen-card Divs as a compact LaTeX callout, and numbers sections from the
/// file's top section level (a lone H1 becomes an unnumbered, unlisted title
/// heading and every other heading moves up) whenever pandoc numbers sections
/// for LaTeX output. A document whose listed headings already carry manual
/// numbers prints with the author's numbers only: every heading gains the
/// `unnumbered` class (never `unlisted`) so the Contents list and bookmarks
/// keep each heading with its author-written text.
pub(crate) const PANDOC_CODE_BREAK_FILTER: &str = r#"local SEPARATORS = "[/_%-%.:,]"
local PLAY_URI = nil

function Meta(meta)
  local value = meta["bob-listen-uri"]
  if value ~= nil then
    PLAY_URI = pandoc.utils.stringify(value)
  end
end

function Code(code)
  local pieces = {}
  local buffer = ""
  for index = 1, #code.text do
    local char = code.text:sub(index, index)
    buffer = buffer .. char
    if char:match(SEPARATORS) and index < #code.text then
      table.insert(pieces, pandoc.Code(buffer, code.attr))
      table.insert(pieces, pandoc.RawInline("latex", "\\allowbreak{}"))
      buffer = ""
    end
  end
  if #pieces == 0 then
    return nil
  end
  if buffer ~= "" then
    table.insert(pieces, pandoc.Code(buffer, code.attr))
  end
  return pieces
end

-- Pandoc writes a block without classes as plain verbatim, which never wraps.
function CodeBlock(cb)
  if not FORMAT:match("latex") or #cb.classes > 0 then
    return nil
  end
  cb.classes:insert("text")
  return cb
end

local function is_relative_target(target)
  return not target:match("^[%w][%w+%.%-]*:") and not target:match("^#")
end

local function trim_dead_link_separator(inlines, link_index)
  while link_index > 1 and inlines[link_index - 1].t == "Space" do
    table.remove(inlines, link_index - 1)
    link_index = link_index - 1
  end
  local previous = inlines[link_index - 1]
  if previous and previous.t == "Str" then
    previous.text = previous.text:gsub("%s*·$", "")
    if previous.text == "" then
      table.remove(inlines, link_index - 1)
      link_index = link_index - 1
    end
  end
  return link_index
end

function Div(div)
  if not (FORMAT:match("latex") and div.classes:includes("listen")) then
    return nil
  end

  local content = nil
  for _, block in ipairs(div.content) do
    if block.t == "Para" or block.t == "Plain" then
      content = block.content
      break
    end
  end
  if content == nil then
    return pandoc.Null()
  end

  local index = 1
  while index <= #content do
    local inline = content[index]
    if inline.t == "Link" and is_relative_target(inline.target) then
      index = trim_dead_link_separator(content, index)
      table.remove(content, index)
    else
      index = index + 1
    end
  end

  if PLAY_URI and PLAY_URI ~= "" then
    local first = content[1]
    if first and first.t == "Str" then
      local remainder = first.text:gsub("^♫", "", 1)
      if remainder ~= first.text then
        table.remove(content, 1)
        while content[1] and content[1].t == "Space" do
          table.remove(content, 1)
        end
        table.insert(content, 1, pandoc.RawInline("latex", "\\hspace{0.7em}"))
        table.insert(content, 1, pandoc.Link(
          {pandoc.RawInline("latex", "\\BobListenPlay{}")}, PLAY_URI))
        if remainder ~= "" then
          table.insert(content, 2, pandoc.Str(remainder))
        end
      end
    end
  end

  return pandoc.RawBlock("latex", "\\BobListenCard{" ..
    pandoc.write(pandoc.Pandoc({pandoc.Plain(content)}), "latex") .. "}")
end

local function has_manual_number(text)
  text = text:match("^%s*(.-)%s*$") or ""
  if text == "" then return false end
  if text:match("^%d+[%.%)]%s+") then return true end
  local token = text:match("^(%S+)")
  if not token then return false end
  if token:match("[%.%)][%.%)]$") then return false end
  local core = token:gsub("[%.%)]$", "")
  if not core:find(".", 1, true) then return false end
  if not core:match("^%d+(%.%d+)+$") then return false end
  local after = text:sub(#token + 1, #token + 1)
  if after == "" or not after:match("%s") then return false end
  return true
end

local function number_from_top_level(doc)
  if not ((FORMAT:match("latex") or FORMAT == "native") and PANDOC_WRITER_OPTIONS
      and PANDOC_WRITER_OPTIONS.number_sections) then
    return nil
  end
  local h1 = 0
  doc:walk({ Header = function(h) if h.level == 1 then h1 = h1 + 1 end end })
  local lone = h1 == 1
  local self_numbered = false
  doc:walk({ Header = function(h)
    if lone and h.level == 1 then return end
    if h.classes:includes("unlisted") then return end
    if has_manual_number(pandoc.utils.stringify(h.content)) then
      self_numbered = true
    end
  end })
  local shallowest = nil
  doc:walk({ Header = function(h)
    if not (lone and h.level == 1) and (shallowest == nil or h.level < shallowest) then
      shallowest = h.level
    end
  end })
  local shift = (shallowest or 1) - 1
  local listed = 0
  doc = doc:walk({ Header = function(h)
    if lone and h.level == 1 then
      for _, class in ipairs({ "unnumbered", "unlisted" }) do
        if not h.classes:includes(class) then h.classes:insert(class) end
      end
    else
      if self_numbered and not h.classes:includes("unnumbered") then
        h.classes:insert("unnumbered")
      end
      if shift > 0 then
        h.level = h.level - shift
      end
    end
    if not h.classes:includes("unlisted") then listed = listed + 1 end
    return h
  end })
  if listed == 0 then doc.meta.toc = false end
  return doc
end

return {{Meta = Meta}, {Code = Code, CodeBlock = CodeBlock, Div = Div}, {Pandoc = number_from_top_level}}
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CreateOptions {
    pub(super) audio: Option<PathBuf>,
    pub(super) author: Option<String>,
    pub(super) closed: bool,
    pub(super) dry_run: bool,
    pub(super) show_hidden: bool,
    pub(super) force: Option<super::force::ForceMode>,
    pub(super) html: Option<OsString>,
    pub(super) include_id: bool,
    pub(super) json: bool,
    /// Suppress the route's human progress and summary lines when the
    /// prose snapshot command needs the typed intake outcome as JSON.
    pub(super) quiet: bool,
    pub(super) keep_intake_reason: Option<String>,
    pub(super) listen: bool,
    pub(super) name: Option<String>,
    pub(super) no_audio: bool,
    pub(super) output: Option<PathBuf>,
    pub(super) plain: bool,
    pub(super) parent: String,
    pub(super) parent_default_reason: Option<String>,
    pub(super) resolved_parent:
        Option<crate::native::parent_notes::ResolvedParent>,
    pub(super) published: Option<String>,
    pub(super) sections: Vec<String>,
    pub(super) ref_type: Option<String>,
    pub(super) status: String,
    /// Status supplied on the command line. Clap defaults `-s` to `ready`,
    /// so overwrite must not treat that default as an explicit reopen.
    pub(super) explicit_status: Option<String>,
    pub(super) title: Option<String>,
    /// Typed capture outcome: ordinary create, allocated reread, or
    /// selected in-place overwrite. Local, single-URL, and exact-set
    /// collection routes enable overwrite.
    pub(super) capture: CaptureOutcome,
    /// Explicit book-birth choice from `-c/--chapters` or `-W/--whole-book`.
    /// `None` means automatic source selection. Supported book routes
    /// validate the final effective ref type and carry this into intake;
    /// every other route refuses the flags instead of ignoring them.
    pub(super) book_birth: Option<crate::native::books::BookBirthRequest>,
    /// True only when the user passed `-k`; disabled ingest is tracked
    /// separately because a filed overwrite cannot be queued.
    pub(super) keep_intake: bool,
    /// The run's one clock sample: the witnessed birth minute of the
    /// reading task or book this create files now
    /// (`docs/task-instants.md` §Witness rule). A kept or later-drained
    /// PDF does not carry it.
    pub(super) birth_minute: Option<chrono::NaiveDateTime>,
    /// Effective producer pair after family selection. Explicit `-g`/`-u`
    /// replace together; otherwise a reread inherits the newest reading
    /// and an overwrite inherits the selected reading.
    pub(super) producer: Option<crate::native::agent_producer::AgentProducer>,
    /// `-R/--relate-to`: the task a new reading task is linked to when it is
    /// filed now. A reread does not inherit it.
    pub(super) relate_to: Option<super::relate_to::RelateTo>,
}

/// The print options of a vault-note reading copy that change what it
/// prints: the third part of its duplicate key (version, target, options).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct NotePrintOptions {
    /// `-C/--closed`: closed tasks and legacy Source sections print.
    pub(crate) closed: bool,
    /// `-U/--show-hidden`: `#hide` notes print.
    pub(crate) show_hidden: bool,
}

impl NotePrintOptions {
    /// The options as a source catalog records them, sorted; empty means
    /// the defaults.
    pub(crate) fn names(self) -> Vec<String> {
        option_names(self.closed, false, self.show_hidden)
    }
}

fn option_names(closed: bool, plain: bool, show_hidden: bool) -> Vec<String> {
    [
        (closed, "closed"),
        (plain, "plain"),
        (show_hidden, "show_hidden"),
    ]
    .into_iter()
    .filter(|(set, _)| *set)
    .map(|(_, name)| name.to_string())
    .collect()
}

/// The `source_note_options` a vault-note print records: its non-default
/// print options, sorted, or `None` for the defaults so a default print's
/// catalog stays byte-identical. Each `-S` selection becomes a
/// `section:<name>` entry (names exactly as passed), sorted and deduped
/// with the other options.
fn source_note_options(options: &CreateOptions) -> Option<Vec<String>> {
    let mut names =
        option_names(options.closed, options.plain, options.show_hidden);
    let mut sections: Vec<String> = options
        .sections
        .iter()
        .map(|name| format!("section:{name}"))
        .collect();
    sections.sort();
    sections.dedup();
    names.extend(sections);
    names.sort();
    names.dedup();
    (!names.is_empty()).then_some(names)
}

impl CreateOptions {
    pub(super) fn reread(&self) -> Option<&RereadPreflight> {
        self.capture.reread()
    }

    pub(super) fn overwrite(
        &self,
    ) -> Option<&super::recapture::OverwriteSelection> {
        self.capture.overwrite()
    }
}

/// Parse `-g/--agent` and `-u/--agent-url` before recovery, fetch, or
/// writes. A URL without a name is exit 2; name alone is valid.
pub(super) fn parse_cli_producer(
    matches: &ArgMatches,
) -> Result<Option<crate::native::agent_producer::AgentProducer>> {
    let name = matches.get_one::<String>("agent").map(String::as_str);
    let url = matches.get_one::<String>("agent-url").map(String::as_str);
    match (name, url) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err(CommandError::new(
            "--agent-url requires --agent\nhint: pass -g NAME with -u URL, or omit both",
        )
        .with_exit_code(2)),
        (Some(name), url) => crate::native::agent_producer::AgentProducer::validate(
            name, url,
        )
        .map(Some)
        .map_err(|message| CommandError::new(message).with_exit_code(2)),
    }
}

/// Resolve the pair stamped on this capture after family selection.
pub(super) fn resolve_effective_producer(
    supplied: Option<crate::native::agent_producer::AgentProducer>,
    capture: &CaptureOutcome,
) -> Option<crate::native::agent_producer::AgentProducer> {
    if supplied.is_some() {
        return supplied;
    }
    match capture {
        CaptureOutcome::Fresh => None,
        CaptureOutcome::Reread(preflight) => {
            preflight.defaults.producer.clone()
        }
        CaptureOutcome::Overwrite(selection) => {
            selection.defaults.producer.clone()
        }
    }
}

pub(super) fn producer_for_capture(
    matches: &ArgMatches,
    capture: &CaptureOutcome,
) -> Result<Option<crate::native::agent_producer::AgentProducer>> {
    let supplied = parse_cli_producer(matches)?;
    Ok(resolve_effective_producer(supplied, capture))
}

/// Print each effective producer key once on a human dry-run.
pub(super) fn print_producer_lines(
    producer: Option<&crate::native::agent_producer::AgentProducer>,
) {
    let Some(producer) = producer else {
        return;
    };
    println!("agent: {}", producer.name);
    if let Some(url) = &producer.url {
        println!("agent_url: {url}");
    }
}

enum PreparedTarget {
    Url,
    Markdown(PathBuf),
    Pdf(PathBuf),
    VaultNote {
        store: super::note_snapshot::SourceStore,
        note: super::note_snapshot::ClassifiedNote,
    },
}

/// Parse `-c/--chapters` and `-W/--whole-book` into a typed book-birth
/// request. `-c -` reads stdin once; combining it with `-H -` refuses
/// because one stdin cannot serve both files. A malformed authored file
/// reports the parser's line number.
fn parse_book_birth_request(
    matches: &ArgMatches,
) -> Result<Option<crate::native::books::BookBirthRequest>> {
    if matches.get_flag("whole-book") {
        return Ok(Some(crate::native::books::BookBirthRequest::WholeBook));
    }
    let Some(path) = matches.get_one::<OsString>("chapters") else {
        return Ok(None);
    };
    let path = Path::new(path);
    let (text, display) = if path.as_os_str() == "-" {
        if matches
            .get_one::<OsString>("html")
            .is_some_and(|html| html.as_os_str() == "-")
        {
            return Err(CommandError::new(
                "cannot read both --chapters - and --html - from stdin; save one to a file and pass its path",
            )
            .with_exit_code(2));
        }
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
            .map_err(|error| {
                CommandError::new(format!(
                    "read --chapters - from stdin: {error}"
                ))
            })?;
        (text, "--chapters -".to_string())
    } else {
        let text = fs::read_to_string(path).map_err(|error| {
            CommandError::new(format!(
                "read --chapters {}: {error}",
                path.display()
            ))
        })?;
        (text, format!("--chapters {}", path.display()))
    };
    let request = crate::native::books::BookBirthRequest::authored(&text)
        .map_err(|error| {
            CommandError::new(format!("invalid {display}: {error}"))
                .with_exit_code(2)
        })?;
    Ok(Some(request))
}

/// The final effective ref type decides: both book flags refuse on
/// non-books, including explicit type overrides. Supported book routes
/// call this once their ref type is final.
pub(super) fn check_book_birth_ref_type(
    ref_type: &str,
    options: &CreateOptions,
) -> Result<()> {
    if options.book_birth.is_some() && ref_type != "books" {
        return Err(CommandError::new(format!(
            "-c/--chapters and -W/--whole-book need a books reference, not `{ref_type}`; pass `-t books` or drop the book flags"
        ))
        .with_exit_code(2));
    }
    Ok(())
}

/// `-c/--chapters` and `-W/--whole-book` only ride the book-birth routes
/// (local PDF, Markdown, vault notes, PDF/arXiv URLs, Audible). Every
/// other route refuses them instead of silently ignoring the choice.
pub(super) fn refuse_unsupported_book_birth(
    route: &'static str,
    options: &CreateOptions,
) -> Result<()> {
    if options.book_birth.is_some() {
        return Err(CommandError::new(format!(
            "-c/--chapters and -W/--whole-book do not apply to the {route} route; capture a book from a local PDF, Markdown file, vault note, PDF/arXiv URL, or Audible link"
        ))
        .with_exit_code(2));
    }
    Ok(())
}

/// The book flags do not apply when `--listen` attaches to an
/// already-captured reading: there is no birth to choose chapters for.
pub(super) fn refuse_book_birth_for_attach(
    options: &CreateOptions,
) -> Result<()> {
    if options.book_birth.is_some() {
        return Err(CommandError::new(
            "-c/--chapters and -W/--whole-book do not apply when --listen attaches to an already-captured reading; drop the book flags to bind audio, or capture a new reading first",
        )
        .with_exit_code(2));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CreatePlan {
    source: String,
    source_kind: &'static str,
    target: PathBuf,
    sidecar: PathBuf,
    workflow: TargetWorkflow,
    stem: String,
    /// Final effective ref type (`-t` or the route default, after family
    /// defaults). Book dry runs read this for the shared birth preview.
    ref_type: String,
    renamed_from: Option<RenamedFrom>,
    /// The target is a queued PDF of the same reference that this create
    /// replaces (see [`TargetPlan::replaces_queued`]).
    replaces_queued: bool,
    title: String,
    title_source: &'static str,
    author: Option<String>,
    published: Option<String>,
    summary: Option<String>,
    producer: Option<crate::native::agent_producer::AgentProducer>,
    /// Page-one artwork is limited to plain Markdown captures. Projected
    /// vault editions and non-Markdown routes keep marker metadata only.
    pdf_agent_credit: bool,
    source_url: Option<String>,
    source_note: Option<String>,
    source_markdown: Option<String>,
    captured: Option<String>,
    hidden_notes: Option<usize>,
    id: Option<String>,
    marker: String,
    audio: Option<AudioCopyPlan>,
    page_count_hint: Option<usize>,
}

/// Pandoc inputs for the Markdown render: its code-break/listen and return-link
/// filters, report paths, table and image passes, and optional diagram
/// and local-link swaps.
///
/// Shared with the note-snapshot print profile, which reuses the same
/// filters plus its own contract filter. [`super::diagrams::prepare`]
/// fills `diagrams` when the pass finds Mermaid blocks or local SVG
/// images. [`super::local_links::prepare`] fills `local_links` on the
/// generic Markdown route so vault paths become `obsidian://open` and
/// unopenable targets print as text, immediately before `code_catalog`.
/// Generic Markdown rendering runs `image_guard` immediately after the
/// diagram swap.
pub(crate) struct RenderFilters {
    pub(crate) callouts: PathBuf,
    pub(crate) code_catalog: PathBuf,
    pub(crate) code_break: PathBuf,
    pub(crate) return_links: PathBuf,
    pub(crate) code_catalog_report_filter: PathBuf,
    pub(crate) report: PathBuf,
    pub(crate) code_catalog_report: PathBuf,
    pub(crate) table_layout: PathBuf,
    pub(crate) table_layout_report: PathBuf,
    pub(crate) image_guard: PathBuf,
    pub(crate) image_guard_report: PathBuf,
    pub(crate) layout_default: String,
    pub(crate) prose_words: u32,
    pub(crate) diagrams: Option<super::diagrams::DiagramFilter>,
    pub(crate) local_links: Option<super::local_links::LocalLinksFilter>,
}

/// Reports from the non-fatal Lua render passes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RenderReports {
    pub(crate) return_links: super::return_links::ReportOutcome,
    pub(crate) code_catalog: super::code_catalog::CatalogOutcome,
    pub(crate) table_layout: super::table_layout::ReportOutcome,
    pub(crate) image_guard: super::image_guard::ReportOutcome,
}

/// Default `RenderFilters` table settings, for tests that render without
/// going through a route caller (which resolves the real config).
#[cfg(test)]
pub(crate) fn default_table_settings() -> (String, u32) {
    (
        super::super::config::DEFAULT_TABLE_LAYOUT.to_string(),
        super::super::config::DEFAULT_TABLE_PROSE_WORDS,
    )
}

/// Resolve the table-layout settings once per route from
/// `load_highlights_config`. Route callers pass the result into
/// [`write_render_filters`]; that function never loads config itself
/// because tests call it directly.
pub(super) fn table_layout_settings() -> Result<(String, u32)> {
    let highlights = super::bob_config::load_highlights_config(
        &super::bob_config::config_path(),
    )
    .map_err(super::config_error)?;
    Ok((
        highlights.table_layout().to_string(),
        highlights.table_prose_words(),
    ))
}

pub(super) fn tables_settings() -> Result<super::clip_adapter::TablesSettings> {
    let (layout, prose_words) = table_layout_settings()?;
    Ok(super::clip_adapter::TablesSettings {
        layout,
        prose_words,
    })
}

/// `highlights.podcasts.enrich` (default `auto`).
pub(super) fn podcast_enrich_setting(
) -> Result<crate::native::config::PodcastEnrich> {
    let highlights = super::bob_config::load_highlights_config(
        &super::bob_config::config_path(),
    )
    .map_err(super::config_error)?;
    Ok(highlights.podcast_enrich())
}

/// `highlights.audible.chapters` (default `auto`).
pub(super) fn audible_chapters_setting(
) -> Result<crate::native::config::AudibleChapters> {
    let highlights = super::bob_config::load_highlights_config(
        &super::bob_config::config_path(),
    )
    .map_err(super::config_error)?;
    Ok(highlights.audible_chapters())
}

/// `highlights.youtube.enrich` (default `auto`) and optional Data API v3
/// key (`BOB_YOUTUBE_API_KEY` or `highlights.youtube.api_key`).
pub(super) fn youtube_settings() -> Result<(bool, Option<String>)> {
    let highlights = super::bob_config::load_highlights_config(
        &super::bob_config::config_path(),
    )
    .map_err(super::config_error)?;
    Ok((
        highlights.youtube_enrich()
            == crate::native::config::YoutubeEnrich::Auto,
        highlights.youtube_api_key(),
    ))
}

impl CreatePlan {
    fn target_plan(&self) -> TargetPlan {
        TargetPlan {
            target: self.target.clone(),
            sidecar: self.sidecar.clone(),
            workflow: self.workflow.clone(),
            stem: self.stem.clone(),
            renamed_from: self.renamed_from.clone(),
            replaces_queued: self.replaces_queued,
        }
    }
}

pub(super) fn print_create_intake_preview(
    config: &Config,
    plan: &TargetPlan,
    keep_reason: Option<&str>,
) {
    let unit = match &plan.workflow {
        TargetWorkflow::Intake {
            library_destination,
        } => super::intake::IntakeUnit::Pdf {
            source: plan.target.clone(),
            destination: library_destination.clone(),
        },
        TargetWorkflow::Library => super::intake::IntakeUnit::LibraryPdf {
            pdf: plan.target.clone(),
        },
        TargetWorkflow::External => {
            print_next_step(plan);
            return;
        }
    };
    super::intake::print_preview(config, &unit, keep_reason);
}

pub(super) fn finish_create_intake(
    config: &Config,
    plan: &TargetPlan,
    keep_reason: Option<&str>,
    expected_source_pointer: Option<&str>,
    book_birth: Option<&crate::native::books::BookBirthRequest>,
    birth_minute: Option<chrono::NaiveDateTime>,
    relate_to: Option<&RelateTo>,
) -> Result<()> {
    let outcome = finish_create_intake_outcome(
        config,
        plan,
        keep_reason,
        expected_source_pointer,
        book_birth,
        birth_minute,
        relate_to,
    );
    super::intake::print_outcome(config, plan, outcome)
}

fn finish_create_intake_outcome(
    config: &Config,
    plan: &TargetPlan,
    keep_reason: Option<&str>,
    expected_source_pointer: Option<&str>,
    book_birth: Option<&crate::native::books::BookBirthRequest>,
    birth_minute: Option<chrono::NaiveDateTime>,
    relate_to: Option<&RelateTo>,
) -> super::intake::IntakeOutcome {
    let unit = match &plan.workflow {
        TargetWorkflow::Intake {
            library_destination,
        } => super::intake::IntakeUnit::Pdf {
            source: plan.target.clone(),
            destination: library_destination.clone(),
        },
        TargetWorkflow::Library => super::intake::IntakeUnit::LibraryPdf {
            pdf: plan.target.clone(),
        },
        TargetWorkflow::External => {
            print_next_step(plan);
            if let Some(wanted) = relate_to {
                wanted.warn_not_filed(&plan.workflow);
            }
            return super::intake::IntakeOutcome::Kept {
                why: "PDF is outside the Highlights library".to_string(),
            };
        }
    };
    let progress = |line: &str| eprintln!("{line}");
    let outcome = super::intake::finish_intake(
        config,
        unit,
        super::intake::IntakeRequest {
            producer: "bob ref create",
            keep_reason,
            expected_source_pointer,
            dry_run: false,
            progress: Some(&progress),
            event_root_edit: None,
            occurrence_guard: None,
            book_birth: book_birth.cloned(),
            birth_minute,
            relate_to,
        },
    );
    if let Some(wanted) = relate_to {
        match &outcome {
            super::intake::IntakeOutcome::Ingested {
                relation: Some(Err(reason)),
                ..
            } => wanted.warn(reason),
            super::intake::IntakeOutcome::Queued { .. }
            | super::intake::IntakeOutcome::Kept { .. } => {
                wanted.warn_not_filed(&plan.workflow);
            }
            _ => {}
        }
    }
    outcome
}

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new("create")
        .about("Create a Highlights-ready PDF from a vault note, Markdown, a PDF, or a URL")
        .alias("clip")
        .arg(
            Arg::new("target")
                .value_name("TARGET")
                .required(true)
                .num_args(1..)
                .action(ArgAction::Append)
                .value_parser(clap::builder::OsStringValueParser::new())
                .help("Vault note, Markdown file, PDF file, PDF URL, arXiv paper URL, Spotify episode URL, Audible book URL, or web article URL; several web article URLs become one reference"),
        )
        .arg(
            Arg::new("agent")
                .long("agent")
                .short('g')
                .value_name("NAME")
                .help("Credit the synthesis agent that produced this report"),
        )
        .arg(
            Arg::new("agent-url")
                .long("agent-url")
                .short('u')
                .value_name("URL")
                .help("Hosted page for the credited agent; requires --agent"),
        )
        .arg(
            Arg::new("author")
                .long("author")
                .short('A')
                .value_name("NAME")
                .help("Override the derived author"),
        )
        .arg(
            Arg::new("closed")
                .long("closed")
                .short('C')
                .action(ArgAction::SetTrue)
                .conflicts_with("plain")
                .help_heading("Vault notes")
                .help("Also print closed tasks (a Closed tasks appendix) and full task logs; for albums also print legacy ## Source sections"),
        )
        .arg(
            Arg::new("audio")
                .long("audio")
                .short('a')
                .value_name("PATH")
                .value_parser(clap::builder::OsStringValueParser::new())
                .value_hint(clap::ValueHint::FilePath)
                .conflicts_with("no-audio")
                .help("Use this companion audio file instead of discovering one; DRM-locked Audible AAX/AAXC files cannot be bound"),
        )
        .arg(bob_dir_arg())
        .arg(
            Arg::new("chapters")
                .long("chapters")
                .short('c')
                .value_name("FILE")
                .value_parser(clap::builder::OsStringValueParser::new())
                .value_hint(clap::ValueHint::FilePath)
                .conflicts_with("whole-book")
                .help("Read book chapters from FILE (`-` reads stdin once); books create and overwrite routes only"),
        )
        .arg(dry_run_arg())
        .arg(super::force::force_arg())
        .arg(
            Arg::new("html")
                .long("html")
                .short('H')
                .value_name("FILE")
                .value_parser(clap::builder::OsStringValueParser::new())
                .help("Replay a page saved from a real browser (Save Page As, SingleFile); `-` reads stdin; forces the web-article route; refused for Spotify and Audible links"),
        )
        .arg(
            Arg::new("include-id")
                .long("include-id")
                .short('i')
                .action(ArgAction::SetTrue)
                .help("Embed the output filename stem as the marker id (URL targets always embed it)"),
        )
        .arg(
            Arg::new("json")
                .long("json")
                .short('j')
                .action(ArgAction::SetTrue)
                .requires("dry-run")
                .help("Print the dry-run as JSON (requires --dry-run); book creates include outline and book_birth, overwrites include book_overwrite"),
        )
        .arg(
            Arg::new("keep-intake")
                .long("keep-intake")
                .short('k')
                .action(ArgAction::SetTrue)
                .help("Leave the new PDF queued in xlib/ for a later bob ref scan instead of filing it into the library now"),
        )
        .arg(
            Arg::new("listen")
                .long("listen")
                .short('L')
                .action(ArgAction::SetTrue)
                .conflicts_with("audio")
                .conflicts_with("no-audio")
                .help("Narrate TARGET with highlights.listen_command and bind the episode as companion audio; refused for Audible books (already audio)"),
        )
        .arg(lib_dir_arg())
        .arg(
            Arg::new("name")
                .long("name")
                .short('N')
                .value_name("NAME")
                .help("Reference name: the PDF filename and the reference note written during intake [default: dated note stem for vault notes; otherwise derived from TARGET; for several URLs, the words their slugs share]"),
        )
        .arg(
            Arg::new("no-audio")
                .long("no-audio")
                .short('n')
                .action(ArgAction::SetTrue)
                .conflicts_with("audio")
                .help("Skip companion audio discovery and copy"),
        )
        .arg(
            Arg::new("output")
                .long("output")
                .short('o')
                .value_name("PDF")
                .value_parser(clap::builder::OsStringValueParser::new())
                .conflicts_with("ref-type")
                .conflicts_with("name")
                .help("Complete path for the generated PDF, including the .pdf filename; with several URLs, its filename is the reference name"),
        )
        .arg(
            Arg::new("parent")
                .long("parent")
                .short('P')
                .value_name("NOTE")
                .help("Area or project note that owns the reading task [vault notes use themselves or their nearest eligible ancestor; album tracks use their album's parent chain]"),
        )
        .arg(
            Arg::new("plain")
                .long("plain")
                .short('M')
                .action(ArgAction::SetTrue)
                .conflicts_with("closed")
                .help_heading("Vault notes")
                .help("Render a vault note as plain Markdown, without the snapshot view"),
        )
        .arg(
            Arg::new("section")
                .long("section")
                .short('S')
                .value_name("HEADING")
                .action(ArgAction::Append)
                .conflicts_with("plain")
                .help_heading("Vault notes")
                .help("Keep this album group and its subsections; repeat to select several"),
        )
        .arg(
            Arg::new("show-hidden")
                .long("show-hidden")
                .short('U')
                .action(ArgAction::SetTrue)
                .conflicts_with("plain")
                .help_heading("Vault notes")
                .help("Also print notes tagged #hide (album, track, and record editions hide them and count them by default)"),
        )
        .arg(
            Arg::new("published")
                .long("published")
                .short('p')
                .value_name("DATE")
                .help("Override the derived publish date (YYYY-MM-DD)"),
        )
        .arg(ref_dir_arg())
        .arg(super::relate_to::arg())
        .arg(
            Arg::new("status")
                .long("status")
                .short('s')
                .value_name("STATUS")
                .default_value(DEFAULT_STATUS)
                .value_parser([
                    "ready",
                    "next",
                    "wip",
                    "read",
                    "abandoned",
                    "legacy",
                ])
                .help("Lifecycle status embedded in the marker"),
        )
        .arg(
            Arg::new("title")
                .long("title")
                .short('T')
                .value_name("TITLE")
                .help("Override the derived title; for vault notes this is the exact PDF identity title"),
        )
        .arg(
            Arg::new("ref-type")
                .long("ref-type")
                .short('t')
                .value_name("DIR")
                .conflicts_with("output")
                .help("Single library subdirectory [default: notes for vault notes, chat for Markdown, papers for PDFs, blogs for web articles, podcasts for Spotify episodes, books for Audible books, videos for YouTube videos]"),
        )
        .arg(
            Arg::new("whole-book")
                .long("whole-book")
                .short('W')
                .action(ArgAction::SetTrue)
                .conflicts_with("chapters")
                .help("File a book as one classic reading task instead of a chapter project; books create and overwrite routes only"),
        )
        .arg(xlib_dir_arg())
        .after_help(
            "Targets:\n  Vault note route, wikilink, or in-vault Markdown path -> projected reading snapshot (default ref type notes)\n  Other Markdown file (.md) -> rendered with pandoc (default ref type chat)\n  Local PDF file (.pdf or %PDF- magic) -> stamped as-is (default ref type papers)\n  PDF URL (Content-Type PDF or sniffed %PDF-) -> downloaded, stamped as-is (default ref type papers)\n  arXiv paper URL (abs/html/pdf) -> PDF fetched from arxiv.org/pdf/<id>, metadata from the API (default ref type papers)\n  Spotify episode (open.spotify.com/episode/…, spotify:episode:…, spotify.link) -> episode dossier from Spotify's public metadata (default ref type podcasts); other Spotify links refuse\n  Audible book (audible.com/pd/…, any marketplace) -> book dossier from Audible's public catalog (default ref type books); other Audible links and Amazon product pages refuse\n  YouTube video (youtube.com/watch?v=…, youtu.be/…, /shorts/…, /live/…, /embed/…, youtube-nocookie.com/embed/…) -> Short poster or Long-Form video dossier (default ref type videos); channels, playlists, clips, and music.youtube.com refuse\n  Web article URL (HTML 2xx or 403/429/503) -> captured with the web-article engine into a Highlights-ready PDF (default ref type blogs)\n\nVault notes:\n  `TARGET` resolves like an Obsidian note link: exact vault-relative path, then a unique case-insensitive basename; `[[route|alias]]` is accepted. Existing filesystem paths keep precedence. Dot-directories, `_conflicts/`, `xlib/`, `lib/`, `lit_review/`, and shared excluded note directories are not snapshot notes. For an album track, the default walks its album's parent chain. Other vault notes default to themselves if they are eligible areas/projects, otherwise to the nearest eligible area/project in their `parent:` chain (up to eight links); if none exists, pass `-P`. Album tracks print as Track editions and default to `<album>_<field>_<key>_<YYMMDD>` using `BOB_NOW` when set; other names default to `<note-stem>_<YYMMDD>`. Titles use `-T`, frontmatter `title`, the first H1 outside fences/comments, then a humanized stem; the first H1 is removed only when it supplies the title. Closed tasks are counted and omitted, and schedule/work logs are condensed; `-C` restores closed tasks and full logs, and for albums also restores legacy `## Source` sections. Album, track, and record editions hide notes tagged `#hide` by default and count them; `-U` restores those notes. Date-only `[?]` ticklers become a compact Scheduled lane (This week / This month / Later); other blocked tasks stay under Waiting on. `-M` keeps today's plain Markdown renderer; for an album track it prints the stored page as written. When the track edition is unavailable, `-M` still prints that stored page under the ordinary `<note-stem>_<YYMMDD>` name and prints a warning. Both routes retain the vault-note parent, dated name, and `source_note` provenance. `-C`, `-M`, and `-U` require one vault-note TARGET. `-C` and `-M` conflict with each other; `-U` conflicts with `-M`. `-S` keeps named projected sections (for albums, the named group and its subsections; for parent-track editions, the named subtrack and its descendants; repeatable; an unknown name exits 2). Leaf-track editions have no sections. Before rendering, an eligible note keeps the exact text this print reads as a snapshot version (an album, track, or record keeps its album) and prints `snapshot: kept vN (<folder>)`, or `already kept vN` when the latest version holds that text and `would keep vN` in a dry run; `-o`, a same-day `-f overwrite`, and `-M` (except on a prose note) keep nothing, and reference, daily, period, bank, vault-root, and mail notes never keep; see `bob snapshots`. Dry run lists earlier snapshots of this note newest-first as `earlier: <stem> (<status>, N highlights)`; both dry run and a real create print `hint: earlier snapshot <stem> is still unread (0 highlights)` for each earlier snapshot that is still `ready` with 0 highlights, and never change those notes. Dry run (`-d`) shows the selected identity, parent, target, projection summary, and warnings without running xelatex or listen (pandoc may run once to collect local links); it ends with `writes: none`. Set BOB_HIGHLIGHTS_KEEP_WORKDIR=1 to retain projected Markdown, TeX, logs, fonts, and staged assets for debugging.\n  Examples: `bob ref create harbor_cranes`; `bob ref create '[[harbor_cranes]]' -d`; `bob ref create zk/some_idea -N idea_261016`; `bob ref create harbor_cranes -S Requirements`; `bob ref create harbor_cranes -C`; `bob ref create harbor_cranes -U`; `bob ref create harbor_cranes -M`; `bob ref create sase_blog_zettel -U`; `bob ref create harbor_cranes -L`; `bob ref create harbor_cranes -o ~/Desktop/harbor_cranes.pdf`; `bob ref create sase_blog_zettel/tracks/section/what`\n\nSeveral URLs:\n  With several URLs and no -N, bob names the reference after the words every URL's slug starts with, or failing that the folder they all share, ignoring dates, ids, part numbers, and filler. It needs two meaningful words (or one when the pages differ only by a part or page number); otherwise pass -N or -T. Several URLs must all be web article URLs. Collection capture is all-or-nothing and follows argument order; one reference takes at most 20 URLs. Merge material you'll read as one unit; capture an ongoing series part by part under the same -P.\n\nWeb articles:\n  Captures the article in reader mode and re-typesets it with a Bob-owned print template; it never prints the live page. The printed article is also saved as Markdown with its code/link catalog, so `bob ref code` and `bob ref links` work for web articles exactly as for Markdown-born references. A successful create files the PDF, reference note, and reading task now. If intake is kept or cannot run, `bob ref scan` can file the queued PDF later. A site that blocks headless browsers is retried headed automatically: on Linux under a private Xvfb display or in an off-screen window on macOS; hosts with no browser fail closed with a hint. `-H, --html FILE` replays a page saved from a real browser instead of fetching (`-` reads stdin) and forces the web-article route; Spotify and Audible links refuse it (exit 2) because bob reads episodes from Spotify's public episode metadata and books from Audible's public catalog. `-A, --author` and `-p, --published` override the derived author/publish date on every route. Environment: BOB_WEB_CLIP_ADAPTER replaces the adapter invocation; BOB_CHROME selects the browser executable; BOB_WEB_CLIP_TIMEOUT_SECS sets the adapter timeout in seconds (default 300); BOB_WEB_CLIP_KEEP_WORKDIR=1 keeps the scratch directory for debugging.\n\nListen:\n  `-L, --listen` narrates TARGET with `highlights.listen_command` (`BOB_HIGHLIGHTS_LISTEN_COMMAND` overrides), which must be `sase listen render ...` and write MP3 audio to `{audio}`; bob passes `{target}`, `{pdf}`, `{audio}`, and `{title}` as single arguments to `sase` itself — do not quote them — and streams the command output unchanged. A direct `sase-listen render ...` setting migrates automatically; wrappers, shell programs, chains, pipelines, redirections, and expansions need conversion to plain SASE render arguments. Preflights run first, the PDF is produced in private scratch, then the episode is bound beside the PDF; if the listen command fails nothing is written, and a failure after the episode exists keeps the scratch audio with a `kept:` line. If TARGET is already captured, `--listen` attaches the new episode and files it into the library with the existing PDF, or leaves it queued in `xlib/` when `-k` is set or intake cannot run. Vault-note `-L` passes the rendered `projected.md` as `{target}` and the rendered snapshot PDF as `{pdf}`; `-M` narrates the original Markdown. If this or an earlier episode is still queued for feed publishing, bob ends with a podcast-feed warning and recovery hint.\n\nAudio:\n  Create discovers audio as `--audio PATH`, then frontmatter `audio.episode_id` in the sase-listen library (Markdown only), then a sibling `<stem>_narration.md` hash matched against library manifests (`BOB_HIGHLIGHTS_AUDIO_LIBRARY`, then `highlights.audio_library`, then `$XDG_DATA_HOME/sase-listen/library`, then `~/.local/share/sase-listen/library`); `--no-audio` skips discovery. The copy lands beside the PDF with the source extension lowercased before the PDF is installed, reuses identical bytes, refuses different bytes without `--force`, and refuses when the mirrored library audio already exists. Only a companion already at the target's `<stem>.<ext>` counts as reused; audio beside the source is copied through the same rules.\n\nOutput:\n  Default target `<xlib-dir>/<ref-type>/<stem>.pdf`, becoming `<stem>_2`, `<stem>_3`, … when the name is taken by a different reference; the same reference refuses (`already captured` / `already queued`), and `-o, --output` keeps the exact path. `-o, --output` selects the complete path instead, including the filename (`.pdf` required, `~` expanded, cwd-relative). `--output` cannot be combined with `--ref-type` or `--name` because those only participate in default target derivation. For vault notes `-N` overrides the dated stem and `-i` follows the final collision-resolved stem; `-T` sets the exact identity title. Pandoc renders TOC/bookmarks for the legacy Markdown route and embeds the page-1 scan marker. Create files managed intake and library PDFs inline; `bob ref scan` drains queued PDFs and repairs notes or annotations. Other paths need `bob ref sync`. A `<div class=\"listen\">` card becomes a callout with a Play link when audio is bound. Same-document `#` links get a raised letter tag and a matching `↩ p. N` return pill under their target, dead ones render as plain text with a warning, and frontmatter `bob-return-links: false` turns this off. Tables whose cells hold prose print as single-column row records under `highlights.table_layout`, with a `tables:` line beside `links:`. Callouts print as tinted boxes; folds print open.\n\nRecapture:\n  `-f [MODE]`, `--force[=MODE]` changes what a repeated capture does. Bare `-f` means `--force=reread`; an explicit mode needs `=`: `--force=overwrite` or `-f=overwrite` (a glued `-foverwrite` is not a mode; it parses as `-f -o verwrite`). A `reread` or `overwrite` word directly after a bare `-f` is adopted as the mode (`-f overwrite URL` captures URL with overwrite); an explicit `=` value never adopts a following word. A bare TARGET that equals a mode, or is within edit distance 2 of one, refuses with exit 2: write `./overwrite` for a file and `[[overwrite]]` for a vault note. Bare `-f` on an already-captured source reads it again as `<stem>__vN` beside the earlier readings: the newest reading's parent and type become the defaults (explicit `-P`/`-t` win), `id` is stamped to the new stem, earlier audio is never inherited, and a `reread:` line prints where `renamed:` would; if the newest reading is ready with 0 highlights, both real and dry runs print `hint: <stem> is still ready with 0 highlights; -f overwrite would replace it instead`. An exact-URL-set collection rereads the same way in any URL order (several readings sharing one set count as one family); any partial overlap refuses under every mode. Bare `-f` on a fresh source captures it as usual. Without force the refusal names the next stem (`hint: -f read it again as <stem>__vN`). `-N` must name a reading of the same family (a free `-N` stays an ordinary capture) and selects the reading a later overwrite recaptures in place; `-o` on a captured reread exits 2. A library PDF as TARGET refuses even with `-f`: reread from its recorded `source_url` or the original file instead. `-L` without force still attaches to the captured set, while `-f -L` narrates the new reading and `-f overwrite -L` narrates the in-place replacement. `-f overwrite` on a filed Markdown file, original local PDF, same-day vault-note snapshot, or single-URL web capture (article, saved HTML, PDF URL, arXiv) replaces that reading in place, keeping the note, stem, id, and reading task; companion audio is preserved unless `-a` or `-L` replaces it, and `--no-audio` leaves it in place. `-s` is preserved unless passed explicitly. An exact collection URL-set overwrite replaces the selected reading in place in any URL order; use -N to select a reading. It uses that reading's parent and type by default, preserves its task and companion audio unless -a or -L replaces audio, and moves authored prose to ref_history/. A filed overwrite requires ingest to be enabled and a `-b` vault that matches `BOB_DIR`; otherwise it refuses with `intake_unavailable` instead of queueing. -o, -k, or a differing explicit -P or -t refuses before fetching; partial overlap still refuses under every mode. An explicit open -s cannot reopen an archived task, and a status overwrite cannot stamp refuses before rendering. Without a filed match overwrite exits 1. No force is needed for a URL recorded only by legacy notes without a Highlights PDF (it warns and captures a fresh copy) or for a new-day vault-note snapshot (an ordinary dated create). Queued-PDF, exact-output (`-o`), and companion-audio replacement keep working under either mode; replacing a queued PDF prints `replaced queued <path>`.\n\nBooks:\n  A newly filed `books` reference normally births a settled `book_<id>.md` project with a `^prj` reading-task owner, a chain of `#chapter` tasks, a `## Chapters` catalog in the reference note, and an immutable `chapters.json` source bundle. `-W, --whole-book` keeps the classic single reading task instead and creates no book project. `-c, --chapters FILE` files an authored outline (one chapter per line, 1-40 chapters always birth (empty or over-cap refuses with exit 2); `-` reads stdin once and cannot share the run with `-H -`). The two flags conflict. Both need a books reference (`-t books` or the Audible default, explicit overrides included); other types refuse, as do the article, podcast, collection, and meeting routes, exact `-o` output (birth files into the library), and `--listen` attach to an already-captured reading. On `-f overwrite`, a classic book promotes using the replacement source outline; `-c` supplies that outline explicitly and `-W` keeps a classic reading classic. A chaptered project refuses `-W` because overwrite does not convert it back to one whole-book task. Started or authored chapter work is preserved, with source-outline differences shown in the preview.\n  Without the flags, birth prefers first-party Audible chapters, then a confident source PDF outline, then a confident Markdown or vault-note heading outline, and otherwise files an empty project with one recovery warning. Markdown and vault-note dry runs classify headings directly without running pandoc. A dry run previews the full birth plan — project contents, chapter tasks and edges, reference embed/catalog/source pointer, and the parent catalog change — and `-j` adds the same plan as `book_birth` beside the additive `outline` object; dry runs leave the vault, queue intent, and chapter store untouched, and preview the same collision/parent refusals a write would report. `-k` and busy-lock retries keep an explicit choice after the source file or process is gone; a later `bob ref scan` drains it under the same identity, and `-f` rereads carry the flags to the new `<stem>__vN` reading.\n\nExamples:\n  bob ref create report.md -P sase\n  bob ref create harbor_cranes\n  bob ref create harbor_cranes -d\n  bob ref create zk/some_idea -M\n  bob ref create paper.pdf -t papers -P sase\n  bob ref create https://example.com/paper.pdf -N my_paper -P sase\n  bob ref create https://arxiv.org/abs/1706.03762 -d -P bob\n  bob ref create https://arxiv.org/abs/1706.03762 -L -P bob\n  bob ref create https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC -d -P sase\n  bob ref create https://www.audible.com/pd/1250834384 -d -P gtd\n  bob ref create https://www.youtube.com/watch?v=CikQoscoTsQ -d -P bob\n  bob ref create https://example.com/essay -H saved.html -P sase\n  bob ref create https://example.com/essay -A \"Jane Doe\" -p 2026-01-02 -d -P sase\n  bob ref create https://example.com/2024/01/tokio-internals-part-1 https://example.com/2024/02/tokio-internals-part-2 -L -P sase\n  bob ref create URL1 URL2 URL3 -N spotify_bg_agents -P sase",
        )
}

pub(super) fn run(matches: &ArgMatches, raw: &[OsString]) -> i32 {
    let code = run_create(matches, raw);
    super::listen_feed::print_deferred_notices();
    code
}

fn run_create(matches: &ArgMatches, raw: &[OsString]) -> i32 {
    let config = Config::from_matches(matches);
    // Decode `--force[=MODE]` before anything touches the vault: its
    // usage errors exit 2 like clap's own. An adopted mode word leaves
    // TARGET, so single-target versus collection dispatch sees the
    // adopted list.
    let decoded = match super::force::decode_force(matches, raw) {
        Ok(decoded) => decoded,
        Err(super::force::ForceDecodeError::StrayMode { word }) => {
            return report_create_error(
                CommandError::new(super::force::stray_mode_message(&word))
                    .with_exit_code(2),
            );
        }
        Err(super::force::ForceDecodeError::MissingTarget) => {
            return report_missing_target();
        }
    };
    // Validate the producer flags and `-R` before recovery, fetch, render,
    // or writes.
    let supplied_producer = match parse_cli_producer(matches) {
        Ok(producer) => producer,
        Err(error) => return report_create_error(error),
    };
    let relate_to = match RelateTo::from_matches(matches) {
        Ok(relate_to) => relate_to,
        Err(error) => return report_create_error(error),
    };
    // Recover an interrupted overwrite before dispatch: a pending intent
    // blocks even dry runs (which stay read-only) until a writing command
    // repairs the vault.
    match super::overwrite::recovery::recover_before_command(
        &config,
        matches.get_flag("dry-run"),
    ) {
        Ok(notice) => {
            if let Some(notice) = notice {
                eprintln!("{notice}");
            }
        }
        Err(error) => return report_create_error(error),
    }
    let (ingest_enabled, disabled_reason) =
        match super::intake::ingest_on_create() {
            Ok(setting) => setting,
            Err(error) => return report_create_error(error),
        };
    let keep_intake_reason = if matches.get_flag("keep-intake") {
        Some("requested with -k".to_string())
    } else if !ingest_enabled {
        Some(disabled_reason.to_string())
    } else {
        None
    };
    let force = decoded.mode;
    let targets = decoded.targets;
    if targets.len() > 1 {
        if matches.get_flag("closed")
            || matches.get_flag("plain")
            || matches.get_flag("show-hidden")
        {
            return report_create_error(
                CommandError::new(
                    "--closed, --plain, and --show-hidden require a single vault-note TARGET\nhint: pass one note route, such as `bob ref create harbor_cranes -d`",
                )
                .with_exit_code(2),
            );
        }
        return super::collection::run(
            matches,
            &config,
            &targets,
            keep_intake_reason,
            force,
        );
    }
    let mut target_os = targets.into_iter().next().expect("required by clap");
    // Normalize a Spotify TARGET once, before the recapture preflight and
    // every syntactic URL step: a URI becomes its canonical https URL and
    // a short link is resolved; -L, -H, and non-episodes refuse (exit 2).
    if let Some(raw) = target_os.to_str() {
        match super::spotify::prepare_create_target(
            raw,
            matches.get_flag("listen"),
            matches.get_one::<OsString>("html").is_some(),
            Some(&fetch_progress),
        ) {
            Ok(Some(url)) => target_os = OsString::from(url),
            Ok(None) => {}
            Err(error) => return report_create_error(error),
        }
    }
    // Normalize an Audible book TARGET once, before the recapture
    // preflight and every syntactic URL step: any spelling becomes its
    // canonical `https://www.<host>/pd/<ASIN>` URL; -L, -H, non-book
    // Audible paths, and Amazon product pages refuse (exit 2).
    if let Some(raw) = target_os.to_str() {
        match super::audible::prepare_create_target(
            raw,
            matches.get_flag("listen"),
            matches.get_one::<OsString>("html").is_some(),
        ) {
            Ok(Some(url)) => target_os = OsString::from(url),
            Ok(None) => {}
            Err(error) => return report_create_error(error),
        }
    }
    // Validate a YouTube TARGET once before preflight and network work:
    // `-L` and non-video YouTube paths refuse (exit 2), while supported
    // video links retain their raw spelling (including `?t=`).
    if let Some(raw) = target_os.to_str() {
        match super::youtube::prepare_create_target(
            raw,
            matches.get_flag("listen"),
        ) {
            Ok(Some(url)) => target_os = OsString::from(url),
            Ok(None) => {}
            Err(error) => return report_create_error(error),
        }
    }
    // Validate -N early for a clean error even though the planner
    // validates again.
    if let Some(name) = matches.get_one::<String>("name")
        && let Err(error) = super::clip_url::validate_name(name)
    {
        let styler = Styler::detect();
        eprintln!("{COMMAND_NAME}: {}: {error}", styler.red("error"));
        return 1;
    }
    let ref_type = matches.get_one::<String>("ref-type").cloned();
    if let Some(ref_type) = &ref_type
        && let Err(error) = validate_ref_type(ref_type)
    {
        let styler = Styler::detect();
        eprintln!("{COMMAND_NAME}: {}: {error}", styler.red("error"));
        return 1;
    }
    if let Some(published) = matches.get_one::<String>("published")
        && let Err(error) = super::clip_url::validate_published(published)
    {
        let styler = Styler::detect();
        eprintln!("{COMMAND_NAME}: {}: {error}", styler.red("error"));
        return 1;
    }
    if matches.contains_id("html")
        && matches.get_one::<OsString>("html").is_some()
        && {
            let raw = target_os.to_string_lossy();
            !super::target::looks_like_url(&raw)
        }
    {
        let styler = Styler::detect();
        eprintln!(
            "{COMMAND_NAME}: {}: --html requires an http(s) URL TARGET",
            styler.red("error")
        );
        return 1;
    }
    let mut prepared = match prepare_target(&config, &target_os) {
        Ok(target) => target,
        Err(error) => return report_create_error(error),
    };
    if !matches!(prepared, PreparedTarget::VaultNote { .. })
        && (matches.get_flag("closed")
            || matches.get_flag("plain")
            || matches.get_flag("show-hidden")
            || matches.get_many::<String>("section").is_some())
    {
        return report_create_error(
            CommandError::new(
                "--closed, --plain, --section, and --show-hidden require a vault-note TARGET\nhint: pass a note route, such as `bob ref create harbor_cranes -d`",
            )
            .with_exit_code(2),
        );
    }
    // Shared capture preflight: resolve duplicates and family defaults
    // before requiring -P, doing network work, or invoking adapters. A
    // filed family refuses here (no force carries the `-f` remedy with
    // the computed next stem). Local, single-URL, and exact-set collection
    // overwrite select the member in place. `-L` without force keeps the
    // legacy attach path, so it skips preflight.
    let capture = match preflight_before_parent(
        &config,
        &target_os,
        &prepared,
        matches,
        force,
        matches.get_flag("listen") && force.is_none(),
    ) {
        Ok(capture) => capture,
        Err(error) => {
            return report_create_error_for_target(error, &target_os);
        }
    };
    let parent_input = matches.get_one::<String>("parent").cloned();
    // Duplicate before parent: on non-vault-note routes a duplicate
    // refuses (exit 1) before a missing -P errors (exit 2). `-L` attach
    // never needs -P. A resolved reread or overwrite already passed its
    // preflight, so it skips this legacy check.
    if !matches!(prepared, PreparedTarget::VaultNote { .. })
        && parent_input.is_none()
        && matches!(capture, CaptureOutcome::Fresh)
        && let Some(code) = check_duplicate_before_parent(
            &config,
            &target_os,
            &prepared,
            matches,
            force,
            relate_to.as_ref(),
        )
    {
        return code;
    }
    let parent_input = matches.get_one::<String>("parent").cloned();
    let (parent, resolved_parent, parent_default_reason) =
        match resolve_parent_for_target(
            &config,
            &mut prepared,
            parent_input,
            &capture,
        ) {
            Ok(parent) => parent,
            Err(error) => return report_create_error(error),
        };
    // Family defaults lose to explicit flags: reread uses the newest
    // reading's type, overwrite uses the selected member's type, and
    // either fills in `-t` only when it is absent (explicit `-P`
    // already won inside parent resolution).
    let mut ref_type = matches.get_one::<String>("ref-type").cloned();
    if ref_type.is_none() {
        let default = capture
            .reread()
            .and_then(|preflight| preflight.defaults.ref_type.clone())
            .or_else(|| {
                capture
                    .overwrite()
                    .and_then(|selection| selection.defaults.ref_type.clone())
            });
        if let Some(default) = default {
            ref_type = Some(default);
        }
    }
    let explicit_status =
        if matches.value_source("status") == Some(ValueSource::CommandLine) {
            matches.get_one::<String>("status").cloned()
        } else {
            None
        };
    // Typed book-birth choice, parsed before any stdin consumer runs: `-c -`
    // reads stdin once, so it cannot share the run with `-H -`.
    let book_birth = match parse_book_birth_request(matches) {
        Ok(request) => request,
        Err(error) => return report_create_error(error),
    };
    // Book birth files into the vault library, which an exact `--output`
    // path bypasses; refuse the combination instead of ignoring it.
    if book_birth.is_some() && matches.get_one::<OsString>("output").is_some() {
        return report_create_error(
            CommandError::new(
                "-c/--chapters and -W/--whole-book file into the vault library; drop -o/--output or drop the book flags",
            )
            .with_exit_code(2),
        );
    }
    let producer = resolve_effective_producer(supplied_producer, &capture);
    let options = CreateOptions {
        audio: matches.get_one::<OsString>("audio").map(PathBuf::from),
        author: matches.get_one::<String>("author").cloned(),
        closed: matches.get_flag("closed"),
        dry_run: matches.get_flag("dry-run"),
        show_hidden: matches.get_flag("show-hidden"),
        force,
        html: matches.get_one::<OsString>("html").cloned(),
        include_id: matches.get_flag("include-id"),
        json: matches.get_flag("json"),
        quiet: false,
        keep_intake_reason,
        listen: matches.get_flag("listen"),
        name: matches.get_one::<String>("name").cloned(),
        no_audio: matches.get_flag("no-audio"),
        output: matches.get_one::<OsString>("output").map(PathBuf::from),
        plain: matches.get_flag("plain"),
        parent,
        parent_default_reason,
        resolved_parent,
        published: matches.get_one::<String>("published").cloned(),
        sections: matches
            .get_many::<String>("section")
            .map(|values| values.cloned().collect())
            .unwrap_or_default(),
        ref_type,
        status: matches
            .get_one::<String>("status")
            .expect("defaulted by clap")
            .clone(),
        explicit_status,
        title: matches.get_one::<String>("title").cloned(),
        capture,
        keep_intake: matches.get_flag("keep-intake"),
        book_birth,
        // One clock sample per run: the minute this create files its
        // reading task or book (`docs/task-instants.md` §Witness rule).
        birth_minute: Some(bob_env::current_datetime()),
        producer,
        relate_to,
    };

    match create_pdf(&config, &target_os, &mut prepared, &options) {
        Ok(()) => 0,
        Err(error) => report_create_error_for_target(error, &target_os),
    }
}

fn report_create_error(error: CommandError) -> i32 {
    let styler = Styler::detect();
    super::duplicate::report_error(COMMAND_NAME, error, &styler)
}

fn report_create_error_for_target(
    mut error: CommandError,
    target_os: &OsStr,
) -> i32 {
    if (error.message.starts_with("already captured:")
        || error.message.starts_with("already queued:"))
        && let Some(raw) = target_os.to_str()
        && let Some(video) = super::youtube::YouTubeLink::parse(raw)
            .and_then(|link| link.video().cloned())
        && let Some(seconds) = video.shared_at_seconds
    {
        let moment = super::youtube::moment_markdown_link(&video.id, seconds);
        error.message.push_str(&format!("\nhint: moment: {moment}"));
    }
    report_create_error(error)
}

/// Report the normal missing-TARGET usage error after an adopted mode
/// word emptied TARGET. Re-parsing the bare subcommand keeps the
/// usage, message, and exit code identical to clap's own error.
fn report_missing_target() -> i32 {
    match command().try_get_matches_from(["bob ref create"]) {
        Ok(_) => {
            let styler = Styler::detect();
            eprintln!(
                "{COMMAND_NAME}: {}: internal: expected a missing TARGET",
                styler.red("error")
            );
            1
        }
        Err(error) => {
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
    }
}

fn prepare_target(
    config: &Config,
    target_os: &OsStr,
) -> Result<PreparedTarget> {
    if target_os.to_str().is_some_and(target_mod::looks_like_url) {
        return Ok(PreparedTarget::Url);
    }
    let path = Path::new(target_os);
    if path.exists() {
        return match target_mod::resolve_local_target(path)? {
            target_mod::CreateSource::Markdown(path) => {
                let canonical = fs::canonicalize(&path).map_err(|error| {
                    CommandError::new(format!(
                        "resolve Markdown file {}: {error}",
                        path.display()
                    ))
                })?;
                let member = note_snapshot::vault_member_relative(
                    &config.bob_dir,
                    &canonical,
                );
                let utf8_identity = member.as_ref().is_some_and(|relative| {
                    relative.components().all(|component| {
                        component.as_os_str().to_str().is_some()
                    })
                });
                if !utf8_identity {
                    return Ok(PreparedTarget::Markdown(path));
                }
                let mut store = open_snapshot_store(config)?;
                let raw = path.to_str().ok_or_else(|| {
                    CommandError::new(format!(
                        "Markdown file path is not UTF-8: {}",
                        path.display()
                    ))
                })?;
                match note_snapshot::classify_target(&mut store, raw)
                    .map_err(|error| CommandError::new(error.to_string()))?
                {
                    note_snapshot::SnapshotTarget::VaultNote(note) => {
                        Ok(PreparedTarget::VaultNote { store, note })
                    }
                    note_snapshot::SnapshotTarget::PlainMarkdown(path) => {
                        Ok(PreparedTarget::Markdown(path))
                    }
                    note_snapshot::SnapshotTarget::Pdf(path) => {
                        Ok(PreparedTarget::Pdf(path))
                    }
                    note_snapshot::SnapshotTarget::OtherExistingFile(path) => {
                        Err(CommandError::new(format!(
                            "TARGET must be a Markdown file (.md), a PDF file, or an http(s) URL: {}",
                            path.display()
                        )))
                    }
                }
            }
            target_mod::CreateSource::LocalPdf(path) => {
                Ok(PreparedTarget::Pdf(path))
            }
            _ => Err(CommandError::new("unexpected target classification")),
        };
    }
    if target_os.to_str().is_none() {
        return Err(target_mod::resolve_local_target(path).unwrap_err());
    }
    let mut store = open_snapshot_store(config)?;
    match note_snapshot::classify_target(
        &mut store,
        target_os.to_str().expect("checked UTF-8 target"),
    )
    .map_err(|error| CommandError::new(error.to_string()))?
    {
        note_snapshot::SnapshotTarget::VaultNote(note) => {
            Ok(PreparedTarget::VaultNote { store, note })
        }
        note_snapshot::SnapshotTarget::PlainMarkdown(path) => {
            Ok(PreparedTarget::Markdown(path))
        }
        note_snapshot::SnapshotTarget::Pdf(path) => {
            Ok(PreparedTarget::Pdf(path))
        }
        note_snapshot::SnapshotTarget::OtherExistingFile(path) => {
            Err(CommandError::new(format!(
                "TARGET must be a Markdown file (.md), a PDF file, or an http(s) URL: {}",
                path.display()
            )))
        }
    }
}

fn open_snapshot_store(config: &Config) -> Result<note_snapshot::SourceStore> {
    note_snapshot::SourceStore::open(&config.bob_dir).map_err(|error| {
        CommandError::new(format!(
            "open vault source cache {}: {error}",
            config.bob_dir.display()
        ))
    })
}

fn resolve_parent_for_target(
    config: &Config,
    target: &mut PreparedTarget,
    parent_input: Option<String>,
    capture: &CaptureOutcome,
) -> Result<(
    String,
    Option<crate::native::parent_notes::ResolvedParent>,
    Option<String>,
)> {
    match target {
        PreparedTarget::VaultNote { store, note } => {
            if let Some(input) = parent_input {
                let resolved = crate::native::parent_notes::resolve_parent(
                    &config.bob_dir,
                    &input,
                )
                .map_err(|error| CommandError::new(error.message()))?;
                return Ok((resolved.route.clone(), Some(resolved), None));
            }
            // A same-day reread carries the newest reading's located task
            // residence as its parent default; overwrite uses the selected
            // member. Explicit `-P` already won above. The shared
            // preflight runs before parent resolution so the refusal
            // wins over the missing-parent error.
            if let Some((task_path, reason)) = family_parent_default(capture)
                && let Ok(resolved) =
                    crate::native::parent_notes::resolve_parent(
                        &config.bob_dir,
                        &task_path,
                    )
            {
                return Ok((
                    resolved.route.clone(),
                    Some(resolved),
                    Some(reason),
                ));
            }
            let Some(default) = note_snapshot::default_parent(store, note)
            else {
                return Err(missing_parent_error());
            };
            Ok((
                default.resolved.route.clone(),
                Some(default.resolved),
                Some(default.reason),
            ))
        }
        _ => {
            if let Some(input) = parent_input {
                let resolved = crate::native::parent_notes::resolve_parent(
                    &config.bob_dir,
                    &input,
                )
                .map_err(|error| CommandError::new(error.message()))?;
                return Ok((resolved.route.clone(), Some(resolved), None));
            }
            if let Some((task_path, reason)) = family_parent_default(capture)
                && let Ok(resolved) =
                    crate::native::parent_notes::resolve_parent(
                        &config.bob_dir,
                        &task_path,
                    )
            {
                return Ok((
                    resolved.route.clone(),
                    Some(resolved),
                    Some(reason),
                ));
            }
            Err(missing_parent_error())
        }
    }
}

fn family_parent_default(capture: &CaptureOutcome) -> Option<(String, String)> {
    match capture {
        CaptureOutcome::Reread(preflight) => {
            let task_path = preflight.defaults.parent.clone()?;
            Some((
                task_path.clone(),
                format!("newest reading's task in {task_path}"),
            ))
        }
        CaptureOutcome::Overwrite(selection) => {
            let task_path = selection.defaults.parent.clone()?;
            Some((
                task_path.clone(),
                format!("selected reading's task in {task_path}"),
            ))
        }
        CaptureOutcome::Fresh => None,
    }
}

pub(super) fn missing_parent_error() -> CommandError {
    CommandError::new(
        "--parent is required\nhint: pass -P <note>, for example `-P sase`; list area and project notes with `bob capture-targets`",
    )
    .with_exit_code(2)
}

/// Shared reread preflight for single-source routes, resolved before `-P`
/// is required and before any fetch or adapter work. Vault-note targets
/// compute their dated stem (honoring `BOB_NOW` and `-N`) here so the
/// refusal wins over the missing-parent error and rereads carry the
/// newest reading's parent default; new-day snapshots stay ordinary
/// dated creates.
fn preflight_before_parent(
    config: &Config,
    target_os: &OsString,
    prepared: &PreparedTarget,
    matches: &ArgMatches,
    force: Option<super::force::ForceMode>,
    skip_for_attach: bool,
) -> Result<CaptureOutcome> {
    if skip_for_attach {
        return Ok(CaptureOutcome::Fresh);
    }
    let name = matches.get_one::<String>("name").map(String::as_str);
    let output = matches.get_one::<OsString>("output").map(Path::new);
    match prepared {
        PreparedTarget::Url => {
            let raw = target_os.to_string_lossy().into_owned();
            let Ok((url, arxiv)) = super::target::resolve_url_syntactic(&raw)
            else {
                return Ok(CaptureOutcome::Fresh);
            };
            let recorded = sources_mod::collect_recorded_source_urls(config)
                .map_err(|error| CommandError::new(error.message.clone()))?;
            let rows = super::recapture::index_rows(config);
            let mut wanted = std::collections::BTreeSet::new();
            wanted.insert(url.dedupe_key.clone());
            if let Some(paper) = &arxiv {
                wanted.insert(paper.dedupe_key());
            }
            // Single-URL routes enable in-place overwrite; a filed family
            // with `--force=overwrite` selects its member here so later
            // stages refuse annotated targets before any fetch.
            super::recapture::preflight_for_url_outcome(
                config,
                &rows,
                &recorded,
                &wanted,
                name,
                output,
                force,
                &url.cleaned,
            )
        }
        PreparedTarget::Markdown(path) => {
            let canonical = match fs::canonicalize(path) {
                Ok(canonical) => canonical,
                Err(_) => return Ok(CaptureOutcome::Fresh),
            };
            let markdown = match fs::read_to_string(&canonical) {
                Ok(markdown) => markdown,
                Err(_) => return Ok(CaptureOutcome::Fresh),
            };
            let stem = match name {
                Some(name) => name.to_string(),
                None => {
                    match canonical.file_stem().and_then(|stem| stem.to_str()) {
                        Some(stem) => stem.to_string(),
                        None => return Ok(CaptureOutcome::Fresh),
                    }
                }
            };
            let identity_title = match extract_title(&markdown, &canonical) {
                Ok(title) => title,
                Err(_) => return Ok(CaptureOutcome::Fresh),
            };
            let rows = super::recapture::index_rows(config);
            super::recapture::preflight_for_stem(
                config,
                &rows,
                &stem,
                name,
                output,
                force,
                &identity_title,
                super::recapture::StemIdentity::Title(&identity_title),
            )
        }
        PreparedTarget::Pdf(path) => {
            // A library/intake PDF as TARGET is never a reread source:
            // copying highlights into the next reading is forbidden. The
            // identity check below keeps refusing (with `-L` attach), so
            // preflight stays out of its way.
            if let Ok(canonical) = fs::canonicalize(path) {
                let inside = super::relative_inside_canonical(
                    &canonical,
                    &config.lib_dir,
                )
                .is_some()
                    || super::relative_inside_canonical(
                        &canonical,
                        &config.xlib_dir,
                    )
                    .is_some();
                if inside {
                    return Ok(CaptureOutcome::Fresh);
                }
            }
            let canonical = match fs::canonicalize(path) {
                Ok(canonical) => canonical,
                Err(_) => return Ok(CaptureOutcome::Fresh),
            };
            let pdf_plan = match super::pdf_target::plan_local_pdf(
                &canonical,
                name,
                // Recapture identity is the source PDF's own title. `-T`
                // is the replacement title to stamp, not a new family key.
                None,
                matches.get_one::<String>("author").map(String::as_str),
                matches.get_one::<String>("published").map(String::as_str),
                None,
                None,
            ) {
                Ok(plan) => plan,
                Err(_) => return Ok(CaptureOutcome::Fresh),
            };
            let rows = super::recapture::index_rows(config);
            super::recapture::preflight_for_stem(
                config,
                &rows,
                &pdf_plan.stem,
                name,
                output,
                force,
                &pdf_plan.title,
                super::recapture::StemIdentity::Title(&pdf_plan.title),
            )
        }
        PreparedTarget::VaultNote { note, .. } => {
            // The dated stem is known without snapshot planning:
            // `<note-stem>_<YYMMDD>` from `BOB_NOW`, overridden by `-N`.
            // Same-day duplicates reread as `<dated-root>__vN`; a new day
            // keeps its ordinary dated create.
            let source_route = note.identity.route.clone();
            let source_stem = source_route
                .rsplit('/')
                .next()
                .filter(|stem| !stem.is_empty())
                .unwrap_or(source_route.as_str())
                .to_string();
            let snapshot_date = bob_env::current_datetime().date();
            let dated_stem =
                format!("{source_stem}_{}", snapshot_date.format("%y%m%d"));
            let stem = name.unwrap_or(dated_stem.as_str()).to_string();
            let title_fallback = matches
                .get_one::<String>("title")
                .filter(|title| !title.is_empty())
                .map(String::as_str)
                .unwrap_or(stem.as_str())
                .to_string();
            let rows = super::recapture::index_rows(config);
            super::recapture::preflight_for_stem(
                config,
                &rows,
                &stem,
                name,
                output,
                force,
                &title_fallback,
                super::recapture::StemIdentity::SourceNote(&source_route),
            )
        }
    }
}

/// Duplicate-before-parent pre-check for non-vault-note routes when `-P`
/// is missing: report an already-captured refusal (exit 1) instead of the
/// missing-parent error (exit 2), and run `-L` attach without a parent.
/// Returns `Some(exit code)` when the pre-check decided, `None` when the
/// caller should proceed to parent resolution.
fn check_duplicate_before_parent(
    config: &Config,
    target_os: &OsString,
    prepared: &PreparedTarget,
    matches: &ArgMatches,
    force: Option<super::force::ForceMode>,
    relate_to: Option<&RelateTo>,
) -> Option<i32> {
    let source_display = target_os.to_string_lossy().into_owned();
    let force_flag = force.is_some();
    let listen = matches.get_flag("listen");
    match prepared {
        PreparedTarget::Url => {
            let raw = target_os.to_string_lossy().into_owned();
            let Ok((url, arxiv)) = super::target::resolve_url_syntactic(&raw)
            else {
                return None;
            };
            let recorded =
                match sources_mod::collect_recorded_source_urls(config) {
                    Ok(recorded) => recorded,
                    Err(error) => {
                        return Some(report_create_error(CommandError::new(
                            error.message.clone(),
                        )));
                    }
                };
            let dedupe_key = match &arxiv {
                Some(paper) => paper.dedupe_key(),
                None => url.dedupe_key.clone(),
            };
            if listen
                && let Some(hit) = sources_mod::find_refusing_hit(
                    &recorded,
                    &dedupe_key,
                    None,
                    force_flag,
                )
            {
                let hit = super::recapture::newest_reading_hit(
                    config, &recorded, &hit,
                );
                let command = match super::listen::require_validated() {
                    Ok(command) => command,
                    Err(error) => {
                        return Some(report_create_error(
                            error.into_command_error(),
                        ));
                    }
                };
                if matches.get_one::<OsString>("chapters").is_some()
                    || matches.get_flag("whole-book")
                {
                    return Some(report_create_error(
                        CommandError::new(
                            "-c/--chapters and -W/--whole-book do not apply when --listen attaches to an already-captured reading; drop the book flags to bind audio, or capture a new reading first",
                        )
                        .with_exit_code(2),
                    ));
                }
                let attach =
                    match attach_mod::attach_for_dedupe_hit(config, &hit) {
                        Ok(attach) => attach,
                        Err(error) => return Some(report_create_error(error)),
                    };
                let (source_line, target_value) =
                    url_attach_lines(&url, &arxiv);
                let mut scratch =
                    match super::ScratchDir::create("create-attach") {
                        Ok(scratch) => scratch,
                        Err(error) => return Some(report_create_error(error)),
                    };
                let keep = if matches.get_flag("keep-intake") {
                    Some("requested with -k".to_string())
                } else {
                    None
                };
                let dry_run = matches.get_flag("dry-run");
                match attach_mod::run_attach(
                    config,
                    &command,
                    &attach,
                    &source_line,
                    &target_value,
                    dry_run,
                    keep.as_deref(),
                    relate_to,
                    &mut scratch,
                ) {
                    Ok(()) => return Some(0),
                    Err(error) => {
                        return Some(report_create_error(error));
                    }
                }
            }
            // Overwrite triage runs after `-L` attach (attach is not a
            // fresh capture) and before the plain refusal. An existing
            // exact-output file keeps the old replacement permission.
            if is_overwrite(force)
                && let Err(error) = triage_overwrite_url(
                    &recorded,
                    &dedupe_key,
                    &source_display,
                    matches
                        .get_one::<OsString>("output")
                        .map(std::path::Path::new),
                )
            {
                return Some(report_create_error(error));
            }
            match sources_mod::check_dedupe(
                config,
                &recorded,
                &dedupe_key,
                None,
                force_flag,
            ) {
                Ok(()) => None,
                Err(error) => Some(report_create_error_for_target(
                    CommandError::new(error.message.clone()),
                    target_os,
                )),
            }
        }
        PreparedTarget::Markdown(path) => check_markdown_stamp_before_parent(
            config,
            path,
            matches,
            force,
            &source_display,
        ),
        PreparedTarget::Pdf(path) => check_pdf_stamp_before_parent(
            config,
            path,
            matches,
            force,
            &source_display,
        ),
        PreparedTarget::VaultNote { .. } => None,
    }
}

fn check_markdown_stamp_before_parent(
    config: &Config,
    source: &Path,
    matches: &ArgMatches,
    force: Option<super::force::ForceMode>,
    source_display: &str,
) -> Option<i32> {
    // An existing exact-output file keeps the old replacement permission
    // under overwrite: skip the default-target duplicate probe and let
    // the exact-output planner decide.
    if is_overwrite(force) {
        match matches
            .get_one::<OsString>("output")
            .map(|output| super::stamp::exact_output_exists(Path::new(output)))
            .transpose()
        {
            Ok(Some(true)) => return None,
            Ok(_) => {}
            Err(error) => return Some(report_create_error(error)),
        }
    }
    let canonical = fs::canonicalize(source).ok()?;
    let markdown = fs::read_to_string(&canonical).ok()?;
    let stem = match matches.get_one::<String>("name") {
        Some(name) => super::clip_url::validate_name(name).ok()?,
        None => canonical
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::to_string)?,
    };
    let title = match matches.get_one::<String>("title") {
        Some(override_title) if !override_title.is_empty() => {
            override_title.clone()
        }
        _ => extract_title(&markdown, &canonical).ok()?,
    };
    let ref_type = matches
        .get_one::<String>("ref-type")
        .cloned()
        .unwrap_or_else(|| DEFAULT_MARKDOWN_REF_TYPE.to_string());
    if validate_ref_type(&ref_type).is_err() {
        return None;
    }
    let recorded = sources_mod::collect_recorded_source_urls(config).ok()?;
    let identity = DefaultTargetIdentity::Title(title.clone());
    // Keep a clone for the refusal title; the identity borrows it.
    let _ = &recorded;
    match plan_default_target(
        config,
        std::ffi::OsStr::new(&stem),
        &ref_type,
        force.is_some(),
        &identity,
    ) {
        Ok(plan) => {
            if is_overwrite(force) && !plan.target.exists() {
                return Some(report_create_error(nothing_to_overwrite(
                    source_display,
                )));
            }
            None
        }
        // The shared preflight already refused filed families with the
        // typed reread remedy (or the typed overwrite interim message),
        // so no string-matched overwrite fallback remains here.
        Err(error) => Some(report_create_error(error)),
    }
}

fn check_pdf_stamp_before_parent(
    config: &Config,
    source: &Path,
    matches: &ArgMatches,
    force: Option<super::force::ForceMode>,
    source_display: &str,
) -> Option<i32> {
    // An existing exact-output file keeps the old replacement permission
    // under overwrite: skip the default-target duplicate probe and let
    // the exact-output planner decide.
    if is_overwrite(force) {
        match matches
            .get_one::<OsString>("output")
            .map(|output| super::stamp::exact_output_exists(Path::new(output)))
            .transpose()
        {
            Ok(Some(true)) => return None,
            Ok(_) => {}
            Err(error) => return Some(report_create_error(error)),
        }
    }
    if let Err(error) = pdf_target_mod::check_local_pdf_identity(config, source)
    {
        // Only pre-empt the parent error for duplicates; other
        // library/intake placement errors still surface after `-P`. The
        // shared preflight already refused filed families with the typed
        // remedy, so no string-matched overwrite fallback remains here.
        if error.message.contains("already captured")
            || error.message.contains("already queued")
        {
            return Some(report_create_error(error));
        }
        return None;
    }
    let canonical = fs::canonicalize(source).ok()?;
    let pdf_plan = pdf_target_mod::plan_local_pdf(
        &canonical,
        matches.get_one::<String>("name").map(String::as_str),
        matches.get_one::<String>("title").map(String::as_str),
        matches.get_one::<String>("author").map(String::as_str),
        matches.get_one::<String>("published").map(String::as_str),
        None,
        None,
    )
    .ok()?;
    let ref_type = matches
        .get_one::<String>("ref-type")
        .cloned()
        .unwrap_or_else(|| DEFAULT_PDF_REF_TYPE.to_string());
    if validate_ref_type(&ref_type).is_err() {
        return None;
    }
    let recorded = sources_mod::collect_recorded_source_urls(config).ok()?;
    let identity = DefaultTargetIdentity::Title(pdf_plan.title.clone());
    let _ = &recorded;
    match plan_default_target(
        config,
        std::ffi::OsStr::new(&pdf_plan.stem),
        &ref_type,
        force.is_some(),
        &identity,
    ) {
        Ok(plan) => {
            if is_overwrite(force) && !plan.target.exists() {
                return Some(report_create_error(nothing_to_overwrite(
                    source_display,
                )));
            }
            None
        }
        // The shared preflight already refused filed families with the
        // typed reread remedy (or the typed overwrite interim message),
        // so no string-matched overwrite fallback remains here.
        Err(error) => Some(report_create_error(error)),
    }
}

pub(crate) fn pandoc_command() -> Option<OsString> {
    if let Some(command) =
        bob_env::var_os(ENV_PANDOC_COMMAND).filter(|value| !value.is_empty())
    {
        return Some(command);
    }

    let path = bob_env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|directory| directory.join("pandoc"))
        .find(|candidate| candidate.is_file())
        .map(PathBuf::into_os_string)
}

fn create_pdf(
    config: &Config,
    target_os: &OsString,
    prepared: &mut PreparedTarget,
    options: &CreateOptions,
) -> Result<()> {
    // With --listen the command is resolved and validated before any
    // fetch or render, so an unconfigured or invalid command fails
    // before vault work starts.
    let listen = match options.listen {
        true => Some(
            super::listen::require_validated()
                .map_err(|error| error.into_command_error())?,
        ),
        false => None,
    };
    let mut scratch = super::ScratchDir::create("create")?;
    let target_lossy = target_os.to_string_lossy().into_owned();
    let target_raw = target_lossy.as_str();
    // Syntactic classification first; URL dedupe runs before any fetch.
    if matches!(prepared, PreparedTarget::Url) {
        let (url, arxiv) = target_mod::resolve_url_syntactic(target_raw)?;
        let recorded = sources_mod::collect_recorded_source_urls(config)
            .map_err(|error| CommandError::new(error.message.clone()))?;
        let dedupe_key = match &arxiv {
            Some(paper) => paper.dedupe_key(),
            None => url.dedupe_key.clone(),
        };
        // A shared reread or overwrite preflight already selected the
        // family: it skips the attach path (a reread narrates a new
        // reading; an overwrite replaces in place) and both dedupe
        // probes. Legacy-only matches never produce a preflight.
        let selected =
            options.reread().is_some() || options.overwrite().is_some();
        if !selected
            && let Some(command) = &listen
            && let Some(hit) = sources_mod::find_refusing_hit(
                &recorded,
                &dedupe_key,
                None,
                options.force.is_some(),
            )
        {
            refuse_book_birth_for_attach(options)?;
            let hit =
                super::recapture::newest_reading_hit(config, &recorded, &hit);
            let attach = attach_mod::attach_for_dedupe_hit(config, &hit)?;
            let (source_line, target_value) = url_attach_lines(&url, &arxiv);
            return attach_mod::run_attach(
                config,
                command,
                &attach,
                &source_line,
                &target_value,
                options.dry_run,
                options.keep_intake_reason.as_deref(),
                options.relate_to.as_ref(),
                &mut scratch,
            );
        }
        // Overwrite triage runs after `-L` attach (attach is not a
        // fresh capture) and before any fetch or adapter work. A
        // selected reread or overwrite already passed triage at
        // preflight. An existing exact-output file keeps the old
        // replacement permission.
        if !selected && is_overwrite(options.force) {
            triage_overwrite_url(
                &recorded,
                &dedupe_key,
                target_raw,
                options.output.as_deref().map(std::path::Path::new),
            )?;
        }
        if !selected {
            check_dedupe_with_listen_hint(
                config,
                &recorded,
                &dedupe_key,
                None,
                options.force.is_some(),
            )?;
            // A URL recorded only by legacy notes without a Highlights PDF
            // warns here, before any fetch, and captures a fresh copy. The
            // arXiv and PDF routes share this key (`dedupe_key_for` is
            // arXiv-aware), so they must not warn again; the article route
            // is told the warning already fired.
            sources_mod::warn_for_legacy_hits(&sources_mod::legacy_hits(
                &recorded,
                &dedupe_key,
            ));
        }
        // A selected web overwrite proves eligibility before any fetch or
        // adapter work, so annotated or incompatible targets do no network
        // work. Dry runs stop here with the selected plan and `writes:
        // none`; the replacement title is known only after the fetch.
        if let Some(selection) = options.overwrite().cloned() {
            let (plan, request, replacing) =
                prepare_web_overwrite(config, options, &selection)?;
            let needs_replacement_outline =
                plan.ref_type == "books" && options.book_birth.is_none();
            if options.dry_run && !needs_replacement_outline {
                super::overwrite::local::print_dry_run(
                    &plan,
                    &plan.title,
                    replacing,
                    options.explicit_status.as_deref(),
                    options.json,
                    request.book_selection.as_ref(),
                );
                return Ok(());
            }
        }
        if options.html.is_some() {
            return create_article_route(config, url, options, listen.as_ref());
        }
        if let Some(paper) = arxiv {
            return create_arxiv_route(
                config,
                paper,
                url,
                &mut scratch,
                options,
                &recorded,
                listen.as_ref(),
            );
        }
        // A Spotify episode never reaches the article engine: its
        // dossier is built from Spotify's public episode metadata.
        // (`-L` and `-H` were refused when TARGET was prepared.)
        if let Some(episode) = podcast_route::spotify_episode(target_raw) {
            return podcast_route::create_podcast_route(
                config,
                episode,
                url,
                &mut scratch,
                options,
                &recorded,
            );
        }
        // An Audible book never reaches the article engine: its dossier
        // comes from the public catalog and first-party chapter metadata.
        if let Some(book) = audiobook_route::audible_book(target_raw) {
            return audiobook_route::create_audiobook_route(
                config,
                book,
                url,
                &mut scratch,
                options,
                &recorded,
            );
        }
        // A supported YouTube video never reaches the article engine: its
        // dossier comes from the bot-gate-resilient metadata ladder.
        if let Some(video) = youtube_route::youtube_video(target_raw) {
            return youtube_route::create_youtube_route(
                config,
                video,
                url,
                &mut scratch,
                options,
                &recorded,
            );
        }
        match target_mod::fetch_and_route(
            url.clone(),
            &scratch,
            Some(&fetch_progress),
        )? {
            target_mod::CreateSource::PdfUrl {
                url,
                downloaded,
                final_url,
            } => {
                return create_pdf_url_route(
                    config,
                    url,
                    downloaded,
                    final_url,
                    &mut scratch,
                    options,
                    &recorded,
                    listen.as_ref(),
                );
            }
            target_mod::CreateSource::WebArticle { url } => {
                return create_article_route(
                    config,
                    url,
                    options,
                    listen.as_ref(),
                );
            }
            _ => {
                return Err(CommandError::new(
                    "unexpected target classification",
                ));
            }
        }
    }
    match prepared {
        PreparedTarget::VaultNote { store, note } => create_vault_note_route(
            config,
            store,
            note.clone(),
            &mut scratch,
            options,
            listen.as_ref(),
            target_raw,
        ),
        PreparedTarget::Markdown(path) => create_markdown_route(
            config,
            path,
            &mut scratch,
            options,
            listen.as_ref(),
            target_raw,
        ),
        PreparedTarget::Pdf(path) => create_local_pdf_route(
            config,
            path,
            &mut scratch,
            options,
            listen.as_ref(),
            target_raw,
        ),
        PreparedTarget::Url => {
            Err(CommandError::new("unexpected target classification"))
        }
    }
}

/// The attach report's source line plus the `{target}` listen value for
/// a URL that hit dedupe before any fetch.
fn url_attach_lines(
    url: &super::clip_url::WebUrl,
    arxiv: &Option<super::arxiv::ArxivPaper>,
) -> (String, String) {
    match arxiv {
        Some(paper) => (
            format!("source: {} (arXiv {})", paper.abs_url(), paper.full_id()),
            url.cleaned.clone(),
        ),
        None => (format!("source: {}", url.cleaned), url.cleaned.clone()),
    }
}

/// A display-only [`AudioCopyPlan`] for a planned listen episode, so
/// dry runs and reports share the `audio: … (from --listen)` line.
fn listen_audio_plan(flow: &super::listen::ListenFlow) -> AudioCopyPlan {
    AudioCopyPlan {
        source: flow.scratch_audio.clone(),
        dest: flow.dest.clone(),
        library_dest: flow.library_dest.clone(),
        origin: "--listen".to_string(),
        reused: false,
    }
}

/// Recovery hint for a post-listen install failure: rebind the kept
/// episode explicitly.
fn bind_create_hint(target_display: &str, scratch_audio: &Path) -> String {
    format!(
        "bind it with bob ref create {target_display} --audio {}",
        scratch_audio.display()
    )
}

/// Stamp the PDF into scratch *before* the listen, then run the listen,
/// re-check collisions, install the audio, and install the stamped PDF.
/// Stamping first fails fast before the paid render and leaves no orphan
/// audio when it fails. `{pdf}` stays the unstamped scratch copy.
#[allow(clippy::too_many_arguments)]
fn stamp_listen_and_install_pdf(
    scratch: &mut super::ScratchDir,
    target_plan: &TargetPlan,
    command: &super::listen::ListenCommand,
    flow: &super::listen::ListenFlow,
    listen_target: &str,
    listen_pdf: &std::path::Path,
    listen_title: &str,
    hint_source: &str,
    stamp_source: &Path,
    marker: &str,
    info: &PdfInfo,
    force: bool,
) -> Result<usize> {
    // Fail fast before the paid render: no audio exists yet, so a stamp
    // failure is a plain error with nothing to clean up.
    let (stamped, page_count) = pdf_target_mod::stamp_pdf_to_scratch(
        stamp_source,
        scratch,
        marker,
        info,
    )?;
    let values = super::listen::ListenValues {
        target: listen_target.to_string(),
        pdf: listen_pdf.to_path_buf(),
        audio: flow.scratch_audio.clone(),
        title: listen_title.to_string(),
    };
    super::listen::run_listen(command, &values)
        .map_err(|error| error.into_command_error())?;
    // The vault may have changed during a long listen.
    if let Err(error) = super::refuse_target_collisions(
        &target_plan.target,
        &target_plan.sidecar,
        &target_plan.workflow,
        force,
    ) {
        return Err(super::listen::post_listen_error(
            scratch,
            &flow.scratch_audio,
            error.to_string(),
            bind_create_hint(hint_source, &flow.scratch_audio),
        ));
    }
    // The episode and the staged PDF install together inside the granted
    // boundary, so a hold keeps the scratch audio with its rebind hint
    // and publishes neither.
    let session = super::marker_write::MarkerWriteSession::for_explicit_write()
        .map_err(|error| {
            super::listen::post_listen_error(
                scratch,
                &flow.scratch_audio,
                error.to_string(),
                bind_create_hint(hint_source, &flow.scratch_audio),
            )
        })?;
    super::publish::install_staged_pdf_with_listen(
        &session,
        &stamped,
        &target_plan.target,
        None,
        flow,
        force,
        page_count,
    )
    .map_err(|error| {
        super::listen::post_listen_error(
            scratch,
            &flow.scratch_audio,
            error.to_string(),
            bind_create_hint(hint_source, &flow.scratch_audio),
        )
    })
}

fn overwrite_request(
    options: &CreateOptions,
    replacement_audio_path: Option<String>,
) -> OverwriteRequest {
    OverwriteRequest {
        name: options.name.clone(),
        output: options.output.clone(),
        keep_intake: options.keep_intake,
        intake_disabled_reason: if options.keep_intake {
            None
        } else {
            options.keep_intake_reason.clone()
        },
        explicit_ref_type: options.ref_type.clone(),
        resolved_parent: options
            .resolved_parent
            .as_ref()
            .map(|parent| parent.route.clone()),
        replacement_audio_path,
        explicit_status: options.explicit_status.clone(),
        explicit_title: options.title.clone(),
        replacement_title: None,
        dry_run: options.dry_run,
        planned_source_store: None,
        clear_source_markdown: false,
        producer: None,
        meeting_recap: None,
        book_birth: options.book_birth.clone(),
        book_selection: None,
        book_created_timestamp: None,
    }
}

/// How an overwrite treats the write-once source store.
pub(super) enum OverwriteSourcePolicy<'a> {
    /// Markdown or web-article replacement: stage a new or reused store.
    Save { bytes: &'a [u8] },
    /// PDF URL, arXiv, local PDF, or web fallback: clear `source_markdown`.
    Clear,
}

fn replacing_audio(options: &CreateOptions) -> bool {
    options.listen || options.audio.is_some()
}

pub(super) fn prepare_local_overwrite(
    config: &Config,
    options: &CreateOptions,
    selection: &OverwriteSelection,
) -> Result<(OverwritePreflight, OverwriteRequest, bool)> {
    prepare_local_overwrite_with_book_selection(
        config,
        options,
        selection,
        OverwriteSourcePolicy::Clear,
        None,
        None,
    )
}

fn prepare_local_overwrite_with_book_selection(
    config: &Config,
    options: &CreateOptions,
    selection: &OverwriteSelection,
    source: OverwriteSourcePolicy<'_>,
    book_selection: Option<crate::native::books::BookBirthSelection>,
    replacement_title: Option<&str>,
) -> Result<(OverwritePreflight, OverwriteRequest, bool)> {
    let mut request = overwrite_request(options, None);
    request.replacement_title = replacement_title.map(str::to_string);
    request
        .book_birth
        .get_or_insert(crate::native::books::BookBirthRequest::Automatic);
    request.book_selection = Some(match book_selection {
        Some(selection) => selection,
        None => overwrite_book_selection(
            options,
            crate::native::books::BookSourceKind::Other,
            None,
            None,
        )?,
    });
    let member = selection.family.selected_member();
    let clock = super::note::capture_clock();
    let date = clock.date;
    let replacing = replacing_audio(options);
    match &source {
        OverwriteSourcePolicy::Clear => {
            request.clear_source_markdown = true;
        }
        OverwriteSourcePolicy::Save { .. } => {}
    }
    let preview = super::overwrite::prepare(config, member, &request, &date)
        .map_err(|refusal| refusal.command_error())?;
    check_book_birth_ref_type(&preview.ref_type, options)?;
    if let OverwriteSourcePolicy::Save { bytes, .. } = &source {
        request.planned_source_store =
            Some(super::source_store::PlannedSourceStore::for_bytes(
                &preview.ref_type,
                &preview.member.stem,
                bytes,
            ));
    }
    let reprepare = replacing || request.planned_source_store.is_some();
    if replacing {
        request.replacement_audio_path =
            Some(overwrite_audio_destination(&preview, options));
    }
    if reprepare {
        let plan = super::overwrite::prepare(config, member, &request, &date)
            .map_err(|refusal| refusal.command_error())?;
        Ok((with_capture_options(plan, options), request, replacing))
    } else {
        Ok((with_capture_options(preview, options), request, false))
    }
}

fn with_capture_options(
    mut plan: OverwritePreflight,
    options: &CreateOptions,
) -> OverwritePreflight {
    plan.producer = options.producer.clone();
    plan.relate_to = options.relate_to.clone();
    plan
}

fn overwrite_book_selection(
    options: &CreateOptions,
    kind: crate::native::books::BookSourceKind,
    audible: Option<&crate::native::books::BookOutline>,
    pdf: Option<&crate::native::books::BookOutline>,
) -> Result<crate::native::books::BookBirthSelection> {
    let request = options
        .book_birth
        .clone()
        .unwrap_or(crate::native::books::BookBirthRequest::Automatic);
    crate::native::books::select_source(&request, kind, audible, pdf)
        .map_err(CommandError::new)
}

/// Shared read-only overwrite plan for the single-URL web routes. The
/// request, preview, and replacement-audio destination work exactly as
/// for local routes; only the renderer that consumes the staged PDF
/// differs.
fn prepare_web_overwrite(
    config: &Config,
    options: &CreateOptions,
    selection: &OverwriteSelection,
) -> Result<(OverwritePreflight, OverwriteRequest, bool)> {
    if options.book_birth.is_none() {
        let mut request = overwrite_request(options, None);
        request.clear_source_markdown = true;
        let member = selection.family.selected_member();
        let clock = super::note::capture_clock();
        let plan =
            super::overwrite::prepare(config, member, &request, &clock.date)
                .map_err(|refusal| refusal.command_error())?;
        return Ok((
            with_capture_options(plan, options),
            request,
            replacing_audio(options),
        ));
    }
    prepare_local_overwrite(config, options, selection)
}

fn overwrite_audio_destination(
    plan: &OverwritePreflight,
    options: &CreateOptions,
) -> String {
    // A replacement lands at the library stem with its own extension, so
    // `-a clip.m4a` publishes `report.m4a` instead of landing in the old
    // `report.mp3`. The old companion is deleted in the same transaction.
    // `--listen` always renders MP3; an explicit `--audio` keeps its
    // (lowercased) extension.
    let replacement_ext = options
        .audio
        .as_ref()
        .and_then(|source| source.extension())
        .and_then(OsStr::to_str)
        .filter(|ext| !ext.is_empty())
        .map(|ext| ext.to_ascii_lowercase())
        .or_else(|| options.listen.then(|| "mp3".to_string()));
    if let Some(ext) = replacement_ext {
        return Path::new(&plan.pdf_path)
            .with_extension(ext)
            .to_string_lossy()
            .replace('\\', "/");
    }
    if let Some(existing) = &plan.audio_path {
        return existing.clone();
    }
    super::overwrite::local::replacement_audio_destination(plan)
}

pub(super) fn stamp_overwrite_source(
    config: &Config,
    plan: &OverwritePreflight,
    options: &CreateOptions,
    source: &Path,
    scratch: &mut super::ScratchDir,
    title: &str,
    extra_fields: Vec<(&str, MarkerValue)>,
    info: &PdfInfo,
) -> Result<PathBuf> {
    let existing = super::overwrite::local::marker_from_pdf(
        &config.bob_dir.join(&plan.pdf_path),
    )
    .ok();
    let status = super::overwrite::local::stamp_status(
        plan,
        options.explicit_status.as_deref(),
        existing.as_ref().map(|marker| marker.status.as_str()),
    );
    let captured = super::note::capture_clock().stamp;
    let mut extras = extra_fields;
    super::push_producer_extras(&mut extras, options.producer.as_ref());
    // `keep_user_fields = keep`: carry the old aliases, topics, and
    // research into the replacement marker whenever the new capture does
    // not supply them. An explicit capture-supplied value wins.
    for (key, value) in &plan.user_fields {
        if !extras.iter().any(|(present, _)| *present == key.as_str()) {
            extras.push((key.as_str(), value.clone()));
        }
    }
    extras.push((FIELD_CAPTURED, MarkerValue::String(captured)));
    let marker = compose_marker(
        &status,
        &options.parent,
        title,
        Some(&plan.member.stem),
        &extras,
    )?;
    let (stamped, _) =
        pdf_target_mod::stamp_pdf_to_scratch(source, scratch, &marker, info)?;
    Ok(stamped)
}

pub(super) fn stage_overwrite_audio(
    options: &CreateOptions,
    plan: &OverwritePreflight,
    request: &OverwriteRequest,
    scratch: &mut super::ScratchDir,
    listen: Option<&super::listen::ListenCommand>,
    listen_target: &str,
    listen_pdf: &Path,
    title: &str,
) -> Result<Option<StagedAudio>> {
    let destination = match &request.replacement_audio_path {
        Some(path) => path.clone(),
        None => return Ok(None),
    };
    if let Some(command) = listen {
        let private = scratch.path().join(format!("{}.mp3", plan.member.stem));
        let values = super::listen::ListenValues {
            target: listen_target.to_string(),
            pdf: listen_pdf.to_path_buf(),
            audio: private.clone(),
            title: title.to_string(),
        };
        super::listen::run_listen(command, &values)
            .map_err(|error| error.into_command_error())?;
        return Ok(Some(StagedAudio {
            private_path: private,
            destination,
        }));
    }
    if let Some(source) = &options.audio {
        let ext = source
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or("mp3")
            .to_ascii_lowercase();
        let private = scratch.path().join(format!("audio.{ext}"));
        fs::copy(source, &private).map_err(|error| {
            CommandError::new(format!(
                "stage replacement audio {}: {error}",
                source.display()
            ))
        })?;
        return Ok(Some(StagedAudio {
            private_path: private,
            destination,
        }));
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finish_local_overwrite(
    config: &Config,
    options: &CreateOptions,
    plan: &OverwritePreflight,
    request: &OverwriteRequest,
    staged_pdf: PathBuf,
    audio: Option<StagedAudio>,
    title: &str,
    replacing: bool,
    scratch: &mut super::ScratchDir,
    rebind_source: &str,
    source_store: Option<super::source_store::StagedStoreFiles>,
) -> Result<()> {
    // A finished narration survives every later failure: marker extraction
    // and execution run under the preservation path so a corrupt stage or
    // failed transaction keeps the episode with a rebind hint.
    let listen_audio = (options.listen && audio.is_some())
        .then(|| audio.as_ref().map(|staged| staged.private_path.clone()))
        .flatten();
    let staged_path = staged_pdf.clone();
    let result = (|| -> std::result::Result<
        super::overwrite::execute::OverwriteResult,
        CommandError,
    > {
        let marker =
            super::overwrite::local::marker_from_pdf(&staged_path)?;
        super::overwrite::execute::execute(
            config,
            plan,
            request,
            StagedOverwrite {
                private_pdf: staged_path,
                audio,
                marker,
                source_store,
            },
        )
    })();
    let result = match (result, listen_audio) {
        (Err(error), Some(kept)) => {
            return Err(super::listen::post_listen_error(
                scratch,
                &kept,
                error.to_string(),
                bind_create_hint(
                    &format!("{rebind_source} -f overwrite"),
                    &kept,
                ),
            ));
        }
        (result, _) => result?,
    };
    if let Some(wanted) = &options.relate_to {
        wanted.warn_task_exists();
    }
    super::overwrite::local::print_success(
        plan,
        &result,
        title,
        replacing
            .then_some(
                request
                    .replacement_audio_path
                    .as_deref()
                    .or(plan.audio_path.as_deref()),
            )
            .flatten(),
        super::overwrite::local::kept_closed_task(
            plan,
            options.explicit_status.as_deref(),
        ),
    );
    Ok(())
}

fn overwrite_local_pdf(
    config: &Config,
    canonical: &Path,
    pdf_plan: &pdf_target_mod::PdfPlan,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
    selection: &OverwriteSelection,
) -> Result<()> {
    let pdf_outline =
        crate::native::books::sources::pdf_toc::from_pdf_path(canonical);
    let book_selection = overwrite_book_selection(
        options,
        crate::native::books::BookSourceKind::Pdf,
        None,
        Some(&pdf_outline),
    )?;
    let (plan, request, replacing) =
        prepare_local_overwrite_with_book_selection(
            config,
            options,
            selection,
            OverwriteSourcePolicy::Clear,
            Some(book_selection),
            Some(&pdf_plan.title),
        )?;
    let library_pdf = config.bob_dir.join(&plan.pdf_path);
    pdf_target_mod::refuse_marked_pdf(canonical, Some(&library_pdf))?;
    let title = pdf_plan.title.as_str();
    if options.dry_run {
        super::overwrite::local::print_dry_run(
            &plan,
            title,
            replacing,
            options.explicit_status.as_deref(),
            options.json,
            request.book_selection.as_ref(),
        );
        return Ok(());
    }
    let mut extras = Vec::new();
    if let Some(author) = &pdf_plan.author {
        extras.push(("author", MarkerValue::String(author.clone())));
    }
    if let Some(published) = &pdf_plan.published {
        extras.push(("published", MarkerValue::String(published.clone())));
    }
    let info = PdfInfo {
        title: Some(pdf_plan.title.clone()),
        author: pdf_plan.author.clone(),
    };
    let stamped = stamp_overwrite_source(
        config, &plan, options, canonical, scratch, title, extras, &info,
    )?;
    let audio = stage_overwrite_audio(
        options,
        &plan,
        &request,
        scratch,
        listen,
        &canonical.display().to_string(),
        &stamped,
        title,
    )?;
    finish_local_overwrite(
        config,
        options,
        &plan,
        &request,
        stamped,
        audio,
        title,
        replacing,
        scratch,
        &canonical.display().to_string(),
        None,
    )
}

/// Shared Markdown / `-M` overwrite `files:` plan. Human dry-run only;
/// JSON book previews omit it so `-d -j` stays parseable.
fn overwrite_files_line(
    source: &Path,
    markdown: &str,
    vault_root: &Path,
    scratch: &Path,
    ref_type: &str,
    stem: &str,
) -> Option<String> {
    super::local_links::dry_run_line_with_carry(
        pandoc_command().as_deref(),
        source,
        markdown,
        vault_root,
        scratch,
        Some((ref_type, stem, markdown.as_bytes())),
    )
}

fn overwrite_markdown(
    config: &Config,
    source: &Path,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
    selection: &OverwriteSelection,
) -> Result<()> {
    validate_markdown_path(source)?;
    let canonical = fs::canonicalize(source).map_err(|error| {
        CommandError::new(format!(
            "resolve Markdown file {}: {error}",
            source.display()
        ))
    })?;
    let markdown = fs::read_to_string(&canonical).map_err(|error| {
        CommandError::new(format!(
            "read Markdown file {} as UTF-8: {error}",
            canonical.display()
        ))
    })?;
    let title = match &options.title {
        Some(override_title) if !override_title.is_empty() => {
            override_title.clone()
        }
        _ => extract_title(&markdown, &canonical)?,
    };
    let book_selection = overwrite_book_selection(
        options,
        crate::native::books::BookSourceKind::Markdown,
        None,
        Some(&crate::native::books::sources::markdown::from_markdown(
            &markdown,
        )),
    )?;
    let (mut plan, mut request, replacing) =
        prepare_local_overwrite_with_book_selection(
            config,
            options,
            selection,
            OverwriteSourcePolicy::Save {
                bytes: markdown.as_bytes(),
            },
            Some(book_selection),
            Some(&title),
        )?;
    if options.dry_run {
        let files_line = overwrite_files_line(
            &canonical,
            &markdown,
            &config.bob_dir,
            scratch.path(),
            plan.ref_type.as_str(),
            plan.member.stem.as_str(),
        );
        super::overwrite::local::print_dry_run_with_source(
            &plan,
            &title,
            replacing,
            options.explicit_status.as_deref(),
            options.json,
            request.book_selection.as_ref(),
            None,
            files_line.as_deref(),
        );
        return Ok(());
    }
    let author = options.author.clone().filter(|value| !value.is_empty());
    let published = options.published.clone().filter(|value| !value.is_empty());
    let dummy_target = scratch.path().join("overwrite.pdf");
    let create_plan = CreatePlan {
        source: canonical.display().to_string(),
        source_kind: "markdown",
        target: dummy_target.clone(),
        sidecar: dummy_target.with_extension("md"),
        workflow: TargetWorkflow::External,
        stem: plan.member.stem.clone(),
        ref_type: plan.ref_type.clone(),
        renamed_from: None,
        replaces_queued: false,
        title: title.clone(),
        title_source: "markdown",
        author: author.clone(),
        published: published.clone(),
        summary: None,
        producer: options.producer.clone(),
        pdf_agent_credit: true,
        source_url: None,
        source_note: None,
        source_markdown: Some(markdown.clone()),
        captured: Some(super::note::capture_clock().stamp),
        hidden_notes: None,
        id: Some(plan.member.stem.clone()),
        marker: String::new(),
        audio: None,
        page_count_hint: None,
    };
    let pandoc = pandoc_command().ok_or_else(|| {
        CommandError::new(format!(
            "pandoc command not found; install pandoc or set {ENV_PANDOC_COMMAND}"
        ))
    })?;
    let audio_uri = overwrite_play_uri(config, &plan, &request)?;
    let render_path = scratch.path().join("render.pdf");
    let frozen_source = freeze_markdown_source(&create_plan, scratch.path())?;
    let (layout_default, prose_words) = table_layout_settings()?;
    let mut filters =
        write_render_filters(scratch.path(), &layout_default, prose_words)?;
    let diagram_pass = super::diagrams::prepare(
        Some(pandoc.as_os_str()),
        super::diagrams::DiagramSource::Path(&frozen_source),
        super::diagrams::DiagramRoute {
            reader: super::diagrams::DiagramReader::Inferred,
            text_width_pt: GENERIC_DIAGRAM_TEXT_WIDTH_PT,
            text_height_pt: GENERIC_DIAGRAM_TEXT_HEIGHT_PT,
        },
        scratch.path(),
        Path::new(&create_plan.source).parent(),
    );
    filters.diagrams = diagram_pass.filter.clone();
    let local_links_pass = attach_local_links(
        Some(pandoc.as_os_str()),
        &frozen_source,
        Path::new(&create_plan.source),
        create_plan.source_markdown.as_deref().unwrap_or(""),
        &config.bob_dir,
        scratch.path(),
        &mut filters,
        Some((
            plan.ref_type.as_str(),
            plan.member.stem.as_str(),
            markdown.as_bytes(),
        )),
    );
    if let Some(planned) = request.planned_source_store.as_mut() {
        planned.carried_rel_paths = local_links_pass
            .carry
            .as_ref()
            .map(super::local_links::carry::CarryPlan::relative_paths)
            .unwrap_or_default();
        plan = super::overwrite::prepare(
            config,
            selection.family.selected_member(),
            &request,
            &plan.planned_date,
        )
        .map_err(|refusal| refusal.command_error())?;
    }
    let reports = render_temp_pdf_from(
        &pandoc,
        &create_plan,
        &render_path,
        &filters,
        audio_uri.as_deref(),
        Some(&frozen_source),
        Some(&config.bob_dir),
    )?;
    if plan.ref_type == "books" {
        // Freeze the preview's chapter identities: Markdown/vault-note
        // dry runs classify headings without running pandoc, so the locked
        // execution must not replace those tasks with a different
        // rendered-PDF outline. Only the creation timestamp is frozen here;
        // locator enrichment from the rendered PDF is not claimed, so the
        // preview never promises different tasks than execution.
        if let Some(overlay) = &plan.book {
            request.book_created_timestamp =
                Some(overlay.created_timestamp.clone());
        }
        let planned_date = plan.planned_date.clone();
        plan = super::overwrite::prepare(
            config,
            selection.family.selected_member(),
            &request,
            &planned_date,
        )
        .map_err(|refusal| refusal.command_error())?;
    }
    let mut extras = Vec::new();
    if let Some(author) = &author {
        extras.push(("author", MarkerValue::String(author.clone())));
    }
    if let Some(published) = &published {
        extras.push(("published", MarkerValue::String(published.clone())));
    }
    let stamped = stamp_overwrite_source(
        config,
        &plan,
        options,
        &render_path,
        scratch,
        &title,
        extras,
        &PdfInfo::default(),
    )?;
    let mut source_store = stage_overwrite_source_store(
        config,
        &plan,
        scratch.path(),
        markdown.as_bytes(),
        "markdown",
        canonical.display().to_string(),
        None,
        None,
        None,
        &stamped,
        &reports.code_catalog,
        None,
        super::source_store::StoreCatalogExtras {
            files: catalog_files(&local_links_pass),
            source_repo: local_links_pass.source_repo.clone(),
            video_snapshot: None,
        },
    )?;
    if let Some(planned) = &request.planned_source_store {
        source_store.planned.carried_rel_paths =
            planned.carried_rel_paths.clone();
    }
    source_store.carried = local_links_pass.carry.clone();
    let rebind_source = canonical.display().to_string();
    let audio = stage_overwrite_audio(
        options,
        &plan,
        &request,
        scratch,
        listen,
        &stamped.display().to_string(),
        &stamped,
        &title,
    )?;
    finish_local_overwrite(
        config,
        options,
        &plan,
        &request,
        stamped,
        audio,
        &title,
        replacing,
        scratch,
        &rebind_source,
        Some(source_store),
    )?;
    let styler = Styler::detect();
    super::image_guard::emit_outcome(&reports.image_guard, &styler);
    local_links_pass.emit(&styler);
    diagram_pass.emit(&styler);
    Ok(())
}

fn overwrite_vault_note(
    config: &Config,
    mut snapshot: note_snapshot::SnapshotPlan,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
    selection: &OverwriteSelection,
) -> Result<()> {
    let title = snapshot.identity_title.clone();
    let source_note = snapshot.note.identity.route.clone();
    // Asset preparation rewrites the projected Markdown. Run it before
    // planning, because the planned store path is a hash of those bytes.
    let asset_preparation = if options.plain {
        note_snapshot::assets::AssetPreparation::default()
    } else {
        note_snapshot::assets::prepare(&mut snapshot)
            .map_err(CommandError::new)?
    };
    // The one Markdown text that is planned, rendered, and stored.
    let (store_markdown, store_route) = if options.plain {
        (&snapshot.source_markdown, "plain_note")
    } else {
        (&snapshot.projected_markdown, "note_snapshot")
    };
    let book_selection = overwrite_book_selection(
        options,
        crate::native::books::BookSourceKind::Markdown,
        None,
        Some(&crate::native::books::sources::markdown::from_markdown(
            store_markdown,
        )),
    )?;
    let (mut plan, mut request, replacing) =
        prepare_local_overwrite_with_book_selection(
            config,
            options,
            selection,
            OverwriteSourcePolicy::Save {
                bytes: store_markdown.as_bytes(),
            },
            Some(book_selection),
            Some(&title),
        )?;
    if options.dry_run {
        let files_line = overwrite_files_line(
            &snapshot.note.canonical_path,
            store_markdown,
            &config.bob_dir,
            scratch.path(),
            plan.ref_type.as_str(),
            plan.member.stem.as_str(),
        );
        super::overwrite::local::print_dry_run_with_source(
            &plan,
            &title,
            replacing,
            options.explicit_status.as_deref(),
            options.json,
            request.book_selection.as_ref(),
            // Only the projected route names its store; `-M` keeps the
            // report it shares with Markdown files.
            request
                .planned_source_store
                .as_ref()
                .filter(|_| !options.plain)
                .map(|store| store.pointer.as_str()),
            files_line.as_deref(),
        );
        emit_plain_track_fallback_warnings(&snapshot);
        return Ok(());
    }
    let author = options.author.clone().filter(|value| !value.is_empty());
    let published = options.published.clone().filter(|value| !value.is_empty());
    let summary = vault_note_summary(&snapshot);
    let mut extras = Vec::new();
    if let Some(author) = &author {
        extras.push(("author", MarkerValue::String(author.clone())));
    }
    if let Some(published) = &published {
        extras.push(("published", MarkerValue::String(published.clone())));
    }
    if let Some(summary) = &summary {
        extras.push(("summary", MarkerValue::String(summary.clone())));
    }
    extras.push((FIELD_SOURCE_NOTE, MarkerValue::String(source_note.clone())));
    if let Some(count) = stamped_hidden_notes(&snapshot) {
        extras
            .push((FIELD_HIDDEN_NOTES, MarkerValue::Number(count.to_string())));
    }
    let info = PdfInfo {
        title: Some(title.clone()),
        author: author.clone(),
    };
    // The replacement keeps the Play link ordinary create would render,
    // bound to the replacement companion when one is staged.
    let audio_uri = overwrite_play_uri(config, &plan, &request)?;
    let store_origin = snapshot.note.canonical_path.display().to_string();
    let store_note_sha = snapshot.source_digest.clone();
    let plain_track_fallback_warnings = if options.plain
        && snapshot.note.kind == note_snapshot::NoteKind::Track
        && snapshot.album.is_none()
    {
        snapshot.warnings.clone()
    } else {
        Vec::new()
    };
    let (
        render_path,
        store_catalog,
        overwrite_reports,
        overwrite_diagrams,
        overwrite_local_links,
        overwrite_render_warnings,
        overwrite_snapshot_warnings,
        overwrite_projected,
    ) = if options.plain {
        let dummy_target = scratch.path().join("overwrite.pdf");
        let create_plan = CreatePlan {
            source: snapshot.note.canonical_path.display().to_string(),
            source_kind: "vault note",
            target: dummy_target.clone(),
            sidecar: dummy_target.with_extension("md"),
            workflow: TargetWorkflow::External,
            stem: plan.member.stem.clone(),
            ref_type: plan.ref_type.clone(),
            renamed_from: None,
            replaces_queued: false,
            title: title.clone(),
            title_source: snapshot.title_source.as_str(),
            author: author.clone(),
            published: published.clone(),
            summary: vault_note_summary(&snapshot),
            producer: options.producer.clone(),
            pdf_agent_credit: true,
            source_url: None,
            source_note: Some(source_note.clone()),
            source_markdown: Some(snapshot.source_markdown.clone()),
            captured: Some(super::note::capture_clock().stamp),
            hidden_notes: stamped_hidden_notes(&snapshot),
            id: Some(plan.member.stem.clone()),
            marker: String::new(),
            audio: None,
            page_count_hint: None,
        };
        let pandoc = pandoc_command().ok_or_else(|| {
            CommandError::new(format!(
                "pandoc command not found; install pandoc or set {ENV_PANDOC_COMMAND}"
            ))
        })?;
        let render_path = scratch.path().join("render.pdf");
        let frozen_source =
            freeze_markdown_source(&create_plan, scratch.path())?;
        let (layout_default, prose_words) = table_layout_settings()?;
        let mut filters =
            write_render_filters(scratch.path(), &layout_default, prose_words)?;
        let diagram_pass = super::diagrams::prepare(
            Some(pandoc.as_os_str()),
            super::diagrams::DiagramSource::Path(&frozen_source),
            super::diagrams::DiagramRoute {
                reader: super::diagrams::DiagramReader::Inferred,
                text_width_pt: GENERIC_DIAGRAM_TEXT_WIDTH_PT,
                text_height_pt: GENERIC_DIAGRAM_TEXT_HEIGHT_PT,
            },
            scratch.path(),
            Path::new(&create_plan.source).parent(),
        );
        filters.diagrams = diagram_pass.filter.clone();
        let local_links_pass = attach_local_links(
            Some(pandoc.as_os_str()),
            &frozen_source,
            Path::new(&create_plan.source),
            create_plan.source_markdown.as_deref().unwrap_or(""),
            &config.bob_dir,
            scratch.path(),
            &mut filters,
            Some((
                plan.ref_type.as_str(),
                plan.member.stem.as_str(),
                store_markdown.as_bytes(),
            )),
        );
        if let Some(planned) = request.planned_source_store.as_mut() {
            planned.carried_rel_paths = local_links_pass
                .carry
                .as_ref()
                .map(super::local_links::carry::CarryPlan::relative_paths)
                .unwrap_or_default();
            plan = super::overwrite::prepare(
                config,
                selection.family.selected_member(),
                &request,
                &plan.planned_date,
            )
            .map_err(|refusal| refusal.command_error())?;
        }
        let reports = render_temp_pdf_from(
            &pandoc,
            &create_plan,
            &render_path,
            &filters,
            audio_uri.as_deref(),
            Some(&frozen_source),
            Some(&config.bob_dir),
        )?;
        let catalog = reports.code_catalog.clone();
        let image_guard = reports.image_guard.clone();
        // Keep the original source directory (the vault note's parent)
        // for the report lines below; the frozen scratch copy must not
        // leak into user-visible diagnostics.
        (
            render_path,
            catalog,
            Some(image_guard),
            Some(diagram_pass),
            Some(local_links_pass),
            Vec::new(),
            Vec::new(),
            String::new(),
        )
    } else {
        stage_snapshot_assets(&asset_preparation, scratch.path())?;
        let (layout_default, prose_words) = table_layout_settings()?;
        let mut filters =
            write_render_filters(scratch.path(), &layout_default, prose_words)?;
        let diagram_pass = super::diagrams::prepare(
            pandoc_command().as_deref(),
            super::diagrams::DiagramSource::Text(&snapshot.projected_markdown),
            super::diagrams::DiagramRoute {
                reader: super::diagrams::DiagramReader::Snapshot,
                text_width_pt:
                    note_snapshot::profile::SNAPSHOT_DIAGRAM_TEXT_WIDTH_PT,
                text_height_pt:
                    note_snapshot::profile::SNAPSHOT_DIAGRAM_TEXT_HEIGHT_PT,
            },
            scratch.path(),
            None,
        );
        filters.diagrams = diagram_pass.filter.clone();
        let outcome = note_snapshot::profile::render_note_pdf(
            &snapshot.projected_markdown,
            scratch.path(),
            &filters,
            &note_snapshot::profile::NoteMeta {
                identity_title: snapshot.identity_title.clone(),
                source_path: snapshot.note.identity.vault_relative_path.clone(),
                kind: snapshot.source_kind.to_string(),
                listen_uri: audio_uri,
            },
            Some(&config.bob_dir),
        )?;
        check_album_coverage(&snapshot, &outcome.pdf)?;
        let render_warnings = outcome.warnings.clone();
        let snapshot_warnings = snapshot.warnings.clone();
        let projected = snapshot.projected_markdown.clone();
        let _ = diagram_pass;
        (
            outcome.pdf,
            outcome.code_catalog,
            None,
            None,
            None,
            render_warnings,
            snapshot_warnings,
            projected,
        )
    };
    if plan.ref_type == "books" {
        // Freeze the preview's chapter identities for vault-note snapshots
        // as well: the dry run never renders a PDF, so execution keeps the
        // heading-derived tasks and only freezes the creation timestamp.
        if let Some(overlay) = &plan.book {
            request.book_created_timestamp =
                Some(overlay.created_timestamp.clone());
        }
        let planned_date = plan.planned_date.clone();
        plan = super::overwrite::prepare(
            config,
            selection.family.selected_member(),
            &request,
            &planned_date,
        )
        .map_err(|refusal| refusal.command_error())?;
    }
    let stamped = stamp_overwrite_source(
        config,
        &plan,
        options,
        &render_path,
        scratch,
        &title,
        extras,
        &info,
    )?;
    let mut source_store = stage_overwrite_source_store(
        config,
        &plan,
        scratch.path(),
        store_markdown.as_bytes(),
        store_route,
        store_origin,
        Some(source_note.clone()),
        Some(store_note_sha),
        source_note_options(options),
        &stamped,
        &store_catalog,
        None,
        overwrite_local_links
            .as_ref()
            .map(|pass| super::source_store::StoreCatalogExtras {
                files: catalog_files(pass),
                source_repo: pass.source_repo.clone(),
                video_snapshot: None,
            })
            .unwrap_or_default(),
    )?;
    if let Some(planned) = &request.planned_source_store {
        source_store.planned.carried_rel_paths =
            planned.carried_rel_paths.clone();
    }
    source_store.carried = overwrite_local_links
        .as_ref()
        .and_then(|pass| pass.carry.clone());
    let listen_target = if options.plain {
        stamped.display().to_string()
    } else {
        scratch.path().join("projected.md").display().to_string()
    };
    let audio = stage_overwrite_audio(
        options,
        &plan,
        &request,
        scratch,
        listen,
        &listen_target,
        &stamped,
        &title,
    )?;
    finish_local_overwrite(
        config,
        options,
        &plan,
        &request,
        stamped,
        audio,
        &title,
        replacing,
        scratch,
        &source_note,
        Some(source_store),
    )?;
    // Emit image-guard and diagram summaries only after the overwrite
    // commits. Snapshot overwrites keep their placeholder path with no
    // extra lines; the plain `-M` route mirrors ordinary create.
    if let (Some(image_guard), Some(diagram_pass)) =
        (overwrite_reports, overwrite_diagrams)
    {
        let styler = Styler::detect();
        super::image_guard::emit_outcome(&image_guard, &styler);
        if let Some(pass) = overwrite_local_links {
            pass.emit(&styler);
        }
        diagram_pass.emit(&styler);
    }
    for warning in &plain_track_fallback_warnings {
        println!("warning: {}", warning.message);
    }
    if !overwrite_snapshot_warnings.is_empty()
        || !overwrite_render_warnings.is_empty()
    {
        for warning in &overwrite_snapshot_warnings {
            println!("warning: {}", warning.message);
        }
        match glyph_coverage(&overwrite_projected) {
            Ok(uncovered) if !uncovered.is_empty() => println!(
                "warning: uncovered glyphs: {}",
                uncovered
                    .iter()
                    .map(|ch| format!("U+{:04X} {ch}", u32::from(*ch)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Err(error) => {
                println!("warning: glyph coverage unavailable: {error}")
            }
            _ => {}
        }
        for warning in &overwrite_render_warnings {
            println!("warning: {}", warning.message());
        }
    }
    Ok(())
}

fn create_article_route(
    config: &Config,
    url: super::clip_url::WebUrl,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
) -> Result<()> {
    let ref_type =
        default_ref_type_for_kind("article", options.ref_type.as_deref())?;
    let (table_layout, table_prose_words) = table_layout_settings()?;
    let validated_name = options
        .name
        .clone()
        .map(|name| super::clip_url::validate_name(&name))
        .transpose()?;
    validate_ref_type(&ref_type)?;
    refuse_unsupported_book_birth("article", options)?;
    let clip_options = super::clip::ClipOptions {
        dry_run: options.dry_run,
        force: options.force,
        author: options.author.clone(),
        html: options.html.clone(),
        keep_intake_reason: options.keep_intake_reason.clone(),
        name: validated_name,
        output: options.output.clone(),
        parent: options.parent.clone(),
        published: options.published.clone(),
        ref_type,
        status: options.status.clone(),
        title: options.title.clone(),
        tables: super::clip_adapter::TablesSettings {
            layout: table_layout,
            prose_words: table_prose_words,
        },
        reread: options.reread().cloned(),
        birth_minute: options.birth_minute,
        json: options.json,
        producer: options.producer.clone(),
        relate_to: options.relate_to.clone(),
    };
    // `-i` is accepted and is a no-op: the clip engine always stamps `id`.
    // (`-L` conflicts with `-a` at the CLI, so both can never be set.)
    let companion = match (&options.audio, listen) {
        (Some(path), None) => super::clip::Companion::Explicit(path.clone()),
        (None, Some(command)) => {
            super::clip::Companion::Listen(command.clone())
        }
        (None, None) => super::clip::Companion::None,
        (Some(_), Some(_)) => {
            return Err(CommandError::new(
                "--listen cannot be used with --audio",
            ));
        }
    };
    // A selected web overwrite replaces the filed member in place through
    // the same staged transaction as local routes. Eligibility was proven
    // before any fetch; the adapter result below is validated against the
    // selected family before publication.
    if let Some(selection) = options.overwrite().cloned() {
        let (plan, request, replacing) =
            prepare_web_overwrite(config, options, &selection)?;
        if options.dry_run {
            super::overwrite::local::print_dry_run(
                &plan,
                &plan.title,
                replacing,
                options.explicit_status.as_deref(),
                options.json,
                request.book_selection.as_ref(),
            );
            return Ok(());
        }
        return super::clip::capture_article_overwrite(
            config,
            &url,
            &clip_options,
            companion,
            &selection,
            request,
            plan,
            replacing,
            options.explicit_status.as_deref(),
        )
        .map_err(CommandError::from);
    }
    // The top-level dispatch already warned about legacy-only hits
    // before its fetch.
    super::clip::capture_article(
        config,
        &url.cleaned,
        &clip_options,
        companion,
        true,
    )?;
    Ok(())
}

fn check_dedupe_with_listen_hint(
    config: &Config,
    recorded: &[sources_mod::RecordedSource],
    dedupe_key: &str,
    planned_target: Option<&Path>,
    force: bool,
) -> Result<()> {
    sources_mod::check_dedupe(
        config,
        recorded,
        dedupe_key,
        planned_target,
        force,
    )
    .map_err(|error| CommandError::new(error.message.clone()))
}

/// Print the reread report line for an enabled reread, else the
/// existing `renamed:` line. Rereads occupy the `renamed:` position in
/// both real runs and dry runs. A narrated reread (`-f` + `-L`) also
/// names the earlier episode it leaves behind, while a plain reread
/// without `-L` or `-a` names the newest narrated earlier reading (if
/// any), since earlier audio is never inherited. A `-f` that replaces a
/// queued PDF of the same reference says so on its own line.
pub(super) fn print_reread_or_renamed(
    plan: &TargetPlan,
    options: &CreateOptions,
) {
    if let Some(preflight) = options.reread() {
        println!("{}", preflight.plan.report_line());
        super::recapture::print_overwrite_hint(preflight);
        if options.listen {
            super::recapture::print_reread_audio_hint(preflight, true);
        } else if options.audio.is_none() {
            super::recapture::print_reread_audio_hint(preflight, false);
        }
    } else if let Some(line) = plan.renamed_line() {
        println!("{line}");
    }
    if let Some(line) = plan.replaced_queued_line(options.dry_run) {
        println!("{line}");
    }
}

fn default_ref_type_for_kind(
    kind: &str,
    explicit: Option<&str>,
) -> Result<String> {
    if let Some(ref_type) = explicit {
        validate_ref_type(ref_type)?;
        return Ok(ref_type.to_string());
    }
    Ok(match kind {
        "markdown" => DEFAULT_MARKDOWN_REF_TYPE.to_string(),
        "pdf" | "arxiv" => DEFAULT_PDF_REF_TYPE.to_string(),
        "article" => DEFAULT_ARTICLE_REF_TYPE.to_string(),
        "podcast" => DEFAULT_PODCAST_REF_TYPE.to_string(),
        "audiobook" => DEFAULT_AUDIOBOOK_REF_TYPE.to_string(),
        "video" => DEFAULT_VIDEO_REF_TYPE.to_string(),
        "note" => DEFAULT_NOTE_REF_TYPE.to_string(),
        _ => DEFAULT_MARKDOWN_REF_TYPE.to_string(),
    })
}

/// Plan the intake target for the vault-note, Markdown, local-PDF,
/// PDF-URL, and arXiv routes. Under `--force=overwrite`, a filed
/// refusal stays refused with the interim exit-2 message, and a free
/// target refuses as fresh (exit 1) instead of capturing: only an
/// existing exact-output or queued target keeps the old replacement
/// permission.
fn plan_target_for(
    config: &Config,
    stem: &str,
    ref_type: &str,
    output: Option<&PathBuf>,
    force: Option<super::force::ForceMode>,
    include_id: bool,
    identity: &DefaultTargetIdentity<'_>,
    source_display: &str,
) -> Result<TargetPlan> {
    // The shared preflight already refused filed families with the typed
    // reread remedy (or the typed overwrite interim message): exact-output
    // planning never reports `already captured`, and a default-target
    // `already captured` would mean the preflight missed a family, so no
    // string-matched overwrite fallback remains here.
    let plan = match output {
        Some(output) => {
            let plan = plan_exact_output(config, output, force.is_some())?;
            if include_id {
                super::stamp::ensure_reference_id_available(
                    config, &plan.stem,
                )?;
            }
            plan
        }
        None => plan_default_target(
            config,
            std::ffi::OsStr::new(stem),
            ref_type,
            force.is_some(),
            identity,
        )?,
    };
    if is_overwrite(force) && !plan.target.exists() {
        return Err(nothing_to_overwrite(source_display));
    }
    Ok(plan)
}

fn create_vault_note_route(
    config: &Config,
    store: &mut note_snapshot::SourceStore,
    note: note_snapshot::ClassifiedNote,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
    source_display: &str,
) -> Result<()> {
    create_vault_note_route_with_outcome(
        config,
        store,
        note,
        scratch,
        options,
        listen,
        source_display,
        None,
        super::queued_names::QueuedNames::Replace,
        None,
    )
    .map(|_| ())
}

/// A check of a finished projection against the store it read from.
type ProjectionCheck<'a> =
    dyn Fn(&note_snapshot::SourceStore, &ProjectedNote) -> Result<()> + 'a;
type ProjectedNote = note_snapshot::SnapshotPlan;

/// Project a vault note into the Markdown its PDF is printed from.
fn project_vault_note(
    config: &Config,
    store: &mut note_snapshot::SourceStore,
    note: note_snapshot::ClassifiedNote,
    options: &CreateOptions,
    snapshot_date: chrono::NaiveDate,
) -> Result<note_snapshot::SnapshotPlan> {
    let settings = note_snapshot::SnapshotSettings::read(&config.bob_dir);
    let parent = options
        .resolved_parent
        .clone()
        .ok_or_else(missing_parent_error)?;
    note_snapshot::plan_snapshot(
        store,
        note,
        &settings,
        snapshot_date,
        options.title.as_deref(),
        options.closed,
        options.show_hidden,
        &options.sections,
        parent,
        options.parent_default_reason.clone(),
        options.plain,
    )
    .map_err(CommandError::new)
}

/// Keep the exact text a non-prose print just read as a snapshot version
/// (an album, track page, or record keeps its album), and say so. Refused
/// kinds keep nothing and say nothing; a failure warns and the print goes
/// on.
fn keep_printed_text(
    config: &Config,
    store: &mut note_snapshot::SourceStore,
    snapshot: &note_snapshot::SnapshotPlan,
    dry_run: bool,
) {
    match crate::native::snapshots::keep_printed(
        &config.bob_dir,
        store,
        snapshot,
        dry_run,
    ) {
        None => {}
        Some(Ok(kept)) => {
            println!(
                "snapshot: {} v{} ({})",
                kept.state.verb(),
                kept.ordinal,
                kept.directory
            );
            for warning in kept.warnings {
                eprintln!("warning: {warning}");
            }
        }
        Some(Err(error)) => eprintln!(
            "warning: note text was not kept before printing: {error}"
        ),
    }
}

/// `readings` are the note's reading copies when the caller already has them;
/// `None` finds them in a fresh library index. `queued` says whether a
/// same-day print may replace a queued PDF of this note (`ref create -f`) or
/// must read it again as `<stem>__vN` (snapshot prints). `verify`, when
/// given, runs on the projection before anything is named, rendered, or
/// filed: a reading copy of a kept version proves there that it read
/// exactly the kept text.
#[allow(clippy::too_many_arguments)]
fn create_vault_note_route_with_outcome(
    config: &Config,
    store: &mut note_snapshot::SourceStore,
    note: note_snapshot::ClassifiedNote,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
    source_display: &str,
    readings: Option<&[String]>,
    queued: super::queued_names::QueuedNames,
    verify: Option<&ProjectionCheck<'_>>,
) -> Result<Option<super::intake::IntakeOutcome>> {
    // One clock read per capture: the snapshot date and the marker stamp
    // come from the same `BOB_NOW`-pinned read.
    let now = bob_env::current_datetime();
    let clock_stamp =
        super::super::capture_project_note::format_captured_timestamp(
            now,
            bob_env::configured_timezone(),
        );
    let snapshot =
        project_vault_note(config, store, note, options, now.date())?;
    if let Some(verify) = verify {
        verify(store, &snapshot)?;
    }

    let stem = match &options.name {
        Some(name) => super::clip_url::validate_name(name)?,
        None => snapshot.dated_stem.clone(),
    };
    let source_note = snapshot.note.identity.route.clone();
    // Naming and installing are seconds apart, with the render between, so
    // a print holds its stem from here until the PDF is in place.
    let _names_lock = if options.dry_run || options.output.is_some() {
        None
    } else {
        Some(super::queued_names::lock(config, &stem)?)
    };
    // Same-day duplicates reread as `<dated-root>__vN`; a new day keeps
    // its ordinary dated create. The dated stem is known only after
    // snapshot planning, so the vault route preflights here.
    let rows = match readings {
        Some(readings) => super::recapture::reading_rows(config, readings),
        None => super::recapture::index_rows(config),
    };
    let capture = super::recapture::preflight_for_stem(
        config,
        &rows,
        &stem,
        options.name.as_deref(),
        options.output.as_deref(),
        options.force,
        &snapshot.identity_title,
        super::recapture::StemIdentity::SourceNote(&source_note),
    )?;
    // Family defaults lose to explicit flags: reread uses the newest
    // reading's type, overwrite uses the selected member, and either
    // fills in `-t` only when it is absent.
    let ref_type = match (
        &options.ref_type,
        capture
            .reread()
            .and_then(|preflight| preflight.defaults.ref_type.clone()),
        capture
            .overwrite()
            .and_then(|selection| selection.defaults.ref_type.clone()),
    ) {
        (Some(explicit), _, _) => {
            validate_ref_type(explicit)?;
            explicit.clone()
        }
        (None, Some(default), _) | (None, None, Some(default)) => default,
        (None, None, None) => default_ref_type_for_kind("note", None)?,
    };
    check_book_birth_ref_type(&ref_type, options)?;
    if let Some(selection) = capture.overwrite().cloned() {
        let owned = CreateOptions {
            capture,
            ref_type: Some(ref_type),
            ..options.clone()
        };
        return overwrite_vault_note(
            config, snapshot, scratch, &owned, listen, &selection,
        )
        .map(|_| None);
    }
    let identity = DefaultTargetIdentity::SourceNote {
        source_note: source_note.clone(),
        title: snapshot.identity_title.clone(),
    };
    // A reread plans its allocated `<root>__vN` stem with no suffix
    // fallback and always stamps `id`; `-o` on a captured reread was
    // refused at preflight.
    let mut target_plan = match capture.reread() {
        Some(preflight) => super::recapture::plan_reread_target(
            config,
            &preflight.plan.stem,
            &ref_type,
            &identity,
        )?,
        None => plan_target_for(
            config,
            &stem,
            &ref_type,
            options.output.as_ref(),
            options.force,
            options.include_id,
            &identity,
            source_display,
        )?,
    };
    // A snapshot print never replaces a queued copy: the earlier one keeps
    // its PDF and this one reads it again under the next free name.
    let mut capture = capture;
    if queued == super::queued_names::QueuedNames::Reserve
        && target_plan.replaces_queued
    {
        if capture.is_reread() {
            return Err(CommandError::new(format!(
                "reread {} is already queued; nothing written",
                target_plan.stem
            )));
        }
        let preflight = super::recapture::queued_reread(
            config,
            &target_plan.target,
            &ref_type,
        )?;
        target_plan = super::recapture::plan_reread_target(
            config,
            &preflight.plan.stem,
            &ref_type,
            &identity,
        )?;
        if target_plan.replaces_queued {
            return Err(CommandError::new(format!(
                "reread {} is already queued; nothing written",
                target_plan.stem
            )));
        }
        capture = CaptureOutcome::Reread(preflight);
    }
    let final_stem = target_plan.stem.clone();
    let id = if options.include_id || capture.is_reread() {
        Some(final_stem)
    } else {
        None
    };
    // Carry the vault preflight into the shared reports below.
    let owned = CreateOptions {
        capture,
        ..options.clone()
    };
    let options = &owned;
    // Keep first: the text this print read is kept as a version before it
    // renders. `-o` exports and reading copies of kept versions keep
    // nothing.
    let keeps_first = options.output.is_none() && !options.quiet;
    if keeps_first && snapshot.note.kind != note_snapshot::NoteKind::Prose {
        // `-M` prints the page as written, not the projection a version
        // reprints.
        if !options.plain {
            keep_printed_text(config, store, &snapshot, options.dry_run);
        }
    } else if keeps_first {
        // The resolved identity, not a prefix strip: a vault reached through a
        // symlink has a canonical note path that never starts with `bob_dir`.
        match crate::native::prose::archive_reference_text(
            &config.bob_dir,
            Path::new(&snapshot.note.identity.vault_relative_path),
            snapshot.source_markdown.as_bytes(),
            options.dry_run,
        ) {
            Ok(archive) => {
                let verb = if archive.planned {
                    "would keep"
                } else if archive.created {
                    "kept"
                } else {
                    "already kept"
                };
                println!(
                    "snapshot: {verb} v{} ({})",
                    archive.ordinal,
                    crate::native::prose::snapshots::shown_directory(
                        &snapshot.note.identity.vault_relative_path,
                        &archive.id,
                    )
                );
                for warning in archive.warnings {
                    eprintln!("warning: {warning}");
                }
            }
            Err(error) => eprintln!(
                "warning: prose text was not archived before printing: {error}"
            ),
        }
    }
    let author = options.author.clone().filter(|value| !value.is_empty());
    let published = options.published.clone().filter(|value| !value.is_empty());
    let summary = vault_note_summary(&snapshot);
    let hidden_notes = stamped_hidden_notes(&snapshot);
    let marker = compose_markdown_marker(
        &options.status,
        &options.parent,
        &snapshot.identity_title,
        id.as_deref(),
        author.as_deref(),
        published.as_deref(),
        summary.as_deref(),
        Some(&source_note),
        options.producer.as_ref(),
        Some(&clock_stamp),
        false,
        hidden_notes,
    )?;
    let audio = plan_audio_copy(
        config,
        &snapshot.note.canonical_path,
        &snapshot.source_markdown,
        &target_plan,
        options,
    )?;
    let plan = CreatePlan {
        source: snapshot.note.canonical_path.display().to_string(),
        source_kind: "vault note",
        target: target_plan.target.clone(),
        sidecar: target_plan.sidecar.clone(),
        workflow: target_plan.workflow.clone(),
        stem: target_plan.stem.clone(),
        ref_type: ref_type.clone(),
        renamed_from: target_plan.renamed_from.clone(),
        replaces_queued: target_plan.replaces_queued,
        title: snapshot.identity_title.clone(),
        title_source: snapshot.title_source.as_str(),
        author,
        published,
        summary,
        producer: options.producer.clone(),
        pdf_agent_credit: options.plain,
        source_url: None,
        source_note: Some(source_note),
        source_markdown: Some(snapshot.source_markdown.clone()),
        captured: Some(clock_stamp),
        hidden_notes,
        id,
        marker,
        audio,
        page_count_hint: None,
    };
    if options.plain {
        emit_plain_track_fallback_warnings(&snapshot);
        return create_markdown_plan(config, plan, scratch, options, listen)
            .map(|_| None);
    }
    create_snapshot_plan(config, plan, snapshot, scratch, options, listen)
}

fn create_snapshot_plan(
    config: &Config,
    mut plan: CreatePlan,
    mut snapshot: note_snapshot::SnapshotPlan,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
) -> Result<Option<super::intake::IntakeOutcome>> {
    let asset_preparation = note_snapshot::assets::prepare(&mut snapshot)
        .map_err(CommandError::new)?;
    let stem = plan
        .target
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| {
            CommandError::new(format!(
                "target has no file stem: {}",
                plan.target.display()
            ))
        })?
        .to_string();
    let listen_flow = match listen {
        Some(_) => {
            let flow = super::listen::plan_listen_flow(
                &plan.target_plan(),
                scratch,
                &stem,
            )?;
            plan.audio = Some(listen_audio_plan(&flow));
            Some(flow)
        }
        None => None,
    };
    let audio_uri = play_uri(config, &plan)?;
    if options.dry_run {
        let relate_to =
            relate_to_preview(config, options, &plan.workflow, &plan.ref_type);
        if (options.producer.is_some() || relate_to.is_some())
            && emit_json_dry_run(options, relate_to.as_ref(), None, None)
        {
            return Ok(None);
        }
        if let (Some(command), Some(flow)) = (listen, listen_flow.as_ref()) {
            println!(
                "{}",
                super::listen::would_run_line(
                    command,
                    &super::listen::ListenValues {
                        target: scratch
                            .path()
                            .join("projected.md")
                            .display()
                            .to_string(),
                        pdf: scratch.path().join("note.pdf"),
                        audio: flow.scratch_audio.clone(),
                        title: plan.title.clone(),
                    },
                )
            );
        }
        if !options.quiet {
            print_snapshot_plan(
                config,
                &plan,
                &snapshot,
                &asset_preparation,
                options,
                relate_to.as_ref(),
                &Styler::detect(),
            )?;
            print_dry_run_snapshot_store(config, &plan, &snapshot);
            if let Some(line) =
                super::diagrams::dry_run_line(&snapshot.projected_markdown)
            {
                println!("{line}");
            }
        }
        emit_snapshot_warnings(&snapshot, &snapshot.projected_markdown, &[]);
        if !options.quiet {
            println!("writes: none");
        }
        return Ok(None);
    }

    if plan.target.parent().is_none() {
        return Err(CommandError::new(format!(
            "target has no parent directory: {}",
            plan.target.display()
        )));
    }
    stage_snapshot_assets(&asset_preparation, scratch.path())?;
    let (layout_default, prose_words) = table_layout_settings()?;
    let mut filters =
        write_render_filters(scratch.path(), &layout_default, prose_words)?;
    let diagram_pass = super::diagrams::prepare(
        pandoc_command().as_deref(),
        super::diagrams::DiagramSource::Text(&snapshot.projected_markdown),
        super::diagrams::DiagramRoute {
            reader: super::diagrams::DiagramReader::Snapshot,
            text_width_pt:
                note_snapshot::profile::SNAPSHOT_DIAGRAM_TEXT_WIDTH_PT,
            text_height_pt:
                note_snapshot::profile::SNAPSHOT_DIAGRAM_TEXT_HEIGHT_PT,
        },
        scratch.path(),
        None,
    );
    filters.diagrams = diagram_pass.filter.clone();
    let outcome = note_snapshot::profile::render_note_pdf(
        &snapshot.projected_markdown,
        scratch.path(),
        &filters,
        &note_snapshot::profile::NoteMeta {
            identity_title: snapshot.identity_title.clone(),
            source_path: snapshot.note.identity.vault_relative_path.clone(),
            kind: snapshot.source_kind.to_string(),
            listen_uri: audio_uri,
        },
        Some(&config.bob_dir),
    )?;
    check_album_coverage(&snapshot, &outcome.pdf)?;
    let marker = stamp_marker_for_outcome(&plan, options, &outcome.report)?;
    let info = PdfInfo {
        title: Some(snapshot.identity_title.clone()),
        author: plan.author.clone(),
    };
    let (page_count, link_outcome, table_outcome) =
        match (listen, listen_flow.as_ref()) {
            (Some(command), Some(flow)) => {
                let projected_path = scratch.path().join("projected.md");
                let projected_display = projected_path.display().to_string();
                let pages = stamp_listen_and_install_pdf(
                    scratch,
                    &plan.target_plan(),
                    command,
                    flow,
                    &projected_display,
                    &outcome.pdf,
                    &plan.title,
                    &plan.source,
                    &outcome.pdf,
                    &marker,
                    &info,
                    options.force.is_some(),
                )?;
                (pages, outcome.report, outcome.table_layout)
            }
            _ => {
                let (stamped, pages) = pdf_target_mod::stamp_pdf_to_scratch(
                    &outcome.pdf,
                    scratch,
                    &marker,
                    &info,
                )?;
                super::refuse_target_collisions(
                    &plan.target,
                    &plan.sidecar,
                    &plan.workflow,
                    options.force.is_some(),
                )?;
                pdf_target_mod::install_stamped_pdf(
                    &stamped,
                    &plan.target,
                    plan.audio.as_ref(),
                    pages,
                )?;
                (pages, outcome.report, outcome.table_layout)
            }
        };

    let styler = Styler::detect();
    if !options.quiet {
        println!("{} created note snapshot", styler.success_prefix(false));
        print_snapshot_plan_source(&plan, &snapshot);
        print_reread_or_renamed(&plan.target_plan(), options);
        println!("pdf: {}", plan.target.display());
        if let Some(audio) = &plan.audio {
            println!("audio: {} (from {})", audio.dest.display(), audio.origin);
        } else {
            println!("audio: none");
        }
        println!("title: {}", plan.title);
        if let Some(captured) = &plan.captured {
            println!("captured: {captured}");
        }
        println!("status: {}", options.status);
        println!("parent: {}", options.parent);
        if let Some(id) = &plan.id {
            println!("id: {id}");
        }
        println!("pages: {page_count}");
    }
    let source_pointer = persist_snapshot_store(
        config,
        &plan,
        &snapshot,
        &outcome.code_catalog,
        options,
    );
    if !options.quiet {
        print_snapshot_shown_omitted(&snapshot);
    }
    if !options.quiet {
        emit_snapshot_warnings(
            &snapshot,
            &snapshot.projected_markdown,
            &outcome.warnings,
        );
    }
    if !options.quiet {
        super::return_links::emit_outcome(&link_outcome, &styler);
        super::table_layout::emit_outcome(&table_outcome, &styler);
        diagram_pass.emit(&styler);
    }
    let intake = finish_create_intake_outcome(
        config,
        &plan.target_plan(),
        options.keep_intake_reason.as_deref(),
        source_pointer.as_deref(),
        options.book_birth.as_ref(),
        options.birth_minute,
        options.relate_to.as_ref(),
    );
    if !options.quiet {
        super::intake::print_outcome(
            config,
            &plan.target_plan(),
            intake.clone(),
        )?;
        print_earlier_snapshots(config, &snapshot, &plan.stem, false);
    }
    Ok(Some(intake))
}

fn stage_snapshot_assets(
    preparation: &note_snapshot::assets::AssetPreparation,
    scratch: &Path,
) -> Result<()> {
    for asset in &preparation.assets {
        let destination = scratch.join(&asset.relative_path);
        let parent = destination.parent().ok_or_else(|| {
            CommandError::new(format!(
                "snapshot asset has no destination directory: {}",
                destination.display()
            ))
        })?;
        fs::create_dir_all(parent).map_err(|error| {
            CommandError::new(format!(
                "create snapshot asset directory {}: {error}",
                parent.display()
            ))
        })?;
        fs::write(&destination, &asset.bytes).map_err(|error| {
            CommandError::new(format!(
                "write snapshot asset {}: {error}",
                destination.display()
            ))
        })?;
    }
    Ok(())
}

pub(crate) fn write_render_filters(
    scratch: &Path,
    layout_default: &str,
    prose_words: u32,
) -> Result<RenderFilters> {
    let callouts = scratch.join("callouts.lua");
    fs::write(&callouts, super::callouts::FILTER).map_err(|error| {
        CommandError::new(format!(
            "write pandoc filter {}: {error}",
            callouts.display()
        ))
    })?;
    let table_layout = scratch.join("table-layout.lua");
    fs::write(&table_layout, super::table_layout::FILTER).map_err(|error| {
        CommandError::new(format!(
            "write pandoc filter {}: {error}",
            table_layout.display()
        ))
    })?;
    let image_guard = scratch.join("image-guard.lua");
    fs::write(&image_guard, super::image_guard::FILTER).map_err(|error| {
        CommandError::new(format!(
            "write pandoc filter {}: {error}",
            image_guard.display()
        ))
    })?;
    let code_catalog = scratch.join("code-catalog.lua");
    fs::write(
        &code_catalog,
        format!(
            "{}\n{}",
            super::code_catalog::TAB_EXPANSION_PRELUDE,
            super::code_catalog::FILTER
        ),
    )
    .map_err(|error| {
        CommandError::new(format!(
            "write pandoc filter {}: {error}",
            code_catalog.display()
        ))
    })?;
    let code_break = scratch.join("code-break.lua");
    fs::write(&code_break, PANDOC_CODE_BREAK_FILTER).map_err(|error| {
        CommandError::new(format!(
            "write pandoc filter {}: {error}",
            code_break.display()
        ))
    })?;
    let return_links = scratch.join("return-links.lua");
    fs::write(&return_links, super::return_links::FILTER).map_err(|error| {
        CommandError::new(format!(
            "write pandoc filter {}: {error}",
            return_links.display()
        ))
    })?;
    let code_catalog_report_filter = scratch.join("code-catalog-report.lua");
    fs::write(
        &code_catalog_report_filter,
        super::code_catalog::REPORT_FILTER,
    )
    .map_err(|error| {
        CommandError::new(format!(
            "write pandoc filter {}: {error}",
            code_catalog_report_filter.display()
        ))
    })?;
    Ok(RenderFilters {
        callouts,
        code_catalog,
        code_break,
        return_links,
        code_catalog_report_filter,
        report: scratch.join("return-links.json"),
        code_catalog_report: scratch.join("code-catalog.json"),
        table_layout,
        table_layout_report: scratch.join("table-layout.json"),
        image_guard,
        image_guard_report: scratch.join("image-guard.json"),
        layout_default: layout_default.to_string(),
        prose_words,
        diagrams: None,
        local_links: None,
    })
}

fn print_snapshot_plan(
    config: &Config,
    plan: &CreatePlan,
    snapshot: &note_snapshot::SnapshotPlan,
    assets: &note_snapshot::assets::AssetPreparation,
    options: &CreateOptions,
    relate_to: Option<&Preview<'_>>,
    styler: &Styler,
) -> Result<()> {
    println!(
        "dry-run: {} would create note snapshot",
        styler.success_prefix(true)
    );
    print_snapshot_plan_source(plan, snapshot);
    print_reread_or_renamed(&plan.target_plan(), options);
    println!("pdf: {}", plan.target.display());
    println!("sidecar_guard: {}", plan.sidecar.display());
    if let TargetWorkflow::Intake {
        library_destination,
    } = &plan.workflow
    {
        println!("library_destination: {}", library_destination.display());
    }
    if let Some(audio) = &plan.audio {
        println!("audio: {} (from {})", audio.dest.display(), audio.origin);
    } else {
        println!("audio: none");
    }
    println!("title: {}", plan.title);
    print_producer_lines(options.producer.as_ref());
    print_preview(relate_to);
    if let Some(captured) = &plan.captured {
        println!("captured: {captured}");
    }
    println!("status: {}", options.status);
    let parent_line = snapshot
        .parent
        .as_ref()
        .map(|parent| parent.dry_run_line())
        .unwrap_or_else(|| format!("parent: {}", options.parent));
    if let Some(reason) = &snapshot.parent_default_reason {
        println!("{parent_line} · default: {reason}");
    } else {
        println!("{parent_line}");
    }
    if let Some(id) = &plan.id {
        println!("id: {id}");
    }
    println!("marker:");
    print!("{}", plan.marker);
    print_snapshot_projection_summary(snapshot, assets);
    print_earlier_snapshots(config, snapshot, &plan.stem, true);
    print_create_intake_preview(
        config,
        &plan.target_plan(),
        options.keep_intake_reason.as_deref(),
    );
    print_book_birth_for_manuscript(
        config,
        options,
        &plan.ref_type,
        &plan.stem,
        &plan.workflow,
        Some(&snapshot.projected_markdown),
    )?;
    Ok(())
}

/// One earlier Highlights snapshot of the same source note.
struct EarlierSnapshot {
    stem: String,
    status: String,
    highlights: u64,
    created: Option<String>,
}

impl EarlierSnapshot {
    fn listing(&self) -> String {
        format!(
            "{} ({}, {} highlights)",
            self.stem, self.status, self.highlights
        )
    }

    fn is_unread_ready(&self) -> bool {
        self.status.eq_ignore_ascii_case("ready") && self.highlights == 0
    }

    fn hint_line(&self) -> String {
        format!(
            "hint: earlier snapshot {} is still unread (0 highlights)",
            self.stem
        )
    }
}

fn print_earlier_snapshots(
    config: &Config,
    snapshot: &note_snapshot::SnapshotPlan,
    exclude_stem: &str,
    list: bool,
) {
    let earlier = collect_earlier_snapshots(
        &config.ref_dir,
        &snapshot.note.identity.route,
        exclude_stem,
    );
    if list && !earlier.is_empty() {
        println!(
            "earlier: {}",
            earlier
                .iter()
                .map(EarlierSnapshot::listing)
                .collect::<Vec<_>>()
                .join(" · ")
        );
    }
    for item in earlier {
        if item.is_unread_ready() {
            println!("{}", item.hint_line());
        }
    }
}

fn collect_earlier_snapshots(
    ref_dir: &Path,
    source_route: &str,
    exclude_stem: &str,
) -> Vec<EarlierSnapshot> {
    let mut refs = Vec::new();
    collect_markdown_files(ref_dir, &mut refs);
    let wanted = source_route.to_lowercase();
    let mut earlier = Vec::new();
    for path in refs {
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if stem == exclude_stem {
            continue;
        }
        let Ok(contents) = fs::read_to_string(&path) else {
            continue;
        };
        let Some(frontmatter) =
            crate::native::projects::parse_frontmatter(&contents)
        else {
            continue;
        };
        let Some(source_note) = crate::native::projects::frontmatter_value(
            &frontmatter,
            "source_note",
        ) else {
            continue;
        };
        if normalize_source_note(source_note) != wanted {
            continue;
        }
        let status = ref_frontmatter_status(&frontmatter);
        if status.is_empty() {
            continue;
        }
        let highlights = crate::native::projects::frontmatter_value(
            &frontmatter,
            "highlights_count",
        )
        .map(crate::native::projects::trim_yaml_scalar)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
        let created =
            crate::native::projects::frontmatter_value(&frontmatter, "created")
                .map(crate::native::projects::trim_yaml_scalar)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
        earlier.push(EarlierSnapshot {
            stem: stem.to_string(),
            status,
            highlights,
            created,
        });
    }
    earlier.sort_by(|left, right| {
        match (left.created.as_deref(), right.created.as_deref()) {
            (Some(left_created), Some(right_created)) => right_created
                .cmp(left_created)
                .then_with(|| left.stem.cmp(&right.stem)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => left.stem.cmp(&right.stem),
        }
    });
    earlier
}

fn ref_frontmatter_status(
    frontmatter: &crate::native::projects::Frontmatter<'_>,
) -> String {
    crate::native::projects::frontmatter_value(frontmatter, "status")
        .map(crate::native::projects::trim_yaml_scalar)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            crate::native::projects::frontmatter_value(
                frontmatter,
                "legacy_status",
            )
            .map(crate::native::projects::trim_yaml_scalar)
            .filter(|value| !value.is_empty())
        })
        .unwrap_or("")
        .to_string()
}

fn collect_markdown_files(root: &Path, files: &mut Vec<PathBuf>) {
    // Scoped to the reference library dir: tracks live under album
    // folders (`<album>/tracks/`), so they never appear here. An
    // explicit `bob ref create <track path>` still snapshots via
    // exact-path resolution, which keeps tracks in `NoteIndex`.
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_markdown_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            files.push(path);
        }
    }
}

fn normalize_source_note(value: &str) -> String {
    let value = crate::native::projects::trim_yaml_scalar(value)
        .trim()
        .trim_start_matches("[[")
        .trim_end_matches("]]");
    value
        .split_once('|')
        .map(|(target, _)| target)
        .unwrap_or(value)
        .to_lowercase()
}

fn album_edition_line(
    snapshot: &note_snapshot::SnapshotPlan,
) -> Option<String> {
    let album = snapshot.album.as_ref()?;
    if album.kind != note_snapshot::EditionKind::Album {
        return None;
    }
    let counters = &album.counters;
    let mut parts = vec![format!("{} {}", counters.records, album.plural)];
    if counters.declared_groups > 0 {
        let group_noun = album
            .group_plural
            .clone()
            .unwrap_or_else(|| "groups".to_string());
        parts.push(format!(
            "{} of {} {}",
            counters.occupied_groups, counters.declared_groups, group_noun
        ));
    }
    parts.push(format!("{} full", counters.full));
    parts.push(format!("{} rows", counters.row));
    parts.push(format!("{} bare", counters.bare));
    parts.push(format!("{} need a section", counters.needs));
    Some(parts.join(" · "))
}

fn track_edition_line(
    snapshot: &note_snapshot::SnapshotPlan,
) -> Option<String> {
    let album = snapshot.album.as_ref()?;
    if album.kind != note_snapshot::EditionKind::Track {
        return None;
    }
    let mut parts = Vec::new();
    if let Some(tally) = &album.track_tally {
        parts.push(tally.clone());
    }
    if album.shown_members != album.total_members {
        parts.push(format!(
            "Showing {} of {} {}",
            album.shown_members, album.total_members, album.plural
        ));
    }
    for (count, label) in [
        (album.track_sections, "sections"),
        (album.track_full, "full"),
        (album.track_rows, "rows"),
        (album.track_bare, "bare"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {label}"));
        }
    }
    Some(parts.join(" · "))
}

fn album_omitted_line(
    snapshot: &note_snapshot::SnapshotPlan,
) -> Option<String> {
    let album = snapshot.album.as_ref()?;
    let hidden_notes = if album.show_hidden {
        0
    } else {
        album.hidden_notes
    };
    note_snapshot::edition_dry_run_omitted(
        hidden_notes,
        album.counters.legacy_sources_omitted,
        album.counters.hidden_keys,
        album.counters.walk_lines_removed,
    )
}

fn album_hidden_shown_line(
    snapshot: &note_snapshot::SnapshotPlan,
) -> Option<String> {
    let album = snapshot.album.as_ref()?;
    (album.show_hidden && album.hidden_notes > 0)
        .then(|| format!("hidden: {} notes shown", album.hidden_notes))
}

fn print_album_hidden_and_omitted(snapshot: &note_snapshot::SnapshotPlan) {
    if let Some(hidden) = album_hidden_shown_line(snapshot) {
        println!("{hidden}");
    }
    if let Some(omitted) = album_omitted_line(snapshot) {
        println!("omitted: {omitted}");
    }
}

fn album_source_suffix(
    snapshot: &note_snapshot::SnapshotPlan,
) -> Option<String> {
    let album = snapshot.album.as_ref()?;
    match album.kind {
        note_snapshot::EditionKind::Album => {
            Some(format!(" · {} records", album.counters.records))
        }
        note_snapshot::EditionKind::Record => None,
        note_snapshot::EditionKind::Track => {
            Some(format!(" · {} records", album.total_members))
        }
    }
}

fn print_large_album_warning(snapshot: &note_snapshot::SnapshotPlan) {
    let Some(album) = &snapshot.album else {
        return;
    };
    if album.kind != note_snapshot::EditionKind::Album {
        return;
    }
    if album.counters.records > 200
        || snapshot.projected_markdown.len() > 512 * 1024
    {
        println!(
            "warning: large album edition ({} records, {} KiB projected); rendering continues",
            album.counters.records,
            snapshot.projected_markdown.len() / 1024
        );
    }
}

fn print_snapshot_plan_source(
    plan: &CreatePlan,
    snapshot: &note_snapshot::SnapshotPlan,
) {
    let suffix = album_source_suffix(snapshot).unwrap_or_default();
    println!(
        "source: {} ({} · sha256 {}{})",
        plan.source,
        snapshot.source_kind,
        &snapshot.source_digest[..8],
        suffix
    );
}

fn print_snapshot_projection_summary(
    snapshot: &note_snapshot::SnapshotPlan,
    assets: &note_snapshot::assets::AssetPreparation,
) {
    if let Some(line) = album_edition_line(snapshot) {
        println!("album: {line}");
        if let Some(album) = &snapshot.album
            && album.shown_members != album.total_members
        {
            println!(
                "showing: {} of {} {}",
                album.shown_members, album.total_members, album.plural
            );
        }
        print_album_hidden_and_omitted(snapshot);
        print_large_album_warning(snapshot);
        println!(
            "embeds: {} images ({} missing) · {} transclusions · {} guarded omissions",
            snapshot.summary.assets,
            snapshot.summary.missing_images,
            snapshot.summary.transclusions,
            snapshot.summary.guarded_omissions
        );
        println!(
            "links: {} resolved · {} unresolved",
            snapshot.summary.links.resolved, snapshot.summary.links.unresolved
        );
        match glyph_coverage(&snapshot.projected_markdown) {
            Ok(uncovered) if uncovered.is_empty() => {
                println!("glyphs: all covered")
            }
            Ok(uncovered) => println!(
                "glyphs: uncovered {}",
                uncovered
                    .iter()
                    .map(|ch| format!("U+{:04X}", u32::from(*ch)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Err(error) => println!("glyphs: unavailable ({error})"),
        }
        return;
    }
    if let Some(line) = track_edition_line(snapshot) {
        println!("track: {line}");
        print_album_hidden_and_omitted(snapshot);
        println!(
            "embeds: {} images ({} missing) · {} transclusions · {} guarded omissions",
            snapshot.summary.assets,
            snapshot.summary.missing_images,
            snapshot.summary.transclusions,
            snapshot.summary.guarded_omissions
        );
        println!(
            "links: {} resolved · {} unresolved",
            snapshot.summary.links.resolved, snapshot.summary.links.unresolved
        );
        match glyph_coverage(&snapshot.projected_markdown) {
            Ok(uncovered) if uncovered.is_empty() => {
                println!("glyphs: all covered")
            }
            Ok(uncovered) => println!(
                "glyphs: uncovered {}",
                uncovered
                    .iter()
                    .map(|ch| format!("U+{:04X}", u32::from(*ch)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Err(error) => println!("glyphs: unavailable ({error})"),
        }
        return;
    }
    if snapshot.album.is_some() {
        print_album_hidden_and_omitted(snapshot);
        print_large_album_warning(snapshot);
        println!(
            "embeds: {} images ({} missing) · {} transclusions · {} guarded omissions",
            snapshot.summary.assets,
            snapshot.summary.missing_images,
            snapshot.summary.transclusions,
            snapshot.summary.guarded_omissions
        );
        println!(
            "links: {} resolved · {} unresolved",
            snapshot.summary.links.resolved, snapshot.summary.links.unresolved
        );
        return;
    }
    let sections = snapshot
        .projection
        .view
        .sections
        .iter()
        .map(|section| {
            section
                .heading
                .content
                .iter()
                .filter_map(|inline| match inline {
                    note_snapshot::Inline::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    println!(
        "sections: {}",
        if sections.is_empty() {
            "none".to_string()
        } else {
            sections.join(" · ")
        }
    );
    println!("tasks: {}", task_summary(&snapshot.summary));
    println!(
        "omitted: {} closed · {} self-snapshot · {} sections",
        snapshot.summary.omitted_closed_tasks,
        snapshot.summary.omitted_self_snapshot_tasks,
        snapshot.summary.omitted_sections
    );
    println!(
        "logs: {} schedule logs · {} work logs · {} rotten logs",
        snapshot.summary.schedule_logs,
        snapshot.summary.work_logs,
        snapshot.summary.rotten_logs
    );
    println!(
        "embeds: {} images ({} missing) · {} transclusions · {} guarded omissions",
        snapshot.summary.assets,
        snapshot.summary.missing_images,
        snapshot.summary.transclusions,
        snapshot.summary.guarded_omissions
    );
    println!(
        "image_processing: {} total · {} downscaled · {} missing",
        snapshot.summary.assets + snapshot.summary.missing_images
            - assets.missing.len() as u64,
        assets.downscaled.len(),
        snapshot.summary.missing_images
    );
    for path in &assets.downscaled {
        println!("  downscaled: {path}");
    }
    for path in &assets.missing {
        println!("  missing: {path}");
    }
    println!(
        "links: {} resolved · {} unresolved",
        snapshot.summary.links.resolved, snapshot.summary.links.unresolved
    );
    match glyph_coverage(&snapshot.projected_markdown) {
        Ok(uncovered) if uncovered.is_empty() => {
            println!("glyphs: all covered")
        }
        Ok(uncovered) => println!(
            "glyphs: uncovered {}",
            uncovered
                .iter()
                .map(|ch| format!("U+{:04X}", u32::from(*ch)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Err(error) => println!("glyphs: unavailable ({error})"),
    }
}

fn print_snapshot_shown_omitted(snapshot: &note_snapshot::SnapshotPlan) {
    if let Some(line) = album_edition_line(snapshot) {
        println!("shown: {line}");
        print_album_hidden_and_omitted(snapshot);
        return;
    }
    if let Some(album) = &snapshot.album {
        if album.kind == note_snapshot::EditionKind::Track
            && let Some(line) = track_edition_line(snapshot)
        {
            println!("shown: {line}");
        }
        print_album_hidden_and_omitted(snapshot);
        return;
    }
    let summary = &snapshot.summary;
    println!("shown: {}", task_summary(summary));
    println!(
        "omitted: {} closed · {} self-snapshot · {} sections",
        summary.omitted_closed_tasks,
        summary.omitted_self_snapshot_tasks,
        summary.omitted_sections
    );
}

fn task_summary(summary: &note_snapshot::SnapshotSummary) -> String {
    use note_snapshot::SnapshotTaskStatus as Status;
    let statuses = [
        (Status::Open, "open"),
        (Status::Next, "next"),
        (Status::Wip, "in progress"),
        (Status::Blocked, "blocked"),
        (Status::Scheduled, "scheduled"),
        (Status::Done, "done"),
        (Status::Canceled, "canceled"),
    ];
    let shown = statuses
        .iter()
        .filter_map(|(status, label)| {
            let count = summary.task_counts.get(status).copied().unwrap_or(0);
            (count > 0).then(|| format!("{count} {label}"))
        })
        .collect::<Vec<_>>();
    let total = summary.task_counts.values().sum::<u64>();
    format!(
        "{total} shown ({})",
        if shown.is_empty() {
            "none".to_string()
        } else {
            shown.join(" · ")
        }
    )
}

fn glyph_coverage(markdown: &str) -> std::io::Result<Vec<char>> {
    note_snapshot::fonts::GlyphCoverage::new()
        .map(|coverage| coverage.uncovered_everywhere(markdown))
}

fn emit_plain_track_fallback_warnings(snapshot: &note_snapshot::SnapshotPlan) {
    if snapshot.note.kind != note_snapshot::NoteKind::Track {
        return;
    }
    if snapshot.album.is_some() {
        return;
    }
    for warning in &snapshot.warnings {
        println!("warning: {}", warning.message);
    }
}

fn emit_snapshot_warnings(
    snapshot: &note_snapshot::SnapshotPlan,
    projected_markdown: &str,
    render_warnings: &[note_snapshot::profile::NoteWarning],
) {
    for warning in snapshot_warnings(snapshot, projected_markdown) {
        println!("warning: {warning}");
    }
    for warning in render_warnings {
        println!("warning: {}", warning.message());
    }
}

/// What the PDF will be missing, as far as the projected text can tell.
fn snapshot_warnings(
    snapshot: &note_snapshot::SnapshotPlan,
    projected_markdown: &str,
) -> Vec<String> {
    let mut warnings = snapshot
        .warnings
        .iter()
        .map(|warning| warning.message.clone())
        .collect::<Vec<_>>();
    match glyph_coverage(projected_markdown) {
        Ok(uncovered) if !uncovered.is_empty() => warnings.push(format!(
            "uncovered glyphs: {}",
            uncovered
                .iter()
                .map(|ch| format!("U+{:04X} {ch}", u32::from(*ch)))
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Err(error) => {
            warnings.push(format!("glyph coverage unavailable: {error}"))
        }
        _ => {}
    }
    warnings
}

/// Expected `rec-*` ids missing from the rendered PDF destinations.
fn missing_album_destinations(
    expected: &[String],
    dests: &std::collections::BTreeMap<String, u32>,
) -> Vec<String> {
    expected
        .iter()
        .filter(|id| !dests.contains_key(*id))
        .cloned()
        .collect()
}

/// Fail closed when the rendered album PDF drops any record. Runs after the
/// XeLaTeX render and before stamping or installing, so a short PDF leaves
/// no installed PDF, store, or intake behind.
fn check_album_coverage(
    snapshot: &note_snapshot::SnapshotPlan,
    pdf: &Path,
) -> Result<()> {
    let Some(album) = &snapshot.album else {
        return Ok(());
    };
    check_album_destinations(&album.record_anchor_ids, pdf)
}

/// Coverage check over explicit expected destination ids, so unit tests can
/// feed a PDF that lacks one destination without building a snapshot plan.
fn check_album_destinations(expected: &[String], pdf: &Path) -> Result<()> {
    if expected.is_empty() {
        return Ok(());
    }
    let document = lopdf::Document::load(pdf).map_err(|error| {
        CommandError::new(format!(
            "album edition coverage check could not read {}: {error}",
            pdf.display()
        ))
    })?;
    let dests = super::pdf_dests::named_dest_pages(&document);
    let missing = missing_album_destinations(expected, &dests);
    if missing.is_empty() {
        return Ok(());
    }
    let preview = missing
        .iter()
        .take(5)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    Err(CommandError::new(format!(
        "album edition lost {} records ({})",
        missing.len(),
        preview
    )))
}

fn create_markdown_route(
    config: &Config,
    source: &Path,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
    source_display: &str,
) -> Result<()> {
    if options.capture.is_overwrite()
        && let Some(selection) = options.overwrite()
    {
        return overwrite_markdown(
            config, source, scratch, options, listen, selection,
        );
    }
    let plan = plan_markdown(config, source, options, source_display)?;
    create_markdown_plan(config, plan, scratch, options, listen)
}

/// Planned `source_markdown` pointer for dry runs (computable from bytes).
fn print_dry_run_source_store(config: &Config, plan: &CreatePlan) {
    use super::stamp::TargetWorkflow;
    if matches!(plan.workflow, TargetWorkflow::External) {
        println!("source_markdown: none (output outside the library)");
        return;
    }
    let Some(bytes) = plan.source_markdown.as_deref().map(str::as_bytes) else {
        return;
    };
    let Some((ref_type, stem, _)) =
        super::source_store::store_context_for_target(
            config,
            &plan.target_plan(),
        )
    else {
        println!("source_markdown: none (output outside the library)");
        return;
    };
    // Re-derive the stem from the plan (already collision-resolved).
    let _ = stem;
    let (_, pointer) =
        super::source_store::planned_pointer(&ref_type, &plan.stem, bytes);
    println!("source_markdown: {pointer}");
}

/// Planned pointer for snapshot dry runs.
fn print_dry_run_snapshot_store(
    config: &Config,
    plan: &CreatePlan,
    snapshot: &note_snapshot::SnapshotPlan,
) {
    use super::stamp::TargetWorkflow;
    if matches!(plan.workflow, TargetWorkflow::External) {
        println!("source_markdown: none (output outside the library)");
        return;
    }
    let Some((ref_type, _, _)) = super::source_store::store_context_for_target(
        config,
        &plan.target_plan(),
    ) else {
        println!("source_markdown: none (output outside the library)");
        return;
    };
    let (_, pointer) = super::source_store::planned_pointer(
        &ref_type,
        &plan.stem,
        snapshot.projected_markdown.as_bytes(),
    );
    println!("source_markdown: {pointer}");
}

/// Convert a captured web source view and stage it into the overwrite
/// transaction. Eligibility was proven before the fetch; this only
/// decides the source policy. A missing view or conversion failure
/// keeps Clear and warns.
#[allow(clippy::too_many_arguments)]
pub(super) fn stage_web_overwrite_store(
    config: &Config,
    selection: &OverwriteSelection,
    request: &mut OverwriteRequest,
    plan: OverwritePreflight,
    scratch: &Path,
    staged_pdf: &Path,
    rendered_pdf: &Path,
    source_html: Option<&str>,
    code_anchors: Option<&str>,
    origin: String,
    route: &str,
    stripped: &[super::link_gate::GateFinding],
) -> Result<(
    OverwritePreflight,
    Option<super::source_store::StagedStoreFiles>,
)> {
    stage_web_overwrite_store_with_snapshot(
        config,
        selection,
        request,
        plan,
        scratch,
        staged_pdf,
        rendered_pdf,
        source_html,
        code_anchors,
        origin,
        route,
        None,
        None,
        stripped,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn stage_web_overwrite_store_with_audible(
    config: &Config,
    selection: &OverwriteSelection,
    request: &mut OverwriteRequest,
    plan: OverwritePreflight,
    scratch: &Path,
    staged_pdf: &Path,
    rendered_pdf: &Path,
    source_html: Option<&str>,
    code_anchors: Option<&str>,
    origin: String,
    route: &str,
    audible_snapshot: &[u8],
    stripped: &[super::link_gate::GateFinding],
) -> Result<(
    OverwritePreflight,
    Option<super::source_store::StagedStoreFiles>,
)> {
    stage_web_overwrite_store_with_snapshot(
        config,
        selection,
        request,
        plan,
        scratch,
        staged_pdf,
        rendered_pdf,
        source_html,
        code_anchors,
        origin,
        route,
        Some(audible_snapshot),
        None,
        stripped,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn stage_web_overwrite_store_with_video(
    config: &Config,
    selection: &OverwriteSelection,
    request: &mut OverwriteRequest,
    plan: OverwritePreflight,
    scratch: &Path,
    staged_pdf: &Path,
    rendered_pdf: &Path,
    source_html: Option<&str>,
    code_anchors: Option<&str>,
    origin: String,
    route: &str,
    video_snapshot: &[u8],
    stripped: &[super::link_gate::GateFinding],
) -> Result<(
    OverwritePreflight,
    Option<super::source_store::StagedStoreFiles>,
)> {
    stage_web_overwrite_store_with_snapshot(
        config,
        selection,
        request,
        plan,
        scratch,
        staged_pdf,
        rendered_pdf,
        source_html,
        code_anchors,
        origin,
        route,
        None,
        Some(video_snapshot),
        stripped,
    )
}

#[allow(clippy::too_many_arguments)]
fn stage_web_overwrite_store_with_snapshot(
    config: &Config,
    selection: &OverwriteSelection,
    request: &mut OverwriteRequest,
    plan: OverwritePreflight,
    scratch: &Path,
    staged_pdf: &Path,
    rendered_pdf: &Path,
    source_html: Option<&str>,
    code_anchors: Option<&str>,
    origin: String,
    route: &str,
    audible_snapshot: Option<&[u8]>,
    video_snapshot: Option<&[u8]>,
    stripped: &[super::link_gate::GateFinding],
) -> Result<(
    OverwritePreflight,
    Option<super::source_store::StagedStoreFiles>,
)> {
    match super::web_source::prepare_web_store(
        source_html,
        code_anchors,
        rendered_pdf,
        route,
    ) {
        Ok(prepared) => {
            prepared.print_warnings();
            request.clear_source_markdown = false;
            request.planned_source_store = Some(
                super::source_store::PlannedSourceStore::for_bytes_with_snapshots(
                    &plan.ref_type,
                    &plan.member.stem,
                    &prepared.source_bytes,
                    audible_snapshot.is_some(),
                    video_snapshot.is_some(),
                ),
            );
            let plan = super::overwrite::prepare(
                config,
                selection.family.selected_member(),
                request,
                &plan.planned_date,
            )
            .map_err(|refusal| refusal.command_error())?;
            let catalog = super::web_source::catalog_without_stripped(
                &prepared.catalog,
                stripped,
            );
            let extras = super::source_store::StoreCatalogExtras {
                video_snapshot: video_snapshot.map(<[u8]>::to_vec),
                ..Default::default()
            };
            let staged = stage_overwrite_source_store(
                config,
                &plan,
                scratch,
                &prepared.source_bytes,
                route,
                origin,
                None,
                None,
                None,
                staged_pdf,
                &catalog,
                audible_snapshot,
                extras,
            )?;
            Ok((plan, Some(staged)))
        }
        Err(skip) => {
            super::web_source::print_web_overwrite_skip(&skip);
            Ok((plan, None))
        }
    }
}

/// Stage `source.md` and `code.json` in scratch for an overwrite. The
/// transaction installs them under `bob_sync.lock`.
fn stage_overwrite_source_store(
    _config: &Config,
    plan: &OverwritePreflight,
    scratch: &Path,
    source_bytes: &[u8],
    route: &str,
    origin: String,
    source_note: Option<String>,
    source_note_sha256: Option<String>,
    source_note_options: Option<Vec<String>>,
    staged_pdf: &Path,
    catalog: &super::code_catalog::CatalogOutcome,
    audible_snapshot: Option<&[u8]>,
    extras: super::source_store::StoreCatalogExtras,
) -> Result<super::source_store::StagedStoreFiles> {
    let pdf_sha256 = super::io::sha256_file(staged_pdf).map_err(|error| {
        CommandError::new(format!(
            "hash staged overwrite PDF {}: {error}",
            staged_pdf.display()
        ))
    })?;
    let pdf_rel = plan.pdf_path.clone();
    let params = super::source_store::StoreWriteParams {
        ref_type: &plan.ref_type,
        stem: &plan.member.stem,
        source_bytes,
        route,
        origin,
        source_note,
        source_note_sha256,
        source_note_options,
        pdf_rel,
        pdf_sha256,
        catalog,
        verified: None,
        audible_snapshot,
        video_snapshot: extras.video_snapshot.as_deref(),
        files: extras.files,
        source_repo: extras.source_repo,
    };
    super::source_store::stage_store_files(
        &scratch.join("ref-source-store"),
        params,
    )
}

/// Persist the write-once source store for the Markdown / `-M` route and
/// print the `source_markdown:` and `code:` lines. External targets print
/// the `none` line and write nothing. Store failures warn and never fail
/// the create. The store keeps the author's original bytes; the frozen
/// file (with the callout header projection) is render-only.
fn persist_markdown_store(
    config: &Config,
    plan: &CreatePlan,
    frozen_source: &Path,
    catalog: &super::code_catalog::CatalogOutcome,
    print_options: Option<Vec<String>>,
    extras: super::source_store::StoreCatalogExtras,
) -> Option<String> {
    use super::stamp::TargetWorkflow;
    if matches!(plan.workflow, TargetWorkflow::External) {
        println!("source_markdown: none (output outside the library)");
        return None;
    }
    let _ = frozen_source;
    let Some(markdown) = plan.source_markdown.as_deref() else {
        eprintln!(
            "warning: Markdown render has no source bytes for {}; skipping source store",
            plan.source
        );
        return None;
    };
    let source_bytes = markdown.as_bytes().to_vec();
    let route = if plan.source_kind == "vault note" {
        "plain_note"
    } else {
        "markdown"
    };
    let source_note = plan.source_note.clone();
    let source_note_sha256 = source_note
        .as_ref()
        .map(|_| super::source_store::sha256_hex(&source_bytes));
    let source_note_options = print_options.filter(|_| source_note.is_some());
    let origin = plan.source.clone();
    match super::source_store::write_for_create(
        config,
        &plan.target_plan(),
        &plan.target,
        &source_bytes,
        route,
        origin,
        source_note,
        source_note_sha256,
        source_note_options,
        catalog,
        None,
        extras,
    ) {
        Some(outcome) => {
            println!("source_markdown: {}", outcome.pointer);
            println!("code: {}", super::source_store::code_summary(catalog));
            println!("links: {}", super::source_store::link_summary(catalog));
            Some(outcome.pointer)
        }
        None => {
            // Warning already printed; keep the pointer line honest.
            // Recompute the planned pointer so agents still see the path.
            if let Some((ref_type, _, _)) =
                super::source_store::store_context_for_target(
                    config,
                    &plan.target_plan(),
                )
            {
                let (_, pointer) = super::source_store::planned_pointer(
                    &ref_type,
                    &plan.stem,
                    &source_bytes,
                );
                println!("source_markdown: {pointer}");
            }
            None
        }
    }
}

/// Persist the store for the snapshot route (projected Markdown bytes).
fn persist_snapshot_store(
    config: &Config,
    plan: &CreatePlan,
    snapshot: &note_snapshot::SnapshotPlan,
    catalog: &super::code_catalog::CatalogOutcome,
    options: &CreateOptions,
) -> Option<String> {
    let quiet = options.quiet;
    use super::stamp::TargetWorkflow;
    if matches!(plan.workflow, TargetWorkflow::External) {
        if !quiet {
            println!("source_markdown: none (output outside the library)");
        }
        return None;
    }
    let source_bytes = snapshot.projected_markdown.as_bytes();
    let origin = snapshot.note.canonical_path.display().to_string();
    let source_note = Some(snapshot.note.identity.route.clone());
    let source_note_sha256 = Some(snapshot.source_digest.clone());
    match super::source_store::write_for_create(
        config,
        &plan.target_plan(),
        &plan.target,
        source_bytes,
        "note_snapshot",
        origin,
        source_note,
        source_note_sha256,
        source_note_options(options),
        catalog,
        None,
        super::source_store::StoreCatalogExtras::default(),
    ) {
        Some(outcome) => {
            if !quiet {
                println!("source_markdown: {}", outcome.pointer);
                println!(
                    "code: {}",
                    super::source_store::code_summary(catalog)
                );
                println!(
                    "links: {}",
                    super::source_store::link_summary(catalog)
                );
            }
            Some(outcome.pointer)
        }
        None => {
            if let Some((ref_type, _, _)) =
                super::source_store::store_context_for_target(
                    config,
                    &plan.target_plan(),
                )
            {
                let (_, pointer) = super::source_store::planned_pointer(
                    &ref_type,
                    &plan.stem,
                    source_bytes,
                );
                if !quiet {
                    println!("source_markdown: {pointer}");
                }
            }
            None
        }
    }
}

/// Freeze the bytes already captured by the planner so both pandoc passes
/// and the final renderer consume the same Markdown snapshot.
///
/// The frozen file carries the callout header projection
/// (`separate_callout_headers`); `plan.source_markdown` and the saved
/// `source.md` keep the author's original bytes.
fn freeze_markdown_source(
    plan: &CreatePlan,
    scratch: &Path,
) -> Result<PathBuf> {
    let markdown = plan.source_markdown.as_deref().ok_or_else(|| {
        CommandError::new(format!(
            "Markdown render has no frozen source bytes for {}",
            plan.source
        ))
    })?;
    let filename = Path::new(&plan.source).file_name().ok_or_else(|| {
        CommandError::new(format!(
            "Markdown source has no file name: {}",
            plan.source
        ))
    })?;
    let directory = scratch.join("frozen");
    fs::create_dir_all(&directory).map_err(|error| {
        CommandError::new(format!(
            "create frozen Markdown directory {}: {error}",
            directory.display()
        ))
    })?;
    let frozen = directory.join(filename);
    let projected = super::callouts::separate_callout_headers(markdown);
    fs::write(&frozen, projected.as_ref()).map_err(|error| {
        CommandError::new(format!(
            "write frozen Markdown source {}: {error}",
            frozen.display()
        ))
    })?;
    Ok(frozen)
}

fn create_markdown_plan(
    config: &Config,
    mut plan: CreatePlan,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
) -> Result<()> {
    let styler = Styler::detect();
    // With --listen the staged render doubles as the narration source:
    // `{target}` and `{pdf}` are `<scratch>/<stem>.pdf`, and the listen
    // card's Play URI targets `<stem>.mp3`.
    let listen_setup = match listen {
        Some(command) => {
            let stem = plan
                .target
                .file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or_else(|| {
                    CommandError::new(format!(
                        "target has no file stem: {}",
                        plan.target.display()
                    ))
                })?
                .to_string();
            let flow = super::listen::plan_listen_flow(
                &plan.target_plan(),
                scratch,
                &stem,
            )?;
            plan.audio = Some(listen_audio_plan(&flow));
            Some((command, flow, scratch.path().join(format!("{stem}.pdf"))))
        }
        None => None,
    };
    let audio_uri = play_uri(config, &plan)?;
    if options.dry_run {
        // Attributed `-d -j` replaces the whole human preview, including
        // source-store and local-link lines that follow `print_plan`.
        let relate_to =
            relate_to_preview(config, options, &plan.workflow, &plan.ref_type);
        if (options.producer.is_some() || relate_to.is_some())
            && emit_json_dry_run(options, relate_to.as_ref(), None, None)
        {
            return Ok(());
        }
        if let Some((command, flow, render_path)) = &listen_setup {
            println!(
                "{}",
                super::listen::would_run_line(
                    command,
                    &super::listen::ListenValues {
                        target: render_path.display().to_string(),
                        pdf: render_path.clone(),
                        audio: flow.scratch_audio.clone(),
                        title: plan.title.clone(),
                    },
                )
            );
        }
        print_plan(config, &plan, options, relate_to.as_ref(), &styler)?;
        print_dry_run_source_store(config, &plan);
        if let Some(markdown) = plan.source_markdown.as_deref() {
            if let Some(line) = super::diagrams::dry_run_line(markdown) {
                println!("{line}");
            }
            let carry_key = super::source_store::store_context_for_target(
                config,
                &plan.target_plan(),
            )
            .map(|(ref_type, stem, _)| (ref_type, stem));
            if let Some(line) = super::local_links::dry_run_line_with_carry(
                pandoc_command().as_deref(),
                Path::new(&plan.source),
                markdown,
                &config.bob_dir,
                scratch.path(),
                carry_key.as_ref().map(|(ref_type, stem)| {
                    (ref_type.as_str(), stem.as_str(), markdown.as_bytes())
                }),
            ) {
                println!("{line}");
            }
        }
        println!("writes: none");
        return Ok(());
    }
    let pandoc = pandoc_command().ok_or_else(|| {
        CommandError::new(format!(
            "pandoc command not found; install pandoc or set {ENV_PANDOC_COMMAND}"
        ))
    })?;
    // Do not create the target parent before the listen: a failed listen
    // must leave `xlib/` untouched. `atomic_copy` creates parents at
    // install time.
    if plan.target.parent().is_none() {
        return Err(CommandError::new(format!(
            "target has no parent directory: {}",
            plan.target.display()
        )));
    }
    let render_path = match &listen_setup {
        Some((.., path)) => path.clone(),
        None => scratch.path().join("render.pdf"),
    };
    let (layout_default, prose_words) = table_layout_settings()?;
    let mut filters =
        write_render_filters(scratch.path(), &layout_default, prose_words)?;
    let frozen_source = freeze_markdown_source(&plan, scratch.path())?;
    let diagram_pass = super::diagrams::prepare(
        Some(pandoc.as_os_str()),
        super::diagrams::DiagramSource::Path(&frozen_source),
        super::diagrams::DiagramRoute {
            reader: super::diagrams::DiagramReader::Inferred,
            text_width_pt: GENERIC_DIAGRAM_TEXT_WIDTH_PT,
            text_height_pt: GENERIC_DIAGRAM_TEXT_HEIGHT_PT,
        },
        scratch.path(),
        Path::new(&plan.source).parent(),
    );
    filters.diagrams = diagram_pass.filter.clone();
    let carry_key = super::source_store::store_context_for_target(
        config,
        &plan.target_plan(),
    )
    .map(|(ref_type, stem, _)| (ref_type, stem));
    let local_links_pass = attach_local_links(
        Some(pandoc.as_os_str()),
        &frozen_source,
        Path::new(&plan.source),
        plan.source_markdown.as_deref().unwrap_or(""),
        &config.bob_dir,
        scratch.path(),
        &mut filters,
        carry_key.as_ref().and_then(|(ref_type, stem)| {
            plan.source_markdown.as_deref().map(|markdown| {
                (ref_type.as_str(), stem.as_str(), markdown.as_bytes())
            })
        }),
    );
    let (page_count, render_reports) = match &listen_setup {
        Some((command, flow, _)) => {
            let render_reports = render_temp_pdf_from(
                &pandoc,
                &plan,
                &render_path,
                &filters,
                audio_uri.as_deref(),
                Some(&frozen_source),
                Some(&config.bob_dir),
            )?;
            let values = super::listen::ListenValues {
                target: render_path.display().to_string(),
                pdf: render_path.clone(),
                audio: flow.scratch_audio.clone(),
                title: plan.title.clone(),
            };
            super::listen::run_listen(command, &values)
                .map_err(|error| error.into_command_error())?;
            // The vault may have changed during a long listen.
            if let Err(error) = super::refuse_target_collisions(
                &plan.target,
                &plan.sidecar,
                &plan.workflow,
                options.force.is_some(),
            ) {
                return Err(super::listen::post_listen_error(
                    scratch,
                    &flow.scratch_audio,
                    error.to_string(),
                    bind_create_hint(&plan.source, &flow.scratch_audio),
                ));
            }
            let marker = stamp_marker_for_outcome(
                &plan,
                options,
                &render_reports.return_links,
            )?;
            // The episode installs with the stamped render inside the
            // granted boundary, so a hold keeps the scratch audio with its
            // rebind hint and publishes neither.
            let session =
                super::marker_write::MarkerWriteSession::for_explicit_write()
                    .map_err(|error| {
                    super::listen::post_listen_error(
                        scratch,
                        &flow.scratch_audio,
                        error.to_string(),
                        bind_create_hint(&plan.source, &flow.scratch_audio),
                    )
                })?;
            let page_count = match stamp_and_install_with_listen(
                &session,
                &render_path,
                &plan.target,
                &marker,
                &PdfInfo::default(),
                flow,
                options.force.is_some(),
                local_links_pass
                    .carry
                    .as_ref()
                    .map(|carry| (carry, config.bob_dir.as_path())),
            ) {
                Ok(page_count) => page_count,
                Err(error) => {
                    return Err(super::listen::post_listen_error(
                        scratch,
                        &flow.scratch_audio,
                        error.to_string(),
                        bind_create_hint(&plan.source, &flow.scratch_audio),
                    ));
                }
            };
            (page_count, render_reports)
        }
        None => {
            let render_result = render_temp_pdf_from(
                &pandoc,
                &plan,
                &render_path,
                &filters,
                audio_uri.as_deref(),
                Some(&frozen_source),
                Some(&config.bob_dir),
            );
            // Companion audio installs with the stamped render inside the
            // granted boundary, so a hold publishes neither.
            let install_result = render_result.and_then(|render_reports| {
                stamp_marker_for_outcome(
                    &plan,
                    options,
                    &render_reports.return_links,
                )
                .and_then(|marker| {
                    let session =
                        super::marker_write::MarkerWriteSession::for_explicit_write()?;
                    super::stamp::stamp_and_install_with_carry(
                        &session,
                        &render_path,
                        &plan.target,
                        &marker,
                        &PdfInfo::default(),
                        plan.audio.as_ref(),
                        local_links_pass.carry.as_ref(),
                        Some(&config.bob_dir),
                    )
                    .map(|page_count| (render_reports, page_count))
                })
            });
            let (render_reports, page_count) = match install_result {
                Ok((render_reports, page_count)) => {
                    (render_reports, page_count)
                }
                Err(error) => {
                    return Err(error);
                }
            };
            (page_count, render_reports)
        }
    };
    println!(
        "{} created Highlights-ready PDF",
        styler.success_prefix(false)
    );
    println!("source: {}", plan.source);
    print_reread_or_renamed(&plan.target_plan(), options);
    println!("pdf: {}", plan.target.display());
    if let Some(audio) = &plan.audio {
        println!("audio: {} (from {})", audio.dest.display(), audio.origin);
    } else {
        println!("audio: none");
    }
    if let Some(uri) = audio_uri {
        println!("audio_link: {uri}");
    }
    println!("title: {}", plan.title);
    if let Some(captured) = &plan.captured {
        println!("captured: {captured}");
    }
    println!("status: {}", options.status);
    println!("parent: {}", options.parent);
    if let Some(id) = &plan.id {
        println!("id: {id}");
    }
    println!("pages: {page_count}");
    let source_pointer = persist_markdown_store(
        config,
        &plan,
        &frozen_source,
        &render_reports.code_catalog,
        source_note_options(options),
        super::source_store::StoreCatalogExtras {
            files: catalog_files(&local_links_pass),
            source_repo: local_links_pass.source_repo.clone(),
            video_snapshot: None,
        },
    );
    super::return_links::emit_outcome(&render_reports.return_links, &styler);
    local_links_pass.emit(&styler);
    super::table_layout::emit_outcome(&render_reports.table_layout, &styler);
    super::image_guard::emit_outcome(&render_reports.image_guard, &styler);
    diagram_pass.emit(&styler);
    finish_create_intake(
        config,
        &plan.target_plan(),
        options.keep_intake_reason.as_deref(),
        source_pointer.as_deref(),
        options.book_birth.as_ref(),
        options.birth_minute,
        options.relate_to.as_ref(),
    )?;
    Ok(())
}

fn create_local_pdf_route(
    config: &Config,
    source: &Path,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
    source_display: &str,
) -> Result<()> {
    let canonical = fs::canonicalize(source).map_err(|error| {
        CommandError::new(format!(
            "resolve PDF file {}: {error}",
            source.display()
        ))
    })?;
    // Attach when the target itself is an existing capture. A reread
    // narrates a new reading instead, overwrite replaces in place, and a
    // library PDF as TARGET never produces a preflight: under reread or
    // overwrite force the library-PDF refusal (with its source_url hint)
    // wins even with `-L`, while `-L` without force still attaches here.
    if matches!(options.capture, CaptureOutcome::Fresh)
        && !matches!(
            options.force,
            Some(super::force::ForceMode::Reread)
                | Some(super::force::ForceMode::Overwrite)
        )
        && let Some(command) = listen
        && let Some(attach) =
            attach_mod::attach_for_local_pdf(config, &canonical)?
    {
        refuse_book_birth_for_attach(options)?;
        let source_line = format!("source: {} (PDF)", canonical.display());
        let target_value = canonical.display().to_string();
        return attach_mod::run_attach(
            config,
            command,
            &attach,
            &source_line,
            &target_value,
            options.dry_run,
            options.keep_intake_reason.as_deref(),
            options.relate_to.as_ref(),
            scratch,
        );
    }
    pdf_target_mod::check_local_pdf_identity(config, source)?;
    let clock = super::note::capture_clock();
    let mut pdf_plan = pdf_target_mod::plan_local_pdf(
        &canonical,
        options.name.as_deref(),
        options.title.as_deref(),
        options.author.as_deref(),
        options.published.as_deref(),
        Some(&pdf_progress),
        Some(&clock.stamp),
    )?;
    // `plan_local_pdf` stamps `captured` from the caller's clock read so
    // the marker and the printed `captured:` line share one value.
    if pdf_plan.captured.is_none() {
        pdf_plan.captured = Some(clock.stamp.clone());
    }
    let ref_type =
        default_ref_type_for_kind("pdf", options.ref_type.as_deref())?;
    check_book_birth_ref_type(&ref_type, options)?;
    if let Some(selection) = options.overwrite() {
        return overwrite_local_pdf(
            config, &canonical, &pdf_plan, scratch, options, listen, selection,
        );
    }
    let identity = DefaultTargetIdentity::Title(pdf_plan.title.clone());
    // A reread plans its allocated `<root>__vN` stem with no suffix
    // fallback and always stamps `id`; `-o` on a captured reread was
    // refused at preflight.
    let target_plan = match options.reread() {
        Some(preflight) => super::recapture::plan_reread_target(
            config,
            &preflight.plan.stem,
            &ref_type,
            &identity,
        )?,
        None => plan_target_for(
            config,
            &pdf_plan.stem,
            &ref_type,
            options.output.as_ref(),
            options.force,
            options.include_id,
            &identity,
            source_display,
        )?,
    };
    let final_stem = target_plan.stem.clone();
    // An out-of-vault marked PDF is already captured: refuse before any
    // write (in-vault cases were handled by attach/identity above).
    {
        let library_hint: Option<&Path> = match &target_plan.workflow {
            TargetWorkflow::Intake {
                library_destination,
            } => Some(library_destination),
            _ => None,
        };
        pdf_target_mod::refuse_marked_pdf(&canonical, library_hint)?;
    }
    let audio =
        plan_pdf_audio(config, &target_plan, options, Some(&canonical))?;
    // With --listen `{target}` is the source path and `{pdf}` is the
    // unstaged scratch copy; the library check runs now, the intake
    // byte check after the run.
    let (listen_flow, audio) = match listen {
        Some(command) => {
            let flow = super::listen::plan_listen_flow(
                &target_plan,
                scratch,
                &final_stem,
            )?;
            let display = listen_audio_plan(&flow);
            (Some((command, flow)), Some(display))
        }
        None => (None, audio),
    };
    // Rereads always stamp `id` equal to the final stem so the birth
    // lineage can key on it.
    let id = if options.include_id || options.reread().is_some() {
        Some(final_stem.clone())
    } else {
        None
    };
    let marker = pdf_target_mod::compose_pdf_marker(
        &options.status,
        &options.parent,
        &pdf_plan,
        id.as_deref(),
        options.producer.as_ref(),
    )?;
    let info = PdfInfo {
        title: Some(pdf_plan.title.clone()),
        author: pdf_plan.author.clone(),
    };
    let styler = Styler::detect();
    if options.dry_run {
        if !options.json
            && let Some((command, flow)) = &listen_flow
        {
            let unstamped = scratch.path().join(format!("{final_stem}.pdf"));
            println!(
                "{}",
                super::listen::would_run_line(
                    command,
                    &super::listen::ListenValues {
                        target: canonical.display().to_string(),
                        pdf: unstamped,
                        audio: flow.scratch_audio.clone(),
                        title: pdf_plan.title.clone(),
                    },
                )
            );
        }
        print_pdf_dry_run(
            config,
            &styler,
            &canonical.display().to_string(),
            "PDF",
            &target_plan,
            &pdf_plan,
            id.as_deref(),
            &marker,
            audio.as_ref(),
            options,
            &[],
            Some(canonical.as_path()),
            &ref_type,
        )?;
        return Ok(());
    }
    let installed = match &listen_flow {
        Some((command, flow)) => {
            let unstamped = scratch.path().join(format!("{final_stem}.pdf"));
            fs::copy(&canonical, &unstamped).map_err(|error| {
                CommandError::new(format!(
                    "stage PDF {}: {error}",
                    canonical.display()
                ))
            })?;
            stamp_listen_and_install_pdf(
                scratch,
                &target_plan,
                command,
                flow,
                &canonical.display().to_string(),
                &unstamped,
                &pdf_plan.title,
                &canonical.display().to_string(),
                &unstamped,
                &marker,
                &info,
                options.force.is_some(),
            )?
        }
        None => {
            let (stamped, page_count) = pdf_target_mod::stamp_pdf_to_scratch(
                &canonical, scratch, &marker, &info,
            )?;
            pdf_target_mod::install_stamped_pdf(
                &stamped,
                &target_plan.target,
                audio.as_ref(),
                page_count,
            )?
        }
    };
    let bytes = fs::metadata(&target_plan.target)
        .map(|m| m.len())
        .unwrap_or(0);
    println!(
        "{} created Highlights-ready PDF",
        styler.success_prefix(false)
    );
    println!("source: {} (PDF)", canonical.display());
    print_reread_or_renamed(&target_plan, options);
    println!("pdf: {}", target_plan.target.display());
    if let Some(audio) = &audio {
        println!("audio: {} (from {})", audio.dest.display(), audio.origin);
    } else {
        println!("audio: none");
    }
    println!("title: {}", pdf_plan.title);
    if let Some(author) = &pdf_plan.author {
        println!("author: {author}");
    }
    if let Some(published) = &pdf_plan.published {
        println!("published: {published}");
    }
    if let Some(captured) = &pdf_plan.captured {
        println!("captured: {captured}");
    }
    println!("status: {}", options.status);
    println!("parent: {}", options.parent);
    if let Some(id) = &id {
        println!("id: {id}");
    }
    println!(
        "pages: {installed} · size: {}",
        super::clip::format_bytes(bytes)
    );
    finish_create_intake(
        config,
        &target_plan,
        options.keep_intake_reason.as_deref(),
        None,
        options.book_birth.as_ref(),
        options.birth_minute,
        options.relate_to.as_ref(),
    )?;
    Ok(())
}

/// Replace a filed PDF-URL member in place. The fetched redirect is
/// validated against the selected family before publication, and the
/// executor's locked recheck still applies after long renders.
fn overwrite_pdf_url(
    config: &Config,
    url: super::clip_url::WebUrl,
    downloaded: PathBuf,
    final_url: String,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
    selection: &OverwriteSelection,
) -> Result<()> {
    let clock = super::note::capture_clock();
    let pdf_plan = pdf_target_mod::plan_pdf_url(
        &url,
        &downloaded,
        None,
        options.title.as_deref(),
        options.author.as_deref(),
        options.published.as_deref(),
        &clock.stamp,
        &clock.date,
        Some(&pdf_progress),
    )?;
    let pdf_outline =
        crate::native::books::sources::pdf_toc::from_pdf_path(&downloaded);
    let book_selection = overwrite_book_selection(
        options,
        crate::native::books::BookSourceKind::Pdf,
        None,
        Some(&pdf_outline),
    )?;
    let (plan, request, replacing) =
        prepare_local_overwrite_with_book_selection(
            config,
            options,
            selection,
            OverwriteSourcePolicy::Clear,
            Some(book_selection),
            Some(&pdf_plan.title),
        )?;
    super::recapture::refuse_redirected_overwrite(
        config,
        &url.dedupe_key,
        &final_url,
        selection,
    )?;
    let library_pdf = config.bob_dir.join(&plan.pdf_path);
    pdf_target_mod::refuse_marked_pdf(&downloaded, Some(&library_pdf))?;
    let title = pdf_plan.title.clone();
    if options.dry_run {
        super::overwrite::local::print_dry_run(
            &plan,
            &title,
            replacing,
            options.explicit_status.as_deref(),
            options.json,
            request.book_selection.as_ref(),
        );
        return Ok(());
    }
    let mut extras = Vec::new();
    if let Some(source_url) = &pdf_plan.source_url {
        extras.push(("source_url", MarkerValue::String(source_url.clone())));
    }
    if let Some(author) = &pdf_plan.author {
        extras.push(("author", MarkerValue::String(author.clone())));
    }
    if let Some(published) = &pdf_plan.published {
        extras.push(("published", MarkerValue::String(published.clone())));
    }
    let info = PdfInfo {
        title: Some(title.clone()),
        author: pdf_plan.author.clone(),
    };
    let stamped = stamp_overwrite_source(
        config,
        &plan,
        options,
        &downloaded,
        scratch,
        &title,
        extras,
        &info,
    )?;
    let audio = stage_overwrite_audio(
        options,
        &plan,
        &request,
        scratch,
        listen,
        &url.cleaned,
        &stamped,
        &title,
    )?;
    finish_local_overwrite(
        config,
        options,
        &plan,
        &request,
        stamped,
        audio,
        &title,
        replacing,
        scratch,
        &url.cleaned,
        None,
    )
}

fn create_pdf_url_route(
    config: &Config,
    url: super::clip_url::WebUrl,
    downloaded: PathBuf,
    final_url: String,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    recorded: &[sources_mod::RecordedSource],
    listen: Option<&super::listen::ListenCommand>,
) -> Result<()> {
    if let Some(selection) = options.overwrite().cloned() {
        return overwrite_pdf_url(
            config, url, downloaded, final_url, scratch, options, listen,
            &selection,
        );
    }
    let clock = super::note::capture_clock();
    let captured = clock.stamp.clone();
    let pdf_plan = pdf_target_mod::plan_pdf_url(
        &url,
        &downloaded,
        options.name.as_deref(),
        options.title.as_deref(),
        options.author.as_deref(),
        options.published.as_deref(),
        &clock.stamp,
        &clock.date,
        Some(&pdf_progress),
    )?;
    let ref_type =
        default_ref_type_for_kind("pdf", options.ref_type.as_deref())?;
    check_book_birth_ref_type(&ref_type, options)?;
    let identity = DefaultTargetIdentity::Url {
        keys: vec![url.dedupe_key.clone()],
        recorded,
    };
    // A reread plans its allocated `<root>__vN` stem with no suffix
    // fallback; ordinary captures plan from the fetched slug.
    let target_plan = match options.reread() {
        Some(preflight) => super::recapture::plan_reread_target(
            config,
            &preflight.plan.stem,
            &ref_type,
            &identity,
        )?,
        None => plan_target_for(
            config,
            &pdf_plan.stem,
            &ref_type,
            options.output.as_ref(),
            options.force,
            true,
            &identity,
            &url.cleaned,
        )?,
    };
    let final_stem = target_plan.stem.clone();
    // The stem is only known after the fetch, so a race that captured
    // the URL mid-fetch attaches here instead of refusing. A reread
    // narrates its new reading instead, and re-resolves its keys against
    // the live index (a redirected fetch that now claims another family
    // refuses).
    if options.reread().is_none()
        && let Some(command) = listen
        && let Some(hit) = sources_mod::find_refusing_hit(
            recorded,
            &url.dedupe_key,
            Some(&target_plan.target),
            options.force.is_some(),
        )
    {
        refuse_book_birth_for_attach(options)?;
        let hit = super::recapture::newest_reading_hit(config, recorded, &hit);
        let attach = attach_mod::attach_for_dedupe_hit(config, &hit)?;
        return attach_mod::run_attach(
            config,
            command,
            &attach,
            &format!("source: {} (PDF)", url.cleaned),
            &url.cleaned,
            options.dry_run,
            options.keep_intake_reason.as_deref(),
            options.relate_to.as_ref(),
            scratch,
        );
    }
    if let Some(preflight) = options.reread() {
        let fresh_recorded = sources_mod::collect_recorded_source_urls(config)
            .map_err(|error| CommandError::new(error.message.clone()))?;
        let rows = super::recapture::index_rows(config);
        let mut wanted = std::collections::BTreeSet::new();
        wanted.insert(url.dedupe_key.clone());
        let fresh = super::recapture::preflight_for_url(
            config,
            &rows,
            &fresh_recorded,
            &wanted,
            options.name.as_deref(),
            None,
            options.force,
            &url.cleaned,
        )?;
        if fresh.is_some_and(|next| next.plan.stem != target_plan.stem) {
            return Err(CommandError::new(format!(
                "reread {} is already filed; nothing written",
                target_plan.stem,
            )));
        }
        // A redirect that now claims another family refuses before
        // writing, even when the pre-fetch key still selects our family.
        super::recapture::refuse_redirected_reread(
            config,
            &url.dedupe_key,
            &final_url,
            preflight,
        )?;
        let _ = preflight;
    } else {
        check_dedupe_with_listen_hint(
            config,
            recorded,
            &url.dedupe_key,
            Some(&target_plan.target),
            options.force.is_some(),
        )?;
    }
    // A downloaded PDF that already carries a marker is already captured.
    {
        let library_hint: Option<&Path> = match &target_plan.workflow {
            TargetWorkflow::Intake {
                library_destination,
            } => Some(library_destination),
            _ => None,
        };
        pdf_target_mod::refuse_marked_pdf(&downloaded, library_hint)?;
    }
    let audio = plan_pdf_audio(config, &target_plan, options, None)?;
    // With --listen `{target}` is the cleaned URL and `{pdf}` is the
    // downloaded scratch copy.
    let (listen_flow, audio) = match listen {
        Some(command) => {
            let flow = super::listen::plan_listen_flow(
                &target_plan,
                scratch,
                &final_stem,
            )?;
            let display = listen_audio_plan(&flow);
            (Some((command, flow)), Some(display))
        }
        None => (None, audio),
    };
    let id = Some(final_stem.clone());
    let marker = pdf_target_mod::compose_pdf_marker(
        &options.status,
        &options.parent,
        &pdf_plan,
        id.as_deref(),
        options.producer.as_ref(),
    )?;
    let info = PdfInfo {
        title: Some(pdf_plan.title.clone()),
        author: pdf_plan.author.clone(),
    };
    let styler = Styler::detect();
    if options.dry_run {
        if !options.json
            && let Some((command, flow)) = &listen_flow
        {
            println!(
                "{}",
                super::listen::would_run_line(
                    command,
                    &super::listen::ListenValues {
                        target: url.cleaned.clone(),
                        pdf: downloaded.clone(),
                        audio: flow.scratch_audio.clone(),
                        title: pdf_plan.title.clone(),
                    },
                )
            );
        }
        print_pdf_dry_run(
            config,
            &styler,
            &url.cleaned,
            "PDF",
            &target_plan,
            &pdf_plan,
            id.as_deref(),
            &marker,
            audio.as_ref(),
            options,
            &sources_mod::legacy_hits(recorded, &url.dedupe_key),
            Some(downloaded.as_path()),
            &ref_type,
        )?;
        return Ok(());
    }
    let installed = match &listen_flow {
        Some((command, flow)) => stamp_listen_and_install_pdf(
            scratch,
            &target_plan,
            command,
            flow,
            &url.cleaned,
            &downloaded,
            &pdf_plan.title,
            &url.cleaned,
            &downloaded,
            &marker,
            &info,
            options.force.is_some(),
        )?,
        None => {
            let (stamped, page_count) = pdf_target_mod::stamp_pdf_to_scratch(
                &downloaded,
                scratch,
                &marker,
                &info,
            )?;
            pdf_target_mod::install_stamped_pdf(
                &stamped,
                &target_plan.target,
                audio.as_ref(),
                page_count,
            )?
        }
    };
    let bytes = fs::metadata(&target_plan.target)
        .map(|m| m.len())
        .unwrap_or(0);
    println!(
        "{} created Highlights-ready PDF",
        styler.success_prefix(false)
    );
    println!("source: {} (PDF)", url.cleaned);
    print_reread_or_renamed(&target_plan, options);
    println!("pdf: {}", target_plan.target.display());
    if let Some(audio) = &audio {
        println!("audio: {} (from {})", audio.dest.display(), audio.origin);
    } else {
        println!("audio: none");
    }
    println!("title: {}", pdf_plan.title);
    if let Some(author) = &pdf_plan.author {
        println!("author: {author}");
    }
    if let Some(published) = &pdf_plan.published {
        println!("published: {published}");
    }
    println!("captured: {captured}");
    println!("status: {}", options.status);
    println!("parent: {}", options.parent);
    println!("id: {final_stem}");
    println!(
        "pages: {installed} · size: {}",
        super::clip::format_bytes(bytes)
    );
    finish_create_intake(
        config,
        &target_plan,
        options.keep_intake_reason.as_deref(),
        None,
        options.book_birth.as_ref(),
        options.birth_minute,
        options.relate_to.as_ref(),
    )?;
    Ok(())
}

/// Replace a filed arXiv member in place. Eligibility is proven before
/// the API and PDF fetches; the fetched redirect is validated against
/// the selected family before publication.
fn overwrite_arxiv(
    config: &Config,
    paper: super::arxiv::ArxivPaper,
    url: super::clip_url::WebUrl,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    listen: Option<&super::listen::ListenCommand>,
    selection: &OverwriteSelection,
) -> Result<()> {
    let clock = super::note::capture_clock();
    let (metadata, warning) = super::arxiv::fetch_metadata(
        &paper,
        scratch.path(),
        Some(&fetch_progress),
    );
    if let Some(warning) = warning {
        eprintln!("warning: {warning}");
    }
    let dest = scratch.path().join("arxiv.pdf");
    let pdf_url = paper.pdf_url();
    let fetch =
        super::fetch::fetch_url(&pdf_url, &dest, 300, Some(&fetch_progress))
            .map_err(|error| match error.hint() {
                Some(hint) => CommandError::new(format!(
                    "fetch arXiv PDF {pdf_url}: {}\nhint: {hint}",
                    error.message()
                )),
                None => CommandError::new(format!(
                    "fetch arXiv PDF {pdf_url}: {}",
                    error.message()
                )),
            })?;
    if !(200..300).contains(&fetch.status) {
        return Err(CommandError::new(format!(
            "server returned HTTP {} for {pdf_url}",
            fetch.status
        )));
    }
    if !target_mod::file_starts_with_pdf(&dest) {
        return Err(CommandError::new(format!(
            "server said PDF but sent something else: {pdf_url}"
        )));
    }
    let pdf_plan = pdf_target_mod::plan_arxiv(
        &paper,
        None,
        options.title.as_deref(),
        options.author.as_deref(),
        options.published.as_deref(),
        metadata.as_ref(),
        &dest,
        &clock.stamp,
        Some(&pdf_progress),
    )?;
    super::recapture::refuse_redirected_overwrite(
        config,
        &paper.dedupe_key(),
        &fetch.final_url,
        selection,
    )?;
    let pdf_outline =
        crate::native::books::sources::pdf_toc::from_pdf_path(&dest);
    let book_selection = overwrite_book_selection(
        options,
        crate::native::books::BookSourceKind::Pdf,
        None,
        Some(&pdf_outline),
    )?;
    let (plan, request, replacing) =
        prepare_local_overwrite_with_book_selection(
            config,
            options,
            selection,
            OverwriteSourcePolicy::Clear,
            Some(book_selection),
            Some(&pdf_plan.title),
        )?;
    if options.dry_run {
        super::overwrite::local::print_dry_run(
            &plan,
            &plan.title,
            replacing,
            options.explicit_status.as_deref(),
            options.json,
            request.book_selection.as_ref(),
        );
        return Ok(());
    }
    let library_pdf = config.bob_dir.join(&plan.pdf_path);
    pdf_target_mod::refuse_marked_pdf(&dest, Some(&library_pdf))?;
    let title = pdf_plan.title.clone();
    let mut extras = Vec::new();
    if let Some(source_url) = &pdf_plan.source_url {
        extras.push(("source_url", MarkerValue::String(source_url.clone())));
    }
    if let Some(author) = &pdf_plan.author {
        extras.push(("author", MarkerValue::String(author.clone())));
    }
    if let Some(published) = &pdf_plan.published {
        extras.push(("published", MarkerValue::String(published.clone())));
    }
    let info = PdfInfo {
        title: Some(title.clone()),
        author: pdf_plan.author.clone(),
    };
    let stamped = stamp_overwrite_source(
        config, &plan, options, &dest, scratch, &title, extras, &info,
    )?;
    let audio = stage_overwrite_audio(
        options,
        &plan,
        &request,
        scratch,
        listen,
        &url.cleaned,
        &stamped,
        &title,
    )?;
    finish_local_overwrite(
        config,
        options,
        &plan,
        &request,
        stamped,
        audio,
        &title,
        replacing,
        scratch,
        &url.cleaned,
        None,
    )
}

fn create_arxiv_route(
    config: &Config,
    paper: super::arxiv::ArxivPaper,
    url: super::clip_url::WebUrl,
    scratch: &mut super::ScratchDir,
    options: &CreateOptions,
    recorded: &[sources_mod::RecordedSource],
    listen: Option<&super::listen::ListenCommand>,
) -> Result<()> {
    if let Some(selection) = options.overwrite().cloned() {
        return overwrite_arxiv(
            config, paper, url, scratch, options, listen, &selection,
        );
    }
    let clock = super::note::capture_clock();
    let captured = clock.stamp.clone();
    let (metadata, warning) = super::arxiv::fetch_metadata(
        &paper,
        scratch.path(),
        Some(&fetch_progress),
    );
    if let Some(warning) = warning {
        eprintln!("warning: {warning}");
    }
    let dest = scratch.path().join("arxiv.pdf");
    let pdf_url = paper.pdf_url();
    let fetch =
        super::fetch::fetch_url(&pdf_url, &dest, 300, Some(&fetch_progress))
            .map_err(|error| match error.hint() {
                Some(hint) => CommandError::new(format!(
                    "fetch arXiv PDF {pdf_url}: {}\nhint: {hint}",
                    error.message()
                )),
                None => CommandError::new(format!(
                    "fetch arXiv PDF {pdf_url}: {}",
                    error.message()
                )),
            })?;
    if !(200..300).contains(&fetch.status) {
        return Err(CommandError::new(format!(
            "server returned HTTP {} for {pdf_url}",
            fetch.status
        )));
    }
    if !target_mod::file_starts_with_pdf(&dest) {
        return Err(CommandError::new(format!(
            "server said PDF but sent something else: {pdf_url}"
        )));
    }
    let pdf_plan = pdf_target_mod::plan_arxiv(
        &paper,
        options.name.as_deref(),
        options.title.as_deref(),
        options.author.as_deref(),
        options.published.as_deref(),
        metadata.as_ref(),
        &dest,
        &clock.stamp,
        Some(&pdf_progress),
    )?;
    let ref_type =
        default_ref_type_for_kind("pdf", options.ref_type.as_deref())?;
    check_book_birth_ref_type(&ref_type, options)?;
    let key = paper.dedupe_key();
    let identity = DefaultTargetIdentity::Url {
        keys: vec![key.clone(), url.dedupe_key.clone()],
        recorded,
    };
    // A reread plans its allocated `<root>__vN` stem with no suffix
    // fallback; ordinary captures plan from the fetched slug.
    let target_plan = match options.reread() {
        Some(preflight) => super::recapture::plan_reread_target(
            config,
            &preflight.plan.stem,
            &ref_type,
            &identity,
        )?,
        None => plan_target_for(
            config,
            &pdf_plan.stem,
            &ref_type,
            options.output.as_ref(),
            options.force,
            true,
            &identity,
            &url.cleaned,
        )?,
    };
    let final_stem = target_plan.stem.clone();
    // Post-capture dedupe with the final target (stem known only now).
    // Also check the user's URL spelling key (same arXiv key).
    // With --listen a hit attaches instead of refusing. A reread
    // narrates its new reading instead, and re-resolves both keys
    // against the live index.
    if options.reread().is_none()
        && let Some(command) = listen
    {
        let hit = sources_mod::find_refusing_hit(
            recorded,
            &key,
            Some(&target_plan.target),
            options.force.is_some(),
        )
        .or_else(|| {
            sources_mod::find_refusing_hit(
                recorded,
                &url.dedupe_key,
                Some(&target_plan.target),
                options.force.is_some(),
            )
        });
        if let Some(hit) = hit {
            refuse_book_birth_for_attach(options)?;
            let hit =
                super::recapture::newest_reading_hit(config, recorded, &hit);
            let attach = attach_mod::attach_for_dedupe_hit(config, &hit)?;
            return attach_mod::run_attach(
                config,
                command,
                &attach,
                &format!(
                    "source: {} (arXiv {})",
                    paper.abs_url(),
                    paper.full_id()
                ),
                &url.cleaned,
                options.dry_run,
                options.keep_intake_reason.as_deref(),
                options.relate_to.as_ref(),
                scratch,
            );
        }
    }
    if options.reread().is_none() {
        check_dedupe_with_listen_hint(
            config,
            recorded,
            &key,
            Some(&target_plan.target),
            options.force.is_some(),
        )?;
        check_dedupe_with_listen_hint(
            config,
            recorded,
            &url.dedupe_key,
            Some(&target_plan.target),
            options.force.is_some(),
        )?;
    } else if let Some(preflight) = options.reread() {
        let fresh_recorded = sources_mod::collect_recorded_source_urls(config)
            .map_err(|error| CommandError::new(error.message.clone()))?;
        let rows = super::recapture::index_rows(config);
        let mut wanted = std::collections::BTreeSet::new();
        wanted.insert(key.clone());
        wanted.insert(url.dedupe_key.clone());
        let fresh = super::recapture::preflight_for_url(
            config,
            &rows,
            &fresh_recorded,
            &wanted,
            options.name.as_deref(),
            None,
            options.force,
            &url.cleaned,
        )?;
        if fresh.is_some_and(|next| next.plan.stem != target_plan.stem) {
            return Err(CommandError::new(format!(
                "reread {} is already filed; nothing written",
                target_plan.stem,
            )));
        }
        // A redirect that now claims another family refuses before
        // writing, even when the pre-fetch key still selects our family.
        super::recapture::refuse_redirected_reread(
            config,
            &key,
            &fetch.final_url,
            preflight,
        )?;
    }
    // A downloaded arXiv PDF that already carries a marker is already captured.
    {
        let library_hint: Option<&Path> = match &target_plan.workflow {
            TargetWorkflow::Intake {
                library_destination,
            } => Some(library_destination),
            _ => None,
        };
        pdf_target_mod::refuse_marked_pdf(&dest, library_hint)?;
    }
    let audio = plan_pdf_audio(config, &target_plan, options, None)?;
    // With --listen `{target}` is the cleaned URL (the listen renderer does
    // its own arXiv rewrite) and `{pdf}` is the fetched scratch copy.
    let (listen_flow, audio) = match listen {
        Some(command) => {
            let flow = super::listen::plan_listen_flow(
                &target_plan,
                scratch,
                &final_stem,
            )?;
            let display = listen_audio_plan(&flow);
            (Some((command, flow)), Some(display))
        }
        None => (None, audio),
    };
    let id = Some(final_stem.clone());
    let marker = pdf_target_mod::compose_pdf_marker(
        &options.status,
        &options.parent,
        &pdf_plan,
        id.as_deref(),
        options.producer.as_ref(),
    )?;
    let info = PdfInfo {
        title: Some(pdf_plan.title.clone()),
        author: pdf_plan.author.clone(),
    };
    let styler = Styler::detect();
    if options.dry_run {
        if !options.json
            && let Some((command, flow)) = &listen_flow
        {
            println!(
                "{}",
                super::listen::would_run_line(
                    command,
                    &super::listen::ListenValues {
                        target: url.cleaned.clone(),
                        pdf: dest.clone(),
                        audio: flow.scratch_audio.clone(),
                        title: pdf_plan.title.clone(),
                    },
                )
            );
        }
        let mut legacy = sources_mod::legacy_hits(recorded, &key);
        for hit in sources_mod::legacy_hits(recorded, &url.dedupe_key) {
            if !legacy.iter().any(|known| known.path == hit.path) {
                legacy.push(hit);
            }
        }
        print_pdf_dry_run(
            config,
            &styler,
            &paper.abs_url(),
            &format!("arXiv {}", paper.full_id()),
            &target_plan,
            &pdf_plan,
            id.as_deref(),
            &marker,
            audio.as_ref(),
            options,
            &legacy,
            Some(dest.as_path()),
            &ref_type,
        )?;
        return Ok(());
    }
    let installed = match &listen_flow {
        Some((command, flow)) => stamp_listen_and_install_pdf(
            scratch,
            &target_plan,
            command,
            flow,
            &url.cleaned,
            &dest,
            &pdf_plan.title,
            &url.cleaned,
            &dest,
            &marker,
            &info,
            options.force.is_some(),
        )?,
        None => {
            let (stamped, page_count) = pdf_target_mod::stamp_pdf_to_scratch(
                &dest, scratch, &marker, &info,
            )?;
            pdf_target_mod::install_stamped_pdf(
                &stamped,
                &target_plan.target,
                audio.as_ref(),
                page_count,
            )?
        }
    };
    let bytes = fs::metadata(&target_plan.target)
        .map(|m| m.len())
        .unwrap_or(0);
    println!(
        "{} created Highlights-ready PDF",
        styler.success_prefix(false)
    );
    println!("source: {} (arXiv {})", paper.abs_url(), paper.full_id());
    print_reread_or_renamed(&target_plan, options);
    println!("pdf: {}", target_plan.target.display());
    if let Some(audio) = &audio {
        println!("audio: {} (from {})", audio.dest.display(), audio.origin);
    } else {
        println!("audio: none");
    }
    println!("title: {}", pdf_plan.title);
    if let Some(author) = &pdf_plan.author {
        println!("author: {author}");
    }
    if let Some(published) = &pdf_plan.published {
        println!("published: {published}");
    }
    println!("captured: {captured}");
    println!("status: {}", options.status);
    println!("parent: {}", options.parent);
    println!("id: {final_stem}");
    println!(
        "pages: {installed} · size: {}",
        super::clip::format_bytes(bytes)
    );
    finish_create_intake(
        config,
        &target_plan,
        options.keep_intake_reason.as_deref(),
        None,
        options.book_birth.as_ref(),
        options.birth_minute,
        options.relate_to.as_ref(),
    )?;
    Ok(())
}

pub(super) fn plan_pdf_audio(
    config: &Config,
    target_plan: &TargetPlan,
    options: &CreateOptions,
    extra_beside: Option<&Path>,
) -> Result<Option<AudioCopyPlan>> {
    // With --listen the episode is narrated fresh; discovery is skipped
    // and the callers plan the `<target>.mp3` destination instead.
    if options.listen {
        return Ok(None);
    }
    if options.no_audio {
        if options.audio.is_some() {
            return Err(CommandError::new(
                "--no-audio cannot be used with --audio",
            ));
        }
        return Ok(None);
    }
    // On a reread or overwrite earlier audio is never inherited: skip
    // reused-companion discovery unless an explicit `--audio` path is given.
    if options.reread().is_some() || options.overwrite().is_some() {
        if let Some(explicit) = &options.audio {
            return companion_mod::plan_explicit_audio(
                config,
                target_plan,
                options.force.is_some(),
                explicit,
            );
        }
        return Ok(None);
    }
    if let Some(explicit) = &options.audio {
        return companion_mod::plan_explicit_audio(
            config,
            target_plan,
            options.force.is_some(),
            explicit,
        );
    }
    companion_mod::plan_reused_companion(target_plan, extra_beside)
}

pub(super) fn insert_producer_json(
    value: &mut serde_json::Value,
    producer: Option<&crate::native::agent_producer::AgentProducer>,
) {
    let Some(producer) = producer else {
        return;
    };
    value["agent"] = serde_json::Value::String(producer.name.clone());
    value["agent_url"] = match &producer.url {
        Some(url) => serde_json::Value::String(url.clone()),
        None => serde_json::Value::Null,
    };
}

/// What a dry run of a new reference says about its `-R`.
fn relate_to_preview<'a>(
    config: &Config,
    options: &'a CreateOptions,
    workflow: &TargetWorkflow,
    ref_type: &str,
) -> Option<Preview<'a>> {
    let births_project = ref_type == "books"
        && options.book_birth
            != Some(crate::native::books::BookBirthRequest::WholeBook);
    Preview::for_create(
        config,
        options.relate_to.as_ref(),
        workflow,
        options.keep_intake_reason.as_deref(),
        births_project,
    )
}

/// JSON dry-run for captures with a producer or `-R`, on routes whose
/// other `-d -j` output stays human.
pub(super) fn emit_attributed_json_dry_run(
    json: bool,
    producer: Option<&crate::native::agent_producer::AgentProducer>,
    relate_to: Option<&Preview<'_>>,
) -> bool {
    if !json || (producer.is_none() && relate_to.is_none()) {
        return false;
    }
    let mut value = serde_json::json!({
        "ok": true,
        "dry_run": true,
        "writes": "none",
    });
    insert_producer_json(&mut value, producer);
    super::relate_to::insert_json(&mut value, relate_to);
    println!(
        "{}",
        serde_json::to_string_pretty(&value)
            .unwrap_or_else(|_| { "{\"ok\":false}".to_string() })
    );
    true
}

/// Print JSON dry-run, replacing human output. Returns true when the
/// caller should skip the rest of the human dry-run (JSON already
/// includes `writes: none`). The birth preview rides additively beside
/// the existing `outline` object; non-book JSON is unchanged.
pub(super) fn emit_json_dry_run(
    options: &CreateOptions,
    relate_to: Option<&Preview<'_>>,
    outline: Option<&crate::native::books::BookOutline>,
    birth: Option<serde_json::Value>,
) -> bool {
    if !options.json {
        return false;
    }
    let mut value = serde_json::json!({
        "ok": true,
        "dry_run": true,
        "writes": "none",
    });
    insert_producer_json(&mut value, options.producer.as_ref());
    super::relate_to::insert_json(&mut value, relate_to);
    if let Some(outline) = outline {
        value["outline"] = crate::native::books::dry_run_outline_json(outline);
    }
    if let Some(birth) = birth {
        value["book_birth"] = birth;
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&value)
            .unwrap_or_else(|_| { "{\"ok\":false}".to_string() })
    );
    true
}

pub(super) fn print_human_chapter_outline(
    outline: Option<&crate::native::books::BookOutline>,
) {
    let Some(outline) = outline else {
        return;
    };
    crate::native::books::print_human_outline(outline);
    if !outline.confident {
        eprintln!("warning: no confident chapter source");
    }
}

/// Human dry-run section for the shared birth plan, printed immediately
/// before `writes: none`. Whole-book previews the classic shape instead
/// of a chapter project; the fail-open plan carries its recovery
/// warning on stderr.
pub(super) fn print_human_book_birth(
    preview: &super::book_birth::BookBirthPreview,
) {
    let Some(plan) = &preview.plan else {
        println!(
            "book birth: whole-book classic reading task (no book project)"
        );
        return;
    };
    let chapters = plan.chapters.len();
    println!(
        "book birth: {} ({} {})",
        plan.project_basename,
        chapters,
        if chapters == 1 { "chapter" } else { "chapters" }
    );
    println!("project: {}", plan.project_basename);
    print!("{}", plan.project_contents);
    if !plan.project_contents.ends_with('\n') {
        println!();
    }
    println!("ref parent: {}", plan.ref_parent_line);
    println!("ref embed: {}", plan.ref_embed_line);
    match &plan.ref_source_chapters {
        Some(pointer) => println!("source_chapters: {pointer}"),
        None => println!("source_chapters: none"),
    }
    println!("chapters:");
    print!("{}", plan.ref_chapters_region);
    if !plan.ref_chapters_region.ends_with('\n') {
        println!();
    }
    match &plan.parent_catalog {
        Some(stage) => println!(
            "parent catalog: {} (staged)",
            stage.host.to_string_lossy().replace('\\', "/")
        ),
        None => println!("parent catalog: unchanged"),
    }
    for warning in &plan.warnings {
        eprintln!("warning: {warning}");
    }
}

/// Additive JSON detail for a birth preview. Whole-book mode reports its
/// classic shape; the project mode reports the full write set.
pub(super) fn book_birth_json(
    preview: &super::book_birth::BookBirthPreview,
) -> serde_json::Value {
    match &preview.plan {
        None => serde_json::json!({"mode": "whole_book"}),
        Some(plan) => serde_json::json!({
            "mode": "project",
            "project": plan.project_basename,
            "project_contents": plan.project_contents,
            "chapters": plan.chapters.iter().map(|chapter| serde_json::json!({
                "block_id": chapter.block_id,
                "task": chapter.task_line,
                "depends_on": chapter.depends_on_line,
                "blocks": chapter.blocks_line,
            })).collect::<Vec<_>>(),
            "ref_parent": plan.ref_parent_line,
            "ref_embed": plan.ref_embed_line,
            "source_chapters": plan.ref_source_chapters,
            "chapters_region": plan.ref_chapters_region,
            "parent_catalog": plan.parent_catalog.as_ref().map(|stage| {
                stage.host.to_string_lossy().replace('\\', "/")
            }),
            "warnings": plan.warnings,
            "write_set": plan.write_set,
        }),
    }
}

/// Human birth preview for Markdown and vault-note dry runs. The heading
/// parser predicts the rendered outline without invoking pandoc.
fn print_book_birth_for_manuscript(
    config: &Config,
    options: &CreateOptions,
    ref_type: &str,
    stem: &str,
    workflow: &TargetWorkflow,
    source_markdown: Option<&str>,
) -> Result<()> {
    if ref_type != "books" || matches!(workflow, TargetWorkflow::External) {
        return Ok(());
    }
    let markdown_outline = source_markdown
        .map(crate::native::books::sources::markdown::from_markdown);
    let (kind, candidate) = match markdown_outline.as_ref() {
        Some(outline) => (
            crate::native::books::BookSourceKind::Markdown,
            Some(outline),
        ),
        None => (crate::native::books::BookSourceKind::Other, None),
    };
    let title_fallback = stem.replace(['_', '-'], " ");
    let title = options
        .title
        .as_deref()
        .filter(|title| !title.trim().is_empty())
        .unwrap_or(&title_fallback);
    let preview = super::book_birth::preview_book_birth_for_create(
        config,
        stem,
        title,
        options.book_birth.as_ref(),
        kind,
        None,
        candidate,
        &options.parent,
        &options.status,
        options.birth_minute,
    )?;
    print_human_book_birth(&preview);
    Ok(())
}

fn book_outline_for_pdf(
    options: &CreateOptions,
    pdf_path: Option<&Path>,
) -> Option<crate::native::books::BookOutline> {
    if options.ref_type.as_deref() != Some("books") {
        return None;
    }
    let candidate =
        crate::native::books::sources::pdf_toc::from_pdf_path(pdf_path?);
    match crate::native::books::select_source(
        &crate::native::books::BookBirthRequest::Automatic,
        crate::native::books::BookSourceKind::Pdf,
        None,
        Some(&candidate),
    )
    .ok()?
    {
        crate::native::books::BookBirthSelection::Outline(outline) => {
            Some(outline)
        }
        crate::native::books::BookBirthSelection::WholeBook
        | crate::native::books::BookBirthSelection::NoSource => None,
    }
}

fn print_pdf_dry_run(
    config: &Config,
    styler: &Styler,
    source_display: &str,
    source_kind: &str,
    target_plan: &TargetPlan,
    pdf_plan: &pdf_target_mod::PdfPlan,
    id: Option<&str>,
    marker: &str,
    audio: Option<&AudioCopyPlan>,
    options: &CreateOptions,
    legacy: &[sources_mod::RecordedSource],
    pdf_path: Option<&Path>,
    ref_type: &str,
) -> Result<()> {
    // A books dry run previews the shared full birth plan: the project,
    // chapter tasks and edges, reference embed/catalog/source pointer,
    // and parent catalog change. An external target never births, so it
    // keeps the legacy outline-only preview.
    let pdf_outline =
        pdf_path.map(crate::native::books::sources::pdf_toc::from_pdf_path);
    let birth = if ref_type == "books"
        && !matches!(target_plan.workflow, TargetWorkflow::External)
    {
        Some(super::book_birth::preview_book_birth_for_create(
            config,
            &target_plan.stem,
            &pdf_plan.title,
            options.book_birth.as_ref(),
            crate::native::books::BookSourceKind::Pdf,
            None,
            pdf_outline.as_ref(),
            &options.parent,
            &options.status,
            options.birth_minute,
        )?)
    } else {
        None
    };
    let outline = match &birth {
        Some(preview) => preview.selection.preview_outline().cloned(),
        None => book_outline_for_pdf(options, pdf_path),
    };
    let birth_json = birth.as_ref().map(book_birth_json);
    let relate_to =
        relate_to_preview(config, options, &target_plan.workflow, ref_type);
    if emit_json_dry_run(
        options,
        relate_to.as_ref(),
        outline.as_ref(),
        birth_json,
    ) {
        return Ok(());
    }
    let _ = config;
    println!(
        "{} would create Highlights-ready PDF",
        styler.success_prefix(true)
    );
    if source_kind.starts_with("arXiv") {
        println!("source: {source_display} ({source_kind})");
    } else if source_kind == "PDF" {
        println!("source: {source_display} (PDF)");
    } else {
        println!("source: {source_display}");
    }
    print_reread_or_renamed(target_plan, options);
    println!("pdf: {}", target_plan.target.display());
    if let Some(audio) = audio {
        println!("audio: {} (from {})", audio.dest.display(), audio.origin);
    } else {
        println!("audio: none");
    }
    println!("sidecar_guard: {}", target_plan.sidecar.display());
    match &target_plan.workflow {
        TargetWorkflow::Intake {
            library_destination,
        } => println!("library_destination: {}", library_destination.display()),
        _ => println!("library_destination: n/a (external target)"),
    }
    println!("title: {} ({})", pdf_plan.title, pdf_plan.title_source);
    if let Some(author) = &pdf_plan.author {
        println!(
            "author: {author} ({})",
            pdf_plan.author_source.unwrap_or("pdf info")
        );
    }
    if let Some(published) = &pdf_plan.published {
        println!(
            "published: {published} ({})",
            pdf_plan.published_source.unwrap_or("arxiv api")
        );
    }
    print_producer_lines(options.producer.as_ref());
    print_preview(relate_to.as_ref());
    if let Some(captured) = &pdf_plan.captured {
        println!("captured: {captured}");
    }
    for hit in legacy {
        println!(
            "legacy: {} (superseded by this capture)",
            hit.path.display()
        );
    }
    println!("status: {}", options.status);
    print_parent_line(options);
    if let Some(id) = id {
        println!("id: {id}");
    }
    println!("marker:");
    print!("{marker}");
    if !marker.ends_with('\n') {
        println!();
    }
    print_create_intake_preview(
        config,
        target_plan,
        options.keep_intake_reason.as_deref(),
    );
    match &birth {
        Some(preview) => print_human_book_birth(preview),
        None => print_human_chapter_outline(outline.as_ref()),
    }
    println!("writes: none");
    Ok(())
}

#[cfg(test)]
fn plan_create(
    config: &Config,
    source: &Path,
    options: &CreateOptions,
) -> Result<CreatePlan> {
    plan_markdown(config, source, options, &source.display().to_string())
}

fn plan_markdown(
    config: &Config,
    source: &Path,
    options: &CreateOptions,
    source_display: &str,
) -> Result<CreatePlan> {
    validate_markdown_path(source)?;
    let canonical = fs::canonicalize(source).map_err(|error| {
        CommandError::new(format!(
            "resolve Markdown file {}: {error}",
            source.display()
        ))
    })?;
    let markdown = fs::read_to_string(&canonical).map_err(|error| {
        CommandError::new(format!(
            "read Markdown file {} as UTF-8: {error}",
            canonical.display()
        ))
    })?;
    // Validate -i first so non-UTF8 stems report the marker-id error,
    // matching the legacy planner order.
    if options.include_id && options.name.is_none() {
        let validated = derive_marker_id(&canonical)?;
        let file_stem = canonical
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string();
        let stem = match &options.name {
            Some(name) => super::clip_url::validate_name(name)?,
            None => {
                if file_stem.is_empty() {
                    return Err(CommandError::new(format!(
                        "Markdown file has no file stem: {}",
                        canonical.display()
                    )));
                }
                file_stem.clone()
            }
        };
        let _ = (validated, stem);
    }
    // Stem: -N wins, else the file stem.
    let file_stem_os = canonical.file_stem().ok_or_else(|| {
        CommandError::new(format!(
            "Markdown file has no file stem: {}",
            canonical.display()
        ))
    })?;
    let file_stem = file_stem_os.to_str().unwrap_or_default().to_string();
    let stem = match &options.name {
        Some(name) => super::clip_url::validate_name(name)?,
        None => {
            if file_stem.is_empty() {
                // Non-UTF8 stems fail here only when -i did not already
                // fail above; report the marker-id error for consistency.
                if options.include_id {
                    derive_marker_id(&canonical)?;
                }
                return Err(CommandError::new(format!(
                    "Markdown file has no file stem: {}",
                    canonical.display()
                )));
            }
            file_stem.clone()
        }
    };
    // Title: -T wins, else frontmatter/H1/stem. The title is the local
    // identity, so it is computed before the default-target walk.
    let title = match &options.title {
        Some(override_title) if !override_title.is_empty() => {
            override_title.clone()
        }
        _ => extract_title(&markdown, &canonical)?,
    };
    let author = options.author.clone().filter(|value| !value.is_empty());
    let published = options.published.clone().filter(|value| !value.is_empty());
    let ref_type =
        default_ref_type_for_kind("markdown", options.ref_type.as_deref())?;
    check_book_birth_ref_type(&ref_type, options)?;
    let identity = DefaultTargetIdentity::Title(title.clone());
    // A reread plans its allocated `<root>__vN` stem with no suffix
    // fallback and always stamps `id` (the birth lineage keys on it);
    // `-o` on a captured reread was refused at preflight.
    let target_plan = match options.reread() {
        Some(preflight) => super::recapture::plan_reread_target(
            config,
            &preflight.plan.stem,
            &ref_type,
            &identity,
        )?,
        None => plan_target_for(
            config,
            &stem,
            &ref_type,
            options.output.as_ref(),
            options.force,
            options.include_id,
            &identity,
            source_display,
        )?,
    };
    // The marker id always follows the final output basename, including
    // an exact `--output` path. Rereads always stamp it.
    let id = if options.include_id || options.reread().is_some() {
        Some(target_plan.stem.clone())
    } else {
        None
    };
    // One clock read per capture: the marker stamp and the plan's
    // `captured` come from the same read.
    let clock = super::note::capture_clock();
    let marker = compose_markdown_marker(
        &options.status,
        &options.parent,
        &title,
        id.as_deref(),
        author.as_deref(),
        published.as_deref(),
        None,
        None,
        options.producer.as_ref(),
        Some(&clock.stamp),
        false,
        None,
    )?;

    let audio =
        plan_audio_copy(config, &canonical, &markdown, &target_plan, options)?;

    Ok(CreatePlan {
        source: canonical.display().to_string(),
        source_kind: "markdown",
        target: target_plan.target.clone(),
        sidecar: target_plan.sidecar.clone(),
        workflow: target_plan.workflow.clone(),
        stem: target_plan.stem.clone(),
        ref_type: ref_type.clone(),
        renamed_from: target_plan.renamed_from.clone(),
        replaces_queued: target_plan.replaces_queued,
        title,
        title_source: "markdown",
        author,
        published,
        summary: None,
        producer: options.producer.clone(),
        pdf_agent_credit: true,
        source_url: None,
        source_note: None,
        source_markdown: Some(markdown),
        captured: Some(clock.stamp),
        hidden_notes: None,
        id,
        marker,
        audio,
        page_count_hint: None,
    })
}

/// Compose the Markdown-route page-1 marker. `plan_markdown` previews it
/// with the capture stamp for dry runs; `create_markdown_route` recomposes
/// with `return_links: true` after a render whose report says links were
/// paired, reusing the plan's stamp so the two differ only by return links.
/// Vault-note `summary:` frontmatter that rides into the marker and the ref
/// note. Only a scalar string counts; other shapes are ignored.
fn vault_note_summary(
    snapshot: &note_snapshot::SnapshotPlan,
) -> Option<String> {
    if snapshot.note.kind == note_snapshot::NoteKind::Track {
        return snapshot
            .projection
            .view
            .masthead
            .dek
            .as_ref()
            .map(|inlines| {
                inlines
                    .iter()
                    .filter_map(|inline| match inline {
                        note_snapshot::Inline::Text(text) => {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect::<String>()
            })
            .filter(|summary| !summary.trim().is_empty());
    }
    snapshot
        .projection
        .parsed_source
        .frontmatter
        .as_ref()
        .and_then(|front| front.metadata.get("summary"))
        .and_then(|value| value.as_str())
        .filter(|summary| !summary.trim().is_empty())
        .map(str::to_string)
}

fn compose_markdown_marker(
    status: &str,
    parent: &str,
    title: &str,
    id: Option<&str>,
    author: Option<&str>,
    published: Option<&str>,
    summary: Option<&str>,
    source_note: Option<&str>,
    producer: Option<&crate::native::agent_producer::AgentProducer>,
    captured: Option<&str>,
    return_links: bool,
    hidden_notes: Option<usize>,
) -> Result<String> {
    let mut extras: Vec<(&str, MarkerValue)> = Vec::new();
    super::push_producer_extras(&mut extras, producer);
    if let Some(author) = author.filter(|value| !value.is_empty()) {
        extras.push(("author", MarkerValue::String(author.to_string())));
    }
    if let Some(published) = published.filter(|value| !value.is_empty()) {
        extras.push(("published", MarkerValue::String(published.to_string())));
    }
    if let Some(summary) = summary.filter(|value| !value.is_empty()) {
        extras.push(("summary", MarkerValue::String(summary.to_string())));
    }
    if let Some(source_note) = source_note.filter(|value| !value.is_empty()) {
        extras.push((
            FIELD_SOURCE_NOTE,
            MarkerValue::String(source_note.to_string()),
        ));
    }
    if let Some(captured) = captured.filter(|value| !value.is_empty()) {
        extras
            .push((FIELD_CAPTURED, MarkerValue::String(captured.to_string())));
    }
    if return_links {
        extras.push(("return_links", MarkerValue::Bool(true)));
    }
    if let Some(count) = hidden_notes {
        extras
            .push((FIELD_HIDDEN_NOTES, MarkerValue::Number(count.to_string())));
    }
    compose_marker(
        status,
        parent,
        title,
        id,
        &extras
            .iter()
            .map(|(key, value)| (*key, value.clone()))
            .collect::<Vec<_>>(),
    )
}

/// The marker to stamp after a Markdown render: the planned marker plus
/// `return_links: true` only when the filter report says the render actually
/// paired at least one link (`Missing` test-double renders, `Invalid`
/// reports, opt-outs, and link-free documents keep the planned marker).
/// The recompose reuses the plan's stamp, so planned and stamped markers
/// differ only by `return_links`.
fn stamp_marker_for_outcome(
    plan: &CreatePlan,
    options: &CreateOptions,
    outcome: &super::return_links::ReportOutcome,
) -> Result<String> {
    let paired = matches!(
        outcome,
        super::return_links::ReportOutcome::Report(report)
            if report.enabled && report.paired >= 1
    );
    if !paired {
        return Ok(plan.marker.clone());
    }
    compose_markdown_marker(
        &options.status,
        &options.parent,
        &plan.title,
        plan.id.as_deref(),
        plan.author.as_deref(),
        plan.published.as_deref(),
        plan.summary.as_deref(),
        plan.source_note.as_deref(),
        plan.producer.as_ref(),
        plan.captured.as_deref(),
        true,
        plan.hidden_notes,
    )
}

/// Marker extra for the edition total, only when hiding actually ran.
fn stamped_hidden_notes(
    snapshot: &note_snapshot::SnapshotPlan,
) -> Option<usize> {
    let album = snapshot.album.as_ref()?;
    (!album.show_hidden && album.hidden_notes > 0).then_some(album.hidden_notes)
}

fn derive_marker_id(source: &Path) -> Result<String> {
    let stem = source.file_stem().ok_or_else(|| {
        CommandError::new(format!(
            "Markdown source {} has no filename stem for marker id",
            source.display()
        ))
    })?;
    stem.to_str()
        .filter(|stem| !stem.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            CommandError::new(format!(
                "Markdown source {} filename stem is not a nonempty UTF-8 marker id",
                source.display()
            ))
        })
}

fn validate_markdown_path(source: &Path) -> Result<()> {
    if !source.is_file() {
        return Err(CommandError::new(format!(
            "Markdown input does not exist or is not a file: {}",
            source.display()
        )));
    }
    if !source
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
    {
        return Err(CommandError::new(format!(
            "Markdown input must have a .md extension: {}",
            source.display()
        )));
    }
    Ok(())
}

fn extract_title(markdown: &str, source: &Path) -> Result<String> {
    if let Some(title) = frontmatter_title(markdown)? {
        return Ok(title);
    }
    if let Some(title) = markdown.lines().find_map(|line| {
        let title = line.strip_prefix("# ")?.trim();
        (!title.is_empty()).then(|| title.to_string())
    }) {
        return Ok(title);
    }
    source
        .file_stem()
        .and_then(OsStr::to_str)
        .filter(|stem| !stem.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            CommandError::new(format!(
                "could not derive a title from {}",
                source.display()
            ))
        })
}

fn frontmatter_title(markdown: &str) -> Result<Option<String>> {
    let mut lines = markdown.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Ok(None);
    }

    let mut yaml = String::new();
    let mut closed = false;
    for line in lines {
        if matches!(line.trim(), "---" | "...") {
            closed = true;
            break;
        }
        yaml.push_str(line);
        yaml.push('\n');
    }
    if !closed {
        return Ok(None);
    }

    let value: serde_yaml::Value =
        serde_yaml::from_str(&yaml).map_err(|error| {
            CommandError::new(format!("parse Markdown frontmatter: {error}"))
        })?;
    let Some(title) = value
        .as_mapping()
        .and_then(|mapping| {
            mapping.get(serde_yaml::Value::String("title".into()))
        })
        .and_then(serde_yaml::Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
    else {
        return Ok(None);
    };
    Ok(Some(title.to_string()))
}

#[cfg(test)]
fn render_temp_path(target: &Path) -> Result<PathBuf> {
    let stem = target.file_stem().ok_or_else(|| {
        CommandError::new(format!(
            "target has no file stem: {}",
            target.display()
        ))
    })?;
    let mut name = OsString::from(".");
    name.push(stem);
    name.push(format!(".{}.render.pdf", std::process::id()));
    Ok(target.with_file_name(name))
}

fn play_uri(config: &Config, plan: &CreatePlan) -> Result<Option<String>> {
    let Some(audio_path) = bound_audio_path(plan) else {
        let has_listen_card = plan
            .source_markdown
            .as_deref()
            .map(|markdown| markdown.contains("class=\"listen\""))
            .unwrap_or_else(|| {
                fs::read_to_string(&plan.source)
                    .is_ok_and(|markdown| markdown.contains("class=\"listen\""))
            });
        if has_listen_card {
            eprintln!("warning: listen card has no bound companion audio");
        }
        return Ok(None);
    };

    let highlights = super::bob_config::load_highlights_config(
        &super::bob_config::config_path(),
    )
    .map_err(super::config_error)?;
    let template = super::note_snapshot::resolve_uri_template(
        bob_env::var_os(ENV_AUDIO_LINK_TEMPLATE).as_deref(),
        highlights.audio_link_template(),
        DEFAULT_AUDIO_LINK_TEMPLATE,
    );
    if template.is_empty() || matches!(plan.workflow, TargetWorkflow::External)
    {
        return Ok(None);
    }

    let vault = config
        .bob_dir
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| {
            CommandError::new(format!(
                "bob directory has no UTF-8 basename: {}",
                config.bob_dir.display()
            ))
        })?;
    let relative = audio_path.strip_prefix(&config.bob_dir).map_err(|_| {
        CommandError::new(format!(
            "audio library path {} is outside bob directory {}",
            audio_path.display(),
            config.bob_dir.display()
        ))
    })?;
    let path = relative.to_string_lossy().replace('\\', "/");
    Ok(Some(super::note_snapshot::render_uri_template(
        &template, vault, &path,
    )))
}

fn bound_audio_path(plan: &CreatePlan) -> Option<PathBuf> {
    let audio = plan.audio.as_ref()?;
    match &plan.workflow {
        TargetWorkflow::Intake { .. } => audio.library_dest.clone(),
        TargetWorkflow::Library => Some(audio.dest.clone()),
        TargetWorkflow::External => None,
    }
}

/// The Play-link URI for an in-place overwrite render: the same template
/// ordinary create uses, bound to the replacement companion when one is
/// staged, else the kept episode. Rendered Markdown and vault-note
/// snapshots use it so the replacement keeps the Play link ordinary
/// create would render.
fn overwrite_play_uri(
    config: &Config,
    plan: &OverwritePreflight,
    request: &OverwriteRequest,
) -> Result<Option<String>> {
    let relative = request
        .replacement_audio_path
        .as_deref()
        .or(plan.audio_path.as_deref());
    let Some(relative) = relative else {
        return Ok(None);
    };
    let highlights = super::bob_config::load_highlights_config(
        &super::bob_config::config_path(),
    )
    .map_err(super::config_error)?;
    let template = super::note_snapshot::resolve_uri_template(
        bob_env::var_os(ENV_AUDIO_LINK_TEMPLATE).as_deref(),
        highlights.audio_link_template(),
        DEFAULT_AUDIO_LINK_TEMPLATE,
    );
    if template.is_empty() {
        return Ok(None);
    }
    let vault = config
        .bob_dir
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| {
            CommandError::new(format!(
                "bob directory has no UTF-8 basename: {}",
                config.bob_dir.display()
            ))
        })?;
    Ok(Some(super::note_snapshot::render_uri_template(
        &template, vault, relative,
    )))
}

fn plan_audio_copy(
    config: &Config,
    source_md: &Path,
    markdown: &str,
    target_plan: &TargetPlan,
    options: &CreateOptions,
) -> Result<Option<AudioCopyPlan>> {
    // With --listen the episode is narrated fresh: discovery is
    // skipped and the listen card's Play URI targets `<stem>.mp3`.
    if options.listen {
        return Ok(None);
    }
    if options.no_audio {
        if options.audio.is_some() {
            return Err(CommandError::new(
                "--no-audio cannot be used with --audio",
            ));
        }
        return Ok(None);
    }
    // On a reread or overwrite earlier audio is never inherited: skip
    // Markdown auto-discovery unless an explicit `--audio` path is given.
    if options.reread().is_some() || options.overwrite().is_some() {
        if let Some(explicit) = &options.audio {
            return companion_mod::plan_explicit_audio(
                config,
                target_plan,
                options.force.is_some(),
                explicit,
            );
        }
        return Ok(None);
    }
    if let Some(explicit) = &options.audio {
        return companion_mod::plan_explicit_audio(
            config,
            target_plan,
            options.force.is_some(),
            explicit,
        );
    }
    let highlights = super::bob_config::load_highlights_config(
        &super::bob_config::config_path(),
    )
    .map_err(super::config_error)?;
    let library = super::audio::audio_library_root(highlights.audio_library());
    if let Some(episode_id) = super::audio::frontmatter_episode_id(markdown)? {
        if let Some(source) =
            super::audio::episode_audio_source(&library, &episode_id)
        {
            return companion_mod::plan_audio_copy_for_source(
                config,
                target_plan,
                options.force.is_some(),
                source,
                format!("episode {episode_id}"),
            );
        }
        eprintln!(
            "warning: highlights audio episode '{episode_id}' not found in library; trying narration script"
        );
    }
    if let Some(candidate) = super::audio::narration_script_candidate(source_md)
        && candidate.is_file()
    {
        let bytes = fs::read(&candidate).map_err(|error| {
            CommandError::new(format!(
                "read narration script {}: {error}",
                candidate.display()
            ))
        })?;
        let digest = hex::encode(sha2::Sha256::digest(bytes));
        if let Some(source) =
            super::audio::find_audio_by_script_hash(&library, &digest)
        {
            return companion_mod::plan_audio_copy_for_source(
                config,
                target_plan,
                options.force.is_some(),
                source,
                "narration sha256".to_string(),
            );
        }
    }
    companion_mod::plan_reused_companion(target_plan, Some(source_md))
}

/// Letter paper in PostScript points. Generic Markdown uses
/// `-V geometry:margin=0.85in` below; the budgeted diagram scale check uses
/// this text box (`612 - 2×0.85×72` by `792 - 2×0.85×72`) times
/// [`super::diagrams::FIT_HEIGHT_BUDGET`] for the height limit.
const LETTER_WIDTH_PT: f64 = 612.0;
const LETTER_HEIGHT_PT: f64 = 792.0;
const PT_PER_IN: f64 = 72.0;
const GENERIC_MARGIN_IN: f64 = 0.85;
pub(crate) const GENERIC_DIAGRAM_TEXT_WIDTH_PT: f64 =
    LETTER_WIDTH_PT - 2.0 * GENERIC_MARGIN_IN * PT_PER_IN;
pub(crate) const GENERIC_DIAGRAM_TEXT_HEIGHT_PT: f64 =
    LETTER_HEIGHT_PT - 2.0 * GENERIC_MARGIN_IN * PT_PER_IN;

/// Collect, resolve, and attach the local-link swap filter.
fn attach_local_links(
    pandoc: Option<&OsStr>,
    frozen_source: &Path,
    origin_source: &Path,
    markdown: &str,
    vault_root: &Path,
    scratch: &Path,
    filters: &mut RenderFilters,
    carry_store: Option<(&str, &str, &[u8])>,
) -> super::local_links::LocalLinksPass {
    let pass = super::local_links::prepare_with_carry(
        pandoc,
        frozen_source,
        origin_source,
        markdown,
        vault_root,
        scratch,
        carry_store,
        false,
    );
    filters.local_links = pass.filter.clone();
    pass
}

fn catalog_files(
    pass: &super::local_links::LocalLinksPass,
) -> Option<Vec<super::local_links::StoredFile>> {
    if pass.unrecorded {
        None
    } else {
        Some(pass.files.clone())
    }
}

/// Audio URIs render through the shared snapshot `obsidian://` helpers
/// (`note_snapshot::render_uri_template` in `play_uri` above), so both
/// routes encode vault and path components identically; only the template
/// source differs (audio keeps its env/config/default precedence,
/// snapshots use the default template).
#[cfg(test)]
fn render_temp_pdf(
    pandoc: &OsStr,
    plan: &CreatePlan,
    render_path: &Path,
    filters: &RenderFilters,
    audio_uri: Option<&str>,
) -> Result<RenderReports> {
    let vault = Path::new(&plan.source).parent();
    render_temp_pdf_from(
        pandoc,
        plan,
        render_path,
        filters,
        audio_uri,
        None,
        vault,
    )
}

fn render_temp_pdf_from(
    pandoc: &OsStr,
    plan: &CreatePlan,
    render_path: &Path,
    filters: &RenderFilters,
    audio_uri: Option<&str>,
    source_override: Option<&Path>,
    vault_root: Option<&Path>,
) -> Result<RenderReports> {
    let source_path = Path::new(&plan.source);
    let resource_path = source_path.parent().unwrap_or_else(|| Path::new("."));
    let filter_dir = filters.code_break.parent().ok_or_else(|| {
        CommandError::new("generic Markdown filter has no parent directory")
    })?;
    let (glyph_filter, glyph_table, fallback_font_dir) =
        prepare_generic_glyph_fallback(filter_dir)?;
    let mut cmd = Command::new(pandoc);
    cmd.arg(source_override.unwrap_or(source_path))
        .arg("-o")
        .arg(render_path)
        .arg("--standalone")
        .arg("-f")
        .arg(super::code_catalog::MARKDOWN_PANDOC_READER)
        .arg("--toc")
        .arg("--toc-depth=3")
        .arg("--number-sections")
        .arg("--pdf-engine=xelatex")
        .arg("--preserve-tabs")
        .arg(format!("--resource-path={}", resource_path.display()))
        .arg("--highlight-style=tango");
    cmd.arg("--lua-filter").arg(&filters.callouts);
    cmd.arg("--lua-filter").arg(&filters.table_layout);
    if let Some(local_links) = &filters.local_links {
        super::local_links::apply_swap_filter_args(
            &mut cmd,
            &local_links.filter,
            &local_links.results,
        );
    }
    cmd.arg("--lua-filter").arg(&filters.code_catalog);
    if let Some(diagrams) = &filters.diagrams {
        super::diagrams::apply_swap_filter_args(
            &mut cmd,
            &diagrams.filter,
            &diagrams.results,
        );
    }
    let mut header_includes = format!(
        "{PANDOC_HEADER_INCLUDES}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        super::return_links::HEADER_INCLUDES,
        super::diagrams::HEADER_INCLUDES,
        super::code_catalog::HEADER_INCLUDES,
        super::table_layout::HEADER_INCLUDES,
        super::callouts::HEADER_INCLUDES,
        super::code_blocks::HEADER_INCLUDES,
        generic_glyph_header(&fallback_font_dir),
    );
    if plan.pdf_agent_credit
        && let Some(agent_definitions) =
            super::agent_credit::definitions(plan.producer.as_ref())
    {
        header_includes.push('\n');
        header_includes.push_str(super::agent_credit::HEADER_INCLUDES);
        header_includes.push('\n');
        header_includes.push_str(&agent_definitions);
    }
    let output = cmd
        .arg("--lua-filter")
        .arg(&filters.image_guard)
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::image_guard::BASE_METADATA_KEY,
            resource_path.display()
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::image_guard::REPORT_METADATA_KEY,
            filters.image_guard_report.display()
        ))
        .arg("--lua-filter")
        .arg(&filters.code_break)
        .arg("--lua-filter")
        .arg(&filters.return_links)
        .arg("--lua-filter")
        .arg(&filters.code_catalog_report_filter)
        .arg("--lua-filter")
        .arg(&glyph_filter)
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
        .arg("geometry:margin=0.85in")
        .arg("-V")
        .arg("fontsize=10pt")
        .arg("-V")
        .arg("linestretch=1.08")
        .arg("-V")
        .arg("mainfont=DejaVu Serif")
        .arg("-V")
        .arg("sansfont=DejaVu Sans")
        .arg("-V")
        .arg("monofont=DejaVu Sans Mono")
        .arg("-V")
        .arg("mainfontoptions=Ligatures=NoCommon")
        .arg("-V")
        .arg("sansfontoptions=Ligatures=NoCommon")
        .arg("-V")
        .arg("monofontoptions=Ligatures=NoCommon")
        .arg("-V")
        .arg(format!("header-includes={header_includes}"))
        .arg("--metadata")
        .arg(format!("title={}", plan.title))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::return_links::REPORT_METADATA_KEY,
            filters.report.display()
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::code_catalog::REPORT_METADATA_KEY,
            filters.code_catalog_report.display()
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::table_layout::TABLES_DEFAULT_METADATA_KEY,
            filters.layout_default
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::table_layout::PROSE_WORDS_METADATA_KEY,
            filters.prose_words
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::table_layout::LINE_CHARS_METADATA_KEY,
            super::table_layout::MARKDOWN_LINE_CHARS
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::table_layout::REPORT_METADATA_KEY,
            filters.table_layout_report.display()
        ))
        .arg("--metadata")
        .arg(format!("bob-glyph-table={}", glyph_table.display()))
        .args(audio_uri.into_iter().flat_map(|uri| {
            ["--metadata".to_string(), format!("bob-listen-uri={uri}")]
        }))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| {
            CommandError::new(format!(
                "run pandoc command {}: {error}",
                Path::new(pandoc).display()
            ))
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = match (stderr.is_empty(), stdout.is_empty()) {
            (false, false) => format!("{stderr}\n{stdout}"),
            (false, true) => stderr,
            (true, false) => stdout,
            (true, true) => "pandoc produced no diagnostic output".to_string(),
        };
        let base = format!(
            "pandoc failed while rendering {} (exit {}):\n{}",
            plan.source,
            output
                .status
                .code()
                .map_or_else(|| "signal".to_string(), |code| code.to_string()),
            detail
        );
        if let Some(hint) = super::render_tex::render_failure_hint(&detail) {
            return Err(CommandError::new(format!("{base}\nhint: {hint}")));
        }
        return Err(CommandError::new(base));
    }

    // Post-render link gate: strip unopenable annotations before the
    // catalog maps pages, so copy equals click. Companion Play targets
    // are expected even though stamp copies the audio after the gate.
    let mut removed: Vec<super::link_gate::GateFinding> = Vec::new();
    if let Some(vault_root) = vault_root {
        let mut expected: Vec<PathBuf> = filters
            .local_links
            .as_ref()
            .map(|local_links| local_links.carry_rel_paths.clone())
            .unwrap_or_default();
        if let Some(rel) =
            audio_uri.and_then(super::link_gate::rel_path_from_open_uri)
        {
            expected.push(rel);
        }
        let ctx =
            super::link_gate::GateContext::for_render(vault_root, &expected);
        removed = super::link_gate::apply_gate(render_path, &ctx)
            .map_err(CommandError::new)?;
    }

    let mut code_catalog =
        super::code_catalog::build(&filters.code_catalog_report, render_path);
    if !removed.is_empty()
        && let super::code_catalog::CatalogOutcome::Catalog(mut catalog) =
            code_catalog
    {
        if let Some(links) = catalog.links.take() {
            catalog.links =
                Some(super::link_gate::filter_catalog(links, &removed));
        }
        code_catalog = super::code_catalog::CatalogOutcome::Catalog(catalog);
    }

    Ok(RenderReports {
        return_links: super::return_links::read_report(&filters.report),
        code_catalog,
        table_layout: super::table_layout::read_report(
            &filters.table_layout_report,
        ),
        image_guard: super::image_guard::read_report(
            &filters.image_guard_report,
        ),
    })
}

fn prepare_generic_glyph_fallback(
    scratch: &Path,
) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let glyph_filter = scratch.join("generic-emoji.lua");
    fs::write(&glyph_filter, include_str!("generic_emoji.lua")).map_err(
        |error| {
            CommandError::new(format!(
                "write generic glyph filter {}: {error}",
                glyph_filter.display()
            ))
        },
    )?;

    let font_dir = scratch.join("generic-fonts");
    note_snapshot::fonts::GlyphCoverage::write_fallback_font(&font_dir)
        .map_err(|error| {
            CommandError::new(format!(
                "write generic fallback font in {}: {error}",
                font_dir.display()
            ))
        })?;

    let glyph_table = scratch.join("generic-glyphs.lua");
    note_snapshot::fonts::GlyphCoverage::new()
        .and_then(|coverage| coverage.write_glyph_table(&glyph_table))
        .map_err(|error| {
            CommandError::new(format!(
                "write generic glyph table {}: {error}",
                glyph_table.display()
            ))
        })?;

    let glyph_filter = fs::canonicalize(&glyph_filter).map_err(|error| {
        CommandError::new(format!(
            "resolve generic glyph filter {}: {error}",
            glyph_filter.display()
        ))
    })?;
    let glyph_table = fs::canonicalize(&glyph_table).map_err(|error| {
        CommandError::new(format!(
            "resolve generic glyph table {}: {error}",
            glyph_table.display()
        ))
    })?;
    let font_dir = fs::canonicalize(&font_dir).map_err(|error| {
        CommandError::new(format!(
            "resolve generic fallback font directory {}: {error}",
            font_dir.display()
        ))
    })?;

    Ok((glyph_filter, glyph_table, font_dir))
}

fn generic_glyph_header(font_dir: &Path) -> String {
    let font_path = format!("{}/", font_dir.display());
    format!(
        r"\newfontfamily\BobFallbackFont{{NotoEmoji-Regular.ttf}}[Path={{{font_path}}},Ligatures=NoCommon,Scale=1.0]
\newcommand{{\BobFallbackBegin}}{{\bgroup\BobFallbackFont}}
\newcommand{{\BobFallbackEnd}}{{\egroup}}
\newcommand{{\BobMonoGlyphBegin}}{{\bgroup\ttfamily}}
\newcommand{{\BobMonoGlyphEnd}}{{\egroup}}
\newcommand{{\BobSansGlyphBegin}}{{\bgroup\sffamily}}
\newcommand{{\BobSansGlyphEnd}}{{\egroup}}
\newcommand{{\BobSerifGlyphBegin}}{{\bgroup\rmfamily}}
\newcommand{{\BobSerifGlyphEnd}}{{\egroup}}"
    )
}

/// The dry-run parent line: the resolved `parent    route  (kind · label
/// [· via alias])` line for an explicit `-P`, else today's `parent: …` line.
pub(super) fn print_parent_line(options: &CreateOptions) {
    let line = options
        .resolved_parent
        .as_ref()
        .map(|resolved| resolved.dry_run_line())
        .unwrap_or_else(|| format!("parent: {}", options.parent));
    if let Some(reason) = &options.parent_default_reason {
        println!("{line} · default: {reason}");
    } else {
        println!("{line}");
    }
}

fn print_plan(
    config: &Config,
    plan: &CreatePlan,
    options: &CreateOptions,
    relate_to: Option<&Preview<'_>>,
    styler: &Styler,
) -> Result<()> {
    println!(
        "{} would create Highlights-ready PDF",
        styler.success_prefix(true)
    );
    println!("source: {}", plan.source);
    print_reread_or_renamed(&plan.target_plan(), options);
    println!("pdf: {}", plan.target.display());
    if let Some(audio) = &plan.audio {
        println!("audio: {} (from {})", audio.dest.display(), audio.origin);
    } else {
        println!("audio: none");
    }
    println!("sidecar_guard: {}", plan.sidecar.display());
    if let TargetWorkflow::Intake {
        library_destination,
    } = &plan.workflow
    {
        println!("library_destination: {}", library_destination.display());
    }
    println!("title: {}", plan.title);
    if let Some(author) = &plan.author {
        println!("author: {author} (override)");
    }
    if let Some(published) = &plan.published {
        println!("published: {published} (override)");
    }
    print_producer_lines(options.producer.as_ref());
    print_preview(relate_to);
    if let Some(captured) = &plan.captured {
        println!("captured: {captured}");
    }
    println!("status: {}", options.status);
    print_parent_line(options);
    if let Some(id) = &plan.id {
        println!("id: {id}");
    }
    println!("marker:");
    print!("{}", plan.marker);
    print_create_intake_preview(
        config,
        &plan.target_plan(),
        options.keep_intake_reason.as_deref(),
    );
    print_book_birth_for_manuscript(
        config,
        options,
        &plan.ref_type,
        &plan.stem,
        &plan.workflow,
        plan.source_markdown.as_deref(),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::code_blocks::test_support::{
        assert_code_inside_text_area, bbox_words, BboxWord, TextArea,
    };
    use super::super::{
        parse_marker_with_normalization, stamp_and_install, MarkerValue,
        FIELD_HIDDEN_NOTES, FIELD_ID,
    };
    use super::*;

    struct TempDir {
        _dir: tempfile::TempDir,
        path: PathBuf,
    }

    impl TempDir {
        fn new(_name: &str) -> Self {
            let dir = tempfile::tempdir().expect("create temp directory");
            let path = dir.path().to_path_buf();
            Self { _dir: dir, path }
        }
    }

    fn options() -> CreateOptions {
        CreateOptions {
            audio: None,
            author: None,
            closed: false,
            dry_run: false,
            show_hidden: false,
            force: None,
            html: None,
            include_id: false,
            json: false,
            quiet: false,
            keep_intake_reason: None,
            listen: false,
            name: None,
            no_audio: false,
            output: None,
            plain: false,
            parent: "mac_inbox".to_string(),
            parent_default_reason: None,
            resolved_parent: None,
            published: None,
            sections: Vec::new(),
            ref_type: None,
            status: DEFAULT_STATUS.to_string(),
            title: None,
            explicit_status: None,
            capture: CaptureOutcome::Fresh,
            keep_intake: false,
            book_birth: None,
            birth_minute: None,
            producer: None,
            relate_to: None,
        }
    }

    fn config(root: &Path) -> Config {
        Config {
            bob_dir: root.to_path_buf(),
            lib_dir: root.join("lib"),
            ref_dir: root.join("ref"),
            xlib_dir: root.join("xlib"),
        }
    }

    fn write_ref(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create ref parent");
        }
        fs::write(path, body).expect("write ref note");
    }

    fn book_matches(argv: &[&str]) -> ArgMatches {
        command()
            .try_get_matches_from(argv)
            .expect("parse book flag argv")
    }

    #[test]
    fn book_birth_request_defaults_to_no_choice() {
        let matches = book_matches(&["create", "report.md"]);
        assert_eq!(parse_book_birth_request(&matches).expect("no flags"), None);
    }

    #[test]
    fn whole_book_flag_selects_whole_book_birth() {
        let matches = book_matches(&["create", "report.md", "-W"]);
        assert_eq!(
            parse_book_birth_request(&matches).expect("whole book"),
            Some(crate::native::books::BookBirthRequest::WholeBook)
        );
    }

    #[test]
    fn chapters_file_parses_authored_outline() {
        let temp = TempDir::new("book-birth-parse");
        let chapters = temp.path.join("chapters.txt");
        fs::write(&chapters, "Alpha\nBeta\n").expect("write chapters");
        let path = chapters.to_string_lossy().into_owned();
        let matches = book_matches(&["create", "report.md", "-c", &path]);
        match parse_book_birth_request(&matches).expect("authored") {
            Some(crate::native::books::BookBirthRequest::Authored(outline)) => {
                assert_eq!(outline.entries.len(), 2)
            }
            other => panic!("expected authored outline, got {other:?}"),
        }
    }

    #[test]
    fn chapters_missing_file_is_a_precise_error() {
        let matches =
            book_matches(&["create", "report.md", "-c", "missing.txt"]);
        let error =
            parse_book_birth_request(&matches).expect_err("missing file");
        assert!(
            error.message.contains("read --chapters missing.txt"),
            "{}",
            error.message
        );
    }

    #[test]
    fn section_selections_become_sorted_section_options() {
        let mut with_sections = options();
        with_sections.sections = vec![
            "Intro".to_string(),
            "Close".to_string(),
            "Intro".to_string(),
        ];
        assert_eq!(
            source_note_options(&with_sections),
            Some(vec![
                "section:Close".to_string(),
                "section:Intro".to_string()
            ])
        );
        let mut combined = options();
        combined.closed = true;
        combined.sections = vec!["Intro".to_string(), "Close".to_string()];
        assert_eq!(
            source_note_options(&combined),
            Some(vec![
                "closed".to_string(),
                "section:Close".to_string(),
                "section:Intro".to_string()
            ])
        );
        assert_eq!(source_note_options(&options()), None);
    }

    #[test]
    fn chapters_malformed_file_keeps_parser_line_number() {
        let temp = TempDir::new("book-birth-malformed");
        let chapters = temp.path.join("chapters.txt");
        fs::write(&chapters, "Alpha\nBad chapter | unknown\n")
            .expect("write chapters");
        let path = chapters.to_string_lossy().into_owned();
        let matches = book_matches(&["create", "report.md", "-c", &path]);
        let error =
            parse_book_birth_request(&matches).expect_err("malformed file");
        assert!(error.message.contains("line 2"), "{}", error.message);
    }

    #[test]
    fn conflicting_book_flags_refuse_at_parse() {
        command()
            .try_get_matches_from([
                "create",
                "report.md",
                "-c",
                "chapters.txt",
                "-W",
            ])
            .expect_err("conflicting flags must fail");
    }

    #[test]
    fn book_flags_require_a_books_ref_type() {
        let mut owned = options();
        owned.book_birth =
            Some(crate::native::books::BookBirthRequest::WholeBook);
        check_book_birth_ref_type("books", &owned).expect("books carry");
        let error = check_book_birth_ref_type("papers", &owned)
            .expect_err("non-books refuse");
        assert!(
            error.message.contains("need a books reference"),
            "{}",
            error.message
        );
        let plain = options();
        check_book_birth_ref_type("papers", &plain)
            .expect("no flags always pass");
    }

    #[test]
    fn unsupported_routes_refuse_book_flags() {
        let mut owned = options();
        owned.book_birth =
            Some(crate::native::books::BookBirthRequest::WholeBook);
        for route in ["article", "podcast", "video", "collection", "meeting"] {
            let error = refuse_unsupported_book_birth(route, &owned)
                .expect_err("unsupported route refuses");
            assert!(
                error.message.contains("do not apply"),
                "{route}: {}",
                error.message
            );
        }
        refuse_unsupported_book_birth("article", &options())
            .expect("no flags always pass");
        let error = refuse_book_birth_for_attach(&owned)
            .expect_err("listen attach refuses");
        assert!(
            error.message.contains("already-captured"),
            "{}",
            error.message
        );
    }

    #[test]
    fn overwrite_request_carries_the_typed_book_choice() {
        let mut owned = options();
        owned.book_birth =
            Some(crate::native::books::BookBirthRequest::WholeBook);
        let request = overwrite_request(&owned, None);
        assert_eq!(request.book_birth, owned.book_birth);
        let plain = overwrite_request(&options(), None);
        assert_eq!(plain.book_birth, None);
    }

    #[test]
    fn earlier_snapshots_sort_newest_first_and_hint_unread_ready() {
        let temp = TempDir::new("earlier-snapshots");
        let refs = temp.path.join("ref");
        write_ref(
            &refs.join("notes/harbor_cranes_261016.md"),
            "---\nsource_note: \"[[Harbor]]\"\nstatus: ready\ncreated: 2026-10-16T12:00:00-0400\n---\n",
        );
        write_ref(
            &refs.join("notes/harbor_cranes_261010.md"),
            "---\nsource_note: \"[[Harbor]]\"\nstatus: ready\ncreated: 2026-10-10T09:00:00-0400\n---\n",
        );
        write_ref(
            &refs.join("notes/harbor_cranes_260930.md"),
            "---\nsource_note: \"[[Harbor]]\"\nstatus: read\nhighlights_count: 7\ncreated: 2026-09-30T08:00:00-0400\n---\n",
        );
        write_ref(
            &refs.join("notes/harbor_cranes_260901.md"),
            "---\nsource_note: \"[[Harbor]]\"\nstatus: abandoned\ncreated: 2026-09-01T08:00:00-0400\n---\n",
        );
        write_ref(
            &refs.join("notes/harbor_cranes_legacy.md"),
            "---\nsource_note: \"[[Harbor]]\"\nlegacy_status: ready\ncreated: 2026-08-01T08:00:00-0400\n---\n",
        );
        write_ref(
            &refs.join("notes/other_note.md"),
            "---\nsource_note: \"[[Elsewhere]]\"\nstatus: ready\ncreated: 2026-10-20T08:00:00-0400\n---\n",
        );

        let earlier =
            collect_earlier_snapshots(&refs, "Harbor", "harbor_cranes_261016");
        let listings: Vec<String> =
            earlier.iter().map(EarlierSnapshot::listing).collect();
        assert_eq!(
            listings,
            [
                "harbor_cranes_261010 (ready, 0 highlights)",
                "harbor_cranes_260930 (read, 7 highlights)",
                "harbor_cranes_260901 (abandoned, 0 highlights)",
                "harbor_cranes_legacy (ready, 0 highlights)",
            ]
        );
        let hints: Vec<String> = earlier
            .iter()
            .filter(|item| item.is_unread_ready())
            .map(EarlierSnapshot::hint_line)
            .collect();
        assert_eq!(
            hints,
            [
                "hint: earlier snapshot harbor_cranes_261010 is still unread (0 highlights)",
                "hint: earlier snapshot harbor_cranes_legacy is still unread (0 highlights)",
            ]
        );
    }

    #[test]
    fn title_prefers_frontmatter_then_h1_then_stem() {
        let source = Path::new("/tmp/fallback-title.md");
        assert_eq!(
            extract_title("---\ntitle: Frontmatter Title\n---\n# H1\n", source)
                .expect("frontmatter title"),
            "Frontmatter Title"
        );
        assert_eq!(
            extract_title("## Intro\n# H1 Title\n", source).expect("h1 title"),
            "H1 Title"
        );
        assert_eq!(
            extract_title("No title here.\n", source).expect("stem title"),
            "fallback-title"
        );
    }

    #[test]
    fn plan_embeds_exact_output_stem_id_when_opted_in() {
        let temp = TempDir::new("include-id");
        let source = temp
            .path
            .join("202608/xprompt_role_binding/xprompt_role_binding.md");
        fs::create_dir_all(source.parent().expect("source parent"))
            .expect("create source parent");
        fs::write(&source, "# Xprompt Role Binding\n").expect("write source");
        let mut options = options();
        options.include_id = true;
        options.output = Some(temp.path.join("custom-export.pdf"));

        let plan =
            plan_create(&config(&temp.path), &source, &options).expect("plan");

        assert_eq!(plan.target, temp.path.join("custom-export.pdf"));
        assert_eq!(plan.id.as_deref(), Some("custom-export"));
        let marker =
            parse_marker_with_normalization(&plan.marker).expect("marker");
        assert_eq!(
            marker.projection.get(FIELD_ID),
            Some(&MarkerValue::String("custom-export".to_string()))
        );
    }

    #[test]
    fn markdown_marker_gains_return_links_only_after_paired_render() {
        let temp = TempDir::new("stamp-marker-outcome");
        let source = temp.path.join("report.md");
        fs::write(&source, "# Report\n").expect("write source");
        let plan = plan_create(&config(&temp.path), &source, &options())
            .expect("plan");
        assert!(
            !plan.marker.contains("return_links"),
            "dry-run preview must not carry the key: {}",
            plan.marker
        );

        fn outcome(
            enabled: bool,
            paired: u32,
        ) -> super::super::return_links::ReportOutcome {
            super::super::return_links::ReportOutcome::Report(
                super::super::return_links::Report {
                    version: 1,
                    enabled,
                    prefix: "bob:ret:".to_string(),
                    paired,
                    targets: 1,
                    untagged: 0,
                    github: 0,
                    dead: Vec::new(),
                    duplicates: Vec::new(),
                },
            )
        }

        let stamped =
            stamp_marker_for_outcome(&plan, &options(), &outcome(true, 2))
                .expect("stamp marker");
        assert!(stamped.contains("- return_links: true\n"), "{stamped}");
        let parsed = parse_marker_with_normalization(&stamped).expect("marker");
        assert_eq!(
            parsed.projection.get("return_links"),
            Some(&MarkerValue::Bool(true))
        );

        for unchanged in [
            super::super::return_links::ReportOutcome::Missing,
            super::super::return_links::ReportOutcome::Invalid(
                "bad".to_string(),
            ),
            outcome(false, 3),
            outcome(true, 0),
        ] {
            assert_eq!(
                stamp_marker_for_outcome(&plan, &options(), &unchanged)
                    .expect("stamp marker"),
                plan.marker,
                "{unchanged:?} must keep the planned marker"
            );
        }
    }

    #[test]
    fn markdown_marker_carries_summary_in_extra_order() {
        let marker = compose_markdown_marker(
            "ready",
            "sase",
            "Report",
            Some("report"),
            Some("Jane Doe"),
            Some("2026-01-02"),
            Some("A useful dek."),
            None,
            None,
            Some("2026-10-16T12:00-0400"),
            false,
            None,
        )
        .expect("compose marker");
        let published_pos = marker
            .find("- published: 2026-01-02")
            .expect("published line");
        let summary_pos = marker
            .find("- summary: A useful dek.")
            .expect("summary line");
        let captured_pos = marker
            .find("- captured: 2026-10-16T12:00-0400")
            .expect("captured line");
        assert!(
            published_pos < summary_pos && summary_pos < captured_pos,
            "summary rides between published and captured per MARKER_EXTRA_ORDER: {marker}"
        );
        let parsed =
            parse_marker_with_normalization(&marker).expect("parse marker");
        assert_eq!(
            parsed.projection.get("summary"),
            Some(&MarkerValue::String("A useful dek.".to_string()))
        );
    }

    #[test]
    fn missing_album_destinations_reports_absent_ids() {
        use std::collections::BTreeMap;
        let expected = vec![
            "rec-a".to_string(),
            "rec-b".to_string(),
            "rec-c".to_string(),
        ];
        let mut dests = BTreeMap::new();
        dests.insert("rec-a".to_string(), 1);
        dests.insert("rec-c".to_string(), 3);
        assert_eq!(
            missing_album_destinations(&expected, &dests),
            vec!["rec-b".to_string()]
        );
        assert!(missing_album_destinations(&expected, &{
            let mut all = BTreeMap::new();
            for id in &expected {
                all.insert(id.clone(), 1);
            }
            all
        })
        .is_empty());
    }

    #[test]
    fn album_coverage_check_refuses_pdf_missing_destination() {
        use lopdf::dictionary;
        let temp = TempDir::new("album-coverage-missing");
        let pdf = temp.path.join("empty.pdf");
        let mut document = lopdf::Document::with_version("1.7");
        let pages_id = document.new_object_id();
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => Vec::<lopdf::Object>::new(),
            "Count" => 0,
        };
        document
            .objects
            .insert(pages_id, lopdf::Object::Dictionary(pages));
        let catalog_id = document.new_object_id();
        let catalog = dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        };
        document
            .objects
            .insert(catalog_id, lopdf::Object::Dictionary(catalog));
        document.trailer.set("Root", catalog_id);
        document.save(&pdf).expect("save empty pdf");
        let expected = vec!["rec-alpha".to_string(), "rec-beta".to_string()];
        let error = check_album_destinations(&expected, &pdf)
            .expect_err("coverage must refuse a PDF without destinations");
        assert!(
            error.message.contains("album edition lost 2 records")
                && error.message.contains("rec-alpha"),
            "unexpected coverage error: {}",
            error.message
        );
    }

    #[test]
    fn markdown_marker_carries_minute_captured_in_extra_order() {
        let marker = compose_markdown_marker(
            "ready",
            "sase",
            "Report",
            Some("report"),
            Some("Jane Doe"),
            Some("2026-01-02"),
            None,
            None,
            None,
            Some("2026-10-16T12:00-0400"),
            false,
            None,
        )
        .expect("compose marker");
        let captured_pos = marker
            .find("- captured: 2026-10-16T12:00-0400")
            .expect("captured line");
        let published_pos = marker
            .find("- published: 2026-01-02")
            .expect("published line");
        assert!(
            published_pos < captured_pos,
            "captured follows published per MARKER_EXTRA_ORDER: {marker}"
        );
        if marker.contains("return_links") {
            let links_pos =
                marker.find("return_links").expect("return links position");
            assert!(
                captured_pos < links_pos,
                "captured precedes return_links: {marker}"
            );
        }
        let parsed =
            parse_marker_with_normalization(&marker).expect("parse marker");
        assert_eq!(
            parsed.projection.get("captured"),
            Some(&MarkerValue::String("2026-10-16T12:00-0400".to_string()))
        );
    }

    #[test]
    fn markdown_marker_carries_hidden_notes_after_return_links() {
        let marker = compose_markdown_marker(
            "ready",
            "sase",
            "Report",
            Some("report"),
            None,
            None,
            None,
            Some("eat"),
            None,
            Some("2026-10-16T12:00-0400"),
            true,
            Some(2),
        )
        .expect("compose marker");
        let links_pos = marker
            .find("- return_links: true")
            .expect("return_links line");
        let hidden_pos =
            marker.find("- hidden_notes: 2").expect("hidden_notes line");
        assert!(
            links_pos < hidden_pos,
            "hidden_notes follows return_links per MARKER_EXTRA_ORDER: {marker}"
        );
        let parsed =
            parse_marker_with_normalization(&marker).expect("parse marker");
        assert_eq!(
            parsed.projection.get(FIELD_HIDDEN_NOTES),
            Some(&MarkerValue::Number("2".to_string()))
        );
        let omitted = compose_markdown_marker(
            "ready",
            "sase",
            "Report",
            Some("report"),
            None,
            None,
            None,
            Some("eat"),
            None,
            Some("2026-10-16T12:00-0400"),
            false,
            None,
        )
        .expect("compose marker without hidden notes");
        assert!(
            !omitted.contains("hidden_notes"),
            "zero or unhidden editions omit the extra: {omitted}"
        );
    }

    #[test]
    fn stamp_marker_for_outcome_keeps_hidden_notes() {
        let temp = TempDir::new("stamp-marker-keeps-hidden-notes");
        let source = temp.path.join("report.md");
        fs::write(&source, "# Report\n").expect("write source");
        let mut plan = plan_create(&config(&temp.path), &source, &options())
            .expect("plan");
        plan.hidden_notes = Some(3);
        plan.marker = compose_markdown_marker(
            "ready",
            "mac_inbox",
            &plan.title,
            plan.id.as_deref(),
            None,
            None,
            None,
            None,
            None,
            plan.captured.as_deref(),
            false,
            Some(3),
        )
        .expect("planned marker");
        assert!(
            plan.marker.contains("- hidden_notes: 3\n"),
            "planned marker carries hidden_notes: {}",
            plan.marker
        );
        let outcome = super::super::return_links::ReportOutcome::Report(
            super::super::return_links::Report {
                version: 1,
                enabled: true,
                prefix: "bob:ret:".to_string(),
                paired: 2,
                targets: 1,
                untagged: 0,
                github: 0,
                dead: Vec::new(),
                duplicates: Vec::new(),
            },
        );
        let stamped = stamp_marker_for_outcome(&plan, &options(), &outcome)
            .expect("stamp marker");
        assert!(
            stamped.contains("- hidden_notes: 3\n"),
            "recompose keeps hidden_notes: {stamped}"
        );
        assert!(stamped.contains("- return_links: true\n"), "{stamped}");
        let links_pos = stamped.find("return_links").expect("return_links");
        let hidden_pos = stamped.find("hidden_notes").expect("hidden_notes");
        assert!(
            links_pos < hidden_pos,
            "hidden_notes still follows return_links: {stamped}"
        );
    }

    #[test]
    fn markdown_recompose_keeps_the_plan_stamp() {
        let temp = TempDir::new("stamp-marker-keeps-captured");
        let source = temp.path.join("report.md");
        fs::write(&source, "# Report\n").expect("write source");
        let plan = plan_create(&config(&temp.path), &source, &options())
            .expect("plan");
        let planned_captured = plan.captured.clone().expect("plan captured");
        assert!(
            plan.marker
                .contains(&format!("- captured: {planned_captured}")),
            "planned marker carries the plan stamp: {}",
            plan.marker
        );
        let outcome = super::super::return_links::ReportOutcome::Report(
            super::super::return_links::Report {
                version: 1,
                enabled: true,
                prefix: "bob:ret:".to_string(),
                paired: 2,
                targets: 1,
                untagged: 0,
                github: 0,
                dead: Vec::new(),
                duplicates: Vec::new(),
            },
        );
        let stamped = stamp_marker_for_outcome(&plan, &options(), &outcome)
            .expect("stamp marker");
        assert!(
            stamped.contains(&format!("- captured: {planned_captured}")),
            "recompose reuses the plan stamp: {stamped}"
        );
        assert!(stamped.contains("- return_links: true\n"), "{stamped}");
        let planned_without_links = plan
            .marker
            .replace(&format!("- captured: {planned_captured}\n"), "");
        let stamped_without_links = stamped
            .replace(&format!("- captured: {planned_captured}\n"), "")
            .replace("- return_links: true\n", "");
        assert_eq!(
            stamped_without_links, planned_without_links,
            "planned and stamped markers differ only by return_links"
        );
    }

    #[test]
    fn pdf_marker_carries_minute_captured_in_extra_order() {
        let pdf_plan = super::super::pdf_target::PdfPlan {
            stem: "report".to_string(),
            title: "Report".to_string(),
            author: Some("Jane Doe".to_string()),
            published: Some("2026-01-02".to_string()),
            source_url: Some("https://example.com/paper.pdf".to_string()),
            captured: Some("2026-10-16T12:00-0400".to_string()),
            title_source: "pdf info",
            author_source: Some("pdf info"),
            published_source: None,
        };
        let marker = super::super::pdf_target::compose_pdf_marker(
            "ready",
            "sase",
            &pdf_plan,
            Some("report"),
            None,
        )
        .expect("compose pdf marker");
        let captured_pos = marker
            .find("- captured: 2026-10-16T12:00-0400")
            .expect("captured line");
        let published_pos = marker
            .find("- published: 2026-01-02")
            .expect("published line");
        assert!(
            published_pos < captured_pos,
            "captured follows published per MARKER_EXTRA_ORDER: {marker}"
        );
    }

    #[test]
    fn code_break_filter_splits_long_inline_code_paths() {
        let Some(pandoc) = pandoc_command() else {
            eprintln!("skipping code break filter test: pandoc is required");
            return;
        };
        let temp = TempDir::new("code-break");
        let filter = temp.path.join("code-break.lua");
        fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
        let source = temp.path.join("report.md");
        fs::write(&source, "Path `src/sase/ace/tui.py` and `bead`.\n")
            .expect("write source");

        let output = Command::new(&pandoc)
            .arg(&source)
            .arg("--to=latex")
            .arg("--lua-filter")
            .arg(&filter)
            .output()
            .expect("run pandoc");
        assert!(output.status.success(), "{output:?}");
        let latex = String::from_utf8_lossy(&output.stdout);

        assert!(
            latex.contains(r"\texttt{src/}\allowbreak{}"),
            "long inline code must gain break points: {latex}"
        );
        assert!(
            latex.contains(r"\texttt{bead}"),
            "code without separators must stay a single span: {latex}"
        );
    }

    #[test]
    fn code_break_filter_labels_only_unlabelled_code_blocks() {
        let Some(pandoc) = pandoc_command() else {
            eprintln!("skipping code label filter test: pandoc is required");
            return;
        };
        let temp = TempDir::new("code-label");
        let filter = temp.path.join("code-break.lua");
        fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
        // Echo the classes every block reaches the writer with.
        let probe = temp.path.join("probe.lua");
        fs::write(
            &probe,
            "function CodeBlock(cb)\n  return pandoc.RawBlock(FORMAT, cb.text .. '=[' .. table.concat(cb.classes, ' ') .. ']' .. cb.identifier)\nend\n",
        )
        .expect("write probe");
        let source = temp.path.join("report.md");
        fs::write(
            &source,
            "```\nfence\n```\n\n    indented\n\n``` {#named}\nidonly\n```\n\n```rust\nlabelled\n```\n\n``` {.mystery .numberLines}\nunknown\n```\n\n> ```\n> quoted\n> ```\n",
        )
        .expect("write source");
        let classes_for = |format: &str| {
            let output = Command::new(&pandoc)
                .arg(&source)
                .arg("--to")
                .arg(format)
                .arg("--lua-filter")
                .arg(&filter)
                .arg("--lua-filter")
                .arg(&probe)
                .output()
                .expect("run pandoc");
            assert!(output.status.success(), "{output:?}");
            String::from_utf8_lossy(&output.stdout).into_owned()
        };

        let latex = classes_for("latex");
        for expected in [
            "fence=[text]",
            "indented=[text]",
            "idonly=[text]named",
            "labelled=[rust]",
            "unknown=[mystery numberLines]",
            "quoted=[text]",
        ] {
            assert!(latex.contains(expected), "{expected}: {latex}");
        }
        // The attach path reads the same filter's non-LaTeX output, where an
        // unlabelled block must stay unlabelled.
        let html = classes_for("html");
        for expected in ["fence=[]", "idonly=[]named", "labelled=[rust]"] {
            assert!(html.contains(expected), "{expected}: {html}");
        }
    }

    fn section_latex(source_text: &str, numbered: bool, toc: bool) -> String {
        let pandoc = pandoc_command().unwrap_or_else(|| {
            panic!("skipping section numbering test: pandoc is required")
        });
        let id = std::sync::atomic::AtomicU64::fetch_add(
            {
                static COUNTER: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(0);
                &COUNTER
            },
            1,
            std::sync::atomic::Ordering::Relaxed,
        );
        let temp = TempDir::new(&format!("section-numbering-{id}"));
        let filter = temp.path.join("filter.lua");
        fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
        let source = temp.path.join("report.md");
        fs::write(&source, source_text).expect("write source");
        let mut cmd = Command::new(&pandoc);
        cmd.arg(&source).arg("--to=latex");
        if numbered {
            cmd.arg("--number-sections");
        }
        if toc {
            cmd.arg("-s").arg("--toc");
        }
        cmd.arg("--lua-filter").arg(&filter);
        let output = cmd.output().expect("run pandoc");
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    const LONE_H1_SOURCE: &str = "# Report\n\n## Setup\n\n### Details\n\n## Results\n\n```\n# not a heading\n```\n";

    #[test]
    fn section_numbering_lone_atx_h1_moves_sections_up() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex(LONE_H1_SOURCE, true, false);
        assert!(latex.contains(r"\section*{Report}"), "{latex}");
        assert!(latex.contains(r"\label{report}"), "{latex}");
        assert!(
            !latex.contains(r"\addcontentsline{toc}{section}{Report}"),
            "lone H1 stays out of Contents: {latex}"
        );
        assert!(latex.contains(r"\section{Setup}"), "{latex}");
        assert!(latex.contains(r"\subsection{Details}"), "{latex}");
        assert!(latex.contains(r"\section{Results}"), "{latex}");
        assert!(!latex.contains(r"\subsection{Setup}"), "{latex}");
    }

    #[test]
    fn section_numbering_lone_setext_h1_moves_sections_up() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex("Report\n======\n\n## Setup\n", true, false);
        assert!(latex.contains(r"\section*{Report}"), "{latex}");
        assert!(latex.contains(r"\section{Setup}"), "{latex}");
        assert!(!latex.contains(r"\subsection{Setup}"), "{latex}");
    }

    #[test]
    fn section_numbering_lone_h1_with_only_h3_children() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex(
            "# Report\n\n### Deep one\n\n### Deep two\n",
            true,
            false,
        );
        assert!(latex.contains(r"\section*{Report}"), "{latex}");
        assert!(latex.contains(r"\section{Deep one}"), "{latex}");
        assert!(latex.contains(r"\section{Deep two}"), "{latex}");
    }

    #[test]
    fn section_numbering_without_h1_numbers_from_shallowest() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex("## Setup\n\n### Details\n", true, false);
        assert!(latex.contains(r"\section{Setup}"), "{latex}");
        assert!(latex.contains(r"\subsection{Details}"), "{latex}");
    }

    #[test]
    fn section_numbering_two_h1s_keeps_levels() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex("# One\n\n## Child\n\n# Two\n", true, false);
        assert!(latex.contains(r"\section{One}"), "{latex}");
        assert!(latex.contains(r"\subsection{Child}"), "{latex}");
        assert!(latex.contains(r"\section{Two}"), "{latex}");
        assert!(!latex.contains(r"\section*{"), "{latex}");
    }

    #[test]
    fn section_numbering_gate_off_keeps_levels() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex(LONE_H1_SOURCE, false, false);
        assert!(latex.contains(r"\section{Report}"), "{latex}");
        assert!(latex.contains(r"\subsection{Setup}"), "{latex}");
        assert!(!latex.contains(r"\section*{Report}"), "{latex}");
    }

    #[test]
    fn section_numbering_contents_kept_only_when_listed() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let with_sections = section_latex(LONE_H1_SOURCE, true, true);
        assert!(
            with_sections.contains(r"\tableofcontents"),
            "lone H1 with sections keeps Contents: {with_sections}"
        );
        let lone_only = section_latex("# Only\n", true, true);
        assert!(
            !lone_only.contains(r"\tableofcontents"),
            "lone-H1-only file skips Contents: {lone_only}"
        );
        let headingless =
            section_latex("Just text, no headings.\n", true, true);
        assert!(
            !headingless.contains(r"\tableofcontents"),
            "heading-less file skips Contents: {headingless}"
        );
    }

    #[test]
    fn section_numbering_self_numbered_doc_prints_author_numbers_only() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex(
            "## 1. Summary\n\n## 2. Details\n\n### 2.1 Sub\n",
            true,
            false,
        );
        assert!(latex.contains(r"\section*{1. Summary}"), "{latex}");
        assert!(latex.contains(r"\section*{2. Details}"), "{latex}");
        assert!(latex.contains(r"\subsection*{2.1 Sub}"), "{latex}");
        assert!(!latex.contains(r"\section{1. Summary}"), "{latex}");
        assert!(!latex.contains(r"\section{2. Details}"), "{latex}");
        assert!(latex.contains(r"\label{summary}"), "{latex}");
        assert!(latex.contains(r"\label{details}"), "{latex}");
        assert!(latex.contains(r"\label{sub}"), "{latex}");
        let toc = section_latex("## 1. Summary\n\n## 2. Details\n", true, true);
        assert!(toc.contains(r"\tableofcontents"), "{toc}");
        assert!(
            toc.contains(r"\addcontentsline{toc}{section}{1. Summary}"),
            "{toc}"
        );
        assert!(
            toc.contains(r"\addcontentsline{toc}{section}{2. Details}"),
            "{toc}"
        );
    }

    #[test]
    fn section_numbering_numbered_track_golden_prints_author_numbers_only() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let source =
            fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
                "tests/fixtures/albums/tracks/chapter-what-numbered.golden.md",
            ))
            .expect("numbered track golden");
        let latex = section_latex(&source, true, true);
        assert!(
            latex.contains("Prompt language"),
            "generated section token appears: {latex}"
        );
        assert!(
            latex.contains("2.1") && latex.contains("Agent Control Flow"),
            "generated record token appears once: {latex}"
        );
        assert_eq!(
            latex.matches("Agent Control Flow").count(),
            2,
            "heading plus contents: {latex}"
        );
        assert!(
            latex.contains(r"\section*{1. Breadth and Depth}"),
            "own record prints its author token once: {latex}"
        );
        assert!(
            !latex.contains(r"\section{1. Breadth and Depth}"),
            "pandoc must not add a second number to the own record: {latex}"
        );
        assert!(
            latex.contains(r"\subsection*{Notes}"),
            "body heading stays unnumbered: {latex}"
        );
        assert!(
            !latex.contains(r"\subsection{Notes}")
                && !latex.contains(r"\section{Notes}"),
            "pandoc must not number body headings: {latex}"
        );
        assert!(
            !latex.contains("1. 1. "),
            "tokens must not be doubled: {latex}"
        );
        assert!(latex.contains(r"\tableofcontents"), "{latex}");
        assert!(
            latex.contains(r"\addcontentsline{toc}{section}{1."),
            "contents labels survive: {latex}"
        );
    }

    #[test]
    fn section_numbering_bare_and_malformed_prefixes_keep_numbering() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        for source in [
            "## 1.\n\n## Ordinary\n",
            "## 1)\n\n## Ordinary\n",
            "## 2.3.. Topic\n\n## Ordinary\n",
            "## 2..3 Topic\n\n## Ordinary\n",
        ] {
            let latex = section_latex(source, true, false);
            assert!(latex.contains(r"\section{Ordinary}"), "{source}: {latex}");
            assert!(
                !latex.contains(r"\section*{Ordinary}"),
                "{source}: {latex}"
            );
            assert!(!latex.contains(r"\section*{"), "{source}: {latex}");
        }
    }

    #[test]
    fn section_numbering_valid_prefix_variants_print_author_numbers_only() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let source = "## 1. Evidence\n\n## 10) Risks\n\n## 2.3 Details\n\n## 2.3. Details\n\n## 2.3) Details\n";
        let latex = section_latex(source, true, false);
        assert!(latex.contains(r"\section*{1. Evidence}"), "{latex}");
        assert!(latex.contains(r"\section*{10) Risks}"), "{latex}");
        assert!(latex.contains(r"\section*{2.3 Details}"), "{latex}");
        assert!(latex.contains(r"\section*{2.3. Details}"), "{latex}");
        assert!(latex.contains(r"\section*{2.3) Details}"), "{latex}");
        assert!(!latex.contains(r"\section{1. Evidence}"), "{latex}");
        assert!(!latex.contains(r"\section{10) Risks}"), "{latex}");
        assert!(!latex.contains(r"\section{2.3 Details}"), "{latex}");
        assert!(latex.contains(r"\label{evidence}"), "{latex}");
        assert!(latex.contains(r"\label{risks}"), "{latex}");
        assert!(latex.contains(r"\label{details}"), "{latex}");
        assert!(latex.contains(r"\label{details-1}"), "{latex}");
        assert!(latex.contains(r"\label{details-2}"), "{latex}");
        let toc = section_latex(source, true, true);
        assert!(toc.contains(r"\tableofcontents"), "{toc}");
        assert!(
            toc.contains(r"\addcontentsline{toc}{section}{1. Evidence}"),
            "{toc}"
        );
        assert!(
            toc.contains(r"\addcontentsline{toc}{section}{10) Risks}"),
            "{toc}"
        );
        assert!(
            toc.contains(r"\addcontentsline{toc}{section}{2.3 Details}"),
            "{toc}"
        );
        assert!(
            toc.contains(r"\addcontentsline{toc}{section}{2.3. Details}"),
            "{toc}"
        );
        assert!(
            toc.contains(r"\addcontentsline{toc}{section}{2.3) Details}"),
            "{toc}"
        );
    }

    #[test]
    fn section_numbering_lone_h1_and_unlisted_do_not_trigger_self_numbering() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let lone = section_latex(
            "# 1. Report\n\n## Setup\n\n## Results\n",
            true,
            false,
        );
        assert!(lone.contains(r"\section*{1. Report}"), "{lone}");
        assert!(lone.contains(r"\label{report}"), "{lone}");
        assert!(lone.contains(r"\section{Setup}"), "{lone}");
        assert!(lone.contains(r"\section{Results}"), "{lone}");
        assert!(!lone.contains(r"\section*{Setup}"), "{lone}");
        assert!(!lone.contains(r"\section*{Results}"), "{lone}");
        let lone_toc = section_latex(
            "# 1. Report\n\n## Setup\n\n## Results\n",
            true,
            true,
        );
        assert!(lone_toc.contains(r"\tableofcontents"), "{lone_toc}");
        assert!(
            !lone_toc.contains(r"\addcontentsline{toc}{section}{1. Report}"),
            "lone H1 stays out of Contents: {lone_toc}"
        );

        let unlisted = section_latex(
            "## 1. Numbered {.unlisted}\n\n## Plain\n",
            true,
            false,
        );
        assert!(unlisted.contains(r"\section{1. Numbered}"), "{unlisted}");
        assert!(unlisted.contains(r"\section{Plain}"), "{unlisted}");
        assert!(unlisted.contains(r"\label{numbered}"), "{unlisted}");
        assert!(unlisted.contains(r"\label{plain}"), "{unlisted}");
        assert!(!unlisted.contains(r"\section*{"), "{unlisted}");
        let unlisted_toc = section_latex(
            "## 1. Numbered {.unlisted}\n\n## Plain\n",
            true,
            true,
        );
        assert!(unlisted_toc.contains(r"\tableofcontents"), "{unlisted_toc}");
    }

    #[test]
    fn section_numbering_mixed_doc_unnumbered_when_any_heading_numbered() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex("## 1. Numbered\n\n## Plain\n", true, false);
        assert!(latex.contains(r"\section*{1. Numbered}"), "{latex}");
        assert!(latex.contains(r"\section*{Plain}"), "{latex}");
        assert!(!latex.contains(r"\section{1. Numbered}"), "{latex}");
        assert!(!latex.contains(r"\section{Plain}"), "{latex}");
    }

    #[test]
    fn section_numbering_year_led_heading_keeps_numbering() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex("## 2026 roadmap\n\n## Plans\n", true, false);
        assert!(latex.contains(r"\section{2026 roadmap}"), "{latex}");
        assert!(latex.contains(r"\section{Plans}"), "{latex}");
        assert!(!latex.contains(r"\section*{"), "{latex}");
    }

    #[test]
    fn section_numbering_lone_h1_with_numbered_h2s_lists_author_numbers() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex(
            "# Report\n\n## 1. Summary\n\n## 2. Details\n",
            true,
            false,
        );
        assert!(latex.contains(r"\section*{Report}"), "{latex}");
        assert!(latex.contains(r"\section*{1. Summary}"), "{latex}");
        assert!(latex.contains(r"\section*{2. Details}"), "{latex}");
        assert!(!latex.contains(r"\section{1. Summary}"), "{latex}");
        let toc = section_latex(
            "# Report\n\n## 1. Summary\n\n## 2. Details\n",
            true,
            true,
        );
        assert!(toc.contains(r"\tableofcontents"), "{toc}");
        assert!(
            toc.contains(r"\addcontentsline{toc}{section}{1. Summary}"),
            "{toc}"
        );
        assert!(
            toc.contains(r"\addcontentsline{toc}{section}{2. Details}"),
            "{toc}"
        );
        assert!(
            !toc.contains(r"\addcontentsline{toc}{section}{Report}"),
            "lone H1 stays out of Contents: {toc}"
        );
    }

    #[test]
    fn section_numbering_no_manual_numbers_unchanged() {
        let Some(_) = pandoc_command() else {
            eprintln!("skipping section numbering test: pandoc is required");
            return;
        };
        let latex = section_latex("## Alpha\n\n### Beta\n", true, false);
        assert!(latex.contains(r"\section{Alpha}"), "{latex}");
        assert!(latex.contains(r"\subsection{Beta}"), "{latex}");
        assert!(!latex.contains(r"\section*{"), "{latex}");
    }

    #[test]
    fn section_numbering_xelatex_render_numbers_from_top_level() {
        if skip_pandoc_xelatex("section numbering pdf") {
            return;
        }
        let temp = TempDir::new("section-numbering-pdf");
        let source = temp.path.join("report.md");
        fs::write(&source, LONE_H1_SOURCE).expect("write source");
        let target = temp.path.join("xlib/chat/report.pdf");
        fs::create_dir_all(target.parent().expect("target parent"))
            .expect("create output directory");
        let plan = CreatePlan {
            source: source.display().to_string(),
            source_kind: "markdown",
            target: target.clone(),
            sidecar: target.with_extension("md"),
            workflow: TargetWorkflow::Intake {
                library_destination: temp.path.join("lib/chat/report.pdf"),
            },
            stem: "report".to_string(),
            ref_type: "chat".to_string(),
            renamed_from: None,
            replaces_queued: false,
            title: "Report".to_string(),
            title_source: "markdown",
            author: None,
            published: None,
            summary: None,
            producer: None,
            pdf_agent_credit: false,
            source_url: None,
            source_note: None,
            source_markdown: Some(LONE_H1_SOURCE.to_string()),
            captured: None,
            hidden_notes: None,
            id: None,
            marker: compose_marker(
                "ready",
                "obsidian_ref",
                "Report",
                None,
                &[],
            )
            .expect("compose marker"),
            audio: None,
            page_count_hint: None,
        };
        let render_path = render_temp_path(&target).expect("render path");
        let filters = filters_with_optional_diagrams(&temp.path, None);
        let pandoc = pandoc_command().expect("pandoc checked above");
        render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
            .expect("render section numbering PDF");
        let document =
            lopdf::Document::load(&render_path).expect("load rendered PDF");
        assert_eq!(
            outline_titles(&document),
            vec!["Setup", "Details", "Results"],
            "title bookmark stays out of the outline"
        );
        let text = pdf_haystack(&render_path);
        let normalized: Vec<String> = text
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        let has_prefix = |prefix: &str| {
            normalized.iter().any(|line| {
                line.strip_prefix(prefix).is_some_and(|rest| {
                    rest.is_empty() || rest.starts_with(' ')
                })
            })
        };
        assert!(has_prefix("1 Setup"), "Setup numbers 1: {text}");
        assert!(has_prefix("1.1 Details"), "Details numbers 1.1: {text}");
        assert!(has_prefix("2 Results"), "Results numbers 2: {text}");
        assert!(
            !normalized.iter().any(|line| line.contains("0.1")),
            "no zero-based numbers: {text}"
        );
        assert!(
            !has_prefix("1 Report"),
            "title heading prints unnumbered: {text}"
        );
    }

    #[test]
    fn listen_filter_renders_card_and_encoded_play_link() {
        let Some(pandoc) = pandoc_command() else {
            eprintln!("skipping listen filter test: pandoc is required");
            return;
        };
        let temp = TempDir::new("listen-card");
        let filter = temp.path.join("listen-card.lua");
        fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
        let source = temp.path.join("report.md");
        fs::write(
            &source,
            "<div class=\"listen\">\n\n♫ **Brief audio edition** · 4 min · 3 chapters · [Narration script](report_narration.md)\n\n</div>\n",
        )
        .expect("write source");

        let output = Command::new(&pandoc)
            .arg(&source)
            .arg("--to=latex")
            .arg("--lua-filter")
            .arg(&filter)
            .arg("--metadata")
            .arg("bob-listen-uri=obsidian://open?vault=Research%20Notes&file=lib%2Fchat%2Freport.mp3")
            .output()
            .expect("run pandoc");
        assert!(output.status.success(), "{output:?}");
        let latex = String::from_utf8_lossy(&output.stdout);
        assert!(latex.contains(r"\BobListenCard{"), "{latex}");
        assert!(latex.contains(r"\BobListenPlay{}"), "{latex}");
        // Pandoc 3.1.3 escapes the `&` in the `\href` target as `\&`;
        // Pandoc 3.1.11.1 emits a bare `&`. Both compile to the same PDF
        // link target (hyperref accepts both), so accept either form here
        // while still pinning the percent-encoded URI segments below.
        assert!(
            latex.contains(
                r"obsidian://open?vault=Research\%20Notes\&file=lib\%2Fchat\%2Freport.mp3"
            ) || latex.contains(
                r"obsidian://open?vault=Research\%20Notes&file=lib\%2Fchat\%2Freport.mp3"
            ),
            "{latex}"
        );
        assert!(latex.contains(r"Research\%20Notes"), "{latex}");
        assert!(latex.contains(r"lib\%2Fchat\%2Freport.mp3"), "{latex}");
        assert!(!latex.contains("report_narration.md"), "{latex}");
        assert!(!latex.contains("♫"), "{latex}");
    }

    #[test]
    fn listen_filter_keeps_glyph_without_bound_audio() {
        let Some(pandoc) = pandoc_command() else {
            eprintln!("skipping listen filter test: pandoc is required");
            return;
        };
        let temp = TempDir::new("listen-card-unbound");
        let filter = temp.path.join("listen-card.lua");
        fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
        let source = temp.path.join("report.md");
        fs::write(
            &source,
            "<div class=\"listen\">\n\n♫ **Brief audio edition** · 4 min · 3 chapters · [Narration script](report_narration.md)\n\n</div>\n",
        )
        .expect("write source");

        let output = Command::new(&pandoc)
            .arg(&source)
            .arg("--to=latex")
            .arg("--lua-filter")
            .arg(&filter)
            .output()
            .expect("run pandoc");
        assert!(output.status.success(), "{output:?}");
        let latex = String::from_utf8_lossy(&output.stdout);
        assert!(latex.contains(r"\BobListenCard{"), "{latex}");
        assert!(latex.contains("♫"), "{latex}");
        assert!(!latex.contains("\\href"), "{latex}");
        assert!(!latex.contains("report_narration.md"), "{latex}");
    }

    #[test]
    fn audio_path_components_are_percent_encoded() {
        use super::super::note_snapshot::percent_encode;
        assert_eq!(percent_encode("Research Notes"), "Research%20Notes");
        assert_eq!(
            percent_encode("lib/chat/hello+world.mp3"),
            "lib%2Fchat%2Fhello%2Bworld.mp3"
        );
    }

    #[test]
    fn audio_link_template_precedence_is_env_then_config_then_default() {
        use super::super::note_snapshot::resolve_uri_template;
        let resolve = |env: Option<&OsStr>, configured: Option<&str>| {
            resolve_uri_template(env, configured, DEFAULT_AUDIO_LINK_TEMPLATE)
        };
        assert_eq!(
            resolve(
                Some(OsStr::new("custom:{vault}:{path}")),
                Some("configured"),
            ),
            "custom:{vault}:{path}"
        );
        assert_eq!(resolve(None, Some("configured")), "configured");
        assert_eq!(resolve(None, None), DEFAULT_AUDIO_LINK_TEMPLATE);
        assert_eq!(resolve(Some(OsStr::new("")), None), "");
    }

    #[test]
    fn listen_card_xelatex_render_uses_only_existing_packages() {
        if pandoc_command().is_none()
            || Command::new("xelatex").arg("--version").output().is_err()
        {
            eprintln!("skipping listen card PDF test: pandoc and xelatex are required");
            return;
        }
        let temp = TempDir::new("listen-card-pdf");
        let source = temp.path.join("report.md");
        fs::write(
            &source,
            "# Report\n\n<div class=\"listen\">\n\n♫ **Brief audio edition** · 1 min · 1 chapter\n\n</div>\n",
        )
        .expect("write source");
        let target = temp.path.join("xlib/chat/report.pdf");
        fs::create_dir_all(target.parent().expect("target parent"))
            .expect("create output directory");
        let plan = CreatePlan {
            source: source.display().to_string(),
            source_kind: "markdown",
            target: target.clone(),
            sidecar: target.with_extension("md"),
            workflow: TargetWorkflow::Intake {
                library_destination: temp.path.join("lib/chat/report.pdf"),
            },
            stem: "report".to_string(),
            ref_type: "chat".to_string(),
            renamed_from: None,
            replaces_queued: false,
            title: "Report".to_string(),
            title_source: "markdown",
            author: None,
            published: None,
            summary: None,
            producer: None,
            pdf_agent_credit: false,
            source_url: None,
            source_note: None,
            source_markdown: Some("# Report".to_string()),
            captured: None,
            hidden_notes: None,
            id: None,
            marker: compose_marker(
                "ready",
                "obsidian_ref",
                "Report",
                None,
                &[],
            )
            .expect("compose marker"),
            audio: None,
            page_count_hint: None,
        };
        let render_path = render_temp_path(&target).expect("render path");
        let filter_path = temp.path.join("listen-card.lua");
        fs::write(&filter_path, PANDOC_CODE_BREAK_FILTER)
            .expect("write filter");
        let return_filter_path = temp.path.join("return-links.lua");
        fs::write(&return_filter_path, super::super::return_links::FILTER)
            .expect("write return-link filter");
        let (layout_default, prose_words) = default_table_settings();
        let mut filters =
            write_render_filters(&temp.path, &layout_default, prose_words)
                .expect("write catalog render filters");
        filters.code_break = filter_path;
        filters.return_links = return_filter_path;
        let pandoc = pandoc_command().expect("pandoc checked above");
        render_temp_pdf(
            &pandoc,
            &plan,
            &render_path,
            &filters,
            Some("obsidian://open?vault=bob&file=lib%2Fchat%2Freport.mp3"),
        )
        .expect("render listen card PDF");
        let page_count = stamp_and_install(
            &render_path,
            &plan.target,
            &plan.marker,
            &PdfInfo::default(),
        )
        .expect("install listen card PDF");

        assert!(page_count > 0);
        let document =
            lopdf::Document::load(&target).expect("load rendered PDF");
        let uri_objects = document
            .objects
            .values()
            .filter(|object| {
                let debug = format!("{object:?}");
                debug.contains("URI") || debug.contains("obsidian")
            })
            .collect::<Vec<_>>();
        let has_play_uri = uri_objects.iter().any(|object| {
            format!("{object:?}").contains(
                "(obsidian://open?vault=bob&file=lib%2Fchat%2Freport.mp3)",
            )
        });
        assert!(
            has_play_uri,
            "rendered PDF should contain the Obsidian Play URI: {uri_objects:#?}"
        );
    }

    /// Modifier-letter tag glyphs from the return-link filter's `MOD` table,
    /// plus the pill arrow. Used to prove outlines stay clean and to parse
    /// pill rows out of `pdftotext` output.
    const RETURN_TAG_GLYPHS: &str = "ᵃᵇᶜᵈᵉᶠᵍʰⁱʲᵏᵐⁿᵖʳˢᵗᵘᵛʷˣʸᶻ";
    const RETURN_GLYPH_LETTERS: [(char, char); 23] = [
        ('ᵃ', 'a'),
        ('ᵇ', 'b'),
        ('ᶜ', 'c'),
        ('ᵈ', 'd'),
        ('ᵉ', 'e'),
        ('ᶠ', 'f'),
        ('ᵍ', 'g'),
        ('ʰ', 'h'),
        ('ⁱ', 'i'),
        ('ʲ', 'j'),
        ('ᵏ', 'k'),
        ('ᵐ', 'm'),
        ('ⁿ', 'n'),
        ('ᵖ', 'p'),
        ('ʳ', 'r'),
        ('ˢ', 's'),
        ('ᵗ', 't'),
        ('ᵘ', 'u'),
        ('ᵛ', 'v'),
        ('ʷ', 'w'),
        ('ˣ', 'x'),
        ('ʸ', 'y'),
        ('ᶻ', 'z'),
    ];
    const RETURN_ALPHABET: &str = "abcdefghijkmnprstuvwxyz";

    /// Inverse of the filter's bijective base-23 `letters`: tag glyphs back
    /// to the 1-based link number.
    fn return_tag_number(tag: &str) -> Option<u32> {
        let mut number = 0u32;
        let mut length = 0;
        for glyph in tag.chars() {
            let (_, letter) = RETURN_GLYPH_LETTERS
                .iter()
                .find(|(glyph_value, _)| *glyph_value == glyph)?;
            let position = RETURN_ALPHABET.find(*letter)? as u32;
            number = number * 23 + position + 1;
            length += 1;
        }
        (length > 0).then_some(number)
    }

    fn resolve_pdf_object(
        document: &lopdf::Document,
        object: &lopdf::Object,
    ) -> Option<lopdf::Object> {
        match object {
            lopdf::Object::Reference(id) => {
                document.get_object(*id).ok().cloned()
            }
            other => Some(other.clone()),
        }
    }

    fn pdf_dictionary(
        document: &lopdf::Document,
        object: &lopdf::Object,
    ) -> Option<lopdf::Dictionary> {
        match resolve_pdf_object(document, object)? {
            lopdf::Object::Dictionary(dictionary) => Some(dictionary),
            _ => None,
        }
    }

    /// Named destinations mapped to 1-based page numbers.
    fn named_dest_pages(
        document: &lopdf::Document,
    ) -> std::collections::BTreeMap<String, u32> {
        super::super::pdf_dests::named_dest_pages(document)
    }

    /// Every GoTo link destination name in the document.
    fn goto_dest_names(document: &lopdf::Document) -> Vec<String> {
        let mut out = Vec::new();
        for (_, page_id) in document.get_pages() {
            let Ok(page) = document.get_dictionary(page_id) else {
                continue;
            };
            let Some(lopdf::Object::Array(annots)) = page
                .get(b"Annots")
                .ok()
                .and_then(|object| resolve_pdf_object(document, object))
            else {
                continue;
            };
            for annot in &annots {
                let Some(dictionary) = pdf_dictionary(document, annot) else {
                    continue;
                };
                let is_link = matches!(
                    dictionary.get(b"Subtype"),
                    Ok(lopdf::Object::Name(name)) if name == b"Link"
                );
                if !is_link {
                    continue;
                }
                let dest = dictionary
                    .get(b"A")
                    .ok()
                    .and_then(|action| pdf_dictionary(document, action))
                    .and_then(|action| action.get(b"D").ok().cloned())
                    .or_else(|| dictionary.get(b"Dest").ok().cloned());
                if let Some(dest) = dest
                    && let Some(lopdf::Object::String(bytes, _)) =
                        resolve_pdf_object(document, &dest)
                {
                    out.push(String::from_utf8_lossy(&bytes).into_owned());
                }
            }
        }
        out
    }

    /// Every outline (bookmark) title in reading order.
    fn outline_titles(document: &lopdf::Document) -> Vec<String> {
        let mut titles = Vec::new();
        fn walk(
            document: &lopdf::Document,
            dictionary: &lopdf::Dictionary,
            titles: &mut Vec<String>,
        ) {
            let mut next = dictionary
                .get(b"First")
                .ok()
                .and_then(|object| object.as_reference().ok());
            while let Some(id) = next {
                let Ok(lopdf::Object::Dictionary(item)) =
                    document.get_object(id)
                else {
                    break;
                };
                if let Ok(title) = item.get(b"Title")
                    && let Ok(text) = lopdf::decode_text_string(title)
                {
                    titles.push(text);
                }
                walk(document, item, titles);
                next = item
                    .get(b"Next")
                    .ok()
                    .and_then(|object| object.as_reference().ok());
            }
        }
        if let Ok(catalog) = document.catalog()
            && let Some(outlines) = catalog
                .get(b"Outlines")
                .ok()
                .and_then(|object| pdf_dictionary(document, object))
        {
            walk(document, &outlines, &mut titles);
        }
        titles
    }

    /// `(printed page, tag glyphs)` for every `↩ p. N<tag>` pill on the page.
    fn page_pills(text: &str) -> Vec<(u32, String)> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(position) = rest.find('↩') {
            let after = &rest[position + '↩'.len_utf8()..];
            rest = after;
            let mut tail = after.trim_start();
            if let Some(stripped) = tail.strip_prefix("p.") {
                tail = stripped.trim_start();
                let digits: String = tail
                    .chars()
                    .take_while(|char| char.is_ascii_digit())
                    .collect();
                if !digits.is_empty() {
                    tail = tail[digits.len()..].trim_start();
                    let tags: String = tail
                        .chars()
                        .take_while(|char| RETURN_TAG_GLYPHS.contains(*char))
                        .collect();
                    if !tags.is_empty()
                        && let Ok(page) = digits.parse()
                    {
                        out.push((page, tags));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn return_link_xelatex_render_pairs_pills_with_destinations() {
        if pandoc_command().is_none()
            || Command::new("xelatex").arg("--version").output().is_err()
        {
            eprintln!(
                "skipping return-link PDF test: pandoc and xelatex are required"
            );
            return;
        }
        let temp = TempDir::new("return-links-pdf");
        let mut source = "# Return Link Exercise\n\nA [solo link](#solo) opens the exercise and a [near-bottom link](#nearbottom) targets the landing.\n\n## Solo\n\nOne inbound link lands here.\n\n## Single\n\nThe [only link](#single) points here.\n\n## Lonely\n\nNobody links here.\n\n## Crowd\n\n".to_string();
        source.push_str(
            &["A", "B", "C", "D", "E", "F", "G", "H"]
                .iter()
                .map(|name| format!("[Fan {name}](#crowd)"))
                .collect::<Vec<_>>()
                .join(" "),
        );
        source.push_str("\n\n## Wrap\n\n");
        source.push_str(
            &(1..=21)
                .map(|number| format!("[r{number}](#wrap)"))
                .collect::<Vec<_>>()
                .join(" "),
        );
        source.push_str("\n\n#### Deep dive {#deep}\n\nA [deep link](#deep) plus [this is a deliberately long link label that should wrap across more than one typeset line](#deep).\n\n::: {#mydiv}\n\nDiv target body.\n\n:::\n\nA [div link](#mydiv).\n\nA [span link](#myspan) plus [target words]{#myspan} inline.\n");
        for number in 0..30 {
            source.push_str(&format!(
                "\nFiller paragraph {number} pads the exercise so return pills span several pages and page labels vary.\n"
            ));
        }
        source.push_str("\n## Near bottom landing {#nearbottom}\n\n| cell one | cell two |\n|----------|----------|\n| r1c1 | r1c2 |\n| r2c1 | r2c2 |\n");
        let source_path = temp.path.join("exercise.md");
        fs::write(&source_path, &source).expect("write source");
        let target = temp.path.join("xlib/chat/exercise.pdf");
        fs::create_dir_all(target.parent().expect("target parent"))
            .expect("create output directory");
        let plan = CreatePlan {
            source: source_path.display().to_string(),
            source_kind: "markdown",
            target: target.clone(),
            sidecar: target.with_extension("md"),
            workflow: TargetWorkflow::Intake {
                library_destination: temp.path.join("lib/chat/exercise.pdf"),
            },
            stem: "exercise".to_string(),
            ref_type: "chat".to_string(),
            renamed_from: None,
            replaces_queued: false,
            title: "Return Link Exercise".to_string(),
            title_source: "markdown",
            author: None,
            published: None,
            summary: None,
            producer: None,
            pdf_agent_credit: false,
            source_url: None,
            source_note: None,
            source_markdown: Some(source.clone()),
            captured: None,
            hidden_notes: None,
            id: None,
            marker: compose_marker(
                "ready",
                "obsidian_ref",
                "Return Link Exercise",
                None,
                &[],
            )
            .expect("compose marker"),
            audio: None,
            page_count_hint: None,
        };
        let render_path = render_temp_path(&target).expect("render path");
        let code_break_path = temp.path.join("filter.lua");
        fs::write(&code_break_path, PANDOC_CODE_BREAK_FILTER)
            .expect("write filter");
        let return_filter_path = temp.path.join("return-links.lua");
        fs::write(&return_filter_path, super::super::return_links::FILTER)
            .expect("write return-link filter");
        let (layout_default, prose_words) = default_table_settings();
        let mut filters =
            write_render_filters(&temp.path, &layout_default, prose_words)
                .expect("write catalog render filters");
        filters.code_break = code_break_path;
        filters.return_links = return_filter_path;
        let pandoc = pandoc_command().expect("pandoc checked above");
        let outcome =
            render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
                .expect("render return-link PDF");
        let super::super::return_links::ReportOutcome::Report(report) =
            &outcome.return_links
        else {
            panic!("render must write a return-link report: {outcome:?}");
        };
        assert_eq!(report.paired, 36);
        assert_eq!(report.targets, 8);
        assert_eq!(report.prefix, "bob:ret:");
        let page_count = stamp_and_install(
            &render_path,
            &plan.target,
            &plan.marker,
            &PdfInfo::default(),
        )
        .expect("install return-link PDF");
        assert!(page_count > 1, "fixture must span pages");

        let document =
            lopdf::Document::load(&target).expect("load rendered PDF");
        let dests = named_dest_pages(&document);
        let prefixed = dests
            .keys()
            .filter(|name| name.starts_with(&report.prefix))
            .count();
        assert_eq!(
            prefixed, report.paired as usize,
            "one named destination per tagged link"
        );
        for name in goto_dest_names(&document) {
            if let Some(target) = name.strip_prefix(&report.prefix) {
                assert!(
                    dests.contains_key(&name),
                    "return link {target} resolves to a named destination"
                );
            }
        }
        let titles = outline_titles(&document);
        assert!(
            !titles.is_empty(),
            "rendered PDF must carry outline bookmarks"
        );
        for title in &titles {
            assert!(
                !title.contains('↩')
                    && !title
                        .chars()
                        .any(|char| RETURN_TAG_GLYPHS.contains(char)),
                "outline title stays clean: {title}"
            );
        }

        if Command::new("pdftotext").arg("-v").output().is_err() {
            eprintln!(
                "skipping return-link page checks: pdftotext is required"
            );
            return;
        }
        let mut pill_count = 0;
        let mut heading_page = 0;
        let mut cell_page = 0;
        for page in 1..=page_count {
            let output = Command::new("pdftotext")
                .arg("-layout")
                .arg("-f")
                .arg(page.to_string())
                .arg("-l")
                .arg(page.to_string())
                .arg(&target)
                .arg("-")
                .output()
                .expect("run pdftotext");
            assert!(output.status.success(), "{output:?}");
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            for (printed, tag) in page_pills(&text) {
                let number = return_tag_number(&tag)
                    .expect("pill tag decodes to a link number");
                let anchor = format!("{}{number}", report.prefix);
                assert_eq!(
                    dests.get(&anchor),
                    Some(&printed),
                    "pill {tag} prints the page its destination sits on"
                );
                pill_count += 1;
            }
            if text.contains("Near bottom landing") {
                heading_page = page;
            }
            if text.contains("cell one") {
                cell_page = page;
            }
        }
        assert_eq!(
            pill_count, report.paired as usize,
            "every pill is accounted for"
        );
        assert_ne!(heading_page, 0, "heading text must render");
        assert_eq!(
            heading_page, cell_page,
            "near-bottom heading stays with its table"
        );
    }

    #[test]
    fn generic_diagram_text_box_matches_letter_minus_085in_margins() {
        assert!((GENERIC_DIAGRAM_TEXT_WIDTH_PT - 489.6).abs() < 1e-9);
        assert!((GENERIC_DIAGRAM_TEXT_HEIGHT_PT - 669.6).abs() < 1e-9);
    }

    fn skip_pandoc_xelatex(test_name: &str) -> bool {
        if pandoc_command().is_none()
            || Command::new("xelatex").arg("--version").output().is_err()
            || Command::new("pdftotext").arg("-v").output().is_err()
        {
            eprintln!(
                "skipping {test_name}: pandoc/xelatex/pdftotext are required"
            );
            return true;
        }
        false
    }

    #[cfg(unix)]
    fn pandoc_without_rsvg_convert(temp: &TempDir, pandoc: &OsStr) -> PathBuf {
        use std::os::unix::fs::symlink;

        let bin = temp.path.join("path-without-rsvg-convert");
        fs::create_dir_all(&bin).expect("create isolated PATH");
        let original = env::var_os("PATH").unwrap_or_default();
        for directory in env::split_paths(&original) {
            let Ok(entries) = fs::read_dir(directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name == "rsvg-convert" {
                    continue;
                }
                let destination = bin.join(&name);
                if destination.exists()
                    || fs::symlink_metadata(&destination).is_ok()
                {
                    continue;
                }
                let _ = symlink(entry.path(), destination);
            }
        }
        let path = env::join_paths([&bin]).expect("join isolated PATH");
        let hidden = Command::new("sh")
            .env("PATH", &path)
            .args(["-c", "command -v rsvg-convert >/dev/null 2>&1"])
            .status()
            .expect("check isolated PATH");
        assert!(!hidden.success(), "rsvg-convert must not be on test PATH");

        let wrapper = temp.path.join("pandoc-without-rsvg-convert");
        let quote = |value: &str| format!("'{}'", value.replace('\'', "'\\''"));
        write_executable(
            &wrapper,
            &format!(
                "#!/bin/sh\nexport PATH={}\nexec {} \"$@\"\n",
                quote(&path.to_string_lossy()),
                quote(&pandoc.to_string_lossy())
            ),
        );
        wrapper
    }

    const MERMAID_FLOW: &str = "flowchart LR\n  A --> B\n";

    fn mermaid_markdown() -> String {
        format!("# Diagrams\n\n``` {{#fig-flow .mermaid}}\n{MERMAID_FLOW}```\n")
    }

    fn mermaid_plan(temp: &TempDir, source: &Path) -> CreatePlan {
        let target = temp.path.join("xlib/chat/diagrams.pdf");
        fs::create_dir_all(target.parent().expect("target parent"))
            .expect("create output directory");
        CreatePlan {
            source: source.display().to_string(),
            source_kind: "markdown",
            target: target.clone(),
            sidecar: target.with_extension("md"),
            workflow: TargetWorkflow::Intake {
                library_destination: temp.path.join("lib/chat/diagrams.pdf"),
            },
            stem: "diagrams".to_string(),
            ref_type: "chat".to_string(),
            renamed_from: None,
            replaces_queued: false,
            title: "Diagrams".to_string(),
            title_source: "markdown",
            author: None,
            published: None,
            summary: None,
            producer: None,
            pdf_agent_credit: false,
            source_url: None,
            source_note: None,
            source_markdown: Some(mermaid_markdown()),
            captured: None,
            hidden_notes: None,
            id: None,
            marker: compose_marker(
                "ready",
                "obsidian_ref",
                "Diagrams",
                None,
                &[],
            )
            .expect("compose marker"),
            audio: None,
            page_count_hint: None,
        }
    }

    fn filters_with_optional_diagrams(
        dir: &Path,
        diagrams: Option<super::super::diagrams::DiagramFilter>,
    ) -> RenderFilters {
        let (layout_default, prose_words) = default_table_settings();
        let mut filters =
            write_render_filters(dir, &layout_default, prose_words)
                .expect("write filters");
        filters.diagrams = diagrams;
        filters
    }

    fn render_agent_pdf(
        temp: &TempDir,
        label: &str,
        markdown: &str,
        title: &str,
        producer: Option<crate::native::agent_producer::AgentProducer>,
        credit_enabled: bool,
    ) -> (PathBuf, RenderReports) {
        let source = temp.path.join(format!("{label}.md"));
        fs::write(&source, markdown).expect("write Markdown source");
        let mut plan = mermaid_plan(temp, &source);
        plan.title = title.to_string();
        plan.source_markdown = Some(markdown.to_string());
        plan.producer = producer;
        plan.pdf_agent_credit = credit_enabled;
        let work = temp.path.join(format!("{label}-work"));
        fs::create_dir_all(&work).expect("create filter workdir");
        let filters = filters_with_optional_diagrams(&work, None);
        let pdf = temp.path.join(format!("{label}.pdf"));
        let pandoc = pandoc_command().expect("pandoc available");
        let reports = render_temp_pdf_from(
            &pandoc,
            &plan,
            &pdf,
            &filters,
            None,
            Some(&source),
            Some(&temp.path),
        )
        .expect("render agent-credit fixture");
        assert_eq!(
            fs::read(&source).expect("read source"),
            markdown.as_bytes()
        );
        (pdf, reports)
    }

    fn agent_credit_annotation(pdf: &Path) -> Option<(u32, String, [f64; 4])> {
        let document =
            lopdf::Document::load(pdf).expect("load agent-credit PDF");
        for (page, page_id) in document.get_pages() {
            let Ok(page_dictionary) = document.get_dictionary(page_id) else {
                continue;
            };
            let Some(lopdf::Object::Array(annotations)) = page_dictionary
                .get(b"Annots")
                .ok()
                .and_then(|value| resolve_pdf_object(&document, value))
            else {
                continue;
            };
            for annotation in annotations {
                let Some(dictionary) = pdf_dictionary(&document, &annotation)
                else {
                    continue;
                };
                let is_credit = dictionary
                    .get(b"NM")
                    .ok()
                    .and_then(|value| resolve_pdf_object(&document, value))
                    .is_some_and(|value| {
                        matches!(value, lopdf::Object::String(bytes, _) if bytes == b"BobAgentCredit")
                    });
                if !is_credit {
                    continue;
                }
                let uri = dictionary
                    .get(b"A")
                    .ok()
                    .and_then(|value| pdf_dictionary(&document, value))
                    .and_then(|action| action.get(b"URI").ok().cloned())
                    .and_then(|value| resolve_pdf_object(&document, &value))
                    .and_then(|value| match value {
                        lopdf::Object::String(bytes, _) => {
                            String::from_utf8(bytes).ok()
                        }
                        _ => None,
                    })?;
                let rect = dictionary
                    .get(b"Rect")
                    .ok()
                    .and_then(|value| resolve_pdf_object(&document, value))
                    .and_then(|value| match value {
                        lopdf::Object::Array(values) if values.len() == 4 => {
                            Some(values)
                        }
                        _ => None,
                    })?;
                let values: Vec<f64> = rect
                    .iter()
                    .map(|value| match value {
                        lopdf::Object::Integer(value) => Some(*value as f64),
                        lopdf::Object::Real(value) => Some(f64::from(*value)),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                return Some((
                    page,
                    uri,
                    [values[0], values[1], values[2], values[3]],
                ));
            }
        }
        None
    }

    fn pdf_haystack(path: &Path) -> String {
        // Callers gate on `skip_pandoc_xelatex`, which requires pdftotext.
        // There is no raw-bytes fallback: searching compressed PDF bytes for
        // visible text is not a valid extraction and lets negative assertions
        // pass falsely.
        let output = Command::new("pdftotext")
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

    fn collected_flow_id(
        pandoc: &OsStr,
        source: &Path,
        workdir: &Path,
    ) -> String {
        let blocks = super::super::diagrams::collect(
            pandoc,
            source,
            super::super::diagrams::DiagramReader::Inferred,
            workdir,
        )
        .expect("collect");
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        blocks[0].id.clone()
    }

    #[test]
    fn diagrams_swap_pdf_replaces_source_without_figure_caption() {
        if skip_pandoc_xelatex("diagrams swap pdf") {
            return;
        }
        let temp = TempDir::new("diagrams-swap-pdf");
        let source = temp.path.join("doc.md");
        fs::write(&source, mermaid_markdown()).expect("write source");
        let pandoc = pandoc_command().expect("pandoc checked above");
        let id =
            collected_flow_id(&pandoc, &source, &temp.path.join("collect"));
        let pdf = temp.path.join("fig.pdf");
        super::super::diagrams::write_one_page_pdf(&pdf);
        let results_path = temp.path.join("results.json");
        let mut diagrams = std::collections::BTreeMap::new();
        diagrams.insert(
            id,
            super::super::diagrams::DiagramOutcome::Pdf {
                pdf: pdf.display().to_string(),
            },
        );
        super::super::diagrams::write_results(
            &results_path,
            &super::super::diagrams::DiagramResults {
                diagrams,
                fallback_error: None,
            },
        )
        .expect("write results");
        let swap = temp.path.join("diagrams.lua");
        fs::write(&swap, super::super::diagrams::SWAP_FILTER)
            .expect("write swap");
        let plan = mermaid_plan(&temp, &source);
        let render_path = render_temp_path(&plan.target).expect("render path");
        let filters = filters_with_optional_diagrams(
            &temp.path,
            Some(super::super::diagrams::DiagramFilter {
                filter: swap,
                results: results_path,
            }),
        );
        let reports =
            render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
                .expect("render swapped PDF");
        let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
            &reports.code_catalog
        else {
            panic!("swapped render should preserve its catalog: {reports:?}");
        };
        assert_eq!(catalog.blocks.len(), 1);
        assert_eq!(catalog.blocks[0].kind, "mermaid");
        assert_eq!(catalog.blocks[0].text, MERMAID_FLOW.trim_end());
        assert!(catalog.blocks[0].page.is_some());
        let text = pdf_haystack(&render_path);
        assert!(!text.contains("flowchart LR"), "source gone: {text}");
        assert!(!text.contains("Figure 1"), "no implicit caption: {text}");
    }

    #[test]
    fn diagrams_swap_pdf_error_keeps_note_and_source() {
        if skip_pandoc_xelatex("diagrams swap error pdf") {
            return;
        }
        let temp = TempDir::new("diagrams-swap-error-pdf");
        let source = temp.path.join("doc.md");
        fs::write(&source, mermaid_markdown()).expect("write source");
        let pandoc = pandoc_command().expect("pandoc checked above");
        let id =
            collected_flow_id(&pandoc, &source, &temp.path.join("collect"));
        let results_path = temp.path.join("results.json");
        let mut diagrams = std::collections::BTreeMap::new();
        diagrams.insert(
            id,
            super::super::diagrams::DiagramOutcome::Error {
                error: "Parse error on line 4: bad".to_string(),
            },
        );
        super::super::diagrams::write_results(
            &results_path,
            &super::super::diagrams::DiagramResults {
                diagrams,
                fallback_error: None,
            },
        )
        .expect("write results");
        let swap = temp.path.join("diagrams.lua");
        fs::write(&swap, super::super::diagrams::SWAP_FILTER)
            .expect("write swap");
        let plan = mermaid_plan(&temp, &source);
        let render_path = render_temp_path(&plan.target).expect("render path");
        let filters = filters_with_optional_diagrams(
            &temp.path,
            Some(super::super::diagrams::DiagramFilter {
                filter: swap,
                results: results_path,
            }),
        );
        render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
            .expect("render fallback PDF");
        let text = pdf_haystack(&render_path);
        assert!(
            text.contains(
                "Mermaid diagram not rendered: Parse error on line 4"
            ),
            "{text}"
        );
        assert!(text.contains("flowchart LR"), "source kept: {text}");
    }

    #[test]
    fn diagrams_absent_results_match_unhooked_pdf() {
        if skip_pandoc_xelatex("diagrams corrupt pdf") {
            return;
        }
        let temp = TempDir::new("diagrams-corrupt-pdf");
        let source = temp.path.join("doc.md");
        fs::write(&source, mermaid_markdown()).expect("write source");
        let pandoc = pandoc_command().expect("pandoc checked above");
        let plan = mermaid_plan(&temp, &source);
        let baseline_path = temp.path.join("baseline.pdf");
        let hooked_path = temp.path.join("hooked.pdf");
        let swap = temp.path.join("diagrams.lua");
        fs::write(&swap, super::super::diagrams::SWAP_FILTER)
            .expect("write swap");
        render_temp_pdf(
            &pandoc,
            &plan,
            &baseline_path,
            &filters_with_optional_diagrams(&temp.path, None),
            None,
        )
        .expect("baseline");
        render_temp_pdf(
            &pandoc,
            &plan,
            &hooked_path,
            &filters_with_optional_diagrams(
                &temp.path,
                Some(super::super::diagrams::DiagramFilter {
                    filter: swap,
                    results: temp.path.join("missing.json"),
                }),
            ),
            None,
        )
        .expect("hooked missing results");
        assert_eq!(pdf_haystack(&baseline_path), pdf_haystack(&hooked_path));
    }

    fn write_executable(path: &Path, body: &str) {
        // Shared fork-safe scratch-then-copy writer (bead `bob-cli-5l`).
        crate::native::test_stub::write_executable_stub(path, body);
    }

    const TALL_WIDTH_PT: f64 = 514.5;
    const TALL_HEIGHT_PT: f64 = 714.75;
    const TALL_FLOW: &str = "flowchart TB\n  A --> B\n  B --> C\n";

    fn tall_heading_source() -> String {
        format!(
            "# Tall Diagrams\n\nA [model](#data-model-and-ownership) opens the exercise.\n\n### Data model and ownership\n\n```mermaid\n{TALL_FLOW}```\n\nCaption paragraph that follows the diagram and stays with it.\n"
        )
    }

    fn tall_heading_opt_out_source() -> String {
        format!(
            "---\nbob-return-links: false\n---\n\n# Tall Diagrams\n\nA [model](#data-model-and-ownership) opens the exercise.\n\n### Data model and ownership\n\n```mermaid\n{TALL_FLOW}```\n\nCaption paragraph that follows the diagram and stays with it.\n"
        )
    }

    fn render_tall_pdf(
        temp: &TempDir,
        source_text: &str,
        name: &str,
    ) -> (PathBuf, CreatePlan) {
        let source = temp.path.join(format!("{name}.md"));
        fs::write(&source, source_text).expect("write tall source");
        let pandoc = pandoc_command().expect("pandoc checked above");
        let id = collected_flow_id(
            &pandoc,
            &source,
            &temp.path.join(format!("{name}-collect")),
        );
        let pdf = temp.path.join(format!("{name}-fig.pdf"));
        super::super::diagrams::write_sized_pdf(
            &pdf,
            TALL_WIDTH_PT,
            TALL_HEIGHT_PT,
        );
        let results_path = temp.path.join(format!("{name}-results.json"));
        let mut diagrams = std::collections::BTreeMap::new();
        diagrams.insert(
            id,
            super::super::diagrams::DiagramOutcome::Pdf {
                pdf: pdf.display().to_string(),
            },
        );
        super::super::diagrams::write_results(
            &results_path,
            &super::super::diagrams::DiagramResults {
                diagrams,
                fallback_error: None,
            },
        )
        .expect("write tall results");
        let swap = temp.path.join(format!("{name}-diagrams.lua"));
        fs::write(&swap, super::super::diagrams::SWAP_FILTER)
            .expect("write swap");
        let plan = mermaid_plan(temp, &source);
        let render_path = render_temp_path(&plan.target).expect("render path");
        let filters = filters_with_optional_diagrams(
            &temp.path,
            Some(super::super::diagrams::DiagramFilter {
                filter: swap,
                results: results_path,
            }),
        );
        render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
            .expect("render tall PDF");
        (render_path, plan)
    }

    fn page_text(pdf: &Path, page: u32) -> String {
        let output = Command::new("pdftotext")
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

    fn page_count(pdf: &Path) -> u32 {
        let document = lopdf::Document::load(pdf).expect("load rendered PDF");
        document.get_pages().len() as u32
    }

    #[test]
    fn code_catalog_preserves_source_and_maps_rendered_pages() {
        if skip_pandoc_xelatex("code catalog render") {
            return;
        }
        let temp = TempDir::new("code-catalog-render");
        let source = temp.path.join("catalog.md");
        let tab = "\t";
        let long_lines = (0..110)
            .map(|line| format!("row-{line:03}"))
            .collect::<Vec<_>>()
            .join("\n");
        let wrapped_line =
            format!("BEGIN_WRAPPED {} END_WRAPPED", unique_tokens("wrap", 600));
        let markdown = format!(
            r##"# Catalog

Inline code keeps its source tab: `left{tab}right`.

## Build

```makefile
ROOT{tab}= value  
{tab}echo{tab}done
Unicode café🙂
```

> - nested item
>
>   ```rust
>   {tab}fn nested() {{}}
>   ```

>   ```mermaid
>   flowchart LR
>     A{tab}--> B
>   ```

## Plain

    untagged{tab}value

````markdown
```sh
echo fenced
```
````

## Long

```text
BEGIN_LONG_BLOCK
{long_lines}
END_LONG_BLOCK
```

## Wrapped

```
{wrapped_line}
```
"##
        );
        fs::write(&source, "# The source changes after planning\n")
            .expect("write original source");
        let mut plan = mermaid_plan(&temp, &source);
        plan.title = "Catalog".to_string();
        plan.source_markdown = Some(markdown.clone());
        let frozen = freeze_markdown_source(&plan, &temp.path)
            .expect("freeze planned bytes");
        assert_eq!(
            fs::read_to_string(&frozen).expect("read frozen source"),
            markdown
        );
        fs::write(&source, "# Changed on disk\n").expect("change source");

        let pandoc = pandoc_command().expect("pandoc checked above");
        let collected = super::super::diagrams::collect(
            &pandoc,
            &frozen,
            super::super::diagrams::DiagramReader::Inferred,
            &temp.path.join("collect"),
        )
        .expect("collect Mermaid source");
        assert_eq!(collected.len(), 1, "one Mermaid block: {collected:?}");
        let mermaid_text = collected[0]
            .mermaid_text()
            .expect("Mermaid collect records source text");
        assert!(
            mermaid_text.contains("A --> B"),
            "collector expands tabs at the same stop: {mermaid_text:?}"
        );
        let (layout_default, prose_words) = default_table_settings();
        let filters =
            write_render_filters(&temp.path, &layout_default, prose_words)
                .expect("write filters");
        let catalog_filter = fs::read_to_string(&filters.code_catalog)
            .expect("read catalog filter");
        let prelude = super::super::code_catalog::TAB_EXPANSION_PRELUDE;
        assert!(catalog_filter.starts_with(prelude));
        let collector_filter =
            fs::read_to_string(temp.path.join("collect/diagrams-collect.lua"))
                .expect("read collector filter");
        assert!(collector_filter.starts_with(prelude));

        let inline_ast = Command::new(&pandoc)
            .arg(&frozen)
            .arg("--preserve-tabs")
            .arg("-t")
            .arg("json")
            .arg("--lua-filter")
            .arg(&filters.code_catalog)
            .output()
            .expect("run inline-code AST pass");
        assert!(inline_ast.status.success(), "{inline_ast:?}");
        fn collect_inline_code(
            value: &serde_json::Value,
            out: &mut Vec<String>,
        ) {
            match value {
                serde_json::Value::Array(values) => {
                    for value in values {
                        collect_inline_code(value, out);
                    }
                }
                serde_json::Value::Object(object) => {
                    if object.get("t").and_then(serde_json::Value::as_str)
                        == Some("Code")
                        && let Some(text) = object
                            .get("c")
                            .and_then(serde_json::Value::as_array)
                            .and_then(|content| content.get(1))
                            .and_then(serde_json::Value::as_str)
                    {
                        out.push(text.to_string());
                    }
                    for value in object.values() {
                        collect_inline_code(value, out);
                    }
                }
                _ => {}
            }
        }
        let ast: serde_json::Value = serde_json::from_slice(&inline_ast.stdout)
            .expect("parse inline-code AST");
        let mut inline_code = Vec::new();
        collect_inline_code(&ast, &mut inline_code);
        assert!(
            inline_code.contains(&"left    right".to_string()),
            "inline code expands to four-column stops: {inline_code:?}"
        );

        let render_path = temp.path.join("catalog.pdf");
        let reports = render_temp_pdf_from(
            &pandoc,
            &plan,
            &render_path,
            &filters,
            None,
            Some(&frozen),
            None,
        )
        .expect("render frozen catalog");
        let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
            &reports.code_catalog
        else {
            panic!("render should produce a code catalog: {reports:?}");
        };
        assert_eq!(catalog.version, 1);
        assert_eq!(catalog.blocks.len(), 7, "all nested and plain blocks");
        assert_eq!(catalog.blocks[0].kind, "code");
        assert_eq!(catalog.blocks[0].lang.as_deref(), Some("makefile"));
        assert_eq!(
            catalog.blocks[0].text,
            format!("ROOT{tab}= value  \n{tab}echo{tab}done\nUnicode café🙂")
        );
        assert_eq!(catalog.blocks[1].text, format!("{tab}fn nested() {{}}"));
        assert_eq!(catalog.blocks[2].kind, "mermaid");
        assert!(catalog.blocks[2].text.contains("A\t--> B"));
        assert_eq!(catalog.blocks[3].text, format!("untagged{tab}value"));
        assert!(catalog.blocks[3].classes.is_empty());
        assert_eq!(catalog.blocks[3].lang, None);
        assert_eq!(catalog.blocks[4].text, "```sh\necho fenced\n```");
        assert_eq!(
            catalog.blocks[5].text,
            format!("BEGIN_LONG_BLOCK\n{long_lines}\nEND_LONG_BLOCK")
        );
        // The render labels this block `text`; the catalog must not.
        assert_eq!(catalog.blocks[6].text, wrapped_line);
        assert!(catalog.blocks[6].classes.is_empty());
        assert_eq!(catalog.blocks[6].lang, None);
        assert!(catalog.blocks[0].attrs.is_empty());
        assert_eq!(
            catalog.blocks[0].section.as_ref().map(|section| (
                section.title.as_str(),
                section.number.as_deref()
            )),
            Some(("Build", Some("1")))
        );
        assert_eq!(
            catalog.blocks[3].section.as_ref().map(|section| (
                section.title.as_str(),
                section.number.as_deref()
            )),
            Some(("Plain", Some("2")))
        );

        let pages = page_count(&render_path);
        let page_with = |needle: &str| {
            (1..=pages)
                .find(|page| page_text(&render_path, *page).contains(needle))
                .unwrap_or_else(|| panic!("missing {needle:?} in rendered PDF"))
        };
        for (index, first_line) in [
            "ROOT",
            "fn nested()",
            "flowchart LR",
            "untagged",
            "echo fenced",
            "BEGIN_LONG_BLOCK",
            "BEGIN_WRAPPED",
        ]
        .into_iter()
        .enumerate()
        {
            let block = &catalog.blocks[index];
            let found = page_with(first_line);
            let start = block.page.expect("catalog start page");
            let end = block.page_end.unwrap_or(start);
            // Start dest can sit on the previous page when the listing
            // breaks at a boundary; visible text stays in [page, page_end].
            assert!(
                (start..=end).contains(&found),
                "block {index} {first_line:?} on page {found}, catalog {start}-{end}"
            );
            assert_eq!(block.page_source.as_deref(), Some("anchor"));
        }
        let last_page = page_with("END_LONG_BLOCK");
        assert_eq!(catalog.blocks[5].page_end, Some(last_page));
        assert!(
            catalog.blocks[5].page_end > catalog.blocks[5].page,
            "long block spans pages: {:?}",
            catalog.blocks[5]
        );
        assert_eq!(
            catalog.blocks[6].page_end,
            Some(page_with("END_WRAPPED")),
            "one wrapped source line maps to its last page"
        );
        assert!(
            catalog.blocks[6].page_end > catalog.blocks[6].page,
            "one wrapped source line spans pages: {:?}",
            catalog.blocks[6]
        );
    }

    /// The generic route's text area: letter paper less its 0.85in margins.
    const GENERIC_TEXT_AREA: TextArea = TextArea {
        left: GENERIC_MARGIN_IN * PT_PER_IN,
        right: LETTER_WIDTH_PT - GENERIC_MARGIN_IN * PT_PER_IN,
        top: GENERIC_MARGIN_IN * PT_PER_IN,
        bottom: LETTER_HEIGHT_PT - GENERIC_MARGIN_IN * PT_PER_IN,
    };

    /// `count` space-separated tokens that each occur once in a document.
    fn unique_tokens(prefix: &str, count: usize) -> String {
        (0..count)
            .map(|index| format!("{prefix}{index:04}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// `count` lines, each a token that occurs once in a document.
    fn unique_lines(prefix: &str, count: usize) -> String {
        unique_tokens(prefix, count).replace(' ', "\n")
    }

    fn render_code_blocks(temp: &TempDir, markdown: &str) -> PathBuf {
        let source = temp.path.join("code.md");
        fs::write(&source, markdown).expect("write source");
        let mut plan = mermaid_plan(temp, &source);
        plan.title = "Code".to_string();
        let filters = filters_with_optional_diagrams(&temp.path, None);
        let render_path = temp.path.join("code.pdf");
        render_temp_pdf_from(
            &pandoc_command().expect("pandoc checked by caller"),
            &plan,
            &render_path,
            &filters,
            None,
            None,
            None,
        )
        .expect("render code blocks");
        render_path
    }

    #[test]
    fn code_blocks_stay_inside_the_page_edges() {
        if skip_pandoc_xelatex("code block page edges") {
            return;
        }
        let temp = TempDir::new("code-page-edges");
        // Taller than a page at about 80 columns by 50 rows.
        let tall_line = unique_tokens("tall", 600);
        // XeTeX crashes on one word this long when it is typeset whole.
        let long_token = unique_tokens("k", 300).replace(' ', "");
        assert_eq!(long_token.len(), 1500);
        let json = format!(
            "{{\"ids\":[{}]}}",
            unique_tokens("id", 60)
                .split(' ')
                .map(|id| format!("\"{id}\""))
                .collect::<Vec<_>>()
                .join(",")
        );
        let unlabelled = unique_tokens("bare", 40);
        let indented = unique_tokens("dent", 40);
        let markdown = format!(
            "# Code\n\n```text\n{tall_line}\n```\n\n```sh\n{long_token}\n```\n\n```json\n{json}\n```\n\n```\n{unlabelled}\n```\n\nProse.\n\n    {indented}\n\nEnd.\n"
        );
        let pdf = render_code_blocks(&temp, &markdown);
        assert_code_inside_text_area(
            &pdf,
            GENERIC_TEXT_AREA,
            &[
                ("line taller than a page", &tall_line),
                ("1,500-character token", &long_token),
                ("JSON one-liner", &json),
                ("unlabelled fence", &unlabelled),
                ("indented block", &indented),
            ],
        );
        // A space wins over a break inside a token that fits on a row.
        let printed: std::collections::BTreeSet<String> =
            (1..=page_count(&pdf))
                .flat_map(|page| bbox_words(&pdf, page))
                .map(|word| word.text)
                .collect();
        for token in tall_line.split(' ') {
            assert!(printed.contains(token), "{token} was split across rows");
        }
    }

    #[test]
    fn code_blocks_inside_containers_stay_inside_the_text_area() {
        if skip_pandoc_xelatex("code block containers") {
            return;
        }
        let temp = TempDir::new("code-containers");
        let callout = unique_lines("call", 120);
        let listed = unique_tokens("item", 60);
        let cell = unique_tokens("c", 24).replace(' ', "");
        let footnote = unique_tokens("foot", 40);
        let markdown = format!(
            "# Containers\n\n\
             > [!note] Long fence\n>\n> ```text\n> {}\n> ```\n\n\
             - A list item.\n\n  ```sh\n  {listed}\n  ```\n\n\
             ::: {{.bob-grid}}\n\n\
             +--------+{dashes}+\n\
             | Step   | {command:<130} |\n\
             +========+{equals}+\n\
             | Run    | {open:<130} |\n\
             |        | {cell:<130} |\n\
             |        | {close:<130} |\n\
             +--------+{dashes}+\n\n\
             :::\n\n\
             Body text.[^code]\n\n\
             [^code]: A note.\n\n    ```text\n    {footnote}\n    ```\n",
            callout.replace('\n', "\n> "),
            dashes = "-".repeat(132),
            equals = "=".repeat(132),
            command = "Command",
            open = "```sh",
            close = "```",
        );
        let pdf = render_code_blocks(&temp, &markdown);
        assert_code_inside_text_area(
            &pdf,
            GENERIC_TEXT_AREA,
            &[
                ("120-line fence in a callout", &callout),
                ("long line in a list item", &listed),
                ("fence in a table cell", &cell),
                ("fence in a footnote", &footnote),
            ],
        );
    }

    fn link_annotation_uris(pdf: &Path) -> Vec<(u32, String)> {
        let document =
            lopdf::Document::load(pdf).expect("load rendered PDF for links");
        let mut out = Vec::new();
        let pages = document.get_pages();
        let mut ordered: Vec<(u32, lopdf::ObjectId)> =
            pages.into_iter().collect();
        ordered.sort_by_key(|(number, _)| *number);
        for (number, id) in ordered {
            let annots = document
                .get_object(id)
                .ok()
                .and_then(|object| match object {
                    lopdf::Object::Dictionary(dict) => {
                        dict.get(b"Annots").ok().cloned()
                    }
                    _ => None,
                })
                .and_then(|object| match object {
                    lopdf::Object::Reference(id) => {
                        document.get_object(id).ok().cloned()
                    }
                    other => Some(other),
                });
            let lopdf::Object::Array(items) =
                annots.unwrap_or(lopdf::Object::Null)
            else {
                continue;
            };
            for item in items {
                let object = match item {
                    lopdf::Object::Reference(id) => document
                        .get_object(id)
                        .ok()
                        .cloned()
                        .unwrap_or(lopdf::Object::Null),
                    other => other,
                };
                let lopdf::Object::Dictionary(dict) = object else {
                    continue;
                };
                let subtype = dict
                    .get(b"Subtype")
                    .ok()
                    .and_then(|object| match object {
                        lopdf::Object::Name(name) => {
                            String::from_utf8_lossy(name).into_owned().into()
                        }
                        _ => None,
                    })
                    .unwrap_or_default();
                if subtype != "Link" {
                    continue;
                }
                let action =
                    dict.get(b"A").ok().and_then(|object| match object {
                        lopdf::Object::Reference(id) => {
                            document.get_object(*id).ok().cloned()
                        }
                        other => Some(other.clone()),
                    });
                let lopdf::Object::Dictionary(action) =
                    action.unwrap_or(lopdf::Object::Null)
                else {
                    continue;
                };
                let is_uri = action
                    .get(b"S")
                    .ok()
                    .is_some_and(|object| {
                        matches!(object, lopdf::Object::Name(name) if name.as_slice() == b"URI")
                    });
                if !is_uri {
                    continue;
                }
                let uri =
                    action.get(b"URI").ok().and_then(|object| match object {
                        lopdf::Object::String(bytes, _) => {
                            String::from_utf8(bytes.clone()).ok()
                        }
                        lopdf::Object::Reference(id) => document
                            .get_object(*id)
                            .ok()
                            .and_then(|object| match object {
                                lopdf::Object::String(bytes, _) => {
                                    String::from_utf8(bytes.clone()).ok()
                                }
                                _ => None,
                            }),
                        _ => None,
                    });
                if let Some(uri) = uri {
                    out.push((number, uri));
                }
            }
        }
        out
    }

    fn percent_decode(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let bytes = text.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'%'
                && index + 2 < bytes.len()
                && let Ok(hex) =
                    std::str::from_utf8(&bytes[index + 1..index + 3])
                && let Ok(byte) = u8::from_str_radix(hex, 16)
            {
                out.push(byte as char);
                index += 3;
            } else {
                out.push(bytes[index] as char);
                index += 1;
            }
        }
        out
    }

    #[test]
    fn link_catalog_records_uris_with_anchor_pages() {
        if skip_pandoc_xelatex("link catalog render") {
            return;
        }
        let temp = TempDir::new("link-catalog-render");
        let blank_src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/native/highlights_ref/diagrams_blank.pdf");
        let blank = temp.path.join("blank.pdf");
        fs::copy(&blank_src, &blank).expect("stage local image");
        let source = temp.path.join("links.md");
        fs::write(&source, "# placeholder\n").expect("write source");
        let markdown = r##"# Links with [head link](https://example.com/inhead)

See [written](https://example.com/a) and [ref-style][myref] and
[titled](https://example.com/t "My Title") and <https://example.com/auto>
and <me@example.com> and bare https://example.com/bare?q=1).

[myref]: https://example.com/refstyle

[internal](#links-with-head-link) and [rel](sources/gem.md) stay out.

[![badge alt](blank.pdf)](https://example.com/target) is a linked image.

- nested list [list link](https://example.com/list)
- second item repeats https://example.com/a

> blockquote [quote link](https://example.com/quote) here

| Head [head cell](https://example.com/headcell) | Other |
|---|---|
| [body cell](https://example.com/bodycell) | text |

Footnote ref[^1] and [after](https://example.com/after).

[^1]: Footnote with [foot link](https://example.com/foot).

## Build

Body [special](<https://example.com/a%20b?x=1&y=2#frag~tilde(paren)>) here.

```rust
fn main() {}
```
"##
        .to_string();
        fs::write(&source, "# Changed on disk\n").expect("change source");
        let mut plan = mermaid_plan(&temp, &source);
        plan.title = "Links".to_string();
        plan.source_markdown = Some(markdown.clone());
        let frozen = temp.path.join("frozen").join("links.md");
        fs::create_dir_all(frozen.parent().expect("frozen parent"))
            .expect("frozen dir");
        fs::write(&frozen, &markdown).expect("write frozen links");
        // Stage the local image beside the frozen source so the
        // linked-image figure resolves without network access.
        fs::copy(
            &blank_src,
            frozen.parent().expect("frozen parent").join("blank.pdf"),
        )
        .expect("stage frozen image");

        let pandoc = pandoc_command().expect("pandoc checked above");
        let (layout_default, prose_words) = default_table_settings();
        let mut filters =
            write_render_filters(&temp.path, &layout_default, prose_words)
                .expect("write filters");
        let diagram_pass = super::super::diagrams::prepare(
            Some(pandoc.as_os_str()),
            super::super::diagrams::DiagramSource::Path(&frozen),
            super::super::diagrams::DiagramRoute {
                reader: super::super::diagrams::DiagramReader::Inferred,
                text_width_pt: GENERIC_DIAGRAM_TEXT_WIDTH_PT,
                text_height_pt: GENERIC_DIAGRAM_TEXT_HEIGHT_PT,
            },
            &temp.path.join("diagrams"),
            None,
        );
        filters.diagrams = diagram_pass.filter.clone();
        let render_path = temp.path.join("links.pdf");
        let reports = render_temp_pdf_from(
            &pandoc,
            &plan,
            &render_path,
            &filters,
            None,
            Some(&frozen),
            None,
        )
        .expect("render links catalog");
        let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
            &reports.code_catalog
        else {
            panic!("render should produce a link catalog: {reports:?}");
        };
        assert_eq!(catalog.version, 1);
        // Code blocks keep working when links are recorded.
        assert_eq!(catalog.blocks.len(), 1);
        assert_eq!(catalog.blocks[0].lang.as_deref(), Some("rust"));
        assert_eq!(catalog.blocks[0].page_source.as_deref(), Some("anchor"));
        let links = catalog.links.as_deref().expect("links recorded");
        // inhead, written, ref-style, titled, autolink, email, bare, linked
        // image, list, repeat, quote, head cell, body cell, foot, after,
        // special = 16 recorded; internal, relative stay out.
        assert_eq!(links.len(), 16, "recorded links: {links:?}");
        let by_url = |url: &str| {
            links
                .iter()
                .filter(|link| link.url == url)
                .collect::<Vec<_>>()
        };
        assert!(by_url("#links-with-head-link").is_empty());
        assert!(by_url("sources/gem.md").is_empty());
        assert_eq!(by_url("https://example.com/a").len(), 2, "repeats stay");
        let bare = by_url("https://example.com/bare?q=1");
        assert_eq!(bare.len(), 1, "bare URL excludes trailing punctuation");
        assert!(bare[0].autolink);
        let auto = by_url("https://example.com/auto");
        assert_eq!(auto.len(), 1);
        assert!(auto[0].autolink);
        let email = by_url("mailto:me@example.com");
        assert_eq!(email.len(), 1);
        assert!(email[0].autolink);
        assert_eq!(email[0].text, "me@example.com");
        let written = by_url("https://example.com/a");
        assert!(!written[0].autolink);
        assert_eq!(written[0].text, "written");
        assert_eq!(written[0].title, None);
        let titled = by_url("https://example.com/t");
        assert_eq!(titled.len(), 1);
        assert_eq!(titled[0].title.as_deref(), Some("My Title"));
        let target = by_url("https://example.com/target");
        assert_eq!(target.len(), 1, "linked image recorded");
        assert_eq!(target[0].text, "badge alt");
        // Moving arguments record a null page with no anchor.
        for url in
            ["https://example.com/inhead", "https://example.com/headcell"]
        {
            let found = by_url(url);
            assert_eq!(found.len(), 1, "{url}");
            assert_eq!(found[0].page, None, "{url}");
            assert_eq!(found[0].page_source, None, "{url}");
        }
        // Footnote links count at their reference position.
        let foot_index = links
            .iter()
            .position(|link| link.url == "https://example.com/foot")
            .expect("foot");
        let after_index = links
            .iter()
            .position(|link| link.url == "https://example.com/after")
            .expect("after");
        assert!(foot_index < after_index, "footnote at reference position");
        // Sections follow the nearest preceding heading.
        let body = by_url("https://example.com/bodycell");
        assert_eq!(body.len(), 1);
        assert_eq!(
            body[0]
                .section
                .as_ref()
                .map(|section| section.title.as_str()),
            Some("Links with head link")
        );
        let special =
            by_url("https://example.com/a%20b?x=1&y=2#frag~tilde(paren)");
        assert_eq!(special.len(), 1, "special characters preserved");
        // Every anchored page matches the page where pdftotext finds text.
        let pages = page_count(&render_path);
        let annotations = link_annotation_uris(&render_path);
        assert!(!annotations.is_empty(), "PDF carries link annotations");
        for link in links.iter().filter(|link| link.page.is_some()) {
            assert_eq!(link.page_source.as_deref(), Some("anchor"));
            let page = link.page.expect("anchored page");
            let uris: Vec<&str> = annotations
                .iter()
                .filter(|(number, _)| *number == page)
                .map(|(_, uri)| uri.as_str())
                .collect();
            let matches = uris.iter().any(|uri| {
                **uri == link.url
                    || percent_decode(uri) == percent_decode(&link.url)
            });
            assert!(
                matches,
                "link {} {} has clickable annotation on page {page}: {uris:?}",
                link.n, link.url
            );
            if link.url != "https://example.com/target" {
                let needle =
                    link.text.split_whitespace().next().unwrap_or(&link.text);
                let found = (1..=pages).find(|number| {
                    page_text(&render_path, *number).contains(needle)
                });
                assert_eq!(found, Some(page), "link {} {}", link.n, link.url);
            }
        }
    }

    #[test]
    fn markdown_agent_credit_keeps_page_catalog_positions_and_clean_titles() {
        if skip_pandoc_xelatex("Markdown agent credit") {
            return;
        }
        let temp = TempDir::new("markdown-agent-credit");
        let url =
            "https://example.com/agents/Lead_Name+X?q=1%2F2&mode=on#fragment";
        let name = format!("Lead_Name+{}", "x".repeat(54));
        assert_eq!(name.len(), 64);
        let producer = crate::native::agent_producer::AgentProducer::validate(
            &name,
            Some(url),
        )
        .expect("validate producer fixture");
        let title = "A Carefully Wrapped Markdown Report Title for the Synthesis Agent Credit Layout Fixture";
        let filler = (0..110)
            .map(|index| {
                format!(
                    "Paragraph {index:03} keeps this body long enough to move the later citation onto a later PDF page."
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let markdown = format!(
            "Opening [citation]({url}) and [jump](#ending).\n\n{filler}\n\n## Ending\n\nLate body marker [citation]({url}).\n"
        );
        let (rendered, reports) = render_agent_pdf(
            &temp,
            "linked-credit",
            &markdown,
            title,
            Some(producer.clone()),
            true,
        );
        let super::super::return_links::ReportOutcome::Report(return_report) =
            reports.return_links
        else {
            panic!("return-link report missing: {:?}", reports.return_links);
        };
        assert_eq!(return_report.paired, 1, "return links remain enabled");
        let last_body_page = (1..=page_count(&rendered))
            .find(|page| {
                page_text(&rendered, *page).contains("Late body marker")
            })
            .expect("late body citation page");
        assert!(
            last_body_page >= 4,
            "body citation is on page {last_body_page}"
        );
        let page_one = page_text(&rendered, 1);
        assert!(page_one.contains("Lead_Name+"), "credit text: {page_one}");
        assert!(page_one.contains('…'), "64-character name is middle-elided");
        assert!(
            page_one.contains("Markdown") && page_one.contains("Fixture"),
            "wrapped title stays on page one: {page_one}"
        );
        let page_one_words = bbox_words(&rendered, 1);
        let name_words: Vec<&BboxWord> = page_one_words
            .iter()
            .filter(|word| {
                word.text.contains("Lead_Name") || word.text.contains('…')
            })
            .collect();
        assert!(
            !name_words.is_empty(),
            "agent name has text bounds: {page_one_words:?}"
        );
        assert!(
            name_words
                .iter()
                .all(|word| word.x_min >= 40.0 && word.x_max <= 572.0),
            "credit text stays within the page: {name_words:?}"
        );

        let scratch =
            super::super::workdir::ScratchDir::create("agent-credit-test")
                .expect("create stamping scratch");
        let mut extras = Vec::new();
        super::super::push_producer_extras(&mut extras, Some(&producer));
        let marker = compose_marker(
            "ready",
            "obsidian_ref",
            title,
            Some("credit"),
            &extras,
        )
        .expect("compose producer marker");
        let (stamped, stamped_pages) = pdf_target_mod::stamp_pdf_to_scratch(
            &rendered,
            &scratch,
            &marker,
            &PdfInfo {
                title: Some(title.to_string()),
                author: None,
            },
        )
        .expect("stamp generated credit PDF");
        assert_eq!(stamped_pages as u32, page_count(&rendered));
        let (credit_page, credit_uri, rect) = agent_credit_annotation(&stamped)
            .expect("tagged agent link after stamp");
        assert_eq!(credit_page, 1);
        assert_eq!(credit_uri, url);
        assert!(
            rect[0] >= 40.0 && rect[2] <= 572.0,
            "credit link bounds: {rect:?}"
        );
        assert!(
            rect[0] < rect[2] && rect[1] < rect[3],
            "nonempty link bounds: {rect:?}"
        );

        let stamped_document =
            lopdf::Document::load(&stamped).expect("load stamped PDF");
        let info = stamped_document
            .trailer
            .get(b"Info")
            .ok()
            .and_then(|value| resolve_pdf_object(&stamped_document, value))
            .and_then(|value| match value {
                lopdf::Object::Dictionary(info) => {
                    info.get(b"Title").ok().cloned()
                }
                _ => None,
            })
            .and_then(|value| resolve_pdf_object(&stamped_document, &value))
            .and_then(|value| lopdf::decode_text_string(&value).ok())
            .expect("PDF Info title");
        assert_eq!(info, title, "credit does not alter the PDF Info title");
        assert!(
            outline_titles(&stamped_document)
                .iter()
                .all(|bookmark| !bookmark.contains("Lead_Name")),
            "credit is not a bookmark: {:?}",
            outline_titles(&stamped_document)
        );

        let late_page = (1..=page_count(&stamped))
            .find(|page| {
                page_text(&stamped, *page).contains("Late body marker")
            })
            .expect("stamped late citation page");
        let mut links =
            vec!["Opening citation".to_string(), "Late citation".to_string()]
                .into_iter()
                .enumerate()
                .map(|(index, text)| super::super::code_catalog::CatalogLink {
                    n: index as u32 + 1,
                    url: url.to_string(),
                    text,
                    title: None,
                    autolink: false,
                    context: None,
                    section: None,
                    page: None,
                    page_source: None,
                })
                .collect::<Vec<_>>();
        assert_eq!(
            super::super::pdf_links::annotate_catalog_links(
                &mut links,
                &stamped,
                Some(url),
            )
            .expect("catalog authored links"),
            (2, 2)
        );
        assert_eq!(links[0].page, Some(1));
        assert_eq!(links[1].page, Some(late_page));
        assert!(links[1].page.unwrap_or_default() >= 4);

        let disabled =
            "---\nbob-return-links: false\n---\n\n[jump](#ending)\n\n## Ending\n\n".to_string();
        let (name_only, disabled_reports) = render_agent_pdf(
            &temp,
            "name-only-credit",
            &disabled,
            "Name Only",
            Some(
                crate::native::agent_producer::AgentProducer::validate(
                    "Name_Only+1",
                    None,
                )
                .expect("name-only producer"),
            ),
            true,
        );
        let super::super::return_links::ReportOutcome::Report(disabled_report) =
            disabled_reports.return_links
        else {
            panic!("disabled return-link report missing");
        };
        assert!(!disabled_report.enabled);
        assert_eq!(disabled_report.paired, 0);
        assert!(page_text(&name_only, 1).contains("Name_Only+1"));
        assert!(agent_credit_annotation(&name_only).is_none());
        assert!(link_annotation_uris(&name_only).is_empty());

        let plain = "A report with no agent credit.\n";
        let (without_agent, _) = render_agent_pdf(
            &temp,
            "no-agent-credit",
            plain,
            "No Agent",
            None,
            true,
        );
        let (baseline, _) = render_agent_pdf(
            &temp,
            "no-credit-control",
            plain,
            "No Agent",
            None,
            false,
        );
        assert_eq!(
            pdf_haystack(&without_agent),
            pdf_haystack(&baseline),
            "unattributed rendering remains unchanged"
        );
        assert!(agent_credit_annotation(&without_agent).is_none());
    }

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
        0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
        0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00,
        0x0A, 0x49, 0x44, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05,
        0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
        0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn git_init(dir: &Path) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["init", "-q"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .status()
            .expect("git init");
        assert!(status.success(), "git init {}", dir.display());
    }

    fn pdf_bytes_contain(pdf: &Path, needle: &str) -> bool {
        let raw = fs::read(pdf).expect("read pdf");
        raw.windows(needle.len())
            .any(|window| window == needle.as_bytes())
    }

    #[test]
    fn local_links_incident_fixture_rewrites_vault_and_unlinks_dead() {
        if skip_pandoc_xelatex("local links incident") {
            return;
        }
        let temp = TempDir::new("local-links-incident");
        git_init(&temp.path);
        let vault = temp.path.join("vault");
        let src = temp.path.join("src");
        fs::create_dir_all(&src).expect("src");
        let notes = vault.join("notes");
        fs::create_dir_all(notes.join("subdir")).expect("notes");
        fs::create_dir_all(src.join("subdir")).expect("src subdir");
        fs::write(notes.join("photo.png"), TINY_PNG).expect("photo");
        fs::write(notes.join("chart.png"), TINY_PNG).expect("chart");
        fs::write(
            notes.join("diagram.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n",
        )
        .expect("svg");
        fs::write(notes.join("sibling.md"), "# Sibling\n").expect("sibling");
        fs::write(vault.join("other.md"), "# Other\n").expect("other");
        fs::write(src.join("extra.md"), "# Extra\n\n![pic](pic.png)\n")
            .expect("extra");
        fs::write(src.join("pic.png"), TINY_PNG).expect("pic");
        fs::write(src.join("weekly.md"), "# Weekly notes\n\nBody.\n")
            .expect("weekly source");
        fs::write(src.join(".hidden.md"), "# Hidden\n").expect("hidden");
        fs::create_dir_all(vault.join("ref/chat")).expect("ref dir");
        fs::write(
            vault.join("ref/chat/weekly.md"),
            "---\ntype: \"[[ref]]\"\nid: weekly\nref_type: chat\ntitle: Weekly notes\n---\n# Weekly notes\n",
        )
        .expect("ref note");
        let markdown = "\
# Local links

See [photo](../vault/notes/photo.png) and [chart](../vault/notes/chart.png) and [diagram](../vault/notes/diagram.svg)
and [sibling](../vault/notes/sibling.md). Also [other](../vault/other.md#Heading).

Visit [site](https://example.com/x?q=1#frag) and jump [here](#local-links).

Autolink create.rs:12 and path src/x.rs:12.

A [folder](subdir) and a [missing](gone.md) file.

See [extra](extra.md) and [weekly](weekly.md) and [hidden](.hidden.md).
";
        let source = src.join("doc.md");
        fs::write(&source, markdown).expect("source");
        let frozen = temp.path.join("frozen").join("doc.md");
        fs::create_dir_all(frozen.parent().expect("frozen parent"))
            .expect("frozen dir");
        fs::write(&frozen, markdown).expect("frozen");
        for name in ["extra.md", "pic.png", "weekly.md"] {
            fs::copy(src.join(name), frozen.parent().unwrap().join(name))
                .expect("stage frozen sibling");
        }
        fs::create_dir_all(frozen.parent().unwrap().join("subdir"))
            .expect("frozen subdir");

        let pandoc = pandoc_command().expect("pandoc checked above");
        let pass = super::super::local_links::prepare_with_carry(
            Some(pandoc.as_os_str()),
            &frozen,
            &source,
            markdown,
            &vault,
            &temp.path.join("scratch"),
            Some(("chat", "doc", markdown.as_bytes())),
            false,
        );
        assert!(
            !pass.unrecorded,
            "collect must succeed: {:?}",
            pass.warnings()
        );
        let vault_name = vault.file_name().unwrap().to_str().unwrap();
        let sibling_uri = super::super::note_snapshot::obsidian_uri(
            vault_name,
            "notes/sibling.md",
        );
        let photo_uri = super::super::note_snapshot::obsidian_uri(
            vault_name,
            "notes/photo.png",
        );
        let other_uri = super::super::note_snapshot::obsidian_uri_with_fragment(
            vault_name,
            "other.md",
            Some(&super::super::note_snapshot::LinkFragment::Heading(
                "Heading".to_string(),
            )),
        );
        let hash12 =
            super::super::source_store::hash12_for(markdown.as_bytes());
        let extra_rel =
            format!("_generated/ref-files/chat/doc--{hash12}/src/extra.md");
        let extra_uri =
            super::super::note_snapshot::obsidian_uri(vault_name, &extra_rel);
        let weekly_uri = "obsidian://bob-ref?id=weekly";
        assert!(
            pass.files.iter().any(|file| {
                file.target == "../vault/notes/sibling.md"
                    && file.uri.as_deref() == Some(sibling_uri.as_str())
            }),
            "sibling vault record: {:?}",
            pass.files
        );
        assert!(
            pass.files.iter().any(|file| {
                file.target == "../vault/notes/photo.png"
                    && file.uri.as_deref() == Some(photo_uri.as_str())
            }),
            "photo vault record: {:?}",
            pass.files
        );
        assert!(
            pass.files.iter().any(|file| {
                file.target == "../vault/other.md#Heading"
                    && file.uri.as_deref() == Some(other_uri.as_str())
            }),
            "other vault record: {:?}",
            pass.files
        );
        assert!(
            pass.files.iter().any(|file| {
                file.target == "gone.md"
                    && file.reason.as_deref() == Some("missing")
            }),
            "missing: {:?}",
            pass.files
        );
        assert!(
            pass.files.iter().any(|file| {
                file.target == "subdir"
                    && file.reason.as_deref() == Some("directory")
            }),
            "directory: {:?}",
            pass.files
        );
        assert!(
            pass.files.iter().any(|file| {
                file.target == "extra.md"
                    && file.kind == super::super::local_links::FileKind::Carried
                    && file.uri.as_deref() == Some(extra_uri.as_str())
            }),
            "carried extra.md: {:?}",
            pass.files
        );
        assert!(
            pass.files.iter().any(|file| {
                file.target == "weekly.md"
                    && file.kind
                        == super::super::local_links::FileKind::Reference
                    && file.uri.as_deref() == Some(weekly_uri)
            }),
            "weekly reference: {:?}",
            pass.files
        );
        assert!(
            pass.files.iter().any(|file| {
                file.target == ".hidden.md"
                    && file.reason.as_deref() == Some("hidden path")
            }),
            "hidden path: {:?}",
            pass.files
        );
        let line = pass.files_line().expect("files line");
        assert!(line.contains("in vault"), "{line}");
        assert!(line.contains("unlinked"), "{line}");
        assert!(line.contains("carried"), "{line}");
        assert!(line.contains("reference"), "{line}");
        assert!(
            pass.warnings().iter().any(|warning| {
                warning.contains("gone.md") && warning.contains("(missing)")
            }),
            "stderr missing warning: {:?}",
            pass.warnings()
        );
        assert!(
            pass.warnings().iter().any(|warning| {
                warning.contains("subdir") && warning.contains("(directory)")
            }),
            "stderr directory warning: {:?}",
            pass.warnings()
        );
        assert!(
            pass.warnings().iter().any(|warning| {
                warning.contains(".hidden.md")
                    && warning.contains("(hidden path)")
            }),
            "stderr hidden-path warning: {:?}",
            pass.warnings()
        );

        let mut plan = mermaid_plan(&temp, &source);
        plan.title = "Local links".to_string();
        plan.source_markdown = Some(markdown.to_string());
        let (layout_default, prose_words) = default_table_settings();
        let mut filters =
            write_render_filters(&temp.path, &layout_default, prose_words)
                .expect("write filters");
        filters.local_links = pass.filter.clone();
        let render_path = temp.path.join("local-links.pdf");
        let reports = render_temp_pdf_from(
            &pandoc,
            &plan,
            &render_path,
            &filters,
            None,
            Some(&frozen),
            Some(&vault),
        )
        .expect("render local-links PDF");
        let carry_rel: Vec<PathBuf> = pass
            .filter
            .as_ref()
            .map(|filter| filter.carry_rel_paths.clone())
            .unwrap_or_default();
        // Post-render gate: no dead annotations survive, and positive
        // counts prove flattening every link cannot pass.
        {
            let gate_ctx = super::super::link_gate::GateContext::for_render(
                &vault, &carry_rel,
            );
            let stats = super::super::link_gate::assert_gate_clean(
                &render_path,
                &gate_ctx,
                7,
            );
            assert!(stats.obsidian_open >= 5, "vault links kept: {:?}", stats);
            assert!(stats.ok_uri >= 1, "https kept: {:?}", stats);
            assert!(stats.bob_ref >= 1, "bob-ref kept: {:?}", stats);
        }

        let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
            &reports.code_catalog
        else {
            panic!("catalog: {:?}", reports.code_catalog);
        };
        let urls: Vec<&str> = catalog
            .links
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|link| link.url.as_str())
            .collect();
        assert!(
            urls.contains(&"https://example.com/x?q=1#frag"),
            "https kept: {urls:?}"
        );
        assert!(
            urls.iter().any(|url| *url == sibling_uri),
            "catalog sibling uri: {urls:?}"
        );
        assert!(
            urls.iter().any(|url| *url == extra_uri),
            "catalog carried uri: {urls:?}"
        );
        assert!(urls.contains(&weekly_uri), "catalog bob-ref uri: {urls:?}");
        assert!(
            urls.iter()
                .all(|url| { url.contains("://") || url.starts_with('#') }),
            "no scheme-less catalog urls: {urls:?}"
        );

        let annotations = link_annotation_uris(&render_path);
        let annot_uris: Vec<&str> =
            annotations.iter().map(|(_, uri)| uri.as_str()).collect();
        assert!(
            annot_uris.contains(&"https://example.com/x?q=1#frag"),
            "https annotation: {annot_uris:?}"
        );
        assert!(
            annot_uris.iter().any(|uri| *uri == sibling_uri),
            "sibling annotation: {annot_uris:?}"
        );
        assert!(
            annot_uris.iter().any(|uri| *uri == extra_uri),
            "carried annotation: {annot_uris:?}"
        );
        assert!(
            annot_uris.contains(&weekly_uri),
            "bob-ref annotation: {annot_uris:?}"
        );
        assert!(
            annot_uris
                .iter()
                .all(|uri| { uri.contains("://") || uri.starts_with('#') }),
            "no scheme-less /URI: {annot_uris:?}"
        );
        assert!(!pdf_bytes_contain(&render_path, "/GoToR"), "no /GoToR");
        assert!(!pdf_bytes_contain(&render_path, "/Launch"), "no /Launch");
        let text = pdf_haystack(&render_path);
        assert!(text.contains("missing"), "dead link text: {text}");
        assert!(text.contains("folder"), "directory link text: {text}");
        assert!(
            text.contains("create.rs:12"),
            "bare file:line still visible: {text}"
        );

        let super::super::return_links::ReportOutcome::Report(report) =
            &reports.return_links
        else {
            panic!("return links: {:?}", reports.return_links);
        };
        assert_eq!(report.paired, 1, "{report:?}");

        let pdf_sha =
            super::super::io::sha256_file(&render_path).expect("hash pdf");
        let stored = super::super::source_store::write_store(
            &vault,
            super::super::source_store::StoreWriteParams {
                ref_type: "chat",
                stem: "doc",
                source_bytes: markdown.as_bytes(),
                route: "markdown",
                origin: source.display().to_string(),
                source_note: None,
                source_note_sha256: None,
                source_note_options: None,
                pdf_rel: "lib/chat/doc.pdf".to_string(),
                pdf_sha256: pdf_sha,
                catalog: &reports.code_catalog,
                verified: None,
                audible_snapshot: None,
                video_snapshot: None,
                files: super::catalog_files(&pass),
                source_repo: pass.source_repo.clone(),
            },
        )
        .expect("persist source store");
        let saved = fs::read(vault.join(&stored.pointer)).expect("source.md");
        assert_eq!(saved, markdown.as_bytes(), "source.md matches input");
        let catalog_path = vault
            .join(&stored.pointer)
            .parent()
            .expect("store dir")
            .join("code.json");
        let catalog_raw =
            fs::read_to_string(&catalog_path).expect("read code.json");
        let on_disk: super::super::source_store::StoredCatalog =
            serde_json::from_str(&catalog_raw).expect("parse code.json");
        let disk_urls: Vec<&str> = on_disk
            .links
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|link| link.url.as_str())
            .collect();
        assert!(
            disk_urls.iter().any(|url| *url == extra_uri),
            "{disk_urls:?}"
        );
        assert!(disk_urls.contains(&weekly_uri), "{disk_urls:?}");
        let disk_files = on_disk.files.as_deref().unwrap_or(&[]);
        for target in [
            "../vault/notes/sibling.md",
            "extra.md",
            "weekly.md",
            "gone.md",
            "subdir",
            ".hidden.md",
        ] {
            assert!(
                disk_files.iter().any(|file| file.target == target),
                "code.json files[] records {target}: {disk_files:?}"
            );
        }
        assert!(
            disk_files.iter().any(|file| {
                file.target == ".hidden.md"
                    && file.reason.as_deref() == Some("hidden path")
            }),
            "hidden path persisted: {disk_files:?}"
        );
    }

    #[test]
    fn local_links_hostile_fixture_rejects_escapes() {
        if skip_pandoc_xelatex("local links hostile") {
            return;
        }
        let temp = TempDir::new("local-links-hostile");
        let vault = temp.path.join("vault");
        let notes = vault.join("notes");
        fs::create_dir_all(notes.join("sub")).expect("notes");
        git_init(&vault);
        fs::write(notes.join("a.md"), "# A\n").expect("a");
        fs::write(notes.join("sub/a.md"), "# Nested A\n").expect("nested");
        fs::write(notes.join("café.md"), "# Cafe\n").expect("utf8");
        fs::write(notes.join("hello.md"), "# Hello\n").expect("hello");
        fs::write(notes.join("extra.md"), "# Extra\n").expect("extra");
        let outside = temp.path.join("secret.md");
        fs::write(&outside, "secret\n").expect("outside");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, notes.join("escape.md"))
            .expect("symlink");
        let wrap_label = "This deliberately long extra link label wraps across several PDF lines so every annotation region still opens the same extra.md vault target after the hostile wrap and the gate keeps all of those matching regions";
        let markdown = format!(
            "\
---
bob-return-links: false
---

# Hostile

[dup](a.md) and [nested](sub/a.md) and [cafe](caf%C3%A9.md)
and [encoded](foo%2Fbar.md) and [escape](escape.md) and
[{wrap_label}](extra.md).
"
        );
        let source = notes.join("doc.md");
        fs::write(&source, &markdown).expect("source");
        let frozen = temp.path.join("frozen").join("doc.md");
        fs::create_dir_all(frozen.parent().expect("parent"))
            .expect("frozen dir");
        fs::write(&frozen, &markdown).expect("frozen");
        let pandoc = pandoc_command().expect("pandoc");
        let pass = super::super::local_links::prepare(
            Some(pandoc.as_os_str()),
            &frozen,
            &source,
            &markdown,
            &vault,
            &temp.path.join("scratch"),
        );
        assert!(
            pass.files.iter().any(|file| {
                file.target == "foo%2Fbar.md"
                    && file.reason.as_deref()
                        == Some("outside the source repository")
            }),
            "encoded separator: {:?}",
            pass.files
        );
        #[cfg(unix)]
        assert!(
            pass.files.iter().any(|file| {
                file.target == "escape.md"
                    && file.reason.as_deref()
                        == Some("outside the source repository")
            }),
            "symlink escape: {:?}",
            pass.files
        );
        assert!(
            pass.files.iter().any(|file| {
                file.target == "caf%C3%A9.md"
                    && file.kind == super::super::local_links::FileKind::Vault
            }),
            "utf8: {:?}",
            pass.files
        );
        let mut plan = mermaid_plan(&temp, &source);
        plan.title = "Hostile".to_string();
        plan.source_markdown = Some(markdown.to_string());
        let (layout_default, prose_words) = default_table_settings();
        let mut filters =
            write_render_filters(&temp.path, &layout_default, prose_words)
                .expect("filters");
        filters.local_links = pass.filter.clone();
        let render_path = temp.path.join("hostile.pdf");
        let reports = render_temp_pdf_from(
            &pandoc,
            &plan,
            &render_path,
            &filters,
            None,
            Some(&frozen),
            Some(&vault),
        )
        .expect("render hostile");
        {
            let gate_ctx =
                super::super::link_gate::GateContext::for_vault(&vault);
            let stats = super::super::link_gate::assert_gate_clean(
                &render_path,
                &gate_ctx,
                4,
            );
            assert!(
                stats.obsidian_open >= 3,
                "hostile vault links kept: {:?}",
                stats
            );
        }
        assert!(!pdf_bytes_contain(&render_path, "/Launch"), "no /Launch");
        assert!(!pdf_bytes_contain(&render_path, "/GoToR"), "no /GoToR");
        let annotations = link_annotation_uris(&render_path);
        let vault_name = vault.file_name().unwrap().to_str().unwrap();
        let extra_uri = super::super::note_snapshot::obsidian_uri(
            vault_name,
            "notes/extra.md",
        );
        let extra_hits = annotations
            .iter()
            .filter(|(_, uri)| uri == extra_uri.as_str())
            .count();
        assert!(
            extra_hits >= 2,
            "wrapped extra.md spans multiple annotations: {extra_hits} {annotations:?}"
        );
        for (_, uri) in &annotations {
            assert!(
                uri.contains("://") || uri.starts_with('#'),
                "scheme-less uri {uri}"
            );
            assert!(
                !uri.contains("secret"),
                "escaped target must not land: {uri}"
            );
        }
        let _ = reports;
    }

    fn is_body_empty(text: &str) -> bool {
        let kept: String = text
            .split_whitespace()
            .filter(|token| !token.chars().all(|c| c.is_ascii_digit()))
            .collect::<Vec<_>>()
            .join(" ");
        kept.trim().is_empty()
    }

    fn find_word<'a>(words: &'a [BboxWord], needle: &str) -> &'a BboxWord {
        words
            .iter()
            .find(|word| word.text == needle)
            .unwrap_or_else(|| panic!("word {needle} missing: {words:?}"))
    }

    #[test]
    fn tall_diagram_shares_page_with_heading_and_stays_in_margin() {
        if skip_pandoc_xelatex("tall diagram fit") {
            return;
        }
        let temp = TempDir::new("tall-fit");
        let (render_path, _) =
            render_tall_pdf(&temp, &tall_heading_source(), "tall");
        let pages = page_count(&render_path);
        assert!(pages >= 2, "fixture must span pages: {pages}");
        for page in 1..=pages {
            let text = page_text(&render_path, page);
            assert!(
                !is_body_empty(&text),
                "page {page} must not be body-empty: {text:?}"
            );
        }
        let mut heading_page = 0;
        let mut pill_page = 0;
        let mut top_page = 0;
        let mut bottom_page = 0;
        for page in 1..=pages {
            let text = page_text(&render_path, page);
            if text.contains("Data model") {
                heading_page = page;
            }
            if text.contains('↩') && pill_page == 0 {
                pill_page = page;
            }
            if text.contains("diagramtop") {
                top_page = page;
            }
            if text.contains("diagrambottom") {
                bottom_page = page;
            }
        }
        assert_ne!(heading_page, 0, "heading must render");
        assert_ne!(pill_page, 0, "return pill must render");
        assert_ne!(top_page, 0, "diagramtop must render");
        assert_ne!(bottom_page, 0, "diagrambottom must render");
        assert_eq!(heading_page, pill_page, "heading and pill share a page");
        assert_eq!(
            heading_page, top_page,
            "heading and diagram top share a page"
        );
        assert_eq!(
            heading_page, bottom_page,
            "heading and diagram bottom share a page"
        );
        let words = bbox_words(&render_path, heading_page);
        let top = find_word(&words, "diagramtop");
        let bottom = find_word(&words, "diagrambottom");
        let margin_line = LETTER_HEIGHT_PT - GENERIC_MARGIN_IN * PT_PER_IN;
        assert!(
            bottom.y_max <= margin_line + 1.0,
            "diagrambottom above the margin line ({}): yMax={}",
            margin_line,
            bottom.y_max
        );
        let rendered_gap = (top.y_min - bottom.y_min).abs();
        let fixture_gap = TALL_HEIGHT_PT - 25.0;
        let expected = fixture_gap
            * super::super::diagrams::FIT_HEIGHT_BUDGET
            * GENERIC_DIAGRAM_TEXT_HEIGHT_PT
            / TALL_HEIGHT_PT;
        assert!(
            (rendered_gap - expected).abs() < 8.0,
            "diagram scaled to the budget: rendered {rendered_gap} vs expected {expected}"
        );
    }

    #[test]
    fn tall_diagram_opt_out_shares_page_without_pills() {
        if skip_pandoc_xelatex("tall diagram opt-out") {
            return;
        }
        let temp = TempDir::new("tall-opt-out");
        let (render_path, _) = render_tall_pdf(
            &temp,
            &tall_heading_opt_out_source(),
            "tall-opt-out",
        );
        let pages = page_count(&render_path);
        for page in 1..=pages {
            let text = page_text(&render_path, page);
            assert!(
                !is_body_empty(&text),
                "page {page} must not be body-empty: {text:?}"
            );
        }
        let mut heading_page = 0;
        let mut top_page = 0;
        let mut bottom_page = 0;
        for page in 1..=pages {
            let text = page_text(&render_path, page);
            if text.contains("Data model") {
                heading_page = page;
            }
            if text.contains("diagramtop") {
                top_page = page;
            }
            if text.contains("diagrambottom") {
                bottom_page = page;
            }
        }
        assert_ne!(heading_page, 0, "heading must render");
        assert_ne!(top_page, 0, "diagramtop must render");
        assert_ne!(bottom_page, 0, "diagrambottom must render");
        assert_eq!(
            heading_page, top_page,
            "heading and diagram top share a page"
        );
        assert_eq!(
            heading_page, bottom_page,
            "heading and diagram bottom share a page"
        );
        let words = bbox_words(&render_path, heading_page);
        let bottom = find_word(&words, "diagrambottom");
        let margin_line = LETTER_HEIGHT_PT - GENERIC_MARGIN_IN * PT_PER_IN;
        assert!(
            bottom.y_max <= margin_line + 1.0,
            "diagrambottom above the margin line ({}): yMax={}",
            margin_line,
            bottom.y_max
        );
    }

    #[test]
    fn tall_anchored_figure_div_shares_page_and_keeps_destinations() {
        if skip_pandoc_xelatex("tall figure div") {
            return;
        }
        let temp = TempDir::new("tall-div");
        let mut source = String::from(
            "# Figure Exercise\n\n[go to figure](#figure-tall) and [again](#figure-tall) open the exercise.\n\n",
        );
        for i in 0..8 {
            source.push_str(&format!(
                "Filler paragraph {i} pads the exercise so the anchored figure starts low on a page and page labels vary across the render.\n\n"
            ));
        }
        source.push_str(&format!(
            "<div id=\"figure-tall\">\n\n```mermaid\n{TALL_FLOW}```\n\nFigure caption inside the anchored div.\n\n</div>\n"
        ));
        let source_path = temp.path.join("div.md");
        fs::write(&source_path, &source).expect("write div source");
        let pandoc = pandoc_command().expect("pandoc checked above");
        let id = collected_flow_id(
            &pandoc,
            &source_path,
            &temp.path.join("div-collect"),
        );
        let pdf = temp.path.join("div-fig.pdf");
        super::super::diagrams::write_sized_pdf(
            &pdf,
            TALL_WIDTH_PT,
            TALL_HEIGHT_PT,
        );
        let results_path = temp.path.join("div-results.json");
        let mut diagrams = std::collections::BTreeMap::new();
        diagrams.insert(
            id,
            super::super::diagrams::DiagramOutcome::Pdf {
                pdf: pdf.display().to_string(),
            },
        );
        super::super::diagrams::write_results(
            &results_path,
            &super::super::diagrams::DiagramResults {
                diagrams,
                fallback_error: None,
            },
        )
        .expect("write div results");
        let swap = temp.path.join("div-diagrams.lua");
        fs::write(&swap, super::super::diagrams::SWAP_FILTER)
            .expect("write swap");
        let plan = mermaid_plan(&temp, &source_path);
        let render_path = render_temp_path(&plan.target).expect("render path");
        let filters = filters_with_optional_diagrams(
            &temp.path,
            Some(super::super::diagrams::DiagramFilter {
                filter: swap,
                results: results_path,
            }),
        );
        let outcome =
            render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
                .expect("render div PDF");
        let super::super::return_links::ReportOutcome::Report(report) =
            &outcome.return_links
        else {
            panic!("div render must write a return-link report: {outcome:?}");
        };
        assert!(report.paired >= 2, "two div links pair: {report:?}");
        let document =
            lopdf::Document::load(&render_path).expect("load div PDF");
        let dests = named_dest_pages(&document);
        for name in goto_dest_names(&document) {
            if let Some(target) = name.strip_prefix(&report.prefix) {
                assert!(
                    dests.contains_key(&name),
                    "return link {target} resolves to a named destination"
                );
            }
        }
        let pages = page_count(&render_path);
        for page in 1..=pages {
            let text = page_text(&render_path, page);
            assert!(
                !is_body_empty(&text),
                "page {page} must not be body-empty: {text:?}"
            );
        }
        let mut pill_page = 0;
        let mut top_page = 0;
        for page in 1..=pages {
            let text = page_text(&render_path, page);
            if text.contains('↩') && pill_page == 0 {
                pill_page = page;
            }
            if text.contains("diagramtop") {
                top_page = page;
            }
        }
        assert_ne!(pill_page, 0, "div pills must render");
        assert_ne!(top_page, 0, "diagramtop must render");
        assert_eq!(pill_page, top_page, "pills and diagramtop share a page");
        let words = bbox_words(&render_path, top_page);
        let bottom = find_word(&words, "diagrambottom");
        let margin_line = LETTER_HEIGHT_PT - GENERIC_MARGIN_IN * PT_PER_IN;
        assert!(
            bottom.y_max <= margin_line + 1.0,
            "diagrambottom above the margin line ({}): yMax={}",
            margin_line,
            bottom.y_max
        );
    }

    #[test]
    fn short_diagram_prints_at_natural_size() {
        if skip_pandoc_xelatex("short diagram natural") {
            return;
        }
        let temp = TempDir::new("short-natural");
        let source = temp.path.join("doc.md");
        fs::write(&source, mermaid_markdown()).expect("write source");
        let pandoc = pandoc_command().expect("pandoc checked above");
        let id =
            collected_flow_id(&pandoc, &source, &temp.path.join("collect"));
        let pdf = temp.path.join("fig.pdf");
        super::super::diagrams::write_one_page_pdf(&pdf);
        let fixture_words = bbox_words(&pdf, 1);
        let fixture = find_word(&fixture_words, "diagram");
        let fixture_height = fixture.y_max - fixture.y_min;
        let results_path = temp.path.join("results.json");
        let mut diagrams = std::collections::BTreeMap::new();
        diagrams.insert(
            id,
            super::super::diagrams::DiagramOutcome::Pdf {
                pdf: pdf.display().to_string(),
            },
        );
        super::super::diagrams::write_results(
            &results_path,
            &super::super::diagrams::DiagramResults {
                diagrams,
                fallback_error: None,
            },
        )
        .expect("write results");
        let swap = temp.path.join("diagrams.lua");
        fs::write(&swap, super::super::diagrams::SWAP_FILTER)
            .expect("write swap");
        let plan = mermaid_plan(&temp, &source);
        let render_path = render_temp_path(&plan.target).expect("render path");
        let filters = filters_with_optional_diagrams(
            &temp.path,
            Some(super::super::diagrams::DiagramFilter {
                filter: swap,
                results: results_path,
            }),
        );
        render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
            .expect("render short PDF");
        let pages = page_count(&render_path);
        let mut found = None;
        for page in 1..=pages {
            let words = bbox_words(&render_path, page);
            if let Some(word) = words.iter().find(|w| w.text == "diagram") {
                found = Some(word.clone());
                break;
            }
        }
        let rendered = found.expect("diagram label must render");
        let rendered_height = rendered.y_max - rendered.y_min;
        assert!(
            (rendered_height - fixture_height).abs() < 2.0,
            "short diagram not scaled: rendered {rendered_height} vs natural {fixture_height}"
        );
    }

    #[cfg(unix)]
    fn render_svg_guard_case(name: &str, has_sibling: bool) {
        const PNG: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00,
            0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
            0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE,
            0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
            0x38, 0xD3, 0xD1, 0x01, 0x00, 0x04, 0x00, 0x01, 0xDD, 0x34, 0xAF,
            0x0D, 0xFB, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
            0x42, 0x60, 0x82,
        ];
        if skip_pandoc_xelatex(name) {
            return;
        }
        let temp = TempDir::new(name);
        let source = temp.path.join("doc.md");
        fs::write(
            &source,
            "# SVG image\n\n![Figure caption](figure.svg){width=40%}\n",
        )
        .expect("write source");
        if has_sibling {
            fs::write(temp.path.join("figure.png"), PNG)
                .expect("write sibling PNG");
        }
        let pandoc = pandoc_command().expect("pandoc checked above");
        let pandoc = pandoc_without_rsvg_convert(&temp, &pandoc);
        let plan = mermaid_plan(&temp, &source);
        let render_path = temp.path.join("render.pdf");
        let filters = filters_with_optional_diagrams(&temp.path, None);
        let reports = render_temp_pdf_from(
            pandoc.as_os_str(),
            &plan,
            &render_path,
            &filters,
            None,
            None,
            None,
        )
        .expect("SVG guard must keep the PDF render successful without rsvg-convert");
        assert!(render_path.is_file(), "PDF was not written");
        assert!(page_count(&render_path) > 0, "PDF has no pages");
        let super::super::image_guard::ReportOutcome::Report(report) =
            reports.image_guard
        else {
            panic!("image guard must write a report: {reports:?}");
        };
        assert_eq!(report.images.len(), 1);
        if has_sibling {
            assert_eq!(report.images[0].outcome, "sibling");
            assert_eq!(report.images[0].replacement, "figure.png");
        } else {
            assert_eq!(report.images[0].outcome, "placeholder");
            assert!(pdf_haystack(&render_path).contains("Image not printable"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn svg_with_sibling_png_renders_when_rsvg_convert_is_hidden() {
        render_svg_guard_case("svg-sibling-no-rsvg", true);
    }

    #[cfg(unix)]
    #[test]
    fn svg_without_sibling_renders_placeholder_when_rsvg_convert_is_hidden() {
        render_svg_guard_case("svg-placeholder-no-rsvg", false);
    }

    #[test]
    fn table_layout_filter_runs_first_on_generic_route() {
        let temp = TempDir::new("diagrams-generic-first");
        let calls = temp.path.join("calls.log");
        let fake_pandoc = temp.path.join("fake-pandoc");
        write_executable(
            &fake_pandoc,
            &format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"PANDOC-ARG:$a\" >> \"{}\"; done\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do if [ \"$prev\" = \"-o\" ]; then out=\"$a\"; fi; prev=\"$a\"; done\nprintf '%%PDF-1.4\\n%%EOF\\n' > \"$out\"\nexit 0\n",
                calls.display()
            ),
        );
        let source = temp.path.join("doc.md");
        fs::write(&source, mermaid_markdown()).expect("write source");
        let plan = mermaid_plan(&temp, &source);
        let render_path = temp.path.join("render.pdf");
        let swap = temp.path.join("diagrams.lua");
        fs::write(&swap, "-- swap").expect("write swap");
        let results = temp.path.join("results.json");
        fs::write(&results, "{}").expect("write results");
        let filters = filters_with_optional_diagrams(
            &temp.path,
            Some(super::super::diagrams::DiagramFilter {
                filter: swap,
                results,
            }),
        );
        render_temp_pdf_from(
            fake_pandoc.as_os_str(),
            &plan,
            &render_path,
            &filters,
            None,
            None,
            None,
        )
        .expect("fake render");
        let log = fs::read_to_string(&calls).expect("calls log");
        let tables = log.find("table-layout.lua").expect("table-layout filter");
        let catalog = log.find("code-catalog.lua").expect("catalog filter");
        let diagrams = log.find("diagrams.lua").expect("diagrams filter");
        let image_guard = log.find("image-guard.lua").expect("image guard");
        let cb = log.find("code-break.lua").expect("code-break");
        let rl = log.find("return-links.lua").expect("return-links");
        assert!(
            tables < catalog
                && catalog < diagrams
                && diagrams < image_guard
                && image_guard < cb
                && cb < rl,
            "table-layout filter first: {log}"
        );
        assert!(
            log.contains("bob-diagrams-results="),
            "results metadata: {log}"
        );
        // `code_blocks.tex` uses `framed`, which the callout header loads.
        let callout_header = log
            .find("% Shared callout renderer")
            .expect("callout header");
        let code_header = log
            .find("% bob ref create: page-safe code blocks")
            .expect("code-block header");
        assert!(callout_header < code_header, "header order: {log}");
    }

    const TABLE_PROSE_CELL: &str =
        "one two three four five six seven eight nine ten eleven twelve";

    fn table_fixture_markdown() -> String {
        format!(
            "# Tables\n\n\
             A [return](#tables) target stays.\n\n\
             | Name | Notes |\n\
             |---|---|\n\
             | Harbor | {TABLE_PROSE_CELL} with a [return](#tables) link |\n\
             | Crane | {TABLE_PROSE_CELL} with a [site](https://example.com/crane) link |\n\n\
             | A | B |\n\
             |---|---|\n\
             | 1 | 2 |\n\
             | 3 | 4 |\n"
        )
    }

    struct TableLatexRun {
        latex: String,
        report: super::super::table_layout::Report,
    }

    fn render_table_fixture_latex(
        test_name: &str,
        markdown: &str,
    ) -> Option<TableLatexRun> {
        let pandoc = pandoc_command()?;
        let temp = TempDir::new(test_name);
        let (layout_default, prose_words) = default_table_settings();
        let filters =
            write_render_filters(&temp.path, &layout_default, prose_words)
                .expect("write filters");
        let source = temp.path.join("doc.md");
        fs::write(&source, markdown).expect("write source");
        let output = Command::new(&pandoc)
            .arg(&source)
            .arg("-f")
            .arg(super::super::code_catalog::MARKDOWN_PANDOC_READER)
            .arg("-t")
            .arg("latex")
            .arg("--lua-filter")
            .arg(&filters.table_layout)
            .arg("--lua-filter")
            .arg(&filters.code_catalog)
            .arg("--lua-filter")
            .arg(&filters.code_break)
            .arg("--lua-filter")
            .arg(&filters.return_links)
            .arg("--lua-filter")
            .arg(&filters.code_catalog_report_filter)
            .arg("--metadata")
            .arg("title=Tables")
            .arg("--metadata")
            .arg(format!(
                "{}={}",
                super::super::return_links::REPORT_METADATA_KEY,
                filters.report.display()
            ))
            .arg("--metadata")
            .arg(format!(
                "{}={}",
                super::super::code_catalog::REPORT_METADATA_KEY,
                filters.code_catalog_report.display()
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
                super::super::table_layout::REPORT_METADATA_KEY,
                filters.table_layout_report.display()
            ))
            .output()
            .expect("run pandoc");
        assert!(
            output.status.success(),
            "pandoc failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let latex = String::from_utf8_lossy(&output.stdout).into_owned();
        let super::super::table_layout::ReportOutcome::Report(report) =
            super::super::table_layout::read_report(
                &filters.table_layout_report,
            )
        else {
            panic!("chain must write a table-layout report");
        };
        Some(TableLatexRun { latex, report })
    }

    #[test]
    fn table_layout_chain_records_prose_table_and_keeps_return_pills() {
        let Some(run) = render_table_fixture_latex(
            "table-latex",
            &table_fixture_markdown(),
        ) else {
            eprintln!("skipping table latex test: pandoc is required");
            return;
        };
        assert!(
            run.latex.contains("BobTableRecords"),
            "prose table becomes records: {}",
            run.latex
        );
        assert_eq!(
            run.latex.matches("\\begin{longtable}").count(),
            1,
            "only the data table stays a longtable"
        );
        assert!(
            run.latex.contains("\\BobBacklinks"),
            "the # link target keeps its return-pill row"
        );
        assert!(
            run.latex.contains("\\BobReturnAnchor{bob:ret:"),
            "the # link in the prose cell keeps its return anchor"
        );
        assert!(
            RETURN_TAG_GLYPHS
                .chars()
                .any(|glyph| run.latex.contains(glyph)),
            "the # link in the prose cell keeps its raised tag"
        );
        assert_eq!(run.report.tables, 2);
        assert_eq!(run.report.records, 1);
        assert_eq!(run.report.grids, 1);
        assert_eq!(
            super::super::table_layout::tables_line(&run.report),
            Some("tables: 1 record · 1 grid".to_string())
        );
    }

    #[test]
    fn table_layout_chain_honors_frontmatter_grid_override() {
        if pandoc_command().is_none() {
            eprintln!("skipping table override test: pandoc is required");
            return;
        }
        let markdown = format!(
            "---\nbob-tables: grid\n---\n\n{}",
            table_fixture_markdown()
        );
        let Some(run) = render_table_fixture_latex("table-override", &markdown)
        else {
            eprintln!("skipping table override test: pandoc is required");
            return;
        };
        assert!(
            !run.latex.contains("BobTableRecords"),
            "frontmatter grid keeps the prose table a grid"
        );
        assert_eq!(
            run.latex.matches("\\begin{longtable}").count(),
            2,
            "both tables stay longtables"
        );
        assert_eq!(run.report.records, 0);
        assert_eq!(run.report.grids, 2);
        assert_eq!(
            super::super::table_layout::tables_line(&run.report),
            Some("tables: 0 records · 2 grids".to_string())
        );
    }

    #[test]
    fn table_layout_full_render_keeps_catalog_and_return_contracts() {
        if skip_pandoc_xelatex("table full render") {
            return;
        }
        let temp = TempDir::new("table-full-render");
        let markdown = format!(
            "{}\n```rust\nfn main() {{}}\n```\n",
            table_fixture_markdown()
        );
        let source = temp.path.join("doc.md");
        fs::write(&source, "# Tables\n").expect("write source");
        let mut plan = mermaid_plan(&temp, &source);
        plan.title = "Tables".to_string();
        let frozen = temp.path.join("frozen").join("tables.md");
        fs::create_dir_all(frozen.parent().expect("frozen parent"))
            .expect("frozen dir");
        fs::write(&frozen, &markdown).expect("write frozen tables");
        let pandoc = pandoc_command().expect("pandoc checked above");
        let (layout_default, prose_words) = default_table_settings();
        let filters =
            write_render_filters(&temp.path, &layout_default, prose_words)
                .expect("write filters");
        let render_path = temp.path.join("tables.pdf");
        let reports = render_temp_pdf_from(
            &pandoc,
            &plan,
            &render_path,
            &filters,
            None,
            Some(&frozen),
            None,
        )
        .expect("render tables PDF");
        let super::super::table_layout::ReportOutcome::Report(table_report) =
            &reports.table_layout
        else {
            panic!(
                "render must write a table-layout report: {:?}",
                reports.table_layout
            );
        };
        assert_eq!(table_report.tables, 2);
        assert_eq!(table_report.records, 1);
        assert_eq!(table_report.grids, 1);
        let super::super::return_links::ReportOutcome::Report(link_report) =
            &reports.return_links
        else {
            panic!(
                "render must write a return-link report: {:?}",
                reports.return_links
            );
        };
        assert!(
            link_report.paired >= 1,
            "the # link in the prose cell still pairs: {link_report:?}"
        );
        let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
            &reports.code_catalog
        else {
            panic!("render should produce a link catalog: {reports:?}");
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
        assert_eq!(catalog.blocks.len(), 1);
        assert!(
            catalog.blocks[0].page.is_some(),
            "code block keeps its catalog page"
        );
        let text = pdf_haystack(&render_path);
        assert!(
            text.contains("Harbor"),
            "record lead-in text renders: {text}"
        );
        assert!(
            text.contains("eleven twelve"),
            "prose cell text renders: {text}"
        );
        assert!(
            text.contains('↩'),
            "the # link in the prose cell keeps its return pill: {text}"
        );
    }

    fn callout_gallery_markdown() -> String {
        let mut out = String::from("# Callout gallery\n\n");
        out.push_str("> [!note] Nothing can page you yet\n>\n> Pager duty stays quiet.\n\n");
        out.push_str("> [!tip] Use `bob ref` *now*\n>\n> Body keeps code and emphasis.\n\n");
        out.push_str("> [!warning]\n> - first\n> - second\n\n");
        for kind in [
            "info",
            "todo",
            "abstract",
            "summary",
            "tldr",
            "hint",
            "success",
            "check",
            "done",
            "question",
            "help",
            "faq",
            "attention",
            "danger",
            "error",
            "failure",
            "fail",
            "missing",
            "bug",
            "example",
            "quote",
            "cite",
        ] {
            out.push_str(&format!(
                "> [!{kind}] Kind {kind}\n>\n> Body for {kind}.\n\n"
            ));
        }
        out.push_str("> [!important] Big\n>\n> Purple alert.\n\n");
        out.push_str("> [!caution] Care\n>\n> Red alert.\n\n");
        out.push_str("> [!agent] Custom work\n>\n> Gray box.\n\n");
        out.push_str("> [!note] Outer\n>\n> > [!tip] Inner\n> >\n> > Deep.\n>\n> Out.\n\n");
        out.push_str("> [!note] Banner only\n\n");
        out.push_str("> [!note] With heading\n>\n> # Inside\n>\n> Body after subhead.\n\n");
        out.push_str(
            "> [!example] Code and table\n>\n> ```rust\n> fn main() {}\n> ```\n>\n> | A | B |\n> |---|---|\n> | one | two |\n\n",
        );
        out.push_str(
            "> [!note] With image\n>\n> ![](img_test.png)\n>\n> Body after image.\n\n",
        );
        out.push_str(
            "> [!quote] Footnote box\n>\n> Note with a footnote.[^1]\n>\n> [^1]: Footnote inside a callout.\n\n",
        );
        out.push_str("> [!warning] Long crossing\n>\n");
        for i in 1..=90 {
            out.push_str(&format!("> Filling paragraph {i} keeps the box splitting across pages.\n>\n"));
        }
        out.push_str("> End of the long box.\n\n");
        out.push_str("Plain paragraph after callouts.\n");
        out
    }

    #[test]
    fn callout_full_render_splits_and_keeps_content() {
        if skip_pandoc_xelatex("callout full render") {
            return;
        }
        let temp = TempDir::new("callout-full-render");
        let markdown = callout_gallery_markdown();
        let source = temp.path.join("doc.md");
        fs::write(&source, &markdown).expect("write source");
        // One-pixel PNG for the image-inside-callout case.
        const PIXEL: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0,
            0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73,
            68, 65, 84, 120, 218, 99, 252, 207, 192, 80, 15, 0, 4, 133, 1, 128,
            132, 169, 140, 33, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        fs::write(temp.path.join("img_test.png"), PIXEL).expect("write pixel");
        let mut plan = mermaid_plan(&temp, &source);
        plan.title = "Callouts".to_string();
        plan.source = source.display().to_string();
        plan.source_markdown = Some(markdown.clone());
        let frozen = freeze_markdown_source(&plan, &temp.path.join("scratch"))
            .expect("freeze callout source");
        // Frozen carries the header projection; the plan keeps original bytes.
        let frozen_text =
            fs::read_to_string(&frozen).expect("read frozen callout source");
        assert!(
            frozen_text.contains(">\n> - first"),
            "list body must split off the header: {frozen_text}"
        );
        assert!(
            plan.source_markdown.as_deref() == Some(markdown.as_str()),
            "plan keeps the author's original bytes"
        );
        let pandoc = pandoc_command().expect("pandoc checked above");
        let (layout_default, prose_words) = default_table_settings();
        let filters =
            write_render_filters(&temp.path, &layout_default, prose_words)
                .expect("write filters");
        assert!(
            temp.path.join("callouts.lua").is_file(),
            "generic filters must include the callout pass"
        );
        let render_path = temp.path.join("callouts.pdf");
        let reports = render_temp_pdf_from(
            &pandoc,
            &plan,
            &render_path,
            &filters,
            None,
            Some(&frozen),
            None,
        )
        .expect("render callout PDF");
        let text = pdf_haystack(&render_path);
        if let Ok(dump) = env::var("BOB_CALLOUT_DUMP") {
            let _ = fs::copy(&render_path, dump);
        }
        for needle in [
            "Nothing can page you yet",
            "Pager duty stays quiet",
            "Banner only",
            "Inside",
            "Footnote inside a callout",
            "End of the long box",
            "one",
            "two",
        ] {
            assert!(
                text.contains(needle),
                "callout text renders ({needle}): {text}"
            );
        }
        assert!(!text.contains("[!"), "no callout marker leaks: {text}");
        let pages = lopdf::Document::load(&render_path)
            .map(|doc| doc.get_pages().len())
            .unwrap_or(0);
        assert!(
            pages >= 2,
            "long callout must span two pages (got {pages}): {text}"
        );
        let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
            &reports.code_catalog
        else {
            panic!("render should produce a code catalog: {reports:?}");
        };
        assert!(
            !catalog.blocks.is_empty(),
            "code block inside a callout stays in the catalog"
        );
        assert!(
            catalog.blocks[0].page.is_some(),
            "code block inside a callout keeps its page"
        );
    }
}
