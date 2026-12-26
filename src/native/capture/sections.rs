//! Markdown section/task/bullet insertion and line spans.
use super::*;

use std::collections::BTreeSet;

use crate::native::capture_language::place::{
    find_key_near_duplicate, format_notebook_section_create_title, place_key,
    PlaceCandidate,
};
use crate::native::projects::{frontmatter_is_prose, parse_frontmatter};
use crate::native::prose::{
    heading_identity, heading_plain_identity, is_footnote_def, is_list_item,
    is_thematic_break,
};

#[cfg(test)]
pub(super) fn parse_capture_text(
    raw_text: &str,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
) -> Result<ParsedCaptureText, CaptureError> {
    parse_capture_text_with_options(
        raw_text,
        forced_route,
        forced_section,
        &capture_language::CaptureParseOptions::routing_off(),
    )
}

/// Run the shared capture grammar and re-wrap its message as this command's
/// usage error, which owns the exit code `bob capture` reports.
#[cfg(test)]
pub(super) fn parse_capture_text_with_options(
    raw_text: &str,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &capture_language::CaptureParseOptions<'_>,
) -> Result<ParsedCaptureText, CaptureError> {
    capture_language::parse_capture_text_with_options(
        raw_text,
        forced_route,
        forced_section,
        options,
    )
    .map_err(CaptureError::usage)
}

pub(super) fn parse_capture_draft_with_options(
    raw_text: &str,
    forced_route: Option<&str>,
    forced_section: Option<&str>,
    options: &capture_language::CaptureParseOptions<'_>,
) -> Result<capture_language::ParsedCaptureDraft, CaptureError> {
    capture_language::parse_capture_draft_with_options_coded(
        raw_text,
        forced_route,
        forced_section,
        options,
    )
    .map_err(|error| {
        let mut capture_error = match error.code {
            Some(code) => CaptureError::usage_code(error.message, code),
            None => CaptureError::usage(error.message),
        };
        if let (Some(item), Some(span)) = (error.item, error.span) {
            capture_error = capture_error.with_item_span(item, span);
        }
        capture_error
    })
}

/// A task block written into a note.
pub(super) struct TaskInsertion {
    pub(super) updated: String,
    pub(super) placement: Placement,
    /// 0-based line of the task in `updated`.
    pub(super) line: usize,
}

pub(crate) fn insert_task_line(
    contents: &str,
    task_line: &str,
) -> (String, Placement) {
    let insertion = insert_task_block(contents, task_line);
    (insertion.updated, insertion.placement)
}

/// [`insert_task_line`], and where the block went.
pub(super) fn insert_task_block(
    contents: &str,
    task_line: &str,
) -> TaskInsertion {
    let insert = |index: usize, addition: &str, placement: Placement| {
        let blank = addition.trim_start_matches(['\r', '\n']);
        let above = &addition[..addition.len() - blank.len()];
        let breaks = |text: &str| text.matches('\n').count();
        TaskInsertion {
            updated: insert_at(contents, index, addition),
            placement,
            line: breaks(&contents[..index]) + breaks(above),
        }
    };
    let lines = line_spans(contents);
    if let Some(section) = tasks_section(&lines) {
        let index = last_task_block_insert_index_in_range(
            &lines,
            section.start_line,
            section.end_line,
        )
        .unwrap_or(section.heading_end);
        let addition = if index == section.heading_end {
            empty_section_insertion_text(contents, index, task_line)
        } else {
            insertion_text(contents, index, task_line)
        };
        return insert(index, &addition, Placement::Inserted);
    }

    let Some(index) =
        last_task_block_insert_index_in_range(&lines, 0, lines.len())
    else {
        let addition = insertion_text(contents, contents.len(), task_line);
        return insert(contents.len(), &addition, Placement::Appended);
    };

    let addition = insertion_text(contents, index, task_line);
    insert(index, &addition, Placement::Inserted)
}

pub(crate) fn insert_at(
    contents: &str,
    index: usize,
    addition: &str,
) -> String {
    let mut updated = String::with_capacity(contents.len() + addition.len());
    updated.push_str(&contents[..index]);
    updated.push_str(addition);
    updated.push_str(&contents[index..]);
    updated
}

pub(super) fn insertion_text(
    contents: &str,
    index: usize,
    line: &str,
) -> String {
    let ending = document_line_ending(contents);
    let line = line.replace('\n', ending);
    let needs_leading_newline = index > 0 && !contents[..index].ends_with('\n');
    if needs_leading_newline {
        format!("{ending}{line}{ending}")
    } else {
        format!("{line}{ending}")
    }
}

pub(crate) fn empty_section_insertion_text(
    contents: &str,
    index: usize,
    line: &str,
) -> String {
    let ending = document_line_ending(contents);
    let line = line.replace('\n', ending);
    if index > 0 && contents[..index].ends_with('\n') {
        format!("{ending}{line}{ending}")
    } else {
        format!("{ending}{ending}{line}{ending}")
    }
}

