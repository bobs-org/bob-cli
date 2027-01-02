use super::super::code_blocks::test_support::{
    assert_code_inside_text_area, bbox_words, BboxWord, TextArea,
};
use super::super::{
    parse_marker_with_normalization, stamp_and_install, MarkerValue,
    FIELD_HIDDEN_NOTES, FIELD_ID,
};
use super::*;

struct TempDir {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl TempDir {
    fn new(_name: &str) -> Self {
        let dir = tempfile::tempdir().expect("create temp directory");
        let path = dir.path().to_path_buf();
        Self { _dir: dir, path }
    }
}

fn options() -> CreateOptions {
    CreateOptions {
        audio: None,
        author: None,
        closed: false,
        dry_run: false,
        show_hidden: false,
        force: None,
        html: None,
        include_id: false,
        json: false,
        quiet: false,
        keep_intake_reason: None,
        listen: false,
        name: None,
        no_audio: false,
        output: None,
        plain: false,
        parent: "mac_inbox".to_string(),
        parent_default_reason: None,
        resolved_parent: None,
        published: None,
        sections: Vec::new(),
        ref_type: None,
        status: DEFAULT_STATUS.to_string(),
        title: None,
        explicit_status: None,
        capture: CaptureOutcome::Fresh,
        keep_intake: false,
        book_birth: None,
        birth_minute: None,
        producer: None,
        relate_to: None,
    }
}

fn config(root: &Path) -> Config {
    Config {
        bob_dir: root.to_path_buf(),
        lib_dir: root.join("lib"),
        ref_dir: root.join("ref"),
        xlib_dir: root.join("xlib"),
    }
}

fn write_ref(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create ref parent");
    }
    fs::write(path, body).expect("write ref note");
}

fn book_matches(argv: &[&str]) -> ArgMatches {
    command()
        .try_get_matches_from(argv)
        .expect("parse book flag argv")
}

#[test]
fn book_birth_request_defaults_to_no_choice() {
    let matches = book_matches(&["create", "report.md"]);
    assert_eq!(parse_book_birth_request(&matches).expect("no flags"), None);
}

#[test]
fn whole_book_flag_selects_whole_book_birth() {
    let matches = book_matches(&["create", "report.md", "-W"]);
    assert_eq!(
        parse_book_birth_request(&matches).expect("whole book"),
        Some(crate::native::books::BookBirthRequest::WholeBook)
    );
}

#[test]
fn chapters_file_parses_authored_outline() {
    let temp = TempDir::new("book-birth-parse");
    let chapters = temp.path.join("chapters.txt");
    fs::write(&chapters, "Alpha\nBeta\n").expect("write chapters");
    let path = chapters.to_string_lossy().into_owned();
    let matches = book_matches(&["create", "report.md", "-c", &path]);
    match parse_book_birth_request(&matches).expect("authored") {
        Some(crate::native::books::BookBirthRequest::Authored(outline)) => {
            assert_eq!(outline.entries.len(), 2)
        }
        other => panic!("expected authored outline, got {other:?}"),
    }
}

#[test]
fn chapters_missing_file_is_a_precise_error() {
    let matches = book_matches(&["create", "report.md", "-c", "missing.txt"]);
    let error = parse_book_birth_request(&matches).expect_err("missing file");
    assert!(
        error.message.contains("read --chapters missing.txt"),
        "{}",
        error.message
    );
}

#[test]
fn section_selections_become_sorted_section_options() {
    let mut with_sections = options();
    with_sections.sections = vec![
        "Intro".to_string(),
        "Close".to_string(),
        "Intro".to_string(),
    ];
    assert_eq!(
        source_note_options(&with_sections),
        Some(vec![
            "section:Close".to_string(),
            "section:Intro".to_string()
        ])
    );
    let mut combined = options();
    combined.closed = true;
    combined.sections = vec!["Intro".to_string(), "Close".to_string()];
    assert_eq!(
        source_note_options(&combined),
        Some(vec![
            "closed".to_string(),
            "section:Close".to_string(),
            "section:Intro".to_string()
        ])
    );
    assert_eq!(source_note_options(&options()), None);
}

#[test]
fn chapters_malformed_file_keeps_parser_line_number() {
    let temp = TempDir::new("book-birth-malformed");
    let chapters = temp.path.join("chapters.txt");
    fs::write(&chapters, "Alpha\nBad chapter | unknown\n")
        .expect("write chapters");
    let path = chapters.to_string_lossy().into_owned();
    let matches = book_matches(&["create", "report.md", "-c", &path]);
    let error = parse_book_birth_request(&matches).expect_err("malformed file");
    assert!(error.message.contains("line 2"), "{}", error.message);
}

#[test]
fn conflicting_book_flags_refuse_at_parse() {
    command()
        .try_get_matches_from([
            "create",
            "report.md",
            "-c",
            "chapters.txt",
            "-W",
        ])
        .expect_err("conflicting flags must fail");
}

#[test]
fn book_flags_require_a_books_ref_type() {
    let mut owned = options();
    owned.book_birth = Some(crate::native::books::BookBirthRequest::WholeBook);
    check_book_birth_ref_type("books", &owned).expect("books carry");
    let error = check_book_birth_ref_type("papers", &owned)
        .expect_err("non-books refuse");
    assert!(
        error.message.contains("need a books reference"),
        "{}",
        error.message
    );
    let plain = options();
    check_book_birth_ref_type("papers", &plain).expect("no flags always pass");
}

#[test]
fn unsupported_routes_refuse_book_flags() {
    let mut owned = options();
    owned.book_birth = Some(crate::native::books::BookBirthRequest::WholeBook);
    for route in ["article", "podcast", "video", "collection", "meeting"] {
        let error = refuse_unsupported_book_birth(route, &owned)
            .expect_err("unsupported route refuses");
        assert!(
            error.message.contains("do not apply"),
            "{route}: {}",
            error.message
        );
    }
    refuse_unsupported_book_birth("article", &options())
        .expect("no flags always pass");
    let error = refuse_book_birth_for_attach(&owned)
        .expect_err("listen attach refuses");
    assert!(
        error.message.contains("already-captured"),
        "{}",
        error.message
    );
}

#[test]
fn overwrite_request_carries_the_typed_book_choice() {
    let mut owned = options();
    owned.book_birth = Some(crate::native::books::BookBirthRequest::WholeBook);
    let request = overwrite_request(&owned, None);
    assert_eq!(request.book_birth, owned.book_birth);
    let plain = overwrite_request(&options(), None);
    assert_eq!(plain.book_birth, None);
}

#[test]
fn earlier_snapshots_sort_newest_first_and_hint_unread_ready() {
    let temp = TempDir::new("earlier-snapshots");
    let refs = temp.path.join("ref");
    write_ref(
            &refs.join("notes/harbor_cranes_261016.md"),
            "---\nsource_note: \"[[Harbor]]\"\nstatus: ready\ncreated: 2026-10-16T12:00:00-0400\n---\n",
        );
    write_ref(
            &refs.join("notes/harbor_cranes_261010.md"),
            "---\nsource_note: \"[[Harbor]]\"\nstatus: ready\ncreated: 2026-10-10T09:00:00-0400\n---\n",
        );
    write_ref(
            &refs.join("notes/harbor_cranes_260930.md"),
            "---\nsource_note: \"[[Harbor]]\"\nstatus: read\nhighlights_count: 7\ncreated: 2026-09-30T08:00:00-0400\n---\n",
        );
    write_ref(
            &refs.join("notes/harbor_cranes_260901.md"),
            "---\nsource_note: \"[[Harbor]]\"\nstatus: abandoned\ncreated: 2026-09-01T08:00:00-0400\n---\n",
        );
    write_ref(
            &refs.join("notes/harbor_cranes_legacy.md"),
            "---\nsource_note: \"[[Harbor]]\"\nlegacy_status: ready\ncreated: 2026-08-01T08:00:00-0400\n---\n",
        );
    write_ref(
            &refs.join("notes/other_note.md"),
            "---\nsource_note: \"[[Elsewhere]]\"\nstatus: ready\ncreated: 2026-10-20T08:00:00-0400\n---\n",
        );

    let earlier =
        collect_earlier_snapshots(&refs, "Harbor", "harbor_cranes_261016");
    let listings: Vec<String> =
        earlier.iter().map(EarlierSnapshot::listing).collect();
    assert_eq!(
        listings,
        [
            "harbor_cranes_261010 (ready, 0 highlights)",
            "harbor_cranes_260930 (read, 7 highlights)",
            "harbor_cranes_260901 (abandoned, 0 highlights)",
            "harbor_cranes_legacy (ready, 0 highlights)",
        ]
    );
    let hints: Vec<String> = earlier
        .iter()
        .filter(|item| item.is_unread_ready())
        .map(EarlierSnapshot::hint_line)
        .collect();
    assert_eq!(
            hints,
            [
                "hint: earlier snapshot harbor_cranes_261010 is still unread (0 highlights)",
                "hint: earlier snapshot harbor_cranes_legacy is still unread (0 highlights)",
            ]
        );
}

#[test]
fn title_prefers_frontmatter_then_h1_then_stem() {
    let source = Path::new("/tmp/fallback-title.md");
    assert_eq!(
        extract_title("---\ntitle: Frontmatter Title\n---\n# H1\n", source)
            .expect("frontmatter title"),
        "Frontmatter Title"
    );
    assert_eq!(
        extract_title("## Intro\n# H1 Title\n", source).expect("h1 title"),
        "H1 Title"
    );
    assert_eq!(
        extract_title("No title here.\n", source).expect("stem title"),
        "fallback-title"
    );
}

#[test]
fn plan_embeds_exact_output_stem_id_when_opted_in() {
    let temp = TempDir::new("include-id");
    let source = temp
        .path
        .join("202608/xprompt_role_binding/xprompt_role_binding.md");
    fs::create_dir_all(source.parent().expect("source parent"))
        .expect("create source parent");
    fs::write(&source, "# Xprompt Role Binding\n").expect("write source");
    let mut options = options();
    options.include_id = true;
    options.output = Some(temp.path.join("custom-export.pdf"));

    let plan =
        plan_create(&config(&temp.path), &source, &options).expect("plan");

    assert_eq!(plan.target, temp.path.join("custom-export.pdf"));
    assert_eq!(plan.id.as_deref(), Some("custom-export"));
    let marker = parse_marker_with_normalization(&plan.marker).expect("marker");
    assert_eq!(
        marker.projection.get(FIELD_ID),
        Some(&MarkerValue::String("custom-export".to_string()))
    );
}

#[test]
fn markdown_marker_gains_return_links_only_after_paired_render() {
    let temp = TempDir::new("stamp-marker-outcome");
    let source = temp.path.join("report.md");
    fs::write(&source, "# Report\n").expect("write source");
    let plan =
        plan_create(&config(&temp.path), &source, &options()).expect("plan");
    assert!(
        !plan.marker.contains("return_links"),
        "dry-run preview must not carry the key: {}",
        plan.marker
    );

    fn outcome(
        enabled: bool,
        paired: u32,
    ) -> super::super::return_links::ReportOutcome {
        super::super::return_links::ReportOutcome::Report(
            super::super::return_links::Report {
                version: 1,
                enabled,
                prefix: "bob:ret:".to_string(),
                paired,
                targets: 1,
                untagged: 0,
                github: 0,
                dead: Vec::new(),
                duplicates: Vec::new(),
            },
        )
    }

    let stamped =
        stamp_marker_for_outcome(&plan, &options(), &outcome(true, 2))
            .expect("stamp marker");
    assert!(stamped.contains("- return_links: true\n"), "{stamped}");
    let parsed = parse_marker_with_normalization(&stamped).expect("marker");
    assert_eq!(
        parsed.projection.get("return_links"),
        Some(&MarkerValue::Bool(true))
    );

    for unchanged in [
        super::super::return_links::ReportOutcome::Missing,
        super::super::return_links::ReportOutcome::Invalid("bad".to_string()),
        outcome(false, 3),
        outcome(true, 0),
    ] {
        assert_eq!(
            stamp_marker_for_outcome(&plan, &options(), &unchanged)
                .expect("stamp marker"),
            plan.marker,
            "{unchanged:?} must keep the planned marker"
        );
    }
}

#[test]
fn markdown_marker_carries_summary_in_extra_order() {
    let marker = compose_markdown_marker(
        "ready",
        "sase",
        "Report",
        Some("report"),
        Some("Jane Doe"),
        Some("2026-01-02"),
        Some("A useful dek."),
        None,
        None,
        Some("2026-10-16T12:00-0400"),
        false,
        None,
    )
    .expect("compose marker");
    let published_pos = marker
        .find("- published: 2026-01-02")
        .expect("published line");
    let summary_pos = marker
        .find("- summary: A useful dek.")
        .expect("summary line");
    let captured_pos = marker
        .find("- captured: 2026-10-16T12:00-0400")
        .expect("captured line");
    assert!(
            published_pos < summary_pos && summary_pos < captured_pos,
            "summary rides between published and captured per MARKER_EXTRA_ORDER: {marker}"
        );
    let parsed =
        parse_marker_with_normalization(&marker).expect("parse marker");
    assert_eq!(
        parsed.projection.get("summary"),
        Some(&MarkerValue::String("A useful dek.".to_string()))
    );
}

#[test]
fn missing_album_destinations_reports_absent_ids() {
    use std::collections::BTreeMap;
    let expected = vec![
        "rec-a".to_string(),
        "rec-b".to_string(),
        "rec-c".to_string(),
    ];
    let mut dests = BTreeMap::new();
    dests.insert("rec-a".to_string(), 1);
    dests.insert("rec-c".to_string(), 3);
    assert_eq!(
        missing_album_destinations(&expected, &dests),
        vec!["rec-b".to_string()]
    );
    assert!(missing_album_destinations(&expected, &{
        let mut all = BTreeMap::new();
        for id in &expected {
            all.insert(id.clone(), 1);
        }
        all
    })
    .is_empty());
}

#[test]
fn album_coverage_check_refuses_pdf_missing_destination() {
    use lopdf::dictionary;
    let temp = TempDir::new("album-coverage-missing");
    let pdf = temp.path.join("empty.pdf");
    let mut document = lopdf::Document::with_version("1.7");
    let pages_id = document.new_object_id();
    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => Vec::<lopdf::Object>::new(),
        "Count" => 0,
    };
    document
        .objects
        .insert(pages_id, lopdf::Object::Dictionary(pages));
    let catalog_id = document.new_object_id();
    let catalog = dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    };
    document
        .objects
        .insert(catalog_id, lopdf::Object::Dictionary(catalog));
    document.trailer.set("Root", catalog_id);
    document.save(&pdf).expect("save empty pdf");
    let expected = vec!["rec-alpha".to_string(), "rec-beta".to_string()];
    let error = check_album_destinations(&expected, &pdf)
        .expect_err("coverage must refuse a PDF without destinations");
    assert!(
        error.message.contains("album edition lost 2 records")
            && error.message.contains("rec-alpha"),
        "unexpected coverage error: {}",
        error.message
    );
}

#[test]
fn markdown_marker_carries_minute_captured_in_extra_order() {
    let marker = compose_markdown_marker(
        "ready",
        "sase",
        "Report",
        Some("report"),
        Some("Jane Doe"),
        Some("2026-01-02"),
        None,
        None,
        None,
        Some("2026-10-16T12:00-0400"),
        false,
        None,
    )
    .expect("compose marker");
    let captured_pos = marker
        .find("- captured: 2026-10-16T12:00-0400")
        .expect("captured line");
    let published_pos = marker
        .find("- published: 2026-01-02")
        .expect("published line");
    assert!(
        published_pos < captured_pos,
        "captured follows published per MARKER_EXTRA_ORDER: {marker}"
    );
    if marker.contains("return_links") {
        let links_pos =
            marker.find("return_links").expect("return links position");
        assert!(
            captured_pos < links_pos,
            "captured precedes return_links: {marker}"
        );
    }
    let parsed =
        parse_marker_with_normalization(&marker).expect("parse marker");
    assert_eq!(
        parsed.projection.get("captured"),
        Some(&MarkerValue::String("2026-10-16T12:00-0400".to_string()))
    );
}

#[test]
fn markdown_marker_carries_hidden_notes_after_return_links() {
    let marker = compose_markdown_marker(
        "ready",
        "sase",
        "Report",
        Some("report"),
        None,
        None,
        None,
        Some("eat"),
        None,
        Some("2026-10-16T12:00-0400"),
        true,
        Some(2),
    )
    .expect("compose marker");
    let links_pos = marker
        .find("- return_links: true")
        .expect("return_links line");
    let hidden_pos =
        marker.find("- hidden_notes: 2").expect("hidden_notes line");
    assert!(
        links_pos < hidden_pos,
        "hidden_notes follows return_links per MARKER_EXTRA_ORDER: {marker}"
    );
    let parsed =
        parse_marker_with_normalization(&marker).expect("parse marker");
    assert_eq!(
        parsed.projection.get(FIELD_HIDDEN_NOTES),
        Some(&MarkerValue::Number("2".to_string()))
    );
    let omitted = compose_markdown_marker(
        "ready",
        "sase",
        "Report",
        Some("report"),
        None,
        None,
        None,
        Some("eat"),
        None,
        Some("2026-10-16T12:00-0400"),
        false,
        None,
    )
    .expect("compose marker without hidden notes");
    assert!(
        !omitted.contains("hidden_notes"),
        "zero or unhidden editions omit the extra: {omitted}"
    );
}

#[test]
fn stamp_marker_for_outcome_keeps_hidden_notes() {
    let temp = TempDir::new("stamp-marker-keeps-hidden-notes");
    let source = temp.path.join("report.md");
    fs::write(&source, "# Report\n").expect("write source");
    let mut plan =
        plan_create(&config(&temp.path), &source, &options()).expect("plan");
    plan.hidden_notes = Some(3);
    plan.marker = compose_markdown_marker(
        "ready",
        "mac_inbox",
        &plan.title,
        plan.id.as_deref(),
        None,
        None,
        None,
        None,
        None,
        plan.captured.as_deref(),
        false,
        Some(3),
    )
    .expect("planned marker");
    assert!(
        plan.marker.contains("- hidden_notes: 3\n"),
        "planned marker carries hidden_notes: {}",
        plan.marker
    );
    let outcome = super::super::return_links::ReportOutcome::Report(
        super::super::return_links::Report {
            version: 1,
            enabled: true,
            prefix: "bob:ret:".to_string(),
            paired: 2,
            targets: 1,
            untagged: 0,
            github: 0,
            dead: Vec::new(),
            duplicates: Vec::new(),
        },
    );
    let stamped = stamp_marker_for_outcome(&plan, &options(), &outcome)
        .expect("stamp marker");
    assert!(
        stamped.contains("- hidden_notes: 3\n"),
        "recompose keeps hidden_notes: {stamped}"
    );
    assert!(stamped.contains("- return_links: true\n"), "{stamped}");
    let links_pos = stamped.find("return_links").expect("return_links");
    let hidden_pos = stamped.find("hidden_notes").expect("hidden_notes");
    assert!(
        links_pos < hidden_pos,
        "hidden_notes still follows return_links: {stamped}"
    );
}

