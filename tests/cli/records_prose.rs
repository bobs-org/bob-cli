//! Typed writes on a prose album: what they refuse, how beats move, and the
//! fresh plan every update returns.

use crate::support::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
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
        memory: 🧠 Memory
        runs: 🏃 Runs
    role:
      values: {anchor: Anchor, fold: Fold}
    host: {values: link}
    placement: {}
    order: {values: number}
---

# Zettel
"#;

const POST: &str = "---\ntype: \"[[prose]]\"\nparent: \"[[blog]]\"\ntitle: Why I Built It\nsummary: The post.\n---\n\nIt started small.\n\n## 1. Intro\n\n## 2. Memory\n\n## 3. Runs\n";

const WEBS: &str = "host: \"[[z/webs|Webs]]\"\n";

struct Vault {
    temp: TempDir,
    path: PathBuf,
}

/// Two sections of beats: “Webs” hosts three folds in Memory, “Loops” hosts
/// none in Runs, and the opening has a fold with nobody to host it.
fn vault(name: &str) -> Vault {
    let temp = TempDir::new(name);
    let (path, ..) = init_vault_sync_pair(&temp);
    let vault = Vault { temp, path };
    vault.write("blog.md", "---\ntype: [[area]]\n---\n\n# Blog\n");
    vault.write("z.md", ALBUM);
    vault.write("post.md", POST);
    for (stem, status, section, extra) in [
        ("webs", "to_write", "memory", "role: anchor\norder: 10\n"),
        ("graphs", "to_write", "memory", "role: anchor\norder: 20\n"),
        ("loops", "to_write", "runs", "role: anchor\norder: 10\n"),
        ("opening", "to_write", "intro", "role: fold\n"),
        ("idea", "seed", "memory", ""),
    ] {
        vault.record(stem, status, section, extra);
    }
    for (stem, status, order) in [
        ("audits", "to_write", 10),
        ("dropped", "cut", 15),
        ("before", "placed", 20),
        ("costs", "to_write", 30),
    ] {
        vault.record(
            stem,
            status,
            "memory",
            &format!("role: fold\n{WEBS}order: {order}\n"),
        );
    }
    vault.sync();
    vault
}

impl Vault {
    fn write(&self, name: &str, text: &str) {
        write_file(&self.path.join(name), text);
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path.join(name)).expect("vault file")
    }

    fn record(&self, stem: &str, status: &str, section: &str, extra: &str) {
        let mut title = stem.to_owned();
        title[..1].make_ascii_uppercase();
        self.write(
            &format!("z/{stem}.md"),
            &format!(
                "---\nparent: \"[[z]]\"\ntype: \"[[record]]\"\ntitle: {title}\nstatus: {status} # mine\nclaim: About {stem}.\nsection: {section}\n{extra}created: 2026-11-10\n---\n"
            ),
        );
    }

    fn command(&self) -> std::process::Command {
        let mut command = bob_command();
        command
            .env("BOB_DIR", &self.path)
            .env("NO_COLOR", "1")
            .env("BOB_NOW", "2026-11-10 12:00:00");
        command
    }

    fn bob(&self, args: &[&str]) -> Output {
        self.command().args(args).output().expect("run bob")
    }

    fn json(&self, args: &[&str]) -> Value {
        payload(&self.bob(args))
    }

    /// Bring the album note up to date with its record files.
    fn sync(&self) {
        git_in(&self.path, ["add", "."]);
        git_in(&self.path, ["commit", "-q", "-m", "fixture"]);
        let home = self.temp.path().join("home");
        fs::create_dir_all(&home).expect("create home");
        let synced = self
            .command()
            .args(["albums", "sync"])
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&self.temp))
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .env("HOME", home)
            .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
            .output()
            .expect("sync albums");
        assert_success(&synced);
    }

    /// One flag-driven update that must succeed.
    fn set(&self, stem: &str, fields: &[&str]) -> Value {
        let output = self.bob(&update_args(stem, fields));
        assert_success(&output);
        payload(&output)
    }

    /// One flag-driven update that must be refused, leaving every file be.
    fn refused(&self, stem: &str, fields: &[&str]) -> Value {
        let before = self.files();
        let output = self.bob(&update_args(stem, fields));
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        assert_eq!(self.files(), before, "a refusal writes nothing");
        payload(&output)["error"].clone()
    }

    fn fingerprint(&self, stem: &str) -> Value {
        self.json(&["records", "show", "zettel", stem, "-f", "json"])["record"]
            ["fingerprint"]
            .clone()
    }

    /// An envelope guarding every record its ops name.
    fn envelope(&self, ops: Value) -> Value {
        let expect = ops
            .as_array()
            .expect("ops")
            .iter()
            .map(|op| op["stem"].as_str().expect("stem").to_owned())
            .map(|stem| (stem.clone(), self.fingerprint(&stem)))
            .collect::<serde_json::Map<_, _>>();
        json!({"schema_version": 1, "expect_records": expect, "ops": ops})
    }

    fn send(&self, envelope: &Value) -> Output {
        run_with_stdin(
            self.command()
                .args(["records", "update", "zettel", "-i", "-", "-f", "json"]),
            &envelope.to_string(),
        )
    }

    /// Send ops as one envelope that must succeed.
    fn apply(&self, ops: Value) -> Value {
        let output = self.send(&self.envelope(ops));
        assert_success(&output);
        payload(&output)
    }

    /// Send ops as one envelope that must be refused whole.
    fn apply_refused(&self, ops: Value) -> Value {
        let envelope = self.envelope(ops);
        let before = self.files();
        let output = self.send(&envelope);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        assert_eq!(self.files(), before, "a refusal writes nothing");
        payload(&output)["error"].clone()
    }

    fn files(&self) -> BTreeMap<String, String> {
        let mut files = BTreeMap::new();
        for dir in ["", "z"] {
            for entry in fs::read_dir(self.path.join(dir)).expect("read dir") {
                let path = entry.expect("entry").path();
                if path.is_file() {
                    files.insert(
                        path.display().to_string(),
                        fs::read_to_string(&path).expect("UTF-8"),
                    );
                }
            }
        }
        files
    }

    fn plan(&self) -> Value {
        let payload = self.json(&["albums", "list", "-f", "json"]);
        payload["albums"]
            .as_array()
            .expect("albums")
            .iter()
            .find(|album| album["stem"] == "z")
            .expect("album")["prose"]
            .clone()
    }

    /// Active beats of one section, as `anchor(fold fold) ~loose`.
    fn story(&self, section: &str) -> String {
        story(&self.plan(), section)
    }

    fn order(&self, stem: &str) -> Option<String> {
        self.read(&format!("z/{stem}.md"))
            .lines()
            .find_map(|line| line.strip_prefix("order: ").map(str::to_owned))
    }
}

