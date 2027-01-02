use super::super::sha256;
use super::*;
use crate::native::books::BookBirthRequest;
use crate::native::env::TestEnvGuard;
use crate::native::task_dependencies::format::format_dependency_line;
use crate::native::task_relations::format::format_links_line;
use std::ffi::OsStr;
use std::time::{SystemTime, UNIX_EPOCH};

const AREA: &str = "---\ntype: \"[[area]]\"\n---\n\n# GTD\n";
const REF_NOTE: &str = "---\ntitle: Ideas\nparent: \"[[gtd]]\"\nstatus: wip\nref_type: books\ntype: \"[[ref]]\"\n---\n\n# Ideas\n\n![[gtd#^ref-ideas]]\n\n## Highlights\n\n<!-- highlights:begin -->\n\n<!-- highlights:end -->\n";

fn temp_vault(name: &str) -> (tempfile::TempDir, Config) {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let temp = tempfile::Builder::new()
        .prefix(&format!("bob-book-overlay-{name}-{nonce}-"))
        .tempdir()
        .expect("temp");
    let vault = temp.path().to_path_buf();
    fs::create_dir_all(vault.join("ref/books")).expect("ref");
    fs::create_dir_all(vault.join("lib/books")).expect("lib");
    let config = Config::for_vault(&vault);
    (temp, config)
}

fn write(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent");
    }
    fs::write(path, contents).expect("write");
}

fn authored() -> BookBirthRequest {
    BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("outline")
}

fn request_with(birth: BookBirthRequest) -> OverwriteRequest {
    let mut request = OverwriteRequest::default();
    request.book_birth = Some(birth);
    request
}

fn fingerprint(path: &str, contents: &str, block_id: &str) -> TaskFingerprint {
    let lines: Vec<&str> = contents.lines().collect();
    let needle = format!("^{block_id}");
    let line_index = lines
        .iter()
        .position(|line| line.contains(&needle))
        .unwrap_or_else(|| panic!("missing {needle} in {path}"));
    let mark = task_mark(strip_blockquote_prefix(lines[line_index]))
        .expect("task mark");
    let end = task_subtree_end(&lines, line_index);
    let segments: Vec<&str> = contents.split_inclusive('\n').collect();
    let subtree = segments[line_index..end].concat();
    TaskFingerprint {
        path: path.to_string(),
        block_id: Some(block_id.to_string()),
        line_index,
        mark,
        line: lines[line_index].to_string(),
        subtree_sha256: sha256(subtree.as_bytes()),
        subtree,
        file_sha256: sha256(contents.as_bytes()),
    }
}

fn gtd_parent(extra_after_task: &str, extra_siblings: &str) -> String {
    let links = format_links_line("\t", &[("[[#^other]]".into(), None)]);
    let outgoing_dep = format_dependency_line("\t", &["[[#^other]]".into()]);
    let inbound_dep = format_dependency_line("\t", &["[[#^ref-ideas]]".into()]);
    format!(
            "{AREA}\n\
             - [ ] #task #ref [[ref/books/ideas|Ideas]] [created::2026-01-01] [fresh::2026-01-02] [priority:: high] ^ref-ideas\n\
             {links}\n\
             {outgoing_dep}\n\
             \t- 2026-01-03 09:00: started the preface\n\
             {extra_after_task}\
             - [ ] related note ^other\n\
             - [ ] follow-up that depends on the reading\n\
             {inbound_dep}\n\
             {extra_siblings}"
        )
}

fn seed_classic(config: &Config, parent: &str) {
    write(&config.bob_dir.join("gtd.md"), parent);
    write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
    write(
            &config.bob_dir.join("scratch.md"),
            "# Scratch\n\n- 2026-01-03: see [[gtd#^ref-ideas]] in log\n\n```\nliteral [[gtd#^ref-ideas]]\n```\n",
        );
    write(
        &config.bob_dir.join("2026-01-03.md"),
        "# 2026-01-03\n\n- [ ] [[gtd#^ref-ideas]] Ideas\n",
    );
}

fn plan_for(
    config: &Config,
    birth: BookBirthRequest,
) -> Result<Option<BookOverwriteOverlay>, OverwriteRefusal> {
    let parent = fs::read_to_string(config.bob_dir.join("gtd.md")).unwrap();
    let note =
        fs::read_to_string(config.bob_dir.join("ref/books/ideas.md")).unwrap();
    let task = fingerprint("gtd.md", &parent, "ref-ideas");
    let request = request_with(birth);
    plan_overlay(
        config,
        &OverlayInput {
            stem: "ideas",
            title: "Ideas",
            existing_title: "Ideas",
            ref_type: "books",
            note_path: "ref/books/ideas.md",
            note_contents: &note,
            task: &task,
            status: "ready",
            planned_date: "2026-01-03",
        },
        &request,
    )
}

fn snapshot_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    fn walk(dir: &Path, root: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, files);
            } else if path.is_file() {
                let rel = path.strip_prefix(root).unwrap().to_path_buf();
                files.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    walk(root, root, &mut files);
    files
}

fn live_mentions_old_owner(contents: &str) -> bool {
    let lines: Vec<&str> = contents.lines().collect();
    let fenced = crate::native::markdown::fenced_lines(&lines, 0..lines.len());
    lines.iter().enumerate().any(|(index, line)| {
        if fenced.contains(&index) {
            return false;
        }
        line.contains("gtd#^ref-ideas")
            || line.contains("gtd__ref-ideas")
            || (line.contains("^ref-ideas") && !line.contains("literal"))
    })
}

