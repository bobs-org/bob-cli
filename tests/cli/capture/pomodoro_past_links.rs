//! Existing-task lineups on `x=` past recordings.

use crate::support::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-11-04 09:13:00";

fn fixture(
    name: &str,
    tasks: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    fixture_with_day(
        name,
        &format!("---\ntype: [[area]]\n---\n{tasks}"),
        concat!(
            "## Pomodoros\n",
            "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
            "- [x] (**0830-0900** [t:: 30m]) — BUILD\n",
            "- [ ] () — LATER\n",
            "\t- [[work#^lunch]]\n",
        ),
    )
}

fn fixture_with_day(
    name: &str,
    work_note: &str,
    day_text: &str,
) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("create vault");
    write_file(&vault.join("work.md"), work_note);
    let day = vault.join("2026").join("20261104.md");
    write_file(&day, day_text);
    (temp, vault, day)
}

fn vault_files(vault: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).expect("read vault directory") {
            let path = entry.expect("vault entry").path();
            if path.is_dir() {
                walk(&path, root, files);
            } else {
                files.insert(
                    path.strip_prefix(root)
                        .expect("relative path")
                        .to_path_buf(),
                    fs::read(&path).expect("read vault file"),
                );
            }
        }
    }

    let mut files = BTreeMap::new();
    walk(vault, vault, &mut files);
    files
}

fn capture_json(
    vault: &std::path::Path,
    day: &std::path::Path,
    draft: &str,
    dry_run: bool,
) -> serde_json::Value {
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
    let output = command.arg("--").arg(draft).output().expect("run capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn capture_human(
    vault: &Path,
    day: &Path,
    draft: &str,
    dry_run: bool,
) -> String {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", day)
        .env("NO_COLOR", "1")
        .arg("capture")
        .arg("-b")
        .arg(vault);
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command.arg("--").arg(draft).output().expect("run capture");
    assert_success(&output);
    stdout(&output).to_string()
}

#[test]
fn clock_pinned_past_lineup_attaches_without_moving_queued_task_and_stamps_off_clock(
) {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-links-off-clock",
        concat!("## Tasks\n", "- [ ] #task Lunch #off ^lunch\n",),
    );
    let before = fs::read_to_string(&day).expect("read original day");
    let draft = "x=5lunch~0800=* @work:lunch";
    let dry = capture_json(&vault, &day, draft, true);
    assert_eq!(
        dry["pomodoro_past"]["window"],
        serde_json::json!({"start": "0800", "end": "0825", "minutes": 25})
    );
    assert_eq!(dry["pomodoro_past"]["close"]["off_clock"], true);
    assert_eq!(fs::read_to_string(&day).expect("dry-run day"), before);

    let result = capture_json(&vault, &day, draft, false);
    assert_eq!(result["pomodoro_past"]["close"]["off_clock"], true);
    let after = fs::read_to_string(&day).expect("read result day");
    assert!(
        after.contains(
            "(**0800-0825** [off:: 25m]) — LUNCH\n\t- 🍅 [[work#^lunch]]"
        ),
        "recorded lineup and clock stamp missing:\n{after}"
    );
    assert!(
        after.contains("- [ ] () — LATER\n\t- [[work#^lunch]]"),
        "the previous queued placeholder must remain in place:\n{after}"
    );
    assert_eq!(result["pomodoro_past"]["close"]["park_all"], true);
    assert_eq!(
        result["pomodoro_past"]["close"]["task_links"][0]["outcome"],
        "parked"
    );
}

