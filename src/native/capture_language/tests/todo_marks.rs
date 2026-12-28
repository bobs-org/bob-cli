//! TODO marks on the draft's own bytes.

use super::super::todo_marks::draft_marks;
use super::*;
use crate::native::task_todos::display::TodoMark;

/// A mark as the draft spells it: the header, then the parts of its body.
type Spelled<'a> = (&'a str, Vec<&'a str>);

/// Every mark of `raw`, after checking what a client may rely on: a header
/// is one run of the draft, no range crosses a line, and the ranges are in
/// order without overlap.
fn marks(raw: &str) -> Vec<TodoMark> {
    let marks = draft_marks(raw, &editor(raw).items);
    let mut reached = 0;
    for mark in &marks {
        let ranges = std::iter::once(&mark.header_range)
            .chain(&mark.body_ranges)
            .copied();
        for [start, end] in ranges {
            assert!(reached <= start && start < end, "{raw:?}: {marks:?}");
            let text = raw.get(start..end).unwrap_or_else(|| {
                panic!("{raw:?}: {start}..{end} splits a character")
            });
            assert!(!text.contains(['\r', '\n']), "{raw:?}: {text:?}");
            assert_eq!(text, text.trim(), "{raw:?}");
            reached = end;
        }
        let [start, end] = mark.header_range;
        assert!(raw[start..end].starts_with("TODO"), "{raw:?}: {marks:?}");
    }
    marks
}

fn spelled(raw: &str) -> Vec<Spelled<'_>> {
    marks(raw)
        .iter()
        .map(|mark| {
            let [start, end] = mark.header_range;
            (
                &raw[start..end],
                mark.body_ranges
                    .iter()
                    .map(|[start, end]| &raw[*start..*end])
                    .collect(),
            )
        })
        .collect()
}

fn at(header_range: [usize; 2], body_ranges: &[[usize; 2]]) -> TodoMark {
    TodoMark {
        header_range,
        body_ranges: body_ranges.to_vec(),
        faded: false,
    }
}

#[track_caller]
fn assert_plain(raw: &str) {
    assert_eq!(marks(raw), [], "{raw:?}");
}

#[test]
fn marks_are_utf8_offsets_into_the_whole_draft() {
    assert_eq!(
        marks("Ship 🚀 TODO: pick [[host]] %o:agent\n- [ ] TODO"),
        [at([10, 15], &[[16, 20]]), at([45, 49], &[])]
    );
    // Accents typed as combining characters, and an owner with one.
    let raw = "Cafe\u{301} TODO(zoe\u{308}): re\u{301}sume\u{301}";
    assert_eq!(marks(raw), [at([7, 19], &[[20, 30]])]);
    // CRLF line endings count as two bytes and stay out of every range.
    let raw = "Ship\r\n- TODO: a\r\n  - TODO\r\n\r\nTODO: b\r\n";
    assert_eq!(
        marks(raw),
        [
            at([8, 13], &[[14, 15]]),
            at([21, 25], &[]),
            at([29, 34], &[[35, 36]]),
        ]
    );
}

#[test]
fn a_draft_typed_from_a_vector_keeps_the_detectors_marks() {
    let vectors: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/task_todos/vectors.json"
    ))
    .expect("vectors.json parses");
    let mut compared = Vec::new();
    for case in vectors["cases"].as_array().expect("cases") {
        let id = case["id"].as_str().expect("id");
        let tasks = case["expect"]["tasks"].as_array().expect("tasks");
        let Some(lines) = case["source_lines"]
            .as_array()
            .expect("source_lines")
            .iter()
            .map(serde_json::Value::as_str)
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        // One open task, and only rows a draft can hold under it.
        let ([task], [title, rows @ ..]) = (&tasks[..], &lines[..]) else {
            continue;
        };
        let Some(title) = title.strip_prefix("- [ ] #task ") else {
            continue;
        };
        // A draft allows one fence, so it refuses TT28's second one. That one
        // is the new task's recipe, so a draft cannot hold TT42's logged one.
        if matches!(id, "TT28" | "TT42")
            || rows.iter().any(|row| !row.starts_with('\t'))
        {
            continue;
        }
        let mut draft = match title.rsplit_once(" ^") {
            Some((title, _)) => title.to_string(),
            None => title.to_string(),
        };
        for row in rows {
            let text = row.trim_start_matches('\t');
            let depth = row.len() - text.len() - 1;
            draft.push('\n');
            draft.push_str(&"  ".repeat(depth));
            draft.push_str(text);
        }
        let expected: Vec<(usize, &str, Vec<&str>)> = task["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| {
                let line = item["line"].as_u64().expect("line") as usize;
                let spans: Vec<[usize; 2]> =
                    serde_json::from_value(item["paint_spans"].clone())
                        .expect("paint_spans");
                (
                    line,
                    item["header"].as_str().expect("header"),
                    spans
                        .iter()
                        .map(|[start, end]| &lines[line - 1][*start..*end])
                        .collect(),
                )
            })
            .collect();
        let found: Vec<_> = marks(&draft)
            .iter()
            .zip(spelled(&draft))
            .map(|(mark, (header, body))| {
                let before = &draft[..mark.header_range[0]];
                (before.matches('\n').count() + 1, header, body)
            })
            .collect();
        assert_eq!(found, expected, "{id}: {draft:?}");
        compared.push(id);
    }
    // The rest hold several tasks, a closed one, or lines no draft has.
    assert!(compared.len() >= 22, "{compared:?}");
}