#[test]
fn markdown_recompose_keeps_the_plan_stamp() {
    let temp = TempDir::new("stamp-marker-keeps-captured");
    let source = temp.path.join("report.md");
    fs::write(&source, "# Report\n").expect("write source");
    let plan =
        plan_create(&config(&temp.path), &source, &options()).expect("plan");
    let planned_captured = plan.captured.clone().expect("plan captured");
    assert!(
        plan.marker
            .contains(&format!("- captured: {planned_captured}")),
        "planned marker carries the plan stamp: {}",
        plan.marker
    );
    let outcome = super::super::return_links::ReportOutcome::Report(
        super::super::return_links::Report {
            version: 1,
            enabled: true,
            prefix: "bob:ret:".to_string(),
            paired: 2,
            targets: 1,
            untagged: 0,
            github: 0,
            dead: Vec::new(),
            duplicates: Vec::new(),
        },
    );
    let stamped = stamp_marker_for_outcome(&plan, &options(), &outcome)
        .expect("stamp marker");
    assert!(
        stamped.contains(&format!("- captured: {planned_captured}")),
        "recompose reuses the plan stamp: {stamped}"
    );
    assert!(stamped.contains("- return_links: true\n"), "{stamped}");
    let planned_without_links = plan
        .marker
        .replace(&format!("- captured: {planned_captured}\n"), "");
    let stamped_without_links = stamped
        .replace(&format!("- captured: {planned_captured}\n"), "")
        .replace("- return_links: true\n", "");
    assert_eq!(
        stamped_without_links, planned_without_links,
        "planned and stamped markers differ only by return_links"
    );
}

#[test]
fn pdf_marker_carries_minute_captured_in_extra_order() {
    let pdf_plan = super::super::pdf_target::PdfPlan {
        stem: "report".to_string(),
        title: "Report".to_string(),
        author: Some("Jane Doe".to_string()),
        published: Some("2026-01-02".to_string()),
        source_url: Some("https://example.com/paper.pdf".to_string()),
        captured: Some("2026-10-16T12:00-0400".to_string()),
        title_source: "pdf info",
        author_source: Some("pdf info"),
        published_source: None,
    };
    let marker = super::super::pdf_target::compose_pdf_marker(
        "ready",
        "sase",
        &pdf_plan,
        Some("report"),
        None,
    )
    .expect("compose pdf marker");
    let captured_pos = marker
        .find("- captured: 2026-10-16T12:00-0400")
        .expect("captured line");
    let published_pos = marker
        .find("- published: 2026-01-02")
        .expect("published line");
    assert!(
        published_pos < captured_pos,
        "captured follows published per MARKER_EXTRA_ORDER: {marker}"
    );
}

#[test]
fn code_break_filter_splits_long_inline_code_paths() {
    let Some(pandoc) = pandoc_command() else {
        eprintln!("skipping code break filter test: pandoc is required");
        return;
    };
    let temp = TempDir::new("code-break");
    let filter = temp.path.join("code-break.lua");
    fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
    let source = temp.path.join("report.md");
    fs::write(&source, "Path `src/sase/ace/tui.py` and `bead`.\n")
        .expect("write source");

    let output = Command::new(&pandoc)
        .arg(&source)
        .arg("--to=latex")
        .arg("--lua-filter")
        .arg(&filter)
        .output()
        .expect("run pandoc");
    assert!(output.status.success(), "{output:?}");
    let latex = String::from_utf8_lossy(&output.stdout);

    assert!(
        latex.contains(r"\texttt{src/}\allowbreak{}"),
        "long inline code must gain break points: {latex}"
    );
    assert!(
        latex.contains(r"\texttt{bead}"),
        "code without separators must stay a single span: {latex}"
    );
}

#[test]
fn code_break_filter_labels_only_unlabelled_code_blocks() {
    let Some(pandoc) = pandoc_command() else {
        eprintln!("skipping code label filter test: pandoc is required");
        return;
    };
    let temp = TempDir::new("code-label");
    let filter = temp.path.join("code-break.lua");
    fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
    // Echo the classes every block reaches the writer with.
    let probe = temp.path.join("probe.lua");
    fs::write(
            &probe,
            "function CodeBlock(cb)\n  return pandoc.RawBlock(FORMAT, cb.text .. '=[' .. table.concat(cb.classes, ' ') .. ']' .. cb.identifier)\nend\n",
        )
        .expect("write probe");
    let source = temp.path.join("report.md");
    fs::write(
            &source,
            "```\nfence\n```\n\n    indented\n\n``` {#named}\nidonly\n```\n\n```rust\nlabelled\n```\n\n``` {.mystery .numberLines}\nunknown\n```\n\n> ```\n> quoted\n> ```\n",
        )
        .expect("write source");
    let classes_for = |format: &str| {
        let output = Command::new(&pandoc)
            .arg(&source)
            .arg("--to")
            .arg(format)
            .arg("--lua-filter")
            .arg(&filter)
            .arg("--lua-filter")
            .arg(&probe)
            .output()
            .expect("run pandoc");
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    };

    let latex = classes_for("latex");
    for expected in [
        "fence=[text]",
        "indented=[text]",
        "idonly=[text]named",
        "labelled=[rust]",
        "unknown=[mystery numberLines]",
        "quoted=[text]",
    ] {
        assert!(latex.contains(expected), "{expected}: {latex}");
    }
    // The attach path reads the same filter's non-LaTeX output, where an
    // unlabelled block must stay unlabelled.
    let html = classes_for("html");
    for expected in ["fence=[]", "idonly=[]named", "labelled=[rust]"] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

fn section_latex(source_text: &str, numbered: bool, toc: bool) -> String {
    let pandoc = pandoc_command().unwrap_or_else(|| {
        panic!("skipping section numbering test: pandoc is required")
    });
    let id = std::sync::atomic::AtomicU64::fetch_add(
        {
            static COUNTER: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            &COUNTER
        },
        1,
        std::sync::atomic::Ordering::Relaxed,
    );
    let temp = TempDir::new(&format!("section-numbering-{id}"));
    let filter = temp.path.join("filter.lua");
    fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
    let source = temp.path.join("report.md");
    fs::write(&source, source_text).expect("write source");
    let mut cmd = Command::new(&pandoc);
    cmd.arg(&source).arg("--to=latex");
    if numbered {
        cmd.arg("--number-sections");
    }
    if toc {
        cmd.arg("-s").arg("--toc");
    }
    cmd.arg("--lua-filter").arg(&filter);
    let output = cmd.output().expect("run pandoc");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

const LONE_H1_SOURCE: &str = "# Report\n\n## Setup\n\n### Details\n\n## Results\n\n```\n# not a heading\n```\n";

#[test]
fn section_numbering_lone_atx_h1_moves_sections_up() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex(LONE_H1_SOURCE, true, false);
    assert!(latex.contains(r"\section*{Report}"), "{latex}");
    assert!(latex.contains(r"\label{report}"), "{latex}");
    assert!(
        !latex.contains(r"\addcontentsline{toc}{section}{Report}"),
        "lone H1 stays out of Contents: {latex}"
    );
    assert!(latex.contains(r"\section{Setup}"), "{latex}");
    assert!(latex.contains(r"\subsection{Details}"), "{latex}");
    assert!(latex.contains(r"\section{Results}"), "{latex}");
    assert!(!latex.contains(r"\subsection{Setup}"), "{latex}");
}

#[test]
fn section_numbering_lone_setext_h1_moves_sections_up() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex("Report\n======\n\n## Setup\n", true, false);
    assert!(latex.contains(r"\section*{Report}"), "{latex}");
    assert!(latex.contains(r"\section{Setup}"), "{latex}");
    assert!(!latex.contains(r"\subsection{Setup}"), "{latex}");
}

#[test]
fn section_numbering_lone_h1_with_only_h3_children() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex(
        "# Report\n\n### Deep one\n\n### Deep two\n",
        true,
        false,
    );
    assert!(latex.contains(r"\section*{Report}"), "{latex}");
    assert!(latex.contains(r"\section{Deep one}"), "{latex}");
    assert!(latex.contains(r"\section{Deep two}"), "{latex}");
}

#[test]
fn section_numbering_without_h1_numbers_from_shallowest() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex("## Setup\n\n### Details\n", true, false);
    assert!(latex.contains(r"\section{Setup}"), "{latex}");
    assert!(latex.contains(r"\subsection{Details}"), "{latex}");
}

#[test]
fn section_numbering_two_h1s_keeps_levels() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex("# One\n\n## Child\n\n# Two\n", true, false);
    assert!(latex.contains(r"\section{One}"), "{latex}");
    assert!(latex.contains(r"\subsection{Child}"), "{latex}");
    assert!(latex.contains(r"\section{Two}"), "{latex}");
    assert!(!latex.contains(r"\section*{"), "{latex}");
}

#[test]
fn section_numbering_gate_off_keeps_levels() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex(LONE_H1_SOURCE, false, false);
    assert!(latex.contains(r"\section{Report}"), "{latex}");
    assert!(latex.contains(r"\subsection{Setup}"), "{latex}");
    assert!(!latex.contains(r"\section*{Report}"), "{latex}");
}

#[test]
fn section_numbering_contents_kept_only_when_listed() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let with_sections = section_latex(LONE_H1_SOURCE, true, true);
    assert!(
        with_sections.contains(r"\tableofcontents"),
        "lone H1 with sections keeps Contents: {with_sections}"
    );
    let lone_only = section_latex("# Only\n", true, true);
    assert!(
        !lone_only.contains(r"\tableofcontents"),
        "lone-H1-only file skips Contents: {lone_only}"
    );
    let headingless = section_latex("Just text, no headings.\n", true, true);
    assert!(
        !headingless.contains(r"\tableofcontents"),
        "heading-less file skips Contents: {headingless}"
    );
}

#[test]
fn section_numbering_self_numbered_doc_prints_author_numbers_only() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex(
        "## 1. Summary\n\n## 2. Details\n\n### 2.1 Sub\n",
        true,
        false,
    );
    assert!(latex.contains(r"\section*{1. Summary}"), "{latex}");
    assert!(latex.contains(r"\section*{2. Details}"), "{latex}");
    assert!(latex.contains(r"\subsection*{2.1 Sub}"), "{latex}");
    assert!(!latex.contains(r"\section{1. Summary}"), "{latex}");
    assert!(!latex.contains(r"\section{2. Details}"), "{latex}");
    assert!(latex.contains(r"\label{summary}"), "{latex}");
    assert!(latex.contains(r"\label{details}"), "{latex}");
    assert!(latex.contains(r"\label{sub}"), "{latex}");
    let toc = section_latex("## 1. Summary\n\n## 2. Details\n", true, true);
    assert!(toc.contains(r"\tableofcontents"), "{toc}");
    assert!(
        toc.contains(r"\addcontentsline{toc}{section}{1. Summary}"),
        "{toc}"
    );
    assert!(
        toc.contains(r"\addcontentsline{toc}{section}{2. Details}"),
        "{toc}"
    );
}

#[test]
fn section_numbering_numbered_track_golden_prints_author_numbers_only() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let source =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
            "tests/fixtures/albums/tracks/chapter-what-numbered.golden.md",
        ))
        .expect("numbered track golden");
    let latex = section_latex(&source, true, true);
    assert!(
        latex.contains("Prompt language"),
        "generated section token appears: {latex}"
    );
    assert!(
        latex.contains("2.1") && latex.contains("Agent Control Flow"),
        "generated record token appears once: {latex}"
    );
    assert_eq!(
        latex.matches("Agent Control Flow").count(),
        2,
        "heading plus contents: {latex}"
    );
    assert!(
        latex.contains(r"\section*{1. Breadth and Depth}"),
        "own record prints its author token once: {latex}"
    );
    assert!(
        !latex.contains(r"\section{1. Breadth and Depth}"),
        "pandoc must not add a second number to the own record: {latex}"
    );
    assert!(
        latex.contains(r"\subsection*{Notes}"),
        "body heading stays unnumbered: {latex}"
    );
    assert!(
        !latex.contains(r"\subsection{Notes}")
            && !latex.contains(r"\section{Notes}"),
        "pandoc must not number body headings: {latex}"
    );
    assert!(
        !latex.contains("1. 1. "),
        "tokens must not be doubled: {latex}"
    );
    assert!(latex.contains(r"\tableofcontents"), "{latex}");
    assert!(
        latex.contains(r"\addcontentsline{toc}{section}{1."),
        "contents labels survive: {latex}"
    );
}

#[test]
fn section_numbering_bare_and_malformed_prefixes_keep_numbering() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    for source in [
        "## 1.\n\n## Ordinary\n",
        "## 1)\n\n## Ordinary\n",
        "## 2.3.. Topic\n\n## Ordinary\n",
        "## 2..3 Topic\n\n## Ordinary\n",
    ] {
        let latex = section_latex(source, true, false);
        assert!(latex.contains(r"\section{Ordinary}"), "{source}: {latex}");
        assert!(!latex.contains(r"\section*{Ordinary}"), "{source}: {latex}");
        assert!(!latex.contains(r"\section*{"), "{source}: {latex}");
    }
}

#[test]
fn section_numbering_valid_prefix_variants_print_author_numbers_only() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let source = "## 1. Evidence\n\n## 10) Risks\n\n## 2.3 Details\n\n## 2.3. Details\n\n## 2.3) Details\n";
    let latex = section_latex(source, true, false);
    assert!(latex.contains(r"\section*{1. Evidence}"), "{latex}");
    assert!(latex.contains(r"\section*{10) Risks}"), "{latex}");
    assert!(latex.contains(r"\section*{2.3 Details}"), "{latex}");
    assert!(latex.contains(r"\section*{2.3. Details}"), "{latex}");
    assert!(latex.contains(r"\section*{2.3) Details}"), "{latex}");
    assert!(!latex.contains(r"\section{1. Evidence}"), "{latex}");
    assert!(!latex.contains(r"\section{10) Risks}"), "{latex}");
    assert!(!latex.contains(r"\section{2.3 Details}"), "{latex}");
    assert!(latex.contains(r"\label{evidence}"), "{latex}");
    assert!(latex.contains(r"\label{risks}"), "{latex}");
    assert!(latex.contains(r"\label{details}"), "{latex}");
    assert!(latex.contains(r"\label{details-1}"), "{latex}");
    assert!(latex.contains(r"\label{details-2}"), "{latex}");
    let toc = section_latex(source, true, true);
    assert!(toc.contains(r"\tableofcontents"), "{toc}");
    assert!(
        toc.contains(r"\addcontentsline{toc}{section}{1. Evidence}"),
        "{toc}"
    );
    assert!(
        toc.contains(r"\addcontentsline{toc}{section}{10) Risks}"),
        "{toc}"
    );
    assert!(
        toc.contains(r"\addcontentsline{toc}{section}{2.3 Details}"),
        "{toc}"
    );
    assert!(
        toc.contains(r"\addcontentsline{toc}{section}{2.3. Details}"),
        "{toc}"
    );
    assert!(
        toc.contains(r"\addcontentsline{toc}{section}{2.3) Details}"),
        "{toc}"
    );
}

#[test]
fn section_numbering_lone_h1_and_unlisted_do_not_trigger_self_numbering() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let lone =
        section_latex("# 1. Report\n\n## Setup\n\n## Results\n", true, false);
    assert!(lone.contains(r"\section*{1. Report}"), "{lone}");
    assert!(lone.contains(r"\label{report}"), "{lone}");
    assert!(lone.contains(r"\section{Setup}"), "{lone}");
    assert!(lone.contains(r"\section{Results}"), "{lone}");
    assert!(!lone.contains(r"\section*{Setup}"), "{lone}");
    assert!(!lone.contains(r"\section*{Results}"), "{lone}");
    let lone_toc =
        section_latex("# 1. Report\n\n## Setup\n\n## Results\n", true, true);
    assert!(lone_toc.contains(r"\tableofcontents"), "{lone_toc}");
    assert!(
        !lone_toc.contains(r"\addcontentsline{toc}{section}{1. Report}"),
        "lone H1 stays out of Contents: {lone_toc}"
    );

    let unlisted =
        section_latex("## 1. Numbered {.unlisted}\n\n## Plain\n", true, false);
    assert!(unlisted.contains(r"\section{1. Numbered}"), "{unlisted}");
    assert!(unlisted.contains(r"\section{Plain}"), "{unlisted}");
    assert!(unlisted.contains(r"\label{numbered}"), "{unlisted}");
    assert!(unlisted.contains(r"\label{plain}"), "{unlisted}");
    assert!(!unlisted.contains(r"\section*{"), "{unlisted}");
    let unlisted_toc =
        section_latex("## 1. Numbered {.unlisted}\n\n## Plain\n", true, true);
    assert!(unlisted_toc.contains(r"\tableofcontents"), "{unlisted_toc}");
}

#[test]
fn section_numbering_mixed_doc_unnumbered_when_any_heading_numbered() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex("## 1. Numbered\n\n## Plain\n", true, false);
    assert!(latex.contains(r"\section*{1. Numbered}"), "{latex}");
    assert!(latex.contains(r"\section*{Plain}"), "{latex}");
    assert!(!latex.contains(r"\section{1. Numbered}"), "{latex}");
    assert!(!latex.contains(r"\section{Plain}"), "{latex}");
}

#[test]
fn section_numbering_year_led_heading_keeps_numbering() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex("## 2026 roadmap\n\n## Plans\n", true, false);
    assert!(latex.contains(r"\section{2026 roadmap}"), "{latex}");
    assert!(latex.contains(r"\section{Plans}"), "{latex}");
    assert!(!latex.contains(r"\section*{"), "{latex}");
}

#[test]
fn section_numbering_lone_h1_with_numbered_h2s_lists_author_numbers() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex(
        "# Report\n\n## 1. Summary\n\n## 2. Details\n",
        true,
        false,
    );
    assert!(latex.contains(r"\section*{Report}"), "{latex}");
    assert!(latex.contains(r"\section*{1. Summary}"), "{latex}");
    assert!(latex.contains(r"\section*{2. Details}"), "{latex}");
    assert!(!latex.contains(r"\section{1. Summary}"), "{latex}");
    let toc = section_latex(
        "# Report\n\n## 1. Summary\n\n## 2. Details\n",
        true,
        true,
    );
    assert!(toc.contains(r"\tableofcontents"), "{toc}");
    assert!(
        toc.contains(r"\addcontentsline{toc}{section}{1. Summary}"),
        "{toc}"
    );
    assert!(
        toc.contains(r"\addcontentsline{toc}{section}{2. Details}"),
        "{toc}"
    );
    assert!(
        !toc.contains(r"\addcontentsline{toc}{section}{Report}"),
        "lone H1 stays out of Contents: {toc}"
    );
}

#[test]
fn section_numbering_no_manual_numbers_unchanged() {
    let Some(_) = pandoc_command() else {
        eprintln!("skipping section numbering test: pandoc is required");
        return;
    };
    let latex = section_latex("## Alpha\n\n### Beta\n", true, false);
    assert!(latex.contains(r"\section{Alpha}"), "{latex}");
    assert!(latex.contains(r"\subsection{Beta}"), "{latex}");
    assert!(!latex.contains(r"\section*{"), "{latex}");
}

