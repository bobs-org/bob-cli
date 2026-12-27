//! Grammar and marker parsing tests.

use super::super::completion::*;
use super::super::dependencies::*;
use super::super::draft::*;
use super::super::editor_classify::*;
use super::super::editor_model::*;
use super::super::markers::*;
use super::super::model::*;
use super::super::move_bullet::move_bullet_checkbox_error;
use super::super::project_tasks::*;
use super::super::tokens::*;
use super::*;
use std::collections::BTreeMap;

#[test]
fn configured_route_scope_is_an_editor_route_need_and_strict_refusal() {
    let scopes = BTreeMap::from([('1', RouteScopeKind::Album)]);
    let editor_options = EditorParseOptions {
        route_scopes: Some(&scopes),
        ..EditorParseOptions::routing_off()
    };
    let parsed = parse_for_editor_with("@1sa Build zettel", &editor_options);
    let item = &parsed.items[0];
    assert_eq!(item.mode, EditorMode::Incomplete);
    assert_eq!(item.needs, vec![Need::Route]);
    let span = item
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::RouteScope)
        .expect("route-scope span");
    assert_eq!((span.start, span.end), (0, 4));
    assert_eq!(span.key.as_deref(), Some("1"));
    assert_eq!(span.title.as_deref(), Some("album"));

    let strict_options = CaptureParseOptions {
        route_scopes: Some(&scopes),
        ..CaptureParseOptions::routing_off()
    };
    let error = parse_capture_draft_with_options_coded(
        "@1sa Build zettel",
        None,
        None,
        &strict_options,
    )
    .expect_err("unresolved route scopes cannot execute");
    assert_eq!(error.code, Some("route_scope_unresolved"));
    assert!(error.message.contains("album scope"));
    assert!(error.message.contains("`@1` menu"));
    assert_eq!(error.span, Some((0, 4)));
}

#[test]
fn route_scopes_only_claim_configured_single_digit_edge_routes() {
    let scopes = BTreeMap::from([
        ('1', RouteScopeKind::Album),
        ('2', RouteScopeKind::Notebook),
        ('3', RouteScopeKind::Prose),
    ]);
    let options = EditorParseOptions {
        route_scopes: Some(&scopes),
        ..EditorParseOptions::routing_off()
    };
    for raw in ["@1sa Build zettel", "Build zettel @1sa"] {
        let parsed = parse_for_editor_with(raw, &options);
        assert!(
            parsed
                .spans
                .iter()
                .any(|span| span.kind == SpanKind::RouteScope),
            "{raw}: {:?}",
            parsed.spans
        );
    }
    for raw in [
        "@10 Build something",
        "@10:00",
        "@2024 Build something",
        "x@2",
        "@@1sa Build something",
        "Build @4foo",
        "Build @1sa:task-id",
        "Build .1z",
        "prefix @1sa middle",
    ] {
        let parsed = parse_for_editor_with(raw, &options);
        assert!(
            parsed
                .spans
                .iter()
                .all(|span| span.kind != SpanKind::RouteScope),
            "{raw}: {:?}",
            parsed.spans
        );
    }
}

#[test]
fn task_home_route_scopes_claim_their_digits_and_refuse_with_kind_copy() {
    let scopes = BTreeMap::from([
        ('4', RouteScopeKind::Leaf),
        ('5', RouteScopeKind::Root),
        ('6', RouteScopeKind::Project),
        ('7', RouteScopeKind::Area),
    ]);
    let editor_options = EditorParseOptions {
        route_scopes: Some(&scopes),
        ..EditorParseOptions::routing_off()
    };
    let strict_options = CaptureParseOptions {
        route_scopes: Some(&scopes),
        ..CaptureParseOptions::routing_off()
    };
    for (raw, title, message) in [
        (
            "@4sa test",
            "leaf",
            "`@4sa` is a leaf-project scope: pick a leaf project from the `@4` menu",
        ),
        (
            "@5x test",
            "root",
            "`@5x` is a root-note scope: pick a root note from the `@5` menu",
        ),
        (
            "@6x test",
            "project",
            "`@6x` is a project scope: pick a project from the `@6` menu",
        ),
        (
            "@7x test",
            "area",
            "`@7x` is an area scope: pick an area from the `@7` menu",
        ),
    ] {
        let parsed = parse_for_editor_with(raw, &editor_options);
        let item = &parsed.items[0];
        assert_eq!(item.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(item.needs, vec![Need::Route], "{raw}");
        let span = item
            .spans
            .iter()
            .find(|span| span.kind == SpanKind::RouteScope)
            .unwrap_or_else(|| panic!("{raw}: route-scope span"));
        assert_eq!(span.title.as_deref(), Some(title), "{raw}");
        let error = parse_capture_draft_with_options_coded(
            raw,
            None,
            None,
            &strict_options,
        )
        .expect_err("unresolved route scopes cannot execute");
        assert_eq!(error.code, Some("route_scope_unresolved"), "{raw}");
        assert!(error.message.ends_with(message), "{}", error.message);
    }

    // `@40` stays an ordinary route token.
    let ten = parse_for_editor_with("@40 test", &editor_options);
    assert!(ten
        .spans
        .iter()
        .all(|span| span.kind != SpanKind::RouteScope));
    // Pasted `.4rel` stays literal text.
    let pasted = parse_for_editor_with(".4rel test", &editor_options);
    assert!(pasted
        .spans
        .iter()
        .all(|span| span.kind != SpanKind::RouteScope));
    // Typed, the item-start `.` first becomes `@`, so `4rel` then scopes.
    let typed = super::super::rewrite::rewrite_draft(".", Some(1));
    assert_eq!(typed.text, "@");
    let scoped = parse_for_editor_with(
        &format!("{}4rel test", typed.text),
        &editor_options,
    );
    assert!(scoped.spans.iter().any(|span| {
        span.kind == SpanKind::RouteScope
            && span.title.as_deref() == Some("leaf")
    }));
}

#[test]
fn unset_route_scopes_preserve_the_existing_editor_parse() {
    let raw = "@1sa Build zettel";
    let absent = parse_for_editor(raw);
    let empty_scopes = BTreeMap::new();
    let configured_but_empty = parse_for_editor_with(
        raw,
        &EditorParseOptions {
            route_scopes: Some(&empty_scopes),
            ..EditorParseOptions::routing_off()
        },
    );
    assert_eq!(absent, configured_but_empty);
    assert_eq!(absent.items[0].route.as_deref(), Some("1sa"));
}

#[test]
fn distinct_directives_on_parent_and_child_lines_do_not_collide() {
    let parsed = editor("Do work %n\n- context %c");
    assert!(!codes(&parsed).contains(&"duplicate_capture_marker"));
}

#[test]
fn lua_parses_all_four_canonical_pomodoro_forms() {
    let complete = editor("Do work @Dev:focus-123");
    assert_eq!(complete.mode, EditorMode::PomodoroTask);
    assert_eq!(complete.body, "Do work");
    assert_eq!(complete.route.as_deref(), Some("dev"));
    assert_eq!(complete.block_id.as_deref(), Some("focus-123"));
    assert!(complete.needs.is_empty());

    let named = editor("Do work @Dev:focus-123#bugs");
    assert_eq!(named.mode, EditorMode::PomodoroTask);
    assert_eq!(named.section.as_deref(), Some("bugs"));
    assert!(named.needs.is_empty());

    let needs_name = editor("Do work @Dev:focus-123#");
    assert_eq!(needs_name.needs, vec![Need::PomodoroName]);
    assert_eq!(needs_name.block_id.as_deref(), Some("focus-123"));

    let needs_id = editor("Do work @Dev:");
    assert_eq!(needs_id.route.as_deref(), Some("dev"));
    assert_eq!(needs_id.needs, vec![Need::PomodoroId]);

    let needs_target = editor("Do work @:focus-123");
    assert_eq!(needs_target.block_id.as_deref(), Some("focus-123"));
    assert_eq!(needs_target.needs, vec![Need::Route]);

    let needs_both = editor("Do work @:");
    assert_eq!(needs_both.needs, vec![Need::Route, Need::PomodoroId]);
}

#[test]
fn lua_accepts_legacy_boundary_aliases() {
    // Delta from Lua: the Lua fixture used `@!Dev:old_id`, but Bob's
    // block IDs have never accepted `_`, so that exact input is a
    // diagnostic here and the hyphenated form is the passing case.
    let complete = editor("Do work @!Dev:old-id");
    assert_eq!(complete.mode, EditorMode::PomodoroTask);
    assert_eq!(complete.route.as_deref(), Some("dev"));
    assert_eq!(complete.block_id.as_deref(), Some("old-id"));

    let underscored = editor("Do work @!Dev:old_id");
    assert_eq!(codes(&underscored), vec!["invalid_pomodoro_block_id"]);

    let route_only = editor("Do work @!Dev");
    assert_eq!(route_only.route.as_deref(), Some("dev"));
    assert_eq!(route_only.needs, vec![Need::PomodoroId]);

    let neither = editor("Do work @!");
    assert_eq!(neither.needs, vec![Need::Route, Need::PomodoroId]);
}

#[test]
fn lua_parses_all_four_canonical_sub_bullet_forms() {
    let complete = editor("Add context @Dev+focus-123");
    assert_eq!(complete.mode, EditorMode::SubBullet);
    assert_eq!(complete.body, "Add context");
    assert_eq!(complete.route.as_deref(), Some("dev"));
    assert_eq!(complete.block_id.as_deref(), Some("focus-123"));
    assert!(complete.needs.is_empty());

    let needs_task = editor("Add context @Dev+");
    assert_eq!(needs_task.route.as_deref(), Some("dev"));
    assert_eq!(needs_task.needs, vec![Need::Task]);

    let needs_target = editor("Add context @+focus-123");
    assert_eq!(needs_target.block_id.as_deref(), Some("focus-123"));
    assert_eq!(needs_target.needs, vec![Need::Route]);

    let needs_both = editor("Add context @+");
    assert_eq!(needs_both.needs, vec![Need::Route, Need::Task]);

    let with_section = editor("Add context @Dev+focus-123#req");
    assert_eq!(with_section.mode, EditorMode::SubBullet);
    assert_eq!(with_section.block_id.as_deref(), Some("focus-123"));
    assert_eq!(with_section.section.as_deref(), Some("req"));
    assert!(with_section.needs.is_empty());

    let needs_section = editor("Add context @Dev+focus-123#");
    assert_eq!(needs_section.needs, vec![Need::Drawer]);
    assert_eq!(needs_section.block_id.as_deref(), Some("focus-123"));
}

#[test]
fn a_bare_sub_bullet_marker_becomes_a_task_toggle() {
    let bare = editor("@Cash+Goog-Exit");
    assert_eq!(bare.mode, EditorMode::TaskToggle);
    assert_eq!(bare.body, "");
    assert_eq!(bare.route.as_deref(), Some("cash"));
    assert_eq!(bare.block_id.as_deref(), Some("Goog-Exit"));
    assert!(bare.section.is_none());
    assert!(bare.needs.is_empty());
    assert!(bare.diagnostics.is_empty());
    assert_eq!(
        span_kinds(&bare),
        vec![SpanKind::TaskToggleRoute, SpanKind::TaskToggleBlockId]
    );

    let typed = editor("@Cash+Goog-Exit#fix");
    assert_eq!(typed.mode, EditorMode::SubBullet);
    assert_eq!(typed.section.as_deref(), Some("fix"));
    assert_eq!(typed.needs, vec![Need::DrawerText]);
    assert!(typed.diagnostics.is_empty());
    assert!(span_kinds(&typed).contains(&SpanKind::Drawer));

    // An empty `#` after `+id` opens drawer completion.
    let incomplete = editor("@cash+goog-exit#");
    assert_eq!(incomplete.mode, EditorMode::Incomplete);
    assert_eq!(incomplete.needs, vec![Need::Drawer]);

    // The same trailing bare `#` keeps its drawer meaning once the
    // item has body text -- unaffected by the toggle rule.
    let with_body = editor("note @cash+goog-exit#");
    assert_eq!(with_body.mode, EditorMode::Incomplete);
    assert_eq!(with_body.needs, vec![Need::Drawer]);

    let attached_with_body = editor("@cash+goog-exit#fix detail");
    assert_eq!(attached_with_body.mode, EditorMode::SubBullet);
    assert!(!span_kinds(&attached_with_body).contains(&SpanKind::TaskType));

    // Any authored child bullet disqualifies the item from toggling, so
    // it still just needs text.
    let with_child = editor("@cash+goog-exit\n- detail");
    assert_ne!(with_child.mode, EditorMode::TaskToggle);
    assert_eq!(with_child.mode, EditorMode::SubBullet);

    let typed_with_child = editor("@cash+goog-exit#fix\n- detail");
    assert_ne!(typed_with_child.mode, EditorMode::TaskToggle);
    assert!(!span_kinds(&typed_with_child).contains(&SpanKind::TaskType));

    // A schedule/priority/clip marker on the item also disqualifies it.
    let with_schedule = editor("@cash+goog-exit %s2");
    assert_ne!(with_schedule.mode, EditorMode::TaskToggle);
}

#[test]
fn a_terminal_bang_on_a_marker_only_toggle_is_explicit_toggle() {
    let parse = editor("@dev+id!");
    assert_eq!(parse.mode, EditorMode::TaskToggle);
    assert_eq!(parse.body, "");
    assert_eq!(parse.route.as_deref(), Some("dev"));
    assert_eq!(parse.block_id.as_deref(), Some("id"));
    assert!(parse.section.is_none());
    assert!(parse.needs.is_empty());
    assert!(parse.diagnostics.is_empty());
    assert_eq!(
        span_kinds(&parse),
        vec![
            SpanKind::TaskToggleRoute,
            SpanKind::TaskToggleBlockId,
            SpanKind::TaskToggleExplicitToggle,
        ]
    );
    assert_eq!(
        ranges(&parse),
        vec![
            (0, 4, SpanKind::TaskToggleRoute),
            (5, 7, SpanKind::TaskToggleBlockId),
            (7, 8, SpanKind::TaskToggleExplicitToggle),
        ]
    );

    let executed = execute("@dev+id!").expect("parse");
    assert_eq!(executed.body, "");
    assert_eq!(executed.route.as_deref(), Some("dev"));
    assert_eq!(
        executed.kind,
        CaptureKind::TaskToggle {
            block_id: "id".to_string(),
            intent: TaskToggleIntent::Toggle,
        }
    );

    let café = editor("café @dev+id!");
    assert_eq!(codes(&café), vec!["unsupported_explicit_toggle"]);
    assert!(
        café.diagnostics[0]
            .message
            .contains("marker-only `@<route>+<block-id>!`"),
        "{:?}",
        café.diagnostics[0].message
    );
    let bang = "café @dev+id!".rfind('!').expect("bang");
    assert_eq!(café.diagnostics[0].range, Some((bang, bang + 1)));
}

#[test]
fn marker_only_task_toggle_spellings_are_a_three_way_intent_matrix() {
    let plain = execute("@dev+id").expect("plain ensure-Next");
    assert_eq!(
        plain.kind,
        CaptureKind::TaskToggle {
            block_id: "id".to_string(),
            intent: TaskToggleIntent::EnsureNext,
        }
    );
    let plain_editor = editor("@dev+id");
    assert_eq!(plain_editor.mode, EditorMode::TaskToggle);
    assert_eq!(
        span_kinds(&plain_editor),
        vec![SpanKind::TaskToggleRoute, SpanKind::TaskToggleBlockId]
    );

    let typed = execute("@dev+id #fix").expect("typed ensure-Next");
    assert_eq!(
        typed.kind,
        CaptureKind::TaskToggle {
            block_id: "id".to_string(),
            intent: TaskToggleIntent::EnsureNext,
        }
    );
    assert_eq!(typed.route.as_deref(), Some("dev"));
    assert_eq!(
        typed
            .type_marker
            .as_ref()
            .map(|marker| marker.name.as_str()),
        Some("fix")
    );
    let typed_editor = editor("@dev+id #fix");
    assert_eq!(typed_editor.mode, EditorMode::TaskToggle);
    assert!(span_kinds(&typed_editor).contains(&SpanKind::TaskType));
    assert!(!span_kinds(&typed_editor)
        .contains(&SpanKind::TaskToggleExplicitToggle));

    // A glued `#fix` is always a drawer, never a type.
    let drawer_err = execute("@dev+id#fix").expect_err("glued drawer");
    assert_eq!(
        drawer_err,
        "add the note text (`Postgres 17 minimum @foo+bar#notes`)"
    );

    let bang = execute("@dev+id!").expect("explicit toggle");
    assert_eq!(
        bang.kind,
        CaptureKind::TaskToggle {
            block_id: "id".to_string(),
            intent: TaskToggleIntent::Toggle,
        }
    );
    let bang_editor = editor("@dev+id!");
    assert_eq!(
        span_kinds(&bang_editor),
        vec![
            SpanKind::TaskToggleRoute,
            SpanKind::TaskToggleBlockId,
            SpanKind::TaskToggleExplicitToggle,
        ]
    );
}

#[test]
fn explicit_toggle_near_misses_have_focused_diagnostics() {
    let named = editor("@dev+id#now!");
    assert_eq!(codes(&named), vec!["drawer_toggle"]);
    assert!(
        named.diagnostics[0].message.contains("takes no drawer"),
        "{}",
        named.diagnostics[0].message
    );

    let hash_bang = editor("@dev+id#!");
    assert_eq!(codes(&hash_bang), vec!["drawer_toggle"]);
    assert!(
        hash_bang.diagnostics[0].message.contains("takes no drawer"),
        "{}",
        hash_bang.diagnostics[0].message
    );

    let repeated = editor("@dev+id!!");
    assert_eq!(codes(&repeated), vec!["unsupported_explicit_toggle"]);
    assert!(
        repeated.diagnostics[0].message.contains("repeated"),
        "{}",
        repeated.diagnostics[0].message
    );

    for raw in [
        "@dev+id! %s1",
        "@dev+id! %p2",
        "@dev+id! %c",
        "@dev+id!\n- child",
        "body @dev+id!",
    ] {
        let parse = editor(raw);
        assert!(
            codes(&parse).contains(&"unsupported_explicit_toggle"),
            "{raw}: {:?}",
            parse.diagnostics
        );
        let executed = execute(raw).expect_err(raw);
        assert!(
            executed.contains("marker-only `@<route>+<block-id>!`"),
            "{raw}: {executed}"
        );
    }

    let executed_named = execute("@dev+id#now!").expect_err("named");
    assert!(
        executed_named.contains("`!` takes no drawer"),
        "{executed_named}"
    );
    let executed_repeated = execute("@dev+id!!").expect_err("repeated");
    assert!(
        executed_repeated.contains("repeated"),
        "{executed_repeated}"
    );
    let literal = editor("Wow! @dev");
    assert!(literal.diagnostics.is_empty(), "{:?}", literal.diagnostics);
    assert_eq!(literal.body, "Wow!");
    let prose = execute("ship it!").expect("literal bang");
    assert_eq!(prose.body, "ship it!");
    assert_eq!(prose.kind, CaptureKind::Task);
}

#[test]
fn a_toggle_with_body_text_stays_a_sub_bullet_marker() {
    // A `+`-name is only valid Pomodoro syntax for a genuine toggle; a
    // sub-bullet capture with real body text still enforces the
    // stricter drawer charset and reports the sub-bullet code,
    // even though the relaxed parse-time check let it through.
    let rejected = editor("Add context @sase+goog-exit#a+b");
    assert_eq!(codes(&rejected), vec!["invalid_drawer"]);
    assert_eq!(rejected.mode, EditorMode::Task);
    assert_eq!(rejected.body, "Add context");
    assert!(rejected.route.is_none());
    assert!(rejected.needs.is_empty());
    assert!(
        span_kinds(&rejected).iter().all(|kind| !matches!(
            kind,
            SpanKind::SubBulletRoute
                | SpanKind::SubBulletBlockId
                | SpanKind::Drawer
                | SpanKind::TaskToggleRoute
                | SpanKind::TaskToggleBlockId
        )),
        "{:?}",
        rejected.spans
    );
}

#[test]
fn lua_parses_all_four_canonical_task_block_id_forms() {
    let complete = editor("Do work @Dev^focus-123");
    assert_eq!(complete.mode, EditorMode::Task);
    assert_eq!(complete.body, "Do work");
    assert_eq!(complete.route.as_deref(), Some("dev"));
    assert_eq!(complete.block_id.as_deref(), Some("focus-123"));
    assert!(complete.needs.is_empty());

    let needs_id = editor("Do work @Dev^");
    assert_eq!(needs_id.route.as_deref(), Some("dev"));
    assert_eq!(needs_id.needs, vec![Need::BlockId]);

    let needs_target = editor("Do work @^focus-123");
    assert_eq!(needs_target.block_id.as_deref(), Some("focus-123"));
    assert_eq!(needs_target.needs, vec![Need::Route]);

    let needs_both = editor("Do work @^");
    assert_eq!(needs_both.needs, vec![Need::Route, Need::BlockId]);
}

#[test]
fn lua_gives_sub_bullet_markers_precedence_over_pomodoro_markers() {
    let malformed = editor("Add context @route+bad:id");
    assert_eq!(codes(&malformed), vec!["invalid_sub_bullet_block_id"]);
    assert!(
        malformed.diagnostics[0].message.contains("sub-bullet"),
        "{:?}",
        malformed.diagnostics
    );

    let pomodoro = editor("Do work @route:id");
    assert_eq!(pomodoro.mode, EditorMode::PomodoroTask);
    assert_eq!(pomodoro.block_id.as_deref(), Some("id"));
}

#[test]
fn plus_in_a_pomodoro_name_does_not_select_the_sub_bullet_family() {
    assert!(is_pomodoro_selector_component("c++"));
    assert!(is_pomodoro_selector_component("bob+sase"));
    assert!(is_pomodoro_selector_component("a+b"));
    assert!(!crate::native::capture_drawers::is_drawer_slug("c++"));
    assert!(!crate::native::capture_drawers::is_drawer_slug("a+b"));

    let parsed = parse_capture_text_with_options(
        "Do work @sase:deep-fix#c++",
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect("pomodoro with plus name");
    assert_eq!(parsed.route.as_deref(), Some("sase"));
    assert_eq!(
        parsed.kind,
        CaptureKind::Pomodoro {
            pomodoro_name_is_literal: false,
            block_id: "deep-fix".to_string(),
            pomodoro_name: Some("c++".to_string()),
            start: None,
            close: None,
        }
    );

    let infix = parse_capture_text_with_options(
        "Do work @sase:deep-fix#bob+sase",
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect("pomodoro with infix plus");
    assert_eq!(
        infix.kind,
        CaptureKind::Pomodoro {
            pomodoro_name_is_literal: false,
            block_id: "deep-fix".to_string(),
            pomodoro_name: Some("bob+sase".to_string()),
            start: None,
            close: None,
        }
    );

    let sub_bullet = parse_capture_text_with_options(
        "Add context @sase+goog-exit#a+b",
        None,
        None,
        &CaptureParseOptions::routing_off(),
    );
    assert_eq!(sub_bullet, Err(INVALID_DRAWER_ERROR.to_string()));

    let parse = editor("Do work @sase:deep-fix#c++");
    assert_eq!(parse.mode, EditorMode::PomodoroTask);
    assert_eq!(parse.section.as_deref(), Some("c++"));
    assert!(parse.diagnostics.is_empty());
    assert_eq!(
        span_kinds(&parse),
        vec![
            SpanKind::PomodoroRoute,
            SpanKind::PomodoroBlockId,
            SpanKind::PomodoroName,
        ]
    );
    let name_span = parse
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::PomodoroName)
        .expect("pomodoro_name span");
    assert_eq!(
        &"Do work @sase:deep-fix#c++"[name_span.start..name_span.end],
        "c++"
    );

    let rejected = editor("Add context @sase+goog-exit#a+b");
    assert_eq!(codes(&rejected), vec!["invalid_drawer"]);

    let incomplete = editor("Body @:#a+b");
    assert_eq!(incomplete.mode, EditorMode::Incomplete);
    assert_eq!(incomplete.section.as_deref(), Some("a+b"));
    assert!(incomplete.diagnostics.is_empty());
    assert_eq!(incomplete.needs, vec![Need::Route, Need::PomodoroId]);

    let raw = "Do work @sase:deep-fix#c+";
    let hash = raw.find('#').expect("hash");
    let completion = field(raw, raw.len()).expect("pomodoro name");
    assert_eq!(completion.context, CompletionContext::PomodoroName);
    assert_eq!(completion.query, "c+");
    assert_eq!(completion.replacement, (hash + 1, raw.len()));

    let inside = "Do work @sase:deep-fix#c++";
    let inside_hash = inside.find('#').expect("hash");
    let inside_field =
        field(inside, inside_hash + 2).expect("cursor inside c++");
    assert_eq!(inside_field.context, CompletionContext::PomodoroName);
    assert_eq!(inside_field.query, "c");
    assert_eq!(inside_field.replacement, (inside_hash + 1, inside.len()));
    assert_eq!(
        &inside[inside_field.replacement.0..inside_field.replacement.1],
        "c++"
    );
}

#[test]
fn lua_rejects_invalid_sub_bullet_and_pomodoro_components() {
    let cases = [
        ("Add context @bad.route+id", "invalid_sub_bullet_route"),
        ("Add context @route+bad.id", "invalid_sub_bullet_block_id"),
        ("Add context @route+bad_id", "invalid_sub_bullet_block_id"),
        ("Add context @route+id#bad_id", "invalid_drawer"),
        ("Do work @bad.route:id", "invalid_pomodoro_route"),
        ("Do work @route:bad.id", "invalid_pomodoro_block_id"),
        ("Do work @route:id:extra", "invalid_pomodoro_block_id"),
        ("Do work @route:id#bad_id", "invalid_pomodoro_name"),
        ("Do work @!:id", "invalid_pomodoro_route"),
    ];

    for (raw, code) in cases {
        let parse = editor(raw);
        assert_eq!(codes(&parse), vec![code], "{raw}");
        assert_eq!(parse.diagnostics[0].severity, Severity::Error, "{raw}");
    }
}

#[test]
fn lua_keeps_middle_markers_literal_and_marker_only_bodies_empty() {
    let parse = editor("Discuss @dev:id later");
    assert_eq!(parse.mode, EditorMode::Task);
    assert_eq!(parse.body, "Discuss @dev:id later");

    let parse = editor("Discuss @dev+id later");
    assert_eq!(parse.mode, EditorMode::Task);
    assert_eq!(parse.body, "Discuss @dev+id later");

    let parse = editor("Discuss @dev^id later");
    assert_eq!(parse.mode, EditorMode::Task);
    assert_eq!(parse.body, "Discuss @dev^id later");

    for raw in ["@dev:id", "@:", "@dev+id", "@+", "@dev^id", "@^"] {
        assert_eq!(editor(raw).body, "", "{raw}");
    }
}

#[test]
fn lua_composes_clipboard_terminal_markers_around_every_picker_token() {
    // (token, mode, route, section, block_id, needs)
    let cases: &[MarkerCase] = &[
        (
            "@",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route],
        ),
        (
            "@#",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route],
        ),
        (
            "@#Ideas",
            EditorMode::Incomplete,
            None,
            Some("Ideas"),
            None,
            &[Need::Route],
        ),
        (
            "@Notes#",
            EditorMode::Bullet,
            Some("notes"),
            None,
            None,
            &[Need::Section],
        ),
        (
            "@Dev:focus-123",
            EditorMode::PomodoroTask,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "@Dev:",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::PomodoroId],
        ),
        (
            "@:focus-123",
            EditorMode::Incomplete,
            None,
            None,
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "@:",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route, Need::PomodoroId],
        ),
        (
            "@!Dev:focus-123",
            EditorMode::PomodoroTask,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "@!Dev",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::PomodoroId],
        ),
        (
            "@!",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route, Need::PomodoroId],
        ),
        (
            "@Dev+focus-123",
            EditorMode::SubBullet,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "@Dev+",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::Task],
        ),
        (
            "@+focus-123",
            EditorMode::Incomplete,
            None,
            None,
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "@+",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route, Need::Task],
        ),
        (
            "@Dev+focus-123#req",
            EditorMode::SubBullet,
            Some("dev"),
            Some("req"),
            Some("focus-123"),
            &[],
        ),
        (
            "@Dev^focus-123",
            EditorMode::Task,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "@Dev^",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::BlockId],
        ),
        (
            "@^focus-123",
            EditorMode::Incomplete,
            None,
            None,
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "@^",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route, Need::BlockId],
        ),
    ];

    for (token, mode, route, section, block_id, needs) in cases {
        for marker in ["%c", "%c3"] {
            for raw in [
                format!("Body {marker} {token}"),
                format!("Body {token} {marker}"),
            ] {
                let parse = editor(&raw);
                assert_eq!(parse.mode, *mode, "{raw}");
                assert_eq!(parse.route.as_deref(), *route, "{raw}");
                assert_eq!(parse.section.as_deref(), *section, "{raw}");
                assert_eq!(parse.block_id.as_deref(), *block_id, "{raw}");
                assert_eq!(parse.needs, needs.to_vec(), "{raw}");
                assert!(parse.diagnostics.is_empty(), "{raw}");
            }
        }
    }
}