#[test]
fn classic_promotion_repairs_complete_postimages() {
    let (_temp, config) = temp_vault("happy");
    seed_classic(&config, &gtd_parent("", ""));
    let before = snapshot_files(&config.bob_dir);
    let overlay = plan_for(&config, authored())
        .expect("plan")
        .expect("classic overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ClassicPromotion);
    assert_eq!(overlay.source_owner, "gtd#^ref-ideas");
    assert_eq!(overlay.final_owner, "book_ideas#^prj");
    assert!(overlay
        .created_paths
        .contains(&PathBuf::from("book_ideas.md")));
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("dest postimage");
    assert!(
        dest.contains("Read [[ref/books/ideas|Ideas]]!")
            && dest.contains("#task #prj #ref")
            && dest.contains("^prj")
            && dest.contains("[created::2026-01-01]")
            && dest.contains("[fresh::2026-01-02]")
            && dest.contains("started the preface")
            && dest.contains("#hide")
            && dest.contains("## Tasks")
            && dest.contains("Chapter 1"),
        "{dest}"
    );
    let dest_lines: Vec<&str> = dest.split_inclusive('\n').collect();
    let owner = dest_lines
        .iter()
        .position(|line| {
            crate::native::collect_done::trailing_block_id_in_line(line)
                .as_deref()
                == Some("prj")
        })
        .expect("prj owner");
    let published =
        dest_lines[owner..task_subtree_end(&dest_lines, owner)].concat();
    assert_eq!(overlay.expected_subtree, published);
    let parent = overlay
        .postimages
        .get(Path::new("gtd.md"))
        .expect("parent postimage");
    assert!(
        !parent.contains("^ref-ideas") && parent.contains("book_ideas"),
        "{parent}"
    );
    let note = overlay
        .postimages
        .get(Path::new("ref/books/ideas.md"))
        .expect("ref postimage");
    assert!(
        note.contains("parent: \"[[book_ideas]]\"")
            && note.contains("![[book_ideas#^prj]]")
            && note.contains("## Chapters")
            && note.contains("source_chapters:"),
        "{note}"
    );
    let daily = overlay
        .postimages
        .get(Path::new("2026-01-03.md"))
        .expect("daily postimage");
    assert!(daily.contains("[[book_ideas#^prj]]"), "{daily}");
    let scratch = overlay
        .postimages
        .get(Path::new("scratch.md"))
        .expect("scratch postimage");
    assert!(
        scratch.contains("[[book_ideas#^prj]]")
            && scratch.contains("literal [[gtd#^ref-ideas]]"),
        "{scratch}"
    );
    for (path, contents) in &overlay.postimages {
        assert!(
            !live_mentions_old_owner(contents),
            "live old owner left in {}",
            path.display()
        );
    }
    assert_eq!(snapshot_files(&config.bob_dir), before);
    assert!(overlay.warnings.is_empty(), "{:?}", overlay.warnings);
}

#[test]
fn empty_automatic_outline_fail_opens_with_one_warning() {
    let (_temp, config) = temp_vault("empty");
    seed_classic(&config, &gtd_parent("", ""));
    let overlay = plan_for(&config, BookBirthRequest::Automatic)
        .expect("plan")
        .expect("overlay");
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("dest");
    assert!(dest.contains("^prj") && !dest.contains("#hide"), "{dest}");
    assert_eq!(overlay.warnings.len(), 1);
    assert!(
        overlay.warnings[0].contains("no confident chapter source"),
        "{:?}",
        overlay.warnings
    );
}

#[test]
fn whole_book_on_classic_keeps_existing_path() {
    let (_temp, config) = temp_vault("whole-classic");
    seed_classic(&config, &gtd_parent("", ""));
    let overlay = plan_for(&config, BookBirthRequest::WholeBook).expect("plan");
    assert!(overlay.is_none());
}

#[test]
fn whole_book_on_chapter_project_teaches() {
    let (_temp, config) = temp_vault("whole-prj");
    write(&config.bob_dir.join("gtd.md"), AREA);
    write(
            &config.bob_dir.join("book_ideas.md"),
            "---\ntype: \"[[project]]\"\nparent: \"[[gtd]]\"\n---\n\n- [ ] #task #prj #ref [[ref/books/ideas|Ideas]] ^prj\n",
        );
    write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
    let dest =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let note =
        fs::read_to_string(config.bob_dir.join("ref/books/ideas.md")).unwrap();
    let task = fingerprint("book_ideas.md", &dest, "prj");
    let error = plan_overlay(
        &config,
        &OverlayInput {
            stem: "ideas",
            title: "Ideas",
            existing_title: "Ideas",
            ref_type: "books",
            note_path: "ref/books/ideas.md",
            note_contents: &note,
            task: &task,
            status: "ready",
            planned_date: "2026-01-03",
        },
        &request_with(BookBirthRequest::WholeBook),
    )
    .expect_err("teaching refusal");
    assert_eq!(error.code, "whole_book_conversion");
    assert!(
        error.message.contains("chaptered book project"),
        "{}",
        error.message
    );
}

#[test]
fn matching_book_without_whole_book_reconciles_protected() {
    let (_temp, config) = temp_vault("match");
    write(&config.bob_dir.join("gtd.md"), AREA);
    write(
            &config.bob_dir.join("book_ideas.md"),
            "---\ntype: \"[[project]]\"\nparent: \"[[gtd]]\"\n---\n\n- [ ] #task #prj #ref [[ref/books/ideas|Ideas]] ^prj\n",
        );
    write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
    let dest =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let note =
        fs::read_to_string(config.bob_dir.join("ref/books/ideas.md")).unwrap();
    let task = fingerprint("book_ideas.md", &dest, "prj");
    let overlay = plan_overlay(
        &config,
        &OverlayInput {
            stem: "ideas",
            title: "Ideas",
            existing_title: "Ideas",
            ref_type: "books",
            note_path: "ref/books/ideas.md",
            note_contents: &note,
            task: &task,
            status: "ready",
            planned_date: "2026-01-03",
        },
        &request_with(BookBirthRequest::Automatic),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(
            overlay.mode,
            BookOverwriteMode::ReconcileProtected,
            "an empty owner with no confident outline preserves instead of deferring"
        );
    assert!(
        overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
        "protected reconciliation keeps the project byte-identical"
    );
}

#[test]
fn occupied_destination_refuses() {
    let (_temp, config) = temp_vault("collide");
    seed_classic(&config, &gtd_parent("", ""));
    write(
            &config.bob_dir.join("book_ideas.md"),
            "---\ntype: \"[[project]]\"\nparent: \"[[gtd]]\"\n---\n\n- [ ] #task #prj finish the other book ^prj\n",
        );
    let error = plan_for(&config, authored()).expect_err("collision");
    assert_eq!(error.code, "parent_mismatch");
    assert!(
        error.message.contains("already occupied"),
        "{}",
        error.message
    );
}

#[test]
fn terminal_parent_refuses() {
    let (_temp, config) = temp_vault("terminal-parent");
    write(
            &config.bob_dir.join("done_home.md"),
            "---\ntype: \"[[project]]\"\nstatus: done\n---\n\n- [x] #task #prj done home ^prj\n",
        );
    let parent = concat!(
            "---\ntype: \"[[project]]\"\nstatus: done\n---\n\n",
            "- [ ] #task #ref [[ref/books/ideas|Ideas]] [created::2026-01-01] ^ref-ideas\n",
        );
    write(&config.bob_dir.join("gtd.md"), parent);
    write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
    let error = plan_for(&config, authored()).expect_err("terminal parent");
    assert_eq!(error.code, "parent_mismatch");
}

#[test]
fn blocked_and_terminal_owners_keep_their_marks() {
    let (_temp, config) = temp_vault("marks");
    let blocked =
        gtd_parent("", "").replace("- [ ] #task #ref", "- [?] #task #ref");
    seed_classic(&config, &blocked);
    let overlay = plan_for(&config, authored())
        .expect("plan")
        .expect("overlay");
    let dest = overlay.postimages.get(Path::new("book_ideas.md")).unwrap();
    assert!(
        dest.lines()
            .any(|line| line.contains("- [?]") && line.contains("^prj")),
        "{dest}"
    );

    let (_temp, config) = temp_vault("terminal-owner");
    let terminal =
        gtd_parent("", "").replace("- [ ] #task #ref", "- [x] #task #ref");
    seed_classic(&config, &terminal);
    let parent = fs::read_to_string(config.bob_dir.join("gtd.md")).unwrap();
    let note =
        fs::read_to_string(config.bob_dir.join("ref/books/ideas.md")).unwrap();
    let task = fingerprint("gtd.md", &parent, "ref-ideas");
    let overlay = plan_overlay(
        &config,
        &OverlayInput {
            stem: "ideas",
            title: "Ideas",
            existing_title: "Ideas",
            ref_type: "books",
            note_path: "ref/books/ideas.md",
            note_contents: &note,
            task: &task,
            status: "read",
            planned_date: "2026-01-03",
        },
        &request_with(authored()),
    )
    .expect("plan")
    .expect("overlay");
    let dest = overlay.postimages.get(Path::new("book_ideas.md")).unwrap();
    assert!(
        dest.lines()
            .any(|line| line.contains("- [x]") && line.contains("^prj")),
        "{dest}"
    );
}

#[test]
fn multiple_claimants_refuse() {
    let (_temp, config) = temp_vault("multi");
    seed_classic(
        &config,
        &gtd_parent(
            "",
            "- [ ] #task #ref [[ref/books/ideas|Ideas]] ^ref-ideas-two\n",
        ),
    );
    let error = plan_for(&config, authored()).expect_err("multiple");
    assert_eq!(error.code, "multiple_open_ref_tasks");
}

#[test]
fn prepare_includes_overlay_paths_in_preimages() {
    use crate::native::highlights_ref::recapture;
    use lopdf::{dictionary, Document, Object, Stream};

    let temp = tempfile::Builder::new()
        .prefix("bob-book-overlay-prepare-")
        .tempdir()
        .expect("temp");
    let vault = temp.path().join("vault");
    let state = temp.path().join("state");
    let config_home = temp.path().join("config");
    let home = temp.path().join("home");
    let lock = temp.path().join("bob_sync.lock");
    fs::create_dir_all(vault.join("lib/books")).expect("lib");
    fs::create_dir_all(vault.join("ref/books")).expect("ref");
    fs::create_dir_all(vault.join("xlib")).expect("xlib");
    fs::create_dir_all(&state).expect("state");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&config_home).expect("config");
    write(
        &vault.join("gtd.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# GTD\n",
    );

    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let marker = "- status: wip\n- parent: gtd\n- title: Ideas\n";
    let annot_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Text",
        "Rect" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(24),
            Object::Integer(24),
        ],
        "Contents" => super::super::super::marker::pdf_text_string(marker),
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
    let pdf = vault.join("lib/books/ideas.pdf");
    doc.save(&pdf).expect("pdf");

    let _guard = TestEnvGuard::set(&[
        ("BOB_DIR", Some(vault.as_os_str())),
        ("HOME", Some(home.as_os_str())),
        ("XDG_STATE_HOME", Some(state.as_os_str())),
        ("XDG_CONFIG_HOME", Some(config_home.as_os_str())),
        ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-01-03 12:00:00"))),
    ]);
    let config = Config::for_vault(&vault);
    super::super::super::sync::sync_pdf(
        &config,
        &pdf,
        super::super::super::SyncOptions {
            dry_run: false,
            write_pdf: false,
            prefer: None,
            ignore_unannotated_sidecar: false,
            book_birth: Some(BookBirthRequest::WholeBook),
            birth_minute: None,
        },
    )
    .unwrap_or_else(|error| panic!("file reference: {error}"));

    git(&vault, &["init", "-q"]);
    git(&vault, &["config", "user.email", "test@example.com"]);
    git(&vault, &["config", "user.name", "Test"]);
    git(&vault, &["config", "commit.gpgsign", "false"]);
    git(&vault, &["add", "-A"]);
    git(&vault, &["commit", "-q", "-m", "file book"]);

    let index = crate::native::ref_library::build_index(
        &crate::native::ref_library::LibraryConfig {
            bob_dir: config.bob_dir.clone(),
            ref_dir: config.ref_dir.clone(),
            xlib_dir: config.xlib_dir.clone(),
        },
    )
    .expect("index");
    let outcome = recapture::preflight_for_stem(
        &config,
        &index.rows,
        "ideas",
        None,
        None,
        Some(super::super::super::force::ForceMode::Overwrite),
        "Ideas",
        recapture::StemIdentity::Title("Ideas"),
    )
    .expect("select");
    let recapture::CaptureOutcome::Overwrite(selection) = outcome else {
        panic!("expected overwrite selection, got {outcome:?}");
    };
    let member = selection.family.newest().clone();
    let mut request = OverwriteRequest::default();
    request.book_birth = Some(authored());
    request.dry_run = true;
    let plan = super::super::prepare(&config, &member, &request, "2026-01-03")
        .unwrap_or_else(|refusal| {
            panic!("prepare refused {}: {}", refusal.code, refusal.message)
        });
    let overlay = plan.book.as_ref().expect("overlay on preflight");
    assert_eq!(overlay.mode, BookOverwriteMode::ClassicPromotion);
    assert!(
        overlay
            .touched_paths
            .iter()
            .any(|path| path == Path::new("book_ideas.md")),
        "{:?}",
        overlay.touched_paths
    );
    assert!(
        plan.bundle_preimages.iter().any(|preimage| {
            preimage.path == "book_ideas.md" && preimage.sha256.is_none()
        }),
        "{:?}",
        plan.bundle_preimages
    );
}

fn settled_book(
    config: &Config,
    outline_text: &str,
    project_override: Option<&str>,
    ref_extra: Option<&str>,
) -> (String, String) {
    use crate::native::books::plan::BookBirthPlanInput;
    let request = BookBirthRequest::authored(outline_text).expect("outline");
    let BookBirthRequest::Authored(outline) = request else {
        panic!("authored request");
    };
    let (pointer, bytes) =
        crate::native::books::store::plan_chapters_store("ideas", &outline)
            .expect("store");
    let store_rel = PathBuf::from(&pointer);
    if let Some(parent) = config.bob_dir.join(&store_rel).parent() {
        fs::create_dir_all(parent).expect("store parent");
    }
    fs::write(config.bob_dir.join(&store_rel), &bytes).expect("store");
    let input = BookBirthPlanInput {
        reference_stem: "ideas",
        reference_title: "Ideas",
        status: "ready",
        parent_route: "gtd",
        reading_type: "READ",
        created_date: "2026-01-01",
        created_timestamp: "2026-01-01T10:00:00-0500",
        birth_minute: None,
        ancestor_blocked: false,
        terminal: false,
        effective_outline: &outline,
        source_chapters_pointer: Some(pointer.as_str()),
    };
    let plan = crate::native::books::plan::plan_book_birth(&input)
        .expect("birth plan");
    let mut project = plan.project_contents.clone();
    if let Some(replacement) = project_override {
        project = replacement.to_string();
    }
    write(&config.bob_dir.join("book_ideas.md"), &project);
    let book_stem = "book_ideas";
    let mut ref_note = apply_ref_note_overlay(
        REF_NOTE,
        book_stem,
        &plan.ref_chapters_region,
        plan.ref_source_chapters.as_deref(),
        false,
    );
    if let Some(extra) = ref_extra {
        ref_note.push_str(extra);
    }
    write(&config.bob_dir.join("ref/books/ideas.md"), &ref_note);
    (project, ref_note)
}

fn seed_settled(config: &Config, outline_text: &str) {
    write(&config.bob_dir.join("gtd.md"), AREA);
    settled_book(config, outline_text, None, None);
}

fn plan_reconcile_for(
    config: &Config,
    birth: BookBirthRequest,
) -> Result<Option<BookOverwriteOverlay>, OverwriteRefusal> {
    let dest =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let note =
        fs::read_to_string(config.bob_dir.join("ref/books/ideas.md")).unwrap();
    let task = fingerprint("book_ideas.md", &dest, "prj");
    plan_overlay(
        config,
        &OverlayInput {
            stem: "ideas",
            title: "Ideas",
            existing_title: "Ideas",
            ref_type: "books",
            note_path: "ref/books/ideas.md",
            note_contents: &note,
            task: &task,
            status: "ready",
            planned_date: "2026-01-03",
        },
        &request_with(birth),
    )
}

#[test]
fn reconcile_identical_rerun_is_byte_stable() {
    let (_temp, config) = temp_vault("reconcile-identical");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let before_project =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let before_ref =
        fs::read_to_string(config.bob_dir.join("ref/books/ideas.md")).unwrap();
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
    assert!(
        overlay.outline_diff.is_empty(),
        "{:?}",
        overlay.outline_diff
    );
    assert!(
        overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
        "identical rerun keeps the project byte-identical"
    );
    assert!(
        overlay
            .postimages
            .get(Path::new("ref/books/ideas.md"))
            .is_none(),
        "identical rerun keeps the reference byte-identical"
    );
    assert!(overlay.created_paths.is_empty());
    assert!(overlay.warnings.is_empty(), "{:?}", overlay.warnings);
    assert_eq!(before_project, before_project);
    assert_eq!(before_ref, before_ref);
}

#[test]
fn reconcile_empty_project_gains_authored_chapters() {
    let (_temp, config) = temp_vault("reconcile-empty");
    write(&config.bob_dir.join("gtd.md"), AREA);
    // Empty birth: no confident outline, zero chapters.
    let empty_outline = crate::native::books::outline::BookOutline::new(
        crate::native::books::outline::OutlineSource::None,
        Vec::new(),
    );
    let (pointer, bytes) = crate::native::books::store::plan_chapters_store(
        "ideas",
        &empty_outline,
    )
    .expect("empty store");
    let store_rel = PathBuf::from(&pointer);
    if let Some(parent) = config.bob_dir.join(&store_rel).parent() {
        fs::create_dir_all(parent).expect("store parent");
    }
    fs::write(config.bob_dir.join(&store_rel), &bytes).expect("store");
    let input = crate::native::books::plan::BookBirthPlanInput {
        reference_stem: "ideas",
        reference_title: "Ideas",
        status: "ready",
        parent_route: "gtd",
        reading_type: "READ",
        created_date: "2026-01-01",
        created_timestamp: "2026-01-01T10:00:00-0500",
        birth_minute: None,
        ancestor_blocked: false,
        terminal: false,
        effective_outline: &empty_outline,
        source_chapters_pointer: Some(pointer.as_str()),
    };
    let plan = crate::native::books::plan::plan_book_birth(&input)
        .expect("empty birth");
    write(
        &config.bob_dir.join("book_ideas.md"),
        &plan.project_contents,
    );
    let ref_note = apply_ref_note_overlay(
        REF_NOTE,
        "book_ideas",
        &plan.ref_chapters_region,
        plan.ref_source_chapters.as_deref(),
        false,
    );
    write(&config.bob_dir.join("ref/books/ideas.md"), &ref_note);

    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("fresh"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("project gains chapters");
    assert!(dest.contains("Chapter 1") && dest.contains("Chapter 2"));
    assert!(dest.contains("^prj"));
    let issues = crate::native::books::maintenance::chapter_chain_issues(
        dest,
        &overlay.outline,
    );
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn reconcile_untouched_changed_outline_replaces() {
    let (_temp, config) = temp_vault("reconcile-changed");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("project replacement");
    assert!(dest.contains("Chapter 3"), "{dest}");
    assert!(
        overlay
            .outline_diff
            .iter()
            .any(|line| line.contains("added")),
        "{:?}",
        overlay.outline_diff
    );
    let issues = crate::native::books::maintenance::chapter_chain_issues(
        dest,
        &overlay.outline,
    );
    assert!(issues.is_empty(), "{issues:?}");
}

const CHAPTER_ONE_MINUTE: &str = "[created_at:: 2026-01-01T09:30]";

/// Rewrite each `book_ideas.md` line `edit` returns `Some` for.
fn edit_project_lines(
    config: &Config,
    edit: impl Fn(&str) -> Option<String>,
) -> String {
    let path = config.bob_dir.join("book_ideas.md");
    let project = fs::read_to_string(&path).unwrap();
    let edited: String = project
        .split_inclusive('\n')
        .map(|line| {
            let logical = line.trim_end_matches('\n');
            match edit(logical) {
                Some(replacement) => format!("{replacement}\n"),
                None => line.to_string(),
            }
        })
        .collect();
    write(&path, &edited);
    edited
}

/// A book `bob ref create` stamped at birth: the owner and the first
/// chapter carry the birth minute.
fn stamp_born_book(config: &Config) -> String {
    let minute = chrono::NaiveDateTime::parse_from_str(
        "2026-01-01 09:30:12",
        "%Y-%m-%d %H:%M:%S",
    )
    .unwrap();
    edit_project_lines(config, |line| {
        (line.ends_with(" ^prj") || line.ends_with(" ^ch-01")).then(|| {
            crate::native::task_instants::stamp_birth(line, Some(minute))
        })
    })
}

fn project_line<'a>(contents: &'a str, suffix: &str) -> &'a str {
    contents
        .lines()
        .find(|line| line.ends_with(suffix))
        .unwrap_or_else(|| panic!("no {suffix}:\n{contents}"))
}

#[test]
fn reconcile_untouched_carries_the_first_chapter_birth_minute() {
    let (_temp, config) = temp_vault("reconcile-birth-minute");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let stamped = stamp_born_book(&config);
    assert!(
        project_line(&stamped, " ^ch-01")
            .contains(&format!("{CHAPTER_ONE_MINUTE} [created::2026-01-01]")),
        "{stamped}"
    );

    // An identical rerun regenerates chapter 1 with its carried
    // minute, so the stamped project stays byte-identical.
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
    assert!(
        overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
        "{:?}",
        overlay.postimages.get(Path::new("book_ideas.md"))
    );

    // A changed outline regenerates the chapters: chapter 1 keeps the
    // birth minute (not the overwrite's clock), later chapters get
    // none, and the owner line stays byte for byte.
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("project replacement");
    assert!(dest.contains("Chapter 3"), "{dest}");
    assert_eq!(project_line(dest, " ^prj"), project_line(&stamped, " ^prj"));
    assert!(
        project_line(dest, " ^ch-01")
            .contains(&format!("{CHAPTER_ONE_MINUTE} [created::2026-01-01]")),
        "{dest}"
    );
    assert_eq!(dest.matches("[created_at::").count(), 2, "{dest}");
}

#[test]
fn reconcile_legacy_unstamped_book_stays_date_only() {
    let (_temp, config) = temp_vault("reconcile-birth-minute-legacy");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("project replacement");
    assert!(!dest.contains("created_at"), "{dest}");
}

#[test]
fn reconcile_authored_or_invalid_companions_protect() {
    let cases: [(&str, fn(&str) -> Option<String>); 4] = [
        // On a later chapter, which is born without `created`.
        ("later", |line| {
            line.ends_with(" ^ch-02").then(|| {
                line.replace(
                    " ^ch-02",
                    " [created_at:: 2026-01-01T09:30] ^ch-02",
                )
            })
        }),
        // On chapter 1 but on another day than its `created`.
        ("other-day", |line| {
            line.ends_with(" ^ch-01").then(|| {
                line.replace(
                    "[created::2026-01-01]",
                    "[created_at:: 2026-01-02T09:30] [created::2026-01-01]",
                )
            })
        }),
        // Duplicated on chapter 1.
        ("duplicate", |line| {
            line.ends_with(" ^ch-01").then(|| {
                    line.replace(
                        "[created::2026-01-01]",
                        "[created_at:: 2026-01-01T09:30] [created_at:: 2026-01-01T09:30] [created::2026-01-01]",
                    )
                })
        }),
        // Malformed value on chapter 1.
        ("malformed", |line| {
            line.ends_with(" ^ch-01").then(|| {
                line.replace(
                    "[created::2026-01-01]",
                    "[created_at:: 2026-01-01 09:30] [created::2026-01-01]",
                )
            })
        }),
    ];
    for (tag, edit) in cases {
        let (_temp, config) =
            temp_vault(&format!("reconcile-birth-minute-{tag}"));
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let before = edit_project_lines(&config, edit);
        assert!(before.contains("created_at"), "{tag}: {before}");
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(
            overlay.mode,
            BookOverwriteMode::ReconcileProtected,
            "{tag}: {before}"
        );
        assert!(
            overlay
                .warnings
                .iter()
                .any(|warning| warning.contains("custom fields")),
            "{tag}: {:?}",
            overlay.warnings
        );
    }
}

#[test]
fn reconcile_missing_bundle_preserves() {
    let (_temp, config) = temp_vault("reconcile-missing");
    write(&config.bob_dir.join("gtd.md"), AREA);
    // Project with chapters but no readable baseline pointer.
    let request =
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("old");
    let BookBirthRequest::Authored(outline) = request else {
        panic!("authored");
    };
    let input = crate::native::books::plan::BookBirthPlanInput {
        reference_stem: "ideas",
        reference_title: "Ideas",
        status: "ready",
        parent_route: "gtd",
        reading_type: "READ",
        created_date: "2026-01-01",
        created_timestamp: "2026-01-01T10:00:00-0500",
        birth_minute: None,
        ancestor_blocked: false,
        terminal: false,
        effective_outline: &outline,
        source_chapters_pointer: None,
    };
    let plan =
        crate::native::books::plan::plan_book_birth(&input).expect("birth");
    write(
        &config.bob_dir.join("book_ideas.md"),
        &plan.project_contents,
    );
    write(&config.bob_dir.join("ref/books/ideas.md"), REF_NOTE);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    assert!(
        overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
        "missing baseline keeps the project byte-for-byte"
    );
    assert!(
        overlay
            .warnings
            .iter()
            .any(|warning| warning.contains("baseline")),
        "{:?}",
        overlay.warnings
    );
}

#[test]
fn reconcile_corrupt_bundle_preserves() {
    let (_temp, config) = temp_vault("reconcile-corrupt");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    // Corrupt the stored bundle so the baseline is unverifiable.
    let note =
        fs::read_to_string(config.bob_dir.join("ref/books/ideas.md")).unwrap();
    let pointer = parse_note(&note)
        .frontmatter
        .iter()
        .find(|entry| entry.key.as_deref() == Some(FIELD_SOURCE_CHAPTERS))
        .and_then(|entry| entry.value.clone())
        .and_then(|value| value.as_string().map(str::to_string))
        .expect("pointer");
    fs::write(config.bob_dir.join(&pointer), b"{ not json }")
        .expect("corrupt store");
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    assert!(overlay.postimages.get(Path::new("book_ideas.md")).is_none());
}

#[test]
fn reconcile_extraction_failure_preserves_chapters() {
    let (_temp, config) = temp_vault("reconcile-noconf");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let before =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let overlay = plan_reconcile_for(&config, BookBirthRequest::Automatic)
        .expect("plan")
        .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    assert!(
        overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
        "extraction failure keeps every chapter"
    );
    assert_eq!(
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap(),
        before
    );
}

#[test]
fn reconcile_progress_marks_preserve() {
    for (tag, mark) in [
        ("closed", 'x'),
        ("cancelled", '-'),
        ("in-progress", '/'),
        ("next", '*'),
    ] {
        let (_temp, config) = temp_vault(&format!("reconcile-mark-{tag}"));
        seed_settled(&config, "Chapter 1\nChapter 2\n");
        let project =
            fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
        // Flip the first chapter to the progress mark.
        let mut lines: Vec<String> =
            project.lines().map(str::to_string).collect();
        let mut flipped = false;
        for line in &mut lines {
            if !flipped && line.contains("^ch-01") && line.contains("#chapter")
            {
                let bytes = line.as_bytes().to_vec();
                let mut owned = String::from_utf8(bytes).unwrap();
                if let Some(start) = owned.find("- [") {
                    owned
                        .replace_range(start + 3..start + 4, &mark.to_string());
                    *line = owned;
                    flipped = true;
                }
            }
        }
        assert!(flipped, "chapter line for {tag}");
        write(&config.bob_dir.join("book_ideas.md"), &lines.join("\n"));
        if !fs::read_to_string(config.bob_dir.join("book_ideas.md"))
            .unwrap()
            .ends_with('\n')
        {
            let mut contents =
                fs::read_to_string(config.bob_dir.join("book_ideas.md"))
                    .unwrap();
            contents.push('\n');
            write(&config.bob_dir.join("book_ideas.md"), &contents);
        }
        let overlay = plan_reconcile_for(
            &config,
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
                .expect("fresh"),
        )
        .expect("plan")
        .expect("reconciliation overlay");
        assert_eq!(
            overlay.mode,
            BookOverwriteMode::ReconcileProtected,
            "{tag} chapters preserve progress"
        );
        assert!(
            overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
            "{tag} keeps chapter bytes"
        );
    }
}

#[test]
fn reconcile_all_closed_project_preserves() {
    let (_temp, config) = temp_vault("reconcile-all-closed");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let project =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let closed = project
        .replace("- [ ] Chapter 1", "- [x] Chapter 1")
        .replace("- [?] Chapter 2", "- [x] Chapter 2");
    write(&config.bob_dir.join("book_ideas.md"), &closed);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    assert!(overlay.postimages.get(Path::new("book_ideas.md")).is_none());
}

#[test]
fn reconcile_authored_children_preserve() {
    let (_temp, config) = temp_vault("reconcile-children");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let project =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let authored = project.replacen(
        "[[#^ch-02]]",
        "[[#^ch-02]]\n\t- [ ] authored subtask",
        1,
    );
    write(&config.bob_dir.join("book_ideas.md"), &authored);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    assert!(overlay.postimages.get(Path::new("book_ideas.md")).is_none());
}

#[test]
fn reconcile_extra_chapter_and_altered_chain_preserve() {
    let (_temp, config) = temp_vault("reconcile-extra");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let project =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let extra = project.replace(
            "Chapter 2 #task #chapter",
            "Chapter 2 #task #chapter\n\n- [ ] Extra authored #task #chapter ^ch-99",
        );
    write(&config.bob_dir.join("book_ideas.md"), &extra);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);

    let (_temp, config) = temp_vault("reconcile-chain");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let project =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let damaged = project.replace("[[#^ch-01]]", "[[#^ch-02]]");
    write(&config.bob_dir.join("book_ideas.md"), &damaged);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
}

