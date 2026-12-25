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
        parse(&output)
    }

    /// Run a command that must refuse and leave every vault file alone.
    fn refusal(&self, args: &[&str], exit_code: i32) -> Value {
        let before = tree(&self.vault);
        let output = self.command(args).output().expect("run bob");
        assert_eq!(
            output.status.code(),
            Some(exit_code),
            "{args:?}\n{}",
            format_output(&output)
        );
        assert!(tree(&self.vault) == before, "{args:?} wrote to the vault");
        parse(&output)
    }

    /// The refusal of a dry run, then of the real capture: the same one.
    fn capture_refusal(&self, draft: &str) -> Value {
        let dry = self
            .refusal(&["capture", "--dry-run", "-f", "json", "--", draft], 2);
        let real = self.refusal(&["capture", "-f", "json", "--", draft], 2);
        assert_eq!(dry, real, "{draft}");
        real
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
        self.json(&relate_args("--offline", label))
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.vault.join(relative)).expect("read note")
    }
}

fn relate_args<'a>(mode: &'a str, label: &'a str) -> [&'a str; 10] {
    [
        "task",
        "relate",
        mode,
        "-f",
        "json",
        "-l",
        label,
        "-t",
        "work:design",
        "work:build",
    ]
}

fn parse(output: &std::process::Output) -> Value {
    serde_json::from_str(stdout(output).trim())
        .unwrap_or_else(|error| panic!("{error}\n{}", format_output(output)))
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

/// One row per standing: what the label is, and what each command says.
#[test]
fn each_standing_goes_through_except_a_new_label() {
    let fixture = fixture("bob-cli-label-standing");
    hide(&fixture, "parked with");
    for (label, expected) in [
        // Used, then configured, both without a sentence.
        ("see", Some(MISSING)),
        ("duplicate of", Some(MISSING)),
        // Described, hidden, and written only by bob.
        ("builds on", None),
        ("parked with", None),
        ("recurred from", None),
    ] {
        let expected = expected
            .map(|code| verdict(code, label))
            .into_iter()
            .collect::<Vec<_>>();
        let draft = format!("@work+build ~work:design|\"{label}\"");
        for args in [
            &["capture", "--dry-run", "-f", "json", "--", &draft][..],
            &relate_args("--dry-run", label)[..],
        ] {
            let json = fixture.json(args);
            assert_eq!(label_warnings(&json), expected, "{args:?}: {json}");
        }
    }

    let json =
        fixture.capture_refusal("@work+build ~work:design|\"grows out of\"");
    assert_eq!(json["code"], NEW, "{json}");
    for mode in ["--dry-run", "--offline"] {
        let json = fixture.refusal(&relate_args(mode, "grows out of"), 1);
        assert_eq!(json["error"]["code"], NEW, "{mode}: {json}");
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
fn a_new_label_refuses_and_names_both_ways_forward() {
    let fixture = fixture("bob-cli-label-new");
    let draft = "Ship it ~work:design|\"grows out of\"";
    assert_eq!(
        fixture.capture_refusal(draft),
        json!({
            "ok": false,
            "error": "“grows out of” is a new relation label with no description · add one: bob relations describe \"grows out of\" \"…\" · or use it once: type || before the label",
            "code": NEW,
            "label": "grows out of",
            "item": 1,
            "span": {"start": 8, "end": draft.len()},
        })
    );

    // People see the same advice on stderr, and nothing on stdout.
    let output = fixture
        .command(&["capture", "--", draft])
        .output()
        .expect("human capture");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(stdout(&output), "");
    assert!(
        stderr(&output).contains("“grows out of” is a new relation label"),
        "{}",
        format_output(&output)
    );

    // One way forward: describe it. The link then carries the sentence.
    let output = fixture
        .command(&["relations", "describe", "grows out of", MEANING])
        .output()
        .expect("describe label");
    assert_success(&output);
    let json = fixture.capture("Ship it ~work:design|\"Grows Out Of\"");
    assert!(label_warnings(&json).is_empty(), "{json}");
    assert_eq!(json["relation_updates"][0]["label_description"], MEANING);

    // The other: use it once. It is hidden from then on, so it stays usable.
    for draft in ["Ship ~work:design||rhymes", "Ship ~work:design|rhymes"] {
        let json = fixture.capture(draft);
        assert!(label_warnings(&json).is_empty(), "{draft}: {json}");
        assert_eq!(json["relation_updates"][0]["label"], "rhymes");
    }
}

/// A link someone already has keeps working without a sentence.
#[test]
fn a_label_in_use_only_warns() {
    let fixture = fixture("bob-cli-label-in-use");
    let json = fixture.capture("Ship it ~work:design|see");
    assert_eq!(label_warnings(&json), [verdict(MISSING, "see")], "{json}");
    assert_eq!(
        message(&json, MISSING),
        "“see” has no description yet · add one: bob relations describe see \"…\""
    );
    assert!(json["relation_updates"][0]
        .get("label_description")
        .is_none());
    assert!(fixture
        .read("mac_inbox.md")
        .contains("LINKS:** see [[work#^design]]"));
}

#[test]
fn one_new_label_refuses_the_whole_batch() {
    let fixture = fixture("bob-cli-label-batch");
    // The first new label in typed order, wherever it is.
    let draft =
        "One ~work:design|see\n\nTwo ~work:build|rhymes ~work:design|echoes";
    let json = fixture.capture_refusal(draft);
    assert_eq!(json["label"], "rhymes", "{json}");
    assert_eq!(json["item"], 2);
    let span = |key: &str| {
        usize::try_from(json["span"][key].as_u64().expect("byte offset"))
            .expect("offset fits")
    };
    assert_eq!(&draft[span("start")..span("end")], "~work:build|rhymes");

    // `||` anywhere makes the label one-off for the whole draft.
    for draft in [
        "One ~work:design|rhymes\n\nTwo ~work:build||rhymes",
        "One ~work:design||rhymes\n\nTwo ~work:build|Rhymes",
    ] {
        let json =
            fixture.json(&["capture", "--dry-run", "-f", "json", "--", draft]);
        assert!(label_warnings(&json).is_empty(), "{draft}: {json}");
    }
    // It covers that label only.
    let json = fixture
        .capture_refusal("One ~work:design||rhymes\n\nTwo ~work:build|echoes");
    assert_eq!(json["label"], "echoes", "{json}");

    let json = fixture.capture(
        "One ~work:design|see\n\nTwo ~work:build|See ~work:design|\"builds on\"",
    );
    assert_eq!(label_warnings(&json), [verdict(MISSING, "see")], "{json}");
}

/// A template row is expanded text, so no byte of the draft is the label's.
#[test]
fn a_template_refusal_names_the_label_without_a_place() {
    let fixture = fixture("bob-cli-label-template");
    let json = fixture.capture_refusal(
        "Pack {0} ~work:design|{1} %t\n\ntent see\nstove rhymes\n",
    );
    assert_eq!(json["code"], NEW, "{json}");
    assert_eq!(json["label"], "rhymes");
    assert!(json.get("item").is_none(), "{json}");
    assert!(json.get("span").is_none(), "{json}");
}

#[test]
fn a_new_projects_task_rows_are_checked_too() {
    let fixture = fixture("bob-cli-label-project");
    let draft = |label: &str| {
        format!(
            "Garden shed @work^garden@\n- Pour the base ~work:design|\"{label}\"\n- Raise the walls ~work:build|\"builds on\""
        )
    };
    let json = fixture.capture_refusal(&draft("grows out of"));
    assert_eq!(json["code"], NEW, "{json}");
    assert_eq!(json["label"], "grows out of");
    assert!(!fixture.vault.join("work_garden.md").exists());

    let json = fixture.capture(&draft("see"));
    assert_eq!(label_warnings(&json), [verdict(MISSING, "see")], "{json}");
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
    let json = fixture.refusal(&relate_args("--offline", "grows out of"), 1);
    assert_eq!(json["ok"], false);
    assert_eq!(
        json["error"],
        json!({
            "stage": "plan",
            "code": NEW,
            // Its label takes no pipes.
            "message": "“grows out of” is a new relation label with no description · add one: bob relations describe \"grows out of\" \"…\" · or use it once: bob relations hide \"grows out of\" --allow-unused",
            "details": {"label": "grows out of"},
        })
    );
    assert_eq!(json["applied"], json!([]));

    let json = fixture.relate("builds on");
    assert!(label_warnings(&json).is_empty(), "{json}");
    assert_eq!(json["relation_updates"][0]["label_description"], MEANING);

    // The advice works.
    hide(&fixture, "grows out of");
    let json = fixture.relate("grows out of");
    assert!(label_warnings(&json).is_empty(), "{json}");
    assert_eq!(json["relation_updates"][0]["label"], "grows out of");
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

/// The label may be in use in the note nobody could read.
#[test]
fn an_unreadable_note_still_captures() {
    let fixture = fixture("bob-cli-label-unread-note");
    fs::write(
        fixture.vault.join("torn.md"),
        b"- [ ] #task T ^t\n  - \xff **LINKS:** echoes [[work#^design]]\n",
    )
    .expect("a note that is not text");
    let json = fixture.capture("Ship it ~work:design|\"grows out of\"");
    assert_eq!(
        json["warnings"][0],
        "could not check whether “grows out of” has a description: relation label catalog: some notes could not be read"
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
        "Ship it ~work:design|\"builds on\" ~work:build|see",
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
