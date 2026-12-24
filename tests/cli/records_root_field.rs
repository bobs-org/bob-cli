//! `values: root` fields: a root album whose records link to a root parent
//! instead of an area.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const TOPICS: &str = r#"---
parent: "[[root]]"
type: "[[album]]"
title: Topics
summary: Things to look into.
created: 2026-12-24
record:
  noun: topic
  label: Topic
  fields:
    root:
      label: Root
      description: The area or root project this topic belongs to.
      values: root
      required: true
    kind:
      label: Kind
      description: How the topic came up.
      values:
        bug:
          label: Bug
          description: Something Bob did wrong.
          rules: {set: {root: "[[sase]]"}}
        moved:
          label: Moved
          description: Names a project that has since moved.
          rules: {set: {root: "[[sase_goals]]"}}
        idea:
          label: Idea
          description: Something Bob could do.
---

# Topics
"#;

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    config: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = TempDir::new("bob-cli-root-field");
        let vault = temp.path().join("vault");
        let config = temp.path().join("config.yml");
        write_file(&config, "other: true\n");
        for (stem, frontmatter, title) in [
            ("root", "title: Root", "Root"),
            (
                "dev",
                "type: \"[[area]]\"\nparent: \"[[root]]\"\nsummary: Software.",
                "Dev",
            ),
            ("inbox", "type: \"[[area]]\"\nparent: \"[[root]]\"", "Inbox"),
            ("sase", "type: \"[[project]]\"\nparent: \"[[dev]]\"", "SASE"),
            (
                "sase_goals",
                "type: \"[[project]]\"\nparent: \"[[sase]]\"",
                "Goals",
            ),
            (
                "old",
                "type: \"[[project]]\"\nparent: \"[[dev]]\"\nstatus: done",
                "Attic",
            ),
        ] {
            write_file(
                &vault.join(format!("{stem}.md")),
                &format!("---\n{frontmatter}\n---\n\n# {title}\n"),
            );
        }
        write_file(&vault.join("topics.md"), TOPICS);
        Self {
            _temp: temp,
            vault,
            config,
        }
    }

    fn command(&self, mut command: Command, args: &[&str]) -> Output {
        command
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_CONFIG_FILE", &self.config)
            .env("BOB_NOW", "2026-12-24 12:00:00")
            .env("NO_COLOR", "1")
            .output()
            .expect("run bob")
    }

    fn bob(&self, args: &[&str]) -> Output {
        self.command(bob_command(), args)
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.bob(args);
        serde_json::from_str(&stdout(&output)).unwrap_or_else(|error| {
            panic!("parse JSON ({error}):\n{}", format_output(&output))
        })
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.vault.join(relative)).expect("read note")
    }

    /// The finding codes and severities `records check` reports for one file.
    fn check(&self, file: &str) -> Vec<(String, String)> {
        let report = self.json(&["records", "check", "topic", "-f", "json"]);
        let text = |value: &Value| value.as_str().expect("text").to_owned();
        report["types"][0]["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .filter(|finding| finding["file"] == file)
            .map(|finding| (text(&finding["code"]), text(&finding["severity"])))
            .collect()
    }

    fn write_topic(&self, stem: &str, root: &str) {
        write_file(
            &self.vault.join(format!("topics/{stem}.md")),
            &format!(
                "---\nparent: \"[[topics]]\"\ntype: \"[[record]]\"\ntitle: \"{stem}\"\nroot: \"[[{root}]]\"\ncreated: 2026-12-24T12:00:00-0500\n---\n\n[[topics|↑ Topics]]\n"
            ),
        );
    }
}

