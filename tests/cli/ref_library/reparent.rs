//! Reference-addressed residence changes through `bob ref reparent`.

use crate::support::*;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};

const FIXED_NOW: &str = "2026-10-06 12:00:00";

fn fixture_vault(prefix: &str) -> (TempDir, PathBuf) {
    let temp = TempDir::new(prefix);
    let vault = temp.path().join("vault");
    copy_dir(&fixture("ref_tasks/vault"), &vault);
    (temp, vault)
}

fn copy_dir(source: &Path, target: &Path) {
    fs::create_dir_all(target)
        .unwrap_or_else(|error| panic!("create {}: {error}", target.display()));
    for entry in fs::read_dir(source).expect("read fixture directory") {
        let entry = entry.expect("fixture entry");
        let from = entry.path();
        let to = target.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to);
        } else {
            fs::copy(&from, &to).unwrap_or_else(|error| {
                panic!("copy {}: {error}", from.display())
            });
        }
    }
}

fn git_commit_all(vault: &Path) {
    git_in(vault, ["init", "-q"]);
    configure_test_git_identity(vault);
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", "fixture"]);
}

fn run(vault: &Path, args: &[&str]) -> Output {
    bob_command()
        .arg("ref")
        .arg("reparent")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", FIXED_NOW)
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob ref reparent")
}

fn json(vault: &Path, args: &[&str]) -> serde_json::Value {
    let mut args = args.to_vec();
    args.extend(["-f", "json"]);
    let output = run(vault, &args);
    assert_success(&output);
    assert_stdout_has_no_ansi(&output);
    serde_json::from_str(&stdout(&output)).unwrap_or_else(|error| {
        panic!("parse reparent JSON: {error}\n{}", format_output(&output))
    })
}

fn error(vault: &Path, args: &[&str]) -> serde_json::Value {
    let mut args = args.to_vec();
    args.extend(["-f", "json"]);
    let output = run(vault, &args);
    assert_ne!(
        output.status.code(),
        Some(0),
        "expected refusal:\n{}",
        format_output(&output)
    );
    assert_stdout_has_no_ansi(&output);
    serde_json::from_str(&stdout(&output)).unwrap_or_else(|parse| {
        panic!("parse refusal JSON: {parse}\n{}", format_output(&output))
    })
}

fn git_head(vault: &Path) -> String {
    stdout(&git_in(vault, ["rev-parse", "HEAD"]))
}

#[test]
fn help_documents_both_forms_and_sorted_options() {
    let temp = TempDir::new("bob-cli-ref-reparent-help");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let output = run(&vault, &["--help"]);
    assert_success(&output);
    let help = stdout(&output);
    assert!(help.contains("<REF> <PARENT>"), "{help}");
    assert!(help.contains("-P <PARENT> <REF>..."), "{help}");
    assert!(help.contains("--follow-ups"), "{help}");
    let help_options = help.split_once("Options:").expect("options section").1;
    let options = [
        "--bob-dir",
        "--dry-run",
        "--follow-ups",
        "--format",
        "--offline",
        "--parent",
        "--ref-dir",
    ];
    let positions: Vec<_> = options
        .iter()
        .map(|item| help_options.find(item).expect(item))
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "options should be alphabetical: {help}"
    );
}

