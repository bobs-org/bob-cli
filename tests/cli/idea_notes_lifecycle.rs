//! A project's parked tasks are canceled, reopened, and counted with it
//! (`docs/idea-notes.md`, "When the project ends").

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

const NOW: &str = "2026-10-05 09:30:00";
const PRJ: &str = "- [ ] #task #prj Sase #hide ^prj\n";
const PARKED: &str =
    "- [?] #task Parked [p:: 2] [scheduled:: 2026-11-01] ^parked\n  - a note\n";

struct Vault {
    temp: TempDir,
    root: PathBuf,
}

impl Vault {
    /// `sase.md` with `tasks`, and its idea note with `parked`.
    fn new(name: &str, tasks: &str, parked: &str) -> Self {
        let temp = TempDir::new(name);
        let (root, _remote, _peer) = init_vault_sync_pair(&temp);
        write_blocked_tasks_settings(&root);
        write_file(
            &root.join("2026/20261005.md"),
            "## Pomodoros\n- [ ] () — FIX\n  - context\n",
        );
        write_file(
            &root.join("sase.md"),
            &format!(
                "---\ntype: \"[[project]]\"\nstatus: wip\n\
                 idea_note: \"[[sase_ideas]]\"\n---\n\n{tasks}"
            ),
        );
        write_file(
            &root.join("sase_ideas.md"),
            &format!(
                "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n---\n\n\
                 {parked}"
            ),
        );
        git_in(&root, ["add", "-A"]);
        git_in(&root, ["commit", "-q", "-m", "fixture"]);
        Self { temp, root }
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.root.join(note)).expect("read note")
    }

    fn write(&self, note: &str, text: &str) {
        write_file(&self.root.join(note), text);
    }

    fn line(&self, note: &str, needle: &str) -> String {
        self.read(note)
            .lines()
            .find(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle} in {note}"))
            .to_string()
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        bob_command()
            .args(args)
            .env("BOB_DIR", &self.root)
            .env("BOB_DAY_FILE", self.root.join("2026/20261005.md"))
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&self.temp))
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .output()
            .expect("run bob")
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("JSON output")
    }

    fn projects(&self, args: &[&str]) -> Value {
        let mut all = vec!["projects"];
        all.extend(args);
        all.extend(["-o", "-f", "json"]);
        self.json(&all)
    }

    fn tasks(&self) -> Value {
        let list = self.json(&["projects", "list", "-f", "json"]);
        list["projects"][0]["tasks"].clone()
    }
}

fn event<'a>(report: &'a Value, kind: &str) -> &'a Value {
    report["events"]
        .as_array()
        .expect("events")
        .iter()
        .find(|event| event["kind"] == kind)
        .unwrap_or_else(|| panic!("no {kind}: {report}"))
}

#[test]
fn cancel_takes_parked_tasks_and_reopen_brings_them_back() {
    let vault = Vault::new(
        "bob-cli-idea-lifecycle-round-trip",
        &format!("{PRJ}- [*] #task Live ^live\n"),
        &format!("{PARKED}- [x] #task Old ^old\n"),
    );
    let before = (vault.read("sase.md"), vault.read("sase_ideas.md"));

    let report = vault.projects(&["cancel", "sase"]);
    assert_eq!(report["cascade"]["tasks"], 2, "{report}");
    assert_eq!(report["cascade"]["notes"], 2, "{report}");
    let parked = vault.line("sase_ideas.md", "^parked");
    assert!(parked.starts_with("- [-] "), "{parked}");
    assert!(parked.contains("[cancelled:: 2026-10-05]"), "{parked}");
    assert!(
        vault
            .read("sase_ideas.md")
            .contains("— 📁 project canceled · [[sase#^prj|sase]]\n"),
        "{}",
        vault.read("sase_ideas.md")
    );
    assert!(vault.line("sase_ideas.md", "^old").starts_with("- [x] "));

    // A canceled project stays canceled: no later run revives a parked task.
    let canceled = vault.read("sase_ideas.md");
    vault.projects(&["sync"]);
    vault.json(&["task", "reconcile", "-f", "json"]);
    assert_eq!(vault.read("sase_ideas.md"), canceled);

    let report = vault.projects(&["reopen", "sase"]);
    assert_eq!(report["restore"]["tasks"], 2, "{report}");
    assert_eq!(report["restore"]["still_blocked"], 1, "{report}");
    // The run above listed the Cancel Log links under `^prj`; they are gone now.
    vault.json(&["task", "reconcile", "-f", "json"]);
    assert_eq!((vault.read("sase.md"), vault.read("sase_ideas.md")), before);
}

