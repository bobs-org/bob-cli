//! Stats direct-scan parity: `stats` and `periods brief` reread the vault
//! on every run through the parallel scan, so default runs, `BOB_NO_CACHE=1`
//! runs, and copied-binary runs agree byte-for-byte and no `stats-facts`
//! envelope is ever written.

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
        .expect("run stats direct-scan consumer at fixed date")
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

fn stats_envelope(harness: &Harness) -> std::path::PathBuf {
    harness.cache_file("stats-facts")
}

fn assert_no_stats_envelope(harness: &Harness) {
    let cache = stats_envelope(harness);
    assert!(
        !cache.exists(),
        "stats uses a parallel direct scan and must not write {}",
        cache.display()
    );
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

/// Direct scan: repeated runs, bypass runs, and copied-binary runs agree,
/// and no envelope is written. This replaces the old warm-cache test.
#[test]
fn stats_direct_scan_bypass_and_cross_binary_parity() {
    let harness = Harness::new();
    fixture(&harness);

    let first = harness.run(Path::new(BOB_BIN), &STATS_ARGS, false);
    assert_ok(&first);
    assert_no_stats_envelope(&harness);

    let second = harness.run(Path::new(BOB_BIN), &STATS_ARGS, false);
    assert_same_output(&first, &second);
    assert_no_stats_envelope(&harness);

    // The authored date facts stay current while future-date validity follows
    // the request date. Period validity itself is never cached.
    let later = run_at(
        &harness,
        Path::new(BOB_BIN),
        &STATS_ARGS,
        "2026-07-13 12:00:00",
        false,
    );
    assert!(later.status.success());
    let initial_json = json(&first);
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
    assert_no_stats_envelope(&harness);

    let bypass = harness.run(Path::new(BOB_BIN), &STATS_ARGS, true);
    assert!(bypass.status.success());
    assert_same_output(&first, &bypass);
    assert_no_stats_envelope(&harness);

    let copied = harness.copy_binary(Path::new(BOB_BIN), "bob-stats-copy");
    let rebuilt = harness.run(&copied, &STATS_ARGS, false);
    assert_ok(&rebuilt);
    assert_same_output(&first, &rebuilt);
    assert_no_stats_envelope(&harness);
}

#[test]
fn periods_brief_matches_bypass_with_no_envelope() {
    let harness = Harness::new();
    fixture(&harness);
    let args = PERIODS_ARGS;

    let first = harness.run(Path::new(BOB_BIN), &args, false);
    assert_ok(&first);
    assert_no_stats_envelope(&harness);

    let second = harness.run(Path::new(BOB_BIN), &args, false);
    assert!(second.status.success());
    assert_same_output(&first, &second);

    let bypass = harness.run(Path::new(BOB_BIN), &args, true);
    assert!(bypass.status.success());
    assert_same_output(&first, &bypass);
    assert_no_stats_envelope(&harness);
}

#[test]
fn custom_status_settings_change_results_and_match_bypass() {
    let harness = Harness::new();
    write_settings(&harness, DATAVIEW_SETTINGS);
    // The `*` row has no completion date: as an unknown symbol it parses as
    // TODO (no closed-without-date), while a custom DONE status makes it a
    // DONE row missing its done date.
    harness.write(
        "tasks.md",
        concat!(
            "- [*] #task Custom pending [created:: 2026-07-01]\n",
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
    assert_no_stats_envelope(&harness);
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
    assert_no_stats_envelope(&harness);
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&updated, &bypass);
    // Custom statuses change the parse: the `*` row now counts as DONE.
    assert_eq!(
        json(&updated)["health"]["tasks"]["closed_without_date"],
        1,
        "custom DONE status must mark the dateless `*` row: {}",
        String::from_utf8_lossy(&updated.stdout)
    );
    assert_ne!(cold.stdout, updated.stdout);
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
    assert_no_stats_envelope(&harness);
}

#[test]
fn archive_bind_change_is_reflected_without_envelope() {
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
    assert_no_stats_envelope(&harness);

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
    assert_no_stats_envelope(&harness);
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&rebound, &bypass);
}

#[test]
fn parent_only_edit_rehydrates_homes_from_direct_scan() {
    let harness = Harness::new();
    attribution_fixture(&harness);

    let cold = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&cold);
    assert_no_stats_envelope(&harness);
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
    assert_no_stats_envelope(&harness);
    let warm_json = json(&warm);
    assert_ne!(
        home_kind(&warm_json, "area.md").as_deref(),
        Some("area"),
        "untouched Alpha.md must drop the untyped parent area: {warm_json}"
    );
    let bypass = run_stats(&harness, &WORKED_ARGS, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn area_offclock_default_recomputes_untouched_task_clock() {
    let harness = Harness::new();
    attribution_fixture(&harness);

    let cold = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&cold);
    assert_no_stats_envelope(&harness);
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
    assert_no_stats_envelope(&harness);
    let warm_json = json(&warm);
    assert_eq!(
        clock_drift(&warm_json),
        1,
        "area offclock: true must recompute live task clock: {warm_json}"
    );
    let bypass = run_stats(&harness, &WORKED_ARGS, true);
    assert_same_output(&warm, &bypass);

    // A task-note edit still recomputes the clock default on the next scan.
    harness.write(
        "Alpha.md",
        concat!(
            "---\nparent: \"[[area]]\"\ntype: \"[[project]]\"\n---\n",
            "# Alpha\n\n",
            "- [ ] #task Ship it [created:: 2026-07-01]\n",
        ),
    );
    age_named(&harness, &["Alpha.md"]);
    let edited = run_stats(&harness, &WORKED_ARGS, false);
    assert_ok(&edited);
    assert_no_stats_envelope(&harness);
    let edited_bypass = run_stats(&harness, &WORKED_ARGS, true);
    assert_same_output(&edited, &edited_bypass);
}

#[test]
fn journal_only_edit_updates_health_without_envelope() {
    let harness = Harness::new();
    fixture(&harness);

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&cold);
    assert_no_stats_envelope(&harness);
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
    assert_no_stats_envelope(&harness);
    let report = json(&journaled);
    assert_eq!(report["health"]["journal"]["malformed_lines"], 1);
    assert_eq!(report["health"]["journal"]["hosts"][0]["host"], "athena");
    assert_eq!(report["health"]["journal"]["hosts"][0]["events"], 1);
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&journaled, &bypass);
}

