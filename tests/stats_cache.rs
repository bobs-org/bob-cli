use std::{
    fs::{self, OpenOptions},
    path::Path,
    time::SystemTime,
};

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
const WORKED_ARGS: [&str; 9] = [
    "stats",
    "show",
    "worked",
    "-r",
    "2026-07-10..2026-07-10",
    "-g",
    "day",
    "-f",
    "json",
];
const PERIODS_ARGS: [&str; 5] =
    ["periods", "brief", "2026-07-10", "-f", "json"];
const DATAVIEW_SETTINGS: &str = r#"{"taskFormat":"dataview"}"#;
const NOW: &str = "2026-07-10 12:00:00";

fn fixture(harness: &Harness) {
    write_settings(harness, DATAVIEW_SETTINGS);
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
    age_named(
        harness,
        &[
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            "tasks.md",
            "2026/20260710.md",
        ],
    );
}

fn attribution_fixture(harness: &Harness) {
    write_settings(harness, DATAVIEW_SETTINGS);
    harness.write("area.md", "---\ntype: \"[[area]]\"\n---\n# Dev\n");
    harness.write(
        "Alpha.md",
        concat!(
            "---\nparent: \"[[area]]\"\ntype: \"[[project]]\"\n---\n",
            "# Alpha\n\n",
            "- [ ] #task Ship it [created:: 2026-07-01] ^ship\n",
        ),
    );
    harness.write(
        "2026/20260710.md",
        concat!(
            "---\nenergy: 4\n---\n",
            "## Pomodoros\n",
            "- [x] (**08:00 - 08:25** [t:: 25m]) — PLAN\n",
            "  - [[Alpha#^ship]]\n",
        ),
    );
    age_named(
        harness,
        &[
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            "area.md",
            "Alpha.md",
            "2026/20260710.md",
        ],
    );
}

fn write_settings(harness: &Harness, body: &str) {
    harness.write(".obsidian/plugins/obsidian-tasks-plugin/data.json", body);
}

fn age_named(harness: &Harness, names: &[&str]) {
    for name in names {
        harness.age_file(&harness.vault().join(name));
    }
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

fn run_stats(
    harness: &Harness,
    args: &[&str],
    bypass: bool,
) -> std::process::Output {
    run_at(harness, Path::new(BOB_BIN), args, NOW, bypass)
}

fn assert_ok(output: &std::process::Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn json(output: &std::process::Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("stats JSON")
}

fn cache(harness: &Harness) -> std::path::PathBuf {
    harness.cache_file("stats-facts")
}

fn restore_mtime(path: &Path, mtime: SystemTime) {
    OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open note to restore mtime")
        .set_times(fs::FileTimes::new().set_modified(mtime))
        .expect("restore mtime");
}

fn home_kind(report: &Value, path: &str) -> Option<String> {
    report["homes"]
        .get(path)
        .and_then(|home| home["kind"].as_str())
        .map(str::to_string)
}

fn clock_drift(report: &Value) -> u64 {
    report["health"]["homes"]
        .get("clock_drift")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// Copied-binary rejection for this namespace is covered by
/// `stats_cache_warm_bypass_and_cross_binary_parity`. That same envelope
/// is what `periods brief` and `periods show` read.
#[test]
fn stats_cache_warm_bypass_and_cross_binary_parity() {
    let harness = Harness::new();
    fixture(&harness);

    let cold = harness.run(Path::new(BOB_BIN), &STATS_ARGS, false);
    assert_ok(&cold);
    let cache = cache(&harness);
    assert!(cache.exists(), "stats-facts namespace was written");
    let original_cache = fs::read(&cache).expect("read stats cache");

    let warm = harness.run(Path::new(BOB_BIN), &STATS_ARGS, false);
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
    let initial_json = json(&cold);
    let later_json = json(&later);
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
    let bypass = harness.run(Path::new(BOB_BIN), &STATS_ARGS, true);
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
    harness.poison_fact(&cache, "tasks.md", 0, "tasks.0.created", "2026-07-10");

    let poisoned = harness.run(Path::new(BOB_BIN), &STATS_ARGS, false);
    assert!(poisoned.status.success());
    assert_ne!(poisoned.stdout, cold.stdout, "warm cache fact was used");

    let copied = harness.copy_binary(Path::new(BOB_BIN), "bob-stats-copy");
    let rebuilt = harness.run(&copied, &STATS_ARGS, false);
    assert_ok(&rebuilt);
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
    let args = PERIODS_ARGS;

    let cold = harness.run(Path::new(BOB_BIN), &args, false);
    assert_ok(&cold);
    let cache = cache(&harness);
    assert!(cache.exists(), "periods brief uses stats-facts");

    let warm = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(warm.status.success());
    assert_same_output(&cold, &warm);

    let before_bypass = fs::read(&cache).unwrap();
    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert!(bypass.status.success());
    assert_same_output(&cold, &bypass);
    assert_eq!(fs::read(cache).unwrap(), before_bypass);
}

#[test]
fn custom_status_settings_change_the_input_fingerprint() {
    let harness = Harness::new();
    write_settings(&harness, DATAVIEW_SETTINGS);
    harness.write(
        "tasks.md",
        concat!(
            "- [*] #task Custom done [created:: 2026-07-01] ",
            "[completion:: 2026-07-09]\n",
            "- [x] #task Regular done [created:: 2026-07-01] ",
            "[completion:: 2026-07-09]\n",
        ),
    );
    age_named(
        &harness,
        &[
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            "tasks.md",
        ],
    );

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&cold);
    let cache = cache(&harness);
    let first_fingerprint =
        harness.read_envelope(&cache)["input_sha256"].clone();
    let first = json(&cold);
    assert_eq!(first["health"]["tasks"]["closed_without_date"], 0);

    write_settings(
        &harness,
        concat!(
            r#"{"taskFormat":"dataview","statusSettings":{"#,
            r#""customStatuses":["#,
            r#"{"symbol":"*","name":"Custom done","type":"DONE"}"#,
            r#"]}}"#,
        ),
    );
    age_named(
        &harness,
        &[".obsidian/plugins/obsidian-tasks-plugin/data.json"],
    );
    let updated = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&updated);
    let second_fingerprint =
        harness.read_envelope(&cache)["input_sha256"].clone();
    assert_ne!(
        first_fingerprint, second_fingerprint,
        "custom statuses must fingerprint stats-facts inputs"
    );
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&updated, &bypass);

    harness.poison_fact(&cache, "tasks.md", 0, "tasks.0.created", "2026-07-10");
    let poisoned = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&poisoned);
    assert_ne!(
        poisoned.stdout, updated.stdout,
        "warm facts after the settings rebuild were reused"
    );
}

