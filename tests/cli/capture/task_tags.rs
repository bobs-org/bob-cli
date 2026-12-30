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

fn capture_human(fixture: &Fixture, draft: &str, dry_run: bool) -> Output {
    let mut command = bob_command();
    command.arg("capture").arg("-b").arg(&fixture.vault);
    if dry_run {
        command.arg("--dry-run");
    }
    command
        .arg("--")
        .arg(draft)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .env("HOSTNAME", "apollo")
        .env("NO_COLOR", "1")
        .env_remove("BOB_TEST_AGENT_NAME")
        .output()
        .expect("run human capture")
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
            "Fix the build %o:hide %o:on %o:agent",
            "#hide #on #agent",
            "Fix the build #hide #on #agent",
        ),
    ] {
        // An agent's task is written only with a home and a name.
        let dry = if tags.contains("#agent") {
            dry(draft)
        } else {
            let (file, dry) = written(draft);
            assert_eq!(file, format!("{}\n", line(tags)), "{draft}");
            dry
        };
        assert_eq!(dry["task_line"], line(tags), "{draft}: {dry}");
        assert_eq!(dry["text"], text, "{draft}: {dry}");
    }
}

#[test]
fn existing_task_tag_edit_is_atomic_tag_only_and_needs_no_day_file() {
    let fixture = fixture("bob-cli-existing-task-tag-edit");
    let target = fixture.vault.join("cash.md");
    let original = concat!(
        "- [/] #task Migrate keymap [fresh:: 2026-12-16] ",
        "[created_at:: 2026-12-16T12:26] [created::2026-12-16] ",
        "[id:: bob__ctrl-shift-p-to-space] ^ctrl-shift-p-to-space\n"
    );
    fs::write(&target, original).expect("write existing target");
    let day = fixture.vault.join("2026/20261130.md");
    fs::remove_file(&day).expect("remove day file");
    let draft = "@cash+ctrl-shift-p-to-space %o:agent";

    let parsed = parse(draft);
    assert_eq!(parsed["mode"], "task_tag", "{parsed}");
    assert_eq!(
        parsed["spans"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|span| span["kind"].as_str())
            .filter(|kind| kind.starts_with("task_tag"))
            .collect::<Vec<_>>(),
        ["task_tag_sigil", "task_tag"]
    );

    let dry = capture(&fixture, draft, true);
    assert_success(&dry);
    let dry_json = json(&dry);
    assert_eq!(dry_json["kind"], "task_tag");
    assert_eq!(dry_json["block_id"], "ctrl-shift-p-to-space");
    assert_eq!(dry_json["previous_task_line"], original.trim_end());
    assert_eq!(
        dry_json["task_line"],
        concat!(
            "- [/] #task Migrate keymap [fresh:: 2026-12-16] ",
            "[created_at:: 2026-12-16T12:26] #agent ",
            "[created::2026-12-16] [id:: bob__ctrl-shift-p-to-space] ",
            "^ctrl-shift-p-to-space"
        )
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), original);
    assert!(!day.exists(), "tag edit must not create a day file");

    let committed = capture(&fixture, draft, false);
    assert_success(&committed);
    let committed_json = json(&committed);
    assert_eq!(committed_json["task_line"], dry_json["task_line"]);
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        format!("{}\n", dry_json["task_line"].as_str().unwrap())
    );
    assert!(!day.exists(), "tag edit must not create a day file");
    assert!(
        committed_json.get("toggle_direction").is_none(),
        "{committed_json}"
    );
    assert!(
        committed_json.get("block_link").is_none(),
        "{committed_json}"
    );
    assert!(!committed_json["task_blocks"].as_array().unwrap().is_empty());

    // A repeated submission is an honest no-op and keeps the same task line.
    let repeated = capture(&fixture, draft, false);
    assert_success(&repeated);
    let repeated_json = json(&repeated);
    assert_eq!(repeated_json["placement"], "unchanged");
    assert_eq!(repeated_json["task_line"], committed_json["task_line"]);

    let human = capture_human(&fixture, draft, true);
    assert_success(&human);
    let human = stdout(&human);
    assert!(human.contains("already tagged"), "{human}");
    assert!(human.contains("#agent"), "{human}");
    assert!(!human.contains("Ensure Next"), "{human}");
    assert!(!human.contains("Pomodoro"), "{human}");

    let hide = capture(&fixture, "@cash+ctrl-shift-p-to-space %o:hide", true);
    assert_success(&hide);
    assert!(json(&hide)["warnings"].as_array().unwrap().iter().any(
        |warning| warning.as_str().is_some_and(|text| {
            text.contains("#hide") && text.contains("skips daily lane review")
        })
    ));
}

