//! `## Gaps` section bounds and row grammar.
//!
//! Contract: `docs/gap-notes.md` § Row grammar. The first real `## Gaps`
//! section ends at the next real H2 or EOF. Frontmatter and fenced headings
//! never open or close the section. Later duplicate sections are linted,
//! and readers read the rows of every real section while writers touch only
//! the first. Canonical rows are column-zero `- **HHMM** TEXT`; `HH:MM`
//! and `H:MM` inside the bold are read but writers emit four digits.
//! Indented child bullets are the row's authored detail and travel as a
//! subtree.
//!
//! The bounds scan mirrors `super::super::snooze::parse` line for line,
//! deliberately copied instead of factored: sharing the helper would couple
//! the Snoozed vectors to this module, and the plan requires those vectors
//! to stay byte-identical.

use std::ops::Range;

use super::super::markdown;

/// Longest note text the writer accepts; readers still parse longer rows
/// and report them as `too_long` instead of dropping them.
pub(crate) const MAX_NOTE_CHARS: usize = 200;

/// Zero-based line index of the first real `## Gaps` header, if any.
pub(crate) fn first_gaps_header(lines: &[&str]) -> Option<usize> {
    let frontmatter_end = markdown::strictly_closed_frontmatter_end(lines);
    let mut fence = None;
    for (index, line) in lines.iter().enumerate() {
        if frontmatter_end.is_some_and(|end| index <= end) {
            continue;
        }
        if let Some(open_fence) = fence {
            if markdown::closes_fence(line, open_fence) {
                fence = None;
            }
            continue;
        }
        if let Some(open_fence) = markdown::fence_marker(line) {
            fence = Some(open_fence);
            continue;
        }
        if is_gaps_heading(line) {
            return Some(index);
        }
    }
    None
}

/// Zero-based line indexes of every real `## Gaps` header, in order.
/// The first opens the writable section; the rest are duplicate-section
/// lints whose rows readers still report.
pub(crate) fn duplicate_gaps_headers(lines: &[&str]) -> Vec<usize> {
    let frontmatter_end = markdown::strictly_closed_frontmatter_end(lines);
    let mut fence = None;
    let mut headers = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if frontmatter_end.is_some_and(|end| index <= end) {
            continue;
        }
        if let Some(open_fence) = fence {
            if markdown::closes_fence(line, open_fence) {
                fence = None;
            }
            continue;
        }
        if let Some(open_fence) = markdown::fence_marker(line) {
            fence = Some(open_fence);
            continue;
        }
        if is_gaps_heading(line) {
            headers.push(index);
        }
    }
    headers
}

/// Content range (header-exclusive) of the real `## Gaps` section opened
/// at `header`: the header line + 1 up to the next real H2 or EOF.
fn section_range(lines: &[&str], header: usize) -> Range<usize> {
    let frontmatter_end = markdown::strictly_closed_frontmatter_end(lines);
    let mut fence = None;
    for (index, line) in lines.iter().enumerate().skip(header + 1) {
        if frontmatter_end.is_some_and(|end| index <= end) {
            continue;
        }
        if let Some(open_fence) = fence {
            if markdown::closes_fence(line, open_fence) {
                fence = None;
            }
            continue;
        }
        if let Some(open_fence) = markdown::fence_marker(line) {
            fence = Some(open_fence);
            continue;
        }
        if is_level_two_heading(line) {
            return header + 1..index;
        }
    }
    header + 1..lines.len()
}

/// Whether `line` is the real `## Gaps` heading: exactly `##`,
/// whitespace, then `Gaps`, then end or whitespace. Case-sensitive.
/// Like the Snoozed heading rule, trailing text after the name still opens
/// the section; a bare `## Gaps` is the canonical writer form.
pub(crate) fn is_gaps_heading(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("##") else {
        return false;
    };
    let Some(rest) = trim_one_or_more_spaces(rest) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix("Gaps") else {
        return false;
    };
    rest.is_empty() || rest.starts_with(char::is_whitespace)
}

fn is_level_two_heading(line: &str) -> bool {
    line.strip_prefix("##")
        .and_then(trim_one_or_more_spaces)
        .is_some()
}

fn trim_one_or_more_spaces(value: &str) -> Option<&str> {
    let trimmed = value.trim_start();
    (trimmed.len() < value.len()).then_some(trimmed)
}

/// A parsed `## Gaps` section: header position, content range, rows in
/// source order, and duplicate-header lint positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GapsSection {
    /// Zero-based header line of this section.
    pub(crate) header_line: usize,
    /// One-based header line number (vault/JSON convention).
    pub(crate) header_number: usize,
    /// Header-exclusive content range as zero-based line indexes.
    pub(crate) content: Range<usize>,
    pub(crate) rows: Vec<GapNoteRow>,
}

