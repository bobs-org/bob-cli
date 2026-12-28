//! `bob relations describe`: one sentence per label, and what list, rename,
//! and reverse do with it (RV11).

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::Path, path::PathBuf};

const MEANING: &str = "It starts from the other task's result.";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    cache: PathBuf,
}

/// `builds on` labels one link from A to B; nothing else is labelled.
fn fixture(name: &str) -> Fixture {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    let cache = temp.path().join("cache");
    fs::create_dir_all(&cache).unwrap();
    write_file(
        &vault.join("a.md"),
        "- [ ] Task A #task ^a\n  - 🪢 **LINKS:** builds on [[b#^b]]\n",
    );
    write_file(&vault.join("b.md"), "- [ ] Task B #task ^b\n");
    git_in(&vault, ["init", "-q"]);
    git_in(&vault, ["config", "user.email", "t@t"]);
    git_in(&vault, ["config", "user.name", "t"]);
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-qm", "init"]);
    Fixture {
        _temp: temp,
        vault,
        cache,
    }
}

impl Fixture {
    fn command(&self) -> std::process::Command {
        let mut command = bob_command();
        command
            .env("BOB_DIR", &self.vault)
            .env("NO_COLOR", "1")
            .env("XDG_CACHE_HOME", &self.cache)
            .env("HOSTNAME", "apollo")
            .env("BOB_CONFIG_FILE", self.cache.join("config.yml"))
            .env("BOB_VAULT_SYNC_LOCK_FILE", self.cache.join("bob_sync.lock"));
        command
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        self.command()
            .arg("relations")
            .args(args)
            .output()
            .expect("bob relations")
    }

    fn json(&self, args: &[&str]) -> (std::process::Output, Value) {
        let mut all = vec![args[0], "-f", "json"];
        all.extend(&args[1..]);
        let output = self.run(&all);
        let value = serde_json::from_str(stdout(&output).trim()).expect("JSON");
        (output, value)
    }

    fn describe(&self, label: &str, text: &str) -> Value {
        let (output, value) = self.json(&["describe", label, text]);
        assert_success(&output);
        value
    }

    fn row(&self, key: &str) -> Value {
        let (output, value) = self.json(&["list", "-a"]);
        assert_success(&output);
        value["labels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["key"] == key)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn journal(&self) -> String {
        fs::read_to_string(self.vault.join(".bob/relations/apollo.jsonl"))
            .unwrap_or_default()
    }

    /// A rename needs a clean journal when it runs offline.
    fn commit(&self) {
        git_in(&self.vault, ["add", "-A"]);
        git_in(&self.vault, ["commit", "-qm", "journal"]);
    }
}

fn read(vault: &Path, note: &str) -> String {
    fs::read_to_string(vault.join(note)).unwrap()
}

#[test]
fn describe_writes_one_event_and_list_shows_the_sentence() {
    let fixture = fixture("bob-cli-relations-describe");
    let before = read(&fixture.vault, "a.md");
    assert_eq!(fixture.row("builds on")["undescribed"], true);

    // Whitespace collapses, and the label keeps its spelling in the vault.
    let value = fixture.describe(
        "Builds  On:",
        "  It starts from\n the other task's   result. ",
    );
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["ok"], true);
    assert_eq!(value["label"], "builds on");
    assert_eq!(value["key"], "builds on");
    assert_eq!(value["description"], MEANING);
    assert_eq!(value["via"], "bob-cli");
    assert_eq!(value["warnings"], json!([]));
    assert!(value.get("previous_description").is_none());

    let journal = fixture.journal();
    assert_eq!(journal.lines().count(), 1, "{journal}");
    let event: Value = serde_json::from_str(journal.trim()).unwrap();
    assert_eq!(event["v"], 1);
    assert_eq!(event["kind"], "relation_label.describe");
    assert_eq!(event["key"], "builds on");
    assert_eq!(event["name"], "builds on");
    assert_eq!(event["description"], MEANING);

    let row = fixture.row("builds on");
    assert_eq!(row["description"], MEANING);
    assert!(row.get("undescribed").is_none());
    assert_eq!(row["hidden"], false);

