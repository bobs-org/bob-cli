//! `bob agents list`, `show`, and `update` against a fixture vault.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::Path;

const NOTE: &str = "agents/2026/bob-cli-k3.md";

const RUNNING: &str = "---
parent: \"[[work]]\"
agent: bob-cli-k3
run: run-7f3a
task: \"[[work#^gkeep-images]]\"
project: bob-cli
mode: manual
origin: bind
state: running
state_since: \"2026-12-14T18:33:00+00:00\"
model: opus
host: athena
launched_at: \"2026-12-14T18:33:00+00:00\"
ended_at:
outcome:
summary:
verify:
evidence: 0
content: agent-authored
---
<!-- bob:agent:begin v1 -->
> [!info] ● Running · since 2026-12-14 18:33

**Timeline**

- *2026-12-14 18:33* — running · picked up on athena
<!-- bob:agent:end -->

## Notes

- *2026-12-14 18:40* — Bryan's own note stays put
";

fn vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-{tag}"));
    write_note(vault.path(), NOTE, RUNNING);
    vault
}

fn write_note(vault: &Path, relative: &str, contents: &str) {
    let path = vault.join(relative);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, contents).expect("write note");
}

fn agents(vault: &Path, args: &[&str]) -> std::process::Output {
    let mut command = bob_command();
    command
        .arg("agents")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", "2026-12-14 19:05")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault.join("vault.lock"));
    command.output().expect("run bob agents")
}

fn agents_with_config(
    vault: &Path,
    args: &[&str],
    config: &str,
) -> std::process::Output {
    let config_path = vault.join("bob-config.yml");
    fs::write(&config_path, config).expect("write Bob config");
    let mut command = bob_command();
    command
        .arg("agents")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_CONFIG_FILE", config_path)
        .env("HOSTNAME", "bob-image-test")
        .env("BOB_NOW", "2026-12-14 19:05")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault.join("vault.lock"));
    command.output().expect("run bob agents with config")
}

fn json(output: &std::process::Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("invalid JSON ({error}):\n{}", format_output(output))
    })
}

fn read(vault: &Path) -> String {
    fs::read_to_string(vault.join(NOTE)).expect("read note")
}

#[test]
fn list_reports_every_note_newest_first_and_warns_on_damage() {
    let vault = vault("list");
    write_note(
        vault.path(),
        "agents/2026/research.6t.final.md",
        &RUNNING
            .replace("agent: bob-cli-k3", "agent: research.6t.final")
            .replace("state: running", "state: review")
            .replace("2026-12-14T18:33:00+00:00", "2026-12-14T18:50:00+00:00"),
    );
    write_note(vault.path(), "agents/2026/broken.md", "# no frontmatter\n");

    let output = agents(vault.path(), &["list", "-f", "json"]);
    assert_success(&output);
    let report = json(&output);
    assert_eq!(report["ok"], true);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["folder"], "agents");
    assert_eq!(report["count"], 2);
    let rows = report["agents"].as_array().expect("rows");
    assert_eq!(rows[0]["stem"], "research.6t.final");
    assert_eq!(rows[0]["state"], "review");
    assert_eq!(rows[0]["terminal"], true);
    assert_eq!(rows[1]["stem"], "bob-cli-k3");
    assert_eq!(rows[1]["path"], NOTE);
    assert_eq!(rows[1]["agent"], "bob-cli-k3");
    assert_eq!(rows[1]["run"], "run-7f3a");
    assert_eq!(rows[1]["state"], "running");
    assert_eq!(rows[1]["state_since"], "2026-12-14T18:33:00+00:00");
    assert_eq!(rows[1]["terminal"], false);
    assert_eq!(rows[1]["task"], "[[work#^gkeep-images]]");
    assert_eq!(rows[1]["project"], "bob-cli");
    assert_eq!(rows[1]["host"], "athena");
    assert_eq!(rows[1]["mode"], "manual");
    assert_eq!(rows[1]["origin"], "bind");
    assert_eq!(rows[1]["outcome"], Value::Null);
    assert_eq!(rows[1]["evidence"], 0);
    let warnings = report["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .starts_with("agents/2026/broken.md: "),
        "{warnings:?}"
    );

    // Bare `bob agents` is the same read-only list.
    let bare = agents(vault.path(), &[]);
    assert_success(&bare);
    let text = stdout(&bare);
    assert!(text.contains("● running"), "{text}");
    assert!(text.contains("bob-cli-k3"), "{text}");
    assert!(text.contains("✓ review"), "{text}");
    assert!(text.contains("warning: agents/2026/broken.md"), "{text}");
}

#[test]
fn list_is_empty_without_an_agents_folder() {
    let vault = TempDir::new("bob-cli-agents-empty");
    let output = agents(vault.path(), &["list", "-f", "json"]);
    assert_success(&output);
    let report = json(&output);
    assert_eq!(report["count"], 0);
    assert_eq!(report["agents"], serde_json::json!([]));
    let text = agents(vault.path(), &["list"]);
    assert_eq!(stdout(&text), "No agent notes under agents/.\n");
}

#[test]
fn show_prints_one_note_and_refuses_missing_stems() {
    let vault = vault("show");
    let output =
        agents(vault.path(), &["show", "-a", "bob-cli-k3", "-f", "json"]);
    assert_success(&output);
    let report = json(&output);
    assert_eq!(report["schema_version"], 1);
    let note = &report["agent_note"];
    assert_eq!(note["path"], NOTE);
    assert_eq!(note["parent"], "[[work]]");
    assert_eq!(note["launched_at"], "2026-12-14T18:33:00+00:00");
    assert_eq!(note["ended_at"], Value::Null);
    assert_eq!(note["evidence_reported"], false);
    assert_eq!(note["evidence_items"], serde_json::json!([]));
    assert_eq!(note["no_evidence"], Value::Null);
    assert_eq!(
        note["timeline"],
        serde_json::json!([
            {"at": "2026-12-14 18:33", "text": "running · picked up on athena"}
        ])
    );

    let text = agents(vault.path(), &["show", "--agent", "bob-cli-k3.md"]);
    assert_success(&text);
    let printed = stdout(&text);
    assert!(printed.starts_with(&format!("{NOTE}\n")), "{printed}");
    assert!(printed.contains("● running · since 2026-12-14 18:33"));
    assert!(printed.contains("running · picked up on athena"));

    let missing = agents(vault.path(), &["show", "-a", "nobody", "-f", "json"]);
    assert_eq!(
        missing.status.code(),
        Some(2),
        "{}",
        format_output(&missing)
    );
    let error = json(&missing);
    assert_eq!(error["ok"], false);
    assert_eq!(error["error"]["code"], "agent_note_missing");

    let bad = agents(vault.path(), &["show", "-a", "../x"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(stderr(&bad).contains("bob agents show: agent stem"));
}

#[test]
fn evidence_objects_render_links_and_relink_is_guarded_and_idempotent() {
    let vault = vault("evidence-links");
    let evidence = vault.path().join("evidence.json");
    fs::write(
        &evidence,
        serde_json::json!([
            {
                "text": "research:202612/report.md",
                "link": {
                    "status": "linked",
                    "url": "https://github.com/org/repo/blob/abc/report.md",
                    "kind": "document",
                    "project": "demo"
                }
            },
            "plain evidence",
            {
                "text": "kept text",
                "link": {
                    "status": "linked",
                    "url": "https://evil.example/report.md"
                }
            }
        ])
        .to_string(),
    )
    .expect("evidence json");
    let evidence_arg = format!("@{}", evidence.display());
    let update = agents(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-E",
            &evidence_arg,
            "-f",
            "json",
        ],
    );
    assert_success(&update);
    let report = json(&update);
    assert_eq!(report["warnings"].as_array().unwrap().len(), 1);
    assert!(report["warnings"][0]
        .as_str()
        .unwrap()
        .contains("url host is not allowed"));
    let note = &report["agent_note"];
    assert_eq!(note["evidence"], 3);
    assert_eq!(
        note["evidence_items"],
        serde_json::json!([
            "research:202612/report.md",
            "plain evidence",
            "kept text"
        ])
    );
    assert_eq!(
        note["evidence_links"],
        serde_json::json!([{
            "index": 0,
            "status": "linked",
            "url": "https://github.com/org/repo/blob/abc/report.md",
            "label": "open ↗",
            "project": null
        }])
    );
    assert!(read(vault.path()).contains(
        "- research:202612/report.md · [open ↗](https://github.com/org/repo/blob/abc/report.md)\n"
    ));
    let before = note.clone();

    let relink_file = vault.path().join("links.json");
    fs::write(
        &relink_file,
        serde_json::json!([
            {
                "index": 0,
                "expect": "research:202612/report.md",
                "link": {
                    "status": "linked_other",
                    "project": "demo",
                    "url": "https://github.com/org/repo/blob/def/report.md"
                }
            },
            {"index": 1, "expect": "stale text", "link": null},
            {"index": 9, "expect": "out of range", "link": null}
        ])
        .to_string(),
    )
    .expect("relink json");
    let relink_arg = format!("@{}", relink_file.display());
    let relink = agents(
        vault.path(),
        &[
            "relink",
            "-a",
            "bob-cli-k3",
            "-L",
            &relink_arg,
            "-f",
            "json",
        ],
    );
    assert_success(&relink);
    let relink_report = json(&relink);
    assert_eq!(relink_report["changed"], true);
    assert_eq!(relink_report["skipped"], serde_json::json!([1, 9]));
    let after = json(&agents(
        vault.path(),
        &["show", "-a", "bob-cli-k3", "-f", "json"],
    ));
    let after_note = &after["agent_note"];
    assert_eq!(after_note["state"], before["state"]);
    assert_eq!(after_note["run"], before["run"]);
    assert_eq!(after_note["timeline"], before["timeline"]);
    assert_eq!(after_note["evidence"], before["evidence"]);
    assert_eq!(after_note["evidence_items"], before["evidence_items"]);
    assert_eq!(after_note["evidence_links"][0]["status"], "linked_other");
    assert_eq!(after_note["evidence_links"][0]["label"], "open in demo ↗");

    let stable = read(vault.path());
    let replay = agents(
        vault.path(),
        &[
            "relink",
            "-a",
            "bob-cli-k3",
            "-L",
            &relink_arg,
            "-f",
            "json",
        ],
    );
    assert_success(&replay);
    assert_eq!(json(&replay)["changed"], false);
    assert_eq!(read(vault.path()), stable);

    fs::write(
        &relink_file,
        r#"[{"index":0,"expect":"research:202612/report.md","link":null}]"#,
    )
    .expect("clear link json");
    let clear_arg = format!("@{}", relink_file.display());
    let clear = agents(
        vault.path(),
        &["relink", "-a", "bob-cli-k3", "-L", &clear_arg, "-f", "json"],
    );
    assert_success(&clear);
    assert_eq!(
        json(&agents(
            vault.path(),
            &["show", "-a", "bob-cli-k3", "-f", "json"]
        ))["agent_note"]["evidence_links"],
        serde_json::json!([])
    );
}

#[test]
fn contributions_render_below_evidence_and_show_reads_them_back() {
    let vault = vault("contributions");
    let file = vault.path().join("contributions.json");
    let input = |value: serde_json::Value| {
        fs::write(&file, value.to_string()).expect("contributions json");
        agents(
            vault.path(),
            &[
                "update",
                "-a",
                "bob-cli-k3",
                "-r",
                "run-7f3a",
                "--contributions-json",
                &format!("@{}", file.display()),
                "-f",
                "json",
            ],
        )
    };
    let link = |url: &str| serde_json::json!({"status": "linked", "url": url});
    let update = input(serde_json::json!([{
        "name": "cdx",
        "model": "gpt",
        "outcome": "done",
        "duration": "6m",
        "summary": "Order by creation date",
        "refs": [
            {"text": "report", "link": link("https://github.com/org/repo/a.md")},
            {"text": "other", "link": link("https://evil.example/a.md")},
        ],
    }]));
    assert_success(&update);
    let report = json(&update);
    assert_eq!(
        report["warnings"],
        serde_json::json!([
            "contribution 0, ref 1: link omitted (url host is not allowed)"
        ])
    );
    assert_eq!(report["events_added"], 0);
    let shown = json(&agents(
        vault.path(),
        &["show", "-a", "bob-cli-k3", "-f", "json"],
    ));
    assert_eq!(shown["schema_version"], 1);
    let note = &shown["agent_note"];
    assert_eq!(*note, report["agent_note"]);
    assert_eq!(note["agent_count"], 2);
    assert_eq!(note["evidence"], 0);
    assert_eq!(note["contributions"][0]["name"], "cdx");
    assert_eq!(
        note["contributions"][0]["refs"][0]["link"]["url"],
        "https://github.com/org/repo/a.md"
    );
    let text = agents(vault.path(), &["show", "-a", "bob-cli-k3"]);
    assert!(
        stdout(&text).contains(
            "Contributions (1)\n  \
             **cdx** · gpt · 6m · Order by creation date\n    \
             - report · [open ↗](https://github.com/org/repo/a.md)\n    \
             - other\n"
        ),
        "{}",
        stdout(&text)
    );

    let stored = read(vault.path());
    let refused = input(serde_json::json!([{"name": "cdx"}]));
    assert_eq!(refused.status.code(), Some(2));
    assert_eq!(json(&refused)["error"]["code"], "contributions_invalid");
    assert_eq!(read(vault.path()), stored);

    assert_success(&input(serde_json::json!([])));
    let cleared = read(vault.path());
    assert!(!cleared.contains("Contributions"), "{cleared}");
    // As every cleared fact, the key stays without a value.
    assert!(cleared.contains("\nagent_count:\n"), "{cleared}");
}

#[test]
fn evidence_link_hosts_are_configurable() {
    let vault = vault("evidence-hosts");
    let evidence = vault.path().join("evidence.json");
    fs::write(
        &evidence,
        r#"[{"text":"doc","link":{"status":"linked","url":"https://docs.example.test/a"}}]"#,
    )
    .expect("evidence json");
    let evidence_arg = format!("@{}", evidence.display());
    let output = agents_with_config(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-E",
            &evidence_arg,
            "-f",
            "json",
        ],
        "agents:\n  evidence_link_hosts: [docs.example.test]\n",
    );
    assert_success(&output);
    assert_eq!(
        json(&output)["agent_note"]["evidence_links"][0]["url"],
        "https://docs.example.test/a"
    );
}

