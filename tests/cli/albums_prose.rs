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

    // Align's additions: each matched heading's level, where a missing
    // section's heading would go, the headings no section claims, and how
    // many Align items would write by default.
    let headings = prose["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|section| section["heading"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        headings,
        [
            json!({"state": "preamble", "text": null, "line": 8}),
            json!({"state": "matched", "text": "1. What is it?", "line": 10, "level": 2}),
            json!({"state": "matched", "text": "2. The Parts", "line": 12, "level": 2}),
            json!({"state": "matched", "text": "2.1 Memory", "line": 14, "level": 3}),
            json!({"state": "missing", "text": null, "line": null, "insert_line": 17}),
        ]
    );
    assert_eq!(prose["unmatched_headings"], json!([]));
    assert_eq!(prose["align"], json!({"pending": 0, "order_drift": false}));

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
fn list_json_reports_headings_no_section_claims() {
    let vault = Vault::new("prose-album-unmatched");
    vault.write(
        "post.md",
        &format!(
            "{POST}\n## 3. Why *now*?\n\n> [!summary] The timing.\n\n#### 3.0.1 A detail\n\n## 4. Conclusion\n"
        ),
    );
    let prose = vault.album()["prose"].clone();
    assert_eq!(
        prose["unmatched_headings"],
        json!([
            {
                "line": 18,
                "text": "3. Why *now*?",
                "level": 2,
                "parent": null,
                "depth": 0,
                "action": "add",
                "item": "h18",
            },
            {
                "line": 22,
                "text": "3.0.1 A detail",
                "level": 4,
                "parent": "why_now",
                "depth": 1,
                "action": "skip",
                "item": "h22",
            },
        ])
    );
    assert_eq!(prose["align"], json!({"pending": 1, "order_drift": false}));
    assert_eq!(prose["sections"][4]["heading"]["line"], 24);
    // The note is only read.
    assert!(fs::read_to_string(vault.path.join("post.md"))
        .unwrap()
        .ends_with("## 4. Conclusion\n"));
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
    vault.bob(&["prose", "cues", "post"]);
    assert_eq!(read(&post), before);
}

impl Vault {
    /// `bob prose cues ARGS` as `(exit code, stdout, stderr)`.
    fn cues(&self, args: &[&str]) -> (i32, String, String) {
        let output = self.bob(&[&["prose", "cues"], args].concat());
        (
            output.status.code().expect("exit code"),
            String::from_utf8(output.stdout).expect("stdout"),
            String::from_utf8(output.stderr).expect("stderr"),
        )
    }
}

#[test]
fn cues_prints_the_story_with_leads_cues_and_ticks() {
    let vault = Vault::new("prose-cues-human");
    vault.record("core", "placed", "anchor", "what", "placement: define it\n");
    vault.record(
        "lost",
        "to_write",
        "fold",
        "memory",
        "host: \"[[elsewhere/webs]]\"\nplacement: one long cue that keeps every one of its words, because it is the line the author writes from\n",
    );
    vault.record("seeded", "seed", "", "what", "");
    let (code, page, errors) = vault.cues(&["post"]);
    assert_eq!((code, errors.as_str()), (0, ""));
    assert_eq!(
        page,
        "\
Beats · Why I Built It · 2 of 5 placed · 1 to fix
  fed by Zettel · z.md

  🪝 Intro · before the first heading  0/1
    📎 opening

✓ 1. What is it?  1/1
✓   ⚓ core — define it

  2. The Parts

    2.1 Memory  1/3
      ⚓ webs
         About webs.
✓        📎 audits — one clause on logging
      📎 lost — one long cue that keeps every one of its words, because it is the line the author
         writes from

  🏁 Conclusion · no heading yet

Parked · 🌱 1 seed · ✂️ 1 cut

To fix
  ! “lost” names host [[elsewhere/webs]], which isn't in this album; pick an anchor from its own
    section
"
    );

    let colored = bob_command()
        .args(["prose", "cues", "post", "-s", "memory"])
        .env("BOB_DIR", &vault.path)
        .env_remove("NO_COLOR")
        .env("CLICOLOR_FORCE", "1")
        .output()
        .expect("run bob");
    let colored = String::from_utf8(colored.stdout).expect("stdout");
    // Open headings are bright, and a placed beat dims to one line.
    assert!(
        colored.contains("\u{1b}[36;1m2.1 Memory\u{1b}[0m"),
        "{colored}"
    );
    assert!(
        colored.contains(
            "\u{1b}[32;1m✓\u{1b}[0m\u{1b}[2m      📎 audits — one clause on logging\u{1b}[0m\n"
        ),
        "{colored}"
    );
}