#[test]
fn lua_clipboard_composition_body_follows_bob_terminal_extraction() {
    // Delta from Lua: Hammerspoon left `%`/`s:`/`$<N>` in the body for
    // `bob capture` to interpret, while this module extracts them into
    // structured spans. A `%c` that precedes an incomplete
    // marker still stays in the body, because `is_route_marker` (shared
    // with execution) only recognizes complete route tokens.
    assert_eq!(editor("Body %c @Dev:focus-123").body, "Body");
    assert_eq!(editor("Body @Dev:focus-123 %c").body, "Body");
    assert_eq!(editor("Body @Dev+ %c").body, "Body");
    assert_eq!(editor("Body %c @Dev+").body, "Body");
    assert_eq!(editor("Body @Dev^ %c").body, "Body");
    assert_eq!(editor("Body %c @Dev^").body, "Body");
}

#[test]
fn lua_preserves_crossed_clipboard_and_schedule_markers() {
    let cases: &[CrossedMarkerCase] = &[
        (
            "Body @Notes# %c %s2",
            EditorMode::Bullet,
            Some("notes"),
            None,
            "Body",
        ),
        (
            "Body @Notes# %s2 %c3",
            EditorMode::Bullet,
            Some("notes"),
            None,
            "Body",
        ),
        (
            "Body %c @Notes# %s2",
            EditorMode::Bullet,
            Some("notes"),
            None,
            "Body",
        ),
        (
            "Body %s2 @Notes# %c",
            EditorMode::Bullet,
            Some("notes"),
            None,
            "Body",
        ),
        (
            "Body @:focus-123 %c %s0",
            EditorMode::Incomplete,
            None,
            Some("focus-123"),
            "Body",
        ),
        (
            "Body @Dev+ %s10 %c",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            "Body",
        ),
        (
            "Body @Dev^ %s10 %c",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            "Body",
        ),
        (
            "Body @Notes# %p2 %s1",
            EditorMode::Bullet,
            Some("notes"),
            None,
            "Body",
        ),
        (
            "Body %p2 @Notes# %s1",
            EditorMode::Bullet,
            Some("notes"),
            None,
            "Body",
        ),
        (
            "Body @:focus-123 %p3 %s0",
            EditorMode::Incomplete,
            None,
            Some("focus-123"),
            "Body",
        ),
        (
            "Body @Dev+ %p4 %s10",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            "Body",
        ),
        (
            "Body @Dev^ %p4 %s10",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            "Body",
        ),
    ];

    for (raw, mode, route, block_id, body) in cases {
        let parse = editor(raw);
        assert_eq!(parse.mode, *mode, "{raw}");
        assert_eq!(parse.route.as_deref(), *route, "{raw}");
        assert_eq!(parse.block_id.as_deref(), *block_id, "{raw}");
        assert_eq!(parse.body, *body, "{raw}");
    }

    // Either-edge `%p` claims through a trailing incomplete marker plus
    // `%s0`, so the priority leaves the body the same way a trailing
    // `%p3` would.
    let parse = editor("Body %p3 @:focus-123 %s0");
    assert_eq!(parse.body, "Body");
    assert_eq!(parse.block_id.as_deref(), Some("focus-123"));
}

#[test]
fn lua_preserves_existing_note_and_section_descriptors() {
    let parse = editor("Task @");
    assert_eq!(parse.mode, EditorMode::Incomplete);
    assert_eq!(parse.body, "Task");
    assert_eq!(parse.needs, vec![Need::Route]);

    let parse = editor("Idea @#");
    assert_eq!(parse.mode, EditorMode::Incomplete);
    assert_eq!(parse.body, "Idea");
    assert_eq!(parse.section, None);

    let parse = editor("Idea @#Ideas");
    assert_eq!(parse.mode, EditorMode::Incomplete);
    assert_eq!(parse.section.as_deref(), Some("Ideas"));

    let parse = editor("Idea @Notes#");
    assert_eq!(parse.mode, EditorMode::Bullet);
    assert_eq!(parse.route.as_deref(), Some("notes"));
    assert_eq!(parse.needs, vec![Need::Section]);

    // Delta from Lua: Hammerspoon left `@route#prefix` and plain
    // `@route` tokens to `bob capture`, so it reported mode "none".
    // Bob's own grammar resolves both, and this endpoint is
    // authoritative, so it reports the resolved capture instead.
    let parse = editor("Idea @notes#time:box");
    assert_eq!(parse.mode, EditorMode::Bullet);
    assert_eq!(parse.section.as_deref(), Some("time:box"));
    assert_eq!(parse.body, "Idea");

    let parse = editor("Idea @notes#Ideas");
    assert_eq!(parse.mode, EditorMode::Bullet);
    assert_eq!(parse.section.as_deref(), Some("Ideas"));

    let parse = editor("Task @dev");
    assert_eq!(parse.mode, EditorMode::Task);
    assert_eq!(parse.route.as_deref(), Some("dev"));
    assert_eq!(parse.body, "Task");
}