#[test]
fn a_root_album_with_only_a_root_field_passes_albums_check() {
    let fixture = Fixture::new();
    assert_success(
        &fixture.bob(&["records", "new", "topic", "First", "-s", "root=dev"]),
    );

    let checked = fixture.bob(&["albums", "check", "-f", "json"]);
    let report: Value =
        serde_json::from_str(&stdout(&checked)).expect("albums JSON");
    let topics = report["albums"]
        .as_array()
        .expect("albums")
        .iter()
        .find(|album| album["stem"] == "topics")
        .expect("topics");
    assert_eq!(topics["root_album"], true, "{topics}");
    let errors: Vec<_> = topics["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .filter(|issue| issue["severity"] == "error")
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    // The choice whose rule names a sub-project is reported, not fatal.
    assert!(
        topics["issues"]
            .as_array()
            .expect("issues")
            .iter()
            .any(|issue| issue["code"] == "album_rule_root_invalid"
                && issue["severity"] == "warning"),
        "{topics}"
    );
    let field = &topics["fields"][0];
    assert_eq!(
        (&field["key"], &field["kind"]),
        (&"root".into(), &"root".into())
    );
}

#[test]
fn records_new_stores_a_root_and_refuses_anything_else() {
    let fixture = Fixture::new();
    for (title, root) in
        [("Area", "dev"), ("Project", "[[sase]]"), ("Closed", "old")]
    {
        let set = format!("root={root}");
        assert_success(
            &fixture.bob(&["records", "new", "topic", title, "-s", &set]),
        );
    }
    assert!(fixture
        .read("topics/area.md")
        .contains("root: \"[[dev]]\"\n"));
    assert!(fixture
        .read("topics/project.md")
        .contains("root: \"[[sase]]\"\n"));
    assert!(fixture
        .read("topics/closed.md")
        .contains("root: \"[[old]]\"\n"));

    for (root, says) in [
        ("inbox", "inbox is an inbox note"),
        ("nowhere", "no note is named \"nowhere\""),
        ("root", "root.md is the vault root"),
        ("topics", "topics is an album"),
        ("sase_goals", "use its root [[sase]]"),
    ] {
        let set = format!("root={root}");
        let refused =
            fixture.bob(&["records", "new", "topic", "Refused", "-s", &set]);
        assert_eq!(refused.status.code(), Some(2), "{root}");
        let message = format_output(&refused);
        assert!(message.contains(says), "{root}: {message}");
        assert!(!fixture.vault.join("topics/refused.md").exists(), "{root}");
    }

    let missing = fixture.bob(&["records", "new", "topic", "Refused"]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(!fixture.vault.join("topics/refused.md").exists());
}

#[test]
fn choice_rules_fill_a_root_but_never_store_a_sub_project() {
    let fixture = Fixture::new();
    assert_success(
        &fixture.bob(&["records", "new", "topic", "Filled", "-s", "kind=bug"]),
    );
    assert!(fixture
        .read("topics/filled.md")
        .contains("root: \"[[sase]]\"\n"));

    // `records` reads the whole vault and capture reads this one album.
    for args in [
        &["records", "new", "topic", "Refused", "-s", "kind=moved"][..],
        &["capture", "--", "Refused @topics/\n- kind:: moved"][..],
    ] {
        let refused = fixture.bob(args);
        assert_eq!(refused.status.code(), Some(2), "{args:?}");
        let message = format_output(&refused);
        assert!(message.contains("use its root [[sase]]"), "{message}");
        assert!(!fixture.vault.join("topics/refused.md").exists());
    }

    // An update that picks the choice is held to the same rule.
    let before = fixture.read("topics/filled.md");
    let refused = fixture.bob(&[
        "records",
        "update",
        "topic",
        "filled",
        "-s",
        "kind=moved",
    ]);
    assert_eq!(refused.status.code(), Some(2));
    assert_eq!(fixture.read("topics/filled.md"), before);
}

#[test]
fn a_stored_sub_project_only_warns_and_leaves_the_record_editable() {
    let fixture = Fixture::new();
    fixture.write_topic("moved", "sase_goals");
    fixture.write_topic("gone", "nowhere");
    fixture.write_topic("good", "sase");

    let pair = |code: &str, severity: &str| {
        vec![(code.to_owned(), severity.to_owned())]
    };
    assert_eq!(
        fixture.check("topics/moved.md"),
        pair("record_root_not_root", "warning")
    );
    assert_eq!(
        fixture.check("topics/gone.md"),
        pair("record_root_missing", "error")
    );
    assert_eq!(fixture.check("topics/good.md"), []);

    let shown =
        fixture.json(&["records", "show", "topic", "moved", "-f", "json"]);
    let findings = shown["record"]["findings"].to_string();
    assert!(findings.contains("record_root_not_root"), "{shown}");
    assert!(findings.contains("\"warning\""), "{shown}");

    // Another field can change, even when the form sends the old root back.
    assert_success(&fixture.bob(&[
        "records",
        "update",
        "topic",
        "moved",
        "-s",
        "root=sase_goals",
        "-s",
        "kind=idea",
    ]));
    let after = fixture.read("topics/moved.md");
    assert!(after.contains("root: \"[[sase_goals]]\"\n"), "{after}");
    assert!(after.contains("kind: idea\n"), "{after}");

    // Writing it on a record that did not have it is refused.
    let refused = fixture.bob(&[
        "records",
        "update",
        "topic",
        "good",
        "-s",
        "root=sase_goals",
    ]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(fixture
        .read("topics/good.md")
        .contains("root: \"[[sase]]\"\n"));

    assert_success(&fixture.bob(&[
        "records",
        "update",
        "topic",
        "moved",
        "-s",
        "root=sase",
    ]));
    assert_eq!(fixture.check("topics/moved.md"), []);
}

#[test]
fn capture_files_a_root_and_reports_a_bad_one_before_submit() {
    let fixture = Fixture::new();
    let parsed = fixture.json(&[
        "capture-parse",
        "-f",
        "json",
        "--",
        "Caught @topics/\n- root:: sase_goals",
    ]);
    let text = parsed.to_string();
    assert!(text.contains("record_root_not_root"), "{text}");
    assert!(text.contains("\"kind\":\"root\""), "{text}");

    assert_success(&fixture.bob(&[
        "capture",
        "--",
        "Caught @topics/\n- root:: sase",
    ]));
    let captured = fixture.read("topics/caught.md");
    assert!(captured.contains("root: \"[[sase]]\"\n"), "{captured}");
}

#[test]
fn shell_completion_offers_open_roots_in_root_order() {
    let fixture = Fixture::new();
    let output = fixture.command(
        bob_completion_command(),
        &[
            "__complete",
            "zsh",
            "--protocol",
            "1",
            "--",
            "bob",
            "records",
            "new",
            "topic",
            "Title",
            "-s",
            "root=[",
        ],
    );
    assert_success(&output);
    let text = stdout(&output);
    let values: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split('\t').next())
        .filter(|value| value.starts_with("root=["))
        .collect();
    assert_eq!(values, ["root=[[dev]]", "root=[[sase]]"], "{text}");
}
