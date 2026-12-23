//! `bob questions` on a server whose Mac sleeps. The claim of a question and
//! its new block ID wait in the note queue, and the answer goes straight into
//! the note. The contract is `docs/questions.md` §Writing an answer.

use std::process::Output;

use serde_json::Value;

use crate::{
    agents_queue::{
        anchor, claim, claim_dies_after, request, requests, share, text, ONE,
    },
    conflicts::items,
    note_queue::{Fleet, Host},
    question_filing::ALBUM,
    questions::{AGENT, QUESTIONS},
    support::*,
};

const GARDEN: &str = "# Garden

- [ ] #task Water the beds ^water-beds
- [ ] #task Which seeds? #agent [type:: QUESTION]
\t- Ask the shop.
";
const LOCATOR: &str = "garden.md#^which-seeds";
const ANSWER: &str =
    "\t- 🅰️ **ANSWER:** *2026-12-22 09:00 · 🤖 athena.bob-7* — Peas.\n";

fn fleet(name: &str, garden: &str) -> Fleet {
    let fleet = Fleet::enrolled(&format!("questions-{name}"));
    for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
        let config = host.root.join("config.yml");
        let text = std::fs::read_to_string(&config).unwrap();
        write_file(&config, &format!("{text}{QUESTIONS}{AGENT}"));
    }
    fleet.mac.write("root.md", "---\ntype: \"[[root]]\"\n---\n");
    for area in ["dev.md", "home.md"] {
        fleet.mac.write(area, "---\ntype: \"[[area]]\"\n---\n");
    }
    fleet.mac.write("question.md", ALBUM);
    share(&fleet, garden);
    fleet
}

fn run(host: &Host, agent: Option<&str>, args: &[&str]) -> Output {
    let head = host.head();
    let mut command =
        host.bob(&[&["questions"], args, &["-f", "json"]].concat());
    command
        .env("BOB_NOW", "2026-12-22 09:00")
        .env("TZ", "UTC")
        .env_remove("BOB_TEST_AGENT_NAME");
    if let Some(agent) = agent {
        command.env("BOB_TEST_AGENT_NAME", agent);
    }
    let output = command.output().expect("run bob questions");
    assert_eq!(host.head(), head, "bob questions never commits");
    output
}

fn parsed(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", format_output(output)))
}

fn ok(host: &Host, agent: Option<&str>, args: &[&str]) -> Value {
    let output = run(host, agent, args);
    assert_success(&output);
    parsed(&output)
}

/// A run that must say that a queued change is in the way, and write nothing.
fn pending(host: &Host, args: &[&str]) {
    let before = host.read("garden.md");
    let output = run(host, None, args);
    assert_eq!(output.status.code(), Some(1), "{args:?}");
    let report = parsed(&output);
    assert_eq!(report["error"]["code"], "note_queue_pending", "{report}");
    assert_eq!(host.read("garden.md"), before, "{args:?}");
}

fn answer(host: &Host, locator: &str) -> Value {
    ok(host, Some("bob-7"), &["answer", locator, "Peas."])
}

fn assert_no_conflict(host: &Host) {
    let report = host.conflicts();
    assert!(items(&report).is_empty(), "{report:#}");
}

#[test]
fn an_agent_answers_while_its_claim_is_queued() {
    let fleet = fleet("asleep", GARDEN);
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let anchored = anchor(athena, &request(athena, "Which seeds?"));
    assert_eq!(anchored["queued"], true);
    assert_eq!(text(&anchored, "locator"), LOCATOR);
    claim(athena, LOCATOR, "bob-7", ONE);
    assert_eq!(athena.read("garden.md"), GARDEN);

    let shown = ok(athena, None, &["list", "-t", LOCATOR]);
    assert_eq!(shown["question"]["block_id"], "which-seeds");
    assert_eq!(shown["question"]["line"], 4);
    assert_eq!(shown["question"]["state"], "unanswered");

    let answered = answer(athena, LOCATOR);
    assert_eq!(answered["action"], "answered");
    assert_eq!(answered["question"]["locator"], LOCATOR);
    assert_eq!(answered["question"]["line"], 4);
    assert_eq!(answered["question"]["state"], "answered");
    // The file has the answer, and nothing that is still queued.
    let (head, notes) = GARDEN.split_once("\t- Ask").expect("a note");
    let direct = format!("{head}{ANSWER}\t- Ask{notes}");
    assert_eq!(athena.read("garden.md"), direct);
    assert_eq!(answer(athena, LOCATOR)["action"], "unchanged");
    assert_eq!(athena.read("garden.md"), direct);

    let listed = ok(athena, None, &["list"]);
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["questions"][0]["locator"], LOCATOR);
    assert_eq!(listed["questions"][0]["lane"], "in_progress");
    assert_eq!(ok(athena, None, &["check"])["count"], 0);

    // Filing would give the task an ID of its own.
    let filing = ["file", LOCATOR, "-t", "gateway"];
    pending(athena, &filing);
    pending(athena, &["file", LOCATOR, "-t", "gateway", "-d"]);

    athena.sync();
    mac.sync();
    let made = format!(
        "# Garden

- [ ] #task Water the beds ^water-beds
- [/] #task Which seeds? [[agents/2026/bob-7|🤖 bob-7]] [type:: QUESTION] ^which-seeds
{ANSWER}\t- Ask the shop.
\t- 🛠️ **WORK LOG**
\t\t- *2026-12-22 09:00* — 🤖 bob-7 picked up
"
    );
    assert_eq!(mac.read("garden.md"), made);
    athena.sync();
    assert_eq!(athena.read("garden.md"), made);
    for host in [mac, athena] {
        assert_no_conflict(host);
    }
    assert_eq!(answer(athena, LOCATOR)["action"], "unchanged");
    assert_eq!(ok(athena, None, &filing)["action"], "filed");
}

