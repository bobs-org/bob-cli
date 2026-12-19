//! Shared projection of record-note bullets tagged with the whole token #hide.

use super::{
    closes_fence, fence_marker, split_line_ending,
    strictly_closed_frontmatter_end,
};
use crate::native::records::notes_section::strip_empty_notes_sections;

const HIDE_TAG: &str = "#hide";
const TASK_TAG: &str = "#task";
const MASK: char = '\u{10FFFF}';

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HiddenNotes {
    pub(crate) text: String,
    pub(crate) hidden: usize,
}

#[derive(Default)]
struct InlineState {
    percent_comment: bool,
    html_comment: bool,
}

#[derive(Clone, Copy)]
struct ListItem<'a> {
    indentation: usize,
    text: &'a str,
}

/// Whether a list item's text carries a live #hide tag.
///
/// The text starts after the list marker. Task rows and checkbox rows are
/// deliberately outside the note rule. The record-body pass uses the
/// masked twin; this wrapper stays for the later ordinary-note AST pass.
#[allow(dead_code)]
pub(crate) fn marker_line_hides(item_text: &str) -> bool {
    if is_checkbox(item_text) {
        return false;
    }
    let masked = mask_inline_line(item_text, &mut InlineState::default());
    marker_line_hides_masked(&masked)
}

fn marker_line_hides_masked(item_text: &str) -> bool {
    !is_checkbox(item_text)
        && !contains_tag(item_text, TASK_TAG)
        && contains_tag(item_text, HIDE_TAG)
}

/// Drop tagged list-item roots and their indented subtrees.
///
/// This pass keeps source line bytes intact, including frontmatter, a BOM, and
/// the original line endings. It returns the original string unchanged when
/// no note root is hidden.
pub(crate) fn strip_hidden_notes(raw: &str) -> HiddenNotes {
    let raw_lines: Vec<&str> = raw.split_inclusive('\n').collect();
    if raw_lines.is_empty() {
        return HiddenNotes {
            text: raw.to_owned(),
            hidden: 0,
        };
    }

    let mut logical_lines = Vec::with_capacity(raw_lines.len());
    for (index, raw_line) in raw_lines.iter().enumerate() {
        let content = split_line_ending(raw_line).0;
        logical_lines.push(if index == 0 {
            content
                .strip_prefix('\u{feff}')
                .unwrap_or(content)
                .to_owned()
        } else {
            content.to_owned()
        });
    }
    let logical_refs: Vec<&str> =
        logical_lines.iter().map(String::as_str).collect();
    let body_start = strictly_closed_frontmatter_end(&logical_refs)
        .map_or(0, |closing| closing + 1);

    let mut visible_lines = logical_lines.clone();
    let mut fenced = vec![false; raw_lines.len()];
    let mut comments = InlineState::default();
    let mut open_fence = None;
    for index in body_start..raw_lines.len() {
        let line = &logical_lines[index];
        if let Some((open, relative)) = open_fence {
            fenced[index] = true;
            if closes_fence(line, open)
                || matches!((relative, list_item(line)), (Some(marker), Some(item)) if closes_fence(item.text, marker))
            {
                open_fence = None;
            }
            continue;
        }

        let masked = mask_inline_line(line, &mut comments);
        visible_lines[index] = masked;
        if let Some(open) = fence_marker(&visible_lines[index]) {
            fenced[index] = true;
            // The record-note projection also accepts examples written
            // as a sequence of bullets, each with a list-relative marker.
            // Keep this convention local to the #hide vectors.
            let relative =
                list_item(line).and_then(|item| fence_marker(item.text));
            open_fence = Some((open, relative));
        }
    }

    let mut removed = vec![false; raw_lines.len()];
    let mut hidden = 0;
    let mut index = body_start;
    while index < raw_lines.len() {
        if fenced[index] {
            index += 1;
            continue;
        }
        let Some(item) = list_item(&visible_lines[index]) else {
            index += 1;
            continue;
        };
        if contains_tag(item.text, TASK_TAG) {
            // A `#task` line owns its block (task anatomy). Its note bullets
            // are task notes, where `#hide` keeps its task-side meaning, so
            // nothing nested under the task hides here.
            index = subtree_end(&logical_lines, index, item.indentation);
            continue;
        }
        if !marker_line_hides_masked(item.text) {
            index += 1;
            continue;
        }

        let end = subtree_end(&logical_lines, index, item.indentation);
        if (index + 1..end)
            .any(|child| !fenced[child] && line_is_task(&visible_lines[child]))
        {
            // Keep a note subtree intact if it contains a task or checklist.
            index = end;
            continue;
        }

        removed[index..end].fill(true);
        hidden += 1;
        index = end;
    }

    if hidden == 0 {
        return HiddenNotes {
            text: raw.to_owned(),
            hidden: 0,
        };
    }

    let mut text = String::with_capacity(raw.len());
    for (index, raw_line) in raw_lines.iter().enumerate() {
        if !removed[index] {
            text.push_str(raw_line);
        }
    }
    HiddenNotes { text, hidden }
}

