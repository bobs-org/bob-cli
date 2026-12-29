//! `bob capture -T` while a Pomodoro is running: where the time and the link
//! go, and the guard on answer `0`.

use crate::support::*;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

const NOW: &str = "2026-12-16 10:30:00";
const OPEN: &str = "- [ ] #task Ask about dev 3l ^ask\n";
const DONE: &str =
    "- [x] #task Ask about dev 3l [completion:: 2026-12-16] ^ask\n";
const PLAN: &str =
    "- [ ] (**1025-1050** [t:: 25m]) — PLAN\n  - [[sase#^plan]]\n";
const QUESTION: &str = "- [ ] () — QUESTION\n  - [[dev#^ask]]\n";
const BUILD: &str =
    "- [x] (**0930-1010** [t:: 40m]) — BUILD\n  - 🍅 ~~[[sase#^a]]~~\n";

struct Vault {
    _temp: TempDir,
    root: PathBuf,
    day: PathBuf,
}

impl Vault {
    fn new(name: &str, task: &str, pomodoros: &str) -> Self {
        let temp = TempDir::new(name);
        let root = temp.path().join("vault");
        fs::create_dir_all(root.join("2026")).expect("create vault");
        write_toggle_task_settings(&root);
        write_file(&root.join("dev.md"), task);
        write_file(
            &root.join("sase.md"),
            concat!(
                "- [*] #task Plan the day ^plan\n",
                "- [x] #task Build it [completion:: 2026-12-16] ^a\n",
            ),
        );
        let day = root.join("2026").join("20261216.md");
        write_file(&day, &format!("## Pomodoros\n\n{pomodoros}"));
        Self {
            _temp: temp,
            root,
            day,
        }
    }

    fn day(&self) -> String {
        fs::read_to_string(&self.day).expect("read day")
    }

    /// The day without the `## Gaps` section that Bob keeps up to date.
    fn pomodoros(&self) -> String {
        let day = self.day();
        day.split("\n## Gaps\n").next().unwrap_or(&day).to_string()
    }

    fn bob(&self, args: &[&str]) -> std::process::Output {
        bob_command()
            .env("BOB_NOW", NOW)
            .env("BOB_DAY_FILE", &self.day)
            .env("BOB_DIR", &self.root)
            .env("NO_COLOR", "1")
            .args(args)
            .output()
            .expect("run bob")
    }

    /// Close the planned task with extra flags.
    fn close(&self, flags: &[&str]) -> (bool, Value) {
        let mut command = bob_command();
        command
            .env("BOB_NOW", NOW)
            .env("BOB_DAY_FILE", &self.day)
            .env("NO_COLOR", "1")
            .args(["capture", "-f", "json", "-b"])
            .arg(&self.root)
            .args(flags)
            .args(["--", "!dev:ask"]);
        let output = command.output().expect("run bob capture");
        let value = serde_json::from_str(stdout(&output).trim())
            .expect("capture JSON envelope");
        (output.status.success(), value)
    }

    fn close_ok(&self, flags: &[&str]) -> Value {
        let (ok, value) = self.close(flags);
        assert!(ok, "{value}");
        value
    }

    fn offered_zero(&self) -> Value {
        self.close_ok(&["--dry-run"])["past_record"]["zero"].clone()
    }

    /// Two reconcile passes must find nothing left to do in the ledger.
    fn assert_settled(&self) {
        let before = self.day();
        for _ in 0..2 {
            assert_success(&self.bob(&["task", "reconcile", "-r", "0"]));
            assert_eq!(self.day(), before);
        }
    }
}

fn joined(name: &str, window: &str) -> Value {
    json!({"name": name, "window": window})
}

