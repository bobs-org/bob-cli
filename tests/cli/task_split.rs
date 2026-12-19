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
