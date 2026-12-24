//! Notebook-draft-language claim tests.
//!
//! List, global, and forced composition, `#section^id`, teaching refusals,
//! `%c`/`%l`/`%n`/`%t`, and ordinary-route named bullets. Fail-closed
//! execution stays with the CLI suite until the writer phase.

use super::super::draft::TemplateCodedError;
use super::*;
use crate::native::capture_language::notebook::{
    candidate_notebook_routes, discover_notebook_creates,
    resolve_notebook_section, staged_notebook_sections, NotebookRouteInfo,
    NotebookRoutePolicy, NotebookSection, NotebookSectionProvenance,
    NotebookSectionResolution,
};
use crate::native::capture_language::place::format_notebook_section_create_title;

fn policy() -> NotebookRoutePolicy {
    let mut policy = NotebookRoutePolicy::default();
    policy.insert(
        "dev".into(),
        NotebookRouteInfo {
            title: "Developer tools".into(),
            summary: Some("Tools".into()),
            owner: Some("dev".into()),
            breadcrumb: vec!["dev".into(), "Developer tools".into()],
            sections: vec![super::super::notebook::NotebookSection {
                title: "Git".into(),
                line_index: 6,
            }],
        },
    );
    policy
}

fn strict_options(
    notebook_policy: Option<&NotebookRoutePolicy>,
) -> CaptureParseOptions<'_> {
    CaptureParseOptions {
        notebook_policy,
        ..CaptureParseOptions::routing_off()
    }
}

fn editor_options(
    notebook_policy: Option<&NotebookRoutePolicy>,
) -> EditorParseOptions<'_> {
    EditorParseOptions {
        notebook_policy,
        ..EditorParseOptions::routing_off()
    }
}

fn strict(raw: &str) -> Result<ParsedCaptureText, String> {
    let policy = policy();
    parse_capture_text_with_options(
        raw,
        None,
        None,
        &strict_options(Some(&policy)),
    )
}

fn draft(raw: &str) -> Result<ParsedCaptureDraft, String> {
    let policy = policy();
    parse_capture_draft_with_options(
        raw,
        None,
        None,
        &strict_options(Some(&policy)),
    )
}

fn draft_coded(raw: &str) -> Result<ParsedCaptureDraft, TemplateCodedError> {
    let policy = policy();
    parse_capture_draft_with_options_coded(
        raw,
        None,
        None,
        &strict_options(Some(&policy)),
    )
}

fn draft_code(raw: &str) -> &'static str {
    draft_coded(raw)
        .expect_err("notebook refusal")
        .code
        .expect("coded notebook refusal")
}

fn editor_parse(raw: &str) -> EditorItemParse {
    let policy = policy();
    parse_for_editor_with(raw, &editor_options(Some(&policy)))
        .items
        .remove(0)
}

fn editor_full(raw: &str) -> EditorParse {
    let policy = policy();
    parse_for_editor_with(raw, &editor_options(Some(&policy)))
}