/// One parsed row: a note, or malformed-but-row-like text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GapNoteRow {
    /// Zero-based line index of the row bullet.
    pub(crate) line_index: usize,
    /// One-based line number of the row bullet.
    pub(crate) line: usize,
    pub(crate) kind: GapRowKind,
    /// Pin minutes since midnight for note and empty rows.
    pub(crate) minutes: Option<u16>,
    /// Four-digit writer form of the pin (`0845`).
    pub(crate) hhmm: Option<String>,
    /// Note text for [`GapRowKind::Note`] rows.
    pub(crate) text: Option<String>,
    /// Zero-based exclusive end of the row's note subtree (children are
    /// `line_index + 1 .. children_end`).
    pub(crate) children_end: usize,
    /// Malformed reason for [`GapRowKind::Malformed`] rows.
    pub(crate) malformed_reason: Option<&'static str>,
    /// A row on an earlier row's pin: the first in file order owns the
    /// slice and later rows get 0 minutes at read time.
    pub(crate) duplicate_pin: bool,
    /// Note text over [`MAX_NOTE_CHARS`] characters: still a note, but
    /// reported and refused by writers.
    pub(crate) too_long: bool,
}

/// Row shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GapRowKind {
    Note,
    /// A pin-only `- **HHMM**` row: Bob-owned scaffolding for an unnoted
    /// gap. It carries no text and never joins as an authored note.
    Empty,
    Malformed,
}

/// Parse the first real `## Gaps` section of `lines` (logical lines
/// without endings). Returns `None` when the note holds no real heading.
/// Fenced and frontmatter headings never count; later duplicates are
/// reported by [`duplicate_gaps_headers`] and their rows are parsed only
/// by [`parse_all_sections`].
pub(crate) fn parse_section(lines: &[&str]) -> Option<GapsSection> {
    parse_all_sections(lines).into_iter().next()
}

/// Parse every real `## Gaps` section of `lines` in document order.
/// Readers join the rows of all returned sections; `duplicate_pin` is
/// assigned in file order across sections, so the first row on a pin owns
/// it no matter which section holds it.
pub(crate) fn parse_all_sections(lines: &[&str]) -> Vec<GapsSection> {
    let headers = duplicate_gaps_headers(lines);
    let mut sections = Vec::new();
    for header in headers {
        let content = section_range(lines, header);
        let fenced = markdown::fenced_lines(lines, content.clone());
        let mut rows = Vec::new();
        let mut index = content.start;
        while index < content.end {
            if fenced.contains(&index) {
                index += 1;
                continue;
            }
            let Some(row) = parse_row_at(lines, index, content.end, &fenced)
            else {
                index += 1;
                continue;
            };
            let end = row.children_end;
            rows.push(row);
            // `children_end` is exclusive, so it is already the next line
            // after this subtree. `max(index + 1)` still advances when a
            // malformed row reports `children_end == line_index`.
            index = end.max(index + 1);
        }
        sections.push(GapsSection {
            header_line: header,
            header_number: header + 1,
            content,
            rows,
        });
    }
    mark_duplicate_pins(
        sections
            .iter_mut()
            .flat_map(|section| section.rows.iter_mut()),
    );
    let mut all: Vec<&mut GapNoteRow> = sections
        .iter_mut()
        .flat_map(|section| section.rows.iter_mut())
        .collect();
    // Reborrow as a slice so Empty-vs-Empty file order is the document
    // order across sections.
    mark_empty_duplicate_pins(all.as_mut_slice());
    sections
}

/// Flag rows whose pin is already owned. A Note always owns its pin
/// over an Empty row, whatever the file order. Empty-vs-Empty goes by file
/// order, and Note-vs-Note is unchanged (the first in file order owns).
fn mark_duplicate_pins<'a>(rows: impl Iterator<Item = &'a mut GapNoteRow>) {
    let mut seen = std::collections::BTreeSet::new();
    for row in rows {
        if row.kind != GapRowKind::Note {
            continue;
        }
        if let Some(minutes) = row.minutes {
            row.duplicate_pin = !seen.insert(minutes);
        }
    }
}

/// Flag Empty rows whose pin is owned by a Note (any file order) or by an
/// earlier Empty row. Runs after [`mark_duplicate_pins`] so Note ownership
/// is already settled.
fn mark_empty_duplicate_pins(rows: &mut [&mut GapNoteRow]) {
    let owned: std::collections::BTreeSet<u16> = rows
        .iter()
        .filter(|row| row.kind == GapRowKind::Note)
        .filter_map(|row| row.minutes)
        .collect();
    let mut seen_empty = std::collections::BTreeSet::new();
    for row in rows.iter_mut() {
        if row.kind != GapRowKind::Empty {
            continue;
        }
        let Some(minutes) = row.minutes else {
            continue;
        };
        row.duplicate_pin =
            owned.contains(&minutes) || !seen_empty.insert(minutes);
    }
}

