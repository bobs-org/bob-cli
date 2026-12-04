//! Gap Note follow behavior during task reconciliation.

use crate::support::*;
use std::fs;

fn run_reconcile(
    vault: &std::path::Path,
    daily: &std::path::Path,
    now: &str,
    format: &str,
    dry_run: bool,
) -> std::process::Output {
    let mut command = bob_command();
    command
        .args(["task", "reconcile", "--format", format, "-r", "0"])
        .arg("--bob-dir")
        .arg(vault)
        .env("BOB_DAY_FILE", daily)
        .env("BOB_NOW", now)
        .env("BOB_CONFIG_FILE", vault.join("bob.yml"))
        .env("XDG_STATE_HOME", vault.join("state"));
    if dry_run {
        command.arg("--dry-run");
    }
    command.output().expect("run task reconcile")
}

fn write_config(vault: &std::path::Path) {
    write_file(&vault.join("bob.yml"), "timezone: UTC\n");
}

fn screenshot_ledger() -> &'static str {
    concat!(
        "# Daily\n\n",
        "## Pomodoros\n\n",
        "- [x] (**1100-1155** [t:: 55m]) — BUILD\n",
        "- [x] (**1155-1210** [t:: 15m]) — READ\n",
        "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
        "\n## Gaps\n\n",
        "- **1155** More procrastinating and some bathroom time\n",
    )
}

