//! `bob conflicts resolve` and `bob conflicts undo`, on conflicts that real
//! syncs left behind.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Output,
    sync::Mutex,
    thread,
};

use serde_json::{json, Value};

use crate::conflicts::{
    answers, check_fixture, check_json, competing_edit, halt, items, keys,
    only, removed_tasks, report, report_with, run_in, SHED,
};
use crate::support::*;
use crate::vault_merge::{refused_note, Clones, BEDS};
use crate::vault_sync::{
    clobber_worktree, make_pending_task_losses_old, quarantined_conflict_files,
    seed_clobber_vault, seed_vault_sync_conflict,
};

const JSON: [&str; 2] = ["-f", "json"];

fn run(clones: &Clones, args: &[&str]) -> Output {
    run_in(clones, &clones.vault, args)
}

fn read_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {output:?}"))
}

/// The list with Recently removed, as a client that shows both sees it.
fn full(clones: &Clones) -> Value {
    report_with(clones, &["-r", "-f", "json"])
}

fn text(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("text, not {value}"))
}

/// Answer as a client does: with the revision of the list it shows.
fn answer(clones: &Clones, ids: &[&Value], choice: &str) -> Value {
    let list = full(clones);
    let mut args = vec!["resolve", "-c", choice, "-R", text(&list["revision"])];
    for id in ids {
        args.extend(["-i", text(id)]);
    }
    args.extend(JSON);
    let output = run(clones, &args);
    assert_success(&output);
    let done = read_json(&output);
    assert_eq!(
        (&done["ok"], &done["dry_run"]),
        (&json!(true), &json!(false))
    );
    done
}

/// Take back the answer the list offers to take back.
fn undo(clones: &Clones) -> Value {
    let list = report(clones);
    let receipt = text(&list["undo"]["receipt"]);
    let output = run(clones, &["undo", "-r", receipt, "-f", "json"]);
    assert_success(&output);
    read_json(&output)
}

/// Run a request that must change nothing at all, and return its error.
fn refused(clones: &Clones, args: &[&str], exit_code: i32) -> (String, String) {
    let before = (notes(clones), head(clones), status(clones));
    let output = run(clones, &[args, &JSON].concat());
    assert_eq!(output.status.code(), Some(exit_code), "{output:?}");
    assert_eq!((notes(clones), head(clones), status(clones)), before);
    let error = &read_json(&output)["error"];
    (
        text(&error["code"]).to_string(),
        text(&error["message"]).to_string(),
    )
}

/// Every file of the vault, journals included, without Git's own.
fn notes(clones: &Clones) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = vault_bytes(&clones.vault);
    files.retain(|path, _| !path.starts_with(clones.vault.join(".git")));
    files
}

fn git_text(clones: &Clones, args: &[&str]) -> String {
    stdout(&git_in(&clones.vault, args))
}

fn head(clones: &Clones) -> String {
    git_text(clones, &["rev-parse", "HEAD"])
}

fn status(clones: &Clones) -> String {
    git_text(clones, &["status", "--porcelain"])
}

fn committed_paths(clones: &Clones) -> Vec<String> {
    git_text(clones, &["show", "--name-only", "--format=", "HEAD"])
        .lines()
        .map(str::to_string)
        .collect()
}

fn opened(clones: &Clones) -> usize {
    clones
        .journal("mac")
        .iter()
        .filter(|event| event["kind"] == "opened")
        .count()
}

/// Sync until a loss would have settled and been reported.
fn sync_twice(clones: &Clones) {
    clones.sync();
    make_pending_task_losses_old(&clones.temp);
    clones.sync();
}

/// A task that a note links to is gone from between two others.
fn lost_task(name: &str) -> Clones {
    let clones = Clones::new(name);
    clones.share(&[
        ("shed.md", &with_paint(SHED)),
        ("today.md", "[[shed#^oil-hinges]]\n"),
    ]);
    write_file(&clones.vault.join("shed.md"), &without_hinges());
    sync_twice(&clones);
    assert_eq!(only(&report(&clones))["title"], "Oil the hinges");
    clones
}

fn with_paint(shed: &str) -> String {
    shed.replace(
        "## Ready\n\n",
        "## Ready\n\n- [ ] #task Paint the door ^paint-door\n",
    )
}

fn without_hinges() -> String {
    with_paint(SHED).replace(
        "- [ ] #task Oil the hinges ^oil-hinges\n\t- Both doors\n",
        "",
    )
}

#[test]
fn a_lost_task_goes_back_to_its_place_and_undo_takes_it_out_again() {
    let clones = lost_task("answers-restore");
    let before = head(&clones);
    let id = only(&report(&clones))["id"].clone();
    let output = run(&clones, &["resolve", "-i", text(&id)]);
    assert_success(&output);
    let said = stdout(&output);
    assert!(
        said.contains("✓ Restored \"Oil the hinges\" in shed"),
        "{said}"
    );
    assert!(said.contains("Undo: bob conflicts undo -r r-"), "{said}");
    assert_eq!(clones.read("shed.md"), with_paint(SHED));
    assert_eq!(
        committed_paths(&clones),
        ["_conflicts/journal/mac.jsonl", "shed.md"]
    );
    assert_eq!(git_text(&clones, &["rev-parse", "HEAD^"]), before);
    assert_eq!(status(&clones), "");

    let list = report(&clones);
    assert_eq!(list["counts"]["open"], 0);
    assert_eq!(list["undo"]["ids"], json!([id]));
    assert_eq!(list["undo"]["label"], "Restored \"Oil the hinges\" in shed");
    assert_eq!(answers(&clones, "mac").len(), 1);

    // The answer is published, and nothing about it looks like a new loss,
    // also once it is taken back.
    let conflicts = opened(&clones);
    sync_twice(&clones);
    assert_eq!(report(&clones)["counts"]["open"], 0);
    let undone = undo(&clones);
    assert_eq!(undone["answered"][0]["id"], id);
    assert_eq!(undone["answered"][0]["line"], 6);
    assert_eq!(undone["remaining"], 1);
    assert_eq!(clones.read("shed.md"), without_hinges());
    sync_twice(&clones);
    let list = report(&clones);
    assert_eq!(only(&list)["id"], id);
    assert_eq!(list["undo"], Value::Null);
    assert_eq!(opened(&clones), conflicts);
}