#[test]
fn existing_task_tag_accepts_reversed_order_and_trailing_space_on_ready() {
    let fixture = fixture("bob-cli-existing-task-tag-ready-reversed");
    let target = fixture.vault.join("cash.md");
    let original = "- [ ] #task Ready task ^ready\n";
    fs::write(&target, original).expect("write Ready target");
    let day = fixture.vault.join("2026/20261130.md");
    fs::remove_file(&day).expect("remove day file");
    let draft = "%o:agent @cash+ready  \t";

    let parsed = parse(draft);
    assert_eq!(parsed["mode"], "task_tag", "{parsed}");
    let dry = capture(&fixture, draft, true);
    assert_success(&dry);
    let dry_json = json(&dry);
    assert_eq!(dry_json["kind"], "task_tag");
    assert_eq!(
        dry_json["task_line"],
        "- [ ] #task Ready task #agent ^ready"
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), original);

    let committed = capture(&fixture, draft, false);
    assert_success(&committed);
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "- [ ] #task Ready task #agent ^ready\n"
    );
    assert!(!day.exists());
}

#[test]
fn existing_task_tag_writer_preserves_crlf() {
    let fixture = fixture("bob-cli-existing-task-tag-crlf");
    let target = fixture.vault.join("cash.md");
    fs::write(&target, b"- [ ] #task Ready task ^ready\r\n")
        .expect("write CRLF target");
    let dry = capture(&fixture, "@cash+ready %o:agent", true);
    assert_success(&dry);
    assert_eq!(
        json(&dry)["task_line"],
        "- [*] #task Ready task [fresh:: 2026-11-30] #agent ^ready"
    );
    let committed = capture(&fixture, "@cash+ready %o:agent", false);
    assert_success(&committed);
    assert_eq!(
        fs::read(&target).unwrap(),
        b"- [*] #task Ready task [fresh:: 2026-11-30] #agent ^ready\r\n"
    );
}

#[test]
fn existing_task_tag_refuses_project_owned_hide() {
    let fixture = fixture("bob-cli-existing-task-tag-project-hide");
    let target = fixture.vault.join("project.md");
    fs::write(
        &target,
        concat!(
            "---\n",
            "type: [[project]]\n",
            "status: wip\n",
            "---\n",
            "- [ ] #task #prj Project outcome [id:: project__prj] ^prj\n",
        ),
    )
    .expect("write project note");

    let output = capture(&fixture, "@project+prj %o:hide", true);
    assert!(!output.status.success(), "{}", format_output(&output));
    let value = json(&output);
    assert_eq!(value["code"], "tag_owned_by_project_sync", "{value}");
    assert!(value["error"].as_str().unwrap().contains("owns `#hide`"));
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        concat!(
            "---\n",
            "type: [[project]]\n",
            "status: wip\n",
            "---\n",
            "- [ ] #task #prj Project outcome [id:: project__prj] ^prj\n",
        )
    );
}

#[test]
fn existing_task_tag_edit_refuses_group_replacement_and_closed_tasks() {
    let fixture = fixture("bob-cli-existing-task-tag-conflicts");
    let target = fixture.vault.join("cash.md");
    fs::write(&target, "- [ ] #task Existing #agent ^bench\n")
        .expect("write open target");
    let retired = capture(&fixture, "@cash+bench %o:agent_plan", true);
    assert!(!retired.status.success(), "{}", format_output(&retired));
    let retired_json = json(&retired);
    assert_eq!(retired_json["code"], "retired_agent_tag");
    assert!(retired_json["error"]
        .as_str()
        .unwrap()
        .contains("%o:agent %sase: #plan"));
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "- [ ] #task Existing #agent ^bench\n"
    );

    fs::write(&target, "- [x] #task Closed ^bench\n")
        .expect("write closed target");
    let output = capture(&fixture, "@cash+bench %o:hide", true);
    assert!(!output.status.success(), "{}", format_output(&output));
    let value = json(&output);
    assert_eq!(value["code"], "task_tag_closed");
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
            "%agent",
            "unknown_directive",
            Some("%o:agent"),
            "`%agent` is not a capture directive — write `%o:agent` to tag this task",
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
            "`%o:agent` tags a new task #agent; this item edits an existing task — press `g` on its Task Card (or edit the line) to add #agent",
        ),
        (
            "@cash:bench %o:off",
            "`%o:off` tags a new task off-clock; this item edits an existing task — press `g` on its Task Card (or edit the line) to add #off",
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
            "grammar": 66,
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
            "spelling": {"words": [[0, 3], [4, 6]]},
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

/// The successful dry-run JSON for `draft`.
fn dry(draft: &str) -> Value {
    let fixture = fixture("bob-cli-task-tags-dry");
    let output = capture(&fixture, draft, true);
    assert_success(&output);
    json(&output)
}

/// Every file under `root` with its bytes, for before/after compares.
fn vault_files(root: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read vault dir") {
            let path = entry.expect("vault entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let bytes = fs::read(&path).expect("vault file");
                files.push((path, bytes));
            }
        }
    }
    files.sort();
    files
}

