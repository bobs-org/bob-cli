//! End-to-end settle acceptance: every wired bob-cli writer leaves
//! `bob task reconcile --dry-run -f json` with nothing note-local to plan
//! and `bob task tidy` at zero.
//!
//! Phase acceptance for epic `bob-cli-q4` (`plan:202611/better_o_gesture_settle.md`
//! § acceptance). Each test builds a small fixture vault with grouped area and
//! project notes, a future-scheduled Blocked task, a requirement-owning task
//! with a filed NOTES drawer, and a daily ledger; settles the baseline with
//! one real `bob task reconcile`; drives one wired writer; then asserts:
//!
//! - reconcile dry-run plans no status-group move, badge refresh, or local
//!   `[?]` flip, and strips no `LINKED FROM (💬 mentions)` phantoms;
//! - `bob task tidy` reports zero moves;
//! - a live `bob task reconcile` is a byte-level no-op on every `*.md` note.
//!
//! Every writer runs twice: in a vault that joins Next and In Progress, and in
//! one with `plan.split_lane_sections: true`, where an agent starts waiting on
//! Bryan right before the write. There the writer has to move the agent's task
//! to `Review` itself.
//!
//! The Obsidian gesture harness (tier-1/tier-2 settles, `o`/`O` scaffolds)
//! runs in the plugin repo; the JS twin's byte parity with this behavior is
//! pinned by the `task_settle` vectors (`tests/fixtures/task_settle/`).

use crate::support::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

const NOW: &str = "2026-11-25 09:30:00";
const TIMEZONE_CONFIG: &str = "timezone: America/New_York\n";

const SPLIT_LINES: &str = "plan:\n  split_lane_sections: true\n";
const PRIORITY_CONFIG: &str = concat!(
    "properties:\n",
    "  - name: priority\n",
    "    values: priority\n",
    "    schedules: scheduled\n",
    "    levels:\n",
    "      - label: P1\n",
    "        value: high\n",
    "        min_days: 2\n",
    "        max_days: 7\n",
);
const AGENT_NOTE: &str = "agents/2026/k1.md";

/// The vaults a writer that changes `note` runs in: one without the switch,
/// and one with it and a task in `note` whose agent waits.
fn vaults(name: &str, note: &str) -> [(TempDir, PathBuf, PathBuf); 2] {
    let config = format!("{TIMEZONE_CONFIG}{SPLIT_LINES}");
    let split = harness_with(&format!("{name}-split"), &config, |vault| {
        write_agent_note(vault, "running");
        let path = vault.join(note);
        let text = fs::read_to_string(&path).expect("read fixture note");
        let started = concat!(
            "- [/] #task Check the draft [[agents/2026/k1|🤖 k1]] ^check\n",
            "- [/] #task Own work ^own-work\n",
        );
        let text = text.replacen(
            "\n- [ ] #task",
            &format!("\n{started}- [ ] #task"),
            1,
        );
        write_file(&path, &text);
    });
    assert_eq!(heading_of(&split.1.join(note), "^check"), "In Progress");
    write_agent_note(&split.1, "review");
    [harness(name), split]
}

fn write_agent_note(vault: &Path, state: &str) {
    write_file(
        &vault.join(AGENT_NOTE),
        &format!(
            "---\nagent: k1\nrun: run-k1\nstate: {state}\nevidence: 1\n---\n# k1\n"
        ),
    );
}

/// Let the agent start or stop waiting, if the vault has one.
fn turn_agent(vault: &Path) {
    let note = vault.join(AGENT_NOTE);
    if note.exists() {
        let state = if agent_waits(&note) {
            "running"
        } else {
            "review"
        };
        write_agent_note(vault, state);
    }
}

fn agent_waits(note: &Path) -> bool {
    let text = fs::read_to_string(note).expect("read agent note");
    text.contains("state: review")
}

/// The nearest heading above the first line with `needle`.
fn heading_of(note: &Path, needle: &str) -> String {
    let text = fs::read_to_string(note).expect("read note");
    let mut heading = "";
    for line in text.lines() {
        if let Some(title) = line.trim_start_matches('#').strip_prefix(' ')
            && line.starts_with('#')
        {
            heading = title;
        }
        if line.contains(needle) {
            return heading.to_string();
        }
    }
    panic!("no {needle} in {}:\n{text}", note.display());
}

fn harness(name: &str) -> (TempDir, PathBuf, PathBuf) {
    harness_with(name, TIMEZONE_CONFIG, |_| {})
}

