//! Edits that land while an answer is being written. The CLI rules are
//! covered end to end in `tests/cli/questions.rs`.

use std::{cell::Cell, fs, path::Path};

use super::*;
use crate::native::env::TestEnvGuard;

const NOTE: &str = "\
---
type: \"[[area]]\"
---
- [/] #task How do I pair it? [type:: QUESTION] ^pair
\t- A note.
";

struct Fixture {
    temp: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp vault");
        let config = temp.path().join("config.yml");
        fs::write(&config, "questions:\n  type: QUESTION\n  album: question\n")
            .expect("write config");
        let env =
            TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
        let fixture = Self { temp, _env: env };
        fs::create_dir(fixture.root()).expect("vault");
        fixture.write(NOTE);
        fixture
    }

    fn root(&self) -> std::path::PathBuf {
        self.temp.path().join("vault")
    }

    fn write(&self, contents: &str) {
        fs::write(self.root().join("dev.md"), contents).expect("write note");
    }

    fn read(&self) -> String {
        fs::read_to_string(self.root().join("dev.md")).expect("read note")
    }

    fn answer(
        &self,
        text: &str,
        replace: Option<&str>,
        before_write: impl FnMut(),
    ) -> Result<AnswerAction, AgentsError> {
        let vault = QuestionVault::open(self.root()).expect("open vault");
        let mut questions = QuestionLookup::load(&self.root())
            .expect("config")
            .expect("questions are on");
        write_answer(
            &vault,
            &mut questions,
            &AnswerInput {
                locator: "dev:pair".to_owned(),
                text: text.to_owned(),
                details: Vec::new(),
                replace: replace.map(str::to_owned),
            },
            Author {
                minute: "2026-12-22 19:30",
                signer: Some("athena.k3"),
            },
            before_write,
        )
    }
}

#[test]
fn an_edit_during_the_write_is_kept() {
    let fixture = Fixture::new();
    let edits = Cell::new(0);
    let action = fixture
        .answer("Run it.", None, || {
            if edits.replace(edits.get() + 1) == 0 {
                fixture.write(&NOTE.replace("A note.", "An edited note."));
            }
        })
        .expect("answer");
    assert_eq!(action, AnswerAction::Answered);
    assert_eq!(edits.get(), 2);
    assert_eq!(
        fixture.read(),
        NOTE.replace("A note.", "An edited note.").replace(
            "^pair\n",
            "^pair\n\t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Run it.\n"
        )
    );
}

#[test]
fn an_answer_that_arrives_during_the_write_wins() {
    let fixture = Fixture::new();
    let theirs =
        NOTE.replace("^pair\n", "^pair\n\t- 🅰️ **ANSWER:** By hand.\n");
    let error = fixture
        .answer("Run it.", None, || fixture.write(&theirs))
        .expect_err("the hand-written answer stays");
    assert_eq!(error.code, "answer_unsigned");
    assert_eq!(fixture.read(), theirs);
}

#[test]
fn a_replaced_answer_edited_during_the_write_is_stale() {
    let fixture = Fixture::new();
    fixture.answer("First.", None, || {}).expect("answer");
    let held = fixture.read();
    let lines: Vec<&str> = held.lines().collect();
    let scan = crate::native::note_tasks::scan(
        &held,
        &crate::native::note_tasks::read_settings(Path::new("/no-vault")),
    );
    let TaskAnswer::One(read) = read_answer(&lines, &scan, 3) else {
        panic!("one answer");
    };
    // Bryan fixes the text and leaves the agent's name on it.
    let edited = held.replace("First.", "First, by hand.");
    let error = fixture
        .answer("Second.", Some(&read.digest), || fixture.write(&edited))
        .expect_err("the edit is newer than the digest");
    assert_eq!((error.code, error.exit_code), ("digest_mismatch", 3));
    assert_eq!(fixture.read(), edited);
}

#[test]
fn a_note_that_never_settles_is_left_alone() {
    let fixture = Fixture::new();
    let edits = Cell::new(0);
    let error = fixture
        .answer("Run it.", None, || {
            edits.set(edits.get() + 1);
            fixture.write(&format!("{NOTE}- line {}\n", edits.get()));
        })
        .expect_err("gives up");
    assert_eq!((error.code, error.exit_code), ("stale_note", 1));
    assert_eq!(edits.get(), MAX_ATTEMPTS);
    assert!(!fixture.read().contains("ANSWER"));
}