#[test]
fn day_spans_open_timed_follow_bob_now_without_envelope() {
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
    assert_no_stats_envelope(&harness);
    let same_json = json(&same_day);
    assert!(
        same_json["health"]["homes"]
            .get("open_past_pomodoros")
            .is_none_or(|value| value == 0),
        "open timed on today is not open-past: {same_json}"
    );
    let same_bypass = run_stats(&harness, &WORKED_ARGS, true);
    assert_same_output(&same_day, &same_bypass);

    let later = run_at(
        &harness,
        Path::new(BOB_BIN),
        &WORKED_ARGS,
        "2026-07-11 12:00:00",
        false,
    );
    assert_ok(&later);
    assert_no_stats_envelope(&harness);
    let later_json = json(&later);
    assert_eq!(
        later_json["health"]["homes"]["open_past_pomodoros"], 1,
        "advancing BOB_NOW must count yesterday's open timed: {later_json}"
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
    assert_no_stats_envelope(&harness);
    let report = json(&cold);
    assert_eq!(report["health"]["tasks"]["invalid_dates"], 1);
    assert_eq!(report["health"]["tasks"]["missing_created"], 1);
    let warm = run_stats(&harness, &STATS_ARGS, false);
    assert_same_output(&cold, &warm);
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn mutation_matrix_matches_bypass_without_envelope() {
    let harness = Harness::new();
    fixture(&harness);

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&cold);
    assert_no_stats_envelope(&harness);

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
    assert_no_stats_envelope(&harness);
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
    filetime_restore(&tasks, original_mtime);
    let rewritten = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&rewritten);
    assert_no_stats_envelope(&harness);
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
    assert_no_stats_envelope(&harness);
    assert_ne!(renamed_in_place.stdout, rewritten.stdout);
    assert_same_output(
        &renamed_in_place,
        &run_stats(&harness, &STATS_ARGS, true),
    );

    harness.write("extra.md", "- [ ] #task Extra [created:: 2026-07-10]\n");
    age_named(&harness, &["extra.md"]);
    let created = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&created);
    assert_no_stats_envelope(&harness);
    assert_ne!(created.stdout, renamed_in_place.stdout);
    assert_same_output(&created, &run_stats(&harness, &STATS_ARGS, true));

    fs::rename(
        harness.vault().join("extra.md"),
        harness.vault().join("moved.md"),
    )
    .expect("rename extra");
    age_named(&harness, &["moved.md"]);
    let renamed = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&renamed);
    assert_no_stats_envelope(&harness);
    assert_same_output(&renamed, &run_stats(&harness, &STATS_ARGS, true));

    fs::remove_file(harness.vault().join("moved.md")).expect("delete extra");
    let deleted = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&deleted);
    assert_no_stats_envelope(&harness);
    assert_same_output(&deleted, &run_stats(&harness, &STATS_ARGS, true));
}

