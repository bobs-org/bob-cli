//! Walks, indexes, slices, and reports of an album that files its records
//! under a `values: root` field.

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Output};

const TOPICS: &str = r#"---
parent: "[[root]]"
type: "[[album]]"
title: Topics
summary: Things to look into.
created: 2026-12-01
record:
  noun: topic
  label: Topic
  fields:
    root:
      label: Root
      description: The area or root project this topic belongs to.
      values: root
      required: true
---

# Topics
"#;

const STATUS: &str = "    status:\n      label: Status\n      description: How far along it is.\n      values:\n        new:\n          label: New\n          description: Not started.\n        seen:\n          label: Seen\n          description: Looked at.\n";

/// The rows `[!records]` holds after a sync: every kind of root, in root
/// order, with the two deleted ones last.
const INDEX: &str = "\
> [!records] 8 topics · 1 dev · 1 attic · 3 bob · 1 orphan · ⚠️ 2 need a root
>
> - **Dev** · 1
>   - [[topics/dev_one|Dev one]]
> - **Attic** · 1
>   - [[topics/attic_one|Attic one]]
> - **Bob** · 3
>   - [[topics/bob_one|Bob one]]
>   - [[topics/bob_two|Bob two]]
>   - [[topics/moved_one|Moved one]]
> - **Orphan** · 1
>   - [[topics/orphan_one|Orphan one]]
> - **⚠️ Needs root** · 2
>   - [[topics/gone_one|Gone one]]
>   - [[topics/gone_two|Gone two]]
";

const WALK: [&str; 8] = [
    "dev_one",
    "attic_one",
    "bob_one",
    "bob_two",
    "moved_one",
    "orphan_one",
    "gone_one",
    "gone_two",
];

struct Vault {
    temp: TempDir,
    path: PathBuf,
}

impl Vault {
    /// Areas Dev and GTD; Dev's open project Bob, its closed project Attic,
    /// and Bob's sub-project Goals; and a project under no area.
    fn new(name: &str, album: &str) -> Self {
        let temp = TempDir::new(name);
        let (path, _remote, _peer) = init_vault_sync_pair(&temp);
        let vault = Self { temp, path };
        for (stem, frontmatter, title) in [
            ("root", "title: Root", "Root"),
            ("dev", "type: \"[[area]]\"\nparent: \"[[root]]\"", "Dev"),
            ("gtd", "type: \"[[area]]\"\nparent: \"[[root]]\"", "GTD"),
            ("bob", "type: \"[[project]]\"\nparent: \"[[dev]]\"", "Bob"),
            (
                "old",
                "type: \"[[project]]\"\nparent: \"[[dev]]\"\nstatus: done",
                "Attic",
            ),
            (
                "bob_goals",
                "type: \"[[project]]\"\nparent: \"[[bob]]\"",
                "Goals",
            ),
            ("orphan", "type: \"[[project]]\"", "Orphan"),
        ] {
            vault.write(
                &format!("{stem}.md"),
                &format!("---\n{frontmatter}\n---\n\n# {title}\n"),
            );
        }
        vault.write(
            "inbox.md",
            "---\ntype: \"[[area]]\"\nparent: \"[[root]]\"\n---\n\n## Tasks\n\n- [ ] #task Watch the disk ^watch\n- [ ] #task Clean up ^clean\n",
        );
        vault.write("topics.md", album);
        for (stem, root, day) in [
            ("dev_one", "dev", 1),
            ("bob_two", "bob", 2),
            ("bob_one", "bob", 3),
            ("moved_one", "bob_goals", 4),
            ("attic_one", "old", 5),
            ("orphan_one", "orphan", 6),
            ("gone_two", "deleted", 7),
            ("gone_one", "deleted", 8),
        ] {
            let title = stem.replace('_', " ");
            let title = title[..1].to_uppercase() + &title[1..];
            vault.write(
                &format!("topics/{stem}.md"),
                &format!(
                    "---\nparent: \"[[topics]]\"\ntype: \"[[record]]\"\ntitle: {title}\nroot: \"[[{root}]]\"\ncreated: 2026-12-0{day}\n---\n"
                ),
            );
        }
        vault.commit("root field fixture");
        vault
    }

