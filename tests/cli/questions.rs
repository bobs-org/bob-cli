//! `bob questions list|answer` and the `question` object of
//! `bob agents requests`. The contract is `docs/questions.md`.

use crate::support::*;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::PathBuf, process::Output};

pub(crate) const QUESTIONS: &str =
    "questions:\n  type: QUESTION\n  album: question\n";
pub(crate) const AGENT: &str =
    "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n";

const DEV: &str = "\
---
type: \"[[area]]\"
---
# Dev

## Tasks

- [ ] #task Which port does it use? [type:: QUESTION] [created:: 2026-12-20] ^port
- [/] #task How do I pair the #gateway? #agent [type:: QUESTION] [created_at:: 2026-12-19T09:05] [created:: 2026-12-19] ^pair
\t- ❌ **CANCEL LOG**
\t\t- *2026-12-20 10:00* — Not yet.
\t- LINKS: [[dev#^port|port]]
\t- [ ] Works on the phone.
- [ ] #task Fix the build? [type:: BUILD] [created:: 2026-12-01] ^fix
- [x] #task Old question [type:: QUESTION] [created:: 2026-11-01] [completion:: 2026-11-02] ^old
\t- 🅰️ **ANSWER:** *2026-11-02 08:00* — An old answer.
";

/// `^ask` is a question only because its note says so.
const ASKS: &str = "\
---
type: \"[[area]]\"
task_type: QUESTION
---
- [ ] #task What is next [created:: 2026-12-22] ^ask
";

const RECORD: &str =
    "---\ntype:\n  - \"[[record]]\"\n  - \"[[question]]\"\n---\n# Pair\n";

pub(crate) struct Bob {
    temp: TempDir,
}

impl Bob {
    fn new(name: &str) -> Self {
        Self::with_config(name, &format!("{QUESTIONS}{AGENT}"))
    }

    pub(crate) fn with_config(name: &str, config: &str) -> Self {
        let bob = Self {
            temp: TempDir::new(&format!("bob-cli-questions-{name}")),
        };
        write_file(&bob.temp.path().join("config.yml"), config);
        bob.write("dev.md", DEV);
        bob.write("asks.md", ASKS);
        bob
    }

    pub(crate) fn path(&self, note: &str) -> PathBuf {
        self.temp.path().join("vault").join(note)
    }

    pub(crate) fn write(&self, note: &str, contents: &str) {
        write_file(&self.path(note), contents);
    }

    pub(crate) fn read(&self, note: &str) -> String {
        fs::read_to_string(self.path(note)).expect("read note")
    }

    /// Put `text` on the clipboard. Before that, reading it is an error.
    pub(crate) fn copy(&self, text: &str) {
        let data = self.temp.path().join("clipboard.txt");
        write_file(&data, text);
        write_executable(
            &self.temp.path().join("clipboard"),
            &format!("#!/bin/sh\ncat '{}'\n", data.display()),
        );
    }

    /// Every file in the vault with its contents.
    pub(crate) fn notes(&self) -> BTreeMap<PathBuf, String> {
        let mut notes = BTreeMap::new();
        let mut folders = vec![self.path("")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).expect("read folder") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let text = fs::read_to_string(&path).expect("read note");
                    notes.insert(path, text);
                }
            }
        }
        notes
    }

    pub(crate) fn run_as(&self, agent: Option<&str>, args: &[&str]) -> Output {
        let mut command = bob_command();
        command
            .args(args)
            .env("BOB_DIR", self.temp.path().join("vault"))
            .env("BOB_CONFIG_FILE", self.temp.path().join("config.yml"))
            .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
            .env("BOB_CLIPBOARD_CMD", self.temp.path().join("clipboard"))
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                self.temp.path().join("vault.lock"),
            )
            .env("BOB_NOW", "2026-12-22 19:30")
            .env("HOSTNAME", "athena")
            .env("NO_COLOR", "1")
            .env("COLUMNS", "100")
            .env_remove("BOB_TEST_AGENT_NAME");
        if let Some(agent) = agent {
            command.env("BOB_TEST_AGENT_NAME", agent);
        }
        command.output().expect("run bob")
    }

    /// A run by Bryan that must succeed.
    pub(crate) fn ok(&self, args: &[&str]) -> Value {
        self.ok_as(None, args)
    }

    pub(crate) fn ok_as(&self, agent: Option<&str>, args: &[&str]) -> Value {
        let mut args = args.to_vec();
        args.extend(["-f", "json"]);
        let output = self.run_as(agent, &args);
        assert_success(&output);
        parse(&output)
    }

    /// A run that must refuse, say why, and leave every note alone.
    pub(crate) fn refuse(
        &self,
        agent: Option<&str>,
        args: &[&str],
        code: &str,
        exit: i32,
    ) -> String {
        let before = self.notes();
        let mut args = args.to_vec();
        args.extend(["-f", "json"]);
        let output = self.run_as(agent, &args);
        assert_eq!(
            output.status.code(),
            Some(exit),
            "{}",
            format_output(&output)
        );
        let report = parse(&output);
        assert_eq!(report["ok"], false);
        assert_eq!(report["error"]["code"], code, "{report}");
        assert_eq!(before, self.notes());
        report["error"]["message"]
            .as_str()
            .expect("message")
            .to_owned()
    }

    pub(crate) fn question(&self, locator: &str) -> Value {
        self.ok(&["questions", "-t", locator])["question"].clone()
    }

    pub(crate) fn digest(&self, locator: &str) -> String {
        self.question(locator)["answer"]["digest"]
            .as_str()
            .expect("digest")
            .to_owned()
    }

    fn request(&self, locator: &str) -> Value {
        self.ok(&["agents", "requests", "-t", locator])["request"].clone()
    }
}

