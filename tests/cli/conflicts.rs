//! `bob conflicts` and the events behind it, through real syncs.

use std::{fs, path::Path, process::Output};

use serde_json::{json, Value};

use crate::support::*;
use crate::vault_merge::{fence, refused_note, Clones, BEDS};
use crate::vault_sync::{
    clobber_worktree, make_pending_task_losses_old, quarantined_conflict_files,
    read_vault_sync_status, seed_clobber_vault, seed_vault_sync_conflict,
};

const JOURNAL: &str = "_conflicts/journal/mac.jsonl";

/// `bob conflicts` in one vault, with that machine's sync status.
pub(crate) fn run_in(clones: &Clones, vault: &Path, args: &[&str]) -> Output {
    let mut command = bob_command();
    command
        .arg("conflicts")
        .args(args)
        .env("BOB_DIR", vault)
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            vault_sync_state_file(&clones.temp),
        )
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            vault_sync_lock_file(&clones.temp),
        )
        .env("HOME", clones.temp.path().join("home"))
        .env("HOSTNAME", "mac")
        .env("NO_COLOR", "1");
    command.output().expect("run bob conflicts")
}

pub(crate) fn report_with(clones: &Clones, args: &[&str]) -> Value {
    let before = vault_bytes(&clones.vault);
    let output = run_in(clones, &clones.vault, args);
    assert_success(&output);
    assert_eq!(vault_bytes(&clones.vault), before, "it only reads");
    serde_json::from_slice(&output.stdout).expect("one JSON document")
}

pub(crate) fn report(clones: &Clones) -> Value {
    report_with(clones, &["-f", "json"])
}

pub(crate) fn items(report: &Value) -> &Vec<Value> {
    report["items"].as_array().expect("items")
}

pub(crate) fn only(report: &Value) -> &Value {
    let [item] = items(report).as_slice() else {
        panic!("one item: {report:#}");
    };
    item
}

pub(crate) fn keys(item: &Value) -> Vec<&str> {
    item["choices"]
        .as_array()
        .expect("choices")
        .iter()
        .map(|choice| choice["key"].as_str().expect("key"))
        .collect()
}

pub(crate) fn answers(clones: &Clones, host: &str) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    clones
        .journal(host)
        .iter()
        .filter(|event| event["kind"] == "answered")
        .map(|event| (text(&event["id"]), text(&event["answer"])))
        .collect()
}

/// Both sides reworded one line. The remote version stays.
pub(crate) fn competing_edit(name: &str) -> (Clones, String) {
    let clones = Clones::new(name);
    let base = format!("# Garden\n\n{BEDS}");
    let local = base.replace("Early", "Before eight");
    let remote = base.replace("Early", "After dark");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", &base, &local, &remote)],
    );
    clones.sync();
    (clones, remote)
}

pub(crate) const SHED: &str = "# Shed\n\n## Ready\n\n- [ ] #task Oil the hinges ^oil-hinges\n\t- Both doors\n- [ ] #task Sweep the floor ^sweep-floor\n";

/// Take tasks out of `shed.md` and let the settling time pass. A note links to
/// the first one when `is_linked`.
pub(crate) fn removed_tasks(
    name: &str,
    is_linked: bool,
    after: &str,
) -> Clones {
    let clones = Clones::new(name);
    let link = if is_linked {
        "[[shed#^oil-hinges]]"
    } else {
        ""
    };
    clones.share(&[
        ("shed.md", SHED),
        ("today.md", &format!("# Today\n\nSee {link}\n")),
    ]);
    write_file(&clones.vault.join("shed.md"), after);
    clones.sync();
    assert_eq!(report(&clones)["counts"]["open"], 0, "not settled yet");
    make_pending_task_losses_old(&clones.temp);
    clones.sync();
    clones
}

#[test]
fn a_vault_with_nothing_set_aside_is_never_searched() {
    let clones = Clones::new("conflicts-zero");
    clones.share(&[("garden.md", BEDS)]);
    clones.sync();
    // A search would run `rg` or `git`.
    let output = {
        let mut command = bob_command();
        command
            .args(["conflicts", "-f", "json"])
            .env("BOB_DIR", &clones.vault)
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&clones.temp),
            )
            .env("PATH", clones.temp.path().join("nothing"));
        command.output().unwrap()
    };
    assert_success(&output);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["counts"]["open"], 0);
    assert_eq!(report["sync"]["state"], "ok");
    assert_eq!(report["undo"], Value::Null);
    assert_eq!(report["warnings"], json!([]));

    let human = stdout(&run_in(&clones, &clones.vault, &[]));
    assert_eq!(human, "No conflicts\n");
}