fn assert_note(
    raw: &str,
    body: &str,
    section: Option<&str>,
    exact: bool,
    block_id: Option<&str>,
) {
    let parsed = strict(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
    let CaptureKind::NotebookNote {
        section: got_section,
        exact_section,
        block_id: got_id,
    } = &parsed.kind
    else {
        panic!("{raw}: not a notebook note: {:?}", parsed.kind);
    };
    assert_eq!(parsed.body, body, "{raw}");
    assert_eq!(parsed.route.as_deref(), Some("dev"), "{raw}");
    assert_eq!(got_section.as_deref(), section, "{raw}");
    assert_eq!(*exact_section, exact, "{raw}");
    assert_eq!(got_id.as_deref(), block_id, "{raw}");
    let editor = editor_parse(raw);
    assert_eq!(editor.mode, EditorMode::NotebookNote, "{raw}");
    assert_eq!(editor.body, body, "{raw}");
    assert_eq!(editor.route.as_deref(), Some("dev"), "{raw}");
    assert_eq!(editor.section.as_deref(), section, "{raw}");
    assert_eq!(editor.block_id.as_deref(), block_id, "{raw}");
    assert!(
        editor.diagnostics.is_empty(),
        "{raw}: {:?}",
        editor.diagnostics
    );
}

fn assert_sub_note(raw: &str, body: &str, parent: &str) {
    let parsed = strict(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
    let CaptureKind::NotebookSubNote { parent_block_id } = &parsed.kind else {
        panic!("{raw}: not a notebook sub-note: {:?}", parsed.kind);
    };
    assert_eq!(parsed.body, body, "{raw}");
    assert_eq!(parent_block_id, parent, "{raw}");
    let editor = editor_parse(raw);
    assert_eq!(editor.mode, EditorMode::NotebookSubNote, "{raw}");
    assert_eq!(editor.body, body, "{raw}");
    assert_eq!(editor.block_id.as_deref(), Some(parent), "{raw}");
}

fn assert_code(raw: &str, code: &str) {
    assert_eq!(draft_code(raw), code, "{raw}");
    let editor = editor_parse(raw);
    assert_eq!(
        editor.diagnostics.first().map(|diagnostic| diagnostic.code),
        Some(code),
        "{raw}: {:?}",
        editor.diagnostics
    );
}

#[test]
fn grammar_revision_is_sixty_one() {
    assert_eq!(GRAMMAR_REVISION, 62);
}

#[test]
fn individual_forms_claim_notes_and_sub_notes() {
    assert_note("A note @dev", "A note", None, false, None);
    assert_note("@dev A note", "A note", None, false, None);
    assert_note(
        "Keep `#task` as prose @dev#Ideas",
        "Keep `#task` as prose",
        Some("Ideas"),
        false,
        None,
    );
    assert_note(
        "An authored note @dev^idea-id",
        "An authored note",
        None,
        false,
        Some("idea-id"),
    );
    assert_sub_note("Child note @dev+parent-id", "Child note", "parent-id");
}

#[test]
fn clipboard_marker_keeps_text_on_both_sides_of_route() {
    assert_note("%c @dev Keep this", "Keep this", None, false, None);
    assert_note("Keep this @dev %c", "Keep this", None, false, None);
    assert_note(
        "Keep this %c @dev#Git",
        "Keep this",
        Some("Git"),
        false,
        None,
    );
}

#[test]
fn notebook_section_near_miss_has_editor_diagnostics() {
    let note = editor_parse("Keep this @dev#Gi");
    assert_eq!(
        note.diagnostics.first().map(|diagnostic| diagnostic.code),
        Some("notebook_section_near_miss")
    );
    let parsed = editor_parse("@dev#Gi\n- first\n- second");
    assert_eq!(parsed.mode, EditorMode::NotebookNote);
    assert_eq!(
        parsed.diagnostics.first().map(|diagnostic| diagnostic.code),
        Some("notebook_section_near_miss")
    );
}

#[test]
fn global_notebook_route_skips_capture_operations() {
    for raw in [
        "@@dev\nRemember this %n",
        "@@dev\nx",
        "@@dev\n=3",
        "@@dev\n+2",
        "@@dev\n-2",
        "@@dev\n- x",
    ] {
        let parsed =
            draft(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert!(
            parsed.items.iter().all(|item| !matches!(
                item.parsed.kind,
                CaptureKind::NotebookNote { .. }
                    | CaptureKind::NotebookSubNote { .. }
            )),
            "global notebook route claimed an operation: {raw}"
        );
    }
    let explicit = draft("@@dev\nChild @dev+parent-id")
        .unwrap_or_else(|error| panic!("explicit task link: {error}"));
    assert!(matches!(
        explicit.items[0].parsed.kind,
        CaptureKind::NotebookSubNote { .. }
    ));
}

#[test]
fn global_notebook_route_refuses_bullet_led_items() {
    let raw = "@@dev\n\n- a\n- b";
    assert_eq!(
        draft_code(raw),
        "notebook_global_bullet_requires_list",
        "{raw}"
    );
    let error = draft_coded(raw).expect_err("ambiguous notebook list");
    assert!(
        error.message.contains("use `@dev` on its own line"),
        "{}",
        error.message
    );
    let editor = editor_full(raw);
    assert!(
        editor.items.iter().any(|item| {
            item.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "notebook_global_bullet_requires_list"
            })
        }),
        "{editor:?}"
    );

    // A non-notebook global route keeps its ordinary task semantics.
    let area = draft("@@work\n\n- a")
        .unwrap_or_else(|error| panic!("area route changed: {error}"));
    assert!(matches!(area.items[0].parsed.kind, CaptureKind::Task));
    assert_eq!(area.items[0].parsed.body, "- a");
}

#[test]
fn notebook_capture_refuses_authored_checkbox_rows() {
    for raw in [
        "A note @dev\n- [ ] task row",
        "Child @dev+parent-id\n- [x] task row",
        "@dev#Git\n- [ ] task row",
    ] {
        assert_code(raw, "notebook_holds_no_tasks");
    }
}

#[test]
fn section_plus_id_splits_unquoted_and_quoted_carets() {
    assert_note(
        "Try mergiraf @dev#git^mergiraf",
        "Try mergiraf",
        Some("git"),
        false,
        Some("mergiraf"),
    );
    assert_note(
        "@dev#git^mergiraf Try mergiraf",
        "Try mergiraf",
        Some("git"),
        false,
        Some("mergiraf"),
    );
    assert_note(
        r#"Keep @dev#"Title^literal""#,
        "Keep",
        Some("Title^literal"),
        true,
        None,
    );
    assert_note(
        r#"Keep @dev#"Title"^nid"#,
        "Keep",
        Some("Title"),
        true,
        Some("nid"),
    );
    assert_note(
        r#"@dev#"Title"^nid Keep"#,
        "Keep",
        Some("Title"),
        true,
        Some("nid"),
    );
}

#[test]
fn incomplete_section_and_id_refuse_instead_of_falling_back() {
    assert_eq!(draft_code("Keep @dev#^id"), "notebook_section_required");
    assert_eq!(draft_code("Keep @dev^"), "notebook_block_id_required");
    assert_eq!(draft_code(r#"Keep @dev#""#), "notebook_section_required");
    let dangling = editor_parse("Keep @dev^");
    assert_eq!(dangling.mode, EditorMode::NotebookNote);
    assert!(dangling.needs.contains(&Need::BlockId), "{dangling:?}");
    assert!(dangling.diagnostics.is_empty(), "{dangling:?}");
    let missing_section = editor_parse("Keep @dev#^id");
    assert!(
        missing_section.needs.contains(&Need::Section),
        "{missing_section:?}"
    );
    let quoted = editor_parse(r#"Keep @dev#""#);
    assert!(quoted.needs.contains(&Need::Section), "{quoted:?}");
}

#[test]
fn notebook_list_files_notes_and_strips_bullet_prefixes() {
    let parsed = draft("@dev\n- first idea\n- second idea")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(parsed.items.len(), 2);
    for (item, body) in parsed.items.iter().zip(["first idea", "second idea"]) {
        let CaptureKind::NotebookNote {
            section,
            exact_section,
            block_id,
        } = &item.parsed.kind
        else {
            panic!(
                "list member is not a notebook note: {:?}",
                item.parsed.kind
            );
        };
        assert_eq!(item.parsed.body, body);
        assert_eq!(item.parsed.route.as_deref(), Some("dev"));
        assert!(section.is_none());
        assert!(!*exact_section);
        assert!(block_id.is_none());
        let list = item.list.as_ref().expect("list context");
        assert_eq!(list.kind, ListKind::Tasks);
        assert_eq!(list.count, 2);
    }
    let editor = editor_full("@dev\n- first idea\n- second idea");
    assert_eq!(editor.items.len(), 2);
    assert_eq!(editor.items[0].mode, EditorMode::NotebookNote);
    assert_eq!(editor.items[0].body, "first idea");
    assert_eq!(editor.items[1].body, "second idea");
}

#[test]
fn notebook_section_list_inherits_the_header_section() {
    let parsed = draft("@dev#Ideas\n- Big idea\n- Small idea")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(parsed.items.len(), 2);
    for item in &parsed.items {
        let CaptureKind::NotebookNote { section, .. } = &item.parsed.kind
        else {
            panic!("expected notebook note: {:?}", item.parsed.kind);
        };
        assert_eq!(section.as_deref(), Some("Ideas"));
        assert_eq!(item.list.as_ref().expect("list").kind, ListKind::Notes);
    }
}

#[test]
fn lone_notebook_header_needs_its_note_but_never_captures() {
    for raw in [
        "@dev",
        "@dev ",
        "@dev\n",
        "@dev\n\n",
        "@dev\n-",
        "@dev\n- ",
        "@dev\n- \n- ",
    ] {
        // Strict capture still refuses: there is nothing to write.
        assert_eq!(draft_code(raw), "notebook_holds_no_tasks", "{raw:?}");

        let parse = editor_full(raw);
        assert!(parse.diagnostics.is_empty(), "{raw:?}: {parse:?}");
        assert_eq!(parse.items.len(), 1, "{raw:?}: {parse:?}");
        let item = &parse.items[0];
        assert_eq!(item.mode, EditorMode::NotebookNote, "{raw:?}");
        assert_eq!(item.needs, vec![Need::NotebookNote], "{raw:?}");
        assert!(item.diagnostics.is_empty(), "{raw:?}: {item:?}");
        assert_eq!(item.route.as_deref(), Some("dev"), "{raw:?}");
        assert_eq!(item.section, None, "{raw:?}");
        assert_eq!(item.body, "", "{raw:?}");
        let list = item.list.as_ref().expect("list context");
        assert_eq!(list.kind, ListKind::Tasks, "{raw:?}");
        assert_eq!((list.position, list.count), (0, 0), "{raw:?}");
        let [span] = item.spans.as_slice() else {
            panic!("{raw:?}: one route span expected: {:?}", item.spans);
        };
        assert_eq!(span.kind, SpanKind::NotebookRoute, "{raw:?}");
        assert_eq!((span.start, span.end), (0, "@dev".len()), "{raw:?}");
        assert_eq!(span.title.as_deref(), Some("Developer tools"), "{raw:?}");
        assert_eq!(span.key.as_deref(), Some("dev"), "{raw:?}");
    }
}

#[test]
fn lone_notebook_header_waits_beside_other_items() {
    let parse = editor_full("First @work\n\n@dev\n\nLast @work");
    assert_eq!(parse.items.len(), 3, "{parse:?}");
    assert_eq!(parse.items[1].mode, EditorMode::NotebookNote);
    assert_eq!(parse.items[1].needs, vec![Need::NotebookNote]);
    for item in &parse.items {
        assert!(item.diagnostics.is_empty(), "{item:?}");
    }
    assert!(parse.items[0].needs.is_empty(), "{parse:?}");
    assert!(parse.items[2].needs.is_empty(), "{parse:?}");
}

#[test]
fn notebook_header_over_a_task_or_stray_line_keeps_its_refusal() {
    // A checkbox row is a task, so the notebook refuses it even when the
    // checkbox is still empty.
    for raw in ["@dev\n- [ ] ", "@dev\n- [ ] task", "@dev\n- [x] task"] {
        assert_code(raw, "notebook_holds_no_tasks");
    }
    // Task markers and merges on the route line keep their own outcome;
    // none of them is a header awaiting its first note.
    for raw in ["@dev&", "@dev*", "@dev &", "@dev *", "@dev &work:abc"] {
        let editor = editor_parse(raw);
        assert!(!editor.diagnostics.is_empty(), "{raw:?}: {editor:?}");
        assert!(editor.needs.is_empty(), "{raw:?}: {editor:?}");
    }
    let merge = editor_parse("@dev <");
    assert!(!merge.needs.contains(&Need::NotebookNote), "{merge:?}");
    // An orphaned child or a stray line is not a lone header. Bob cannot
    // capture it, so the editor must not call it a clean draft.
    for raw in ["@dev\n  - child", "@dev\nstray"] {
        let editor = editor_parse(raw);
        assert!(!editor.diagnostics.is_empty(), "{raw:?}: {editor:?}");
        assert!(editor.needs.is_empty(), "{raw:?}: {editor:?}");
    }
}

#[test]
fn empty_notebook_notes_list_is_empty_list() {
    assert_code("@dev#Ideas", "empty_list");
}

#[test]
fn empty_notebook_hash_header_needs_a_section() {
    assert_eq!(draft_code("@dev#"), "notebook_section_required");
    assert_eq!(draft_code("@dev#\n- a note"), "notebook_section_required");
    let editor = editor_parse("@dev#");
    assert_eq!(editor.mode, EditorMode::Incomplete);
    assert_eq!(editor.needs, vec![Need::Section]);
    assert!(editor.diagnostics.is_empty());
    assert!(editor
        .spans
        .iter()
        .any(|span| span.kind == SpanKind::InteractivePlaceholder));
}

#[test]
fn named_section_header_is_not_a_list() {
    let parsed = strict("@dev#git^mergiraf\n- nested detail")
        .unwrap_or_else(|error| panic!("{error}"));
    let CaptureKind::NotebookNote {
        section, block_id, ..
    } = &parsed.kind
    else {
        panic!("expected a single named note: {:?}", parsed.kind);
    };
    assert_eq!(section.as_deref(), Some("git"));
    assert_eq!(block_id.as_deref(), Some("mergiraf"));
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].body, "nested detail");
    let editor = editor_parse("@dev#git^mergiraf\n- nested detail");
    assert_eq!(editor.mode, EditorMode::NotebookNote);
    assert_eq!(editor.sub_bullets.len(), 1);
}

#[test]
fn plus_id_with_bullets_fans_out_sub_notes() {
    let parsed = draft("@dev+parent-id\n- child a\n- child b")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(parsed.items.len(), 2);
    for (index, (item, body)) in
        parsed.items.iter().zip(["child a", "child b"]).enumerate()
    {
        let CaptureKind::NotebookSubNote { parent_block_id } =
            &item.parsed.kind
        else {
            panic!("expected sub-note: {:?}", item.parsed.kind);
        };
        assert_eq!(parent_block_id, "parent-id");
        assert_eq!(item.parsed.body, body);
        let fanout = item.fanout.as_ref().expect("fan-out context");
        assert_eq!(fanout.position, index + 1);
        assert_eq!(fanout.count, 2);
        assert_eq!(fanout.marker, "@dev+parent-id");
    }
}

#[test]
fn ordinary_plus_list_does_not_fan_out() {
    let parsed = parse_capture_draft_with_options(
        "@work+parent-id\n- child a",
        None,
        None,
        &strict_options(Some(&policy())),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(parsed.items.len(), 1);
    assert!(
        !matches!(
            parsed.items[0].parsed.kind,
            CaptureKind::NotebookSubNote { .. }
        ),
        "{:?}",
        parsed.items[0].parsed.kind
    );
    assert!(parsed.items[0].fanout.is_none());
}

#[test]
fn global_destination_inherits_until_a_local_marker() {
    let inherited =
        draft("@@dev\nA shared note").unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(inherited.items.len(), 1);
    assert!(matches!(
        inherited.items[0].parsed.kind,
        CaptureKind::NotebookNote { .. }
    ));
    assert_eq!(inherited.items[0].parsed.body, "A shared note");
    assert_eq!(inherited.items[0].parsed.route.as_deref(), Some("dev"));
    let editor = editor_parse("@@dev\nA shared note");
    assert_eq!(editor.mode, EditorMode::NotebookNote);
    assert_eq!(editor.body, "A shared note");

    let item_level =
        strict("A shared note @@dev").unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(item_level.kind, CaptureKind::NotebookNote { .. }));
    assert_eq!(item_level.body, "A shared note");

    let local = draft("@@dev\nBuy milk @work")
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(local.items[0].parsed.kind, CaptureKind::Task));
    assert_eq!(local.items[0].parsed.route.as_deref(), Some("work"));
}

#[test]
fn global_place_suffixes_are_invalid_destinations() {
    for token in ["@@dev#Ideas", "@@dev^id", "@@dev+id"] {
        let raw = format!("{token}\nA note");
        let error = draft_coded(&raw).expect_err("invalid global");
        assert_eq!(
            error.message,
            super::super::line::invalid_global_destination_place_error(token),
            "{raw}"
        );
        let editor = editor_full(&raw);
        assert!(
            editor
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code
                    == "invalid_global_destination"),
            "{raw}: {:?}",
            editor.diagnostics
        );
    }
}

