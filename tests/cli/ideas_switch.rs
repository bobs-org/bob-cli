//! `bob ideas enable` and `disable`: one area or project gets an idea note,
//! or gives it up (`docs/idea-notes.md`).

use crate::ideas::{
    add_pair, configure, json_of, owner, parked, Vault, HOME, PARK,
};
use crate::note_queue::Fleet;
use crate::support::*;
use serde_json::{json, Value};
use std::fs;

const KEY: &str = "idea_note: \"[[sase_ideas]]\"\n";

impl Vault {
    /// A vault whose project has no idea note.
    fn without_pair(name: &str, main: &str) -> Self {
        let vault = Self::new(&format!("switch-{name}"), main, "");
        write_file(&vault.root.join("sase.md"), &owner(main).replace(KEY, ""));
        fs::remove_file(vault.root.join("sase_ideas.md")).unwrap();
        vault.settle();
        vault
    }

    /// Commit everything and make it an hour old.
    fn settle(&self) {
        git_in(&self.root, ["add", "-A"]);
        git_in(&self.root, ["commit", "-q", "-m", "fixture"]);
        self.age();
    }

    fn put(&self, note: &str, text: &str) {
        write_file(&self.root.join(note), text);
        self.age();
    }

    fn switch(&self, args: &[&str]) -> (Option<i32>, Value) {
        let output = self.run(&[&["ideas"], args, &["-f", "json"]].concat());
        (output.status.code(), json_of(&output))
    }

    /// Run a switch that must be refused before it writes.
    fn refused(&self, args: &[&str]) -> (String, String) {
        let files = tree_files(&self.root);
        let head = self.head();
        let (code, preview) = self.switch(&[args, &["-n"]].concat());
        assert_eq!(code, Some(1), "{args:?}: {preview:#}");
        let (code, report) = self.switch(args);
        assert_eq!(code, Some(1), "{args:?}: {report:#}");
        assert_eq!(report["error"]["code"], preview["error"]["code"]);
        assert_eq!(self.head(), head, "{args:?}");
        assert_eq!(tree_files(&self.root), files, "{args:?}");
        let text = |key: &str| report["error"][key].as_str().unwrap().into();
        (text("code"), text("message"))
    }

    fn is_clean(&self) -> bool {
        stdout(&git_in(&self.root, ["status", "--porcelain"])).is_empty()
    }
}

fn successful((code, report): (Option<i32>, Value)) -> Value {
    assert_eq!(code, Some(0), "{report:#}");
    report
}

