//! Parser and tag unit tests.
use super::*;

#[test]
fn task_tag_matches_tasks_plugin_boundaries() {
    assert!(contains_task_tag("#task"));
    assert!(contains_task_tag("prefix (#task)"));
    assert!(contains_task_tag("[#task]"));
    assert!(contains_task_tag("#task:"));
    assert!(contains_task_tag("#task,"));

    assert!(!contains_task_tag("prefix#task"));
    assert!(!contains_task_tag("#taskish"));
    assert!(!contains_task_tag("task #task/sub"));
}

#[test]
fn wikilink_target_extracts_normalized_note_names() {
    assert_eq!(wikilink_target("[[Bob]]").as_deref(), Some("bob"));
    assert_eq!(wikilink_target("\"[[Bob]]\"").as_deref(), Some("bob"));
    assert_eq!(wikilink_target("'[[Bob]]'").as_deref(), Some("bob"));
    assert_eq!(
        wikilink_target("[[projects/Bob|Alias]]").as_deref(),
        Some("bob")
    );
    assert_eq!(
        wikilink_target("[[projects/Bob#Heading]]").as_deref(),
        Some("bob")
    );
    assert_eq!(
        wikilink_target("[[projects/Bob#^block]]").as_deref(),
        Some("bob")
    );
    assert_eq!(
        wikilink_target("[[Projects/Bob#Heading|Alias]]").as_deref(),
        Some("bob")
    );

    assert_eq!(wikilink_target("Bob"), None);
    assert_eq!(wikilink_target("[[]]"), None);
    assert_eq!(wikilink_target("[[folder/]]"), None);
}

#[test]
fn project_parser_accepts_project_type_variants_and_counts_tasks() {
    let contents = r#"---
type: "[[project]]"
status: wip
---
- [ ] #task #prj Finish the project #hide ^prj
- [ ] #task shown one
- [/] #task shown in progress
- [*] #task shown next
- [ ] #task legacy priority is shown [p::1]
- [ ] #task hidden helper #hide
- [x] #task finished
- [-] #task canceled
- [ ] #taskish not a task
"#;
    let mut issues = Vec::new();
    let project = parse_project(Path::new("Alpha.md"), contents, &mut issues)
        .expect("project note");

    assert!(issues.is_empty());
    assert_eq!(project.status, ProjectStatus::Wip);
    assert_eq!(project.open_task_count, 6);
    assert_eq!(project.open_unhidden_count, 4);
    assert_eq!(project.prj_task.state, PrjTaskState::Open);
    assert!(project.prj_task.hidden);
    assert_eq!(project.prj_task.description, "Finish the project");
    assert_eq!(project.link_name, "alpha");
    assert_eq!(project.link_stem, "Alpha");
}

#[test]
fn prj_tag_is_token_bounded_and_does_not_match_prj_is_blocked() {
    assert!(contains_tag("#prj", PROJECT_TASK_TAG));
    assert!(contains_tag(" #prj ", PROJECT_TASK_TAG));
    assert!(contains_tag("(#prj)", PROJECT_TASK_TAG));
    assert!(!contains_tag("#prj_is_blocked", PROJECT_TASK_TAG));
    assert!(!contains_tag("#prjish", PROJECT_TASK_TAG));
    assert!(!contains_tag("prefix#prj", PROJECT_TASK_TAG));
    assert!(contains_tag("#prj_is_blocked", PROJECT_BLOCKED_TAG));
    assert!(!contains_tag("#prj", PROJECT_BLOCKED_TAG));
    assert_eq!(
        task_description(
            "#task #prj Ship the outcome #prj_is_blocked #hide ^prj"
        ),
        "Ship the outcome"
    );
}

