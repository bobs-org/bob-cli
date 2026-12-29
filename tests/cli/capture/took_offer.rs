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
    now: &str,
    vault: &Path,
    day: &Path,
    extra: &[&str],
    text: &[&str],
) -> std::process::Output {
    let mut command = bob_command();
    command
        .env("BOB_NOW", now)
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
    run_json_at(NOW, vault, day, extra, text)
}

fn run_json_at(
    now: &str,
    vault: &Path,
    day: &Path,
    extra: &[&str],
    text: &[&str],
) -> serde_json::Value {
    let mut flags = vec!["-f", "json"];
    flags.extend(extra.iter().copied());
    let output = run_capture(now, vault, day, &flags, text);
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn run_raw(
    now: &str,
    vault: &Path,
    day: &Path,
    extra: &[&str],
    text: &[&str],
) -> (std::process::ExitStatus, serde_json::Value) {
    let mut flags = vec!["-f", "json"];
    flags.extend(extra.iter().copied());
    let output = run_capture(now, vault, day, &flags, text);
    let value = serde_json::from_str(stdout(&output).trim())
        .expect("capture JSON envelope");
    (output.status, value)
}

/// One fixture day and the offer it must produce.
struct OfferDay<'a> {
    name: &'a str,
    now: &'a str,
    body: &'a str,
    /// Every slot key, in order.
    slots: &'a [&'a str],
    /// The default answer. It is always slot 0 and one block.
    default: &'a str,
    /// What follows the count in the slot before a running timer.
    before: &'a str,
}

impl OfferDay<'_> {
    fn vault(&self, suffix: &str) -> (TempDir, PathBuf, PathBuf) {
        offer_vault(&format!("{}-{suffix}", self.name), TASK, self.body)
    }
}

