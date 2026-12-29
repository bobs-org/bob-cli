//! Collection planning and link-repair tests.
use super::*;
use crate::native::agents::note::parse_note;

fn close_date(days_ago: i64) -> String {
    (crate::native::env::current_datetime().date()
        - chrono::Duration::days(days_ago))
    .format("%Y-%m-%d")
    .to_string()
}

#[test]
fn keep_window_keeps_recent_roots_and_archives_older_roots_by_month() {
    let vault = TempDir::new("bob-cli-archive-keep-window");
    let mut tasks = String::new();
    for age in 0..12 {
        tasks.push_str(&format!(
            "- [x] closed {age} #task [completion:: {}] ^task-{age}\n",
            close_date(age)
        ));
    }
    write_file(
        &vault.path().join("work.md"),
        &format!("---\ntype: [[area]]\n---\n\n{tasks}"),
    );

    let plan = build_collection_plan(vault.path(), NO_MINIMUM_BATCH)
        .expect("build plan");

    assert_eq!(plan.total_task_count(), 5);
    let file = &plan.files[0];
    for age in 0..7 {
        assert!(file.source_contents.contains(&format!("^task-{age}")));
    }
    for age in 7..12 {
        assert!(!file.source_contents.contains(&format!("^task-{age}")));
        assert!(file.archive_contents.as_ref().unwrap().contains(&format!(
            "- [x] closed {age} #task [completion:: {}] ^task-{age}",
            close_date(age)
        )));
    }
    assert!(file.archive_contents.as_ref().unwrap().contains("## "));
}

#[test]
fn keep_window_caps_recent_roots_at_ten() {
    let vault = TempDir::new("bob-cli-archive-keep-window-cap");
    let today = close_date(0);
    let tasks = (0..12)
        .map(|index| {
            format!(
                "- [x] closed {index} #task [completion:: {today}] ^same-day-{index}\n"
            )
        })
        .collect::<String>();
    write_file(&vault.path().join("work.md"), &area_note(&tasks));

    let plan = build_collection_plan(vault.path(), NO_MINIMUM_BATCH)
        .expect("build plan");

    assert_eq!(plan.total_task_count(), 2);
    let file = &plan.files[0];
    let archive = file.archive_contents.as_ref().unwrap();
    assert!(archive.contains("^same-day-0"));
    assert!(archive.contains("^same-day-1"));
    for index in 2..12 {
        assert!(file.source_contents.contains(&format!("^same-day-{index}")));
    }
}

#[test]
fn configured_keep_days_keeps_the_boundary_and_moves_one_day_older() {
    let vault = TempDir::new("bob-cli-archive-configured-days");
    let tasks = format!(
        "- [x] boundary #task [completion:: {}] ^boundary\n\
         - [x] older #task [completion:: {}] ^older\n",
        close_date(2),
        close_date(3),
    );
    write_file(&vault.path().join("work.md"), &area_note(&tasks));

    let plan = super::super::plan::build_collection_plan_with_config(
        vault.path(),
        NO_MINIMUM_BATCH,
        crate::native::config::ArchiveConfig {
            keep_days: 3,
            keep_max: 10,
        },
    )
    .expect("build configured plan");

    assert_eq!(plan.total_task_count(), 1);
    let file = &plan.files[0];
    assert!(file.source_contents.contains("^boundary"));
    assert!(!file.source_contents.contains("^older"));
    assert!(file.archive_contents.as_ref().unwrap().contains("^older"));
}

#[test]
fn configured_keep_max_retains_only_the_newest_roots_in_the_window() {
    let vault = TempDir::new("bob-cli-archive-configured-max");
    let today = close_date(0);
    let tasks = (0..4)
        .map(|index| {
            format!(
                "- [x] closed {index} #task [completion:: {today}] ^configured-{index}\n"
            )
        })
        .collect::<String>();
    write_file(&vault.path().join("work.md"), &area_note(&tasks));

    let plan = super::super::plan::build_collection_plan_with_config(
        vault.path(),
        NO_MINIMUM_BATCH,
        crate::native::config::ArchiveConfig {
            keep_days: 7,
            keep_max: 2,
        },
    )
    .expect("build configured plan");

    assert_eq!(plan.total_task_count(), 2);
    let file = &plan.files[0];
    let archive = file.archive_contents.as_ref().unwrap();
    assert!(archive.contains("^configured-0"));
    assert!(archive.contains("^configured-1"));
    assert!(file.source_contents.contains("^configured-2"));
    assert!(file.source_contents.contains("^configured-3"));
}

