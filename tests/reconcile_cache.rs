use std::{fs, path::Path};

use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");

fn write_settings(harness: &Harness) {
    harness.write(
        ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        concat!(
            "{\n",
            "  \"globalFilter\": \"#task\",\n",
            "  \"taskFormat\": \"dataview\",\n",
            "  \"statusSettings\": {\n",
            "    \"coreStatuses\": [\n",
            "      {\"symbol\":\" \",\"name\":\"Todo\",\"nextStatusSymbol\":\"x\",\"availableAsCommand\":true,\"type\":\"TODO\"},\n",
            "      {\"symbol\":\"x\",\"name\":\"Done\",\"nextStatusSymbol\":\" \",\"availableAsCommand\":true,\"type\":\"DONE\"}\n",
            "    ],\n",
            "    \"customStatuses\": [\n",
            "      {\"symbol\":\"/\",\"name\":\"In Progress\",\"nextStatusSymbol\":\"x\",\"availableAsCommand\":true,\"type\":\"IN_PROGRESS\"},\n",
            "      {\"symbol\":\"*\",\"name\":\"Next\",\"nextStatusSymbol\":\"x\",\"availableAsCommand\":true,\"type\":\"ON_HOLD\"},\n",
            "      {\"symbol\":\"?\",\"name\":\"Blocked\",\"nextStatusSymbol\":\" \",\"availableAsCommand\":true,\"type\":\"ON_HOLD\"},\n",
            "      {\"symbol\":\"-\",\"name\":\"Canceled\",\"nextStatusSymbol\":\" \",\"availableAsCommand\":true,\"type\":\"CANCELLED\"}\n",
            "    ]\n",
            "  }\n",
            "}\n",
        ),
    );
}

fn write_daily(harness: &Harness) {
    harness.write(
        "2026/20260710.md",
        "## Pomodoros\n\n- [ ] Current (0900-0930)\n  - [[tasks#^work]]\n",
    );
}

fn write_tasks(harness: &Harness) {
    harness.write("tasks.md", "- [ ] #task Work ^work\n");
}

fn age_all(harness: &Harness, names: &[&str]) {
    for name in names {
        harness.age_file(&harness.vault().join(name));
    }
}

fn vault_str(harness: &Harness) -> &str {
    harness.vault().to_str().expect("UTF-8 test vault path")
}

fn reconcile_args<'a>(vault: &'a str) -> [&'a str; 7] {
    [
        "task",
        "reconcile",
        "--dry-run",
        "--bob-dir",
        vault,
        "--format",
        "json",
    ]
}

