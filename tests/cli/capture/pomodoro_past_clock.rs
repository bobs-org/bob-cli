//! Clock-pinned past recordings (`x=~HHMM` / `x=~HHMM+`).

use crate::support::*;
use std::fs;

const NOW: &str = "2026-11-04 09:13:00";

fn write_day(vault: &std::path::Path, body: &str) -> std::path::PathBuf {
    let day = vault.join("2026").join("20261104.md");
    write_file(&day, body);
    day
}

fn clock_vault(
    name: &str,
    day_body: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_file(
        &vault.join("bob.md"),
        "## Tasks\n\n- [ ] #task First [created::2026-11-01] ^t1\n",
    );
    let day = write_day(&vault, day_body);
    (temp, vault, day)
}

fn example_day() -> &'static str {
    concat!(
        "## Pomodoros\n",
        "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
        "- [x] (**0830-0900** [t:: 30m]) — BUILD\n",
        "- [ ] () — CHORE\n",
        "\t- [[bob#^t1]]\n",
        "- [ ] () — READ\n",
        "\t- [[bob#^t1]]\n",
    )
}

fn run_json(
    vault: &std::path::Path,
    day: &std::path::Path,
    now: &str,
    args: &[&str],
) -> serde_json::Value {
    let output = bob_command()
        .env("BOB_NOW", now)
        .env("BOB_DAY_FILE", day)
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .args(args)
        .output()
        .expect("run bob capture");
    assert_success(&output);
    serde_json::from_str::<serde_json::Value>(stdout(&output).trim())
        .expect("capture JSON")
}

fn run_dry_json(
    vault: &std::path::Path,
    day: &std::path::Path,
    now: &str,
    args: &[&str],
) -> serde_json::Value {
    let output = bob_command()
        .env("BOB_NOW", now)
        .env("BOB_DAY_FILE", day)
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .arg("--")
        .args(args)
        .output()
        .expect("run bob capture dry-run");
    assert_success(&output);
    serde_json::from_str::<serde_json::Value>(stdout(&output).trim())
        .expect("capture JSON")
}

fn run_expect_error(
    vault: &std::path::Path,
    day: &std::path::Path,
    now: &str,
    args: &[&str],
) -> String {
    let output = bob_command()
        .env("BOB_NOW", now)
        .env("BOB_DAY_FILE", day)
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .args(args)
        .output()
        .expect("run bob capture");
    assert!(
        !output.status.success(),
        "expected failure: {}",
        format_output(&output)
    );
    format!("{}{}", stdout(&output), stderr(&output))
}

fn past_of(value: &serde_json::Value) -> &serde_json::Value {
    value.get("pomodoro_past").expect("pomodoro_past")
}

fn record_items(value: &serde_json::Value) -> Vec<serde_json::Value> {
    if let Some(captures) = value.get("captures").and_then(|v| v.as_array())
        && !captures.is_empty()
    {
        return captures.clone();
    }
    vec![value.clone()]
}

#[test]
fn clock_start_pin_fills_the_thirty_minute_gap_on_a_fresh_row() {
    let (_t, vault, day) = clock_vault("bob-cli-clock-gap", example_day());
    let before = fs::read_to_string(&day).expect("before");
    let dry = run_dry_json(&vault, &day, NOW, &["x=~0800"]);
    let value = run_json(&vault, &day, NOW, &["x=~0800"]);
    assert_eq!(past_of(&dry)["window"], past_of(&value)["window"]);
    let past = past_of(&value);
    assert_eq!(
        past["window"],
        serde_json::json!({"start": "0800", "end": "0830", "minutes": 30})
    );
    assert_eq!(past["closed_at"], "0830");
    assert_eq!(past["anchor"], "0913");
    assert_eq!(past["target"]["source"], "created");
    assert_eq!(past["segment"]["kind"], "clock");
    assert_eq!(past["segment"]["raw"], "~0800");
    assert_eq!(past["segment"]["edge"], "start");
    let after = fs::read_to_string(&day).expect("after");
    assert!(after.contains("- [x] (**0800-0830** [t:: 30m])"), "{after}");
    assert!(
        after.contains("- [ ] () — CHORE\n\t- [[bob#^t1]]"),
        "placeholders stay byte-identical:\n{after}"
    );
    assert!(
        after.contains("- [ ] () — READ\n\t- [[bob#^t1]]"),
        "{after}"
    );
    let (_t2, v2, d2) = clock_vault("bob-cli-clock-gap-dry", example_day());
    let dry_before = fs::read_to_string(&d2).expect("dry before");
    let _ = run_dry_json(&v2, &d2, NOW, &["x=~0800"]);
    let dry_after = fs::read_to_string(&d2).expect("dry after");
    assert_eq!(dry_after, dry_before, "dry-run writes nothing");
    let _ = before;
}