    fn synced(name: &str, album: &str) -> Self {
        let vault = Self::new(name, album);
        vault.bob(&["albums", "sync"]);
        vault
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path.join(name)).expect(name)
    }

    fn write(&self, name: &str, text: &str) {
        write_file(&self.path.join(name), text);
    }

    fn commit(&self, message: &str) {
        git_in(&self.path, ["add", "-A"]);
        git_in(&self.path, ["commit", "-q", "-m", message]);
        git_in(&self.path, ["push", "-q"]);
    }

    fn try_bob(&self, args: &[&str]) -> Output {
        let home = self.temp.path().join("home-dir");
        fs::create_dir_all(&home).expect("home");
        bob_command()
            .args(args)
            .env("BOB_DIR", &self.path)
            .env("BOB_NOW", "2026-12-24 12:00:00")
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&self.temp))
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .env("HOME", home)
            .env("HOSTNAME", "Athena Test")
            .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .output()
            .expect("run bob")
    }

    fn bob(&self, args: &[&str]) -> Output {
        let output = self.try_bob(args);
        assert_success(&output);
        output
    }

    fn json(&self, args: &[&str]) -> Value {
        parse(&self.try_bob(args))
    }

    /// `bob albums list` on this vault, and its `topics` album.
    fn report(&self, args: &[&str]) -> (Value, Value) {
        let args = [&["albums", "list", "-f", "json"], args].concat();
        let report = self.json(&args);
        let album = report["albums"]
            .as_array()
            .expect("albums")
            .iter()
            .find(|album| album["stem"] == "topics")
            .expect("the topics album")
            .clone();
        (report, album)
    }

    /// The generated `[!records]` callout.
    fn index(&self) -> String {
        let album = self.read("topics.md");
        let start = album.find("> [!records]").expect("an index");
        album[start..]
            .split_inclusive('\n')
            .take_while(|line| line.starts_with('>'))
            .collect()
    }

    /// Apply `ops` to the topics album.
    fn update_album(&self, ops: Value) -> Output {
        let (_, album) = self.report(&[]);
        let envelope = json!({
            "schema_version": 1,
            "expect": album["schema_fingerprint"],
            "ops": ops,
        });
        let input = self.temp.path().join("envelope.json");
        fs::write(&input, envelope.to_string()).expect("write envelope");
        self.try_bob(&[
            "albums",
            "update",
            "topics",
            "-f",
            "json",
            "-i",
            input.to_str().expect("a UTF-8 path"),
        ])
    }

    /// The album note and every record, as `(path, text)`.
    fn album_files(&self) -> Vec<(String, String)> {
        let mut paths: Vec<String> = fs::read_dir(self.path.join("topics"))
            .expect("records")
            .map(|entry| entry.expect("a record").file_name())
            .map(|name| format!("topics/{}", name.to_str().expect("a stem")))
            .filter(|path| path.ends_with(".md"))
            .collect();
        paths.push("topics.md".to_owned());
        paths.sort();
        paths
            .into_iter()
            .map(|path| (path.clone(), self.read(&path)))
            .collect()
    }

    /// `step` left every generated byte as `bob albums sync` writes it.
    fn assert_settled(&self, step: &str) {
        let planned = self.json(&["albums", "sync", "-d", "-f", "json"]);
        assert_eq!(planned["changed"], json!([]), "{step}: {planned}");
        let written = self.album_files();
        self.bob(&["albums", "sync"]);
        assert_eq!(self.album_files(), written, "{step}");
    }
}

fn parse(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!("expected JSON ({error}):\n{}", format_output(output))
    })
}

fn stems(order: &Value) -> Vec<&str> {
    order
        .as_array()
        .expect("an order")
        .iter()
        .map(|stem| stem.as_str().expect("a stem"))
        .collect()
}

/// Every group as `(value, label, count)`; the needs group has no value.
fn groups(groups: &Value) -> Vec<(Option<&str>, &str, u64)> {
    groups
        .as_array()
        .expect("groups")
        .iter()
        .map(|group| {
            (
                group["value"].as_str(),
                group["label"].as_str().expect("a label"),
                group["count"].as_u64().expect("a count"),
            )
        })
        .collect()
}