pub(crate) fn parse(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("parse JSON: {error}\n{}", format_output(output))
    })
}

#[test]
fn an_agent_answer_lands_in_its_zone_and_leaves_the_task_open() {
    let bob = Bob::new("answer");
    let intent = bob.request("dev:pair")["intent_digest"].clone();
    let report = bob.ok_as(
        Some("k3"),
        &[
            "questions",
            "answer",
            "dev:pair",
            "Run `bob pair` on #athena, see [[gateway#Setup]].",
            "-n",
            "Pairing is per device.",
            "-n",
            "[ ] is not a requirement [due:: 2027-01-01] ^x",
            "-n",
            "- [ ] #task is not a task",
        ],
    );
    assert_eq!(report["changed"], true);
    assert_eq!(report["action"], "answered");
    assert_eq!(report["question"]["state"], "answered");
    assert_eq!(report["question"]["lane"], "in_progress");
    assert_eq!(report["question"]["answer"]["signer"], "athena.k3");
    assert_eq!(
        bob.read("dev.md"),
        DEV.replace(
            "Not yet.\n",
            "Not yet.\n\
             \t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Run `bob pair` on \\#athena, see [[gateway#Setup]].\n\
             \t\t- Pairing is per device.\n\
             \t\t- \\[ ] is not a requirement [due\\:\\: 2027-01-01] \\^x\n\
             \t\t- \\- [ ] \\#task is not a task\n",
        )
    );
    // The answer is not an edit to what was asked.
    assert_eq!(bob.request("dev:pair")["intent_digest"], intent);
}

#[test]
fn every_locator_a_request_takes_names_a_question() {
    for locator in [
        "dev:pair",
        "dev:^pair",
        "[[dev#^pair]]",
        "dev.md#^pair",
        "asks:ask",
    ] {
        let bob = Bob::new("locator");
        let report = bob.ok(&["questions", "answer", locator, "Yes."]);
        assert_eq!(report["action"], "answered", "{locator}");
        assert_eq!(report["question"]["answer"]["signer"], Value::Null);
    }
    // A question with no block ID is named by its stable key.
    let bob = Bob::new("stable-key");
    bob.write("dev.md", &DEV.replace(" ^port", ""));
    let key = bob.ok(&["questions"])["questions"]
        .as_array()
        .expect("questions")
        .iter()
        .find(|row| row["block_id"].is_null())
        .expect("the question without an ID")["locator"]
        .as_str()
        .expect("locator")
        .to_owned();
    assert!(key.starts_with("dev.md@"), "{key}");
    bob.ok(&["questions", "answer", &key, "8080."]);
    assert_eq!(bob.question(&key)["answer"]["text"], "8080.");
}

