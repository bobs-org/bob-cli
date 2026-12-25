//! Child lines under a task-list bullet: `capture-complete` opens the same
//! picker with the same owner and rows as it does under the ordinary
//! `<bullet text> @route` task, `capture-parse` names the same need until
//! the marker is complete, and the finished forms write the same lines.

use crate::support::*;
use serde_json::{json, Value};
use std::path::Path;

const NOW: &str = "2026-12-12 09:00:00";

/// A list draft and the ordinary draft it equals, ending where a child
/// line's trailing marker goes.
const TWINS: [(&str, &str); 3] = [
    ("@work\n- Task A\n  - note ", "Task A @work\n- note "),
    ("@work\n- Task A\n  - [ ] r1 ", "Task A @work\n- [ ] r1 "),
    (
        "@work\n- Task A\n  - [ ] r1\n    - [ ] r2 ",
        "Task A @work\n- [ ] r1\n  - [ ] r2 ",
    ),
];

fn vault(temp: &TempDir) -> std::path::PathBuf {
    let vault = temp.path().join("vault");
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("work.md"),
        concat!(
            "# Work\n",
            "- [ ] #task Existing task ^ex\n",
            "- [ ] #task Other work ^wo\n",
        ),
    );
    vault
}

fn run(vault: &Path, command: &str, args: &[&str]) -> Value {
    let mut process = bob_command();
    process.arg(command).args(args).env("BOB_NOW", NOW);
    if command != "capture-parse" {
        process.env("BOB_DIR", vault);
    }
    let output = process.output().expect("run bob");
    serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
        panic!("stdout should be JSON: {error}\n{}", format_output(&output))
    })
}

fn complete(vault: &Path, text: &str) -> Value {
    let cursor = text.len().to_string();
    run(
        vault,
        "capture-complete",
        &["-c", &cursor, "-f", "json", "--", text],
    )
}

fn parse(vault: &Path, text: &str) -> Value {
    run(vault, "capture-parse", &["-f", "json", "--", text])
}

fn dry_run(vault: &Path, text: &str) -> Value {
    run(vault, "capture", &["--dry-run", "-f", "json", "--", text])
}

#[test]
fn list_children_open_the_same_picker_with_the_same_owner_and_rows() {
    let temp = TempDir::new("bob-cli-capture-list-children-complete");
    let vault = vault(&temp);
    for (list, plain) in TWINS {
        for (token, context) in [
            ("&wo", "task_dependency"),
            ("*wo", "blocked_task"),
            ("~wo", "relation_to"),
            ("~~wo", "relation_from"),
            ("~work:wo|", "relation_label"),
            ("@wo", "route"),
            ("+Exi", "task_parent"),
            // A prerequisite already typed on the bullet guards its row.
            ("&work:wo &", "task_dependency"),
        ] {
            let raw = format!("{list}{token}");
            let listed = complete(&vault, &raw);
            let twin = complete(&vault, &format!("{plain}{token}"));
            assert_eq!(listed["context"], context, "{raw:?}: {listed}");
            for key in ["context", "query", "owner", "candidates"] {
                assert_eq!(listed[key], twin[key], "{raw:?} {key}");
            }
            let offset = (list.len() - plain.len()) as u64;
            for edge in ["start", "end"] {
                assert_eq!(
                    listed["replacement"][edge].as_u64(),
                    twin["replacement"][edge]
                        .as_u64()
                        .map(|position| position + offset),
                    "{raw:?} {edge}"
                );
            }
        }
    }
    let dependency = complete(&vault, "@work\n- Task A\n  - note &wo");
    assert_eq!(
        dependency["owner"],
        json!({"kind": "new_task", "route": "work", "text": "Task A"}),
        "{dependency}"
    );
}

#[test]
fn list_children_need_a_pick_until_the_marker_is_complete() {
    let temp = TempDir::new("bob-cli-capture-list-children-parse");
    let vault = vault(&temp);
    for (list, _) in TWINS {
        for (open, need, finished) in [
            ("&wo", "task_dependency", "&work:wo"),
            ("*wo", "blocked_task", "*work:wo"),
            ("~wo", "relation_target", "~work:wo"),
            ("~work:wo|", "relation_label", "~work:wo|see"),
        ] {
            let raw = format!("{list}{open}");
            let value = parse(&vault, &raw);
            assert_eq!(value["needs"], json!([need]), "{raw:?}: {value}");
            assert_eq!(value["diagnostics"], json!([]), "{raw:?}: {value}");
            assert_eq!(dry_run(&vault, &raw)["ok"], false, "{raw:?}");

            let raw = format!("{list}{finished}");
            let value = parse(&vault, &raw);
            assert_eq!(value["needs"], json!([]), "{raw:?}: {value}");
            assert_eq!(value["diagnostics"], json!([]), "{raw:?}: {value}");
            assert_eq!(
                value["dependency_target"],
                json!({"kind": "new_task", "route": "work"}),
                "{raw:?}: {value}"
            );
        }
    }
}

#[test]
fn finished_list_children_write_like_the_ordinary_task() {
    let temp = TempDir::new("bob-cli-capture-list-children-write");
    let vault = vault(&temp);
    describe_relation_labels(&vault, &["see"]);
    for (list, plain) in TWINS {
        for token in ["&work:wo", "*work:wo", "~work:wo|see"] {
            let raw = format!("{list}{token}");
            let listed = dry_run(&vault, &raw);
            let twin = dry_run(&vault, &format!("{plain}{token}"));
            assert_eq!(listed["ok"], true, "{raw:?}: {listed}");
            for key in ["task_line", "sub_bullets", "relative_target"] {
                assert_eq!(listed[key], twin[key], "{raw:?} {key}");
            }
        }
    }
    let line = dry_run(&vault, "@work\n- Task A\n  - note &work:wo");
    assert!(
        line["task_line"]
            .as_str()
            .is_some_and(|line| line.contains("[dependsOn:: work__wo]")),
        "{line}"
    );
}

#[test]
fn an_orphaned_list_line_opens_no_picker() {
    let temp = TempDir::new("bob-cli-capture-list-children-orphan");
    let vault = vault(&temp);
    for raw in [
        "@work\n  - note &wo",
        "@work\n  - a\n  - note &wo",
        "@work\n- Task A\n    - jump &wo",
        "Task A @work\n  - note &wo",
    ] {
        let value = complete(&vault, raw);
        assert_eq!(value["context"], Value::Null, "{raw:?}: {value}");
        assert_eq!(parse(&vault, raw)["needs"], json!([]), "{raw:?}");
        assert_eq!(dry_run(&vault, raw)["ok"], false, "{raw:?}");
    }
}
