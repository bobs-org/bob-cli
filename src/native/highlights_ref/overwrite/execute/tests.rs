use super::*;

#[test]
fn task_title_and_status_edits_preserve_other_task_content() {
    let before = "- [ ] #task #ref [[ref/papers/old|Old title (v2)]] [created::2026-01-01] ^ref-old\n  child with [priority:: high]\n";
    let after = rewrite_task_subtree(
        before,
        "ref/papers/old.md",
        "lib/papers/old.pdf",
        "A Better Title",
        'x',
        true,
        true,
    )
    .expect("rewrite task");
    assert!(after.starts_with(
            "- [x] #task #ref [[ref/papers/old|A Better Title (v2)]] [created::2026-01-01]"
        ));
    assert!(after.contains("[completion::"));
    assert!(after.ends_with("  child with [priority:: high]\n"));
}

#[test]
fn unchanged_title_keeps_task_subtree_byte_identical() {
    let before = "- [ ] #task #ref [[ref/papers/old|My custom alias]] [created::2026-01-01] ^ref-old\n  child with [priority:: high]\n";
    let after = rewrite_task_subtree(
        before,
        "ref/papers/old.md",
        "lib/papers/old.pdf",
        "Old title",
        ' ',
        false,
        false,
    )
    .expect("rewrite task");
    assert_eq!(after, before);
}

#[test]
fn changed_title_without_old_suffix_adds_none() {
    let before = "- [ ] #task #ref [[ref/papers/old|Old title]] [created::2026-01-01] ^ref-old\n";
    let after = rewrite_task_subtree(
        before,
        "ref/papers/old.md",
        "lib/papers/old.pdf",
        "A Better Title",
        ' ',
        false,
        true,
    )
    .expect("rewrite task");
    assert!(after.starts_with(
            "- [ ] #task #ref [[ref/papers/old|A Better Title]] [created::2026-01-01]"
        ));
}

#[test]
fn note_local_frontmatter_keeps_created_lineage_and_custom_fields() {
    let parsed = frontmatter::parse_note(
            "---\ntitle: Old\nhidden_notes: 4\ncreated: 2026-01-01\nearlier:\n  - [[ref/papers/old]]\nrecaptured: 2026-01-02\ncustom:\n  keep: yes\nhighlights_marker_hash: deadbeef\n---\nbody\n",
        );
    let entries = with_recaptured(
        retain_note_local_frontmatter(parsed.frontmatter, false),
        "2026-02-03",
    );
    let note = super::super::super::ParsedNote {
        frontmatter: entries,
        body: "new body\n".to_string(),
        original: None,
    }
    .render_original();
    assert!(note.contains("created: 2026-01-01"));
    assert!(note.contains("earlier:\n  - [[ref/papers/old]]"));
    assert!(note.contains("custom:\n  keep: yes"));
    assert!(note.contains("recaptured: 2026-02-03"));
    assert!(!note.contains("highlights_marker_hash"));
    assert!(!note.contains("title: Old"));
    assert!(!note.contains("hidden_notes"));
}

#[test]
fn note_local_frontmatter_drops_source_markdown_when_replacing() {
    let parsed = frontmatter::parse_note(concat!(
            "---\n",
            "created: 2026-01-01\n",
            "source_markdown: .bob/ref-sources/papers/old--abcabcabcabc/source.md\n",
            "custom: keep\n",
            "---\n",
            "body\n",
        ));
    let kept = retain_note_local_frontmatter(parsed.frontmatter.clone(), false);
    assert!(kept
        .iter()
        .any(|entry| { entry.key.as_deref() == Some(FIELD_SOURCE_MARKDOWN) }));
    let dropped = retain_note_local_frontmatter(parsed.frontmatter, true);
    assert!(dropped
        .iter()
        .all(|entry| { entry.key.as_deref() != Some(FIELD_SOURCE_MARKDOWN) }));
    assert!(dropped
        .iter()
        .any(|entry| entry.key.as_deref() == Some("custom")));
}

struct FailpointGuard;

impl Drop for FailpointGuard {
    fn drop(&mut self) {
        FAILPOINT.with(|cell| cell.set(None));
    }
}

fn arm(point: OverwriteFailpoint) -> FailpointGuard {
    FAILPOINT.with(|cell| cell.set(Some(point)));
    FailpointGuard
}

const READY_MARKER: &str = concat!(
    "- status: ready\n",
    "- parent: sase\n",
    "- title: Report\n",
    "- id: report\n",
    "- captured: 2026-01-01\n",
);
const STAGED_MARKER: &str = concat!(
    "- status: next\n",
    "- parent: sase\n",
    "- title: A Better Report\n",
    "- id: report\n",
    "- captured: 2026-10-16\n",
);

fn git(vault: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(vault)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn write_marker_pdf(path: &Path, marker: &str) {
    use lopdf::{dictionary, Document, Object, Stream};
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("pdf parent");
    }
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let annot_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Text",
        "Rect" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(24),
            Object::Integer(24),
        ],
        "Contents" => marker::pdf_text_string(marker),
    });
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(612),
            Object::Integer(792),
        ],
        "Contents" => content_id,
        "Annots" => vec![Object::Reference(annot_id)],
    });
    doc.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        },
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("write marker PDF");
}

struct ExecuteFixture {
    _temp: tempfile::TempDir,
    _guard: crate::native::env::TestEnvGuard,
    config: Config,
    plan: super::super::OverwritePreflight,
    request: super::super::OverwriteRequest,
    staged: StagedOverwrite,
    vault: PathBuf,
    note: PathBuf,
    pdf: PathBuf,
    old_note: Vec<u8>,
    old_pdf: Vec<u8>,
    old_head: String,
    old_status: String,
    old_sidecar: Vec<u8>,
    old_audio: Vec<u8>,
    old_task_file: Vec<u8>,
    new_audio_bytes: Vec<u8>,
}

fn filed_execute_fixture(tag: &str) -> ExecuteFixture {
    filed_execute_fixture_for_type(tag, "papers")
}

fn filed_execute_fixture_for_type(tag: &str, ref_type: &str) -> ExecuteFixture {
    use std::ffi::OsStr;
    let temp = tempfile::Builder::new()
        .prefix(tag)
        .tempdir()
        .expect("temp");
    let vault = temp.path().join("vault");
    let state = temp.path().join("state");
    let config_home = temp.path().join("config");
    let home = temp.path().join("home");
    let lock = temp.path().join("bob_sync.lock");
    let lib_type = format!("lib/{ref_type}");
    let ref_type_dir = format!("ref/{ref_type}");
    fs::create_dir_all(vault.join(&lib_type)).expect("lib");
    fs::create_dir_all(vault.join(&ref_type_dir)).expect("ref");
    fs::create_dir_all(vault.join("xlib")).expect("xlib");
    fs::create_dir_all(&state).expect("state");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&config_home).expect("config");
    fs::write(
        vault.join("sase.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# SASE\n",
    )
    .expect("area");
    let pdf = vault.join(&lib_type).join("report.pdf");
    write_marker_pdf(&pdf, READY_MARKER);
    // The old companion exists before filing so the filed note embeds
    // it and the bundle stays in sync.
    fs::write(vault.join(&lib_type).join("report.mp3"), "old audio")
        .expect("old audio");

    let guard = crate::native::env::TestEnvGuard::set(&[
        ("BOB_DIR", Some(vault.as_os_str())),
        ("HOME", Some(home.as_os_str())),
        ("XDG_STATE_HOME", Some(state.as_os_str())),
        ("XDG_CONFIG_HOME", Some(config_home.as_os_str())),
        ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-10-16 12:00:00"))),
    ]);

    let config = Config::for_vault(&vault);
    super::super::super::sync::sync_pdf(
        &config,
        &pdf,
        SyncOptions {
            dry_run: false,
            write_pdf: false,
            prefer: None,
            ignore_unannotated_sidecar: false,
            book_birth: (ref_type == "books")
                .then_some(crate::native::books::BookBirthRequest::WholeBook),
            birth_minute: None,
        },
    )
    .unwrap_or_else(|error| panic!("file reference via sync: {error}"));

    git(&vault, &["init", "-q"]);
    git(&vault, &["config", "user.email", "test@example.com"]);
    git(&vault, &["config", "user.name", "Test"]);
    git(&vault, &["config", "commit.gpgsign", "false"]);
    git(&vault, &["add", "-A"]);
    git(&vault, &["commit", "-q", "-m", "file reference"]);

    // Extend the filed reference with real mutations: authored prose for
    // the frozen note, an unannotated tracked `.textbundle` sidecar, and
    // a preserved child under the reading task. All stable for preflight
    // without re-sync.
    let note_path = vault.join(&ref_type_dir).join("report.md");
    let mut note_body = fs::read_to_string(&note_path).expect("filed note");
    note_body.push_str("\nAuthored paragraph that must freeze.\n");
    fs::write(&note_path, &note_body).expect("author prose");
    let bundle_dir = vault.join(&lib_type).join("report.textbundle");
    fs::create_dir_all(&bundle_dir).expect("textbundle");
    fs::write(bundle_dir.join("text.md"), "Report\n======\n\n## Page 1\n")
        .expect("sidecar text");
    fs::write(bundle_dir.join("info.json"), "{}").expect("info");
    let parent_path = vault.join("sase.md");
    let parent_body = fs::read_to_string(&parent_path).expect("parent");
    let mut parent_lines: Vec<String> =
        parent_body.lines().map(str::to_string).collect();
    let task_index = parent_lines
        .iter()
        .position(|line| line.contains("^ref-report"))
        .expect("reading task");
    parent_lines.insert(task_index + 1, "  - [ ] preserved child".to_string());
    fs::write(&parent_path, parent_lines.join("\n") + "\n")
        .expect("task child");
    git(&vault, &["add", "-A"]);
    git(&vault, &["commit", "-q", "-m", "extend fixture bundle"]);

    let index = crate::native::ref_library::build_index(
        &crate::native::ref_library::LibraryConfig {
            bob_dir: config.bob_dir.clone(),
            ref_dir: config.ref_dir.clone(),
            xlib_dir: config.xlib_dir.clone(),
        },
    )
    .expect("index");
    let outcome = super::super::super::recapture::preflight_for_stem(
        &config,
        &index.rows,
        "report",
        None,
        None,
        Some(super::super::super::force::ForceMode::Overwrite),
        "Report",
        super::super::super::recapture::StemIdentity::Title("Report"),
    )
    .expect("select stem");
    let super::super::super::recapture::CaptureOutcome::Overwrite(selection) =
        outcome
    else {
        panic!("expected overwrite selection, got {outcome:?}");
    };
    let member = selection.family.newest().clone();
    let mut request = super::super::OverwriteRequest::default();
    request.explicit_title = Some("A Better Report".to_string());
    request.explicit_status = Some("next".to_string());
    request.replacement_audio_path = Some(format!("{lib_type}/report.m4a"));
    let plan = super::super::prepare(&config, &member, &request, "2026-10-16")
        .unwrap_or_else(|refusal| {
            panic!("prepare refused {}: {}", refusal.code, refusal.message)
        });
    assert!(
        plan.frozen_note.is_some(),
        "fixture prose must plan a frozen note"
    );
    assert!(
        plan.audio_path.as_deref()
            == Some(format!("{lib_type}/report.mp3").as_str()),
        "fixture must discover the old companion: {:?}",
        plan.audio_path
    );

    let staged_pdf = temp.path().join("staged.pdf");
    write_marker_pdf(&staged_pdf, STAGED_MARKER);
    let private_audio = temp.path().join("new.m4a");
    fs::write(&private_audio, "new audio").expect("staged audio");
    let staged = StagedOverwrite {
        private_pdf: staged_pdf,
        audio: Some(super::super::super::overwrite::execute::StagedAudio {
            private_path: private_audio,
            destination: format!("{lib_type}/report.m4a"),
        }),
        marker: FinalMarkerMetadata {
            id: "report".into(),
            title: "A Better Report".into(),
            status: "next".into(),
            parent: Some("sase".into()),
            captured: Some("2026-10-16".into()),
        },
        source_store: None,
    };
    let note = vault.join(&ref_type_dir).join("report.md");
    let sidecar_text = vault.join(&lib_type).join("report.textbundle/text.md");
    let old_audio = vault.join(&lib_type).join("report.mp3");
    let task_file = vault.join(plan.task.path.as_str());
    ExecuteFixture {
        old_note: fs::read(&note).expect("note"),
        old_pdf: fs::read(&pdf).expect("pdf"),
        old_head: git(&vault, &["rev-parse", "HEAD"]),
        old_status: git(
            &vault,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        ),
        old_sidecar: fs::read(&sidecar_text).expect("sidecar"),
        old_audio: fs::read(&old_audio).expect("audio"),
        old_task_file: fs::read(&task_file).expect("task file"),
        new_audio_bytes: b"new audio".to_vec(),
        _temp: temp,
        _guard: guard,
        config,
        plan,
        request,
        staged,
        vault,
        note,
        pdf,
    }
}

