//! `- record:: no` beneath `!note:block-id`: a question finished in a capture
//! draft without a record. The contract is `docs/questions.md` §Answering in
//! a draft.

use crate::{
    question_closing::{
        bob, capture, captured, file, refused, refused_as, status, uproot,
        IDLE_DAY, REQUIRED,
    },
    question_drafts::{complete, dry_run, edited_by, menu, notes, typing},
    question_filing::TOPIC_ALBUM,
    questions::{parse, Bob},
    support::*,
};
use serde_json::{json, Value};

const NO: &str = "- record:: no";
const PAIR_RECORD: &str = "question/how_do_i_pair.md";

/// What declining and then closing leaves, in two commands.
fn in_two_steps(name: &str, args: &[&str], id: &str) -> Bob {
    let bob = bob(name);
    bob.ok(&[&["questions", "decline"], args].concat());
    captured(&bob, &format!("!dev:{id}"));
    bob
}

/// Write the record of `^id` and leave the note alone, as an interrupted
/// close in Obsidian does.
fn file_only_the_record(bob: &Bob, id: &str) {
    let before = bob.read("dev.md");
    bob.ok(&["questions", "file", &format!("dev:{id}"), "-l"]);
    assert_eq!(bob.read("dev.md"), before);
}

/// The draft after its `decline_edit`, which must close the question.
fn declined_draft(draft: &str, report: &Value) -> String {
    let edited = edited_by(draft, &report["decline_edit"]);
    assert!(edited.contains("- record:: no|"), "{edited}");
    edited.replace('|', "")
}

#[test]
fn one_write_marks_the_answer_and_finishes_the_question() {
    for (name, bullets, args, id, answer) in [
        (
            "kept",
            "",
            &["dev:pair"][..],
            "pair",
            json!(["Run `bob pair`.", "task"]),
        ),
        (
            "written",
            "- answer:: Use the app.\n- Phones too.\n",
            &["dev:pair", "-a", "Use the app.", "-n", "Phones too."],
            "pair",
            json!(["Use the app.", "input"]),
        ),
        (
            "detail",
            "- Phones too.\n",
            &["dev:pair", "-n", "Phones too."],
            "pair",
            json!(["Run `bob pair`.", "task"]),
        ),
        ("blank", "", &["dev:port"], "port", Value::Null),
    ] {
        let bob = bob(&format!("draft-no-{name}"));
        let draft = format!("!dev:{id}\n{bullets}{NO}");
        let preview = dry_run(&bob, &draft);
        let report = captured(&bob, &draft);
        assert_eq!(report["question_declined"], preview["question_declined"]);
        assert_eq!(report["task_blocks"], preview["task_blocks"]);
        for key in ["question_close", "question_filed"] {
            assert!(report[key].is_null(), "{name}: {report}");
            assert!(preview[key].is_null(), "{name}: {preview}");
        }
        let declined = &report["question_declined"];
        assert_eq!(declined["action"], "declined", "{name}");
        match answer {
            Value::Null => assert!(declined["answer"].is_null(), "{declined}"),
            answer => assert_eq!(
                json!([
                    declined["answer"]["text"],
                    declined["answer"]["source"]
                ]),
                answer
            ),
        }
        assert_eq!(status(&bob, "dev.md", id), 'x', "{name}");
        assert!(!bob.path("question").exists(), "{name} filed it");
        assert_eq!(bob.ok(&["questions", "check"])["count"], 0, "{name}");
        let twin = in_two_steps(&format!("draft-no-{name}-twin"), args, id);
        assert_eq!(notes(&bob), notes(&twin), "{name}");
    }
}

#[test]
fn a_declined_question_can_say_it_again() {
    let bob = bob("draft-no-again");
    bob.ok(&["questions", "decline", "dev:pair"]);
    let report = captured(&bob, &format!("!dev:pair\n{NO}"));
    assert_eq!(report["question_declined"]["action"], "unchanged");
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');

    // A Done question takes the mark too, as it takes an answer.
    let old = "- [x] #task Old one [type:: QUESTION] [created:: 2026-12-01] \
               [completion:: 2026-12-02] ^old\n";
    bob.write("dev.md", &format!("{}{old}", bob.read("dev.md")));
    let draft = "!dev:old\n- Only here.";
    let close = dry_run(&bob, draft)["question_close"].clone();
    let report = captured(&bob, &declined_draft(draft, &close));
    assert_eq!(report["question_declined"]["action"], "declined");
    assert_eq!(bob.ok(&["questions", "check"])["count"], 0);
}