/// Every shape in `tests/fixtures/vault_block_merge`: each choice the list
/// offers works, settles the conflict, and can be undone byte for byte.
#[test]
fn every_choice_of_every_merge_fixture_works_and_can_be_undone() {
    let fixtures = fs::read_dir("tests/fixtures/vault_block_merge")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "txt"))
        .collect::<Vec<_>>();
    let (queue, made) = (Mutex::new(fixtures), Mutex::new(BTreeSet::new()));
    let next = || queue.lock().unwrap().pop();
    // Each fixture has a vault to itself, because several use one ID.
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some(path) = next() {
                    let choices = try_every_choice(&path);
                    made.lock().unwrap().extend(choices);
                }
            });
        }
    });
    let made = made.into_inner().unwrap().into_iter().collect::<Vec<_>>();
    assert_eq!(
        made,
        [
            "addition restore",
            "deletion delete",
            "edit restore",
            "file restore",
            "missing restore",
            "move restore",
        ]
    );
}

/// Give and undo each answer to one fixture. Returns what was changed how.
fn try_every_choice(fixture: &Path) -> Vec<String> {
    let sections = fs::read_to_string(fixture).unwrap();
    let section = |name: &str| {
        let (_, rest) = sections.split_once(&format!("@@ {name}\n"))?;
        Some(rest.split("@@ ").next().unwrap())
    };
    // A refused note has no such section, and is a conflict as a whole.
    if section("set aside").is_some_and(|list| list.trim().is_empty()) {
        return Vec::new();
    }
    let [base, local, remote] =
        ["base", "local", "remote"].map(|name| section(name).unwrap());
    let name = fixture.file_stem().unwrap().to_str().unwrap();
    let clones = Clones::new(&format!("answers-{name}"));
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", base, local, remote)],
    );
    clones.sync();
    let merged = clones.read("garden.md");
    let mut made = Vec::new();
    for item in items(&full(&clones)) {
        for choice in keys(item).into_iter().filter(|key| *key != "keep") {
            let what = format!("{name}: {choice} {}", item["title"]);
            let done = answer(&clones, &[&item["id"]], choice);
            assert_ne!(clones.read("garden.md"), merged, "{what}");
            assert_eq!(done["files"].as_array().unwrap().len(), 1, "{what}");
            let now = report(&clones);
            let is_open = items(&now).iter().any(|it| it["id"] == item["id"]);
            assert!(!is_open, "{what} settles it");
            undo(&clones);
            assert_eq!(clones.read("garden.md"), merged, "{what}, undone");
            let now = report(&clones);
            let again = items(&now)
                .iter()
                .find(|it| it["id"] == item["id"])
                .unwrap_or_else(|| panic!("{what} is open again"));
            assert_eq!(again["rows"], item["rows"], "{what}");
            made.push(format!("{} {choice}", text(&item["change"])));
        }
    }
    made
}

#[test]
fn keeping_a_note_as_it_is_writes_only_the_answer() {
    let clones = lost_task("answers-keep");
    let id = only(&report(&clones))["id"].clone();
    let done = answer(&clones, &[&id], "keep");
    assert_eq!(done["label"], "Left \"Oil the hinges\" out of shed");
    assert_eq!(done["files"], json!([]));
    assert_eq!(done["answered"][0]["line"], Value::Null);
    assert_eq!(clones.read("shed.md"), without_hinges());
    assert_eq!(committed_paths(&clones), ["_conflicts/journal/mac.jsonl"]);

    let conflicts = opened(&clones);
    sync_twice(&clones);
    let list = full(&clones);
    assert_eq!(
        (&list["counts"]["open"], &list["removed"]),
        (&json!(0), &json!([]))
    );
    assert_eq!(opened(&clones), conflicts, "not lost a second time");

    undo(&clones);
    assert_eq!(only(&report(&clones))["id"], id);
}

/// The deleted task is still in `origin/master` for as long as the push fails,
/// and the guard for lost tasks compares with that.
#[test]
fn a_confirmed_deletion_is_not_reported_as_a_loss() {
    let clones = Clones::new("answers-delete");
    let base = format!("# Garden\n\n{BEDS}");
    clones.share(&[("today.md", "[[garden#^water-beds]]\n")]);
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
    let id = only(&report(&clones))["id"].clone();
    let (code, _) =
        refused(&clones, &["resolve", "-i", text(&id), "-c", "delete"], 2);
    assert_eq!(code, "revision_required");
    let done = answer(&clones, &[&id], "delete");
    assert_eq!(done["label"], "Deleted \"Water the beds\" from garden");
    assert_eq!(clones.read("garden.md"), "# Garden\n");

    let url = git_text(&clones, &["remote", "get-url", "origin"]);
    git_in(&clones.vault, ["remote", "set-url", "origin", "/nowhere"]);
    let conflicts = opened(&clones);
    for _ in 0..2 {
        let output = clones.command("mac", "").output().unwrap();
        assert!(!output.status.success(), "{output:?}");
        make_pending_task_losses_old(&clones.temp);
    }
    git_in(&clones.vault, ["remote", "set-url", "origin", url.trim()]);
    clones.sync();
    assert_eq!(report(&clones)["counts"]["open"], 0);
    assert_eq!(opened(&clones), conflicts);

    undo(&clones);
    assert!(clones.read("garden.md").contains("Before eight"));
    sync_twice(&clones);
    assert_eq!(only(&report(&clones))["id"], id);
    assert_eq!(opened(&clones), conflicts);
}

