use std::{fs, path::Path};

use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");

fn target_args(vault: &str) -> [&str; 5] {
    ["capture-targets", "--bob-dir", vault, "--format", "json"]
}

fn target_rows(stdout: &[u8]) -> Vec<Value> {
    serde_json::from_slice::<Value>(stdout).expect("capture-targets JSON")
        ["targets"]
        .as_array()
        .expect("target array")
        .clone()
}

#[test]
fn drawer_completion_and_catalog_rows_match_warm_and_bypass() {
    let harness = Harness::new();
    harness.write(
        "tasks.md",
        "- [ ] #task Parent ^parent\n  - **Future Work**\n    - note\n",
    );
    harness.age_file(&harness.vault().join("tasks.md"));
    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let binary = Path::new(BOB_BIN);

    let parse_draft = "note @tasks+parent#";
    let completion_args = [
        "capture-complete",
        "--bob-dir",
        vault,
        "--cursor",
        "19",
        "--format",
        "json",
        "--",
        parse_draft,
    ];
    let cold_completion = harness.run(binary, &completion_args, false);
    assert!(cold_completion.status.success());
    let warm_completion = harness.run(binary, &completion_args, false);
    let bypass_completion = harness.run(binary, &completion_args, true);
    assert_same_output(&cold_completion, &warm_completion);
    assert_same_output(&cold_completion, &bypass_completion);

    let drawers_args = [
        "capture-drawers",
        "--bob-dir",
        vault,
        "--route",
        "tasks",
        "--block-id",
        "parent",
        "--format",
        "json",
    ];
    let cold_drawers = harness.run(binary, &drawers_args, false);
    assert!(cold_drawers.status.success());
    let warm_drawers = harness.run(binary, &drawers_args, false);
    let bypass_drawers = harness.run(binary, &drawers_args, true);
    assert_same_output(&cold_drawers, &warm_drawers);
    assert_same_output(&cold_drawers, &bypass_drawers);
}

