//! Where a note lands in a notebook: above its first section, in a `##`
//! section, or beneath another note.
//!
//! Everything here is pure over the note's text, so plain capture and a task
//! merge into the same place write the same bytes.

use std::{collections::BTreeSet, ops::Range};

use chrono::NaiveDate;

use super::{
    plan,
    sections::{document_line_ending, line_spans, markdown_headings},
    CaptureError,
};
use crate::native::{
    capture_language::{self, NotebookSectionResolution},
    collect_done::trailing_block_id_in_line,
    markdown, note_tasks,
    notebooks::rules::{
        self, is_checkbox_line, mask_inline_code_and_wikilinks,
    },
};

/// The section that a selector names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotebookSectionPlace {
    /// The heading as the note has it, or the title that a write creates.
    pub(crate) title: String,
    /// The heading's line. `None` when a write creates the section.
    pub(crate) heading_line: Option<usize>,
}

/// Find the section that `selector` names, or refuse a near miss or a tie.
pub(crate) fn resolve_section(
    contents: &str,
    route: &str,
    selector: &str,
    exact: bool,
) -> Result<NotebookSectionPlace, CaptureError> {
    match capture_language::resolve_notebook_section(
        selector,
        exact,
        &capture_language::notebook_sections(contents),
    ) {
        NotebookSectionResolution::Existing { title, line_index } => {
            Ok(NotebookSectionPlace {
                title,
                heading_line: Some(line_index),
            })
        }
        NotebookSectionResolution::Create { title } => {
            Ok(NotebookSectionPlace {
                title,
                heading_line: None,
            })
        }
        NotebookSectionResolution::NearMiss { slug, quoted_title } => {
            Err(CaptureError::usage_code(
                capture_language::notebook_section_near_miss_message(
                    route,
                    selector,
                    &slug,
                    &quoted_title,
                ),
                "notebook_section_near_miss",
            ))
        }
        NotebookSectionResolution::Ambiguous { matches } => {
            Err(CaptureError::usage_code(
                capture_language::notebook_section_ambiguous_message(
                    route, &matches,
                ),
                "notebook_section_ambiguous",
            ))
        }
    }
}

/// A note at column zero, stamped with the day it was written.
pub(crate) fn note_line(body: &str, today: NaiveDate) -> String {
    plan::format_bullet_line(body, &plan::date_string(today), None, None)
}

/// Append `blocks` in order after the last note of a section, or of the top
/// region when `section` is `None`. A missing section is created at the end
/// of the note. Blank lines separate the notes.
pub(crate) fn insert_notes(
    contents: &str,
    section: Option<&NotebookSectionPlace>,
    blocks: &[Vec<String>],
) -> String {
    let mut note = NoteLines::split(contents);
    let heading_line = section.map(|section| {
        section
            .heading_line
            .unwrap_or_else(|| append_heading(&mut note.lines, &section.title))
    });
    for block in blocks {
        insert_note(&mut note.lines, heading_line, block);
    }
    note.join()
}

fn append_heading(lines: &mut Vec<String>, title: &str) -> usize {
    if lines.last().is_some_and(|last| !is_blank(last)) {
        lines.push(String::new());
    }
    lines.push(format!("## {title}"));
    lines.push(String::new());
    lines.len() - 2
}

fn insert_note(
    lines: &mut Vec<String>,
    heading_line: Option<usize>,
    block: &[String],
) {
    let region = region_of(lines, heading_line);
    let mut at = last_note_end(lines, region.clone()).unwrap_or(region.end);
    // Insert with a blank separator above when needed; the block itself
    // carries no trailing blank (the region's existing blanks stay).
    if at > heading_line.map_or(0, |heading| heading + 1) {
        if !is_blank(&lines[at - 1]) {
            lines.insert(at, String::new());
            at += 1;
        }
    } else if heading_line.is_some()
        && lines.get(at).is_some_and(|line| !is_blank(line))
    {
        lines.insert(at, String::new());
    }
    let after = at + block.len();
    lines.splice(at..at, block.iter().cloned());
    // Blank separator below when the next line is a non-blank heading or
    // note (notably the `##` that ends a pre-H2 insertion).
    if lines.get(after).is_some_and(|line| !is_blank(line)) {
        lines.insert(after, String::new());
    }
}

/// Append already indented rows to the note at `parent_line`, after the
/// notes that it holds.
pub(crate) fn insert_sub_notes(
    contents: &str,
    parent_line: usize,
    rows: &[String],
) -> String {
    let mut note = NoteLines::split(contents);
    let at = note_block_end(&note.lines, parent_line);
    note.lines.splice(at..at, rows.iter().cloned());
    note.join()
}

/// The lines that hold a section's notes, or the notes above the first
/// section when `heading_line` is `None`.
pub(crate) fn note_region(
    contents: &str,
    heading_line: Option<usize>,
) -> Range<usize> {
    region_of(&NoteLines::split(contents).lines, heading_line)
}

