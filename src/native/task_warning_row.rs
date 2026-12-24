//! Managed warning rows: one Bob-owned child bullet under a task, opened by
//! a fixed marker, that a writer inserts directly under the task line,
//! replaces in place, or deletes once its cause is gone.
//!
//! Three writers share these helpers, each with its own marker:
//!
//! - Gmail sync's route row, `⚠️ **GMAIL ROUTE:**`
//!   (`gmail::sync::health`), found anywhere in the task's subtree.
//! - `bob agents refuse`'s refusal row, `⚠️ AGENT:` (`agents::refuse`),
//!   found among the task's direct children only.
//! - `bob gkeep pull`'s route row, `⚠️ **KEEP ROUTE:**` (`gkeep::route`),
//!   written once with a new task.
//!
//! The helpers never touch the task line or any other row. Line endings are
//! kept per line, so CRLF notes stay CRLF.
//!
//! [`WarningKind`] is the only list of these markers. As a direct child of a
//! task such a row is `warning` in the anatomy: Bob's, never a note.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    capture::{line_spans, list_item_body},
    capture_drawers::{drawer_key, recognize_drawer_header_in},
    collect_done::{leading_indent_len, split_line_ending, task_block_end},
    note_tasks::NoteTaskScan,
    task_block_layout::NOTES_KEY,
};

/// Separates the reason from the fix inside a refusal row.
pub(crate) const REASON_FIX_SEPARATOR: &str = " · ";

/// Which of Bob's warning rows a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WarningKind {
    /// Why dispatch refused a requested task.
    Agent,
    /// Why Gmail could not follow a label.
    GmailRoute,
    /// Why a Keep note's tags were not followed.
    KeepRoute,
}

impl WarningKind {
    const ALL: [Self; 3] = [Self::Agent, Self::GmailRoute, Self::KeepRoute];

    /// The text that opens the row.
    pub(crate) const fn marker(self) -> &'static str {
        match self {
            Self::Agent => "⚠️ AGENT:",
            Self::GmailRoute => "⚠️ **GMAIL ROUTE:**",
            Self::KeepRoute => "⚠️ **KEEP ROUTE:**",
        }
    }

    /// Short stable name used by the anatomy vectors.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::GmailRoute => "gmail-route",
            Self::KeepRoute => "keep-route",
        }
    }
}

/// The kind of a list line whose text starts with one of Bob's warning
/// markers. Only a direct child of a task is a warning row; callers that see
/// deeper lines check the parent first.
pub(crate) fn warning_kind(line: &str) -> Option<WarningKind> {
    let body = list_item_body(line)?;
    WarningKind::ALL
        .into_iter()
        .find(|kind| body.starts_with(kind.marker()))
}

/// One managed warning child line, `<indent>- <marker> <body>`, without a
/// line ending.
pub(crate) fn warning_child(indent: &str, marker: &str, body: &str) -> String {
    format!("{indent}- {marker} {body}")
}

/// The first line of the task block on one-based `task_line` that contains
/// `marker`, as a zero-based line index. The task line itself never counts.
fn first_marked_line(
    content_lines: &[&str],
    index: usize,
    marker: &str,
) -> Option<usize> {
    let task = content_lines.get(index)?;
    let indent = leading_indent_len(task);
    let end = task_block_end(content_lines, index, indent);
    content_lines[index + 1..end]
        .iter()
        .position(|line| line.contains(marker))
        .map(|offset| index + 1 + offset)
}

/// The current warning line containing `marker` under `task_line`
/// (one-based), without its line ending, when present.
pub(crate) fn existing_warning(
    contents: &str,
    task_line: usize,
    marker: &str,
) -> Option<String> {
    let lines: Vec<&str> = contents.lines().collect();
    let index = task_line.checked_sub(1)?;
    let at = first_marked_line(&lines, index, marker)?;
    let (content, _) = split_line_ending(lines[at]);
    Some(content.to_string())
}

/// Replace, insert, or delete the first warning line containing `marker`
/// under the task on one-based `task_line`.
///
/// `warning` is the full child line without a line ending; `None` deletes.
/// A new line goes directly under the task line. Returns the new note when
/// the bytes change.
pub(crate) fn apply_warning_edit(
    contents: &str,
    task_line: usize,
    marker: &str,
    warning: Option<&str>,
) -> Option<String> {
    let index = task_line.checked_sub(1)?;
    let content_lines: Vec<&str> = contents.lines().collect();
    content_lines.get(index)?;
    let existing: Vec<usize> = first_marked_line(&content_lines, index, marker)
        .into_iter()
        .collect();
    edit_rows(contents, index, &existing, &[], warning)
}

