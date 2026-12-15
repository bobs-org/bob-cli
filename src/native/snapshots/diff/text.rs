//! The labelled line diff for projects and areas.
//!
//! Their tasks close, archive, and move between notes, so a task that left
//! the note reads as removed even when nothing was lost. The label says so
//! on every comparison; a task-aware diff is a later follow-up.

use std::io::Write;

use serde::Serialize;
use similar::{ChangeTag, TextDiff};

use crate::native::style::Styler;

/// The heading every project and area comparison carries.
pub(crate) const LABEL: &str = "Text diff · archived tasks appear as removed";

/// Unchanged lines kept around each change.
const CONTEXT: usize = 3;

/// A line diff in unified hunks.
#[derive(Debug, Serialize)]
pub(crate) struct LineDiff {
    label: &'static str,
    lines: LineCounts,
    hunks: Vec<Hunk>,
}

#[derive(Debug, Serialize)]
struct LineCounts {
    from: usize,
    to: usize,
    inserted: usize,
    deleted: usize,
}

/// One unified hunk. Starts are 1-based line numbers, as `diff -u` gives
/// them; an empty side's start is the line before it.
#[derive(Debug, Serialize)]
struct Hunk {
    from_start: usize,
    from_count: usize,
    to_start: usize,
    to_count: usize,
    lines: Vec<Line>,
}

#[derive(Debug, Serialize)]
struct Line {
    /// `equal`, `insert`, or `delete`.
    tag: &'static str,
    /// The line without its line ending.
    text: String,
}

/// Compare two texts line by line.
pub(super) fn diff(from: &str, to: &str) -> LineDiff {
    let diff = TextDiff::from_lines(from, to);
    let mut inserted = 0;
    let mut deleted = 0;
    let mut hunks = Vec::new();
    for group in diff.grouped_ops(CONTEXT) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let old = first.old_range().start..last.old_range().end;
        let new = first.new_range().start..last.new_range().end;
        let mut lines = Vec::new();
        for op in &group {
            for change in diff.iter_changes(op) {
                let tag = match change.tag() {
                    ChangeTag::Equal => "equal",
                    ChangeTag::Insert => {
                        inserted += 1;
                        "insert"
                    }
                    ChangeTag::Delete => {
                        deleted += 1;
                        "delete"
                    }
                };
                lines.push(Line {
                    tag,
                    text: change
                        .value()
                        .trim_end_matches(['\n', '\r'])
                        .to_string(),
                });
            }
        }
        let start = |range: &std::ops::Range<usize>| {
            if range.is_empty() {
                range.start
            } else {
                range.start + 1
            }
        };
        hunks.push(Hunk {
            from_start: start(&old),
            from_count: old.len(),
            to_start: start(&new),
            to_count: new.len(),
            lines,
        });
    }
    LineDiff {
        label: LABEL,
        lines: LineCounts {
            from: diff.old_slices().len(),
            to: diff.new_slices().len(),
            inserted,
            deleted,
        },
        hunks,
    }
}

/// The label with its line totals, then each hunk: `-` lines red, `+`
/// lines green.
pub(super) fn write_human(
    out: &mut dyn Write,
    diff: &LineDiff,
    styler: &Styler,
) {
    let totals =
        format!("+{}  −{} lines", diff.lines.inserted, diff.lines.deleted);
    let _ =
        writeln!(out, "{}  {}", styler.bold(diff.label), styler.dim(&totals));
    if diff.hunks.is_empty() {
        let _ = writeln!(out, "No changes.");
        return;
    }
    for hunk in &diff.hunks {
        let _ = writeln!(
            out,
            "\n{}",
            styler.cyan(&format!(
                "@@ -{},{} +{},{} @@",
                hunk.from_start, hunk.from_count, hunk.to_start, hunk.to_count
            ))
        );
        for line in &hunk.lines {
            let shown = match line.tag {
                "insert" => styler.green(&format!("+{}", line.text)),
                "delete" => styler.red(&format!("-{}", line.text)),
                _ => format!(" {}", line.text),
            };
            let _ = writeln!(out, "{shown}");
        }
    }
}
