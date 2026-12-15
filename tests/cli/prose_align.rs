//! `bob prose align`: preview, guarded album-only writes, and refusals.

use crate::support::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

const NOW: &str = "2026-12-14 12:00:00";

/// The prose contract fields, so a `prose.set` scaffolds nothing.
const CONTRACT: &str = "    status:\n      required: true\n      values: {seed: Seed, to_write: To write, placed: Placed, later: Later, cut: Cut}\n    claim: {required: true}\n    role:\n      values: {anchor: Anchor, fold: Fold}\n    host: {values: link}\n    placement: {}\n    order: {values: number}\n";

/// Section choices that trail the note: no `why_now` or `gates`, `future`
/// renamed in the note, and a `close` exception that repeats its label.
const SECTIONS: &str = "        intro: 🪝 Intro\n        what: 🧱 What is it?\n        parts: 🧩 The Parts\n        memory: {label: 🧠 Memory, parent: parts}\n        future: 🔮 Future Work\n        close: 🏁 Conclusion\n";

/// Line numbers: `## 2. Why now?` is 12, `### 3.2 Gates` 20, and
/// `## 4. Plans ahead` 22.
const POST: &str = "---\ntype: \"[[prose]]\"\nparent: \"[[blog]]\"\ntitle: Why I Built It\nsummary: The post.\n---\n\nIt started small.\n\n## 1. What is it?\n\n## 2. Why now?\n\n> [!summary] The timing.\n\n## 3. The Parts\n\n### 3.1 Memory\n\n### 3.2 Gates\n\n## 4. Plans ahead\n\n## 5. Conclusion\n";

fn album(sections: &str) -> String {
    format!(
        "---\ntype: \"[[album]]\"\nparent: \"[[blog]]\"\ntitle: Zettel\nsummary: Pieces of one post.\ntracks: false\nprose:\n  note: \"[[post]]\"\n  sections:\n    intro: preamble\n    close: Conclusion\nrecord:\n  noun: zettel\n  fields:\n{CONTRACT}    section:\n      values:\n{sections}---\n"
    )
}

struct Vault {
    temp: TempDir,
    path: PathBuf,
}

impl Vault {
    /// A synced vault whose album `z` is bound to `post`.
    fn new(name: &str) -> Self {
        Self::with_album(name, &album(SECTIONS))
    }

    fn with_album(name: &str, album: &str) -> Self {
        let temp = TempDir::new(name);
        let (path, _remote, _peer) = init_vault_sync_pair(&temp);
        let vault = Self { temp, path };
        vault.write("blog.md", "---\ntype: \"[[area]]\"\n---\n\n# Blog\n");
        vault.write("z.md", album);
        vault.write("post.md", POST);
        vault.record("webs", "memory");
        vault.record("opening", "intro");
        vault.commit("align fixture");
        // Writes keep the album's records index current; start from one.
        let synced = vault.bob(&["albums", "sync", "-f", "json"]);
        assert_eq!(synced.status.code(), Some(0), "{}", format_output(&synced));
        vault
    }

