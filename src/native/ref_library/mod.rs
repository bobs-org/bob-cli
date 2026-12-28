//! Read-only reference-library index (phase `index`).
//!
//! [`build_index`] walks `<ref-dir>/**/*.md` once and yields one [`RefRow`]
//! per note: status precedence and derived reading state ([`status`]), stored
//! identity keys ([`identity`]), dates, origin, supersession, diagnostics,
//! and coverage, plus query resolution and title scoring ([`resolve`]). The
//! index never writes; later phases (`find`, `list`, `show`, `doctor`) read
//! these rows.
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, SecondsFormat};

pub(crate) mod attach;
mod blocked_by;
pub(crate) mod cli;
pub(crate) mod code;
mod coverage;
mod facts;
mod find;
mod frontmatter;
mod identity;
pub(crate) mod lineage;
pub(crate) mod links;
pub(crate) mod list;
pub(crate) mod output;
mod parent_chain;
pub(crate) mod recatalog;
mod resolve;
mod row;
pub(crate) mod show;
mod status;
mod store;
pub(crate) mod today;

#[cfg(test)]
mod tests;

pub(crate) use coverage::{
    count_zorg_records, normalize_block_id, zorg_source_files, ZorgCoverage,
};
pub(crate) mod migrate_tasks;
pub(crate) mod migrate_zorg;
// Reserved for the `planner` phase: the shared record-parser API.
#[allow(unused_imports)]
pub(crate) use coverage::{parse_zorg_records, record_is_mirrored, ZorgRecord};
pub(crate) use frontmatter::ParsedFrontmatter;
pub(crate) use identity::{
    classify_query, doi_keys, normalize_doi_query, parse_arxiv_query,
    parse_audible_query, parse_youtube_query, stored_identity, url_query_keys,
    QueryKind,
};
pub(crate) use list::{
    fill_git_dates, filter_list, parse_since_cutoff, row_date, select,
    validate_since, ListSelection, LIST_STATE_ORDER,
};
pub(crate) use resolve::{
    compare_primary, path_matches, resolve_query, MatchKind,
};
pub(crate) use row::{
    bare_parent_name, strip_wikilink_brackets, BookChapterRow, BookChapters,
    BookCurrent, BookView, Coverage, Diagnostic, LibraryCounts, RefIdentity,
    RefRow, RefSnapshot, RefTaskView,
};
pub(crate) use status::decide_status;
pub(crate) use store::saved_source_repo;

use frontmatter::FrontValue;

use crate::native::agent_producer::AgentProducer;
use crate::native::books::{self, BookBundle};
use crate::native::highlights_ref::{
    humanize_stem, parse_managed_region, RegionBlockKind,
};

/// Library locations, resolved like the Highlights config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LibraryConfig {
    pub bob_dir: PathBuf,
    pub ref_dir: PathBuf,
    pub xlib_dir: PathBuf,
}

impl LibraryConfig {
    #[cfg(test)]
    pub(crate) fn for_ref_dir(bob_dir: PathBuf, ref_dir: PathBuf) -> Self {
        Self {
            xlib_dir: bob_dir.join("xlib"),
            bob_dir,
            ref_dir,
        }
    }
}

/// An index build failure (a missing ref dir or an unreadable directory).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LibraryError {
    message: String,
}

impl LibraryError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for LibraryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for LibraryError {}

/// The built index: one row per note plus coverage and library counts.
#[derive(Debug, Clone)]
pub(crate) struct RefIndex {
    pub bob_dir: PathBuf,
    pub rows: Vec<RefRow>,
    pub coverage: Coverage,
    pub counts: LibraryCounts,
    pub ref_tasks: crate::native::ref_tasks::RefTaskIndex,
}

/// Resolve the library directory with the same environment/default policy as
/// `bob ref list`. `bob props` has no `--ref-dir` option, so it uses the
/// configured environment value or the library's default.
pub(crate) fn configured_ref_dir(bob_dir: &Path) -> PathBuf {
    crate::native::highlights_ref::configured_path_from(
        None,
        crate::native::highlights_ref::ENV_REF_DIR,
        "ref",
        bob_dir,
    )
}

/// Whether `path` would be a member of the `bob ref list` note walk.
/// Directory and filename rules are shared with `collect_member_files`.
pub(crate) fn is_library_member_path(ref_dir: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(ref_dir) else {
        return false;
    };
    let components: Vec<_> = relative.components().collect();
    let Some((file, directories)) = components.split_last() else {
        return false;
    };
    let Some(file_name) = file.as_os_str().to_str() else {
        return false;
    };
    if !library_markdown_name(file_name)
        || !std::fs::symlink_metadata(path)
            .is_ok_and(|metadata| metadata.file_type().is_file())
    {
        return false;
    }
    directories.iter().all(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(library_directory_name)
    })
}

impl RefIndex {
    #[cfg(test)]
    pub(crate) fn row_by_path(&self, path: &str) -> Option<&RefRow> {
        self.rows.iter().find(|row| row.path == path)
    }
}

