//! Draft-local references (`&-`, `&^id` and the `*` / `~` / `~~`
//! forms), the `DraftTargetTable` diagnostics, and standalone `^id`
//! naming (grammar 53).

use super::super::dependencies::{
    scan_line_blocked_tasks, scan_line_dependencies, DraftRewriteHint,
    ScannedDependency,
};
use super::super::draft_refs::DraftRef;
use super::super::relations::{scan_line_relations, ScannedRelation};
use super::super::tokens::claim_bang_item;
use super::*;

fn dep_scans(line: &str) -> Vec<ScannedDependency> {
    scan_line_dependencies(line, 0)
}

fn star_scans(line: &str) -> Vec<ScannedDependency> {
    scan_line_blocked_tasks(line, 0)
}

fn tilde_scans(line: &str) -> Vec<ScannedRelation> {
    scan_line_relations(line, 0)
}

fn complete_dep(line: &str) -> super::super::dependencies::DependencyRef {
    let scans = dep_scans(line);
    assert_eq!(scans.len(), 1, "{line:?} scans {scans:?}");
    match &scans[0] {
        ScannedDependency::Complete(entry) => entry.clone(),
        other => panic!("{line:?} is not complete: {other:?}"),
    }
}

fn item_codes(parse: &EditorParse) -> Vec<&'static str> {
    parse
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

fn item_messages(parse: &EditorParse) -> Vec<String> {
    parse
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect()
}

#[test]
fn amp_prev_is_complete_previous() {
    let entry = complete_dep("Design &-");
    assert_eq!(entry.draft_ref, Some(DraftRef::Previous));
    assert_eq!(entry.raw, "&-");
    assert_eq!((entry.draft_start, entry.draft_end), (8, 9));
    assert!(entry.note.is_empty() && entry.block_id.is_empty());
}

#[test]
fn amp_prev_glued_stays_partial() {
    let scans = dep_scans("Design &-foo");
    assert!(matches!(
        scans.as_slice(),
        [ScannedDependency::Partial { .. }]
    ));
}

#[test]
fn amp_anchor_is_complete() {
    let entry = complete_dep("Design &^ship");
    assert_eq!(
        entry.draft_ref,
        Some(DraftRef::Anchor {
            block_id: "ship".to_string()
        })
    );
    assert_eq!(entry.raw, "&^ship");
    assert_eq!((entry.draft_start, entry.draft_end), (8, 13));
}

#[test]
fn amp_bare_caret_stays_partial() {
    let scans = dep_scans("Design &^");
    assert!(matches!(
        scans.as_slice(),
        [ScannedDependency::Partial { .. }]
    ));
}

#[test]
fn amp_colon_is_invalid_with_hint() {
    let scans = dep_scans("Design &:ship");
    let [ScannedDependency::Invalid(invalid)] = scans.as_slice() else {
        panic!("&:ship scans {scans:?}");
    };
    assert_eq!(
        invalid.draft_rewrite,
        Some(DraftRewriteHint::ColonId("ship".to_string()))
    );
    assert!(invalid.message.contains("&^ship"), "{}", invalid.message);
}

#[test]
fn amp_caret_note_is_invalid_with_hint() {
    let scans = dep_scans("Design &^note:ship");
    let [ScannedDependency::Invalid(invalid)] = scans.as_slice() else {
        panic!("&^note:ship scans {scans:?}");
    };
    assert_eq!(
        invalid.draft_rewrite,
        Some(DraftRewriteHint::CaretNoteId("ship".to_string()))
    );
}

#[test]
fn amp_escapes_stay_literal() {
    for line in ["Design \\&-", "Design \\&^ship"] {
        let scans = dep_scans(line);
        assert!(
            matches!(scans.as_slice(), [ScannedDependency::Escaped { .. }]),
            "{line:?} scans {scans:?}"
        );
    }
}

#[test]
fn amp_ignores_wikilinks_and_code() {
    for line in ["See [[a &- b]] done", "See `&-` done", "See `&^x` done"] {
        assert!(dep_scans(line).is_empty(), "{line:?}");
    }
}