#[test]
fn relink_help_lists_sorted_options_with_short_aliases() {
    let output = bob_command()
        .args(["agents", "relink", "--help"])
        .output()
        .expect("help");
    assert_success(&output);
    let help = stdout(&output);
    assert!(help.contains("-L, --links-json"), "{help}");
    for option in ["--agent", "--bob-dir", "--format", "--help", "--links-json"]
    {
        assert!(help.contains(option), "missing {option}: {help}");
    }
}

#[test]
fn relink_long_help_has_no_diff_residue() {
    let output = bob_command()
        .args(["agents", "relink", "--help"])
        .output()
        .expect("help");
    assert_success(&output);
    let help = stdout(&output);
    assert!(!help.contains("+ "), "diff residue in relink help: {help}");
}

#[test]
fn update_records_the_return_and_replays_byte_identically() {
    let vault = vault("update");
    let evidence = vault.path().join("evidence.json");
    fs::write(&evidence, r##"{"evidence": ["abc1234", "#task [[x]]"]}"##)
        .expect("evidence");
    let evidence_arg = format!("@{}", evidence.display());
    let args = [
        "update",
        "-a",
        "bob-cli-k3",
        "-r",
        "run-7f3a",
        "-s",
        "review",
        "-o",
        "done",
        "-S",
        "Pictures copy into img/",
        "-v",
        "Run bob gkeep pull",
        "-E",
        evidence_arg.as_str(),
        "-f",
        "json",
    ];
    let output = agents(vault.path(), &args);
    assert_success(&output);
    let report = json(&output);
    assert_eq!(report["ok"], true);
    assert_eq!(report["path"], NOTE);
    assert_eq!(report["changed"], true);
    assert_eq!(report["stale_run"], false);
    assert_eq!(report["state_before"], "running");
    assert_eq!(report["state"], "review");
    assert_eq!(report["events_added"], 1);
    let note = &report["agent_note"];
    assert_eq!(note["ended_at"], "2026-12-14T19:05:00+00:00");
    assert_eq!(note["evidence"], 2);
    assert_eq!(
        note["evidence_items"],
        serde_json::json!(["abc1234", "\\#task \\[\\[x\\]\\]"])
    );

    let written = read(vault.path());
    assert!(written.contains("state: review\n"));
    assert!(
        written.contains("> [!success] ✓ Review · since 2026-12-14 19:05\n")
    );
    assert!(written.contains("- *2026-12-14 19:05* — review\n"));
    assert!(written.ends_with(
        "## Notes\n\n- *2026-12-14 18:40* — Bryan's own note stays put\n"
    ));

    // Replaying the same update writes nothing.
    let replay = agents(vault.path(), &args);
    assert_success(&replay);
    assert_eq!(json(&replay)["changed"], false);
    assert_eq!(read(vault.path()), written);

    let text = agents(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-s",
            "review",
        ],
    );
    assert_success(&text);
    assert!(
        stdout(&text)
            .contains(&format!("{NOTE} is already up to date (review)")),
        "{}",
        stdout(&text)
    );
}

#[test]
fn update_refuses_regression_reserved_states_and_damage() {
    let vault = vault("refuse");
    let review = agents(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-s",
            "failed",
        ],
    );
    assert_success(&review);
    let before = read(vault.path());

    let back = agents(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-s",
            "running",
            "-f",
            "json",
        ],
    );
    assert_eq!(back.status.code(), Some(2), "{}", format_output(&back));
    assert_eq!(json(&back)["error"]["code"], "state_regression");
    assert_eq!(json(&back)["path"], NOTE);

    let reserved = agents(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-s",
            "queued",
            "-f",
            "json",
        ],
    );
    assert_eq!(reserved.status.code(), Some(2));
    assert_eq!(json(&reserved)["error"]["code"], "reserved_state");
    assert_eq!(read(vault.path()), before);

    // An older run's report is appended without regressing state.
    let stale = agents(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-0001",
            "-s",
            "running",
            "-e",
            "late heartbeat",
            "-f",
            "json",
        ],
    );
    assert_success(&stale);
    let report = json(&stale);
    assert_eq!(report["stale_run"], true);
    assert_eq!(report["state"], "failed");
    assert!(read(vault.path())
        .contains("— older run run-0001 · running · late heartbeat\n"));

    write_note(
        vault.path(),
        NOTE,
        &RUNNING.replace("<!-- bob:agent:end -->\n", ""),
    );
    let damaged = agents(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-s",
            "review",
            "-f",
            "json",
        ],
    );
    assert_eq!(damaged.status.code(), Some(2));
    assert_eq!(json(&damaged)["error"]["code"], "agent_note_damaged");

    let invalid = vault.path().join("bad.json");
    fs::write(&invalid, "[1]").expect("bad evidence");
    let bad_evidence = agents(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-E",
            invalid.to_str().unwrap(),
            "-f",
            "json",
        ],
    );
    assert_eq!(bad_evidence.status.code(), Some(2));
    assert_eq!(json(&bad_evidence)["error"]["code"], "evidence_invalid");
}

#[test]
fn the_agents_folder_follows_config() {
    let vault = TempDir::new("bob-cli-agents-config");
    write_note(vault.path(), "bots/2026/bob-cli-k3.md", RUNNING);
    let config = vault.path().join("config.yml");
    fs::write(&config, "agents:\n  folder: bots\n").expect("config");
    let mut command = bob_command();
    command
        .args(["agents", "show", "-a", "bob-cli-k3", "-f", "json"])
        .env("BOB_DIR", vault.path())
        .env("BOB_CONFIG_FILE", &config);
    let output = command.output().expect("run");
    assert_success(&output);
    assert_eq!(
        json(&output)["agent_note"]["path"],
        "bots/2026/bob-cli-k3.md"
    );

    fs::write(&config, "agents:\n  folder: ../out\n").expect("config");
    let output = command.output().expect("run");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(json(&output)["error"]["code"], "config_invalid");
}

#[test]
fn update_help_lists_options_alphabetically_with_short_aliases() {
    let output = bob_command()
        .args(["agents", "update", "--help"])
        .output()
        .expect("help");
    assert_success(&output);
    let help = stdout(&output);
    let flags: Vec<&str> = help
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix('-'))
        .filter_map(|rest| rest.split(", --").nth(1))
        .map(|rest| rest.split_whitespace().next().unwrap_or(rest))
        .collect();
    let mut sorted = flags.clone();
    sorted.sort_unstable();
    assert_eq!(flags, sorted, "{help}");
    for flag in [
        "agent",
        "bob-dir",
        "contributions-json",
        "ended-at",
        "event",
        "evidence-json",
        "for-bead",
        "for-bead-state",
        "format",
        "gate-id",
        "help",
        "host",
        "host-artifacts",
        "host-commits",
        "host-outcome",
        "launched-at",
        "model",
        "next",
        "observed-at",
        "origin",
        "outcome",
        "progress",
        "project",
        "reason",
        "report-artifact",
        "request",
        "resume",
        "run",
        "size",
        "state",
        "summary",
        "task-block-changed",
        "task-changes-at",
        "task-changes-missed",
        "task-changes-read-at",
        "task-changes-reason",
        "task-changes-sent",
        "task-changes-state",
        "verify",
        "visibility",
    ] {
        assert!(flags.contains(&flag), "missing --{flag}: {help}");
    }
    // Dispatch states are advertised; `accepted` parses but is not.
    assert!(help.contains("review_thin"), "{help}");
    assert!(help.contains("queued"), "{help}");
    assert!(help.contains("closed_elsewhere"), "{help}");
    assert!(
        help.contains("needs --origin dispatch")
            || help.contains("need --origin dispatch"),
        "{help}"
    );
    assert!(!help.contains("accepted"), "{help}");
}

const REQUESTS_NOTE: &str = "---
type: \"[[area]]\"
sase_project: bob-cli
---
- [/] #task Fix images from Google Keep! #agent ^gkeep-images
  - The image should be rendered
- [?] #task Waiting on the importer #agent_plan [scheduled:: 2026-12-20] ^importer
- [ ] #task Not a request ^plain
- [-] #task Cancelled request #agent ^gone
";

fn requests_vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-requests-{tag}"));
    write_note(vault.path(), "work.md", REQUESTS_NOTE);
    vault
}

