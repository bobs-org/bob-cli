//! Task/bullet placement and JSON contract tests.
use super::*;

#[test]
fn formats_scheduled_date_from_offset() {
    let today = NaiveDate::from_ymd_opt(2026, 6, 15).expect("valid date");
    assert_eq!(
        scheduled_date_string(today, 0).expect("same day"),
        "2026-06-15"
    );
    assert_eq!(
        scheduled_date_string(today, 1).expect("tomorrow"),
        "2026-06-16"
    );

    let error = scheduled_date_string(today, 9_999_999_999)
        .expect_err("calendar overflow must fail");
    assert_eq!(error.kind, CaptureErrorKind::Usage);
}

#[test]
fn appends_to_empty_and_no_task_files() {
    assert_eq!(
        insert_task_line("", TASK),
        (format!("{TASK}\n"), Placement::Appended)
    );
    assert_eq!(
        insert_task_line("# Header", TASK),
        (format!("# Header\n{TASK}\n"), Placement::Appended)
    );
    assert_eq!(
        insert_task_line("# Header\n", TASK),
        (format!("# Header\n{TASK}\n"), Placement::Appended)
    );
}

#[test]
fn inserts_after_single_top_level_task() {
    let contents = "- [ ] #task old\nPlain paragraph\n";
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!("- [ ] #task old\n{TASK}\nPlain paragraph\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn skips_indented_and_blank_then_indented_continuation_lines() {
    let contents = "- [ ] #task old\n  child\n\n\tdeep\n\nNext\n";
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!("- [ ] #task old\n  child\n\n\tdeep\n{TASK}\n\nNext\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn inserts_after_last_of_many_task_blocks() {
    let contents = "- [ ] #task first\n- [x] #task second\n  note\nTail\n";
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!(
                "- [ ] #task first\n- [x] #task second\n  note\n{TASK}\nTail\n"
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn adds_leading_newline_when_inserting_after_non_newline_eof() {
    let contents = "- [*] #task old";
    assert_eq!(
        insert_task_line(contents, TASK),
        (format!("- [*] #task old\n{TASK}\n"), Placement::Inserted,)
    );
}

#[test]
fn inserts_multiline_capture_as_one_task_block() {
    let block = format!("{TASK}\n  - **CLIP:** hello");
    let contents = "- [ ] #task old\n  - old child\nTail\n";
    assert_eq!(
        insert_task_line(contents, &block),
        (
            format!("- [ ] #task old\n  - old child\n{block}\nTail\n"),
            Placement::Inserted,
        )
    );

    let crlf = "- [ ] #task old\r\nTail\r\n";
    assert_eq!(
        insert_task_line(crlf, &block).0,
        format!(
            "- [ ] #task old\r\n{}\r\nTail\r\n",
            block.replace('\n', "\r\n")
        )
    );
}

#[test]
fn inserts_after_final_continuation_running_to_eof() {
    let contents = "- [/] #task old\n  note";
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!("- [/] #task old\n  note\n{TASK}\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn ignores_indented_task_lines_as_insertion_anchors() {
    let contents = "  - [ ] #task nested";
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!("  - [ ] #task nested\n{TASK}\n"),
            Placement::Appended,
        )
    );
}

#[test]
fn tasks_section_wins_over_root_task_when_empty() {
    let contents = "# Project\n- [ ] #task root\n## Tasks\nNotes\n";
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!("# Project\n- [ ] #task root\n## Tasks\n\n{TASK}\nNotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn tasks_section_inserts_after_last_task_block_in_section() {
    let contents = concat!(
        "# Project\n",
        "- [ ] #task root\n",
        "## Tasks\n",
        "Intro\n",
        "- [ ] #task old\n",
        "  detail\n",
        "\n",
        "\tmore\n",
        "After\n",
    );
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!(
                "{}{TASK}\nAfter\n",
                concat!(
                    "# Project\n",
                    "- [ ] #task root\n",
                    "## Tasks\n",
                    "Intro\n",
                    "- [ ] #task old\n",
                    "  detail\n",
                    "\n",
                    "\tmore\n",
                )
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn later_task_outside_tasks_section_does_not_win() {
    let contents =
        "## Tasks\n- [ ] #task in section\n## Other\n- [ ] #task outside\n";
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!(
                "## Tasks\n- [ ] #task in section\n{TASK}\n## Other\n- [ ] #task outside\n"
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn ignores_tasks_headings_in_frontmatter_and_fenced_code() {
    let contents = concat!(
        "---\n",
        "# Tasks\n",
        "---\n",
        "```md\n",
        "## Tasks\n",
        "```\n",
        "- [ ] #task old\n",
        "Tail\n",
    );
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!(
                "---\n\
                 # Tasks\n\
                 ---\n\
                 ```md\n\
                 ## Tasks\n\
                 ```\n\
                 - [ ] #task old\n\
                 {TASK}\n\
                 Tail\n"
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn nested_heading_stops_empty_tasks_section_insertion() {
    let contents = "## Tasks\n### Later\n- [ ] #task later\n";
    assert_eq!(
        insert_task_line(contents, TASK),
        (
            format!("## Tasks\n\n{TASK}\n### Later\n- [ ] #task later\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn tasks_section_inserts_below_generated_status_badges() {
    const ROW: &str = "[`⚪ 0 open`](#Tasks) · [`🔵 1 next/wip`](#Tasks#Next%20&%20In%20Progress) · [`🔴 0 blocked`](#Tasks#Blocked) · [`🟢 0 done/canceled`](#Tasks#Done%20&%20Canceled)\n";
    const GROUP: &str = concat!(
        "\n",
        "### Next & In Progress\n",
        "\n",
        "- [*] #task active\n",
    );

    let marker_free = format!("## Tasks\n{ROW}{GROUP}");
    assert_eq!(
        insert_task_line(&marker_free, TASK),
        (
            format!("## Tasks\n{ROW}\n{TASK}\n{GROUP}"),
            Placement::Inserted,
        )
    );

    let legacy =
        format!("## Tasks\n<!-- bob:task-status-badges:v1 -->\n{ROW}{GROUP}");
    assert_eq!(
        insert_task_line(&legacy, TASK),
        (
            format!("## Tasks\n<!-- bob:task-status-badges:v1 -->\n{ROW}\n{TASK}\n{GROUP}"),
            Placement::Inserted,
        )
    );

    let legacy_prose =
        "## Tasks\n<!-- bob:task-status-badges:v1 -->\nProject context.\n";
    assert_eq!(
        insert_task_line(legacy_prose, TASK),
        (
            format!("## Tasks\n<!-- bob:task-status-badges:v1 -->\n\n{TASK}\nProject context.\n"),
            Placement::Inserted,
        )
    );

    let unlinked_row = "[`⚪ 0 open`](#Tasks) · `🔵 0 next/wip` · `🔴 0 blocked` · `🟢 1 done/canceled`\n";
    let unlinked_group = "\n### Done & Canceled\n\n- [x] #task done\n";
    let unlinked = format!("## Tasks\n{unlinked_row}{unlinked_group}");
    assert_eq!(
        insert_task_line(&unlinked, TASK),
        (
            format!("## Tasks\n{unlinked_row}\n{TASK}\n{unlinked_group}"),
            Placement::Inserted,
        )
    );
}

#[test]
fn tasks_heading_at_eof_inserts_after_blank_line() {
    assert_eq!(
        insert_task_line("## Tasks", TASK),
        (format!("## Tasks\n\n{TASK}\n"), Placement::Inserted,)
    );
    assert_eq!(
        insert_task_line("## Tasks ##\n", TASK),
        (format!("## Tasks ##\n\n{TASK}\n"), Placement::Inserted,)
    );
}

#[test]
fn json_success_shape_is_stable() {
    let result = CaptureResult::from_items(
        vec![CaptureItemResult {
            existing_sase_block: None,
            task_edit: None,
            machine: None,
            inferred_route: None,
            snooze: None,
            note_pull: None,
            record_note: None,
            notebook: None,
            requirements: Vec::new(),
            task_theme: None,
            type_relocation: None,
            ok: true,
            dry_run: false,
            routed: true,
            route: Some("groceries".to_string()),
            route_label: "groceries.md".to_string(),
            relative_target: "groceries.md".to_string(),
            target: "/tmp/bob/groceries.md".to_string(),
            text: "buy milk".to_string(),
            task_line: "- [ ] #task buy milk [created::2026-06-15]".to_string(),
            kind: "task",
            fanout: None,
            created: "2026-06-15".to_string(),
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: Placement::Inserted,
            sub_bullets: Vec::new(),
            notes: Vec::new(),
            drawers: Vec::new(),
            clip: None,
            clips: Vec::new(),
            schedule_log: None,
            block_id: None,
            day_file: None,
            block_link: None,
            pomodoro_link_placement: None,
            parent_line: None,
            parent_text: None,
            drawer: None,
            task_line_todos: Default::default(),
            marks: Vec::new(),
            preview_rows: Vec::new(),
            parent_status_symbol: None,
            parent_status_name: None,
            toggle_direction: None,
            previous_task_line: None,
            status_symbol: None,
            status_name: None,
            previous_status_symbol: None,
            previous_status_name: None,
            pomodoro_name: None,
            creates_pomodoro: None,
            pomodoro_already_linked: None,
            removed_pomodoro_links: None,
            removed_scheduled: None,
            pomodoro_selector_unused: None,
            toggle_behavior: None,
            status_changed: None,
            pomodoro_link_action: None,
            pomodoro_link_source: None,
            pomodoro_link_destination: None,
            project_note: None,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            pomodoro_reset: None,
            dependency_update: None,
            consumed_links: Vec::new(),
            task_complete: None,
            took: None,
            past_record: None,
            r#ref: None,
            gmail: Vec::new(),
            toggle_task_description: None,
            link_guard: None,
            dropped_dependencies: Vec::new(),
            blocks_line_updates: Vec::new(),
            minted_dependent_block_id: None,
            dependency_updates: Vec::new(),
            minted_blocker_block_id: None,
            relation_updates: Vec::new(),
            relation_cancels: Vec::new(),
            relation_completes: Vec::new(),
            relation_merge_output: Default::default(),
            transfer_move_output: Default::default(),
            linked_from_line_updates: Vec::new(),
            minted_relation_block_ids: Vec::new(),
            mirror_skipped: Vec::new(),
            list: None,
            relation_label_hides: Vec::new(),
            relation_successors: Vec::new(),
            relation_held: Vec::new(),
            relation_check: None,
            relation_groups: Vec::new(),
        }],
        None,
        None,
        Vec::new(),
        Vec::new(),
        None,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
        PullInJson::empty(),
        Vec::new(),
        Vec::new(),
        InboxRouteReport::empty(),
        crate::native::capture::move_choice::MoveChoiceReport::empty(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );

    let legacy_json = serde_json::to_string(&result)
        .expect("serialize legacy capture result");
    assert_eq!(success_json(&result), legacy_json);
    let value: serde_json::Value =
        serde_json::from_str(&success_json(&result)).expect("json");
    assert_eq!(value["ok"], true);
    assert_eq!(value["dry_run"], false);
    assert_eq!(value["routed"], true);
    assert_eq!(value["route"], "groceries");
    assert_eq!(value["route_label"], "groceries.md");
    assert_eq!(value["relative_target"], "groceries.md");
    assert_eq!(value["target"], "/tmp/bob/groceries.md");
    assert_eq!(value["inbox_route"]["supported"], true);
    assert_eq!(value["inbox_route"]["candidate_count"], 0);
    assert_eq!(value["copy_text"]["supported"], true);
    assert!(value["copy_text"].get("template").is_none(), "{value}");
    assert!(value["copy_text"].get("texts").is_none(), "{value}");
    assert_eq!(value["text"], "buy milk");
    assert_eq!(
        value["task_line"],
        "- [ ] #task buy milk [created::2026-06-15]"
    );
    assert_eq!(value["kind"], "task");
    assert_eq!(value["created"], "2026-06-15");
    assert!(value["scheduled"].is_null(), "{value}");
    assert_eq!(value["placement"], "inserted");
    assert!(value.get("clip").is_none(), "{value}");
    assert!(value.get("sub_bullets").is_none(), "{value}");
    assert!(value.get("captures").is_none(), "{value}");
    assert!(value.get("global_destination").is_none(), "{value}");
    assert!(value.get("section_blocks").is_none(), "{value}");
    assert_eq!(value["open_notes"], serde_json::json!([]));
    assert_eq!(value["pull_in"]["supported"], true);
    assert_eq!(value["pull_in"]["offer_count"], 0);
    assert!(value["pull_in"]["choice"].is_null(), "{value}");
    assert_eq!(value["pull_in"]["picked_count"], 0);
    assert!(value["pull_in"].get("groups").is_none(), "{value}");
    for special_field in [
        "priority",
        "priority_label",
        "schedule_log",
        "block_id",
        "day_file",
        "block_link",
        "pomodoro_link_placement",
        "parent_line",
        "parent_text",
        "parent_status_symbol",
        "parent_status_name",
        "toggle_direction",
        "previous_task_line",
        "status_symbol",
        "status_name",
        "previous_status_symbol",
        "previous_status_name",
        "pomodoro_name",
        "creates_pomodoro",
        "pomodoro_already_linked",
        "removed_pomodoro_links",
        "removed_scheduled",
        "pomodoro_selector_unused",
        "toggle_behavior",
        "status_changed",
        "pomodoro_link_action",
        "pomodoro_link_source",
        "pomodoro_link_destination",
        "project_note",
        "pomodoro_start",
        "plan_budget",
        "pomodoro_blocks",
        "task_blocks",
        "link_guard",
    ] {
        assert!(value.get(special_field).is_none(), "{value}");
    }
}

#[test]
fn parses_suffixed_route_token_as_bullet() {
    let cases = [
        (
            "Some note @foo#bar",
            "Some note",
            "foo",
            Some("bar"),
            "trailing route with section prefix",
        ),
        (
            "@foo#bar Some note",
            "Some note",
            "foo",
            Some("bar"),
            "leading route with section prefix",
        ),
        (
            "Some note @foo#",
            "Some note",
            "foo",
            None,
            "trailing bare bullet marker",
        ),
        (
            "@foo# Some note",
            "Some note",
            "foo",
            None,
            "leading bare bullet marker",
        ),
        (
            "Some note @Foo-Bar#R",
            "Some note",
            "foo-bar",
            Some("R"),
            "route lower-cases and prefix is preserved",
        ),
    ];

    for (raw, body, route, prefix, label) in cases {
        let parsed = parse_capture_text(raw, None)
            .unwrap_or_else(|error| panic!("{label}: {error:?}"));
        assert_eq!(parsed.body, body, "{label}");
        assert_eq!(parsed.route.as_deref(), Some(route), "{label}");
        assert_eq!(
            parsed.kind,
            CaptureKind::Bullet {
                section_prefix: prefix.map(str::to_string),
                exact: false,
                block_id: None,
            },
            "{label}"
        );
    }
}

#[test]
fn forced_section_forces_exact_bullet_with_forced_route() {
    let parsed = super::super::parse_capture_text(
        "Some note @other %s1",
        Some("Foo"),
        Some("Ideas"),
    )
    .expect("parse forced section");
    assert_eq!(parsed.body, "Some note @other");
    assert_eq!(parsed.route.as_deref(), Some("foo"));
    assert_eq!(parsed.scheduled_offset, Some(1));
    assert_eq!(
        parsed.kind,
        CaptureKind::Bullet {
            section_prefix: Some("Ideas".to_string()),
            exact: true,
            block_id: None,
        }
    );
}

#[test]
fn forced_section_requires_route_and_non_empty_title() {
    let error =
        super::super::parse_capture_text("Some note", None, Some("Ideas"))
            .expect_err("section without route must fail");
    assert_eq!(error.kind, CaptureErrorKind::Usage);
    assert!(
        error.message.contains("requires --route"),
        "unexpected error: {error:?}"
    );

    let error =
        super::super::parse_capture_text("Some note", Some("foo"), Some(""))
            .expect_err("empty section must fail");
    assert_eq!(error.kind, CaptureErrorKind::Usage);
    assert!(
        error.message.contains("must not be empty"),
        "unexpected error: {error:?}"
    );
}

#[test]
fn suffixed_route_token_without_body_is_usage_error() {
    for raw in ["@foo#bar", "@foo#"] {
        let error = parse_capture_text(raw, None)
            .expect_err(&format!("{raw} should require body"));
        assert_eq!(error.kind, CaptureErrorKind::Usage, "{raw}");
    }
}

#[test]
fn edge_hash_markers_are_task_types_not_legacy_bullet_selectors() {
    for (raw, route) in [
        ("Some note #bar @foo", Some("foo")),
        ("Some note @foo #bar", Some("foo")),
        ("Some note #bar", None),
    ] {
        let parsed = parse_capture_text(raw, None)
            .unwrap_or_else(|error| panic!("{raw}: {error:?}"));
        assert_eq!(parsed.body, "Some note", "{raw}");
        assert_eq!(parsed.route.as_deref(), route, "{raw}");
        assert_eq!(
            parsed
                .type_marker
                .as_ref()
                .map(|marker| marker.name.as_str()),
            Some("bar"),
            "{raw}"
        );
    }
}

#[test]
fn bare_trailing_hash_resolves_pomodoro_note() {
    let parsed = parse_capture_text("Some note %n", None)
        .expect("%n is the Pomodoro-note marker");
    assert_eq!(parsed.body, "Some note");
    assert_eq!(parsed.route, None);
    assert_eq!(parsed.kind, CaptureKind::PomodoroNote);
}

#[test]
fn forced_route_accepts_terminal_type_marker_but_keeps_middle_hashtag() {
    let typed = parse_capture_text("Some note #bar", Some("Work"))
        .expect("forced route accepts a terminal type marker");
    assert_eq!(typed.body, "Some note");
    assert_eq!(typed.route.as_deref(), Some("work"));
    assert_eq!(
        typed
            .type_marker
            .as_ref()
            .map(|marker| marker.name.as_str()),
        Some("bar")
    );

    let parsed = parse_capture_text("Some #tag note", Some("Work"))
        .expect("middle hashtag stays literal");
    assert_eq!(parsed.body, "Some #tag note");
    assert_eq!(parsed.route.as_deref(), Some("work"));
    assert_eq!(parsed.kind, CaptureKind::Task);
}

#[test]
fn marker_only_bullet_input_is_usage_error() {
    let error = parse_capture_text("%n", None).expect_err("marker only");
    assert_eq!(error.kind, CaptureErrorKind::Usage);

    let error =
        parse_capture_text("%n", Some("Work")).expect_err("forced marker only");
    assert_eq!(error.kind, CaptureErrorKind::Usage);
}

#[test]
fn formats_bullet_line() {
    assert_eq!(
        format_bullet_line("some idea", "2026-06-15", None, None),
        "- some idea [created::2026-06-15]"
    );
    assert_eq!(
        format_bullet_line("some idea", "2026-06-15", None, Some("2026-06-16")),
        "- some idea [created::2026-06-15] [scheduled::2026-06-16]"
    );
    assert_eq!(
        format_bullet_line(
            "some idea",
            "2026-06-15",
            Some(("priority", "medium")),
            Some("2026-06-16"),
        ),
        "- some idea [created::2026-06-15] [priority::medium] [scheduled::2026-06-16]"
    );
}

#[test]
fn formats_sub_bullet_line() {
    assert_eq!(
        format_sub_bullet_line("some idea", None, None),
        "- some idea"
    );
    assert_eq!(
        format_sub_bullet_line("some idea", None, Some("2026-06-16")),
        "- some idea [scheduled::2026-06-16]"
    );
    assert_eq!(
        format_sub_bullet_line(
            "some idea",
            Some(("priority", "low")),
            Some("2026-06-16"),
        ),
        "- some idea [priority::low] [scheduled::2026-06-16]"
    );
}

#[test]
fn bullet_inserts_after_matched_section_header() {
    let contents = "# Notes\n## Ideas\nNotes\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("Ideas")),
        (
            format!("# Notes\n## Ideas\n\n{BULLET}\n\nNotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn bullet_inserts_after_last_ordinary_bullet_block() {
    let contents = "## Ideas\n- first\n  detail\n\n\tmore\nAfter\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("Ideas")),
        (
            format!("## Ideas\n- first\n  detail\n\n\tmore\nAfter\n{BULLET}\n"),
            Placement::Inserted,
        )
    );
}

/// Markdown reads text on the line below a bullet as part of that bullet.
#[test]
fn a_bullet_stays_apart_from_the_text_beside_it() {
    for (section, expected) in [
        ("## Ideas\nProse.\n", "## Ideas\n\nNEW\n\nProse.\n"),
        (
            "## Ideas\n| a |\n| - |\n",
            "## Ideas\n\nNEW\n\n| a |\n| - |\n",
        ),
        (
            "## Ideas\n<https://example.com>\n",
            "## Ideas\n\nNEW\n\n<https://example.com>\n",
        ),
        (
            "## Ideas\n%% aside %% text\n",
            "## Ideas\n\nNEW\n\n%% aside %% text\n",
        ),
        // The text belongs to the bullet above it.
        (
            "## Ideas\n- One\nLazy.\nMore.\n\nProse.\n",
            "## Ideas\n- One\nLazy.\nMore.\nNEW\n\nProse.\n",
        ),
        (
            "## Ideas\n- One\n\t- child\nLazy.\n\t- child\n> quote\n",
            "## Ideas\n- One\n\t- child\nLazy.\n\t- child\nNEW\n> quote\n",
        ),
        (
            "## Ideas\n- One\n- [ ] #task t\nLazy.\n",
            "## Ideas\n- One\nNEW\n- [ ] #task t\nLazy.\n",
        ),
        ("## Ideas\n- One\nLazy.", "## Ideas\n- One\nLazy.\nNEW\n"),
        ("- One\nLazy.\n", "- One\nLazy.\nNEW\n"),
        // A line of spaces is blank, and the bullet goes below it.
        (
            "## Ideas\n- One\n  \nProse.\n",
            "## Ideas\n- One\n  \nNEW\n\nProse.\n",
        ),
    ] {
        for ending in ["\n", "\r\n"] {
            let section = section.replace('\n', ending);
            let expected =
                expected.replace("NEW", BULLET).replace('\n', ending);
            let selector = section.starts_with('#').then_some("Ideas");
            let (updated, placement) =
                insert_bullet_line(&section, BULLET, selector);
            assert_eq!(updated, expected, "{section:?}");
            assert_eq!(placement, Placement::Inserted, "{section:?}");

            // The next bullet joins this one.
            let (again, _) = insert_bullet_line(&updated, "- next", selector);
            let both = format!("{BULLET}{ending}- next{ending}");
            assert!(again.contains(&both), "{again:?}");
        }
    }

    // One space is not enough to put text inside the bullet.
    assert_eq!(
        insert_bullet_line("## Ideas\n Prose.\n", BULLET, Some("Ideas")).0,
        format!("## Ideas\n\n{BULLET}\n\n Prose.\n"),
    );
}

#[test]
fn a_bullet_above_a_block_of_its_own_adds_nothing() {
    for below in [
        "",
        "\nProse.\n",
        "### Later\n",
        "- [ ] #task t\n",
        "* star\n",
        "-\n",
        "2. two\n",
        "> quote\n",
        "```\ncode\n```\n",
        "~~~\ncode\n~~~\n",
        "---\n",
        "<div>\ntext\n\n</div>\n",
        "<!-- note -->\nProse.\n",
        "$$\nx\n\ny\n$$\n",
        "%%\nhidden\n\nmore\n%%\n",
        "[^1]: footnote\n",
    ] {
        for (above, blank) in [("## Ideas\n", "\n"), ("## Ideas\n- One\n", "")]
        {
            assert_eq!(
                insert_bullet_line(
                    &format!("{above}{below}"),
                    BULLET,
                    Some("Ideas")
                )
                .0,
                format!("{above}{blank}{BULLET}\n{below}"),
            );
        }
    }
}

#[test]
fn bullet_treats_checkbox_only_section_as_empty() {
    let contents = "## Ideas\n- [ ] #task t\n- [x] done\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("Ideas")),
        (
            format!("## Ideas\n\n{BULLET}\n- [ ] #task t\n- [x] done\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn bullet_skips_tasks_section_matching_prefix() {
    let contents = "## Tasks\n- [ ] #task t\n## Ta-da\nNotes\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("Ta")),
        (
            format!("## Tasks\n- [ ] #task t\n## Ta-da\n\n{BULLET}\n\nNotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn bare_bullet_marker_selects_first_non_tasks_section() {
    let contents = "## Tasks\n- [ ] #task t\n## Ideas\nNotes\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, None),
        (
            format!("## Tasks\n- [ ] #task t\n## Ideas\n\n{BULLET}\n\nNotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn unmatched_prefix_creates_the_section_at_the_end() {
    let contents = "Intro line\n## Tasks\n- [ ] #task t\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("Ideas")),
        (
            format!("{contents}\n## Ideas\n\n{BULLET}\n"),
            Placement::Appended,
        )
    );
}

#[test]
fn bare_bullet_marker_skips_generated_status_group() {
    let contents = concat!(
        "# Title\n",
        "## Tasks\n",
        "### Next & In Progress\n",
        "- [/] #task now\n",
        "## Requirements\n",
        "notes\n",
    );
    assert_eq!(
        insert_bullet_line(contents, BULLET, None),
        (
            format!(
                "# Title\n## Tasks\n### Next & In Progress\n- [/] #task now\n## Requirements\n\n{BULLET}\n\nnotes\n"
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn prefix_skips_generated_blocked_group_for_authored_match() {
    let contents = concat!(
        "# Title\n",
        "## Tasks\n",
        "### Blocked\n",
        "- [?] #task wait\n",
        "## Blog Ideas\n",
        "notes\n",
    );
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("Bl")),
        (
            format!(
                "# Title\n## Tasks\n### Blocked\n- [?] #task wait\n## Blog Ideas\n\n{BULLET}\n\nnotes\n"
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn generated_group_prefix_without_authored_match_refuses() {
    let contents = concat!(
        "# Title\n",
        "## Tasks\n",
        "### Done & Canceled\n",
        "- [x] #task old\n",
    );
    let error =
        plan_bullet(contents, Some("Done"), false).expect_err("reserved");
    assert_eq!(error.code(), Some("section_reserved"));
    assert!(
        error.message.contains("`Done & Canceled`"),
        "{}",
        error.message
    );
    assert!(error.message.contains("`#\"Done\"`"), "{}", error.message);
}

#[test]
fn forced_section_does_not_target_generated_blocked_group() {
    let contents = concat!(
        "# Title\n",
        "## Tasks\n",
        "### Blocked\n",
        "- [?] #task wait\n",
        "## Requirements\n",
        "notes\n",
    );
    let error =
        plan_bullet(contents, Some("Blocked"), true).expect_err("reserved");
    assert_eq!(error.code(), Some("section_reserved"));

    // The same title authored outside Tasks stays an ordinary section.
    let authored = "## Tasks\n### Blocked\n- [?] #task wait\n## Blocked\n";
    assert_eq!(
        insert_bullet_line_with(authored, BULLET, Some("Blocked"), true),
        (format!("{authored}\n{BULLET}\n"), Placement::Inserted)
    );
}

#[test]
fn bare_marker_without_a_section_inserts_after_frontmatter() {
    let contents = "---\ntype: area\n---\nIntro\n## Tasks\n- [ ] #task t\n";
    assert_eq!(
        plan_bullet(contents, None, false).expect("bare marker plans"),
        BulletInsertion {
            updated: format!(
                "---\ntype: area\n---\n{BULLET}\nIntro\n## Tasks\n- [ ] #task t\n"
            ),
            placement: Placement::Inserted,
            created_section: None,
        }
    );
    assert_eq!(
        insert_bullet_line("", BULLET, None),
        (format!("{BULLET}\n"), Placement::Appended)
    );
}

#[test]
fn unmatched_prefix_below_frontmatter_creates_at_the_end() {
    let contents = "---\ntype: area\n---\nIntro\n## Tasks\n- [ ] #task t\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("Ideas")),
        (
            format!("{contents}\n## Ideas\n\n{BULLET}\n"),
            Placement::Appended,
        )
    );
}

#[test]
fn bullet_prefers_non_h1_match_over_earlier_h1_match() {
    let contents = "# Roadmap\nintro\n\n## Research\nnotes\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("R")),
        (
            format!("# Roadmap\nintro\n\n## Research\n\n{BULLET}\n\nnotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn bullet_uses_h1_match_when_no_non_h1_match_exists() {
    let contents = "# Research\nnotes\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("R")),
        (
            format!("# Research\n\n{BULLET}\n\nnotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn bare_bullet_marker_prefers_non_h1_section() {
    let contents = "# Title\nintro\n\n## Notes\nbody\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, None),
        (
            format!("# Title\nintro\n\n## Notes\n\n{BULLET}\n\nbody\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn bullet_section_prefix_matches_case_insensitively() {
    let contents = "## Research\nnotes\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("r")),
        (
            format!("## Research\n\n{BULLET}\n\nnotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn bullet_ignores_headings_in_frontmatter_and_fences() {
    let contents = concat!(
        "---\n",
        "## Ideas\n",
        "---\n",
        "```md\n",
        "## Ideas\n",
        "```\n",
        "## Ideas\n",
        "Notes\n",
    );
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("Ideas")),
        (
            format!("---\n## Ideas\n---\n```md\n## Ideas\n```\n## Ideas\n\n{BULLET}\n\nNotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn exact_bullet_section_wins_over_prefix_sibling() {
    let contents = "## Ideas\nnotes\n## Idea\nnotes\n";
    assert_eq!(
        insert_bullet_line_with(contents, BULLET, Some("Idea"), true),
        (
            format!("## Ideas\nnotes\n## Idea\n\n{BULLET}\n\nnotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn exact_bullet_section_keeps_non_h1_preference() {
    let contents = "# Idea\nintro\n## Idea\nnotes\n";
    assert_eq!(
        insert_bullet_line_with(contents, BULLET, Some("Idea"), true),
        (
            format!("# Idea\nintro\n## Idea\n\n{BULLET}\n\nnotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn exact_bullet_section_matches_case_insensitively() {
    let contents = "## Research\nnotes\n";
    assert_eq!(
        insert_bullet_line_with(contents, BULLET, Some("research"), true),
        (
            format!("## Research\n\n{BULLET}\n\nnotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn exact_bullet_section_no_match_creates_the_typed_title() {
    // One edit from `Ideas`: exact titles skip the typo check.
    let contents = "Intro\n## Ideas\nnotes\n";
    assert_eq!(
        insert_bullet_line_with(contents, BULLET, Some("Idea"), true),
        (
            format!("{contents}\n## Idea\n\n{BULLET}\n"),
            Placement::Appended,
        )
    );
}

#[test]
fn bare_bullet_marker_ignores_exact_flag() {
    let contents = "# Title\nintro\n\n## Notes\nbody\n";
    assert_eq!(
        insert_bullet_line_with(contents, BULLET, None, true),
        insert_bullet_line(contents, BULLET, None)
    );
}

#[test]
fn slug_selector_reaches_spaced_heading() {
    let contents = "Intro\n## Future Work\nnotes\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("future-work")),
        (
            format!("Intro\n## Future Work\n\n{BULLET}\n\nnotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn raw_prefix_beats_an_earlier_slug_match() {
    let contents = "## Future Work\nfirst\n## future-work-notes\nsecond\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("future-work")),
        (
            format!(
                "## Future Work\nfirst\n## future-work-notes\n\n{BULLET}\n\nsecond\n"
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn whole_slug_beats_an_earlier_slug_prefix() {
    let contents = "## Future Workshop\nfirst\n## Future Work\nsecond\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("future-work")),
        (
            format!(
                "## Future Workshop\nfirst\n## Future Work\n\n{BULLET}\n\nsecond\n"
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn exact_selector_never_slug_matches() {
    let contents = "Intro\n## Future Work\nnotes\n";
    assert_eq!(
        insert_bullet_line_with(contents, BULLET, Some("future-work"), true),
        (
            format!("{contents}\n## future-work\n\n{BULLET}\n"),
            Placement::Appended,
        )
    );
}

#[test]
fn slug_selector_falls_back_to_h1_when_no_non_h1_matches() {
    let contents = "# Future Work\nnotes\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("future-work")),
        (
            format!("# Future Work\n\n{BULLET}\n\nnotes\n"),
            Placement::Inserted,
        )
    );
}

#[test]
fn article_slug_matches_after_raw_and_identity() {
    let contents = concat!(
        "---\n",
        "type: \"[[article]]\"\n",
        "---\n",
        "## Future Work\n",
        "notes\n",
    );
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("future-work")),
        (
            format!(
                "---\ntype: \"[[article]]\"\n---\n## Future Work\n\n{BULLET}\n\nnotes\n"
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn section_completion_prefers_raw_then_slug_then_quoted() {
    let contents = concat!(
        "## Ideas\n",
        "notes\n",
        "## Inbox Ideas\n",
        "inbox\n",
        "## Future Work\n",
        "future\n",
        "## future-work\n",
        "hyphen\n",
        "## A \"Q\"\n",
        "quoted\n",
        "## a-\"q\"\n",
        "hyphen-quote\n",
    );
    let rows = super::super::section_completion_rows(contents, "");
    let by_title: std::collections::HashMap<&str, &str> = rows
        .iter()
        .map(|row| (row.title.as_str(), row.replacement.as_str()))
        .collect();
    assert_eq!(by_title["Ideas"], "Ideas");
    assert_eq!(by_title["Inbox Ideas"], "inbox-ideas");
    assert_eq!(by_title["Future Work"], "\"Future Work\"");
    assert_eq!(by_title["future-work"], "future-work");
    assert_eq!(by_title["A \"Q\""], "\"A \\\"Q\\\"\"");
    assert_eq!(by_title["a-\"q\""], "a-\"q\"");
}

/// Every catalog heading, but only as a fenced example.
const FENCED_CATALOGS: &str = concat!(
    "# Body\n",
    "\n",
    "```md\n",
    "## Areas\n",
    "> [!areas]\n",
    "## Notebooks\n",
    "> [!notebooks]\n",
    "## Albums\n",
    "> [!albums]\n",
    "## Projects\n",
    "> [!projects]\n",
    "```\n",
    "\n",
    "## Ideas\n",
);

const GENERATED_NOTEBOOKS: &str = concat!(
    "# Dev\n",
    "\n",
    "## Notebooks\n",
    "\n",
    "> [!notebooks]\n",
    ">\n",
    "> - **[[git|Git]]**\n",
    "\n",
    "## Ideas\n",
    "\n",
    "- one\n",
    "\n",
    "## Tasks\n",
);

#[test]
fn generated_notebooks_section_is_never_completed() {
    let titles: Vec<String> =
        super::super::section_completion_rows(GENERATED_NOTEBOOKS, "")
            .into_iter()
            .map(|row| row.title)
            .collect();
    assert_eq!(titles, vec!["Dev".to_string(), "Ideas".to_string()]);
    assert!(super::super::section_completion_rows(
        GENERATED_NOTEBOOKS,
        "notebooks"
    )
    .is_empty());
    let headings: Vec<String> =
        super::super::non_tasks_section_headings(GENERATED_NOTEBOOKS)
            .into_iter()
            .map(|heading| heading.title)
            .collect();
    assert_eq!(headings, vec!["Dev".to_string(), "Ideas".to_string()]);
}

#[test]
fn generated_notebooks_section_is_never_a_bullet_target() {
    // A neighbor selector still lands in its own section and leaves the
    // generated block untouched.
    let (updated, _) = insert_bullet_line_with(
        GENERATED_NOTEBOOKS,
        BULLET,
        Some("Ideas"),
        false,
    );
    assert!(updated.contains(&format!("- one\n{BULLET}")), "{updated}");
    let callout = "> [!notebooks]\n>\n> - **[[git|Git]]**\n";
    assert!(updated.contains(callout), "{updated}");
    let before_block = updated.split("> [!notebooks]").next().unwrap();
    assert!(!before_block.contains(BULLET));
    // The callout bytes themselves never gain the bullet.
    let after_callout = updated.split(callout).nth(1).unwrap_or("");
    assert!(!after_callout.starts_with(BULLET));
}

#[test]
fn explicit_notebooks_selector_refuses_instead_of_creating() {
    // The catalog in this note, by any prefix; its full name even in a note
    // without one, since only its sync command writes that heading.
    for (contents, selector, exact) in [
        (GENERATED_NOTEBOOKS, "notebooks", false),
        (GENERATED_NOTEBOOKS, "Notebooks", true),
        (GENERATED_NOTEBOOKS, "note", false),
        (GENERATED_NOTEBOOKS, "n", false),
        ("## Ideas\n", "notebooks", false),
        ("## Ideas\n", "Notebooks", true),
        ("", "notebooks", false),
        (FENCED_CATALOGS, "notebooks", false),
    ] {
        let error =
            plan_bullet(contents, Some(selector), exact).expect_err(selector);
        assert_eq!(
            error.code(),
            Some("notebooks_section_generated"),
            "{selector}"
        );
        assert!(
            error.message.contains("generated notebook catalog"),
            "{selector}: {}",
            error.message
        );
        assert!(
            error.message.contains("bob notebooks sync"),
            "{selector}: {}",
            error.message
        );
    }
    // Another section, a new name, a bare `#`, and an eligible neighbor.
    for (contents, selector, created) in [
        (GENERATED_NOTEBOOKS, Some("Ideas"), None),
        (GENERATED_NOTEBOOKS, Some("zzz"), Some("Zzz")),
        (GENERATED_NOTEBOOKS, None, None),
        (
            "## Notebooks\n\n## Notebooks Extra\n",
            Some("notebooks"),
            None,
        ),
        // A fenced example is not this note's catalog, so its prefix is free.
        (FENCED_CATALOGS, Some("note"), Some("Note")),
    ] {
        let insertion = plan_bullet(contents, selector, false)
            .unwrap_or_else(|error| panic!("{selector:?}: {}", error.message));
        assert_eq!(insertion.created_section.as_deref(), created);
    }
}

const GENERATED_ALBUMS: &str = concat!(
    "# Body\n",
    "\n",
    "## Notebooks\n",
    "\n",
    "> [!notebooks]\n",
    ">\n",
    "> - **[[git|Git]]**\n",
    "\n",
    "## Albums\n",
    "\n",
    "> [!albums]\n",
    ">\n",
    "> - 🍽️ **[[eat|Restaurants]]** — Places.\n",
    "\n",
    "## Ideas\n",
    "\n",
    "- one\n",
    "\n",
    "## Tasks\n",
);

#[test]
fn generated_albums_section_is_never_completed() {
    let titles: Vec<String> =
        super::super::section_completion_rows(GENERATED_ALBUMS, "")
            .into_iter()
            .map(|row| row.title)
            .collect();
    assert_eq!(titles, vec!["Body".to_string(), "Ideas".to_string()]);
    assert!(
        super::super::section_completion_rows(GENERATED_ALBUMS, "albums")
            .is_empty()
    );
    assert!(
        super::super::section_completion_rows(GENERATED_ALBUMS, "al")
            .is_empty()
    );
    let headings: Vec<String> =
        super::super::non_tasks_section_headings(GENERATED_ALBUMS)
            .into_iter()
            .map(|heading| heading.title)
            .collect();
    assert_eq!(headings, vec!["Body".to_string(), "Ideas".to_string()]);
}

#[test]
fn generated_albums_section_is_never_a_bullet_target() {
    let (updated, _) =
        insert_bullet_line_with(GENERATED_ALBUMS, BULLET, Some("Ideas"), false);
    assert!(updated.contains(&format!("- one\n{BULLET}")), "{updated}");
    let callout = "> [!albums]\n>\n> - 🍽️ **[[eat|Restaurants]]** — Places.\n";
    assert!(updated.contains(callout), "{updated}");
    let before_block = updated.split("> [!albums]").next().unwrap();
    assert!(!before_block.contains(BULLET));
    let after_callout = updated.split(callout).nth(1).unwrap_or("");
    assert!(!after_callout.starts_with(BULLET));
}

#[test]
fn explicit_albums_selector_refuses_instead_of_creating() {
    // The catalog in this note, by any prefix; its full name even in a note
    // without one, since only its sync command writes that heading.
    for (contents, selector, exact) in [
        (GENERATED_ALBUMS, "albums", false),
        (GENERATED_ALBUMS, "Albums", true),
        (GENERATED_ALBUMS, "album", false),
        (GENERATED_ALBUMS, "al", false),
        ("## Ideas\n", "albums", false),
        ("## Ideas\n", "Albums", true),
        ("", "albums", false),
        (FENCED_CATALOGS, "albums", false),
    ] {
        let error =
            plan_bullet(contents, Some(selector), exact).expect_err(selector);
        assert_eq!(
            error.code(),
            Some("albums_section_generated"),
            "{selector}"
        );
        assert!(
            error.message.contains("generated album catalog"),
            "{selector}: {}",
            error.message
        );
        assert!(
            error.message.contains("bob albums sync"),
            "{selector}: {}",
            error.message
        );
    }
    // Another section, a new name, a bare `#`, and an eligible neighbor.
    for (contents, selector, created) in [
        (GENERATED_ALBUMS, Some("Ideas"), None),
        (GENERATED_ALBUMS, Some("zzz"), Some("Zzz")),
        (GENERATED_ALBUMS, None, None),
        ("## Albums\n\n## Albums Extra\n", Some("albums"), None),
        // A fenced example is not this note's catalog, so its prefix is free.
        (FENCED_CATALOGS, Some("al"), Some("Al")),
    ] {
        let insertion = plan_bullet(contents, selector, false)
            .unwrap_or_else(|error| panic!("{selector:?}: {}", error.message));
        assert_eq!(insertion.created_section.as_deref(), created);
    }
}

const GENERATED_PROJECTS: &str = concat!(
    "# Body\n",
    "\n",
    "## Projects\n",
    "\n",
    "> [!projects]\n",
    ">\n",
    "> - **[[child]]** — A child project.\n",
    "\n",
    "## Ideas\n",
    "\n",
    "- one\n",
);

#[test]
fn generated_projects_section_is_never_completed_or_a_bullet_target() {
    let titles: Vec<String> =
        super::super::section_completion_rows(GENERATED_PROJECTS, "")
            .into_iter()
            .map(|row| row.title)
            .collect();
    assert_eq!(titles, vec!["Body".to_string(), "Ideas".to_string()]);
    let headings: Vec<String> =
        super::super::non_tasks_section_headings(GENERATED_PROJECTS)
            .into_iter()
            .map(|heading| heading.title)
            .collect();
    assert_eq!(headings, vec!["Body".to_string(), "Ideas".to_string()]);

    let (updated, _) = insert_bullet_line_with(
        GENERATED_PROJECTS,
        BULLET,
        Some("Ideas"),
        false,
    );
    assert!(updated.contains(&format!("- one\n{BULLET}")), "{updated}");
    let callout = "> [!projects]\n>\n> - **[[child]]** — A child project.\n";
    assert!(updated.contains(callout), "{updated}");
    assert!(!updated
        .split(callout)
        .nth(1)
        .unwrap_or("")
        .starts_with(BULLET));
}

#[test]
fn explicit_projects_selector_refuses_instead_of_creating() {
    // The catalog in this note, by any prefix; its full name even in a note
    // without one, since only its sync command writes that heading.
    for (contents, selector, exact) in [
        (GENERATED_PROJECTS, "projects", false),
        (GENERATED_PROJECTS, "Projects", true),
        (GENERATED_PROJECTS, "project", false),
        (GENERATED_PROJECTS, "pro", false),
        ("## Ideas\n", "projects", false),
        ("## Ideas\n", "Projects", true),
        ("", "projects", false),
        (FENCED_CATALOGS, "projects", false),
    ] {
        let error =
            plan_bullet(contents, Some(selector), exact).expect_err(selector);
        assert_eq!(
            error.code(),
            Some("projects_section_generated"),
            "{selector}"
        );
        assert!(
            error.message.contains("generated sub-project catalog"),
            "{selector}: {}",
            error.message
        );
        assert!(
            error.message.contains("bob projects sync"),
            "{selector}: {}",
            error.message
        );
    }
    // Another section, a new name, a bare `#`, and an eligible neighbor.
    for (contents, selector, created) in [
        (GENERATED_PROJECTS, Some("Ideas"), None),
        (GENERATED_PROJECTS, Some("zzz"), Some("Zzz")),
        (GENERATED_PROJECTS, None, None),
        ("## Projects\n\n## Projects Extra\n", Some("projects"), None),
        // A fenced example is not this note's catalog, so its prefix is free.
        (FENCED_CATALOGS, Some("pro"), Some("Pro")),
    ] {
        let insertion = plan_bullet(contents, selector, false)
            .unwrap_or_else(|error| panic!("{selector:?}: {}", error.message));
        assert_eq!(insertion.created_section.as_deref(), created);
    }
}

const GENERATED_AREAS: &str = concat!(
    "# Body\n",
    "\n",
    "## Areas\n",
    "\n",
    "> [!areas]\n",
    ">\n",
    "> - **[[child]]**\n",
    "\n",
    "## Ideas\n",
    "\n",
    "- one\n",
);

#[test]
fn generated_areas_section_is_never_completed_or_a_bullet_target() {
    let titles: Vec<String> =
        super::super::section_completion_rows(GENERATED_AREAS, "")
            .into_iter()
            .map(|row| row.title)
            .collect();
    assert_eq!(titles, vec!["Body".to_string(), "Ideas".to_string()]);
    let headings: Vec<String> =
        super::super::non_tasks_section_headings(GENERATED_AREAS)
            .into_iter()
            .map(|heading| heading.title)
            .collect();
    assert_eq!(headings, vec!["Body".to_string(), "Ideas".to_string()]);

    let (updated, _) =
        insert_bullet_line_with(GENERATED_AREAS, BULLET, Some("Ideas"), false);
    assert!(updated.contains(&format!("- one\n{BULLET}")), "{updated}");
    let callout = "> [!areas]\n>\n> - **[[child]]**\n";
    assert!(updated.contains(callout), "{updated}");
    assert!(!updated
        .split(callout)
        .nth(1)
        .unwrap_or("")
        .starts_with(BULLET));
}

#[test]
fn explicit_areas_selector_refuses_instead_of_creating() {
    // The catalog in this note, by any prefix; its full name even in a note
    // without one, since only its sync command writes that heading.
    for (contents, selector, exact) in [
        (GENERATED_AREAS, "areas", false),
        (GENERATED_AREAS, "Areas", true),
        (GENERATED_AREAS, "area", false),
        (GENERATED_AREAS, "ar", false),
        ("## Ideas\n", "areas", false),
        ("## Ideas\n", "Areas", true),
        ("", "areas", false),
        (FENCED_CATALOGS, "areas", false),
    ] {
        let error =
            plan_bullet(contents, Some(selector), exact).expect_err(selector);
        assert_eq!(error.code(), Some("areas_section_generated"), "{selector}");
        assert!(
            error.message.contains("generated sub-area catalog"),
            "{selector}: {}",
            error.message
        );
        assert!(
            error.message.contains("bob areas sync"),
            "{selector}: {}",
            error.message
        );
    }
    // Another section, a new name, a bare `#`, and an eligible neighbor.
    for (contents, selector, created) in [
        (GENERATED_AREAS, Some("Ideas"), None),
        (GENERATED_AREAS, Some("zzz"), Some("Zzz")),
        (GENERATED_AREAS, None, None),
        ("## Areas\n\n## Areas Extra\n", Some("areas"), None),
        // A fenced example is not this note's catalog, so its prefix is free.
        (FENCED_CATALOGS, Some("ar"), Some("Ar")),
    ] {
        let insertion = plan_bullet(contents, selector, false)
            .unwrap_or_else(|error| panic!("{selector:?}: {}", error.message));
        assert_eq!(insertion.created_section.as_deref(), created);
    }
}

#[test]
fn heading_matches_bullet_selector_is_raw_or_identity() {
    assert!(super::super::heading_matches_bullet_selector(
        "Ideas",
        Some("Id"),
        false,
        false,
    ));
    assert!(!super::super::heading_matches_bullet_selector(
        "Future Work",
        Some("future-work"),
        false,
        false,
    ));
}

#[test]
fn section_completion_slug_query_matches_spaced_title() {
    let contents = "## Future Work\nnotes\n## Ideas\nmore\n";
    let rows = super::super::section_completion_rows(contents, "future-w");
    assert_eq!(
        rows.iter()
            .map(|row| row.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Future Work"]
    );
    assert_eq!(rows[0].replacement, "future-work");
}

fn quoted_selector(title: &str) -> String {
    format!("\"{}\"", title.replace('\\', "\\\\").replace('"', "\\\""))
}

fn completion_pairs(contents: &str) -> Vec<(String, String)> {
    super::super::section_completion_rows(contents, "")
        .into_iter()
        .map(|row| (row.title, row.replacement))
        .collect()
}

#[test]
fn section_completion_omits_selectors_that_cannot_round_trip() {
    let quote_leading_spaced = concat!(
        "PREAMBLE\n",
        "## \"Future Work\"\n",
        "TARGET\n",
        "## future-work\n",
        "DECOY\n",
    );
    let quote_leading_word = concat!(
        "PREAMBLE\n",
        "## \"Quoted\"\n",
        "TARGET\n",
        "## quoted\n",
        "DECOY\n",
    );
    let curly_spaced = concat!(
        "PREAMBLE\n",
        "## “Future Work”\n",
        "TARGET\n",
        "## future-work\n",
        "DECOY\n",
    );
    let curly_word = concat!(
        "PREAMBLE\n",
        "## “Quoted”\n",
        "TARGET\n",
        "## quoted\n",
        "DECOY\n",
    );
    let escaped = concat!(
        "PREAMBLE\n",
        "## Say \"hi\" \\ there\n",
        "TARGET\n",
        "## say-\"hi\"-\\-there\n",
        "DECOY\n",
    );
    let duplicates = concat!(
        "PREAMBLE\n",
        "## Ideas\n",
        "FIRST\n",
        "## Ideas\n",
        "SECOND\n",
    );
    let case_variants = concat!(
        "PREAMBLE\n",
        "## Ideas\n",
        "FIRST\n",
        "## ideas\n",
        "SECOND\n",
    );
    let h1_shadowed =
        concat!("PREAMBLE\n", "# Ideas\n", "H1\n", "## Ideas\n", "H2\n",);

    assert_eq!(
        completion_pairs(quote_leading_spaced),
        vec![
            (
                "\"Future Work\"".to_string(),
                quoted_selector("\"Future Work\""),
            ),
            ("future-work".to_string(), "future-work".to_string()),
        ]
    );
    assert_eq!(
        completion_pairs(quote_leading_word),
        vec![
            ("\"Quoted\"".to_string(), quoted_selector("\"Quoted\"")),
            ("quoted".to_string(), "quoted".to_string()),
        ]
    );
    assert_eq!(
        completion_pairs(curly_spaced),
        vec![
            (
                "“Future Work”".to_string(),
                quoted_selector("“Future Work”"),
            ),
            ("future-work".to_string(), "future-work".to_string()),
        ]
    );
    assert_eq!(
        completion_pairs(curly_word),
        vec![
            ("“Quoted”".to_string(), quoted_selector("“Quoted”")),
            ("quoted".to_string(), "quoted".to_string()),
        ]
    );
    assert_eq!(
        completion_pairs(escaped),
        vec![
            (
                "Say \"hi\" \\ there".to_string(),
                quoted_selector("Say \"hi\" \\ there"),
            ),
            (
                "say-\"hi\"-\\-there".to_string(),
                "say-\"hi\"-\\-there".to_string(),
            ),
        ]
    );
    assert_eq!(
        completion_pairs(duplicates),
        vec![("Ideas".to_string(), "Ideas".to_string())]
    );
    assert_eq!(
        completion_pairs(case_variants),
        vec![("Ideas".to_string(), "Ideas".to_string())]
    );
    assert_eq!(
        completion_pairs(h1_shadowed),
        vec![("Ideas".to_string(), "Ideas".to_string())]
    );
}

const ARTICLE_SECTIONS: &str = concat!(
    "---\n",
    "type: \"[[article]]\"\n",
    "---\n",
    "\n",
    "# 1. Title\n",
    "\n",
    "## 1.1 Intro\n",
    "intro\n",
    "## 1.2 Skills\n",
    "skills\n",
    "## 1.3 Agent CLIs\n",
    "agents\n",
    "### 1.3.1 Nested\n",
    "nested\n",
    "## 1.4 Later\n",
    "later\n",
);

fn article_with_bullet_in_agent_clis() -> String {
    ARTICLE_SECTIONS.replace(
        "## 1.3 Agent CLIs\nagents\n",
        &format!("## 1.3 Agent CLIs\n\n{BULLET}\n\nagents\n"),
    )
}

#[test]
fn article_prefix_matches_de_numbered_identity() {
    assert_eq!(
        insert_bullet_line(ARTICLE_SECTIONS, BULLET, Some("agent")),
        (article_with_bullet_in_agent_clis(), Placement::Inserted)
    );
}

#[test]
fn article_prefix_prefers_raw_number_in_document_order() {
    assert_eq!(
        insert_bullet_line(ARTICLE_SECTIONS, BULLET, Some("1.3")),
        (article_with_bullet_in_agent_clis(), Placement::Inserted)
    );
}

#[test]
fn article_exact_section_matches_de_numbered_identity() {
    assert_eq!(
        insert_bullet_line_with(
            ARTICLE_SECTIONS,
            BULLET,
            Some("Agent CLIs"),
            true,
        ),
        (article_with_bullet_in_agent_clis(), Placement::Inserted)
    );
}

#[test]
fn article_exact_section_matches_stale_number() {
    assert_eq!(
        insert_bullet_line_with(
            ARTICLE_SECTIONS,
            BULLET,
            Some("1.4 Agent CLIs"),
            true,
        ),
        (article_with_bullet_in_agent_clis(), Placement::Inserted)
    );
}

#[test]
fn article_exact_raw_title_match_precedes_earlier_identity_match() {
    let contents = concat!(
        "---\n",
        "type: \"[[article]]\"\n",
        "---\n",
        "### 1.1.1 Examples\n",
        "first\n",
        "### 1.2.1 Examples\n",
        "second\n",
    );
    let expected = format!(
        "---\ntype: \"[[article]]\"\n---\n### 1.1.1 Examples\nfirst\n### 1.2.1 Examples\n\n{BULLET}\n\nsecond\n"
    );
    assert_eq!(
        insert_bullet_line_with(contents, BULLET, Some("1.2.1 Examples"), true,),
        (expected, Placement::Inserted)
    );
}

#[test]
fn article_exact_section_matches_plain_identity() {
    let contents = concat!(
        "---\n",
        "type: \"[[article]]\"\n",
        "---\n",
        "## 1.3 **Agent CLIs**\n",
        "agents\n",
    );
    assert_eq!(
        insert_bullet_line_with(
            contents,
            BULLET,
            Some("Agent CLIs"),
            true,
        ),
        (
            format!(
                "---\ntype: \"[[article]]\"\n---\n## 1.3 **Agent CLIs**\n\n{BULLET}\n\nagents\n"
            ),
            Placement::Inserted,
        )
    );
}

#[test]
fn non_article_numbered_heading_keeps_raw_title_matching() {
    let contents = "# Title\n## 1.3 Agent CLIs\nagents\n";
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("agent")),
        (
            format!("{contents}\n## Agent\n\n{BULLET}\n"),
            Placement::Appended,
        )
    );
    assert_eq!(
        insert_bullet_line_with(contents, BULLET, Some("Agent CLIs"), true,),
        (
            format!("{contents}\n## Agent CLIs\n\n{BULLET}\n"),
            Placement::Appended,
        )
    );
    assert_eq!(
        insert_bullet_line(contents, BULLET, Some("1.3")),
        (
            format!("# Title\n## 1.3 Agent CLIs\n\n{BULLET}\n\nagents\n"),
            Placement::Inserted,
        )
    );
}
