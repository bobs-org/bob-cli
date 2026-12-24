//! Record-language claim tests (phase `record-language`).
//!
//! Route precedence, literal fallback, all marker families, field
//! opacity, source spans, empty title/partial stem, and template/list
//! boundaries. Fail-closed execution is covered by the CLI suite in
//! `tests/cli/capture/record.rs`.

use super::super::model::*;
use super::super::record::{
    AlbumRouteMeta, PerRouteDecision, RecordRoutePolicy,
    RECORD_FIELD_NESTED_CODE, RECORD_FOLDER_NOT_RECORD_CODE,
    RECORD_MARKER_UNSUPPORTED_CODE, RECORD_SHAPE_CODE, RECORD_STEM_CODE,
    RECORD_TITLE_CODE, RECORD_TRACKS_ROUTE_CODE, RECORD_TYPE_AS_FOLDER_CODE,
};
use super::*;
use crate::native::records::schema::parse_records_config;
use std::path::Path;

const CONFIG: &str = r#"
records:
  restaurant:
    dir: eat
    label: Restaurant
    fields:
      status: {required: true}
      location: {}
"#;

fn configured_policy() -> RecordRoutePolicy {
    let config = parse_records_config(CONFIG, Path::new("/config.yml"))
        .expect("test records config is valid");
    let record_type = config.record_type("restaurant").unwrap().clone();
    RecordRoutePolicy::absent()
        .insert_type_alias("restaurant".to_owned(), "eat".to_owned())
        .insert_route("restaurant".to_owned(), PerRouteDecision::Unclaimed)
        .insert_route(
            "eat".to_owned(),
            PerRouteDecision::AlbumValid {
                record_type,
                album: AlbumRouteMeta {
                    stem: "eat".to_owned(),
                    title: "Restaurants".to_owned(),
                    owner: Some("body".to_owned()),
                    breadcrumb: vec![
                        "Body".to_owned(),
                        "Restaurants".to_owned(),
                    ],
                },
            },
        )
}

fn strict_options(
    policy: Option<&RecordRoutePolicy>,
) -> CaptureParseOptions<'_> {
    CaptureParseOptions {
        url_routing: None,
        record_policy: policy,
        question_policy: None,
        notebook_policy: None,
        explicit_destination: false,
        has_global_destination: false,
        recognize_lists: true,
        global_route: None,
        forced_task: None,
        forced_drawer: None,
        priority_level_count: None,
        route_scopes: None,
        task_tags: None,
        machines: None,
        sase_blocks: false,
        allow_empty_sase_preload: false,
    }
}

fn editor_options(
    policy: Option<&RecordRoutePolicy>,
) -> EditorParseOptions<'_> {
    EditorParseOptions {
        url_routing: None,
        has_global_destination: false,
        record_policy: policy,
        question_policy: None,
        notebook_policy: None,
        known_drawer_keys: None,
        global_route: None,
        priority_level_count: None,
        route_scopes: None,
        task_tags: None,
        machines: None,
        sase_blocks: false,
    }
}

fn strict(raw: &str) -> Result<ParsedCaptureText, String> {
    let policy = configured_policy();
    parse_capture_text_with_options(
        raw,
        None,
        None,
        &strict_options(Some(&policy)),
    )
}

#[test]
fn draft_policy_resolves_album_routes_from_the_vault() {
    let dir = crate::native::test_dir::TestDir::new("bob-record-glue-");
    std::fs::write(dir.join("body.md"), "---\ntype: [[area]]\n---\n# Body\n")
        .unwrap();
    std::fs::write(
        dir.join("eat.md"),
        "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Places\nrecord:\n  noun: restaurant\n  label: Restaurant\n  fields: {}\n---\n# Restaurants\n",
    )
    .unwrap();
    let policy = crate::native::capture_record::record_policy_for_draft(
        &dir,
        "Ramen Nagi @eat/",
    );
    assert!(policy.is_usable_record_route("eat"), "eat is an album");
    assert!(!policy.is_usable_record_route("nope"));
    assert_eq!(
        crate::native::capture_language::candidate_dirs("Ramen Nagi @eat/"),
        vec!["eat".to_string()]
    );
    assert!(
        crate::native::capture_language::candidate_dirs("Buy milk").is_empty()
    );
}

fn strict_code(raw: &str) -> &'static str {
    let policy = configured_policy();
    parse_capture_draft_with_options_coded(
        raw,
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect_err("record refusal")
    .code
    .expect("coded record refusal")
}

fn editor_parse(raw: &str) -> EditorItemParse {
    let policy = configured_policy();
    parse_for_editor_with(raw, &editor_options(Some(&policy)))
        .items
        .remove(0)
}

fn assert_record_title(raw: &str, title: &str, dir: &str) {
    let parsed = strict(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("{raw}: not a record note: {:?}", parsed.kind);
    };
    assert_eq!(intent.title, title, "{raw}");
    assert_eq!(intent.dir, dir, "{raw}");
    assert_eq!(parsed.route.as_deref(), Some(dir), "{raw}");
    assert_eq!(parsed.body, title, "{raw}");
}

#[test]
fn route_first_and_title_first_claim_creation() {
    assert_record_title("@eat/ Ramen Nagi", "Ramen Nagi", "eat");
    assert_record_title("Ramen Nagi @eat/", "Ramen Nagi", "eat");
}

#[test]
fn explicit_stem_claims_both_positions() {
    let parsed =
        strict("@eat/^nagi-shop Ramen Nagi").expect("route-first stem");
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("not a record note");
    };
    assert_eq!(intent.explicit_stem.as_deref(), Some("nagi-shop"));
    assert_eq!(intent.title, "Ramen Nagi");

    let parsed =
        strict("Ramen Nagi @eat/^nagi-shop").expect("title-first stem");
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("not a record note");
    };
    assert_eq!(intent.explicit_stem.as_deref(), Some("nagi-shop"));
    assert_eq!(intent.title, "Ramen Nagi");
}

