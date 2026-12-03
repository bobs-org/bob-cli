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