#[test]
fn section_numbering_xelatex_render_numbers_from_top_level() {
    if skip_pandoc_xelatex("section numbering pdf") {
        return;
    }
    let temp = TempDir::new("section-numbering-pdf");
    let source = temp.path.join("report.md");
    fs::write(&source, LONE_H1_SOURCE).expect("write source");
    let target = temp.path.join("xlib/chat/report.pdf");
    fs::create_dir_all(target.parent().expect("target parent"))
        .expect("create output directory");
    let plan = CreatePlan {
        source: source.display().to_string(),
        source_kind: "markdown",
        target: target.clone(),
        sidecar: target.with_extension("md"),
        workflow: TargetWorkflow::Intake {
            library_destination: temp.path.join("lib/chat/report.pdf"),
        },
        stem: "report".to_string(),
        ref_type: "chat".to_string(),
        renamed_from: None,
        replaces_queued: false,
        title: "Report".to_string(),
        title_source: "markdown",
        author: None,
        published: None,
        summary: None,
        producer: None,
        pdf_agent_credit: false,
        source_url: None,
        source_note: None,
        source_markdown: Some(LONE_H1_SOURCE.to_string()),
        captured: None,
        hidden_notes: None,
        id: None,
        marker: compose_marker("ready", "obsidian_ref", "Report", None, &[])
            .expect("compose marker"),
        audio: None,
        page_count_hint: None,
    };
    let render_path = render_temp_path(&target).expect("render path");
    let filters = filters_with_optional_diagrams(&temp.path, None);
    let pandoc = pandoc_command().expect("pandoc checked above");
    render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
        .expect("render section numbering PDF");
    let document =
        lopdf::Document::load(&render_path).expect("load rendered PDF");
    assert_eq!(
        outline_titles(&document),
        vec!["Setup", "Details", "Results"],
        "title bookmark stays out of the outline"
    );
    let text = pdf_haystack(&render_path);
    let normalized: Vec<String> = text
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    let has_prefix = |prefix: &str| {
        normalized.iter().any(|line| {
            line.strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        })
    };
    assert!(has_prefix("1 Setup"), "Setup numbers 1: {text}");
    assert!(has_prefix("1.1 Details"), "Details numbers 1.1: {text}");
    assert!(has_prefix("2 Results"), "Results numbers 2: {text}");
    assert!(
        !normalized.iter().any(|line| line.contains("0.1")),
        "no zero-based numbers: {text}"
    );
    assert!(
        !has_prefix("1 Report"),
        "title heading prints unnumbered: {text}"
    );
}

#[test]
fn listen_filter_renders_card_and_encoded_play_link() {
    let Some(pandoc) = pandoc_command() else {
        eprintln!("skipping listen filter test: pandoc is required");
        return;
    };
    let temp = TempDir::new("listen-card");
    let filter = temp.path.join("listen-card.lua");
    fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
    let source = temp.path.join("report.md");
    fs::write(
            &source,
            "<div class=\"listen\">\n\n♫ **Brief audio edition** · 4 min · 3 chapters · [Narration script](report_narration.md)\n\n</div>\n",
        )
        .expect("write source");

    let output = Command::new(&pandoc)
            .arg(&source)
            .arg("--to=latex")
            .arg("--lua-filter")
            .arg(&filter)
            .arg("--metadata")
            .arg("bob-listen-uri=obsidian://open?vault=Research%20Notes&file=lib%2Fchat%2Freport.mp3")
            .output()
            .expect("run pandoc");
    assert!(output.status.success(), "{output:?}");
    let latex = String::from_utf8_lossy(&output.stdout);
    assert!(latex.contains(r"\BobListenCard{"), "{latex}");
    assert!(latex.contains(r"\BobListenPlay{}"), "{latex}");
    // Pandoc 3.1.3 escapes the `&` in the `\href` target as `\&`;
    // Pandoc 3.1.11.1 emits a bare `&`. Both compile to the same PDF
    // link target (hyperref accepts both), so accept either form here
    // while still pinning the percent-encoded URI segments below.
    assert!(
            latex.contains(
                r"obsidian://open?vault=Research\%20Notes\&file=lib\%2Fchat\%2Freport.mp3"
            ) || latex.contains(
                r"obsidian://open?vault=Research\%20Notes&file=lib\%2Fchat\%2Freport.mp3"
            ),
            "{latex}"
        );
    assert!(latex.contains(r"Research\%20Notes"), "{latex}");
    assert!(latex.contains(r"lib\%2Fchat\%2Freport.mp3"), "{latex}");
    assert!(!latex.contains("report_narration.md"), "{latex}");
    assert!(!latex.contains("♫"), "{latex}");
}

#[test]
fn listen_filter_keeps_glyph_without_bound_audio() {
    let Some(pandoc) = pandoc_command() else {
        eprintln!("skipping listen filter test: pandoc is required");
        return;
    };
    let temp = TempDir::new("listen-card-unbound");
    let filter = temp.path.join("listen-card.lua");
    fs::write(&filter, PANDOC_CODE_BREAK_FILTER).expect("write filter");
    let source = temp.path.join("report.md");
    fs::write(
            &source,
            "<div class=\"listen\">\n\n♫ **Brief audio edition** · 4 min · 3 chapters · [Narration script](report_narration.md)\n\n</div>\n",
        )
        .expect("write source");

    let output = Command::new(&pandoc)
        .arg(&source)
        .arg("--to=latex")
        .arg("--lua-filter")
        .arg(&filter)
        .output()
        .expect("run pandoc");
    assert!(output.status.success(), "{output:?}");
    let latex = String::from_utf8_lossy(&output.stdout);
    assert!(latex.contains(r"\BobListenCard{"), "{latex}");
    assert!(latex.contains("♫"), "{latex}");
    assert!(!latex.contains("\\href"), "{latex}");
    assert!(!latex.contains("report_narration.md"), "{latex}");
}

#[test]
fn audio_path_components_are_percent_encoded() {
    use super::super::note_snapshot::percent_encode;
    assert_eq!(percent_encode("Research Notes"), "Research%20Notes");
    assert_eq!(
        percent_encode("lib/chat/hello+world.mp3"),
        "lib%2Fchat%2Fhello%2Bworld.mp3"
    );
}

#[test]
fn audio_link_template_precedence_is_env_then_config_then_default() {
    use super::super::note_snapshot::resolve_uri_template;
    let resolve = |env: Option<&OsStr>, configured: Option<&str>| {
        resolve_uri_template(env, configured, DEFAULT_AUDIO_LINK_TEMPLATE)
    };
    assert_eq!(
        resolve(
            Some(OsStr::new("custom:{vault}:{path}")),
            Some("configured"),
        ),
        "custom:{vault}:{path}"
    );
    assert_eq!(resolve(None, Some("configured")), "configured");
    assert_eq!(resolve(None, None), DEFAULT_AUDIO_LINK_TEMPLATE);
    assert_eq!(resolve(Some(OsStr::new("")), None), "");
}

#[test]
fn listen_card_xelatex_render_uses_only_existing_packages() {
    if pandoc_command().is_none()
        || Command::new("xelatex").arg("--version").output().is_err()
    {
        eprintln!(
            "skipping listen card PDF test: pandoc and xelatex are required"
        );
        return;
    }
    let temp = TempDir::new("listen-card-pdf");
    let source = temp.path.join("report.md");
    fs::write(
            &source,
            "# Report\n\n<div class=\"listen\">\n\n♫ **Brief audio edition** · 1 min · 1 chapter\n\n</div>\n",
        )
        .expect("write source");
    let target = temp.path.join("xlib/chat/report.pdf");
    fs::create_dir_all(target.parent().expect("target parent"))
        .expect("create output directory");
    let plan = CreatePlan {
        source: source.display().to_string(),
        source_kind: "markdown",
        target: target.clone(),
        sidecar: target.with_extension("md"),
        workflow: TargetWorkflow::Intake {
            library_destination: temp.path.join("lib/chat/report.pdf"),
        },
        stem: "report".to_string(),
        ref_type: "chat".to_string(),
        renamed_from: None,
        replaces_queued: false,
        title: "Report".to_string(),
        title_source: "markdown",
        author: None,
        published: None,
        summary: None,
        producer: None,
        pdf_agent_credit: false,
        source_url: None,
        source_note: None,
        source_markdown: Some("# Report".to_string()),
        captured: None,
        hidden_notes: None,
        id: None,
        marker: compose_marker("ready", "obsidian_ref", "Report", None, &[])
            .expect("compose marker"),
        audio: None,
        page_count_hint: None,
    };
    let render_path = render_temp_path(&target).expect("render path");
    let filter_path = temp.path.join("listen-card.lua");
    fs::write(&filter_path, PANDOC_CODE_BREAK_FILTER).expect("write filter");
    let return_filter_path = temp.path.join("return-links.lua");
    fs::write(&return_filter_path, super::super::return_links::FILTER)
        .expect("write return-link filter");
    let (layout_default, prose_words) = default_table_settings();
    let mut filters =
        write_render_filters(&temp.path, &layout_default, prose_words)
            .expect("write catalog render filters");
    filters.code_break = filter_path;
    filters.return_links = return_filter_path;
    let pandoc = pandoc_command().expect("pandoc checked above");
    render_temp_pdf(
        &pandoc,
        &plan,
        &render_path,
        &filters,
        Some("obsidian://open?vault=bob&file=lib%2Fchat%2Freport.mp3"),
    )
    .expect("render listen card PDF");
    let page_count = stamp_and_install(
        &render_path,
        &plan.target,
        &plan.marker,
        &PdfInfo::default(),
    )
    .expect("install listen card PDF");

    assert!(page_count > 0);
    let document = lopdf::Document::load(&target).expect("load rendered PDF");
    let uri_objects = document
        .objects
        .values()
        .filter(|object| {
            let debug = format!("{object:?}");
            debug.contains("URI") || debug.contains("obsidian")
        })
        .collect::<Vec<_>>();
    let has_play_uri = uri_objects.iter().any(|object| {
        format!("{object:?}").contains(
            "(obsidian://open?vault=bob&file=lib%2Fchat%2Freport.mp3)",
        )
    });
    assert!(
        has_play_uri,
        "rendered PDF should contain the Obsidian Play URI: {uri_objects:#?}"
    );
}

/// Modifier-letter tag glyphs from the return-link filter's `MOD` table,
/// plus the pill arrow. Used to prove outlines stay clean and to parse
/// pill rows out of `pdftotext` output.
const RETURN_TAG_GLYPHS: &str = "ᵃᵇᶜᵈᵉᶠᵍʰⁱʲᵏᵐⁿᵖʳˢᵗᵘᵛʷˣʸᶻ";
const RETURN_GLYPH_LETTERS: [(char, char); 23] = [
    ('ᵃ', 'a'),
    ('ᵇ', 'b'),
    ('ᶜ', 'c'),
    ('ᵈ', 'd'),
    ('ᵉ', 'e'),
    ('ᶠ', 'f'),
    ('ᵍ', 'g'),
    ('ʰ', 'h'),
    ('ⁱ', 'i'),
    ('ʲ', 'j'),
    ('ᵏ', 'k'),
    ('ᵐ', 'm'),
    ('ⁿ', 'n'),
    ('ᵖ', 'p'),
    ('ʳ', 'r'),
    ('ˢ', 's'),
    ('ᵗ', 't'),
    ('ᵘ', 'u'),
    ('ᵛ', 'v'),
    ('ʷ', 'w'),
    ('ˣ', 'x'),
    ('ʸ', 'y'),
    ('ᶻ', 'z'),
];
const RETURN_ALPHABET: &str = "abcdefghijkmnprstuvwxyz";

/// Inverse of the filter's bijective base-23 `letters`: tag glyphs back
/// to the 1-based link number.
fn return_tag_number(tag: &str) -> Option<u32> {
    let mut number = 0u32;
    let mut length = 0;
    for glyph in tag.chars() {
        let (_, letter) = RETURN_GLYPH_LETTERS
            .iter()
            .find(|(glyph_value, _)| *glyph_value == glyph)?;
        let position = RETURN_ALPHABET.find(*letter)? as u32;
        number = number * 23 + position + 1;
        length += 1;
    }
    (length > 0).then_some(number)
}

fn resolve_pdf_object(
    document: &lopdf::Document,
    object: &lopdf::Object,
) -> Option<lopdf::Object> {
    match object {
        lopdf::Object::Reference(id) => document.get_object(*id).ok().cloned(),
        other => Some(other.clone()),
    }
}

fn pdf_dictionary(
    document: &lopdf::Document,
    object: &lopdf::Object,
) -> Option<lopdf::Dictionary> {
    match resolve_pdf_object(document, object)? {
        lopdf::Object::Dictionary(dictionary) => Some(dictionary),
        _ => None,
    }
}

/// Named destinations mapped to 1-based page numbers.
fn named_dest_pages(
    document: &lopdf::Document,
) -> std::collections::BTreeMap<String, u32> {
    super::super::pdf_dests::named_dest_pages(document)
}

/// Every GoTo link destination name in the document.
fn goto_dest_names(document: &lopdf::Document) -> Vec<String> {
    let mut out = Vec::new();
    for (_, page_id) in document.get_pages() {
        let Ok(page) = document.get_dictionary(page_id) else {
            continue;
        };
        let Some(lopdf::Object::Array(annots)) = page
            .get(b"Annots")
            .ok()
            .and_then(|object| resolve_pdf_object(document, object))
        else {
            continue;
        };
        for annot in &annots {
            let Some(dictionary) = pdf_dictionary(document, annot) else {
                continue;
            };
            let is_link = matches!(
                dictionary.get(b"Subtype"),
                Ok(lopdf::Object::Name(name)) if name == b"Link"
            );
            if !is_link {
                continue;
            }
            let dest = dictionary
                .get(b"A")
                .ok()
                .and_then(|action| pdf_dictionary(document, action))
                .and_then(|action| action.get(b"D").ok().cloned())
                .or_else(|| dictionary.get(b"Dest").ok().cloned());
            if let Some(dest) = dest
                && let Some(lopdf::Object::String(bytes, _)) =
                    resolve_pdf_object(document, &dest)
            {
                out.push(String::from_utf8_lossy(&bytes).into_owned());
            }
        }
    }
    out
}

/// Every outline (bookmark) title in reading order.
fn outline_titles(document: &lopdf::Document) -> Vec<String> {
    let mut titles = Vec::new();
    fn walk(
        document: &lopdf::Document,
        dictionary: &lopdf::Dictionary,
        titles: &mut Vec<String>,
    ) {
        let mut next = dictionary
            .get(b"First")
            .ok()
            .and_then(|object| object.as_reference().ok());
        while let Some(id) = next {
            let Ok(lopdf::Object::Dictionary(item)) = document.get_object(id)
            else {
                break;
            };
            if let Ok(title) = item.get(b"Title")
                && let Ok(text) = lopdf::decode_text_string(title)
            {
                titles.push(text);
            }
            walk(document, item, titles);
            next = item
                .get(b"Next")
                .ok()
                .and_then(|object| object.as_reference().ok());
        }
    }
    if let Ok(catalog) = document.catalog()
        && let Some(outlines) = catalog
            .get(b"Outlines")
            .ok()
            .and_then(|object| pdf_dictionary(document, object))
    {
        walk(document, &outlines, &mut titles);
    }
    titles
}

/// `(printed page, tag glyphs)` for every `↩ p. N<tag>` pill on the page.
fn page_pills(text: &str) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(position) = rest.find('↩') {
        let after = &rest[position + '↩'.len_utf8()..];
        rest = after;
        let mut tail = after.trim_start();
        if let Some(stripped) = tail.strip_prefix("p.") {
            tail = stripped.trim_start();
            let digits: String = tail
                .chars()
                .take_while(|char| char.is_ascii_digit())
                .collect();
            if !digits.is_empty() {
                tail = tail[digits.len()..].trim_start();
                let tags: String = tail
                    .chars()
                    .take_while(|char| RETURN_TAG_GLYPHS.contains(*char))
                    .collect();
                if !tags.is_empty()
                    && let Ok(page) = digits.parse()
                {
                    out.push((page, tags));
                }
            }
        }
    }
    out
}