    fn write(&self, name: &str, text: &str) {
        write_file(&self.path.join(name), text);
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path.join(name)).expect("read")
    }

    fn record(&self, stem: &str, section: &str) {
        self.write(
            &format!("z/{stem}.md"),
            &format!(
                "---\nparent: \"[[z]]\"\ntype: \"[[record]]\"\ntitle: {stem}\nstatus: to_write\nclaim: About {stem}.\nsection: {section}\nrole: anchor\ncreated: 2026-12-01\n---\n"
            ),
        );
    }

    fn commit(&self, message: &str) {
        git_in(&self.path, ["add", "-A"]);
        git_in(&self.path, ["commit", "-q", "-m", message]);
        git_in(&self.path, ["push", "-q"]);
    }

    fn head(&self) -> String {
        stdout(&git_in(&self.path, ["rev-parse", "HEAD"]))
            .trim()
            .to_owned()
    }

    fn post_hash(&self) -> String {
        sha256_file(&self.path.join("post.md"))
    }

    fn bob(&self, args: &[&str]) -> Output {
        let home = self.temp.path().join("home-dir");
        fs::create_dir_all(&home).expect("create home");
        bob_command()
            .args(args)
            .env("BOB_DIR", &self.path)
            .env("BOB_NOW", NOW)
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
            .output()
            .expect("run bob")
    }

    /// `bob prose align ARGS -f json` as `(exit code, payload)`.
    fn align(&self, args: &[&str]) -> (i32, Value) {
        let output =
            self.bob(&[&["prose", "align"], args, &["-f", "json"]].concat());
        let payload =
            serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
                panic!("expected JSON ({error}):\n{}", format_output(&output))
            });
        (output.status.code().expect("exit code"), payload)
    }

    /// The album's section choices as `(key, label, parent, description)`.
    fn choices(&self) -> Vec<(String, String, Option<String>, Option<String>)> {
        let list = self.bob(&["albums", "list", "-f", "json"]);
        let payload: Value =
            serde_json::from_slice(&list.stdout).expect("json");
        let album = payload["albums"]
            .as_array()
            .expect("albums")
            .iter()
            .find(|album| album["stem"] == "z")
            .expect("album z")
            .clone();
        let field = album["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["key"] == "section")
            .expect("section field")
            .clone();
        field["choices"]
            .as_array()
            .expect("choices")
            .iter()
            .map(|choice| {
                let text = |key: &str| choice[key].as_str().map(str::to_owned);
                (
                    text("value").expect("value"),
                    text("label").expect("label"),
                    text("parent"),
                    text("description"),
                )
            })
            .collect()
    }

    fn keys(&self) -> Vec<String> {
        self.choices().into_iter().map(|choice| choice.0).collect()
    }
}

/// `(id, kind, action)` per item.
fn items(payload: &Value) -> Vec<(String, String, String)> {
    payload["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            let text = |key: &str| item[key].as_str().expect(key).to_owned();
            (text("id"), text("kind"), text("action"))
        })
        .collect()
}

fn triples(expected: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    expected
        .iter()
        .map(|(id, kind, action)| {
            ((*id).to_owned(), (*kind).to_owned(), (*action).to_owned())
        })
        .collect()
}

fn token(payload: &Value) -> String {
    payload["expect"].as_str().expect("expect token").to_owned()
}

fn choice(
    key: &str,
    label: &str,
    parent: Option<&str>,
    description: Option<&str>,
) -> (String, String, Option<String>, Option<String>) {
    (
        key.to_owned(),
        label.to_owned(),
        parent.map(str::to_owned),
        description.map(str::to_owned),
    )
}