/// Build the read-only index over `<ref-dir>/**/*.md`.
pub(crate) fn build_index(
    config: &LibraryConfig,
) -> Result<RefIndex, LibraryError> {
    log_build_for_tests();
    if !config.ref_dir.is_dir() {
        return Err(LibraryError::new(format!(
            "reference directory not found: {}",
            config.ref_dir.display()
        )));
    }
    let ref_tasks = crate::native::ref_tasks::RefTaskIndex::build_read_only(
        &config.bob_dir,
        &config.ref_dir,
    );
    let mut files = Vec::new();
    let mut skipped = 0usize;
    collect_member_files(&config.ref_dir, &mut files, &mut skipped)?;
    files.sort();
    let (facts, read_errors) = facts::load_note_facts(config, &files)?;
    let mut unread: BTreeMap<String, String> = BTreeMap::new();
    for (path, error) in read_errors {
        let display = strip_forward(&path, &config.bob_dir)
            .or_else(|| strip_forward(&path, &config.ref_dir))
            .unwrap_or_else(|| path.to_string_lossy().replace('\\', "/"));
        unread.insert(display, error.to_string());
    }
    let mut rows = Vec::with_capacity(files.len());
    let mut parent_chains = parent_chain::ParentChains::new(&config.bob_dir);
    for path in &files {
        // Display paths are vault-relative (`ref/papers/x.md`); the
        // under-ref path drives `ref_type` and `origin`.
        let display = strip_forward(path, &config.bob_dir)
            .or_else(|| strip_forward(path, &config.ref_dir))
            .expect("member under ref dir");
        let under_ref =
            strip_forward(path, &config.ref_dir).expect("member under ref dir");
        if let Some(error) = unread.get(&display) {
            let selection =
                crate::native::ref_tasks::RefTaskIndex::build_empty_selection();
            let mut row = build_row(
                &display,
                &under_ref,
                &facts::RefNoteFact::empty(),
                selection,
                None,
            );
            row.diagnostics.push(Diagnostic::new(
                "invalid_yaml",
                format!("could not read note: {error}"),
            ));
            rows.push(row);
            continue;
        }
        let fact = facts
            .get(&display)
            .cloned()
            .unwrap_or_else(facts::RefNoteFact::empty);
        let parent = fact
            .front
            .get_all("parent")
            .iter()
            .find_map(|value| bare_parent_name(value));
        let mut selection =
            ref_tasks.select(&display, &fact.v1_hits, parent.as_deref());
        // The note is v2 when any candidate exists or the body
        // holds the managed embed.
        if fact.has_managed_embed {
            selection.v2 = true;
        }
        let book = book_bundle_for(
            &config.bob_dir,
            &display,
            &under_ref,
            &fact.front,
            &selection,
        );
        let mut row =
            build_row(&display, &under_ref, &fact, selection, book.as_ref());
        row.parent_chain = parent_chains.chain(&display, parent.as_deref());
        rows.push(row);
    }
    lineage::apply_families(&mut rows, &config.bob_dir);
    apply_supersession(&mut rows);
    apply_reference_identity(&mut rows);
    blocked_by::apply_blocked_by(&config.bob_dir, &ref_tasks, &mut rows);
    for row in &mut rows {
        row.diagnostics
            .sort_by(|a, b| (&a.code, &a.detail).cmp(&(&b.code, &b.detail)));
    }
    let counts = library_counts(&rows);
    let coverage = Coverage {
        ref_dir: config
            .ref_dir
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("ref")
            .to_string(),
        notes: rows.len(),
        skipped,
        intake: "not_checked".to_string(),
        scope: Coverage::scope_text(),
        annotations: Coverage::annotations_text(),
        git_dates: None,
    };
    Ok(RefIndex {
        bob_dir: config.bob_dir.clone(),
        rows,
        coverage,
        counts,
        ref_tasks,
    })
}

/// Rows for just these notes, by vault-relative path and read straight from
/// disk. What a row says about its own note, and how these notes form reading
/// families, matches [`build_index`]. What only the rest of the vault knows is
/// left out: its task, its blockers, and other references with its URL.
pub(crate) fn rows_for_notes(
    config: &LibraryConfig,
    paths: &[String],
) -> Vec<RefRow> {
    let mut rows = paths
        .iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|display| {
            let path = config.bob_dir.join(display);
            let under_ref = strip_forward(&path, &config.ref_dir)?;
            let contents = std::fs::read_to_string(&path).ok()?;
            Some(build_row(
                display,
                &under_ref,
                &facts::parse_note_fact(&contents),
                crate::native::ref_tasks::RefTaskIndex::build_empty_selection(),
                None,
            ))
        })
        .collect::<Vec<_>>();
    lineage::apply_families(&mut rows, &config.bob_dir);
    rows
}

/// Append one line per index build to the file `BOB_REF_INDEX_TEST_LOG` names,
/// so CLI tests can hold a command to a number of builds instead of a time.
/// Release builds compile this into a no-op.
fn log_build_for_tests() {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("BOB_REF_INDEX_TEST_LOG") {
        use std::io::Write;
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| file.write_all(b"build\n"));
    }
}