#[test]
fn bare_route_is_a_title_need() {
    assert_eq!(strict_code("@eat/"), RECORD_TITLE_CODE);
    assert_eq!(strict_code("@eat/   "), RECORD_TITLE_CODE);
    let item = editor_parse("@eat/");
    assert_eq!(item.mode, EditorMode::RecordNote);
    assert_eq!(item.needs, vec![Need::RecordTitle]);
    assert!(item.diagnostics.is_empty(), "bare route stays completable");
}

#[test]
fn middle_route_tokens_stay_literal() {
    // A record route in the middle of the line never claims; the line
    // stays an ordinary task.
    let parsed =
        strict("see @eat/ for details").expect("middle route stays a task");
    assert!(matches!(parsed.kind, CaptureKind::Task));
    assert_eq!(parsed.body, "see @eat/ for details");
}

#[test]
fn unknown_folders_stay_literal_task_text() {
    let parsed =
        strict("Ramen @notafolder/").expect("unknown folder stays a task");
    assert!(matches!(parsed.kind, CaptureKind::Task));
    // Absent policy (no records config at all) also stays literal.
    let parsed = parse_capture_text_with_options(
        "@eat/ Ramen Nagi",
        None,
        None,
        &strict_options(None),
    )
    .expect("absent policy stays a task");
    assert!(matches!(parsed.kind, CaptureKind::Task));
}

#[test]
fn forced_destination_keeps_record_text_literal() {
    let policy = configured_policy();
    let parsed = parse_capture_text_with_options(
        "@eat/ Ramen Nagi",
        Some("work"),
        None,
        &strict_options(Some(&policy)),
    )
    .expect("forced route keeps the text literal");
    assert!(matches!(parsed.kind, CaptureKind::Task));
}

