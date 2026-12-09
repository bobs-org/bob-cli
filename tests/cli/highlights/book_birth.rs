//! Shared book-project birth at scan and intake.

use super::ingest::{create_command, create_fixture, seed_synced_vault};
use crate::support::*;
use std::{fs, path::Path};

const PINNED_NOW: &str = "2026-12-09 09:00:00";

/// Authored chapter list on disk for `-c` tests.
fn write_chapters(
    dir: &Path,
    name: &str,
    titles: &[&str],
) -> std::path::PathBuf {
    let path = dir.join(name);
    write_file(&path, &titles.join("\n"));
    path
}

/// A `ref scan` command sharing the create harness environment so kept
/// intake and pending birth intent drain under the same identity.
fn scan_command(temp: &TempDir, vault: &Path) -> std::process::Command {
    let mut command = bob_command();
    command
        .arg("ref")
        .arg("scan")
        .arg("-b")
        .arg(vault)
        .env("BOB_DIR", vault)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env("BOB_REF_INTAKE_LOCK_WAIT_SECONDS", "0")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .env("BOB_NOW", PINNED_NOW);
    command
}

fn pending_intent_files(temp: &TempDir) -> Vec<std::path::PathBuf> {
    let root = temp
        .path()
        .join("state")
        .join("bob-cli")
        .join("ref")
        .join("book-birth");
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|ext| ext.to_str())
                == Some("json")
            {
                found.push(path);
            }
        }
    }
    found
}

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

#[test]
fn authored_create_births_typed_chain() {
    let temp = TempDir::new("bob-cli-book-birth-authored");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(
        temp.path(),
        "chapters.txt",
        &["Chapter One", "Chapter Two", "Chapter Three"],
    );

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg(&chapters)
        .output()
        .expect("create book with chapters");
    assert_success(&output);

    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(
        project.contains("#task #prj #ref [[ideas]]")
            && project.contains("^prj"),
        "{project}"
    );
    for (id, title) in [
        ("ch-01", "Chapter One"),
        ("ch-02", "Chapter Two"),
        ("ch-03", "Chapter Three"),
    ] {
        assert!(
            project.contains(&format!("{title} #task #chapter"))
                && project.contains(&format!("^{id}")),
            "missing authored chapter {title} ({id}):\n{project}"
        );
    }
    assert!(
        project.contains("DEPENDS ON"),
        "chained chapters need dependency edges:\n{project}"
    );
    let note =
        fs::read_to_string(vault.join("ref/books/ideas.md")).expect("note");
    assert!(note.contains("![[book_ideas#^prj]]"), "{note}");
    assert!(note.contains("[!chapters]"), "{note}");
    let pointer = note
        .split_whitespace()
        .find_map(|token| {
            let trimmed = token.trim_matches(|char| {
                char == '"' || char == '\'' || char == ','
            });
            trimmed
                .contains(".bob/ref-sources/books/")
                .then(|| trimmed.to_string())
        })
        .expect("source_chapters pointer");
    let stored = vault.join(&pointer);
    assert!(stored.is_file(), "missing chapter store {pointer}:\n{note}");
    let chapters_json = fs::read_to_string(&stored).expect("read store");
    for title in ["Chapter One", "Chapter Two", "Chapter Three"] {
        assert!(
            chapters_json.contains(title),
            "store must keep authored titles:\n{chapters_json}"
        );
    }
}

#[test]
fn whole_book_create_keeps_classic_task() {
    let temp = TempDir::new("bob-cli-book-birth-whole");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);

    let dry = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-W")
        .arg("-d")
        .output()
        .expect("whole-book dry run");
    assert_success(&dry);
    let preview = stdout(&dry);
    assert!(
        preview.contains(
            "book birth: whole-book classic reading task (no book project)"
        ),
        "{preview}"
    );

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-W")
        .output()
        .expect("whole-book create");
    assert_success(&output);
    assert!(
        !vault.join("book_ideas.md").exists(),
        "whole-book mode creates no book project"
    );
    let parent = fs::read_to_string(vault.join("sase.md")).expect("parent");
    assert!(parent.contains("^ref-ideas"), "{parent}");
    let note =
        fs::read_to_string(vault.join("ref/books/ideas.md")).expect("note");
    assert!(!note.contains("[!chapters]"), "{note}");
}