#[test]
fn forced_route_claims_notebook_and_keeps_at_tokens_literal() {
    let policy = policy();
    let options = CaptureParseOptions {
        recognize_lists: false,
        ..strict_options(Some(&policy))
    };
    let parsed = parse_capture_text_with_options(
        "A note @work",
        Some("dev"),
        None,
        &options,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(parsed.kind, CaptureKind::NotebookNote { .. }));
    assert_eq!(parsed.body, "A note @work");
    assert_eq!(parsed.route.as_deref(), Some("dev"));

    let sectioned = parse_capture_text_with_options(
        "A note",
        Some("dev"),
        Some("Ideas"),
        &options,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let CaptureKind::NotebookNote {
        section,
        exact_section,
        ..
    } = sectioned.kind
    else {
        panic!("forced section: {:?}", sectioned.kind);
    };
    assert_eq!(section.as_deref(), Some("Ideas"));
    assert!(exact_section);

    let mut sub_options = options;
    sub_options.forced_task = Some("parent-id");
    let child = parse_capture_text_with_options(
        "Child",
        Some("dev"),
        None,
        &sub_options,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let CaptureKind::NotebookSubNote { parent_block_id } = child.kind else {
        panic!("forced sub-note: {:?}", child.kind);
    };
    assert_eq!(parent_block_id, "parent-id");

    let mut drawer_options = options;
    drawer_options.forced_drawer = Some("req");
    let error = parse_capture_draft_with_options_coded(
        "A note",
        Some("dev"),
        None,
        &drawer_options,
    )
    .expect_err("forced drawer");
    assert_eq!(error.code, Some("notebook_marker_unsupported"));
}

#[test]
fn teaching_refusals_name_the_marker() {
    assert_code("#fix Keep @dev", "notebook_marker_unsupported");
    assert_code("Keep #fix @dev", "notebook_marker_unsupported");
    assert_code("Keep @dev #fix", "notebook_marker_unsupported");
    assert_code("Keep @dev %s3", "notebook_marker_unsupported");
    assert_code("Keep @dev %p2", "notebook_marker_unsupported");
    assert_code("Keep @dev s:3", "notebook_marker_unsupported");
    assert_code("Keep @dev $2", "notebook_marker_unsupported");
    assert_code("Keep @dev %z1530", "notebook_marker_unsupported");
    let retired_schedule = editor_parse("Keep @dev s:3");
    assert!(
        retired_schedule.diagnostics[0]
            .message
            .contains("notebook notes do not take `%s3`"),
        "{}",
        retired_schedule.diagnostics[0].message
    );
    let retired_priority = editor_parse("Keep @dev $2");
    assert!(
        retired_priority.diagnostics[0]
            .message
            .contains("notebook notes do not take `%p2`"),
        "{}",
        retired_priority.diagnostics[0].message
    );
    assert_code("Keep @dev %l", "notebook_marker_unsupported");
    assert_code("Keep @dev %n", "pomodoro_note_conflict");
    assert_code("Keep @dev !", "notebook_marker_unsupported");
    assert_code("Keep @dev =x", "notebook_marker_unsupported");
    assert_code("Keep @dev:abc", "notebook_holds_no_tasks");
    assert_code("Keep @dev &work:abc", "notebook_holds_no_tasks");
    assert_code("Keep @dev *work:abc", "notebook_holds_no_tasks");
    assert_code("Keep @dev ~work:abc", "notebook_holds_no_tasks");
    assert_code("Keep @dev+parent#req", "notebook_marker_unsupported");
    assert_code("Keep @dev^idea@", "notebook_project_seal");
    assert_code(
        "@work+abc > @dev+note#drawer",
        "transfer_destination_notebook",
    );
    assert_code("@dev+abc > @work", "notebook_holds_no_tasks");
    assert_code("New task < @dev+abc", "notebook_holds_no_tasks");
}

#[test]
fn above_range_dollar_amounts_stay_prose_on_notebook_notes() {
    let policy = policy();
    let options = CaptureParseOptions {
        priority_level_count: Some(4),
        route_scopes: None,
        ..strict_options(Some(&policy))
    };
    let parsed =
        parse_capture_text_with_options("Keep $50 @dev", None, None, &options)
            .unwrap_or_else(|error| panic!("{error}"));
    assert!(
        matches!(parsed.kind, CaptureKind::NotebookNote { .. }),
        "{:?}",
        parsed.kind
    );
    assert_eq!(parsed.body, "Keep $50");
    let editor = parse_for_editor_with(
        "Keep $50 @dev",
        &EditorParseOptions {
            priority_level_count: Some(4),
            route_scopes: None,
            ..editor_options(Some(&policy))
        },
    )
    .items
    .remove(0);
    assert_eq!(editor.mode, EditorMode::NotebookNote);
    assert_eq!(editor.body, "Keep $50");
    assert!(editor.diagnostics.is_empty(), "{:?}", editor.diagnostics);
}

#[test]
fn url_on_a_notebook_is_a_plain_note() {
    let routing = crate::native::url_routing::UrlRoutingPolicy {
        capture: true,
        gkeep: true,
        exclude_hosts: Vec::new(),
    };
    let policy = policy();
    let options = CaptureParseOptions {
        url_routing: Some(&routing),
        ..strict_options(Some(&policy))
    };
    let parsed = parse_capture_text_with_options(
        "https://example.com/post @dev",
        None,
        None,
        &options,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert!(
        matches!(parsed.kind, CaptureKind::NotebookNote { .. }),
        "{:?}",
        parsed.kind
    );
    assert_eq!(parsed.body, "https://example.com/post");
    let editor = parse_for_editor_with(
        "https://example.com/post @dev",
        &EditorParseOptions {
            url_routing: Some(&routing),
            ..editor_options(Some(&policy))
        },
    )
    .items
    .remove(0);
    assert_eq!(editor.mode, EditorMode::NotebookNote);
    assert_eq!(editor.body, "https://example.com/post");
}

#[test]
fn clip_directive_is_recorded_on_the_note() {
    let parsed =
        strict("Keep @dev %c").unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(parsed.kind, CaptureKind::NotebookNote { .. }));
    assert_eq!(parsed.clip, Some(ClipRequest::current()));
    assert_eq!(parsed.body, "Keep");
    let editor = editor_parse("Keep @dev %c");
    assert!(editor.diagnostics.is_empty(), "{:?}", editor.diagnostics);
    assert_eq!(editor.mode, EditorMode::NotebookNote);
}

#[test]
fn child_only_clip_stays_on_the_child() {
    // Grammar 41: a child-line `%c` never folds onto the parent site.
    let parsed = strict("Note title @dev\n- child note %c")
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(parsed.kind, CaptureKind::NotebookNote { .. }));
    assert_eq!(parsed.clip, None, "parent owns no site");
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].body, "child note");
    assert_eq!(
        parsed.sub_bullets[0].clip,
        Some(ClipRequest::current()),
        "child owns the site"
    );
    assert!(
        parsed.sub_bullets[0].source.is_some(),
        "child site keeps its anchor"
    );
}

