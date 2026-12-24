//! `bob agents refuse` against a fixture vault: the writer pin, add,
//! replace, clear, and byte-identical replay of the one `⚠️ AGENT:` row,
//! `intent_digest` stability as `requests` reports it, its peace with
//! `bob task tidy`, and help.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::Path;

const WORK: &str = "\
---
type: \"[[area]]\"
---
- [ ] #task Water the plants #agent
  - the ferns too
- [x] #task Done already #agent ^done
";

const PINNED: &str = "agents:\n  writer: athena\n";

/// Run `bob agents` as `host` with `config` as the Bob config file.
fn agents_on(
    vault: &Path,
    host: &str,
    config: &str,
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
    command.output().expect("run bob agents")
}

fn json(output: &std::process::Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("invalid JSON ({error}):\n{}", format_output(output))
    })
}

fn work_vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-refuse-{tag}"));
    let path = vault.path().join("work.md");
    fs::write(path, WORK).expect("work note");
    vault
}

fn work(vault: &Path) -> String {
    fs::read_to_string(vault.join("work.md")).expect("work")
}

/// The live request record for the one open tagged task.
fn record(vault: &Path) -> Value {
    let output =
        agents_on(vault, "athena", PINNED, &["requests", "-f", "json"]);
    assert_success(&output);
    let payload = json(&output);
    assert_eq!(payload["count"], 1, "{payload}");
    payload["requests"][0].clone()
}

fn refuse(
    vault: &Path,
    host: &str,
    config: &str,
    extra: &[&str],
) -> std::process::Output {
    let locator = record(vault)["locator"]
        .as_str()
        .expect("locator")
        .to_owned();
    let mut args = vec!["refuse", "-t", &locator, "-o", "dispatch"];
    args.extend(extra);
    agents_on(vault, host, config, &args)
}

#[test]
fn refuse_is_pinned_to_agents_writer_and_fails_closed() {
    let vault = work_vault("pin");
    let extra = ["-r", "why", "-F", "fix", "-f", "json"];
    for (config, host, needle) in [
        ("", "athena", "agents.writer is unset"),
        (PINNED, "apollo", "agents.writer is athena"),
    ] {
        let output = refuse(vault.path(), host, config, &extra);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let payload = json(&output);
        assert_eq!(payload["error"]["code"], "not_writer");
        let message = payload["error"]["message"].as_str().expect("message");
        assert!(message.contains(needle), "{message}");
        assert_eq!(work(vault.path()), WORK);
    }
    let text = refuse(vault.path(), "apollo", PINNED, &["-c"]);
    assert_eq!(text.status.code(), Some(2));
    assert!(
        stderr(&text).contains("bob agents refuse: this host (apollo)"),
        "{}",
        format_output(&text)
    );
    assert_eq!(work(vault.path()), WORK);

    let output = refuse(vault.path(), "athena", PINNED, &extra);
    assert_success(&output);
    assert_eq!(json(&output)["action"], "added");
}

#[test]
fn refusal_stays_outside_an_unclosed_recipe_and_keeps_the_sibling_visible() {
    let temp = work_vault("invalid-recipe");
    let vault = temp.path();
    let payload =
        "\t```sase\n\t- ⚠️ AGENT: literal\n\t- [ ] #task Decoy #agent ^trap\n";
    let sibling = "- [ ] #task Next #agent ^next\n";
    let source = format!("- [ ] #task Broken #agent ^bad\n{payload}{sibling}");
    fs::write(vault.join("work.md"), source).unwrap();
    let output = agents_on(
        vault,
        "athena",
        PINNED,
        &[
            "refuse",
            "-t",
            "work:bad",
            "-o",
            "dispatch",
            "-r",
            "Open recipe",
            "-F",
            "Close the fence",
            "-f",
            "json",
        ],
    );
    assert_success(&output);
    let text = work(vault);
    assert!(text.contains("⚠️ AGENT: Open recipe · Close the fence"));
    assert!(text.ends_with(&format!("{payload}{sibling}")), "{text}");
    let scan = agents_on(vault, "athena", PINNED, &["requests", "-f", "json"]);
    assert_success(&scan);
    let value = json(&scan);
    assert_eq!(value["count"], 2);
    let rows = &value["requests"];
    assert_eq!(rows[0]["locator"], "work.md#^bad");
    assert_eq!(rows[0]["sase_block"]["state"], "invalid");
    assert_eq!(
        rows[0]["sase_block"]["diagnostics"][0]["code"],
        "unclosed_sase_block"
    );
    assert_eq!(rows[1]["locator"], "work.md#^next");
}