#[test]
fn an_edit_is_made_to_the_note_as_it_is_now() {
    let (clones, remote) = competing_edit("answers-edit");
    let later = remote
        .replace("# Garden\n", "# Garden\n\nMind the frost.\n")
        .replace(
            "\t- With the can\n",
            "\t- With the can\n\t- Not the roses\n",
        );
    write_file(&clones.vault.join("garden.md"), &later);
    let list = report(&clones);
    let id = only(&list)["id"].clone();

    let preview = run(
        &clones,
        &[
            "resolve",
            "-i",
            text(&id),
            "-c",
            "restore",
            "-d",
            "-f",
            "json",
        ],
    );
    assert_success(&preview);
    let preview = read_json(&preview);
    assert_eq!(clones.read("garden.md"), later, "a preview writes nothing");
    assert_eq!(preview["revision"], list["revision"]);
    assert_eq!(preview["receipt"], Value::Null);
    let marked = |outcome: &Value| {
        outcome["files"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["mark"] != " ")
            .map(|row| format!("{}{}", text(&row["mark"]), text(&row["text"])))
            .collect::<Vec<_>>()
    };
    assert_eq!(marked(&preview), ["-\t- After dark", "+\t- Before eight"]);

    let done = answer(&clones, &[&id], "restore");
    assert_eq!(done["files"], preview["files"], "as it was previewed");
    assert_eq!(done["answered"][0]["line"], 7);
    let wanted = later.replace("After dark", "Before eight");
    assert_eq!(clones.read("garden.md"), wanted);

    // Undo leaves alone what was written elsewhere in the meantime.
    write_file(
        &clones.vault.join("garden.md"),
        &format!("{wanted}\n- [ ] #task Rake the leaves ^rake\n"),
    );
    clones.sync();
    undo(&clones);
    assert_eq!(
        clones.read("garden.md"),
        format!("{later}\n- [ ] #task Rake the leaves ^rake\n")
    );
    assert_eq!(only(&report(&clones))["id"], id);
}

#[test]
fn a_later_edit_of_the_same_words_is_never_overwritten() {
    let clones = Clones::new("answers-overlap");
    let garden = |what: &str| {
        format!("# Garden\n\n- [ ] #task Water the {what} ^water\n\t- Early\n")
    };
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[(
            "garden.md",
            &garden("beds"),
            &garden("pots"),
            &garden("trays"),
        )],
    );
    clones.sync();
    let id = only(&report(&clones))["id"].clone();
    let note = clones.vault.join("garden.md");

    write_file(&note, &garden("lawn"));
    let list = report(&clones);
    assert_eq!(keys(only(&list)), ["keep"]);
    let reason = text(&only(&list)["reason"]);
    assert!(reason.contains("have been edited since"), "{reason}");
    let revision = text(&list["revision"]);
    let request = ["resolve", "-i", text(&id), "-c", "restore", "-R", revision];
    let (code, message) = refused(&clones, &request, 2);
    assert_eq!(code, "choice_unavailable");
    assert!(message.contains(reason), "{message}");

    write_file(&note, &garden("trays"));
    let done = answer(&clones, &[&id], "restore");
    assert_eq!(clones.read("garden.md"), garden("pots"));
    write_file(&note, &garden("lawn"));
    let receipt = text(&done["receipt"]);
    let (code, _) = refused(&clones, &["undo", "-r", receipt], 3);
    assert_eq!(code, "overlapping_edit");
}

/// Without an ID a reworded line is a line Bob does not know.
#[test]
fn a_reworded_line_is_not_guessed() {
    let (clones, remote) = competing_edit("answers-reworded");
    write_file(
        &clones.vault.join("garden.md"),
        &remote.replace("After dark", "After dark, slowly"),
    );
    let list = report(&clones);
    assert_eq!(keys(only(&list)), ["keep"]);
    assert_eq!(only(&list)["reason"], "It is no longer in garden.");
}

#[test]
fn a_move_is_made_without_touching_the_rest() {
    let clones = Clones::new("answers-move");
    let (trays, water, rake) = (
        "- [ ] #task Order seed trays ^trays\n",
        "- [*] #task Water the beds ^water\n",
        "- [ ] #task Rake leaves ^rake\n",
    );
    let note = |spring: &str, summer: &str, autumn: &str| {
        format!("## Spring\n\n{spring}\n## Summer\n\n{water}{summer}\n## Autumn\n\n{rake}{autumn}")
    };
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[(
            "garden.md",
            &note(trays, "", ""),
            &note("", trays, ""),
            &note("", "", trays),
        )],
    );
    clones.sync();
    let noted = clones
        .read("garden.md")
        .replace("^trays\n", "^trays\n\t- Two sizes\n");
    write_file(&clones.vault.join("garden.md"), &noted);
    let list = report(&clones);
    let item = only(&list);
    assert_eq!(item["choices"][0]["label"], "Move it to Summer");
    let done = answer(&clones, &[&item["id"]], "restore");
    let now = clones.read("garden.md");
    assert!(
        now.contains(&format!("{water}{}\t- Two sizes\n", trays)),
        "{now}"
    );
    assert_eq!(now.matches("^trays").count(), 1, "{now}");
    let line = done["answered"][0]["line"].as_u64().unwrap() as usize;
    assert_eq!(now.lines().nth(line - 1), Some(trays.trim_end()));
    undo(&clones);
    assert_eq!(clones.read("garden.md"), noted);
}