/// Run the dry-run offer, and check every option against `-T` and its manual
/// draft in a fresh vault. Returns the offer for exact window assertions.
fn check_offer_day(fixture: &OfferDay<'_>) -> serde_json::Value {
    let OfferDay { name, now, .. } = *fixture;
    let (_t, vault, day) = fixture.vault("offer");
    let value = run_json_at(now, &vault, &day, &["--dry-run"], &["!dev:task"]);
    let offer = &value["past_record"];
    assert_eq!(offer["supported"], true, "{name}");
    assert_eq!(offer["eligible"], true, "{name}: {offer}");
    assert_eq!(
        offer["default"],
        serde_json::json!({"slot": 0, "n": 1, "answer": fixture.default}),
        "{name}"
    );
    let slots = offer["slots"].as_array().expect("slots array");
    let keys: Vec<&str> = slots
        .iter()
        .map(|slot| slot["key"].as_str().expect("slot key"))
        .collect();
    assert_eq!(keys, fixture.slots, "{name}: {offer}");
    for (index, slot) in slots.iter().enumerate() {
        let key = keys[index];
        let options = slot["options"].as_array().expect("options array");
        assert_eq!(options.len(), 9, "{name} slot {index}");
        for option in options {
            let n = option["n"].as_u64().expect("n");
            let verdict = option["verdict"].as_str().expect("verdict");
            let (_o, vault, day) = fixture.vault(&format!("{key}-{n}"));
            match verdict {
                "ok" | "trim" => {
                    let answer = option["answer"].as_str().expect("answer");
                    let window = option["window"].as_str().expect("window");
                    assert!(
                        option["minutes"].as_u64().expect("minutes") > 0,
                        "{name} {answer}: minutes must be positive"
                    );
                    assert_eq!(answer.ends_with('!'), verdict == "trim");
                    // `-T <answer>` dry-run writes exactly the window.
                    let took = run_json_at(
                        now,
                        &vault,
                        &day,
                        &["--dry-run", "-T", answer],
                        &["!dev:task"],
                    );
                    assert_eq!(
                        took["took"]["row"]["window"], window,
                        "{name} -T {answer}"
                    );
                    // The manual draft records the same window. It is absent
                    // only when `x=` refuses it.
                    let row = offer["name"].as_str().unwrap_or_default();
                    let draft = format!("x={}{answer}", row.to_lowercase());
                    let (status, manual) = run_raw(
                        now,
                        &vault,
                        &day,
                        &["--dry-run"],
                        &[option["manual"].as_str().unwrap_or(&draft)],
                    );
                    assert_eq!(
                        status.success(),
                        option["manual"].is_string(),
                        "{name} manual {option}: {manual}"
                    );
                    if status.success() {
                        let past = &manual["pomodoro_past"]["window"];
                        let manual_window = format!(
                            "{}-{}",
                            past["start"].as_str().unwrap_or("?"),
                            past["end"].as_str().unwrap_or("?")
                        );
                        assert_eq!(manual_window, window, "{name} {option}");
                    }
                }
                "refuse" => {
                    for field in ["answer", "window", "manual"] {
                        assert!(option.get(field).is_none(), "{name} {option}");
                    }
                    // Rebuild the raw answer the slot would have offered.
                    let raw = match key {
                        "now" => format!("{n}"),
                        "after_last" => format!("{n}~"),
                        "before_running" => format!("{n}{}", fixture.before),
                        _ => format!(
                            "{n}~{}",
                            slot["edge"].as_str().unwrap_or_default()
                        ),
                    };
                    let (status, refused) = run_raw(
                        now,
                        &vault,
                        &day,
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
    offer.clone()
}

/// The windows of one slot by count, with `-` for a refusal.
fn windows(offer: &serde_json::Value, slot: usize, counts: usize) -> String {
    let options = offer["slots"][slot]["options"].as_array().expect("options");
    options[..counts]
        .iter()
        .map(|option| option["window"].as_str().unwrap_or("-"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A day that ends with the planned task under `() — QUESTION`.
fn timer_day(rows: &str) -> String {
    format!("## Pomodoros\n\n{rows}- [ ] () — QUESTION\n  - [[dev#^task]]\n")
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
    let offer = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-simple",
        now: NOW,
        body: SIMPLE_DAY,
        slots: &["now", "after_last"],
        default: "1",
        before: "",
    });
    assert_eq!(offer["zero"]["disposition"], "consumed");
    assert_eq!(offer["zero"]["label"], "no session");
}

#[test]
fn erase_day_refuse_matches_took() {
    // The session ends exactly at the ceiling, so a full-length answer
    // would erase it and refuses even with `!`; the tail is empty, so no
    // `after_last` slot appears.
    let offer = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-erase",
        now: NOW,
        body: ERASE_DAY,
        slots: &["now", "gap-1230"],
        default: "1",
        before: "",
    });
    assert_eq!(offer["zero"]["disposition"], "consumed");
    assert_eq!(offer["zero"]["label"], "no session");
}

#[test]
fn rich_day_slots_match_took_and_manual() {
    // Ending now, tail, one plain gap, and one annotated gap.
    let offer = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-rich",
        now: NOW,
        body: RICH_DAY,
        slots: &["now", "after_last", "gap-1355", "gap-1230"],
        default: "1",
        before: "",
    });
    assert_eq!(offer["zero"]["disposition"], "consumed");
    assert_eq!(offer["zero"]["label"], "no session");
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

const PLAN: &str = "- [ ] (**1025-1050**) — PLAN\n  - [[sase#^plan]]\n";
const AT_1030: &str = "2026-12-16 10:30:00";

#[test]
fn a_running_timer_moves_the_first_slot_before_it() {
    let body = timer_day(&format!(
        "- [x] (**0930-1010** [t:: 40m]) — BUILD\n  - ~~[[sase#^a]]~~\n{PLAN}"
    )) + "\n## Gaps\n\n- **1010** ◦ Late swings\n";
    let offer = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-timer",
        now: AT_1030,
        body: &body,
        slots: &["before_running", "gap-1010"],
        default: "1~1025+",
        before: "~1025+",
    });
    let first = &offer["slots"][0];
    assert_eq!(first["kind"], "before_running");
    assert_eq!(first["label"], "before PLAN 1025");
    assert_eq!(first["edge"], "1025");
    assert_eq!(first["rounded"], 0);
    assert_eq!(
        first["gap"],
        serde_json::json!({
            "start": "1010", "end": "1025", "minutes": 15,
            "note": "◦ Late swings",
        })
    );
    assert_eq!(
        windows(&offer, 0, 4),
        "1020-1025 1015-1025 1010-1025 1005-1025"
    );
    assert_eq!(first["options"][3]["verdict"], "trim");
    assert_eq!(offer["zero"]["disposition"], "joined");
    assert_eq!(offer["zero"]["label"], "no new session · joins PLAN");
}

#[test]
fn only_an_exact_five_minute_gap_hides_behind_the_slot_before_it() {
    let day = |end: &str| {
        timer_day(&format!(
            "- [x] (**0930-{end}** [t:: 50m]) — BUILD\n  - ~~[[sase#^a]]~~\n{PLAN}"
        ))
    };
    let exact = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-five",
        now: AT_1030,
        body: &day("1020"),
        slots: &["before_running"],
        default: "1~1025+",
        before: "~1025+",
    });
    assert_eq!(windows(&exact, 0, 2), "1020-1025 1015-1025");
    // A cut to three minutes and a trim to five are different answers.
    let short = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-three",
        now: AT_1030,
        body: &day("1022"),
        slots: &["before_running", "gap-1022"],
        default: "1~1025+!",
        before: "~1025+",
    });
    assert_eq!(windows(&short, 0, 1), "1020-1025");
    assert_eq!(windows(&short, 1, 1), "1022-1025");
    assert_eq!(short["slots"][1]["options"][0]["minutes"], 3);
}