fn update_args<'a>(stem: &'a str, fields: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["records", "update", "zettel", stem, "-f", "json"];
    for field in fields {
        args.extend(["-s", field]);
    }
    args
}

fn payload(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("parse JSON ({error}):\n{}", format_output(output))
    })
}

fn stems(rows: &Value) -> Vec<String> {
    rows.as_array()
        .expect("rows")
        .iter()
        .map(|row| row["stem"].as_str().expect("stem").to_owned())
        .collect()
}

fn story(plan: &Value, section: &str) -> String {
    let section = plan["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .find(|row| row["value"] == section)
        .expect("section");
    let anchors =
        section["anchors"]
            .as_array()
            .expect("anchors")
            .iter()
            .map(|anchor| {
                let folds = stems(&anchor["folds"]).join(" ");
                format!("{}({folds})", anchor["stem"].as_str().expect("stem"))
            });
    let loose = stems(&section["loose"])
        .into_iter()
        .map(|stem| format!("~{stem}"));
    anchors.chain(loose).collect::<Vec<_>>().join(" ")
}

fn set(stem: &str, field: &str, value: Value) -> Value {
    json!({"op": "field.set", "stem": stem, "field": field, "value": value})
}

fn unset(stem: &str, field: &str) -> Value {
    json!({"op": "field.unset", "stem": stem, "field": field})
}

fn text<'a>(error: &'a Value, key: &str) -> &'a str {
    error[key]
        .as_str()
        .unwrap_or_else(|| panic!("no {key} in {error}"))
}

