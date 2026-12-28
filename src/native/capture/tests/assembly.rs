//! Capture assembly, managed logs, and Pomodoro selection tests.
use super::*;

fn hermetic_name_guard() -> (tempfile::TempDir, crate::native::env::TestEnvGuard)
{
    let dir = tempfile::tempdir().expect("temp dir");
    let config = dir.path().join("config.yml");
    let guard = crate::native::env::TestEnvGuard::set(&[(
        "BOB_CONFIG_FILE",
        Some(config.as_os_str()),
    )]);
    (dir, guard)
}

fn block_rows_text(rows: &[BlockRow]) -> String {
    block_text(rows)
}

#[test]
fn assembles_capture_block_with_clip_children_then_schedule_log() {
    let capture_line = "- [?] #task someday idea [created::2026-08-07] [priority::lowest] [scheduled::2026-11-02]";
    let clip_rows = rows_with_role(
        &[
            "\t- clip child one".to_string(),
            "\t- clip child two".to_string(),
        ],
        output::PreviewRowRole::Clip,
    );
    let schedule_log_lines = vec![
        "\t- 🗓️ **SCHEDULE LOG**".to_string(),
        "\t\t- *2026-11-02* — 🎲 P0 → P4 · in **91** (91–365) days".to_string(),
    ];

    let rows = assemble_capture_block(
        capture_line,
        &[],
        &clip_rows,
        Some(&schedule_log_lines),
    );

    assert_eq!(
        block_rows_text(&rows),
        [
            capture_line,
            "\t- clip child one",
            "\t- clip child two",
            "\t- 🗓️ **SCHEDULE LOG**",
            "\t\t- *2026-11-02* — 🎲 P0 → P4 · in **91** (91–365) days",
        ]
        .join("\n")
    );
    assert_eq!(
        rows.iter().map(|row| row.role).collect::<Vec<_>>(),
        [
            output::PreviewRowRole::Parent,
            output::PreviewRowRole::Clip,
            output::PreviewRowRole::Clip,
            output::PreviewRowRole::Log,
            output::PreviewRowRole::Log,
        ]
    );
}

#[test]
fn assembles_capture_block_with_sub_bullets_before_clip_and_schedule_log() {
    let capture_line = "- [ ] #task plan trip [created::2026-08-07]";
    let child_rows = rows_with_role(
        &[
            "\t- book flights".to_string(),
            "\t- reserve hotel".to_string(),
        ],
        output::PreviewRowRole::Authored,
    );
    let clip_rows = rows_with_role(
        &["\t- clip child".to_string()],
        output::PreviewRowRole::Clip,
    );
    let schedule_log_lines = vec!["\t- 🗓️ **SCHEDULE LOG**".to_string()];

    let rows = assemble_capture_block(
        capture_line,
        &child_rows,
        &clip_rows,
        Some(&schedule_log_lines),
    );

    assert_eq!(
        block_rows_text(&rows),
        [
            capture_line,
            "\t- book flights",
            "\t- reserve hotel",
            "\t- clip child",
            "\t- 🗓️ **SCHEDULE LOG**",
        ]
        .join("\n")
    );
}

#[test]
fn recognizes_plugin_compatible_managed_log_markers() {
    let accepted = [
        ("\t- 🗓️ **SCHEDULE LOG**", ManagedTaskLogKind::Schedule),
        ("  * **SCHEDULE LOG**", ManagedTaskLogKind::Schedule),
        ("\t+ **SCHEDULE LOG:**", ManagedTaskLogKind::Schedule),
        ("  1. **Schedule log:**", ManagedTaskLogKind::Schedule),
        ("2) 🗓️ **Schedule log**", ManagedTaskLogKind::Schedule),
        ("\t- 🛠️ **WORK LOG**", ManagedTaskLogKind::Work),
        ("  * **WORK LOG**", ManagedTaskLogKind::Work),
        ("\t+ **Work log:**", ManagedTaskLogKind::Work),
        ("  10. **Work log**", ManagedTaskLogKind::Work),
        ("3) 🛠️ **WORK LOG:**", ManagedTaskLogKind::Work),
        ("\t- 🥀 **ROTTEN LOG**", ManagedTaskLogKind::Rotten),
        ("  * **ROTTEN LOG**", ManagedTaskLogKind::Rotten),
        ("\t+ **ROTTEN LOG:**", ManagedTaskLogKind::Rotten),
        ("  1. **Rotten log:**", ManagedTaskLogKind::Rotten),
        ("2) 🥀 **Rotten log**", ManagedTaskLogKind::Rotten),
        ("\t- 🥀️ **ROTTEN LOG**", ManagedTaskLogKind::Rotten),
        ("  * 🥀️ **Rotten log:**", ManagedTaskLogKind::Rotten),
        ("\t- 📬 **REOPEN LOG**", ManagedTaskLogKind::Reopen),
        ("  * **REOPEN LOG**", ManagedTaskLogKind::Reopen),
        ("\t+ **Reopen log:**", ManagedTaskLogKind::Reopen),
        ("  1. **Reopen log**", ManagedTaskLogKind::Reopen),
        ("2) 📬 **Reopen log**", ManagedTaskLogKind::Reopen),
        ("\t- 🤖 **AGENT LOG**", ManagedTaskLogKind::Agent),
        ("  * **AGENT LOG**", ManagedTaskLogKind::Agent),
        ("\t+ 🤖 **Agent log:**", ManagedTaskLogKind::Agent),
    ];
    for (line, kind) in accepted {
        assert_eq!(parse_managed_task_log_marker(line), Some(kind), "{line}");
    }

    for line in [
        "\t- **SCHEDULE LOG** trailing",
        "\t- **schedule log**",
        "\t- **Schedule Log**",
        "\t- **WORK LOG** extra",
        "\t- **work log**",
        "\t- **Work Log:**",
        "\t- **ROTTEN LOG** trailing",
        "\t- **rotten log**",
        "\t- **Rotten Log:**",
        "\t- **REOPEN LOG** trailing",
        "\t- **reopen log**",
        "\t- **Reopen Log:**",
        "\t- SCHEDULE LOG",
        "\t- [ ] 🗓️ **SCHEDULE LOG**",
        "\t- 🗓️ **WORK LOG**",
        "\t- 🛠️ **SCHEDULE LOG**",
        "\t- 🗓️**SCHEDULE LOG**",
        "\t- 🗓️ **ROTTEN LOG**",
        "\t- 🛠️ **ROTTEN LOG**",
        "\t- 🥀 **SCHEDULE LOG**",
        "\t- 🥀 **WORK LOG**",
        "\t- 🥀**ROTTEN LOG**",
        "\t- 📬 **WORK LOG**",
        "\t- 📬**REOPEN LOG**",
        "\t- 📬 **REOPEN LOG** trailing",
        "- [ ] #task 🗓️ **SCHEDULE LOG**",
        "- [ ] #task 🥀 **ROTTEN LOG**",
        // Depends-On lines are never managed logs
        // (`docs/task-dependencies.md` §2.4).
        "\t- ⛓️ **DEPENDS ON:** [[#^a]]",
        "\t- **DEPENDS ON:** [[#^a]]",
        "\t- 🔗 **DEPENDENCIES:** [[#^a]]",
    ] {
        assert_eq!(parse_managed_task_log_marker(line), None, "{line}");
    }
}