#[test]
fn update_spelling_claims_both_positions_and_keeps_existing_stems() {
    for (raw, stem, note) in [
        ("@eat/ninja_sushi Went back", "ninja_sushi", "Went back"),
        ("Went back @eat/東京店", "東京店", "Went back"),
    ] {
        let parsed =
            strict(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        let CaptureKind::RecordUpdate { intent } = parsed.kind else {
            panic!("{raw}: expected RecordUpdate");
        };
        assert_eq!(intent.update_stem.as_deref(), Some(stem), "{raw}");
        assert_eq!(intent.explicit_stem, None, "{raw}");
        assert_eq!(intent.title, note, "{raw}");
        assert_eq!(parsed.body, note, "{raw}");
        assert_eq!(intent.action, super::super::record::RecordAction::Update);
        let (start, end) = intent.stem_range.expect("target stem range");
        assert_eq!(&raw[start..end], stem, "{raw}");
        let editor = editor_parse(raw);
        assert_eq!(editor.mode, EditorMode::RecordUpdate, "{raw}");
        assert!(editor.needs.is_empty(), "{raw}");
        assert!(editor.diagnostics.is_empty(), "{raw}");
    }
}

#[test]
fn route_only_update_has_no_title_need_and_parses_authored_notes() {
    let only_route = editor_parse("@eat/ninja_sushi");
    assert_eq!(only_route.mode, EditorMode::RecordUpdate);
    assert!(only_route.needs.is_empty());
    assert!(only_route.diagnostics.is_empty());

    let parsed = strict(
        "@eat/ninja_sushi\n- status:: liked\n- Still great\n  - Kelly agrees",
    )
    .expect("field-only and nested-note update");
    let CaptureKind::RecordUpdate { intent } = parsed.kind else {
        panic!("not a record update");
    };
    assert_eq!(intent.title, "");
    assert_eq!(intent.fields[0].key, "status");
    assert_eq!(intent.fields[0].value, "liked");
    assert_eq!(intent.notes[0].lines[0].text, "Still great");
    assert_eq!(intent.notes[0].lines[0].children[0].text, "Kelly agrees");
}

#[test]
fn malformed_stems_stay_in_the_record_path() {
    assert_eq!(strict_code("@eat/^"), RECORD_STEM_CODE);
    let longest = "a".repeat(200);
    assert_record_title(&format!("Ramen @eat/^{longest}"), "Ramen", "eat");
    assert_eq!(
        strict_code(&format!("Ramen @eat/^{longest}a")),
        RECORD_STEM_CODE
    );
    // A valid stem with more title text stays a creation.
    assert_record_title("@eat/^bad stem", "stem", "eat");
}

#[test]
fn unrelated_nested_task_routes_keep_task_meaning() {
    // These are nested task route forms, not record stem spellings.
    for raw in ["Ramen @eat/a+b", "Ramen @eat/#sec"] {
        match strict(raw) {
            Ok(parsed) => assert!(
                matches!(parsed.kind, CaptureKind::Task),
                "{raw}: {:?}",
                parsed.kind
            ),
            Err(error) => assert!(
                !error.contains("record"),
                "{raw}: record error leaks: {error}"
            ),
        }
    }
    for raw in ["@eat/^bad_stem Ramen", "Ramen @eat/^bad_stem"] {
        assert_eq!(strict_code(raw), RECORD_STEM_CODE, "{raw}");
    }
}

#[test]
fn task_markers_at_both_route_edges_refuse_as_record_modifiers() {
    let markers = [
        "#dinner",
        "%s3",
        "%p2",
        "%n",
        "%l",
        "&work:abc",
        "*work:abc",
        "~work:abc",
        "!work:abc",
        ":abc",
        "^abc",
        "=3",
        "x2",
    ];
    for marker in markers {
        for raw in [
            format!("@eat/ Ramen {marker}"),
            format!("Ramen {marker} @eat/"),
            format!("{marker} @eat/ Ramen"),
            format!("Ramen @eat/ {marker}"),
        ] {
            let error = parse_capture_draft_with_options_coded(
                &raw,
                None,
                None,
                &strict_options(Some(&configured_policy())),
            )
            .expect_err("task modifier must not hide the record route");
            assert_eq!(
                error.code,
                Some(RECORD_MARKER_UNSUPPORTED_CODE),
                "{raw}: {error:?}"
            );
            let editor = parse_for_editor_with(
                &raw,
                &editor_options(Some(&configured_policy())),
            );
            assert_eq!(editor.items[0].mode, EditorMode::RecordNote, "{raw}");
            assert_eq!(
                editor.items[0].diagnostics[0].code,
                RECORD_MARKER_UNSUPPORTED_CODE,
                "{raw}"
            );
        }
    }
}

#[test]
fn task_modifier_utf8_ranges_point_to_original_bytes() {
    for raw in ["🍜 @eat/ %s3", "%s3 @eat/ 🍜"] {
        let error = parse_capture_draft_with_options_coded(
            raw,
            None,
            None,
            &strict_options(Some(&configured_policy())),
        )
        .expect_err("schedule marker refuses");
        let (start, end) = error.span.expect("marker span");
        assert_eq!(&raw[start..end], "%s3", "{raw}");
        assert_eq!(error.code, Some(RECORD_MARKER_UNSUPPORTED_CODE));
    }
}

#[test]
fn escaped_type_text_decodes_in_title_but_keeps_original_range() {
    let raw = "Ramen \\#READ @eat/";
    let parsed = strict(raw).expect("escaped type text is literal");
    let CaptureKind::RecordNote { intent } = parsed.kind else {
        panic!("not a record");
    };
    assert_eq!(intent.title, "Ramen #READ");
    let range = intent.title_range.expect("original title range");
    assert_eq!(&raw[range.0..range.1], "Ramen \\#READ");
}

#[test]
fn field_values_do_not_claim_template_directives_or_hide_placeholders() {
    let policy = configured_policy();
    for raw in [
        "Ramen @eat/\\n- location:: %t",
        "@eat/ Ramen\\n- location:: %t",
    ] {
        let raw = raw.replace("\\n", "\n");
        let masked = super::super::record::mask_field_values_for_template(
            &raw,
            Some(&policy),
        );
        assert!(super::super::template::analyze(&masked).directive.is_none());
        strict(&raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
    }

    let raw = "{0} @eat/ %t\n- location:: {1}\n\nRamen %t";
    let masked = super::super::record::mask_field_values_for_template(
        raw,
        Some(&policy),
    );
    let analysis = super::super::template::analyze(&masked);
    assert!(analysis.directive.is_some(), "parent %t remains active");
    assert_eq!(analysis.placeholders.len(), 2);
    assert_eq!(
        &raw[analysis.placeholders[1].range.clone()],
        "{1}",
        "field placeholders remain available to the existing expander"
    );
}

#[test]
fn existing_non_record_folder_refuses() {
    let policy = RecordRoutePolicy::absent()
        .with_existing(["work".to_string()].into_iter().collect());
    let error = parse_capture_text_with_options(
        "Status @work/",
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect_err("existing non-record folder refuses");
    assert!(error.contains("not a record folder"), "{error}");
    let code = parse_capture_draft_with_options_coded(
        "Status @work/",
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect_err("coded refusal")
    .code
    .expect("code");
    assert_eq!(code, RECORD_FOLDER_NOT_RECORD_CODE);
}

#[test]
fn configured_type_id_as_folder_names_its_directory() {
    assert_eq!(
        strict_code("Dinner @restaurant/"),
        RECORD_TYPE_AS_FOLDER_CODE
    );
}

#[test]
fn legacy_records_config_does_not_claim_capture_routes() {
    let policy = RecordRoutePolicy::absent();
    for raw in ["@eat/ Ramen", "Ramen @eat/", "Ramen @notafolder/"] {
        let parsed = parse_capture_text_with_options(
            raw,
            None,
            None,
            &strict_options(Some(&policy)),
        )
        .expect("legacy config has no capture behavior");
        assert!(matches!(parsed.kind, CaptureKind::Task), "{raw}");
    }
    let parsed = parse_capture_text_with_options(
        "Buy milk @work",
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect("unrelated capture keeps working");
    assert!(matches!(parsed.kind, CaptureKind::Task));
}

#[test]
fn fields_parse_notes_stay_notes() {
    let parsed = strict(
        "@eat/ Ramen Nagi\n- status:: liked\n- location:: Clark\n- Spicy tuna was great.",
    )
    .expect("fields and notes");
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("not a record note");
    };
    assert_eq!(intent.fields.len(), 2);
    assert_eq!(intent.fields[0].key, "status");
    assert_eq!(intent.fields[0].value, "liked");
    assert_eq!(intent.fields[1].key, "location");
    assert_eq!(intent.fields[1].value, "Clark");
    assert_eq!(intent.notes.len(), 1);
    assert_eq!(intent.notes[0].lines.len(), 1);
    assert_eq!(intent.notes[0].lines[0].text, "Spicy tuna was great.");
    // A single colon stays a note, never a field.
    let parsed =
        strict("@eat/ Ramen\n- location: Clark").expect("single colon");
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("not a record note");
    };
    assert!(intent.fields.is_empty(), "single colon is not a field");
    assert_eq!(intent.notes[0].lines[0].text, "location: Clark");
    // Unknown keys stay field inputs for engine teaching.
    let parsed =
        strict("@eat/ Ramen\n- bogus:: yes").expect("unknown key stays input");
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("not a record note");
    };
    assert_eq!(intent.fields.len(), 1);
    assert_eq!(intent.fields[0].key, "bogus");
}

#[test]
fn sections_group_and_nested_notes_attach() {
    let parsed = strict(
        "@eat/ Ramen\n- **Visit Notes**\n  - Great broth\n- plain note\n- location:: Clark",
    )
    .expect("sections");
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("not a record note");
    };
    assert_eq!(
        intent.notes.len(),
        2,
        "section and plain groups stay distinct"
    );
    assert_eq!(
        intent.notes[0].section.as_deref(),
        Some("Visit Notes"),
        "section header groups"
    );
    assert_eq!(intent.notes[0].lines[0].text, "Great broth");
    assert!(intent.notes[0].lines[0].children.is_empty());
    assert!(intent.notes[1].section.is_none());
    assert_eq!(intent.notes[1].lines[0].text, "plain note");
    assert_eq!(intent.fields.len(), 1);
    assert_eq!(intent.fields[0].key, "location");
}

#[test]
fn record_sections_require_bold_and_empty_bold_headers_refuse() {
    let policy = configured_policy();
    let plain = parse_capture_draft_with_options_coded(
        "@eat/ Ramen\n- VISIT NOTES\n- Great broth",
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect("plain uppercase record lines stay ordinary content");
    let CaptureKind::RecordNote { intent } = &plain.items[0].parsed.kind else {
        panic!("not a record note: {plain:?}");
    };
    assert!(intent.notes.iter().all(|note| note.section.is_none()));

    let empty = parse_capture_draft_with_options_coded(
        "@eat/ Ramen\n- **Visit Notes**",
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect_err("empty record sections are not created");
    assert_eq!(empty.code, Some("empty_drawer_bullet"));
}

#[test]
fn record_section_bullets_parse_and_preserve_hide_as_a_note_root() {
    let parsed = strict(
        "@eat/ Ramen\n- #Evidence\n  - cite +beta\n- #hide\n  - private",
    )
    .expect("record sections");
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("not a record note");
    };
    assert_eq!(intent.notes.len(), 2);
    assert_eq!(intent.notes[0].section.as_deref(), Some("Evidence"));
    assert_eq!(
        intent.notes[0]
            .section_selector
            .as_ref()
            .map(|selector| selector.exact),
        Some(false)
    );
    assert_eq!(intent.notes[0].lines[0].text, "cite +beta");
    assert_eq!(intent.notes[1].section, None, "#hide is not a section");
    assert_eq!(intent.notes[1].lines[0].text, "#hide");
    assert_eq!(intent.notes[1].lines[0].children[0].text, "private");

    let exact = strict("@eat/ Ramen\n- #\"hide\"\n  - visible title").unwrap();
    let CaptureKind::RecordNote { intent } = exact.kind else {
        panic!("not a record note");
    };
    assert_eq!(intent.notes[0].section.as_deref(), Some("hide"));
    assert_eq!(
        intent.notes[0]
            .section_selector
            .as_ref()
            .map(|selector| selector.exact),
        Some(true)
    );
}

#[test]
fn record_section_bullets_refuse_text_and_empty_selectors() {
    for (raw, expected) in [
        (
            "@eat/ Ramen\n- #Evidence extra\n  - note",
            "section_bullet_text",
        ),
        ("@eat/ Ramen\n- #Evidence", "empty_section_bullet"),
        ("@eat/ Ramen\n- #\n  - note", "record_section_required"),
    ] {
        let error = parse_capture_draft_with_options_coded(
            raw,
            None,
            None,
            &strict_options(Some(&configured_policy())),
        )
        .expect_err("invalid section bullet refuses");
        assert_eq!(error.code, Some(expected), "{raw}: {error:?}");
    }
}

#[test]
fn record_section_selectors_report_editor_span_and_need() {
    let policy = configured_policy();
    let incomplete = "@eat/ Ramen\n- #\n  - note";
    let parsed =
        parse_for_editor_with(incomplete, &editor_options(Some(&policy)));
    assert_eq!(parsed.items[0].needs, vec![Need::RecordSection]);
    let section = parsed.items[0]
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::RecordSection)
        .expect("incomplete record section span");
    assert_eq!(
        &incomplete[section.start..section.end],
        "#",
        "the editor span covers the selector"
    );

    let complete = "@eat/ Ramen\n- #Evidence\n  - note";
    let parsed =
        parse_for_editor_with(complete, &editor_options(Some(&policy)));
    let section = parsed.items[0]
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::RecordSection)
        .expect("complete record section span");
    assert_eq!(
        &complete[section.start..section.end],
        "#Evidence",
        "the editor span covers the selector"
    );
}

