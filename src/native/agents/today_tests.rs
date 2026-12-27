//! The shared vectors, and the write guards of `bob agents today -w`.

use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::{
    today::{plan, Candidate, Standing, TodayInput},
    today_cli::write_for_test as write,
};
use crate::native::{
    env::TestEnvGuard,
    ob,
    snooze::{cli::set_test_clock_sequence, shell, state::TaskIdentity},
    vault_links::NoteIndex,
};

const DAY: &str = "2026/20261214.md";

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("array")
        .iter()
        .map(|item| item.as_str().expect("string").to_owned())
        .collect()
}

fn note_text(lines: &Value) -> Option<String> {
    (!lines.is_null()).then(|| format!("{}\n", strings(lines).join("\n")))
}

fn identity(route: &str, block_id: &str) -> TaskIdentity {
    TaskIdentity {
        route: PathBuf::from(route),
        block_id: block_id.to_owned(),
    }
}

fn candidate(task: &Value, input: &Value) -> Candidate {
    let (route, block_id) = (
        task["route"].as_str().expect("route"),
        task["block"].as_str().expect("block"),
    );
    let open_ids = strings(&input["open_ids"]);
    let today = input["today"].as_str().expect("today");
    let standing = task["line"].as_str().map_or(Standing::Missing, |line| {
        Standing::of(
            line.chars().nth(3).expect("checkbox"),
            line,
            block_id,
            today.parse().expect("date"),
            |id| open_ids.iter().any(|open| open == id),
        )
    });
    let target = route.trim_end_matches(".md");
    let type_name = task["type"].as_str().map(str::to_owned);
    Candidate {
        identity: identity(route, block_id),
        standing,
        link_text: format!("[[{target}#^{block_id}]]"),
        type_key: type_name.as_deref().map(str::to_ascii_lowercase),
        type_name,
    }
}

#[test]
fn shared_vectors() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/agent_today/vectors.json");
    let fixture: Value =
        serde_json::from_str(&fs::read_to_string(path).expect("fixture"))
            .expect("fixture JSON");
    let vectors = fixture["vectors"].as_array().expect("vectors");
    assert!(!vectors.is_empty());
    let mut ids = BTreeSet::new();
    for vector in vectors {
        let id = vector["id"].as_str().expect("id");
        assert!(ids.insert(id), "{id} is there twice");
        let (input, expected) = (&vector["input"], &vector["expected"]);
        let day = note_text(&input["day"]);
        let had = strings(&input["had"])
            .iter()
            .map(|key| {
                let (route, block_id) = key.split_once("#^").expect("key");
                identity(route, block_id)
            })
            .collect();
        let tasks: Vec<_> = input["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .map(|task| candidate(task, input))
            .collect();
        let planned = plan(&TodayInput {
            day_path: Path::new(DAY),
            day: day.as_deref(),
            notes: &NoteIndex::from_paths(
                strings(&input["notes"]).into_iter().map(PathBuf::from),
            ),
            exempt: &strings(&input["exempt"]),
            had: &had,
            tasks: &tasks,
        });

        let day_after = note_text(&expected["day"]).or(day);
        assert_eq!(planned.day, day_after, "{id}: day");
        let links = expected["links"].as_array().expect("links");
        assert_eq!(planned.links.len(), links.len(), "{id}: links");
        for (link, expected) in planned.links.iter().zip(links) {
            let is = |key: &str, actual: Option<&str>| {
                assert_eq!(actual, expected[key].as_str(), "{id}: {key}");
            };
            is("outcome", Some(link.outcome.as_str()));
            is("reason", link.reason);
            is("pomodoro", link.pomodoro.as_deref());
            is("snoozed_until", link.snoozed_until.as_deref());
            is("text", link.text(false).as_deref());
            is("written", link.text(true).as_deref());
            assert_eq!(
                link.created,
                expected["created"].as_bool().unwrap_or(false),
                "{id}: created"
            );
        }
    }
}

const DAY_BEFORE: &str = "# Today\n\n## Pomodoros\n\n- [ ] () — FIX\n";
const TASK: &str = "- [/] #task Water the beds #agent ^beds\n";