#[test]
fn preview_lists_each_item_and_writes_nothing() {
    let vault = Vault::new("prose-align-preview");
    let head = vault.head();
    let album = vault.read("z.md");

    let (code, payload) = vault.align(&["post"]);
    assert_eq!(code, 0);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["command"], "prose.align");
    assert_eq!(
        (&payload["ok"], &payload["state"]),
        (&json!(true), &json!("plan"))
    );
    assert_eq!(payload["album"]["stem"], "z");
    assert_eq!(
        payload["note"],
        json!({"path": "post.md", "title": "Why I Built It"})
    );
    assert!(token(&payload).starts_with("sha256:"));
    assert_eq!(payload["pending"], 4);
    assert_eq!(
        items(&payload),
        triples(&[
            ("h12", "heading", "add"),
            ("h20", "heading", "add"),
            ("p:future", "rename_pair", "relabel"),
            ("x:close", "exception", "clean"),
        ])
    );
    let why = &payload["items"][0];
    assert_eq!(
        why["heading"],
        json!({"line": 12, "text": "2. Why now?", "level": 2})
    );
    assert_eq!(why["key"], "why_now");
    assert_eq!(why["parent"], Value::Null);
    assert_eq!(why["position"], 2);
    assert_eq!(why["description"], "The timing.");
    assert_eq!(
        why["actions"],
        json!(["add", "skip", "map:c:future", "relabel:c:future"])
    );
    assert_eq!(
        why["summary"],
        "add “Why now?” at the top level as a new section"
    );
    let gates = &payload["items"][1];
    assert_eq!(
        (&gates["parent"], &gates["depth"]),
        (&json!("parts"), &json!(1))
    );
    assert_eq!(gates["description"], Value::Null);
    let pair = &payload["items"][2];
    assert_eq!(
        pair["choice"],
        json!({"value": "future", "label": "🔮 Future Work"})
    );
    assert_eq!(pair["actions"], json!(["relabel", "map", "split"]));
    assert_eq!(
        payload["ops"]
            .as_array()
            .expect("ops")
            .iter()
            .map(|op| op["op"].as_str().expect("op"))
            .collect::<Vec<_>>(),
        ["choice.set", "choice.add", "choice.add", "prose.set"]
    );
    // The preview plans the same envelope read-only.
    let update = &payload["update"];
    assert_eq!(
        (&update["ok"], &update["dry_run"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(update["changes"][0]["path"], "z.md");
    assert_eq!(payload["error"], Value::Null);

    let human = vault.bob(&["prose", "align", "post"]);
    assert_eq!(human.status.code(), Some(0), "{}", format_output(&human));
    let text = stdout(&human);
    for line in [
        "Align · Why I Built It · 4 to change",
        "  album Zettel · z.md",
        "  + h12       add “Why now?” at the top level as a new section",
        "              add · or skip, map:c:future, relabel:c:future",
        "  + h20       add “Gates” under “🧩 The Parts” as a new section",
        "  ~ p:future  rename “🔮 Future Work” to “Plans ahead” to match the heading on line 22",
        "  ~ x:close   drop prose.sections.close: it repeats the label of “🏁 Conclusion”",
        "Preview; nothing written. To apply: bob prose align post -w",
    ] {
        assert!(text.lines().any(|row| row == line), "{line:?} in:\n{text}");
    }

    assert_eq!(vault.head(), head);
    assert_eq!(vault.read("z.md"), album);
    assert_eq!(vault.read("post.md"), POST);
}

#[test]
fn write_adds_sections_and_aligning_again_changes_nothing() {
    let vault = Vault::new("prose-align-write");
    let post = vault.post_hash();
    let (_, preview) = vault.align(&["post"]);

    let (code, applied) = vault.align(&["post", "-w", "-e", &token(&preview)]);
    assert_eq!(code, 0, "{applied:#}");
    assert_eq!(applied["state"], "applied");
    assert_eq!(applied["update"]["ok"], true);
    assert_eq!(applied["update"]["changes"][0]["path"], "z.md");
    assert_eq!(vault.post_hash(), post);
    assert_eq!(
        vault.choices(),
        [
            choice("intro", "🪝 Intro", None, None),
            choice("what", "🧱 What is it?", None, None),
            choice("why_now", "Why now?", None, Some("The timing.")),
            choice("parts", "🧩 The Parts", None, None),
            choice("memory", "🧠 Memory", Some("parts"), None),
            choice("gates", "Gates", Some("parts"), None),
            choice("future", "🔮 Plans ahead", None, None),
            choice("close", "🏁 Conclusion", None, None),
        ]
    );
    assert!(!vault.read("z.md").contains("close: Conclusion"));

    // Idempotence: nothing is left to propose, and a write writes nothing.
    let head = vault.head();
    let album = vault.read("z.md");
    let (code, again) = vault.align(&["post"]);
    assert_eq!(code, 0);
    assert_eq!(
        (&again["state"], &again["pending"]),
        (&json!("aligned"), &json!(0))
    );
    assert_eq!(items(&again), []);
    assert_eq!(again["ops"], json!([]));
    let (code, rewrite) = vault.align(&["post", "-w", "-e", &token(&again)]);
    assert_eq!(code, 0);
    assert_eq!(
        (&rewrite["state"], &rewrite["update"]),
        (&json!("aligned"), &Value::Null)
    );
    assert_eq!(vault.head(), head);
    assert_eq!(vault.read("z.md"), album);
    assert_eq!(vault.post_hash(), post);

    let human = vault.bob(&["prose", "align", "post"]);
    assert_eq!(human.status.code(), Some(0));
    assert!(
        stdout(&human).ends_with("✓ Outline and album agree\n"),
        "{}",
        stdout(&human)
    );
}

#[test]
fn replaying_the_inverse_ops_restores_the_album_bytes() {
    let vault = Vault::new("prose-align-undo");
    let original = vault.read("z.md");
    let post = vault.post_hash();

    let (code, applied) = vault.align(&["post", "-w"]);
    assert_eq!(code, 0, "{applied:#}");
    assert_ne!(vault.read("z.md"), original);
    let update = &applied["update"];
    let undo = json!({
        "schema_version": 1,
        "expect": update["after_fingerprint"],
        "ops": update["inverse_ops"],
    });
    let input = vault.temp.path().join("undo.json");
    fs::write(&input, undo.to_string()).expect("write undo");
    let undone = vault.bob(&[
        "albums",
        "update",
        "z",
        "-f",
        "json",
        "-i",
        input.to_str().expect("path"),
    ]);
    assert_eq!(undone.status.code(), Some(0), "{}", format_output(&undone));
    assert_eq!(vault.read("z.md"), original);
    assert_eq!(vault.post_hash(), post);
}

#[test]
fn a_token_from_before_an_edit_refuses_and_writes_nothing() {
    let vault = Vault::new("prose-align-stale");
    let (_, preview) = vault.align(&["post"]);
    let stale = token(&preview);

    // The note changed after the preview.
    vault.write("post.md", &format!("{POST}\nA new last line.\n"));
    vault.commit("edit the post");
    let head = vault.head();
    let album = vault.read("z.md");
    let (code, refused) = vault.align(&["post", "-w", "-e", &stale]);
    assert_eq!(code, 2);
    assert_eq!(
        (&refused["ok"], &refused["state"]),
        (&json!(false), &json!("refused"))
    );
    assert_eq!(refused["error"]["code"], "align_stale");
    assert_ne!(
        token(&refused),
        stale,
        "the refusal carries the fresh token"
    );
    assert_eq!(vault.head(), head);
    assert_eq!(vault.read("z.md"), album);

    // The album's schema changed after the preview.
    let (_, preview) = vault.align(&["post"]);
    let edited = album.replace("claim: {required: true}", "claim: {}");
    assert_ne!(edited, album);
    vault.write("z.md", &edited);
    vault.commit("edit the album");
    let (code, refused) = vault.align(&["post", "-w", "-e", &token(&preview)]);
    assert_eq!(code, 2);
    assert_eq!(refused["error"]["code"], "align_stale");

    let human = vault.bob(&["prose", "align", "post", "-w", "-e", &stale]);
    assert_eq!(human.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&human.stderr).contains(
            "bob prose: the note or its album changed since the preview"
        ),
        "{}",
        format_output(&human)
    );
}

#[test]
fn overrides_choose_another_action_per_item() {
    // `old` has a record and no heading, so it can't be removed.
    let sections =
        format!("{SECTIONS}        old: {{label: Old idea, parent: what}}\n");
    let vault = Vault::with_album("prose-align-overrides", &album(&sections));
    vault.record("stale_idea", "old");
    vault.commit("a record in old");

    let (code, preview) = vault.align(&["post"]);
    assert_eq!(code, 0);
    let old = preview["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == "c:old")
        .expect("c:old")
        .clone();
    assert_eq!(old["actions"], json!(["leave"]));
    let (code, refused) = vault.align(&["post", "-a", "c:old=remove"]);
    assert_eq!(code, 2);
    assert_eq!(refused["error"]["code"], "align_action_unknown");
    assert_eq!(
        refused["error"]["message"],
        "c:old can't \"remove\"; it takes leave"
    );
    let (code, refused) = vault.align(&["post", "-a", "h99=add"]);
    assert_eq!(code, 2);
    assert_eq!(refused["error"]["code"], "align_action_unknown");
    let (code, refused) = vault.align(&[
        "post",
        "-a",
        "h12=map:c:old",
        "-a",
        "h20=relabel:c:old",
    ]);
    assert_eq!(code, 2);
    assert_eq!(refused["error"]["code"], "align_action_conflict");

    // A chosen action shows in the preview before it is written.
    let (_, chosen) = vault.align(&[
        "post",
        "-a",
        "h20=skip",
        "-a",
        "p:future=map",
        "-a",
        "h12=relabel:c:old",
    ]);
    assert_eq!(
        items(&chosen),
        triples(&[
            ("h12", "heading", "relabel:c:old"),
            ("c:old", "album_only", "leave"),
            ("h20", "heading", "skip"),
            ("p:future", "rename_pair", "map"),
            ("x:close", "exception", "clean"),
        ])
    );
    assert_eq!(
        chosen["items"][2]["summary"],
        "leave “Gates” out of the album"
    );
    assert_eq!(chosen["pending"], 3);

    let post = vault.post_hash();
    let (code, applied) = vault.align(&[
        "post",
        "-a",
        "h20=skip",
        "-a",
        "p:future=map",
        "-a",
        "h12=relabel:c:old",
        "-w",
        "-e",
        &token(&chosen),
    ]);
    assert_eq!(code, 0, "{applied:#}");
    assert_eq!(vault.post_hash(), post);
    let choices = vault.choices();
    assert!(choices.contains(&choice("old", "Why now?", Some("what"), None)));
    assert!(choices.contains(&choice("future", "🔮 Future Work", None, None)));
    assert!(!vault.keys().contains(&"gates".to_owned()));
    let album = vault.read("z.md");
    assert!(album.contains("    future: Plans ahead\n"), "{album}");
    assert!(!album.contains("close: Conclusion"), "{album}");
}

#[test]
fn describe_sets_or_clears_a_new_sections_description() {
    let vault = Vault::new("prose-align-describe");
    let (code, preview) =
        vault.align(&["post", "-d", "h12=", "-d", "h20=Where the gates go."]);
    assert_eq!(code, 0);
    assert_eq!(preview["items"][0]["description"], Value::Null);
    assert_eq!(preview["items"][1]["description"], "Where the gates go.");
    let (code, refused) =
        vault.align(&["post", "-d", "x:close=Nothing to add."]);
    assert_eq!(code, 2);
    assert_eq!(refused["error"]["code"], "align_action_unknown");

    let (code, _) = vault.align(&[
        "post",
        "-d",
        "h12=",
        "-d",
        "h20=Where the gates go.",
        "-w",
    ]);
    assert_eq!(code, 0);
    let choices = vault.choices();
    assert!(choices.contains(&choice("why_now", "Why now?", None, None)));
    assert!(choices.contains(&choice(
        "gates",
        "Gates",
        Some("parts"),
        Some("Where the gates go.")
    )));
}

#[test]
fn a_section_narrows_the_plan_and_the_write_to_its_subtree() {
    let vault = Vault::new("prose-align-section");
    for query in ["parts", "3", "The Parts"] {
        let (code, narrowed) = vault.align(&["post", "-s", query]);
        assert_eq!(code, 0, "{query}");
        assert_eq!(narrowed["section"], "parts");
        assert_eq!(items(&narrowed), triples(&[("h20", "heading", "add")]));
        assert_eq!(narrowed["pending"], 1);
    }
    let (code, refused) = vault.align(&["post", "-s", "nowhere"]);
    assert_eq!(code, 2);
    assert_eq!(refused["error"]["code"], "align_section_unknown");

    let (code, _) = vault.align(&["post", "-s", "parts", "-w"]);
    assert_eq!(code, 0);
    let keys = vault.keys();
    assert!(keys.contains(&"gates".to_owned()));
    assert!(!keys.contains(&"why_now".to_owned()));
    let (_, rest) = vault.align(&["post"]);
    assert_eq!(
        items(&rest),
        triples(&[
            ("h12", "heading", "add"),
            ("p:future", "rename_pair", "relabel"),
            ("x:close", "exception", "clean"),
        ])
    );
}

#[test]
fn the_album_stem_names_the_same_plan() {
    let vault = Vault::new("prose-align-album-stem");
    let (code, by_album) = vault.align(&["z"]);
    assert_eq!(code, 0);
    assert_eq!(by_album, vault.align(&["post"]).1);
}

#[test]
fn held_and_unbound_notes_exit_2() {
    let vault = Vault::new("prose-align-held");
    vault.write(
        "other.md",
        "---\ntype: \"[[prose]]\"\nparent: \"[[blog]]\"\nsummary: Another post.\n---\n\n## One\n",
    );
    let (code, unbound) = vault.align(&["other"]);
    assert_eq!(code, 2);
    assert_eq!(
        (&unbound["state"], &unbound["album"]),
        (&json!("refused"), &Value::Null)
    );
    assert_eq!(unbound["error"]["code"], "align_unbound");
    assert!(
        unbound["error"]["message"]
            .as_str()
            .expect("message")
            .starts_with("no album feeds other.md"),
        "{unbound:#}"
    );

    // A second album that names the same note holds both bindings.
    vault.write(
        "y.md",
        &album(SECTIONS).replace("title: Zettel", "title: Second"),
    );
    let head = vault.head();
    let (code, held) = vault.align(&["post", "-w"]);
    assert_eq!(code, 2);
    assert_eq!(
        (&held["ok"], &held["state"]),
        (&json!(false), &json!("held"))
    );
    assert_eq!(held["error"]["code"], "align_held");
    assert!(!held["error"]["reasons"]
        .as_array()
        .expect("reasons")
        .is_empty());
    assert_eq!(held["items"], json!([]));
    assert_eq!(vault.head(), head);

    let human = vault.bob(&["prose", "align", "post"]);
    assert_eq!(human.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&human.stderr)
            .contains("2 albums name post.md"),
        "{}",
        format_output(&human)
    );
    assert!(Path::new(&vault.path.join("post.md")).is_file());
}

#[test]
fn reorder_follows_the_headings_and_names_the_track_pages_it_moves() {
    // `memory` sits under `what` in the album but under The Parts in the note.
    let sections = SECTIONS.replace("parent: parts", "parent: what");
    let vault = Vault::with_album(
        "prose-align-reorder",
        &album(&sections).replace("tracks: false\n", ""),
    );
    let from = "z/tracks/section/what/memory.md";
    let to = "z/tracks/section/parts/memory.md";
    assert!(vault.path.join(from).is_file(), "track pages are on");

    let (code, preview) = vault.align(&["post"]);
    assert_eq!(code, 0);
    let structure = preview["items"]
        .as_array()
        .expect("items")
        .last()
        .expect("an item")
        .clone();
    assert_eq!(structure["id"], "s:structure");
    assert_eq!(structure["actions"], json!(["skip", "reorder"]));
    assert_eq!(structure["writes"], false);

    let args = ["post", "-a", "s:structure=reorder"];
    let (code, chosen) = vault.align(&args);
    assert_eq!(code, 0, "{chosen:#}");
    let moves = chosen["update"]["tracks"][0]["moves"].clone();
    assert_eq!(moves, json!([{"key": "memory", "from": from, "to": to}]));
    let human = vault.bob(&[&["prose", "align"], &args[..]].concat());
    let text = stdout(&human);
    assert!(
        text.contains("Track pages that move on the next `bob albums sync`"),
        "{text}"
    );
    assert!(text.contains(&format!("  ↳ {from} → {to}")), "{text}");

    let post = vault.post_hash();
    let (code, applied) =
        vault.align(&[&args[..], &["-w", "-e", &token(&chosen)]].concat());
    assert_eq!(code, 0, "{applied:#}");
    assert_eq!(vault.post_hash(), post);
    // Track pages are projections; the next sync moves them.
    let synced = vault.bob(&["albums", "sync", "-f", "json"]);
    assert_eq!(synced.status.code(), Some(0), "{}", format_output(&synced));
    assert!(vault.path.join(to).is_file());
    assert!(!vault.path.join(from).exists());
    assert!(vault.choices().contains(&choice(
        "memory",
        "🧠 Memory",
        Some("parts"),
        None
    )));
    let (_, after) = vault.align(&["post"]);
    assert!(
        items(&after).iter().all(|(id, ..)| id != "s:structure"),
        "{after:#}"
    );
}