#[test]
fn refuse_adds_replaces_clears_and_replays_byte_identically() {
    let vault = work_vault("cycle");
    let base = record(vault.path());
    let row = |reason: &str, fix: &str| {
        WORK.replace(
            "#agent\n  - the ferns",
            &format!("#agent\n  - ⚠️ AGENT: {reason} · {fix}\n  - the ferns"),
        )
    };

    let first = refuse(
        vault.path(),
        "athena",
        PINNED,
        &[
            "-r",
            "not open for dispatch",
            "-F",
            "add Garden",
            "-f",
            "json",
        ],
    );
    assert_success(&first);
    let payload = json(&first);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["action"], "added");
    assert_eq!(payload["locator"], base["locator"]);
    assert_eq!(payload["path"], "work.md");
    assert_eq!(payload["line"], 4);
    assert_eq!(
        payload["row"],
        "⚠️ AGENT: not open for dispatch · add Garden"
    );
    assert_eq!(payload["intent_digest"], base["intent_digest"]);
    assert_eq!(
        work(vault.path()),
        row("not open for dispatch", "add Garden")
    );
    let now = record(vault.path());
    assert_eq!(now["intent_digest"], base["intent_digest"]);
    assert_eq!(payload["digest"], now["digest"]);
    assert_eq!(payload["note_revision"], now["note_revision"]);
    assert_ne!(now["digest"], base["digest"]);

    let replay = refuse(
        vault.path(),
        "athena",
        PINNED,
        &["-r", "not open for dispatch", "-F", "add Garden"],
    );
    assert_success(&replay);
    assert!(
        stdout(&replay).contains("already shows this refusal; nothing to do"),
        "{}",
        format_output(&replay)
    );
    assert_eq!(
        work(vault.path()),
        row("not open for dispatch", "add Garden")
    );

    let replaced = refuse(
        vault.path(),
        "athena",
        PINNED,
        &["-r", "daily cap of 12 reached", "-F", "runs after midnight"],
    );
    assert_success(&replaced);
    assert!(
        stdout(&replaced).contains("Updated the refusal on"),
        "{}",
        format_output(&replaced)
    );
    assert_eq!(
        work(vault.path()),
        row("daily cap of 12 reached", "runs after midnight")
    );
    assert_eq!(record(vault.path())["intent_digest"], base["intent_digest"]);

    // --clear needs no reason or fix, and ignores them when given.
    let cleared = refuse(vault.path(), "athena", PINNED, &["-c", "-f", "json"]);
    assert_success(&cleared);
    let payload = json(&cleared);
    assert_eq!(payload["action"], "cleared");
    assert_eq!(payload["row"], Value::Null);
    assert_eq!(work(vault.path()), WORK);
    assert_eq!(record(vault.path()), base);
    let again = refuse(
        vault.path(),
        "athena",
        PINNED,
        &["-c", "-r", "x", "-F", "y"],
    );
    assert_success(&again);
    assert!(
        stdout(&again).contains("has no refusal row; nothing to do"),
        "{}",
        format_output(&again)
    );
    assert_eq!(work(vault.path()), WORK);
}

