//! `## Gaps` row writer: upsert, clear, and pin moves.
//!
//! Contract: `docs/gap-notes.md` § Writer rules. Writers touch only the
//! first real `## Gaps` section and never reorder, renumber, or rewrite
//! rows they do not own. A skip writes nothing: only a successful upsert,
//! clear, or move mutates the note. There is no cross-row repair except
//! the one explicit row move, [`move_pin`].

use super::parse::{self, GapRowKind, MAX_NOTE_CHARS};

/// Why a write refused to touch the note. Every refusal writes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteRefusal {
    /// Note text is empty or whitespace-only.
    Empty,
    /// Note text carries a newline: one pin owns one line.
    Multiline,
    /// Note text exceeds [`MAX_NOTE_CHARS`] characters.
    TooLong,
}

impl WriteRefusal {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Multiline => "multiline",
            Self::TooLong => "too_long",
        }
    }

    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::Empty => "a gap note needs one line of text",
            Self::Multiline => "a gap note is one line; children hold detail",
            Self::TooLong => "a gap note is at most 200 characters",
        }
    }
}

/// Why a pin move refused to touch the note. Every refusal writes
/// nothing. Phase 2 surfaces these through `bob gaps note -m`; allowed
/// until that caller lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoveRefusal {
    /// No exact row at `from` in the first section.
    Missing,
    /// `to` already holds a row.
    Taken,
}

impl MoveRefusal {
    #[allow(dead_code)]
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Taken => "taken",
        }
    }

    #[allow(dead_code)]
    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::Missing => "no gap note owns that pin",
            Self::Taken => "another gap note already uses that pin",
        }
    }
}

/// Insert or replace the note pinned at `pin` (minutes since midnight,
/// below 24:00). Replacing keeps the row's indented children; inserting
/// keeps rows sorted by pin. The section is created at end of file with
/// the first note. Returns the postimage; the preimage is untouched when
/// the text is refused.
pub(crate) fn upsert(
    note: &str,
    pin: u16,
    text: &str,
) -> Result<String, WriteRefusal> {
    debug_assert!(pin < 24 * 60, "gap pin is minutes since midnight");
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(WriteRefusal::Empty);
    }
    if trimmed.contains('\n') || trimmed.contains('\r') {
        return Err(WriteRefusal::Multiline);
    }
    if trimmed.chars().count() > MAX_NOTE_CHARS {
        return Err(WriteRefusal::TooLong);
    }
    let mut buf = NoteBuf::from(note);
    let parsed: Vec<&str> = buf.lines.iter().map(String::as_str).collect();
    let Some(section) = parse::parse_section(&parsed) else {
        return Ok(append_section(&mut buf, pin, trimmed));
    };
    let replacement = format_row(pin, trimmed);
    // A Note at the same pin wins when both exist; otherwise an Empty
    // bullet is transformed in place, keeping its children.
    if let Some(hit) = section
        .rows
        .iter()
        .find(|row| row.kind == GapRowKind::Note && row.minutes == Some(pin))
    {
        buf.lines[hit.line_index] = replacement;
        return Ok(buf.render());
    }
    if let Some(hit) = section
        .rows
        .iter()
        .find(|row| row.kind == GapRowKind::Empty && row.minutes == Some(pin))
    {
        buf.lines[hit.line_index] = replacement;
        return Ok(buf.render());
    }
    let insert_at = insert_index(&section, &buf.lines, pin);
    buf.lines
        .insert(insert_at.min(buf.lines.len()), replacement);
    buf.trailing = true;
    Ok(buf.render())
}