/// `contents` with `## {title}` appended as its last line, one blank line
/// below any existing text. Extra trailing blank lines stay, and the
/// heading uses the document's line ending. The result always ends in
/// exactly `## {title}{ending}`; callers validate the title and place their
/// own payload below it.
pub(crate) fn append_h2_at_end(contents: &str, title: &str) -> String {
    let ending = document_line_ending(contents);
    let double = format!("{ending}{ending}");
    let separator = if contents.is_empty() || contents.ends_with(&double) {
        ""
    } else if contents.ends_with(ending) {
        ending
    } else {
        double.as_str()
    };
    format!("{contents}{separator}## {title}{ending}")
}

pub(crate) fn document_line_ending(contents: &str) -> &'static str {
    if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

pub(super) fn last_task_block_insert_index_in_range(
    lines: &[LineSpan<'_>],
    start_line: usize,
    end_line: usize,
) -> Option<usize> {
    let mut last_index = None;
    for (index, line) in lines[start_line..end_line].iter().enumerate() {
        if is_top_level_task_line(line.text) {
            last_index = Some(task_block_end(lines, start_line + index));
        }
    }
    last_index
}

/// A planned section-bullet write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BulletInsertion {
    pub(super) updated: String,
    pub(super) placement: Placement,
    /// Title of the `##` heading this write appends, when the selector
    /// matched no eligible heading.
    pub(super) created_section: Option<String>,
}

/// Plan one bullet block under the section `selector` names.
///
/// An eligible heading always wins, in the match order of
/// [`target_bullet_section`]. A selector that matches none appends
/// `## Title` at the end of the note, or refuses with a stable code when
/// that heading belongs to Bob, looks like a typo, or would not read back as
/// the section the selector names. A bare marker (no selector) never creates:
/// with no eligible heading it writes above the first one, after any
/// frontmatter. `note_label` names the note in messages.
pub(super) fn plan_bullet_insertion(
    contents: &str,
    bullet_line: &str,
    selector: Option<&str>,
    exact: bool,
    note_label: &str,
) -> Result<BulletInsertion, CaptureError> {
    let note = BulletNote::scan(contents);
    let section = note.target(selector, exact);

    if let (None, Some(selector)) = (section.heading_end, selector) {
        let created = plan_new_section(&note, selector, exact, note_label)?;
        let end = created.contents.len();
        let addition =
            empty_section_insertion_text(&created.contents, end, bullet_line);
        return Ok(BulletInsertion {
            updated: insert_at(&created.contents, end, &addition),
            placement: Placement::Appended,
            created_section: Some(created.title),
        });
    }

    let heading_line = section
        .heading_end
        .and_then(|_| section.start_line.checked_sub(1));
    let Some(slot) = bullet_slot(
        &note.lines,
        heading_line,
        section.start_line..section.end_line,
    ) else {
        let index = section.insertion_start;
        let addition = insertion_text(contents, index, bullet_line);
        let placement = if index >= contents.len() {
            Placement::Appended
        } else {
            Placement::Inserted
        };
        return Ok(BulletInsertion {
            updated: insert_at(contents, index, &addition),
            placement,
            created_section: None,
        });
    };
    let mut addition = if slot.below_heading {
        empty_section_insertion_text(contents, slot.offset, bullet_line)
    } else {
        insertion_text(contents, slot.offset, bullet_line)
    };
    if slot.above_text {
        addition.push_str(document_line_ending(contents));
    }
    Ok(BulletInsertion {
        updated: insert_at(contents, slot.offset, &addition),
        placement: Placement::Inserted,
        created_section: None,
    })
}

/// Where the next bullet of a section goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BulletSlot {
    pub(crate) offset: usize,
    /// The section has no top-level bullet, so this one goes right under the
    /// heading, below a blank line.
    pub(crate) below_heading: bool,
    /// Text starts on the next line. Without a blank line above it, Markdown
    /// reads it as part of the new bullet.
    pub(crate) above_text: bool,
}

/// The slot after the last top-level bullet in `body`, or right under the
/// heading. `None` without either.
fn bullet_slot(
    lines: &[LineSpan<'_>],
    heading_line: Option<usize>,
    mut body: std::ops::Range<usize>,
) -> Option<BulletSlot> {
    let last_bullet =
        body.rfind(|line| is_top_level_bullet_line(lines[*line].text));
    let next = match last_bullet {
        Some(bullet) => item_end_line(lines, bullet),
        None => heading_line? + 1,
    };
    Some(BulletSlot {
        offset: lines[next - 1].end,
        below_heading: last_bullet.is_none(),
        above_text: lines
            .get(next)
            .is_some_and(|line| continues_item_above(line.text)),
    })
}

/// Where plain capture writes a bullet below the heading on `heading_line`,
/// above the next heading of any level.
pub(crate) fn bullet_slot_below_heading(
    contents: &str,
    heading_line: usize,
) -> BulletSlot {
    let lines = line_spans(contents);
    let end_line = markdown_headings(&lines)
        .iter()
        .map(|heading| heading.line_index)
        .find(|line| *line > heading_line)
        .unwrap_or(lines.len());
    bullet_slot(&lines, Some(heading_line), heading_line + 1..end_line)
        .expect("a heading always has a slot")
}

/// The section of a note that a bullet selector names, for writers outside
/// capture that must agree with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NamedSection {
    /// The heading as the note has it, or the title a write creates.
    pub(crate) title: String,
    /// The lines under the heading, up to the next one. `None` when the
    /// note has no such section.
    pub(crate) body: Option<std::ops::Range<usize>>,
}

