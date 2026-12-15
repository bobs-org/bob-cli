//! Shared `tests/fixtures/task_instants/vectors.json` cases plus the
//! placement-helper properties from `docs/task-instants.md`.

use chrono::NaiveDateTime;
use serde_json::{json, Value};

use super::{
    place_instant, remove_instant, repair_open_instants, stamp_birth,
    task_instants, InstantIssueCode, InstantKey, InstantRepairAction,
    TaskInstants,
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

/// `bob task tidy`'s companion repair on open lines
/// (`docs/task-instants.md` §Tidy repair). Each row is the input, the
/// repaired line (`None` when nothing changes), and the fixes as
/// `key action code`.
#[test]
fn open_lines_repair_their_companions() {
    let cases: &[(&str, Option<&str>, &[&str])] = &[
        (
            "- [ ] #task Call [fresh:: 2026-12-14] [created_at:: 2026-12-14T19:15] [created::2026-12-14]",
            None,
            &[],
        ),
        ("- [ ] #task Buy milk [created::2026-12-10]", None, &[]),
        (
            "- [ ] #task Call (created_at:: 2026-12-14T19:15) [created::2026-12-14]",
            None,
            &[],
        ),
        (
            "- [ ] #task Call [created_at::2026-12-14T19:15]  [created::2026-12-14]",
            None,
            &[],
        ),
        (
            "- [ ] #task Call [created_at:: 2026-12-14T19:15] [fresh:: 2026-12-14] [created::2026-12-14]",
            Some("- [ ] #task Call [fresh:: 2026-12-14] [created_at:: 2026-12-14T19:15] [created::2026-12-14]"),
            &["created_at placed -"],
        ),
        (
            "- [ ] #task Call [created::2026-12-14] [created_at:: 2026-12-14T19:15]",
            Some("- [ ] #task Call [created_at:: 2026-12-14T19:15] [created::2026-12-14]"),
            &["created_at placed task_time_misplaced"],
        ),
        (
            "- [ ] #task Ask [created_at:: 2026-12-14T19:15] about it [created::2026-12-14]",
            Some("- [ ] #task Ask about it [created_at:: 2026-12-14T19:15] [created::2026-12-14]"),
            &["created_at placed task_time_misplaced"],
        ),
        (
            "- [ ] #task Call [created::2026-12-14] ^call [created_at:: 2026-12-14T19:15]",
            Some("- [ ] #task Call [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^call"),
            &["created_at placed task_time_misplaced"],
        ),
        (
            "- [ ] #task Call [created_at:: 2026-12-14T19:15] [created_at:: 2026-12-14T19:15] [created::2026-12-14]",
            Some("- [ ] #task Call [created_at:: 2026-12-14T19:15] [created::2026-12-14]"),
            &["created_at placed task_time_duplicate"],
        ),
        (
            "- [ ] #task Call [created_at:: 2026-12-14T19:15] [created_at:: 2026-12-14T19:16] [created::2026-12-14]",
            Some("- [ ] #task Call [created::2026-12-14]"),
            &["created_at dropped task_time_duplicate"],
        ),
        (
            "- [ ] #task Call [closed_at:: 2026-12-14T19:42] [created::2026-12-14]",
            Some("- [ ] #task Call [created::2026-12-14]"),
            &["closed_at dropped closed_at_on_open_task"],
        ),
        (
            "- [ ] #task Call [created_at:: 2026-12-13T23:59] [created::2026-12-14]",
            Some("- [ ] #task Call [created::2026-12-14]"),
            &["created_at dropped task_time_mismatch"],
        ),
        (
            "- [ ] #task Water plants [created_at:: 2026-12-14T19:15] [repeat:: every week] [created::2026-12-14]",
            Some("- [ ] #task Water plants [repeat:: every week] [created::2026-12-14]"),
            &["created_at dropped task_time_on_recurring"],
        ),
        (
            "- [ ] #task Call [created_at:: 2026-12-14 19:15] [created::2026-12-14]",
            Some("- [ ] #task Call [created::2026-12-14]"),
            &["created_at dropped task_time_malformed"],
        ),
        (
            "- [ ] #task Plain [created_at:: 2026-12-14T19:15]",
            Some("- [ ] #task Plain"),
            &["created_at dropped task_time_misplaced"],
        ),
        (
            "- [ ] #task Call [created_at:: 2026-12-14T19:15] [closed_at:: 2026-12-14T19:42] [fresh:: 2026-12-14] [created::2026-12-14] ^call",
            Some("- [ ] #task Call [fresh:: 2026-12-14] [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^call"),
            &["closed_at dropped closed_at_on_open_task", "created_at placed -"],
        ),
        (
            "\t- [/] #task Nested [created::2026-12-14] [created_at:: 2026-12-14T19:15]",
            Some("\t- [/] #task Nested [created_at:: 2026-12-14T19:15] [created::2026-12-14]"),
            &["created_at placed task_time_misplaced"],
        ),
        // Another key spelling or a code-straddling field cannot be
        // removed exactly, so it stays (and keeps its lint).
        (
            "- [ ] #task Call [Created_at:: 2026-12-14T19:15] [created::2026-12-14]",
            None,
            &[],
        ),
        (
            "- [ ] #task Call [created_at:: `2026-12-14T19:15`] [created::2026-12-14]",
            None,
            &[],
        ),
        // A bracket inside the value could swallow the next field.
        (
            "- [ ] #task Call [created_at:: 2026-12-14T19:15) [created::2026-12-14]",
            None,
            &[],
        ),
        // Closed and non-`#task` lines are never rewritten.
        (
            "- [x] #task Call [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14]",
            None,
            &[],
        ),
        (
            "- [-] #task Call [created::2026-12-14] [created_at:: 2026-12-14T19:15] [cancelled:: 2026-12-14]",
            None,
            &[],
        ),
        (
            "- [ ] Call back [created_at:: 2026-12-14T19:15] [created::2026-12-14]",
            None,
            &[],
        ),
    ];
    for (input, expected, fixes) in cases {
        let repair = repair_open_instants(input);
        assert_eq!(
            repair.as_ref().map(|repair| repair.line.as_str()),
            *expected,
            "{input}"
        );
        let actual: Vec<String> = repair
            .iter()
            .flat_map(|repair| repair.fixes.iter())
            .map(|fix| {
                format!(
                    "{} {} {}",
                    fix.key.as_str(),
                    fix.action.as_str(),
                    fix.code.map_or("-", InstantIssueCode::as_str)
                )
            })
            .collect();
        assert_eq!(actual, *fixes, "{input}");
        if let Some(repair) = repair {
            assert_eq!(
                repair_open_instants(&repair.line),
                None,
                "a repaired line needs no second repair: {input}"
            );
            assert!(
                task_instants(&repair.line).issues.is_empty(),
                "a repaired line resolves cleanly: {input}"
            );
        }
    }
}

/// Over every shared resolve vector: a repair only ever touches open
/// `#task` lines, never invents a minute, and settles in one pass.
#[test]
fn repair_settles_and_never_invents_minutes() {
    for case in cases().iter().filter(|case| case["op"] == "resolve") {
        let id = text(case, "id");
        let input = text(case, "input");
        let Some(repair) = repair_open_instants(input) else {
            continue;
        };
        assert!(
            input.contains("- [ ]") || input.contains("- [/]"),
            "{id}: only open lines change"
        );
        assert_eq!(repair_open_instants(&repair.line), None, "{id}");
        let before = task_instants(input);
        let after = task_instants(&repair.line);
        for fix in &repair.fixes {
            if fix.action == InstantRepairAction::Placed {
                assert!(
                    after
                        .created
                        .as_ref()
                        .and_then(|created| created.minute)
                        .is_some(),
                    "{id}: a placed created_at resolves"
                );
            }
        }
        assert_eq!(
            after.created.as_ref().map(|created| created.date),
            before.created.as_ref().map(|created| created.date),
            "{id}: the created date never changes"
        );
        assert_eq!(after.closed, before.closed, "{id}: closes never change");
    }
}

fn birth() -> Option<NaiveDateTime> {
    parse_strict_local_minute("2026-12-14T19:15")
}

/// `stamp_birth(_, None)` is a reconstruction or an ambiguous writer:
/// the line never changes.
#[test]
fn stamp_birth_none_is_unchanged() {
    let line = "- [ ] #task buy milk [created::2026-12-14]";
    assert_eq!(stamp_birth(line, None), line);
}

/// A canonical capture line gains the companion directly left of
/// `[created::]`; every Tasks field and the block ID stay after it.
#[test]
fn stamp_birth_places_left_of_created() {
    assert_eq!(
        stamp_birth("- [ ] #task buy milk [created::2026-12-14]", birth()),
        "- [ ] #task buy milk [created_at:: 2026-12-14T19:15] \
         [created::2026-12-14]"
    );
    assert_eq!(
        stamp_birth(
            "- [?] #task buy milk [created::2026-12-14] [priority::high] \
             [scheduled::2026-12-16] ^milk",
            birth()
        ),
        "- [?] #task buy milk [created_at:: 2026-12-14T19:15] \
         [created::2026-12-14] [priority::high] [scheduled::2026-12-16] ^milk"
    );
    assert_eq!(
        stamp_birth("- [*] #task focus [created::2026-12-14] ^focus", birth()),
        "- [*] #task focus [created_at:: 2026-12-14T19:15] \
         [created::2026-12-14] ^focus"
    );
}

/// A freshness stamp already on the line stays left of the companion.
#[test]
fn stamp_birth_keeps_fresh_left_of_the_companion() {
    assert_eq!(
        stamp_birth(
            "- [ ] #task buy milk [fresh::2026-12-14] [created::2026-12-14]",
            birth()
        ),
        "- [ ] #task buy milk [fresh::2026-12-14] \
         [created_at:: 2026-12-14T19:15] [created::2026-12-14]"
    );
}

/// Every resolver refusal returns the input unchanged.
#[test]
fn stamp_birth_refusals_are_unchanged() {
    for line in [
        // Recurring.
        "- [ ] #task water plants [repeat:: every day] [created::2026-12-14]",
        // `created` on another day.
        "- [ ] #task buy milk [created::2026-12-13]",
        // No `created`.
        "- [ ] #task buy milk",
        "- [ ] #task buy milk [priority::high]",
        // Two `created` fields.
        "- [ ] #task buy milk [created::2026-12-14] [created::2026-12-14]",
        // A plain bullet and a note bullet.
        "- buy milk [created::2026-12-14]",
        "\t- a note [created::2026-12-14]",
        // A requirement: a checkbox without `#task`.
        "\t- [ ] call the store [created::2026-12-14]",
    ] {
        assert_eq!(stamp_birth(line, birth()), line, "{line}");
    }
}

/// An authored `created_at` already on the line is never rewritten.
#[test]
fn stamp_birth_leaves_an_authored_companion() {
    for line in [
        "- [ ] #task a [created_at:: 2026-12-14T08:00] [created::2026-12-14]",
        "- [ ] #task a [created_at:: nope] [created::2026-12-14]",
    ] {
        assert_eq!(stamp_birth(line, birth()), line, "{line}");
    }
}

/// One trailing line ending survives, and only the companion is added.
#[test]
fn stamp_birth_preserves_the_line_ending() {
    for ending in ["\n", "\r\n"] {
        let line =
            format!("\t- [ ] #task split [created:: 2026-12-14] ^s1{ending}");
        assert_eq!(
            stamp_birth(&line, birth()),
            format!(
                "\t- [ ] #task split [created_at:: 2026-12-14T19:15] \
                 [created:: 2026-12-14] ^s1{ending}"
            )
        );
    }
    let refused = "- [ ] #task split\n";
    assert_eq!(stamp_birth(refused, birth()), refused);
}