#[test]
fn non_dataview_task_format_refuses_identically() {
    let harness = Harness::new();
    write_settings(&harness, r#"{"taskFormat":"tasks"}"#);
    harness.write("tasks.md", "- [ ] #task ignored\n");
    age_named(
        &harness,
        &[
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            "tasks.md",
        ],
    );

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_eq!(cold.status.code(), Some(2));
    let warm = run_stats(&harness, &STATS_ARGS, false);
    assert_same_output(&cold, &warm);
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&cold, &bypass);
    assert!(
        String::from_utf8_lossy(&cold.stdout).contains("Dataview")
            || String::from_utf8_lossy(&cold.stderr).contains("Dataview"),
        "format refusal must name Dataview: stdout={} stderr={}",
        String::from_utf8_lossy(&cold.stdout),
        String::from_utf8_lossy(&cold.stderr)
    );
}

#[test]
fn archive_bind_change_leaves_untouched_archive_facts() {
    let harness = Harness::new();
    write_settings(&harness, DATAVIEW_SETTINGS);
    harness.write(
        "work.md",
        concat!(
            "---\ntype: \"[[project]]\"\n",
            "done_tasks: \"[[done/work_done]]\"\n---\n\n# Work\n",
        ),
    );
    harness.write(
        "done/work_done.md",
        concat!(
            "---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n\n",
            "- [x] #task Ship it [created:: 2026-07-01] ",
            "[completion:: 2026-07-09] ^ship\n",
        ),
    );
    age_named(
        &harness,
        &[
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            "work.md",
            "done/work_done.md",
        ],
    );

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&cold);
    let cache = cache(&harness);
    assert!(cache.exists());

    fs::rename(
        harness.vault().join("work.md"),
        harness.vault().join("job.md"),
    )
    .expect("rename source");
    harness.write(
        "job.md",
        concat!(
            "---\ntype: \"[[project]]\"\n",
            "done_tasks: \"[[done/work_done]]\"\n---\n\n# Job\n",
        ),
    );
    age_named(&harness, &["job.md"]);
    let rebound = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&rebound);
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&rebound, &bypass);

    harness.poison_fact(
        &cache,
        "done/work_done.md",
        0,
        "tasks.0.created",
        "2026-07-10",
    );
    let poisoned = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&poisoned);
    assert_ne!(
        poisoned.stdout, rebound.stdout,
        "untouched archive facts must be reused after the source rename"
    );
}

