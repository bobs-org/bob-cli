//! `x=NAME0`: past Pomodoros that take no time.

use crate::support::*;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

const NOW: &str = "2026-11-04 22:13:00";
const BUILD: &str = "- [x] (**2100-2125** [t:: 25m]) — BUILD\n";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    day: PathBuf,
}

impl Fixture {
    fn new(name: &str, ledger: &str) -> Self {
        Self::with_tasks(name, "", ledger)
    }

    fn with_tasks(name: &str, tasks: &str, ledger: &str) -> Self {
        let temp = TempDir::new(name);
        let vault = temp.path().join("vault");
        write_toggle_task_settings(&vault);
        write_file(
            &vault.join("sase.md"),
            &format!("---\ntype: [[area]]\n---\n## Tasks\n{tasks}"),
        );
        let day = vault.join("2026/20261104.md");
        write_file(&day, &format!("## Pomodoros\n{ledger}"));
        Self {
            _temp: temp,
            vault,
            day,
        }
    }

    fn ledger(&self) -> String {
        fs::read_to_string(&self.day).expect("read day")
    }

    fn tasks(&self) -> String {
        fs::read_to_string(self.vault.join("sase.md")).expect("read tasks")
    }

    fn run(&self, now: &str, flags: &[&str], draft: &str) -> (bool, Value) {
        let output = bob_command()
            .env("BOB_NOW", now)
            .env("BOB_DAY_FILE", &self.day)
            .args(["capture", "-f", "json", "-b"])
            .arg(&self.vault)
            .args(flags)
            .arg("--")
            .arg(draft)
            .output()
            .expect("run bob capture");
        let value = serde_json::from_str(stdout(&output).trim())
            .unwrap_or_else(|_| {
                panic!("capture JSON for {draft}:\n{}", format_output(&output))
            });
        (output.status.success(), value)
    }

    /// Preview, then record with the previewed windows as the guard. Both
    /// must report the same windows.
    fn record_at(&self, now: &str, draft: &str) -> Value {
        let before = self.ledger();
        let (ok, preview) = self.run(now, &["--dry-run"], draft);
        assert!(ok, "{draft}: {preview}");
        assert_eq!(self.ledger(), before, "{draft}: a preview writes nothing");
        let expected = spans(&preview).join(",");
        let (ok, value) =
            self.run(now, &["--expect-past-windows", &expected], draft);
        assert!(ok, "{draft}: {value}");
        assert_eq!(windows(&value), windows(&preview), "{draft}");
        value
    }

    /// Refuse in both the preview and the capture, and write nothing.
    fn refuse_at(&self, now: &str, draft: &str) -> String {
        let before = (self.ledger(), self.tasks());
        let (ok, preview) = self.run(now, &["--dry-run"], draft);
        assert!(!ok, "{draft} should refuse: {preview}");
        let (ok, value) = self.run(now, &[], draft);
        assert!(!ok, "{draft} should refuse: {value}");
        assert_eq!((self.ledger(), self.tasks()), before, "{draft}");
        value["error"].as_str().expect("error text").to_string()
    }
}

fn pasts(value: &Value) -> Vec<&Value> {
    match value.get("captures").and_then(Value::as_array) {
        Some(items) if !items.is_empty() => {
            items.iter().map(|item| &item["pomodoro_past"]).collect()
        }
        _ => vec![&value["pomodoro_past"]],
    }
}

fn windows(value: &Value) -> Vec<Value> {
    pasts(value)
        .into_iter()
        .map(|past| past["window"].clone())
        .collect()
}

fn spans(value: &Value) -> Vec<String> {
    pasts(value)
        .into_iter()
        .map(|past| {
            let window = &past["window"];
            format!(
                "{}-{}",
                window["start"].as_str().expect("start"),
                window["end"].as_str().expect("end")
            )
        })
        .collect()
}