fn book_execute_fixture(tag: &str) -> ExecuteFixture {
    let mut fixture = filed_execute_fixture_for_type(tag, "books");
    fs::write(
        fixture.vault.join("2026-10-16.md"),
        "# 2026-10-16\n\n- [ ] [[sase#^ref-report]] Report\n",
    )
    .expect("daily link");
    fs::write(
            fixture.vault.join("scratch.md"),
            "# Scratch\n\nMention [[sase#^ref-report]].\n\n```\nliteral [[sase#^ref-report]]\n```\n",
        )
        .expect("external links");
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "prepare book promotion"],
    );

    let index = crate::native::ref_library::build_index(
        &crate::native::ref_library::LibraryConfig {
            bob_dir: fixture.config.bob_dir.clone(),
            ref_dir: fixture.config.ref_dir.clone(),
            xlib_dir: fixture.config.xlib_dir.clone(),
        },
    )
    .expect("book index");
    let outcome = super::super::super::recapture::preflight_for_stem(
        &fixture.config,
        &index.rows,
        "report",
        None,
        None,
        Some(super::super::super::force::ForceMode::Overwrite),
        "Report",
        super::super::super::recapture::StemIdentity::Title("Report"),
    )
    .expect("select book overwrite");
    let super::super::super::recapture::CaptureOutcome::Overwrite(selection) =
        outcome
    else {
        panic!("expected book overwrite selection, got {outcome:?}");
    };
    fixture.request.book_birth = Some(
        crate::native::books::BookBirthRequest::authored(
            "Chapter 1\nChapter 2\n",
        )
        .expect("authored outline"),
    );
    fixture.plan = super::super::prepare(
        &fixture.config,
        selection.family.newest(),
        &fixture.request,
        "2026-10-16",
    )
    .unwrap_or_else(|refusal| {
        panic!("book prepare refused {}: {}", refusal.code, refusal.message)
    });
    assert!(fixture.plan.book.is_some(), "promotion overlay is planned");
    fixture.old_note = fs::read(&fixture.note).expect("old book note");
    fixture.old_pdf = fs::read(&fixture.pdf).expect("old book PDF");
    fixture.old_task_file =
        fs::read(fixture.vault.join(&fixture.plan.task.path))
            .expect("old task file");
    fixture.old_sidecar =
        fs::read(fixture.vault.join("lib/books/report.textbundle/text.md"))
            .expect("old sidecar");
    fixture.old_audio = fs::read(fixture.vault.join("lib/books/report.mp3"))
        .expect("old audio");
    fixture.old_head = git(&fixture.vault, &["rev-parse", "HEAD"]);
    fixture.old_status = git(
        &fixture.vault,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    );
    fixture
}

fn assert_intact_book_state(fixture: &ExecuteFixture) {
    assert_eq!(
        super::super::collect_preimages(
            &fixture.config,
            &fixture
                .plan
                .bundle_preimages
                .iter()
                .map(|preimage| PathBuf::from(&preimage.path))
                .collect(),
        )
        .expect("collect post-rollback preimages"),
        fixture.plan.bundle_preimages,
        "rollback restores every planned transaction path",
    );
    let book = fixture.plan.book.as_ref().expect("book overlay");
    assert!(
        !fixture.vault.join(&book.destination_path).exists(),
        "failed promotion removes its new project"
    );
    assert!(
        !fixture.vault.join(&book.chapters_path).exists(),
        "failed promotion removes its new chapter store"
    );
    assert_eq!(
        git(&fixture.vault, &["rev-parse", "HEAD"]),
        fixture.old_head,
        "failed promotion does not commit",
    );
    assert_eq!(
        git(
            &fixture.vault,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        ),
        fixture.old_status,
        "failed promotion restores the worktree and index",
    );
    assert!(
        super::super::recovery::load_intent(&fixture.config)
            .expect("load intent")
            .is_none(),
        "rolled back promotion clears its intent"
    );
}

fn assert_committed_book_state(
    fixture: &ExecuteFixture,
    result: &OverwriteResult,
) {
    let book = fixture.plan.book.as_ref().expect("book overlay");
    assert_eq!(result.task_path, "book_report.md");
    assert_eq!(result.task_block_id.as_deref(), Some("prj"));
    assert_eq!(result.task_mark, '*');
    let project =
        fs::read_to_string(fixture.vault.join(&book.destination_path))
            .expect("promoted project");
    assert!(
        project.contains("Read [[ref/books/report|A Better Report]]!"),
        "promoted project owner link is wrong:\n{project}"
    );
    assert!(project.contains("#task #prj #ref"));
    assert!(project.contains("^prj"));
    assert!(project.contains("#hide"));
    assert!(project.contains("preserved child"));
    assert!(project.contains("[created::"));

    let parent = fs::read_to_string(fixture.vault.join("sase.md"))
        .expect("parent postimage");
    assert!(!parent.contains("^ref-report"));
    assert!(parent.contains("book_report"));
    let note = fs::read_to_string(&fixture.note).expect("reference note");
    assert!(note.contains("parent: \"[[book_report]]\""));
    assert!(note.contains("![[book_report#^prj]]"));
    assert!(note.contains("source_chapters:"));
    assert!(note.contains("## Chapters"));
    let scratch = fs::read_to_string(fixture.vault.join("scratch.md"))
        .expect("repaired links");
    assert!(scratch.contains("[[book_report#^prj]]"));
    assert!(
        scratch.contains("```\nliteral [[sase#^ref-report]]\n```"),
        "code-fenced link changed during book promotion:\n{scratch}"
    );
    assert!(fs::read_to_string(fixture.vault.join("2026-10-16.md"))
        .expect("daily task link")
        .contains("[[book_report#^prj]]"));
    let pointer = book.chapters_pointer.as_deref().expect("chapters pointer");
    let chapter_bytes = book.chapters_bytes.as_deref().expect("chapter bytes");
    assert_eq!(
        fs::read(fixture.vault.join(pointer)).expect("chapter store"),
        chapter_bytes,
    );
    assert_eq!(
        fs::read(fixture.vault.join("lib/books/report.m4a"))
            .expect("new audio"),
        fixture.new_audio_bytes,
    );
    assert!(!fixture.vault.join("lib/books/report.textbundle").exists());
    assert!(!fixture.vault.join("lib/books/report.mp3").exists());
    assert_eq!(
        git(&fixture.vault, &["rev-parse", "HEAD"]),
        result.commit_sha,
    );
    assert!(
        git(
            &fixture.vault,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        )
        .is_empty(),
        "promotion commits only its complete scoped result"
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

fn assert_intact_old_state(fixture: &ExecuteFixture) {
    assert_eq!(
        fs::read(&fixture.note).expect("note"),
        fixture.old_note,
        "the live note must match the pre-overwrite bytes"
    );
    assert_eq!(
        fs::read(&fixture.pdf).expect("pdf"),
        fixture.old_pdf,
        "the library PDF must match the pre-overwrite bytes"
    );
    // Abort restores the prose carrier, sidecar text, companion, and
    // task file with its preserved child.
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report.textbundle/text.md"))
            .expect("sidecar"),
        fixture.old_sidecar,
        "the stale sidecar must survive an abort"
    );
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report.mp3")).expect("audio"),
        fixture.old_audio,
        "the old companion must survive an abort"
    );
    assert!(
        !fixture.vault.join("lib/papers/report.m4a").exists(),
        "the replacement audio must not exist after an abort"
    );
    let task_path = fixture.vault.join(&fixture.plan.task.path);
    assert_eq!(
        fs::read(&task_path).expect("task file"),
        fixture.old_task_file,
        "the reading task file must match the pre-overwrite bytes"
    );
    assert!(
        fs::read_to_string(&task_path)
            .expect("task file")
            .contains("preserved child"),
        "the preserved child must survive an abort"
    );
    if let Some(archive) = &fixture.plan.frozen_note {
        assert!(
            !fixture.vault.join(&archive.path).exists(),
            "no frozen note may exist after an abort"
        );
    }
    assert_eq!(
        git(&fixture.vault, &["rev-parse", "HEAD"]),
        fixture.old_head,
        "HEAD must stay at the pre-overwrite commit"
    );
    assert_eq!(
        git(
            &fixture.vault,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        ),
        fixture.old_status,
        "the worktree and index must match the pre-overwrite state"
    );
    assert!(
        super::super::recovery::load_intent(&fixture.config)
            .expect("load intent")
            .is_none(),
        "the overwrite intent must be cleared"
    );
}

fn assert_committed_new_state(
    fixture: &ExecuteFixture,
    result: &OverwriteResult,
) {
    assert_ne!(
        fs::read(&fixture.note).expect("note"),
        fixture.old_note,
        "the live note must change"
    );
    assert_ne!(
        fs::read(&fixture.pdf).expect("pdf"),
        fixture.old_pdf,
        "the library PDF must change"
    );
    // The stronger fixture proves each mutation: prose archives, the
    // stale sidecar is gone, the audio extension swaps, and the task
    // title/status edit lands.
    let archive_path = fixture
        .plan
        .frozen_note
        .as_ref()
        .expect("fixture plans a frozen note")
        .path
        .clone();
    let archive_body = fs::read_to_string(fixture.vault.join(&archive_path))
        .expect("frozen note");
    assert!(
        archive_body.contains("Authored paragraph that must freeze."),
        "the archive keeps the authored prose"
    );
    assert!(
        !fixture.vault.join("lib/papers/report.textbundle").exists(),
        "the stale sidecar is removed"
    );
    assert!(
        !fixture.vault.join("lib/papers/report.mp3").exists(),
        "the old companion is removed on extension swap"
    );
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report.m4a"))
            .expect("new audio"),
        fixture.new_audio_bytes,
        "the replacement audio bytes land at the new extension"
    );
    let task_path = fixture.vault.join(&fixture.plan.task.path);
    let task_body = fs::read_to_string(&task_path).expect("task file");
    assert!(
        task_body.contains("preserved child"),
        "the task edit preserves children:\n{task_body}"
    );
    assert!(
        task_body.contains("A Better Report"),
        "the title change lands in the task:\n{task_body}"
    );
    assert_ne!(
        task_body.as_bytes(),
        &fixture.old_task_file,
        "the task file must change"
    );
    assert!(
        fs::read_to_string(&fixture.note)
            .expect("note")
            .contains("A Better Report"),
        "the live note carries the new title"
    );
    let head = git(&fixture.vault, &["rev-parse", "HEAD"]);
    assert_ne!(head, fixture.old_head, "HEAD must advance");
    assert_eq!(head, result.commit_sha, "the result names the new HEAD");
    assert!(
        git(
            &fixture.vault,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        )
        .is_empty(),
        "the committed overwrite leaves a clean worktree"
    );
    assert!(
        super::super::recovery::load_intent(&fixture.config)
            .expect("load intent")
            .is_none(),
        "the overwrite intent must be cleared"
    );
}

fn run_execute(
    fixture: &ExecuteFixture,
    mut vault_sync: impl FnMut(bool) -> Result<(), String>,
) -> Result<OverwriteResult, CommandError> {
    execute_with_sync(
        &fixture.config,
        &fixture.plan,
        &fixture.request,
        fixture.staged.clone(),
        &mut vault_sync,
    )
}

