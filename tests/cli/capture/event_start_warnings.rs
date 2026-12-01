//! Non-MEET starts, extends, and shifts warn when they run past an Event Task.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::Path;

const STANDUP_DAY: &str = concat!(
    "## Events\n",
    "- [ ] #task **1200-1230** Standup ^standup\n",
    "\n",
    "## Pomodoros\n",
    "- [ ] () — BOB\n",
);

const UNTRACKED_DAY: &str = concat!(
    "## Events\n",
    "- [ ] #task **1200-1300** Lunch with Kelly #untracked [root:: love] ^lunch\n",
    "\n",
    "## Pomodoros\n",
    "- [ ] () — BOB\n",
);

fn write_day(
    name: &str,
    contents: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026/20261101.md");
    write_file(&day_file, contents);
    (temp, vault, day_file)
}

fn assert_fit_draft_same_day(
    name: &str,
    contents: &str,
    now: &str,
    uncounted: &str,
    counted: &str,
) {
    let (_left_temp, left_vault, left_day) =
        write_day(&format!("{name}-uncounted"), contents);
    let (_right_temp, right_vault, right_day) =
        write_day(&format!("{name}-counted"), contents);
    let uncounted_json =
        capture_json(&left_vault, &left_day, now, &[uncounted]);
    let counted_json = capture_json(&right_vault, &right_day, now, &[counted]);
    assert!(
        uncounted_json["pomodoro_start"]
            .get("default_fit")
            .is_some(),
        "{uncounted_json}"
    );
    assert!(
        counted_json["pomodoro_start"].get("default_fit").is_none(),
        "{counted_json}"
    );
    assert_eq!(
        fs::read_to_string(&left_day).expect("uncounted day"),
        fs::read_to_string(&right_day).expect("counted day"),
        "{name}: `{uncounted}` must write the same ledger as `{counted}`"
    );
}

fn capture_json(
    vault: &Path,
    day_file: &Path,
    now: &str,
    args: &[&str],
) -> Value {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .args(args)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", now)
        .output()
        .expect("run capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn past_event_warning(json: &Value) -> &Value {
    json["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .find(|warning| warning["code"] == "pomodoro_runs_past_event")
        .expect("run-past-event warning")
}

#[test]
fn start_warns_with_fit_draft_and_event_conflict() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-warn-start", STANDUP_DAY);
    let json = capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=5"]);
    let start = &json["pomodoro_start"];
    assert_eq!(start["start"], "1150");
    assert_eq!(start["end"], "1215");
    assert_eq!(
        start["event_conflict"],
        serde_json::json!({
            "event": {
                "title": "Standup",
                "time_range": "1200-1230",
                "line": 2,
                "off_clock": false,
                "untracked": false
            },
            "overlap_minutes": 15,
            "fit": "=2"
        })
    );
    let warning = past_event_warning(&json);
    assert_eq!(
        warning["message"],
        "⚠ BOB 1150-1215 runs 15m into Standup (1200-1230) · =2 ends at 1200"
    );
}

#[test]
fn later_start_fit_draft_keeps_the_plus_offset() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-warn-later-start", STANDUP_DAY);
    let json = capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=5+"]);
    let start = &json["pomodoro_start"];
    assert_eq!(start["start"], "1155");
    assert_eq!(start["end"], "1220");
    assert_eq!(start["later_units"], 1);
    assert_eq!(start["event_conflict"]["fit"], "=1+1");
}

#[test]
fn off_clock_event_warns_like_any_other_open_event() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-warn-untracked", UNTRACKED_DAY);
    let json = capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=5"]);
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(conflict["event"]["title"], "Lunch with Kelly");
    assert_eq!(conflict["event"]["off_clock"], true);
    assert_eq!(conflict["event"]["untracked"], true);
    assert_eq!(conflict["fit"], "=2");
}

#[test]
fn meet_sessions_do_not_warn() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-warn-meet",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1230** Standup ^standup\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] () — MEET\n",
        ),
    );
    let json =
        capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=5meet"]);
    assert!(json.get("event_conflict").is_none(), "{json}");
    assert!(
        json["pomodoro_start"].get("event_conflict").is_none(),
        "{json}"
    );
    let warnings = json["warnings"].as_array().cloned().unwrap_or_default();
    assert!(
        warnings
            .iter()
            .all(|warning| warning["code"] != "pomodoro_runs_past_event"),
        "{warnings:?}"
    );
}

