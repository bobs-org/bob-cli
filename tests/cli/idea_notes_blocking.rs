//! A project's parked tasks block and recover with it
//! (`docs/idea-notes.md`, "When the project is blocked").

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

const NOW: &str = "2026-10-05 09:30:00";
const DAY: &str = "## Pomodoros\n- [ ] () — FIX\n  - context\n";
const IDEAS: &str = "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n---\n";
const WAITS: &str = "  - ⛓️ **DEPENDS ON:** [[job#^prep]]\n";

struct Vault {
    _temp: TempDir,
    root: PathBuf,
    day: PathBuf,
}

impl Vault {
    /// `sase.md` with `tasks`, its idea note with `parked`, and one open task
    /// in `job.md`.
    fn new(name: &str, tasks: &str, parked: &str) -> Self {
        let temp = TempDir::new(name);
        let root = temp.path().join("vault");
        let day = root.join("2026/20261005.md");
        write_blocked_tasks_settings(&root);
        write_file(&day, DAY);
        write_file(
            &root.join("job.md"),
            "- [ ] #task Prep [id:: job__prep] ^prep\n",
        );
        write_file(
            &root.join("sase.md"),
            &format!(
                "---\ntype: \"[[project]]\"\nstatus: wip\n\
                 idea_note: \"[[sase_ideas]]\"\n---\n{tasks}"
            ),
        );
        write_file(&root.join("sase_ideas.md"), &format!("{IDEAS}{parked}"));
        Self {
            _temp: temp,
            root,
            day,
        }
    }

    /// The same project, already blocked by `job.md`.
    fn blocked(name: &str) -> Self {
        Self::new(
            name,
            &format!(
                "- [?] #task #prj Sase #hide [dependsOn:: job__prep] ^prj\n\
                 {WAITS}"
            ),
            "- [?] #task Parked #prj_is_blocked [p:: 2] ^parked\n",
        )
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.root.join(note)).expect("read note")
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
            .env("BOB_DAY_FILE", &self.day)
            .env("BOB_NOW", NOW)
            .output()
            .expect("run bob")
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("JSON output")
    }

    fn reconcile(&self) -> Value {
        self.json(&["task", "reconcile", "-f", "json"])
    }

    fn capture(&self, draft: &str) -> Value {
        self.json(&["capture", "-f", "json", "--", draft])
    }
}

fn find<'a>(rows: &'a Value, block_id: &str) -> &'a Value {
    rows.as_array()
        .expect("rows")
        .iter()
        .find(|row| row["block_id"] == block_id)
        .unwrap_or_else(|| panic!("no {block_id} in {rows}"))
}

#[test]
fn reconcile_blocks_and_frees_parked_tasks() {
    let vault = Vault::new(
        "bob-cli-idea-blocking-reconcile",
        &format!("- [ ] #task #prj Sase #hide ^prj\n{WAITS}"),
        "- [ ] #task Parked ^parked\n\
         - [?] #task Dated [scheduled:: 2026-11-01] ^dated\n",
    );
    // Reading follows the idea note's `parent:`, so the owner's key plays no
    // part here.
    let without_key = vault
        .read("sase.md")
        .replace("idea_note: \"[[sase_ideas]]\"\n", "");
    write_file(&vault.root.join("sase.md"), &without_key);

    let report = vault.reconcile();
    let row = find(&report["marked_blocked"], "parked");
    assert_eq!(row["path"], "sase_ideas.md");
    assert_eq!(row["reason_kinds"], json!(["project_dependency"]));
    assert_eq!(row["project_path"], "sase.md");
    for task in ["^parked", "^dated"] {
        let line = vault.line("sase_ideas.md", task);
        assert!(line.starts_with("- [?] "), "{line}");
        assert!(line.contains("#prj_is_blocked"), "{line}");
    }
    let settled = vault.read("sase_ideas.md");
    vault.reconcile();
    assert_eq!(
        vault.read("sase_ideas.md"),
        settled,
        "a second run is quiet"
    );

    let done = vault.read("job.md").replace("- [ ]", "- [x]");
    write_file(&vault.root.join("job.md"), &done);
    vault.reconcile();
    assert!(!vault.read("sase_ideas.md").contains("#prj_is_blocked"));
    assert!(vault.line("sase_ideas.md", "^parked").starts_with("- [ ] "));
    let dated = vault.line("sase_ideas.md", "^dated");
    assert!(dated.starts_with("- [?] "), "its own date holds: {dated}");
}