    // Describing again replaces the sentence and prints the old one.
    let again =
        fixture.run(&["describe", "builds on", "It reuses the other task."]);
    assert_success(&again);
    assert_eq!(
        stdout(&again),
        format!(
            "🪢 Described “builds on” · It reuses the other task.\n   replaced: {MEANING}\n"
        )
    );
    assert_eq!(
        fixture.describe("builds on", MEANING)["previous_description"],
        "It reuses the other task."
    );
    assert_eq!(read(&fixture.vault, "a.md"), before, "notes never change");
}

#[test]
fn describe_refuses_unusable_input_and_writes_nothing() {
    let fixture = fixture("bob-cli-relations-describe-refusals");
    let long = "x".repeat(141);
    for (label, text, code) in [
        ("bad (label)", MEANING, "invalid_label"),
        ("💬 note", MEANING, "invalid_label"),
        ("builds on", " \n ", "invalid_description"),
        ("builds on", "bell \u{7}", "invalid_description"),
        ("builds on", long.as_str(), "invalid_description"),
        ("Recurred From", MEANING, "reserved_label"),
        ("recurred to", MEANING, "reserved_label"),
    ] {
        let (output, value) = fixture.json(&["describe", label, text]);
        assert_eq!(output.status.code(), Some(1), "{label:?} {text:?}");
        assert_eq!(value["ok"], false);
        assert_eq!(value["code"], code, "{label:?} {text:?}");
    }
    assert_eq!(fixture.run(&["describe", "see"]).status.code(), Some(2));
    assert_eq!(fixture.journal(), "");

    fixture.describe("builds on", MEANING);
    let (output, value) = fixture.json(&["describe", "BUILDS ON", MEANING]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(value["code"], "unchanged");
    assert_eq!(fixture.journal().lines().count(), 1);

    let lock = fs::File::create(fixture.cache.join("bob_sync.lock")).unwrap();
    fs2::FileExt::try_lock_exclusive(&lock).expect("hold lock");
    let (output, value) = fixture.json(&["describe", "see", "Worth a look."]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(value["code"], "lock_busy");
    assert_eq!(fixture.journal().lines().count(), 1);
}

#[test]
fn describe_accepts_long_and_dashed_sentences() {
    let fixture = fixture("bob-cli-relations-describe-edges");
    // 140 characters is the limit; past 100 it only hints.
    let long = "é".repeat(140);
    let output = fixture.run(&["describe", "see", &long]);
    assert_success(&output);
    assert!(stderr(&output).contains("140 characters"));
    assert!(stderr(&output).contains("aim for 100"));
    let aim = fixture.run(&["describe", "see", &"é".repeat(100)]);
    assert_success(&aim);
    assert_eq!(stderr(&aim), "");

    // Clients pass flags, `--`, then the label and any text at all.
    let dashed = fixture.run(&[
        "describe",
        "-f",
        "json",
        "--via",
        "test",
        "--",
        "see",
        "-n is a flag.",
    ]);
    assert_success(&dashed);
    assert_eq!(fixture.row("see")["description"], "-n is a flag.");
    assert!(fixture.journal().contains("\"via\":\"test\""));
}

#[test]
fn a_described_effect_label_is_listed_before_its_first_use() {
    let fixture = fixture("bob-cli-relations-describe-configured");
    write_file(
        &fixture.cache.join("config.yml"),
        "relations:\n  cancel_labels:\n    - Obsoleted by\n    - superseded by\n",
    );
    let (_, before) = fixture.json(&["list"]);
    // `builds on` is used; the two cancel labels have an effect.
    assert_eq!(before["counts"]["undescribed"], 3);
    assert_eq!(before["labels"].as_array().unwrap().len(), 1);
    assert_eq!(fixture.row("obsoleted by")["undescribed"], true);

    // The first description keeps the configured spelling.
    let value =
        fixture.describe("obsoleted by", "The other task made it unnecessary.");
    assert_eq!(value["label"], "Obsoleted by");

    let (_, after) = fixture.json(&["list"]);
    assert_eq!(after["counts"]["undescribed"], 2);
    let rows = after["labels"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[1]["name"], "Obsoleted by");
    assert_eq!(rows[1]["count"], 0);
    assert_eq!(rows[1]["configured"], true);
    assert_eq!(rows[1]["cancels_source"], true);
    assert_eq!(
        rows[1]["description"],
        "The other task made it unnecessary."
    );

    let human = fixture.run(&["list"]);
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains("0 hidden - 2 undescribed"), "{text}");
    assert_text_order(
        &text,
        &[
            "  builds on ",
            "    no description yet",
            "  Obsoleted by ",
            "    The other task made it unnecessary.",
        ],
    );
}

#[test]
fn chain_labels_carry_fixed_sentences_and_hidden_labels_need_none() {
    let fixture = fixture("bob-cli-relations-describe-fixed");
    write_file(
        &fixture.vault.join("c.md"),
        "- [ ] C #task ^c\n  - 🪢 **LINKS:** recurred from [[b#^b]]\n",
    );
    let row = fixture.row("recurred from");
    assert_eq!(
        row["description"],
        "The other task is its previous occurrence."
    );
    assert_success(&fixture.run(&["hide", "builds on"]));
    assert!(fixture.row("builds on").get("undescribed").is_none());
    let (_, value) = fixture.json(&["list", "-a"]);
    assert_eq!(value["counts"]["undescribed"], 0);
}

#[test]
fn an_unhidden_label_nothing_uses_leaves_the_list() {
    let fixture = fixture("bob-cli-relations-describe-unhide");
    assert_success(&fixture.run(&["hide", "old", "--allow-unused"]));
    assert_eq!(fixture.row("old")["hidden"], true);
    let unhide = fixture.run(&["unhide", "old"]);
    assert_success(&unhide);
    assert!(
        stdout(&unhide).contains("undo: bob relations hide old --allow-unused"),
        "{}",
        stdout(&unhide)
    );
    assert_eq!(fixture.row("old"), Value::Null);

    // A described label stays listed, so the plain undo works.
    assert_success(&fixture.run(&["hide", "old", "--allow-unused"]));
    fixture.describe("old", "An older way of saying it.");
    let unhide = fixture.run(&["unhide", "old"]);
    assert!(stdout(&unhide).ends_with("undo: bob relations hide old\n"));
    assert_success(&fixture.run(&["hide", "old"]));
}

#[test]
fn rename_moves_the_sentence_and_treats_an_unused_target_as_free() {
    let fixture = fixture("bob-cli-relations-describe-rename");
    let preview = |args: &[&str]| {
        let mut all = vec!["rename", "-d"];
        all.extend(args);
        fixture.json(&all)
    };
    // Neither side has a sentence.
    let (output, value) = preview(&["builds on", "grows from"]);
    assert_success(&output);
    assert_eq!(value["needs_description"], true);
    assert_eq!(
        value["description_note"],
        "“grows from” has no description yet · add one: bob relations describe \"grows from\" \"…\""
    );

    fixture.describe("builds on", MEANING);
    let (_, value) = preview(&["builds on", "grows from"]);
    assert!(value.get("needs_description").is_none());
    assert_eq!(
        value["description_note"],
        format!("the description moves to “grows from”: {MEANING}")
    );

    // A described target with no links needs no --merge and keeps its own.
    fixture.describe("grows from", "It grew out of the other task.");
    let (output, value) = preview(&["builds on", "grows from"]);
    assert_success(&output);
    assert_eq!(
        value["description_note"],
        format!(
            "“grows from” keeps its description: It grew out of the other task. · “builds on” loses its description: {MEANING}"
        )
    );

    // A hidden target still refuses, and so does a linked one.
    assert_success(&fixture.run(&["hide", "grows from"]));
    let (output, value) = preview(&["builds on", "grows from"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(value["code"], "label_exists");
    let (output, value) = preview(&["grows from", "builds on"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(value["code"], "label_exists");
    assert_success(&fixture.run(&["unhide", "grows from"]));

    fixture.commit();
    let (output, value) =
        fixture.json(&["rename", "-o", "builds on", "grows from"]);
    assert_success(&output);
    assert_eq!(value["counts"]["links"], 1);
    assert!(!fixture.journal().contains("reversed"));
    assert_eq!(fixture.row("builds on"), Value::Null);
    let row = fixture.row("grows from");
    assert_eq!(row["count"], 1);
    assert_eq!(row["description"], "It grew out of the other task.");

    // Describing the old name again is not a new use of it.
    fixture.describe("builds on", MEANING);
    let (_, value) = fixture.json(&["list", "-a"]);
    assert_eq!(value["renamed_reappeared"], json!([]));

    // A described label nothing uses can be renamed too.
    fixture.commit();
    let (output, value) = fixture.json(&["rename", "-o", "builds on", "uses"]);
    assert_success(&output);
    assert_eq!(value["changed"], true);
    assert_eq!(fixture.row("builds on"), Value::Null);
    assert_eq!(fixture.row("uses")["description"], MEANING);
}

#[test]
fn a_reversed_rename_drops_the_sentence_and_asks_for_a_new_one() {
    let fixture = fixture("bob-cli-relations-describe-reverse");
    fixture.describe("builds on", MEANING);
    fixture.commit();

    let human =
        fixture.run(&["rename", "-r", "-d", "builds on", "built on by"]);
    assert_success(&human);
    assert!(
        stdout(&human).contains(&format!(
            "  description: “built on by” has no description yet · add one: bob relations describe \"built on by\" \"…\" · “builds on” loses its description because it describes the other direction: {MEANING}\n"
        )),
        "{}",
        stdout(&human)
    );

    let (output, value) =
        fixture.json(&["rename", "-r", "-o", "builds on", "built on by"]);
    assert_success(&output);
    assert_eq!(value["needs_description"], true);
    assert!(fixture.journal().contains("\"reversed\":true"));
    assert_eq!(fixture.row("builds on"), Value::Null);
    let row = fixture.row("built on by");
    assert_eq!(row["count"], 1);
    assert_eq!(row["undescribed"], true);

    // A pure reversal keeps the sentence.
    fixture.describe("built on by", "The other task starts from its result.");
    fixture.commit();
    let (output, value) = fixture.json(&[
        "rename",
        "-r",
        "-m",
        "-o",
        "built on by",
        "built on by",
    ]);
    assert_success(&output);
    assert!(value.get("needs_description").is_none());
    assert_eq!(
        fixture.row("built on by")["description"],
        "The other task starts from its result."
    );

    // A described target with no links needs no --merge here either.
    fixture.describe("builds on", MEANING);
    let (output, _) =
        fixture.json(&["rename", "-r", "-d", "built on by", "builds on"]);
    assert_success(&output);
}

#[test]
fn close_after_is_known_before_its_first_link_and_rename_warns() {
    let fixture = fixture("bob-cli-relations-close-after");
    let label = "closed after";
    assert!(fixture.row(label).is_null());
    write_file(
        &fixture.cache.join("config.yml"),
        "relations: {close_after_labels: [Closed After]}\n",
    );
    let row = fixture.row(label);
    assert_eq!(row["configured"], true);
    assert_eq!(row["undescribed"], true);
    assert_eq!(row["inverse"], "closes");
    assert_eq!(row["closes_after"], true);
    assert!(row.get("completes_source").is_none());
    assert!(fixture.row("builds on").get("closes_after").is_none());
    let (output, list) = fixture.json(&["list", "-a"]);
    assert_success(&output);
    assert_eq!(list["close_after_labels"], 1);
    let human = fixture.run(&["list", "-a"]);
    assert_success(&human);
    let text = stdout(&human);
    assert!(
        text.lines().next().unwrap().contains("1 complete later"),
        "{text}"
    );
    assert!(
        text.lines().any(|line| {
            line.contains("Closed After")
                && line.contains("✓ completes later")
                && line.contains("⇄ closes")
        }),
        "{text}"
    );
    let (output, preview) = fixture.json(&["rename", "-d", "builds on", label]);
    assert_success(&output);
    assert!(
        preview["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| {
                warning.as_str().is_some_and(|text| {
                    text.contains("relations.close_after_labels")
                })
            }),
        "{preview}"
    );
    let described = fixture.describe(label, "It finishes with the other task.");
    assert_eq!(described["label"], "Closed After");
    assert_eq!(
        fixture.row(label)["description"],
        "It finishes with the other task."
    );
}