#[test]
fn own_lineup_and_done_events_are_exempt() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-warn-lineup",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1230** Standup ^standup\n",
            "- [x] #task **1205-1230** Done standup ^done\n",
            "- [-] #task **1210-1230** Cancelled ^cancelled\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] () — BOB\n",
            "  - [[#^standup]]\n",
        ),
    );
    let json = capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["="]);
    assert!(
        json["pomodoro_start"].get("event_conflict").is_none(),
        "{json}"
    );
}

#[test]
fn bare_restart_fits_even_when_the_old_span_already_crossed_the_event() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-warn-restart",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1230** Standup ^standup\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1150-1215** [t:: 25m]) — BOB\n",
        ),
    );
    let json = capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["="]);
    assert!(
        json["pomodoro_start"].get("event_conflict").is_none(),
        "{json}"
    );
    assert_eq!(json["pomodoro_start"]["end"], "1200");
    assert_eq!(json["pomodoro_start"]["default_fit"]["minutes"], 10);
}

#[test]
fn counted_restart_keeps_the_old_no_rewarn_behavior() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-warn-counted-restart",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1230** Standup ^standup\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1150-1215** [t:: 25m]) — BOB\n",
        ),
    );
    let json = capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=5"]);
    assert!(
        json["pomodoro_start"].get("event_conflict").is_none(),
        "{json}"
    );
    assert!(
        json["pomodoro_start"].get("default_fit").is_none(),
        "{json}"
    );
}

#[test]
fn swap_with_fresh_timing_warns_on_a_new_crossing() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-warn-swap",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1230** Standup ^standup\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1100-1125** [t:: 25m]) — BOB\n",
            "- [ ] () — BUGS\n",
        ),
    );
    let json =
        capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=5bugs"]);
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(conflict["event"]["title"], "Standup");
    assert_eq!(conflict["fit"], "=bugs2");
}

#[test]
fn fresh_timing_swap_fits_but_kept_ledger_swap_does_not() {
    let fresh = concat!(
        "## Events\n",
        "- [ ] #task **1200-1230** Standup ^standup\n",
        "\n",
        "## Pomodoros\n",
        "- [ ] (**1100-1125** [t:: 25m]) — BOB\n",
        "- [ ] () — BUGS\n",
    );
    let (_temp, vault, day_file) =
        write_day("bob-cli-default-fit-fresh-swap", fresh);
    let json =
        capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=+bugs"]);
    assert_eq!(json["pomodoro_start"]["override"]["ledger"], "fresh");
    assert_eq!(json["pomodoro_start"]["end"], "1200");
    assert_eq!(json["pomodoro_start"]["default_fit"]["minutes"], 5);

    let kept = concat!(
        "## Events\n",
        "- [ ] #task **1200-1230** Standup ^standup\n",
        "\n",
        "## Pomodoros\n",
        "- [ ] (**1150-1215** [t:: 25m]) — BOB\n",
        "- [ ] () — BUGS\n",
    );
    let (_temp, vault, day_file) =
        write_day("bob-cli-default-fit-kept-swap", kept);
    let json =
        capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=bugs"]);
    assert_eq!(json["pomodoro_start"]["override"]["ledger"], "kept");
    assert_eq!(json["pomodoro_start"]["end"], "1215");
    assert!(
        json["pomodoro_start"].get("default_fit").is_none(),
        "{json}"
    );
}

#[test]
fn named_start_fit_uses_a_bare_name() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-warn-named", STANDUP_DAY);
    let json =
        capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=bob5"]);
    // STANDUP_DAY already has a BOB placeholder; =bob starts it.
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(conflict["fit"], "=bob2");
}

#[test]
fn link_start_warns() {
    let temp = TempDir::new("bob-cli-event-warn-link");
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026/20261101.md");
    write_file(&vault.join("sase.md"), "# S\n## Tasks\n");
    write_file(&day_file, STANDUP_DAY);
    let json = capture_json(
        &vault,
        &day_file,
        "2026-11-01 11:50:00",
        &["Work", "@sase:work-item=5"],
    );
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(conflict["event"]["title"], "Standup");
    assert_eq!(conflict["fit"], "=2");
}

