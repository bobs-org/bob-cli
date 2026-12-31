//! A question becomes Done only after its answer is filed: every `bob`
//! command that can finish a task refuses before filing and works after it.
//! The contract is `docs/questions.md` §Closing a question.

use crate::{
    question_filing::{ALBUM, TOPIC_ALBUM},
    questions::{parse, Bob, AGENT, QUESTIONS},
    support::*,
};
use serde_json::{json, Value};

pub(crate) const REQUIRED: &str = "question_answer_required";

pub(crate) const CONFIG: &str = "\
types:
  QUESTION: auto
  BUILD: auto
relations:
  complete_labels:
    - implemented by
  cancel_labels:
    - replaced by
    - duplicate of
  close_after_labels: [closed after]
agents:
  writer: athena
";

const DEV: &str = "\
---
type: \"[[area]]\"
---
# Dev

## Tasks

- [ ] #task Which port? [type:: QUESTION] [created:: 2026-12-20] ^port
- [/] #task How do I pair? [[agents/2026/k3|🤖 k3]] [type:: QUESTION] [created:: 2026-12-19] ^pair
\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair`.
\t\t- Pairing is per device.
- [/] #task Set up the phone [[agents/2026/k4|🤖 k4]] [created:: 2026-12-19] ^parent
\t- ![[dev#^port]]
- [ ] #task Plain work [created:: 2026-12-19] ^plain
- [ ] #task First step [id:: first] [created:: 2026-12-19] ^first
- [?] #task What comes next? [type:: QUESTION] [dependsOn:: first] [id:: next] [created:: 2026-12-19] ^next
";

pub(crate) const DAY: &str = "\
## Pomodoros
- [ ] (**1900-1925** [t:: 25m]) — QUESTION + BUILD
\t- [[dev#^pair]]
\t- [[dev#^plain]]
";

/// The same work with no Pomodoro running.
pub(crate) const IDLE_DAY: &str = "\
## Pomodoros
- [ ] ()
\t- [[dev#^pair]]
";

/// The same for `^port`, which has no answer.
const IDLE_PORT_DAY: &str = "\
## Pomodoros
- [ ] ()
\t- [[dev#^port]]
";

/// `^first` is planned, so finishing it offers the question it unblocks.
const PLANNED_DAY: &str = "\
## Pomodoros
- [ ] ()
\t- [[dev#^first]]
";

/// Returned agent work: `stem` waits for Bryan to accept `dev#^task`.
fn agent_note(stem: &str, task: &str) -> String {
    format!(
        "\
---
parent: \"[[dev]]\"
agent: {stem}
run: run-1
task: \"[[dev#^{task}]]\"
project: bob-cli
mode: manual
origin: bind
state: review
state_since: \"2026-12-22T19:05:00+00:00\"
host: athena
launched_at: \"2026-12-22T18:33:00+00:00\"
ended_at: \"2026-12-22T19:05:00+00:00\"
outcome: done
summary: Answered in Bob
evidence: 0
content: agent-authored
---
<!-- bob:agent:begin v1 -->
> [!success] ✓ Review · since 2026-12-22 19:05
> **Outcome:** done
> **Summary:** Answered in Bob

**Timeline**

- *2026-12-22 18:33* — running · picked up on athena
- *2026-12-22 19:05* — review
<!-- bob:agent:end -->

## Notes
"
    )
}

pub(crate) fn bob_with(name: &str, config: &str) -> Bob {
    let bob = Bob::with_config(&format!("close-{name}"), config);
    write_toggle_task_settings(&bob.path(""));
    bob.write("root.md", "---\ntype: \"[[root]]\"\n---\n");
    bob.write(
        "home.md",
        "---\ntype: \"[[area]]\"\n---\n# Home\n\n## Tasks\n",
    );
    bob.write("dev.md", DEV);
    bob.write("question.md", ALBUM);
    bob.write("2026/20261222.md", DAY);
    bob.write("agents/2026/k3.md", &agent_note("k3", "pair"));
    bob.write("agents/2026/k4.md", &agent_note("k4", "parent"));
    bob
}

