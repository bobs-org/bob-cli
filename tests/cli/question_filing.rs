//! `bob questions file` and `bob questions check`. The contract is
//! `docs/questions.md`.

use crate::{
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

- [ ] #task Which port does it use? [type:: QUESTION] [created:: 2026-12-20] ^port
- [/] #task How do I pair the #gateway? [type:: QUESTION] [created:: 2026-12-19] ^pair
\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair` on \\#athena.
\t\t- Pairing is per device.
\t\t\t- Even phones.
\t\t- Run this:
\t\t  ```sh
\t\t  bob pair
\t\t  ```
\t- [ ] Works on the phone.
- [ ] #task Fix the build? [type:: BUILD] ^fix
- [x] #task Old question [type:: QUESTION] [completion:: 2026-11-02] ^old
\t- 🅰️ **ANSWER:** *2026-11-02 08:00* — An old answer.
- [-] #task Dropped question [type:: QUESTION] ^dropped
";

const ANSWER: &str =
    "*2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair` on \\#athena.";

pub(crate) const ALBUM: &str = "\
---
parent: \"[[root]]\"
type: \"[[album]]\"
title: Questions
emoji: ❓
record:
  noun: question
  label: Question
  dated_notes: true
  fields:
    root:
      label: Root
      description: The area or root project this question belongs to.
      values: root
      required: true
    ask:
      label: Ask
      required: true
    answer:
      label: Answer
index_facets:
  - answer
---

## Records

> [!records] 0 questions
";

const FILE: [&str; 2] = ["questions", "file"];

/// A project with one question that is answered already.
fn project(parent: &str, more: &str) -> String {
    format!(
        "---\nparent: \"[[{parent}]]\"\ntype: \"[[project]]\"\n{more}---\n\
         - [ ] #task Does it work? [type:: QUESTION] ^works\n\
         \t- 🅰️ **ANSWER:** *2026-12-21 08:00* — Yes.\n"
    )
}

/// A vault with the questions album and two areas.
fn bob(name: &str) -> Bob {
    let bob = Bob::with_config(
        &format!("file-{name}"),
        &format!("{QUESTIONS}{AGENT}types:\n  QUESTION: auto\n  BUILD: auto\n"),
    );
    bob.write("root.md", "---\ntype: \"[[root]]\"\n---\n");
    bob.write("dev.md", DEV);
    bob.write("home.md", "---\ntype: \"[[area]]\"\n---\n# Home\n");
    bob.write("question.md", ALBUM);
    bob
}

fn file(bob: &Bob, args: &[&str]) -> Value {
    bob.ok(&[&FILE, args].concat())
}

fn refuse(bob: &Bob, args: &[&str], code: &str) -> String {
    bob.refuse(None, &[&FILE, args].concat(), code, 2)
}

/// The form of a dry run, which must write nothing.
fn form(bob: &Bob, args: &[&str]) -> Value {
    let before = bob.notes();
    let report = file(bob, &[args, &["-d"]].concat());
    assert_eq!(report["dry_run"], true);
    assert_eq!(before, bob.notes());
    report["form"].clone()
}

fn records(bob: &Bob) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(bob.path("question"))
        .map(|entries| {
            entries
                .map(|entry| entry.expect("entry").file_name())
                .map(|name| name.into_string().expect("name"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn problems(bob: &Bob, exit: i32) -> Vec<Value> {
    let before = bob.notes();
    let output = bob.run_as(None, &["questions", "check", "-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(exit),
        "{}",
        format_output(&output)
    );
    assert_eq!(before, bob.notes());
    let report = parse(&output);
    let problems = report["problems"].as_array().expect("problems").clone();
    assert_eq!(report["count"], problems.len());
    problems
}

#[test]
fn filing_links_the_task_and_its_record_and_leaves_the_task_open() {
    let bob = bob("links");
    let digest = bob.digest("dev:pair");
    let report = file(&bob, &["dev:pair"]);
    assert_eq!(report["changed"], true);
    assert_eq!(report["action"], "filed");
    assert_eq!(report["dry_run"], false);
    let question = &report["question"];
    assert_eq!(question["state"], "filed");
    assert_eq!(question["lane"], "in_progress");
    let path = "question/how_do_i_pair_the_gateway.md";
    assert_eq!(question["answer"]["record"], path);
    assert_eq!(question["answer"]["digest"], digest);

    // Only the link is new on the task.
    assert_eq!(
        bob.read("dev.md"),
        DEV.replace(
            ANSWER,
            &format!(
                "{ANSWER} · [[question/how_do_i_pair_the_gateway|❓ record]]"
            ),
        )
    );
    let record = bob.read(path);
    let (head, notes) = record.split_once("## Notes\n\n").expect("notes");
    for line in [
        "title: \"How do I pair the gateway?\"\n",
        "root: \"[[dev]]\"\n",
        "ask: \"How do I pair the gateway?\"\n",
        "answer: \"Run `bob pair` on #athena.\"\n",
    ] {
        assert!(head.contains(line), "{line}\n{record}");
    }
    assert_eq!(
        notes,
        "- *2026-12-21 08:00 · 🤖 athena.k3* — Answers [[dev#^pair]].\n  \
           - Pairing is per device.\n    \
             - Even phones.\n  \
           - Run this:\n    \
             ```sh\n    \
             bob pair\n    \
             ```\n"
    );
    let album = bob.read("question.md");
    assert!(
        album.contains("[[question/how_do_i_pair_the_gateway|"),
        "{album}"
    );
    assert!(album.contains("1 question"), "{album}");

    // The album needs no repair afterwards.
    let output = bob.run_as(None, &["albums", "check", "-f", "json"]);
    let text = stdout(&output);
    for code in ["index_stale", "walk_stale"] {
        assert!(!text.contains(code), "{text}");
    }
    assert_eq!(problems(&bob, 1).len(), 1, "only the old question is left");
}

#[test]
fn filing_twice_leaves_one_record() {
    let bob = bob("twice");
    let args = [
        "dev:port",
        "-a",
        "Port 8080.",
        "-n",
        "2026-01-05: not a date.",
    ];
    assert_eq!(file(&bob, &args)["action"], "filed");
    let filed = bob.notes();
    let record = bob.read("question/which_port_does_it_use.md");
    assert!(
        record.ends_with(
            "- *2026-12-22 19:30* — Answers [[dev#^port]].\n  \
               - 2026-01-05: not a date.\n"
        ),
        "{record}"
    );
    // Tidying dates notes that start like this, but never a detail.
    let tidied = bob.ok(&["records", "tidy", "question", "-d"]);
    assert_eq!(tidied["counts"]["scanned"], 1);
    assert_eq!(tidied["changes"], json!([]));
    // The same call, and a call that names nothing, both change nothing.
    for args in [&args[..], &["dev:port"]] {
        let report = file(&bob, args);
        assert_eq!(report["action"], "unchanged");
        assert_eq!(report["changed"], false);
        assert_eq!(report["form"]["files"], json!([]));
        assert_eq!(bob.notes(), filed);
    }
    assert_eq!(records(&bob), ["which_port_does_it_use.md"]);
}

#[test]
fn a_dry_run_returns_the_whole_form() {
    let bob = bob("form");
    bob.write("loose.md", "- [ ] #task Loose? [type:: QUESTION] ^loose\n");
    bob.write("sase.md", &project("dev", "aliases: [SASE]\n"));
    bob.write("sase_goals.md", &project("sase", ""));
    bob.write("old.md", &project("dev", "status: done\n"));
    bob.write("orphan.md", &project("gone", ""));
    file(&bob, &["dev:old"]);
    file(&bob, &["sase_goals:works"]);
    let root = |name: &str, title: &str, kind: &str, area, records: usize| {
        json!({
            "link": format!("[[{name}]]"),
            "note": format!("{name}.md"),
            "title": title,
            "kind": kind,
            "area": area,
            "records": records,
        })
    };
    // Open roots only, each area followed by its projects.
    let roots = json!([
        root("asks", "asks", "area", json!("asks"), 0),
        root("dev", "Dev", "area", json!("Dev"), 1),
        root("sase", "SASE", "project", json!("Dev"), 1),
        root("home", "Home", "area", json!("Home"), 0),
        root("orphan", "orphan", "project", Value::Null, 0),
    ]);
    assert_eq!(
        form(&bob, &["loose:loose"]),
        json!({
            "ready": false,
            "missing": ["answer", "root"],
            "answer": null,
            "difference": null,
            "root": null,
            "root_problem": "the note is in no area or project — pick an \
                             area or a root project",
            "roots": roots,
            "record": {
                "action": "create",
                "title": "Loose?",
                "path": "question/loose.md",
                "taken_by": null,
                "markdown": null,
            },
            "files": [],
        })
    );

    // With nothing missing it shows exactly what the real run writes.
    let ready = form(&bob, &["dev:pair"]);
    assert_eq!(ready["ready"], true);
    assert_eq!(ready["missing"], json!([]));
    assert_eq!(
        ready["answer"],
        json!({
            "text": "Run `bob pair` on \\#athena.",
            "source": "task",
            "stamp": "2026-12-21 08:00",
            "signer": "athena.k3",
            "details": [
                {"depth": 1, "text": "Pairing is per device."},
                {"depth": 2, "text": "Even phones."},
                {"depth": 1, "text": "Run this:"},
                {"depth": 2, "text": "```sh\nbob pair\n```"},
            ],
        })
    );
    assert_eq!(
        ready["root"],
        json!({
            "link": "[[dev]]",
            "note": "dev.md",
            "title": "Dev",
            "source": "task",
        })
    );
    assert_eq!(ready["root_problem"], Value::Null);
    assert_eq!(ready["roots"], roots);
    assert_eq!(file(&bob, &["dev:pair"])["form"], ready);
    assert_eq!(
        ready["record"]["markdown"],
        bob.read("question/how_do_i_pair_the_gateway.md")
    );
    let written: Vec<&str> = ready["files"]
        .as_array()
        .expect("files")
        .iter()
        .map(|file| file["path"].as_str().expect("path"))
        .collect();
    assert_eq!(
        written,
        [
            "question/how_do_i_pair_the_gateway.md",
            "question.md",
            "question/does_it_work.md",
            "question/old_question.md",
            "dev.md"
        ]
    );
}

#[test]
fn a_real_run_says_what_is_missing() {
    let bob = bob("missing");
    bob.write("loose.md", "- [ ] #task Loose? [type:: QUESTION] ^loose\n");
    assert_eq!(form(&bob, &["dev:port"])["missing"], json!(["answer"]));
    let message = refuse(&bob, &["dev:port"], "form_incomplete");
    assert!(message.contains("--answer"), "{message}");
    assert!(!message.contains("--root"), "{message}");
    let message = refuse(&bob, &["loose:loose"], "form_incomplete");
    for part in ["--answer", "--root", "the note is in no area or project"] {
        assert!(message.contains(part), "{message}");
    }
    for (args, code) in [
        (vec!["dev:port", "-a", " "], "invalid_answer"),
        (vec!["dev:port", "-a", "a\nb"], "invalid_answer"),
        (vec!["dev:port", "-a", "a", "-T", "a\nb"], "invalid_title"),
    ] {
        refuse(&bob, &args, code);
    }
}

#[test]
fn an_answer_files_under_its_tasks_root() {
    let bob = bob("roots");
    let ask = "- [ ] #task Ask? [type:: QUESTION] ^ask\n";
    let rooted =
        "- [ ] #task Rooted? [type:: QUESTION] [root:: home] ^rooted\n";
    bob.write(
        "dev_sub.md",
        "---\nparent: \"[[dev]]\"\ntype: \"[[area]]\"\n---\n",
    );
    for (note, parent, more) in [
        ("sase", "dev", ""),
        ("sase_goals", "sase", ""),
        ("sase_blog", "sase", "root: true\n"),
        ("orphan", "gone", ""),
    ] {
        let text =
            project(parent, more).replace("Does", &format!("{note} does"));
        bob.write(&format!("{note}.md"), &format!("{text}{rooted}"));
    }
    bob.write(
        "paper.md",
        &format!(
            "---\nparent: \"[[sase_goals]]\"\ntype: \"[[ref]]\"\n---\n{ask}"
        ),
    );
    bob.write(
        "done/sase_goals_done.md",
        &format!(
            "---\nparent: \"[[sase_goals]]\"\ntype: \"[[done]]\"\n---\n{}",
            ask.replace("[ ]", "[x]").replace("Ask?", "Archived?")
        ),
    );
    for (locator, root, why) in [
        ("dev:port", "[[dev]]", "an area"),
        ("sase:works", "[[sase]]", "a top project"),
        ("sase_goals:works", "[[sase]]", "a sub-project"),
        ("sase_blog:works", "[[sase_blog]]", "a `root: true` project"),
        ("orphan:works", "[[orphan]]", "a project with no area"),
        ("sase_goals:rooted", "[[home]]", "a `[root::]` field"),
        ("paper:ask", "[[sase]]", "a note below a sub-project"),
        ("done/sase_goals_done:ask", "[[sase]]", "an archived task"),
    ] {
        let report = file(&bob, &[locator, "-a", "Yes."]);
        assert_eq!(report["action"], "filed", "{why}");
        let form = &report["form"];
        assert_eq!(form["root"]["link"], root, "{why}");
        assert_eq!(form["root"]["source"], "task", "{why}");
        let path = form["record"]["path"].as_str().expect("path");
        let record = bob.read(path);
        assert!(
            record.contains(&format!("root: \"{root}\"\n")),
            "{why}: {record}"
        );
        assert!(!record.contains("\narea:"), "{why}: {record}");
        assert_eq!(bob.question(locator)["state"], "filed", "{why}");
    }
    // Every link is one that the album accepts.
    let output = bob.run_as(None, &["records", "check", "-f", "json"]);
    let text = stdout(&output);
    assert!(!text.contains("record_root"), "{text}");
}

#[test]
fn a_question_without_a_usable_root_asks_for_one() {
    let bob = bob("inbox");
    bob.write("inbox.md", "---\ntype: \"[[area]]\"\n---\n");
    let ask = "- [ ] #task Ask? [type:: QUESTION] ^ask\n";
    let note = |parent: &str, kind: &str| {
        format!(
            "---\nparent: \"[[{parent}]]\"\ntype: \"[[{kind}]]\"\n---\n{ask}"
        )
    };
    bob.write("mac_inbox.md", &note("inbox", "area"));
    bob.write("loose.md", ask);
    for (locator, reason) in [
        ("mac_inbox:ask", "mac_inbox is an inbox note"),
        ("loose:ask", "the note is in no area or project"),
    ] {
        let form = form(&bob, &[locator]);
        assert_eq!(form["missing"], json!(["answer", "root"]));
        assert_eq!(form["root"], Value::Null);
        let problem = form["root_problem"].as_str().expect("problem");
        assert!(problem.starts_with(reason), "{problem}");
        let message = refuse(&bob, &[locator, "-a", "Yes."], "form_incomplete");
        assert!(message.contains(reason), "{message}");
        let offered = form["roots"].as_array().expect("roots");
        assert!(!offered.is_empty());
        assert!(offered.iter().all(|root| root["note"] != "mac_inbox.md"));
    }
    // A named root is all it takes, and then there is no problem to show.
    let report = file(&bob, &["mac_inbox:ask", "-a", "Yes.", "-r", "home"]);
    assert_eq!(report["form"]["root"]["source"], "input");
    assert_eq!(report["form"]["root_problem"], Value::Null);
    let record = bob.read("question/ask.md");
    assert!(record.contains("root: \"[[home]]\"\n"), "{record}");
    // Its record remembers the root from now on.
    let report = file(&bob, &["mac_inbox:ask", "-a", "No."]);
    assert_eq!(report["form"]["root"]["source"], "record");
    assert!(report["form"]["files"].to_string().contains("ask.md"));
}

#[test]
fn a_root_is_named_by_note_title_or_link() {
    let bob = bob("named");
    bob.write("sase_bob.md", &project("dev", "aliases: [SASE Bob]\n"));
    bob.write("sase_goals.md", &project("sase_bob", ""));
    for name in ["sase_bob", "sase bob", "[[sase_bob]]", "sase_bob.md"] {
        let form = form(&bob, &["dev:pair", "-r", name]);
        assert_eq!(
            form["root"],
            json!({
                "link": "[[sase_bob]]",
                "note": "sase_bob.md",
                "title": "SASE Bob",
                "source": "input",
            }),
            "{name}"
        );
    }
    bob.write("inbox.md", "---\ntype: \"[[area]]\"\n---\n");
    bob.write(
        "mac_inbox.md",
        "---\nparent: \"[[inbox]]\"\ntype: \"[[area]]\"\n---\n",
    );
    for (name, code, says) in [
        ("nowhere", "record_root_missing", "nowhere"),
        (" ", "record_root_missing", "no note is named"),
        ("mac_inbox", "record_root_inbox_forbidden", "inbox note"),
        ("root", "record_root_invalid", "vault root"),
        ("question", "record_root_invalid", "question is an album"),
        ("sase_goals", "record_root_not_root", "[[sase_bob]]"),
    ] {
        for flags in [&[][..], &["-d"]] {
            let args = [&["dev:pair", "-r", name], flags].concat();
            let message = refuse(&bob, &args, code);
            assert!(message.contains(says), "{name}: {message}");
        }
    }
    assert!(records(&bob).is_empty());
}

#[test]
fn filing_again_leaves_the_record_under_its_root() {
    let bob = bob("again");
    bob.write("sase.md", &project("dev", ""));
    let path = "question/does_it_work.md";
    let root = |bob: &Bob| {
        let record = bob.read(path);
        let line = record.lines().find(|line| line.starts_with("root:"));
        line.expect("root").to_owned()
    };
    file(&bob, &["sase:works"]);
    assert_eq!(root(&bob), "root: \"[[sase]]\"");

    // The project moves under another one, so it is no root any more.
    bob.write("home_lab.md", &project("home", ""));
    let sase = bob.read("sase.md").replace("[[dev]]", "[[home_lab]]");
    bob.write("sase.md", &sase);
    let record = bob.read(path);
    for (args, action) in [
        // Only the album's index follows the project.
        (&["sase:works"][..], "updated"),
        (&["sase:works", "-r", "sase"], "unchanged"),
    ] {
        let report = file(&bob, args);
        assert_eq!(report["action"], action, "{args:?}");
        assert_eq!(report["form"]["root"]["link"], "[[sase]]");
        assert_eq!(bob.read(path), record, "{args:?}");
    }
    assert!(bob.read("question.md").contains("1 home lab"));
    file(&bob, &["sase:works", "-a", "No."]);
    assert_eq!(root(&bob), "root: \"[[sase]]\"");

    // Only a name moves it.
    let report = file(&bob, &["sase:works", "-r", "home"]);
    assert_eq!(report["action"], "updated");
    assert_eq!(root(&bob), "root: \"[[home]]\"");
    assert_eq!(records(&bob).len(), 1);

    // A root that is gone gives way to the task's own.
    let record = bob.read(path).replace("[[home]]", "[[gone]]");
    bob.write(path, &record);
    let report = file(&bob, &["sase:works"]);
    assert_eq!(report["form"]["root"]["source"], "task");
    assert_eq!(root(&bob), "root: \"[[home_lab]]\"");
}

#[test]
fn an_edited_record_and_its_task_can_differ() {
    let bob = bob("differ");
    let path = "question/how_do_i_pair_the_gateway.md";
    file(&bob, &["dev:pair"]);
    let edited = bob.read(path).replace(
        "answer: \"Run `bob pair` on #athena.\"",
        "answer: \"Use the app.\"",
    );
    bob.write(path, &edited);
    // The record is the living copy, so the form starts from it.
    let shown = form(&bob, &["dev:pair"]);
    assert_eq!(shown["answer"]["text"], "Use the app.");
    assert_eq!(shown["answer"]["source"], "record");
    assert_eq!(shown["answer"]["signer"], Value::Null);
    assert_eq!(
        shown["difference"],
        json!({
            "task": "Run `bob pair` on \\#athena.",
            "record": "Use the app.",
        })
    );
    assert_eq!(shown["missing"], json!(["answer"]));
    assert_eq!(shown["root"]["source"], "record");
    assert_eq!(shown["record"]["action"], "update");
    let message = refuse(&bob, &["dev:pair"], "answer_differs");
    assert!(message.contains("Use the app."), "{message}");

    // Keeping the record's text makes it Bryan's answer on the task.
    let report = file(&bob, &["dev:pair", "-a", "Use the app."]);
    assert_eq!(report["action"], "updated");
    assert_eq!(bob.read(path), edited);
    assert!(bob.read("dev.md").contains(
        "**ANSWER:** *2026-12-22 19:30* — Use the app. · [[question/how_do_i_pair_the_gateway|❓ record]]\n\
         \t\t- Pairing is per device.\n"
    ));

    // Naming another root moves the record there.
    file(&bob, &["dev:pair", "-r", "home"]);
    let moved = bob.read(path);
    assert!(moved.contains("root: \"[[home]]\"\n"), "{moved}");
    assert_eq!(records(&bob).len(), 1);
}

#[test]
fn new_details_say_who_wrote_them() {
    let bob = bob("details");
    let args = ["dev:pair", "-n", "Ask #home first."];
    file(&bob, &args);
    let note = bob.read("dev.md");
    // The agent's lead stays, so the new row carries its own time.
    assert!(
        note.contains(
            "\t\t  ```\n\t\t- *2026-12-22 19:30* — Ask \\#home first.\n\t- [ ] Works"
        ),
        "{note}"
    );
    assert!(note.contains(ANSWER), "{note}");
    let record = bob.read("question/how_do_i_pair_the_gateway.md");
    assert!(
        record.ends_with(
            "    ```\n  - *2026-12-22 19:30* — Ask \\#home first.\n"
        ),
        "{record}"
    );
    assert_eq!(file(&bob, &args)["action"], "unchanged");

    // A dry run shows an update exactly as the real run writes it.
    let args = ["dev:pair", "-n", "Then the phone."];
    let shown = form(&bob, &args);
    assert_eq!(shown["record"]["action"], "update");
    assert_eq!(file(&bob, &args)["form"], shown);
    let updated = bob.read("question/how_do_i_pair_the_gateway.md");
    assert_eq!(shown["record"]["markdown"], updated);
    assert_eq!(
        updated,
        format!("{record}  - *2026-12-22 19:30* — Then the phone.\n")
    );
}

#[test]
fn a_taken_filename_needs_another_title() {
    let bob = bob("taken");
    let other = "---\ntype: \"[[record]]\"\n\
                 title: \"Which port does it use?\"\n\
                 root: \"[[dev]]\"\nask: \"Which port does it use?\"\n---\n";
    bob.write("question/which_port_does_it_use.md", other);
    let args = ["dev:port", "-a", "8080."];
    let shown = form(&bob, &args);
    assert_eq!(shown["missing"], json!(["title"]));
    assert_eq!(shown["record"]["path"], Value::Null);
    assert_eq!(
        shown["record"]["taken_by"],
        "question/which_port_does_it_use.md"
    );
    let message = refuse(&bob, &args, "title_taken");
    assert!(message.contains("--title"), "{message}");

    let titled = [&args[..], &["-T", "Bob's port"]].concat();
    let report = file(&bob, &titled);
    assert_eq!(report["form"]["record"]["path"], "question/bobs_port.md");
    let record = bob.read("question/bobs_port.md");
    assert!(
        record.contains("ask: \"Which port does it use?\"\n"),
        "{record}"
    );
    // The title belongs to the record from now on.
    assert_eq!(file(&bob, &titled)["action"], "unchanged");
    refuse(&bob, &["dev:port", "-T", "Another"], "title_fixed");
}

#[test]
fn a_record_is_found_again_after_its_link_is_lost() {
    let bob = bob("lost");
    file(&bob, &["dev:pair"]);
    // Renamed outside Obsidian, so the link on the task went stale.
    fs::rename(
        bob.path("question/how_do_i_pair_the_gateway.md"),
        bob.path("question/pairing.md"),
    )
    .expect("rename record");
    let broken = problems(&bob, 1);
    assert_eq!(broken[0]["code"], "broken_record_link");
    assert_eq!(broken[0]["lane"], "in_progress");
    let record = bob.read("question/pairing.md");
    for action in ["updated", "unchanged"] {
        assert_eq!(file(&bob, &["dev:pair"])["action"], action);
        assert_eq!(records(&bob), ["pairing.md"]);
        assert_eq!(bob.read("question/pairing.md"), record);
    }
    assert_eq!(
        bob.question("dev:pair")["answer"]["record"],
        "question/pairing.md"
    );
}

#[test]
fn expect_guards_against_an_answer_nobody_read() {
    let bob = bob("expect");
    let digest = bob.digest("dev:pair");
    let short = &digest["sha256:".len()..][..12];
    let args = |expect: &str| {
        ["dev:pair", "-a", "Mine.", "-e", expect].map(str::to_owned)
    };
    for stale in ["none", "000000000000"] {
        let args = args(stale);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let message = bob.refuse(
            None,
            &[&FILE, &args[..]].concat(),
            "digest_mismatch",
            3,
        );
        assert!(message.contains("--dry-run"), "{message}");
    }
    refuse(&bob, &["dev:pair", "-e", "abc"], "invalid_digest");
    let args = args(short);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    file(&bob, &args);
    let none = ["dev:port", "-a", "8080.", "-e", "none"];
    assert_eq!(file(&bob, &none)["action"], "filed");
}

#[test]
fn an_agent_cannot_file() {
    let bob = bob("agent");
    // A name Bob cannot read is still an agent.
    for agent in ["k3", "not a name!"] {
        for args in [&["dev:pair"][..], &["dev:pair", "-d"]] {
            let message = bob.refuse(
                Some(agent),
                &[&FILE, args].concat(),
                "agent_refused",
                2,
            );
            assert!(message.contains("bob questions answer"), "{message}");
        }
    }
}

/// The album before it had a root.
pub(crate) const TOPIC_ALBUM: &str = "\
---
parent: \"[[root]]\"
type: \"[[album]]\"
title: Questions
record:
  noun: question
  label: Question
  dated_notes: true
  fields:
    topic:
      label: Topic
      always_sets: [area]
      values:
        gateway:
          label: 📎 Gateway
          description: How devices reach Bob.
          rules:
            set:
              area: \"[[dev]]\"
      required: true
    area:
      label: Area
      values: area
      required: true
    ask:
      label: Ask
      required: true
    answer:
      label: Answer
walk_by: topic
---

## Records

> [!records] 0 questions
";

#[test]
fn an_album_that_still_has_topics_files_nothing() {
    let bob = bob("unswitched");
    bob.write("question.md", TOPIC_ALBUM);
    for args in [&["dev:pair"][..], &["dev:pair", "-d"]] {
        let before = bob.notes();
        let message = refuse(&bob, args, "question_album_invalid");
        for part in ["`topic`", "has not been switched to `root` yet"] {
            assert!(message.contains(part), "{message}");
        }
        assert_eq!(bob.notes(), before);
    }
    // `check` still names every problem, and says why no fix works.
    let output = bob.run_as(None, &["questions", "check", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1));
    let report = parse(&output);
    assert_eq!(report["problems"][0]["fix"], "bob questions file 'dev:old'");
    let warnings = report["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{report}");
    let warning = warnings[0].as_str().expect("warning");
    assert!(warning.contains("switched to `root` yet"), "{warning}");
}

#[test]
fn an_album_that_cannot_hold_an_answer_is_refused() {
    let bob = bob("album");
    // An album at the vault root always needs a root or an area.
    let area = ALBUM
        .replace(
            "    root:\n      label: Root\n",
            "    area:\n      label: Area\n",
        )
        .replace("      values: root\n", "      values: area\n");
    for (field, album) in [
        ("root", area),
        ("ask", ALBUM.replace("    ask:\n", "    prompt:\n")),
        (
            "answer",
            ALBUM
                .replace("    answer:\n", "    reply:\n")
                .replace("  - answer\n", "  - reply\n"),
        ),
    ] {
        assert_ne!(album, ALBUM, "{field}");
        bob.write("question.md", &album);
        let message =
            refuse(&bob, &["dev:pair", "-d"], "question_album_invalid");
        assert!(
            message.contains(&format!("no `{field}` field")),
            "{message}"
        );
    }
    // A broken album is refused with its error, not with its first warning.
    bob.write("question.md", &format!("{ALBUM}\n- [ ] #task Meta?\n"));
    let message = refuse(&bob, &["dev:pair", "-d"], "question_album_invalid");
    assert!(message.contains("checkbox"), "{message}");
    bob.write("question.md", "# Not an album\n");
    let message = refuse(&bob, &["dev:pair", "-d"], "question_album_invalid");
    assert!(message.contains("questions.album"), "{message}");
}

#[test]
fn only_a_question_that_counts_is_filed() {
    let bob = bob("counts");
    let answer = ["-a", "Yes."];
    for (locator, code) in [
        ("dev:dropped", "task_closed"),
        ("dev:fix", "not_a_question"),
        ("dev:gone", "task_not_found"),
        ("gone:pair", "task_not_found"),
    ] {
        refuse(&bob, &[&[locator], &answer[..]].concat(), code);
    }
    bob.write(
        "dev.md",
        &DEV.replace(
            "\t- [ ] Works",
            "\t- 🅰️ **ANSWER:** Another.\n\t- [ ] Works",
        ),
    );
    refuse(&bob, &["dev:pair"], "duplicate_answer");
    // Filing rewrites the walk line of this record, which holds a question.
    bob.write("dev.md", DEV);
    file(&bob, &["dev:old"]);
    let record = "question/old_question.md";
    bob.write(
        record,
        &format!(
            "{}\n- [ ] #task Meta? [type:: QUESTION] ^meta\n",
            bob.read(record)
        ),
    );
    let args = ["old_question:meta", "-r", "dev", "-a", "a"];
    refuse(&bob, &args, "task_in_album");
}

#[test]
fn check_lists_what_filing_can_repair() {
    let bob = bob("check");
    bob.write(
        "done/it's_done.md",
        "---\nparent: \"[[dev]]\"\ntype: \"[[done]]\"\n---\n\
         - [x] #task Archived question [type:: QUESTION] ^arch\n\
         - [x] #task Archived build [type:: BUILD] ^build\n",
    );
    // This one has no root, and another note has its filename.
    bob.write(
        "loose.md",
        "- [x] #task Loose? [type:: QUESTION] ^loose\n\
         \t- 🅰️ **ANSWER:** Yes.\n",
    );
    bob.write("question/loose.md", "# Something else\n");
    bob.write(
        "dev.md",
        &DEV.replace(
            ANSWER,
            &format!("{ANSWER} · [[question/gone|❓ record]]"),
        ),
    );
    bob.write(
        "asks.md",
        "---\ntype: \"[[area]]\"\n---\n\
         - [ ] #task Twice? [type:: QUESTION] ^twice\n\
         \t- 🅰️ **ANSWER:** Yes.\n\
         \t- 🅰️ **ANSWER:** No.\n",
    );
    let found = problems(&bob, 1);
    let facts: Vec<(&str, &str, u64, &str)> = found
        .iter()
        .map(|problem| {
            (
                problem["code"].as_str().expect("code"),
                problem["note"].as_str().expect("note"),
                problem["line"].as_u64().expect("line"),
                problem["fix"].as_str().expect("fix"),
            )
        })
        .collect();
    let editor =
        format!("${{EDITOR:-vi}} +6 '{}'", bob.path("asks.md").display());
    assert_eq!(
        facts,
        [
            ("duplicate_answer", "asks.md", 4, editor.as_str()),
            (
                "broken_record_link",
                "dev.md",
                7,
                "bob questions file 'dev:pair'"
            ),
            (
                "missing_record",
                "dev.md",
                17,
                "bob questions file 'dev:old'"
            ),
            (
                "missing_record",
                "done/it's_done.md",
                5,
                "bob questions file 'done/it'\\''s_done:arch' -a ANSWER"
            ),
            (
                "missing_record",
                "loose.md",
                1,
                "bob questions file 'loose:loose' -r ROOT -T TITLE"
            ),
        ]
    );
    let human = bob.run_as(None, &["questions", "check"]);
    assert_eq!(human.status.code(), Some(1));
    for (_, _, _, fix) in facts {
        assert!(stdout(&human).contains(fix), "{fix}\n{}", stdout(&human));
    }

    // Every printed command works once its words are filled in.
    let shell = |fix: &str| {
        let fix = fix
            .replace("ROOT", "home")
            .replace("ANSWER", "'Yes.'")
            .replace("TITLE", "'Loose end'");
        let words = std::process::Command::new("sh")
            .args(["-c", &format!("printf '%s\\n' {fix}")])
            .output()
            .expect("run sh");
        stdout(&words)
            .lines()
            .skip(1)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    for problem in found.iter().skip(1) {
        let words = shell(problem["fix"].as_str().expect("fix"));
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        assert_eq!(bob.ok(&words)["question"]["state"], "filed");
    }
    bob.write(
        "asks.md",
        &bob.read("asks.md").replace("\t- 🅰️ **ANSWER:** No.\n", ""),
    );
    assert!(problems(&bob, 0).is_empty());
    // Repairing a closed question leaves it closed.
    assert_eq!(bob.question("dev:old")["lane"], "done");

    // Without its text the answer is gone from the task, not from the record.
    bob.write(
        "dev.md",
        &bob.read("dev.md").replace("An old answer. · [[", "· [["),
    );
    let gone = problems(&bob, 1);
    assert_eq!(gone[0]["code"], "missing_record");
    let report = file(&bob, &["dev:old"]);
    assert_eq!(report["form"]["answer"]["text"], "An old answer.");
    assert_eq!(report["form"]["answer"]["source"], "record");
    assert!(problems(&bob, 0).is_empty());
}

#[test]
fn a_person_reads_the_form_and_the_result() {
    let bob = bob("human");
    bob.write("sase.md", &project("dev", "aliases: [SASE]\n"));
    bob.write("loose.md", "- [ ] #task Loose? [type:: QUESTION] ^loose\n");
    let run = |args: &[&str]| {
        let output = bob.run_as(None, &[&FILE, args].concat());
        assert_success(&output);
        stdout(&output).to_owned()
    };
    // The roots to pick from are shown only to someone who has to pick.
    let shown = run(&["loose:loose", "-d"]);
    for part in [
        "Loose?\n",
        "Roots\n  asks  asks\n  dev   Dev\n  sase  SASE · Dev\n  home  Home\n",
        "- an answer: -a TEXT\n",
        "- a root: -r ROOT (the note is in no area or project",
    ] {
        assert!(shown.contains(part), "{part}\n{shown}");
    }
    let shown = run(&["dev:port", "-d"]);
    assert!(
        shown.contains("root     Dev · [[dev]] · from the task\n"),
        "{shown}"
    );
    assert!(!shown.contains("Roots"), "{shown}");
    let args = ["dev:port", "-a", "8080."];
    let shown = run(&[&args[..], &["-d"]].concat());
    assert!(
        shown.contains("+ question/which_port_does_it_use.md\n"),
        "{shown}"
    );
    let filed = run(&args);
    assert!(filed.contains("filed the answer\n"), "{filed}");
    assert!(filed.contains("still open"), "{filed}");
    let again = run(&args);
    assert!(again.contains("nothing changed"), "{again}");
    assert!(again.contains("[[dev]] · from the record\n"), "{again}");
}

#[test]
fn without_the_block_nothing_is_filed_or_checked() {
    let bob = Bob::with_config("file-off", AGENT);
    bob.write("dev.md", DEV);
    bob.write("question.md", ALBUM);
    let args = ["dev:pair"];
    refuse(&bob, &args, "questions_off");
    refuse(&bob, &[&args[..], &["-d"]].concat(), "questions_off");
    let report = bob.ok(&["questions", "check"]);
    assert_eq!(report["enabled"], false);
    assert_eq!(report["problems"], json!([]));
    let human = bob.run_as(None, &["questions", "check"]);
    assert_success(&human);
    assert!(stdout(&human).contains("questions: block"));
}
