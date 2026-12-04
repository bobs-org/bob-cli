//! Sorting closed Pomodoro rows through reconcile.

use crate::support::*;
use std::fs;

fn reconcile(
    vault: &std::path::Path,
    daily: &std::path::Path,
    dry: bool,
) -> std::process::Output {
    let mut command = bob_command();
    command
        .args(["task", "reconcile", "--format", "json", "--bob-dir"])
        .arg(vault)
        .env("BOB_DAY_FILE", daily)
        .env("BOB_NOW", "2026-07-16 12:00")
        .arg("-r")
        .arg("0");
    if dry {
        command.arg("--dry-run");
    }
    command.output().expect("run reconcile")
}

fn value(output: &std::process::Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "invalid reconcile JSON ({error}):\n{}",
            format_output(output)
        )
    })
}

#[test]
fn sorting_dry_run_live_write_and_second_run_are_reported() {
    let temp = TempDir::new("bob-cli-sort-pomodoros");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260716.md");
    let before = concat!(
        "# Daily\n\n",
        "## Pomodoros\n",
        "- [x] (**0830-0845** [off:: 15m]) — MEET\n",
        "  - 🍅 ~~[[#^meet]]~~\n",
        "- [x] (**0755-0820** [t:: 25m]) — READ\n",
        "  - note\n",
    );
    write_file(&daily, before);

    let dry = reconcile(&vault, &daily, true);
    assert_success(&dry);
    let planned = value(&dry);
    assert_eq!(planned["sorted_pomodoros"].as_array().unwrap().len(), 2);
    assert_eq!(planned["sorted_pomodoros"][0]["name"], "READ");
    assert_eq!(planned["sorted_pomodoros"][0]["span"], "0755-0820");
    assert_eq!(fs::read_to_string(&daily).unwrap(), before);

    touch_mtime_offset(&daily, -3600);
    let live = reconcile(&vault, &daily, false);
    assert_success(&live);
    let applied = value(&live);
    assert_eq!(applied["sorted_pomodoros"].as_array().unwrap().len(), 2);
    let after = fs::read_to_string(&daily).unwrap();
    assert!(
        after.find("0755-0820").unwrap() < after.find("0830-0845").unwrap()
    );

    let second = reconcile(&vault, &daily, false);
    assert_success(&second);
    assert!(value(&second)["sorted_pomodoros"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(fs::read_to_string(&daily).unwrap(), after);
}

#[test]
fn sorting_makes_new_neighbors_coalesce_in_the_same_run() {
    let temp = TempDir::new("bob-cli-sort-before-coalesce");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260716.md");
    let before = concat!(
        "# Daily\n\n",
        "## Pomodoros\n",
        "- [x] (**0905-0910** [t:: 5m]) — FIX\n",
        "  - 🍅 [[tasks#^b]]\n",
        "- [x] (**1000-1015** [off:: 15m]) — MEET\n",
        "  - 🍅 ~~[[#^meet]]~~\n",
        "- [x] (**0900-0905** [t:: 5m]) — FIX\n",
        "  - 🍅 [[tasks#^a]]\n",
    );
    write_file(&daily, before);
    write_file(
        &vault.join("tasks.md"),
        "- [ ] #task A ^a\n- [ ] #task B ^b\n",
    );

    let dry = reconcile(&vault, &daily, true);
    assert_success(&dry);
    let planned = value(&dry);
    assert_eq!(planned["sorted_pomodoros"].as_array().unwrap().len(), 3);
    let joins = planned["coalesced_pomodoros"].as_array().unwrap();
    assert_eq!(joins.len(), 1);
    assert_eq!(joins[0]["span"], "0900-0910");
    assert_eq!(fs::read_to_string(&daily).unwrap(), before);

    touch_mtime_offset(&daily, -3600);
    let live = reconcile(&vault, &daily, false);
    assert_success(&live);
    let applied = value(&live);
    assert_eq!(applied["sorted_pomodoros"].as_array().unwrap().len(), 3);
    assert_eq!(applied["coalesced_pomodoros"].as_array().unwrap().len(), 1);
    let after = fs::read_to_string(&daily).unwrap();
    assert!(after.contains("(**0900-0910** [t:: 10m]) — FIX"));
    assert_eq!(after.matches("— FIX").count(), 1);

    let second = reconcile(&vault, &daily, false);
    assert_success(&second);
    let no_op = value(&second);
    assert!(no_op["sorted_pomodoros"].as_array().unwrap().is_empty());
    assert!(no_op["coalesced_pomodoros"].as_array().unwrap().is_empty());
    assert_eq!(fs::read_to_string(&daily).unwrap(), after);
}

#[test]
fn sort_only_change_obeys_the_quiet_period() {
    let temp = TempDir::new("bob-cli-sort-pomodoros-quiet");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260716.md");
    let before = concat!(
        "## Pomodoros\n",
        "- [x] (**1000-1010** [off:: 10m]) — MEET\n",
        "- [x] (**0800-0810** [off:: 10m]) — MEET\n",
    );
    write_file(&daily, before);
    touch_mtime_offset(&daily, 3600);

    let live = reconcile(&vault, &daily, false);
    assert_eq!(live.status.code(), Some(1), "{}", format_output(&live));
    let planned = value(&live);
    assert_eq!(planned["reason"], "quiet_period");
    assert!(planned["deferred_files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|path| path.as_str().unwrap().contains("20260716.md")));
    assert_eq!(fs::read_to_string(&daily).unwrap(), before);
}
