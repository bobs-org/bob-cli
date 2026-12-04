//! Pin ended off-clock meeting settlement across tick dirty-input gates.
//!
//! This test pins `decisions:ended-off-clock-events-settle` across s9.12's
//! gates. A gate may skip only when `next_boundary` covers the buffered end.

use crate::support::*;
use serde_json::Value;
use std::{fs, path::Path};

struct Fixture {
    temp: TempDir,
    daily: std::path::PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = TempDir::new("bob-cli-tick-time-boundaries");
        let vault = temp.path().join("vault");
        let daily = vault.join("2026/20261130.md");
        write_file(
            &daily,
            concat!(
                "# 2026-11-30\n\n",
                "## Events\n\n",
                "- [*] #task **1200-1300** Lunch #offclock [buffer:: +15m] [type:: MEET] ^lunch\n",
                "\n## Pomodoros\n\n",
                "- [ ] () — MEET\n",
                "  - [[#^lunch]]\n",
            ),
        );
        write_file(
            &temp.path().join("config.yml"),
            concat!(
                "timezone: UTC\n",
                "tick: {steps: {snooze: off, gcal: off, gmail: off, ",
                "gkeep: off, refs: off, projects: off, tidy: off}}\n",
            ),
        );
        Self { temp, daily }
    }

    fn command(&self, at: &str) -> std::process::Command {
        let mut command = bob_command();
        command
            .arg("tick")
            .env("BOB_CONFIG_FILE", self.temp.path().join("config.yml"))
            .env("BOB_DIR", self.temp.path().join("vault"))
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
            .env("BOB_NOW", at)
            .env("BOB_TICK_NOW", at)
            .env("TZ", "UTC")
            .env_remove("BOB_TICK_STEP_EXE")
            .arg("-f")
            .arg("json")
            .env("NO_COLOR", "1");
        command
    }

    fn tick(&self, at: &str) -> Value {
        let output = self.command(at).output().expect("run real bob tick");
        assert_success(&output);
        serde_json::from_slice(&output.stdout).expect("tick JSON")
    }
}

fn markdown_snapshot(root: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    fn visit(directory: &Path, files: &mut Vec<(std::path::PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(directory).expect("read vault directory") {
            let path = entry.expect("read vault entry").path();
            let kind = fs::symlink_metadata(&path).expect("stat vault entry");
            if kind.is_dir() {
                visit(&path, files);
            } else if kind.is_file()
                && path.extension().is_some_and(|extension| extension == "md")
            {
                files.push((
                    path.clone(),
                    fs::read(&path).expect("read Markdown snapshot"),
                ));
            }
        }
    }
    let mut files = Vec::new();
    visit(root, &mut files);
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}

fn assert_tasks_ran(receipt: &Value, at: &str) {
    let tasks = receipt["steps"]
        .as_array()
        .unwrap_or_else(|| panic!("tick receipt has no steps: {receipt}"))
        .iter()
        .find(|step| step["name"] == "tasks")
        .unwrap_or_else(|| panic!("tick receipt has no tasks step: {receipt}"));
    assert!(
        !tasks["started_at"].is_null(),
        "tasks step did not run at {at}: {tasks}"
    );
}

fn assert_tasks_skipped(receipt: &Value, at: &str) {
    let tasks = receipt["steps"]
        .as_array()
        .unwrap_or_else(|| panic!("tick receipt has no steps: {receipt}"))
        .iter()
        .find(|step| step["name"] == "tasks")
        .unwrap_or_else(|| panic!("tick receipt has no tasks step: {receipt}"));
    assert!(
        tasks["started_at"].is_null(),
        "tasks step ran before its time boundary at {at}: {tasks}"
    );
}

#[test]
fn tick_reconcile_waits_for_the_buffered_meeting_end() {
    let fixture = Fixture::new();
    let vault = fixture.temp.path().join("vault");

    // Canonicalize the fixture before recording the byte-for-byte precondition.
    let baseline = bob_command()
        .args(["task", "reconcile", "--format", "json", "--bob-dir"])
        .arg(&vault)
        .arg("-r")
        .arg("0")
        .env("BOB_CONFIG_FILE", fixture.temp.path().join("config.yml"))
        .env("XDG_STATE_HOME", fixture.temp.path().join("state"))
        .env("XDG_CACHE_HOME", fixture.temp.path().join("cache"))
        .env("BOB_NOW", "2026-11-30T13:04:00Z")
        .env("TZ", "UTC")
        .output()
        .expect("run baseline task reconcile");
    assert_success(&baseline);
    let before = markdown_snapshot(&vault);

    let early_at = "2026-11-30T13:05:00Z";
    let early = fixture.tick(early_at);
    assert_tasks_ran(&early, early_at);
    assert_eq!(markdown_snapshot(&vault), before);

    // Leave the note untouched until the default tasks cadence is certainly due
    // even at its maximum jitter. The +15m buffer ended before this tick.
    let late_at = "2026-11-30T13:40:00Z";
    let late = fixture.tick(late_at);
    assert_tasks_ran(&late, late_at);

    let after = fs::read_to_string(&fixture.daily).expect("read settled note");
    assert!(
        after.contains("- [x] (**1200-1315** [off:: 75m]) — MEET"),
        "buffered off-clock MEET should settle after its buffered end:\n{after}"
    );
    assert!(
        after.contains("- [x] #task **1200-1300** Lunch"),
        "event task row should close after the settle window:\n{after}"
    );
}

#[test]
fn tick_reconcile_reruns_when_a_future_open_row_starts() {
    let fixture = Fixture::new();
    write_file(
        &fixture.daily,
        concat!(
            "# 2026-11-30\n\n",
            "## Pomodoros\n\n",
            "- [x] (**1200-1230** [t:: 30m]) — BUILD\n",
            "- [ ] (**1310-1400**) — FUTURE\n",
            "\n## Gaps\n\n",
            "- **1245** Lunch break\n",
        ),
    );

    let before_start = "2026-11-30T13:05:00Z";
    let initial = fixture.tick(before_start);
    assert_tasks_ran(&initial, before_start);

    let still_future = "2026-11-30T13:06:00Z";
    let skipped = fixture.tick(still_future);
    assert_tasks_skipped(&skipped, still_future);

    let row_start = "2026-11-30T13:10:00Z";
    let rerun = fixture.tick(row_start);
    assert_tasks_ran(&rerun, row_start);
}
