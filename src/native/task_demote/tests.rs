//! The shared vectors, and what they cannot say about a whole vault.

use std::{collections::BTreeMap, path::Path};

use serde_json::{json, Value};

use super::{
    plan_task_demote, DemoteContext, DemoteError, DemotePlan, DemoteRequest,
    DemoteTarget,
};
use crate::native::{
    block_ids_in_use::BlockIdsInUse, config::parse_plan_config,
    intentions::digest, note_tasks::NoteTaskSettings,
    task_fields::parse_strict_local_minute, task_move::VaultSnapshot,
    task_status_hooks::parse_tasks_settings, vault_links::NoteIndex,
};

/// Settings with the vault's lanes, so that a dropped lane has a name.
pub(super) fn settings() -> NoteTaskSettings {
    let lanes = json!({"statusSettings": {"coreStatuses": [
        {"symbol": " ", "name": "Todo", "type": "TODO"},
        {"symbol": "*", "name": "Next", "type": "ON_HOLD"},
        {"symbol": "/", "name": "In Progress", "type": "IN_PROGRESS"},
        {"symbol": "x", "name": "Done", "type": "DONE"},
        {"symbol": "-", "name": "Canceled", "type": "CANCELLED"},
    ]}});
    parse_tasks_settings(Path::new("/data.json"), Some(&lanes.to_string()))
}

#[test]
fn demote_conformance_vectors_match_byte_for_byte() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/task_demote/vectors.json"
    ))
    .expect("valid demote vectors");
    let mut ids = Vec::new();
    for case in vectors["cases"].as_array().expect("vector cases") {
        let id = case["id"].as_str().expect("case id");
        ids.push(id.to_string());
        let snapshot = snapshot(&case["input"]["files"]);
        let actual = outcome(plan_case(&snapshot, &case["input"]));
        assert_eq!(
            actual,
            case["expect"],
            "{id} {}\nactual: {}",
            case["title"],
            serde_json::to_string_pretty(&actual).unwrap()
        );
    }
    let numbered: Vec<String> = (1..=ids.len())
        .map(|number| format!("DM{number:02}"))
        .collect();
    assert_eq!(ids, numbered);
}

fn snapshot(files: &Value) -> VaultSnapshot {
    VaultSnapshot::from_notes(files.as_object().expect("files").iter().map(
        |(path, contents)| {
            (path.into(), contents.as_str().expect("text").to_string())
        },
    ))
}

fn plan_case(
    snapshot: &VaultSnapshot,
    input: &Value,
) -> Result<DemotePlan, DemoteError> {
    let text = |key: &str| input[key].as_str().map(str::to_string);
    let target = if let Some(task) = text("into") {
        DemoteTarget::Into(task)
    } else if let Some(row) = text("row") {
        let (note, line) = row.rsplit_once(':').expect("note:line");
        DemoteTarget::Row {
            note: note.to_string(),
            line: line.parse().expect("line number"),
        }
    } else {
        DemoteTarget::Home
    };
    let config = match text("question_type") {
        Some(name) => format!("questions:\n  type: {name}\n"),
        None => String::new(),
    };
    let settings = settings();
    let plan = plan_task_demote(
        snapshot,
        &DemoteRequest {
            task: text("task").expect("task locator"),
            target,
        },
        &DemoteContext {
            settings: &settings,
            note_index: &NoteIndex::from_paths(snapshot.notes.keys().cloned()),
            config: &parse_plan_config(&config, Path::new("/config.yml"))
                .expect("config"),
            minute: text("now").map(|now| {
                parse_strict_local_minute(&now).expect("a local minute")
            }),
        },
    );
    if let Ok(plan) = &plan {
        check_plan(snapshot, plan);
    }
    plan
}

/// What holds for every demote.
fn check_plan(snapshot: &VaultSnapshot, plan: &DemotePlan) {
    let mut written: Vec<_> = plan.postimages.keys().collect();
    let mut ordered: Vec<_> = plan.write_order.iter().collect();
    assert_eq!(ordered.first(), Some(&&plan.home.path));
    assert_eq!(ordered.last(), Some(&&plan.task.path));
    written.sort();
    ordered.sort();
    assert_eq!(written, ordered);
    for (path, contents) in &plan.postimages {
        assert_ne!(snapshot.notes.get(path), Some(contents));
    }

    let note = &plan.postimages[&plan.home.path];
    let first = plan.home.line - 1;
    let rows: Vec<&str> =
        note.lines().skip(first).take(plan.rows.len()).collect();
    assert_eq!(rows, plan.rows);
    assert_eq!(plan.rows[0].trim(), plan.home.text);
    assert!(plan
        .home
        .text
        .ends_with(&format!(" ^{}", plan.home.block_id)));
    assert_eq!(
        BlockIdsInUse::in_note(note)
            .duplicate_in(&(first..=first + plan.rows.len() - 1)),
        None,
        "{note}"
    );
}