#[test]
fn project_parser_accepts_prj_tag_and_strips_it_from_description() {
    let mut issues = Vec::new();
    let tagged = parse_project(
        Path::new("Tagged.md"),
        "---\ntype: [[project]]\n---\n- [ ] #task #prj Ship the outcome #hide ^prj\n",
        &mut issues,
    )
    .expect("project note");
    assert!(issues.is_empty());
    assert_eq!(tagged.prj_task.state, PrjTaskState::Open);
    assert!(tagged.prj_task.hidden);
    assert_eq!(tagged.prj_task.description, "Ship the outcome");

    // Legacy lines without #prj remain valid and parse identically.
    let legacy = parse_project(
        Path::new("Legacy.md"),
        "---\ntype: [[project]]\n---\n- [ ] #task Ship the outcome #hide ^prj\n",
        &mut issues,
    )
    .expect("project note");
    assert!(issues.is_empty());
    assert_eq!(legacy.prj_task.state, PrjTaskState::Open);
    assert_eq!(legacy.prj_task.description, "Ship the outcome");
}

#[test]
fn project_parser_reads_parent_wikilink_target() {
    let project = parse_clean_project(
        "Projects/Child.md",
        "---\ntype: [[project]]\nparent: \"[[Areas/Parent#Now|Parent alias]]\"\n---\n- [ ] #task Ship #hide ^prj\n",
    );

    assert_eq!(project.name, "Projects/Child");
    assert_eq!(project.link_name, "child");
    assert_eq!(project.parent_target.as_deref(), Some("parent"));
}

#[test]
fn project_parser_accepts_bare_project_type_and_prj_states() {
    let mut issues = Vec::new();
    let done = parse_project(
        Path::new("Done.md"),
        "---\ntype: [[project]]\nstatus: done\n---\n- [X] #task Ship #hide ^prj\n",
        &mut issues,
    )
    .expect("bare project note");
    assert_eq!(done.status, ProjectStatus::Done);
    assert_eq!(done.prj_task.state, PrjTaskState::Done);

    let canceled = parse_project(
        Path::new("Canceled.md"),
        "---\ntype: [[project]]\nstatus: canceled\n---\n- [-] #task Stop #hide ^prj\n",
        &mut issues,
    )
    .expect("canceled project note");
    assert_eq!(canceled.prj_task.state, PrjTaskState::Canceled);
    assert!(issues.is_empty());
}

#[test]
fn project_parser_records_scheduled_and_placeholder_prj() {
    let contents = format!(
        "---\ntype: [[project]]\n---\n- [ ] #task {PLACEHOLDER_CRITERIA} #hide [scheduled::2026-06-11] ^prj\n"
    );
    let mut issues = Vec::new();
    let project =
        parse_project(Path::new("Placeholder.md"), &contents, &mut issues)
            .expect("project note");

    assert!(issues.is_empty());
    assert_eq!(project.prj_task.state, PrjTaskState::Open);
    assert_eq!(project.prj_task.scheduled.as_deref(), Some("2026-06-11"));
    assert!(project.prj_task.hidden);
    assert!(project.prj_task.placeholder);
    assert_eq!(project.prj_task.column(&Styler::plain()), "placeholder");
}

#[test]
fn project_parser_marks_unprioritized_prj_as_on_dash() {
    let mut issues = Vec::new();
    let project = parse_project(
        Path::new("OnDash.md"),
        "---\ntype: [[project]]\n---\n- [ ] #task Ship ^prj\n",
        &mut issues,
    )
    .expect("project note");

    assert!(issues.is_empty());
    assert!(!project.prj_task.hidden);
    assert_eq!(project.prj_task.column(&Styler::plain()), "on dash");
}

#[test]
fn project_parser_reports_malformed_and_multiple_prj_lines() {
    let mut issues = Vec::new();
    let malformed = parse_project(
        Path::new("Malformed.md"),
        "---\ntype: [[project]]\n---\nComplete this ^prj\n",
        &mut issues,
    )
    .expect("project note");
    assert_eq!(malformed.prj_task.state, PrjTaskState::Malformed);
    assert!(issues[0].message.contains("malformed ^prj task"));

    issues.clear();
    let multiple = parse_project(
        Path::new("Multiple.md"),
        "---\ntype: [[project]]\n---\n- [ ] #task One #hide ^prj\n- [ ] #task Two #hide ^prj\n",
        &mut issues,
    )
    .expect("project note");
    assert_eq!(multiple.prj_task.state, PrjTaskState::Multiple);
    assert!(issues[0].message.contains("multiple ^prj tasks"));
}

