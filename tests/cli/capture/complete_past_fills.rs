//! Whole-gap clock picker rows and existing-task completion in `x=` link
//! tails: every offered clock round-trips through parse and dry-run.

use crate::support::*;
use std::fs;

const NOW: &str = "2026-11-04 13:30:00";

/// A day with an 85-minute internal gap (1130-1255) and a 10-minute open
/// tail (1320-1330), plus standing tasks in an off-clock area.
fn fixture(name: &str) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_file(
        &vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{
          "globalFilter": "#task",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Todo","type":"TODO"},
              {"symbol":"x","name":"Done","type":"DONE"},
              {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
              {"symbol":"*","name":"Next","type":"ON_HOLD"},
              {"symbol":"-","name":"Canceled","type":"CANCELLED"}
            ]
          }
        }"##,
    );
    write_file(
        &vault.join("love.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "## Standing\n",
            "- [ ] #task Lunch #off ^lunch\n",
            "- [/] #task Errands #off ^errands\n",
        ),
    );
    write_file(
        &vault.join("bob.md"),
        concat!(
            "---\ntype: [[project]]\nstatus: wip\n---\n",
            "- [*] #task Ship fills ^ship\n",
        ),
    );
    let day = vault.join("2026").join("20261104.md");
    write_file(
        &day,
        concat!(
            "## Pomodoros\n",
            "- [x] (**1030-1130** [t:: 60m]) — WRITE\n",
            "- [x] (**1255-1320** [t:: 25m]) — BUILD\n",
            "- [ ] () — LATER\n",
            "\t- [[bob#^ship]]\n",
        ),
    );
    (temp, vault, day)
}

fn complete(
    vault: &std::path::Path,
    day: &std::path::Path,
    text: &str,
    cursor: usize,
) -> serde_json::Value {
    let output = bob_command()
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", day)
        .arg("capture-complete")
        .arg("-b")
        .arg(vault)
        .arg("-c")
        .arg(cursor.to_string())
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(text)
        .output()
        .expect("run bob capture-complete");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("completion JSON")
}