/// Find the section that [`insert_bullets_in_section`] writes to, or refuse
/// as it would.
pub(crate) fn find_bullet_section(
    contents: &str,
    selector: &str,
    exact: bool,
    note_label: &str,
) -> Result<NamedSection, CaptureError> {
    let note = BulletNote::scan(contents);
    let section = note.target(Some(selector), exact);
    let heading_line = section
        .heading_end
        .and_then(|_| section.start_line.checked_sub(1));
    let heading = note
        .headings
        .iter()
        .find(|heading| Some(heading.line_index) == heading_line);
    match heading {
        Some(heading) => Ok(NamedSection {
            title: heading.title.to_string(),
            body: Some(section.start_line..section.end_line),
        }),
        None => Ok(NamedSection {
            title: plan_new_section(&note, selector, exact, note_label)?.title,
            body: None,
        }),
    }
}

/// Write one block of bullets where `@note#selector` capture writes them.
pub(crate) fn insert_bullets_in_section(
    contents: &str,
    block: &str,
    selector: &str,
    exact: bool,
    note_label: &str,
) -> Result<String, CaptureError> {
    plan_bullet_insertion(contents, block, Some(selector), exact, note_label)
        .map(|insertion| insertion.updated)
}

/// One note's headings, scanned once for matching and refusals.
struct BulletNote<'a> {
    contents: &'a str,
    lines: Vec<LineSpan<'a>>,
    headings: Vec<MarkdownHeading<'a>>,
    prose: bool,
    reserved: BTreeSet<usize>,
}

impl<'a> BulletNote<'a> {
    fn scan(contents: &'a str) -> Self {
        let lines = line_spans(contents);
        let headings = markdown_headings(&lines);
        Self {
            contents,
            prose: destination_is_prose(contents),
            reserved: task_status_groups::reserved_group_heading_lines(
                contents,
            ),
            lines,
            headings,
        }
    }

    fn target(&self, selector: Option<&str>, exact: bool) -> MarkdownSection {
        target_bullet_section(
            &self.lines,
            &self.headings,
            selector,
            exact,
            self.prose,
            &self.reserved,
        )
    }

    /// Heading line of the section `selector` resolves to, or `None` when
    /// no eligible heading matches.
    fn resolved_heading_line(
        &self,
        selector: &str,
        exact: bool,
    ) -> Option<usize> {
        let section = self.target(Some(selector), exact);
        section.heading_end?;
        Some(section.start_line.saturating_sub(1))
    }

    /// The first heading in document order that `selector` misses by one
    /// edit, among headings a section bullet may target.
    fn one_edit_heading(&self, selector: &str) -> Option<&'a str> {
        let keys = selector_keys(selector);
        self.headings
            .iter()
            .filter(|heading| is_bullet_section(heading, &self.reserved))
            .find(|heading| {
                let title = place_key(heading.title);
                keys.iter().any(|key| {
                    note_tasks::bounded_levenshtein(key, &title, 1).is_some()
                })
            })
            .map(|heading| heading.title)
    }

    /// The `Tasks` or generated status-group heading `selector` shortens or
    /// misses by one edit. These are the headings the matcher skips.
    fn near_task_heading(&self, selector: &str) -> Option<String> {
        let skipped = self
            .headings
            .iter()
            .filter(|heading| is_task_heading(heading, &self.reserved))
            .map(|heading| {
                PlaceCandidate::new(
                    heading.title,
                    heading.title,
                    capture_language::selector_slug(heading.title),
                    heading.line_index,
                )
            })
            .collect::<Vec<_>>();
        find_key_near_duplicate(&skipped, selector)
            .map(|heading| heading.title.clone())
    }
}

/// Case-folded keys of an unquoted selector: as typed, and with each hyphen
/// read as a space.
fn selector_keys(selector: &str) -> [String; 2] {
    [place_key(selector), place_key(&selector.replace('-', " "))]
}

/// A note with its new, still empty `## {title}` section at the end.
struct NewSection {
    contents: String,
    title: String,
}