#[test]
fn child_only_editor_reports_no_notebook_note_need() {
    // A bodyless note whose only content is a child site or slot still
    // reports no `notebook_note` need with a parent-only clip.
    for raw in ["Note title @dev\n- child note %c", "Note title @dev\n- %c"] {
        let editor = editor_parse(raw);
        assert!(editor.diagnostics.is_empty(), "{raw}: {editor:?}");
        assert!(
            !editor.needs.contains(&Need::NotebookNote),
            "{raw}: {editor:?}"
        );
    }
}

#[test]
fn template_expansion_sees_instance_notebook_routes() {
    assert_eq!(
        candidate_notebook_routes("Note {0} %t\n\n@dev hello\n"),
        vec!["dev"]
    );
    let parsed = draft("@dev {0} %t\n\nhello\n")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(parsed.items.len(), 1);
    assert!(matches!(
        parsed.items[0].parsed.kind,
        CaptureKind::NotebookNote { .. }
    ));
    assert_eq!(parsed.items[0].parsed.body, "hello");
}

#[test]
fn ordinary_named_bullet_keeps_block_id_without_a_notebook_policy() {
    let parsed = parse_capture_text_with_options(
        "Jot @notes#time^box",
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let CaptureKind::Bullet {
        section_prefix,
        block_id,
        exact,
    } = parsed.kind
    else {
        panic!("expected ordinary bullet: {:?}", parsed.kind);
    };
    assert_eq!(section_prefix.as_deref(), Some("time"));
    assert_eq!(block_id.as_deref(), Some("box"));
    assert!(!exact);
    let editor = parse_for_editor("Jot @notes#time^box");
    assert_eq!(editor.mode, EditorMode::Bullet);
    assert_eq!(editor.section.as_deref(), Some("time"));
    assert_eq!(editor.block_id.as_deref(), Some("box"));
}

#[test]
fn unicode_and_crlf_offsets_stay_on_char_boundaries() {
    let raw = "café @dev#git^nid";
    let editor = editor_parse(raw);
    for span in &editor.spans {
        assert!(raw.is_char_boundary(span.start), "{span:?}");
        assert!(raw.is_char_boundary(span.end), "{span:?}");
    }
    let route = editor
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::NotebookRoute)
        .expect("route span");
    assert_eq!(&raw[route.start..route.end], "@dev");
    let crlf = strict("A note @dev\r\n- detail")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(crlf.body, "A note");
    assert_eq!(crlf.sub_bullets.len(), 1);
    assert_eq!(crlf.sub_bullets[0].body, "detail");
}

