//! Shared book-project birth at scan and intake.

use super::ingest::{create_command, create_fixture, seed_synced_vault};
use crate::support::*;
use std::{fs, path::Path};

const PINNED_NOW: &str = "2026-12-09 09:00:00";

fn write_area(vault: &Path) {
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
}

fn scan_vault(name: &str) -> (TempDir, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    (temp, vault)
}

#[test]
fn scan_births_book_project_under_a_valid_area() {
    let (_temp, vault) = scan_vault("bob-cli-book-birth-scan");
    write_area(&vault);
    let pdf = vault.join("lib/books/ideas.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Ideas\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", PINNED_NOW)
        .output()
        .expect("scan book birth");
    assert_success(&output);

    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(
        project.contains("#task #prj #ref [[ideas]]")
            && project.contains("^prj"),
        "{project}"
    );
    let note =
        fs::read_to_string(vault.join("ref/books/ideas.md")).expect("note");
    assert!(
        note.contains("![[book_ideas#^prj]]")
            && note.contains("## Chapters")
            && note.contains("[!chapters]"),
        "{note}"
    );
    let parent = fs::read_to_string(vault.join("obsidian.md")).expect("parent");
    assert!(
        parent.contains("book_ideas") && !parent.contains("^ref-ideas"),
        "{parent}"
    );

    let before_project = fs::read(vault.join("book_ideas.md")).unwrap();
    let before_note = fs::read(vault.join("ref/books/ideas.md")).unwrap();
    let before_parent = fs::read(vault.join("obsidian.md")).unwrap();
    let again = bob_command()
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", PINNED_NOW)
        .output()
        .expect("rescan");
    assert_success(&again);
    assert_eq!(
        fs::read(vault.join("book_ideas.md")).unwrap(),
        before_project
    );
    assert_eq!(
        fs::read(vault.join("ref/books/ideas.md")).unwrap(),
        before_note
    );
    assert_eq!(fs::read(vault.join("obsidian.md")).unwrap(), before_parent);
}

#[test]
fn scan_refuses_an_invalid_book_parent_without_new_state() {
    let (_temp, vault) = scan_vault("bob-cli-book-birth-refuse-parent");
    let pdf = vault.join("lib/books/ideas.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: nowhere\n- title: Ideas\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", PINNED_NOW)
        .output()
        .expect("scan refuse parent");
    assert_ne!(output.status.code(), Some(0), "{}", format_output(&output));
    assert!(!vault.join("book_ideas.md").exists());
    assert!(!vault.join("ref/books/ideas.md").exists());
    assert!(!vault.join("mac_inbox.md").exists());
}

#[test]
fn create_ingests_book_birth_in_one_scoped_commit() {
    let temp = TempDir::new("bob-cli-book-birth-ingest");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let source = temp.path().join("ideas.md");
    write_file(&source, "# Ideas\n\nA book.\n");
    let before = stdout(&git_in(&vault, ["rev-parse", "HEAD"]));
    let before = before.trim();

    let output = create_command(&temp, &vault, &source, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .output()
        .expect("create book");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        vault.join("book_ideas.md").is_file(),
        "expected book project:\n{report}"
    );
    let note =
        fs::read_to_string(vault.join("ref/books/ideas.md")).expect("note");
    assert!(note.contains("![[book_ideas#^prj]]"), "{note}");
    let parent = fs::read_to_string(vault.join("sase.md")).expect("parent");
    assert!(parent.contains("book_ideas"), "{parent}");

    let changed = git_in(
        &vault,
        ["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"],
    );
    let files = stdout(&changed);
    assert!(
        files.contains("book_ideas.md")
            && files.contains("ref/books/ideas.md")
            && files.contains("sase.md")
            && files.contains("lib/books/ideas.pdf")
            && files.contains("chapters.json"),
        "scoped commit must include the book write set:\n{files}\n{report}"
    );
    let head = stdout(&git_in(&vault, ["rev-parse", "HEAD"]));
    assert_ne!(head.trim(), before, "ingest must create a commit");
    assert!(
        git_in(&vault, ["status", "--porcelain"]).stdout.is_empty(),
        "scoped ingest must leave a clean tree"
    );
}