#[test]
fn finds_the_earliest_direct_child_managed_log() {
    let example = concat!(
        "- [ ] #task Parent\n",
        "  ```sase\n",
        "  - ```\n",
        "  - 🗓️ **SCHEDULE LOG**\n",
        "  ```\n",
        "  - 🛠️ **WORK LOG**\n",
    );
    let lines = line_spans(example);
    let index = crate::native::markdown::MarkdownIndex::parse(example);
    assert_eq!(
        first_direct_managed_log_start(&lines, &index, 0, example.len()),
        example.find("  - 🛠️ **WORK LOG**"),
    );
    let both_logs = concat!(
        "- [ ] #task Parent\n",
        "\t- keep me\n",
        "\t- 🛠️ **WORK LOG**\n",
        "\t\t- *2026-08-15* — work\n",
        "\t- 🗓️ **SCHEDULE LOG**\n",
        "\t\t- *2026-08-01* — scheduled\n",
    );
    let lines = line_spans(both_logs);
    let index = crate::native::markdown::MarkdownIndex::parse(both_logs);
    assert_eq!(
        first_direct_managed_log_start(&lines, &index, 0, both_logs.len()),
        Some(both_logs.find("\t- 🛠️ **WORK LOG**").expect("work log")),
    );

    let schedule_first = concat!(
        "- [ ] #task Parent\n",
        "\t- 🗓️ **SCHEDULE LOG**\n",
        "\t\t- *2026-08-01* — scheduled\n",
        "\t- 🛠️ **WORK LOG**\n",
    );
    let lines = line_spans(schedule_first);
    let index = crate::native::markdown::MarkdownIndex::parse(schedule_first);
    assert_eq!(
        first_direct_managed_log_start(&lines, &index, 0, schedule_first.len()),
        Some(lines[0].end),
    );

    let nested_only = concat!(
        "- [ ] #task Parent\n",
        "\t- child\n",
        "\t\t- 🗓️ **SCHEDULE LOG**\n",
        "\t- other\n",
    );
    let lines = line_spans(nested_only);
    let index = crate::native::markdown::MarkdownIndex::parse(nested_only);
    assert_eq!(
        first_direct_managed_log_start(&lines, &index, 0, nested_only.len()),
        None
    );

    let sibling_log = concat!(
        "- [ ] #task Parent\n",
        "\t- child\n",
        "- [ ] #task Other\n",
        "\t- 🗓️ **SCHEDULE LOG**\n",
    );
    let lines = line_spans(sibling_log);
    let index = crate::native::markdown::MarkdownIndex::parse(sibling_log);
    assert_eq!(
        first_direct_managed_log_start(&lines, &index, 0, lines[1].end),
        None
    );

    let lookalike = concat!(
        "- [ ] #task Parent\n",
        "\t- **SCHEDULE LOG** trailing\n",
        "\t- **schedule log**\n",
    );
    let lines = line_spans(lookalike);
    let index = crate::native::markdown::MarkdownIndex::parse(lookalike);
    assert_eq!(
        first_direct_managed_log_start(&lines, &index, 0, lookalike.len()),
        None
    );

    let rotten_only = concat!(
        "- [ ] #task Parent\n",
        "\t- keep me\n",
        "\t- 🥀 **ROTTEN LOG**\n",
        "\t\t- *2026-10-16* — old reason · kept 2×\n",
    );
    let lines = line_spans(rotten_only);
    let index = crate::native::markdown::MarkdownIndex::parse(rotten_only);
    assert_eq!(
        first_direct_managed_log_start(&lines, &index, 0, rotten_only.len()),
        Some(
            rotten_only
                .find("\t- 🥀 **ROTTEN LOG**")
                .expect("rotten log")
        ),
    );

    let rotten_before_work = concat!(
        "- [ ] #task Parent\n",
        "\t- 🥀 **ROTTEN LOG**\n",
        "\t\t- *2026-10-16* — old reason · kept 2×\n",
        "\t- 🛠️ **WORK LOG**\n",
        "\t\t- *2026-10-20* — work\n",
    );
    let lines = line_spans(rotten_before_work);
    let index =
        crate::native::markdown::MarkdownIndex::parse(rotten_before_work);
    assert_eq!(
        first_direct_managed_log_start(
            &lines,
            &index,
            0,
            rotten_before_work.len()
        ),
        Some(
            rotten_before_work
                .find("\t- 🥀 **ROTTEN LOG**")
                .expect("rotten log")
        ),
    );
}