#[test]
fn a_zero_count_records_the_minute_it_reaches() {
    let work = format!("{BUILD}- [ ] (**2200-2225** [t:: 25m]) — WORK\n");
    let cases: &[(&str, &str, &[&str])] = &[
        ("x=question0", BUILD, &["2215-2215"]),
        ("x=0question", BUILD, &["2215-2215"]),
        (
            "x=fix1 x=build1 x=question0",
            BUILD,
            &["2205-2210", "2210-2215", "2215-2215"],
        ),
        (
            "x=question0 x=fix1 x=read0 x=build1",
            BUILD,
            &["2205-2205", "2205-2210", "2210-2210", "2210-2215"],
        ),
        ("x=fix1~ x=question0", BUILD, &["2125-2130", "2130-2130"]),
        ("x=question0~", BUILD, &["2125-2125"]),
        ("x=question0~1+", BUILD, &["2125-2125"]),
        ("x=question0~~", BUILD, &["2100-2100"]),
        ("x=question0~2140", BUILD, &["2140-2140"]),
        ("x=question0~2140+", BUILD, &["2140-2140"]),
        // An untyped clock fill reaches now, and a zero still fits there.
        ("x=fix~2125 x=question0", BUILD, &["2125-2213", "2213-2213"]),
        ("x=question0", &work, &["2215-2215"]),
        // A run may end exactly where a running Pomodoro starts.
        ("x=fix~ x=question0", &work, &["2125-2150", "2150-2150"]),
        ("x=fix7~ x=question0", &work, &["2125-2200", "2200-2200"]),
    ];
    for (index, (draft, ledger, expected)) in cases.iter().enumerate() {
        let fixture =
            Fixture::new(&format!("bob-cli-past-zero-table-{index}"), ledger);
        let value = fixture.record_at(NOW, draft);
        assert_eq!(spans(&value), *expected, "{draft}");
        let after = fixture.ledger();
        for past in pasts(&value) {
            let window = &past["window"];
            let row = format!(
                "- [x] (**{}-{}** [t:: {}m]) — {}\n",
                window["start"].as_str().unwrap(),
                window["end"].as_str().unwrap(),
                window["minutes"],
                past["name"].as_str().unwrap()
            );
            assert!(after.contains(&row), "{draft}: {row}{after}");
        }
        for row in ledger.lines() {
            assert!(after.contains(row), "{draft} changed {row}:\n{after}");
        }
    }
}

#[test]
fn an_unnamed_zero_uses_the_next_placeholder() {
    let fixture = Fixture::new(
        "bob-cli-past-zero-unnamed",
        &format!("{BUILD}- [ ] () — READ\n"),
    );
    let value = fixture.record_at(NOW, "x=0");
    assert_eq!(value["pomodoro_past"]["name"], "READ", "{value}");
    assert_eq!(value["pomodoro_past"]["blocks"], 0);
    assert_eq!(
        fixture.ledger(),
        format!("## Pomodoros\n{BUILD}- [x] (**2215-2215** [t:: 0m]) — READ\n")
    );

    let missing = Fixture::new("bob-cli-past-zero-unnamed-missing", BUILD);
    let error = missing.refuse_at(NOW, "x=0");
    assert!(error.contains("no future Pomodoro to record"), "{error}");
    let meet =
        Fixture::new("bob-cli-past-zero-unnamed-meet", "- [ ] () — MEET\n");
    let error = meet.refuse_at(NOW, "x=0");
    assert!(error.contains("is MEET"), "{error}");
}

#[test]
fn a_zero_keeps_the_task_link_in_the_daily_note() {
    let task = "- [ ] #task Some question ^some-question\n";
    let row = concat!(
        "- [x] (**2215-2215** [t:: 0m]) — QUESTION\n",
        "  - 🍅 [[sase#^some-question]]\n",
    );
    let planned = Fixture::with_tasks(
        "bob-cli-past-zero-link-planned",
        task,
        "- [ ] () — QUESTION\n  - [[sase#^some-question]]\n",
    );
    planned.record_at(NOW, "x=question0");
    assert!(planned.ledger().contains(row), "{}", planned.ledger());

    let typed = Fixture::with_tasks(
        "bob-cli-past-zero-link-typed",
        task,
        "- [ ] () — LATER\n  - note\n",
    );
    typed.record_at(NOW, "x=question0 @sase:some-question");
    assert!(typed.ledger().contains(row), "{}", typed.ledger());
}