#[test]
fn clock_pinned_whole_gap_fill_uses_the_final_task_clock_policy() {
    let cases = [
        (
            "bob-cli-past-inherited-offclock",
            concat!(
                "---\ntype: [[area]]\noffclock: true\n---\n",
                "## Tasks\n- [ ] #task Family lunch ^lunch\n",
            ),
            "x=meal~0900 @work:lunch",
            true,
            "0900",
            "0913",
            13,
        ),
        (
            "bob-cli-past-onclock-overrides-inheritance",
            concat!(
                "---\ntype: [[area]]\noffclock: true\n---\n",
                "## Tasks\n- [ ] #task Work lunch #on ^lunch\n",
            ),
            "x=meal~0800 @work:lunch",
            false,
            "0800",
            "0830",
            30,
        ),
        (
            "bob-cli-past-offclock-types",
            concat!(
                "---\ntype: [[area]]\noffclock: false\noffclock_types: [MEET]\n---\n",
                "## Tasks\n- [ ] #task Family meeting [type:: MEET] ^meet\n",
            ),
            "x=meal~0900 @work:meet",
            true,
            "0900",
            "0913",
            13,
        ),
        (
            "bob-cli-past-unlinked-fill-is-worked",
            "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Lunch ^lunch\n",
            "x=meal~0900",
            false,
            "0900",
            "0913",
            13,
        ),
    ];
    let day_text = concat!(
        "## Pomodoros\n",
        "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
        "- [x] (**0830-0900** [t:: 30m]) — BUILD\n",
        "- [ ] () — LATER\n",
        "\t- [[work#^lunch]]\n",
        "\t- preserve this authored note\n",
    );

    for (name, work_note, draft, off_clock, start, end, minutes) in cases {
        let (_temp, vault, day) = fixture_with_day(name, work_note, day_text);
        let before = vault_files(&vault);
        let dry = capture_json(&vault, &day, draft, true);
        let dry_past = &dry["pomodoro_past"];
        assert_eq!(
            dry_past["window"],
            serde_json::json!({
                "start": start,
                "end": end,
                "minutes": minutes,
            }),
            "{name}: {dry}"
        );
        if off_clock {
            assert_eq!(dry_past["close"]["off_clock"], true, "{name}: {dry}");
        } else {
            assert_ne!(dry_past["close"]["off_clock"], true, "{name}: {dry}");
        }
        assert_eq!(vault_files(&vault), before, "{name}: dry run wrote files");

        let written = capture_json(&vault, &day, draft, false);
        let past = &written["pomodoro_past"];
        assert_eq!(past["window"]["start"], start, "{name}: {written}");
        assert_eq!(past["window"]["end"], end, "{name}: {written}");
        assert_eq!(past["window"]["minutes"], minutes, "{name}: {written}");
        if off_clock {
            assert_eq!(past["close"]["off_clock"], true, "{name}: {written}");
        } else {
            assert_ne!(past["close"]["off_clock"], true, "{name}: {written}");
        }
        let after = fs::read_to_string(&day).expect("read recorded ledger");
        let clock = if off_clock { "off" } else { "t" };
        assert!(
            after.contains(&format!(
                "(**{start}-{end}** [{clock}:: {minutes}m])"
            )),
            "{name}: missing exact clocked row:\n{after}"
        );
        let plan_row = "- [x] (**0730-0800** [t:: 30m]) — PLAN\n";
        let build_row = "- [x] (**0830-0900** [t:: 30m]) — BUILD\n";
        assert!(
            after.contains(plan_row) && after.contains(build_row),
            "{name}: earlier planned row bytes changed:\n{after}"
        );
        assert!(
            after.find(plan_row).unwrap() < after.find(build_row).unwrap(),
            "{name}: earlier planned rows changed order:\n{after}"
        );
        assert!(
            after.contains("- [ ] () — LATER\n\t- [[work#^lunch]]\n\t- preserve this authored note\n"),
            "{name}: another planned row or its children changed:\n{after}"
        );
        let after_task =
            fs::read_to_string(vault.join("work.md")).expect("read task note");
        if name == "bob-cli-past-offclock-types" {
            assert!(
                after_task.contains("[type:: MEET]"),
                "effective type must remain authored, not be rewritten:\n{after_task}"
            );
        }
    }
}