#[test]
fn lua_leaves_invalid_or_unsupported_terminal_regions_to_bob_capture() {
    // These stay literal for both parsers: the terminal token is not a
    // marker Bob accepts, so nothing is extracted and nothing routes.
    for raw in [
        "Idea @Notes# 50%",
        "Idea @Notes# 100%",
        "Idea @Notes# s:18446744073709551616",
        "Idea @Notes# $18446744073709551616",
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Task, "{raw}");
        assert_eq!(parse.body, raw, "{raw}");
        assert_eq!(parse.route, None, "{raw}");
    }

    // Delta from Lua: Bob still consumes the first valid marker of each
    // kind before it stops at the duplicate or non-marker, so the body
    // loses that token while the route stays unresolved.
    let parse = editor("Idea @Notes# middle 50%");
    assert_eq!(parse.mode, EditorMode::Task);
    assert_eq!(parse.body, "Idea @Notes# middle 50%");
    assert_eq!(parse.route, None);

    for raw in ["Idea @Notes# %s1 %s2", "Idea @Notes# %p1 %p2"] {
        let parse = editor(raw);
        assert!(
            codes(&parse).contains(&"duplicate_capture_marker"),
            "{raw}: {:?}",
            parse.diagnostics
        );
    }

    // Delta from Lua: Bob resolves plain `@route` and `@route#prefix`
    // tokens itself, so these are complete captures rather than "none".
    let parse = editor("Task @dev %c");
    assert_eq!(parse.mode, EditorMode::Task);
    assert_eq!(parse.route.as_deref(), Some("dev"));
    assert_eq!(parse.body, "Task");

    let parse = editor("Idea @notes#Ideas %c");
    assert_eq!(parse.mode, EditorMode::Bullet);
    assert_eq!(parse.section.as_deref(), Some("Ideas"));
    assert_eq!(parse.body, "Idea");
}

#[test]
fn execution_ordinary_single_line_capture_has_no_sub_bullets() {
    let parsed = execute("buy milk @groceries").expect("parse");
    assert!(parsed.sub_bullets.is_empty());
}

#[test]
fn execution_retired_double_colon_is_a_usage_error() {
    for raw in [
        "Do thing @Dev::Foo-Bar",
        "@Dev::Foo-Bar Do thing",
        "body @cash::",
        "body @::id",
    ] {
        let error = execute(raw).expect_err(raw);
        assert_eq!(error, RETIRED_DOUBLE_COLON_ERROR, "{raw}");
    }
}

#[test]
fn execution_parses_equals_family_starts_alongside_close() {
    // Exact starts: bare and counted suffixes mirror `se<X>` timing.
    for (raw, suffix, duration, offset, later) in [
        ("=", "", 5, 0, 0),
        ("  =  ", "", 5, 0, 0),
        ("=-", "-", 5, 1, 0),
        ("=3", "3", 3, 0, 0),
        ("=-2", "-2", 5, 2, 0),
        ("=3-", "3-", 3, 1, 0),
        ("=2-1", "2-1", 2, 1, 0),
        ("=+", "+", 5, 0, 1),
        ("=+3", "+3", 5, 0, 3),
        ("=3+", "3+", 3, 0, 1),
        ("=3+2", "3+2", 3, 0, 2),
        ("=+03", "+03", 5, 0, 3),
        ("=0", "0", 0, 0, 0),
        ("=03", "03", 3, 0, 0),
    ] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(parsed.body, raw.trim(), "{raw}");
        match parsed.kind {
            CaptureKind::PomodoroStart { spec, .. } => {
                assert_eq!(spec.raw, suffix, "{raw}");
                assert_eq!(spec.duration_units, duration, "{raw}");
                assert_eq!(spec.offset_units, offset, "{raw}");
                assert_eq!(spec.later_units, later, "{raw}");
            }
            other => panic!("{raw}: expected start, got {other:?}"),
        }
    }
    // A counted token with extra text, markers, or child lines echoes
    // the typed token in its shape error; an exact token with child
    // lines fails bare or counted. Never a task.
    for (raw, token, suffix) in [
        ("=3 more", "=3", "3"),
        ("=-2 @work", "=-2", "-2"),
        ("=\n- child", "=", ""),
        ("=2\n- child", "=2", "2"),
    ] {
        let error = execute(raw).expect_err(raw);
        assert_eq!(
            error,
            format!(
                "Pomodoro start `{token}` must be the whole capture item; remove extra text, markers, or child lines (to start a task's session instead, use `^route:block-id={suffix}`)"
            ),
            "{raw}"
        );
    }
    assert_eq!(
        execute("=3s:1").expect_err("named start with extra text"),
        "Pomodoro start `=3s` must be the whole capture item; remove extra text, markers, or child lines (to start a task's session in a named Pomodoro instead, use `^route:block-id#s=3`)"
    );
    // A bare name may follow a leading timing, or carry timing as its
    // trailing digit run. Hash remains for names with an initial digit or
    // a dash; hash names cannot carry trailing timing.
    for (raw, name, timing, duration) in [
        ("=bugs", "bugs", "", 5),
        ("=3bugs", "bugs", "3", 3),
        ("=bugs3", "bugs", "3", 3),
        ("=fix10", "fix", "10", 10),
        ("=3#deep-work", "deep-work", "3", 3),
        ("=#2fa", "2fa", "", 5),
        ("=3#2fa", "2fa", "3", 3),
        ("=3#\"DEEP WORK\"", "DEEP WORK", "3", 3),
        ("=fix2+", "fix", "2+", 2),
        ("=fix+3", "fix", "+3", 5),
        ("=bugs+2", "bugs", "+2", 5),
        ("=bob+decks", "bob+decks", "", 5),
        ("=bob+2fa", "bob+2fa", "", 5),
        ("=b2b+2", "b2b", "+2", 5),
        ("=xx+", "xx", "+", 5),
        ("=#c++", "c++", "", 5),
        ("=3#c++", "c++", "3", 3),
        ("=+#c++", "c++", "+", 5),
        ("=bob+decks2+3", "bob+decks", "2+3", 2),
        ("=fix2+~1", "fix", "2+", 2),
    ] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        match parsed.kind {
            CaptureKind::PomodoroStart {
                pomodoro_name,
                spec,
                ..
            } => {
                assert_eq!(pomodoro_name.as_deref(), Some(name), "{raw}");
                assert_eq!(spec.raw, timing, "{raw}");
                assert_eq!(spec.duration_units, duration, "{raw}");
            }
            other => panic!("{raw}: expected named start, got {other:?}"),
        }
    }
    for (raw, suggestion) in [
        ("=#bugs", "=bugs"),
        ("=3#bugs", "=3bugs"),
        ("=bugs@3", "=bugs3"),
        ("=bugs~2@3", "=bugs3~2"),
        ("=#fix@3", "=fix3"),
        ("=#deep-work@3", "=3#deep-work"),
    ] {
        let error = execute(raw).expect_err(raw);
        assert!(error.contains(suggestion), "{raw}: {error}");
        execute(suggestion).expect("suggested start stays executable");
    }
    let twice = execute("=3#fix@2").expect_err("leading plus @");
    assert!(
        twice.contains("=3fix") && twice.contains("=fix2"),
        "{twice}"
    );
    execute("=3fix").expect("keep-leading twice spelling");
    execute("=fix2").expect("keep-trailing twice spelling");
    let dashed_twice = execute("=3#deep-work@5").expect_err("non-bare twice");
    assert!(
        dashed_twice.contains("=3#deep-work")
            && dashed_twice.contains("=5#deep-work"),
        "{dashed_twice}"
    );
    let close_shaped = execute("=3x").expect_err("equals-sized close");
    assert!(
        close_shaped.contains("`=3x` is not a start")
            && close_shaped.contains("`3x`")
            && close_shaped.contains("=3#x"),
        "{close_shaped}"
    );
    // Oversized values fail the shared start overflow before any write.
    let overflow = execute("=99999999999999999999999").expect_err("overflow");
    assert_eq!(overflow, POMODORO_START_OVERFLOW_ERROR, "{overflow}");
    // Bare tokens with prose, other close shapes, and mid-body tokens
    // stay ordinary tasks.
    for raw in [
        "= foo",
        "=- foo",
        "== foo",
        "==foo",
        "===",
        "==xyz",
        "==important== thing",
        "=-)",
        "Plan =3",
        "Plan ==3",
        "a=3",
    ] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(parsed.kind, CaptureKind::Task, "{raw}");
    }
    // A forced route rejects an exact start with the start copy.
    let forced = parse_capture_text_with_options(
        "=3",
        Some("work"),
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect_err("forced");
    assert_eq!(forced, POMODORO_START_FORCED_ERROR, "{forced}");
    // Close shapes keep today's meaning.
    let close = execute("x").expect("close");
    assert!(matches!(close.kind, CaptureKind::PomodoroClose { .. }), "x");
    let inline = execute("x more").expect("inline entry");
    match inline.kind {
        CaptureKind::PomodoroClose { spec } => {
            assert_eq!(spec.raw, "x", "x more");
            assert_eq!(spec.log.len(), 1, "x more");
            assert_eq!(spec.log[0].index, Some(1), "x more");
            assert_eq!(spec.log[0].text, "more", "x more");
        }
        other => panic!("x more: expected close, got {other:?}"),
    }
    assert_eq!(inline.body, "x", "x more");
    for raw in ["=xx", "=xa", "=xmas", "=Xmas", "=Bugs"] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        match parsed.kind {
            CaptureKind::PomodoroStart {
                pomodoro_name_is_literal: false,
                ref spec,
                ref pomodoro_name,
            } => {
                assert_eq!(spec.raw, "", "{raw}");
                assert_eq!(spec.duration_units, 5, "{raw}");
                assert_eq!(pomodoro_name.as_deref(), Some(&raw[1..]), "{raw}");
            }
            other => panic!("{raw}: expected named start, got {other:?}"),
        }
    }
    // Mid-body `=word` and doubled `=` stay prose.
    for raw in ["Plan =bugs", "==bugs", "==important==", "=>", "= bugs"] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(parsed.kind, CaptureKind::Task, "{raw}");
    }
    // A present-but-empty `!` keeps wildcard intent, so `x!` closes all links.
    let defaulted = execute("x!").expect("defaulted close");
    match defaulted.kind {
        CaptureKind::PomodoroClose { spec } => {
            assert!(spec.complete.is_empty(), "x!");
            assert!(spec.complete_all, "x!");
        }
        other => panic!("x!: expected close, got {other:?}"),
    }
    // A dangling separator is an editing state: strict execution rejects
    // it instead of guessing.
    let dangling = execute("x~").expect_err("dangling close");
    assert!(
        dangling.contains("`x~` is incomplete: type a task number after `~`"),
        "{dangling}"
    );
}

#[test]
fn signed_start_forms_share_the_lexer_editor_and_link_contract() {
    for (raw, duration, offset, later, name) in [
        ("=+fix", 5, 0, 1, Some("fix")),
        ("=fix+", 5, 0, 1, Some("fix")),
        ("=fix2+", 2, 0, 1, Some("fix")),
        ("=bugs+2", 5, 0, 2, Some("bugs")),
        ("=3+1#deep-work", 3, 0, 1, Some("deep-work")),
        ("@foo:bar=fix2+", 2, 0, 1, Some("fix")),
        ("@foo:bar=+3", 5, 0, 3, None),
        ("@foo:bar=3+", 3, 0, 1, None),
        ("@foo:bar#fix=+2", 5, 0, 2, Some("fix")),
        ("Write outline @sase:outline=+2", 5, 0, 2, None),
    ] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        let spec = match parsed.kind {
            CaptureKind::PomodoroStart {
                spec,
                pomodoro_name,
                ..
            } => {
                assert_eq!(pomodoro_name.as_deref(), name, "{raw}");
                spec
            }
            CaptureKind::Pomodoro {
                start: Some(spec),
                pomodoro_name,
                ..
            }
            | CaptureKind::PomodoroLink {
                start: Some(spec),
                pomodoro_name,
                ..
            } => {
                assert_eq!(pomodoro_name.as_deref(), name, "{raw}");
                spec
            }
            other => panic!("{raw}: expected signed start, got {other:?}"),
        };
        assert_eq!(spec.duration_units, duration, "{raw}");
        assert_eq!(spec.offset_units, offset, "{raw}");
        assert_eq!(spec.later_units, later, "{raw}");

        let parsed = editor(raw);
        assert!(
            parsed.diagnostics.is_empty(),
            "{raw}: {:?}",
            parsed.diagnostics
        );
        assert!(
            parsed
                .pomodoro_start
                .as_ref()
                .is_some_and(|spec| spec.later_units == later),
            "{raw}: {:?}",
            parsed.pomodoro_start
        );
    }
}

#[test]
fn signed_start_refusals_are_teaching_errors_and_prose_stays_prose() {
    for (raw, expected) in [
        ("=+0", "`+0` moves nothing"),
        ("=3+0", "`+0` moves nothing"),
        ("=3-1+2", "takes one offset"),
        ("=+1-2", "takes one offset"),
        ("=3+1+2", "takes one offset"),
        ("=2-1-", "takes one offset"),
        ("=c++", "ends in two `+`"),
        ("=fix++", "ends in two `+`"),
        ("=fix2++", "ends in two `+`"),
        ("=c++3", "ends in two `+`"),
        ("=x+", "cannot start a Pomodoro named `X`"),
        ("=fix2+0", "`+0` moves nothing"),
    ] {
        let error = execute(raw).expect_err(raw);
        assert!(error.contains(expected), "{raw}: {error}");
        let edit = editor(raw);
        assert_eq!(edit.mode, EditorMode::PomodoroStart, "{raw}");
        assert_eq!(edit.diagnostics.len(), 1, "{raw}");
        assert_eq!(edit.diagnostics[0].code, "invalid_pomodoro_start", "{raw}");
        assert!(
            edit.diagnostics[0].message.contains(expected),
            "{raw}: {:?}",
            edit.diagnostics[0]
        );
    }
    let doubled = execute("=fix++").expect_err("=fix++");
    assert!(doubled.contains("=fix+"), "{doubled}");
    assert!(doubled.contains("=fix ++"), "{doubled}");
    assert!(doubled.contains("=#fix++"), "{doubled}");
    assert!(doubled.contains("FIX++"), "{doubled}");
    let plus_zero = execute("=fix2+0").expect_err("=fix2+0");
    assert!(plus_zero.contains("=fix2"), "{plus_zero}");
    assert!(plus_zero.contains("=fix2+"), "{plus_zero}");

    let link = execute("@r:id=c++").expect_err("@r:id=c++");
    assert!(link.contains("ends in two `+`"), "{link}");
    assert!(link.contains("@r:id=c+"), "{link}");
    assert!(link.contains("@r:id=c ++"), "{link}");
    assert!(link.contains("@r:id=#c++"), "{link}");
    let link_edit = editor("@r:id=c++");
    assert_eq!(link_edit.mode, EditorMode::PomodoroLink);
    assert_eq!(link_edit.diagnostics.len(), 1);
    assert_eq!(link_edit.diagnostics[0].code, "invalid_pomodoro_link");

    for raw in ["=- foo", "=+ foo", "=-)", "=+)", "Plan =+3"] {
        assert_eq!(execute(raw).expect(raw).kind, CaptureKind::Task, "{raw}");
        assert_ne!(editor(raw).mode, EditorMode::PomodoroStart, "{raw}");
    }
}