#[test]
fn reconcile_custom_title_and_terminal_preserve() {
    let (_temp, config) = temp_vault("reconcile-title");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let project =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let renamed = project.replace("Chapter 1 #task", "My Custom #task");
    write(&config.bob_dir.join("book_ideas.md"), &renamed);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);

    let (_temp, config) = temp_vault("reconcile-terminal");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let project =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let terminal = project.replacen("- [ ] Read", "- [x] Read", 1);
    write(&config.bob_dir.join("book_ideas.md"), &terminal);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
}

#[test]
fn reconcile_external_chapter_link_preserves() {
    let (_temp, config) = temp_vault("reconcile-external");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    write(
        &config.bob_dir.join("scratch.md"),
        "# Scratch\n\nSee [[book_ideas#^ch-02]] for the ending.\n",
    );
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nRenamed Ending\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    assert!(
        overlay
            .warnings
            .iter()
            .any(|warning| warning.contains("ch-02")),
        "{:?}",
        overlay.warnings
    );
}

#[test]
fn reconcile_protected_reports_outline_diff() {
    let (_temp, config) = temp_vault("reconcile-diff");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let reference_path = config.bob_dir.join("ref/books/ideas.md");
    let prior_reference = fs::read_to_string(&reference_path).unwrap();
    let prior_pointer = parse_note(&prior_reference)
        .frontmatter
        .iter()
        .find(|entry| entry.key.as_deref() == Some(FIELD_SOURCE_CHAPTERS))
        .and_then(|entry| entry.value.clone())
        .and_then(|value| value.as_string().map(str::to_string))
        .expect("prior active chapter pointer");
    let project =
        fs::read_to_string(config.bob_dir.join("book_ideas.md")).unwrap();
    let progressed = project.replace("- [ ] Chapter 1", "- [x] Chapter 1");
    write(&config.bob_dir.join("book_ideas.md"), &progressed);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("reconciliation overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    assert_eq!(
        overlay.reference_chapters_pointer.as_deref(),
        overlay.chapters_pointer.as_deref(),
        "protected work points at the newly stored source outline"
    );
    assert_eq!(overlay.read_paths, vec![PathBuf::from(&prior_pointer)]);
    assert_ne!(
        overlay.reference_chapters_pointer.as_deref(),
        Some(prior_pointer.as_str()),
        "protected work updates its active source pointer"
    );
    assert!(
        overlay
            .outline_diff
            .iter()
            .any(|line| line.contains("added")),
        "{:?}",
        overlay.outline_diff
    );
    // The catalog is re-projected from surviving tasks, not the fresh
    // outline, so no dead link is introduced.
    let reference = overlay
        .postimages
        .get(Path::new("ref/books/ideas.md"))
        .unwrap_or(&prior_reference);
    assert!(reference.contains("Chapter 1") && reference.contains("Chapter 2"));
    assert!(!reference.contains("Chapter 3"));
    let projected_pointer = parse_note(reference)
        .frontmatter
        .iter()
        .find(|entry| entry.key.as_deref() == Some(FIELD_SOURCE_CHAPTERS))
        .and_then(|entry| entry.value.clone())
        .and_then(|value| value.as_string().map(str::to_string));
    assert_eq!(
        projected_pointer.as_deref(),
        overlay.chapters_pointer.as_deref()
    );
}

