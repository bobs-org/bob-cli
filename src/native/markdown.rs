// Shared #hide subtree pass. Edition-hiding (bob-cli-w1.4) calls
// hide_record_notes; track-hiding (bob-cli-w1.6) will too.
pub(crate) mod hidden_notes;
pub(crate) mod section_number;

use std::collections::BTreeSet;

mod fences;
#[cfg(test)]
pub(crate) use fences::test_structure_passes;
pub(crate) use fences::{
    after_list_marker, closes_fence, fence_marker, fenced_lines,
    has_unclosed_fence, leading_indentation_width, opener_info_start,
    strip_indent, FenceRange, MarkdownFence, MarkdownIndex,
};

pub(crate) fn strictly_closed_frontmatter_end(lines: &[&str]) -> Option<usize> {
    if lines.first().copied().map(str::trim_end) != Some("---") {
        return None;
    }
    lines
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(index, line)| (line.trim_end() == "---").then_some(index))
}

/// Parse an ATX heading into its `(level, title)`, where `level` is the number
/// of leading `#` characters.
pub(crate) fn atx_heading(line: &str) -> Option<(usize, &str)> {
    let line = markdown_indented_line(line)?;
    let hashes = line
        .as_bytes()
        .iter()
        .take_while(|byte| **byte == b'#')
        .count();
    if !(1..=6).contains(&hashes) {
        return None;
    }

    if line
        .as_bytes()
        .get(hashes)
        .is_some_and(|byte| !byte.is_ascii_whitespace())
    {
        return None;
    }

    Some((hashes, strip_closing_atx_hashes(line[hashes..].trim())))
}

fn strip_closing_atx_hashes(title: &str) -> &str {
    let trimmed = title.trim_end();
    let without_hashes = trimmed.trim_end_matches('#');
    if without_hashes.len() == trimmed.len() {
        return trimmed;
    }

    if without_hashes
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace)
    {
        without_hashes.trim_end()
    } else {
        trimmed
    }
}

fn markdown_indented_line(line: &str) -> Option<&str> {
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

/// Split a physical line into content and its terminator (`\n`, `\r\n`, or empty).
pub(crate) fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(content) = line.strip_suffix("\r\n") {
        (content, "\r\n")
    } else if let Some(content) = line.strip_suffix('\n') {
        (content, "\n")
    } else {
        (line, "")
    }
}

/// Parse a Setext underline into heading level 1 (`=`) or 2 (`-`).
///
/// Accepts 0–3 leading spaces and trailing whitespace. The remaining
/// characters must all be the same marker.
pub(crate) fn setext_underline(line: &str) -> Option<usize> {
    let line = markdown_indented_line(line)?;
    let trimmed = line.trim_end();
    let mut characters = trimmed.chars();
    let marker = characters.next()?;
    if !matches!(marker, '=' | '-') {
        return None;
    }
    characters
        .all(|character| character == marker)
        .then_some(if marker == '=' { 1 } else { 2 })
}

/// Inner text of a standalone HTML comment line, trimmed.
pub(crate) fn standalone_html_comment(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix("<!--")?.strip_suffix("-->")?;
    Some(inner.trim())
}

pub(crate) fn html_comment_opens(line: &str) -> bool {
    line.trim_start().starts_with("<!--")
}

pub(crate) fn html_comment_closes(line: &str) -> bool {
    line.contains("-->")
}

/// A blockquote line: 0–3 leading spaces followed by `>`.
pub(crate) fn is_blockquote_line(line: &str) -> bool {
    markdown_indented_line(line).is_some_and(|rest| rest.starts_with('>'))
}

/// Tags that start an HTML block even directly below a paragraph (CommonMark
/// kinds 1 and 6). Any other tag, or an autolink, is inline text there.
const HTML_BLOCK_TAGS: &str =
    "address article aside base basefont blockquote body caption center \
    col colgroup dd details dialog dir div dl dt fieldset figcaption \
    figure footer form frame frameset h1 h2 h3 h4 h5 h6 head header hr \
    html iframe legend li link main menu menuitem nav noframes ol \
    optgroup option p param pre script search section style summary \
    table tbody td textarea tfoot th thead title tr track ul";

/// Whether an HTML block starts here, even directly below a paragraph: a
/// comment, a declaration, or a block tag.
pub(crate) fn starts_html_block(line: &str) -> bool {
    let Some(rest) =
        markdown_indented_line(line).and_then(|line| line.strip_prefix('<'))
    else {
        return false;
    };
    if rest.starts_with(['!', '?']) {
        return true;
    }
    let tag = rest.strip_prefix('/').unwrap_or(rest);
    let end = tag
        .find(|character: char| !character.is_ascii_alphanumeric())
        .unwrap_or(tag.len());
    let (name, after) = tag.split_at(end);
    HTML_BLOCK_TAGS
        .split(' ')
        .any(|block| name.eq_ignore_ascii_case(block))
        && (after.is_empty()
            || after.starts_with([' ', '\t', '>'])
            || after.starts_with("/>"))
}

/// Document-level indented code: 4+ leading spaces on a non-blank line.
pub(crate) fn is_indented_code_line(line: &str) -> bool {
    !line.trim().is_empty()
        && line.bytes().take_while(|byte| *byte == b' ').count() >= 4
}