#[test]
fn a_project_does_not_wait_on_its_own_parked_task() {
    let vault = Vault::new(
        "bob-cli-idea-blocking-internal",
        "- [ ] #task #prj Sase #hide [dependsOn:: sase__parked] ^prj\n  \
         - ⛓️ **DEPENDS ON:** [[sase_ideas#^parked]]\n\
         - [ ] #task Live ^live\n",
        "- [ ] #task Parked [id:: sase__parked] ^parked\n",
    );
    let report = vault.reconcile();
    let warning = report["dependency_warnings"]
        .as_array()
        .expect("dependency warnings")
        .iter()
        .find(|row| row["kind"] == "project_internal_dependency")
        .unwrap_or_else(|| panic!("internal warning: {report}"));
    assert!(warning.to_string().contains("idea note"), "{warning}");
    let prj = vault.line("sase.md", "^prj");
    assert!(prj.starts_with("- [ ] "), "{prj}");
    assert!(!prj.contains("dependsOn"), "{prj}");
    for (note, task) in [("sase.md", "^live"), ("sase_ideas.md", "^parked")] {
        let line = vault.line(note, task);
        assert!(line.starts_with("- [ ] "), "{line}");
        assert!(!line.contains("#prj_is_blocked"), "{line}");
    }
}

#[test]
fn capture_blocks_parked_tasks_with_their_project() {
    let vault = Vault::new(
        "bob-cli-idea-blocking-capture",
        "- [ ] #task #prj Sase #hide ^prj\n- [ ] #task Live ^live\n",
        "- [*] #task Parked ^parked\n- [x] #task Old ^old\n",
    );
    write_file(
        &vault.day,
        "## Pomodoros\n- [ ] () — FIX\n  - [[sase_ideas#^parked]]\n  - context\n",
    );

    let refused = vault.run(&[
        "capture",
        "-f",
        "json",
        "--",
        "@sase+prj &sase_ideas:parked",
    ]);
    assert!(!refused.status.success(), "{}", stdout(&refused));
    let message = format!("{}{}", stdout(&refused), stderr(&refused));
    assert!(message.contains("idea note"), "{message}");

    let json = vault.capture("@sase+prj &job:prep");
    assert_eq!(json["dependency_update"]["blocked_residents"], 2, "{json}");
    let parked = vault.line("sase_ideas.md", "^parked");
    assert!(parked.starts_with("- [?] "), "{parked}");
    assert!(parked.contains("#prj_is_blocked"), "{parked}");
    assert!(vault.line("sase_ideas.md", "^old").starts_with("- [x] "));
    let day = fs::read_to_string(&vault.day).expect("read day");
    assert!(!day.contains("sase_ideas#^parked"), "{day}");
    // The parked task was Next, so its prerequisite takes over that lane.
    assert!(vault.line("job.md", "^prep").starts_with("- [*] "));
}

#[test]
fn closing_the_prerequisite_recovers_and_offers_parked_tasks() {
    let vault = Vault::blocked("bob-cli-idea-blocking-close");
    let json = vault.capture("!job:prep");
    let parked = find(&json["task_complete"]["unblocked"], "parked");
    assert_eq!(parked["note_path"], "sase_ideas.md");
    assert_eq!(parked["offer"]["group"], "project", "{parked}");
    assert_eq!(parked["offer"]["project"], "sase.md", "{parked}");
    let line = vault.line("sase_ideas.md", "^parked");
    assert!(line.starts_with("- [ ] "), "{line}");
    assert!(!line.contains("#prj_is_blocked"), "{line}");
}

#[test]
fn a_blocked_project_holds_parked_links_and_sub_projects() {
    let vault = Vault::blocked("bob-cli-idea-blocking-guard");
    let linked = vault.capture("@sase+parked!");
    let guard = &linked["link_guard"];
    assert_eq!(guard["reasons"], json!(["project_dependency"]), "{linked}");
    assert_eq!(guard["promoted"], json!(["job.md#^prep"]), "{linked}");
    let day = fs::read_to_string(&vault.day).expect("read day");
    assert!(!day.contains("sase_ideas#^parked"), "{day}");

    // Every tagged task of the project sits in the idea note.
    vault.capture("@sase^kid@ Sub-project");
    let kid = vault.line("sase_kid.md", "^prj");
    assert!(kid.starts_with("- [?] "), "{kid}");
    assert!(kid.contains("#prj_is_blocked"), "{kid}");
}

#[test]
fn the_blocks_picker_guards_the_owner_of_a_parked_task() {
    let vault = Vault::new(
        "bob-cli-idea-blocking-picker",
        "- [ ] #task #prj Sase #hide ^prj\n",
        "- [ ] #task Parked ^parked\n",
    );
    let draft = "@sase_ideas+parked *";
    let cursor = draft.len().to_string();
    let report = vault.json(&[
        "capture-complete",
        "-f",
        "json",
        "-c",
        &cursor,
        "--",
        draft,
    ]);
    let owner = find(&report["candidates"], "prj");
    assert_eq!(
        owner["disabled_reason"], "a project cannot depend on its own resident",
        "{owner}"
    );
    assert_eq!(owner["replacement"], "", "{owner}");
}