#[test]
fn parent_only_edit_rehydrates_homes_from_child_facts() {
    let harness = Harness::new();
    attribution_fixture(&harness);

    let cold = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&cold);
    let cold_json = json(&cold);
    assert_eq!(
        home_kind(&cold_json, "area.md").as_deref(),
        Some("area"),
        "parent starts as an area: {cold_json}"
    );
    assert_eq!(cold_json["homes"]["Alpha.md"]["area"], "area.md");

    harness.write("area.md", "# Untyped host\n");
    age_named(&harness, &["area.md"]);
    let warm = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&warm);
    let warm_json = json(&warm);
    assert_ne!(
        home_kind(&warm_json, "area.md").as_deref(),
        Some("area"),
        "untouched Alpha.md must drop the untyped parent area: {warm_json}"
    );
    let bypass = run_stats(&harness, &WORKED_ARGS, true);
    assert_same_output(&warm, &bypass);

    let cache = cache(&harness);
    harness.poison_fact(
        &cache,
        "Alpha.md",
        0,
        "contents",
        "POISONED CACHE BODY",
    );
    let poisoned = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&poisoned);
    assert_ne!(
        poisoned.stdout, warm.stdout,
        "child facts must stay warm while the parent note is reread"
    );
}

#[test]
fn area_offclock_default_recomputes_untouched_task_clock() {
    let harness = Harness::new();
    attribution_fixture(&harness);

    let cold = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&cold);
    let cold_json = json(&cold);
    assert_eq!(
        clock_drift(&cold_json),
        0,
        "stamped worked session agrees with the on-clock default: {cold_json}"
    );

    harness.write(
        "area.md",
        "---\ntype: \"[[area]]\"\noffclock: true\n---\n# Dev\n",
    );
    age_named(&harness, &["area.md"]);
    let warm = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&warm);
    let warm_json = json(&warm);
    assert_eq!(
        clock_drift(&warm_json),
        1,
        "area offclock: true must recompute live task clock on warm facts: {warm_json}"
    );
    let bypass = run_stats(&harness, &WORKED_ARGS, true);
    assert_same_output(&warm, &bypass);

    let cache = cache(&harness);
    harness.poison_fact(
        &cache,
        "Alpha.md",
        0,
        "contents",
        "POISONED CACHE BODY",
    );
    let poisoned = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&poisoned);
    assert_ne!(
        poisoned.stdout, warm.stdout,
        "task-note facts must stay warm across the clock-default edit"
    );
}

#[test]
fn journal_only_edit_updates_health_without_rewriting_note_facts() {
    let harness = Harness::new();
    fixture(&harness);

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&cold);
    let cache = cache(&harness);
    let before = fs::read(&cache).expect("note envelope");
    assert_eq!(json(&cold)["health"]["journal"]["malformed_lines"], 0);

    harness.write(
        ".bob/stats/review/2026-07.athena.jsonl",
        concat!(
            r#"{"v":1,"ts":"2026-07-10T12:00:00-04:00","day":"2026-07-10","#,
            r#""host":"athena","kind":"review.answer","tier":"next","#,
            r#""outcome":"keep","key":"task#x"}"#,
            "\n{truncated\n",
        ),
    );
    let journaled = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&journaled);
    let report = json(&journaled);
    assert_eq!(report["health"]["journal"]["malformed_lines"], 1);
    assert_eq!(report["health"]["journal"]["hosts"][0]["host"], "athena");
    assert_eq!(report["health"]["journal"]["hosts"][0]["events"], 1);
    assert_eq!(
        fs::read(&cache).expect("envelope after journal"),
        before,
        "journal files are live inputs and must not rewrite note facts"
    );
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&journaled, &bypass);
}