/// Collect member files: `<ref-dir>/**/*.md` minus hidden directories,
/// `*.assets/` directories, and conflict copies.
fn collect_member_files(
    dir: &Path,
    files: &mut Vec<PathBuf>,
    skipped: &mut usize,
) -> Result<(), LibraryError> {
    let entries = std::fs::read_dir(dir).map_err(|error| {
        LibraryError::new(format!("scan {}: {error}", dir.display()))
    })?;
    let mut ordered =
        entries.collect::<Result<Vec<_>, _>>().map_err(|error| {
            LibraryError::new(format!("scan {}: {error}", dir.display()))
        })?;
    ordered.sort_by_key(|entry| entry.file_name());
    for entry in ordered {
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| {
            LibraryError::new(format!("stat {}: {error}", path.display()))
        })?;
        if file_type.is_dir() {
            let name =
                path.file_name().and_then(OsStr::to_str).unwrap_or_default();
            if !library_directory_name(name) {
                *skipped += count_markdown_under(&path);
                continue;
            }
            collect_member_files(&path, files, skipped)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let name = path.file_name().and_then(OsStr::to_str).unwrap_or_default();
        let is_markdown = path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
        if crate::native::ref_tasks::is_conflict_copy_name(name) {
            // Only Markdown conflict copies count as skipped notes;
            // non-Markdown conflict files are not library members.
            if is_markdown {
                *skipped += 1;
            }
            continue;
        }
        if !is_markdown {
            continue;
        }
        files.push(path);
    }
    Ok(())
}

fn library_directory_name(name: &str) -> bool {
    !name.starts_with('.') && !name.ends_with(".assets")
}

fn library_markdown_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("md"))
        && !crate::native::ref_tasks::is_conflict_copy_name(name)
}

fn count_markdown_under(dir: &Path) -> usize {
    let mut count = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            {
                count += 1;
            }
        }
    }
    count
}

/// Forward-slash `path` relative to `base`, or `None` when outside.
pub(super) fn strip_forward(path: &Path, base: &Path) -> Option<String> {
    path.strip_prefix(base)
        .ok()
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
}

/// Load the settled book bundle behind one reference row: the `^prj`
/// reading-task owner must live in another note (the book project) and
/// the note must be a `books` reference. Ambiguous ownership never
/// yields a bundle; the stored status path decides instead.
fn book_bundle_for(
    bob_dir: &Path,
    rel: &str,
    under_ref: &str,
    front: &ParsedFrontmatter,
    selection: &crate::native::ref_tasks::RefTaskSelection,
) -> Option<BookBundle> {
    let located = match &selection.task {
        Some(crate::native::ref_tasks::Selected::V2(located)) => located,
        _ => return None,
    };
    if located.block_id.as_deref() != Some("prj") || located.path == rel {
        return None;
    }
    if selection
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "multiple_open_ref_tasks")
    {
        return None;
    }
    let ref_type = front
        .get_str("ref_type")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| first_dir_under_ref(under_ref));
    if !ref_type.is_some_and(|kind| kind.eq_ignore_ascii_case("books")) {
        return None;
    }
    let stem = rel
        .rsplit('/')
        .next()
        .unwrap_or(rel)
        .strip_suffix(".md")
        .or_else(|| rel.rsplit('/').next().unwrap_or(rel).strip_suffix(".MD"))
        .unwrap_or(rel);
    books::load_book_bundle(
        bob_dir,
        &located.path,
        stem,
        front
            .get_str("source_chapters")
            .map(str::trim)
            .filter(|value| !value.is_empty()),
    )
}

/// Assemble the additive `book` JSON from a settled bundle: chapter
/// totals, the current chapter kicker, and one row per chapter with its
/// stored locator.
fn assemble_book_view(bundle: &BookBundle) -> BookView {
    let route = bundle
        .facts
        .project
        .strip_suffix(".md")
        .or_else(|| bundle.facts.project.strip_suffix(".MD"))
        .unwrap_or(&bundle.facts.project);
    let mut located: BTreeMap<
        &str,
        (Option<books::Locator>, Option<books::Length>),
    > = BTreeMap::new();
    if let Some(outline) = bundle.outline.as_ref() {
        for entry in &outline.entries {
            if let Some(id) = entry.block_id.as_deref() {
                located
                    .insert(id, (entry.locator.clone(), entry.length.clone()));
            }
        }
    }
    let link_for = |block_id: &str| format!("[[{route}#^{block_id}]]");
    let read = bundle
        .facts
        .chapters
        .iter()
        .filter(|chapter| matches!(chapter.mark, 'x' | 'X'))
        .count();
    let skipped = bundle
        .facts
        .chapters
        .iter()
        .filter(|chapter| chapter.mark == '-')
        .count();
    let current =
        books::current_chapter(&bundle.facts).map(|chapter| BookCurrent {
            block_id: chapter.block_id.clone(),
            title: chapter.title.clone(),
            link: link_for(&chapter.block_id),
            status_symbol: chapter.mark,
            status_name: chapter.status_name.clone(),
        });
    let rows = bundle
        .facts
        .chapters
        .iter()
        .map(|chapter| {
            let (locator, length) = located
                .get(chapter.block_id.as_str())
                .cloned()
                .unwrap_or((None, None));
            BookChapterRow {
                block_id: chapter.block_id.clone(),
                title: chapter.title.clone(),
                link: link_for(&chapter.block_id),
                locator,
                length,
                status_symbol: chapter.mark,
                status_name: chapter.status_name.clone(),
            }
        })
        .collect();
    BookView {
        project: bundle.facts.project.clone(),
        chapters: BookChapters {
            total: bundle.facts.chapters.len(),
            read,
            skipped,
            current,
            rows,
        },
    }
}