#[test]
fn splice_preserves_interleaved_tasks_prose_and_settles_hide() {
    let (_temp, config) = temp_vault("splice-gaps");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    // Interleave an ordinary task with notes and prose between chapters.
    let project_path = config.bob_dir.join("book_ideas.md");
    let before = fs::read_to_string(&project_path).unwrap();
    let with_gaps = before.replacen(
            "- [?] Chapter 2",
            "- [ ] unrelated follow-up ^other\n\t- note on unrelated\n\nProse between chapters.\n\n- [?] Chapter 2",
            1,
        );
    write(&project_path, &with_gaps);
    // Empty-to-chapter must also settle `#hide`: strip it and verify the
    // fill restores it for a no-op reconcile/sync.
    let unhidden = with_gaps.replacen(" #hide", "", 1);
    write(&project_path, &unhidden);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileUntouched);
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("untouched replacement stages the project");
    assert!(
        dest.contains("unrelated follow-up")
            && dest.contains("- note on unrelated")
            && dest.contains("Prose between chapters."),
        "intervening bytes survive replacement: {dest}"
    );
    assert!(
        dest.contains("#hide") && dest.contains("^prj"),
        "empty fill settles owner #hide: {dest}"
    );
    assert!(
        dest.contains("Chapter 3"),
        "added chapter lands while gaps survive: {dest}"
    );
}