#[test]
fn whole_files_are_replaced_and_deleted_exactly_or_not_at_all() {
    let clones = Clones::new("answers-files");
    let photo = clones.vault.join("photo.png");
    let (first, ours, theirs) =
        (b"\x89PNG\0\xff1", b"\x89PNG\0\xff2", b"\x89PNG\0\xff3");
    fs::write(&photo, first).unwrap();
    clones.share(&[("plan.canvas", "{}\n")]);
    fs::write(&photo, ours).unwrap();
    write_file(&clones.vault.join("plan.canvas"), "{\"nodes\":[]}\n");
    fs::write(clones.peer.join("photo.png"), theirs).unwrap();
    fs::remove_file(clones.peer.join("plan.canvas")).unwrap();
    clones.push_from_peer("vault(apollo): 2 files");
    clones.sync();

    let list = report(&clones);
    let find = |path: &str| {
        items(&list)
            .iter()
            .find(|item| item["path"] == path)
            .unwrap_or_else(|| panic!("{path} in {list:#}"))
    };
    let (picture, canvas) = (find("photo.png"), find("plan.canvas"));
    assert_eq!(keys(picture), ["restore", "keep"]);
    assert_eq!(keys(canvas), ["delete", "keep"]);
    assert_eq!(fs::read(&photo).unwrap(), theirs);

    let done = answer(&clones, &[&picture["id"]], "restore");
    assert_eq!(done["files"][0]["rows"], json!([]), "not text");
    assert_eq!(fs::read(&photo).unwrap(), ours);
    let done = answer(&clones, &[&canvas["id"]], "delete");
    assert_eq!(done["files"][0]["action"], "delete");
    assert!(!clones.vault.join("plan.canvas").exists());
    clones.sync();
    assert_eq!(report(&clones)["counts"]["open"], 0);

    // One answer at a time, the last one first.
    undo(&clones);
    assert_eq!(clones.read("plan.canvas"), "{\"nodes\":[]}\n");
    assert_eq!(fs::read(&photo).unwrap(), ours);
    undo(&clones);
    assert_eq!(fs::read(&photo).unwrap(), theirs);

    // Never over a file that has changed since.
    fs::write(&photo, b"\x89PNG\0\xff4").unwrap();
    write_file(&clones.vault.join("plan.canvas"), "{\"edges\":[]}\n");
    let list = report(&clones);
    assert_eq!(list["counts"]["files"], 2);
    for item in items(&list) {
        assert_eq!(keys(item), ["keep"]);
        let reason = text(&item["reason"]);
        assert!(reason.contains("has changed since"), "{reason}");
    }
}

#[test]
fn text_a_person_chose_over_a_note_is_not_quarantined_again() {
    let clones = Clones::new("answers-clobber");
    let (recovery, sase) = seed_clobber_vault(&clones.vault);
    let work = clobber_worktree(&sase);
    let note = "sase_agent_recovery.md";
    write_file(&clones.vault.join(note), &work);
    clones.sync();
    let list = report(&clones);
    assert_eq!(only(&list)["default"], "keep");
    answer(&clones, &[&only(&list)["id"]], "restore");
    assert_eq!(clones.read(note), work);
    let copies = quarantined_conflict_files(&clones.vault);
    clones.sync();
    assert_eq!(clones.read(note), work);
    assert_eq!(quarantined_conflict_files(&clones.vault), copies);
    undo(&clones);
    assert_eq!(clones.read(note), recovery);
}

/// Committing the note with the answer would hide the clobber from sync.
#[test]
fn a_note_that_was_just_overwritten_is_not_committed() {
    let clones = Clones::new("answers-overwritten");
    let (recovery, sase) = seed_clobber_vault(&clones.vault);
    let path = "sase_agent_recovery.md";
    let with_task = format!("{recovery}- [ ] #task Gone ^gone\n");
    clones.share(&[
        ("today.md", "[[sase_agent_recovery#^gone]]\n"),
        (path, &with_task),
    ]);
    write_file(&clones.vault.join(path), &recovery);
    sync_twice(&clones);
    let id = only(&report(&clones))["id"].clone();

    write_file(&clones.vault.join(path), &clobber_worktree(&sase));
    let list = report(&clones);
    let revision = text(&list["revision"]);
    let request = ["resolve", "-i", text(&id), "-c", "restore", "-R", revision];
    let (code, message) = refused(&clones, &request, 1);
    assert_eq!(code, "clobbered_note");
    assert!(message.contains("the text of sase.md"), "{message}");

    // Sync brings the note back, and then the task fits in again.
    clones.sync();
    assert_eq!(clones.read(path), recovery);
    let list = report(&clones);
    let lost = items(&list).iter().find(|item| item["id"] == id);
    answer(&clones, &[&lost.expect("still lost")["id"]], "restore");
    assert_eq!(clones.read(path), with_task);
}

/// Two lost tasks in two notes, and an edit nobody can restore unseen.
fn batch(name: &str) -> Clones {
    let clones = Clones::new(name);
    let garden = format!("# Garden\n\n{BEDS}");
    let yard = "# Yard\n\n- [ ] #task Sweep the path ^sweep-path\n- [ ] #task Fix the gate ^fix-gate\n";
    clones.share(&[
        ("shed.md", SHED),
        ("yard.md", yard),
        ("today.md", "[[shed#^oil-hinges]] [[yard#^sweep-path]]\n"),
    ]);
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[(
            "garden.md",
            &garden,
            &garden.replace("Early", "Before eight"),
            &garden.replace("Early", "After dark"),
        )],
    );
    clones.sync();
    write_file(
        &clones.vault.join("shed.md"),
        "# Shed\n\n## Ready\n\n- [ ] #task Sweep the floor ^sweep-floor\n",
    );
    write_file(
        &clones.vault.join("yard.md"),
        "# Yard\n\n- [ ] #task Fix the gate ^fix-gate\n",
    );
    sync_twice(&clones);
    assert_eq!(report(&clones)["counts"]["open"], 3);
    clones
}