#[test]
fn a_competing_edit_shows_both_sides_until_the_note_has_it() {
    let (clones, remote) = competing_edit("conflicts-edit");
    let open = report(&clones);
    let item = only(&open);
    assert_eq!(item["kind"], "edit");
    assert_eq!(item["path"], "garden.md");
    assert_eq!(item["title"], "After dark");
    assert_eq!(item["parent"], "Water the beds");
    assert_eq!(
        (&item["from"], &item["kept"]),
        (&json!("local"), &json!("remote"))
    );
    assert_eq!(
        (&item["line"], &item["line_role"]),
        (&json!(5), &json!("block"))
    );
    assert_eq!(keys(item), ["restore", "keep"]);
    assert_eq!(item["default"], "keep");
    let changed = item["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["mark"] != " ")
        .map(|row| {
            (row["mark"].as_str().unwrap(), row["text"].as_str().unwrap())
        })
        .collect::<Vec<_>>();
    assert_eq!(changed, [("-", "- After dark"), ("+", "- Before eight")]);
    assert!(item["set_aside"].as_str().unwrap().contains("Before eight"));

    // The ID and title are still there, and neither settles a lost edit.
    let moved = remote.replace("# Garden\n", "# Garden\n\nA new line.\n");
    write_file(&clones.vault.join("garden.md"), &moved);
    clones.sync();
    let later = report(&clones);
    assert_eq!(only(&later)["line"], 7);
    assert_eq!(only(&later)["id"], item["id"]);
    assert_ne!(only(&later)["note_revision"], item["note_revision"]);
    assert_ne!(later["revision"], open["revision"]);
    assert_eq!(answers(&clones, "mac"), []);

    // Typed in by hand, it is gone at once, and stays gone when the line
    // changes again.
    write_file(
        &clones.vault.join("garden.md"),
        &moved.replace("After dark", "Before eight"),
    );
    assert_eq!(items(&report(&clones)).len(), 0);
    clones.sync();
    let id = item["id"].as_str().unwrap().to_string();
    assert_eq!(answers(&clones, "mac"), [(id, "fixed".to_string())]);
    write_file(
        &clones.vault.join("garden.md"),
        &moved.replace("After dark", "At noon"),
    );
    clones.sync();
    assert_eq!(report(&clones)["counts"]["open"], 0);
    assert_eq!(answers(&clones, "mac").len(), 1, "one answer is enough");
}

/// Every shape in `tests/fixtures/vault_block_merge`. A change that looks fixed
/// right after the merge would never be shown to anybody, and one that stays
/// after its version is taken would never go away.
#[test]
fn every_merge_fixture_opens_and_settles_what_it_set_aside() {
    let clones = Clones::new("conflicts-fixtures");
    let mut files = Vec::new();
    for entry in fs::read_dir("tests/fixtures/vault_block_merge").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "txt") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        let section = |name: &str| {
            let (_, rest) = text.split_once(&format!("@@ {name}\n")).unwrap();
            rest.split("@@ ").next().unwrap().to_string()
        };
        files.push((
            format!("{}.md", path.file_stem().unwrap().to_str().unwrap()),
            section("base"),
            section("local"),
            section("remote"),
        ));
    }
    let borrowed = files
        .iter()
        .map(|(note, base, local, remote)| {
            (
                note.as_str(),
                base.as_str(),
                local.as_str(),
                remote.as_str(),
            )
        })
        .collect::<Vec<_>>();
    seed_vault_sync_conflict(&clones.vault, &clones.peer, &borrowed);
    clones.sync();

    let events = clones.journal("mac");
    let names = |ids: Vec<&Value>| {
        events
            .iter()
            .filter(|event| ids.contains(&&event["id"]))
            .map(|event| {
                format!(
                    "{} {} {} {}",
                    event["path"],
                    event["from"],
                    event["change"],
                    event["title"]
                )
            })
            .collect::<Vec<_>>()
    };
    let open = report(&clones);
    let ids = items(&open)
        .iter()
        .map(|item| &item["id"])
        .collect::<Vec<_>>();
    let missed = events
        .iter()
        .map(|event| &event["id"])
        .filter(|id| !ids.contains(id))
        .collect();
    assert_eq!(names(missed), [""; 0], "looks fixed right after the merge");

    // Several fixtures use one ID, so each has the vault to itself.
    for (note, ..) in &borrowed {
        fs::remove_file(clones.vault.join(note)).unwrap();
    }
    for (note, _, local, remote) in &borrowed {
        for (side, text) in [("local", local), ("remote", remote)] {
            if !events
                .iter()
                .any(|event| event["from"] == side && event["path"] == *note)
            {
                continue;
            }
            write_file(&clones.vault.join(note), text);
            let output = run_in(&clones, &clones.vault, &["-f", "json"]);
            let open: Value = serde_json::from_slice(&output.stdout).unwrap();
            let ids = items(&open)
                .iter()
                .map(|item| &item["id"])
                .collect::<Vec<_>>();
            let left = events
                .iter()
                .filter(|event| event["from"] == side && event["path"] == *note)
                .map(|event| &event["id"])
                .filter(|id| ids.contains(id))
                .collect();
            assert_eq!(names(left), [""; 0], "taking the {side} version");
            fs::remove_file(clones.vault.join(note)).unwrap();
        }
    }
}

