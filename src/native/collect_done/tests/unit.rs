//! Unit tests for argument parsing and transforms.
use super::*;

#[test]
fn parses_without_a_minimum_batch_by_default() {
    match parse_args(vec![]) {
        ParseResult::Run(args) => {
            assert_eq!(args.threshold, NO_MINIMUM_BATCH);
        }
        _ => panic!("expected runnable args"),
    }
}

#[test]
fn parses_threshold_option() {
    match parse_args(os_args(["--threshold", "15"])) {
        ParseResult::Run(args) => assert_eq!(
            args,
            Args {
                threshold: 15,
                ..Args::default()
            }
        ),
        _ => panic!("expected runnable args"),
    }
}

#[test]
fn dependency_ids_preserve_path_case_and_qualify_nested_notes() {
    assert_eq!(
        dependency_id(Path::new("projects/Shared.md"), "review").unwrap(),
        "projects__Shared__review"
    );
    assert!(dependency_id(Path::new("My Notes.md"), "review").is_err());
}

#[test]
fn dependency_metadata_repair_rewrites_exact_tokens_only() {
    let targets = moved_targets([(
        "projects/Shared.md",
        "review",
        "done/projects/Shared",
    )]);
    let repair = repair_dependency_metadata(
        "- [x] #task Target [id:: projects__Shared__review] ^review\n\
- [ ] #task A [dependsOn:: projects__Shared__review, unrelated]\n\
Prose projects__Shared__review\n",
        &targets,
    );
    assert_eq!(repair.count, 2);
    assert!(repair
        .contents
        .contains("[id:: done__projects__Shared__review] ^review"));
    assert!(repair
        .contents
        .contains("[dependsOn:: done__projects__Shared__review, unrelated]"));
    assert!(repair.contents.contains("Prose projects__Shared__review"));
}

#[test]
fn dependency_metadata_repair_supports_task_field_grammar_and_skips_code() {
    let targets = moved_targets([(
        "projects/Shared.md",
        "review",
        "done/projects/Shared",
    )]);
    let repair = repair_dependency_metadata(
            "(dependsOn:: projects__Shared__review)\n[ dependsOn :: projects__Shared__review]\n`[id:: projects__Shared__review]`\n```\n[dependsOn:: projects__Shared__review]\n```\n",
            &targets,
        );
    assert_eq!(repair.count, 2);
    assert!(repair
        .contents
        .contains("(dependsOn:: done__projects__Shared__review)"));
    assert!(repair
        .contents
        .contains("[ dependsOn :: done__projects__Shared__review]"));
    assert!(repair
        .contents
        .contains("`[id:: projects__Shared__review]`"));
    assert!(repair
        .contents
        .contains("```\n[dependsOn:: projects__Shared__review]\n```"));
}

#[test]
fn block_ids_are_only_end_of_line_obsidian_anchors() {
    assert_eq!(
        block_ids_in_markdown(
            "see ^c for details\n10 ^2 equals 100\nreal ^ok-id\n"
        ),
        vec!["ok-id"]
    );
    assert!(block_ids_in_markdown("underscore ^not_valid\n").is_empty());
}

#[test]
fn unqualifiable_paths_do_not_abort_identity_indexing() {
    let vault = TempDir::new("unsupported dependency path");
    write_file(
        &vault.path().join("Untitled 1.md"),
        "- [ ] #task Keep ^task\n",
    );
    let plan = build_collection_plan(vault.path(), 10)
        .expect("unsupported path is skipped");
    assert!(plan.is_empty());
}

#[test]
fn parses_short_threshold_option() {
    match parse_args(os_args(["-t", "15"])) {
        ParseResult::Run(args) => assert_eq!(
            args,
            Args {
                threshold: 15,
                ..Args::default()
            }
        ),
        _ => panic!("expected runnable args"),
    }
}

#[test]
fn parses_threshold_equals_option() {
    match parse_args(os_args(["--threshold=3"])) {
        ParseResult::Run(args) => assert_eq!(
            args,
            Args {
                threshold: 3,
                ..Args::default()
            }
        ),
        _ => panic!("expected runnable args"),
    }
}

#[test]
fn parses_short_threshold_equals_option() {
    match parse_args(os_args(["-t=3"])) {
        ParseResult::Run(args) => assert_eq!(
            args,
            Args {
                threshold: 3,
                ..Args::default()
            }
        ),
        _ => panic!("expected runnable args"),
    }
}

#[test]
fn parses_attached_short_threshold_option() {
    match parse_args(os_args(["-t3"])) {
        ParseResult::Run(args) => assert_eq!(
            args,
            Args {
                threshold: 3,
                ..Args::default()
            }
        ),
        _ => panic!("expected runnable args"),
    }
}

#[test]
fn rejects_zero_threshold() {
    match parse_args(os_args(["--threshold", "0"])) {
        ParseResult::Error(message) => {
            assert!(message.contains("at least 1"));
        }
        _ => panic!("expected parse error"),
    }
}

#[test]
fn recognizes_done_and_canceled_task_lines_only() {
    let transform = transform_markdown(
        "\
- [x] done #task
- [X] uppercase done #task
- [-] canceled #task
- [ ] active #task
- [/] in progress #task
- [x] done without task tag
- [x] not quite #tasks
",
    );

    assert_eq!(transform.task_count, 3);
    assert_eq!(
        transform.archive_append,
        "\
- [x] done #task
- [X] uppercase done #task
- [-] canceled #task
"
    );
    assert_eq!(
        transform.source_contents,
        "\
- [ ] active #task
- [/] in progress #task
- [x] done without task tag
- [x] not quite #tasks
"
    );
}

