//! Editor span and diagnostic tests.

use super::super::editor_model::*;
use super::super::line::*;
use super::super::markers::*;
use super::super::model::*;
use super::*;

#[test]
fn tokenizer_records_half_open_byte_spans() {
    let tokens = tokenize_with_spans("  buy   milk  ");
    assert_eq!(
        tokens
            .iter()
            .map(|token| (token.text, token.start, token.end))
            .collect::<Vec<_>>(),
        vec![("buy", 2, 5), ("milk", 8, 12)]
    );
}

#[test]
fn tokenizer_keeps_multibyte_and_crlf_offsets_on_char_boundaries() {
    // "café" is 5 bytes, the emoji is 4, and the combining acute in
    // "e\u{301}" adds 2 more; every span must still slice cleanly.
    let raw = "caf\u{e9} \u{1f680}\r\ne\u{301}tude\ts:1";
    let tokens = tokenize_with_spans(raw);
    let observed: Vec<(&str, usize, usize)> = tokens
        .iter()
        .map(|token| (token.text, token.start, token.end))
        .collect();
    assert_eq!(
        observed,
        vec![
            ("caf\u{e9}", 0, 5),
            ("\u{1f680}", 6, 10),
            ("e\u{301}tude", 12, 19),
            ("s:1", 20, 23),
        ]
    );
    for token in &tokens {
        assert!(raw.is_char_boundary(token.start));
        assert!(raw.is_char_boundary(token.end));
        assert_eq!(&raw[token.start..token.end], token.text);
    }
    // Spans stay ordered and never overlap.
    for pair in tokens.windows(2) {
        assert!(pair[0].end <= pair[1].start);
    }
}

#[test]
fn editor_spans_use_original_byte_offsets_after_multibyte_text() {
    let raw = "caf\u{e9} run \u{1f680} @Cash+goog-exit";
    let parse = editor(raw);
    assert_eq!(parse.body, "caf\u{e9} run \u{1f680}");
    assert_eq!(parse.mode, EditorMode::SubBullet);
    assert_eq!(
        ranges(&parse),
        vec![
            (15, 20, SpanKind::SubBulletRoute),
            (21, 30, SpanKind::SubBulletBlockId),
        ]
    );
    for span in &parse.spans {
        assert!(raw.is_char_boundary(span.start));
        assert!(raw.is_char_boundary(span.end));
    }
}

#[test]
fn plan_worked_example_matches_documented_offsets() {
    let raw = "Call bank @Cash+";
    let parse = editor(raw);
    assert_eq!(parse.body, "Call bank");
    assert_eq!(parse.mode, EditorMode::Incomplete);
    assert_eq!(parse.route.as_deref(), Some("cash"));
    assert_eq!(parse.needs, vec![Need::Task]);
    assert_eq!(
        ranges(&parse),
        vec![
            (10, 15, SpanKind::SubBulletRoute),
            (15, 16, SpanKind::InteractivePlaceholder),
        ]
    );
    assert_eq!(&raw[10..15], "@Cash");
    assert_eq!(&raw[15..16], "+");
}

