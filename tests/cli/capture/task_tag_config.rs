//! `capture.tags` drives the task-tag catalog: personal tags write end to
//! end, unlisted reserved built-ins still parse, type-colliding entries are
//! skipped with a warning, and an edge `#<configured-tag>` that fails as a
//! task type teaches `%o:<tag>` on the strict, editor, and completion
//! surfaces. A config without the key keeps the built-in catalog.

use crate::support::*;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Output};

const NOW: &str = "2026-11-30 10:00:00";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    config: PathBuf,
}

fn fixture(name: &str, config: &str) -> Fixture {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("2026 dir");
    fs::write(
        vault.join("2026").join("20261130.md"),
        "## Pomodoros\n- [ ] () — WORK\n",
    )
    .expect("day note");
    let config_path = temp.path().join("config.yml");
    write_file(&config_path, config);
    Fixture {
        _temp: temp,
        vault,
        config: config_path,
    }
}

const PERSONAL: &str = concat!(
    "types:\n",
    "  code: blue\n",
    "capture:\n",
    "  tags:\n",
    "    - tag: waiting\n",
    "      description: Waiting on someone else\n",
    "      accelerator: w\n",
    "    - area/sub-tag\n",
    "    - hide\n",
    "    - code\n",
);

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

fn parse(fixture: &Fixture, draft: &str) -> Output {
    bob_command()
        .args(["capture-parse", "-f", "json", "--", draft])
        .env("BOB_NOW", NOW)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .output()
        .expect("capture-parse")
}

fn complete(fixture: &Fixture, draft: &str) -> Value {
    let output = bob_command()
        .args(["capture-complete", "-f", "json", "--cursor"])
        .arg(draft.len().to_string())
        .args(["--", draft])
        .env("BOB_NOW", NOW)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .output()
        .expect("capture-complete");
    assert_success(&output);
    json(&output)
}

fn json(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).expect("JSON")
}

/// `(code, message)` of a dry-run refusal, minus the item prefix.
fn refusal(fixture: &Fixture, draft: &str) -> (String, String) {
    let output = capture(fixture, draft, true);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let value = json(&output);
    let error = value["error"].as_str().expect("error").to_string();
    (
        value["code"].as_str().expect("code").to_string(),
        error
            .split_once(": ")
            .map_or(error.clone(), |(_, message)| message.to_string()),
    )
}

#[test]
fn configured_personal_tags_write_byte_identical_trailing_tags() {
    let fixture = fixture("bob-cli-task-tag-config-personal", PERSONAL);
    let draft = "Fix it %o:WAITING %o:area/sub-tag";
    let parsed = parse(&fixture, draft);
    assert_success(&parsed);
    let parsed = json(&parsed);
    assert_eq!(parsed["diagnostics"], serde_json::json!([]));
    let tags = parsed["spans"]
        .as_array()
        .expect("spans")
        .iter()
        .filter(|span| span["kind"] == "task_tag")
        .map(|span| span["tag"].as_str().expect("tag").to_string())
        .collect::<Vec<_>>();
    assert_eq!(tags, ["#waiting", "#area/sub-tag"]);
    assert!(
        parsed["spans"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|span| span["kind"] == "task_tag")
            .all(|span| span.get("hue").is_none()),
        "personal tags carry no hue: {parsed}"
    );

    let output = capture(&fixture, draft, false);
    assert_success(&output);
    let target = json(&output)["relative_target"]
        .as_str()
        .expect("relative target")
        .to_string();
    let file = fs::read_to_string(fixture.vault.join(target)).expect("target");
    assert!(
        file.contains(
            "- [ ] #task Fix it [created_at:: 2026-11-30T10:00] #waiting #area/sub-tag [created::2026-11-30]"
        ),
        "{file}"
    );
}

#[test]
fn configured_personal_tag_edits_an_existing_plus_target() {
    let fixture = fixture("bob-cli-task-tag-config-existing", PERSONAL);
    let target = fixture.vault.join("cash.md");
    fs::write(&target, "- [ ] #task Existing ^existing\n")
        .expect("write existing target");

    let menu = complete(&fixture, "@cash+existing %o:w");
    assert_eq!(menu["context"], "task_tag", "{menu}");
    assert_eq!(menu["candidates"][0]["tag"], "#waiting", "{menu}");
    assert!(menu["candidates"][0].get("disabled_reason").is_none());

    let output = capture(&fixture, "@cash+existing %o:WAITING", false);
    assert_success(&output);
    let result = json(&output);
    assert_eq!(result["kind"], "task_tag");
    assert_eq!(
        result["task_line"],
        "- [ ] #task Existing #waiting ^existing"
    );
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "- [ ] #task Existing #waiting ^existing\n"
    );
}