/// Parse one row at `index` when the line is row-like. Returns `None` for
/// plain prose (not a bullet at all). Indented row-like bullets parse as
/// [`GapRowKind::Malformed`] with reason `indented` so readers report
/// them and never execute them.
fn parse_row_at(
    lines: &[&str],
    index: usize,
    section_end: usize,
    fenced: &std::collections::BTreeSet<usize>,
) -> Option<GapNoteRow> {
    let line = lines.get(index)?;
    let trimmed_end = line.trim_end();
    // Indented row-like text: report, never execute.
    if line.starts_with(' ') || line.starts_with('\t') {
        let after_indent = line.trim_start();
        if looks_row_like(after_indent) {
            return Some(malformed_row(
                index,
                section_end,
                lines,
                fenced,
                "indented",
            ));
        }
        return None;
    }
    if looks_row_like(trimmed_end) {
        return Some(parse_column_zero_row(index, section_end, lines, fenced));
    }
    None
}

/// Whether the column-zero line opens a `- ` bullet with bold or struck
/// content: the cheap row-like gate shared by notes and lookalikes.
/// Struck rows are not valid gap rows, but gating on them reports the
/// lookalike as malformed instead of silently skipping it.
fn looks_row_like(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('-') else {
        return false;
    };
    let Some(rest) = rest.strip_prefix([' ', '\t']) else {
        return false;
    };
    rest.starts_with("**") || rest.starts_with("~~")
}

fn children_end(
    lines: &[&str],
    row: usize,
    section_end: usize,
    fenced: &std::collections::BTreeSet<usize>,
) -> usize {
    let mut end = row + 1;
    while end < section_end {
        if fenced.contains(&end) {
            break;
        }
        let line = lines.get(end).map_or("", |line| *line);
        if line.trim().is_empty() {
            // A blank line belongs to the subtree only when a deeper
            // indented line follows before the next column-zero line.
            let mut probe = end + 1;
            let mut belongs = false;
            while probe < section_end {
                let next = lines.get(probe).map_or("", |line| *line);
                if next.trim().is_empty() {
                    probe += 1;
                    continue;
                }
                belongs = next.starts_with(' ') || next.starts_with('\t');
                break;
            }
            if belongs {
                end += 1;
                continue;
            }
            break;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            end += 1;
            continue;
        }
        break;
    }
    end
}

fn malformed_row(
    index: usize,
    section_end: usize,
    lines: &[&str],
    fenced: &std::collections::BTreeSet<usize>,
    reason: &'static str,
) -> GapNoteRow {
    GapNoteRow {
        line_index: index,
        line: index + 1,
        kind: GapRowKind::Malformed,
        minutes: None,
        hhmm: None,
        text: None,
        children_end: children_end(lines, index, section_end, fenced),
        malformed_reason: Some(reason),
        duplicate_pin: false,
        too_long: false,
    }
}

/// Parse a column-zero row-like bullet into its final shape.
fn parse_column_zero_row(
    index: usize,
    section_end: usize,
    lines: &[&str],
    fenced: &std::collections::BTreeSet<usize>,
) -> GapNoteRow {
    let line = lines.get(index).map_or("", |line| *line);
    let end = children_end(lines, index, section_end, fenced);
    let base = GapNoteRow {
        line_index: index,
        line: index + 1,
        kind: GapRowKind::Malformed,
        minutes: None,
        hhmm: None,
        text: None,
        children_end: end,
        malformed_reason: Some("malformed"),
        duplicate_pin: false,
        too_long: false,
    };
    let Some(rest) = line.strip_prefix('-') else {
        return base;
    };
    let rest = rest.strip_prefix([' ', '\t']).unwrap_or(rest);
    let Some(bold) = parse_bold_time(rest) else {
        return base;
    };
    let Some(minutes) = wall_minutes(&bold.text) else {
        return base;
    };
    let text = rest[bold.consumed..].trim();
    if text.is_empty() {
        // A bare pin is Bob-owned scaffolding, never a malformed row.
        return GapNoteRow {
            kind: GapRowKind::Empty,
            minutes: Some(minutes),
            hhmm: Some(format!("{:02}{:02}", minutes / 60, minutes % 60)),
            text: None,
            malformed_reason: None,
            ..base
        };
    }
    GapNoteRow {
        kind: GapRowKind::Note,
        minutes: Some(minutes),
        hhmm: Some(format!("{:02}{:02}", minutes / 60, minutes % 60)),
        text: Some(text.to_string()),
        too_long: text.chars().count() > MAX_NOTE_CHARS,
        malformed_reason: None,
        ..base
    }
}

