//! `tests/fixtures/dependent_moves/vectors.json` `moved_line` section
//! (MD-L) plus the §14.17 MC rows with Rust-owned behavior.
//!
//! Parse vectors assert verdicts only; the slot vectors (MD-L19–MD-L24)
//! assert the insert position, and the indent follows the §14.17 rule
//! (existing child indent, else parent indent plus one tab). MD-L22's
//! two-space `expected_line` matches the contract examples; with no
//! children the rule yields parent indent plus one tab, and the
//! formatted line still parses accepted either way.

use std::collections::BTreeSet;

use super::blocks::{is_blocks_line, parse_blocks_line, BlocksLine};
use super::moved::{
    format_moved_line, is_moved_line, moved_children_of, moved_insert_slot,
    parse_moved_line, MovedLine,
};
use super::parse::{is_dependency_line, parse_dependency_line, DependencyLine};
use super::{is_managed_dependency_line, is_managed_link_line};
use crate::native::task_relations::{
    is_linked_from_line, is_links_line, is_relation_line,
};
use crate::native::task_status_hooks::{fenced_lines, logical_lines};

fn accepted(line: &str) -> (usize, String, bool) {
    match parse_moved_line(line) {
        MovedLine::Accepted {
            deps,
            target,
            canonical,
        } => (deps.len(), target.block_id.clone(), canonical),
        other => panic!("expected accepted MOVED line, got {other:?}: {line}"),
    }
}

// MD-L1–MD-L6: writer form and reader tolerance.
#[test]
fn md_l_parse_accepted_vectors() {
    // MD-L1 writer form accepted.
    assert_eq!(
        accepted("- 🧱 **MOVED:** [[#^d]] → [[#^t]]"),
        (1, "t".to_string(), true)
    );
    // MD-L2 two dependents BK21 order.
    assert_eq!(
        accepted("- 🧱 **MOVED:** [[#^mobile-app]] • [[docs#^api-guide]] → [[#^graphql]]"),
        (2, "graphql".to_string(), true)
    );
    // MD-L3 middle-dot separator canonicalises.
    assert_eq!(
        accepted("- 🧱 **MOVED:** [[#^a]] · [[#^b]] → [[#^t]]"),
        (2, "t".to_string(), false)
    );
    // MD-L4 comma separator canonicalises.
    assert_eq!(
        accepted("- 🧱 **MOVED:** [[#^a]], [[#^b]] → [[#^t]]"),
        (2, "t".to_string(), false)
    );
    // MD-L5 ascii arrow canonicalises.
    assert_eq!(
        accepted("- 🧱 **MOVED:** [[#^d]] -> [[#^t]]"),
        (1, "t".to_string(), false)
    );
    // MD-L6 aliased struck embedded links accepted.
    assert_eq!(
        accepted(
            "- 🧱 **MOVED:** [[#^d|Load]] • ~~[[#^e]]~~ • ![[#^f]] → [[#^t]]"
        ),
        (3, "t".to_string(), false)
    );
}

// MD-L7–MD-L11: not-a-line verdicts.
#[test]
fn md_l_parse_not_a_line_vectors() {
    for line in [
        "- 🧱 **moved:** [[#^d]] → [[#^t]]", // MD-L7 lowercase
        "🧱 **MOVED:** [[#^d]] → [[#^t]]",   // MD-L11 marker-less
    ] {
        assert_eq!(parse_moved_line(line), MovedLine::NotALine, "{line}");
    }
    assert!(!is_moved_line("- 🧱 **moved:** [[#^d]] → [[#^t]]"));
}

// MD-L8 fenced, MD-L9 grandchild, MD-L10 blockquote: context verdicts.
#[test]
fn md_l_parse_context_vectors() {
    let line = "- 🧱 **MOVED:** [[#^d]] → [[#^t]]";
    // MD-L8 fenced code never counts.
    let contents = format!("- [ ] #task S ^s\n  ```\n  {line}\n  ```\n");
    let lines = logical_lines(&contents);
    let fenced = fenced_lines(&lines, 0..lines.len());
    assert!(moved_children_of(&lines, &fenced, 0).is_empty());

    // MD-L9 a grandchild nested two levels never counts.
    let contents = format!("- [ ] #task S ^s\n  - outer\n    {line}\n");
    let lines = logical_lines(&contents);
    let fenced = fenced_lines(&lines, 0..lines.len());
    assert!(moved_children_of(&lines, &fenced, 0).is_empty());

    // MD-L10 a blockquoted row never counts.
    let contents = format!("- [ ] #task S ^s\n  > {line}\n");
    let lines = logical_lines(&contents);
    let fenced = fenced_lines(&lines, 0..lines.len());
    assert!(moved_children_of(&lines, &fenced, 0).is_empty());

    // Control: a direct child counts.
    let contents = format!("- [ ] #task S ^s\n  {line}\n");
    let lines = logical_lines(&contents);
    let fenced = fenced_lines(&lines, 0..lines.len());
    assert_eq!(moved_children_of(&lines, &fenced, 0).len(), 1);
}

