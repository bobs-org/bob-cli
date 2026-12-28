//! Command-level checks for filing a task and undoing a promotion.

use std::{fs, process::Output};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    support::*, vault_merge::Clones, vault_sync::read_vault_sync_status,
};

fn task(temp: &TempDir, args: &[&str]) -> Output {
    let home = temp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    bob_command()
        .arg("task")
        .args(args)
        .env("BOB_DIR", temp.path().join("vault"))
        .env("BOB_NOW", "2026-12-27 09:31:15")
        .env("BOB_DAY_FILE", temp.path().join("vault/2026/20261227.md"))
        .env("BOB_VAULT_SYNC_NOTIFY", "0")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(temp))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(temp))
        .env("HOME", home)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob task")
}

fn demote(temp: &TempDir, args: &[&str], status: i32) -> Value {
    let result = task(temp, &[&["demote", "-f", "json"][..], args].concat());
    assert_eq!(
        result.status.code(),
        Some(status),
        "{}",
        format_output(&result)
    );
    let doc: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(doc["ok"], status == 0, "{doc}");
    assert_eq!(doc["schema_version"], 1);
    doc
}

#[test]
fn preview_matches_the_branch_and_the_files_committed_in_write_order() {
    let clones = Clones::new("demote-rename");
    let from = concat!(
        "- [ ] #task Accept empty input [priority:: high] [scheduled:: 2026-12-28] [type:: BUILD] ^empty\n",
        "\t- Example from support ^sample\n",
    );
    let to = "- [ ] #task Ship import ^ship\n\t- [>] [[db#^empty]]\n\t- [ ] Other ^Sample\n- [ ] #task Other task ^empty\n";
    let links = "See [[db#^empty]] and [[db#^sample|the example]].\n";
    clones.share(&[("db.md", from), ("ui.md", to), ("log.md", links)]);
    write_file(&clones.vault.join("other.md"), "Leave staged\n");
    git_in(&clones.vault, ["add", "other.md"]);
    let before = tree_files(&clones.vault);
    let human = task(&clones.temp, &["demote", "--dry-run", "db:empty"]);
    assert_success(&human);
    for text in [
        "- [ ] Accept empty input ^empty-1",
        "- Example from support ^sample-1",
        "1 note",
        "2 links kept",
        "priority = high",
        "scheduled = 2026-12-28",
        "type = BUILD",
        "^sample → ^sample-1",
    ] {
        assert!(
            stdout(&human).contains(text),
            "missing {text}: {}",
            stdout(&human)
        );
    }
    let dry = demote(&clones.temp, &["-d", "db:empty"], 0);
    assert_eq!(dry["git"]["mode"], "dry_run");
    assert_eq!(dry["applied_paths"], json!([]));
    assert_eq!(tree_files(&clones.vault), before);
    assert!(!vault_sync_lock_file(&clones.temp).exists());
    assert!(!vault_sync_state_file(&clones.temp).exists());

    let live = demote(&clones.temp, &["--offline", "[[db#^empty]]"], 0);
    for field in [
        "task",
        "home",
        "rows",
        "requirements",
        "notes",
        "dropped",
        "links_kept",
        "renamed_block_ids",
        "repaired_files",
        "planned_paths",
        "write_images",
    ] {
        assert_eq!(dry[field], live[field], "{field}");
    }
    assert_eq!(live["home"]["block_id"], "empty-1");
    assert_eq!(live["home"]["owner"]["block_id"], "ship");
    assert_eq!(
        live["rows"],
        json!([
            "\t- [ ] Accept empty input ^empty-1",
            "\t\t- Example from support ^sample-1"
        ])
    );
    assert_eq!(live["dropped"].as_array().unwrap().len(), 3);
    assert_eq!(live["renamed_block_ids"][1]["new_block_id"], "sample-1");
    assert_eq!(live["repaired_files"][0]["link_count"], 2);
    assert_eq!(live["links_kept"], 2);
    let paths = json!(["ui.md", "log.md", "db.md"]);
    for field in ["applied_paths", "planned_paths"] {
        assert_eq!(live[field], paths);
    }
    assert_eq!(live["git"]["mode"], "offline");
    assert_eq!(live["git"]["commit"]["paths"], paths);
    assert_eq!(
        live["git"]["commit"]["sha"],
        stdout(&git_in(&clones.vault, ["rev-parse", "HEAD"])).trim()
    );
    assert_eq!(
        stdout(&git_in(&clones.vault, ["diff", "--cached", "--name-only"])),
        "other.md\n"
    );
    assert_eq!(clones.read("db.md"), "");
    assert_eq!(
        clones.read("log.md"),
        "See [[ui#^empty-1]] and [[ui#^sample-1|the example]].\n"
    );
    let hash = |text: &str| hex::encode(Sha256::digest(text));
    let expected: Vec<_> = [("ui.md", to), ("log.md", links), ("db.md", from)]
        .into_iter()
        .map(|(path, old)| {
            json!({
                "path": path,
                "before_sha256": hash(old),
                "after_sha256": hash(&clones.read(path)),
            })
        })
        .collect();
    assert_eq!(live["write_images"], json!(expected));
}