fn refresh_fixture_plan(fixture: &mut ExecuteFixture) {
    fixture.request.dry_run = true;
    fixture.plan = super::super::prepare(
        &fixture.config,
        &fixture.plan.member,
        &fixture.request,
        &fixture.plan.planned_date,
    )
    .unwrap_or_else(|refusal| {
        panic!("prepare fixture overwrite: {}", refusal.message)
    });
    fixture.request.dry_run = false;
    fixture.old_note = fs::read(&fixture.note).expect("refresh old note");
    fixture.old_pdf = fs::read(&fixture.pdf).expect("refresh old PDF");
    fixture.old_task_file =
        fs::read(fixture.vault.join(&fixture.plan.task.path))
            .expect("refresh old task file");
    fixture.old_head = git(&fixture.vault, &["rev-parse", "HEAD"]);
    fixture.old_status = git(
        &fixture.vault,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    );
}

fn seed_live_store(fixture: &mut ExecuteFixture, bytes: &[u8]) -> String {
    let planned = source_store::PlannedSourceStore::for_bytes(
        &fixture.plan.ref_type,
        &fixture.plan.member.stem,
        bytes,
    );
    let dir = fixture.vault.join(&planned.dir_rel);
    fs::create_dir_all(&dir).expect("store dir");
    fs::write(dir.join("source.md"), bytes).expect("source.md");
    fs::write(dir.join("code.json"), "{}\n").expect("code.json");
    let mut note = fs::read_to_string(&fixture.note).expect("note");
    if !note.contains("source_markdown:") {
        // Insert with the other preserved note-local fields, just
        // before the pipeline block, so a dry-run sync still sees
        // the note as in-sync.
        let line = format!("source_markdown: {}\n", planned.pointer);
        note = if let Some(idx) = note.find("source_pdf:") {
            format!("{}{}{}", &note[..idx], line, &note[idx..])
        } else {
            note.replacen("---\n", &format!("---\n{line}"), 1)
        };
        fs::write(&fixture.note, note).expect("write pointer");
    }
    git(&fixture.vault, &["add", "-A"]);
    git(&fixture.vault, &["commit", "-q", "-m", "seed source store"]);
    refresh_fixture_plan(fixture);
    planned.pointer
}

fn meeting_recap(tldr: &str) -> String {
    let notes = crate::native::meetings::MeetingNotes {
        tldr: tldr.to_string(),
        ..Default::default()
    };
    crate::native::meetings::render_recap(
        &notes,
        &crate::native::meetings::RecapMeta {
            date: "2026-11-24".into(),
            span: "14:00–14:30".into(),
            event_link: "[[20261124#^cedar-review]]".into(),
            producer: Some("VoiceQuill".into()),
            event_title: None,
        },
    )
}

fn insert_recap_into_note(note: &str, recap: &str) -> String {
    if let Some(idx) = note.find("## Highlights") {
        let mut out = note[..idx].to_string();
        if !out.ends_with("\n\n") {
            if out.ends_with('\n') {
                out.push('\n');
            } else {
                out.push_str("\n\n");
            }
        }
        out.push_str(recap);
        out.push_str("\n\n");
        out.push_str(&note[idx..]);
        out
    } else {
        format!("{note}\n{recap}\n")
    }
}

fn seed_live_recap(fixture: &mut ExecuteFixture, recap: &str) {
    let note = fs::read_to_string(&fixture.note).expect("note");
    fs::write(&fixture.note, insert_recap_into_note(&note, recap))
        .expect("write recap");
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "seed meeting recap"],
    );
    refresh_fixture_plan(fixture);
}

fn attach_staged_store(
    fixture: &mut ExecuteFixture,
    source_bytes: &[u8],
) -> source_store::StagedStoreFiles {
    let scratch = fixture._temp.path().join("store-scratch");
    let ref_type = fixture.plan.ref_type.clone();
    let stem = fixture.plan.member.stem.clone();
    let pdf_rel = fixture.plan.pdf_path.clone();
    let catalog = super::super::super::code_catalog::CatalogOutcome::Missing;
    let params = source_store::StoreWriteParams {
        ref_type: &ref_type,
        stem: &stem,
        source_bytes,
        route: "markdown",
        origin: "/tmp/report.md".to_string(),
        source_note: None,
        source_note_sha256: None,
        source_note_options: None,
        pdf_rel,
        pdf_sha256: hex::encode(Sha256::digest(b"staged-pdf")),
        catalog: &catalog,
        verified: None,
        audible_snapshot: None,
        video_snapshot: None,
        files: None,
        source_repo: None,
    };
    let staged =
        source_store::stage_store_files(&scratch, params).expect("stage store");
    fixture.request.planned_source_store = Some(staged.planned.clone());
    refresh_fixture_plan(fixture);
    fixture.staged.source_store = Some(staged.clone());
    staged
}

fn annotated_execute_fixture(tag: &str) -> ExecuteFixture {
    let mut fixture = filed_execute_fixture(tag);
    let assets = fixture.vault.join("ref/papers/report.assets/figure.png");
    fs::create_dir_all(assets.parent().expect("assets parent"))
        .expect("assets dir");
    fs::write(&assets, b"archived figure bytes").expect("asset");

    let mut note = fs::read_to_string(&fixture.note).expect("live note");
    note.push_str(
            "\n![[ref/papers/report.assets/figure.png|420]]\n\nQuote stays ^h-execute\n",
        );
    fs::write(&fixture.note, note).expect("annotated note");

    let task_file = fixture.vault.join(&fixture.plan.task.path);
    let task_contents = fs::read_to_string(&task_file).expect("task file");
    let block = fixture
        .plan
        .task
        .block_id
        .as_deref()
        .expect("fixture task block id");
    let task_contents = task_contents.replacen(
        &format!("^{block}"),
        &format!("^{block}\n  - See [[ref/papers/report#^h-execute]]"),
        1,
    );
    fs::write(&task_file, task_contents).expect("inbound task link");
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "add annotated overwrite fixtures"],
    );
    refresh_fixture_plan(&mut fixture);
    assert!(fixture.plan.annotated.is_some());
    if let (Some(frozen), Some(annotated)) =
        (&fixture.plan.frozen_note, &fixture.plan.annotated)
    {
        assert_eq!(
            frozen, &annotated.frozen,
            "authored prose must freeze as the annotated archive"
        );
    }
    fixture
}

fn coordinated_fake_session(
    coordinator: super::super::super::marker_write::FakeCoordinator,
) -> super::super::super::marker_write::MarkerWriteSession {
    let config = crate::native::config::HighlightsConfig::default();
    let mut policy =
        super::super::super::pdf_write_policy::PdfWritePolicy::from_config(
            &config,
        );
    policy.coordinate_pdf_writes = true;
    super::super::super::marker_write::MarkerWriteSession::new(
        policy,
        super::super::super::marker_write::MarkerWriteCoordinator::Fake(
            coordinator,
        ),
    )
}

fn run_annotated_execute(
    fixture: &ExecuteFixture,
    coordinator: super::super::super::marker_write::FakeCoordinator,
) -> (
    Result<OverwriteResult, CommandError>,
    super::super::super::marker_write::FakeCoordinator,
) {
    let observed = coordinator.clone();
    let mut request = fixture.request.clone();
    // The fake coordinator is the test-only platform seam; keep Linux
    // preflight on its preview path while exercising the real executor.
    request.dry_run = true;
    let result = execute_with_sync_and_session(
        &fixture.config,
        &fixture.plan,
        &request,
        fixture.staged.clone(),
        |_| Ok(()),
        coordinated_fake_session(coordinator),
    );
    (result, observed)
}

fn annotated_pdf_endpoints(fixture: &ExecuteFixture) -> (PathBuf, PathBuf) {
    let archive = fixture
        .plan
        .annotated
        .as_ref()
        .expect("annotated")
        .bundle
        .annotated_pdf_path
        .clone();
    (fixture.pdf.clone(), fixture.vault.join(archive))
}

fn forward_move_events(
    from: &Path,
    to: &Path,
) -> Vec<super::super::super::marker_write::FakeMoveEvent> {
    use super::super::super::marker_write::FakeMoveEvent;
    vec![
        FakeMoveEvent::Will(from.to_path_buf(), to.to_path_buf()),
        FakeMoveEvent::Did(from.to_path_buf(), to.to_path_buf()),
    ]
}

fn forward_and_inverse_move_events(
    from: &Path,
    to: &Path,
) -> Vec<super::super::super::marker_write::FakeMoveEvent> {
    use super::super::super::marker_write::FakeMoveEvent;
    vec![
        FakeMoveEvent::Will(from.to_path_buf(), to.to_path_buf()),
        FakeMoveEvent::Did(from.to_path_buf(), to.to_path_buf()),
        FakeMoveEvent::Will(to.to_path_buf(), from.to_path_buf()),
        FakeMoveEvent::Did(to.to_path_buf(), from.to_path_buf()),
    ]
}

#[test]
fn overwrite_commits_when_pre_sync_leaves_selection_unchanged() {
    let fixture = filed_execute_fixture("bob-cli-overwrite-fp-happy");
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("execute: {error}"));
    assert!(!result.push_pending, "a no-op post-sync is not pending");
    assert_committed_new_state(&fixture, &result);
    let subject = git(&fixture.vault, &["log", "-1", "--format=%s"]);
    assert_eq!(subject, "bob ref create: overwrite papers/report");
}

#[test]
fn book_promotion_commits_project_repairs_reference_and_chapter_store_together()
{
    let fixture = book_execute_fixture("bob-cli-overwrite-book-happy");
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("execute promotion: {error}"));
    assert_committed_book_state(&fixture, &result);

    let index = crate::native::ref_library::build_index(
        &crate::native::ref_library::LibraryConfig {
            bob_dir: fixture.config.bob_dir.clone(),
            ref_dir: fixture.config.ref_dir.clone(),
            xlib_dir: fixture.config.xlib_dir.clone(),
        },
    )
    .expect("post-promotion index");
    let outcome = super::super::super::recapture::preflight_for_stem(
        &fixture.config,
        &index.rows,
        "report",
        None,
        None,
        Some(super::super::super::force::ForceMode::Overwrite),
        "A Better Report",
        super::super::super::recapture::StemIdentity::Title("A Better Report"),
    )
    .expect("reselect promoted book");
    let super::super::super::recapture::CaptureOutcome::Overwrite(selected) =
        outcome
    else {
        panic!("expected promoted overwrite selection");
    };
    let mut rerun = fixture.request.clone();
    rerun.dry_run = true;
    let plan = super::super::prepare(
        &fixture.config,
        selected.family.newest(),
        &rerun,
        "2026-10-16",
    )
    .unwrap_or_else(|refusal| {
        panic!("replan promoted book: {}", refusal.message)
    });
    let book = plan
        .book
        .as_ref()
        .expect("rerun reconciles the existing ^prj owner");
    assert!(
        matches!(
            book.mode,
            super::super::book::BookOverwriteMode::ReconcileUntouched
                | super::super::book::BookOverwriteMode::ReconcileProtected
        ),
        "rerun adopts the existing ^prj owner, got {:?}",
        book.mode
    );
    assert_eq!(
        fs::read_dir(&fixture.vault)
            .expect("vault root")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("book_report")
            })
            .count(),
        1,
        "rerunning must not create a second book project",
    );
}

#[test]
fn book_failpoints_after_each_publication_restore_all_paths() {
    const POINTS: &[OverwriteFailpoint] = &[
        OverwriteFailpoint::AfterBookProject,
        OverwriteFailpoint::AfterBookParent,
        OverwriteFailpoint::AfterBookRepairs,
        OverwriteFailpoint::AfterBookStore,
        OverwriteFailpoint::BeforeCommit,
    ];
    for point in POINTS {
        let fixture = book_execute_fixture(&format!(
            "bob-cli-overwrite-book-fp-{point:?}"
        ));
        let _armed = arm(*point);
        let error = run_execute(&fixture, |_| Ok(()))
            .expect_err(&format!("{point:?} must abort"));
        assert!(
            error.to_string().contains("injected failpoint"),
            "{point:?} unexpected error: {error}"
        );
        assert_intact_book_state(&fixture);
    }
}