#[test]
fn flags_refuse_on_non_books() {
    let temp = TempDir::new("bob-cli-book-birth-nonbooks");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(temp.path(), "chapters.txt", &["Alpha"]);

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg(&chapters)
        .arg("-d")
        .output()
        .expect("non-books create with chapters");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("need a books reference, not `papers`"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn overwrite_with_flags_refuses() {
    let temp = TempDir::new("bob-cli-book-birth-overwrite");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(temp.path(), "chapters.txt", &["Alpha"]);

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg(&chapters)
        .output()
        .expect("initial book birth");
    assert_success(&output);

    let again = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-f")
        .arg("overwrite")
        .arg("-c")
        .arg(&chapters)
        .output()
        .expect("overwrite with chapters");
    assert_eq!(again.status.code(), Some(2), "{}", format_output(&again));
    assert!(
        stderr(&again).contains("cannot ride -f overwrite yet"),
        "{}",
        format_output(&again)
    );
}

#[test]
fn kept_create_retains_authored_choice() {
    let temp = TempDir::new("bob-cli-book-birth-kept");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(
        temp.path(),
        "chapters.txt",
        &["Chapter One", "Chapter Two", "Chapter Three"],
    );

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-k")
        .arg("-c")
        .arg(&chapters)
        .output()
        .expect("kept book create");
    assert_success(&output);
    assert!(
        vault.join("xlib/books/ideas.pdf").is_file(),
        "kept PDF must wait in xlib:\n{}",
        stdout(&output)
    );
    assert!(
        !vault.join("book_ideas.md").exists(),
        "kept create files no project yet"
    );
    let pending = pending_intent_files(&temp);
    assert_eq!(pending.len(), 1, "one pending birth intent: {pending:?}");

    let drain = scan_command(&temp, &vault)
        .output()
        .expect("drain kept intake");
    assert_success(&drain);
    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(
        project.contains("Chapter One #task #chapter")
            && project.contains("Chapter Three #task #chapter"),
        "drain must birth the retained authored outline:\n{project}"
    );
    assert!(
        pending_intent_files(&temp).is_empty(),
        "verified birth clears its pending intent"
    );
}

#[test]
fn reread_carries_authored_outline() {
    let temp = TempDir::new("bob-cli-book-birth-reread");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let first = write_chapters(
        temp.path(),
        "first.txt",
        &["Chapter One", "Chapter Two", "Chapter Three"],
    );
    let second = write_chapters(
        temp.path(),
        "second.txt",
        &["Chapter Four", "Chapter Five", "Chapter Six"],
    );

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg(&first)
        .output()
        .expect("initial book birth");
    assert_success(&output);

    // `-N` selects the reading family to reread.
    let again = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-f")
        .arg("-c")
        .arg(&second)
        .output()
        .expect("reread with chapters");
    assert_success(&again);
    let project = fs::read_to_string(vault.join("book_ideas__v2.md"))
        .expect("reread project");
    assert!(
        project.contains("Chapter Four #task #chapter")
            && project.contains("Chapter Six #task #chapter"),
        "reread must carry the new authored outline:\n{project}"
    );
    let original =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(
        original.contains("Chapter One #task #chapter"),
        "reread must leave the original birth alone:\n{original}"
    );
}

#[test]
fn chapters_stdin_read_once() {
    let temp = TempDir::new("bob-cli-book-birth-stdin");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);

    let mut command =
        create_command(&temp, &vault, &fixture, &fixture, &pandoc);
    command
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg("-")
        .arg("-d");
    let output = run_with_stdin(
        &mut command,
        "Chapter One\nChapter Two\nChapter Three\n",
    );
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("book birth: book_ideas.md (3 chapters)"),
        "{report}"
    );
    assert!(
        report.contains("Chapter One #task #chapter")
            && report.contains("Chapter Three #task #chapter"),
        "{report}"
    );
}

