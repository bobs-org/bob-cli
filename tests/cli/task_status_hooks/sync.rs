//! Fixture sync, grouping, rank, duplicate prune.

use crate::support::*;
use std::fs;
use std::path::Path;

#[test]
fn reconcile_status_only_flips_skip_quiet_period_but_structural_edits_wait() {
    let temp = TempDir::new("bob-cli-task-status-hooks-structural-quiet");
    let touch_future = |path: &Path| touch_mtime_offset(path, 3600);
    let run = |vault: &Path, daily: &Path, state: &Path| {
        bob_command()
            .args(["task", "reconcile", "--format", "json", "-r", "0"])
            .arg("--bob-dir")
            .arg(vault)
            .env("BOB_DAY_FILE", daily)
            .env("BOB_NOW", "2026-07-16")
            .env("XDG_STATE_HOME", state)
            .output()
            .expect("run quiet-period reconciliation")
    };

    // A current Task Link raises a Ready task to Next by changing only
    // its checkbox. That write is safe during the quiet interval.
    let status_vault = temp.path().join("status-only");
    let status_daily = status_vault.join("2026/20260716.md");
    let status_task = status_vault.join("tasks.md");
    write_file(
        &status_daily,
        "## Pomodoros\n\n- [ ] Current (0900-0930)\n  - [[tasks#^work]]\n",
    );
    write_file(&status_task, "- [ ] #task Work ^work\n");
    write_blocked_tasks_settings(&status_vault);
    touch_future(&status_task);
    let status_only = run(
        &status_vault,
        &status_daily,
        &temp.path().join("status-state"),
    );
    assert_eq!(
        status_only.status.code(),
        Some(0),
        "{}",
        format_output(&status_only)
    );
    assert_eq!(
        fs::read_to_string(&status_task).unwrap(),
        "- [*] #task Work ^work\n"
    );

    // A project Blocked transition also inserts the derived tag, so it
    // remains structural and is deferred for a recently edited note.
    let tag_vault = temp.path().join("tag-edit");
    let tag_daily = tag_vault.join("2026/20260716.md");
    let project = tag_vault.join("proj.md");
    write_file(&tag_daily, "## Pomodoros\n\n- [ ] Current (0900-0930)\n");
    write_file(
        &project,
        concat!(
            "---\n",
            "type: \"[[project]]\"\n",
            "status: wip\n",
            "---\n",
            "- [ ] #task #prj Project [scheduled:: 2026-07-20] ^prj\n",
            "- [ ] #task Resident ^resident\n",
        ),
    );
    write_blocked_tasks_settings(&tag_vault);
    let project_before = fs::read_to_string(&project).unwrap();
    touch_future(&project);
    let tag_edit = run(&tag_vault, &tag_daily, &temp.path().join("tag-state"));
    assert_eq!(
        tag_edit.status.code(),
        Some(1),
        "{}",
        format_output(&tag_edit)
    );
    let tag_json: serde_json::Value =
        serde_json::from_str(stdout(&tag_edit).trim()).unwrap();
    assert_eq!(tag_json["reason"], "quiet_period");
    assert_eq!(fs::read_to_string(&project).unwrap(), project_before);

    // Recovering a fresh, formerly Blocked task writes [unblocked::],
    // which is structural even without a project tag change.
    let unblock_vault = temp.path().join("unblocked-field");
    let unblock_daily = unblock_vault.join("2026/20260716.md");
    let tasks = unblock_vault.join("tasks.md");
    write_file(
        &unblock_daily,
        "## Pomodoros\n\n- [ ] Current (0900-0930)\n",
    );
    write_file(
        &tasks,
        concat!(
            "- [?] #task Return [fresh:: 2026-07-15] [dependsOn:: tasks__pre] ^return\n",
            "  - ⛓️ **DEPENDS ON:** [[#^pre]]\n",
            "- [x] #task Finished [id:: tasks__pre] ^pre\n",
        ),
    );
    write_blocked_tasks_settings(&unblock_vault);
    let tasks_before = fs::read_to_string(&tasks).unwrap();
    touch_future(&tasks);
    let unblock = run(
        &unblock_vault,
        &unblock_daily,
        &temp.path().join("unblock-state"),
    );
    assert_eq!(
        unblock.status.code(),
        Some(1),
        "{}",
        format_output(&unblock)
    );
    let unblock_json: serde_json::Value =
        serde_json::from_str(stdout(&unblock).trim()).unwrap();
    assert_eq!(unblock_json["reason"], "quiet_period");
    assert_eq!(fs::read_to_string(&tasks).unwrap(), tasks_before);
}

#[test]
fn reconcile_raises_ready_with_keeps_to_next_without_keeps() {
    let temp = TempDir::new("bob-cli-task-status-hooks-keeps-raise");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260716.md");
    let tasks = vault.join("tasks.md");
    write_file(
        &daily,
        "## Pomodoros\n\n- [ ] Current (0900-0930)\n  - [[tasks#^work]]\n",
    );
    write_file(
        &tasks,
        "- [ ] #task Work [fresh:: 2026-07-01] [keeps:: 2] ^work\n",
    );
    write_blocked_tasks_settings(&vault);

    let applied = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("raise Ready with keeps");
    assert_success(&applied);
    let after = fs::read_to_string(&tasks).unwrap();
    assert!(
        after.lines().any(|line| {
            line.contains("- [*]")
                && line.contains("^work")
                && !line.contains("[keeps::")
        }),
        "Ready with keeps becomes Next without keeps:\n{after}"
    );
}