fn marked_next_descriptions(stdout: &[u8]) -> Vec<String> {
    let value: Value = serde_json::from_slice(stdout).expect("reconcile JSON");
    value["marked_next"]
        .as_array()
        .expect("marked_next array")
        .iter()
        .filter_map(|item| item["description"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn warm_cache_is_used_and_bypass_preserves_cache_bytes() {
    let harness = Harness::new();
    write_settings(&harness);
    write_daily(&harness);
    write_tasks(&harness);
    age_all(
        &harness,
        &[
            "2026/20260710.md",
            "tasks.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );

    let vault = vault_str(&harness);
    let args = reconcile_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    assert_eq!(marked_next_descriptions(&cold.stdout), vec!["Work"]);

    let cache = harness.cache_file("reconcile-facts");
    assert!(cache.exists(), "reconcile-facts cache was written");
    let before_cold_bytes = fs::read(&cache).expect("cold cache bytes");
    // A settled warm run must not rewrite the envelope.
    let warm_settled = harness.run(Path::new(BOB_BIN), &args, false);
    assert_same_output(&cold, &warm_settled);
    assert_eq!(
        fs::read(&cache).expect("settled cache bytes"),
        before_cold_bytes,
        "unchanged warm run must not rewrite the envelope"
    );

    harness.poison_fact(
        &cache,
        "tasks.md",
        0,
        "tasks.0.description",
        "POISONED",
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    assert_eq!(
        marked_next_descriptions(&warm.stdout),
        vec!["POISONED"],
        "warm run must reuse cached task facts"
    );

    let before_bypass = fs::read(&cache).expect("poisoned cache bytes");
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert!(
        bypass.status.success(),
        "{}",
        String::from_utf8_lossy(&bypass.stderr)
    );
    assert_same_output(&cold, &bypass);
    assert_eq!(fs::read(cache).unwrap(), before_bypass);
}

#[test]
fn copied_binary_rejects_facts_from_the_original_build() {
    let harness = Harness::new();
    write_settings(&harness);
    write_daily(&harness);
    write_tasks(&harness);
    age_all(
        &harness,
        &[
            "2026/20260710.md",
            "tasks.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );

    let vault = vault_str(&harness);
    let args = reconcile_args(vault);
    let first = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(first.status.success());

    let cache = harness.cache_file("reconcile-facts");
    let first_build =
        harness.read_envelope(&cache)["build"]["executable"].clone();
    harness.poison_fact(
        &cache,
        "tasks.md",
        0,
        "tasks.0.description",
        "POISONED",
    );

    let copied_binary = harness.copy_binary(Path::new(BOB_BIN), "bob-copy");
    let rebuilt = harness.run(&copied_binary, &args, false);
    assert!(
        rebuilt.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    assert_same_output(&first, &rebuilt);

    let rebuilt_envelope = harness.read_envelope(&cache);
    assert_ne!(rebuilt_envelope["build"]["executable"], first_build);
    assert_eq!(
        rebuilt_envelope["build"]["executable"],
        serde_json::Value::String(copied_binary.to_string_lossy().into_owned())
    );
    assert!(
        !rebuilt_envelope.to_string().contains("POISONED"),
        "copied binary rebuilt instead of reusing poisoned facts"
    );
}

#[test]
fn edited_note_reparses_from_captured_bytes() {
    let harness = Harness::new();
    write_settings(&harness);
    write_daily(&harness);
    write_tasks(&harness);
    age_all(
        &harness,
        &[
            "2026/20260710.md",
            "tasks.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );

    let vault = vault_str(&harness);
    let args = reconcile_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());

    harness.write("tasks.md", "- [ ] #task Edited ^work\n");
    harness.age_file(&harness.vault().join("tasks.md"));
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    assert_eq!(
        marked_next_descriptions(&warm.stdout),
        vec!["Edited"],
        "edited note must reparse from its new captured bytes"
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn unrelated_edit_reuses_unchanged_facts() {
    let harness = Harness::new();
    write_settings(&harness);
    write_daily(&harness);
    write_tasks(&harness);
    harness.write("other.md", "- [ ] #task Other\n");
    age_all(
        &harness,
        &[
            "2026/20260710.md",
            "tasks.md",
            "other.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );

    let vault = vault_str(&harness);
    let args = reconcile_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());
    assert_eq!(marked_next_descriptions(&cold.stdout), vec!["Work"]);

    // Poison the untouched note, then change only the other file: warm
    // output must keep the poisoned fact while reflecting the edit.
    let cache = harness.cache_file("reconcile-facts");
    harness.poison_fact(
        &cache,
        "tasks.md",
        0,
        "tasks.0.description",
        "POISONED",
    );
    harness.write("other.md", "- [ ] #task Changed\n");
    harness.age_file(&harness.vault().join("other.md"));
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    assert_eq!(
        marked_next_descriptions(&warm.stdout),
        vec!["POISONED"],
        "untouched cached facts must survive an unrelated edit"
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_eq!(
        marked_next_descriptions(&bypass.stdout),
        vec!["Work"],
        "bypass must reflect the unrelated edit without the poison"
    );
}

#[test]
fn settings_change_invalidates_cached_facts() {
    let harness = Harness::new();
    write_settings(&harness);
    write_daily(&harness);
    write_tasks(&harness);
    age_all(
        &harness,
        &[
            "2026/20260710.md",
            "tasks.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );

    let vault = vault_str(&harness);
    let args = reconcile_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(cold.status.success());

    let cache = harness.cache_file("reconcile-facts");
    harness.poison_fact(
        &cache,
        "tasks.md",
        0,
        "tasks.0.description",
        "POISONED",
    );
    // Any settings byte change (even whitespace) alters the fingerprint.
    let settings_path = harness
        .vault()
        .join(".obsidian/plugins/obsidian-tasks-plugin/data.json");
    let mut settings = fs::read_to_string(&settings_path).expect("settings");
    settings.push('\n');
    fs::write(&settings_path, settings).expect("rewrite settings");
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    assert_same_output(&cold, &warm);
    assert!(
        !harness
            .read_envelope(&cache)
            .to_string()
            .contains("POISONED"),
        "settings change must rebuild instead of reusing poisoned facts"
    );
}

#[test]
fn two_vaults_stay_isolated() {
    let first = Harness::new();
    let second = Harness::new();
    for harness in [&first, &second] {
        write_settings(harness);
        write_daily(harness);
        write_tasks(harness);
    }
    age_all(
        &first,
        &[
            "2026/20260710.md",
            "tasks.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );
    age_all(
        &second,
        &[
            "2026/20260710.md",
            "tasks.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );

    let first_args = reconcile_args(vault_str(&first));
    let second_args = reconcile_args(vault_str(&second));
    let first_out = first.run(Path::new(BOB_BIN), &first_args, false);
    let second_out = second.run(Path::new(BOB_BIN), &second_args, false);
    assert!(first_out.status.success());
    assert!(second_out.status.success());
    let first_cache = first.cache_file("reconcile-facts");
    let second_cache = second.cache_file("reconcile-facts");
    assert_ne!(first_cache, second_cache);
    first.poison_fact(
        &first_cache,
        "tasks.md",
        0,
        "tasks.0.description",
        "POISONED",
    );
    let first_warm = first.run(Path::new(BOB_BIN), &first_args, false);
    let second_warm = second.run(Path::new(BOB_BIN), &second_args, false);
    assert_eq!(
        marked_next_descriptions(&first_warm.stdout),
        vec!["POISONED"]
    );
    assert_eq!(marked_next_descriptions(&second_warm.stdout), vec!["Work"]);
    assert_same_output(&second_out, &second_warm);
}

#[test]
fn concurrent_processes_leave_a_complete_envelope() {
    let harness = Harness::new();
    write_settings(&harness);
    write_daily(&harness);
    let mut extra = String::from("- [ ] #task Work ^work\n");
    for index in 0..80 {
        extra.push_str(&format!("- [ ] #task helper {index}\n"));
    }
    harness.write("tasks.md", extra);
    age_all(
        &harness,
        &[
            "2026/20260710.md",
            "tasks.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );

    let vault = vault_str(&harness);
    let args = reconcile_args(vault);
    let first = harness
        .command(Path::new(BOB_BIN), &args, false)
        .spawn()
        .expect("spawn first reconcile");
    let second = harness
        .command(Path::new(BOB_BIN), &args, false)
        .spawn()
        .expect("spawn second reconcile");
    let first = first.wait_with_output().expect("wait for first reconcile");
    let second = second
        .wait_with_output()
        .expect("wait for second reconcile");
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_same_output(&first, &second);

    let envelope =
        harness.read_envelope(&harness.cache_file("reconcile-facts"));
    assert_eq!(
        envelope["files"]["tasks.md"]["facts"]
            .as_array()
            .expect("cached facts")
            .len(),
        1
    );
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&first, &bypass);
}

#[test]
fn invalid_utf8_notes_match_across_cache_modes() {
    let harness = Harness::new();
    write_settings(&harness);
    write_daily(&harness);
    write_tasks(&harness);
    age_all(
        &harness,
        &[
            "2026/20260710.md",
            "tasks.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );
    harness.write("bad.md", b"- [ ] #task bad \xff\xfe\n");

    let vault = vault_str(&harness);
    let args = reconcile_args(vault);
    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(
        !cold.status.success(),
        "invalid bytes must fail: {}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert_same_output(&cold, &warm);
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn clock_advance_keeps_warm_facts_without_rewriting() {
    let harness = Harness::new();
    write_settings(&harness);
    write_daily(&harness);
    write_tasks(&harness);
    age_all(
        &harness,
        &[
            "2026/20260710.md",
            "tasks.md",
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        ],
    );

    let vault = vault_str(&harness);
    let args = reconcile_args(vault);
    let noon = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(noon.status.success());
    let cache = harness.cache_file("reconcile-facts");
    let before = fs::read(&cache).expect("warm cache");

    // Advance within the same day/minute: date judgments stay current
    // while the file-local facts are reused untouched.
    let mut later = harness.command(Path::new(BOB_BIN), &args, false);
    later.env("BOB_NOW", "2026-07-10 12:00:30");
    let later = later.output().expect("run after clock advance");
    assert!(
        later.status.success(),
        "{}",
        String::from_utf8_lossy(&later.stderr)
    );
    assert_same_output(&noon, &later);
    assert_eq!(
        fs::read(&cache).expect("cache after clock advance"),
        before,
        "unchanged facts must not rewrite the envelope"
    );
}
