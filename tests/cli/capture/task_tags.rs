//! Grammar 49 task-tag directives (`%o` writes `#off`, `%a` writes
//! `#agent`) share one internal task-tag kind. These pin today's exact
//! bytes and copy on a frozen minute, so the shared path cannot drift from
//! the per-directive behavior it replaced.

use crate::support::*;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Output};

const NOW: &str = "2026-11-30 10:00:00";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    config: PathBuf,
}

fn fixture(name: &str) -> Fixture {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("2026 dir");
    fs::write(
        vault.join("2026").join("20261130.md"),
        "## Pomodoros\n- [ ] () — WORK\n",
    )
    .expect("day note");
    fs::write(vault.join("cash.md"), "# Tasks\n- [ ] #task Bench ^bench\n")
        .expect("cash note");
    let config = temp.path().join("config.yml");
    write_file(&config, "");
    Fixture {
        _temp: temp,
        vault,
        config,
    }
}

fn capture(fixture: &Fixture, draft: &str, dry_run: bool) -> Output {
    let mut command = bob_command();
    command.arg("capture").arg("-b").arg(&fixture.vault);
    if dry_run {
        command.arg("--dry-run");
    }
    command
        .args(["-f", "json", "--", draft])
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .env("HOSTNAME", "apollo")
        .env_remove("BOB_TEST_AGENT_NAME")
        .output()
        .expect("run capture")
}

fn json(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).expect("capture JSON")
}

/// The whole file a real capture of `draft` writes, plus its dry-run JSON.
fn written(draft: &str) -> (String, Value) {
    let fixture = fixture("bob-cli-task-tags-bytes");
    let dry = capture(&fixture, draft, true);
    assert_success(&dry);
    let output = capture(&fixture, draft, false);
    assert_success(&output);
    let target = json(&output)["relative_target"]
        .as_str()
        .expect("relative target")
        .to_string();
    let file = fs::read_to_string(fixture.vault.join(target)).expect("target");
    (file, json(&dry))
}

/// The dry-run refusal message for `draft`, minus the item prefix.
fn refusal(draft: &str) -> String {
    let fixture = fixture("bob-cli-task-tags-refuse");
    let output = capture(&fixture, draft, true);
    assert!(
        !output.status.success(),
        "{draft} should refuse:\n{}",
        format_output(&output)
    );
    let error = json(&output)["error"]
        .as_str()
        .expect("error message")
        .to_string();
    error
        .split_once(": ")
        .map_or(error.clone(), |(_, message)| message.to_string())
}

#[test]
fn task_tag_directives_keep_grammar_49_bytes() {
    let line = |tags: &str| {
        format!(
            "- [ ] #task Fix the build [created_at:: 2026-11-30T10:00] {tags} [created::2026-11-30]"
        )
    };
    // Grammar 49 writes `#off` before `#agent` whatever the typed order.
    for (draft, tags, text) in [
        ("Fix the build %o", "#off", "Fix the build #off"),
        ("Fix the build %a", "#agent", "Fix the build #agent"),
        (
            "Fix the build %o %a",
            "#off #agent",
            "Fix the build #off #agent",
        ),
        (
            "Fix the build %a %o",
            "#off #agent",
            "Fix the build #off #agent",
        ),
        (
            "%a Fix the build %o",
            "#off #agent",
            "Fix the build #off #agent",
        ),
    ] {
        let (file, dry) = written(draft);
        assert_eq!(file, format!("{}\n", line(tags)), "{draft}");
        assert_eq!(dry["task_line"], line(tags), "{draft}: {dry}");
        assert_eq!(dry["text"], text, "{draft}: {dry}");
    }
}

#[test]
fn task_tag_refusals_keep_grammar_49_copy() {
    for (draft, message) in [
        (
            // Existing-task refusals report `%o` before `%a`, whatever the
            // typed order.
            "@cash:bench %a %o",
            "`%o` tags a new task off-clock; this item edits an existing task — edit the task line to add #off",
        ),
        (
            "@cash:bench %a",
            "`%a` tags a new task #agent; this item edits an existing task — edit the task line to add #agent",
        ),
        (
            "@work#notes Note text %a",
            "`%a` tags a new task #agent; this item files a note bullet, not a task",
        ),
        (
            "@work\n- parent task\n  - child note %o",
            "`%o` tags the task its own line writes — put it on the task's line",
        ),
        (
            "Fix it %o %a %o",
            "a directive (%o) may appear on only one line of the capture; found a second one",
        ),
        (
            "Fix it %a %o %a",
            "a directive (%a) may appear on only one line of the capture; found a second one",
        ),
        (
            "Fix it #offclock %o",
            "`%o` writes `#off`, but this line already has `#offclock` — keep one",
        ),
        (
            "Fix it #on #off %o",
            "`%o` makes this task off-clock, but `#on` keeps it on the clock — keep one",
        ),
        (
            "Fix it #agent_research %o %a",
            "`%a` writes `#agent`, but this line already has `#agent_research` — keep one",
        ),
        (
            "Fix %ox",
            "`%ox` is invalid: `%o` takes no argument and writes `#off`",
        ),
        (
            "Fix %agent",
            "`%agent` is invalid: `%a` takes no argument and writes `#agent`",
        ),
    ] {
        assert_eq!(refusal(draft), message, "{draft}");
    }
}

#[test]
fn task_tag_directives_keep_grammar_49_wire() {
    let output = bob_command()
        .args(["capture-parse", "-f", "json", "--", "Fix it #on %a %o"])
        .env("BOB_NOW", NOW)
        .output()
        .expect("capture-parse");
    assert_success(&output);
    assert_eq!(
        json(&output),
        serde_json::json!({
            "ok": true,
            "schema_version": 1,
            "grammar": 49,
            "input": "Fix it #on %a %o",
            "body": "Fix it #on",
            "mode": "task",
            "route": null,
            "section": null,
            "block_id": null,
            "needs": [],
            "spans": [
                {"start": 11, "end": 13, "kind": "agent_request"},
                {"start": 14, "end": 16, "kind": "off_clock"},
            ],
            "diagnostics": [{
                "severity": "error",
                "code": "off_clock_conflict",
                "message": "`%o` makes this task off-clock, but `#on` keeps it on the clock — keep one",
                "range": [14, 16],
            }],
        })
    );
}
