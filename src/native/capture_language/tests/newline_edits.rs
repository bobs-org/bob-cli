//! Unit tests for close-line `newline_edits`.

use super::*;

fn edits(raw: &str) -> Vec<NewlineEdit> {
    let parse = parse_for_editor(raw);
    newline_edits(raw, &parse, &EditorParseOptions::routing_off())
}

fn apply(raw: &str, edit: &NewlineEdit) -> String {
    format!(
        "{}{}{}",
        &raw[..edit.range.start],
        edit.replacement,
        &raw[edit.range.end..]
    )
}

fn assert_edit(
    raw: &str,
    caret_min: usize,
    caret_max: usize,
    range_start: usize,
    range_end: usize,
    replacement: &str,
    cursor: usize,
) -> NewlineEdit {
    let found = edits(raw);
    assert_eq!(found.len(), 1, "{raw:?}: {found:?}");
    let edit = found.into_iter().next().expect("one edit");
    assert_eq!(edit.rule, "close_log_entry_bullet", "{raw:?}");
    assert_eq!(edit.caret_min, caret_min, "{raw:?}");
    assert_eq!(edit.caret_max, caret_max, "{raw:?}");
    assert_eq!(edit.range.start, range_start, "{raw:?}");
    assert_eq!(edit.range.end, range_end, "{raw:?}");
    assert_eq!(edit.replacement, replacement, "{raw:?}");
    assert_eq!(edit.cursor, cursor, "{raw:?}");
    let edited = apply(raw, &edit);
    assert_eq!(
        edit.cursor,
        edited.len() - (raw.len() - range_end),
        "{raw:?}"
    );
    let reparsed = parse_for_editor(&edited);
    assert!(
        reparsed.items.iter().all(|item| item
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error)),
        "{raw:?} -> {edited:?}: {:?}",
        reparsed.diagnostics
    );
    edit
}

#[test]
fn newline_edits_worked_examples() {
    assert_edit(
        "x=build3 2 athena agent",
        23,
        23,
        8,
        23,
        "\n- 2 athena agent\n- ",
        28,
    );
    assert_edit("x wired it", 10, 10, 1, 10, "\n- wired it\n- ", 15);
    assert_edit("x! * wrapped up", 15, 15, 2, 15, "\n- * wrapped up\n- ", 20);
    assert_edit("x wired it =", 12, 12, 1, 12, " =\n- wired it\n- ", 17);
    assert_edit("-2 x wired it", 13, 13, 4, 13, "\n- wired it\n- ", 18);
    assert_edit("x=build3 x=fix2 2 foo", 21, 21, 15, 21, "\n- 2 foo\n- ", 26);
    let trailing = "x foo  ";
    assert_eq!(trailing.len(), 7);
    assert_edit(trailing, 5, 7, 1, 7, "\n- foo\n- ", 10);
}

#[test]
fn newline_edits_extra_close_shapes() {
    assert_edit(
        "x 1 3 bugs fixed",
        16,
        16,
        1,
        16,
        "\n- 1 3 bugs fixed\n- ",
        21,
    );
    assert_edit("2x wired", 8, 8, 2, 8, "\n- wired\n- ", 13);
    assert_edit(
        "x2,3 3 fixed the flaky test",
        27,
        27,
        4,
        27,
        "\n- 3 fixed the flaky test\n- ",
        32,
    );
    assert_edit(
        "x=read2 * paired with Ana",
        25,
        25,
        7,
        25,
        "\n- * paired with Ana\n- ",
        30,
    );
}

#[test]
fn newline_edits_bulk_second_item_uses_absolute_offsets() {
    let raw = "Buy milk\n\nx wired it";
    assert_edit(raw, 20, 20, 11, 20, "\n- wired it\n- ", 25);
}

#[test]
fn newline_edits_dangling_moves_token_without_placeholder_row() {
    assert_edit("x 2", 3, 3, 1, 3, "\n- 2 ", 6);
    assert_edit("x *", 3, 3, 1, 3, "\n- * ", 6);
    assert_edit("x=build3 2", 10, 10, 8, 10, "\n- 2 ", 13);
}

#[test]
fn newline_edits_omits_non_qualifying_drafts() {
    for raw in [
        "x foo = x",
        "x foo = x bar",
        "x foo\n- bar",
        "x foo\n- ",
        "x2 3 foo",
        "x - foo",
        "x 2 foo [[a#^b]]",
        "x",
        "x=build3",
        "@r:id=x1",
        "Buy milk",
        "Buy milk *",
    ] {
        assert!(edits(raw).is_empty(), "{raw:?}");
    }
}

#[test]
fn newline_edits_prefers_crlf_terminator() {
    let raw = "x foo\r\n";
    let found = edits(raw);
    assert_eq!(found.len(), 1, "{raw:?}");
    assert_eq!(found[0].replacement, "\r\n- foo\r\n- ");
    assert_eq!(found[0].range.end, 5);
}

#[test]
fn newline_edits_empty_for_plain_close() {
    assert!(edits("x").is_empty());
    assert!(edits("=3").is_empty());
    assert!(edits("Call bank @Cash+").is_empty());
}
