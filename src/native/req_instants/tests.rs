//! Shared `tests/fixtures/req_instants/vectors.json` cases plus the
//! placer, gate, and row-key properties from `docs/task-instants.md`
//! §Requirements.

use std::path::Path;

use chrono::NaiveDateTime;
use serde_json::{json, Value};

use super::{
    peel_req_birth, place_req_birth, remove_req_birth, req_birth,
    req_birth_stamp, req_effective_birth, req_reference_minute, ReqBirth,
    ReqBirthIssue,
};
use crate::native::{
    note_stamp::task_birth_minute,
    note_tasks::{self, NoteTaskSettings},
    task_fields::{format_local_minute, parse_strict_local_minute},
    task_instants::is_recurring_line,
    task_reqs::{
        note_req_forest, owner_of_line, req_key_text, req_row_key, ReqNode,
    },
};

const FAMILIES: [(&str, &str); 6] = [
    ("resolve", "RI"),
    ("place", "RP"),
    ("remove", "RR"),
    ("key_text", "RK"),
    ("forest", "RF"),
    ("gate", "RG"),
];

fn vectors() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/req_instants/vectors.json"
    ))
    .expect("req_instants vectors parse")
}

fn cases() -> Vec<Value> {
    let vectors = vectors();
    assert_eq!(vectors["schema_version"], 1, "schema_version");
    vectors["cases"].as_array().expect("cases").clone()
}

fn settings() -> NoteTaskSettings {
    note_tasks::read_settings(Path::new("/no-bob-vault"))
}

fn text<'a>(case: &'a Value, field: &str) -> &'a str {
    let id = case["id"].as_str().unwrap_or("?");
    case[field]
        .as_str()
        .unwrap_or_else(|| panic!("{id}: missing string {field}"))
}

fn minute(case: &Value) -> NaiveDateTime {
    let raw = text(case, "minute");
    parse_strict_local_minute(raw)
        .unwrap_or_else(|| panic!("fixture minute {raw} is strict"))
}

fn minute_json(minute: Option<NaiveDateTime>) -> Value {
    minute.map_or(Value::Null, |minute| json!(format_local_minute(minute)))
}

fn resolved_json(resolved: ReqBirth) -> Value {
    match resolved {
        Ok(minute) => json!({"minute": minute_json(minute), "issue": null}),
        Err(issue) => json!({"minute": null, "issue": issue.as_str()}),
    }
}

/// `source_lines` joined with `\n` (or `\r\n` for `eol: "crlf"`) plus a
/// trailing line break, and the lines themselves.
fn source(case: &Value) -> (String, Vec<String>) {
    let id = text(case, "id");
    let lines: Vec<String> = case["source_lines"]
        .as_array()
        .unwrap_or_else(|| panic!("{id}: source_lines"))
        .iter()
        .map(|line| line.as_str().expect("source line").to_string())
        .collect();
    let eol = match case["eol"].as_str() {
        Some("crlf") => "\r\n",
        None => "\n",
        Some(other) => panic!("{id}: unknown eol {other}"),
    };
    let mut contents = lines.join(eol);
    contents.push_str(eol);
    (contents, lines)
}

fn owner_birth(lines: &[String], node: &ReqNode) -> Option<NaiveDateTime> {
    task_birth_minute(&lines[node.owner_line])
}

fn check_forest(case: &Value, settings: &NoteTaskSettings) {
    let id = text(case, "id");
    let (contents, lines) = source(case);
    let forest = note_req_forest(&contents, settings);
    let expected = case["expect"]["nodes"].as_array().expect("nodes");
    assert_eq!(forest.len(), expected.len(), "{id}: node count");
    for (node, expect) in forest.iter().zip(expected) {
        let line = node.line_index + 1;
        assert_eq!(line, expect["line"], "{id}: line");
        assert_eq!(node.depth, expect["depth"], "{id}: depth at {line}");
        assert_eq!(
            minute_json(node.created_at),
            expect["created_at"],
            "{id}: created_at at {line}"
        );
        assert_eq!(
            minute_json(req_effective_birth(
                &forest,
                owner_birth(&lines, node),
                node.line_index,
            )),
            expect["effective"],
            "{id}: effective at {line}"
        );
        assert_eq!(
            req_key_text(&node.text),
            text(expect, "key_text"),
            "{id}: key_text at {line}"
        );
        // The line-level resolver agrees with the forest on req lines.
        assert_eq!(
            req_birth(&lines[node.line_index]).ok().flatten(),
            node.created_at,
            "{id}: line-level resolve at {line}"
        );
    }
}