#[test]
fn each_rule_refuses_with_a_fix_that_works() {
    let vault = vault("records-prose-rules");
    let webs = "host=[[z/webs|Webs]]";
    let loops = "host=[[z/loops|Loops]]";

    // prose_role_required
    let error = vault.refused("idea", &["status=to_write"]);
    assert_eq!(error["code"], "prose_role_required");
    assert_eq!(error["field"], "role");
    assert_eq!(error["stem"], "idea");
    assert_eq!(
        text(&error, "message"),
        "“Idea” would be in this draft with no role"
    );
    assert_eq!(
        text(&error, "hint"),
        "set role to anchor or fold in the same write"
    );
    assert_eq!(error.get("affected"), None);
    vault.set("idea", &["status=to_write", "role=anchor"]);

    // prose_host_required
    let error = vault.refused("idea", &["role=fold"]);
    assert_eq!(error["code"], "prose_host_required");
    assert_eq!(
        text(&error, "message"),
        "“Idea” would be a fold in “🧠 Memory” with no host"
    );
    assert_eq!(
        text(&error, "hint"),
        "set host to an anchor in “🧠 Memory”: [[z/webs|Webs]] or [[z/graphs|Graphs]], or set role to anchor"
    );
    vault.set("idea", &["role=fold", webs]);

    // prose_host_on_non_fold
    let error = vault.refused("idea", &["role=anchor"]);
    assert_eq!(error["code"], "prose_host_on_non_fold");
    assert_eq!(
        text(&error, "hint"),
        "clear host in the same write, or set role to fold"
    );
    vault.set("idea", &["role=anchor", "host="]);
    vault.set("idea", &["role=fold", webs]);

    // prose_host_invalid, four ways
    for (host, reason) in [
        (
            "[[z/nobody]]",
            "names host [[z/nobody]], which isn't in this album",
        ),
        (
            "[[y/webs|Webs]]",
            "names host [[y/webs]], which isn't in this album",
        ),
        ("[[z/idea]]", "names itself as its host"),
        ("[[z/audits]]", "names host “Audits”, which isn't an anchor"),
    ] {
        let error = vault.refused("idea", &[&format!("host={host}")]);
        assert_eq!(error["code"], "prose_host_invalid", "{host}");
        assert_eq!(text(&error, "message"), format!("“Idea” {reason}"));
        assert!(text(&error, "hint").contains("[[z/webs|Webs]]"), "{error}");
    }
    // A parked fold keeps its facts, but a write can't give it a bad one.
    let error = vault.refused("dropped", &["host=[[z/audits]]"]);
    assert_eq!(error["code"], "prose_host_invalid");

    // prose_host_section, from either side of the pair
    let error = vault.refused("idea", &["section=runs"]);
    assert_eq!(error["code"], "prose_host_section");
    assert_eq!(
        text(&error, "message"),
        "“Idea” would be in “🏃 Runs” but its host “Webs” is in “🧠 Memory”"
    );
    assert_eq!(
        text(&error, "hint"),
        "put “Idea” and “Webs” in one section, or set host to an anchor in “🏃 Runs”: [[z/loops|Loops]]"
    );
    let error = vault.refused("idea", &[loops]);
    assert_eq!(error["code"], "prose_host_section");
    vault.set("idea", &["section=runs", loops]);
    assert_eq!(vault.story("runs"), "loops(idea)");

    // Where no anchor can host it, the fix is to have no host.
    let error = vault.refused("idea", &["section=intro"]);
    assert!(
        text(&error, "hint").ends_with("or clear host in the same write"),
        "{error}"
    );
    vault.set("idea", &["section=intro", "host="]);
    assert_eq!(vault.story("intro"), "~idea ~opening");
    assert_eq!(vault.plan()["attention"], json!([]));
}

#[test]
fn an_anchor_never_leaves_folds_behind() {
    let vault = vault("records-prose-anchor");
    for (fields, field, hint) in [
        (
            &["status=cut"][..],
            "status",
            "park them too, or pick them a new host, in the same write",
        ),
        (
            &["role=fold", "host=[[z/graphs]]"],
            "role",
            "park them, or pick them a new host, in the same write",
        ),
        (
            &["section=runs"],
            "section",
            "move them too, or pick them a new host, in the same write",
        ),
    ] {
        let error = vault.refused("webs", fields);
        assert_eq!(error["code"], "prose_anchor_has_folds", "{fields:?}");
        assert_eq!(error["field"], field);
        assert_eq!(text(&error, "hint"), hint);
        assert_eq!(
            text(&error, "message"),
            "“Webs” still hosts 3 folds in this draft: “Audits”, “Before” and “Costs”"
        );
        // The cut fold isn't in the draft, so nothing strands it.
        assert_eq!(stems(&error["affected"]), ["audits", "before", "costs"]);
    }
    // One affected row is enough to write the follow-up.
    let error = vault.refused("webs", &["status=later"]);
    let before = &error["affected"][1];
    assert_eq!(before["fingerprint"], vault.fingerprint("before"));
    assert_eq!(before["status"], "placed");
    assert_eq!(before["host"], "webs");
    assert_eq!(before["order"], 20);

    // Placing an anchor says nothing about its folds.
    vault.set("webs", &["status=placed"]);
    // An anchor with none may go anywhere.
    vault.set("graphs", &["status=cut"]);

    // The batch refusal names the record beside the same rows.
    let error = vault.apply_refused(json!([
        set("webs", "status", json!("cut")),
        set("audits", "status", json!("cut")),
    ]));
    assert_eq!(error["code"], "prose_anchor_has_folds");
    assert_eq!(error["stem"], "webs");
    assert_eq!(stems(&error["affected"]), ["before", "costs"]);
    // A fold in the envelope is no safer for being in it.
    let error = vault.apply_refused(json!([
        set("webs", "status", json!("cut")),
        set("audits", "status", json!("cut")),
        set("before", "status", json!("cut")),
        set("costs", "claim", json!("Still here.")),
    ]));
    assert_eq!(stems(&error["affected"]), ["costs"]);
}

