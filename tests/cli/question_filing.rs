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
    topic:
      label: Topic
      always_sets: [area]
      values:
        house:
          label: 🏠 House
          description: Questions about the house.
          rules:
            set:
              area: \"[[home]]\"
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
index_facets:
  - answer
---

## Records

> [!records] 0 questions
";

const FILE: [&str; 2] = ["questions", "file"];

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
    let report = file(&bob, &["dev:pair", "-t", "gateway"]);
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
        "topic: gateway\n",
        "area: \"[[dev]]\"\n",
        "ask: \"How do I pair the gateway?\"\n",
        "answer: \"Run `bob pair` on #athena.\"\n",
    ] {
        assert!(head.contains(line), "{line}\n{record}");
    }
    assert_eq!(
        notes,
        "- *2026-12-22 19:30* — Answers [[dev#^pair]].\n\
         - *2026-12-21 08:00 · 🤖 athena.k3* — Pairing is per device.\n  \
           - Even phones.\n\
         - *2026-12-21 08:00 · 🤖 athena.k3* — Run this:\n  \
           ```sh\n  \
           bob pair\n  \
           ```\n"
    );
    let album = bob.read("question.md");
    assert!(
        album.contains("[[question/how_do_i_pair_the_gateway|"),
        "{album}"
    );
    assert!(album.contains("1 question"), "{album}");

    // The album needs no repair afterwards. Track pages are not records.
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
        "-t",
        "Phone setup",
        "-D",
        "Getting Bob to work on a phone.",
    ];
    assert_eq!(file(&bob, &args)["action"], "filed");
    let filed = bob.notes();
    let record = bob.read("question/which_port_does_it_use.md");
    assert!(
        record.contains("- *2026-12-22 19:30* — 2026-01-05: not a date.\n"),
        "{record}"
    );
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
    file(&bob, &["dev:old", "-t", "house"]);
    let area = |stem: &str, title: &str| {
        json!({
            "link": format!("[[{stem}]]"),
            "note": format!("{stem}.md"),
            "title": title,
        })
    };
    // The task's own area comes first, although House was used last.
    assert_eq!(
        form(&bob, &["dev:pair"]),
        json!({
            "ready": false,
            "missing": ["topic"],
            "answer": {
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
            },
            "difference": null,
            "topic": null,
            "topics": [
                {
                    "key": "gateway",
                    "label": "📎 Gateway",
                    "description": "How devices reach Bob.",
                    "area": area("dev", "Dev"),
                    "own_area": true,
                    "records": 0,
                    "last_used": null,
                    "default": true,
                },
                {
                    "key": "house",
                    "label": "🏠 House",
                    "description": "Questions about the house.",
                    "area": area("home", "Home"),
                    "own_area": false,
                    "records": 1,
                    "last_used": "2026-12-22",
                    "default": false,
                },
            ],
            "new_topic": {
                "allowed": true,
                "area": area("dev", "Dev"),
                "reason": null,
            },
            "record": {
                "action": "create",
                "title": "How do I pair the gateway?",
                "path": "question/how_do_i_pair_the_gateway.md",
                "taken_by": null,
                "markdown": null,
            },
            "files": [],
        })
    );
    // With nothing missing it shows exactly what the real run writes.
    let args = ["dev:pair", "-t", "gateway"];
    let ready = form(&bob, &args);
    assert_eq!(ready["ready"], true);
    assert_eq!(file(&bob, &args)["form"], ready);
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
            "question/old_question.md",
            "dev.md"
        ]
    );
}

#[test]
fn a_real_run_says_what_is_missing() {
    let bob = bob("missing");
    assert_eq!(
        form(&bob, &["dev:port"])["missing"],
        json!(["answer", "topic"])
    );
    let message = refuse(&bob, &["dev:port"], "form_incomplete");
    for part in ["--answer", "--topic", "gateway, house"] {
        assert!(message.contains(part), "{message}");
    }
    let new = ["dev:port", "-a", "8080.", "-t", "Phone setup"];
    assert_eq!(form(&bob, &new)["missing"], json!(["topic_description"]));
    let message = refuse(&bob, &new, "form_incomplete");
    assert!(message.contains("--topic-description"), "{message}");
    for (args, code) in [
        (
            vec!["dev:port", "-a", " ", "-t", "gateway"],
            "invalid_answer",
        ),
        (
            vec!["dev:port", "-a", "a\nb", "-t", "gateway"],
            "invalid_answer",
        ),
        (vec!["dev:port", "-a", "a", "-t", "?!"], "invalid_topic"),
        (
            vec!["dev:port", "-a", "a", "-t", "gateway", "-T", "a\nb"],
            "invalid_title",
        ),
    ] {
        refuse(&bob, &args, code);
    }
}