pub(crate) fn bob(name: &str) -> Bob {
    bob_with(name, &format!("{QUESTIONS}{AGENT}{CONFIG}"))
}

/// Take `dev.md` out of every area, so that its questions have no root.
pub(crate) fn uproot(bob: &Bob) {
    let text = bob.read("dev.md");
    let loose = text.replace("type: \"[[area]]\"\n", "title: Dev\n");
    assert_ne!(loose, text);
    bob.write("dev.md", &loose);
}

/// The JSON of a run that must refuse and leave every note alone.
pub(crate) fn refused(bob: &Bob, args: &[&str], exit: i32) -> Value {
    refused_as(bob, None, args, exit)
}

pub(crate) fn refused_as(
    bob: &Bob,
    agent: Option<&str>,
    args: &[&str],
    exit: i32,
) -> Value {
    let before = bob.notes();
    let output = bob.run_as(agent, args);
    assert_eq!(
        output.status.code(),
        Some(exit),
        "{args:?}: {}",
        format_output(&output)
    );
    assert_eq!(before, bob.notes(), "{args:?} wrote something");
    let report = parse(&output);
    assert_eq!(report["ok"], false);
    report
}

/// `bob capture` with JSON output.
pub(crate) fn capture<'a>(flags: &[&'a str], draft: &'a str) -> Vec<&'a str> {
    [&["capture", "-f", "json"], flags, &["--", draft]].concat()
}

/// A capture that must succeed.
pub(crate) fn captured(bob: &Bob, draft: &str) -> Value {
    let output = bob.run_as(None, &capture(&[], draft));
    assert_success(&output);
    parse(&output)
}

/// The `question_close` object of a dry run, which must write nothing.
pub(crate) fn preview(bob: &Bob, args: &[&str]) -> Value {
    let before = bob.notes();
    let output = bob.run_as(None, args);
    assert_success(&output);
    assert_eq!(before, bob.notes(), "{args:?} wrote something");
    parse(&output)["question_close"].clone()
}

pub(crate) fn file(bob: &Bob, locator: &str) {
    bob.ok(&["questions", "file", locator, "-a", "Filed."]);
}

pub(crate) fn status(bob: &Bob, note: &str, id: &str) -> char {
    let text = bob.read(note);
    let line = text
        .lines()
        .find(|line| {
            line.contains("#task") && line.ends_with(&format!("^{id}"))
        })
        .unwrap_or_else(|| panic!("no ^{id} in {note}:\n{text}"));
    line.trim_start().chars().nth(3).expect("checkbox")
}

/// One way to finish a question.
pub(crate) struct Way {
    pub(crate) name: &'static str,
    pub(crate) args: Vec<&'static str>,
    /// The flag that previews it, for commands that have one.
    dry_run: Option<&'static str>,
    pub(crate) exit: i32,
    pub(crate) day: &'static str,
    /// The question it would finish.
    pub(crate) id: &'static str,
    title: &'static str,
}

pub(crate) fn ways() -> Vec<Way> {
    let capture = |name, flags: &[&'static str], draft, id, title| Way {
        name,
        args: capture(flags, draft),
        dry_run: Some("-d"),
        exit: 1,
        day: DAY,
        id,
        title,
    };
    let pair = "How do I pair?";
    let port = "Which port?";
    vec![
        // It would file the answer that `pair` has.
        capture("toggle", &[], "!dev:port", "port", port),
        capture("counted", &[], "x!1", "pair", pair),
        capture("sized", &[], "5x!1", "pair", pair),
        capture("wildcard", &[], "x!", "pair", pair),
        capture(
            "relation",
            &[],
            "@dev+pair ~dev:plain|\"implemented by\"",
            "pair",
            pair,
        ),
        capture("subtask", &[], "!dev:parent", "port", port),
        Way {
            day: IDLE_PORT_DAY,
            ..capture("took", &["-T", "1"], "!dev:port", "port", port)
        },
        Way {
            day: IDLE_DAY,
            ..capture("past", &[], "x==!1", "pair", pair)
        },
        Way {
            day: PLANNED_DAY,
            ..capture(
                "offer",
                &["-x", "1"],
                "!dev:first",
                "next",
                "What comes next?",
            )
        },
        Way {
            name: "relate",
            args: vec![
                "task",
                "relate",
                "dev:pair",
                "-t",
                "dev:plain",
                "-l",
                "implemented by",
                "-f",
                "json",
            ],
            dry_run: Some("-d"),
            exit: 1,
            day: DAY,
            id: "pair",
            title: pair,
        },
        Way {
            name: "accept",
            args: vec!["agents", "accept", "-a", "k3", "-f", "json"],
            dry_run: None,
            exit: 2,
            day: DAY,
            id: "pair",
            title: pair,
        },
        Way {
            name: "accept-subtask",
            args: vec!["agents", "accept", "-a", "k4", "-f", "json"],
            dry_run: None,
            exit: 2,
            day: DAY,
            id: "port",
            title: port,
        },
    ]
}

