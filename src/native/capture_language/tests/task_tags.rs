//! Task tags past the built-in catalog and the mixed-order guard's line
//! scan. A constructed catalog holding a nested `/` tag travels through the
//! options field on both the strict and the editor parse, exactly as the
//! `capture.tags` loader's catalog does.

use super::*;
use crate::native::task_tag_policy;
use crate::native::task_tags::{TaskTagCatalog, TaskTagEntry, TaskTagOrigin};

const NESTED: &str = "area/sub-tag";

/// The built-in six plus one configured, ungrouped nested tag.
fn nested_catalog() -> TaskTagCatalog {
    let mut entries = TaskTagCatalog::builtin().entries().to_vec();
    entries.push(TaskTagEntry {
        name: NESTED.to_string(),
        tag: format!("#{NESTED}"),
        description: "A nested area tag".to_string(),
        accelerator: None,
        origin: TaskTagOrigin::Config,
        group: None,
        hue: None,
        listed: true,
    });
    TaskTagCatalog::from_entries(entries)
}

fn strict_with(
    raw: &str,
    catalog: &TaskTagCatalog,
) -> Result<ParsedCaptureDraft, String> {
    let options = CaptureParseOptions {
        task_tags: Some(catalog),
        ..CaptureParseOptions::routing_off()
    };
    parse_capture_draft_with_options(raw, None, None, &options)
}

fn editor_with(raw: &str, catalog: &TaskTagCatalog) -> EditorParse {
    let options = EditorParseOptions {
        task_tags: Some(catalog),
        ..EditorParseOptions::routing_off()
    };
    parse_for_editor_with(raw, &options)
}

fn tag_names(draft: &ParsedCaptureDraft) -> Vec<&str> {
    draft.items[0]
        .parsed
        .task_tags
        .iter()
        .map(|intent| intent.name.as_str())
        .collect()
}

fn tag_spans(parse: &EditorParse) -> Vec<(usize, usize, SpanKind)> {
    ranges(parse)
        .into_iter()
        .filter(|(_, _, kind)| {
            matches!(kind, SpanKind::TaskTagSigil | SpanKind::TaskTag)
        })
        .collect()
}

#[test]
fn nested_tags_resolve_through_the_options_catalog() {
    let catalog = nested_catalog();
    // Lookup ignores ASCII case; the intent carries the canonical name.
    let draft = strict_with("Fix it %o:Area/Sub-Tag", &catalog)
        .expect("a configured nested tag parses");
    assert_eq!(tag_names(&draft), [NESTED]);
    assert_eq!(draft.items[0].parsed.body, "Fix it");
    let intent = &draft.items[0].parsed.task_tags[0];
    assert_eq!(intent.span, Some((7, 22)));
    assert_eq!(
        intent.entry(&catalog).map(|entry| entry.tag.as_str()),
        Some("#area/sub-tag")
    );
    let parse = editor_with("Fix it %o:Area/Sub-Tag", &catalog);
    assert!(parse.diagnostics.is_empty(), "{:?}", parse.diagnostics);
    assert_eq!(
        tag_spans(&parse),
        [(7, 10, SpanKind::TaskTagSigil), (10, 22, SpanKind::TaskTag)]
    );

    // Nested tags compose with built-ins in typed order.
    let draft = strict_with("Fix it %o:off %o:area/sub-tag %o:agent", &catalog)
        .expect("distinct tags compose");
    assert_eq!(tag_names(&draft), ["off", NESTED, "agent"]);

    // The built-in catalog does not list it; a near miss teaches it.
    let error =
        strict_with("Fix it %o:area/sub-tag", TaskTagCatalog::builtin_ref())
            .expect_err("unconfigured nested tag");
    assert!(
        error.contains("`%o:area/sub-tag` is not a configured tag"),
        "{error}"
    );
    let parse =
        editor_with("Fix it %o:area/sub-tag", TaskTagCatalog::builtin_ref());
    assert_eq!(codes(&parse), ["tag_not_configured"]);
    let parse = editor_with("Fix it %o:area/sub-tab", &catalog);
    assert_eq!(codes(&parse), ["tag_not_configured"]);
    assert_eq!(
        parse.diagnostics[0]
            .rewrite
            .as_ref()
            .map(|rewrite| rewrite.replacement.as_str()),
        Some("%o:area/sub-tag")
    );
}