#[test]
fn the_reported_close_records_the_time_before_the_timer() {
    for (name, task) in [("open", OPEN), ("done", DONE)] {
        let vault = Vault::new(
            &format!("bob-cli-took-timer-record-{name}"),
            task,
            &format!("{BUILD}{PLAN}{QUESTION}"),
        );
        let value = vault.close_ok(&["-T", "1~1025+"]);
        assert_eq!(value["took"]["outcome"], "recorded", "{name}: {value}");
        assert_eq!(value["took"]["disposition"], "moved");
        assert!(value["took"].get("joined").is_none());
        assert_eq!(value["took"]["row"]["window"], "1020-1025");
        assert_eq!(value["took"]["source"]["removed"], true);
        assert_eq!(
            vault.pomodoros(),
            format!(
                "## Pomodoros\n\n{BUILD}\
                 - [x] (**1020-1025** [t:: 5m]) — QUESTION\n  \
                 - 🍅 ~~[[dev#^ask]]~~\n{PLAN}"
            ),
            "{name}"
        );
        vault.assert_settled();
    }
}

#[test]
fn zero_moves_the_link_under_the_running_timer() {
    for (name, task) in [("open", OPEN), ("done", DONE)] {
        let vault = Vault::new(
            &format!("bob-cli-took-timer-zero-{name}"),
            task,
            &format!("{BUILD}{PLAN}{QUESTION}"),
        );
        let zero = vault.offered_zero();
        assert_eq!(zero["label"], "no new session · joins PLAN");
        let guard = zero["guard"].as_str().expect("guard");
        let value = vault.close_ok(&["-T", "0", "--expect-took-zero", guard]);
        let took = &value["took"];
        assert_eq!(took["outcome"], "skipped", "{name}: {value}");
        assert_eq!(took["disposition"], zero["disposition"]);
        assert_eq!(took["joined"], joined("PLAN", "1025-1050"));
        assert!(took.get("row").is_none());
        assert_eq!(took["source"]["removed"], true);
        assert_eq!(
            vault.pomodoros(),
            format!("## Pomodoros\n\n{BUILD}{PLAN}  - ~~[[dev#^ask]]~~\n"),
            "{name}"
        );
        vault.assert_settled();
    }
}