#[test]
fn consumed_syntax_leaves_the_marks_and_splits_nothing_else() {
    assert_eq!(
        spelled("@work TODO: pick a host #plan %p1"),
        [("TODO:", vec!["pick a host"])]
    );
    // Only spaces part these words, however many there are.
    assert_eq!(
        spelled("Task  TODO:   a   b  c"),
        [("TODO:", vec!["a   b  c"])]
    );
    // The word itself was taken by the marker in front of it.
    assert_plain("Ship @work+ship#TODO:plan");
    // Text put back by an escape is still the typed text.
    assert_eq!(spelled("Ship \\< TODO: x"), [("TODO:", vec!["x"])]);
    assert_eq!(
        spelled("@work+ship\n- \\#plan TODO: x"),
        [("TODO:", vec!["x"])]
    );
    assert_eq!(
        spelled("TODO: buy \\&milk today"),
        [("TODO:", vec!["buy", "&milk today"])]
    );
}

#[test]
fn rows_with_the_same_text_keep_their_own_marks() {
    assert_eq!(
        marks("Same TODO: x\n- Same TODO: x\n- `TODO: x`\n- Same TODO: x"),
        [
            at([5, 10], &[[11, 12]]),
            at([20, 25], &[[26, 27]]),
            at([47, 52], &[[53, 54]]),
        ]
    );
    assert_eq!(
        spelled("TODO TODO: a, TODO(bo): b"),
        [("TODO:", vec!["a,"]), ("TODO(bo):", vec!["b"])]
    );
}

#[test]
fn every_kind_of_task_title_can_hold_one() {
    for raw in [
        "TODO: x",
        "TODO: x @work",
        "@@work\n\nTODO: x",
        "@work\n- TODO: x",
        "@work\n- [ ] TODO: x",
        "TODO: x @work:new-id",
        "TODO: x < @work+ship",
        "TODO: x &work:ship",
        "New project @work^np@\n- [ ] TODO: x",
        "New project @work^np@\n- TODO: x ^row",
    ] {
        assert_eq!(spelled(raw), [("TODO:", vec!["x"])], "{raw:?}");
    }
    // A title is prose, so the bare word asks nothing.
    for raw in [
        "TODO",
        "[ ] TODO",
        "TODO(bryan)",
        "@work\n- [ ] TODO",
        "New project @work^np@\n- [ ] TODO",
    ] {
        assert_plain(raw);
    }
}

#[test]
fn text_for_an_existing_task_counts_as_its_rows() {
    for raw in [
        "@work+ship TODO: x",
        "@work+ship\n- TODO: x",
        "@work+ship\n- [ ] TODO: x",
        "@work+ship#plan TODO: x",
        "@work+ship#plan\n- TODO: x",
        "@work:ship\n- TODO: x",
        "^work:ship\n- TODO: x",
        "@work+ship @work+other\n- TODO: x",
        "@work+ship %sase!\n- TODO: x",
        "@work+ship %o:agent\n- TODO: x",
    ] {
        assert_eq!(spelled(raw), [("TODO:", vec!["x"])], "{raw:?}");
    }
    // There the bare word is a whole row, so it is a stub.
    for raw in [
        "@work+ship TODO",
        "@work+ship [ ] TODO",
        "@work+ship\n- TODO",
    ] {
        assert_eq!(spelled(raw), [("TODO", vec![])], "{raw:?}");
    }
}