#[test]
fn enable_creates_the_note_links_it_and_moves_the_first_batch() {
    // More than `sync` would move in one run.
    let dated = parked(26).replace("low]", "low] [scheduled:: 2026-12-01]");
    let main = format!("- [*] #task Live ^live\n{PARK}{dated}");
    let vault = Vault::without_pair("enable", &main);
    // Let reconcile settle the fixture first, so what follows is the switch's.
    assert_success(&vault.run(&["task", "reconcile", "-f", "json"]));
    git_in(&vault.root, ["commit", "-q", "-a", "-m", "reconciled"]);
    fs::remove_file(vault.lock()).expect("reconcile took the lock");
    vault.age();
    let files = tree_files(&vault.root);

    let preview = successful(vault.switch(&["enable", "sase", "-n"]));
    assert_eq!(preview["command"], "enable");
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["cannot_apply"], Value::Null);
    assert_eq!(preview["counts"]["moves"], 27);
    assert_eq!(preview["counts"]["files"], 3);
    let switch = json!({
        "owner": "sase.md", "idea_note": "sase_ideas.md", "on": true,
        "key": "added", "note": "created",
    });
    assert_eq!(preview["switch"], switch);
    assert!(!vault.lock().exists());
    assert_eq!(tree_files(&vault.root), files);
    let text = stdout(&vault.run(&["ideas", "enable", "@sase", "-n"]));
    assert!(
        text.ends_with(
            "! dry run for sase: create sase_ideas.md, link the two notes, \
             move 27 tasks (3 notes change); nothing was written\n"
        ),
        "{text}"
    );

    let head = vault.head();
    let report = successful(vault.switch(&["enable", "@sase"]));
    assert_eq!(report["switch"], switch);
    assert_eq!(report["counts"]["moves"], 27);
    assert_eq!(
        report["commit"]["subject"],
        "bob ideas enable sase (27 tasks)"
    );
    let commits = stdout(&git_in(
        &vault.root,
        ["rev-list", "--count", &format!("{}..HEAD", head.trim())],
    ));
    assert_eq!(commits.trim(), "1");
    assert!(vault.is_clean());
    let idea = vault.read("sase_ideas.md");
    assert!(
        idea.starts_with(
            "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n---\n\n\
             ## Tasks\n\n### P2\n\n- [?] #task Park"
        ),
        "{idea}"
    );
    assert!(vault.read("sase.md").starts_with(&format!(
        "---\ntype: \"[[project]]\"\nstatus: wip\n{KEY}---\n"
    )));
    assert_eq!(vault.read("log.md"), "See [[sase_ideas#^park]].\n");
    assert_eq!(vault.count("#task"), 29);
    assert_success(&vault.run(&["ideas", "check"]));

    // A second run rests, and so do the next sync and reconcile.
    vault.age();
    let (head, files) = (vault.head(), tree_files(&vault.root));
    let again = successful(vault.switch(&["enable", "sase"]));
    assert_eq!(again["switch"]["key"], "unchanged");
    assert_eq!(again["switch"]["note"], "existing");
    assert_eq!(again["commit"], Value::Null);
    let (_, rest) = vault.sync(&[]);
    assert_eq!(rest["counts"]["moves"], 0, "{rest:#}");
    assert_success(&vault.run(&["task", "reconcile", "-f", "json"]));
    assert_eq!(vault.head(), head);
    assert_eq!(tree_files(&vault.root), files);
}

#[test]
fn enable_finishes_an_unfinished_start() {
    // The note is there, and the key is not.
    let vault = Vault::new("switch-no-key", PARK, HOME);
    vault.put("sase.md", &owner(PARK).replace(KEY, ""));
    let report = successful(vault.switch(&["enable", "sase"]));
    assert_eq!(report["switch"]["key"], "added");
    assert_eq!(report["switch"]["note"], "existing");
    assert_eq!(report["counts"]["moves"], 2);
    assert_eq!((vault.count("^park"), vault.count("^home")), (1, 1));
    assert_success(&vault.run(&["ideas", "check"]));

    // The key is there, and the note it names is not.
    let vault = Vault::without_pair("no-note", PARK);
    vault.put("sase.md", &owner(PARK).replace("sase_ideas", "sase_parked"));
    let report = successful(vault.switch(&["enable", "sase"]));
    assert_eq!(report["switch"]["idea_note"], "sase_parked.md");
    assert_eq!(report["switch"]["key"], "unchanged");
    assert_eq!(report["switch"]["note"], "created");
    assert!(vault.read("sase_parked.md").contains("^park"));
}

#[test]
fn a_killed_switch_is_finished_by_the_next_run() {
    for files in ["1", "2", "3"] {
        let vault = Vault::without_pair(&format!("killed-{files}"), PARK);
        for (turn, home) in
            [("enable", "sase_ideas.md"), ("disable", "sase.md")]
        {
            let killed = vault
                .bob(&["ideas", turn, "sase"])
                .env("BOB_VAULT_REWRITE_TEST_DIE_AFTER", files)
                .output()
                .expect("run bob");
            assert_eq!(
                killed.status.code(),
                Some(70),
                "{}",
                format_output(&killed)
            );
            successful(vault.switch(&[turn, "sase"]));
            let text = vault.read(home);
            assert_eq!(text.matches("^park").count(), 1, "{turn} {files}");
            assert!(vault.is_clean(), "{turn} {files}");
            vault.age();
        }
        assert!(!vault.root.join("sase_ideas.md").exists());
    }
}

