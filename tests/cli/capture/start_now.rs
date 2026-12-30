//! `day_span.start_now` end-to-end reliability: the ribbon promises what `=` writes.

use crate::support::*;
use serde_json::Value;
use std::fs;

fn agenda_day_span(
    vault: &std::path::Path,
    day: &std::path::Path,
    now: &str,
) -> Value {
    let output = bob_command()
        .arg("capture-pomodoros")
        .arg("-b")
        .arg(vault)
        .arg("-t")
        .arg("-f")
        .arg("json")
        .env("BOB_DAY_FILE", day)
        .env("BOB_NOW", now)
        .output()
        .expect("run capture-pomodoros --tasks");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("agenda json")
}

#[test]
fn start_now_promises_what_bare_equals_writes() {
    let temp = TempDir::new("bob-cli-start-now-promise");
    let vault = temp.path().join("vault");
    let day = vault.join("2026/20261129.md");
    write_file(
        &day,
        concat!(
            "# Day\n",
            "## Pomodoros\n",
            "- [x] (0800-0830 [t:: 30m]) — BUILD\n",
            "- [ ] () — LATER\n",
        ),
    );
    let now = "2026-11-29 09:03:00";
    let before = agenda_day_span(&vault, &day, now);
    let start_now = before["day_span"]["start_now"].clone();
    assert_eq!(start_now["gesture"], "=");
    let steps = start_now["steps"].as_array().expect("steps");
    assert!(!steps.is_empty(), "open gap has steps: {before}");
    let first = &steps[0];
    assert_eq!(first["through"], "09:05");
    assert_eq!(first["start"], "09:05");
    assert_eq!(first["from"], "08:30");
    assert_eq!(first["adds_minutes"], 35);
    assert_eq!(first["gaps_minutes"], 35);
    assert_eq!(first["display"]["adds"], "+35m");
    assert_eq!(first["display"]["gaps"], "35m");

    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("=")
        .env("BOB_DAY_FILE", &day)
        .env("BOB_NOW", now)
        .output()
        .expect("run bare =");
    assert_success(&output);
    let started: Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture json");
    let written = started["pomodoro_start"]["start"]
        .as_str()
        .expect("written start");
    let promised = first["start"].as_str().expect("promised start");
    assert_eq!(
        written,
        promised.replace(':', ""),
        "bare = writes the promised start: {started}"
    );

    let at_start = format!("2026-11-29 {}:00", promised);
    let after = agenda_day_span(&vault, &day, &at_start);
    assert_eq!(
        after["day_span"]["gaps"]["minutes"], first["gaps_minutes"],
        "at the promised start the ledger holds the promised total: {after}"
    );
    let ledger = fs::read_to_string(&day).expect("read day");
    assert!(
        ledger.contains("(**0905-0930**"),
        "bare = wrote 09:05–09:30: {ledger}"
    );
}

fn check_promise(
    vault: &std::path::Path,
    day: &std::path::Path,
    now: &str,
    expect_ledger_contains: &str,
) {
    let before = agenda_day_span(vault, day, now);
    let first = before["day_span"]["start_now"]["steps"][0].clone();
    let promised = first["start"].as_str().expect("promised start").to_string();

    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("=")
        .env("BOB_DAY_FILE", day)
        .env("BOB_NOW", now)
        .output()
        .expect("run bare =");
    assert_success(&output);
    let started: Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture json");
    let written = started["pomodoro_start"]["start"]
        .as_str()
        .expect("written start");
    assert_eq!(
        written,
        promised.replace(':', ""),
        "bare = writes the promised start at {now}: {started}"
    );
    let at_start = format!("2026-11-29 {}:00", promised);
    let after = agenda_day_span(vault, day, &at_start);
    assert_eq!(
        after["day_span"]["gaps"]["minutes"], first["gaps_minutes"],
        "at {promised} the ledger holds the promised total: {after}"
    );
    let ledger = fs::read_to_string(day).expect("read day");
    assert!(
        ledger.contains(expect_ledger_contains),
        "bare = wrote {expect_ledger_contains}: {ledger}"
    );
}

