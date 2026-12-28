//! `bob agents accept|drop|redo` and claim `--supersedes` against a
//! fixture vault: the human-only actor guard, state conflicts, idempotent
//! retries, the task-complete write, and a one-link generation swap.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::Path;

const REQUEST: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";
const OTHER_REQUEST: &str = "0b9e8d7c-6a5f-4e3d-9c2b-1a0f9e8d7c6b";
const NOTE: &str = "agents/2026/bob-cli-k3.md";
const PINNED: &str = "agents:\n  writer: athena\n";
const AGENT_CONFIG: &str = "\
agents:
  writer: athena
agent:
  name_env:
    - BOB_TEST_AGENT_NAME
";

const WORK: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [/] #task Fix images from Google Keep! [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] ^gkeep-images
- [ ] #task Untouched neighbor ^neighbor
";

const REVIEW: &str = "---
parent: \"[[work]]\"
agent: bob-cli-k3
run: run-7f3a
task: \"[[work#^gkeep-images]]\"
project: bob-cli
mode: manual
origin: bind
state: review
state_since: \"2026-12-14T19:05:00+00:00\"
model: opus
host: athena
launched_at: \"2026-12-14T18:33:00+00:00\"
ended_at: \"2026-12-14T19:05:00+00:00\"
outcome: done
summary: Pictures copy into img/
verify: Run bob gkeep pull
evidence: 0
content: agent-authored
---
<!-- bob:agent:begin v1 -->
> [!success] ✓ Review · since 2026-12-14 19:05
> **Outcome:** done
> **Summary:** Pictures copy into img/
> **Verify:** Run bob gkeep pull

**Timeline**

- *2026-12-14 18:33* — running · picked up on athena
- *2026-12-14 19:05* — review
<!-- bob:agent:end -->

## Notes
";

const CLAIM_WORK: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [ ] #task Fix images from Google Keep! #agent ^gkeep-images
- [ ] #task Untouched neighbor ^neighbor
";

fn write_note(vault: &Path, relative: &str, contents: &str) {
    let path = vault.join(relative);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, contents).expect("write note");
}

fn read(vault: &Path, relative: &str) -> String {
    fs::read_to_string(vault.join(relative)).expect("read note")
}

fn review_vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-verbs-{tag}"));
    write_note(vault.path(), "work.md", WORK);
    write_note(vault.path(), NOTE, REVIEW);
    vault
}

fn claim_vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-verbs-{tag}"));
    write_note(vault.path(), "work.md", CLAIM_WORK);
    vault
}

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
        .env("BOB_NOW", "2026-12-14 19:10")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault.join("vault.lock"));
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run bob agents")
}

fn writer(vault: &Path, args: &[&str]) -> std::process::Output {
    agents_on(vault, "athena", PINNED, &[], args)
}

fn json(output: &std::process::Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("invalid JSON ({error}):\n{}", format_output(output))
    })
}

#[test]
fn accept_completes_the_task_and_retries_as_a_no_op() {
    let vault = review_vault("accept");
    // Without the setting, even the same words on a LINKS line are inert.
    write_note(vault.path(), "reports.md", WAITING);
    let output =
        writer(vault.path(), &["accept", "-a", "bob-cli-k3", "-f", "json"]);
    assert_success(&output);
    let payload = json(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["state"], "accepted");
    assert_eq!(payload["task_changed"], true);
    assert_eq!(payload.get("task_left_open"), None);
    assert_eq!(payload.get("close_after"), None);
    assert_eq!(read(vault.path(), "reports.md"), WAITING);
    let work = read(vault.path(), "work.md");
    assert!(
        work.contains("- [x] #task Fix images from Google Keep!"),
        "{work}"
    );
    assert!(work.contains("- [ ] #task Untouched neighbor"), "{work}");
    let note = read(vault.path(), NOTE);
    assert!(note.contains("state: accepted"), "{note}");

    let retry = writer(
        vault.path(),
        &["accept", "-a", "bob-cli-k3", "-s", "review", "-f", "json"],
    );
    assert_success(&retry);
    let payload = json(&retry);
    assert_eq!(payload["changed"], false);
    assert_eq!(payload["state"], "accepted");
    assert_eq!(read(vault.path(), "work.md"), work);
    assert_eq!(read(vault.path(), NOTE), note);
}

