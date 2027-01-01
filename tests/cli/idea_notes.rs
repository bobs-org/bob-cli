//! Tasks in an idea note count as their owner's (`docs/idea-notes.md`).

use crate::support::*;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Output,
};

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

const CONFIG: &str = "\
timezone: America/New_York
agents: {writer: athena}
relations: {close_after_labels: [closed after]}
questions: {type: QUESTION, album: question}
types: {QUESTION: auto, SASE: auto}
task_templates:
  - id: wash
    name: Wash
    draft: Wash the car @sase^wash-car
";
const PARKED: &str = "\n## Tasks\n\n\
    - [ ] #task Wash the car #agent ^wash-car\n  - [ ] Buy soap ^soap\n  \
    - Rinse first\n\
    - [ ] #task What wax? [type:: QUESTION] ^wax\n\
    - [ ] #task Paint the fence ^fence\n\
    - [ ] #task Dry the car ^dry\n  - 🪢 **LINKS:** closed after [[#^shut]]\n\
    - [x] #task Shut the hood ✅ 2026-10-11 ^shut\n";
const DAY_FILE: &str = "2026/20261011.md";
const TODAY: &str = "## Pomodoros\n\n- [ ] (**1130-1230**) — SASE\n  \
    - work\n- [ ] () — LATER\n";

/// A vault where every command below has something to do.
struct Pair {
    temp: TempDir,
    vault: PathBuf,
}

impl Pair {
    fn new(owner: &str, ideas: &str) -> Self {
        let temp = TempDir::new("bob-cli-idea-notes-commands");
        let vault = vault(&temp, "vault", owner, ideas);
        write_file(&temp.path().join("bob.yml"), CONFIG);
        write_file(
            &vault.join("work.md"),
            "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\nstatus: wip\n\
             ---\n\n## Tasks\n\n- [ ] #task Other work ^other\n",
        );
        write_file(&vault.join(DAY_FILE), TODAY);
        write_file(
            &vault.join("bank.md"),
            "---\ntype: \"[[bank]]\"\nparent: \"[[dev]]\"\n---\n",
        );
        write_file(
            &vault.join("bank/2026-10.md"),
            "---\nmonth: 2026-10\n---\n\n# October\n\n## Fri Oct 9\n\
             - [ ] $4.79 Car Wash ^bank-a1b2c3d4\n",
        );
        Self { temp, vault }
    }

    fn parked() -> Self {
        Self::new(OWNER, &format!("{IDEAS}{PARKED}"))
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        let home = self.temp.path().join("home");
        std::fs::create_dir_all(&home).expect("home");
        bob_command()
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_CONFIG_FILE", self.temp.path().join("bob.yml"))
            .env("BOB_DAY_FILE", self.vault.join(DAY_FILE))
            .env("BOB_NOW", "2026-10-11 12:00:00")
            .env("BOB_SNOOZE_NOTIFY_SINK", self.temp.path().join("notify"))
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&self.temp))
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .env("HOME", home)
            .env("HOSTNAME", "athena")
            .env("NO_COLOR", "1")
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .output()
            .expect("run bob")
    }

    fn read(&self, note: &str) -> String {
        std::fs::read_to_string(self.vault.join(note)).expect("read note")
    }
}

/// Commands that take the address of a task, with `{}` for the note. Each
/// writes something unless it is in [`READS`]. Steps split by `|` run one
/// after the other.
const COMMANDS: &[&str] = &[
    "task merge -i work:other {}:wash-car",
    "task merge -i {}:wash-car work:other",
    "task merge -i {}:wash-car -D plan work:other",
    "task move {} work -b wash-car",
    "task move {} work -b wash-car -b fence",
    "task move -t work {}:wash-car {}:fence",
    "task demote {}:fence -i {}:wash-car",
    "task split -o {}:wash-car -n 1",
    "task relate -t work:other {}:wash-car",
    "task relate -t {}:wash-car work:other",
    "task close-after {}:shut",
    "agents refuse -t {}:wash-car -r why -F fix -o dispatch",
    "agents bind -t {}:wash-car -a sase-k3",
    "agents today -w -t {}:wash-car",
    "questions answer {}:wax Carnauba.",
    "snooze add {}:wash-car 15:30",
    "snooze add {}:wash-car 15:30|snooze drop {}:wash-car",
    "snooze add {}:wash-car 15:30|snooze wake {}:wash-car",
    "bank flag a1b2c3d4 -a {}#^wash-car",
];

