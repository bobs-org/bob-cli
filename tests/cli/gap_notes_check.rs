//! `bob gaps check` and the explicit note move command.

use crate::support::*;
use serde_json::Value;
use std::process::Output;

const NOW: &str = "2026-12-02 12:30:00";

fn vault() -> TempDir {
    let vault = TempDir::new("bob-cli-gap-notes-check");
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

fn movable_body(extra_gap_note: &str) -> String {
    format!(
        "## Pomodoros\n\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [x] (**1100-1200** [t:: 60m]) — BUILD\n\n## Gaps\n\n- **0830** procrastinating and some bathroom time\n  - keep this detail\n{extra_gap_note}"
    )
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

#[test]
fn check_clean_and_warning_only_reports_use_the_expected_exit_codes() {
    let vault = vault();
    write_day(
        vault.path(),
        "2026-12-02",
        "## Pomodoros\n\n\
         - [x] (**0800-0900** [t:: 60m]) — MEET\n\
         - [x] (**1000-1100** [t:: 60m]) — BUILD\n\n\
         ## Gaps\n\n\
         - **0900** breakfast\n",
    );
    let clean = run(vault.path(), &["gaps", "check", "-f", "json"]);
    assert_success(&clean);
    let report = parse_json(&clean);
    assert_eq!(report["ok"], true);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["counts"]["days_checked"], 1);
    assert_eq!(report["counts"]["errors"], 0);
    assert!(report["days"][0]["findings"].as_array().unwrap().is_empty());

    write_day(
        vault.path(),
        "2026-12-02",
        "## Pomodoros\n\n\
         - [x] (**0800-0900** [t:: 60m]) — MEET\n\n\
         ## Gaps\n\n\
         - **1300** future note\n",
    );
    let warning = run(vault.path(), &["gaps", "check", "-f", "json"]);
    assert_success(&warning);
    let report = parse_json(&warning);
    assert_eq!(report["ok"], true);
    assert_eq!(report["counts"]["warnings"], 1);
    assert_eq!(report["days"][0]["findings"][0]["code"], "future");
    assert_eq!(report["days"][0]["findings"][0]["severity"], "warning");
}

#[test]
fn check_reports_a_proven_move_with_session_and_exact_fix() {
    let vault = vault();
    write_day(vault.path(), "2026-12-01", &movable_body(""));
    let output = run(
        vault.path(),
        &["gaps", "check", "-D", "2026-12-01", "-f", "json"],
    );
    assert_eq!(output.status.code(), Some(1));
    let report = parse_json(&output);
    let finding = &report["days"][0]["findings"][0];
    assert_eq!(finding["code"], "covered");
    assert_eq!(finding["severity"], "error");
    assert_eq!(finding["line"], 10);
    assert_eq!(finding["at"], "08:30");
    assert_eq!(finding["session"]["name"], "MEET");
    assert_eq!(finding["session"]["start"], "08:00");
    assert_eq!(finding["session"]["end"], "09:00");
    assert_eq!(finding["move_to"]["at"], "09:00");
    assert_eq!(finding["move_to"]["start"], "09:00");
    assert_eq!(finding["move_to"]["end"], "11:00");
    assert_eq!(finding["move_to"]["minutes"], 120);
    assert_eq!(finding["move_to"]["open"], false);
    assert_eq!(
        finding["fix"],
        "bob gaps note -D 2026-12-01 -a 0830 -m 0900"
    );
    assert_eq!(report["counts"]["movable"], 1);

    let human = run(vault.path(), &["gaps", "check", "-D", "2026-12-01"]);
    assert_eq!(human.status.code(), Some(1));
    let text = stdout(&human);
    assert!(
        text.contains("covered by MEET 08:00–09:00 → moves to 09:00"),
        "{text}"
    );
    assert!(
        text.contains("bob gaps note -D 2026-12-01 -a 0830 -m 0900"),
        "{text}"
    );
}

#[test]
fn check_reports_unprovable_covered_outside_and_malformed_rows() {
    let vault = vault();
    let body = concat!(
        "## Pomodoros\n\n",
        "- [x] (**0800-1000** [t:: 120m]) — MEET\n",
        "- [x] (**1200-1300** [t:: 60m]) — BUILD\n\n",
        "## Gaps\n\n",
        "  - **1100** indented row-like text\n",
        "- **0830** old note\n",
        "- **1000** note already on the destination gap\n",
        "- **0700** before the span\n",
    );
    write_day(vault.path(), "2026-12-01", body);
    let output = run(
        vault.path(),
        &["gaps", "check", "-D", "2026-12-01", "-f", "json"],
    );
    assert_eq!(output.status.code(), Some(1));
    let report = parse_json(&output);
    let findings = report["days"][0]["findings"].as_array().unwrap();
    let covered = findings
        .iter()
        .find(|finding| finding["at"] == "08:30")
        .unwrap();
    assert_eq!(covered["code"], "covered");
    assert!(covered.get("move_to").is_none());
    assert_eq!(covered["fix"], "bob gaps note -D 2026-12-01 -a 0830 -c");
    assert!(findings
        .iter()
        .any(|finding| finding["code"] == "before_span"));
    assert!(findings.iter().any(|finding| finding["code"] == "indented"));
}

#[test]
fn check_range_includes_today_and_skips_days_without_daily_notes() {
    let vault = vault();
    write_day(
        vault.path(),
        "2026-12-01",
        "## Pomodoros\n\n\
         - [x] (**0900-1000** [t:: 60m]) — MEET\n\n\
         ## Gaps\n\n\
         - **0800** before the span\n",
    );
    write_day(
        vault.path(),
        "2026-12-02",
        "## Pomodoros\n\n\
         - [x] (**0800-0900** [t:: 60m]) — MEET\n\
         - [x] (**1000-1100** [t:: 60m]) — BUILD\n\n\
         ## Gaps\n\n\
         - **0900** breakfast\n",
    );
    let output = run(
        vault.path(),
        &[
            "gaps",
            "check",
            "-r",
            "2026-12-01..2026-12-02",
            "-f",
            "json",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let report = parse_json(&output);
    assert_eq!(report["counts"]["days_checked"], 2);
    assert_eq!(report["counts"]["days_with_findings"], 1);
    assert_eq!(report["days"][0]["date"], "2026-12-01");
    assert_eq!(report["days"][1]["date"], "2026-12-02");
    assert_eq!(report["days"][0]["findings"][0]["code"], "before_span");
    assert!(report["days"][1]["findings"].as_array().unwrap().is_empty());
}

#[test]
fn note_move_preserves_children_and_dry_run_only_previews() {
    let vault = vault();
    let date = "2026-12-01";
    let body = movable_body("");
    write_day(vault.path(), date, &body);
    let path = vault.path().join("2026/20261201.md");
    let before = std::fs::read_to_string(&path).unwrap();
    let dry_run = run(
        vault.path(),
        &[
            "gaps", "note", "-D", date, "-a", "0830", "-m", "0900", "-d", "-f",
            "json",
        ],
    );
    assert_success(&dry_run);
    let receipt = parse_json(&dry_run);
    assert_eq!(receipt["moved_from"], "08:30");
    assert_eq!(receipt["note"]["at"], "09:00");
    assert_eq!(receipt["dry_run"], true);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

    let moved = run(
        vault.path(),
        &[
            "gaps", "note", "-D", date, "-a", "0830", "-m", "0900", "-f",
            "json",
        ],
    );
    assert_success(&moved);
    let receipt = parse_json(&moved);
    assert_eq!(receipt["moved_from"], "08:30");
    assert_eq!(receipt["note"]["at"], "09:00");
    assert_eq!(
        receipt["note"]["text"],
        "procrastinating and some bathroom time"
    );
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("- **0900** procrastinating and some bathroom time\n  - keep this detail"));
    assert!(!after.contains("- **0830**"));
}

#[test]
fn note_move_reports_missing_taken_and_invalid_destination() {
    let vault = vault();
    write_day(
        vault.path(),
        "2026-12-01",
        &movable_body("- **1030** already noted\n"),
    );
    let missing = run(
        vault.path(),
        &[
            "gaps",
            "note",
            "-D",
            "2026-12-01",
            "-a",
            "0700",
            "-m",
            "0900",
            "-f",
            "json",
        ],
    );
    assert_eq!(missing.status.code(), Some(2));
    assert_eq!(parse_json(&missing)["error"]["code"], "gap_note_missing");

    let taken = run(
        vault.path(),
        &[
            "gaps",
            "note",
            "-D",
            "2026-12-01",
            "-a",
            "0830",
            "-m",
            "1030",
            "-f",
            "json",
        ],
    );
    assert_eq!(taken.status.code(), Some(2));
    assert_eq!(parse_json(&taken)["error"]["code"], "gap_note_pin_taken");

    let invalid = run(
        vault.path(),
        &[
            "gaps",
            "note",
            "-D",
            "2026-12-01",
            "-a",
            "0830",
            "-m",
            "1130",
            "-f",
            "json",
        ],
    );
    assert_eq!(invalid.status.code(), Some(2));
    assert_eq!(
        parse_json(&invalid)["error"]["code"],
        "gap_note_pin_covered"
    );
}

#[test]
fn list_shows_proven_move_hint_and_checker_help() {
    let vault = vault();
    write_day(vault.path(), "2026-12-01", &movable_body(""));
    let list = run(
        vault.path(),
        &["gaps", "list", "-D", "2026-12-01", "-f", "json"],
    );
    assert_success(&list);
    let report = parse_json(&list);
    assert_eq!(report["covered"][0]["move_to"]["at"], "09:00");

    let human = run(vault.path(), &["gaps", "list", "-D", "2026-12-01"]);
    assert_success(&human);
    assert!(stdout(&human).contains("→ 09:00"));
    assert!(stdout(&human).contains("bob gaps check explains and fixes these"));

    let help = run(vault.path(), &["gaps", "check", "--help"]);
    assert_success(&help);
    let text = stdout(&help);
    assert!(text.contains("Usage: bob gaps check"));
    assert!(text.contains("-D, --date"));
    assert!(text.contains("-r, --range"));
}