#[test]
fn repeating_an_answer_changes_nothing() {
    let bob = Bob::new("repeat");
    let args = [
        "questions",
        "answer",
        "dev:pair",
        "Ask #athena.",
        "-n",
        "# One",
    ];
    bob.ok_as(Some("k3"), &args);
    let written = bob.read("dev.md");
    // Again, by another agent, by Bryan, and with a digest that is now old.
    for agent in [Some("k3"), Some("other"), None] {
        let report = bob.ok_as(agent, &args);
        assert_eq!(report["changed"], false);
        assert_eq!(report["action"], "unchanged");
    }
    let mut stale = args.to_vec();
    stale.extend(["-r", "000000000000"]);
    assert_eq!(bob.ok_as(Some("k3"), &stale)["changed"], false);
    // So does sending back the text Bob printed.
    let answer = bob.question("dev:pair")["answer"].clone();
    let text = answer["text"].as_str().expect("text");
    let detail = answer["details"][0]["text"].as_str().expect("detail");
    let report = bob.ok_as(
        Some("k3"),
        &["questions", "answer", "dev:pair", text, "-n", detail],
    );
    assert_eq!(report["changed"], false);
    assert_eq!(bob.read("dev.md"), written);

    // Dropping a detail is a different answer, not a repeat.
    let message = bob.refuse(
        Some("k3"),
        &["questions", "answer", "dev:pair", "Ask #athena."],
        "answer_exists",
        2,
    );
    assert!(message.contains("--replace"), "{message}");
    assert!(
        message.contains("bob questions list -t 'dev:pair'"),
        "{message}"
    );
    // The digest is what proves the answer was read, so it is not offered.
    let digest = bob.digest("dev:pair");
    assert!(!message.contains(&digest["sha256:".len()..][..12]));
}

#[test]
fn replacing_needs_the_digest_and_keeps_the_record_link() {
    let bob = Bob::new("replace");
    let filed = DEV.replace(
        "Not yet.\n",
        "Not yet.\n\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k1* — Old. · [[question/pair|❓ record]]\n\t\t- Old detail.\n",
    );
    bob.write("dev.md", &filed);
    let digest = bob.digest("dev:pair");
    fn with(digest: &str) -> [&str; 6] {
        ["questions", "answer", "dev:pair", "New.", "-r", digest]
    }

    let message =
        bob.refuse(Some("k3"), &with("000000000000"), "digest_mismatch", 3);
    assert!(message.contains("read it again"), "{message}");
    bob.refuse(Some("k3"), &with("abc"), "invalid_digest", 2);

    // Any prefix of 12 digits is enough.
    let right = with(&digest["sha256:".len()..][..12]);
    let report = bob.ok_as(Some("k3"), &right);
    assert_eq!(report["action"], "replaced");
    assert_eq!(
        bob.read("dev.md"),
        DEV.replace(
            "Not yet.\n",
            "Not yet.\n\t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — New. · [[question/pair|❓ record]]\n",
        )
    );

    // The answer was removed after it was read.
    bob.write("dev.md", DEV);
    let message = bob.refuse(Some("k3"), &right, "digest_mismatch", 3);
    assert!(message.contains("without --replace"), "{message}");
}

#[test]
fn an_agent_never_replaces_what_bryan_wrote() {
    let bob = Bob::new("unsigned");
    bob.ok(&["questions", "answer", "dev:pair", "Mine."]);
    let digest = bob.digest("dev:pair");
    for extra in [&[][..], &["-r", digest.as_str()][..]] {
        let mut args = vec!["questions", "answer", "dev:pair", "Agent's."];
        args.extend(extra);
        let message = bob.refuse(Some("k3"), &args, "answer_unsigned", 2);
        assert!(message.contains("ask Bryan"), "{message}");
    }

    // Bryan may replace an agent's answer, once he has read it.
    bob.ok_as(Some("k3"), &["questions", "answer", "dev:port", "8080."]);
    bob.refuse(
        None,
        &["questions", "answer", "dev:port", "9090."],
        "answer_exists",
        2,
    );
    let digest = bob.digest("dev:port");
    let report =
        bob.ok(&["questions", "answer", "dev:port", "9090.", "-r", &digest]);
    assert_eq!(report["question"]["answer"]["signer"], Value::Null);

    // His edit to an agent's answer keeps the agent's name. The digest an
    // agent read before it no longer opens the answer.
    bob.ok_as(Some("k3"), &["questions", "answer", "asks:ask", "Rest."]);
    let digest = bob.digest("asks:ask");
    let edited = bob.read("asks.md").replace("Rest.", "Rest, then work.");
    bob.write("asks.md", &edited);
    bob.refuse(
        Some("k3"),
        &["questions", "answer", "asks:ask", "Work.", "-r", &digest],
        "digest_mismatch",
        3,
    );
}

