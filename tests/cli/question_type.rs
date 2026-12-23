//! A question's type survives every way a Pomodoro is named. The contract is
//! `docs/questions.md`.

use crate::support::*;
use serde_json::Value;
use std::{fs, path::PathBuf};

const NOW: &str = "2026-10-28 09:15:00";
const TYPES: &str = "types:\n  BUILD: yellow\n  FIX: blue\n  WRITE: green\n  MEET: blue\n  PLAN: blue\n  QUESTION: auto\n";
const QUESTIONS: &str = "questions:\n  type: QUESTION\n  album: question\n";
/// `^pair` is a question, `^fix` an ordinary task, and the note's own
/// default type is BUILD.
const DEV: &str = "---\ntype: \"[[area]]\"\ntask_type: BUILD\n---\n# Dev\n\n## Tasks\n\n- [ ] #task Pair the gateway? [type:: QUESTION] ^pair\n- [ ] #task Fix the build [type:: FIX] ^fix\n";
/// `^ask` is a question only because its note says so.
const ASKS: &str = "---\ntype: \"[[area]]\"\ntask_type: QUESTION\n---\n# Asks\n\n## Tasks\n\n- [ ] #task Which port ^ask\n";

struct Bob {
    temp: TempDir,
    vault: PathBuf,
    day_file: PathBuf,
}

impl Bob {
    fn new(name: &str, day: &str) -> Self {
        Self::with_config(name, day, &format!("{TYPES}{QUESTIONS}"))
    }

    fn with_config(name: &str, day: &str, config: &str) -> Self {
        let temp = TempDir::new(&format!("bob-cli-question-type-{name}"));
        let vault = temp.path().join("vault");
        let day_file = vault.join("2026/20261028.md");
        write_toggle_task_settings(&vault);
        write_file(&temp.path().join("config.yml"), config);
        write_file(&vault.join("dev.md"), DEV);
        write_file(&vault.join("asks.md"), ASKS);
        write_file(&day_file, &format!("## Pomodoros\n{day}"));
        Self {
            temp,
            vault,
            day_file,
        }
    }

    fn run(&self, args: &[&str], stdin: &str) -> std::process::Output {
        run_with_stdin(
            bob_command()
                .args(args)
                .env("BOB_DIR", &self.vault)
                .env("BOB_DAY_FILE", &self.day_file)
                .env("BOB_CONFIG_FILE", self.temp.path().join("config.yml"))
                .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
                .env("BOB_NOW", NOW),
            stdin,
        )
    }

    fn json(&self, args: &[&str], stdin: &str) -> Value {
        let output = self.run(args, stdin);
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
            panic!("parse JSON: {error}\n{}", format_output(&output))
        })
    }

    /// Dry run, then the real run, which must report the same landing.
    fn capture(&self, draft: &str) -> Value {
        let args = ["capture", "--no-clip", "-f", "json"];
        let before = (self.day(), self.note("dev.md"));
        let dry =
            self.json(&["capture", "--no-clip", "-f", "json", "-d"], draft);
        assert_eq!(before, (self.day(), self.note("dev.md")), "dry run wrote");
        let real = self.json(&args, draft);
        assert_eq!(
            dry["pomodoro_link_destination"],
            real["pomodoro_link_destination"]
        );
        real
    }

    fn name_entry(&self, headline: &str, name: &str, extra: &[&str]) -> Value {
        let day = self.day();
        let line = day
            .lines()
            .position(|line| line == headline)
            .expect("headline");
        let reference = capture_pomodoro_ref(headline, line + 1);
        let mut args = vec![
            "capture-pomodoro-name",
            "-p",
            &reference,
            "-n",
            name,
            "-f",
            "json",
        ];
        args.extend(extra);
        self.json(&args, "")
    }

    /// The day note, with the tabs bob indents by shown as two spaces.
    fn day(&self) -> String {
        fs::read_to_string(&self.day_file)
            .expect("read day")
            .replace('\t', "  ")
    }

    fn note(&self, name: &str) -> String {
        fs::read_to_string(self.vault.join(name)).expect("read note")
    }

    fn assert_day(&self, entries: &str) {
        assert_eq!(self.day(), format!("## Pomodoros\n{entries}"));
    }

    /// The `[type::]` value on the task `^id`, or `None` when it inherits.
    fn field_type(&self, note: &str, id: &str) -> Option<String> {
        let contents = self.note(note);
        let line = contents
            .lines()
            .find(|line| line.ends_with(&format!(" ^{id}")))
            .unwrap_or_else(|| panic!("no ^{id} in:\n{contents}"));
        let (_, rest) = line.split_once("[type:: ")?;
        rest.split_once(']').map(|(name, _)| name.to_string())
    }

    fn assert_pair_is_a_question(&self) {
        assert_eq!(
            self.field_type("dev.md", "pair").as_deref(),
            Some("QUESTION")
        );
    }
}

