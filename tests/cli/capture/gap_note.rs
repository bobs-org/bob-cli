//! Capture Gap Note offers, `-g/--gap-note`, covered warnings, and
//! the dim hint.

use crate::support::*;
use std::fs;

fn vault(
    name: &str,
    day_body: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    let day_file = vault.join("day.md");
    write_file(&day_file, day_body);
    write_file(&vault.join("mac_inbox.md"), "# Tasks\n");
    (temp, vault, day_file)
}

fn capture_json(
    vault: &std::path::Path,
    day: &std::path::Path,
    now: &str,
    extra: &[&str],
    text: &str,
) -> (i32, serde_json::Value, String) {
    let output = bob_command()
        .env("BOB_NOW", now)
        .env("BOB_DAY_FILE", day)
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .args(extra)
        .arg("--")
        .arg(text)
        .output()
        .expect("run bob capture");
    let stdout = stdout(&output);
    let json = serde_json::from_str(stdout.trim()).unwrap_or_else(|_| {
        panic!("capture JSON:\n{}", format_output(&output))
    });
    (
        output.status.code().unwrap_or(1),
        json,
        format!("{}{}", stdout, stderr(&output)),
    )
}

fn capture_human(
    vault: &std::path::Path,
    day: &std::path::Path,
    now: &str,
    extra: &[&str],
    text: &str,
) -> (i32, String) {
    let output = bob_command()
        .env("BOB_NOW", now)
        .env("BOB_DAY_FILE", day)
        .env("NO_COLOR", "1")
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .args(extra)
        .arg("--")
        .arg(text)
        .output()
        .expect("run bob capture");
    (
        output.status.code().unwrap_or(1),
        format!("{}{}", stdout(&output), stderr(&output)),
    )
}

#[test]
fn start_after_a_closed_session_offers_the_back_gap() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-start",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [ ] () — BUILD\n",
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 11:02:00", &[], "=");
    assert_eq!(code, 0, "{json}");
    let gap = &json["gap_note"];
    assert_eq!(gap["threshold_minutes"], 15, "{json}");
    assert_eq!(gap["offer"]["key"], "2026-12-01@0900", "{json}");
    assert_eq!(gap["offer"]["pin"], "0900");
    assert_eq!(gap["offer"]["start"], "09:00");
    assert_eq!(gap["offer"]["end"], "11:05");
    assert_eq!(gap["offer"]["minutes"], 125);
    assert_eq!(gap["offer"]["open"], false);
    assert!(gap["written"].is_null(), "{json}");
    assert!(
        gap["offer"]["display"]["hint"]
            .as_str()
            .unwrap()
            .contains("bob gaps note"),
        "{json}"
    );
}

#[test]
fn dry_run_omits_gap_note_even_when_a_real_run_would_offer() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-dry",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [ ] () — BUILD\n",
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 11:02:00", &["--dry-run"], "=");
    assert_eq!(code, 0, "{json}");
    assert!(json.get("gap_note").is_none(), "{json}");
}

#[test]
fn inbox_task_omits_gap_note() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-inbox",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n",
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 11:02:00", &[], "buy milk");
    assert_eq!(code, 0, "{json}");
    assert!(json.get("gap_note").is_none(), "{json}");
}

#[test]
fn unplaced_tail_record_offers_the_stretch_ending_at_its_start() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-tail",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n",
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 12:30:00", &[], "x=build");
    assert_eq!(code, 0, "{json}");
    let gap = &json["gap_note"];
    assert_eq!(gap["offer"]["pin"], "0900", "{json}");
    assert_eq!(gap["offer"]["start"], "09:00", "{json}");
    assert!(gap["written"].is_null(), "{json}");
}

#[test]
fn dash_g_writes_the_offered_pin_and_clears_the_offer() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-g",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [ ] () — BUILD\n",
    );
    let (code, json, _) = capture_json(
        &vault,
        &day,
        "2026-12-01 11:02:00",
        &["-g", "lunch"],
        "=",
    );
    assert_eq!(code, 0, "{json}");
    let gap = &json["gap_note"];
    assert!(gap["offer"].is_null(), "{json}");
    assert_eq!(gap["written"]["at"], "09:00", "{json}");
    assert_eq!(gap["written"]["text"], "lunch", "{json}");
    assert!(gap["written"]["line"].as_u64().unwrap() >= 1, "{json}");
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        day_after.contains("## Gaps") && day_after.contains("- **0900** lunch"),
        "{day_after}"
    );
}