#[test]
fn refuse_refuses_closed_tasks_and_missing_text_without_writing() {
    let vault = work_vault("refusals");
    let closed = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &[
            "refuse",
            "-t",
            "work:done",
            "-r",
            "why",
            "-F",
            "fix",
            "-o",
            "dispatch",
            "-f",
            "json",
        ],
    );
    assert_eq!(closed.status.code(), Some(2), "{}", format_output(&closed));
    assert_eq!(json(&closed)["error"]["code"], "task_closed");

    let missing_fix = refuse(vault.path(), "athena", PINNED, &["-r", "why"]);
    assert_eq!(missing_fix.status.code(), Some(2));
    assert!(
        stderr(&missing_fix).contains("--fix"),
        "{}",
        format_output(&missing_fix)
    );

    let blank = refuse(
        vault.path(),
        "athena",
        PINNED,
        &["-r", "  ", "-F", "fix", "-f", "json"],
    );
    assert_eq!(blank.status.code(), Some(2), "{}", format_output(&blank));
    assert_eq!(json(&blank)["error"]["code"], "invalid_value");
    assert_eq!(work(vault.path()), WORK);
}

#[test]
fn refuse_help_lists_options_alphabetically_with_short_aliases() {
    let vault = work_vault("help");
    let output = agents_on(vault.path(), "athena", "", &["refuse", "--help"]);
    assert_success(&output);
    let help = stdout(&output);
    let expected = [
        "-b, --bob-dir",
        "-c, --clear",
        "-F, --fix",
        "-f, --format",
        "-h, --help",
        "-o, --origin",
        "-r, --reason",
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
    assert!(help.contains("⚠️ AGENT: <reason> · <fix>"), "{help}");
}

/// Two of Bob's writers once undid each other's work: tidy filed the refusal
/// row as a note, which changed what the task seemed to ask for, so dispatch
/// refused it again and wrote another row.
#[test]
fn tidy_leaves_the_refusal_row_where_refuse_wrote_it() {
    const NOTE: &str = "\
- [?] #task Mirror the links #agent ^mirror
\t- ⛓️ **DEPENDS ON:** [[#^area]]
\t- [ ] A requirement
\t- **Notes**
\t\t- An authored note
- [ ] #task The area ^area
";
    let temp = TempDir::new("bob-cli-agents-refuse-tidy");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    fs::write(vault.join(".gitignore"), ".bob-config.yml\nvault.lock\n")
        .expect("ignore file");
    fs::write(vault.join("work.md"), NOTE).expect("note");
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-q", "-m", "a blocked request"]);
    git_in(&vault, ["push", "-q"]);
    let base = record(&vault);
    let refused = NOTE.replacen(
        "^mirror\n",
        "^mirror\n\t- ⚠️ AGENT: the task is blocked (dep) · unblock it, or \
         remove the tag\n",
        1,
    );
    for round in 0..3 {
        let output = refuse(
            &vault,
            "athena",
            PINNED,
            &[
                "-r",
                "the task is blocked (dep)",
                "-F",
                "unblock it, or remove the tag",
                "-f",
                "json",
            ],
        );
        assert_success(&output);
        let action = if round == 0 { "added" } else { "unchanged" };
        assert_eq!(json(&output)["action"], action, "round {round}");
        assert_eq!(work(&vault), refused, "refuse, round {round}");

        let tidy = bob_command()
            .args(["task", "tidy", "-a", "-f", "json"])
            .env("BOB_DIR", &vault)
            .env("BOB_CONFIG_FILE", vault.join(".bob-config.yml"))
            .env("BOB_NOW", "2026-12-14 19:05")
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .env("HOSTNAME", "athena")
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&temp))
            .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(&temp))
            .env("XDG_CACHE_HOME", temp.path().join("cache"))
            .output()
            .expect("run bob task tidy");
        assert_success(&tidy);
        assert_eq!(json(&tidy)["changes"], serde_json::json!([]), "{round}");
        assert_eq!(work(&vault), refused, "tidy, round {round}");
        assert_eq!(record(&vault)["intent_digest"], base["intent_digest"]);
    }
}