#[test]
fn an_anchor_and_all_its_folds_go_together() {
    let vault = vault("records-prose-together");
    let original = vault.files();
    let folds = ["audits", "before", "costs"];
    let all = |field: &str, value: &str| {
        ["webs"]
            .iter()
            .chain(&folds)
            .map(|stem| set(stem, field, json!(value)))
            .collect::<Value>()
    };

    let cut = vault.apply(all("status", "cut"));
    assert_eq!(cut["prose"]["parked"]["cut"].as_array().unwrap().len(), 5);
    assert_eq!(story(&cut["prose"], "memory"), "graphs()");
    let undone = vault.send(&cut["inverse"]);
    assert_success(&undone);
    assert_eq!(vault.files(), original, "undo restores every byte");

    // A moved anchor joins the end of its new section, and its folds keep
    // their places under it.
    vault.apply(json!([set("loops", "order", json!(50))]));
    let original = vault.files();
    let moved = vault.apply(all("section", "runs"));
    assert_eq!(
        story(&moved["prose"], "runs"),
        "loops() webs(audits before costs)"
    );
    assert_eq!(vault.order("webs"), None);
    assert_eq!(vault.order("costs").as_deref(), Some("30"));
    assert_success(&vault.send(&moved["inverse"]));
    assert_eq!(vault.files(), original);

    // The other fix: a new host in the same write.
    let rehosted =
        vault.apply(
            ["webs"]
                .iter()
                .map(|stem| set(stem, "status", json!("later")))
                .chain(folds.iter().map(|stem| {
                    set(stem, "host", json!("[[z/graphs|Graphs]]"))
                }))
                .collect(),
        );
    assert_eq!(
        story(&rehosted["prose"], "memory"),
        "graphs(audits before costs)"
    );
    assert_eq!(rehosted["prose"]["attention"], json!([]));
}