#[test]
fn every_way_to_finish_a_question_waits_for_its_answer() {
    for way in ways() {
        let bob = bob(way.name);
        bob.write("2026/20261222.md", way.day);
        let locator = format!("dev:{}", way.id);
        if let Some(flag) = way.dry_run {
            let mut args = way.args.clone();
            args.insert(if args[0] == "capture" { 1 } else { 2 }, flag);
            let report = preview(&bob, &args);
            let form = bob.ok(&["questions", "file", &locator, "-d"]);
            assert_eq!(report["form"], form["form"], "{}", way.name);
            assert_eq!(report["form_error"], Value::Null, "{}", way.name);
            let questions = report["questions"].as_array().expect("questions");
            assert_eq!(questions.len(), 1, "{}: {report}", way.name);
            assert_eq!(questions[0]["title"], way.title, "{}", way.name);
        }

        let report = refused(&bob, &way.args, way.exit);
        // `bob capture` keeps its code and message at the top level.
        let (code, message) = match &report["error"] {
            Value::String(message) => (&report["code"], message.as_str()),
            error => (&error["code"], error["message"].as_str().expect("text")),
        };
        assert_eq!(code, REQUIRED, "{}: {report}", way.name);
        assert!(
            message.contains(&format!("{} (dev.md)", way.title))
                && message.contains(&format!("bob questions file '{locator}'")),
            "{}: {message}",
            way.name
        );

        file(&bob, &locator);
        let output = bob.run_as(None, &way.args);
        assert_success(&output);
        assert!(parse(&output)["question_close"].is_null(), "{}", way.name);
        assert_eq!(status(&bob, "dev.md", way.id), 'x', "{}", way.name);
        assert_eq!(bob.ok(&["questions", "check"])["count"], 0, "{}", way.name);
    }
}

#[test]
fn a_refusal_describes_the_question_as_it_is_now() {
    let bob = bob("report");
    uproot(&bob);
    let report = refused(&bob, &capture(&[], "!dev:pair"), 1);
    let close = &report["question_close"];
    let mut expected = bob.question("dev:pair");
    expected["fix"] = json!("bob questions file 'dev:pair' -r ROOT");
    assert_eq!(close["questions"], json!([expected]));
    assert_eq!(expected["lane"], "in_progress");
    assert_eq!(close["form"]["missing"], json!(["root"]));
    assert_eq!(
        report["error"],
        "a question becomes Done only after its answer is filed or its \
         record is declined; do that first, or cancel the question\n  \
         How do I pair? (dev.md) has an answer that is not filed: \
         bob questions file 'dev:pair' -r ROOT\n  \
         or add to the draft, under `!dev:pair`:\n    \
         - root:: ROOT\n  \
         root: the note is in no area or project — pick an area or a root \
         project\n  \
         or close it without a record: add `- record:: no` under `!dev:pair`"
    );
}

