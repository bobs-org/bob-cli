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

#[test]
fn check_and_list_agree_mid_gap_owned_destination_is_not_movable() {
    let vault = vault();
    let body = concat!(
        "## Pomodoros\n\n",
        "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
        "- [x] (**1100-1200** [t:: 60m]) — BUILD\n\n",
        "## Gaps\n\n",
        "- **0830** covered\n",
        "- **0930** owns head\n",
    );
    write_day(vault.path(), "2026-12-01", body);
    let check = run(
        vault.path(),
        &["gaps", "check", "-D", "2026-12-01", "-f", "json"],
    );
    assert_eq!(check.status.code(), Some(1));
    let report = parse_json(&check);
    let finding = report["days"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["at"] == "08:30")
        .expect("covered 08:30 finding");
    assert_eq!(finding["code"], "covered");
    assert!(finding.get("move_to").is_none(), "{finding}");
    assert!(
        finding["fix"]
            .as_str()
            .is_some_and(|fix| fix.contains("-a 0830 -c")),
        "covered without a proven move clears: {finding}"
    );

    let list = run(
        vault.path(),
        &["gaps", "list", "-D", "2026-12-01", "-f", "json"],
    );
    assert_success(&list);
    let list_report = parse_json(&list);
    let covered = list_report["covered"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["at"] == "08:30")
        .expect("covered 08:30 entry");
    assert!(covered.get("move_to").is_none(), "{covered}");
}

#[test]
fn move_preserves_authored_bytes_with_noncanonical_spacing() {
    let vault = vault();
    let date = "2026-12-01";
    let body = "## Pomodoros\n\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [x] (**1100-1200** [t:: 60m]) — BUILD\n\n## Gaps\n\n- **8:30**  coffee  \n  - oat milk\n- **1115** lunch";
    write_day(vault.path(), date, body);
    let path = vault.path().join("2026/20261201.md");
    let before = std::fs::read_to_string(&path).expect("read day");
    assert!(!before.ends_with('\n'), "fixture has no final newline");

    let moved = run(
        vault.path(),
        &[
            "gaps", "note", "-D", date, "-a", "0830", "-m", "0900", "-f",
            "json",
        ],
    );
    assert_success(&moved);
    let after = std::fs::read_to_string(&path).expect("read day");
    assert!(
        after.contains("- **0900**  coffee  \n  - oat milk"),
        "suffix spacing and children travel byte for byte:\n{after}"
    );
    assert!(
        !after.ends_with('\n'),
        "original missing final newline is preserved:\n{after:?}"
    );
    assert!(!after.contains("- **0830**") && !after.contains("- **8:30**"));
    assert!(after.contains("- **1115** lunch"));
}

#[test]
fn check_fix_with_spaced_vault_targets_only_the_inspected_row() {
    let base = vault();
    let spaced = base.path().join("vault with spaces");
    std::fs::create_dir_all(&spaced).expect("spaced vault dir");
    write_file(
        &spaced.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{"taskFormat":"dataview","globalFilter":"#task"}"##,
    );
    write_file(
        &spaced.join("bob-config.yml"),
        "timezone: America/New_York\n",
    );
    let body = movable_body("");
    write_day(&spaced, "2026-12-01", &body);

    let output = bob_command()
        .args([
            "gaps",
            "check",
            "-b",
            &spaced.to_string_lossy(),
            "-D",
            "2026-12-01",
            "-f",
            "json",
        ])
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", spaced.join("bob-config.yml"))
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob");
    assert_eq!(output.status.code(), Some(1));
    let report: Value =
        serde_json::from_str(stdout(&output).trim()).expect("valid JSON");
    let finding = &report["days"][0]["findings"][0];
    let fix = finding["fix"].as_str().expect("fix command");
    assert!(
        fix.contains("-b '") && fix.contains("vault with spaces"),
        "spaced vault is shell-quoted in the fix: {fix}"
    );
    assert!(
        fix.contains("-D 2026-12-01") && fix.contains("-a 0830 -m 0900"),
        "fix keeps the date qualification and exact pins: {fix}"
    );

    let path = spaced.join("2026/20261201.md");
    let before = std::fs::read_to_string(&path).expect("read day");
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "{} gaps note -b '{}' -D 2026-12-01 -a 0830 -m 0900",
            env!("CARGO_BIN_EXE_bob"),
            spaced.to_string_lossy().replace('\'', "'\\''")
        ))
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", spaced.join("bob-config.yml"))
        .env("NO_COLOR", "1")
        .status()
        .expect("run fix through sh");
    assert!(status.success());
    let after = std::fs::read_to_string(&path).expect("read day");
    assert!(after.contains("- **0900** procrastinating"), "{after}");
    assert!(!after.contains("- **0830** procrastinating"), "{after}");
    assert!(
        after.contains("keep this detail"),
        "the fix keeps the moved row's children:\n{before}\n{after}"
    );
}

