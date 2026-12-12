//! Chapter-derived book reading state: additive `book` JSON on
//! list/show/find and `bob ref today` targeting the current chapter.

use super::ingest::{create_command, create_fixture, seed_synced_vault};
use crate::support::*;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

const PINNED_NOW: &str = "2026-12-09 09:00:00";

fn scan_command(vault: &PathBuf, write_pdf: bool) -> Command {
    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", vault)
        .env("BOB_NOW", PINNED_NOW);
    if write_pdf {
        command.arg("--write-pdfs");
    }
    command
}

fn ref_command(vault: &PathBuf, args: &[&str]) -> Command {
    let mut command = bob_command();
    command
        .arg("ref")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", PINNED_NOW);
    command
}

fn run_json(vault: &PathBuf, args: &[&str]) -> (std::process::Output, Value) {
    let mut full = args.to_vec();
    full.extend(["-f", "json"]);
    let output = ref_command(vault, &full)
        .output()
        .expect("run bob ref with json");
    assert_success(&output);
    let json: Value =
        serde_json::from_slice(&output.stdout).expect("json parses");
    (output, json)
}

/// Dry-run `bob ref today` with a day file present, returning the JSON.
fn run_today_json(vault: &PathBuf, args: &[&str]) -> Value {
    write_file(
        &vault.join("day.md"),
        "## Pomodoros\n- [ ] (**0900-0930**) — CURRENT\n",
    );
    let mut full = args.to_vec();
    full.extend(["-f", "json"]);
    let output = ref_command(vault, &full)
        .env("BOB_DAY_FILE", vault.join("day.md"))
        .output()
        .expect("run bob ref today");
    assert_success(&output);
    serde_json::from_slice(&output.stdout).expect("json parses")
}

/// Birth a three-chapter authored book; returns the vault.
fn birth_book(prefix: &str) -> (TempDir, PathBuf) {
    let temp = TempDir::new(prefix);
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = temp.path().join("chapters.txt");
    write_file(
        &chapters,
        "Chapter One | p. 27\nChapter Two | p. 51\nChapter Three\n",
    );
    let output = create_command(&temp, &vault, &fixture, &fixture, &pandoc)
        .arg("-t")
        .arg("books")
        .arg("-N")
        .arg("ideas")
        .arg("-c")
        .arg(&chapters)
        .output()
        .expect("create authored book");
    assert_success(&output);
    (temp, vault)
}

fn book_of(list: &Value, path: &str) -> Value {
    list["refs"]
        .as_array()
        .expect("refs array")
        .iter()
        .find(|row| row["path"] == path)
        .unwrap_or_else(|| panic!("missing row {path}:\n{list:#?}"))
        .clone()
}

#[test]
fn state_reports_chapter_truth_on_list_show_and_find() {
    let (_temp, vault) = birth_book("bob-cli-book-state-json");

    let (_, list) = run_json(&vault, &["list", "-R", "all", "-A"]);
    let row = book_of(&list, "ref/books/ideas.md");
    assert_eq!(row["reading_state"], "queued");
    assert_eq!(row["reading_state_source"], "book_chapters:0/3");
    let book = &row["book"];
    assert_eq!(book["project"], "book_ideas.md");
    assert_eq!(book["chapters"]["total"], 3);
    assert_eq!(book["chapters"]["read"], 0);
    assert_eq!(book["chapters"]["skipped"], 0);
    assert_eq!(book["chapters"]["current"]["block_id"], "ch-01");
    assert_eq!(book["chapters"]["current"]["link"], "[[book_ideas#^ch-01]]");
    assert!(
        book["chapters"].get("rows").is_none(),
        "list keeps one row per book:\n{row:#?}"
    );

    let (_, show) = run_json(&vault, &["show", "ideas", "--no-annotations"]);
    let rows = show["refs"][0]["book"]["chapters"]["rows"]
        .as_array()
        .expect("detail reads keep rows");
    assert_eq!(rows.len(), 3);
    let ids: Vec<&str> = rows
        .iter()
        .map(|row| row["block_id"].as_str().unwrap_or("?"))
        .collect();
    assert_eq!(ids, vec!["ch-01", "ch-02", "ch-03"]);
    assert_eq!(rows[0]["locator"]["kind"], "pdf_page");
    assert_eq!(rows[0]["locator"]["value"], 27);
    assert_eq!(rows[0]["status_symbol"], " ");
    assert_eq!(rows[1]["locator"]["value"], 51);

    let (_, find) = run_json(&vault, &["find", "ideas"]);
    let matched = find["results"][0]["matches"][0]["ref"].clone();
    assert_eq!(matched["book"]["project"], "book_ideas.md");
    assert_eq!(matched["book"]["chapters"]["total"], 3);
    assert!(
        matched["book"]["chapters"].get("rows").is_none(),
        "find keeps keystroke rows slim:\n{matched:#?}"
    );
}

#[test]
fn today_targets_the_current_chapter() {
    let (_temp, vault) = birth_book("bob-cli-book-state-today");
    let json = run_today_json(&vault, &["today", "ideas", "-d"]);
    assert_eq!(json["ok"], true);
    assert_eq!(json["task"]["path"], "book_ideas.md");
    assert_eq!(json["task"]["block_id"], "ch-01");
    assert_eq!(json["task"]["link"], "[[book_ideas#^ch-01]]");
}