#[test]
fn legacy_past_targets_keep_their_lineup_and_apply_close_indices_after_append()
{
    let day_text = concat!(
        "## Pomodoros\n",
        "- [x] (**0700-0730** [t:: 30m]) — PLAN\n",
        "- [x] (**0730-0800** [t:: 30m]) — BUILD\n",
        "- [ ] () — MEAL\n",
        "\t- [[work#^existing]]\n",
        "\t- authored context\n",
        "- [ ] () — LATER\n",
    );
    let work_note = concat!(
        "---\ntype: \"[[area]]\"\nproject_name_aliases: [life]\n---\n",
        "## Tasks\n",
        "- [ ] #task Existing #off ^existing\n",
        "- [ ] #task New life task #off ^new\n",
        "- [ ] #task Complete this ^complete\n",
    );
    let (_temp, vault, day) =
        fixture_with_day("bob-cli-past-legacy-lineup", work_note, day_text);
    let result = capture_json(
        &vault,
        &day,
        "x=5meal=!3 @life:new @work:new @work:complete",
        false,
    );
    let past = &result["pomodoro_past"];
    assert_eq!(past["target"]["source"], "placeholder", "{result}");
    assert_eq!(past["window"]["start"], "0850", "{result}");
    assert_eq!(past["window"]["end"], "0915", "{result}");
    let close = &past["close"];
    assert_eq!(close["complete"], serde_json::json!([3]), "{result}");
    let links = close["task_links"].as_array().expect("post-link lineup");
    assert_eq!(links.len(), 3, "route aliases deduplicate by task identity");
    assert_eq!(links[0]["block_id"], "existing");
    assert_eq!(links[1]["block_id"], "new");
    assert_eq!(links[2]["block_id"], "complete");
    assert_ne!(close["off_clock"], true, "mixed retained lineup is Worked");
    let after = fs::read_to_string(&day).expect("read recorded day");
    assert!(
        after.contains(
            "- [x] (**0850-0915** [t:: 25m]) — MEAL\n\t- authored context\n\t- ~~[[work#^complete]]~~\n"
        ),
        "the third post-append link is completed on the recorded row:\n{after}"
    );
    assert!(
        after.contains(
            "- [ ] () — MEAL\n\t- [[work#^existing]]\n\t- [[work#^new]]\n"
        ),
        "legacy target keeps its existing link first and carries the unselected appended link:\n{after}"
    );
    let tasks =
        fs::read_to_string(vault.join("work.md")).expect("read task note");
    assert!(tasks.contains("- [x] #task Complete this"), "{tasks}");

    // An unpinned past recording keeps the same legacy placeholder selection;
    // `=*` parks its task rather than completing or creating a continuation.
    let (_temp, vault, day) =
        fixture_with_day("bob-cli-past-legacy-unpinned", work_note, day_text);
    let unpinned = capture_json(&vault, &day, "x=meal=* @work:new", false);
    assert_eq!(unpinned["pomodoro_past"]["target"]["source"], "placeholder");
    assert_eq!(
        unpinned["pomodoro_past"]["close"]["park_all"], true,
        "=* parks the appended legacy lineup: {unpinned}"
    );
    let after = fs::read_to_string(&day).expect("read unpinned day");
    assert!(
        after.contains(
            "- [x] (**0850-0915** [off:: 25m]) — MEAL\n\t- 🍅 [[work#^existing]]\n\t- authored context\n\t- 🍅 [[work#^new]]\n"
        ),
        "{after}"
    );
    let tasks =
        fs::read_to_string(vault.join("work.md")).expect("read parked task");
    assert!(
        tasks.contains("- [/] #task New life task")
            && tasks.contains("#off ^new"),
        "{tasks}"
    );
}

#[test]
fn named_clock_past_appends_links_after_reused_placeholder_lineup() {
    let work_note = concat!(
        "---\ntype: [[area]]\n---\n",
        "## Tasks\n",
        "- [ ] #task Existing task ^existing\n",
        "- [ ] #task New task ^new\n",
        "- [ ] #task Other placeholder task ^other\n",
    );
    let day_text = concat!(
        "## Pomodoros\n",
        "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
        "- [x] (**0830-0900** [t:: 30m]) — BUILD\n",
        "- [ ] () — MEAL\n",
        "\t- [[work#^existing]]\n",
        "- [ ] () — LATER\n",
        "\t- [[work#^other]]\n",
    );
    let (_temp, vault, day) = fixture_with_day(
        "bob-cli-past-clock-append-lineup",
        work_note,
        day_text,
    );
    let before = fs::read_to_string(&day).expect("read original day");
    let draft = "x=meal~0800 @work:new";
    let dry = capture_json(&vault, &day, draft, true);
    assert_eq!(dry["pomodoro_past"]["target"]["source"], "placeholder");
    assert_eq!(fs::read_to_string(&day).expect("dry-run day"), before);

    let result = capture_json(&vault, &day, draft, false);
    assert_eq!(result["pomodoro_past"]["target"]["source"], "placeholder");
    let links = result["pomodoro_past"]["close"]["task_links"]
        .as_array()
        .expect("recorded lineup");
    assert_eq!(links.len(), 2, "{result}");
    assert_eq!(links[0]["block_id"], "existing");
    assert_eq!(links[1]["block_id"], "new");

    let after = fs::read_to_string(&day).expect("read resulting day");
    assert!(
        after.contains(
            "- [x] (**0800-0830** [t:: 30m]) — MEAL\n\t- 🍅 [[work#^existing]]\n\t- 🍅 [[work#^new]]"
        ),
        "existing and appended links record in order:\n{after}"
    );
    assert!(
        after.contains(
            "- [ ] () — MEAL\n\t- [[work#^existing]]\n\t- [[work#^new]]"
        ),
        "the same lineup carries to the continuation:\n{after}"
    );
    assert!(
        after.contains("- [ ] () — LATER\n\t- [[work#^other]]"),
        "another placeholder's link stays in place:\n{after}"
    );
}

