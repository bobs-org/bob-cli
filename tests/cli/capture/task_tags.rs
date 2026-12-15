//! Grammar 50's `%o:<tag>` directive over the task-tag catalog. These pin
//! exact bytes on a frozen minute (byte parity with grammar 49's `%o` and
//! `%a`), the resolver's refusal for every token-table form on both the
//! editor and strict surfaces, and the `capture-parse` wire.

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

/// `capture-parse` JSON for `draft`.
fn parse(draft: &str) -> Value {
    let output = bob_command()
        .args(["capture-parse", "-f", "json", "--", draft])
        .env("BOB_NOW", NOW)
        .output()
        .expect("capture-parse");
    assert_success(&output);
    json(&output)
}

/// The dry-run refusal JSON for `draft`: `(code, message)` with the item
/// prefix trimmed.
fn strict(draft: &str) -> (Value, String) {
    let fixture = fixture("bob-cli-task-tags-strict");
    let output = capture(&fixture, draft, true);
    assert!(
        !output.status.success(),
        "{draft} should refuse:\n{}",
        format_output(&output)
    );
    let value = json(&output);
    (value["code"].clone(), {
        let error = value["error"].as_str().expect("error").to_string();
        error
            .split_once(": ")
            .map_or(error.clone(), |(_, message)| message.to_string())
    })
}

#[test]
fn task_tags_keep_grammar_49_bytes_and_write_in_typed_order() {
    let line = |tags: &str| {
        format!(
            "- [ ] #task Fix the build [created_at:: 2026-11-30T10:00] {tags} [created::2026-11-30]"
        )
    };
    // Grammar 49's frozen bytes: `%o` wrote `#off`, `%a` wrote `#agent`,
    // and `%o %a` wrote `#off #agent`. Grammar 50 writes typed order.
    for (draft, tags, text) in [
        ("Fix the build %o:off", "#off", "Fix the build #off"),
        ("Fix the build %o:agent", "#agent", "Fix the build #agent"),
        (
            "Fix the build %o:off %o:agent",
            "#off #agent",
            "Fix the build #off #agent",
        ),
        (
            "Fix the build %o:agent %o:off",
            "#agent #off",
            "Fix the build #agent #off",
        ),
        (
            "%o:agent Fix the build %o:off",
            "#agent #off",
            "Fix the build #agent #off",
        ),
        ("Fix the build %o:AGENT", "#agent", "Fix the build #agent"),
        ("Fix the build %o:hide", "#hide", "Fix the build #hide"),
        (
            "Fix the build %o:hide %o:on %o:agent_plan",
            "#hide #on #agent_plan",
            "Fix the build #hide #on #agent_plan",
        ),
    ] {
        let (file, dry) = written(draft);
        assert_eq!(file, format!("{}\n", line(tags)), "{draft}");
        assert_eq!(dry["task_line"], line(tags), "{draft}: {dry}");
        assert_eq!(dry["text"], text, "{draft}: {dry}");
    }
}

#[test]
fn incomplete_task_tags_need_a_tag_in_the_editor_and_refuse_strictly() {
    // Bare `%o`: a need, plus an info diagnostic with the transition fix.
    let value = parse("Fix it %o");
    assert_eq!(value["mode"], "incomplete", "{value}");
    assert_eq!(value["needs"], serde_json::json!(["task_tag"]));
    assert_eq!(
        value["spans"],
        serde_json::json!([{"start": 7, "end": 9, "kind": "task_tag_sigil"}])
    );
    assert_eq!(
        value["diagnostics"],
        serde_json::json!([{
            "severity": "info",
            "code": "incomplete_task_tag",
            "message": "`%o` needs a tag now — `%o:off` writes #off",
            "range": [7, 9],
            "rewrite": {
                "start": 7,
                "end": 9,
                "replacement": "%o:off",
                "label": "use %o:off",
            },
        }])
    );
    // `%o:` gets the need only.
    let value = parse("Fix it %o:");
    assert_eq!(value["needs"], serde_json::json!(["task_tag"]));
    assert_eq!(value["diagnostics"], serde_json::json!([]));
    assert_eq!(
        value["spans"],
        serde_json::json!([{"start": 7, "end": 10, "kind": "task_tag_sigil"}])
    );
    // Strict capture refuses both, naming `%o:off`.
    for token in ["%o", "%o:"] {
        let (code, message) = strict(&format!("Fix it {token}"));
        assert_eq!(code, "incomplete_task_tag", "{token}");
        assert_eq!(
            message,
            format!(
                "`{token}` needs a tag — write `%o:<tag>` (`%o:off` keeps a task off the clock)"
            )
        );
    }
}