#[test]
fn unknown_notebook_routes_stay_on_the_established_path() {
    let parsed =
        strict("A task @work").unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(parsed.kind, CaptureKind::Task));
    assert_eq!(parsed.route.as_deref(), Some("work"));
    let absent = parse_capture_text_with_options(
        "A note @dev",
        None,
        None,
        &strict_options(None),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(absent.kind, CaptureKind::Task));
}

fn assert_create(raw: &str, body: &str, parent: &str, notebook_id: &str) {
    let parsed = strict(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
    let CaptureKind::NotebookCreate {
        parent: got_parent,
        notebook_id: got_id,
    } = &parsed.kind
    else {
        panic!("{raw}: not a notebook create: {:?}", parsed.kind);
    };
    assert_eq!(parsed.body, body, "{raw}");
    assert_eq!(got_parent, parent, "{raw}");
    assert_eq!(got_id, notebook_id, "{raw}");
    let editor = editor_parse(raw);
    assert_eq!(editor.mode, EditorMode::NotebookCreate, "{raw}");
    assert_eq!(editor.body, body, "{raw}");
    assert_eq!(editor.route.as_deref(), Some(parent), "{raw}");
    assert_eq!(editor.block_id.as_deref(), Some(notebook_id), "{raw}");
    assert!(editor.has_local_destination, "{raw}");
    assert!(
        editor
            .spans
            .iter()
            .any(|span| span.kind == SpanKind::Directive),
        "{raw}: {:?}",
        editor.spans
    );
}

#[test]
fn complete_caret_seal_plus_note_creates_a_notebook() {
    assert_create(
        "Neovim config notes @dev^nvim@ %n",
        "Neovim config notes",
        "dev",
        "nvim",
    );
    assert_create(
        "@dev^nvim@ Neovim config notes %n",
        "Neovim config notes",
        "dev",
        "nvim",
    );
}

#[test]
fn empty_summary_stays_notebook_create_with_a_diagnostic() {
    let parsed =
        strict("@dev^nvim@ %n").unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(
        parsed.kind,
        CaptureKind::NotebookCreate {
            notebook_id,
            ..
        } if notebook_id == "nvim"
    ));
    let editor = editor_parse("@dev^nvim@ %n");
    assert_eq!(editor.mode, EditorMode::NotebookCreate);
    assert_eq!(
        editor.diagnostics.first().map(|diagnostic| diagnostic.code),
        Some("notebook_summary_required")
    );
}

