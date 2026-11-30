//! Parser, formatter, and insert slot for frozen MOVED lines.
//!
//! A MOVED line records that a closing label handed the source's open
//! dependents to a target before the source closed
//! (`docs/task-dependencies.md` §14.17). It is written once by the
//! closing commit and never read as input: deleting every MOVED line
//! changes no blocking, promotion, offer, field, or edge. The parser
//! intentionally uses the shared block-link scanner so aliases,
//! embeds, and struck links are understood without splitting on
//! separators that may occur inside an alias.

use std::collections::BTreeSet;

use super::super::task_status_hooks::{
    after_list_marker, leading_indentation_width, nearest_parent_list_item,
};
use super::block_link_spans;
use super::blocks::{
    direct_child_lines, is_cancel_log, leading_whitespace, sort_blocks_links,
    subtree_end,
};

pub(crate) const MOVED_EMOJI: &str = "🧱";
pub(crate) const MOVED_LABEL: &str = "MOVED";
pub(crate) const MOVED_SEPARATOR: &str = " • ";
pub(crate) const MOVED_ARROW: &str = " → ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MovedLine {
    Accepted {
        deps: Vec<MovedLink>,
        target: MovedLink,
        canonical: bool,
    },
    Malformed,
    NotALine,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MovedLink {
    pub(crate) target: String,
    pub(crate) block_id: String,
    pub(crate) embedded: bool,
    pub(crate) struck: bool,
    pub(crate) aliased: bool,
}

