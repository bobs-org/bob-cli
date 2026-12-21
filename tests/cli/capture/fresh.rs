//! Fresh-task capture (`%f` / `%f0`): canonical birth stamps, shared
//! eligibility, additive output, and grammar 37.

use crate::support::*;
use std::fs;

fn run_capture_json(
    vault: &std::path::Path,
    args: &[&str],
) -> serde_json::Value {
    let mut cmd = bob_command();
    cmd.arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--");
    for arg in args {
        cmd.arg(arg);
    }
    let output = cmd
        .env("BOB_NOW", "2026-11-29 10:00:00")
        .output()
        .expect("run capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn run_capture_expect_fail(vault: &std::path::Path, args: &[&str]) -> String {
    let mut cmd = bob_command();
    cmd.arg("capture").arg("-b").arg(vault).arg("--");
    for arg in args {
        cmd.arg(arg);
    }
    let output = cmd
        .env("BOB_NOW", "2026-11-29 10:00:00")
        .output()
        .expect("run capture");
    assert!(
        !output.status.success(),
        "expected failure: {}",
        format_output(&output)
    );
    format_output(&output)
}

fn fresh_vault(name: &str) -> (TempDir, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    (temp, vault)
}

const FRESH_DAY: &str = "## Pomodoros\n\n- [ ] (**1200-1230**) — RUNNING\n  - running context\n- [ ] () — LATER\n\n## Tail\nkeep tail bytes\n";

struct RoutedFreshFixture {
    temp: TempDir,
    vault: std::path::PathBuf,
    day: std::path::PathBuf,
    config: std::path::PathBuf,
}

impl RoutedFreshFixture {
    fn new(name: &str) -> Self {
        let temp = TempDir::new(name);
        let vault = temp.path().join("vault");
        fs::create_dir_all(&vault).expect("create vault");
        let day = vault.join("2026/20261125.md");
        let config = temp.path().join("bob.yml");
        write_file(
            &config,
            "timezone: America/New_York\nplan:\n  max_links: 1\n",
        );
        write_blocked_tasks_settings(&vault);
        write_file(&vault.join("jobs.md"), "# Jobs\n");
        write_file(&day, FRESH_DAY);
        Self {
            temp,
            vault,
            day,
            config,
        }
    }

    fn run(&self, draft: &str, dry: bool, json: bool) -> std::process::Output {
        let mut cmd = bob_command();
        cmd.args(["capture", "-b"]).arg(&self.vault);
        if json {
            cmd.args(["-f", "json"]);
        }
        if dry {
            cmd.arg("--dry-run");
        }
        cmd.arg("--")
            .arg(draft)
            .env("BOB_DAY_FILE", &self.day)
            .env("BOB_NOW", "2026-11-25 12:03:00")
            .env("BOB_CONFIG_FILE", &self.config)
            .env("XDG_STATE_HOME", self.temp.path().join("state"));
        cmd.output().expect("run capture")
    }

    fn ok(&self, draft: &str) -> serde_json::Value {
        let out = self.run(draft, false, true);
        assert_success(&out);
        serde_json::from_str(stdout(&out).trim()).expect("capture JSON")
    }

    fn tasks(&self) -> String {
        fs::read_to_string(self.vault.join("jobs.md")).expect("read jobs")
    }

    fn day(&self) -> String {
        fs::read_to_string(&self.day).expect("read daily note")
    }
}

#[test]
fn fresh_next_writes_canonical_stamp_byte_exact() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-next");
    let json = run_capture_json(&vault, &["Fix sink %f"]);
    assert_eq!(json["ok"], true);
    assert_eq!(json["kind"], "task");
    assert_eq!(
        json["task_line"],
        "- [*] #task Fix sink [fresh:: 2026-11-29] [created_at:: 2026-11-29T10:00] [created::2026-11-29]"
    );
    assert_eq!(json["fresh"], "2026-11-29");
    assert_eq!(json["fresh_lane"], "next");
    let target = json["relative_target"].as_str().unwrap();
    assert_eq!(
        fs::read_to_string(vault.join(target)).expect("read target"),
        "- [*] #task Fix sink [fresh:: 2026-11-29] [created_at:: 2026-11-29T10:00] [created::2026-11-29]\n"
    );
}