#[test]
fn star_prev_is_complete_previous() {
    let scans = star_scans("Ask *work:queue *-");
    let complete = scans
        .iter()
        .find_map(|scan| match scan {
            ScannedDependency::Complete(entry) if entry.draft_ref.is_some() => {
                Some(entry.clone())
            }
            _ => None,
        })
        .expect("*- is complete");
    assert_eq!(complete.draft_ref, Some(DraftRef::Previous));
}

#[test]
fn star_emphasis_and_bold_stay_literal() {
    assert!(star_scans("it *is* fine").is_empty());
    assert!(star_scans("**bold** move").is_empty());
}

#[test]
fn star_anchor_is_complete() {
    let scans = star_scans("Ask *^queue");
    let [ScannedDependency::Complete(entry)] = scans.as_slice() else {
        panic!("*^queue scans {scans:?}");
    };
    assert_eq!(
        entry.draft_ref,
        Some(DraftRef::Anchor {
            block_id: "queue".to_string()
        })
    );
}

#[test]
fn tilde_prev_and_label_forms() {
    let scans = tilde_scans("Note ~-");
    let [ScannedRelation::Complete(entry)] = scans.as_slice() else {
        panic!("~- scans {scans:?}");
    };
    assert_eq!(entry.draft_ref, Some(DraftRef::Previous));
    assert_eq!(entry.label, None);

    let scans = tilde_scans("Note ~-|later");
    let [ScannedRelation::Complete(entry)] = scans.as_slice() else {
        panic!("~-|later scans {scans:?}");
    };
    assert_eq!(entry.draft_ref, Some(DraftRef::Previous));
    assert_eq!(entry.label.as_deref(), Some("later"));

    let scans = tilde_scans("Note ~~^ship|x");
    let [ScannedRelation::Complete(entry)] = scans.as_slice() else {
        panic!("~~^ship|x scans {scans:?}");
    };
    assert_eq!(
        entry.draft_ref,
        Some(DraftRef::Anchor {
            block_id: "ship".to_string()
        })
    );
    assert_eq!(entry.direction, RelationDirection::From);
    assert_eq!(entry.label.as_deref(), Some("x"));
}

#[test]
fn tilde_guards_stay_literal() {
    for line in ["See ~/path", "Wait ~5m", "Done ~~strike~~"] {
        assert!(tilde_scans(line).is_empty(), "{line:?}");
    }
}

#[test]
fn tilde_bare_caret_stays_partial() {
    let scans = tilde_scans("Note ~^");
    assert!(matches!(
        scans.as_slice(),
        [ScannedRelation::PartialTarget { .. }]
    ));
}

#[test]
fn tilde_colon_is_invalid_with_hint() {
    let scans = tilde_scans("Note ~:ship");
    let [ScannedRelation::Invalid(invalid)] = scans.as_slice() else {
        panic!("~:ship scans {scans:?}");
    };
    assert_eq!(
        invalid.draft_rewrite,
        Some(DraftRewriteHint::ColonId("ship".to_string()))
    );
}

#[test]
fn bang_draft_shapes_refuse() {
    for line in ["!-", "!^ship"] {
        let item = split_capture_draft(line).items.into_iter().next().unwrap();
        let claim = claim_bang_item(&item).expect("claimed");
        match claim {
            super::super::tokens::BangClaim::Invalid(invalid) => {
                assert!(
                    invalid.message.contains(
                        "cannot complete a task created in the same capture"
                    ),
                    "{}",
                    invalid.message
                );
            }
            other => panic!("{line:?} claim is {other:?}"),
        }
    }
}

#[test]
fn editor_no_previous() {
    let parse = editor("@bob\n- A &-\n");
    assert!(item_codes(&parse).contains(&"local_ref_no_previous"));
    assert!(
        item_messages(&parse).iter().any(|message| message.contains(
            "`&-` depends on the previous task in this capture, and this is the first item"
        ))
    );
}

#[test]
fn editor_previous_resolves() {
    let parse = editor("@bob\n- A\n\n- B &-\n");
    assert!(item_codes(&parse).is_empty(), "{parse:?}");
    let second = &parse.items[1];
    let [entry] = second.dependencies.as_slice() else {
        panic!("second item deps: {:?}", second.dependencies);
    };
    assert_eq!(entry.draft_ref, Some(DraftRef::Previous));
    let resolution = entry.draft_resolution.as_ref().expect("resolved");
    assert_eq!(resolution.item, 0);
    assert_eq!(resolution.text, "A");
}

