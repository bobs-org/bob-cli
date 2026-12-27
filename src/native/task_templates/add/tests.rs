//! What `add` does when a note changes, or a write fails, halfway.

use std::{ffi::OsStr, fs, path::PathBuf};

use super::*;
use crate::native::{
    capture::{test_edit_before_commit, test_fail_rename_at},
    env::TestEnvGuard,
    task_templates::TaskState,
};

const TODAY: &str = "2026-12-28";

const WEEK: &str = "\
Summarize {last-week.sunday} @gtd_daily^day-{last-week.sunday}

Write the {last-week} review @health^week-{last-week} \
&^day-{last-week.sunday}
";

const DAY_TASK: &str = "- [ ] #task By hand ^day-2026-12-27\n";

struct Fixture {
    temp: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("scratch vault");
        let config = temp.path().join("bob.yml");
        fs::write(&config, "gaps:\n  track_empty: false\n").expect("config");
        let env = TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_NOW", Some(OsStr::new("2026-12-28 09:00:00"))),
            ("BOB_DAY_FILE", None),
            ("HOSTNAME", Some(OsStr::new("apollo"))),
            (
                "XDG_STATE_HOME",
                Some(temp.path().join("state").as_os_str()),
            ),
        ]);
        let fixture = Self { temp, _env: env };
        fixture.put(
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            r##"{"globalFilter":"#task","statusSettings":{"coreStatuses":[{"symbol":" ","name":"Todo","type":"TODO"},{"symbol":"x","name":"Done","type":"DONE"}],"customStatuses":[{"symbol":"?","name":"Blocked","type":"ON_HOLD","nextStatusSymbol":" ","availableAsCommand":true}]}}"##,
        );
        fixture.put("gtd_daily.md", "## Tasks\n");
        fixture.put("health.md", "## Tasks\n");
        fixture
    }

    fn vault(&self) -> PathBuf {
        self.temp.path().join("vault")
    }

    fn put(&self, note: &str, text: &str) {
        let path = self.vault().join(note);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.vault().join(note)).unwrap()
    }

    /// Another program that adds `line` to `gtd_daily.md`.
    fn edit(&self, line: &'static str) -> Box<dyn FnOnce()> {
        let path = self.vault().join("gtd_daily.md");
        Box::new(move || {
            let text = fs::read_to_string(&path).unwrap();
            fs::write(&path, text + line).unwrap();
        })
    }

    fn add(&self) -> Result<Addition, Failure> {
        let template = TaskTemplate {
            id: "week".into(),
            name: "Week".into(),
            key: None,
            draft: WEEK.into(),
        };
        let today = TODAY.parse().unwrap();
        add(&self.vault(), today, &template, None, false)
    }

    /// How many tasks of the vault have each of the two IDs.
    fn counts(&self) -> [usize; 2] {
        let notes = self.read("gtd_daily.md") + &self.read("health.md");
        ["day-2026-12-27", "week-2026-W52"].map(|id| {
            let end = format!(" ^{id}");
            notes.lines().filter(|line| line.ends_with(&end)).count()
        })
    }
}

fn states(addition: &Addition) -> Vec<TaskState> {
    addition.plan.tasks.iter().map(|task| task.state).collect()
}

#[test]
fn a_note_edited_during_the_write_is_planned_again() {
    let fixture = Fixture::new();
    let edit = "- [ ] #task Buy milk\n";
    test_edit_before_commit(vec![fixture.edit(edit)]);

    let addition = fixture.add().expect("the second plan lands");

    assert_eq!(states(&addition), [TaskState::Missing; 2]);
    assert_eq!(fixture.counts(), [1, 1]);
    assert!(
        fixture.read("gtd_daily.md").contains(edit),
        "the edit stays"
    );
}

#[test]
fn a_task_that_someone_adds_during_the_write_is_kept_alone() {
    let fixture = Fixture::new();
    test_edit_before_commit(vec![fixture.edit(DAY_TASK)]);

    let addition = fixture.add().expect("the second plan lands");

    assert_eq!(states(&addition), [TaskState::Open, TaskState::Missing]);
    assert_eq!(fixture.counts(), [1, 1]);
    assert_eq!(
        addition.open().unwrap().block_id,
        "week-2026-W52",
        "the last task exists by now"
    );
}

#[test]
fn a_note_that_keeps_changing_fails_and_keeps_its_edits() {
    let fixture = Fixture::new();
    let edits = [fixture.edit("- one\n"), fixture.edit("- two\n")];
    test_edit_before_commit(edits.into());

    let failure = fixture.add().expect_err("two edits in a row");

    assert_eq!(failure.code, "note_changed");
    assert_eq!(fixture.read("gtd_daily.md"), "## Tasks\n- one\n- two\n");
    assert_eq!(fixture.read("health.md"), "## Tasks\n");
}

#[test]
fn a_write_that_fails_halfway_leaves_every_note_as_it_was() {
    for note in ["gtd_daily.md", "health.md"] {
        let fixture = Fixture::new();
        test_fail_rename_at(Some(&fixture.vault().join(note)));
        let failure = fixture.add().expect_err("the write fails");
        test_fail_rename_at(None);

        assert_eq!(failure.code, "capture_failed", "{}", failure.message);
        let texts = [fixture.read("gtd_daily.md"), fixture.read("health.md")];
        assert_eq!(texts, ["## Tasks\n"; 2], "{note}");
        fixture.add().expect("the next press works");
        assert_eq!(fixture.counts(), [1, 1]);
    }
}