#[test]
fn a_zero_never_repairs() {
    let fixture = Fixture::new("bob-cli-past-zero-repair", BUILD);
    for (draft, rewrite) in [
        ("x=question0!", "x=question0"),
        ("x=question0!=1", "x=question0=1"),
        ("x=question0~!", "x=question0~"),
    ] {
        let error = fixture.refuse_at(NOW, draft);
        assert!(error.contains("takes no time"), "{error}");
        assert!(error.contains(&format!("drop the !: {rewrite}")), "{error}");
    }
    let error = fixture.refuse_at(NOW, "x=build@0");
    assert!(error.contains("write `x=build0`"), "{error}");
    // A zero needs no room, but a member that takes time still does.
    let error = fixture.refuse_at(NOW, "x=fix~2125 x=question1");
    assert!(error.contains("x=question1 would start at 2213"), "{error}");
}

#[test]
fn a_stack_with_a_final_zero_records_and_rolls_back_as_one() {
    let mut tasks = String::from("- [ ] #task Fix ^fix\n");
    let mut ledger = String::from(concat!(
        "- [x] (**2100-2205** [t:: 65m]) — PLAN\n",
        "- [ ] () — FIX\n  - [[sase#^fix]]\n",
        "- [ ] () — BUILD\n",
    ));
    for n in 1..=6 {
        tasks.push_str(&format!("- [ ] #task Build {n} ^build-{n}\n"));
        ledger.push_str(&format!("  - [[sase#^build-{n}]]\n"));
    }
    tasks.push_str("- [ ] #task Ask ^ask\n");
    ledger.push_str("- [ ] () — QUESTION\n  - [[sase#^ask]]\n");

    let fixture =
        Fixture::with_tasks("bob-cli-past-zero-stack", &tasks, &ledger);
    let value = fixture.record_at(NOW, "x=fix1~=* x=build1=*6 x=question0");
    assert_eq!(spans(&value), ["2205-2210", "2210-2215", "2215-2215"]);
    let closed: Vec<_> = pasts(&value)
        .into_iter()
        .map(|past| past["closed_at"].as_str().expect("closed_at"))
        .collect();
    assert_eq!(closed, ["2210", "2213", "2213"]);
    let outcome = |member: usize, link: usize| {
        pasts(&value)[member]["close"]["task_links"][link]["outcome"].clone()
    };
    assert_eq!(outcome(0, 0), "parked", "{value}");
    assert_eq!(outcome(1, 5), "parked", "{value}");
    assert_ne!(outcome(2, 0), "parked", "{value}");
    let after = fixture.ledger();
    assert!(
        after.contains(concat!(
            "- [x] (**2205-2210** [t:: 5m]) — FIX\n",
            "  - 🍅 [[sase#^fix]]\n",
            "- [x] (**2210-2215** [t:: 5m]) — BUILD\n",
        )),
        "{after}"
    );
    assert!(
        after.contains(concat!(
            "- [x] (**2215-2215** [t:: 0m]) — QUESTION\n",
            "  - 🍅 [[sase#^ask]]\n",
        )),
        "{after}"
    );

    let broken =
        Fixture::with_tasks("bob-cli-past-zero-rollback", &tasks, &ledger);
    let error = broken
        .refuse_at(NOW, "x=fix1~=* x=build1=*6 x=question0 @sase:missing");
    assert!(error.contains("no task with block ID ^missing"), "{error}");
}

#[test]
fn the_window_guard_compares_every_zero_in_order() {
    let draft = "x=question0 x=fix1 x=read0 x=chore0";
    let fixture = Fixture::new("bob-cli-past-zero-guard", BUILD);
    for stale in [
        "2210-2210,2210-2215,2215-2215",
        "2210-2210,2210-2215,2215-2215,2210-2210",
        "2215-2215,2210-2215,2215-2215,2215-2215",
    ] {
        let before = fixture.ledger();
        let (ok, value) =
            fixture.run(NOW, &["--expect-past-windows", stale], draft);
        assert!(!ok, "{stale}: {value}");
        assert_eq!(value["code"], "pomodoro_past_windows_changed", "{value}");
        assert_eq!(fixture.ledger(), before);
    }
    // `record_at` passes the duplicate windows back in order.
    let value = fixture.record_at(NOW, draft);
    assert_eq!(
        spans(&value),
        ["2210-2210", "2210-2215", "2215-2215", "2215-2215"]
    );
}