#[test]
fn reconcile_repairs_the_screenshot_gap_note_and_is_idempotent() {
    let temp = TempDir::new("bob-cli-reconcile-gap-note-ledger");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260716.md");
    write_config(&vault);
    write_file(&daily, screenshot_ledger());

    let original = fs::read(&daily).expect("original daily bytes");
    let dry = run_reconcile(&vault, &daily, "2026-07-16 14:00", "json", true);
    assert_success(&dry);
    let dry_json: serde_json::Value =
        serde_json::from_slice(stdout(&dry).trim().as_bytes())
            .expect("dry-run JSON");
    let moved = dry_json["gap_notes_moved"]
        .as_array()
        .expect("gap note moves");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0]["from"], "11:55");
    assert_eq!(moved[0]["at"], "12:10");
    assert_eq!(
        moved[0]["text"],
        "More procrastinating and some bathroom time"
    );
    assert_eq!(moved[0]["start"], "12:10");
    assert_eq!(moved[0]["end"], "13:00");
    assert_eq!(moved[0]["minutes"], 50);
    assert_eq!(moved[0]["open"], false);
    assert_eq!(moved[0]["basis"], "ledger");
    assert_eq!(
        fs::read(&daily).unwrap(),
        original,
        "dry-run writes nothing"
    );

    let human =
        run_reconcile(&vault, &daily, "2026-07-16 14:00", "human", true);
    assert_success(&human);
    assert!(
        stdout(&human).contains(
            "◦ would move gap note 11:55 → 12:10 · More procrastinating and some bathroom time (ledger)"
        ),
        "human output:\n{}",
        stdout(&human)
    );

    // The structural write must pass the normal quiet period. Make the
    // fixture old enough to apply without weakening that guard.
    touch_mtime_offset(&daily, -3600);
    let applied =
        run_reconcile(&vault, &daily, "2026-07-16 14:00", "json", false);
    assert_success(&applied);
    let applied_json: serde_json::Value =
        serde_json::from_slice(stdout(&applied).trim().as_bytes())
            .expect("applied JSON");
    assert_eq!(applied_json["gap_notes_moved"][0]["basis"], "ledger");
    let after = fs::read_to_string(&daily).expect("updated daily");
    assert!(after
        .contains("- **1210** More procrastinating and some bathroom time"));

    let second =
        run_reconcile(&vault, &daily, "2026-07-16 14:00", "json", true);
    assert_success(&second);
    let second_json: serde_json::Value =
        serde_json::from_slice(stdout(&second).trim().as_bytes())
            .expect("second-run JSON");
    assert!(second_json["gap_notes_moved"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn reconcile_publishes_the_next_future_open_timed_row_start() {
    let temp = TempDir::new("bob-cli-reconcile-gap-note-boundary");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260716.md");
    write_config(&vault);
    write_file(
        &daily,
        concat!(
            "# Daily\n\n",
            "## Pomodoros\n\n",
            "- [x] (**1200-1230** [t:: 30m]) — BUILD\n",
            "- [ ] (**1400-1500**) — FUTURE\n",
            "\n## Gaps\n\n",
            "- **1215** A note covered by the earlier session\n",
        ),
    );

    let output =
        run_reconcile(&vault, &daily, "2026-07-16 13:30", "json", true);
    assert_success(&output);
    let result: serde_json::Value =
        serde_json::from_slice(stdout(&output).trim().as_bytes())
            .expect("reconcile JSON");
    assert_eq!(result["next_boundary"], "2026-07-16T14:00:00Z");
}

#[test]
fn settled_meet_moves_a_gap_note_on_the_write_basis() {
    let temp = TempDir::new("bob-cli-reconcile-gap-note-settled");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260716.md");
    write_config(&vault);
    write_file(
        &daily,
        concat!(
            "# Daily\n\n",
            "## Events\n\n",
            "- [*] #task **1200-1210** Lunch #offclock [type:: MEET] ^lunch\n",
            "\n## Pomodoros\n\n",
            "- [x] (**0900-1000** [t:: 60m]) — BUILD\n",
            "- [ ] () — MEET\n",
            "  - [[#^lunch]]\n",
            "\n## Gaps\n\n",
            "- **1200** Lunch\n",
        ),
    );
    touch_mtime_offset(&daily, -3600);

    let output =
        run_reconcile(&vault, &daily, "2026-07-16 12:40", "json", false);
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_slice(stdout(&output).trim().as_bytes())
            .expect("settled reconcile JSON");
    assert_eq!(json["settled"].as_array().unwrap().len(), 1);
    assert_eq!(json["gap_notes_moved"].as_array().unwrap().len(), 1);
    assert_eq!(json["gap_notes_moved"][0]["from"], "12:00");
    assert_eq!(json["gap_notes_moved"][0]["at"], "12:10");
    assert_eq!(json["gap_notes_moved"][0]["basis"], "write");
    let after = fs::read_to_string(&daily).expect("daily after settlement");
    assert!(after.contains("- **1210** Lunch"), "{after}");
}

#[test]
fn reconcile_agrees_mid_gap_owned_destination_is_not_movable() {
    let temp = TempDir::new("bob-cli-reconcile-gap-note-mid-owned");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260716.md");
    write_config(&vault);
    write_file(
        &daily,
        concat!(
            "# Daily\n\n",
            "## Pomodoros\n\n",
            "- [x] (**0800-0900** [t:: 60m]) — MEET\n",
            "- [x] (**1100-1200** [t:: 60m]) — BUILD\n",
            "\n## Gaps\n\n",
            "- **0830** covered\n",
            "- **0930** owns head\n",
        ),
    );

    let output =
        run_reconcile(&vault, &daily, "2026-07-16 14:00", "json", true);
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_slice(stdout(&output).trim().as_bytes())
            .expect("mid-gap reconcile JSON");
    assert!(
        json["gap_notes_moved"].as_array().unwrap().is_empty(),
        "a destination gap with a later pin owns its head: {json}"
    );
}

#[test]
fn reconcile_leaves_unprovable_covered_gap_notes_and_respects_quiet_period() {
    let temp = TempDir::new("bob-cli-reconcile-gap-note-unproven");
    let vault = temp.path().join("vault");
    let daily = vault.join("2026/20260716.md");
    write_config(&vault);
    write_file(
        &daily,
        concat!(
            "# Daily\n\n",
            "## Pomodoros\n\n",
            "- [x] (**1100-1230** [t:: 90m]) — BUILD\n",
            "- [x] (**1200-1210** [off:: 10m]) — MEET\n",
            "- [x] (**1300-1330** [t:: 30m]) — BUILD\n",
            "\n## Gaps\n\n",
            "- **1155** Unattributed edit\n",
        ),
    );
    let original = fs::read(&daily).expect("original daily");

    let unprovable =
        run_reconcile(&vault, &daily, "2026-07-16 14:00", "json", true);
    assert_success(&unprovable);
    let unprovable_json: serde_json::Value =
        serde_json::from_slice(stdout(&unprovable).trim().as_bytes())
            .expect("unprovable JSON");
    assert!(unprovable_json["gap_notes_moved"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(fs::read(&daily).unwrap(), original);

    // A proven move is a structural daily-note write and must defer while
    // the existing quiet-period guard sees a future modification time.
    write_file(&daily, screenshot_ledger());
    touch_mtime_offset(&daily, 3600);
    let quiet =
        run_reconcile(&vault, &daily, "2026-07-16 14:00", "json", false);
    assert_eq!(quiet.status.code(), Some(1), "{}", format_output(&quiet));
    let quiet_json: serde_json::Value =
        serde_json::from_slice(stdout(&quiet).trim().as_bytes())
            .expect("quiet-period JSON");
    assert_eq!(quiet_json["reason"], "quiet_period");
    assert_eq!(fs::read(&daily).unwrap(), screenshot_ledger().as_bytes());
}