/// A command asks for just what the question misses, so it runs as printed.
#[test]
fn a_refusal_prints_a_command_that_works() {
    let accept = ["agents", "accept", "-a", "k3", "-f", "json"];
    let draft = capture(&[], "!dev:port");
    let taken = |bob: &Bob| {
        bob.write("question/how_do_i_pair.md", "# Something else\n");
    };
    let keep = |_: &Bob| {};
    let cases: [(&str, fn(&Bob), &[&str], i32, &str); 5] = [
        ("answer", keep, &draft, 1, "'dev:port' -a ANSWER"),
        ("both", uproot, &draft, 1, "'dev:port' -a ANSWER -r ROOT"),
        ("nothing", keep, &accept, 2, "'dev:pair'"),
        ("root", uproot, &accept, 2, "'dev:pair' -r ROOT"),
        ("title", taken, &accept, 2, "'dev:pair' -T TITLE"),
    ];
    for (name, change, args, exit, wanted) in cases {
        let bob = bob(&format!("command-{name}"));
        change(&bob);
        let report = refused(&bob, args, exit).to_string();
        let command = format!("bob questions file {wanted}");
        assert!(
            ["\"", "\\n"]
                .iter()
                .any(|end| report.contains(&format!("{command}{end}"))),
            "{name}: {report}"
        );
        let words: Vec<&str> = wanted
            .split(' ')
            .map(|word| match word.trim_matches('\'') {
                "ANSWER" => "Yes.",
                "ROOT" => "home",
                "TITLE" => "Pairing",
                word => word,
            })
            .collect();
        bob.ok(&[&["questions", "file"], &words[..]].concat());
        assert_success(&bob.run_as(None, args));
    }
}

/// Filing waits for the album to switch, and the refusal says so.
#[test]
fn an_album_that_still_has_topics_leaves_the_question_open() {
    let bob = bob("unswitched");
    bob.write("question.md", TOPIC_ALBUM);
    let report = refused(&bob, &capture(&[], "!dev:pair"), 1);
    assert_eq!(report["code"], REQUIRED);
    let close = &report["question_close"];
    assert_eq!(close["form_error"]["code"], "question_album_invalid");
    assert!(close["form"].is_null() && close["draft_edit"].is_null());
    let message = report["error"].as_str().expect("message");
    assert!(
        message.contains("has not been switched to `root` yet"),
        "{message}"
    );
    assert_eq!(bob.question("dev:pair")["state"], "answered");
    captured(&bob, "!dev:plain");
}

#[test]
fn a_draft_that_finishes_several_questions_names_them_all() {
    let bob = bob("several");
    let draft = "!dev:pair\n\n!dev:parent";
    let report = preview(&bob, &capture(&["-d"], draft));
    assert_eq!(report["questions"].as_array().expect("questions").len(), 2);
    assert!(report["form"].is_null() && report["form_error"].is_null());

    let message = |report: Value| {
        assert_eq!(report["code"], REQUIRED);
        report["error"].as_str().expect("message").to_owned()
    };
    let both = message(refused(&bob, &capture(&[], draft), 1));
    assert!(both.starts_with("2 questions become Done only"), "{both}");
    assert!(both.contains("How do I pair? (dev.md)"), "{both}");
    assert!(
        both.contains(
            "Which port? (dev.md) has no answer: \
             bob questions file 'dev:port' -a ANSWER"
        ),
        "{both}"
    );

    // One filed answer is not enough for the whole draft.
    file(&bob, "dev:pair");
    let one = message(refused(&bob, &capture(&[], draft), 1));
    assert!(!one.contains("How do I pair?"), "{one}");
    file(&bob, "dev:port");
    captured(&bob, draft);
}