#[test]
fn finds_the_direct_child_schedule_log_only() {
    let work_before_schedule = concat!(
        "- [ ] #task Parent\n",
        "\t- 🛠️ **WORK LOG**\n",
        "\t\t- *2026-08-15* — work\n",
        "\t- 🗓️ **SCHEDULE LOG**\n",
        "\t\t- *2026-08-01* — scheduled\n",
    );
    let lines = line_spans(work_before_schedule);
    let index =
        crate::native::markdown::MarkdownIndex::parse(work_before_schedule);
    assert_eq!(
        first_direct_schedule_log_start(
            &lines,
            &index,
            0,
            work_before_schedule.len()
        ),
        Some(
            work_before_schedule
                .find("\t- 🗓️ **SCHEDULE LOG**")
                .expect("schedule log")
        ),
    );

    let reopen_only = concat!(
        "- [ ] #task Parent\n",
        "\t- 📬 **REOPEN LOG**\n",
        "\t\t- _2026-08-01 09:00_ — bounced\n",
    );
    let lines = line_spans(reopen_only);
    let index = crate::native::markdown::MarkdownIndex::parse(reopen_only);
    assert_eq!(
        first_direct_schedule_log_start(&lines, &index, 0, reopen_only.len()),
        None
    );

    let rotten_only = concat!(
        "- [ ] #task Parent\n",
        "\t- 🥀 **ROTTEN LOG**\n",
        "\t\t- *2026-10-16* — old reason · kept 2×\n",
    );
    let lines = line_spans(rotten_only);
    let index = crate::native::markdown::MarkdownIndex::parse(rotten_only);
    assert_eq!(
        first_direct_schedule_log_start(&lines, &index, 0, rotten_only.len()),
        None
    );
}

#[test]
fn sub_bullet_insertion_keeps_dependency_lines_first() {
    // A Depends-On line is neither a section title nor a managed log, so
    // capture inserts new sub-bullets after it: the managed-log anchor
    // skips the line, and without logs the block end is past it
    // (`docs/task-dependencies.md` §§2.1, 2.4).
    let with_log = concat!(
        "- [ ] #task Parent ^parent\n",
        "\t- ⛓️ **DEPENDS ON:** [[#^dep]]\n",
        "\t- 🗓️ **SCHEDULE LOG**\n",
        "\t\t- *2026-08-01* — scheduled\n",
    );
    let lines = line_spans(with_log);
    let index = crate::native::markdown::MarkdownIndex::parse(with_log);
    assert_eq!(
        first_direct_managed_log_start(&lines, &index, 0, with_log.len()),
        Some(with_log.find("\t- 🗓️ **SCHEDULE LOG**").expect("log line")),
    );

    let line_only = concat!(
        "- [ ] #task Parent ^parent\n",
        "\t- ⛓️ **DEPENDS ON:** [[#^dep]]\n",
    );
    let lines = line_spans(line_only);
    let index = crate::native::markdown::MarkdownIndex::parse(line_only);
    assert_eq!(
        first_direct_managed_log_start(&lines, &index, 0, line_only.len()),
        None,
    );
}

#[test]
fn formats_task_line() {
    assert_eq!(
        format_task_line("buy milk", "2026-06-15", None, None, None),
        "- [ ] #task buy milk [created::2026-06-15]"
    );
    assert_eq!(
        format_task_line(
            "buy milk",
            "2026-06-15",
            None,
            None,
            Some("2026-06-16"),
        ),
        "- [?] #task buy milk [created::2026-06-15] [scheduled::2026-06-16]"
    );
    assert_eq!(
        format_task_line(
            "buy milk",
            "2026-06-15",
            None,
            Some(("priority", "high")),
            None,
        ),
        "- [ ] #task buy milk [created::2026-06-15] [priority::high]"
    );
    assert_eq!(
        format_task_line(
            "buy milk",
            "2026-06-15",
            None,
            Some(("priority", "high")),
            Some("2026-06-16"),
        ),
        "- [?] #task buy milk [created::2026-06-15] [priority::high] [scheduled::2026-06-16]"
    );
}

#[test]
fn formats_task_with_block_id_as_ordinary_task_with_final_block_id() {
    assert_eq!(
        format_task_line_with_status(
            " ",
            "Some foobar task.",
            "2026-07-10",
            None,
            None,
            None,
            Some("foobar"),
        ),
        "- [ ] #task Some foobar task. [created::2026-07-10] ^foobar"
    );
    assert_eq!(
        format_task_line_with_status(
            " ",
            "Some foobar task.",
            "2026-07-10",
            None,
            Some(("priority", "lowest")),
            Some("2026-07-12"),
            Some("foobar"),
        ),
        "- [?] #task Some foobar task. [created::2026-07-10] [priority::lowest] [scheduled::2026-07-12] ^foobar"
    );
}

#[test]
fn formats_pomodoro_task_with_block_id_as_final_token() {
    assert_eq!(
        format_pomodoro_task_line(
            "Some foobar task.",
            "2026-07-10",
            None,
            None,
            None,
            "foobar",
        ),
        "- [*] #task Some foobar task. [created::2026-07-10] ^foobar"
    );
    assert_eq!(
        format_pomodoro_task_line(
            "Some foobar task.",
            "2026-07-10",
            None,
            None,
            Some("2026-07-12"),
            "foobar",
        ),
        "- [?] #task Some foobar task. [created::2026-07-10] [scheduled::2026-07-12] ^foobar"
    );
    assert_eq!(
        format_pomodoro_task_line(
            "Some foobar task.",
            "2026-07-10",
            None,
            Some(("priority", "lowest")),
            Some("2026-07-12"),
            "foobar",
        ),
        "- [?] #task Some foobar task. [created::2026-07-10] [priority::lowest] [scheduled::2026-07-12] ^foobar"
    );
}