// MD-L12–MD-L15: malformed verdicts.
#[test]
fn md_l_parse_malformed_vectors() {
    for line in [
        "- 🧱 **MOVED:** [[#^d]] [[#^t]]", // MD-L12 missing arrow
        "- 🧱 **MOVED:** → [[#^t]]",       // MD-L13 empty left
        "- 🧱 **MOVED:** [[#^d]] →",       // MD-L14 empty right
        "- 🧱 **MOVED:** [[#^d]] → [[#^t]] until Friday", // MD-L15 prose
    ] {
        assert_eq!(parse_moved_line(line), MovedLine::Malformed, "{line}");
    }
    // MC22: a malformed MOVED line is still a managed line for
    // exclusion purposes, so no Task Link ever sees its links.
    assert!(is_moved_line("- 🧱 **MOVED:** [[#^d]] →"));
    assert!(is_managed_dependency_line("- 🧱 **MOVED:** [[#^d]] →"));
    assert!(is_managed_link_line("- 🧱 **MOVED:** [[#^d]] →"));
}

// MD-L16–MD-L18: formatter indent and CRLF.
#[test]
fn md_l_formatter_vectors() {
    // MD-L16 two-space indent.
    assert_eq!(
        format_moved_line("  ", &["[[#^d]]".to_string()], "[[#^t]]"),
        "  - 🧱 **MOVED:** [[#^d]] → [[#^t]]"
    );
    // MD-L17 tab indent.
    assert_eq!(
        format_moved_line(
            "\t",
            &["[[#^d]]".to_string(), "[[docs#^e]]".to_string()],
            "[[#^t]]"
        ),
        "\t- 🧱 **MOVED:** [[#^d]] • [[docs#^e]] → [[#^t]]"
    );
    // MD-L18 CRLF terminator: the writer keeps the note's line ending.
    let eol = "\r\n";
    assert_eq!(
        format!(
            "{}{}",
            format_moved_line("  ", &["[[#^d]]".to_string()], "[[#^t]]"),
            eol
        ),
        "  - 🧱 **MOVED:** [[#^d]] → [[#^t]]\r\n"
    );
}