#[test]
fn a_person_sees_the_question_in_a_dry_run() {
    let bob = bob("human");
    let output = bob.run_as(None, &["capture", "-d", "!dev:port"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(
        text.contains("❓  a question becomes Done only")
            && text.contains("bob questions file 'dev:port' -a ANSWER"),
        "{text}"
    );
}

#[test]
fn moving_a_question_first_does_not_free_it() {
    let bob = bob("move");
    // `^ask` is a question only because of the note it starts in.
    let draft = "@asks+ask > @home\n\n!home:ask";
    let report = refused(&bob, &capture(&[], draft), 1);
    assert_eq!(report["code"], REQUIRED);
    let question = &report["question_close"]["questions"][0];
    assert_eq!(question["note"], "asks.md");
    assert_eq!(question["title"], "What is next");
    file(&bob, "asks:ask");
    captured(&bob, draft);
    assert_eq!(status(&bob, "home.md", "ask"), 'x');
}

/// `^ask` with a subtask that is a question too, and one that is not.
const MOVABLE: &str = "\
---
type: \"[[area]]\"
task_type: QUESTION
---
## Tasks

- [ ] #task What is next [created:: 2026-12-22] ^ask
  - [ ] #task Which one? ^which
  - [ ] #task Buy it [type:: BUILD] ^buy
";

/// Both commands that move a task from `asks.md` to `note`.
fn moves(note: &str) -> [(&'static str, Vec<String>); 2] {
    let owned =
        |args: &[&str]| args.iter().map(|arg| arg.to_string()).collect();
    let draft = format!("@asks+ask > @{note}");
    [
        (
            "task-move",
            owned(&[
                "task", "move", "asks", note, "-b", "ask", "-o", "-f", "json",
            ]),
        ),
        ("capture", owned(&capture(&[], &draft))),
    ]
}

fn run_move(bob: &Bob, args: &[String]) {
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    assert_success(&bob.run_as(None, &args));
}

/// The `#task` lines in `note`, without the review date a capture adds.
fn task_lines(bob: &Bob, note: &str) -> Vec<String> {
    bob.read(note)
        .replace(" [fresh:: 2026-12-22]", "")
        .lines()
        .filter(|line| line.contains("#task"))
        .map(|line| line.trim_start().to_string())
        .collect()
}

#[test]
fn a_question_moved_in_an_earlier_run_stays_a_question() {
    for (name, args) in moves("home") {
        let bob = bob(&format!("moved-{name}"));
        bob.write("asks.md", MOVABLE);
        run_move(&bob, &args);
        assert_eq!(
            task_lines(&bob, "home.md"),
            [
                "- [ ] #task What is next [type:: QUESTION] [created:: 2026-12-22] ^ask",
                "- [ ] #task Which one? [type:: QUESTION] ^which",
                "- [ ] #task Buy it [type:: BUILD] ^buy",
            ],
            "{name}"
        );
        // The task with its own type was never a question.
        captured(&bob, "!home:buy");
        for id in ["which", "ask"] {
            let close = format!("!home:{id}");
            let report = refused(&bob, &capture(&[], &close), 1);
            assert_eq!(report["code"], REQUIRED, "{name}: {report}");
            let question = &report["question_close"]["questions"][0];
            assert_eq!(question["note"], "home.md", "{name}");
            file(&bob, &format!("home:{id}"));
            captured(&bob, &close);
            assert_eq!(status(&bob, "home.md", id), 'x', "{name}");
        }
        assert_eq!(bob.ok(&["questions", "check"])["count"], 0, "{name}");
    }
}

#[test]
fn a_move_writes_no_type_the_new_note_already_gives() {
    for (name, args) in moves("more") {
        let bob = bob(&format!("moved-same-{name}"));
        bob.write("asks.md", MOVABLE);
        bob.write(
            "more.md",
            "---\ntype: \"[[area]]\"\ntask_type: QUESTION\n---\n## Tasks\n",
        );
        let before = task_lines(&bob, "asks.md");
        run_move(&bob, &args);
        assert_eq!(task_lines(&bob, "more.md"), before, "{name}");
        refused(&bob, &capture(&[], "!more:ask"), 1);
    }
}

#[test]
fn a_moved_question_keeps_its_place_in_todays_pomodoros() {
    const DAY: &str = "\
## Pomodoros
- [ ] () — QUESTION
\t- [[asks#^ask]]
- [ ] () — BUILD
";
    let config = format!("{QUESTIONS}{AGENT}{CONFIG}");
    for (config, name, kept) in
        [(config.as_str(), "on", true), (CONFIG, "off", false)]
    {
        for (way, args) in moves("work") {
            let bob = bob_with(&format!("place-{name}-{way}"), config);
            bob.write("asks.md", MOVABLE);
            bob.write(
                "work.md",
                "---\ntype: \"[[area]]\"\ntask_type: BUILD\n---\n## Tasks\n",
            );
            bob.write("2026/20261222.md", DAY);
            run_move(&bob, &args);
            let day = bob.read("2026/20261222.md");
            assert!(day.contains("[[work#^ask"), "{way}: {day}");
            assert_eq!(
                day.replace("[[work#^ask]]", "[[asks#^ask]]") == DAY,
                kept,
                "{way} with questions {name}: {day}"
            );
            // Without a `questions:` block the task takes the new note's type.
            let task = task_lines(&bob, "work.md")[0].clone();
            assert_eq!(task.contains("[type:: QUESTION]"), kept, "{task}");
        }
    }
}

#[test]
fn a_question_that_is_not_saved_yet_cannot_be_finished() {
    let bob = bob("new");
    for draft in [
        "Is it new? #question @dev:fresh\n\n!dev:fresh",
        "@dev:plain #question\n\n!dev:plain",
    ] {
        let report = refused(&bob, &capture(&[], draft), 1);
        assert_eq!(report["code"], REQUIRED, "{report}");
        let message = report["error"].as_str().expect("message");
        assert!(message.contains("save it open"), "{message}");
        let close = &report["question_close"];
        assert!(close["questions"][0]["fix"].is_null(), "{close}");
        assert!(close["form"].is_null(), "{close}");
        assert_eq!(close["form_error"]["code"], "question_not_saved");
    }
}

#[test]
fn an_answer_that_counts_twice_must_be_sorted_out_first() {
    let bob = bob("duplicate");
    let second = "\t- 🅰️ **ANSWER:** *2026-12-21 09:00* — No, wait.\n";
    let text = bob.read("dev.md");
    let at = text.find("- [/] #task Set up").expect("next task");
    bob.write("dev.md", &format!("{}{second}{}", &text[..at], &text[at..]));
    let report = refused(&bob, &capture(&[], "!dev:pair"), 1);
    let message = report["error"].as_str().expect("message");
    assert!(
        message.contains("more than one answer; keep one: $"),
        "{message}"
    );
    assert_eq!(
        report["question_close"]["form_error"]["code"],
        "duplicate_answer"
    );
}

#[test]
fn an_agent_gets_no_form() {
    let bob = bob("agent");
    let output = bob.run_as(Some("athena.k3"), &capture(&["-d"], "!dev:pair"));
    assert_success(&output);
    let close = parse(&output)["question_close"].clone();
    assert!(close["form"].is_null());
    assert_eq!(close["form_error"]["code"], "agent_refused");
    let report =
        refused_as(&bob, Some("athena.k3"), &capture(&[], "!dev:pair"), 1);
    assert_eq!(report["code"], REQUIRED);
}

#[test]
fn a_question_that_no_longer_matters_needs_no_answer() {
    for (name, draft) in [
        ("cancel", "@dev+pair ~dev:plain|\"replaced by\""),
        ("duplicate", "@dev+pair ~dev:plain|\"duplicate of\""),
        ("merge", "@dev+pair > @dev+plain"),
    ] {
        let bob = bob(name);
        let report = captured(&bob, draft);
        assert!(report["question_close"].is_null());
        assert_eq!(status(&bob, "dev.md", "pair"), '-', "{name}");
        let text = bob.read("dev.md");
        let row = "\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair`.\n";
        assert!(text.contains(row), "{name}: {text}");
    }
}

#[test]
fn a_filed_question_closes_again_after_it_is_reopened() {
    let bob = bob("reopen");
    file(&bob, "dev:port");
    captured(&bob, "!dev:port");
    let text = bob
        .read("dev.md")
        .replace("- [x] #task Which port?", "- [/] #task Which port?");
    bob.write("dev.md", &text);
    captured(&bob, "!dev:port");
    assert_eq!(status(&bob, "dev.md", "port"), 'x');
}

#[test]
fn an_explicit_type_change_ends_the_question() {
    let bob = bob("retype");
    captured(&bob, "@dev:pair #build\n\n!dev:pair");
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');
}

#[test]
fn a_broken_album_name_does_not_open_the_door() {
    let bob = bob_with(
        "broken",
        &format!("questions:\n  type: QUESTION\n{AGENT}{CONFIG}"),
    );
    let report = refused(&bob, &capture(&[], "!dev:pair"), 1);
    assert_eq!(report["code"], REQUIRED);
    let message = report["error"].as_str().expect("message");
    assert!(message.contains("questions.album"), "{message}");
    assert_eq!(
        report["question_close"]["form_error"]["code"],
        "config_invalid"
    );
    captured(&bob, "!dev:plain");
}

#[test]
fn without_the_block_every_way_works_as_before() {
    for way in ways() {
        let bob =
            bob_with(&format!("off-{}", way.name), &format!("{AGENT}{CONFIG}"));
        bob.write("2026/20261222.md", way.day);
        let output = bob.run_as(None, &way.args);
        assert_success(&output);
        assert!(!stdout(&output).contains("question_close"), "{}", way.name);
        assert_eq!(status(&bob, "dev.md", way.id), 'x', "{}", way.name);
    }
}

fn task_line(bob: &Bob, note: &str, id: &str) -> String {
    let text = bob.read(note);
    text.lines()
        .find(|line| {
            line.contains("#task") && line.ends_with(&format!("^{id}"))
        })
        .unwrap_or_else(|| panic!("no ^{id} in {note}:\n{text}"))
        .to_string()
}

fn closed_at_field(line: &str) -> Option<&str> {
    let start = line.find("[closed_at:: ")?;
    let end = line[start..]
        .find(']')
        .map(|offset| start + offset + 1)
        .unwrap_or_else(|| panic!("unterminated closed_at in: {line}"));
    Some(&line[start..end])
}

#[test]
fn a_report_waiting_on_a_question_finishes_with_it() {
    let write_report = |bob: &Bob, id: &str| -> String {
        let note = format!(
            "---\ntype: \"[[area]]\"\n---\n# Home\n\n## Tasks\n\n\
             - [ ] #task #ref [[ref/chat/report|Report]] [created:: 2026-12-20] ^ref-report\n\
             \t- 🪢 **LINKS:** closed after [[dev#^{id}]]\n"
        );
        bob.write("home.md", &note);
        note
    };

    for way in ways() {
        let bob = bob(&format!("report-{}", way.name));
        bob.write("2026/20261222.md", way.day);
        let report_note = write_report(&bob, way.id);
        let locator = format!("dev:{}", way.id);

        refused(&bob, &way.args, way.exit);
        assert_eq!(bob.read("home.md"), report_note, "{}", way.name);

        file(&bob, &locator);
        assert_eq!(status(&bob, "home.md", "ref-report"), ' ', "{}", way.name);
        assert_eq!(bob.read("home.md"), report_note, "{}", way.name);

        let output = bob.run_as(None, &way.args);
        assert_success(&output);
        assert_eq!(status(&bob, "dev.md", way.id), 'x', "{}", way.name);
        assert_eq!(status(&bob, "home.md", "ref-report"), 'x', "{}", way.name);
        let question_line = task_line(&bob, "dev.md", way.id);
        let report_line = task_line(&bob, "home.md", "ref-report");
        let question_closed = closed_at_field(&question_line);
        assert_eq!(
            question_closed.is_some(),
            way.name != "past",
            "{}: {question_line}",
            way.name
        );
        let expected_closed =
            question_closed.unwrap_or("[closed_at:: 2026-12-22T19:30]");
        assert_eq!(
            closed_at_field(&report_line),
            Some(expected_closed),
            "{}: {report_line}",
            way.name
        );
    }

    let bob = bob("report-bare-close");
    write_report(&bob, "pair");
    let result = captured(&bob, "!dev:pair");
    assert_eq!(result["question_filed"]["action"], "filed", "{result}");
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');
    assert_eq!(status(&bob, "home.md", "ref-report"), 'x');
    let question_line = task_line(&bob, "dev.md", "pair");
    let report_line = task_line(&bob, "home.md", "ref-report");
    let question_closed = closed_at_field(&question_line);
    assert!(question_closed.is_some(), "{question_line}");
    assert_eq!(
        closed_at_field(&report_line),
        question_closed,
        "{report_line}"
    );
    assert_eq!(bob.ok(&["questions", "check"])["count"], 0);
}