#[test]
fn a_zero_follows_the_clock_of_its_kept_links_and_closes_tasks() {
    let fixture = Fixture::with_tasks(
        "bob-cli-past-zero-off-clock",
        "- [ ] #task Errand #off ^errand\n- [ ] #task Ask ^ask\n",
        BUILD,
    );
    let value = fixture.record_at(NOW, "x=errand0=* @sase:errand");
    assert_eq!(
        value["pomodoro_past"]["close"]["off_clock"], true,
        "{value}"
    );
    assert!(
        fixture.ledger().contains(concat!(
            "- [x] (**2215-2215** [off:: 0m]) — ERRAND\n",
            "\t- 🍅 [[sase#^errand]]\n",
        )),
        "{}",
        fixture.ledger()
    );
    fixture.record_at(NOW, "x=question0=!1 @sase:ask");
    assert!(
        fixture.tasks().contains("- [x] #task Ask"),
        "{}",
        fixture.tasks()
    );
}

#[test]
fn a_zero_near_midnight_stays_on_its_own_day() {
    let late = "2026-11-04 23:57:00";
    let fixture = Fixture::new("bob-cli-past-zero-midnight", BUILD);
    let value = fixture.record_at(late, "x=fix1 x=question0");
    assert_eq!(spans(&value), ["2355-0000", "2355-2355"]);
    assert_eq!(pasts(&value)[1]["closed_at"], "2355", "{value}");
    let rows = concat!(
        "- [x] (**2100-2125** [t:: 25m]) — BUILD\n",
        "- [x] (**2355-0000** [t:: 5m]) — FIX\n",
        "- [x] (**2355-2355** [t:: 0m]) — QUESTION\n",
    );
    assert!(fixture.ledger().contains(rows), "{}", fixture.ledger());

    // The zero's own minute must not hide an overlap of the member before it.
    let taken = Fixture::new(
        "bob-cli-past-zero-midnight-taken",
        "- [x] (**2358-0000** [t:: 2m]) — READ\n",
    );
    let error = taken.refuse_at(late, "x=fix1 x=question0");
    assert!(error.contains("would take all of READ"), "{error}");

    // An earlier minute is kept as it is, even in the day's last slot.
    let placed = Fixture::new("bob-cli-past-zero-midnight-placed", BUILD);
    let value = placed.record_at(late, "x=question0~2342");
    assert_eq!(spans(&value), ["2342-2342"]);
    let value = placed.record_at("2026-11-04 23:59:00", "x=read0~2357");
    assert_eq!(spans(&value), ["2357-2357"]);

    let start = Fixture::new("bob-cli-past-zero-midnight-start", "");
    let value = start.record_at("2026-11-04 00:00:00", "x=question0");
    assert_eq!(spans(&value), ["0000-0000"]);
    let error = start.refuse_at("2026-11-04 00:00:00", "x=fix1");
    assert!(error.contains("before midnight"), "{error}");
}

#[test]
fn a_zero_keeps_its_place_through_a_later_close_and_reconcile() {
    let fixture = Fixture::with_tasks(
        "bob-cli-past-zero-order",
        "- [ ] #task A ^a\n- [ ] #task B ^b\n- [ ] #task C ^c\n",
        concat!(
            "- [x] (**2100-2125** [t:: 25m]) — BUILD\n  - 🍅 [[sase#^c]]\n",
            "- [ ] (**2150-2215** [t:: 25m]) — WORK\n  - [[sase#^c]]\n",
        ),
    );
    fixture.record_at(NOW, "x=question0=* @sase:a");
    fixture.record_at(NOW, "x=question0=* @sase:b");
    // This zero touches BUILD and carries the same link.
    fixture.record_at(NOW, "x=build0~=* @sase:c");
    let (ok, value) = fixture.run(NOW, &[], "x*");
    assert!(ok, "{value}");
    let rows = concat!(
        "- [x] (**2100-2125** [t:: 25m]) — BUILD\n  - 🍅 [[sase#^c]]\n",
        "- [x] (**2125-2125** [t:: 0m]) — BUILD\n  - 🍅 [[sase#^c]]\n",
        "- [x] (**2150-2215** [t:: 25m]) — WORK\n  - 🍅 [[sase#^c]]\n",
        "- [x] (**2215-2215** [t:: 0m]) — QUESTION\n  - 🍅 [[sase#^a]]\n",
        "- [x] (**2215-2215** [t:: 0m]) — QUESTION\n  - 🍅 [[sase#^b]]\n",
    );
    assert!(fixture.ledger().contains(rows), "{}", fixture.ledger());
    for pass in 1..=2 {
        let output = bob_command()
            .args(["task", "reconcile", "-f", "json", "-r", "0", "-b"])
            .arg(&fixture.vault)
            .env("BOB_DAY_FILE", &fixture.day)
            .env("BOB_NOW", NOW)
            .output()
            .expect("run reconcile");
        assert_success(&output);
        let after = fixture.ledger();
        assert!(after.contains(rows), "reconcile pass {pass}:\n{after}");
    }
}

