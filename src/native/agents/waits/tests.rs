//! `tests/fixtures/agent_waits/vectors.json` through the request records, and
//! what the vectors cannot say: which notes are read, and how often.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::*;
use crate::native::agents::{
    requests::{request_for_task, scan_requests, Request},
    requests_tests::Fixture,
};

const VECTORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/agent_waits/vectors.json"
));

const REASONS: [Reason; 20] = [
    Reason::TaskDone,
    Reason::AgentDone,
    Reason::AgentActive,
    Reason::AgentRequested,
    Reason::RedoPending,
    Reason::AgentUnreadable,
    Reason::NoAgent,
    Reason::AgentDropped,
    Reason::AgentLogged,
    Reason::AgentAsks,
    Reason::AgentFailed,
    Reason::AgentPartial,
    Reason::AgentDeclined,
    Reason::AgentUnknown,
    Reason::RequestRefused,
    Reason::TargetCanceled,
    Reason::TargetMissing,
    Reason::TargetAmbiguous,
    Reason::NotATask,
    Reason::Loop,
];

fn vectors() -> Value {
    serde_json::from_str(VECTORS).expect("agent wait vectors")
}

/// What the vectors expect of one task. `is_request` says that it carries the
/// tag, so that a chip and a tooltip are drawn at all.
fn shown(request: &Request, is_request: bool) -> Value {
    let waits = request.waits_for.as_deref().unwrap_or_default();
    let chip = chip(waits).filter(|_| is_request);
    let sentence =
        launch_sentence(&request.machine, request.lane == "blocked", waits)
            .filter(|_| is_request);
    json!({
        "waits_for": request.waits_for,
        "chip": chip
            .map(|chip| json!({"text": chip.text, "amber": chip.is_amber})),
        "sentence": sentence,
    })
}