#[test]
fn editor_anchor_resolves_forward_and_backward() {
    let parse = editor("@bob\n- A &^b\n- B ^b\n");
    assert!(item_codes(&parse).is_empty(), "{parse:?}");
    let first = &parse.items[0];
    let [entry] = first.dependencies.as_slice() else {
        panic!("first item deps: {:?}", first.dependencies);
    };
    let resolution = entry.draft_resolution.as_ref().expect("resolved");
    assert_eq!(resolution.item, 1);
    assert_eq!(resolution.text, "B");
    assert_eq!(resolution.span, Some((18, 19)));
}

#[test]
fn editor_unknown_suggests_close_id() {
    let parse = editor("@bob\n- A &^desgn\n\n- B ^design\n");
    let codes = item_codes(&parse);
    assert!(codes.contains(&"local_ref_unknown"), "{codes:?}");
    assert!(
        item_messages(&parse)
            .iter()
            .any(|message| message.contains("did you mean `^design`?")),
        "{parse:?}"
    );
}

#[test]
fn editor_ambiguous_across_routes() {
    let parse = editor("@a\n- X ^same\n\n@b\n- Y ^same\n\n- Z &^same\n");
    assert!(item_codes(&parse).contains(&"local_ref_ambiguous"));
    assert!(item_messages(&parse).iter().any(
        |message| message.contains("`^same` names 2 tasks in this capture")
    ));
}

#[test]
fn editor_duplicates_in_one_note_refuse() {
    let parse = editor("@@bob\nFirst ^d\n\nSecond ^d\n");
    assert!(item_codes(&parse).contains(&"duplicate_capture_block_id"));
    assert!(
        item_messages(&parse).iter().any(|message| message.contains(
            "two tasks in this capture both request `^d` in `bob.md` (items 1 and 2)"
        ))
    );
}

#[test]
fn editor_self_refuses() {
    let parse = editor("@bob\n- A &^me ^me\n");
    assert!(item_codes(&parse).contains(&"local_ref_self"));
    let parse = editor("@bob\n- X\n- A &- *-\n");
    assert!(item_codes(&parse).contains(&"local_ref_self"));
}

#[test]
fn editor_cycle_refuses() {
    let parse = editor("@bob\n- A &^b ^a\n- B &^a ^b\n");
    assert!(item_codes(&parse).contains(&"local_dependency_cycle"));
    assert!(item_messages(&parse).iter().any(
        |message| message.contains("task dependency cycle in this capture")
    ));
}

#[test]
fn editor_not_a_task_names_kind() {
    let parse = editor("x\n\nB &-\n");
    assert!(item_codes(&parse).contains(&"local_ref_not_a_task"));
    assert!(item_messages(&parse).iter().any(|message| message
        .contains("`&-` points to item 1 (Pomodoro-close), not a task")));
}

#[test]
fn editor_ambiguous_previous_on_fanout() {
    let parse = editor("A @x+1 @y+2\n\nB &-\n");
    assert!(item_codes(&parse).contains(&"local_ref_ambiguous_previous"));
}

#[test]
fn editor_project_note_slug_teaches_prj() {
    let parse = editor("@area^slug@\n\nA &^slug\n");
    assert!(item_codes(&parse).contains(&"local_ref_unknown"));
    assert!(item_messages(&parse).iter().any(|message| message.contains(
        "`@area^slug@` names the project note, whose task is `^prj`"
    )));
}

#[test]
fn editor_colon_rewrite_needs_draft_id() {
    let parse = editor("@bob\n- A &:x\n\n- B ^x\n");
    let rewrite = parse
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "invalid_dependency")
        .and_then(|diagnostic| diagnostic.rewrite.clone())
        .expect("rewrite");
    assert_eq!(rewrite.replacement, "&^x");

    let parse = editor("@bob\n- A &:x\n");
    assert!(parse
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "invalid_dependency")
        .all(|diagnostic| diagnostic.rewrite.is_none()));
}

#[test]
fn editor_standalone_caret_id_names_task() {
    let parse = editor("Sketch ^sketch\n");
    let first = &parse.items[0];
    assert_eq!(first.block_id.as_deref(), Some("sketch"));
    assert_eq!(first.body, "Sketch");
    assert!(first
        .spans
        .iter()
        .any(|span| span.kind == SpanKind::TaskBlockId
            && (span.start, span.end) == (7, 14)));
}