#[test]
fn archive_keep_overrides_the_config_cap_for_one_note() {
    let vault = TempDir::new("bob-cli-archive-note-cap");
    let today = close_date(0);
    let tasks = (0..5)
        .map(|index| {
            format!(
                "- [x] closed {index} #task [completion:: {today}] ^note-{index}\n"
            )
        })
        .collect::<String>();
    write_file(
        &vault.path().join("a.md"),
        &format!("---\ntype: [[area]]\narchive_keep: 3\n---\n\n{tasks}"),
    );
    write_file(&vault.path().join("b.md"), &area_note(&tasks));

    let plan = super::super::plan::build_collection_plan_with_config(
        vault.path(),
        NO_MINIMUM_BATCH,
        crate::native::config::ArchiveConfig {
            keep_days: 7,
            keep_max: 1,
        },
    )
    .expect("build configured plan");

    assert_eq!(plan.total_task_count(), 6);
    let first = plan
        .files
        .iter()
        .find(|file| file.relative_source_path == Path::new("a.md"))
        .unwrap();
    let second = plan
        .files
        .iter()
        .find(|file| file.relative_source_path == Path::new("b.md"))
        .unwrap();
    assert_eq!(first.task_count, 2);
    assert_eq!(second.task_count, 4);
}

#[test]
fn archive_keep_off_keeps_new_roots_but_finishes_exact_replays() {
    let vault = TempDir::new("bob-cli-archive-note-cap-off");
    let old = "- [x] replay #task [completion:: 2000-01-01] ^replay\n";
    let today = close_date(0);
    write_file(
        &vault.path().join("work.md"),
        &format!(
            "---\ntype: [[area]]\narchive_keep: off\ndone_tasks: \"[[done/work_done]]\"\n---\n\n{old}- [x] recent #task [completion:: {today}] ^recent\n"
        ),
    );
    write_file(
        &vault.path().join("done/work_done.md"),
        &format!(
            "---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n\n## 2000-01\n\n{old}"
        ),
    );

    let plan = build_collection_plan(vault.path(), NO_MINIMUM_BATCH)
        .expect("build plan");

    assert_eq!(plan.total_task_count(), 1);
    let file = &plan.files[0];
    assert_eq!(file.moved_roots.len(), 1);
    assert!(file.moved_roots[0].replayed);
    assert!(file.source_contents.contains("^recent"));
    assert!(!file.source_contents.contains("^replay"));
    assert!(file.archive_contents.is_none());
}

#[test]
fn minimum_batch_applies_to_selected_roots_only() {
    let vault = TempDir::new("bob-cli-archive-minimum-batch");
    let tasks = format!(
        "- [x] first #task [completion:: {}] ^first\n- [x] second #task [completion:: {}] ^second\n",
        close_date(8),
        close_date(9),
    );
    write_file(&vault.path().join("work.md"), &area_note(&tasks));

    let gated = build_collection_plan(vault.path(), 3).expect("gated plan");
    assert!(gated.files.is_empty());

    let eligible =
        build_collection_plan(vault.path(), 2).expect("eligible plan");
    assert_eq!(eligible.total_task_count(), 2);
}

#[test]
fn undated_roots_move_as_oldest_and_future_dated_roots_stay() {
    let vault = TempDir::new("bob-cli-archive-undated-window");
    let future = (crate::native::env::current_datetime().date()
        + chrono::Duration::days(1))
    .format("%Y-%m-%d");
    let tasks = format!(
        "- [x] undated #task ^undated\n- [x] future #task [completion:: {future}] ^future\n"
    );
    write_file(
        &vault.path().join("work.md"),
        &format!("---\ntype: [[area]]\n---\n\n{tasks}"),
    );

    let planned = super::super::plan::build_planned_archive_with_config(
        vault.path(),
        NO_MINIMUM_BATCH,
        crate::native::config::ArchiveConfig::default(),
    )
    .expect("build plan");

    assert_eq!(planned.collection.total_task_count(), 1);
    let file = &planned.collection.files[0];
    assert!(!file.source_contents.contains("^undated"));
    assert!(file.source_contents.contains("^future"));
    assert!(file
        .archive_contents
        .as_ref()
        .unwrap()
        .contains("## Undated\n\n- [x] undated #task ^undated"));
    assert!(planned
        .diagnostics
        .findings
        .iter()
        .any(|finding| finding.code == "undated_closed_row"));
}