/// Create the section a missed `selector` names, or refuse. The caller has
/// already established that no eligible heading matches.
fn plan_new_section(
    note: &BulletNote<'_>,
    selector: &str,
    exact: bool,
    note_label: &str,
) -> Result<NewSection, CaptureError> {
    let title = if exact {
        selector.to_string()
    } else {
        format_notebook_section_create_title(selector)
    };
    // A blank key is a prefix of every heading, so this comes before any
    // near-miss check.
    if title.trim().is_empty() || title.contains(['\r', '\n']) {
        return Err(section_unwritable(format!(
            "cannot create a section in {note_label} from `{}`: a section \
             title must be one nonblank line",
            selector.escape_debug()
        )));
    }

    let title_key = place_key(&title);
    if let Some(error) =
        generated_catalog_refusal(note, selector, exact, &title_key)
    {
        return Err(error);
    }
    if capture_drawers::is_structural_h2_key(&title_key)
        || capture_drawers::is_reserved_drawer_key(&title_key)
    {
        return Err(section_reserved(format!(
            "`## {title}` is managed by Bob, so capture never creates it in \
             {note_label}; pick another section name"
        )));
    }
    if !exact {
        let quoted = || quoted_section_hint(note, &title, note_label);
        if let Some(managed) = note.near_task_heading(selector) {
            return Err(section_reserved(format!(
                "no section `{selector}` in {note_label}, and Bob manages the \
                 nearby `{managed}` heading. Pick another section name{}",
                quoted()
                    .map(|hint| format!(", or {hint}"))
                    .unwrap_or_default()
            )));
        }
        if let Some(near) = note.one_edit_heading(selector) {
            return Err(CaptureError::usage_code(
                format!(
                    "no section `{selector}` in {note_label}. Did you mean \
                     `{near}`?{}",
                    quoted()
                        .map(|hint| format!(" To add a section, {hint}"))
                        .unwrap_or_default()
                ),
                "section_near_miss",
            ));
        }
    }

    let contents = append_h2_at_end(note.contents, &title);
    if !reads_back_as_section(&contents, &title, selector, exact) {
        return Err(section_unwritable(format!(
            "cannot create `## {title}` in {note_label}: the new heading \
             would not read back as section `{selector}`; close any open \
             code fence or frontmatter, or pick another title"
        )));
    }
    Ok(NewSection { contents, title })
}

/// Whether the last line of `contents` is an H2 titled `title` that
/// `selector` resolves to.
fn reads_back_as_section(
    contents: &str,
    title: &str,
    selector: &str,
    exact: bool,
) -> bool {
    let note = BulletNote::scan(contents);
    let Some(last_line) = note.lines.len().checked_sub(1) else {
        return false;
    };
    note.headings.last().is_some_and(|heading| {
        heading.line_index == last_line
            && heading.level == 2
            && heading.title == title
    }) && note.resolved_heading_line(selector, exact) == Some(last_line)
}

/// How to create `title` on purpose, or `None` when even the quoted
/// spelling would reach another heading or be refused.
fn quoted_section_hint(
    note: &BulletNote<'_>,
    title: &str,
    note_label: &str,
) -> Option<String> {
    let creates = note.resolved_heading_line(title, true).is_none()
        && plan_new_section(note, title, true, note_label).is_ok();
    creates.then(|| {
        format!(
            "write `#\"{}\"` to create `## {title}`",
            quote_escape(title)
        )
    })
}

fn section_reserved(message: String) -> CaptureError {
    CaptureError::usage_code(message, "section_reserved")
}

fn section_unwritable(message: String) -> CaptureError {
    CaptureError::usage_code(message, "section_unwritable")
}

/// A Markdown section the bullet capture can target.
///
/// `heading_end` is the byte offset just past the heading line, or `None` for
/// the zeroth (pre-heading) section. `start_line`/`end_line` bound the section
/// body for bullet scanning, and `insertion_start` is where an empty zeroth
/// section receives its first bullet.
#[derive(Debug, Clone, Copy)]
pub(super) struct MarkdownSection {
    pub(super) heading_end: Option<usize>,
    pub(super) start_line: usize,
    pub(super) end_line: usize,
    pub(super) insertion_start: usize,
}