/// The task is meant to be in its new note. The old one, with an edit the
/// move did not have, is what is left to decide about.
#[test]
fn a_task_left_behind_by_a_move_settles_when_it_goes() {
    let clones = Clones::new("conflicts-stranded");
    let base = format!("# Garden\n\n{BEDS}");
    let edited = base.replace("Early", "Before eight");
    clones.share(&[("garden.md", &base), ("shed.md", "# Shed\n")]);
    write_file(&clones.vault.join("garden.md"), &edited);
    write_file(&clones.peer.join("garden.md"), "# Garden\n");
    write_file(&clones.peer.join("shed.md"), &format!("# Shed\n\n{BEDS}"));
    clones.push_from_peer("vault(apollo): 2 files");
    clones.sync();
    let open = report(&clones);
    let item = only(&open);
    assert_eq!(
        (&item["kind"], &item["path"]),
        (&json!("deletion"), &json!("garden.md"))
    );
    write_file(&clones.vault.join("garden.md"), "# Garden\n");
    assert_eq!(report(&clones)["counts"]["open"], 0);
}

#[test]
fn a_lost_task_comes_back_in_any_note() {
    let clones = Clones::new("conflicts-moved-back");
    let (base, local, remote) = refused_note();
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", &base, &local, &remote)],
    );
    clones.sync();
    let lost = |report: &Value| {
        items(report).iter().any(|item| {
            item["kind"] == "task" && item["title"] == "Order seed trays"
        })
    };
    let open = report(&clones);
    assert!(lost(&open), "{open:#}");
    assert_eq!(open["counts"]["tasks"], 1);

    // The ID alone, on a task that lost its notes, is not all of it.
    write_file(
        &clones.vault.join("shed.md"),
        "# Shed\n\n- [ ] #task Order seed trays ^order-seed-trays\n",
    );
    let partial = report(&clones);
    let item = items(&partial)
        .iter()
        .find(|item| item["title"] == "Order seed trays")
        .expect("still incomplete");
    assert_eq!(
        (&item["kind"], &item["path"]),
        (&json!("edit"), &json!("shed.md"))
    );
    assert!(item["reason"].as_str().unwrap().contains("not everything"));

    write_file(
        &clones.vault.join("shed.md"),
        "# Shed\n\n- [ ] #task Order seed trays ^order-seed-trays\n\t- Two sizes\n",
    );
    assert!(!lost(&report(&clones)));
    clones.sync();
    fs::remove_file(clones.vault.join("shed.md")).unwrap();
    assert!(!lost(&report(&clones)), "answered for good");
}

#[test]
fn a_proposed_deletion_closes_when_the_block_goes() {
    let clones = Clones::new("conflicts-deletion");
    let base = format!("# Garden\n\n{BEDS}");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[(
            "garden.md",
            &base,
            &base.replace("Early", "Before eight"),
            "# Garden\n",
        )],
    );
    clones.sync();
    let open = report(&clones);
    let item = only(&open);
    assert_eq!(item["kind"], "deletion");
    assert_eq!(keys(item), ["delete", "keep"]);
    assert_eq!(item["default"], "keep");
    assert_eq!(item["bulk_safe"], false);

    write_file(&clones.vault.join("garden.md"), "# Garden\n");
    assert_eq!(report(&clones)["counts"]["open"], 0);
}

#[test]
fn whole_files_name_their_copy_and_how_to_read_it() {
    let clones = Clones::new("conflicts-file");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("board.canvas", "{}\n", "{1}\n", "{2}\n")],
    );
    clones.sync();
    let open = report(&clones);
    let item = only(&open);
    assert_eq!(
        (&item["kind"], &item["line"]),
        (&json!("file"), &Value::Null)
    );
    let copy = item["copy"].as_str().expect("a copy");
    assert_eq!(clones.read(copy), "{1}\n");
    let printed = std::process::Command::new("sh")
        .args(["-c", item["inspect"].as_str().expect("a command")])
        .output()
        .unwrap();
    assert_eq!(stdout(&printed), "{1}\n");

    write_file(&clones.vault.join("board.canvas"), "{1}\n");
    assert_eq!(report(&clones)["counts"]["open"], 0);
}

