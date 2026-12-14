//! Prose albums: the `prose:` binding as `bob` reports it.

use crate::support::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

const ALBUM: &str = r#"---
type: "[[album]]"
parent: "[[blog]]"
title: Zettel
summary: Pieces of one post.
tracks: false
prose:
  note: "[[post]]"
  sections:
    intro: preamble
record:
  noun: zettel
  fields:
    status:
      required: true
      values: {seed: Seed, to_write: To write, placed: Placed, later: Later, cut: Cut}
    claim: {required: true}
    section:
      values:
        intro: 🪝 Intro
        what: 🧱 What is it?
        parts: 🧩 The Parts
        memory: {label: 🧠 Memory, parent: parts}
        close: 🏁 Conclusion
    role:
      values: {anchor: Anchor, fold: Fold}
    host: {values: link}
    placement: {}
    order: {values: number}
---
"#;

const POST: &str = "---\ntype: \"[[prose]]\"\nparent: \"[[blog]]\"\ntitle: Why I Built It\nsummary: The post.\n---\n\nIt started small.\n\n## 1. What is it?\n\n## 2. The Parts\n\n### 2.1 Memory\n\nTODO\n";

struct Vault {
    _temp: TempDir,
    path: PathBuf,
}

impl Vault {
    fn new(name: &str) -> Self {
        let temp = TempDir::new(name);
        let path = temp.path().join("vault");
        let vault = Self { _temp: temp, path };
        vault.write("blog.md", "---\ntype: [[area]]\n---\n\n# Blog\n");
        vault.write("z.md", ALBUM);
        vault.write("post.md", POST);
        vault.record("webs", "to_write", "anchor", "memory", "order: 10\n");
        vault.record(
            "audits",
            "placed",
            "fold",
            "memory",
            "host: \"[[z/webs|Old Title]]\"\nplacement: one clause on logging\norder: 20\n",
        );
        vault.record("opening", "to_write", "fold", "intro", "");
        vault.record("dropped", "cut", "fold", "memory", "");
        vault
    }

    fn write(&self, name: &str, text: &str) {
        write_file(&self.path.join(name), text);
    }

    fn record(
        &self,
        stem: &str,
        status: &str,
        role: &str,
        section: &str,
        extra: &str,
    ) {
        self.write(
            &format!("z/{stem}.md"),
            &format!(
                "---\nparent: \"[[z]]\"\ntype: \"[[record]]\"\ntitle: {stem}\nstatus: {status}\nclaim: About {stem}.\nsection: {section}\nrole: {role}\n{extra}created: 2026-11-10\n---\n"
            ),
        );
    }

    fn bob(&self, args: &[&str]) -> Output {
        bob_command()
            .args(args)
            .env("BOB_DIR", &self.path)
            .env("NO_COLOR", "1")
            .env("BOB_NOW", "2026-11-10 12:00:00")
            .output()
            .expect("run bob")
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.bob(args);
        serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!("{error}: {}", String::from_utf8_lossy(&output.stderr))
        })
    }

    fn album(&self) -> Value {
        let payload = self.json(&["albums", "list", "-f", "json"]);
        payload["albums"]
            .as_array()
            .expect("albums")
            .iter()
            .find(|album| album["stem"] == "z")
            .expect("the album")
            .clone()
    }

    /// Prose findings from `bob albums check` as `(severity, code)`.
    fn check(&self) -> Vec<(String, String)> {
        findings(
            &self.json(&["albums", "check", "-f", "json"])["albums"],
            "issues",
        )
    }

    /// The same from `bob records check`, asserting it still exits 0.
    fn records_check(&self) -> Vec<(String, String)> {
        let args = ["records", "check", "zettel", "-f", "json"];
        assert_eq!(self.bob(&args).status.code(), Some(0));
        findings(&self.json(&args)["types"], "findings")
    }
}

fn findings(groups: &Value, key: &str) -> Vec<(String, String)> {
    let mut found = groups
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|group| group[key].as_array().expect("findings").clone())
        .filter(|finding| {
            finding["code"]
                .as_str()
                .is_some_and(|code| code.starts_with("album_prose_"))
        })
        .map(|finding| {
            let text = |key: &str| finding[key].as_str().unwrap().to_owned();
            (text("severity"), text("code"))
        })
        .collect::<Vec<_>>();
    found.sort();
    found
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(severity, code)| {
            ((*severity).to_owned(), format!("album_prose_{code}"))
        })
        .collect()
}

