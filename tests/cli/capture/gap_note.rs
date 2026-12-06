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
        "2026-12-01 12:00:00",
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
    assert!(
        !day_after.lines().any(|line| line.trim() == "- **0900**"),
        "-g must not leave an empty bullet:\n{day_after}"
    );
}

#[test]
fn start_that_settles_a_gap_writes_an_empty_bullet() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-bullet-start",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [ ] () — BUILD\n",
    );
    // 12:00 is at the started row's start, so 09:00–12:00 is a
    // settled gap. 11:02 snaps the start forward to 11:05 and leaves
    // that stretch as the live tail, which the planner never stores.
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 12:00:00", &[], "=");
    assert_eq!(code, 0, "{json}");
    assert_eq!(json["gap_note"]["offer"]["pin"], "0900", "{json}");
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        day_after.lines().any(|line| line.trim() == "- **0900**"),
        "settled unnoted gap keeps a needs-note bullet:\n{day_after}"
    );
}

#[test]
fn dry_run_start_stages_the_empty_bullet_without_writing() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-bullet-dry",
        "## Pomodoros\n- [x] (**0800-0900** [t:: 60m]) — MEET\n- [ ] () — BUILD\n",
    );
    let before = fs::read_to_string(&day).expect("read day");
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 12:00:00", &["--dry-run"], "=");
    assert_eq!(code, 0, "{json}");
    assert!(json.get("gap_note").is_none(), "{json}");
    assert_eq!(fs::read_to_string(&day).expect("read day"), before);
}

#[test]
fn filling_an_empty_bullet_prunes_it_without_a_covered_warning() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-bullet-fill",
        concat!(
            "## Pomodoros\n",
            "- [x] (**1030-1130** [t:: 60m]) — WRITE\n",
            "- [x] (**1255-1320** [t:: 25m]) — BUILD\n",
            "## Gaps\n",
            "- **1130**\n",
        ),
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 13:30:00", &[], "x=~1130");
    assert_eq!(code, 0, "{json}");
    assert!(
        json.get("warnings").is_none_or(|warnings| warnings
            .as_array()
            .is_some_and(|items| items.iter().all(|warning| {
                warning.get("code").and_then(|code| code.as_str())
                    != Some("gap_note_covered")
            }))),
        "empty bullets prune silently: {json}"
    );
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        !day_after.lines().any(|line| line.trim() == "- **1130**"),
        "fill prunes the empty bullet:\n{day_after}"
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
fn partial_fill_moves_the_note_to_its_rest() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-follow",
        concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1155** [t:: 115m]) — MEET\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "## Gaps\n",
            "\n",
            "- **1155** More procrastinating and some bathroom time\n",
        ),
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 13:30:00", &[], "x=READ3~1155");
    assert_eq!(code, 0, "{json}");
    let moved = json["gap_note"]["moved"].as_array().expect("moved array");
    assert_eq!(moved.len(), 1, "{json}");
    assert_eq!(moved[0]["from"], "11:55", "{json}");
    assert_eq!(moved[0]["at"], "12:10", "{json}");
    assert_eq!(
        moved[0]["text"], "More procrastinating and some bathroom time",
        "{json}"
    );
    assert_eq!(moved[0]["start"], "12:10", "{json}");
    assert_eq!(moved[0]["end"], "13:00", "{json}");
    assert_eq!(moved[0]["minutes"], 50, "{json}");
    assert_eq!(moved[0]["open"], false, "{json}");
    assert!(
        json.get("warnings").is_none_or(|warnings| warnings
            .as_array()
            .is_some_and(Vec::is_empty)),
        "moved notes never warn: {json}"
    );
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        day_after.contains("- **1210** More procrastinating")
            && !day_after.contains("- **1155** More"),
        "note follows its stretch: {day_after}"
    );
}

#[test]
fn human_move_line_prints_after_success() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-follow-human",
        concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1155** [t:: 115m]) — MEET\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "## Gaps\n",
            "\n",
            "- **1155** lunch\n",
        ),
    );
    let (code, text) =
        capture_human(&vault, &day, "2026-12-01 13:30:00", &[], "x=READ3~1155");
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("◦ gap note 11:55 → 12:10 · lunch"), "{text}");
}

#[test]
fn chained_stack_walks_through_in_one_pass() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-stack",
        concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1155** [t:: 115m]) — MEET\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "## Gaps\n",
            "\n",
            "- **1155** stack\n",
        ),
    );
    let (code, json, _) = capture_json(
        &vault,
        &day,
        "2026-12-01 13:30:00",
        &[],
        "x=build2~1155 x=fix3",
    );
    assert_eq!(code, 0, "{json}");
    let moved = json["gap_note"]["moved"].as_array().expect("moved array");
    assert_eq!(moved.len(), 1, "{json}");
    assert_eq!(moved[0]["from"], "11:55", "{json}");
    assert_eq!(moved[0]["at"], "12:20", "{json}");
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        day_after.contains("- **1220** stack"),
        "stack walks through: {day_after}"
    );
}