#[test]
fn day_spans_open_timed_follow_bob_now_on_warm_facts() {
    let harness = Harness::new();
    write_settings(&harness, DATAVIEW_SETTINGS);
    harness.write(
        "2026/20260710.md",
        concat!(
            "---\nenergy: 4\n---\n",
            "## Pomodoros\n",
            "- [x] (**08:00 - 08:25** [t:: 25m]) — PLAN\n",
            "- [ ] (1000-1030) — OPEN\n",
        ),
    );
    age_named(
        &harness,
        &[
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            "2026/20260710.md",
        ],
    );

    let same_day = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&same_day);
    let same_json = json(&same_day);
    assert!(
        same_json["health"]["homes"]
            .get("open_past_pomodoros")
            .is_none_or(|value| value == 0),
        "open timed on today is not open-past: {same_json}"
    );
    let same_bypass = run_stats(&harness, &WORKED_ARGS, true);
    assert_same_output(&same_day, &same_bypass);
    let cache = cache(&harness);
    let before = fs::read(&cache).expect("warm envelope");

    let later = run_at(
        &harness,
        Path::new(BOB_BIN),
        &WORKED_ARGS,
        "2026-07-11 12:00:00",
        false,
    );
    assert_ok(&later);
    let later_json = json(&later);
    assert_eq!(
        later_json["health"]["homes"]["open_past_pomodoros"], 1,
        "advancing BOB_NOW must count yesterday's open timed: {later_json}"
    );
    assert_eq!(
        fs::read(&cache).expect("envelope after clock"),
        before,
        "span health is recomputed after load"
    );
    let later_bypass = run_at(
        &harness,
        Path::new(BOB_BIN),
        &WORKED_ARGS,
        "2026-07-11 12:00:00",
        true,
    );
    assert_same_output(&later, &later_bypass);
}

#[test]
fn malformed_and_missing_created_match_bypass() {
    let harness = Harness::new();
    write_settings(&harness, DATAVIEW_SETTINGS);
    harness.write(
        "tasks.md",
        concat!(
            "- [ ] #task Missing created\n",
            "- [ ] #task Bad created [created:: 2026-02-30]\n",
            "- [ ] #task Ok created [created:: 2026-07-01]\n",
        ),
    );
    age_named(
        &harness,
        &[
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            "tasks.md",
        ],
    );

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&cold);
    let report = json(&cold);
    assert_eq!(report["health"]["tasks"]["invalid_dates"], 1);
    assert_eq!(report["health"]["tasks"]["missing_created"], 1);
    let warm = run_stats(&harness, &STATS_ARGS, false);
    assert_same_output(&cold, &warm);
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn mutation_matrix_matches_bypass() {
    let harness = Harness::new();
    fixture(&harness);
    let cache = cache(&harness);

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&cold);

    harness.write(
        "tasks.md",
        concat!(
            "- [x] #task Cache fixture [created:: 2026-07-08] ",
            "[completion:: 2026-07-09]\n",
            "- [ ] #task Future fixture [created:: 2026-07-12]\n",
        ),
    );
    age_named(&harness, &["tasks.md"]);
    let edited = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&edited);
    assert_ne!(edited.stdout, cold.stdout);
    assert_same_output(&edited, &run_stats(&harness, &STATS_ARGS, true));

    let tasks = harness.vault().join("tasks.md");
    let original_mtime = fs::metadata(&tasks).unwrap().modified().unwrap();
    let same_size = concat!(
        "- [x] #task Cache fixture [created:: 2026-07-07] ",
        "[completion:: 2026-07-09]\n",
        "- [ ] #task Future fixture [created:: 2026-07-12]\n",
    );
    assert_eq!(same_size.len(), fs::read(&tasks).unwrap().len());
    fs::write(&tasks, same_size).expect("same-size rewrite");
    restore_mtime(&tasks, original_mtime);
    let rewritten = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&rewritten);
    assert_ne!(rewritten.stdout, edited.stdout);
    assert_same_output(&rewritten, &run_stats(&harness, &STATS_ARGS, true));

    let replacement = harness.vault().join("tasks.md.tmp");
    let replaced = concat!(
        "- [x] #task Cache fixture [created:: 2026-07-06] ",
        "[completion:: 2026-07-09]\n",
        "- [ ] #task Future fixture [created:: 2026-07-12]\n",
    );
    fs::write(&replacement, replaced).expect("write replacement");
    age_named(&harness, &["tasks.md.tmp"]);
    fs::rename(&replacement, &tasks).expect("atomic replace");
    let renamed_in_place = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&renamed_in_place);
    assert_ne!(renamed_in_place.stdout, rewritten.stdout);
    assert_same_output(
        &renamed_in_place,
        &run_stats(&harness, &STATS_ARGS, true),
    );

    harness.write("extra.md", "- [ ] #task Extra [created:: 2026-07-10]\n");
    age_named(&harness, &["extra.md"]);
    let created = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&created);
    assert_ne!(created.stdout, renamed_in_place.stdout);
    assert!(harness.read_envelope(&cache)["files"]
        .get("extra.md")
        .is_some());
    assert_same_output(&created, &run_stats(&harness, &STATS_ARGS, true));

    fs::rename(
        harness.vault().join("extra.md"),
        harness.vault().join("moved.md"),
    )
    .expect("rename extra");
    age_named(&harness, &["moved.md"]);
    let renamed = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&renamed);
    let renamed_files = &harness.read_envelope(&cache)["files"];
    assert!(renamed_files.get("moved.md").is_some());
    assert!(renamed_files.get("extra.md").is_none());
    assert_same_output(&renamed, &run_stats(&harness, &STATS_ARGS, true));

    fs::remove_file(harness.vault().join("moved.md")).expect("delete extra");
    let deleted = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&deleted);
    let deleted_files = &harness.read_envelope(&cache)["files"];
    assert!(deleted_files.get("moved.md").is_none());
    assert_same_output(&deleted, &run_stats(&harness, &STATS_ARGS, true));

    fs::write(&cache, b"corrupt JSON").expect("corrupt envelope");
    let recovered = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&recovered);
    assert_same_output(&deleted, &recovered);

    let mut envelope = harness.read_envelope(&cache);
    envelope["namespace_schema"] = serde_json::json!(99);
    fs::write(&cache, serde_json::to_vec(&envelope).unwrap())
        .expect("write schema mismatch");
    let rebuilt = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&rebuilt);
    assert_same_output(&deleted, &rebuilt);
    assert_eq!(harness.read_envelope(&cache)["namespace_schema"], 2);
}