#[test]
fn a_new_topic_files_under_the_questions_area() {
    let bob = bob("topic");
    bob.write(
        "sase_bob.md",
        "---\nparent: \"[[dev]]\"\ntype: \"[[project]]\"\n---\n\
         - [ ] #task Can the phone pair? [type:: QUESTION] ^phone\n",
    );
    let report = file(
        &bob,
        &[
            "sase_bob:phone",
            "-a",
            "Yes.",
            "-t",
            "Phone setup",
            "-D",
            "Getting Bob to work on a phone.",
        ],
    );
    assert_eq!(report["form"]["topic"]["new"], true);
    assert_eq!(report["form"]["topic"]["area"]["note"], "dev.md");
    let album = bob.read("question.md");
    assert!(
        album.contains(
            "        phone_setup:\n          \
             label: Phone setup\n          \
             description: Getting Bob to work on a phone.\n          \
             rules:\n            \
             set:\n              \
             area: \"[[dev]]\"\n"
        ),
        "{album}"
    );
    let record = bob.read("question/can_the_phone_pair.md");
    assert!(record.contains("area: \"[[dev]]\"\n"), "{record}");
    assert!(record.contains("Answers [[sase_bob#^phone]]."), "{record}");
    // The next question finds it by its label.
    let report = file(&bob, &["dev:port", "-a", "8080.", "-t", "phone setup"]);
    assert_eq!(report["form"]["topic"]["key"], "phone_setup");
    assert_eq!(report["form"]["topic"]["new"], false);
}

#[test]
fn an_inbox_cannot_get_a_topic() {
    let bob = bob("inbox");
    bob.write("inbox.md", "---\ntype: \"[[area]]\"\n---\n");
    let ask = "- [ ] #task Ask? [type:: QUESTION] ^ask\n";
    bob.write(
        "mac_inbox.md",
        &format!("---\nparent: \"[[inbox]]\"\ntype: \"[[area]]\"\n---\n{ask}"),
    );
    bob.write("loose.md", ask);
    for (locator, reason) in [
        ("mac_inbox:ask", "mac_inbox.md is an inbox"),
        ("loose:ask", "belongs to no area"),
    ] {
        let args = [locator, "-a", "Yes.", "-t", "New topic", "-D", "New."];
        let message = refuse(&bob, &args, "no_new_topic");
        assert!(message.contains(reason), "{message}");
        let form = form(&bob, &[locator]);
        assert_eq!(form["new_topic"]["allowed"], false);
        assert_eq!(form["new_topic"]["area"], Value::Null);
        assert!(form["topics"]
            .as_array()
            .expect("topics")
            .iter()
            .all(|topic| topic["default"] == false));
        // A topic that exists still works.
        assert_eq!(form["missing"], json!(["answer", "topic"]));
    }
    file(&bob, &["mac_inbox:ask", "-a", "Yes.", "-t", "house"]);
    assert_eq!(bob.question("mac_inbox:ask")["state"], "filed");
}

#[test]
fn an_edited_record_and_its_task_can_differ() {
    let bob = bob("differ");
    let path = "question/how_do_i_pair_the_gateway.md";
    file(&bob, &["dev:pair", "-t", "gateway"]);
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
    assert_eq!(shown["topic"]["key"], "gateway");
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

    // Another topic takes the record to that topic's area.
    file(&bob, &["dev:pair", "-t", "house"]);
    let moved = bob.read(path);
    assert!(
        moved.contains("topic: house\narea: \"[[home]]\"\n"),
        "{moved}"
    );
    assert_eq!(records(&bob).len(), 1);
}

#[test]
fn new_details_say_who_wrote_them() {
    let bob = bob("details");
    let args = ["dev:pair", "-t", "gateway", "-n", "Ask #home first."];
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
        record.ends_with("- *2026-12-22 19:30* — Ask \\#home first.\n"),
        "{record}"
    );
    assert_eq!(file(&bob, &args)["action"], "unchanged");
}

#[test]
fn a_taken_filename_needs_another_title() {
    let bob = bob("taken");
    let other = "---\ntype: \"[[record]]\"\n\
                 title: \"Which port does it use?\"\ntopic: gateway\n\
                 area: \"[[dev]]\"\nask: \"Which port does it use?\"\n---\n";
    bob.write("question/which_port_does_it_use.md", other);
    let args = ["dev:port", "-a", "8080.", "-t", "gateway"];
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
    file(&bob, &["dev:pair", "-t", "gateway"]);
    // Renamed outside Obsidian, so the link on the task went stale.
    fs::rename(
        bob.path("question/how_do_i_pair_the_gateway.md"),
        bob.path("question/pairing.md"),
    )
    .expect("rename record");
    let broken = problems(&bob, 1);
    assert_eq!(broken[0]["code"], "broken_record_link");
    assert_eq!(broken[0]["lane"], "in_progress");
    assert_eq!(file(&bob, &["dev:pair"])["action"], "updated");
    assert_eq!(records(&bob), ["pairing.md"]);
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
        ["dev:pair", "-t", "gateway", "-a", "Mine.", "-e", expect]
            .map(str::to_owned)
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
    let none = ["dev:port", "-t", "gateway", "-a", "8080.", "-e", "none"];
    assert_eq!(file(&bob, &none)["action"], "filed");
}