#[test]
fn uncounted_start_and_fit_draft_write_identical_ledgers() {
    assert_fit_draft_same_day(
        "bob-cli-default-fit-identity",
        STANDUP_DAY,
        "2026-11-01 11:50:00",
        "=",
        "=2",
    );
    assert_fit_draft_same_day(
        "bob-cli-default-fit-named-identity",
        STANDUP_DAY,
        "2026-11-01 11:50:00",
        "=bob",
        "=bob2",
    );
    assert_fit_draft_same_day(
        "bob-cli-default-fit-offset-identity",
        STANDUP_DAY,
        "2026-11-01 11:52:00",
        "=-2",
        "=3-2",
    );
    let signed_day = concat!(
        "## Events\n",
        "- [ ] #task **0800-0830** Standup ^standup\n",
        "\n",
        "## Pomodoros\n",
        "- [ ] () — BOB\n",
    );
    assert_fit_draft_same_day(
        "bob-cli-default-fit-later-identity",
        signed_day,
        "2026-11-01 07:50:00",
        "=+",
        "=1+1",
    );
}

#[test]
fn link_start_fits_and_reports_the_full_length_token() {
    let temp = TempDir::new("bob-cli-default-fit-link");
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026/20261101.md");
    write_file(
        &vault.join("sase.md"),
        "# S\n## Tasks\n- [ ] #task Work ^work-item\n",
    );
    write_file(&day_file, STANDUP_DAY);
    let json = capture_json(
        &vault,
        &day_file,
        "2026-11-01 11:50:00",
        &["@sase:work-item="],
    );
    let start = &json["pomodoro_start"];
    assert_eq!(start["end"], "1200");
    assert_eq!(start["default_fit"]["minutes"], 10);
    assert_eq!(start["default_fit"]["full"], "=5");
    assert!(start.get("event_conflict").is_none(), "{start}");
    assert_eq!(
        json["pomodoro_link_destination"]["time_range"], "1150-1200",
        "{json}"
    );
}

#[test]
fn new_task_start_fit_keeps_the_authored_task_line_and_fits_its_destination() {
    let authored = "(**1150-1215** [t:: 25m])";
    for dry_run in [true, false] {
        let label = if dry_run { "dry" } else { "commit" };
        let temp =
            TempDir::new(&format!("bob-cli-default-fit-new-task-{label}"));
        let vault = temp.path().join("vault");
        let day_file = vault.join("2026/20261101.md");
        let task_file = vault.join("sase.md");
        write_file(&task_file, "# S\n## Tasks\n");
        write_file(&day_file, STANDUP_DAY);

        let mut command = bob_command();
        command
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("-f")
            .arg("json");
        if dry_run {
            command.arg("--dry-run");
        }
        let output = command
            .arg("--")
            .arg(format!("Work {authored} @sase:new-work="))
            .env("BOB_DAY_FILE", &day_file)
            .env("BOB_NOW", "2026-11-01 11:50:00")
            .output()
            .expect("run new-task start");
        assert_success(&output);
        let json: Value =
            serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
        let start = &json["pomodoro_start"];
        assert_eq!(start["start"], "1150", "{json}");
        assert_eq!(start["end"], "1200", "{json}");
        assert_eq!(start["duration_minutes"], 10, "{json}");
        assert_eq!(
            json["pomodoro_link_destination"]["time_range"],
            "(**1150-1200** [t:: 10m])",
            "{json}"
        );
        assert!(
            json["task_line"].as_str().unwrap().contains(authored),
            "{json}"
        );

        if dry_run {
            assert_eq!(
                fs::read_to_string(&day_file).expect("day"),
                STANDUP_DAY
            );
            assert_eq!(
                fs::read_to_string(&task_file).expect("task note"),
                "# S\n## Tasks\n"
            );
        } else {
            let saved_task =
                fs::read_to_string(&task_file).expect("saved task");
            assert!(saved_task.contains(authored), "{saved_task}");

            let counted_temp =
                TempDir::new("bob-cli-default-fit-new-task-counted");
            let counted_vault = counted_temp.path().join("vault");
            let counted_day = counted_vault.join("2026/20261101.md");
            write_file(&counted_vault.join("sase.md"), "# S\n## Tasks\n");
            write_file(&counted_day, STANDUP_DAY);
            let counted = capture_json(
                &counted_vault,
                &counted_day,
                "2026-11-01 11:50:00",
                &["Work (**1150-1215** [t:: 25m]) @sase:new-work=2"],
            );
            assert_eq!(
                fs::read_to_string(&day_file).expect("fitted ledger"),
                fs::read_to_string(&counted_day).expect("counted ledger")
            );
            assert_eq!(counted["pomodoro_start"]["end"], "1200", "{counted}");
        }
    }
}

