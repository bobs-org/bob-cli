use serde_json::{json, Value};

use super::*;
use crate::native::gmail::config::DEFAULT_FOLDER;

const VECTORS: &str =
    include_str!("../../../tests/fixtures/task_anatomy/vectors.json");

fn source_of(case: &Value) -> String {
    let lines: Vec<&str> = case["source_lines"]
        .as_array()
        .expect("source_lines")
        .iter()
        .map(|line| line.as_str().expect("line string"))
        .collect();
    let ending = if case["eol"].as_str() == Some("crlf") {
        "\r\n"
    } else {
        "\n"
    };
    let mut source = lines.join(ending);
    source.push_str(ending);
    source
}

fn row_json(row: &AnatomyRow) -> Value {
    json!({
        "line": row.line_index + 1,
        "owner": row.owner_line + 1,
        "owner_state": row.owner_state.name(),
        "role": row.role.name(),
        "kind": row.kind,
        "origin": row.origin.map(LinkOrigin::name),
        "depth": row.depth,
    })
}

fn global_filter_of(case: &Value) -> &str {
    case["global_filter"].as_str().unwrap_or("#task")
}

fn gmail_folder_of(case: &Value) -> &str {
    case["gmail_folder"].as_str().unwrap_or(DEFAULT_FOLDER)
}

#[test]
fn fixture_lists_every_shared_case_without_renumbering() {
    let vectors: Value =
        serde_json::from_str(VECTORS).expect("valid TA vectors");
    assert_eq!(vectors["schema_version"], 1);
    let cases = vectors["cases"].as_array().expect("case list");
    assert!(!cases.is_empty(), "the shared vector set is nonempty");
    for (index, case) in cases.iter().enumerate() {
        assert_eq!(case["id"], format!("TA{}", index + 1));
    }
}

#[test]
fn fixture_vectors_match_classifier() {
    let vectors: Value =
        serde_json::from_str(VECTORS).expect("valid TA vectors");
    let cases = vectors["cases"].as_array().expect("case list");
    for case in cases {
        check_vector_case(case);
    }
}

fn check_vector_case(case: &Value) {
    let id = case["id"].as_str().unwrap_or("?");
    let contents = source_of(case);
    let rows =
        task_anatomy(&contents, global_filter_of(case), gmail_folder_of(case));
    let expected = case["expect"]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{id} has expect.rows"));
    let actual: Vec<Value> = rows.iter().map(row_json).collect();
    assert_eq!(
        actual.len(),
        expected.len(),
        "{id} classifies every expected row\nactual: {actual:?}\nexpected: {expected:?}"
    );
    for (index, (got, want)) in actual.iter().zip(expected.iter()).enumerate() {
        assert_eq!(
            got, want,
            "{id} row {index}: actual {got} != expected {want}"
        );
    }
}