fn birth_minute() -> Option<chrono::NaiveDateTime> {
    crate::native::task_fields::parse_strict_local_minute("2026-07-10T19:15")
}

#[test]
fn task_line_formatters_stamp_the_birth_minute_left_of_created() {
    assert_eq!(
        format_task_line("buy milk", "2026-07-10", birth_minute(), None, None),
        "- [ ] #task buy milk [created_at:: 2026-07-10T19:15] [created::2026-07-10]"
    );
    assert_eq!(
        format_task_line_with_status(
            " ",
            "Some foobar task.",
            "2026-07-10",
            birth_minute(),
            Some(("priority", "lowest")),
            Some("2026-07-12"),
            Some("foobar"),
        ),
        "- [?] #task Some foobar task. [created_at:: 2026-07-10T19:15] [created::2026-07-10] [priority::lowest] [scheduled::2026-07-12] ^foobar"
    );
    assert_eq!(
        format_pomodoro_task_line(
            "Some foobar task.",
            "2026-07-10",
            birth_minute(),
            None,
            None,
            "foobar",
        ),
        "- [*] #task Some foobar task. [created_at:: 2026-07-10T19:15] [created::2026-07-10] ^foobar"
    );
    // The `%f` builder shares the same stamp.
    assert_eq!(
        format_task_line_with_status(
            "*",
            "buy milk",
            "2026-07-10",
            birth_minute(),
            None,
            None,
            None,
        ),
        "- [*] #task buy milk [created_at:: 2026-07-10T19:15] [created::2026-07-10]"
    );
}

#[test]
fn task_line_formatters_stay_date_only_when_the_witness_rule_refuses() {
    // `created` on another day than the minute.
    assert_eq!(
        format_task_line("buy milk", "2026-07-09", birth_minute(), None, None),
        "- [ ] #task buy milk [created::2026-07-09]"
    );
    // A typed recurrence never carries a birth minute.
    assert_eq!(
        format_task_line(
            "water plants [repeat:: every day]",
            "2026-07-10",
            birth_minute(),
            None,
            None,
        ),
        "- [ ] #task water plants [repeat:: every day] [created::2026-07-10]"
    );
}

#[test]
fn pomodoro_link_prefers_the_single_timed_open_entry() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [ ] Untimed first\n",
        "- [x] Completed (0800-0830)\n",
        "- [ ] (**0900-0930** [t:: 30m]) Timed\n",
        "  - existing child\n",
        "## Later\n",
        "- [ ] Outside (1000-1030)\n",
    );
    let insertion = insert_pomodoro_block_link(
        contents,
        "[[dev#^foobar]]",
        None,
        false,
        None,
    )
    .expect("select timed Pomodoro");
    let updated = insertion.updated;
    let placement = insertion.placement;
    assert_eq!(placement, Placement::Inserted);
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [ ] Untimed first\n",
            "- [x] Completed (0800-0830)\n",
            "- [ ] (**0900-0930** [t:: 30m]) Timed\n",
            "  - existing child\n",
            "  - [[dev#^foobar]]\n",
            "## Later\n",
            "- [ ] Outside (1000-1030)\n",
        )
    );
}

#[test]
fn pomodoro_link_falls_back_to_first_open_and_ignores_nested_tasks() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [x] Completed\n",
        "  - [ ] Nested (0800-0830)\n",
        "- [ ] First open\n",
        "- [ ] Second open\n",
    );
    let insertion = insert_pomodoro_block_link(
        contents,
        "[[dev#^fallback]]",
        None,
        false,
        None,
    )
    .expect("select first open Pomodoro");
    let updated = insertion.updated;
    let placement = insertion.placement;
    assert_eq!(placement, Placement::Inserted);
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [x] Completed\n",
            "  - [ ] Nested (0800-0830)\n",
            "- [ ] First open\n",
            "  - [[dev#^fallback]]\n",
            "- [ ] Second open\n",
        )
    );
}

#[test]
fn named_pomodoro_link_selects_placeholder_and_timed_entries() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [ ] (**0900-0930** [t:: 30m]) — CURRENT\n",
        "  - current child\n",
        "- [ ] () — BUGS\n",
    );
    let (updated, placement, selected, text) = insert_pomodoro_child_block(
        contents,
        "- [[dev#^fix]]",
        PomodoroSelection::NamedOrCreate {
            selector: "bugs",
            is_literal: false,
        },
    )
    .expect("select named placeholder");
    assert_eq!(placement, Placement::Appended);
    assert_eq!(selected, 3);
    assert_eq!(text, "() — BUGS");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [ ] (**0900-0930** [t:: 30m]) — CURRENT\n",
            "  - current child\n",
            "- [ ] () — BUGS\n",
            "  - [[dev#^fix]]\n",
        )
    );

    let (updated, _, selected, text) = insert_pomodoro_child_block(
        contents,
        "- [[dev#^now]]",
        PomodoroSelection::NamedOrCreate {
            selector: "current",
            is_literal: false,
        },
    )
    .expect("select named timed entry");
    assert_eq!(selected, 1);
    assert_eq!(text, "(**0900-0930** [t:: 30m]) — CURRENT");
    assert!(updated.contains("  - current child\n  - [[dev#^now]]\n"));
    assert!(!updated.contains("BUGS\n  - [[dev#^now]]"));
}

#[test]
fn named_pomodoro_link_first_duplicate_wins() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [ ] () — MEMORY\n",
        "- [ ] () — MEMORY\n",
    );
    let (updated, _, selected, _) = insert_pomodoro_child_block(
        contents,
        "- [[dev#^dup]]",
        PomodoroSelection::NamedOrCreate {
            selector: "memory",
            is_literal: false,
        },
    )
    .expect("first duplicate wins");
    assert_eq!(selected, 1);
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [ ] () — MEMORY\n",
            "  - [[dev#^dup]]\n",
            "- [ ] () — MEMORY\n",
        )
    );
}