#[test]
fn adjust_plus_warns_and_minus_does_not() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-warn-adjust",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1230** Standup ^standup\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1150-1155** [t:: 5m]) — BOB\n",
        ),
    );
    let json = capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["+8"]);
    let conflict = &json["pomodoro_adjust"]["event_conflict"];
    assert_eq!(conflict["event"]["title"], "Standup");
    assert_eq!(conflict["fit"], "+1");
    assert_eq!(conflict["overlap_minutes"], 30);

    let minus = capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["-1"]);
    assert!(
        minus["pomodoro_adjust"].get("event_conflict").is_none(),
        "{minus}"
    );
    let warnings = minus["warnings"].as_array().cloned().unwrap_or_default();
    assert!(
        warnings
            .iter()
            .all(|warning| warning["code"] != "pomodoro_runs_past_event"),
        "{warnings:?}"
    );
}

#[test]
fn shift_later_and_earlier_warn_on_new_crossings() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-warn-shift-later",
        concat!(
            "## Events\n",
            "- [ ] #task **1210-1230** Review ^review\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1140-1205** [t:: 25m]) — BOB\n",
        ),
    );
    let later =
        capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["++3"]);
    assert_eq!(later["pomodoro_shift"]["event_conflict"]["fit"], "++1");
    assert_eq!(
        later["pomodoro_shift"]["event_conflict"]["event"]["title"],
        "Review"
    );

    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-warn-shift-earlier",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1230** Standup ^standup\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1210-1235** [t:: 25m]) — BOB\n",
        ),
    );
    let earlier =
        capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["--3"]);
    assert_eq!(earlier["pomodoro_shift"]["event_conflict"]["fit"], "--1");
    assert_eq!(
        earlier["pomodoro_shift"]["event_conflict"]["event"]["title"],
        "Standup"
    );
}

#[test]
fn no_fit_when_the_session_starts_on_the_event() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-warn-nofit", STANDUP_DAY);
    let json = capture_json(&vault, &day_file, "2026-11-01 11:58:00", &["="]);
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(conflict["event"]["title"], "Standup");
    assert!(conflict.get("fit").is_none(), "{conflict}");
    assert_eq!(
        past_event_warning(&json)["message"],
        "⚠ BOB 1200-1225 runs 25m into Standup (1200-1230)"
    );
}

#[test]
fn chain_fits_the_start_then_warns_on_the_explicit_adjustment() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-warn-chain", STANDUP_DAY);
    let json =
        capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["=", "+2"]);
    let warnings = json["warnings"].as_array().expect("warnings");
    let fits: Vec<_> = warnings
        .iter()
        .filter(|warning| warning["code"] == "pomodoro_fits_before_event")
        .collect();
    assert_eq!(fits.len(), 1, "{warnings:?}");
    let past: Vec<_> = warnings
        .iter()
        .filter(|warning| warning["code"] == "pomodoro_runs_past_event")
        .collect();
    assert_eq!(past.len(), 1, "{warnings:?}");
    let captures = json["captures"].as_array().expect("captures");
    assert_eq!(captures[0]["pomodoro_start"]["end"], "1200");
    assert!(captures[0]["pomodoro_start"].get("default_fit").is_some());
    assert!(captures[0]["pomodoro_start"]
        .get("event_conflict")
        .is_none());
    assert!(captures[1]["pomodoro_adjust"]
        .get("event_conflict")
        .is_some());
}

#[test]
fn close_then_start_chain_fits_the_new_session() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-default-fit-close-start-chain",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1230** Standup ^standup\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1100-1125** [t:: 25m]) — BOB\n",
            "- [ ] () — BUILD\n",
        ),
    );
    let json = capture_json(&vault, &day_file, "2026-11-01 11:50:00", &["x ="]);
    let captures = json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2, "{json}");
    assert_eq!(captures[1]["pomodoro_start"]["end"], "1200", "{json}");
    assert_eq!(
        captures[1]["pomodoro_start"]["default_fit"]["minutes"], 10,
        "{json}"
    );
}

