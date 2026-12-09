//! Last-entry `x` closes leave no empty Pomodoro stub.

use super::pomodoro_close::{
    run_close_expect_error, run_close_json, run_close_json_flags,
};
use crate::support::*;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-09-28 09:37:00";

fn last_entry_vault(
    name: &str,
    day_body: &str,
    extra: &[(&str, &str)],
) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    let day_file = vault.join("2026").join("20260928.md");
    write_toggle_task_settings(&vault);
    write_file(
        &vault.join("bob.yml"),
        concat!(
            "gaps:\n  track_empty: false\n",
            "types:\n  FIX: blue\n  PLAN: yellow\n  BUILD: yellow\n",
        ),
    );
    write_file(&day_file, day_body);
    for (relative, contents) in extra {
        write_file(&vault.join(relative), contents);
    }
    (temp, vault, day_file)
}

fn last_plan_with_link(name: &str) -> (TempDir, PathBuf, PathBuf) {
    last_entry_vault(
        name,
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
            "\t- [[bob#^capture-stop]]\n",
        ),
        &[(
            "bob.md",
            concat!(
                "## Tasks\n",
                "\n",
                "- [*] #task Add support for `x` syntax! [created::2026-09-26] ^capture-stop\n",
            ),
        )],
    )
}

fn assert_no_empty_stub(day: &str) {
    assert!(
        !day.lines().any(|line| line == "\t- " || line == "  - "),
        "empty stub survived:\n{day}"
    );
    assert!(
        !day.contains("- [ ] ()"),
        "empty placeholder survived:\n{day}"
    );
}

fn run_human(vault: &Path, day_file: &Path, args: &[&str]) -> String {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("--")
        .args(args)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", vault.join("bob.yml"))
        .env("NO_COLOR", "1")
        .output()
        .expect("run human close");
    assert_success(&output);
    stdout(&output)
}

fn run_json_err_human_ok(
    vault: &Path,
    day_file: &Path,
    args: &[&str],
) -> String {
    run_close_expect_error(vault, day_file, NOW, args)
}

#[test]
fn last_entry_park_plus_log_leaves_no_placeholder() {
    let (_temp, vault, day_file) =
        last_plan_with_link("bob-cli-empty-close-park");
    let json = capture_json_dry_run_matches_real_config(
        &vault,
        &day_file,
        NOW,
        &vault.join("bob.yml"),
        &["x* apollo research (single agent)"],
    );
    assert_eq!(json["ok"], true, "{json}");
    assert!(json["pomodoro_close"]["next_pomodoro"].is_null(), "{json}");
    let day = fs::read_to_string(&day_file).expect("day");
    assert!(
        day.contains("- [x] (**0920-0940** [t:: 20m]) — PLAN"),
        "{day}"
    );
    assert_no_empty_stub(&day);
    let human = {
        let (_temp, vault, day_file) =
            last_plan_with_link("bob-cli-empty-close-park-human");
        run_human(&vault, &day_file, &["x* apollo research (single agent)"])
    };
    assert!(
        !human
            .lines()
            .any(|line| line.trim_start().starts_with("next:")),
        "human still printed a next line:\n{human}"
    );
}

#[test]
fn last_entry_complete_only_link_leaves_no_placeholder() {
    let (_temp, vault, day_file) =
        last_plan_with_link("bob-cli-empty-close-complete");
    let json = run_close_json(&vault, &day_file, NOW, &["x!1"]);
    assert!(json["pomodoro_close"]["next_pomodoro"].is_null(), "{json}");
    let day = fs::read_to_string(&day_file).expect("day");
    assert!(day.contains("— PLAN"), "{day}");
    assert_no_empty_stub(&day);
}

#[test]
fn last_entry_linkless_named_and_unnamed_leave_no_placeholder() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-named",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
        ),
        &[],
    );
    let json = run_close_json(&vault, &day_file, NOW, &["x"]);
    assert!(json["pomodoro_close"]["next_pomodoro"].is_null(), "{json}");
    assert_no_empty_stub(&fs::read_to_string(&day_file).expect("day"));

    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-unnamed",
        concat!("## Pomodoros\n", "\n", "- [ ] (**0920-0950** [t:: 30m])\n",),
        &[],
    );
    let json = run_close_json(&vault, &day_file, NOW, &["x"]);
    assert!(json["pomodoro_close"]["next_pomodoro"].is_null(), "{json}");
    assert_no_empty_stub(&fs::read_to_string(&day_file).expect("day"));
}

#[test]
fn last_entry_carried_link_creates_continuation_without_blank_child() {
    let (_temp, vault, day_file) =
        last_plan_with_link("bob-cli-empty-close-carry");
    let json = run_close_json(&vault, &day_file, NOW, &["x"]);
    let next = &json["pomodoro_close"]["next_pomodoro"];
    assert_eq!(next["created"], true, "{json}");
    assert_eq!(next["name"], "PLAN", "{json}");
    let day = fs::read_to_string(&day_file).expect("day");
    assert!(day.contains("- [ ] () — PLAN"), "{day}");
    assert!(day.contains("[[bob#^capture-stop]]"), "{day}");
    assert!(
        !day.lines().any(|line| line == "\t- " || line == "  - "),
        "blank child on carried continuation:\n{day}"
    );
}

