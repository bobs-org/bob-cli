//! Whole-draft backslash Go To grammar: claim, teaching error, rollback.

use super::super::completion::*;
use super::super::draft::*;
use super::super::editor_model::*;
use super::super::model::*;
use super::super::tokens::*;
use super::*;

const T3_BARE: &str = "`\\` opens the Go To picker; pick a task to open it in Obsidian — it never captures";

#[test]
fn goto_claim_covers_the_backslash_query_rows() {
    for (raw, query) in [
        ("\\", ""),
        ("\\fix", "fix"),
        ("\\sase:deep-fix", "sase:deep-fix"),
        ("  \\fix\n", "fix"),
        ("\\Users/x", "Users/x"),
        ("\\#fix", "#fix"),
    ] {
        let expected = if query.is_empty() && raw == "\\" {
            T3_BARE.to_string()
        } else {
            let token = raw.trim();
            format!(
                "`{token}` opens the Go To picker; pick a task to open it in Obsidian — it never captures"
            )
        };
        let error = execute(raw).expect_err(&format!("{raw:?} is a query"));
        assert_eq!(error, expected, "{raw:?}");

        let parsed = editor(raw);
        assert_eq!(parsed.mode, EditorMode::Incomplete, "{raw:?}");
        assert_eq!(parsed.needs, vec![Need::TaskGoto], "{raw:?}");
        assert_eq!(parsed.body, "", "{raw:?}");
        assert!(parsed.diagnostics.is_empty(), "{raw:?}");
        assert_eq!(
            ranges(&parsed),
            vec![(
                parsed.spans[0].start,
                parsed.spans[0].end,
                SpanKind::InteractivePlaceholder
            )],
            "{raw:?}"
        );

        let end = if raw.ends_with('\n') {
            raw.len() - 1
        } else {
            raw.len()
        };
        let completion = field(raw, end).expect(&format!("{raw:?} completes"));
        assert_eq!(completion.context, CompletionContext::TaskGoto, "{raw:?}");
        assert_eq!(completion.query, query, "{raw:?}");
    }
    let forced = parse_capture_text_with_options(
        "\\fix",
        Some("work"),
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect_err("forced query");
    assert!(forced.contains("opens the Go To picker"), "{forced}");
}

#[test]
fn goto_completion_field_reports_sigil_relative_queries() {
    let before = field("\\fix", 0).expect("before sigil");
    assert_eq!(before.context, CompletionContext::TaskGoto);
    assert_eq!(before.query, "");
    assert_eq!(before.replacement, (0, 4));

    let after_sigil = field("\\fix", 1).expect("after sigil");
    assert_eq!(after_sigil.context, CompletionContext::TaskGoto);
    assert_eq!(after_sigil.query, "");
    assert_eq!(after_sigil.replacement, (0, 4));

    let middle = field("\\fix", 2).expect("middle");
    assert_eq!(middle.context, CompletionContext::TaskGoto);
    assert_eq!(middle.query, "f");
    assert_eq!(middle.replacement, (0, 4));

    let slash_in_query = field("\\prj/sase", 8).expect("slash in query");
    assert_eq!(slash_in_query.context, CompletionContext::TaskGoto);
    assert_eq!(slash_in_query.query, "prj/sas");

    let bare_before = field("\\", 0).expect("bare before sigil");
    assert_eq!(bare_before.context, CompletionContext::TaskGoto);
    assert_eq!(bare_before.query, "");
    assert_eq!(bare_before.replacement, (0, 1));

    let bare_end = field("\\", 1).expect("bare end");
    assert_eq!(bare_end.context, CompletionContext::TaskGoto);
    assert_eq!(bare_end.query, "");
    assert_eq!(bare_end.replacement, (0, 1));
}

#[test]
fn goto_claim_leaves_nonclaims_byte_identical() {
    for raw in [
        "/",
        "/fix",
        "//cash",
        "\\a\\b",
        "\\a b",
        "Buy \\x",
        "\\x\n- x",
        "\\x\n\nBuy milk",
        "@@work\n\\x",
    ] {
        execute_draft(raw).expect(&format!("{raw} stays prose"));
        let parsed = editor(raw);
        assert_ne!(parsed.needs, vec![Need::TaskGoto], "{raw}");
        let completion = field(raw, raw.len());
        assert!(
            completion.is_none_or(
                |field| field.context != CompletionContext::TaskGoto
            ),
            "{raw}"
        );
    }

    for (raw, body) in
        [("/a b", "/a b"), ("Buy /x", "Buy /x"), ("//cash", "//cash")]
    {
        let parsed = execute(raw).expect(&format!("{raw} stays prose"));
        assert_eq!(parsed.body, body, "{raw}");
        assert_eq!(parsed.kind, CaptureKind::Task, "{raw}");
    }

    let routed =
        execute("@@work\n/fix").expect("declaration routes slash text");
    assert_eq!(routed.route.as_deref(), Some("work"));
}

#[test]
fn task_and_note_goto_claims_are_disjoint() {
    for raw in ["\\", "\\fix", "\\#fix", "\\prj/sase"] {
        let draft = split_capture_draft(raw);
        assert_eq!(draft.items.len(), 1, "{raw:?}");
        let item = &draft.items[0];
        assert!(task_goto_query_token(item).is_some(), "{raw:?}");
        assert_eq!(note_goto_query_token(item), None, "{raw:?}");
    }
    for raw in ["\\\\", "\\\\cash", "\\\\prj\\sase"] {
        let draft = split_capture_draft(raw);
        assert_eq!(draft.items.len(), 1, "{raw:?}");
        let item = &draft.items[0];
        assert!(note_goto_query_token(item).is_some(), "{raw:?}");
        assert_eq!(task_goto_query_token(item), None, "{raw:?}");
    }
}
