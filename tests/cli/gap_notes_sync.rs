//! `bob gaps sync` empty-bullet planner.

use crate::support::*;
use serde_json::Value;
use std::process::Output;

const NOW: &str = "2026-12-02 12:30:00";

fn vault() -> TempDir {
    let vault = TempDir::new("bob-cli-gap-notes-sync");
    write_file(
        &vault
            .path()
            .join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{"taskFormat":"dataview","globalFilter":"#task"}"##,
    );
    let config = vault.path().join("bob-config.yml");
    write_file(&config, "timezone: America/New_York\n");
    vault
}

fn write_day(root: &std::path::Path, date: &str, body: &str) {
    let compact = date.replace('-', "");
    write_file(
        &root.join(format!("{}/{compact}.md", &date[..4])),
        &format!("# {date}\n\n{body}"),
    );
}

fn run(vault: &std::path::Path, args: &[&str]) -> Output {
    bob_command()
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", vault.join("bob-config.yml"))
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob")
}

fn parse_json(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).expect("valid JSON")
}

fn two_session_body() -> &'static str {
    "## Pomodoros\n\n\
     - [x] (**0800-0830** [t:: 30m]) — A\n\
     - [x] (**1000-1030** [t:: 30m]) — B\n"
}

fn day_file(root: &std::path::Path, date: &str) -> std::path::PathBuf {
    let compact = date.replace('-', "");
    root.join(format!("{}/{compact}.md", &date[..4]))
}

#[test]
fn sync_creates_section_and_is_idempotent() {
    let vault = vault();
    write_day(vault.path(), "2026-12-02", two_session_body());
    let output = run(vault.path(), &["gaps", "sync", "-f", "json"]);
    assert_success(&output);
    let report = parse_json(&output);
    assert_eq!(report["ok"], true);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["dry_run"], false);
    assert_eq!(report["days"][0]["changed"], true);
    assert_eq!(report["days"][0]["added"][0]["at"], "08:30");
    assert_eq!(report["days"][0]["added"][0]["start"], "08:30");
    assert_eq!(report["days"][0]["added"][0]["end"], "10:00");
    assert_eq!(report["days"][0]["added"][0]["minutes"], 90);
    assert!(report["days"][0]["pruned"].as_array().unwrap().is_empty());
    let body = std::fs::read_to_string(day_file(vault.path(), "2026-12-02"))
        .expect("read day");
    assert!(body.contains("- **0830**"), "{body}");

    let again = run(vault.path(), &["gaps", "sync", "-f", "json"]);
    assert_success(&again);
    let report = parse_json(&again);
    assert_eq!(report["days"][0]["changed"], false);
    assert!(report["days"][0]["added"].as_array().unwrap().is_empty());
    assert!(report["days"][0]["pruned"].as_array().unwrap().is_empty());
}

#[test]
fn dry_run_previews_without_writing() {
    let vault = vault();
    write_day(vault.path(), "2026-12-02", two_session_body());
    let output = run(vault.path(), &["gaps", "sync", "-d", "-f", "json"]);
    assert_success(&output);
    let report = parse_json(&output);
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["days"][0]["changed"], true);
    let body = std::fs::read_to_string(day_file(vault.path(), "2026-12-02"))
        .expect("read day");
    assert!(!body.contains("## Gaps"), "{body}");
}

#[test]
fn tracking_off_prunes_childless_only() {
    let vault = vault();
    write_file(
        &vault.path().join("bob-config.yml"),
        "timezone: America/New_York\ngaps:\n  track_empty: false\n",
    );
    write_day(
        vault.path(),
        "2026-12-02",
        &format!("{}\n## Gaps\n\n- **0830**\n", two_session_body()),
    );
    let output = run(vault.path(), &["gaps", "sync", "-f", "json"]);
    assert_success(&output);
    let report = parse_json(&output);
    assert!(report["days"][0]["added"].as_array().unwrap().is_empty());
    assert_eq!(report["days"][0]["pruned"][0]["at"], "08:30");
    assert_eq!(report["days"][0]["pruned"][0]["reason"], "untracked");
    let body = std::fs::read_to_string(day_file(vault.path(), "2026-12-02"))
        .expect("read day");
    assert!(!body.contains("## Gaps"), "{body}");
}

#[test]
fn missing_today_is_no_daily_note() {
    let vault = vault();
    let output = run(vault.path(), &["gaps", "sync", "-f", "json"]);
    assert_eq!(output.status.code(), Some(2));
    let report = parse_json(&output);
    assert_eq!(report["ok"], false);
    assert_eq!(report["error"]["code"], "no_daily_note");
}

#[test]
fn range_skips_missing_days() {
    let vault = vault();
    write_day(vault.path(), "2026-12-01", two_session_body());
    let output = run(
        vault.path(),
        &["gaps", "sync", "-r", "2026-12-01..2026-12-02", "-f", "json"],
    );
    assert_success(&output);
    let report = parse_json(&output);
    assert_eq!(report["days"].as_array().unwrap().len(), 1);
    assert_eq!(report["days"][0]["date"], "2026-12-01");
}

#[test]
fn invalid_track_empty_exits_2_naming_the_key() {
    let vault = vault();
    write_file(
        &vault.path().join("bob-config.yml"),
        "timezone: America/New_York\ngaps:\n  track_empty: banner\n",
    );
    write_day(vault.path(), "2026-12-02", two_session_body());
    let output = run(vault.path(), &["gaps", "sync"]);
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert!(err.contains("gaps.track_empty"), "{err}");
}

#[test]
fn check_offers_sync_as_the_stale_childless_fix() {
    let vault = vault();
    write_day(
        vault.path(),
        "2026-12-01",
        "## Pomodoros\n\n\
         - [x] (**0800-0900** [t:: 60m]) — BUILD\n\
         - [x] (**1000-1100** [t:: 60m]) — BUILD\n\n\
         ## Gaps\n\n\
         - **0830**\n",
    );
    let check = run(
        vault.path(),
        &["gaps", "check", "-D", "2026-12-01", "-f", "json"],
    );
    assert_success(&check);
    let report = parse_json(&check);
    let finding = &report["days"][0]["findings"][0];
    assert_eq!(finding["code"], "stale_empty");
    assert_eq!(finding["fix"], "bob gaps sync -D 2026-12-01");
}
