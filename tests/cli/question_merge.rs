//! Merging an answered task into a question. The question adopts the answer
//! when it has none, at every place a merge can start. The contract is
//! `docs/task-merge.md` §1.

use crate::{
    question_closing::{bob_with, captured, CONFIG},
    questions::{Bob, AGENT, QUESTIONS},
    support::*,
};

const ANSWER: &str = "🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — ";

/// `old` holds an answer with a detail, and a note.
const SRC: &str = "\
---
type: \"[[area]]\"
---
## Tasks

- [ ] #task Old idea [created:: 2026-12-01] ^old
\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair`.
\t\t- Pairing is per device.
\t- Seen on the phone.
";

/// Every place a merge starts, folding `src:old` into `dev:{id}`.
const PLACES: [&str; 3] = ["task merge", "transfer", "label"];

fn merge(bob: &Bob, place: &str, id: &str) {
    let args: Vec<String> = match place {
        "task merge" => {
            ["task", "merge", "-o", "-f", "json", "-i", "INTO", "src:old"]
                .map(|arg| arg.replace("INTO", &format!("dev:{id}")))
                .to_vec()
        }
        "transfer" => vec!["capture".into(), format!("@src+old > @dev+{id}")],
        _ => vec![
            "capture".into(),
            format!("@src+old ~dev:{id}|\"merged into\""),
        ],
    };
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    assert_success(&bob.run_as(None, &args));
    let src = bob.read("src.md");
    assert!(src.contains("- [-] #task Old idea"), "{place}: {src}");
    assert!(src.contains(ANSWER), "the source keeps its answer: {src}");
}

fn vault(name: &str, questions: &str) -> Bob {
    let relations = "relations:\n  merge_labels:\n    - merged into\n";
    let config = CONFIG.replace("relations:\n", relations);
    let bob = bob_with(
        &format!("merge-{}", name.replace(' ', "-")),
        &format!("{questions}{AGENT}{config}"),
    );
    bob.write("src.md", SRC);
    bob
}

/// The lines below the task `^id` in `note`, up to the next task.
fn block(bob: &Bob, note: &str, id: &str) -> Vec<String> {
    let text = bob.read(note);
    text.lines()
        .skip_while(|line| !line.ends_with(&format!("^{id}")))
        .skip(1)
        .take_while(|line| line.starts_with(['\t', ' ']))
        .map(str::to_string)
        .collect()
}

/// The answer is the task's own: directly below it, with its detail.
fn assert_adopted(rows: &[String], place: &str) {
    let own = rows
        .iter()
        .position(|row| *row == format!("\t- {ANSWER}Run `bob pair`."));
    let own = own.unwrap_or_else(|| panic!("{place}: {rows:#?}"));
    assert_eq!(rows[own + 1], "\t\t- Pairing is per device.", "{place}");
    let copies = rows.iter().filter(|row| row.contains("bob pair")).count();
    assert_eq!(copies, 1, "{place}: {rows:#?}");
    // The rest of the source still becomes notes of the new requirement.
    assert!(rows.iter().any(|row| row == "\t\t- Seen on the phone."));
}

/// The answer is one more note below the new requirement.
fn assert_copied(rows: &[String], place: &str) {
    let note =
        "\t\t- *2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair`.".to_string();
    assert!(rows.contains(&note), "{place}: {rows:#?}");
    assert!(
        rows.contains(&"\t\t\t- Pairing is per device.".to_string()),
        "{place}: {rows:#?}"
    );
}

#[test]
fn a_question_with_no_answer_adopts_one_wherever_the_merge_starts() {
    for place in PLACES {
        let bob = vault(place, QUESTIONS);
        merge(&bob, place, "port");
        assert_adopted(&block(&bob, "dev.md", "port"), place);
        let shown = bob.ok(&["questions", "list", "-t", "dev:port"]);
        assert_eq!(shown["question"]["state"], "answered", "{place}");
        assert_eq!(shown["question"]["answer"]["signer"], "athena.k3");
    }
}

#[test]
fn only_a_question_with_no_answer_adopts_one() {
    for place in PLACES {
        // `^pair` has its own answer.
        let bob = vault(&format!("own-{place}"), QUESTIONS);
        let own = block(&bob, "dev.md", "pair")[0].clone();
        bob.write(
            "src.md",
            &SRC.replace(
                "08:00 · 🤖 athena.k3* — Run `bob pair`.",
                "08:00* — No.",
            ),
        );
        let args = ["task", "merge", "-o", "-i", "dev:pair", "src:old"];
        let drafts =
            ["@src+old > @dev+pair", "@src+old ~dev:pair|\"merged into\""];
        match place {
            "task merge" => assert_success(&bob.run_as(None, &args)),
            "transfer" => drop(captured(&bob, drafts[0])),
            _ => drop(captured(&bob, drafts[1])),
        }
        let rows = block(&bob, "dev.md", "pair");
        assert_eq!(rows[0], own, "{place}: {rows:#?}");
        assert!(
            rows.contains(&"\t\t- *2026-12-21 08:00* — No.".to_string()),
            "{place}: {rows:#?}"
        );

        // An ordinary task never adopts.
        let bob = vault(&format!("plain-{place}"), QUESTIONS);
        merge(&bob, place, "plain");
        assert_copied(&block(&bob, "dev.md", "plain"), place);

        // Without a `questions:` block no task is a question.
        let bob = vault(&format!("off-{place}"), "");
        merge(&bob, place, "port");
        assert_copied(&block(&bob, "dev.md", "port"), place);
    }
}

#[test]
fn a_target_the_same_draft_writes_counts_as_it_is_staged() {
    // Created here, and a question by its typed type or by its new note.
    for (name, draft, note) in [
        (
            "typed",
            "Is it new? #question @dev^fresh < @src+old",
            "dev.md",
        ),
        ("note", "Is it new? @asks^fresh < @src+old", "asks.md"),
        (
            "earlier",
            "Is it new? #question @dev^fresh\n\n@src+old > @dev+fresh",
            "dev.md",
        ),
    ] {
        let bob = vault(&format!("new-{name}"), QUESTIONS);
        captured(&bob, draft);
        assert_adopted(&block(&bob, note, "fresh"), name);
    }
    // An ordinary task that this draft makes a question.
    let bob = vault("retyped", QUESTIONS);
    captured(&bob, "@dev:plain #question\n\n@src+old > @dev+plain");
    assert_adopted(&block(&bob, "dev.md", "plain"), "retyped");
    // And a question that this draft makes an ordinary task.
    let bob = vault("untyped", QUESTIONS);
    captured(&bob, "@dev:port #build\n\n@src+old > @dev+port");
    assert_copied(&block(&bob, "dev.md", "port"), "untyped");
}

#[test]
fn a_drawer_of_a_question_never_adopts() {
    let bob = vault("drawer", QUESTIONS);
    captured(&bob, "@src+old > @dev+port#ideas");
    let rows = block(&bob, "dev.md", "port");
    assert!(
        !rows.iter().any(|row| row.contains("**ANSWER:**")),
        "{rows:#?}"
    );
}
