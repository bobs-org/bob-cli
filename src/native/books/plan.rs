//! Pure settled book-birth planning (phase `shape`).
//!
//! [`plan_book_birth`] renders a complete [`BookBirthPlan`] from an
//! already-selected effective outline: the `book_<id>.md` project with its
//! flat `#chapter` chain, the reference `parent:`/`![[…#^prj]]` residence,
//! the derived `source_chapters:` pointer, and the bob-owned `## Chapters`
//! region. Nothing here reads the vault, writes, or fetches: callers supply
//! preimages and the execution phase consumes the postimages.
//!
//! Parent catalog planning is shared with capture through
//! [`crate::native::projects::plan_parent_catalog_for_child`]: both pass a
//! note overlay and take the same host edit, so birth can never settle while
//! capture would refuse the same parent.
//!
//! The `## Chapters` span helpers at the bottom are the single ownership
//! definition for the generated catalog: `region.rs` (own notes),
//! `overwrite.rs` (authored-prose/frozen-archive decisions), and the
//! annotation readers all exclude exactly this span, while authored
//! same-name headings and fenced examples survive.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

use super::outline::{format_length, BookOutline, ChapterRole};
use crate::native::markdown;
use crate::native::projects::edits::normalize_prj_is_blocked_tag;
use crate::native::ref_tasks::{reading_task_alias, sanitize_title_alias};
use crate::native::task_dependencies::{
    blocks::format_blocks_line, dependency_id, format::format_dependency_line,
};
use crate::native::task_instants::stamp_birth;
use crate::native::task_status_hooks::set_task_fields;
use crate::native::vault_links::NoteIndex;

/// Filename prefix for every settled book project.
pub(crate) const BOOK_PROJECT_PREFIX: &str = "book_";

/// Reference-body heading that owns the generated chapter catalog.
pub(crate) const BOOK_CHAPTERS_HEADING: &str = "## Chapters";

/// Callout signature that marks the bob-owned catalog block.
pub(crate) const BOOK_CHAPTERS_CALLOUT: &str = "[!chapters]";

/// Inputs to [`plan_book_birth`]. The outline is already the effective one
/// ([`crate::native::books::request::BookBirthSelection::effective_outline`]):
/// story rows carry allocated IDs, a failed-confidence birth carries no rows.
#[derive(Debug, Clone)]
pub(crate) struct BookBirthPlanInput<'a> {
    /// Finalized reference stem (reread-aware, e.g. `four_thousand_weeks`).
    pub(crate) reference_stem: &'a str,
    /// Human reference title for the born `^prj` alias (reread-aware,
    /// e.g. `Ideas` or `Ideas (v2)`; sanitized at render).
    pub(crate) reference_title: &'a str,
    /// Requested reading status (`ready`, `next`, `wip`, `read`, …).
    pub(crate) status: &'a str,
    /// Area/project route that will own the book project (`sase`, `gtd`).
    pub(crate) parent_route: &'a str,
    /// Configured `plan.reading_type` theme (`READ` by default).
    pub(crate) reading_type: &'a str,
    /// `YYYY-MM-DD` creation day for `[created::]` stamps.
    pub(crate) created_date: &'a str,
    /// Full `created` frontmatter timestamp.
    pub(crate) created_timestamp: &'a str,
    /// Witnessed birth minute for the lines that carry `[created::]` (the
    /// `^prj` owner and the first chapter): the producer's one clock on a
    /// synchronous `bob ref create`, or the first chapter's carried
    /// minute when overwrite regenerates it. `None` keeps both
    /// date-only. Placed through
    /// [`crate::native::task_instants::stamp_birth`], so a refused
    /// placement (another day, no `created`) is a no-op.
    pub(crate) birth_minute: Option<chrono::NaiveDateTime>,
    /// True when an ancestor (or the requested status) blocks the birth.
    pub(crate) ancestor_blocked: bool,
    /// True for a terminal create/import: never manufacture open work.
    pub(crate) terminal: bool,
    /// Effective outline selected for this birth.
    pub(crate) effective_outline: &'a BookOutline,
    /// Content-addressed `chapters.json` pointer, if one was stored.
    pub(crate) source_chapters_pointer: Option<&'a str>,
}

/// One rendered chapter task with its sequencing children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlannedChapter {
    pub(crate) block_id: String,
    pub(crate) title: String,
    /// Full `- [ ] …` task line (ends in ` ^<block_id>`).
    pub(crate) task_line: String,
    /// Canonical Depends-On child (`None` for the first chapter).
    pub(crate) depends_on_line: Option<String>,
    /// Projected BLOCKS child (`None` for the last chapter).
    pub(crate) blocks_line: Option<String>,
}

/// The parent catalog change staged alongside the new project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParentCatalogStage {
    pub(crate) host: PathBuf,
    pub(crate) action: &'static str,
    pub(crate) after: String,
}