#[test]
fn unwritable_cache_storage_still_matches_bypass() {
    let harness = Harness::new();
    fixture(&harness);
    let cache = cache(&harness);
    let bob_cli = cache.ancestors().nth(3).expect("bob-cli cache directory");
    fs::create_dir_all(bob_cli.parent().unwrap()).expect("cache home");
    fs::write(bob_cli, b"not a directory").expect("block cache dir");

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&cold);
    assert!(!cache.exists(), "unwritable storage must skip persistence");
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn two_vaults_stay_isolated() {
    let first = Harness::new();
    let second = Harness::new();
    fixture(&first);
    fixture(&second);
    first.write(
        "tasks.md",
        "- [ ] #task First vault [created:: 2026-07-01]\n",
    );
    second.write(
        "tasks.md",
        "- [ ] #task Second vault [created:: 2026-07-01]\n",
    );
    age_named(&first, &["tasks.md"]);
    age_named(&second, &["tasks.md"]);

    let first_out = run_stats(&first, &STATS_ARGS, false);
    let second_out = run_stats(&second, &STATS_ARGS, false);
    assert_ok(&first_out);
    assert_ok(&second_out);
    let first_cache = cache(&first);
    let second_cache = cache(&second);
    assert_ne!(first_cache, second_cache);

    first.poison_fact(
        &first_cache,
        "tasks.md",
        0,
        "tasks.0.created",
        "2026-07-10",
    );
    let first_warm = run_stats(&first, &STATS_ARGS, false);
    let second_warm = run_stats(&second, &STATS_ARGS, false);
    assert_ne!(first_warm.stdout, first_out.stdout);
    assert_same_output(&second_out, &second_warm);
}

#[test]
fn periods_reads_stats_facts_after_edit_and_poison() {
    let harness = Harness::new();
    fixture(&harness);

    let cold = run_stats(&harness, &PERIODS_ARGS, false);
    assert_ok(&cold);
    let cache = cache(&harness);
    assert!(cache.exists(), "periods brief uses stats-facts");

    harness.write(
        "2026/20260710.md",
        concat!(
            "---\nenergy: 4\n---\n",
            "## Pomodoros\n",
            "- [x] (**09:00 - 10:00** [t:: 60m]) — CODE\n",
        ),
    );
    age_named(&harness, &["2026/20260710.md"]);
    let edited = run_stats(&harness, &PERIODS_ARGS, false);
    assert_ok(&edited);
    assert_ne!(edited.stdout, cold.stdout);
    let bypass = run_stats(&harness, &PERIODS_ARGS, true);
    assert_same_output(&edited, &bypass);

    let mut envelope = harness.read_envelope(&cache);
    envelope["files"]["2026/20260710.md"]["facts"][0]["daily"]
        ["closedPomodoros"][0]["name"] = serde_json::json!("POISONED");
    envelope["files"]["2026/20260710.md"]["facts"][0]["daily"]
        ["closedPomodoros"][0]["recordedMinutes"] = serde_json::json!(99);
    fs::write(&cache, serde_json::to_vec(&envelope).unwrap())
        .expect("poison daily session facts");
    let poisoned = run_stats(&harness, &PERIODS_ARGS, false);
    assert_ok(&poisoned);
    assert_ne!(
        poisoned.stdout, edited.stdout,
        "periods brief must read the poisoned stats-facts envelope"
    );
}