#[test]
fn live_task_move_updates_reference_links_and_scoped_commit_then_is_noop() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-live");
    write_file(&vault.join("inbound.md"), "See [[sase#^ref-live-sase]]\n");
    write_file(
        &vault.join("lib/unchanged.pdf"),
        "pdf marker bytes stay unchanged",
    );
    git_commit_all(&vault);
    write_file(&vault.join("unrelated.md"), "leave me uncommitted\n");
    let pdf_before =
        fs::read(vault.join("lib/unchanged.pdf")).expect("read PDF fixture");

    let preview = json(&vault, &["live_sase", "bob", "--dry-run"]);
    assert_eq!(preview["command"], "ref reparent");
    assert_eq!(preview["schema_version"], 1);
    assert_eq!(preview["mode"], "dry_run");
    assert_eq!(preview["changed"], true);
    assert_eq!(preview["sync"]["ok"], true);
    assert_eq!(preview["applied"], false);
    assert_eq!(preview["committed"], false);
    assert_eq!(preview["references"][0]["outcome"], "moved");
    assert_eq!(preview["references"][0]["ownership"], "live_task");
    assert_eq!(
        preview["references"][0]["task"]["block_id"],
        "ref-live-sase"
    );
    assert_eq!(preview["references"][0]["note"]["parent_after"], "bob");
    assert_eq!(
        preview["references"][0]["note"]["embed_after"],
        "bob#^ref-live-sase"
    );
    assert_eq!(preview["references"][0]["undo"]["label"], "move back");
    assert!(preview["references"][0]["undo"]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .any(|arg| arg == "sase"));

    let applied = json(&vault, &["live_sase", "bob", "--offline"]);
    assert_eq!(applied["mode"], "offline");
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["committed"], true);
    assert_eq!(
        applied["commit"]["subject"],
        "bob ref reparent live_sase -> bob"
    );
    assert!(!fs::read_to_string(vault.join("sase.md"))
        .unwrap()
        .contains("^ref-live-sase"));
    let destination =
        fs::read_to_string(vault.join("bob.md")).expect("destination");
    let task = destination
        .lines()
        .find(|line| line.contains("^ref-live-sase"))
        .expect("moved task");
    assert!(
        task.contains("[fresh:: 2026-10-06]"),
        "freshness stamp missing: {task}"
    );
    assert!(fs::read_to_string(vault.join("inbound.md"))
        .unwrap()
        .contains("[[bob#^ref-live-sase]]"));
    let reference = fs::read_to_string(vault.join("ref/papers/live_sase.md"))
        .expect("reference");
    assert!(reference.contains("parent: \"[[bob]]\""), "{reference}");
    assert!(reference.contains("![[bob#^ref-live-sase]]"), "{reference}");
    assert_eq!(
        fs::read(vault.join("lib/unchanged.pdf")).unwrap(),
        pdf_before
    );

    let changed = stdout(&git_in(
        &vault,
        ["show", "--format=", "--name-only", "HEAD"],
    ));
    assert!(changed.contains("sase.md"), "{changed}");
    assert!(changed.contains("bob.md"), "{changed}");
    assert!(changed.contains("ref/papers/live_sase.md"), "{changed}");
    assert!(changed.contains("inbound.md"), "{changed}");
    assert!(
        !changed.contains("unrelated.md"),
        "unrelated file entered scoped commit: {changed}"
    );
    assert!(stdout(&git_in(&vault, ["status", "--short"]))
        .contains("?? unrelated.md"));

    let head = git_head(&vault);
    let again = json(&vault, &["live_sase", "bob", "--offline"]);
    assert_eq!(again["changed"], false);
    assert_eq!(again["applied"], false);
    assert_eq!(again["committed"], false);
    assert_eq!(
        git_head(&vault),
        head,
        "a repeat must not create another commit"
    );

    let listing = bob_command()
        .args(["ref", "list", "-f", "json", "-R", "all", "-A"])
        .env("BOB_DIR", &vault)
        .output()
        .expect("run ref list");
    assert_success(&listing);
    let list: serde_json::Value =
        serde_json::from_str(&stdout(&listing)).expect("list JSON");
    let row = list["refs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["path"] == "ref/papers/live_sase.md")
        .unwrap();
    assert!(!row["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|diagnostic| diagnostic["code"] == "parent_mismatch"));
}

#[test]
fn closed_v1_reference_updates_only_frontmatter_and_reports_scan_marker() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-v1");
    write_file(
        &vault.join("lib/papers/v1c.pdf"),
        "PDF marker bytes stay untouched",
    );
    write_file(
        &vault.join("ref/papers/legacy.md"),
        "---\ntitle: Legacy Reading\nstatus: ready\nlegacy_status: unread\n---\n# Legacy Reading\n\nKeep these notes.\n",
    );
    git_commit_all(&vault);
    let before_pdf =
        fs::read(vault.join("lib/papers/v1c.pdf")).expect("read PDF bytes");
    let output =
        json(&vault, &["-P", "bob", "v1_closed", "legacy", "--offline"]);
    let row = &output["references"][0];
    assert_eq!(row["outcome"], "frontmatter_updated");
    assert_eq!(row["ownership"], "frontmatter_owned");
    assert_eq!(row["marker"], "follows_on_scan");
    assert!(row["task"].is_null());
    assert_eq!(row["note"]["parent_after"], "bob");
    assert!(fs::read_to_string(vault.join("ref/papers/v1_closed.md"))
        .unwrap()
        .contains("parent: \"[[bob]]\""));
    let legacy = &output["references"][1];
    assert_eq!(legacy["ownership"], "frontmatter_owned");
    assert_eq!(legacy["outcome"], "frontmatter_updated");
    assert!(legacy["task"].is_null());
    let legacy_note =
        fs::read_to_string(vault.join("ref/papers/legacy.md")).unwrap();
    assert!(legacy_note.contains("parent: \"[[bob]]\""));
    assert!(legacy_note.contains("Keep these notes."));
    assert_eq!(
        fs::read(vault.join("lib/papers/v1c.pdf")).unwrap(),
        before_pdf
    );
    assert!(!output["applied_paths"]
        .as_array()
        .unwrap()
        .iter()
        .any(|path| path.as_str().unwrap().ends_with(".pdf")));
}

#[test]
fn followups_stay_by_default_and_move_only_when_requested() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-followups");
    let source_path = vault.join("sase.md");
    let source = fs::read_to_string(&source_path).expect("source");
    fs::write(
        &source_path,
        source.replace("- [ ] Do thing ", "- [ ] #task Do thing "),
    )
    .expect("make follow-up movable");
    let preview = json(&vault, &["live_sase", "bob", "--dry-run"]);
    assert!(preview["references"][0]["follow_ups"]["moved"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(preview["references"][0]["follow_ups"]["stayed"]
        .as_array()
        .unwrap()
        .iter()
        .any(|path| path.as_str().unwrap().contains("^t-follow")));
    let with_followups = json(&vault, &["live_sase", "bob", "-F", "--dry-run"]);
    assert!(with_followups["references"][0]["follow_ups"]["moved"]
        .as_array()
        .unwrap()
        .iter()
        .any(|path| path.as_str().unwrap().contains("^t-follow")));
    assert!(
        with_followups["references"][0]["task"]["block_id"] == "ref-live-sase"
    );
}

#[test]
fn same_parent_repairs_projection_without_moving_or_stamping_task() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-same-parent");
    let source_before =
        fs::read_to_string(vault.join("sase.md")).expect("source");
    let source_task = source_before
        .lines()
        .find(|line| line.contains("^ref-live-sase"))
        .unwrap()
        .to_string();
    git_commit_all(&vault);
    let applied = json(&vault, &["live_sase", "sase", "--offline"]);
    let row = &applied["references"][0];
    assert_eq!(row["outcome"], "repaired");
    assert_eq!(row["from"]["route"], "sase");
    assert_eq!(row["to"]["route"], "sase");
    assert_eq!(row["task"]["from_line"], row["task"]["to_line"]);
    assert_eq!(applied["applied"], true);
    assert_eq!(
        fs::read_to_string(vault.join("sase.md")).unwrap(),
        source_before
    );
    let reference =
        fs::read_to_string(vault.join("ref/papers/live_sase.md")).unwrap();
    assert!(reference.contains("parent: \"[[sase]]\""));
    assert!(reference.contains("![[sase#^ref-live-sase]]"));
    assert_eq!(
        source_task,
        fs::read_to_string(vault.join("sase.md"))
            .unwrap()
            .lines()
            .find(|line| line.contains("^ref-live-sase"))
            .unwrap()
    );
    let repeat = json(&vault, &["live_sase", "sase", "--offline"]);
    assert_eq!(repeat["changed"], false);
    assert_eq!(repeat["committed"], false);
    assert!(source_task.contains("^ref-live-sase"));
}

#[test]
fn batch_moves_multiple_references_from_one_staged_source() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-shared-source");
    write_file(
        &vault.join("sase.md"),
        &format!(
            "{}\n- [ ] #task #ref [[ref/papers/second]] ^ref-second\n",
            fs::read_to_string(vault.join("sase.md"))
                .expect("source")
                .trim_end()
        ),
    );
    write_file(
        &vault.join("ref/papers/second.md"),
        "---\ntitle: Second Paper\nstatus: ready\nparent: \"[[sase]]\"\n---\n# Second Paper\n\n![[sase#^ref-second]]\n",
    );
    git_commit_all(&vault);

    let output =
        json(&vault, &["-P", "bob", "live_sase", "second", "--offline"]);
    assert_eq!(output["references"].as_array().unwrap().len(), 2);
    assert!(output["references"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["outcome"] == "moved"));
    assert_eq!(output["committed"], true);
    let source =
        fs::read_to_string(vault.join("sase.md")).expect("source after move");
    assert!(!source.contains("^ref-live-sase"));
    assert!(!source.contains("^ref-second"));
    let destination =
        fs::read_to_string(vault.join("bob.md")).expect("destination");
    assert!(destination.contains("^ref-live-sase"));
    assert!(destination.contains("^ref-second"));
    assert!(fs::read_to_string(vault.join("ref/papers/second.md"))
        .unwrap()
        .contains("![[bob#^ref-second]]"));
}

