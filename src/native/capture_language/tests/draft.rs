//! Draft splitting and authored-child tests.

use super::super::draft::*;
use super::super::editor_model::*;
use super::super::model::*;
use super::*;

#[test]
fn split_physical_lines_treats_lf_crlf_and_bare_cr_as_terminators() {
    assert_eq!(line_texts("a\nb"), vec!["a", "b"]);
    assert_eq!(line_texts("a\r\nb"), vec!["a", "b"]);
    assert_eq!(line_texts("a\rb"), vec!["a", "b"]);
    assert_eq!(line_texts("a\r\n\rb\n\r\nc"), vec!["a", "", "b", "", "c"]);
}

#[test]
fn split_physical_lines_drops_only_one_trailing_terminator() {
    assert_eq!(line_texts("a\n"), vec!["a"]);
    assert_eq!(line_texts("a\r\n"), vec!["a"]);
    assert_eq!(line_texts("a\n\n"), vec!["a", ""]);
    assert_eq!(line_texts(""), Vec::<&str>::new());
}

#[test]
fn split_physical_lines_reports_byte_offsets_excluding_terminators() {
    let raw = "ab\r\ncd\nef";
    let lines = split_physical_lines(raw);
    assert_eq!(
        lines
            .iter()
            .map(|line| (line.text, line.start, line.end))
            .collect::<Vec<_>>(),
        vec![("ab", 0, 2), ("cd", 4, 6), ("ef", 7, 9)]
    );
    for line in &lines {
        assert_eq!(&raw[line.start..line.end], line.text);
    }
}

#[test]
fn split_capture_draft_reports_ranges_and_ignores_separator_runs() {
    let raw = " \nfirst\n- child\n\n\nsecond @work\r\n\r\nthird";
    let items = split_capture_draft(raw).items;
    let summaries = items
        .iter()
        .map(|item| {
            (
                item.index,
                item.line_start,
                item.line_end,
                &raw[item.start..item.end],
            )
        })
        .collect::<Vec<_>>();

    assert_eq!(
        summaries,
        vec![
            (0, 2, 3, "first\n- child"),
            (1, 6, 6, "second @work"),
            (2, 8, 8, "third"),
        ]
    );
}

#[test]
fn authored_line_classifier_accepts_first_level_and_nested_items() {
    for (raw, body, depth, body_start) in [
        ("- body", "body", AuthoredDepth::FIRST, 2),
        ("* body", "body", AuthoredDepth::FIRST, 2),
        ("+ body", "body", AuthoredDepth::FIRST, 2),
        ("-\tbody", "body", AuthoredDepth::FIRST, 2),
        ("-   body", "body", AuthoredDepth::FIRST, 4),
        ("  - nested", "nested", AuthoredDepth::NESTED, 4),
        ("  * nested", "nested", AuthoredDepth::NESTED, 4),
        ("  +\tnested", "nested", AuthoredDepth::NESTED, 4),
    ] {
        let line = RawLine {
            text: raw,
            start: 10,
            end: 10 + raw.len(),
        };
        let AuthoredLineClass::Item(item) = classify_authored_line(line) else {
            panic!("expected item for {raw:?}");
        };
        assert_eq!(item.body, body, "{raw}");
        assert_eq!(item.depth, depth, "{raw}");
        assert_eq!(item.body_start, 10 + body_start, "{raw}");
    }
}

#[test]
fn authored_line_classifier_accepts_placeholders_without_items() {
    for raw in [
        "", "   ", "- ", "-\t", "-", " -", "  -", "  - ", "    - ", "    -",
        "   -", "      + ", "      *",
    ] {
        let line = RawLine {
            text: raw,
            start: 0,
            end: raw.len(),
        };
        assert_eq!(
            classify_authored_line(line),
            AuthoredLineClass::EmptyOrPlaceholder,
            "{raw:?}"
        );
    }
}