#[test]
fn nested_bullets_under_fields_refuse() {
    assert_eq!(
        strict_code("@eat/ Ramen\n- location:: Clark\n  - nested detail"),
        RECORD_FIELD_NESTED_CODE
    );
}

#[test]
fn marker_families_refuse_outside_field_values() {
    for (raw, marker) in [
        ("Ramen #dinner @eat/", "#dinner"),
        ("Ramen %s3 @eat/", "%s3"),
        ("Ramen %p2 @eat/", "%p2"),
        ("Ramen p:2 @eat/", "p:2"),
        ("Ramen %n @eat/", "%n"),
        ("Ramen %l @eat/", "%l"),
        ("Ramen &work:abc @eat/", "&work:abc"),
        ("Ramen *work:abc @eat/", "*work:abc"),
        ("Ramen ~work:abc @eat/", "~work:abc"),
        ("Ramen !work:abc @eat/", "!work:abc"),
        ("Ramen :abc @eat/", ":abc"),
        ("Ramen ^abc @eat/", "^abc"),
        ("Ramen =3 @eat/", "=3"),
        ("Ramen x2 @eat/", "x2"),
    ] {
        let error = parse_capture_text_with_options(
            raw,
            None,
            None,
            &strict_options(Some(&configured_policy())),
        )
        .expect_err("marker refuses");
        assert!(error.contains(marker), "{raw}: {error}");
        assert!(error.contains("task marker"), "{raw}: {error}");
        let code = parse_capture_draft_with_options_coded(
            raw,
            None,
            None,
            &strict_options(Some(&configured_policy())),
        )
        .expect_err("coded refusal")
        .code
        .expect("code");
        assert_eq!(code, RECORD_MARKER_UNSUPPORTED_CODE, "{raw}");
    }
}