#[test]
fn batch_is_all_or_nothing_and_preserves_duplicate_resolution_order() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-batch");
    let duplicate = json(
        &vault,
        &[
            "-P",
            "bob",
            "live_sase",
            "ref/papers/live_sase.md",
            "--dry-run",
        ],
    );
    assert_eq!(duplicate["references"].as_array().unwrap().len(), 1);
    assert_eq!(duplicate["references"][0]["requested"], "live_sase");

    let refused =
        error(&vault, &["-P", "bob", "live_sase", "v1_open", "--dry-run"]);
    assert_eq!(refused["error"]["code"], "open_v1_tracker");
    assert!(refused["references"].as_array().unwrap().is_empty());
    assert!(!fs::read_to_string(vault.join("sase.md"))
        .unwrap()
        .contains("parent: \"[[bob]]\""));
}

#[test]
fn conflicting_embed_and_open_v1_are_structured_refusals() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-unsafe");
    let ref_path = vault.join("ref/papers/live_sase.md");
    fs::write(
        &ref_path,
        "---\nstatus: ready\ntitle: Live Sase\n---\n# Live Sase\n\n![[sase#^different-task]]\n\nSome notes.\n",
    )
    .expect("write bad embed");
    let conflict = error(&vault, &["live_sase", "bob", "--dry-run"]);
    assert_eq!(conflict["error"]["code"], "embed_conflict");

    let open_v1 = error(&vault, &["v1_open", "bob", "--dry-run"]);
    assert_eq!(open_v1["error"]["code"], "open_v1_tracker");
}