#[test]
fn a_root_album_walks_and_indexes_in_root_order() {
    let vault = Vault::synced("root-field-sync", TOPICS);
    assert_eq!(vault.index(), INDEX);
    for (at, stem) in WALK.iter().enumerate() {
        let text = vault.read(&format!("topics/{stem}.md"));
        let line = text
            .lines()
            .find(|line| line.contains("[[topics|↑ Topics]]"))
            .unwrap_or_else(|| panic!("{stem} has no walk line:\n{text}"));
        // The walk is a ring: its last record leads back to its first.
        let before = WALK[(at + WALK.len() - 1) % WALK.len()];
        let after = WALK[(at + 1) % WALK.len()];
        assert!(
            line.starts_with(&format!("[[topics/{before}|‹ ")),
            "{stem}: {line}"
        );
        assert!(
            line.contains(&format!(" · [[topics/{after}|")),
            "{stem}: {line}"
        );
    }

    let head = || stdout(&git_in(&vault.path, ["rev-parse", "HEAD"]));
    let synced = head();
    vault.assert_settled("a second sync");
    assert_eq!(head(), synced, "a second sync commits nothing");

    let (_, album) = vault.report(&[]);
    assert_eq!(album["walk_by"], Value::Null);
    assert_eq!(album["walk_by_effective"], "root");
    assert_eq!(album["walk_by_origin"], "root_default");
    assert_eq!(album["index_group_by"], Value::Null);
    assert_eq!(album["group_field"], "root");
    assert_eq!(album["needs_status"], 2);
    assert_eq!(stems(&album["walk"]["order"]), WALK);
    let named = [
        (Some("[[dev]]"), "Dev", 1),
        (Some("[[old]]"), "Attic", 1),
        (Some("[[bob]]"), "Bob", 3),
        (Some("[[orphan]]"), "Orphan", 1),
    ];
    assert_eq!(groups(&album["groups"]), named);
    let mut walked = named.to_vec();
    walked.push((None, "⚠️ Needs root", 2));
    assert_eq!(groups(&album["walk"]["groups"]), walked);
    assert_eq!(album["issues"], json!([]), "{album}");
}

#[test]
fn slices_count_a_record_under_the_nearest_area_of_its_root() {
    let vault = Vault::synced("root-field-slices", TOPICS);
    let (report, album) = vault.report(&[]);
    let slices = album["slices"].as_array().expect("slices");
    assert_eq!(slices.len(), 1, "{slices:?}");
    let slice = &slices[0];
    let mut keys: Vec<&String> =
        slice.as_object().expect("a slice").keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "area_path",
            "area_stem",
            "area_title",
            "count",
            "first_record_path",
            "last_record",
            "lead"
        ]
    );
    assert_eq!(slice["area_path"], "dev.md");
    assert_eq!(slice["count"], 5);
    assert_eq!(slice["last_record"], "2026-12-05");
    assert_eq!(slice["first_record_path"], "topics/dev_one.md");
    // The project with no area above it and the two deleted roots.
    assert_eq!(album["needs_area"], 3);
    assert_eq!(album["records"], 8);

    assert!(report["capabilities"]
        .as_array()
        .expect("capabilities")
        .contains(&json!("album_root_field_v1")));
    // Open roots in root order. The closed project and the sub-project are
    // no choice for a new record.
    let row = |link: &str, title: &str, kind: &str, area: Value| {
        json!({
            "link": format!("[[{link}]]"),
            "note": format!("{link}.md"),
            "title": title,
            "kind": kind,
            "area": area,
        })
    };
    assert_eq!(
        report["roots"],
        json!([
            row("dev", "Dev", "area", json!("Dev")),
            row("bob", "Bob", "project", json!("Dev")),
            row("gtd", "GTD", "area", json!("GTD")),
            row("orphan", "Orphan", "project", Value::Null),
        ])
    );

    // A project filed under another area moves its records, with no write.
    let bob = vault.read("bob.md").replace("[[dev]]", "[[gtd]]");
    vault.write("bob.md", &bob);
    let (_, album) = vault.report(&[]);
    let counts: Vec<(&str, u64)> = album["slices"]
        .as_array()
        .expect("slices")
        .iter()
        .map(|slice| {
            (
                slice["area_stem"].as_str().expect("a stem"),
                slice["count"].as_u64().expect("a count"),
            )
        })
        .collect();
    assert_eq!(counts, [("dev", 2), ("gtd", 3)]);
    assert_eq!(album["needs_area"], 3);

    let (filtered, _) = vault.report(&["-a", "gtd"]);
    assert_eq!(filtered["albums"].as_array().map(Vec::len), Some(1));
    let shown = stdout(&vault.bob(&["albums", "list", "-a", "gtd"]));
    assert!(shown.contains("3 in GTD / 8"), "{shown}");
}

#[test]
fn only_a_root_field_album_lists_roots() {
    let album = TOPICS
        .replace(
            "    root:\n      label: Root",
            "    area:\n      label: Area",
        )
        .replace("values: root", "values: area");
    let vault = Vault::new("root-field-absent", &album);
    let (report, topics) = vault.report(&[]);
    assert_eq!(report.get("roots"), None, "{report}");
    assert_eq!(topics["walk_by_effective"], "area");
    assert_eq!(topics["group_field"], Value::Null);
    assert_eq!(topics["index_group_by"], Value::Null);
}