/// Run one gate case the way a writer does: find the parent's owner, read
/// its birth minute and recurrence, resolve R over the forest, and gate.
fn gated(case: &Value, settings: &NoteTaskSettings) -> String {
    let id = text(case, "id");
    let (contents, lines) = source(case);
    let parent = case["parent"].as_u64().expect("parent line") as usize - 1;
    let owner = owner_of_line(&contents, parent, settings)
        .unwrap_or_else(|| panic!("{id}: the parent has an owner"));
    let owner_line = &lines[owner];
    let forest = note_req_forest(&contents, settings);
    let reference = req_reference_minute(
        &forest,
        task_birth_minute(owner_line),
        (parent != owner).then_some(parent),
    );
    req_birth_stamp(
        text(case, "head"),
        minute(case),
        reference,
        is_recurring_line(owner_line),
        case["in_creation_session"].as_bool().unwrap_or(false),
    )
}

#[test]
fn fixture_ids_are_contiguous_per_family() {
    for (op, prefix) in FAMILIES {
        let ids: Vec<String> = cases()
            .iter()
            .filter(|case| case["op"] == op)
            .map(|case| text(case, "id").to_string())
            .collect();
        assert!(!ids.is_empty(), "{op}: the family is nonempty");
        for (index, id) in ids.iter().enumerate() {
            assert_eq!(*id, format!("{prefix}{}", index + 1), "{op}");
        }
    }
}