#[test]
fn retired_agent_tags_refuse_without_rewriting_or_writing_any_capture() {
    for (draft, message) in [
        (
            "Plan the move %o:agent_plan",
            "`#agent_plan` is retired — write `%o:agent %sase: #plan`",
        ),
        (
            "Research the issue %o:agent_research",
            "`#agent_research` is retired — write `%o:agent %sase: #research_swarm`",
        ),
        (
            "Plan the move #agent_plan",
            "`#agent_plan` is retired — write `%o:agent %sase: #plan`",
        ),
        (
            "Research the issue #agent_research",
            "`#agent_research` is retired — write `%o:agent %sase: #research_swarm`",
        ),
    ] {
        let parsed = parse(draft);
        assert_eq!(parsed["diagnostics"][0]["code"], "retired_agent_tag", "{draft}: {parsed}");
        assert_eq!(parsed["diagnostics"][0]["message"], message, "{draft}: {parsed}");
        let (code, strict_message) = strict(draft);
        assert_eq!(code, "retired_agent_tag", "{draft}");
        assert_eq!(strict_message, message, "{draft}");

        let capture_fixture = fixture("bob-cli-retired-agent-capture");
        let before = vault_files(&capture_fixture.vault);
        for dry_run in [true, false] {
            let output = capture(&capture_fixture, draft, dry_run);
            assert!(!output.status.success(), "{draft}: {}", format_output(&output));
            let value = json(&output);
            assert_eq!(value["code"], "retired_agent_tag", "{draft}: {value}");
            assert!(
                value["error"].as_str().unwrap().ends_with(message),
                "{draft}: {value}"
            );
            assert_eq!(vault_files(&capture_fixture.vault), before, "{draft}: dry_run={dry_run}");
        }
    }

    let existing_fixture = fixture("bob-cli-retired-agent-existing");
    let target = existing_fixture.vault.join("cash.md");
    let original = "- [ ] #task Existing #agent_plan ^bench\n";
    fs::write(&target, original).expect("write existing task");
    for draft in [
        "@cash+bench %o:agent_plan",
        "@cash+bench #agent_research",
        "@cash+bench %o:agent",
    ] {
        let output = capture(&existing_fixture, draft, false);
        assert!(!output.status.success(), "{draft}");
        assert_eq!(json(&output)["code"], "retired_agent_tag", "{draft}");
        assert_eq!(fs::read_to_string(&target).unwrap(), original, "{draft}");
    }

    let batch = fixture("bob-cli-retired-agent-batch");
    let before = vault_files(&batch.vault);
    let output =
        capture(&batch, "Safe task %o:agent\n\nPlan task #agent_plan", false);
    assert!(!output.status.success(), "{}", format_output(&output));
    assert_eq!(json(&output)["code"], "retired_agent_tag");
    assert_eq!(
        vault_files(&batch.vault),
        before,
        "batch writes were not atomic"
    );

    // Protected prose and opaque recipe payloads keep their authored bytes.
    let prose = fixture("bob-cli-retired-agent-prose");
    assert_success(&capture(&prose, "Discuss `#agent_plan`", false));
    let recipe = fixture("bob-cli-retired-agent-recipe");
    assert_success(&capture(
        &recipe,
        "Keep a recipe %sase: #agent_research",
        false,
    ));
}

/// Splice a `capture-parse` rewrite into `draft`.
fn apply_rewrite(draft: &str, rewrite: &Value) -> String {
    let start = rewrite["start"].as_u64().expect("rewrite start") as usize;
    let end = rewrite["end"].as_u64().expect("rewrite end") as usize;
    let replacement = rewrite["replacement"].as_str().expect("replacement");
    format!("{}{replacement}{}", &draft[..start], &draft[end..])
}

