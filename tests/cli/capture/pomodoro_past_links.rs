//! Existing-task lineups on `x=` past recordings.

use crate::support::*;
use std::fs;

const NOW: &str = "2026-11-04 09:13:00";

fn fixture(
    name: &str,
    tasks: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_file(
        &vault.join("work.md"),
        &format!("---\ntype: [[area]]\n---\n{tasks}"),
    );
    let day = vault.join("2026").join("20261104.md");
    write_file(
        &day,
        concat!(
            "## Pomodoros\n",
            "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
            "- [x] (**0830-0900** [t:: 30m]) — BUILD\n",
            "- [ ] () — LATER\n",
            "\t- [[work#^lunch]]\n",
        ),
    );
    (temp, vault, day)
}

fn capture_json(
    vault: &std::path::Path,
    day: &std::path::Path,
    draft: &str,
    dry_run: bool,
) -> serde_json::Value {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", day)
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json");
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command.arg("--").arg(draft).output().expect("run capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

#[test]
fn clock_pinned_past_lineup_attaches_without_moving_queued_task_and_stamps_off_clock(
) {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-links-off-clock",
        concat!("## Tasks\n", "- [ ] #task Lunch #off ^lunch\n",),
    );
    let before = fs::read_to_string(&day).expect("read original day");
    let draft = "x=5lunch~0800=* @work:lunch";
    let dry = capture_json(&vault, &day, draft, true);
    assert_eq!(
        dry["pomodoro_past"]["window"],
        serde_json::json!({"start": "0800", "end": "0825", "minutes": 25})
    );
    assert_eq!(dry["pomodoro_past"]["close"]["off_clock"], true);
    assert_eq!(fs::read_to_string(&day).expect("dry-run day"), before);

    let result = capture_json(&vault, &day, draft, false);
    assert_eq!(result["pomodoro_past"]["close"]["off_clock"], true);
    let after = fs::read_to_string(&day).expect("read result day");
    assert!(
        after.contains(
            "(**0800-0825** [off:: 25m]) — LUNCH\n\t- 🍅 [[work#^lunch]]"
        ),
        "recorded lineup and clock stamp missing:\n{after}"
    );
    assert!(
        after.contains("- [ ] () — LATER\n\t- [[work#^lunch]]"),
        "the previous queued placeholder must remain in place:\n{after}"
    );
}

#[test]
fn duplicate_routes_and_mixed_lineups_deduplicate_by_identity_and_work() {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-links-mixed",
        concat!(
            "## Tasks\n",
            "- [ ] #task Lunch #off ^lunch\n",
            "- [ ] #task Errands ^errands\n",
        ),
    );
    let result = capture_json(
        &vault,
        &day,
        "x=5meal~0800=* @work:lunch ^WORK:lunch @work:errands",
        false,
    );
    let close = &result["pomodoro_past"]["close"];
    assert_ne!(close["off_clock"], true, "mixed lineups count as Worked");
    let tasks = close["task_links"].as_array().expect("task links");
    assert_eq!(tasks.len(), 2, "duplicate identities collapse");
    assert_eq!(tasks[0]["block_id"], "lunch");
    assert_eq!(tasks[1]["block_id"], "errands");
    let day_text = fs::read_to_string(&day).expect("read day");
    assert!(
        day_text.contains("(**0800-0825** [t:: 25m]) — MEAL\n\t- 🍅 [[work#^lunch]]\n\t- 🍅 [[work#^errands]]"),
        "mixed lineup should be stamped Worked in typed order:\n{day_text}"
    );
}

#[test]
fn dropping_every_requested_link_stamps_the_recording_as_worked() {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-links-no-retained",
        "## Tasks\n- [ ] #task Lunch ^lunch\n",
    );
    let result =
        capture_json(&vault, &day, "x=5meal~0800=~1 @work:lunch", false);
    assert_ne!(
        result["pomodoro_past"]["close"]["off_clock"], true,
        "a recording with no retained links counts as Worked"
    );
    let day_text = fs::read_to_string(&day).expect("read day");
    assert!(
        day_text.contains(
            "(**0800-0825** [t:: 25m]) — MEAL\n- [x] (**0830-0900** [t:: 30m]) — BUILD"
        ),
        "the recording should be Worked and have no retained task link:\n{day_text}"
    );
}

#[test]
fn missing_link_target_rolls_back_the_whole_past_recording() {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-links-missing",
        "## Tasks\n- [ ] #task Lunch ^lunch\n",
    );
    let before = fs::read_to_string(&day).expect("read original day");
    let output = bob_command()
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", &day)
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x=5meal~0800=* @work:missing")
        .output()
        .expect("run capture");
    assert!(!output.status.success(), "missing task must refuse");
    assert!(
        format!("{}{}", stdout(&output), stderr(&output))
            .contains("no task with block ID ^missing"),
        "{}",
        format_output(&output)
    );
    assert_eq!(fs::read_to_string(&day).expect("day after refusal"), before);
    assert_eq!(
        fs::read_to_string(vault.join("work.md")).expect("tasks after refusal"),
        "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Lunch ^lunch\n"
    );
}

#[test]
fn past_record_human_output_names_worked_and_off_clock() {
    for (name, task, draft, expected) in [
        (
            "bob-cli-past-links-human-off",
            "## Tasks\n- [ ] #task Lunch #off ^lunch\n",
            "x=5meal~0800=* @work:lunch",
            "off-clock",
        ),
        (
            "bob-cli-past-links-human-worked",
            "## Tasks\n- [ ] #task Lunch ^lunch\n",
            "x=5meal~0800 @work:lunch",
            "Worked",
        ),
    ] {
        let (_temp, vault, day) = fixture(name, task);
        let output = bob_command()
            .env("BOB_NOW", NOW)
            .env("BOB_DAY_FILE", &day)
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("--dry-run")
            .arg("--")
            .arg(draft)
            .output()
            .expect("run human preview");
        assert_success(&output);
        assert!(
            stdout(&output).contains(expected),
            "{}",
            format_output(&output)
        );
    }
}