const READS: &[&str] = &[
    "agents requests -t {}:wash-car",
    "agents requests -t {}:wash-car -m",
    "agents requests -t {}.md#^wash-car",
    "agents requests -t [[{}#^wash-car]]",
    "types suggest {}:wash-car",
];

fn words(command: &str, note: &str) -> Vec<String> {
    let command = command.replace("{}", note);
    let words = command.split(' ').map(str::to_string);
    words.chain(["-f".into(), "json".into()]).collect()
}

fn steps(pair: &Pair, command: &str, note: &str) -> Value {
    let reports = command.split('|').map(|step| {
        let args = words(step, note);
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        let output = pair.run(&args);
        assert!(
            output.status.success(),
            "{step}\n{}",
            format_output(&output)
        );
        serde_json::from_str::<Value>(stdout(&output).trim())
            .expect("JSON output")
    });
    reports.collect()
}

#[test]
fn commands_find_a_parked_task_from_its_owners_name() {
    let untouched = tree_files(&Pair::parked().vault).len();
    for command in COMMANDS.iter().chain(READS) {
        let (found, named) = (Pair::parked(), Pair::parked());
        let report = steps(&found, command, "sase");
        let expected = steps(&named, command, "sase_ideas");
        let relative = |pair: &Pair| {
            tree_files(&pair.vault)
                .into_iter()
                .map(|(path, bytes)| {
                    let path = path
                        .strip_prefix(&pair.vault)
                        .map(Path::to_path_buf)
                        .unwrap_or(path);
                    (path, String::from_utf8_lossy(&bytes).into_owned())
                })
                .collect::<Vec<_>>()
        };
        let after = relative(&found);
        assert_eq!(after, relative(&named), "{command}");
        assert_eq!(found.read("sase.md"), OWNER, "{command}");
        for (path, text) in &after {
            let path = path.display();
            assert!(!text.contains("[[sase#"), "{command} {path}\n{text}");
        }
        let wrote = after != relative(&Pair::parked());
        assert_eq!(wrote, COMMANDS.contains(command), "{command}");
        assert!(after.len() >= untouched);
        if READS.contains(command) {
            assert_eq!(report, expected, "{command}");
        }
    }
}

#[test]
fn commands_refuse_an_id_that_both_notes_use() {
    let owner = format!("{OWNER}{PARKED}");
    let ideas = format!("{IDEAS}{PARKED}");
    for command in COMMANDS.iter().chain(READS) {
        let pair = Pair::new(&owner, &ideas);
        let before = tree_files(&pair.vault);
        let step = command.split('|').next_back().unwrap();
        let args = words(step, "sase");
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        let output = pair.run(&args);
        assert!(!output.status.success(), "{step}");
        let text = format_output(&output);
        assert!(text.contains("task_in_both_notes"), "{step}\n{text}");
        assert!(
            text.contains("is in both sase.md and sase_ideas.md"),
            "{step}\n{text}"
        );
        assert_eq!(tree_files(&pair.vault), before, "{step}");
    }
}