#[test]
fn parse_frontmatter_strips_a_leading_bom() {
    let frontmatter = parse_frontmatter(
        "\u{feff}---\ntype: [[project]]\nstatus: wip\n---\n# Body\n",
    )
    .expect("BOM-prefixed typed notes still parse");
    assert!(frontmatter_is_project(&frontmatter));
    assert!(!frontmatter_is_area(&frontmatter));
}

#[test]
fn type_forms_all_match_project_and_area() {
    // R11: every type form is eligible in both Rust and JS.
    for contents in [
        "---\ntype: \"[[project]]\"\n---\n",
        "---\ntype: '[[area]]'\n---\n",
        "---\ntype: [[project]]\n---\n",
        "---\ntype: [\"[[area]]\"]\n---\n",
        "---\ntype: ['[[project]]']\n---\n",
        "---\ntype:\n  - \"[[project]]\"\n---\n",
        "---\ntype:\n  - '[[area]]'\n---\n",
    ] {
        let frontmatter =
            parse_frontmatter(contents).expect("frontmatter parses");
        let is_project = frontmatter_is_project(&frontmatter);
        let is_area = frontmatter_is_area(&frontmatter);
        assert!(
            is_project || is_area,
            "type form should match: {contents:?}"
        );
    }
    let project_list = parse_frontmatter("---\ntype: [\"[[project]]\"]\n---\n")
        .expect("flow list parses");
    assert!(frontmatter_is_project(&project_list));
    assert!(!frontmatter_is_area(&project_list));
    let block_area = parse_frontmatter("---\ntype:\n  - \"[[area]]\"\n---\n")
        .expect("block list parses");
    assert!(frontmatter_is_area(&block_area));
    assert!(!frontmatter_is_project(&block_area));
}

#[test]
fn type_forms_match_prose_and_keep_project_area() {
    for contents in [
        "---\ntype: \"[[article]]\"\n---\n",
        "---\ntype: '[[article]]'\n---\n",
        "---\ntype: [[article]]\n---\n",
        "---\ntype: [\"[[article]]\"]\n---\n",
        "---\ntype: ['[[article]]']\n---\n",
        "---\ntype: [[\"article\"]]\n---\n",
        "---\ntype:\n  - \"[[article]]\"\n---\n",
        "---\ntype:\n  - '[[article]]'\n---\n",
        "---\ntype: \"[[prose]]\"\n---\n",
        "---\ntype: '[[prose]]'\n---\n",
        "---\ntype: [[prose]]\n---\n",
        "---\ntype: [\"[[prose]]\"]\n---\n",
        "---\ntype: ['[[prose]]']\n---\n",
        "---\ntype: [[\"prose\"]]\n---\n",
        "---\ntype:\n  - \"[[prose]]\"\n---\n",
        "---\ntype:\n  - '[[prose]]'\n---\n",
    ] {
        let frontmatter =
            parse_frontmatter(contents).expect("frontmatter parses");
        assert!(
            frontmatter_is_prose(&frontmatter),
            "prose type form should match: {contents:?}"
        );
        assert!(!frontmatter_is_project(&frontmatter));
        assert!(!frontmatter_is_area(&frontmatter));
    }
    let project = parse_frontmatter("---\ntype: [[project]]\n---\n")
        .expect("project parses");
    assert!(frontmatter_is_project(&project));
    assert!(!frontmatter_is_prose(&project));
    let mixed = parse_frontmatter(
        "---\ntype: [\"[[article]]\", \"[[project]]\"]\n---\n",
    )
    .expect("mixed list parses");
    assert!(frontmatter_is_prose(&mixed));
    assert!(frontmatter_is_project(&mixed));
    assert_eq!(
        frontmatter_type_names(&mixed),
        vec!["article".to_string(), "project".to_string()]
    );
    let mixed_prose =
        parse_frontmatter("---\ntype: [\"[[prose]]\", \"[[project]]\"]\n---\n")
            .expect("mixed prose list parses");
    assert!(frontmatter_is_prose(&mixed_prose));
    assert!(frontmatter_is_project(&mixed_prose));
    assert_eq!(
        frontmatter_type_names(&mixed_prose),
        vec!["prose".to_string(), "project".to_string()]
    );
}