#[test]
fn authored_line_classifier_rejects_every_other_shape() {
    for raw in [
        "body",
        " - indented",
        "   - too deep",
        "\t- tabbed",
        "-body",
        "#body",
    ] {
        let line = RawLine {
            text: raw,
            start: 0,
            end: raw.len(),
        };
        assert_eq!(
            classify_authored_line(line),
            AuthoredLineClass::Invalid,
            "{raw:?}"
        );
    }
}

fn raw_line(text: &str) -> RawLine<'_> {
    RawLine {
        text,
        start: 0,
        end: text.len(),
    }
}

fn depth(level: u8) -> AuthoredDepth {
    AuthoredDepth::from_level(level).expect("valid level")
}

#[test]
fn authored_line_classifier_reads_every_even_level() {
    for (raw, body, level, body_start) in [
        ("- first", "first", 1, 2),
        ("  - second", "second", 2, 4),
        ("    - third", "third", 3, 6),
        ("    *\tthird", "third", 3, 6),
        ("      + fourth", "fourth", 4, 8),
        ("      -   fourth", "fourth", 4, 10),
    ] {
        let AuthoredLineClass::Item(item) =
            classify_authored_line(raw_line(raw))
        else {
            panic!("expected item for {raw:?}");
        };
        assert_eq!(item.body, body, "{raw:?}");
        assert_eq!(item.depth, depth(level), "{raw:?}");
        assert_eq!(item.depth.level(), level, "{raw:?}");
        assert_eq!(item.body_start, body_start, "{raw:?}");
    }
}

#[test]
fn authored_line_classifier_rejects_odd_tabbed_and_mixed_prefixes() {
    for raw in [
        "   - odd three",
        "     - odd five",
        "\t- tab",
        "\t\t- tabs",
        "  \t- spaces then tab",
        "\t  - tab then spaces",
        "    \t- four spaces then tab",
        "    -body",
    ] {
        assert_eq!(
            classify_authored_line(raw_line(raw)),
            AuthoredLineClass::Invalid,
            "{raw:?}"
        );
    }
}

#[test]
fn capped_authored_line_classifier_refuses_levels_past_the_cap() {
    // The two-level cap is exactly the original two-level classifier.
    for (raw, expected) in [
        ("- first", Some(1)),
        ("  - second", Some(2)),
        ("    - third", None),
        ("      - fourth", None),
        // A marker-only row past the cap is not a placeholder.
        ("    - ", None),
        ("      -", None),
    ] {
        let class = classify_authored_line_capped(raw_line(raw), TWO_LEVEL_CAP);
        match expected {
            Some(level) => {
                let AuthoredLineClass::Item(item) = class else {
                    panic!("expected item for {raw:?}: {class:?}");
                };
                assert_eq!(item.depth, depth(level), "{raw:?}");
            }
            None => {
                assert_eq!(class, AuthoredLineClass::Invalid, "{raw:?}");
            }
        }
    }
    for raw in ["", "   ", "- ", "-", " -", "  -", "  - "] {
        assert_eq!(
            classify_authored_line_capped(raw_line(raw), TWO_LEVEL_CAP),
            AuthoredLineClass::EmptyOrPlaceholder,
            "{raw:?}"
        );
    }
    let AuthoredLineClass::Item(third) =
        classify_authored_line_capped(raw_line("    - third"), 3)
    else {
        panic!("level 3 fits a cap of 3");
    };
    assert_eq!(third.depth, depth(3));
    assert_eq!(
        classify_authored_line_capped(raw_line("      - fourth"), 3),
        AuthoredLineClass::Invalid
    );
}

