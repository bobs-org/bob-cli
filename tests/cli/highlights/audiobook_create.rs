//! The Audible route in `bob ref create`: catalog facts become a `books`
//! reference with an offline Book Dossier and preserved source snapshot.

use super::audible_fake::{
    fixture as audible_fixture, FakeAudible, ASIN, CANONICAL, STEM, TITLE,
};
use super::fake_clip::FakeClip;
use super::ingest::seed_synced_vault;
use super::overwrite_local::commit_if_dirty;
use crate::support::*;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

struct BookRun {
    temp: TempDir,
    vault: PathBuf,
    audible: FakeAudible,
    adapter: FakeClip,
}

fn fixture(prefix: &str, synced: bool) -> BookRun {
    let temp = TempDir::new(prefix);
    let vault = if synced {
        seed_synced_vault(&temp).0
    } else {
        let vault = temp.path().join("vault");
        write_area_note(&vault.join("sase.md"), "SASE");
        vault
    };
    BookRun {
        audible: FakeAudible::new(&temp),
        adapter: FakeClip::new(&temp, "adapter"),
        temp,
        vault,
    }
}

impl BookRun {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = bob_command();
        command
            .args(["ref", "create"])
            .args(args)
            .arg("-b")
            .arg(&self.vault)
            .env("BOB_DIR", &self.vault)
            .env("NO_COLOR", "1")
            .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
            .env("BOB_REF_INTAKE_LOCK_WAIT_SECONDS", "0")
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                self.temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                self.temp.path().join("vault-sync.json"),
            )
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env("HOME", self.temp.path().join("home"))
            .env("BOB_HIGHLIGHTS_CURL", &self.audible.curl)
            .env("FAKE_CURL_ROOT", &self.audible.root)
            .env("BOB_WEB_CLIP_ADAPTER", &self.adapter.path)
            .env("BOB_NOW", "2026-12-08 12:00:00");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("run bob ref create")
    }

    fn note(&self) -> String {
        fs::read_to_string(self.vault.join(format!("ref/books/{STEM}.md")))
            .expect("read filed audiobook reference")
    }

    fn stage_source_view(&self) -> PathBuf {
        let render = self.temp.path().join("render");
        fs::create_dir_all(&render).expect("create render dir");
        let source = render.join("source.html");
        fs::write(
            &source,
            "<!doctype html><html><body><article><h1>Four Thousand Weeks</h1><p>Catalog card.</p></article></body></html>",
        )
        .expect("write source view");
        self.adapter.respond_render(&serde_json::json!({
            "protocol": 1,
            "ok": true,
            "op": "render",
            "pdf_bytes": 2400,
            "source_html": source.to_string_lossy(),
            "images": {"total": 1, "kept": 1, "skipped_small": 0, "failed": 0},
            "warnings": [],
        }).to_string());
        source
    }

    fn with_store_tools(&self, command: &mut Command) {
        command.env(
            "BOB_TEST_FIXTURE_PDF",
            self.adapter.root.join("fixture.pdf"),
        );
    }
}

fn warning_lines(output: &Output) -> Vec<String> {
    stderr(output)
        .lines()
        .filter(|line| line.starts_with("warning:"))
        .map(str::to_string)
        .collect()
}

