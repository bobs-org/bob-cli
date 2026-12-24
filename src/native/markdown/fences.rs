//! Physical Markdown lines. A fence is one opaque child of its enclosing
//! list item. No line in its body can open another list, task or fence.

use std::{collections::BTreeSet, ops::Range};

use super::{atx_heading, split_line_ending, strictly_closed_frontmatter_end};

pub(crate) fn after_list_marker(line: &str, index: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    if matches!(bytes.get(index), Some(b'-' | b'*' | b'+')) {
        return bytes
            .get(index + 1)
            .is_some_and(u8::is_ascii_whitespace)
            .then_some(index + 1);
    }
    let digits = bytes[index..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 || !matches!(bytes.get(index + digits), Some(b'.' | b')')) {
        return None;
    }
    bytes
        .get(index + digits + 1)
        .is_some_and(u8::is_ascii_whitespace)
        .then_some(index + digits + 1)
}

const TAB_WIDTH: usize = 4;

fn next_column(column: usize, byte: u8) -> usize {
    match byte {
        b'\t' => column + TAB_WIDTH - column % TAB_WIDTH,
        _ => column + 1,
    }
}

/// Consume whole indentation bytes up to a visual column. A tab crossing
/// the boundary belongs to the payload and must survive as a tab.
fn indentation(line: &str, limit: usize) -> (usize, usize) {
    let mut column = 0;
    let mut bytes = 0;
    for byte in line.bytes().take_while(|b| matches!(b, b' ' | b'\t')) {
        let next = next_column(column, byte);
        if next > limit {
            break;
        }
        column = next;
        bytes += 1;
    }
    (bytes, column)
}

pub(crate) fn leading_indentation_width(line: &str) -> usize {
    indentation(line, usize::MAX).1
}

/// Byte offset after consuming up to `max_columns` columns of leading spaces
/// and tabs, matching CommonMark fence body indentation stripping.
pub(crate) fn strip_indent(line: &str, max_columns: usize) -> usize {
    indentation(line, max_columns).0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MarkdownFence {
    pub(crate) character: u8,
    pub(crate) length: usize,
    pub(crate) content_indent_col: usize,
}

#[derive(Debug, Clone, Copy)]
struct Prefix {
    indent_col: usize,
    body_start: usize,
    body_col: usize,
    list: bool,
}

impl Prefix {
    fn parse(line: &str) -> Self {
        let (indent, indent_col) = indentation(line, usize::MAX);
        let after = after_list_marker(line, indent);
        let mut body_start = after.unwrap_or(indent);
        let mut body_col = indent_col + (body_start - indent);
        for b in line[body_start..]
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
        {
            body_col = next_column(body_col, b);
            body_start += 1;
        }
        Self {
            indent_col,
            body_start,
            body_col,
            list: after.is_some(),
        }
    }

    fn opener(self, line: &str) -> Option<MarkdownFence> {
        let rest = &line[self.body_start..];
        let character = *rest.as_bytes().first()?;
        if !matches!(character, b'`' | b'~') {
            return None;
        }
        let length = rest.bytes().take_while(|b| *b == character).count();
        if length < 3 || (character == b'`' && rest[length..].contains('`')) {
            return None;
        }
        Some(MarkdownFence {
            character,
            length,
            content_indent_col: self.body_col,
        })
    }
}

pub(crate) fn fence_marker(line: &str) -> Option<MarkdownFence> {
    Prefix::parse(line).opener(line)
}

/// Byte offset where a fence opener's info string starts: the end of the
/// backtick/tilde run that [`fence_marker`] recognized on the same line.
pub(crate) fn opener_info_start(line: &str, marker: &MarkdownFence) -> usize {
    Prefix::parse(line).body_start + marker.length
}

pub(crate) fn closes_fence(line: &str, open: MarkdownFence) -> bool {
    let (start, column) = indentation(line, usize::MAX);
    // Never parse a list prefix here. A marker after a bullet is literal.
    closes_at(column, &line[start..], open)
}

fn closes_at(column: usize, rest: &str, open: MarkdownFence) -> bool {
    if column != open.content_indent_col {
        return false;
    }
    let run = rest.bytes().take_while(|b| *b == open.character).count();
    run >= open.length && rest[run..].trim().is_empty()
}

/// Zero-based physical lines, exclusive ends. The source bytes include
/// both marker lines and their original terminators, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FenceRange {
    pub(crate) open_line: usize,
    pub(crate) close_line: Option<usize>,
    pub(crate) end_line: usize,
    pub(crate) bytes: Range<usize>,
    pub(crate) marker: MarkdownFence,
    pub(crate) container_prefix: String,
    pub(crate) info: String,
    pub(crate) owner_task_line: Option<usize>,
    pub(crate) is_direct_child: bool,
    pub(crate) ambiguous_indent: bool,
}

impl FenceRange {
    fn read(
        lines: &[&str],
        open_line: usize,
        offset: usize,
        prefix: Prefix,
        marker: MarkdownFence,
        parent: Option<&ListItem>,
    ) -> Self {
        let line = split_line_ending(lines[open_line]).0;
        let owner_task_line = parent.and_then(|p| p.owner);
        let is_direct_child =
            parent.is_some_and(|p| Some(p.line) == owner_task_line);
        // A task's content starts after "- ". Without an intervening
        // list item, a jump past a full tab stop has uncertain depth.
        let ambiguous_indent = is_direct_child
            && parent.is_some_and(|p| {
                !(2..=TAB_WIDTH).contains(&(prefix.indent_col - p.column))
            });
        let mut end_line = open_line + 1;
        let mut end = offset + lines[open_line].len();
        let mut close_line = None;
        while end_line < lines.len() {
            let raw = lines[end_line];
            let body = split_line_ending(raw).0;
            let (start, column) = indentation(body, usize::MAX);
            let rest = &body[start..];
            // A bullet creates its own container. Bare fences can include
            // plain text at column zero (including in dependency examples).
            // Only an outdented structural sibling ends that list context.
            if !rest.is_empty()
                && ((prefix.list && column < marker.content_indent_col)
                    || (parent.is_some_and(|p| column <= p.column)
                        && (after_list_marker(body, start).is_some()
                            || rest.starts_with('>')
                            || atx_heading(rest).is_some()
                            || fence_marker(rest).is_some())))
            {
                break;
            }
            end += raw.len();
            end_line += 1;
            if closes_at(column, rest, marker) {
                close_line = Some(end_line - 1);
                break;
            }
        }
        Self {
            open_line,
            close_line,
            end_line,
            bytes: offset..end,
            marker,
            container_prefix: line[..prefix.body_start].to_owned(),
            info: line[prefix.body_start + marker.length..].to_owned(),
            owner_task_line,
            is_direct_child,
            ambiguous_indent,
        }
    }

    /// Only a closed fence has a framing break to remove. Preserve every
    /// other line ending, including those on otherwise empty body lines.
    pub(crate) fn payload(&self, contents: &str) -> Option<String> {
        let close = self.close_line?;
        let mut text = String::new();
        let body_len = close - self.open_line - 1;
        for (i, raw) in contents[self.bytes.clone()]
            .split_inclusive('\n')
            .skip(1)
            .take(body_len)
            .enumerate()
        {
            let (start, _) = indentation(raw, self.marker.content_indent_col);
            let body = &raw[start..];
            text.push_str(if i + 1 == body_len {
                split_line_ending(body).0
            } else {
                body
            });
        }
        Some(text)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct LineInfo {
    /// Eligible for task / ID discovery (outside YAML, quotes and fences).
    pub(crate) live: bool,
    pub(crate) parent: Option<usize>,
    pub(crate) fence: Option<usize>,
    /// End byte and nonblank descendant count for list items. A fence
    /// contributes one row, regardless of how many lines it contains.
    pub(crate) block_end: usize,
    pub(crate) child_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MarkdownIndex {
    pub(crate) fences: Vec<FenceRange>,
    pub(crate) lines: Vec<LineInfo>,
}

struct ListItem {
    line: usize,
    column: usize,
    outline_column: usize,
    owner: Option<usize>,
    row: usize,
}

#[cfg(test)]
thread_local! {
    static STRUCTURE_PASSES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// How many times this thread has read a text's structure, for the tests
/// that keep repeated whole-note work out of the previews.
#[cfg(test)]
pub(crate) fn test_structure_passes() -> usize {
    STRUCTURE_PASSES.get()
}

impl MarkdownIndex {
    /// Structural view for readers that do not need task status or ownership.
    pub(crate) fn parse(contents: &str) -> Self {
        Self::scan(contents, |_, _| false)
    }

    pub(crate) fn fenced_lines(&self) -> BTreeSet<usize> {
        self.fences
            .iter()
            .flat_map(|f| f.open_line..f.end_line)
            .collect()
    }

    pub(crate) fn is_child_of(&self, line: usize, parent: usize) -> bool {
        self.lines
            .get(line)
            .is_some_and(|info| info.live && info.parent == Some(parent))
    }

    /// Visit live lines in source order. Only the caller recognizes tasks,
    /// so ownership always uses the same settings as task discovery.
    pub(crate) fn scan<'a>(
        contents: &'a str,
        visit: impl FnMut(usize, &'a str) -> bool,
    ) -> Self {
        let lines: Vec<_> = contents.split_inclusive('\n').collect();
        let mut index = Self {
            fences: Vec::new(),
            lines: vec![LineInfo::default(); lines.len()],
        };
        index.scan_lines(&lines, 0..lines.len(), visit);
        index
    }

    #[cfg_attr(not(test), allow(dead_code))] // Byte-oriented transfer readers.
    pub(crate) fn fence_at_byte(&self, offset: usize) -> Option<&FenceRange> {
        let next = self.fences.partition_point(|f| f.bytes.end <= offset);
        self.fences.get(next).filter(|f| f.bytes.contains(&offset))
    }

    fn scan_lines<'a>(
        &mut self,
        lines: &[&'a str],
        range: Range<usize>,
        mut visit: impl FnMut(usize, &'a str) -> bool,
    ) {
        #[cfg(test)]
        STRUCTURE_PASSES.set(STRUCTURE_PASSES.get() + 1);
        let mut stack: Vec<ListItem> = Vec::new();
        let mut i = range.start;
        if i == 0
            && let Some(end) =
                strictly_closed_frontmatter_end(&lines[..range.end])
        {
            i = end + 1;
        }
        let mut offset =
            lines[range.start..i].iter().map(|s| s.len()).sum::<usize>();
        let mut block_end = offset;
        let mut row = 0;
        while i < range.end {
            let raw = lines[i];
            let line = split_line_ending(raw).0;
            if line.trim().is_empty() {
                offset += raw.len();
                i += 1;
                continue;
            }

            let prefix = Prefix::parse(line);
            let opener = prefix.opener(line);
            // Bob outlines allow a tab and two spaces as sibling list
            // indentation (drawer vector DV1). Fence containers always
            // use physical tab stops, including a bullet opener.
            let outline_column = line
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .map(|b| if b == b'\t' { 2 } else { 1 })
                .sum();
            while stack.last().is_some_and(|item| {
                item.column >= prefix.indent_col
                    || (prefix.list
                        && opener.is_none()
                        && item.outline_column >= outline_column)
            }) {
                self.finish(stack.pop().unwrap(), block_end, row);
            }
            let parent = stack.last();
            if let Some(info) = self.lines.get_mut(i) {
                info.parent = parent.map(|p| p.line);
            }

            row += 1;
            if let Some(marker) = opener {
                let fence = FenceRange::read(
                    &lines[..range.end],
                    i,
                    offset,
                    prefix,
                    marker,
                    parent,
                );
                if let Some(rows) = self.lines.get_mut(i..fence.end_line) {
                    for info in rows {
                        info.fence = Some(self.fences.len());
                    }
                }
                // An unclosed range excludes the sibling. Visit it next.
                i = fence.end_line;
                offset = fence.bytes.end;
                block_end = offset;
                self.fences.push(fence);
                continue;
            }

            let quoted = line[prefix.body_start..].starts_with('>');
            if let Some(info) = self.lines.get_mut(i) {
                info.live = !quoted;
            }
            let task = !quoted && visit(i, line);
            if prefix.list || task {
                stack.push(ListItem {
                    line: i,
                    column: prefix.indent_col,
                    outline_column,
                    owner: if task {
                        Some(i)
                    } else {
                        parent.and_then(|p| p.owner)
                    },
                    row,
                });
            }
            offset += raw.len();
            block_end = offset;
            i += 1;
        }
        for item in stack {
            self.finish(item, block_end, row);
        }
    }

    fn finish(&mut self, item: ListItem, end: usize, row: usize) {
        if let Some(info) = self.lines.get_mut(item.line) {
            info.block_end = end;
            info.child_count = row - item.row;
        }
    }
}

/// Range callers only need the fences. Skip per-line facts and avoid
/// walking the rest of the note for a section-only scan.
fn scan_fences(lines: &[&str], range: Range<usize>) -> MarkdownIndex {
    let mut index = MarkdownIndex::default();
    if !range.is_empty() {
        index.scan_lines(lines, range, |_, _| false);
    }
    index
}

pub(crate) fn fenced_lines(
    lines: &[&str],
    range: Range<usize>,
) -> BTreeSet<usize> {
    scan_fences(lines, range).fenced_lines()
}

pub(crate) fn has_unclosed_fence(lines: &[&str]) -> bool {
    scan_fences(lines, 0..lines.len())
        .fences
        .iter()
        .any(|fence| fence.close_line.is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_and_markers_use_the_physical_container() {
        for (prefix, column) in [
            ("", 0),
            ("  ", 2),
            ("\t", 4),
            (" \t  ", 6),
            ("\t- ", 6),
            ("  * ", 4),
            ("  +\t", 4),
            ("\t12. ", 8),
            ("\t3)\t", 8),
        ] {
            let open = fence_marker(&format!("{prefix}````lang")).unwrap();
            assert_eq!(open.content_indent_col, column);
            let pad = " ".repeat(column);
            for wrong in ["```", "~~~~", "```` lang", "- ````", "  ````"] {
                assert!(!closes_fence(&format!("{pad}{wrong}"), open));
            }
            assert!(closes_fence(&format!("{pad}````` \t\r\n"), open));
            assert!(closes_fence(&format!("{pad}````"), open));
        }
        for invalid in [
            "  ``",
            "~~",
            "1.```",
            "-```",
            "  ```lang`",
            "> ```",
            "\t- > ~~~",
        ] {
            assert_eq!(fence_marker(invalid), None);
        }
        assert!(fence_marker("~~~lang`").is_some());
    }

    #[test]
    fn masks_include_markers_and_reprocess_container_exits() {
        let lines = [
            "before",
            "- item",
            "\t- ~~~~md",
            "\t  - ~~~~",
            "\t  ~~~",
            "\t   ~~~~",
            "\t  ````",
            "\t  ~~~~suffix",
            "\t  ~~~~~",
            "\t- next",
            "\t\t```",
            "",
            "\t\t- literal",
            "\t- sibling",
            "~~~",
            "final",
        ];
        assert_eq!(
            fenced_lines(&lines, 1..14),
            (2..=8).chain(10..=12).collect()
        );
        assert_eq!(
            fenced_lines(&lines, 14..lines.len()),
            BTreeSet::from([14, 15])
        );
        assert_eq!(fenced_lines(&lines, 2..6), (2..6).collect());
    }
}