/// Hide record notes and remove an empty level-two Notes section.
pub(crate) fn hide_record_notes(raw: &str) -> HiddenNotes {
    let mut result = strip_hidden_notes(raw);
    if result.hidden > 0
        && let Some(text) = strip_empty_notes_sections(&result.text)
    {
        result.text = text;
    }
    result
}

/// Shared task-tag boundaries, also used by projects::tags.
pub(crate) fn is_task_tag_left_boundary(character: char) -> bool {
    character.is_whitespace() || matches!(character, '(' | '[' | '{')
}

/// Shared task-tag boundaries, also used by projects::tags.
pub(crate) fn is_task_tag_right_boundary(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            ']' | ')' | '}' | ':' | '.' | ',' | ';' | '!' | '?'
        )
}

fn contains_tag(text: &str, tag: &str) -> bool {
    let mut offset = 0;
    while offset < text.len() {
        let Some(relative) = text[offset..].find(tag) else {
            return false;
        };
        let start = offset + relative;
        let end = start + tag.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        if before.is_none_or(is_task_tag_left_boundary)
            && after.is_none_or(is_task_tag_right_boundary)
        {
            return true;
        }
        offset = end;
    }
    false
}

fn is_checkbox(text: &str) -> bool {
    let text = text.trim_start();
    let bytes = text.as_bytes();
    bytes.len() >= 3
        && bytes[0] == b'['
        && bytes[2] == b']'
        && matches!(bytes[1], b' ' | b'x' | b'X' | b'-' | b'>' | b'/' | b'?')
        && bytes.get(3).is_none_or(|byte| byte.is_ascii_whitespace())
}

fn line_is_task(line: &str) -> bool {
    list_item(line).is_some_and(|item| {
        is_checkbox(item.text) || contains_tag(item.text, TASK_TAG)
    })
}

fn subtree_end(lines: &[String], root: usize, indentation: usize) -> usize {
    let mut end = root + 1;
    while end < lines.len() {
        let line = &lines[end];
        if !line.trim().is_empty() && indentation_columns(line) <= indentation {
            break;
        }
        end += 1;
    }
    end
}

fn indentation_columns(line: &str) -> usize {
    let mut columns = 0;
    for character in line.chars() {
        match character {
            ' ' => columns += 1,
            '\t' => columns += 4 - columns % 4,
            _ => break,
        }
    }
    columns
}

fn list_item(line: &str) -> Option<ListItem<'_>> {
    let mut byte_index = 0;
    let mut indentation = 0;
    for (index, character) in line.char_indices() {
        match character {
            ' ' => {
                indentation += 1;
                byte_index = index + 1;
            }
            '\t' => {
                indentation += 4 - indentation % 4;
                byte_index = index + 1;
            }
            _ => break,
        }
    }
    let bytes = line.as_bytes();
    let marker_start = byte_index;
    let &first = bytes.get(marker_start)?;
    let marker_end = if matches!(first, b'-' | b'*' | b'+') {
        marker_start + 1
    } else if first.is_ascii_digit() {
        let mut cursor = marker_start;
        while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor += 1;
        }
        if !bytes
            .get(cursor)
            .is_some_and(|byte| matches!(*byte, b'.' | b')'))
        {
            return None;
        }
        cursor + 1
    } else {
        return None;
    };
    if !matches!(bytes.get(marker_end), Some(b' ' | b'\t')) {
        return None;
    }
    Some(ListItem {
        indentation,
        text: &line[marker_end + 1..],
    })
}