#[test]
fn choices_head_the_index_while_the_walk_goes_by_root() {
    let album =
        TOPICS.replace("---\n\n# Topics", &format!("{STATUS}---\n\n# Topics"));
    let vault = Vault::new("root-field-choices", &album);
    for (stem, status) in [("dev_one", "seen"), ("bob_one", "new")] {
        let path = format!("topics/{stem}.md");
        let text = vault.read(&path);
        vault.write(
            &path,
            &text.replacen(
                "created:",
                &format!("status: {status}\ncreated:"),
                1,
            ),
        );
    }
    vault.commit("statuses");
    vault.bob(&["albums", "sync"]);
    let index = vault.index();
    assert!(
        index.starts_with(
            "> [!records] 8 topics · 1 new · 1 seen · ⚠️ 6 need a status\n"
        ),
        "{index}"
    );
    let (_, topics) = vault.report(&[]);
    assert_eq!(topics["group_field"], "status");
    assert_eq!(topics["walk_by_effective"], "root");
    assert_eq!(stems(&topics["walk"]["order"]), WALK);
    vault.assert_settled("a second sync");
}

#[test]
fn walk_by_can_name_or_turn_off_the_root_field() {
    let vault = Vault::synced("root-field-walk-by", TOPICS);
    let mut by_title = WALK.to_vec();
    by_title.sort_unstable();
    for (field, authored, effective, origin, order) in [
        (
            json!("root"),
            json!("root"),
            json!("root"),
            "authored",
            WALK.to_vec(),
        ),
        (json!(false), Value::Null, Value::Null, "disabled", by_title),
        (
            Value::Null,
            Value::Null,
            json!("root"),
            "root_default",
            WALK.to_vec(),
        ),
    ] {
        let output =
            vault.update_album(json!([{"op": "walk_by.set", "field": field}]));
        assert_success(&output);
        let (_, album) = vault.report(&[]);
        assert_eq!(album["walk_by"], authored, "{field}");
        assert_eq!(album["walk_by_effective"], effective, "{field}");
        assert_eq!(album["walk_by_origin"], origin, "{field}");
        assert_eq!(stems(&album["walk"]["order"]), order, "{field}");
        // The index does not follow the walk.
        assert_eq!(vault.index(), INDEX, "{field}");
        vault.assert_settled(&format!("walk_by.set {field}"));
    }

    let refused =
        vault.update_album(json!([{"op": "walk_by.set", "field": "missing"}]));
    assert_eq!(
        refused.status.code(),
        Some(2),
        "{}",
        format_output(&refused)
    );
}

#[test]
fn every_writer_leaves_the_bytes_a_sync_would_write() {
    let vault = Vault::synced("root-field-writers", TOPICS);
    let tally = |vault: &Vault| {
        let index = vault.index();
        index.lines().next().expect("a tally").to_owned()
    };

    vault.bob(&["records", "new", "topic", "Dev two", "-s", "root=dev"]);
    vault.assert_settled("records new");
    assert_eq!(
        tally(&vault),
        "> [!records] 9 topics · 2 dev · 1 attic · 3 bob · 1 orphan · ⚠️ 2 need a root"
    );

    vault.bob(&["records", "update", "topic", "gone_one", "-s", "root=gtd"]);
    vault.assert_settled("records update");
    assert_eq!(
        tally(&vault),
        "> [!records] 9 topics · 2 dev · 1 attic · 3 bob · 1 GTD · 1 orphan · ⚠️ 1 needs a root"
    );

    vault.bob(&["capture", "--", "Bob ten @topics/\n- root:: bob"]);
    vault.assert_settled("capture");
    assert_eq!(
        tally(&vault),
        "> [!records] 10 topics · 2 dev · 1 attic · 4 bob · 1 GTD · 1 orphan · ⚠️ 1 needs a root"
    );

    let output = vault.update_album(json!([{
        "op": "field.add",
        "label": "Why",
        "kind": "text",
        "description": "Why it matters.",
    }]));
    assert_success(&output);
    vault.assert_settled("albums update");

    // A merge rebuilds the index of the album it writes into, so start each
    // one from an index that has gone stale.
    for (step, args) in [
        (
            "task merge",
            vec!["task", "merge", "-i", "topics/bob_one", "inbox:watch"],
        ),
        (
            "capture move",
            vec!["capture", "@inbox+clean > @topics/bob_two"],
        ),
    ] {
        let current = vault.read("topics.md");
        vault.write(
            "topics.md",
            &current.replace(">   - [[topics/dev_one|Dev one]]\n", ""),
        );
        vault.commit("an index with a row missing");
        vault.bob(&args);
        assert_eq!(vault.read("topics.md"), current, "{step}");
        vault.assert_settled(step);
    }
}