#[test]
fn incomplete_or_colon_seals_keep_the_pomodoro_note_conflict() {
    assert_code("Keep @dev:nvim@ %n", "pomodoro_note_conflict");
    assert_code("Keep @dev^nvim@#name %n", "pomodoro_note_conflict");
    assert_code("Keep @dev^ %n", "pomodoro_note_conflict");
    assert_code("Keep @dev^nvim %n", "pomodoro_note_conflict");
}

#[test]
fn create_clip_is_line_owned_on_the_summary() {
    let parsed = strict("Keep @dev^nvim@ %n %c")
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(
        parsed.kind,
        CaptureKind::NotebookCreate {
            notebook_id,
            ..
        } if notebook_id == "nvim"
    ));
    assert_eq!(parsed.body, "Keep");
    assert_eq!(parsed.clip, Some(ClipRequest::current()));
    let editor = editor_parse("Keep @dev^nvim@ %n %c");
    assert_eq!(editor.mode, EditorMode::NotebookCreate);
    assert!(editor.diagnostics.is_empty(), "{:?}", editor.diagnostics);
    assert_eq!(
        editor
            .spans
            .iter()
            .filter(|span| span.kind == SpanKind::Directive)
            .count(),
        2,
        "create keeps both %n and %c directive spans: {:?}",
        editor.spans
    );
}