#[test]
fn chapters_and_html_stdin_refuse() {
    let temp = TempDir::new("bob-cli-book-birth-stdin-ambiguity");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (_fixture, _pandoc) = create_fixture(&temp);

    // The refusal fires before any stdin read, so no stdin pipe is
    // needed: the child never blocks on it.
    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("https://example.com/essay")
        .arg("-H")
        .arg("-")
        .arg("-t")
        .arg("books")
        .arg("-P")
        .arg("sase")
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .arg("-c")
        .arg("-")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", PINNED_NOW)
        .output()
        .expect("stdin ambiguity refusal");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("cannot read both --chapters - and --html -"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn collection_with_flags_refuses() {
    let temp = TempDir::new("bob-cli-book-birth-collection");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (_fixture, _pandoc) = create_fixture(&temp);
    let chapters = write_chapters(temp.path(), "chapters.txt", &["Alpha"]);

    let output = create_command(
        &temp,
        &vault,
        &Path::new("https://example.com/one"),
        &Path::new(""),
        &Path::new(""),
    )
    .arg("https://example.com/two")
    .arg("-c")
    .arg(&chapters)
    .arg("-d")
    .output()
    .expect("collection with chapters");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("do not apply to multi-URL collections"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn markdown_route_dry_run_previews_birth() {
    let temp = TempDir::new("bob-cli-book-birth-markdown");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let source = temp.path().join("ideas.md");
    write_file(&source, "# Ideas\n\nA book.\n");
    let chapters = write_chapters(
        temp.path(),
        "chapters.txt",
        &["Chapter One", "Chapter Two", "Chapter Three"],
    );

    let output = create_command(&temp, &vault, &source, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg(&chapters)
        .arg("-d")
        .output()
        .expect("markdown books dry run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("book birth: book_ideas.md (3 chapters)"),
        "{report}"
    );
    assert!(
        report.contains("Chapter One #task #chapter")
            && report.contains("Chapter Three #task #chapter"),
        "{report}"
    );
    assert!(
        report.contains("parent catalog: sase.md (staged)"),
        "{report}"
    );
    assert!(report.contains("writes: none"), "{report}");
}

#[test]
fn fail_open_dry_run_warns_once() {
    let temp = TempDir::new("bob-cli-book-birth-fail-open");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-d")
        .output()
        .expect("fail-open dry run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("book birth: book_ideas.md (0 chapters)"),
        "{report}"
    );
    let captured = stderr(&output);
    let warnings: Vec<&str> = captured
        .lines()
        .filter(|line| line.starts_with("warning:"))
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "exactly one recovery warning: {warnings:?}"
    );
    assert!(
        warnings[0].contains("no confident chapter source"),
        "{warnings:?}"
    );
}

#[test]
fn collision_preview_matches_write_refusal() {
    let temp = TempDir::new("bob-cli-book-birth-collision");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(temp.path(), "chapters.txt", &["Alpha"]);
    write_file(&vault.join("book_ideas.md"), "# Squatter\n");

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg(&chapters)
        .arg("-d")
        .output()
        .expect("collision dry run");
    assert_ne!(output.status.code(), Some(0), "{}", format_output(&output));
    assert!(
        stderr(&output).contains(
            "cannot create a book project at book_ideas.md: the path is already occupied"
        ),
        "{}",
        format_output(&output)
    );
}

#[test]
fn exact_output_with_flags_refuses() {
    let temp = TempDir::new("bob-cli-book-birth-output");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(temp.path(), "chapters.txt", &["Alpha"]);

    // No `-t`: clap already refuses `--ref-type` with `--output`, so the
    // default papers route reaches the book-birth output refusal.
    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-o")
        .arg(temp.path().join("exact.pdf"))
        .arg("-c")
        .arg(&chapters)
        .output()
        .expect("exact output with chapters");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("drop -o/--output or drop the book flags"),
        "{}",
        format_output(&output)
    );
}