#[test]
fn capture_targets_reuses_snapshot_facts_and_rejects_another_binary_cache() {
    let harness = Harness::new();
    harness.write("dev.md", "---\ntype: [[area]]\n---\n# Dev\n");
    harness.write(
        "project.md",
        "---\ntype: [[project]]\nstatus: waiting\nproject_name_aliases: [\"project-alias\"]\n---\n# Project\n",
    );
    harness.write(
        "dev_tools.md",
        "---\nparent: \"[[dev]]\"\ntype: [[notebook]]\nsummary: Tools.\n---\n# Developer tools\n",
    );
    harness.write(
        "eat.md",
        "---\nparent: \"[[dev]]\"\ntype: [[album]]\nrecord: {noun: restaurant, label: Restaurant}\n---\n# Restaurants\n",
    );
    harness.write(
        "eat/ninja_sushi.md",
        "---\ntype: [[record]]\ntitle: Ninja Sushi\n---\n",
    );
    for path in [
        "dev.md",
        "project.md",
        "dev_tools.md",
        "eat.md",
        "eat/ninja_sushi.md",
    ] {
        harness.age_file(&harness.vault().join(path));
    }

    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let args = target_args(vault);
    let binary = Path::new(BOB_BIN);
    let cold = harness.run(binary, &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let cache = harness.cache_file("snapshot-facts");
    assert!(cache.exists(), "capture-targets uses snapshot-facts");
    let first_cache = fs::read(&cache).expect("read cold snapshot cache");

    let targets = target_rows(&cold.stdout);
    let project = targets
        .iter()
        .find(|target| target["route"] == "project")
        .expect("active project target");
    assert_eq!(project["status"], "waiting");
    assert_eq!(
        project["project_name_aliases"],
        serde_json::json!(["project-alias"])
    );
    let notebook = targets
        .iter()
        .find(|target| target["route"] == "dev_tools")
        .expect("notebook target");
    assert_eq!(notebook["owner"], "dev");
    assert_eq!(
        notebook["breadcrumb"],
        serde_json::json!(["dev", "Developer tools"])
    );
    let record = targets
        .iter()
        .find(|target| target["route"] == "eat/")
        .expect("record target");
    assert_eq!(record["count"], 1);

    let warm = harness.run(binary, &args, false);
    assert!(warm.status.success());
    assert_same_output(&cold, &warm);
    assert_eq!(fs::read(&cache).unwrap(), first_cache);

    let bypass = harness.run(binary, &args, true);
    assert!(bypass.status.success());
    assert_same_output(&cold, &bypass);
    assert_eq!(fs::read(&cache).unwrap(), first_cache);

    // Poison a cached capture fact. The current binary must use that fact;
    // the copied executable must reject it through the build-identity guard.
    harness.poison_fact(
        &cache,
        "project.md",
        0,
        "project_name_aliases.0",
        "poison-alias",
    );
    let poisoned = harness.run(binary, &args, false);
    assert!(poisoned.status.success());
    let poisoned_project = target_rows(&poisoned.stdout)
        .into_iter()
        .find(|target| target["route"] == "project")
        .expect("project target after poisoning");
    assert_eq!(
        poisoned_project["project_name_aliases"],
        serde_json::json!(["poison-alias"])
    );

    let copied = harness.copy_binary(binary, "bob-capture-copy");
    let rebuilt = harness.run(&copied, &args, false);
    assert!(
        rebuilt.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    assert_same_output(&cold, &rebuilt);
    let envelope = harness.read_envelope(&cache);
    assert_eq!(
        envelope["build"]["executable"],
        copied.to_string_lossy().as_ref()
    );
}

#[test]
fn capture_targets_rebuilds_notebook_and_album_results_after_source_edits() {
    let harness = Harness::new();
    harness.write("dev.md", "---\ntype: [[area]]\n---\n# Dev\n");
    harness.write("work.md", "---\ntype: [[area]]\n---\n# Work\n");
    harness.write(
        "dev_tools.md",
        "---\nparent: \"[[dev]]\"\ntype: [[notebook]]\nsummary: Tools.\n---\n# Developer tools\n",
    );
    harness.write(
        "eat.md",
        "---\nparent: \"[[dev]]\"\ntype: [[album]]\nrecord: {noun: restaurant, label: Restaurant}\n---\n# Restaurants\n",
    );
    harness.write(
        "eat/ninja_sushi.md",
        "---\ntype: [[record]]\ntitle: Ninja Sushi\n---\n",
    );
    for path in [
        "dev.md",
        "work.md",
        "dev_tools.md",
        "eat.md",
        "eat/ninja_sushi.md",
    ] {
        harness.age_file(&harness.vault().join(path));
    }

    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let args = target_args(vault);
    let binary = Path::new(BOB_BIN);
    let cold = harness.run(binary, &args, false);
    assert!(cold.status.success());
    let notebook = target_rows(&cold.stdout)
        .into_iter()
        .find(|target| target["route"] == "dev_tools")
        .expect("initial notebook target");
    assert_eq!(notebook["owner"], "dev");

    // Only the album declaration and notebook's parent change. The record
    // note and notebook note stay untouched, so the aggregate must be rebuilt
    // from the changed source facts and current parent links.
    harness.write(
        "eat.md",
        "---\nparent: \"[[work]]\"\ntype: [[album]]\nrecord: {noun: meal, label: Meal}\n---\n# Meals\n",
    );
    harness.write(
        "dev_tools.md",
        "---\nparent: \"[[work]]\"\ntype: [[notebook]]\nsummary: Tools.\n---\n# Developer tools\n",
    );
    let changed = harness.run(binary, &args, false);
    assert!(
        changed.status.success(),
        "{}",
        String::from_utf8_lossy(&changed.stderr)
    );
    let rows = target_rows(&changed.stdout);
    let notebook = rows
        .iter()
        .find(|target| target["route"] == "dev_tools")
        .expect("notebook target after parent edit");
    assert_eq!(notebook["owner"], "work");
    assert_eq!(
        notebook["breadcrumb"],
        serde_json::json!(["work", "Developer tools"])
    );
    let record = rows
        .iter()
        .find(|target| target["route"] == "eat/")
        .expect("album-only record change refreshes the eat route");
    assert_eq!(record["type"], "meal");
    assert_eq!(record["label"], "Meal");
    assert_eq!(record["count"], 1);

    fs::remove_file(harness.vault().join("dev.md")).expect("delete old route");
    harness.write("new_area.md", "---\ntype: [[area]]\n---\n# New area\n");
    let renamed = harness.run(binary, &args, false);
    assert!(renamed.status.success());
    let rows = target_rows(&renamed.stdout);
    assert!(!rows.iter().any(|target| target["route"] == "dev"));
    assert!(rows.iter().any(|target| target["route"] == "new_area"));
}

#[test]
fn route_completion_and_related_capture_match_warm_and_bypass_outputs() {
    let harness = Harness::new();
    harness.write(
        "dev.md",
        "---\ntype: [[area]]\n---\n# Dev\n\n- [ ] #task Install UPS battery ^ups\n",
    );
    harness.write(
        "dev_tools.md",
        "---\nparent: \"[[dev]]\"\ntype: [[notebook]]\n---\n# Developer tools\n",
    );
    for path in ["dev.md", "dev_tools.md"] {
        harness.age_file(&harness.vault().join(path));
    }
    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let binary = Path::new(BOB_BIN);

    let completion_args = [
        "capture-complete",
        "--bob-dir",
        vault,
        "--cursor",
        "1",
        "--format",
        "json",
        "--",
        "@",
    ];
    let cold_completion = harness.run(binary, &completion_args, false);
    assert!(
        cold_completion.status.success(),
        "{}",
        String::from_utf8_lossy(&cold_completion.stderr)
    );
    let warm_completion = harness.run(binary, &completion_args, false);
    assert!(warm_completion.status.success());
    assert_same_output(&cold_completion, &warm_completion);
    let bypass_completion = harness.run(binary, &completion_args, true);
    assert!(bypass_completion.status.success());
    assert_same_output(&cold_completion, &bypass_completion);

    let related_args = [
        "capture-related",
        "--bob-dir",
        vault,
        "--format",
        "json",
        "--",
        "Install new UPS battery @dev",
    ];
    let cold_related = harness.run(binary, &related_args, false);
    assert!(
        cold_related.status.success(),
        "{}",
        String::from_utf8_lossy(&cold_related.stderr)
    );
    let warm_related = harness.run(binary, &related_args, false);
    assert!(warm_related.status.success());
    assert_same_output(&cold_related, &warm_related);
    let bypass_related = harness.run(binary, &related_args, true);
    assert!(bypass_related.status.success());
    assert_same_output(&cold_related, &bypass_related);
}

const TASK_SETTINGS: &str = r##"{
  "globalFilter": "#task",
  "statusSettings": {
    "coreStatuses": [
      {"symbol":" ","name":"Todo","type":"TODO"},
      {"symbol":"x","name":"Done","type":"DONE"},
      {"symbol":"-","name":"Canceled","type":"CANCELLED"}
    ],
    "customStatuses": []
  }
}"##;

/// The link lanes (`+`, `:`, `\`, `@`, `[[`) stay byte-identical across
/// cold, warm, and bypass runs while record, notebook, and `done/` notes
/// carry tasks the lean scans must ignore.
#[test]
fn link_lanes_match_warm_and_bypass_outputs() {
    let harness = Harness::new();
    write_task_settings(&harness);
    harness.write(
        "dev.md",
        "---\ntype: [[area]]\n---\n# Dev\n\n- [ ] #task Install UPS battery ^ups\n",
    );
    harness.write(
        "ship.md",
        "---\ntype: [[project]]\nstatus: wip\n---\n# Ship\n\n- [ ] #task Label the rack shelves ^rack\n",
    );
    harness.write(
        "eat.md",
        "---\ntype: [[album]]\nrecord: {noun: meal, label: Meal}\n---\n# Meals\n",
    );
    harness.write(
        "eat/meal.md",
        "---\ntype: [[record]]\n---\n- [ ] #task Secret record job ^rec-1\n",
    );
    harness.write(
        "dev_tools.md",
        "---\nparent: \"[[dev]]\"\ntype: [[notebook]]\n---\n# Developer tools\n\n- [ ] #task Notebook job ^nb-1\n",
    );
    harness.write("done/old.md", "- [ ] #task Archived job ^done-1\n");
    age_all(
        &harness,
        &[
            "dev.md",
            "ship.md",
            "eat.md",
            "eat/meal.md",
            "dev_tools.md",
            "done/old.md",
        ],
    );
    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let binary = Path::new(BOB_BIN);

    // (draft, cursor): `+` parent, `:` link, `\` goto, `@` route, `[[` note.
    for (draft, cursor) in
        [("+", "1"), (":", "1"), ("\\", "1"), ("@", "1"), ("[[", "2")]
    {
        let args = [
            "capture-complete",
            "--bob-dir",
            vault,
            "--cursor",
            cursor,
            "--format",
            "json",
            "--",
            draft,
        ];
        let cold = harness.run(binary, &args, false);
        assert!(
            cold.status.success(),
            "{draft}: {}",
            String::from_utf8_lossy(&cold.stderr)
        );
        let stdout = String::from_utf8_lossy(&cold.stdout);
        assert!(
            !stdout.contains("Secret record job"),
            "{draft} must not list record tasks: {stdout}"
        );
        assert!(
            !stdout.contains("Archived job"),
            "{draft} must not list done/ tasks: {stdout}"
        );
        let warm = harness.run(binary, &args, false);
        assert!(warm.status.success());
        assert_same_output(&cold, &warm);
        let bypass = harness.run(binary, &args, true);
        assert!(bypass.status.success());
        assert_same_output(&cold, &bypass);
    }

    // The `[[` lane persists its own namespace; the task lanes reuse the
    // shared snapshot facts.
    assert!(
        harness.cache_file("wikilink-facts").exists(),
        "[[ completion persists wikilink-facts"
    );
    assert!(
        harness.cache_file("snapshot-facts").exists(),
        "task lanes persist snapshot-facts"
    );
}

/// `capture-parse` and the row prompt ask which IDs a note uses on every
/// keystroke, so an unchanged note answers from warm facts.
#[test]
fn row_id_lanes_match_warm_and_bypass_outputs() {
    let harness = Harness::new();
    write_task_settings(&harness);
    let note = "- [ ] #task Install UPS battery ^ups\n  - Morgan asked ^why\n";
    harness.write("dev.md", note);
    age_all(&harness, &["dev.md"]);
    let vault = harness
        .vault()
        .to_str()
        .expect("UTF-8 vault path")
        .to_owned();

    let clash = "Label the shelves @dev^label\n- one ^Why";
    let parse_args = ["capture-parse", "--format", "json", "--", clash];
    let prompt = "Label the shelves @dev^label\n- one ^";
    let cursor = prompt.len().to_string();
    let prompt_args = [
        "capture-complete",
        "--bob-dir",
        &vault,
        "--cursor",
        &cursor,
        "--format",
        "json",
        "--",
        prompt,
    ];
    let parse = || -> Value {
        let run = |bypass| {
            harness
                .command(Path::new(BOB_BIN), &parse_args, bypass)
                .env("BOB_DIR", &vault)
                .output()
                .expect("run capture-parse")
        };
        let (warm, bypass) = (run(false), run(true));
        assert_same_output(&warm, &bypass);
        serde_json::from_slice(&warm.stdout).expect("capture-parse JSON")
    };
    let used = || -> Value {
        let warm = warm_matches_bypass(&harness, &prompt_args, None);
        let json: Value = serde_json::from_slice(&warm.stdout).expect("JSON");
        json["block_id"]["used"].clone()
    };
    for _ in 0..2 {
        assert_eq!(parse()["diagnostics"][0]["code"], "block_id_in_use");
        assert_eq!(used()[1]["id"], "why");
    }
    assert!(
        harness.cache_file("note-block-ids").exists(),
        "the IDs of a note persist"
    );

    harness.write("dev.md", note.replace("^why", "^reason"));
    age_all(&harness, &["dev.md"]);
    assert_eq!(parse()["diagnostics"], serde_json::json!([]));
    assert_eq!(used()[1]["id"], "reason");
}

fn write_task_settings(harness: &Harness) {
    let settings = harness.write(
        ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        TASK_SETTINGS,
    );
    harness.age_file(&settings);
}

fn age_all(harness: &Harness, paths: &[&str]) {
    for path in paths {
        harness.age_file(&harness.vault().join(path));
    }
}

/// Warm and bypass runs of one invocation must agree byte for byte.
fn warm_matches_bypass(
    harness: &Harness,
    args: &[&str],
    now: Option<&str>,
) -> std::process::Output {
    let binary = Path::new(BOB_BIN);
    let run = |bypass: bool| {
        let mut command = harness.command(binary, args, bypass);
        if let Some(now) = now {
            command.env("BOB_NOW", now);
        }
        command.output().expect("run capture consumer")
    };
    let warm = run(false);
    let bypass = run(true);
    assert_same_output(&warm, &bypass);
    warm
}

fn related_titles(stdout: &[u8]) -> Vec<(String, String)> {
    let value: Value =
        serde_json::from_slice(stdout).expect("capture-related JSON");
    value["items"]
        .as_array()
        .expect("related items")
        .iter()
        .flat_map(|item| {
            item["matches"]
                .as_array()
                .expect("related matches")
                .iter()
                .map(|row| {
                    (
                        row["title"].as_str().unwrap_or_default().to_string(),
                        row["band"].as_str().unwrap_or_default().to_string(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn capture_targets_alias_conflicts_follow_current_aggregate_on_warm_input() {
    let harness = Harness::new();
    harness.write("dev.md", "---\ntype: [[area]]\n---\n# Dev\n");
    harness.write(
        "ship.md",
        "---\ntype: [[project]]\nstatus: wip\nproject_name_aliases: [\"shipit\"]\n---\n# Ship\n",
    );
    harness.write(
        "tools.md",
        "---\ntype: [[project]]\nstatus: wip\nproject_name_aliases: [\"kit\"]\n---\n# Tools\n",
    );
    age_all(&harness, &["dev.md", "ship.md", "tools.md"]);
    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let args = [
        "capture-targets",
        "--bob-dir",
        vault,
        "--format",
        "json",
        "--verbose",
    ];

    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());
    assert!(cold.stderr.is_empty(), "no alias conflicts yet");
    let cache = harness.cache_file("snapshot-facts");
    let warm_bytes = fs::read(&cache).expect("snapshot cache after cold run");

    // Only tools.md changes. ship.md and dev.md stay cached, yet the
    // conflict and shadowing warnings come from the current aggregate.
    harness.write(
        "tools.md",
        "---\ntype: [[project]]\nstatus: wip\nproject_name_aliases: [\"shipit\", \"dev\"]\n---\n# Tools\n",
    );
    harness.age_file(&harness.vault().join("tools.md"));
    let changed = warm_matches_bypass(&harness, &args, None);
    assert!(changed.status.success());
    let stderr = String::from_utf8_lossy(&changed.stderr);
    assert!(
        stderr.contains(
            "project_name_aliases 'shipit' is claimed by more than one note (ship.md, tools.md)"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains(
            "tools.md: project_name_aliases 'dev' is shadowed by the dev stem"
        ),
        "{stderr}"
    );
    assert_ne!(
        fs::read(&cache).expect("snapshot cache after edit"),
        warm_bytes,
        "the edited note's facts are refreshed"
    );

    // Removing the conflicting alias clears both warnings again.
    harness.write(
        "tools.md",
        "---\ntype: [[project]]\nstatus: wip\nproject_name_aliases: [\"kit\"]\n---\n# Tools\n",
    );
    harness.age_file(&harness.vault().join("tools.md"));
    let cleared = warm_matches_bypass(&harness, &args, None);
    assert!(cleared.status.success());
    assert!(cleared.stderr.is_empty(), "{:?}", cleared.stderr);
}

#[test]
fn capture_targets_partial_registry_on_warm_input_hides_record_targets() {
    let harness = Harness::new();
    harness.write("cash.md", "---\ntype: [[area]]\n---\n# Cash\n");
    harness.write(
        "eat.md",
        "---\ntype: [[album]]\nparent: \"[[cash]]\"\nrecord: {noun: restaurant, label: Restaurant}\n---\n# Eat\n",
    );
    harness.write(
        "eat/ninja.md",
        "---\ntype: [[record]]\nparent: \"[[eat]]\"\n---\n",
    );
    let locked = harness.write("locked.md", "---\ntype: [[area]]\n---\n");
    age_all(
        &harness,
        &["cash.md", "eat.md", "eat/ninja.md", "locked.md"],
    );
    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let args = ["capture-targets", "--bob-dir", vault];

    // Warm every file's facts, including the note that later turns
    // unreadable, so the warm run cannot rely on a cache miss.
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());
    let cold_stdout = String::from_utf8_lossy(&cold.stdout);
    assert!(cold_stdout.contains("eat/"), "{cold_stdout}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))
            .expect("remove read permission");
    }
    if fs::read(&locked).is_ok() {
        // Privileges that ignore file permissions cannot produce a partial
        // registry walk, so the drop-all policy cannot fire.
        return;
    }
    let partial = warm_matches_bypass(&harness, &args, None);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o644))
            .expect("restore read permission");
    }
    assert_eq!(partial.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&partial.stdout);
    let stderr = String::from_utf8_lossy(&partial.stderr);
    assert!(stderr.contains("locked.md"), "{stderr}");
    assert!(!stdout.contains("eat/"), "records stay hidden: {stdout}");
    assert!(stdout.contains("cash"), "task routes remain: {stdout}");

    // Restored access makes the registry complete again.
    let restored = warm_matches_bypass(&harness, &args, None);
    assert!(restored.status.success());
    assert_same_output(&cold, &restored);
}

#[test]
fn related_capture_task_only_edit_on_warm_input_matches_bypass() {
    let harness = Harness::new();
    write_task_settings(&harness);
    harness.write(
        "dev.md",
        "---\ntype: [[area]]\n---\n# Dev\n\n- [ ] #task Install UPS battery ^ups\n",
    );
    harness.write(
        "ship.md",
        "---\ntype: [[project]]\nstatus: wip\n---\n# Ship\n\n- [ ] #task Label the rack shelves ^rack\n",
    );
    age_all(&harness, &["dev.md", "ship.md"]);
    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let args = [
        "capture-related",
        "--bob-dir",
        vault,
        "--format",
        "json",
        "--",
        "Replace server rack fans @dev",
    ];
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());
    assert!(
        !related_titles(&cold.stdout)
            .iter()
            .any(|(title, _)| title.contains("rack fans")),
        "{:?}",
        related_titles(&cold.stdout)
    );

    // Edit only the project's task line; the route catalog is unchanged.
    harness.write(
        "ship.md",
        "---\ntype: [[project]]\nstatus: wip\n---\n# Ship\n\n- [ ] #task Replace server rack fans ^rack\n",
    );
    harness.age_file(&harness.vault().join("ship.md"));
    let edited = warm_matches_bypass(&harness, &args, None);
    assert!(edited.status.success());
    let titles = related_titles(&edited.stdout);
    assert!(
        titles
            .iter()
            .any(|(title, _)| title == "Replace server rack fans"),
        "{titles:?}"
    );
}

#[test]
fn related_capture_clock_change_on_warm_input_matches_bypass() {
    let harness = Harness::new();
    write_task_settings(&harness);
    harness.write(
        "dev.md",
        "---\ntype: [[area]]\n---\n# Dev\n\n- [ ] #task Install UPS battery ^ups\n- [x] #task File passport renewal forms [completion:: 2026-07-05] ^passport\n",
    );
    age_all(&harness, &["dev.md"]);
    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let args = [
        "capture-related",
        "--bob-dir",
        vault,
        "--format",
        "json",
        "--",
        "File passport renewal forms @dev",
    ];

    let inside = warm_matches_bypass(&harness, &args, None);
    assert!(inside.status.success());
    assert_eq!(
        related_titles(&inside.stdout),
        [(
            "File passport renewal forms".to_string(),
            "closed_duplicate".to_string()
        )]
    );
    let cache = harness.cache_file("snapshot-facts");
    let warm_bytes = fs::read(&cache).expect("warm snapshot cache");

    // Same cached facts, later clock: the closed window is judged at load.
    let later =
        warm_matches_bypass(&harness, &args, Some("2026-08-20 12:00:00"));
    assert!(later.status.success());
    assert!(
        related_titles(&later.stdout).is_empty(),
        "{:?}",
        related_titles(&later.stdout)
    );
    assert_eq!(fs::read(&cache).unwrap(), warm_bytes);
}

#[test]
fn pomodoro_agenda_ledger_only_edit_stays_current_with_warm_caches() {
    let harness = Harness::new();
    write_task_settings(&harness);
    harness.write(
        "dev.md",
        "---\ntype: [[area]]\n---\n# Dev\n\n- [ ] #task Install UPS battery ^ups\n- [ ] #task Label the rack shelves ^rack\n",
    );
    let day_file = harness.write(
        "2026/20260710.md",
        "# Day\n## Pomodoros\n- [ ] () — DEV\n\t- [[dev#^ups]]\n",
    );
    age_all(&harness, &["dev.md", "2026/20260710.md"]);
    let vault = harness.vault().to_str().expect("UTF-8 vault path");
    let day = day_file.to_str().expect("UTF-8 day file");

    // Warm the shared snapshot namespace through a cached capture reader.
    let targets = harness.run(
        Path::new(BOB_BIN),
        &["capture-targets", "--bob-dir", vault, "--format", "json"],
        false,
    );
    assert!(targets.status.success());
    assert!(harness.cache_file("snapshot-facts").exists());

    let agenda = |harness: &Harness| {
        let binary = Path::new(BOB_BIN);
        let args = ["capture-pomodoros", "-b", vault, "-t", "-f", "json"];
        let run = |bypass: bool| {
            harness
                .command(binary, &args, bypass)
                .env("BOB_DAY_FILE", day)
                .env("TZ", "UTC")
                .output()
                .expect("run capture-pomodoros --tasks")
        };
        let warm = run(false);
        let bypass = run(true);
        assert_same_output(&warm, &bypass);
        assert!(
            warm.status.success(),
            "{}",
            String::from_utf8_lossy(&warm.stderr)
        );
        String::from_utf8(warm.stdout).expect("UTF-8 agenda JSON")
    };
    let before = agenda(&harness);
    assert!(before.contains("Install UPS battery"), "{before}");
    assert!(!before.contains("Label the rack shelves"), "{before}");

    // Only today's ledger changes; the task note stays untouched.
    harness.write(
        "2026/20260710.md",
        "# Day\n## Pomodoros\n- [ ] () — DEV\n\t- [[dev#^rack]]\n",
    );
    let after = agenda(&harness);
    assert!(after.contains("Label the rack shelves"), "{after}");
    assert!(!after.contains("Install UPS battery"), "{after}");
}