#[test]
fn editor_standalone_caret_id_edge_cases() {
    let parse = editor("lone ^\n");
    assert_eq!(parse.items[0].body, "lone ^");
    assert_eq!(parse.items[0].block_id, None);

    let parse = editor("esc \\^x\n");
    assert_eq!(parse.items[0].block_id, None);

    let parse = editor("Bad ^a!\n");
    assert_eq!(parse.items[0].block_id, None);
    assert!(item_codes(&parse).is_empty());

    let parse = editor("Sketch ^prj\n");
    assert!(item_codes(&parse).contains(&"invalid_project_task_id"));
}

#[test]
fn execution_template_expansion_matches_literal() {
    let template = execute_draft("A {0} &^x %t\n- B ^x\n\none\n")
        .expect("template parses");
    let literal = execute_draft("A one &^x\n- B ^x\n").expect("literal parses");
    let template_refs: Vec<_> = template
        .items
        .iter()
        .flat_map(|item| {
            item.parsed
                .dependencies
                .iter()
                .map(|dependency| dependency.draft_ref.clone())
        })
        .collect();
    let literal_refs: Vec<_> = literal
        .items
        .iter()
        .flat_map(|item| {
            item.parsed
                .dependencies
                .iter()
                .map(|dependency| dependency.draft_ref.clone())
        })
        .collect();
    assert_eq!(template_refs, literal_refs);
    assert_eq!(
        template_refs,
        vec![Some(DraftRef::Anchor {
            block_id: "x".to_string()
        })]
    );
}

/// `(block ID, body, dependency target's block ID)` of the first item, as
/// the editor and `bob capture` each read it.
fn standalone_name(raw: &str) -> (Option<String>, String, Option<String>) {
    let parse = editor(raw);
    let item = &parse.items[0];
    let edited = (
        item.block_id.clone(),
        item.body.clone(),
        item.dependency_target
            .as_ref()
            .and_then(|target| target.block_id.clone()),
    );
    let draft = execute_draft(raw).unwrap_or_else(|error| {
        panic!("{raw:?} parses: {error}");
    });
    let parsed = &draft.items[0].parsed;
    let executed = (
        match &parsed.kind {
            CaptureKind::TaskWithBlockId { block_id } => Some(block_id.clone()),
            CaptureKind::Task => None,
            other => panic!("{raw:?} is a task: {other:?}"),
        },
        parsed.body.clone(),
        parsed
            .dependency_target
            .as_ref()
            .and_then(|target| target.block_id.clone()),
    );
    assert_eq!(edited, executed, "editor and planner disagree on {raw:?}");
    executed
}

/// The text under the first `task_block_id` span.
fn block_id_span(raw: &str) -> Option<String> {
    editor(raw)
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::TaskBlockId)
        .map(|span| raw[span.start..span.end].to_string())
}

#[test]
fn standalone_caret_id_stands_before_or_after_the_markers() {
    for (raw, id, body, owns_edges) in [
        ("Go ^go", "go", "Go", false),
        (
            "Ship Mac Capture draft picker ^mac ~-|\"starts after\"",
            "mac",
            "Ship Mac Capture draft picker",
            true,
        ),
        ("Go ^go ~home:milk", "go", "Go", true),
        ("Go &home:milk ^go", "go", "Go", true),
        ("Go &home:milk ^go *home:oat", "go", "Go", true),
        ("Go ^go ~home:milk|\"see ^other\"", "go", "Go", true),
        ("Go ^go\n- Child\n  - Deeper", "go", "Go", false),
        ("Go ^go\n- Child ^child", "go", "Go", false),
        ("Go ^go %p1", "go", "Go", false),
        ("Go %p1 ^go", "go", "Go", false),
        ("Go ^go %f", "go", "Go", false),
        ("Go ^go #bug", "go", "Go", false),
        ("Go ^go %sase: fix ^this", "go", "Go", false),
        ("Go ^go ^two", "two", "Go ^go", false),
    ] {
        assert_eq!(
            standalone_name(raw),
            (
                Some(id.to_string()),
                body.to_string(),
                owns_edges.then(|| id.to_string())
            ),
            "{raw:?}"
        );
        assert_eq!(block_id_span(raw), Some(format!("^{id}")), "{raw:?}");
    }
}