#[test]
fn everything_safe_goes_back_in_one_commit_and_out_with_one_undo() {
    let clones = batch("answers-batch");
    let before = notes(&clones);
    let (code, _) = refused(&clones, &["resolve", "-A"], 2);
    assert_eq!(code, "revision_required");

    // A person previews it first, and repeats the revision.
    let preview = run(&clones, &["resolve", "-A", "-d"]);
    assert_success(&preview);
    let preview = stdout(&preview);
    assert!(preview.contains("Preview · Restored 2 tasks"), "{preview}");
    assert!(preview.contains("1 conflict left to answer"), "{preview}");
    let (_, revision) = preview.split_once("-R ").expect("a revision");
    assert_eq!(notes(&clones), before);

    // Anything that changes on the list in between stops all of it.
    let yard = clones.read("yard.md");
    let edited = format!("{yard}- A note\n");
    write_file(&clones.vault.join("yard.md"), &edited);
    let request = ["resolve", "-A", "-R", revision.trim()];
    let (code, _) = refused(&clones, &request, 3);
    assert_eq!(code, "stale_note");
    write_file(&clones.vault.join("yard.md"), &yard);

    let commit = head(&clones);
    let output = run(&clones, &[&request[..], &JSON].concat());
    assert_success(&output);
    let done = read_json(&output);
    assert_eq!(done["answered"].as_array().unwrap().len(), 2);
    assert_eq!(done["remaining"], 1);
    assert_eq!(git_text(&clones, &["rev-parse", "HEAD^"]), commit);
    assert_eq!(clones.read("shed.md"), SHED);
    assert!(clones.read("yard.md").contains("^sweep-path\n- [ ]"));
    let list = report(&clones);
    assert_eq!(only(&list)["kind"], "edit");
    assert_eq!(list["undo"]["ids"].as_array().unwrap().len(), 2);
    let (code, _) = refused(
        &clones,
        &["resolve", "-A", "-R", text(&list["revision"])],
        2,
    );
    assert_eq!(code, "nothing_safe");

    undo(&clones);
    assert_eq!(report(&clones)["counts"]["open"], 3);
    let notes_now = notes(&clones);
    for (path, bytes) in &before {
        if !path.ends_with("_conflicts/journal/mac.jsonl") {
            assert_eq!(notes_now.get(path), Some(bytes), "{path:?}");
        }
    }
}

#[test]
fn one_edit_in_the_way_keeps_a_whole_batch_from_being_undone() {
    let clones = batch("answers-batch-undo");
    let list = report(&clones);
    let lost = items(&list)
        .iter()
        .filter(|item| item["kind"] == "task")
        .map(|item| &item["id"])
        .collect::<Vec<_>>();
    let done = answer(&clones, &lost, "restore");
    write_file(
        &clones.vault.join("shed.md"),
        &SHED.replace("Oil the hinges", "Oil all the hinges"),
    );
    let (code, message) =
        refused(&clones, &["undo", "-r", text(&done["receipt"])], 3);
    assert_eq!(code, "overlapping_edit");
    assert!(message.contains("shed"), "{message}");
}

#[test]
fn only_the_last_answer_can_be_undone() {
    let clones = batch("answers-receipts");
    let (code, _) = refused(&clones, &["undo", "-r", "r-000000000000"], 2);
    assert_eq!(code, "unknown_receipt");
    let nothing = run(&clones, &["undo"]);
    assert_eq!(nothing.status.code(), Some(2));
    assert!(stderr(&nothing).contains("no answer was given"));
    let (code, _) = refused(&clones, &["undo"], 2);
    assert_eq!(code, "receipt_required");

    let list = report(&clones);
    let ids = items(&list).iter().map(|item| &item["id"]);
    let ids = ids.collect::<Vec<_>>();
    let first = answer(&clones, &ids[..1], "keep");
    let second = answer(&clones, &ids[1..2], "keep");
    let receipt = |done: &Value| text(&done["receipt"]).to_string();
    let (code, _) = refused(&clones, &["undo", "-r", &receipt(&first)], 3);
    assert_eq!(code, "superseded_receipt");
    assert_success(&run(&clones, &["undo", "-r", &receipt(&second)]));
    let (code, _) = refused(&clones, &["undo", "-r", &receipt(&second)], 3);
    assert_eq!(code, "superseded_receipt", "it was taken back");
    assert_eq!(report(&clones)["undo"]["receipt"], first["receipt"].clone());

    // Another machine answers over it.
    let head_of = |id: &Value| {
        let events = clones.journal("mac");
        let last = events
            .iter()
            .rev()
            .find(|event| event["id"] == *id && event.get("event").is_some());
        last.expect("an event")["event"].clone()
    };
    let line = json!({
        "v": 1, "ts": "2026-12-22T10:00:00-05:00", "host": "phone",
        "kind": "answered", "event": "e-phone", "id": ids[0],
        "after": [head_of(ids[0])], "answer": "restore",
    });
    write_file(
        &clones.vault.join("_conflicts/journal/phone.jsonl"),
        &format!("{line}\n"),
    );
    assert_eq!(report(&clones)["undo"], Value::Null);
    let (code, _) = refused(&clones, &["undo", "-r", &receipt(&first)], 3);
    assert_eq!(code, "superseded_receipt");
}

#[test]
fn nothing_is_written_while_a_merge_is_unfinished() {
    let clones = lost_task("answers-merging");
    let id = only(&report(&clones))["id"].clone();
    let merging = clones.vault.join(".git/MERGE_HEAD");
    write_file(&merging, &head(&clones));
    let request = ["resolve", "-i", text(&id)];
    let output = run(&clones, &request);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(stderr(&output).contains("unfinished"), "{output:?}");
    assert_eq!(clones.read("shed.md"), without_hinges());
    fs::remove_file(&merging).unwrap();

    halt(&clones);
    let output = run(&clones, &request);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(stderr(&output).contains("halted-sync"), "{output:?}");
    assert_eq!(answers(&clones, "mac"), []);
}

#[test]
fn an_agent_can_list_but_not_answer_or_undo() {
    let clones = lost_task("answers-agent");
    let id = only(&report(&clones))["id"].clone();
    let config = clones.temp.path().join("agent.yml");
    write_file(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");
    let as_agent = |name: &str, args: &[&str]| {
        let mut command = bob_command();
        command
            .arg("conflicts")
            .args(args)
            .args(JSON)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_DIR", &clones.vault)
            .env("BOB_TEST_AGENT_NAME", name)
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                vault_sync_lock_file(&clones.temp),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&clones.temp),
            );
        command.output().unwrap()
    };
    let before = notes(&clones);
    // A name Bob cannot read is still an agent.
    for name in ["k3", "not a name!"] {
        assert_success(&as_agent(name, &["list"]));
        for args in [
            &["resolve", "-i", text(&id)][..],
            &["resolve", "-i", text(&id), "-d"],
            &["undo", "-r", "r-1"],
        ] {
            let output = as_agent(name, args);
            assert_eq!(output.status.code(), Some(2), "{output:?}");
            assert_eq!(read_json(&output)["error"]["code"], "agent_refused");
        }
    }
    assert_eq!(notes(&clones), before);
}

