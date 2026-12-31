//! What counts as a new close, and a record written in the same run. The
//! commands are covered end to end in `tests/cli/question_closing.rs`.

use std::{ffi::OsStr, fs};

use super::*;
use crate::native::env::TestEnvGuard;

const OPEN: &str = "- [/] #task Pair it? [type:: QUESTION] ^pair\n";
const DONE: &str = "- [x] #task Pair it? [type:: QUESTION] ^pair\n";
const RECORD: &str =
    "---\ntype:\n  - \"[[record]]\"\n  - \"[[question]]\"\n---\n# Pair\n";

/// The titles of the questions that `changes` finish without filing them.
fn unfiled(changes: &[(&str, &str, &str)]) -> Vec<String> {
    let temp = tempfile::tempdir().expect("temp vault");
    let config = temp.path().join("config.yml");
    fs::write(&config, "questions:\n  type: QUESTION\n  album: question\n")
        .expect("write config");
    let _env = TestEnvGuard::set(&[(
        "BOB_CONFIG_FILE",
        Some(OsStr::new(config.as_os_str())),
    )]);
    let root = temp.path().join("vault");
    fs::create_dir(&root).expect("vault");
    for (note, before, _) in changes {
        if !before.is_empty() {
            fs::write(root.join(note), before).expect("write note");
        }
    }
    let changes: Vec<NoteChange<'_>> = changes
        .iter()
        .map(|(note, before, after)| NoteChange {
            relative: Path::new(note),
            before,
            after,
        })
        .collect();
    let now = "2026-12-22T19:30:00".parse().expect("time");
    unfiled_closes(&root, &changes, now, same_note_origins)
        .expect("check")
        .map(|closes| closes.questions)
        .unwrap_or_default()
        .into_iter()
        .map(|unfiled| unfiled.question.title)
        .collect()
}

#[test]
fn a_question_that_turns_done_needs_a_filed_answer() {
    assert_eq!(unfiled(&[("dev.md", OPEN, DONE)]), ["Pair it?"]);
    let answered = format!("{DONE}\t- 🅰️ **ANSWER:** Yes.\n");
    assert_eq!(unfiled(&[("dev.md", OPEN, &answered)]), ["Pair it?"]);
}

#[test]
fn a_declined_question_may_turn_done() {
    for body in ["Yes. · ❓ no record", "*2026-12-22 19:30* · ❓ no record"]
    {
        let declined = format!("{DONE}\t- 🅰️ **ANSWER:** {body}\n");
        assert!(unfiled(&[("dev.md", OPEN, &declined)]).is_empty(), "{body}");
    }
}

#[test]
fn a_record_written_in_the_same_run_counts_as_filed() {
    let filed = format!(
        "{DONE}\t- 🅰️ **ANSWER:** Yes. · [[question/pair|❓ record]]\n"
    );
    let note = ("dev.md", OPEN, filed.as_str());
    assert_eq!(unfiled(&[note]), ["Pair it?"]);
    assert_eq!(
        unfiled(&[note, ("question/pair.md", "", RECORD)]),
        Vec::<String>::new()
    );
    // A note in the album that is not a record is not enough.
    assert_eq!(
        unfiled(&[note, ("question/pair.md", "", "# Pair\n")]),
        ["Pair it?"]
    );
}

#[test]
fn only_a_new_close_counts() {
    let none = Vec::<String>::new();
    // It was Done before, wherever it is now and whatever else changed.
    let edited = DONE.replace("Pair it?", "Pair them?");
    assert_eq!(unfiled(&[("dev.md", DONE, &edited)]), none);
    assert_eq!(unfiled(&[("dev.md", DONE, ""), ("a.md", "", DONE)]), none);
    // Not Done, not a question, or not a task at all.
    let cancelled = DONE.replace("[x]", "[-]");
    assert_eq!(unfiled(&[("dev.md", OPEN, &cancelled)]), none);
    let (build, built) = (
        OPEN.replace("QUESTION", "BUILD"),
        DONE.replace("QUESTION", "BUILD"),
    );
    assert_eq!(unfiled(&[("dev.md", &build, &built)]), none);
    let code = format!("{OPEN}\n```\n{DONE}```\n");
    assert_eq!(unfiled(&[("dev.md", OPEN, &code)]), none);
}