#[test]
fn album_and_record_predicates_use_top_level_type_names() {
    for contents in [
        "---\ntype: \"[[album]]\"\n---\n",
        "---\ntype: [[album]]\n---\n",
        "---\ntype: [\"[[area]]\", \"[[album]]\"]\n---\n",
        "---\ntype:\n  - \"[[area]]\"\n  - \"[[album]]\"\n---\n",
    ] {
        let frontmatter = parse_frontmatter(contents).expect("frontmatter");
        assert!(frontmatter_is_album(&frontmatter), "{contents:?}");
        assert!(!frontmatter_is_record(&frontmatter), "{contents:?}");
    }

    let record = parse_frontmatter("---\ntype: [[record]]\n---\n")
        .expect("record frontmatter");
    assert!(frontmatter_is_record(&record));
    assert!(!frontmatter_is_album(&record));
    assert!(frontmatter_is_legacy_record(
        &parse_frontmatter("---\ntype: [[restaurant]]\n---\n").unwrap(),
        &["restaurant".to_owned()]
    ));

    let nested_only =
        parse_frontmatter("---\nrecord:\n  type: [[album]]\n---\n")
            .expect("nested-only frontmatter");
    assert!(!frontmatter_is_album(&nested_only));
}

#[test]
fn non_project_notes_are_ignored() {
    let mut issues = Vec::new();
    let note = parse_project(
        Path::new("Note.md"),
        "---\ntype: [[ref]]\n---\n- [ ] #task ignored\n",
        &mut issues,
    );
    assert!(note.is_none());
    assert!(issues.is_empty());
}

#[test]
fn project_parser_records_prj_sub_block_marker_lines() {
    let project = parse_clean_project(
        "Parent.md",
        "---\ntype: [[project]]\n---\n- [ ] #task Ship parent #hide ^prj\n\t- 🧩 **Sub-projects:** [[BareChild]] • [[Projects/AliasChild|Child alias]]\n\t- [[ManualChild]]\n\t- [[MentionedChild]] kickoff notes\n\t\t- 🧩 **Sub-projects:** [[Projects/DeepChild#Next]]\n\t- prose with [[InlineOnly]] link\n",
    );

    let lines = &project.prj_task.sub_block.lines;
    assert_eq!(lines.len(), 5);
    assert_eq!(project.open_task_count, 1);
    assert_eq!(project.open_unhidden_count, 0);
    assert_eq!(project.prj_task.sub_block.prj_indent, "");
    assert_eq!(lines[0].indentation, "\t");
    assert!(lines[0].is_marker);
    assert_eq!(
        lines[0].trimmed_text,
        "- 🧩 **Sub-projects:** [[BareChild]] • [[Projects/AliasChild|Child alias]]"
    );
    assert_eq!(
        lines[0]
            .links
            .iter()
            .map(|link| (link.link_name.as_str(), link.stem.as_str()))
            .collect::<Vec<_>>(),
        vec![("barechild", "BareChild"), ("aliaschild", "AliasChild"),]
    );
    assert_eq!(
        lines[1]
            .links
            .iter()
            .map(|link| link.link_name.as_str())
            .collect::<Vec<_>>(),
        vec!["manualchild"]
    );
    assert!(!lines[1].is_marker);
    assert!(!lines[2].is_marker);
    assert!(lines[3].is_marker);
    assert_eq!(lines[3].indentation, "\t\t");
    assert_eq!(lines[3].links[0].stem, "DeepChild");
    assert_eq!(lines[4].links[0].link_name, "inlineonly");
    assert!(!lines[4].is_marker);
}

