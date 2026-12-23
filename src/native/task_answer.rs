//! The answer bullet of a question task (`docs/task-anatomy.md` §Answer
//! rows).
//!
//! One managed direct child of a `#task` holds its answer:
//!
//! ```markdown
//! - 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Run the pair command.
//! 	- Pairing is per device.
//! ```
//!
//! The bytes are recognized on every task, whatever its type. Rows beneath
//! the bullet are ordinary notes, and the same text anywhere deeper is a
//! note too. A task has at most one answer; writers refuse a second with
//! [`DUPLICATE_ANSWER`]. [`content`] reads what an answer says and renders a
//! new one.
//!
//! This module is pure: no filesystem, no clock.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    capture::list_item_body,
    markdown::split_line_ending,
    note_tasks::NoteTaskScan,
    task_children::{classify_task_child, TaskChildKind},
    task_dependencies::blocks::is_cancel_log,
};

pub(crate) mod content;

/// The answer emoji without its variation selector. Writers add U+FE0F.
const ANSWER_EMOJI: char = '\u{1F170}';
const VARIATION_SELECTOR: char = '\u{FE0F}';
const ANSWER_LABEL: &str = "**ANSWER:**";

/// Stable code for a task that holds more than one answer bullet.
pub(crate) const DUPLICATE_ANSWER: &str = "duplicate_answer";

/// The answer marker's byte range in `line`: from the emoji through the
/// label and the blanks after it. `None` for any other line.
fn marker_range(line: &str) -> Option<std::ops::Range<usize>> {
    let body = list_item_body(line)?;
    let rest = body.strip_prefix(ANSWER_EMOJI)?;
    let rest = rest.strip_prefix(VARIATION_SELECTOR).unwrap_or(rest);
    let rest = rest
        .trim_start_matches([' ', '\t'])
        .strip_prefix(ANSWER_LABEL)?
        .trim_start_matches([' ', '\t']);
    Some(line.len() - body.len()..line.len() - rest.len())
}

/// Whether `line` has the text of an answer bullet. Only a direct child of
/// a task is one; callers that see deeper lines check the parent first.
pub(crate) fn is_answer_text(line: &str) -> bool {
    marker_range(line).is_some()
}

/// What an answer bullet says once a mark stands in for its list marker and
/// emoji: the label and everything after it. `None` for any other line.
pub(crate) fn answer_row_text(line: &str) -> Option<&str> {
    let (content, _) = split_line_ending(line);
    let marker = marker_range(content)?;
    let label = content[marker.clone()].find(ANSWER_LABEL)?;
    Some(&content[marker.start + label..])
}

/// Whether physical line `index` is a task's answer bullet: a live direct
/// child with the text of one.
fn is_answer_head(lines: &[&str], scan: &NoteTaskScan, index: usize) -> bool {
    scan.markdown.lines.get(index).is_some_and(|info| {
        info.live
            && scan.task_at(index).is_none()
            && info
                .parent
                .is_some_and(|parent| scan.task_at(parent).is_some())
            && is_answer_text(lines[index])
    })
}

/// Every answer bullet in the note by its zero-based line, with its
/// [`answer_row_text`]. `lines` are the physical lines `scan` was built from.
pub(crate) fn answer_heads<'a>(
    lines: &[&'a str],
    scan: &NoteTaskScan,
) -> BTreeMap<usize, &'a str> {
    lines
        .iter()
        .enumerate()
        .filter(|(index, _)| is_answer_head(lines, scan, *index))
        .filter_map(|(index, line)| Some((index, answer_row_text(line)?)))
        .collect()
}

/// Whether any line could hold an answer, without reading the structure.
pub(crate) fn may_hold_answer(contents: &str) -> bool {
    contents.contains(ANSWER_LABEL)
}

/// Whether a direct child with this text stays above the managed links: the
/// Cancel Log and the answer. Link writers land after them.
pub(crate) fn leads_managed_links(line: &str) -> bool {
    is_cancel_log(line) || is_answer_text(line)
}

/// An answer bullet as an ordinary note. `block` is the bullet, with or
/// without the lines beneath it. The marker goes; the stamp, the text, the
/// record link, the details, and every line ending stay. The stamp is
/// already the note-stamp grammar, so the result is a normal stamped note.
///
/// Any other block comes back unchanged. So does an answer whose text would
/// not read as a note by itself: an empty one, a checkbox, a drawer title,
/// or a managed row.
pub(crate) fn answer_as_note(block: &str) -> String {
    let head_len = block.find('\n').map_or(block.len(), |end| end + 1);
    let (head, details) = block.split_at(head_len);
    let (content, ending) = split_line_ending(head);
    let Some(marker) = marker_range(content) else {
        return block.to_string();
    };
    let text = &content[marker.end..];
    let note = format!("{}{text}", &content[..marker.start]);
    let checkbox = text.starts_with('[') && text.chars().nth(2) == Some(']');
    if text.trim().is_empty()
        || checkbox
        || classify_task_child(&note, None) != TaskChildKind::Authored
    {
        return block.to_string();
    }
    format!("{note}{ending}{details}")
}

/// Zero-based lines of every answer in the note: each bullet with all of its
/// details, continuations, and fences, and the blank lines between them. A
/// nested `#task` beneath an answer keeps its own lines, so they stay out.
///
/// `lines` are the physical lines `scan` was built from.
pub(crate) fn answer_lines(
    lines: &[&str],
    scan: &NoteTaskScan,
) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    if !lines.iter().any(|line| line.contains(ANSWER_LABEL)) {
        return found;
    }
    let mut blanks = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(info) = scan.markdown.lines.get(index) else {
            break;
        };
        let (inside, head) = match (info.parent, info.fence) {
            _ if scan.task_at(index).is_some() => (false, false),
            (Some(parent), _) if found.contains(&parent) => (true, false),
            (Some(_), _) => {
                let head = is_answer_head(lines, scan, index);
                (head, head)
            }
            (None, Some(fence)) => {
                let opener = scan.markdown.fences[fence].open_line;
                (found.contains(&opener), false)
            }
            (None, None) if line.trim().is_empty() => {
                blanks.push(index);
                continue;
            }
            (None, None) => (false, false),
        };
        if inside {
            // Blank lines above a new answer belong to the row before it.
            if !head {
                found.extend(blanks.drain(..));
            }
            found.insert(index);
        }
        blanks.clear();
    }
    found
}

#[cfg(test)]
mod tests;