#[test]
fn authored_line_classifier_bounds_levels_at_the_sanity_limit() {
    let deepest = format!(
        "{}- deepest",
        "  ".repeat(usize::from(AuthoredDepth::MAX_LEVEL) - 1)
    );
    let AuthoredLineClass::Item(item) =
        classify_authored_line(raw_line(&deepest))
    else {
        panic!("level {} is admitted", AuthoredDepth::MAX_LEVEL);
    };
    assert_eq!(item.depth.level(), AuthoredDepth::MAX_LEVEL);
    assert_eq!(item.body, "deepest");

    let too_deep = format!(
        "{}- too deep",
        "  ".repeat(usize::from(AuthoredDepth::MAX_LEVEL))
    );
    assert_eq!(
        classify_authored_line(raw_line(&too_deep)),
        AuthoredLineClass::Invalid
    );
    // A prefix past any `u8` level stays invalid instead of wrapping.
    let huge = format!("{}- huge", " ".repeat(600));
    assert_eq!(
        classify_authored_line(raw_line(&huge)),
        AuthoredLineClass::Invalid
    );
}

#[test]
fn authored_depth_levels_and_predicates() {
    assert_eq!(AuthoredDepth::FIRST.level(), 1);
    assert_eq!(AuthoredDepth::NESTED.level(), 2);
    assert_eq!(AuthoredDepth::from_level(1), Some(AuthoredDepth::FIRST));
    assert_eq!(AuthoredDepth::from_level(2), Some(AuthoredDepth::NESTED));
    assert_eq!(AuthoredDepth::from_level(0), None);
    assert_eq!(
        AuthoredDepth::from_level(AuthoredDepth::MAX_LEVEL + 1),
        None
    );
    assert!(AuthoredDepth::FIRST.is_first());
    assert!(!AuthoredDepth::FIRST.is_nested());
    assert!(AuthoredDepth::NESTED.is_nested());
    assert!(depth(3).is_nested());
    assert!(!depth(3).is_first());
    assert_eq!(depth(3).indent_units(), 3);
    assert_eq!(depth(3).shallower(), AuthoredDepth::NESTED);
    assert_eq!(AuthoredDepth::NESTED.shallower(), AuthoredDepth::FIRST);
    assert_eq!(AuthoredDepth::FIRST.shallower(), AuthoredDepth::FIRST);
    assert!(AuthoredDepth::FIRST < AuthoredDepth::NESTED);
    assert!(AuthoredDepth::NESTED < depth(3));
}

#[test]
fn every_note_host_nests_bullets_at_any_depth() {
    // The bullets under each item, as both parsers read them.
    for (raw, depths) in [
        (
            "Task\n- a\n  - b\n    - c\n      - d\n- e",
            vec![1, 2, 3, 4, 1],
        ),
        ("@work T\n- a\n  - b\n    - c\n      - d", vec![1, 2, 3, 4]),
        ("@work^id T\n- a\n  - b\n    - c", vec![1, 2, 3]),
        ("@work:id T\n- a\n  - b\n    - c", vec![1, 2, 3]),
        (
            "@work+abc\n- a\n  - b\n    - c\n      - d",
            vec![1, 2, 3, 4],
        ),
        ("@work+abc note\n- a\n  - b\n    - c", vec![1, 2, 3]),
        ("@work+abc [ ] req\n- a\n  - b\n    - c", vec![1, 2, 3]),
        ("@work+abc#notes\n- a\n  - b\n    - c", vec![1, 2, 3]),
        (
            "@work+abc\n- **Benefits**\n  - a\n    - b\n      - c",
            vec![1, 2, 3, 4],
        ),
        ("@work:abc\n- a\n  - b\n    - c", vec![1, 2, 3]),
        ("^work:abc\n- a\n  - b\n    - c", vec![1, 2, 3]),
        ("@work^ship@ Ship\n- a\n  - b\n    - c", vec![1, 2, 3]),
        (
            "@work^ship@ Ship\n- **Ideas**\n  - a\n    - b",
            vec![1, 2, 3],
        ),
        ("@work#Ideas note\n- a\n  - b\n    - c", vec![1, 2, 3]),
        ("note %n\n- a\n  - b\n    - c", vec![1, 2, 3]),
        ("@work\n- T\n  - a\n    - b\n      - c", vec![1, 2, 3]),
        ("@work#Ideas\n- T\n  - a\n    - b\n      - c", vec![1, 2, 3]),
    ] {
        let draft = execute_draft(raw).expect(raw);
        assert_eq!(
            sub_bullet_depths(&draft.items[0].parsed.sub_bullets),
            depths,
            "{raw:?}"
        );
        let parsed = editor(raw);
        assert!(
            parsed.diagnostics.is_empty(),
            "{raw:?}: {:?}",
            parsed.diagnostics
        );
        assert_eq!(
            sub_bullet_depths(&parsed.items[0].sub_bullets),
            depths,
            "{raw:?}"
        );
    }
}