#[test]
fn named_pomodoro_link_creates_placeholder_on_no_open_match() {
    let (_temp, _guard) = hermetic_name_guard();
    let completed = concat!(
        "## Pomodoros\n",
        "- [x] () — BUGS\n",
        "  - old bug\n",
        "- [ ] (**0900-0930**) — CURRENT\n",
        "  - current child\n",
        "- [ ] () — MEMORY\n",
    );
    let (updated, placement, selected, text) = insert_pomodoro_child_block(
        completed,
        "- [[dev#^id]]",
        PomodoroSelection::NamedOrCreate {
            selector: "bugs",
            is_literal: false,
        },
    )
    .expect("completed-only match seeds a future Pomodoro");
    assert_eq!(placement, Placement::Inserted);
    assert_eq!(selected, 5);
    assert_eq!(text, "() — BUGS");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [x] () — BUGS\n",
            "  - old bug\n",
            "- [ ] (**0900-0930**) — CURRENT\n",
            "  - current child\n",
            "- [ ] () — BUGS\n",
            "  - [[dev#^id]]\n",
            "- [ ] () — MEMORY\n",
        )
    );

    let (updated, _, selected, text) = insert_pomodoro_child_block(
        completed,
        "- [[dev#^id]]",
        PomodoroSelection::NamedOrCreate {
            selector: "memry",
            is_literal: false,
        },
    )
    .expect("nearby name creates rather than suggesting");
    assert_eq!(selected, 5);
    assert_eq!(text, "() — MEMRY");
    assert!(updated.contains("- [ ] () — MEMRY\n  - [[dev#^id]]\n"));

    let unnamed = "## Pomodoros\n- [ ] ()\n- [ ] (**0900-0930**)\n";
    let (updated, _, selected, text) = insert_pomodoro_child_block(
        unnamed,
        "- [[dev#^id]]",
        PomodoroSelection::NamedOrCreate {
            selector: "bugs",
            is_literal: false,
        },
    )
    .expect("unnamed open Pomodoros still allow creation");
    assert_eq!(selected, 3);
    assert_eq!(text, "() — BUGS");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [ ] ()\n",
            "- [ ] (**0900-0930**)\n",
            "- [ ] () — BUGS\n",
            "  - [[dev#^id]]\n",
        )
    );

    let closed = "## Pomodoros\n- [x] () — DONE\n";
    let (updated, _, selected, text) = insert_pomodoro_child_block(
        closed,
        "- [[dev#^id]]",
        PomodoroSelection::NamedOrCreate {
            selector: "bugs",
            is_literal: false,
        },
    )
    .expect("last completed anchors a new Pomodoro");
    assert_eq!(selected, 2);
    assert_eq!(text, "() — BUGS");
    assert_eq!(
        updated,
        "## Pomodoros\n- [x] () — DONE\n- [ ] () — BUGS\n  - [[dev#^id]]\n"
    );

    let listed = concat!(
        "## Pomodoros\n",
        "- [ ] () — ALPHA\n",
        "- [ ] () — BRAVO\n",
        "- [ ] () — CHARLIE\n",
    );
    let (updated, _, selected, text) = insert_pomodoro_child_block(
        listed,
        "- [[dev#^id]]",
        PomodoroSelection::NamedOrCreate {
            selector: "zzzz",
            is_literal: false,
        },
    )
    .expect("novel name inserts before first future entry");
    assert_eq!(selected, 1);
    assert_eq!(text, "() — ZZZZ");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [ ] () — ZZZZ\n",
            "  - [[dev#^id]]\n",
            "- [ ] () — ALPHA\n",
            "- [ ] () — BRAVO\n",
            "- [ ] () — CHARLIE\n",
        )
    );
}

#[test]
fn named_pomodoro_link_creates_in_empty_and_crlf_sections() {
    let (_temp, _guard) = hermetic_name_guard();
    let empty = concat!("## Pomodoros\n", "## Later\n");
    let (updated, placement, selected, text) = insert_pomodoro_child_block(
        empty,
        "- [[dev#^deep]]",
        PomodoroSelection::NamedOrCreate {
            selector: "deep-work",
            is_literal: false,
        },
    )
    .expect("create in an empty Pomodoros section");
    assert_eq!(placement, Placement::Inserted);
    assert_eq!(selected, 1);
    assert_eq!(text, "() — DEEP-WORK");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [ ] () — DEEP-WORK\n",
            "  - [[dev#^deep]]\n",
            "## Later\n",
        )
    );

    let crlf = concat!(
        "## Pomodoros\r\n",
        "- [x] Done\r\n",
        "\t- old child\r\n",
        "## Later\r\n",
    );
    let (updated, placement, selected, text) = insert_pomodoro_child_block(
        crlf,
        "- [[dev#^crlf]]",
        PomodoroSelection::NamedOrCreate {
            selector: "crlf-name",
            is_literal: false,
        },
    )
    .expect("create after completed CRLF block");
    assert_eq!(placement, Placement::Inserted);
    assert_eq!(selected, 3);
    assert_eq!(text, "() — CRLF-NAME");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\r\n",
            "- [x] Done\r\n",
            "\t- old child\r\n",
            "- [ ] () — CRLF-NAME\r\n",
            "\t- [[dev#^crlf]]\r\n",
            "## Later\r\n",
        )
    );
}