/// Settled birth plan: every postimage plus the full write set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BookBirthPlan {
    pub(crate) project_basename: String,
    pub(crate) project_path: PathBuf,
    pub(crate) project_contents: String,
    pub(crate) project_task_line: String,
    pub(crate) chapters: Vec<PlannedChapter>,
    /// Reference `parent: "[[book_<id>]]"` frontmatter line.
    pub(crate) ref_parent_line: String,
    /// Managed reading-task embed `![[book_<id>#^prj]]`.
    pub(crate) ref_embed_line: String,
    /// Derived read-only `source_chapters:` pointer, if stored.
    pub(crate) ref_source_chapters: Option<String>,
    /// Bob-owned `## Chapters` region for the reference note.
    pub(crate) ref_chapters_region: String,
    /// Staged parent catalog edit, if the host needs one.
    pub(crate) parent_catalog: Option<ParentCatalogStage>,
    pub(crate) warnings: Vec<String>,
    /// Vault-relative write set in a stable order.
    pub(crate) write_set: Vec<String>,
}

/// Filename for a settled book project: `book_<final-reference-id>.md`.
/// For the usual reread identity this is `book_<base>__v2.md`.
pub(crate) fn book_project_basename(reference_stem: &str) -> String {
    format!("{BOOK_PROJECT_PREFIX}{reference_stem}.md")
}

/// Born `^prj` alias for a reference stem and human title: sanitized, with
/// a reread `__vN` stem aliasing its versioned title the way promotion
/// does (`Ideas (v2)`). Uses the shared sanitizer so the rule has one copy.
pub(crate) fn book_birth_alias(
    reference_stem: &str,
    reference_title: &str,
) -> String {
    match reread_number(reference_stem) {
        Some(number) => reading_task_alias(reference_title, Some(number)),
        None => sanitize_title_alias(reference_title),
    }
}

fn reread_number(stem: &str) -> Option<u32> {
    let (_, suffix) = stem.rsplit_once("__v")?;
    suffix.parse::<u32>().ok().filter(|number| *number >= 2)
}

/// Checkbox mark for a requested reading status, mirroring the v2 reading
/// signal (`' '` ready, `'*'` next, `'/'` wip, `'?'` blocked, `'x'` read,
/// `'-'` abandoned).
pub(crate) fn status_mark(status: &str) -> char {
    match status.trim().to_ascii_lowercase().as_str() {
        "ready" => ' ',
        "next" => '*',
        "wip" => '/',
        "blocked" => '?',
        "read" => 'x',
        "abandoned" => '-',
        _ => ' ',
    }
}

fn validate_reference_stem(stem: &str) -> Result<(), String> {
    if stem.is_empty()
        || stem.starts_with('.')
        || stem.contains('/')
        || stem.contains('\\')
        || stem.chars().any(char::is_control)
    {
        return Err(format!("unsafe book reference stem `{stem}`"));
    }
    Ok(())
}

fn validate_parent_route(route: &str) -> Result<(), String> {
    if route.is_empty()
        || route.contains('\\')
        || route.chars().any(char::is_control)
        || route.starts_with('.')
    {
        return Err(format!("unsafe book parent route `{route}`"));
    }
    Ok(())
}