#[test]
fn a_move_by_id_takes_all_its_tasks_from_one_note() {
    let owner = format!("{OWNER}\n## Tasks\n\n- [ ] #task Live work ^live\n");
    let pair = Pair::new(&owner, &format!("{IDEAS}{PARKED}"));
    let before = tree_files(&pair.vault);
    let refuse = |args: &[&str], code: &str, says: &str| {
        let output = pair.run(
            &[&["task", "move", "sase", "work", "-f", "json"], args].concat(),
        );
        let text = format_output(&output);
        assert!(!output.status.success(), "{text}");
        assert!(text.contains(code) && text.contains(says), "{text}");
        assert_eq!(tree_files(&pair.vault), before);
    };
    let both = ["-b", "live", "-b", "wash-car"];
    refuse(&both, "move_two_sources", "bob task move --to work");
    let mixed = ["-m", "Live", "-b", "wash-car"];
    refuse(&mixed, "move_two_sources", "bob task move --to work");
    let gone = ["-b", "wash-car", "-b", "gone"];
    refuse(&gone, "move_selector_zero", "no task ^gone in sase.md");
}

#[test]
fn a_guarded_write_finds_a_parked_task() {
    let pair = Pair::parked();
    let request = steps(&pair, "agents requests -t {}:wash-car", "sase");
    let text = |key: &str| request[0]["request"][key].as_str().unwrap();
    let occurrence = request[0]["request"]["occurrence"].to_string();
    let anchor = |pair: &Pair| {
        pair.run(&[
            "agents",
            "anchor",
            "-t",
            "sase:wash-car",
            "-f",
            "json",
            "-e",
            text("intent_digest"),
            "-R",
            text("note_revision"),
            "-n",
            &occurrence,
            "-o",
            "dispatch",
        ])
    };
    let output = anchor(&pair);
    assert_success(&output);
    assert!(
        stdout(&output).contains("sase_ideas.md"),
        "{}",
        stdout(&output)
    );
    let owner = format!("{OWNER}{PARKED}");
    let output = anchor(&Pair::new(&owner, &format!("{IDEAS}{PARKED}")));
    assert!(format_output(&output).contains("task_in_both_notes"));
}

#[test]
fn an_idless_key_stays_with_its_note() {
    let pair = Pair::new(OWNER, &format!("{IDEAS}- [ ] #task Bare idea\n"));
    let output = pair.run(&["agents", "requests", "-t", "sase.md@00000000"]);
    assert!(!output.status.success());
    assert!(!format_output(&output).contains("sase_ideas"));
}

#[test]
fn a_template_task_that_was_parked_is_not_added_again() {
    let args = ["templates", "-f", "json"];
    let state = |pair: &Pair| {
        let output = pair.run(&args);
        let text = stdout(&output);
        let report: Value = serde_json::from_str(text.trim()).expect("JSON");
        report["templates"][0].clone()
    };
    let parked = state(&Pair::parked());
    assert_eq!(parked["tasks"][0]["state"], "open", "{parked:#}");
    let missing = state(&Pair::new(OWNER, IDEAS));
    assert_eq!(missing["tasks"][0]["state"], "missing", "{missing:#}");
    let owner = format!("{OWNER}{PARKED}");
    let both = state(&Pair::new(&owner, &format!("{IDEAS}{PARKED}")));
    assert_eq!(
        both["problems"][0]["code"], "task_in_both_notes",
        "{both:#}"
    );
}

/// Run a command that reads or writes `vault`, apart from this machine.
fn run(temp: &TempDir, vault: &Path, args: &[&str]) -> Output {
    let state = temp.path().join("state");
    std::fs::create_dir_all(&state).expect("state directory");
    bob_command()
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", "2026-10-11 12:00:00")
        .env("HOME", temp.path().join("home"))
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", state.join("vault.lock"))
        .env("BOB_VAULT_SYNC_STATE_FILE", state.join("vault-sync.json"))
        .env("XDG_STATE_HOME", &state)
        .output()
        .expect("run bob")
}

fn read(vault: &Path, note: &str) -> String {
    std::fs::read_to_string(vault.join(note)).expect("read note")
}

/// A pair where only the idea note uses `^kite-plan` and `^Parked`.
fn paired_vault(temp: &TempDir) -> PathBuf {
    let owner = format!("{OWNER}\n## Tasks\n\n- [ ] #task Live work ^live\n");
    let ideas = format!(
        "{IDEAS}\n## Tasks\n\n- [?] #task Kite plan [p:: 2] ^kite-plan\n\
         - [?] #task Parked [p:: 3] ^Parked\n"
    );
    vault(temp, "vault", &owner, &ideas)
}