#[test]
fn a_clobbered_note_is_a_conflict_with_the_replaced_text() {
    let clones = Clones::new("conflicts-clobber");
    let (recovery, sase) = seed_clobber_vault(&clones.vault);
    let work = clobber_worktree(&sase);
    write_file(&clones.vault.join("sase_agent_recovery.md"), &work);
    clones.sync();

    assert_eq!(clones.read("sase_agent_recovery.md"), recovery);
    let events = clones.journal("mac");
    let [event] = events.as_slice() else {
        panic!("{events:#?}");
    };
    assert_eq!(
        (&event["kind"], &event["cause"]),
        (&json!("opened"), &json!("clobber"))
    );
    assert_eq!(event["local"]["commit"], Value::Null);
    let blob = |side: &str| {
        stdout(&git_in(
            &clones.vault,
            ["cat-file", "blob", event[side]["blob"].as_str().unwrap()],
        ))
    };
    assert_eq!(blob("local"), work, "the bytes that were on disk");
    assert_eq!(blob("remote"), recovery, "the bytes that were kept");
    let open = report(&clones);
    assert_eq!(only(&open)["label"], "Overwritten note");
    assert_eq!(clones.read(only(&open)["copy"].as_str().unwrap()), work);
}

#[test]
fn a_clobber_found_again_after_a_crash_is_one_conflict() {
    let clones = Clones::new("conflicts-clobber-crash");
    let (_, sase) = seed_clobber_vault(&clones.vault);
    let work = clobber_worktree(&sase);
    let note = clones.vault.join("sase_agent_recovery.md");
    write_file(&note, &work);
    let hook = clones.vault.join(".git/hooks/pre-commit");
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    let failed = clones.command("mac", "").output().unwrap();
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    let events = clones.journal("mac");
    assert_eq!(events.len(), 1);

    // As if the crash had come right before the note was restored.
    git_in(&clones.vault, ["reset", "-q", "--", "_conflicts"]);
    write_file(&note, &work);
    fs::remove_file(&hook).unwrap();
    clones.sync();
    assert_eq!(clones.journal("mac"), events);
    assert_eq!(quarantined_conflict_files(&clones.vault).len(), 1);
    assert_eq!(report(&clones)["counts"]["files"], 1);
}

#[test]
fn a_linked_loss_is_a_conflict_with_the_whole_block() {
    let clones = removed_tasks(
        "conflicts-linked",
        true,
        "# Shed\n\n## Ready\n\n- [ ] #task Sweep the floor ^sweep-floor\n",
    );
    let open = report(&clones);
    let item = only(&open);
    assert_eq!(
        (&item["kind"], &item["cause"]),
        (&json!("task"), &json!("task_loss"))
    );
    assert_eq!(
        item["set_aside"],
        "- [ ] #task Oil the hinges ^oil-hinges\n\t- Both doors"
    );
    assert_eq!(item["where"], "Ready");
    assert_eq!(
        (&item["line"], &item["line_role"]),
        (&json!(5), &json!("insert"))
    );
    assert_eq!(item["linked_from"], json!(["today.md"]));
    assert_eq!(keys(item), ["restore", "keep"]);
    assert_eq!(item["default"], "restore");
    assert_eq!(item["bulk_safe"], true);
    assert_eq!(open["counts"]["removed"], 0);

    write_file(&clones.vault.join("shed.md"), SHED);
    clones.sync();
    assert_eq!(report(&clones)["counts"]["open"], 0);
    assert_eq!(answers(&clones, "mac").len(), 1);
}

#[test]
fn a_loss_that_cannot_be_recorded_is_recorded_later() {
    let clones = Clones::new("conflicts-unrecorded");
    clones.share(&[("shed.md", SHED), ("today.md", "[[shed#^oil-hinges]]\n")]);
    write_file(&clones.vault.join("shed.md"), "# Shed\n");
    clones.sync();
    make_pending_task_losses_old(&clones.temp);
    // A file where the journals go.
    let in_the_way = clones.vault.join("_conflicts/journal");
    write_file(&in_the_way, "");
    let output = clones.command("mac", "").output().unwrap();
    assert!(
        stderr(&output).contains("could not record lost tasks"),
        "{output:?}"
    );
    fs::remove_file(&in_the_way).unwrap();
    clones.sync();
    let open = report(&clones);
    assert_eq!(only(&open)["title"], "Oil the hinges");
    assert_eq!(open["counts"]["removed"], 1);
}