fn agenda(fixture: &Fixture) -> Value {
    let output = bob_command()
        .args(["capture-pomodoros", "-t", "-f", "json", "-b"])
        .arg(&fixture.vault)
        .env("BOB_DAY_FILE", &fixture.day)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run capture-pomodoros");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("agenda JSON")
}

fn picker(fixture: &Fixture, draft: &str) -> Vec<Value> {
    let cursor = draft.rfind('~').expect("suffix") + 1;
    let output = bob_command()
        .args(["capture-complete", "-f", "json", "-c"])
        .arg(cursor.to_string())
        .arg("-b")
        .arg(&fixture.vault)
        .arg("--")
        .arg(draft)
        .env("BOB_DAY_FILE", &fixture.day)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run capture-complete");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("picker JSON");
    assert_eq!(value["context"], "pomodoro_past_segment", "{value}");
    value["candidates"].as_array().expect("candidates").clone()
}

#[test]
fn readers_count_a_zero_as_a_session_that_takes_no_time() {
    let plain = concat!(
        "- [x] (**1900-1930** [t:: 30m]) — READ\n",
        "- [x] (**2100-2125** [t:: 25m]) — BUILD\n",
    );
    let zeros = concat!(
        "- [x] (**2005-2005** [t:: 0m]) — QUESTION\n",
        "- [x] (**2130-2130** [off:: 0m]) — ERRAND\n",
    );
    let without = Fixture::new("bob-cli-past-zero-readers-plain", plain);
    let with =
        Fixture::new("bob-cli-past-zero-readers", &format!("{plain}{zeros}"));
    // `bob stats` reads only vaults that use the Dataview task format.
    write_file(
        &with
            .vault
            .join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{"globalFilter": "#task", "taskFormat": "dataview"}"##,
    );
    let (before, after) = (agenda(&without), agenda(&with));
    assert_eq!(after["day_span"], before["day_span"]);
    assert_eq!(picker(&with, "x=~"), picker(&without, "x=~"));
    let summary = &after["completed_summary"];
    assert_eq!(summary["count"], 3, "{summary}");
    assert_eq!(summary["minutes"], 55, "{summary}");
    assert_eq!(summary["off_clock"]["count"], 1, "{summary}");
    assert_eq!(summary["off_clock"]["minutes"], 0, "{summary}");

    let sessions = |clock: &str| {
        let output = bob_command()
            .args(["stats", "show", "worked", "sessions", "-f", "json"])
            .args(["-r", "2026-11-04..2026-11-04", "-k", clock])
            .env("BOB_DIR", &with.vault)
            .env("BOB_NOW", NOW)
            .output()
            .expect("run bob stats");
        assert_success(&output);
        let report: Value =
            serde_json::from_str(stdout(&output).trim()).expect("stats JSON");
        let value = |id: &str| {
            report["metrics"]
                .as_array()
                .expect("metrics")
                .iter()
                .find(|metric| metric["id"] == id)
                .unwrap_or_else(|| panic!("no {id}: {report}"))["points"][0]
                ["value"]
                .clone()
        };
        (value("worked"), value("sessions"))
    };
    assert_eq!(sessions("worked"), (json!(55), json!(3)));
    assert_eq!(sessions("off-clock"), (json!(0), json!(1)));
    assert_eq!(sessions("total"), (json!(55), json!(4)));

    // A day with only a zero has no span, exactly like an empty day.
    let empty = Fixture::new("bob-cli-past-zero-readers-empty", "");
    let only = Fixture::new(
        "bob-cli-past-zero-readers-only",
        "- [x] (**2005-2005** [t:: 0m]) — QUESTION\n",
    );
    assert_eq!(agenda(&only)["day_span"], agenda(&empty)["day_span"]);
}