#[test]
fn task_status_hooks_syncs_fixture_and_is_idempotent() {
    let temp = TempDir::new("bob-cli-task-status-hooks-sync");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260710.md");
    let dev = vault.join("dev.md");
    let alpha = vault.join("Projects/Alpha.md");
    write_blocked_tasks_settings(&vault);
    write_file(
        &daily,
        include_str!("../../fixtures/task_status_hooks/2026/20260710.md"),
    );
    let dev_fixture = include_str!("../../fixtures/task_status_hooks/dev.md")
        .replacen(
            "# Development",
            "---\ntype: [[area]]\ncolor: blue\n---\n# Development",
            1,
        );
    write_file(&dev, &dev_fixture);
    write_file(
        &alpha,
        include_str!("../../fixtures/task_status_hooks/Projects/Alpha.md"),
    );
    let original_dev = fs::read(&dev).expect("read fixture before dry-run");
    let original_alpha = fs::read(&alpha).expect("read fixture before dry-run");
    let original_daily = fs::read(&daily).expect("read daily before dry-run");

    let dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("dry-run bob task reconcile fixture");
    assert_success(&dry_run);
    assert_eq!(
        fs::read(&dev).expect("read dev after dry-run"),
        original_dev
    );
    assert_eq!(
        fs::read(&alpha).expect("read alpha after dry-run"),
        original_alpha
    );
    assert_eq!(
        fs::read(&daily).expect("read daily after dry-run"),
        original_daily
    );
    let json: serde_json::Value =
        serde_json::from_str(stdout(&dry_run).trim()).expect("dry-run JSON");
    assert_eq!(json["ok"], true);
    assert_eq!(json["dry_run"], true);
    assert_eq!(json["daily_file"], "2026/20260710.md");
    assert_eq!(json["open_pomodoros"], 2);
    assert_eq!(json["references"], 4);
    assert_eq!(json["dependency_references"], 3);
    assert_eq!(json["scanned_files"], 3);
    assert!(
        json.get("legacy_dependency_children").is_none(),
        "legacy_dependency_children key was removed from hooks JSON"
    );
    assert_eq!(json["marked_next"].as_array().unwrap().len(), 1);
    assert!(json["marked_in_progress"].as_array().unwrap().is_empty());
    assert!(json["cleared"].as_array().unwrap().is_empty());
    assert_eq!(json["cleared_in_progress"].as_array().unwrap().len(), 0);
    assert_eq!(json["kept_next"], 1);
    assert_eq!(json["kept_in_progress"], 1);
    // Managed Depends-On links derive Blocked for the two open
    // dependents and promote the explicit dependency chain
    // (`docs/task-dependencies.md` §§4.2, 5).
    assert_eq!(json["marked_blocked"].as_array().unwrap().len(), 2);
    assert!(json["marked_blocked"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| {
            item["block_id"] == "promote"
                && item["from"] == " "
                && item["to"] == "?"
                && item["open_dependency_ids"]
                    == serde_json::json!(["dev__dep-one"])
        }));
    assert!(json["marked_blocked"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| {
            item["block_id"] == "dep-one"
                && item["from"] == " "
                && item["to"] == "?"
                && item["open_dependency_ids"]
                    == serde_json::json!(["Projects__Alpha__dep-two"])
        }));
    assert!(json["unblocked"].as_array().unwrap().is_empty());
    assert_eq!(
        json["embedded_completed_references"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        json["struck_completed_references"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(json["struck_completed_references"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["removed_embed"] == true));
    assert_eq!(
        json["moved_completed_references"].as_array().unwrap().len(),
        0
    );
    assert_eq!(json["marker_added_references"].as_array().unwrap().len(), 1);
    assert_eq!(
        json["marker_removed_references"].as_array().unwrap().len(),
        2
    );
    assert_eq!(json["removed_duplicate_lines"].as_array().unwrap().len(), 1);
    let consumed = json["consumed_blocked_references"].as_array().unwrap();
    assert_eq!(consumed.len(), 1, "{consumed:?}");
    assert_eq!(consumed[0]["path"], "2026/20260710.md");
    assert_eq!(consumed[0]["task"]["path"], "dev.md");
    assert_eq!(consumed[0]["task"]["block_id"], "promote");
    assert_eq!(
        consumed[0]["reasons"],
        serde_json::json!(["local_dependency"])
    );
    assert_eq!(json["removed_duplicate_lines"][0]["line_number"], 10);
    assert_eq!(
        json["removed_duplicate_lines"][0]["pomodoro"],
        "- [ ] Future session"
    );
    assert_eq!(
        json["removed_duplicate_lines"][0]["line"],
        "    - Finish [[dev#^done|completed work]] with [[dev#^promote]]"
    );
    assert_eq!(
        json["removed_duplicate_lines"][0]["duplicate_tasks"],
        serde_json::json!([
            {"path": "dev.md", "block_id": "done"},
            {"path": "dev.md", "block_id": "promote"}
        ])
    );
    assert!(json["unresolved_references"].as_array().unwrap().is_empty());
    let marked = json["marked_next"].as_array().unwrap();
    assert!(marked.iter().any(|item| {
        item["path"] == "Projects/Alpha.md"
            && item["block_id"] == "dep-two"
            && item["dependency"] == true
    }));

    let applied = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("apply bob task reconcile fixture");
    assert_success(&applied);
    let report = stdout(&applied);
    assert!(
        report.contains("marked next")
            && report.contains("marked Pomodoro references")
            && report.contains("unmarked Pomodoro references")
            && report.contains("removed duplicate task-link lines")
            && report.contains("(dependency)")
            && report.contains(
                "Summary: 1 marked next, 0 marked in progress, 0 cleared"
            ),
        "unexpected bob task reconcile report:\n{}",
        format_output(&applied)
    );
    let dev_contents = fs::read_to_string(&dev).expect("read updated dev");
    assert!(
        dev_contents.contains("type: [[area]]\ncolor: blue"),
        "task reconciliation changed area frontmatter:\n{dev_contents}"
    );
    assert!(dev_contents.contains(
        "- [?] #task Promote me [dependsOn:: dev__dep-one, dev__done-dep] ^promote"
    ));
    assert!(dev_contents.contains(
        "- [?] #task Same-file dependency [id:: dev__dep-one] [dependsOn:: Projects__Alpha__dep-two] ^dep-one"
    ));
    assert!(dev_contents.contains(
        "- [x] #task Completed dependency stays done [id:: dev__done-dep] ^done-dep"
    ));
    assert!(dev_contents
        .contains("- [ ] #task Plain link is not a dependency ^plain"));
    assert!(dev_contents.contains(
        "- [ ] #task Fenced transclusion is not a dependency ^fenced-dep"
    ));
    assert!(dev_contents
        .contains("- [*] #task Stale dependency clears ^stale-child"));
    assert!(dev_contents.contains("- [*] #task Already next ^already"));
    assert!(dev_contents.contains("- [*] #task Clear me ^orphan"));
    assert!(dev_contents
        .contains("- [ ] #task Closed reference stays todo ^closed"));
    assert!(dev_contents.contains("- [x] #task Done stays done ^done"));
    assert!(dev_contents
        .contains("- [-] #task Cancelled stays cancelled ^cancelled"));
    assert!(dev_contents.contains("- [!] #task Unknown stays unknown ^unknown"));
    assert!(dev_contents.contains("- [*] Not a Tasks task ^not-a-task"));
    let daily_contents =
        fs::read_to_string(&daily).expect("read updated daily");
    assert!(
        !daily_contents.contains("[[dev#^promote]]"),
        "blocked promote link is consumed:\n{daily_contents}"
    );
    assert!(daily_contents.contains(concat!(
        "  - Work on [[Projects/Alpha#^working]] and [[dev#^already]]\n",
        "  - ~~[[dev#^done|already embedded]]~~\n",
        "- [ ] Future session\n",
        "      - Keep this nested detail with the moved bullet.\n",
    )));
    assert!(daily_contents.contains(concat!(
        "- [x] Closed session (0930-1000)\n",
        "  - 🍅 [[dev#^closed]]\n",
        "  - ~~[[dev#^done|historical completed work]]~~\n",
        "  - ~~[[dev#^done|historical embedded work]]~~\n",
    )));
    let alpha_contents =
        fs::read_to_string(&alpha).expect("read updated alpha");
    assert!(alpha_contents.contains(
        "- [*] #task Cross-file recursive dependency [id:: Projects__Alpha__dep-two] ^dep-two"
    ));

    let second = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("rerun bob task reconcile fixture");
    assert_success(&second);
    assert!(
        stdout(&second).contains("already in sync, no changes"),
        "expected idempotent no-op:\n{}",
        format_output(&second)
    );

    let canonical_json = bob_command()
        .args(["task", "reconcile"])
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_CLI_USE_SCRIPT", "1")
        .env("XDG_CACHE_HOME", temp.path().join("alias-cache"))
        .output()
        .expect("run canonical bob task reconcile JSON no-op");
    assert_success(&canonical_json);
    for alias in ["task-status-setter", "mark-next-tasks"] {
        let alias_json = bob_command()
            .arg(alias)
            .arg("--format")
            .arg("json")
            .arg("--bob-dir")
            .arg(&vault)
            .env("BOB_DAY_FILE", &daily)
            .env("BOB_CLI_USE_SCRIPT", "1")
            .env("XDG_CACHE_HOME", temp.path().join("alias-cache"))
            .output()
            .unwrap_or_else(|error| {
                panic!("run compatibility alias {alias} JSON no-op: {error}")
            });
        assert_success(&alias_json);
        // Lock timings vary run to run, so byte equality would flake:
        // compare the parsed documents with the timing fields normalized.
        let mut canonical_value: serde_json::Value =
            serde_json::from_str(stdout(&canonical_json).trim())
                .expect("canonical JSON no-op");
        let mut alias_value: serde_json::Value =
            serde_json::from_str(stdout(&alias_json).trim())
                .expect("alias JSON no-op");
        for value in [&mut canonical_value, &mut alias_value] {
            let lock = value
                .get("lock")
                .expect("reconcile JSON carries lock timings");
            for field in ["waited_ms", "attempts", "held_ms"] {
                assert!(
                    lock.get(field).and_then(|item| item.as_u64()).is_some(),
                    "lock.{field} must be a nonnegative integer: {lock}"
                );
            }
            value["lock"] = serde_json::json!({
                "waited_ms": 0,
                "attempts": 0,
                "held_ms": 0,
            });
        }
        assert_eq!(alias_value, canonical_value);
    }
    assert!(
        !temp.path().join("alias-cache/bob-cli/scripts").exists(),
        "task-status compatibility aliases must remain native-only"
    );

    let without_root = fs::read_to_string(&daily)
        .expect("read daily before removing root link")
        .replace("[[dev#^promote]]", "[[dev]]");
    write_file(&daily, &without_root);
    let stale_chain = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("clear stale dependency chain");
    assert_success(&stale_chain);
    let dev_contents = fs::read_to_string(&dev).expect("read sticky chain");
    assert!(dev_contents.contains(
        "- [?] #task Promote me [dependsOn:: dev__dep-one, dev__done-dep] ^promote"
    ));
    assert!(dev_contents.contains(
        "- [?] #task Same-file dependency [id:: dev__dep-one] [dependsOn:: Projects__Alpha__dep-two] ^dep-one"
    ));
    let alpha_contents = fs::read_to_string(&alpha).expect("read sticky alpha");
    assert!(alpha_contents.contains(
        "- [*] #task Cross-file recursive dependency [id:: Projects__Alpha__dep-two] ^dep-two"
    ));
}

#[test]
fn task_status_hooks_groups_area_project_tasks_after_final_statuses() {
    let temp = TempDir::new("bob-cli-task-status-hooks-status-groups");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260710.md");
    let project = vault.join("alpha.md");
    let area = vault.join("Areas/Home.md");
    let ordinary = vault.join("notes.md");
    let archived = vault.join("done/Archive.md");
    let generated = vault.join("_generated/Ref.md");
    let template = vault.join("_templates/Task.md");
    let state = temp.path().join("state");
    let lock = temp.path().join("task-status-hooks.lock");

    write_blocked_tasks_settings(&vault);
    write_file(
        &daily,
        concat!(
            "---\n",
            "type: [[project]]\n",
            "---\n",
            "# Today\n\n",
            "## Pomodoros\n\n",
            "- [ ] Current (0900-0930)\n",
            "  - [[alpha#^promote]]\n",
            "  - [[Areas/Home#^already]]\n",
            "  - [[Areas/Home#^working]]\n",
            "\n",
            "## Tasks\n\n",
            "- [x] #task Daily task is not grouped ^daily\n",
        ),
    );
    write_file(
        &project,
        concat!(
            "---\n",
            "type: [[project]]\n",
            "---\n",
            "# Alpha\n\n",
            "## Tasks\n\n",
            "Project context.\n\n",
            "- [ ] #task Keep in intake ^ready\n",
            "- [ ] #task Promote from Pomodoro ^promote\n",
            "- [/] #task Stale work clears ^stale\n",
            "- [ ] #task Future blocked [scheduled:: 2026-07-11] ^future\n",
            "- [x] #task Finished ^done\n",
            "- [-] #task Canceled without block\n",
            "\n",
            "## Notes\n\n",
            "- [x] #task Outside Tasks is not grouped ^outside\n",
        ),
    );
    write_file(
        &area,
        concat!(
            "---\n",
            "type: \"[[area]]\"\n",
            "---\n",
            "# Home\n\n",
            "## Tasks\n\n",
            "- [*] #task Already next ^already\n",
            "- [/] #task Keep working ^working\n",
        ),
    );
    write_file(
        &ordinary,
        concat!(
            "# Ordinary\n\n",
            "## Tasks\n\n",
            "- [x] #task Ordinary done ^ordinary\n",
        ),
    );
    for path in [&archived, &generated, &template] {
        write_file(
            path,
            concat!(
                "---\n",
                "type: [[project]]\n",
                "---\n",
                "# Excluded\n\n",
                "## Tasks\n\n",
                "- [x] #task Excluded done ^excluded\n",
            ),
        );
    }

    let dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("dry-run grouped bob task reconcile");
    assert_success(&dry_run);
    assert!(
        stderr(&dry_run).is_empty(),
        "unexpected dry-run stderr:\n{}",
        format_output(&dry_run)
    );
    assert!(
        !state.join("bob-cli/task-status-hooks").exists(),
        "dry-run must not create recovery state"
    );
    let dry_json: serde_json::Value =
        serde_json::from_str(stdout(&dry_run).trim())
            .expect("grouping dry-run JSON");
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["marked_next"].as_array().unwrap().len(), 1);
    assert_eq!(dry_json["cleared_in_progress"].as_array().unwrap().len(), 0);
    assert_eq!(dry_json["marked_blocked"].as_array().unwrap().len(), 1);
    assert_eq!(
        dry_json["grouped_task_sections"].as_array().unwrap().len(),
        2
    );
    assert_eq!(dry_json["applied_files"], serde_json::json!([]));
    assert_eq!(dry_json["deferred_files"], serde_json::json!([]));
    assert_eq!(dry_json["recovery_directory"], serde_json::Value::Null);
    let project_group = dry_json["grouped_task_sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["path"] == "alpha.md")
        .expect("project grouping report");
    assert_eq!(project_group["original_heading_line"], 6);
    assert_eq!(
        project_group["heading_ancestry"],
        serde_json::json!(["Alpha", "Tasks"])
    );
    assert_eq!(project_group["open"], 1);
    assert_eq!(project_group["next_and_in_progress"], 2);
    assert_eq!(project_group["blocked"], 1);
    assert_eq!(project_group["done_and_canceled"], 2);
    assert_eq!(project_group["moved_block_count"], 5);
    assert_eq!(
        project_group["moved_blocks"][0],
        serde_json::json!({
            "original_line": 11,
            "destination": "next_and_in_progress"
        })
    );
    assert!(!fs::read_to_string(&project)
        .unwrap()
        .contains("Next & In Progress"));
    assert!(!fs::read_to_string(&area)
        .unwrap()
        .contains("Next & In Progress"));

    let human_dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("human dry-run grouped bob task reconcile");
    assert_success(&human_dry_run);
    let human = stdout(&human_dry_run);
    assert!(
        human.contains("would group task sections")
            && human.contains("alpha.md")
            && human.contains("open 1 · next/in progress 2")
            && human.contains("Summary:")
            && !human.contains("already in sync, no changes"),
        "unexpected grouping human dry-run:\n{}",
        format_output(&human_dry_run)
    );

    let applied = bob_command()
        .args(["task", "reconcile"])
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("apply grouped bob task reconcile");
    assert_success(&applied);
    let applied_json: serde_json::Value =
        serde_json::from_str(stdout(&applied).trim())
            .expect("grouping apply JSON");
    assert_eq!(
        applied_json["applied_files"],
        serde_json::json!(["Areas/Home.md", "alpha.md"])
    );
    let recovery = applied_json["recovery_directory"]
        .as_str()
        .expect("recovery directory");
    assert!(
        Path::new(recovery).join("manifest.json").is_file(),
        "missing recovery manifest in {recovery}"
    );
    let project_after = fs::read_to_string(&project).unwrap();
    assert_text_order(
        &project_after,
        &[
            "## Tasks",
            "[`⚪ 1 open`](#Alpha#Tasks)",
            "Project context.",
            "- [ ] #task Keep in intake ^ready",
            "### Next & In Progress",
            "- [*] #task Promote from Pomodoro ^promote",
            "- [/] #task Stale work clears ^stale",
            "### Blocked",
            "- [?] #task Future blocked [scheduled:: 2026-07-11] ^future",
            "### Done & Canceled",
            "- [x] #task Finished ^done",
            "- [-] #task Canceled without block",
            "## Notes",
            "- [x] #task Outside Tasks is not grouped ^outside",
        ],
    );
    assert!(
        !project_after.contains("bob:task-status-group"),
        "written project note must not contain group markers"
    );
    let area_after = fs::read_to_string(&area).unwrap();
    assert_text_order(
        &area_after,
        &[
            "## Tasks",
            "[`⚪ 0 open`](#Home#Tasks)",
            "### Next & In Progress",
            "- [*] #task Already next ^already",
            "- [/] #task Keep working ^working",
        ],
    );
    assert!(
        !area_after.contains("### Blocked")
            && !area_after.contains("### Done & Canceled"),
        "area note with only Next tasks must not emit empty groups:\n{area_after}"
    );
    assert!(
        !area_after.contains("bob:task-status-group"),
        "written area note must not contain group markers"
    );
    for path in [&daily, &ordinary, &archived, &generated, &template] {
        let contents = fs::read_to_string(path).unwrap();
        assert!(
            !contents.contains("bob:task-status-group")
                && !contents.contains("bob:task-status-badges"),
            "{} should not receive generated groups",
            path.display()
        );
    }

    let project_mtime = fs::metadata(&project).unwrap().modified().unwrap();
    let second = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("rerun grouped bob task reconcile");
    assert_success(&second);
    assert!(
        stdout(&second).contains("already in sync, no changes"),
        "expected idempotent no-op:\n{}",
        format_output(&second)
    );
    assert_eq!(
        fs::metadata(&project).unwrap().modified().unwrap(),
        project_mtime
    );

    let capture = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("Captured ready @alpha^captured")
        .env("BOB_NOW", "2026-07-10 10:11:12")
        .output()
        .expect("capture into grouped note");
    assert_success(&capture);
    let project_after_capture = fs::read_to_string(&project).unwrap();
    assert_text_order(
        &project_after_capture,
        &[
            "[`⚪ 2 open`](#Alpha#Tasks)",
            "- [ ] #task Captured ready [created_at:: 2026-07-10T10:11] [created::2026-07-10] ^captured",
            "### Next & In Progress",
        ],
    );

    // Capture already settles the note-local badge, so the follow-up
    // reconcile must plan nothing for alpha.md.
    let after_ready_capture = bob_command()
        .args(["task", "reconcile"])
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("rerun after ready capture");
    assert_success(&after_ready_capture);
    let after_ready_json: serde_json::Value =
        serde_json::from_str(stdout(&after_ready_capture).trim())
            .expect("reconcile JSON after ready capture");
    assert!(
        !after_ready_json["applied_files"]
            .as_array()
            .unwrap_or(&Vec::new())
            .iter()
            .any(|path| path == "alpha.md"),
        "reconcile must plan nothing for alpha.md after settled capture:\n{}",
        format_output(&after_ready_capture)
    );
    let project_after_badge_refresh = fs::read_to_string(&project).unwrap();
    assert!(project_after_badge_refresh.contains("[`⚪ 2 open`](#Alpha#Tasks)"));

    let daily_with_captured = fs::read_to_string(&daily).unwrap().replace(
        "  - [[Areas/Home#^working]]\n\n## Tasks",
        "  - [[Areas/Home#^working]]\n  - [[alpha#^captured]]\n\n## Tasks",
    );
    write_file(&daily, &daily_with_captured);
    let promoted_capture = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("promote captured task");
    assert_success(&promoted_capture);
    let project_after_promotion = fs::read_to_string(&project).unwrap();
    assert_text_order(
        &project_after_promotion,
        &[
            "[`⚪ 1 open`](#Alpha#Tasks)",
            "### Next & In Progress",
            "- [*] #task Captured ready [created_at:: 2026-07-10T10:11] [created::2026-07-10] ^captured",
            "- [*] #task Promote from Pomodoro ^promote",
            "- [/] #task Stale work clears ^stale",
        ],
    );
}

#[test]
fn task_status_hooks_reports_grouping_warnings_without_noop_text() {
    let temp = TempDir::new("bob-cli-task-status-hooks-group-warning");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260710.md");
    let area = vault.join("area.md");
    let duplicate_badges = vault.join("badges.md");

    write_file(
        &daily,
        concat!("# Today\n\n", "## Pomodoros\n\n", "- [ ] Current\n"),
    );
    write_file(
        &area,
        concat!(
            "---\n",
            "type: [[area]]\n",
            "---\n",
            "# Area\n\n",
            "###### Tasks\n\n",
            "- [x] #task Cannot have generated child groups ^done\n",
        ),
    );
    let duplicate_badges_original = concat!(
        "---\n",
        "type: [[area]]\n",
        "---\n",
        "# Badges\n\n",
        "## Tasks\n",
        "\n",
        "### Next & In Progress\n",
        "\n",
        "[`⚪ 0 open`](#Badges#Tasks) · [`🔵 1 next/wip`](#Badges#Tasks#Next%20&%20In%20Progress) · [`🔴 0 blocked`](#Badges#Tasks#Blocked) · [`🟢 0 done/canceled`](#Badges#Tasks#Done%20&%20Canceled)\n",
        "\n",
        "- [*] #task Next task ^next\n",
    );
    write_file(&duplicate_badges, duplicate_badges_original);

    let json_output = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("dry-run grouping warning JSON");
    assert_success(&json_output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&json_output).trim())
            .expect("grouping warning JSON");
    assert_eq!(json["grouped_task_sections"], serde_json::json!([]));
    assert_eq!(json["grouping_warnings"].as_array().unwrap().len(), 2);
    assert!(json["grouping_warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning["path"] == "area.md"
            && warning["code"] == "h6_container"));
    assert!(json["grouping_warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning["path"] == "badges.md"
            && warning["code"] == "misplaced_badge_row"));
    assert!(
        stderr(&json_output).contains("H6 heading")
            && stderr(&json_output).contains("status badge row"),
        "expected stderr warning:\n{}",
        format_output(&json_output)
    );
    assert_eq!(
        fs::read_to_string(&duplicate_badges).unwrap(),
        duplicate_badges_original
    );

    let human_output = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("dry-run grouping warning human");
    assert_success(&human_output);
    assert!(
        !stdout(&human_output).contains("already in sync, no changes"),
        "grouping warning should not be reported as a clean no-op:\n{}",
        format_output(&human_output)
    );
    assert!(
        stderr(&human_output).contains("H6 heading")
            && stderr(&human_output).contains("status badge row"),
        "expected human stderr warning:\n{}",
        format_output(&human_output)
    );
}

#[test]
fn task_status_hooks_un_decorates_legacy_groups_holding_only_ready() {
    let temp = TempDir::new("bob-cli-task-status-hooks-undecorate");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260710.md");
    let note = vault.join("proj.md");
    let state = temp.path().join("state");
    let lock = temp.path().join("task-status-hooks.lock");

    write_blocked_tasks_settings(&vault);
    write_file(
        &daily,
        concat!("# Today\n\n", "## Pomodoros\n\n", "- [ ] Current\n"),
    );
    write_file(
        &note,
        concat!(
            "---\n",
            "type: [[project]]\n",
            "---\n",
            "# Proj\n\n",
            "## Tasks\n",
            "[`⚪ 0 open`](#Proj#Tasks) · [`🔵 0 next/wip`](#Proj#Tasks#Next%20&%20In%20Progress) · [`🔴 0 blocked`](#Proj#Tasks#Blocked) · [`🟢 1 done/canceled`](#Proj#Tasks#Done%20&%20Canceled)\n",
            "\n",
            "### Done & Canceled\n",
            "<!-- bob:task-status-group:v1:closed -->\n",
            "\n",
            "- [ ] #task reopened ^ready\n",
        ),
    );

    let dry = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("dry-run undecorate");
    assert_success(&dry);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&dry).trim()).expect("undecorate JSON");
    let sections = json["grouped_task_sections"].as_array().unwrap();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0]["path"], "proj.md");
    assert_eq!(sections[0]["next_and_in_progress"], 0);
    assert_eq!(sections[0]["blocked"], 0);
    assert_eq!(sections[0]["done_and_canceled"], 0);

    let human = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("human dry-run undecorate");
    assert_success(&human);
    assert!(
        !stdout(&human).contains("already in sync"),
        "un-decoration must not report a clean no-op:\n{}",
        format_output(&human)
    );

    let applied = bob_command()
        .args(["task", "reconcile"])
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("apply undecorate");
    assert_success(&applied);
    let written = fs::read_to_string(&note).unwrap();
    assert!(written.contains("## Tasks"));
    assert!(written.contains("- [ ] #task reopened ^ready"));
    assert!(!written.contains("### "));
    assert!(!written.lines().any(|line| line.contains("next/wip")));
    assert!(!written.contains("bob:task-status-group"));
}