#[test]
fn an_unlinked_removal_is_only_offered_back() {
    let clones =
        removed_tasks("conflicts-removed", false, "# Shed\n\n## Ready\n");
    let quiet = report(&clones);
    assert_eq!(quiet["counts"]["open"], 0);
    assert_eq!(quiet["counts"]["removed"], 2);
    assert_eq!(quiet["removed"], json!([]), "only when asked for");

    let full = report_with(&clones, &["-r", "-f", "json"]);
    let removed = full["removed"].as_array().unwrap();
    assert_eq!(removed.len(), 2, "{full:#}");
    assert!(removed.iter().all(|item| {
        item["label"] == "Removed task" && keys(item) == ["restore"]
    }));
    let human = stdout(&run_in(&clones, &clones.vault, &["--removed"]));
    assert!(human.contains("Recently removed: 2 tasks"), "{human}");
    assert!(human.contains("- Both doors"), "{human}");

    // Put back by hand, it leaves the list for good.
    write_file(&clones.vault.join("shed.md"), SHED);
    clones.sync();
    assert_eq!(answers(&clones, "mac").len(), 2);
    assert_eq!(report(&clones)["counts"]["removed"], 0);
}

#[test]
fn a_lost_parent_shows_its_children_once() {
    let clones = Clones::new("conflicts-nested");
    let nested = "# Shed\n\n- [ ] #task Fix the roof ^fix-roof\n\t- [ ] #task Buy tar ^buy-tar\n";
    clones.share(&[
        ("shed.md", nested),
        ("today.md", "[[shed#^fix-roof]] and [[shed#^buy-tar]]\n"),
    ]);
    write_file(&clones.vault.join("shed.md"), "# Shed\n");
    clones.sync();
    make_pending_task_losses_old(&clones.temp);
    clones.sync();
    let open = report(&clones);
    assert_eq!(only(&open)["title"], "Fix the roof");
    assert!(only(&open)["set_aside"]
        .as_str()
        .unwrap()
        .contains("^buy-tar"));
}

/// Neither a second clone nor a vault that ignores everything may miss the
/// first event of a journal.
#[test]
fn every_first_event_reaches_the_other_clone() {
    let clones = Clones::new("conflicts-ignored");
    clones.share(&[
        (".gitignore", "*\n!.gitignore\n!*/\n!*.md\n"),
        ("shed.md", SHED),
        ("today.md", "[[shed#^oil-hinges]]\n"),
    ]);
    write_file(&clones.vault.join("shed.md"), "# Shed\n");
    clones.sync();
    make_pending_task_losses_old(&clones.temp);
    clones.sync();
    git_in(
        &clones.peer,
        ["pull", "-q", "--ff-only", "origin", "master"],
    );
    let there = run_in(
        &clones,
        &clones.vault,
        &["-f", "json", "-b", path_str(&clones.peer)],
    );
    assert_success(&there);
    let there: Value = serde_json::from_slice(&there.stdout).unwrap();
    assert_eq!(only(&there)["title"], "Oil the hinges");
    assert_eq!(there["sync"]["state"], "unknown", "another vault's status");
}

/// An answer can be written outside of a sync, into a journal Git ignores and
/// `git status` never mentions.
#[test]
fn a_journal_written_outside_of_a_sync_is_published() {
    let (clones, _) = competing_edit("conflicts-outside");
    clones.share(&[(".gitignore", "*\n!.gitignore\n!*/\n!*.md\n")]);
    clones.sync();
    let events = clones.journal("mac");
    let answer = json!({
        "v": 1, "ts": "2026-12-22T10:00:00-05:00", "host": "phone",
        "kind": "answered", "event": "e-aaaaaaaaaaaa", "id": events[0]["id"],
        "after": [events[0]["event"]], "answer": "keep",
    });
    write_file(
        &clones.vault.join("_conflicts/journal/phone.jsonl"),
        &format!("{answer}\n"),
    );
    assert_eq!(report(&clones)["counts"]["open"], 0);
    clones.sync();
    git_in(
        &clones.peer,
        ["pull", "-q", "--ff-only", "origin", "master"],
    );
    assert!(clones.peer.join("_conflicts/journal/phone.jsonl").exists());
}