#[test]
fn a_back_to_back_timer_trims_or_refuses() {
    let day = |start: &str| {
        timer_day(&format!(
            "- [x] (**{start}-1025** [t:: 25m]) — BUILD\n  - ~~[[sase#^a]]~~\n{PLAN}"
        ))
    };
    let trims = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-trim",
        now: AT_1030,
        body: &day("1000"),
        slots: &["before_running"],
        default: "1~1+!",
        before: "~1+",
    });
    assert!(trims["slots"][0].get("gap").is_none());
    assert_eq!(
        windows(&trims, 0, 5),
        "1020-1025 1015-1025 1010-1025 1005-1025 -"
    );
    assert_eq!(
        trims["slots"][0]["options"][0]["trim"],
        serde_json::json!({"name": "BUILD", "minutes": 5})
    );
    // Taking all of a five-minute session would erase it.
    let refuses = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-no-room",
        now: AT_1030,
        body: &day("1020"),
        slots: &["before_running"],
        default: "1~1+",
        before: "~1+",
    });
    assert_eq!(windows(&refuses, 0, 9), "- - - - - - - - -");
}

#[test]
fn a_timer_can_be_the_first_row_of_the_day() {
    let first = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-first",
        now: AT_1030,
        body: &timer_day(PLAN),
        slots: &["before_running"],
        default: "1~1025+",
        before: "~1025+",
    });
    assert_eq!(first["slots"][0]["gap"]["start"], "0000");
    assert_eq!(windows(&first, 0, 1), "1020-1025");
    // Nothing comes before midnight, but `0` still works.
    let midnight = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-midnight",
        now: "2026-12-16 00:10:00",
        body: &timer_day("- [ ] (**0000-0025**)\n  - [[sase#^plan]]\n"),
        slots: &["before_running"],
        default: "1~0000+",
        before: "~0000+",
    });
    assert_eq!(midnight["slots"][0]["label"], "before 0000");
    assert_eq!(windows(&midnight, 0, 9), "- - - - - - - - -");
    assert_eq!(
        midnight["zero"]["label"],
        "no new session · joins 00:00–00:25"
    );
}