#[test]
fn named_pomodoro_creation_ignores_cancelled_nested_and_fenced_entries() {
    let (_temp, _guard) = hermetic_name_guard();
    let contents = concat!(
        "```md\n",
        "## Pomodoros\n",
        "- [x] Fenced done\n",
        "```\n",
        "## Pomodoros\n",
        "- [-] Cancelled ()\n",
        "  - [x] Nested done (0800-0830)\n",
        "- [ ] Future ()\n",
    );
    let (updated, _, selected, text) = insert_pomodoro_child_block(
        contents,
        "- [[dev#^real]]",
        PomodoroSelection::NamedOrCreate {
            selector: "real",
            is_literal: false,
        },
    )
    .expect("ignored lookalikes do not anchor creation");
    assert_eq!(selected, 7);
    assert_eq!(text, "() — REAL");
    assert!(updated.ends_with(concat!(
        "- [-] Cancelled ()\n",
        "  - [x] Nested done (0800-0830)\n",
        "- [ ] () — REAL\n",
        "  - [[dev#^real]]\n",
        "- [ ] Future ()\n",
    )));
}

#[test]
fn named_pomodoro_link_bypasses_multiple_open_timed_guard() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [ ] (0800-0830) — ONE\n",
        "- [ ] (**0900-0930**) — TWO\n",
    );
    let error = insert_pomodoro_child_block(
        contents,
        "- [[dev#^id]]",
        PomodoroSelection::CurrentOrFuture,
    )
    .expect_err("implicit stays ambiguous");
    assert!(
        error.message.contains("multiple open timed Pomodoros"),
        "{error:?}"
    );

    let (updated, _, selected, text) = insert_pomodoro_child_block(
        contents,
        "- [[dev#^id]]",
        PomodoroSelection::NamedOrCreate {
            selector: "two",
            is_literal: false,
        },
    )
    .expect("named selector is explicit");
    assert_eq!(selected, 2);
    assert_eq!(text, "(**0900-0930**) — TWO");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [ ] (0800-0830) — ONE\n",
            "- [ ] (**0900-0930**) — TWO\n",
            "  - [[dev#^id]]\n",
        )
    );

    let error = insert_pomodoro_child_block(
        contents,
        "- [[dev#^new]]",
        PomodoroSelection::NamedOrCreate {
            selector: "three",
            is_literal: false,
        },
    )
    .expect_err("named creation needs an unambiguous current anchor");
    assert!(
        error.message.contains("multiple open timed Pomodoros"),
        "{error:?}"
    );
}

#[test]
fn pomodoro_link_rejects_missing_section_target_and_timed_ambiguity() {
    for (contents, expected) in [
        ("## Notes\n- [ ] (0800-0830) Outside\n", "no Pomodoros"),
        ("## Pomodoros\n- [x] Complete\n", "no eligible"),
        (
            "## Pomodoros\n- [ ] (0800-0830) One\n- [ ] (**0900-0930**) Two\n",
            "multiple open timed",
        ),
    ] {
        let error = insert_pomodoro_block_link(
            contents,
            "[[dev#^id]]",
            None,
            false,
            None,
        )
        .expect_err("invalid ledger should fail");
        assert!(error.message.contains(expected), "{error:?}");
    }
}

#[test]
fn pomodoro_link_preserves_crlf_and_reuses_nearby_child_indentation() {
    let contents = concat!(
        "## Pomodoros\r\n",
        "- [x] Old\r\n",
        "\t- old child\r\n",
        "- [ ] Next\r\n",
    );
    let insertion =
        insert_pomodoro_block_link(contents, "[[dev#^id]]", None, false, None)
            .expect("insert CRLF link");
    let updated = insertion.updated;
    let placement = insertion.placement;
    assert_eq!(placement, Placement::Appended);
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\r\n",
            "- [x] Old\r\n",
            "\t- old child\r\n",
            "- [ ] Next\r\n",
            "\t- [[dev#^id]]\r\n",
        )
    );
}

#[test]
fn pomodoro_section_scan_ignores_fenced_lookalikes() {
    let contents = concat!(
        "```md\n",
        "## Pomodoros\n",
        "- [ ] (0800-0830) Example\n",
        "```\n",
        "## Pomodoros\n",
        "- [ ] Real\n",
    );
    let updated = insert_pomodoro_block_link(
        contents,
        "[[dev#^real]]",
        None,
        false,
        None,
    )
    .expect("find real section")
    .updated;
    assert!(updated.ends_with("- [ ] Real\n  - [[dev#^real]]\n"));
    assert!(!updated.contains("Example\n  - [[dev#^real]]"));
}

#[test]
fn pomodoro_note_current_wins_over_a_completed_entry() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [x] Done (0900-0930)\n",
        "- [ ] Focus (1000-1030)\n",
    );
    for selection in [
        PomodoroSelection::CurrentOrLastCompleted,
        PomodoroSelection::CurrentOrFuture,
    ] {
        let (updated, placement, selected, text) =
            insert_pomodoro_child_block(contents, "- note this", selection)
                .expect("select current Pomodoro");
        assert_eq!(placement, Placement::Appended);
        assert_eq!(selected, 2);
        assert_eq!(text, "Focus (1000-1030)");
        assert_eq!(
            updated,
            concat!(
                "## Pomodoros\n",
                "- [x] Done (0900-0930)\n",
                "- [ ] Focus (1000-1030)\n",
                "  - note this\n",
            )
        );
    }
}

#[test]
fn pomodoro_note_last_completed_wins_over_a_future_entry() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [x] First (0900-0930)\n",
        "- [x] Second (1000-1030)\n",
        "- [ ] Next ()\n",
    );
    let (updated, placement, selected, text) = insert_pomodoro_child_block(
        contents,
        "- note this",
        PomodoroSelection::CurrentOrLastCompleted,
    )
    .expect("select last completed Pomodoro");
    assert_eq!(placement, Placement::Inserted);
    assert_eq!(selected, 2);
    assert_eq!(text, "Second (1000-1030)");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [x] First (0900-0930)\n",
            "- [x] Second (1000-1030)\n",
            "  - note this\n",
            "- [ ] Next ()\n",
        )
    );
}