#[test]
fn mid_meeting_start_can_fit_before_a_later_event() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-default-fit-mid-meeting",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1220** First ^first\n",
            "- [ ] #task **1225-1230** Second ^second\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] () — BOB\n",
        ),
    );
    let json = capture_json(&vault, &day_file, "2026-11-01 12:10:00", &["="]);
    let start = &json["pomodoro_start"];
    assert_eq!(start["end"], "1225", "{json}");
    assert_eq!(start["default_fit"]["event"]["title"], "Second", "{json}");
    assert_eq!(
        start["event_in_progress"]["event"]["title"], "First",
        "{json}"
    );
}

#[test]
fn dry_run_reports_the_same_fit_and_writes_nothing() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-warn-dry", STANDUP_DAY);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .arg("--")
        .arg("=")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-11-01 11:50:00")
        .output()
        .expect("run dry start");
    assert_success(&output);
    let json: Value =
        serde_json::from_str(stdout(&output).trim()).expect("dry JSON");
    assert_eq!(json["pomodoro_start"]["default_fit"]["minutes"], 10);
    assert_eq!(json["pomodoro_start"]["default_fit"]["full"], "=5");
    assert_eq!(fs::read_to_string(&day_file).expect("day"), STANDUP_DAY);
}

#[test]
fn human_start_prints_the_fit_banner_once_on_stdout() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-warn-human", STANDUP_DAY);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--")
        .arg("=")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-11-01 11:50:00")
        .output()
        .expect("run human start");
    assert_success(&output);
    let rendered = stdout(&output);
    assert!(
        rendered.contains("⇥ BOB 1150-1200 fits before Standup (1200-1230) · 10m, not 25m · =5 for the full 25m"),
        "{rendered}"
    );
    assert_eq!(rendered.matches("⇥ BOB 1150-1200").count(), 1, "{rendered}");
}

// --- Event buffers: warnings follow the occupied (buffered) span. ---

const BUFFERED_LUNCH_DAY: &str = concat!(
    "## Events\n",
    "- [ ] #task **1200-1300** Lunch [buffer:: -30m +15m] ^lunch\n",
    "\n",
    "## Pomodoros\n",
    "- [ ] () — BOB\n",
);

fn lunch_buffer_json() -> Value {
    serde_json::json!({
        "before_minutes": 30,
        "after_minutes": 15,
        "time_range": "1130-1315"
    })
}

#[test]
fn start_running_into_a_lead_in_names_the_buffer_and_fits_to_its_start() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-buffer-lead-in", BUFFERED_LUNCH_DAY);
    // =5 is 25m: 1110-1135 runs 5m into the lead-in.
    let json = capture_json(&vault, &day_file, "2026-11-01 11:10:00", &["=5"]);
    assert_eq!(
        json["pomodoro_start"]["event_conflict"],
        serde_json::json!({
            "event": {
                "title": "Lunch",
                "time_range": "1200-1300",
                "line": 2,
                "off_clock": false,
                "untracked": false,
                "buffer": lunch_buffer_json()
            },
            "overlap_minutes": 5,
            "buffer_part": "before",
            "fit": "=4"
        })
    );
    assert_eq!(
        past_event_warning(&json)["message"],
        "⚠ BOB 1110-1135 runs 5m into Lunch's −30m buffer (1200-1300) · =4 ends at 1130"
    );
}

#[test]
fn start_running_from_a_lead_in_into_the_meeting_names_the_whole_buffer() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-buffer-into-meeting", BUFFERED_LUNCH_DAY);
    // =13 is 65m: 1110-1215 covers the whole lead-in and 15m of the meeting.
    let json = capture_json(&vault, &day_file, "2026-11-01 11:10:00", &["=13"]);
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(conflict["overlap_minutes"], 65 - 20);
    assert!(conflict.get("buffer_part").is_none(), "{conflict}");
    assert_eq!(conflict["fit"], "=4");
    assert_eq!(
        past_event_warning(&json)["message"],
        "⚠ BOB 1110-1215 runs 45m into Lunch (1200-1300 −30m +15m) · =4 ends at 1130"
    );
}