#[test]
fn every_token_table_form_refuses_with_its_code_and_rewrite() {
    for (token, code, rewrite, message) in [
        (
            "%o;agent",
            "unknown_directive",
            Some("%o:agent"),
            "`%o;agent` is invalid: write `%o:agent`",
        ),
        (
            "%oagent",
            "unknown_directive",
            Some("%o:agent"),
            "`%oagent` is invalid: write `%o:agent`",
        ),
        (
            "%o:#agent",
            "unknown_directive",
            Some("%o:agent"),
            "`%o:#agent` is invalid: write `%o:agent`",
        ),
        (
            "%off",
            "unknown_directive",
            Some("%o:off"),
            "`%off` is not a capture directive — write `%o:off` to tag this task",
        ),
        (
            "%on",
            "unknown_directive",
            Some("%o:on"),
            "`%on` is not a capture directive — write `%o:on` to tag this task",
        ),
        (
            "%o:offclock",
            "tag_bob_owned",
            Some("%o:off"),
            "`%o:offclock` names a deprecated tag — `#offclock` is a deprecated spelling of `#off`; write `%o:off`",
        ),
        (
            "%o:agnet",
            "tag_not_configured",
            Some("%o:agent"),
            "`%o:agnet` is not a configured tag — did you mean `%o:agent`?",
        ),
        (
            "%o:ref",
            "tag_bob_owned",
            None,
            "`%o:ref` names a tag Bob owns — Bob writes `#ref` on reference tasks, so capture never writes it",
        ),
        (
            "%a",
            "retired_agent_marker",
            Some("%o:agent"),
            "`%a` is now `%o:agent` — write `%o:agent` to tag this task #agent",
        ),
        (
            "%agent_plan",
            "unknown_directive",
            Some("%o:agent_plan"),
            "`%agent_plan` is not a capture directive — write `%o:agent_plan` to tag this task",
        ),
        (
            "%hide",
            "unknown_directive",
            Some("%o:hide"),
            "`%hide` is not a capture directive — write `%o:hide` to tag this task",
        ),
        (
            "%apple",
            "unknown_directive",
            None,
            "`%apple` is not a capture directive; write `%c`, `%n`, `%t`, `%l`, `%s`, `%z`, `%p`, `%f`, `%o:<tag>`, or `\\%apple` to keep the text",
        ),
    ] {
        let draft = format!("Fix it {token}");
        let value = parse(&draft);
        let diagnostics = value["diagnostics"].as_array().expect("diags");
        assert_eq!(diagnostics.len(), 1, "{draft}: {value}");
        let diagnostic = &diagnostics[0];
        assert_eq!(diagnostic["severity"], "error", "{draft}");
        assert_eq!(diagnostic["code"], code, "{draft}");
        assert_eq!(diagnostic["message"], message, "{draft}");
        assert_eq!(
            diagnostic["range"],
            serde_json::json!([7, draft.len()]),
            "{draft}"
        );
        assert_eq!(
            diagnostic["rewrite"]["replacement"].as_str(),
            rewrite,
            "{draft}: {value}"
        );
        // Strict capture refuses with the same message.
        let (_, strict_message) = strict(&draft);
        assert_eq!(strict_message, message, "{draft}");
    }
    // `%s:3` keeps its own teaching refusal.
    let value = parse("Fix it %s:3");
    assert_eq!(value["diagnostics"][0]["rewrite"]["replacement"], "%s3");
}