#[test]
fn nested_tag_conflicts_read_whole_tag_names() {
    let catalog = nested_catalog();
    let entry = catalog.lookup(NESTED).expect("nested entry");
    // The same tag twice on one line refuses in both parses.
    let raw = "Fix it %o:area/sub-tag %o:AREA/SUB-TAG";
    assert!(strict_with(raw, &catalog).is_err(), "{raw}");
    assert_eq!(
        codes(&editor_with(raw, &catalog)),
        ["duplicate_capture_marker"]
    );
    // A typed tag counts only when the whole name matches: a shorter `/`
    // segment or a deeper path is a different tag. The editor reads the
    // line; commit asks the same `line_conflict`.
    for (raw, body, duplicate) in [
        (
            "Fix #area/sub-tag it %o:area/sub-tag",
            "Fix #area/sub-tag it",
            true,
        ),
        (
            "Fix #Area/Sub-Tag. it %o:area/sub-tag",
            "Fix #Area/Sub-Tag. it",
            true,
        ),
        (
            "Fix #area/sub it %o:area/sub-tag",
            "Fix #area/sub it",
            false,
        ),
        (
            "Fix #area/sub-tag/x it %o:area/sub-tag",
            "Fix #area/sub-tag/x it",
            false,
        ),
        ("Fix #area it %o:area/sub-tag", "Fix #area it", false),
        (
            "Fix `#area/sub-tag` it %o:area/sub-tag",
            "Fix `#area/sub-tag` it",
            false,
        ),
    ] {
        let parse = editor_with(raw, &catalog);
        let expected: &[&str] = if duplicate {
            &["duplicate_capture_marker"]
        } else {
            &[]
        };
        assert_eq!(codes(&parse), expected, "{raw}");
        let conflict =
            task_tag_policy::line_conflict("%o:area/sub-tag", entry, body);
        assert_eq!(
            conflict.map(|conflict| conflict.code),
            duplicate.then_some("duplicate_capture_marker"),
            "{raw}"
        );
    }
}

fn misplaced(raw: &str) -> Vec<super::directive::MisplacedTaskTag> {
    let draft = split_capture_draft(raw);
    draft
        .items
        .iter()
        .flat_map(super::directive::misplaced_task_tags_in_raw_item)
        .collect()
}

#[test]
fn the_mixed_order_guard_reads_reserved_tags_after_the_token() {
    // One reserved tag after the token: the rewrite swaps them.
    let found = misplaced("Review %o:agent #off");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].span, 7..15);
    assert_eq!((found[0].rewrite.start, found[0].rewrite.end), (7, 20));
    assert_eq!(found[0].rewrite.replacement, "#off %o:agent");
    assert_eq!(found[0].rewrite.label, "put %o:agent last");
    // Every reserved spelling blocks; the message names the first one
    // after the token as typed.
    for tag in [
        "#off",
        "#ON",
        "#offclock",
        "#off-clock",
        "#untracked",
        "#agent",
        "#agent_plan",
        "#Agent_Research",
        "#off.",
    ] {
        let raw = format!("Review %o:hide {tag}");
        let found = misplaced(&raw);
        assert_eq!(found.len(), 1, "{raw}");
        assert_eq!(
            found[0].message,
            format!(
                "`%o:hide` stays task text because `{tag}` follows it — put the tag directive last"
            ),
            "{raw}"
        );
    }
    // Nothing reserved in the run, or prose after it: no guard.
    for raw in [
        "Review %o:hide #hide",
        "Review %o:hide #offline",
        "Review %o:hide #off now",
        "Review %o:hide `#off`",
        "Review %o:hide",
        "Review %hide #off",
        "%o:hide Review #off",
    ] {
        assert!(misplaced(raw).is_empty(), "{raw}");
    }
    // Child lines are scanned past their bullet; offsets stay absolute.
    let raw = "Fix it\n- child %o:off #agent";
    let found = misplaced(raw);
    assert_eq!(found.len(), 1, "{raw}");
    assert_eq!(&raw[found[0].span.clone()], "%o:off");
    // Each item of a draft reports its own lines.
    let found = misplaced("One %o:on #off\n\nTwo %o:agent #agent_plan");
    assert_eq!(
        found
            .iter()
            .map(|found| found.rewrite.replacement.as_str())
            .collect::<Vec<_>>(),
        ["#off %o:on", "#agent_plan %o:agent"]
    );
}