/// The section a bullet selector matches: the only matcher behind capture
/// writes and section completion. `heading_end: None` means no eligible
/// heading matched; the span is then the text above the first heading, which
/// only a bare marker writes to. A named miss goes through
/// [`plan_new_section`] instead.
fn target_bullet_section(
    lines: &[LineSpan<'_>],
    headings: &[MarkdownHeading<'_>],
    section_prefix: Option<&str>,
    exact: bool,
    prose: bool,
    reserved: &BTreeSet<usize>,
) -> MarkdownSection {
    // Prefer the first matching non-H1 heading, falling back to the first
    // matching H1 heading only when no non-H1 heading matches.
    let find_preferred = |predicate: &dyn Fn(&MarkdownHeading<'_>) -> bool| {
        headings
            .iter()
            .position(|heading| heading.level != 1 && predicate(heading))
            .or_else(|| {
                headings.iter().position(|heading| {
                    heading.level == 1 && predicate(heading)
                })
            })
    };
    let bullet =
        |heading: &MarkdownHeading<'_>| is_bullet_section(heading, reserved);
    let raw = |heading: &MarkdownHeading<'_>| {
        bullet(heading)
            && raw_heading_matches(heading.title, section_prefix, exact)
    };
    let identity = |heading: &MarkdownHeading<'_>| {
        prose
            && bullet(heading)
            && section_prefix.is_some_and(|selector| {
                prose_heading_matches(heading.title, selector, exact)
            })
    };
    // Raw title, then article identity, then (non-exact only) whole-slug
    // equality, then slug-prefix. Exact selectors never slug-match.
    let mut target = find_preferred(&raw).or_else(|| find_preferred(&identity));
    if target.is_none() && !exact {
        let slug_eq = |heading: &MarkdownHeading<'_>| {
            bullet(heading)
                && section_prefix.is_some_and(|selector| {
                    slug_heading_matches(heading.title, selector, true)
                })
        };
        let slug_prefix = |heading: &MarkdownHeading<'_>| {
            bullet(heading)
                && section_prefix.is_some_and(|selector| {
                    slug_heading_matches(heading.title, selector, false)
                })
        };
        target =
            find_preferred(&slug_eq).or_else(|| find_preferred(&slug_prefix));
    }

    match target {
        Some(pos) => {
            let heading_index = headings[pos].line_index;
            let heading_end = lines[heading_index].end;
            let end_line = headings
                .get(pos + 1)
                .map(|heading| heading.line_index)
                .unwrap_or(lines.len());
            MarkdownSection {
                heading_end: Some(heading_end),
                start_line: heading_index + 1,
                end_line,
                insertion_start: heading_end,
            }
        }
        None => {
            let (start_line, insertion_start) = match frontmatter_span(lines) {
                Some((line_after, byte_end)) => (line_after, byte_end),
                None => (0, 0),
            };
            let end_line = headings
                .first()
                .map(|heading| heading.line_index)
                .unwrap_or(lines.len());
            MarkdownSection {
                heading_end: None,
                start_line,
                end_line,
                insertion_start,
            }
        }
    }
}

/// Whether `title` matches a bullet capture's section selector at the raw
/// title or article-identity tiers. A bare marker (no selector) matches
/// every heading; otherwise exact selectors compare the whole title case
/// insensitively, and prefix selectors compare against the start of `title`
/// case insensitively. Article notes also match on heading identity after
/// the raw-title comparison. Slug matching is a later tier in
/// [`target_bullet_section`] and is not part of this check.
#[cfg(test)]
pub(super) fn heading_matches_bullet_selector(
    title: &str,
    section_prefix: Option<&str>,
    exact: bool,
    prose: bool,
) -> bool {
    raw_heading_matches(title, section_prefix, exact)
        || prose
            && section_prefix.is_some_and(|selector| {
                prose_heading_matches(title, selector, exact)
            })
}

fn raw_heading_matches(
    title: &str,
    section_prefix: Option<&str>,
    exact: bool,
) -> bool {
    match section_prefix {
        None => true,
        Some(selector) => {
            let title = title.to_lowercase();
            let selector = selector.to_lowercase();
            if exact {
                title == selector
            } else {
                title.starts_with(&selector)
            }
        }
    }
}

fn destination_is_prose(contents: &str) -> bool {
    parse_frontmatter(contents)
        .is_some_and(|frontmatter| frontmatter_is_prose(&frontmatter))
}

fn prose_heading_matches(title: &str, selector: &str, exact: bool) -> bool {
    let heading = [heading_identity(title), heading_plain_identity(title)];
    let selector =
        [heading_identity(selector), heading_plain_identity(selector)];
    if exact {
        heading.iter().any(|heading| {
            !heading.is_empty()
                && selector.iter().any(|selector| heading == selector)
        })
    } else {
        selector.iter().any(|selector| {
            !selector.is_empty()
                && heading
                    .iter()
                    .any(|heading| heading.starts_with(selector.as_str()))
        })
    }
}

fn slug_heading_matches(title: &str, selector: &str, exact: bool) -> bool {
    let title_slug = capture_language::selector_slug(title);
    let selector_slug = capture_language::selector_slug(selector);
    if title_slug.is_empty() || selector_slug.is_empty() {
        return false;
    }
    if exact {
        title_slug == selector_slug
    } else {
        title_slug.starts_with(&selector_slug)
    }
}

/// Heading line of the section `selector` resolves to, or `None` when no
/// eligible heading matches.
fn resolved_bullet_heading_line(
    contents: &str,
    selector: &str,
    exact: bool,
) -> Option<usize> {
    BulletNote::scan(contents).resolved_heading_line(selector, exact)
}

fn quote_escape(title: &str) -> String {
    title.replace('\\', "\\\\").replace('"', "\\\"")
}

fn unquoted_selector_spelling(title: &str) -> bool {
    !title.is_empty()
        && !title.chars().any(char::is_whitespace)
        && !title.starts_with('"')
        && !title.starts_with('“')
}