#[test]
fn last_entry_deferred_link_is_carried_the_same_way() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-defer",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
            "\t- [[bob#^capture-stop]]#\n",
        ),
        &[(
            "bob.md",
            concat!(
                "## Tasks\n",
                "\n",
                "- [*] #task Add support for `x` syntax! [created::2026-09-26] ^capture-stop\n",
            ),
        )],
    );
    let json = run_close_json(&vault, &day_file, NOW, &["x"]);
    let next = &json["pomodoro_close"]["next_pomodoro"];
    assert_eq!(next["created"], true, "{json}");
    let day = fs::read_to_string(&day_file).expect("day");
    assert!(day.contains("- [ ] () — PLAN"), "{day}");
    assert!(day.contains("\t- [[bob#^capture-stop]]"), "{day}");
    assert!(!day.contains("]]#"), "{day}");
}

#[test]
fn nothing_carried_with_later_entry_reports_that_entry() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-later",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
            "- [ ] () — SASE\n",
        ),
        &[],
    );
    let json = run_close_json(&vault, &day_file, NOW, &["x"]);
    let next = &json["pomodoro_close"]["next_pomodoro"];
    assert_eq!(next["created"], false, "{json}");
    assert_eq!(next["name"], "SASE", "{json}");
    let day = fs::read_to_string(&day_file).expect("day");
    assert!(day.contains("- [ ] () — SASE"), "{day}");
    assert_eq!(day.matches("- [ ] ()").count(), 1, "{day}");
}

fn assert_childless_started_plan(day: &str, json: &serde_json::Value) {
    let start = if json["kind"] == "pomodoro_start" {
        &json["pomodoro_start"]
    } else {
        &json["captures"].as_array().expect("captures")[1]["pomodoro_start"]
    };
    assert_eq!(start["created_pomodoro"], true, "{json}");
    assert_eq!(start["pomodoro_name"], "PLAN", "{json}");
    assert!(
        day.lines().any(|line| {
            line.starts_with("- [ ] (**") && line.contains("— PLAN")
        }),
        "missing started PLAN:\n{day}"
    );
    assert_no_empty_stub(day);
}

#[test]
fn same_capture_x_equals_starts_childless_continuation() {
    let (_temp_a, vault_a, day_a) = last_entry_vault(
        "bob-cli-empty-close-chain-a",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
        ),
        &[],
    );
    let chain = run_close_json(&vault_a, &day_a, NOW, &["x ="]);
    let day_chain = fs::read_to_string(&day_a).expect("chain day");
    assert_childless_started_plan(&day_chain, &chain);

    let (_temp_b, vault_b, day_b) = last_entry_vault(
        "bob-cli-empty-close-chain-b",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
        ),
        &[],
    );
    let blank = run_with_stdin(
        bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault_b)
            .arg("-f")
            .arg("json")
            .env("BOB_DAY_FILE", &day_b)
            .env("BOB_NOW", NOW)
            .env("BOB_CONFIG_FILE", vault_b.join("bob.yml")),
        "x\n\n=\n",
    );
    assert_success(&blank);
    let blank_json: serde_json::Value =
        serde_json::from_str(stdout(&blank).trim()).expect("blank JSON");
    let day_blank = fs::read_to_string(&day_b).expect("blank day");
    assert_eq!(day_chain, day_blank);
    assert_childless_started_plan(&day_blank, &blank_json);
}

#[test]
fn same_capture_x_equals_three_keeps_its_timing() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-chain-3",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
        ),
        &[],
    );
    let json = run_close_json(&vault, &day_file, NOW, &["x =3"]);
    let start =
        &json["captures"].as_array().expect("captures")[1]["pomodoro_start"];
    assert_eq!(start["duration_minutes"], 15, "{json}");
    assert_eq!(start["created_pomodoro"], true, "{json}");
    assert_no_empty_stub(&fs::read_to_string(&day_file).expect("day"));
}

#[test]
fn same_capture_x_equals_drop_on_empty_continuation_refuses() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-drop",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
        ),
        &[],
    );
    let error = run_json_err_human_ok(&vault, &day_file, &["x =~1"]);
    assert!(
        error.contains(
            "`=~1` names task 1, but PLAN has no queued Task Links; start it with `=`"
        ),
        "{error}"
    );
}