#[test]
fn dropping_an_off_clock_link_stamps_from_the_retained_lineup() {
    let (_temp, vault, day) = fixture_with_day(
        "bob-cli-past-drop-offclock-link",
        "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Lunch #off ^lunch\n- [ ] #task Work ^work\n",
        concat!(
            "## Pomodoros\n",
            "- [x] (**0700-0730** [t:: 30m]) — PLAN\n",
            "- [x] (**0730-0800** [t:: 30m]) — BUILD\n",
            "- [ ] () — MEAL\n",
            "\t- [[work#^lunch]]\n",
            "- [ ] () — LATER\n",
        ),
    );
    let before = vault_files(&vault);
    let draft = "x=5meal=~1 @work:lunch @work:work";
    let dry = capture_json(&vault, &day, draft, true);
    assert_ne!(dry["pomodoro_past"]["close"]["off_clock"], true, "{dry}");
    assert_eq!(
        vault_files(&vault),
        before,
        "dry run must preserve every file"
    );
    let result = capture_json(&vault, &day, draft, false);
    let close = &result["pomodoro_past"]["close"];
    assert_eq!(close["drop"], serde_json::json!([1]), "{result}");
    assert_ne!(
        close["off_clock"], true,
        "remaining on-clock link is Worked"
    );
    let after = fs::read_to_string(&day).expect("read day");
    assert!(after.contains("[t:: 25m]"), "{after}");
    assert!(
        !after.contains("[[work#^lunch]]"),
        "dropped off-clock link remains:\n{after}"
    );
    assert!(
        after.contains("[[work#^work]]"),
        "retained link missing:\n{after}"
    );
}

