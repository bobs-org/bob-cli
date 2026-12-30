use std::{cell::RefCell, collections::BTreeMap, path::Path};

use serde_json::Value;

use super::*;
use crate::native::{
    config,
    note_tasks::{self, BlockIdLookup, NoteTaskSettings},
    pomodoro_homes::NoteFacts,
    task_status_hooks,
    vault_links::LinkResolution,
};

const VECTORS: &str =
    include_str!("../../../tests/fixtures/task_link_marks/vectors.json");
const CATALOG: &str =
    include_str!("../../../tests/fixtures/task_link_marks/catalog.json");

/// Note headers out of a case's own notes. Nothing links to another note.
struct CaseHomes<'v>(&'v BTreeMap<String, String>);

impl HomeSource for CaseHomes<'_> {
    fn resolve(&self, _: &Path, _: &str) -> LinkResolution {
        LinkResolution::Missing
    }

    fn read_facts(&self, path: &Path) -> Option<NoteFacts> {
        self.0
            .get(path.to_str()?)
            .map(|text| NoteFacts::parse(text))
    }
}

fn settings() -> NoteTaskSettings {
    let mut settings = task_status_hooks::parse_tasks_settings(
        Path::new("/no-bob-vault"),
        None,
    );
    settings.global_filter = "#task".to_owned();
    settings
}

fn agents_config(text: &str) -> AgentsConfig {
    config::parse_agents_config(text, Path::new("config.yml")).expect("config")
}

fn marks_in<'v>(
    notes: &'v BTreeMap<String, String>,
    now: &str,
    zone: &str,
    config: &str,
) -> TaskLinkMarks<'v, CaseHomes<'v>> {
    let zone: Tz = zone.parse().expect("zone");
    let now = DateTime::parse_from_rfc3339(now).expect("now");
    let agents = AgentNotes::reading_with("agents", |note: &Path| {
        notes.get(note.to_str()?).cloned()
    });
    TaskLinkMarks::new(
        now.with_timezone(&zone),
        &agents_config(config),
        agents,
        HomeResolver::new(CaseHomes(notes)),
    )
}

/// The marks of the task that a link to `block_id` leads to, or none when it
/// leads to no task.
fn marks_of(
    marks: &mut TaskLinkMarks<'_, CaseHomes<'_>>,
    path: &str,
    text: &str,
    block_id: &str,
    row: &Row,
) -> Vec<Mark> {
    let settings = settings();
    let scan = note_tasks::scan(text, &settings);
    let todos = NoteTodos::read(text, Some(&scan), &settings);
    let BlockIdLookup::Found(task) = scan.by_block_id(block_id) else {
        return Vec::new();
    };
    let note = TaskNote {
        path: Path::new(path),
        version: NoteVersion::of(text),
        text,
        scan: &scan,
        todos: &todos,
    };
    marks.marks(&note, task.line_index, row)
}

fn row_of(row: &Value) -> Row {
    match row["kind"].as_str().expect("row kind") {
        "agenda_link" => Row::AgendaLink,
        "agenda_subtask" => Row::AgendaSubtask,
        "preview_title" => Row::PreviewTitle,
        "picker" => Row::Picker,
        "ledger_link" => Row::LedgerLink(LedgerLink {
            event: row["event"].as_str().map(|range| EventTime {
                range: range.to_owned(),
                off_clock: row["event_off_clock"] == true,
            }),
            is_live: row["live"] == true,
        }),
        kind => panic!("unknown row kind {kind}"),
    }
}

/// The surface of the catalog that `row` belongs to.
fn surface_of(row: &Row) -> &'static str {
    match row {
        Row::AgendaLink | Row::AgendaSubtask => "agenda",
        Row::PreviewTitle | Row::LedgerLink(_) => "previews",
        Row::Picker => "pickers",
    }
}

fn catalog() -> Vec<Value> {
    let catalog: Value = serde_json::from_str(CATALOG).expect("catalog");
    catalog["marks"].as_array().expect("marks").clone()
}