#[test]
fn small_remainder_is_spent_and_warns() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-spent",
        concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1155** [t:: 115m]) — MEET\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "## Gaps\n",
            "\n",
            "- **1155** lunch\n",
        ),
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 12:57:00", &[], "x=READ~1155");
    assert_eq!(code, 0, "{json}");
    assert!(
        json.get("gap_note").is_none()
            || json["gap_note"].get("moved").is_none_or(|moved| moved
                .as_array()
                .is_some_and(Vec::is_empty)),
        "three minutes left stays spent: {json}"
    );
    let warnings = json["warnings"].as_array().expect("warnings");
    assert!(
        warnings
            .iter()
            .any(|warning| warning["code"] == "gap_note_covered"),
        "spent notes keep the covered warning: {json}"
    );
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        day_after.contains("- **1155** lunch"),
        "spent notes stay: {day_after}"
    );
}

#[test]
fn open_tail_continues_without_a_floor() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-tail",
        concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1210** [t:: 130m]) — MEET\n",
            "## Gaps\n",
            "\n",
            "- **1210** tail note\n",
        ),
    );
    let (code, json, _) =
        capture_json(&vault, &day, "2026-12-01 12:30:00", &[], "x=READ3~1210");
    assert_eq!(code, 0, "{json}");
    let moved = json["gap_note"]["moved"].as_array().expect("moved array");
    assert_eq!(moved.len(), 1, "{json}");
    assert_eq!(moved[0]["from"], "12:10", "{json}");
    assert_eq!(moved[0]["at"], "12:25", "{json}");
    assert_eq!(moved[0]["open"], true, "{json}");
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        day_after.contains("- **1225** tail note"),
        "tail continues: {day_after}"
    );
}

#[test]
fn dash_g_writes_while_a_move_lands() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-g-move",
        concat!(
            "## Pomodoros\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "## Gaps\n",
            "\n",
            "- **1155** breakfast\n",
        ),
    );
    let (code, json, _) = capture_json(
        &vault,
        &day,
        "2026-12-01 12:10:00",
        &["-g", "lunch"],
        "x=READ3",
    );
    assert_eq!(code, 0, "{json}");
    let gap = &json["gap_note"];
    assert_eq!(gap["written"]["at"], "09:00", "{json}");
    assert_eq!(gap["written"]["text"], "lunch", "{json}");
    let moved = gap["moved"].as_array().expect("moved array");
    assert_eq!(moved.len(), 1, "{json}");
    assert_eq!(moved[0]["from"], "11:55", "{json}");
    assert_eq!(moved[0]["at"], "12:10", "{json}");
    assert_eq!(moved[0]["text"], "breakfast", "{json}");
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        day_after.contains("- **1210** breakfast")
            && day_after.contains("- **0900** lunch"),
        "move and -g land together: {day_after}"
    );
    // The -g row sorts above the moved row, so both receipts must name
    // their rows in the final committed file.
    let line_of = |needle: &str| {
        day_after
            .lines()
            .position(|line| line == needle)
            .map(|index| index + 1)
            .expect("row present")
    };
    assert!(line_of("- **0900** lunch") < line_of("- **1210** breakfast"));
    assert_eq!(
        gap["written"]["line"],
        line_of("- **0900** lunch"),
        "{json}"
    );
    assert_eq!(moved[0]["line"], line_of("- **1210** breakfast"), "{json}");
}

#[test]
fn dry_run_reports_would_move_without_writing() {
    let (_temp, vault, day) = vault(
        "bob-cli-capture-gap-note-dry-move",
        concat!(
            "## Pomodoros\n",
            "- [x] (**1000-1155** [t:: 115m]) — MEET\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "## Gaps\n",
            "\n",
            "- **1155** lunch\n",
        ),
    );
    let before = fs::read_to_string(&day).expect("read day");
    let (code, json, _) = capture_json(
        &vault,
        &day,
        "2026-12-01 13:30:00",
        &["--dry-run"],
        "x=READ3~1155",
    );
    assert_eq!(code, 0, "{json}");
    assert!(json.get("gap_note").is_none(), "{json}");
    let after = fs::read_to_string(&day).expect("read day");
    assert_eq!(before, after, "dry runs write nothing");
    let (code, text) = capture_human(
        &vault,
        &day,
        "2026-12-01 13:30:00",
        &["--dry-run"],
        "x=READ3~1155",
    );
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("◦ would move gap note 11:55 → 12:10 · lunch"),
        "{text}"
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