/// Move the row pinned at `from` to `to` (minutes since midnight) in
/// the first real `## Gaps` section. Only the bold clock token is
/// replaced with canonical `**HHMM**`; the suffix after the closing
/// bold marker, children, CRLF/LF, and original final-newline state
/// travel byte for byte to the sorted slot `upsert` would use.
/// Empty rows move like notes. A childless Empty row at the destination
/// never blocks a Note move: the move removes it, so a following note is
/// never spent because a stale bullet sits in its way. Refusals are
/// `missing` (no exact row at `from`) and `taken` (`to` already holds a
/// row). `from == to` is a no-op.
pub(crate) fn move_pin(
    note: &str,
    from: u16,
    to: u16,
) -> Result<String, MoveRefusal> {
    debug_assert!(from < 24 * 60, "gap pin is minutes since midnight");
    debug_assert!(to < 24 * 60, "gap pin is minutes since midnight");
    if from == to {
        return Ok(note.to_string());
    }
    let mut buf = NoteBuf::from(note);
    let parsed: Vec<&str> = buf.lines.iter().map(String::as_str).collect();
    let Some(section) = parse::parse_section(&parsed) else {
        return Err(MoveRefusal::Missing);
    };
    let is_note_move = section
        .rows
        .iter()
        .any(|row| row.kind == GapRowKind::Note && row.minutes == Some(from));
    let is_empty_move = !is_note_move
        && section.rows.iter().any(|row| {
            row.kind == GapRowKind::Empty && row.minutes == Some(from)
        });
    if !is_note_move && !is_empty_move {
        return Err(MoveRefusal::Missing);
    }
    // A destination pin anywhere in the note is taken: the follow engine
    // never plans one, and the CLI refuses instead of duplicating prose.
    // The one exception is a Note move onto childless Empty rows, which
    // the move removes instead.
    let all: Vec<&str> = buf.lines.iter().map(String::as_str).collect();
    let taken = parse::parse_all_sections(&all).iter().any(|other| {
        other
            .rows
            .iter()
            .any(|row| row.kind == GapRowKind::Note && row.minutes == Some(to))
    });
    if taken {
        return Err(MoveRefusal::Taken);
    }
    let dest_empty: Vec<(usize, usize)> = parse::parse_all_sections(&all)
        .iter()
        .flat_map(|other| other.rows.iter())
        .filter(|row| row.kind == GapRowKind::Empty && row.minutes == Some(to))
        .map(|row| (row.line_index, row.children_end))
        .collect();
    if !dest_empty.is_empty() {
        let dest_has_children =
            dest_empty.iter().any(|(start, end)| *end > *start + 1);
        if dest_has_children || !is_note_move {
            return Err(MoveRefusal::Taken);
        }
        // Remove the childless Empty rows at the destination first; the
        // reparse below then sees a free pin.
        let mut at = dest_empty;
        at.sort_unstable_by_key(|pair| std::cmp::Reverse(pair.0));
        for (start, end) in at {
            buf.lines.drain(start..end.min(buf.lines.len()));
        }
    }
    let reparsed: Vec<&str> = buf.lines.iter().map(String::as_str).collect();
    let Some(section) = parse::parse_section(&reparsed) else {
        return Err(MoveRefusal::Missing);
    };
    let Some(hit) = section.rows.iter().find(|row| {
        (row.kind == GapRowKind::Note || row.kind == GapRowKind::Empty)
            && row.minutes == Some(from)
    }) else {
        return Err(MoveRefusal::Missing);
    };
    let fallback_text = hit.text.clone().unwrap_or_default();
    let (start, end) = (hit.line_index, hit.children_end);
    let end = end.min(buf.lines.len());
    let original_row = buf.lines[start].clone();
    let replacement_row = replace_bold_pin(&original_row, to)
        .unwrap_or_else(|| format_row(to, &fallback_text));
    let children: Vec<String> = buf.lines[start + 1..end].to_vec();
    buf.lines.drain(start..end);
    let reparsed: Vec<&str> = buf.lines.iter().map(String::as_str).collect();
    let Some(section) = parse::parse_section(&reparsed) else {
        return Err(MoveRefusal::Missing);
    };
    let insert_at = insert_index(&section, &buf.lines, to);
    let mut insert: Vec<String> = Vec::with_capacity(children.len() + 1);
    insert.push(replacement_row);
    insert.extend(children);
    let at = insert_at.min(buf.lines.len());
    buf.lines.splice(at..at, insert);
    Ok(buf.render())
}