#[test]
fn task_status_hooks_uses_latest_previous_daily_for_scoped_in_progress_tasks() {
    let temp = TempDir::new("bob-cli-task-status-hooks-previous-daily");
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    write_file(&config, "relations:\n  linked_from_mentions: false\n");
    let current = vault.join("2026/20260721.md");
    let previous = vault.join("2026/20260710.md");
    let older = vault.join("2026/20260701.md");
    let area = vault.join("Areas/Home.md");
    let project = vault.join("Projects/Alpha.md");
    let ordinary = vault.join("notes.md");
    let tasks = vault.join("Tasks.md");
    let current_before = concat!(
        "# Current\n\n",
        "## Pomodoros\n\n",
        "- [ ] Current work (0900-0930)\n",
        "  - [[Projects/Alpha#^today]]\n",
        "  - [[Tasks#^current-root]]\n",
        "  - ![[Tasks#^done|finished]]\n",
    );
    let previous_before = concat!(
        "# Previous\n\n",
        "## Pomodoros\n\n",
        "- [x] Previous work (0900-0930)\n",
        "  - ![[Areas/Home#^previous|area alias]]\n",
        "  - [[Tasks#^previous-root]]\n",
        "  - [[Projects/Alpha#^historical-ready]]\n",
        "  - ~~[[Projects/Alpha#^retired]]~~\n",
        "  - 🍅 🍅 ![[Tasks#^done|historical bytes stay exact]]\n",
        "\n",
        "- [*] #task Historical daily task stays untouched ^daily-task\n",
    );
    let older_before = concat!(
        "# Older\n\n",
        "## Pomodoros\n\n",
        "- [ ] Old work\n",
        "  - [[Projects/Alpha#^older-only]]\n",
    );
    let area_before = concat!(
        "---\r\n",
        "type: \"[[area]]\"\r\n",
        "---\r\n",
        "- [/] #task Previous direct ^previous\r\n",
        "- [/] #task Previous dependency ^previous-dependency\r\n",
        "- [/] #task Current dependency ^current-dependency\r\n",
        "- [/] #task Stale area task ^stale\r\n",
        "- [/] #task Missing block id\r\n",
    );
    let area_after = concat!(
        "---\r\n",
        "type: \"[[area]]\"\r\n",
        "---\r\n",
        "- [/] #task Previous direct ^previous\r\n",
        "- [/] #task Previous dependency ^previous-dependency\r\n",
        "- [/] #task Current dependency ^current-dependency\r\n",
        "- [/] #task Stale area task ^stale\r\n",
        "- [/] #task Missing block id\r\n",
    );
    let project_before = concat!(
        "---\n",
        "type: [[project]]\n",
        "---\n",
        "- [/] #task Current direct ^today\n",
        "- [/] #task Older daily only ^older-only\n",
        "- [/] #task Retired historical link ^retired\n",
        "- [ ] #task Historical links do not promote ^historical-ready\n",
    );
    let project_after = concat!(
        "---\n",
        "type: [[project]]\n",
        "---\n",
        "- [/] #task Current direct ^today\n",
        "- [/] #task Older daily only ^older-only\n",
        "- [/] #task Retired historical link ^retired\n",
        "- [ ] #task Historical links do not promote ^historical-ready\n",
    );
    let ordinary_before = "- [/] #task Ordinary note stays active ^ordinary\n";
    let tasks_before = concat!(
        "- [ ] #task Current root ^current-root\n",
        "  - ![[Areas/Home#^current-dependency]]\n",
        "- [/] #task Previous root ^previous-root\n",
        "  - ![[Areas/Home#^previous-dependency]]\n",
        "- [x] #task Finished ^done\n",
    );
    write_file(&current, current_before);
    write_file(&previous, previous_before);
    write_file(&older, older_before);
    write_file(&area, area_before);
    write_file(&project, project_before);
    write_file(&ordinary, ordinary_before);
    write_file(&tasks, tasks_before);

    let human_dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &current)
        .output()
        .expect("human dry-run rolling daily reconciliation");
    assert_success(&human_dry_run);
    assert!(!stdout(&human_dry_run).contains("would clear in progress"));
    assert!(stdout(&human_dry_run).contains("previous 2026/20260710.md"));

    let dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &current)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2030-01-01 12:00:00")
        .output()
        .expect("dry-run rolling daily reconciliation");
    assert_success(&dry_run);
    assert_eq!(fs::read_to_string(&current).unwrap(), current_before);
    assert_eq!(fs::read_to_string(&previous).unwrap(), previous_before);
    assert_eq!(fs::read_to_string(&older).unwrap(), older_before);
    assert_eq!(fs::read_to_string(&area).unwrap(), area_before);
    assert_eq!(fs::read_to_string(&project).unwrap(), project_before);
    let json: serde_json::Value = serde_json::from_str(stdout(&dry_run).trim())
        .expect("rolling daily dry-run JSON");
    assert_eq!(json["daily_file"], "2026/20260721.md");
    assert_eq!(json["previous_daily_file"], "2026/20260710.md");
    assert_eq!(json["previous_daily_references"], 4);
    assert_eq!(json["recent_activity_references"], 6);
    assert_eq!(json["marked_next"].as_array().unwrap().len(), 1);
    assert!(json["cleared"].as_array().unwrap().is_empty());
    assert_eq!(json["cleared_in_progress"].as_array().unwrap().len(), 0);

    let applied = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &current)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2030-01-01 12:00:00")
        .output()
        .expect("apply rolling daily reconciliation");
    assert_success(&applied);
    assert!(stdout(&applied).contains("previous 2026/20260710.md"));
    assert_eq!(fs::read_to_string(&previous).unwrap(), previous_before);
    assert_eq!(fs::read_to_string(&older).unwrap(), older_before);
    assert_eq!(fs::read_to_string(&area).unwrap(), area_after);
    assert_eq!(fs::read_to_string(&project).unwrap(), project_after);
    assert_eq!(fs::read_to_string(&ordinary).unwrap(), ordinary_before);
    assert!(fs::read_to_string(&current)
        .unwrap()
        .contains("  - ~~[[Tasks#^done|finished]]~~\n"));
    assert!(fs::read_to_string(&tasks)
        .unwrap()
        .contains("- [*] #task Current root ^current-root\n"));

    let second = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &current)
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("rerun rolling daily reconciliation");
    assert_success(&second);
    assert!(stdout(&second).contains("already in sync, no changes"));

    let sectionless = vault.join("2026/20260720.md");
    let sectionless_before = "# A real daily note with no Pomodoros section\n";
    write_file(&sectionless, sectionless_before);
    let empty_previous = bob_command()
        .args(["task", "reconcile"])
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &current)
        .output()
        .expect("run with sectionless previous daily");
    assert_success(&empty_previous);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&empty_previous).trim())
            .expect("sectionless previous JSON");
    assert_eq!(json["previous_daily_file"], "2026/20260720.md");
    assert_eq!(json["previous_daily_references"], 0);
    assert_eq!(
        fs::read_to_string(&sectionless).unwrap(),
        sectionless_before
    );
    let area_contents = fs::read_to_string(&area).unwrap();
    assert!(area_contents.contains("- [/] #task Previous direct ^previous"));
    assert!(area_contents
        .contains("- [/] #task Previous dependency ^previous-dependency"));
    assert!(area_contents
        .contains("- [/] #task Current dependency ^current-dependency"));
}