#[test]
fn different_answers_from_two_hosts_reopen_the_question() {
    let (clones, _) = competing_edit("conflicts-disputed");
    let events = clones.journal("mac");
    for (host, answer) in [("mac", "keep"), ("phone", "restore")] {
        let line = json!({
            "v": 1, "ts": "2026-12-22T10:00:00-05:00", "host": host,
            "kind": "answered", "event": format!("e-{host}"),
            "id": events[0]["id"], "after": [events[0]["event"]],
            "answer": answer,
        });
        let path = clones
            .vault
            .join(format!("_conflicts/journal/{host}.jsonl"));
        let old = fs::read_to_string(&path).unwrap_or_default();
        write_file(&path, &format!("{old}{line}\n"));
    }
    let open = report(&clones);
    assert_eq!(
        only(&open)["reason"],
        "Answered differently: keep on mac, restore on phone."
    );
    clones.sync();
    assert_eq!(report(&clones)["counts"]["open"], 1);
}

#[test]
fn a_malformed_record_is_reported_and_hides_nothing() {
    let (clones, _) = competing_edit("conflicts-malformed");
    let path = clones.vault.join(JOURNAL);
    let old = fs::read_to_string(&path).unwrap();
    write_file(&path, &format!("{{\"half\": \n{old}"));
    let open = report(&clones);
    assert_eq!(open["counts"]["open"], 1);
    let warnings = open["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].as_str().unwrap().contains("mac.jsonl:1"));
    clones.sync();
    assert!(
        clones.read(JOURNAL).starts_with("{\"half\""),
        "kept as it is"
    );

    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let failed = run_in(&clones, &clones.vault, &["-f", "json"]);
    assert_eq!(failed.status.code(), Some(1));
    let failed: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["error"]["code"], "journal_unreadable");
}

#[test]
fn missing_evidence_keeps_the_conflict_with_a_reason() {
    let (clones, _) = competing_edit("conflicts-gone");
    fs::remove_file(clones.vault.join("garden.md")).unwrap();
    let open = report(&clones);
    assert_eq!(only(&open)["reason"], "It is no longer in garden.");
    assert_eq!(keys(only(&open)), ["keep"]);
}

/// Stop sync the way it stops itself: one merge fails in two cycles.
pub(crate) fn halt(clones: &Clones) {
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[
            (
                "garden.md",
                "# Garden\n",
                "# Garden\n\nMine\n",
                "# Garden\n",
            ),
            ("shed.md", "# Shed\n", "# Shed\n", "# Shed\n\nTheirs\n"),
        ],
    );
    write_executable(
        &clones.vault.join(".git/hooks/pre-commit"),
        "#!/bin/sh\nif test -f .git/MERGE_HEAD; then exit 1; fi\nexit 0\n",
    );
    for _ in 0..3 {
        let failed = clones.command("mac", "").output().unwrap();
        assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    }
}

#[test]
fn a_halted_sync_shows_without_any_conflict_until_it_recovers() {
    let clones = Clones::new("conflicts-halted");
    halt(&clones);
    let halted = report(&clones);
    assert_eq!(halted["counts"]["open"], 0);
    assert_eq!(halted["sync"]["state"], "halted");
    assert!(halted["sync"]["reason"].is_string());
    assert!(halted["sync"]["runbook"].is_string());
    let human = stdout(&run_in(&clones, &clones.vault, &[]));
    assert!(human.contains("Sync stopped"), "{human}");
    assert!(human.contains("#halted-sync"), "{human}");

    // A cycle that fails for another reason proves nothing about the merge.
    let index_lock = clones.vault.join(".git/index.lock");
    let config = clones.vault.join(".git/config");
    let good = fs::read(&config).unwrap();
    fs::write(&config, "[broken\n").unwrap();
    let failed = clones.command("mac", "").output().unwrap();
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    fs::write(&config, good).unwrap();
    assert!(!index_lock.exists());
    assert_eq!(report(&clones)["sync"]["state"], "halted");

    fs::remove_file(clones.vault.join(".git/hooks/pre-commit")).unwrap();
    git_in(&clones.vault, ["commit", "-q", "--no-edit"]);
    clones.sync();
    assert_eq!(report(&clones)["sync"]["state"], "ok");
}

