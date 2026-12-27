//! CLI coverage for `bob task split` births (`docs/task-split.md` §3,
//! `docs/task-instants.md` §Witness rule): every new task is born
//! `[created_at:: …] [created:: …]` from the one clock the command run
//! samples.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use crate::support::*;

const NOW: &str = "2026-12-14 19:15:42";

fn split_command(temp: &TempDir, vault: &Path, args: &[&str]) -> Command {
    let home = temp.path().join("home");
    fs::create_dir_all(&home).expect("create isolated home");
    let mut command = bob_command();
    command.args(["task", "split"]).args(args);
    command
        .env("BOB_DIR", vault)
        .env("BOB_NOW", NOW)
        .env("HOME", home)
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .env("NO_COLOR", "1");
    command
}

fn run(temp: &TempDir, vault: &Path, args: &[&str]) -> Output {
    let output = split_command(temp, vault, args)
        .output()
        .unwrap_or_else(|error| panic!("run bob task split {args:?}: {error}"));
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    output
}

fn split_vault(temp: &TempDir) -> PathBuf {
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("db.md"),
        "- [ ] #task Upgrade Postgres to 17 [created:: 2026-10-20] ^upgrade\n  - Ping Alice about the cutover window\n  - Write the rollback runbook\n    - include pg_dump timing\n",
    );
    vault
}

#[test]
fn split_births_every_new_task_at_the_run_minute() {
    let temp = TempDir::new("bob-task-split-birth");
    let vault = split_vault(&temp);
    run(&temp, &vault, &["-o", "db:upgrade", "-n", "1", "-n", "2"]);
    let after = fs::read_to_string(vault.join("db.md")).expect("read db");
    assert_eq!(
        after,
        "- [ ] #task Upgrade Postgres to 17 [created:: 2026-10-20] ^upgrade\n  - [[#^ping-alice-about|Ping Alice about the cutover window]]\n  - [[#^write-rollback|Write the rollback runbook]]\n- [ ] #task Ping Alice about the cutover window [created_at:: 2026-12-14T19:15] [created:: 2026-12-14] ^ping-alice-about\n  - 🪢 **LINKED FROM:** [[#^upgrade]] (💬 mentions)\n- [ ] #task Write the rollback runbook [created_at:: 2026-12-14T19:15] [created:: 2026-12-14] ^write-rollback\n  - 🪢 **LINKED FROM:** [[#^upgrade]] (💬 mentions)\n  - include pg_dump timing\n",
    );
}