#[test]
fn scans_markdown_files_with_exclusions_and_threshold() {
    let vault = TempDir::new("bob-cli-collect-done-vault");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note(
            "\
- [x] one #task
- [-] two #task
",
        ),
    );
    write_file(
        &vault.path().join("foo/bar.md"),
        &area_note("- [x] nested #task\n"),
    );
    write_file(&vault.path().join("foo/not-markdown.txt"), "#task\n");
    write_file(&vault.path().join("done/old.md"), "- [x] archived #task\n");
    write_file(
        &vault.path().join("_generated/topic/obsidian.md"),
        "- [x] generated #task\n",
    );
    write_file(
        &vault.path().join("_templates/template.md"),
        "- [x] template #task\n",
    );
    write_file(&vault.path().join(".git/config.md"), "- [x] git #task\n");
    write_file(
        &vault.path().join(".obsidian/settings.md"),
        "- [x] settings #task\n",
    );
    write_file(
        &vault
            .path()
            .join(".bob/ref-sources/chat/x--0123456789ab/source.md"),
        "\
---
type: [[project]]
---
- [x] shipped #task ^done1
- [x] also shipped #task
",
    );

    let plan = build_collection_plan(vault.path(), 2).expect("build plan");

    assert_eq!(plan.scanned_files, 2);
    assert_eq!(plan.files.len(), 1);
    let file = &plan.files[0];
    assert_eq!(file.relative_source_path, PathBuf::from("obsidian.md"));
    assert_eq!(
        file.relative_archive_path,
        PathBuf::from("done/obsidian_done.md")
    );
    assert_eq!(file.task_count, 2);
    assert_eq!(
        file.source_contents,
        "\
---
type: [[area]]
done_tasks: \"[[done/obsidian_done]]\"
---

"
    );
    assert_eq!(
        file.archive_contents.as_deref(),
        Some(
            "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

## 2000-01

- [x] one #task [completion:: 2000-01-01]
- [-] two #task [completion:: 2000-01-01]
"
        )
    );
    assert!(file.source_metadata_updated);
    assert!(!file.archive_metadata_updated);
}

#[test]
fn canceled_only_tasks_move_when_threshold_is_met() {
    let vault = TempDir::new("bob-cli-collect-done-canceled-only");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note(
            "\
- [-] canceled one #task
  detail
- [-] canceled two #task
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 2).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    let file = &plan.files[0];
    assert_eq!(file.task_count, 2);
    assert_eq!(
        file.source_contents,
        "\
---
type: [[area]]
done_tasks: \"[[done/obsidian_done]]\"
---

"
    );
    assert_eq!(
        file.archive_contents.as_deref(),
        Some(
            "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

## 2000-01

- [-] canceled one #task [completion:: 2000-01-01]
  detail
- [-] canceled two #task [completion:: 2000-01-01]
"
        )
    );
}

#[test]
fn canceled_only_tasks_below_threshold_remain_in_source() {
    let contents = "- [-] canceled #task\n";
    let transform = transform_markdown(contents);
    assert_eq!(transform.task_count, 1);

    let vault = TempDir::new("bob-cli-collect-done-canceled-below");
    let source = vault.path().join("obsidian.md");
    let contents = area_note(contents);
    write_file(&source, &contents);

    let plan = build_collection_plan(vault.path(), 2).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(fs::read_to_string(&source).expect("read source"), contents);
}