/// Neither a root nor a working album is needed.
#[test]
fn nothing_that_only_a_record_needs_stops_it() {
    let bob = bob("draft-no-album");
    uproot(&bob);
    bob.write("question.md", TOPIC_ALBUM);
    let close = dry_run(&bob, "!dev:pair")["question_close"].clone();
    assert_eq!(close["form_error"]["code"], "question_album_invalid");
    assert!(close["draft_edit"].is_null(), "{close}");
    captured(&bob, &declined_draft("!dev:pair", &close));
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');
}

/// A refused decline never files the answer instead.
#[test]
fn a_question_with_a_record_is_refused() {
    let draft = format!("!dev:pair\n{NO}");
    for linked in [true, false] {
        let bob = bob(&format!("draft-no-filed-{linked}"));
        match linked {
            true => file(&bob, "dev:pair"),
            false => file_only_the_record(&bob, "pair"),
        }
        let preview = dry_run(&bob, &draft);
        assert!(preview["question_declined"].is_null(), "{preview}");
        assert!(preview["question_filed"].is_null(), "{preview}");
        let report = refused(&bob, &capture(&[], &draft), 1);
        assert_eq!(report["code"], REQUIRED);
        let close = &report["question_close"];
        assert_eq!(close, &preview["question_close"]);
        assert_eq!(close["form_error"]["code"], "answer_filed");
        assert!(close["draft_edit"].is_null(), "{close}");
        assert!(close["decline_edit"].is_null(), "{close}");
        let message = report["error"].as_str().expect("message");
        assert!(message.contains(PAIR_RECORD), "{message}");
        // The bare close offers nothing that would be refused.
        let bare = dry_run(&bob, "!dev:pair");
        assert!(bare["question_filed"]["decline_edit"].is_null(), "{bare}");
        captured(&bob, "!dev:pair");
        assert_eq!(bob.question("dev:pair")["state"], "filed");
    }
}

#[test]
fn an_agent_cannot_decline_in_a_draft() {
    let bob = bob("draft-no-agent");
    let draft = format!("!dev:pair\n{NO}");
    let report = refused_as(&bob, Some("athena.k3"), &capture(&[], &draft), 1);
    let close = &report["question_close"];
    assert_eq!(close["form_error"]["code"], "agent_refused");
    let message = report["error"].as_str().expect("message");
    assert!(message.contains("without a record, because"), "{message}");
    // Nor is one told that it could.
    let args = capture(&[], "!dev:port");
    let report = refused_as(&bob, Some("athena.k3"), &args, 1);
    assert!(report["question_close"]["decline_edit"].is_null());
    let message = report["error"].as_str().expect("message");
    assert!(!message.contains("without a record"), "{message}");
}

#[test]
fn a_question_with_two_answers_is_refused() {
    let bob = bob("draft-no-duplicate");
    let second = "\t- 🅰️ **ANSWER:** *2026-12-21 09:00* — No, wait.\n";
    let text = bob.read("dev.md");
    let at = text.find("- [/] #task Set up").expect("next task");
    bob.write("dev.md", &format!("{}{second}{}", &text[..at], &text[at..]));
    let draft = format!("!dev:pair\n{NO}");
    let report = refused(&bob, &capture(&[], &draft), 1);
    let close = &report["question_close"];
    assert_eq!(close["form_error"]["code"], "duplicate_answer");
    assert!(close["decline_edit"].is_null());
}