fn pandoc_available() -> bool {
    Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn dry_run_reports_book_facts_and_default_books_target() {
    let book = fixture("bob-cli-audiobook-dry-run", false);
    let output = book.run(&[CANONICAL, "-P", "sase", "-d"]);
    assert_success(&output);
    let report = stdout(&output);
    for line in [
        "[dry-run] ok would create Highlights-ready book dossier PDF"
            .to_string(),
        format!("source: {CANONICAL} (Audible book)"),
        format!("title: {TITLE} (Audible catalog)"),
        "subtitle: Time Management for Mortals (Audible catalog)".to_string(),
        "author: Oliver Burkeman (Audible catalog)".to_string(),
        "narrator: Oliver Burkeman (Audible catalog)".to_string(),
        "published: 2021-08-10 (Audible catalog)".to_string(),
        "duration: 6 h 13 min".to_string(),
        "chapters: 17 (3 muted)".to_string(),
        "cover: yes".to_string(),
        format!("id: {STEM}"),
        format!("- source_url: {CANONICAL}"),
        "writes: none".to_string(),
    ] {
        assert!(
            report
                .lines()
                .any(|candidate| candidate.trim() == line.trim()),
            "missing `{line}`:\n{}",
            format_output(&output)
        );
    }
    assert!(
        report.contains(&format!("xlib/books/{STEM}.pdf")),
        "{report}"
    );
    assert!(!book.adapter.called(), "dry run never renders");
    assert!(!book.vault.join("xlib").exists(), "dry run writes nothing");
    assert!(!book.vault.join("ref").exists(), "dry run writes nothing");
    assert!(
        warning_lines(&output).is_empty(),
        "{}",
        format_output(&output)
    );
    assert!(book
        .audible
        .requests()
        .iter()
        .any(|url| url.contains("/content/")));
    assert!(
        report.contains(&format!("book birth: book_{STEM}.md (17 chapters)")),
        "{report}"
    );
    assert!(
        report.contains(&format!("project: book_{STEM}.md")),
        "{report}"
    );
    assert!(report.contains("^ch-intro"), "{report}");
    assert!(report.contains("^ch-01"), "{report}");
    assert!(report.contains("Appendix"), "{report}");
    assert!(
        report.contains(&format!("ref parent: parent: \"[[book_{STEM}]]\"")),
        "{report}"
    );
    assert!(
        report.contains(&format!("ref embed: ![[book_{STEM}#^prj]]")),
        "{report}"
    );
    assert!(
        report.contains("source_chapters: .bob/ref-sources/books/"),
        "{report}"
    );
    assert!(report.contains("## Chapters"), "{report}");
    assert!(
        report.contains("parent catalog: sase.md (staged)"),
        "{report}"
    );
    let birth_at = report.find("book birth:").expect("birth plan section");
    let writes_at = report.find("writes: none").expect("writes: none");
    assert!(
        birth_at < writes_at,
        "birth plan must precede writes: none:\n{report}"
    );
}

#[test]
fn json_dry_run_includes_additive_outline() {
    let book = fixture("bob-cli-audiobook-json-dry-run", false);
    let output = book.run(&[CANONICAL, "-P", "sase", "-d", "-j"]);
    assert_success(&output);
    let report = stdout(&output);
    let parsed: serde_json::Value =
        serde_json::from_str(&report).expect("json dry-run");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["dry_run"], true);
    assert_eq!(parsed["writes"], "none");
    assert_eq!(parsed["outline"]["source"], "audible");
    assert_eq!(parsed["outline"]["confident"], true);
    assert_eq!(parsed["outline"]["version"], 1);
    let entries = parsed["outline"]["entries"]
        .as_array()
        .expect("outline entries");
    assert_eq!(entries.len(), 22);
    let story = entries
        .iter()
        .filter(|entry| entry["role"] == "chapter")
        .count();
    assert_eq!(story, 17);
    assert_eq!(entries[1]["block_id"], "ch-intro");
    assert_eq!(entries[19]["title"], "Apendix");
    assert_eq!(entries[19]["display_title"], "Appendix");
    assert_eq!(parsed["book_birth"]["mode"], "project");
    assert_eq!(parsed["book_birth"]["project"], format!("book_{STEM}.md"));
    let birth_chapters = parsed["book_birth"]["chapters"]
        .as_array()
        .expect("birth chapters");
    assert_eq!(birth_chapters.len(), 17);
    assert_eq!(birth_chapters[0]["block_id"], "ch-intro");
    assert!(
        parsed["book_birth"]["source_chapters"]
            .as_str()
            .expect("source pointer")
            .starts_with(".bob/ref-sources/books/"),
        "{}",
        parsed["book_birth"]
    );
    assert_eq!(parsed["book_birth"]["parent_catalog"], "sase.md");
    assert!(
        !book.vault.join("xlib").exists(),
        "json dry run writes none"
    );
}