#[test]
fn unrelated_work_stays_dirty_and_staged() {
    let clones = lost_task("answers-dirty");
    clones.share(&[("a.md", "a\n"), ("b.md", "b\n")]);
    let id = only(&report(&clones))["id"].clone();
    write_file(&clones.vault.join("a.md"), "a, edited\n");
    write_file(&clones.vault.join("b.md"), "b, staged\n");
    write_file(&clones.vault.join("new.md"), "new\n");
    git_in(&clones.vault, ["add", "b.md"]);
    let before = status(&clones);
    // An edit in the same note is part of what undo brings back.
    let shed = without_hinges().replace("floor", "whole floor");
    write_file(&clones.vault.join("shed.md"), &shed);
    answer(&clones, &[&id], "restore");
    assert_eq!(status(&clones), before);
    assert_eq!(
        clones.read("shed.md"),
        with_paint(SHED).replace("floor", "whole floor")
    );
    undo(&clones);
    assert_eq!(status(&clones), before);
    assert_eq!(clones.read("shed.md"), shed);
}

#[test]
fn a_recently_removed_task_comes_back_and_leaves_the_alarm_alone() {
    let clones =
        removed_tasks("answers-removed", false, "# Shed\n\n## Ready\n");
    let list = full(&clones);
    let id = &list["removed"][0]["id"];
    let quiet = report(&clones);
    let revision = text(&quiet["revision"]);
    let (code, message) =
        refused(&clones, &["resolve", "-i", text(id), "-R", revision], 3);
    assert_eq!(code, "stale_note");
    assert!(message.contains("--removed"), "{message}");

    let title = text(&list["removed"][0]["title"]);
    answer(&clones, &[id], "restore");
    assert!(clones.read("shed.md").contains(title));
    let now = full(&clones);
    assert_eq!(now["counts"]["removed"], 1);
    assert_eq!(now["counts"]["open"], 0);
    undo(&clones);
    assert_eq!(clones.read("shed.md"), "# Shed\n\n## Ready\n");
    let now = full(&clones);
    assert_eq!(
        (&now["counts"]["removed"], &now["counts"]["open"]),
        (&json!(2), &json!(0))
    );
}

#[test]
fn a_disputed_change_is_settled_by_one_more_answer() {
    let (clones, _) = competing_edit("answers-disputed");
    let events = clones.journal("mac");
    for (host, choice) in [("phone", "keep"), ("athena", "restore")] {
        let line = json!({
            "v": 1, "ts": "2026-12-22T10:00:00-05:00", "host": host,
            "kind": "answered", "event": format!("e-{host}"),
            "id": events[0]["id"], "after": [events[0]["event"]],
            "answer": choice,
        });
        write_file(
            &clones
                .vault
                .join(format!("_conflicts/journal/{host}.jsonl")),
            &format!("{line}\n"),
        );
    }
    let list = report(&clones);
    answer(&clones, &[&only(&list)["id"]], "keep");
    clones.sync();
    assert_eq!(report(&clones)["counts"]["open"], 0);
}

/// Take one linked task out of `path` and let sync confirm the loss.
fn lose(name: &str, path: &str, before: &str, after: &str, id: &str) -> Clones {
    let clones = Clones::new(name);
    let stem = path.strip_suffix(".md").unwrap();
    clones.share(&[
        (path, before),
        ("linked.md", &format!("[[{stem}#^{id}]]\n")),
    ]);
    write_file(&clones.vault.join(path), after);
    sync_twice(&clones);
    clones
}

#[test]
fn a_request_for_an_agent_never_goes_back_unseen() {
    let shed = SHED.replace("hinges ^", "hinges #agent ^");
    let clones = lose(
        "answers-request",
        "shed.md",
        &shed,
        "# Shed\n\n## Ready\n",
        "oil-hinges",
    );
    let list = report(&clones);
    let item = only(&list);
    assert_eq!(
        (&item["default"], &item["bulk_safe"]),
        (&json!("keep"), &json!(false))
    );
    assert_eq!(
        item["choices"][0]["warning"],
        "Asks an agent to do it again"
    );
    let revision = text(&list["revision"]);
    let (code, _) = refused(&clones, &["resolve", "-A", "-R", revision], 2);
    assert_eq!(code, "nothing_safe");
    answer(&clones, &[&item["id"]], "restore");
    assert!(clones.read("shed.md").contains("hinges #agent ^"));
}

/// The warning on putting back what `item` set aside.
fn warning(item: &Value) -> &Value {
    let choices = item["choices"].as_array().expect("choices");
    let restore = choices.iter().find(|choice| choice["key"] == "restore");
    &restore.expect("restore")["warning"]
}