#[test]
fn destination_and_locator_refusals_have_stable_codes() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-codes");
    assert_eq!(
        error(&vault, &["missing-ref", "bob", "--dry-run"])["error"]["code"],
        "unknown_reference"
    );
    assert_eq!(
        error(&vault, &["live_sase", "missing-parent", "--dry-run"])["error"]
            ["code"],
        "unknown_parent"
    );
    assert_eq!(
        error(
            &vault,
            &["live_sase", "ref/papers/live_sase.md", "--dry-run"]
        )["error"]["code"],
        "unknown_parent"
    );

    write_file(
        &vault.join("reading_notebook.md"),
        "---\ntype: \"[[notebook]]\"\ntitle: Reading Notebook\n---\n# Reading Notebook\n",
    );
    assert_eq!(
        error(&vault, &["live_sase", "reading_notebook", "--dry-run"])["error"]
            ["code"],
        "not_a_parent"
    );

    let mut destination =
        fs::read_to_string(vault.join("bob.md")).expect("destination");
    destination.push_str("\n- [ ] #task collision ^ref-live-sase\n");
    fs::write(vault.join("bob.md"), destination)
        .expect("write colliding destination");
    assert_eq!(
        error(&vault, &["live_sase", "bob", "--dry-run"])["error"]["code"],
        "block_id_collision"
    );
}

#[test]
fn closed_live_task_moves_without_a_freshness_stamp() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-closed-task");
    let source_path = vault.join("sase.md");
    let source = fs::read_to_string(&source_path).expect("source");
    let closed = source.replace(
        "- [*] #task #ref [[ref/papers/live_sase]] [created:: 2026-10-09] ^ref-live-sase",
        "- [x] #task #ref [[ref/papers/live_sase]] [completion:: 2026-10-01] [created:: 2026-10-01] ^ref-live-sase",
    );
    assert_ne!(closed, source, "fixture reading task should be found");
    fs::write(&source_path, closed).expect("close reading task");

    let report = json(&vault, &["live_sase", "bob", "--offline"]);
    assert_eq!(report["references"][0]["outcome"], "moved");
    assert_eq!(report["applied"], true);
    let destination =
        fs::read_to_string(vault.join("bob.md")).expect("destination");
    let line = destination
        .lines()
        .find(|line| line.contains("^ref-live-sase"))
        .expect("closed task moved");
    assert!(line.starts_with("- [x]"), "{line}");
    assert!(line.contains("[completion:: 2026-10-01]"), "{line}");
    assert!(
        !line.contains("[fresh::"),
        "closed tasks are not freshened: {line}"
    );
}