#[test]
fn execution_renders_authored_children_in_source_order() {
    let parsed = execute("@work parent line\n- first child\n- second child")
        .expect("parse");
    assert_eq!(parsed.body, "parent line");
    assert_eq!(parsed.route.as_deref(), Some("work"));
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec!["first child", "second child"]
    );
    assert_eq!(sub_bullet_depths(&parsed.sub_bullets), vec![1, 1]);
}

#[test]
fn execution_tracks_nested_children_under_the_nearest_first_level_owner() {
    let parsed = execute(
        "@work parent line\n- first child\n  - first detail\n- second child\n  - second detail",
    )
    .expect("parse");
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec![
            "first child",
            "first detail",
            "second child",
            "second detail"
        ]
    );
    assert_eq!(sub_bullet_depths(&parsed.sub_bullets), vec![1, 2, 1, 2]);
}

#[test]
fn execution_nested_placeholders_do_not_require_or_clear_an_owner() {
    let parsed =
        execute("parent\n  - \n- first child\n  -\n  - detail").expect("parse");
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec!["first child", "detail"]
    );
    assert_eq!(sub_bullet_depths(&parsed.sub_bullets), vec![1, 2]);
}

#[test]
fn execution_treats_crlf_and_bare_cr_children_like_lf() {
    for raw in [
        "@work parent\n- child one\n- child two",
        "@work parent\r\n- child one\r\n- child two",
        "@work parent\r- child one\r- child two",
    ] {
        let parsed = execute(raw).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(parsed.body, "parent");
        assert_eq!(
            sub_bullet_bodies(&parsed.sub_bullets),
            vec!["child one", "child two"],
            "{raw}"
        );
        assert_eq!(sub_bullet_depths(&parsed.sub_bullets), vec![1, 1]);
    }
}

#[test]
fn execution_skips_placeholder_child_lines() {
    let parsed = execute("parent\n- real child\n- \n-\t\n").expect("parse");
    assert_eq!(sub_bullet_bodies(&parsed.sub_bullets), vec!["real child"]);
}

#[test]
fn execution_single_item_parser_rejects_blank_line_batches() {
    let error = execute("parent\n\nsecond item").unwrap_err();
    assert_eq!(
        error,
        "capture text contains multiple blank-line-separated items"
    );
}