/// Rewrite one task's managed rows, given as zero-based line indexes below
/// the task on zero-based `task_index`, in ascending order.
///
/// With `wanted`, the first row is replaced in place (or, when there is
/// none, `wanted` is inserted directly under the task line) and every other
/// row is deleted, so exactly one row remains. Without it, every row is
/// deleted. `strays` are copies that ended up elsewhere in the block: they
/// are always deleted, and none of them gives the row its place. Returns the
/// new note when the bytes change.
pub(crate) fn edit_rows(
    contents: &str,
    task_index: usize,
    rows: &[usize],
    strays: &[usize],
    wanted: Option<&str>,
) -> Option<String> {
    let mut physical: Vec<String> =
        contents.split_inclusive('\n').map(str::to_string).collect();
    if task_index >= physical.len()
        || rows
            .iter()
            .chain(strays)
            .any(|&row| row <= task_index || row >= physical.len())
    {
        return None;
    }
    let mut deleted: BTreeSet<usize> = rows.iter().copied().collect();
    if let (Some(line), Some(&first)) = (wanted, rows.first()) {
        replace_physical(&mut physical, first, line);
        deleted.remove(&first);
    }
    deleted.extend(strays);
    for &row in deleted.iter().rev() {
        physical.remove(row);
    }
    // Every deleted row sits below the task line, so its index still holds.
    if let (Some(line), None) = (wanted, rows.first()) {
        insert_physical_after(&mut physical, task_index, line);
    }
    let edited = physical.concat();
    (edited != contents).then_some(edited)
}

/// Every refusal row in the note that sits in a Notes drawer, by its
/// zero-based line, with the line of the task it is about.
///
/// Only a row as `bob agents refuse` writes it counts, with nothing beneath it,
/// directly in the Notes drawer of a task. Anything else that merely starts
/// like one is somebody's note and stays. `scan` is the scan of `contents`.
pub(crate) fn filed_refusals(
    contents: &str,
    scan: &NoteTaskScan,
) -> BTreeMap<usize, usize> {
    if !contents.contains(WarningKind::Agent.marker()) {
        return BTreeMap::new();
    }
    let lines = line_spans(contents);
    let index = &scan.markdown;
    let owner = |at: usize| {
        let info = index.lines.get(at)?;
        if !info.live || info.child_count > 0 || !is_written_row(lines[at].text)
        {
            return None;
        }
        let drawer = info.parent?;
        let task = scan.task_at(index.lines[drawer].parent?)?;
        let header = recognize_drawer_header_in(&lines, index, task, drawer)?;
        (drawer_key(&header.title) == NOTES_KEY).then_some(task.line_index)
    };
    (0..lines.len())
        .filter_map(|at| Some((at, owner(at)?)))
        .collect()
}

/// Whether `line` reads `- ⚠️ AGENT: <reason> · <fix>` at any indentation.
fn is_written_row(line: &str) -> bool {
    line.trim_start_matches([' ', '\t'])
        .strip_prefix("- ")
        .and_then(|row| row.strip_prefix(WarningKind::Agent.marker()))
        .and_then(|body| body.strip_prefix(' '))
        .and_then(|body| body.split_once(REASON_FIX_SEPARATOR))
        .is_some_and(|(reason, fix)| {
            !reason.trim().is_empty() && !fix.trim().is_empty()
        })
}

fn line_ending_of(physical: &str) -> &'static str {
    if physical.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn replace_physical(physical: &mut [String], index: usize, line: &str) {
    let ending = line_ending_of(&physical[index]);
    physical[index] = if physical[index].ends_with('\n') {
        format!("{line}{ending}")
    } else {
        line.to_string()
    };
}

