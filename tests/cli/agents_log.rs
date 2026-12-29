//! `bob agents drop --log` as people and cards run it: the switch, the actor
//! guard, the JSON, and a whole run from claim to log on a scratch vault.

use std::{fs, path::Path, process::Output};

use serde_json::{json, Value};

use crate::agents_queue::{claim, share, ONE};
use crate::note_queue::Fleet;
use crate::support::*;

const REQUEST: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";
const NOTE: &str = "agents/2026/demo-1.md";
const ON: &str = "\
agents:
  run_log: true
  writer: athena
  machines:
    - {name: athena, label: home, color: blue}
    - {name: apollo, label: away, color: orange}
agent:
  name_env:
    - BOB_TEST_AGENT_NAME
";
const WORK: &str = "\
- [ ] #task Compare exports #agent ^exports
\t```sase
\t#plan Build the CSV export.
\t```
\t- Keep the reader's local time.
";

fn vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-log-{tag}"));
    fs::write(vault.path().join("work.md"), WORK).expect("write");
    vault
}

fn read(vault: &Path, relative: &str) -> String {
    fs::read_to_string(vault.join(relative)).expect("read note")
}

fn agents(
    vault: &Path,
    config: &str,
    env: &[(&str, &str)],
    args: &[&str],
) -> Output {
    let config_path = vault.join(".bob-config.yml");
    fs::write(&config_path, config).expect("config");
    let mut command = bob_command();
    command
        .arg("agents")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_CONFIG_FILE", &config_path)
        .env("HOSTNAME", "athena")
        .env("BOB_NOW", "2026-12-28 14:25")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault.join("vault.lock"));
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run bob agents")
}

fn parsed(output: &Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("invalid JSON ({error}):\n{}", format_output(output))
    })
}

fn ok(vault: &Path, args: &[&str]) -> Value {
    let output =
        agents(vault, ON, &[], &[args, ["-f", "json"].as_slice()].concat());
    assert_success(&output);
    parsed(&output)
}

/// Claim the task, start the run, and let it fail.
fn failed_run(vault: &Path) {
    ok(
        vault,
        &[
            "bind",
            "-t",
            "work.md#^exports",
            "-a",
            "demo-1",
            "-s",
            "claimed",
            "-o",
            "dispatch",
            "-q",
            REQUEST,
            "-B",
            "demo-1",
            "-m",
            "plan",
        ],
    );
    let update = ["update", "-a", "demo-1", "-r", REQUEST, "-O", "dispatch"];
    let started = ["-s", "running", "-l", "2026-12-28T13:40:00+00:00"];
    ok(vault, &[update.as_slice(), &started].concat());
    let failed = [
        "-s",
        "failed",
        "-R",
        "Tests failed",
        "-d",
        "2026-12-28T14:21:00+00:00",
    ];
    ok(vault, &[update.as_slice(), &failed].concat());
}

const LOG: [&str; 6] = ["drop", "-a", "demo-1", "-l", "-f", "json"];

#[test]
fn a_failed_run_goes_from_claim_to_log_and_its_owner_settles_it() {
    let vault = vault("whole");
    let root = vault.path();
    failed_run(root);
    let output = agents(root, ON, &[], &LOG);
    assert_success(&output);
    let payload = parsed(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["path"], NOTE);
    assert_eq!(payload["state_before"], "failed");
    assert_eq!(payload["state"], "failed");
    assert_eq!(payload["agent_note"]["logged_state"], "failed");
    assert_eq!(
        payload["log"],
        json!({
            "task": "work.md#^exports",
            "line": 1,
            "stamp": "2026-12-28 14:25",
            "result": "failed",
            "entry": "added",
            "recipe": "saved",
            "task_recipe": "removed",
            "may_be_running": true,
            "owner": "athena",
        })
    );
    let work = read(root, "work.md");
    assert!(
        work.starts_with(
            "- [/] #task Compare exports ^exports\n\
             \t- Keep the reader's local time.\n"
        ),
        "{work}"
    );
    assert!(
        work.ends_with(
            "\t- 🤖 **AGENT LOG**\n\
             \t\t- *2026-12-28 14:25* — ✕ Failed · [[agents/2026/demo-1|demo-1]] \
             · Tests failed\n\
             \t\t\t- **Run:** Plan · 41m\n\
             \t\t\t```sase\n\
             \t\t\t#plan Build the CSV export.\n\
             \t\t\t```\n"
        ),
        "{work}"
    );

    let settle = [
        "update", "-a", "demo-1", "-r", REQUEST, "-O", "dispatch", "-s",
        "dropped", "-L",
    ];
    ok(root, &settle);
    let note = read(root, NOTE);
    let again = ok(root, &LOG[..4]);
    assert_eq!(again["changed"], false);
    assert_eq!(again["log"]["entry"], "present");
    assert_eq!(again["log"]["result"], "failed");
    assert_eq!(again["log"]["may_be_running"], false);
    assert_eq!(read(root, "work.md"), work);
    assert_eq!(read(root, NOTE), note);
}