#[test]
fn overrides_win_on_dry_run_and_filed_note() {
    let book = fixture("bob-cli-audiobook-overrides-dry", false);
    let output = book.run(&[
        CANONICAL,
        "-T",
        "Custom Title",
        "-A",
        "Jane Doe",
        "-p",
        "2020-01-02",
        "-P",
        "sase",
        "-d",
    ]);
    assert_success(&output);
    let report = stdout(&output);
    for line in [
        "title: Custom Title (override)",
        "author: Jane Doe (override)",
        "published: 2020-01-02 (override)",
        "id: custom_title",
    ] {
        assert!(
            report
                .lines()
                .any(|candidate| candidate.trim() == line.trim()),
            "missing `{line}`:\n{}",
            format_output(&output)
        );
    }

    let book = fixture("bob-cli-audiobook-overrides-create", true);
    let _source = book.stage_source_view();
    let mut command = book.command(&[
        CANONICAL,
        "-T",
        "Custom Title",
        "-A",
        "Jane Doe",
        "-p",
        "2020-01-02",
        "-P",
        "sase",
    ]);
    book.with_store_tools(&mut command);
    let output = command
        .output()
        .expect("run audiobook create with overrides");
    assert_success(&output);
    let note = fs::read_to_string(book.vault.join("ref/books/custom_title.md"))
        .expect("read overridden audiobook reference");
    for field in [
        "title: \"Custom Title\"",
        "author: \"Jane Doe\"",
        "published: 2020-01-02",
    ] {
        assert!(note.contains(field), "missing `{field}`:\n{note}");
    }
    let payload = book.adapter.rendered_article();
    assert_eq!(payload["title"], "Custom Title", "{payload}");
    assert_eq!(
        payload["audiobook"]["authors"],
        serde_json::json!(["Jane Doe"]),
        "{payload}"
    );
}

#[test]
fn create_files_books_reference_and_write_once_audible_snapshot() {
    let book = fixture("bob-cli-audiobook-create", true);
    let source = book.stage_source_view();
    let mut command = book.command(&[CANONICAL, "-P", "sase"]);
    book.with_store_tools(&mut command);
    let output = command.output().expect("run audiobook create");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("created Highlights-ready book dossier PDF"),
        "{report}"
    );
    assert!(
        report.contains(&format!("source: {CANONICAL} (Audible book)")),
        "{report}"
    );
    assert!(report.contains("duration: 6 h 13 min"), "{report}");

    let note = book.note();
    for field in [
        format!("source_url: \"{CANONICAL}\""),
        "author: \"Oliver Burkeman\"".to_string(),
        "narrator: \"Oliver Burkeman\"".to_string(),
        "duration_minutes: 373".to_string(),
        "published: 2021-08-10".to_string(),
        "summary: \"Time Management for Mortals\"".to_string(),
        format!("parent: \"[[book_{STEM}]]\""),
    ] {
        assert!(note.contains(&field), "missing `{field}`:\n{note}");
    }
    assert!(book.vault.join(format!("lib/books/{STEM}.pdf")).is_file());
    let parent =
        fs::read_to_string(book.vault.join("sase.md")).expect("read parent");
    assert!(parent.contains(&format!("book_{STEM}")), "{parent}");

    let payload = book.adapter.rendered_article();
    assert_eq!(payload["kind"], "audiobook", "{payload}");
    assert_eq!(payload["source_url"], CANONICAL, "{payload}");
    assert_eq!(payload["audiobook"]["asin"], ASIN, "{payload}");
    assert_eq!(payload["audiobook"]["duration_minutes"], 373, "{payload}");
    assert_eq!(payload["audiobook"]["access_url"], CANONICAL, "{payload}");
    assert_eq!(
        payload["audiobook"]["cover"], "assets/cover.jpg",
        "{payload}"
    );
    assert_eq!(
        payload["audiobook"]["chapters"].as_array().unwrap().len(),
        22
    );
    assert!(source.is_file());

    if pandoc_available() {
        let pointer = note
            .lines()
            .find_map(|line| line.strip_prefix("source_markdown: "))
            .unwrap_or_else(|| {
                panic!(
                    "source store pointer missing from note:\n{note}\n{report}"
                )
            });
        let store_dir = book
            .vault
            .join(pointer.trim().trim_matches('"'))
            .parent()
            .unwrap()
            .to_path_buf();
        let source_store = fs::read_to_string(store_dir.join("code.json"))
            .expect("code catalog");
        let code: serde_json::Value =
            serde_json::from_str(&source_store).expect("parse code catalog");
        assert_eq!(code["route"], "audiobook", "{code}");
        let snapshot: serde_json::Value = serde_json::from_slice(
            &fs::read(store_dir.join("audible.json"))
                .expect("audible snapshot"),
        )
        .expect("parse Audible snapshot");
        assert!(snapshot["fetched_at"].as_str().is_some(), "{snapshot}");
        assert_eq!(snapshot["catalog"]["title"], TITLE, "{snapshot}");
        assert_eq!(
            snapshot["chapters"]["chapters"].as_array().unwrap().len(),
            22
        );
    }
}