fn insert_physical_after(physical: &mut Vec<String>, index: usize, line: &str) {
    let ending = line_ending_of(&physical[index]);
    if !physical[index].ends_with('\n') {
        physical[index].push_str(ending);
    }
    physical.insert(index + 1, format!("{line}{ending}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARKER: &str = "⚠️ TEST:";

    #[test]
    fn a_warning_is_told_by_the_text_it_starts_with() {
        for (line, kind) in [
            ("\t- ⚠️ AGENT: busy · wait", Some(WarningKind::Agent)),
            (
                "  * ⚠️ **GMAIL ROUTE:** `#/x` unknown",
                Some(WarningKind::GmailRoute),
            ),
            (
                "1. ⚠️ **KEEP ROUTE:** No project",
                Some(WarningKind::KeepRoute),
            ),
            ("\t- ⚠️ Careful", None),
            ("\t- ⚠️ AGENT busy", None),
            ("\t- see ⚠️ AGENT: busy · wait", None),
            ("\t- [ ] ⚠️ AGENT: busy · wait", None),
            ("⚠️ AGENT: busy · wait", None),
        ] {
            assert_eq!(warning_kind(line), kind, "{line}");
        }
    }

    #[test]
    fn warning_child_is_one_bullet_under_the_indent() {
        assert_eq!(warning_child("\t", MARKER, "body"), "\t- ⚠️ TEST: body");
        assert_eq!(warning_child("    ", MARKER, "b"), "    - ⚠️ TEST: b");
    }

    #[test]
    fn apply_inserts_replaces_and_deletes_by_marker() {
        let original = "- [ ] #task A\n- [ ] #task B\n";
        let row = warning_child("\t", MARKER, "one");
        let inserted =
            apply_warning_edit(original, 1, MARKER, Some(&row)).unwrap();
        assert_eq!(
            inserted,
            "- [ ] #task A\n\t- ⚠️ TEST: one\n- [ ] #task B\n"
        );
        assert_eq!(
            existing_warning(&inserted, 1, MARKER).as_deref(),
            Some(row.as_str())
        );
        assert_eq!(apply_warning_edit(&inserted, 1, MARKER, Some(&row)), None);
        let other = warning_child("\t", MARKER, "two");
        let replaced =
            apply_warning_edit(&inserted, 1, MARKER, Some(&other)).unwrap();
        assert_eq!(
            replaced,
            "- [ ] #task A\n\t- ⚠️ TEST: two\n- [ ] #task B\n"
        );
        let cleared = apply_warning_edit(&replaced, 1, MARKER, None).unwrap();
        assert_eq!(cleared, original);
        assert_eq!(apply_warning_edit(original, 1, MARKER, None), None);
        // Another marker's row is invisible to this one.
        assert_eq!(apply_warning_edit(&replaced, 1, "⚠️ OTHER:", None), None);
        assert_eq!(existing_warning(&replaced, 1, "⚠️ OTHER:"), None);
    }

    #[test]
    fn rows_keep_crlf_and_a_missing_final_newline() {
        let crlf = "- [ ] #task A\r\n\t- ⚠️ TEST: old\r\n";
        let replaced = apply_warning_edit(
            crlf,
            1,
            MARKER,
            Some(&warning_child("\t", MARKER, "new")),
        )
        .unwrap();
        assert_eq!(replaced, "- [ ] #task A\r\n\t- ⚠️ TEST: new\r\n");
        let bare = "- [ ] #task A";
        let inserted = apply_warning_edit(
            bare,
            1,
            MARKER,
            Some(&warning_child("\t", MARKER, "x")),
        )
        .unwrap();
        assert_eq!(inserted, "- [ ] #task A\n\t- ⚠️ TEST: x\n");
    }

    #[test]
    fn edit_rows_leaves_exactly_one_row_or_none() {
        let note = "- [ ] #task A\n\t- ⚠️ TEST: a\n\t- keep\n\t- ⚠️ TEST: b\n";
        let one =
            edit_rows(note, 0, &[1, 3], &[], Some("\t- ⚠️ TEST: c")).unwrap();
        assert_eq!(one, "- [ ] #task A\n\t- ⚠️ TEST: c\n\t- keep\n");
        let none = edit_rows(note, 0, &[1, 3], &[], None).unwrap();
        assert_eq!(none, "- [ ] #task A\n\t- keep\n");
        assert_eq!(edit_rows(note, 0, &[], &[], None), None);
        assert_eq!(edit_rows(note, 0, &[1], &[], Some("\t- ⚠️ TEST: a")), None);
        // Rows must sit below the task and inside the note.
        assert_eq!(edit_rows(note, 1, &[1], &[], None), None);
        assert_eq!(edit_rows(note, 0, &[9], &[], None), None);
        assert_eq!(edit_rows(note, 0, &[1], &[9], None), None);
    }

    #[test]
    fn a_stray_goes_and_never_gives_the_row_its_place() {
        let note = "- [ ] #task A\n\t- box\n\t\t- ⚠️ TEST: a\n\t- keep\n\t- ⚠️ TEST: b\n";
        let row = Some("\t- ⚠️ TEST: c");
        assert_eq!(
            edit_rows(note, 0, &[4], &[2], row).unwrap(),
            "- [ ] #task A\n\t- box\n\t- keep\n\t- ⚠️ TEST: c\n"
        );
        assert_eq!(
            edit_rows(note, 0, &[], &[2, 4], row).unwrap(),
            "- [ ] #task A\n\t- ⚠️ TEST: c\n\t- box\n\t- keep\n"
        );
        assert_eq!(
            edit_rows(note, 0, &[4], &[2], None).unwrap(),
            "- [ ] #task A\n\t- box\n\t- keep\n"
        );
    }
}