/// Line indexes that are not live Markdown content: strictly closed YAML
/// frontmatter, fenced code, and multiline `%%` / `<!-- -->` comments.
///
/// Fences are excluded before comments so an example comment inside a
/// code fence cannot hide real prose after the fence.
pub(crate) fn non_content_line_indexes(lines: &[&str]) -> BTreeSet<usize> {
    let logical: Vec<&str> =
        lines.iter().map(|line| split_line_ending(line).0).collect();
    let mut masked = BTreeSet::new();
    let body_start =
        if let Some(end) = strictly_closed_frontmatter_end(&logical) {
            masked.extend(0..=end);
            end + 1
        } else {
            0
        };
    let fenced = fenced_lines(&logical, body_start..logical.len());
    masked.extend(&fenced);
    let comment_input: Vec<&str> = logical
        .iter()
        .enumerate()
        .map(
            |(index, line)| {
                if fenced.contains(&index) {
                    ""
                } else {
                    *line
                }
            },
        )
        .collect();
    masked.extend(multiline_comment_lines(&comment_input));
    masked
}

/// Line indexes hidden inside multiline `%%` / HTML comment spans.
/// Callers exclude fences themselves.
pub(crate) fn multiline_comment_lines(lines: &[&str]) -> BTreeSet<usize> {
    let mut hidden = BTreeSet::new();
    for (open, close) in [("%%", "%%"), ("<!--", "-->")] {
        let mut inside = false;
        for (index, line) in lines.iter().enumerate() {
            let mut rest = *line;
            if !inside {
                let Some(start) = rest.find(open) else {
                    continue;
                };
                rest = &rest[start + open.len()..];
                if rest.contains(close) {
                    continue;
                }
                inside = true;
                hidden.insert(index);
            } else {
                hidden.insert(index);
                if rest.contains(close) {
                    inside = false;
                }
            }
        }
    }
    hidden
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setext_underline_accepts_levels_and_indent() {
        assert_eq!(setext_underline("==="), Some(1));
        assert_eq!(setext_underline("="), Some(1));
        assert_eq!(setext_underline("----"), Some(2));
        assert_eq!(setext_underline("  ---"), Some(2));
        assert_eq!(setext_underline("---   "), Some(2));
        assert_eq!(setext_underline("    ---"), None);
        assert_eq!(setext_underline("- -"), None);
        assert_eq!(setext_underline("***"), None);
    }

    #[test]
    fn standalone_html_comment_reads_inner_text() {
        assert_eq!(
            standalone_html_comment("<!-- bob:task-status-group:v1:active -->"),
            Some("bob:task-status-group:v1:active")
        );
        assert_eq!(
            standalone_html_comment("  <!--  spaced  -->  "),
            Some("spaced")
        );
        assert_eq!(standalone_html_comment("<!-- unterminated"), None);
        assert_eq!(standalone_html_comment("not a comment"), None);
    }

    #[test]
    fn blockquote_and_indented_code_detection() {
        assert!(is_blockquote_line("> quoted"));
        assert!(is_blockquote_line("  > quoted"));
        assert!(!is_blockquote_line("    > four spaces"));
        assert!(is_indented_code_line("    code"));
        assert!(!is_indented_code_line("   almost"));
        assert!(!is_indented_code_line(""));
    }

    #[test]
    fn html_blocks_start_at_block_tags_and_comments_only() {
        for line in [
            "<!-- note -->",
            "<?xml ?>",
            "<div>",
            "  <DIV class=\"a\">",
            "</details>",
            "<hr/>",
            "<h2",
        ] {
            assert!(starts_html_block(line), "{line}");
        }
        for line in [
            "<https://example.com>",
            "<kbd>Esc</kbd> leaves",
            "<span>",
            "<divider>",
            "<div-x>",
            "< div>",
            "    <div>",
            "text <div>",
        ] {
            assert!(!starts_html_block(line), "{line}");
        }
    }

    #[test]
    fn split_line_ending_preserves_crlf_lf_and_none() {
        assert_eq!(split_line_ending("ab\r\n"), ("ab", "\r\n"));
        assert_eq!(split_line_ending("ab\n"), ("ab", "\n"));
        assert_eq!(split_line_ending("ab"), ("ab", ""));
    }

    #[test]
    fn non_content_indexes_mask_frontmatter_fences_and_comments() {
        let contents = "\
---
type: [[area]]
---
visible
```
- [x] fenced #task
%%
comment in fence
%%
```
%%
- [x] percent comment #task
%%
<!--
- [x] html comment #task
-->
after
";
        let lines: Vec<&str> = contents.split_inclusive('\n').collect();
        let masked = non_content_line_indexes(&lines);
        let visible: Vec<&str> = lines
            .iter()
            .enumerate()
            .filter(|(index, _)| !masked.contains(index))
            .map(|(_, line)| split_line_ending(line).0)
            .collect();
        assert_eq!(visible, ["visible", "after"]);
    }

    #[test]
    fn non_content_indexes_do_not_let_fenced_comments_hide_prose() {
        let contents = "\
```
%%
still in fence
```
visible after fence
%%
hidden
%%
";
        let lines: Vec<&str> = contents.split_inclusive('\n').collect();
        let masked = non_content_line_indexes(&lines);
        let visible: Vec<&str> = lines
            .iter()
            .enumerate()
            .filter(|(index, _)| !masked.contains(index))
            .map(|(_, line)| split_line_ending(line).0)
            .collect();
        assert_eq!(visible, ["visible after fence"]);
    }
}