/// Render the full settled plan. Fails open with zero chapters is a valid
/// plan (one recovery warning, unhidden `^prj`); only unsafe identity,
/// terminal/non-parent misuse, or damaged parents refuse.
#[allow(clippy::too_many_lines)]
pub(crate) fn plan_book_birth(
    input: &BookBirthPlanInput<'_>,
) -> Result<BookBirthPlan, String> {
    validate_reference_stem(input.reference_stem)?;
    validate_parent_route(input.parent_route)?;
    if input.reading_type.trim().is_empty() {
        return Err("book birth needs a configured reading type".to_string());
    }
    let project_basename = book_project_basename(input.reference_stem);
    let project_path = PathBuf::from(&project_basename);
    let story: Vec<_> = input
        .effective_outline
        .entries
        .iter()
        .filter(|entry| {
            entry.role == ChapterRole::Chapter && entry.block_id.is_some()
        })
        .collect();
    if input.effective_outline.entries.iter().any(|entry| {
        entry.role == ChapterRole::Chapter && entry.block_id.is_none()
    }) {
        return Err("effective book outline has a chapter without a task ID"
            .to_string());
    }

    let terminal_mark = input.terminal;
    // The project `^prj` is also the locatable `#ref` owner, so its mark
    // must match the reference status. A ready-only owner on a wip PDF
    // looks like a task gesture on the next scan and is not byte-stable.
    let prj_mark = if input.ancestor_blocked && !terminal_mark {
        '?'
    } else {
        status_mark(input.status)
    };
    // Zero chapters means an unhidden open owner; any chapter keeps the
    // project's `#hide` so the chapter lane does the offering.
    let hide = if story.is_empty() { "" } else { " #hide" };
    let reading = input.reading_type.trim();
    // The born owner carries the book title like promotion does:
    // `Read [[ref/books/<stem>|<Title>]]!`. The alias is sanitized, and
    // a reread `__vN` stem aliases with its versioned title.
    let alias = book_birth_alias(input.reference_stem, input.reference_title);
    let raw_project_task_line = format!(
        "- [{prj_mark}] Read [[ref/books/{stem}|{alias}]]! #task #prj #ref [type:: {reading}] [created::{date}]{hide} ^prj",
        stem = input.reference_stem,
        date = input.created_date,
    );
    // An inherited-blocked birth tags the owner so reconcile sees no
    // `prj_is_blocked_tags_added` update.
    let project_task_line = if input.ancestor_blocked && !terminal_mark {
        normalize_prj_is_blocked_tag(&raw_project_task_line, true)
    } else {
        raw_project_task_line
    };
    let project_task_line = stamp_birth(&project_task_line, input.birth_minute);

    // Canonical vault-wide ids for the chain: every chapter with a
    // dependent projects its id, every dependent projects its predecessor.
    // Terminal births manufacture no open work and carry no fields.
    let chapter_ids: Vec<Option<String>> = story
        .iter()
        .map(|entry| {
            let block = entry
                .block_id
                .as_deref()
                .expect("story rows carry block IDs");
            dependency_id(&project_path, block).ok()
        })
        .collect();

    let mut chapters = Vec::with_capacity(story.len());
    for (index, entry) in story.iter().enumerate() {
        let block_id = entry
            .block_id
            .as_deref()
            .expect("story rows carry block IDs");
        let mut title = entry.display_title.clone();
        if let Some(length) = &entry.length {
            title.push_str(&format!(" · {}", format_length(length)));
        }
        let mark = if terminal_mark {
            status_mark(input.status)
        } else if index == 0 && !input.ancestor_blocked {
            ' '
        } else {
            '?'
        };
        // Later chapters are Blocked and unstamped: only the first chapter
        // carries a creation stamp at birth.
        let created = if terminal_mark || index > 0 {
            String::new()
        } else {
            format!(" [created::{}]", input.created_date)
        };
        let raw_task_line = format!(
            "- [{mark}] {title} #task #chapter [type:: {reading}]{created} ^{block_id}"
        );
        let task_line = if terminal_mark {
            raw_task_line
        } else {
            let task_id = if index + 1 < story.len() {
                chapter_ids[index].clone()
            } else {
                None
            };
            let depends_on: Vec<String> = if index == 0 {
                Vec::new()
            } else {
                chapter_ids[index - 1].clone().into_iter().collect()
            };
            let stamped = set_task_fields(
                &raw_task_line,
                task_id.as_deref(),
                &depends_on,
            );
            if input.ancestor_blocked {
                normalize_prj_is_blocked_tag(&stamped, true)
            } else {
                stamped
            }
        };
        // Only the first chapter carries `[created::]`, so only it can
        // take the birth minute; `stamp_birth` leaves the others alone.
        let task_line = if index == 0 {
            stamp_birth(&task_line, input.birth_minute)
        } else {
            task_line
        };
        let depends_on_line = if terminal_mark || index == 0 {
            None
        } else {
            let prev = story[index - 1]
                .block_id
                .as_deref()
                .expect("story rows carry block IDs");
            Some(format_dependency_line("\t", &[format!("[[#^{prev}]]")]))
        };
        let blocks_line = if terminal_mark || index + 1 >= story.len() {
            None
        } else {
            let next = story[index + 1]
                .block_id
                .as_deref()
                .expect("story rows carry block IDs");
            Some(format_blocks_line("\t", &[format!("[[#^{next}]]")]))
        };
        chapters.push(PlannedChapter {
            block_id: block_id.to_string(),
            title,
            task_line,
            depends_on_line,
            blocks_line,
        });
    }

    let status_value = input.status;
    let project_contents = render_book_project_contents(
        input.parent_route,
        status_value,
        input.created_timestamp,
        reading,
        terminal_mark,
        &project_task_line,
        &chapters,
    );

    let book_stem = project_basename
        .strip_suffix(".md")
        .unwrap_or(&project_basename);
    let ref_parent_line = format!("parent: \"[[{book_stem}]]\"");
    let ref_embed_line = format!("![[{book_stem}#^prj]]");
    let ref_source_chapters = input.source_chapters_pointer.map(str::to_string);
    let ref_chapters_region =
        render_book_chapters_region(book_stem, input.effective_outline);

    let mut warnings = Vec::new();
    if story.is_empty() {
        warnings.push(format!(
            "no confident chapter source for `{stem}`; retry with `bob ref create … -c FILE -f overwrite` once an outline is available",
            stem = input.reference_stem,
        ));
    }

    let project_rel = project_basename.clone();
    let chapters_rel = input
        .source_chapters_pointer
        .map(str::to_string)
        .filter(|pointer| !pointer.is_empty());
    let mut write_set =
        vec![project_rel, format!("ref/{}.md", input.reference_stem)];
    if let Some(pointer) = chapters_rel {
        write_set.push(pointer);
    }
    write_set.sort();
    write_set.dedup();

    Ok(BookBirthPlan {
        project_basename,
        project_path,
        project_contents,
        project_task_line,
        chapters,
        ref_parent_line,
        ref_embed_line,
        ref_source_chapters,
        ref_chapters_region,
        parent_catalog: None,
        warnings,
        write_set,
    })
}