/// Replace only the first `**...**` clock token in a gap row with the
/// canonical pin, preserving every byte before and after it (including
/// extra spaces, noncanonical source spelling, and trailing spaces).
fn replace_bold_pin(line: &str, to: u16) -> Option<String> {
    let open = line.find("**")?;
    let after_open = open + 2;
    let close_rel = line[after_open..].find("**")?;
    let close_end = after_open + close_rel + 2;
    let mut out = String::with_capacity(line.len() + 2);
    out.push_str(&line[..open]);
    out.push_str(&format!("**{:02}{:02}**", to / 60, to % 60));
    out.push_str(&line[close_end..]);
    Some(out)
}

/// Remove the row pinned at `pin` (minutes since midnight) from the first
/// real `## Gaps` section, with its children. A Note at the pin wins when
/// both exist; otherwise an exact-pin Empty row is removed. A managed
/// clear that leaves the section with no nonblank lines removes the
/// heading too. A pin with no row is a no-op returning the preimage
/// unchanged.
pub(crate) fn clear(note: &str, pin: u16) -> String {
    let mut buf = NoteBuf::from(note);
    let parsed: Vec<&str> = buf.lines.iter().map(String::as_str).collect();
    let Some(section) = parse::parse_section(&parsed) else {
        return note.to_string();
    };
    let Some(hit) = section
        .rows
        .iter()
        .find(|row| row.kind == GapRowKind::Note && row.minutes == Some(pin))
        .or_else(|| {
            section.rows.iter().find(|row| {
                row.kind == GapRowKind::Empty && row.minutes == Some(pin)
            })
        })
    else {
        return note.to_string();
    };
    let (start, end) = (hit.line_index, hit.children_end);
    buf.lines.drain(start..end.min(buf.lines.len()));
    drop_empty_section(&mut buf, section.header_line);
    buf.render()
}

/// Remove the first real `## Gaps` section opened at `header_at` when its
/// content holds no nonblank lines, mirroring the Snoozed writer: the
/// heading and its blank content go together, and a section at EOF leaves
/// no trailing blank lines behind.
pub(crate) fn drop_empty_section(buf: &mut NoteBuf, header_at: usize) {
    if !section_is_blank(&buf.lines, header_at) {
        return;
    }
    let refs: Vec<&str> = buf.lines.iter().map(String::as_str).collect();
    let end = section_content_end(&refs, header_at);
    let at_eof = end == refs.len();
    drop(refs);
    buf.lines.drain(header_at..end);
    if at_eof {
        while buf.lines.last().is_some_and(|line| line.trim().is_empty()) {
            buf.lines.pop();
        }
        buf.trailing = true;
    }
}

/// Whether the first real `## Gaps` section holds no nonblank lines after
/// `header_at` (the section's heading line index in the edited buffer).
/// Duplicate sections elsewhere in the note are out of scope: writers
/// touch only the first section and never its siblings.
fn section_is_blank(lines: &[String], header_at: usize) -> bool {
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let end = section_content_end(&refs, header_at);
    refs.get(header_at + 1..end).is_some_and(|content| {
        content.iter().all(|line| line.trim().is_empty())
    })
}

/// Exclusive end of the section opened at `header`: the next real H2 or
/// EOF. Mirrors the parser's range without re-parsing rows.
fn section_content_end(lines: &[&str], header: usize) -> usize {
    let frontmatter_end =
        super::super::markdown::strictly_closed_frontmatter_end(lines);
    let mut fence = None;
    for (index, line) in lines.iter().enumerate().skip(header + 1) {
        if frontmatter_end.is_some_and(|end| index <= end) {
            continue;
        }
        if let Some(open_fence) = fence {
            if super::super::markdown::closes_fence(line, open_fence) {
                fence = None;
            }
            continue;
        }
        if let Some(open_fence) = super::super::markdown::fence_marker(line) {
            fence = Some(open_fence);
            continue;
        }
        if parse::is_gaps_heading(line) || is_other_h2(line) {
            return index;
        }
    }
    lines.len()
}