#[test]
fn people_read_what_became_of_the_run_and_its_recipe() {
    let vault = vault("text");
    let root = vault.path();
    failed_run(root);
    let before = (read(root, "work.md"), read(root, NOTE));
    for (args, second) in [
        (
            ["drop", "-a", "demo-1", "--log"].as_slice(),
            "  the SASE block moved to the Agent Log · athena stops what is \
             left of the run\n",
        ),
        (
            &["drop", "-a", "demo-1", "--log", "--keep-recipe"],
            "  the task keeps its SASE block · athena stops what is left of \
             the run\n",
        ),
    ] {
        fs::write(root.join("work.md"), &before.0).expect("reset");
        fs::write(root.join(NOTE), &before.1).expect("reset");
        let output = agents(root, ON, &[], args);
        assert_success(&output);
        let first = format!("ok Logged {NOTE} on work.md#^exports: ✕ Failed\n");
        assert_eq!(stdout(&output), format!("{first}{second}"));
        let repeat = agents(root, ON, &[], args);
        assert_eq!(
            stdout(&repeat),
            format!("ok {NOTE} is already logged on work.md#^exports\n")
        );
    }
}

#[test]
fn nothing_is_logged_without_the_switch_or_by_an_agent() {
    let vault = vault("refused");
    let root = vault.path();
    failed_run(root);
    let before = (read(root, "work.md"), read(root, NOTE));
    let off = ON.replace("  run_log: true\n", "");
    let bad = ON.replace("run_log: true", "run_log: soon");
    let agent = [("BOB_TEST_AGENT_NAME", "research")];
    for (config, env, code) in [
        (off.as_str(), [].as_slice(), "run_log_off"),
        (&bad, &[], "config_invalid"),
        (ON, &agent, "agent_refused"),
    ] {
        let output = agents(root, config, env, &LOG);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        assert_eq!(parsed(&output)["error"]["code"], code);
        assert_eq!((read(root, "work.md"), read(root, NOTE)), before);
    }
    let alone = agents(root, ON, &[], &["drop", "-a", "demo-1", "-k"]);
    assert_eq!(alone.status.code(), Some(2));
    assert!(
        stderr(&alone).contains("--log"),
        "{}",
        format_output(&alone)
    );

    // Plain drop does not need the switch and leaves the task alone.
    let plain =
        agents(root, &off, &[], &["drop", "-a", "demo-1", "-f", "json"]);
    assert_success(&plain);
    assert_eq!(parsed(&plain).get("log"), None);
    assert_eq!(read(root, "work.md"), before.0);
}

