//! `todo_marks`: the unfinished TODOs of a draft, on the draft's own bytes.

use crate::support::*;
use serde_json::{json, Value};
use std::{path::Path, process::Output};

fn run(command: &str, args: &[&str], bob_dir: &Path, draft: &str) -> Output {
    let output = bob_command()
        .arg(command)
        .args(args)
        .arg("--")
        .arg(draft)
        .env("BOB_DIR", bob_dir)
        .env("BOB_NOW", "2026-12-23 12:00:00")
        .output()
        .unwrap_or_else(|error| panic!("run bob {command}: {error}"));
    assert_success(&output);
    output
}

fn parse(bob_dir: &Path, draft: &str) -> Value {
    let output = run("capture-parse", &["-f", "json"], bob_dir, draft);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

#[test]
fn capture_parse_marks_a_drafts_todos_without_a_vault() {
    let missing = Path::new("/nonexistent/bob-vault");
    let draft = "Ship 🚀 TODO: pick [[host]] %o:agent\n- [ ] TODO";
    let value = parse(missing, draft);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["input"], draft);
    assert_eq!(
        value["todo_marks"],
        json!([
            { "header_range": [10, 15], "body_ranges": [[16, 20]] },
            { "header_range": [45, 49], "body_ranges": [] },
        ])
    );

    // The key is absent without a marker, and terminal output has no marks.
    let plain = parse(missing, "Ship 🚀 pick [[host]] %o:agent\n- [ ] TODOs");
    assert!(plain.get("todo_marks").is_none(), "{plain}");
    let human = run("capture-parse", &[], missing, draft);
    let near_miss = run(
        "capture-parse",
        &[],
        missing,
        &draft.replace("TODO", "TADO"),
    );
    assert_eq!(stdout(&human), stdout(&near_miss).replace("TADO", "TODO"));
}

/// Each mark as its text spells it: the header, then the parts of its body
/// with runs of spaces collapsed, as a written row has them.
fn spelled(text: &str, marks: &Value) -> Vec<Vec<String>> {
    let slice = |range: &Value| {
        let at = |index: usize| {
            usize::try_from(range[index].as_u64().expect("offset"))
                .expect("offset fits")
        };
        let words = text[at(0)..at(1)].split_whitespace();
        words.collect::<Vec<_>>().join(" ")
    };
    marks
        .as_array()
        .into_iter()
        .flatten()
        .map(|mark| {
            std::iter::once(&mark["header_range"])
                .chain(mark["body_ranges"].as_array().expect("body_ranges"))
                .map(slice)
                .collect()
        })
        .collect()
}

#[test]
fn capture_parse_marks_what_the_dry_run_reports() {
    let temp = TempDir::new("bob-cli-parse-todo-marks");
    let bob_dir = temp.path();
    write_capture_task_settings(bob_dir);
    write_file(
        &bob_dir.join("work.md"),
        "# Work\n\n## Tasks\n\n- [ ] #task Ship it ^ship\n",
    );

    for (draft, count) in [
        (
            "Buy TODO: a gift @work\n- TODO\n- see `TODO: x`  TODO(bo): y  z",
            3,
        ),
        ("Task\n- > TODO: quoted\n- **TODO: Plan**\n  - a TODO: b", 1),
        ("@work\n- TODO: a\n- [ ] TODO: b\n  - TODO: c", 3),
        ("TODO: a\n\nTODO", 1),
        ("@work+ship TODO", 1),
        ("@work+ship\n- TODO: a\n- [ ] TODO\n  - TODO: b", 3),
        ("@work+ship#plan\n- > TODO: a\n  - > TODO: quoted", 1),
        ("@work+ship\n- 2026-12-20: TODO\n- 2026-12-21: TODO: b", 2),
    ] {
        let parsed = parse(bob_dir, draft);
        let mut typed = spelled(draft, &parsed["todo_marks"]);

        let output = run("capture", &["-d", "-f", "json"], bob_dir, draft);
        let planned: Value =
            serde_json::from_str(stdout(&output).trim()).expect("dry-run JSON");
        let items = match planned["captures"].as_array() {
            Some(items) => items.iter().collect(),
            None => vec![&planned],
        };
        let new_rows = items
            .into_iter()
            .flat_map(|item| item["preview_rows"].as_array())
            .flatten();
        let edited_rows = planned["task_blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|block| block["block_id"] == "ship")
            .flat_map(|block| block["lines"].as_array())
            .flatten();
        let mut written: Vec<_> = new_rows
            .chain(edited_rows)
            .flat_map(|row| {
                let text = row["text"].as_str().expect("row text");
                spelled(text, &row["todo_marks"])
            })
            .collect();

        // Bob files requirements above notes, so the order can differ.
        typed.sort();
        written.sort();
        assert_eq!(typed, written, "{draft:?}: {planned}");
        assert_eq!(typed.len(), count, "{draft:?}: {typed:?}");
    }
}
