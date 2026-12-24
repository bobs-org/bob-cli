//! TODO marks and counts in the JSON of `bob capture`.
//!
//! The library tests compare every mark with the detector. These pin the
//! exact JSON, and that nothing else a capture prints changes.

use crate::support::*;
use serde_json::{json, Value};
use std::{path::PathBuf, process::Output};

const NOW: &str = "2026-12-22 10:00:00";

fn vault(temp: &TempDir) -> (PathBuf, PathBuf) {
    let vault = temp.path().join("vault");
    write_toggle_task_settings(&vault);
    let day = vault.join("2026/20261222.md");
    write_file(&day, "## Pomodoros\n- [ ] () — WORK\n");
    write_file(
        &vault.join("work.md"),
        "- [ ] #task Ship it ^ship\n\t- TODO: pick a host\n",
    );
    (vault, day)
}

fn capture(temp: &TempDir, flags: &[&str], draft: &str) -> Output {
    let (vault, day) = vault(temp);
    let mut command = bob_command();
    command.arg("capture").arg("-b").arg(&vault).args(flags);
    let output = command
        .args(["--dry-run", "--", draft])
        .env("BOB_DAY_FILE", day)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", temp.path().join("none.yml"))
        .env("NO_COLOR", "1")
        .output()
        .expect("capture");
    assert_success(&output);
    output
}

fn preview(temp: &TempDir, draft: &str) -> Value {
    let output = capture(temp, &["-f", "json"], draft);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

#[test]
fn a_new_task_carries_marks_and_one_count() {
    let temp = TempDir::new("bob-cli-preview-todos-new");
    let json = preview(&temp, "Book it @work\n- TODO: pick `a` day");
    let rows = &json["preview_rows"];
    assert_eq!(rows[0]["todo"], json!({"count": 1, "armed": false}));
    assert!(rows[0].get("todo_marks").is_none(), "{json}");
    assert_eq!(
        rows[1],
        json!({
            "text": "\t- TODO: pick `a` day",
            "depth": 1,
            "role": "authored",
            "todo_marks": [
                {"header_range": [3, 8], "body_ranges": [[9, 13], [18, 21]]}
            ],
        })
    );
    assert!(json.get("task_blocks").is_none(), "{json}");
}

#[test]
fn an_edited_task_carries_them_on_its_card() {
    let temp = TempDir::new("bob-cli-preview-todos-edit");
    let json = preview(&temp, "@work+ship %o:agent\n- a note");
    let lines = &json["task_blocks"][0]["lines"];
    assert_eq!(lines[0]["change"], "changed");
    assert_eq!(lines[0]["todo"], json!({"count": 1, "armed": true}));
    assert_eq!(
        lines[1]["todo_marks"],
        json!([{"header_range": [3, 8], "body_ranges": [[9, 20]]}])
    );
    // The question counts the same marker, and asks as before.
    assert_eq!(json["agent_todo"]["total"], 1);
    assert_eq!(json["agent_todo"]["title"], "Arm #agent with 1 TODO?");
}

#[test]
fn the_terminal_shows_no_count() {
    let temp = TempDir::new("bob-cli-preview-todos-human");
    for draft in ["Book it @work\n- TODO: pick a day", "@work+ship\n- a note"] {
        let shown = stdout(&capture(&temp, &[], draft));
        assert!(!shown.contains("TODO 1"), "{shown}");
    }
}