#[test]
fn named_signed_start_refusals_keep_typed_names_and_timing_ranges() {
    for (raw, first, second, range) in [
        ("=fix2+00", "=fix2", "=fix2+", (4, 8)),
        ("=2+00fix", "=2fix", "=2+fix", (1, 5)),
        ("=3+00#deep-work", "=3#deep-work", "=3+#deep-work", (1, 5)),
        (
            "=3+00#\"DEEP WORK\"",
            "=3#\"DEEP WORK\"",
            "=3+#\"DEEP WORK\"",
            (1, 5),
        ),
        ("=fix3-1+2", "=fix3-1", "=fix3+2", (4, 9)),
        ("=3-1+2fix", "=3-1fix", "=3+2fix", (1, 6)),
    ] {
        let error = execute(raw).expect_err(raw);
        assert!(error.contains(first), "{raw}: {error}");
        assert!(error.contains(second), "{raw}: {error}");
        let edit = editor(raw);
        assert_eq!(edit.mode, EditorMode::PomodoroStart, "{raw}");
        assert_eq!(edit.diagnostics.len(), 1, "{raw}");
        assert_eq!(edit.diagnostics[0].code, "invalid_pomodoro_start", "{raw}");
        assert_eq!(edit.diagnostics[0].range, Some(range), "{raw}");
        assert_eq!(edit.diagnostics[0].message, error, "{raw}");
    }

    for (raw, timing, first, second) in [
        (
            "@r:id#deep=3-1+2",
            "3-1+2",
            "@r:id#deep=3-1",
            "@r:id#deep=3+2",
        ),
        (
            "@r:id=3-1+2#deep-work",
            "3-1+2",
            "@r:id=3-1#deep-work",
            "@r:id=3+2#deep-work",
        ),
        (
            "@r:id=+00#\"DEEP WORK\"",
            "+00",
            "@r:id=#\"DEEP WORK\"",
            "@r:id=+#\"DEEP WORK\"",
        ),
    ] {
        let error = execute(raw).expect_err(raw);
        assert!(error.contains(first), "{raw}: {error}");
        assert!(error.contains(second), "{raw}: {error}");
        let edit = editor(raw);
        assert_eq!(edit.diagnostics.len(), 1, "{raw}");
        assert_eq!(edit.diagnostics[0].code, "invalid_pomodoro_start", "{raw}");
        assert_eq!(edit.diagnostics[0].message, error, "{raw}");
        let start = raw.find(timing).expect("timing");
        assert_eq!(
            edit.diagnostics[0].range,
            Some((start, start + timing.len())),
            "{raw}"
        );
    }
}

#[test]
fn pomodoro_link_operator_body_folds_only_unambiguous_unsigned_shifts() {
    for (raw, folded, operator) in [
        ("@r:id=#deep-work ++3", Some("@r:id=+3#deep-work"), "++3"),
        ("@r:id=3#deep-work ++2", Some("@r:id=3+2#deep-work"), "++2"),
        (
            "@r:id=#\"DEEP WORK\" ++3",
            Some("@r:id=+3#\"DEEP WORK\""),
            "++3",
        ),
        ("++3 @r:id=", Some("@r:id=+3"), "++3"),
        ("@r:id=+3 ++2", None, "++2"),
        ("@r:id= ++3 ++2", None, "++3"),
        ("^r:id=3 ++2", Some("^r:id=3+2"), "++2"),
    ] {
        let error = execute(raw).expect_err(raw);
        assert!(
            error.contains("session operators beside a Pomodoro link start"),
            "{raw}: {error}"
        );
        match folded {
            Some(folded) => {
                assert!(error.contains(folded), "{raw}: {error}");
                assert!(error.contains("minutes later"), "{raw}: {error}");
                assert!(
                    error.contains("put the shift on its own capture item"),
                    "{raw}: {error}"
                );
            }
            None => assert!(
                !error.contains("fold this shift")
                    && error.contains("each operator on its own capture item"),
                "{raw}: {error}"
            ),
        }
        let edit = editor(raw);
        assert_eq!(edit.diagnostics.len(), 1, "{raw}");
        assert_eq!(edit.diagnostics[0].code, "invalid_pomodoro_link", "{raw}");
        assert_eq!(edit.diagnostics[0].message, error, "{raw}");
        let start = raw.find(operator).expect("operator");
        let last_operator = raw
            .split_whitespace()
            .filter(|token| token.starts_with('+') || token.starts_with('-'))
            .next_back()
            .expect("operator body");
        let end = raw.rfind(last_operator).expect("last operator")
            + last_operator.len();
        assert_eq!(edit.diagnostics[0].range, Some((start, end)), "{raw}");
    }

    for raw in ["@r:id= ++3 fix", "Fix the ++3 issue @r:id="] {
        execute(raw).expect(raw);
        assert!(editor(raw).diagnostics.is_empty(), "{raw}");
    }
}

#[test]
fn execution_treats_leading_and_trailing_timing_as_equivalent() {
    fn assert_equivalent(bare: &str, hashed: &str) {
        match (execute_draft(bare), execute_draft(hashed)) {
            (Ok(left), Ok(right)) => {
                assert_eq!(
                    left.items.len(),
                    right.items.len(),
                    "{bare} vs {hashed}"
                );
                for (left_item, right_item) in
                    left.items.iter().zip(right.items.iter())
                {
                    assert_eq!(
                        left_item.parsed.kind, right_item.parsed.kind,
                        "{bare} vs {hashed} item {}",
                        left_item.index
                    );
                    assert_eq!(
                        left_item.parsed.route, right_item.parsed.route,
                        "{bare} vs {hashed} item {}",
                        left_item.index
                    );
                }
            }
            (Err(_), Err(_)) => {}
            (Ok(_), Err(error)) => panic!("{hashed} failed: {error}"),
            (Err(error), Ok(_)) => panic!("{bare} failed: {error}"),
        }
        let left = editor(bare);
        let right = editor(hashed);
        assert_eq!(left.mode, right.mode, "{bare} vs {hashed}");
        assert_eq!(left.route, right.route, "{bare} vs {hashed}");
        assert_eq!(left.section, right.section, "{bare} vs {hashed}");
        assert_eq!(left.block_id, right.block_id, "{bare} vs {hashed}");
        assert_eq!(left.needs, right.needs, "{bare} vs {hashed}");
        assert_eq!(
            left.pomodoro_start, right.pomodoro_start,
            "{bare} vs {hashed}"
        );
        assert_eq!(
            left.pomodoro_close, right.pomodoro_close,
            "{bare} vs {hashed}"
        );
        assert_eq!(codes(&left), codes(&right), "{bare} vs {hashed}");
        assert_eq!(left.items.len(), right.items.len(), "{bare} vs {hashed}");
        for (left_item, right_item) in left.items.iter().zip(right.items.iter())
        {
            assert_eq!(
                left_item.mode, right_item.mode,
                "{bare} vs {hashed} item {}",
                left_item.index
            );
            assert_eq!(
                left_item.section, right_item.section,
                "{bare} vs {hashed} item {}",
                left_item.index
            );
            assert_eq!(
                left_item.needs, right_item.needs,
                "{bare} vs {hashed} item {}",
                left_item.index
            );
            assert_eq!(
                left_item.pomodoro_start, right_item.pomodoro_start,
                "{bare} vs {hashed} item {}",
                left_item.index
            );
            assert_eq!(
                left_item.pomodoro_close, right_item.pomodoro_close,
                "{bare} vs {hashed} item {}",
                left_item.index
            );
            assert_eq!(
                left_item
                    .diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic.code)
                    .collect::<Vec<_>>(),
                right_item
                    .diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic.code)
                    .collect::<Vec<_>>(),
                "{bare} vs {hashed} item {}",
                left_item.index
            );
        }
    }
    for (before, after) in [
        ("=3bugs", "=bugs3"),
        ("=3bugs~2", "=bugs3~2"),
        ("x =3bugs", "x =bugs3"),
        ("=3bugs +2", "=bugs3 +2"),
        ("x wired it =3bugs", "x wired it =bugs3"),
    ] {
        assert_equivalent(before, after);
    }
}

#[test]
fn execution_teaches_bare_named_start_shape_in_the_typed_spelling() {
    assert_eq!(
        execute("=deep work").expect_err("multi-word"),
        "Pomodoro start `=deep` must be the whole capture item; remove extra text, markers, or child lines (to start a task's session in a named Pomodoro instead, use `^route:block-id#deep=`); to name a multi-word Pomodoro, join the words with `-`: `=deep-work`"
    );
    assert_eq!(
        execute("=#deep").expect_err("retired bare-name hash"),
        "`=#deep` is retired: `#` is only for names a bare start cannot spell; write `=deep`"
    );
    let extra_equals = execute("=bugs=3").expect_err("extra equals timing");
    assert!(
        extra_equals.contains("=bugs3") && extra_equals.contains("=3bugs"),
        "{extra_equals}"
    );
    execute("=bugs3").expect("beside spelling stays executable");
    execute("=3bugs").expect("before spelling stays executable");
    let dangling = execute("=bugs@").expect_err("retired at timing");
    assert!(dangling.contains("retired"), "{dangling}");
    assert!(dangling.contains("=bugs3"), "{dangling}");
    let dangling_edit = editor("=bugs@");
    assert_eq!(dangling_edit.mode, EditorMode::PomodoroStart);
    assert_eq!(codes(&dangling_edit), vec!["invalid_pomodoro_start"]);
    assert_eq!(dangling_edit.diagnostics[0].message, dangling);
    let extra_edit = editor("=bugs=3");
    assert_eq!(extra_edit.mode, EditorMode::PomodoroStart);
    assert_eq!(codes(&extra_edit), vec!["invalid_pomodoro_start"]);
    assert_eq!(extra_edit.diagnostics[0].message, extra_equals);
    assert_eq!(
        execute("=x#bugs").expect_err("retired close-hash"),
        "`=x#bugs` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x =bugs`"
    );
}

#[test]
fn execution_retires_claimed_doubled_start_family() {
    for raw in [
        "==",
        "==3",
        "==#deep-work",
        "==3bugs~2",
        "==3bugs",
        "==#",
        "==~",
        "==3bugs",
        "==3 more",
        "==~2,",
    ] {
        let token = raw.split_whitespace().next().unwrap_or(raw);
        let rewrite = token.strip_prefix('=').expect("doubled token");
        assert_eq!(
            execute(raw).expect_err(raw),
            format!("`{token}` is retired: `=` restarts or swaps the running Pomodoro by itself; write `{rewrite}`"),
            "{raw}"
        );
    }
    for (raw, rewrite) in
        [("==x", "x"), ("==X1", "x1"), ("==*", "x*"), ("==!2", "x!2")]
    {
        assert_eq!(
            execute(raw).expect_err(raw),
            format!("`{raw}` is not a close: close the running Pomodoro with `{rewrite}`"),
            "{raw}"
        );
    }
    assert!(execute("==3deep")
        .expect_err("double start")
        .contains("write `=3deep`"),);
    for prose in ["== foo", "==foo", "==deep", "==xyz", "==important== thing"] {
        assert_eq!(
            execute(prose).expect(prose).kind,
            CaptureKind::Task,
            "{prose}"
        );
    }
}

#[test]
fn execution_plus_sub_bullet_does_not_conflict_with_authored_plus_child() {
    let parsed =
        execute("parent line\n+ authored child @dev+focus-123\n+ second child")
            .expect("parse");
    assert_eq!(parsed.body, "parent line");
    assert_eq!(parsed.route.as_deref(), Some("dev"));
    assert_eq!(
        parsed.kind,
        CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId("focus-123".to_string()),
            section: None,
        }
    );
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec!["authored child", "second child"]
    );
}

#[test]
fn execution_parses_three_component_sub_bullet_markers() {
    let cases = [
        (
            "Postgres 17 minimum @foo+bar#requirements",
            "Postgres 17 minimum",
            "requirements",
            None,
            None,
        ),
        (
            "@foo+bar#requirements Postgres 17 minimum",
            "Postgres 17 minimum",
            "requirements",
            None,
            None,
        ),
        (
            "note @foo+bar#future-work %s1",
            "note",
            "future-work",
            Some(1),
            None,
        ),
        (
            "note %s1 @foo+bar#future-work",
            "note",
            "future-work",
            Some(1),
            None,
        ),
        ("note %p2 @foo+bar#\"Q&A\"", "note", "Q&A", None, Some(2)),
        ("note @foo+bar#\"Q&A\" %p2", "note", "Q&A", None, Some(2)),
        (
            "note %c @foo+bar#non-goals",
            "note",
            "non-goals",
            None,
            None,
        ),
        (
            "note @foo+bar#non-goals %c",
            "note",
            "non-goals",
            None,
            None,
        ),
    ];
    for (raw, body, section, scheduled, priority) in cases {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(parsed.body, body, "{raw}");
        assert_eq!(parsed.route.as_deref(), Some("foo"), "{raw}");
        assert_eq!(parsed.scheduled_offset, scheduled, "{raw}");
        assert_eq!(parsed.priority_level, priority, "{raw}");
        let expected_exact = section == "Q&A";
        assert_eq!(
            parsed.kind,
            CaptureKind::SubBullet {
                target: SubBulletTarget::BlockId("bar".to_string()),
                section: Some(DrawerSelector {
                    text: section.to_string(),
                    exact: expected_exact,
                }),
            },
            "{raw}"
        );
    }
}

#[test]
fn execution_three_component_marker_composes_on_multiline_first_line_only() {
    let parsed = execute(
        "@foo+bar#requirements parent line\n- first child\n- second child",
    )
    .expect("parse");
    assert_eq!(parsed.body, "parent line");
    assert_eq!(
        parsed.kind,
        CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId("bar".to_string()),
            section: Some(DrawerSelector {
                text: "requirements".to_string(),
                exact: false,
            }),
        }
    );
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec!["first child", "second child"]
    );

    let parsed = execute(
        "parent line\n- first child @foo+bar#requirements\n- second child",
    )
    .expect("trailing child marker");
    assert_eq!(parsed.body, "parent line");
    assert_eq!(parsed.route.as_deref(), Some("foo"));
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec!["first child", "second child"]
    );

    let parsed = execute("parent @foo+bar#req later\n- child")
        .expect("mid-text stays literal");
    assert_eq!(parsed.body, "parent @foo+bar#req later");
    assert_eq!(parsed.kind, CaptureKind::Task);
    assert_eq!(parsed.route, None);
}

#[test]
fn execution_keeps_pomodoro_note_and_other_families_unchanged() {
    let parsed =
        execute("remembered to bump the timeout %n").expect("bare hash");
    assert_eq!(parsed.kind, CaptureKind::PomodoroNote);
    assert_eq!(parsed.body, "remembered to bump the timeout");

    let parsed = execute("Some note @foo#Ideas").expect("note bullet");
    assert!(matches!(
        parsed.kind,
        CaptureKind::Bullet {
            section_prefix: Some(ref prefix),
            exact: false,
            block_id: None,
        } if prefix == "Ideas"
    ));

    let parsed = execute("Do thing @foo^id").expect("caret");
    assert!(matches!(parsed.kind, CaptureKind::TaskWithBlockId { .. }));

    let parsed = execute("Do thing @foo:id").expect("colon");
    assert!(matches!(parsed.kind, CaptureKind::Pomodoro { .. }));

    let error = execute("Do thing @foo::id").expect_err("retired");
    assert_eq!(error, RETIRED_DOUBLE_COLON_ERROR);
}

#[test]
fn project_note_markers_stay_in_their_families() {
    // (token, sub-bullet, task-block-ID, pomodoro)
    let cases: &[(&str, bool, bool, bool)] = &[
        ("@cash^goog-exit@", false, true, false),
        ("@cash^goog-exit@#bugs", false, true, false),
        ("@cash^goog-exit#bugs@", false, true, false),
        ("@cash:goog-exit+", false, false, true),
        ("@cash:goog-exit+#bugs", false, false, true),
        // A `+` inside the Pomodoro name is name charset, not a sigil.
        ("@sase:deep-fix#bugs+", false, false, true),
        ("@cash+goog-exit", true, false, false),
        ("@cash^goog-exit", false, true, false),
        ("@cash:goog-exit", false, false, true),
        ("@cash:goog-exit#bugs", false, false, true),
    ];
    for (token, sub_bullet, task_block_id, pomodoro) in cases {
        assert_eq!(
            is_sub_bullet_marker_candidate(token),
            *sub_bullet,
            "{token}"
        );
        assert_eq!(
            is_task_block_id_marker_candidate(token),
            *task_block_id,
            "{token}"
        );
        assert_eq!(is_pomodoro_marker_candidate(token), *pomodoro, "{token}");
    }
}

#[test]
fn execution_parses_project_note_markers() {
    let parsed = execute("Finish it @cash^goog-exit@").expect("caret seal");
    assert_eq!(parsed.route.as_deref(), Some("cash"));
    assert_eq!(parsed.body, "Finish it");
    assert_eq!(
        parsed.kind,
        CaptureKind::ProjectNote {
            pomodoro_name_is_literal: false,
            block_id: "goog-exit".to_string(),
            pomodoro_name: None,
            form: ProjectNoteForm::Create,
        }
    );

    // A named project-note marker parses at the token level; the item
    // level rejects it as unused until task bullets can name IDs.
    let token = parse_task_block_id_route_token("@cash^goog-exit@#bugs")
        .expect("named project note");
    assert_eq!(token.route.as_deref(), Some("cash"));
    assert_eq!(
        token.kind,
        CaptureKind::ProjectNote {
            pomodoro_name_is_literal: false,
            block_id: "goog-exit".to_string(),
            pomodoro_name: Some("bugs".to_string()),
            form: ProjectNoteForm::Create,
        }
    );

    // A `+` inside the Pomodoro name is name charset, not a seal.
    let token = parse_task_block_id_route_token("@cash^goog-exit@#c++")
        .expect("plus in project-note pomodoro name");
    assert_eq!(
        token.kind,
        CaptureKind::ProjectNote {
            pomodoro_name_is_literal: false,
            block_id: "goog-exit".to_string(),
            pomodoro_name: Some("c++".to_string()),
            form: ProjectNoteForm::Create,
        }
    );

    // The retired `:` project-note forms fail with a teaching error.
    let error =
        execute("Finish it @cash:goog-exit+").expect_err("retired colon plus");
    assert_eq!(
        error,
        retired_project_note_marker_error(
            "@cash:goog-exit+",
            "cash",
            "goog-exit",
            None
        )
    );
    let error = execute("Finish it @cash:goog-exit+#bugs")
        .expect_err("retired named colon plus");
    assert_eq!(
        error,
        retired_project_note_marker_error(
            "@cash:goog-exit+#bugs",
            "cash",
            "goog-exit",
            Some("bugs")
        )
    );

    // A trailing `+` on a `:` Pomodoro name is not a sigil.
    let parsed = execute("Finish it @sase:deep-fix#bugs+")
        .expect("plus in pomodoro name");
    assert_eq!(
        parsed.kind,
        CaptureKind::Pomodoro {
            pomodoro_name_is_literal: false,
            block_id: "deep-fix".to_string(),
            pomodoro_name: Some("bugs+".to_string()),
            start: None,
            close: None,
        }
    );
}