#[test]
fn list_json_publishes_the_beat_plan() {
    let vault = Vault::new("prose-album-json");
    let payload = vault.json(&["albums", "list", "-f", "json"]);
    assert!(payload["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("prose_albums_v1")));

    let prose = vault.album()["prose"].clone();
    assert_eq!(prose["note"], "post.md");
    assert_eq!(prose["note_title"], "Why I Built It");
    assert_eq!(prose["section_field"], "section");
    assert_eq!(prose["state"], "ready");
    assert_eq!(prose["counts"], json!({"placed": 1, "active": 3}));
    assert_eq!(prose["attention"], json!([]));
    assert_eq!(prose["unsectioned"], json!([]));

    let outline = prose["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|section| {
            json!([
                section["value"],
                section["depth"],
                section["heading"]["state"],
                section["heading"]["line"],
                section["placed"],
                section["active"],
            ])
        })
        .collect::<Vec<_>>();
    assert_eq!(
        outline,
        [
            json!(["intro", 0, "preamble", 8, 0, 1]),
            json!(["what", 0, "matched", 10, 0, 0]),
            json!(["parts", 0, "matched", 12, 0, 0]),
            json!(["memory", 1, "matched", 14, 1, 2]),
            json!(["close", 0, "missing", null, 0, 0]),
        ]
    );
    let memory = &prose["sections"][3];
    assert_eq!(memory["heading"]["text"], "2.1 Memory");
    assert_eq!(memory["label"], "🧠 Memory");

    // A nested beat's position says its section and host.
    let mut fold = memory["anchors"][0]["folds"][0].clone();
    let fingerprint = fold["fingerprint"].take();
    assert_eq!(
        fold,
        json!({
            "stem": "audits",
            "path": "z/audits.md",
            "title": "audits",
            "status": "placed",
            "role": "fold",
            "order": 20,
            "cue": "one clause on logging",
            "lead": "About audits.",
            "fingerprint": null,
        })
    );
    // One report is enough to write: the guard accepts this fingerprint.
    let shown =
        vault.json(&["records", "show", "zettel", "audits", "-f", "json"]);
    assert_eq!(shown["record"]["fingerprint"], fingerprint);

    let cut = &prose["parked"]["cut"][0];
    assert_eq!(cut["stem"], "dropped");
    assert_eq!(cut["section"], "memory");
    assert_eq!(cut["host"], Value::Null);
    assert_eq!(prose["sections"][0]["loose"][0]["stem"], "opening");
}

#[test]
fn an_unbound_album_has_no_prose_object_and_keeps_its_fingerprint() {
    let vault = Vault::new("prose-album-unbound");
    let bound = vault.album();
    let (head, rest) = ALBUM.split_once("prose:\n").unwrap();
    let (_, tail) = rest.split_once("record:\n").unwrap();
    vault.write("z.md", &format!("{head}record:\n{tail}"));
    let unbound = vault.album();
    assert!(unbound.get("prose").is_none());
    assert_ne!(bound["schema_fingerprint"], unbound["schema_fingerprint"]);
    assert_eq!(vault.check(), []);
    assert_eq!(vault.records_check(), []);
}

#[test]
fn both_checks_report_the_same_problems() {
    let vault = Vault::new("prose-album-check");
    // A healthy album only hears about the draft: no Conclusion heading yet,
    // and two beats without a cue.
    let drift =
        pairs(&[("info", "heading_missing"), ("info", "placement_missing")]);
    assert_eq!(vault.check(), drift);
    assert_eq!(vault.records_check(), drift);
    let output = vault.bob(&["records", "check", "zettel"]);
    let human = String::from_utf8_lossy(&output.stdout).into_owned();
    // Info never reads as an error, and never counts as one.
    assert!(human.contains("0 errors"), "{human}");
    assert!(human.contains("INFO · prose.sections"), "{human}");
    assert!(!human.contains("ERROR"), "{human}");

    vault.write("post.md", &format!("{POST}\n## 3. Memory\n"));
    vault.record("roleless", "to_write", "", "what", "");
    vault.record(
        "lost",
        "to_write",
        "fold",
        "memory",
        "host: \"[[elsewhere/webs]]\"\n",
    );
    let broken = pairs(&[
        ("info", "heading_duplicate"),
        ("info", "heading_missing"),
        ("info", "placement_missing"),
        ("warning", "host_invalid"),
        ("warning", "role_required"),
    ]);
    assert_eq!(vault.check(), broken);
    assert_eq!(vault.records_check(), broken);
    assert_eq!(
        vault.album()["prose"]["attention"]
            .as_array()
            .unwrap()
            .iter()
            .map(|notice| json!([notice["stem"], notice["code"]]))
            .collect::<Vec<_>>(),
        [
            json!(["roleless", "prose_role_required"]),
            json!(["lost", "prose_host_invalid"]),
        ]
    );
}

#[test]
fn a_held_binding_holds_only_the_prose_behavior() {
    let vault = Vault::new("prose-album-held");
    let healthy = vault.album();
    for (from, to, code, note) in [
        (
            "note: \"[[post]]\"",
            "note: \"[[gone]]\"",
            "note_missing",
            Value::Null,
        ),
        (
            "note: \"[[post]]\"",
            "note: \"[[blog]]\"",
            "note_not_prose",
            json!("blog.md"),
        ),
        (
            "note: \"[[post]]\"",
            "note: \"[[post]]\"\n  section_field: claim",
            "section_field_not_choices",
            json!("post.md"),
        ),
        ("note: \"[[post]]\"", "note: post", "invalid", Value::Null),
    ] {
        vault.write("z.md", &ALBUM.replace(from, to));
        let album = vault.album();
        assert_eq!(
            album["prose"],
            json!({
                "note": note,
                "note_title": null,
                "section_field": if code == "section_field_not_choices" {
                    "claim"
                } else {
                    "section"
                },
                "state": "held",
            }),
            "{code}"
        );
        let held = pairs(&[("warning", code)]);
        assert_eq!(vault.check(), held);
        assert_eq!(vault.records_check(), held);
        for key in ["records", "groups", "walk", "index", "group_field"] {
            assert_eq!(album[key], healthy[key], "{code}: {key}");
        }
    }

    // Two albums that name one note are both held.
    vault.write("z.md", ALBUM);
    vault.write("y.md", &ALBUM.replace("noun: zettel", "noun: scrap"));
    assert_eq!(vault.album()["prose"]["state"], "held");
    assert_eq!(
        vault.check(),
        pairs(&[("warning", "note_duplicate"), ("warning", "note_duplicate")])
    );
}

#[test]
fn reporting_never_writes_the_bound_note() {
    let vault = Vault::new("prose-album-bytes");
    let read = |path: &Path| fs::read(path).expect("read note");
    let post = vault.path.join("post.md");
    let before = read(&post);
    vault.album();
    vault.check();
    vault.records_check();
    vault.bob(&["albums", "sync", "-d"]);
    assert_eq!(read(&post), before);
}