#[test]
fn hide_is_accepted_only_as_a_whole_tag_on_record_note_lines() {
    let parsed = strict("@eat/ Ramen\n- Good broth #hide")
        .expect("#hide is note text on record note lines");
    let CaptureKind::RecordNote { intent } = parsed.kind else {
        panic!("not a record note: {parsed:?}");
    };
    assert_eq!(intent.notes[0].lines[0].text, "Good broth #hide");

    let nested = strict("@eat/ Ramen\n- Good broth\n  - Why: #hide")
        .expect("#hide is note text on nested record note lines");
    let CaptureKind::RecordNote { intent } = nested.kind else {
        panic!("not a record note: {nested:?}");
    };
    assert_eq!(intent.notes[0].lines[0].text, "Good broth");
    assert_eq!(intent.notes[0].lines[0].children[0].text, "Why: #hide");

    for raw in [
        "@eat/ #hide Ramen",
        "@eat/ Ramen\n- Good broth #hidden",
        "@eat/ Ramen\n- Good broth #hide-x",
    ] {
        let error = strict(raw).expect_err("other task markers still refuse");
        assert!(error.contains("task marker"), "{raw}: {error}");
    }

    // A slash-suffixed hash is never a type marker, so `#hide/x` (like
    // `#health/x`) was already literal note text; it is not the hide tag.
    for raw in [
        "@eat/ Ramen\n- Good broth #hide/x",
        "@eat/ Ramen\n- Good broth #health/x",
    ] {
        let parsed =
            strict(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        let CaptureKind::RecordNote { intent } = parsed.kind else {
            panic!("not a record note: {parsed:?}");
        };
        assert!(intent.notes[0].lines[0].text.ends_with("/x"), "{raw}");
    }

    let escaped = strict("@eat/ Ramen\n- Literal \\#hide")
        .expect("escaped marker remains literal prose");
    let CaptureKind::RecordNote { intent } = escaped.kind else {
        panic!("not a record note: {escaped:?}");
    };
    assert!(intent.notes[0].lines[0].text.contains("\\#hide"));
}

#[test]
fn record_hide_note_tags_are_not_task_type_spans_or_completions() {
    let raw = "@eat/ Ramen\n- Good broth #hide";
    let parsed = editor_parse(raw);
    assert_eq!(parsed.mode, EditorMode::RecordNote);
    assert!(parsed.diagnostics.is_empty(), "{parsed:?}");
    assert!(!parsed
        .spans
        .iter()
        .any(|span| span.kind == SpanKind::TaskType));
    assert!(
        completion_field_at(raw, raw.len()).is_none(),
        "#hide must not open task type completion"
    );
    assert!(
        task_type_completion_at(raw, raw.len()).is_none(),
        "#hide must not produce a task type expansion candidate"
    );

    let update = strict("@eat/ramen_nagi\n- Keep this #hide")
        .expect("record update note accepts #hide");
    let CaptureKind::RecordUpdate { intent } = update.kind else {
        panic!("not a record update: {update:?}");
    };
    assert_eq!(intent.action, super::super::record::RecordAction::Update);
    assert!(intent.notes[0].lines[0].text.contains("#hide"));
}

#[test]
fn field_values_stay_opaque() {
    let parsed = strict(
        "@eat/ Ramen\n- note:: had #dinner with %s3 and %p2 %c &x:y ~z http://x [[Wikilink]] :link ^id +q =3 x2",
    )
    .expect("opaque field values");
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("not a record note");
    };
    assert_eq!(intent.fields.len(), 1);
    assert!(intent.fields[0].value.contains("#dinner"));
    assert!(intent.fields[0].value.contains("http://x"));
    assert!(intent.fields[0].value.contains("[[Wikilink]]"));
}

