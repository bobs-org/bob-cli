//! `unresolved_block_link` through the real binary: a dry run and a capture
//! say the same thing, and the warning never depends on mention mirrors.

use crate::support::*;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-22 10:20:00";

fn fixture(name: &str) -> (TempDir, PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_blocked_tasks_settings(&vault);
    write_file(&vault.join("day.md"), "## Pomodoros\n- [ ] Placeholder\n");
    write_file(&vault.join("mac_inbox.md"), "## Tasks\n");
    write_file(
        &vault.join("sase_bob.md"),
        "## Tasks\n- [ ] #task Ship ^ship\n",
    );
    (temp, vault)
}

fn capture(vault: &Path, draft: &str, args: &[&str]) -> std::process::Command {
    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .args(args)
        .arg("--")
        .arg(draft)
        .env("BOB_DAY_FILE", vault.join("day.md"))
        .env("BOB_NOW", NOW);
    command
}

fn json(command: &mut std::process::Command) -> serde_json::Value {
    let output = command.output().expect("run capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

#[test]
fn a_dry_run_and_a_capture_agree_with_mentions_on_or_off() {
    let draft = "Plan [[mac_inbox#^add-card]] and [[sase_bob#^nope]]\n\nAdd card @sase_bob^add-card\n\nBook [[bob_trip#^prj]] [[sase_bob#^add-card]]";
    let expected = serde_json::json!([
        {
            "code": "unresolved_block_link",
            "message": "[[mac_inbox#^add-card]] finds nothing. Did you mean [[sase_bob#^add-card]]?",
        },
        {
            "code": "unresolved_block_link",
            "message": "[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope.",
        },
        {
            "code": "unresolved_block_link",
            "message": "[[bob_trip#^prj]] finds nothing. There is no bob_trip note.",
        },
    ]);
    for mentions in [true, false] {
        for args in [&["-f", "json", "--dry-run"][..], &["-f", "json"][..]] {
            let (temp, vault) = fixture("bob-cli-unresolved-agree");
            let config = temp.path().join("config.yml");
            write_file(
                &config,
                &format!("relations:\n  linked_from_mentions: {mentions}\n"),
            );
            let result = json(
                capture(&vault, draft, args).env("BOB_CONFIG_FILE", config),
            );
            assert_eq!(result["warnings"], expected, "{mentions} {args:?}");
            assert_eq!(result["captures"].as_array().map(Vec::len), Some(3));
            let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
                .expect("read inbox");
            assert_eq!(
                inbox.contains("Plan [[mac_inbox#^add-card]]"),
                args.len() == 2,
                "a real capture saves the text as typed:\n{inbox}"
            );
        }
    }
}

#[test]
fn a_suggestion_opens_the_new_task_alone() {
    let draft = "See [[mac_inbox#^buy]]\n\nBuy @sase_bob^buy";
    let twin = |existing: &str| {
        let (temp, vault) = fixture("bob-cli-unresolved-twin");
        write_file(
            &vault.join("sase_bob.md"),
            &format!("## Tasks\n- [ ] #task Ship ^ship\n{existing}"),
        );
        (temp, vault)
    };
    for args in [&["-f", "json", "--dry-run"][..], &["-f", "json"][..]] {
        let (_temp, vault) = twin("\n> Existing ^pay\n");
        let result = json(&mut capture(&vault, draft, args));
        assert_eq!(
            result["warnings"],
            serde_json::json!([{
                "code": "unresolved_block_link",
                "message": "[[mac_inbox#^buy]] finds nothing. \
                            Did you mean [[sase_bob#^buy]]?",
            }]),
            "{args:?}"
        );
        // A line that already answers to the name keeps the task from
        // taking it, so no suggestion can open two blocks.
        for existing in ["\n> Existing ^buy\n", "- Existing ^BUY\n"] {
            let (_temp, vault) = twin(existing);
            let output =
                capture(&vault, draft, args).output().expect("run capture");
            assert!(!output.status.success(), "{existing} {args:?}");
            assert!(
                stdout(&output).contains("already exists in"),
                "{existing} {args:?}: {}",
                format_output(&output)
            );
        }
    }
}

#[test]
fn terminal_output_prints_the_warning_and_succeeds() {
    let (_temp, vault) = fixture("bob-cli-unresolved-human");
    let output = capture(&vault, "Plan [[sase_bob#^nope]]", &[])
        .output()
        .expect("run capture");
    assert_success(&output);
    assert!(
        stderr(&output).contains(
            "[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope."
        ),
        "{}",
        format_output(&output)
    );
}

#[test]
fn a_broken_link_from_the_clipboard_is_not_the_drafts() {
    let (temp, vault) = fixture("bob-cli-unresolved-clip");
    let clipboard = temp.path().join("clipboard");
    write_executable(
        &clipboard,
        "#!/bin/sh\nprintf 'From elsewhere [[sase_bob#^gone]]\\n'\n",
    );
    let result = json(
        capture(&vault, "Read [[sase_bob#^nope]] %c", &["-f", "json"])
            .env("BOB_CLIPBOARD_CMD", &clipboard),
    );
    let messages: Vec<&str> = result["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .filter_map(|warning| warning["message"].as_str())
        .collect();
    assert_eq!(
        messages,
        ["[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope."]
    );
    let inbox =
        fs::read_to_string(vault.join("mac_inbox.md")).expect("read inbox");
    assert!(inbox.contains("[[sase_bob#^gone]]"), "{inbox}");
}

#[test]
fn a_draft_without_broken_links_reports_no_warnings() {
    for draft in ["Buy milk", "See [[sase_bob#^ship]]", "See [[sase_bob]]"] {
        let (_temp, vault) = fixture("bob-cli-unresolved-quiet");
        for args in [&["-f", "json", "--dry-run"][..], &["-f", "json"][..]] {
            let result = json(&mut capture(&vault, draft, args));
            assert!(
                result.get("warnings").is_none_or(|warnings| {
                    warnings.as_array().is_some_and(Vec::is_empty)
                }),
                "{draft}: {result}"
            );
        }
    }
}