#[test]
fn a_note_filed_on_a_task_reads_as_it_will_be_stamped() {
    // The stamp comes before the `>`, so the line is no quote.
    for raw in [
        "@work+ship \\> TODO: x",
        "@work+ship\n- > TODO: x",
        "@work+ship#plan\n- > TODO: x",
        "@work+ship\n- #plan\n  - > TODO: x",
        "@work+ship\n- **PLAN**\n  - > TODO: x",
        "@work+ship\n- 2026-12-20: TODO: x",
    ] {
        assert_eq!(spelled(raw), [("TODO:", vec!["x"])], "{raw:?}");
    }
    // A date the stamp absorbs leaves a stub.
    for raw in [
        "@work+ship 2026-12-20: TODO",
        "@work+ship\n- 2026-12-20 09:15: TODO",
        "@work+ship\n- *2026-12-20 09:15* — TODO",
    ] {
        assert_eq!(spelled(raw), [("TODO", vec![])], "{raw:?}");
    }
    // Rows without a stamp of their own stay quoted, or stay prose.
    for raw in [
        "Task\n- > TODO: x",
        "Task\n- 2026-12-20: TODO",
        "@work+ship a\n- > TODO: x",
        "@work+ship\n- a\n  - > TODO: x",
        "@work+ship\n- [ ] a\n  - > TODO: x",
        "@work+ship#plan\n- a\n  - > TODO: x",
        "@work+ship\n- **TODO: Plan**\n  - a",
    ] {
        assert_plain(raw);
    }
}

#[test]
fn a_stub_turns_into_prose_and_into_a_header() {
    assert_plain("Ship\n- TOD");
    assert_eq!(spelled("Ship\n- TODO"), [("TODO", vec![])]);
    assert_eq!(spelled("Ship\n- TODO "), [("TODO", vec![])]);
    assert_plain("Ship\n- TODO w");
    assert_eq!(spelled("Ship\n- TODO:"), [("TODO:", vec![])]);
    assert_plain("Ship\n- TODO(bo");
    assert_eq!(spelled("Ship\n- TODO(bo)"), [("TODO(bo)", vec![])]);
    assert_eq!(spelled("Ship\n- TODO(bo): x"), [("TODO(bo):", vec!["x"])]);
}

#[test]
fn a_marker_still_being_typed_keeps_the_marks_beside_it() {
    for raw in [
        "TODO: x @",
        "TODO: x @@",
        "TODO: x #",
        "TODO: x &",
        "TODO: x %",
        "TODO: x %o",
        "TODO: x @work+",
        "TODO: x @work^",
        "TODO: x @work:",
        "TODO: x < ",
    ] {
        assert_eq!(
            spelled(raw).first(),
            Some(&("TODO:", vec!["x"])),
            "{raw:?}"
        );
    }
}

#[test]
fn drawers_count_their_contents_and_never_their_names() {
    assert_eq!(
        spelled("Task\n- **TODO: Plan**\n  - TODO: x\n  - [ ] TODO"),
        [("TODO:", vec!["x"]), ("TODO", vec![])]
    );
    assert_eq!(
        spelled("Task\n- #plan\n  - [ ] TODO: x"),
        [("TODO:", vec!["x"])]
    );
}

#[test]
fn settled_and_quoted_text_stays_plain() {
    for raw in [
        "Task\n- [x] TODO: met",
        "Task\n- [-] TODO: dropped\n  - TODO: under it",
        "Task\n- **Notes**\n  - [x] TODO: ticked\n    - TODO: under it",
        "Task `TODO: x` [[TODO: y]] [k:: TODO: z] ~~TODO: s~~",
        "Task https://example.com/TODO:x <!-- TODO: h --> %% TODO: c %%",
        "https://example.com/TODO:",
        "Task <!-- open\n- TODO: hidden",
        "Task @TODO:x #TODO: y myTODO: z TODO:: f",
    ] {
        assert_plain(raw);
    }
    // A comment that closes lets the next row count again.
    assert_eq!(
        spelled("Task <!-- a\n- TODO: hidden -->\n- TODO: shown"),
        [("TODO:", vec!["shown"])]
    );
    // One item's open comment ends with the item.
    assert_eq!(
        spelled("Task <!-- a\n\nNext TODO: shown"),
        [("TODO:", vec!["shown"])]
    );
}