#[test]
fn create_seed_child_clip_stays_on_the_child() {
    let parsed = strict("Keep @dev^nvim@ %n\n- Tip %c")
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(matches!(parsed.kind, CaptureKind::NotebookCreate { .. }));
    assert_eq!(parsed.clip, None, "parent owns no site");
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].body, "Tip");
    assert_eq!(
        parsed.sub_bullets[0].clip,
        Some(ClipRequest::current()),
        "child owns the site"
    );
}

#[test]
fn create_slot_with_children_is_refused() {
    assert_code("Keep @dev^nvim@ %n\n- %c\n  - nested", "slot_with_children");
}

#[test]
fn list_slot_with_children_is_refused() {
    assert_code("@dev\n- %c\n  - nested", "slot_with_children");
    let editor = editor_parse("@dev\n- %c\n  - nested");
    assert_eq!(
        editor.diagnostics.first().map(|diagnostic| diagnostic.code),
        Some("slot_with_children"),
        "{:?}",
        editor.diagnostics
    );
}

#[test]
fn create_refusals_name_the_unsupported_marker() {
    assert_code("Keep @dev^nvim@ %n %l", "notebook_create_unsupported");
    assert_code("Keep @dev^nvim@ %n %s3", "notebook_create_unsupported");
    assert_code("Keep @dev^nvim@ %n %p2", "notebook_create_unsupported");
    assert_code("Keep @dev^nvim@ %n s:3", "notebook_create_unsupported");
    assert_code("Keep @dev^nvim@ %n $2", "notebook_create_unsupported");
    let create_schedule = editor_parse("Keep @dev^nvim@ %n s:3");
    assert!(
        create_schedule.diagnostics[0]
            .message
            .contains("notebook creation does not take `%s3`"),
        "{}",
        create_schedule.diagnostics[0].message
    );
    let create_priority = editor_parse("Keep @dev^nvim@ %n $2");
    assert!(
        create_priority.diagnostics[0]
            .message
            .contains("notebook creation does not take `%p2`"),
        "{}",
        create_priority.diagnostics[0].message
    );
    assert_code("Keep @dev^nvim@ %n #fix", "notebook_create_unsupported");
    assert_code("Keep @dev^nvim@ %n !", "notebook_create_unsupported");
    assert_code("Keep @dev^nvim@ %n =x", "notebook_create_unsupported");
    assert_code(
        "Keep @dev^nvim@ %n\n- named :id",
        "notebook_create_unsupported",
    );
    assert_code(
        "Keep @dev^nvim@ %n\n- ^existing",
        "notebook_create_unsupported",
    );
}

#[test]
fn create_does_not_absorb_into_a_global_declaration() {
    let parsed = editor_full("Neovim config notes @dev^nvim@ %n\n@@dev");
    assert_eq!(parsed.items[0].mode, EditorMode::NotebookCreate);
    assert!(parsed.items[0].has_local_destination);
}

