//! The reserved agent request family (`#agent`, `#agent_plan`,
//! `#agent_research`), the `%o:agent` directive, and the agent-signature
//! refusal.
//!
//! Agent tests list the test-only `BOB_TEST_AGENT_NAME` and set or remove it
//! explicitly, so ambient `SASE_AGENT_NAME` in the runner never leaks in.

use crate::support::*;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Output};

const NOW: &str = "2026-11-30 10:00:00";

struct Fixture {
    temp: TempDir,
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
    fs::write(vault.join("cash.md"), "# Tasks\n- [ ] #task Bench ^bench\n")
        .expect("cash note");
    let config_path = temp.path().join("config.yml");
    write_file(&config_path, config);
    Fixture {
        temp,
        vault,
        config: config_path,
    }
}

fn capture(
    fixture: &Fixture,
    draft: &str,
    dry_run: bool,
    agent: Option<&str>,
) -> Output {
    let mut command = bob_command();
    command.arg("capture").arg("-b").arg(&fixture.vault);
    if dry_run {
        command.arg("--dry-run");
    }
    command
        .args(["-f", "json", "--", draft])
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .env("HOSTNAME", "apollo");
    match agent {
        Some(name) => command.env("BOB_TEST_AGENT_NAME", name),
        None => command.env_remove("BOB_TEST_AGENT_NAME"),
    };
    command.output().expect("run capture")
}

fn dry_json(fixture: &Fixture, draft: &str) -> Value {
    let output = capture(fixture, draft, true, None);
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn fail(fixture: &Fixture, draft: &str) -> String {
    let output = capture(fixture, draft, true, None);
    assert!(
        !output.status.success(),
        "{draft} should refuse:\n{}",
        format_output(&output)
    );
    format_output(&output)
}

fn task_line(json: &Value) -> &str {
    json["task_line"].as_str().expect("task_line")
}

fn parse_json(raw: &str) -> Value {
    let output = bob_command()
        .args(["capture-parse", "-f", "json", "--", raw])
        .env("BOB_NOW", NOW)
        .output()
        .expect("capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("parse JSON")
}

fn complete_end(fixture: &Fixture, draft: &str) -> Value {
    let output = bob_command()
        .args([
            "capture-complete",
            "-b",
            fixture.vault.to_str().expect("UTF-8 fixture path"),
            "-c",
            &draft.len().to_string(),
            "-f",
            "json",
            "--",
            draft,
        ])
        .env("BOB_NOW", NOW)
        .env("BOB_DAY_FILE", fixture.vault.join("2026/20261130.md"))
        .env("BOB_CONFIG_FILE", &fixture.config)
        .env("XDG_CACHE_HOME", fixture.temp.path().join("cache"))
        .output()
        .expect("run capture completion");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("completion JSON")
}

fn row<'a>(result: &'a Value, name: &str) -> &'a Value {
    result["candidates"]
        .as_array()
        .expect("candidate rows")
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("{name} row: {result}"))
}

const A_TYPES: &str = "types:\n  ADMIN: blue\n  BUILD: yellow\n";

#[test]
fn family_tags_stay_task_text_at_either_edge() {
    for config in ["", A_TYPES] {
        let fixture = fixture("bob-cli-agent-tags-edges", config);
        // A trailing tag opens the Tasks suffix, so the birth companion
        // lands left of it (docs/freshness.md §3).
        for (draft, expected) in [
            (
                "Fix the build #agent",
                "- [ ] #task Fix the build [created_at:: 2026-11-30T10:00] \
                 #agent [created::2026-11-30]",
            ),
            (
                "Draft the plan #agent_plan",
                "- [ ] #task Draft the plan [created_at:: 2026-11-30T10:00] \
                 #agent_plan [created::2026-11-30]",
            ),
            (
                "Survey options #AGENT_RESEARCH.",
                "- [ ] #task Survey options #AGENT_RESEARCH. \
                 [created_at:: 2026-11-30T10:00] [created::2026-11-30]",
            ),
            (
                "#agent Fix the build",
                "- [ ] #task #agent Fix the build \
                 [created_at:: 2026-11-30T10:00] [created::2026-11-30]",
            ),
        ] {
            let json = dry_json(&fixture, draft);
            let line = task_line(&json);
            assert_eq!(line, expected, "{draft}");
            assert!(!line.contains("[type::"), "{draft}: {line}");
        }
        // Near misses stay type markers: an unknown type refuses.
        let out = fail(&fixture, "Fix the build #agents");
        assert!(out.contains("`#agents`"), "#agents is a type marker: {out}");
    }
}