#[test]
fn a_change_queued_for_the_task_goes_first() {
    let fleet = Fleet::enrolled("agents-log-queued");
    let garden = "- [ ] #task Water the beds #agent ^water-beds\n";
    share(&fleet, garden);
    let athena = &fleet.athena;
    let config = athena.root.join("config.yml");
    let text = fs::read_to_string(&config).expect("config");
    fs::write(
        &config,
        text.replace("agents:\n", "agents:\n  run_log: true\n"),
    )
    .expect("config");
    claim(athena, "garden.md#^water-beds", "bob-7", ONE);
    let run = |args: &[&str]| {
        athena
            .bob(&[&["agents"], args, &["-f", "json"]].concat())
            .env("BOB_NOW", "2026-12-22 09:00")
            .env("TZ", "UTC")
            .output()
            .expect("run bob agents")
    };
    assert_success(&run(&[
        "update", "-a", "bob-7", "-r", ONE, "-O", "dispatch", "-s", "failed",
    ]));
    let note = athena.read("agents/2026/bob-7.md");
    let log = ["drop", "-a", "bob-7", "--log"];
    let output = run(&log);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert_eq!(parsed(&output)["error"]["code"], "note_queue_pending");
    assert_eq!(athena.read("agents/2026/bob-7.md"), note);
    assert_eq!(athena.read("garden.md"), garden);

    athena.sync();
    fleet.mac.sync();
    athena.sync();
    let output = run(&log);
    assert_success(&output);
    assert_eq!(parsed(&output)["log"]["entry"], "added");
    let garden = athena.read("garden.md");
    assert!(!garden.contains("|🤖 bob-7]]"), "{garden}");
    assert!(garden.contains("🤖 **AGENT LOG**"), "{garden}");
}

#[test]
fn a_run_without_a_recipe_does_not_log_the_next_draft() {
    let vault = TempDir::new("bob-cli-agents-log-no-recipe");
    let root = vault.path();
    let plain = "\
- [ ] #task Compare exports #agent ^exports
\t- Keep the reader's local time.
";
    fs::write(root.join("work.md"), plain).expect("write");

    // 1. A task without a SASE block is claimed, runs, and returns.
    let claimed = ok(
        root,
        &[
            "bind",
            "-t",
            "work.md#^exports",
            "-a",
            "demo-1",
            "-s",
            "claimed",
            "-o",
            "dispatch",
            "-q",
            REQUEST,
            "-B",
            "demo-1",
            "-m",
            "direct",
        ],
    );
    assert_eq!(claimed["agent_note"]["recipe"], "none");
    assert_eq!(claimed["agent_note"]["saved_recipe"], Value::Null);
    let update = ["update", "-a", "demo-1", "-r", REQUEST, "-O", "dispatch"];
    ok(
        root,
        &[
            update.as_slice(),
            &["-s", "running", "-l", "2026-12-28T13:40:00+00:00"],
        ]
        .concat(),
    );
    ok(
        root,
        &[
            update.as_slice(),
            &[
                "-s",
                "review",
                "-o",
                "done",
                "-S",
                "CSV keeps the dates.",
                "-d",
                "2026-12-28T14:21:00+00:00",
            ],
        ]
        .concat(),
    );
    let shown_text = agents(root, ON, &[], &["show", "-a", "demo-1"]);
    assert_success(&shown_text);
    assert!(
        !stdout(&shown_text).contains("SASE block"),
        "{}",
        stdout(&shown_text)
    );

    // 2. Write the next recipe on the task, then log the finished run.
    let draft = "\t```sase\n\t#plan My NEXT draft\n\t```\n";
    let with_draft = read(root, "work.md").replacen(
        "^exports\n",
        &format!("^exports\n{draft}"),
        1,
    );
    fs::write(root.join("work.md"), &with_draft).expect("write draft");

    // 3. The Agent Log entry has no SASE block, and the draft stays on the task.
    let logged = ok(root, &LOG[..4]);
    assert_eq!(logged["log"]["entry"], "added");
    assert_eq!(logged["log"]["recipe"], "none");
    assert_eq!(logged["log"]["task_recipe"], "kept");
    assert_eq!(logged["agent_note"]["recipe"], "none");
    assert_eq!(logged["agent_note"]["saved_recipe"], Value::Null);
    let work = read(root, "work.md");
    assert!(
        work.starts_with(&format!(
            "- [/] #task Compare exports ^exports\n{draft}\t- Keep the reader's local time.\n"
        )),
        "{work}"
    );
    let (_, entry) = work.split_once("🤖 **AGENT LOG**\n").expect("agent log");
    assert!(!entry.contains("```sase"), "{entry}");
    assert!(!entry.contains("My NEXT draft"), "{entry}");
    assert!(!entry.contains("Recipe not saved"), "{entry}");
}