#[test]
fn execution_batch_parser_prefixes_item_and_line_context() {
    let error = parse_capture_draft_with_options(
        "parent\n\nsecond\n  - orphan",
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .unwrap_err();
    assert_eq!(
        error,
        "capture item 2 starting on line 3: capture line 4 is a nested bullet but has no preceding first-level authored bullet to attach to"
    );
}

#[test]
fn execution_rejects_oddly_indented_child_lines() {
    let error = execute("parent\n   - too deep").unwrap_err();
    assert_eq!(
        error,
        "capture line 2 must be a bullet using \"-\", \"*\", or \"+\" followed by \
a space or tab, indented two spaces per level, or be left blank"
    );
}

#[test]
fn execution_rejects_orphaned_nested_child_lines() {
    let error = execute("parent\n  - orphan").unwrap_err();
    assert_eq!(
        error,
        "capture line 2 is a nested bullet but has no preceding first-level \
authored bullet to attach to"
    );
}

#[test]
fn execution_rejects_nonbullet_continuation_prose() {
    let error =
        execute("parent\n- real child\ncontinuation prose").unwrap_err();
    assert!(error.contains("capture line 3"), "{error}");
}

#[test]
fn execution_rejects_a_child_emptied_by_marker_removal() {
    let error = execute("parent\n- %s1").unwrap_err();
    assert_eq!(
        error,
        "capture line 2 has no text left after its capture markers \
were removed"
    );

    let error = execute("parent\n- %p2\n- @work").unwrap_err();
    assert_eq!(
        error,
        "capture line 2 has no text left after its capture markers \
were removed"
    );
}

#[test]
fn execution_composes_a_trailing_marker_from_any_child_line() {
    let parsed = execute(
        "Prepare the launch review\n- Confirm the owner\n- Attach the checklist @work %p1 %s2",
    )
    .expect("parse");
    assert_eq!(parsed.body, "Prepare the launch review");
    assert_eq!(parsed.route.as_deref(), Some("work"));
    assert_eq!(parsed.priority_level, Some(1));
    assert_eq!(parsed.scheduled_offset, Some(2));
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec!["Confirm the owner", "Attach the checklist"]
    );
    assert_eq!(sub_bullet_depths(&parsed.sub_bullets), vec![1, 1]);
}

#[test]
fn execution_rejects_duplicate_route_markers_across_lines() {
    let error = execute("@work parent\n- child @home").unwrap_err();
    assert!(error.contains("route/mode marker"), "{error}");
    assert!(error.contains("only one line"), "{error}");
}

#[test]
fn execution_rejects_duplicate_schedule_priority_and_clip_markers_across_lines()
{
    assert!(execute("@work parent %s1\n- child %s2")
        .unwrap_err()
        .contains("directive (%s)"));
    assert!(execute("@work parent %p1\n- child %p2")
        .unwrap_err()
        .contains("directive (%p)"));
    // `%c` is content scoped: each line owns its own site.
    let parsed = execute("@work parent %c\n- child %c").expect("two sites");
    assert_eq!(parsed.clip, Some(ClipRequest::current()));
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].clip, Some(ClipRequest::current()));
}

#[test]
fn execution_allows_the_same_marker_kind_once_across_the_whole_draft() {
    let parsed =
        execute("parent %s1\n- child one\n- child two %p3").expect("parse");
    assert_eq!(parsed.scheduled_offset, Some(1));
    assert_eq!(parsed.priority_level, Some(3));
}

#[test]
fn execution_treats_bare_dollar_as_priority_level_one() {
    for raw in [
        "foo bar baz @bob %p1",
        "foo bar baz @bob %p",
        "foo bar baz %p @bob",
        "foo bar baz %p %s3 @bob",
        "foo bar baz %p2 %c @bob",
        "foo bar baz &dep:id %p @bob",
    ] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(parsed.body, "foo bar baz", "{raw}");
        assert_eq!(parsed.route.as_deref(), Some("bob"), "{raw}");
        match raw {
            raw if raw.contains("%p2") => {
                assert_eq!(parsed.priority_level, Some(2), "{raw}");
            }
            _ => assert_eq!(parsed.priority_level, Some(1), "{raw}"),
        }
        if raw.contains("%s3") {
            assert_eq!(parsed.scheduled_offset, Some(3), "{raw}");
        }
    }

    let parsed = execute("foo bar baz\n- more %p").expect("parse");
    assert_eq!(parsed.body, "foo bar baz");
    assert_eq!(parsed.priority_level, Some(1));
    assert_eq!(sub_bullet_bodies(&parsed.sub_bullets), vec!["more"]);

    let error = execute("parent %p\n- child %p2").unwrap_err();
    assert!(error.contains("directive (%p)"), "{error}");
}

