//! Every task picker finds a task by its agent, from one cache of agent
//! notes. The contract is "Find a task by its agent" in docs/agents.md.
use std::{fs, path::Path, process::Output};

use serde_json::{json, Value};

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");
const DAY: &str = "2026/20260710.md";
const LINK: &str = "[[agents/2026/k3|🤖 k3]]";

/// `k3` works for the bead `sase-281`. Its tasks have titles longer than any
/// app limit, and each decoy says `sase-281` at the start of a short one.
fn vault() -> Harness {
    let harness = Harness::new();
    harness.write(
        ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        r##"{
          "globalFilter": "#task",
          "statusSettings": {
            "coreStatuses": [
              {"symbol": " ", "name": "Ready", "type": "TODO"},
              {"symbol": "x", "name": "Done", "type": "DONE"},
              {"symbol": "/", "name": "In Progress", "type": "IN_PROGRESS"}
            ],
            "customStatuses": [
              {"symbol": "?", "name": "Blocked", "type": "ON_HOLD"}
            ]
          }
        }"##,
    );
    let long = "long words ".repeat(40);
    let long = long.trim_end();
    harness.write(
        "sase.md",
        format!(
            "---\ntype: \"[[area]]\"\n---\n# Tasks\n\n\
             - [ ] #task sase-281 decoy ^decoy\n\
             - [/] #task sase-281 active decoy ^adecoy\n\
             - [x] #task sase-281 closed decoy [completion:: 2026-07-02] ^cdecoy\n\
             - [ ] #task {long} {LINK} [id:: sase__cap] ^cap\n\
             - [/] #task Active {long} {LINK} ^act\n\
             - [ ] #task Second {long} [id:: sase__second] ^second\n\
             - [?] #task Next {long} {LINK} [dependsOn:: sase__cap] ^next\n\
             - [?] #task Held {long} {LINK} \
             [dependsOn:: sase__cap, sase__second] ^held\n\
             - [x] #task Closed {long} {LINK} [completion:: 2026-07-01] ^closed\n\
             - [ ] #task Missing {long} {LINK}\n"
        ),
    );
    harness.write(
        "done/sase_done.md",
        format!("- [x] #task Archived {long} [completion:: 2026-07-01] ^old\n"),
    );
    // The decoy is on Today, which leads `!` for ordinary matches.
    harness.write(
        DAY,
        "## Pomodoros\n\n- [ ] (**1200-1230**) Work\n  - [[sase#^decoy]]\n",
    );
    harness.write(
        "agents/2026/k3.md",
        "---\nagent: k3\nbead: sase-281\nfor_bead: sase-7\n---\n",
    );
    harness.write(
        "agents/2026/sase-150.md",
        "---\nagent: sase-150\ntask: \"[[sase_done#^old]]\"\n---\n",
    );
    age(&harness);
    harness
}

fn age(harness: &Harness) {
    for note in ["sase.md", "done/sase_done.md", DAY] {
        harness.age_file(&harness.vault().join(note));
    }
    for note in fs::read_dir(harness.vault().join("agents/2026")).unwrap() {
        harness.age_file(&note.unwrap().path());
    }
}

fn run(harness: &Harness, args: &[&str], bypass: bool) -> Output {
    let output = harness
        .command(Path::new(BOB_BIN), args, bypass)
        .env("BOB_DAY_FILE", harness.vault().join(DAY))
        .output()
        .expect("run bob");
    assert!(output.status.success(), "{args:?}: {output:?}");
    output
}

fn complete(
    harness: &Harness,
    draft: &str,
    flags: &[&str],
    bypass: bool,
) -> Output {
    let vault = harness.vault().to_str().expect("UTF-8 vault");
    let cursor = draft.len().to_string();
    let mut args =
        vec!["capture-complete", "-b", vault, "-c", &cursor, "-f", "json"];
    args.extend(flags);
    args.extend(["--", draft]);
    run(harness, &args, bypass)
}

fn dry_run(harness: &Harness, draft: &str) -> Value {
    let vault = harness.vault().to_str().expect("UTF-8 vault");
    let args = [
        "capture",
        "--dry-run",
        "-b",
        vault,
        "-f",
        "json",
        "--",
        draft,
    ];
    json_of(&run(harness, &args, false))
}

fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("JSON output")
}