#[test]
fn standalone_caret_id_keeps_prose_and_refuses_prj() {
    for (raw, body) in [
        ("Go \\^go %p1", "Go \\^go"),
        ("Go ^ %p1", "Go ^"),
        ("Go ^a! ~home:milk", "Go ^a!"),
        ("Go ^go now %p1", "Go ^go now"),
        ("Go %sase: fix ^this", "Go"),
        ("Go\n- Child ^child", "Go"),
    ] {
        assert_eq!(
            standalone_name(raw),
            (None, body.to_string(), None),
            "{raw:?}"
        );
        assert_eq!(block_id_span(raw), None, "{raw:?}");
    }

    for raw in ["Go ^prj", "Go ^prj %p1", "Go ^PRJ ~home:milk"] {
        let parse = editor(raw);
        let refused = parse
            .diagnostics
            .iter()
            .find(|found| found.code == "invalid_project_task_id")
            .unwrap_or_else(|| panic!("{raw:?} refuses: {parse:?}"));
        assert_eq!(refused.range, Some((3, 7)), "{raw:?}");
        assert!(execute_draft(raw).is_err(), "{raw:?}");
    }

    // An inline route takes its ID on the route, as before.
    let parse = editor("Go ^go @home");
    assert_eq!(parse.items[0].block_id, None);
    assert_eq!(parse.items[0].body, "Go ^go");
}

/// What the last item's first reference resolves to: its text, and the
/// source under its span.
fn resolution(raw: &str) -> (String, String) {
    let parse = editor(raw);
    let found = parse
        .items
        .last()
        .expect("item")
        .dependencies
        .first()
        .and_then(|entry| entry.draft_resolution.clone())
        .unwrap_or_else(|| panic!("{raw:?} resolves: {parse:?}"));
    let (start, end) = found.span.expect("span");
    (found.text, raw[start..end].to_string())
}

#[test]
fn an_unnamed_target_resolves_to_its_title() {
    for (raw, title) in [
        ("Buy milk\n\nB &-", "Buy milk"),
        ("  Buy milk  \n- Child\n\nB &-", "Buy milk"),
        ("Buy milk %p1 #bug\n\nB &-", "Buy milk"),
        ("@home Buy milk %f\n\nB &-", "Buy milk"),
        ("Buy milk &home:oat ~home:x|\"for ^x\"\n\nB &-", "Buy milk"),
        ("Buy milk %sase: do ^it\n\nB &-", "Buy milk"),
        ("@home\n- Buy milk\n- B &-", "Buy milk"),
        ("@home\n- Buy milk #bug %p1\n  - Child\n- B &-", "Buy milk"),
        ("@home\n- Buy milk *home:oat\n- B &-", "Buy milk"),
    ] {
        assert_eq!(
            resolution(raw),
            (title.to_string(), title.to_string()),
            "{raw:?}"
        );
    }
    // A named one still resolves to its ID.
    assert_eq!(
        resolution("Buy milk ^milk %p1\n\nB &-"),
        ("Buy milk".to_string(), "^milk".to_string())
    );
}

#[test]
fn an_existing_task_goes_by_its_locator() {
    for raw in [
        "@home+milk\n\nB &-",
        "@home+milk! \n\nB &-",
        "@home+milk &home:oat\n\nB &-",
        "@home+milk a note\n\nB &-",
        "@home:milk\n\nB &-",
        "^home:milk\n\nB &-",
    ] {
        assert_eq!(
            resolution(raw),
            ("home:milk".to_string(), "milk".to_string()),
            "{raw:?}"
        );
    }

    // Two tasks at once are no single target.
    let parse = editor("@home+milk @home+oat\n\nB &-");
    assert!(item_codes(&parse).contains(&"local_ref_ambiguous_previous"));

    let parse = editor("@home+milk &^b\n\nB ^b &-");
    let cycle = parse
        .diagnostics
        .iter()
        .find(|found| found.code == "local_dependency_cycle")
        .expect("cycle");
    assert!(
        cycle.message.contains("\"home:milk\" -> \"B\""),
        "{cycle:?}"
    );
}
