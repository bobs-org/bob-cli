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
        project.contains("Read [[ref/books/ideas|") && project.contains("^prj"),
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
fn ref_scan_restores_a_missing_or_edited_chapters_catalog() {
    let (temp, vault) = scan_vault("bob-cli-book-catalog-scan-backstop");
    write_area(&vault);
    let pdf = vault.join("lib/books/ideas.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Ideas\n",
    );
    let first = scan_command(&temp, &vault)
        .output()
        .expect("initial book scan");
    assert_success(&first);

    let note_path = vault.join("ref/books/ideas.md");
    let original = fs::read_to_string(&note_path).expect("reference note");
    let edited = original
        .replace(
            "> No confident chapter source yet.",
            "> stale hand-edited catalog",
        )
        .replace("## Highlights", "My reading notes.\n\n## Highlights");
    write_file(&note_path, &edited);

    let sync = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", PINNED_NOW)
        .output()
        .expect("catalog upkeep sync");
    assert_success(&sync);
    let synced = fs::read_to_string(&note_path).expect("synced note");
    assert!(
        synced.contains("> No confident chapter source yet.")
            && synced.contains("My reading notes."),
        "highlights sync restores the stored catalog and keeps prose:\n{synced}"
    );

    let stale_again = synced.replace(
        "> No confident chapter source yet.",
        "> stale hand-edited catalog",
    );
    write_file(&note_path, &stale_again);

    let second = scan_command(&temp, &vault)
        .output()
        .expect("catalog backstop scan");
    assert_success(&second);
    let repaired = fs::read_to_string(&note_path).expect("repaired note");
    assert!(
        repaired.contains("> No confident chapter source yet."),
        "scan restores the catalog from chapters.json:\n{repaired}"
    );
    assert!(
        !repaired.contains("stale hand-edited catalog"),
        "{repaired}"
    );
    assert!(repaired.contains("My reading notes."), "{repaired}");
}