#[test]
fn pomodoro_note_appends_after_completed_entry_children() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [x] Done (0900-0930)\n",
        "    - existing child\n",
        "- [ ] Next ()\n",
    );
    let (updated, placement, selected, text) = insert_pomodoro_child_block(
        contents,
        "- note this",
        PomodoroSelection::CurrentOrLastCompleted,
    )
    .expect("append after completed children");
    assert_eq!(placement, Placement::Inserted);
    assert_eq!(selected, 1);
    assert_eq!(text, "Done (0900-0930)");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\n",
            "- [x] Done (0900-0930)\n",
            "    - existing child\n",
            "    - note this\n",
            "- [ ] Next ()\n",
        )
    );
}

#[test]
fn pomodoro_selection_policies_diverge_on_completed_plus_future() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [x] Done (0900-0930)\n",
        "- [ ] Next ()\n",
    );
    let (_, _, note_selected, note_text) = insert_pomodoro_child_block(
        contents,
        "- note this",
        PomodoroSelection::CurrentOrLastCompleted,
    )
    .expect("note policy selects completed");
    let (_, _, link_selected, link_text) = insert_pomodoro_child_block(
        contents,
        "- [[dev#^id]]",
        PomodoroSelection::CurrentOrFuture,
    )
    .expect("link policy selects future");
    assert_eq!(note_selected, 1);
    assert_eq!(note_text, "Done (0900-0930)");
    assert_eq!(link_selected, 2);
    assert_eq!(link_text, "Next ()");
}

#[test]
fn pomodoro_note_first_future_when_nothing_is_completed() {
    let contents =
        concat!("## Pomodoros\n", "- [ ] Next ()\n", "- [ ] Later ()\n",);
    for selection in [
        PomodoroSelection::CurrentOrLastCompleted,
        PomodoroSelection::CurrentOrFuture,
    ] {
        let (updated, _, selected, text) =
            insert_pomodoro_child_block(contents, "- note this", selection)
                .expect("select first future Pomodoro");
        assert_eq!(selected, 1);
        assert_eq!(text, "Next ()");
        assert_eq!(
            updated,
            concat!(
                "## Pomodoros\n",
                "- [ ] Next ()\n",
                "  - note this\n",
                "- [ ] Later ()\n",
            )
        );
    }
}

#[test]
fn pomodoro_note_returned_text_comes_from_the_completed_parser() {
    let contents =
        concat!("## Heading\n", "## Pomodoros\n", "- [x] Done (0900-0930)\n",);
    let (_, _, selected, text) = insert_pomodoro_child_block(
        contents,
        "- note this",
        PomodoroSelection::CurrentOrLastCompleted,
    )
    .expect("select completed entry");
    assert_eq!(selected, 2);
    assert_eq!(text, "Done (0900-0930)");
    assert_eq!(
        pomodoro::completed_ledger_task("- [x] Done (0900-0930)"),
        Some(text.as_str())
    );
    assert!(pomodoro::open_ledger_task("- [x] Done (0900-0930)").is_none());
}

#[test]
fn pomodoro_note_ignores_cancelled_and_nested_completed_entries() {
    for contents in [
        concat!(
            "## Pomodoros\n",
            "- [-] Cancelled ()\n",
            "  - [x] Nested (0900-0930)\n",
        ),
        "## Pomodoros\n",
    ] {
        let error = insert_pomodoro_child_block(
            contents,
            "- note this",
            PomodoroSelection::CurrentOrLastCompleted,
        )
        .expect_err("ineligible ledger should fail");
        assert!(error.message.contains("no eligible Pomodoro"), "{error:?}");
        assert!(
            !error.message.contains("no eligible open Pomodoro"),
            "{error:?}"
        );
    }
}

#[test]
fn pomodoro_note_scan_ignores_fenced_completed_lookalikes() {
    let contents = concat!(
        "```md\n",
        "## Pomodoros\n",
        "- [x] Example (0800-0830)\n",
        "```\n",
        "## Pomodoros\n",
        "- [ ] Real ()\n",
    );
    let (updated, _, selected, text) = insert_pomodoro_child_block(
        contents,
        "- note this",
        PomodoroSelection::CurrentOrLastCompleted,
    )
    .expect("ignore fenced completed lookalike");
    assert_eq!(selected, 5);
    assert_eq!(text, "Real ()");
    assert!(updated.ends_with("- [ ] Real ()\n  - note this\n"));
    assert!(!updated.contains("Example (0800-0830)\n  - note this"));
}

#[test]
fn pomodoro_note_timed_ambiguity_wins_over_completed_fallback() {
    let contents = concat!(
        "## Pomodoros\n",
        "- [x] Done (0800-0830)\n",
        "- [ ] One (0900-0930)\n",
        "- [ ] Two (1000-1030)\n",
    );
    let error = insert_pomodoro_child_block(
        contents,
        "- note this",
        PomodoroSelection::CurrentOrLastCompleted,
    )
    .expect_err("two open timed entries remain an error");
    assert!(
        error.message.contains("multiple open timed Pomodoros"),
        "{error:?}"
    );
}

#[test]
fn completed_multiword_reuse_keeps_spelling() {
    let (_temp, _guard) = hermetic_name_guard();
    // bob-cli-bb: reusing a completed multi-word name through the link
    // form keeps its spelling (`deep-work` → `DEEP WORK`, never
    // `DEEP-WORK`).
    let contents = concat!(
        "## Pomodoros\n",
        "- [x] (**0920-0950** [t:: 30m]) — DEEP WORK\n",
        "- [ ] (**1000-1025** [t:: 25m]) — CURRENT\n",
    );
    let (updated, _, _, text) = insert_pomodoro_child_block(
        contents,
        "- [[dev#^fix]]",
        PomodoroSelection::NamedOrCreate {
            selector: "deep-work",
            is_literal: false,
        },
    )
    .expect("completed-only match seeds a future Pomodoro");
    assert_eq!(text, "() — DEEP WORK");
    assert!(updated.contains("- [ ] () — DEEP WORK\n  - [[dev#^fix]]\n"));
    assert!(!updated.contains("DEEP-WORK"));
}