#[test]
fn progress_moves_state_and_the_current_chapter() {
    let (_temp, vault) = birth_book("bob-cli-book-state-progress");
    let project_path = vault.join("book_ideas.md");
    // Mark ch-01 done with a byte-precise checkbox flip.
    let contents = fs::read_to_string(&project_path).expect("project");
    let done = contents.replacen("- [ ] Chapter One", "- [x] Chapter One", 1);
    assert_ne!(done, contents);
    fs::write(&project_path, done).expect("close ch-01");

    let (_, list) = run_json(&vault, &["list", "-R", "all", "-A"]);
    let row = book_of(&list, "ref/books/ideas.md");
    assert_eq!(row["status"], "wip");
    assert_eq!(row["reading_state"], "started");
    assert_eq!(row["reading_state_source"], "book_chapters:1/3");
    assert_eq!(row["book"]["chapters"]["read"], 1);
    assert_eq!(row["book"]["chapters"]["current"]["block_id"], "ch-02");

    let json = run_today_json(&vault, &["today", "ideas", "-d"]);
    assert_eq!(json["task"]["block_id"], "ch-02");

    // Skipping ch-02 counts as skipped and moves on to ch-03.
    let contents = fs::read_to_string(&project_path).expect("project");
    let skipped =
        contents.replacen("- [?] Chapter Two", "- [-] Chapter Two", 1);
    assert_ne!(skipped, contents);
    fs::write(&project_path, skipped).expect("skip ch-02");
    let (_, list) = run_json(&vault, &["list", "-R", "all", "-A"]);
    let row = book_of(&list, "ref/books/ideas.md");
    assert_eq!(row["book"]["chapters"]["skipped"], 1);
    assert_eq!(row["book"]["chapters"]["current"]["block_id"], "ch-03");
    assert_eq!(row["status"], "wip");

    // Explicitly finishing the owner reads the book without auto-close
    // machinery: chapters stay exactly as they were.
    let contents = fs::read_to_string(&project_path).expect("project");
    let owner = contents
        .lines()
        .find(|line| line.ends_with(" ^prj"))
        .unwrap_or_else(|| panic!("missing ^prj:\n{contents}"));
    let closed = owner.replacen("- [ ] ", "- [x] ", 1);
    assert_ne!(closed, owner, "born ^prj must be open:\n{contents}");
    let finished = contents.replacen(owner, &closed, 1);
    fs::write(&project_path, finished).expect("close prj");
    let (_, list) = run_json(&vault, &["list", "-R", "all", "-A"]);
    let row = book_of(&list, "ref/books/ideas.md");
    assert_eq!(row["status"], "read");
    assert_eq!(row["reading_state"], "finished");
}

#[test]
fn fully_blocked_book_refuses_and_names_the_blocker() {
    let (_temp, vault) = birth_book("bob-cli-book-state-blocked");
    // Damage the chain: ch-01 now waits on a chapter that is not there.
    let project_path = vault.join("book_ideas.md");
    let contents = fs::read_to_string(&project_path).expect("project");
    let anchor = contents
        .lines()
        .find(|line| line.contains("^ch-01"))
        .unwrap_or_else(|| panic!("missing ch-01:\n{contents}"))
        .to_string();
    let damaged = contents.replacen(
        &anchor,
        &format!("{anchor}\n\t- ⛓️ **DEPENDS ON:** [[#^ch-zz]]"),
        1,
    );
    assert_ne!(damaged, contents);
    fs::write(&project_path, damaged).expect("damage chain");

    write_file(
        &vault.join("day.md"),
        "## Pomodoros\n- [ ] (**0900-0930**) — CURRENT\n",
    );
    let output = ref_command(&vault, &["today", "ideas", "-d", "-f", "json"])
        .env("BOB_DAY_FILE", vault.join("day.md"))
        .output()
        .expect("today on blocked book");
    assert!(!output.status.success(), "blocked book must refuse");
    let json: Value =
        serde_json::from_slice(&output.stdout).expect("json parses");
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["code"], "book_blocked");
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("ch-zz")
            || json["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("Chapter One"),
        "refusal names the blocker:\n{json:#?}"
    );
}

#[test]
fn scan_converges_frontmatter_status_without_touching_tasks() {
    let (_temp, vault) = birth_book("bob-cli-book-state-sync");
    let project_path = vault.join("book_ideas.md");
    let contents = fs::read_to_string(&project_path).expect("project");
    let done = contents.replacen("- [ ] Chapter One", "- [x] Chapter One", 1);
    fs::write(&project_path, done).expect("close ch-01");

    let before_project = fs::read(&project_path).expect("project bytes");
    let output = scan_command(&vault, true).output().expect("rescan book");
    assert_success(&output);
    let note =
        fs::read_to_string(vault.join("ref/books/ideas.md")).expect("note");
    let status = note
        .lines()
        .find(|line| line.starts_with("status:"))
        .unwrap_or_else(|| panic!("no status frontmatter:\n{note}"))
        .to_string();
    assert_eq!(status.trim(), "status: wip", "{note}");
    assert_eq!(
        fs::read(&project_path).expect("project bytes"),
        before_project,
        "sync never flips ^prj or chapter marks"
    );

    // A second scan is settled: the stored status already says wip, so
    // no marker write is needed.
    let output = scan_command(&vault, false).output().expect("rescan again");
    assert_success(&output);
    let note =
        fs::read_to_string(vault.join("ref/books/ideas.md")).expect("note");
    assert!(
        note.lines().any(|line| line.trim() == "status: wip"),
        "{note}"
    );
}
