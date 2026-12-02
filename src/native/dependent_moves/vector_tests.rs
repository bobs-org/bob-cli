//! Shared dependent-move rule vectors from the bob-cli contract fixture.

use std::{collections::BTreeMap, path::PathBuf};

use serde_json::{json, Value};

use super::types::StayReason;
use super::{
    plan_dependent_moves, MoveContext, MovePolicy, MoveRequest, TargetVerdict,
};
use crate::native::{
    note_tasks, task_dependencies, task_status_hooks, vault_links::NoteIndex,
};

const VECTORS: &str =
    include_str!("../../../tests/fixtures/dependent_moves/vectors.json");

fn identity(raw: &str) -> (PathBuf, String) {
    let (path, block_id) = raw
        .split_once("#^")
        .unwrap_or_else(|| panic!("invalid task identity in vector: {raw}"));
    (PathBuf::from(path), block_id.to_string())
}

fn identities(
    value: &Value,
    plural: &str,
    singular: &str,
) -> Vec<(PathBuf, String)> {
    if let Some(values) = value.get(plural).and_then(Value::as_array) {
        values
            .iter()
            .map(|value| identity(value.as_str().expect("identity string")))
            .collect()
    } else {
        vec![identity(
            value
                .get(singular)
                .and_then(Value::as_str)
                .expect("singular identity"),
        )]
    }
}

fn actual_move(row: &super::types::MovedRow) -> Value {
    json!({
        "path": row.path,
        "block_id": row.block_id,
        "text": row.text,
        "target": {
            "path": row.target.0,
            "block_id": row.target.1,
            "text": row.target_text,
        },
        "minted_block_id": row.minted_block_id,
    })
}

fn actual_stay(row: &super::types::StayedRow) -> Value {
    json!({
        "path": row.path,
        "block_id": row.block_id,
        "text": row.text,
        "reason": row.reason.code(),
    })
}

fn assert_rows(expected: &Value, actual: Vec<Value>, rule: &str, key: &str) {
    let expected = expected.as_array().expect("expected rows array");
    assert_eq!(actual.len(), expected.len(), "{rule}: {key} row count");
    for (index, (expected_row, actual_row)) in
        expected.iter().zip(actual.iter()).enumerate()
    {
        for field in ["path", "block_id", "text", "minted_block_id", "reason"] {
            if let Some(expected_value) = expected_row.get(field) {
                assert_eq!(
                    actual_row.get(field),
                    Some(expected_value),
                    "{rule}: {key}[{index}].{field}"
                );
            }
        }
        if let Some(expected_target) = expected_row.get("target") {
            let actual_target =
                actual_row.get("target").expect("target object");
            for field in ["path", "block_id", "text"] {
                if let Some(expected_value) = expected_target.get(field) {
                    assert_eq!(
                        actual_target.get(field),
                        Some(expected_value),
                        "{rule}: {key}[{index}].target.{field}"
                    );
                }
            }
        }
    }
}

fn find_task_head<'a>(contents: &'a str, block_id: &str) -> Option<&'a str> {
    contents.lines().find(|line| {
        line.starts_with("- ")
            && line.contains("#task")
            && line.ends_with(&format!("^{block_id}"))
    })
}

fn task_child<'a>(
    contents: &'a str,
    block_id: &str,
    marker: &str,
) -> Option<&'a str> {
    let lines: Vec<&str> = contents.lines().collect();
    let head = lines.iter().position(|line| {
        line.starts_with("- ")
            && line.contains("#task")
            && line.ends_with(&format!("^{block_id}"))
    })?;
    lines
        .iter()
        .skip(head + 1)
        .copied()
        .take_while(|line| !line.starts_with("- ") || !line.contains("#task"))
        .find(|line| line.contains(marker))
}

fn assert_postimage_lines(
    notes: &BTreeMap<PathBuf, String>,
    expected: &Value,
    key: &str,
    marker: &str,
    rule: &str,
) {
    let Some(expected_map) = expected.get(key).and_then(Value::as_object)
    else {
        return;
    };
    for (raw_identity, expected_line) in expected_map {
        let (path, block_id) = identity(raw_identity);
        let note = notes.get(&path).unwrap_or_else(|| {
            panic!("{rule}: missing note {}", path.display())
        });
        let actual = task_child(note, &block_id, marker).map(str::to_string);
        if expected_line.is_null() {
            assert_eq!(actual, None, "{rule}: {raw_identity} {marker}");
        } else {
            assert_eq!(
                actual.as_deref(),
                expected_line.as_str(),
                "{rule}: {raw_identity} {marker}"
            );
        }
    }
}

fn without_trailing_block_id(line: &str) -> String {
    let Some(index) = line.rfind(" ^") else {
        return line.to_string();
    };
    let suffix = &line[index + 2..];
    if !suffix.is_empty()
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        line[..index].to_string()
    } else {
        line.to_string()
    }
}

fn task_heads(contents: &str) -> Vec<String> {
    contents
        .lines()
        .filter(|line| line.starts_with("- ") && line.contains("#task"))
        .map(without_trailing_block_id)
        .collect()
}