#[test]
fn task_status_hooks_propagates_strongest_rank_and_reports_in_progress_promotions(
) {
    let temp = TempDir::new("bob-cli-task-status-hooks-ranked-dependencies");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260714.md");
    let tasks = vault.join("tasks.md");
    let daily_before = concat!(
        "# Daily\n\n",
        "## Pomodoros\n\n",
        "- [ ] Current (0900-0930)\n",
        "  - [[tasks#^root-next]]\n",
        "  - [[tasks#^root-working]]\n",
    );
    let tasks_before = concat!(
        "- [ ] #task Next root [dependsOn:: next-ready, stronger] ^root-next\n",
        "  - ⛓️ **DEPENDS ON:** [[#^next-ready]] • [[#^stronger]]\n",
        "- [ ] #task Next child ^next-ready\n",
        "- [/] #task Stronger intermediate [dependsOn:: stronger-child] ^stronger\n",
        "  - ⛓️ **DEPENDS ON:** [[#^stronger-child]]\n",
        "- [ ] #task Stronger descendant ^stronger-child\n",
        "- [/] #task Working root [dependsOn:: working-ready, working-next, done, cancelled, custom] ^root-working\n",
        "  - ⛓️ **DEPENDS ON:** [[#^working-ready]] • [[#^working-next]] • [[#^done]] • [[#^cancelled]] • [[#^custom]]\n",
        "- [ ] #task Working ready child ^working-ready\n",
        "- [*] #task Working next child ^working-next\n",
        "- [x] #task Done child ^done\n",
        "- [-] #task Cancelled child ^cancelled\n",
        "- [!] #task Custom child ^custom\n",
        "- [*] #task Unreachable next ^orphan\n",
    );
    write_file(&daily, daily_before);
    write_file(&tasks, tasks_before);
    write_blocked_tasks_settings(&vault);

    let dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("dry-run ranked dependency propagation");
    assert_success(&dry_run);
    assert_eq!(fs::read_to_string(&daily).unwrap(), daily_before);
    assert_eq!(fs::read_to_string(&tasks).unwrap(), tasks_before);
    let json: serde_json::Value = serde_json::from_str(stdout(&dry_run).trim())
        .expect("ranked propagation dry-run JSON");
    assert_eq!(json["dependency_references"], 8);
    assert_eq!(json["marked_next"].as_array().unwrap().len(), 1);
    assert_eq!(json["marked_in_progress"].as_array().unwrap().len(), 3);
    assert_eq!(json["marked_blocked"].as_array().unwrap().len(), 3);
    assert!(json["cleared"].as_array().unwrap().is_empty());
    assert!(json["marked_in_progress"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["block_id"] == "stronger-child"
            && item["dependency"] == true));
    assert!(json["marked_in_progress"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["block_id"] == "working-next"
            && item["dependency"] == true));

    let applied = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("apply ranked dependency propagation");
    assert_success(&applied);
    let report = stdout(&applied);
    assert!(
        report.contains("marked in progress")
            && report.contains("[ ] or [*] -> [/]")
            && report.contains(
                "Summary: 1 marked next, 3 marked in progress, 0 cleared"
            ),
        "unexpected ranked propagation report:\n{}",
        format_output(&applied)
    );
    let contents = fs::read_to_string(&tasks).unwrap();
    for expected in [
        "- [?] #task Next root [dependsOn:: tasks__next-ready, tasks__stronger] ^root-next",
        "- [*] #task Next child [id:: tasks__next-ready] ^next-ready",
        "- [?] #task Stronger intermediate [id:: tasks__stronger] [dependsOn:: tasks__stronger-child] ^stronger",
        "- [/] #task Stronger descendant [id:: tasks__stronger-child] ^stronger-child",
        "- [?] #task Working root [dependsOn:: tasks__working-ready, tasks__working-next, tasks__done, tasks__cancelled, tasks__custom] ^root-working",
        "- [/] #task Working ready child [id:: tasks__working-ready] ^working-ready",
        "- [/] #task Working next child [id:: tasks__working-next] ^working-next",
        "- [x] #task Done child [id:: tasks__done] ^done",
        "- [-] #task Cancelled child [id:: tasks__cancelled] ^cancelled",
        "- [!] #task Custom child [id:: tasks__custom] ^custom",
        "- [*] #task Unreachable next ^orphan",
    ] {
        assert!(
            contents.contains(expected),
            "missing {expected}:\n{contents}"
        );
    }

    let second = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("rerun ranked dependency propagation");
    assert_success(&second);
    assert!(stdout(&second).contains("already in sync, no changes"));

    write_file(
        &daily,
        "# Daily\n\n## Pomodoros\n\n- [ ] Current (0900-0930)\n",
    );
    let without_active_path = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("keep unreachable next while preserving in-progress tasks");
    assert_success(&without_active_path);
    let contents = fs::read_to_string(&tasks).unwrap();
    assert!(contents.contains(
        "- [?] #task Next root [dependsOn:: tasks__next-ready, tasks__stronger] ^root-next"
    ));
    assert!(contents.contains(
        "- [*] #task Next child [id:: tasks__next-ready] ^next-ready"
    ));
    assert!(
        contents.contains(
            "- [/] #task Stronger descendant [id:: tasks__stronger-child] ^stronger-child"
        )
    );
    assert!(contents.contains(
        "- [/] #task Working next child [id:: tasks__working-next] ^working-next"
    ));
}