#[test]
fn a_prefix_types_still_expand_and_exact_family_names_never_do() {
    let prefixed = fixture("bob-cli-agent-tags-expand", A_TYPES);
    // A configured `a…` type still auto-applies from its prefix.
    for draft in ["#a", "#ad", "Fix it #a"] {
        let result = complete_end(&prefixed, draft);
        let index = result["auto_apply"]["index"]
            .as_u64()
            .unwrap_or_else(|| panic!("{draft} should expand: {result}"))
            as usize;
        assert_eq!(result["candidates"][index]["name"], "ADMIN", "{result}");
    }

    let exact = fixture(
        "bob-cli-agent-tags-exact",
        "types:\n  AGENDA: blue\n  AGENTS: red\n",
    );
    // `#agent` is the unique prefix of AGENTS, yet it is a reserved tag.
    for draft in ["#agent", "Fix it #agent", "Fix it #agent_plan"] {
        let result = complete_end(&exact, draft);
        assert!(result.get("auto_apply").is_none(), "{draft}: {result}");
    }
    // The accelerator skips the reserved spelling.
    let empty = complete_end(&exact, "#");
    assert_eq!(row(&empty, "AGENTS")["accelerator"], "agents", "{empty}");
    let agents = complete_end(&exact, "#agents");
    let index = agents["auto_apply"]["index"]
        .as_u64()
        .unwrap_or_else(|| panic!("#agents expands: {agents}"))
        as usize;
    assert_eq!(agents["candidates"][index]["name"], "AGENTS");
}

#[test]
fn type_config_rejects_family_names() {
    for name in ["AGENT", "agent_plan", "AGENT_RESEARCH"] {
        let fixture = fixture(
            "bob-cli-agent-tags-config",
            &format!("types:\n  {name}: red\n  FIX: blue\n"),
        );
        let output = bob_command()
            .args(["types", "list"])
            .arg("-b")
            .arg(&fixture.vault)
            .env("BOB_NOW", NOW)
            .env("BOB_CONFIG_FILE", &fixture.config)
            .output()
            .expect("run types list");
        let text = format_output(&output);
        assert!(
            text.contains("reserved for agent request tags"),
            "{name}: {text}"
        );
    }
}

#[test]
fn existing_task_items_refuse_family_tags() {
    let fixture = fixture("bob-cli-agent-tags-existing", "");
    for draft in ["^cash:bench #agent", "@cash+bench #agent_plan"] {
        let out = fail(&fixture, draft);
        assert!(
            out.contains("agent request tags only on new tasks"),
            "{draft}: {out}"
        );
    }
}

fn assert_parity(with_directive: &str, typed: &str) {
    let first = fixture("bob-cli-agent-tags-parity-a", "");
    let second = fixture("bob-cli-agent-tags-parity-b", "");
    let a = dry_json(&first, with_directive);
    let b = dry_json(&second, typed);
    assert_eq!(a["text"], b["text"], "{with_directive} vs {typed}");
    assert_eq!(
        a["task_line"], b["task_line"],
        "{with_directive} vs {typed}"
    );
    let written = |fixture: &Fixture, draft: &str| {
        let output = capture(fixture, draft, false, None);
        assert_success(&output);
        let json: Value =
            serde_json::from_str(stdout(&output).trim()).expect("JSON");
        let target = json["relative_target"].as_str().expect("target");
        fs::read_to_string(fixture.vault.join(target)).expect("read target")
    };
    assert_eq!(
        written(&first, with_directive),
        written(&second, typed),
        "{with_directive} vs {typed}"
    );
}

#[test]
fn percent_o_agent_writes_agent_like_a_typed_tag() {
    assert_parity("Fix the build %o:agent", "Fix the build #agent");
    assert_parity("%o:agent Fix the build", "Fix the build #agent");
    assert_parity("Fix the build %o:agent @work", "Fix the build #agent @work");
    assert_parity("Fix the build %o:off %o:agent", "Fix the build #off #agent");
    assert_parity("Fix the build %o:agent %s3", "Fix the build #agent %s3");
    assert_parity("Plan it %o:agent_plan", "Plan it #agent_plan");
    assert_parity(
        "Research it %o:AGENT_RESEARCH",
        "Research it #agent_research",
    );
}

#[test]
fn percent_o_agent_refuses_ineligible_shapes_and_duplicates() {
    let fixture = fixture("bob-cli-agent-tags-refuse", "");
    let out = fail(&fixture, "@cash:bench %o:agent");
    assert!(
        out.contains("%o:agent") && out.contains("existing task"),
        "{out}"
    );
    let out = fail(&fixture, "@work#notes Note text %o:agent");
    assert!(out.contains("%o:agent"), "{out}");
    let out = fail(&fixture, "@work\n- parent task\n  - child note %o:agent");
    assert!(out.contains("task's line"), "{out}");
    let out = fail(&fixture, "Fix it %o:agent %o:agent");
    assert!(out.contains("directive (%o:agent)"), "{out}");
    let out = fail(&fixture, "Fix it %o:agent %o:agent_plan");
    assert!(out.contains("are both agent tags — keep one"), "{out}");
    for draft in [
        "Fix it #agent %o:agent",
        "%o:agent Fix it #agent",
        "Fix it #agent_plan %o:agent",
    ] {
        let out = fail(&fixture, draft);
        assert!(out.contains("keep one"), "{draft}: {out}");
    }
}