#[test]
fn doctor_warns_when_project_chapter_tasks_are_outside_the_outline() {
    let (_temp, vault) = scan_vault("bob-cli-book-catalog-doctor");
    write_area(&vault);
    let pdf = vault.join("lib/books/ideas.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Ideas\n",
    );
    let scan = bob_command()
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", PINNED_NOW)
        .output()
        .expect("scan book birth");
    assert_success(&scan);

    let project_path = vault.join("book_ideas.md");
    let project = fs::read_to_string(&project_path).expect("book project");
    write_file(
        &project_path,
        &project.replace(
            "## Tasks\n",
            "## Tasks\n\n- [ ] Extra chapter #task #chapter ^ch-extra\n",
        ),
    );
    git_in(&vault, ["init", "-q"]);
    configure_test_git_identity(&vault);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-q", "-m", "book fixture"]);

    let doctor = bob_command()
        .arg("ref")
        .arg("doctor")
        .arg("--no-hooks")
        .env("BOB_DIR", &vault)
        .output()
        .expect("doctor book chapter chain");
    assert_success(&doctor);
    let report = stdout(&doctor);
    assert!(
        report.contains("book chapters: warn (1 damaged")
            && report.contains("unexpected chapter task ^ch-extra"),
        "doctor warns about project chapter-chain damage:\n{report}"
    );
    assert!(report.contains("result: ok"), "{report}");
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
    write_file(
        &source,
        "# Ideas\n\n## 1. Chapter One\n\n## 2. Chapter Two\n\n## 3. Chapter Three\n",
    );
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
    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(
        project.contains("Chapter One #task #chapter")
            && project.contains("Chapter Three #task #chapter"),
        "intake should use the saved Markdown outline when the PDF has no confident outline:\n{project}"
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
        project.contains("Read [[ref/books/ideas|") && project.contains("^prj"),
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
fn authored_outline_promotes_a_classic_book_on_overwrite() {
    let temp = TempDir::new("bob-cli-book-birth-overwrite");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(temp.path(), "chapters.txt", &["Alpha"]);

    let initial = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-W")
        .output()
        .expect("initial classic book create");
    assert_success(&initial);
    assert!(!vault.join("book_ideas.md").exists());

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
    assert_success(&again);
    assert!(
        stdout(&again).contains("task: promoted book_ideas.md ^prj"),
        "{}",
        format_output(&again)
    );
    let project = fs::read_to_string(vault.join("book_ideas.md"))
        .expect("promoted project");
    assert!(
        project.contains("Alpha #task #chapter") && project.contains("^prj"),
        "{project}"
    );
    let parent = fs::read_to_string(vault.join("sase.md")).expect("parent");
    assert!(!parent.contains("^ref-ideas"), "{parent}");
    let note = fs::read_to_string(vault.join("ref/books/ideas.md"))
        .expect("reference note");
    assert!(note.contains("![[book_ideas#^prj]]"), "{note}");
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
        report.contains("Chapter One") && report.contains("Chapter Three"),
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
        Path::new("https://example.com/one"),
        Path::new(""),
        Path::new(""),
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
    write_file(
        &source,
        "# Ideas\n\n## 1. Chapter One\n\n## 2. Chapter Two\n\n## 3. Chapter Three\n",
    );

    let output = create_command(&temp, &vault, &source, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-d")
        .output()
        .expect("markdown heading outline dry run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("book birth: book_ideas.md (3 chapters)"),
        "{report}"
    );
    assert!(
        report.contains("Chapter One") && report.contains("Chapter Three"),
        "{report}"
    );
    assert!(
        report.contains("parent catalog: sase.md (staged)"),
        "{report}"
    );
    assert!(report.contains("writes: none"), "{report}");
}

#[test]
fn vault_note_route_dry_run_previews_heading_birth() {
    let temp = TempDir::new("bob-cli-book-birth-vault-note");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    write_file(
        &vault.join("ideas.md"),
        "# Ideas\n\n## 1. Chapter One\n\n## 2. Chapter Two\n\n## 3. Chapter Three\n",
    );

    let output = create_command(
        &temp,
        &vault,
        Path::new("[[ideas]]"),
        &fixture,
        &pandoc,
    )
    .arg("-t")
    .arg("books")
    .arg("-N")
    .arg("ideas")
    .arg("-d")
    .output()
    .expect("vault-note heading outline dry run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("book birth: book_ideas.md (3 chapters)"),
        "{report}"
    );
    assert!(
        report.contains("Chapter One") && report.contains("Chapter Three"),
        "{report}"
    );
    assert!(report.contains("writes: none"), "{report}");
    assert!(!vault.join("book_ideas.md").exists());
}

#[test]
fn markdown_heading_outline_promotes_classic_book_on_overwrite() {
    let temp = TempDir::new("bob-cli-book-birth-overwrite-markdown");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let source = temp.path().join("ideas.md");
    write_file(&source, "# Ideas\n\nA book.\n");

    let initial = create_command(&temp, &vault, &source, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-W")
        .output()
        .expect("initial classic Markdown book create");
    assert_success(&initial);
    assert!(!vault.join("book_ideas.md").exists());

    write_file(&temp.path().join("extra.md"), "# Extra\n");
    write_file(
        &source,
        "# Ideas\n\nSee [extra](extra.md).\n\n## 1. Chapter One\n\n## 2. Chapter Two\n\n## 3. Chapter Three\n",
    );
    let dry = create_command(&temp, &vault, &source, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-f")
        .arg("overwrite")
        .arg("-d")
        .arg("-j")
        .output()
        .expect("Markdown book overwrite dry run");
    assert_success(&dry);
    let preview_json: serde_json::Value =
        serde_json::from_slice(&dry.stdout).expect("markdown overwrite JSON");
    assert_eq!(preview_json["writes"], "none");
    let previewed: Vec<String> = preview_json["book_overwrite"]["chapters"]
        .as_array()
        .expect("outline entries")
        .iter()
        .filter(|entry| entry["role"] == "chapter")
        .filter_map(|entry| entry["block_id"].as_str().map(str::to_string))
        .collect();
    assert_eq!(previewed.len(), 3, "{preview_json}");
    assert!(!vault.join("book_ideas.md").exists());

    let overwrite = create_command(&temp, &vault, &source, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-f")
        .arg("overwrite")
        .output()
        .expect("Markdown book overwrite");
    assert_success(&overwrite);
    let project = fs::read_to_string(vault.join("book_ideas.md"))
        .expect("promoted project");
    assert!(
        project.contains("Chapter One #task #chapter")
            && project.contains("Chapter Three #task #chapter"),
        "{project}"
    );
    let executed: Vec<String> = project
        .lines()
        .filter(|line| line.contains("#task #chapter"))
        .filter_map(|line| {
            line.rsplit_once('^').map(|(_, id)| id.trim().to_string())
        })
        .collect();
    assert_eq!(
        executed, previewed,
        "previewed Markdown chapter identities match the executed project"
    );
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

fn reconcile_dry_run_json(
    vault: &Path,
    daily: &Path,
    temp: &TempDir,
) -> serde_json::Value {
    let output = bob_command()
        .args(["task", "reconcile", "--dry-run", "--format", "json"])
        .arg("--bob-dir")
        .arg(vault)
        .env("BOB_DIR", vault)
        .env("BOB_DAY_FILE", daily)
        .env("BOB_NOW", PINNED_NOW)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .output()
        .expect("reconcile dry-run");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("reconcile JSON")
}

fn assert_born_settled(vault: &Path, daily: &Path, temp: &TempDir) {
    let json = reconcile_dry_run_json(vault, daily, temp);
    for key in [
        "grouped_task_sections",
        "dependency_projection_updates",
        "blocks_line_updates",
        "prj_is_blocked_tags_added",
        "prj_is_blocked_tags_stripped",
        "marked_blocked",
        "unblocked",
        "minted_dependent_block_ids",
    ] {
        assert_eq!(
            json.get(key).and_then(|v| v.as_array()).map(|a| a.len()),
            Some(0),
            "{key} must be empty after a settled birth:\n{}",
            serde_json::to_string_pretty(&json).unwrap_or_default()
        );
    }
    let sync = bob_command()
        .args(["projects", "sync", "--dry-run"])
        .arg("--bob-dir")
        .arg(vault)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", PINNED_NOW)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .output()
        .expect("projects sync dry-run");
    assert_success(&sync);
    assert!(
        stdout(&sync).contains("projects catalogs are current"),
        "projects sync must be clean after a settled birth:\n{}",
        format_output(&sync)
    );
}

fn assert_catalog_links_resolve(vault: &Path, stem: &str) {
    let note = fs::read_to_string(vault.join(format!("ref/books/{stem}.md")))
        .expect("reference note");
    assert!(
        !note.contains("[[#^ch-"),
        "catalog must not dangle at the reference note:\n{note}"
    );
    let project_stem = format!("book_{stem}");
    let project = fs::read_to_string(vault.join(format!("{project_stem}.md")))
        .expect("book project");
    let mut links = 0;
    for line in note.lines() {
        let mut rest = line;
        while let Some(start) = rest.find("[[") {
            rest = &rest[start + 2..];
            if let Some(end) = rest.find("]]") {
                let target = &rest[..end];
                let link = target.split('|').next().unwrap_or(target);
                if let Some((note_part, block_part)) = link.split_once('#')
                    && note_part == project_stem
                    && block_part.starts_with("^ch-")
                {
                    links += 1;
                    let block = block_part.trim_start_matches('^');
                    assert!(
                        project.contains(&format!("^{block}")),
                        "catalog link {target} has no block in {project_stem}.md:\n{project}"
                    );
                }
                rest = &rest[end + 2..];
            } else {
                break;
            }
        }
    }
    assert!(links > 0, "expected book catalog links in note:\n{note}");
}

#[test]
fn born_settled_area_parent_is_reconcile_clean() {
    let temp = TempDir::new("bob-cli-book-birth-settled-area");
    let (vault, _peer) = seed_synced_vault(&temp);
    write_blocked_tasks_settings(&vault);
    let daily = vault.join("2026/20261209.md");
    write_file(&daily, "## Pomodoros\n\n- [ ] Current (0900-0930)\n");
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
        .arg("probe")
        .arg("-c")
        .arg(&chapters)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_NOW", PINNED_NOW)
        .output()
        .expect("area-parent birth");
    assert_success(&output);

    assert_catalog_links_resolve(&vault, "probe");
    assert_born_settled(&vault, &daily, &temp);
}

#[test]
fn born_settled_blocked_project_parent_is_reconcile_clean() {
    let temp = TempDir::new("bob-cli-book-birth-settled-blocked");
    let (vault, _peer) = seed_synced_vault(&temp);
    write_blocked_tasks_settings(&vault);
    let daily = vault.join("2026/20261209.md");
    write_file(&daily, "## Pomodoros\n\n- [ ] Current (0900-0930)\n");
    write_file(
        &vault.join("blocked.md"),
        "---\nparent: \"[[sase]]\"\ntemplate: \"[[new_project]]\"\ntype: \"[[project]]\"\nstatus: wip\ntask_type: READ\ncreated: 2026-12-09T09:00:00-0500\n---\n\n- [?] #task #prj Blocked parent [type:: READ] [scheduled:: 2026-12-20] #hide #prj_is_blocked ^prj\n- [ ] #task Resident work [type:: READ] ^resident\n",
    );
    let settle = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DIR", &vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_NOW", PINNED_NOW)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .output()
        .expect("settle blocked parent");
    assert_success(&settle);
    let sync = bob_command()
        .args(["projects", "sync"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", PINNED_NOW)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .output()
        .expect("sync blocked parent");
    assert_success(&sync);

    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(
        temp.path(),
        "chapters.txt",
        &["Chapter One", "Chapter Two", "Chapter Three"],
    );
    let mut command = bob_command();
    command
        .arg("ref")
        .arg("create")
        .arg(&fixture)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("probe")
        .arg("-P")
        .arg("blocked")
        .arg("-b")
        .arg(&vault)
        .arg("-c")
        .arg(&chapters)
        .env("BOB_DIR", &vault)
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
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("BOB_TEST_RENDERED_PDF", &fixture)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_NOW", PINNED_NOW);
    let output = command.output().expect("blocked-parent birth");
    assert_success(&output);

    assert_catalog_links_resolve(&vault, "probe");
    assert_born_settled(&vault, &daily, &temp);
}

#[test]
fn honor_two_unnumbered_chapters_birth_two_chained_chapters() {
    let temp = TempDir::new("bob-cli-book-birth-honor-two");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(
        temp.path(),
        "chapters.txt",
        &["Introduction", "The Problem"],
    );

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg(&chapters)
        .output()
        .expect("honor two unnumbered chapters");
    assert_success(&output);
    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(
        project.contains("Introduction #task #chapter")
            && project.contains("The Problem #task #chapter"),
        "honor must birth two unnumbered chapters:\n{project}"
    );
    assert!(
        project.contains("DEPENDS ON"),
        "two chapters must chain:\n{project}"
    );
}

#[test]
fn parts_only_authored_outline_refuses_without_side_effects() {
    let temp = TempDir::new("bob-cli-book-birth-parts-only");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters =
        write_chapters(temp.path(), "chapters.txt", &["# Part I", "# Part II"]);

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg(&chapters)
        .output()
        .expect("parts-only refusal");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains('0'),
        "refusal must name the 0-chapter count:\n{}",
        format_output(&output)
    );
    assert!(
        !vault.join("book_ideas.md").exists(),
        "refused birth must not write a project"
    );
    assert!(
        pending_intent_files(&temp).is_empty(),
        "refused birth must not queue pending intent"
    );
    assert!(
        !vault.join(".bob/ref-sources/books").exists(),
        "refused birth must not write the chapter store"
    );
}

#[test]
fn whole_book_kept_scan_drains_classic_and_clears_pending() {
    let temp = TempDir::new("bob-cli-book-birth-whole-kept");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);

    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-W")
        .arg("-k")
        .output()
        .expect("kept whole-book create");
    assert_success(&output);
    assert!(
        vault.join("xlib/books/ideas.pdf").is_file(),
        "kept PDF must wait in xlib:\n{}",
        stdout(&output)
    );
    assert_eq!(
        pending_intent_files(&temp).len(),
        1,
        "whole-book choice must queue pending intent"
    );

    let drain = scan_command(&temp, &vault)
        .output()
        .expect("drain kept whole-book");
    assert_success(&drain);
    let parent = fs::read_to_string(vault.join("sase.md")).expect("parent");
    assert!(parent.contains("^ref-ideas"), "{parent}");
    assert!(
        !vault.join("book_ideas.md").exists(),
        "whole-book drain creates no book project"
    );
    assert!(
        pending_intent_files(&temp).is_empty(),
        "verified classic birth clears its pending intent"
    );
}

/// Seed a classic `-W` book, relate its reading task from its own parent
/// and from a note that sorts before the parent, and settle that state.
fn seed_related_classic_book(
    temp: &TempDir,
    vault: &Path,
    daily: &Path,
    fixture: &Path,
    pandoc: &Path,
) {
    let initial = create_command(temp, vault, fixture, fixture, pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-W")
        .env("BOB_DAY_FILE", daily)
        .env("BOB_NOW", PINNED_NOW)
        .output()
        .expect("initial classic book create");
    assert_success(&initial);
    let parent_path = vault.join("sase.md");
    let parent = fs::read_to_string(&parent_path).expect("classic parent");
    let reading = parent
        .lines()
        .find(|line| line.contains("^ref-ideas"))
        .unwrap_or_else(|| panic!("no classic reading task:\n{parent}"))
        .to_string();
    write_file(
        &parent_path,
        &format!(
            "---\ntype: \"[[area]]\"\n---\n\n# Sase\n\n## Tasks\n\n{reading}\n- [ ] #task Find a book ^find-book\n\t- 🪢 **LINKS:** implemented by [[#^ref-ideas]]\n"
        ),
    );
    write_file(
        &vault.join("alpha.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Alpha\n\n## Tasks\n\n- [ ] #task Ask about the book ^ask-book\n\t- 🪢 **LINKS:** implemented by [[sase#^ref-ideas]]\n",
    );
    let settle = bob_command()
        .args(["task", "reconcile"])
        .arg("--bob-dir")
        .arg(vault)
        .env("BOB_DIR", vault)
        .env("BOB_DAY_FILE", daily)
        .env("BOB_NOW", PINNED_NOW)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .output()
        .expect("settle classic relations");
    assert_success(&settle);
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", "relate classic book"]);
    git_in(vault, ["push", "-q", "origin", "master"]);
    let settled = fs::read_to_string(&parent_path).expect("settled parent");
    assert!(
        settled.contains("[[#^find-book]] (implemented by)")
            && settled.contains("[[alpha#^ask-book]] (implemented by)"),
        "classic reading task must carry both LINKED FROM entries:\n{settled}"
    );
}

#[test]
fn classic_promotion_is_reconcile_clean_and_reads_as_a_book() {
    let temp = TempDir::new("bob-cli-book-promotion-settled");
    let (vault, _peer) = seed_synced_vault(&temp);
    write_blocked_tasks_settings(&vault);
    let daily = vault.join("2026/20261209.md");
    write_file(&daily, "## Pomodoros\n\n- [ ] Current (0900-0930)\n");
    let (fixture, pandoc) = create_fixture(&temp);
    seed_related_classic_book(&temp, &vault, &daily, &fixture, &pandoc);
    let chapters =
        write_chapters(temp.path(), "chapters.txt", &["Alpha", "Beta"]);

    let promote = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-f")
        .arg("overwrite")
        .arg("-c")
        .arg(&chapters)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_NOW", PINNED_NOW)
        .output()
        .expect("promote classic book");
    assert_success(&promote);

    // The promoted owner keeps the classic path link, re-sorts its LINKED
    // FROM entries for their new cross-note spelling, and the cut parent's
    // Tasks section is settled.
    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(
        project.contains(
            "🪢 **LINKED FROM:** [[alpha#^ask-book]] (implemented by) • [[sase#^find-book]] (implemented by)"
        ),
        "promoted LINKED FROM must be canonical:\n{project}"
    );
    let json = reconcile_dry_run_json(&vault, &daily, &temp);
    for key in ["grouped_task_sections", "linked_from_line_updates"] {
        assert_eq!(
            json.get(key).and_then(|v| v.as_array()).map(|a| a.len()),
            Some(0),
            "{key} must be empty after a promotion:\n{}",
            serde_json::to_string_pretty(&json).unwrap_or_default()
        );
    }

    // Every book reader recognizes the promoted `^prj`.
    let show = bob_command()
        .args(["ref", "show", "ideas", "-f", "json", "-b"])
        .arg(&vault)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", PINNED_NOW)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .output()
        .expect("ref show");
    assert_success(&show);
    let shown: serde_json::Value =
        serde_json::from_str(stdout(&show).trim()).expect("ref show JSON");
    assert_eq!(
        shown
            .pointer("/refs/0/book/project")
            .and_then(|v| v.as_str()),
        Some("book_ideas.md"),
        "{}",
        serde_json::to_string_pretty(&shown).unwrap_or_default()
    );
    let today = bob_command()
        .args(["ref", "today", "ideas", "-d", "-f", "json", "-b"])
        .arg(&vault)
        .env("BOB_DIR", &vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_NOW", PINNED_NOW)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .output()
        .expect("ref today");
    assert_success(&today);
    let planned: serde_json::Value =
        serde_json::from_str(stdout(&today).trim()).expect("ref today JSON");
    assert_eq!(
        planned.pointer("/task/block_id").and_then(|v| v.as_str()),
        Some("ch-alpha"),
        "{}",
        serde_json::to_string_pretty(&planned).unwrap_or_default()
    );
}
