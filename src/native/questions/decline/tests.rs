//! Edits that land while a record is being declined. The CLI rules are
//! covered end to end in `tests/cli/question_declining.rs`.

use std::{cell::Cell, fs};

use super::{super::lookup::QuestionState, *};
use crate::native::env::TestEnvGuard;

const NOTE: &str = "\
---
type: \"[[area]]\"
---
- [/] #task How do I pair it? [type:: QUESTION] ^pair
\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run it.
";

/// Decline in a vault whose only note is `NOTE`. `edit` gets the number of
/// the attempt and returns the note as somebody saves it then.
fn decline(
    expect: Option<String>,
    edit: impl Fn(usize) -> Option<String>,
) -> (Result<Declined, AgentsError>, String) {
    let temp = tempfile::tempdir().expect("temp vault");
    let config = temp.path().join("config.yml");
    fs::write(&config, "questions:\n  type: QUESTION\n  album: question\n")
        .expect("write config");
    let _env =
        TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
    let root = temp.path().join("vault");
    fs::create_dir(&root).expect("vault");
    let note = root.join("dev.md");
    fs::write(&note, NOTE).expect("write note");
    let vault = QuestionVault::open(root.clone()).expect("open vault");
    let mut questions = QuestionLookup::load(&root)
        .expect("config")
        .expect("questions are on");
    let input = FileInput {
        locator: "dev:pair".to_owned(),
        expect,
        ..FileInput::default()
    };
    let runs = Cell::new(0);
    let done = decline_record(
        &vault,
        &mut questions,
        &input,
        "2026-12-22T19:30:00".parse().expect("time"),
        || {
            runs.set(runs.get() + 1);
            if let Some(text) = edit(runs.get()) {
                fs::write(&note, text).expect("write note");
            }
        },
    );
    (done, fs::read_to_string(&note).expect("read note"))
}

#[test]
fn an_edit_during_the_write_is_kept() {
    let edited = format!("{NOTE}- A new line.\n");
    let (done, note) = decline(None, |run| (run == 1).then(|| edited.clone()));
    let done = done.expect("declined");
    assert_eq!(done.question.state, QuestionState::Declined);
    assert!(done.note_edit.is_some());
    assert_eq!(note, edited.replace("Run it.", "Run it. · ❓ no record"));
}

#[test]
fn an_answer_that_changes_during_the_write_is_stale() {
    let settings =
        crate::native::note_tasks::read_settings(std::path::Path::new("/none"));
    let scan = crate::native::note_tasks::scan(NOTE, &settings);
    let lines: Vec<&str> = NOTE.lines().collect();
    let crate::native::task_answer::content::TaskAnswer::One(read) =
        crate::native::task_answer::content::read_answer(&lines, &scan, 3)
    else {
        panic!("one answer");
    };
    let edited = NOTE.replace("Run it.", "Run it twice.");
    let (done, note) = decline(Some(read.digest), |_| Some(edited.clone()));
    let error = done.expect_err("the answer is another one");
    assert_eq!((error.code, error.exit_code), ("digest_mismatch", 3));
    assert_eq!(note, edited);
}

#[test]
fn a_note_that_never_settles_is_left_alone() {
    let (done, note) = decline(None, |run| Some(format!("{NOTE}- {run}\n")));
    let error = done.expect_err("gives up");
    assert_eq!((error.code, error.exit_code), ("stale_note", 1));
    assert_eq!(note, format!("{NOTE}- {MAX_ATTEMPTS}\n"));
}