#[test]
fn book_promotion_retry_recovers_a_crash_after_publication() {
    let fixture = book_execute_fixture("bob-cli-overwrite-book-retry");
    {
        let _armed = arm(OverwriteFailpoint::CrashWithoutRollback);
        let error = run_execute(&fixture, |_| Ok(()))
            .expect_err("simulated crash leaves a durable intent");
        assert_eq!(error.code, Some("injected_crash"));
    }
    assert!(
        super::super::recovery::load_intent(&fixture.config)
            .expect("load pending intent")
            .is_some(),
        "crash recovery has the durable intent"
    );
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("retry after recovery: {error}"));
    assert_committed_book_state(&fixture, &result);
}

#[test]
fn book_commit_report_failure_keeps_the_proved_promotion() {
    let fixture = book_execute_fixture("bob-cli-overwrite-book-commit-report");
    let _armed = arm(OverwriteFailpoint::CommitReportedAsError);
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("commit proof: {error}"));
    assert_committed_book_state(&fixture, &result);
}

fn promoted_book_fixture(tag: &str) -> ExecuteFixture {
    let mut fixture = book_execute_fixture(tag);
    run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("promote book: {error}"));
    restage_book_marker(&mut fixture, "A Better Report", "next");
    refresh_fixture_plan(&mut fixture);
    fixture
}

fn restage_book_marker(
    fixture: &mut ExecuteFixture,
    title: &str,
    status: &str,
) {
    let marker = format!(
            "- status: {status}\n- parent: book_report\n- title: {title}\n- id: report\n- captured: 2026-10-16\n"
        );
    write_marker_pdf(&fixture.staged.private_pdf, &marker);
    fixture.staged.marker.parent = Some("book_report".into());
    fixture.staged.marker.title = title.to_string();
    fixture.staged.marker.status = status.to_string();
}

fn project_chapter_bytes(project: &str) -> String {
    project
        .split_once("## Tasks")
        .map(|(_, tasks)| tasks.to_string())
        .expect("tasks section")
}

#[test]
fn book_execute_identical_rerun_keeps_reference_projection() {
    let fixture = promoted_book_fixture("bob-cli-overwrite-book-identical");
    let project_path = fixture.vault.join("book_report.md");
    let note_path = fixture.vault.join("ref/books/report.md");
    let project_before = fs::read(&project_path).expect("project");
    let note_before = fs::read_to_string(&note_path).expect("note");
    assert!(
        note_before.contains("source_chapters:"),
        "promoted reference keeps its chapter store pointer"
    );
    assert!(
        note_before.contains("[!chapters]"),
        "promoted reference keeps its chapters catalog"
    );
    let book = fixture.plan.book.as_ref().expect("overlay");
    assert_eq!(
        book.mode,
        super::super::book::BookOverwriteMode::ReconcileUntouched
    );
    assert!(
        !book
            .postimages
            .contains_key(Path::new("ref/books/report.md")),
        "identical rerun omits an unchanged reference postimage"
    );
    run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("identical rerun: {error}"));
    assert_eq!(
        fs::read(&project_path).expect("project after"),
        project_before,
        "identical rerun stays byte-stable on the project"
    );
    let note_after = fs::read_to_string(&note_path).expect("note after");
    assert!(
        note_after.contains("source_chapters:"),
        "identical rerun keeps the chapter store pointer: {note_after}"
    );
    assert!(
        note_after.contains("[!chapters]"),
        "identical rerun keeps the chapters catalog: {note_after}"
    );
    assert!(
        note_after.contains("parent: \"[[book_report]]\""),
        "identical rerun keeps the project parent: {note_after}"
    );
    assert!(
        note_after.contains("![[book_report#^prj]]"),
        "identical rerun keeps the project embed: {note_after}"
    );
}

#[test]
fn book_execute_explicit_owner_status_on_untouched_reconciliation() {
    let mut fixture =
        promoted_book_fixture("bob-cli-overwrite-book-owner-status");
    let project_path = fixture.vault.join("book_report.md");
    let before = fs::read_to_string(&project_path).expect("project");
    let chapters_before = project_chapter_bytes(&before);
    fixture.request.explicit_status = Some("read".into());
    restage_book_marker(&mut fixture, "A Better Report", "read");
    refresh_fixture_plan(&mut fixture);
    let book = fixture.plan.book.as_ref().expect("overlay");
    assert_eq!(
        book.mode,
        super::super::book::BookOverwriteMode::ReconcileProtected
    );
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("explicit status: {error}"));
    assert_eq!(result.task_mark, 'x');
    let after = fs::read_to_string(&project_path).expect("finished");
    let owner = after
        .lines()
        .find(|line| line.contains("^prj"))
        .expect("owner");
    assert!(
        owner.starts_with("- [x] "),
        "explicit -s read finishes the owner: {owner}"
    );
    assert_eq!(project_chapter_bytes(&after), chapters_before);
}

#[test]
fn book_execute_reopens_a_terminal_owner() {
    let mut fixture = promoted_book_fixture("bob-cli-overwrite-book-reopen");
    fixture.request.explicit_status = Some("read".into());
    restage_book_marker(&mut fixture, "A Better Report", "read");
    refresh_fixture_plan(&mut fixture);
    run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("finish owner: {error}"));
    fixture.request.explicit_status = Some("ready".into());
    restage_book_marker(&mut fixture, "A Better Report", "ready");
    refresh_fixture_plan(&mut fixture);
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("reopen owner: {error}"));
    assert_eq!(result.task_mark, ' ');
    let owner = fs::read_to_string(fixture.vault.join("book_report.md"))
        .expect("project")
        .lines()
        .find(|line| line.contains("^prj"))
        .expect("owner")
        .to_string();
    assert!(
        owner.starts_with("- [ ] "),
        "-s ready reopens a finished owner: {owner}"
    );
}

#[test]
fn book_execute_title_change_keeps_protected_chapters() {
    let mut fixture = promoted_book_fixture("bob-cli-overwrite-book-title");
    let project_path = fixture.vault.join("book_report.md");
    let before = fs::read_to_string(&project_path).expect("project");
    let progressed = before.replacen("- [ ] Chapter 1", "- [x] Chapter 1", 1);
    fs::write(&project_path, &progressed).expect("progress chapter");
    // A read chapter derives `wip`; Highlights sync converges the note
    // and marker before overwrite accepts the reference as in sync.
    super::super::super::sync::sync_pdf(
        &fixture.config,
        &fixture.pdf,
        SyncOptions {
            dry_run: false,
            write_pdf: true,
            prefer: None,
            ignore_unannotated_sidecar: false,
            book_birth: None,
            birth_minute: None,
        },
    )
    .expect("sync chapter progress");
    assert!(
        fs::read_to_string(&fixture.note)
            .expect("synced note")
            .contains("\nstatus: wip\n"),
        "a read chapter makes the promoted book wip"
    );
    git(&fixture.vault, &["add", "-A"]);
    git(&fixture.vault, &["commit", "-q", "-m", "progress chapter"]);
    fixture.request.explicit_title = Some("Even Better Report".into());
    // Without `-s`, staging stamps the chapter-derived status
    // (`stamp_status`), which a read chapter makes `wip`.
    fixture.request.explicit_status = None;
    restage_book_marker(&mut fixture, "Even Better Report", "wip");
    refresh_fixture_plan(&mut fixture);
    assert_eq!(fixture.plan.status, "wip", "book status follows chapters");
    let book = fixture.plan.book.as_ref().expect("overlay");
    assert_eq!(
        book.mode,
        super::super::book::BookOverwriteMode::ReconcileProtected
    );
    run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("title overwrite: {error}"));
    let after = fs::read_to_string(&project_path).expect("retitled");
    assert!(
        after.contains("[[ref/books/report|Even Better Report]]"),
        "owner alias follows the replacement title: {after}"
    );
    assert_eq!(
        project_chapter_bytes(&after),
        project_chapter_bytes(&progressed)
    );
}

