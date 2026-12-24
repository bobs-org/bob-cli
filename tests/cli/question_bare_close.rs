//! A bare `!note:block-id` files the answer a question already has, when
//! nothing is missing. The contract is `docs/questions.md` §Closing a
//! question.

use crate::{
    question_closing::{
        bob, capture, captured, file, refused, refused_as, status, uproot,
        ways, IDLE_DAY, REQUIRED,
    },
    questions::{parse, Bob},
    support::*,
};
use serde_json::{json, Value};

const PAIR_RECORD: &str = "question/how_do_i_pair.md";

/// Make the form of the question `^id` complete: it has an answer, and its
/// note has a root.
fn complete(bob: &Bob, id: &str) {
    let locator = format!("dev:{id}");
    if bob.question(&locator)["state"] == "unanswered" {
        bob.ok(&["questions", "answer", &locator, "Port 8080."]);
    }
}

/// File the question `^id`, and then lose the link to its record.
fn file_and_unlink(bob: &Bob, id: &str) {
    file(bob, &format!("dev:{id}"));
    unlink(bob);
}

/// Take every record link out of `dev.md`.
fn unlink(bob: &Bob) {
    let mut text = bob.read("dev.md");
    while let Some(start) = text.find(" · [[question/") {
        let end = text[start..].find("]]").expect("link end") + start + 2;
        text.replace_range(start..end, "");
    }
    bob.write("dev.md", &text);
}

fn dry_run(bob: &Bob, flags: &[&str], draft: &str) -> Value {
    let before = bob.notes();
    let output = bob.run_as(None, &capture(&[&["-d"], flags].concat(), draft));
    assert_success(&output);
    assert_eq!(before, bob.notes(), "{draft} wrote something");
    parse(&output)
}

fn relative_notes(bob: &Bob) -> Vec<(String, String)> {
    let root = bob.path("");
    bob.notes()
        .into_iter()
        .map(|(path, text)| {
            let path = path.strip_prefix(&root).expect("vault path");
            (path.display().to_string(), text)
        })
        .collect()
}

#[test]
fn a_complete_question_is_filed_and_done_in_one_write() {
    let bob = bob("bare-one");
    complete(&bob, "pair");
    let preview = dry_run(&bob, &[], "!dev:pair");
    assert!(preview["question_close"].is_null(), "{preview}");
    let report = captured(&bob, "!dev:pair");
    let filed = &report["question_filed"];
    assert_eq!(filed, &preview["question_filed"]);
    assert_eq!(filed["action"], "filed");
    assert_eq!(filed["form"]["ready"], true);
    assert_eq!(filed["form"]["root"]["link"], "[[dev]]");
    assert_eq!(filed["form"]["root"]["source"], "task");
    // The draft did not write this answer, and a client can tell.
    assert_eq!(filed["form"]["answer"]["source"], "task");
    assert_eq!(filed["form"]["record"]["path"], PAIR_RECORD);
    assert_eq!(report["task_blocks"], preview["task_blocks"]);
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');
    let text = bob.read("dev.md");
    assert!(
        text.contains("Run `bob pair`. · [[question/how_do_i_pair|❓ record]]"),
        "{text}"
    );
    let record = bob.read(PAIR_RECORD);
    assert!(record.contains("root: \"[[dev]]\"\n"), "{record}");
    assert_eq!(bob.ok(&["questions", "check"])["count"], 0);

    let twin = crate::question_closing::bob("bare-one-twin");
    complete(&twin, "pair");
    twin.ok(&["questions", "file", "dev:pair"]);
    captured(&twin, "!dev:pair");
    assert_eq!(relative_notes(&bob), relative_notes(&twin));
}

#[test]
fn a_person_sees_what_a_bare_close_filed() {
    let bob = bob("bare-human");
    complete(&bob, "pair");
    let output = bob.run_as(None, &["capture", "!dev:pair"]);
    assert_success(&output);
    assert!(
        stdout(&output)
            .contains(&format!("\n  answer filed as {PAIR_RECORD} · Dev\n")),
        "{}",
        format_output(&output)
    );
}