/// `capture-parse` payload for `Fix it <token>`, one row per token-table
/// form: mode, needs, spans (with `hue`/`tag`), and every diagnostic with
/// its rewrite. Strict capture agrees: complete rows write their tag,
/// incomplete rows refuse `incomplete_task_tag`, and every editor error is
/// the strict refusal's message.
#[test]
fn capture_parse_snapshots_every_token_table_row() {
    use serde_json::json;
    let sigil =
        |end: usize| json!({"start": 7, "end": end, "kind": "task_tag_sigil"});
    let name =
        |end: usize| json!({"start": 10, "end": end, "kind": "task_tag"});
    let directive =
        |end: usize| json!({"start": 7, "end": end, "kind": "directive"});
    let error =
        |code: &str, message: &str, end: usize, rewrite: Option<&str>| {
            let mut diagnostic = json!({
                "severity": "error",
                "code": code,
                "message": message,
                "range": [7, end],
            });
            if let Some(replacement) = rewrite {
                diagnostic["rewrite"] = json!({
                    "start": 7,
                    "end": end,
                    "replacement": replacement,
                    "label": format!("use {replacement}"),
                });
            }
            diagnostic
        };
    let unknown = |token: &str| {
        format!(
            "`{token}` is not a capture directive; write `%c`, `%n`, `%t`, `%l`, `%s`, `%z`, `%p`, `%f`, `%o:<tag>`, or `\\{token}` to keep the text"
        )
    };
    let listed = "#agent, #off, #on, #hide";
    let rows: Vec<(&str, &str, Value, Value)> = vec![
        // Complete names: canonical tag, plus the hue when the tag has one.
        ("%o:off", "task", json!([sigil(10), {"start": 10, "end": 13, "kind": "task_tag", "tag": "#off"}]), json!([])),
        ("%o:AGENT", "task", json!([sigil(10), {"start": 10, "end": 15, "kind": "task_tag", "hue": "violet", "tag": "#agent"}]), json!([])),
        ("%o:on", "task", json!([sigil(10), {"start": 10, "end": 12, "kind": "task_tag", "hue": "green", "tag": "#on"}]), json!([])),
        ("%o:hide", "task", json!([sigil(10), {"start": 10, "end": 14, "kind": "task_tag", "tag": "#hide"}]), json!([])),
        // Incomplete: a need; bare `%o` adds the `%o:off` transition fix.
        ("%o", "incomplete", json!([sigil(9)]), json!([{
            "severity": "info",
            "code": "incomplete_task_tag",
            "message": "`%o` needs a tag now — `%o:off` writes #off",
            "range": [7, 9],
            "rewrite": {"start": 7, "end": 9, "replacement": "%o:off", "label": "use %o:off"},
        }])),
        ("%o:", "incomplete", json!([sigil(10)]), json!([])),
        // Malformed spellings keep a sigil span and teach `%o:<tag>`.
        ("%o;agent", "task", json!([sigil(15)]), json!([error("unknown_directive", "`%o;agent` is invalid: write `%o:agent`", 15, Some("%o:agent"))])),
        ("%o;", "task", json!([sigil(10)]), json!([error("unknown_directive", "`%o;` is invalid: write `%o:`", 10, Some("%o:"))])),
        ("%oagent", "task", json!([sigil(14)]), json!([error("unknown_directive", "`%oagent` is invalid: write `%o:agent`", 14, Some("%o:agent"))])),
        ("%o1", "task", json!([sigil(10)]), json!([error("unknown_directive", "`%o1` is invalid: write `%o:<tag>`", 10, None)])),
        ("%o:#agent", "task", json!([sigil(16)]), json!([error("unknown_directive", "`%o:#agent` is invalid: write `%o:agent`", 16, Some("%o:agent"))])),
        ("%o:#nope", "task", json!([sigil(15)]), json!([error("unknown_directive", "`%o:#nope` is invalid: write the tag without `#` (`%o:<tag>`)", 15, None)])),
        ("%off", "task", json!([sigil(11)]), json!([error("unknown_directive", "`%off` is not a capture directive — write `%o:off` to tag this task", 11, Some("%o:off"))])),
        ("%on", "task", json!([sigil(10)]), json!([error("unknown_directive", "`%on` is not a capture directive — write `%o:on` to tag this task", 10, Some("%o:on"))])),
        // Catalog misses: deprecated clock spellings and Bob-owned tags.
        ("%o:offclock", "task", json!([sigil(10), name(18)]), json!([error("tag_bob_owned", "`%o:offclock` names a deprecated tag — `#offclock` is a deprecated spelling of `#off`; write `%o:off`", 18, Some("%o:off"))])),
        ("%o:off-clock", "task", json!([sigil(10), name(19)]), json!([error("tag_bob_owned", "`%o:off-clock` names a deprecated tag — `#off-clock` is a deprecated spelling of `#off`; write `%o:off`", 19, Some("%o:off"))])),
        ("%o:untracked", "task", json!([sigil(10), name(19)]), json!([error("tag_bob_owned", "`%o:untracked` names a deprecated tag — `#untracked` is a deprecated spelling of `#off`; write `%o:off`", 19, Some("%o:off"))])),
        ("%o:ref", "task", json!([sigil(10), name(13)]), json!([error("tag_bob_owned", "`%o:ref` names a tag Bob owns — Bob writes `#ref` on reference tasks, so capture never writes it", 13, None)])),
        ("%o:task", "task", json!([sigil(10), name(14)]), json!([error("tag_bob_owned", "`%o:task` names a tag Bob owns — capture writes `#task` on every task, so capture never writes it", 14, None)])),
        ("%o:agnet", "task", json!([sigil(10), name(15)]), json!([error("tag_not_configured", "`%o:agnet` is not a configured tag — did you mean `%o:agent`?", 15, Some("%o:agent"))])),
        ("%o:nope", "task", json!([sigil(10), name(14)]), json!([error("tag_not_configured", &format!("`%o:nope` is not a configured tag — the tags are {listed}"), 14, None)])),
        // Retired and unclaimed `%<word>` spellings.
        ("%a", "task", json!([directive(9)]), json!([error("retired_agent_marker", "`%a` is now `%o:agent` — write `%o:agent` to tag this task #agent", 9, Some("%o:agent"))])),
        ("%agent", "task", json!([directive(13)]), json!([error("unknown_directive", "`%agent` is not a capture directive — write `%o:agent` to tag this task", 13, Some("%o:agent"))])),
        ("%hide", "task", json!([directive(12)]), json!([error("unknown_directive", "`%hide` is not a capture directive — write `%o:hide` to tag this task", 12, Some("%o:hide"))])),
        ("%apple", "task", json!([directive(13)]), json!([error("unknown_directive", &unknown("%apple"), 13, None)])),
        ("%A", "task", json!([directive(9)]), json!([error("unknown_directive", &unknown("%A"), 9, None)])),
    ];
    for (token, mode, spans, diagnostics) in rows {
        let draft = format!("Fix it {token}");
        let value = parse(&draft);
        assert_eq!(value["grammar"], 66, "{draft}");
        assert_eq!(value["body"], "Fix it", "{draft}");
        assert_eq!(value["mode"], mode, "{draft}: {value}");
        assert_eq!(value["spans"], spans, "{draft}: {value}");
        assert_eq!(value["diagnostics"], diagnostics, "{draft}: {value}");
        let incomplete = mode == "incomplete";
        assert_eq!(
            value["needs"],
            if incomplete {
                json!(["task_tag"])
            } else {
                json!([])
            },
            "{draft}"
        );
        let editor_error = diagnostics
            .as_array()
            .and_then(|all| all.iter().find(|d| d["severity"] == "error"));
        match editor_error {
            Some(diagnostic) => {
                let (code, message) = strict(&draft);
                assert_eq!(message, diagnostic["message"], "{draft}");
                if diagnostic["code"] != "unknown_directive" {
                    assert_eq!(code, diagnostic["code"], "{draft}");
                }
            }
            None if incomplete => {
                assert_eq!(strict(&draft).0, "incomplete_task_tag", "{draft}");
            }
            None => {
                let tag = spans[1]["tag"].as_str().expect("resolved tag");
                assert_eq!(
                    dry(&draft)["text"],
                    format!("Fix it {tag}"),
                    "{draft}"
                );
            }
        }
    }
}