fn assert_task_fields_preserved(
    before: &BTreeMap<PathBuf, String>,
    after: &BTreeMap<PathBuf, String>,
    rule: &str,
) {
    for (path, original) in before {
        let updated = after.get(path).unwrap_or_else(|| {
            panic!("{rule}: missing postimage {}", path.display())
        });
        // Dependency-derived fields are rebuilt with the authored edge, and
        // a block id may be minted. Everything else on each task head stays
        // byte-identical, including status, lane, schedule, priority, and
        // freshness fields.
        let strip_derived = |line: String| {
            let Some(start) = line.find("[dependsOn::") else {
                return line;
            };
            let Some(end) = line[start..].find(']') else {
                return line;
            };
            let end = start + end + 1;
            let mut normalized = line;
            let remove_start =
                if start > 0 && normalized.as_bytes()[start - 1] == b' ' {
                    start - 1
                } else {
                    start
                };
            normalized.replace_range(remove_start..end, "");
            normalized
        };
        assert_eq!(
            task_heads(original)
                .into_iter()
                .map(strip_derived)
                .collect::<Vec<_>>(),
            task_heads(updated)
                .into_iter()
                .map(strip_derived)
                .collect::<Vec<_>>(),
            "{rule}: unexpected task-head field change in {}",
            path.display()
        );
    }
}

fn assert_derived_dependency_fields(
    notes: &BTreeMap<PathBuf, String>,
    moved: &[super::types::MovedRow],
    settings: &note_tasks::NoteTaskSettings,
    rule: &str,
) {
    for row in moved {
        let Some(block_id) = row.block_id.as_deref() else {
            panic!("{rule}: moved row has no block id");
        };
        let note = notes
            .get(&row.path)
            .unwrap_or_else(|| panic!("{rule}: missing moved note"));
        let head = find_task_head(note, block_id).unwrap_or_else(|| {
            panic!("{rule}: missing moved task ^{block_id}")
        });
        let metadata = task_status_hooks::task_metadata(head, Some(block_id));

        let target_note = notes
            .get(&row.target.0)
            .unwrap_or_else(|| panic!("{rule}: missing target note"));
        let target_head = find_task_head(target_note, &row.target.1)
            .unwrap_or_else(|| {
                panic!("{rule}: missing target task ^{}", row.target.1)
            });
        let target_scan = note_tasks::scan(target_note, settings);
        let target_task = target_scan
            .tasks()
            .iter()
            .find(|task| {
                task.block_id.as_deref() == Some(row.target.1.as_str())
            })
            .expect("target task scan");
        let target_metadata = task_status_hooks::task_metadata(
            target_head,
            target_task.block_id.as_deref(),
        );
        let expected_id =
            target_metadata.task_id.clone().unwrap_or_else(|| {
                task_dependencies::dependency_id(&row.target.0, &row.target.1)
                    .expect("target dependency id")
            });
        assert!(
            metadata.depends_on.contains(&expected_id),
            "{rule}: moved task ^{block_id} lacks derived Depends-On id {expected_id:?}: {:?}",
            metadata.depends_on
        );
        assert!(
            target_metadata.task_id.is_some(),
            "{rule}: target ^{} is missing its derived [id::] field",
            row.target.1
        );
    }
}