#[test]
fn return_link_xelatex_render_pairs_pills_with_destinations() {
    if pandoc_command().is_none()
        || Command::new("xelatex").arg("--version").output().is_err()
    {
        eprintln!(
            "skipping return-link PDF test: pandoc and xelatex are required"
        );
        return;
    }
    let temp = TempDir::new("return-links-pdf");
    let mut source = "# Return Link Exercise\n\nA [solo link](#solo) opens the exercise and a [near-bottom link](#nearbottom) targets the landing.\n\n## Solo\n\nOne inbound link lands here.\n\n## Single\n\nThe [only link](#single) points here.\n\n## Lonely\n\nNobody links here.\n\n## Crowd\n\n".to_string();
    source.push_str(
        &["A", "B", "C", "D", "E", "F", "G", "H"]
            .iter()
            .map(|name| format!("[Fan {name}](#crowd)"))
            .collect::<Vec<_>>()
            .join(" "),
    );
    source.push_str("\n\n## Wrap\n\n");
    source.push_str(
        &(1..=21)
            .map(|number| format!("[r{number}](#wrap)"))
            .collect::<Vec<_>>()
            .join(" "),
    );
    source.push_str("\n\n#### Deep dive {#deep}\n\nA [deep link](#deep) plus [this is a deliberately long link label that should wrap across more than one typeset line](#deep).\n\n::: {#mydiv}\n\nDiv target body.\n\n:::\n\nA [div link](#mydiv).\n\nA [span link](#myspan) plus [target words]{#myspan} inline.\n");
    for number in 0..30 {
        source.push_str(&format!(
                "\nFiller paragraph {number} pads the exercise so return pills span several pages and page labels vary.\n"
            ));
    }
    source.push_str("\n## Near bottom landing {#nearbottom}\n\n| cell one | cell two |\n|----------|----------|\n| r1c1 | r1c2 |\n| r2c1 | r2c2 |\n");
    let source_path = temp.path.join("exercise.md");
    fs::write(&source_path, &source).expect("write source");
    let target = temp.path.join("xlib/chat/exercise.pdf");
    fs::create_dir_all(target.parent().expect("target parent"))
        .expect("create output directory");
    let plan = CreatePlan {
        source: source_path.display().to_string(),
        source_kind: "markdown",
        target: target.clone(),
        sidecar: target.with_extension("md"),
        workflow: TargetWorkflow::Intake {
            library_destination: temp.path.join("lib/chat/exercise.pdf"),
        },
        stem: "exercise".to_string(),
        ref_type: "chat".to_string(),
        renamed_from: None,
        replaces_queued: false,
        title: "Return Link Exercise".to_string(),
        title_source: "markdown",
        author: None,
        published: None,
        summary: None,
        producer: None,
        pdf_agent_credit: false,
        source_url: None,
        source_note: None,
        source_markdown: Some(source.clone()),
        captured: None,
        hidden_notes: None,
        id: None,
        marker: compose_marker(
            "ready",
            "obsidian_ref",
            "Return Link Exercise",
            None,
            &[],
        )
        .expect("compose marker"),
        audio: None,
        page_count_hint: None,
    };
    let render_path = render_temp_path(&target).expect("render path");
    let code_break_path = temp.path.join("filter.lua");
    fs::write(&code_break_path, PANDOC_CODE_BREAK_FILTER)
        .expect("write filter");
    let return_filter_path = temp.path.join("return-links.lua");
    fs::write(&return_filter_path, super::super::return_links::FILTER)
        .expect("write return-link filter");
    let (layout_default, prose_words) = default_table_settings();
    let mut filters =
        write_render_filters(&temp.path, &layout_default, prose_words)
            .expect("write catalog render filters");
    filters.code_break = code_break_path;
    filters.return_links = return_filter_path;
    let pandoc = pandoc_command().expect("pandoc checked above");
    let outcome = render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
        .expect("render return-link PDF");
    let super::super::return_links::ReportOutcome::Report(report) =
        &outcome.return_links
    else {
        panic!("render must write a return-link report: {outcome:?}");
    };
    assert_eq!(report.paired, 36);
    assert_eq!(report.targets, 8);
    assert_eq!(report.prefix, "bob:ret:");
    let page_count = stamp_and_install(
        &render_path,
        &plan.target,
        &plan.marker,
        &PdfInfo::default(),
    )
    .expect("install return-link PDF");
    assert!(page_count > 1, "fixture must span pages");

    let document = lopdf::Document::load(&target).expect("load rendered PDF");
    let dests = named_dest_pages(&document);
    let prefixed = dests
        .keys()
        .filter(|name| name.starts_with(&report.prefix))
        .count();
    assert_eq!(
        prefixed, report.paired as usize,
        "one named destination per tagged link"
    );
    for name in goto_dest_names(&document) {
        if let Some(target) = name.strip_prefix(&report.prefix) {
            assert!(
                dests.contains_key(&name),
                "return link {target} resolves to a named destination"
            );
        }
    }
    let titles = outline_titles(&document);
    assert!(
        !titles.is_empty(),
        "rendered PDF must carry outline bookmarks"
    );
    for title in &titles {
        assert!(
            !title.contains('↩')
                && !title.chars().any(|char| RETURN_TAG_GLYPHS.contains(char)),
            "outline title stays clean: {title}"
        );
    }

    if Command::new("pdftotext").arg("-v").output().is_err() {
        eprintln!("skipping return-link page checks: pdftotext is required");
        return;
    }
    let mut pill_count = 0;
    let mut heading_page = 0;
    let mut cell_page = 0;
    for page in 1..=page_count {
        let output = Command::new("pdftotext")
            .arg("-layout")
            .arg("-f")
            .arg(page.to_string())
            .arg("-l")
            .arg(page.to_string())
            .arg(&target)
            .arg("-")
            .output()
            .expect("run pdftotext");
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        for (printed, tag) in page_pills(&text) {
            let number = return_tag_number(&tag)
                .expect("pill tag decodes to a link number");
            let anchor = format!("{}{number}", report.prefix);
            assert_eq!(
                dests.get(&anchor),
                Some(&printed),
                "pill {tag} prints the page its destination sits on"
            );
            pill_count += 1;
        }
        if text.contains("Near bottom landing") {
            heading_page = page;
        }
        if text.contains("cell one") {
            cell_page = page;
        }
    }
    assert_eq!(
        pill_count, report.paired as usize,
        "every pill is accounted for"
    );
    assert_ne!(heading_page, 0, "heading text must render");
    assert_eq!(
        heading_page, cell_page,
        "near-bottom heading stays with its table"
    );
}

#[test]
fn generic_diagram_text_box_matches_letter_minus_085in_margins() {
    assert!((GENERIC_DIAGRAM_TEXT_WIDTH_PT - 489.6).abs() < 1e-9);
    assert!((GENERIC_DIAGRAM_TEXT_HEIGHT_PT - 669.6).abs() < 1e-9);
}

fn skip_pandoc_xelatex(test_name: &str) -> bool {
    if pandoc_command().is_none()
        || Command::new("xelatex").arg("--version").output().is_err()
        || Command::new("pdftotext").arg("-v").output().is_err()
    {
        eprintln!(
            "skipping {test_name}: pandoc/xelatex/pdftotext are required"
        );
        return true;
    }
    false
}

#[cfg(unix)]
fn pandoc_without_rsvg_convert(temp: &TempDir, pandoc: &OsStr) -> PathBuf {
    use std::os::unix::fs::symlink;

    let bin = temp.path.join("path-without-rsvg-convert");
    fs::create_dir_all(&bin).expect("create isolated PATH");
    let original = env::var_os("PATH").unwrap_or_default();
    for directory in env::split_paths(&original) {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name == "rsvg-convert" {
                continue;
            }
            let destination = bin.join(&name);
            if destination.exists()
                || fs::symlink_metadata(&destination).is_ok()
            {
                continue;
            }
            let _ = symlink(entry.path(), destination);
        }
    }
    let path = env::join_paths([&bin]).expect("join isolated PATH");
    let hidden = Command::new("sh")
        .env("PATH", &path)
        .args(["-c", "command -v rsvg-convert >/dev/null 2>&1"])
        .status()
        .expect("check isolated PATH");
    assert!(!hidden.success(), "rsvg-convert must not be on test PATH");

    let wrapper = temp.path.join("pandoc-without-rsvg-convert");
    let quote = |value: &str| format!("'{}'", value.replace('\'', "'\\''"));
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\nexport PATH={}\nexec {} \"$@\"\n",
            quote(&path.to_string_lossy()),
            quote(&pandoc.to_string_lossy())
        ),
    );
    wrapper
}

const MERMAID_FLOW: &str = "flowchart LR\n  A --> B\n";

fn mermaid_markdown() -> String {
    format!("# Diagrams\n\n``` {{#fig-flow .mermaid}}\n{MERMAID_FLOW}```\n")
}

fn mermaid_plan(temp: &TempDir, source: &Path) -> CreatePlan {
    let target = temp.path.join("xlib/chat/diagrams.pdf");
    fs::create_dir_all(target.parent().expect("target parent"))
        .expect("create output directory");
    CreatePlan {
        source: source.display().to_string(),
        source_kind: "markdown",
        target: target.clone(),
        sidecar: target.with_extension("md"),
        workflow: TargetWorkflow::Intake {
            library_destination: temp.path.join("lib/chat/diagrams.pdf"),
        },
        stem: "diagrams".to_string(),
        ref_type: "chat".to_string(),
        renamed_from: None,
        replaces_queued: false,
        title: "Diagrams".to_string(),
        title_source: "markdown",
        author: None,
        published: None,
        summary: None,
        producer: None,
        pdf_agent_credit: false,
        source_url: None,
        source_note: None,
        source_markdown: Some(mermaid_markdown()),
        captured: None,
        hidden_notes: None,
        id: None,
        marker: compose_marker("ready", "obsidian_ref", "Diagrams", None, &[])
            .expect("compose marker"),
        audio: None,
        page_count_hint: None,
    }
}

fn filters_with_optional_diagrams(
    dir: &Path,
    diagrams: Option<super::super::diagrams::DiagramFilter>,
) -> RenderFilters {
    let (layout_default, prose_words) = default_table_settings();
    let mut filters = write_render_filters(dir, &layout_default, prose_words)
        .expect("write filters");
    filters.diagrams = diagrams;
    filters
}

fn render_agent_pdf(
    temp: &TempDir,
    label: &str,
    markdown: &str,
    title: &str,
    producer: Option<crate::native::agent_producer::AgentProducer>,
    credit_enabled: bool,
) -> (PathBuf, RenderReports) {
    let source = temp.path.join(format!("{label}.md"));
    fs::write(&source, markdown).expect("write Markdown source");
    let mut plan = mermaid_plan(temp, &source);
    plan.title = title.to_string();
    plan.source_markdown = Some(markdown.to_string());
    plan.producer = producer;
    plan.pdf_agent_credit = credit_enabled;
    let work = temp.path.join(format!("{label}-work"));
    fs::create_dir_all(&work).expect("create filter workdir");
    let filters = filters_with_optional_diagrams(&work, None);
    let pdf = temp.path.join(format!("{label}.pdf"));
    let pandoc = pandoc_command().expect("pandoc available");
    let reports = render_temp_pdf_from(
        &pandoc,
        &plan,
        &pdf,
        &filters,
        None,
        Some(&source),
        Some(&temp.path),
    )
    .expect("render agent-credit fixture");
    assert_eq!(fs::read(&source).expect("read source"), markdown.as_bytes());
    (pdf, reports)
}