#[test]
fn later_create_is_used_before_created() {
    let raw = "A note @dev_nvim\n\nNeovim config notes @dev^nvim@ %n";
    let creates = discover_notebook_creates(raw);
    assert_eq!(creates.len(), 1);
    let mut policy = policy();
    policy.insert_create(
        creates[0].route.clone(),
        creates[0].item_start,
        creates[0].marker_text.clone(),
        NotebookRouteInfo {
            title: "Nvim".into(),
            summary: Some(creates[0].summary.clone()),
            owner: Some("dev".into()),
            breadcrumb: vec!["dev".into(), "Nvim".into()],
            sections: Vec::new(),
        },
    );
    let error = parse_capture_draft_with_options_coded(
        raw,
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect_err("used before created");
    assert_eq!(error.code, Some("notebook_used_before_created"));
}

fn heading(title: &str, line_index: usize) -> NotebookSection {
    NotebookSection {
        title: title.to_string(),
        line_index,
    }
}

#[test]
fn resolve_notebook_section_follows_precedence_and_typed_capitals() {
    let git = heading("Git", 8);
    let merge = heading("Merge Tools", 20);
    let headings = vec![git.clone(), merge.clone()];

    assert_eq!(
        resolve_notebook_section("Git", true, &headings),
        NotebookSectionResolution::Existing {
            title: "Git".into(),
            line_index: 8,
        }
    );
    assert_eq!(
        resolve_notebook_section("git", false, &headings),
        NotebookSectionResolution::Existing {
            title: "Git".into(),
            line_index: 8,
        }
    );
    assert_eq!(
        resolve_notebook_section("merge-tools", false, &headings),
        NotebookSectionResolution::Existing {
            title: "Merge Tools".into(),
            line_index: 20,
        }
    );
    match resolve_notebook_section("API Design", true, &headings) {
        NotebookSectionResolution::Create { title } => {
            assert_eq!(title, "API Design");
        }
        other => panic!("quoted miss creates verbatim: {other:?}"),
    }
    match resolve_notebook_section("gi", false, &headings) {
        NotebookSectionResolution::NearMiss { slug, quoted_title } => {
            assert_eq!(slug, "git");
            assert_eq!(quoted_title, "Gi");
        }
        other => panic!("strict prefix is a near miss: {other:?}"),
    }
    match resolve_notebook_section("gt", false, &headings) {
        NotebookSectionResolution::NearMiss { slug, .. } => {
            assert_eq!(slug, "git");
        }
        other => panic!("distance 1 is a near miss: {other:?}"),
    }
    match resolve_notebook_section("gti", false, &headings) {
        NotebookSectionResolution::NearMiss { slug, .. } => {
            assert_eq!(slug, "git");
        }
        other => panic!("distance 2 is a near miss: {other:?}"),
    }
    match resolve_notebook_section("docker", false, &headings) {
        NotebookSectionResolution::Create { title } => {
            assert_eq!(title, "Docker");
        }
        other => panic!("unrelated slug creates: {other:?}"),
    }

    let duplicates = vec![heading("Git", 8), heading("Git", 22)];
    match resolve_notebook_section("git", false, &duplicates) {
        NotebookSectionResolution::Ambiguous { matches } => {
            assert_eq!(matches.len(), 2);
            assert_eq!(matches[0].line, 9);
            assert_eq!(matches[1].line, 23);
        }
        other => panic!("duplicate titles are ambiguous: {other:?}"),
    }
    let slug_ties = vec![heading("Git Tools", 4), heading("Git  Tools", 10)];
    match resolve_notebook_section("git-tools", false, &slug_ties) {
        NotebookSectionResolution::Ambiguous { matches } => {
            assert_eq!(matches.len(), 2);
            assert_eq!(matches[0].title, "Git Tools");
            assert_eq!(matches[1].title, "Git  Tools");
        }
        other => panic!("duplicate slugs are ambiguous: {other:?}"),
    }

    assert_eq!(format_notebook_section_create_title("API-keys"), "API Keys");
    assert_eq!(format_notebook_section_create_title("git"), "Git");
    assert_eq!(format_notebook_section_create_title("coc.nvim"), "Coc.nvim");
    match resolve_notebook_section("API-keys", false, &headings) {
        NotebookSectionResolution::Create { title } => {
            assert_eq!(title, "API Keys");
        }
        other => panic!("typed capitals survive create: {other:?}"),
    }
}

#[test]
fn staged_sections_include_earlier_creates_and_skip_later_and_failed() {
    let policy = policy();
    let raw =
        "Create @dev#docker\n\nNear @dev#gi\n\nHere @dev#\n\nLater @dev#api";
    let draft = split_capture_draft(raw);
    let here = draft
        .items
        .iter()
        .find(|item| item.lines[0].raw.text.contains("Here"))
        .expect("here item");
    let staged = staged_notebook_sections(&policy, raw, "dev", here.start);
    let titles: Vec<&str> = staged
        .iter()
        .map(|section| section.title.as_str())
        .collect();
    assert_eq!(titles, vec!["Git", "Docker"], "{titles:?}");
    assert_eq!(staged[0].provenance, NotebookSectionProvenance::Notebook);
    assert_eq!(staged[1].provenance, NotebookSectionProvenance::Draft);
    assert!(!titles.contains(&"Api") && !titles.contains(&"API"));
}

#[test]
fn staged_sections_surface_percent_n_seeds_to_a_later_glued_selector() {
    let raw =
        "Neovim notes @dev^nvim@ %n\n- **Keymaps**\n  - x\n\nMore @dev_nvim#";
    let draft = split_capture_draft(raw);
    let later = draft.items.last().expect("later item");
    let staged =
        staged_notebook_sections(&policy(), raw, "dev_nvim", later.start);
    let titles: Vec<&str> = staged
        .iter()
        .map(|section| section.title.as_str())
        .collect();
    assert_eq!(titles, vec!["Keymaps"], "{titles:?}");
    assert_eq!(staged[0].provenance, NotebookSectionProvenance::Draft);
}

#[test]
fn editor_reports_notebook_section_ambiguous() {
    let mut policy = NotebookRoutePolicy::default();
    policy.insert(
        "dev".into(),
        NotebookRouteInfo {
            title: "Developer tools".into(),
            summary: Some("Tools".into()),
            owner: Some("dev".into()),
            breadcrumb: vec!["dev".into(), "Developer tools".into()],
            sections: vec![heading("Git", 8), heading("Git", 22)],
        },
    );
    let parsed =
        parse_for_editor_with("Keep @dev#git", &editor_options(Some(&policy)))
            .items
            .remove(0);
    let diagnostic = parsed
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "notebook_section_ambiguous")
        .expect("ambiguous diagnostic");
    assert!(
        diagnostic.message.contains("lines 9 and 23"),
        "{}",
        diagnostic.message
    );
}

#[test]
fn editor_create_seed_exposes_bold_container_spans() {
    let raw = "Notes @dev^nvim@ %n\n- **Café API**\n  - x";
    let item = editor_parse(raw);
    let marker_spans: Vec<_> = item
        .spans
        .iter()
        .filter(|span| span.kind == SpanKind::DrawerMarker)
        .collect();
    let title = item
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::DrawerBullet)
        .expect("bold seed title span");
    assert_eq!(marker_spans.len(), 2);
    assert_eq!(&raw[title.start..title.end], "Café API");
    for marker in marker_spans {
        assert_eq!(&raw[marker.start..marker.end], "**");
    }
}