#[test]
fn requests_reads_the_linked_email_only_when_asked() {
    let vault = TempDir::new("bob-cli-agents-requests-mail");
    write_note(
        vault.path(),
        "work.md",
        "- [ ] #task Answer [[lantern-quote]] [[mail/2026/gone]] #agent ^mail\n\
         - [ ] #task Plain #agent ^plain\n",
    );
    write_note(
        vault.path(),
        "mail/2026/lantern-quote.md",
        "---\ntype: \"[[mail]]\"\ntitle: Lantern quote\nwho: Pat Example\n\
         updated: '2026-12-14T08:30:00+00:00'\n\
         gmail_thread_id: 00aa11bb22cc33dd\n---\n\n\
         Made-up \u{1b}[31mbody\n",
    );
    let ask = ["requests", "-t", "work:mail", "-f", "json"];
    let output = agents(vault.path(), &ask);
    assert_success(&output);
    assert!(!stdout(&output).contains("Made-up"));
    let plain = json(&output);
    assert_eq!(plain.get("mail"), None);
    assert_eq!(plain["request"]["flags"]["gmail"], true);

    let output = agents(vault.path(), &[&ask[..], &["--mail"]].concat());
    assert_success(&output);
    let mut report = json(&output);
    let mail = report.as_object_mut().expect("object").remove("mail");
    assert_eq!(report, plain, "--mail only adds a key");
    assert_eq!(
        mail,
        Some(serde_json::json!([
            {
                "path": "mail/2026/lantern-quote.md",
                "title": "Lantern quote",
                "sender": "Pat Example",
                "thread_id": "00aa11bb22cc33dd",
                "updated": "2026-12-14T08:30:00+00:00",
                "text": "Made-up \u{1b}[31mbody",
                "error": null,
            },
            {
                "path": "mail/2026/gone",
                "title": null,
                "sender": null,
                "thread_id": null,
                "updated": null,
                "text": null,
                "error": {
                    "code": "mail_note_missing",
                    "message": "mail/2026/gone matches no note",
                },
            },
        ]))
    );

    let output = agents(vault.path(), &["requests", "-t", "work:mail", "-m"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(
        text.ends_with(
            "Email 1 of 2\n  \
               title     Lantern quote\n  \
               sender    Pat Example\n  \
               updated   2026-12-14T08:30:00+00:00\n  \
               thread    00aa11bb22cc33dd\n  \
               note      mail/2026/lantern-quote.md\n  \
               │ Made-up [31mbody\n\
             Email 2 of 2\n  \
               note      mail/2026/gone\n  \
               error     mail/2026/gone matches no note\n"
        ),
        "{text}"
    );
    let output = agents(vault.path(), &["requests", "-t", "work:plain", "-m"]);
    assert!(stdout(&output).ends_with("This task links no email.\n"));

    for args in [
        &["requests", "--mail"][..],
        &["requests", "--mail", "-n", "work.md", "-l", "1"],
        &[
            "requests",
            "--mail",
            "-t",
            "work:mail",
            "-a",
            "1",
            "-e",
            "1a2b3c4d5e6f",
        ],
    ] {
        let output = agents(vault.path(), args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn requests_lists_live_tagged_tasks_and_writes_nothing() {
    let vault = requests_vault("list");
    let before =
        fs::read_to_string(vault.path().join("work.md")).expect("read");

    let output = agents(vault.path(), &["requests", "-f", "json"]);
    assert_success(&output);
    let value = json(&output);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 3);
    assert!(value["machines"]["current_host"].as_str().is_some());
    assert_eq!(value["count"], 2);
    assert_eq!(value["eligible"], 1);
    let requests = value["requests"].as_array().expect("requests");
    assert_eq!(requests[0]["locator"], "work.md#^gkeep-images");
    assert_eq!(requests[0]["lane"], "in_progress");
    assert_eq!(requests[0]["mode"], "agent");
    assert_eq!(requests[0]["sase_block"]["state"], "absent");
    assert_eq!(requests[0]["machine"]["source"], "default");
    assert_eq!(requests[0]["eligible"], true);
    assert_eq!(requests[0]["parent_chain"][0]["sase_project"], "bob-cli");
    assert_eq!(
        requests[0]["snapshot"]["notes"][0]["text"],
        "The image should be rendered"
    );
    assert_eq!(requests[1]["lane"], "blocked");
    assert_eq!(requests[1]["blocked_reason"], "date");
    assert_eq!(requests[1]["eligible"], false);
    assert_eq!(requests[1]["mode"], "agent_plan");

    let output = agents(vault.path(), &["requests"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.starts_with("2 requests · 1 eligible\n"), "{text}");
    assert!(text.contains("◑ in progress"), "{text}");
    assert!(text.contains("? blocked · date"), "{text}");
    assert!(!text.contains("Cancelled"), "{text}");

    let after = fs::read_to_string(vault.path().join("work.md")).expect("read");
    assert_eq!(before, after);
}

#[test]
fn requests_can_also_list_untagged_tasks_that_own_a_sase_block() {
    let vault = requests_vault("blocks");
    let args = ["requests", "--sase-blocks", "-f", "json"];
    let plain = agents(vault.path(), &["requests", "-f", "json"]);
    assert_success(&plain);
    let without_blocks = agents(vault.path(), &args);
    assert_success(&without_blocks);
    assert_eq!(json(&without_blocks), json(&plain));

    // The facts of the first runs are cached, so this also reads new ones.
    let note = REQUESTS_NOTE.replace(
        "Not a request ^plain\n",
        "Not a request ^plain\n  ```sase\n  Draft recipe\n  ```\n",
    );
    write_note(vault.path(), "work.md", &note);
    let output = agents(vault.path(), &args);
    assert_success(&output);
    let value = json(&output);
    assert_eq!(value["schema_version"], 3);
    assert_eq!(value["count"], 3);
    assert_eq!(value["eligible"], 2);
    let row = &value["requests"][2];
    assert_eq!(row["locator"], "work.md#^plain");
    assert_eq!(row["mode"], Value::Null);
    assert_eq!(row["sase_block"]["state"], "present");
    assert_eq!(row["sase_block"]["text"], "Draft recipe");

    let output = agents(vault.path(), &["requests", "-s"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(
        text.starts_with("3 tasks · 2 eligible · 1 untagged\n"),
        "{text}"
    );
    assert!(text.contains("Not a request"), "{text}");
    let output = agents(vault.path(), &["requests"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.starts_with("2 requests · 1 eligible\n"), "{text}");
    assert!(!text.contains("Not a request"), "{text}");

    write_note(vault.path(), "work.md", "- [ ] #task Plain ^plain\n");
    let output = agents(vault.path(), &["requests", "-s"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("none owns a sase block"), "{text}");

    // One task is one task, whatever it carries.
    for args in [
        &["-t", "work:plain"][..],
        &["-n", "work.md", "-l", "1"],
        &["-l", "1"],
        &["-m"],
        &["-a", "1", "-e", "1a2b3c4d5e6f"],
        &["-e", "1a2b3c4d5e6f"],
    ] {
        let args = [&["requests", "-s", "-f", "json"], args].concat();
        let output = agents(vault.path(), &args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            format_output(&output)
        );
    }
}

#[test]
fn requests_ignore_fenced_examples_and_find_the_following_task() {
    let vault = requests_vault("fences");
    let source = concat!(
        "```text\n- [ ] #task Trap #agent ^trap\n```\n",
        "- [ ] #task Broken #agent ^bad\n",
        "\t```sase\n\t- ```\n\t- [ ] #task Trap #agent ^next\n",
        "- [ ] #task Next #agent ^next\n",
        "\t```sase\n\t- ```\n\t- [ ] Hidden\n\t- **Fake**\n\t- ![[fake.png]]\n\t```\n",
        "\t- [ ] Real requirement\n",
        "\t- **Notes**\n\t\t- Real note",
    ).replace('\n', "\r\n");
    write_note(vault.path(), "work.md", &source);
    let output = agents(vault.path(), &["requests", "-f", "json"]);
    assert_success(&output);
    let value = json(&output);
    assert_eq!(value["count"], 2);
    let rows = &value["requests"];
    assert_eq!(rows[0]["locator"], "work.md#^bad");
    assert_eq!(rows[0]["sase_block"]["state"], "invalid");
    assert_eq!(
        rows[0]["sase_block"]["diagnostics"][0]["code"],
        "unclosed_sase_block"
    );
    assert_eq!(rows[1]["locator"], "work.md#^next");
    assert_eq!(rows[1]["sase_block"]["state"], "present");
    let snapshot = &rows[1]["snapshot"];
    assert_eq!(snapshot["reqs"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["reqs"][0]["text"], "Real requirement");
    assert_eq!(snapshot["notes"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["notes"][0]["text"], "Real note");
    assert_eq!(snapshot["images"], serde_json::json!([]));
    assert_eq!(
        fs::read_to_string(vault.path().join("work.md")).unwrap(),
        source
    );
}

#[test]
fn requests_task_reports_one_task_tagged_or_not() {
    let vault = requests_vault("task");
    let original =
        fs::read_to_string(vault.path().join("work.md")).expect("read");
    write_note(
        vault.path(),
        "work.md",
        &original.replace(
            "- [ ] #task Not a request ^plain\n",
            "- [ ] #task Not a request ^plain\n  ```sase\n  Draft recipe\n  ```\n",
        ),
    );
    let output = agents(
        vault.path(),
        &["requests", "-t", "work:plain", "-f", "json"],
    );
    assert_success(&output);
    let value = json(&output);
    assert_eq!(value["schema_version"], 3);
    assert_eq!(value["request"]["locator"], "work.md#^plain");
    assert_eq!(value["request"]["mode"], Value::Null);
    assert_eq!(value["request"]["sase_block"]["state"], "present");
    assert_eq!(value["request"]["sase_block"]["text"], "Draft recipe");
    assert_eq!(value["request"]["snapshot"]["title"], "Not a request");

    let line = agents(
        vault.path(),
        &["requests", "-n", "work.md", "-l", "8", "-f", "json"],
    );
    assert_success(&line);
    assert_eq!(json(&line)["schema_version"], 3);
    assert_eq!(json(&line)["request"]["sase_block"]["state"], "present");
    assert_eq!(json(&line)["request"]["sase_block"]["text"], "Draft recipe");

    let output = agents(
        vault.path(),
        &["requests", "--task", "[[work#^gkeep-images]]"],
    );
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.starts_with("work.md#^gkeep-images\n"), "{text}");
    assert!(text.contains("Fix images from Google Keep!"), "{text}");
    assert!(text.contains("work (area, sase_project bob-cli)"), "{text}");

    let output =
        agents(vault.path(), &["requests", "-t", "work:nope", "-f", "json"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(json(&output)["schema_version"], 3);
    assert_eq!(json(&output)["error"]["code"], "task_not_found");

    let output = agents(vault.path(), &["requests", "-t", "nonsense"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("not a task locator"));
}

#[test]
fn requests_image_export_is_writer_pinned_guarded_and_separate_from_snapshot() {
    let vault = requests_vault("image-export");
    write_note(
        vault.path(),
        "work.md",
        "- [/] #task Fix ![[img/task.png|400]] #agent ^gkeep-images\n\
         \t```sase\n\
         \t![secret](img/sibling.png)\n\
         \t```\n\
         \t- note ![[img/task.png]]\n\
         - [ ] #task Sibling ![[img/sibling.png]] ^sibling\n",
    );
    write_note(vault.path(), "img/task.png", "synthetic task image");
    write_note(vault.path(), "img/sibling.png", "synthetic sibling image");
    let listing = agents_with_config(
        vault.path(),
        &["requests", "-t", "work:gkeep-images", "-f", "json"],
        "agents: {}\n",
    );
    assert_success(&listing);
    assert_eq!(json(&listing)["schema_version"], 3);
    let request = json(&listing)["request"].clone();
    let digest = request["digest"].as_str().expect("request digest");
    assert_eq!(
        request["snapshot"]["images"],
        serde_json::json!(["img/task.png"])
    );
    assert_eq!(request["sase_block"]["state"], "present");
    assert_eq!(request["sase_block"]["text"], "![secret](img/sibling.png)");

    let wrong_format = agents_with_config(
        vault.path(),
        &[
            "requests",
            "-t",
            "work:gkeep-images",
            "-i",
            "1",
            "-e",
            digest,
        ],
        "agents: {}\n",
    );
    assert_eq!(wrong_format.status.code(), Some(2));
    assert!(
        stderr(&wrong_format).contains("--image-index requires --format json")
    );

    let no_writer = agents_with_config(
        vault.path(),
        &[
            "requests",
            "-t",
            "work:gkeep-images",
            "-f",
            "json",
            "-i",
            "1",
            "-e",
            digest,
        ],
        "agents:\n  folder: agents\n",
    );
    assert_eq!(no_writer.status.code(), Some(2));
    assert_eq!(json(&no_writer)["schema_version"], 3);
    assert_eq!(json(&no_writer)["error"]["code"], "not_writer");

    let exported = agents_with_config(
        vault.path(),
        &[
            "requests",
            "-t",
            "work:gkeep-images",
            "-f",
            "json",
            "-i",
            "1",
            "-e",
            digest,
        ],
        "agents:\n  folder: agents\n  writer: bob-image-test\n",
    );
    assert_success(&exported);
    let value = json(&exported);
    assert_eq!(value["schema_version"], 3);
    assert_eq!(value["request"]["digest"], digest);
    assert_eq!(value["image"]["index"], 1);
    assert_eq!(value["image"]["note"], "work.md");
    assert_eq!(value["image"]["size"], "synthetic task image".len());
    assert_eq!(value["image"]["positions"].as_array().unwrap().len(), 2);
    assert!(value["image"]["base64"].as_str().is_some());
    assert!(value["request"]["snapshot"]["images"].is_array());

    let original =
        fs::read_to_string(vault.path().join("work.md")).expect("read");
    let changed = original
        .replace("![secret](img/sibling.png)", "![secret](img/sibling.png) ");
    write_note(vault.path(), "work.md", &changed);
    let stale_recipe = agents_with_config(
        vault.path(),
        &[
            "requests",
            "-t",
            "work:gkeep-images",
            "-f",
            "json",
            "-i",
            "1",
            "-e",
            digest,
        ],
        "agents:\n  folder: agents\n  writer: bob-image-test\n",
    );
    assert_eq!(stale_recipe.status.code(), Some(3));
    assert_eq!(json(&stale_recipe)["schema_version"], 3);
    assert_eq!(json(&stale_recipe)["error"]["code"], "digest_mismatch");

    let stale = agents_with_config(
        vault.path(),
        &[
            "requests",
            "-t",
            "work:gkeep-images",
            "-f",
            "json",
            "-i",
            "1",
            "-e",
            "000000000000",
        ],
        "agents:\n  writer: bob-image-test\n",
    );
    assert_eq!(stale.status.code(), Some(3));
    assert_eq!(json(&stale)["schema_version"], 3);
    assert_eq!(json(&stale)["error"]["code"], "digest_mismatch");
}

#[test]
fn requests_report_machine_owner_and_foreign_dispatch_writes_refuse() {
    let vault = requests_vault("machine-owner");
    let source = REQUESTS_NOTE.replace(
        "- [/] #task Fix images from Google Keep! #agent ^gkeep-images",
        "- [/] #task Fix images from Google Keep! #agent ^gkeep-images\n  ```sase @apollo\n  #plan\n  ```",
    );
    write_note(vault.path(), "work.md", &source);
    let config = concat!(
        "agents:\n",
        "  writer: bob-image-test\n",
        "  machines:\n",
        "    - name: bob-image-test\n",
        "      label: default\n",
        "      color: blue\n",
        "    - name: apollo\n",
        "      label: apollo\n",
        "      color: orange\n",
    );
    let request = agents_with_config(
        vault.path(),
        &["requests", "-t", "work:gkeep-images", "-f", "json"],
        config,
    );
    assert_success(&request);
    let value = json(&request);
    assert_eq!(value["schema_version"], 3);
    assert_eq!(value["machines"]["default"], "bob-image-test");
    assert_eq!(value["machines"]["configured"][1], "apollo");
    assert_eq!(value["request"]["sase_block"]["state"], "present");
    assert_eq!(value["request"]["machine"]["name"], "apollo");
    assert_eq!(value["request"]["machine"]["source"], "block");
    assert_eq!(value["request"]["machine"]["known"], true);
    assert_eq!(value["request"]["machine"]["owner"], "apollo");
    assert_eq!(value["request"]["machine"]["owned"], false);

    let before = fs::read_to_string(vault.path().join("work.md")).unwrap();
    let refused = agents_with_config(
        vault.path(),
        &[
            "refuse",
            "-t",
            "work:gkeep-images",
            "-r",
            "wrong machine",
            "-F",
            "run on the owner",
            "-o",
            "dispatch",
            "-f",
            "json",
        ],
        config,
    );
    assert_eq!(refused.status.code(), Some(2));
    assert_eq!(json(&refused)["error"]["code"], "wrong_machine");
    assert!(json(&refused)["error"]["message"]
        .as_str()
        .unwrap()
        .contains("apollo"));
    assert_eq!(
        fs::read_to_string(vault.path().join("work.md")).unwrap(),
        before
    );
}

#[test]
fn requests_attachment_export_requires_one_index_digest_writer_and_json() {
    let vault = requests_vault("attachment-export");
    let root = vault.path();
    write_note(
        root,
        "work.md",
        concat!(
            "- [ ] #task Video #agent ^demo\n",
            "  - ![[vid/demo.mp4|400]]\n",
            "  - ![[unavailable.mov]]\n",
        ),
    );
    write_note(root, "vid/demo.mp4", "frame");
    let writer = "agents:\n  writer: bob-image-test\n";
    let read = |args: &[&str], config| agents_with_config(root, args, config);
    // `machine` depends on the config, so list with the one the export uses.
    let listed = read(&["requests", "-t", "work:demo", "-f", "json"], writer);
    assert_success(&listed);
    let listing = json(&listed);
    let request = &listing["request"];
    let digest = request["digest"].as_str().unwrap();
    assert_eq!(request["snapshot"]["images"], serde_json::json!([]));
    assert!(!stdout(&listed).contains("base64"));

    for args in [
        &["requests", "-a", "1", "-e", digest, "-f", "json"][..],
        &["requests", "-t", "work:demo", "-a", "1", "-f", "json"],
        &["requests", "-t", "work:demo", "-e", digest, "-f", "json"],
        &[
            "requests",
            "-t",
            "work:demo",
            "-a",
            "1",
            "-i",
            "1",
            "-e",
            digest,
            "-f",
            "json",
        ],
    ] {
        let output = read(args, writer);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(!stdout(&output).contains("base64"));
    }
    let text = read(
        &["requests", "-t", "work:demo", "-a", "1", "-e", digest],
        writer,
    );
    assert_eq!(text.status.code(), Some(2));
    assert!(stderr(&text).contains("--attachment-index requires --format json"));

    let export = |flag: &str, index: &str, expect: &str, config| {
        read(
            &[
                "requests",
                "-t",
                "work:demo",
                "-f",
                "json",
                flag,
                index,
                "-e",
                expect,
            ],
            config,
        )
    };
    for (index, expect, config, exit, code) in [
        ("1", digest, "agents: {}\n", 2, "not_writer"),
        (
            "1",
            digest,
            "agents:\n  writer: different\n",
            2,
            "not_writer",
        ),
        ("0", digest, writer, 2, "attachment_index_invalid"),
        ("2", digest, writer, 2, "attachment_not_found"),
        ("1", "000000000000", writer, 3, "digest_mismatch"),
    ] {
        let refused = export("-a", index, expect, config);
        assert_eq!(refused.status.code(), Some(exit), "{code}");
        assert_eq!(json(&refused)["schema_version"], 3);
        assert_eq!(json(&refused)["error"]["code"], code);
        assert!(!stdout(&refused).contains("base64"));
    }
    let exported = export("--attachment-index", "1", digest, writer);
    assert_success(&exported);
    let payload = json(&exported);
    assert_eq!(payload["schema_version"], 3);
    assert_eq!(&payload["request"], request);
    assert!(payload.get("image").is_none());
    assert_eq!(payload["attachment"]["kind"], "video");
    assert_eq!(payload["attachment"]["ext"], "mp4");
    assert_eq!(payload["attachment"]["base64"], "ZnJhbWU=");
    assert_eq!(payload, json(&export("-a", "1", digest, writer)));
}

#[test]
fn requests_detail_labels_a_req_birth_minute_from_today() {
    let vault = TempDir::new("bob-cli-agents-requests-req-birth");
    write_note(
        vault.path(),
        "work.md",
        concat!(
            "- [ ] #task Ship it #agent ^ship\n",
            "  - [ ] Handles empty input\n",
            "  - [ ] Handles CRLF [created_at:: 2026-12-12T09:05] ^crlf\n",
            "  - [-] Handles BOM [created_at:: 2026-12-14T18:40]\n",
        ),
    );
    let output = agents(vault.path(), &["requests", "-t", "work:ship"]);
    assert_success(&output);
    let text = stdout(&output);
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    assert!(lines.contains(&"1. Handles empty input"), "{text}");
    assert!(lines.contains(&"2. Handles CRLF + Dec 12"), "{text}");
    assert!(
        lines.contains(&"3. Handles BOM + 18:40 (dropped)"),
        "{text}"
    );
    assert!(!text.contains("created_at"), "{text}");
}

#[test]
fn requests_show_the_todo_count_beside_the_task() {
    let vault = TempDir::new("bob-cli-agents-requests-todos");
    write_note(
        vault.path(),
        "work.md",
        "- [ ] #task Ship it #agent ^ship\n\t- TODO: pick a host\n\t- [ ] TODO\n\
         - [ ] #task Clean #agent ^clean\n",
    );
    let output = agents(vault.path(), &["requests"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("Ship it  TODO 2  work.md#^ship"), "{text}");
    assert!(text.contains("Clean  work.md#^clean"), "{text}");

    let output = agents(vault.path(), &["requests", "-t", "work:ship"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("Ship it  TODO 2\n"), "{text}");
    assert!(
        text.contains("TODOs\n  line 2 TODO: pick a host\n  line 3 TODO\n"),
        "{text}"
    );

    let output = agents(vault.path(), &["requests", "-f", "json"]);
    assert_success(&output);
    let value = json(&output);
    assert_eq!(value["schema_version"], 3);
    assert_eq!(value["requests"][0]["todo_count"], 2);
    assert_eq!(value["requests"][0]["todos"][0]["text"], "pick a host");
    assert_eq!(value["requests"][1]["todos"], serde_json::json!([]));
}

#[test]
fn requests_detail_lists_agent_instructions_broadest_note_first() {
    let vault = TempDir::new("bob-cli-agents-requests-instructions");
    write_note(
        vault.path(),
        "dev.md",
        "---\ntype: \"[[area]]\"\nagent_instructions:\n  \
           - Check the relevant tests first.\n---\n",
    );
    write_note(
        vault.path(),
        "sase_bob.md",
        "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\n\
         agent_instructions:\n  - \"Run #plan, then read [[dev]].\"\n  \
           - Keep it short.\n---\n- [ ] #task Ship it #agent ^ship\n",
    );
    write_note(
        vault.path(),
        "broken.md",
        "---\ntype: \"[[project]]\"\nparent: \"[[sase_bob]]\"\n\
         agent_instructions:\n  - Note: explore\n---\n\
         - [ ] #task Wait #agent ^wait\n",
    );
    write_note(
        vault.path(),
        "plain.md",
        "---\ntype: \"[[area]]\"\n---\n- [ ] #task Plain #agent ^plain\n",
    );
    let inherited = "Instructions\n  From dev:\n  \
         - Check the relevant tests first.\n  From sase_bob:\n  \
         - Run #plan, then read [[dev]].\n  - Keep it short.\n";
    let output = agents(vault.path(), &["requests", "-t", "sase_bob:ship"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.ends_with(inherited), "{text}");

    let output = agents(vault.path(), &["requests", "-t", "broken:wait"]);
    assert_success(&output);
    let text = stdout(&output);
    let broken = "  From broken:\n  \
         warning: line 5: item 1 is a mapping, not text\n";
    assert!(text.ends_with(&format!("{inherited}{broken}")), "{text}");

    let output = agents(vault.path(), &["requests", "-t", "plain:plain"]);
    assert_success(&output);
    assert!(!stdout(&output).contains("Instructions"));

    let output = agents(vault.path(), &["requests", "-f", "json"]);
    assert_success(&output);
    let value = json(&output);
    assert_eq!(value["schema_version"], 3);
    assert_eq!(value["count"], 3);
    let chain = &value["requests"][0]["parent_chain"];
    assert_eq!(chain[0]["agent_instructions"]["state"], "invalid");
    assert_eq!(chain[1]["agent_instructions"]["state"], "present");
    assert_eq!(
        value["requests"][1]["parent_chain"][0].get("agent_instructions"),
        None
    );
}

#[test]
fn requests_is_empty_without_tagged_tasks() {
    let vault = TempDir::new("bob-cli-agents-requests-empty");
    write_note(vault.path(), "work.md", "- [ ] #task Untagged ^plain\n");
    let output = agents(vault.path(), &["requests", "-f", "json"]);
    assert_success(&output);
    let value = json(&output);
    assert_eq!(value["count"], 0);
    assert_eq!(value["requests"], serde_json::json!([]));
    let output = agents(vault.path(), &["requests"]);
    assert!(stdout(&output).starts_with("No agent requests"));
}

const WAITS_NOTE: &str = "\
- [/] #task Fix the parser [[agents/2026/k1|🤖 k1]] ^fix
- [x] #task Fix the lexer ^lex
- [ ] #task Write the docs #agent ^docs
\t- 🪢 **LINKS:** starts after [[#^fix]] • starts after [[#^lex]]
- [ ] #task Write the post #agent ^post
";
const WAITS_CONFIG: &str = "\
agents: {writer: bob-image-test}
relations:
  successor_labels: [starts after]
  agent_wait_labels: [starts after]
";

fn waits_vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-waits-{tag}"));
    write_note(vault.path(), "work.md", WAITS_NOTE);
    write_note(
        vault.path(),
        "agents/2026/k1.md",
        "---\nagent: k1\nrun: run-k1\nstate: failed\nevidence: 0\n---\n",
    );
    vault
}

/// The parser's agent failed, and the lexer is checked off.
fn waits_for_docs() -> Value {
    serde_json::json!([
        {
            "label": "starts after",
            "state": "needs_you",
            "reason": "agent_failed",
            "locator": "work.md#^fix",
            "title": "Fix the parser",
            "through": [],
        },
        {
            "label": "starts after",
            "state": "finished",
            "reason": "task_done",
            "locator": "work.md#^lex",
            "title": "Fix the lexer",
            "through": [],
        },
    ])
}

/// A version 3 answer has the new list and nothing else.
#[test]
fn requests_without_a_wait_label_stay_at_version_3() {
    let vault = waits_vault("off");
    let list = ["requests", "-f", "json"];
    let one = ["requests", "-t", "work:docs", "-f", "json"];
    for config in ["agents: {}\n", "relations: {agent_wait_labels: []}\n"] {
        for args in [&list[..], &one] {
            let output = agents_with_config(vault.path(), args, config);
            assert_success(&output);
            let value = json(&output);
            assert_eq!(value["schema_version"], 3);
            assert_eq!(value["agent_wait_labels"], serde_json::json!([]));
            assert!(!stdout(&output).contains("waits_for"));
        }
        let output = agents_with_config(vault.path(), &["requests"], config);
        assert_success(&output);
        assert!(!stdout(&output).contains('⧗'), "{}", stdout(&output));
    }
}

#[test]
fn requests_with_a_wait_label_say_what_each_task_waits_for() {
    let vault = waits_vault("on");
    let run = |args: &[&str]| {
        let output = agents_with_config(vault.path(), args, WAITS_CONFIG);
        assert_success(&output);
        output
    };
    let value = json(&run(&["requests", "-f", "json"]));
    assert_eq!(value["schema_version"], 4);
    assert_eq!(
        value["agent_wait_labels"],
        serde_json::json!(["starts after"])
    );
    // Waiting changes neither what is eligible nor the digests.
    assert_eq!(value["count"], 2);
    assert_eq!(value["eligible"], 2);
    let docs = &value["requests"][0];
    assert_eq!(docs["waits_for"], waits_for_docs());
    assert_eq!(value["requests"][1]["waits_for"], serde_json::json!([]));
    let without = json(&agents_with_config(
        vault.path(),
        &["requests", "-f", "json"],
        "agents: {writer: bob-image-test}\n",
    ));
    let mut same = docs.clone();
    same.as_object_mut().unwrap().remove("waits_for");
    assert_eq!(same, without["requests"][0]);

    for args in [
        &["requests", "-t", "work:docs", "-f", "json"][..],
        &["requests", "-t", "work:docs", "-m", "-f", "json"],
        &["requests", "-n", "work.md", "-l", "3", "-f", "json"],
    ] {
        let value = json(&run(args));
        assert_eq!(value["schema_version"], 4, "{args:?}");
        assert_eq!(value["request"]["waits_for"], waits_for_docs(), "{args:?}");
    }
    let missing = agents_with_config(
        vault.path(),
        &["requests", "-t", "work:nope", "-f", "json"],
        WAITS_CONFIG,
    );
    assert_eq!(missing.status.code(), Some(2));
    assert_eq!(json(&missing)["schema_version"], 4);
}

#[test]
fn requests_text_shows_what_holds_a_task() {
    let vault = waits_vault("text");
    let run = |args: &[&str]| {
        let output = agents_with_config(vault.path(), args, WAITS_CONFIG);
        assert_success(&output);
        stdout(&output)
    };
    let text = run(&["requests"]);
    assert!(
        text.contains(
            "Write the docs  work.md#^docs  ⧗ after “Fix the parser” · \
             needs you\n"
        ),
        "{text}"
    );
    assert!(text.contains("Write the post  work.md#^post\n"), "{text}");

    let text = run(&["requests", "-t", "work:docs"]);
    assert!(
        text.contains(
            "Will run on bob-image-test (default machine) after \
             “Fix the parser” lands\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "Waits for\n  ⧗ starts after “Fix the parser” (work.md#^fix) · \
             Its agent failed · Check it off to start this agent anyway\n"
        ),
        "{text}"
    );
    assert!(!text.contains("Fix the lexer"), "{text}");

    // With color on, the starts hint prints dimmed next to the reason.
    let config_path = vault.path().join("bob-config.yml");
    let colored = bob_command()
        .args(["agents", "requests", "-t", "work:docs"])
        .env("BOB_DIR", vault.path())
        .env("BOB_CONFIG_FILE", &config_path)
        .env("HOSTNAME", "bob-image-test")
        .env("BOB_NOW", "2026-12-14 19:05")
        .env("TZ", "UTC")
        .env_remove("NO_COLOR")
        .env("CLICOLOR_FORCE", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault.path().join("vault.lock"))
        .output()
        .expect("run colored bob agents requests");
    assert_success(&colored);
    let colored_text = stdout(&colored);
    assert!(
        colored_text.contains(
            "Its agent failed\u{1b}[2m · Check it off to start this agent \
             anyway\u{1b}[0m\n"
        ),
        "{colored_text}"
    );

    // Refused waits omit any starts hint because the link must be fixed first.
    write_note(
        vault.path(),
        "work.md",
        &WAITS_NOTE.replace(
            "- [/] #task Fix the parser",
            "- [-] #task Fix the parser",
        ),
    );
    let refused = run(&["requests", "-t", "work:docs"]);
    assert!(
        refused.contains(
            "Waits for\n  ⧗ starts after “Fix the parser” (work.md#^fix) · \
             It was canceled\n"
        ),
        "{refused}"
    );
}

/// A task that waits with `sase @auto` has no machine to name yet.
#[test]
fn requests_say_that_bob_picks_the_machine_of_an_auto_task() {
    let vault = waits_vault("auto");
    let post = "- [ ] #task Write the post";
    let auto = format!("\t```sase @auto\n\t#plan\n\t```\n{post}");
    write_note(vault.path(), "work.md", &WAITS_NOTE.replace(post, &auto));
    let run = |args: &[&str]| {
        let output = agents_with_config(vault.path(), args, WAITS_CONFIG);
        assert_success(&output);
        output
    };
    let text = stdout(&run(&["requests", "-t", "work:docs"]));
    assert!(
        text.contains("Bob will pick a machine after “Fix the parser” lands\n"),
        "{text}"
    );
    let listed = json(&run(&["requests", "-f", "json"]));
    assert_eq!(
        listed["requests"][0]["machine"],
        serde_json::json!({
            "name": "auto",
            "source": "block",
            "known": false,
            "auto": true,
            "owner": "bob-image-test",
            "owned": true,
        })
    );
    assert!(listed["requests"][1]["machine"].get("auto").is_none());
}

/// A read of a file has the same version as the record beside it.
#[test]
fn requests_file_reads_say_what_the_task_waits_for() {
    let vault = waits_vault("files");
    let note = WAITS_NOTE.replace("the docs", "the docs ![[a.png]]");
    write_note(vault.path(), "work.md", &note);
    write_note(vault.path(), "a.png", "synthetic image");
    let run = |args: &[&str]| {
        let output = agents_with_config(vault.path(), args, WAITS_CONFIG);
        assert_success(&output);
        json(&output)
    };
    let one = run(&["requests", "-t", "work:docs", "-f", "json"]);
    let digest = one["request"]["digest"].as_str().unwrap();
    for flag in ["-a", "-i"] {
        let value = run(&[
            "requests",
            "-t",
            "work:docs",
            "-f",
            "json",
            flag,
            "1",
            "-e",
            digest,
        ]);
        assert_eq!(value["schema_version"], 4);
        assert_eq!(value["request"], one["request"]);
    }
}

/// Losing an entry would start an agent early, so nothing is answered at all.
#[test]
fn requests_refuse_a_wait_list_that_lost_an_entry() {
    let vault = waits_vault("invalid");
    for (lists, named) in [
        ("agent_wait_labels: starts after", "agent_wait_labels"),
        ("agent_wait_labels: [starts after, 7]", "entry 2"),
        (
            "{agent_wait_labels: [starts after], cancel_labels: [starts after]}",
            "starts after",
        ),
    ] {
        let lists = lists.trim_matches(['{', '}']);
        let config = format!("relations: {{{lists}}}\n");
        let run = |args: &[&str]| {
            agents_with_config(vault.path(), args, &config)
        };
        let output = run(&["requests", "-f", "json"]);
        assert_eq!(output.status.code(), Some(2), "{lists}");
        let value = json(&output);
        assert_eq!(value["ok"], false);
        assert_eq!(value["schema_version"], 3);
        assert_eq!(value["error"]["code"], "agent_wait_labels_invalid");
        let message = value["error"]["message"].as_str().unwrap();
        assert!(message.contains(named), "{message}");

        for args in [&["requests"][..], &["requests", "-t", "work:docs"]] {
            let output = run(args);
            assert_eq!(output.status.code(), Some(2), "{lists}");
            assert!(stderr(&output).contains(named), "{}", stderr(&output));
            assert_eq!(stdout(&output), "");
        }
        // Nothing else depends on the list.
        assert_success(&run(&["list"]));
    }
}

#[test]
fn requests_help_lists_options_alphabetically_with_short_aliases() {
    let output = bob_command()
        .args(["agents", "requests", "--help"])
        .output()
        .expect("help");
    assert_success(&output);
    let help = stdout(&output);
    let flags: Vec<&str> = help
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix('-'))
        .filter_map(|rest| rest.split(", --").nth(1))
        .map(|rest| rest.split_whitespace().next().unwrap_or(rest))
        .collect();
    assert_eq!(
        flags,
        [
            "attachment-index",
            "bob-dir",
            "expect",
            "format",
            "help",
            "image-index",
            "line",
            "mail",
            "note",
            "sase-blocks",
            "task"
        ],
        "{help}"
    );
    assert!(help.contains("#agent_research"), "{help}");
    assert!(help.contains("retired"), "{help}");
    assert!(help.contains("-a, --attachment-index"), "{help}");
    assert!(help.contains("-i, --image-index"), "{help}");
    assert!(help.contains("-e, --expect"), "{help}");
    assert!(help.contains("relations.agent_wait_labels"), "{help}");
}

#[test]
fn requests_report_a_second_place_retired_tag_as_the_mode() {
    let vault = requests_vault("mixed");
    write_note(
        vault.path(),
        "mixed.md",
        "---\ntype: \"[[area]]\"\n---\n\
- [ ] #task Agent then plan #agent #agent_plan ^ap\n\
\t```sase\n\
\t#plan\n\
\t```\n\
- [ ] #task Plan then agent #agent_plan #agent ^pa\n\
- [ ] #task Agent then research #agent #agent_research ^ar\n\
- [ ] #task Research then agent #agent_research #agent ^ra\n",
    );
    let output =
        agents(vault.path(), &["requests", "-t", "mixed:ap", "-f", "json"]);
    assert_success(&output);
    let value = json(&output);
    assert_eq!(value["request"]["mode"], "agent_plan");
    assert_eq!(value["request"]["sase_block"]["state"], "present");
    assert_eq!(value["request"]["sase_block"]["text"], "#plan");

    let plan_first =
        agents(vault.path(), &["requests", "-t", "mixed:pa", "-f", "json"]);
    assert_success(&plan_first);
    assert_eq!(json(&plan_first)["request"]["mode"], "agent_plan");

    let research_second =
        agents(vault.path(), &["requests", "-t", "mixed:ar", "-f", "json"]);
    assert_success(&research_second);
    assert_eq!(json(&research_second)["request"]["mode"], "agent_research");

    let research_first =
        agents(vault.path(), &["requests", "-t", "mixed:ra", "-f", "json"]);
    assert_success(&research_first);
    assert_eq!(json(&research_first)["request"]["mode"], "agent_research");
}

// ---------------------------------------------------------------- bind

const WORK: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [ ] #task Fix images from Google Keep! #agent ^gkeep-images
  - The image should be rendered (like `%c` does) and `Z` should work on that line!
- [ ] #task Untouched neighbor ^neighbor
";

/// The plugins-off Markdown the epic plan shows after one bind.
const BOUND: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [/] #task Fix images from Google Keep! [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] ^gkeep-images
  - The image should be rendered (like `%c` does) and `Z` should work on that line!
  - 🛠️ **WORK LOG**
    - *2026-12-14 19:05* — 🤖 bob-cli-k3 picked up on athena
- [ ] #task Untouched neighbor ^neighbor
";

const BIND_ARGS: &[&str] = &[
    "bind",
    "-t",
    "work:gkeep-images",
    "-a",
    "bob-cli-k3",
    "-r",
    "run-7f3a",
    "-H",
    "athena",
    "-M",
    "opus",
    "-p",
    "bob-cli",
];

fn bind_vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-bind-{tag}"));
    write_note(vault.path(), "work.md", WORK);
    vault
}

fn task_command(vault: &Path, args: &[&str]) -> std::process::Output {
    let home = vault.join(".home");
    fs::create_dir_all(&home).expect("home");
    let mut command = bob_command();
    command
        .arg("task")
        .args(args)
        .env("BOB_DIR", vault)
        .env("HOME", home)
        .env("BOB_NOW", "2026-12-14 19:30")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault.join("vault.lock"))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault.join(".vault-sync.json"))
        .env("XDG_STATE_HOME", vault.join(".state"));
    command.output().expect("run bob task")
}

#[test]
fn bind_writes_the_task_line_once_and_replays_byte_identically() {
    let vault = bind_vault("write");
    let mut args = BIND_ARGS.to_vec();
    args.extend(["-f", "json"]);
    let output = agents(vault.path(), &args);
    assert_success(&output);
    let payload = json(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["path"], "work.md");
    assert_eq!(payload["task"], "work.md#^gkeep-images");
    assert_eq!(payload["line"], 7);
    assert_eq!(payload["block_id"], "gkeep-images");
    assert_eq!(payload["block_id_minted"], false);
    assert_eq!(payload["task_link"], "[[work#^gkeep-images]]");
    assert_eq!(payload["lane_before"], "ready");
    assert_eq!(payload["lane"], "in_progress");
    assert_eq!(payload["lane_raised"], true);
    assert_eq!(payload["link"], "[[agents/2026/bob-cli-k3|🤖 bob-cli-k3]]");
    assert_eq!(payload["consumed_tags"], serde_json::json!(["#agent"]));
    assert!(payload["replaced"].is_null());
    assert_eq!(
        payload["work_log"],
        "*2026-12-14 19:05* — 🤖 bob-cli-k3 picked up on athena"
    );
    assert_eq!(payload["note_created"], true);
    let agent_note = &payload["agent_note"];
    assert_eq!(agent_note["stem"], "bob-cli-k3");
    assert_eq!(agent_note["path"], "agents/2026/bob-cli-k3.md");
    assert_eq!(agent_note["agent"], "bob-cli-k3");
    assert_eq!(agent_note["run"], "run-7f3a");
    assert_eq!(agent_note["state"], "running");
    assert_eq!(agent_note["origin"], "bind");
    assert_eq!(agent_note["mode"], "direct");
    assert_eq!(agent_note["host"], "athena");
    assert_eq!(agent_note["model"], "opus");
    assert_eq!(agent_note["project"], "bob-cli");
    assert_eq!(agent_note["parent"], "[[work]]");
    assert_eq!(agent_note["task"], "[[work#^gkeep-images]]");
    let work = fs::read_to_string(vault.path().join("work.md")).expect("work");
    assert_eq!(work, BOUND);
    let note = read(vault.path());

    // The bound task's digest is the one `requests -t` reports.
    let request = agents(
        vault.path(),
        &["requests", "-t", "work:gkeep-images", "-f", "json"],
    );
    assert_success(&request);
    assert_eq!(json(&request)["request"]["digest"], payload["digest"]);

    // Replaying the same bind is a byte-identical no-op.
    let replay = agents(vault.path(), &args);
    assert_success(&replay);
    let replayed = json(&replay);
    assert_eq!(replayed["changed"], false);
    assert_eq!(replayed["note_created"], false);
    assert!(replayed["work_log"].is_null());
    assert_eq!(replayed["agent_note"]["stem"], "bob-cli-k3");
    assert_eq!(
        fs::read_to_string(vault.path().join("work.md")).expect("work"),
        BOUND
    );
    assert_eq!(read(vault.path()), note);

    // The new note is a normal agent note, and updates never touch the line.
    let show =
        agents(vault.path(), &["show", "-a", "bob-cli-k3", "-f", "json"]);
    assert_success(&show);
    let shown = json(&show);
    assert_eq!(shown["agent_note"]["state"], "running");
    assert_eq!(shown["agent_note"]["origin"], "bind");
    assert_eq!(shown["agent_note"]["task"], "[[work#^gkeep-images]]");
    let update = agents(
        vault.path(),
        &[
            "update",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-s",
            "review",
        ],
    );
    assert_success(&update);
    assert_eq!(
        fs::read_to_string(vault.path().join("work.md")).expect("work"),
        BOUND
    );

    let text = agents(vault.path(), BIND_ARGS);
    assert_success(&text);
    assert!(
        stdout(&text).contains("already links 🤖 bob-cli-k3"),
        "{}",
        format_output(&text)
    );
}

#[test]
fn bind_refuses_a_stale_digest_and_a_closed_task_without_writing() {
    let vault = bind_vault("refuse");
    let mut args = BIND_ARGS.to_vec();
    args.extend(["-e", "000000000000", "-f", "json"]);
    let output = agents(vault.path(), &args);
    assert_eq!(output.status.code(), Some(3), "{}", format_output(&output));
    let payload = json(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"]["code"], "digest_mismatch");
    assert_eq!(
        fs::read_to_string(vault.path().join("work.md")).expect("work"),
        WORK
    );
    assert!(!vault.path().join("agents").exists());

    write_note(
        vault.path(),
        "done.md",
        "- [x] #task Already done #agent ^finished\n",
    );
    let closed = agents(
        vault.path(),
        &["bind", "-t", "done:finished", "-a", "k3", "-f", "json"],
    );
    assert_eq!(closed.status.code(), Some(2), "{}", format_output(&closed));
    assert_eq!(json(&closed)["error"]["code"], "task_closed");
    assert!(!vault.path().join("agents").exists());

    let missing =
        agents(vault.path(), &["bind", "-t", "work:nope", "-a", "k3"]);
    assert_eq!(
        missing.status.code(),
        Some(2),
        "{}",
        format_output(&missing)
    );
    assert!(stderr(&missing).contains("no task with block ID ^nope"));
}

#[test]
fn bind_preserves_recipe_bytes_and_refuses_a_stale_recipe_digest() {
    let recipe = "  ```sase\n  +demo %m:@xlarge #plan\n  ```\n";
    let source = WORK.replace(
        "  - The image should be rendered (like `%c` does) and `Z` should work on that line!\n",
        &format!(
            "  - The image should be rendered (like `%c` does) and `Z` should work on that line!\n{recipe}"
        ),
    );

    let vault = bind_vault("sase-preserve");
    write_note(vault.path(), "work.md", &source);
    let bound = agents(vault.path(), BIND_ARGS);
    assert_success(&bound);
    let after = fs::read_to_string(vault.path().join("work.md")).expect("read");
    assert!(
        after.contains(recipe),
        "recipe bytes changed during bind: {after}"
    );
    let request = agents(
        vault.path(),
        &["requests", "-t", "work:gkeep-images", "-f", "json"],
    );
    assert_success(&request);
    assert_eq!(json(&request)["request"]["sase_block"]["state"], "present");
    assert_eq!(
        json(&request)["request"]["sase_block"]["text"],
        "+demo %m:@xlarge #plan"
    );

    let stale_vault = bind_vault("sase-stale");
    write_note(stale_vault.path(), "work.md", &source);
    let listing = agents(
        stale_vault.path(),
        &["requests", "-t", "work:gkeep-images", "-f", "json"],
    );
    assert_success(&listing);
    let listing_value = json(&listing);
    let old_digest =
        listing_value["request"]["digest"].as_str().expect("digest");
    let changed = source
        .replace("  +demo %m:@xlarge #plan\n", "  +demo %m:@xlarge #plan \n");
    write_note(stale_vault.path(), "work.md", &changed);
    let mut args = BIND_ARGS.to_vec();
    args.extend(["-e", old_digest, "-f", "json"]);
    let refused = agents(stale_vault.path(), &args);
    assert_eq!(refused.status.code(), Some(3));
    assert_eq!(json(&refused)["error"]["code"], "digest_mismatch");
    assert_eq!(
        fs::read_to_string(stale_vault.path().join("work.md")).expect("read"),
        changed
    );
    assert!(!stale_vault.path().join("agents").exists());
}

#[test]
fn the_bound_link_survives_move_merge_and_split() {
    let vault = bind_vault("move");
    write_note(
        vault.path(),
        "dest.md",
        "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n",
    );
    assert_success(&agents(vault.path(), BIND_ARGS));
    let link = "[[agents/2026/bob-cli-k3|🤖 bob-cli-k3]]";

    let moved = task_command(
        vault.path(),
        &["move", "-f", "json", "work", "dest", "-b", "gkeep-images"],
    );
    assert_success(&moved);
    let dest = fs::read_to_string(vault.path().join("dest.md")).expect("dest");
    assert!(
        dest.contains(&format!(
            "- [/] #task Fix images from Google Keep! {link} ^gkeep-images"
        )),
        "{dest}"
    );
    assert!(
        dest.contains("— 🤖 bob-cli-k3 picked up on athena"),
        "{dest}"
    );
    let note = read(vault.path());
    assert!(note.contains("[[dest#^gkeep-images]]"), "{note}");
    // A replay at the new home finds the link and changes nothing.
    let replay = agents(
        vault.path(),
        &[
            "bind",
            "-t",
            "dest:gkeep-images",
            "-a",
            "bob-cli-k3",
            "-r",
            "run-7f3a",
            "-f",
            "json",
        ],
    );
    assert_success(&replay);
    assert_eq!(json(&replay)["changed"], false);

    // Merging another task into the bound one keeps the bound line.
    write_note(
        vault.path(),
        "inbox.md",
        "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n- [ ] #task Bench task ^bench\n",
    );
    let merged = task_command(
        vault.path(),
        &["merge", "-o", "-i", "dest:gkeep-images", "inbox:bench"],
    );
    assert_success(&merged);
    let dest = fs::read_to_string(vault.path().join("dest.md")).expect("dest");
    assert!(
        dest.contains(&format!("Google Keep! {link} ^gkeep-images")),
        "{dest}"
    );
    assert!(dest.contains("Bench task"), "{dest}");

    // Splitting the bound task's note out into a task keeps the bound line.
    let split = task_command(
        vault.path(),
        &[
            "split",
            "-o",
            "dest:gkeep-images",
            "-m",
            "image should be rendered",
        ],
    );
    assert_success(&split);
    let dest = fs::read_to_string(vault.path().join("dest.md")).expect("dest");
    assert!(
        dest.contains(&format!("Google Keep! {link} ^gkeep-images")),
        "{dest}"
    );
    assert_eq!(dest.matches(link).count(), 1, "{dest}");
}

#[test]
fn copies_and_listed_titles_drop_the_agent_link_the_line_keeps_it() {
    let vault = bind_vault("copies");
    write_note(
        vault.path(),
        "inbox.md",
        "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n- [ ] #task Umbrella task ^umbrella\n",
    );
    assert_success(&agents(vault.path(), BIND_ARGS));
    let link = "[[agents/2026/bob-cli-k3|🤖 bob-cli-k3]]";

    // capture-tasks lists the bound task by its title alone.
    let listed = bob_command()
        .args(["capture-tasks", "-r", "work", "-f", "json"])
        .env("BOB_DIR", vault.path())
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob capture-tasks");
    assert_success(&listed);
    assert_eq!(
        json(&listed)["tasks"][0]["text"],
        "Fix images from Google Keep!"
    );

    // Merging the bound task copies its title into the target's
    // requirement without the link; the cancelled source line keeps it.
    let merged = task_command(
        vault.path(),
        &[
            "merge",
            "-o",
            "-f",
            "json",
            "-i",
            "inbox:umbrella",
            "work:gkeep-images",
        ],
    );
    assert_success(&merged);
    let inbox =
        fs::read_to_string(vault.path().join("inbox.md")).expect("inbox");
    assert!(
        inbox.contains(
            "- [ ] Fix images from Google Keep! [created_at:: 2026-12-14T19:30]\n"
        ),
        "{inbox}"
    );
    assert!(!inbox.contains("agents/2026"), "{inbox}");
    let work = fs::read_to_string(vault.path().join("work.md")).expect("work");
    assert!(
        work.contains(&format!(
            "- [-] #task Fix images from Google Keep! {link} "
        )),
        "{work}"
    );
    assert!(
        !stdout(&merged).contains("agents/2026"),
        "{}",
        stdout(&merged)
    );
}

/// `bob task archive` re-points a bound done task's agent note at the
/// archive, the way `bob task move` does; a replay is a no-op, and
/// `bob task restore` points it back at the live note.
#[test]
fn archive_and_restore_repoint_the_agent_note() {
    let vault = bind_vault("archive");
    assert_success(&agents(vault.path(), BIND_ARGS));
    let work_path = vault.path().join("work.md");
    let work = fs::read_to_string(&work_path).expect("work");
    fs::write(
        &work_path,
        work.replace(
            "- [/] #task Fix images from Google Keep! \
             [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] ^gkeep-images",
            "- [x] #task Fix images from Google Keep! \
             [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] \
             [completion:: 2026-11-30] ^gkeep-images",
        ),
    )
    .expect("close the bound task");
    let facts = |vault: &Path| {
        let note = read(vault);
        let field = |key: &str| {
            note.lines()
                .find_map(|line| line.strip_prefix(&format!("{key}: ")))
                .unwrap_or_default()
                .to_owned()
        };
        (field("parent"), field("task"))
    };

    let archived = task_command(vault.path(), &["archive", "-f", "json"]);
    assert_success(&archived);
    let report = json(&archived);
    assert_eq!(report["warnings"], serde_json::json!([]), "{report}");
    assert!(
        report["link_repairs"]["files"]
            .as_array()
            .expect("repair files")
            .iter()
            .any(|path| path == NOTE),
        "{report}"
    );
    let archive = fs::read_to_string(vault.path().join("done/work_done.md"))
        .expect("archive");
    assert!(archive.contains("[[agents/2026/bob-cli-k3|🤖 bob-cli-k3]]"));
    assert_eq!(
        facts(vault.path()),
        (
            "\"[[work_done]]\"".to_owned(),
            "\"[[work_done#^gkeep-images]]\"".to_owned()
        )
    );

    let note_before = read(vault.path());
    let replay = task_command(vault.path(), &["archive", "-f", "json"]);
    assert_success(&replay);
    assert_eq!(json(&replay)["exit"]["outcome"], "noop");
    assert_eq!(read(vault.path()), note_before);

    let restored = task_command(
        vault.path(),
        &[
            "restore",
            "-f",
            "json",
            "done/work_done",
            "-b",
            "gkeep-images",
        ],
    );
    assert_success(&restored);
    assert_eq!(
        facts(vault.path()),
        (
            "\"[[work]]\"".to_owned(),
            "\"[[work#^gkeep-images]]\"".to_owned()
        )
    );
}

#[test]
fn bind_help_lists_options_alphabetically_with_short_aliases() {
    let output = agents(Path::new("/nonexistent"), &["bind", "--help"]);
    assert_success(&output);
    let help = stdout(&output);
    let expected = [
        "-a, --agent",
        "-B, --bead",
        "-b, --bob-dir",
        "-e, --expect",
        "-f, --format",
        "-h, --help",
        "-H, --host",
        "-m, --mode",
        "-M, --model",
        "-o, --origin",
        "-p, --project",
        "-q, --request",
        "-r, --run",
        "-s, --state",
        "-t, --task",
    ];
    let mut previous = 0;
    for option in expected {
        let position = help
            .find(option)
            .unwrap_or_else(|| panic!("missing {option}:\n{help}"));
        assert!(position >= previous, "options out of order:\n{help}");
        previous = position;
    }
    assert!(help.contains("Exit codes:"), "{help}");
    assert!(help.contains("3  --expect"), "{help}");
    assert!(
        help.contains("retired_agent_tag") || help.contains("retired"),
        "{help}"
    );
    assert!(help.contains("consumes #agent"), "{help}");
}

#[test]
fn bind_refuses_a_retired_tag_in_either_order_and_writes_nothing() {
    for (line, tag) in [
        (
            "- [ ] #task Legacy plan #agent_plan ^mix\n\t```sase\n\t#plan\n\t```\n",
            "plan",
        ),
        (
            "- [ ] #task Mixed #agent #agent_research ^mix\n",
            "research-second",
        ),
        (
            "- [ ] #task Mixed #agent_plan #agent ^mix\n",
            "plan-first",
        ),
    ] {
        let vault = TempDir::new(&format!("bob-cli-agents-bind-retired-{tag}"));
        write_note(vault.path(), "work.md", line);
        let before = fs::read_to_string(vault.path().join("work.md")).expect("read");
        let output = agents(
            vault.path(),
            &[
                "bind",
                "-t",
                "work:mix",
                "-a",
                "k3",
                "-r",
                "r1",
                "-m",
                "direct",
                "-f",
                "json",
            ],
        );
        assert_eq!(output.status.code(), Some(2), "{tag}: {}", format_output(&output));
        let payload = json(&output);
        assert_eq!(payload["error"]["code"], "retired_agent_tag", "{tag}");
        let message = payload["error"]["message"].as_str().unwrap_or("");
        assert!(message.contains("retired"), "{tag}: {message}");
        assert!(!message.contains("Legacy"), "{tag}: leaked title: {message}");
        assert_eq!(
            fs::read_to_string(vault.path().join("work.md")).expect("reread"),
            before,
            "{tag}"
        );
        assert!(!vault.path().join("agents").exists(), "{tag}");
    }
}

// -------------------------------------------------------------- anchor

const TWINS: &str = "\
---
type: \"[[area]]\"
---
- [ ] #task Water the plants #agent
  - the ferns too
- [ ] #task Water the plants #agent
  - the ferns too
- [ ] #task Other ^other
";

/// Run `bob agents` as `host` with `config` as the Bob config file, plus
/// extra environment.
fn agents_on(
    vault: &Path,
    host: &str,
    config: &str,
    env: &[(&str, &str)],
    args: &[&str],
) -> std::process::Output {
    let config_path = vault.join(".bob-config.yml");
    fs::write(&config_path, config).expect("config");
    let mut command = bob_command();
    command
        .arg("agents")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_CONFIG_FILE", &config_path)
        .env("HOSTNAME", host)
        .env("BOB_NOW", "2026-12-14 19:05")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault.join("vault.lock"));
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run bob agents")
}

const PINNED: &str = "agents:\n  writer: athena\n";

/// The `anchor` arguments a bridge builds from one `requests` record.
fn anchor_args(record: &Value) -> Vec<String> {
    vec![
        "anchor".into(),
        "-t".into(),
        record["locator"].as_str().expect("locator").into(),
        "-e".into(),
        record["intent_digest"].as_str().expect("intent").into(),
        "-R".into(),
        record["note_revision"].as_str().expect("revision").into(),
        "-n".into(),
        record["occurrence"].to_string(),
        "-o".into(),
        "dispatch".into(),
        "-f".into(),
        "json".into(),
    ]
}

fn twin_records(vault: &Path) -> Vec<Value> {
    let output = agents(vault, &["requests", "-f", "json"]);
    assert_success(&output);
    json(&output)["requests"]
        .as_array()
        .expect("requests")
        .clone()
}

fn strs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

#[test]
fn requests_records_carry_occurrence_revision_and_intent_digest() {
    let vault = TempDir::new("bob-cli-agents-anchor-fields");
    write_note(vault.path(), "work.md", TWINS);
    let records = twin_records(vault.path());
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["occurrence"], 0);
    assert_eq!(records[1]["occurrence"], 1);
    assert_eq!(records[0]["intent_digest"], records[1]["intent_digest"]);
    assert_eq!(records[0]["intent_digest"], records[0]["digest"]);
    assert_eq!(records[0]["note_revision"], records[1]["note_revision"]);
    assert_eq!(
        records[0]["note_revision"]
            .as_str()
            .expect("revision")
            .len(),
        16
    );
}

#[test]
fn anchor_is_pinned_to_agents_writer_and_fails_closed() {
    let vault = TempDir::new("bob-cli-agents-anchor-pin");
    write_note(vault.path(), "work.md", TWINS);
    let args = anchor_args(&twin_records(vault.path())[1]);

    for (config, host, needle) in [
        ("", "athena", "agents.writer is unset"),
        (
            "agents:\n  folder: agents\n",
            "athena",
            "agents.writer is unset",
        ),
        (PINNED, "apollo", "agents.writer is athena"),
    ] {
        let output = agents_on(vault.path(), host, config, &[], &strs(&args));
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let payload = json(&output);
        assert_eq!(payload["error"]["code"], "not_writer");
        let message = payload["error"]["message"].as_str().expect("message");
        assert!(message.contains(needle), "{message}");
        assert!(message.contains(&format!("({host})")), "{message}");
        assert_eq!(
            fs::read_to_string(vault.path().join("work.md")).expect("work"),
            TWINS
        );
    }
    let text =
        agents_on(vault.path(), "apollo", PINNED, &[], &strs(&args[..11]));
    assert_eq!(text.status.code(), Some(2));
    assert!(
        stderr(&text).contains("bob agents anchor: this host (apollo)"),
        "{}",
        format_output(&text)
    );

    let output = agents_on(vault.path(), "athena", PINNED, &[], &strs(&args));
    assert_success(&output);
    let payload = json(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["block_id_minted"], true);
    assert_eq!(payload["path"], "work.md");
    assert_eq!(payload["line"], 6);
    let block_id = payload["block_id"].as_str().expect("block id");
    assert_eq!(payload["locator"], format!("work.md#^{block_id}"));
    assert_eq!(
        payload["intent_digest"],
        twin_records(vault.path())[1]["intent_digest"]
    );
    let work = fs::read_to_string(vault.path().join("work.md")).expect("work");
    assert_eq!(
        work,
        TWINS.replacen(
            "- [ ] #task Water the plants #agent\n  - the ferns too\n- [ ] #task Other",
            &format!(
                "- [ ] #task Water the plants #agent ^{block_id}\n  - the ferns too\n- [ ] #task Other"
            ),
            1
        )
    );
}

#[test]
fn manual_binds_never_consult_the_writer_pin() {
    for (tag, config) in [("unset", ""), ("elsewhere", PINNED)] {
        let vault = bind_vault(&format!("pin-{tag}"));
        let mut args = BIND_ARGS.to_vec();
        args.extend(["-f", "json"]);
        let output = agents_on(vault.path(), "apollo", config, &[], &args);
        assert_success(&output);
        assert_eq!(json(&output)["agent_note"]["origin"], "bind");
        assert_eq!(
            fs::read_to_string(vault.path().join("work.md")).expect("work"),
            BOUND
        );
    }
}

#[test]
fn anchor_replay_is_byte_identical() {
    let vault = TempDir::new("bob-cli-agents-anchor-replay");
    write_note(vault.path(), "work.md", TWINS);
    let record = twin_records(vault.path())[0].clone();
    let first = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &[],
        &strs(&anchor_args(&record)),
    );
    assert_success(&first);
    let anchored =
        fs::read_to_string(vault.path().join("work.md")).expect("work");

    // The same record again, and the anchored record, both change nothing.
    let again = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &[],
        &strs(&anchor_args(&record)),
    );
    assert_success(&again);
    assert_eq!(json(&again)["changed"], false);
    assert_eq!(json(&again)["locator"], json(&first)["locator"]);
    let locator = json(&first)["locator"]
        .as_str()
        .expect("locator")
        .to_owned();
    let now = agents(vault.path(), &["requests", "-t", &locator, "-f", "json"]);
    let replay = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &[],
        &strs(&anchor_args(&json(&now)["request"])),
    );
    assert_success(&replay);
    assert_eq!(json(&replay)["changed"], false);
    assert_eq!(
        fs::read_to_string(vault.path().join("work.md")).expect("work"),
        anchored
    );
    let text = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &[],
        &strs(&anchor_args(&record)[..11]),
    );
    assert_success(&text);
    assert!(
        stdout(&text).contains("is already anchored"),
        "{}",
        format_output(&text)
    );
}

#[test]
fn a_fault_after_the_anchor_write_leaves_a_rerunnable_state() {
    let vault = TempDir::new("bob-cli-agents-anchor-fault");
    write_note(vault.path(), "work.md", TWINS);
    let record = twin_records(vault.path())[1].clone();
    let args = anchor_args(&record);

    let before = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &[("BOB_AGENTS_TEST_FAIL_BEFORE_TASK_WRITE", "1")],
        &strs(&args),
    );
    assert_eq!(before.status.code(), Some(1), "{}", format_output(&before));
    assert_eq!(json(&before)["error"]["code"], "fault_injected");
    assert_eq!(
        fs::read_to_string(vault.path().join("work.md")).expect("work"),
        TWINS
    );

    let crashed = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &[("BOB_AGENTS_TEST_FAIL_AFTER_ANCHOR_WRITE", "1")],
        &strs(&args),
    );
    assert_eq!(
        crashed.status.code(),
        Some(1),
        "{}",
        format_output(&crashed)
    );
    assert_eq!(json(&crashed)["error"]["code"], "fault_injected");
    let written =
        fs::read_to_string(vault.path().join("work.md")).expect("work");
    assert_ne!(written, TWINS);

    // The retry with the same record finds the anchored twin and writes
    // nothing more.
    let retry = agents_on(vault.path(), "athena", PINNED, &[], &strs(&args));
    assert_success(&retry);
    let payload = json(&retry);
    assert_eq!(payload["changed"], false);
    assert_eq!(payload["line"], 6);
    assert_eq!(
        fs::read_to_string(vault.path().join("work.md")).expect("work"),
        written
    );
    let records = twin_records(vault.path());
    assert!(records[0]["block_id"].is_null());
    assert_eq!(records[1]["locator"], payload["locator"]);
}

#[test]
fn a_fault_between_binds_two_writes_converges_on_replay() {
    for fault in [
        "BOB_AGENTS_TEST_FAIL_AFTER_NOTE_WRITE",
        "BOB_AGENTS_TEST_FAIL_BEFORE_TASK_WRITE",
    ] {
        let vault = bind_vault(&fault.to_ascii_lowercase());
        let mut args = BIND_ARGS.to_vec();
        args.extend(["-f", "json"]);
        let crashed =
            agents_on(vault.path(), "athena", "", &[(fault, "1")], &args);
        assert_eq!(
            crashed.status.code(),
            Some(1),
            "{}",
            format_output(&crashed)
        );
        assert_eq!(json(&crashed)["error"]["code"], "fault_injected");
        // The crash leaves the orphan note and an untouched task line.
        assert!(vault.path().join(NOTE).exists(), "{fault}");
        assert_eq!(
            fs::read_to_string(vault.path().join("work.md")).expect("work"),
            WORK
        );

        let replay = agents_on(vault.path(), "athena", "", &[], &args);
        assert_success(&replay);
        assert_eq!(json(&replay)["changed"], true);
        assert_eq!(json(&replay)["note_created"], false);
        assert_eq!(
            fs::read_to_string(vault.path().join("work.md")).expect("work"),
            BOUND
        );
        let notes: Vec<_> = fs::read_dir(vault.path().join("agents/2026"))
            .expect("agents dir")
            .flatten()
            .filter(|entry| {
                !entry.file_name().to_string_lossy().starts_with('.')
            })
            .collect();
        assert_eq!(notes.len(), 1, "{fault}");
    }
}

#[test]
fn anchor_help_lists_options_alphabetically_with_short_aliases() {
    let output = agents(Path::new("/nonexistent"), &["anchor", "--help"]);
    assert_success(&output);
    let help = stdout(&output);
    let expected = [
        "-b, --bob-dir",
        "-e, --expect",
        "-f, --format",
        "-h, --help",
        "-n, --occurrence",
        "-o, --origin",
        "-R, --revision",
        "-t, --task",
    ];
    let mut previous = 0;
    for option in expected {
        let position = help
            .find(option)
            .unwrap_or_else(|| panic!("missing {option}:\n{help}"));
        assert!(position >= previous, "options out of order:\n{help}");
        previous = position;
    }
    assert!(help.contains("agents.writer"), "{help}");
    assert!(help.contains("3  the task's intent digest"), "{help}");
}

#[test]
fn a_malformed_writer_refuses_dispatch_but_not_manual_binds() {
    let vault = bind_vault("pin-malformed");
    write_note(vault.path(), "twins.md", TWINS);
    let config = "agents:\n  writer: [athena]\n";
    let records = twin_records(vault.path());
    let anchor = agents_on(
        vault.path(),
        "athena",
        config,
        &[],
        &strs(&anchor_args(&records[0])),
    );
    assert_eq!(anchor.status.code(), Some(2), "{}", format_output(&anchor));
    let payload = json(&anchor);
    assert_eq!(payload["error"]["code"], "config_invalid");
    assert!(
        payload["error"]["message"]
            .as_str()
            .expect("message")
            .contains("agents.writer"),
        "{payload}"
    );
    assert_eq!(
        fs::read_to_string(vault.path().join("twins.md")).expect("twins"),
        TWINS
    );

    let bind = agents_on(vault.path(), "athena", config, &[], BIND_ARGS);
    assert_success(&bind);
    assert_eq!(
        fs::read_to_string(vault.path().join("work.md")).expect("work"),
        BOUND
    );
    let list =
        agents_on(vault.path(), "athena", config, &[], &["list", "-f", "json"]);
    assert_success(&list);
    assert_eq!(json(&list)["count"], 1);
}

const TWO_MACHINES: &str = "\
agents:
  writer: athena
  machines:
    - name: athena
      label: home server
      color: blue
      key: t
    - name: apollo
      hosts: [rendezvous-local, mac]
      label: rendezvous server
      color: orange
      key: p
";

const ONE_MACHINE: &str = "\
agents:
  writer: athena
  machines:
    - name: athena
      label: home server
      color: blue
      key: t
";

const UNSET_WRITER_WITH_MACHINES: &str = "\
agents:
  machines:
    - name: athena
      label: home server
      color: blue
      key: t
    - name: apollo
      hosts: [rendezvous-local, mac]
      label: rendezvous server
      color: orange
      key: p
";

const INVALID_MACHINES: &str = "\
agents:
  writer: athena
  machines:
    - name: athena
      label: home server
      color: blue
    - name: athena
      label: duplicate
      color: orange
";

fn dispatch_note(
    stem: &str,
    run: &str,
    host: &str,
    dispatch_host: Option<&str>,
    state_since: &str,
) -> String {
    let dispatch_line = dispatch_host
        .map(|value| format!("dispatch_host: {value}\n"))
        .unwrap_or_default();
    let minute = format!("{} {}", &state_since[..10], &state_since[11..16]);
    format!(
        "---
parent: \"[[work]]\"
agent: {stem}
run: {run}
task: \"[[work#^{stem}]]\"
project: bob-cli
mode: direct
origin: dispatch
state: running
state_since: \"{state_since}\"
model: opus
host: {host}
launched_at: \"{state_since}\"
ended_at:
outcome:
summary:
verify:
evidence: 0
content: agent-authored
request: {run}
{dispatch_line}bead: {stem}
---
<!-- bob:agent:begin v1 -->
> [!info] ● Running · since {minute}

**Timeline**

- *{minute}* — running
<!-- bob:agent:end -->

## Notes
"
    )
}

fn owner_vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-owner-{tag}"));
    write_note(
        vault.path(),
        "agents/2026/run-athena.md",
        &dispatch_note(
            "run-athena",
            "req-athena",
            "athena",
            Some("athena"),
            "2026-12-14T18:36:00+00:00",
        ),
    );
    write_note(
        vault.path(),
        "agents/2026/run-apollo.md",
        &dispatch_note(
            "run-apollo",
            "req-apollo",
            "rendezvous-local",
            Some("apollo"),
            "2026-12-14T18:35:00+00:00",
        ),
    );
    write_note(
        vault.path(),
        "agents/2026/run-old-name.md",
        &dispatch_note(
            "run-old-name",
            "req-old",
            "rendezvous-local",
            Some("mac"),
            "2026-12-14T18:34:00+00:00",
        ),
    );
    write_note(
        vault.path(),
        "agents/2026/run-retired.md",
        &dispatch_note(
            "run-retired",
            "req-retired",
            "zeus",
            Some("zeus"),
            "2026-12-14T18:33:00+00:00",
        ),
    );
    write_note(
        vault.path(),
        "agents/2026/run-legacy.md",
        &dispatch_note(
            "run-legacy",
            "req-legacy",
            "athena",
            None,
            "2026-12-14T18:32:00+00:00",
        ),
    );
    write_note(
        vault.path(),
        "agents/2026/manual-bind.md",
        &RUNNING
            .replace("agent: bob-cli-k3", "agent: manual-bind")
            .replace("host: athena", "host: apollo")
            .replace("2026-12-14T18:33:00+00:00", "2026-12-14T18:31:00+00:00")
            .replace("2026-12-14 18:33", "2026-12-14 18:31"),
    );
    vault
}

#[test]
fn list_and_show_report_owner_and_owned_matching_dispatch_update() {
    let vault = owner_vault("matrix");
    let notes = [
        ("run-athena", "req-athena", Some("req-athena"), "athena"),
        (
            "run-apollo",
            "req-apollo",
            Some("req-apollo"),
            "rendezvous-local",
        ),
        (
            "run-old-name",
            "req-old",
            Some("req-old"),
            "rendezvous-local",
        ),
        ("run-retired", "req-retired", Some("req-retired"), "zeus"),
        ("run-legacy", "req-legacy", Some("req-legacy"), "athena"),
        ("manual-bind", "run-7f3a", None, "apollo"),
    ];

    type Expectations<'a> = [(&'a str, Option<&'a str>, Option<bool>); 6];
    let cases: [(&str, &str, &str, usize, Expectations<'_>); 8] = [
        (
            "athena on two machines",
            "athena",
            TWO_MACHINES,
            0,
            [
                ("run-athena", Some("athena"), Some(true)),
                ("run-apollo", Some("apollo"), Some(false)),
                ("run-old-name", Some("apollo"), Some(false)),
                ("run-retired", Some("athena"), Some(true)),
                ("run-legacy", Some("athena"), Some(true)),
                ("manual-bind", Some("athena"), Some(true)),
            ],
        ),
        (
            "apollo on two machines",
            "apollo",
            TWO_MACHINES,
            0,
            [
                ("run-athena", Some("athena"), Some(false)),
                ("run-apollo", Some("apollo"), Some(true)),
                ("run-old-name", Some("apollo"), Some(true)),
                ("run-retired", Some("athena"), Some(false)),
                ("run-legacy", Some("athena"), Some(false)),
                ("manual-bind", Some("athena"), Some(false)),
            ],
        ),
        (
            "apollo via hostname in hosts",
            "rendezvous-local",
            TWO_MACHINES,
            0,
            [
                ("run-athena", Some("athena"), Some(false)),
                ("run-apollo", Some("apollo"), Some(true)),
                ("run-old-name", Some("apollo"), Some(true)),
                ("run-retired", Some("athena"), Some(false)),
                ("run-legacy", Some("athena"), Some(false)),
                ("manual-bind", Some("athena"), Some(false)),
            ],
        ),
        (
            "unlisted host on two machines",
            "outsider",
            TWO_MACHINES,
            0,
            [
                ("run-athena", Some("athena"), Some(false)),
                ("run-apollo", Some("apollo"), Some(false)),
                ("run-old-name", Some("apollo"), Some(false)),
                ("run-retired", Some("athena"), Some(false)),
                ("run-legacy", Some("athena"), Some(false)),
                ("manual-bind", Some("athena"), Some(false)),
            ],
        ),
        (
            "unset writer and no machines",
            "athena",
            "agents: {}\n",
            0,
            [
                ("run-athena", None, Some(false)),
                ("run-apollo", None, Some(false)),
                ("run-old-name", None, Some(false)),
                ("run-retired", None, Some(false)),
                ("run-legacy", None, Some(false)),
                ("manual-bind", None, Some(false)),
            ],
        ),
        (
            "unset writer with configured machines",
            "athena",
            UNSET_WRITER_WITH_MACHINES,
            0,
            [
                ("run-athena", Some("athena"), Some(false)),
                ("run-apollo", Some("apollo"), Some(false)),
                ("run-old-name", Some("apollo"), Some(false)),
                ("run-retired", None, Some(false)),
                ("run-legacy", None, Some(false)),
                ("manual-bind", None, Some(false)),
            ],
        ),
        (
            "invalid machines list",
            "athena",
            INVALID_MACHINES,
            1,
            [
                ("run-athena", None, None),
                ("run-apollo", None, None),
                ("run-old-name", None, None),
                ("run-retired", None, None),
                ("run-legacy", None, None),
                ("manual-bind", None, None),
            ],
        ),
        (
            "invalid writer",
            "athena",
            "agents:\n  writer: [athena]\n",
            1,
            [
                ("run-athena", None, None),
                ("run-apollo", None, None),
                ("run-old-name", None, None),
                ("run-retired", None, None),
                ("run-legacy", None, None),
                ("manual-bind", None, None),
            ],
        ),
    ];

    for (label, host, config, warning_count, expected) in cases {
        let listed =
            agents_on(vault.path(), host, config, &[], &["list", "-f", "json"]);
        assert_success(&listed);
        let list_report = json(&listed);
        let warnings = list_report["warnings"].as_array().expect("warnings");
        assert_eq!(warnings.len(), warning_count, "{label}: {warnings:?}");
        let rows = list_report["agents"].as_array().expect("rows");
        assert_eq!(rows.len(), notes.len(), "{label}");

        for (stem, expected_owner, expected_owned) in expected {
            let (_, run, request, expected_host) = notes
                .iter()
                .find(|(name, ..)| *name == stem)
                .expect("note metadata");
            let row = rows
                .iter()
                .find(|row| row["stem"] == stem)
                .expect("list row");
            let expected_owner_json = expected_owner
                .map_or(Value::Null, |value| Value::String(value.to_owned()));
            let expected_owned_json =
                expected_owned.map_or(Value::Null, Value::Bool);

            assert_eq!(row["host"], *expected_host, "{label} / {stem}");
            assert_eq!(row["owner"], expected_owner_json, "{label} / {stem}");
            assert_eq!(row["owned"], expected_owned_json, "{label} / {stem}");

            let shown = agents_on(
                vault.path(),
                host,
                config,
                &[],
                &["show", "-a", stem, "-f", "json"],
            );
            assert_success(&shown);
            let note = &json(&shown)["agent_note"];
            assert_eq!(note["host"], *expected_host, "{label} / {stem}");
            assert_eq!(note["owner"], expected_owner_json, "{label} / {stem}");
            assert_eq!(note["owned"], expected_owned_json, "{label} / {stem}");

            // Dispatch update without any facts must agree with `owned`.
            let mut probe_args = vec![
                "update", "-a", stem, "-r", run, "-O", "dispatch", "-f", "json",
            ];
            if let Some(req) = request {
                probe_args.extend(["-q", req]);
            }
            let probe = agents_on(vault.path(), host, config, &[], &probe_args);
            let probe_json = json(&probe);
            match expected_owned {
                Some(true) => {
                    assert_success(&probe);
                    assert_eq!(
                        probe_json["changed"], false,
                        "{label} / {stem}"
                    );
                    assert_eq!(
                        probe_json["agent_note"]["owner"], expected_owner_json,
                        "{label} / {stem}"
                    );
                    assert_eq!(
                        probe_json["agent_note"]["owned"], true,
                        "{label} / {stem}"
                    );
                }
                Some(false) => {
                    assert_eq!(
                        probe.status.code(),
                        Some(2),
                        "{label} / {stem}: {}",
                        format_output(&probe)
                    );
                    let code = probe_json["error"]["code"]
                        .as_str()
                        .expect("error code");
                    assert!(
                        matches!(code, "not_writer" | "wrong_machine"),
                        "{label} / {stem}: got {code}"
                    );
                }
                None => {
                    assert_eq!(
                        probe.status.code(),
                        Some(2),
                        "{label} / {stem}: {}",
                        format_output(&probe)
                    );
                    assert_eq!(
                        probe_json["error"]["code"], "config_invalid",
                        "{label} / {stem}"
                    );
                }
            }
        }
    }

    // Config that AgentsVault::open cannot read still fails with config_invalid.
    for args in [
        &["list", "-f", "json"][..],
        &["show", "-a", "run-athena", "-f", "json"],
    ] {
        let broken =
            agents_on(vault.path(), "athena", "agents: [1]\n", &[], args);
        assert_eq!(broken.status.code(), Some(2), "{args:?}");
        assert_eq!(json(&broken)["error"]["code"], "config_invalid");
    }
}

#[test]
fn list_and_show_text_name_dispatch_owners_only() {
    let vault = owner_vault("text");

    // Two machines: list adds @<owner> after project for dispatch notes only.
    let list_two = agents_on(
        vault.path(),
        "athena",
        TWO_MACHINES,
        &[("COLUMNS", "120")],
        &["list"],
    );
    assert_success(&list_two);
    let text = stdout(&list_two);
    assert!(
        text.contains("run-athena")
            && text.contains("bob-cli · @athena · [[work#^run-athena]]"),
        "{text}"
    );
    assert!(
        text.contains("run-apollo")
            && text.contains("bob-cli · @apollo · [[work#^run-apollo]]"),
        "{text}"
    );
    assert!(
        text.contains("run-old-name")
            && text.contains("bob-cli · @apollo · [[work#^run-old-name]]"),
        "{text}"
    );
    assert!(
        text.contains("run-retired")
            && text.contains("bob-cli · @athena · [[work#^run-retired]]"),
        "{text}"
    );
    assert!(
        text.contains("run-legacy")
            && text.contains("bob-cli · @athena · [[work#^run-legacy]]"),
        "{text}"
    );
    let manual_line = text
        .lines()
        .find(|line| line.contains("manual-bind"))
        .expect("manual row");
    assert!(
        manual_line.contains("bob-cli · [[work#^gkeep-images]]"),
        "{manual_line}"
    );
    assert!(!manual_line.contains('@'), "{manual_line}");

    // One machine or writer-only: list omits @<owner>, show still prints owner for dispatch.
    for config in [ONE_MACHINE, "agents:\n  writer: athena\n"] {
        let list_one =
            agents_on(vault.path(), "athena", config, &[], &["list"]);
        assert_success(&list_one);
        assert!(!stdout(&list_one).contains('@'), "{}", stdout(&list_one));

        let show_dispatch = agents_on(
            vault.path(),
            "athena",
            config,
            &[],
            &["show", "-a", "run-athena"],
        );
        assert_success(&show_dispatch);
        assert!(
            stdout(&show_dispatch).contains("  owner     athena\n"),
            "{}",
            stdout(&show_dispatch)
        );
    }

    // Show on a dispatch note on apollo keeps host as hostname and names owner.
    let show_apollo = agents_on(
        vault.path(),
        "athena",
        TWO_MACHINES,
        &[],
        &["show", "-a", "run-apollo"],
    );
    assert_success(&show_apollo);
    let apollo_text = stdout(&show_apollo);
    assert!(
        apollo_text.contains("  host      rendezvous-local\n"),
        "{apollo_text}"
    );
    assert!(
        apollo_text.contains("  owner     apollo\n"),
        "{apollo_text}"
    );

    // Show on a manual bind prints no owner row.
    let show_manual = agents_on(
        vault.path(),
        "athena",
        TWO_MACHINES,
        &[],
        &["show", "-a", "manual-bind"],
    );
    assert_success(&show_manual);
    assert!(
        !stdout(&show_manual).contains("  owner "),
        "{}",
        stdout(&show_manual)
    );

    // Invalid routing: no @<owner>, one warning in list, no owner row in show.
    let list_bad =
        agents_on(vault.path(), "athena", INVALID_MACHINES, &[], &["list"]);
    assert_success(&list_bad);
    let bad_text = stdout(&list_bad);
    assert!(!bad_text.contains('@'), "{bad_text}");
    assert_eq!(
        bad_text
            .lines()
            .filter(|line| line.starts_with("warning: "))
            .count(),
        1,
        "{bad_text}"
    );
    let show_bad = agents_on(
        vault.path(),
        "athena",
        INVALID_MACHINES,
        &[],
        &["show", "-a", "run-athena"],
    );
    assert_success(&show_bad);
    assert!(
        !stdout(&show_bad).contains("  owner "),
        "{}",
        stdout(&show_bad)
    );
}

#[test]
fn bind_accept_drop_and_redo_share_owner_and_owned_in_agent_note() {
    let vault = TempDir::new("bob-cli-agents-owner-shared");
    write_note(
        vault.path(),
        "work.md",
        "- [ ] #task Fix the owner view #agent ^owner-view\n  ```sase @apollo\n  #plan\n  ```\n",
    );
    let config = format!("{TWO_MACHINES}  run_log: true\n");

    // Claim on apollo -> owner apollo, owned true on apollo.
    let claim = agents_on(
        vault.path(),
        "apollo",
        &config,
        &[],
        &[
            "bind",
            "-t",
            "work:owner-view",
            "-a",
            "sase-ov",
            "-s",
            "claimed",
            "-o",
            "dispatch",
            "-q",
            "req-ov",
            "-B",
            "sase-ov",
            "-f",
            "json",
        ],
    );
    assert_success(&claim);
    let claim_note = &json(&claim)["agent_note"];
    assert_eq!(claim_note["owner"], "apollo");
    assert_eq!(claim_note["owned"], true);

    // Move to review via update on apollo.
    let review = agents_on(
        vault.path(),
        "apollo",
        &config,
        &[],
        &[
            "update", "-a", "sase-ov", "-r", "req-ov", "-O", "dispatch", "-q",
            "req-ov", "-s", "review", "-o", "done", "-f", "json",
        ],
    );
    assert_success(&review);
    assert_eq!(json(&review)["agent_note"]["owner"], "apollo");
    assert_eq!(json(&review)["agent_note"]["owned"], true);

    // Redo on athena -> owner apollo, owned false.
    let feedback = vault.path().join("feedback.txt");
    fs::write(&feedback, "Add a test for old names\n").expect("feedback");
    let redo = agents_on(
        vault.path(),
        "athena",
        &config,
        &[],
        &[
            "redo",
            "-a",
            "sase-ov",
            "-F",
            feedback.to_str().expect("utf8"),
            "-f",
            "json",
        ],
    );
    assert_success(&redo);
    assert_eq!(json(&redo)["agent_note"]["owner"], "apollo");
    assert_eq!(json(&redo)["agent_note"]["owned"], false);

    // Accept on athena -> owner apollo, owned false.
    let accept = agents_on(
        vault.path(),
        "athena",
        &config,
        &[],
        &["accept", "-a", "sase-ov", "-f", "json"],
    );
    assert_success(&accept);
    assert_eq!(json(&accept)["agent_note"]["owner"], "apollo");
    assert_eq!(json(&accept)["agent_note"]["owned"], false);

    // Second task for drop --log and plain drop.
    write_note(
        vault.path(),
        "work2.md",
        "- [ ] #task Drop test #agent ^drop-test\n  ```sase @apollo\n  #plan\n  ```\n",
    );
    assert_success(&agents_on(
        vault.path(),
        "apollo",
        &config,
        &[],
        &[
            "bind",
            "-t",
            "work2:drop-test",
            "-a",
            "sase-drop",
            "-s",
            "claimed",
            "-o",
            "dispatch",
            "-q",
            "req-drop",
            "-B",
            "sase-drop",
        ],
    ));
    assert_success(&agents_on(
        vault.path(),
        "apollo",
        &config,
        &[],
        &[
            "update",
            "-a",
            "sase-drop",
            "-r",
            "req-drop",
            "-O",
            "dispatch",
            "-q",
            "req-drop",
            "-s",
            "failed",
        ],
    ));
    let logged = agents_on(
        vault.path(),
        "athena",
        &config,
        &[],
        &["drop", "-a", "sase-drop", "--log", "-f", "json"],
    );
    assert_success(&logged);
    let logged_json = json(&logged);
    assert_eq!(logged_json["log"]["owner"], "apollo");
    assert_eq!(logged_json["agent_note"]["owner"], "apollo");
    assert_eq!(logged_json["agent_note"]["owned"], false);

    let dropped = agents_on(
        vault.path(),
        "apollo",
        &config,
        &[],
        &["drop", "-a", "sase-drop", "-f", "json"],
    );
    assert_success(&dropped);
    assert_eq!(json(&dropped)["agent_note"]["owner"], "apollo");
    assert_eq!(json(&dropped)["agent_note"]["owned"], true);
}