#[test]
fn cues_json_is_the_list_object_and_sections_narrow_it() {
    let vault = Vault::new("prose-cues-json");
    vault.record("homeless", "to_write", "anchor", "", "");
    vault.record("core", "placed", "anchor", "what", "");
    vault.record("cut_core", "cut", "anchor", "what", "");
    let whole = vault.album()["prose"].clone();
    assert_eq!(vault.json(&["prose", "cues", "post", "-f", "json"]), whole);

    let narrow = |section: &str| {
        vault.json(&["prose", "cues", "post", "-f", "json", "-s", section])
    };
    // A parent brings its subsections; nothing outside it is listed.
    let parts = narrow("2");
    assert_eq!(
        parts["sections"],
        json!([whole["sections"][2], whole["sections"][3]])
    );
    assert_eq!(parts["counts"], json!({"placed": 1, "active": 2}));
    assert_eq!(parts["unsectioned"], json!([]));
    assert_eq!(parts["attention"], json!([]));
    assert_eq!(parts["parked"]["cut"].as_array().unwrap().len(), 1);
    assert_eq!(parts["parked"]["cut"][0]["stem"], "dropped");
    assert_eq!(parts["note_title"], whole["note_title"]);

    // A section answers to its key, its number, and its words.
    let memory = narrow("memory");
    assert_eq!(memory["sections"], json!([whole["sections"][3]]));
    for name in ["2.1", "§2.1", "2.1 Memory", "🧠 MEMORY"] {
        assert_eq!(narrow(name), memory, "{name}");
    }
    assert_eq!(narrow("preamble"), narrow("intro"));
    assert_eq!(narrow("Conclusion"), narrow("close"));
    let (_, page, _) = vault.cues(&["post", "-s", "2.1"]);
    assert!(
        page.starts_with(
            "Beats · Why I Built It · 1 of 2 placed in 2.1 Memory\n"
        ),
        "{page}"
    );
}

#[test]
fn cues_names_near_sections_when_none_matches() {
    let vault = Vault::new("prose-cues-sections");
    let miss = |section: &str| {
        let (code, page, errors) = vault.cues(&["post", "-s", section]);
        assert_eq!((code, page.as_str()), (2, ""), "{section}");
        errors
    };
    assert_eq!(
        miss("memroy"),
        "bob prose: post.md: no section \"memroy\"; near matches: memory (2.1 Memory)\n"
    );
    // Nothing is near, so every section is offered.
    assert_eq!(
        miss("9.9"),
        "bob prose: post.md: no section \"9.9\"; choose from intro (🪝 Intro), what (1. What is it?), parts (2. The Parts), memory (2.1 Memory), close (🏁 Conclusion)\n"
    );
    // Two choices with one label need their keys.
    vault.write(
        "z.md",
        &ALBUM.replace("close: 🏁 Conclusion", "close: 🏁 The Parts"),
    );
    assert_eq!(
        miss("the parts"),
        "bob prose: post.md: \"the parts\" names several sections; use one key: parts (2. The Parts), close (2. The Parts)\n"
    );
    assert_eq!(vault.cues(&["post", "-s", "parts"]).0, 0);
}

#[test]
fn cues_says_how_to_bind_a_note_that_has_no_usable_album() {
    let vault = Vault::new("prose-cues-unbound");
    vault.write("drafts/other.md", POST);
    let refused = |args: &[&str]| {
        let (code, page, errors) = vault.cues(args);
        assert_eq!(code, 2, "{args:?}");
        (page, errors)
    };
    let bind = "bob prose: no album feeds drafts/other.md; to bind one, press `b` in the album's card editor in Obsidian, or send this op with `bob albums update ALBUM`:\n\n{\"op\":\"prose.set\",\"note\":\"[[drafts/other]]\"}\n\nEither way bob also adds the beat fields the album lacks. By hand, add this to the album note's frontmatter:\n\nprose:\n  note: \"[[drafts/other]]\"\n";
    for format in ["human", "json"] {
        assert_eq!(
            refused(&["other", "-f", format]),
            (String::new(), bind.to_owned())
        );
    }
    assert_eq!(
        refused(&["z"]).1,
        "bob prose: z.md is an album, and it feeds post.md; run `bob prose cues post`\n"
    );
    assert!(refused(&["blog"]).1.contains("blog.md is not a prose note"));

    // A mistyped link reads as unbound, so the album's own problem shows.
    vault.write("z.md", &ALBUM.replace("[[post]]", "[[psot]]"));
    let (_, errors) = refused(&["post"]);
    assert!(errors.contains("no album feeds post.md"), "{errors}");
    assert!(
        errors.contains("z.md: prose.note [[psot]] doesn't exist"),
        "{errors}"
    );

    // A held binding says why, and its JSON is still the list's object.
    vault.write("z.md", ALBUM);
    vault.write("y.md", &ALBUM.replace("noun: zettel", "noun: scrap"));
    let (page, errors) = refused(&["post"]);
    assert_eq!(page, "");
    assert!(errors.contains("bob prose: y.md: post.md is also named by z.md"));
    assert!(errors.contains("bob prose: z.md: post.md is also named by y.md"));
    let (page, _) = refused(&["post", "-f", "json"]);
    assert_eq!(
        serde_json::from_str::<Value>(&page).expect("held JSON"),
        vault.album()["prose"]
    );
}

#[test]
fn cues_reports_files_it_cannot_read() {
    let vault = Vault::new("prose-cues-unreadable");
    let garble = |name: &str| {
        fs::write(vault.path.join(name), b"---\ntitle: \xff\n---\n")
            .expect("write bad bytes");
    };
    garble("z/dropped.md");
    let (code, page, errors) = vault.cues(&["post"]);
    assert_eq!(code, 1);
    assert!(page.contains("📎 audits"), "{page}");
    assert!(errors.contains("z/dropped.md"), "{errors}");
    garble("post.md");
    let (code, page, errors) = vault.cues(&["post"]);
    assert_eq!((code, page.as_str()), (2, ""));
    assert!(errors.contains("post.md can't be read"), "{errors}");
}