#[test]
fn percent_o_agent_grammar_spans_rewrites_and_menu() {
    let value = parse_json("Fix the build %o:agent");
    assert_eq!(value["grammar"], 52);
    assert_eq!(
        value["spans"],
        serde_json::json!([
            {"start": 14, "end": 17, "kind": "task_tag_sigil"},
            {
                "start": 17,
                "end": 22,
                "kind": "task_tag",
                "hue": "violet",
                "tag": "#agent",
            },
        ]),
        "{value}"
    );
    assert_eq!(value["body"], "Fix the build");

    // The retired `%a` and spellings that name an agent tag teach
    // `%o:<tag>`; other `%a…` words are unknown directives.
    for (token, code, replacement) in [
        ("%a", "retired_agent_marker", "%o:agent"),
        ("%agent", "unknown_directive", "%o:agent"),
        ("%agent_plan", "unknown_directive", "%o:agent_plan"),
        ("%oagent", "unknown_directive", "%o:agent"),
        ("%o:#agent", "unknown_directive", "%o:agent"),
        ("%o;agent", "unknown_directive", "%o:agent"),
        ("%o:agnet", "tag_not_configured", "%o:agent"),
    ] {
        let value = parse_json(&format!("Fix it {token}"));
        let diagnostic = &value["diagnostics"][0];
        assert_eq!(diagnostic["code"], code, "{token}: {value}");
        assert_eq!(
            diagnostic["rewrite"]["replacement"], replacement,
            "{token}: {value}"
        );
    }
    for token in ["%a1", "%ax", "%A"] {
        let value = parse_json(&format!("Fix it {token}"));
        let diagnostic = &value["diagnostics"][0];
        assert_eq!(diagnostic["code"], "unknown_directive", "{value}");
        assert!(diagnostic.get("rewrite").is_none(), "{value}");
    }
    let value = parse_json("Fix it #agent %o:agent");
    let diags = value["diagnostics"].as_array().cloned().unwrap_or_default();
    assert!(
        diags
            .iter()
            .any(|d| d["code"] == "duplicate_capture_marker"),
        "{value}"
    );
    let value = parse_json("Fix it #agent_plan %o:agent");
    assert_eq!(value["diagnostics"][0]["code"], "tag_conflict", "{value}");

    // One Tag row replaces the Agent row.
    let fixture = fixture("bob-cli-agent-tags-menu", "");
    let menu = complete_end(&fixture, "Fix it %");
    let rows = menu["candidates"].as_array().expect("rows");
    assert!(!rows.iter().any(|row| row["token"] == "%a"), "{menu}");
    let tag = rows
        .iter()
        .find(|row| row["token"] == "%o")
        .unwrap_or_else(|| panic!("%o row: {menu}"));
    assert_eq!(tag["kind"], "task_tag", "{menu}");
    assert_eq!(tag["group"], "task", "{menu}");
    assert_eq!(tag["replacement"], "%o:", "{menu}");
}

const AGENT_CONFIG: &str = "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n";

fn refused(output: &Output) -> Value {
    assert!(
        !output.status.success(),
        "agent request should refuse:\n{}",
        format_output(output)
    );
    let text = stdout(output);
    serde_json::from_str(text.trim())
        .unwrap_or_else(|_| panic!("error JSON: {}", format_output(output)))
}