/// Replacement a section-completion row inserts for `title` at
/// `heading_line_index`: the raw title when it is one unquoted selector
/// that resolves back to this heading, else the hyphen slug when that
/// spelling is also unquoted-safe and round-trips, else a quoted
/// `"Title"` with `"` and `\` escaped when the decoded title reaches
/// this heading as an exact selector. `None` when no offered spelling
/// can address this heading (duplicate titles, an H1 shadowed by a
/// non-H1 match).
fn section_selector_replacement(
    contents: &str,
    heading_line_index: usize,
    title: &str,
) -> Option<String> {
    if unquoted_selector_spelling(title)
        && resolved_bullet_heading_line(contents, title, false)
            == Some(heading_line_index)
    {
        return Some(title.to_string());
    }
    let slug = capture_language::selector_slug(title);
    if unquoted_selector_spelling(&slug)
        && resolved_bullet_heading_line(contents, &slug, false)
            == Some(heading_line_index)
    {
        return Some(slug);
    }
    if resolved_bullet_heading_line(contents, title, true)
        == Some(heading_line_index)
    {
        return Some(format!("\"{}\"", quote_escape(title)));
    }
    None
}

/// One non-`Tasks` heading offered as a section-completion row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionCompletionRow {
    pub(crate) title: String,
    pub(crate) level: usize,
    pub(crate) replacement: String,
}

/// Ranked section-completion rows for `contents`: title prefix or slug
/// prefix first, then title substring, each group in document order. Each
/// `replacement` round-trips through [`target_bullet_section`] to the same
/// heading; unreachable headings are omitted.
pub(crate) fn section_completion_rows(
    contents: &str,
    query: &str,
) -> Vec<SectionCompletionRow> {
    let reserved = task_status_groups::reserved_group_heading_lines(contents);
    let lines = line_spans(contents);
    let headings: Vec<SectionCompletionRow> = markdown_headings(&lines)
        .into_iter()
        .filter(|heading| is_bullet_section(heading, &reserved))
        .filter_map(|heading| {
            section_selector_replacement(
                contents,
                heading.line_index,
                heading.title,
            )
            .map(|replacement| SectionCompletionRow {
                replacement,
                title: heading.title.to_string(),
                level: heading.level,
            })
        })
        .collect();
    rank_section_rows(headings, query)
}

fn rank_section_rows(
    rows: Vec<SectionCompletionRow>,
    query: &str,
) -> Vec<SectionCompletionRow> {
    if query.is_empty() {
        return rows;
    }
    let query_lower = query.to_lowercase();
    let query_slug = capture_language::selector_slug(query);
    let mut prefix = Vec::new();
    let mut substring = Vec::new();
    for row in rows {
        let title_lower = row.title.to_lowercase();
        let slug = capture_language::selector_slug(&row.title);
        let is_prefix = title_lower.starts_with(&query_lower)
            || (!query_slug.is_empty() && slug.starts_with(&query_slug));
        if is_prefix {
            prefix.push(row);
        } else if title_lower.contains(&query_lower) {
            substring.push(row);
        }
    }
    prefix.extend(substring);
    prefix
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SectionHeading {
    pub(crate) title: String,
    pub(crate) level: usize,
}

/// ATX headings capture can target as bullet sections: every heading except
/// `Tasks` and the generated status-group headings below a `Tasks` heading.
pub(crate) fn non_tasks_section_headings(
    contents: &str,
) -> Vec<SectionHeading> {
    let reserved = task_status_groups::reserved_group_heading_lines(contents);
    let lines = line_spans(contents);
    markdown_headings(&lines)
        .into_iter()
        .filter(|heading| is_bullet_section(heading, &reserved))
        .map(|heading| SectionHeading {
            title: heading.title.to_string(),
            level: heading.level,
        })
        .collect()
}

fn is_bullet_section(
    heading: &MarkdownHeading<'_>,
    reserved: &BTreeSet<usize>,
) -> bool {
    !is_task_heading(heading, reserved)
        && !is_generated_catalog_heading(heading)
}

/// `Tasks`, or a generated status group below it.
fn is_task_heading(
    heading: &MarkdownHeading<'_>,
    reserved: &BTreeSet<usize>,
) -> bool {
    heading.title == "Tasks" || reserved.contains(&heading.line_index)
}

/// Bob-written catalog headings belong to their catalog sync command, so they
/// are never bullet targets or completion rows.
fn is_generated_catalog_heading(heading: &MarkdownHeading<'_>) -> bool {
    heading.level == 2
        && crate::native::host_catalog::GENERATED_CATALOGS
            .iter()
            .any(|spec| heading.title == spec.heading)
}

/// The refusal for a missed `selector` that can only mean a generated
/// catalog: it names a catalog heading in this note, or it would create one
/// (`title_key` is the new title's key), which only the catalog's own sync
/// command may do.
fn generated_catalog_refusal(
    note: &BulletNote<'_>,
    selector: &str,
    exact: bool,
    title_key: &str,
) -> Option<CaptureError> {
    let specifications = [
        (
            &crate::native::host_catalog::AREAS,
            "`## Areas` is the generated sub-area catalog (written by \
             `bob areas sync`) and is not a section target; pick another \
             section, or capture into one of its areas",
            "areas_section_generated",
        ),
        (
            &crate::native::host_catalog::NOTEBOOKS,
            "`## Notebooks` is the generated notebook catalog (written by \
             `bob notebooks sync`) and is not a section target; pick another \
             section, or capture into one of its notebooks",
            "notebooks_section_generated",
        ),
        (
            &crate::native::host_catalog::ALBUMS,
            "`## Albums` is the generated album catalog (written by \
             `bob albums sync`) and is not a section target; pick another \
             section, or capture into one of its albums",
            "albums_section_generated",
        ),
        (
            &crate::native::host_catalog::PROJECTS,
            "`## Projects` is the generated sub-project catalog (written by \
             `bob projects sync`) and is not a section target; pick another \
             section, or capture into one of its projects",
            "projects_section_generated",
        ),
    ];
    specifications
        .into_iter()
        .find(|(spec, _, _)| {
            let named_here = note.headings.iter().any(|heading| {
                heading.level == 2
                    && heading.title == spec.heading
                    && (raw_heading_matches(
                        heading.title,
                        Some(selector),
                        exact,
                    ) || slug_heading_matches(
                        heading.title,
                        selector,
                        exact,
                    ))
            });
            named_here || place_key(spec.heading) == title_key
        })
        .map(|(_, message, code)| CaptureError::usage_code(message, code))
}

pub(super) fn is_top_level_bullet_line(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("- ") else {
        return false;
    };
    !is_checkbox_marker(rest)
}

pub(super) fn is_checkbox_marker(after_dash: &str) -> bool {
    let mut chars = after_dash.chars();
    chars.next() == Some('[')
        && chars.next().is_some()
        && chars.next() == Some(']')
}

/// An ATX heading discovered while scanning a note.
///
/// `line_index` is the heading's line, `level` is its ATX level (number of
/// leading `#`), and `title` is the stripped heading text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MarkdownHeading<'a> {
    pub(crate) line_index: usize,
    pub(crate) level: usize,
    pub(crate) title: &'a str,
}

