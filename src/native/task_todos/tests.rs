use std::{collections::BTreeMap, path::Path};

use serde_json::{json, Value};

use super::{
    card::{card_copy, ArmGesture, CardTask},
    *,
};
use crate::native::{
    gmail::config::DEFAULT_FOLDER, note_tasks, task_status_hooks,
};

const VECTORS: &str =
    include_str!("../../../tests/fixtures/task_todos/vectors.json");
const CARD: &str = include_str!("../../../tests/fixtures/task_todos/card.json");
const ARMING: &str =
    include_str!("../../../tests/fixtures/task_todos/arming.json");

fn settings(global_filter: &str, gmail_folder: &str) -> NoteTaskSettings {
    let mut settings = task_status_hooks::parse_tasks_settings(
        Path::new("/no-bob-vault"),
        None,
    );
    settings.global_filter = global_filter.to_owned();
    settings.gmail_folder = gmail_folder.to_owned();
    settings
}

fn default_settings() -> NoteTaskSettings {
    settings("#task", DEFAULT_FOLDER)
}

/// Every case of a shared fixture, after checking its IDs never renumber.
fn cases(fixture: &str, prefix: &str) -> Vec<Value> {
    let fixture: Value = serde_json::from_str(fixture).expect("valid JSON");
    assert_eq!(fixture["schema_version"], 1);
    assert_eq!(fixture["contract"], "docs/task-todos.md");
    let cases = fixture["cases"].as_array().expect("case list").clone();
    assert!(!cases.is_empty());
    for (index, case) in cases.iter().enumerate() {
        assert_eq!(case["id"], format!("{prefix}{}", index + 1));
    }
    cases
}

/// Join source lines, expanding `{"repeat": line, "times": n}` entries.
fn source(lines: &Value, eol: &str) -> String {
    let mut out = String::new();
    for line in lines.as_array().expect("source lines") {
        let (text, times) = match line.as_str() {
            Some(text) => (text, 1),
            None => (
                line["repeat"].as_str().expect("repeat text"),
                line["times"].as_u64().expect("repeat count"),
            ),
        };
        for _ in 0..times {
            out.push_str(text);
            out.push_str(eol);
        }
    }
    out
}

fn span(range: &Range<usize>) -> Value {
    json!([range.start, range.end])
}

fn item_json(item: &TodoItem) -> Value {
    json!({
        "kind": item.kind.name(),
        "line": item.line_index + 1,
        "header": item.header,
        "header_span": span(&item.header_span),
        "body_span": span(&item.body_span),
        "paint_spans": item.paint_spans.iter().map(span).collect::<Vec<_>>(),
        "excerpt": item.excerpt,
    })
}

fn task_json(task: &TaskTodos) -> Value {
    json!({
        "line": task.line_index + 1,
        "block_id": task.block_id,
        "count": task.count(),
        "items": task.items.iter().map(item_json).collect::<Vec<_>>(),
        "faded": task.faded.iter().map(item_json).collect::<Vec<_>>(),
    })
}

#[test]
fn vectors_match_the_detector() {
    for case in cases(VECTORS, "TT") {
        let id = &case["id"];
        let eol = match case["eol"].as_str() {
            Some("crlf") => "\r\n",
            _ => "\n",
        };
        let contents = source(&case["source_lines"], eol);
        let settings = settings(
            case["global_filter"].as_str().unwrap_or("#task"),
            case["gmail_folder"].as_str().unwrap_or(DEFAULT_FOLDER),
        );
        let found = note_todos(&contents, &settings);
        let actual: Vec<Value> = found.iter().map(task_json).collect();
        let expected = case["expect"]["tasks"].as_array().expect("tasks");
        assert_eq!(actual.len(), expected.len(), "{id}: every task is known");
        for (actual, expected) in actual.iter().zip(expected) {
            assert_eq!(actual, expected, "{id} {}", case["title"]);
        }

        // Spans name the source, not a copy of it.
        let lines: Vec<&str> = contents.lines().collect();
        for item in found.iter().flat_map(|task| task.items.iter()) {
            let line = lines[item.line_index];
            assert_eq!(&line[item.header_span.clone()], item.header, "{id}");
            assert_eq!(&line[item.body_span.clone()], item.body, "{id}");
        }
    }
}