#[test]
fn clock_end_pin_at_session_start_fills_the_preceding_gap() {
    let (_t, vault, day) = clock_vault("bob-cli-clock-end", example_day());
    let value = run_json(&vault, &day, NOW, &["x=~0830+"]);
    let past = past_of(&value);
    assert_eq!(
        past["window"],
        serde_json::json!({"start": "0800", "end": "0830", "minutes": 30})
    );
    assert_eq!(past["segment"]["edge"], "end");
    assert_eq!(past["target"]["source"], "created");
}

#[test]
fn clock_tail_is_thirteen_minutes_to_exact_now() {
    let (_t, vault, day) = clock_vault("bob-cli-clock-tail", example_day());
    let value = run_json(&vault, &day, NOW, &["x=~0900"]);
    let past = past_of(&value);
    assert_eq!(
        past["window"],
        serde_json::json!({"start": "0900", "end": "0913", "minutes": 13})
    );
    assert_eq!(past["closed_at"], "0913");
    let after = fs::read_to_string(&day).expect("after");
    assert!(after.contains("(**0900-0913** [t:: 13m])"), "{after}");
}

#[test]
fn clock_head_start_at_midnight() {
    let (_t, vault, day) = clock_vault("bob-cli-clock-head", example_day());
    let value = run_json(&vault, &day, NOW, &["x=~0000"]);
    assert_eq!(
        past_of(&value)["window"],
        serde_json::json!({"start": "0000", "end": "0730", "minutes": 450})
    );
}

#[test]
fn clock_occupied_and_horizon_and_invalid_pins_teach() {
    let (_t, vault, day) = clock_vault("bob-cli-clock-refuse", example_day());
    let before = fs::read_to_string(&day).expect("before");
    let occupied = run_expect_error(&vault, &day, NOW, &["x=~0830"]);
    assert!(occupied.contains("inside BUILD"), "{occupied}");
    assert!(occupied.contains("x=~0800"), "{occupied}");
    assert!(occupied.contains("x=~0900"), "{occupied}");
    let occupied_bang = run_expect_error(&vault, &day, NOW, &["x=~0830!"]);
    assert!(occupied_bang.contains("inside BUILD"), "{occupied_bang}");
    let horizon = run_expect_error(&vault, &day, NOW, &["x=~0913"]);
    assert!(horizon.contains("at or after now"), "{horizon}");
    let late = run_expect_error(&vault, &day, NOW, &["x=~2359"]);
    assert!(late.contains("at or after now"), "{late}");
    let no_stretch = run_expect_error(&vault, &day, NOW, &["x=~0800+"]);
    assert!(
        no_stretch.contains("does not match an uncovered stretch"),
        "{no_stretch}"
    );
    let after = fs::read_to_string(&day).expect("after");
    assert_eq!(after, before, "refusals preserve bytes");
}

#[test]
fn clock_no_timed_rows_refuses() {
    let (_t, vault, day) =
        clock_vault("bob-cli-clock-empty", "## Pomodoros\n- [ ] () — CHORE\n");
    let err = run_expect_error(&vault, &day, NOW, &["x=~0800"]);
    assert!(err.contains("timed Pomodoro"), "{err}");
    assert!(err.contains("x="), "{err}");
}

#[test]
fn clock_eighty_five_and_seventeen_minute_gaps() {
    let lunch = concat!(
        "## Pomodoros\n",
        "- [x] (**0900-1130** [t:: 150m]) — WORK\n",
        "- [x] (**1255-1300** [t:: 5m]) — AFTER\n",
        "- [ ] () — CHORE\n",
    );
    let (_t, vault, day) = clock_vault("bob-cli-clock-85", lunch);
    let value = run_json(&vault, &day, "2026-11-04 13:00:00", &["x=~1130"]);
    assert_eq!(
        past_of(&value)["window"],
        serde_json::json!({"start": "1130", "end": "1255", "minutes": 85})
    );
    let seventeen = concat!(
        "## Pomodoros\n",
        "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
        "- [x] (**0817-0830** [t:: 13m]) — MID\n",
        "- [ ] () — CHORE\n",
    );
    let (_t2, v2, d2) = clock_vault("bob-cli-clock-17", seventeen);
    let value = run_json(&v2, &d2, NOW, &["x=~0800"]);
    assert_eq!(
        past_of(&value)["window"],
        serde_json::json!({"start": "0800", "end": "0817", "minutes": 17})
    );
}