#[test]
fn the_answer_can_come_back_from_the_record() {
    let bob = bob("bare-record");
    file_and_unlink(&bob, "port");
    let text = bob.read("dev.md");
    let row = "\t- 🅰️ **ANSWER:** *2026-12-22 19:30* — Filed.\n";
    assert!(text.contains(row), "{text}");
    bob.write("dev.md", &text.replacen(row, "", 1));
    let report = captured(&bob, "!dev:port");
    assert_eq!(report["question_filed"]["action"], "updated");
    let form = &report["question_filed"]["form"];
    assert_eq!(form["answer"]["source"], "record");
    assert_eq!(bob.question("dev:port")["answer"]["text"], "Filed.");
    assert_eq!(status(&bob, "dev.md", "port"), 'x');
}

/// Only the task a draft names by itself is filed. Every other way to finish
/// a question refuses it, complete or not.
#[test]
fn only_a_whole_item_files_a_complete_question() {
    for way in ways() {
        let bob = bob(&format!("bare-{}", way.name));
        complete(&bob, way.id);
        bob.write("2026/20261222.md", way.day);
        if ["toggle", "took"].contains(&way.name) {
            let output = bob.run_as(None, &way.args);
            assert_success(&output);
            let report = parse(&output);
            assert_eq!(report["question_filed"]["action"], "filed");
            assert_eq!(status(&bob, "dev.md", way.id), 'x', "{}", way.name);
            continue;
        }
        let report = refused(&bob, &way.args, way.exit);
        let code = match &report["error"] {
            Value::String(_) => &report["code"],
            error => &error["code"],
        };
        assert_eq!(code, REQUIRED, "{}: {report}", way.name);
        assert!(!report.to_string().contains("question_filed"));
    }
}

#[test]
fn a_filed_question_closes_without_another_filing() {
    let bob = bob("bare-filed");
    file(&bob, "dev:pair");
    // The record is the living copy, and it says more by now.
    let record = bob
        .read(PAIR_RECORD)
        .replace("answer: \"Filed.\"", "answer: \"Edited later.\"");
    assert!(record.contains("Edited later."), "{record}");
    bob.write(PAIR_RECORD, &record);
    let preview = dry_run(&bob, &[], "!dev:pair");
    let report = captured(&bob, "!dev:pair");
    for report in [preview, report] {
        assert!(report["question_close"].is_null(), "{report}");
        assert!(report["question_filed"].is_null(), "{report}");
    }
    assert_eq!(bob.read(PAIR_RECORD), record);
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');
}

#[test]
fn a_difference_between_task_and_record_asks_as_before() {
    let bob = bob("bare-differs");
    file_and_unlink(&bob, "pair");
    let record = bob
        .read(PAIR_RECORD)
        .replace("answer: \"Filed.\"", "answer: \"Edited later.\"");
    bob.write(PAIR_RECORD, &record);
    let report = refused(&bob, &capture(&[], "!dev:pair"), 1);
    let close = &report["question_close"];
    assert_eq!(close["form"]["missing"], json!(["answer"]));
    let edit = &close["draft_edit"]["replacement"];
    assert_eq!(edit, "\n- answer:: Edited later.");
}