fn mask_inline_line(line: &str, state: &mut InlineState) -> String {
    let mut output = String::with_capacity(line.len());
    let mut copied_through = 0;
    let mut index = 0;
    while index < line.len() {
        if state.percent_comment {
            if let Some(relative) = line[index..].find("%%") {
                let end = index + relative + 2;
                output.push_str(&line[copied_through..index]);
                push_masked(&mut output, &line[index..end]);
                copied_through = end;
                index = end;
                state.percent_comment = false;
                continue;
            }
            output.push_str(&line[copied_through..index]);
            push_masked(&mut output, &line[index..]);
            return output;
        }
        if state.html_comment {
            if let Some(relative) = line[index..].find("-->") {
                let end = index + relative + 3;
                output.push_str(&line[copied_through..index]);
                push_masked(&mut output, &line[index..end]);
                copied_through = end;
                index = end;
                state.html_comment = false;
                continue;
            }
            output.push_str(&line[copied_through..index]);
            push_masked(&mut output, &line[index..]);
            return output;
        }

        if line.as_bytes()[index] == b'\x60' {
            let run = byte_run(line, index, b'\x60');
            if let Some(end) = code_span_end(line, index + run, run) {
                output.push_str(&line[copied_through..index]);
                push_masked(&mut output, &line[index..end]);
                copied_through = end;
                index = end;
                continue;
            }
            index += run;
            continue;
        }

        if line[index..].starts_with("%%") {
            if let Some(relative) = line[index + 2..].find("%%") {
                let end = index + 2 + relative + 2;
                output.push_str(&line[copied_through..index]);
                push_masked(&mut output, &line[index..end]);
                copied_through = end;
                index = end;
            } else {
                output.push_str(&line[copied_through..index]);
                push_masked(&mut output, &line[index..]);
                state.percent_comment = true;
                return output;
            }
            continue;
        }
        if line[index..].starts_with("<!--") {
            if let Some(relative) = line[index + 4..].find("-->") {
                let end = index + 4 + relative + 3;
                output.push_str(&line[copied_through..index]);
                push_masked(&mut output, &line[index..end]);
                copied_through = end;
                index = end;
            } else {
                output.push_str(&line[copied_through..index]);
                push_masked(&mut output, &line[index..]);
                state.html_comment = true;
                return output;
            }
            continue;
        }

        if line[index..].starts_with("![[") || line[index..].starts_with("[[") {
            let start = if line[index..].starts_with("![[") {
                index + 1
            } else {
                index
            };
            if let Some(relative) = line[start + 2..].find("]]") {
                let end = start + 2 + relative + 2;
                output.push_str(&line[copied_through..index]);
                push_masked(&mut output, &line[index..end]);
                copied_through = end;
                index = end;
                continue;
            }
            output.push_str(&line[copied_through..index]);
            push_masked(&mut output, &line[index..]);
            return output;
        }

        if line[index..].starts_with("](")
            && let Some(end) = link_destination_end(line, index + 1)
        {
            output.push_str(&line[copied_through..index]);
            push_masked(&mut output, &line[index..end]);
            copied_through = end;
            index = end;
            continue;
        }
        if line.as_bytes()[index] == b'<'
            && let Some(end) = autolink_end(line, index)
        {
            output.push_str(&line[copied_through..index]);
            push_masked(&mut output, &line[index..end]);
            copied_through = end;
            index = end;
            continue;
        }
        if starts_bare_url(line, index) {
            let end = line[index..]
                .char_indices()
                .find_map(|(relative, character)| {
                    character.is_whitespace().then_some(index + relative)
                })
                .unwrap_or(line.len());
            output.push_str(&line[copied_through..index]);
            push_masked(&mut output, &line[index..end]);
            copied_through = end;
            index = end;
            continue;
        }

        index += line[index..].chars().next().expect("character").len_utf8();
    }
    output.push_str(&line[copied_through..]);
    output
}

fn byte_run(text: &str, start: usize, byte: u8) -> usize {
    text.as_bytes()[start..]
        .iter()
        .take_while(|candidate| **candidate == byte)
        .count()
}