#[test]
fn start_inside_a_lead_in_runs_into_the_meeting_without_a_fit() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-buffer-inside-lead-in", BUFFERED_LUNCH_DAY);
    let json = capture_json(&vault, &day_file, "2026-11-01 11:40:00", &["="]);
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(json["pomodoro_start"]["end"], "1205");
    assert_eq!(conflict["overlap_minutes"], 25);
    assert!(conflict.get("buffer_part").is_none(), "{conflict}");
    assert!(conflict.get("fit").is_none(), "{conflict}");
    assert_eq!(
        past_event_warning(&json)["message"],
        "⚠ BOB 1140-1205 runs 25m into Lunch (1200-1300 −30m +15m)"
    );
}

#[test]
fn start_in_a_lead_out_warns_and_a_mid_meeting_start_warns_during() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-buffer-lead-out", BUFFERED_LUNCH_DAY);
    let json = capture_json(&vault, &day_file, "2026-11-01 13:05:00", &["="]);
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(conflict["overlap_minutes"], 10);
    assert_eq!(conflict["buffer_part"], "after");
    assert!(conflict.get("fit").is_none(), "{conflict}");
    assert_eq!(
        past_event_warning(&json)["message"],
        "⚠ BOB 1305-1330 runs 10m into Lunch's +15m buffer (1200-1300)"
    );
    assert!(
        json["pomodoro_start"].get("event_in_progress").is_none(),
        "{json}"
    );

    // Starting mid-meeting is not a run-past conflict: the meeting you
    // walked into stays open after a timed close. It does warn that the
    // session starts during the meeting.
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-buffer-mid-meeting", BUFFERED_LUNCH_DAY);
    let mid = capture_json(&vault, &day_file, "2026-11-01 12:10:00", &["="]);
    assert!(
        mid["pomodoro_start"].get("event_conflict").is_none(),
        "{mid}"
    );
    assert_eq!(
        mid["pomodoro_start"]["event_in_progress"],
        serde_json::json!({
            "event": {
                "title": "Lunch",
                "time_range": "1200-1300",
                "line": 2,
                "off_clock": false,
                "buffer": lunch_buffer_json()
            }
        })
    );
    let warning = mid["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .find(|warning| warning["code"] == "pomodoro_starts_during_event")
        .expect("starts-during-event warning");
    assert_eq!(
        warning["message"],
        "⚠ BOB 1210-1235 starts during Lunch (1200-1300 \u{2212}30m +15m)"
    );
}

#[test]
fn start_running_from_before_through_the_whole_event_warns_once() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-buffer-through", BUFFERED_LUNCH_DAY);
    // =30 is 150m: 1100-1330 covers lead-in, meeting, and lead-out.
    let json = capture_json(&vault, &day_file, "2026-11-01 11:00:00", &["=30"]);
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(conflict["overlap_minutes"], 105);
    assert!(conflict.get("buffer_part").is_none(), "{conflict}");
    assert_eq!(conflict["fit"], "=6");
}

#[test]
fn buffered_events_are_exempt_for_meet_and_the_own_lineup() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-buffer-meet",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1300** Lunch [buffer:: -30m +15m] ^lunch\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] () — MEET\n",
        ),
    );
    let json =
        capture_json(&vault, &day_file, "2026-11-01 11:10:00", &["=5meet"]);
    assert!(
        json["pomodoro_start"].get("event_conflict").is_none(),
        "{json}"
    );

    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-buffer-lineup",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1300** Lunch [buffer:: -30m +15m] ^lunch\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] () — BOB\n",
            "  - [[#^lunch]]\n",
        ),
    );
    let json = capture_json(&vault, &day_file, "2026-11-01 11:10:00", &["=5"]);
    assert!(
        json["pomodoro_start"].get("event_conflict").is_none(),
        "{json}"
    );
}

#[test]
fn bare_restart_fits_against_a_buffered_event_even_when_the_old_span_crossed() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-buffer-restart",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1300** Lunch [buffer:: -30m +15m] ^lunch\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1110-1135** [t:: 25m]) — BOB\n",
        ),
    );
    let json = capture_json(&vault, &day_file, "2026-11-01 11:10:00", &["="]);
    assert_eq!(json["pomodoro_start"]["end"], "1130");
    assert_eq!(json["pomodoro_start"]["default_fit"]["minutes"], 20);
}