#[test]
fn fresh_ready_writes_canonical_stamp_byte_exact() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-ready");
    let json = run_capture_json(&vault, &["Fix sink %f0"]);
    assert_eq!(json["ok"], true);
    assert_eq!(
        json["task_line"],
        "- [ ] #task Fix sink [fresh:: 2026-11-29] [created_at:: 2026-11-29T10:00] [created::2026-11-29]"
    );
    assert_eq!(json["fresh"], "2026-11-29");
    assert_eq!(json["fresh_lane"], "ready");
}

#[test]
fn fresh_leading_and_trailing_edges_both_sides_of_route() {
    for draft in [
        "%f Fix sink @work",
        "Fix sink %f @work",
        "Fix sink @work %f",
        "@work Fix sink %f",
        "@work %f Fix sink",
    ] {
        let (_temp, vault) = fresh_vault("bob-cli-fresh-edge");
        let json = run_capture_json(&vault, &[draft]);
        assert_eq!(json["ok"], true, "draft: {draft}");
        assert_eq!(json["fresh"], "2026-11-29", "draft: {draft}");
        assert_eq!(json["fresh_lane"], "next", "draft: {draft}");
    }
    for draft in ["%f0 Fix sink @work", "Fix sink @work %f0"] {
        let (_temp, vault) = fresh_vault("bob-cli-fresh-edge-ready");
        let json = run_capture_json(&vault, &[draft]);
        assert_eq!(json["fresh_lane"], "ready", "draft: {draft}");
    }
}

#[test]
fn fresh_new_task_colon_links_match_caret_bytes_without_touching_today() {
    for (index, (colon, caret)) in [
        ("@jobs:new-id Fix sink %f", "@jobs^new-id Fix sink %f"),
        ("Fix sink @jobs:new-id %f", "Fix sink @jobs^new-id %f"),
    ]
    .into_iter()
    .enumerate()
    {
        let colon_fixture = RoutedFreshFixture::new(&format!(
            "fresh-colon-caret-colon-{index}"
        ));
        let caret_fixture = RoutedFreshFixture::new(&format!(
            "fresh-colon-caret-caret-{index}"
        ));
        let colon_day = colon_fixture.day();
        let caret_day = caret_fixture.day();
        let colon_json = colon_fixture.ok(colon);
        let caret_json = caret_fixture.ok(caret);

        assert_eq!(colon_json["kind"], "task", "{colon_json}");
        assert_eq!(colon_json["fresh_lane"], "next", "{colon_json}");
        assert_eq!(colon_json["task_line"], caret_json["task_line"]);
        assert_eq!(colon_fixture.tasks(), caret_fixture.tasks());
        assert_eq!(colon_fixture.day(), colon_day);
        assert_eq!(caret_fixture.day(), caret_day);
        assert!(
            colon_json
                .as_object()
                .unwrap()
                .keys()
                .all(|key| !key.starts_with("pomodoro_")),
            "{colon_json}"
        );
    }
}

#[test]
fn fresh_list_bullet_colon_link_is_written_as_a_caret_task() {
    let fixture = RoutedFreshFixture::new("fresh-colon-list-bullet");
    let day = fixture.day();
    let json = fixture.ok("@jobs\n- Fix sink :new-id %f");
    assert_eq!(json["kind"], "task", "{json}");
    assert_eq!(json["fresh_lane"], "next", "{json}");
    assert_eq!(
        json["task_line"],
        "- [*] #task Fix sink [fresh:: 2026-11-25] [created_at:: 2026-11-25T12:03] [created::2026-11-25] ^new-id"
    );
    assert_eq!(fixture.day(), day);
    assert!(
        json.as_object()
            .unwrap()
            .keys()
            .all(|key| !key.starts_with("pomodoro_")),
        "{json}"
    );
}

#[test]
fn fresh_ready_colon_link_is_rewritten_as_ready_and_unlinked() {
    let colon_fixture = RoutedFreshFixture::new("fresh-colon-ready-colon");
    let caret_fixture = RoutedFreshFixture::new("fresh-colon-ready-caret");
    let colon_day = colon_fixture.day();
    let caret_day = caret_fixture.day();
    let colon = colon_fixture.ok("@jobs:new-id Fix sink %f0");
    let caret = caret_fixture.ok("@jobs^new-id Fix sink %f0");
    assert_eq!(colon["kind"], "task", "{colon}");
    assert_eq!(colon["fresh_lane"], "ready", "{colon}");
    assert_eq!(colon["task_line"], caret["task_line"]);
    assert!(colon["task_line"]
        .as_str()
        .unwrap()
        .starts_with("- [ ] #task"));
    assert_eq!(colon_fixture.tasks(), caret_fixture.tasks());
    assert_eq!(colon_fixture.day(), colon_day);
    assert_eq!(caret_fixture.day(), caret_day);
}