struct BoldTime {
    text: String,
    consumed: usize,
}

/// Parse a leading `**...**` time token; `consumed` is its byte length.
fn parse_bold_time(rest: &str) -> Option<BoldTime> {
    let inner = rest.strip_prefix("**")?;
    let close = inner.find("**")?;
    let text = inner[..close].to_string();
    Some(BoldTime {
        text,
        consumed: 4 + close,
    })
}

/// Validate a read-time wall text (`0845`, `08:45`, `8:45`) into minutes.
/// Writers emit four digits; readers also accept the colon forms.
fn wall_minutes(text: &str) -> Option<u16> {
    let text = text.trim();
    if let Some((left, right)) = text.split_once(':') {
        let hour: u16 = left.trim().parse().ok()?;
        let minute: u16 = right.trim().parse().ok()?;
        if left.trim().is_empty() || right.trim().is_empty() {
            return None;
        }
        // Colon forms are 0-23 hours with two-digit minutes.
        if hour > 23 || minute > 59 || right.trim().len() != 2 {
            return None;
        }
        return Some(hour * 60 + minute);
    }
    if text.len() != 4 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let hour: u16 = text[..2].parse().ok()?;
    let minute: u16 = text[2..].parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(hour * 60 + minute)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<&str> {
        // Logical lines without endings; CRLF-safe via lines().
        text.lines().collect()
    }

    #[test]
    fn section_bounds_stop_at_next_h2() {
        let text = "## Pomodoros\n\n## Gaps\n\n- **0845** coffee\n\n## Next\n";
        let owned = lines(text);
        let section = parse_section(&owned).expect("section");
        assert_eq!(section.content, 3..6);
    }

    #[test]
    fn frontmatter_and_fenced_headings_do_not_count() {
        let text = "---\n## Gaps\n---\n\n```\n## Gaps\n```\n\n## Gaps\n\n- **0845** coffee\n";
        let owned = lines(text);
        assert_eq!(first_gaps_header(&owned), Some(8));
    }

    #[test]
    fn colon_pins_normalize_to_four_digits() {
        let text = "## Gaps\n\n- **8:45** coffee\n";
        let owned = lines(text);
        let section = parse_section(&owned).expect("section");
        assert_eq!(section.rows.len(), 1);
        let row = &section.rows[0];
        assert_eq!(row.kind, GapRowKind::Note);
        assert_eq!(row.minutes, Some(8 * 60 + 45));
        assert_eq!(row.hhmm.as_deref(), Some("0845"));
        assert_eq!(row.text.as_deref(), Some("coffee"));
    }

    #[test]
    fn duplicate_sections_parse_every_section() {
        let text =
            "## Gaps\n\n- **0845** coffee\n\n## Gaps\n\n- **1115** lunch\n";
        let owned = lines(text);
        let first = parse_section(&owned).expect("section");
        assert_eq!(first.rows.len(), 1);
        let all = parse_all_sections(&owned);
        assert_eq!(all.len(), 2);
        assert_eq!(
            all.iter().map(|section| section.rows.len()).sum::<usize>(),
            2
        );
        assert_eq!(duplicate_gaps_headers(&owned), vec![0, 4]);
    }

    #[test]
    fn duplicate_pins_flag_later_rows() {
        let text = "## Gaps\n\n- **0845** coffee\n- **0845** tea\n";
        let owned = lines(text);
        let section = parse_section(&owned).expect("section");
        assert_eq!(section.rows.len(), 2);
        assert!(!section.rows[0].duplicate_pin);
        assert!(section.rows[1].duplicate_pin);
    }

    #[test]
    fn indented_and_bad_time_rows_are_malformed() {
        let text =
            "## Gaps\n\n  - **0845** coffee\n\n- **2500** nope\n\n- **0900**\n";
        let owned = lines(text);
        let section = parse_section(&owned).expect("section");
        assert_eq!(section.rows.len(), 3);
        assert_eq!(section.rows[0].kind, GapRowKind::Malformed);
        assert_eq!(section.rows[1].kind, GapRowKind::Malformed);
        // A bare pin is Bob-owned scaffolding, never malformed.
        assert_eq!(section.rows[2].kind, GapRowKind::Empty);
        assert_eq!(section.rows[2].minutes, Some(9 * 60));
        assert_eq!(section.rows[2].hhmm.as_deref(), Some("0900"));
        assert_eq!(section.rows[2].text, None);
        assert_eq!(section.rows[0].malformed_reason, Some("indented"));
    }
}