struct Picker {
    context: &'static str,
    draft: &'static str,
    flags: &'static [&'static str],
    /// Lists closed tasks instead of open ones.
    closed: bool,
}

const fn picker(
    context: &'static str,
    draft: &'static str,
    flags: &'static [&'static str],
) -> Picker {
    Picker {
        context,
        draft,
        flags,
        closed: false,
    }
}

const fn closed(
    context: &'static str,
    draft: &'static str,
    flags: &'static [&'static str],
) -> Picker {
    Picker {
        context,
        draft,
        flags,
        closed: true,
    }
}

const PICKERS: &[Picker] = &[
    picker("wikilink_task", "((", &[]),
    picker("wikilink_task", "((", &["-O"]),
    picker("wikilink_task", "((", &["--links-only", "--task-links"]),
    closed("wikilink_task", "((", &["-C"]),
    picker("task_link", ":", &[]),
    picker("task_goto", "", &["-g", "tasks"]),
    closed("task_goto", "", &["-g", "tasks", "-C"]),
    picker("active_task", "^", &[]),
    picker("task_dependency", "&", &[]),
    closed("task_dependency", "&", &["-C"]),
    picker("blocked_task", "Create a report *", &[]),
    picker("relation_to", "~", &[]),
    closed("relation_to", "~", &["-C"]),
    picker("relation_from", "~~", &[]),
    closed("relation_from", "~~", &["-C"]),
    picker("task_complete", "!", &[]),
    picker("task_parent", "+", &[]),
    picker("project_task_move", "Make packet @sase^new@\n- ^", &[]),
    picker("project_task_move", "Make packet @sase^new@\n- :", &[]),
    picker("task", "@sase+", &[]),
    picker("pomodoro_block_id", "@sase:", &[]),
];

fn candidates(json: &Value) -> &Vec<Value> {
    json["candidates"].as_array().expect("candidates")
}

fn is_decoy(row: &Value) -> bool {
    row["text"].as_str().unwrap().starts_with("sase-281")
}

#[test]
fn every_task_picker_sends_agent_ids_and_ranks_the_id_first() {
    let harness = vault();
    for picker in PICKERS {
        let name = format!("{} {:?}", picker.draft, picker.flags);
        let all =
            json_of(&complete(&harness, picker.draft, picker.flags, false));
        assert_eq!(all["context"], picker.context, "{name}");
        let rows = candidates(&all);
        for row in rows {
            let text = row["text"].as_str().unwrap();
            let expected = if is_decoy(row) || text.starts_with("Second") {
                Value::Null
            } else if text.starts_with("Archived") {
                json!(["sase-150"])
            } else {
                assert!(text.len() > 400, "{name}: {row}");
                json!(["sase-281", "k3", "sase-7"])
            };
            assert_eq!(row["agent_ids"], expected, "{name}: {row}");
        }
        let tagged = rows
            .iter()
            .filter(|row| row["agent_ids"][0] == "sase-281")
            .count();
        assert!(tagged > 0, "{name} has an eligible task: {all}");

        // The exact ID, then the ID with a role, lead every decoy.
        for (query, decoys) in [("sase-281", true), ("SASE-281--review", false)]
        {
            let draft = format!("{}{query}", picker.draft);
            let found =
                json_of(&complete(&harness, &draft, picker.flags, false));
            assert_eq!(found["context"], picker.context, "{draft}");
            let found = candidates(&found);
            assert!(found.len() >= tagged, "{draft}: {found:?}");
            for row in &found[..tagged] {
                assert_eq!(row["agent_ids"][0], "sase-281", "{draft}: {row}");
            }
            assert!(
                found[tagged..].iter().all(|row| decoys && is_decoy(row)),
                "{draft}: {found:?}"
            );
        }
        if picker.closed && picker.context == "wikilink_task" {
            let draft = format!("{}sase-150", picker.draft);
            let found =
                json_of(&complete(&harness, &draft, picker.flags, false));
            assert_eq!(candidates(&found).len(), 1, "{draft}");
        }
    }
}