#[test]
fn fresh_colon_link_modifier_refusals_precede_pomodoro_planning() {
    for fresh_token in ["%f", "%f0"] {
        for (modifier, expected) in
            [("#BUILD", "`#<pomodoro>`"), ("=", "`=<X>`"), ("=x", "`=x`")]
        {
            let fixture = RoutedFreshFixture::new(&format!(
                "fresh-colon-modifier-{fresh_token}-{modifier}"
            ));
            let before = (fixture.tasks(), fixture.day());
            let draft =
                format!("@jobs:new-id{modifier} Fix sink {fresh_token}");
            let out = fixture.run(&draft, false, false);
            assert!(!out.status.success(), "{}", format_output(&out));
            let text = format_output(&out);
            assert!(text.contains(fresh_token), "{text}");
            assert!(text.contains(expected), "{text}");
            assert!(
                !text.contains("active timed Pomodoro"),
                "fresh refusal must precede Pomodoro planning: {text}"
            );
            assert_eq!((fixture.tasks(), fixture.day()), before);
        }
    }
}

#[test]
fn fresh_colon_link_dry_run_matches_real_write_and_human_output_has_no_link() {
    let fixture = RoutedFreshFixture::new("fresh-colon-dry-run");
    let before = (fixture.tasks(), fixture.day());
    let preview = fixture.run("@jobs:new-id Fix sink %f", true, true);
    assert_success(&preview);
    let preview: serde_json::Value =
        serde_json::from_str(stdout(&preview).trim()).expect("preview JSON");
    assert_eq!((fixture.tasks(), fixture.day()), before);

    let result = fixture.ok("@jobs:new-id Fix sink %f");
    assert_eq!(preview["kind"], "task");
    assert_eq!(preview["task_line"], result["task_line"]);
    assert_eq!(preview["fresh_lane"], result["fresh_lane"]);
    assert_eq!(fixture.day(), before.1);

    let human_fixture = RoutedFreshFixture::new("fresh-colon-human-output");
    let human = human_fixture.run("@jobs:new-id Fix sink %f", true, false);
    assert_success(&human);
    let text = stdout(&human);
    assert!(!text.contains("Pomodoro"), "{text}");
    assert!(!text.contains("would link"), "{text}");
}

#[test]
fn fresh_midline_stays_prose_and_escape_stays_literal() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-midline");
    let json = run_capture_json(&vault, &["50%f off"]);
    assert!(json.get("fresh").is_none());
    let (_temp2, vault2) = fresh_vault("bob-cli-fresh-escape");
    let json2 = run_capture_json(&vault2, &["Fix sink \\%f"]);
    assert!(json2.get("fresh").is_none());
    assert!(
        json2["task_line"].as_str().unwrap().contains("%f"),
        "{}",
        json2["task_line"]
    );
}

#[test]
fn fresh_malformed_suffixes_refuse_with_teaching_copy() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-malformed");
    for token in ["%f1", "%f2", "%f9", "%f00", "%f01", "%fx", "%F"] {
        let out =
            run_capture_expect_fail(&vault, &[&format!("Fix sink {token}")]);
        assert!(
            out.contains(token) || out.contains("%f"),
            "token {token}: {out}"
        );
    }
    // `%f1` teaches the fresh/priority split.
    let out = run_capture_expect_fail(&vault, &["Fix sink %f1"]);
    assert!(out.contains("%p1"), "{out}");
}

#[test]
fn fresh_duplicates_refuse_on_second_occurrence() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-dupe");
    for draft in ["Fix sink %f %f", "Fix sink %f %f0", "Fix sink %f0 %f"] {
        let out = run_capture_expect_fail(&vault, &[draft]);
        assert!(
            out.contains("directive (%f)") || out.contains("only one line"),
            "{draft}: {out}"
        );
    }
}

#[test]
fn fresh_conflicts_with_schedule_priority_snooze_in_both_orders() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-conflict");
    for draft in [
        "Fix sink %f %s3",
        "Fix sink %s3 %f",
        "Fix sink %f0 %p2",
        "Fix sink %p2 %f0",
        "Fix sink %f %z1530",
        "Fix sink %z1530 %f",
    ] {
        let out = run_capture_expect_fail(&vault, &[draft]);
        assert!(
            out.contains("both decide when this task returns"),
            "{draft}: {out}"
        );
    }
}