/// Build one row from vault-relative path, cached note facts, and the
/// ref-task selection for this note.
pub(super) fn build_row(
    rel: &str,
    under_ref: &str,
    fact: &facts::RefNoteFact,
    selection: crate::native::ref_tasks::RefTaskSelection,
    book: Option<&BookBundle>,
) -> RefRow {
    let front = &fact.front;
    let mut diagnostics = Vec::new();
    if let Some(detail) = front.invalid_yaml.clone() {
        diagnostics.push(Diagnostic::new("invalid_yaml", detail));
    }

    let outcome = decide_status(
        &selection.status_hits,
        front,
        book.map(|bundle| &bundle.facts),
    );
    for item in &selection.diagnostics {
        diagnostics.push(Diagnostic::new(item.code, item.detail.clone()));
    }
    diagnostics.extend(outcome.diagnostics.clone());
    let era = if !outcome.has_usable_tracker
        && outcome.status.as_deref() == Some("legacy")
    {
        "legacy"
    } else {
        "modern"
    };

    let file_name = rel.rsplit('/').next().unwrap_or(rel);
    let stem = file_name
        .strip_suffix(".md")
        .or_else(|| file_name.strip_suffix(".MD"))
        .unwrap_or(file_name);
    let title = front
        .get_str("title")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| fact.h1.clone())
        .unwrap_or_else(|| humanize_stem(stem));

    let (ref_type, origin) = reference_type_and_origin(under_ref, front);
    if ref_type.is_none() {
        diagnostics.push(Diagnostic::new(
            "missing_type",
            "no ref_type and no parent directory under ref/".to_string(),
        ));
    }
    let front_parent = front
        .get_all("parent")
        .iter()
        .filter_map(|value| bare_parent_name(value))
        .next();
    // Parent: for a v2 selection with residence, the parent is the
    // residence; otherwise the frontmatter parent.
    let parent = if let Some(residence) = selection.residence.as_deref() {
        Some(residence.to_string())
    } else {
        front_parent.clone()
    };
    // parent_mismatch: a selected v2 task with residence r, and a
    // frontmatter parent missing or not ASCII-case-equal to r.
    if let Some(residence) = selection.residence.as_deref() {
        let matches = front_parent
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(residence));
        if !matches {
            let shown = front_parent.as_deref().unwrap_or("missing");
            let detail = if shown == "missing" {
                format!(
                    "frontmatter parent missing ≠ residence {residence}; bob ref reparent {stem} {residence} repairs the note"
                )
            } else {
                format!(
                    "frontmatter parent {shown} ≠ residence {residence}; bob ref reparent {stem} {residence} repairs the note, bob ref reparent {stem} {shown} moves the task"
                )
            };
            diagnostics.push(Diagnostic::new("parent_mismatch", detail));
        }
    }
    let mut urls = front.get_all("source_url");
    urls.extend(front.get_all("url"));
    // Note-local lineage: read here, resolved into families once every
    // row exists. The family key defaults to the row's own path until
    // `apply_families` connects it.
    let earlier = lineage::parse_earlier(front);
    let stored = stored_identity(&urls);
    for opaque in &stored.opaque {
        diagnostics.push(Diagnostic::new(
            "opaque_url",
            format!("non-public or non-URL value: {opaque}"),
        ));
    }

    diagnostics.extend(fact.region_diagnostics.iter().cloned());

    let (added, added_source, added_at) = added_date(front);
    let producer = reference_producer(front);
    let finished_state =
        matches!(outcome.reading_state, "finished" | "dropped");
    let (finished, finished_source) = if finished_state {
        finished_date(outcome.tracker.as_ref())
    } else {
        (None, None)
    };
    // open_ref_without_task: the note is v2 (a candidate exists or the
    // body holds the managed embed), no candidates and no v1 hits, and
    // the decided status is ready/next/wip. Rule 2 ambiguity also has
    // empty hits but does hold candidates, so it is excluded.
    if selection.v2
        && selection.status_hits.is_empty()
        && !selection
            .diagnostics
            .iter()
            .any(|d| d.code == "multiple_open_ref_tasks")
        && matches!(outcome.status.as_deref(), Some("ready" | "next" | "wip"))
    {
        // No candidates: check the selection really has none. `v2` may be
        // true via the managed embed alone.
        diagnostics.push(Diagnostic::new(
            "open_ref_without_task",
            format!(
                "status {} but no reading task found; restore it from git or set status: abandoned",
                outcome.status.as_deref().unwrap_or("unknown"),
            ),
        ));
    }

    // Task view: v2 selections carry the residence file and block link;
    // v1 carries the ref note with block `ref`; ambiguity and no-task
    // both give null.
    let task_line = selection
        .status_hits
        .first()
        .map(|hit| hit.line.clone())
        .or_else(|| outcome.tracker.as_ref().map(|hit| hit.line.clone()));
    let task = match &selection.task {
        Some(crate::native::ref_tasks::Selected::V2(located)) => {
            let stem = located
                .path
                .strip_suffix(".md")
                .or_else(|| located.path.strip_suffix(".MD"))
                .unwrap_or(&located.path);
            let link = match &located.block_id {
                Some(id) => format!("[[{stem}#^{id}]]"),
                None => format!("[[{stem}]]"),
            };
            Some(RefTaskView {
                path: located.path.clone(),
                block_id: located.block_id.clone(),
                link,
                mark: located.mark,
                archived: located.archived,
                priority: None,
                scheduled: None,
                queued: located.queued.clone(),
            })
        }
        None => {
            if outcome.has_usable_tracker
                && let Some(hit) = outcome.tracker.as_ref()
            {
                Some(RefTaskView {
                    path: rel.to_string(),
                    block_id: Some("ref".to_string()),
                    link: format!(
                        "[[{}#^ref]]",
                        rel.strip_suffix(".md").unwrap_or(rel)
                    ),
                    mark: hit.mark,
                    archived: false,
                    priority: None,
                    scheduled: None,
                    queued: None,
                })
            } else {
                None
            }
        }
    };
    // Rule 2 ambiguity (multiple open) must give null even when a usable
    // v1 tracker exists: detect via the diagnostic.
    let task = if selection
        .diagnostics
        .iter()
        .any(|d| d.code == "multiple_open_ref_tasks")
    {
        None
    } else {
        task
    };

    let link = format!("[[{}]]", rel.strip_suffix(".md").unwrap_or(rel));
    let book_view = book.map(assemble_book_view);
    RefRow {
        path: rel.to_string(),
        link,
        title,
        marker_id: front_string(front, "id"),
        origin: origin.to_string(),
        ref_type,
        era: era.to_string(),
        status: outcome.status.clone(),
        status_sync: outcome.status_sync.to_string(),
        frontmatter_status: outcome.frontmatter_status.clone(),
        legacy_status: front
            .get_str("legacy_status")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        blocked: outcome.blocked,
        blocked_by: Vec::new(),
        reading_state: outcome.reading_state.to_string(),
        reading_state_source: outcome.reading_state_source.clone(),
        parent,
        parent_chain: Vec::new(),
        task,
        book: book_view,
        urls,
        earlier,
        reading: None,
        identity: RefIdentity {
            keys: stored.keys,
            arxiv: stored.arxiv,
            doi: stored.doi,
        },
        agent: producer.as_ref().map(|producer| producer.name.clone()),
        agent_url: producer.as_ref().and_then(|producer| producer.url.clone()),
        author: front_string(front, "author"),
        published: front_string(front, "published"),
        video_format: front_string(front, "video_format"),
        captured: front_string(front, "captured"),
        added,
        added_source,
        added_at,
        finished,
        finished_source,
        source_pdf: front
            .get_str("source_pdf")
            .map(strip_wikilink_brackets)
            .filter(|s| !s.is_empty()),
        audio: front
            .get_str("audio")
            .map(strip_wikilink_brackets)
            .filter(|s| !s.is_empty()),
        annotation_count: fact.annotation_count,
        comment_count: fact.comment_count,
        snapshot: snapshot(front),
        research_ref: front
            .get_str("research")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|value| format!("research:{value}")),
        source_markdown: front
            .get_str("source_markdown")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        superseded_by: None,
        diagnostics,
        family: rel.to_string(),
        family_rank: status::reading_state_rank(outcome.reading_state),
        has_later: false,
        id: front_string(front, "id"),
        source_block: front_string(front, "source_block"),
        source_path: front_string(front, "source_path"),
        source_id: front_string(front, "source_id"),
        source_blocks: front
            .get_all("source_blocks")
            .iter()
            .map(|block| normalize_block_id(block))
            .filter(|block| !block.is_empty() && block != "^")
            .collect(),
        v2: selection.v2,
        task_line,
    }
}