#[test]
fn two_questions_in_one_draft_refuse() {
    // A subtask counts, and so does a question that is missing something.
    for (name, draft) in [
        ("both", "!dev:pair\n\n!dev:port"),
        ("subtask", "!dev:pair\n\n!dev:parent"),
        ("missing", "!dev:pair\n\n!dev:next"),
    ] {
        let bob = bob(&format!("bare-two-{name}"));
        complete(&bob, "pair");
        if name != "missing" {
            complete(&bob, "port");
        }
        // Nothing in the preview may look filed.
        let preview = dry_run(&bob, &[], draft);
        assert!(preview["question_filed"].is_null(), "{name}: {preview}");
        assert!(
            !preview["task_blocks"].to_string().contains("❓ record"),
            "{name}: {preview}"
        );
        let report = refused(&bob, &capture(&[], draft), 1);
        assert_eq!(report["code"], REQUIRED);
        let close = &report["question_close"];
        assert_eq!(close, &preview["question_close"], "{name}");
        let questions = close["questions"].as_array().expect("questions");
        assert_eq!(questions.len(), 2, "{name}: {close}");
        assert!(close["form"].is_null(), "{name}: {close}");
        assert!(close["draft_edit"].is_null(), "{name}: {close}");
        let message = report["error"].as_str().expect("message");
        assert!(message.starts_with("2 questions become Done"), "{message}");
    }

    // Bullets on one of them do not let the other through.
    let bob = bob("bare-two-bullets");
    complete(&bob, "pair");
    let draft = "!dev:port\n- answer:: Port 8080.\n- root:: home\n\n\
                 !dev:pair";
    let report = refused(&bob, &capture(&[], draft), 1);
    let questions = &report["question_close"]["questions"];
    assert_eq!(questions.as_array().expect("questions").len(), 1);
    assert_eq!(questions[0]["title"], "How do I pair?");
}

#[test]
fn a_filed_question_beside_a_complete_one_does_not_count() {
    let bob = bob("bare-beside");
    complete(&bob, "pair");
    file(&bob, "dev:port");
    let report = captured(&bob, "!dev:port\n\n!dev:pair\n\n!dev:plain");
    let record = &report["question_filed"]["form"]["record"];
    assert_eq!(record["path"], PAIR_RECORD);
    for id in ["port", "pair", "plain"] {
        assert_eq!(status(&bob, "dev.md", id), 'x', "{id}");
    }
    assert_eq!(bob.ok(&["questions", "check"])["count"], 0);
}

#[test]
fn an_agent_cannot_file_with_a_bare_close() {
    let bob = bob("bare-agent");
    complete(&bob, "pair");
    let report =
        refused_as(&bob, Some("athena.k3"), &capture(&[], "!dev:pair"), 1);
    assert_eq!(report["code"], REQUIRED);
    let close = &report["question_close"];
    assert_eq!(close["form_error"]["code"], "agent_refused");
    assert!(close["form"].is_null() && close["draft_edit"].is_null());
}

/// The same draft makes it an ordinary task first, so no record is written.
#[test]
fn a_task_that_stops_being_a_question_files_nothing() {
    let bob = bob("bare-retype");
    complete(&bob, "pair");
    let report = captured(&bob, "@dev:pair #build\n\n!dev:pair");
    assert!(report["question_filed"].is_null(), "{report}");
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');
    assert!(!bob.read("dev.md").contains("❓ record"));
    assert!(!bob.path("question").exists());
}

#[test]
fn a_question_that_misses_something_is_asked_about() {
    let bob = bob("bare-missing");
    for (draft, missing) in [
        ("!dev:port", json!(["answer"])),
        ("!dev:next", json!(["answer"])),
    ] {
        let report = refused(&bob, &capture(&[], draft), 1);
        assert_eq!(report["code"], REQUIRED);
        let form = &report["question_close"]["form"];
        assert_eq!(form["missing"], missing, "{draft}");
    }
    // An answered question asks only when nothing gives it a root.
    uproot(&bob);
    let report = refused(&bob, &capture(&[], "!dev:pair"), 1);
    let form = &report["question_close"]["form"];
    assert_eq!(form["missing"], json!(["root"]));
}

#[test]
fn a_bare_close_records_the_session_too() {
    let bob = bob("bare-took");
    complete(&bob, "pair");
    bob.write("2026/20261222.md", IDLE_DAY);
    let preview = dry_run(&bob, &["-T", "1"], "!dev:pair");
    let output = bob.run_as(None, &capture(&["-T", "1"], "!dev:pair"));
    assert_success(&output);
    assert_eq!(parse(&output)["question_filed"], preview["question_filed"]);
    let day = bob.read("2026/20261222.md");
    assert!(day.contains("- [x] (**"), "{day}");
}