#[test]
fn chapter_failure_is_one_warning_and_fails_open() {
    let book = fixture("bob-cli-audiobook-no-chapters", false);
    book.audible
        .serve("content", 503, "application/json", b"{}");
    let output = book.run(&[CANONICAL, "-P", "sase", "-d"]);
    assert_success(&output);
    assert!(
        stdout(&output).contains("chapters: none"),
        "{}",
        stdout(&output)
    );
    let warnings = warning_lines(&output);
    assert_eq!(warnings.len(), 2, "{}", format_output(&output));
    assert!(
        warnings[0].contains("chapters unavailable: HTTP 503"),
        "{warnings:?}"
    );
    // The chapterless birth still previews its fail-open plan with the
    // single recovery warning.
    assert!(
        warnings[1].contains("no confident chapter source"),
        "{warnings:?}"
    );
    assert!(
        stdout(&output)
            .contains(&format!("book birth: book_{STEM}.md (0 chapters)")),
        "{}",
        format_output(&output)
    );
    assert!(!book.adapter.called());
}

#[test]
fn a_stub_without_json_ld_fails_closed_without_writes() {
    let book = fixture("bob-cli-audiobook-stub", false);
    book.audible.serve_file(
        "catalog",
        200,
        "application/json",
        &audible_fixture("catalog_stub.json"),
    );
    book.audible.serve("page", 404, "text/html", b"");
    let output = book.run(&[CANONICAL, "-P", "sase"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("Audible returned no book metadata"),
        "{}",
        format_output(&output)
    );
    assert!(!book.adapter.called());
    for path in ["xlib", "lib", "ref"] {
        assert!(
            !book.vault.join(path).exists(),
            "{path} must not be written"
        );
    }
}

#[test]
fn a_series_product_refuses_after_catalog_fetch() {
    let book = fixture("bob-cli-audiobook-series", false);
    book.audible.serve_file(
        "catalog",
        200,
        "application/json",
        &audible_fixture("catalog_series.json"),
    );
    let output = book.run(&[CANONICAL, "-P", "sase"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("Audible series are not references"),
        "{}",
        format_output(&output)
    );
    assert_eq!(
        book.audible.requests().len(),
        1,
        "{}",
        book.audible.requests().join("\n")
    );
    assert!(!book.adapter.called());
    assert!(!book.vault.join("xlib").exists());
}

#[test]
fn drm_aax_audio_refuses_before_fetching() {
    let book = fixture("bob-cli-audiobook-aax", false);
    let audio = book.temp.path().join("book.AAXC");
    fs::write(&audio, b"locked").expect("write fixture audio");
    let audio = audio.to_string_lossy().to_string();
    let output = book.run(&[CANONICAL, "-P", "sase", "-a", &audio]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(stderr(&output).contains("Audible AAX/AAXC files are DRM-locked; bob never binds them as companion audio"), "{}", format_output(&output));
    assert!(
        book.audible.requests().is_empty(),
        "no network before refusal"
    );
}

#[test]
fn bare_force_rereads_a_book_as_a_second_reading() {
    let book = fixture("bob-cli-audiobook-reread", true);
    book.stage_source_view();
    let mut first = book.command(&[CANONICAL, "-P", "sase"]);
    book.with_store_tools(&mut first);
    let output = first.output().expect("create first reading");
    assert_success(&output);

    book.stage_source_view();
    let mut reread = book.command(&[CANONICAL, "-f"]);
    book.with_store_tools(&mut reread);
    let output = reread.output().expect("reread audiobook");
    assert_success(&output);
    assert!(
        stdout(&output).contains("reread:"),
        "{}",
        format_output(&output)
    );
    let second =
        fs::read_to_string(book.vault.join(format!("ref/books/{STEM}__v2.md")))
            .expect("read second audiobook reading");
    assert!(
        second.contains(&format!("source_url: \"{CANONICAL}\""))
            && second.contains(&format!("id: {STEM}__v2")),
        "{second}"
    );
    assert!(!book.vault.join(format!("ref/books/{STEM}__v3.md")).exists());
}

#[test]
fn overwrite_upgrades_a_markdown_born_audible_reference_in_place() {
    let book = fixture("bob-cli-audiobook-phase0-upgrade", true);
    let pdf = book.vault.join(format!("lib/books/{STEM}.pdf"));
    write_highlights_pdf(
        &pdf,
        &format!(
            "- status: ready\n- parent: sase\n- title: {TITLE}\n- id: {STEM}\n- source_url: {CANONICAL}\n- author: Oliver Burkeman\n"
        ),
    );
    let sync = bob_command()
        .args(["ref", "sync"])
        .arg(&pdf)
        .env("BOB_DIR", &book.vault)
        .env("BOB_NOW", "2026-12-08 12:00:00")
        .output()
        .expect("file Markdown-born reference");
    assert_success(&sync);
    commit_if_dirty(&book.vault, "file Markdown-born Audible reference");
    let note_before = book.note();
    let task_before = fs::read_to_string(book.vault.join("sase.md"))
        .expect("read task parent")
        .lines()
        .find(|line| line.contains(&format!("book_{STEM}")))
        .expect("reading task")
        .to_string();

    let source = book.stage_source_view();
    let mut command = book.command(&[CANONICAL, "-f", "overwrite"]);
    book.with_store_tools(&mut command);
    let output = command.output().expect("upgrade Markdown-born book");
    assert_success(&output);
    assert!(
        stdout(&output).contains("replaced Highlights-ready PDF"),
        "{}",
        format_output(&output)
    );
    assert!(source.is_file());
    let note_after = book.note();
    for field in [
        format!("id: {STEM}"),
        format!("parent: \"[[book_{STEM}]]\""),
        format!("source_url: \"{CANONICAL}\""),
        "narrator: \"Oliver Burkeman\"".to_string(),
        "duration_minutes: 373".to_string(),
    ] {
        assert!(
            note_after.contains(&field),
            "missing `{field}`:\n{note_after}"
        );
    }
    assert!(!note_before.contains("narrator:"));
    assert!(!book.vault.join(format!("ref/books/{STEM}__v2.md")).exists());
    let task_after = fs::read_to_string(book.vault.join("sase.md"))
        .expect("read task parent")
        .lines()
        .find(|line| line.contains(&format!("book_{STEM}")))
        .expect("reading task retained")
        .to_string();
    assert_eq!(task_after, task_before);
}

#[test]
fn audible_overwrite_promotes_and_previews_replacement_chapters() {
    let book = fixture("bob-cli-audiobook-overwrite-promote", true);
    write_area_note(&book.vault.join("obsidian.md"), "Obsidian");
    commit_if_dirty(&book.vault, "add second parent for overwrite test");
    book.stage_source_view();
    let mut initial = book.command(&[CANONICAL, "-P", "sase", "-W"]);
    book.with_store_tools(&mut initial);
    let created = initial.output().expect("create classic book reading");
    assert_success(&created);
    assert!(!book.vault.join(format!("book_{STEM}.md")).exists());
    let classic_parent =
        fs::read_to_string(book.vault.join("sase.md")).expect("parent");
    assert!(
        classic_parent.contains("^ref-four-thousand-weeks"),
        "{classic_parent}"
    );

    write_file(
        &book.vault.join("related.md"),
        "# Related\n\n- [ ] follow-up #task\n\t- 🪢 **LINKS:** [[sase#^ref-four-thousand-weeks]]\n",
    );
    write_file(
        &book.vault.join("scratch.md"),
        "# Scratch\n\n- 2026-12-08 09:00: mentioned [[sase#^ref-four-thousand-weeks]] in the log\n",
    );
    write_file(
        &book.vault.join("2026-12-08.md"),
        "# 2026-12-08\n\n- [ ] [[sase#^ref-four-thousand-weeks]] Four Thousand Weeks\n",
    );
    write_file(
        &book.vault.join("notes.md"),
        "# Notes\n\nSee [the book](sase.md#^ref-four-thousand-weeks).\n",
    );
    commit_if_dirty(&book.vault, "add promotion consumers");

    let requests_before_mismatch = book.audible.requests().len();
    let mismatch =
        book.run(&[CANONICAL, "-f", "overwrite", "-P", "obsidian", "-d"]);
    assert_eq!(
        mismatch.status.code(),
        Some(2),
        "{}",
        format_output(&mismatch)
    );
    assert!(stderr(&mismatch).contains("reading task lives in sase"));
    assert_eq!(
        book.audible.requests().len(),
        requests_before_mismatch,
        "parent mismatch must refuse before Audible source discovery"
    );

    let preview = book.run(&[CANONICAL, "-f", "overwrite", "-d", "-j"]);
    assert_success(&preview);
    let preview_json: serde_json::Value =
        serde_json::from_slice(&preview.stdout).expect("book overwrite JSON");
    assert_eq!(preview_json["writes"], "none");
    assert_eq!(preview_json["book_overwrite"]["mode"], "classic_promotion");
    assert_eq!(
        preview_json["book_overwrite"]["chapters"]
            .as_array()
            .expect("outline entries")
            .iter()
            .filter(|entry| entry["role"] == "chapter")
            .count(),
        17
    );
    let link_changes = preview_json["book_overwrite"]["link_changes"]
        .as_array()
        .expect("link_changes");
    for (path, from) in [
        ("related.md", "sase#^ref-four-thousand-weeks"),
        ("scratch.md", "sase#^ref-four-thousand-weeks"),
        ("2026-12-08.md", "sase#^ref-four-thousand-weeks"),
        ("notes.md", "sase#^ref-four-thousand-weeks"),
    ] {
        assert!(
            link_changes.iter().any(|change| {
                change["path"] == path && change["from"] == from
            }),
            "preview missing {path} {from}: {link_changes:?}"
        );
    }
    assert!(!book.vault.join(format!("book_{STEM}.md")).exists());

    book.stage_source_view();
    let mut overwrite = book.command(&[CANONICAL, "-f", "overwrite"]);
    book.with_store_tools(&mut overwrite);
    let promoted = overwrite.output().expect("promote classic book");
    assert_success(&promoted);
    let project_path = book.vault.join(format!("book_{STEM}.md"));
    let project = fs::read_to_string(&project_path).expect("project");
    let chapter_tasks: Vec<&str> = project
        .lines()
        .filter(|line| line.contains("#task #chapter"))
        .collect();
    assert_eq!(chapter_tasks.len(), 17, "{project}");
    assert!(project.contains("#task #prj #ref") && project.contains("^prj"));
    let parent =
        fs::read_to_string(book.vault.join("sase.md")).expect("updated parent");
    assert!(!parent.contains("^ref-four-thousand-weeks"), "{parent}");
    let note = book.note();
    assert!(note.contains(&format!("![[book_{STEM}#^prj]]")), "{note}");
    assert!(note.contains("[!chapters]"), "{note}");
    assert!(
        fs::read_to_string(book.vault.join("related.md"))
            .expect("relation")
            .contains(&format!("[[book_{STEM}#^prj]]")),
        "relation consumer follows promotion"
    );
    assert!(
        fs::read_to_string(book.vault.join("scratch.md"))
            .expect("log mention")
            .contains(&format!("[[book_{STEM}#^prj]]")),
        "log mention follows promotion"
    );
    assert!(
        fs::read_to_string(book.vault.join("2026-12-08.md"))
            .expect("daily")
            .contains(&format!("[[book_{STEM}#^prj]]")),
        "daily Task Link follows promotion"
    );
    let notes =
        fs::read_to_string(book.vault.join("notes.md")).expect("markdown link");
    assert!(
        notes.contains(&format!("book_{STEM}")) && notes.contains("^prj"),
        "Markdown link follows promotion: {notes}"
    );

    let project_before_preview =
        fs::read(&project_path).expect("project bytes");
    let note_before_preview =
        fs::read(book.vault.join(format!("ref/books/{STEM}.md")).as_path())
            .expect("note bytes");
    let repeated = book.run(&[CANONICAL, "-f", "overwrite", "-d", "-j"]);
    assert_success(&repeated);
    let repeated_json: serde_json::Value =
        serde_json::from_slice(&repeated.stdout).expect("repeat JSON");
    assert_eq!(
        repeated_json["book_overwrite"]["mode"],
        "reconcile_untouched"
    );
    assert_eq!(repeated_json["writes"], "none");
    assert_eq!(fs::read(&project_path).unwrap(), project_before_preview);
    assert_eq!(
        fs::read(book.vault.join(format!("ref/books/{STEM}.md"))).unwrap(),
        note_before_preview
    );

    book.stage_source_view();
    let mut identical = book.command(&[CANONICAL, "-f", "overwrite"]);
    book.with_store_tools(&mut identical);
    let identical = identical.output().expect("identical overwrite");
    assert_success(&identical);
    let project_after_identical =
        fs::read_to_string(&project_path).expect("identical project");
    assert_eq!(
        project_after_identical.as_bytes(),
        project_before_preview,
        "identical overwrite stays byte-stable"
    );
    let prj_owners = project_after_identical
        .lines()
        .filter(|line| line.contains("^prj") && line.contains("#prj"))
        .count();
    assert_eq!(prj_owners, 1, "identical overwrite keeps one owner");
    let extra_projects: Vec<_> = fs::read_dir(&book.vault)
        .expect("vault")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            name.starts_with("book_")
                && name.ends_with(".md")
                && name != &format!("book_{STEM}.md")
        })
        .collect();
    assert!(
        extra_projects.is_empty(),
        "identical overwrite mints no second project: {extra_projects:?}"
    );
    let note_after_identical =
        fs::read_to_string(book.vault.join(format!("ref/books/{STEM}.md")))
            .expect("note after identical overwrite");
    assert!(
        note_after_identical.contains(&format!("![[book_{STEM}#^prj]]")),
        "identical overwrite keeps the project embed: {note_after_identical}"
    );
    assert!(
        note_after_identical.contains("[!chapters]"),
        "identical overwrite keeps the chapters callout: {note_after_identical}"
    );

    let chapter_file = book.temp.path().join("replacement-chapters.txt");
    write_file(&chapter_file, "Authored Alpha\nAuthored Beta\n");
    let chapter_file = chapter_file.to_str().expect("chapter file path");
    book.stage_source_view();
    let mut authored =
        book.command(&[CANONICAL, "-f", "overwrite", "-c", chapter_file]);
    book.with_store_tools(&mut authored);
    let authored = authored.output().expect("authored chapter overwrite");
    assert_success(&authored);
    let project = fs::read_to_string(&project_path).expect("authored project");
    assert!(
        project.contains("Authored Alpha #task #chapter"),
        "authored overwrite did not replace chapters\n{}\n{project}",
        format_output(&authored)
    );
    assert!(
        project.contains("Authored Beta #task #chapter"),
        "{project}"
    );
    assert_eq!(
        project
            .lines()
            .filter(|line| line.contains("#task #chapter"))
            .count(),
        2,
        "{project}"
    );
    let active_chapter_source_before_progress = book
        .note()
        .lines()
        .find(|line| line.starts_with("source_chapters:"))
        .expect("authored active chapter source")
        .to_string();
    let active_chapter_pointer = active_chapter_source_before_progress
        .split_once(": ")
        .expect("source pointer field")
        .1
        .trim_matches('"')
        .to_string();

    let project_before_progress = fs::read_to_string(&project_path)
        .expect("project before marking progress");
    let alpha = project_before_progress
        .lines()
        .find(|line| line.contains("Authored Alpha #task #chapter"))
        .expect("authored first chapter");
    let progressed = alpha.replacen("- [ ]", "- [x]", 1);
    assert_ne!(alpha, progressed, "chapter should start open");
    fs::write(
        &project_path,
        project_before_progress.replace(alpha, &progressed),
    )
    .expect("mark chapter read");
    commit_if_dirty(&book.vault, "mark an authored chapter read");
    // A read chapter derives `wip` for the promoted book; overwrite refuses
    // until Highlights sync has converged the note and PDF marker.
    let mut progress_sync = bob_command();
    progress_sync
        .args(["ref", "sync", "-w"])
        .arg(book.vault.join(format!("lib/books/{STEM}.pdf")))
        .env("BOB_DIR", &book.vault)
        .env("NO_COLOR", "1")
        .env("BOB_NOW", "2026-12-08 12:00:00")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            book.temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            book.temp.path().join("vault-sync.json"),
        );
    let progress_synced =
        progress_sync.output().expect("sync promoted book progress");
    assert_success(&progress_synced);
    assert!(
        book.note().contains("\nstatus: wip\n"),
        "a read chapter makes the promoted book wip:\n{}",
        book.note()
    );
    commit_if_dirty(&book.vault, "sync promoted book progress");
    let project_before_overwrite = fs::read(&project_path).expect("project");

    let preserve_preview =
        book.run(&[CANONICAL, "-f", "overwrite", "-d", "-j"]);
    assert_success(&preserve_preview);
    let preserve_json: serde_json::Value =
        serde_json::from_slice(&preserve_preview.stdout)
            .expect("preserve JSON");
    assert_eq!(
        preserve_json["book_overwrite"]["mode"],
        "reconcile_protected"
    );
    assert!(!preserve_json["book_overwrite"]["outline_diff"]
        .as_array()
        .expect("outline diff")
        .is_empty());
    assert_eq!(
        preserve_json["book_overwrite"]["reference_chapters_store"],
        preserve_json["book_overwrite"]["chapters_store"]
    );
    assert_ne!(
        preserve_json["book_overwrite"]["reference_chapters_store"],
        active_chapter_pointer
    );
    assert!(preserve_json["book_overwrite"]["read_paths"]
        .as_array()
        .expect("book reconciliation read paths")
        .iter()
        .any(|path| path == &active_chapter_pointer));

    book.stage_source_view();
    let mut preserve = book.command(&[CANONICAL, "-f", "overwrite"]);
    book.with_store_tools(&mut preserve);
    let preserved = preserve.output().expect("preserve chapter progress");
    assert_success(&preserved);
    assert_eq!(
        fs::read(&project_path).expect("preserved project"),
        project_before_overwrite,
        "started chapter task bytes must survive source replacement"
    );
    let preserved_note = book.note();
    let preserved_source = preserved_note
        .lines()
        .find(|line| line.starts_with("source_chapters:"))
        .expect("replacement active chapter source");
    assert_ne!(preserved_source, active_chapter_source_before_progress);
    assert!(
        preserved_note.contains("[[book_four_thousand_weeks#^ch-authored-alpha|Authored Alpha]]")
            && preserved_note.contains("[[book_four_thousand_weeks#^ch-authored-beta|Authored Beta]]"),
        "protected reconciliation keeps the catalog aligned to surviving tasks: {preserved_note}"
    );

    let mut sync = bob_command();
    sync.args(["ref", "sync"])
        .arg(book.vault.join(format!("lib/books/{STEM}.pdf")))
        .env("BOB_DIR", &book.vault)
        .env("NO_COLOR", "1")
        .env("BOB_NOW", "2026-12-08 12:00:00")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            book.temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            book.temp.path().join("vault-sync.json"),
        );
    let synced = sync.output().expect("sync protected book reference");
    assert_success(&synced);
    let note_after_sync = book.note();
    assert!(
        note_after_sync.contains("[[book_four_thousand_weeks#^ch-authored-alpha|Authored Alpha]]")
            && note_after_sync.contains("[[book_four_thousand_weeks#^ch-authored-beta|Authored Beta]]"),
        "later sync keeps the catalog aligned to surviving tasks: {note_after_sync}"
    );
    let whole_book = book.run(&[CANONICAL, "-f", "overwrite", "-W", "-d"]);
    assert_eq!(
        whole_book.status.code(),
        Some(2),
        "{}",
        format_output(&whole_book)
    );
    assert!(
        stderr(&whole_book)
            .contains("cannot convert the chaptered book project"),
        "{}",
        format_output(&whole_book)
    );
}

#[test]
fn dry_run_previews_the_link_to_the_task_that_asked() {
    let run = fixture("bob-cli-audiobook-relate-to", false);
    write_file(
        &run.vault.join("sase_bob.md"),
        "# SASE Bob\n\n- [ ] #task Ask ^ask\n",
    );
    let args = [CANONICAL, "-P", "sase", "-d", "-R", "sase_bob:ask", "-W"];
    let output = run.run(&args);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("\nrelate_to: [[sase_bob#^ask]]\n"),
        "{report}"
    );
    let output = run.run(&[&args[..], &["-j"]].concat());
    assert_success(&output);
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("JSON dry run");
    assert_eq!(report["relate_to"]["link"], "[[sase_bob#^ask]]");
}

#[test]
fn dry_run_says_that_a_book_project_takes_no_link() {
    let run = fixture("bob-cli-audiobook-relate-to-project", false);
    let output =
        run.run(&[CANONICAL, "-P", "sase", "-d", "-R", "sase_bob:ask"]);
    assert_success(&output);
    assert_eq!(
        warning_lines(&output),
        ["warning: -R sase_bob:ask adds no link: a book project or a meeting writes its own links"]
    );
}