#[test]
fn exact_name_literal_creates_exact_spelling() {
    let (_temp, _guard) = hermetic_name_guard();
    let contents = concat!(
        "## Pomodoros\n",
        "- [x] (**0800-0830** [t:: 30m]) — SASE V18\n",
        "- [ ] () — BOB BUILD\n",
    );
    // A spaced literal creates with its own spelling.
    let (updated, _, _, text) = insert_pomodoro_child_block(
        contents,
        "- [[dev#^fix]]",
        PomodoroSelection::NamedOrCreate {
            selector: "DEEP WORK",
            is_literal: true,
        },
    )
    .expect("literal creates");
    assert_eq!(text, "() — DEEP WORK");
    assert!(updated.contains("- [ ] () — DEEP WORK\n"));

    // A hyphenated literal stays distinct from its spaced twin.
    let (updated, _, _, text) = insert_pomodoro_child_block(
        contents,
        "- [[dev#^fix]]",
        PomodoroSelection::NamedOrCreate {
            selector: "SASE-V18",
            is_literal: true,
        },
    )
    .expect("hyphenated literal creates");
    assert_eq!(text, "() — SASE-V18");
    assert!(updated.contains("- [ ] () — SASE-V18\n"));
    assert!(!updated.contains("() — SASE V18\n  - [[dev#^fix]]"));
}

#[test]
fn exact_name_literal_never_prefix_matches() {
    // With `BOB BUILD` open, `#"BOB"` creates `BOB` instead of selecting
    // `BOB BUILD`; the plain slug still prefix-matches.
    let contents = "## Pomodoros\n- [ ] () — BOB BUILD\n";
    let lines = line_spans(contents);
    assert!(matches!(
        select_named_pomodoro(contents, &lines, "BOB", true),
        Ok(NamedPomodoroResolution::Create)
    ));
    assert!(matches!(
        select_named_pomodoro(contents, &lines, "bob", false),
        Ok(NamedPomodoroResolution::Found(_))
    ));
}

#[test]
fn pomodoro_note_preserves_crlf_under_a_completed_entry() {
    let contents = concat!(
        "## Pomodoros\r\n",
        "- [x] Done (0900-0930)\r\n",
        "- [ ] Next ()\r\n",
    );
    let (updated, placement, selected, text) = insert_pomodoro_child_block(
        contents,
        "- note this",
        PomodoroSelection::CurrentOrLastCompleted,
    )
    .expect("insert CRLF note under completed");
    assert_eq!(placement, Placement::Inserted);
    assert_eq!(selected, 1);
    assert_eq!(text, "Done (0900-0930)");
    assert_eq!(
        updated,
        concat!(
            "## Pomodoros\r\n",
            "- [x] Done (0900-0930)\r\n",
            "  - note this\r\n",
            "- [ ] Next ()\r\n",
        )
    );
}

fn leveled_sub_bullet(body: &str, level: u8) -> AuthoredSubBullet {
    AuthoredSubBullet::new(
        body.to_string(),
        crate::native::capture_language::AuthoredDepth::from_level(level)
            .expect("valid level"),
    )
}

#[test]
fn renders_new_task_sub_bullets_at_every_authored_level() {
    let bullets = [
        leveled_sub_bullet("note", 1),
        leveled_sub_bullet("nested", 2),
        leveled_sub_bullet("[ ] deeper", 3),
        leveled_sub_bullet("deepest", 4),
        leveled_sub_bullet("next note", 1),
    ];
    let rows = assemble_child_rows(&bullets, &[], |bullet| {
        format!(
            "{}- {}",
            "\t".repeat(bullet.depth.indent_units()),
            bullet.body
        )
    })
    .expect("assemble");
    assert_eq!(
        rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(),
        vec![
            "\t- note",
            "\t\t- nested",
            "\t\t\t- [ ] deeper",
            "\t\t\t\t- deepest",
            "\t- next note",
        ]
    );
    assert!(rows
        .iter()
        .all(|row| row.role == output::PreviewRowRole::Authored));
}

#[test]
fn multi_note_blocks_render_relative_to_their_root() {
    let group = [
        leveled_sub_bullet("note", 1),
        leveled_sub_bullet("nested", 2),
        leveled_sub_bullet("deeper", 3),
        leveled_sub_bullet("   ", 3),
        leveled_sub_bullet("deepest", 4),
        leveled_sub_bullet("sibling", 2),
    ];
    let texts = |block: Option<MultiNoteBlock>| {
        block
            .expect("block")
            .rows
            .into_iter()
            .map(|row| row.text)
            .collect::<Vec<_>>()
    };
    let mut placed = std::collections::HashSet::new();
    // Two levels render exactly one indent unit, as before.
    assert_eq!(
        texts(multi_note_block(&group[..2], &[], "\t", &mut placed).unwrap()),
        vec!["- note", "\t- nested"]
    );
    assert_eq!(
        texts(multi_note_block(&group, &[], "    ", &mut placed).unwrap()),
        vec![
            "- note",
            "    - nested",
            "        - deeper",
            "            - deepest",
            "    - sibling",
        ]
    );
    // A level-2 note root (a drawer bullet's child) renders its own
    // subtree one unit in.
    assert_eq!(
        texts(multi_note_block(&group[1..5], &[], "\t", &mut placed).unwrap()),
        vec!["- nested", "\t- deeper", "\t\t- deepest"]
    );
    assert!(placed.is_empty());
}