#[test]
fn a_request_that_goes_back_says_how_many_todos_it_has() {
    let lost = |name: &str, block: &str| {
        let shed = SHED.replace(
            "- [ ] #task Oil the hinges ^oil-hinges\n\t- Both doors\n",
            block,
        );
        assert_ne!(shed, SHED);
        let after = "# Shed\n\n## Ready\n";
        lose(name, "shed.md", &shed, after, "oil-hinges")
    };
    for (name, block, expected) in [
        (
            "answers-todo",
            "- [ ] #task Oil the hinges #agent ^oil-hinges\n\t- TODO: which oil\n",
            "Asks an agent to do it again, with 1 TODO",
        ),
        (
            // Only TODOs that the agent would find: not the ones of a nested
            // task that asks for nobody, and not the resolved one.
            "answers-todos",
            concat!(
                "- [ ] #task Oil the hinges #agent ^oil-hinges\n",
                "\t- [ ] TODO(bryan): pick a day\n",
                "\t- Both doors, TODO: which oil\n",
                "\t- [-] TODO: ask the neighbor\n",
                "\t- [ ] #task Buy a brush\n",
                "\t\t- TODO: how wide\n",
            ),
            "Asks an agent to do it again, with 2 TODOs",
        ),
        (
            "answers-nested-todo",
            concat!(
                "- [ ] #task Oil the hinges ^oil-hinges\n",
                "\t- TODO: mine, not the agent's\n",
                "\t- [ ] #task Buy a brush #agent\n",
                "\t\t- TODO: how wide\n",
            ),
            "Asks an agent to do it again, with 1 TODO",
        ),
    ] {
        let clones = lost(name, block);
        let list = report(&clones);
        assert_eq!(warning(only(&list)), expected, "{name}");
        // It is a warning, not another question.
        answer(&clones, &[&only(&list)["id"]], "restore");
        assert!(clones.read("shed.md").contains(block), "{name}");
    }
}

#[test]
fn a_change_that_adds_the_tag_says_how_many_todos_there_are() {
    for (name, note, expected) in [
        ("answers-tag", "Early", "Asks an agent to do it"),
        (
            "answers-tag-todo",
            "TODO: how early",
            "Asks an agent to do it, with 1 TODO",
        ),
    ] {
        let clones = Clones::new(name);
        // Both sides changed the same word, so the merge keeps the remote one.
        let garden = |what: &str| {
            format!(
                "# Garden\n\n- [ ] #task Water the {what} ^water\n\t- {note}\n"
            )
        };
        seed_vault_sync_conflict(
            &clones.vault,
            &clones.peer,
            &[(
                "garden.md",
                &garden("beds"),
                &garden("#agent"),
                &garden("trays"),
            )],
        );
        clones.sync();
        let list = report(&clones);
        assert_eq!(warning(only(&list)), expected, "{name}");
    }
}

#[test]
fn a_task_whose_id_is_taken_is_not_put_back() {
    let taken = "# Shed\n\n## Ready\n\n- [ ] #task Buy grease\n\t- [ ] #task Look for a can ^oil-hinges\n";
    let clones = lose(
        "answers-taken",
        "shed.md",
        SHED,
        "# Shed\n\n## Ready\n",
        "oil-hinges",
    );
    write_file(&clones.vault.join("shed.md"), taken);
    let list = report(&clones);
    assert_eq!(keys(only(&list)), ["keep"]);
    let reason = text(&only(&list)["reason"]);
    assert_eq!(
        reason,
        "\"Look for a can\" in shed has its ID ^oil-hinges now."
    );
}

#[test]
fn a_task_without_its_notes_gets_only_what_is_missing() {
    let clones = lost_task("answers-incomplete");
    let id = only(&report(&clones))["id"].clone();
    let bare =
        "# Yard\n\n- [*] #task Oil the hinges ^oil-hinges\n\t- With grease\n";
    write_file(&clones.vault.join("yard.md"), bare);
    let list = report(&clones);
    assert_eq!(only(&list)["label"], "Incomplete task");
    assert_eq!(only(&list)["choices"][0]["label"], "Add what is missing");
    assert_eq!(only(&list)["choices"][0]["destructive"], false);
    answer(&clones, &[&id], "restore");
    let now = clones.read("yard.md");
    assert!(
        now.starts_with("# Yard\n\n- [*] #task Oil the hinges ^oil-hinges\n")
    );
    assert_eq!(now.matches("- Both doors").count(), 1, "{now}");
    assert_eq!(now.matches("- With grease").count(), 1, "{now}");
    assert_eq!(clones.read("shed.md"), without_hinges());
    assert_eq!(report(&clones)["counts"]["open"], 0);
    undo(&clones);
    assert_eq!(clones.read("yard.md"), bare);
}

/// An area as Bob groups it, with this many open tasks and one next task.
fn area(kind: &str, open: usize, rows: &str, rest: &str) -> String {
    format!(
        "---\ntype: \"[[{kind}]]\"\n---\n\n## Tasks\n[`⚪ {open} open`](#Tasks) · [`🔵 1 next/wip`](#Tasks#Next%20&%20In%20Progress) · `🔴 0 blocked` · `🟢 0 done/canceled`\n\n{rows}\n### Next & In Progress\n\n- [*] #task Buy grease ^buy-grease\n{rest}"
    )
}

const SWEEP: &str = "- [ ] #task Sweep the floor ^sweep-floor\n";
const HINGES: &str = "- [ ] #task Oil the hinges ^oil-hinges\n\t- Both doors\n";

/// An area has a place for any task. Another note has only the old one.
#[test]
fn a_task_whose_section_is_gone_goes_where_new_tasks_go() {
    let old = format!("\n## Someday\n\n{HINGES}");
    for (kind, is_home) in [("area", true), ("journal", false)] {
        let after = area(kind, 1, SWEEP, "");
        let clones = lose(
            &format!("answers-{kind}"),
            "shed.md",
            &area(kind, 1, SWEEP, &old),
            &after,
            "oil-hinges",
        );
        let list = report(&clones);
        let item = only(&list);
        let reason = text(&item["reason"]);
        assert!(reason.contains("\"Someday\" section now"), "{reason}");
        assert_eq!(item["bulk_safe"], false);
        if !is_home {
            assert_eq!(keys(item), ["keep"]);
            continue;
        }
        assert_eq!(item["default"], "restore");
        answer(&clones, &[&item["id"]], "restore");
        let now = clones.read("shed.md");
        assert_eq!(now.matches(HINGES).count(), 1, "{now}");
        assert!(now.contains("⚪ 2 open"), "{now}");
        assert!(
            now.find(HINGES) < now.find("### Next"),
            "with the other open tasks: {now}"
        );
        undo(&clones);
        assert_eq!(clones.read("shed.md"), after);
    }
}