#[test]
fn task_status_hooks_prunes_duplicate_lines_before_dependency_sync() {
    let temp = TempDir::new("bob-cli-task-status-hooks-prune-duplicates");
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    write_file(&config, "relations:\n  linked_from_mentions: false\n");
    let daily = vault.join("2026/20260713.md");
    let tasks = vault.join("tasks.md");
    let daily_before = concat!(
        "# Daily\n\n",
        "## Pomodoros\n\n",
        "- [ ] First owner (0900-0930)\n",
        "  - [[tasks#^alpha]]\n",
        "- [ ] Later owner\n",
        "  - authored [[tasks#^alpha|duplicate]] and ![[tasks#^beta]]\n",
        "    - retained child\n\n",
        "## Tasks\n\n",
        "- [*] #task Daily stale task ^daily-stale\n",
    );
    let tasks_before = concat!(
        "- [ ] #task Alpha ^alpha\n",
        "- [*] #task Beta ^beta\n",
        "  - ![[#^beta-dep]]\n",
        "- [*] #task Beta dependency ^beta-dep\n",
    );
    write_file(&daily, daily_before);
    write_file(&tasks, tasks_before);

    let dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("dry-run duplicate Pomodoro cleanup");
    assert_success(&dry_run);
    assert_eq!(fs::read_to_string(&daily).unwrap(), daily_before);
    assert_eq!(fs::read_to_string(&tasks).unwrap(), tasks_before);
    let json: serde_json::Value = serde_json::from_str(stdout(&dry_run).trim())
        .expect("duplicate cleanup dry-run JSON");
    assert_eq!(json["references"], 2);
    assert_eq!(json["dependency_references"], 0);
    assert_eq!(json["marked_next"].as_array().unwrap().len(), 1);
    assert_eq!(json["cleared"].as_array().unwrap().len(), 1);
    assert_eq!(json["removed_duplicate_lines"].as_array().unwrap().len(), 1);
    assert_eq!(json["removed_duplicate_lines"][0]["line_number"], 8);
    assert_eq!(
        json["removed_duplicate_lines"][0]["duplicate_tasks"][0],
        serde_json::json!({"path": "tasks.md", "block_id": "alpha"})
    );

    let human_dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("human dry-run duplicate Pomodoro cleanup");
    assert_success(&human_dry_run);
    assert!(
        stdout(&human_dry_run)
            .contains("would remove duplicate task-link lines"),
        "unexpected duplicate cleanup dry-run report:\n{}",
        format_output(&human_dry_run)
    );
    assert_eq!(fs::read_to_string(&daily).unwrap(), daily_before);
    assert_eq!(fs::read_to_string(&tasks).unwrap(), tasks_before);

    let applied = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("apply duplicate Pomodoro cleanup");
    assert_success(&applied);
    assert!(
        stdout(&applied).contains("removed duplicate task-link lines")
            && stdout(&applied).contains("1 duplicate-line removals"),
        "unexpected duplicate cleanup report:\n{}",
        format_output(&applied)
    );
    assert_eq!(
        fs::read_to_string(&daily).unwrap(),
        concat!(
            "# Daily\n\n",
            "## Pomodoros\n\n",
            "- [ ] First owner (0900-0930)\n",
            "  - [[tasks#^alpha]]\n",
            "- [ ] Later owner\n",
            "    - retained child\n\n",
            "## Tasks\n\n",
            "- [ ] #task Daily stale task ^daily-stale\n",
        )
    );
    assert_eq!(
        fs::read_to_string(&tasks).unwrap(),
        concat!(
            "- [*] #task Alpha ^alpha\n",
            "- [*] #task Beta ^beta\n",
            "  - ![[#^beta-dep]]\n",
            "- [*] #task Beta dependency ^beta-dep\n",
        )
    );

    let second = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("rerun duplicate Pomodoro cleanup");
    assert_success(&second);
    assert!(
        stdout(&second).contains("already in sync, no changes"),
        "expected duplicate cleanup rerun to be a no-op:\n{}",
        format_output(&second)
    );
}