/// Every recognized sealed offer keeps `pomodoro_project_note` and puts the
/// offer modifier on its marker, route/ID, and placeholder spans while a
/// missing route, ID, or name stays a need; a name keeps no modifier. Spans
/// are byte-exact after non-ASCII text and never overlap.
#[test]
fn incomplete_sealed_offers_keep_offer_modifiers_and_byte_exact_spans() {
    use ProjectNoteForm::Offer;
    // "café " is 6 bytes, so a trailing token starts at byte 6.
    let cases: &[(
        &str,
        &[(usize, usize, SpanKind, Option<ProjectNoteForm>)],
        &[Need],
    )] = &[
        (
            "café @:pkt@",
            &[
                (6, 8, SpanKind::InteractivePlaceholder, Some(Offer)),
                (8, 11, SpanKind::PomodoroBlockId, Some(Offer)),
                (11, 12, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
            ],
            &[Need::Route],
        ),
        (
            "café @:pkt@#admin",
            &[
                (6, 8, SpanKind::InteractivePlaceholder, Some(Offer)),
                (8, 11, SpanKind::PomodoroBlockId, Some(Offer)),
                (11, 12, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (13, 18, SpanKind::PomodoroName, None),
            ],
            &[Need::Route],
        ),
        (
            "café @:pkt@#\"Lit Name\"",
            &[
                (6, 8, SpanKind::InteractivePlaceholder, Some(Offer)),
                (8, 11, SpanKind::PomodoroBlockId, Some(Offer)),
                (11, 12, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (13, 23, SpanKind::PomodoroName, None),
            ],
            &[Need::Route],
        ),
        (
            "café @:pkt@#",
            &[
                (6, 8, SpanKind::InteractivePlaceholder, Some(Offer)),
                (8, 11, SpanKind::PomodoroBlockId, Some(Offer)),
                (11, 12, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (12, 13, SpanKind::InteractivePlaceholder, None),
            ],
            &[Need::Route, Need::PomodoroName],
        ),
        (
            "café @cash:@",
            &[
                (6, 11, SpanKind::PomodoroRoute, Some(Offer)),
                (11, 12, SpanKind::InteractivePlaceholder, Some(Offer)),
                (12, 13, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
            ],
            &[Need::PomodoroId],
        ),
        (
            "café @cash:@#bugs",
            &[
                (6, 11, SpanKind::PomodoroRoute, Some(Offer)),
                (11, 12, SpanKind::InteractivePlaceholder, Some(Offer)),
                (12, 13, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (14, 18, SpanKind::PomodoroName, None),
            ],
            &[Need::PomodoroId],
        ),
        (
            "café @cash:@#",
            &[
                (6, 11, SpanKind::PomodoroRoute, Some(Offer)),
                (11, 12, SpanKind::InteractivePlaceholder, Some(Offer)),
                (12, 13, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (13, 14, SpanKind::InteractivePlaceholder, None),
            ],
            &[Need::PomodoroId, Need::PomodoroName],
        ),
        (
            "café @cash:pkt@#",
            &[
                (6, 11, SpanKind::PomodoroRoute, Some(Offer)),
                (11, 12, SpanKind::ProjectNoteSeparator, Some(Offer)),
                (12, 15, SpanKind::PomodoroBlockId, Some(Offer)),
                (15, 16, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (16, 17, SpanKind::InteractivePlaceholder, None),
            ],
            &[Need::PomodoroName],
        ),
        (
            "café @cash:pkt@#\"Lit Na",
            &[
                (6, 11, SpanKind::PomodoroRoute, Some(Offer)),
                (11, 12, SpanKind::ProjectNoteSeparator, Some(Offer)),
                (12, 15, SpanKind::PomodoroBlockId, Some(Offer)),
                (15, 16, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (17, 24, SpanKind::PomodoroName, None),
            ],
            &[Need::PomodoroName],
        ),
        (
            "café @:@#bugs",
            &[
                (6, 8, SpanKind::InteractivePlaceholder, Some(Offer)),
                (8, 9, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (10, 14, SpanKind::PomodoroName, None),
            ],
            &[Need::Route, Need::PomodoroId],
        ),
        // Leading placement: the marker is the first token of the item.
        (
            "@:pkt@#admin Finish café",
            &[
                (0, 2, SpanKind::InteractivePlaceholder, Some(Offer)),
                (2, 5, SpanKind::PomodoroBlockId, Some(Offer)),
                (5, 6, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (7, 12, SpanKind::PomodoroName, None),
            ],
            &[Need::Route],
        ),
        (
            "@cash:@#bugs Finish café",
            &[
                (0, 5, SpanKind::PomodoroRoute, Some(Offer)),
                (5, 6, SpanKind::InteractivePlaceholder, Some(Offer)),
                (6, 7, SpanKind::ProjectNoteOfferMarker, Some(Offer)),
                (8, 12, SpanKind::PomodoroName, None),
            ],
            &[Need::PomodoroId],
        ),
    ];

    for (raw, expected, needs) in cases {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroProjectNote, "{raw}");
        assert_eq!(parse.needs, needs.to_vec(), "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
        let observed: Vec<_> = parse
            .spans
            .iter()
            .map(|span| (span.start, span.end, span.kind, span.project_note))
            .collect();
        assert_eq!(&observed, expected, "{raw}");
        for span in &parse.spans {
            assert!(raw.is_char_boundary(span.start), "{raw}");
            assert!(raw.is_char_boundary(span.end), "{raw}");
            assert!(span.start < span.end, "{raw}");
        }
        for pair in parse.spans.windows(2) {
            assert!(pair[0].end <= pair[1].start, "{raw}");
        }
    }
}

#[test]
fn editor_reports_terminal_marker_spans() {
    let raw = "body %p2 %s1 %c @groceries";
    let parse = editor(raw);
    assert_eq!(parse.body, "body");
    assert_eq!(parse.mode, EditorMode::Task);
    assert_eq!(parse.route.as_deref(), Some("groceries"));
    assert_eq!(
        ranges(&parse),
        vec![
            (5, 8, SpanKind::Priority),
            (9, 12, SpanKind::Schedule),
            (13, 15, SpanKind::Directive),
            (16, 26, SpanKind::Route),
        ]
    );
}

#[test]
fn editor_reports_bare_dollar_as_a_priority_span() {
    let raw = "body %p @bob";
    let parse = editor(raw);
    assert_eq!(parse.body, "body");
    assert_eq!(parse.route.as_deref(), Some("bob"));
    assert_eq!(
        ranges(&parse),
        vec![(5, 7, SpanKind::Priority), (8, 12, SpanKind::Route)]
    );
    assert!(parse.diagnostics.is_empty());
}

#[test]
fn editor_reports_retired_priority_markers() {
    let raw = "foo p:2 @bob";
    let parse = editor(raw);
    assert_eq!(codes(&parse), vec!["retired_priority_marker"]);
    assert_eq!(
        parse.diagnostics[0].message,
        "`p:2` is retired — write `%p2` for priority level 2 (a bare `%p` means `%p1`)"
    );
    assert_eq!(parse.diagnostics[0].range, Some((4, 7)));
    assert!(!span_kinds(&parse).contains(&SpanKind::Priority));
}

#[test]
fn editor_unescapes_terminal_priority_dollar_amounts() {
    let parse = editor("Pay Bob \\$3");
    assert_eq!(parse.body, "Pay Bob $3");
    assert!(!span_kinds(&parse).contains(&SpanKind::Priority));
    assert!(parse.diagnostics.is_empty());

    let parse = editor("Pay Bob \\$3 %p2 @cash");
    assert_eq!(parse.body, "Pay Bob $3");
    assert_eq!(parse.route.as_deref(), Some("cash"));
    assert!(span_kinds(&parse).contains(&SpanKind::Priority));
}

#[test]
fn editor_reports_invalid_components_as_diagnostics() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "Body @bad.route+id",
            "invalid_sub_bullet_route",
            SUB_BULLET_ROUTE_ERROR,
        ),
        (
            "Body @dev+bad.id",
            "invalid_sub_bullet_block_id",
            SUB_BULLET_BLOCK_ID_ERROR,
        ),
        (
            "Body @dev+id#bad_id",
            "invalid_drawer",
            INVALID_DRAWER_ERROR,
        ),
        (
            "Body @dev+id#req^x",
            "invalid_drawer",
            INVALID_DRAWER_ERROR,
        ),
        (
            "Body @dev+id#req:x",
            "invalid_drawer",
            INVALID_DRAWER_ERROR,
        ),
        (
            "Body @dev+id#req+x",
            "invalid_drawer",
            INVALID_DRAWER_ERROR,
        ),
        (
            "Body @dev+id#req#x",
            "invalid_drawer",
            INVALID_DRAWER_ERROR,
        ),
        (
            "Body @bad.route^id",
            "invalid_task_block_id_route",
            TASK_BLOCK_ID_ROUTE_ERROR,
        ),
        (
            "Body @dev^bad.id",
            "invalid_task_block_id",
            TASK_BLOCK_ID_ERROR,
        ),
        (
            "Body @dev^bad.id+",
            "invalid_task_block_id",
            TASK_BLOCK_ID_ERROR,
        ),
        (
            "Body @dev^id@!",
            "invalid_task_block_id",
            TASK_BLOCK_ID_ERROR,
        ),
        (
            "Body @dev^focus-123#bugs@",
            "invalid_project_note_marker",
            "put the project-note `@` right after the block ID: `@dev^focus-123@#bugs` (an `@` after `#bugs` would be part of the Pomodoro name)",
        ),
        (
            "Body @bad.route:id",
            "invalid_pomodoro_route",
            POMODORO_ROUTE_ERROR,
        ),
        (
            "Body @dev:bad.id",
            "invalid_pomodoro_block_id",
            POMODORO_BLOCK_ID_ERROR,
        ),
        (
            "Body @dev:id#bad_id",
            "invalid_pomodoro_name",
            POMODORO_NAME_ERROR,
        ),
        (
            "Body @dev:id#req^x",
            "invalid_pomodoro_name",
            POMODORO_NAME_ERROR,
        ),
        (
            "Body @dev:bad.id+",
            "retired_project_note_marker",
            "`@dev:bad.id+` is retired: a project note is sealed with `@`. Write `@dev:bad.id@` to choose which of its tasks to link, or `@dev^bad.id@` to link none (`@dev+bad.id` adds a sub-bullet under that task)",
        ),
        (
            "Body @cash:goog-exit+#bugs",
            "retired_project_note_marker",
            "`@cash:goog-exit+#bugs` is retired: a project note is sealed with `@`. Write `@cash:goog-exit@#bugs` to choose which of its tasks to link, or `@cash^goog-exit@#bugs` to link none",
        ),
        (
            "Body @dev:id+!",
            "invalid_pomodoro_block_id",
            POMODORO_BLOCK_ID_ERROR,
        ),
    ];

    for (raw, code, message) in cases {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Task, "{raw}");
        assert_eq!(parse.body, "Body", "{raw}");
        assert!(parse.needs.is_empty(), "{raw}");
        assert_eq!(parse.diagnostics.len(), 1, "{raw}");
        let diagnostic = &parse.diagnostics[0];
        assert_eq!(diagnostic.severity, Severity::Error, "{raw}");
        assert_eq!(diagnostic.code, *code, "{raw}");
        assert_eq!(diagnostic.message, *message, "{raw}");
        assert_eq!(diagnostic.range, Some((5, raw.len())), "{raw}");
    }
}

#[test]
fn attached_task_type_after_block_id_is_not_a_project_note_error() {
    let parse = editor("Body @dev^focus-123 #bugs");
    assert_eq!(parse.mode, EditorMode::Task);
    assert_eq!(parse.body, "Body");
    assert!(parse.diagnostics.is_empty());
    assert!(ranges(&parse)
        .iter()
        .any(|(_, _, kind)| *kind == SpanKind::TaskType));
}

#[test]
fn editor_reports_retired_double_colon_as_migration_guidance() {
    for raw in [
        "Body @dev::focus-123",
        "Body @dev::",
        "Body @::focus-123",
        "Body @::",
        "Body @dev::bad.id",
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Task, "{raw}");
        assert_eq!(parse.body, "Body", "{raw}");
        assert_eq!(parse.route, None, "{raw}");
        assert!(parse.needs.is_empty(), "{raw}");
        assert_eq!(
            codes(&parse),
            vec!["retired_task_block_id_marker"],
            "{raw}"
        );
        assert_eq!(
            parse.diagnostics[0].message, RETIRED_DOUBLE_COLON_ERROR,
            "{raw}"
        );
        assert_eq!(parse.diagnostics[0].range, Some((5, raw.len())), "{raw}");
    }
}

#[test]
fn mixed_separators_keep_the_first_family_and_do_not_steal_section_suffixes() {
    let bullet_plus = editor("Jot @notes#time+box");
    assert_eq!(bullet_plus.mode, EditorMode::Bullet);
    assert_eq!(bullet_plus.section.as_deref(), Some("time+box"));
    assert!(bullet_plus.diagnostics.is_empty());

    let bullet_caret = editor("Jot @notes#time^box");
    assert_eq!(bullet_caret.mode, EditorMode::Bullet);
    assert_eq!(bullet_caret.section.as_deref(), Some("time"));
    assert_eq!(bullet_caret.block_id.as_deref(), Some("box"));
    assert!(bullet_caret.diagnostics.is_empty());

    let bullet_colons = editor("Jot @notes#time::box");
    assert_eq!(bullet_colons.mode, EditorMode::Bullet);
    assert_eq!(bullet_colons.section.as_deref(), Some("time::box"));
    assert!(bullet_colons.diagnostics.is_empty());

    let plus_then_hash = editor("Add context @route+bad#section");
    assert_eq!(plus_then_hash.mode, EditorMode::SubBullet);
    assert_eq!(plus_then_hash.block_id.as_deref(), Some("bad"));
    assert_eq!(plus_then_hash.section.as_deref(), Some("section"));
    assert!(plus_then_hash.diagnostics.is_empty());

    let plus_then_colon = editor("Add context @route+bad:id");
    assert_eq!(codes(&plus_then_colon), vec!["invalid_sub_bullet_block_id"]);

    let caret_then_colon = editor("Do work @route^bad:id");
    assert_eq!(codes(&caret_then_colon), vec!["invalid_task_block_id"]);

    let plus_then_caret = editor("Add context @route+id^x");
    assert_eq!(codes(&plus_then_caret), vec!["invalid_sub_bullet_block_id"]);

    let caret_then_plus = editor("Do work @route^id@x");
    assert_eq!(codes(&caret_then_plus), vec!["invalid_project_note_marker"]);

    let colon_then_plus = editor("Do work @route:id+x");
    assert_eq!(codes(&colon_then_plus), vec!["invalid_pomodoro_block_id"]);

    let colon_then_caret = editor("Do work @route:id^x");
    assert_eq!(codes(&colon_then_caret), vec!["invalid_pomodoro_block_id"]);
}

#[test]
fn editor_t_colon_is_ordinary_prose() {
    let parse = editor("Some note t:bar");
    assert!(codes(&parse).is_empty());
    assert_eq!(parse.mode, EditorMode::Task);
    assert_eq!(parse.body, "Some note t:bar");

    let parse = editor("Some note t:bar @foo");
    assert!(codes(&parse).is_empty());
    assert_eq!(parse.body, "Some note t:bar");
    assert_eq!(parse.route.as_deref(), Some("foo"));
}

#[test]
fn editor_leading_marker_wins_over_trailing_marker() {
    let parse = editor("@work buy milk @home");
    assert_eq!(parse.route.as_deref(), Some("work"));
    assert_eq!(parse.body, "buy milk @home");
    assert_eq!(ranges(&parse), vec![(0, 5, SpanKind::Route)]);

    // An invalid prefix is not route-shaped, so the suffix still wins --
    // exactly like `parse_capture_text_with_options`.
    let parse = editor("@bad! body @Good");
    assert_eq!(parse.route.as_deref(), Some("good"));
    assert_eq!(parse.body, "@bad! body");
}

#[test]
fn editor_keeps_middle_and_time_tokens_literal() {
    for raw in [
        "Email @home soon",
        "call dentist @5:30pm",
        "standup @10:00",
        "Discuss @dev:id later",
        "Discuss @dev+id later",
        "Discuss @dev^id later",
        "Discuss @dev::id later",
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Task, "{raw}");
        assert_eq!(parse.body, raw, "{raw}");
        assert_eq!(parse.route, None, "{raw}");
        assert!(parse.spans.is_empty(), "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
}

#[test]
fn editor_accepts_marker_only_input_with_an_empty_body() {
    for (raw, mode) in [
        ("@dev:id", EditorMode::PomodoroLink),
        ("@:", EditorMode::Incomplete),
        ("@dev+id", EditorMode::TaskToggle),
        ("@dev+id!", EditorMode::TaskToggle),
        ("@dev+id#req", EditorMode::SubBullet),
        ("@+", EditorMode::Incomplete),
        ("@dev^id", EditorMode::TaskGoto),
        ("@^", EditorMode::Incomplete),
        ("@", EditorMode::Incomplete),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.body, "", "{raw}");
        assert_eq!(parse.mode, mode, "{raw}");
    }
}

#[test]
fn editor_reports_solo_at_pomodoro_links() {
    let parse = editor("@sase:deep-fix");
    assert_eq!(parse.mode, EditorMode::PomodoroLink);
    assert_eq!(parse.body, "");
    assert_eq!(parse.route.as_deref(), Some("sase"));
    assert_eq!(parse.block_id.as_deref(), Some("deep-fix"));
    assert_eq!(parse.section, None);
    assert!(parse.needs.is_empty());
    assert!(parse.pomodoro_start.is_none());
    assert_eq!(
        ranges(&parse),
        vec![
            (0, 5, SpanKind::PomodoroRoute),
            (6, 14, SpanKind::PomodoroBlockId),
        ]
    );
    assert!(parse.diagnostics.is_empty());

    let named = editor("@SASE:deep-fix#bugs=3");
    assert_eq!(named.mode, EditorMode::PomodoroLink);
    assert_eq!(named.route.as_deref(), Some("sase"));
    assert_eq!(named.section.as_deref(), Some("bugs"));
    let start = named.pomodoro_start.clone().expect("start suffix");
    assert_eq!(start.raw, "3");
    assert_eq!(
        ranges(&named),
        vec![
            (0, 5, SpanKind::PomodoroRoute),
            (6, 14, SpanKind::PomodoroBlockId),
            (15, 19, SpanKind::PomodoroName),
            (19, 21, SpanKind::PomodoroStart),
        ]
    );

    // Body-bearing markers keep their new-task meaning.
    let task = editor("Do work @sase:deep-fix");
    assert_eq!(task.mode, EditorMode::PomodoroTask);
    assert_eq!(task.body, "Do work");

    // Child bullets on a non-close link share the task-note grammar.
    let with_note = editor("@sase:deep-fix\n- child");
    assert_eq!(with_note.mode, EditorMode::PomodoroLink);
    assert!(with_note.diagnostics.is_empty());
    assert_eq!(with_note.sub_bullets.len(), 1);
    assert_eq!(with_note.sub_bullets[0].body, "child");

    // A non-close link files `%c` as clip notes on the linked task.
    for raw in ["@sase:deep-fix %c", "@sase:deep-fix\n- child %c"] {
        let clipped = editor(raw);
        assert_eq!(clipped.mode, EditorMode::PomodoroLink, "{raw}");
        assert!(clipped.diagnostics.is_empty(), "{raw}");
    }

    // Other unsupported additions keep their `invalid_pomodoro_link`
    // conflicts, and close forms continue to refuse authored children
    // and clips.
    for (raw, message) in [
        (
            "@sase:deep-fix %s2",
            "Pomodoro link capture cannot be combined with %s",
        ),
        (
            "@sase:deep-fix %p2",
            "Pomodoro link capture cannot be combined with %p",
        ),
        (
            "@sase:deep-fix=x %c",
            "Pomodoro link capture cannot be combined with %c",
        ),
        (
            "@sase:deep-fix=x\n- child",
            "Pomodoro link capture cannot be combined with authored child bullets",
        ),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroLink, "{raw}");
        assert_eq!(codes(&parse), vec!["invalid_pomodoro_link"], "{raw}");
        assert_eq!(parse.diagnostics[0].message, message, "{raw}");
    }
}

#[test]
fn editor_reports_caret_pomodoro_links() {
    let parse = editor("^sase:deep-fix");
    assert_eq!(parse.mode, EditorMode::PomodoroLink);
    assert_eq!(parse.body, "");
    assert_eq!(parse.route.as_deref(), Some("sase"));
    assert_eq!(parse.block_id.as_deref(), Some("deep-fix"));
    assert_eq!(parse.section, None);
    assert!(parse.needs.is_empty());
    assert!(parse.pomodoro_start.is_none());
    assert_eq!(
        ranges(&parse),
        vec![
            (0, 5, SpanKind::ActiveTaskRoute),
            (6, 14, SpanKind::ActiveTaskBlockId),
        ]
    );
    assert!(parse.diagnostics.is_empty());

    let named = editor("^SASE:deep-fix#bugs=3");
    assert_eq!(named.mode, EditorMode::PomodoroLink);
    assert_eq!(named.route.as_deref(), Some("sase"));
    assert_eq!(named.section.as_deref(), Some("bugs"));
    let start = named.pomodoro_start.clone().expect("start suffix");
    assert_eq!(start.raw, "3");
    assert_eq!(
        ranges(&named),
        vec![
            (0, 5, SpanKind::ActiveTaskRoute),
            (6, 14, SpanKind::ActiveTaskBlockId),
            (15, 19, SpanKind::PomodoroName),
            (19, 21, SpanKind::PomodoroStart),
        ]
    );
    assert!(named.diagnostics.is_empty());

    let plain_start = editor("^sase:deep-fix=");
    assert_eq!(plain_start.mode, EditorMode::PomodoroLink);
    assert!(plain_start.pomodoro_start.is_some());
}

#[test]
fn editor_spans_pomodoro_link_names_after_the_equal_suffix() {
    let at = editor("@work:outline=bugs");
    assert_eq!(at.mode, EditorMode::PomodoroLink);
    assert_eq!(at.route.as_deref(), Some("work"));
    assert_eq!(at.block_id.as_deref(), Some("outline"));
    assert_eq!(at.section.as_deref(), Some("bugs"));
    assert!(at.diagnostics.is_empty());
    assert_eq!(
        ranges(&at),
        vec![
            (0, 5, SpanKind::PomodoroRoute),
            (6, 13, SpanKind::PomodoroBlockId),
            (13, 14, SpanKind::PomodoroStart),
            (14, 18, SpanKind::PomodoroName),
        ]
    );

    let caret = editor("^work:outline=bugs3");
    assert_eq!(caret.mode, EditorMode::PomodoroLink);
    assert_eq!(caret.section.as_deref(), Some("bugs"));
    assert_eq!(
        caret
            .pomodoro_start
            .as_ref()
            .map(|start| start.raw.as_str()),
        Some("3")
    );
    assert_eq!(
        ranges(&caret),
        vec![
            (0, 5, SpanKind::ActiveTaskRoute),
            (6, 13, SpanKind::ActiveTaskBlockId),
            (13, 14, SpanKind::PomodoroStart),
            (14, 18, SpanKind::PomodoroName),
            (18, 19, SpanKind::PomodoroStart),
        ]
    );

    let timed = editor("@work:outline=3bugs");
    assert_eq!(timed.mode, EditorMode::PomodoroLink);
    assert_eq!(timed.section.as_deref(), Some("bugs"));
    assert_eq!(
        ranges(&timed),
        vec![
            (0, 5, SpanKind::PomodoroRoute),
            (6, 13, SpanKind::PomodoroBlockId),
            (13, 15, SpanKind::PomodoroStart),
            (15, 19, SpanKind::PomodoroName),
        ]
    );
}

#[test]
fn editor_link_suffix_incomplete_states_keep_timing_and_placeholders() {
    // A trailing digit run after a bare name is timing; a dash remains
    // part of the name and is claimed as a start only through the hash form.
    // Empty names keep valid timing visible with a partial spec.
    for (raw, timing) in [
        ("@work:outline#=3", "3"),
        ("@work:outline=3#", "3"),
        ("^work:outline#=3", "3"),
        ("^work:outline=3#", "3"),
        ("@!work:outline#=3", "3"),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parse.needs, vec![Need::PomodoroName], "{raw}");
        let spec = parse.pomodoro_start.as_ref().expect(raw);
        assert_eq!(spec.raw, timing, "{raw}");
        assert!(
            parse
                .spans
                .iter()
                .any(|span| span.kind == SpanKind::InteractivePlaceholder),
            "{raw}"
        );
        assert!(
            parse
                .spans
                .iter()
                .any(|span| span.kind == SpanKind::PomodoroStart),
            "{raw}"
        );
        assert!(parse.diagnostics.is_empty(), "{raw}");
        // Spans stay disjoint and sorted.
        let mut sorted = parse.spans.clone();
        sorted.sort_by_key(|span| (span.start, span.end));
        assert_eq!(parse.spans, sorted, "{raw}");
        for window in parse.spans.windows(2) {
            assert!(window[0].end <= window[1].start, "{raw}");
        }
    }
}

#[test]
fn editor_reports_caret_partials_as_incomplete() {
    for raw in ["^", "^frag", "^sase:"] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parse.body, "", "{raw}");
        assert_eq!(parse.needs, vec![Need::ActiveTask], "{raw}");
        assert_eq!(
            ranges(&parse),
            vec![(0, raw.len(), SpanKind::InteractivePlaceholder)],
            "{raw}"
        );
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
    let routed = editor("^sase:");
    assert_eq!(routed.route.as_deref(), Some("sase"));

    let named = editor("^sase:deep-fix#");
    assert_eq!(named.mode, EditorMode::Incomplete);
    assert_eq!(named.needs, vec![Need::PomodoroName]);
    assert_eq!(named.route.as_deref(), Some("sase"));
    assert_eq!(named.block_id.as_deref(), Some("deep-fix"));
    assert_eq!(
        ranges(&named),
        vec![
            (0, 5, SpanKind::ActiveTaskRoute),
            (6, 14, SpanKind::ActiveTaskBlockId),
            (14, 15, SpanKind::InteractivePlaceholder),
        ]
    );
}

#[test]
fn editor_reports_caret_near_misses_and_conflicts() {
    for (raw, message) in [
        (
            "^sase:deep-fix extra",
            "`^route:block-id` must be the whole capture item",
        ),
        (
            "^sase:deep-fix@",
            "`^route:block-id@` is not a capture form",
        ),
        (
            "^sase:deep-fix!",
            "Pomodoro link `^route:block-id!` is a task toggle",
        ),
        (
            "^sase:deep-fix=x\n- child",
            "Pomodoro link capture cannot be combined with authored child bullets",
        ),
        (
            "^sase:deep-fix %s2",
            "Pomodoro link capture cannot be combined with %s",
        ),
        (
            "^sase:deep-fix %p1",
            "Pomodoro link capture cannot be combined with %p",
        ),
        (
            "^sase:deep-fix=x %c",
            "Pomodoro link capture cannot be combined with %c",
        ),
        (
            "^sase:deep-fix==",
            "Pomodoro start suffix must mirror se<X>",
        ),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroLink, "{raw}");
        assert_eq!(codes(&parse), vec!["invalid_pomodoro_link"], "{raw}");
        assert!(
            parse.diagnostics[0].message.starts_with(message),
            "{raw}: {}",
            parse.diagnostics[0].message
        );
        let token_len =
            raw.split_whitespace().next().expect("token").len();
        assert_eq!(
            parse.diagnostics[0].range,
            Some((0, token_len)),
            "{raw}"
        );
    }

    let with_note = editor("^sase:deep-fix\n- child");
    assert_eq!(with_note.mode, EditorMode::PomodoroLink);
    assert!(with_note.diagnostics.is_empty());
    assert_eq!(with_note.sub_bullets.len(), 1);
    assert_eq!(with_note.sub_bullets[0].body, "child");
}

#[test]
fn editor_leaves_caret_lookalikes_and_prose_literal() {
    for raw in [
        "^_^",
        "^^",
        "^.",
        "^ text",
        "^frag rest",
        "^sase: rest",
        "note ^sase:deep-fix",
        "^sase:deep-fix#\n- child",
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Task, "{raw}");
        assert_eq!(codes(&parse), Vec::<&str>::new(), "{raw}");
        assert!(
            span_kinds(&parse).iter().all(|kind| !matches!(
                kind,
                SpanKind::ActiveTaskRoute | SpanKind::ActiveTaskBlockId
            )),
            "{raw}"
        );
    }
    // `^` is only recognized as the first token of an item's first
    // line: later lines and later items stay prose.
    let child = editor("parent\n- ^sase:deep-fix");
    assert_eq!(child.mode, EditorMode::Task);
    let multi = editor("^sase:deep-fix\n\nsecond item");
    assert_eq!(multi.items.len(), 2);
    assert_eq!(multi.items[0].mode, EditorMode::PomodoroLink);
    assert_eq!(multi.items[1].mode, EditorMode::Task);
}

#[test]
fn editor_never_applies_global_destination_to_caret_items() {
    let parse = editor("@@foo\n^sase:deep-fix");
    assert_eq!(parse.items.len(), 1);
    assert_eq!(parse.items[0].mode, EditorMode::PomodoroLink);
    assert_eq!(parse.items[0].route.as_deref(), Some("sase"));

    let partial = editor("@@foo\n^frag");
    assert_eq!(partial.items.len(), 1);
    assert_eq!(partial.items[0].mode, EditorMode::Incomplete);
    assert_eq!(partial.items[0].needs, vec![Need::ActiveTask]);
}

#[test]
fn editor_normalizes_intra_line_whitespace_like_execution() {
    // Only horizontal whitespace collapses within a physical line now;
    // `\n`/`\r` are line terminators, not normalized-away whitespace.
    let parse = editor(" \t buy\t  milk \t @groceries  ");
    assert_eq!(parse.body, "buy milk");
    assert_eq!(parse.route.as_deref(), Some("groceries"));
}

#[test]
fn normalize_task_text_still_collapses_newlines_as_whitespace() {
    // `normalize_task_text` is a general-purpose whitespace collapser
    // reused for each physical line's own text; called directly on a
    // string that still has embedded newlines, it keeps collapsing them
    // exactly like `split_whitespace` always has.
    assert_eq!(
        normalize_task_text(" \n buy\t  milk \r\n @groceries  "),
        "buy milk @groceries"
    );
}

#[test]
fn editor_serializes_snake_case_vocabulary() {
    let parse = editor("Call bank @Cash+");
    let value = serde_json::json!({
        "mode": parse.mode,
        "needs": parse.needs,
        "spans": parse.spans,
    });
    assert_eq!(value["mode"], "incomplete");
    assert_eq!(value["needs"][0], "task");
    assert_eq!(value["spans"][0]["kind"], "sub_bullet_route");
    assert_eq!(value["spans"][0]["start"], 10);
    assert_eq!(value["spans"][1]["kind"], "interactive_placeholder");
}

#[test]
fn editor_hash_token_is_a_task_type_marker_now() {
    let parse = editor("Fix it #now @sase");
    assert_eq!(parse.body, "Fix it");
    assert_eq!(parse.route.as_deref(), Some("sase"));
    assert!(codes(&parse).is_empty());
    assert!(ranges(&parse)
        .iter()
        .any(|(_, _, kind)| *kind == SpanKind::TaskType));
}

#[test]
fn task_link_query_spans_the_whole_token_as_a_placeholder() {
    // One `interactive_placeholder` span covers the token, sigil included.
    for (raw, range) in [
        (":", (0, 1)),
        (":dee", (0, 4)),
        ("  :dee", (2, 6)),
        (":déjà", (0, 7)),
    ] {
        let parse = editor(raw);
        assert_eq!(
            ranges(&parse),
            vec![(range.0, range.1, SpanKind::InteractivePlaceholder)],
            "{raw}"
        );
    }
    // In a batch the second item's span uses draft-absolute offsets.
    let batch = parse_for_editor("Buy milk\n\n:dee");
    assert_eq!(
        batch.items[1]
            .spans
            .iter()
            .map(|span| (span.start, span.end, span.kind))
            .collect::<Vec<_>>(),
        vec![(10, 14, SpanKind::InteractivePlaceholder)],
        "batch"
    );
}

#[test]
fn diagnostics_serialize_with_a_nullable_range_pair() {
    let parse = editor("Body @dev+bad.id");
    let value = serde_json::to_value(&parse.diagnostics).expect("json");
    assert_eq!(value[0]["severity"], "error");
    assert_eq!(value[0]["code"], "invalid_sub_bullet_block_id");
    assert_eq!(value[0]["range"][0], 5);
    assert_eq!(value[0]["range"][1], 16);
}

#[test]
fn editor_spans_cover_task_complete_tokens() {
    let complete = editor("!sase:fix-flaky");
    assert_eq!(
        ranges(&complete),
        vec![
            (0, 1, SpanKind::TaskCompleteSigil),
            (1, 5, SpanKind::TaskCompleteNote),
            (6, 15, SpanKind::TaskCompleteBlockId),
        ]
    );

    // The note span covers the quotes when quoted.
    let quoted = editor("!\"Shopping List\":milk");
    assert_eq!(
        ranges(&quoted),
        vec![
            (0, 1, SpanKind::TaskCompleteSigil),
            (1, 16, SpanKind::TaskCompleteNote),
            (17, 21, SpanKind::TaskCompleteBlockId),
        ]
    );

    // A query carries one placeholder span over the whole token.
    let query = editor("!fix");
    assert_eq!(
        ranges(&query),
        vec![(0, 4, SpanKind::InteractivePlaceholder)]
    );
}

#[test]
fn editor_spans_a_bare_named_start_without_a_hash_gap() {
    let parse = editor("=bugs3~2");
    assert_eq!(parse.mode, EditorMode::PomodoroStart);
    assert_eq!(parse.section.as_deref(), Some("bugs"));
    assert_eq!(
        ranges(&parse),
        vec![
            (0, 1, SpanKind::PomodoroStart),
            (1, 5, SpanKind::PomodoroName),
            (5, 6, SpanKind::PomodoroStart),
            (6, 8, SpanKind::PomodoroStartDrop),
        ]
    );
    let hashed = editor("=3#deep-work~2");
    assert_eq!(hashed.mode, EditorMode::PomodoroStart);
    assert_eq!(hashed.section.as_deref(), Some("deep-work"));
    assert_eq!(
        ranges(&hashed),
        vec![
            (0, 2, SpanKind::PomodoroStart),
            (3, 12, SpanKind::PomodoroName),
            (12, 14, SpanKind::PomodoroStartDrop),
        ]
    );
}

#[test]
fn editor_spans_cover_signed_start_timing_and_name_bytes() {
    let named = editor("=3+1#deep-work");
    assert_eq!(named.mode, EditorMode::PomodoroStart);
    assert_eq!(named.section.as_deref(), Some("deep-work"));
    assert_eq!(
        named.pomodoro_start.as_ref().map(|spec| spec.later_units),
        Some(1)
    );
    assert_eq!(
        ranges(&named),
        vec![
            (0, 4, SpanKind::PomodoroStart),
            (5, 14, SpanKind::PomodoroName),
        ]
    );

    let leading_name = editor("=+fix");
    assert_eq!(leading_name.mode, EditorMode::PomodoroStart);
    assert_eq!(leading_name.section.as_deref(), Some("fix"));
    assert_eq!(
        ranges(&leading_name),
        vec![
            (0, 2, SpanKind::PomodoroStart),
            (2, 5, SpanKind::PomodoroName),
        ]
    );

    let trailing = editor("=fix2+");
    assert_eq!(trailing.mode, EditorMode::PomodoroStart);
    assert_eq!(trailing.section.as_deref(), Some("fix"));
    assert_eq!(
        trailing
            .pomodoro_start
            .as_ref()
            .map(|spec| spec.later_units),
        Some(1)
    );
    assert_eq!(
        ranges(&trailing),
        vec![
            (0, 1, SpanKind::PomodoroStart),
            (1, 4, SpanKind::PomodoroName),
            (4, 6, SpanKind::PomodoroStart),
        ]
    );

    let link = editor("@foo:bar=+3");
    assert_eq!(link.mode, EditorMode::PomodoroLink);
    assert_eq!(link.pomodoro_start.as_ref().unwrap().later_units, 3);
    assert_eq!(
        ranges(&link),
        vec![
            (0, 4, SpanKind::PomodoroRoute),
            (5, 8, SpanKind::PomodoroBlockId),
            (8, 11, SpanKind::PomodoroStart),
        ]
    );
}

#[test]
fn editor_spans_cover_past_tokens() {
    let parse = editor("x=fix3!=*3");
    assert_eq!(parse.mode, EditorMode::PomodoroPast);
    let kinds: Vec<SpanKind> = span_kinds(&parse);
    for kind in [
        SpanKind::PomodoroPast,
        SpanKind::PomodoroName,
        SpanKind::PomodoroPastRepair,
        SpanKind::PomodoroClose,
        SpanKind::PomodoroClosePark,
    ] {
        assert!(kinds.contains(&kind), "{kinds:?}");
    }
}