#[test]
fn a_zero_drops_the_needs_repair_mark_from_the_picker() {
    let fixture = Fixture::new("bob-cli-past-zero-picker", BUILD);
    let marks = |draft: &str| {
        picker(&fixture, draft)
            .iter()
            .filter(|row| row["kind"] == "pomodoro")
            .map(|row| row["needs_repair"].as_bool().expect("needs_repair"))
            .collect::<Vec<_>>()
    };
    for (draft, needs) in [
        ("x=question0~", false),
        ("x=0question~", false),
        ("x=question1~", true),
        ("x=question~", true),
    ] {
        assert_eq!(marks(draft), [needs], "{draft}");
    }
}

fn reported(value: &Value) -> &Value {
    &value["gap_note"]["offer"]
}

#[test]
fn a_zero_never_offers_a_gap_note_of_its_own() {
    // At 22:15 the open tail is 50 minutes long and has no note.
    let now = "2026-11-04 22:15:00";
    let alone = Fixture::new("bob-cli-past-zero-gap", BUILD);
    let (ok, value) = alone.run(now, &[], "x=question0");
    assert!(ok, "{value}");
    assert!(value.get("gap_note").is_none(), "{value}");
    assert_eq!(
        alone.ledger(),
        format!(
            "## Pomodoros\n{BUILD}- [x] (**2215-2215** [t:: 0m]) — QUESTION\n"
        ),
        "the tail stays open, so no gap is settled"
    );

    let one = Fixture::new("bob-cli-past-zero-gap-one", BUILD);
    let (ok, counted) = one.run(now, &[], "x=fix1");
    assert!(ok, "{counted}");
    assert_eq!(reported(&counted)["pin"], "2125", "{counted}");
    let both = Fixture::new("bob-cli-past-zero-gap-both", BUILD);
    let (ok, stacked) = both.run(now, &[], "x=fix1 x=question0");
    assert!(ok, "{stacked}");
    assert_eq!(reported(&stacked), reported(&counted), "{stacked}");
}

#[test]
fn a_zero_took_answer_files_its_own_row() {
    let ledger = concat!(
        "- [x] (**2100-2125** [t:: 25m]) — BUILD\n",
        "- [ ] () — QUESTION\n",
        "  - [[sase#^ask]]\n    - asked in chat\n",
        "  - [[sase#^other]]\n",
    );
    let tasks = "- [ ] #task Ask ^ask\n- [ ] #task Other ^other\n";
    for (answer, row) in [
        ("fix0", "- [x] (**2215-2215** [t:: 0m]) — FIX\n"),
        ("0~", "- [x] (**2125-2125** [t:: 0m]) — QUESTION\n"),
    ] {
        let fixture = Fixture::with_tasks(
            &format!("bob-cli-past-zero-took-{}", &answer[..1]),
            tasks,
            ledger,
        );
        let (ok, value) =
            fixture.run("2026-11-04 22:15:00", &["-T", answer], "!sase:ask");
        assert!(ok, "{answer}: {value}");
        assert_eq!(value["took"]["outcome"], "recorded", "{value}");
        assert_eq!(value["took"]["row"]["minutes"], 0, "{value}");
        assert!(value.get("gap_note").is_none(), "{answer}: {value}");
        let after = fixture.ledger();
        assert!(
            after.contains(&format!(
                "{row}  - 🍅 ~~[[sase#^ask]]~~\n    - asked in chat\n"
            )),
            "{answer}:\n{after}"
        );
        assert!(
            after.contains("- [ ] () — QUESTION\n  - [[sase#^other]]\n"),
            "{answer}: the sibling link stays put:\n{after}"
        );
    }

    // A bare `0` still files no session.
    let fixture =
        Fixture::with_tasks("bob-cli-past-zero-took-bare", tasks, ledger);
    let (ok, value) = fixture.run(NOW, &["-T", "0"], "!sase:ask");
    assert!(ok, "{value}");
    assert_eq!(value["took"]["outcome"], "skipped", "{value}");
    assert!(
        !fixture.ledger().contains("[t:: 0m]"),
        "{}",
        fixture.ledger()
    );
}
