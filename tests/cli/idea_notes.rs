//! Tasks in an idea note count as their owner's (`docs/idea-notes.md`).

use crate::support::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

const AREA: &str = "---\ntype: \"[[area]]\"\n---\n";
const OWNER: &str = "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\n\
    status: wip\ntask_type: SASE\ntask_refresh: 3\n\
    idea_note: \"[[sase_ideas]]\"\n---\n";
// The settings here belong to nobody, so no reader may use them.
const IDEAS: &str = "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n\
    task_type: WRONG\ntask_refresh: 30\n---\n";

fn json(vault: &Path, args: &[&str]) -> Value {
    let output = bob_command()
        .args(args)
        .args(["-f", "json"])
        .env("BOB_DIR", vault)
        .env("BOB_NOW", "2026-10-11 12:00:00")
        .output()
        .expect("run bob");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("JSON output")
}

fn vault(temp: &TempDir, name: &str, owner: &str, ideas: &str) -> PathBuf {
    let vault = temp.path().join(name);
    write_blocked_tasks_settings(&vault);
    write_file(&vault.join("dev.md"), AREA);
    write_file(&vault.join("sase.md"), owner);
    write_file(&vault.join("sase_ideas.md"), ideas);
    vault
}

#[test]
fn review_interval_comes_from_the_owner() {
    let temp = TempDir::new("bob-cli-idea-notes-freshness");
    let task = "- [ ] #task Due idea [fresh:: 2026-10-05]\n";
    let ideas = format!("{IDEAS}{task}");
    let without_key = OWNER.replace("idea_note: \"[[sase_ideas]]\"\n", "");
    let without_interval = OWNER.replace("task_refresh: 3\n", "");

    let row = |name: &str, owner: &str| {
        let vault = vault(&temp, name, owner, &ideas);
        let report = json(&vault, &["freshness", "list"]);
        report["queue"]
            .as_array()
            .expect("queue")
            .iter()
            .find(|row| row["text"] == "Due idea")
            .cloned()
    };
    // The owner has no tasks here, so its text comes straight from disk.
    let due = row("paired", OWNER).expect("three days have passed");
    assert_eq!(due["path"], "sase_ideas.md");
    assert_eq!(due["interval"], 3);
    assert_eq!(due["interval_source"], "note");

    // Reading follows the idea note's own `parent:`, not the owner's key.
    let due = row("no-key", &without_key).expect("three days have passed");
    assert_eq!(due["interval"], 3);

    // An owner with tasks of its own is read from the scan.
    let busy = format!("{OWNER}- [ ] #task Live work\n");
    let due = row("busy", &busy).expect("three days have passed");
    assert_eq!(due["interval"], 3);

    // Without a setting on the owner the default of 7 days applies, and the
    // idea note's own 30 is never read.
    assert_eq!(row("default", &without_interval), None);
    let old = ideas.replace("2026-10-05", "2026-10-01");
    let vault = vault(&temp, "old", &without_interval, &old);
    let report = json(&vault, &["freshness", "list"]);
    let due = &report["queue"][0];
    assert_eq!(due["text"], "Due idea");
    assert_eq!(due["interval"], 7);
    assert_eq!(due["interval_source"], "default");
}

#[test]
fn an_idea_note_has_no_ready_cap_of_its_own() {
    let temp = TempDir::new("bob-cli-idea-notes-ready");
    let ready = (0..9)
        .map(|n| format!("- [ ] #task Due {n} [fresh:: 2026-10-10]\n"))
        .collect::<String>();
    let vault = vault(&temp, "vault", OWNER, &format!("{IDEAS}{ready}"));
    let report = json(&vault, &["ready", "-a"]);
    let notes = report["notes"].as_array().expect("notes");
    let sase = notes
        .iter()
        .find(|note| note["path"] == "sase.md")
        .expect("the owner is listed");
    assert_eq!(sase["count"], 0);
    assert!(notes.iter().all(|note| note["path"] != "sase_ideas.md"));
}

#[test]
fn stats_credit_the_owner_wherever_the_task_sits() {
    let temp = TempDir::new("bob-cli-idea-notes-stats");
    let task =
        "- [ ] #task Parked [created:: 2026-10-09] [scheduled:: 2026-11-01] ^parked\n";
    let report = |name: &str, home: &str, owner: &str, ideas: &str| {
        let vault = vault(&temp, name, owner, ideas);
        write_file(
            &vault.join("2026/20261009.md"),
            &format!(
                "# 2026-10-09\n\n## Pomodoros\n\n\
                 - [x] (**09:00 - 09:30** [t:: 30m]) — SASE\n  \
                 - [[{home}#^parked]]\n"
            ),
        );
        let report = json(&vault, &["stats", "-r", "2026-10-09..2026-10-10"]);
        report["metrics"].as_array().expect("metrics").clone()
    };
    let owner_task = format!("{OWNER}{task}");
    let parked_task = format!("{IDEAS}{task}");
    let whole = report("whole", "sase", &owner_task, IDEAS);
    let split = report("split", "sase_ideas", OWNER, &parked_task);

    let mut credited = 0;
    for (whole, split) in whole.iter().zip(&split) {
        assert_eq!(whole["id"], split["id"]);
        let (whole, split) = (&whole["points"][0], &split["points"][0]);
        assert_eq!(whole["value"], split["value"]);
        for dimension in ["area", "root_parent", "project", "theme"] {
            assert_eq!(
                whole["parts"][dimension], split["parts"][dimension],
                "{dimension}"
            );
        }
        if split["parts"]["root_parent"]["sase.md"].is_number() {
            assert_eq!(
                split["parts"]["area"]["dev.md"],
                split["parts"]["root_parent"]["sase.md"]
            );
            credited += 1;
        }
    }
    // Both the 30 minutes and the created task reach the project.
    assert!(credited >= 2, "{credited} metrics credit sase.md");
}