#[test]
fn prose_punctuation_stays_literal() {
    for raw in [
        "Ramen (great!) @eat/",
        "Ramen :) @eat/",
        "Ramen :smile: @eat/",
        "Ramen \"quoted #tag\" @eat/",
        "a = b @eat/",
        "x marks the spot @eat/",
        "C++ notes @eat/",
    ] {
        strict(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
    }
}

/// Slash words, each with an ordinary word of the same byte length.
const SLASH_WORDS: [(&str, &str); 4] = [
    ("/fix", "afix"),
    ("//cash", "aacash"),
    ("/usr/bin", "ausrabin"),
    ("/", "z"),
];

#[test]
fn slash_words_stay_literal_in_record_titles() {
    for (word, _) in SLASH_WORDS {
        for (raw, title) in [
            (format!("Ramen {word} @eat/"), format!("Ramen {word}")),
            (format!("@eat/ Ramen {word}"), format!("Ramen {word}")),
            (format!("{word} Ramen @eat/"), format!("{word} Ramen")),
            (format!("@eat/ {word} Ramen"), format!("{word} Ramen")),
            (format!("{word} @eat/"), word.to_string()),
            (format!("@eat/ {word}"), word.to_string()),
        ] {
            assert_record_title(&raw, &title, "eat");
            let editor = editor_parse(&raw);
            assert_eq!(editor.mode, EditorMode::RecordNote, "{raw}");
            assert_eq!(editor.body, title, "{raw}");
            assert!(editor.needs.is_empty(), "{raw}: {:?}", editor.needs);
            assert!(
                editor.diagnostics.is_empty(),
                "{raw}: {:?}",
                editor.diagnostics
            );
        }
    }
}

#[test]
fn slash_words_stay_literal_in_record_notes() {
    for (word, _) in SLASH_WORDS {
        let raw = format!(
            "@eat/ Ramen\n- Try {word}\n  - Nested {word} here\n- {word} first"
        );
        let parsed =
            strict(&raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        let CaptureKind::RecordNote { intent } = &parsed.kind else {
            panic!("{raw}: not a record note: {:?}", parsed.kind);
        };
        let lines = &intent.notes[0].lines;
        assert_eq!(lines[0].text, format!("Try {word}"), "{raw}");
        assert_eq!(
            lines[0].children[0].text,
            format!("Nested {word} here"),
            "{raw}"
        );
        assert_eq!(lines[1].text, format!("{word} first"), "{raw}");
        let editor = editor_parse(&raw);
        assert_eq!(editor.mode, EditorMode::RecordNote, "{raw}");
        assert!(
            editor.diagnostics.is_empty(),
            "{raw}: {:?}",
            editor.diagnostics
        );
    }
}

#[test]
fn slash_words_stay_literal_in_an_update_parent_line() {
    for (word, _) in SLASH_WORDS {
        for raw in [
            format!("@eat/ninja_sushi Try {word}"),
            format!("Try {word} @eat/ninja_sushi"),
        ] {
            let parsed =
                strict(&raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
            let CaptureKind::RecordUpdate { intent } = &parsed.kind else {
                panic!("{raw}: not a record update: {:?}", parsed.kind);
            };
            assert_eq!(intent.title, format!("Try {word}"), "{raw}");
            assert_eq!(
                intent.update_stem.as_deref(),
                Some("ninja_sushi"),
                "{raw}"
            );
            let editor = editor_parse(&raw);
            assert_eq!(editor.mode, EditorMode::RecordUpdate, "{raw}");
            assert!(
                editor.diagnostics.is_empty(),
                "{raw}: {:?}",
                editor.diagnostics
            );
        }
    }
}

#[test]
fn slash_words_read_like_ordinary_words_beside_a_record_route() {
    // A slash word no longer hides the route the way a task marker does, so
    // text on both sides of the route leaves it mid-line, as any word would.
    for (word, plain) in SLASH_WORDS {
        for shape in [
            "WORD @eat/",
            "@eat/ WORD",
            "WORD @eat/ Ramen",
            "Ramen @eat/ WORD",
            "WORD @eat/^nagi",
            "@eat/^nagi WORD",
            "WORD @eat/ninja_sushi",
            "@eat/ninja_sushi WORD",
            "@eat/ Ramen\n- WORD",
        ] {
            let slash_raw = shape.replace("WORD", word);
            let plain_raw = shape.replace("WORD", plain);
            let slash = strict(&slash_raw)
                .unwrap_or_else(|error| panic!("{slash_raw}: {error}"));
            let ordinary = strict(&plain_raw)
                .unwrap_or_else(|error| panic!("{plain_raw}: {error}"));
            assert_eq!(
                std::mem::discriminant(&slash.kind),
                std::mem::discriminant(&ordinary.kind),
                "{slash_raw}"
            );
            assert_eq!(slash.route, ordinary.route, "{slash_raw}");
            assert_eq!(
                slash.body,
                ordinary.body.replace(plain, word),
                "{slash_raw}"
            );

            let slash = editor_parse(&slash_raw);
            let ordinary = editor_parse(&plain_raw);
            assert_eq!(slash.mode, ordinary.mode, "{slash_raw}");
            assert_eq!(slash.route, ordinary.route, "{slash_raw}");
            assert_eq!(slash.needs, ordinary.needs, "{slash_raw}");
            let ranges = |item: &EditorItemParse| {
                item.spans
                    .iter()
                    .map(|span| (span.start, span.end, span.kind))
                    .collect::<Vec<_>>()
            };
            assert_eq!(ranges(&slash), ranges(&ordinary), "{slash_raw}");
            assert!(slash.diagnostics.is_empty(), "{slash_raw}");
        }
    }
}

#[test]
fn real_markers_beside_slash_words_still_refuse() {
    for (raw, marker) in [
        ("Ramen /fix %n @eat/", "%n"),
        ("%n @eat/ Ramen /fix", "%n"),
        ("@eat/ Ramen\n- Try /fix :abc", ":abc"),
        ("@eat/ninja_sushi Try /fix =3", "=3"),
    ] {
        let policy = configured_policy();
        let error = parse_capture_draft_with_options_coded(
            raw,
            None,
            None,
            &strict_options(Some(&policy)),
        )
        .expect_err("a real marker refuses");
        assert_eq!(error.code, Some(RECORD_MARKER_UNSUPPORTED_CODE), "{raw}");
        let (start, end) = error.span.expect("marker span");
        assert_eq!(&raw[start..end], marker, "{raw}");
        let editor = editor_parse(raw);
        assert_eq!(
            editor.diagnostics[0].code, RECORD_MARKER_UNSUPPORTED_CODE,
            "{raw}"
        );
    }
}

#[test]
fn editor_spans_cover_route_stem_and_fields() {
    let item = editor_parse("@eat/^nagi-shop Ramen\n- location:: Clark");
    assert_eq!(item.mode, EditorMode::RecordNote);
    assert_eq!(item.route.as_deref(), Some("eat"));
    assert_eq!(item.body, "Ramen");
    assert!(item.needs.is_empty());
    assert!(item.diagnostics.is_empty());
    let kinds: Vec<SpanKind> =
        item.spans.iter().map(|span| span.kind).collect();
    assert!(kinds.contains(&SpanKind::RecordRoute), "{kinds:?}");
    assert!(kinds.contains(&SpanKind::RecordFieldKey), "{kinds:?}");
    assert!(kinds.contains(&SpanKind::RecordFieldValue), "{kinds:?}");
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| **kind == SpanKind::RecordRoute)
            .count(),
        1,
        "one record_route over the whole token: {kinds:?}"
    );
    // Ranges re-slice the typed text.
    let raw = "@eat/^nagi-shop Ramen\n- location:: Clark";
    for span in &item.spans {
        let text = &raw[span.start..span.end];
        match span.kind {
            SpanKind::RecordRoute => assert_eq!(text, "@eat/^nagi-shop"),
            SpanKind::RecordFieldKey => assert_eq!(text, "location"),
            SpanKind::RecordFieldValue => assert_eq!(text, "Clark"),
            _ => {}
        }
    }
}

#[test]
fn editor_record_groups_expose_bold_container_spans() {
    let raw = "@eat/ Ramen\n- **Café Notes**\n  - broth was rich\n- plain note";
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
        .expect("record group title span");
    assert_eq!(marker_spans.len(), 2);
    assert_eq!(&raw[title.start..title.end], "Café Notes");
    for marker in marker_spans {
        assert_eq!(&raw[marker.start..marker.end], "**");
    }
}

#[test]
fn editor_empty_values_need_record_value() {
    let item = editor_parse("@eat/ Ramen\n- location::");
    assert_eq!(item.mode, EditorMode::RecordNote);
    assert_eq!(item.needs, vec![Need::RecordValue]);
}

#[test]
fn editor_keyless_bullets_need_record_field() {
    // (a) trailing empty `- ` bullet after a complete field.
    let trailing = editor_parse("@eat/ Ramen\n- location:: Clark\n- ");
    assert_eq!(trailing.mode, EditorMode::RecordNote);
    assert!(
        trailing.needs.contains(&Need::RecordField),
        "{:?}",
        trailing.needs
    );

    // (b) partial `- ye` key bullet.
    let partial = editor_parse("@eat/ Ramen\n- location:: Clark\n- ye");
    assert_eq!(partial.mode, EditorMode::RecordNote);
    assert!(
        partial.needs.contains(&Need::RecordField),
        "{:?}",
        partial.needs
    );

    // (c) update item with a keyless bullet.
    let update =
        editor_parse("@eat/ninja_sushi Went back\n- status:: liked\n- ");
    assert_eq!(update.mode, EditorMode::RecordUpdate);
    assert!(
        update.needs.contains(&Need::RecordField),
        "{:?}",
        update.needs
    );

    // (d) all first-level bullets complete: no field need.
    let complete = editor_parse("@eat/ Ramen\n- location:: Clark");
    assert_eq!(complete.mode, EditorMode::RecordNote);
    assert!(
        !complete.needs.contains(&Need::RecordField),
        "{:?}",
        complete.needs
    );

    // (e) non-record task dash bullets never need record fields.
    let task = editor_parse("Buy milk @dev\n- foo");
    assert!(!task.needs.contains(&Need::RecordField), "{:?}", task.needs);
}

#[test]
fn record_claims_before_transfer() {
    // A `>` in the title stays title text; the record claims before the
    // transfer parser can split it.
    let parsed = strict("A > B @eat/").expect("record wins over transfer");
    assert!(matches!(parsed.kind, CaptureKind::RecordNote { .. }));
}

#[test]
fn list_bullets_can_claim_records() {
    // A record route on a list bullet claims before list parsing, while
    // sibling bullets under the same header stay tasks.
    let policy = configured_policy();
    let draft = parse_capture_draft_with_options(
        "@work\n- Ramen @eat/\n- Buy milk",
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect("mixed list draft");
    assert_eq!(draft.items.len(), 2);
    assert!(
        matches!(draft.items[0].parsed.kind, CaptureKind::RecordNote { .. }),
        "record bullet claims"
    );
    assert!(
        matches!(draft.items[1].parsed.kind, CaptureKind::Task),
        "sibling stays a task"
    );
}

#[test]
fn local_record_route_overrides_global_declaration() {
    // `@@work` lifts the sibling task but leaves the record on `eat/`.
    let policy = configured_policy();
    let draft = parse_capture_draft_with_options(
        "@@work\nRamen @eat/\n\nBuy milk",
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect("global declaration draft");
    assert_eq!(draft.items.len(), 2);
    let CaptureKind::RecordNote { .. } = draft.items[0].parsed.kind else {
        panic!("record keeps its local route");
    };
    assert_eq!(draft.items[0].parsed.route.as_deref(), Some("eat"));
    assert_eq!(draft.items[1].parsed.route.as_deref(), Some("work"));
}

#[test]
fn invalid_child_lines_stay_in_the_record_path() {
    assert_eq!(
        strict_code("@eat/ Ramen\n    - four-space indent"),
        RECORD_SHAPE_CODE
    );
    assert_eq!(
        strict_code("@eat/ Ramen\n  - nested without owner"),
        RECORD_SHAPE_CODE
    );
}

#[test]
fn unicode_ranges_survive() {
    let raw = "@eat/ 🍜 Ramen — émoticônes\n- location:: Zürich";
    let parsed = strict(raw).expect("unicode record");
    let CaptureKind::RecordNote { intent } = &parsed.kind else {
        panic!("not a record note");
    };
    let (start, end) = intent.title_range.expect("title range");
    assert_eq!(&raw[start..end], "🍜 Ramen — émoticônes");
    let (start, end) = intent.route_range;
    assert_eq!(&raw[start..end], "@eat/");
    assert_eq!(
        &raw[intent.fields[0].value_range.0..intent.fields[0].value_range.1],
        "Zürich"
    );
}

#[test]
fn record_claim_is_shared_between_paths() {
    // The strict and editor paths share one claim: the same draft
    // classifies identically on both surfaces.
    let raw = "@eat/ Ramen Nagi\n- location:: Clark\n- Great spot";
    let strict_parsed = strict(raw).expect("strict");
    let editor = editor_parse(raw);
    assert_eq!(editor.mode, EditorMode::RecordNote);
    let CaptureKind::RecordNote { intent } = &strict_parsed.kind else {
        panic!("strict did not claim");
    };
    assert_eq!(intent.title, editor.body);
    assert_eq!(Some(intent.dir.as_str()), editor.route.as_deref());
    assert_eq!(intent.title, strict_parsed.body);
}

#[test]
fn album_tracks_routes_refuse_with_teaching_message() {
    // `@<album>/tracks/…` names a generated track page; capture into
    // `@<album>/` or `@<album>/<stem>` instead.
    for raw in [
        "Ramen @eat/tracks/status/liked",
        "@eat/tracks/status/liked Ramen",
        "Ramen @eat/tracks",
        "@eat/tracks Ramen",
        "Ramen @eat/^tracks",
    ] {
        assert_eq!(strict_code(raw), RECORD_TRACKS_ROUTE_CODE, "{raw}");
    }
    // The refusal teaches the generated-page rule.
    let policy = configured_policy();
    let error = parse_capture_draft_with_options_coded(
        "Ramen @eat/tracks/status/liked",
        None,
        None,
        &strict_options(Some(&policy)),
    )
    .expect_err("tracks refusal");
    assert!(
        error.message.contains("generated by `bob albums sync`"),
        "{}",
        error.message
    );
    assert!(error.message.contains("@eat/"), "{}", error.message);
}

#[test]
fn plus_stem_in_create_title_refuses_record_ref_in_title() {
    let error = parse_capture_draft_with_options_coded(
        "Ramen +query @eat/",
        None,
        None,
        &strict_options(Some(&configured_policy())),
    )
    .expect_err("create-title ref");
    assert_eq!(
        error.code,
        Some(super::super::record_ref::RECORD_REF_IN_TITLE_CODE)
    );
    let editor = editor_parse("Ramen +query @eat/");
    assert!(editor
        .spans
        .iter()
        .any(|span| span.kind == SpanKind::RecordRef));
    assert_eq!(
        editor.diagnostics[0]
            .rewrite
            .as_ref()
            .map(|rewrite| rewrite.replacement.as_str()),
        Some("\\+query")
    );
}

#[test]
fn plus_non_ref_and_glued_forms_stay_prose_in_titles() {
    for raw in [
        "Ramen +1 @eat/",
        "C++ notes @eat/",
        "Score A+ @eat/",
        "Ctrl+C @eat/",
    ] {
        let parsed =
            strict(raw).unwrap_or_else(|error| panic!("{raw}: {error}"));
        let CaptureKind::RecordNote { intent } = parsed.kind else {
            panic!("not a record note: {raw}");
        };
        assert!(
            intent.title.contains('+') || intent.title.contains("C++"),
            "{raw}"
        );
    }
}

#[test]
fn plus_stem_on_a_note_bullet_is_a_record_ref_span() {
    let editor =
        editor_parse("@eat/ Ramen\n- complements +plan_mode_is_a_gate");
    assert_eq!(editor.mode, EditorMode::RecordNote);
    assert!(editor.diagnostics.is_empty(), "{:?}", editor.diagnostics);
    let span = editor
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::RecordRef)
        .expect("record_ref span");
    assert_eq!(span.key.as_deref(), Some("plan_mode_is_a_gate"));
}

#[test]
fn plus_unsupported_and_cross_album_refuse() {
    let unsupported = parse_capture_draft_with_options_coded(
        "@eat/ Ramen\n- see +beta.v2",
        None,
        None,
        &strict_options(Some(&configured_policy())),
    )
    .expect_err("unsupported continuation");
    assert_eq!(
        unsupported.code,
        Some(super::super::record_ref::RECORD_REF_UNSUPPORTED_CODE)
    );
    let cross = parse_capture_draft_with_options_coded(
        "@eat/ Ramen\n- see +podcasts/show",
        None,
        None,
        &strict_options(Some(&configured_policy())),
    )
    .expect_err("cross album");
    assert_eq!(
        cross.code,
        Some(super::super::record_ref::RECORD_REF_CROSS_ALBUM_CODE)
    );
}

#[test]
fn plus_in_field_values_stays_opaque() {
    let parsed = strict("@eat/ Ramen\n- location:: +query alley")
        .expect("field values stay opaque");
    let CaptureKind::RecordNote { intent } = parsed.kind else {
        panic!("not a record note");
    };
    assert_eq!(intent.fields[0].value, "+query alley");
    let editor = editor_parse("@eat/ Ramen\n- location:: +query alley");
    assert!(editor
        .spans
        .iter()
        .all(|span| span.kind != SpanKind::RecordRef));
}

#[test]
fn plus_literals_on_note_bullets_stay_prose() {
    for raw in [
        "@eat/ Ramen\n- C++ and a+b and Ctrl+C",
        "@eat/ Ramen\n- score +1 and +5 and +1.5",
        "@eat/ Ramen\n- keep \\+query",
        "@eat/ Ramen\n- `+query` and [[page|+query]]",
    ] {
        let editor = editor_parse(raw);
        assert!(
            editor
                .spans
                .iter()
                .all(|span| span.kind != SpanKind::RecordRef),
            "{raw}: {:?}",
            editor.spans
        );
        assert!(
            editor.diagnostics.is_empty(),
            "{raw}: {:?}",
            editor.diagnostics
        );
    }
}

#[test]
fn plus_stem_on_an_update_parent_line_is_a_record_ref_span() {
    let editor = editor_parse("@eat/ninja_sushi complements +plan_mode");
    assert_eq!(editor.mode, EditorMode::RecordUpdate);
    let span = editor
        .spans
        .iter()
        .find(|span| span.kind == SpanKind::RecordRef)
        .expect("record_ref span");
    assert_eq!(span.key.as_deref(), Some("plan_mode"));
}