#[test]
fn adjust_and_shifts_measure_fits_against_the_buffered_event() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-buffer-adjust",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1300** Lunch [buffer:: -30m +15m] ^lunch\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1100-1105** [t:: 5m]) — BOB\n",
        ),
    );
    let plus = capture_json(&vault, &day_file, "2026-11-01 11:00:00", &["+8"]);
    let conflict = &plus["pomodoro_adjust"]["event_conflict"];
    assert_eq!(conflict["overlap_minutes"], 15);
    assert_eq!(conflict["buffer_part"], "before");
    assert_eq!(conflict["fit"], "+5");
    assert_eq!(conflict["event"]["buffer"], lunch_buffer_json());
    assert_eq!(
        past_event_warning(&plus)["message"],
        "⚠ BOB 1100-1145 runs 15m into Lunch's −30m buffer (1200-1300) · +5 ends at 1130"
    );

    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-buffer-shift-later",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1300** Lunch [buffer:: -30m +15m] ^lunch\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1040-1105** [t:: 25m]) — BOB\n",
        ),
    );
    let later =
        capture_json(&vault, &day_file, "2026-11-01 11:00:00", &["++6"]);
    let conflict = &later["pomodoro_shift"]["event_conflict"];
    assert_eq!(conflict["buffer_part"], "before");
    assert_eq!(conflict["fit"], "++5");
    assert_eq!(
        past_event_warning(&later)["message"],
        "⚠ BOB 1110-1135 runs 5m into Lunch's −30m buffer (1200-1300) · ++5 ends at 1130"
    );

    // A session that started mid-meeting stays quiet; shifting it earlier
    // into the lead-in warns, and `--1` is the largest shift that does not.
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-buffer-shift-earlier",
        concat!(
            "## Events\n",
            "- [ ] #task **1200-1300** Lunch [buffer:: -30m +15m] ^lunch\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**1210-1235** [t:: 25m]) — BOB\n",
        ),
    );
    let earlier =
        capture_json(&vault, &day_file, "2026-11-01 12:10:00", &["--3"]);
    let conflict = &earlier["pomodoro_shift"]["event_conflict"];
    assert_eq!(conflict["overlap_minutes"], 25);
    assert_eq!(conflict["fit"], "--1");
    assert_eq!(
        past_event_warning(&earlier)["message"],
        "⚠ BOB 1155-1220 runs 25m into Lunch (1200-1300 −30m +15m) · --1 ends at 1200"
    );
}

#[test]
fn overnight_buffered_events_warn_across_midnight() {
    let (_temp, vault, day_file) = write_day(
        "bob-cli-event-buffer-overnight",
        concat!(
            "## Events\n",
            "- [ ] #task **2330-0030** Flight [buffer:: -30m +15m] ^flight\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] () — BOB\n",
        ),
    );
    let json = capture_json(&vault, &day_file, "2026-11-01 22:50:00", &["=5"]);
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(json["pomodoro_start"]["end"], "2315");
    assert_eq!(conflict["overlap_minutes"], 15);
    assert_eq!(conflict["buffer_part"], "before");
    assert_eq!(conflict["fit"], "=2");
    assert_eq!(
        conflict["event"]["buffer"]["time_range"], "2300-0045",
        "{conflict}"
    );
    assert_eq!(
        past_event_warning(&json)["message"],
        "⚠ BOB 2250-2315 runs 15m into Flight's −30m buffer (2330-0030) · =2 ends at 2300"
    );
}

#[test]
fn dry_run_reports_the_buffered_conflict_and_writes_nothing() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-buffer-dry", BUFFERED_LUNCH_DAY);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .arg("--")
        .arg("=5")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-11-01 11:10:00")
        .output()
        .expect("run dry start");
    assert_success(&output);
    let json: Value =
        serde_json::from_str(stdout(&output).trim()).expect("dry JSON");
    let conflict = &json["pomodoro_start"]["event_conflict"];
    assert_eq!(conflict["buffer_part"], "before");
    assert_eq!(conflict["fit"], "=4");
    assert_eq!(
        fs::read_to_string(&day_file).expect("day"),
        BUFFERED_LUNCH_DAY
    );
}

#[test]
fn human_start_prints_the_buffer_banner() {
    let (_temp, vault, day_file) =
        write_day("bob-cli-event-buffer-human", BUFFERED_LUNCH_DAY);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--")
        .arg("=5")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", "2026-11-01 11:10:00")
        .output()
        .expect("run human start");
    assert_success(&output);
    let rendered = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        rendered.contains(
            "⚠ BOB 1110-1135 runs 5m into Lunch's −30m buffer (1200-1300) · =4 ends at 1130"
        ),
        "{rendered}"
    );
}
