//! What capture and `bob task relate` say about a typed label that has no
//! sentence, and the writes that never ask (`docs/task-relations.md` RV11).

use crate::support::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const NOW: &str = "2026-12-24 10:20:00";
const MEANING: &str = "It starts from the other task's result.";
const NEW: &str = "relation_label_undescribed";
const MISSING: &str = "relation_label_missing_description";

struct Fixture {
    _temp: TempDir,
    root: PathBuf,
    vault: PathBuf,
}

/// `see` labels one link by hand. `builds on` has a sentence and no links.
/// `duplicate of` cancels, and nothing uses it yet.
fn fixture(name: &str) -> Fixture {
    let temp = TempDir::new(name);
    let root = temp.path().to_path_buf();
    let vault = root.join("vault");
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("work.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
            "- [ ] #task Design ^design\n",
            "- [ ] #task Build ^build\n",
            "  - 🪢 **LINKS:** see [[work#^design]]\n",
        ),
    );
    write_file(
        &vault.join("day.md"),
        "## Pomodoros\n- [ ] Unrelated placeholder\n",
    );
    write_file(
        &root.join("config.yml"),
        "relations:\n  cancel_labels:\n    - duplicate of\n",
    );
    write_file(
        &vault.join(".bob/relations/apollo.jsonl"),
        &format!(
            "{}\n",
            json!({
                "v": 1,
                "ts": "2026-12-23T10:00:00-05:00",
                "host": "apollo",
                "kind": "relation_label.describe",
                "key": "builds on",
                "name": "builds on",
                "description": MEANING,
                "via": "test",
            })
        ),
    );
    Fixture {
        _temp: temp,
        root,
        vault,
    }
}

impl Fixture {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = bob_command();
        command
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_CONFIG_FILE", self.root.join("config.yml"))
            .env("BOB_DAY_FILE", self.vault.join("day.md"))
            .env("BOB_NOW", NOW)
            .env("NO_COLOR", "1")
            .env("HOSTNAME", "apollo")
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("BOB_VAULT_SYNC_LOCK_FILE", self.root.join("bob_sync.lock"));
        command
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.command(args).output().expect("run bob");
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
            panic!("{error}\n{}", format_output(&output))
        })
    }

    /// A dry run, then the real capture, which must say the same.
    fn capture(&self, draft: &str) -> Value {
        let dry =
            self.json(&["capture", "--dry-run", "-f", "json", "--", draft]);
        let real = self.json(&["capture", "-f", "json", "--", draft]);
        assert_eq!(label_warnings(&dry), label_warnings(&real), "{draft}");
        real
    }

    fn relate(&self, label: &str) -> Value {
        self.json(&[
            "task",
            "relate",
            "--offline",
            "-f",
            "json",
            "-l",
            label,
            "-t",
            "work:design",
            "work:build",
        ])
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.vault.join(relative)).expect("read note")
    }
}

