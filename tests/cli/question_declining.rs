//! `bob questions decline`, and closing a question that needs no record. The
//! contract is `docs/questions.md` §Declining a record.

use crate::{
    question_closing::{bob as closing_bob, status, ways},
    question_filing::{ALBUM, TOPIC_ALBUM},
    questions::{parse, Bob, AGENT, QUESTIONS},
    support::*,
};
use serde_json::{json, Value};
use std::fs;

const DEV: &str = "\
---
type: \"[[area]]\"
---
# Dev

- [ ] #task Which port? [type:: QUESTION] ^port
- [/] #task How do I pair? [type:: QUESTION] ^pair
\t- ❌ **CANCEL LOG**
\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair`.
\t\t- Pairing is per device.
\t- [ ] Works on the phone.
- [ ] #task Fix the build? [type:: BUILD] ^fix
- [x] #task Old question [type:: QUESTION] [completion:: 2026-11-02] ^old
\t- 🅰️ **ANSWER:** *2026-11-02 08:00* — An old answer.
- [x] #task Older question [type:: QUESTION] [completion:: 2026-11-01] ^older
- [-] #task Dropped question [type:: QUESTION] ^dropped
- [ ] #task No ID yet? [type:: QUESTION]
";

const RECORD: &str = "question/how_do_i_pair.md";

fn bob(name: &str) -> Bob {
    let bob = Bob::with_config(
        &format!("decline-{name}"),
        &format!("{QUESTIONS}{AGENT}types:\n  QUESTION: auto\n  BUILD: auto\n"),
    );
    bob.write("root.md", "---\ntype: \"[[root]]\"\n---\n");
    bob.write("dev.md", DEV);
    bob.write("question.md", ALBUM);
    bob
}

fn decline(bob: &Bob, args: &[&str]) -> Value {
    bob.ok(&[&["questions", "decline"], args].concat())
}

fn refuse(bob: &Bob, args: &[&str], code: &str, exit: i32) -> String {
    bob.refuse(
        None,
        &[&["questions", "decline"], args].concat(),
        code,
        exit,
    )
}

/// The report of a dry run, which must write nothing.
fn preview(bob: &Bob, command: &str, args: &[&str]) -> Value {
    let before = bob.notes();
    let report = bob.ok(&[&["questions", command, "-d"], args].concat());
    assert_eq!(report["dry_run"], true);
    assert_eq!(before, bob.notes());
    report
}

fn lines(value: &Value) -> Vec<&str> {
    let lines = value.as_array().expect("lines").iter();
    lines.map(|line| line.as_str().expect("a line")).collect()
}

/// Make a `note_edit` in the vault, as Obsidian does.
fn apply(bob: &Bob, edit: &Value) {
    let path = edit["path"].as_str().expect("path");
    let first = edit["line"].as_u64().expect("line") as usize - 1;
    let before = lines(&edit["before"]);
    let text = bob.read(path);
    let mut note: Vec<&str> = text.lines().collect();
    assert_eq!(note[first..first + before.len()], before);
    note.splice(first..first + before.len(), lines(&edit["after"]));
    bob.write(path, &(note.join("\n") + "\n"));
}

#[test]
fn declining_marks_the_answer_and_changes_nothing_else() {
    let bob = bob("mark");
    let digest = bob.digest("dev:pair");
    let plan = preview(&bob, "decline", &["dev:pair"]);
    assert_eq!(plan["changed"], true);
    assert_eq!(plan["action"], "declined");
    // The question is still as it was.
    assert_eq!(plan["question"]["state"], "answered");

    let report = decline(&bob, &["dev:pair", "-e", &digest]);
    assert_eq!(report["dry_run"], false);
    assert_eq!(report["note_edit"], plan["note_edit"]);
    let question = &report["question"];
    assert_eq!(question["state"], "declined");
    assert_eq!(question["lane"], "in_progress");
    assert_eq!(question["answer"]["text"], "Run `bob pair`.");
    assert_eq!(question["answer"]["signer"], "athena.k3");
    assert_eq!(question["answer"]["record"], Value::Null);
    // The mark is outside the digest.
    assert_eq!(question["answer"]["digest"], digest);
    assert_eq!(
        bob.read("dev.md"),
        DEV.replace("Run `bob pair`.", "Run `bob pair`. · ❓ no record")
    );
    assert!(!bob.path("question").exists());

    let settled = bob.notes();
    let again = decline(&bob, &["dev:pair", "-e", &digest]);
    assert_eq!(again["changed"], false);
    assert_eq!(again["action"], "unchanged");
    assert_eq!(again["note_edit"], Value::Null);
    assert_eq!(bob.notes(), settled);

    // A public bead page gets the state and never the text.
    let request = bob.ok(&["agents", "requests", "-t", "dev:pair"]);
    let question = &request["request"]["question"];
    assert_eq!(question["state"], "declined");
    assert!(!question.to_string().contains("bob pair"));
}

#[test]
fn a_note_edit_is_the_same_change() {
    for (locator, args) in [
        (
            "dev:pair",
            &["-a", "Use the app.", "-n", "Or the site."][..],
        ),
        ("dev:pair", &["-n", "Phones too."]),
        ("dev:port", &["-a", "8080."]),
        ("dev:port", &[]),
        ("dev:old", &[]),
        ("dev:older", &[]),
    ] {
        let (real, client) = (bob("edit-real"), bob("edit-client"));
        let args = [&[locator], args].concat();
        let edit = preview(&client, "decline", &args)["note_edit"].clone();
        // It covers the task and everything beneath it.
        let task = edit["line"].as_u64().expect("line") as usize - 1;
        assert!(DEV.lines().nth(task).expect("task").contains("#task"));
        assert_eq!(lines(&edit["before"])[0], lines(&edit["after"])[0]);
        apply(&client, &edit);
        decline(&real, &args);
        assert_eq!(client.read("dev.md"), real.read("dev.md"), "{args:?}");
        assert_eq!(client.question(locator)["state"], "declined");
        let again = preview(&client, "decline", &[locator]);
        assert_eq!(again["changed"], false, "{args:?}");
    }
}

#[test]
fn a_question_without_an_answer_keeps_the_time_only() {
    let bob = bob("blank");
    let report = decline(&bob, &["dev:port", "-e", "none"]);
    let question = &report["question"];
    assert_eq!(question["state"], "declined");
    assert_eq!(question["answer"], Value::Null);
    let marked =
        "^port\n\t- 🅰️ **ANSWER:** *2026-12-22 19:30* · ❓ no record\n";
    assert_eq!(bob.read("dev.md"), DEV.replace("^port\n", marked));
    // It is not an answer, so nothing counts it as one.
    let list = bob.ok(&["questions"]);
    assert_eq!(list["answered"], 1, "{list}");
    decline(&bob, &["dev:port", "-e", "none"]);
    assert_eq!(bob.read("dev.md"), DEV.replace("^port\n", marked));

    // Its details can come later, and so can its answer.
    decline(&bob, &["dev:port", "-n", "Ask Bo."]);
    let detailed = format!("{marked}\t\t- *2026-12-22 19:30* — Ask Bo.\n");
    assert_eq!(bob.read("dev.md"), DEV.replace("^port\n", &detailed));
    let refused = bob.refuse(
        None,
        &["questions", "file", "dev:port"],
        "form_incomplete",
        2,
    );
    assert!(refused.contains("an answer"), "{refused}");
    bob.ok(&["questions", "file", "dev:port", "-a", "8080."]);
    let text = bob.read("dev.md");
    assert!(
        text.contains("— 8080. · [[question/which_port|❓ record]]\n"),
        "{text}"
    );
}

#[test]
fn the_choice_belongs_to_one_answer() {
    let bob = bob("choice");
    decline(&bob, &["dev:pair"]);
    let digest = bob.digest("dev:pair");
    let same = [
        "questions",
        "answer",
        "dev:pair",
        "Run `bob pair`.",
        "-n",
        "Pairing is per device.",
    ];
    assert_eq!(bob.ok_as(Some("k4"), &same)["action"], "unchanged");
    assert_eq!(bob.question("dev:pair")["state"], "declined");
    let other = ["questions", "answer", "dev:pair", "Use the app.", "-r"];
    let report = bob.ok_as(Some("k4"), &[&other[..], &[&digest]].concat());
    assert_eq!(report["question"]["state"], "answered");
    assert!(!bob.read("dev.md").contains("no record"));

    // An agent can still answer a question that was declined without one.
    decline(&bob, &["dev:port"]);
    let answer = ["questions", "answer", "dev:port", "8080."];
    let report = bob.ok_as(Some("k4"), &answer);
    assert_eq!(report["action"], "answered");
    assert_eq!(report["question"]["state"], "answered");
}

#[test]
fn text_that_looks_like_the_mark_is_only_text() {
    let bob = bob("lookalike");
    let typed = "Yes. · ❓ no record";
    let report = bob.ok_as(
        Some("k3"),
        &["questions", "answer", "dev:port", typed, "-n", typed],
    );
    let question = &report["question"];
    assert_eq!(question["state"], "answered");
    assert_eq!(question["answer"]["text"], "Yes. ❓ no record");
    // The real mark goes after the same words.
    let report = decline(&bob, &["dev:port", "-a", typed]);
    assert_eq!(report["question"]["state"], "declined");
    assert_eq!(report["question"]["answer"]["text"], "Yes. ❓ no record");
    assert_eq!(decline(&bob, &["dev:port", "-a", typed])["changed"], false);
}

#[test]
fn a_declined_question_closes_every_way_and_files_nothing() {
    for way in ways() {
        let bob = closing_bob(&format!("declined-{}", way.name));
        bob.write("2026/20261222.md", way.day);
        let locator = format!("dev:{}", way.id);
        decline(&bob, &[&locator]);
        let output = bob.run_as(None, &way.args);
        assert_success(&output);
        let report = parse(&output);
        for key in ["question_close", "question_filed"] {
            assert!(report[key].is_null(), "{key}: {report}");
        }
        assert_eq!(status(&bob, "dev.md", way.id), 'x', "{}", way.name);
        assert_eq!(bob.question(&locator)["state"], "declined");
        assert!(!bob.path("question").exists(), "{} filed it", way.name);
        assert_eq!(bob.ok(&["questions", "check"])["count"], 0, "{}", way.name);
    }
}

#[test]
fn filing_a_declined_question_replaces_the_mark() {
    let bob = bob("file");
    // An open one, and a Done one.
    for (locator, record) in [
        ("dev:pair", RECORD),
        ("dev:old", "question/old_question.md"),
    ] {
        let digest = bob.digest(locator);
        decline(&bob, &[locator]);
        let report = bob.ok(&["questions", "file", locator, "-e", &digest]);
        assert_eq!(report["action"], "filed");
        assert_eq!(report["question"]["state"], "filed");
        assert_eq!(report["question"]["answer"]["record"], record);
        assert!(!bob.read("dev.md").contains("no record"));

        let message = refuse(&bob, &[locator], "answer_filed", 2);
        assert!(message.contains(record), "{message}");
    }
}

#[test]
fn a_record_that_only_links_back_still_counts() {
    let bob = bob("interrupted");
    // Bob wrote the record, and nobody changed the note.
    let report = bob.ok(&["questions", "file", "dev:pair", "-l"]);
    assert_eq!(report["action"], "filed");
    assert_eq!(report["question"]["state"], "answered");
    assert_eq!(bob.read("dev.md"), DEV);
    assert!(bob.path(RECORD).exists());
    for args in [&["dev:pair"][..], &["dev:pair", "-d"]] {
        let message = refuse(&bob, args, "answer_filed", 2);
        assert!(message.contains(RECORD), "{message}");
    }
    // Neither the album's schema nor a root matters here.
    bob.write("question.md", TOPIC_ALBUM);
    refuse(&bob, &["dev:pair"], "answer_filed", 2);
    bob.write("question.md", ALBUM);

    // Filing again adopts that record.
    let again = bob.ok(&["questions", "file", "dev:pair"]);
    assert_eq!(again["question"]["state"], "filed");
    let records = fs::read_dir(bob.path("question")).expect("records");
    assert_eq!(records.count(), 1);

    // A link whose record is gone holds nobody up.
    fs::remove_file(bob.path(RECORD)).expect("remove");
    let report = decline(&bob, &["dev:pair"]);
    assert_eq!(report["question"]["state"], "declined");
    assert!(!bob.read("dev.md").contains("❓ record"));
}

#[test]
fn leaving_the_note_returns_the_change_that_filing_makes() {
    let (whole, split) = (bob("whole"), bob("split"));
    let args = ["questions", "file", "dev:pair", "-n", "Phones too."];
    whole.ok(&args);
    let form = preview(&split, "file", &["dev:pair", "-l"]);
    assert_eq!(form["id_edit"], Value::Null);
    let guard = form["guard"].as_str().expect("guard");
    let report = split.ok(&[&args[..], &["-l", "-g", guard]].concat());
    assert_eq!(report["changed"], true);
    assert_eq!(report["guard"], guard);
    let files = report["form"]["files"].as_array().expect("files");
    assert!(files.iter().all(|file| file["path"] != "dev.md"));
    assert_eq!(split.read("dev.md"), DEV);
    apply(&split, &report["note_edit"]);
    for note in ["dev.md", "question.md", RECORD] {
        assert_eq!(split.read(note), whole.read(note), "{note}");
    }
    let last = split.ok(&["questions", "file", "dev:pair", "-l"]);
    assert_eq!(last["changed"], false);
    assert_eq!(last["note_edit"], Value::Null);
    // An ordinary run says nothing about edits.
    let plain = whole.ok(&["questions", "file", "dev:pair"]);
    assert!(plain.get("note_edit").is_none(), "{plain}");
}

#[test]
fn leaving_the_note_needs_a_saved_block_id() {
    let bob = bob("id");
    let list = bob.ok(&["questions"]);
    let questions = list["questions"].as_array().expect("questions");
    let locator = questions
        .iter()
        .find(|question| question["block_id"].is_null())
        .and_then(|question| question["locator"].as_str())
        .expect("a question without an ID");
    let args = ["questions", "file", locator, "-a", "Yes.", "-l"];
    bob.refuse(None, &args, "block_id_required", 2);
    let form = preview(&bob, "file", &args[2..]);
    assert_eq!(form["form"]["ready"], true);
    assert_eq!(form["note_edit"], Value::Null);
    apply(&bob, &form["id_edit"]);
    let id = lines(&form["id_edit"]["after"])[0]
        .rsplit_once(" ^")
        .expect("a block ID")
        .1
        .to_owned();
    let saved = format!("dev:{id}");
    let report = bob.ok(&["questions", "file", &saved, "-a", "Yes.", "-l"]);
    apply(&bob, &report["note_edit"]);
    assert_eq!(bob.question(&saved)["state"], "filed");

    // Declining needs no ID at all.
    bob.write("dev.md", DEV);
    decline(&bob, &[locator]);
    assert!(bob
        .read("dev.md")
        .contains("No ID yet? [type:: QUESTION]\n"));
}

#[test]
fn refusals_write_nothing() {
    let bob = bob("refuse");
    let agent = bob.refuse(
        Some("k3"),
        &["questions", "decline", "dev:pair", "-d"],
        "agent_refused",
        2,
    );
    assert!(agent.contains("bob questions answer"), "{agent}");
    refuse(&bob, &["dev:fix"], "not_a_question", 2);
    let cancelled = refuse(&bob, &["dev:dropped"], "task_closed", 2);
    assert!(cancelled.contains("needs no record"), "{cancelled}");
    refuse(&bob, &["dev:pair", "-a", " "], "invalid_answer", 2);
    refuse(&bob, &["dev:pair", "-e", "none"], "digest_mismatch", 3);
    refuse(&bob, &["dev:pair", "-e", "nope"], "invalid_digest", 2);
    let other = "0".repeat(12);
    refuse(&bob, &["dev:pair", "-e", &other], "digest_mismatch", 3);
    let guarded = ["questions", "file", "dev:pair", "-g", &other];
    bob.refuse(None, &guarded, "form_changed", 3);
    bob.write(
        "dev.md",
        &DEV.replace("\t- [ ] Works", "\t- 🅰️ **ANSWER:** Two.\n\t- [ ] Works"),
    );
    refuse(&bob, &["dev:pair"], "duplicate_answer", 2);
    let off = Bob::with_config("decline-off", AGENT);
    refuse(&off, &["dev:pair"], "questions_off", 2);
}

#[test]
fn an_archived_question_can_be_declined() {
    let bob = bob("archive");
    let archive = "done/2026/dev_done.md";
    let old = "- [x] #task Gone? [type:: QUESTION] ^gone\n\
               \t- 🅰️ **ANSWER:** *2026-11-02 08:00* — Yes.\n";
    bob.write(archive, old);
    let locator = format!("{archive}#^gone");
    let report = decline(&bob, &[&locator]);
    assert_eq!(report["note_edit"]["path"], archive);
    assert_eq!(report["question"]["state"], "declined");
    assert_eq!(
        bob.read(archive),
        old.replace("Yes.", "Yes. · ❓ no record")
    );
}

#[test]
fn check_offers_to_decline_what_has_no_record() {
    let bob = bob("check");
    let problems = |exit: i32| {
        let output = bob.run_as(None, &["questions", "check", "-f", "json"]);
        assert_eq!(output.status.code(), Some(exit));
        let report = parse(&output);
        let problems = report["problems"].as_array().expect("problems");
        problems
            .iter()
            .map(|problem| {
                (problem["locator"].clone(), problem["decline"].clone())
            })
            .collect::<Vec<_>>()
    };
    let both = [
        (
            json!("dev.md#^old"),
            json!("bob questions decline 'dev:old'"),
        ),
        (
            json!("dev.md#^older"),
            json!("bob questions decline 'dev:older'"),
        ),
    ];
    assert_eq!(problems(1), both);
    // A broken album stops filing only.
    bob.write("question.md", TOPIC_ALBUM);
    assert_eq!(problems(1), both);
    bob.write("question.md", ALBUM);
    let human = bob.run_as(None, &["questions", "check"]);
    let human = stdout(&human);
    assert!(
        human.contains(
            "fix bob questions file 'dev:old'\n    \
             or  bob questions decline 'dev:old'\n"
        ),
        "{human}"
    );
    // The record is there, so only its link is missing.
    bob.ok(&["questions", "file", "dev:old", "-l"]);
    assert_eq!(problems(1)[0], (json!("dev.md#^old"), Value::Null));
    bob.write("question.md", TOPIC_ALBUM);
    assert_eq!(problems(1)[0], (json!("dev.md#^old"), Value::Null));
    bob.write("question.md", ALBUM);
    bob.ok(&["questions", "file", "dev:old"]);
    decline(&bob, &["dev:older"]);
    assert!(problems(0).is_empty());
}

#[test]
fn a_person_reads_what_happened() {
    let bob = bob("human");
    let run = |args: &[&str]| {
        let output = bob.run_as(None, args);
        assert_success(&output);
        stdout(&output).to_owned()
    };
    assert_eq!(
        run(&["questions", "decline", "dev:pair", "-d"]),
        "How do I pair?\n  dev:pair\ndev.md would change:\n  \
         - \t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair`.\n  \
         + \t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair`. · ❓ no record\n"
    );
    let done = run(&["questions", "decline", "dev:pair"]);
    assert!(done.contains("dev:pair needs no record\n"), "{done}");
    assert!(done.contains("still open"), "{done}");
    let again = run(&["questions", "decline", "dev:pair"]);
    assert!(again.contains("nothing changed"), "{again}");
    let list = run(&["questions"]);
    assert!(list.contains("✓ no record"), "{list}");
}

#[test]
fn a_move_and_a_merge_carry_the_mark() {
    let bob = bob("carry");
    bob.write("home.md", "---\ntype: \"[[area]]\"\n---\n## Tasks\n");
    decline(&bob, &["dev:pair"]);
    bob.ok(&["task", "move", "dev", "home", "-b", "pair", "-o"]);
    assert_eq!(bob.question("home:pair")["state"], "declined");
    // A question without an answer adopts the source's, mark and all.
    bob.ok(&["task", "merge", "-o", "-i", "dev:port", "home:pair"]);
    let question = bob.question("dev:port");
    assert_eq!(question["state"], "declined", "{question}");
    assert_eq!(question["answer"]["text"], "Run `bob pair`.");
}
