//! Shared `tests/fixtures/task_instants/vectors.json` cases plus the
//! placement-helper properties from `docs/task-instants.md`.

use chrono::NaiveDateTime;
use serde_json::{json, Value};

use super::{
    place_instant, remove_instant, task_instants, InstantKey, TaskInstants,
};
use crate::native::task_fields::{
    format_calendar_date, format_local_minute, parse_strict_local_minute,
};

fn vectors() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/task_instants/vectors.json"
    ))
    .expect("task_instants vectors parse")
}

fn cases() -> Vec<Value> {
    let vectors = vectors();
    assert_eq!(vectors["schema_version"], 1, "schema_version");
    vectors["cases"].as_array().expect("cases").clone()
}

fn text<'a>(case: &'a Value, field: &str) -> &'a str {
    let id = case["id"].as_str().unwrap_or("?");
    case[field]
        .as_str()
        .unwrap_or_else(|| panic!("{id}: missing string {field}"))
}

fn key(case: &Value) -> InstantKey {
    let raw = text(case, "key");
    InstantKey::parse(raw).unwrap_or_else(|| panic!("unknown key {raw}"))
}

fn minute(case: &Value) -> NaiveDateTime {
    let raw = text(case, "minute");
    parse_strict_local_minute(raw)
        .unwrap_or_else(|| panic!("fixture minute {raw} is strict"))
}

fn minute_json(minute: Option<NaiveDateTime>) -> Value {
    minute.map_or(Value::Null, |minute| json!(format_local_minute(minute)))
}

/// The resolver output in the fixture's `expect` shape.
fn resolved_json(resolved: &TaskInstants) -> Value {
    json!({
        "created": resolved.created.as_ref().map(|created| json!({
            "date": format_calendar_date(created.date),
            "minute": minute_json(created.minute),
        })),
        "closed": resolved.closed.as_ref().map(|closed| json!({
            "status": closed.status.as_str(),
            "date": format_calendar_date(closed.date),
            "minute": minute_json(closed.minute),
        })),
        "issues": resolved
            .issues
            .iter()
            .map(|issue| json!({
                "key": issue.key.as_str(),
                "code": issue.code.as_str(),
            }))
            .collect::<Vec<_>>(),
    })
}

#[test]
fn shared_task_instants_vectors() {
    let cases = cases();
    assert!(!cases.is_empty());
    for case in &cases {
        let id = text(case, "id");
        let input = text(case, "input");
        let expect = &case["expect"];
        match text(case, "op") {
            "resolve" => {
                assert_eq!(
                    resolved_json(&task_instants(input)),
                    *expect,
                    "{id}"
                );
            }
            "minute" => {
                let actual =
                    parse_strict_local_minute(input).map(format_local_minute);
                assert_eq!(minute_json_text(actual), *expect, "{id}");
            }
            "place" => {
                let placed = place_instant(input, key(case), minute(case));
                assert_eq!(placed.line, text(expect, "line"), "{id}: line");
                assert_eq!(
                    placed.refused.map(|code| code.as_str()),
                    expect["refused"].as_str(),
                    "{id}: refused"
                );
                assert_eq!(
                    placed.changed,
                    placed.line != input,
                    "{id}: changed"
                );
            }
            "remove" => {
                let expect = expect
                    .as_str()
                    .unwrap_or_else(|| panic!("{id}: expect line"));
                assert_eq!(remove_instant(input, key(case)), expect, "{id}");
            }
            other => panic!("{id}: unknown op {other}"),
        }
    }
}

fn minute_json_text(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::String)
}

/// Every non-refused placement resolves `key` with exactly that minute
/// and no issue for `key`.
#[test]
fn placed_companions_always_resolve() {
    for case in cases().iter().filter(|case| case["op"] == "place") {
        let id = text(case, "id");
        let key = key(case);
        let minute = minute(case);
        let placed = place_instant(text(case, "input"), key, minute);
        if placed.refused.is_some() {
            assert!(!placed.changed, "{id}: a refusal never changes the line");
            assert_eq!(placed.line, text(case, "input"), "{id}");
            continue;
        }
        let resolved = task_instants(&placed.line);
        assert!(
            resolved.issues.iter().all(|issue| issue.key != key),
            "{id}: {:?}",
            resolved.issues
        );
        let found = match key {
            InstantKey::CreatedAt => {
                resolved.created.and_then(|created| created.minute)
            }
            InstantKey::ClosedAt => {
                resolved.closed.and_then(|closed| closed.minute)
            }
        };
        assert_eq!(found, Some(minute), "{id}");
    }
}

/// Placing the same key and minute twice is a no-op the second time.
#[test]
fn placement_is_idempotent() {
    for case in cases().iter().filter(|case| case["op"] == "place") {
        let id = text(case, "id");
        let key = key(case);
        let minute = minute(case);
        let once = place_instant(text(case, "input"), key, minute);
        let twice = place_instant(&once.line, key, minute);
        assert_eq!(twice.line, once.line, "{id}");
        assert!(!twice.changed, "{id}");
    }
}

/// Removing a key leaves no minute for it on any resolve or place line.
#[test]
fn removal_leaves_no_minute() {
    for case in cases().iter().filter(|case| {
        matches!(case["op"].as_str(), Some("resolve" | "place" | "remove"))
    }) {
        let id = text(case, "id");
        let mut lines = vec![text(case, "input").to_string()];
        if case["op"] == "place" {
            lines.push(text(&case["expect"], "line").to_string());
        }
        for line in lines {
            for key in InstantKey::CANONICAL_ORDER {
                let resolved = task_instants(&remove_instant(&line, key));
                let minute = match key {
                    InstantKey::CreatedAt => {
                        resolved.created.and_then(|created| created.minute)
                    }
                    InstantKey::ClosedAt => {
                        resolved.closed.and_then(|closed| closed.minute)
                    }
                };
                assert_eq!(minute, None, "{id}: {} on {line:?}", key.as_str());
            }
        }
    }
}

/// `created\s*::` never counts `created_at::`, so a valid pair keeps
/// one `created` occurrence.
#[test]
fn partner_gate_never_counts_the_companion() {
    let resolved = task_instants(
        "- [ ] #task Call [created_at:: 2026-12-14T19:15] [created::2026-12-14]",
    );
    assert!(resolved.issues.is_empty(), "{:?}", resolved.issues);
    assert!(resolved
        .created
        .and_then(|created| created.minute)
        .is_some());
}

/// A companion whose field straddles inline code is never removed (the
/// removal would re-pair backticks), so placement refuses as a duplicate
/// instead of writing beside it.
#[test]
fn code_straddling_companions_are_left_alone() {
    let line =
        "- [ ] #task Call [created_at:: `2026-12-14T19:15`] [created::2026-12-14]";
    assert_eq!(remove_instant(line, InstantKey::CreatedAt), line);
    let minute = parse_strict_local_minute("2026-12-14T19:15").expect("minute");
    let placed = place_instant(line, InstantKey::CreatedAt, minute);
    assert_eq!(placed.line, line);
    assert_eq!(
        placed.refused.map(|code| code.as_str()),
        Some("task_time_duplicate")
    );
}