#[test]
fn splice_replaces_only_chapter_spans_and_keeps_separators() {
    use crate::native::books::plan::PlannedChapter;
    use crate::native::task_dependencies::blocks::format_blocks_line;
    let blocks =
        |next: &str| format_blocks_line("\t", &[format!("[[#^{next}]]")]);
    let depends =
        |prev: &str| format_dependency_line("\t", &[format!("[[#^{prev}]]")]);
    let existing = format!(
            "---\nstatus: wip\n---\n\n- [ ] #task #prj #ref [[ideas]] #hide ^prj\n\n## Tasks\n\n\
             - [ ] Old one #task #chapter ^ch-01\n{}\n\n\
             Prose between chapters.\n\n\
             - [?] Old two #task #chapter ^ch-02\n{}\n\n\
             ## Notes\n\n- kept note\n",
            blocks("ch-02"),
            depends("ch-01"),
        );
    let planned =
        |id: &str, title: &str, dep: Option<String>, next: Option<String>| {
            PlannedChapter {
                block_id: id.to_string(),
                title: title.to_string(),
                task_line: format!("- [ ] {title} #task #chapter ^{id}"),
                depends_on_line: dep,
                blocks_line: next,
            }
        };
    let fresh = [
        planned("ch-01", "New one", None, Some(blocks("ch-02"))),
        planned("ch-02", "New two", Some(depends("ch-01")), None),
    ];
    let spliced =
        splice_chapter_blocks(&existing, &fresh).expect("tasks section");
    let expected = existing
        .replace("- [ ] Old one", "- [ ] New one")
        .replace("- [?] Old two", "- [ ] New two");
    assert_eq!(spliced, expected);
}