/// Shared by the library index and a single linked note in agent requests.
pub(crate) fn reference_type_and_origin(
    under_ref: &str,
    front: &ParsedFrontmatter,
) -> (Option<String>, &'static str) {
    let ref_type = front_string(front, "ref_type")
        .or_else(|| first_dir_under_ref(under_ref));
    let origin = if under_ref.starts_with("chat/")
        || ref_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("chat"))
    {
        "agent-report"
    } else {
        "external"
    };
    (ref_type, origin)
}

pub(crate) fn reference_producer(
    front: &ParsedFrontmatter,
) -> Option<AgentProducer> {
    let scalar = |key| match front.raw(key) {
        Some(FrontValue::Str(value)) => Some(value.as_str()),
        _ => None,
    };
    AgentProducer::from_stored(scalar("agent"), scalar("agent_url"))
}

pub(crate) fn front_string(
    front: &ParsedFrontmatter,
    key: &str,
) -> Option<String> {
    front
        .get_str(key)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn first_dir_under_ref(rel: &str) -> Option<String> {
    let mut parts = rel.split('/');
    let first = parts.next()?;
    parts.next()?;
    (!first.is_empty()).then(|| first.to_string())
}

/// Live annotation counts from the managed region, excluding mirror-shaped,
/// preamble, and tombstone blocks.
pub(super) fn annotation_counts(
    region: Option<&str>,
) -> (usize, usize, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();
    let Some(content) = region else {
        return (0, 0, diagnostics);
    };
    let parsed = parse_managed_region(content);
    if !parsed.unparsed.is_empty() {
        let snippet = parsed.unparsed[0].chars().take(80).collect::<String>();
        diagnostics.push(Diagnostic::new(
            "unparsed_region",
            format!(
                "{} unparsed region block(s); first: {snippet}",
                parsed.unparsed.len()
            ),
        ));
    }
    let mut annotations = 0usize;
    let mut comments = 0usize;
    let mut mirrors = Vec::new();
    let mut preambles = 0usize;
    let mut unresolved_sources = Vec::new();
    for block in &parsed.blocks {
        if block.mirror {
            mirrors.push(block.block_id.clone());
            continue;
        }
        if block.in_preamble {
            preambles += 1;
            continue;
        }
        annotations += 1;
        let has_image_note =
            !block.images.is_empty() || !block.unresolved_images.is_empty();
        match block.kind {
            RegionBlockKind::Highlight => {
                if block.comment.as_deref().is_some_and(|c| !c.is_empty())
                    || has_image_note
                {
                    comments += 1;
                }
            }
            RegionBlockKind::Note => comments += 1,
            RegionBlockKind::Image => {
                if block.comment.as_deref().is_some_and(|c| !c.is_empty())
                    || has_image_note
                {
                    comments += 1;
                }
            }
        }
        unresolved_sources.extend(block.unresolved_images.iter().cloned());
    }
    if !unresolved_sources.is_empty() {
        let n = unresolved_sources.len();
        let first = &unresolved_sources[0];
        let detail = if n == 1 {
            format!("1 image note(s) not in the vault yet: {first}")
        } else {
            format!(
                "{n} image note(s) not in the vault yet: {first} (+{} more)",
                n - 1
            )
        };
        diagnostics.push(Diagnostic::new("unresolved_image_note", detail));
    }
    if !mirrors.is_empty() {
        mirrors.sort();
        diagnostics.push(Diagnostic::new(
            "marker_mirror_excluded",
            format!(
                "{} mirror block(s) excluded: {}",
                mirrors.len(),
                mirrors.join(", ")
            ),
        ));
    }
    if preambles > 0 {
        diagnostics.push(Diagnostic::new(
            "preamble_excluded",
            format!("{preambles} preamble block(s) excluded"),
        ));
    }
    (annotations, comments, diagnostics)
}

/// The `added` date: the date part of `captured`, else the date part of
/// `created`, else the zorg `source_block` date (`^z-YYMMDD-…` →
/// `20YY-MM-DD`). `added_at` carries a parsed `created` instant only when
/// its own-offset date matches the selected `added` day; when `captured`
/// supplies `added` and `created` does not match, a minute-precision
/// `captured` stamp (`%Y-%m-%dT%H:%M%z`) supplies `added_at`.
fn added_date(
    front: &ParsedFrontmatter,
) -> (Option<String>, Option<String>, Option<String>) {
    let created = front_string(front, "created");
    let created_instant = created.as_deref().and_then(parse_created_instant);
    if let Some(captured) = front_string(front, "captured") {
        let added_day = date_part(&captured);
        let added_at = created_instant
            .filter(|instant| instant.date_naive().to_string() == added_day)
            .map(|instant| instant.to_rfc3339_opts(SecondsFormat::Secs, false))
            .or_else(|| {
                parse_captured_instant(&captured).map(|instant| {
                    instant.to_rfc3339_opts(SecondsFormat::Secs, false)
                })
            });
        return (Some(added_day), Some("captured".to_string()), added_at);
    }
    if let Some(created) = created {
        let added = date_part(&created);
        let added_at = created_instant
            .filter(|instant| instant.date_naive().to_string() == added)
            .map(|instant| instant.to_rfc3339_opts(SecondsFormat::Secs, false));
        return (Some(added), Some("created".to_string()), added_at);
    }
    if let Some(block) = front_string(front, "source_block")
        && let Some(date) = zorg_block_date(&block)
    {
        return (Some(date), Some("zorg_block".to_string()), None);
    }
    (None, None, None)
}

/// Parse both the scan timestamp (`-0400`) and RFC 3339 offsets.
fn parse_created_instant(value: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(value)
        .or_else(|_| DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%z"))
        .ok()
}

/// Parse a minute-precision `captured` stamp (`%Y-%m-%dT%H:%M%z`) for the
/// `added_at` fallback. Date-only values return `None` so legacy rows keep
/// their current `added_at`.
fn parse_captured_instant(value: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_str(value.trim(), "%Y-%m-%dT%H:%M%z").ok()
}

fn date_part(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.len() >= 10
        && chrono::NaiveDate::parse_from_str(&trimmed[..10], "%Y-%m-%d").is_ok()
    {
        return trimmed[..10].to_string();
    }
    trimmed.to_string()
}

fn zorg_block_date(block: &str) -> Option<String> {
    let rest = block.trim().strip_prefix("^z-")?;
    if rest.len() < 6 || !rest[..6].chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let year = rest[..2].parse::<u32>().ok()?;
    let month = rest[2..4].parse::<u32>().ok()?;
    let day = rest[4..6].parse::<u32>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(format!("20{year:02}-{month:02}-{day:02}"))
}

/// The `finished` date for finished/dropped rows: the selected hit's line
/// via `ref_tasks::close_date` (`[completion:: D]`, `[cancelled:: D]`,
/// `✅ D`/`✔ D`, `❌ D`/`✖ D`).
fn finished_date(
    tracker: Option<&status::TrackerHit>,
) -> (Option<String>, Option<String>) {
    let Some(hit) = tracker else {
        return (None, None);
    };
    if let Some(date) = crate::native::ref_tasks::close_date(&hit.line) {
        return (Some(date), Some("ref_task".to_string()));
    }
    (None, None)
}

fn snapshot(front: &ParsedFrontmatter) -> Option<RefSnapshot> {
    let synced_at = front_string(front, "highlights_synced_at");
    let highlights_count = match front.raw("highlights_count") {
        Some(FrontValue::Str(value)) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                None
            } else if let Ok(number) = trimmed.parse::<i64>() {
                Some(serde_json::Value::Number(number.into()))
            } else if let Ok(number) = trimmed.parse::<f64>()
                && number.is_finite()
            {
                serde_json::Number::from_f64(number)
                    .map(serde_json::Value::Number)
            } else {
                Some(serde_json::Value::String(trimmed.to_string()))
            }
        }
        Some(FrontValue::List(values)) => Some(serde_json::Value::Array(
            values
                .iter()
                .map(|v| serde_json::Value::String(v.clone()))
                .collect(),
        )),
        None => None,
    };
    if synced_at.is_none() && highlights_count.is_none() {
        return None;
    }
    Some(RefSnapshot {
        synced_at,
        highlights_count,
    })
}