#[test]
fn reopen_finds_a_parked_task_that_went_home_while_canceled() {
    let vault = Vault::new("bob-cli-idea-lifecycle-home", PRJ, PARKED);
    vault.projects(&["cancel", "sase"]);
    // The mover takes closed tasks back to the main note.
    let ideas = vault.read("sase_ideas.md");
    let at = ideas.find("- [-] ").expect("canceled task");
    vault.write("sase_ideas.md", &ideas[..at]);
    let home = format!("{}{}", vault.read("sase.md"), &ideas[at..]);
    vault.write("sase.md", &home);

    vault.projects(&["reopen", "sase"]);
    assert!(
        vault.read("sase.md").ends_with(PARKED),
        "{}",
        vault.read("sase.md")
    );
}

#[test]
fn sync_finishes_a_hand_cancel_and_names_the_owner() {
    let vault = Vault::new("bob-cli-idea-lifecycle-sync", PRJ, PARKED);
    let canceled = vault
        .read("sase.md")
        .replace("- [ ] #task #prj", "- [-] #task #prj");
    vault.write("sase.md", &canceled);

    // Reconcile leaves the tasks to the cascade that is about to run.
    let ideas = vault.read("sase_ideas.md");
    let freed = ideas.replace(" [scheduled:: 2026-11-01]", "");
    vault.write("sase_ideas.md", &freed);
    vault.json(&["task", "reconcile", "-f", "json"]);
    assert_eq!(vault.read("sase_ideas.md"), freed, "held for the cascade");

    let report = vault.projects(&["sync"]);
    let cascade = event(&report, "cascade_canceled");
    assert_eq!(cascade["tasks"], 1, "{report}");
    assert_eq!(cascade["rows"][0]["path"], "sase_ideas.md", "{report}");

    // A task reopened by hand keeps its new state and loses the entry.
    let rescued = vault.read("sase_ideas.md").replace("- [-] ", "- [ ] ");
    vault.write("sase_ideas.md", &rescued);
    let report = vault.projects(&["sync"]);
    let cleared = event(&report, "cascade_cleared");
    assert_eq!(cleared["project"], "sase", "{report}");
    assert_eq!(cleared["path"], "sase.md", "{report}");
    assert_eq!(cleared["rows"][0]["path"], "sase_ideas.md", "{report}");
    assert!(!vault.read("sase_ideas.md").contains("CANCEL LOG"));
}

#[test]
fn counts_and_the_hidden_prj_include_parked_tasks() {
    let vault = Vault::new(
        "bob-cli-idea-lifecycle-counts",
        PRJ,
        &format!("{PARKED}- [ ] #task Due [scheduled:: 2026-10-05] ^due\n"),
    );
    assert_eq!(vault.tasks()["open"], 3);
    // A Blocked task is off the dashboard; one that is due is on it.
    assert_eq!(vault.tasks()["shown"], 1);
    vault.projects(&["sync"]);
    assert!(vault.line("sase.md", "^prj").contains("#hide"));

    let closed = vault
        .read("sase_ideas.md")
        .replace("- [?]", "- [x]")
        .replace("- [ ]", "- [x]");
    vault.write("sase_ideas.md", &closed);
    assert_eq!(vault.tasks()["open"], 1);
    vault.projects(&["sync"]);
    assert!(!vault.line("sase.md", "^prj").contains("#hide"));
}

#[test]
fn a_project_is_finished_only_when_both_notes_are_empty() {
    let vault = Vault::new(
        "bob-cli-idea-lifecycle-finished",
        &format!("{PRJ}- [ ] #task Live ^live\n"),
        "- [?] #task Parked [p:: 2] [scheduled:: 2026-11-01] ^parked\n",
    );
    let first = vault.json(&["capture", "-f", "json", "--", "!sase:live"]);
    assert!(!first.to_string().contains("project_finished"), "{first}");
    assert!(vault.line("sase.md", "^prj").contains("#hide"));

    let last = vault.json(&["capture", "-f", "json", "--", "!sase:parked"]);
    let row = last["task_complete"]["unblocked"]
        .as_array()
        .expect("unblocked rows")
        .iter()
        .find(|row| row["block_id"] == "prj")
        .unwrap_or_else(|| panic!("no ^prj row: {last}"));
    assert_eq!(row["note_path"], "sase.md", "{last}");
    assert_eq!(row["offer"]["group"], "project_finished", "{last}");
    assert!(!vault.line("sase.md", "^prj").contains("#hide"));
}

#[test]
fn an_open_prj_with_parked_tasks_cannot_be_merged_away() {
    let vault = Vault::new("bob-cli-idea-lifecycle-merge", PRJ, PARKED);
    vault.write("job.md", "- [ ] #task Target ^target\n");
    let output = vault.run(&[
        "task",
        "merge",
        "sase:prj",
        "-i",
        "job:target",
        "-d",
        "-f",
        "json",
    ]);
    assert!(!output.status.success(), "{}", stdout(&output));
    let report = format!("{}{}", stdout(&output), stderr(&output));
    assert!(report.contains("merge_project_open_work"), "{report}");
    assert!(report.contains("1 open resident task"), "{report}");
    assert_eq!(json!(vault.tasks()["open"]), 2);
}