#[test]
fn execution_parses_project_note_offer_markers() {
    let parsed = execute("Finish it @cash:goog-exit@").expect("offer seal");
    assert_eq!(parsed.route.as_deref(), Some("cash"));
    assert_eq!(parsed.body, "Finish it");
    assert_eq!(
        parsed.kind,
        CaptureKind::ProjectNote {
            pomodoro_name_is_literal: false,
            block_id: "goog-exit".to_string(),
            pomodoro_name: None,
            form: ProjectNoteForm::Offer,
        }
    );

    let parsed =
        execute("Finish it @cash:goog-exit@#bugs").expect("named offer");
    assert_eq!(
        parsed.kind,
        CaptureKind::ProjectNote {
            pomodoro_name_is_literal: false,
            block_id: "goog-exit".to_string(),
            pomodoro_name: Some("bugs".to_string()),
            form: ProjectNoteForm::Offer,
        }
    );

    let parsed = execute("Finish it @cash:goog-exit@#\"Lit Name\"")
        .expect("literal offer name");
    assert_eq!(
        parsed.kind,
        CaptureKind::ProjectNote {
            pomodoro_name_is_literal: true,
            block_id: "goog-exit".to_string(),
            pomodoro_name: Some("LIT NAME".to_string()),
            form: ProjectNoteForm::Offer,
        }
    );

    // The retired `:` forms teach both sealed alternatives.
    let error =
        execute("Finish it @cash:goog-exit+").expect_err("retired offer");
    assert!(
        error.contains("is retired")
            && error.contains("@cash:goog-exit@")
            && error.contains("@cash^goog-exit@"),
        "{error}"
    );
    let error = execute("Finish it @cash:goog-exit+#bugs")
        .expect_err("retired named offer");
    assert!(
        error.contains("is retired")
            && error.contains("@cash:goog-exit@#bugs")
            && error.contains("@cash^goog-exit@#bugs"),
        "{error}"
    );

    // Misordered seals, junk after the seal, and `=` suffixes refuse.
    for (raw, needle) in [
        (
            "Finish it @cash:goog-exit#bugs@",
            "right after the block ID: `@cash:goog-exit@#bugs`",
        ),
        (
            "Finish it @cash:goog-exit@x",
            "the project-note `@` ends the marker",
        ),
        (
            "Finish it @cash:goog-exit@@",
            "the project-note `@` ends the marker",
        ),
        (
            "Finish it @cash:goog-exit@+",
            "the project-note `@` ends the marker",
        ),
        ("Finish it @cash:goog-exit@=3", "start suffix `=<X>`"),
        ("Finish it @cash:goog-exit@=x", "close suffix `=x`"),
    ] {
        let error = execute(raw).expect_err(raw);
        assert!(error.contains(needle), "{raw}: {error}");
    }

    // A solo offer marker with no body is a missing-text error, never a
    // Pomodoro link.
    let error = execute("@cash:goog-exit@").expect_err("solo offer");
    assert!(!error.is_empty(), "solo offer must fail");

    // A route-less `@:id@` is an editor route need and an execution route
    // error, never literal task text; an ID-less `@r:@` keeps the family
    // wording.
    let error = execute("Finish it @:goog-exit@").expect_err("route-less");
    assert_eq!(error, POMODORO_ROUTE_ERROR, "{error}");
    let error = execute("Finish it @cash:@").expect_err("missing ID");
    assert_eq!(error, POMODORO_BLOCK_ID_ERROR, "{error}");
}

#[test]
fn execution_refuses_route_less_sealed_project_note_offers() {
    // Leading and trailing destination positions, bare and named, quoted
    // names, multibyte body text, and an ID-less seal all refuse with the
    // Pomodoro route error instead of falling through to prose.
    for raw in [
        "Finish packet @:pkt@",
        "Finish packet @:pkt@#admin",
        "Finish packet @:pkt@#\"Lit Name\"",
        "@:pkt@ Finish packet",
        "@:pkt@#admin Finish packet",
        "@:pkt@#\"Lit Name\" Finish packet",
        "@:pkt@",
        "@:pkt@#admin",
        "@:@",
        "Finish packet @:@",
        "Finish packet @:@#admin",
        "Ünï packet 日本 @:pkt@#admin",
        "Ünï packet 日本 @:pkt@",
        // Authored children do not change the refusal.
        "Finish packet @:pkt@\n- Draft memo",
        "Finish packet @:pkt@#admin\n- Draft memo\n  - nested",
        "@:pkt@#\"Lit Name\" Finish packet\n- Draft memo",
        // Suffixes on a seal still read as the route-less sealed family.
        "Finish packet @:pkt@=3",
    ] {
        let error = execute(raw).expect_err(raw);
        assert_eq!(error, POMODORO_ROUTE_ERROR, "{raw}: {error}");
        // The draft path adds the item/line prefix to the same error.
        let error = execute_draft(raw).expect_err(raw);
        assert_eq!(
            error,
            format!(
                "capture item 1 starting on line 1: {POMODORO_ROUTE_ERROR}"
            ),
            "{raw}"
        );
    }

    // A routed offer on the same drafts still parses, and the unsealed
    // route-less forms and mid-prose tokens stay literal task text.
    for raw in [
        "Finish packet @cash:pkt@",
        "Finish packet @cash:pkt@#admin",
        "Finish packet @cash:pkt@#\"Lit Name\"",
    ] {
        let parsed = execute(raw).expect(raw);
        assert!(
            matches!(
                parsed.kind,
                CaptureKind::ProjectNote {
                    form: ProjectNoteForm::Offer,
                    ..
                }
            ),
            "{raw}: {parsed:?}"
        );
    }
    for raw in [
        "Finish packet @:",
        "Finish packet @:pkt",
        "Finish packet @:pkt#admin",
        "Finish @:pkt@ later",
        "Finish @:pkt@#admin later",
        "Finish @:@ later",
        // The only `@` sits in the name or start suffix, past the block ID.
        "Finish packet @:pkt=3@",
        "Finish packet @:pkt#admin@",
    ] {
        let parsed = execute(raw).expect(raw);
        assert!(
            matches!(parsed.kind, CaptureKind::Task),
            "{raw}: {parsed:?}"
        );
        assert_eq!(parsed.body, raw, "{raw}");
    }

    // The retired route-less `+` spelling keeps its teaching diagnostic.
    let error = execute("Finish packet @:pkt+").expect_err("retired");
    assert!(
        error.contains("is retired") && error.contains("@<route>:pkt@"),
        "{error}"
    );

    // A forced route disables destination detection, so every `@...` token
    // stays literal, exactly like the other special markers.
    let forced = parse_capture_text_with_options(
        "Finish packet @:pkt@",
        Some("work"),
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect("forced route keeps the marker literal");
    assert_eq!(forced.route.as_deref(), Some("work"));
    assert_eq!(forced.kind, CaptureKind::Task);
    assert_eq!(forced.body, "Finish packet @:pkt@");
}

#[test]
fn execution_route_less_sealed_guard_agrees_across_destination_paths() {
    // `parse_terminal_route_token` (leading and trailing route resolution)
    // and `validate_special_terminal_markers_line` (lone invalid marker
    // checks) both refuse the same sealed tokens and leave the rest alone.
    for token in [
        "@:pkt@",
        "@:pkt@#admin",
        "@:pkt@#\"Lit Name\"",
        "@:@",
        "@:@#admin",
        "@:pkt@=3",
    ] {
        assert_eq!(
            route_less_sealed_project_note_error(token).as_deref(),
            Some(POMODORO_ROUTE_ERROR),
            "{token}"
        );
        assert_eq!(
            parse_terminal_route_token(token).err().as_deref(),
            Some(POMODORO_ROUTE_ERROR),
            "{token}"
        );
        for check_first in [true, false] {
            assert_eq!(
                validate_special_terminal_markers_line(
                    &["Finish", token],
                    check_first
                ),
                Err(POMODORO_ROUTE_ERROR.to_string()),
                "{token}"
            );
        }
        assert_eq!(
            validate_special_terminal_markers_line(&[token, "Finish"], true),
            Err(POMODORO_ROUTE_ERROR.to_string()),
            "{token}"
        );
    }
    for token in [
        "@:",
        "@:pkt",
        "@:pkt#admin",
        "@:pkt=3@",
        "@:pkt#admin@",
        "@cash:pkt@",
        "@cash^pkt@",
    ] {
        assert_eq!(
            route_less_sealed_project_note_error(token),
            None,
            "{token}"
        );
    }
}

#[test]
fn pomodoro_link_suffix_names_match_standalone_start_grammar() {
    for (short, established) in [
        ("@work:outline=bugs", "@work:outline#bugs="),
        ("^work:outline=bugs", "^work:outline#bugs="),
        (
            "Write outline @work:outline=bugs",
            "Write outline @work:outline#bugs=",
        ),
        ("@work:outline=bugs3", "@work:outline#bugs=3"),
        ("@work:outline=3bugs", "@work:outline#bugs=3"),
        ("@work:outline=3#deep-work", "@work:outline#deep-work=3"),
        ("@work:outline=#2fa", "@work:outline#2fa="),
        ("^work:outline=bugs3", "^work:outline#bugs=3"),
        ("^work:outline=3bugs", "^work:outline#bugs=3"),
        ("^work:outline=3#deep-work", "^work:outline#deep-work=3"),
        ("^work:outline=#2fa", "^work:outline#2fa="),
    ] {
        assert_eq!(
            execute(short).expect(short),
            execute(established).expect(established),
            "{short} should preserve the established link meaning"
        );
    }
}

#[test]
fn pomodoro_link_suffixes_teach_about_drops_duplicate_names_and_glued_timing() {
    for raw in ["@work:outline=bugs~2", "^work:outline=~2"] {
        let error = execute(raw).expect_err(raw);
        assert!(error.contains("not a `~` drop list"), "{raw}: {error}");
    }

    let duplicate = execute("@work:outline#bugs=3focus")
        .expect_err("a link names the Pomodoro only once");
    assert!(duplicate.contains("names the Pomodoro both before and after `=`"));

    let dashed = execute("@work:outline=3deep-work")
        .expect_err("a bare name cannot contain a dash");
    assert!(dashed.contains("=3#deep-work"), "{dashed}");

    let retired = execute("@work:outline=bugs@3")
        .expect_err("the old timing separator is retired");
    assert!(retired.contains("is retired"), "{retired}");
}

#[test]
fn pomodoro_link_suffix_shared_timing_validation_matches_standalone() {
    // A digit run on both sides of a bare name duplicates timing.
    for raw in [
        "@work:outline=3bugs2",
        "^work:outline=3bugs2",
        "@!work:outline=3bugs2",
    ] {
        let error = execute(raw).expect_err(raw);
        assert!(error.contains("gives the timing twice"), "{raw}: {error}");
    }
    // Name-once suggestions use the shared spelling helper and preserve
    // start intent: digit-led and close-like names keep `#`.
    for (raw, suggestion) in [
        ("@work:outline#bugs=#2fa", "@work:outline=#2fa"),
        ("^work:outline#bugs=#x2", "^work:outline=#x2"),
    ] {
        let error = execute(raw).expect_err(raw);
        assert!(
            error.contains(suggestion),
            "{raw} should suggest {suggestion}: {error}"
        );
        assert!(
            !error.contains("=2fa") || error.contains("=#2fa"),
            "{raw}: {error}"
        );
        execute(suggestion).expect("suggested start stays executable");
    }
}

#[test]
fn execution_rejects_project_note_shape_errors() {
    // A `#pomodoro` name with no ` :` task is unused.
    let error = execute("Finish it @cash^goog-exit@#bugs")
        .expect_err("unused pomodoro name");
    assert_eq!(error, unused_project_note_pomodoro_error("bugs"));

    // An `@` after `#name` is a misordered seal: the seal belongs
    // right after the block ID.
    let error = execute("Finish it @cash^goog-exit#bugs@")
        .expect_err("misordered plus");
    assert_eq!(
        error,
        project_note_misordered_error("cash", "goog-exit", "bugs")
    );

    // Without the project-note `@` seal, a glued `#` is never a drawer (R3).
    let error = execute("Finish it @cash^goog-exit#bugs")
        .expect_err("R3 drawer refusal");
    assert_eq!(
        error,
        "a new task has no drawers: type it with a separate `#fix` (`Fix the parser @sase^parser #fix`)"
    );

    // An empty name asks for one.
    let error = execute("Finish it @cash^goog-exit@#")
        .expect_err("empty pomodoro name");
    assert_eq!(error, project_note_name_required_error("cash", "goog-exit"));

    // Session suffixes stay rejected on project notes.
    let error = execute("Finish it @cash^goog-exit@=3")
        .expect_err("start suffix on project note");
    assert_eq!(error, POMODORO_START_PROJECT_NOTE_ERROR);
    let error = execute("Finish it @cash^goog-exit@#bugs=x")
        .expect_err("close suffix on project note");
    assert_eq!(error, POMODORO_CLOSE_PROJECT_NOTE_ERROR);

    let error = execute("Finish it @cash^+").expect_err("empty caret block ID");
    assert_eq!(error, TASK_BLOCK_ID_ERROR);

    let error = execute("Finish it @cash:+").expect_err("empty colon block ID");
    assert_eq!(error, POMODORO_BLOCK_ID_ERROR);

    let error = execute("Finish it @cash:+#bugs")
        .expect_err("empty block ID before pomodoro name");
    assert!(
        error.contains("requires a block ID before the Pomodoro name"),
        "{error}"
    );

    // `!` stays reserved for the explicit sub-bullet toggle: these keep
    // their existing block-ID errors and never become toggles.
    let error =
        execute("Finish it @cash^goog-exit@!").expect_err("caret seal bang");
    assert_eq!(error, TASK_BLOCK_ID_ERROR);
    let error =
        execute("Finish it @cash:goog-exit+!").expect_err("colon plus bang");
    assert_eq!(error, POMODORO_BLOCK_ID_ERROR);
    assert!(exact_explicit_toggle_prefix("@cash^goog-exit@!").is_none());
    assert!(exact_explicit_toggle_prefix("@cash:goog-exit+!").is_none());
}

#[test]
fn global_declaration_rejects_project_note_shapes() {
    for token in [
        "@@cash^goog-exit@",
        "@@cash^goog-exit@#bugs",
        "@@cash:goog-exit@",
    ] {
        let declaration = Token {
            text: token,
            start: 0,
            end: token.len(),
        };
        match classify_global_token(&declaration) {
            TokenParse::Invalid(diagnostic) => {
                assert_eq!(
                    diagnostic.code, "invalid_global_destination",
                    "{token}"
                );
            }
            TokenParse::Marker(_) => panic!("{token} must not parse"),
        }
    }
}

#[test]
fn execution_accepts_project_task_ids_and_strips_them_from_bodies() {
    let parsed = execute(
        "Finish the Google exit packet! @cash^goog-exit@#admin\n\
         - Draft the resignation memo :draft-memo\n\
         \x20 - keep it short\n\
         - Call Morgan Stanley about the 401k :call-ms\n\
         - Collect the equity paperwork ^equity-docs\n\
         - **Future Work**\n\
         \x20 - Revisit the severance terms",
    )
    .expect("worked example");
    assert_eq!(parsed.body, "Finish the Google exit packet!");
    assert_eq!(
        parsed.kind,
        CaptureKind::ProjectNote {
            pomodoro_name_is_literal: false,
            block_id: "goog-exit".to_string(),
            pomodoro_name: Some("admin".to_string()),
            form: ProjectNoteForm::Create,
        }
    );
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec![
            "Draft the resignation memo",
            "keep it short",
            "Call Morgan Stanley about the 401k",
            "Collect the equity paperwork",
            "**Future Work**",
            "Revisit the severance terms",
        ]
    );
    assert_eq!(
        sub_bullet_depths(&parsed.sub_bullets),
        vec![1, 2, 1, 1, 1, 2]
    );
    assert_eq!(
        parsed
            .sub_bullets
            .iter()
            .map(|sub| sub.task_id.clone())
            .collect::<Vec<_>>(),
        vec![
            Some(ProjectTaskId {
                block_id: "draft-memo".to_string(),
                link: true,
            }),
            None,
            Some(ProjectTaskId {
                block_id: "call-ms".to_string(),
                link: true,
            }),
            Some(ProjectTaskId {
                block_id: "equity-docs".to_string(),
                link: false,
            }),
            None,
            None,
        ]
    );

    // A project note without a `#pomodoro` name still accepts task IDs.
    let parsed = execute("Finish it @cash^x@\n- Draft the memo :draft-memo")
        .expect("link without pomodoro name");
    assert_eq!(
        parsed.sub_bullets[0].task_id,
        Some(ProjectTaskId {
            block_id: "draft-memo".to_string(),
            link: true,
        })
    );

    // The project-note marker may sit on a child line: the trailing
    // `@route…` marker is set aside before the last word is lexed.
    let parsed =
        execute("Finish it\n- Draft :d @cash^x@").expect("child-line marker");
    assert_eq!(parsed.route.as_deref(), Some("cash"));
    assert_eq!(parsed.body, "Finish it");
    assert_eq!(sub_bullet_bodies(&parsed.sub_bullets), vec!["Draft"]);
    assert_eq!(
        parsed.sub_bullets[0].task_id,
        Some(ProjectTaskId {
            block_id: "d".to_string(),
            link: true,
        })
    );

    // Trailing item-wide markers are set aside before the last word is
    // lexed, so both spellings below name `draft-memo`.
    let parsed = execute("Finish it @cash^x@\n- Draft memo :draft-memo %s2")
        .expect("schedule marker after the ID");
    assert_eq!(parsed.scheduled_offset, Some(2));
    assert_eq!(sub_bullet_bodies(&parsed.sub_bullets), vec!["Draft memo"]);
    assert!(parsed.sub_bullets[0].task_id.is_some());
    let parsed =
        execute("Finish it @cash^x@\n- Draft memo :draft-memo @cash^x@")
            .expect_err("duplicate route marker");
    assert!(parsed.contains("may appear on only one line"), "{parsed}");
}