#[test]
fn every_vector_gets_its_marks() {
    let fixture: Value = serde_json::from_str(VECTORS).expect("vectors");
    let defaults = &fixture["defaults"];
    let mut failures = Vec::new();
    for case in fixture["cases"].as_array().expect("cases") {
        let or_default = |key: &str| match &case[key] {
            Value::Null => defaults[key].clone(),
            value => value.clone(),
        };
        let text_of = |key: &str| or_default(key).as_str().unwrap().to_owned();
        let notes: BTreeMap<String, String> =
            serde_json::from_value(case["notes"].clone()).expect("notes");
        let path = text_of("task");
        let row = row_of(&or_default("row"));
        let mut marks = marks_in(
            &notes,
            &text_of("now"),
            &text_of("timezone"),
            &text_of("config"),
        );
        let got = marks_of(
            &mut marks,
            &path,
            &notes[&path],
            &text_of("block_id"),
            &row,
        );
        let got = serde_json::to_value(got).expect("marks");
        let expected = &case["expect"]["marks"];
        if got != *expected {
            failures.push(format!(
                "{}: {}\n  want {expected}\n  got  {got}",
                case["id"], case["about"]
            ));
        }
        // Only a mark that the catalog draws on this surface may appear.
        for mark in got.as_array().unwrap() {
            let surface = surface_of(&row);
            let entry = catalog()
                .into_iter()
                .find(|entry| entry["kind"] == mark["kind"])
                .unwrap_or_else(|| panic!("{} is not listed", mark["kind"]));
            let on = &entry["surfaces"][surface];
            assert_eq!(on["draw"], "drawn", "{} {}", case["id"], mark["kind"]);
            assert_eq!(on["from"], "marks", "{} {}", case["id"], mark["kind"]);
            assert_eq!(entry["order"], mark["order"], "{}", mark["kind"]);
            assert_eq!(entry["place"], mark["place"], "{}", mark["kind"]);
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn the_catalog_is_in_draw_order_and_explains_what_it_leaves_out() {
    let catalog = catalog();
    let orders: Vec<_> =
        catalog.iter().map(|mark| mark["order"].as_u64()).collect();
    assert!(orders.is_sorted(), "{orders:?}");
    for mark in &catalog {
        for surface in ["agenda", "previews", "pickers"] {
            let on = &mark["surfaces"][surface];
            let at = format!("{} on {surface}", mark["kind"]);
            match on["draw"].as_str() {
                Some("drawn") => assert!(on["from"].is_string(), "{at}"),
                Some("later" | "no") => {
                    let reason = on["reason"].as_str().expect(&at);
                    assert!(reason.ends_with('.'), "{at}");
                }
                draw => panic!("{at}: {draw:?}"),
            }
        }
    }
}

/// A row that has everything to show wears exactly what the catalog says its
/// surface gets from `marks`.
#[test]
fn a_full_row_wears_every_mark_of_its_surface() {
    let notes = BTreeMap::from([
        (
            "bob.md".to_owned(),
            "- [/] #task TODO: ship #off [[agents/2026/a]] ^fix\n".to_owned(),
        ),
        (
            "agents/2026/a.md".to_owned(),
            "---\nagent: a\nrun: r\nstate: queued\nevidence: 0\n---\n"
                .to_owned(),
        ),
    ]);
    let ledger_link = Row::LedgerLink(LedgerLink {
        event: Some(EventTime {
            range: "1830-1900".to_owned(),
            off_clock: false,
        }),
        is_live: true,
    });
    for (surface, row) in [
        ("agenda", Row::AgendaLink),
        ("previews", ledger_link),
        ("pickers", Row::Picker),
    ] {
        let mut marks =
            marks_in(&notes, "2026-12-29T22:43:00-05:00", "UTC", "");
        let got: Vec<Value> =
            marks_of(&mut marks, "bob.md", &notes["bob.md"], "fix", &row)
                .iter()
                .map(|mark| serde_json::to_value(mark.kind).unwrap())
                .collect();
        let expected: Vec<Value> = catalog()
            .into_iter()
            .filter(|mark| mark["surfaces"][surface]["from"] == "marks")
            .map(|mark| mark["kind"].clone())
            .collect();
        assert_eq!(got, expected, "{surface}");
    }
}

#[test]
fn an_edit_never_answers_with_the_marks_of_the_text_before_it() {
    let notes = BTreeMap::from([(
        "agents/2026/a.md".to_owned(),
        "---\nagent: a\nrun: r\nstate: queued\nevidence: 0\n---\n".to_owned(),
    )]);
    let before = "- [/] #task Ship [[agents/2026/a]] ^fix\n";
    let after = "- [x] #task Ship [[agents/2026/a]] ^fix\n";
    let mut marks = marks_in(&notes, "2026-12-29T22:43:00-05:00", "UTC", "");
    for (text, count) in [(before, 1), (after, 0), (before, 1)] {
        let got = marks_of(&mut marks, "bob.md", text, "fix", &Row::AgendaLink);
        assert_eq!(got.len(), count, "{text}");
    }
}

#[test]
fn rows_share_one_read_of_each_agent_note() {
    let reads = RefCell::new(Vec::new());
    let notes = BTreeMap::new();
    let mut marks = TaskLinkMarks::new(
        DateTime::<Utc>::UNIX_EPOCH.with_timezone(&Tz::UTC),
        &AgentsConfig::default(),
        AgentNotes::reading_with("agents", |note: &Path| {
            reads.borrow_mut().push(note.to_path_buf());
            None
        }),
        HomeResolver::new(CaseHomes(&notes)),
    );
    let text = "- [ ] #task One [[agents/2026/a]] ^one\n\
                - [ ] #task Two [[agents/2026/a]] [[agents/x/b]] ^two\n";
    for id in ["one", "two", "one"] {
        let got = marks_of(&mut marks, "bob.md", text, id, &Row::AgendaLink);
        assert!(got.is_empty());
    }
    assert_eq!(*reads.borrow(), [Path::new("agents/2026/a.md")]);
}

/// The report rebuilds the same row every minute, and a client compares the
/// bytes to see whether anything changed.
#[test]
fn a_minute_changes_no_byte_of_a_working_run() {
    let notes = BTreeMap::from([
        (
            "bob.md".to_owned(),
            "- [/] #task Ship [[agents/2026/a]] ^fix\n".to_owned(),
        ),
        (
            "agents/2026/a.md".to_owned(),
            "---\nagent: a\nrun: r\nstate: running\nevidence: 0\n\
             state_since: 2026-12-29T22:31:00-05:00\n\
             observed_at: 2026-12-29T22:41:00-05:00\n---\n"
                .to_owned(),
        ),
    ]);
    let at = |now: &str| {
        let mut marks = marks_in(&notes, now, "America/New_York", "");
        let row = Row::AgendaLink;
        let got = marks_of(&mut marks, "bob.md", &notes["bob.md"], "fix", &row);
        serde_json::to_string(&got).unwrap()
    };
    let first = at("2026-12-29T22:43:00-05:00");
    assert!(first.contains(r#""badge":"dot""#), "{first}");
    assert_eq!(first, at("2026-12-29T22:44:10-05:00"));
}