#[test]
fn syntax_errors_use_exit_two_and_json_envelope() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-syntax");
    for args in [
        vec!["only-one-positional", "-f", "json"],
        vec!["-P", "bob", "-f", "json"],
        vec!["-f", "json"],
    ] {
        let output = run(&vault, &args);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let report: serde_json::Value =
            serde_json::from_str(&stdout(&output)).expect("syntax JSON");
        assert_eq!(report["error"]["code"], "usage");
    }
}

fn seed_book_vault(prefix: &str) -> (TempDir, PathBuf) {
    let temp = TempDir::new(prefix);
    let vault = temp.path().join("vault");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_area_note(&vault.join("gtd.md"), "GTD");
    write_area_note(&vault.join("mac_inbox.md"), "Mac Inbox");
    write_highlights_pdf(
        &vault.join("lib/books/ideas.pdf"),
        "- status: wip\n- parent: obsidian\n- title: Ideas\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", FIXED_NOW)
        .output()
        .expect("scan book birth");
    assert_success(&output);
    assert!(
        vault.join("book_ideas.md").is_file(),
        "expected book project:\n{}",
        format_output(&output)
    );
    (temp, vault)
}

#[test]
fn book_reparent_moves_project_catalogs_and_keeps_ref_parent() {
    let (_temp, vault) = seed_book_vault("bob-cli-ref-reparent-book");
    git_commit_all(&vault);

    let preview = json(&vault, &["ideas", "gtd", "--dry-run"]);
    assert_eq!(preview["references"][0]["outcome"], "moved");
    assert_eq!(preview["references"][0]["ownership"], "book_project");
    assert_eq!(preview["references"][0]["from"]["route"], "obsidian");
    assert_eq!(preview["references"][0]["to"]["route"], "gtd");
    assert_eq!(preview["references"][0]["task"]["block_id"], "prj");
    assert_eq!(
        preview["references"][0]["note"]["parent_after"],
        "book_ideas"
    );
    assert_eq!(
        preview["references"][0]["note"]["embed_after"],
        "book_ideas#^prj"
    );

    let applied = json(&vault, &["ideas", "gtd", "--offline"]);
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["references"][0]["ownership"], "book_project");
    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(project.contains("parent: \"[[gtd]]\""), "{project}");
    assert!(
        project.contains("#task #prj #ref") && project.contains("^prj"),
        "{project}"
    );
    let note =
        fs::read_to_string(vault.join("ref/books/ideas.md")).expect("note");
    assert!(note.contains("parent: \"[[book_ideas]]\""), "{note}");
    assert!(note.contains("![[book_ideas#^prj]]"), "{note}");
    let old_parent =
        fs::read_to_string(vault.join("obsidian.md")).expect("old parent");
    assert!(
        !old_parent.contains("book_ideas"),
        "old catalog still lists the book:\n{old_parent}"
    );
    let new_parent =
        fs::read_to_string(vault.join("gtd.md")).expect("new parent");
    assert!(
        new_parent.contains("book_ideas"),
        "new catalog missing the book:\n{new_parent}"
    );

    let move_out = bob_command()
        .args([
            "task",
            "move",
            "book_ideas:prj",
            "obsidian",
            "-d",
            "-f",
            "json",
        ])
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", FIXED_NOW)
        .env("NO_COLOR", "1")
        .output()
        .expect("task move prj");
    assert_ne!(
        move_out.status.code(),
        Some(0),
        "bob task move should still refuse ^prj:\n{}",
        format_output(&move_out)
    );

    let again = json(&vault, &["ideas", "gtd", "--offline"]);
    assert_eq!(again["changed"], false);
    assert_eq!(again["applied"], false);
}

#[test]
fn book_reparent_same_parent_is_unchanged() {
    let (_temp, vault) = seed_book_vault("bob-cli-ref-reparent-book-same");
    let preview = json(&vault, &["ideas", "obsidian", "--dry-run"]);
    assert_eq!(preview["references"][0]["ownership"], "book_project");
    assert_eq!(preview["references"][0]["outcome"], "unchanged");
    assert_eq!(preview["changed"], false);
}

#[test]
fn book_reparent_refuses_inbox() {
    let (_temp, vault) = seed_book_vault("bob-cli-ref-reparent-book-inbox");
    write_file(&vault.join("mac_inbox.md"), "# Inbox\n");
    let report = error(&vault, &["ideas", "mac_inbox", "--dry-run"]);
    assert_eq!(report["error"]["code"], "not_a_parent");
    let message = report["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("book project") && message.contains("mac_inbox"),
        "{message}"
    );
    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(project.contains("parent: \"[[obsidian]]\""), "{project}");
}