#[test]
fn task_status_hooks_reports_plan_budget_in_json_and_human() {
    let temp = TempDir::new("bob-cli-task-status-hooks-plan-budget");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260710.md");
    write_file(
        &daily,
        concat!(
            "# Daily\n\n",
            "## Pomodoros\n\n",
            "- [ ] () — GOALS\n",
            "  - [[tasks#^one]]\n",
            "  - [[tasks#^two]]\n",
            "- [ ] () — DECKS\n",
            "  - [[tasks#^three]]\n",
        ),
    );
    write_file(
        &vault.join("tasks.md"),
        concat!(
            "- [ ] #task One ^one\n",
            "- [ ] #task Two ^two\n",
            "- [ ] #task Three ^three\n",
        ),
    );

    let dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("dry-run plan budget JSON");
    assert_success(&dry_run);
    let json: serde_json::Value = serde_json::from_str(stdout(&dry_run).trim())
        .expect("plan budget dry-run JSON");
    assert!(json["plan_budget"].get("themes").is_none());
    assert_eq!(
        json["plan_budget"]["links"],
        serde_json::json!({"count": 3, "cap": 10, "over": false, "off_clock": 0})
    );
    assert_eq!(json["plan_budget"]["today"]["count"], 3);
    assert_eq!(
        json["plan_budget"]["next"],
        serde_json::json!({"count": 0, "cap": 15, "over": false})
    );
    assert_eq!(
        json["plan_budget"]["pending"],
        serde_json::json!({"count": 0, "cap": 10, "over": false})
    );
    assert_eq!(
        json["plan_budget"]["caps"],
        serde_json::json!({
            "max_links": 10,
            "max_next": 15,
            "max_pending": 10,
            "max_ready": 100,
        })
    );
    assert_eq!(
        json["plan_budget"]["today_tasks"]
            .as_array()
            .expect("today_tasks array")
            .len(),
        3
    );
    assert_eq!(
        json["plan_budget"]["today_roots"],
        serde_json::json!([
            {"key": "@unfiled", "label": "unfiled", "hue": null, "tasks": 3}
        ]),
        "the reconcile report carries the same Today roots as bob plan"
    );
    assert_eq!(json["plan_budget"]["status"], "ok");

    let human = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .output()
        .expect("dry-run plan budget human output");
    assert_success(&human);
    assert!(
        stdout(&human)
            .contains("plan 3/10 links · TODAY 3 · PENDING 0/10 · NEXT 0/15"),
        "expected a plan budget stats line:\n{}",
        format_output(&human)
    );
}

#[test]
fn task_status_hooks_nulls_plan_budget_on_invalid_config() {
    let temp = TempDir::new("bob-cli-task-status-hooks-plan-invalid");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260710.md");
    write_file(
        &daily,
        concat!(
            "# Daily\n\n",
            "## Pomodoros\n\n",
            "- [ ] () — GOALS\n",
            "  - [[tasks#^one]]\n",
        ),
    );
    write_file(&vault.join("tasks.md"), "- [ ] #task One ^one\n");
    let config = temp.path().join("config.yml");
    write_file(&config, "plan:\n  max_links: 0\n");

    let dry_run = bob_command()
        .args(["task", "reconcile"])
        .arg("--dry-run")
        .arg("--format")
        .arg("json")
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("dry-run with invalid plan config");
    assert_success(&dry_run);
    let json: serde_json::Value = serde_json::from_str(stdout(&dry_run).trim())
        .expect("invalid-config dry-run JSON");
    assert_eq!(json["ok"], true);
    assert_eq!(json["plan_budget"], serde_json::Value::Null);
    assert!(
        stderr(&dry_run).contains("invalid plan config"),
        "expected a single invalid-config warning:\n{}",
        format_output(&dry_run)
    );
}