/// A vault with one agent task and an environment to write it in.
struct Vault {
    temp: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Vault {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("vault");
        let config = temp.path().join("bob.yml");
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(path, text).expect("write");
        };
        write(config.clone(), "timezone: UTC\n");
        write(root.join(DAY), DAY_BEFORE);
        write(root.join("garden.md"), TASK);
        write(root.join("other.md"), "Something else\n");
        let env = TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_DAY_FILE", Some(root.join(DAY).as_os_str())),
            ("BOB_NOW", Some(OsStr::new("2026-12-14 19:05"))),
            (
                "BOB_VAULT_SYNC_LOCK_FILE",
                Some(temp.path().join("vault.lock").as_os_str()),
            ),
            ("XDG_STATE_HOME", Some(temp.path().as_os_str())),
        ]);
        Self { temp, _env: env }
    }

    fn root(&self) -> PathBuf {
        self.temp.path().join("vault")
    }

    fn write(&self) -> Value {
        write(self.root(), "garden:beds").expect("write")
    }

    fn day(&self) -> String {
        fs::read_to_string(self.root().join(DAY)).expect("day")
    }

    /// Change another note just before the next install, `times` in a row.
    fn drift(&self, times: usize) {
        let other = self.root().join("other.md");
        shell::before_next_validation(move || drift(other, times));
    }
}

fn drift(path: PathBuf, times: usize) {
    fs::write(&path, format!("Changed {times}\n")).expect("drift");
    if times > 1 {
        shell::before_next_validation(move || drift(path, times - 1));
    }
}

fn assert_deferred(vault: &Vault, report: &Value, reason: &str) {
    assert_eq!(report["status"], "deferred", "{report}");
    assert_eq!(report["reason"], reason);
    let task = &report["tasks"][0];
    assert_eq!(task["outcome"], "deferred");
    assert_eq!(task["reason"], reason);
    assert_eq!(task["text"], "🍅 links in once today's note is ready");
    assert_eq!(report["plan"]["count"], 0, "nothing was added: {report}");
    assert_eq!(vault.day(), DAY_BEFORE);
    assert!(
        !super::today_receipt::path().exists(),
        "a link that was not written is not on the receipt"
    );
}

#[test]
fn one_change_under_the_write_is_planned_again() {
    let vault = Vault::new();
    vault.drift(1);
    let report = vault.write();
    assert_eq!(report["status"], "linked", "{report}");
    assert!(vault.day().contains("[[garden#^beds]]"));
}

#[test]
fn a_vault_that_keeps_changing_defers() {
    let vault = Vault::new();
    vault.drift(2);
    let report = vault.write();
    assert_deferred(&vault, &report, "note_changed");
}

#[test]
fn a_busy_vault_defers() {
    let vault = Vault::new();
    let held = ob::acquire_lock_waiting(std::time::Duration::ZERO, || {})
        .expect("lock");
    let report = vault.write();
    assert_deferred(&vault, &report, "lock_busy");
    drop(held);
    assert_eq!(vault.write()["status"], "linked");
}

#[test]
fn midnight_during_the_write_defers() {
    let vault = Vault::new();
    let at = |text: &str| text.parse().expect("time");
    set_test_clock_sequence([
        at("2026-12-14T23:59:59"),
        at("2026-12-15T00:00:01"),
    ]);
    let report = vault.write();
    assert_deferred(&vault, &report, "day_changed");
    assert_eq!(report["date"], "2026-12-14");
}

#[test]
fn a_receipt_that_cannot_be_written_only_warns() {
    let vault = Vault::new();
    let receipt = super::today_receipt::path();
    fs::create_dir_all(&receipt).expect("a folder in its place");
    let report = vault.write();
    assert_eq!(report["status"], "linked", "{report}");
    let warning = report["warnings"][0].as_str().expect("warning");
    assert!(warning.contains("today.json"), "{warning}");
    assert!(vault.day().contains("[[garden#^beds]]"));
}

#[test]
fn line_endings_stay_as_they_are() {
    let vault = Vault::new();
    let day = vault.root().join(DAY);
    fs::write(&day, DAY_BEFORE.replace('\n', "\r\n")).expect("CRLF");
    fs::write(
        vault.root().join("garden.md"),
        "- [/] #task Water the beds #agent [type:: FIX] ^beds\n",
    )
    .expect("typed");
    assert_eq!(vault.write()["tasks"][0]["pomodoro"], "FIX");
    let after = format!("{DAY_BEFORE}\t- [[garden#^beds]]\n");
    assert_eq!(vault.day(), after.replace('\n', "\r\n"));
}