/// Span offsets are UTF-8 bytes, so a multibyte title shifts them by its
/// byte width; the guard's range and rewrite count the same way.
#[test]
fn task_tag_offsets_count_utf8_bytes_after_multibyte_titles() {
    // `🎉` is four bytes: the sigil starts at 4 + len(" Ship it ") = 13.
    let value = parse("🎉 Ship it %o:agent");
    assert_eq!(
        value["spans"],
        serde_json::json!([
            {"start": 13, "end": 16, "kind": "task_tag_sigil"},
            {"start": 16, "end": 21, "kind": "task_tag", "hue": "violet", "tag": "#agent"},
        ])
    );
    assert_eq!(dry("🎉 Ship it %o:agent")["text"], "🎉 Ship it #agent");
    // `é` is two bytes.
    let value = parse("Café run %o:off");
    assert_eq!(
        value["spans"],
        serde_json::json!([
            {"start": 10, "end": 13, "kind": "task_tag_sigil"},
            {"start": 13, "end": 16, "kind": "task_tag", "tag": "#off"},
        ])
    );
    let draft = "🎉 Party %o:agent #off";
    let value = parse(draft);
    let diagnostic = &value["diagnostics"][0];
    assert_eq!(diagnostic["code"], "misplaced_task_tag", "{value}");
    assert_eq!(diagnostic["range"], serde_json::json!([11, 19]));
    assert_eq!(&draft[11..19], "%o:agent");
    assert_eq!(
        apply_rewrite(draft, &diagnostic["rewrite"]),
        "🎉 Party #off %o:agent"
    );
}