#[test]
fn project_parser_stops_prj_sub_block_at_blank_line() {
    let project = parse_clean_project(
        "Parent.md",
        "---\ntype: [[project]]\n---\n- [ ] #task Ship parent #hide ^prj\n\n\t- [[NotInBlock]]\n",
    );

    assert!(project.prj_task.sub_block.lines.is_empty());
}

#[test]
fn project_parser_reports_invalid_and_duplicate_inline_prj_scheduled() {
    let mut issues = Vec::new();
    let invalid = parse_project(
        Path::new("Invalid.md"),
        "---\ntype: [[project]]\n---\n- [ ] #task Ship [scheduled:: 2026-02-30] ^prj\n",
        &mut issues,
    )
    .expect("project");
    assert!(invalid.scheduled.is_none());
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].line_number, Some(4));
    assert_eq!(
        issues[0].message,
        "^prj scheduled is not a valid calendar date: 2026-02-30"
    );

    issues.clear();
    let malformed = parse_project(
        Path::new("Malformed.md"),
        "---\ntype: [[project]]\n---\n- [ ] #task Ship [scheduled:: 2026-7-11] ^prj\n",
        &mut issues,
    )
    .expect("project");
    assert!(malformed.prj_task.scheduled.as_deref() == Some("2026-7-11"));
    assert_eq!(
        issues[0].message,
        "^prj scheduled must be a calendar date in YYYY-MM-DD format"
    );

    issues.clear();
    parse_project(
        Path::new("Duplicate.md"),
        "---\ntype: [[project]]\n---\n- [ ] #task Ship [scheduled:: 2026-07-11] [scheduled:: 2026-07-12] ^prj\n",
        &mut issues,
    )
    .expect("project");
    assert_eq!(
        issues[0].message,
        "multiple ^prj scheduled fields found; keep exactly one"
    );
}

#[test]
fn dash_visible_count_follows_today_without_reparsing() {
    let contents = "---\ntype: [[project]]\n---\n\
- [ ] #task #prj Ship #hide ^prj\n\
- [ ] #task future helper [scheduled::2026-07-11]\n";
    let mut issues = Vec::new();
    let core = parse_project_core(Path::new("Alpha.md"), contents, &mut issues)
        .expect("project core");
    assert!(issues.is_empty());
    let before = core
        .clone()
        .into_project(chrono::NaiveDate::from_ymd_opt(2026, 7, 10).unwrap());
    let after = core
        .into_project(chrono::NaiveDate::from_ymd_opt(2026, 7, 11).unwrap());
    assert_eq!(before.dash_visible_count, 0, "future date hides the helper");
    assert_eq!(after.dash_visible_count, 1, "the same facts become shown");
    assert_eq!(before.open_task_count, after.open_task_count);
}