impl MovedLink {
    fn canonical_text(&self) -> String {
        if self.target.is_empty() {
            format!("[[#^{}]]", self.block_id)
        } else {
            format!("[[{}#^{}]]", self.target, self.block_id)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // Shared by the dependent-move planner phase.
pub(crate) struct MovedChild {
    pub(crate) line_index: usize,
    pub(crate) parsed: MovedLine,
}

pub(crate) fn is_moved_line(line: &str) -> bool {
    !matches!(parse_moved_line(line), MovedLine::NotALine)
}

pub(crate) fn parse_moved_line(line: &str) -> MovedLine {
    let indent = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let Some(marker_end) = after_list_marker(line, indent) else {
        return MovedLine::NotALine;
    };
    let mut rest = line[marker_end..].trim_start();

    // The writer form uses bare 🧱 (U+1F9F1, no VS16) only.
    let Some(after) = rest.strip_prefix(MOVED_EMOJI) else {
        return MovedLine::NotALine;
    };
    rest = after.trim_start();

    let Some(body) = rest.strip_prefix("**") else {
        return MovedLine::NotALine;
    };
    let Some(close) = body.find("**") else {
        return MovedLine::NotALine;
    };
    let label_raw = &body[..close];
    if label_raw != "MOVED:" {
        return MovedLine::NotALine;
    }
    let mut after = body[close + 2..].to_string();
    if let Some(stripped) = after.strip_prefix(':') {
        after = stripped.to_string();
    }
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return MovedLine::Malformed;
    }
    let label_end = line.len() - after.len();

    let spans = block_link_spans(line);
    let mut ranges = spans
        .iter()
        .map(|link| (link.full_start, link.full_end))
        .collect::<Vec<_>>();
    ranges.sort_unstable();

    // The single arrow separating dependents from the target must sit
    // outside any link: an alias may itself contain `→` or `->`.
    let arrows = arrow_positions(line, label_end, &ranges);
    if arrows.len() != 1 {
        return MovedLine::Malformed;
    }
    let (arrow_start, arrow_end) = arrows[0];

    let mut deps = Vec::new();
    let mut targets = Vec::new();
    for link in &spans {
        if link.full_start < label_end {
            continue;
        }
        if link.full_end <= arrow_start {
            deps.push(link);
        } else if link.full_start >= arrow_end {
            targets.push(link);
        } else {
            // A link straddling the arrow is residue, not an edge.
            return MovedLine::Malformed;
        }
    }
    if deps.is_empty() || targets.len() != 1 {
        return MovedLine::Malformed;
    }

    if line[..label_end].contains("[[") || line[..label_end].contains("]]") {
        return MovedLine::Malformed;
    }
    let mut residue = String::new();
    let mut cursor = label_end;
    for (start, end) in &ranges {
        if *start < label_end || *start >= arrow_end {
            continue;
        }
        if *end > arrow_start {
            continue;
        }
        residue.push_str(&line[cursor..*start]);
        cursor = (*end).max(cursor);
    }
    residue.push_str(&line[cursor..arrow_start]);
    if residue.contains("[[") || residue.contains("]]") {
        return MovedLine::Malformed;
    }
    if !residue.chars().all(|character| {
        character.is_whitespace() || matches!(character, '•' | '·' | ',')
    }) {
        return MovedLine::Malformed;
    }
    let mut tail = String::new();
    let mut cursor = arrow_end;
    for (start, end) in &ranges {
        if *end <= arrow_end {
            continue;
        }
        if *start < arrow_end {
            continue;
        }
        tail.push_str(&line[cursor..*start]);
        cursor = (*end).max(cursor);
    }
    tail.push_str(&line[cursor..]);
    if tail.contains("[[")
        || tail.contains("]]")
        || !tail.chars().all(char::is_whitespace)
    {
        return MovedLine::Malformed;
    }

    let links = |links: Vec<&super::BlockLinkSpan>| {
        links
            .into_iter()
            .map(|link| MovedLink {
                target: link.target.clone(),
                block_id: link.block_id.clone(),
                embedded: link.embedded,
                struck: link.struck,
                aliased: link.aliased,
            })
            .collect::<Vec<_>>()
    };
    let deps = links(deps);
    let mut targets = links(targets);
    let target = targets.pop().expect("exactly one target link");

    let canonical_separators =
        canonical_gaps(line, label_end, arrow_start, arrow_end, &ranges);
    let mut ordered = deps
        .iter()
        .map(MovedLink::canonical_text)
        .collect::<Vec<_>>();
    let original_order = ordered.clone();
    sort_blocks_links(&mut ordered);
    let canonical_order = ordered == original_order;
    let unique = ordered.windows(2).all(|pair| pair[0] != pair[1]);
    let canonical_links = deps
        .iter()
        .chain(std::iter::once(&target))
        .all(|link| !link.embedded && !link.struck && !link.aliased);

    MovedLine::Accepted {
        deps,
        target,
        canonical: canonical_separators
            && canonical_links
            && canonical_order
            && unique,
    }
}

/// Byte ranges of the `→` / `->` arrow outside any link span at or after
/// `label_end`. Inline code spans never reach this function: the shared
/// link scanner already ignores them, and any surviving backtick prose
/// fails the residue checks.
fn arrow_positions(
    line: &str,
    label_end: usize,
    ranges: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    let mut arrows = Vec::new();
    let mut cursor = label_end;
    while cursor < line.len() {
        let rest = &line[cursor..];
        let arrow = rest.find('→').map(|offset| (cursor + offset, 3));
        let ascii = rest.find("->").map(|offset| (cursor + offset, 2));
        let Some((start, width)) = (match (arrow, ascii) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (Some(one), None) | (None, Some(one)) => Some(one),
            (None, None) => None,
        }) else {
            break;
        };
        // A `->` inside `→`'s UTF-8 bytes can never match: `→` is
        // U+2192 (E2 86 92), which holds no ASCII `-` or `>`.
        let end = start + width;
        if !ranges
            .iter()
            .any(|(open, close)| start < *close && end > *open)
        {
            arrows.push((start, end));
        }
        cursor = end.max(cursor + 1);
    }
    arrows
}

fn canonical_gaps(
    line: &str,
    label_end: usize,
    arrow_start: usize,
    arrow_end: usize,
    ranges: &[(usize, usize)],
) -> bool {
    let mut relevant = ranges
        .iter()
        .filter(|(start, _)| *start >= label_end)
        .collect::<Vec<_>>();
    relevant.sort_unstable();
    if relevant.len() < 2 || &line[label_end..relevant[0].0] != " " {
        return false;
    }
    // Exactly one link sits past the arrow: the single target.
    if relevant
        .iter()
        .filter(|(_, end)| *end <= arrow_start)
        .count()
        != relevant.len() - 1
    {
        return false;
    }
    if relevant
        .iter()
        .filter(|(start, _)| *start >= arrow_end)
        .count()
        != 1
    {
        return false;
    }
    for pair in relevant.windows(2) {
        let gap = &line[pair[0].1..pair[1].0];
        if pair[0].1 <= arrow_start && pair[1].0 >= arrow_end {
            if gap != MOVED_ARROW {
                return false;
            }
        } else if gap != MOVED_SEPARATOR {
            return false;
        }
    }
    line[relevant[relevant.len() - 1].1..].is_empty()
}

/// True for a task's direct-child MOVED lines, including malformed ones.
/// Fenced lines, descendants of child bullets, and non-task owners are
/// excluded. The returned children retain document order.
#[cfg_attr(not(test), allow(dead_code))] // Shared by the dependent-move planner phase.
pub(crate) fn moved_children_of(
    lines: &[&str],
    fenced: &BTreeSet<usize>,
    task_line: usize,
) -> Vec<MovedChild> {
    let Some(owner) = lines.get(task_line) else {
        return Vec::new();
    };
    if !super::blocks::has_task_tag(owner) {
        return Vec::new();
    }
    let source_indent = leading_indentation_width(owner);
    let mut children = Vec::new();
    for line_index in task_line + 1..lines.len() {
        let line = lines[line_index];
        if line.trim().is_empty() || fenced.contains(&line_index) {
            continue;
        }
        if leading_indentation_width(line) <= source_indent {
            break;
        }
        if nearest_parent_list_item(lines, line_index) != Some(task_line) {
            continue;
        }
        let parsed = parse_moved_line(line);
        if !matches!(parsed, MovedLine::NotALine) {
            children.push(MovedChild { line_index, parsed });
        }
    }
    children
}

#[cfg_attr(not(test), allow(dead_code))] // Shared by the dependent-move planner phase.
pub(crate) fn format_moved_line(
    indent: &str,
    deps: &[String],
    target: &str,
) -> String {
    format!(
        "{indent}- {MOVED_EMOJI} **{MOVED_LABEL}:** {} → {target}",
        deps.join(MOVED_SEPARATOR)
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // Shared by the dependent-move planner phase.
pub(crate) struct MovedInsertSlot {
    pub(crate) line_index: usize,
    pub(crate) indent: String,
}

/// Position for a missing MOVED child: after the last existing MOVED
/// subtree (a fan-out or reopen-and-re-close writes one line per
/// target), else after the last BLOCKS subtree, else after the
/// Depends-On subtree, else the Depends-On slot (first child, or
/// second after a first-child Cancel Log). Existing MOVED lines are
/// never relocated. The indent reuses an existing direct child's
/// whitespace when possible, falling back to one tab below the owner.
#[cfg_attr(not(test), allow(dead_code))] // Shared by the dependent-move planner phase.
pub(crate) fn moved_insert_slot(
    lines: &[&str],
    fenced: &BTreeSet<usize>,
    task_line: usize,
) -> MovedInsertSlot {
    let owner = lines.get(task_line).copied().unwrap_or("");
    let parent_indent = leading_whitespace(owner).to_string();
    let fallback_indent = format!("{parent_indent}\t");
    let first_child = direct_child_lines(lines, fenced, task_line)
        .into_iter()
        .next();
    let child_indent = first_child
        .map(|index| leading_whitespace(lines[index]).to_string())
        .unwrap_or(fallback_indent);

    if let Some(last) = moved_children_of(lines, fenced, task_line).last() {
        return MovedInsertSlot {
            line_index: subtree_end(lines, last.line_index),
            indent: child_indent,
        };
    }

    if let Some(last) =
        super::blocks::blocks_children_of(lines, fenced, task_line).last()
    {
        return MovedInsertSlot {
            line_index: subtree_end(lines, last.line_index),
            indent: child_indent,
        };
    }

    if let Some(dep) =
        super::parse::dependency_child_of(lines, fenced, task_line)
    {
        return MovedInsertSlot {
            line_index: subtree_end(lines, dep.line_index),
            indent: child_indent,
        };
    }

    if let Some(first) = first_child {
        if is_cancel_log(lines[first]) {
            return MovedInsertSlot {
                line_index: subtree_end(lines, first),
                indent: child_indent,
            };
        }
        return MovedInsertSlot {
            line_index: first,
            indent: child_indent,
        };
    }

    MovedInsertSlot {
        line_index: task_line + 1,
        indent: child_indent,
    }
}