fn render_book_project_contents(
    parent_route: &str,
    status: &str,
    created_timestamp: &str,
    reading_type: &str,
    terminal: bool,
    project_task_line: &str,
    chapters: &[PlannedChapter],
) -> String {
    let project_status = if terminal { status } else { "wip" };
    let mut contents = String::new();
    contents.push_str("---\n");
    contents.push_str(&format!("parent: \"[[{parent_route}]]\"\n"));
    contents.push_str("template: \"[[new_project]]\"\n");
    contents.push_str("type: \"[[project]]\"\n");
    contents.push_str(&format!("status: {project_status}\n"));
    contents.push_str(&format!("task_type: {reading_type}\n"));
    contents.push_str("archive_keep: off\n");
    contents.push_str(&format!("created: {created_timestamp}\n"));
    contents.push_str("---\n\n");
    contents.push_str(project_task_line);
    contents.push('\n');
    contents.push_str("\n## Tasks\n\n");
    if chapters.is_empty() {
        // No placeholder task: an empty birth stays quiet until chapters
        // arrive, and the owner stays unhidden (see `hide` above).
    } else {
        for chapter in chapters {
            contents.push_str(&chapter.task_line);
            contents.push('\n');
            if let Some(depends) = &chapter.depends_on_line {
                contents.push_str(depends);
                contents.push('\n');
            }
            if let Some(blocks) = &chapter.blocks_line {
                contents.push_str(blocks);
                contents.push('\n');
            }
        }
    }
    contents
}

/// Render the bob-owned `## Chapters` region: static totals plus one link
/// per chapter task, grouped under part headings. Front/back matter and
/// parts never become tasks, so they never become links; only story rows
/// (which always carry block IDs here) are linked. No read/skipped glyphs
/// or live progress counts are stored. Links name the book project note
/// (`book_<stem>#^<block>`) because the catalog lives in the reference
/// note, which owns no `^ch-*` blocks itself.
pub(crate) fn render_book_chapters_region(
    book_stem: &str,
    outline: &BookOutline,
) -> String {
    let story: Vec<_> = outline
        .entries
        .iter()
        .filter(|entry| {
            entry.role == ChapterRole::Chapter && entry.block_id.is_some()
        })
        .collect();
    let mut region = String::new();
    region.push_str(BOOK_CHAPTERS_HEADING);
    region.push_str("\n\n> [!chapters]+ Chapters\n");
    if story.is_empty() {
        region.push_str("> No confident chapter source yet.\n");
        return region;
    }
    let total_minutes: u64 = outline
        .entries
        .iter()
        .filter_map(|entry| match &entry.length {
            Some(super::outline::Length::Minutes { value })
                if entry.role == ChapterRole::Chapter =>
            {
                Some(*value)
            }
            _ => None,
        })
        .sum();
    if total_minutes > 0 {
        let hours = total_minutes / 60;
        let rest = total_minutes % 60;
        let total = if hours == 0 {
            format!("{rest} min")
        } else if rest == 0 {
            format!("{hours} h")
        } else {
            format!("{hours} h {rest} min")
        };
        region.push_str(&format!(
            "> {} {} · {total}\n",
            story.len(),
            if story.len() == 1 {
                "chapter"
            } else {
                "chapters"
            },
        ));
    } else {
        region.push_str(&format!(
            "> {} {}\n",
            story.len(),
            if story.len() == 1 {
                "chapter"
            } else {
                "chapters"
            },
        ));
    }
    let mut current_part: Option<&str> = None;
    for entry in &story {
        let part = entry.part.as_deref();
        if part != current_part {
            current_part = part;
            if let Some(part) = part {
                region.push_str(&format!("> ###### {part}\n"));
            }
        }
        let block_id = entry.block_id.as_deref().unwrap_or("ch-00");
        let mut label = entry.display_title.clone();
        if let Some(length) = &entry.length {
            label.push_str(&format!(" · {}", format_length(length)));
        }
        region.push_str(&format!("> - [[{book_stem}#^{block_id}|{label}]]\n"));
    }
    region
}

/// Line span (inclusive) of the bob-owned `## Chapters` catalog in a
/// reference body: the `## Chapters` heading through its `[!chapters]`
/// callout block. `None` when the body carries no owned catalog. Fenced
/// code and same-name authored headings never match: only a level-2
/// `Chapters` heading outside fences opens the span, and the span covers
/// only contiguous `>` lines (blank lines inside the callout are kept).
/// Authored prose after the callout stays outside the span.
pub(crate) fn book_chapters_span(body: &str) -> Option<(usize, usize)> {
    let lines: Vec<&str> = body.lines().collect();
    let fenced = markdown::fenced_lines(&lines, 0..lines.len());
    let mut heading = None;
    for (index, line) in lines.iter().enumerate() {
        if fenced.contains(&index) {
            continue;
        }
        if let Some((level, title)) = markdown::atx_heading(line)
            && level == 2
            && title.trim().eq_ignore_ascii_case("chapters")
        {
            heading = Some(index);
            break;
        }
    }
    let start = heading?;
    // The heading must own a `[!chapters]` callout: scan the contiguous
    // quote block (allowing blank lines between quote lines) up to the
    // next heading. A bare authored `## Chapters` heading without the
    // signature stays authored content.
    let mut end = start;
    let mut saw_callout = false;
    let mut index = start + 1;
    while index < lines.len() {
        if fenced.contains(&index) {
            break;
        }
        let line = lines[index];
        if markdown::atx_heading(line).is_some() {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            // Keep blank lines only when a later quote line still belongs
            // to this section (before the next heading).
            let mut lookahead = index + 1;
            let mut continues = false;
            while lookahead < lines.len() {
                if fenced.contains(&lookahead) {
                    break;
                }
                let next = lines[lookahead];
                if markdown::atx_heading(next).is_some() {
                    break;
                }
                if next.trim().is_empty() {
                    lookahead += 1;
                    continue;
                }
                continues = next.trim_start().starts_with('>');
                break;
            }
            if continues {
                end = index;
                index += 1;
                continue;
            }
            break;
        }
        if !trimmed.starts_with('>') {
            break;
        }
        end = index;
        if trimmed.contains(BOOK_CHAPTERS_CALLOUT) {
            saw_callout = true;
        }
        index += 1;
    }
    if saw_callout {
        Some((start, end))
    } else {
        None
    }
}