/// Collect every ATX heading, skipping YAML frontmatter and fenced code blocks.
pub(crate) fn markdown_headings<'a>(
    lines: &[LineSpan<'a>],
) -> Vec<MarkdownHeading<'a>> {
    let mut headings = Vec::new();
    let mut in_frontmatter = false;
    let mut fence = None;

    for (index, line) in lines.iter().enumerate() {
        if index == 0 && line.text.trim() == "---" {
            in_frontmatter = true;
            continue;
        }

        if in_frontmatter {
            if line.text.trim() == "---" {
                in_frontmatter = false;
            }
            continue;
        }

        if let Some(open_fence) = fence {
            if closes_fence(line.text, open_fence) {
                fence = None;
            }
            continue;
        }

        if let Some(open_fence) = fence_marker(line.text) {
            fence = Some(open_fence);
            continue;
        }

        if let Some((level, title)) = markdown::atx_heading(line.text) {
            headings.push(MarkdownHeading {
                line_index: index,
                level,
                title,
            });
        }
    }

    headings
}

/// Byte span of YAML frontmatter as `(line_after, end_byte)` when the document
/// opens with a closed `---` block.
pub(super) fn frontmatter_span(
    lines: &[LineSpan<'_>],
) -> Option<(usize, usize)> {
    if lines.first().map(|line| line.text.trim()) != Some("---") {
        return None;
    }

    lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, line)| line.text.trim() == "---")
        .map(|(index, line)| (index + 1, line.end))
}

#[derive(Debug, Clone, Copy)]
pub(super) struct TasksSection {
    pub(super) heading_end: usize,
    pub(super) start_line: usize,
    pub(super) end_line: usize,
}