#[test]
fn unlisted_builtins_still_parse_and_unlisted_seeds_drop_out() {
    let fixture = fixture(
        "bob-cli-task-tag-config-unlisted",
        "capture:\n  tags:\n    - waiting\n",
    );
    for draft in ["Walk %o:off", "Triage %o:agent_plan"] {
        let output = capture(&fixture, draft, true);
        assert_success(&output);
    }
    let (code, message) = refusal(&fixture, "Fix it %o:hide");
    assert_eq!(code, "tag_not_configured", "{message}");
    // The Stage-1 Tag row previews only listed tags.
    let menu = complete(&fixture, "Fix it %");
    let tag_row = menu["candidates"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["token"] == "%o")
        .expect("Tag row");
    let detail = tag_row["detail"].as_str().expect("detail");
    assert!(detail.contains("#waiting"), "{detail}");
    assert!(!detail.contains("#agent"), "{detail}");
    assert!(menu.get("warnings").is_none(), "{menu}");
}

#[test]
fn config_without_the_tags_key_keeps_the_builtin_catalog() {
    for config in [
        "capture:\n  max_saved_templates: 4\n",
        "capture:\n  tags: null\n",
        "",
    ] {
        let fixture = fixture("bob-cli-task-tag-config-absent", config);
        let output = parse(&fixture, "Fix it %o:hide %o:agent");
        assert_success(&output);
        assert_eq!(stderr(&output), "", "{config}");
        assert_eq!(json(&output)["diagnostics"], serde_json::json!([]));
        let (code, _) = refusal(&fixture, "Fix it %o:waiting");
        assert_eq!(code, "tag_not_configured", "{config}");
    }
}

#[test]
fn type_colliding_and_invalid_entries_warn_on_every_surface() {
    let fixture = fixture("bob-cli-task-tag-config-warnings", PERSONAL);
    let warning = "capture.tags entry 4 (`code`) names the task type `code` under `types:`; a tag cannot share a type's name, so skipping it";

    let parsed = parse(&fixture, "Fix it %o:hide");
    assert_success(&parsed);
    assert_eq!(
        stderr(&parsed),
        format!("bob capture-parse: {warning}\n"),
        "warnings go to stderr, never into the parse JSON"
    );
    assert!(json(&parsed).get("warnings").is_none());

    let dry = capture(&fixture, "Fix it %o:hide", true);
    assert_success(&dry);
    assert_eq!(json(&dry)["warnings"], serde_json::json!([warning]));

    let menu = complete(&fixture, "Fix it %");
    assert_eq!(menu["warnings"], serde_json::json!([warning]));
    let other = complete(&fixture, "Fix it %s");
    assert!(other.get("warnings").is_none(), "{other}");

    let (code, message) = refusal(&fixture, "Fix it %o:code");
    assert_eq!(code, "tag_not_configured", "{message}");
    // `#code` stays the configured type.
    assert_success(&capture(&fixture, "Fix it #code", true));
}