#[test]
fn capture_keeps_block_ids_unique_across_the_pair() {
    let temp = TempDir::new("bob-cli-idea-notes-capture-ids");
    let vault = paired_vault(&temp);
    let before = (read(&vault, "sase.md"), read(&vault, "sase_ideas.md"));
    // A typed ID, and a named row, each in a case the note does not use.
    for draft in ["New work @sase^parked", "New work @sase\n- why ^parked"] {
        let refused = run(&temp, &vault, &["capture", draft]);
        assert!(!refused.status.success(), "{}", format_output(&refused));
        assert!(
            stderr(&refused).contains("sase_ideas"),
            "{}",
            format_output(&refused)
        );
    }
    assert_eq!(
        (read(&vault, "sase.md"), read(&vault, "sase_ideas.md")),
        before
    );
    let parsed = run(
        &temp,
        &vault,
        &[
            "capture-parse",
            "-f",
            "json",
            "New work @sase\n- why ^parked",
        ],
    );
    assert_success(&parsed);
    assert!(
        stdout(&parsed).contains("^parked is already used in sase_ideas"),
        "{}",
        stdout(&parsed)
    );
    // The same words in a note outside the pair are free to use it.
    assert_success(&run(&temp, &vault, &["capture", "New @dev^parked"]));
}