#[test]
fn extracts_nested_blocks_and_continuations() {
    let transform = transform_markdown(include_str!(
        "../../../../tests/fixtures/collect_done/nested_blocks.md"
    ));

    assert_eq!(transform.task_count, 1);
    assert_eq!(
        transform.source_contents,
        include_str!(
            "../../../../tests/fixtures/collect_done/nested_blocks_source.md"
        )
    );
    assert_eq!(
        transform.archive_append,
        include_str!(
            "../../../../tests/fixtures/collect_done/nested_blocks_archive.md"
        )
    );
}

#[test]
fn completed_child_stays_with_open_parent() {
    let contents = "\
- [ ] active parent #task
  - [x] done child #task
    child continuation
  - [/] active child #task
";
    let transform = transform_markdown(contents);

    assert_eq!(transform.task_count, 0);
    assert_eq!(transform.source_contents, contents);
    assert!(transform.archive_append.is_empty());
    assert_eq!(
        transform.skip_counts.get(SKIP_OPEN_PARENT).copied(),
        Some(1)
    );
}

#[test]
fn preserves_line_endings_in_source_and_archive() {
    let transform = transform_markdown(
        "- [x] done #task\r\n  detail\r\n- [ ] keep #task\r\n",
    );

    assert_eq!(transform.task_count, 1);
    assert_eq!(transform.source_contents, "- [ ] keep #task\r\n");
    assert_eq!(transform.archive_append, "- [x] done #task\r\n  detail\r\n");
}

#[test]
fn archives_indented_gkeep_marker_with_its_task_and_not_its_neighbor() {
    let transform = transform_markdown(
        "- [x] done #task Call dentist [💡](https://keep.google.com/u/0/#NOTE/id \"Open in Google Keep\") [created::2026-09-27]\r\n  - detail\r\n  %%gkeep:v1:id:0123456789ab%%\r\n- [ ] active #task Neighbor\r\n",
    );
    assert_eq!(transform.task_count, 1);
    assert_eq!(
        transform.archive_append,
        "- [x] done #task Call dentist [💡](https://keep.google.com/u/0/#NOTE/id \"Open in Google Keep\") [created::2026-09-27]\r\n  - detail\r\n  %%gkeep:v1:id:0123456789ab%%\r\n"
    );
    assert_eq!(transform.source_contents, "- [ ] active #task Neighbor\r\n");
}