#[test]
fn book_presync_chapter_consumer_refuses_with_preimage_changed() {
    let mut fixture =
        promoted_book_fixture("bob-cli-overwrite-book-presync-ch");
    fixture.request.book_birth = Some(
        crate::native::books::BookBirthRequest::authored(
            "Chapter 1\nRenamed Ending\n",
        )
        .expect("retitle"),
    );
    refresh_fixture_plan(&mut fixture);
    let book = fixture.plan.book.as_ref().expect("overlay");
    assert_eq!(
        book.mode,
        super::super::book::BookOverwriteMode::ReconcileUntouched,
        "retitle without consumers replaces chapters"
    );
    let project_path = fixture.vault.join("book_report.md");
    let before = fs::read(&project_path).expect("project bytes");
    let consumer = fixture.vault.join("chapter-consumer.md");
    let error = run_execute(&fixture, |pre| {
        if pre {
            fs::write(&consumer, "# Consumer\n\nSee [[book_report#^ch-02]].\n")
                .map_err(|error| error.to_string())?;
            git(&fixture.vault, &["add", "chapter-consumer.md"]);
            git(
                &fixture.vault,
                &["commit", "-q", "-m", "late chapter consumer"],
            );
        }
        Ok(())
    })
    .expect_err("a newly linked chapter must invalidate the plan");
    assert_eq!(
        error.code,
        Some("preimage_changed"),
        "unexpected pre-sync refusal: {error}"
    );
    assert_eq!(
        fs::read(&project_path).expect("unchanged project"),
        before,
        "invalidated retitle publishes no chapter rewrite"
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

#[test]
fn newly_dirty_inbound_book_note_refuses_before_publication() {
    let fixture = book_execute_fixture("bob-cli-overwrite-book-dirty");
    let scratch = fixture.vault.join("scratch.md");
    let before = fs::read(&scratch).expect("scratch preimage");
    fs::write(&scratch, "# Scratch\n\nnew [[sase#^ref-report]]\n")
        .expect("dirty inbound note");
    let error = run_execute(&fixture, |_| Ok(()))
        .expect_err("a dirty inbound note must refuse");
    assert!(
        matches!(error.code, Some("dirty_paths" | "preimage_changed")),
        "unexpected dirty-path refusal: {error}"
    );
    fs::write(&scratch, before).expect("restore scratch fixture");
    assert_intact_book_state(&fixture);
}

#[test]
fn pre_sync_change_to_a_book_input_invalidates_the_plan() {
    let fixture = book_execute_fixture("bob-cli-overwrite-book-presync");
    let scratch = fixture.vault.join("scratch.md");
    let mut presync_head = None;
    let error = run_execute(&fixture, |pre| {
        if pre {
            fs::write(
                &scratch,
                "# Scratch\n\npre-sync edit [[sase#^ref-report]]\n",
            )
            .map_err(|error| error.to_string())?;
            git(&fixture.vault, &["add", "scratch.md"]);
            git(&fixture.vault, &["commit", "-q", "-m", "late inbound edit"]);
            presync_head = Some(git(&fixture.vault, &["rev-parse", "HEAD"]));
        }
        Ok(())
    })
    .expect_err("a changed pre-sync input must invalidate the plan");
    assert!(
        matches!(error.code, Some("preimage_changed" | "dirty_paths")),
        "unexpected pre-sync refusal: {error}"
    );
    assert_eq!(
        git(&fixture.vault, &["rev-parse", "HEAD"]),
        presync_head.expect("pre-sync commit"),
        "only the pre-sync change remains committed",
    );
    assert!(
        !fixture.vault.join("book_report.md").exists(),
        "invalidated plan publishes no project",
    );
    assert!(
        !fixture
            .plan
            .book
            .as_ref()
            .and_then(|book| book.chapters_pointer.as_deref())
            .is_some_and(|pointer| fixture.vault.join(pointer).exists()),
        "invalidated plan publishes no chapter store",
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none(),);
}

#[test]
fn annotated_overwrite_moves_bundle_and_merges_task_link_edit_once() {
    use std::os::unix::fs::MetadataExt;

    let fixture = annotated_execute_fixture("bob-cli-overwrite-annotated");
    let annotated = fixture.plan.annotated.as_ref().expect("annotated");
    let archive_note = annotated.bundle.note_path.clone();
    let archive_pdf = annotated.bundle.annotated_pdf_path.clone();
    let archive_assets = annotated.bundle.assets_path.clone();
    let old_pdf_identity =
        fs::metadata(&fixture.pdf).expect("old PDF metadata");
    let old_pdf = fixture.old_pdf.clone();
    let old_assets =
        fs::read(fixture.vault.join("ref/papers/report.assets/figure.png"))
            .expect("old asset");
    let fake = super::super::super::marker_write::FakeCoordinator::grant(
        std::time::Duration::from_millis(17),
    );
    let (result, observed) = run_annotated_execute(&fixture, fake);
    let result = result.unwrap_or_else(|error| panic!("execute: {error}"));

    assert_eq!(observed.call_count(), 1, "one outer PDF accessor");
    let (live_pdf, archive_pdf_abs) = annotated_pdf_endpoints(&fixture);
    assert_eq!(
        observed.move_events(),
        forward_move_events(&live_pdf, &archive_pdf_abs),
        "one forward notification pair"
    );
    assert_eq!(result.archive.as_deref(), Some(archive_note.as_str()));
    let retained_pdf = fixture.vault.join(&archive_pdf);
    assert_eq!(fs::read(&retained_pdf).expect("archived PDF"), old_pdf);
    assert_eq!(
        fs::read(fixture.vault.join(&archive_assets).join("figure.png"))
            .expect("archived asset"),
        old_assets
    );
    assert!(
        !fixture.vault.join("ref/papers/report.assets").exists(),
        "the live assets directory moved"
    );
    assert!(fixture.pdf.is_file(), "the replacement PDF is live");
    #[cfg(unix)]
    {
        let archived_pdf_identity =
            fs::metadata(&retained_pdf).expect("archived PDF metadata");
        assert_eq!(old_pdf_identity.dev(), archived_pdf_identity.dev());
        assert_eq!(old_pdf_identity.ino(), archived_pdf_identity.ino());
    }

    let frozen = fs::read_to_string(fixture.vault.join(&archive_note))
        .expect("frozen annotated note");
    assert!(frozen.contains("Quote stays ^h-execute"));
    assert!(frozen.contains(&format!("![[{archive_assets}/figure.png|420]]")));
    assert!(frozen.contains("annotated_pdf:"));
    assert!(frozen.contains(&archive_pdf));
    assert!(frozen.contains("annotated_pdf_sha256:"));

    let task = fs::read_to_string(fixture.vault.join(&fixture.plan.task.path))
        .expect("updated reading task");
    let archived_target = archive_note.trim_end_matches(".md");
    assert!(task.contains(&format!("[[{archived_target}#^h-execute]]")));
    assert!(task.contains("A Better Report"));
    assert!(task.contains("preserved child"));

    let live_note = fs::read_to_string(&fixture.note).expect("live note");
    assert!(live_note.contains(&format!(
        "[[{}|replaced 2026-10-16",
        archive_note.trim_end_matches(".md")
    )));
    assert!(live_note.contains("replaced 2026-10-16 · 0 highlights"));
    assert_eq!(
        git(
            &fixture.vault,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        ),
        "",
        "the scoped commit includes the archive bundle and rewritten links"
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

#[test]
fn task_edit_and_verification_match_the_exact_reading_block_id() {
    let mut fixture =
        annotated_execute_fixture("bob-cli-overwrite-exact-task-id");
    let task_file = fixture.vault.join(&fixture.plan.task.path);
    let block = fixture
        .plan
        .task
        .block_id
        .clone()
        .expect("reading-task block id");
    assert_eq!(block, "ref-report");
    let contents = fs::read_to_string(&task_file).expect("task file");
    let lines = contents.lines().collect::<Vec<_>>();
    let task_index = lines
        .iter()
        .position(|line| line_has_exact_block_id(line, &block))
        .expect("exact reading task line");
    let mut lines = lines.into_iter().map(str::to_string).collect::<Vec<_>>();
    lines.splice(
        task_index..task_index,
        [
            "- [ ] #task Similar name v2 ^ref-report-v2".to_string(),
            "- [ ] #task Similar name two ^ref-report-two".to_string(),
        ],
    );
    fs::write(&task_file, lines.join("\n") + "\n").expect("insert decoy tasks");
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "add similar task ids"],
    );
    refresh_fixture_plan(&mut fixture);

    grant_and_overwrite(&fixture);
    let after = fs::read_to_string(&task_file).expect("task after");
    assert!(after.contains("- [ ] #task Similar name v2 ^ref-report-v2"));
    assert!(after.contains("- [ ] #task Similar name two ^ref-report-two"));
    assert!(after.contains(&format!("^{block}")));
    assert!(after.contains("A Better Report"));
    assert_eq!(
        after
            .lines()
            .filter(|line| line_has_exact_block_id(line, &block))
            .count(),
        1,
        "only the exact reading task remains matched"
    );
}

#[test]
fn annotated_coordination_hold_writes_nothing_and_has_retry_hint() {
    let fixture = annotated_execute_fixture("bob-cli-overwrite-annotated-hold");
    let annotated = fixture.plan.annotated.as_ref().expect("annotated");
    let fake = super::super::super::marker_write::FakeCoordinator::hold(
        std::time::Duration::from_secs(2),
    );
    let (result, observed) = run_annotated_execute(&fixture, fake);
    let error = result.expect_err("held coordinated write");
    assert_eq!(error.code, Some("coordination_timeout"));
    assert!(error.message.contains("close it in Highlights and retry"));
    assert_eq!(observed.call_count(), 1);
    assert_eq!(
        fs::read(&fixture.note).expect("live note"),
        fixture.old_note
    );
    assert_eq!(fs::read(&fixture.pdf).expect("live PDF"), fixture.old_pdf);
    assert!(
        !fixture.vault.join(&annotated.bundle.note_path).exists()
            && !fixture
                .vault
                .join(&annotated.bundle.annotated_pdf_path)
                .exists()
            && !fixture.vault.join(&annotated.bundle.assets_path).exists()
    );
    assert_eq!(
        git(
            &fixture.vault,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        ),
        fixture.old_status
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

#[test]
fn coordinated_save_aborts_safely_then_retry_archives_saved_pdf() {
    let mut fixture =
        annotated_execute_fixture("bob-cli-overwrite-annotated-save");
    let mut saved_pdf = fixture.old_pdf.clone();
    saved_pdf.extend_from_slice(b"\n% presenter saved new annotations\n");
    let fake =
        super::super::super::marker_write::FakeCoordinator::grant_after_save(
            std::time::Duration::from_millis(11),
            saved_pdf.clone(),
        );
    let (result, observed) = run_annotated_execute(&fixture, fake);
    let error = result.expect_err("changed preimage abort");
    assert_eq!(error.code, Some("preimage_changed"));
    assert!(error
        .message
        .contains("Run bob ref scan -w to commit the save"));
    assert_eq!(observed.call_count(), 1);
    assert!(
        observed.move_events().is_empty(),
        "a presenter save after preflight must refuse before any move: {:?}",
        observed.move_events()
    );
    assert_eq!(fs::read(&fixture.pdf).expect("presenter save"), saved_pdf);
    assert_eq!(
        fs::read(&fixture.note).expect("live note"),
        fixture.old_note
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());

    super::super::super::sync::sync_pdf(
        &fixture.config,
        &fixture.pdf,
        SyncOptions {
            dry_run: false,
            write_pdf: false,
            prefer: None,
            ignore_unannotated_sidecar: false,
            book_birth: None,
            birth_minute: None,
        },
    )
    .expect("sync presenter save before retry");
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "sync presenter save"],
    );
    fixture.old_pdf = saved_pdf.clone();
    refresh_fixture_plan(&mut fixture);
    let fake = super::super::super::marker_write::FakeCoordinator::grant(
        std::time::Duration::ZERO,
    );
    let (result, observed) = run_annotated_execute(&fixture, fake);
    let result = result.unwrap_or_else(|error| panic!("retry: {error}"));
    assert_eq!(observed.call_count(), 1);
    let archive_pdf = fixture
        .plan
        .annotated
        .as_ref()
        .expect("annotated retry plan")
        .bundle
        .annotated_pdf_path
        .clone();
    assert_eq!(
        fs::read(fixture.vault.join(archive_pdf)).expect("saved archive"),
        saved_pdf
    );
    assert_eq!(
        result.commit_sha,
        git(&fixture.vault, &["rev-parse", "HEAD"])
    );
}

#[test]
fn changed_marker_during_coordination_is_a_specific_hold() {
    let fixture =
        annotated_execute_fixture("bob-cli-overwrite-annotated-marker");
    let changed = fixture._temp.path().join("changed-marker.pdf");
    write_marker_pdf(&changed, STAGED_MARKER);
    let fake =
        super::super::super::marker_write::FakeCoordinator::grant_after_save(
            std::time::Duration::ZERO,
            fs::read(&changed).expect("changed marker PDF"),
        );
    let (result, observed) = run_annotated_execute(&fixture, fake);
    let error = result.expect_err("changed marker abort");
    assert_eq!(error.code, Some("marker_changed"));
    assert!(error.message.contains("close it in Highlights and retry"));
    assert_eq!(observed.call_count(), 1);
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

#[test]
fn failed_annotated_transaction_reverses_the_pdf_move_inside_accessor() {
    let fixture =
        annotated_execute_fixture("bob-cli-overwrite-annotated-rollback");
    let archive = fixture
        .plan
        .annotated
        .as_ref()
        .expect("annotated")
        .bundle
        .clone();
    let _armed = arm(OverwriteFailpoint::AfterArchivePdf);
    let fake = super::super::super::marker_write::FakeCoordinator::grant(
        std::time::Duration::ZERO,
    );
    let (result, observed) = run_annotated_execute(&fixture, fake);
    let error = result.expect_err("injected post-move failure");
    assert!(error.message.contains("rolled back"), "{error}");
    assert_eq!(observed.call_count(), 1);
    let (live_pdf, archive_pdf) = annotated_pdf_endpoints(&fixture);
    assert_eq!(
        observed.move_events(),
        forward_and_inverse_move_events(&live_pdf, &archive_pdf),
        "rollback inverts the notified PDF move inside the same accessor"
    );
    assert_eq!(
        fs::read(&fixture.pdf).expect("restored PDF"),
        fixture.old_pdf
    );
    assert!(
        !fixture.vault.join(&archive.note_path).exists()
            && !fixture.vault.join(&archive.annotated_pdf_path).exists()
            && !fixture.vault.join(&archive.assets_path).exists()
    );
    assert_eq!(
        git(
            &fixture.vault,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        ),
        fixture.old_status
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

#[test]
fn annotated_failpoint_sweep_restores_bundle_links_and_clears_intent() {
    const POINTS: &[OverwriteFailpoint] = &[
        OverwriteFailpoint::AfterStagingValidation,
        OverwriteFailpoint::AfterIntentPersistence,
        OverwriteFailpoint::FailedNewFileWrite,
        OverwriteFailpoint::AfterFrozenNote,
        OverwriteFailpoint::AfterSidecarRemoval,
        OverwriteFailpoint::AfterArchivePdf,
        OverwriteFailpoint::AfterAssets,
        OverwriteFailpoint::AfterAudio,
        OverwriteFailpoint::AfterPdf,
        OverwriteFailpoint::AfterNote,
        OverwriteFailpoint::AfterTaskEdit,
        OverwriteFailpoint::AfterSyncWrite,
        OverwriteFailpoint::ForcedVerificationFailure,
        OverwriteFailpoint::BeforeCommit,
    ];
    for point in POINTS {
        let fixture = annotated_execute_fixture(&format!(
            "bob-cli-overwrite-annotated-fp-{point:?}"
        ));
        let _armed = arm(*point);
        let fake = super::super::super::marker_write::FakeCoordinator::grant(
            std::time::Duration::ZERO,
        );
        let (result, observed) = run_annotated_execute(&fixture, fake);
        let error = result.expect_err(&format!("{point:?} must abort"));
        assert!(
            error.to_string().contains("injected failpoint")
                || error.to_string().contains("injected partial write failure")
                || error.code == Some("injected_failpoint"),
            "{point:?} unexpected error: {error}"
        );
        assert_intact_annotated_state(&fixture);
        let (live_pdf, archive_pdf) = annotated_pdf_endpoints(&fixture);
        match point {
            OverwriteFailpoint::AfterStagingValidation => {
                assert_eq!(observed.call_count(), 0, "{point:?}");
                assert!(observed.move_events().is_empty(), "{point:?}");
            }
            OverwriteFailpoint::AfterIntentPersistence
            | OverwriteFailpoint::FailedNewFileWrite
            | OverwriteFailpoint::AfterFrozenNote
            | OverwriteFailpoint::AfterSidecarRemoval => {
                assert_eq!(observed.call_count(), 1, "{point:?}");
                assert!(
                    observed.move_events().is_empty(),
                    "{point:?} must not notify a move: {:?}",
                    observed.move_events()
                );
            }
            _ => {
                assert_eq!(observed.call_count(), 1, "{point:?}");
                assert_eq!(
                    observed.move_events(),
                    forward_and_inverse_move_events(&live_pdf, &archive_pdf),
                    "{point:?}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn annotated_overwrite_rollback_keeps_vault_relative_paths_through_symlinked_parent(
) {
    use std::os::unix::fs::symlink;

    let mut fixture =
        annotated_execute_fixture("bob-cli-overwrite-symlink-parent");
    let actual_parent = fixture._temp.path().join("actual-parent");
    fs::create_dir_all(&actual_parent).expect("actual parent");
    let actual_vault = actual_parent.join("vault");
    fs::rename(&fixture.vault, &actual_vault).expect("move vault");
    let alias_parent = fixture._temp.path().join("vault-parent-link");
    symlink(&actual_parent, &alias_parent).expect("symlink parent");
    let alias_vault = alias_parent.join("vault");
    // Overwrite only runs against the `BOB_DIR` vault, which moved.
    let _bob_dir = crate::native::env::TestEnvGuard::set(&[(
        "BOB_DIR",
        Some(alias_vault.as_os_str()),
    )]);
    fixture.vault = alias_vault.clone();
    fixture.note = alias_vault.join("ref/papers/report.md");
    fixture.pdf = alias_vault.join("lib/papers/report.pdf");
    fixture.config = Config::for_vault(&alias_vault);
    refresh_fixture_plan(&mut fixture);

    let _armed = arm(OverwriteFailpoint::CrashWithoutRollback);
    let fake = super::super::super::marker_write::FakeCoordinator::grant(
        std::time::Duration::ZERO,
    );
    let (result, _) = run_annotated_execute(&fixture, fake);
    let error = result.expect_err("injected crash");
    assert_eq!(error.code, Some("injected_crash"));
    drop(_armed);
    let intent = super::super::recovery::load_intent(&fixture.config)
        .expect("load symlink-vault intent")
        .expect("crashed transaction intent");
    for path in intent.touched.iter().chain(&intent.created) {
        assert!(
            !Path::new(path).is_absolute(),
            "intent path stays vault-relative: {path}"
        );
    }
    for step in &intent.moves {
        for path in [&step.source, &step.dest] {
            assert!(!Path::new(path).is_absolute(), "move path: {path}");
        }
        for file in &step.files {
            assert!(
                !Path::new(&file.rel).is_absolute(),
                "asset path: {}",
                file.rel
            );
        }
    }
    for write in &intent.writes {
        assert!(
            !Path::new(&write.path).is_absolute(),
            "write path: {}",
            write.path
        );
    }
    let annotated = fixture.plan.annotated.as_ref().expect("annotated plan");
    for preimage in &fixture.plan.bundle_preimages {
        assert!(
            !Path::new(&preimage.path).is_absolute(),
            "preimage path: {}",
            preimage.path
        );
    }
    for preimage in &annotated.preimages {
        assert!(
            !Path::new(&preimage.path).is_absolute(),
            "annotated preimage path: {}",
            preimage.path
        );
    }
    assert!(
        annotated
            .live_assets_path
            .as_deref()
            .is_some_and(|path| !Path::new(path).is_absolute()),
        "assets_relative stays vault-relative"
    );
    super::super::recovery::recover_with_locks_held(
        &fixture.config,
        &ob::child_env(),
        false,
    )
    .expect("rollback symlink-vault transaction");
    assert_intact_annotated_state(&fixture);
}

#[test]
fn older_archive_save_survives_failed_second_overwrite_rollback() {
    let (fixture, first_archive_pdf) = second_annotated_overwrite_fixture(
        "bob-cli-overwrite-older-save-rollback",
    );
    let original_archive =
        fs::read(fixture.vault.join(&first_archive_pdf)).expect("archive");
    let _armed = arm(OverwriteFailpoint::LateHistorySaveBeforeRollback);
    let fake = super::super::super::marker_write::FakeCoordinator::grant(
        std::time::Duration::ZERO,
    );
    let (result, _) = run_annotated_execute(&fixture, fake);
    let error = result.expect_err("late history save failpoint");
    assert!(
        error.to_string().contains("LateHistorySaveBeforeRollback"),
        "unexpected failure before failpoint: {error}"
    );
    assert_eq!(
        fs::read(fixture.vault.join(&first_archive_pdf))
            .expect("older archive after rollback"),
        [original_archive, b"\nlate older archive save\n".to_vec()].concat(),
        "rollback never restores an older archive from HEAD"
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
    assert_eq!(
        fs::read(&fixture.note).expect("live note"),
        fixture.old_note
    );
    assert_eq!(fs::read(&fixture.pdf).expect("live PDF"), fixture.old_pdf);
}

#[test]
fn older_archive_save_survives_second_overwrite_crash_recovery() {
    let (fixture, first_archive_pdf) = second_annotated_overwrite_fixture(
        "bob-cli-overwrite-older-save-crash",
    );
    let original_archive =
        fs::read(fixture.vault.join(&first_archive_pdf)).expect("archive");
    let _armed = arm(OverwriteFailpoint::CrashAfterLateHistorySave);
    let fake = super::super::super::marker_write::FakeCoordinator::grant(
        std::time::Duration::ZERO,
    );
    let (result, _) = run_annotated_execute(&fixture, fake);
    let error = result.expect_err("injected crash");
    assert_eq!(
        error.code,
        Some("injected_crash"),
        "unexpected failure before failpoint: {error}"
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_some());
    drop(_armed);

    super::super::recovery::recover_with_locks_held(
        &fixture.config,
        &ob::child_env(),
        false,
    )
    .expect("recover second overwrite");
    assert_eq!(
        fs::read(fixture.vault.join(&first_archive_pdf))
            .expect("older archive after recovery"),
        [original_archive, b"\nlate older archive save\n".to_vec()].concat(),
        "crash recovery leaves the older archive byte-for-byte as saved"
    );
    assert_eq!(
        fs::read(&fixture.note).expect("live note"),
        fixture.old_note
    );
    assert_eq!(fs::read(&fixture.pdf).expect("live PDF"), fixture.old_pdf);
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

#[test]
fn failpoints_that_abort_before_commit_restore_the_old_state() {
    const POINTS: &[OverwriteFailpoint] = &[
        OverwriteFailpoint::AfterStagingValidation,
        OverwriteFailpoint::AfterIntentPersistence,
        OverwriteFailpoint::AfterFrozenNote,
        OverwriteFailpoint::AfterSidecarRemoval,
        OverwriteFailpoint::AfterAudio,
        OverwriteFailpoint::AfterPdf,
        OverwriteFailpoint::AfterNote,
        OverwriteFailpoint::AfterTaskEdit,
        OverwriteFailpoint::AfterSyncWrite,
        OverwriteFailpoint::ForcedVerificationFailure,
        OverwriteFailpoint::BeforeCommit,
    ];
    for point in POINTS {
        let fixture =
            filed_execute_fixture(&format!("bob-cli-overwrite-fp-{point:?}"));
        let _armed = arm(*point);
        let error = run_execute(&fixture, |_| Ok(()))
            .expect_err(&format!("{point:?} must abort"));
        assert!(
            error.to_string().contains("injected failpoint")
                || error.code == Some("injected_failpoint"),
            "{point:?} unexpected error: {error}"
        );
        assert_intact_old_state(&fixture);
    }
}

#[test]
fn overwrite_repoints_source_markdown_and_keeps_frozen_pointer() {
    let mut fixture = filed_execute_fixture("bob-cli-overwrite-store-repoint");
    let old_bytes = b"# Old saved markdown\n";
    let old_pointer = seed_live_store(&mut fixture, old_bytes);
    let new_bytes = b"# Replacement saved markdown\n";
    let staged = attach_staged_store(&mut fixture, new_bytes);
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("execute: {error}"));
    assert_committed_new_state(&fixture, &result);
    let live = fs::read_to_string(&fixture.note).expect("live note");
    assert!(
        live.contains(&format!("source_markdown: {}", staged.planned.pointer)),
        "live note must repoint:\n{live}"
    );
    assert!(
        !live.contains(&format!("source_markdown: {old_pointer}")),
        "live note must drop the old pointer:\n{live}"
    );
    let archive = fixture
        .plan
        .frozen_note
        .as_ref()
        .expect("fixture plans a frozen note");
    let frozen = fs::read_to_string(fixture.vault.join(&archive.path))
        .expect("frozen note");
    assert!(
        frozen.contains(&format!("source_markdown: {old_pointer}")),
        "frozen note keeps the old pointer:\n{frozen}"
    );
    assert!(
        fixture.vault.join(&old_pointer).is_file(),
        "old store stays as history"
    );
    assert!(
        fixture.vault.join(&staged.planned.source_rel).is_file(),
        "new store is installed"
    );
}

#[test]
fn after_note_failpoint_removes_new_store_and_restores_pointer() {
    let mut fixture = filed_execute_fixture("bob-cli-overwrite-store-rollback");
    let old_bytes = b"# Old saved markdown\n";
    let old_pointer = seed_live_store(&mut fixture, old_bytes);
    let new_bytes = b"# Replacement saved markdown\n";
    let staged = attach_staged_store(&mut fixture, new_bytes);
    let _armed = arm(OverwriteFailpoint::AfterNote);
    let error = run_execute(&fixture, |_| Ok(()))
        .expect_err("injected failpoint must abort");
    assert!(
        error.to_string().contains("injected failpoint")
            || error.code == Some("injected_failpoint"),
        "unexpected error: {error}"
    );
    assert_intact_old_state(&fixture);
    let live = fs::read_to_string(&fixture.note).expect("live note");
    assert!(
        live.contains(&format!("source_markdown: {old_pointer}")),
        "rollback restores the old pointer:\n{live}"
    );
    assert!(
        fixture.vault.join(&old_pointer).is_file(),
        "old store survives rollback"
    );
    assert!(
        !fixture.vault.join(&staged.planned.source_rel).exists(),
        "new store must be removed on rollback"
    );
}

#[test]
fn unrelated_staged_and_dirty_files_survive_abort() {
    let fixture = filed_execute_fixture("bob-cli-overwrite-fp-unrelated");
    // An unrelated staged file and an unrelated dirty change must
    // survive a rollback that restores only the transaction paths.
    let staged_path = fixture.vault.join("unrelated-staged.md");
    fs::write(&staged_path, "staged\n").expect("staged");
    git(&fixture.vault, &["add", "unrelated-staged.md"]);
    let dirty_path = fixture.vault.join("unrelated-dirty.md");
    fs::write(&dirty_path, "dirty\n").expect("dirty");
    let status_before = git(
        &fixture.vault,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    );
    assert!(
        status_before.contains("unrelated-staged.md")
            && status_before.contains("unrelated-dirty.md"),
        "unrelated files are staged/dirty:\n{status_before}"
    );
    let _armed = arm(OverwriteFailpoint::AfterPdf);
    let error = run_execute(&fixture, |_| Ok(()))
        .expect_err("injected failpoint must abort");
    assert!(
        error.to_string().contains("injected failpoint")
            || error.code == Some("injected_failpoint"),
        "unexpected error: {error}"
    );
    assert_eq!(
        fs::read(&staged_path).expect("staged"),
        b"staged\n",
        "staged unrelated file survives"
    );
    assert_eq!(
        fs::read(&dirty_path).expect("dirty"),
        b"dirty\n",
        "dirty unrelated file survives"
    );
    assert_eq!(
        git(
            &fixture.vault,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        ),
        status_before,
        "rollback leaves unrelated staged/dirty state untouched"
    );
    // The transaction paths themselves still roll back.
    assert_eq!(fs::read(&fixture.note).expect("note"), fixture.old_note,);
    assert_eq!(fs::read(&fixture.pdf).expect("pdf"), fixture.old_pdf);
}

#[test]
fn crash_without_rollback_is_recovered_to_the_old_state() {
    let fixture = filed_execute_fixture("bob-cli-overwrite-fp-crash");
    let _armed = arm(OverwriteFailpoint::CrashWithoutRollback);
    let error = run_execute(&fixture, |_| Ok(())).expect_err("injected crash");
    assert_eq!(error.code, Some("injected_crash"));
    assert_ne!(
        fs::read(&fixture.note).expect("note"),
        fixture.old_note,
        "the crash leaves half-applied files"
    );
    assert!(
        super::super::recovery::load_intent(&fixture.config)
            .expect("load intent")
            .is_some(),
        "the crash keeps the intent"
    );
    drop(_armed);
    let notice = super::super::recovery::recover_with_locks_held(
        &fixture.config,
        &ob::child_env(),
        false,
    )
    .expect("recover crashed overwrite");
    assert_eq!(
        notice.as_deref(),
        Some("recovered: rolled back an interrupted overwrite of report")
    );
    assert_intact_old_state(&fixture);
}

#[test]
fn commit_reported_as_error_keeps_the_commit() {
    let fixture = filed_execute_fixture("bob-cli-overwrite-fp-commit-err");
    let _armed = arm(OverwriteFailpoint::CommitReportedAsError);
    let result = run_execute(&fixture, |_| Ok(())).unwrap_or_else(|error| {
        panic!("commit-reported-as-error must keep the commit: {error}")
    });
    assert!(!result.push_pending);
    assert_committed_new_state(&fixture, &result);
}

#[test]
fn post_sync_failure_keeps_the_commit_and_sets_push_pending() {
    let fixture = filed_execute_fixture("bob-cli-overwrite-fp-post-sync");
    let _armed = arm(OverwriteFailpoint::PostSyncFailure);
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("post-sync: {error}"));
    assert!(
        result.push_pending,
        "a post-sync failure reports push-pending"
    );
    assert_committed_new_state(&fixture, &result);
}

#[test]
fn pre_sync_byte_change_aborts_with_preimage_changed() {
    let fixture = filed_execute_fixture("bob-cli-overwrite-fp-preimage");
    let note = fixture.note.clone();
    let vault = fixture.vault.clone();
    let error = run_execute(&fixture, |pre| {
        if pre {
            let mut body = fs::read_to_string(&note).expect("note");
            body.push_str("\nmutated after pre-sync\n");
            fs::write(&note, body).expect("mutate");
            git(&vault, &["add", "-A"]);
            git(
                &vault,
                &["commit", "-q", "-m", "pre-sync pulled a newer note"],
            );
        }
        Ok(())
    })
    .expect_err("preimage must change");
    assert_eq!(error.code, Some("preimage_changed"), "{error}");
    assert!(
        fs::read_to_string(&fixture.note)
            .expect("note")
            .contains("mutated after pre-sync"),
        "overwrite must not roll back the pulled pre-sync commit"
    );
    let subject = git(&fixture.vault, &["log", "-1", "--format=%s"]);
    assert_eq!(subject, "pre-sync pulled a newer note");
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

#[test]
fn pre_sync_later_reading_aborts_default_selection() {
    let fixture = filed_execute_fixture("bob-cli-overwrite-fp-later");
    let vault = fixture.vault.clone();
    let pdf = fixture.pdf.clone();
    let error = run_execute(&fixture, |pre| {
            if pre {
                fs::copy(&pdf, vault.join("lib/papers/report__v2.pdf"))
                    .expect("later pdf");
                fs::write(
                    vault.join("ref/papers/report__v2.md"),
                    "---\nid: report__v2\ntitle: Report\nearlier:\n  - \"[[ref/papers/report]]\"\nsource_pdf: lib/papers/report__v2.pdf\n---\n",
                )
                .expect("later note");
                git(&vault, &["add", "-A"]);
                git(
                    &vault,
                    &[
                        "commit",
                        "-q",
                        "-m",
                        "pre-sync pulled a later reading",
                    ],
                );
            }
            Ok(())
        })
        .expect_err("later reading must retarget default selection");
    assert_eq!(error.code, Some("preimage_changed"), "{error}");
    assert_eq!(
        fs::read(&fixture.note).expect("note"),
        fixture.old_note,
        "overwrite must not rewrite the now-older reading"
    );
    let subject = git(&fixture.vault, &["log", "-1", "--format=%s"]);
    assert_eq!(subject, "pre-sync pulled a later reading");
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

#[test]
fn named_member_still_selected_after_pre_sync() {
    let mut fixture = filed_execute_fixture("bob-cli-overwrite-fp-named");
    fixture.request.name = Some("report".into());
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("named execute: {error}"));
    assert_committed_new_state(&fixture, &result);
}

#[test]
fn named_member_missing_after_pre_sync_aborts() {
    let mut fixture = filed_execute_fixture("bob-cli-overwrite-fp-named-gone");
    fixture.request.name = Some("report".into());
    let note = fixture.note.clone();
    let error = run_execute(&fixture, |pre| {
        if pre {
            fs::remove_file(&note).expect("remove named member");
        }
        Ok(())
    })
    .expect_err("missing named member");
    assert_eq!(error.code, Some("preimage_changed"));
    fs::write(&fixture.note, &fixture.old_note).expect("restore note");
    assert_eq!(
        git(&fixture.vault, &["rev-parse", "HEAD"]),
        fixture.old_head
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

#[test]
fn meeting_recap_stays_off_frozen_history_and_reseeds_when_owned() {
    let mut fixture = filed_execute_fixture("bob-cli-overwrite-meeting-recap");
    let old = meeting_recap("old owned recap");
    let next = meeting_recap("replacement owned recap");
    seed_live_recap(&mut fixture, &old);
    fixture.request.meeting_recap = Some(next.clone());
    fixture.request.producer = Some("bob ref meet".into());
    refresh_fixture_plan(&mut fixture);
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("execute: {error}"));
    assert_committed_new_state(&fixture, &result);
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    let live = fs::read_to_string(&fixture.note).expect("live note");
    assert!(
        live.contains("replacement owned recap"),
        "owned recap reseeds:\n{live}"
    );
    assert!(
        !live.contains("old owned recap"),
        "old owned recap must leave the live note:\n{live}"
    );
    let archive = fixture
        .plan
        .frozen_note
        .as_ref()
        .expect("authored prose still freezes");
    let frozen = fs::read_to_string(fixture.vault.join(&archive.path))
        .expect("frozen note");
    assert!(
        frozen.contains("Authored paragraph that must freeze."),
        "unrelated authored prose still archives:\n{frozen}"
    );
    assert!(
        !frozen.contains("bob:meeting-recap:begin"),
        "meeting recap must stay off ref_history:\n{frozen}"
    );
    assert!(
        !frozen.contains("old owned recap"),
        "old recap must not migrate into the archive:\n{frozen}"
    );
    let subject = git(&fixture.vault, &["log", "-1", "--format=%s"]);
    assert_eq!(subject, "bob ref meet: overwrite papers/report");
}

#[test]
fn meeting_recap_without_request_still_freezes_as_authored_prose() {
    let mut fixture = filed_execute_fixture("bob-cli-overwrite-recap-freeze");
    let old = meeting_recap("generic recap that freezes");
    seed_live_recap(&mut fixture, &old);
    assert!(fixture.request.meeting_recap.is_none());
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("execute: {error}"));
    assert_committed_new_state(&fixture, &result);
    let archive = fixture
        .plan
        .frozen_note
        .as_ref()
        .expect("recap counts as authored without meeting_recap");
    let frozen = fs::read_to_string(fixture.vault.join(&archive.path))
        .expect("frozen note");
    assert!(
        frozen.contains("generic recap that freezes"),
        "create overwrite still archives recap-like prose:\n{frozen}"
    );
    let live = fs::read_to_string(&fixture.note).expect("live note");
    assert!(
        !live.contains("generic recap that freezes"),
        "fresh skeleton does not keep the unmanaged recap:\n{live}"
    );
}

#[test]
fn edited_meeting_recap_is_preserved_with_warning() {
    let mut fixture = filed_execute_fixture("bob-cli-overwrite-edited-recap");
    let old = meeting_recap("old owned recap");
    let next = meeting_recap("replacement owned recap");
    seed_live_recap(&mut fixture, &old);
    let mut edited = fs::read_to_string(&fixture.note).expect("note");
    let inner = edited.find(" -->\n").expect("owned recap begin marker");
    edited.insert_str(inner + 5, "edited ");
    fs::write(&fixture.note, edited).expect("edit recap");
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "edit meeting recap"],
    );
    fixture.request.meeting_recap = Some(next);
    refresh_fixture_plan(&mut fixture);
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("execute: {error}"));
    assert_committed_new_state(&fixture, &result);
    assert_eq!(
        result.warnings,
        vec![crate::native::meetings::EDITED_RECAP_WARNING.to_string()]
    );
    let live = fs::read_to_string(&fixture.note).expect("live note");
    assert!(live.contains("edited "), "edited recap bytes stay:\n{live}");
    assert!(
        live.contains("old owned recap"),
        "edited recap keeps its inner text:\n{live}"
    );
    assert!(
        !live.contains("replacement owned recap"),
        "replacement must not clobber an edited recap:\n{live}"
    );
    let archive = fixture
        .plan
        .frozen_note
        .as_ref()
        .expect("authored prose still freezes");
    let frozen = fs::read_to_string(fixture.vault.join(&archive.path))
        .expect("frozen note");
    assert!(
        !frozen.contains("bob:meeting-recap:begin"),
        "edited recap stays off ref_history:\n{frozen}"
    );
}

#[test]
fn malformed_meeting_recap_is_not_deleted() {
    let mut fixture =
        filed_execute_fixture("bob-cli-overwrite-malformed-recap");
    let next = meeting_recap("replacement owned recap");
    let note = fs::read_to_string(&fixture.note).expect("note");
    let malformed = insert_recap_into_note(
            &note,
            "<!-- bob:meeting-recap:begin v1 broken -->\nuser prose that must stay\n<!-- bob:meeting-recap:end -->",
        );
    fs::write(&fixture.note, malformed).expect("write malformed recap");
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "seed malformed recap"],
    );
    fixture.request.meeting_recap = Some(next);
    refresh_fixture_plan(&mut fixture);
    let result = run_execute(&fixture, |_| Ok(()))
        .unwrap_or_else(|error| panic!("execute: {error}"));
    assert_committed_new_state(&fixture, &result);
    assert_eq!(
        result.warnings,
        vec![crate::native::meetings::EDITED_RECAP_WARNING.to_string()]
    );
    let live = fs::read_to_string(&fixture.note).expect("live note");
    assert!(
        live.contains("user prose that must stay"),
        "malformed recap must not authorize deletion:\n{live}"
    );
}

#[test]
fn after_note_failpoint_rolls_back_meeting_recap() {
    let mut fixture = filed_execute_fixture("bob-cli-overwrite-recap-rollback");
    let old = meeting_recap("old owned recap");
    let next = meeting_recap("replacement owned recap");
    seed_live_recap(&mut fixture, &old);
    fixture.request.meeting_recap = Some(next);
    refresh_fixture_plan(&mut fixture);
    let _armed = arm(OverwriteFailpoint::AfterNote);
    let error = run_execute(&fixture, |_| Ok(()))
        .expect_err("injected failpoint must abort");
    assert!(
        error.to_string().contains("injected failpoint")
            || error.code == Some("injected_failpoint"),
        "unexpected error: {error}"
    );
    assert_intact_old_state(&fixture);
    let live = fs::read_to_string(&fixture.note).expect("live note");
    assert!(
        live.contains("old owned recap"),
        "rollback restores the preimage recap:\n{live}"
    );
    assert!(
        !live.contains("replacement owned recap"),
        "replacement recap must not survive rollback:\n{live}"
    );
}

#[test]
fn recap_preimage_change_aborts_before_write() {
    let mut fixture = filed_execute_fixture("bob-cli-overwrite-recap-preimage");
    let old = meeting_recap("old owned recap");
    let next = meeting_recap("replacement owned recap");
    seed_live_recap(&mut fixture, &old);
    fixture.request.meeting_recap = Some(next);
    refresh_fixture_plan(&mut fixture);
    let note = fixture.note.clone();
    let vault = fixture.vault.clone();
    let error = run_execute(&fixture, |pre| {
        if pre {
            let mut body = fs::read_to_string(&note).expect("note");
            body.push_str("\nmutated after pre-sync\n");
            fs::write(&note, body).expect("mutate");
            git(&vault, &["add", "-A"]);
            git(
                &vault,
                &["commit", "-q", "-m", "pre-sync pulled a newer recap"],
            );
        }
        Ok(())
    })
    .expect_err("preimage must change");
    assert_eq!(error.code, Some("preimage_changed"), "{error}");
    let live = fs::read_to_string(&fixture.note).expect("note");
    assert!(
        live.contains("mutated after pre-sync"),
        "overwrite must not roll back the pulled pre-sync commit"
    );
    assert!(
        live.contains("old owned recap"),
        "preimage recap stays on the pulled note:\n{live}"
    );
    assert!(super::super::recovery::load_intent(&fixture.config)
        .expect("load intent")
        .is_none());
}

const IDENTITY_SIDECAR: &str = "\
## Page 1

> Stable quote for identity.

- #task Follow up on the quote.
";

const SECOND_STAGED_MARKER: &str = concat!(
    "- status: next\n",
    "- parent: sase\n",
    "- title: A Better Report\n",
    "- id: report\n",
    "- captured: 2026-10-17\n",
);

fn plant_identity_sidecar(fixture: &ExecuteFixture) {
    fs::write(fixture.vault.join("lib/papers/report.md"), IDENTITY_SIDECAR)
        .expect("identity sidecar");
}

fn sync_fixture_pdf(fixture: &ExecuteFixture) {
    super::super::super::sync::sync_pdf(
        &fixture.config,
        &fixture.pdf,
        SyncOptions {
            dry_run: false,
            write_pdf: false,
            prefer: None,
            ignore_unannotated_sidecar: false,
            book_birth: None,
            birth_minute: None,
        },
    )
    .unwrap_or_else(|error| panic!("sync identity sidecar: {error}"));
}

fn highlights_count_from_note(note: &Path) -> Option<u64> {
    fs::read_to_string(note).ok().and_then(|contents| {
        contents.lines().find_map(|line| {
            line.strip_prefix("highlights_count:")
                .and_then(|value| value.trim().parse().ok())
        })
    })
}

fn first_highlight_id(contents: &str) -> String {
    contents
        .split_whitespace()
        .find_map(|token| {
            token.strip_prefix('^').and_then(|id| {
                (id.starts_with("h-") && id.len() == 14).then(|| id.to_string())
            })
        })
        .expect("highlight block id")
}

fn follow_up_lines(parent: &str) -> Vec<String> {
    parent
        .lines()
        .filter(|line| line.contains("Follow up on the quote"))
        .map(str::to_string)
        .collect()
}

fn processed_id(line: &str) -> String {
    line.split("[h::")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .expect("processed id")
        .to_string()
}

fn library_row_paths(fixture: &ExecuteFixture) -> Vec<String> {
    crate::native::ref_library::build_index(
        &crate::native::ref_library::LibraryConfig {
            bob_dir: fixture.config.bob_dir.clone(),
            ref_dir: fixture.config.ref_dir.clone(),
            xlib_dir: fixture.config.xlib_dir.clone(),
        },
    )
    .expect("index")
    .rows
    .into_iter()
    .map(|row| row.path)
    .collect()
}

fn processed_annotation_execute_fixture(tag: &str) -> ExecuteFixture {
    let mut fixture = filed_execute_fixture(tag);
    fixture.request.replacement_audio_path = None;
    fixture.staged.audio = None;
    plant_identity_sidecar(&fixture);
    sync_fixture_pdf(&fixture);
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "plant processed annotation"],
    );
    fixture.plan.member.highlights = highlights_count_from_note(&fixture.note);
    refresh_fixture_plan(&mut fixture);
    assert!(fixture.plan.annotated.is_some());
    assert!(
        fixture.plan.highlights >= 1,
        "processed annotation must report a real highlight count, got {}",
        fixture.plan.highlights
    );
    fixture
}

fn grant_and_overwrite(fixture: &ExecuteFixture) -> OverwriteResult {
    let fake = super::super::super::marker_write::FakeCoordinator::grant(
        std::time::Duration::ZERO,
    );
    let (result, observed) = run_annotated_execute(fixture, fake);
    let result = result.unwrap_or_else(|error| panic!("execute: {error}"));
    assert_eq!(observed.call_count(), 1, "one outer PDF accessor");
    result
}

fn assert_intact_annotated_state(fixture: &ExecuteFixture) {
    assert_intact_old_state(fixture);
    let annotated = fixture.plan.annotated.as_ref().expect("annotated");
    let live_assets = annotated
        .live_assets_path
        .as_deref()
        .expect("fixture assets path");
    for file in &annotated.asset_manifest {
        let path = fixture.vault.join(live_assets).join(&file.rel);
        let bytes = fs::read(&path).expect("restored asset");
        assert_eq!(
            super::super::sha256(&bytes),
            file.sha256,
            "asset bytes restore exactly at {}",
            path.display()
        );
    }
    for path in [
        &annotated.bundle.note_path,
        &annotated.bundle.annotated_pdf_path,
        &annotated.bundle.assets_path,
    ] {
        assert!(
            !fixture.vault.join(path).exists(),
            "current archive bundle path is absent after rollback: {path}"
        );
    }
}

fn second_annotated_overwrite_fixture(tag: &str) -> (ExecuteFixture, String) {
    let mut fixture = annotated_execute_fixture(tag);
    let first_archive_pdf = fixture
        .plan
        .annotated
        .as_ref()
        .expect("first annotated plan")
        .bundle
        .annotated_pdf_path
        .clone();
    grant_and_overwrite(&fixture);
    write_marker_pdf(&fixture.staged.private_pdf, SECOND_STAGED_MARKER);
    fixture.staged.marker.captured = Some("2026-10-17".into());
    fs::create_dir_all(fixture.vault.join("ref/papers/report.assets"))
        .expect("second assets directory");
    fs::write(
        fixture.vault.join("ref/papers/report.assets/revision.png"),
        b"second annotation asset",
    )
    .expect("second asset");
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "add second annotation"],
    );
    refresh_fixture_plan(&mut fixture);
    assert_eq!(
        fixture
            .plan
            .annotated
            .as_ref()
            .expect("second annotated plan")
            .history
            .len(),
        1,
        "second overwrite fingerprints the older archive"
    );
    (fixture, first_archive_pdf)
}

#[test]
fn processed_highlight_identity_survives_overwrite_and_rescan() {
    let fixture =
        processed_annotation_execute_fixture("bob-cli-overwrite-h-identity");
    let live_before = fs::read_to_string(&fixture.note).expect("live note");
    let highlight_id = first_highlight_id(&live_before);
    let parent_before =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    let follows = follow_up_lines(&parent_before);
    assert_eq!(follows.len(), 1, "one follow-up before overwrite");
    let processed = processed_id(&follows[0]);
    let task_before =
        fs::read_to_string(fixture.vault.join(&fixture.plan.task.path))
            .expect("reading task");
    let block = fixture
        .plan
        .task
        .block_id
        .clone()
        .expect("reading-task block id");

    let result = grant_and_overwrite(&fixture);
    let archive = fixture
        .plan
        .annotated
        .as_ref()
        .expect("annotated")
        .bundle
        .note_path
        .clone();
    let frozen =
        fs::read_to_string(fixture.vault.join(&archive)).expect("archive");
    assert!(
        frozen.contains(&format!("^{highlight_id}")),
        "frozen note keeps the processed highlight id:\n{frozen}"
    );
    assert!(
        !frozen.contains("#task #ref") && !frozen.contains("^ref"),
        "archive must not grow a reading tracker:\n{frozen}"
    );
    let open_tasks = frozen
        .lines()
        .filter(|line| {
            ref_tasks::task_mark(line).is_some_and(ref_tasks::is_open_mark)
        })
        .collect::<Vec<_>>();
    assert!(
            open_tasks.is_empty(),
            "frozen note must have no open task lines outside the neutralized banner; found {open_tasks:?}:\n{frozen}"
        );
    let count = fixture.plan.highlights;
    let count_label = if count == 1 {
        "1 highlight".to_string()
    } else {
        format!("{count} highlights")
    };
    let live = fs::read_to_string(&fixture.note).expect("live after");
    assert!(
        live.contains(&format!("replaced 2026-10-16 · {count_label}")),
        "live lineage must use the real highlight count:\n{live}"
    );
    assert_eq!(result.highlights, count);
    let paths = library_row_paths(&fixture);
    assert!(
        paths.iter().all(|path| !path.contains("ref_history/")),
        "archives must not appear as library rows:\n{paths:?}"
    );

    plant_identity_sidecar(&fixture);
    sync_fixture_pdf(&fixture);
    let live_again = fs::read_to_string(&fixture.note).expect("rescan");
    assert_eq!(
            first_highlight_id(&live_again),
            highlight_id,
            "re-highlighting the same passage must keep ^{highlight_id}:\n{live_again}"
        );
    let parent_after =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    let follows_after = follow_up_lines(&parent_after);
    assert_eq!(
        follows_after.len(),
        1,
        "rescan must not mint a duplicate follow-up:\n{parent_after}"
    );
    assert_eq!(
        processed_id(&follows_after[0]),
        processed,
        "processed [h::] id must survive:\n{}",
        follows_after[0]
    );
    let task_after =
        fs::read_to_string(fixture.vault.join(&fixture.plan.task.path))
            .expect("reading task after");
    assert!(
        task_after.contains(&format!("^{block}")),
        "reading-task identity must stay:\n{task_after}"
    );
    assert_eq!(
        task_after
            .lines()
            .filter(|line| line.contains(&format!("^{block}")))
            .count(),
        task_before
            .lines()
            .filter(|line| line.contains(&format!("^{block}")))
            .count()
    );
}

#[test]
fn two_annotated_overwrites_keep_newest_first_archives_and_task() {
    let mut fixture =
        processed_annotation_execute_fixture("bob-cli-overwrite-ann-twice");
    let block = fixture
        .plan
        .task
        .block_id
        .clone()
        .expect("reading-task block id");
    let first = grant_and_overwrite(&fixture);
    let first_archive = first.archive.clone().expect("first archive");

    plant_identity_sidecar(&fixture);
    sync_fixture_pdf(&fixture);
    git(&fixture.vault, &["add", "-A"]);
    git(
        &fixture.vault,
        &["commit", "-q", "-m", "re-annotate for second overwrite"],
    );
    write_marker_pdf(&fixture.staged.private_pdf, SECOND_STAGED_MARKER);
    fixture.staged.marker.captured = Some("2026-10-17".into());
    fixture.plan.member.highlights = highlights_count_from_note(&fixture.note);
    refresh_fixture_plan(&mut fixture);
    assert!(fixture.plan.annotated.is_some());
    let second = grant_and_overwrite(&fixture);
    let second_archive = second.archive.clone().expect("second archive");
    assert_ne!(first_archive, second_archive);
    assert!(
        fixture.vault.join(&first_archive).is_file()
            && fixture.vault.join(&second_archive).is_file(),
        "both annotated archives remain"
    );
    let live = fs::read_to_string(&fixture.note).expect("live");
    let newest = format!("{}|", second_archive.trim_end_matches(".md"));
    let older = format!("{}|", first_archive.trim_end_matches(".md"));
    let first_pos = live.find(&newest).expect("newest archive");
    let second_pos = live.find(&older).expect("older archive");
    assert!(first_pos < second_pos, "newest archive is first:\n{live}");
    let parent =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    assert_eq!(
        parent
            .lines()
            .filter(|line| line.contains(&format!("^{block}")))
            .count(),
        1,
        "exactly one reading task remains:\n{parent}"
    );
    let paths = library_row_paths(&fixture);
    assert!(
        paths.iter().all(|path| !path.contains("ref_history/")),
        "neither archive is a library row:\n{paths:?}"
    );
}
