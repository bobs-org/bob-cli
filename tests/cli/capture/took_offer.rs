//! Golden contract for the `past_record` dry-run offer on whole-item
//! `!note:id` closes: every offered answer replays through `-T`, and every
//! manual draft records the same window.

use crate::support::*;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-16 14:53:00";

fn write_day(vault: &Path, body: &str) -> PathBuf {
    let day = vault.join("2026").join("20261216.md");
    write_file(&day, body);
    day
}

fn offer_vault(
    name: &str,
    task: &str,
    day_body: &str,
) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_toggle_task_settings(&vault);
    write_file(&vault.join("dev.md"), task);
    let day = write_day(&vault, day_body);
    (temp, vault, day)
}

fn run_capture(
    vault: &Path,
    day: &Path,
    extra: &[&str],
    text: &[&str],
) -> std::process::Output {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", day)
        .env("NO_COLOR", "1")
        .arg("capture")
        .arg("-b")
        .arg(vault);
    for flag in extra {
        command.arg(flag);
    }
    command.arg("--");
    for arg in text {
        command.arg(arg);
    }
    command.output().expect("run bob capture")
}

fn run_json(
    vault: &Path,
    day: &Path,
    extra: &[&str],
    text: &[&str],
) -> serde_json::Value {
    let mut flags = vec!["-f", "json"];
    flags.extend(extra.iter().copied());
    let output = run_capture(vault, day, &flags, text);
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn run_raw(
    vault: &Path,
    day: &Path,
    extra: &[&str],
    text: &[&str],
) -> (std::process::ExitStatus, serde_json::Value) {
    let mut flags = vec!["-f", "json"];
    flags.extend(extra.iter().copied());
    let output = run_capture(vault, day, &flags, text);
    let value = serde_json::from_str(stdout(&output).trim())
        .expect("capture JSON envelope");
    (output.status, value)
}

/// Build one vault per fixture day, run the dry-run offer, and check every
/// option against `-T` and its manual draft.
fn check_offer_day(
    name: &str,
    task: &str,
    day_body: &str,
    expect_slots: usize,
) {
    let (_t, vault, day) = offer_vault(name, task, day_body);
    let value = run_json(&vault, &day, &["--dry-run"], &["!dev:task"]);
    let offer = &value["past_record"];
    assert_eq!(offer["supported"], true, "{name}");
    assert_eq!(offer["eligible"], true, "{name}: {offer}");
    assert_eq!(
        offer["default"],
        serde_json::json!({"slot": 0, "n": 1, "answer": "1"}),
        "{name}"
    );
    let slots = offer["slots"].as_array().expect("slots array");
    assert_eq!(slots.len(), expect_slots, "{name}: {offer}");
    assert_eq!(slots[0]["kind"], "now", "{name}");
    for (index, slot) in slots.iter().enumerate() {
        let key = slot["key"].as_str().unwrap_or("slot");
        let options = slot["options"].as_array().expect("options array");
        assert_eq!(options.len(), 9, "{name} slot {index}");
        for option in options {
            let n = option["n"].as_u64().expect("n");
            let verdict = option["verdict"].as_str().expect("verdict");
            match verdict {
                "ok" | "trim" => {
                    let answer = option["answer"].as_str().expect("answer");
                    let window = option["window"].as_str().expect("window");
                    let manual = option["manual"].as_str().expect("manual");
                    assert!(
                        option["minutes"].as_u64().expect("minutes") > 0,
                        "{name} {answer}: minutes must be positive"
                    );
                    // `-T <answer>` dry-run writes exactly the window.
                    let (fresh_t, fresh_vault, fresh_day) = offer_vault(
                        &format!("{name}-t-{key}-{n}"),
                        task,
                        day_body,
                    );
                    let took_value = run_json(
                        &fresh_vault,
                        &fresh_day,
                        &["--dry-run", "-T", answer],
                        &["!dev:task"],
                    );
                    assert_eq!(
                        took_value["took"]["row"]["window"], window,
                        "{name} -T {answer}"
                    );
                    // The manual draft records the same window.
                    let (_m, manual_vault, manual_day) = offer_vault(
                        &format!("{name}-m-{key}-{n}"),
                        task,
                        day_body,
                    );
                    let manual_value = run_json(
                        &manual_vault,
                        &manual_day,
                        &["--dry-run"],
                        &[manual],
                    );
                    let past = &manual_value["pomodoro_past"];
                    let manual_window = format!(
                        "{}-{}",
                        past["window"]["start"].as_str().unwrap_or("?"),
                        past["window"]["end"].as_str().unwrap_or("?")
                    );
                    assert_eq!(manual_window, window, "{name} manual {manual}");
                    let _ = fresh_t;
                }
                "refuse" => {
                    // Rebuild the raw answer the slot would have offered.
                    let edge = slot["edge"].as_str().unwrap_or("");
                    let raw = if key == "now" {
                        format!("{n}")
                    } else if key == "after_last" {
                        format!("{n}~")
                    } else {
                        format!("{n}~{edge}")
                    };
                    let (_r, refused_vault, refused_day) = offer_vault(
                        &format!("{name}-r-{key}-{n}"),
                        task,
                        day_body,
                    );
                    let (status, refused) = run_raw(
                        &refused_vault,
                        &refused_day,
                        &["--dry-run", "-T", &raw],
                        &["!dev:task"],
                    );
                    assert!(
                        !status.success(),
                        "{name} -T {raw} should refuse: {refused}"
                    );
                    if let Some(code) = option.get("code")
                        && !code.is_null()
                    {
                        assert_eq!(
                            &refused["code"], code,
                            "{name} -T {raw} code"
                        );
                    }
                }
                other => panic!("{name}: unknown verdict {other}"),
            }
        }
    }
}

const TASK: &str = "- [ ] Read Claude reset support request #task ^task\n";

const SIMPLE_DAY: &str = concat!(
    "## Pomodoros\n",
    "\n",
    "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
    "  - ~~[[sase#^fix-stranded-escalate]]~~\n",
    "- [ ] () — READ\n",
    "  - [[dev#^task]]\n",
);

const RICH_DAY: &str = concat!(
    "## Pomodoros\n",
    "\n",
    "- [x] (**1200-1230** [t:: 30m]) — FIX\n",
    "  - ~~[[sase#^a]]~~\n",
    "- [x] (**1345-1355** [t:: 10m]) — FIX\n",
    "  - ~~[[sase#^b]]~~\n",
    "- [x] (**1400-1450** [t:: 50m]) — MEET\n",
    "  - ~~[[sase#^c]]~~\n",
    "- [ ] () — READ\n",
    "  - [[dev#^task]]\n",
    "\n",
    "## Gaps\n",
    "\n",
    "- **1245** ◦ lunch\n",
);

const ERASE_DAY: &str = concat!(
    "## Pomodoros\n",
    "\n",
    "- [x] (**1200-1230** [t:: 30m]) — FIX\n",
    "  - ~~[[sase#^a]]~~\n",
    "- [x] (**1410-1455** [t:: 45m]) — MEET\n",
    "  - ~~[[sase#^c]]~~\n",
    "- [ ] () — READ\n",
    "  - [[dev#^task]]\n",
);

#[test]
fn simple_day_slots_match_took_and_manual() {
    // Ending now plus the tail after the last session; no middle gaps.
    check_offer_day("bob-cli-took-offer-simple", TASK, SIMPLE_DAY, 2);
}

#[test]
fn erase_day_refuse_matches_took() {
    // The session ends exactly at the ceiling, so a full-length answer
    // would erase it and refuses even with `!`; the tail is empty, so no
    // `after_last` slot appears.
    check_offer_day("bob-cli-took-offer-erase", TASK, ERASE_DAY, 2);
}

#[test]
fn rich_day_slots_match_took_and_manual() {
    // Ending now, tail, one plain gap, and one annotated gap.
    check_offer_day("bob-cli-took-offer-rich", TASK, RICH_DAY, 4);
}

#[test]
fn annotated_gap_marks_the_slot_but_stays_selectable() {
    let (_t, vault, day) =
        offer_vault("bob-cli-took-offer-annotated", TASK, RICH_DAY);
    let value = run_json(&vault, &day, &["--dry-run"], &["!dev:task"]);
    let slots = value["past_record"]["slots"]
        .as_array()
        .expect("slots array");
    let annotated = slots
        .iter()
        .find(|slot| slot["key"] == "gap-1230")
        .expect("gap-1230 slot");
    assert_eq!(annotated["gap"]["note"], "◦ lunch");
    assert_eq!(annotated["label"], "gap 1230 ◦ lunch");
}

#[test]
fn running_session_is_ineligible() {
    let (_t, vault, day) = offer_vault(
        "bob-cli-took-offer-running",
        "- [*] #task Fix flaky gkeep test ^fix-flaky\n",
        concat!(
            "## Pomodoros\n",
            "- [ ] (**1400-1430**) — CAPTURE\n",
            "  - [[sase#^other]]\n",
            "- [ ] () — READ\n",
            "  - [[dev#^task]]\n",
        ),
    );
    write_file(&vault.join("sase.md"), "- [*] #task Other live ^other\n");
    write_file(&vault.join("dev.md"), TASK);
    let value = run_json(&vault, &day, &["--dry-run"], &["!dev:task"]);
    let offer = &value["past_record"];
    assert_eq!(offer["supported"], true);
    assert_eq!(offer["eligible"], false);
    assert_eq!(offer["reason"], "running_session");
    assert!(offer.get("slots").is_none(), "{offer}");
}

#[test]
fn off_clock_task_reports_off_clock() {
    const OFF_TASK: &str =
        "- [ ] Read Claude reset support request #task #off ^task\n";
    let (_t, vault, day) =
        offer_vault("bob-cli-took-offer-offclock", OFF_TASK, SIMPLE_DAY);
    let value = run_json(&vault, &day, &["--dry-run"], &["!dev:task"]);
    let offer = &value["past_record"];
    assert_eq!(offer["eligible"], true, "{offer}");
    assert_eq!(offer["clock"], "off", "{offer}");
    let took_value =
        run_json(&vault, &day, &["--dry-run", "-T", "1"], &["!dev:task"]);
    assert_eq!(took_value["took"]["row"]["clock"], "off");
    assert_eq!(took_value["took"]["row"]["window"], "1450-1455");
}

#[test]
fn commit_omits_past_record() {
    let (_t, vault, day) =
        offer_vault("bob-cli-took-offer-commit", TASK, SIMPLE_DAY);
    let dry = run_json(&vault, &day, &["--dry-run"], &["!dev:task"]);
    assert_eq!(dry["past_record"]["eligible"], true);
    let value = run_json(&vault, &day, &[], &["!dev:task"]);
    assert!(value.get("past_record").is_none(), "{value}");
    assert!(value.get("took").is_none(), "{value}");
}