/// Supersession: a PDF-less note sharing an identity key with a PDF-backed
/// note is `superseded_by` the newest reading of the sharing family (else
/// the first such note by path). Keys shared by several PDF-backed notes
/// earn a `duplicate_identity` diagnostic — unless every sharing note is
/// in one reading family, in which case the lineage explains the sharing.
fn apply_supersession(rows: &mut [RefRow]) {
    // Owned keys: the sharing map must not borrow the rows it reorders.
    let mut by_key: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let mut seen = BTreeSet::new();
        for key in &row.identity.keys {
            if seen.insert(key.clone()) {
                by_key.entry(key.clone()).or_default().push(index);
            }
        }
    }
    let mut primary_backed: BTreeMap<String, usize> = BTreeMap::new();
    for (key, sharing) in &by_key {
        let mut backed = sharing
            .iter()
            .copied()
            .filter(|index| rows[*index].source_pdf.is_some())
            .collect::<Vec<_>>();
        if backed.is_empty() {
            continue;
        }
        // The family primary: the newest reading wins, else the first
        // note by path (which preserves the old order exactly when no
        // row carries a reading number).
        backed.sort_by(|left, right| {
            rows[*right]
                .reading
                .unwrap_or(1)
                .cmp(&rows[*left].reading.unwrap_or(1))
                .then_with(|| rows[*left].path.cmp(&rows[*right].path))
        });
        primary_backed.insert(key.clone(), backed[0]);
        if backed.len() > 1 {
            let families: BTreeSet<&str> = backed
                .iter()
                .map(|index| rows[*index].family.as_str())
                .collect();
            if families.len() == 1 {
                continue;
            }
            // Name only the cross-family pairs: readings of one family
            // never warn against each other.
            let mut pairs = BTreeSet::new();
            for (position, left) in backed.iter().enumerate() {
                for right in backed.iter().skip(position + 1) {
                    if rows[*left].family != rows[*right].family {
                        let (first, second) =
                            if rows[*left].path < rows[*right].path {
                                (&rows[*left].path, &rows[*right].path)
                            } else {
                                (&rows[*right].path, &rows[*left].path)
                            };
                        pairs.insert(format!("{first} ↔ {second}"));
                    }
                }
            }
            let detail = format!(
                "shared identity {key} across families: {}",
                pairs.into_iter().collect::<Vec<_>>().join(", ")
            );
            for index in sharing {
                rows[*index]
                    .diagnostics
                    .push(Diagnostic::new("duplicate_identity", &detail));
            }
        }
    }
    // Resolve winner paths first so the mutation pass holds no row borrows.
    let winners: Vec<Option<String>> = rows
        .iter()
        .map(|row| {
            if row.source_pdf.is_some() {
                return None;
            }
            let mut candidates = row
                .identity
                .keys
                .iter()
                .filter_map(|key| primary_backed.get(key))
                .copied()
                .collect::<Vec<_>>();
            candidates.sort_by(|left, right| {
                rows[*right]
                    .reading
                    .unwrap_or(1)
                    .cmp(&rows[*left].reading.unwrap_or(1))
                    .then_with(|| rows[*left].path.cmp(&rows[*right].path))
            });
            candidates.first().map(|winner| rows[*winner].path.clone())
        })
        .collect();
    for (row, winner) in rows.iter_mut().zip(winners) {
        if winner.as_deref() != Some(row.path.as_str()) {
            row.superseded_by = winner;
        }
    }
}