#[test]
fn edge_configured_tags_teach_percent_o_on_every_surface() {
    let fixture = fixture("bob-cli-task-tag-config-edge", PERSONAL);

    let (code, message) = refusal(&fixture, "Fix it #waiting");
    assert_eq!(code, "type_not_configured");
    assert_eq!(
        message,
        "`#waiting` is a tag, not a task type — write `%o:waiting`"
    );
    let (_, message) = refusal(&fixture, "#Hide Renew the passport");
    assert_eq!(
        message,
        "`#Hide` is a tag, not a task type — write `%o:hide`"
    );

    let draft = "Fix it #waiting";
    let parsed = parse(&fixture, draft);
    assert_success(&parsed);
    let parsed = json(&parsed);
    assert_eq!(
        parsed["diagnostics"],
        serde_json::json!([{
            "severity": "error",
            "code": "type_not_configured",
            "message": "`#waiting` is a tag, not a task type — write `%o:waiting`",
            "range": [7, 15],
            "rewrite": {
                "start": 7,
                "end": 15,
                "replacement": "%o:waiting",
                "label": "use %o:waiting",
            },
        }])
    );
    // The marker keeps its meaning: still a task-type span.
    assert!(parsed["spans"]
        .as_array()
        .unwrap()
        .iter()
        .any(|span| span["kind"] == "task_type"));
    // Applying the rewrite yields a clean `%o:waiting` draft.
    let fixed = format!("{}%o:waiting", &draft[..7]);
    let reparsed = json(&parse(&fixture, &fixed));
    assert_eq!(reparsed["diagnostics"], serde_json::json!([]));
    assert_success(&capture(&fixture, &fixed, true));

    let menu = complete(&fixture, draft);
    assert_eq!(menu["context"], "task_type");
    let row = &menu["candidates"][0];
    assert_eq!(row["refused"], "type_not_configured");
    assert_eq!(
        row["rewrite"],
        serde_json::json!({
            "replacement": "%o:waiting",
            "cursor_after": 17,
            "label": "use %o:waiting",
            "message": "`#waiting` is a tag, not a task type — write `%o:waiting`",
        })
    );

    // A configured type, an unrelated unknown type, an escaped tag, and a
    // quoted literal never teach.
    for quiet in [
        "Fix it #code",
        "Fix it #zzz",
        "Fix it \\#waiting",
        "Fix it #\"waiting\"",
    ] {
        let parsed = json(&parse(&fixture, quiet));
        assert!(
            !parsed["diagnostics"].as_array().unwrap().iter().any(
                |diagnostic| diagnostic.get("rewrite").is_some_and(|rewrite| {
                    rewrite["replacement"] == "%o:waiting"
                })
            ),
            "{quiet}: {parsed}"
        );
    }
    let (code, message) = refusal(&fixture, "Fix it #zzz");
    assert_eq!(code, "type_not_configured");
    assert!(
        message.contains("is not one of your task types"),
        "{message}"
    );
}

#[test]
fn edge_builtin_tag_teaches_without_a_tags_key() {
    let fixture = fixture("bob-cli-task-tag-config-edge-builtin", "");
    let (code, message) = refusal(&fixture, "Fix it #hide");
    assert_eq!(code, "type_not_configured");
    assert_eq!(
        message,
        "`#hide` is a tag, not a task type — write `%o:hide`"
    );
    let parsed = json(&parse(&fixture, "Fix it #hide"));
    assert_eq!(
        parsed["diagnostics"][0]["rewrite"]["replacement"],
        "%o:hide"
    );
}

#[test]
fn edge_tag_teaching_skips_items_that_edit_existing_tasks() {
    let fixture = fixture("bob-cli-task-tag-config-existing", PERSONAL);
    write_file(
        &fixture.vault.join("cash.md"),
        "# Tasks\n- [ ] #task Bench ^bench\n",
    );
    let parsed = json(&parse(&fixture, "Fix it #waiting\n\n@cash:bench #hide"));
    let taught = parsed["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter_map(|diagnostic| diagnostic["rewrite"]["replacement"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(taught, ["%o:waiting"], "{parsed}");
    let (code, message) = refusal(&fixture, "@cash:bench #waiting");
    assert_eq!(code, "type_not_configured");
    assert!(
        message.contains("is not one of your task types"),
        "{message}"
    );
}

#[test]
fn the_tags_menu_lists_the_configured_catalog_with_its_warnings() {
    let fixture = fixture("bob-cli-task-tag-config-tags-menu", PERSONAL);
    let warning = "capture.tags entry 4 (`code`) names the task type `code` under `types:`; a tag cannot share a type's name, so skipping it";

    let menu = complete(&fixture, "Fix it %o:");
    assert_eq!(menu["context"], "task_tag", "{menu}");
    let names = menu["candidates"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["name"].as_str().expect("name").to_string())
        .collect::<Vec<_>>();
    assert_eq!(names, ["waiting", "area/sub-tag", "hide"], "{menu}");
    assert_eq!(menu["warnings"], serde_json::json!([warning]));

    // zsh completion lists the same configured catalog.
    let shell = bob_completion_command()
        .args(["__complete", "zsh", "--protocol", "1", "--"])
        .args(["bob", "capture", "Fix", "it", "%o:"])
        .env("BOB_NOW", NOW)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .output()
        .expect("run TAGS shell completion");
    assert_success(&shell);
    let tokens = stdout(&shell)
        .lines()
        .filter(|line| !line.starts_with('!'))
        .filter(|line| line.split('\t').any(|field| field == "tags"))
        .map(|line| line.split('\t').next().unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    assert_eq!(tokens, ["%o:waiting", "%o:area/sub-tag", "%o:hide"]);
}
