use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use chrono::{NaiveDate, NaiveDateTime};
use serde::Deserialize;

use super::*;

const VECTORS: &str =
    include_str!("../../../../tests/fixtures/took/eligibility.json");

#[derive(Debug, Deserialize)]
struct Vectors {
    cases: Vec<Vector>,
}

#[derive(Debug, Deserialize)]
struct Vector {
    name: String,
    today: String,
    now: String,
    task_path: String,
    identity: IdentityVector,
    day_path: Option<String>,
    mode: String,
    notes: BTreeMap<String, String>,
    #[serde(default)]
    settings: SettingsVector,
    #[serde(default)]
    plan: PlanVector,
    #[serde(default)]
    catalog: Vec<[String; 2]>,
    #[serde(default)]
    staged_only: Vec<String>,
    #[serde(default)]
    rust_only: bool,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
struct IdentityVector {
    path: String,
    block_id: String,
}

#[derive(Debug, Default, Deserialize)]
struct SettingsVector {
    #[serde(default)]
    status_types: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
struct PlanVector {
    reading_theme: Option<String>,
    default_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Expected {
    reason: Option<String>,
    source_line: Option<usize>,
    name: Option<String>,
    sibling_link_count: Option<usize>,
    placeholder_ordinal: Option<usize>,
    bullet_range: Option<[usize; 2]>,
    effective_type: Option<String>,
    clock: Option<ClockExpected>,
    ledger_line: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct ClockExpected {
    off_clock: bool,
    source: String,
    conflict: bool,
}

#[test]
fn eligibility_vectors_match_the_rust_resolver() {
    let vectors: Vectors =
        serde_json::from_str(VECTORS).expect("parse Took eligibility vectors");
    assert!(!vectors.cases.is_empty());

    for vector in vectors.cases {
        run_vector(vector);
    }
}

fn run_vector(vector: Vector) {
    let _rust_only = vector.rust_only;
    let root = TestVault::new();
    let staged_only = vector
        .staged_only
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let mut staged = BTreeMap::new();
    for (relative, contents) in &vector.notes {
        let absolute = root.path.join(relative);
        staged.insert(absolute.clone(), Some(contents.clone()));
        if !staged_only.contains(relative.as_str()) {
            fs::create_dir_all(
                absolute.parent().expect("vault note has a parent"),
            )
            .expect("create note directory");
            fs::write(&absolute, contents).expect("write note fixture");
        }
    }
    let vault = super::super::pomodoro_close::SnapshotCloseVault::from_staged(
        root.path.clone(),
        staged,
    );
    let task_contents = vector
        .notes
        .get(&vector.task_path)
        .unwrap_or_else(|| panic!("{}: task note is missing", vector.name));
    let day = vector.day_path.as_ref().map(|path| TookDay {
        path: Path::new(path),
        contents: vector
            .notes
            .get(path)
            .unwrap_or_else(|| panic!("{}: day note is missing", vector.name)),
    });
    let mut settings = task_status_hooks::parse_tasks_settings(
        Path::new(".obsidian/tasks.json"),
        None,
    );
    for (symbol, status_type) in vector.settings.status_types {
        let mut chars = symbol.chars();
        let symbol = chars.next().expect("status symbol is not empty");
        assert!(chars.next().is_none(), "status symbol is one character");
        let parsed = match status_type.as_str() {
            "done" => note_tasks::TaskStatusType::Done,
            "in_progress" => note_tasks::TaskStatusType::InProgress,
            "on_hold" => note_tasks::TaskStatusType::OnHold,
            "cancelled" => note_tasks::TaskStatusType::Cancelled,
            "non_task" => note_tasks::TaskStatusType::NonTask,
            "empty" => note_tasks::TaskStatusType::Empty,
            "todo" => note_tasks::TaskStatusType::Todo,
            other => panic!("{}: unknown status type {other}", vector.name),
        };
        settings.status_types.insert(symbol, parsed);
        if parsed == note_tasks::TaskStatusType::Done {
            settings.done_statuses.insert(symbol);
        }
    }
    let mut plan = PlanConfig::default();
    plan.reading_theme = vector.plan.reading_theme;
    plan.default_type = vector.plan.default_type;
    let configured = vector
        .catalog
        .iter()
        .map(|[key, name]| (key.clone(), name.clone()))
        .collect::<Vec<_>>();
    let catalog =
        Catalog::for_suggest(&[], &configured, &[], BTreeMap::new(), &[], &[]);
    let mode = match vector.mode.as_str() {
        "open_close" => TookMode::OpenClose,
        "already_done_today" => TookMode::AlreadyDoneToday,
        other => panic!("{}: unknown mode {other}", vector.name),
    };
    let today = NaiveDate::parse_from_str(&vector.today, "%Y-%m-%d")
        .expect("parse pinned date");
    let now = NaiveDateTime::parse_from_str(&vector.now, "%Y-%m-%dT%H:%M")
        .expect("parse pinned time");
    let result = check_eligibility(
        &vault,
        Path::new(&vector.task_path),
        TookEligibilityInput {
            identity: TookIdentity {
                path: PathBuf::from(&vector.identity.path),
                block_id: vector.identity.block_id.clone(),
            },
            task_contents,
            day,
            settings: &settings,
            plan: &plan,
            catalog: &catalog,
            today,
            now,
            mode,
        },
    );

    match (result, vector.expected.reason.as_deref()) {
        (Err(actual), Some(expected)) => assert_eq!(
            actual.as_str(),
            expected,
            "{}: refusal reason",
            vector.name
        ),
        (Err(actual), None) => {
            panic!("{}: unexpected refusal {}", vector.name, actual.as_str())
        }
        (Ok(_), Some(expected)) => {
            panic!("{}: expected refusal {expected}", vector.name)
        }
        (Ok(actual), None) => {
            assert_eq!(
                actual.identity.path,
                PathBuf::from(&vector.identity.path),
                "{}: identity path",
                vector.name
            );
            assert_eq!(
                actual.identity.block_id, vector.identity.block_id,
                "{}: identity block ID",
                vector.name
            );
            assert_eq!(
                actual.source_line,
                vector.expected.source_line.unwrap(),
                "{}: source line",
                vector.name
            );
            assert_eq!(
                actual.name, vector.expected.name,
                "{}: placeholder name",
                vector.name
            );
            assert_eq!(
                actual.sibling_link_count,
                vector.expected.sibling_link_count.unwrap(),
                "{}: sibling link count",
                vector.name
            );
            if let Some(expected) = vector.expected.placeholder_ordinal {
                assert_eq!(
                    actual.placeholder_ordinal, expected,
                    "{}: original placeholder ordinal",
                    vector.name
                );
            }
            assert_eq!(
                actual.bullet_range.start,
                vector.expected.bullet_range.unwrap()[0],
                "{}: bullet start",
                vector.name
            );
            assert_eq!(
                actual.bullet_range.end,
                vector.expected.bullet_range.unwrap()[1],
                "{}: bullet end",
                vector.name
            );
            assert_eq!(
                actual.effective_type, vector.expected.effective_type,
                "{}: effective type",
                vector.name
            );
            assert_eq!(
                actual.ledger_line,
                vector.expected.ledger_line.unwrap(),
                "{}: ledger line",
                vector.name
            );
            let expected_clock =
                vector.expected.clock.expect("success expects clock facts");
            assert_eq!(
                actual.clock.off_clock, expected_clock.off_clock,
                "{}: clock",
                vector.name
            );
            assert_eq!(
                clock_source(actual.clock.source),
                expected_clock.source,
                "{}: clock source",
                vector.name
            );
            assert_eq!(
                actual.clock.conflict, expected_clock.conflict,
                "{}: clock conflict",
                vector.name
            );
        }
    }
}

fn clock_source(source: pomodoro_homes::ClockSource) -> &'static str {
    match source {
        pomodoro_homes::ClockSource::OnTag => "on_tag",
        pomodoro_homes::ClockSource::OffTag => "off_tag",
        pomodoro_homes::ClockSource::Note => "note",
        pomodoro_homes::ClockSource::InvalidNote => "invalid_note",
        pomodoro_homes::ClockSource::Default => "default",
    }
}

struct TestVault {
    path: PathBuf,
}

impl TestVault {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let suffix = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bob-cli-took-eligibility-{}-{suffix}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temporary vault");
        Self { path }
    }
}

impl Drop for TestVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