#[test]
fn clock_named_pin_reuses_its_placeholder_and_keeps_its_links() {
    let (_t, vault, day) = clock_vault("bob-cli-clock-named", example_day());
    let value = run_json(&vault, &day, NOW, &["x=chore~0800"]);
    assert_eq!(past_of(&value)["target"]["source"], "placeholder");
    assert_eq!(past_of(&value)["name"], "CHORE");
    let after = fs::read_to_string(&day).expect("after");
    assert!(
        after.contains(
            "- [x] (**0800-0830** [t:: 30m]) — CHORE\n\t- 🍅 [[bob#^t1]]"
        ),
        "{after}"
    );
    assert!(
        after.contains("- [ ] () — CHORE\n\t- [[bob#^t1]]"),
        "the carried continuation keeps its open link:\n{after}"
    );
    assert_eq!(after.matches("— CHORE").count(), 2, "{after}");

    let quoted = {
        let (_t2, v2, d2) = clock_vault("bob-cli-clock-quoted", example_day());
        run_json(&v2, &d2, NOW, &["x=#\"DEEP WORK\"~0800"])
    };
    assert_eq!(past_of(&quoted)["target"]["source"], "created");
    assert_eq!(past_of(&quoted)["name"], "DEEP WORK");
}

#[test]
fn named_clock_screencast_reuses_build_and_matches_tail_suffix() {
    let day_body = concat!(
        "## Pomodoros\n",
        "- [x] (**0805-0830** [t:: 25m]) — PLAN\n",
        "- [ ] () — BUILD\n",
        "\t- [[bob#^t1]]\n",
        "\t- [[bob#^t2]]\n",
        "- [ ] () — READ\n",
        "\t- [[bob#^t3]]\n",
    );
    let (_t, vault, day) = clock_vault("bob-cli-clock-screencast", day_body);
    write_file(
        &vault.join("bob.md"),
        concat!(
            "## Tasks\n",
            "- [ ] #task First [created::2026-11-01] ^t1\n",
            "- [ ] #task Second [created::2026-11-01] ^t2\n",
            "- [ ] #task Reading [created::2026-11-01] ^t3\n",
        ),
    );
    let before = fs::read_to_string(&day).expect("before");
    let dry =
        run_dry_json(&vault, &day, "2026-11-04 08:40:00", &["x=build1~0755"]);
    assert_eq!(past_of(&dry)["target"]["source"], "placeholder", "{dry}");
    assert_eq!(past_of(&dry)["name"], "BUILD", "{dry}");
    assert_eq!(
        past_of(&dry)["window"],
        serde_json::json!({"start": "0755", "end": "0800", "minutes": 5}),
        "{dry}"
    );
    assert_eq!(fs::read_to_string(&day).expect("dry-run day"), before);

    let value =
        run_json(&vault, &day, "2026-11-04 08:40:00", &["x=build1~0755"]);
    assert_eq!(
        past_of(&value)["target"]["source"],
        "placeholder",
        "{value}"
    );
    let after = fs::read_to_string(&day).expect("after");
    assert!(
        after.contains(
            "- [x] (**0755-0800** [t:: 5m]) — BUILD\n\t- 🍅 [[bob#^t1]]\n\t- 🍅 [[bob#^t2]]"
        ),
        "the selected BUILD lineup is recorded:\n{after}"
    );
    assert!(
        after.contains("- [ ] () — BUILD\n\t- [[bob#^t1]]\n\t- [[bob#^t2]]"),
        "the active links carry to a BUILD continuation:\n{after}"
    );
    assert_eq!(after.matches("— BUILD").count(), 2, "{after}");
    assert!(
        after.contains("- [ ] () — READ\n\t- [[bob#^t3]]"),
        "the unrelated READ placeholder stays byte-identical:\n{after}"
    );

    let (_tail_temp, tail_vault, tail_day) =
        clock_vault("bob-cli-clock-screencast-tail", day_body);
    let (_pin_temp, pin_vault, pin_day) =
        clock_vault("bob-cli-clock-screencast-pin", day_body);
    for vault in [&tail_vault, &pin_vault] {
        write_file(
            &vault.join("bob.md"),
            concat!(
                "## Tasks\n",
                "- [ ] #task First [created::2026-11-01] ^t1\n",
                "- [ ] #task Second [created::2026-11-01] ^t2\n",
                "- [ ] #task Reading [created::2026-11-01] ^t3\n",
            ),
        );
    }
    let tail = run_json(
        &tail_vault,
        &tail_day,
        "2026-11-04 08:40:00",
        &["x=build1~"],
    );
    let pin = run_json(
        &pin_vault,
        &pin_day,
        "2026-11-04 08:40:00",
        &["x=build1~0830"],
    );
    assert_eq!(past_of(&tail)["window"], past_of(&pin)["window"]);
    assert_eq!(
        fs::read(&tail_day).expect("tail result"),
        fs::read(&pin_day).expect("clock pin result"),
        "the tail suffix and clock pin should write identical bytes"
    );
}