fn agent_credit_annotation(pdf: &Path) -> Option<(u32, String, [f64; 4])> {
    let document = lopdf::Document::load(pdf).expect("load agent-credit PDF");
    for (page, page_id) in document.get_pages() {
        let Ok(page_dictionary) = document.get_dictionary(page_id) else {
            continue;
        };
        let Some(lopdf::Object::Array(annotations)) = page_dictionary
            .get(b"Annots")
            .ok()
            .and_then(|value| resolve_pdf_object(&document, value))
        else {
            continue;
        };
        for annotation in annotations {
            let Some(dictionary) = pdf_dictionary(&document, &annotation)
            else {
                continue;
            };
            let is_credit = dictionary
                    .get(b"NM")
                    .ok()
                    .and_then(|value| resolve_pdf_object(&document, value))
                    .is_some_and(|value| {
                        matches!(value, lopdf::Object::String(bytes, _) if bytes == b"BobAgentCredit")
                    });
            if !is_credit {
                continue;
            }
            let uri = dictionary
                .get(b"A")
                .ok()
                .and_then(|value| pdf_dictionary(&document, value))
                .and_then(|action| action.get(b"URI").ok().cloned())
                .and_then(|value| resolve_pdf_object(&document, &value))
                .and_then(|value| match value {
                    lopdf::Object::String(bytes, _) => {
                        String::from_utf8(bytes).ok()
                    }
                    _ => None,
                })?;
            let rect = dictionary
                .get(b"Rect")
                .ok()
                .and_then(|value| resolve_pdf_object(&document, value))
                .and_then(|value| match value {
                    lopdf::Object::Array(values) if values.len() == 4 => {
                        Some(values)
                    }
                    _ => None,
                })?;
            let values: Vec<f64> = rect
                .iter()
                .map(|value| match value {
                    lopdf::Object::Integer(value) => Some(*value as f64),
                    lopdf::Object::Real(value) => Some(f64::from(*value)),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            return Some((
                page,
                uri,
                [values[0], values[1], values[2], values[3]],
            ));
        }
    }
    None
}

fn pdf_haystack(path: &Path) -> String {
    // Callers gate on `skip_pandoc_xelatex`, which requires pdftotext.
    // There is no raw-bytes fallback: searching compressed PDF bytes for
    // visible text is not a valid extraction and lets negative assertions
    // pass falsely.
    let output = Command::new("pdftotext")
        .arg("-layout")
        .arg(path)
        .arg("-")
        .output()
        .expect("pdftotext is required for PDF text assertions");
    assert!(
        output.status.success(),
        "pdftotext failed on {}: {output:?}",
        path.display()
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn collected_flow_id(pandoc: &OsStr, source: &Path, workdir: &Path) -> String {
    let blocks = super::super::diagrams::collect(
        pandoc,
        source,
        super::super::diagrams::DiagramReader::Inferred,
        workdir,
    )
    .expect("collect");
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    blocks[0].id.clone()
}

#[test]
fn diagrams_swap_pdf_replaces_source_without_figure_caption() {
    if skip_pandoc_xelatex("diagrams swap pdf") {
        return;
    }
    let temp = TempDir::new("diagrams-swap-pdf");
    let source = temp.path.join("doc.md");
    fs::write(&source, mermaid_markdown()).expect("write source");
    let pandoc = pandoc_command().expect("pandoc checked above");
    let id = collected_flow_id(&pandoc, &source, &temp.path.join("collect"));
    let pdf = temp.path.join("fig.pdf");
    super::super::diagrams::write_one_page_pdf(&pdf);
    let results_path = temp.path.join("results.json");
    let mut diagrams = std::collections::BTreeMap::new();
    diagrams.insert(
        id,
        super::super::diagrams::DiagramOutcome::Pdf {
            pdf: pdf.display().to_string(),
        },
    );
    super::super::diagrams::write_results(
        &results_path,
        &super::super::diagrams::DiagramResults {
            diagrams,
            fallback_error: None,
        },
    )
    .expect("write results");
    let swap = temp.path.join("diagrams.lua");
    fs::write(&swap, super::super::diagrams::SWAP_FILTER).expect("write swap");
    let plan = mermaid_plan(&temp, &source);
    let render_path = render_temp_path(&plan.target).expect("render path");
    let filters = filters_with_optional_diagrams(
        &temp.path,
        Some(super::super::diagrams::DiagramFilter {
            filter: swap,
            results: results_path,
        }),
    );
    let reports = render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
        .expect("render swapped PDF");
    let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
        &reports.code_catalog
    else {
        panic!("swapped render should preserve its catalog: {reports:?}");
    };
    assert_eq!(catalog.blocks.len(), 1);
    assert_eq!(catalog.blocks[0].kind, "mermaid");
    assert_eq!(catalog.blocks[0].text, MERMAID_FLOW.trim_end());
    assert!(catalog.blocks[0].page.is_some());
    let text = pdf_haystack(&render_path);
    assert!(!text.contains("flowchart LR"), "source gone: {text}");
    assert!(!text.contains("Figure 1"), "no implicit caption: {text}");
}

#[test]
fn diagrams_swap_pdf_error_keeps_note_and_source() {
    if skip_pandoc_xelatex("diagrams swap error pdf") {
        return;
    }
    let temp = TempDir::new("diagrams-swap-error-pdf");
    let source = temp.path.join("doc.md");
    fs::write(&source, mermaid_markdown()).expect("write source");
    let pandoc = pandoc_command().expect("pandoc checked above");
    let id = collected_flow_id(&pandoc, &source, &temp.path.join("collect"));
    let results_path = temp.path.join("results.json");
    let mut diagrams = std::collections::BTreeMap::new();
    diagrams.insert(
        id,
        super::super::diagrams::DiagramOutcome::Error {
            error: "Parse error on line 4: bad".to_string(),
        },
    );
    super::super::diagrams::write_results(
        &results_path,
        &super::super::diagrams::DiagramResults {
            diagrams,
            fallback_error: None,
        },
    )
    .expect("write results");
    let swap = temp.path.join("diagrams.lua");
    fs::write(&swap, super::super::diagrams::SWAP_FILTER).expect("write swap");
    let plan = mermaid_plan(&temp, &source);
    let render_path = render_temp_path(&plan.target).expect("render path");
    let filters = filters_with_optional_diagrams(
        &temp.path,
        Some(super::super::diagrams::DiagramFilter {
            filter: swap,
            results: results_path,
        }),
    );
    render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
        .expect("render fallback PDF");
    let text = pdf_haystack(&render_path);
    assert!(
        text.contains("Mermaid diagram not rendered: Parse error on line 4"),
        "{text}"
    );
    assert!(text.contains("flowchart LR"), "source kept: {text}");
}

#[test]
fn diagrams_absent_results_match_unhooked_pdf() {
    if skip_pandoc_xelatex("diagrams corrupt pdf") {
        return;
    }
    let temp = TempDir::new("diagrams-corrupt-pdf");
    let source = temp.path.join("doc.md");
    fs::write(&source, mermaid_markdown()).expect("write source");
    let pandoc = pandoc_command().expect("pandoc checked above");
    let plan = mermaid_plan(&temp, &source);
    let baseline_path = temp.path.join("baseline.pdf");
    let hooked_path = temp.path.join("hooked.pdf");
    let swap = temp.path.join("diagrams.lua");
    fs::write(&swap, super::super::diagrams::SWAP_FILTER).expect("write swap");
    render_temp_pdf(
        &pandoc,
        &plan,
        &baseline_path,
        &filters_with_optional_diagrams(&temp.path, None),
        None,
    )
    .expect("baseline");
    render_temp_pdf(
        &pandoc,
        &plan,
        &hooked_path,
        &filters_with_optional_diagrams(
            &temp.path,
            Some(super::super::diagrams::DiagramFilter {
                filter: swap,
                results: temp.path.join("missing.json"),
            }),
        ),
        None,
    )
    .expect("hooked missing results");
    assert_eq!(pdf_haystack(&baseline_path), pdf_haystack(&hooked_path));
}

fn write_executable(path: &Path, body: &str) {
    // Shared fork-safe scratch-then-copy writer (bead `bob-cli-5l`).
    crate::native::test_stub::write_executable_stub(path, body);
}

const TALL_WIDTH_PT: f64 = 514.5;
const TALL_HEIGHT_PT: f64 = 714.75;
const TALL_FLOW: &str = "flowchart TB\n  A --> B\n  B --> C\n";

fn tall_heading_source() -> String {
    format!(
            "# Tall Diagrams\n\nA [model](#data-model-and-ownership) opens the exercise.\n\n### Data model and ownership\n\n```mermaid\n{TALL_FLOW}```\n\nCaption paragraph that follows the diagram and stays with it.\n"
        )
}

fn tall_heading_opt_out_source() -> String {
    format!(
            "---\nbob-return-links: false\n---\n\n# Tall Diagrams\n\nA [model](#data-model-and-ownership) opens the exercise.\n\n### Data model and ownership\n\n```mermaid\n{TALL_FLOW}```\n\nCaption paragraph that follows the diagram and stays with it.\n"
        )
}

fn render_tall_pdf(
    temp: &TempDir,
    source_text: &str,
    name: &str,
) -> (PathBuf, CreatePlan) {
    let source = temp.path.join(format!("{name}.md"));
    fs::write(&source, source_text).expect("write tall source");
    let pandoc = pandoc_command().expect("pandoc checked above");
    let id = collected_flow_id(
        &pandoc,
        &source,
        &temp.path.join(format!("{name}-collect")),
    );
    let pdf = temp.path.join(format!("{name}-fig.pdf"));
    super::super::diagrams::write_sized_pdf(
        &pdf,
        TALL_WIDTH_PT,
        TALL_HEIGHT_PT,
    );
    let results_path = temp.path.join(format!("{name}-results.json"));
    let mut diagrams = std::collections::BTreeMap::new();
    diagrams.insert(
        id,
        super::super::diagrams::DiagramOutcome::Pdf {
            pdf: pdf.display().to_string(),
        },
    );
    super::super::diagrams::write_results(
        &results_path,
        &super::super::diagrams::DiagramResults {
            diagrams,
            fallback_error: None,
        },
    )
    .expect("write tall results");
    let swap = temp.path.join(format!("{name}-diagrams.lua"));
    fs::write(&swap, super::super::diagrams::SWAP_FILTER).expect("write swap");
    let plan = mermaid_plan(temp, &source);
    let render_path = render_temp_path(&plan.target).expect("render path");
    let filters = filters_with_optional_diagrams(
        &temp.path,
        Some(super::super::diagrams::DiagramFilter {
            filter: swap,
            results: results_path,
        }),
    );
    render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
        .expect("render tall PDF");
    (render_path, plan)
}

fn page_text(pdf: &Path, page: u32) -> String {
    let output = Command::new("pdftotext")
        .arg("-layout")
        .arg("-f")
        .arg(page.to_string())
        .arg("-l")
        .arg(page.to_string())
        .arg(pdf)
        .arg("-")
        .output()
        .expect("run pdftotext");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn page_count(pdf: &Path) -> u32 {
    let document = lopdf::Document::load(pdf).expect("load rendered PDF");
    document.get_pages().len() as u32
}

#[test]
fn code_catalog_preserves_source_and_maps_rendered_pages() {
    if skip_pandoc_xelatex("code catalog render") {
        return;
    }
    let temp = TempDir::new("code-catalog-render");
    let source = temp.path.join("catalog.md");
    let tab = "\t";
    let long_lines = (0..110)
        .map(|line| format!("row-{line:03}"))
        .collect::<Vec<_>>()
        .join("\n");
    let wrapped_line =
        format!("BEGIN_WRAPPED {} END_WRAPPED", unique_tokens("wrap", 600));
    let markdown = format!(
        r##"# Catalog

Inline code keeps its source tab: `left{tab}right`.

## Build

```makefile
ROOT{tab}= value  
{tab}echo{tab}done
Unicode café🙂
```

> - nested item
>
>   ```rust
>   {tab}fn nested() {{}}
>   ```

>   ```mermaid
>   flowchart LR
>     A{tab}--> B
>   ```

## Plain

    untagged{tab}value

````markdown
```sh
echo fenced
```
````

## Long

```text
BEGIN_LONG_BLOCK
{long_lines}
END_LONG_BLOCK
```

## Wrapped

```
{wrapped_line}
```
"##
    );
    fs::write(&source, "# The source changes after planning\n")
        .expect("write original source");
    let mut plan = mermaid_plan(&temp, &source);
    plan.title = "Catalog".to_string();
    plan.source_markdown = Some(markdown.clone());
    let frozen = freeze_markdown_source(&plan, &temp.path)
        .expect("freeze planned bytes");
    assert_eq!(
        fs::read_to_string(&frozen).expect("read frozen source"),
        markdown
    );
    fs::write(&source, "# Changed on disk\n").expect("change source");

    let pandoc = pandoc_command().expect("pandoc checked above");
    let collected = super::super::diagrams::collect(
        &pandoc,
        &frozen,
        super::super::diagrams::DiagramReader::Inferred,
        &temp.path.join("collect"),
    )
    .expect("collect Mermaid source");
    assert_eq!(collected.len(), 1, "one Mermaid block: {collected:?}");
    let mermaid_text = collected[0]
        .mermaid_text()
        .expect("Mermaid collect records source text");
    assert!(
        mermaid_text.contains("A --> B"),
        "collector expands tabs at the same stop: {mermaid_text:?}"
    );
    let (layout_default, prose_words) = default_table_settings();
    let filters =
        write_render_filters(&temp.path, &layout_default, prose_words)
            .expect("write filters");
    let catalog_filter =
        fs::read_to_string(&filters.code_catalog).expect("read catalog filter");
    let prelude = super::super::code_catalog::TAB_EXPANSION_PRELUDE;
    assert!(catalog_filter.starts_with(prelude));
    let collector_filter =
        fs::read_to_string(temp.path.join("collect/diagrams-collect.lua"))
            .expect("read collector filter");
    assert!(collector_filter.starts_with(prelude));

    let inline_ast = Command::new(&pandoc)
        .arg(&frozen)
        .arg("--preserve-tabs")
        .arg("-t")
        .arg("json")
        .arg("--lua-filter")
        .arg(&filters.code_catalog)
        .output()
        .expect("run inline-code AST pass");
    assert!(inline_ast.status.success(), "{inline_ast:?}");
    fn collect_inline_code(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Array(values) => {
                for value in values {
                    collect_inline_code(value, out);
                }
            }
            serde_json::Value::Object(object) => {
                if object.get("t").and_then(serde_json::Value::as_str)
                    == Some("Code")
                    && let Some(text) = object
                        .get("c")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|content| content.get(1))
                        .and_then(serde_json::Value::as_str)
                {
                    out.push(text.to_string());
                }
                for value in object.values() {
                    collect_inline_code(value, out);
                }
            }
            _ => {}
        }
    }
    let ast: serde_json::Value = serde_json::from_slice(&inline_ast.stdout)
        .expect("parse inline-code AST");
    let mut inline_code = Vec::new();
    collect_inline_code(&ast, &mut inline_code);
    assert!(
        inline_code.contains(&"left    right".to_string()),
        "inline code expands to four-column stops: {inline_code:?}"
    );

    let render_path = temp.path.join("catalog.pdf");
    let reports = render_temp_pdf_from(
        &pandoc,
        &plan,
        &render_path,
        &filters,
        None,
        Some(&frozen),
        None,
    )
    .expect("render frozen catalog");
    let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
        &reports.code_catalog
    else {
        panic!("render should produce a code catalog: {reports:?}");
    };
    assert_eq!(catalog.version, 1);
    assert_eq!(catalog.blocks.len(), 7, "all nested and plain blocks");
    assert_eq!(catalog.blocks[0].kind, "code");
    assert_eq!(catalog.blocks[0].lang.as_deref(), Some("makefile"));
    assert_eq!(
        catalog.blocks[0].text,
        format!("ROOT{tab}= value  \n{tab}echo{tab}done\nUnicode café🙂")
    );
    assert_eq!(catalog.blocks[1].text, format!("{tab}fn nested() {{}}"));
    assert_eq!(catalog.blocks[2].kind, "mermaid");
    assert!(catalog.blocks[2].text.contains("A\t--> B"));
    assert_eq!(catalog.blocks[3].text, format!("untagged{tab}value"));
    assert!(catalog.blocks[3].classes.is_empty());
    assert_eq!(catalog.blocks[3].lang, None);
    assert_eq!(catalog.blocks[4].text, "```sh\necho fenced\n```");
    assert_eq!(
        catalog.blocks[5].text,
        format!("BEGIN_LONG_BLOCK\n{long_lines}\nEND_LONG_BLOCK")
    );
    // The render labels this block `text`; the catalog must not.
    assert_eq!(catalog.blocks[6].text, wrapped_line);
    assert!(catalog.blocks[6].classes.is_empty());
    assert_eq!(catalog.blocks[6].lang, None);
    assert!(catalog.blocks[0].attrs.is_empty());
    assert_eq!(
        catalog.blocks[0]
            .section
            .as_ref()
            .map(|section| (section.title.as_str(), section.number.as_deref())),
        Some(("Build", Some("1")))
    );
    assert_eq!(
        catalog.blocks[3]
            .section
            .as_ref()
            .map(|section| (section.title.as_str(), section.number.as_deref())),
        Some(("Plain", Some("2")))
    );

    let pages = page_count(&render_path);
    let page_with = |needle: &str| {
        (1..=pages)
            .find(|page| page_text(&render_path, *page).contains(needle))
            .unwrap_or_else(|| panic!("missing {needle:?} in rendered PDF"))
    };
    for (index, first_line) in [
        "ROOT",
        "fn nested()",
        "flowchart LR",
        "untagged",
        "echo fenced",
        "BEGIN_LONG_BLOCK",
        "BEGIN_WRAPPED",
    ]
    .into_iter()
    .enumerate()
    {
        let block = &catalog.blocks[index];
        let found = page_with(first_line);
        let start = block.page.expect("catalog start page");
        let end = block.page_end.unwrap_or(start);
        // Start dest can sit on the previous page when the listing
        // breaks at a boundary; visible text stays in [page, page_end].
        assert!(
                (start..=end).contains(&found),
                "block {index} {first_line:?} on page {found}, catalog {start}-{end}"
            );
        assert_eq!(block.page_source.as_deref(), Some("anchor"));
    }
    let last_page = page_with("END_LONG_BLOCK");
    assert_eq!(catalog.blocks[5].page_end, Some(last_page));
    assert!(
        catalog.blocks[5].page_end > catalog.blocks[5].page,
        "long block spans pages: {:?}",
        catalog.blocks[5]
    );
    assert_eq!(
        catalog.blocks[6].page_end,
        Some(page_with("END_WRAPPED")),
        "one wrapped source line maps to its last page"
    );
    assert!(
        catalog.blocks[6].page_end > catalog.blocks[6].page,
        "one wrapped source line spans pages: {:?}",
        catalog.blocks[6]
    );
}

/// The generic route's text area: letter paper less its 0.85in margins.
const GENERIC_TEXT_AREA: TextArea = TextArea {
    left: GENERIC_MARGIN_IN * PT_PER_IN,
    right: LETTER_WIDTH_PT - GENERIC_MARGIN_IN * PT_PER_IN,
    top: GENERIC_MARGIN_IN * PT_PER_IN,
    bottom: LETTER_HEIGHT_PT - GENERIC_MARGIN_IN * PT_PER_IN,
};

/// `count` space-separated tokens that each occur once in a document.
fn unique_tokens(prefix: &str, count: usize) -> String {
    (0..count)
        .map(|index| format!("{prefix}{index:04}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `count` lines, each a token that occurs once in a document.
fn unique_lines(prefix: &str, count: usize) -> String {
    unique_tokens(prefix, count).replace(' ', "\n")
}

fn render_code_blocks(temp: &TempDir, markdown: &str) -> PathBuf {
    let source = temp.path.join("code.md");
    fs::write(&source, markdown).expect("write source");
    let mut plan = mermaid_plan(temp, &source);
    plan.title = "Code".to_string();
    let filters = filters_with_optional_diagrams(&temp.path, None);
    let render_path = temp.path.join("code.pdf");
    render_temp_pdf_from(
        &pandoc_command().expect("pandoc checked by caller"),
        &plan,
        &render_path,
        &filters,
        None,
        None,
        None,
    )
    .expect("render code blocks");
    render_path
}

#[test]
fn code_blocks_stay_inside_the_page_edges() {
    if skip_pandoc_xelatex("code block page edges") {
        return;
    }
    let temp = TempDir::new("code-page-edges");
    // Taller than a page at about 80 columns by 50 rows.
    let tall_line = unique_tokens("tall", 600);
    // XeTeX crashes on one word this long when it is typeset whole.
    let long_token = unique_tokens("k", 300).replace(' ', "");
    assert_eq!(long_token.len(), 1500);
    let json = format!(
        "{{\"ids\":[{}]}}",
        unique_tokens("id", 60)
            .split(' ')
            .map(|id| format!("\"{id}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    let unlabelled = unique_tokens("bare", 40);
    let indented = unique_tokens("dent", 40);
    let markdown = format!(
            "# Code\n\n```text\n{tall_line}\n```\n\n```sh\n{long_token}\n```\n\n```json\n{json}\n```\n\n```\n{unlabelled}\n```\n\nProse.\n\n    {indented}\n\nEnd.\n"
        );
    let pdf = render_code_blocks(&temp, &markdown);
    assert_code_inside_text_area(
        &pdf,
        GENERIC_TEXT_AREA,
        &[
            ("line taller than a page", &tall_line),
            ("1,500-character token", &long_token),
            ("JSON one-liner", &json),
            ("unlabelled fence", &unlabelled),
            ("indented block", &indented),
        ],
    );
    // A space wins over a break inside a token that fits on a row.
    let printed: std::collections::BTreeSet<String> = (1..=page_count(&pdf))
        .flat_map(|page| bbox_words(&pdf, page))
        .map(|word| word.text)
        .collect();
    for token in tall_line.split(' ') {
        assert!(printed.contains(token), "{token} was split across rows");
    }
}

#[test]
fn code_blocks_inside_containers_stay_inside_the_text_area() {
    if skip_pandoc_xelatex("code block containers") {
        return;
    }
    let temp = TempDir::new("code-containers");
    let callout = unique_lines("call", 120);
    let listed = unique_tokens("item", 60);
    let cell = unique_tokens("c", 24).replace(' ', "");
    let footnote = unique_tokens("foot", 40);
    let markdown = format!(
        "# Containers\n\n\
             > [!note] Long fence\n>\n> ```text\n> {}\n> ```\n\n\
             - A list item.\n\n  ```sh\n  {listed}\n  ```\n\n\
             ::: {{.bob-grid}}\n\n\
             +--------+{dashes}+\n\
             | Step   | {command:<130} |\n\
             +========+{equals}+\n\
             | Run    | {open:<130} |\n\
             |        | {cell:<130} |\n\
             |        | {close:<130} |\n\
             +--------+{dashes}+\n\n\
             :::\n\n\
             Body text.[^code]\n\n\
             [^code]: A note.\n\n    ```text\n    {footnote}\n    ```\n",
        callout.replace('\n', "\n> "),
        dashes = "-".repeat(132),
        equals = "=".repeat(132),
        command = "Command",
        open = "```sh",
        close = "```",
    );
    let pdf = render_code_blocks(&temp, &markdown);
    assert_code_inside_text_area(
        &pdf,
        GENERIC_TEXT_AREA,
        &[
            ("120-line fence in a callout", &callout),
            ("long line in a list item", &listed),
            ("fence in a table cell", &cell),
            ("fence in a footnote", &footnote),
        ],
    );
}

fn link_annotation_uris(pdf: &Path) -> Vec<(u32, String)> {
    let document =
        lopdf::Document::load(pdf).expect("load rendered PDF for links");
    let mut out = Vec::new();
    let pages = document.get_pages();
    let mut ordered: Vec<(u32, lopdf::ObjectId)> = pages.into_iter().collect();
    ordered.sort_by_key(|(number, _)| *number);
    for (number, id) in ordered {
        let annots = document
            .get_object(id)
            .ok()
            .and_then(|object| match object {
                lopdf::Object::Dictionary(dict) => {
                    dict.get(b"Annots").ok().cloned()
                }
                _ => None,
            })
            .and_then(|object| match object {
                lopdf::Object::Reference(id) => {
                    document.get_object(id).ok().cloned()
                }
                other => Some(other),
            });
        let lopdf::Object::Array(items) = annots.unwrap_or(lopdf::Object::Null)
        else {
            continue;
        };
        for item in items {
            let object = match item {
                lopdf::Object::Reference(id) => document
                    .get_object(id)
                    .ok()
                    .cloned()
                    .unwrap_or(lopdf::Object::Null),
                other => other,
            };
            let lopdf::Object::Dictionary(dict) = object else {
                continue;
            };
            let subtype = dict
                .get(b"Subtype")
                .ok()
                .and_then(|object| match object {
                    lopdf::Object::Name(name) => {
                        String::from_utf8_lossy(name).into_owned().into()
                    }
                    _ => None,
                })
                .unwrap_or_default();
            if subtype != "Link" {
                continue;
            }
            let action = dict.get(b"A").ok().and_then(|object| match object {
                lopdf::Object::Reference(id) => {
                    document.get_object(*id).ok().cloned()
                }
                other => Some(other.clone()),
            });
            let lopdf::Object::Dictionary(action) =
                action.unwrap_or(lopdf::Object::Null)
            else {
                continue;
            };
            let is_uri = action
                    .get(b"S")
                    .ok()
                    .is_some_and(|object| {
                        matches!(object, lopdf::Object::Name(name) if name.as_slice() == b"URI")
                    });
            if !is_uri {
                continue;
            }
            let uri = action.get(b"URI").ok().and_then(|object| match object {
                lopdf::Object::String(bytes, _) => {
                    String::from_utf8(bytes.clone()).ok()
                }
                lopdf::Object::Reference(id) => document
                    .get_object(*id)
                    .ok()
                    .and_then(|object| match object {
                        lopdf::Object::String(bytes, _) => {
                            String::from_utf8(bytes.clone()).ok()
                        }
                        _ => None,
                    }),
                _ => None,
            });
            if let Some(uri) = uri {
                out.push((number, uri));
            }
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[index + 1..index + 3])
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte as char);
            index += 3;
        } else {
            out.push(bytes[index] as char);
            index += 1;
        }
    }
    out
}

#[test]
fn link_catalog_records_uris_with_anchor_pages() {
    if skip_pandoc_xelatex("link catalog render") {
        return;
    }
    let temp = TempDir::new("link-catalog-render");
    let blank_src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/native/highlights_ref/diagrams_blank.pdf");
    let blank = temp.path.join("blank.pdf");
    fs::copy(&blank_src, &blank).expect("stage local image");
    let source = temp.path.join("links.md");
    fs::write(&source, "# placeholder\n").expect("write source");
    let markdown = r##"# Links with [head link](https://example.com/inhead)

See [written](https://example.com/a) and [ref-style][myref] and
[titled](https://example.com/t "My Title") and <https://example.com/auto>
and <me@example.com> and bare https://example.com/bare?q=1).

[myref]: https://example.com/refstyle

[internal](#links-with-head-link) and [rel](sources/gem.md) stay out.

[![badge alt](blank.pdf)](https://example.com/target) is a linked image.

- nested list [list link](https://example.com/list)
- second item repeats https://example.com/a

> blockquote [quote link](https://example.com/quote) here

| Head [head cell](https://example.com/headcell) | Other |
|---|---|
| [body cell](https://example.com/bodycell) | text |

Footnote ref[^1] and [after](https://example.com/after).

[^1]: Footnote with [foot link](https://example.com/foot).

## Build

Body [special](<https://example.com/a%20b?x=1&y=2#frag~tilde(paren)>) here.

```rust
fn main() {}
```
"##
    .to_string();
    fs::write(&source, "# Changed on disk\n").expect("change source");
    let mut plan = mermaid_plan(&temp, &source);
    plan.title = "Links".to_string();
    plan.source_markdown = Some(markdown.clone());
    let frozen = temp.path.join("frozen").join("links.md");
    fs::create_dir_all(frozen.parent().expect("frozen parent"))
        .expect("frozen dir");
    fs::write(&frozen, &markdown).expect("write frozen links");
    // Stage the local image beside the frozen source so the
    // linked-image figure resolves without network access.
    fs::copy(
        &blank_src,
        frozen.parent().expect("frozen parent").join("blank.pdf"),
    )
    .expect("stage frozen image");

    let pandoc = pandoc_command().expect("pandoc checked above");
    let (layout_default, prose_words) = default_table_settings();
    let mut filters =
        write_render_filters(&temp.path, &layout_default, prose_words)
            .expect("write filters");
    let diagram_pass = super::super::diagrams::prepare(
        Some(pandoc.as_os_str()),
        super::super::diagrams::DiagramSource::Path(&frozen),
        super::super::diagrams::DiagramRoute {
            reader: super::super::diagrams::DiagramReader::Inferred,
            text_width_pt: GENERIC_DIAGRAM_TEXT_WIDTH_PT,
            text_height_pt: GENERIC_DIAGRAM_TEXT_HEIGHT_PT,
        },
        &temp.path.join("diagrams"),
        None,
    );
    filters.diagrams = diagram_pass.filter.clone();
    let render_path = temp.path.join("links.pdf");
    let reports = render_temp_pdf_from(
        &pandoc,
        &plan,
        &render_path,
        &filters,
        None,
        Some(&frozen),
        None,
    )
    .expect("render links catalog");
    let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
        &reports.code_catalog
    else {
        panic!("render should produce a link catalog: {reports:?}");
    };
    assert_eq!(catalog.version, 1);
    // Code blocks keep working when links are recorded.
    assert_eq!(catalog.blocks.len(), 1);
    assert_eq!(catalog.blocks[0].lang.as_deref(), Some("rust"));
    assert_eq!(catalog.blocks[0].page_source.as_deref(), Some("anchor"));
    let links = catalog.links.as_deref().expect("links recorded");
    // inhead, written, ref-style, titled, autolink, email, bare, linked
    // image, list, repeat, quote, head cell, body cell, foot, after,
    // special = 16 recorded; internal, relative stay out.
    assert_eq!(links.len(), 16, "recorded links: {links:?}");
    let by_url = |url: &str| {
        links
            .iter()
            .filter(|link| link.url == url)
            .collect::<Vec<_>>()
    };
    assert!(by_url("#links-with-head-link").is_empty());
    assert!(by_url("sources/gem.md").is_empty());
    assert_eq!(by_url("https://example.com/a").len(), 2, "repeats stay");
    let bare = by_url("https://example.com/bare?q=1");
    assert_eq!(bare.len(), 1, "bare URL excludes trailing punctuation");
    assert!(bare[0].autolink);
    let auto = by_url("https://example.com/auto");
    assert_eq!(auto.len(), 1);
    assert!(auto[0].autolink);
    let email = by_url("mailto:me@example.com");
    assert_eq!(email.len(), 1);
    assert!(email[0].autolink);
    assert_eq!(email[0].text, "me@example.com");
    let written = by_url("https://example.com/a");
    assert!(!written[0].autolink);
    assert_eq!(written[0].text, "written");
    assert_eq!(written[0].title, None);
    let titled = by_url("https://example.com/t");
    assert_eq!(titled.len(), 1);
    assert_eq!(titled[0].title.as_deref(), Some("My Title"));
    let target = by_url("https://example.com/target");
    assert_eq!(target.len(), 1, "linked image recorded");
    assert_eq!(target[0].text, "badge alt");
    // Moving arguments record a null page with no anchor.
    for url in ["https://example.com/inhead", "https://example.com/headcell"] {
        let found = by_url(url);
        assert_eq!(found.len(), 1, "{url}");
        assert_eq!(found[0].page, None, "{url}");
        assert_eq!(found[0].page_source, None, "{url}");
    }
    // Footnote links count at their reference position.
    let foot_index = links
        .iter()
        .position(|link| link.url == "https://example.com/foot")
        .expect("foot");
    let after_index = links
        .iter()
        .position(|link| link.url == "https://example.com/after")
        .expect("after");
    assert!(foot_index < after_index, "footnote at reference position");
    // Sections follow the nearest preceding heading.
    let body = by_url("https://example.com/bodycell");
    assert_eq!(body.len(), 1);
    assert_eq!(
        body[0]
            .section
            .as_ref()
            .map(|section| section.title.as_str()),
        Some("Links with head link")
    );
    let special = by_url("https://example.com/a%20b?x=1&y=2#frag~tilde(paren)");
    assert_eq!(special.len(), 1, "special characters preserved");
    // Every anchored page matches the page where pdftotext finds text.
    let pages = page_count(&render_path);
    let annotations = link_annotation_uris(&render_path);
    assert!(!annotations.is_empty(), "PDF carries link annotations");
    for link in links.iter().filter(|link| link.page.is_some()) {
        assert_eq!(link.page_source.as_deref(), Some("anchor"));
        let page = link.page.expect("anchored page");
        let uris: Vec<&str> = annotations
            .iter()
            .filter(|(number, _)| *number == page)
            .map(|(_, uri)| uri.as_str())
            .collect();
        let matches = uris.iter().any(|uri| {
            **uri == link.url
                || percent_decode(uri) == percent_decode(&link.url)
        });
        assert!(
            matches,
            "link {} {} has clickable annotation on page {page}: {uris:?}",
            link.n, link.url
        );
        if link.url != "https://example.com/target" {
            let needle =
                link.text.split_whitespace().next().unwrap_or(&link.text);
            let found = (1..=pages).find(|number| {
                page_text(&render_path, *number).contains(needle)
            });
            assert_eq!(found, Some(page), "link {} {}", link.n, link.url);
        }
    }
}

#[test]
fn markdown_agent_credit_keeps_page_catalog_positions_and_clean_titles() {
    if skip_pandoc_xelatex("Markdown agent credit") {
        return;
    }
    let temp = TempDir::new("markdown-agent-credit");
    let url = "https://example.com/agents/Lead_Name+X?q=1%2F2&mode=on#fragment";
    let name = format!("Lead_Name+{}", "x".repeat(54));
    assert_eq!(name.len(), 64);
    let producer = crate::native::agent_producer::AgentProducer::validate(
        &name,
        Some(url),
    )
    .expect("validate producer fixture");
    let title = "A Carefully Wrapped Markdown Report Title for the Synthesis Agent Credit Layout Fixture";
    let filler = (0..110)
            .map(|index| {
                format!(
                    "Paragraph {index:03} keeps this body long enough to move the later citation onto a later PDF page."
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
    let markdown = format!(
            "Opening [citation]({url}) and [jump](#ending).\n\n{filler}\n\n## Ending\n\nLate body marker [citation]({url}).\n"
        );
    let (rendered, reports) = render_agent_pdf(
        &temp,
        "linked-credit",
        &markdown,
        title,
        Some(producer.clone()),
        true,
    );
    let super::super::return_links::ReportOutcome::Report(return_report) =
        reports.return_links
    else {
        panic!("return-link report missing: {:?}", reports.return_links);
    };
    assert_eq!(return_report.paired, 1, "return links remain enabled");
    let last_body_page = (1..=page_count(&rendered))
        .find(|page| page_text(&rendered, *page).contains("Late body marker"))
        .expect("late body citation page");
    assert!(
        last_body_page >= 4,
        "body citation is on page {last_body_page}"
    );
    let page_one = page_text(&rendered, 1);
    assert!(page_one.contains("Lead_Name+"), "credit text: {page_one}");
    assert!(page_one.contains('…'), "64-character name is middle-elided");
    assert!(
        page_one.contains("Markdown") && page_one.contains("Fixture"),
        "wrapped title stays on page one: {page_one}"
    );
    let page_one_words = bbox_words(&rendered, 1);
    let name_words: Vec<&BboxWord> = page_one_words
        .iter()
        .filter(|word| {
            word.text.contains("Lead_Name") || word.text.contains('…')
        })
        .collect();
    assert!(
        !name_words.is_empty(),
        "agent name has text bounds: {page_one_words:?}"
    );
    assert!(
        name_words
            .iter()
            .all(|word| word.x_min >= 40.0 && word.x_max <= 572.0),
        "credit text stays within the page: {name_words:?}"
    );

    let scratch =
        super::super::workdir::ScratchDir::create("agent-credit-test")
            .expect("create stamping scratch");
    let mut extras = Vec::new();
    super::super::push_producer_extras(&mut extras, Some(&producer));
    let marker =
        compose_marker("ready", "obsidian_ref", title, Some("credit"), &extras)
            .expect("compose producer marker");
    let (stamped, stamped_pages) = pdf_target_mod::stamp_pdf_to_scratch(
        &rendered,
        &scratch,
        &marker,
        &PdfInfo {
            title: Some(title.to_string()),
            author: None,
        },
    )
    .expect("stamp generated credit PDF");
    assert_eq!(stamped_pages as u32, page_count(&rendered));
    let (credit_page, credit_uri, rect) = agent_credit_annotation(&stamped)
        .expect("tagged agent link after stamp");
    assert_eq!(credit_page, 1);
    assert_eq!(credit_uri, url);
    assert!(
        rect[0] >= 40.0 && rect[2] <= 572.0,
        "credit link bounds: {rect:?}"
    );
    assert!(
        rect[0] < rect[2] && rect[1] < rect[3],
        "nonempty link bounds: {rect:?}"
    );

    let stamped_document =
        lopdf::Document::load(&stamped).expect("load stamped PDF");
    let info = stamped_document
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|value| resolve_pdf_object(&stamped_document, value))
        .and_then(|value| match value {
            lopdf::Object::Dictionary(info) => info.get(b"Title").ok().cloned(),
            _ => None,
        })
        .and_then(|value| resolve_pdf_object(&stamped_document, &value))
        .and_then(|value| lopdf::decode_text_string(&value).ok())
        .expect("PDF Info title");
    assert_eq!(info, title, "credit does not alter the PDF Info title");
    assert!(
        outline_titles(&stamped_document)
            .iter()
            .all(|bookmark| !bookmark.contains("Lead_Name")),
        "credit is not a bookmark: {:?}",
        outline_titles(&stamped_document)
    );

    let late_page = (1..=page_count(&stamped))
        .find(|page| page_text(&stamped, *page).contains("Late body marker"))
        .expect("stamped late citation page");
    let mut links =
        vec!["Opening citation".to_string(), "Late citation".to_string()]
            .into_iter()
            .enumerate()
            .map(|(index, text)| super::super::code_catalog::CatalogLink {
                n: index as u32 + 1,
                url: url.to_string(),
                text,
                title: None,
                autolink: false,
                context: None,
                section: None,
                page: None,
                page_source: None,
            })
            .collect::<Vec<_>>();
    assert_eq!(
        super::super::pdf_links::annotate_catalog_links(
            &mut links,
            &stamped,
            Some(url),
        )
        .expect("catalog authored links"),
        (2, 2)
    );
    assert_eq!(links[0].page, Some(1));
    assert_eq!(links[1].page, Some(late_page));
    assert!(links[1].page.unwrap_or_default() >= 4);

    let disabled =
        "---\nbob-return-links: false\n---\n\n[jump](#ending)\n\n## Ending\n\n"
            .to_string();
    let (name_only, disabled_reports) = render_agent_pdf(
        &temp,
        "name-only-credit",
        &disabled,
        "Name Only",
        Some(
            crate::native::agent_producer::AgentProducer::validate(
                "Name_Only+1",
                None,
            )
            .expect("name-only producer"),
        ),
        true,
    );
    let super::super::return_links::ReportOutcome::Report(disabled_report) =
        disabled_reports.return_links
    else {
        panic!("disabled return-link report missing");
    };
    assert!(!disabled_report.enabled);
    assert_eq!(disabled_report.paired, 0);
    assert!(page_text(&name_only, 1).contains("Name_Only+1"));
    assert!(agent_credit_annotation(&name_only).is_none());
    assert!(link_annotation_uris(&name_only).is_empty());

    let plain = "A report with no agent credit.\n";
    let (without_agent, _) = render_agent_pdf(
        &temp,
        "no-agent-credit",
        plain,
        "No Agent",
        None,
        true,
    );
    let (baseline, _) = render_agent_pdf(
        &temp,
        "no-credit-control",
        plain,
        "No Agent",
        None,
        false,
    );
    assert_eq!(
        pdf_haystack(&without_agent),
        pdf_haystack(&baseline),
        "unattributed rendering remains unchanged"
    );
    assert!(agent_credit_annotation(&without_agent).is_none());
}

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
    0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
    0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00,
    0x0A, 0x49, 0x44, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05,
    0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn git_init(dir: &Path) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["init", "-q"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .status()
        .expect("git init");
    assert!(status.success(), "git init {}", dir.display());
}

fn pdf_bytes_contain(pdf: &Path, needle: &str) -> bool {
    let raw = fs::read(pdf).expect("read pdf");
    raw.windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

#[test]
fn local_links_incident_fixture_rewrites_vault_and_unlinks_dead() {
    if skip_pandoc_xelatex("local links incident") {
        return;
    }
    let temp = TempDir::new("local-links-incident");
    git_init(&temp.path);
    let vault = temp.path.join("vault");
    let src = temp.path.join("src");
    fs::create_dir_all(&src).expect("src");
    let notes = vault.join("notes");
    fs::create_dir_all(notes.join("subdir")).expect("notes");
    fs::create_dir_all(src.join("subdir")).expect("src subdir");
    fs::write(notes.join("photo.png"), TINY_PNG).expect("photo");
    fs::write(notes.join("chart.png"), TINY_PNG).expect("chart");
    fs::write(
        notes.join("diagram.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n",
    )
    .expect("svg");
    fs::write(notes.join("sibling.md"), "# Sibling\n").expect("sibling");
    fs::write(vault.join("other.md"), "# Other\n").expect("other");
    fs::write(src.join("extra.md"), "# Extra\n\n![pic](pic.png)\n")
        .expect("extra");
    fs::write(src.join("pic.png"), TINY_PNG).expect("pic");
    fs::write(src.join("weekly.md"), "# Weekly notes\n\nBody.\n")
        .expect("weekly source");
    fs::write(src.join(".hidden.md"), "# Hidden\n").expect("hidden");
    fs::create_dir_all(vault.join("ref/chat")).expect("ref dir");
    fs::write(
            vault.join("ref/chat/weekly.md"),
            "---\ntype: \"[[ref]]\"\nid: weekly\nref_type: chat\ntitle: Weekly notes\n---\n# Weekly notes\n",
        )
        .expect("ref note");
    let markdown = "\
# Local links

See [photo](../vault/notes/photo.png) and [chart](../vault/notes/chart.png) and [diagram](../vault/notes/diagram.svg)
and [sibling](../vault/notes/sibling.md). Also [other](../vault/other.md#Heading).

Visit [site](https://example.com/x?q=1#frag) and jump [here](#local-links).

Autolink create.rs:12 and path src/x.rs:12.

A [folder](subdir) and a [missing](gone.md) file.

See [extra](extra.md) and [weekly](weekly.md) and [hidden](.hidden.md).
";
    let source = src.join("doc.md");
    fs::write(&source, markdown).expect("source");
    let frozen = temp.path.join("frozen").join("doc.md");
    fs::create_dir_all(frozen.parent().expect("frozen parent"))
        .expect("frozen dir");
    fs::write(&frozen, markdown).expect("frozen");
    for name in ["extra.md", "pic.png", "weekly.md"] {
        fs::copy(src.join(name), frozen.parent().unwrap().join(name))
            .expect("stage frozen sibling");
    }
    fs::create_dir_all(frozen.parent().unwrap().join("subdir"))
        .expect("frozen subdir");

    let pandoc = pandoc_command().expect("pandoc checked above");
    let pass = super::super::local_links::prepare_with_carry(
        Some(pandoc.as_os_str()),
        &frozen,
        &source,
        markdown,
        &vault,
        &temp.path.join("scratch"),
        Some(("chat", "doc", markdown.as_bytes())),
        false,
    );
    assert!(
        !pass.unrecorded,
        "collect must succeed: {:?}",
        pass.warnings()
    );
    let vault_name = vault.file_name().unwrap().to_str().unwrap();
    let sibling_uri = super::super::note_snapshot::obsidian_uri(
        vault_name,
        "notes/sibling.md",
    );
    let photo_uri = super::super::note_snapshot::obsidian_uri(
        vault_name,
        "notes/photo.png",
    );
    let other_uri = super::super::note_snapshot::obsidian_uri_with_fragment(
        vault_name,
        "other.md",
        Some(&super::super::note_snapshot::LinkFragment::Heading(
            "Heading".to_string(),
        )),
    );
    let hash12 = super::super::source_store::hash12_for(markdown.as_bytes());
    let extra_rel =
        format!("_generated/ref-files/chat/doc--{hash12}/src/extra.md");
    let extra_uri =
        super::super::note_snapshot::obsidian_uri(vault_name, &extra_rel);
    let weekly_uri = "obsidian://bob-ref?id=weekly";
    assert!(
        pass.files.iter().any(|file| {
            file.target == "../vault/notes/sibling.md"
                && file.uri.as_deref() == Some(sibling_uri.as_str())
        }),
        "sibling vault record: {:?}",
        pass.files
    );
    assert!(
        pass.files.iter().any(|file| {
            file.target == "../vault/notes/photo.png"
                && file.uri.as_deref() == Some(photo_uri.as_str())
        }),
        "photo vault record: {:?}",
        pass.files
    );
    assert!(
        pass.files.iter().any(|file| {
            file.target == "../vault/other.md#Heading"
                && file.uri.as_deref() == Some(other_uri.as_str())
        }),
        "other vault record: {:?}",
        pass.files
    );
    assert!(
        pass.files.iter().any(|file| {
            file.target == "gone.md"
                && file.reason.as_deref() == Some("missing")
        }),
        "missing: {:?}",
        pass.files
    );
    assert!(
        pass.files.iter().any(|file| {
            file.target == "subdir"
                && file.reason.as_deref() == Some("directory")
        }),
        "directory: {:?}",
        pass.files
    );
    assert!(
        pass.files.iter().any(|file| {
            file.target == "extra.md"
                && file.kind == super::super::local_links::FileKind::Carried
                && file.uri.as_deref() == Some(extra_uri.as_str())
        }),
        "carried extra.md: {:?}",
        pass.files
    );
    assert!(
        pass.files.iter().any(|file| {
            file.target == "weekly.md"
                && file.kind == super::super::local_links::FileKind::Reference
                && file.uri.as_deref() == Some(weekly_uri)
        }),
        "weekly reference: {:?}",
        pass.files
    );
    assert!(
        pass.files.iter().any(|file| {
            file.target == ".hidden.md"
                && file.reason.as_deref() == Some("hidden path")
        }),
        "hidden path: {:?}",
        pass.files
    );
    let line = pass.files_line().expect("files line");
    assert!(line.contains("in vault"), "{line}");
    assert!(line.contains("unlinked"), "{line}");
    assert!(line.contains("carried"), "{line}");
    assert!(line.contains("reference"), "{line}");
    assert!(
        pass.warnings().iter().any(|warning| {
            warning.contains("gone.md") && warning.contains("(missing)")
        }),
        "stderr missing warning: {:?}",
        pass.warnings()
    );
    assert!(
        pass.warnings().iter().any(|warning| {
            warning.contains("subdir") && warning.contains("(directory)")
        }),
        "stderr directory warning: {:?}",
        pass.warnings()
    );
    assert!(
        pass.warnings().iter().any(|warning| {
            warning.contains(".hidden.md") && warning.contains("(hidden path)")
        }),
        "stderr hidden-path warning: {:?}",
        pass.warnings()
    );

    let mut plan = mermaid_plan(&temp, &source);
    plan.title = "Local links".to_string();
    plan.source_markdown = Some(markdown.to_string());
    let (layout_default, prose_words) = default_table_settings();
    let mut filters =
        write_render_filters(&temp.path, &layout_default, prose_words)
            .expect("write filters");
    filters.local_links = pass.filter.clone();
    let render_path = temp.path.join("local-links.pdf");
    let reports = render_temp_pdf_from(
        &pandoc,
        &plan,
        &render_path,
        &filters,
        None,
        Some(&frozen),
        Some(&vault),
    )
    .expect("render local-links PDF");
    let carry_rel: Vec<PathBuf> = pass
        .filter
        .as_ref()
        .map(|filter| filter.carry_rel_paths.clone())
        .unwrap_or_default();
    // Post-render gate: no dead annotations survive, and positive
    // counts prove flattening every link cannot pass.
    {
        let gate_ctx = super::super::link_gate::GateContext::for_render(
            &vault, &carry_rel,
        );
        let stats = super::super::link_gate::assert_gate_clean(
            &render_path,
            &gate_ctx,
            7,
        );
        assert!(stats.obsidian_open >= 5, "vault links kept: {:?}", stats);
        assert!(stats.ok_uri >= 1, "https kept: {:?}", stats);
        assert!(stats.bob_ref >= 1, "bob-ref kept: {:?}", stats);
    }

    let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
        &reports.code_catalog
    else {
        panic!("catalog: {:?}", reports.code_catalog);
    };
    let urls: Vec<&str> = catalog
        .links
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|link| link.url.as_str())
        .collect();
    assert!(
        urls.contains(&"https://example.com/x?q=1#frag"),
        "https kept: {urls:?}"
    );
    assert!(
        urls.iter().any(|url| *url == sibling_uri),
        "catalog sibling uri: {urls:?}"
    );
    assert!(
        urls.iter().any(|url| *url == extra_uri),
        "catalog carried uri: {urls:?}"
    );
    assert!(urls.contains(&weekly_uri), "catalog bob-ref uri: {urls:?}");
    assert!(
        urls.iter()
            .all(|url| { url.contains("://") || url.starts_with('#') }),
        "no scheme-less catalog urls: {urls:?}"
    );

    let annotations = link_annotation_uris(&render_path);
    let annot_uris: Vec<&str> =
        annotations.iter().map(|(_, uri)| uri.as_str()).collect();
    assert!(
        annot_uris.contains(&"https://example.com/x?q=1#frag"),
        "https annotation: {annot_uris:?}"
    );
    assert!(
        annot_uris.iter().any(|uri| *uri == sibling_uri),
        "sibling annotation: {annot_uris:?}"
    );
    assert!(
        annot_uris.iter().any(|uri| *uri == extra_uri),
        "carried annotation: {annot_uris:?}"
    );
    assert!(
        annot_uris.contains(&weekly_uri),
        "bob-ref annotation: {annot_uris:?}"
    );
    assert!(
        annot_uris
            .iter()
            .all(|uri| { uri.contains("://") || uri.starts_with('#') }),
        "no scheme-less /URI: {annot_uris:?}"
    );
    assert!(!pdf_bytes_contain(&render_path, "/GoToR"), "no /GoToR");
    assert!(!pdf_bytes_contain(&render_path, "/Launch"), "no /Launch");
    let text = pdf_haystack(&render_path);
    assert!(text.contains("missing"), "dead link text: {text}");
    assert!(text.contains("folder"), "directory link text: {text}");
    assert!(
        text.contains("create.rs:12"),
        "bare file:line still visible: {text}"
    );

    let super::super::return_links::ReportOutcome::Report(report) =
        &reports.return_links
    else {
        panic!("return links: {:?}", reports.return_links);
    };
    assert_eq!(report.paired, 1, "{report:?}");

    let pdf_sha =
        super::super::io::sha256_file(&render_path).expect("hash pdf");
    let stored = super::super::source_store::write_store(
        &vault,
        super::super::source_store::StoreWriteParams {
            ref_type: "chat",
            stem: "doc",
            source_bytes: markdown.as_bytes(),
            route: "markdown",
            origin: source.display().to_string(),
            source_note: None,
            source_note_sha256: None,
            source_note_options: None,
            pdf_rel: "lib/chat/doc.pdf".to_string(),
            pdf_sha256: pdf_sha,
            catalog: &reports.code_catalog,
            verified: None,
            audible_snapshot: None,
            video_snapshot: None,
            files: super::catalog_files(&pass),
            source_repo: pass.source_repo.clone(),
        },
    )
    .expect("persist source store");
    let saved = fs::read(vault.join(&stored.pointer)).expect("source.md");
    assert_eq!(saved, markdown.as_bytes(), "source.md matches input");
    let catalog_path = vault
        .join(&stored.pointer)
        .parent()
        .expect("store dir")
        .join("code.json");
    let catalog_raw =
        fs::read_to_string(&catalog_path).expect("read code.json");
    let on_disk: super::super::source_store::StoredCatalog =
        serde_json::from_str(&catalog_raw).expect("parse code.json");
    let disk_urls: Vec<&str> = on_disk
        .links
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|link| link.url.as_str())
        .collect();
    assert!(
        disk_urls.iter().any(|url| *url == extra_uri),
        "{disk_urls:?}"
    );
    assert!(disk_urls.contains(&weekly_uri), "{disk_urls:?}");
    let disk_files = on_disk.files.as_deref().unwrap_or(&[]);
    for target in [
        "../vault/notes/sibling.md",
        "extra.md",
        "weekly.md",
        "gone.md",
        "subdir",
        ".hidden.md",
    ] {
        assert!(
            disk_files.iter().any(|file| file.target == target),
            "code.json files[] records {target}: {disk_files:?}"
        );
    }
    assert!(
        disk_files.iter().any(|file| {
            file.target == ".hidden.md"
                && file.reason.as_deref() == Some("hidden path")
        }),
        "hidden path persisted: {disk_files:?}"
    );
}

#[test]
fn local_links_hostile_fixture_rejects_escapes() {
    if skip_pandoc_xelatex("local links hostile") {
        return;
    }
    let temp = TempDir::new("local-links-hostile");
    let vault = temp.path.join("vault");
    let notes = vault.join("notes");
    fs::create_dir_all(notes.join("sub")).expect("notes");
    git_init(&vault);
    fs::write(notes.join("a.md"), "# A\n").expect("a");
    fs::write(notes.join("sub/a.md"), "# Nested A\n").expect("nested");
    fs::write(notes.join("café.md"), "# Cafe\n").expect("utf8");
    fs::write(notes.join("hello.md"), "# Hello\n").expect("hello");
    fs::write(notes.join("extra.md"), "# Extra\n").expect("extra");
    let outside = temp.path.join("secret.md");
    fs::write(&outside, "secret\n").expect("outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, notes.join("escape.md"))
        .expect("symlink");
    let wrap_label = "This deliberately long extra link label wraps across several PDF lines so every annotation region still opens the same extra.md vault target after the hostile wrap and the gate keeps all of those matching regions";
    let markdown = format!(
        "\
---
bob-return-links: false
---

# Hostile

[dup](a.md) and [nested](sub/a.md) and [cafe](caf%C3%A9.md)
and [encoded](foo%2Fbar.md) and [escape](escape.md) and
[{wrap_label}](extra.md).
"
    );
    let source = notes.join("doc.md");
    fs::write(&source, &markdown).expect("source");
    let frozen = temp.path.join("frozen").join("doc.md");
    fs::create_dir_all(frozen.parent().expect("parent")).expect("frozen dir");
    fs::write(&frozen, &markdown).expect("frozen");
    let pandoc = pandoc_command().expect("pandoc");
    let pass = super::super::local_links::prepare(
        Some(pandoc.as_os_str()),
        &frozen,
        &source,
        &markdown,
        &vault,
        &temp.path.join("scratch"),
    );
    assert!(
        pass.files.iter().any(|file| {
            file.target == "foo%2Fbar.md"
                && file.reason.as_deref()
                    == Some("outside the source repository")
        }),
        "encoded separator: {:?}",
        pass.files
    );
    #[cfg(unix)]
    assert!(
        pass.files.iter().any(|file| {
            file.target == "escape.md"
                && file.reason.as_deref()
                    == Some("outside the source repository")
        }),
        "symlink escape: {:?}",
        pass.files
    );
    assert!(
        pass.files.iter().any(|file| {
            file.target == "caf%C3%A9.md"
                && file.kind == super::super::local_links::FileKind::Vault
        }),
        "utf8: {:?}",
        pass.files
    );
    let mut plan = mermaid_plan(&temp, &source);
    plan.title = "Hostile".to_string();
    plan.source_markdown = Some(markdown.to_string());
    let (layout_default, prose_words) = default_table_settings();
    let mut filters =
        write_render_filters(&temp.path, &layout_default, prose_words)
            .expect("filters");
    filters.local_links = pass.filter.clone();
    let render_path = temp.path.join("hostile.pdf");
    let reports = render_temp_pdf_from(
        &pandoc,
        &plan,
        &render_path,
        &filters,
        None,
        Some(&frozen),
        Some(&vault),
    )
    .expect("render hostile");
    {
        let gate_ctx = super::super::link_gate::GateContext::for_vault(&vault);
        let stats = super::super::link_gate::assert_gate_clean(
            &render_path,
            &gate_ctx,
            4,
        );
        assert!(
            stats.obsidian_open >= 3,
            "hostile vault links kept: {:?}",
            stats
        );
    }
    assert!(!pdf_bytes_contain(&render_path, "/Launch"), "no /Launch");
    assert!(!pdf_bytes_contain(&render_path, "/GoToR"), "no /GoToR");
    let annotations = link_annotation_uris(&render_path);
    let vault_name = vault.file_name().unwrap().to_str().unwrap();
    let extra_uri =
        super::super::note_snapshot::obsidian_uri(vault_name, "notes/extra.md");
    let extra_hits = annotations
        .iter()
        .filter(|(_, uri)| uri == extra_uri.as_str())
        .count();
    assert!(
            extra_hits >= 2,
            "wrapped extra.md spans multiple annotations: {extra_hits} {annotations:?}"
        );
    for (_, uri) in &annotations {
        assert!(
            uri.contains("://") || uri.starts_with('#'),
            "scheme-less uri {uri}"
        );
        assert!(
            !uri.contains("secret"),
            "escaped target must not land: {uri}"
        );
    }
    let _ = reports;
}

fn is_body_empty(text: &str) -> bool {
    let kept: String = text
        .split_whitespace()
        .filter(|token| !token.chars().all(|c| c.is_ascii_digit()))
        .collect::<Vec<_>>()
        .join(" ");
    kept.trim().is_empty()
}

fn find_word<'a>(words: &'a [BboxWord], needle: &str) -> &'a BboxWord {
    words
        .iter()
        .find(|word| word.text == needle)
        .unwrap_or_else(|| panic!("word {needle} missing: {words:?}"))
}

#[test]
fn tall_diagram_shares_page_with_heading_and_stays_in_margin() {
    if skip_pandoc_xelatex("tall diagram fit") {
        return;
    }
    let temp = TempDir::new("tall-fit");
    let (render_path, _) =
        render_tall_pdf(&temp, &tall_heading_source(), "tall");
    let pages = page_count(&render_path);
    assert!(pages >= 2, "fixture must span pages: {pages}");
    for page in 1..=pages {
        let text = page_text(&render_path, page);
        assert!(
            !is_body_empty(&text),
            "page {page} must not be body-empty: {text:?}"
        );
    }
    let mut heading_page = 0;
    let mut pill_page = 0;
    let mut top_page = 0;
    let mut bottom_page = 0;
    for page in 1..=pages {
        let text = page_text(&render_path, page);
        if text.contains("Data model") {
            heading_page = page;
        }
        if text.contains('↩') && pill_page == 0 {
            pill_page = page;
        }
        if text.contains("diagramtop") {
            top_page = page;
        }
        if text.contains("diagrambottom") {
            bottom_page = page;
        }
    }
    assert_ne!(heading_page, 0, "heading must render");
    assert_ne!(pill_page, 0, "return pill must render");
    assert_ne!(top_page, 0, "diagramtop must render");
    assert_ne!(bottom_page, 0, "diagrambottom must render");
    assert_eq!(heading_page, pill_page, "heading and pill share a page");
    assert_eq!(
        heading_page, top_page,
        "heading and diagram top share a page"
    );
    assert_eq!(
        heading_page, bottom_page,
        "heading and diagram bottom share a page"
    );
    let words = bbox_words(&render_path, heading_page);
    let top = find_word(&words, "diagramtop");
    let bottom = find_word(&words, "diagrambottom");
    let margin_line = LETTER_HEIGHT_PT - GENERIC_MARGIN_IN * PT_PER_IN;
    assert!(
        bottom.y_max <= margin_line + 1.0,
        "diagrambottom above the margin line ({}): yMax={}",
        margin_line,
        bottom.y_max
    );
    let rendered_gap = (top.y_min - bottom.y_min).abs();
    let fixture_gap = TALL_HEIGHT_PT - 25.0;
    let expected = fixture_gap
        * super::super::diagrams::FIT_HEIGHT_BUDGET
        * GENERIC_DIAGRAM_TEXT_HEIGHT_PT
        / TALL_HEIGHT_PT;
    assert!(
            (rendered_gap - expected).abs() < 8.0,
            "diagram scaled to the budget: rendered {rendered_gap} vs expected {expected}"
        );
}

#[test]
fn tall_diagram_opt_out_shares_page_without_pills() {
    if skip_pandoc_xelatex("tall diagram opt-out") {
        return;
    }
    let temp = TempDir::new("tall-opt-out");
    let (render_path, _) =
        render_tall_pdf(&temp, &tall_heading_opt_out_source(), "tall-opt-out");
    let pages = page_count(&render_path);
    for page in 1..=pages {
        let text = page_text(&render_path, page);
        assert!(
            !is_body_empty(&text),
            "page {page} must not be body-empty: {text:?}"
        );
    }
    let mut heading_page = 0;
    let mut top_page = 0;
    let mut bottom_page = 0;
    for page in 1..=pages {
        let text = page_text(&render_path, page);
        if text.contains("Data model") {
            heading_page = page;
        }
        if text.contains("diagramtop") {
            top_page = page;
        }
        if text.contains("diagrambottom") {
            bottom_page = page;
        }
    }
    assert_ne!(heading_page, 0, "heading must render");
    assert_ne!(top_page, 0, "diagramtop must render");
    assert_ne!(bottom_page, 0, "diagrambottom must render");
    assert_eq!(
        heading_page, top_page,
        "heading and diagram top share a page"
    );
    assert_eq!(
        heading_page, bottom_page,
        "heading and diagram bottom share a page"
    );
    let words = bbox_words(&render_path, heading_page);
    let bottom = find_word(&words, "diagrambottom");
    let margin_line = LETTER_HEIGHT_PT - GENERIC_MARGIN_IN * PT_PER_IN;
    assert!(
        bottom.y_max <= margin_line + 1.0,
        "diagrambottom above the margin line ({}): yMax={}",
        margin_line,
        bottom.y_max
    );
}

#[test]
fn tall_anchored_figure_div_shares_page_and_keeps_destinations() {
    if skip_pandoc_xelatex("tall figure div") {
        return;
    }
    let temp = TempDir::new("tall-div");
    let mut source = String::from(
            "# Figure Exercise\n\n[go to figure](#figure-tall) and [again](#figure-tall) open the exercise.\n\n",
        );
    for i in 0..8 {
        source.push_str(&format!(
                "Filler paragraph {i} pads the exercise so the anchored figure starts low on a page and page labels vary across the render.\n\n"
            ));
    }
    source.push_str(&format!(
            "<div id=\"figure-tall\">\n\n```mermaid\n{TALL_FLOW}```\n\nFigure caption inside the anchored div.\n\n</div>\n"
        ));
    let source_path = temp.path.join("div.md");
    fs::write(&source_path, &source).expect("write div source");
    let pandoc = pandoc_command().expect("pandoc checked above");
    let id = collected_flow_id(
        &pandoc,
        &source_path,
        &temp.path.join("div-collect"),
    );
    let pdf = temp.path.join("div-fig.pdf");
    super::super::diagrams::write_sized_pdf(
        &pdf,
        TALL_WIDTH_PT,
        TALL_HEIGHT_PT,
    );
    let results_path = temp.path.join("div-results.json");
    let mut diagrams = std::collections::BTreeMap::new();
    diagrams.insert(
        id,
        super::super::diagrams::DiagramOutcome::Pdf {
            pdf: pdf.display().to_string(),
        },
    );
    super::super::diagrams::write_results(
        &results_path,
        &super::super::diagrams::DiagramResults {
            diagrams,
            fallback_error: None,
        },
    )
    .expect("write div results");
    let swap = temp.path.join("div-diagrams.lua");
    fs::write(&swap, super::super::diagrams::SWAP_FILTER).expect("write swap");
    let plan = mermaid_plan(&temp, &source_path);
    let render_path = render_temp_path(&plan.target).expect("render path");
    let filters = filters_with_optional_diagrams(
        &temp.path,
        Some(super::super::diagrams::DiagramFilter {
            filter: swap,
            results: results_path,
        }),
    );
    let outcome = render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
        .expect("render div PDF");
    let super::super::return_links::ReportOutcome::Report(report) =
        &outcome.return_links
    else {
        panic!("div render must write a return-link report: {outcome:?}");
    };
    assert!(report.paired >= 2, "two div links pair: {report:?}");
    let document = lopdf::Document::load(&render_path).expect("load div PDF");
    let dests = named_dest_pages(&document);
    for name in goto_dest_names(&document) {
        if let Some(target) = name.strip_prefix(&report.prefix) {
            assert!(
                dests.contains_key(&name),
                "return link {target} resolves to a named destination"
            );
        }
    }
    let pages = page_count(&render_path);
    for page in 1..=pages {
        let text = page_text(&render_path, page);
        assert!(
            !is_body_empty(&text),
            "page {page} must not be body-empty: {text:?}"
        );
    }
    let mut pill_page = 0;
    let mut top_page = 0;
    for page in 1..=pages {
        let text = page_text(&render_path, page);
        if text.contains('↩') && pill_page == 0 {
            pill_page = page;
        }
        if text.contains("diagramtop") {
            top_page = page;
        }
    }
    assert_ne!(pill_page, 0, "div pills must render");
    assert_ne!(top_page, 0, "diagramtop must render");
    assert_eq!(pill_page, top_page, "pills and diagramtop share a page");
    let words = bbox_words(&render_path, top_page);
    let bottom = find_word(&words, "diagrambottom");
    let margin_line = LETTER_HEIGHT_PT - GENERIC_MARGIN_IN * PT_PER_IN;
    assert!(
        bottom.y_max <= margin_line + 1.0,
        "diagrambottom above the margin line ({}): yMax={}",
        margin_line,
        bottom.y_max
    );
}

#[test]
fn short_diagram_prints_at_natural_size() {
    if skip_pandoc_xelatex("short diagram natural") {
        return;
    }
    let temp = TempDir::new("short-natural");
    let source = temp.path.join("doc.md");
    fs::write(&source, mermaid_markdown()).expect("write source");
    let pandoc = pandoc_command().expect("pandoc checked above");
    let id = collected_flow_id(&pandoc, &source, &temp.path.join("collect"));
    let pdf = temp.path.join("fig.pdf");
    super::super::diagrams::write_one_page_pdf(&pdf);
    let fixture_words = bbox_words(&pdf, 1);
    let fixture = find_word(&fixture_words, "diagram");
    let fixture_height = fixture.y_max - fixture.y_min;
    let results_path = temp.path.join("results.json");
    let mut diagrams = std::collections::BTreeMap::new();
    diagrams.insert(
        id,
        super::super::diagrams::DiagramOutcome::Pdf {
            pdf: pdf.display().to_string(),
        },
    );
    super::super::diagrams::write_results(
        &results_path,
        &super::super::diagrams::DiagramResults {
            diagrams,
            fallback_error: None,
        },
    )
    .expect("write results");
    let swap = temp.path.join("diagrams.lua");
    fs::write(&swap, super::super::diagrams::SWAP_FILTER).expect("write swap");
    let plan = mermaid_plan(&temp, &source);
    let render_path = render_temp_path(&plan.target).expect("render path");
    let filters = filters_with_optional_diagrams(
        &temp.path,
        Some(super::super::diagrams::DiagramFilter {
            filter: swap,
            results: results_path,
        }),
    );
    render_temp_pdf(&pandoc, &plan, &render_path, &filters, None)
        .expect("render short PDF");
    let pages = page_count(&render_path);
    let mut found = None;
    for page in 1..=pages {
        let words = bbox_words(&render_path, page);
        if let Some(word) = words.iter().find(|w| w.text == "diagram") {
            found = Some(word.clone());
            break;
        }
    }
    let rendered = found.expect("diagram label must render");
    let rendered_height = rendered.y_max - rendered.y_min;
    assert!(
            (rendered_height - fixture_height).abs() < 2.0,
            "short diagram not scaled: rendered {rendered_height} vs natural {fixture_height}"
        );
}

#[cfg(unix)]
fn render_svg_guard_case(name: &str, has_sibling: bool) {
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
        0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
        0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00,
        0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x38, 0xD3, 0xD1, 0x01,
        0x00, 0x04, 0x00, 0x01, 0xDD, 0x34, 0xAF, 0x0D, 0xFB, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    if skip_pandoc_xelatex(name) {
        return;
    }
    let temp = TempDir::new(name);
    let source = temp.path.join("doc.md");
    fs::write(
        &source,
        "# SVG image\n\n![Figure caption](figure.svg){width=40%}\n",
    )
    .expect("write source");
    if has_sibling {
        fs::write(temp.path.join("figure.png"), PNG)
            .expect("write sibling PNG");
    }
    let pandoc = pandoc_command().expect("pandoc checked above");
    let pandoc = pandoc_without_rsvg_convert(&temp, &pandoc);
    let plan = mermaid_plan(&temp, &source);
    let render_path = temp.path.join("render.pdf");
    let filters = filters_with_optional_diagrams(&temp.path, None);
    let reports = render_temp_pdf_from(
        pandoc.as_os_str(),
        &plan,
        &render_path,
        &filters,
        None,
        None,
        None,
    )
    .expect(
        "SVG guard must keep the PDF render successful without rsvg-convert",
    );
    assert!(render_path.is_file(), "PDF was not written");
    assert!(page_count(&render_path) > 0, "PDF has no pages");
    let super::super::image_guard::ReportOutcome::Report(report) =
        reports.image_guard
    else {
        panic!("image guard must write a report: {reports:?}");
    };
    assert_eq!(report.images.len(), 1);
    if has_sibling {
        assert_eq!(report.images[0].outcome, "sibling");
        assert_eq!(report.images[0].replacement, "figure.png");
    } else {
        assert_eq!(report.images[0].outcome, "placeholder");
        assert!(pdf_haystack(&render_path).contains("Image not printable"));
    }
}

#[cfg(unix)]
#[test]
fn svg_with_sibling_png_renders_when_rsvg_convert_is_hidden() {
    render_svg_guard_case("svg-sibling-no-rsvg", true);
}

#[cfg(unix)]
#[test]
fn svg_without_sibling_renders_placeholder_when_rsvg_convert_is_hidden() {
    render_svg_guard_case("svg-placeholder-no-rsvg", false);
}

#[test]
fn table_layout_filter_runs_first_on_generic_route() {
    let temp = TempDir::new("diagrams-generic-first");
    let calls = temp.path.join("calls.log");
    let fake_pandoc = temp.path.join("fake-pandoc");
    write_executable(
            &fake_pandoc,
            &format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"PANDOC-ARG:$a\" >> \"{}\"; done\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do if [ \"$prev\" = \"-o\" ]; then out=\"$a\"; fi; prev=\"$a\"; done\nprintf '%%PDF-1.4\\n%%EOF\\n' > \"$out\"\nexit 0\n",
                calls.display()
            ),
        );
    let source = temp.path.join("doc.md");
    fs::write(&source, mermaid_markdown()).expect("write source");
    let plan = mermaid_plan(&temp, &source);
    let render_path = temp.path.join("render.pdf");
    let swap = temp.path.join("diagrams.lua");
    fs::write(&swap, "-- swap").expect("write swap");
    let results = temp.path.join("results.json");
    fs::write(&results, "{}").expect("write results");
    let filters = filters_with_optional_diagrams(
        &temp.path,
        Some(super::super::diagrams::DiagramFilter {
            filter: swap,
            results,
        }),
    );
    render_temp_pdf_from(
        fake_pandoc.as_os_str(),
        &plan,
        &render_path,
        &filters,
        None,
        None,
        None,
    )
    .expect("fake render");
    let log = fs::read_to_string(&calls).expect("calls log");
    let tables = log.find("table-layout.lua").expect("table-layout filter");
    let catalog = log.find("code-catalog.lua").expect("catalog filter");
    let diagrams = log.find("diagrams.lua").expect("diagrams filter");
    let image_guard = log.find("image-guard.lua").expect("image guard");
    let cb = log.find("code-break.lua").expect("code-break");
    let rl = log.find("return-links.lua").expect("return-links");
    assert!(
        tables < catalog
            && catalog < diagrams
            && diagrams < image_guard
            && image_guard < cb
            && cb < rl,
        "table-layout filter first: {log}"
    );
    assert!(
        log.contains("bob-diagrams-results="),
        "results metadata: {log}"
    );
    // `code_blocks.tex` uses `framed`, which the callout header loads.
    let callout_header = log
        .find("% Shared callout renderer")
        .expect("callout header");
    let code_header = log
        .find("% bob ref create: page-safe code blocks")
        .expect("code-block header");
    assert!(callout_header < code_header, "header order: {log}");
}

const TABLE_PROSE_CELL: &str =
    "one two three four five six seven eight nine ten eleven twelve";

fn table_fixture_markdown() -> String {
    format!(
            "# Tables\n\n\
             A [return](#tables) target stays.\n\n\
             | Name | Notes |\n\
             |---|---|\n\
             | Harbor | {TABLE_PROSE_CELL} with a [return](#tables) link |\n\
             | Crane | {TABLE_PROSE_CELL} with a [site](https://example.com/crane) link |\n\n\
             | A | B |\n\
             |---|---|\n\
             | 1 | 2 |\n\
             | 3 | 4 |\n"
        )
}

struct TableLatexRun {
    latex: String,
    report: super::super::table_layout::Report,
}

fn render_table_fixture_latex(
    test_name: &str,
    markdown: &str,
) -> Option<TableLatexRun> {
    let pandoc = pandoc_command()?;
    let temp = TempDir::new(test_name);
    let (layout_default, prose_words) = default_table_settings();
    let filters =
        write_render_filters(&temp.path, &layout_default, prose_words)
            .expect("write filters");
    let source = temp.path.join("doc.md");
    fs::write(&source, markdown).expect("write source");
    let output = Command::new(&pandoc)
        .arg(&source)
        .arg("-f")
        .arg(super::super::code_catalog::MARKDOWN_PANDOC_READER)
        .arg("-t")
        .arg("latex")
        .arg("--lua-filter")
        .arg(&filters.table_layout)
        .arg("--lua-filter")
        .arg(&filters.code_catalog)
        .arg("--lua-filter")
        .arg(&filters.code_break)
        .arg("--lua-filter")
        .arg(&filters.return_links)
        .arg("--lua-filter")
        .arg(&filters.code_catalog_report_filter)
        .arg("--metadata")
        .arg("title=Tables")
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::return_links::REPORT_METADATA_KEY,
            filters.report.display()
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::code_catalog::REPORT_METADATA_KEY,
            filters.code_catalog_report.display()
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::table_layout::TABLES_DEFAULT_METADATA_KEY,
            filters.layout_default
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::table_layout::PROSE_WORDS_METADATA_KEY,
            filters.prose_words
        ))
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            super::super::table_layout::REPORT_METADATA_KEY,
            filters.table_layout_report.display()
        ))
        .output()
        .expect("run pandoc");
    assert!(
        output.status.success(),
        "pandoc failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let latex = String::from_utf8_lossy(&output.stdout).into_owned();
    let super::super::table_layout::ReportOutcome::Report(report) =
        super::super::table_layout::read_report(&filters.table_layout_report)
    else {
        panic!("chain must write a table-layout report");
    };
    Some(TableLatexRun { latex, report })
}

#[test]
fn table_layout_chain_records_prose_table_and_keeps_return_pills() {
    let Some(run) =
        render_table_fixture_latex("table-latex", &table_fixture_markdown())
    else {
        eprintln!("skipping table latex test: pandoc is required");
        return;
    };
    assert!(
        run.latex.contains("BobTableRecords"),
        "prose table becomes records: {}",
        run.latex
    );
    assert_eq!(
        run.latex.matches("\\begin{longtable}").count(),
        1,
        "only the data table stays a longtable"
    );
    assert!(
        run.latex.contains("\\BobBacklinks"),
        "the # link target keeps its return-pill row"
    );
    assert!(
        run.latex.contains("\\BobReturnAnchor{bob:ret:"),
        "the # link in the prose cell keeps its return anchor"
    );
    assert!(
        RETURN_TAG_GLYPHS
            .chars()
            .any(|glyph| run.latex.contains(glyph)),
        "the # link in the prose cell keeps its raised tag"
    );
    assert_eq!(run.report.tables, 2);
    assert_eq!(run.report.records, 1);
    assert_eq!(run.report.grids, 1);
    assert_eq!(
        super::super::table_layout::tables_line(&run.report),
        Some("tables: 1 record · 1 grid".to_string())
    );
}

#[test]
fn table_layout_chain_honors_frontmatter_grid_override() {
    if pandoc_command().is_none() {
        eprintln!("skipping table override test: pandoc is required");
        return;
    }
    let markdown =
        format!("---\nbob-tables: grid\n---\n\n{}", table_fixture_markdown());
    let Some(run) = render_table_fixture_latex("table-override", &markdown)
    else {
        eprintln!("skipping table override test: pandoc is required");
        return;
    };
    assert!(
        !run.latex.contains("BobTableRecords"),
        "frontmatter grid keeps the prose table a grid"
    );
    assert_eq!(
        run.latex.matches("\\begin{longtable}").count(),
        2,
        "both tables stay longtables"
    );
    assert_eq!(run.report.records, 0);
    assert_eq!(run.report.grids, 2);
    assert_eq!(
        super::super::table_layout::tables_line(&run.report),
        Some("tables: 0 records · 2 grids".to_string())
    );
}

#[test]
fn table_layout_full_render_keeps_catalog_and_return_contracts() {
    if skip_pandoc_xelatex("table full render") {
        return;
    }
    let temp = TempDir::new("table-full-render");
    let markdown = format!(
        "{}\n```rust\nfn main() {{}}\n```\n",
        table_fixture_markdown()
    );
    let source = temp.path.join("doc.md");
    fs::write(&source, "# Tables\n").expect("write source");
    let mut plan = mermaid_plan(&temp, &source);
    plan.title = "Tables".to_string();
    let frozen = temp.path.join("frozen").join("tables.md");
    fs::create_dir_all(frozen.parent().expect("frozen parent"))
        .expect("frozen dir");
    fs::write(&frozen, &markdown).expect("write frozen tables");
    let pandoc = pandoc_command().expect("pandoc checked above");
    let (layout_default, prose_words) = default_table_settings();
    let filters =
        write_render_filters(&temp.path, &layout_default, prose_words)
            .expect("write filters");
    let render_path = temp.path.join("tables.pdf");
    let reports = render_temp_pdf_from(
        &pandoc,
        &plan,
        &render_path,
        &filters,
        None,
        Some(&frozen),
        None,
    )
    .expect("render tables PDF");
    let super::super::table_layout::ReportOutcome::Report(table_report) =
        &reports.table_layout
    else {
        panic!(
            "render must write a table-layout report: {:?}",
            reports.table_layout
        );
    };
    assert_eq!(table_report.tables, 2);
    assert_eq!(table_report.records, 1);
    assert_eq!(table_report.grids, 1);
    let super::super::return_links::ReportOutcome::Report(link_report) =
        &reports.return_links
    else {
        panic!(
            "render must write a return-link report: {:?}",
            reports.return_links
        );
    };
    assert!(
        link_report.paired >= 1,
        "the # link in the prose cell still pairs: {link_report:?}"
    );
    let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
        &reports.code_catalog
    else {
        panic!("render should produce a link catalog: {reports:?}");
    };
    let links = catalog.links.as_deref().expect("links recorded");
    let crane: Vec<_> = links
        .iter()
        .filter(|link| link.url == "https://example.com/crane")
        .collect();
    assert_eq!(crane.len(), 1, "prose-cell URI link recorded");
    assert!(
        crane[0].page.is_some(),
        "prose-cell URI link lands with a page: {:?}",
        crane[0]
    );
    assert_eq!(catalog.blocks.len(), 1);
    assert!(
        catalog.blocks[0].page.is_some(),
        "code block keeps its catalog page"
    );
    let text = pdf_haystack(&render_path);
    assert!(
        text.contains("Harbor"),
        "record lead-in text renders: {text}"
    );
    assert!(
        text.contains("eleven twelve"),
        "prose cell text renders: {text}"
    );
    assert!(
        text.contains('↩'),
        "the # link in the prose cell keeps its return pill: {text}"
    );
}

fn callout_gallery_markdown() -> String {
    let mut out = String::from("# Callout gallery\n\n");
    out.push_str(
        "> [!note] Nothing can page you yet\n>\n> Pager duty stays quiet.\n\n",
    );
    out.push_str(
        "> [!tip] Use `bob ref` *now*\n>\n> Body keeps code and emphasis.\n\n",
    );
    out.push_str("> [!warning]\n> - first\n> - second\n\n");
    for kind in [
        "info",
        "todo",
        "abstract",
        "summary",
        "tldr",
        "hint",
        "success",
        "check",
        "done",
        "question",
        "help",
        "faq",
        "attention",
        "danger",
        "error",
        "failure",
        "fail",
        "missing",
        "bug",
        "example",
        "quote",
        "cite",
    ] {
        out.push_str(&format!(
            "> [!{kind}] Kind {kind}\n>\n> Body for {kind}.\n\n"
        ));
    }
    out.push_str("> [!important] Big\n>\n> Purple alert.\n\n");
    out.push_str("> [!caution] Care\n>\n> Red alert.\n\n");
    out.push_str("> [!agent] Custom work\n>\n> Gray box.\n\n");
    out.push_str(
        "> [!note] Outer\n>\n> > [!tip] Inner\n> >\n> > Deep.\n>\n> Out.\n\n",
    );
    out.push_str("> [!note] Banner only\n\n");
    out.push_str(
        "> [!note] With heading\n>\n> # Inside\n>\n> Body after subhead.\n\n",
    );
    out.push_str(
            "> [!example] Code and table\n>\n> ```rust\n> fn main() {}\n> ```\n>\n> | A | B |\n> |---|---|\n> | one | two |\n\n",
        );
    out.push_str(
            "> [!note] With image\n>\n> ![](img_test.png)\n>\n> Body after image.\n\n",
        );
    out.push_str(
            "> [!quote] Footnote box\n>\n> Note with a footnote.[^1]\n>\n> [^1]: Footnote inside a callout.\n\n",
        );
    out.push_str("> [!warning] Long crossing\n>\n");
    for i in 1..=90 {
        out.push_str(&format!("> Filling paragraph {i} keeps the box splitting across pages.\n>\n"));
    }
    out.push_str("> End of the long box.\n\n");
    out.push_str("Plain paragraph after callouts.\n");
    out
}

#[test]
fn callout_full_render_splits_and_keeps_content() {
    if skip_pandoc_xelatex("callout full render") {
        return;
    }
    let temp = TempDir::new("callout-full-render");
    let markdown = callout_gallery_markdown();
    let source = temp.path.join("doc.md");
    fs::write(&source, &markdown).expect("write source");
    // One-pixel PNG for the image-inside-callout case.
    const PIXEL: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0,
        1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68,
        65, 84, 120, 218, 99, 252, 207, 192, 80, 15, 0, 4, 133, 1, 128, 132,
        169, 140, 33, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    fs::write(temp.path.join("img_test.png"), PIXEL).expect("write pixel");
    let mut plan = mermaid_plan(&temp, &source);
    plan.title = "Callouts".to_string();
    plan.source = source.display().to_string();
    plan.source_markdown = Some(markdown.clone());
    let frozen = freeze_markdown_source(&plan, &temp.path.join("scratch"))
        .expect("freeze callout source");
    // Frozen carries the header projection; the plan keeps original bytes.
    let frozen_text =
        fs::read_to_string(&frozen).expect("read frozen callout source");
    assert!(
        frozen_text.contains(">\n> - first"),
        "list body must split off the header: {frozen_text}"
    );
    assert!(
        plan.source_markdown.as_deref() == Some(markdown.as_str()),
        "plan keeps the author's original bytes"
    );
    let pandoc = pandoc_command().expect("pandoc checked above");
    let (layout_default, prose_words) = default_table_settings();
    let filters =
        write_render_filters(&temp.path, &layout_default, prose_words)
            .expect("write filters");
    assert!(
        temp.path.join("callouts.lua").is_file(),
        "generic filters must include the callout pass"
    );
    let render_path = temp.path.join("callouts.pdf");
    let reports = render_temp_pdf_from(
        &pandoc,
        &plan,
        &render_path,
        &filters,
        None,
        Some(&frozen),
        None,
    )
    .expect("render callout PDF");
    let text = pdf_haystack(&render_path);
    if let Ok(dump) = env::var("BOB_CALLOUT_DUMP") {
        let _ = fs::copy(&render_path, dump);
    }
    for needle in [
        "Nothing can page you yet",
        "Pager duty stays quiet",
        "Banner only",
        "Inside",
        "Footnote inside a callout",
        "End of the long box",
        "one",
        "two",
    ] {
        assert!(
            text.contains(needle),
            "callout text renders ({needle}): {text}"
        );
    }
    assert!(!text.contains("[!"), "no callout marker leaks: {text}");
    let pages = lopdf::Document::load(&render_path)
        .map(|doc| doc.get_pages().len())
        .unwrap_or(0);
    assert!(
        pages >= 2,
        "long callout must span two pages (got {pages}): {text}"
    );
    let super::super::code_catalog::CatalogOutcome::Catalog(catalog) =
        &reports.code_catalog
    else {
        panic!("render should produce a code catalog: {reports:?}");
    };
    assert!(
        !catalog.blocks.is_empty(),
        "code block inside a callout stays in the catalog"
    );
    assert!(
        catalog.blocks[0].page.is_some(),
        "code block inside a callout keeps its page"
    );
}