#[test]
fn split_preview_and_commit_agree_on_agent_request_refusal() {
    let temp = TempDir::new("bob-task-split-agent-refusal");
    let vault = temp.path().join("vault");
    let before = concat!(
        "- [ ] #task Upgrade Postgres to 17 [created:: 2026-10-20] ^upgrade\n",
        "  - Ask an agent to run benchmarks #agent\n",
    );
    write_file(&vault.join("db.md"), before);
    let config = temp.path().join("config.yml");
    write_file(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");

    for args in [
        &["-d", "-o", "-f", "json", "db:upgrade", "-n", "1"][..],
        &["-o", "-f", "json", "db:upgrade", "-n", "1"][..],
    ] {
        let output = split_command(&temp, &vault, args)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_TEST_AGENT_NAME", "worker.7")
            .output()
            .expect("run bob task split");
        assert!(!output.status.success(), "{}", format_output(&output));
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("split JSON");
        assert_eq!(json["error"]["code"], "agent_request_refused", "{json}");
        assert_eq!(fs::read_to_string(vault.join("db.md")).unwrap(), before);
    }
}

/// The root note already uses both IDs, so the new task and its note take
/// free names there, and a link in a third note still opens the same rows.
#[test]
fn split_into_a_note_that_uses_the_ids_renames_them_and_repairs_links() {
    let temp = TempDir::new("bob-task-split-renames");
    let vault = temp.path().join("vault");
    let day = vault.join("2026/20261214.md");
    let launch = vault.join("projects/launch.md");
    let third = vault.join("third.md");
    write_file(
        &day,
        concat!(
            "- [ ] #task Deploy [created:: 2026-12-14] [root:: projects/launch] ^deploy\n",
            "  - [ ] Backups are current ^first-req\n",
            "    - Check the bucket ^bucket\n",
        ),
    );
    write_file(
        &launch,
        concat!(
            "# Launch\n\n## Tasks\n",
            "- [ ] #task Older [created:: 2026-12-01] ^First-Req\n",
            "  - Older bucket ^bucket\n",
        ),
    );
    write_file(
        &third,
        "[[2026/20261214#^first-req]] [[2026/20261214#^bucket]] [[projects/launch#^bucket]]\n",
    );
    let args = ["-o", "-f", "json", "2026/20261214:deploy", "-n", "1"];
    let preview = run(&temp, &vault, &[&["-d"][..], &args].concat());
    let live = run(&temp, &vault, &args);
    for output in [&preview, &live] {
        let json: serde_json::Value =
            serde_json::from_str(stdout(output).trim()).expect("split JSON");
        assert_eq!(
            json["renamed_block_ids"],
            serde_json::json!([
                {
                    "destination_path": "projects/launch.md",
                    "old_block_id": "first-req",
                    "new_block_id": "first-req-1",
                },
                {
                    "destination_path": "projects/launch.md",
                    "old_block_id": "bucket",
                    "new_block_id": "bucket-1",
                },
            ]),
            "{json}"
        );
        assert_eq!(json["splits"][0]["tasks"][0]["block_id"], "first-req-1");
    }
    let read = |path: &Path| fs::read_to_string(path).expect("read note");
    assert!(
        read(&day).ends_with(
            "  - [>] [[projects/launch#^first-req-1|Backups are current]]\n"
        ),
        "{}",
        read(&day)
    );
    let after = read(&launch);
    for (id, row) in [
        ("^First-Req", "Older"),
        ("^first-req-1", "Backups are current"),
        ("^bucket", "Older bucket"),
        ("^bucket-1", "Check the bucket"),
    ] {
        let rows: Vec<&str> = after
            .lines()
            .filter(|line| line.ends_with(&format!(" {id}")))
            .collect();
        assert_eq!(rows.len(), 1, "{id}: {after}");
        assert!(rows[0].contains(row), "{id}: {after}");
    }
    assert_eq!(
        read(&third),
        "[[projects/launch#^first-req-1]] [[projects/launch#^bucket-1]] [[projects/launch#^bucket]]\n"
    );
}

#[test]
fn split_names_a_rename_and_refuses_a_repeated_id() {
    let temp = TempDir::new("bob-task-split-rename-lines");
    let vault = temp.path().join("vault");
    let before = concat!(
        "- [ ] #task Deploy [created:: 2026-12-14] [root:: launch] ^deploy\n",
        "  - Ping Alice ^ping\n",
        "  - Ping Bob ^dup\n",
        "  - Ping Eve ^Dup\n",
    );
    write_file(&vault.join("2026/20261214.md"), before);
    write_file(&vault.join("launch.md"), "## Tasks\n- [ ] #task A ^ping\n");
    let output = run(
        &temp,
        &vault,
        &["-d", "2026/20261214:deploy", "-m", "Alice"],
    );
    let text = stdout(&output);
    assert!(
        text.contains("\n  ↻ ^ping is now ^ping-1 in launch.md\n"),
        "{text}"
    );

    let args = ["-o", "-f", "json", "2026/20261214:deploy", "-m", "Bob"];
    let output = split_command(&temp, &vault, &args)
        .output()
        .expect("run bob task split");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("split JSON");
    assert_eq!(json["error"]["code"], "split_duplicate_id", "{json}");
    assert_eq!(
        json["error"]["message"],
        "Lines 3 and 4 end in ^dup and ^Dup, the same ID to Obsidian — rename one first"
    );
    assert_eq!(
        fs::read_to_string(vault.join("2026/20261214.md")).unwrap(),
        before
    );
}