#[test]
fn custom_type_tag_and_malformed_identity_protect() {
    let (_temp, config) = temp_vault("protect-fields");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let project_path = config.bob_dir.join("book_ideas.md");
    let before = fs::read_to_string(&project_path).unwrap();
    // Authored type change: READ -> STUDY must protect, not overwrite.
    let typed = before.replace("[type:: READ]", "[type:: STUDY]");
    write(&project_path, &typed);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("overlay");
    assert_eq!(
        overlay.mode,
        BookOverwriteMode::ReconcileProtected,
        "authored type change protects"
    );
    assert!(
        overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
        "protected chapter bytes stay byte-for-byte"
    );

    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let before = fs::read_to_string(&project_path).unwrap();
    let tagged = before.replacen("#chapter", "#chapter #deep-read", 1);
    write(&project_path, &tagged);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("overlay");
    assert_eq!(
        overlay.mode,
        BookOverwriteMode::ReconcileProtected,
        "additional tags protect"
    );

    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let before = fs::read_to_string(&project_path).unwrap();
    // Malformed identity: strip the block id so the chapter is no longer
    // a proven span; the safety proof must choose protection.
    let malformed = before.replacen("^ch-01", "^", 1);
    write(&project_path, &malformed);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("overlay");
    assert_eq!(
        overlay.mode,
        BookOverwriteMode::ReconcileProtected,
        "malformed identity protects"
    );
}

/// Seed a settled two-chapter book plus one consumer note, then plan an
/// overwrite that retitles `^ch-02`.
fn plan_retitle_with_consumer(
    label: &str,
    consumer_path: &str,
    consumer: &str,
) -> BookOverwriteOverlay {
    let (_temp, config) = temp_vault(&format!("links-{label}"));
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    if consumer_path == "book_ideas.md" {
        let project_path = config.bob_dir.join(consumer_path);
        let before = fs::read_to_string(&project_path).expect("project");
        let with_link = before.replacen(
            "## Tasks",
            &format!("## Tasks\n\n{consumer}\n"),
            1,
        );
        write(&project_path, &with_link);
    } else if consumer_path == "ref/books/ideas.md" {
        let reference = config.bob_dir.join(consumer_path);
        let before = fs::read_to_string(&reference).expect("reference");
        write(&reference, &format!("{before}\n{consumer}\n"));
    } else {
        write(
            &config.bob_dir.join(consumer_path),
            &format!("# Scratch\n\n{consumer}\n"),
        );
    }
    plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nRenamed Ending\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("overlay")
}

#[test]
fn inbound_link_forms_protect_and_fenced_examples_do_not() {
    for (label, consumer_path, consumer) in [
        ("wikilink", "scratch.md", "See [[book_ideas#^ch-02]]."),
        (
            "aliased",
            "scratch.md",
            "See [[book_ideas#^ch-02|the end]].",
        ),
        ("embed", "scratch.md", "![[book_ideas#^ch-02]]"),
        ("md-suffix", "scratch.md", "See [[book_ideas.md#^ch-02]]."),
        (
            "subfolder",
            "notes/scratch.md",
            "See [[book_ideas#^ch-02]].",
        ),
        (
            "relative",
            "notes/scratch.md",
            "See [[../book_ideas#^ch-02|the end]].",
        ),
        ("markdown", "scratch.md", "See [end](book_ideas.md#^ch-02)."),
        (
            "relative-md",
            "notes/scratch.md",
            "See [end](../book_ideas.md#^ch-02).",
        ),
        (
            "encoded-md",
            "scratch.md",
            "See [end](book_ideas.md#%5Ech-02).",
        ),
        (
            "dependency",
            "scratch.md",
            "- [ ] follow up #task [dependsOn:: book_ideas__ch-02]",
        ),
        (
            "same-note",
            "book_ideas.md",
            "See [[#^ch-02]] for the ending.",
        ),
        (
            "reference-prose",
            "ref/books/ideas.md",
            "Highlight about [[book_ideas#^ch-02]].",
        ),
    ] {
        let overlay =
            plan_retitle_with_consumer(label, consumer_path, consumer);
        assert_eq!(
            overlay.mode,
            BookOverwriteMode::ReconcileProtected,
            "{label} consumer protects a retitle"
        );
        assert!(
            overlay
                .warnings
                .iter()
                .any(|warning| warning.contains("chapter ^ch-02 is linked")),
            "{label} warning names the chapter: {:?}",
            overlay.warnings
        );
    }
    // Literal examples are never live consumers, and the reference's own
    // generated catalog is regenerated rather than protected.
    for (label, consumer) in [
        ("fenced", "```\n[[book_ideas#^ch-02]]\n```"),
        ("inline-code", "Type `[[book_ideas#^ch-02]]` to link."),
    ] {
        let overlay = plan_retitle_with_consumer(label, "scratch.md", consumer);
        assert_eq!(
            overlay.mode,
            BookOverwriteMode::ReconcileUntouched,
            "{label} example is not a live consumer"
        );
    }
    let archive = plan_retitle_with_consumer(
        "archive",
        "ref_history/books/ideas__2026-12-08.md",
        "See [[book_ideas#^ch-02]].",
    );
    assert_eq!(
        archive.mode,
        BookOverwriteMode::ReconcileUntouched,
        "frozen overwrite archives are not live chapter consumers"
    );
}