#[test]
fn start_now_promises_future_meet_calendar_run() {
    // Non-overlapping future MEET: ceil 09:05 is not the answer; the writer
    // joins the 10:00 run, so the projection must too.
    let temp = TempDir::new("bob-cli-start-now-future-meet");
    let vault = temp.path().join("vault");
    let day = vault.join("2026/20261129.md");
    write_file(
        &day,
        concat!(
            "# Day\n\n",
            "## Events\n",
            "- [ ] #task **1000-1030** Standup ^standup\n",
            "## Pomodoros\n",
            "- [x] (0800-0830 [t:: 30m]) — BUILD\n",
            "- [ ] () — MEET\n",
            "  - [[#^standup]]\n",
        ),
    );
    check_promise(&vault, &day, "2026-11-29 09:03:00", "(**1000-1030**");
}

#[test]
fn start_now_promises_overlapping_meet_with_late_join_clamp() {
    // Overlapping MEET whose run started before the last closed end: the
    // writer clamps to the last end, so starting now brackets no new gap.
    let temp = TempDir::new("bob-cli-start-now-clamped-meet");
    let vault = temp.path().join("vault");
    let day = vault.join("2026/20261129.md");
    write_file(
        &day,
        concat!(
            "## Events\n",
            "- [ ] #task **0900-1000** Standup ^standup\n",
            "## Pomodoros\n",
            "- [x] (0800-0920 [t:: 80m]) — BUILD\n",
            "- [ ] () — MEET\n",
            "  - [[#^standup]]\n",
            "- [ ] () — LATER\n",
        ),
    );
    check_promise(&vault, &day, "2026-11-29 09:27:00", "(**0920-1000**");
}

#[test]
fn start_now_ignores_a_session_that_took_no_time() {
    // The same input as the shared `late-join-ignores-…` vector: the zero
    // inside the meeting moves neither the promise nor the write.
    let temp = TempDir::new("bob-cli-start-now-zero-inside-meet");
    let vault = temp.path().join("vault");
    let day = vault.join("2026/20261129.md");
    write_file(
        &day,
        concat!(
            "## Events\n",
            "- [ ] #task **1300-1400** Review ^review\n",
            "## Pomodoros\n",
            "- [x] (**1250-1310** [t:: 20m]) — BOB\n",
            "- [x] (**1315-1315** [t:: 0m]) — QUESTION\n",
            "- [ ] () — MEET\n",
            "  - [[#^review]]\n",
        ),
    );
    check_promise(&vault, &day, "2026-11-29 13:15:00", "(**1310-1400**");
}

#[test]
fn start_now_promises_off_clock_meet_run() {
    // Off-clock MEET: the interval matches the run; only the clock key differs.
    // Gap Time is clock-blind, so the promised gap still matches the ledger.
    let temp = TempDir::new("bob-cli-start-now-offclock-meet");
    let vault = temp.path().join("vault");
    let day = vault.join("2026/20261129.md");
    write_file(
        &day,
        concat!(
            "## Events\n",
            "- [ ] #task **1000-1030** Standup #offclock ^standup\n",
            "## Pomodoros\n",
            "- [x] (0800-0830 [t:: 30m]) — BUILD\n",
            "- [ ] () — MEET\n",
            "  - [[#^standup]]\n",
        ),
    );
    check_promise(&vault, &day, "2026-11-29 09:03:00", "(**1000-1030** [off::");
}

#[test]
fn start_now_promises_default_fit_before_event() {
    // Uncounted fresh start whose default 25m would run into the next event:
    // the writer fits before it, so the projection must too.
    let temp = TempDir::new("bob-cli-start-now-default-fit");
    let vault = temp.path().join("vault");
    let day = vault.join("2026/20261129.md");
    write_file(
        &day,
        concat!(
            "## Events\n",
            "- [ ] #task **0920-1000** Deep work ^deep\n",
            "## Pomodoros\n",
            "- [x] (0800-0830 [t:: 30m]) — BUILD\n",
            "- [ ] () — LATER\n",
        ),
    );
    // 09:03 ceil 09:05 with a 09:20 event ahead fits to 09:05–09:20 (15m).
    check_promise(&vault, &day, "2026-11-29 09:03:00", "(**0905-0920**");
}