fn warnings(value: &Value) -> Vec<String> {
    value["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|warning| {
            warning
                .as_str()
                .or_else(|| warning["message"].as_str())
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

#[test]
fn a_named_link_grows_an_existing_entry() {
    let bob = Bob::new("existing", "- [ ] () — BUILD\n");
    let json = bob.capture("^dev:pair#build\n");
    assert_eq!(json["pomodoro_link_destination"]["role"], "named", "{json}");
    assert!(json.get("task_theme").is_none(), "{json}");
    bob.assert_day("- [ ] () — BUILD + QUESTION\n  - [[dev#^pair]]\n");
    bob.assert_pair_is_a_question();
}

#[test]
fn a_named_link_grows_the_entry_it_creates() {
    for (route, id, field) in
        [("dev", "pair", Some("QUESTION")), ("asks", "ask", None)]
    {
        let bob = Bob::new("created", "- [ ] () — LATER\n");
        let json = bob.capture(&format!("^{route}:{id}#build\n"));
        let destination = &json["pomodoro_link_destination"];
        assert_eq!(destination["role"], "created", "{json}");
        assert_eq!(destination["name"], "BUILD + QUESTION", "{json}");
        assert_eq!(destination["merged"]["before"], "BUILD", "{json}");
        assert_eq!(
            destination["merged"]["added"][0]["name"], "QUESTION",
            "{json}"
        );
        assert!(json.get("task_theme").is_none(), "{json}");
        let day = bob.day();
        assert!(
            day.contains(&format!(
                "- [ ] () — BUILD + QUESTION\n  - [[{route}#^{id}]]\n"
            )),
            "{day}"
        );
        // An inherited type stays inherited: no field is written.
        let after = bob.field_type(&format!("{route}.md"), id);
        assert_eq!(after.as_deref(), field, "^{id}");
    }
}

#[test]
fn starting_a_new_entry_on_a_question_keeps_the_type() {
    let bob = Bob::new("start", "- [ ] ()\n");
    bob.capture("^dev:pair=build\n");
    let day = bob.day();
    assert!(day.contains("— BUILD + QUESTION\n"), "{day}");
    bob.assert_pair_is_a_question();
}

#[test]
fn a_new_question_grows_the_entry_it_creates() {
    let bob = Bob::new("new", "- [ ] () — LATER\n");
    bob.capture("Which port #question @dev:port#build\n");
    let day = bob.day();
    assert!(day.contains("- [ ] () — BUILD + QUESTION\n"), "{day}");
    assert_eq!(
        bob.field_type("dev.md", "port").as_deref(),
        Some("QUESTION")
    );
}

/// An ordinary task still retypes to the name Bryan typed, even after a
/// question in the same draft grew that name.
#[test]
fn ordinary_tasks_retype_as_before_beside_a_question() {
    for (selector, expected) in [("plan", "PLAN"), ("write", "WRITE")] {
        for draft in [["pair", "fix"], ["fix", "pair"]] {
            let bob = Bob::new("beside", "- [ ] () — LATER\n");
            let draft = format!(
                "^dev:{}#{selector}\n\n^dev:{}#{selector}\n",
                draft[0], draft[1]
            );
            bob.json(&["capture", "--no-clip", "-f", "json"], &draft);
            let day = bob.day();
            assert!(
                day.contains(&format!("- [ ] () — {expected} + QUESTION\n")),
                "{draft}{day}"
            );
            assert_eq!(
                bob.field_type("dev.md", "fix").as_deref(),
                Some(expected),
                "{draft}"
            );
            bob.assert_pair_is_a_question();
        }
    }
}

#[test]
fn an_explicit_type_still_ends_a_question() {
    let bob = Bob::new("explicit", "- [ ] () — BUILD\n");
    bob.capture("^dev:pair #fix\n");
    assert_eq!(bob.field_type("dev.md", "pair").as_deref(), Some("FIX"));
}

#[test]
fn meet_holds_a_question_and_every_reader_accepts_the_pair() {
    for day in ["- [ ] () — MEET\n", "- [ ] () — LATER\n"] {
        let bob = Bob::new("meet", day);
        let json = bob.capture("^dev:pair#meet\n");
        assert_eq!(
            warnings(&json)
                .iter()
                .filter(|message| message.as_str()
                    == "^pair stays QUESTION under MEET · naming never changes a question's type")
                .count(),
            1,
            "{json}"
        );
        assert!(json.get("task_theme").is_none(), "{json}");
        let after = bob.day();
        assert!(
            after.contains("- [ ] () — MEET\n  - [[dev#^pair]]\n"),
            "{after}"
        );
        bob.assert_pair_is_a_question();

        let vault = bob.vault.display().to_string();
        let reconcile =
            ["task", "reconcile", "-f", "json", "-r", "0", "-b", &vault];
        let report = bob.json(&reconcile, "");
        assert_eq!(report["type_agreement"], serde_json::json!([]));
        assert_eq!(report["type_agreement_unrepaired"], serde_json::json!([]));
        assert_eq!(bob.day(), after, "reconcile leaves the pair alone");
        bob.assert_pair_is_a_question();

        let plan = bob.json(&["plan", "-f", "json"], "");
        assert!(
            !plan.to_string().contains("type_mismatch"),
            "accepted pair is no mismatch: {plan}"
        );
    }
}

#[test]
fn naming_an_entry_grows_by_its_questions_and_retypes_the_rest() {
    let children = "  - [[dev#^pair]]\n  - [[dev#^fix]]\n  - [[asks#^ask]]\n";
    let bob = Bob::new("name", &format!("- [ ] ()\n{children}"));
    let before = bob.day();
    let dry = bob.name_entry("- [ ] ()", "plan", &["-d"]);
    assert_eq!(bob.day(), before);
    let json = bob.name_entry("- [ ] ()", "plan", &[]);
    for value in [&dry, &json] {
        assert_eq!(value["name"], "PLAN + QUESTION", "{value}");
        assert_eq!(value["pomodoro"]["name"], "PLAN + QUESTION", "{value}");
        assert_eq!(value["slug"], value["pomodoro"]["slug"], "{value}");
        assert_eq!(value["merged"]["before"], "PLAN", "{value}");
        assert_eq!(value["merged"]["after"], "PLAN + QUESTION", "{value}");
        let added = value["merged"]["added"].as_array().expect("added");
        assert_eq!(added.len(), 1, "two questions add one type: {value}");
        let retyped = value["retyped"].as_array().expect("retyped");
        assert_eq!(retyped.len(), 1, "{value}");
        assert_eq!(retyped[0]["block_id"], "fix", "{value}");
        assert_eq!(retyped[0]["theme"]["name"], "PLAN", "{value}");
    }
    bob.assert_day(&format!("- [ ] () — PLAN + QUESTION\n{children}"));
    bob.assert_pair_is_a_question();
    assert_eq!(bob.field_type("dev.md", "fix").as_deref(), Some("PLAN"));
    assert_eq!(bob.note("asks.md"), ASKS);
}

#[test]
fn naming_an_entry_meet_keeps_its_questions_and_warns() {
    let bob = Bob::new("name-meet", "- [ ] ()\n  - [[dev#^pair]]\n");
    let json = bob.name_entry("- [ ] ()", "MEET", &[]);
    assert_eq!(json["name"], "MEET", "{json}");
    assert!(json.get("merged").is_none(), "{json}");
    assert!(json.get("retyped").is_none(), "{json}");
    assert_eq!(json["warnings"][0]["code"], "question_keeps_type", "{json}");
    bob.assert_day("- [ ] () — MEET\n  - [[dev#^pair]]\n");
    bob.assert_pair_is_a_question();
}

/// Without the `questions:` block QUESTION is a type like any other.
#[test]
fn without_the_block_naming_retypes_as_before() {
    let linked = Bob::with_config("off-link", "- [ ] () — LATER\n", TYPES);
    let json = linked.capture("^dev:pair#fix\n");
    assert_eq!(json["task_theme"]["action"], "set", "{json}");
    assert_eq!(linked.field_type("dev.md", "pair").as_deref(), Some("FIX"));
    assert!(linked.day().contains("- [ ] () — FIX\n"));

    let named =
        Bob::with_config("off-name", "- [ ] ()\n  - [[dev#^pair]]\n", TYPES);
    let json = named.name_entry("- [ ] ()", "FIX", &[]);
    assert_eq!(json["name"], "FIX", "{json}");
    assert_eq!(json["retyped"][0]["block_id"], "pair", "{json}");
    assert!(json.get("merged").is_none(), "{json}");
    assert_eq!(named.field_type("dev.md", "pair").as_deref(), Some("FIX"));

    let meet = Bob::with_config(
        "off-meet",
        "- [ ] () — MEET\n  - [[dev#^pair]]\n",
        TYPES,
    );
    let vault = meet.vault.display().to_string();
    let report = meet.json(
        &["task", "reconcile", "-f", "json", "-r", "0", "-b", &vault],
        "",
    );
    assert_eq!(
        report["type_agreement_unrepaired"][0]["code"], "meet_mismatch",
        "{report}"
    );
    let plan = meet.json(&["plan", "-f", "json"], "");
    assert!(plan.to_string().contains("type_mismatch"), "{plan}");
}

#[test]
fn the_question_type_cannot_be_renamed() {
    let bob = Bob::new("rename", "- [ ] () — QUESTION\n");
    for args in [
        &["types", "rename", "QUESTION", "WRITE", "-d", "-f", "json"][..],
        &[
            "types", "rename", "question", "BUILD", "-d", "--merge", "-f",
            "json",
        ],
    ] {
        let output = bob.run(args, "");
        assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
        let json: Value =
            serde_json::from_str(stdout(&output).trim()).expect("JSON");
        assert_eq!(json["code"], "config_reference", "{json}");
        assert!(
            json["message"].as_str().unwrap().contains("questions.type"),
            "{json}"
        );
    }
    let off = Bob::with_config("rename-off", "- [ ] () — QUESTION\n", TYPES);
    let json = off.json(
        &["types", "rename", "QUESTION", "WRITE", "-d", "-f", "json"],
        "",
    );
    assert_eq!(json["ok"], true, "{json}");
}

#[test]
fn a_question_type_outside_types_warns() {
    let bob = Bob::with_config(
        "undeclared",
        "- [ ] () — BUILD\n",
        &format!("types:\n  BUILD: yellow\n{QUESTIONS}"),
    );
    let json = bob.json(&["types", "list", "-f", "json"], "");
    let messages = warnings(&json);
    assert!(
        messages.iter().any(|message| message
            .starts_with("questions.type QUESTION is missing from types: in ")),
        "{json}"
    );
    let declared = Bob::new("declared", "- [ ] () — BUILD\n");
    let json = declared.json(&["types", "list", "-f", "json"], "");
    assert!(warnings(&json).is_empty(), "{json}");
}