// MD-L19–MD-L24: insert slot placement.
#[test]
fn md_l_insert_slot_vectors() {
    // MD-L19 after the BLOCKS subtree.
    let task = "- [x] #task S ^s\n  - ⛓️ **DEPENDS ON:** [[#^a]]\n  - 🧱 **BLOCKS:** [[#^stay]]\n  - 🪢 **LINKS:** superseded by [[#^t]]\n";
    let lines = logical_lines(task);
    let fenced = fenced_lines(&lines, 0..lines.len());
    let slot = moved_insert_slot(&lines, &fenced, 0);
    assert_eq!(slot.line_index, 3);
    assert_eq!(slot.indent, "  ");
    assert_eq!(
        format_moved_line(&slot.indent, &["[[#^d]]".to_string()], "[[#^t]]"),
        "  - 🧱 **MOVED:** [[#^d]] → [[#^t]]"
    );

    // MD-L20 after the Depends-On subtree when no BLOCKS.
    let task = "- [x] #task S ^s\n  - ⛓️ **DEPENDS ON:** [[#^a]]\n  - 🪢 **LINKS:** superseded by [[#^t]]\n";
    let lines = logical_lines(task);
    let fenced = fenced_lines(&lines, 0..lines.len());
    let slot = moved_insert_slot(&lines, &fenced, 0);
    assert_eq!(slot.line_index, 2);
    assert_eq!(slot.indent, "  ");

    // MD-L21 after the Cancel Log when no Depends-On or BLOCKS.
    let task = "- [-] #task S [cancelled:: 2026-11-30] ^s\n  - ❌ **CANCEL LOG**\n    - *2026-11-30 09:00* — 🪢 superseded by [[#^t]]\n  - 🪢 **LINKS:** superseded by [[#^t]]\n";
    let lines = logical_lines(task);
    let fenced = fenced_lines(&lines, 0..lines.len());
    let slot = moved_insert_slot(&lines, &fenced, 0);
    assert_eq!(slot.line_index, 3);
    assert_eq!(slot.indent, "  ");

    // MD-L22 first child when empty: the Depends-On slot.
    let task = "- [-] #task S [cancelled:: 2026-11-30] ^s\n";
    let lines = logical_lines(task);
    let fenced = fenced_lines(&lines, 0..lines.len());
    let slot = moved_insert_slot(&lines, &fenced, 0);
    assert_eq!(slot.line_index, 1);
    assert_eq!(slot.indent, "\t", "parent indent plus one tab");

    // MD-L23 later line after the last existing MOVED.
    let task = "- [-] #task S [cancelled:: 2026-11-30] ^s\n  - 🧱 **MOVED:** [[#^d1]] → [[#^t1]]\n  - 🪢 **LINKS:** superseded by [[#^t1]] • superseded by [[#^t2]]\n";
    let lines = logical_lines(task);
    let fenced = fenced_lines(&lines, 0..lines.len());
    let slot = moved_insert_slot(&lines, &fenced, 0);
    assert_eq!(slot.line_index, 2);
    assert_eq!(slot.indent, "  ");

    // MD-L24 an existing MOVED line is never relocated: LINKS still
    // slots after it, and the MOVED slot stays after the MOVED line.
    let task = "- [-] #task S [cancelled:: 2026-11-30] ^s\n  - ⛓️ **DEPENDS ON:** [[#^a]]\n  - 🧱 **MOVED:** [[#^d]] → [[#^t]]\n  - 🪢 **LINKS:** superseded by [[#^t]]\n";
    let lines = logical_lines(task);
    let fenced = fenced_lines(&lines, 0..lines.len());
    let slot = moved_insert_slot(&lines, &fenced, 0);
    assert_eq!(slot.line_index, 3);
}

// MD-L25 + MC26: cross-parse isolation between MOVED and the sibling
// managed parsers.
#[test]
fn md_l25_mc26_cross_parse_vectors() {
    let moved = "- 🧱 **MOVED:** [[#^d]] → [[#^t]]";
    assert_eq!(accepted(moved), (1, "t".to_string(), true));
    // The Depends-On, BLOCKS, LINKS, and LINKED FROM parsers never
    // claim a MOVED line.
    assert_eq!(
        parse_dependency_line(moved),
        DependencyLine::NotALine,
        "MC26 Depends-On"
    );
    assert!(!is_dependency_line(moved));
    assert_eq!(
        parse_blocks_line(moved),
        BlocksLine::NotALine,
        "MC26 BLOCKS"
    );
    assert!(!is_blocks_line(moved));
    assert!(!is_links_line(moved), "MC26 LINKS");
    assert!(!is_linked_from_line(moved), "MC26 LINKED FROM");
    assert!(!is_relation_line(moved));

    // The MOVED parser never claims its siblings.
    for line in [
        "- ⛓️ **DEPENDS ON:** [[#^d]]",
        "- 🧱 **BLOCKS:** [[#^d]]",
        "- 🪢 **LINKS:** superseded by [[#^t]]",
        "- 🪢 **LINKED FROM:** [[#^s]] (superseded by)",
    ] {
        assert_eq!(parse_moved_line(line), MovedLine::NotALine, "{line}");
        assert!(!is_moved_line(line));
    }
}

// MC22: every MOVED verdict except not-a-line joins the managed-line
// registry, so Task Link, tree-close, mentions, drawer, tidy, slot,
// plan-budget, completable, and Pomodoro scanners skip it.
#[test]
fn mc22_moved_lines_are_managed_link_lines() {
    for line in [
        "- 🧱 **MOVED:** [[#^d]] → [[#^t]]",
        "- 🧱 **MOVED:** [[#^d]] -> [[#^t]]",
        "- 🧱 **MOVED:** [[#^d]] →",
        "- 🧱 **MOVED:** → [[#^t]]",
    ] {
        assert!(is_managed_dependency_line(line), "{line}");
        assert!(is_managed_link_line(line), "{line}");
    }
    for line in [
        "- 🧱 **moved:** [[#^d]] → [[#^t]]",
        "🧱 **MOVED:** [[#^d]] → [[#^t]]",
    ] {
        assert!(!is_managed_dependency_line(line), "{line}");
        assert!(!is_managed_link_line(line), "{line}");
    }
}