#[test]
fn the_claimed_one_of_two_equal_questions_gets_the_answer() {
    let twin = "- [ ] #task Which seeds? #agent [type:: QUESTION]\n";
    let garden = format!("# Garden\n\n{twin}{twin}");
    let fleet = fleet("twins", &garden);
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let second = anchor(athena, &requests(athena)[1]);
    assert_eq!(second["line"], 4);
    let locator = text(&second, "locator");
    claim(athena, &locator, "bob-7", ONE);

    let answered = answer(athena, &locator);
    assert_eq!(answered["question"]["line"], 4);
    assert_eq!(athena.read("garden.md"), format!("{garden}{ANSWER}"));
    // The other one is nobody's, and still open.
    let listed = ok(athena, None, &["list"]);
    let states = listed["questions"]
        .as_array()
        .expect("questions")
        .iter()
        .map(|question| (question["line"].as_u64(), text(question, "state")))
        .collect::<Vec<_>>();
    assert_eq!(
        states,
        [
            (Some(4), "answered".to_string()),
            (Some(3), "unanswered".to_string())
        ]
    );

    athena.sync();
    mac.sync();
    assert_eq!(
        mac.read("garden.md"),
        format!(
            "# Garden\n\n{twin}\
             - [/] #task Which seeds? [[agents/2026/bob-7|🤖 bob-7]] \
             [type:: QUESTION] ^{}\n{ANSWER}\
             \t- 🛠️ **WORK LOG**\n\
             \t\t- *2026-12-22 09:00* — 🤖 bob-7 picked up\n",
            text(&second, "block_id")
        )
    );
    assert_no_conflict(mac);
    athena.sync();
    assert_eq!(answer(athena, &locator)["action"], "unchanged");
}

#[test]
fn a_held_claim_is_in_the_way_and_not_a_missing_task() {
    let twin = "- [ ] #task Which seeds? #agent [type:: QUESTION]\n";
    let fleet = fleet("held", &format!("# Garden\n\n{twin}{twin}"));
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let anchored = anchor(athena, &requests(athena)[1]);
    let locator = text(&anchored, "locator");
    claim(athena, &locator, "bob-7", ONE);
    athena.sync();
    // Nobody can tell any more which one was claimed.
    mac.write("garden.md", &format!("# Garden\n\n{twin}{twin}{twin}"));
    mac.sync();
    athena.sync();
    pending(athena, &["answer", &locator, "Peas."]);
    pending(athena, &["list", "-t", &locator]);
    pending(athena, &["file", &locator, "-a", "Peas.", "-t", "gateway"]);
    // Any of the three may be the one that gets the queued ID.
    let listed = ok(athena, None, &["list"]);
    let unnamed = text(&listed["questions"][0], "locator");
    pending(athena, &["file", &unnamed, "-a", "Peas.", "-t", "gateway"]);
}

#[test]
fn half_of_a_claim_is_undone_before_a_question_is_read_or_answered() {
    let fleet = fleet("crash", GARDEN);
    let athena = &fleet.athena;
    let locator = text(&request(athena, "Which seeds?"), "locator");
    let agent_note = athena.vault.join("agents/2026/bob-7.md");
    for files in ["1", "2"] {
        for args in [&["list"][..], &["list", "-t", &locator], &["check"]] {
            claim_dies_after(athena, files, &locator, "bob-7", ONE);
            assert!(agent_note.exists());
            ok(athena, None, args);
            assert!(!agent_note.exists(), "{args:?} after {files}");
        }
    }
    claim_dies_after(athena, "2", &locator, "bob-7", ONE);
    let answered = answer(athena, &locator);
    assert!(!agent_note.exists());
    assert_eq!(answered["question"]["block_id"], Value::Null);
    let (head, notes) = GARDEN.split_once("\t- Ask").expect("a note");
    assert_eq!(
        athena.read("garden.md"),
        format!("{head}{ANSWER}\t- Ask{notes}")
    );
}
