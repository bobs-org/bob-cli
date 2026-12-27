//! The task's block as it reads under a requirement or a note.

use super::source::Source;
use crate::native::{
    capture::leading_whitespace,
    markdown::MarkdownIndex,
    note_tasks::NoteTaskSettings,
    task_block_layout::BlockChild,
    task_children::TaskChildKind,
    task_merge::source_indent_unit,
    task_move::transplant::{
        convert_indent, cut_line_range, rebase_fragment_with_fences, LineRange,
    },
    task_reqs,
};

/// The lines under the task that come along, in their own order.
pub(super) struct Branch {
    pieces: Vec<Piece>,
    /// One level of indentation in the task's note.
    unit: String,
    pub(super) requirements: usize,
    pub(super) notes: usize,
}

struct Piece {
    text: String,
    /// The indentation of the piece's outermost rows, and the one those rows
    /// take, both measured from the start of a line in the task's note.
    from: String,
    to: String,
}

/// How indentation is spelled where the branch goes.
pub(super) enum Units<'a> {
    /// As in the task's note.
    Same,
    /// With this much per level.
    Each(&'a str),
}

impl Branch {
    /// Everything under the task but the lines Bob writes for a task alone:
    /// the `**Notes**` header, whose notes move up to its level, and the
    /// generated link lines.
    pub(super) fn cut(
        source: &Source<'_>,
        settings: &NoteTaskSettings,
    ) -> Self {
        let base = source.located.task.indentation.clone();
        let mut pieces = Vec::new();
        let mut next = source.block.task_line + 1;
        let mut push = |start: usize, end: usize, level: Option<&str>| {
            let range = LineRange { start, end };
            let Some(text) = cut_line_range(source.contents, &range) else {
                return;
            };
            let (from, to) = match level {
                Some(level) => (common_indent(&text), level.to_string()),
                None => (base.clone(), base.clone()),
            };
            pieces.push(Piece { text, from, to });
        };
        for child in &source.block.children {
            if !is_unwrapped(child) {
                continue;
            }
            push(next, child.line, None);
            let level = leading_whitespace(source.lines[child.line].text);
            push(child.line + 1, child.end + 1, Some(level));
            next = child.end + 1;
        }
        push(next, source.block.last_line + 1, None);

        let requirements =
            task_reqs::forest_for_note(&source.lines, &source.scan, settings)
                .iter()
                .filter(|node| node.owner_line == source.block.task_line)
                .count();
        Self {
            pieces,
            unit: source_indent_unit(&source.lines, &source.located.task),
            requirements,
            notes: count_notes(source),
        }
    }

    /// The branch under a row indented by `indent`. Every line ends in
    /// `ending` when one is given; otherwise lines keep their own.
    pub(super) fn under(
        &self,
        base: &str,
        indent: &str,
        units: &Units<'_>,
        ending: Option<&str>,
    ) -> String {
        let (from_unit, to_unit) = match units {
            Units::Same => ("", ""),
            Units::Each(unit) => (self.unit.as_str(), *unit),
        };
        let mut branch = String::new();
        for piece in &self.pieces {
            // Below the row, a piece's outermost rows keep their own depth.
            let deeper = piece.to.strip_prefix(base).unwrap_or(&piece.to);
            let to = format!(
                "{indent}{}",
                convert_indent(deeper, from_unit, to_unit)
            );
            branch.push_str(&rebase_fragment_with_fences(
                &piece.text,
                &piece.from,
                &to,
                from_unit,
                to_unit,
            ));
        }
        match ending {
            None => branch,
            Some(ending) => {
                branch.lines().flat_map(|line| [line, ending]).collect()
            }
        }
    }
}

/// A row that goes while what it holds stays.
fn is_unwrapped(child: &BlockChild) -> bool {
    child.is_notes_drawer()
        || matches!(child.kind, TaskChildKind::ManagedLink(_))
}

/// The indentation every row of `text` shares. Lines inside a code block do
/// not count, because they may start anywhere.
fn common_indent(text: &str) -> String {
    let fenced = MarkdownIndex::parse(text).fenced_lines();
    let mut shared: Option<&str> = None;
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() || fenced.contains(&index) {
            continue;
        }
        let indent = leading_whitespace(line);
        shared = Some(match shared {
            None => indent,
            Some(shared) => {
                let same = shared
                    .bytes()
                    .zip(indent.bytes())
                    .take_while(|(left, right)| left == right)
                    .count();
                &shared[..same]
            }
        });
    }
    shared.unwrap_or_default().to_string()
}

/// Direct children that read as notes under the row: authored notes, drawers
/// and logs, and what the `**Notes**` drawer held.
fn count_notes(source: &Source<'_>) -> usize {
    let rows = &source.scan.markdown.lines;
    source
        .block
        .children
        .iter()
        .map(|child| match child.kind {
            TaskChildKind::Requirement { .. } => 0,
            _ if is_unwrapped(child) => (child.line + 1..=child.end)
                .filter(|line| rows[*line].parent == Some(child.line))
                .count(),
            _ => 1,
        })
        .sum()
}