#[test]
fn agents_cannot_request_agents_through_capture() {
    let fixture = fixture("bob-cli-agent-tags-signed", AGENT_CONFIG);
    for draft in [
        "Fix the build #agent",
        "Fix the build %o:agent",
        "Plan the move %o:agent_plan",
        "@cash+bench %o:agent",
        "Plan the move #agent_plan",
        "@work\n- first\n- second #agent_research",
    ] {
        for dry_run in [true, false] {
            let output = capture(&fixture, draft, dry_run, Some("worker.7"));
            let error = refused(&output);
            let message = error["error"].as_str().unwrap_or_default();
            assert!(
                message.starts_with(
                    "agents cannot request agents — ask Bryan to add `#agent"
                ),
                "{draft}: {error}"
            );
            assert_eq!(error["code"], "agent_request_refused", "{error}");
        }
    }
    // An invalid name still marks an agent run.
    let output = capture(&fixture, "Fix the build #agent", true, Some("1"));
    refused(&output);
    // Nothing was written by the refused live captures.
    let inbox = fixture.vault.join("inbox.md");
    assert!(
        fs::read_to_string(&inbox)
            .map(|text| !text.contains("#agent"))
            .unwrap_or(true),
        "refused capture wrote the vault"
    );
    assert_eq!(
        fs::read_to_string(fixture.vault.join("cash.md")).unwrap(),
        "# Tasks\n- [ ] #task Bench ^bench\n",
        "refused existing-task tag changed its note"
    );

    // Agents still capture untagged tasks, and Bryan still captures tags.
    let output = capture(&fixture, "Fix the build", false, Some("worker.7"));
    assert_success(&output);
    let output = capture(&fixture, "Fix the build %o:agent", false, None);
    assert_success(&output);
    let json: Value =
        serde_json::from_str(stdout(&output).trim()).expect("JSON");
    let target = json["relative_target"].as_str().expect("target");
    let written =
        fs::read_to_string(fixture.vault.join(target)).expect("read target");
    assert!(
        written.contains(
            "- [ ] #task Fix the build [created_at:: 2026-11-30T10:00] \
             #agent [created::2026-11-30]\n"
        ),
        "{written}"
    );
}

#[test]
fn agents_may_still_capture_beside_existing_requests() {
    let fixture = fixture("bob-cli-agent-tags-existing-request", AGENT_CONFIG);
    write_file(
        &fixture.vault.join("work.md"),
        "# Tasks\n- [ ] #task Old request #agent ^old\n",
    );
    // A note under an already-tagged task adds no family tag.
    let output = capture(
        &fixture,
        "@work+old A note from the agent",
        false,
        Some("worker.7"),
    );
    assert_success(&output);
    let work =
        fs::read_to_string(fixture.vault.join("work.md")).expect("read work");
    assert!(work.contains("A note from the agent"), "{work}");
    assert_eq!(work.matches("#agent").count(), 1, "{work}");
}

#[test]
fn agents_cannot_add_or_edit_task_sase_blocks_through_capture() {
    let fixture = fixture("bob-cli-agent-sase-blocks", AGENT_CONFIG);
    let initial_work = concat!(
        "# Tasks\n",
        "- [ ] #task Existing recipe ^existing\n",
        "  - details\n",
        "  ```sase\n",
        "  echo original\n",
        "  ```\n",
    );
    write_file(&fixture.vault.join("work.md"), initial_work);

    for (draft, expected_fragment, secret) in [
        (
            "Ship release\n- ```sase\n- echo ship_secret\n- ```",
            "agents cannot add a task `sase` block",
            "echo ship_secret",
        ),
        (
            "@cash Bench two\n- ```sase\n- echo bench_secret\n- ```",
            "agents cannot add a task `sase` block",
            "echo bench_secret",
        ),
        (
            "@work\n- first task\n- nested helper\n  - ```sase\n  - echo nested_secret\n  - ```",
            "agents cannot add a task `sase` block",
            "echo nested_secret",
        ),
    ] {
        for dry_run in [true, false] {
            let output = capture(&fixture, draft, dry_run, Some("worker.7"));
            let error = refused(&output);
            assert_eq!(error["code"], "agent_request_refused", "{draft}: {error}");
            let message = error["error"].as_str().unwrap_or_default();
            assert!(message.contains(expected_fragment), "{draft}: {error}");
            assert!(!message.contains(secret), "secret leaked: {error}");
        }
    }

    // No partial writes on refusal.
    assert_eq!(
        fs::read_to_string(fixture.vault.join("work.md")).unwrap(),
        initial_work
    );
    assert_eq!(
        fs::read_to_string(fixture.vault.join("cash.md")).unwrap(),
        "# Tasks\n- [ ] #task Bench ^bench\n"
    );
    assert!(!fixture.vault.join("inbox.md").exists());

    // Agents may still capture plain notes and non-sase fences beside existing recipes.
    let allowed = capture(
        &fixture,
        "@work+existing Progress update\n- ```bash\n- echo safe\n- ```",
        false,
        Some("worker.7"),
    );
    assert_success(&allowed);
    let work = fs::read_to_string(fixture.vault.join("work.md")).unwrap();
    assert!(work.contains("echo original"), "{work}");
    assert!(work.contains("Progress update"), "{work}");

    // Bryan can capture a new task owning a `sase` block without restriction.
    let human = capture(
        &fixture,
        "Ship release\n- ```sase\n- echo ship_secret\n- ```",
        false,
        None,
    );
    assert_success(&human);
    let json: Value =
        serde_json::from_str(stdout(&human).trim()).expect("JSON");
    let target = json["relative_target"].as_str().expect("target");
    let written = fs::read_to_string(fixture.vault.join(target)).unwrap();
    assert!(written.contains("echo ship_secret"), "{written}");
}