fn is_other_h2(line: &str) -> bool {
    line.strip_prefix("##")
        .is_some_and(|rest| rest.starts_with([' ', '\t']))
}

/// Sorted insert position for a new pin: before the first row on a later
/// pin, else after the last row's subtree, else just under the heading
/// (skipping one blank line so the row never hugs the heading).
pub(crate) fn insert_index(
    section: &parse::GapsSection,
    lines: &[String],
    pin: u16,
) -> usize {
    for row in &section.rows {
        if row.minutes.is_some_and(|minutes| minutes > pin) {
            return row.line_index;
        }
    }
    if let Some(last) = section.rows.last() {
        return last.children_end;
    }
    let mut at = section.header_line + 1;
    if lines.get(at).is_some_and(|line| line.trim().is_empty()) {
        at += 1;
    }
    at
}

/// Create the section at end of file with the first note, separated from
/// the content above by one blank line.
fn append_section(buf: &mut NoteBuf, pin: u16, text: &str) -> String {
    while buf.lines.last().is_some_and(|line| line.trim().is_empty()) {
        buf.lines.pop();
    }
    if !buf.lines.is_empty() {
        buf.lines.push(String::new());
    }
    buf.lines.push("## Gaps".to_string());
    buf.lines.push(String::new());
    buf.lines.push(format_row(pin, text));
    buf.trailing = true;
    buf.render()
}

fn format_row(pin: u16, text: &str) -> String {
    format!("- **{:02}{:02}** {text}", pin / 60, pin % 60)
}

/// Canonical childless empty bullet: pin only, no trailing space.
pub(crate) fn format_empty_row(pin: u16) -> String {
    format!("- **{:02}{:02}**", pin / 60, pin % 60)
}

pub(crate) struct NoteBuf {
    pub(crate) lines: Vec<String>,
    ending: String,
    pub(crate) trailing: bool,
}

impl NoteBuf {
    pub(crate) fn from(contents: &str) -> Self {
        let ending = if contents.contains("\r\n") {
            "\r\n".to_string()
        } else {
            "\n".to_string()
        };
        Self {
            lines: contents.lines().map(str::to_string).collect(),
            ending,
            trailing: contents.ends_with('\n'),
        }
    }

    /// Create `## Gaps` at end of file and append empty bullets in pin
    /// order, separated from the content above by one blank line.
    pub(crate) fn append_empty_rows(&mut self, pins: &[u16]) {
        while self.lines.last().is_some_and(|line| line.trim().is_empty()) {
            self.lines.pop();
        }
        if !self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.lines.push("## Gaps".to_string());
        self.lines.push(String::new());
        for pin in pins {
            self.lines.push(format_empty_row(*pin));
        }
        self.trailing = true;
    }

