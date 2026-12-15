//! `bob ref create` reading-task and book births carry the create's
//! minute (`docs/task-instants.md` §Witness rule); a kept create drained
//! later by `bob ref scan` stays date-only.

use super::ingest::{create_command, create_fixture, seed_synced_vault};
use crate::support::*;
use std::{fs, path::Path, process::Command};

const MINUTE_NOW: &str = "2026-12-14 19:15:42";
const STAMP: &str = "[created_at:: 2026-12-14T19:15] [created::2026-12-14]";

fn create(
    temp: &TempDir,
    vault: &Path,
    source: &Path,
    fixture: &Path,
    pandoc: &Path,
) -> Command {
    let mut command = create_command(temp, vault, source, fixture, pandoc);
    command.env("BOB_NOW", MINUTE_NOW);
    command
}

fn drain(temp: &TempDir, vault: &Path) -> Command {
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
        .env("BOB_NOW", MINUTE_NOW);
    command
}

fn line_ending_with(contents: &str, suffix: &str) -> String {
    contents
        .lines()
        .find(|line| line.ends_with(suffix))
        .unwrap_or_else(|| panic!("no line ending {suffix}:\n{contents}"))
        .to_string()
}

fn write_chapters(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("chapters.txt");
    write_file(&path, "Chapter One\nChapter Two\nChapter Three\n");
    path
}

#[test]
fn create_reading_task_birth_carries_the_create_minute() {
    let temp = TempDir::new("bob-cli-ref-birth-minute-open");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let source = temp.path().join("report.md");
    write_file(&source, "# Report\n\nCaptured report.\n");

    let output = create(&temp, &vault, &source, &fixture, &pandoc)
        .output()
        .expect("create report");
    assert_success(&output);
    let parent = fs::read_to_string(vault.join("sase.md")).expect("parent");
    assert_eq!(
        line_ending_with(&parent, " ^ref-report"),
        format!(
            "- [ ] #task #ref [[ref/chat/report|Report]] {STAMP} ^ref-report"
        )
    );
}

#[test]
fn born_closed_create_carries_the_minute_without_closed_at() {
    for (status, mark, close) in
        [("read", 'x', "completion"), ("abandoned", '-', "cancelled")]
    {
        let temp = TempDir::new(&format!("bob-cli-ref-birth-minute-{status}"));
        let (vault, _peer) = seed_synced_vault(&temp);
        let (fixture, pandoc) = create_fixture(&temp);
        let source = temp.path().join("report.md");
        write_file(&source, "# Report\n\nCaptured report.\n");

        let output = create(&temp, &vault, &source, &fixture, &pandoc)
            .arg("-s")
            .arg(status)
            .output()
            .expect("create closed report");
        assert_success(&output);
        let parent = fs::read_to_string(vault.join("sase.md")).expect("parent");
        assert_eq!(
            line_ending_with(&parent, " ^ref-report"),
            format!(
                "- [{mark}] #task #ref [[ref/chat/report|Report]] {STAMP} [{close}:: 2026-12-14] ^ref-report"
            ),
            "{status}"
        );
        assert!(!parent.contains("closed_at"), "{parent}");
    }
}

#[test]
fn create_book_birth_stamps_the_owner_and_first_chapter_only() {
    let temp = TempDir::new("bob-cli-ref-birth-minute-book");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let chapters = write_chapters(temp.path());

    let preview = create(&temp, &vault, &fixture, &fixture, &pandoc)
        .args(["-t", "books", "-N", "ideas", "-c"])
        .arg(&chapters)
        .args(["-d", "-j"])
        .output()
        .expect("preview book create");
    assert_success(&preview);
    let preview: serde_json::Value =
        serde_json::from_str(&stdout(&preview)).expect("dry-run JSON");

    let output = create(&temp, &vault, &fixture, &fixture, &pandoc)
        .args(["-t", "books", "-N", "ideas", "-c"])
        .arg(&chapters)
        .output()
        .expect("create book");
    assert_success(&output);
    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert_eq!(
        line_ending_with(&project, " ^prj"),
        format!(
            "- [ ] Read [[ref/books/ideas|rendered]]! #task #prj #ref [type:: READ] {STAMP} #hide ^prj"
        )
    );
    let first = line_ending_with(&project, " ^ch-01");
    assert!(first.contains(STAMP), "{project}");
    for later in ["^ch-02", "^ch-03"] {
        let line = line_ending_with(&project, &format!(" {later}"));
        assert!(!line.contains("created"), "{line}");
    }
    assert_eq!(project.matches("[created_at::").count(), 2, "{project}");

    // The dry-run preview shares the create's clock and shows the bytes
    // the write stamps.
    let birth = &preview["book_birth"];
    assert_eq!(birth["chapters"][0]["task"].as_str(), Some(first.as_str()));
    let previewed = birth["project_contents"].as_str().expect("contents");
    assert_eq!(
        line_ending_with(previewed, " ^prj"),
        line_ending_with(&project, " ^prj")
    );
}

#[test]
fn kept_create_drained_by_scan_stays_date_only() {
    let temp = TempDir::new("bob-cli-ref-birth-minute-drain");
    let (vault, _peer) = seed_synced_vault(&temp);
    let (fixture, pandoc) = create_fixture(&temp);
    let source = temp.path().join("report.md");
    write_file(&source, "# Report\n\nCaptured report.\n");
    let chapters = write_chapters(temp.path());

    let kept = create(&temp, &vault, &source, &fixture, &pandoc)
        .arg("-k")
        .output()
        .expect("kept create");
    assert_success(&kept);
    let kept_book = create(&temp, &vault, &fixture, &fixture, &pandoc)
        .args(["-t", "books", "-N", "ideas", "-k", "-c"])
        .arg(&chapters)
        .output()
        .expect("kept book create");
    assert_success(&kept_book);
    assert!(vault.join("xlib/chat/report.pdf").is_file());
    assert!(vault.join("xlib/books/ideas.pdf").is_file());

    let output = drain(&temp, &vault).output().expect("drain intake");
    assert_success(&output);
    let parent = fs::read_to_string(vault.join("sase.md")).expect("parent");
    assert_eq!(
        line_ending_with(&parent, " ^ref-report"),
        "- [ ] #task #ref [[ref/chat/report|Report]] [created::2026-12-14] ^ref-report"
    );
    let project =
        fs::read_to_string(vault.join("book_ideas.md")).expect("project");
    assert!(project.contains("[created::2026-12-14]"), "{project}");
    assert!(!project.contains("created_at"), "{project}");
}