/// `(code, label)` for each warning about a label's sentence.
fn label_warnings(json: &Value) -> Vec<(String, String)> {
    json["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|warning| warning["code"] == NEW || warning["code"] == MISSING)
        .map(|warning| {
            let field = |name: &str| {
                warning[name].as_str().expect("warning field").to_string()
            };
            (field("code"), field("label"))
        })
        .collect()
}

fn verdict(code: &str, label: &str) -> (String, String) {
    (code.to_string(), label.to_string())
}

fn message(json: &Value, code: &str) -> String {
    json["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|warning| warning["code"] == code)
        .and_then(|warning| warning["message"].as_str())
        .unwrap_or_else(|| panic!("no {code} warning: {json}"))
        .to_string()
}

/// One row per standing: what the label is, and what capture says.
#[test]
fn each_standing_warns_or_stays_silent() {
    let fixture = fixture("bob-cli-label-standing");
    hide(&fixture, "parked with");
    for (label, expected) in [
        ("grows out of", Some(NEW)),
        // Used, then configured, both without a sentence.
        ("see", Some(MISSING)),
        ("duplicate of", Some(MISSING)),
        // Described, hidden, and written only by bob.
        ("builds on", None),
        ("parked with", None),
        ("recurred from", None),
    ] {
        let json = fixture.json(&[
            "capture",
            "--dry-run",
            "-f",
            "json",
            "--",
            &format!("@work+build ~work:design|\"{label}\""),
        ]);
        let expected = expected
            .map(|code| verdict(code, label))
            .into_iter()
            .collect::<Vec<_>>();
        assert_eq!(label_warnings(&json), expected, "{label}: {json}");
    }
}

fn hide(fixture: &Fixture, label: &str) {
    let output = fixture
        .command(&["relations", "hide", label, "--allow-unused"])
        .output()
        .expect("hide label");
    assert_success(&output);
}

#[test]
fn a_warning_never_stops_the_link_and_names_both_ways_forward() {
    let fixture = fixture("bob-cli-label-new");
    let json = fixture.capture("Ship it ~work:design|\"grows out of\"");
    assert_eq!(
        label_warnings(&json),
        [verdict(NEW, "grows out of")],
        "{json}"
    );
    assert_eq!(
        message(&json, NEW),
        "“grows out of” is a new relation label with no description · add one: bob relations describe \"grows out of\" \"…\" · or use it once: type || before the label"
    );
    assert_eq!(json["relation_updates"][0]["label"], "grows out of");
    assert!(json["relation_updates"][0]
        .get("label_description")
        .is_none());
    assert!(fixture
        .read("mac_inbox.md")
        .contains("LINKS:** grows out of [[work#^design]]"));

    // It labels a link now, so it is only missing its sentence.
    let json = fixture.capture("Ship more ~work:design|\"grows out of\"");
    assert_eq!(
        label_warnings(&json),
        [verdict(MISSING, "grows out of")],
        "{json}"
    );
    assert_eq!(
        message(&json, MISSING),
        "“grows out of” has no description yet · add one: bob relations describe \"grows out of\" \"…\""
    );

    // The advice works, and the next link carries the sentence.
    let output = fixture
        .command(&["relations", "describe", "grows out of", MEANING])
        .output()
        .expect("describe label");
    assert_success(&output);
    let json = fixture.capture("Ship the rest ~work:design|\"Grows Out Of\"");
    assert!(label_warnings(&json).is_empty(), "{json}");
    assert_eq!(json["relation_updates"][0]["label_description"], MEANING);

    // People see the same advice on stderr.
    let output = fixture
        .command(&["capture", "--", "Ship last ~work:design|rhymes"])
        .output()
        .expect("human capture");
    assert_success(&output);
    assert!(
        stderr(&output).contains("“rhymes” is a new relation label"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn a_batch_warns_once_per_label_and_one_off_covers_the_draft() {
    let fixture = fixture("bob-cli-label-batch");
    let json = fixture.json(&[
        "capture",
        "--dry-run",
        "-f",
        "json",
        "--",
        "One ~work:design|rhymes\n\nTwo ~work:build|Rhymes ~work:design|see",
    ]);
    assert_eq!(
        label_warnings(&json),
        [verdict(NEW, "rhymes"), verdict(MISSING, "see")],
        "{json}"
    );

    for draft in [
        "One ~work:design|rhymes\n\nTwo ~work:build||rhymes",
        "One ~work:design||rhymes\n\nTwo ~work:build|rhymes",
    ] {
        let json =
            fixture.json(&["capture", "--dry-run", "-f", "json", "--", draft]);
        assert!(label_warnings(&json).is_empty(), "{draft}: {json}");
    }
}

#[test]
fn a_new_projects_task_rows_are_checked_too() {
    let fixture = fixture("bob-cli-label-project");
    let json = fixture.capture(
        "Garden shed @work^garden@\n- Pour the base ~work:design|\"grows out of\"\n- Raise the walls ~work:build|\"builds on\"",
    );
    assert_eq!(
        label_warnings(&json),
        [verdict(NEW, "grows out of")],
        "{json}"
    );
    let updates = json["relation_updates"].as_array().expect("updates");
    let described = updates
        .iter()
        .filter(|update| update["label_description"] == MEANING)
        .map(|update| update["label"].as_str().expect("label"))
        .collect::<Vec<_>>();
    assert_eq!(described, ["builds on"], "{json}");
}

#[test]
fn task_relate_names_the_way_out_that_it_has() {
    let fixture = fixture("bob-cli-label-relate");
    let json = fixture.relate("grows out of");
    assert_eq!(json["ok"], true);
    assert_eq!(label_warnings(&json), [verdict(NEW, "grows out of")]);
    // Its label takes no pipes.
    assert_eq!(
        message(&json, NEW),
        "“grows out of” is a new relation label with no description · add one: bob relations describe \"grows out of\" \"…\" · or use it once: bob relations hide \"grows out of\" --allow-unused"
    );

    let json = fixture.relate("builds on");
    assert!(label_warnings(&json).is_empty(), "{json}");
    assert_eq!(json["relation_updates"][0]["label_description"], MEANING);

    hide(&fixture, "rhymes");
    let json = fixture.relate("rhymes");
    assert!(label_warnings(&json).is_empty(), "{json}");
}

#[test]
fn an_unreadable_journal_still_captures() {
    let fixture = fixture("bob-cli-label-unreadable");
    fs::create_dir_all(fixture.vault.join(".bob/relations/broken.jsonl"))
        .expect("a journal path that is not a file");
    let json = fixture.capture("Ship it ~work:design|\"grows out of\"");
    assert!(label_warnings(&json).is_empty(), "{json}");
    let warning = json["warnings"][0].as_str().expect("plain warning");
    assert!(
        warning.starts_with(
            "could not check whether “grows out of” has a description: relation label journal: "
        ),
        "{warning}"
    );
    assert!(fixture
        .read("mac_inbox.md")
        .contains("LINKS:** grows out of [[work#^design]]"));
}

/// The check reads typed relations only. A label someone wrote into a note
/// by hand says nothing, whatever touches that note later.
#[test]
fn hand_written_labels_never_warn() {
    let fixture = fixture("bob-cli-label-by-hand");
    for draft in [
        // The task that holds the undescribed link, then a task it names.
        "@work+build!",
        "Related ~work:build",
        "Related ~~work:design",
    ] {
        let json =
            fixture.json(&["capture", "--dry-run", "-f", "json", "--", draft]);
        assert!(label_warnings(&json).is_empty(), "{draft}: {json}");
    }

    let output = fixture
        .command(&["task", "reconcile", "-f", "json", "-r", "0"])
        .arg("--bob-dir")
        .arg(&fixture.vault)
        .output()
        .expect("reconcile");
    assert_success(&output);
    // It wrote the mirror for the hand-written link without asking about it.
    assert!(
        fixture.read("work.md").contains("LINKED FROM"),
        "{}",
        format_output(&output)
    );
    assert_silent(&output);
}

#[test]
fn a_recurring_tasks_next_occurrence_never_warns() {
    let fixture = fixture("bob-cli-label-recurring");
    write_file(
        &fixture.vault.join("chores.md"),
        "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n- [ ] #task Water plants [repeat:: every day] [scheduled:: 2026-12-24] ^water\n",
    );
    let output = fixture
        .command(&["capture", "-f", "json", "--", "!chores:water"])
        .output()
        .expect("finish the recurring task");
    assert_success(&output);
    assert!(
        fixture.read("chores.md").contains("recurred from"),
        "{}\n{}",
        fixture.read("chores.md"),
        format_output(&output)
    );
    assert_silent(&output);
}

fn assert_silent(output: &std::process::Output) {
    let printed = format!("{}{}", stdout(output), stderr(output));
    for code in [NEW, MISSING, "has no description", "has a description"] {
        assert!(!printed.contains(code), "{printed}");
    }
}

/// The scratch journal is the only file these tests may add under `.bob`.
#[test]
fn a_dry_run_checks_labels_without_writing() {
    let fixture = fixture("bob-cli-label-dry");
    let before = tree(&fixture.vault);
    fixture.json(&[
        "capture",
        "--dry-run",
        "-f",
        "json",
        "--",
        "Ship it ~work:design|\"grows out of\" ~work:build|see",
    ]);
    assert_eq!(tree(&fixture.vault), before);
}

fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root).expect("read vault") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            files.extend(tree(&path));
        } else {
            let bytes = fs::read(&path).expect("read file");
            files.push((path, bytes));
        }
    }
    files.sort();
    files
}