/// `prepare` edits the fixture notes before the baseline is settled.
fn harness_with(
    name: &str,
    config: &str,
    prepare: impl FnOnce(&Path),
) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    write_blocked_tasks_settings(&vault);
    write_file(&vault.join("bob.yml"), config);
    let daily = vault.join("2026/20261125.md");
    write_file(
        &daily,
        concat!(
            "# 2026-11-25\n",
            "\n",
            "## Pomodoros\n",
            "\n",
            "- [ ] (0900-1000) Morning work\n",
            "  - [[work#^active-work|task]]\n",
        ),
    );
    write_file(
        &vault.join("work.md"),
        concat!(
            "---\n",
            "type: [[area]]\n",
            "---\n",
            "\n",
            "## Tasks\n",
            "\n",
            "- [ ] #task Intake idea ^intake-idea\n",
            "\n",
            "### Next & In Progress\n",
            "\n",
            "- [*] #task Active work ^active-work\n",
            "\n",
            "### Blocked\n",
            "\n",
            "- [?] #task Waiting on vendor [scheduled:: 2026-12-10] ^waiting-vendor\n",
            "\n",
            "### Done & Canceled\n",
            "\n",
            "- [x] #task Finished thing [completion:: 2026-11-20] ^finished-thing\n",
        ),
    );
    write_file(
        &vault.join("alpha.md"),
        concat!(
            "---\n",
            "type: [[project]]\n",
            "---\n",
            "\n",
            "## Tasks\n",
            "\n",
            "- [ ] #task Alpha intake ^alpha-intake\n",
            "  - [ ] First requirement\n",
            "  - **Notes**\n",
            "    - Filed note\n",
            "- [ ] #task Alpha second ^alpha-second\n",
            "- [ ] #task Alpha third ^alpha-third\n",
        ),
    );
    prepare(&vault);
    // Settle the baseline once so every writer step starts from a vault
    // where reconcile already has nothing note-local to plan.
    let settled =
        reconcile_command(&temp, &vault, &daily, &["--format", "json"])
            .output()
            .expect("settle acceptance baseline reconcile");
    assert_success(&settled);
    let dry = reconcile_command(
        &temp,
        &vault,
        &daily,
        &["--dry-run", "--format", "json", "-r", "0"],
    )
    .output()
    .expect("verify settled baseline");
    assert_success(&dry);
    assert_nothing_note_local("baseline", &json_of(&dry));
    (temp, vault, daily)
}

fn home_env(temp: &TempDir, command: &mut std::process::Command) {
    let home = temp.path().join("home");
    fs::create_dir_all(&home).expect("create isolated home");
    command
        .env("HOME", home)
        .env("BOB_CONFIG_FILE", temp.path().join("vault/bob.yml"))
        .env("BOB_DIR", temp.path().join("vault"))
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("vault-sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .env("XDG_STATE_HOME", temp.path().join("state"));
}

fn reconcile_command(
    temp: &TempDir,
    vault: &Path,
    daily: &Path,
    args: &[&str],
) -> std::process::Command {
    let mut command = bob_command();
    command.args(["task", "reconcile"]).args(args);
    home_env(temp, &mut command);
    command.arg("--bob-dir").arg(vault);
    command.env("BOB_DAY_FILE", daily);
    command
}

fn tidy_command(temp: &TempDir, args: &[&str]) -> std::process::Command {
    let mut command = bob_command();
    command.args(["task", "tidy"]).args(args);
    home_env(temp, &mut command);
    command
}

fn capture_json(temp: &TempDir, daily: &Path, draft: &str) -> Value {
    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(temp.path().join("vault"))
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft);
    home_env(temp, &mut command);
    command.env("BOB_DAY_FILE", daily);
    let output = command.output().expect("run bob capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
        panic!(
            "capture stdout should be JSON: {error}\n{}",
            format_output(&output)
        )
    })
}

fn writer_command(
    temp: &TempDir,
    daily: &Path,
    args: &[&str],
) -> std::process::Command {
    let mut command = bob_command();
    command.args(args);
    home_env(temp, &mut command);
    command.env("BOB_DAY_FILE", daily);
    command
}

fn snooze_command(temp: &TempDir, daily: &Path, args: &[&str]) -> Output {
    let mut command = bob_command();
    command.arg("snooze").args(args);
    home_env(temp, &mut command);
    command
        .env("BOB_DAY_FILE", daily)
        .env("BOB_SNOOZE_NOTIFY_SINK", temp.path().join("notify.json"));
    command.output().expect("run bob snooze")
}

fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!("expected JSON ({error}):\n{}", format_output(output))
    })
}

fn reasons(item: &Value) -> Vec<String> {
    item.get("reason_kinds")
        .and_then(Value::as_array)
        .map(|reasons| {
            reasons
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Mirror `scripts/dev/reconcile-drift::classify_reconcile` for the
/// note-local categories: status-group moves, badge refreshes, local
/// `[?]` flips (recurring or plain), and mention-strip phantoms.
fn note_local_counts(payload: &Value) -> BTreeMap<&'static str, usize> {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::from([
        ("status_group_move", 0),
        ("badge_row", 0),
        ("local_schedule_flip", 0),
        ("recurring_spawn_flip", 0),
        ("linked_from_mention_strip", 0),
    ]);
    let sections = payload
        .get("grouped_task_sections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for section in &sections {
        let moved = section
            .get("moved_block_count")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if moved > 0 {
            *counts.get_mut("status_group_move").expect("move count") +=
                moved as usize;
        } else {
            *counts.get_mut("badge_row").expect("badge count") += 1;
        }
    }
    let blocked = payload
        .get("marked_blocked")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for item in &blocked {
        if reasons(item)
            .iter()
            .any(|reason| reason == "local_schedule")
        {
            let blob = ["description", "detail", "line", "task"]
                .into_iter()
                .filter_map(|key| item.get(key).and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            let recurring = blob.contains("🔁")
                || item.get("description").and_then(Value::as_str).is_some_and(
                    |description| {
                        description.contains("[repeat::")
                            || description.contains("repeat:")
                    },
                );
            if recurring {
                *counts
                    .get_mut("recurring_spawn_flip")
                    .expect("recur count") += 1;
            } else {
                *counts
                    .get_mut("local_schedule_flip")
                    .expect("schedule count") += 1;
            }
        }
    }
    let linked = payload
        .get("linked_from_line_updates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for item in &linked {
        let removed = item
            .get("mentions_removed")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        if removed > 0 {
            *counts
                .get_mut("linked_from_mention_strip")
                .expect("mention count") += 1;
        }
    }
    counts
}

fn assert_nothing_note_local(step: &str, payload: &Value) {
    assert_eq!(
        payload["sorted_pomodoros"].as_array().map(Vec::len),
        Some(0),
        "{step}: reconcile still plans closed Pomodoro sorting: {payload}"
    );
    let counts = note_local_counts(payload);
    let total: usize = counts.values().sum();
    assert_eq!(
        total,
        0,
        "{step}: reconcile still plans note-local work {counts:?}:\n{}",
        serde_json::to_string_pretty(payload).expect("pretty reconcile JSON"),
    );
}

fn md_snapshot(vault: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(
        root: &Path,
        current: &Path,
        files: &mut BTreeMap<String, Vec<u8>>,
    ) {
        for entry in fs::read_dir(current).expect("read vault tree") {
            let entry = entry.expect("vault entry");
            let path = entry.path();
            if path.is_dir() {
                visit(root, &path, files);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                files.insert(
                    path.strip_prefix(root)
                        .expect("relative note path")
                        .to_string_lossy()
                        .into_owned(),
                    fs::read(&path).expect("read note bytes"),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    visit(vault, vault, &mut files);
    files
}

/// After each writer step: dry-run reconcile plans nothing note-local,
/// tidy reports zero moves, and a live reconcile changes no note bytes.
fn assert_settled(temp: &TempDir, vault: &Path, daily: &Path, step: &str) {
    let dry = reconcile_command(
        temp,
        vault,
        daily,
        &["--dry-run", "--format", "json", "-r", "0"],
    )
    .output()
    .expect("dry-run reconcile");
    assert_success(&dry);
    assert_nothing_note_local(step, &json_of(&dry));

    let tidy = tidy_command(temp, &["-f", "json"])
        .output()
        .expect("dry-run tidy");
    assert_success(&tidy);
    let tidy_json = json_of(&tidy);
    assert_eq!(
        tidy_json["counts"]["moves"].as_u64().unwrap_or(u64::MAX),
        0,
        "{step}: tidy still plans moves:\n{}",
        serde_json::to_string_pretty(&tidy_json).expect("pretty tidy JSON"),
    );
    assert_eq!(
        tidy_json["counts"]["tasks_changed"]
            .as_u64()
            .unwrap_or(u64::MAX),
        0,
        "{step}: tidy still plans task changes:\n{}",
        serde_json::to_string_pretty(&tidy_json).expect("pretty tidy JSON"),
    );

    let agent = vault.join(AGENT_NOTE);
    if agent.exists() {
        let expected = if agent_waits(&agent) {
            "Review"
        } else {
            "In Progress"
        };
        let note = ["work.md", "alpha.md"]
            .map(|note| vault.join(note))
            .into_iter()
            .find(|note| fs::read_to_string(note).unwrap().contains("^check"))
            .expect("the agent's task survives");
        assert_eq!(heading_of(&note, "^check"), expected, "{step}");
        assert_eq!(heading_of(&note, "^own-work"), "In Progress", "{step}");
    }

    let before = md_snapshot(vault);
    let live = reconcile_command(temp, vault, daily, &["-r", "0"])
        .output()
        .expect("live reconcile");
    assert_success(&live);
    assert_eq!(
        md_snapshot(vault),
        before,
        "{step}: live reconcile rewrote note bytes the writer should have settled",
    );
}

#[test]
fn capture_into_grouped_note_leaves_nothing_note_local() {
    for (temp, vault, daily) in
        vaults("bob-cli-settle-acceptance-capture", "work.md")
    {
        let json =
            capture_json(&temp, &daily, "Polish the release notes @work %s15");
        assert_eq!(json["ok"], true, "{json}");
        let work =
            fs::read_to_string(vault.join("work.md")).expect("read work");
        assert!(
            work.contains("- [?] #task Polish the release notes"),
            "future-scheduled capture is born Blocked:\n{work}",
        );
        assert_settled(&temp, &vault, &daily, "capture");
    }
}

#[test]
fn task_move_between_grouped_notes_leaves_nothing_note_local() {
    for (temp, vault, daily) in
        vaults("bob-cli-settle-acceptance-move", "alpha.md")
    {
        let output = writer_command(
            &temp,
            &daily,
            &[
                "task",
                "move",
                "-f",
                "json",
                "alpha",
                "work",
                "-b",
                "alpha-second",
            ],
        )
        .output()
        .expect("run bob task move");
        assert_success(&output);
        let work =
            fs::read_to_string(vault.join("work.md")).expect("read work");
        assert!(
            work.contains("Alpha second"),
            "moved task lands in the destination note:\n{work}",
        );
        assert_settled(&temp, &vault, &daily, "task move");
    }
}

#[test]
fn demote_reports_the_final_lines_and_reconcile_changes_nothing() {
    for (temp, vault, daily) in
        vaults("bob-cli-settle-acceptance-demote", "alpha.md")
    {
        let output = writer_command(
            &temp,
            &daily,
            &[
                "task",
                "demote",
                "-f",
                "json",
                "alpha:alpha-second",
                "-i",
                "alpha:alpha-intake",
            ],
        )
        .output()
        .expect("run bob task demote");
        assert_success(&output);
        let doc = json_of(&output);
        let home = &doc["home"];
        let note = fs::read_to_string(vault.join("alpha.md")).unwrap();
        let row = |at: &Value| {
            note.lines()
                .nth(at.as_u64().unwrap() as usize - 1)
                .unwrap()
                .trim()
        };
        assert_eq!(row(&home["line"]), home["text"]);
        assert!(row(&home["owner"]["line"]).ends_with("^alpha-intake"));
        assert_settled(&temp, &vault, &daily, "task demote");
    }
}

#[test]
fn task_split_and_merge_leave_nothing_note_local() {
    for (temp, vault, daily) in
        vaults("bob-cli-settle-acceptance-split", "alpha.md")
    {
        let split = writer_command(
            &temp,
            &daily,
            &[
                "task",
                "split",
                "-f",
                "json",
                "alpha:alpha-intake",
                "-m",
                "Filed note",
            ],
        )
        .output()
        .expect("run bob task split");
        assert_success(&split);
        assert_settled(&temp, &vault, &daily, "task split");
        turn_agent(&vault);

        // Merge between requirement-less tasks: the canceled tombstone and
        // the copied requirement settle into their groups in the same write.
        let merge = writer_command(
            &temp,
            &daily,
            &[
                "task",
                "merge",
                "-f",
                "json",
                "-i",
                "alpha:alpha-third",
                "alpha:alpha-second",
            ],
        )
        .output()
        .expect("run bob task merge");
        assert_success(&merge);
        let alpha =
            fs::read_to_string(vault.join("alpha.md")).expect("read alpha");
        assert!(
            alpha.contains("Alpha second"),
            "merged content lands in the destination task:\n{alpha}",
        );
        assert_settled(&temp, &vault, &daily, "task merge");
    }
}

#[test]
fn merge_into_req_owning_task_leaves_nothing_note_local() {
    for (temp, vault, daily) in
        vaults("bob-cli-settle-acceptance-merge-req", "alpha.md")
    {
        let merge = writer_command(
            &temp,
            &daily,
            &[
                "task",
                "merge",
                "-o",
                "-f",
                "json",
                "-i",
                "alpha:alpha-intake",
                "alpha:alpha-second",
            ],
        )
        .output()
        .expect("run merge into req-owning task");
        assert_success(&merge);
        let alpha =
            fs::read_to_string(vault.join("alpha.md")).expect("read alpha");
        assert!(
            alpha.contains("- [ ] Alpha second [created_at:: 2026-11-25T09:30]\n"),
            "source becomes a stamped requirement under the req-owning target:\n{alpha}"
        );
        assert_settled(&temp, &vault, &daily, "merge into req-owning task");
    }
}

#[test]
fn ref_today_leaves_nothing_note_local() {
    for (temp, vault, daily) in
        vaults("bob-cli-settle-acceptance-ref-today", "work.md")
    {
        // Reference plus its reading task, following the `bob ref today`
        // parity fixture: the reading task lives in the area note.
        write_file(
            &vault.join("ref/papers/attention.md"),
            concat!(
                "---\n",
                "status: ready\n",
                "title: Attention Is All You Need\n",
                "id: attention\n",
                "---\n",
                "# Attention Is All You Need\n",
            ),
        );
        let work_before =
            fs::read_to_string(vault.join("work.md")).expect("read work");
        let with_reading = format!(
            "{work_before}- [ ] #task #ref [[ref/papers/attention]] ^ref-attention\n"
        );
        write_file(&vault.join("work.md"), &with_reading);
        // Re-settle the baseline with the new reading task so the writer step
        // starts from nothing note-local.
        let resettled =
            reconcile_command(&temp, &vault, &daily, &["--format", "json"])
                .output()
                .expect("settle baseline with reading task");
        assert_success(&resettled);
        turn_agent(&vault);
        let output =
            writer_command(&temp, &daily, &["ref", "today", "attention"])
                .output()
                .expect("run bob ref today");
        assert_success(&output);
        let work =
            fs::read_to_string(vault.join("work.md")).expect("read work");
        assert!(
            work.contains("^ref-attention"),
            "reading task stays in its note:\n{work}",
        );
        assert_settled(&temp, &vault, &daily, "ref today");
    }
}

#[test]
fn snooze_add_and_drop_leave_nothing_note_local() {
    for (temp, vault, daily) in
        vaults("bob-cli-settle-acceptance-snooze", "work.md")
    {
        let added = snooze_command(
            &temp,
            &daily,
            &["add", "work:intake-idea", "15:30", "-f", "json"],
        );
        assert_success(&added);
        assert_eq!(json_of(&added)["status"], "added");
        assert_settled(&temp, &vault, &daily, "snooze add");

        // A drop edits only the daily note, so the agent stays as it is.
        let dropped = snooze_command(
            &temp,
            &daily,
            &["drop", "work:intake-idea", "-f", "json"],
        );
        assert_success(&dropped);
        assert_eq!(json_of(&dropped)["status"], "dropped");
        assert_settled(&temp, &vault, &daily, "snooze drop");
    }
}

#[test]
fn reroll_leaves_nothing_note_local() {
    for (temp, vault, daily) in
        vaults("bob-cli-settle-acceptance-reroll", "work.md")
    {
        let config = vault.join("bob.yml");
        let text = fs::read_to_string(&config).expect("read config");
        write_file(&config, &format!("{text}{PRIORITY_CONFIG}"));
        let work = vault.join("work.md");
        let text = fs::read_to_string(&work).expect("read work");
        let due = "- [ ] #task Roll me [priority:: high] [scheduled:: 2026-11-20] ^roll-me\n";
        let text = text.replacen(
            "- [ ] #task Intake",
            &format!("{due}- [ ] #task Intake"),
            1,
        );
        write_file(&work, &text);

        let output = writer_command(
            &temp,
            &daily,
            &["task", "reroll", "-o", "-f", "json", "-s", "7"],
        )
        .output()
        .expect("run bob task reroll");
        assert_success(&output);
        assert_eq!(heading_of(&work, "^roll-me"), "Blocked");
        assert_settled(&temp, &vault, &daily, "task reroll");
    }
}

#[test]
fn archive_leaves_nothing_note_local() {
    for (temp, vault, daily) in
        vaults("bob-cli-settle-acceptance-archive", "work.md")
    {
        let config = vault.join("bob.yml");
        let text = fs::read_to_string(&config).expect("read config");
        write_file(&config, &format!("{text}archive:\n  keep_days: 1\n"));

        let output = writer_command(
            &temp,
            &daily,
            &["task", "archive", "-f", "json", "-t", "1"],
        )
        .output()
        .expect("run bob task archive");
        assert_success(&output);
        let work = vault.join("work.md");
        let text = fs::read_to_string(&work).expect("read work");
        assert!(!text.contains("^finished-thing"), "archived:\n{text}");
        assert_settled(&temp, &vault, &daily, "task archive");
    }
}

/// The three ways the switch leaves a layout alone, and the two that change
/// it.
#[test]
fn the_switch_converts_only_when_it_is_valid() {
    let (temp, vault, daily) = harness("bob-cli-settle-acceptance-switch");
    let work = vault.join("work.md");
    let config = vault.join("bob.yml");
    let reconcile = || {
        let output = reconcile_command(&temp, &vault, &daily, &["-f", "json"])
            .output()
            .expect("run reconcile");
        assert_success(&output);
        output
    };
    let lane = || heading_of(&work, "^active-work");
    assert_eq!(lane(), "Next & In Progress");

    for (value, warns, expected) in [
        ("\"yes\"", true, "Next & In Progress"),
        ("true", false, "Next"),
        ("~", false, "Next"),
        ("3", true, "Next"),
        ("false", false, "Next & In Progress"),
    ] {
        write_file(
            &config,
            &format!(
                "{TIMEZONE_CONFIG}plan:\n  split_lane_sections: {value}\n"
            ),
        );
        let output = reconcile();
        assert_eq!(lane(), expected, "{value}");
        let warning = "plan.split_lane_sections";
        assert_eq!(stderr(&output).contains(warning), warns, "{value}");
        assert_eq!(json_of(&reconcile())["grouped_task_sections"], json!([]));
    }
}

#[test]
fn reconcile_json_counts_each_lane_of_a_split_section() {
    let (temp, vault, daily) = harness("bob-cli-settle-acceptance-json");
    let work = vault.join("work.md");
    let text = fs::read_to_string(&work).expect("read work");
    let started = concat!(
        "- [/] #task Check the draft [[agents/2026/k1|🤖 k1]] ^check\n",
        "- [/] #task Own work ^own-work\n",
    );
    write_file(
        &work,
        &text.replacen(
            "- [ ] #task Intake",
            &format!("{started}- [ ] #task Intake"),
            1,
        ),
    );
    write_agent_note(&vault, "review");
    let preview = || {
        let args = ["--dry-run", "-f", "json", "-r", "0"];
        let output = reconcile_command(&temp, &vault, &daily, &args)
            .output()
            .expect("dry-run reconcile");
        assert_success(&output);
        let sections = json_of(&output)["grouped_task_sections"].clone();
        let sections = sections.as_array().expect("sections").clone();
        let section = sections
            .into_iter()
            .find(|section| section["path"] == "work.md")
            .expect("work.md is grouped");
        let destinations = section["moved_blocks"]
            .as_array()
            .expect("moved blocks")
            .iter()
            .map(|block| block["destination"].clone())
            .collect::<Vec<_>>();
        (section, destinations)
    };

    let (joined, destinations) = preview();
    assert_eq!(joined["next_and_in_progress"], 3);
    for lane in ["review", "in_progress", "next"] {
        assert_eq!(joined.get(lane), Some(&Value::Null), "{lane}");
    }
    assert_eq!(destinations, vec!["next_and_in_progress"; 2]);

    write_file(
        &vault.join("bob.yml"),
        &format!("{TIMEZONE_CONFIG}{SPLIT_LINES}"),
    );
    let (split, destinations) = preview();
    assert_eq!(split["next_and_in_progress"], 3);
    for lane in ["review", "in_progress", "next"] {
        assert_eq!(split[lane], 1, "{lane}");
    }
    assert_eq!(destinations, ["review", "in_progress", "next"]);
}