/// A plan or a refusal as the vectors pin it, with the record keys that split
/// reports. Lists that are empty and
/// counts that are zero are left out.
fn outcome(result: Result<DemotePlan, DemoteError>) -> Value {
    let plan = match result {
        Err(error) => {
            return json!({
                "ok": false,
                "code": error.code,
                "message": error.message,
                "merge_works": error.merge_works,
            })
        }
        Ok(plan) => plan,
    };
    let renamed: Vec<Value> = plan
        .renamed_block_ids
        .iter()
        .map(|rename| {
            json!({
                "destination_path": rename.path,
                "old_block_id": rename.old_block_id,
                "new_block_id": rename.new_block_id,
            })
        })
        .collect();
    let repaired: Vec<Value> = plan
        .repaired_files
        .iter()
        .map(|file| {
            json!({
                "path": file.path,
                "link_count": file.link_count,
                "dependency_token_count": file.dependency_token_count,
            })
        })
        .collect();
    let mut value = json!({
        "ok": true,
        "files": plan.postimages,
        "home": plan.home,
    });
    for (key, part) in [
        ("requirements", json!(plan.requirements)),
        ("notes", json!(plan.notes)),
        ("dropped", json!(plan.dropped)),
        ("links_kept", json!(plan.links_kept)),
        ("owner_notes_filed", json!(plan.owner_notes_filed)),
        ("renamed_block_ids", json!(renamed)),
        ("repaired_files", json!(repaired)),
    ] {
        if part != json!(0) && part != json!([]) {
            value[key] = part;
        }
    }
    value
}

fn demote(
    files: &[(&str, &str)],
    input: Value,
) -> Result<DemotePlan, DemoteError> {
    let snapshot = VaultSnapshot::from_notes(
        files
            .iter()
            .map(|(path, contents)| (path.into(), (*contents).to_string())),
    );
    plan_case(&snapshot, &input)
}

fn after(plan: &DemotePlan) -> BTreeMap<&str, &str> {
    plan.postimages
        .iter()
        .map(|(path, contents)| (path.to_str().unwrap(), contents.as_str()))
        .collect()
}

const TASK: &str = "- [ ] #task Draw the empty box ^empty\n";

#[test]
fn a_draft_summary_follows_the_task_and_stays_a_draft() {
    let summary = "Plan [[db#^empty]] next.";
    let day = format!(
        "---\nsummary: {summary:?}\nsummary_digest: {}\nsummary_drafted: 2026-12-26\n---\n\nText.\n",
        digest(summary)
    );
    let plan = demote(
        &[
            ("db.md", TASK),
            ("ui.md", "- [ ] #task Paint ^paint\n\t- [>] [[db#^empty]]\n"),
            ("2026/20261226.md", &day),
        ],
        json!({"task": "db:empty"}),
    )
    .expect("a plan");
    let moved = "Plan [[ui#^empty]] next.";
    assert_eq!(
        after(&plan)["2026/20261226.md"],
        day.replace(summary, moved)
            .replace(&digest(summary), &digest(moved))
    );
    assert_eq!(plan.repaired_files[0].link_count, 1);
}

#[test]
fn rows_take_the_line_endings_of_the_note_they_land_in() {
    let row = "- [ ] #task Paint ^paint\n\t- [>] [[db#^empty]]\n";
    let back = "- [ ] #task Paint ^paint\n\t- [ ] Draw the empty box ^empty\n\t\t- Keep it quiet\n";
    let task = format!("{TASK}\t- Keep it quiet\n");
    let crlf = |text: &str| text.replace('\n', "\r\n");
    for (task, row, back) in [
        (crlf(&task), row.to_string(), back.to_string()),
        (task, crlf(row), crlf(back)),
    ] {
        let plan = demote(
            &[("db.md", &task), ("ui.md", &row)],
            json!({"task": "db:empty"}),
        )
        .expect("a plan");
        assert_eq!(after(&plan)["ui.md"], back);
    }
}

#[test]
fn a_link_names_the_task_in_any_case() {
    let plan = demote(
        &[
            ("db.md", TASK),
            ("ui.md", "- [ ] #task Paint ^paint\n\t- [>] [[DB#^EMPTY]]\n"),
        ],
        json!({"task": "db:empty"}),
    )
    .expect("a plan");
    assert_eq!(plan.home.path, Path::new("ui.md"));
}

/// A guard counts a link that may open the task. A row has to open it.
#[test]
fn a_link_that_fits_several_notes_stops_a_demote_and_is_no_home() {
    let two = [("a/db.md", TASK), ("b/db.md", TASK)];
    let code = |more: (&str, &str)| {
        let files: Vec<_> = two.into_iter().chain([more]).collect();
        demote(&files, json!({"task": "a/db:empty"}))
            .unwrap_err()
            .code
    };
    assert_eq!(
        code(("ui.md", "- [ ] #task Paint ^paint\n\t- [>] [[db#^empty]]\n")),
        "demote_no_home"
    );
    let day = |link: &str| {
        format!(
            "## Pomodoros\n\n- [x] (**0900-0930**)\n\t- [[{link}#^empty]]\n"
        )
    };
    assert_eq!(code(("2026/20261226.md", &day("db"))), "demote_pomodoro");
    assert_eq!(code(("2026/20261226.md", &day("b/db"))), "demote_no_home");
}

/// The contract lists every refusal, and a vector pins each.
#[test]
fn every_documented_refusal_has_a_vector() {
    let page = include_str!("../../../docs/task-demote.md");
    let vectors =
        include_str!("../../../tests/fixtures/task_demote/vectors.json");
    let section = page
        .split("## 3. Refusals")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .expect("the refusal tables");
    let codes: Vec<&str> = section
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .flat_map(|row| row.split(" | ").next().unwrap_or("").split('`'))
        .filter(|part| part.starts_with("demote_"))
        .collect();
    assert_eq!(codes.len(), 27, "{codes:?}");
    for code in codes {
        assert!(vectors.contains(&format!("\"code\": \"{code}\"")), "{code}");
    }
}