fn code_span_end(
    text: &str,
    mut index: usize,
    opening_run: usize,
) -> Option<usize> {
    while index < text.len() {
        if text.as_bytes()[index] == b'\x60' {
            let run = byte_run(text, index, b'\x60');
            if run == opening_run {
                return Some(index + run);
            }
            index += run;
        } else {
            index += text[index..].chars().next()?.len_utf8();
        }
    }
    None
}

fn link_destination_end(text: &str, opening_paren: usize) -> Option<usize> {
    let mut depth = 0;
    let mut escaped = false;
    for (relative, character) in text[opening_paren..].char_indices() {
        let index = opening_paren + relative;
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '(' {
            depth += 1;
        } else if character == ')' {
            depth -= 1;
            if depth == 0 {
                return Some(index + 1);
            }
        }
    }
    None
}

fn autolink_end(text: &str, start: usize) -> Option<usize> {
    let relative = text[start + 1..].find('>')?;
    let end = start + 1 + relative + 1;
    (!text[start..end].chars().any(char::is_whitespace)).then_some(end)
}

fn starts_bare_url(text: &str, index: usize) -> bool {
    ["https://", "http://", "www."]
        .iter()
        .any(|prefix| text[index..].starts_with(prefix))
}

fn push_masked(output: &mut String, value: &str) {
    for character in value.chars() {
        if character.is_whitespace() {
            output.push(character);
        } else {
            output.push(MASK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::Value;

    const VECTORS: &str =
        include_str!("../../../tests/fixtures/hidden_notes/vectors.json");

    #[test]
    fn shared_vectors_match_the_subtree_pass() {
        let vectors: Value =
            serde_json::from_str(VECTORS).expect("valid hidden-note vectors");
        assert_eq!(vectors["schema_version"], 1);
        let cases = vectors["cases"].as_array().expect("case list");
        assert!(!cases.is_empty());
        for case in cases {
            let name = case["name"].as_str().unwrap_or("unnamed");
            let input = case["input"].as_str().expect("input");
            let expected = case["output"].as_str().expect("output");
            let expected_hidden =
                case["hidden"].as_u64().expect("hidden count") as usize;
            let actual = hide_record_notes(input);
            assert_eq!(actual.text, expected, "{name}");
            assert_eq!(actual.hidden, expected_hidden, "{name}");
        }
    }

    #[test]
    fn marker_predicate_respects_boundaries_and_inline_masks() {
        for text in [
            "#hidden",
            "#hide/x",
            "#hide-x",
            "#Hide",
            "code \u{60}#hide\u{60}",
            r"\#hide",
            "%%#hide%%",
            "<!-- #hide -->",
            "[[#hide]]",
            "[label](https://example.com/#hide)",
            "<https://example.com/#hide>",
            "https://example.com/#hide",
            "#task #hide",
            "[ ] #hide",
        ] {
            assert!(!marker_line_hides(text), "{text}");
        }
        for text in [
            "#hide",
            "before #hide after",
            "#hide.",
            "(#hide)",
            "[#hide]",
        ] {
            assert!(marker_line_hides(text), "{text}");
        }
    }

    fn lines_are_subsequence(output: &str, input: &str) -> bool {
        let mut input_lines = input.split_inclusive('\n');
        output
            .split_inclusive('\n')
            .all(|wanted| input_lines.by_ref().any(|line| line == wanted))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(40))]

        #[test]
        fn no_hide_input_is_returned_byte_for_byte(
            lines in prop::collection::vec("[a-zA-Z0-9 ]{0,30}", 0..40)
        ) {
            let input = format!("{}\n", lines.join("\n"));
            prop_assert_eq!(strip_hidden_notes(&input).text, input);
        }

        #[test]
        fn output_lines_are_a_subsequence(
            lines in prop::collection::vec("[a-zA-Z0-9 #*+().,!?-]{0,35}", 0..40)
        ) {
            let input = format!("{}\n", lines.join("\n"));
            let output = strip_hidden_notes(&input).text;
            prop_assert!(lines_are_subsequence(&output, &input));
        }

        #[test]
        fn pass_is_idempotent(
            lines in prop::collection::vec("[a-zA-Z0-9 #*+().,!?-]{0,35}", 0..40)
        ) {
            let input = format!("{}\n", lines.join("\n"));
            let once = hide_record_notes(&input).text;
            let twice = hide_record_notes(&once).text;
            prop_assert_eq!(twice, once);
        }
    }
}