#[test]
fn extracts_block_ids_from_every_moved_task_block_line() {
    let transform = transform_markdown(
        "\
- [x] done #task ^top
  child continuation ^child-id
  linked block [[other#^not-this-one]]
- [ ] active #task ^active
",
    );

    assert_eq!(transform.task_count, 1);
    assert_eq!(transform.moved_block_ids, string_set(["top", "child-id"]));
    assert!(transform.ambiguous_moved_block_ids.is_empty());
}

#[test]
fn duplicate_moved_block_ids_are_held() {
    let transform = transform_markdown(
        "\
- [x] first #task ^dup
- [x] second #task ^dup
",
    );

    assert_eq!(transform.task_count, 0);
    assert!(transform.moved_block_ids.is_empty());
    assert!(transform.ambiguous_moved_block_ids.is_empty());
    assert_eq!(transform.holds.len(), 2);
    assert!(transform
        .holds
        .iter()
        .all(|hold| hold.reason == "duplicate_block_id"));
}

#[test]
fn duplicate_moved_block_ids_are_held_not_archived() {
    let vault = TempDir::new("bob-cli-collect-done-duplicate-ids");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note(
            "\
- [x] first #task ^dup
- [x] second #task ^dup
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(plan.moved_block_id_count(), 0);
    assert_eq!(plan.ambiguous_moved_block_id_count(), 0);
    assert_eq!(plan.holds.len(), 2);
    assert!(plan
        .holds
        .iter()
        .all(|hold| hold.reason == "duplicate_block_id"));
}

#[test]
fn existing_archive_block_ids_reserve_original_ids() {
    let vault = TempDir::new("bob-cli-collect-done-existing-id");
    write_file(
        &vault.path().join("obsidian.md"),
        &with_test_close_dates("- [x] new #task ^dup\n"),
    );
    write_file(
        &vault.path().join("done/obsidian_done.md"),
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task ^dup
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.moved_block_id_rename_count(), 1);
    assert_eq!(
        plan.files[0].archive_contents.as_deref(),
        Some(
            "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task ^dup

## 2000-01

- [x] new #task [completion:: 2000-01-01] ^dup-1
"
        )
    );
}

#[test]
fn block_id_suffix_selection_skips_existing_candidates() {
    let vault = TempDir::new("bob-cli-collect-done-existing-id-suffix");
    write_file(
        &vault.path().join("obsidian.md"),
        &with_test_close_dates("- [x] new #task ^dup\n"),
    );
    write_file(
        &vault.path().join("done/obsidian_done.md"),
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task ^dup
- [x] old suffix #task ^dup-1
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.moved_block_id_rename_count(), 1);
    assert!(plan.files[0]
        .archive_contents
        .as_deref()
        .expect("archive contents")
        .contains("- [x] new #task [completion:: 2000-01-01] ^dup-2\n"));
}

#[test]
fn an_archived_id_that_differs_only_in_case_is_taken() {
    let vault = TempDir::new("bob-cli-collect-done-id-case");
    write_file(
        &vault.path().join("obsidian.md"),
        &with_test_close_dates("- [x] new #task ^dup\n"),
    );
    write_file(
        &vault.path().join("done/obsidian_done.md"),
        "---\nparent: \"[[obsidian]]\"\ntype: \"[[done]]\"\n---\n\n- [x] old #task ^Dup\n",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.moved_block_id_rename_count(), 1);
    assert!(plan.files[0]
        .archive_contents
        .as_deref()
        .expect("archive contents")
        .contains("- [x] new #task [completion:: 2000-01-01] ^dup-1\n"));
}

#[test]
fn block_id_suffix_selection_preserves_distinct_moved_ids() {
    let vault = TempDir::new("bob-cli-collect-done-preserve-distinct-id");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note(
            "\
- [x] first #task ^dup
- [x] second #task ^dup
- [x] distinct #task ^dup-1
",
        ),
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.moved_block_id_rename_count(), 0);
    assert_eq!(plan.holds.len(), 2);
    assert!(plan
        .holds
        .iter()
        .all(|hold| hold.reason == "duplicate_block_id"));
    assert_eq!(plan.files.len(), 1);
    assert!(plan.files[0]
        .archive_contents
        .as_deref()
        .expect("archive contents")
        .contains("- [x] distinct #task [completion:: 2000-01-01] ^dup-1\n"));
}

#[test]
fn block_id_deduplication_preserves_crlf_line_endings() {
    let vault = TempDir::new("bob-cli-collect-done-crlf-id-dedup");
    write_file(
        &vault.path().join("obsidian.md"),
        "---\r\ntype: [[area]]\r\n---\r\n\r\n- [x] first #task ^dup\r\n- [x] second #task ^dup\r\n",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert!(plan.files.is_empty());
    assert_eq!(plan.holds.len(), 2);
    assert!(plan
        .holds
        .iter()
        .all(|hold| hold.reason == "duplicate_block_id"));
}

#[test]
fn pathless_archive_links_gain_the_source_note_path() {
    // A pathless [[#^x]] inside an archived block whose target stayed
    // behind gains the source note path — on managed dependency lines
    // and child links alike. Fenced code, inline code, moved
    // blocks, and already-pathed links are untouched.
    let stayed = BTreeSet::from([
        "open".to_string(),
        "held".to_string(),
        "blocks".to_string(),
        "related".to_string(),
        "source".to_string(),
    ]);
    let stayed_headings = BTreeSet::new();
    let repair = repair_pathless_archive_links(
        "- [x] #task Archived ^moved\n  - ⛓️ **DEPENDS ON:** [[#^open]] • [[#^moved]]\n  - 🧱 **BLOCKS:** [[#^blocks]]\n  - 🧱 **MOVED:** [[#^moved]] → [[#^open]]\n  - 🪢 **LINKS:** [[#^related]]\n  - 🪢 **LINKED FROM:** [[#^source]]\n  - ![[#^held]]\n  - [[other#^open]]\n```\n- [[#^open]]\n```\n`[[#^open]]`\n",
        "projects/Work",
        &stayed,
        &stayed_headings,
    );
    assert_eq!(repair.link_count, 6);
    assert!(repair.contents.contains(
        "- ⛓️ **DEPENDS ON:** [[projects/Work#^open]] • [[#^moved]]"
    ));
    assert!(repair
        .contents
        .contains("- 🧱 **BLOCKS:** [[projects/Work#^blocks]]"));
    // MC27: both MOVED links qualify like any managed line — the moved
    // dependent stays pathless (it moved with the block) while the
    // stayed target gains the source note path.
    assert!(repair
        .contents
        .contains("- 🧱 **MOVED:** [[#^moved]] → [[projects/Work#^open]]"));
    assert!(repair
        .contents
        .contains("- 🪢 **LINKS:** [[projects/Work#^related]]"));
    assert!(repair
        .contents
        .contains("- 🪢 **LINKED FROM:** [[projects/Work#^source]]"));
    assert!(repair.contents.contains("- ![[projects/Work#^held]]"));
    assert!(repair.contents.contains("- [[other#^open]]"));
    assert!(repair.contents.contains("```\n- [[#^open]]\n```"));
    assert!(repair.contents.contains("`[[#^open]]`"));
}

#[test]
fn link_repair_uses_renamed_unique_moved_block_id() {
    let vault = TempDir::new("bob-cli-collect-done-renamed-link-plan");
    write_file(
        &vault.path().join("obsidian.md"),
        &with_test_close_dates("- [x] done #task ^abc123\n"),
    );
    write_file(
        &vault.path().join("daily.md"),
        "Reference [[obsidian#^abc123]].\n",
    );
    write_file(
        &vault.path().join("done/obsidian_done.md"),
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task ^abc123
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");

    assert_eq!(plan.moved_block_id_rename_count(), 1);
    assert_eq!(plan.link_repair_count(), 1);
    assert_eq!(
        plan.link_repairs[0].contents,
        "Reference [[done/obsidian_done#^abc123-1]].\n"
    );
    assert!(plan.files[0]
        .archive_contents
        .as_deref()
        .expect("archive contents")
        .contains("- [x] done #task [completion:: 2000-01-01] ^abc123-1\n"));
}

#[test]
fn below_threshold_block_ids_do_not_trigger_link_repair() {
    let vault = TempDir::new("bob-cli-collect-done-below-threshold-links");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note("- [x] below threshold #task ^abc123\n"),
    );
    write_file(
        &vault.path().join("daily.md"),
        "Still points at [[obsidian#^abc123]].\n",
    );

    let plan = build_collection_plan(vault.path(), 2).expect("build plan");

    assert!(plan.is_empty());
    assert_eq!(plan.moved_block_id_count(), 0);
    assert_eq!(plan.link_repair_count(), 0);
}

#[test]
fn repairs_wikilinks_embeds_and_aliases_to_moved_blocks() {
    let index =
        note_index(["obsidian.md", "daily.md", "done/obsidian_done.md"]);
    let moved_targets =
        moved_targets([("obsidian.md", "abc123", "done/obsidian_done")]);

    let repair = repair_links_in_note(
        "\
[[obsidian#^abc123]]
![[obsidian#^abc123]]
[[obsidian#^abc123|collect-done]]
🍅 ~~[[obsidian#^abc123|Pomodoro]]~~
[[obsidian#Heading]]
[[obsidian#^other]]
[[done/obsidian_done#^abc123]]
",
        Path::new("daily.md"),
        &index,
        &moved_targets,
    );

    assert_eq!(repair.link_count, 4);
    assert_eq!(
        repair.contents,
        "\
[[done/obsidian_done#^abc123]]
![[done/obsidian_done#^abc123]]
[[done/obsidian_done#^abc123|collect-done]]
🍅 ~~[[done/obsidian_done#^abc123|Pomodoro]]~~
[[obsidian#Heading]]
[[obsidian#^other]]
[[done/obsidian_done#^abc123]]
"
    );
}

#[test]
fn repairs_same_note_nested_and_unique_basename_links() {
    let index = note_index(["foo/bar.md", "done/foo/bar_done.md"]);
    let moved_targets =
        moved_targets([("foo/bar.md", "nested", "done/foo/bar_done")]);

    let repair = repair_links_in_note(
        "[[#^nested]] [[foo/bar#^nested]] [[bar#^nested]]\n",
        Path::new("foo/bar.md"),
        &index,
        &moved_targets,
    );

    assert_eq!(repair.link_count, 3);
    assert_eq!(
            repair.contents,
            "[[done/foo/bar_done#^nested]] [[done/foo/bar_done#^nested]] [[done/foo/bar_done#^nested]]\n"
        );
}

#[test]
fn leaves_ambiguous_basename_links_unchanged() {
    let index = note_index([
        "foo/obsidian.md",
        "bar/obsidian.md",
        "done/foo/obsidian_done.md",
    ]);
    let moved_targets = moved_targets([(
        "foo/obsidian.md",
        "abc123",
        "done/foo/obsidian_done",
    )]);

    let repair = repair_links_in_note(
        "[[obsidian#^abc123]]\n",
        Path::new("daily.md"),
        &index,
        &moved_targets,
    );

    assert_eq!(repair.link_count, 0);
    assert_eq!(repair.contents, "[[obsidian#^abc123]]\n");
}

#[test]
fn repairs_simple_markdown_inline_block_links() {
    let index = note_index(["obsidian.md", "done/obsidian_done.md"]);
    let moved_targets =
        moved_targets([("obsidian.md", "abc123", "done/obsidian_done")]);

    let repair = repair_links_in_note(
        "\
[md](obsidian.md#^abc123)
[same](#^abc123)
[wikiish](obsidian#^abc123)
[titled](obsidian.md#^abc123 \"title\")
",
        Path::new("obsidian.md"),
        &index,
        &moved_targets,
    );

    assert_eq!(repair.link_count, 3);
    assert_eq!(
        repair.contents,
        "\
[md](done/obsidian_done.md#^abc123)
[same](done/obsidian_done.md#^abc123)
[wikiish](done/obsidian_done#^abc123)
[titled](obsidian.md#^abc123 \"title\")
"
    );
}

#[test]
fn markdown_repair_skips_wikilink_spans() {
    let index = note_index(["obsidian.md", "done/obsidian_done.md"]);
    let moved_targets =
        moved_targets([("obsidian.md", "abc123", "done/obsidian_done")]);

    let repair = repair_links_in_note(
        "[[note|[alias](obsidian.md#^abc123)]] [real](obsidian.md#^abc123)\n",
        Path::new("daily.md"),
        &index,
        &moved_targets,
    );

    assert_eq!(repair.link_count, 1);
    assert_eq!(
            repair.contents,
            "[[note|[alias](obsidian.md#^abc123)]] [real](done/obsidian_done.md#^abc123)\n"
        );
}

#[test]
fn renamed_id_rewrites_own_pathless_links() {
    let vault = TempDir::new("bob-cli-collect-done-renamed-self-link");
    write_file(
        &vault.path().join("obsidian.md"),
        &area_note(
            "\
- [x] new #task ^dup
  - see [[#^dup]] and [[#^dup|alias]] and ![[#^dup]]
",
        ),
    );
    write_file(
        &vault.path().join("done/obsidian_done.md"),
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task ^dup
",
    );

    let plan = build_collection_plan(vault.path(), 1).expect("build plan");
    let archived = plan.files[0]
        .archive_contents
        .as_deref()
        .expect("archive contents")
        .to_string();
    assert!(
        archived.contains("^dup-1"),
        "renamed id present: {archived}"
    );
    assert!(
        archived.contains("[[#^dup-1]]"),
        "pathless self link rewritten: {archived}"
    );
    assert!(
        archived.contains("[[#^dup-1|alias]]"),
        "aliased self link rewritten: {archived}"
    );
    assert!(
        !archived.contains("[[#^dup]]") || archived.contains("[[#^dup-1]]"),
        "no stale self link: {archived}"
    );
}

#[test]
fn pathless_heading_links_gain_source_path() {
    let stayed_headings = BTreeSet::from(["keep".to_string()]);
    let stayed = BTreeSet::new();
    let repair = repair_pathless_archive_links(
        "- [x] #task ^a\n  - see [[#Keep]] and [[#Keep|alias]] and ![[#keep]]\n",
        "obsidian",
        &stayed,
        &stayed_headings,
    );
    assert_eq!(repair.link_count, 3);
    assert!(repair.contents.contains("[[obsidian#Keep]]"));
    assert!(repair.contents.contains("[[obsidian#Keep|alias]]"));
    assert!(repair.contents.contains("![[obsidian#keep]]"));
}

#[test]
fn archive_link_repair_skips_code() {
    let index = note_index(["obsidian.md", "done/obsidian_done.md"]);
    let moved_targets =
        moved_targets([("obsidian.md", "abc123", "done/obsidian_done")]);

    let repair = repair_links_in_note(
        "---\nparent: \"[[obsidian#^abc123]]\"\n---\n[[obsidian#^abc123]]\n```\n[[obsidian#^abc123]]\n```\n`[[obsidian#^abc123]]`\n",
        Path::new("daily.md"),
        &index,
        &moved_targets,
    );

    assert_eq!(repair.link_count, 1);
    assert!(repair.contents.contains("parent: \"[[obsidian#^abc123]]\""));
    assert!(repair.contents.contains("[[done/obsidian_done#^abc123]]\n"));
    assert!(repair.contents.contains("```\n[[obsidian#^abc123]]\n```"));
    assert!(repair.contents.contains("`[[obsidian#^abc123]]`"));
}

#[test]
fn archive_link_repair_matches_case_insensitive_basename() {
    let index = note_index(["obsidian.md", "done/obsidian_done.md"]);
    let moved_targets =
        moved_targets([("obsidian.md", "abc123", "done/obsidian_done")]);

    let repair = repair_links_in_note(
        "[[OBSIDIAN#^abc123]] [[Obsidian#^abc123|alias]]\n",
        Path::new("daily.md"),
        &index,
        &moved_targets,
    );

    assert_eq!(repair.link_count, 2);
    assert!(repair.contents.contains("[[done/obsidian_done#^abc123]]"));
    assert!(repair
        .contents
        .contains("[[done/obsidian_done#^abc123|alias]]"));
}

#[test]
fn maps_source_notes_to_archive_notes() {
    assert_eq!(
        archive_relative_path(Path::new("obsidian.md")).unwrap(),
        PathBuf::from("done/obsidian_done.md")
    );
    assert_eq!(
        archive_relative_path(Path::new("foo/bar.md")).unwrap(),
        PathBuf::from("done/foo/bar_done.md")
    );
}

#[test]
fn maps_archive_notes_to_obsidian_wiki_links() {
    assert_eq!(
        archive_wiki_link(Path::new("done/obsidian_done.md")).unwrap(),
        "[[done/obsidian_done]]"
    );
    assert_eq!(
        archive_wiki_link(Path::new("done/foo/bar_done.md")).unwrap(),
        "[[done/foo/bar_done]]"
    );
}

#[test]
fn maps_source_notes_to_obsidian_wiki_links() {
    assert_eq!(
        source_wiki_link(Path::new("obsidian.md")).unwrap(),
        "[[obsidian]]"
    );
    assert_eq!(
        source_wiki_link(Path::new("foo/bar.md")).unwrap(),
        "[[foo/bar]]"
    );
}

#[test]
fn creates_archive_frontmatter_for_new_archive_note() {
    let contents = archive_contents(None, "- [x] done #task\n", "[[obsidian]]");

    assert_eq!(
        contents,
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] done #task
"
    );
}

#[test]
fn appends_new_roots_inside_an_existing_close_month_section() {
    let existing = "\
---
parent: \"[[work]]\"
type: \"[[done]]\"
---

## 2026-11

- [x] older #task

## Notes

Keep this section in place.
";
    let contents = archive_contents(
        Some(existing),
        "## 2026-11\n\n- [x] newer #task\n",
        "[[work]]",
    );

    assert_eq!(contents.matches("## 2026-11").count(), 1);
    let old = contents.find("older #task").unwrap();
    let new = contents.find("newer #task").unwrap();
    let notes = contents.find("## Notes").unwrap();
    assert!(old < new && new < notes, "{contents}");
    assert!(contents.contains("Keep this section in place."));
}

#[test]
fn inserts_missing_month_after_legacy_content_and_before_later_month() {
    let existing = "\
---\n\
parent: \"[[work]]\"\n\
type: \"[[done]]\"\n\
---\n\
\n\
Legacy flat content.\n\
\n\
## 2026-11\n\
\n\
- [x] November root #task\n";
    let contents = archive_contents(
        Some(existing),
        "## 2026-09\n\n- [x] September root #task\n",
        "[[work]]",
    );

    let legacy = contents.find("Legacy flat content").unwrap();
    let september = contents.find("## 2026-09").unwrap();
    let november = contents.find("## 2026-11").unwrap();
    assert!(legacy < september && september < november, "{contents}");
}

#[test]
fn inserts_undated_before_the_first_month_section() {
    let existing = "\
---\n\
parent: \"[[work]]\"\n\
type: \"[[done]]\"\n\
---\n\
\n\
## 2026-11\n\
\n\
- [x] November root #task\n";
    let contents = archive_contents(
        Some(existing),
        "## Undated\n\n- [x] Undated root #task\n",
        "[[work]]",
    );

    assert!(
        contents.find("## Undated").unwrap()
            < contents.find("## 2026-11").unwrap(),
        "{contents}"
    );
}

#[test]
fn appends_new_undated_roots_inside_an_existing_undated_section() {
    let existing = "\
---\n\
parent: \"[[work]]\"\n\
type: \"[[done]]\"\n\
---\n\
\n\
## Undated\n\
\n\
- [x] Earlier root #task\n\
\n\
## 2026-11\n\
\n\
- [x] November root #task\n";
    let contents = archive_contents(
        Some(existing),
        "## Undated\n\n- [x] New root #task\n",
        "[[work]]",
    );

    let first = contents.find("## Undated").unwrap();
    let earlier = contents.find("Earlier root").unwrap();
    let new = contents.find("New root").unwrap();
    let month = contents.find("## 2026-11").unwrap();
    assert_eq!(contents.matches("## Undated").count(), 1);
    assert!(
        first < earlier && earlier < new && new < month,
        "{contents}"
    );
}

#[test]
fn ignores_fenced_month_headings_when_placing_a_new_section() {
    let existing = "\
---\n\
parent: \"[[work]]\"\n\
type: \"[[done]]\"\n\
---\n\
\n\
```md\n\
## 2026-11\n\
```\n";
    let contents = archive_contents(
        Some(existing),
        "## 2026-09\n\n- [x] September root #task\n",
        "[[work]]",
    );

    let fence_end = contents.find("```\n").unwrap();
    let september = contents.rfind("## 2026-09").unwrap();
    assert!(fence_end < september, "{contents}");
}

#[test]
fn keeps_crlf_archive_line_endings_when_inserting_a_month() {
    let existing = "---\r\nparent: \"[[work]]\"\r\ntype: \"[[done]]\"\r\n---\r\n\r\n## 2026-11\r\n\r\n- [x] November root #task\r\n";
    let contents = archive_contents(
        Some(existing),
        "## 2026-09\r\n\r\n- [x] September root #task\r\n",
        "[[work]]",
    );

    assert!(contents.contains("## 2026-09\r\n\r\n"));
    assert!(!contents.replace("\r\n", "").contains('\n'), "{contents:?}");
}

#[test]
fn adds_archive_parent_to_existing_frontmatter() {
    let contents = archive_contents(
        Some(
            "\
---
title: Existing archive
---

- [x] old #task
",
        ),
        "- [-] canceled #task\n",
        "[[obsidian]]",
    );

    assert_eq!(
        contents,
        "\
---
title: Existing archive
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task
- [-] canceled #task
"
    );
}

#[test]
fn updates_existing_archive_parent_frontmatter() {
    let contents = archive_contents(
        Some(
            "\
---
parent: \"[[old]]\"
type: \"[[done]]\"
---
",
        ),
        "- [x] done #task\n",
        "[[obsidian]]",
    );

    assert_eq!(
        contents,
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---
- [x] done #task
"
    );
}

#[test]
fn inserts_missing_archive_type_frontmatter() {
    let contents = archive_contents(
        Some(
            "\
---
parent: \"[[obsidian]]\"
---

- [x] old #task
",
        ),
        "",
        "[[obsidian]]",
    );

    assert_eq!(
        contents,
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task
"
    );
}

#[test]
fn replaces_stale_archive_type_frontmatter() {
    let contents = archive_contents(
        Some(
            "\
---
parent: \"[[obsidian]]\"
type: \"[[old]]\"
---
",
        ),
        "",
        "[[obsidian]]",
    );

    assert_eq!(
        contents,
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---
"
    );
}

#[test]
fn leaves_correct_archive_frontmatter_unchanged() {
    let original = "\
---
title: Existing archive
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

- [x] old #task
";

    assert_eq!(
        archive_contents(Some(original), "", "[[obsidian]]"),
        original
    );
}

#[test]
fn preserves_crlf_when_repairing_archive_frontmatter() {
    let contents = archive_contents(
        Some("---\r\nparent: \"[[done]]\"\r\n---\r\n\r\n"),
        "",
        "[[obsidian]]",
    );

    assert_eq!(
        contents,
        "---\r\nparent: \"[[obsidian]]\"\r\ntype: \"[[done]]\"\r\n---\r\n\r\n"
    );
}

#[test]
fn creates_archive_frontmatter_with_nested_source_parent() {
    let contents = archive_contents(None, "- [x] done #task\n", "[[foo/bar]]");

    assert_eq!(
        contents,
        "\
---
parent: \"[[foo/bar]]\"
type: \"[[done]]\"
---

- [x] done #task
"
    );
}

#[test]
fn prepends_archive_frontmatter_when_existing_note_has_none() {
    let contents = archive_contents(
        Some("# Archive\n"),
        "- [x] done #task\n",
        "[[obsidian]]",
    );

    assert_eq!(
        contents,
        "\
---
parent: \"[[obsidian]]\"
type: \"[[done]]\"
---

# Archive
- [x] done #task
"
    );
}

#[test]
fn adds_done_tasks_to_existing_source_frontmatter() {
    let contents = ensure_source_done_tasks_frontmatter(
        "\
---
title: Project
---

# Project
",
        "[[done/project_done]]",
    );

    assert_eq!(
        contents,
        "\
---
title: Project
done_tasks: \"[[done/project_done]]\"
---

# Project
"
    );
}

#[test]
fn creates_source_frontmatter_for_done_tasks() {
    let contents = ensure_source_done_tasks_frontmatter(
        "# Project\n",
        "[[done/project_done]]",
    );

    assert_eq!(
        contents,
        "\
---
done_tasks: \"[[done/project_done]]\"
---

# Project
"
    );
}

#[test]
fn replaces_stale_done_tasks_frontmatter() {
    let contents = ensure_source_done_tasks_frontmatter(
        "\
---
done_tasks: \"[[done/old_done]]\"
title: Project
---
",
        "[[done/project_done]]",
    );

    assert_eq!(
        contents,
        "\
---
done_tasks: \"[[done/project_done]]\"
title: Project
---
"
    );
}

#[test]
fn leaves_correct_done_tasks_frontmatter_unchanged() {
    let original = "\
---
done_tasks: \"[[done/project_done]]\"
title: Project
---

# Project
";

    assert_eq!(
        ensure_source_done_tasks_frontmatter(original, "[[done/project_done]]"),
        original
    );
}

#[test]
fn preserves_crlf_when_adding_done_tasks_frontmatter() {
    let contents = ensure_source_done_tasks_frontmatter(
        "---\r\ntitle: Project\r\n---\r\n\r\n# Project\r\n",
        "[[done/project_done]]",
    );

    assert_eq!(
            contents,
            "---\r\ntitle: Project\r\ndone_tasks: \"[[done/project_done]]\"\r\n---\r\n\r\n# Project\r\n"
        );
}

#[test]
fn default_settings_classify_x_x_and_dash_as_closed() {
    let settings = default_archive_settings();
    let transform = transform_markdown_with_settings(
        "- [x] done #task\n- [X] uppercase #task\n- [-] canceled #task\n- [ ] open #task\n",
        &settings,
    );
    assert_eq!(transform.task_count, 3);
    assert_eq!(
        transform.archive_append,
        "- [x] done #task\n- [X] uppercase #task\n- [-] canceled #task\n"
    );
    assert_eq!(transform.source_contents, "- [ ] open #task\n");
}

#[test]
fn closed_status_follows_tasks_settings_not_hardcoded_checkboxes() {
    let mut settings = default_archive_settings();
    settings.status_types.remove(&'x');
    settings.status_types.remove(&'X');
    settings.status_types.insert(
        'd',
        super::super::super::task_status_hooks::TaskStatusType::Done,
    );
    let transform = transform_markdown_with_settings(
        "- [d] custom done #task\n- [x] no longer done #task\n- [-] still canceled #task\n",
        &settings,
    );
    assert_eq!(transform.task_count, 2);
    assert_eq!(
        transform.archive_append,
        "- [d] custom done #task\n- [-] still canceled #task\n"
    );
    assert_eq!(transform.source_contents, "- [x] no longer done #task\n");
}

#[test]
fn fenced_closed_task_is_not_collected() {
    let transform =
        transform_markdown("- [x] real #task\n```\n- [x] fenced #task\n```\n");
    assert_eq!(transform.task_count, 1);
    assert_eq!(transform.archive_append, "- [x] real #task\n");
    assert!(transform.source_contents.contains("- [x] fenced #task"));
}

#[test]
fn archive_keeps_task_recipe_bytes_and_ignores_recipe_ids_and_tasks() {
    let source = concat!(
        "- [x] #task Finished ^finished\n",
        "\t```sase\n",
        "\t+demo %m:@xlarge #plan  \n",
        "\t- [ ] #task apparent #agent ^recipe-id\n",
        "\t[[source#^recipe-id]]\n",
        "\t```\n",
        "- [ ] #task Keep live ^live\n",
    );
    let transformed = transform_markdown(source);

    assert_eq!(transformed.task_count, 1);
    assert_eq!(
        transformed.moved_block_ids,
        BTreeSet::from(["finished".to_string()])
    );
    assert_eq!(
        transformed
            .moved_block_id_occurrences
            .iter()
            .map(|occurrence| occurrence.id.as_str())
            .collect::<Vec<_>>(),
        ["finished"]
    );
    assert!(transformed.archive_append.contains(
        "\t```sase\n\t+demo %m:@xlarge #plan  \n\t- [ ] #task apparent #agent ^recipe-id\n\t[[source#^recipe-id]]\n\t```\n"
    ));
    assert!(transformed
        .source_contents
        .contains("#task Keep live ^live"));
    assert!(!transformed.source_contents.contains("#task Finished"));
}

#[test]
fn percent_comment_closed_task_is_not_collected() {
    let transform =
        transform_markdown("- [x] real #task\n%%\n- [x] commented #task\n%%\n");
    assert_eq!(transform.task_count, 1);
    assert_eq!(transform.archive_append, "- [x] real #task\n");
    assert!(transform.source_contents.contains("- [x] commented #task"));
}

#[test]
fn frontmatter_closed_task_is_not_collected() {
    let transform =
        transform_markdown("---\n- [x] yaml #task\n---\n\n- [x] real #task\n");
    assert_eq!(transform.task_count, 1);
    assert_eq!(transform.archive_append, "- [x] real #task\n");
    assert!(transform.source_contents.contains("- [x] yaml #task"));
}

#[test]
fn prj_anchor_line_stays_while_sibling_moves() {
    let transform = transform_markdown(
        "- [x] #task Ship #hide ^prj\n- [x] sibling #task\n",
    );
    assert_eq!(transform.task_count, 1);
    assert_eq!(transform.archive_append, "- [x] sibling #task\n");
    assert!(transform.source_contents.contains("^prj"));
    assert_eq!(transform.skip_counts.get(SKIP_PRJ).copied(), Some(1));
}

#[test]
fn pristine_cascade_row_stays_while_edited_log_and_sibling_move() {
    let contents = "\
- [-] #task Draft [cancelled:: 2000-01-01] ^draft
\t- ❌ **CANCEL LOG**
\t\t- *2000-01-01 09:00* — 📁 project canceled · [[work#^prj|work]]
- [-] #task Edited [cancelled:: 2000-01-01] ^edited
\t- ❌ **CANCEL LOG**
\t\t- *2000-01-01 09:00* — 📁 project canceled · [[work#^prj|work]] (note)
- [x] leftover #task
";
    let index =
        crate::native::vault_links::NoteIndex::from_paths([PathBuf::from(
            "work.md",
        )]);
    let note = ArchiveNoteContext {
        relative_path: Path::new("work.md"),
        note_index: &index,
    };
    let transform = transform_markdown_with_selected_roots(
        contents,
        &default_archive_settings(),
        None,
        Some(&note),
    );
    assert_eq!(
        transform.skip_counts.get(SKIP_PRISTINE_CASCADE).copied(),
        Some(1)
    );
    assert!(transform.source_contents.contains("^draft"));
    assert!(transform.source_contents.contains("CANCEL LOG"));
    assert!(transform.archive_append.contains("^edited"));
    assert!(transform.archive_append.contains("leftover"));
    assert!(!transform.archive_append.contains("^draft"));
}

#[test]
fn archives_closed_owner_with_open_reqs() {
    let contents = "\
- [x] parent #task
  - [ ] open req
  - [>] [[#^carried|Carried]]
";
    let transform = transform_markdown(contents);
    assert_eq!(transform.task_count, 1);
    assert!(transform.holds.is_empty(), "{:?}", transform.holds);
    assert!(transform.archive_append.contains("- [x] parent #task"));
    assert!(transform.archive_append.contains("- [ ] open req"));
    assert!(transform
        .archive_append
        .contains("[>] [[#^carried|Carried]]"));
}

#[test]
fn holds_closed_root_with_open_task_descendant() {
    let contents = "\
- [x] parent #task
  - [ ] child #task
";
    let transform = transform_markdown(contents);
    assert_eq!(transform.task_count, 0);
    assert_eq!(transform.source_contents, contents);
    assert!(transform.archive_append.is_empty());
    assert_eq!(
        transform.holds,
        vec![HeldTask {
            line: 1,
            reason: HOLD_OPEN_SUBTASK,
            block_ids: Vec::new(),
        }]
    );
}

#[test]
fn link_repair_rewrites_only_targets_inside_snoozed_rows() {
    let index =
        note_index(["obsidian.md", "daily.md", "done/obsidian_done.md"]);
    let moved_targets =
        moved_targets([("obsidian.md", "gone", "done/obsidian_done")]);

    let before = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] () — WORK\n",
        "\n",
        "## Snoozed\n",
        "\n",
        "- **1530** [[obsidian#^gone]]\n",
        "  - Keep this note\n",
        "  - nested detail\n",
        "- **1700** [[obsidian#^kept]]\n",
        "- ~~**0900** [[obsidian#^gone]]~~ · woke 09:05\n",
        "  - old note\n",
        "\n",
        "## Next\n",
        "\n",
        "- sentinel stays put\n",
    );
    let repair = repair_links_in_note(
        before,
        Path::new("daily.md"),
        &index,
        &moved_targets,
    );

    assert!(repair.link_count >= 2, "both gone links repair");
    let after = repair.contents;
    // Only the moved target path changes: the time, strike marker, woke
    // time, notes, unrelated rows, and sentinel stay byte-identical.
    for line in [
        "- **1530** [[done/obsidian_done#^gone",
        "  - Keep this note",
        "  - nested detail",
        "- **1700** [[obsidian#^kept]]",
        "- ~~**0900** [[done/obsidian_done#^gone",
        "~~ · woke 09:05",
        "  - old note",
        "## Next",
        "- sentinel stays put",
    ] {
        assert!(after.contains(line), "keeps {line:?}:\n{after}");
    }
    assert!(
        !after.contains("[[obsidian#^gone]]"),
        "no stale target remains:\n{after}"
    );
    assert_eq!(
        after
            .lines()
            .filter(|line| line.starts_with("- **") || line.starts_with("- ~~"))
            .count(),
        3,
        "row count unchanged:\n{after}"
    );
}