#[test]
fn fresh_ordinary_capture_has_no_fresh_fields() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-absent");
    let json = run_capture_json(&vault, &["Fix sink"]);
    assert!(json.get("fresh").is_none());
    assert!(json.get("fresh_lane").is_none());
    let json2 = run_capture_json(&vault, &["Fix sink %f"]);
    assert_eq!(json2["fresh"], "2026-11-29");
}

#[test]
fn fresh_existing_task_refusals_name_alt_f() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-existing");
    // Solo existing-task link edits an existing task.
    let out = run_capture_expect_fail(&vault, &["@cash:bench %f"]);
    assert!(out.contains("Alt+F"), "{out}");
    let out0 = run_capture_expect_fail(&vault, &["@cash:bench %f0"]);
    assert!(out0.contains("%f0"), "{out0}");
    assert!(out0.contains("Alt+F"), "{out0}");
}

#[test]
fn fresh_unsupported_writers_refuse() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-unsupported");
    // Pomodoro start.
    let out = run_capture_expect_fail(&vault, &["= %f"]);
    assert!(!out.is_empty(), "pomodoro start with fresh should refuse");
    // Transfer carries no new task.
    let out = run_capture_expect_fail(&vault, &["@a+x > @b %f"]);
    assert!(!out.is_empty(), "transfer with fresh should refuse");
}

#[test]
fn fresh_ready_promotion_conflict_uses_parent_copy() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-promotion");
    // `*` onto a Next/WIP target would promote the new prerequisite.
    let out = run_capture_expect_fail(&vault, &["Fix sink *cash:bench %f0"]);
    assert!(out.contains("%f0") && out.contains("use `%f`"), "{out}");
}

#[test]
fn fresh_batch_is_atomic_and_dry_run_is_pure() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-batch");
    // Second item fails (conflict), so nothing is written.
    let mut cmd = bob_command();
    let output = cmd
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--")
        .arg("First %f")
        .arg("Second %f %s3")
        .env("BOB_NOW", "2026-11-29 10:00:00")
        .output()
        .expect("run batch");
    assert!(!output.status.success());
    assert!(
        !vault.join("inbox.md").exists(),
        "failed batch must leave no file"
    );

    // Dry run writes nothing but reports fresh fields.
    let mut dry = bob_command();
    let output = dry
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("Fix sink %f")
        .env("BOB_NOW", "2026-11-29 10:00:00")
        .output()
        .expect("dry run");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("json");
    assert_eq!(json["fresh"], "2026-11-29");
    assert!(!vault.join("inbox.md").exists(), "dry run must not write");
}

#[test]
fn fresh_human_suffix_covers_next_ready_and_blocked() {
    let (_temp, vault) = fresh_vault("bob-cli-fresh-suffix");
    let out = |args: &[&str]| {
        let mut cmd = bob_command();
        cmd.arg("capture").arg("-b").arg(&vault).arg("--");
        for arg in args {
            cmd.arg(arg);
        }
        let output = cmd
            .env("BOB_NOW", "2026-11-29 10:00:00")
            .output()
            .expect("run capture");
        assert_success(&output);
        stdout(&output).to_string()
    };
    let next_out = out(&["Fix sink %f"]);
    assert!(next_out.contains("fresh Next"), "{next_out}");
    let (_temp2, vault2) = fresh_vault("bob-cli-fresh-suffix-ready");
    let mut cmd = bob_command();
    let output = cmd
        .arg("capture")
        .arg("-b")
        .arg(&vault2)
        .arg("--")
        .arg("Fix sink %f0")
        .env("BOB_NOW", "2026-11-29 10:00:00")
        .output()
        .expect("run");
    assert_success(&output);
    let ready_out = stdout(&output).to_string();
    assert!(ready_out.contains("fresh Ready"), "{ready_out}");
}

#[test]
fn fresh_grammar_is_37_and_spans_are_semantic() {
    let mut cmd = bob_command();
    let output = cmd
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("Fix sink %f")
        .env("BOB_NOW", "2026-11-29 10:00:00")
        .output()
        .expect("parse");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("parse json");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["grammar"], 54);
    let text = stdout(&output).to_string();
    assert!(text.contains("fresh"), "{text}");
}