/// The note at `line` with everything beneath it.
pub(crate) fn note_block(contents: &str, line: usize) -> Range<usize> {
    line..note_block_end(&NoteLines::split(contents).lines, line)
}

/// Actual trailing block anchors across Markdown blocks, with their 0-based
/// lines. Inline code, wikilink destinations, frontmatter, and fenced
/// examples are prose.
pub(crate) fn block_ids(contents: &str) -> Vec<(String, usize)> {
    rules::block_ids(&rules::live_lines(contents))
        .into_iter()
        .map(|(number, id)| (id, number - 1))
        .collect()
}

/// Find the parent note bullet for `@nb+id` at any depth, skipping fenced
/// examples. Returns `(line_index, indent)`.
pub(crate) fn find_notebook_parent(
    contents: &str,
    parent_block_id: &str,
    route: &str,
) -> Result<(usize, String), CaptureError> {
    let lines = rules::physical_lines(contents);
    let ids = block_ids(contents);
    let occurrences = ids
        .iter()
        .filter(|(id, _)| id == parent_block_id)
        .map(|(_, index)| *index)
        .collect::<Vec<_>>();
    if occurrences.len() > 1 {
        return Err(CaptureError::io(format!(
            "block ID ^{parent_block_id} already exists in {route}.md"
        )));
    }
    let missing = |detail: String| {
        CaptureError::usage_code(
            format!("no note ^{parent_block_id} in {route}.md{detail}"),
            "notebook_parent_not_found",
        )
    };
    let Some(index) = occurrences.first().copied() else {
        let is_parent_id = |line: &str| {
            trailing_block_id_in_line(&mask_inline_code_and_wikilinks(line))
                .as_deref()
                == Some(parent_block_id)
        };
        if markdown::fenced_lines(&lines, 0..lines.len())
            .into_iter()
            .any(|index| is_parent_id(lines[index]))
        {
            return Err(missing(
                ": that ID lives inside a fenced example".to_string(),
            ));
        }
        // A did-you-mean suggestion over the live IDs.
        let nearest = ids
            .iter()
            .filter_map(|(id, _)| {
                note_tasks::bounded_levenshtein(parent_block_id, id, 2)
                    .map(|distance| (distance, id))
            })
            .min_by_key(|(distance, _)| *distance);
        return Err(missing(nearest.map_or_else(String::new, |(_, id)| {
            format!(" — did you mean ^{id}?")
        })));
    };
    let line = lines[index];
    if markdown_headings(&line_spans(contents))
        .iter()
        .any(|heading| heading.line_index == index)
    {
        return Err(missing(": headings cannot parent notes".to_string()));
    }
    if is_checkbox_line(line) {
        return Err(missing(format!(
            ": tasks cannot parent notebook notes — use @{route}"
        )));
    }
    let indent = &line[..indent_width(line)];
    if markdown::after_list_marker(line, indent.len()).is_none() {
        return Err(missing(String::new()));
    }
    Ok((index, indent.to_string()))
}

/// A note as lines that keep their own terminators. Added rows take the
/// note's line ending.
struct NoteLines {
    lines: Vec<String>,
    ending: &'static str,
    trailing_newline: bool,
}

impl NoteLines {
    fn split(contents: &str) -> Self {
        let mut lines: Vec<String> =
            contents.split('\n').map(str::to_string).collect();
        // Text that ends in a newline, or is empty, splits into one line
        // too many.
        if lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        Self {
            lines,
            ending: document_line_ending(contents),
            trailing_newline: contents.ends_with('\n'),
        }
    }

    fn join(&self) -> String {
        let mut out = String::new();
        for (index, line) in self.lines.iter().enumerate() {
            out.push_str(line);
            if index + 1 < self.lines.len() || self.trailing_newline {
                // Existing rows keep their own terminator.
                out.push_str(if line.ends_with('\r') {
                    "\n"
                } else {
                    self.ending
                });
            }
        }
        out
    }
}

/// Leading indent width in bytes, which are all spaces or tabs.
fn indent_width(line: &str) -> usize {
    line.bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count()
}