#[test]
fn enable_says_what_is_in_the_way() {
    let vault = Vault::without_pair("refused", PARK);
    let note = |kind: &str| format!("---\ntype: \"[[{kind}]]\"\n---\n\nText\n");
    vault.put("sase_ideas.md", &note("notebook"));
    vault.put("plain.md", "Text\n");
    vault.put("dev.md", &note("area"));
    vault.put(
        "dev_ideas.md",
        "---\nparent: \"[[dev]]\"\ntype: \"[[idea_note]]\"\n---\n",
    );
    vault.put(
        "over.md",
        "---\ntype: \"[[project]]\"\nstatus: done\n---\n\n- [x] #task #prj Over ^prj\n",
    );
    for (args, code, message) in [
        (
            &["enable", "sase"][..],
            "name_taken",
            "sase_ideas.md is already a notebook",
        ),
        (
            &["enable", "sase", "-N", "plain"],
            "name_taken",
            "plain.md is already a note without a type",
        ),
        (
            &["enable", "sase", "--name", "dev_ideas"],
            "name_taken",
            "dev_ideas.md is already the idea note of dev",
        ),
        (
            &["enable", "sase", "-N", "my ideas"],
            "name_invalid",
            "\"my ideas\" cannot be the name of an idea note",
        ),
        (
            &["enable", "over"],
            "project_closed",
            "over.md is a closed project",
        ),
        (
            &["enable", "plain"],
            "not_an_owner",
            "plain.md is a note without a type; only an area or a project has an idea note",
        ),
        (
            &["enable", "dev_ideas"],
            "not_an_owner",
            "dev_ideas.md is the idea note of dev; only an area or a project has an idea note",
        ),
        (
            &["enable", "nowhere"],
            "note_missing",
            "there is no note named \"nowhere\"",
        ),
    ] {
        assert_eq!(
            vault.refused(args),
            (code.to_string(), message.to_string()),
            "{args:?}"
        );
    }

    // Another name gets past the notebook, and then it is the only one.
    let report =
        successful(vault.switch(&["enable", "sase", "-N", "sase_parked"]));
    assert_eq!(report["switch"]["idea_note"], "sase_parked.md");
    assert_eq!(vault.read("sase_ideas.md"), note("notebook"));
    vault.age();
    let (code, _) = vault.refused(&["enable", "sase", "-N", "sase_more"]);
    assert_eq!(code, "already_on");
}

#[test]
fn a_notebook_in_the_key_is_replaced_only_by_name() {
    let vault = Vault::new("switch-replace", PARK, "");
    let notebook = "---\ntype: \"[[notebook]]\"\n---\n\nText\n";
    vault.put("sase_ideas.md", notebook);
    assert_eq!(vault.refused(&["enable", "sase"]).0, "name_taken");
    let report =
        successful(vault.switch(&["enable", "sase", "-N", "sase_parked"]));
    assert_eq!(report["switch"]["key"], "replaced");
    assert!(vault
        .read("sase.md")
        .contains("status: wip\nidea_note: \"[[sase_parked]]\"\n---\n"));
    assert_eq!(vault.read("sase_ideas.md"), notebook);
}

#[test]
fn disable_undoes_enable() {
    let due =
        "- [ ] #task Due [priority:: low] [scheduled:: 2026-10-05] ^due\n";
    let torn = "- [?] #task Two [priority:: low] [priority:: high] ^two\n";
    let vault = Vault::without_pair("round", &format!("{PARK}{torn}"));
    let before = vault.read("sase.md");
    successful(vault.switch(&["enable", "sase"]));
    // Rows that `sync` leaves in the idea note go home too.
    let idea = format!("{}{due}", vault.read("sase_ideas.md"));
    vault.put("sase_ideas.md", &idea);
    vault.put("plans.md", "Look at [[sase_ideas]].\n");
    vault.settle();

    let text = stdout(&vault.run(&["ideas", "disable", "sase", "-n"]));
    assert!(
        text.ends_with(
            "! sase_ideas.md goes away, and 1 note still links to it: plans.md\n\
             ! dry run for sase: delete sase_ideas.md, remove the idea_note key, \
             bring 2 tasks home (3 notes change); nothing was written\n"
        ),
        "{text}"
    );
    let report = successful(vault.switch(&["disable", "sase"]));
    assert_eq!(
        report["switch"],
        json!({
            "owner": "sase.md", "idea_note": "sase_ideas.md", "on": false,
            "key": "removed", "note": "deleted",
        })
    );
    assert_eq!(report["counts"]["home"], 2);
    assert_eq!(
        report["commit"]["subject"],
        "bob ideas disable sase (2 tasks)"
    );
    assert!(!vault.root.join("sase_ideas.md").exists());
    assert!(vault.is_clean());
    assert_eq!(vault.read("log.md"), "See [[sase#^park]].\n");
    let after = vault.read("sase.md");
    for line in before.lines() {
        assert!(after.contains(line), "{line}: {after}");
    }
    assert!(
        after.contains("^due") && !after.contains("idea_note"),
        "{after}"
    );

    let again = successful(vault.switch(&["disable", "sase"]));
    assert_eq!(again["commit"], Value::Null);
    assert_eq!(
        stdout(&vault.run(&["ideas", "disable", "sase"])),
        "✓ sase has no idea note\n"
    );
}