#[test]
fn execution_refuses_retired_priority_markers() {
    let message =
        "`p:2` is retired — write `%p2` for priority level 2 (a bare `%p` means `%p1`)";
    for raw in [
        "foo p:2",
        "foo p:2 @bob",
        "foo @bob p:2 %s1",
        "foo\n- child p:2",
    ] {
        let error = execute(raw).unwrap_err();
        assert_eq!(error, message, "{raw}");
    }
    let parsed = execute("foo p:x").expect("malformed p: stays literal");
    assert_eq!(parsed.body, "foo p:x");
    assert!(parsed.priority_level.is_none());
}

#[test]
fn execution_unescapes_terminal_priority_dollar_amounts() {
    let parsed = execute("Pay Bob \\$3").expect("parse");
    assert_eq!(parsed.body, "Pay Bob $3");
    assert!(parsed.priority_level.is_none());

    let parsed = execute("Pay Bob \\$3 %p2 @cash").expect("parse");
    assert_eq!(parsed.body, "Pay Bob $3");
    assert_eq!(parsed.priority_level, Some(2));
    assert_eq!(parsed.route.as_deref(), Some("cash"));

    let parsed = execute("cost \\$3 today").expect("parse");
    assert_eq!(parsed.body, "cost \\$3 today");
    assert!(parsed.priority_level.is_none());

    let parsed = execute("Pay $3 to Bob").expect("parse");
    assert_eq!(parsed.body, "Pay $3 to Bob");
    assert!(parsed.priority_level.is_none());
}

#[test]
fn execution_preserves_unicode_child_bodies() {
    let parsed = execute("café parent\n- \u{1f680} launch\n- \u{e9}tude")
        .expect("parse");
    assert_eq!(parsed.body, "café parent");
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec!["\u{1f680} launch", "\u{e9}tude"]
    );
}

#[test]
fn execution_forced_route_keeps_child_markers_literal() {
    let parsed = parse_capture_text_with_options(
        "parent\n- child @home",
        Some("work"),
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect("parse");
    assert_eq!(parsed.route.as_deref(), Some("work"));
    assert_eq!(sub_bullet_bodies(&parsed.sub_bullets), vec!["child @home"]);
}

#[test]
fn editor_reports_sub_bullets_for_a_multiline_draft() {
    let parse = editor("@work parent\n- first child\n- second child");
    assert_eq!(parse.body, "parent");
    assert_eq!(parse.route.as_deref(), Some("work"));
    assert_eq!(
        sub_bullet_bodies(&parse.sub_bullets),
        vec!["first child", "second child"]
    );
    assert_eq!(sub_bullet_depths(&parse.sub_bullets), vec![1, 1]);
    assert!(parse.diagnostics.is_empty());
}

#[test]
fn editor_reports_nested_sub_bullets_and_depths() {
    let parse = editor(
        "@work parent\n- first child\n  - first detail\n- second child\n  - second detail",
    );
    assert_eq!(
        sub_bullet_bodies(&parse.sub_bullets),
        vec![
            "first child",
            "first detail",
            "second child",
            "second detail"
        ]
    );
    assert_eq!(sub_bullet_depths(&parse.sub_bullets), vec![1, 2, 1, 2]);
    assert!(parse.diagnostics.is_empty());
}

#[test]
fn editor_diagnoses_an_invalid_child_line_without_failing() {
    let parse = editor("parent\n   - nested");
    assert_eq!(parse.body, "parent");
    assert!(parse.sub_bullets.is_empty());
    assert_eq!(codes(&parse), vec!["invalid_child_line"]);
    let raw = "parent\n   - nested";
    let expected_start = raw.find("   - nested").expect("line 2 offset");
    assert_eq!(
        parse.diagnostics[0].range,
        Some((expected_start, raw.len()))
    );
}

#[test]
fn editor_diagnoses_an_orphaned_nested_child_without_failing() {
    let raw = "parent\n  - orphan";
    let parse = editor(raw);
    assert_eq!(parse.body, "parent");
    assert!(parse.sub_bullets.is_empty());
    assert_eq!(codes(&parse), vec!["orphaned_nested_bullet"]);
    let expected_start = raw.find("  - orphan").expect("line 2 offset");
    assert_eq!(
        parse.diagnostics[0].range,
        Some((expected_start, raw.len()))
    );
}

#[test]
fn editor_diagnoses_a_child_emptied_by_marker_removal() {
    let raw = "parent\n- %s1";
    let parse = editor(raw);
    assert!(parse.sub_bullets.is_empty());
    assert_eq!(codes(&parse), vec!["empty_child_after_markers"]);
    let line2_start = raw.find("- %s1").expect("line 2 offset");
    assert_eq!(parse.diagnostics[0].range, Some((line2_start, raw.len())));
}

#[test]
fn editor_diagnoses_duplicate_markers_across_lines_but_keeps_the_first() {
    let parse = editor("@work parent\n- child @home");
    assert_eq!(parse.route.as_deref(), Some("work"));
    assert_eq!(codes(&parse), vec!["duplicate_capture_marker"]);
    assert!(
        parse.diagnostics[0].message.contains("route/mode marker"),
        "{:?}",
        parse.diagnostics
    );

    let parse = editor("parent %s1\n- child %s2");
    assert_eq!(codes(&parse), vec!["duplicate_capture_marker"]);
    assert!(parse.diagnostics[0].message.contains("directive (%s)"));
}

#[test]
fn editor_child_line_markers_extend_spans_with_absolute_offsets() {
    let raw = "parent\n- child @work";
    let parse = editor(raw);
    assert_eq!(parse.route.as_deref(), Some("work"));
    let route_span = parse
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::Route)
        .expect("route span");
    assert_eq!(&raw[route_span.start..route_span.end], "@work");
}