fn parse(text: &str) -> serde_json::Value {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(text)
        .output()
        .expect("run bob capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("parse JSON")
}

fn capture(
    vault: &std::path::Path,
    day: &std::path::Path,
    text: &str,
    dry_run: bool,
) -> (bool, serde_json::Value) {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", day)
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json");
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command.arg("--").arg(text).output().expect("run capture");
    let value =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    (output.status.success(), value)
}

fn replacements(value: &serde_json::Value) -> Vec<String> {
    value["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .map(|row| row["replacement"].as_str().expect("replacement").into())
        .collect()
}

/// Apply the first candidate whose replacement is `pick` at the reported
/// replacement range.
fn accept(text: &str, value: &serde_json::Value, pick: &str) -> String {
    assert!(
        replacements(value).iter().any(|offered| offered == pick),
        "{pick} not offered: {value}"
    );
    let start = value["replacement"]["start"].as_u64().unwrap() as usize;
    let end = value["replacement"]["end"].as_u64().unwrap() as usize;
    format!("{}{pick}{}", &text[..start], &text[end..])
}

#[test]
fn picker_adds_whole_gap_clock_rows_beside_their_legacy_rows() {
    let (_temp, vault, day) = fixture("bob-cli-fill-picker-order");
    let value = complete(&vault, &day, "x=lunch~", 8);
    assert_eq!(value["context"], "pomodoro_past_segment");
    assert_eq!(
        replacements(&value),
        vec!["~", "~1320", "~1", "~2", "~1130", "~3", "~~"],
        "legacy rows keep their order; the head gets no clock row"
    );
    let rows = value["candidates"].as_array().unwrap();
    assert_eq!(rows[1]["label"], "~1320 since BUILD 1320-1330 · whole 10m");
    assert_eq!(rows[1]["kind"], "tail");
    let gap = &rows[4];
    assert_eq!(gap["label"], "~1130 gap 1130-1255 · whole 1h 25m");
    assert_eq!(gap["kind"], "gap");
    assert_eq!(gap["edge"], "start");
    assert_eq!(gap["start"], "1130");
    assert_eq!(gap["end"], "1255");
    assert_eq!(gap["minutes"], 85);
    assert_eq!(gap["needs_repair"], false);
    assert!(gap.get("index").is_none(), "{gap}");
    for row in rows {
        if row["replacement"].as_str().unwrap().len() == 5 {
            assert_eq!(row["needs_repair"], false, "{row}");
        }
    }
}

#[test]
fn picker_suffixes_a_whole_gap_row_with_its_first_note() {
    let (_temp, vault, day) = fixture("bob-cli-fill-picker-note-suffix");
    let mut body = fs::read_to_string(&day).expect("read day");
    body.push_str("## Gaps\n- **1130** lunch\n");
    fs::write(&day, body).expect("write gaps");
    let value = complete(&vault, &day, "x=lunch~", 8);
    let rows = value["candidates"].as_array().unwrap();
    let gap = rows
        .iter()
        .find(|row| row["replacement"] == "~1130")
        .expect("clock row");
    assert_eq!(gap["label"], "~1130 gap 1130-1255 · whole 1h 25m · ◦ lunch");
    assert_eq!(gap["replacement"], "~1130");
    let tail = rows
        .iter()
        .find(|row| row["replacement"] == "~1320")
        .expect("tail row");
    assert_eq!(tail["label"], "~1320 since BUILD 1320-1330 · whole 10m");
}

#[test]
fn clock_prefixes_and_editing_states_replace_only_the_suffix() {
    let (_temp, vault, day) = fixture("bob-cli-fill-picker-prefixes");
    for (text, cursor, want, range) in [
        ("x=lunch~1", 9, vec!["~1320", "~1", "~1130"], (7, 9)),
        ("x=lunch~11", 10, vec!["~1130"], (7, 10)),
        ("x=lunch~113", 11, vec!["~1130"], (7, 11)),
        ("x=lunch~113", 9, vec!["~1320", "~1", "~1130"], (7, 11)),
        ("x=lunch~0", 9, vec![], (7, 9)),
        ("x=lunch~125+", 12, vec!["~1255+"], (7, 12)),
        ("x=lunch~113+", 12, vec![], (7, 12)),
        ("x=lunch~1330+", 13, vec![], (7, 13)),
    ] {
        let value = complete(&vault, &day, text, cursor);
        assert_eq!(value["context"], "pomodoro_past_segment", "{text}");
        assert_eq!(replacements(&value), want, "{text} at {cursor}");
        assert_eq!(
            (
                value["replacement"]["start"].as_u64().unwrap() as usize,
                value["replacement"]["end"].as_u64().unwrap() as usize,
            ),
            range,
            "{text} at {cursor}"
        );
    }
    let end = complete(&vault, &day, "x=lunch~125+", 12);
    assert_eq!(end["candidates"][0]["edge"], "end");
    assert_eq!(
        end["candidates"][0]["label"],
        "~1255+ gap 1130-1255 · whole 1h 25m"
    );
}

#[test]
fn accepted_clock_rows_parse_and_dry_run_their_reported_window() {
    let (_temp, vault, day) = fixture("bob-cli-fill-round-trip");
    let before = fs::read_to_string(&day).expect("read day");
    let draft = "x=lunch~113=* @love:lunch\n- 1 Ate before the school run";
    let value = complete(&vault, &day, draft, 11);
    let accepted = accept(draft, &value, "~1130");
    assert_eq!(
        accepted, "x=lunch~1130=* @love:lunch\n- 1 Ate before the school run",
        "only the suffix bytes change"
    );
    let parsed = parse(&accepted);
    assert_eq!(parsed["mode"], "pomodoro_past");
    assert_eq!(parsed["pomodoro_past"]["segment"]["clock"], "1130");
    assert_eq!(parsed["pomodoro_past"]["links"][0]["block_id"], "lunch");

    let (ok, dry) = capture(&vault, &day, &accepted, true);
    assert!(ok, "{dry}");
    let past = &dry["pomodoro_past"];
    assert_eq!(
        past["window"],
        serde_json::json!({"start": "1130", "end": "1255", "minutes": 85})
    );
    assert_eq!(past["target"]["source"], "created", "{past}");
    assert_eq!(past["close"]["off_clock"], true, "{past}");
    assert_eq!(fs::read_to_string(&day).expect("read day"), before);

    // The far-edge end choice records the same whole gap backward.
    let end = complete(&vault, &day, "x=~125+", 7);
    let (ok, dry) =
        capture(&vault, &day, &accept("x=~125+", &end, "~1255+"), true);
    assert!(ok, "{dry}");
    assert_eq!(
        dry["pomodoro_past"]["window"],
        serde_json::json!({"start": "1130", "end": "1255", "minutes": 85})
    );

    // The open tail fills to the exact current minute, not ceil5(now).
    let tail = complete(&vault, &day, "x=~13", 5);
    let (ok, dry) =
        capture(&vault, &day, &accept("x=~13", &tail, "~1320"), true);
    assert!(ok, "{dry}");
    assert_eq!(
        dry["pomodoro_past"]["window"],
        serde_json::json!({"start": "1320", "end": "1330", "minutes": 10})
    );
    assert_eq!(fs::read_to_string(&day).expect("read day"), before);
}

#[test]
fn stale_clock_tokens_stay_anchored_after_an_intervening_recording() {
    let (_temp, vault, day) = fixture("bob-cli-fill-stale");
    let (ok, value) = capture(&vault, &day, "x=3~1130", false);
    assert!(ok, "{value}");
    let picker = complete(&vault, &day, "x=~", 3);
    let rows = picker["candidates"].as_array().unwrap();
    let gap = rows
        .iter()
        .find(|row| row["replacement"] == "~1145")
        .expect("remaining stretch row");
    assert_eq!(gap["label"], "~1145 gap 1145-1255 · whole 1h 10m");
    assert!(
        !replacements(&picker).contains(&"~1130".to_string()),
        "the recorded clock is no longer offered"
    );
    let before = fs::read_to_string(&day).expect("read day");
    let (ok, refusal) = capture(&vault, &day, "x=~1130", true);
    assert!(!ok, "an occupied clock never retargets: {refusal}");
    let error = refusal["error"].as_str().unwrap_or_default();
    assert!(error.contains("x=~1145"), "{error}");
    assert_eq!(fs::read_to_string(&day).expect("read day"), before);
}

#[test]
fn gap_before_a_running_row_offers_both_edges() {
    let temp = TempDir::new("bob-cli-fill-running");
    let vault = temp.path().join("vault");
    let day = vault.join("2026").join("20261104.md");
    write_file(
        &day,
        concat!(
            "## Pomodoros\n",
            "- [x] (**1200-1300** [t:: 60m]) — BUILD\n",
            "- [ ] (**1310-1335**) — WORK\n",
        ),
    );
    let value = complete(&vault, &day, "x=~", 3);
    assert_eq!(replacements(&value), vec!["~", "~1300", "~1", "~~"]);
    assert_eq!(
        value["candidates"][1]["label"],
        "~1300 since BUILD 1300-1310 · whole 10m"
    );
    let end = complete(&vault, &day, "x=~131+", 7);
    assert_eq!(replacements(&end), vec!["~1310+"]);
    for token in ["x=~1300", "x=~1310+"] {
        let (ok, dry) = capture(&vault, &day, token, true);
        assert!(ok, "{token}: {dry}");
        assert_eq!(
            dry["pomodoro_past"]["window"],
            serde_json::json!({"start": "1300", "end": "1310", "minutes": 10}),
            "{token}"
        );
    }
}

#[test]
fn link_tails_complete_existing_tasks_one_token_at_a_time() {
    let (_temp, vault, day) = fixture("bob-cli-fill-link-complete");
    let draft = "x=lunch~1130=* :lun";
    let value = complete(&vault, &day, draft, draft.len());
    assert_eq!(value["context"], "task_link");
    assert_eq!(
        value["replacement"],
        serde_json::json!({"start": 15, "end": 19})
    );
    let first = accept(draft, &value, "@love:lunch");
    assert_eq!(first, "x=lunch~1130=* @love:lunch");

    // A second query leaves the first link alone and offers more tasks.
    let second_draft = format!("{first} :");
    let second = complete(&vault, &day, &second_draft, second_draft.len());
    assert_eq!(second["context"], "task_link");
    assert_eq!(
        second["replacement"],
        serde_json::json!({"start": 27, "end": 28})
    );
    let offered = replacements(&second);
    for pick in ["@love:errands", "@bob:ship"] {
        assert!(offered.contains(&pick.to_string()), "{offered:?}");
    }
    let both = accept(&second_draft, &second, "@love:errands");
    assert_eq!(both, "x=lunch~1130=* @love:lunch @love:errands");

    let parsed = parse(&both);
    assert_eq!(parsed["mode"], "pomodoro_past");
    let links = parsed["pomodoro_past"]["links"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    let (ok, dry) = capture(&vault, &day, &both, true);
    assert!(ok, "{dry}");
    let tasks = dry["pomodoro_past"]["close"]["task_links"]
        .as_array()
        .unwrap();
    let ids: Vec<&str> = tasks
        .iter()
        .map(|task| task["block_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["lunch", "errands"]);

    // `^` keeps active-task filtering; `@` keeps route and block IDs.
    let caret = complete(&vault, &day, "x=lunch~1130 ^", 14);
    assert_eq!(caret["context"], "active_task");
    let active = replacements(&caret);
    assert!(active.contains(&"love:errands".to_string()), "{active:?}");
    assert!(active.contains(&"bob:ship".to_string()), "{active:?}");
    assert!(!active.contains(&"love:lunch".to_string()), "{active:?}");
    let route = complete(&vault, &day, "x=lunch~1130 @lo", 16);
    assert_eq!(route["context"], "route");
    assert!(replacements(&route).contains(&"love".to_string()));
    let block = complete(&vault, &day, "x=lunch~1130 @love:", 19);
    assert_eq!(block["context"], "pomodoro_block_id");
    let ids = replacements(&block);
    assert!(ids.contains(&"lunch".to_string()), "{ids:?}");
    assert!(ids.contains(&"errands".to_string()), "{ids:?}");

    // Child Work Log text stays literal.
    let with_log = "x=lunch~1130=* @love:lunch\n- 1 Ate :lun";
    let log = complete(&vault, &day, with_log, with_log.len());
    assert_ne!(log["context"], "task_link", "{log}");
}

#[test]
fn an_unpicked_link_query_is_incomplete_and_refused_on_commit() {
    let (_temp, vault, day) = fixture("bob-cli-fill-link-refusal");
    let draft = "x=lunch~1130 @love:lunch :err";
    let parsed = parse(draft);
    assert_eq!(parsed["mode"], "incomplete");
    assert_eq!(parsed["needs"], serde_json::json!(["task_link"]));
    let before = fs::read_to_string(&day).expect("read day");
    let (ok, value) = capture(&vault, &day, draft, false);
    assert!(!ok, "{value}");
    let error = value["error"].as_str().unwrap_or_default();
    assert!(error.contains("`:err` opens the task picker"), "{error}");
    assert_eq!(fs::read_to_string(&day).expect("read day"), before);
}