#[test]
fn disable_keeps_a_note_with_other_text() {
    let vault = Vault::new(
        "switch-kept",
        "",
        &format!("Why these wait.\n\n## Tasks\n\n### P2\n\n{PARK}"),
    );
    // It works without the key too.
    vault.put("sase.md", &owner("").replace(KEY, ""));
    let report = successful(vault.switch(&["disable", "sase"]));
    assert_eq!(report["switch"]["note"], "kept");
    assert_eq!(report["switch"]["key"], "unchanged");
    assert!(report["warnings"][0]
        .as_str()
        .unwrap()
        .contains("has other text"));
    assert!(vault.read("sase.md").contains("^park\n\t- a note\n"));
    let idea = vault.read("sase_ideas.md");
    assert!(idea.contains("Why these wait.") && !idea.contains("#task"));
}

#[test]
fn disable_never_touches_a_note_that_is_not_the_owners() {
    let vault = Vault::new("switch-foreign", PARK, "");
    let notebook = "---\ntype: \"[[notebook]]\"\n---\n\nText\n";
    vault.put("sase_ideas.md", notebook);
    let report = successful(vault.switch(&["disable", "sase"]));
    assert_eq!(report["switch"]["key"], "removed");
    assert_eq!(report["switch"]["idea_note"], Value::Null);
    assert_eq!(report["counts"]["moves"], 0);
    assert_eq!(vault.read("sase_ideas.md"), notebook);
    assert!(!vault.read("sase.md").contains("idea_note"));
}

#[test]
fn disable_stops_when_a_task_cannot_go_home() {
    let vault = Vault::new(
        "switch-stuck",
        PARK,
        &format!(
            "## Tasks\n\n{HOME}- [?] #task Other [priority:: low] ^park\n"
        ),
    );
    let (code, message) = vault.refused(&["disable", "sase"]);
    assert_eq!(code, "tasks_left");
    assert_eq!(message, "1 task cannot go home; nothing was written");
    let (_, preview) = vault.switch(&["disable", "sase", "-n"]);
    assert_eq!(preview["pairs"][0]["left"][0]["code"], "in_both_notes");
}

#[test]
fn only_the_moving_machine_switches() {
    let fleet = Fleet::enrolled("ideas-switch");
    let athena = &fleet.athena;
    configure(athena, "[athena]");
    add_pair(athena);
    for turn in ["enable", "disable"] {
        let output = athena.run(&["ideas", turn, "sase", "-f", "json"]);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(json_of(&output)["error"]["code"], "not_the_moving_machine");
        let output = athena.run(&["ideas", turn, "sase", "-n", "-f", "json"]);
        assert_success(&output);
        let preview = json_of(&output);
        assert_eq!(
            preview["counts"]["moves"],
            if turn == "enable" { 2 } else { 1 }
        );
        assert_eq!(
            preview["cannot_apply"]["message"],
            "mac moves tasks, not this machine"
        );
    }
    assert!(athena.read("sase.md").contains("^park"));
}