const CLOSE_AFTER: &str = "\
agents: {writer: athena}
relations: {close_after_labels: [closed after]}
questions: {type: QUESTION, album: question}
";
const WAITING: &str = "- [ ] #task Read report ^read\n  - 🪢 **LINKS:** closed after [[work#^gkeep-images]]\n";

#[test]
fn accept_reports_only_closed_and_held_tasks_and_shares_the_close_minute() {
    let vault = review_vault("accept-waiting");
    let root = vault.path();
    let untouched = "\
- [ ] #task Answer it [type:: QUESTION] ^q
  - 🪢 **LINKS:** closed after [[work#^gkeep-images]]
- [ ] #task In the plan ^planned
  - 🪢 **LINKS:** closed after [[work#^gkeep-images]]
- [ ] #task Waiting for both ^both
  - 🪢 **LINKS:** closed after [[work#^gkeep-images]] • closed after [[work#^neighbor]]
";
    write_note(root, "reports.md", &format!("{WAITING}{untouched}"));
    write_note(
        root,
        "2026/20261214.md",
        "## Pomodoros\n\n- [ ] CAPTURE ()\n  - [[reports#^planned]]\n",
    );
    let args = ["accept", "-a", "bob-cli-k3", "-f", "json"];
    let output = agents_on(root, "athena", CLOSE_AFTER, &[], &args);
    assert_success(&output);
    let payload = json(&output);
    let notice = &payload["close_after"];
    assert_eq!(notice["closed"].as_array().unwrap().len(), 1, "{notice}");
    let row = &notice["closed"][0];
    assert_eq!(row["path"], "reports.md");
    assert_eq!(row["block_id"], "read");
    assert_eq!(row["before"], "- [ ] #task Read report ^read");
    let after = "- [x] #task Read report [closed_at:: 2026-12-14T19:10] [completion:: 2026-12-14] ^read";
    assert_eq!(row["after"], after);
    let reports = read(root, "reports.md");
    assert!(
        reports.starts_with(after) && reports.ends_with(untouched),
        "{reports}"
    );
    assert!(read(root, "work.md").contains("[closed_at:: 2026-12-14T19:10]"));
    assert_eq!(notice["held"].as_array().unwrap().len(), 2, "{notice}");
    assert_eq!(notice["held"][0]["reason"], "question");
    assert_eq!(notice["held"][1]["reason"], "planned_today");
    assert!(notice.get("waiting").is_none());
    assert!(notice["message"]
        .as_str()
        .unwrap()
        .contains("also closed “Read report”"));

    write_note(root, "reports.md", WAITING);
    let retry = agents_on(root, "athena", CLOSE_AFTER, &[], &args);
    assert_success(&retry);
    assert_eq!(json(&retry).get("close_after"), None);
    assert_eq!(read(root, "reports.md"), WAITING);
}

#[test]
fn accept_follows_an_embedded_close_back_into_the_bound_note() {
    let vault = review_vault("accept-embedded");
    let root = vault.path();
    let work = WORK.replace(
        "^gkeep-images\n",
        "^gkeep-images\n  - ![[extra#^embedded]]\n",
    );
    write_note(
        root,
        "work.md",
        &format!("{work}  - 🪢 **LINKS:** closed after [[extra#^embedded]]\n"),
    );
    write_note(root, "extra.md", "- [ ] #task Extra ^embedded\n");
    write_note(root, "reports.md", "- [ ] #task No ID\r\n  - 🪢 **LINKS:** closed after [[work#^neighbor]]");
    let output = agents_on(
        root,
        "athena",
        CLOSE_AFTER,
        &[],
        &["accept", "-a", "bob-cli-k3"],
    );
    assert_success(&output);
    let work = read(root, "work.md");
    assert_eq!(work.matches("[x]").count(), 2, "{work}");
    assert!(read(root, "extra.md").contains("[x] #task Extra"));
    assert_eq!(read(root, "reports.md"), "- [x] #task No ID [closed_at:: 2026-12-14T19:10] [completion:: 2026-12-14]\r\n  - 🪢 **LINKS:** closed after [[work#^neighbor]]");
    assert!(
        stdout(&output)
            .contains("also closed “Untouched neighbor” and “No ID”"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn an_interrupted_accept_finishes_the_bound_task_before_any_waiting_file() {
    let vault = review_vault("accept-interrupted");
    let root = vault.path();
    // This path sorts before work.md.
    write_note(root, "ahead.md", WAITING);
    let args = ["accept", "-a", "bob-cli-k3", "-f", "json"];
    let output = agents_on(
        root,
        "athena",
        CLOSE_AFTER,
        &[("BOB_AGENTS_TEST_FAIL_AFTER_TASK_WRITE", "1")],
        &args,
    );
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert_eq!(json(&output)["error"]["code"], "fault_injected");
    assert!(read(root, "work.md").contains("[x] #task Fix images"));
    assert_eq!(read(root, "ahead.md"), WAITING);
    assert_eq!(read(root, NOTE), REVIEW);

    let retry = agents_on(root, "athena", CLOSE_AFTER, &[], &args);
    assert_success(&retry);
    assert_eq!(json(&retry)["state"], "accepted");
    assert_eq!(json(&retry).get("close_after"), None);
    assert_eq!(read(root, "ahead.md"), WAITING);
}

const MAIL: &str = "\
---
type: \"[[mail]]\"
content: untrusted-email
gmail_thread_id: 00aa11bb22cc33dd
title: Lantern quote
who: Pat Example
---
Made-up body
";

#[test]
fn accept_reports_an_email_task_it_leaves_open() {
    let work = WORK.replace(
        "Fix images from Google Keep!",
        "Answer [[lantern-quote|Lantern quote]]",
    );
    let vault = review_vault("accept-email");
    write_note(vault.path(), "mail/2026/lantern-quote.md", MAIL);
    write_note(vault.path(), "work.md", &work);
    let accept = ["accept", "-a", "bob-cli-k3", "-f", "json"];
    let output = writer(vault.path(), &accept);
    assert_success(&output);
    let payload = json(&output);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["state"], "accepted");
    assert_eq!(payload["task_changed"], false);
    assert_eq!(payload["task_left_open"], "gmail");
    assert_eq!(read(vault.path(), "work.md"), work);

    let retry = json(&writer(vault.path(), &accept));
    assert_eq!(retry["changed"], false);
    assert_eq!(retry.get("task_left_open"), None);

    write_note(vault.path(), NOTE, REVIEW);
    let human = writer(vault.path(), &accept[..3]);
    assert_success(&human);
    assert_eq!(
        stdout(&human),
        "ok Updated agents/2026/bob-cli-k3.md: review → accepted\n  \
         The email task is still open. Close it yourself when you are done \
         with the thread.\n"
    );
    assert_eq!(read(vault.path(), "work.md"), work);
}

#[test]
fn accept_refuses_to_close_an_email_subtask() {
    let work = WORK
        .replace("^gkeep-images\n", "^gkeep-images\n\t- ![[#^neighbor]]\n")
        .replace("Untouched neighbor", "Answer [[lantern-quote]]");
    let vault = review_vault("accept-email-subtask");
    write_note(vault.path(), "mail/2026/lantern-quote.md", MAIL);
    write_note(vault.path(), "work.md", &work);
    let output =
        writer(vault.path(), &["accept", "-a", "bob-cli-k3", "-f", "json"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let error = &json(&output)["error"];
    assert_eq!(error["code"], "mail_close_confirmation_required");
    let message = error["message"].as_str().expect("message");
    assert!(message.contains("`^neighbor` in work.md"), "{message}");
    assert_eq!(read(vault.path(), "work.md"), work);
    assert_eq!(read(vault.path(), NOTE), REVIEW);
}

#[test]
fn accept_refuses_running() {
    let vault = review_vault("accept-running");
    write_note(
        vault.path(),
        NOTE,
        &REVIEW.replace("state: review", "state: running"),
    );
    let output =
        writer(vault.path(), &["accept", "-a", "bob-cli-k3", "-f", "json"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(json(&output)["error"]["code"], "state_conflict");
    assert_eq!(read(vault.path(), "work.md"), WORK);
}

#[test]
fn drop_sets_dropped_and_never_touches_the_task() {
    let vault = review_vault("drop");
    let output =
        writer(vault.path(), &["drop", "-a", "bob-cli-k3", "-f", "json"]);
    assert_success(&output);
    let payload = json(&output);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["state"], "dropped");
    assert_eq!(read(vault.path(), "work.md"), WORK);
    let note = read(vault.path(), NOTE);
    assert!(note.contains("state: dropped"), "{note}");

    let retry = writer(
        vault.path(),
        &["drop", "-a", "bob-cli-k3", "-s", "review", "-f", "json"],
    );
    assert_success(&retry);
    assert_eq!(json(&retry)["changed"], false);
    assert_eq!(read(vault.path(), "work.md"), WORK);
    assert_eq!(read(vault.path(), NOTE), note);
}

#[test]
fn drop_refuses_running() {
    let vault = review_vault("drop-running");
    write_note(
        vault.path(),
        NOTE,
        &REVIEW.replace("state: review", "state: running"),
    );
    let output =
        writer(vault.path(), &["drop", "-a", "bob-cli-k3", "-f", "json"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(json(&output)["error"]["code"], "state_conflict");
}

#[test]
fn redo_writes_a_change_request_and_needs_replace_for_new_feedback() {
    let vault = review_vault("redo");
    let feedback = vault.path().join("feedback.txt");
    fs::write(&feedback, "please add tests\n").expect("feedback");
    let output = writer(
        vault.path(),
        &[
            "redo",
            "-a",
            "bob-cli-k3",
            "-F",
            feedback.to_str().expect("utf8"),
            "-f",
            "json",
        ],
    );
    assert_success(&output);
    let payload = json(&output);
    assert_eq!(payload["changed"], true);
    let first_id = payload["change_request"]["id"].as_str().expect("id");
    assert!(!first_id.is_empty());
    assert_eq!(payload["change_request"]["feedback"], "please add tests");
    let note = read(vault.path(), NOTE);
    assert!(note.contains("change_request:"), "{note}");
    assert!(note.contains("**Requested changes**"), "{note}");

    let retry = writer(
        vault.path(),
        &[
            "redo",
            "-a",
            "bob-cli-k3",
            "-F",
            feedback.to_str().expect("utf8"),
            "-f",
            "json",
        ],
    );
    assert_success(&retry);
    assert_eq!(json(&retry)["changed"], false);
    assert_eq!(json(&retry)["change_request"]["id"], first_id);

    fs::write(&feedback, "different please\n").expect("feedback");
    let conflict = writer(
        vault.path(),
        &[
            "redo",
            "-a",
            "bob-cli-k3",
            "-F",
            feedback.to_str().expect("utf8"),
            "-f",
            "json",
        ],
    );
    assert_eq!(
        conflict.status.code(),
        Some(2),
        "{}",
        format_output(&conflict)
    );
    assert_eq!(json(&conflict)["error"]["code"], "redo_pending");

    let replaced = writer(
        vault.path(),
        &[
            "redo",
            "-a",
            "bob-cli-k3",
            "-F",
            feedback.to_str().expect("utf8"),
            "-R",
            "-f",
            "json",
        ],
    );
    assert_success(&replaced);
    let payload = json(&replaced);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["change_request"]["feedback"], "different please");
    assert_ne!(payload["change_request"]["id"], first_id);
}

#[test]
fn redo_refuses_empty_feedback() {
    let vault = review_vault("redo-empty");
    let feedback = vault.path().join("empty.txt");
    fs::write(&feedback, "  \n").expect("empty");
    let output = writer(
        vault.path(),
        &[
            "redo",
            "-a",
            "bob-cli-k3",
            "-F",
            feedback.to_str().expect("utf8"),
            "-f",
            "json",
        ],
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(json(&output)["error"]["code"], "invalid_value");
}

#[test]
fn human_only_verbs_refuse_an_agent_signature() {
    let vault = review_vault("actor");
    let feedback = vault.path().join("feedback.txt");
    fs::write(&feedback, "please add tests\n").expect("feedback");
    let feedback_path = feedback.to_str().expect("utf8");
    let accept = ["accept", "-a", "bob-cli-k3", "-f", "json"];
    let drop = ["drop", "-a", "bob-cli-k3", "-f", "json"];
    let redo = [
        "redo",
        "-a",
        "bob-cli-k3",
        "-F",
        feedback_path,
        "-f",
        "json",
    ];
    for args in [accept.as_slice(), drop.as_slice(), redo.as_slice()] {
        let output = agents_on(
            vault.path(),
            "athena",
            AGENT_CONFIG,
            &[("BOB_TEST_AGENT_NAME", "research")],
            args,
        );
        assert_eq!(
            output.status.code(),
            Some(2),
            "{} {}",
            args[0],
            format_output(&output)
        );
        let payload = json(&output);
        assert_eq!(payload["error"]["code"], "agent_refused", "{}", args[0]);
        let message = payload["error"]["message"].as_str().expect("message");
        assert!(
            message.contains("agents cannot settle, drop or redo agent work"),
            "{message}"
        );
    }
    assert_eq!(read(vault.path(), "work.md"), WORK);
    assert_eq!(read(vault.path(), NOTE), REVIEW);
}

#[test]
fn bind_supersedes_swaps_the_one_agent_link() {
    let vault = claim_vault("supersedes");
    let first = writer(
        vault.path(),
        &[
            "bind",
            "-t",
            "work.md#^gkeep-images",
            "-a",
            "sase-k3",
            "-s",
            "claimed",
            "-o",
            "dispatch",
            "-q",
            REQUEST,
            "-B",
            "sase-k3",
            "-p",
            "Bob CLI",
            "-m",
            "direct",
            "-f",
            "json",
        ],
    );
    assert_success(&first);
    let second = writer(
        vault.path(),
        &[
            "bind",
            "-t",
            "work.md#^gkeep-images",
            "-a",
            "sase-k4",
            "-s",
            "claimed",
            "-o",
            "dispatch",
            "-q",
            OTHER_REQUEST,
            "-B",
            "sase-k4",
            "-U",
            "sase-k3",
            "-z",
            "small",
            "-V",
            "private",
            "-p",
            "Bob CLI",
            "-m",
            "direct",
            "-f",
            "json",
        ],
    );
    assert_success(&second);
    let payload = json(&second);
    assert_eq!(payload["changed"], true);
    let work = read(vault.path(), "work.md");
    assert!(
        work.contains("[[agents/2026/sase-k4|🤖 sase-k4]]"),
        "{work}"
    );
    assert!(
        !work.contains("[[agents/2026/sase-k3|🤖 sase-k3]]"),
        "{work}"
    );
    assert_eq!(work.matches("[[agents/").count(), 1, "{work}");
    let prior = read(vault.path(), "agents/2026/sase-k3.md");
    assert!(prior.contains("next: sase-k4"), "{prior}");
    let fresh = read(vault.path(), "agents/2026/sase-k4.md");
    assert!(fresh.contains("size: small"), "{fresh}");
    assert!(fresh.contains("visibility: private"), "{fresh}");

    let retry = writer(
        vault.path(),
        &[
            "bind",
            "-t",
            "work.md#^gkeep-images",
            "-a",
            "sase-k4",
            "-s",
            "claimed",
            "-o",
            "dispatch",
            "-q",
            OTHER_REQUEST,
            "-B",
            "sase-k4",
            "-U",
            "sase-k3",
            "-z",
            "small",
            "-V",
            "private",
            "-p",
            "Bob CLI",
            "-m",
            "direct",
            "-f",
            "json",
        ],
    );
    assert_success(&retry);
    assert_eq!(json(&retry)["changed"], false);
    assert_eq!(read(vault.path(), "work.md"), work);
}