#[test]
fn a_plain_note_returns_to_its_exact_row_after_split() {
    let temp = TempDir::new("demote-note");
    let file = temp.path().join("vault/db.md");
    let before = "- [ ] #task Ship import ^ship\n\t- Example from support ^sample\n\t\t- Use commas ^csv\n";
    write_file(&file, before);
    assert_success(&task(&temp, &["split", "-o", "db:ship", "-n", "1"]));
    let promoted = fs::read_to_string(&file).unwrap();
    assert!(promoted.contains("#task Example"), "{promoted}");
    let no_home = demote(&temp, &["-o", "db:sample"], 1);
    assert_eq!(no_home["error"]["code"], "demote_no_home");
    assert_eq!(fs::read_to_string(&file).unwrap(), promoted);
    let done = demote(&temp, &["-o", "db:sample", "--row", "db.md:2"], 0);
    assert_eq!(done["home"]["kind"], "note");
    assert_eq!(done["home"]["line"], 2);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
}

#[test]
fn a_bad_row_or_two_destinations_are_usage_errors() {
    let temp = TempDir::new("demote-usage");
    for row in ["db", "db:0", "db:-1", ":4", "db:abc"] {
        let result = demote(&temp, &["db:empty", "-R", row], 2);
        assert_eq!(result["error"]["code"], "demote_row_invalid");
    }
    let both = task(
        &temp,
        &["demote", "db:empty", "-R", "db:2", "-i", "db:ship"],
    );
    assert_eq!(both.status.code(), Some(2));
    assert!(!vault_sync_lock_file(&temp).exists());
}

#[test]
fn a_finished_pomodoro_on_an_earlier_day_refuses_preview_and_write() {
    let temp = TempDir::new("demote-pomodoro");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("db.md"),
        "- [ ] #task Ship ^ship\n\t- [>] [[#^empty]]\n- [ ] #task Draw ^empty\n",
    );
    write_file(
        &vault.join("2026/20261225.md"),
        "## Pomodoros\n\n- [x] (**0900-0930** [t:: 30m])\n\t- ~~[[db#^EMPTY]]~~\n",
    );
    let before = tree_files(&vault);
    for mode in ["--dry-run", "--offline"] {
        let doc = demote(&temp, &[mode, "db:empty"], 1);
        assert_eq!(doc["error"]["code"], "demote_pomodoro", "{doc}");
        assert_eq!(doc["error"]["merge_works"], true);
        assert!(doc["error"]["message"]
            .as_str()
            .unwrap()
            .contains("2026/20261225.md:4"));
        assert_eq!(doc["planned_paths"], json!([]));
        assert_eq!(doc["applied_paths"], json!([]));
        assert_eq!(tree_files(&vault), before);
    }
}

#[test]
fn sync_recognizes_the_new_row_even_when_it_has_a_new_name() {
    let clones = Clones::new("demote-sync");
    clones.share(&[
        ("db.md", "- [ ] #task Draw ^empty\n"),
        ("ui.md", "- [ ] #task Ship ^ship\n\t- Old note ^empty\n"),
        ("links.md", "See [[db#^empty]].\n"),
    ]);
    let doc = demote(&clones.temp, &["db:empty", "--into", "ui:ship"], 0);
    assert_eq!(doc["home"]["kind"], "task");
    assert_eq!(doc["home"]["block_id"], "empty-1");
    assert_eq!(doc["owner_notes_filed"], 1);
    assert!(clones
        .read("ui.md")
        .contains("- [ ] Draw [created_at:: 2026-12-27T09:31] ^empty-1"));
    assert_eq!(doc["git"]["pre_sync"]["ok"], true);
    assert_eq!(doc["git"]["post_sync"]["ok"], true);
    clones.assert_published();
    assert_eq!(
        read_vault_sync_status(&clones.temp)["pending_task_losses"],
        json!([])
    );
    assert!(clones.journal("mac").is_empty());
}

#[test]
fn the_commit_alone_cannot_hide_a_real_loss() {
    let clones = Clones::new("demote-missing");
    let before = "- [ ] #task Ship ^ship\n\t- [>] [[#^empty]]\n- [ ] #task Draw ^empty\n";
    clones.share(&[("db.md", before), ("links.md", "See [[db#^empty]].\n")]);
    demote(&clones.temp, &["db:empty", "-o"], 0);
    write_file(
        &clones.vault.join("db.md"),
        "- [ ] #task Ship ^ship\n\n```\n- [ ] Draw ^empty\n```\n",
    );
    clones.sync();
    let status = read_vault_sync_status(&clones.temp);
    assert_eq!(status["pending_task_losses"][0]["id"], "empty", "{status}");
}

#[test]
fn carried_mentions_move_in_the_same_batch_and_reconcile_is_idle() {
    let temp = TempDir::new("demote-mention");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("2026/20261227.md"),
        "## Pomodoros\n\n- [ ] ()\n",
    );
    write_file(
        &vault.join("db.md"),
        "- [ ] #task Draw ^empty\n\t- See [[other#^sample]]\n",
    );
    write_file(
        &vault.join("ui.md"),
        "- [ ] #task Ship ^ship\n\t- [>] [[db#^empty]]\n",
    );
    write_file(
        &vault.join("other.md"),
        "- [ ] #task Create sample ^sample\n",
    );
    assert_success(&task(&temp, &["reconcile", "-r", "0"]));
    let target = vault.join("other.md");
    assert!(fs::read_to_string(&target)
        .unwrap()
        .contains("[[db#^empty]] (💬 mentions)"));
    let result = demote(&temp, &["db:empty", "-o"], 0);
    assert_eq!(
        result["applied_paths"],
        json!(["ui.md", "other.md", "db.md"])
    );
    assert_eq!(result["links_kept"], 0);
    assert!(fs::read_to_string(&target)
        .unwrap()
        .contains("[[ui#^ship]] (💬 mentions)"));
    let after = tree_files(&vault);
    assert_success(&task(&temp, &["reconcile", "-r", "0"]));
    assert_eq!(tree_files(&vault), after);
}