/// Put a notifier in front of the real one that writes down what it is told.
pub(crate) fn notified_sync(clones: &Clones) -> Vec<String> {
    let bin = clones.temp.path().join("notify");
    let log = clones.temp.path().join("notified");
    fs::create_dir_all(&bin).unwrap();
    for name in ["notify-send", "osascript"] {
        write_executable(
            &bin.join(name),
            &format!(
                "#!/bin/sh\nfor last in \"$@\"; do :; done\nprintf '%s\\n' \"$last\" >> '{}'\n",
                log.display()
            ),
        );
    }
    let _ = fs::remove_file(&log);
    let output = clones
        .command("mac", "")
        .env("BOB_VAULT_SYNC_NOTIFY", "1")
        .env("PATH", path_with_prefix(&bin))
        .output()
        .unwrap();
    assert_success(&output);
    fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn age_reminder(clones: &Clones) {
    let mut status = read_vault_sync_status(&clones.temp);
    assert!(
        status["conflict_reminder"]["sent_at"].is_string(),
        "{status}"
    );
    status["conflict_reminder"]["sent_at"] = json!("2020-01-01T00:00:00-05:00");
    write_file(
        &vault_sync_state_file(&clones.temp),
        &serde_json::to_string_pretty(&status).unwrap(),
    );
}

#[test]
fn an_open_conflict_notifies_once_and_then_every_two_hours() {
    let clones = Clones::new("conflicts-notify");
    let base = format!("# Garden\n\n{BEDS}");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[(
            "garden.md",
            &base,
            &base.replace("Early", "Before eight"),
            &base.replace("Early", "After dark"),
        )],
    );
    let named =
        "Sync set aside an edit under \"Water the beds\" in garden. Press ]c in Obsidian.";
    let told = |sent: &[String], text: &str| {
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(
            sent[0].contains(&text.replace(
                '"',
                if cfg!(target_os = "macos") {
                    "\\\""
                } else {
                    "\""
                }
            )),
            "{sent:?}"
        );
    };
    told(&notified_sync(&clones), named);
    assert_eq!(notified_sync(&clones), [""; 0], "an idle cycle is quiet");
    age_reminder(&clones);
    told(&notified_sync(&clones), &format!("Still open: {named}"));
    assert_eq!(notified_sync(&clones), [""; 0], "the clock is saved");

    // Turned off, nothing is said and the clock does not move.
    age_reminder(&clones);
    clones.sync();
    let status = read_vault_sync_status(&clones.temp);
    assert_eq!(
        status["conflict_reminder"]["sent_at"],
        "2020-01-01T00:00:00-05:00"
    );
    let dry = clones.command("mac", "").arg("--dry-run").output().unwrap();
    assert_success(&dry);
    assert_eq!(read_vault_sync_status(&clones.temp), status);
}

#[test]
fn text_typed_into_an_unfinished_merge_notifies_like_any_conflict() {
    let clones = fence("conflicts-typed");
    clones.leave_unfinished("merge");
    let note = clones.vault.join("fence.md");
    let marked = fs::read_to_string(&note).unwrap();
    write_file(&note, &format!("{marked}typed later\n"));
    let named = "Sync set aside text typed into fence during a merge. Press ]c in Obsidian.";
    let told = |sent: &[String], text: &str| {
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(sent[0].contains(text), "{sent:?}");
    };
    let first = notified_sync(&clones);
    told(&first, named);
    assert!(!first[0].contains("Still open"), "{first:?}");
    assert_eq!(notified_sync(&clones), [""; 0], "an idle cycle is quiet");
    age_reminder(&clones);
    told(&notified_sync(&clones), &format!("Still open: {named}"));
    assert_eq!(clones.journal("mac").len(), 1, "it never settles by itself");
}

#[test]
fn a_conflict_pulled_from_another_host_notifies_here_too() {
    let clones = Clones::new("conflicts-pulled");
    clones.share(&[("garden.md", BEDS)]);
    let (other, _) = competing_edit("conflicts-pulled-other");
    let mut event = other.journal("mac").remove(0);
    event["host"] = json!("athena");
    write_file(
        &clones.peer.join("_conflicts/journal/athena.jsonl"),
        &format!("{event}\n"),
    );
    clones.push_from_peer("vault(athena): 1 file");
    let sent = notified_sync(&clones);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("Water the beds"), "{sent:?}");
}

#[test]
fn vault_sync_status_lists_open_conflicts() {
    let (clones, _) = competing_edit("conflicts-status");
    let status = |args: &[&str]| {
        let output = clones
            .command("mac", "")
            .arg("status")
            .args(args)
            .output()
            .unwrap();
        assert_success(&output);
        stdout(&output)
    };
    let human = status(&[]);
    assert!(
        human.contains("open_conflicts: 1 (see bob conflicts)"),
        "{human}"
    );
    assert!(
        human.contains("Competing edit \"After dark\" in garden"),
        "{human}"
    );
    let json: Value = serde_json::from_str(&status(&["--json"])).unwrap();
    let [open] = json["open_conflicts"].as_array().unwrap().as_slice() else {
        panic!("{json:#}");
    };
    assert_eq!(open["path"], "garden.md");
    assert_eq!(open["kind"], "edit");
}