#[test]
fn clock_named_pin_skips_running_namesake_and_falls_back_when_unmatched() {
    let day_body = concat!(
        "## Pomodoros\n",
        "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
        "- [ ] (**0900-0930** [t:: 30m]) — BUILD\n",
        "- [ ] () — BUILD\n",
    );
    let (_t, vault, day) = clock_vault("bob-cli-clock-running-name", day_body);
    let value = run_json(&vault, &day, NOW, &["x=build~0800"]);
    assert_eq!(
        past_of(&value)["target"]["source"],
        "placeholder",
        "{value}"
    );
    let after = fs::read_to_string(&day).expect("after");
    assert!(
        after.contains("- [ ] (**0900-0930** [t:: 30m]) — BUILD"),
        "the running namesake stays untouched:\n{after}"
    );

    let (_t2, v2, d2) = clock_vault(
        "bob-cli-clock-running-only-name",
        concat!(
            "## Pomodoros\n",
            "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
            "- [ ] (**0900-0930** [t:: 30m]) — BUILD\n",
        ),
    );
    let value = run_json(&v2, &d2, NOW, &["x=build~0800"]);
    assert_eq!(past_of(&value)["target"]["source"], "created", "{value}");
}

#[test]
fn clock_named_pin_with_completed_only_match_creates_a_fresh_row() {
    let (_t, vault, day) = clock_vault(
        "bob-cli-clock-completed-name",
        "## Pomodoros\n- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
    );
    let value = run_json(&vault, &day, NOW, &["x=plan~0800"]);
    assert_eq!(past_of(&value)["target"]["source"], "created", "{value}");
    assert_eq!(past_of(&value)["name"], "PLAN", "{value}");
}

#[test]
fn clock_unnamed_creates_without_a_planned_placeholder() {
    let (_t, vault, day) = clock_vault(
        "bob-cli-clock-no-ph",
        concat!(
            "## Pomodoros\n",
            "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
            "- [x] (**0830-0900** [t:: 30m]) — BUILD\n",
        ),
    );
    let value = run_json(&vault, &day, NOW, &["x=~0800"]);
    assert_eq!(past_of(&value)["target"]["source"], "created");
    let after = fs::read_to_string(&day).expect("after");
    assert!(after.contains("- [x] (**0800-0830** [t:: 30m])"), "{after}");
    assert!(!after.contains("- [ ] () — CHORE"), "{after}");
}

#[test]
fn clock_stacks_are_all_or_nothing_and_lay_out_in_both_directions() {
    let (_t, vault, day) =
        clock_vault("bob-cli-clock-stack-fail", example_day());
    let before = fs::read_to_string(&day).expect("before");
    let err = run_expect_error(&vault, &day, NOW, &["x=~0800", "x=read"]);
    assert!(err.contains("no room"), "{err}");
    assert_eq!(fs::read_to_string(&day).expect("after"), before);

    let (_t2, v2, d2) = clock_vault("bob-cli-clock-stack-fwd", example_day());
    let value = run_json(&v2, &d2, NOW, &["x=2email~0800", "x=read"]);
    let items = record_items(&value);
    assert_eq!(items.len(), 2, "{value}");
    assert_eq!(
        items[0]["pomodoro_past"]["window"],
        serde_json::json!({"start": "0800", "end": "0810", "minutes": 10})
    );
    assert_eq!(
        items[1]["pomodoro_past"]["window"],
        serde_json::json!({"start": "0810", "end": "0830", "minutes": 20})
    );
    assert_eq!(items[0]["pomodoro_past"]["target"]["source"], "created");
    assert_eq!(items[1]["pomodoro_past"]["target"]["source"], "placeholder");
    let after = fs::read_to_string(&d2).expect("after");
    assert!(
        after.contains("- [ ] () — CHORE\n\t- [[bob#^t1]]"),
        "{after}"
    );

    let (_t3, v3, d3) = clock_vault("bob-cli-clock-stack-back", example_day());
    let value = run_json(&v3, &d3, NOW, &["x=email", "x=2read~0830+"]);
    let items = record_items(&value);
    assert_eq!(
        items[0]["pomodoro_past"]["window"],
        serde_json::json!({"start": "0800", "end": "0820", "minutes": 20})
    );
    assert_eq!(
        items[1]["pomodoro_past"]["window"],
        serde_json::json!({"start": "0820", "end": "0830", "minutes": 10})
    );
    assert_eq!(items[0]["pomodoro_past"]["target"]["source"], "created");
    assert_eq!(items[1]["pomodoro_past"]["target"]["source"], "placeholder");
}