    pub(crate) fn render(&self) -> String {
        if self.lines.is_empty() {
            return if self.trailing {
                self.ending.clone()
            } else {
                String::new()
            };
        }
        let mut out = self.lines.join(&self.ending);
        if self.trailing {
            out.push_str(&self.ending);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_creates_section_at_end_of_file() {
        let postimage =
            upsert("# 2026-12-01\n\n- [ ] #task write\n", 525, "coffee")
                .expect("create");
        assert_eq!(
            postimage,
            "# 2026-12-01\n\n- [ ] #task write\n\n## Gaps\n\n- **0845** coffee\n"
        );
    }

    #[test]
    fn upsert_replaces_first_pin_and_keeps_children() {
        let note =
            "## Gaps\n\n- **0845** coffee\n  - oat milk\n- **1115** lunch\n";
        let postimage = upsert(note, 525, "tea").expect("replace");
        assert_eq!(
            postimage,
            "## Gaps\n\n- **0845** tea\n  - oat milk\n- **1115** lunch\n"
        );
    }

    #[test]
    fn upsert_inserts_sorted_between_pins() {
        let note = "## Gaps\n\n- **0845** coffee\n- **1555** nap\n";
        let postimage = upsert(note, 675, "lunch").expect("insert");
        assert_eq!(
            postimage,
            "## Gaps\n\n- **0845** coffee\n- **1115** lunch\n- **1555** nap\n"
        );
    }

    #[test]
    fn clear_removes_row_children_and_empty_heading() {
        let note = "## Gaps\n\n- **0845** coffee\n  - oat milk\n";
        assert_eq!(clear(note, 525), "\n");
        let kept = "## Gaps\n\n- **0845** coffee\n- **1115** lunch\n";
        assert_eq!(clear(kept, 525), "## Gaps\n\n- **1115** lunch\n");
    }

    #[test]
    fn writer_refuses_blank_multiline_and_long_text() {
        assert_eq!(upsert("## Gaps\n", 525, "  "), Err(WriteRefusal::Empty));
        assert_eq!(
            upsert("## Gaps\n", 525, "one\ntwo"),
            Err(WriteRefusal::Multiline)
        );
        assert_eq!(
            upsert("## Gaps\n", 525, &"x".repeat(201)),
            Err(WriteRefusal::TooLong)
        );
    }

    #[test]
    fn clear_missing_pin_is_a_noop() {
        let note = "## Gaps\n\n- **0845** coffee\n";
        assert_eq!(clear(note, 675), note);
    }

    #[test]
    fn upsert_transforms_empty_in_place_keeping_children() {
        let note = "## Gaps\n\n- **0845**\n  - oat milk\n- **1115** lunch\n";
        let postimage = upsert(note, 525, "coffee").expect("transform");
        assert_eq!(
            postimage,
            "## Gaps\n\n- **0845** coffee\n  - oat milk\n- **1115** lunch\n"
        );
    }

    #[test]
    fn upsert_prefers_note_when_both_hold_the_pin() {
        let note = "## Gaps\n\n- **0845** coffee\n- **0845**\n";
        let postimage = upsert(note, 525, "tea").expect("replace");
        assert_eq!(postimage, "## Gaps\n\n- **0845** tea\n- **0845**\n");
    }

    #[test]
    fn clear_removes_empty_and_prefers_note() {
        let note = "## Gaps\n\n- **0845**\n- **1115** lunch\n";
        assert_eq!(clear(note, 525), "## Gaps\n\n- **1115** lunch\n");
        let both = "## Gaps\n\n- **0845** coffee\n- **0845**\n";
        assert_eq!(clear(both, 525), "## Gaps\n\n- **0845**\n");
    }

    #[test]
    fn move_pin_moves_empty_rows() {
        let note = "## Gaps\n\n- **0845**\n  - why\n- **1115** lunch\n";
        let postimage = move_pin(note, 525, 555).expect("move");
        assert_eq!(
            postimage,
            "## Gaps\n\n- **0915**\n  - why\n- **1115** lunch\n"
        );
    }

    #[test]
    fn move_pin_note_move_removes_childless_empty_at_destination() {
        let note = "## Gaps\n\n- **0845** coffee\n- **0915**\n";
        let postimage = move_pin(note, 525, 555).expect("move");
        assert_eq!(postimage, "## Gaps\n\n- **0915** coffee\n");
    }

    #[test]
    fn move_pin_refuses_empty_with_children_or_note_at_destination() {
        let prose = "## Gaps\n\n- **0845** coffee\n- **0915**\n  - why\n";
        assert_eq!(move_pin(prose, 525, 555), Err(MoveRefusal::Taken));
        let taken = "## Gaps\n\n- **0845**\n- **0915** lunch\n";
        assert_eq!(move_pin(taken, 525, 555), Err(MoveRefusal::Taken));
    }
}