/// The editor and the capture refuse the same bullets.
#[test]
fn only_no_is_a_value_and_only_a_record_has_a_root() {
    let bob = bob("draft-no-invalid");
    for (bullets, wanted) in [
        ("- record:: yes", "takes only `no`"),
        ("- record:: No", "takes only `no`"),
        ("- record::nope", "takes only `no`"),
        ("- record:: no\n- record:: no", "written twice"),
        ("- record:: no\n- root:: home", "no use for `root::`"),
        ("- title:: Pair\n- record:: no", "no use for `title::`"),
        ("- recrd:: no", "or `record:: no`"),
    ] {
        let draft = format!("!dev:pair\n{bullets}");
        let report = refused(&bob, &capture(&[], &draft), 2);
        assert_eq!(report["code"], "invalid_question_answer", "{report}");
        let message = report["error"].as_str().expect("message");
        assert!(message.contains(wanted), "{draft}: {message}");
        let parsed = typing(&bob, &["capture-parse"], &draft);
        let shown = &parsed["diagnostics"][0];
        assert_eq!(shown["code"], "invalid_question_answer", "{parsed}");
        let shown = shown["message"].as_str().expect("message");
        assert!(message.contains(shown), "{message}\n{shown}");
    }
    let two = format!("!dev:pair\n{NO}\n\n!dev:port\n{NO}");
    let report = refused(&bob, &capture(&[], &two), 2);
    let message = report["error"].as_str().expect("message");
    assert!(
        message.contains("a draft answers one question"),
        "{message}"
    );

    // Blank fields say nothing, and the space is optional.
    for draft in [
        "!dev:pair\n- root:: \n- record::no\n- title::",
        "!dev:pair\n- answer::\n- record:: no",
    ] {
        let parsed = typing(&bob, &["capture-parse"], draft);
        assert_eq!(parsed["diagnostics"], json!([]), "{draft}");
        let report = dry_run(&bob, draft);
        assert_eq!(report["question_declined"]["action"], "declined");
    }
    // Only a question has the bullet.
    let draft = format!("!dev:plain\n{NO}");
    let report = refused(&bob, &capture(&[], &draft), 2);
    let message = report["error"].as_str().expect("message");
    assert!(message.contains("remove its child lines"), "{message}");
}

#[test]
fn the_field_and_its_value_complete() {
    let bob = bob("draft-no-menu");
    let field = || json!("record_field");
    let value = || json!("record_value");
    for (draft, context, wanted) in [
        ("!dev:pair\n- re", field(), vec!["record:: "]),
        ("!dev:pair\n- record:: ", value(), vec!["no"]),
        ("!dev:pair\n- record::", value(), vec![" no"]),
        ("!dev:pair\n- record:: n", value(), vec!["no"]),
        // It is written out, or it is no value.
        ("!dev:pair\n- record:: no", Value::Null, vec![]),
        ("!dev:pair\n- record:: o", Value::Null, vec![]),
        // Only a record has a root and a title.
        ("!dev:port\n- record:: no\n- ", field(), vec!["answer:: "]),
        ("!dev:pair\n- root:: home\n- re", Value::Null, vec![]),
        ("!dev:pair\n- root:: home\n- record:: ", Value::Null, vec![]),
    ] {
        let wanted: Vec<String> =
            wanted.into_iter().map(str::to_owned).collect();
        assert_eq!(menu(&bob, draft), (context, wanted), "{draft}");
    }
    let report = complete(&bob, "!dev:pair\n- record:: n");
    assert_eq!(report["replacement"], json!({"start": 21, "end": 22}));
    assert_eq!(report["record"]["field"], "record");
    assert_eq!(report["candidates"][0]["cursor_after"], 23);

    // An answer that is filed keeps its record.
    file(&bob, "dev:pair");
    for draft in ["!dev:pair\n- re", "!dev:pair\n- record:: "] {
        assert_eq!(menu(&bob, draft), (Value::Null, vec![]), "{draft}");
    }
}

#[test]
fn the_edit_adds_the_bullet_and_keeps_what_was_written() {
    let bob = bob("draft-no-edit");
    for (draft, wanted) in [
        ("!dev:port", "!dev:port\n- record:: no|"),
        ("!dev:pair", "!dev:pair\n- record:: no|"),
        // Blank fields go, and nothing else does.
        (
            "!dev:port\n- answer:: \n- root::\n- Only here.",
            "!dev:port\n- record:: no|\n- Only here.",
        ),
        (
            "!dev:port\n- Só aqui.\n- title:: \n- record::\n- answer:: É 8080.",
            "!dev:port\n- Só aqui.\n- answer:: É 8080.\n- record:: no|",
        ),
        (
            "Café\r\n\r\n!dev:pair\r\n- root:: \r\n- Phones.\r\n\r\nBuy bread",
            "Café\r\n\r\n!dev:pair\r\n- record:: no|\r\n- Phones.\r\n\r\nBuy bread",
        ),
        ("!dev:plain\n\n!dev:port", "!dev:plain\n\n!dev:port\n- record:: no|"),
    ] {
        let report = dry_run(&bob, draft);
        let holder = match &report["question_close"] {
            Value::Null => &report["question_filed"],
            close => close,
        };
        assert_eq!(edited_by(draft, &holder["decline_edit"]), wanted);
        let next = dry_run(&bob, &wanted.replace('|', ""));
        assert_eq!(next["question_declined"]["action"], "declined", "{next}");
    }
}