#[test]
fn shared_req_instants_vectors() {
    let settings = settings();
    let cases = cases();
    assert!(!cases.is_empty());
    for case in &cases {
        let id = text(case, "id");
        let expect = &case["expect"];
        match text(case, "op") {
            "resolve" => {
                assert_eq!(
                    resolved_json(req_birth(text(case, "input"))),
                    *expect,
                    "{id}"
                );
            }
            "place" => {
                let input = text(case, "input");
                let placed = place_req_birth(input, minute(case));
                assert_eq!(placed.line, text(expect, "line"), "{id}: line");
                assert_eq!(
                    placed.refused.map(ReqBirthIssue::as_str),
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
                assert_eq!(
                    remove_req_birth(text(case, "input")),
                    expect,
                    "{id}"
                );
            }
            "key_text" => {
                let input = text(case, "input");
                let expect = expect.as_str().expect("expect text");
                assert_eq!(req_key_text(input), expect, "{id}");
            }
            "forest" => check_forest(case, &settings),
            "gate" => {
                let expect = expect.as_str().expect("expect text");
                assert_eq!(gated(case, &settings), expect, "{id}");
            }
            other => panic!("{id}: unknown op {other}"),
        }
    }
}

/// Every non-refused placement resolves with exactly that minute; a
/// refusal returns the input unchanged; placing again changes nothing.
#[test]
fn placed_fields_always_resolve_and_are_idempotent() {
    for case in cases().iter().filter(|case| case["op"] == "place") {
        let id = text(case, "id");
        let input = text(case, "input");
        let minute = minute(case);
        let placed = place_req_birth(input, minute);
        if placed.refused.is_some() {
            assert!(!placed.changed, "{id}: a refusal never changes the line");
            assert_eq!(placed.line, input, "{id}");
            continue;
        }
        assert_eq!(req_birth(&placed.line), Ok(Some(minute)), "{id}");
        let again = place_req_birth(&placed.line, minute);
        assert_eq!(again.line, placed.line, "{id}: second pass");
        assert!(!again.changed, "{id}: second pass changes nothing");
    }
}

/// Removing twice equals removing once, and a removed line has no field.
#[test]
fn removal_is_idempotent() {
    for case in cases().iter().filter(|case| case["op"] == "remove") {
        let id = text(case, "id");
        let once = remove_req_birth(text(case, "input"));
        assert_eq!(remove_req_birth(&once), once, "{id}: second pass");
    }
}

/// Gating a gated head again never adds a second field.
#[test]
fn gate_is_idempotent_on_a_second_pass() {
    let settings = settings();
    for case in cases().iter().filter(|case| case["op"] == "gate") {
        let id = text(case, "id");
        let once = gated(case, &settings);
        let mut again = case.clone();
        again["head"] = json!(once);
        assert_eq!(gated(&again, &settings), once, "{id}: second pass");
    }
}

/// A field the placer or the gate writes never changes the req's row key:
/// the semantic text peels it.
#[test]
fn a_valid_field_never_changes_the_row_key() {
    let settings = settings();
    let owner = "- [ ] #task Owner [created_at:: 2026-12-15T12:12] [created::2026-12-15] ^owner";
    for case in cases().iter().filter(|case| case["op"] == "place") {
        let id = text(case, "id");
        let input = text(case, "input");
        let placed = place_req_birth(input, minute(case));
        if placed.refused.is_some() || !input.starts_with('\t') {
            continue;
        }
        let key = |line: &str| {
            let contents =
                format!("{owner}\n{}\n", line.trim_end_matches(['\r', '\n']));
            let forest = note_req_forest(&contents, &settings);
            let node = forest.first().unwrap_or_else(|| panic!("{id}: a req"));
            req_row_key("owner", &node.path, &node.text)
        };
        let stripped = remove_req_birth(input);
        assert_eq!(key(&placed.line), key(&stripped), "{id}");
    }
}

#[test]
fn peel_takes_only_a_valid_trailing_field() {
    assert_eq!(
        peel_req_birth("Added later [created_at:: 2026-12-15T12:24]"),
        "Added later"
    );
    assert_eq!(
        peel_req_birth("Added later [created_at:: 2026-12-15 12:24]"),
        "Added later [created_at:: 2026-12-15 12:24]"
    );
    // The field is peeled before the note lead, never the other way round.
    assert_eq!(
        req_key_text(
            "*2026-12-15 12:20* — Handles CRLF [created_at:: 2026-12-15T12:24]"
        ),
        "Handles CRLF"
    );
}

#[test]
fn gate_compares_whole_minutes() {
    let reference = parse_strict_local_minute("2026-12-15T12:12");
    let with_seconds = parse_strict_local_minute("2026-12-15T12:12")
        .and_then(|minute| {
            minute.checked_add_signed(chrono::Duration::seconds(42))
        })
        .expect("a minute with seconds");
    // A clock sample inside the reference minute is that minute.
    assert_eq!(
        req_birth_stamp(
            "- [ ] Also at birth",
            with_seconds,
            reference,
            false,
            false
        ),
        "- [ ] Also at birth"
    );
    // A stamp written from such a sample drops the seconds.
    assert_eq!(
        req_birth_stamp(
            "- [ ] Unknown owner",
            with_seconds,
            None,
            false,
            false
        ),
        "- [ ] Unknown owner [created_at:: 2026-12-15T12:12]"
    );
}

#[test]
fn every_issue_has_a_code_and_a_message() {
    for issue in [
        ReqBirthIssue::Duplicate,
        ReqBirthIssue::Malformed,
        ReqBirthIssue::Misplaced,
        ReqBirthIssue::WithCreated,
        ReqBirthIssue::WithClosedAt,
    ] {
        assert!(issue.as_str().starts_with("req_time_"), "{issue:?}");
        assert!(issue.message().contains("created_at"), "{issue:?}");
    }
}