#[test]
fn block_id_surfaces_carry_ids_only_on_go_to_task_rows() {
    let harness = vault();
    let browse = json_of(&complete(&harness, "@sase^", &[], false));
    let rows = browse["block_id"]["goto"]["rows"].as_array().unwrap();
    let ids = |block_id: &str| {
        &rows
            .iter()
            .find(|row| row["block_id"] == block_id)
            .unwrap_or_else(|| panic!("{block_id} in {rows:?}"))["agent_ids"]
    };
    assert_eq!(*ids("cap"), json!(["sase-281", "k3", "sase-7"]));
    assert_eq!(*ids("old"), json!(["sase-150"]), "the paired archive");
    assert_eq!(*ids("decoy"), Value::Null);

    // A new ID has suggestions, never task candidates to search.
    for draft in ["@sase^", "@sase^new", "New project @sase^new@"] {
        let new_id = json_of(&complete(&harness, draft, &[], false));
        assert!(candidates(&new_id).is_empty(), "{draft}: {new_id}");
        for list in ["suggestions", "used"] {
            let list = new_id["block_id"][list].to_string();
            assert!(!list.contains("agent_ids"), "{draft}: {list}");
        }
    }
}

#[test]
fn move_and_pull_in_rows_carry_agent_ids() {
    let harness = vault();
    let expected = json!(["sase-281", "k3", "sase-7"]);
    let moves = dry_run(&harness, "Make packet @sase^new@\n- ^^");
    let rows = moves["move_choice"]["slots"][0]["rows"].as_array().unwrap();
    let by_id = |id: Value| rows.iter().find(|row| row["block_id"] == id);
    assert_eq!(by_id(json!("cap")).unwrap()["agent_ids"], expected);
    assert_eq!(by_id(Value::Null).unwrap()["agent_ids"], expected);
    assert_eq!(by_id(json!("decoy")).unwrap()["agent_ids"], Value::Null);

    let close = dry_run(&harness, "!sase:cap");
    for (list, block_id) in [("unblocked", "next"), ("still_blocked", "held")] {
        let row = &close["task_complete"][list][0];
        assert_eq!(row["block_id"], block_id, "{close}");
        assert_eq!(row["agent_ids"], expected, "{list}: {row}");
    }
}

#[test]
fn an_agent_note_change_reaches_every_picker_and_its_loss_keeps_the_line() {
    let harness = vault();
    let note = harness.vault().join("agents/2026/k3.md");
    let outputs = |bypass| -> Vec<Output> {
        PICKERS
            .iter()
            .map(|picker| {
                complete(&harness, picker.draft, picker.flags, bypass)
            })
            .collect()
    };
    let check = |expected: Value| {
        let cold = outputs(false);
        let warm = outputs(false);
        let uncached = outputs(true);
        for ((cold, warm), uncached) in cold.iter().zip(&warm).zip(&uncached) {
            assert_same_output(cold, warm);
            assert_same_output(cold, uncached);
        }
        for (picker, output) in PICKERS.iter().zip(&cold) {
            let json = json_of(output);
            assert!(
                candidates(&json)
                    .iter()
                    .any(|row| row["agent_ids"] == expected),
                "{} {:?}: {json}",
                picker.draft,
                picker.flags
            );
        }
    };
    check(json!(["sase-281", "k3", "sase-7"]));
    let cache = harness.cache_file("agent-note-facts");
    let envelope = harness.read_envelope(&cache);
    assert_eq!(envelope["namespace_schema"], 1);
    assert_eq!(envelope["files"].as_object().unwrap().len(), 2);

    // Only the agent note changes, so the cached task rows stay as they are.
    fs::write(&note, "---\nagent: k3\nbead: sase-999\n---\n").unwrap();
    harness.age_file(&note);
    check(json!(["sase-999", "k3"]));

    // A damaged note, then no note, leaves the name on the task's own line.
    fs::write(&note, "---\nbead: [sase-999\n---\n").unwrap();
    harness.age_file(&note);
    check(json!(["k3"]));
    fs::remove_file(&note).unwrap();
    check(json!(["k3"]));
}

#[test]
fn a_vault_without_agents_gets_no_new_field_and_no_cache() {
    let harness = Harness::new();
    harness.write(
        "sase.md",
        "- [ ] #task One ^one\n- [/] #task Two ^two\n- [x] #task Three ^three\n",
    );
    harness.write(DAY, "## Pomodoros\n\n- [ ] (**1200-1230**) Work\n");
    for picker in PICKERS {
        let output = complete(&harness, picker.draft, picker.flags, false);
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(!text.contains("agent_ids"), "{}: {text}", picker.draft);
    }
    assert!(!harness.cache_file("agent-note-facts").exists());
}