/// Reference-id identity diagnostics (phase `ref-doctor-identity`).
///
/// A recorded frontmatter `id` must equal the note stem
/// (`decisions:reference-ids-follow-file-stems`); the only exception is a
/// `_N` suffix (N ≥ 2) that avoids a duplicate across `ref/`, which is
/// exactly what `bob ref rename` allocates when another note already
/// records the bare stem id. Two warning-level diagnostics, both repaired
/// through `bob ref rename`:
/// - `id_stem_mismatch`: the recorded id differs from the note stem
///   (exact comparison; a case-only difference still mismatches), unless
///   it is `<stem>_N` while another note records `<stem>`.
/// - `duplicate_ref_id`: the same id (ASCII-case-insensitive) is recorded
///   by more than one note anywhere under `ref/`.
/// Notes without a recorded id stay id-less and earn no diagnostic.
fn apply_reference_identity(rows: &mut [RefRow]) {
    let mut by_id: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(id) = row.id.as_deref() {
            by_id
                .entry(id.to_ascii_lowercase())
                .or_default()
                .push(index);
        }
    }
    // Owned duplicate details per row, resolved before any mutation.
    let duplicate_details: Vec<Option<String>> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let id = row.id.as_deref()?;
            let sharing = by_id.get(&id.to_ascii_lowercase())?;
            if sharing.len() < 2 {
                return None;
            }
            let others = sharing
                .iter()
                .filter(|other| **other != index)
                .map(|other| rows[*other].path.clone())
                .collect::<Vec<_>>();
            Some(format!(
                "id {id:?} is also recorded by {}; keep one and repair the rest with bob ref rename <REF> <NAME>",
                others.join(", "),
            ))
        })
        .collect();
    let mismatch_details: Vec<Option<String>> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let id = row.id.as_deref()?;
            let stem = Path::new(&row.path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("");
            if id == stem {
                return None;
            }
            let stem_owned_elsewhere = by_id
                .get(&stem.to_ascii_lowercase())
                .is_some_and(|owners| owners.iter().any(|other| *other != index));
            if stem_owned_elsewhere && is_duplicate_avoiding_suffix(id, stem) {
                return None;
            }
            Some(format!(
                "id {id:?} differs from file stem {stem:?}; repair with bob ref rename <REF> <NAME>",
            ))
        })
        .collect();
    for ((row, duplicate), mismatch) in
        rows.iter_mut().zip(duplicate_details).zip(mismatch_details)
    {
        if let Some(detail) = duplicate {
            row.diagnostics
                .push(Diagnostic::new("duplicate_ref_id", detail));
        }
        if let Some(detail) = mismatch {
            row.diagnostics
                .push(Diagnostic::new("id_stem_mismatch", detail));
        }
    }
}

/// Whether `id` is `<stem>_N` with N ≥ 2, the shape `bob ref rename`
/// allocates to avoid a duplicate id.
fn is_duplicate_avoiding_suffix(id: &str, stem: &str) -> bool {
    id.strip_prefix(stem)
        .and_then(|rest| rest.strip_prefix('_'))
        .filter(|digits| {
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        })
        .and_then(|digits| digits.parse::<u64>().ok())
        .is_some_and(|n| n >= 2)
}

/// Library counts over non-superseded rows.
fn library_counts(rows: &[RefRow]) -> LibraryCounts {
    let mut counts = LibraryCounts::default();
    for row in rows.iter().filter(|row| row.superseded_by.is_none()) {
        counts.notes += 1;
        match row.reading_state.as_str() {
            "finished" => counts.finished += 1,
            "started" => counts.started += 1,
            "queued" => counts.queued += 1,
            "dropped" => counts.dropped += 1,
            _ => counts.unknown += 1,
        }
    }
    counts
}