#[test]
fn check_duplicate_and_later_section_rows_offer_no_destructive_fix() {
    let vault = vault();
    let body = concat!(
        "## Pomodoros\n\n",
        "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
        "- [x] (**1100-1200** [t:: 60m]) — BUILD\n\n",
        "## Gaps\n\n",
        "- **0830** first\n",
        "- **0830** duplicate\n",
        "\n## Gaps\n\n",
        "- **0845** later section\n",
    );
    write_day(vault.path(), "2026-12-01", body);
    let output = run(
        vault.path(),
        &["gaps", "check", "-D", "2026-12-01", "-f", "json"],
    );
    assert_eq!(output.status.code(), Some(1));
    let report = parse_json(&output);
    let findings = report["days"][0]["findings"].as_array().unwrap();
    let duplicate_rows = findings
        .iter()
        .filter(|finding| {
            (finding["line"] == 10 || finding["line"] == 11)
                && finding["code"] == "covered"
        })
        .collect::<Vec<_>>();
    assert!(
        duplicate_rows.len() == 2,
        "duplicate rows are reported: {findings:?}"
    );
    for finding in &duplicate_rows {
        assert!(
            finding.get("fix").is_none_or(|fix| fix.is_null()),
            "duplicate rows offer no destructive fix: {finding}"
        );
        assert!(
            finding["message"]
                .as_str()
                .is_some_and(|message| message.contains("by hand")),
            "duplicate rows get hand-edit guidance: {finding}"
        );
    }
    let later = findings
        .iter()
        .find(|finding| finding["line"] == 15)
        .expect("later-section row");
    assert!(
        later.get("fix").is_none_or(|fix| fix.is_null()),
        "later-section rows offer no destructive fix: {later}"
    );
    assert!(
        later["message"]
            .as_str()
            .is_some_and(|message| message.contains("by hand")),
        "later-section rows get hand-edit guidance: {later}"
    );
}

/// Agents cannot request agents: a Gap Note that adds an `#agent` family
/// tag refuses under an agent signature, dry runs included; Bryan's note
/// lands, and an agent may still clear it or write an untagged note.
#[test]
fn note_refuses_agent_request_tags_for_an_agent() {
    let vault = vault();
    write_file(
        &vault.path().join("bob-config.yml"),
        "timezone: America/New_York\nagent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
    );
    let date = "2026-12-01";
    write_day(
        vault.path(),
        date,
        "## Pomodoros\n\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [x] (**1100-1200** [t:: 60m]) — BUILD\n",
    );
    let path = vault.path().join("2026/20261201.md");
    let before = std::fs::read_to_string(&path).unwrap();
    let note = |args: &[&str], agent: Option<&str>| {
        let mut command = bob_command();
        command
            .args(["gaps", "note", "-D", date, "-a", "0930", "-f", "json"])
            .args(args)
            .env("BOB_DIR", vault.path())
            .env("BOB_NOW", NOW)
            .env("BOB_CONFIG_FILE", vault.path().join("bob-config.yml"))
            .env("HOSTNAME", "apollo")
            .env("NO_COLOR", "1");
        match agent {
            Some(name) => command.env("BOB_TEST_AGENT_NAME", name),
            None => command.env_remove("BOB_TEST_AGENT_NAME"),
        };
        command.output().expect("run bob gaps note")
    };

    for args in [
        &["-d", "--", "fix the build #agent"][..],
        &["--", "fix the build #agent"][..],
    ] {
        let output = note(args, Some("worker.7"));
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let report = parse_json(&output);
        assert_eq!(report["error"]["code"], "agent_request_refused");
        assert_eq!(
            report["error"]["message"],
            "agents cannot request agents — ask Bryan to add `#agent`"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    // Bryan's own note carries the tag.
    assert_success(&note(&["--", "fix the build #agent"], None));
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("- **0930** fix the build #agent"));
    // An agent may clear it (a removal) and write an untagged note.
    assert_success(&note(&["-c"], Some("worker.7")));
    assert!(!std::fs::read_to_string(&path).unwrap().contains("#agent"));
    assert_success(&note(&["--", "lunch"], Some("worker.7")));
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("- **0930** lunch"));
}