#[test]
fn an_agent_cannot_file() {
    let bob = bob("agent");
    // A name Bob cannot read is still an agent.
    for agent in ["k3", "not a name!"] {
        for args in [&["dev:pair", "-t", "gateway"][..], &["dev:pair", "-d"]] {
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

#[test]
fn an_album_that_cannot_hold_an_answer_is_refused() {
    let bob = bob("album");
    let schema = ALBUM
        .replace("walk_by: topic\n", "")
        .replace("index_facets:\n  - answer\n", "");
    // An album at the vault root always needs an area, so this one is not.
    let mut no_area = schema.replace("[[root]]", "[[dev]]");
    for part in [
        "    area:\n      label: Area\n      values: area\n      required: true\n",
        "      always_sets: [area]\n",
        "          rules:\n            set:\n              area: \"[[home]]\"\n",
        "          rules:\n            set:\n              area: \"[[dev]]\"\n",
    ] {
        assert!(no_area.contains(part), "{part}");
        no_area = no_area.replace(part, "");
    }
    for (field, album) in [
        ("topic", schema.replace("    topic:\n", "    subject:\n")),
        ("area", no_area),
        ("ask", schema.replace("    ask:\n", "    prompt:\n")),
        ("answer", schema.replace("    answer:\n", "    reply:\n")),
    ] {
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
    let topic = ["-t", "gateway", "-a", "Yes."];
    for (locator, code) in [
        ("dev:dropped", "task_closed"),
        ("dev:fix", "not_a_question"),
        ("dev:gone", "task_not_found"),
        ("gone:pair", "task_not_found"),
    ] {
        refuse(&bob, &[&[locator], &topic[..]].concat(), code);
    }
    bob.write(
        "dev.md",
        &DEV.replace(
            "\t- [ ] Works",
            "\t- 🅰️ **ANSWER:** Another.\n\t- [ ] Works",
        ),
    );
    refuse(&bob, &["dev:pair", "-t", "gateway"], "duplicate_answer");
    // Filing rewrites the walk line of this record, which holds a question.
    bob.write("dev.md", DEV);
    file(&bob, &["dev:old", "-t", "gateway"]);
    let record = "question/old_question.md";
    bob.write(
        record,
        &format!(
            "{}\n- [ ] #task Meta? [type:: QUESTION] ^meta\n",
            bob.read(record)
        ),
    );
    let args = ["old_question:meta", "-t", "gateway", "-a", "a"];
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
    let editor = format!(
        "${{EDITOR:-vi}} +6 '{}'",
        fs::canonicalize(bob.path("asks.md"))
            .expect("path")
            .display()
    );
    assert_eq!(
        facts,
        [
            ("duplicate_answer", "asks.md", 4, editor.as_str()),
            (
                "broken_record_link",
                "dev.md",
                7,
                "bob questions file 'dev:pair' -t TOPIC"
            ),
            (
                "missing_record",
                "dev.md",
                17,
                "bob questions file 'dev:old' -t TOPIC"
            ),
            (
                "missing_record",
                "done/it's_done.md",
                5,
                "bob questions file 'done/it'\\''s_done:arch' -a ANSWER -t TOPIC"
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
        let fix = fix.replace("TOPIC", "gateway").replace("ANSWER", "'Yes.'");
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
    let run = |args: &[&str]| {
        let output = bob.run_as(None, &[&FILE, args].concat());
        assert_success(&output);
        stdout(&output).to_owned()
    };
    let shown = run(&["dev:port", "-d"]);
    for part in [
        "Which port does it use?\n",
        "● gateway",
        "○ house",
        "a new one goes under [[dev]]",
        "- an answer: -a TEXT\n",
        "- a topic: -t TOPIC\n",
    ] {
        assert!(shown.contains(part), "{part}\n{shown}");
    }
    let args = ["dev:port", "-a", "8080.", "-t", "gateway"];
    let shown = run(&[&args[..], &["-d"]].concat());
    assert!(
        shown.contains("+ question/which_port_does_it_use.md\n"),
        "{shown}"
    );
    let filed = run(&args);
    assert!(filed.contains("filed the answer\n"), "{filed}");
    assert!(filed.contains("still open"), "{filed}");
    assert!(run(&args).contains("nothing changed"));
}

#[test]
fn without_the_block_nothing_is_filed_or_checked() {
    let bob = Bob::with_config("file-off", AGENT);
    bob.write("dev.md", DEV);
    bob.write("question.md", ALBUM);
    let args = ["dev:pair", "-t", "gateway"];
    refuse(&bob, &args, "questions_off");
    refuse(&bob, &[&args[..], &["-d"]].concat(), "questions_off");
    let report = bob.ok(&["questions", "check"]);
    assert_eq!(report["enabled"], false);
    assert_eq!(report["problems"], json!([]));
    let human = bob.run_as(None, &["questions", "check"]);
    assert_success(&human);
    assert!(stdout(&human).contains("questions: block"));
}