#[test]
fn zero_prints_the_pomodoro_it_joined() {
    let vault = Vault::new(
        "bob-cli-took-timer-human",
        OPEN,
        &format!("{PLAN}{QUESTION}"),
    );
    let output = vault.bob(&["capture", "-T", "0", "!dev:ask"]);
    assert_success(&output);
    assert!(
        stdout(&output).contains("✓ Done · joined PLAN 10:25–10:50"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn zero_joins_the_first_timer_in_the_note_or_none() {
    let fix = "- [ ] (**1027-1052** [t:: 25m]) — FIX\n  - [[sase#^plan]]\n";
    let future = "- [ ] (**1100-1125** [t:: 25m]) — FIX\n  - [[sase#^plan]]\n";
    let childless = "- [ ] (**1025-1050** [t:: 25m]) — PLAN\n";
    // The first timer with a child, although PLAN started earlier.
    let vault = Vault::new(
        "bob-cli-took-timer-two",
        OPEN,
        &format!("{fix}{PLAN}{QUESTION}"),
    );
    let label = vault.offered_zero()["label"].clone();
    assert_eq!(label, "no new session · joins FIX");
    let value = vault.close_ok(&["-T", "0"]);
    assert_eq!(value["took"]["joined"], joined("FIX", "1027-1052"));
    assert_eq!(
        vault.pomodoros(),
        format!("## Pomodoros\n\n{fix}  - ~~[[dev#^ask]]~~\n{PLAN}")
    );
    // A future or childless first choice consumes. Nothing else is tried.
    for (name, rows) in [
        ("future", format!("{future}{PLAN}")),
        ("childless", format!("{BUILD}{childless}")),
    ] {
        let vault = Vault::new(
            &format!("bob-cli-took-timer-{name}"),
            OPEN,
            &format!("{rows}{QUESTION}"),
        );
        assert_eq!(vault.offered_zero()["label"], "no session", "{name}");
        let value = vault.close_ok(&["-T", "0"]);
        assert_eq!(value["took"]["disposition"], "consumed", "{name}");
        assert!(value["took"].get("joined").is_none(), "{name}");
        assert_eq!(
            vault.pomodoros(),
            format!("## Pomodoros\n\n{rows}"),
            "{name}"
        );
    }
}

#[test]
fn zero_moves_only_the_closed_link_and_its_notes() {
    let vault = Vault::new(
        "bob-cli-took-timer-siblings",
        OPEN,
        &format!(
            "{PLAN}- [ ] () — QUESTION\n  - [[dev#^ask]]\n    - Keep with it\n  \
             remember the alumni list\n"
        ),
    );
    vault.close_ok(&["-T", "0"]);
    assert_eq!(
        vault.pomodoros(),
        format!(
            "## Pomodoros\n\n{PLAN}  - ~~[[dev#^ask]]~~\n    - Keep with it\n\
             - [ ] () — QUESTION\n  remember the alumni list\n"
        )
    );
}

#[test]
fn zero_keeps_one_copy_when_the_timer_already_has_the_link() {
    let holds = format!("{PLAN}  - ~~[[dev#^ask]]~~\n");
    let vault = Vault::new(
        "bob-cli-took-timer-copy",
        OPEN,
        &format!("{holds}{QUESTION}"),
    );
    let value = vault.close_ok(&["-T", "0"]);
    assert_eq!(value["took"]["disposition"], "joined", "{value}");
    assert_eq!(vault.pomodoros(), format!("## Pomodoros\n\n{holds}"));
    vault.assert_settled();
}

#[test]
fn a_stale_zero_guard_refuses_without_writing() {
    let twin = "- [ ] (**1025-1050** [t:: 25m]) — PLAN\n";
    let before = format!("{twin}{PLAN}{QUESTION}");
    let idle = format!("{BUILD}{QUESTION}");
    let guard_of = |name: &str, rows: &str| {
        Vault::new(&format!("bob-cli-took-timer-guard-{name}"), OPEN, rows)
            .offered_zero()["guard"]
            .as_str()
            .expect("guard")
            .to_string()
    };
    let guard = guard_of("before", &before);
    let changes = [
        // Another span, another name, an identical row, no timer at all.
        (
            "span",
            before.replace(
                "1025-1050** [t:: 25m]) — PLAN\n  -",
                "1025-1055** [t:: 30m]) — PLAN\n  -",
            ),
        ),
        ("name", before.replace("PLAN\n  -", "FIX\n  -")),
        ("twin", format!("{twin}  - [[sase#^plan]]\n{QUESTION}")),
        ("idle", idle.clone()),
    ];
    for (name, rows) in changes {
        let vault = Vault::new(
            &format!("bob-cli-took-timer-stale-{name}"),
            OPEN,
            &rows,
        );
        let day = vault.day();
        let (ok, value) =
            vault.close(&["-T", "0", "--expect-took-zero", &guard]);
        assert!(!ok, "{name}: {value}");
        assert_eq!(value["code"], "took_zero_changed", "{name}: {value}");
        assert!(
            value["error"]
                .as_str()
                .unwrap_or_default()
                .contains("your timeline changed since the preview: 0 now"),
            "{value}"
        );
        assert_eq!(vault.day(), day, "{name}");
        assert_eq!(
            fs::read_to_string(vault.root.join("dev.md")).expect("task"),
            OPEN,
            "{name}"
        );
    }
    // The guard also holds a "no session" preview to its word.
    let idle_guard = guard_of("idle", &idle);
    let vault = Vault::new("bob-cli-took-timer-started", OPEN, &before);
    let (ok, value) =
        vault.close(&["-T", "0", "--expect-took-zero", &idle_guard]);
    assert!(!ok, "{value}");
    // Recorded answers have their own window guard.
    let value =
        vault.close_ok(&["-T", "1~1025+", "--expect-took-zero", &idle_guard]);
    assert_eq!(value["took"]["outcome"], "recorded");
}