fn filetime_restore(path: &Path, mtime: std::time::SystemTime) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open note to restore mtime")
        .set_times(fs::FileTimes::new().set_modified(mtime))
        .expect("restore mtime");
}

#[test]
fn unwritable_cache_storage_still_matches_bypass() {
    let harness = Harness::new();
    fixture(&harness);
    let cache = stats_envelope(&harness);
    let bob_cli = cache.ancestors().nth(3).expect("bob-cli cache directory");
    fs::create_dir_all(bob_cli.parent().expect("cache home"))
        .expect("cache home");
    fs::write(bob_cli, b"not a directory").expect("block cache dir");

    let cold = run_stats(&harness, &STATS_ARGS, false);
    assert_ok(&cold);
    assert!(
        !cache.exists(),
        "direct scan must not need writable storage"
    );
    let bypass = run_stats(&harness, &STATS_ARGS, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn two_vaults_stay_isolated_without_envelope() {
    let first = Harness::new();
    let second = Harness::new();
    fixture(&first);
    fixture(&second);
    // Counts land inside the queried `created` range so the reports
    // differ by content, not just by vault identity.
    first.write(
        "tasks.md",
        "- [ ] #task First vault [created:: 2026-07-10]\n",
    );
    second.write(
        "tasks.md",
        concat!(
            "- [ ] #task Second vault one [created:: 2026-07-10]\n",
            "- [ ] #task Second vault two [created:: 2026-07-10]\n",
        ),
    );
    age_named(&first, &["tasks.md"]);
    age_named(&second, &["tasks.md"]);

    let first_out = run_stats(&first, &STATS_ARGS, false);
    let second_out = run_stats(&second, &STATS_ARGS, false);
    assert_ok(&first_out);
    assert_ok(&second_out);
    assert_no_stats_envelope(&first);
    assert_no_stats_envelope(&second);
    assert_ne!(first_out.stdout, second_out.stdout);
    assert_same_output(&first_out, &run_stats(&first, &STATS_ARGS, true));
    assert_same_output(&second_out, &run_stats(&second, &STATS_ARGS, true));
}

#[test]
fn periods_reflects_edits_without_envelope() {
    let harness = Harness::new();
    fixture(&harness);

    let cold = run_stats(&harness, &PERIODS_ARGS, false);
    assert_ok(&cold);
    assert_no_stats_envelope(&harness);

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
    assert_no_stats_envelope(&harness);
    assert_ne!(edited.stdout, cold.stdout);
    let bypass = run_stats(&harness, &PERIODS_ARGS, true);
    assert_same_output(&edited, &bypass);
}
