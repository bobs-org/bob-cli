use std::{fs, path::Path};

use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");
const STATS_ARGS: [&str; 9] = [
    "stats",
    "show",
    "created",
    "-r",
    "2026-07-10..2026-07-10",
    "-g",
    "day",
    "-f",
    "json",
];

fn fixture(harness: &Harness) {
    harness.write(
        ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        r#"{"taskFormat":"dataview"}"#,
    );
    harness.write(
        "tasks.md",
        concat!(
            "- [x] #task Cache fixture [created:: 2026-07-01] ",
            "[completion:: 2026-07-09]\n",
            "- [ ] #task Future fixture [created:: 2026-07-12]\n",
        ),
    );
    harness.write(
        "2026/20260710.md",
        concat!(
            "---\nenergy: 4\n---\n",
            "## Pomodoros\n",
            "- [x] (**08:00 - 08:25** [t:: 25m]) — PLAN\n",
        ),
    );
    harness.age_file(
        &harness
            .vault()
            .join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
    );
    harness.age_file(&harness.vault().join("tasks.md"));
    harness.age_file(&harness.vault().join("2026/20260710.md"));
}

fn run(
    harness: &Harness,
    binary: &Path,
    args: &[&str],
    bypass: bool,
) -> std::process::Output {
    harness
        .command(binary, args, bypass)
        .output()
        .expect("run stats cache consumer")
}

fn poison_fact(
    cache_file: &Path,
    relative_path: &str,
    index: usize,
    field: &str,
    value: &str,
) {
    let mut envelope: Value =
        serde_json::from_slice(&fs::read(cache_file).expect("read cache"))
            .expect("valid cache envelope");
    let facts = envelope["files"][relative_path]["facts"]
        .as_array_mut()
        .expect("cached facts");
    assert!(index < facts.len(), "requested cache fact exists");
    let mut target = &mut facts[index];
    for segment in field.split('.') {
        if let Ok(array_index) = segment.parse::<usize>() {
            target = &mut target[array_index];
        } else {
            target = &mut target[segment];
        }
    }
    *target = Value::String(value.to_string());
    fs::write(cache_file, serde_json::to_vec(&envelope).unwrap())
        .expect("write cache sentinel");
}

fn run_at(
    harness: &Harness,
    binary: &Path,
    args: &[&str],
    now: &str,
    bypass: bool,
) -> std::process::Output {
    let mut command = harness.command(binary, args, bypass);
    command
        .env("BOB_DIR", harness.vault())
        .env(
            "BOB_CONFIG_FILE",
            harness.vault().join("missing-config.yml"),
        )
        .env("BOB_NOW", now);
    command
        .output()
        .expect("run stats cache consumer at fixed date")
}

#[test]
fn stats_cache_warm_bypass_and_cross_binary_parity() {
    let harness = Harness::new();
    fixture(&harness);

    let cold = run(&harness, Path::new(BOB_BIN), &STATS_ARGS, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let cache = harness.cache_file("stats-facts");
    assert!(cache.exists(), "stats-facts namespace was written");
    let original_cache = fs::read(&cache).expect("read stats cache");

    let warm = run(&harness, Path::new(BOB_BIN), &STATS_ARGS, false);
    assert!(warm.status.success());
    assert_same_output(&cold, &warm);
    assert_eq!(fs::read(&cache).unwrap(), original_cache);

    // The authored date facts stay warm while future-date validity follows
    // the current request date. Period validity itself is never cached.
    let later = run_at(
        &harness,
        Path::new(BOB_BIN),
        &STATS_ARGS,
        "2026-07-13 12:00:00",
        false,
    );
    assert!(later.status.success());
    let initial_json: Value = serde_json::from_slice(&cold.stdout).unwrap();
    let later_json: Value = serde_json::from_slice(&later.stdout).unwrap();
    assert_eq!(initial_json["health"]["tasks"]["invalid_dates"], 1);
    assert_eq!(later_json["health"]["tasks"]["invalid_dates"], 0);
    let later_bypass = run_at(
        &harness,
        Path::new(BOB_BIN),
        &STATS_ARGS,
        "2026-07-13 12:00:00",
        true,
    );
    assert_same_output(&later, &later_bypass);
    assert_eq!(fs::read(&cache).unwrap(), original_cache);

    let before_bypass = fs::read(&cache).unwrap();
    let bypass = run(&harness, Path::new(BOB_BIN), &STATS_ARGS, true);
    assert!(bypass.status.success());
    assert_same_output(&cold, &bypass);
    assert_eq!(fs::read(&cache).unwrap(), before_bypass);

    // A changed cached raw date must affect the warm report. The copied
    // executable then proves the build identity rejects that poisoned fact.
    let initial_envelope = harness.read_envelope(&cache);
    assert_eq!(
        initial_envelope["files"]["tasks.md"]["facts"][0]["tasks"][0]
            ["created"],
        "2026-07-01"
    );
    poison_fact(&cache, "tasks.md", 0, "tasks.0.created", "2026-07-10");

    let poisoned = run(&harness, Path::new(BOB_BIN), &STATS_ARGS, false);
    assert!(poisoned.status.success());
    assert_ne!(poisoned.stdout, cold.stdout, "warm cache fact was used");

    let copied = harness.copy_binary(Path::new(BOB_BIN), "bob-stats-copy");
    let rebuilt = run(&harness, &copied, &STATS_ARGS, false);
    assert!(
        rebuilt.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    assert_same_output(&cold, &rebuilt);
    let rebuilt_envelope = harness.read_envelope(&cache);
    assert_eq!(
        rebuilt_envelope["build"]["executable"],
        copied.to_string_lossy().as_ref()
    );
    assert!(!rebuilt_envelope.to_string().contains("2026-07-10"));
}

#[test]
fn periods_brief_matches_stats_cache_bypass() {
    let harness = Harness::new();
    fixture(&harness);
    let args = ["periods", "brief", "2026-07-10", "-f", "json"];

    let cold = run(&harness, Path::new(BOB_BIN), &args, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let cache = harness.cache_file("stats-facts");
    assert!(cache.exists(), "periods brief uses stats-facts");

    let warm = run(&harness, Path::new(BOB_BIN), &args, false);
    assert!(warm.status.success());
    assert_same_output(&cold, &warm);

    let before_bypass = fs::read(&cache).unwrap();
    let bypass = run(&harness, Path::new(BOB_BIN), &args, true);
    assert!(bypass.status.success());
    assert_same_output(&cold, &bypass);
    assert_eq!(fs::read(cache).unwrap(), before_bypass);
}