#[test]
fn dash_g_without_an_offer_refuses_unasked() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-unasked",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n",
    );
    let (code, json, combined) = capture_json(
        &vault,
        &day,
        "2026-12-01 11:02:00",
        &["-g", "lunch"],
        "buy milk",
    );
    assert_eq!(code, 2, "{combined}");
    assert_eq!(json["ok"], false);
    assert_eq!(json["code"], "gap_note_unasked");
    assert!(
        json["error"]
            .as_str()
            .unwrap()
            .contains("no Gap Note offer"),
        "{json}"
    );
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        !day_after.contains("## Gaps"),
        "unasked -g must not write:\n{day_after}"
    );
}

#[test]
fn dash_g_empty_text_refuses_before_write() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-empty",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [ ] () — BUILD\n",
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 11:02:00", &["-g", "   "], "=");
    assert_eq!(code, 2, "{json}");
    assert_eq!(json["code"], "gap_note_empty");
}

#[test]
fn filling_a_noted_gap_warns_covered() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-covered",
        concat!(
            "## Pomodoros\n",
            "- [x] (**1030-1130** [t:: 60m]) — WRITE\n",
            "- [x] (**1255-1320** [t:: 25m]) — BUILD\n",
            "## Gaps\n",
            "- **1130** lunch\n",
        ),
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 13:30:00", &[], "x=~1130");
    assert_eq!(code, 0, "{json}");
    let warnings = json["warnings"].as_array().expect("warnings");
    let covered = warnings.iter().find(|warning| {
        warning.get("code").and_then(|code| code.as_str())
            == Some("gap_note_covered")
    });
    let covered =
        covered.unwrap_or_else(|| panic!("gap_note_covered in {json}"));
    assert!(
        covered["message"]
            .as_str()
            .unwrap()
            .contains("covers gap note \"lunch\""),
        "{covered}"
    );
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        day_after.contains("- **1130** lunch"),
        "covered notes stay: {day_after}"
    );
}

#[test]
fn human_success_prints_the_offer_hint() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-hint",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [ ] () — BUILD\n",
    );
    let (code, text) =
        capture_human(&vault, &day, "2026-12-01 11:02:00", &[], "=");
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("◦ gap 09:00–11:05") && text.contains("bob gaps note"),
        "{text}"
    );
}

#[test]
fn human_success_prints_the_written_receipt() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-receipt",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [ ] () — BUILD\n",
    );
    let (code, text) = capture_human(
        &vault,
        &day,
        "2026-12-01 11:02:00",
        &["-g", "lunch"],
        "=",
    );
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("◦ noted 09:00 · lunch"), "{text}");
    assert!(
        !text.contains("bob gaps note"),
        "written receipt replaces the offer hint:\n{text}"
    );
}

#[test]
fn note_prompt_off_is_silent_and_dash_g_is_unasked() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-off",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [ ] () — BUILD\n",
    );
    let config = _temp.path().join("config.yml");
    write_file(&config, "gaps:\n  note_prompt: off\n");
    let output = bob_command()
        .env("BOB_NOW", "2026-12-01 11:02:00")
        .env("BOB_DAY_FILE", &day)
        .env("BOB_CONFIG_FILE", &config)
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("=")
        .output()
        .expect("run capture with note_prompt off");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("json");
    assert!(json.get("gap_note").is_none(), "{json}");

    let refused = bob_command()
        .env("BOB_NOW", "2026-12-01 11:02:00")
        .env("BOB_DAY_FILE", &day)
        .env("BOB_CONFIG_FILE", &config)
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("-g")
        .arg("lunch")
        .arg("--")
        .arg("=")
        .output()
        .expect("run -g with note_prompt off");
    assert_eq!(
        refused.status.code(),
        Some(2),
        "{}",
        format_output(&refused)
    );
    let json: serde_json::Value =
        serde_json::from_str(stdout(&refused).trim()).expect("json");
    assert_eq!(json["code"], "gap_note_unasked");
}