#[test]
fn tag_conflicts_cover_directives_and_typed_line_tags() {
    for (draft, message) in [
        (
            "Fix it %o:off %o:on",
            "`%o:on` and `%o:off` are both clock tags — keep one",
        ),
        (
            "Fix it #on %o:off",
            "`%o:off` makes this task off-clock, but `#on` keeps it on the clock — keep one",
        ),
        (
            "Fix it %o:agent_plan %o:agent",
            "`%o:agent` and `%o:agent_plan` are both agent tags — keep one",
        ),
        (
            "Fix #agent_research it %o:agent",
            "`%o:agent` writes `#agent`, but this line already has the agent tag `#agent_research` — keep one",
        ),
    ] {
        let value = parse(draft);
        assert_eq!(value["diagnostics"][0]["code"], "tag_conflict", "{value}");
        assert_eq!(value["diagnostics"][0]["message"], message, "{draft}");
        let (code, strict_message) = strict(draft);
        assert_eq!(code, "tag_conflict", "{draft}");
        assert_eq!(strict_message, message, "{draft}");
    }
    for (draft, message) in [
        (
            "Fix it %o:hide %o:Hide",
            "a directive (%o:Hide) may appear on only one line of the capture; found a second one",
        ),
        (
            "Fix #hide it %o:hide",
            "`%o:hide` writes `#hide`, but this line already has `#hide` — keep one",
        ),
        (
            "Fix #offclock it %o:off",
            "`%o:off` writes `#off`, but this line already has `#offclock` — keep one",
        ),
    ] {
        let value = parse(draft);
        assert_eq!(
            value["diagnostics"][0]["code"], "duplicate_capture_marker",
            "{value}"
        );
        assert_eq!(value["diagnostics"][0]["message"], message, "{draft}");
        assert_eq!(strict(draft).1, message, "{draft}");
    }
}

#[test]
fn shape_refusals_report_the_first_typed_tag() {
    for (draft, message) in [
        (
            "@cash:bench %o:agent %o:off",
            "`%o:agent` tags a new task #agent; this item edits an existing task — edit the task line to add #agent",
        ),
        (
            "@cash:bench %o:off",
            "`%o:off` tags a new task off-clock; this item edits an existing task — edit the task line to add #off",
        ),
        (
            "@work#notes Note text %o:agent",
            "`%o:agent` tags a new task #agent; this item files a note bullet, not a task",
        ),
        (
            "@work\n- parent task\n  - child note %o:off",
            "`%o:off` tags the task its own line writes — put it on the task's line",
        ),
    ] {
        assert_eq!(refusal(draft), message, "{draft}");
    }
}

#[test]
fn capture_parse_pins_task_tag_spans_hue_and_tag() {
    assert_eq!(
        parse("Fix it %o:agent %o:OFF %o:on"),
        serde_json::json!({
            "ok": true,
            "schema_version": 1,
            "grammar": 50,
            "input": "Fix it %o:agent %o:OFF %o:on",
            "body": "Fix it",
            "mode": "task",
            "route": null,
            "section": null,
            "block_id": null,
            "needs": [],
            "spans": [
                {"start": 7, "end": 10, "kind": "task_tag_sigil"},
                {
                    "start": 10,
                    "end": 15,
                    "kind": "task_tag",
                    "hue": "violet",
                    "tag": "#agent",
                },
                {"start": 16, "end": 19, "kind": "task_tag_sigil"},
                {"start": 19, "end": 22, "kind": "task_tag", "tag": "#off"},
                {"start": 23, "end": 26, "kind": "task_tag_sigil"},
                {
                    "start": 26,
                    "end": 28,
                    "kind": "task_tag",
                    "hue": "green",
                    "tag": "#on",
                },
            ],
            "diagnostics": [{
                "severity": "error",
                "code": "tag_conflict",
                "message": "`%o:on` and `%o:off` are both clock tags — keep one",
                "range": [23, 28],
            }],
        })
    );
    // An unresolved name keeps its spans but carries no hue or tag.
    let value = parse("Fix it %o:nope");
    assert_eq!(
        value["spans"],
        serde_json::json!([
            {"start": 7, "end": 10, "kind": "task_tag_sigil"},
            {"start": 10, "end": 14, "kind": "task_tag"},
        ])
    );
}