#[test]
fn an_id_cannot_be_assigned_when_the_other_note_has_it() {
    let temp = TempDir::new("bob-cli-idea-notes-task-id");
    let vault = paired_vault(&temp);
    let owner = format!("{}- [ ] #task Kite plan\n", read(&vault, "sase.md"));
    write_file(&vault.join("sase.md"), &owner);
    let picker = run(
        &temp,
        &vault,
        &[
            "capture-complete",
            "-c",
            "10",
            "-a",
            "-f",
            "json",
            "@sase+kite",
        ],
    );
    assert_success(&picker);
    let rows: Value =
        serde_json::from_str(stdout(&picker).trim()).expect("JSON output");
    let row = rows["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .find(|row| row["requires_block_id"] == true)
        .unwrap_or_else(|| panic!("no task without an ID: {rows}"));
    assert_eq!(row["block_id_suggestions"][0], "kite-plan-2", "{row}");

    let task = row["ref"].as_str().expect("task ref");
    let assign = |id: &str| {
        run(
            &temp,
            &vault,
            &["capture-task-id", "-r", "sase", "-t", task, "-i", id],
        )
    };
    let refused = assign("kite-plan");
    assert!(!refused.status.success(), "{}", format_output(&refused));
    assert!(
        stderr(&refused).contains("already exists in sase_ideas.md"),
        "{}",
        format_output(&refused)
    );
    assert_eq!(read(&vault, "sase.md"), owner);
    assert_success(&assign("kite-plan-2"));
}

#[test]
fn a_hand_move_into_an_idea_note_names_its_owner() {
    let temp = TempDir::new("bob-cli-idea-notes-move");
    let vault = paired_vault(&temp);
    let before = read(&vault, "sase.md");
    let into = ["task", "move", "-o", "sase", "sase_ideas", "-b", "live"];
    let refused = run(&temp, &vault, &into);
    assert!(!refused.status.success(), "{}", format_output(&refused));
    assert!(
        stderr(&refused).contains("use its owner @sase"),
        "{}",
        format_output(&refused)
    );
    assert_eq!(read(&vault, "sase.md"), before);

    // Without an owner to name, it still says what the note is.
    let orphan = read(&vault, "sase_ideas.md").replace("[[sase]]", "[[gone]]");
    write_file(&vault.join("sase_ideas.md"), &orphan);
    let refused = run(&temp, &vault, &into);
    assert!(
        stderr(&refused).contains("choose an area or project"),
        "{}",
        format_output(&refused)
    );
}

#[test]
fn a_bank_task_cannot_start_in_an_idea_note() {
    let pair = Pair::parked();
    let output = pair.run(&["bank", "flag", "a1b2c3d4", "-r", "sase_ideas"]);
    assert_eq!(output.status.code(), Some(2));
    let text = format_output(&output);
    assert!(
        text.contains("sase_ideas holds parked tasks; use @sase"),
        "{text}"
    );
}

#[test]
fn a_moved_task_gets_an_id_that_is_free_in_the_pair() {
    let temp = TempDir::new("bob-cli-idea-notes-move-ids");
    let vault = paired_vault(&temp);
    write_file(
        &vault.join("dev.md"),
        &format!("{AREA}\n## Tasks\n\n- [ ] #task Other kite ^kite-plan\n"),
    );
    write_file(&vault.join("log.md"), "See [[dev#^kite-plan]].\n");
    let moved = run(
        &temp,
        &vault,
        &["task", "move", "-o", "dev", "sase", "-b", "kite-plan"],
    );
    assert_success(&moved);
    assert!(read(&vault, "sase.md").contains("Other kite"));
    assert!(read(&vault, "sase.md").contains("^kite-plan-1"));
    assert_eq!(read(&vault, "log.md"), "See [[sase#^kite-plan-1]].\n");

    // A task that only crosses the pair keeps its ID.
    let moved = run(
        &temp,
        &vault,
        &["task", "move", "-o", "sase_ideas", "sase", "-b", "Parked"],
    );
    assert_success(&moved);
    assert!(
        read(&vault, "sase.md").contains("^Parked\n"),
        "{}",
        read(&vault, "sase.md")
    );
}

#[test]
fn a_merge_finds_tasks_in_an_idea_note() {
    let temp = TempDir::new("bob-cli-idea-notes-merge");
    let vault = paired_vault(&temp);
    let merged = run(
        &temp,
        &vault,
        &[
            "task",
            "merge",
            "-o",
            "-i",
            "sase_ideas:kite-plan",
            "sase:live",
        ],
    );
    assert_success(&merged);
    let ideas = read(&vault, "sase_ideas.md");
    assert!(ideas.contains("Live work"), "{ideas}");
    assert!(read(&vault, "sase.md").contains("- [-] #task Live work"));
}

#[test]
fn an_agent_on_a_parked_task_belongs_to_the_owner() {
    let temp = TempDir::new("bob-cli-idea-notes-agents");
    let vault = paired_vault(&temp);
    let bound = run(
        &temp,
        &vault,
        &["agents", "bind", "-t", "sase_ideas:kite-plan", "-a", "k3"],
    );
    assert_success(&bound);
    let note = read(&vault, "agents/2026/k3.md");
    assert!(note.contains("parent: \"[[sase]]\""), "{note}");
    assert!(
        note.contains("task: \"[[sase_ideas#^kite-plan]]\""),
        "{note}"
    );
}

#[test]
fn closed_tasks_in_an_idea_note_are_not_archived_from_there() {
    let temp = TempDir::new("bob-cli-idea-notes-archive");
    let vault = paired_vault(&temp);
    let done = "- [x] #task Old [completion:: 2026-09-01]";
    let owner = format!("{}{done} ^old\n", read(&vault, "sase.md"));
    let ideas = format!("{}{done} ^older\n", read(&vault, "sase_ideas.md"));
    write_file(&vault.join("sase.md"), &owner);
    write_file(&vault.join("sase_ideas.md"), &ideas);
    let archived = run(&temp, &vault, &["task", "archive", "-t", "1"]);
    assert_success(&archived);
    // The owner shows that this run does archive.
    assert!(read(&vault, "done/sase_done.md").contains("^old\n"));
    assert_eq!(read(&vault, "sase_ideas.md"), ideas);
    assert!(!vault.join("done/sase_ideas_done.md").exists());
}