#[test]
fn execution_rejects_project_task_id_rule_violations_verbatim() {
    // The parent line's own task is always `^prj` and is never linked.
    let error = execute("Finish it :foo @cash^x@").expect_err("parent task ID");
    assert_eq!(error, misplaced_parent_task_id_error(":foo"));

    // Only first-level child bullets can be named.
    let error = execute("Finish it @cash^x@\n- Draft\n  - nested :foo")
        .expect_err("nested task ID");
    assert_eq!(error, misplaced_nested_task_id_error(":foo"));

    // Shape and charset come before reserved, placement, empty body,
    // checkbox, and duplicate checks.
    let error =
        execute("Finish it @cash^x@\n- Draft :a_b").expect_err("charset");
    assert_eq!(error, invalid_project_task_id_charset_error("a_b"));

    // `prj` is reserved in any letter case, even on a nested bullet
    // (reserved precedes placement).
    for token in [":PRJ", "^prj"] {
        let error = execute(&format!("Finish it @cash^x@\n- Draft {token}"))
            .expect_err("reserved");
        assert_eq!(error, reserved_project_task_id_error(&token[1..]));
    }
    let error = execute("Finish it @cash^x@\n- Draft\n  - nested :PRJ")
        .expect_err("reserved on nested");
    assert_eq!(error, reserved_project_task_id_error("PRJ"));

    // A lone `:foo` bullet is a move, not an empty task: the body
    // stays empty and the move is recorded for planning.
    let parsed = execute("Finish it @cash^x@\n- :foo").expect("move bullet");
    assert_eq!(sub_bullet_bodies(&parsed.sub_bullets), vec![""]);
    assert_eq!(parsed.sub_bullets[0].task_id, None);
    let move_bullet = parsed.sub_bullets[0].move_task.as_ref().expect("move");
    assert_eq!(move_bullet.sigil, ':');
    assert_eq!(move_bullet.block_id.as_deref(), Some("foo"));

    // A `:` task takes no authored checkbox.
    let error =
        execute("Finish it @cash^x@\n- [x] Foo :foo").expect_err("checkbox");
    assert_eq!(error, checkbox_project_task_id_error("foo", 'x'));

    // A `^` task keeps its authored checkbox.
    let parsed =
        execute("Finish it @cash^x@\n- [x] Foo ^foo").expect("caret checkbox");
    assert_eq!(sub_bullet_bodies(&parsed.sub_bullets), vec!["[x] Foo"]);

    // Duplicate IDs compare ignoring case, as Obsidian does, and name both
    // draft lines; `:` and `^` share the namespace.
    let error = execute("Finish it @cash^x@\n- One :same\n- Two :same")
        .expect_err("duplicate");
    assert_eq!(error, duplicate_project_task_id_error("same", 2, 3));
    let error = execute("Finish it @cash^x@\n- One :same\n- Two ^same")
        .expect_err("cross-sigil duplicate");
    assert_eq!(error, duplicate_project_task_id_error("same", 2, 3));
    let error = execute("Finish it @cash^x@\n- One :Same\n- Two :same")
        .expect_err("case variant duplicate");
    assert_eq!(error, duplicate_project_task_id_error("same", 2, 3));

    // Checkbox precedes duplicate: the first error is deterministic.
    let error = execute("Finish it @cash^x@\n- [x] Foo :same\n- Bar :same")
        .expect_err("checkbox before duplicate");
    assert_eq!(error, checkbox_project_task_id_error("same", 'x'));

    // A lone sigil ending a first-level bullet is unfinished.
    let error =
        execute("Finish it @cash^x@\n- Draft :").expect_err("lone colon");
    assert_eq!(error, unfinished_project_task_id_error(':', "Draft"));
    let error =
        execute("Finish it @cash^x@\n- Draft ^").expect_err("lone caret");
    assert_eq!(error, unfinished_project_task_id_error('^', "Draft"));

    // A lone sigil on the parent stays literal, but a lone sigil ending
    // a nested bullet opens the unfinished-ID prompt for the owner.
    let parsed = execute("Finish it : @cash^x@").expect("lone parent sigil");
    assert_eq!(parsed.body, "Finish it :");
    let error = execute("Finish it @cash^x@\n- Draft\n  - nested :")
        .expect_err("lone nested sigil");
    assert_eq!(error, unfinished_project_task_id_error(':', "Draft"));

    // A `^`-only project note with a `#pomodoro` name is still unused.
    let error = execute("Finish it @cash^x@#bugs\n- Doc ^docs")
        .expect_err("unused pomodoro");
    assert_eq!(error, unused_project_note_pomodoro_error("bugs"));
}

#[test]
fn execution_evaluates_project_note_markers_parents_and_children_in_order() {
    // Step 1 (marker token) beats step 3 (children).
    let error = execute("Finish it @cash^goog-exit#bugs@\n- :foo")
        .expect_err("marker first");
    assert_eq!(
        error,
        project_note_misordered_error("cash", "goog-exit", "bugs")
    );

    // Step 2 (parent line) beats step 3 (children).
    let error =
        execute("Finish it :foo @cash^x@\n- :bar").expect_err("parent first");
    assert_eq!(error, misplaced_parent_task_id_error(":foo"));

    // Step 3 runs in source order: the first child's error wins.
    let error = execute("Finish it @cash^x@\n- Draft :a_b\n- Other :c_d")
        .expect_err("first child first");
    assert_eq!(error, invalid_project_task_id_charset_error("a_b"));

    // Step 4 (unused `#pomodoro`) runs last.
    let error = execute("Finish it @cash^x@#bugs\n- Draft :a_b")
        .expect_err("child before unused");
    assert_eq!(error, invalid_project_task_id_charset_error("a_b"));
}

#[test]
fn execution_keeps_task_id_lookalikes_literal_outside_project_notes() {
    // ` :1` stays prose in an ordinary task item.
    let parsed =
        execute("Fix @sase\n- ratio 3 :1").expect("non-project literal");
    assert_eq!(parsed.kind, CaptureKind::Task);
    assert_eq!(sub_bullet_bodies(&parsed.sub_bullets), vec!["ratio 3 :1"]);
    assert!(parsed.sub_bullets[0].task_id.is_none());

    // Smileys, times, and mid-body markers never lex, even in a project
    // note; a trailing `:1` still names the task.
    let parsed =
        execute("Finish it @cash^x@\n- ratio 3 :1\n- done 10:30\n- smile :-)")
            .expect("lookalikes");
    assert_eq!(
        sub_bullet_bodies(&parsed.sub_bullets),
        vec!["ratio 3", "done 10:30", "smile :-)"]
    );
    assert_eq!(
        parsed.sub_bullets[0].task_id,
        Some(ProjectTaskId {
            block_id: "1".to_string(),
            link: true,
        })
    );
    assert!(parsed.sub_bullets[1].task_id.is_none());
    assert!(parsed.sub_bullets[2].task_id.is_none());
}

#[test]
fn execution_forced_route_keeps_retired_and_special_markers_literal() {
    let parsed = parse_capture_text_with_options(
        "Do thing @dev::id @dev+parent @dev^new-id",
        Some("work"),
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect("parse");
    assert_eq!(parsed.route.as_deref(), Some("work"));
    assert_eq!(parsed.kind, CaptureKind::Task);
    assert_eq!(parsed.body, "Do thing @dev::id @dev+parent @dev^new-id");
}

#[test]
fn execution_keeps_equals_wording_off_caret_tokens_without_plus() {
    for raw in ["Do thing @dev^foo=3", "Do thing @dev^foo=x"] {
        let error = execute(raw).expect_err("task-block-ID error");
        assert_eq!(error, TASK_BLOCK_ID_ERROR, "{raw}");
    }
    let error = execute("Finish it @cash^goog-exit@=3")
        .expect_err("start suffix on project note");
    assert_eq!(error, POMODORO_START_PROJECT_NOTE_ERROR);
    let error = execute("Finish it @cash^goog-exit@#bugs=x")
        .expect_err("close suffix on project note");
    assert_eq!(error, POMODORO_CLOSE_PROJECT_NOTE_ERROR);
}

#[test]
fn execution_rejects_checkbox_only_project_task_ids() {
    // A checkbox before a lone move token refuses the move, not the
    // old empty-body error: the line is move-shaped first.
    for (raw, status) in [
        ("Finish it @cash^x@\n- [x] ^foo", 'x'),
        ("Finish it @cash^x@\n- [ ] ^foo", ' '),
        ("Finish it @cash^x@\n- [x] :foo", 'x'),
    ] {
        let error = execute(raw).expect_err("checkbox move");
        assert_eq!(error, move_bullet_checkbox_error(status), "{raw}");
    }
}

#[test]
fn execution_rejects_route_less_retired_project_note_markers() {
    for (raw, token, block, name) in [
        ("Finish it @:goog-exit+", "@:goog-exit+", "goog-exit", None),
        (
            "Finish it @:goog-exit+#bugs",
            "@:goog-exit+#bugs",
            "goog-exit",
            Some("bugs"),
        ),
    ] {
        let error = execute(raw).expect_err("retired route-less");
        assert_eq!(
            error,
            retired_project_note_marker_error(token, "", block, name),
            "{raw}"
        );
        let parse = editor(raw);
        let expected =
            retired_project_note_marker_error(token, "", block, name);
        assert_eq!(
            parse
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.clone())
                .collect::<Vec<_>>(),
            vec![expected],
            "{raw}"
        );
        assert_eq!(codes(&parse), vec!["retired_project_note_marker"], "{raw}");
    }
}

#[test]
fn execution_parses_trailing_hash_slugs_as_task_types() {
    for raw in [
        "Fix it @sase^fix-it #now",
        "Fix it @sase %s3 #now",
        "Fix it #now @sase",
        "@sase+fix-it #now",
        "@sase+fix-it! #now",
    ] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(parsed.type_marker.as_ref().unwrap().name, "now", "{raw}");
    }

    assert!(execute("#now").unwrap_err().contains("needs a task"));
    // Pomodoro name selectors keep their own hash ownership.
    assert_eq!(
        execute("Fix it @sase:fix-it#bugs").unwrap().type_marker,
        None
    );
}