#[test]
fn an_agent_with_an_unreadable_name_is_not_recorded_as_bryan() {
    let bob = Bob::new("bad-name");
    let args = ["questions", "answer", "dev:pair", "Yes."];
    let message =
        bob.refuse(Some("not a name"), &args, "agent_name_invalid", 2);
    assert!(message.contains("BOB_TEST_AGENT_NAME"), "{message}");
    assert!(!message.contains("not a name"), "{message}");
}

#[test]
fn refusals_name_the_problem_and_the_next_step() {
    let bob = Bob::new("refusals");
    let twice = DEV.replace(
        "Not yet.\n",
        "Not yet.\n\t- 🅰️ **ANSWER:** A.\n\t- 🅰️ **ANSWER:** B.\n",
    );
    let nested = ASKS.replace(
        "^ask\n",
        "^ask\n\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k1* — A.\n\t\t- [ ] #task Follow up [type:: BUILD] ^next\n",
    );
    bob.write("dev.md", &twice);
    bob.write("asks.md", &nested);
    for (args, code, words) in [
        (&["dev:old", "Yes."][..], "task_closed", "reopen it"),
        (&["dev:fix", "Yes."], "not_a_question", "QUESTION"),
        (&["dev:none", "Yes."], "task_not_found", "none"),
        (&["dev", "Yes."], "invalid_locator", "note:block-id"),
        (&["dev:pair", "Yes."], "duplicate_answer", "lines 12 and 13"),
        (&["dev:port", "  "], "invalid_answer", "empty"),
        (&["dev:port", "a\nb"], "invalid_answer", "--note"),
        (
            &["dev:port", "a", "-n", "b\nc"],
            "invalid_answer",
            "a --note",
        ),
    ] {
        let mut all = vec!["questions", "answer"];
        all.extend(args);
        let message = bob.refuse(None, &all, code, 2);
        assert!(message.contains(words), "{code}: {message}");
    }
    let digest = bob.digest("asks:ask");
    let message = bob.refuse(
        None,
        &["questions", "answer", "asks:ask", "B.", "-r", &digest],
        "answer_holds_task",
        2,
    );
    assert!(message.contains("move it out"), "{message}");

    // The human form says the same on stderr.
    let output = bob.run_as(None, &["questions", "answer", "dev:fix", "Yes."]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stdout(&output).is_empty());
    assert!(
        stderr(&output).starts_with("bob questions answer: the task at dev.md"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn an_empty_answer_bullet_is_filled_in_place() {
    let bob = Bob::new("blank");
    let blank = |body: &str| {
        DEV.replace(
            "Not yet.\n",
            &format!("Not yet.\n\t- 🅰️ **ANSWER:**{body}\n"),
        )
    };
    bob.write("dev.md", &blank(""));
    assert_eq!(bob.question("dev:pair")["state"], "unanswered");
    let report =
        bob.ok_as(Some("k3"), &["questions", "answer", "dev:pair", "Filled."]);
    assert_eq!(report["action"], "answered");
    assert_eq!(
        bob.read("dev.md"),
        blank(" *2026-12-22 19:30 · 🤖 athena.k3* — Filled.")
    );
}

#[test]
fn list_puts_answered_questions_first_then_the_longest_waiting() {
    let bob = Bob::new("list");
    bob.ok_as(
        Some("k3"),
        &["questions", "answer", "asks:ask", "Rest.", "-n", "Really."],
    );
    let report = bob.ok(&["questions"]);
    assert_eq!(report["enabled"], true);
    assert_eq!(report["count"], 3);
    assert_eq!(report["answered"], 1);
    assert_eq!(report["warnings"], json!([]));
    let rows = report["questions"].as_array().expect("questions");
    let ids: Vec<&str> = rows
        .iter()
        .map(|row| row["block_id"].as_str().expect("block ID"))
        .collect();
    // Closed questions and other types stay out.
    assert_eq!(ids, ["ask", "pair", "port"]);
    assert_eq!(rows[0]["answer"]["text"], "Rest.");
    assert_eq!(rows[0]["age_days"], 0);
    assert_eq!(
        rows[1],
        json!({
            "locator": "dev.md#^pair",
            "block_id": "pair",
            "title": "How do I pair the #gateway?",
            "note": "dev.md",
            "line": 9,
            "lane": "in_progress",
            "created": "2026-12-19T09:05",
            "age_days": 3,
            "state": "unanswered",
            "answer": null,
        })
    );

    let output = bob.run_as(None, &["questions", "list"]);
    assert_success(&output);
    assert_eq!(
        stdout(&output),
        "\
3 open questions · 1 answered
  ● answered    What is next
                → Rest. (+1 detail)
                  🤖 athena.k3 · 2026-12-22 19:30
                asks:ask · today
  ○ unanswered  How do I pair the #gateway?
                dev:pair · 3d
  ○ unanswered  Which port does it use?
                dev:port · 2d
"
    );
}

#[test]
fn one_question_shows_its_whole_answer_in_any_lane() {
    let bob = Bob::new("show");
    let old = bob.question("dev:old");
    assert_eq!(old["lane"], "done");
    assert_eq!(old["answer"]["text"], "An old answer.");
    assert_eq!(old["answer"]["signer"], Value::Null);
    assert_eq!(old["answer"]["stamp"], "2026-11-02 08:00");

    bob.ok_as(
        Some("k3"),
        &["questions", "answer", "dev:port", "8080.", "-n", "Or 9090."],
    );
    let digest = bob.digest("dev:port");
    let output = bob.run_as(None, &["questions", "-t", "dev:port"]);
    assert_success(&output);
    assert_eq!(
        stdout(&output),
        format!(
            "\
Which port does it use?
  task     dev:port
  line     dev.md:8
  lane     ready
  asked    2026-12-20 · 2d
  state    ● answered
  by       🤖 athena.k3 · 2026-12-22 19:30
  digest   {digest}
Answer
  8080.
  - Or 9090.
"
        )
    );
    bob.refuse(None, &["questions", "-t", "dev:fix"], "not_a_question", 2);
}

#[test]
fn an_archived_question_is_shown_and_takes_no_answer() {
    let bob = Bob::new("show-archived");
    bob.write(
        "done/dev_done.md",
        "\
- [x] #task Which arch does it use? [type:: QUESTION] [created:: 2026-11-01] [completion:: 2026-11-02] ^arch
\t- 🅰️ **ANSWER:** *2026-11-02 08:00* — ARM.
- [x] #task Build it [type:: BUILD] [created:: 2026-11-01] [completion:: 2026-11-02] ^built
",
    );
    let question = bob.question("done/dev_done:arch");
    assert_eq!(question["note"], "done/dev_done.md");
    assert_eq!(question["line"], 1);
    assert_eq!(question["lane"], "done");
    assert_eq!(question["answer"]["text"], "ARM.");

    let show = |locator: &str, code: &str| {
        bob.refuse(None, &["questions", "-t", locator], code, 2);
    };
    show("done/dev_done:built", "not_a_question");
    show("done/dev_done:gone", "task_not_found");
    // The list and an answer keep to the live notes.
    assert_eq!(bob.ok(&["questions"])["count"], 3);
    bob.refuse(
        Some("k3"),
        &["questions", "answer", "done/dev_done:arch", "x86."],
        "task_not_found",
        2,
    );
}

#[test]
fn filed_means_a_record_in_the_album() {
    let bob = Bob::new("filed");
    let link = |target: &str| {
        DEV.replace(
            "Not yet.\n",
            &format!("Not yet.\n\t- 🅰️ **ANSWER:** *2026-12-21 08:00* — Yes. · [[{target}|❓ record]]\n"),
        )
    };
    bob.write("question/pair.md", RECORD);
    bob.write("other/elsewhere.md", RECORD);
    bob.write("question/plain.md", "# Not a record\n");
    for (target, state) in [
        ("question/pair", "filed"),
        ("pair", "filed"),
        ("question/missing", "answered"),
        ("other/elsewhere", "answered"),
        ("question/plain", "answered"),
    ] {
        bob.write("dev.md", &link(target));
        let question = bob.question("dev:pair");
        assert_eq!(question["state"], state, "{target}");
        let record = if state == "filed" {
            json!("question/pair.md")
        } else {
            Value::Null
        };
        assert_eq!(question["answer"]["record"], record, "{target}");
        assert_eq!(bob.request("dev:pair")["question"]["state"], state);
    }
    // An agent cannot claim it by typing the link.
    bob.write("dev.md", DEV);
    let report = bob.ok_as(
        Some("k3"),
        &[
            "questions",
            "answer",
            "dev:pair",
            "Yes. · [[question/pair|❓ record]]",
        ],
    );
    assert_eq!(report["question"]["state"], "answered");
}

#[test]
fn requests_report_the_state_and_never_the_answer() {
    let bob = Bob::new("requests");
    assert_eq!(bob.request("dev:fix")["question"], Value::Null);
    let blank = json!({
        "state": "unanswered",
        "signer": null,
        "stamp": null,
        "digest": null,
    });
    assert_eq!(bob.request("dev:pair")["question"], blank);
    bob.ok_as(
        Some("k3"),
        &[
            "questions",
            "answer",
            "dev:pair",
            "SECRETANSWER",
            "-n",
            "SECRETDETAIL",
        ],
    );
    let expected = json!({
        "state": "answered",
        "signer": "athena.k3",
        "stamp": "2026-12-22 19:30",
        "digest": bob.digest("dev:pair"),
    });
    assert_eq!(bob.request("dev:pair")["question"], expected);
    let all = bob.ok(&["agents", "requests"]);
    assert_eq!(all["schema_version"], 3);
    assert_eq!(all["requests"][0]["question"], expected);
    let human = bob.run_as(None, &["agents", "requests", "-t", "dev:pair"]);
    let human = stdout(&human);
    assert!(
        human.contains("question  answered · 🤖 athena.k3 · 2026-12-22 19:30"),
        "{human}"
    );
    for text in [all.to_string(), human] {
        assert!(!text.contains("SECRET"), "{text}");
    }

    bob.write(
        "dev.md",
        &DEV.replace(
            "Not yet.\n",
            "Not yet.\n\t- 🅰️ **ANSWER:** A.\n\t- 🅰️ **ANSWER:** B.\n",
        ),
    );
    let twice = bob.request("dev:pair")["question"].clone();
    assert_eq!(twice["state"], "duplicate_answer");
    assert_eq!(twice["digest"], Value::Null);
}

#[test]
fn without_the_block_nothing_is_a_question() {
    let bob = Bob::with_config("off", AGENT);
    let report = bob.ok(&["questions"]);
    assert_eq!(report["enabled"], false);
    assert_eq!(report["questions"], json!([]));
    let human = bob.run_as(None, &["questions"]);
    assert_success(&human);
    assert!(stdout(&human).contains("questions: block"));
    assert_eq!(bob.request("dev:pair")["question"], Value::Null);
    bob.refuse(None, &["questions", "-t", "dev:pair"], "questions_off", 2);
    let message = bob.refuse(
        Some("k3"),
        &["questions", "answer", "dev:pair", "Yes."],
        "questions_off",
        2,
    );
    assert!(message.contains("docs/questions.md"), "{message}");
}

#[test]
fn a_broken_block_refuses_here_and_only_warns_in_requests() {
    let bob = Bob::with_config("broken", "questions:\n  type: QUESTION\n");
    let message = bob.refuse(None, &["questions"], "config_invalid", 2);
    assert!(message.contains("questions.album"), "{message}");
    let report = bob.ok(&["agents", "requests"]);
    assert_eq!(report["requests"][0]["question"], Value::Null);
    let warnings = report["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}