#[test]
fn ending_now_returns_once_the_timer_ran_out() {
    let body = timer_day(PLAN);
    let day = |name, now, slots, default| {
        check_offer_day(&OfferDay {
            name,
            now,
            body: &body,
            slots,
            default,
            before: "~1025+",
        })
    };
    let at_end = day(
        "bob-cli-took-offer-at-end",
        "2026-12-16 10:50:00",
        &["before_running"],
        "1~1025+",
    );
    assert_eq!(windows(&at_end, 0, 1), "1020-1025");
    let after = day(
        "bob-cli-took-offer-after-end",
        "2026-12-16 10:51:00",
        &["now", "before_running"],
        "1",
    );
    assert_eq!(windows(&after, 0, 2), "1050-1055 -");
    let later = day(
        "bob-cli-took-offer-overdue",
        "2026-12-16 11:10:00",
        &["now", "before_running"],
        "1",
    );
    assert_eq!(windows(&later, 0, 1), "1105-1110");
    assert_eq!(windows(&later, 1, 1), "1020-1025");
    assert_eq!(later["zero"]["label"], "no new session · joins PLAN");
}

#[test]
fn the_earliest_timer_sets_the_slot_and_the_first_one_takes_the_link() {
    let offer = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-reversed",
        now: "2026-12-16 10:45:00",
        body: &timer_day(&format!(
            "- [ ] (**1040-1105**) — FIX\n  - [[sase#^a]]\n{PLAN}"
        )),
        slots: &["before_running"],
        default: "1~1025+",
        before: "~1025+",
    });
    assert_eq!(offer["slots"][0]["label"], "before PLAN 1025");
    assert_eq!(offer["zero"]["label"], "no new session · joins FIX");
}

#[test]
fn a_childless_timer_moves_the_slot_but_takes_no_link() {
    let offer = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-childless",
        now: AT_1030,
        body: &timer_day("- [ ] (**1025-1050**) — PLAN\n"),
        slots: &["before_running"],
        default: "1~1025+",
        before: "~1025+",
    });
    assert_eq!(offer["zero"]["disposition"], "consumed");
    assert_eq!(offer["zero"]["label"], "no session");
}

#[test]
fn a_future_timer_only_limits_the_windows_it_overlaps() {
    let offer = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-future",
        now: "2026-12-16 10:31:00",
        body: &timer_day(concat!(
            "- [x] (**0930-1000** [t:: 30m]) — BUILD\n",
            "  - ~~[[sase#^a]]~~\n",
            "- [ ] (**1033-1058**) — PLAN\n",
            "  - [[sase#^plan]]\n",
        )),
        slots: &["now", "after_last"],
        default: "1",
        before: "",
    });
    assert_eq!(offer["slots"][0]["options"][0]["verdict"], "refuse");
    assert_eq!(windows(&offer, 1, 1), "1000-1005");
    assert_eq!(offer["zero"]["disposition"], "consumed");
}

#[test]
fn a_running_namesake_drops_only_the_manual_drafts_that_refuse() {
    let body =
        format!("## Pomodoros\n\n{PLAN}- [ ] () — PLAN\n  - [[dev#^task]]\n");
    let offer = check_offer_day(&OfferDay {
        name: "bob-cli-took-offer-namesake",
        now: "2026-12-16 11:10:00",
        body: &body,
        slots: &["now", "before_running"],
        default: "1",
        before: "~1025+",
    });
    let slots = &offer["slots"];
    assert!(slots[0]["options"][0].get("manual").is_none(), "{offer}");
    assert_eq!(slots[1]["options"][0]["manual"], "x=plan1~1025+");
    assert_eq!(
        offer["zero"]["label"],
        "no new session · joins PLAN 10:25–10:50"
    );
}

#[test]
fn a_link_under_the_timer_is_ineligible() {
    let (_t, vault, day) = offer_vault(
        "bob-cli-took-offer-running",
        TASK,
        concat!(
            "## Pomodoros\n",
            "- [ ] (**1440-1505**) — READ\n",
            "  - [[dev#^task]]\n",
        ),
    );
    let value = run_json(&vault, &day, &["--dry-run"], &["!dev:task"]);
    let offer = &value["past_record"];
    assert_eq!(
        offer,
        &serde_json::json!({
            "supported": true, "eligible": false, "reason": "running_session",
        })
    );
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
