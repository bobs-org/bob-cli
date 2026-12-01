use std::{fs, path::Path};

use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");

fn target_args<'a>(vault: &'a str) -> [&'a str; 5] {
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