/// Swap what differs from run to run for values that read like real ones.
fn normalized(clones: &Clones, mut report: Value) -> Value {
    let time = json!("2026-12-22T09:32:09-05:00");
    let vault = path_str(&clones.vault).to_string();
    report["revision"] = json!("5b0e7d2c9a1f4e63");
    let sync = report["sync"].as_object_mut().expect("sync");
    for key in ["last_attempt_at", "last_success_at"] {
        assert!(sync[key].is_string(), "{sync:?}");
        sync[key] = json!("2026-12-22T09:33:10-05:00");
    }
    if let Some(Value::String(reason)) = sync.get_mut("reason") {
        let words = reason
            .split(' ')
            .map(|word| {
                let is_commit = word.len() > 6
                    && word.bytes().all(|byte| byte.is_ascii_hexdigit());
                if is_commit {
                    "4f1a90b2c7d3"
                } else {
                    word
                }
            })
            .collect::<Vec<_>>();
        *reason = words.join(" ");
    }
    if let Some(undo) = report["undo"].as_object_mut() {
        undo["receipt"] = json!("r-7c1f04a9d2be");
        undo["at"] = json!("2026-12-22T09:33:02-05:00");
        let count = undo["ids"].as_array().expect("ids").len();
        undo["ids"] = (1..=count)
            .map(|number| json!(format!("c-{number:012}")))
            .collect();
    }
    let mut number = 0;
    for list in ["items", "removed"] {
        for item in report[list].as_array_mut().expect("a list") {
            number += 1;
            item["id"] = json!(format!("c-{number:012}"));
            item["at"] = time.clone();
            if let Some(copy) = item["copy"].as_str() {
                // `_conflicts/<note>.<side>-<time>.<extension>`
                let (stem, kind) = copy.rsplit_once('.').expect("a kind");
                let stem = &stem[..stem.len() - "2026-12-22T093209-0500".len()];
                item["copy"] =
                    json!(format!("{stem}2026-12-22T093209-0500.{kind}"));
            }
            if let Some(inspect) = item["inspect"].as_str() {
                item["inspect"] =
                    json!(inspect.replace(&vault, "/home/you/bob"));
            }
        }
    }
    report
}

pub(crate) fn check_fixture(name: &str, clones: &Clones, args: &[&str]) {
    check_json(name, normalized(clones, report_with(clones, args)));
}

pub(crate) fn check_json(name: &str, actual: Value) {
    let path = format!("tests/fixtures/conflicts/{name}.json");
    if std::env::var_os("BOB_UPDATE_GOLDENS").is_some() {
        let text = serde_json::to_string_pretty(&actual).unwrap();
        fs::write(&path, format!("{text}\n")).unwrap();
        return;
    }
    let expected: Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(actual, expected, "{path}\n{actual:#}");
}

/// The files Obsidian and Mac Capture test against are what the command
/// prints. `queue.json` is made in `note_queue.rs`.
#[test]
fn shared_fixtures_are_what_the_command_prints() {
    let json = ["-f", "json"];

    let clones = Clones::new("fixture-zero");
    clones.share(&[("garden.md", BEDS)]);
    clones.sync();
    check_fixture("zero", &clones, &json);

    let clones = Clones::new("fixture-halted");
    clones.sync();
    halt(&clones);
    check_fixture("halted", &clones, &json);

    let garden = |tasks: &str| {
        format!("# Garden\n\n## Next & In Progress\n\n{tasks}\n## Later\n")
    };
    let trays = "- [ ] #task Order seed trays [priority:: high] ^order-seed-trays\n\t- Two sizes\n";
    let clones = Clones::new("fixture-edit");
    let base = garden(trays);
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[(
            "garden.md",
            &base,
            &base.replace("seed trays [", "ten seed trays ["),
            &base.replace("seed trays [", "peat pots ["),
        )],
    );
    clones.sync();
    check_fixture("edit", &clones, &json);

    let clones = Clones::new("fixture-deletion");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[(
            "garden.md",
            &base,
            &base.replace("Two sizes", "Three sizes"),
            &garden(""),
        )],
    );
    clones.sync();
    check_fixture("deletion", &clones, &json);

    let clones = Clones::new("fixture-file");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[(
            "beds.canvas",
            "{}\n",
            "{\"nodes\":[]}\n",
            "{\"edges\":[]}\n",
        )],
    );
    clones.sync();
    check_fixture("file", &clones, &json);

    // One task something links to, and one that nothing does.
    let clones = removed_tasks(
        "fixture-task",
        true,
        "# Shed\n\n## Ready\n\n- [ ] #task Paint the door ^paint-door\n",
    );
    check_fixture("task", &clones, &json);
    check_fixture("removed", &clones, &["-r", "-f", "json"]);
}