#[test]
fn frontmatter_scalar_trims_quotes_and_classifies_value_blocks() {
    let padded_off =
        parse_frontmatter("---\ntheme: \" off \"\n---\n").expect("frontmatter");
    assert_eq!(
        frontmatter_scalar(&padded_off, "theme"),
        FrontmatterScalar::Value("off".into())
    );
    let quoted_blank =
        parse_frontmatter("---\ntheme: \"   \"\n---\n").expect("frontmatter");
    assert_eq!(
        frontmatter_scalar(&quoted_blank, "theme"),
        FrontmatterScalar::Blank
    );
    let unindented =
        parse_frontmatter("---\ntheme:\n- WRITE\n---\n").expect("frontmatter");
    assert!(matches!(
        frontmatter_scalar(&unindented, "theme"),
        FrontmatterScalar::NonScalar(_)
    ));
    let blank_then_list = parse_frontmatter("---\ntheme:\n\n  - WRITE\n---\n")
        .expect("frontmatter");
    assert!(matches!(
        frontmatter_scalar(&blank_then_list, "theme"),
        FrontmatterScalar::NonScalar(_)
    ));
    let comment_then_list =
        parse_frontmatter("---\ntheme:\n# skip\n- WRITE\n---\n")
            .expect("frontmatter");
    assert!(matches!(
        frontmatter_scalar(&comment_then_list, "theme"),
        FrontmatterScalar::NonScalar(_)
    ));
    let blank_then_key =
        parse_frontmatter("---\ntheme:\nparent: [[dev]]\n---\n")
            .expect("frontmatter");
    assert_eq!(
        frontmatter_scalar(&blank_then_key, "theme"),
        FrontmatterScalar::Blank
    );
    let indented = parse_frontmatter("---\ntheme:\n  - WRITE\n---\n")
        .expect("frontmatter");
    assert!(matches!(
        frontmatter_scalar(&indented, "theme"),
        FrontmatterScalar::NonScalar(_)
    ));
    let flow =
        parse_frontmatter("---\ntheme: [WRITE]\n---\n").expect("frontmatter");
    assert!(matches!(
        frontmatter_scalar(&flow, "theme"),
        FrontmatterScalar::NonScalar(_)
    ));
    let mapping =
        parse_frontmatter("---\ntheme: {a: 1}\n---\n").expect("frontmatter");
    assert!(matches!(
        frontmatter_scalar(&mapping, "theme"),
        FrontmatterScalar::NonScalar(_)
    ));
    assert_eq!(
        frontmatter_scalar(
            &parse_frontmatter("---\ncolor: blue\n---\n").expect("frontmatter"),
            "theme"
        ),
        FrontmatterScalar::Absent
    );
}

fn offclock_types(contents: &str) -> OffclockTypesParsed {
    let frontmatter = parse_frontmatter(contents).expect("frontmatter parses");
    parse_offclock_types(&frontmatter)
}

#[test]
fn offclock_types_absent_and_empty_shapes_inherit() {
    assert_eq!(
        offclock_types("---\ntype: [[area]]\n---\n"),
        OffclockTypesParsed::Absent
    );
    for contents in [
        "---\ntype: [[area]]\noffclock_types:\n---\n",
        "---\ntype: [[area]]\noffclock_types:\nparent: [[dev]]\n---\n",
        "---\ntype: [[area]]\noffclock_types: null\n---\n",
        "---\ntype: [[area]]\noffclock_types: ~\n---\n",
        "---\ntype: [[area]]\noffclock_types: []\n---\n",
        "---\ntype: [[area]]\noffclock_types: [ ]\n---\n",
        "---\ntype: [[area]]\noffclock_types: [null, ~]\n---\n",
        "---\ntype: [[area]]\noffclock_types:\n  - null\n  - ~\n---\n",
        "---\ntype: [[area]]\noffclock_types:\n  -\n---\n",
        "---\ntype: [[area]]\noffclock_types:\n  - \"\"\n---\n",
    ] {
        assert_eq!(
            offclock_types(contents),
            OffclockTypesParsed::Empty,
            "{contents:?}"
        );
    }
}