pub(super) fn tasks_section(lines: &[LineSpan<'_>]) -> Option<TasksSection> {
    let headings = markdown_headings(lines);
    let pos = headings
        .iter()
        .position(|heading| heading.title == "Tasks")?;
    let heading_index = headings[pos].line_index;
    let end_line = headings
        .get(pos + 1)
        .map(|heading| heading.line_index)
        .unwrap_or(lines.len());
    Some(TasksSection {
        heading_end: tasks_heading_end_after_badge_row(lines, heading_index),
        start_line: heading_index + 1,
        end_line,
    })
}

pub(super) fn tasks_heading_end_after_badge_row(
    lines: &[LineSpan<'_>],
    heading_index: usize,
) -> usize {
    let mut heading_end = lines[heading_index].end;
    let mut index = heading_index + 1;
    if index < lines.len()
        && task_status_groups::is_legacy_badge_marker(lines[index].text)
    {
        heading_end = lines[index].end;
        index += 1;
    }
    if index < lines.len()
        && task_status_groups::is_badge_row(lines[index].text)
    {
        heading_end = lines[index].end;
    }
    heading_end
}

/// Byte offset just below the first level-two `## Tasks` heading, past its
/// generated status-count row. Frontmatter and fenced lines never match.
///
/// Stricter than [`tasks_section`], which accepts a `Tasks` heading at any
/// level and could therefore answer with a nested `### Tasks`.
pub(crate) fn h2_tasks_body_start(contents: &str) -> Option<usize> {
    let lines = line_spans(contents);
    markdown_headings(&lines)
        .into_iter()
        .find(|heading| heading.level == 2 && heading.title == "Tasks")
        .map(|heading| {
            tasks_heading_end_after_badge_row(&lines, heading.line_index)
        })
}

#[derive(Debug, Clone, Copy)]
pub(super) struct FenceMarker {
    pub(super) character: u8,
    pub(super) length: usize,
}

pub(super) fn fence_marker(line: &str) -> Option<FenceMarker> {
    let (marker, _) = fence_sequence(line)?;
    Some(marker)
}

pub(super) fn closes_fence(line: &str, open_fence: FenceMarker) -> bool {
    let Some((marker, remainder)) = fence_sequence(line) else {
        return false;
    };

    marker.character == open_fence.character
        && marker.length >= open_fence.length
        && remainder.trim().is_empty()
}

pub(super) fn fence_sequence(line: &str) -> Option<(FenceMarker, &str)> {
    let line = markdown_indented_line(line)?;
    let bytes = line.as_bytes();
    let character = *bytes.first()?;
    if !matches!(character, b'`' | b'~') {
        return None;
    }

    let length = bytes.iter().take_while(|byte| **byte == character).count();
    if length < 3 {
        return None;
    }

    Some((FenceMarker { character, length }, &line[length..]))
}

pub(super) fn markdown_indented_line(line: &str) -> Option<&str> {
    let spaces = line
        .as_bytes()
        .iter()
        .take_while(|byte| **byte == b' ')
        .count();
    if spaces > 3 {
        return None;
    }
    Some(&line[spaces..])
}

pub(super) fn task_block_end(
    lines: &[LineSpan<'_>],
    task_index: usize,
) -> usize {
    lines[indented_end_line(lines, task_index) - 1].end
}

/// The line below `line_index` and everything indented under it.
fn indented_end_line(lines: &[LineSpan<'_>], line_index: usize) -> usize {
    let mut index = line_index + 1;
    while index < lines.len() {
        let line = lines[index].text;
        if is_indented_line(line)
            || (is_blank_line(line)
                && next_nonblank_is_indented(lines, index + 1))
        {
            index += 1;
            continue;
        }
        break;
    }
    index
}

/// The line below a list item, including the unindented text that directly
/// follows it. Markdown reads that text as the item's own.
fn item_end_line(lines: &[LineSpan<'_>], item_line: usize) -> usize {
    let mut end = indented_end_line(lines, item_line);
    while end < lines.len()
        && !is_blank_line(lines[end - 1].text)
        && continues_item_above(lines[end].text)
    {
        end = indented_end_line(lines, end);
    }
    end
}

/// Whether `line` becomes part of a list item directly above it, though a
/// blank line between them would keep it apart. Text two or more spaces deep
/// belongs to the item either way.
fn continues_item_above(line: &str) -> bool {
    let line = line.strip_prefix(' ').unwrap_or(line);
    !is_blank_line(line) && !is_indented_line(line) && !starts_block(line)
}

/// Whether an unindented `line` starts a block of its own, even directly
/// below a paragraph.
fn starts_block(line: &str) -> bool {
    markdown::atx_heading(line).is_some()
        || fence_marker(line).is_some()
        || markdown::is_blockquote_line(line)
        || is_list_item(line)
        || is_thematic_break(line)
        || is_footnote_def(line)
        || markdown::starts_html_block(line)
        // Math or a comment that a later line closes.
        || ["$$", "%%"].iter().any(|mark| {
            line.strip_prefix(mark)
                .is_some_and(|rest| !rest.contains(mark))
        })
}

pub(super) fn next_nonblank_is_indented(
    lines: &[LineSpan<'_>],
    start_index: usize,
) -> bool {
    lines[start_index..]
        .iter()
        .find(|line| !is_blank_line(line.text))
        .is_some_and(|line| is_indented_line(line.text))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LineSpan<'a> {
    pub(crate) end: usize,
    pub(crate) text: &'a str,
}

pub(crate) fn line_spans(contents: &str) -> Vec<LineSpan<'_>> {
    let mut spans = Vec::new();
    let mut start = 0;
    for segment in contents.split_inclusive('\n') {
        let end = start + segment.len();
        spans.push(LineSpan {
            end,
            text: logical_line(segment),
        });
        start = end;
    }
    spans
}

pub(super) fn logical_line(segment: &str) -> &str {
    let without_lf = segment.strip_suffix('\n').unwrap_or(segment);
    without_lf.strip_suffix('\r').unwrap_or(without_lf)
}

pub(super) fn is_top_level_task_line(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("- [") else {
        return false;
    };
    let mut chars = rest.chars();
    if chars.next().is_none() || chars.next() != Some(']') {
        return false;
    }
    let after_checkbox = chars.as_str();
    after_checkbox
        .chars()
        .next()
        .is_some_and(|character| character.is_whitespace())
        && after_checkbox.contains("#task")
}

pub(super) fn is_indented_line(line: &str) -> bool {
    line.starts_with(' ') || line.starts_with('\t')
}

pub(super) fn is_blank_line(line: &str) -> bool {
    line.trim().is_empty()
}