#[test]
fn execution_claims_trailing_hash_types_but_leaves_midline_hash_text() {
    for (raw, name) in [
        ("Some note #bar", "bar"),
        ("Some note #bar @foo", "bar"),
        ("Some note @foo #bar", "bar"),
        ("Some note #now", "now"),
        ("Some note #nowadays", "nowadays"),
        ("Some note #NOW", "NOW"),
    ] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(parsed.body, "Some note", "{raw}");
        assert_eq!(parsed.type_marker.as_ref().unwrap().name, name, "{raw}");
    }
    let invalid =
        execute("Some note #now/x").expect_err("malformed type token");
    assert!(invalid.contains("is not a task type"), "{invalid}");

    // A `#now` mid-body stays literal task text.
    let parsed = execute("Some #now note").expect("middle tag");
    assert_eq!(parsed.body, "Some #now note");
    assert_eq!(parsed.kind, CaptureKind::Task);

    // With a forced route every `@...` token stays literal, while a
    // trailing `#now` remains a type marker.
    let forced = parse_capture_text_with_options(
        "Fix #now",
        Some("work"),
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect("forced route with type marker");
    assert_eq!(forced.route.as_deref(), Some("work"));
    assert_eq!(forced.type_marker.as_ref().unwrap().name, "now");
    let parsed = parse_capture_text_with_options(
        "Fix #now note",
        Some("work"),
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect("forced route");
    assert_eq!(parsed.body, "Fix #now note");
    assert_eq!(parsed.route.as_deref(), Some("work"));
}

#[test]
fn task_link_query_rejects_single_colon_tokens_with_teaching_errors() {
    // T1: the query is only a picker search, never a capture.
    for raw in [
        ":",
        ":dee",
        ":déjà",
        ":)",
        ":sase:",
        ":sase",
        ":foo#bar",
        ":a=b",
        ":sase:deep-fix#",
    ] {
        let error = execute(raw).expect_err(&format!("{raw} is a query"));
        assert_eq!(
            error,
            format!(
                "`{raw}` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"
            ),
            "{raw}"
        );
    }
    // T2: the query parses as a complete caret link, so the error teaches
    // the `@` spelling.
    for (raw, query) in [
        (":sase:out", "sase:out"),
        (":sase:deep-fix", "sase:deep-fix"),
        (":sase:deep-fix#bugs", "sase:deep-fix#bugs"),
        (":sase:deep-fix=", "sase:deep-fix="),
        (":sase:deep-fix#bugs=3", "sase:deep-fix#bugs=3"),
        (":sase:deep-fix=x1", "sase:deep-fix=x1"),
        (":r:id", "r:id"),
        (":SASE:DEEP-FIX", "SASE:DEEP-FIX"),
    ] {
        let error = execute(raw).expect_err(&format!("{raw} is a query"));
        assert_eq!(
            error,
            format!(
                "`{raw}` opens the task picker; to link that task, write `@{query}`"
            ),
            "{raw}"
        );
    }
    // Surrounding whitespace does not change the claim; the error names
    // the trimmed token.
    let error = execute("  :dee  ").expect_err("padded query");
    assert_eq!(
        error,
        "`:dee` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)",
        "padded"
    );
    // Forced flags do not change the rejection.
    let forced = parse_capture_text_with_options(
        ":dee",
        Some("work"),
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect_err("forced query");
    assert!(forced.contains("opens the task picker"), "{forced}");
}

#[test]
fn task_link_query_leaves_prose_byte_identical() {
    // Several tokens, a leading token elsewhere, or child lines stay prose.
    for (raw, body) in [
        (": dee", ": dee"),
        (":dee more", ":dee more"),
        ("Buy :dee", "Buy :dee"),
    ] {
        let parsed = execute(raw).expect(&format!("{raw} stays prose"));
        assert_eq!(parsed.body, body, "{raw}");
        assert_eq!(parsed.kind, CaptureKind::Task, "{raw}");
    }
    let parented = execute(":dee\n- x").expect("query with a child");
    assert_eq!(parented.body, ":dee");
    assert_eq!(sub_bullet_bodies(&parented.sub_bullets), vec!["x"]);
}

#[test]
fn task_link_claim_is_equivalent_across_execution_editor_and_completion() {
    // About twenty inputs where all three paths must agree: execution
    // fails with T1/T2, the editor needs `task_link`, and completion at
    // the token end reports the `task_link` context.
    for (raw, expected) in [
        (":", "`:` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"),
        (":dee", "`:dee` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"),
        (":déjà", "`:déjà` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"),
        (":)", "`:)` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"),
        (":sase:", "`:sase:` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"),
        (":sase", "`:sase` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"),
        (":foo#bar", "`:foo#bar` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"),
        (":a=b", "`:a=b` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"),
        (":sase:deep-fix#", "`:sase:deep-fix#` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)"),
        (":sase:out", "`:sase:out` opens the task picker; to link that task, write `@sase:out`"),
        (":sase:deep-fix", "`:sase:deep-fix` opens the task picker; to link that task, write `@sase:deep-fix`"),
        (":sase:deep-fix#bugs", "`:sase:deep-fix#bugs` opens the task picker; to link that task, write `@sase:deep-fix#bugs`"),
        (":sase:deep-fix=", "`:sase:deep-fix=` opens the task picker; to link that task, write `@sase:deep-fix=`"),
        (":sase:deep-fix#bugs=3", "`:sase:deep-fix#bugs=3` opens the task picker; to link that task, write `@sase:deep-fix#bugs=3`"),
        (":sase:deep-fix=x1", "`:sase:deep-fix=x1` opens the task picker; to link that task, write `@sase:deep-fix=x1`"),
        (":r:id", "`:r:id` opens the task picker; to link that task, write `@r:id`"),
    ] {
        let error = execute(raw).expect_err(&format!("{raw} executes"));
        assert_eq!(error, expected, "{raw}");
        let parsed = editor(raw);
        assert_eq!(parsed.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parsed.needs, vec![Need::TaskLink], "{raw}");
        let completion = field(raw, raw.len()).expect(&format!("{raw} completes"));
        assert_eq!(
            completion.context,
            CompletionContext::TaskLink,
            "{raw}"
        );
    }
    // The prose counter-cases disagree on all three paths at once.
    for raw in [": dee", ":dee more", "Buy :dee", ":dee\n- x"] {
        execute(raw).expect(&format!("{raw} executes as prose"));
        let parsed = editor(raw);
        assert_ne!(parsed.needs, vec![Need::TaskLink], "{raw}");
        let completion = field(raw, raw.len());
        assert!(
            completion.is_none_or(
                |field| field.context != CompletionContext::TaskLink
            ),
            "{raw}"
        );
    }
}

#[test]
fn plus_parent_picker_is_incomplete_but_keeps_the_lone_adjustment() {
    for raw in [
        "+bank",
        "Call bank +",
        "Call bank +bank",
        "Parent\n- note +",
    ] {
        let parsed = editor(raw);
        assert_eq!(parsed.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parsed.needs, vec![Need::TaskParent], "{raw}");
        assert!(parsed.body.is_empty(), "{raw}");
        assert!(
            execute(raw)
                .expect_err("unresolved task selector must refuse capture")
                .contains("needs a task selection"),
            "{raw}"
        );
    }

    let lone_plus = editor("+");
    assert_eq!(lone_plus.mode, EditorMode::PomodoroAdjust);
    assert!(lone_plus.needs.is_empty());
    assert!(matches!(
        execute("+").expect("valid +5m adjustment").kind,
        CaptureKind::PomodoroAdjust { .. }
    ));
}

#[test]
fn plus_parent_picker_does_not_claim_operators_or_work_log_text() {
    for raw in ["+2", "+0", "+2oops", "+-", "+-3", "++", "++3", "+2 x"] {
        let parsed = editor(raw);
        assert_ne!(parsed.needs, vec![Need::TaskParent], "{raw}");
        assert_ne!(parsed.mode, EditorMode::Incomplete, "{raw}");
    }

    let log = "x\n- 1 worked on the task +";
    let parsed = editor(log);
    assert_ne!(parsed.needs, vec![Need::TaskParent]);
}

fn assert_existing_owner(
    parsed: &EditorParse,
    route: &str,
    block_id: &str,
    raw: &str,
) {
    assert_eq!(parsed.mode, EditorMode::TaskDependency, "{raw}");
    assert_eq!(parsed.body, "", "{raw}");
    assert_eq!(parsed.route.as_deref(), Some(route), "{raw}");
    assert_eq!(parsed.block_id.as_deref(), Some(block_id), "{raw}");
    assert!(parsed.needs.is_empty(), "{raw}");
    assert_eq!(
        parsed.dependency_target,
        Some(DependencyTarget {
            kind: DependencyTargetKind::ExistingTask,
            route: Some(route.to_string()),
            block_id: Some(block_id.to_string()),
            inherited: false,
        }),
        "{raw}"
    );
    assert!(
        parsed.diagnostics.is_empty(),
        "{raw}: {:?}",
        parsed.diagnostics
    );
}

fn assert_execute_existing_owner(
    parsed: &ParsedCaptureText,
    route: &str,
    block_id: &str,
    raw: &str,
) {
    assert_eq!(parsed.body, "", "{raw}");
    assert_eq!(parsed.route.as_deref(), Some(route), "{raw}");
    assert_eq!(
        parsed.dependency_target,
        Some(ParsedDependencyTarget {
            kind: ParsedDependencyTargetKind::ExistingTask,
            route: Some(route.to_string()),
            block_id: Some(block_id.to_string()),
            inherited: false,
        }),
        "{raw}"
    );
}

#[test]
fn caret_alias_owns_relationships_in_leading_and_trailing_position() {
    for raw in ["^body:excercise &foo:bar", "&foo:bar ^body:excercise"] {
        let parsed = editor(raw);
        assert_existing_owner(&parsed, "body", "excercise", raw);
        assert_eq!(parsed.dependencies[0].raw, "&foo:bar", "{raw}");
        let executed = execute(raw).expect(raw);
        assert_execute_existing_owner(&executed, "body", "excercise", raw);
        assert!(
            matches!(
                executed.kind,
                CaptureKind::PomodoroLink {
                    pomodoro_name_is_literal: false,
                    spelling: PomodoroLinkSpelling::Caret,
                    ..
                }
            ),
            "{raw}: {:?}",
            executed.kind
        );
        assert_eq!(executed.dependencies[0].raw, "&foo:bar", "{raw}");
    }

    let star = "^body:excercise *job:cleanup";
    let parsed = editor(star);
    assert_existing_owner(&parsed, "body", "excercise", star);
    assert_eq!(parsed.blocked_tasks[0].raw, "*job:cleanup");
    let executed = execute(star).expect(star);
    assert_execute_existing_owner(&executed, "body", "excercise", star);
    assert_eq!(executed.blocked_tasks[0].raw, "*job:cleanup");
}

#[test]
fn colon_alias_owner_is_unchanged_beside_modifiers() {
    let raw = "@body:excercise &foo:bar";
    let parsed = editor(raw);
    assert_existing_owner(&parsed, "body", "excercise", raw);
    let executed = execute(raw).expect(raw);
    assert_execute_existing_owner(&executed, "body", "excercise", raw);
    assert!(matches!(
        executed.kind,
        CaptureKind::PomodoroLink {
            pomodoro_name_is_literal: false,
            spelling: PomodoroLinkSpelling::At,
            ..
        }
    ));
}

#[test]
fn plus_selector_beside_modifiers_needs_task_parent() {
    for raw in [
        "+ &foo:bar",
        "+ex &foo:bar",
        "&foo:bar +",
        "*job:cleanup +ex",
    ] {
        let parsed = editor(raw);
        assert_eq!(parsed.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parsed.needs, vec![Need::TaskParent], "{raw}");
        assert!(
            parsed.diagnostics.is_empty(),
            "{raw}: {:?}",
            parsed.diagnostics
        );
        assert!(parsed.body.is_empty(), "{raw}");
        let selector = raw
            .split_whitespace()
            .find(|token| token.starts_with('+'))
            .expect("selector");
        assert_eq!(
            execute(raw).expect_err(raw),
            parent_task_relate_error(selector),
            "{raw}"
        );
    }

    let leading = editor("+ &foo:bar");
    assert_eq!(leading.dependencies[0].raw, "&foo:bar");
    let trailing = editor("&foo:bar +");
    assert_eq!(trailing.dependencies[0].raw, "&foo:bar");
    let query = editor("+ex &foo:bar");
    assert_eq!(query.dependencies[0].raw, "&foo:bar");
    let star = editor("*job:cleanup +ex");
    assert_eq!(star.blocked_tasks[0].raw, "*job:cleanup");

    let lone_plus = editor("+");
    assert_eq!(lone_plus.mode, EditorMode::PomodoroAdjust);
    assert!(lone_plus.needs.is_empty());
    assert!(lone_plus.diagnostics.is_empty());
    assert!(matches!(
        execute("+").expect("lone + stays an adjustment").kind,
        CaptureKind::PomodoroAdjust { .. }
    ));
}

#[test]
fn relationship_only_owner_refuses_text_extras() {
    let owner = "@body+excercise";
    let rel = "&foo:bar";
    for (raw, token) in [
        ("@body+excercise &foo:bar %p2", "%p2"),
        ("@body+excercise &foo:bar %s3", "%s3"),
        ("@body+excercise &foo:bar %p2 %s3", "%p2"),
    ] {
        let expected =
            relationship_needs_text_error(token, owner, &[rel.to_string()]);
        assert_eq!(execute(raw).expect_err(raw), expected, "{raw}");
        let parsed = editor(raw);
        assert_eq!(codes(&parsed), vec!["relationship_needs_text"], "{raw}");
        assert_eq!(parsed.diagnostics[0].message, expected, "{raw}");
        assert_eq!(
            parsed.dependency_target.as_ref().map(|target| &target.kind),
            Some(&DependencyTargetKind::ExistingTask),
            "{raw}"
        );
    }

    // First-level bullets switch a note-less relationship owner to the
    // multi-note form, so the child note satisfies the text requirement and
    // the `&` link keeps the existing task as owner.
    let children = "@body+excercise &foo:bar\n- note";
    let noted = execute(children).expect("owner with bullets is multi-note");
    assert!(
        matches!(noted.kind, CaptureKind::SubBullet { .. }),
        "{children}"
    );
    assert_eq!(noted.dependencies.len(), 1, "{children}");
    assert_eq!(noted.dependencies[0].raw, "&foo:bar", "{children}");
    assert_eq!(
        noted.dependency_target.as_ref().map(|target| &target.kind),
        Some(&ParsedDependencyTargetKind::ExistingTask),
        "{children}"
    );
    let parsed = editor(children);
    assert!(codes(&parsed).is_empty(), "{children}");

    // A header `%c` files clip notes on the existing owner, so it needs no
    // text either: the prerequisite and the clip both land on the task.
    let clipped = "@body+excercise &foo:bar %c";
    let parsed = execute(clipped).expect("owner keeps a header clip");
    assert!(
        matches!(parsed.kind, CaptureKind::SubBullet { .. }),
        "{clipped}"
    );
    assert_eq!(parsed.dependencies.len(), 1, "{clipped}");
    assert!(codes(&editor(clipped)).is_empty(), "{clipped}");
}

#[test]
fn typed_existing_task_owner_keeps_dependency_behavior() {
    let plus_named = "@body+excercise #bugs &foo:bar";
    let typed_owner = execute(plus_named).expect("typed relationship owner");
    assert!(matches!(typed_owner.kind, CaptureKind::TaskToggle { .. }));
    assert_eq!(typed_owner.type_marker.as_ref().unwrap().name, "bugs");
    assert_eq!(
        typed_owner
            .dependency_target
            .as_ref()
            .map(|target| &target.kind),
        Some(&ParsedDependencyTargetKind::ExistingTask)
    );
    let parsed = editor(plus_named);
    assert_eq!(parsed.mode, EditorMode::TaskDependency, "{plus_named}");
    assert!(codes(&parsed).is_empty(), "{plus_named}");

    let bang = "@body+excercise! *job:cleanup";
    let bang_expected = invalid_relation_target_error("@body+excercise!", b'*');
    assert_eq!(execute(bang).expect_err(bang), bang_expected);
    let parsed = editor(bang);
    assert_eq!(codes(&parsed), vec!["invalid_dependency_target"], "{bang}");
    assert_eq!(parsed.diagnostics[0].message, bang_expected);

    let caret_close = "^body:excercise=x &foo:bar";
    let caret_expected =
        invalid_relation_target_error("^body:excercise=x", b'&');
    assert_eq!(execute(caret_close).expect_err(caret_close), caret_expected);
    let parsed = editor(caret_close);
    assert_eq!(
        codes(&parsed),
        vec!["invalid_dependency_target"],
        "{caret_close}"
    );
    assert_eq!(parsed.diagnostics[0].message, caret_expected);
    assert!(
        !codes(&parsed).contains(&"dependency_unsupported_target"),
        "{caret_close}: {:?}",
        parsed.diagnostics
    );
}

#[test]
fn bang_claim_covers_the_contract_table() {
    // Queries: still typing, never executable.
    for raw in [
        "!",
        "!fix",
        "!sase:",
        "!\"Shopping List",
        "!\"Shopping List\"",
    ] {
        let error = execute(raw).expect_err(&format!("{raw} is a query"));
        assert!(
            error.contains("opens the task picker")
                && error.contains("!sase:fix-flaky"),
            "{raw}: {error}"
        );
    }

    // Complete tokens become `TaskComplete`.
    let complete = execute("!sase:fix-flaky").expect("complete token");
    match complete.kind {
        CaptureKind::TaskComplete {
            raw,
            note,
            block_id,
            quoted,
            answer,
        } => {
            assert_eq!(answer, None);
            assert_eq!(raw, "!sase:fix-flaky");
            assert_eq!(note, "sase");
            assert_eq!(block_id, "fix-flaky");
            assert!(!quoted);
        }
        other => panic!("wrong kind: {other:?}"),
    }
    assert_eq!(complete.body, "");

    let nested = execute("!projects/foo:bar").expect("nested locator");
    match nested.kind {
        CaptureKind::TaskComplete { note, block_id, .. } => {
            assert_eq!(note, "projects/foo");
            assert_eq!(block_id, "bar");
        }
        other => panic!("wrong kind: {other:?}"),
    }

    let quoted = execute("!\"Shopping List\":milk").expect("quoted locator");
    match quoted.kind {
        CaptureKind::TaskComplete {
            note,
            block_id,
            quoted,
            ..
        } => {
            assert_eq!(note, "Shopping List");
            assert_eq!(block_id, "milk");
            assert!(quoted);
        }
        other => panic!("wrong kind: {other:?}"),
    }

    // Complete token plus anything extra is claimed invalid, never an
    // inbox task.
    for (raw, needle) in [
        ("!sase:fix-flaky more", "remove `more`"),
        ("!sase:fix-flaky %p1", "remove `%p1`"),
        ("!sase:a !sase:b", "blank line"),
        ("!sase:fix-flaky=x", "`x!N`"),
        ("!sase:fix-flaky#bugs", "`x!N`"),
    ] {
        let error = execute(raw).expect_err(&format!("{raw} is invalid"));
        assert!(error.contains(needle), "{raw}: {error}");
        assert!(error.contains("must be the whole capture item"), "{raw}");
    }

    // A complete token plus a child line is claimed invalid too.
    let child_error = parse_capture_draft_with_options(
        "!sase:fix-flaky\n- child",
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect_err("child lines are invalid");
    assert!(child_error.contains("its child lines"), "{child_error}");

    // An incomplete token plus a child line stays prose, like `:dee`.
    let prose_draft = parse_capture_draft_with_options(
        "!fix\n- child",
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect("incomplete plus child is prose");
    assert!(matches!(
        prose_draft.items[0].parsed.kind,
        CaptureKind::Task
            | CaptureKind::Bullet { .. }
            | CaptureKind::TaskWithBlockId { .. }
    ));

    // Prose rows never claim: several tokens with an incomplete first
    // token, a space after `!`, or a non-leading `!`.
    for raw in ["!wow this works", "! foo", "Wow!", "Buy milk !sase:x"] {
        let parsed =
            execute(raw).unwrap_or_else(|_| panic!("{raw} stays prose"));
        assert!(
            !matches!(parsed.kind, CaptureKind::TaskComplete { .. }),
            "{raw}"
        );
    }

    // Embeds, images, and `!` runs are never claimed.
    for raw in ["![[sase#^x]]", "![alt](url)", "!!", "!!!"] {
        let parsed =
            execute(raw).unwrap_or_else(|_| panic!("{raw} stays prose"));
        assert!(
            !matches!(parsed.kind, CaptureKind::TaskComplete { .. }),
            "{raw}"
        );
    }

    // Forced destination flags are refused on complete tokens.
    let forced = parse_capture_draft_with_options(
        "!sase:fix-flaky",
        Some("work"),
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect_err("forced route is invalid");
    assert!(
        forced.contains("must be the whole capture item"),
        "{forced}"
    );
}

#[test]
fn double_pipe_grammar_vectors() {
    use crate::native::capture_language::editor_model::RelationDirection;
    use crate::native::capture_language::relations::{
        scan_line_relations, ScannedRelation,
    };

    #[derive(Debug, serde::Deserialize)]
    struct GrammarFile {
        grammar: Vec<GrammarCase>,
    }

    #[derive(Debug, serde::Deserialize)]
    struct GrammarCase {
        name: String,
        draft: String,
        status: String,
        #[serde(default)]
        direction: Option<String>,
        #[serde(default)]
        hidden: Option<bool>,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        separator: Option<(usize, usize)>,
        #[serde(default)]
        message: Option<String>,
    }

    let file: GrammarFile = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/relation_labels/vectors.json"
    ))
    .expect("relation label vectors parse");
    assert!(!file.grammar.is_empty(), "LD vectors are present");
    for case in &file.grammar {
        let scans = scan_line_relations(&case.draft, 0);
        match case.status.as_str() {
            "complete" => {
                assert_eq!(scans.len(), 1, "LD {}: {}", case.name, case.draft);
                let ScannedRelation::Complete(entry) = &scans[0] else {
                    panic!("LD {} is not complete: {:?}", case.name, scans);
                };
                let direction = match case.direction.as_deref() {
                    Some("from") => RelationDirection::From,
                    _ => RelationDirection::To,
                };
                assert_eq!(entry.direction, direction, "LD {}", case.name);
                assert_eq!(
                    entry.hidden,
                    case.hidden.unwrap_or(false),
                    "LD {}",
                    case.name
                );
                assert_eq!(entry.label, case.label, "LD {}", case.name);
                assert_eq!(entry.separator, case.separator, "LD {}", case.name);
            }
            "label_need" => {
                assert_eq!(scans.len(), 1, "LD {}: {}", case.name, case.draft);
                let ScannedRelation::PartialLabel { hidden, .. } = &scans[0]
                else {
                    panic!("LD {} is not a label need: {:?}", case.name, scans);
                };
                assert_eq!(
                    *hidden,
                    case.hidden.unwrap_or(false),
                    "LD {}",
                    case.name
                );
            }
            "target_need" => {
                assert!(
                    matches!(
                        scans.as_slice(),
                        [ScannedRelation::PartialTarget { .. }]
                    ),
                    "LD {}: {scans:?}",
                    case.name
                );
            }
            "invalid" => {
                assert_eq!(scans.len(), 1, "LD {}: {}", case.name, case.draft);
                let ScannedRelation::Invalid(invalid) = &scans[0] else {
                    panic!("LD {} is not invalid: {:?}", case.name, scans);
                };
                let message = case.message.as_deref().unwrap_or_default();
                assert!(
                    invalid.message.contains(message),
                    "LD {}: {:?}",
                    case.name,
                    invalid.message
                );
            }
            "none" => {
                assert!(
                    scans.is_empty(),
                    "LD {} scans nothing: {scans:?}",
                    case.name
                );
            }
            status => panic!("LD {} has unknown status {status}", case.name),
        }
    }
}

#[test]
fn snooze_claims_terminal_z_in_either_marker_order() {
    for (raw, route_span, snooze_span) in [
        ("Fix sink @home %z19", (9, 14), (15, 19)),
        ("Fix sink %z19 @home", (14, 19), (9, 13)),
    ] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(parsed.body, "Fix sink", "{raw}");
        assert_eq!(parsed.route.as_deref(), Some("home"), "{raw}");
        assert!(
            matches!(parsed.kind, CaptureKind::Task),
            "{raw}: {:?}",
            parsed.kind
        );
        let snooze = parsed.snooze.as_ref().expect("{raw} carries snooze");
        assert_eq!(snooze.raw, "19", "{raw}");
        assert!(!snooze.drop, "{raw}");
        assert_eq!(snooze.span, Some(snooze_span), "{raw}");

        let edited = editor(raw);
        assert_eq!(edited.mode, EditorMode::Task, "{raw}");
        assert_eq!(edited.body, "Fix sink", "{raw}");
        assert_eq!(edited.route.as_deref(), Some("home"), "{raw}");
        assert!(
            edited.diagnostics.is_empty(),
            "{raw}: {:?}",
            edited.diagnostics
        );
        // Spans arrive in extraction order, so sort by offset before
        // comparing.
        let mut actual = ranges(&edited);
        actual.sort_by_key(|span| (span.0, span.1));
        let mut expected = vec![
            (route_span.0, route_span.1, SpanKind::Route),
            (snooze_span.0, snooze_span.1, SpanKind::Snooze),
        ];
        expected.sort_by_key(|span| (span.0, span.1));
        assert_eq!(actual, expected, "{raw}");
    }
}

#[test]
fn snooze_marks_unicode_offsets_in_bytes() {
    let raw = "Réparer évier @home %z19";
    let edited = editor(raw);
    assert_eq!(
        ranges(&edited),
        vec![(16, 21, SpanKind::Route), (22, 26, SpanKind::Snooze)],
        "{raw}"
    );
    let parsed = execute(raw).expect("unicode snooze parses");
    assert_eq!(
        parsed.snooze.as_ref().and_then(|snooze| snooze.span),
        Some((22, 26)),
        "{raw}"
    );
}

#[test]
fn snooze_admits_existing_task_markers_with_either_sigil() {
    for (raw, route_kind, block_kind) in [
        (
            "@job:email-dan-eod %z1530",
            SpanKind::PomodoroRoute,
            SpanKind::PomodoroBlockId,
        ),
        (
            "^job:email-dan-eod %z1530",
            SpanKind::ActiveTaskRoute,
            SpanKind::ActiveTaskBlockId,
        ),
    ] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert!(parsed.body.is_empty(), "{raw}");
        assert_eq!(parsed.route.as_deref(), Some("job"), "{raw}");
        assert!(
            matches!(parsed.kind, CaptureKind::PomodoroLink { .. }),
            "{raw}: {:?}",
            parsed.kind
        );
        let snooze = parsed.snooze.as_ref().expect("{raw} carries snooze");
        assert_eq!(snooze.raw, "1530", "{raw}");
        assert!(!snooze.drop, "{raw}");

        let edited = editor(raw);
        assert_eq!(edited.mode, EditorMode::PomodoroLink, "{raw}");
        assert!(
            edited.diagnostics.is_empty(),
            "{raw}: {:?}",
            edited.diagnostics
        );
        assert_eq!(
            ranges(&edited),
            vec![
                (0, 4, route_kind),
                (5, 18, block_kind),
                (19, 25, SpanKind::Snooze),
            ],
            "{raw}"
        );
    }
}

#[test]
fn snooze_new_task_routes_cover_authored_and_minted_ids() {
    // An authored block ID survives on the colon marker: the strict kind
    // keeps the Pomodoro marker the mutation phase re-reads as a new task
    // with that ID, and the editor agrees on spans.
    let authored = execute("Fix sink @home:fix-sink %z19").expect("authored");
    assert_eq!(authored.body, "Fix sink");
    assert!(
        matches!(authored.kind, CaptureKind::Pomodoro { .. }),
        "{:?}",
        authored.kind
    );
    assert_eq!(
        authored.snooze.as_ref().map(|snooze| snooze.raw.as_str()),
        Some("19")
    );
    let edited = editor("Fix sink @home:fix-sink %z19");
    assert_eq!(edited.mode, EditorMode::PomodoroTask);
    assert_eq!(
        ranges(&edited),
        vec![
            (9, 14, SpanKind::PomodoroRoute),
            (15, 23, SpanKind::PomodoroBlockId),
            (24, 28, SpanKind::Snooze),
        ]
    );

    // The caret-authored form is the established new-task-with-ID shape.
    let caret = execute("Fix sink @home^fix-sink %z19").expect("caret");
    assert!(
        matches!(caret.kind, CaptureKind::TaskWithBlockId { .. }),
        "{:?}",
        caret.kind
    );
    assert!(caret.snooze.is_some());
}

#[test]
fn snooze_drop_is_narrow_and_not_a_toggle() {
    let parsed = execute("@job:email-dan-eod!").expect("drop parses");
    assert!(parsed.body.is_empty());
    assert_eq!(parsed.route.as_deref(), Some("job"));
    assert!(
        matches!(parsed.kind, CaptureKind::PomodoroLink { .. }),
        "{:?}",
        parsed.kind
    );
    let snooze = parsed.snooze.as_ref().expect("drop intent");
    assert!(snooze.drop);
    assert_eq!(snooze.span, Some((0, 19)));

    let edited = editor("@job:email-dan-eod!");
    assert_eq!(edited.mode, EditorMode::PomodoroLink);
    assert!(edited.diagnostics.is_empty(), "{:?}", edited.diagnostics);
    assert_eq!(
        ranges(&edited),
        vec![
            (0, 4, SpanKind::PomodoroRoute),
            (5, 18, SpanKind::PomodoroBlockId),
            (18, 19, SpanKind::Snooze),
        ]
    );

    // The established `+`-family toggle keeps its kind and carries no
    // snooze: `@route:id!` above claimed the drop precisely because it
    // has no `+`.
    let toggle = execute("@job+email-dan!").expect("toggle parses");
    assert!(
        matches!(toggle.kind, CaptureKind::TaskToggle { .. }),
        "{:?}",
        toggle.kind
    );
    assert!(toggle.snooze.is_none());
    assert_eq!(editor("@job+email-dan!").mode, EditorMode::TaskToggle);

    // Near misses never claim the drop: the trailing `!` still fails
    // block-ID validation on both paths. (`=x!` is a valid close with a
    // complete-all group, not a drop near miss.)
    for raw in [
        "@job:email-dan-eod!x",
        "@job:email-dan-eod#sec!",
        "@job:email-dan-eod!!",
    ] {
        assert!(execute(raw).is_err(), "{raw}");
        assert!(!codes(&editor(raw)).is_empty(), "{raw}");
    }
}

#[test]
fn numeric_route_drop_matches_strict_parse() {
    // An unescaped all-numeric route stays prose elsewhere, but the narrow
    // claimed drop names it directly: strict execution drops the row, so the
    // editor must agree on mode, route, block ID, body, and spans.
    for raw in ["@20261125:here!", "@2026:here!"] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert!(parsed.body.is_empty(), "{raw}");
        let route = parsed.route.as_deref().expect("{raw} has route");
        assert!(
            parsed.snooze.as_ref().is_some_and(|snooze| snooze.drop),
            "{raw}"
        );
        let span = parsed.snooze.as_ref().and_then(|snooze| snooze.span);
        assert_eq!(span, Some((0, raw.len())), "{raw}");

        let edited = editor(raw);
        assert_eq!(edited.mode, EditorMode::PomodoroLink, "{raw}");
        assert!(edited.body.is_empty(), "{raw}");
        assert_eq!(edited.route.as_deref(), Some(route), "{raw}");
        assert_eq!(edited.block_id.as_deref(), Some("here"), "{raw}");
        assert!(
            edited.diagnostics.is_empty(),
            "{raw}: {:?}",
            edited.diagnostics
        );
        let route_end = 1 + route.len();
        let block_end = raw.len() - 1;
        assert_eq!(
            ranges(&edited),
            vec![
                (0, route_end, SpanKind::PomodoroRoute),
                (route_end + 1, block_end, SpanKind::PomodoroBlockId),
                (block_end, raw.len(), SpanKind::Snooze),
            ],
            "{raw}"
        );
    }

    // Offsets stay in original UTF-8 bytes after a preceding Unicode item.
    let raw = "Réparer\n\n@20261125:here!";
    let offset = raw.find("@20261125").expect("drop offset");
    let edited = editor(raw);
    assert_eq!(edited.items.len(), 2, "{raw}");
    let drop_item = &edited.items[1];
    assert_eq!(drop_item.mode, EditorMode::PomodoroLink, "{raw}");
    assert_eq!(drop_item.route.as_deref(), Some("20261125"), "{raw}");
    assert!(drop_item.body.is_empty(), "{raw}");
    let mut actual: Vec<_> = drop_item
        .spans
        .iter()
        .map(|span| (span.start, span.end, span.kind))
        .collect();
    actual.sort_by_key(|span| (span.0, span.1));
    assert_eq!(
        actual,
        vec![
            (offset, offset + 9, SpanKind::PomodoroRoute),
            (offset + 10, offset + 14, SpanKind::PomodoroBlockId),
            (offset + 14, offset + 15, SpanKind::Snooze),
        ],
        "{raw}"
    );

    // Near misses never claim the drop on either path. An unescaped
    // all-numeric route stays prose outside the narrow claimed drop, so
    // trailing junk keeps its ordinary prose meaning instead of failing
    // block-ID validation like the alphabetic shapes above.
    for raw in [
        "@20261125:here!x",
        "@20261125:here!!",
        "@20261125:here! extra",
    ] {
        let parsed = execute(raw).expect("{raw} stays prose");
        assert!(
            !parsed.snooze.as_ref().is_some_and(|snooze| snooze.drop),
            "{raw}"
        );
        let edited = editor(raw);
        assert!(codes(&edited).is_empty(), "{raw}: {:?}", edited.diagnostics);
        assert_eq!(edited.mode, EditorMode::Task, "{raw}");
        assert_eq!(edited.body, raw, "{raw}");
        assert!(edited.route.is_none(), "{raw}");
    }
    // A drop with a snooze marker on the same item is not a drop at all.
    let raw = "@20261125:here! %z19";
    let parsed = execute(raw);
    let edited = editor(raw);
    assert_eq!(parsed.is_err(), !codes(&edited).is_empty(), "{raw}");
    if let Ok(parsed) = parsed {
        assert!(
            !parsed.snooze.as_ref().is_some_and(|snooze| snooze.drop),
            "{raw}"
        );
    }
}

