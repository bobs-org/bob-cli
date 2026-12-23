//! Guarded book-project birth: overlay, execution, rollback, and occupancy.
use super::super::book_birth::{
    execute_book_birth, persist_pending_intent, set_failpoint,
    BookBirthFailpoint,
};
use super::*;
use crate::native::books::BookBirthRequest;
use crate::native::env::TestEnvGuard;
use std::ffi::OsStr;

const AREA_NOTE: &str = "---\ntype: \"[[area]]\"\n---\n\n# Obsidian\n";
const WIP_MARKER: &str = "- status: wip\n- parent: obsidian\n- title: Ideas\n";

fn note_opts() -> SyncOptions {
    SyncOptions {
        dry_run: false,
        write_pdf: false,
        prefer: None,
        ignore_unannotated_sidecar: false,
        book_birth: None,
        birth_minute: None,
    }
}

fn opts_with(request: BookBirthRequest) -> SyncOptions {
    SyncOptions {
        dry_run: false,
        write_pdf: false,
        prefer: None,
        ignore_unannotated_sidecar: false,
        book_birth: Some(request),
        birth_minute: None,
    }
}

fn seed_book_vault(name: &str) -> (TestDir, Config) {
    let bob = temp_bob_dir(name);
    let config = test_config_for_bob_dir(bob.to_path_buf());
    write_test_file(&config.bob_dir.join("obsidian.md"), AREA_NOTE);
    (bob, config)
}

fn write_book_pdf(config: &Config, stem: &str, marker: &str) -> PathBuf {
    let pdf = config.bob_dir.join(format!("lib/books/{stem}.pdf"));
    write_pdf_with_marker(&pdf, marker, false);
    pdf
}

fn reading_action(plan: &PdfSyncPlan) -> &ReadingTaskAction {
    &plan
        .reading_task_plan
        .as_ref()
        .expect("v2 reading plan")
        .action
}

fn execute(config: &Config, plan: &PdfSyncPlan) {
    execute_pdf_sync_inner(config, plan, &mut RunWriteState::default(), None)
        .expect("execute book birth");
}

#[test]
fn missing_books_note_births_a_project_and_is_byte_stable() {
    let (_bob, config) = seed_book_vault("book-birth-full");
    let pdf = write_book_pdf(&config, "ideas", WIP_MARKER);
    let plan =
        plan_single_pdf_sync(&config, &pdf, note_opts()).expect("plan birth");
    match reading_action(&plan) {
        ReadingTaskAction::BookBirth {
            project_route,
            parent_route,
        } => {
            assert_eq!(project_route, "book_ideas");
            assert_eq!(parent_route, "obsidian");
        }
        other => panic!("expected BookBirth, got {other:?}"),
    }
    execute(&config, &plan);

    let project = fs::read_to_string(config.bob_dir.join("book_ideas.md"))
        .expect("read project");
    let owner = project
        .lines()
        .find(|line| line.ends_with(" ^prj"))
        .unwrap_or_else(|| panic!("missing ^prj:\n{project}"));
    assert!(
        owner.starts_with(
            "- [/] Read [[ref/books/ideas|Ideas]]! #task #prj #ref "
        ),
        "{project}"
    );
    let note = fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
        .expect("read ref");
    assert!(
        note.contains("![[book_ideas#^prj]]")
            && note.contains("## Chapters")
            && note.contains("source_chapters:"),
        "{note}"
    );
    let parent = fs::read_to_string(config.bob_dir.join("obsidian.md"))
        .expect("read parent");
    assert!(
        parent.contains("book_ideas") && !parent.contains("^ref-ideas"),
        "{parent}"
    );
    let pointer = plan
        .book_birth
        .as_ref()
        .and_then(|birth| birth.chapters_pointer.clone())
        .expect("chapters pointer");
    assert!(
        config.bob_dir.join(&pointer).is_file(),
        "chapters.json at {pointer}"
    );

    let before_project =
        fs::read(config.bob_dir.join("book_ideas.md")).unwrap();
    let before_note =
        fs::read(config.bob_dir.join("ref/books/ideas.md")).unwrap();
    let before_parent = fs::read(config.bob_dir.join("obsidian.md")).unwrap();
    let before_chapters = fs::read(config.bob_dir.join(&pointer)).unwrap();
    let again =
        plan_single_pdf_sync(&config, &pdf, note_opts()).expect("rescan plan");
    execute(&config, &again);
    assert_eq!(
        fs::read(config.bob_dir.join("book_ideas.md")).unwrap(),
        before_project
    );
    assert_eq!(
        fs::read(config.bob_dir.join("ref/books/ideas.md")).unwrap(),
        before_note
    );
    assert_eq!(
        fs::read(config.bob_dir.join("obsidian.md")).unwrap(),
        before_parent
    );
    assert_eq!(
        fs::read(config.bob_dir.join(&pointer)).unwrap(),
        before_chapters
    );
}