#[test]
fn editor_placeholder_child_lines_produce_no_sub_bullet_or_diagnostic() {
    let parse = editor("parent\n- real child\n- \n");
    assert_eq!(sub_bullet_bodies(&parse.sub_bullets), vec!["real child"]);
    assert!(parse.diagnostics.is_empty());
}

#[test]
fn editor_child_line_alone_can_resolve_the_capture_mode() {
    // The parent has no marker of its own; the child's trailing marker
    // becomes the whole capture's mode, exactly like execution.
    let parse = editor("plain parent\n- do it @dev:focus-1");
    assert_eq!(parse.mode, EditorMode::PomodoroTask);
    assert_eq!(parse.route.as_deref(), Some("dev"));
    assert_eq!(parse.block_id.as_deref(), Some("focus-1"));
    assert_eq!(sub_bullet_bodies(&parse.sub_bullets), vec!["do it"]);
}

#[test]
fn percent_task_directives_apply_at_either_edge() {
    let scheduled = execute("%s3 Buy milk @home").expect("leading schedule");
    assert_eq!(scheduled.body, "Buy milk");
    assert_eq!(scheduled.route.as_deref(), Some("home"));
    assert_eq!(scheduled.scheduled_offset, Some(3));

    let priority = execute("@home %p2 Buy milk").expect("priority after route");
    assert_eq!(priority.body, "Buy milk");
    assert_eq!(priority.route.as_deref(), Some("home"));
    assert_eq!(priority.priority_level, Some(2));

    let snoozed = execute("Buy milk %z1530 @home").expect("trailing snooze");
    assert_eq!(snoozed.body, "Buy milk");
    assert_eq!(snoozed.route.as_deref(), Some("home"));
    assert_eq!(
        snoozed.snooze.as_ref().map(|snooze| snooze.raw.as_str()),
        Some("1530")
    );
}

#[test]
fn execution_rejects_duplicate_global_declarations_by_line() {
    let error = parse_capture_draft_with_options(
        "@@foo\nBuy milk @@bar",
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .unwrap_err();
    assert!(error.contains("duplicate global destination"), "{error}");
    assert!(error.contains("line 1"), "{error}");
    assert!(error.contains("line 2"), "{error}");
}