/// Bob writes a lane only while there is a task for it.
#[test]
fn the_last_task_of_a_lane_brings_the_lane_back() {
    let before = area("area", 1, SWEEP, "");
    let after = format!("---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n{SWEEP}");
    let clones = lose("answers-lane", "shed.md", &before, &after, "buy-grease");
    let list = report(&clones);
    let item = only(&list);
    assert_eq!(
        (&item["bulk_safe"], &item["reason"]),
        (&json!(true), &Value::Null)
    );
    answer(&clones, &[&item["id"]], "restore");
    assert_eq!(clones.read("shed.md"), before);
    undo(&clones);
    assert_eq!(clones.read("shed.md"), after);
}

#[test]
fn a_lost_google_event_is_left_to_the_calendar() {
    let day = "# Tuesday\n\n## Events\n\n- [ ] #task **0900-0930** Haircut ^gcal-1\n- [ ] #task **1000-1030** Dentist ^gcal-2\n";
    let after = day.replace("- [ ] #task **0900-0930** Haircut ^gcal-1\n", "");
    let clones =
        lose("answers-event", "2026/20261222.md", day, &after, "gcal-1");
    let list = report(&clones);
    let item = only(&list);
    assert_eq!(keys(item), ["keep"]);
    let reason = text(&item["reason"]);
    assert!(
        reason.ends_with("bob gcal sync -F -d -D 2026-12-22"),
        "{reason}"
    );
}

#[test]
fn a_task_lost_by_a_whole_note_fallback_goes_back_too() {
    let clones = Clones::new("answers-fallback");
    let (base, local, remote) = refused_note();
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", &base, &local, &remote)],
    );
    clones.sync();
    let list = report(&clones);
    let item = items(&list)
        .iter()
        .find(|item| item["title"] == "Order seed trays")
        .expect("lost");
    answer(&clones, &[&item["id"]], "restore");
    let now = clones.read("garden.md");
    // It had no neighbor, so it goes to the top of its section.
    let trays =
        "- [ ] #task Order seed trays ^order-seed-trays\n\t- Two sizes\n";
    assert_eq!(
        now,
        remote.replace("## Later\n\n", &format!("## Later\n\n{trays}"))
    );
    undo(&clones);
    assert_eq!(clones.read("garden.md"), remote);
}

/// The vault ignores every file its `.gitignore` does not name.
#[test]
fn an_answer_reaches_the_other_clone_from_an_ignored_journal() {
    let clones = Clones::new("answers-ignored");
    clones.share(&[
        (".gitignore", "*\n!.gitignore\n!*/\n!*.md\n"),
        ("shed.md", SHED),
        ("today.md", "[[shed#^oil-hinges]]\n"),
    ]);
    write_file(&clones.vault.join("shed.md"), "# Shed\n\n## Ready\n");
    sync_twice(&clones);
    answer(&clones, &[&only(&report(&clones))["id"]], "restore");
    clones.sync();
    git_in(
        &clones.peer,
        ["pull", "-q", "--ff-only", "origin", "master"],
    );
    let there = run_in(&clones, &clones.peer, &["-f", "json"]);
    assert_success(&there);
    assert_eq!(read_json(&there)["counts"]["open"], 0);
    let shed = fs::read_to_string(clones.peer.join("shed.md")).unwrap();
    assert!(shed.contains("^oil-hinges"), "{shed}");
}

#[test]
fn a_selection_has_to_make_sense() {
    let clones = lost_task("answers-usage");
    let id = only(&report(&clones))["id"].clone();
    for args in [
        &["resolve"][..],
        &["resolve", "-A", "-i", text(&id)],
        &["resolve", "-A", "-c", "keep"],
    ] {
        assert_eq!(run(&clones, args).status.code(), Some(2), "{args:?}");
    }
    let (code, _) =
        refused(&clones, &["resolve", "-i", "c-000000000000", "-d"], 3);
    assert_eq!(code, "not_open");
    let (code, message) = refused(
        &clones,
        &["resolve", "-i", text(&id), "-c", "burn", "-d"],
        2,
    );
    assert_eq!(code, "choice_unavailable");
    assert!(message.contains("only restore, keep"), "{message}");
}

/// With IDs that are the same in every run.
fn with_fixed_ids(mut outcome: Value) -> Value {
    for (key, id) in [
        ("receipt", "r-7c1f04a9d2be"),
        ("revision", "5b0e7d2c9a1f4e63"),
    ] {
        if outcome[key].is_string() {
            outcome[key] = json!(id);
        }
    }
    if let Some(answered) = outcome["answered"].as_array_mut() {
        for (index, item) in answered.iter_mut().enumerate() {
            item["id"] = json!(format!("c-{:012}", index + 1));
        }
    }
    outcome
}

/// The files Obsidian and Mac Capture test against are what the commands
/// print.
#[test]
fn shared_fixtures_are_what_the_commands_print() {
    let clones = Clones::new("fixture-answers");
    let base = "# Garden\n\n## Next & In Progress\n\n- [ ] #task Order seed trays [priority:: high] ^order-seed-trays\n\t- Two sizes\n\n## Later\n";
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[(
            "garden.md",
            base,
            &base.replace("seed trays [", "ten seed trays ["),
            &base.replace("seed trays [", "peat pots ["),
        )],
    );
    clones.sync();
    let list = report(&clones);
    let id = only(&list)["id"].clone();
    let request = ["resolve", "-i", text(&id), "-c", "restore", "-f", "json"];
    let preview = run(&clones, &[&request[..], &["-d"]].concat());
    assert_success(&preview);
    check_json("answers/preview", with_fixed_ids(read_json(&preview)));
    let done = answer(&clones, &[&id], "restore");
    check_json("answers/resolved", with_fixed_ids(done));
    check_fixture("undo", &clones, &JSON);

    // The list is not the one the client shows any more.
    let revision = text(&list["revision"]);
    let stale = run(&clones, &[&request[..], &["-R", revision]].concat());
    assert_eq!(stale.status.code(), Some(3), "{stale:?}");
    check_json("answers/stale", read_json(&stale));
    check_json("answers/undone", with_fixed_ids(undo(&clones)));
}
