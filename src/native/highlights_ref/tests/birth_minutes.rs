//! Reading-task and book births stamp the producer's birth minute
//! (`docs/task-instants.md` §Witness rule). Only a synchronous
//! `bob ref create` sets `SyncOptions::birth_minute`; a scan, a drain, and
//! a reopen insert stay date-only.
use super::*;
use crate::native::books::BookBirthRequest;
use chrono::NaiveDateTime;

const AREA_NOTE: &str = "---\ntype: \"[[area]]\"\n---\n\n# Obsidian\n";
const WIP_MARKER: &str = "- status: wip\n- parent: obsidian\n";
const READ_MARKER: &str = "- status: read\n- parent: obsidian\n";
const ABANDONED_MARKER: &str = "- status: abandoned\n- parent: obsidian\n";
const BOOK_MARKER: &str =
    "- status: ready\n- parent: obsidian\n- title: Ideas\n";

fn minute() -> NaiveDateTime {
    NaiveDateTime::parse_from_str("2026-12-14 19:15:42", "%Y-%m-%d %H:%M:%S")
        .expect("test minute")
}

fn opts(birth_minute: Option<NaiveDateTime>) -> SyncOptions {
    SyncOptions {
        dry_run: false,
        write_pdf: false,
        prefer: None,
        ignore_unannotated_sidecar: false,
        book_birth: None,
        birth_minute,
    }
}

fn seed(name: &str) -> (TestDir, Config) {
    let bob = temp_bob_dir(name);
    let config = test_config_for_bob_dir(bob.to_path_buf());
    write_test_file(&config.bob_dir.join("obsidian.md"), AREA_NOTE);
    (bob, config)
}

fn file_pdf(config: &Config, rel: &str, marker: &str, options: SyncOptions) {
    let pdf = config.bob_dir.join(rel);
    write_pdf_with_marker(&pdf, marker, false);
    let plan = plan_single_pdf_sync(config, &pdf, options).expect("plan");
    execute_pdf_sync_inner(config, &plan, &mut RunWriteState::default(), None)
        .expect("write");
}

fn task_line(config: &Config, note: &str, block: &str) -> String {
    let text =
        fs::read_to_string(config.bob_dir.join(note)).expect("read note");
    text.lines()
        .find(|line| line.split_whitespace().any(|word| word == block))
        .unwrap_or_else(|| panic!("no {block} in {note}:\n{text}"))
        .to_string()
}

#[test]
fn create_birth_stamps_the_reading_task_from_the_producer_minute() {
    let (_bob, config) = seed("birth-minute-open");
    file_pdf(&config, "lib/alpha.pdf", WIP_MARKER, opts(Some(minute())));
    assert_eq!(
        task_line(&config, "obsidian.md", "^ref-alpha"),
        "- [/] #task #ref [[ref/alpha|alpha]] [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^ref-alpha"
    );
}

#[test]
fn born_closed_create_births_carry_the_minute_and_no_closed_at() {
    let (_bob, config) = seed("birth-minute-closed");
    file_pdf(&config, "lib/read.pdf", READ_MARKER, opts(Some(minute())));
    file_pdf(
        &config,
        "lib/dropped.pdf",
        ABANDONED_MARKER,
        opts(Some(minute())),
    );
    assert_eq!(
        task_line(&config, "obsidian.md", "^ref-read"),
        "- [x] #task #ref [[ref/read|read]] [created_at:: 2026-12-14T19:15] [created::2026-12-14] [completion:: 2026-12-14] ^ref-read"
    );
    assert_eq!(
        task_line(&config, "obsidian.md", "^ref-dropped"),
        "- [-] #task #ref [[ref/dropped|dropped]] [created_at:: 2026-12-14T19:15] [created::2026-12-14] [cancelled:: 2026-12-14] ^ref-dropped"
    );
}

#[test]
fn scan_births_without_a_producer_minute_stay_date_only() {
    let (_bob, config) = seed("birth-minute-scan");
    file_pdf(&config, "lib/alpha.pdf", WIP_MARKER, opts(None));
    let line = task_line(&config, "obsidian.md", "^ref-alpha");
    assert!(!line.contains("created_at"), "{line}");
    assert!(line.contains("[created::"), "{line}");
}

#[test]
fn reopen_insert_stays_date_only_even_with_a_producer_minute() {
    let (_bob, config) = seed("birth-minute-reopen");
    file_pdf(&config, "lib/again.pdf", READ_MARKER, opts(None));
    // Archive the closed line the way the done archiver does.
    let parent = config.bob_dir.join("obsidian.md");
    let born = task_line(&config, "obsidian.md", "^ref-again");
    let kept: String = fs::read_to_string(&parent)
        .expect("read parent")
        .lines()
        .filter(|line| *line != born)
        .map(|line| format!("{line}\n"))
        .collect();
    write_test_file(&parent, &kept);
    write_test_file(
        &config.bob_dir.join("done/obsidian_done.md"),
        &format!("---\nparent: \"[[obsidian]]\"\n---\n\n{born}\n"),
    );

    let pdf = config.bob_dir.join("lib/again.pdf");
    write_pdf_with_marker(&pdf, WIP_MARKER, true);
    let plan = plan_single_pdf_sync(&config, &pdf, opts(Some(minute())))
        .expect("plan");
    assert_eq!(
        plan.reading_task_plan.as_ref().expect("v2 plan").kind,
        ReadingTaskKind::Reopen
    );
    execute_pdf_sync_inner(&config, &plan, &mut RunWriteState::default(), None)
        .expect("reopen write");
    // The archive still holds `^ref-again`, so the reopen allocates anew.
    let reopened = task_line(&config, "obsidian.md", "^ref-again-2");
    assert!(reopened.starts_with("- [/] #task #ref"), "{reopened}");
    assert!(!reopened.contains("created_at"), "{reopened}");
}

#[test]
fn create_book_birth_stamps_the_owner_and_scan_book_birth_does_not() {
    let (_bob, config) = seed("birth-minute-book");
    let mut stamped = opts(Some(minute()));
    stamped.book_birth = Some(BookBirthRequest::Automatic);
    file_pdf(&config, "lib/books/ideas.pdf", BOOK_MARKER, stamped);
    // No confident outline: the owner is the only line born.
    assert_eq!(
        task_line(&config, "book_ideas.md", "^prj"),
        "- [ ] Read [[ref/books/ideas|Ideas]]! #task #prj #ref [type:: READ] [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^prj"
    );

    let (_bob, config) = seed("birth-minute-book-scan");
    file_pdf(&config, "lib/books/ideas.pdf", BOOK_MARKER, opts(None));
    let owner = task_line(&config, "book_ideas.md", "^prj");
    assert!(!owner.contains("created_at"), "{owner}");
}