#[test]
fn offclock_types_scalar_and_lists_canonicalize_and_dedupe() {
    assert_eq!(
        offclock_types("---\ntype: [[area]]\noffclock_types: MEET\n---\n"),
        OffclockTypesParsed::Keys(vec!["MEET".to_string()])
    );
    assert_eq!(
        offclock_types("---\ntype: [[area]]\noffclock_types: meet\n---\n"),
        OffclockTypesParsed::Keys(vec!["MEET".to_string()])
    );
    assert_eq!(
        offclock_types(
            "---\ntype: [[area]]\noffclock_types: [MEET, CALL]\n---\n"
        ),
        OffclockTypesParsed::Keys(vec!["MEET".to_string(), "CALL".to_string()])
    );
    // Deduplicated by normalized key, keeping the first spelling.
    assert_eq!(
        offclock_types(
            "---\ntype: [[area]]\noffclock_types: [MEET, meet]\n---\n"
        ),
        OffclockTypesParsed::Keys(vec!["MEET".to_string()])
    );
    assert_eq!(
        offclock_types(
            "---\ntype: [[area]]\noffclock_types:\n  - MEET\n  - CALL\n---\n"
        ),
        OffclockTypesParsed::Keys(vec!["MEET".to_string(), "CALL".to_string()])
    );
    // Quotes, blank items, and trailing comments are handled.
    assert_eq!(
        offclock_types(
            "---\ntype: [[area]]\noffclock_types: [\"MEET\", null, CALL # weekly]\n---\n"
        ),
        OffclockTypesParsed::Keys(vec![
            "MEET".to_string(),
            "CALL".to_string()
        ])
    );
    assert_eq!(
        offclock_types(
            "---\ntype: [[area]]\noffclock_types:\n  - MEET # weekly\n  - null\n  - CALL\n---\n"
        ),
        OffclockTypesParsed::Keys(vec![
            "MEET".to_string(),
            "CALL".to_string()
        ])
    );
}

#[test]
fn offclock_types_invalid_shapes_invalidate_the_whole_key() {
    for contents in [
        // Composite names.
        "---\ntype: [[area]]\noffclock_types: BUILD + FIX\n---\n",
        "---\ntype: [[area]]\noffclock_types: [MEET, BUILD + FIX]\n---\n",
        // Uncanonical names.
        "---\ntype: [[area]]\noffclock_types: \"???\"\n---\n",
        "---\ntype: [[area]]\noffclock_types: [MEET, \"???\"]\n---\n",
        // Reserved clock spellings.
        "---\ntype: [[area]]\noffclock_types: OFF\n---\n",
        "---\ntype: [[area]]\noffclock_types: [MEET, ON]\n---\n",
        "---\ntype: [[area]]\noffclock_types:\n  - offclock\n---\n",
        "---\ntype: [[area]]\noffclock_types: [UNTRACKED]\n---\n",
        "---\ntype: [[area]]\noffclock_types: [OFF-CLOCK]\n---\n",
        // Mappings and nested lists.
        "---\ntype: [[area]]\noffclock_types: {a: b}\n---\n",
        "---\ntype: [[area]]\noffclock_types: [[MEET]]\n---\n",
        "---\ntype: [[area]]\noffclock_types: [MEET, {a: b}]\n---\n",
        // Unquoted YAML bools and numbers.
        "---\ntype: [[area]]\noffclock_types: true\n---\n",
        "---\ntype: [[area]]\noffclock_types: 7\n---\n",
        "---\ntype: [[area]]\noffclock_types: [MEET, 7]\n---\n",
        "---\ntype: [[area]]\noffclock_types: [MEET, false]\n---\n",
    ] {
        assert!(
            matches!(offclock_types(contents), OffclockTypesParsed::Invalid(_)),
            "{contents:?}"
        );
    }
}

#[test]
fn project_facts_skip_fenced_tasks_and_anchors() {
    let contents = concat!(
        "---\ntype: project\n---\n",
        "- [ ] #task #prj Actual ^prj\n",
        "\t- ```sase\n\t  - ```\n\t  - [ ] #task Trap ^prj\n\t  ```\n",
        "\t~~~text\n\t- [ ] #task Trap ^trap\n",
        "- [ ] #task Sibling ^next\n",
    );
    let mut issues = Vec::new();
    let project =
        parse_project(Path::new("Alpha.md"), contents, &mut issues).unwrap();
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(project.prj_task.description, "Actual");
    assert_eq!(project.open_task_count, 2);
    assert_eq!(open_task_count(contents), 2);
}
