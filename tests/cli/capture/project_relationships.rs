//! Relationship modifiers on a new project's task rows: `capture-parse`
//! keeps them with their rows, and `bob capture` refuses the whole draft
//! until it can write them.

use crate::support::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-21 10:00:00";

fn setup() -> (TempDir, PathBuf) {
    let temp = TempDir::new("bob-cli-capture-project-relationships");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(
        &vault.join("home.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
            "- [ ] #task Buy milk [created::2026-12-01] ^milk\n",
            "- [ ] #task Call bank [created::2026-12-01] ^bank\n",
        ),
    );
    // The offer form reads today's Pomodoros while planning.
    write_file(
        &vault.join("2026/20261221.md"),
        "## Pomodoros\n- [ ] (1000-1030) Work\n",
    );
    write_blocked_tasks_settings(&vault);
    (temp, vault)
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(root).expect("read vault") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path.clone(), fs::read(&path).expect("read file"));
        }
    }
    found
}

fn capture(vault: &Path, draft: &str, dry_run: bool) -> serde_json::Value {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .args(["capture", "-f", "json", "-b"])
        .arg(vault);
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command.arg("--").arg(draft).output().expect("run capture");
    serde_json::from_str(stdout(&output).trim())
        .unwrap_or_else(|error| panic!("{error}\n{}", format_output(&output)))
}

fn parse(draft: &str) -> serde_json::Value {
    let output = bob_command()
        .args(["capture-parse", "-f", "json", "--", draft])
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

#[test]
fn capture_refuses_project_task_relationships_before_any_write() {
    let (_temp, vault) = setup();
    let before = files(&vault);
    for (draft, named) in [
        (
            "Plan trip @home^trip@\n- Book hotel &home:milk",
            "&home:milk",
        ),
        (
            "Plan trip @home^trip@\n- Book hotel\n- Pack *home:bank ^pack",
            "*home:bank",
        ),
        (
            "Plan trip @home:trip@\n- Book hotel ~home:milk|why",
            "~home:milk|why",
        ),
        ("Plan trip\n- Book ~~home:bank @home^trip@", "~~home:bank"),
        ("Plan trip @home^trip@\n- Book ^book\n- Pack &-", "&-"),
        // One refused item refuses the draft it shares.
        (
            "Water plants @home\n\nPlan trip @home^trip@\n- Book &home:milk",
            "&home:milk",
        ),
    ] {
        for dry_run in [true, false] {
            let json = capture(&vault, draft, dry_run);
            assert_eq!(json["ok"], false, "{draft:?}: {json}");
            assert_eq!(
                json["code"], "project_relationships_unsupported",
                "{draft:?}: {json}"
            );
            let error = json["error"].as_str().expect("error");
            assert!(
                error.starts_with(&format!("`{named}` ")),
                "{draft:?}: {error}"
            );
            assert_eq!(before, files(&vault), "{draft:?} dry_run={dry_run}");
        }
    }
    // The same project without modifiers still captures.
    let json = capture(
        &vault,
        "Plan trip @home^trip@\n- Book hotel ^book\n- Pack \\&home:milk",
        false,
    );
    assert_eq!(json["ok"], true, "{json}");
    let note = fs::read_to_string(vault.join("home_trip.md")).expect("note");
    assert!(note.contains("#task Book hotel"), "{note}");
    assert!(note.contains("#task Pack &home:milk"), "{note}");
}

#[test]
fn capture_parse_accepts_relationships_on_project_task_rows() {
    let json = parse(
        "Plan trip @home^trip@\n- Book hotel &home:milk ^book\n- Pack *home:bank ~home:milk",
    );
    assert_eq!(json["mode"], "project_note");
    assert!(json.get("diagnostics").is_none_or(|found| {
        found.as_array().is_some_and(|found| found.is_empty())
    }));
    assert!(json.get("dependency_target").is_none(), "{json}");
    assert!(
        json.get("needs").is_none_or(|needs| {
            needs.as_array().is_some_and(|needs| needs.is_empty())
        }),
        "{json}"
    );
    // The flat arrays keep their shape, and rows show their own text.
    assert_eq!(json["dependencies"][0]["raw"], "&home:milk");
    assert_eq!(json["blocked_tasks"][0]["raw"], "*home:bank");
    assert_eq!(json["relations"][0]["raw"], "~home:milk");
    assert_eq!(
        json["sub_bullets"],
        serde_json::json!(["Book hotel", "Pack"])
    );
}

#[test]
fn both_commands_refuse_a_modifier_that_no_task_row_owns() {
    let (_temp, vault) = setup();
    let before = files(&vault);
    for (draft, text) in [
        (
            "Plan trip @home^trip@\n- Book hotel\n  - note &home:milk",
            "&home:milk",
        ),
        ("Plan trip @home^trip@\n- *home:bank", "*home:bank"),
        (
            "Plan trip @home^trip@\n- **Ideas** ~home:milk\n  - note",
            "~home:milk",
        ),
    ] {
        let json = parse(draft);
        let diagnostics = json["diagnostics"].as_array().expect("diagnostics");
        assert_eq!(diagnostics.len(), 1, "{draft:?}: {json}");
        assert_eq!(
            diagnostics[0]["code"], "misplaced_project_relationship",
            "{draft:?}"
        );
        let start = draft.find(text).expect("modifier");
        assert_eq!(
            diagnostics[0]["range"],
            serde_json::json!([start, start + text.len()]),
            "{draft:?}: {json}"
        );
        let refused = capture(&vault, draft, false);
        assert_eq!(
            refused["code"], "misplaced_project_relationship",
            "{draft:?}: {refused}"
        );
        assert_eq!(before, files(&vault), "{draft:?}");
    }
}