#[test]
fn snooze_bare_and_conflicts_agree_across_strict_and_editor() {
    // Each pair names the diagnostic code plus inputs whose strict error
    // text must equal the editor diagnostic message.
    let cases: &[(&str, &[&str])] = &[
        (
            "incomplete_snooze",
            &["@job:email-dan-eod %z", "Fix sink @home %z"],
        ),
        (
            "invalid_snooze",
            &[
                "@job:email-dan-eod %s2 %z19",
                "@job:email-dan-eod %z19 %s2",
                "^job:email-dan-eod %s2 %z19",
                "Fix sink @home %s2 %z19",
                "Fix %s0 @home %z19",
                "@job:email-dan-eod %p2 %z19",
                "Fix sink @home %p2 %z19",
                "@job:email-dan-eod#night %z19",
                "Fix sink @job:email-dan-eod#night %z19",
                "@job:email-dan-eod=3 %z19",
                "^job:email-dan-eod=3 %z19",
                "Fix sink @job:email-dan-eod=3 %z19",
                "@job:email-dan-eod=x %z19",
                "@job:email-dan-eod %z19\n- kid notes",
                "jot %n %z19",
                "Fix @home#Sec %z19",
                "Fix @home+abc %z19",
                "note @a+x @b+y %z9",
            ],
        ),
    ];
    for (code, raws) in cases {
        for raw in *raws {
            let error = execute(raw).expect_err(raw);
            let edited = editor(raw);
            let diagnostic_codes = codes(&edited);
            assert_eq!(
                diagnostic_codes,
                vec![*code],
                "{raw}: {diagnostic_codes:?}"
            );
            assert_eq!(edited.diagnostics[0].message, error, "{raw}");
        }
    }

    // A drop marker with anything else on the item is not a drop at all:
    // the trailing `!` still fails block-ID validation on both paths.
    let raw = "@job:email-dan-eod! %z19";
    let error = execute(raw).expect_err(raw);
    let edited = editor(raw);
    assert_eq!(codes(&edited), vec!["invalid_pomodoro_block_id"], "{raw}");
    assert_eq!(edited.diagnostics[0].message, error, "{raw}");
}

#[test]
fn snooze_stays_literal_outside_terminal_claims() {
    // Uppercase never claims: it stays task text on both paths.
    for raw in ["Z:19 @home", "Fix Z:19 @home"] {
        let parsed =
            execute(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert!(parsed.snooze.is_none(), "{raw}");
        assert_eq!(codes(&editor(raw)).len(), 0, "{raw}");
    }
    // Code spans and mid-line prose never become parent markers.
    let code = "Fix @home `%z19`";
    let parsed = execute(code).expect("code literal parses");
    assert!(parsed.snooze.is_none());
    assert_eq!(parsed.body, "Fix @home `%z19`");
    assert_eq!(editor(code).body, "Fix @home `%z19`");

    // A non-terminal `z:` inside child prose stays literal and unclaimed.
    let child = "Fix @home\n- kid %z19 notes";
    let parsed = execute(child).expect("child prose parses");
    assert!(parsed.snooze.is_none(), "{child}");
    assert_eq!(codes(&editor(child)).len(), 0, "{child}");
}

#[test]
fn snooze_duplicate_refuses_a_second_percent_z() {
    let raw = "Fix @home %z19 %z20";
    let error = execute(raw).expect_err("duplicate %z");
    assert!(error.contains("directive (%z)"), "{error}");
    let edited = editor(raw);
    assert!(
        codes(&edited).contains(&"duplicate_capture_marker"),
        "{raw}: {:?}",
        edited.diagnostics
    );
}