/// Reference body with the owned Chapters catalog excised for prose
/// decisions (own notes, authored-prose checks, frozen archives).
/// Everything else — including authored same-name headings without the
/// callout signature and fenced examples — is preserved verbatim.
pub(crate) fn strip_book_chapters_for_prose(body: &str) -> String {
    let Some((start, end)) = book_chapters_span(body) else {
        return body.to_string();
    };
    let lines: Vec<&str> = body.lines().collect();
    let kept: Vec<&&str> = lines
        .iter()
        .enumerate()
        .filter(|(index, _)| *index < start || *index > end)
        .map(|(_, line)| line)
        .collect();
    let mut stripped = kept
        .iter()
        .map(|line| line.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    if body.ends_with('\n') && !stripped.ends_with('\n') {
        stripped.push('\n');
    }
    stripped
}

/// Plan the parent `## Projects` catalog over an overlay that already
/// contains the new `book_<id>.md` bytes. This is the shared pure planner
/// both capture and book birth use: it returns the host edit (or `None`
/// when the host is already current) and refuses damaged hosts before any
/// write. Callers stage the returned postimage under their own locks.
pub(crate) fn plan_parent_catalog_for_birth(
    notes: &BTreeMap<PathBuf, String>,
    _index: &NoteIndex,
    today: NaiveDate,
    parent_route: &str,
    project_path: &Path,
    project_contents: &str,
) -> Result<Option<ParentCatalogStage>, String> {
    use crate::native::projects::{
        plan_parent_catalog_for_child, CatalogState, ParentCatalogFailure,
    };
    let mut overlay = notes.clone();
    overlay.insert(project_path.to_path_buf(), project_contents.to_string());
    let overlay_index = NoteIndex::from_paths(overlay.keys().cloned());
    match plan_parent_catalog_for_child(
        &overlay,
        &overlay_index,
        today,
        parent_route,
    ) {
        Ok(None) => Ok(None),
        Ok(Some(host)) => {
            let action = match host.state {
                CatalogState::Missing => "written",
                _ => "updated",
            };
            let after = host
                .edit
                .as_ref()
                .map(|edit| edit.after.clone())
                .unwrap_or_default();
            Ok(Some(ParentCatalogStage {
                host: PathBuf::from(format!("{parent_route}.md")),
                action,
                after,
            }))
        }
        Err(ParentCatalogFailure::Missing) => Err(format!(
            "cannot create a book project under {parent_route}.md: the parent Projects catalog could not be planned"
        )),
        Err(ParentCatalogFailure::Damaged { detail, .. }) => Err(format!(
            "cannot create a book project under {parent_route}.md: the Projects catalog is damaged ({detail})"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::task_dependencies::{
        blocks::is_blocks_line, parse::is_dependency_line,
    };

    fn chapter(
        title: &str,
        part: Option<&str>,
        minutes: Option<u64>,
    ) -> super::super::outline::OutlineEntry {
        super::super::outline::OutlineEntry {
            block_id: None,
            title: title.to_string(),
            display_title: super::super::outline::display_title_for(title),
            role: ChapterRole::Chapter,
            level: 1,
            part: part.map(str::to_string),
            locator: None,
            length: minutes
                .map(|value| super::super::outline::Length::Minutes { value }),
        }
    }

    fn outline(
        entries: Vec<super::super::outline::OutlineEntry>,
    ) -> BookOutline {
        BookOutline::new(super::super::outline::OutlineSource::Audible, entries)
    }

    fn input<'a>(
        outline: &'a BookOutline,
        ancestor_blocked: bool,
        terminal: bool,
    ) -> BookBirthPlanInput<'a> {
        BookBirthPlanInput {
            reference_stem: "four_thousand_weeks",
            reference_title: "Four Thousand Weeks",
            status: if terminal { "read" } else { "ready" },
            parent_route: "gtd",
            reading_type: "READ",
            created_date: "2026-12-09",
            created_timestamp: "2026-12-09T10:00:00-0500",
            birth_minute: None,
            ancestor_blocked,
            terminal,
            effective_outline: outline,
            source_chapters_pointer: None,
        }
    }

    #[test]
    fn fail_open_birth_warns_once_with_unhidden_owner() {
        let empty = outline(vec![]);
        let plan = plan_book_birth(&input(&empty, false, false))
            .expect("fail-open plan");
        assert_eq!(plan.warnings.len(), 1, "{:?}", plan.warnings);
        assert!(
            plan.warnings[0].contains("-c FILE -f overwrite"),
            "{}",
            plan.warnings[0]
        );
        assert!(plan.chapters.is_empty());
        assert!(
            !plan.project_task_line.contains("#hide"),
            "{}",
            plan.project_task_line
        );
        assert!(
            !plan
                .project_contents
                .contains("REPLACE WITH TASK DESCRIPTION"),
            "{}",
            plan.project_contents
        );
        assert!(
            plan.ref_chapters_region
                .contains("No confident chapter source"),
            "{}",
            plan.ref_chapters_region
        );
        assert!(
            plan.project_task_line.contains("#prj")
                && plan.project_task_line.contains("#ref"),
            "{}",
            plan.project_task_line
        );
        assert!(
            plan.project_task_line.contains(
                "Read [[ref/books/four_thousand_weeks|Four Thousand Weeks]]!"
            ),
            "born owner carries the title: {}",
            plan.project_task_line
        );
        assert_eq!(plan.project_basename, "book_four_thousand_weeks.md");
        assert_eq!(
            plan.ref_parent_line,
            "parent: \"[[book_four_thousand_weeks]]\""
        );
        assert_eq!(plan.ref_embed_line, "![[book_four_thousand_weeks#^prj]]");
    }

    #[test]
    fn single_chapter_birth_is_ready_without_edges() {
        let single = outline(vec![chapter("Chapter 1", None, Some(18))]);
        let plan =
            plan_book_birth(&input(&single, false, false)).expect("plan");
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        assert_eq!(plan.chapters.len(), 1);
        let only = &plan.chapters[0];
        assert!(only.task_line.starts_with("- [ ] "), "{}", only.task_line);
        assert!(only.task_line.ends_with(" ^ch-01"), "{}", only.task_line);
        assert!(only.task_line.contains("[created::2026-12-09]"));
        assert!(only.depends_on_line.is_none());
        assert!(only.blocks_line.is_none());
        assert!(plan.ref_chapters_region.contains("1 chapter"));
        assert!(!plan.ref_chapters_region.contains("chapters ·"));
    }

    #[test]
    fn chapter_chain_uses_canonical_depends_on_and_blocks() {
        let many = outline(vec![
            chapter("Chapter 1", Some("Part I"), Some(30)),
            chapter("Chapter 2", Some("Part I"), Some(18)),
            chapter("Chapter 2", Some("Part II"), None),
            chapter("Conclusion", Some("Part II"), None),
        ]);
        assert!(many.confident);
        let plan = plan_book_birth(&input(&many, false, false)).expect("plan");
        assert_eq!(plan.chapters.len(), 4);
        // Duplicate titles still allocate unique task IDs.
        let mut ids: Vec<&str> = plan
            .chapters
            .iter()
            .map(|chapter| chapter.block_id.as_str())
            .collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 4);
        assert_eq!(plan.chapters[0].block_id, "ch-01");
        // Canonical production forms, hardcoded (not re-derived).
        assert_eq!(
            plan.chapters[1].depends_on_line.as_deref(),
            Some("\t- ⛓️ **DEPENDS ON:** [[#^ch-01]]")
        );
        assert_eq!(
            plan.chapters[0].blocks_line.as_deref(),
            Some("\t- 🧱 **BLOCKS:** [[#^ch-02]]")
        );
        assert!(
            plan.chapters[0].task_line.contains(" · 30 min"),
            "{}",
            plan.chapters[0].task_line
        );
        // Born-settled dependency projections: every chapter with a
        // dependent carries its vault-wide id, every dependent carries its
        // predecessor, placed exactly as reconcile would.
        assert!(
            plan.chapters[0]
                .task_line
                .contains("[id:: book_four_thousand_weeks__ch-01]"),
            "{}",
            plan.chapters[0].task_line
        );
        assert!(
            !plan.chapters[0].task_line.contains("[dependsOn::"),
            "{}",
            plan.chapters[0].task_line
        );
        assert!(
            plan.chapters[1]
                .task_line
                .contains("[id:: book_four_thousand_weeks__ch-02]")
                && plan.chapters[1]
                    .task_line
                    .contains("[dependsOn:: book_four_thousand_weeks__ch-01]"),
            "{}",
            plan.chapters[1].task_line
        );
        assert!(
            !plan.chapters[3].task_line.contains("[id::"),
            "{}",
            plan.chapters[3].task_line
        );
        assert!(
            plan.chapters[3].task_line.contains("[dependsOn::"),
            "{}",
            plan.chapters[3].task_line
        );
        for chapter in &plan.chapters {
            for line in chapter
                .depends_on_line
                .iter()
                .chain(chapter.blocks_line.iter())
            {
                assert!(
                    is_dependency_line(line) || is_blocks_line(line),
                    "{line}"
                );
            }
        }
        // Parts group catalog links while skipped matter stays out.
        assert!(plan.ref_chapters_region.contains("> ###### Part I"));
        assert!(plan.ref_chapters_region.contains("> ###### Part II"));
        assert!(
            !plan.ref_chapters_region.contains("BLOCKS:"),
            "{}",
            plan.ref_chapters_region
        );
        assert!(
            !plan.ref_chapters_region.contains("[[#^ch-"),
            "{}",
            plan.ref_chapters_region
        );
        for chapter in &plan.chapters {
            assert!(
                plan.ref_chapters_region.contains(&format!(
                    "[[book_four_thousand_weeks#^{}|",
                    chapter.block_id
                )),
                "{}",
                plan.ref_chapters_region
            );
        }
    }

    #[test]
    fn ancestor_blocking_closes_the_ready_lane() {
        let many = outline(vec![
            chapter("Chapter 1", None, None),
            chapter("Chapter 2", None, None),
        ]);
        let plan = plan_book_birth(&input(&many, true, false)).expect("plan");
        assert!(plan.project_task_line.starts_with("- [?] "));
        assert!(plan.chapters[0].task_line.starts_with("- [?] "));
        assert!(plan.chapters[1].task_line.starts_with("- [?] "));
        // Inherited-blocked births tag the owner and every open chapter.
        assert!(
            plan.project_task_line.contains("#prj_is_blocked"),
            "{}",
            plan.project_task_line
        );
        for chapter in &plan.chapters {
            assert!(
                chapter.task_line.contains("#prj_is_blocked"),
                "{}",
                chapter.task_line
            );
        }
        // Later chapters stay unstamped; only the first chapter carries
        // a creation stamp at birth.
        assert!(!plan.chapters[1].task_line.contains("[created::"));
        assert!(plan.chapters[0].task_line.contains("[created::2026-12-09]"));
    }

    fn birth_minute() -> chrono::NaiveDateTime {
        chrono::NaiveDateTime::parse_from_str(
            "2026-12-09 19:15:42",
            "%Y-%m-%d %H:%M:%S",
        )
        .expect("birth minute")
    }

    #[test]
    fn birth_minute_stamps_the_owner_and_first_chapter_only() {
        let many = outline(vec![
            chapter("Chapter 1", None, None),
            chapter("Chapter 2", None, None),
            chapter("Chapter 3", None, None),
        ]);
        let mut stamped = input(&many, false, false);
        stamped.birth_minute = Some(birth_minute());
        let plan = plan_book_birth(&stamped).expect("plan");
        let date_only =
            plan_book_birth(&input(&many, false, false)).expect("plan");
        // The `[created::D] #hide ^prj` tail takes the companion left of
        // `created`, the way the resolver reads it back.
        assert_eq!(
            plan.project_task_line,
            "- [ ] Read [[ref/books/four_thousand_weeks|Four Thousand Weeks]]! #task #prj #ref [type:: READ] [created_at:: 2026-12-09T19:15] [created::2026-12-09] #hide ^prj"
        );
        assert_eq!(
            crate::native::task_instants::task_instants(
                &plan.project_task_line
            )
            .created
            .and_then(|created| created.minute),
            Some(
                chrono::NaiveDateTime::parse_from_str(
                    "2026-12-09 19:15",
                    "%Y-%m-%d %H:%M",
                )
                .unwrap()
            )
        );
        assert_eq!(
            plan.chapters[0].task_line,
            date_only.chapters[0].task_line.replace(
                "[created::2026-12-09]",
                "[created_at:: 2026-12-09T19:15] [created::2026-12-09]"
            )
        );
        for (later, plain) in
            plan.chapters.iter().zip(&date_only.chapters).skip(1)
        {
            assert_eq!(later.task_line, plain.task_line);
        }
        assert!(plan.project_contents.contains(&plan.chapters[0].task_line));
        assert!(plan.project_contents.contains(&plan.project_task_line));
    }

    #[test]
    fn birth_minute_rides_blocked_and_terminal_births() {
        let many = outline(vec![
            chapter("Chapter 1", None, None),
            chapter("Chapter 2", None, None),
        ]);
        let mut blocked = input(&many, true, false);
        blocked.birth_minute = Some(birth_minute());
        let plan = plan_book_birth(&blocked).expect("plan");
        assert!(
            plan.project_task_line.contains(
                "[created_at:: 2026-12-09T19:15] [created::2026-12-09]"
            ),
            "{}",
            plan.project_task_line
        );
        assert!(
            plan.chapters[0].task_line.contains(
                "[created_at:: 2026-12-09T19:15] [created::2026-12-09]"
            ),
            "{}",
            plan.chapters[0].task_line
        );
        assert!(!plan.chapters[1].task_line.contains("created_at"));

        // A terminal birth's owner keeps its `created`, so it is stamped;
        // its chapters carry no `created` and so no companion.
        let mut terminal = input(&many, false, true);
        terminal.birth_minute = Some(birth_minute());
        let plan = plan_book_birth(&terminal).expect("plan");
        assert!(
            plan.project_task_line.contains(
                "[created_at:: 2026-12-09T19:15] [created::2026-12-09]"
            ),
            "{}",
            plan.project_task_line
        );
        assert!(!plan.project_task_line.contains("closed_at"));
        for chapter in &plan.chapters {
            assert!(!chapter.task_line.contains("created_at"));
        }

        // A minute on another day than `created` is refused: date-only.
        let mut other_day = input(&many, false, false);
        other_day.birth_minute = Some(
            chrono::NaiveDateTime::parse_from_str(
                "2026-12-10 08:00:00",
                "%Y-%m-%d %H:%M:%S",
            )
            .unwrap(),
        );
        let plan = plan_book_birth(&other_day).expect("plan");
        assert!(!plan.project_task_line.contains("created_at"));
        assert!(!plan.chapters[0].task_line.contains("created_at"));
    }

    #[test]
    fn non_default_reading_type_rides_every_task() {
        let many = outline(vec![
            chapter("Chapter 1", None, None),
            chapter("Chapter 2", None, None),
        ]);
        let mut shaped = input(&many, false, false);
        shaped.reading_type = "BUILD";
        let plan = plan_book_birth(&shaped).expect("plan");
        assert!(plan.project_contents.contains("task_type: BUILD"));
        assert!(plan.project_task_line.contains("[type:: BUILD]"));
        for chapter in &plan.chapters {
            assert!(chapter.task_line.contains("[type:: BUILD]"));
        }
    }

    #[test]
    fn terminal_birth_manufactures_no_open_work() {
        let many = outline(vec![
            chapter("Chapter 1", None, None),
            chapter("Chapter 2", None, None),
        ]);
        let plan = plan_book_birth(&input(&many, false, true)).expect("plan");
        assert!(plan.project_task_line.starts_with("- [x] "));
        for chapter in &plan.chapters {
            assert!(chapter.task_line.starts_with("- [x] "));
            assert!(chapter.depends_on_line.is_none());
            assert!(chapter.blocks_line.is_none());
        }
    }

    #[test]
    fn reread_identity_flows_into_filenames_and_links() {
        let single = outline(vec![chapter("Chapter 1", None, None)]);
        let mut shaped = input(&single, false, false);
        shaped.reference_stem = "four_thousand_weeks__v2";
        let plan = plan_book_birth(&shaped).expect("plan");
        assert_eq!(plan.project_basename, "book_four_thousand_weeks__v2.md");
        assert_eq!(
            plan.ref_parent_line,
            "parent: \"[[book_four_thousand_weeks__v2]]\""
        );
        assert_eq!(
            plan.ref_embed_line,
            "![[book_four_thousand_weeks__v2#^prj]]"
        );
    }

    #[test]
    fn chapters_span_covers_only_the_owned_callout() {
        let body = "# Title\n\n![[book_x#^prj]]\n\n## Chapters\n\n> [!chapters]+ Chapters\n> - [[book_x#^ch-01|Chapter 1]]\n\nReal surrounding prose.\n";
        let (start, end) =
            book_chapters_span(body).expect("owned chapters span");
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines[start], "## Chapters");
        assert!(lines[end].starts_with('>'));
        let stripped = strip_book_chapters_for_prose(body);
        assert!(!stripped.contains("[!chapters]"));
        assert!(stripped.contains("Real surrounding prose."));
        // An authored same-name heading without the signature survives.
        let authored =
            "# Title\n\n## Chapters\n\nMy hand-written reading log.\n";
        assert_eq!(book_chapters_span(authored), None);
        assert_eq!(strip_book_chapters_for_prose(authored), authored);
        // Fenced examples never open the span.
        let fenced =
            "# Title\n\n```md\n## Chapters\n\n> [!chapters]+ Chapters\n```\n";
        assert_eq!(book_chapters_span(fenced), None);
    }

    #[test]
    fn catalog_only_content_is_not_own_notes() {
        let body = "# Title\n\n![[book_x#^prj]]\n\n## Highlights\n\n<!-- highlights:begin -->\n\n<!-- highlights:end -->\n\n## Chapters\n\n> [!chapters]+ Chapters\n> - [[book_x#^ch-01|Chapter 1]]\n\nMy own synthesis.\n";
        let parts = crate::native::highlights_ref::split_note_body(body);
        assert!(!parts.own_notes.contains("[!chapters]"));
        assert!(parts.own_notes.contains("My own synthesis."));
    }

    #[test]
    fn parent_catalog_stage_uses_the_shared_planner() {
        let single = outline(vec![chapter("Chapter 1", None, None)]);
        let plan =
            plan_book_birth(&input(&single, false, false)).expect("plan");
        let area = "---\ntype: \"[[area]]\"\n---\n# Gtd\n".to_string();
        let mut notes = BTreeMap::new();
        notes.insert(PathBuf::from("gtd.md"), area);
        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("today");
        let index = NoteIndex::from_paths(notes.keys().cloned());
        let stage = plan_parent_catalog_for_birth(
            &notes,
            &index,
            today,
            "gtd",
            &plan.project_path,
            &plan.project_contents,
        )
        .expect("parent stage");
        let stage = stage.expect("new child stages a catalog edit");
        assert_eq!(stage.host, PathBuf::from("gtd.md"));
        assert!(stage.after.contains("book_four_thousand_weeks"));
        // A settled book project also hosts: the same planner stages a
        // second birth under the first book project.
        notes.insert(plan.project_path.clone(), plan.project_contents.clone());
        let second = outline(vec![chapter("Chapter 1", None, None)]);
        let mut second_input = input(&second, false, false);
        second_input.reference_stem = "other_book";
        second_input.parent_route = "book_four_thousand_weeks";
        let second_plan = plan_book_birth(&second_input).expect("plan");
        let second_index = NoteIndex::from_paths(notes.keys().cloned());
        let second_stage = plan_parent_catalog_for_birth(
            &notes,
            &second_index,
            today,
            "book_four_thousand_weeks",
            &second_plan.project_path,
            &second_plan.project_contents,
        )
        .expect("project parent stage");
        let second_stage = second_stage.expect("project host stages an edit");
        assert_eq!(
            second_stage.host,
            PathBuf::from("book_four_thousand_weeks.md")
        );
        assert!(second_stage.after.contains("book_other_book"));
    }
}