#[test]
fn unique_prj_orphan_recovers_without_resetting_the_project() {
    let (_bob, config) = seed_book_vault("book-birth-recover");
    let pdf = write_book_pdf(&config, "ideas", WIP_MARKER);
    write_test_file(
        &config.bob_dir.join("book_ideas.md"),
        "---\ntype: \"[[project]]\"\nparent: \"[[obsidian]]\"\nstatus: wip\n---\n\n# Ideas\n\n- [/] #task #prj #ref [[ideas]] [type:: READ] [created::2026-10-06] ^prj\n- [x] Kept chapter #task #chapter [type:: READ] ^ch-01\n",
    );
    let plan =
        plan_single_pdf_sync(&config, &pdf, note_opts()).expect("plan recover");
    match reading_action(&plan) {
        ReadingTaskAction::BookBirth { project_route, .. } => {
            assert_eq!(project_route, "book_ideas");
        }
        other => panic!("expected recover BookBirth, got {other:?}"),
    }
    execute(&config, &plan);
    let project = fs::read_to_string(config.bob_dir.join("book_ideas.md"))
        .expect("read recovered project");
    assert!(
        project.contains("- [/] #task #prj #ref [[ideas]]")
            && project.contains("Kept chapter")
            && project.contains("[created::2026-10-06]"),
        "recovery must keep marks, chapters, and dates:\n{project}"
    );
    let note = fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
        .expect("read recovered note");
    assert!(note.contains("![[book_ideas#^prj]]"), "{note}");
}