#[test]
fn task_moving_plan_writes_archive_with_nested_source_parent() {
    let vault = TempDir::new("bob-cli-collect-done-nested-parent");
    write_file(
        &vault.path().join("foo/bar.md"),
        &area_note(
            "\
- [x] nested #task
- [ ] active #task
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    let file = &plan.files[0];
    assert_eq!(
        file.archive_contents.as_deref(),
        Some(
            "\
---
parent: \"[[foo/bar]]\"
type: \"[[done]]\"
---

## 2000-01

- [x] nested #task [completion:: 2000-01-01]
"
        )
    );
    assert!(!file.archive_metadata_updated);
}

#[test]
fn includes_nested_path_note_when_it_meets_threshold() {
    let vault = TempDir::new("bob-cli-collect-done-nested-vault");
    write_file(
        &vault.path().join("foo/bar.md"),
        &area_note("- [x] nested #task\n"),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    assert_eq!(
        plan.files[0].relative_source_path,
        PathBuf::from("foo/bar.md")
    );
    assert_eq!(
        plan.files[0].relative_archive_path,
        PathBuf::from("done/foo/bar_done.md")
    );
}

#[test]
fn task_moves_repair_dependency_ids_in_archive_and_all_dependents() {
    let vault = TempDir::new("bob-cli-collect-done-dependency-metadata");
    write_file(
        &vault.path().join("projects/Shared.md"),
        &area_note(
            "- [x] #task Review [id:: projects__Shared__review] ^review\n",
        ),
    );
    write_file(
        &vault.path().join("A.md"),
        "- [ ] #task A [dependsOn:: projects__Shared__review]\n",
    );
    write_file(
        &vault.path().join("nested/B.md"),
        "- [ ] #task B [dependsOn:: projects__Shared__review, other]\n",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");
    assert_eq!(plan.dependency_metadata_repair_count(), 3);
    let moved = plan
        .files
        .iter()
        .find(|file| {
            file.relative_source_path == Path::new("projects/Shared.md")
        })
        .expect("moved source");
    assert!(moved
        .archive_contents
        .as_deref()
        .unwrap()
        .contains("[id:: done__projects__Shared_done__review] [completion:: 2000-01-01] ^review"));
    assert_eq!(plan.link_repairs.len(), 2);
    for repair in &plan.link_repairs {
        assert!(repair
            .contents
            .contains("[dependsOn:: done__projects__Shared_done__review"));
    }

    apply_archive(vault.path(), 1);
    let rerun = build_collection_plan(vault.path(), 1).expect("rerun plan");
    assert_eq!(rerun.dependency_metadata_repair_count(), 0);
}

#[test]
fn collecting_tasks_adds_done_tasks_to_source() {
    let vault = TempDir::new("bob-cli-collect-done-source-link");
    write_file(
        &vault.path().join("foo/bar.md"),
        &area_note(
            "\
- [x] nested #task
- [ ] active #task
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    let file = &plan.files[0];
    assert_eq!(file.task_count, 1);
    assert!(file.source_metadata_updated);
    assert_eq!(
        file.source_contents,
        "\
---
type: [[area]]
done_tasks: \"[[done/foo/bar_done]]\"
---

- [ ] active #task
"
    );
}

#[test]
fn existing_archive_creates_metadata_only_source_update() {
    let vault = TempDir::new("bob-cli-collect-done-backfill");
    write_file(
        &vault.path().join("obsidian.md"),
        "\
- [x] below threshold #task
- [ ] active #task
",
    );
    write_file(
        &vault.path().join("done/obsidian_done.md"),
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task
",
    );

    let plan = build_collection_plan(vault.path(), 2).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    let file = &plan.files[0];
    assert_eq!(file.task_count, 0);
    assert!(file.archive_contents.is_none());
    assert!(file.source_metadata_updated);
    assert!(!file.archive_metadata_updated);
    assert_eq!(plan.grandfathered, vec![PathBuf::from("obsidian.md")]);
    assert_eq!(
        file.source_contents,
        "\
---
done_tasks: \"[[done/obsidian_done]]\"
---

- [x] below threshold #task
- [ ] active #task
"
    );
}

#[test]
fn existing_archive_with_stale_metadata_creates_archive_only_plan() {
    let vault = TempDir::new("bob-cli-collect-done-archive-repair");
    write_file(
        &vault.path().join("obsidian.md"),
        "\
---
done_tasks: \"[[done/obsidian_done]]\"
---

- [ ] active #task
",
    );
    write_file(
        &vault.path().join("done/obsidian_done.md"),
        "\
---
parent: \"[[done]]\"
---

- [x] old #task
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    let file = &plan.files[0];
    assert_eq!(file.task_count, 0);
    assert!(!file.source_metadata_updated);
    assert!(file.archive_metadata_updated);
    assert!(!file.writes_source());
    assert_eq!(
        file.archive_contents.as_deref(),
        Some(
            "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task
"
        )
    );
}

#[test]
fn already_linked_source_with_existing_archive_is_not_planned() {
    let vault = TempDir::new("bob-cli-collect-done-already-linked");
    write_file(
        &vault.path().join("obsidian.md"),
        "\
---
done_tasks: \"[[done/obsidian_done]]\"
---

- [ ] active #task
",
    );
    write_file(
        &vault.path().join("done/obsidian_done.md"),
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
}

#[test]
fn missing_archive_without_threshold_tasks_is_not_planned() {
    let vault = TempDir::new("bob-cli-collect-done-missing-archive");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note(
            "\
- [x] below threshold #task
- [ ] active #task
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 2).expect("build plan");

    assert!(plan.files.is_empty());
}

#[test]
fn task_moving_plan_repairs_links_in_separate_notes() {
    let vault = TempDir::new("bob-cli-collect-done-link-plan");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note(
            "\
- [x] done #task ^abc123
- [ ] active #task
",
        ),
    );
    write_file(
        &vault.path().join("daily.md"),
        "References [[obsidian#^abc123]] and ![[obsidian#^abc123]].\n",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    assert_eq!(plan.link_repairs.len(), 1);
    assert_eq!(plan.moved_block_id_count(), 1);
    assert_eq!(plan.link_repair_count(), 2);
    assert_eq!(
        plan.link_repairs[0].relative_path,
        PathBuf::from("daily.md")
    );
    assert_eq!(
            plan.link_repairs[0].contents,
            "References [[done/obsidian_done#^abc123]] and ![[done/obsidian_done#^abc123]].\n"
        );
}

#[test]
fn planned_source_and_archive_contents_are_link_repaired() {
    let vault = TempDir::new("bob-cli-collect-done-planned-link-repair");
    write_file(
        &vault.path().join("obsidian.md"),
        &with_test_close_dates(
            "\
- [x] done #task ^abc123
- [ ] active #task
  follow-up [[obsidian#^abc123]]
",
        ),
    );
    write_file(
        &vault.path().join("done/obsidian_done.md"),
        "\
# Archive
Old reference [[obsidian#^abc123]]
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    assert!(plan.link_repairs.is_empty());
    let file = &plan.files[0];
    assert_eq!(file.source_link_repair_count, 1);
    assert_eq!(file.archive_link_repair_count, 1);
    assert!(
        file.source_contents
            .contains("[[done/obsidian_done#^abc123]]"),
        "expected source link repair:\n{}",
        file.source_contents
    );
    let archive_contents =
        file.archive_contents.as_deref().expect("archive contents");
    assert!(
        archive_contents.contains("[[done/obsidian_done#^abc123]]"),
        "expected archive link repair:\n{archive_contents}"
    );
}

#[test]
fn link_repair_scan_includes_done_notes() {
    let vault = TempDir::new("bob-cli-collect-done-repair-done-notes");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note("- [x] done #task ^abc123\n"),
    );
    write_file(
        &vault.path().join("done/old.md"),
        "Archive reference [[obsidian#^abc123]].\n",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.link_repairs.len(), 1);
    assert_eq!(
        plan.link_repairs[0].relative_path,
        PathBuf::from("done/old.md")
    );
    assert_eq!(
        plan.link_repairs[0].contents,
        "Archive reference [[done/obsidian_done#^abc123]].\n"
    );
}

#[test]
fn generated_tag_pages_do_not_make_source_basename_ambiguous() {
    let vault = TempDir::new("bob-cli-collect-done-generated-basename-link");
    write_file(
        &vault.path().join("sase.md"),
        &area_note(
            "\
- [x] done #task ^auto-pair
- [ ] active #task
",
        ),
    );
    write_file(
        &vault.path().join("_generated/tag_pages/topic/sase.md"),
        "# Generated tag page\n",
    );
    write_file(
        &vault.path().join("2026/20260621.md"),
        "Reference [[sase#^auto-pair]].\n",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.link_repairs.len(), 1);
    assert_eq!(
        plan.link_repairs[0].relative_path,
        PathBuf::from("2026/20260621.md")
    );
    assert_eq!(
        plan.link_repairs[0].contents,
        "Reference [[done/sase_done#^auto-pair]].\n"
    );
}

#[test]
fn generated_and_template_directories_are_not_collected_or_repaired() {
    let vault = TempDir::new("bob-cli-collect-done-generated-template-skip");
    write_file(
        &vault.path().join("source.md"),
        "\
---
done_tasks: \"[[done/source_done]]\"
---

- [ ] active #task
",
    );
    write_file(
        &vault.path().join("done/source_done.md"),
        "\
---
parent: \"[[source]]\"
type: \"[[done]]\"
---

- [x] old #task ^old
",
    );
    write_file(
        &vault.path().join("_generated/tag_pages/topic/source.md"),
        "\
- [x] generated #task ^generated
Generated link [[source#^old]].
",
    );
    write_file(
        &vault.path().join("_templates/source.md"),
        "\
- [x] template #task ^template
Template link [[source#^old]].
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.scanned_files, 1);
    assert!(plan.is_empty());
    assert!(plan.link_repairs.is_empty());
}

#[test]
fn self_heals_preexisting_block_links_to_archive() {
    let vault = TempDir::new("bob-cli-collect-done-self-heal-links");
    write_file(
        &vault.path().join("sase.md"),
        "\
---
done_tasks: \"[[done/sase_done]]\"
---

- [ ] active #task
",
    );
    write_file(
        &vault.path().join("done/sase_done.md"),
        "\
---
parent: \"[[sase]]\"
type: \"[[done]]\"
---

- [x] archived #task ^auto-pair
",
    );
    write_file(
        &vault.path().join("daily.md"),
        "\
Wiki [[sase#^auto-pair]]
Embed ![[sase#^auto-pair]]
Alias [[sase#^auto-pair|Auto Pair]]
Markdown [task](sase.md#^auto-pair)
URL [task](https://example.com/sase#^auto-pair)
",
    );

    let plan = build_collection_plan(vault.path(), 10).expect("build plan");

    assert!(plan.files.is_empty());
    assert!(!plan.is_empty());
    assert_eq!(plan.link_repair_count(), 4);
    assert_eq!(plan.link_repairs.len(), 1);
    assert_eq!(
        plan.link_repairs[0].contents,
        "\
Wiki [[done/sase_done#^auto-pair]]
Embed ![[done/sase_done#^auto-pair]]
Alias [[done/sase_done#^auto-pair|Auto Pair]]
Markdown [task](done/sase_done.md#^auto-pair)
URL [task](https://example.com/sase#^auto-pair)
"
    );
}

#[test]
fn self_healing_is_idempotent_after_links_are_repaired() {
    let vault = TempDir::new("bob-cli-collect-done-self-heal-idempotent");
    write_file(
        &vault.path().join("sase.md"),
        "\
---
done_tasks: \"[[done/sase_done]]\"
---

- [ ] active #task
",
    );
    write_file(
        &vault.path().join("done/sase_done.md"),
        "\
---
parent: \"[[sase]]\"
type: \"[[done]]\"
---

- [x] archived #task ^auto-pair
",
    );
    write_file(
        &vault.path().join("daily.md"),
        "Reference [[sase#^auto-pair]].\n",
    );

    let first = build_collection_plan(vault.path(), 10).expect("first plan");
    assert_eq!(first.link_repair_count(), 1);
    write_file(
        &vault.path().join("daily.md"),
        &first.link_repairs[0].contents,
    );

    let second = build_collection_plan(vault.path(), 10).expect("second plan");

    assert!(second.is_empty());
    assert_eq!(second.link_repair_count(), 0);
}

#[test]
fn source_block_id_keeps_links_pointing_at_source() {
    let vault = TempDir::new("bob-cli-collect-done-source-id-stays-live");
    write_file(
        &vault.path().join("sase.md"),
        "\
---
done_tasks: \"[[done/sase_done]]\"
---

- [ ] active #task ^auto-pair
",
    );
    write_file(
        &vault.path().join("done/sase_done.md"),
        "\
---
parent: \"[[sase]]\"
type: \"[[done]]\"
---

- [x] archived #task ^auto-pair
",
    );
    write_file(
        &vault.path().join("daily.md"),
        "Reference [[sase#^auto-pair]].\n",
    );

    let plan = build_collection_plan(vault.path(), 10).expect("build plan");

    assert!(plan.is_empty());
    assert_eq!(plan.link_repair_count(), 0);
}

#[test]
fn duplicate_moved_block_ids_are_held_with_exit_flag() {
    let vault = TempDir::new("bob-cli-collect-done-duplicate-link-plan");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note(
            "\
- [x] first #task ^dup
- [x] second #task ^dup
",
        ),
    );
    write_file(&vault.path().join("daily.md"), "[[obsidian#^dup]]\n");

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(plan.moved_block_id_count(), 0);
    assert_eq!(plan.ambiguous_moved_block_id_count(), 0);
    assert_eq!(plan.link_repair_count(), 0);
    assert!(plan.link_repairs.is_empty());
    assert_eq!(plan.holds.len(), 2);
    assert!(plan
        .holds
        .iter()
        .all(|hold| hold.reason == "duplicate_block_id"));
    let mut report =
        super::super::report::Report::new(vault.path().to_path_buf(), 1, true);
    report.plan = Some(plan);
    report.preview();
    assert_eq!(report.exit_code(), 1);
    assert_eq!(report.exit.reason, Some("duplicate_block_id"));
}

/// Preservation contract (PT13): `bob task archive` carries a closed
/// task's distinctive authored theme field into the archive file
/// byte-identical, as history.
#[test]
fn archive_preserves_distinctive_theme_field() {
    let vault = TempDir::new("bob-cli-collect-done-theme-history");
    write_file(
        &vault.path().join("sase.md"),
        &area_note(
            "\
- [x] Shipped #task (theme::  WRITE) [completion:: 2026-10-01]
- [ ] Active #task
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    let file = &plan.files[0];
    let archived = file
        .archive_contents
        .as_deref()
        .expect("archive contents planned");
    assert!(
        archived.contains(
            "- [x] Shipped #task (theme::  WRITE) [completion:: 2026-10-01]"
        ),
        "{archived}"
    );
}

#[test]
fn archive_preserves_canonical_type_field() {
    let vault = TempDir::new("bob-cli-collect-done-type-history");
    write_file(
        &vault.path().join("sase.md"),
        &area_note(
            "\
- [x] Shipped #task [type:: WRITE] [completion:: 2026-10-01]
- [ ] Active #task
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    let file = &plan.files[0];
    let archived = file
        .archive_contents
        .as_deref()
        .expect("archive contents planned");
    assert!(
        archived.contains(
            "- [x] Shipped #task [type:: WRITE] [completion:: 2026-10-01]"
        ),
        "{archived}"
    );
}

/// Preservation contract (R11): `bob task archive` carries a closed
/// task's distinctive authored root field into the archive file
/// byte-identical, as history.
#[test]
fn archive_preserves_distinctive_root_field() {
    let vault = TempDir::new("bob-cli-collect-done-root-history");
    write_file(
        &vault.path().join("sase.md"),
        &area_note(
            "\
- [x] Shipped #task (root::  sase) [completion:: 2026-10-01]
- [ ] Active #task
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.files.len(), 1);
    let file = &plan.files[0];
    let archived = file
        .archive_contents
        .as_deref()
        .expect("archive contents planned");
    assert!(
        archived.contains(
            "- [x] Shipped #task (root::  sase) [completion:: 2026-10-01]"
        ),
        "{archived}"
    );
}

#[test]
fn skips_untyped_note_without_a_paired_archive() {
    let vault = TempDir::new("bob-cli-collect-done-untyped-skip");
    write_file(
        &vault.path().join("loose.md"),
        "- [x] one #task\n- [x] two #task\n",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(
        plan.skip_counts.get(SKIP_NOT_AREA_OR_PROJECT).copied(),
        Some(1)
    );
}

#[test]
fn skips_daily_notes() {
    let vault = TempDir::new("bob-cli-collect-done-daily-skip");
    write_file(
        &vault.path().join("2026/20260621.md"),
        &area_note("- [x] one #task\n- [x] two #task\n"),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(plan.skip_counts.get(SKIP_DAILY).copied(), Some(1));
}

#[test]
fn skips_ref_notes() {
    let vault = TempDir::new("bob-cli-collect-done-ref-skip");
    write_file(
        &vault.path().join("ref/paper.md"),
        "\
---
type: [[reference]]
---

- [x] one #task
- [x] two #task
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(
        plan.skip_counts.get(SKIP_NOT_AREA_OR_PROJECT).copied(),
        Some(1)
    );
}

#[test]
fn skips_finished_project_with_closed_prj() {
    let vault = TempDir::new("bob-cli-collect-done-finished-prj");
    write_file(
        &vault.path().join("projects/Shipped.md"),
        "\
---
type: [[project]]
---

- [x] #task Ship #hide ^prj
- [x] leftover #task
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(
        plan.skip_counts.get(SKIP_FINISHED_PROJECT).copied(),
        Some(1)
    );
}

#[test]
fn skips_finished_project_with_terminal_status() {
    let vault = TempDir::new("bob-cli-collect-done-terminal-status");
    write_file(
        &vault.path().join("projects/Done.md"),
        "\
---
type: [[project]]
status: done
---

- [ ] #task Ship #hide ^prj
- [x] leftover #task
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(
        plan.skip_counts.get(SKIP_FINISHED_PROJECT).copied(),
        Some(1)
    );
}

#[test]
fn skips_pristine_cascade_row_on_an_open_project() {
    let vault = TempDir::new("bob-cli-collect-done-pristine-cascade");
    write_file(
        &vault.path().join("work.md"),
        "\
---
type: [[project]]
status: wip
---

- [ ] #task Ship ^prj
- [-] #task Draft [cancelled:: 2000-01-01] ^draft
\t- ❌ **CANCEL LOG**
\t\t- *2000-01-01 09:00* — 📁 project canceled · [[work#^prj|work]]
- [x] leftover #task [completion:: 2000-01-01]
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");
    assert_eq!(
        plan.skip_counts.get(SKIP_PRISTINE_CASCADE).copied(),
        Some(1)
    );
    assert_eq!(plan.total_task_count(), 1);
    let file = &plan.files[0];
    assert!(file.source_contents.contains("^draft"));
    assert!(file.archive_contents.as_ref().is_some_and(|archive| {
        archive.contains("leftover") && !archive.contains("^draft")
    }));
}

#[test]
fn reports_open_subtask_hold_without_moving() {
    let vault = TempDir::new("bob-cli-collect-done-open-subtask-hold");
    write_file(
        &vault.path().join("work.md"),
        &area_note(
            "\
- [x] parent #task
  - [ ] child #task
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(plan.holds.len(), 1);
    assert_eq!(plan.holds[0].relative_path, PathBuf::from("work.md"));
    assert_eq!(plan.holds[0].reason, HOLD_OPEN_SUBTASK);
    assert_eq!(plan.holds[0].line, 5);
}

#[test]
fn dot_directories_are_not_scanned_as_archive_sources() {
    let vault = TempDir::new("bob-cli-collect-done-dot-dir");
    write_file(
        &vault.path().join(".hidden/note.md"),
        &area_note("- [x] one #task\n- [x] two #task\n"),
    );
    write_file(
        &vault.path().join("visible.md"),
        &area_note("- [x] one #task\n- [x] two #task\n"),
    );

    let plan = build_collection_plan(vault.path(), 2).expect("build plan");

    assert_eq!(plan.scanned_files, 1);
    assert_eq!(plan.files.len(), 1);
    assert_eq!(
        plan.files[0].relative_source_path,
        PathBuf::from("visible.md")
    );
}

/// A bound done root drags its agent note's `parent:` and `task:` into the
/// archive as one link repair of that note; a missing agent note only warns.
#[test]
fn archived_bound_roots_repoint_their_agent_notes_or_warn() {
    let vault = TempDir::new("bob-cli-archive-agent-notes");
    write_file(
        &vault.path().join("work.md"),
        &area_note(
            "- [x] #task Fix it [[agents/2026/k3|🤖 k3]] ^fix\n\
             - [x] #task Gone [[agents/2026/gone|🤖 gone]] ^gone\n\
             - [x] #task Plain ^plain\n",
        ),
    );
    let note = "---\nparent: \"[[work]]\"\nagent: k3\nrun: r1\n\
                task: \"[[work#^fix]]\"\nproject:\nmode: manual\n\
                origin: bind\nstate: review\nstate_since:\nmodel:\nhost:\n\
                launched_at:\nended_at:\noutcome:\nsummary:\nverify:\n\
                evidence: 0\ncontent: agent-authored\n---\n\
                <!-- bob:agent:begin v1 -->\n> [!success] ✓ Review\n\
                <!-- bob:agent:end -->\n\n## Notes\n";
    write_file(&vault.path().join("agents/2026/k3.md"), note);

    let plan = build_collection_plan(vault.path(), NO_MINIMUM_BATCH)
        .expect("build plan");

    assert_eq!(plan.total_task_count(), 3);
    let repair = plan
        .link_repairs
        .iter()
        .find(|repair| repair.relative_path == Path::new("agents/2026/k3.md"))
        .expect("agent note repair");
    assert_eq!(repair.link_count, 2);
    assert_eq!(
        repair.contents,
        note.replace("parent: \"[[work]]\"", "parent: \"[[work_done]]\"")
            .replace("task: \"[[work#^fix]]\"", "task: \"[[work_done#^fix]]\"")
    );
    assert_eq!(plan.warnings.len(), 1, "{:?}", plan.warnings);
    assert!(plan.warnings[0].contains("agents/2026/gone.md is missing"));
}

/// So does a done root whose runs are only in its Agent Log.
#[test]
fn archived_roots_repoint_the_notes_of_their_logged_runs() {
    let vault = TempDir::new("bob-cli-archive-logged-runs");
    write_file(
        &vault.path().join("work.md"),
        &area_note(
            "- [x] #task Fix it ^fix\n\t- 🤖 **AGENT LOG**\n\
             \t\t- *2026-12-28 13:08* — ✓ Done · [[agents/2026/k3|k3]]\n\
             - [x] #task Plain ^plain\n",
        ),
    );
    let note = "---\nparent: \"[[work]]\"\nagent: k3\nrun: r1\n\
                task: \"[[work#^fix]]\"\nstate: dropped\nevidence: 0\n\
                content: agent-authored\n\
                logged_at: \"2026-12-28T13:08:00+00:00\"\n---\n\
                <!-- bob:agent:begin v1 -->\n> [!quote] ⊘ Dropped\n\
                <!-- bob:agent:end -->\n\n## Notes\n";
    write_file(&vault.path().join("agents/2026/k3.md"), note);

    let plan = build_collection_plan(vault.path(), NO_MINIMUM_BATCH)
        .expect("build plan");

    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    let repair = plan
        .link_repairs
        .iter()
        .find(|repair| repair.relative_path == Path::new("agents/2026/k3.md"))
        .expect("agent note repair");
    let parsed = parse_note(&repair.contents).expect("agent note");
    let facts = parsed.note.facts;
    assert_eq!(facts.parent.as_deref(), Some("[[work_done]]"));
    assert_eq!(facts.task.as_deref(), Some("[[work_done#^fix]]"));
}