fn assert_source_moved_bytes(
    notes: &BTreeMap<PathBuf, String>,
    sources: &[(PathBuf, String)],
    plan: &super::types::DependentMovePlan,
    rule: &str,
) {
    let actual: Vec<String> = sources
        .iter()
        .flat_map(|(path, block_id)| {
            let Some(note) = notes.get(path) else {
                return Vec::new();
            };
            let lines: Vec<&str> = note.lines().collect();
            let Some(head) = lines.iter().position(|line| {
                line.starts_with("- ")
                    && line.contains("#task")
                    && line.ends_with(&format!("^{block_id}"))
            }) else {
                return Vec::new();
            };
            lines
                .iter()
                .skip(head + 1)
                .copied()
                .take_while(|line| {
                    !line.starts_with("- ") || !line.contains("#task")
                })
                .filter(|line| line.contains("**MOVED:**"))
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(actual, plan.moved_lines, "{rule}: written MOVED bytes");
}

#[test]
fn every_dependent_move_rule_vector_runs_through_the_shared_planner() {
    let vectors: Value =
        serde_json::from_str(VECTORS).expect("vectors.json parses");
    let rules = vectors["rule"].as_array().expect("rule vectors");
    assert_eq!(rules.len(), 23, "MD-R1–MD-R18 and MD-R-A–MD-R-E");

    let mut settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    // The vectors use [?] for blocked, still-open tasks. This matches the
    // vault's Tasks configuration so project-resident checks use the same
    // recognized-status predicate as production.
    settings
        .status_types
        .insert('?', note_tasks::TaskStatusType::OnHold);
    for vector in rules {
        let rule = vector["id"].as_str().expect("rule id");
        let name = vector["name"].as_str().expect("rule name");
        let mut staged: BTreeMap<PathBuf, String> = vector["notes"]
            .as_object()
            .expect("notes object")
            .iter()
            .map(|(path, text)| {
                (
                    PathBuf::from(path),
                    text.as_str().expect("note text").to_string(),
                )
            })
            .collect();
        let before = staged.clone();
        let gesture = &vector["gesture"];
        let sources = identities(gesture, "sources", "source");
        let targets = identities(gesture, "targets", "target");
        let index = NoteIndex::from_paths(staged.keys().cloned());
        let previous =
            (rule == "MD-R10").then(|| PathBuf::from("2026/20261129.md"));
        let context = MoveContext {
            task_settings: &settings,
            note_index: &index,
            previous_daily: previous.as_deref(),
        };
        let request = MoveRequest {
            sources: sources.clone(),
            targets,
        };
        let plan = plan_dependent_moves(
            &mut staged,
            &request,
            &context,
            MovePolicy::LABEL,
        )
        .unwrap_or_else(|error| {
            panic!("{rule} ({name}): planner failed: {error:?}")
        });
        let expected = &vector["expected"];

        assert_eq!(
            plan.target_verdict.code(),
            expected["target_verdict"].as_str().expect("target verdict"),
            "{rule} ({name}): target verdict"
        );
        assert_rows(
            &expected["moved"],
            plan.moved.iter().map(actual_move).collect(),
            rule,
            "moved",
        );
        assert_rows(
            &expected["stayed"],
            plan.stayed.iter().map(actual_stay).collect(),
            rule,
            "stayed",
        );
        let expected_lines: Vec<String> = expected["moved_lines"]
            .as_array()
            .map(|values| {
                values
                    .iter()
                    .map(|value| {
                        value.as_str().expect("MOVED line").to_string()
                    })
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(
            plan.moved_lines, expected_lines,
            "{rule} ({name}): MOVED bytes"
        );
        assert_source_moved_bytes(&staged, &sources, &plan, rule);
        assert_postimage_lines(
            &staged,
            expected,
            "depends_on",
            "**DEPENDS ON:**",
            rule,
        );
        assert_postimage_lines(
            &staged,
            expected,
            "blocks",
            "**BLOCKS:**",
            rule,
        );
        assert_task_fields_preserved(&before, &staged, rule);
        assert_derived_dependency_fields(&staged, &plan.moved, &settings, rule);

        let expected_warnings = expected["warnings"]
            .as_array()
            .map(|warnings| {
                warnings
                    .iter()
                    .map(|warning| {
                        (
                            warning["code"].as_str().expect("warning code"),
                            warning["reason"].as_str().expect("warning reason"),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let actual_warnings: Vec<(&str, &str)> = plan
            .stay_warnings
            .iter()
            .map(|warning| (warning.code, warning.reason.code()))
            .collect();
        assert_eq!(actual_warnings, expected_warnings, "{rule}: warning codes");
        assert!(
            plan.warnings.is_empty(),
            "{rule}: unexpected plain warnings"
        );

        for row in &plan.moved {
            let note = staged.get(&row.path).expect("row note");
            let block_id =
                row.block_id.as_deref().expect("vector row block id");
            let line = note
                .lines()
                .position(|line| {
                    line.starts_with("- ")
                        && line.contains("#task")
                        && line.ends_with(&format!("^{block_id}"))
                })
                .expect("row task line")
                + 1;
            assert_eq!(row.line, line, "{rule}: final staged line number");
        }
        for row in &plan.stayed {
            let note = staged.get(&row.path).expect("row note");
            let block_id =
                row.block_id.as_deref().expect("vector row block id");
            let line = note
                .lines()
                .position(|line| {
                    line.starts_with("- ")
                        && line.contains("#task")
                        && line.ends_with(&format!("^{block_id}"))
                })
                .expect("row task line")
                + 1;
            assert_eq!(row.line, line, "{rule}: final staged line number");
        }

        // The planner is a pre-close pass: it must never close or otherwise
        // rewrite any source task line. The full task-head preservation check
        // above covers the sources as well as dependents and targets.
        for (path, source_id) in &sources {
            let original = before.get(path).expect("source preimage");
            let postimage = staged.get(path).expect("source postimage");
            let original_head =
                find_task_head(original, source_id).expect("source head");
            let post_head =
                find_task_head(postimage, source_id).expect("source post head");
            assert_eq!(
                original_head, post_head,
                "{rule}: source stays pre-close"
            );
        }

        if gesture.get("action").and_then(Value::as_str) == Some("unchanged") {
            assert_eq!(
                staged, before,
                "{rule}: Unchanged gesture writes nothing"
            );
            assert_eq!(plan.target_verdict, TargetVerdict::Accepts);
        }
    }
}

#[test]
fn stay_reason_codes_match_the_fixture_contract() {
    assert_eq!(StayReason::IsTarget.code(), "is_target");
    assert_eq!(StayReason::Cycle.code(), "cycle");
    assert_eq!(StayReason::ProjectInternal.code(), "project_internal");
    assert_eq!(StayReason::TargetUnavailable.code(), "target_unavailable");
    assert_eq!(StayReason::MalformedLine.code(), "malformed_line");
    assert_eq!(StayReason::ReadOnly.code(), "read_only");
    assert_eq!(TargetVerdict::EventTask.code(), "event_task");
}