#[test]
fn a_long_body_is_kept_whole_beside_its_excerpt() {
    let body = "word ".repeat(60);
    let found = note_todos(
        &format!("- [ ] #task Long\n\t- TODO: {body}\n"),
        &default_settings(),
    );
    let item = &found[0].items[0];
    assert_eq!(item.body, body.trim());
    assert_eq!(item.excerpt.chars().count(), MAX_EXCERPT_CHARS);
    assert_eq!(item.excerpt_line(), format!("TODO: {}", item.excerpt));

    let stub = note_todos("- [ ] #task S\n\t- TODO\n", &default_settings());
    assert_eq!(stub[0].items[0].excerpt_line(), "TODO");
}

#[test]
fn card_wording_matches_the_fixture() {
    let gestures = [
        ArmGesture::Arm,
        ArmGesture::Reopen,
        ArmGesture::Split,
        ArmGesture::Carry,
        ArmGesture::Promote,
    ];
    for case in cases(CARD, "TC") {
        let id = &case["id"];
        let gesture = gestures
            .into_iter()
            .find(|gesture| case["gesture"] == gesture.name())
            .unwrap_or_else(|| panic!("{id}: unknown gesture"));
        let tasks: Vec<CardTask<'_>> = case["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .map(|task| CardTask {
                path: task["path"].as_str().expect("path"),
                title: task["title"].as_str().expect("title"),
                count: task["count"].as_u64().expect("count") as usize,
            })
            .collect();
        let armed = case["armed_count"].as_u64().expect("armed") as usize;
        let actual = card_copy(gesture, armed, &tasks).map(|copy| {
            json!({
                "title": copy.title,
                "subtitle": copy.subtitle,
                "consequence": copy.consequence,
                "keep": copy.keep,
                "confirm": copy.confirm,
            })
        });
        assert_eq!(json!(actual), case["expect"], "{id}");
    }
}

/// One side of an arming case: whether the named task is armed, and its
/// count.
fn side(
    notes: &BTreeMap<String, String>,
    at: &Value,
    settings: &NoteTaskSettings,
) -> Option<(bool, usize)> {
    let contents = notes.get(at["path"].as_str()?).expect("known note");
    let index = at["line"].as_u64().expect("line") as usize - 1;
    let line = contents.lines().nth(index).expect("line in note");
    let scan = note_tasks::scan(contents, settings);
    let task = scan.task_at(index).expect("a task line");
    let count = note_todos(contents, settings)
        .iter()
        .find(|found| found.line_index == index)
        .expect("a record per task")
        .count();
    Some((is_armed(line, task), count))
}

#[test]
fn arming_cases_match_the_fixture() {
    let settings = default_settings();
    for case in cases(ARMING, "TR") {
        let id = &case["id"];
        let notes = |side: &str| -> BTreeMap<String, String> {
            case[side]
                .as_object()
                .expect("notes")
                .iter()
                .map(|(path, lines)| (path.clone(), source(lines, "\n")))
                .collect()
        };
        let (before, after) = (notes("before"), notes("after"));
        let mut tasks = Vec::new();
        let mut total = 0;
        for target in case["targets"].as_array().expect("targets") {
            let was = side(&before, &target["before"], &settings);
            let Some((armed, count)) =
                side(&after, &target["after"], &settings)
            else {
                continue;
            };
            if newly_arms(was.map(|(armed, _)| armed), armed) {
                total += count;
                tasks.push(json!({
                    "path": target["after"]["path"],
                    "line": target["after"]["line"],
                    "count": count,
                }));
            }
        }
        assert_eq!(
            json!({
                "ask": total > 0,
                "armed_count": tasks.len(),
                "total": total,
                "tasks": tasks,
            }),
            case["expect"],
            "{id} {}",
            case["title"]
        );
    }
}

/// The shared vectors cover the other two warning rows; plugins copy those.
#[test]
fn a_keep_route_row_is_bobs_own() {
    assert!(is_bob_warning(
        "\t- ⚠️ **KEEP ROUTE:** No project \"TODO\" — did you mean todo?"
    ));
    assert!(!is_bob_warning("\t- KEEP ROUTE: TODO: mine"));
}