#[test]
fn classic_promotion_drops_note_stamps_from_new_titles_only() {
    let (_temp, config) = temp_vault("stamped-reqs");
    let parent = gtd_parent(
        "\t- [ ] *2026-12-13 15:02* — Ping Alice ^ping\n\
             \t\t- *2026-12-13 15:03* — note on requirement\n\
             \t\t- [ ] *2026-12-13 15:04* — child req\n\
             \t- [-] *2026-12-13 15:05 · 🤖 x.y.z* — signed and dropped\n\
             \t- [ ] *2026-12-13 15:06* — own subtask #task ^sub\n\
             \t- *2026-12-13 15:07* — loose note\n",
        "",
    );
    seed_classic(&config, &parent);
    let overlay = plan_for(&config, authored())
        .expect("plan")
        .expect("classic overlay");
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("dest postimage");
    let row = |needle: &str| {
        dest.lines()
            .find(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("missing {needle:?}: {dest}"))
    };
    let ping = row("Ping Alice");
    assert!(
        ping.starts_with("- [ ] #task Ping Alice [created::")
            && ping.ends_with("] ^ping"),
        "stamped requirement gets a clean title: {ping}"
    );
    assert!(
        row("signed and dropped")
            .starts_with("- [-] #task signed and dropped [created::"),
        "signed stamp is dropped too: {dest}"
    );
    assert!(
        row("own subtask")
            .starts_with("- [ ] *2026-12-13 15:06* — own subtask #task"),
        "a body that already has #task keeps its bytes: {dest}"
    );
    assert!(
        row("note on requirement")
            .ends_with("- *2026-12-13 15:03* — note on requirement")
            && row("child req")
                .ends_with("- [ ] *2026-12-13 15:04* — child req")
            && row("loose note") == "- *2026-12-13 15:07* — loose note",
        "nested rows and loose notes keep their stamps: {dest}"
    );
}

#[test]
fn classic_promotion_turns_the_answer_into_a_note() {
    let (_temp, config) = temp_vault("answer");
    let parent = gtd_parent(
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30* — Read it twice. · [[question/twice|❓ record]]\n\
             \t\t- Skim first.\n\
             \t- [ ] outer requirement ^req-1\n",
            "",
        );
    seed_classic(&config, &parent);
    let overlay = plan_for(&config, authored())
        .expect("plan")
        .expect("classic overlay");
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("dest postimage");
    let notes = dest
        .split_once("## Notes")
        .map(|(_, rest)| rest.split("## ").next().unwrap_or(rest))
        .unwrap_or("");
    assert!(
            notes.contains(
                "\n- *2026-12-22 19:30* — Read it twice. · [[question/twice|❓ record]]\n\t- Skim first.\n"
            ),
            "the answer lands in ## Notes with its details: {dest}"
        );
    assert!(!dest.contains("**ANSWER:**"), "no marker is left: {dest}");
}

#[test]
fn classic_promotion_maps_owner_anatomy_one_level_out() {
    let (_temp, config) = temp_vault("anatomy");
    let parent = gtd_parent(
        "\t- [ ] outer requirement ^req-1\n\
             \t\t- note on requirement\n\
             \t\t- [ ] child req\n\
             \t- [-] dropped requirement ^drop\n\
             \t\t- **Cancel Log**\n\
             \t\t\t- 2026-01-03: changed my mind\n\
             \t- loose note with **bytes**\n\
             \t- **NOTES**\n\
             \t\t- filed already\n\
             \t- **Research**\n\
             \t\t- look this up\n\
             \t- [>] carried stub [[#^sub]]\n\
             \t- [ ] nested work #task ^sub\n\
             \t\t- subtask note\n\
             \t- [ ] drawer-first work #task ^drawer-sub\n\
             \t\t- **Future Work**\n\
             \t\t\t- later\n\
             \t\t- loose before drawer\n",
        "",
    );
    seed_classic(&config, &parent);
    write(
        &config.bob_dir.join("linked.md"),
        "# Linked\n\nSee the subtask [[gtd#^sub]].\n",
    );
    let overlay = plan_for(&config, authored())
        .expect("plan")
        .expect("classic overlay");
    let dest = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("dest postimage");
    let tasks = dest
        .split_once("## Tasks")
        .map(|(_, rest)| rest)
        .unwrap_or(dest);
    let notes = dest
        .split_once("## Notes")
        .map(|(_, rest)| rest.split("## ").next().unwrap_or(rest))
        .unwrap_or("");
    let research = dest
        .split_once("## Research")
        .map(|(_, rest)| rest.split("## ").next().unwrap_or(rest))
        .unwrap_or("");
    assert!(
        tasks.contains("- [ ] #task outer requirement")
            && tasks.contains("^req-1")
            && tasks.contains("- [ ] child req")
            && tasks.contains("- **Notes**")
            && tasks.contains("note on requirement"),
        "req with child reqs becomes a ## Tasks row and files its note: {dest}"
    );
    assert!(
        tasks.contains("- [-] #task dropped requirement")
            && tasks.contains("^drop")
            && tasks.contains("**Cancel Log**")
            && tasks.contains("changed my mind"),
        "dropped req keeps its Cancel Log on the promoted row: {dest}"
    );
    assert!(
        tasks.contains("- [ ] nested work #task")
            && tasks.contains("^sub")
            && tasks.contains("subtask note"),
        "anchored subtask becomes a ## Tasks row: {dest}"
    );
    let loose = tasks
        .find("loose before drawer")
        .expect("promoted loose note");
    let drawer = tasks.find("**Future Work**").expect("promoted drawer");
    assert!(loose < drawer, "promoted task children are ordered: {dest}");
    assert!(
            notes.contains("loose note with **bytes**")
                && notes.contains("filed already")
                && notes.contains("[>] carried stub")
                && notes.contains("started the preface"),
            "loose notes, NOTES, carried stubs, and the work-log note land in ## Notes: {dest}"
        );
    assert!(
        research.contains("look this up"),
        "other drawers become ## Title: {dest}"
    );
    assert!(
            overlay.expected_subtree.contains("^prj")
                && !overlay.expected_subtree.contains("outer requirement")
                && !overlay.expected_subtree.contains("loose note")
                && !overlay.expected_subtree.contains("## Notes"),
            "verification expects only the mapped ^prj owner plus managed children: {}",
            overlay.expected_subtree
        );
    let daily = overlay
        .postimages
        .get(Path::new("2026-01-03.md"))
        .expect("daily postimage");
    assert!(
        daily.contains("[[book_ideas#^prj]]"),
        "daily Task Link follows the promotion: {daily}"
    );
    let linked = overlay
        .postimages
        .get(Path::new("linked.md"))
        .expect("subtask consumer");
    assert!(
        linked.contains("[[book_ideas#^sub]]"),
        "anchored subtask consumer is repaired: {linked}"
    );
    let settled =
        crate::native::task_settle::SettleContext::for_vault(&config.bob_dir)
            .settle_written_note(Path::new("book_ideas.md"), dest);
    assert!(
        !settled.changed,
        "mapped dest is already settled: {}",
        settled.contents
    );
}