#[test]
fn no_edit_is_offered_that_would_drop_or_break_something() {
    let bob = bob("draft-no-offer");
    for draft in [
        // A root or a title that somebody wrote.
        "!dev:port\n- root:: home",
        "!dev:pair\n- root:: home",
        "!dev:pair\n- title:: Pairing",
        // More than one question, or the same one twice.
        "!dev:port\n\n!dev:next",
        "!dev:port\n\n!dev:port",
        // A draft answers one question.
        "!dev:port\n- answer:: 8080.\n\n!dev:pair",
        // The draft does not name the question by itself.
        "!dev:parent",
    ] {
        let report = dry_run(&bob, draft);
        for key in ["question_close", "question_filed"] {
            let edit = &report[key]["decline_edit"];
            assert!(edit.is_null(), "{draft}: {report}");
        }
    }
}

#[test]
fn a_person_sees_the_choice_and_what_it_did() {
    let bob = bob("draft-no-human");
    let refusal = bob.run_as(None, &["capture", "!dev:port"]);
    assert_eq!(refusal.status.code(), Some(1));
    let hint =
        "\n  or close it without a record: add `- record:: no` under `!dev:port`\n";
    assert!(stderr(&refusal).contains(hint), "{}", stderr(&refusal));
    // No bullet can reach it here, so the command does.
    let refusal = bob.run_as(None, &["capture", "x!1"]);
    let hint =
        "\n  or close it without a record: bob questions decline 'dev:pair'\n";
    assert!(stderr(&refusal).contains(hint), "{}", stderr(&refusal));

    for (id, says) in [
        ("pair", "answer stays on the task, without a record"),
        ("port", "answer none, and no record"),
    ] {
        let draft = format!("!dev:{id}\n{NO}");
        let output = bob.run_as(None, &["capture", &draft]);
        assert_success(&output);
        assert!(stdout(&output).contains(says), "{}", stdout(&output));
    }
}

#[test]
fn took_and_waiting_reports_work_as_with_a_record() {
    let bob = bob("draft-no-took");
    bob.write("2026/20261222.md", IDLE_DAY);
    bob.write(
        "home.md",
        "---\ntype: \"[[area]]\"\n---\n# Home\n\n## Tasks\n\n\
         - [ ] #task #ref [[ref/chat/report|Report]] [created:: 2026-12-20] ^ref-report\n\
         \t- 🪢 **LINKS:** closed after [[dev#^pair]]\n",
    );
    let draft = format!("Buy milk @dev\n\n!dev:pair\n{NO}\n\n!dev:plain");
    let report = captured(&bob, &draft);
    assert_eq!(report["question_declined"]["action"], "declined");
    for (note, id) in [
        ("dev.md", "pair"),
        ("dev.md", "plain"),
        ("home.md", "ref-report"),
    ] {
        assert_eq!(status(&bob, note, id), 'x', "{id}");
    }

    let bob = crate::question_closing::bob("draft-no-took-alone");
    bob.write("2026/20261222.md", IDLE_DAY);
    let draft = format!("!dev:pair\n{NO}");
    let output = bob.run_as(None, &capture(&["-T", "1"], &draft));
    assert_success(&output);
    assert_eq!(parse(&output)["question_declined"]["action"], "declined");
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');
    let day = bob.read("2026/20261222.md");
    assert!(day.contains("- [x] (**"), "{day}");
}

#[test]
fn a_question_leaves_a_bulk_draft_with_its_bullets() {
    let bob = bob("draft-no-split");
    for bullets in [
        "- record:: no",
        "- answer:: Use the app.\n- record:: no",
        "- answer:: Use the app.\n- root:: dev\n- title:: Pairing",
    ] {
        let question = format!("!dev:pair\n{bullets}");
        let draft = format!("Buy milk\n\n{question}\n\nBuy bread");
        for (caret, item, rest) in [
            ("milk", "Buy milk", format!("{question}\n\nBuy bread")),
            ("pair", &question, "Buy milk\n\nBuy bread".to_owned()),
            ("bread", "Buy bread", format!("Buy milk\n\n{question}")),
        ] {
            let caret = draft.find(caret).expect("a caret").to_string();
            let args = ["capture-split", "-f", "json", "-c", &caret, &draft];
            let output = bob.run_as(None, &args);
            assert_success(&output);
            let split = parse(&output);
            assert_eq!(split["item"]["text"], item, "{draft}");
            assert_eq!(split["rest"]["text"], rest, "{draft}");
        }
    }
}