#[test]
fn text_that_no_task_holds_stays_plain() {
    for raw in [
        "TODO: x %n",
        "@@work\n\nTODO: x %n",
        "@work#Notes TODO: x",
        "@work#Notes\n- TODO: x",
        "@work#\n- TODO: x",
        "TODO: x @work#",
        "x TODO: x",
        "x\n- TODO: x",
        "!work:ship\n- TODO: x",
        "@work+ship > @db TODO: x",
        "New project @work^np@\n- **Sec**\n  - TODO: x",
        "New project @work^np@\n- ^ship\n  - TODO: x",
        "New project @work^np@\n- ^\n  - TODO: x",
    ] {
        assert_plain(raw);
    }
}

#[test]
fn a_finished_project_row_fades_with_the_notes_under_it() {
    let marks = marks(
        "TODO: a @work^np@\n- [x] TODO: b\n  - TODO: c\n- [ ] d\n  - TODO: e",
    );
    let faded: Vec<_> = marks.iter().map(|mark| mark.faded).collect();
    assert_eq!(faded, [false, true, true, false]);
}

#[test]
fn a_recipe_counts_wherever_it_is_valid() {
    // The recipe alone is an edit of its own; a note beside it is not.
    assert_eq!(
        marks("@work+ship %sase: TODO: verify"),
        [at([18, 23], &[[24, 30]])]
    );
    assert_eq!(
        marks("@work+ship %sase: TODO: verify\n- TODO: b"),
        [at([18, 23], &[[24, 30]]), at([33, 38], &[[39, 40]])]
    );
    assert_eq!(
        spelled("Task %sase: Fix it. TODO: name the branch"),
        [("TODO:", vec!["name the branch"])]
    );
    assert_eq!(
        spelled(
            "Task\n- a\n```sase\n#plan TODO: x @work\n  TODO: y\nTODO\n```\n- TODO: z"
        ),
        [
            ("TODO:", vec!["x @work"]),
            ("TODO:", vec!["y"]),
            ("TODO:", vec!["z"]),
        ]
    );
    // A comment opened in the recipe ends with it, and one opened outside
    // does not reach in.
    assert_eq!(
        spelled("Task\n```sase\nTODO: a <!-- b\nTODO: c\n```\n- TODO: d"),
        [("TODO:", vec!["a"]), ("TODO:", vec!["d"])]
    );
    for raw in [
        "Task\n```sase\nTODO: x",
        "Task\n```sase extra\nTODO: x\n```",
        "Task\n```sase\nTODO: x\n```\n```sase\nTODO: y\n```",
        "Task %sase: TODO: x\n```sase\nTODO: y\n```",
        "Task\n- %sase: TODO: x",
        "TODO: x %n\n```sase\nTODO: y\n```",
    ] {
        assert_plain(raw);
    }
}

#[test]
fn each_item_of_a_batch_reads_on_its_own() {
    assert_eq!(
        spelled(
            "@@work\n\nTODO: a\n\nTODO: b %n\n\n@home\n- TODO: c\n- d\n  - TODO\n\nTODO: e @work#Notes"
        ),
        [
            ("TODO:", vec!["a"]),
            ("TODO:", vec!["c"]),
            ("TODO", vec![]),
        ]
    );
}

#[test]
fn every_copied_line_is_found_in_draft_order() {
    // The parser keeps lines in order, so each lookup can be a search.
    let raw: String = (0..300)
        .map(|at| match at % 3 {
            0 => format!("\n- TODO: step {at}"),
            1 => "\n- TODO: same".to_owned(),
            _ => "\n- no marker".to_owned(),
        })
        .collect();
    for title in ["Ship it", "TODO: ship it"] {
        let raw = format!("{title}{raw}");
        let lines = editor(&raw).items[0].copied_lines.clone();
        assert!(lines.is_sorted_by(|a, b| a.child < b.child), "{lines:?}");
        let typed: Vec<_> =
            raw.match_indices("TODO:").map(|(at, _)| at).collect();
        let found: Vec<_> = marks(&raw)
            .iter()
            .map(|mark| mark.header_range[0])
            .collect();
        assert_eq!(found, typed);
    }
}