#[test]
fn linked_past_capture_drops_eligible_dependencies_and_rolls_back_refusals() {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-dependency-drop",
        "## Tasks\n- [?] #task Blocked [id:: work__blocked] [dependsOn:: job__prep] [scheduled:: 2026-11-20] ^blocked\n\t- ⛓️ **DEPENDS ON:** [[job#^prep]]\n",
    );
    write_file(
        &vault.join("job.md"),
        "## Tasks\n- [ ] #task Prepare [id:: job__prep] ^prep\n",
    );
    let before = vault_files(&vault);
    let draft = "x=meal~0800 @work:blocked";
    let _dry = capture_json(&vault, &day, draft, true);
    assert_eq!(
        vault_files(&vault),
        before,
        "dry run must preserve every file"
    );
    let _result = capture_json(&vault, &day, draft, false);
    let task =
        fs::read_to_string(vault.join("work.md")).expect("read changed task");
    assert!(!task.contains("dependsOn::"), "{task}");
    assert!(!task.contains("DEPENDS ON"), "{task}");
    assert!(!task.contains("scheduled::"), "{task}");
    assert!(task.contains("- [/] #task Blocked"), "{task}");
    let after_day = fs::read_to_string(&day).expect("read linked ledger");
    assert!(after_day.contains("[x] (**0800-0830**"), "{after_day}");
    assert!(after_day.contains("[[work#^blocked]]"), "{after_day}");

    // A project-level blocker refuses this local prerequisite drop without
    // modifying the project, ledger, or prerequisite note.
    let (_temp, vault, day) = fixture_with_day(
        "bob-cli-past-project-guard",
        concat!(
            "---\ntype: \"[[project]]\"\nstatus: wip\n---\n",
            "- [?] #task Ship it #prj #hide ^prj\n",
            "\t- ⛓️ **DEPENDS ON:** [[job#^x]]\n",
            "- [?] #task Grind ^grind\n",
            "\t- ⛓️ **DEPENDS ON:** [[job#^y]]\n",
        ),
        concat!(
            "## Pomodoros\n",
            "- [x] (**0730-0800** [t:: 30m]) — PLAN\n",
            "- [x] (**0830-0900** [t:: 30m]) — BUILD\n",
            "- [ ] () — LATER\n",
        ),
    );
    write_file(
        &vault.join("job.md"),
        "## Tasks\n- [ ] #task Parent prerequisite ^x\n- [ ] #task Child prerequisite ^y\n",
    );
    let before = vault_files(&vault);
    let output = bob_command()
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", &day)
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x=5meal~0800 @project:grind")
        .output()
        .expect("run guarded past fill");
    assert!(
        !output.status.success(),
        "project guard must refuse the fill"
    );
    assert!(
        format!("{}{}", stdout(&output), stderr(&output)).contains("project"),
        "{}",
        format_output(&output)
    );
    assert_eq!(
        vault_files(&vault),
        before,
        "guard refusal changed fixture files"
    );

    // Duplicate IDs make the requested target ambiguous; no staged ledger or
    // task writes may escape the capture batch.
    let (_temp, vault, day) = fixture(
        "bob-cli-past-ambiguous-target",
        "## Tasks\n- [ ] #task First ^same\n- [ ] #task Second ^same\n",
    );
    let before = vault_files(&vault);
    let output = bob_command()
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", &day)
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x=meal~0800 @work:same")
        .output()
        .expect("run ambiguous past fill");
    assert!(!output.status.success(), "ambiguous target must refuse");
    let failure = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        failure.contains("ambiguous")
            || failure.contains("duplicate")
            || failure.contains("appears 2 times"),
        "{failure}"
    );
    assert_eq!(
        vault_files(&vault),
        before,
        "ambiguity changed fixture files"
    );
}

#[test]
fn a_late_stack_member_failure_rolls_back_tasks_logs_and_ledger() {
    let (_temp, vault, day) = fixture_with_day(
        "bob-cli-past-stack-rollback",
        "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task First item ^first\n- [ ] #task Second item ^second\n",
        concat!(
            "## Pomodoros\n",
            "- [x] (**0700-0730** [t:: 30m]) — PLAN\n",
            "- [x] (**0730-0800** [t:: 30m]) — BUILD\n",
            "- [ ] () — LATER\n",
        ),
    );
    let before = vault_files(&vault);
    let draft = concat!(
        "x=first5~0800=!1 @work:first\n",
        "- 1 a linked child log\n",
        "\n",
        "x=second5=!1 @work:missing\n",
        "- 1 the late failure\n",
    );
    for dry_run in [true, false] {
        let mut command = bob_command();
        command
            .env("BOB_NOW", NOW)
            .env("BOB_DAY_FILE", &day)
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
            .arg(draft)
            .output()
            .expect("run failing past stack");
        assert!(!output.status.success(), "late missing link must refuse");
        assert!(
            format!("{}{}", stdout(&output), stderr(&output))
                .contains("no task with block ID ^missing"),
            "{}",
            format_output(&output)
        );
        assert_eq!(
            vault_files(&vault),
            before,
            "dry={dry_run}: partial stack write"
        );
    }
}

#[test]
fn linked_past_star_child_logs_write_to_tasks_at_the_capture_minute() {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-star-log",
        concat!(
            "## Tasks\n",
            "- [ ] #task First item ^first\n",
            "- [ ] #task Second item ^second\n",
        ),
    );
    let draft = "x=meal~0800=* @work:first @work:second\n- * packed the lunch";
    let before = vault_files(&vault);
    let dry = capture_json(&vault, &day, draft, true);
    assert_eq!(
        dry["pomodoro_past"]["close"]["log"][0]["all"], true,
        "{dry}"
    );
    assert_eq!(
        vault_files(&vault),
        before,
        "dry run must preserve every file"
    );

    let human_preview = capture_human(&vault, &day, draft, true);
    assert!(human_preview.contains("Worked"), "{human_preview}");
    let result = capture_json(&vault, &day, draft, false);
    assert_eq!(result["pomodoro_past"]["window"]["end"], "0830", "{result}");
    let tasks =
        fs::read_to_string(vault.join("work.md")).expect("read logged tasks");
    assert_eq!(
        tasks.matches("*2026-11-04 09:13* — packed the lunch").count(),
        2,
        "Work Logs use the write minute, not the 08:25 historical end:\n{tasks}"
    );
    let day_after = fs::read_to_string(&day).expect("read logged ledger");
    assert!(
        day_after.contains("\t\t- packed the lunch\n"),
        "{day_after}"
    );
    let human_written = capture_human(&vault, &day, "x=another~0900", false);
    assert!(human_written.contains("Worked"), "{human_written}");
}