/// The last row of the `=` settings editor.
fn row(shown: &Value) -> &Value {
    let rows = shown["contract"]["settings"].as_array().expect("settings");
    let row = rows.last().expect("a row");
    assert_eq!(row["id"], "idea_note", "{shown:#}");
    row
}

#[test]
fn the_settings_row_follows_the_switch_and_takes_no_value() {
    let vault = Vault::without_pair("row", PARK);
    let show =
        || json_of(&vault.run(&["props", "show", "sase.md", "-f", "json"]));
    let refused = |op: Value, command: &str| {
        let shown = show();
        let before = vault.read("sase.md");
        let input = json!({
            "schema_version": 1, "expect": shown["fingerprint"], "ops": [op],
        });
        let output = run_with_stdin(
            &mut vault
                .bob(&["props", "update", "sase.md", "-i", "-", "-f", "json"]),
            &input.to_string(),
        );
        assert_eq!(output.status.code(), Some(2), "{op}");
        let error = &json_of(&output)["error"];
        assert_eq!(error["code"], "prop_setting_disabled", "{op}: {error}");
        assert!(
            error["hint"].as_str().unwrap().contains(command),
            "{op}: {error}"
        );
        assert_eq!(vault.read("sase.md"), before, "{op}");
    };

    let shown = show();
    let off = row(&shown);
    assert_eq!(off["effective"]["label"], "Off");
    assert_eq!(off["effective"]["value"], Value::Null);
    assert_eq!(off["action"], "ideas_enable");
    assert_eq!(
        (&off["declared"], &off["disabled"]),
        (&json!(false), &json!(false))
    );
    let link = "[[sase_ideas]]";
    for op in [
        json!({"op": "setting.set", "setting": "idea_note", "value": link}),
        json!({"op": "prop.set", "key": "idea_note", "value": link}),
        json!({"op": "prop.set_yaml", "key": "idea_note", "yaml": "x"}),
    ] {
        refused(op, "bob ideas enable sase");
    }

    successful(vault.switch(&["enable", "sase.md"]));
    let shown = show();
    let on = row(&shown);
    assert_eq!(on["value"], link);
    assert_eq!(on["effective"]["value"], "sase_ideas");
    assert_eq!(on["effective"]["label"], "sase_ideas");
    assert_eq!(on["effective"]["from"], "sase_ideas.md");
    assert_eq!(on["action"], "ideas_disable");
    assert!(on.get("issues").is_none(), "{on}");
    for op in [
        json!({"op": "setting.clear", "setting": "idea_note"}),
        json!({"op": "prop.unset", "key": "idea_note"}),
        json!({"op": "prop.rename", "key": "idea_note", "to": "spare"}),
    ] {
        refused(op, "bob ideas disable sase");
    }

    // The key alone is gone, so the other half says what is wrong.
    vault.put("sase.md", &vault.read("sase.md").replace(KEY, ""));
    let shown = show();
    let broken = row(&shown);
    assert_eq!(broken["effective"]["label"], "Off");
    assert_eq!(broken["action"], "ideas_enable");
    assert_eq!(broken["issues"][0]["code"], "idea_note_one_way");

    successful(vault.switch(&["enable", "sase"]));
    successful(vault.switch(&["disable", "sase"]));
    assert_eq!(row(&show())["effective"]["label"], "Off");
}

#[test]
fn the_settings_row_is_locked_where_no_task_may_move() {
    let fleet = Fleet::enrolled("switch-row");
    for host in [&fleet.mac, &fleet.athena] {
        configure(host, "[]");
        add_pair(host);
    }
    let row_on = |host: &crate::note_queue::Host| {
        let output = host.run(&["props", "show", "sase.md", "-f", "json"]);
        assert_success(&output);
        row(&json_of(&output)).clone()
    };
    let locked = row_on(&fleet.athena);
    assert_eq!(locked["disabled"], true);
    assert_eq!(locked["reason"], "mac moves tasks, not this machine");
    assert_eq!(locked["effective"]["label"], "sase_ideas");
    let open = row_on(&fleet.mac);
    assert_eq!(open["disabled"], false);
    assert!(open.get("reason").is_none(), "{open}");
}