#[test]
fn vectors_give_the_exact_verdicts_and_words() {
    let fixture = vectors();
    let config = fixture["defaults"]["config"].as_str().unwrap();
    let mut wrong = Vec::new();
    for vector in fixture["vectors"].as_array().unwrap() {
        let vault = Fixture::with_config(Some(config));
        for step in vector["steps"].as_array().unwrap() {
            let at = format!("{} {}", vector["id"], step["name"]);
            if let Some(config) = step["config"].as_str() {
                vault.configure(config);
            }
            for (path, contents) in step["notes"].as_object().unwrap() {
                match contents.as_str() {
                    Some(contents) => vault.write(path, contents),
                    None => fs::remove_file(vault.root().join(path)).unwrap(),
                }
            }
            wrong.extend(check(&at, step, &vault.root()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Every task that the step says something else about.
fn check(at: &str, step: &Value, root: &Path) -> Vec<String> {
    let rule = match WaitRule::load() {
        Ok(rule) => rule,
        Err(error) => {
            assert_eq!(error.code, step["error"], "{at}: {}", error.message);
            assert_eq!(error.exit_code, 2, "{at}");
            let named = step["names"].as_str().unwrap();
            assert!(error.message.contains(named), "{at}: {}", error.message);
            return Vec::new();
        }
    };
    assert_eq!(step["error"], Value::Null, "{at}: the setting was taken");
    let scan = scan_requests(root, "agents", &rule).unwrap();
    let mut wrong = Vec::new();
    for (locator, expected) in step["waits"].as_object().unwrap() {
        let (request, _) =
            request_for_task(root, "agents", &rule, locator).unwrap();
        let listed = scan
            .requests
            .iter()
            .find(|request| request.locator == *locator);
        if let Some(listed) = listed {
            assert_eq!(listed, &request, "{at}: {locator}");
        }
        let actual = shown(&request, listed.is_some());
        if actual != *expected {
            wrong
                .push(format!("{at}: {locator}\n is {actual}\nnot {expected}"));
        }
    }
    wrong
}

/// The table is the twin's too, and no reason goes without an example.
#[test]
fn every_reason_has_its_state_its_words_and_a_vector() {
    let fixture = vectors();
    let table: Vec<Value> = REASONS
        .iter()
        .map(|reason| {
            json!({
                "reason": reason,
                "state": reason.state(),
                "words": reason.words(),
                "starts": reason.starts(),
            })
        })
        .collect();
    assert_eq!(fixture["reasons"], json!(table));

    let mut seen = BTreeSet::new();
    for vector in fixture["vectors"].as_array().unwrap() {
        for step in vector["steps"].as_array().unwrap() {
            for task in step["waits"].as_object().into_iter().flatten() {
                let waits = task.1["waits_for"].as_array();
                seen.extend(
                    waits
                        .into_iter()
                        .flatten()
                        .map(|wait| wait["reason"].to_string()),
                );
            }
        }
    }
    let all: BTreeSet<String> = REASONS
        .iter()
        .map(|reason| json!(reason).to_string())
        .collect();
    assert_eq!(seen, all);
}

#[test]
fn an_agent_at_work_says_for_how_long() {
    let now = DateTime::parse_from_rfc3339("2026-11-02T14:30:00Z")
        .unwrap()
        .to_utc();
    let words = |state, since: Option<&str>| {
        let since = since.map(str::to_owned);
        Working { state, since }.words(now)
    };
    for (since, expected) in [
        ("2026-11-02T14:18:00Z", "running 12m"),
        ("2026-11-02T09:29:30-05:00", "running 0m"),
        ("2026-11-02T12:30:00Z", "running 2h"),
        ("2026-11-02T13:25:00Z", "running 1h 5m"),
        // Another machine's clock may be ahead.
        ("2026-11-02T14:31:00Z", "running"),
        ("yesterday", "running"),
    ] {
        assert_eq!(words(AgentState::Running, Some(since)), expected);
    }
    assert_eq!(words(AgentState::Running, None), "running");
    let claimed = words(AgentState::Claimed, Some("2026-11-02T14:18:00Z"));
    assert_eq!(claimed, "queued");
}

/// The vault's own settings can say that a checkbox is no task.
#[test]
fn a_checkbox_that_is_no_task_is_not_a_task() {
    let vault = Fixture::with_config(Some(
        "relations: {agent_wait_labels: [starts after]}\n",
    ));
    vault.write(
        ".obsidian/plugins/obsidian-tasks-plugin/data.json",
        r##"{
          "globalFilter": "#task",
          "taskFormat": "dataview",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Todo","nextStatusSymbol":"x","availableAsCommand":true,"type":"TODO"},
              {"symbol":"x","name":"Done","nextStatusSymbol":" ","availableAsCommand":true,"type":"DONE"}
            ],
            "customStatuses": [
              {"symbol":"~","name":"Reference","nextStatusSymbol":" ","availableAsCommand":false,"type":"NON_TASK"}
            ]
          }
        }"##,
    );
    vault.write(
        "work.md",
        "- [~] #task A reference ^ref\n- [ ] #task Write it #agent ^b\n\
         \t- 🪢 **LINKS:** starts after [[#^ref]]\n",
    );
    let rule = WaitRule::load().unwrap();
    let (request, _) =
        request_for_task(&vault.root(), "agents", &rule, "work:b").unwrap();
    let waits = request.waits_for.unwrap();
    assert_eq!(waits[0].reason, Reason::NotATask);
    assert_eq!(waits[0].locator.as_deref(), Some("work.md#^ref"));
}

/// Notes in memory, with every path that was read, in order.
#[derive(Default)]
struct Shelf {
    notes: BTreeMap<PathBuf, String>,
    read: RefCell<Vec<PathBuf>>,
}

impl Shelf {
    fn new(notes: &[(&str, &str)]) -> Self {
        Self {
            notes: notes
                .iter()
                .map(|(path, text)| (PathBuf::from(path), text.to_string()))
                .collect(),
            read: RefCell::default(),
        }
    }

    fn take(&self, note: &Path) -> Option<String> {
        self.read.borrow_mut().push(note.to_path_buf());
        self.notes.get(note).cloned()
    }
}

impl NoteSource for &Shelf {
    fn resolve(&mut self, from: &Path, name: &str) -> LinkResolution {
        let path = match name {
            "" => from.to_path_buf(),
            name => PathBuf::from(format!("{name}.md")),
        };
        if self.notes.contains_key(&path) {
            LinkResolution::Found(path)
        } else {
            LinkResolution::Missing
        }
    }

    fn read(&mut self, note: &Path) -> Option<String> {
        self.take(note)
    }
}

fn starts_after() -> WaitRule {
    WaitRule {
        labels: vec![("starts after".to_owned(), "starts after".to_owned())],
        ..WaitRule::default()
    }
}

const DOCS: &str = "- [ ] #task Write the docs #agent ^docs\n\
    \t- 🪢 **LINKS:** starts after [[sase#^fix]] • starts after [[sase#^lex]]\n\
    - [ ] #task Write the post #agent ^post\n\
    \t- 🪢 **LINKS:** starts after [[sase#^fix]]\n";
const SASE: &str = "- [/] #task Fix [[agents/2026/k1|🤖 k1]] ^fix\n\
    - [/] #task Lex [[agents/2026/k1|🤖 k1]] ^lex\n\
    \t- 🪢 **LINKS:** starts after [[work#^docs]]\n";
const RUNNING: &str =
    "---\nagent: k1\nrun: run-k1\nstate: running\nevidence: 0\n---\n";

#[test]
fn each_note_is_read_at_most_once() {
    let shelf = Shelf::new(&[
        ("work.md", DOCS),
        ("sase.md", SASE),
        ("agents/2026/k1.md", RUNNING),
    ]);
    let rule = starts_after();
    let settings = note_tasks::read_settings(Path::new("/nonexistent"));
    let agents = AgentNotes::reading_with("agents", |note| shelf.take(note));
    let mut waits = Waits::new(&rule, &settings, "agents", agents);
    let mut reasons = |line| {
        waits
            .waits_for(&mut &shelf, Path::new("work.md"), DOCS, line)
            .iter()
            .map(|wait| wait.reason)
            .collect::<Vec<_>>()
    };
    assert_eq!(reasons(0), [Reason::AgentActive, Reason::Loop]);
    assert_eq!(reasons(2), [Reason::AgentActive]);
    assert_eq!(
        *shelf.read.borrow(),
        [Path::new("sase.md"), Path::new("agents/2026/k1.md")],
        "the caller's own note is never read"
    );
}

#[test]
fn an_empty_rule_reads_nothing() {
    let shelf = Shelf::new(&[("sase.md", SASE)]);
    let rule = WaitRule::default();
    let settings = note_tasks::read_settings(Path::new("/nonexistent"));
    let agents = AgentNotes::reading_with("agents", |note| shelf.take(note));
    let mut waits = Waits::new(&rule, &settings, "agents", agents);
    let found = waits.waits_for(&mut &shelf, Path::new("work.md"), DOCS, 0);
    assert_eq!(found, []);
    assert!(shelf.read.borrow().is_empty());
}

/// A link may lead to the caller's note before the caller does, and the
/// caller may have read it a moment later.
#[test]
fn the_callers_text_wins_over_an_older_one() {
    let shelf = Shelf::new(&[("work.md", DOCS), ("sase.md", SASE)]);
    let rule = starts_after();
    let settings = note_tasks::read_settings(Path::new("/nonexistent"));
    let agents = AgentNotes::reading_with("agents", |note| shelf.take(note));
    let mut waits = Waits::new(&rule, &settings, "agents", agents);
    let lex = waits.waits_for(&mut &shelf, Path::new("sase.md"), SASE, 1);
    assert_eq!(lex.len(), 1);
    let newer = format!("A new first line\n{DOCS}");
    let docs = waits.waits_for(&mut &shelf, Path::new("work.md"), &newer, 1);
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0].locator.as_deref(), Some("sase.md#^fix"));
}
