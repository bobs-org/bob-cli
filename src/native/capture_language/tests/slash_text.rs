//! Whole-draft `/query` and `//query` are ordinary capture text: Go To is
//! `capture-complete --goto`, never draft grammar.

use super::super::draft::*;
use super::super::editor_model::*;
use super::super::model::*;
use super::*;

#[test]
fn slash_drafts_capture_as_plain_tasks() {
    for raw in [
        "/",
        "/fix",
        "/sase:deep-fix",
        "/+bank",
        "/a&b",
        "//",
        "//cash",
        "//prj/sase",
        "///",
        "/Users/x",
        "/usr/bin is full",
        "/a b",
        "// cash",
        "Buy /x",
    ] {
        let parsed = execute(raw).expect(raw);
        assert_eq!(parsed.body, raw, "{raw:?}");
        assert_eq!(parsed.kind, CaptureKind::Task, "{raw:?}");

        let edited = editor(raw);
        assert_eq!(edited.mode, EditorMode::Task, "{raw:?}");
        assert!(edited.needs.is_empty(), "{raw:?}: {:?}", edited.needs);
        assert_eq!(edited.body, raw, "{raw:?}");
        assert!(edited.spans.is_empty(), "{raw:?}: {:?}", edited.spans);
        assert!(edited.diagnostics.is_empty(), "{raw:?}");
        for cursor in 0..=raw.len() {
            assert_eq!(field(raw, cursor), None, "{raw:?}@{cursor}");
        }
    }
}

#[test]
fn slash_drafts_take_the_same_destinations_as_other_tasks() {
    for text in ["/fix", "//cash"] {
        let routed = execute(&format!("{text} @work")).expect("local route");
        assert_eq!(routed.route.as_deref(), Some("work"), "{text}");
        assert_eq!(routed.body, text);

        let declared =
            execute(&format!("@@work\n{text}")).expect("draft-wide route");
        assert_eq!(declared.route.as_deref(), Some("work"), "{text}");
        assert_eq!(declared.body, text);

        let forced = parse_capture_text_with_options(
            text,
            Some("work"),
            None,
            &CaptureParseOptions::routing_off(),
        )
        .expect("forced route");
        assert_eq!(forced.route.as_deref(), Some("work"), "{text}");

        let parented =
            execute(&format!("{text}\n- child")).expect("child bullet");
        assert_eq!(parented.body, text);
        assert_eq!(sub_bullet_bodies(&parented.sub_bullets), vec!["child"]);
    }
}