#[test]
fn intervening_typed_placeholder_starts_fix_and_leaves_no_plan_stub() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-intervening",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
        ),
        &[],
    );
    let output = run_with_stdin(
        bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("-f")
            .arg("json")
            .env("BOB_DAY_FILE", &day_file)
            .env("BOB_NOW", NOW)
            .env("BOB_CONFIG_FILE", vault.join("bob.yml")),
        "x\n\nFoo @bob:foo #fix\n\n=\n",
    );
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("batch JSON");
    let day = fs::read_to_string(&day_file).expect("day");
    assert!(
        !day.contains("— PLAN")
            || day
                .lines()
                .filter(
                    |line| line.contains("— PLAN") && line.starts_with("- [ ]")
                )
                .count()
                == 0,
        "PLAN stub survived:\n{day}"
    );
    assert!(
        day.lines().any(|line| {
            line.starts_with("- [ ] (**") && line.contains("— FIX")
        }),
        "FIX did not start:\n{day}\n{json}"
    );
    let start = json["captures"]
        .as_array()
        .expect("captures")
        .iter()
        .find(|item| item["kind"] == "pomodoro_start")
        .expect("start item");
    assert_eq!(start["pomodoro_start"]["pomodoro_name"], "FIX", "{json}");
}

#[test]
fn unnamed_record_after_last_entry_close_refuses() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-xeq",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0700-0725** [t:: 25m]) — PLAN\n",
        ),
        &[],
    );
    let output = run_with_stdin(
        bob_command()
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .arg("-f")
            .arg("json")
            .env("BOB_DAY_FILE", &day_file)
            .env("BOB_NOW", NOW)
            .env("BOB_CONFIG_FILE", vault.join("bob.yml")),
        "x\n\nx=\n",
    );
    assert!(
        !output.status.success(),
        "expected unnamed x= refusal:\n{}",
        format_output(&output)
    );
    let error = stdout(&output);
    assert!(
        error.contains("no future Pomodoro to record; name one"),
        "{error}"
    );
}

#[test]
fn standalone_bare_start_after_last_entry_close_refuses() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-standalone",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
        ),
        &[],
    );
    let closed = run_close_json(&vault, &day_file, NOW, &["x"]);
    assert!(
        closed["pomodoro_close"]["next_pomodoro"].is_null(),
        "{closed}"
    );
    let error = run_json_err_human_ok(&vault, &day_file, &["="]);
    assert!(error.contains("no future Pomodoro to start"), "{error}");
    assert!(error.contains("no open `- [ ] ()` placeholder"), "{error}");
}

#[test]
fn successor_pull_in_on_last_entry_creates_same_name_continuation() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-successor",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
            "\t- [[sase#^fix]]\n",
        ),
        &[(
            "sase.md",
            concat!(
                "- [ ] #task Fix [id:: fix] ^fix\n",
                "- [?] #task Follower [dependsOn:: fix] [id:: follower] ^follower\n",
            ),
        )],
    );
    let json =
        run_close_json_flags(&vault, &day_file, NOW, &["-p", "1"], &["x!"]);
    let next = &json["pomodoro_close"]["next_pomodoro"];
    assert_eq!(next["created"], true, "{json}");
    assert_eq!(next["name"], "PLAN", "{json}");
    let day = fs::read_to_string(&day_file).expect("day");
    assert!(day.contains("- [ ] () — PLAN"), "{day}");
    assert!(day.contains("[[sase#^follower]]"), "{day}");
    assert!(
        !day.lines().any(|line| line == "\t- " || line == "  - "),
        "blank child on successor continuation:\n{day}"
    );
}

#[test]
fn record_last_placeholder_with_nothing_carried_leaves_no_continuation() {
    let (_temp, vault, day_file) = last_entry_vault(
        "bob-cli-empty-close-record",
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [x] (**0700-0800** [t:: 60m]) — WORK\n",
            "  - [[bob#^capture-stop]]\n",
            "- [ ] () — BUILD\n",
        ),
        &[(
            "bob.md",
            concat!(
                "## Tasks\n",
                "\n",
                "- [*] #task Add support for `x` syntax! [created::2026-09-26] ^capture-stop\n",
            ),
        )],
    );
    let json = run_close_json(&vault, &day_file, NOW, &["x=build"]);
    assert_eq!(json["kind"], "pomodoro_past", "{json}");
    let day = fs::read_to_string(&day_file).expect("day");
    assert!(day.contains("— BUILD"), "{day}");
    assert_eq!(
        day.lines().filter(|line| line.starts_with("- [ ]")).count(),
        0,
        "record left an open continuation:\n{day}"
    );
}

#[test]
fn dry_run_last_entry_park_previews_no_created_next() {
    let (_temp, vault, day_file) =
        last_plan_with_link("bob-cli-empty-close-dry");
    let json = run_close_json_flags(
        &vault,
        &day_file,
        NOW,
        &["--dry-run"],
        &["x* log"],
    );
    assert_eq!(json["dry_run"], true, "{json}");
    assert!(json["pomodoro_close"]["next_pomodoro"].is_null(), "{json}");
    let before = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] (**0920-0950** [t:: 30m]) — PLAN\n",
        "\t- [[bob#^capture-stop]]\n",
    );
    assert_eq!(fs::read_to_string(&day_file).expect("day"), before);
}