#[test]
fn unique_classic_orphan_stays_classic() {
    let (_bob, config) = seed_book_vault("book-birth-classic");
    let pdf = write_book_pdf(&config, "ideas", WIP_MARKER);
    write_test_file(
        &config.bob_dir.join("obsidian.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Obsidian\n\n- [ ] #task #ref [[ref/books/ideas|Ideas]] [created::2026-10-06] ^ref-ideas\n",
    );
    let plan =
        plan_single_pdf_sync(&config, &pdf, note_opts()).expect("plan classic");
    match reading_action(&plan) {
        ReadingTaskAction::NoWrite => {}
        other => panic!("classic orphan must adopt, got {other:?}"),
    }
    execute(&config, &plan);
    assert!(
        !config.bob_dir.join("book_ideas.md").exists(),
        "classic adopt must not create a book project"
    );
    let note = fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
        .expect("read classic note");
    assert!(note.contains("![[obsidian#^ref-ideas]]"), "{note}");
    let parent = fs::read_to_string(config.bob_dir.join("obsidian.md"))
        .expect("read parent");
    assert_eq!(
        parent.matches("^ref-ideas").count(),
        1,
        "classic adopt must not duplicate:\n{parent}"
    );
}

#[test]
fn whole_book_request_keeps_classic_insert() {
    let (_bob, config) = seed_book_vault("book-birth-whole");
    let pdf = write_book_pdf(&config, "ideas", WIP_MARKER);
    let plan = plan_single_pdf_sync(
        &config,
        &pdf,
        opts_with(BookBirthRequest::WholeBook),
    )
    .expect("plan whole book");
    match reading_action(&plan) {
        ReadingTaskAction::Insert {
            destination_route, ..
        } => assert_eq!(destination_route, "obsidian"),
        other => panic!("whole-book keeps Insert, got {other:?}"),
    }
}

#[test]
fn invalid_parent_refuses_and_leaves_no_book_state() {
    let (_bob, config) = seed_book_vault("book-birth-parent");
    let pdf = write_book_pdf(
        &config,
        "ideas",
        "- status: wip\n- parent: nowhere\n- title: Ideas\n",
    );
    let error = plan_single_pdf_sync(&config, &pdf, note_opts())
        .expect_err("invalid parent must refuse");
    assert!(
        error.to_string().contains("parent_mismatch")
            || error.to_string().contains("book birth needs"),
        "{error}"
    );
    assert!(!config.bob_dir.join("book_ideas.md").exists());
    assert!(!config.bob_dir.join("ref/books/ideas.md").exists());
}

#[test]
fn occupied_book_path_refuses_as_collision() {
    let (_bob, config) = seed_book_vault("book-birth-collision");
    let pdf = write_book_pdf(&config, "ideas", WIP_MARKER);
    write_test_file(
        &config.bob_dir.join("book_ideas.md"),
        "# Unrelated occupant\n",
    );
    let error = plan_single_pdf_sync(&config, &pdf, note_opts())
        .expect_err("collision must refuse");
    assert!(
        error.to_string().contains("occupied")
            || error.to_string().contains("parent_mismatch"),
        "{error}"
    );
    let occupant = fs::read_to_string(config.bob_dir.join("book_ideas.md"))
        .expect("read occupant");
    assert_eq!(occupant, "# Unrelated occupant\n");
    assert!(!config.bob_dir.join("ref/books/ideas.md").exists());
}

#[test]
fn failpoint_after_chapters_rolls_back_new_store() {
    let (_bob, config) = seed_book_vault("book-birth-fail-chapters");
    let pdf = write_book_pdf(&config, "ideas", WIP_MARKER);
    let plan = plan_single_pdf_sync(&config, &pdf, note_opts()).expect("plan");
    let pointer = plan
        .book_birth
        .as_ref()
        .and_then(|birth| birth.chapters_pointer.clone())
        .expect("pointer");
    set_failpoint(Some(BookBirthFailpoint::AfterChapters));
    let error =
        execute_book_birth(&config, plan.book_birth.as_ref().expect("birth"))
            .expect_err("injected failpoint");
    set_failpoint(None);
    assert!(error.to_string().contains("injected failpoint"), "{error}");
    assert!(
        !config.bob_dir.join(&pointer).exists(),
        "rolled-back chapters.json must be gone"
    );
    assert!(!config.bob_dir.join("book_ideas.md").exists());
}

#[test]
fn failpoint_after_project_rolls_back_project_and_chapters() {
    let (_bob, config) = seed_book_vault("book-birth-fail-project");
    let pdf = write_book_pdf(&config, "ideas", WIP_MARKER);
    let plan = plan_single_pdf_sync(&config, &pdf, note_opts()).expect("plan");
    let pointer = plan
        .book_birth
        .as_ref()
        .and_then(|birth| birth.chapters_pointer.clone())
        .expect("pointer");
    set_failpoint(Some(BookBirthFailpoint::AfterProject));
    let error =
        execute_book_birth(&config, plan.book_birth.as_ref().expect("birth"))
            .expect_err("injected failpoint");
    set_failpoint(None);
    assert!(error.to_string().contains("injected failpoint"), "{error}");
    assert!(
        !config.bob_dir.join(&pointer).exists(),
        "chapters.json must roll back"
    );
    assert!(
        !config.bob_dir.join("book_ideas.md").exists(),
        "project must roll back"
    );
    let parent =
        fs::read_to_string(config.bob_dir.join("obsidian.md")).expect("parent");
    assert!(
        !parent.contains("book_ideas"),
        "parent catalog must stay untouched:\n{parent}"
    );
}

#[test]
fn authored_pending_intent_selects_chapter_ids() {
    let state = tempfile::tempdir().expect("state");
    let _guard = TestEnvGuard::set(&[(
        "XDG_STATE_HOME",
        Some(OsStr::new(state.path().to_str().expect("utf8 state"))),
    )]);
    let (_bob, config) = seed_book_vault("book-birth-pending");
    let pdf = write_book_pdf(&config, "ideas", WIP_MARKER);
    let request = BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3")
        .expect("authored");
    persist_pending_intent(&config, &pdf, &request).expect("persist pending");
    let plan =
        plan_single_pdf_sync(&config, &pdf, note_opts()).expect("plan pending");
    let birth = plan.book_birth.as_ref().expect("book birth");
    assert_eq!(birth.plan.chapters.len(), 3, "{:?}", birth.plan.chapters);
    execute(&config, &plan);
    let project = fs::read_to_string(config.bob_dir.join("book_ideas.md"))
        .expect("read project");
    assert!(
        project.contains("#chapter") && project.contains("^ch-"),
        "{project}"
    );
}

#[test]
fn pending_intent_survives_project_writes_until_verified_birth() {
    let state = tempfile::tempdir().expect("state");
    let _guard = TestEnvGuard::set(&[(
        "XDG_STATE_HOME",
        Some(OsStr::new(state.path().to_str().expect("utf8 state"))),
    )]);
    let (_bob, config) = seed_book_vault("book-birth-pending-survives");
    let pdf = write_book_pdf(&config, "ideas", WIP_MARKER);
    let request = BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3")
        .expect("authored");
    persist_pending_intent(&config, &pdf, &request).expect("persist pending");
    let plan =
        plan_single_pdf_sync(&config, &pdf, note_opts()).expect("plan pending");
    let birth = plan.book_birth.as_ref().expect("book birth");
    let sha = super::sha256_file(&pdf).expect("pdf sha");
    let identity = crate::native::books::pending::BookBirthIdentity::new(
        &config.bob_dir,
        "books",
        "ideas",
        &sha,
    )
    .expect("pending identity");
    assert!(
        crate::native::books::pending::read_pending(&identity)
            .expect("read pending")
            .is_some(),
        "pending intent must exist before project writes"
    );
    execute_book_birth(&config, birth).expect("project writes succeed");
    assert!(
        crate::native::books::pending::read_pending(&identity)
            .expect("read pending")
            .is_some(),
        "pending intent must survive execute_book_birth; the shared \
         per-PDF executor clears it only after the reference note and \
         marker are written"
    );
}