#[test]
fn classic_promotion_refuses_reserved_and_invalid_drawers() {
    let (_temp, config) = temp_vault("drawer-reserved");
    seed_classic(
        &config,
        &gtd_parent("\t- **Tasks**\n\t\t- would collide\n", ""),
    );
    let error = plan_for(&config, authored()).expect_err("reserved");
    assert_eq!(error.code, "reserved", "{error:?}");

    let (_temp, config) = temp_vault("drawer-invalid");
    seed_classic(
        &config,
        &gtd_parent("\t- **Title:**\n\t\t- not a drawer\n", ""),
    );
    let error = plan_for(&config, authored()).expect_err("invalid");
    assert_eq!(error.code, "not_a_drawer_title", "{error:?}");
}

fn plan_owner_edit(
    config: &Config,
    explicit_status: Option<&str>,
    title: &str,
) -> BookOverwriteOverlay {
    let dest = fs::read_to_string(config.bob_dir.join("book_ideas.md"))
        .expect("project");
    let task = fingerprint("book_ideas.md", &dest, "prj");
    let note = fs::read_to_string(config.bob_dir.join("ref/books/ideas.md"))
        .expect("reference");
    let mut request = request_with(
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    );
    request.explicit_status = explicit_status.map(str::to_string);
    plan_overlay(
        config,
        &OverlayInput {
            stem: "ideas",
            title,
            existing_title: "Ideas",
            ref_type: "books",
            note_path: "ref/books/ideas.md",
            note_contents: &note,
            task: &task,
            status: "ready",
            planned_date: "2026-01-03",
        },
        &request,
    )
    .expect("plan")
    .expect("overlay")
}

fn chapter_bytes(project: &str) -> String {
    project
        .split_once("## Tasks")
        .map(|(_, tasks)| tasks.to_string())
        .expect("tasks section")
}

#[test]
fn derived_mismatch_refuses_with_teaching_error() {
    let derived = BookDerived {
        status: "wip",
        reading_state: "started",
        source: "book_chapters:1/2".to_string(),
    };
    let refusal = refuse_derived_mismatch("next", Some(&derived))
        .expect_err("a differing -s refuses");
    assert_eq!(refusal.code, "book_status_derived");
    assert_eq!(refusal.exit_code, 2);
    assert!(refusal.message.contains("wip"));
    assert!(refusal.message.contains("book_chapters:1/2"));
    assert!(refusal.message.contains("status follows its chapters"));
    assert!(refuse_derived_mismatch("wip", Some(&derived)).is_ok());
    assert!(refuse_derived_mismatch("in_progress", Some(&derived)).is_ok());
    assert!(refuse_derived_mismatch("next", None).is_ok());
}

#[test]
fn explicit_owner_status_and_title_edit_without_touching_chapters() {
    let (_temp, config) = temp_vault("owner-edits");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let project_path = config.bob_dir.join("book_ideas.md");
    let born = fs::read_to_string(&project_path).expect("project");

    // Explicit `-s read` finishes the owner, protects the chapters, and
    // never closes them.
    let overlay = plan_owner_edit(&config, Some("read"), "Ideas");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    let finished = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("explicit owner edit stages the project");
    let owner = finished
        .lines()
        .find(|line| line.ends_with("^prj"))
        .expect("owner line");
    // Ordinary overwrite's close stamp targets `^ref` reading lines, so
    // the `^prj` owner changes only its mark.
    assert_eq!(
            owner,
            "- [x] Read [[ref/books/ideas|Ideas]]! #task #prj #ref [type:: READ] [created::2026-01-01] #hide ^prj",
            "explicit status finishes the owner"
        );
    assert_eq!(chapter_bytes(finished), chapter_bytes(&born));
    assert_eq!(
        overlay.expected_subtree.lines().next(),
        Some(owner),
        "verification expects the edited owner"
    );

    // A born titled owner follows a real title change, like promotion
    // does (without a version suffix for a first reading).
    let overlay = plan_owner_edit(&config, None, "Ideas Revised");
    let retitled_born = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("titled born owner follows the new title");
    assert!(
        retitled_born.contains("[[ref/books/ideas|Ideas Revised]]"),
        "born alias follows the new title: {retitled_born}"
    );

    // A promoted owner's reference alias follows a real title change
    // (keeping a version suffix); chapters stay byte-for-byte.
    let promoted = born.replacen(
        "Read [[ref/books/ideas|Ideas]]!",
        "Read [[ref/books/ideas|Ideas (v2)]]!",
        1,
    );
    write(&project_path, &promoted);
    let overlay = plan_owner_edit(&config, None, "Ideas Revised");
    let retitled = overlay
        .postimages
        .get(Path::new("book_ideas.md"))
        .expect("title change stages the project");
    assert!(
        retitled.contains("[[ref/books/ideas|Ideas Revised (v2)]]"),
        "alias follows the new title: {retitled}"
    );
    assert!(
        retitled
            .lines()
            .any(|line| line.starts_with("- [ ] ") && line.ends_with("^prj")),
        "no explicit status keeps the owner mark: {retitled}"
    );
    assert_eq!(chapter_bytes(retitled), chapter_bytes(&promoted));

    // An unchanged title keeps a custom alias byte-identical.
    let custom = promoted.replacen("Ideas (v2)", "My shelf copy", 1);
    write(&project_path, &custom);
    let overlay = plan_owner_edit(&config, None, "Ideas");
    assert!(
        !overlay.postimages.contains_key(Path::new("book_ideas.md")),
        "unchanged title keeps the custom alias"
    );
}

#[test]
fn reparented_book_keeps_new_parent_and_historical_store() {
    let (_temp, config) = temp_vault("reparent");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    // Reparent the promoted book to a new area; reconciliation must
    // preserve the new parent and retain the historical store pointer.
    write(&config.bob_dir.join("other.md"), AREA);
    let project_path = config.bob_dir.join("book_ideas.md");
    let before = fs::read_to_string(&project_path).unwrap();
    let reparented =
        before.replacen("parent: \"[[gtd]]\"", "parent: \"[[other]]\"", 1);
    write(&project_path, &reparented);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\n").expect("same"),
    )
    .expect("plan")
    .expect("overlay");
    // Identical rerun stays byte-stable; the new parent is preserved by
    // the existing frontmatter, and no parallel recognition is added.
    assert!(
        overlay.postimages.get(Path::new("book_ideas.md")).is_none(),
        "reparented identical rerun stays byte-stable"
    );
    // Progressed reparented book stays protected but keeps its store
    // history for later sync.
    let progressed =
        reparented.replacen("- [ ] Chapter 1", "- [x] Chapter 1", 1);
    write(&project_path, &progressed);
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3\n")
            .expect("fresh"),
    )
    .expect("plan")
    .expect("overlay");
    assert_eq!(overlay.mode, BookOverwriteMode::ReconcileProtected);
    assert!(
        !overlay.read_paths.is_empty(),
        "historical store stays readable: {:?}",
        overlay.read_paths
    );
}

#[test]
fn outline_diff_reports_locator_and_reorder() {
    let (_temp, config) = temp_vault("outline-diff");
    seed_settled(&config, "Chapter 1\nChapter 2\n");
    let overlay = plan_reconcile_for(
        &config,
        BookBirthRequest::authored("Chapter 2\nChapter 1\n").expect("swap"),
    )
    .expect("plan")
    .expect("overlay");
    assert!(
        overlay
            .outline_diff
            .iter()
            .any(|line| line.contains("reordered")),
        "reorder is explicit: {:?}",
        overlay.outline_diff
    );
    assert!(
        overlay
            .outline_diff
            .iter()
            .any(|line| line.contains("moved")),
        "moved chapters are named: {:?}",
        overlay.outline_diff
    );
}

fn git(vault: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(vault)
        .args(args)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