#[test]
fn an_old_problem_never_blocks_an_unrelated_edit() {
    let vault = vault("records-prose-old");
    // Hand edits: an active beat with no role, a fold under a fold, and a
    // fold apart from its host.
    vault.record("roleless", "to_write", "memory", "");
    vault.record(
        "chained",
        "to_write",
        "memory",
        "role: fold\nhost: \"[[z/audits]]\"\n",
    );
    vault.record("apart", "to_write", "runs", &format!("role: fold\n{WEBS}"));
    let attention = |vault: &Vault| {
        let plan = vault.plan();
        let mut codes = plan["attention"]
            .as_array()
            .unwrap()
            .iter()
            .map(|notice| notice["code"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        codes.sort();
        codes
    };
    let broken = [
        "prose_host_invalid",
        "prose_host_section",
        "prose_role_required",
    ];
    assert_eq!(attention(&vault), broken);

    for stem in ["roleless", "chained", "apart"] {
        vault.set(stem, &["claim=Reworded."]);
        vault.set(stem, &["placement=one clause"]);
        // Even a status change is fine while it breaks nothing new.
        vault.set(stem, &["status=placed"]);
        let note = vault.bob(&[
            "records",
            "update",
            "zettel",
            stem,
            "-n",
            "Checked it again.",
        ]);
        assert_success(&note);
    }
    assert_eq!(attention(&vault), broken);

    // Its anchor may still move, since it strands nothing new.
    vault.apply(
        ["webs", "audits", "before", "costs"]
            .iter()
            .map(|stem| set(stem, "section", json!("runs")))
            .collect(),
    );
    assert_eq!(
        attention(&vault),
        ["prose_host_invalid", "prose_role_required"]
    );
    assert_eq!(
        vault.refused("chained", &["host=[[z/costs]]"])["code"],
        "prose_host_invalid"
    );

    // Parking is always allowed. Coming back is checked in full.
    vault.set("chained", &["status=cut"]);
    let error = vault.refused("chained", &["status=to_write"]);
    assert_eq!(error["code"], "prose_host_invalid");
    vault.set("roleless", &["status=seed"]);
    let error = vault.refused("roleless", &["status=to_write"]);
    assert_eq!(error["code"], "prose_role_required");
}

#[test]
fn undoing_a_repair_is_not_refused() {
    let vault = vault("records-prose-repair");
    vault.record("roleless", "to_write", "memory", "order: 30\n");
    vault.sync();
    let original = vault.files();

    let repaired = vault.apply(json!([
        set("roleless", "role", json!("fold")),
        set("roleless", "host", json!("[[z/graphs|Graphs]]")),
    ]));
    assert_eq!(repaired["prose"]["attention"], json!([]));
    let inverse = &repaired["inverse"];
    assert!(inverse["restore"]["roleless"].is_object(), "{inverse}");
    assert_success(&vault.send(inverse));
    assert_eq!(vault.files(), original);

    // The exemption is bob's own undo of those exact bytes, nothing wider.
    vault.apply(json!([
        set("roleless", "role", json!("fold")),
        set("roleless", "host", json!("[[z/graphs|Graphs]]")),
    ]));
    let error = vault.apply_refused(json!([unset("roleless", "role")]));
    assert_eq!(error["code"], "prose_role_required");
}

#[test]
fn a_new_group_clears_a_stale_order() {
    let vault = vault("records-prose-regroup");
    let original = vault.files();
    let update = |stem: &str, ops: Value| {
        let envelope = json!({
            "schema_version": 1,
            "expect": vault.fingerprint(stem),
            "ops": ops,
        });
        let output = run_with_stdin(
            vault.command().args([
                "records", "update", "zettel", stem, "-i", "-", "-f", "json",
            ]),
            &envelope.to_string(),
        );
        assert_success(&output);
        payload(&output)
    };
    let host = |value: &str| json!({"op": "field.set", "field": "host", "value": value});

    // One record, flags and envelope alike: bob clears the order, says so,
    // and undo names it.
    let moved = update("audits", json!([host("[[z/graphs|Graphs]]")]));
    assert_eq!(moved["changed"], json!(["host", "order"]));
    assert_eq!(vault.order("audits"), None);
    assert_eq!(
        moved["inverse_ops"],
        json!([
            {"op": "field.set", "field": "host", "value": "[[z/webs|Webs]]"},
            {"op": "field.set", "field": "order", "value": 10.0},
        ])
    );
    update("audits", moved["inverse_ops"].clone());
    assert_eq!(vault.order("audits").as_deref(), Some("10"));
    let moved = vault.set("audits", &["host=[[z/graphs|Graphs]]"]);
    assert_eq!(moved["changed"], json!(["host", "order"]));
    update(
        "audits",
        json!([host("[[z/webs|Webs]]"), {"op": "field.set", "field": "order", "value": 10}]),
    );

    // An order the write places survives, and its undo still lands.
    let placed = update(
        "audits",
        json!([
            host("[[z/graphs|Graphs]]"),
            {"op": "field.set", "field": "order", "value": 10},
        ]),
    );
    assert_eq!(placed["changed"], json!(["host"]));
    assert_eq!(vault.order("audits").as_deref(), Some("10"));
    update("audits", placed["inverse_ops"].clone());
    assert_eq!(vault.order("audits").as_deref(), Some("10"));

    // Same group, same place: a fresh alias, a status, or a cut.
    vault.set("audits", &["host=[[z/webs|Renamed]]"]);
    vault.set("audits", &["status=cut"]);
    vault.set("audits", &["status=to_write", "host=[[webs]]"]);
    assert_eq!(vault.order("audits").as_deref(), Some("10"));
    vault.set("audits", &["host=[[z/webs|Webs]]"]);
    assert_eq!(vault.files(), original);

    // The terminal says what Bob cleared too.
    let human = vault.bob(&[
        "records",
        "update",
        "zettel",
        "audits",
        "-s",
        "host=[[z/graphs|Graphs]]",
    ]);
    assert!(
        stdout(&human).contains(
            "  Host  Webs → Graphs\n  Order  10 → cleared, since its siblings changed\n"
        ),
        "{}",
        format_output(&human)
    );
    vault.set("audits", &["host=[[z/webs|Webs]]", "order=10"]);

    // An anchor counts among anchors, so its place under a host is stale.
    vault.set("costs", &["role=anchor", "host="]);
    assert_eq!(vault.order("costs"), None);
    assert_eq!(
        vault.story("memory"),
        "webs(audits before) graphs() costs()"
    );
}

#[test]
fn reorder_uses_the_gap_then_renumbers_the_group() {
    let vault = vault("records-prose-reorder");
    let original = vault.files();
    assert_eq!(vault.story("memory"), "webs(audits before costs) graphs()");
    let reorder = |stem: &str, place: &[&str]| {
        let mut args = vec!["records", "reorder", "zettel", stem, "-f", "json"];
        args.extend(place);
        let output = vault.bob(&args);
        assert_success(&output);
        payload(&output)
    };

    // 10, 15 (cut), 20, 30: the gap sits between the cut fold and Before.
    let moved = reorder("costs", &["--before", "before"]);
    assert_eq!(moved["command"], "reorder");
    assert_eq!(moved["stem"], "costs");
    assert_eq!(moved["changed"], json!(["order"]));
    assert_eq!(moved["consequence"], "moved Costs before Before");
    assert_eq!(stems(&moved["records"]), ["costs"]);
    assert_eq!(vault.order("costs").as_deref(), Some("17"));
    assert_eq!(
        story(&moved["prose"], "memory"),
        "webs(audits costs before) graphs()"
    );
    assert_success(&vault.send(&moved["inverse"]));
    assert_eq!(vault.files(), original);

    // The ends have room in steps of ten, or halfway to nothing.
    reorder("audits", &["-l"]);
    assert_eq!(vault.order("audits").as_deref(), Some("40"));
    reorder("audits", &["-F"]);
    assert_eq!(vault.order("audits").as_deref(), Some("7"));
    let still = reorder("audits", &["--first"]);
    assert_eq!(still["changed"], json!([]));
    assert_eq!(
        still["consequence"],
        "no changes: Audits is already first among its siblings"
    );
    assert_eq!(still["inverse"]["ops"], json!([]));

    // No gap: the whole group goes back to tens, and the cut fold keeps its
    // place in line.
    vault.set("costs", &["order=16"]);
    vault.set("before", &["order=17"]);
    let full = vault.files();
    let moved = reorder("audits", &["-a", "costs", "-d"]);
    assert_eq!(moved["dry_run"], true);
    assert_eq!(vault.files(), full, "a dry run writes nothing");
    assert_eq!(
        moved["consequence"],
        "would apply: moved Audits after Costs, and renumbered 3 siblings"
    );
    let moved = reorder("audits", &["-a", "costs"]);
    assert_eq!(
        ["dropped", "costs", "audits", "before"].map(|stem| vault.order(stem)),
        ["10", "20", "30", "40"].map(|order| Some(order.to_owned()))
    );
    assert_eq!(stems(&moved["records"]).len(), 4);
    assert_success(&vault.send(&moved["inverse"]));
    assert_eq!(vault.files(), full, "undo restores every renumbered record");

    // The bound note is never written.
    assert_eq!(vault.read("post.md"), POST);
}

#[test]
fn a_move_stays_among_siblings() {
    let vault = vault("records-prose-siblings");
    let refused = |stem: &str, place: &[&str]| {
        let mut args = vec!["records", "reorder", "zettel", stem, "-f", "json"];
        args.extend(place);
        let output = vault.bob(&args);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        payload(&output)["error"].clone()
    };
    let error = refused("audits", &["--after", "graphs"]);
    assert_eq!(error["code"], "order_move_not_sibling");
    assert_eq!(
        text(&error, "message"),
        "“Audits” is a fold under “Webs”, but “Graphs” is an anchor in “🧠 Memory”"
    );
    let error = refused("webs", &["--after", "loops"]);
    assert_eq!(error["code"], "order_move_not_sibling");
    let error = refused("webs", &["--after", "webs"]);
    assert_eq!(text(&error, "message"), "“Webs” can't move beside itself");
    let error = refused("idea", &["--last"]);
    assert_eq!(error["code"], "order_move_no_role");
    let error = refused("webs", &["--after", "nobody"]);
    assert_eq!(error["code"], "record_not_found");

    // Exactly one place, checked before anything is read.
    for places in [
        &[][..],
        &["--first", "--last"],
        &["-a", "webs", "-B", "webs"],
    ] {
        let mut args = vec!["records", "reorder", "zettel", "audits"];
        args.extend(places);
        assert_eq!(vault.bob(&args).status.code(), Some(2), "{places:?}");
    }

    // An album with no ready binding has no story order.
    vault.write("z.md", &ALBUM.replace("[[post]]", "[[nowhere]]"));
    let error = refused("webs", &["--last"]);
    assert_eq!(error["code"], "order_move_unbound");
    let human = vault.bob(&["records", "reorder", "zettel", "webs", "--last"]);
    let human = String::from_utf8_lossy(&human.stderr).into_owned();
    assert!(
        human.contains("bob records reorder: webs: z has no story order"),
        "{human}"
    );
}

#[test]
fn a_move_sees_the_rest_of_its_envelope() {
    let vault = vault("records-prose-batch-move");
    let original = vault.files();
    // Re-host and place in one write, with two moves that build on each
    // other.
    let moved = vault.apply(json!([
        {"op": "order.move", "stem": "audits", "first": true},
        set("audits", "host", json!("[[z/graphs|Graphs]]")),
        {"op": "order.move", "stem": "costs", "after": "audits"},
        set("costs", "host", json!("[[z/graphs|Graphs]]")),
    ]));
    assert_eq!(
        story(&moved["prose"], "memory"),
        "webs(before) graphs(audits costs)"
    );
    assert_eq!(vault.order("audits").as_deref(), Some("10"));
    assert_eq!(vault.order("costs").as_deref(), Some("20"));
    assert_eq!(moved["consequence"], "2 records updated (Audits, Costs)");
    assert_success(&vault.send(&moved["inverse"]));
    assert_eq!(vault.files(), original);

    // A move is the record's one say about `order`.
    let error = vault.apply_refused(json!([
        {"op": "order.move", "stem": "audits", "last": true},
        set("audits", "order", json!(5)),
    ]));
    assert_eq!(error["code"], "envelope_duplicate_field");
}

#[test]
fn every_update_returns_the_fresh_plan() {
    let vault = vault("records-prose-plan");
    let dry = vault.json(&[
        "records",
        "update",
        "zettel",
        "audits",
        "-s",
        "status=placed",
        "-d",
        "-f",
        "json",
    ]);
    assert_eq!(dry["prose"]["counts"], json!({"placed": 2, "active": 7}));
    assert_eq!(vault.plan()["counts"], json!({"placed": 1, "active": 7}));

    let flags = vault.set("audits", &["status=placed"]);
    assert_eq!(flags["prose"], vault.plan(), "flags");
    let note = vault.json(&[
        "records",
        "update",
        "zettel",
        "audits",
        "-n",
        "Placed it.",
        "-f",
        "json",
    ]);
    assert_eq!(note["prose"], vault.plan(), "a note only");
    let batch = vault.apply(json!([set("costs", "status", json!("placed"))]));
    assert_eq!(batch["prose"], vault.plan(), "batch");
    let moved = vault
        .json(&["records", "reorder", "zettel", "costs", "-F", "-f", "json"]);
    assert_eq!(moved["prose"], vault.plan(), "reorder");

    // The fingerprints in it guard the next write without another read.
    let row = &moved["prose"]["sections"][1]["anchors"][0]["folds"][0];
    assert_eq!(row["stem"], "costs");
    let next = json!({
        "schema_version": 1,
        "expect_records": {"costs": row["fingerprint"]},
        "ops": [set("costs", "status", json!("to_write"))],
    });
    assert_success(&vault.send(&next));

    // A held binding holds all of it: no plan, no rules, no clearing.
    vault.write("z.md", &ALBUM.replace("[[post]]", "[[nowhere]]"));
    let held = vault.set("idea", &["status=to_write"]);
    assert_eq!(held.get("prose"), None);
    vault.set("audits", &["host=[[z/graphs]]"]);
    assert_eq!(vault.order("audits").as_deref(), Some("10"));
}

#[test]
fn new_records_follow_the_same_rules() {
    let vault = vault("records-prose-new");
    let create = |fields: &[&str]| {
        let mut args = vec![
            "records",
            "new",
            "zettel",
            "Fresh",
            "-s",
            "claim=New.",
            "-s",
            "section=memory",
            "-f",
            "json",
        ];
        for field in fields {
            args.extend(["-s", field]);
        }
        vault.bob(&args)
    };
    let before = vault.files();
    for (fields, code) in [
        (&["status=to_write"][..], "prose_role_required"),
        (&["status=to_write", "role=fold"], "prose_host_required"),
        (
            &["status=seed", "host=[[z/webs]]"],
            "prose_host_on_non_fold",
        ),
        (
            &["status=to_write", "role=fold", "host=[[z/loops]]"],
            "prose_host_section",
        ),
        (
            &["status=to_write", "role=fold", "host=[[z/fresh]]"],
            "prose_host_invalid",
        ),
    ] {
        let output = create(fields);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let error = payload(&output)["error"].clone();
        assert_eq!(error["code"], code, "{error}");
        assert!(!text(&error, "hint").is_empty());
    }
    assert_eq!(vault.files(), before, "a refusal writes nothing");
    assert_success(&create(&[
        "status=to_write",
        "role=fold",
        "host=[[z/webs]]",
        "order=25",
    ]));
    assert_eq!(
        vault.story("memory"),
        "webs(audits before fresh costs) graphs()"
    );
}

#[test]
fn capture_follows_the_same_rules() {
    let vault = vault("records-prose-capture");
    let capture = |draft: &str| {
        let output = vault.bob(&["capture", "-f", "json", "--", draft]);
        (output.status.code(), payload(&output))
    };
    let before = vault.files();
    let (code, refused) = capture("@z/idea\n- status:: to_write");
    assert_eq!(code, Some(2), "{refused}");
    let error = &refused;
    assert_eq!(error["code"], "prose_role_required", "{refused}");
    assert_eq!(
        text(error, "error"),
        "“Idea” would be in this draft with no role; set role to anchor or fold in the same write"
    );
    let (_, refused) = capture("@z/webs\n- status:: cut");
    let error = &refused;
    assert_eq!(error["code"], "prose_anchor_has_folds", "{refused}");
    assert_eq!(stems(&error["affected"]), ["audits", "before", "costs"]);
    assert_eq!(
        error["affected"][0]["fingerprint"],
        vault.fingerprint("audits")
    );
    assert_eq!(vault.files(), before, "a refusal writes nothing");

    let (code, written) =
        capture("@z/idea\n- status:: to_write\n- role:: anchor");
    assert_eq!(code, Some(0), "{written}");
    // A new host clears the stale order, as it does for `records update`.
    let (code, written) = capture("@z/costs\n- host:: [[z/graphs|Graphs]]");
    assert_eq!(code, Some(0), "{written}");
    assert_eq!(vault.order("costs"), None);
    assert_eq!(
        vault.story("memory"),
        "webs(audits before) graphs(costs) idea()"
    );

    // A note or a claim says nothing about the draft, whatever is wrong with
    // the beat.
    vault.record("roleless", "to_write", "memory", "");
    let (code, written) = capture("@z/roleless\n- A thought.");
    assert_eq!(code, Some(0), "{written}");
    let (code, written) = capture("@z/roleless\n- claim:: Reworded.");
    assert_eq!(code, Some(0), "{written}");
    vault.set("roleless", &["status=cut"]);

    // One capture is one write: an anchor and its folds park together, and
    // half of them don't.
    let group = ["webs", "audits", "before"]
        .map(|stem| format!("@z/{stem}\n- status:: later"));
    let before = vault.files();
    let half = group[..2].join("\n\n");
    for args in [&["-f", "json", "--"][..], &["-d", "-f", "json", "--"]] {
        let mut args = args.to_vec();
        args.insert(0, "capture");
        args.push(&half);
        let output = vault.bob(&args);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let refused = payload(&output);
        assert_eq!(refused["code"], "prose_anchor_has_folds", "{refused}");
        assert_eq!(stems(&refused["affected"]), ["before"]);
        assert_eq!(vault.files(), before, "a refusal writes nothing");
    }
    let (code, written) = capture(&group.join("\n\n"));
    assert_eq!(code, Some(0), "{written}");
    assert_eq!(vault.story("memory"), "graphs(costs) idea()");

    // A new record answers to the same rules.
    let draft =
        "Fresh @z/\n- status:: to_write\n- claim:: New.\n- section:: memory";
    let (code, refused) = capture(draft);
    assert_eq!(code, Some(2), "{refused}");
    assert_eq!(refused["code"], "prose_role_required");
    let (code, written) =
        capture(&format!("{draft}\n- role:: fold\n- host:: [[z/graphs]]"));
    assert_eq!(code, Some(0), "{written}");
    assert_eq!(vault.story("memory"), "graphs(costs fresh) idea()");

    // A binding the vault holds changes nothing about capture.
    vault.write("z.md", &ALBUM.replace("[[post]]", "[[nowhere]]"));
    let (code, written) = capture("@z/graphs\n- status:: cut");
    assert_eq!(code, Some(0), "{written}");
    let (code, written) = capture("@z/audits\n- host:: [[z/graphs]]");
    assert_eq!(code, Some(0), "{written}");
    assert_eq!(vault.order("audits").as_deref(), Some("10"));
}

/// An album with the same fields but no `prose:` block has no rules.
#[test]
fn an_unbound_album_is_untouched() {
    let vault = vault("records-prose-unbound");
    vault.write("z.md", &ALBUM.replace("prose:\n  note: \"[[post]]\"\n", ""));
    vault.sync();
    let written = vault.set("idea", &["status=to_write"]);
    assert_eq!(written.get("prose"), None);
    vault.set("webs", &["status=cut"]);
    vault.set("audits", &["host=[[z/graphs]]"]);
    assert_eq!(vault.order("audits").as_deref(), Some("10"));
    assert_eq!(
        Path::new(written["path"].as_str().unwrap()),
        Path::new("z/idea.md")
    );
}