#[test]
fn duplicate_routes_and_mixed_lineups_deduplicate_by_identity_and_work() {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-links-mixed",
        concat!(
            "## Tasks\n",
            "- [ ] #task Lunch #off ^lunch\n",
            "- [ ] #task Errands ^errands\n",
        ),
    );
    let result = capture_json(
        &vault,
        &day,
        "x=5meal~0800=* @work:lunch ^WORK:lunch @work:errands",
        false,
    );
    let close = &result["pomodoro_past"]["close"];
    assert_ne!(close["off_clock"], true, "mixed lineups count as Worked");
    let tasks = close["task_links"].as_array().expect("task links");
    assert_eq!(tasks.len(), 2, "duplicate identities collapse");
    assert_eq!(tasks[0]["block_id"], "lunch");
    assert_eq!(tasks[1]["block_id"], "errands");
    let day_text = fs::read_to_string(&day).expect("read day");
    assert!(
        day_text.contains("(**0800-0825** [t:: 25m]) — MEAL\n\t- 🍅 [[work#^lunch]]\n\t- 🍅 [[work#^errands]]"),
        "mixed lineup should be stamped Worked in typed order:\n{day_text}"
    );
}

#[test]
fn dropping_every_requested_link_stamps_the_recording_as_worked() {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-links-no-retained",
        "## Tasks\n- [ ] #task Lunch ^lunch\n",
    );
    let result =
        capture_json(&vault, &day, "x=5meal~0800=~1 @work:lunch", false);
    assert_ne!(
        result["pomodoro_past"]["close"]["off_clock"], true,
        "a recording with no retained links counts as Worked"
    );
    let day_text = fs::read_to_string(&day).expect("read day");
    assert!(
        day_text.contains(
            "(**0800-0825** [t:: 25m]) — MEAL\n- [x] (**0830-0900** [t:: 30m]) — BUILD"
        ),
        "the recording should be Worked and have no retained task link:\n{day_text}"
    );
}

#[test]
fn missing_link_target_rolls_back_the_whole_past_recording() {
    let (_temp, vault, day) = fixture(
        "bob-cli-past-links-missing",
        "## Tasks\n- [ ] #task Lunch ^lunch\n",
    );
    let before = fs::read_to_string(&day).expect("read original day");
    let output = bob_command()
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", &day)
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("x=5meal~0800=* @work:missing")
        .output()
        .expect("run capture");
    assert!(!output.status.success(), "missing task must refuse");
    assert!(
        format!("{}{}", stdout(&output), stderr(&output))
            .contains("no task with block ID ^missing"),
        "{}",
        format_output(&output)
    );
    assert_eq!(fs::read_to_string(&day).expect("day after refusal"), before);
    assert_eq!(
        fs::read_to_string(vault.join("work.md")).expect("tasks after refusal"),
        "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Lunch ^lunch\n"
    );
}

#[test]
fn past_record_human_output_names_worked_and_off_clock() {
    for (name, task, draft, expected) in [
        (
            "bob-cli-past-links-human-off",
            "## Tasks\n- [ ] #task Lunch #off ^lunch\n",
            "x=5meal~0800=* @work:lunch",
            "off-clock",
        ),
        (
            "bob-cli-past-links-human-worked",
            "## Tasks\n- [ ] #task Lunch ^lunch\n",
            "x=5meal~0800 @work:lunch",
            "Worked",
        ),
    ] {
        for dry_run in [true, false] {
            let (_temp, vault, day) =
                fixture(&format!("{name}-{dry_run}"), task);
            let human = capture_human(&vault, &day, draft, dry_run);
            assert!(human.contains(expected), "dry={dry_run}: {human}");
        }
    }
}