#[test]
fn clock_inserts_with_multiple_running_rows() {
    let body = concat!(
        "## Pomodoros\n",
        "- [x] (**0700-0730** [t:: 30m]) — PLAN\n",
        "- [ ] (**0800-0830** [t:: 30m]) — ONE\n",
        "- [ ] (**0900-0930** [t:: 30m]) — TWO\n",
        "- [ ] () — CHORE\n",
    );
    let (_t, vault, day) = clock_vault("bob-cli-clock-multi-open", body);
    let value = run_json(&vault, &day, NOW, &["x=lunch~0000"]);
    assert_eq!(past_of(&value)["target"]["source"], "created");
    assert_eq!(
        past_of(&value)["window"],
        serde_json::json!({"start": "0000", "end": "0700", "minutes": 420})
    );
    let after = fs::read_to_string(&day).expect("after");
    assert!(after.contains("— ONE"), "{after}");
    assert!(after.contains("— TWO"), "{after}");
    assert!(after.contains("- [ ] () — CHORE"), "{after}");
}

#[test]
fn clock_typed_overflow_uses_existing_repair_rules() {
    let (_t, vault, day) = clock_vault("bob-cli-clock-trim", example_day());
    let err = run_expect_error(&vault, &day, NOW, &["x=8~0800"]);
    assert!(err.contains("BUILD"), "{err}");
    assert!(err.contains("add !"), "{err}");
    let value = run_json(&vault, &day, NOW, &["x=8~0800!"]);
    assert_eq!(
        past_of(&value)["window"],
        serde_json::json!({"start": "0800", "end": "0840", "minutes": 40})
    );
    let trims = past_of(&value)["trims"].as_array().expect("trims");
    assert_eq!(trims[0]["name"], "BUILD");
    assert_eq!(trims[0]["before"], "0830-0900");
    assert_eq!(trims[0]["after"], "0840-0900");
}

#[test]
fn clock_running_wall_and_overdue_open_row() {
    let running = concat!(
        "## Pomodoros\n",
        "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
        "- [x] (**0830-0900** [t:: 30m]) — BUILD\n",
        "- [ ] (**0905-0930** [t:: 25m]) — WORK\n",
        "- [ ] () — CHORE\n",
    );
    let (_t, vault, day) = clock_vault("bob-cli-clock-wall", running);
    let value = run_json(&vault, &day, NOW, &["x=~0900"]);
    assert_eq!(
        past_of(&value)["window"],
        serde_json::json!({"start": "0900", "end": "0905", "minutes": 5})
    );
    let overdue = concat!(
        "## Pomodoros\n",
        "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
        "- [ ] (**0800-0830** [t:: 30m]) — LATE\n",
        "- [ ] () — CHORE\n",
    );
    let (_t2, v2, d2) = clock_vault("bob-cli-clock-overdue", overdue);
    let err = run_expect_error(&v2, &d2, NOW, &["x=~0810"]);
    assert!(
        err.contains("inside LATE") || err.contains("inside session"),
        "{err}"
    );
}

#[test]
fn clock_close_and_repair_suffixes_still_parse_on_the_token() {
    let (_t, vault, day) = clock_vault("bob-cli-clock-close", example_day());
    let value = run_json(&vault, &day, NOW, &["x=note~0800="]);
    assert_eq!(past_of(&value)["window"]["minutes"], 30);
    assert_eq!(past_of(&value)["name"], "NOTE");
    assert_eq!(past_of(&value)["repair"], false);
}