/// CRLF line endings stay out of spans and written lines, and each line's
/// tags stay on that line's task.
#[test]
fn crlf_items_keep_task_tags_on_their_own_lines() {
    let value = parse("Fix it %o:agent\r\n");
    assert_eq!(
        value["spans"],
        serde_json::json!([
            {"start": 7, "end": 10, "kind": "task_tag_sigil"},
            {"start": 10, "end": 15, "kind": "task_tag", "hue": "violet", "tag": "#agent"},
        ])
    );
    let line = |text: &str, tags: &str| {
        format!(
            "- [ ] #task {text} [created_at:: 2026-11-30T10:00] {tags} [created::2026-11-30]"
        )
    };
    let (file, _) = written("Fix it %o:off\r\n");
    assert_eq!(file, format!("{}\n", line("Fix it", "#off")));
    assert_eq!(
        dry("Fix it %o:agent\r\n")["task_line"],
        line("Fix it", "#agent")
    );
    // List bullets: each bullet's own tags.
    let value = dry("@work\r\n- first %o:off\r\n- second %o:agent %o:hide");
    let captures = value["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2, "{value}");
    assert_eq!(captures[0]["task_line"], line("first", "#off"));
    assert_eq!(captures[1]["task_line"], line("second", "#agent #hide"));
    // Blank-line-separated items.
    let value = dry("Fix one %o:off\r\n\r\nFix two %o:agent");
    let captures = value["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2, "{value}");
    assert_eq!(captures[0]["text"], "Fix one #off");
    assert_eq!(captures[1]["text"], "Fix two #agent");
    // The guard reads CRLF lines too.
    assert_eq!(
        parse("Review %o:agent #off\r\n")["diagnostics"][0]["rewrite"]["end"],
        20
    );
}

/// Escaped, mid-line, glued, and code-span `%o:` forms are task text:
/// no task-tag spans, no diagnostics, and no tag written.
#[test]
fn escaped_mid_line_and_code_span_task_tags_stay_literal() {
    for (draft, text) in [
        ("Fix \\%o:agent", "Fix %o:agent"),
        ("Fix it 50%o:x", "Fix it 50%o:x"),
        ("Fix `%o:agent`", "Fix `%o:agent`"),
        ("Fix %o:agent now", "Fix %o:agent now"),
        ("Fix %o:off the dog", "Fix %o:off the dog"),
    ] {
        let value = parse(draft);
        assert_eq!(value["diagnostics"], serde_json::json!([]), "{draft}");
        let spans = value["spans"].as_array().expect("spans");
        assert!(
            !spans.iter().any(|span| span["kind"]
                .as_str()
                .is_some_and(|kind| kind.starts_with("task_tag"))),
            "{draft}: {value}"
        );
        assert_eq!(dry(draft)["text"], text, "{draft}");
    }
}

/// One refused `%o:<tag>` template row leaves every row unwritten.
#[test]
fn a_refused_template_row_leaves_the_whole_batch_unwritten() {
    for (row, code, message) in [
        (
            "\"Fix the door %o:nope\"",
            "tag_not_configured",
            "template row 2 (line 4): `%o:nope` is not a configured tag — the tags are #agent, #off, #on, #hide",
        ),
        (
            "\"Fix the door %o:on #off\"",
            "misplaced_task_tag",
            "template row 2 (line 4): `%o:on` stays task text because `#off` follows it — put the tag directive last",
        ),
        (
            "\"Fix the door #on %o:off\"",
            "tag_conflict",
            "template row 2 (line 4): `%o:off` makes this task off-clock, but `#on` keeps it on the clock — keep one",
        ),
    ] {
        let draft = format!("{{0}} %t\n\n\"Fix the sink %o:off\"\n{row}");
        let fixture = fixture("bob-cli-task-tags-template");
        let before = vault_files(&fixture.vault);
        for dry_run in [true, false] {
            let output = capture(&fixture, &draft, dry_run);
            assert!(!output.status.success(), "{draft}: {}", format_output(&output));
            let value = json(&output);
            assert_eq!(value["code"], code, "{draft}: {value}");
            assert_eq!(value["error"], message, "{draft}");
        }
        assert_eq!(vault_files(&fixture.vault), before, "{draft} wrote");
    }
    // Control: both rows pass and each writes its own tags.
    let value =
        dry("{0} %t\n\n\"Fix the sink %o:off\"\n\"Fix the door %o:agent\"");
    let captures = value["captures"].as_array().expect("captures");
    assert_eq!(captures[0]["text"], "Fix the sink #off");
    assert_eq!(captures[1]["text"], "Fix the door #agent");
}

/// Every `%o:<tag>` against every kind of tag already typed on its line:
/// a repeat is `duplicate_capture_marker`, a same-group tag is
/// `tag_conflict`, and code spans, Markdown links, longer names, and other
/// groups never count. Editor and strict agree.
#[test]
fn conflict_matrix_against_typed_line_tags() {
    for (draft, code) in [
        // Clock group, including the deprecated `#off` spellings and case.
        ("Fix #off it %o:off", Some("duplicate_capture_marker")),
        ("Fix #OFF it %o:off", Some("duplicate_capture_marker")),
        ("Fix #on it %o:on", Some("duplicate_capture_marker")),
        ("Fix #on it %o:off", Some("tag_conflict")),
        ("Fix #off it %o:on", Some("tag_conflict")),
        ("Fix #offclock it %o:off", Some("duplicate_capture_marker")),
        ("Fix #off-clock it %o:off", Some("duplicate_capture_marker")),
        ("Fix #untracked it %o:off", Some("duplicate_capture_marker")),
        ("Fix #untracked it %o:on", Some("tag_conflict")),
        // Agent group.
        ("Fix #agent it %o:agent", Some("duplicate_capture_marker")),
        ("Fix #agent. it %o:agent", Some("duplicate_capture_marker")),
        // Ungrouped `#hide`: only an exact repeat.
        ("Fix #hide it %o:hide", Some("duplicate_capture_marker")),
        ("Fix #Hide it %o:hide", Some("duplicate_capture_marker")),
        // Other groups compose.
        ("Fix #agent it %o:off", None),
        ("Fix #off it %o:agent", None),
        ("Fix #hide it %o:on", None),
        ("Fix #on it %o:hide", None),
        // Code spans, links, and longer names are not the tag.
        ("Fix `#off` it %o:off", None),
        ("Fix [#off](https://example.com) it %o:off", None),
        ("Fix [[#off]] it %o:on", None),
        ("Fix #offline it %o:off", None),
        ("Fix #agents it %o:agent", None),
        ("Fix #hidden it %o:hide", None),
        ("Fix #hide/x it %o:hide", None),
    ] {
        let value = parse(draft);
        let first_error = value["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .find(|diagnostic| diagnostic["severity"] == "error")
            .cloned();
        match code {
            Some(code) => {
                let diagnostic =
                    first_error.unwrap_or_else(|| panic!("{draft}: {value}"));
                assert_eq!(diagnostic["code"], code, "{draft}: {value}");
                let (strict_code, message) = strict(draft);
                assert_eq!(strict_code, code, "{draft}");
                assert_eq!(message, diagnostic["message"], "{draft}");
            }
            None => {
                assert_eq!(first_error, None, "{draft}: {value}");
                let body = value["body"].as_str().expect("body");
                let tag = value["spans"]
                    .as_array()
                    .expect("spans")
                    .iter()
                    .find_map(|span| span["tag"].as_str())
                    .expect("resolved tag");
                assert_eq!(
                    dry(draft)["text"],
                    format!("{body} {tag}"),
                    "{draft}"
                );
            }
        }
    }
}

/// Notes and a tag for one existing task share an item: the tag lands on the
/// task, the notes are filed, and both reports say so.
#[test]
fn a_tag_beside_notes_lands_on_the_existing_task() {
    let fixture = fixture("bob-cli-task-tags-beside-notes");
    let draft = "@cash+bench %o:agent\n- See the epic bead for context.\n- Think hard about #agent runs.";
    let parsed = parse(draft);
    assert_eq!(parsed["mode"], "sub_bullet", "{parsed}");
    assert_eq!(parsed["diagnostics"], serde_json::json!([]), "{parsed}");
    let before = vault_files(&fixture.vault);
    let dry = capture(&fixture, draft, true);
    assert_success(&dry);
    let dry = json(&dry);
    assert_eq!(dry["kind"], "sub_bullet", "{dry}");
    assert_eq!(
        dry["task_edit"],
        serde_json::json!({
            "summary": "would add #agent to `@cash+bench`",
            "added_tags": ["#agent"],
        })
    );
    assert_eq!(vault_files(&fixture.vault), before);

    let output = capture_human(&fixture, draft, false);
    assert_success(&output);
    let human = stdout(&output);
    let edited = human
        .lines()
        .position(|line| line == "  added #agent to `@cash+bench`");
    let noted = human
        .lines()
        .position(|line| line.ends_with("Think hard about #agent runs."));
    assert!(edited.is_some() && noted < edited, "{human}");
    assert_eq!(
        fs::read_to_string(fixture.vault.join("cash.md")).expect("cash"),
        concat!(
            "# Tasks\n",
            "- [*] #task Bench [fresh:: 2026-11-30] #agent ^bench\n",
            "\t- *2026-11-30 10:00* — See the epic bead for context.\n",
            "\t- *2026-11-30 10:00* — Think hard about #agent runs.\n",
        )
    );
}

/// `%o:<tag>` only tags the task its own line writes or names with
/// `@route+id`: links and child lines refuse, naming the typed tag.
#[test]
fn existing_task_and_child_line_refusals_name_the_typed_tag() {
    for (draft, message) in [
        (
            "^cash:bench %o:agent",
            "`%o:agent` tags a new task #agent; this item edits an existing task — press `g` on its Task Card (or edit the line) to add #agent",
        ),
        (
            "@cash:bench %o:hide",
            "`%o:hide` tags a new task #hide; this item edits an existing task — press `g` on its Task Card (or edit the line) to add #hide",
        ),
        (
            "@cash+bench! %o:agent",
            "`%o:<tag>` on `@route+id` shares its item only with a SASE edit and notes for that task (a drawer, `#type`, or `&`/`*`/`~` link needs those notes) — put anything else in a separate capture item",
        ),
    ] {
        assert_eq!(refusal(draft), message, "{draft}");
    }
    for (draft, token, range) in [
        ("Fix it\n- child %o:off", "%o:off", [15, 21]),
        ("Fix it %o:agent\n- child %o:hide", "%o:hide", [24, 31]),
        (
            "@work\n- parent task\n  - child note %o:agent",
            "%o:agent",
            [35, 43],
        ),
    ] {
        let message = format!(
            "`{token}` tags the task its own line writes — put it on the task's line"
        );
        let value = parse(draft);
        let diagnostic = value["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .find(|diagnostic| diagnostic["message"] == message.as_str())
            .unwrap_or_else(|| panic!("{draft}: {value}"));
        assert_eq!(diagnostic["range"], serde_json::json!(range), "{draft}");
        assert_eq!(&draft[range[0]..range[1]], token);
        assert_eq!(refusal(draft), message, "{draft}");
    }
}

/// The mixed-order guard: a `%o:` token that stays task text only because
/// raw reserved tags follow it refuses `misplaced_task_tag` on every
/// surface, and its rewrite moves the directive past them.
#[test]
fn mixed_order_guard_moves_the_tag_directive_last() {
    let message = "`%o:agent` stays task text because `#off` follows it — put the tag directive last";
    assert_eq!(
        parse("Review %o:agent #off"),
        serde_json::json!({
            "ok": true,
            "schema_version": 1,
            "grammar": 66,
            "input": "Review %o:agent #off",
            "body": "Review %o:agent #off",
            "mode": "task",
            "route": null,
            "section": null,
            "block_id": null,
            "needs": [],
            "spans": [],
            "diagnostics": [{
                "severity": "error",
                "code": "misplaced_task_tag",
                "message": message,
                "range": [7, 15],
                "rewrite": {
                    "start": 7,
                    "end": 20,
                    "replacement": "#off %o:agent",
                    "label": "put %o:agent last",
                },
            }],
            "spelling": {"words": [[0, 6], [17, 20]]},
        })
    );
    // Dry run and commit refuse alike, with the token's span, and write
    // nothing.
    let guarded = fixture("bob-cli-task-tags-guard");
    let before = vault_files(&guarded.vault);
    for dry_run in [true, false] {
        let output = capture(&guarded, "Review %o:agent #off", dry_run);
        assert!(!output.status.success(), "{}", format_output(&output));
        let value = json(&output);
        assert_eq!(value["code"], "misplaced_task_tag", "{value}");
        assert_eq!(
            value["error"],
            format!("capture item 1 starting on line 1: {message}")
        );
        assert_eq!(value["span"], serde_json::json!({"start": 7, "end": 15}));
    }
    assert_eq!(vault_files(&guarded.vault), before);

    // Each rewrite yields a draft whose tag directives sit at the edge.
    for (draft, ranges, fixed, text) in [
        (
            "Review %o:agent #off",
            vec![[7, 15]],
            "Review #off %o:agent",
            "Review #off #agent",
        ),
        (
            "Review %o:agent #off @work",
            vec![[7, 15]],
            "Review #off %o:agent @work",
            "Review #off #agent",
        ),
        (
            "Review %o:hide #on.",
            vec![[7, 14]],
            "Review #on. %o:hide",
            "Review #on. #hide",
        ),
        (
            "Review %o:on #off-clock",
            vec![[7, 12]],
            "Review #off-clock %o:on",
            "",
        ),
        // Two misplaced tokens share one rewrite that keeps typed order.
        (
            "Review %o:agent  %o:hide   #on",
            vec![[7, 15], [17, 24]],
            "Review #on %o:agent %o:hide",
            "Review #on #agent #hide",
        ),
        // An edge directive after the reserved tags stays put.
        (
            "Review %o:agent #off %o:hide",
            vec![[7, 15]],
            "Review #off %o:agent %o:hide",
            "Review #off #agent #hide",
        ),
        // A task-type marker in the run is crossed and kept.
        (
            "Review %o:agent #bug #off",
            vec![[7, 15]],
            "Review #bug #off %o:agent",
            "",
        ),
        // Child lines too; the fixed line then gets the child-line refusal.
        (
            "Fix it\n- child %o:off #agent",
            vec![[15, 21]],
            "Fix it\n- child #agent %o:off",
            "",
        ),
    ] {
        let value = parse(draft);
        let guard = value["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|diagnostic| diagnostic["code"] == "misplaced_task_tag")
            .collect::<Vec<_>>();
        assert_eq!(
            guard.iter().map(|d| d["range"].clone()).collect::<Vec<_>>(),
            ranges
                .iter()
                .map(|range| serde_json::json!(range))
                .collect::<Vec<_>>(),
            "{draft}: {value}"
        );
        assert!(
            guard.iter().all(|d| d["rewrite"] == guard[0]["rewrite"]),
            "{draft}: {value}"
        );
        assert_eq!(
            apply_rewrite(draft, &guard[0]["rewrite"]),
            fixed,
            "{draft}"
        );
        let (code, _) = strict(draft);
        assert_eq!(code, "misplaced_task_tag", "{draft}");
        let after = parse(fixed);
        assert!(
            !after["diagnostics"]
                .as_array()
                .expect("diagnostics")
                .iter()
                .any(|d| d["code"] == "misplaced_task_tag"),
            "{fixed}: {after}"
        );
        if !text.is_empty() {
            assert_eq!(dry(fixed)["text"], text, "{fixed}");
        }
    }

    // A quoted template row's rewrite splices inside its quotes.
    let draft = "{0} %t\n\n\"Fix the door %o:agent #off\"";
    let rewrite = &parse(draft)["diagnostics"][0]["rewrite"];
    assert_eq!(
        apply_rewrite(draft, rewrite),
        "{0} %t\n\n\"Fix the door #off %o:agent\""
    );

    // Not misplaced: other prose in the run, protected text, escapes, a
    // leading edge, tags that are not reserved, and `%<word>` tokens.
    for draft in [
        "Review %o:agent #off today",
        "Review `%o:agent #off`",
        "Review \\%o:agent #off",
        "#off %o:agent Review",
        "Review %o:agent [#off](https://example.com)",
        "Review %o:agent #offline",
        "Review %agent #off",
        "Review %o:agent",
    ] {
        let value = parse(draft);
        assert!(
            !value["diagnostics"]
                .as_array()
                .expect("diagnostics")
                .iter()
                .any(|d| d["code"] == "misplaced_task_tag"),
            "{draft}: {value}"
        );
        let fixture = fixture("bob-cli-task-tags-guard-none");
        let output = capture(&fixture, draft, true);
        if !output.status.success() {
            assert_ne!(json(&output)["code"], "misplaced_task_tag", "{draft}");
        }
    }
}