fn is_dash_bullet(line: &str) -> bool {
    let trimmed = line.trim_start_matches([' ', '\t']);
    trimmed.starts_with("- ") || trimmed == "-" || trimmed.starts_with("-\t")
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn logical_lines(lines: &[String]) -> Vec<&str> {
    lines
        .iter()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

fn fenced_line_indices(lines: &[String]) -> BTreeSet<usize> {
    let logical = logical_lines(lines);
    markdown::fenced_lines(&logical, 0..logical.len())
}

fn region_of(lines: &[String], heading_line: Option<usize>) -> Range<usize> {
    let logical = logical_lines(lines);
    let text = logical.join("\n");
    let spans = line_spans(&text);
    let headings = markdown_headings(&spans);
    if let Some(heading) = heading_line {
        let end = headings
            .iter()
            .find(|next| next.line_index > heading && next.level <= 2)
            .map_or(lines.len(), |next| next.line_index);
        heading + 1..end
    } else {
        // A YAML list in the frontmatter holds no notes.
        let start = markdown::strictly_closed_frontmatter_end(&logical)
            .map_or(0, |end| end + 1);
        let end = headings
            .iter()
            .find(|heading| heading.level == 2)
            .map_or(lines.len(), |heading| heading.line_index);
        start..end.max(start)
    }
}

fn note_block_end(lines: &[String], line: usize) -> usize {
    bullet_block_end(
        lines,
        line,
        indent_width(&lines[line]),
        &fenced_line_indices(lines),
    )
}

/// End of a bullet's nested block: trailing blank lines belong to the
/// parent, while the next heading, a same-or-lower indent bullet, or EOF
/// ends it.
fn bullet_block_end(
    lines: &[String],
    parent_index: usize,
    parent_indent: usize,
    fenced: &BTreeSet<usize>,
) -> usize {
    let mut last_content = parent_index + 1;
    for (index, line) in lines.iter().enumerate().skip(parent_index + 1) {
        let logical = line.strip_suffix('\r').unwrap_or(line);
        if fenced.contains(&index) {
            last_content = index + 1;
            continue;
        }
        if is_blank(logical) {
            continue;
        }
        let is_indented = logical.starts_with([' ', '\t']);
        if !is_indented && logical.starts_with('#') {
            break;
        }
        if indent_width(logical) <= parent_indent
            && (is_dash_bullet(logical) || !is_indented)
        {
            break;
        }
        last_content = index + 1;
    }
    last_content
}

fn last_note_end(lines: &[String], region: Range<usize>) -> Option<usize> {
    let fenced = fenced_line_indices(lines);
    let mut last = None;
    let mut index = region.start;
    while index < region.end {
        let logical = lines[index].strip_suffix('\r').unwrap_or(&lines[index]);
        if !fenced.contains(&index) && is_dash_bullet(logical) {
            index = bullet_block_end(lines, index, 0, &fenced);
            last = Some(index.min(region.end));
        } else {
            index += 1;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(rows: &[&str]) -> Vec<String> {
        rows.iter().map(|row| (*row).to_string()).collect()
    }

    fn insert(contents: &str, section: Option<&str>) -> String {
        let section = section.map(|title| {
            resolve_section(contents, "lab", title, false).expect("a section")
        });
        insert_notes(contents, section.as_ref(), &[rows(&["- New"])])
    }

    #[test]
    fn a_note_lands_after_the_last_one_in_its_region() {
        for (section, before, after) in [
            (None, "", "- New"),
            (None, "# Lab\n", "# Lab\n\n- New\n"),
            (None, "- One\n  - Two\n", "- One\n  - Two\n\n- New\n"),
            (
                None,
                "- One\n\n## Ideas\n\n- Two\n",
                "- One\n\n- New\n\n## Ideas\n\n- Two\n",
            ),
            (
                Some("ideas"),
                "- One\n\n## Ideas\n\n- Two\n\n## Later\n",
                "- One\n\n## Ideas\n\n- Two\n\n- New\n\n## Later\n",
            ),
            (Some("ideas"), "- One\n", "- One\n\n## Ideas\n\n- New\n"),
            (None, "- One\r\n", "- One\r\n\r\n- New\r\n"),
        ] {
            assert_eq!(insert(before, section), after, "{before:?}");
        }
    }

    #[test]
    fn a_yaml_list_is_not_a_note() {
        let head = "---\naliases:\n- Lab\ntype: \"[[notebook]]\"\n---\n";
        assert_eq!(insert(head, None), format!("{head}\n- New\n"));
        assert_eq!(note_region(head, None), 5..5);
        let body = format!("{head}\n# Lab\n\n## Ideas\n");
        assert_eq!(
            insert(&body, None),
            format!("{head}\n# Lab\n\n- New\n\n## Ideas\n")
        );
    }

    #[test]
    fn several_notes_share_a_section_they_create() {
        let ideas = resolve_section("- One\n", "lab", "ideas", false)
            .expect("a new section");
        let blocks = [rows(&["- Two", "  - Deep"]), rows(&["- Three"])];
        assert_eq!(
            insert_notes("- One\n", Some(&ideas), &blocks),
            "- One\n\n## Ideas\n\n- Two\n  - Deep\n\n- Three\n"
        );
    }

    #[test]
    fn a_sub_note_follows_what_its_parent_holds() {
        let note =
            "- One ^one\n  - Two ^two\n\n    ```\n    x\n    ```\n- Three\n";
        for (id, row, after) in [
            ("one", "  - New", "    ```\n  - New\n- Three\n"),
            ("two", "    - New", "    ```\n    - New\n- Three\n"),
        ] {
            let (line, _) =
                find_notebook_parent(note, id, "lab").expect("a parent");
            assert_eq!(
                insert_sub_notes(note, line, &rows(&[row])),
                note.replace("    ```\n- Three\n", after),
                "{id}"
            );
            assert_eq!(note_block(note, line), line..6, "{id}");
        }
    }
}
