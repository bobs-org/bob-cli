//! Other highlights scan tests.

use crate::support::*;
use std::fs;
use std::process::Command;

#[test]
fn highlights_ref_scan_treats_later_page_note_as_missing_marker() {
    let temp = TempDir::new("bob-cli-highlights-ref-page-two-marker");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/books/page-two-marker.pdf");
    let note = vault.join("ref/books/page-two-marker.md");
    write_highlights_pdf_pages(
        &pdf,
        &[
            &[],
            &["- status: wip\n- parent: obsidian\n- title: Page Two\n"],
        ],
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .output()
        .expect("dry-run highlights scan");

    assert_eq!(
        output.status.code(),
        Some(1),
        "later page marker-like note should fail:\n{}",
        format_output(&output)
    );
    let report = stdout(&output);
    assert!(
        report.contains(path_str(&pdf))
            && report.contains("plan_error:")
            && report.contains(
                "no standalone /Text note annotations found on page 1"
            ),
        "expected page-1 missing marker error:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("scan completed with 1 per-PDF failure(s)"),
        "expected partial failure stderr:\n{}",
        format_output(&output)
    );
    assert!(!note.exists(), "scan must not write a note on marker error");
}

#[test]
fn highlights_ref_scan_recurses_dry_runs_and_writes_multiple_pdfs() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan");
    let vault = temp.path().join("vault");
    let first_pdf = vault.join("lib/books/systems-performance.pdf");
    let second_pdf = vault.join("lib/papers/rust-book.PDF");
    let first_note = vault.join("ref/books/systems-performance.md");
    let second_note = vault.join("ref/papers/rust-book.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(
        &first_pdf,
        "- status: wip\n- parent: obsidian\n- title: Systems Performance\n",
    );
    write_highlights_pdf(
        &second_pdf,
        "- status: ready\n- parent: obsidian\n- title: Rust Book\n",
    );
    write_file(
        &first_pdf.with_extension("md"),
        "\
## Page 1

- status: wip
- parent: obsidian

---

> First quote.
",
    );
    write_file(
        &second_pdf.with_extension("md"),
        "\
## Page 2

- status: wip
- parent: obsidian

---

> Second quote.
",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .output()
        .expect("dry-run highlights scan");

    assert_success(&output);
    let dry_run = stdout(&output);
    assert!(dry_run.contains("pdf_count: 2"), "{dry_run}");
    assert!(
        dry_run.contains(path_str(&first_note))
            && dry_run.contains(path_str(&second_note)),
        "{dry_run}"
    );
    assert!(dry_run.contains("notes_create: 2"), "{dry_run}");
    assert!(dry_run.contains("writes: none"), "{dry_run}");
    assert!(!first_note.exists(), "dry-run must not create first note");
    assert!(!second_note.exists(), "dry-run must not create second note");

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("write highlights scan");

    assert_success(&output);
    let written = stdout(&output);
    assert!(written.contains("notes_created: 2"), "{written}");
    assert!(written.contains("writes: note"), "{written}");
    let first_contents =
        fs::read_to_string(&first_note).expect("read first note");
    let second_contents =
        fs::read_to_string(&second_note).expect("read second note");
    assert!(
        first_contents.contains("ref_type: books\n")
            && first_contents.contains("> [!quote] First quote.\n"),
        "{first_contents}"
    );
    assert!(
        first_contents.contains("## Highlights\n"),
        "{first_contents}"
    );
    assert!(!first_contents.contains("## Summary\n"), "{first_contents}");
    assert!(
        !first_contents.contains("## My Notes\n"),
        "{first_contents}"
    );
    assert!(
        second_contents.contains("ref_type: papers\n")
            && second_contents.contains("> [!quote] Second quote.\n"),
        "{second_contents}"
    );
    assert!(
        second_contents.contains("## Highlights\n"),
        "{second_contents}"
    );
    assert!(
        !second_contents.contains("## Summary\n"),
        "{second_contents}"
    );
    assert!(
        !second_contents.contains("## My Notes\n"),
        "{second_contents}"
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("repeat highlights scan");

    assert_success(&output);
    let repeated = stdout(&output);
    assert!(repeated.contains("notes_unchanged: 2"), "{repeated}");
    assert!(repeated.contains("writes: none"), "{repeated}");
}

#[test]
fn highlights_ref_scan_intakes_xlib_pdf_and_writes_note_in_same_run() {
    let temp = TempDir::new("bob-cli-highlights-ref-xlib-intake");
    let vault = temp.path().join("vault");
    let source_pdf = vault.join("xlib/chat/intake.pdf");
    let destination_pdf = vault.join("lib/chat/intake.pdf");
    let note = vault.join("ref/chat/intake.md");
    write_highlights_pdf(
        &source_pdf,
        "- status: wip\n- parent: obsidian\n- title: Intake PDF\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("scan xlib intake");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("intake_moves: 1")
            && report.contains(
                "intake: moved xlib/chat/intake.pdf -> lib/chat/intake.pdf"
            )
            && report.contains("notes_created: 1"),
        "expected intake and note write in same scan:\n{report}"
    );
    assert!(!source_pdf.exists(), "scan must move the PDF out of xlib");
    assert!(destination_pdf.is_file(), "scan must move the PDF into lib");
    let contents = fs::read_to_string(&note).expect("read generated note");
    assert!(
        contents.contains("source_pdf: lib/chat/intake.pdf\n"),
        "{contents}"
    );
    assert!(contents.contains("title: \"Intake PDF\"\n"), "{contents}");
}

#[test]
fn highlights_ref_scan_dry_run_previews_xlib_intake_without_writes() {
    let temp = TempDir::new("bob-cli-highlights-ref-xlib-dry-run");
    let vault = temp.path().join("vault");
    let source_pdf = vault.join("xlib/chat/preview.pdf");
    let destination_pdf = vault.join("lib/chat/preview.pdf");
    let note = vault.join("ref/chat/preview.md");
    write_highlights_pdf(
        &source_pdf,
        "- status: wip\n- parent: obsidian\n- title: Preview PDF\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--dry-run")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("dry-run xlib intake");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("intake_moves: 1")
            && report.contains("intake: would-move xlib/chat/preview.pdf -> lib/chat/preview.pdf")
            && report.contains(path_str(&note))
            && report.contains("notes_create: 1")
            && report.contains("writes: none"),
        "expected dry-run to preview intake and reference note:\n{report}"
    );
    assert!(source_pdf.is_file(), "dry-run must leave PDF in xlib");
    assert!(
        !destination_pdf.exists(),
        "dry-run must not move PDF into lib"
    );
    assert!(!note.exists(), "dry-run must not create note");
}

#[test]
fn highlights_ref_scan_intakes_xlib_sidecars_with_pdfs() {
    let temp = TempDir::new("bob-cli-highlights-ref-xlib-sidecars");
    let vault = temp.path().join("vault");
    let markdown_pdf = vault.join("xlib/chat/markdown.pdf");
    let markdown_sidecar = markdown_pdf.with_extension("md");
    let markdown_note = vault.join("ref/chat/markdown.md");
    let markdown_destination = vault.join("lib/chat/markdown.pdf");
    let bundle_pdf = vault.join("xlib/chat/bundle.pdf");
    let bundle = bundle_pdf.with_extension("textbundle");
    let bundle_sidecar = bundle.join("text.md");
    let bundle_note = vault.join("ref/chat/bundle.md");
    let bundle_destination = vault.join("lib/chat/bundle.pdf");

    write_highlights_pdf(
        &markdown_pdf,
        "- status: wip\n- parent: obsidian\n- title: Markdown Sidecar\n",
    );
    write_file(
        &markdown_sidecar,
        "\
## Page 1

- status: wip
- parent: obsidian

---

> Markdown sidecar quote.
",
    );
    write_highlights_pdf(
        &bundle_pdf,
        "- status: wip\n- parent: obsidian\n- title: Bundle Sidecar\n",
    );
    write_file(
        &bundle_sidecar,
        "\
## Page 2

- status: wip
- parent: obsidian

---

> TextBundle sidecar quote.
",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("scan xlib sidecars");

    assert_success(&output);
    let report = stdout(&output);
    assert!(report.contains("intake_moves: 2"), "{report}");
    assert!(markdown_destination.is_file(), "markdown PDF moved");
    assert!(
        markdown_destination.with_extension("md").is_file(),
        "markdown sidecar moved"
    );
    assert!(
        !markdown_pdf.exists() && !markdown_sidecar.exists(),
        "markdown intake files should be gone"
    );
    assert!(bundle_destination.is_file(), "bundle PDF moved");
    assert!(
        bundle_destination
            .with_extension("textbundle")
            .join("text.md")
            .is_file(),
        "textbundle sidecar moved"
    );
    assert!(
        !bundle_pdf.exists() && !bundle.exists(),
        "bundle intake files should be gone"
    );

    let markdown_contents =
        fs::read_to_string(&markdown_note).expect("read markdown note");
    assert!(
        markdown_contents
            .contains("highlights_sidecar: lib/chat/markdown.md\n")
            && markdown_contents
                .contains("> [!quote] Markdown sidecar quote.\n"),
        "{markdown_contents}"
    );
    let bundle_contents =
        fs::read_to_string(&bundle_note).expect("read bundle note");
    assert!(
        bundle_contents.contains(
            "highlights_sidecar: lib/chat/bundle.textbundle/text.md\n"
        ) && bundle_contents.contains("> [!quote] TextBundle sidecar quote.\n"),
        "{bundle_contents}"
    );
}

#[test]
fn highlights_ref_scan_refuses_xlib_intake_conflict_before_writes() {
    let temp = TempDir::new("bob-cli-highlights-ref-xlib-conflict");
    let vault = temp.path().join("vault");
    let source_pdf = vault.join("xlib/chat/conflict.pdf");
    let destination_pdf = vault.join("lib/chat/conflict.pdf");
    let note = vault.join("ref/chat/conflict.md");
    write_highlights_pdf(
        &source_pdf,
        "- status: wip\n- parent: obsidian\n- title: Intake Conflict\n",
    );
    write_highlights_pdf(
        &destination_pdf,
        "- status: ready\n- parent: obsidian\n- title: Archived Conflict\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .output()
        .expect("scan xlib conflict");

    assert_eq!(
        output.status.code(),
        Some(1),
        "conflicting intake should fail:\n{}",
        format_output(&output)
    );
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("xlib intake collision(s) detected before writes")
            && diagnostic.contains("xlib/chat/conflict.pdf")
            && diagnostic.contains("lib/chat/conflict.pdf"),
        "{diagnostic}"
    );
    assert!(
        source_pdf.is_file(),
        "conflict must leave xlib PDF in place"
    );
    assert!(
        destination_pdf.is_file(),
        "conflict must leave library PDF in place"
    );
    assert!(!note.exists(), "conflict must not write a reference note");
}

#[test]
fn highlights_ref_scan_dry_run_reports_valid_and_invalid_pdfs() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-mixed-dry-run");
    let vault = temp.path().join("vault");
    let valid_pdf = vault.join("lib/books/valid.pdf");
    let invalid_pdf = vault.join("lib/papers/invalid.pdf");
    let valid_note = vault.join("ref/books/valid.md");
    let invalid_note = vault.join("ref/papers/invalid.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(
        &valid_pdf,
        "- status: wip\n- parent: obsidian\n- title: Valid PDF\n",
    );
    write_highlights_pdf(
        &invalid_pdf,
        "- parent: obsidian\n- title: Missing Status\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .output()
        .expect("mixed dry-run highlights scan");

    assert_eq!(
        output.status.code(),
        Some(1),
        "mixed dry-run scan should return non-zero:\n{}",
        format_output(&output)
    );
    let report = stdout(&output);
    assert!(report.contains("pdf_count: 2"), "{report}");
    assert!(
        report.contains(path_str(&valid_note))
            && report.contains("notes_create: 1")
            && report.contains("pdfs_planned: 1"),
        "valid PDF should still be planned:\n{report}"
    );
    assert!(
        report.contains(path_str(&invalid_pdf))
            && report
                .contains("plan_error: missing required marker key: status")
            && report.contains("plan_failures: 1")
            && report.contains("scan_failures: 1")
            && report.contains("writes: none"),
        "invalid PDF should be reported without writes:\n{report}"
    );
    assert!(
        stderr(&output).contains("scan completed with 1 per-PDF failure(s)"),
        "expected partial failure stderr:\n{}",
        format_output(&output)
    );
    assert!(!valid_note.exists(), "dry-run must not create valid note");
    assert!(
        !invalid_note.exists(),
        "dry-run must not create invalid note"
    );
}

#[test]
fn highlights_ref_scan_writes_valid_pdfs_despite_invalid_pdf() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-mixed-write");
    let vault = temp.path().join("vault");
    let valid_pdf = vault.join("lib/books/valid.pdf");
    let invalid_pdf = vault.join("lib/papers/invalid.pdf");
    let valid_note = vault.join("ref/books/valid.md");
    let invalid_note = vault.join("ref/papers/invalid.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(
        &valid_pdf,
        "- status: wip\n- parent: obsidian\n- title: Valid PDF\n",
    );
    write_highlights_pdf(
        &invalid_pdf,
        "- parent: obsidian\n- title: Missing Status\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("mixed write highlights scan");

    assert_eq!(
        output.status.code(),
        Some(1),
        "mixed write scan should return non-zero:\n{}",
        format_output(&output)
    );
    let report = stdout(&output);
    assert!(
        report.contains(path_str(&valid_note))
            && report.contains("notes_created: 1")
            && report.contains("write_successes: 1")
            && report.contains("writes: note"),
        "valid PDF should be written:\n{report}"
    );
    assert!(
        report.contains(path_str(&invalid_pdf))
            && report
                .contains("plan_error: missing required marker key: status")
            && report.contains("plan_failures: 1")
            && report.contains("scan_failures: 1"),
        "invalid PDF should be reported:\n{report}"
    );
    assert!(
        stderr(&output).contains("scan completed with 1 per-PDF failure(s)"),
        "expected partial failure stderr:\n{}",
        format_output(&output)
    );
    let valid_contents =
        fs::read_to_string(&valid_note).expect("read valid note");
    assert!(
        valid_contents.contains("title: \"Valid PDF\"\n"),
        "{valid_contents}"
    );
    assert!(
        !invalid_note.exists(),
        "scan must not create a note for invalid PDF"
    );
}

#[test]
fn highlights_ref_scan_default_output_is_concise() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-concise");
    let vault = temp.path().join("vault");
    let create_pdf = vault.join("lib/books/create-note.pdf");
    let update_pdf = vault.join("lib/books/update-me.pdf");
    let settled_pdf = vault.join("lib/books/settled.pdf");
    let create_note = vault.join("ref/books/create-note.md");
    let update_note = vault.join("ref/books/update-me.md");
    let settled_note = vault.join("ref/books/settled.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");

    write_highlights_pdf(
        &create_pdf,
        "- status: wip\n- parent: obsidian\n- title: Create Note\n",
    );
    write_file(
        &create_pdf.with_extension("md"),
        "\
## Page 1

- status: wip
- parent: obsidian

---

> Create highlight.
",
    );
    write_highlights_pdf(
        &update_pdf,
        "- status: wip\n- parent: obsidian\n- title: Update Me\n",
    );
    write_highlights_pdf(
        &settled_pdf,
        "- status: wip\n- parent: obsidian\n- title: Settled\n",
    );
    seed_v1_ref_note(
        &update_note,
        "- [/] #task #ref [[lib/books/update-me.pdf]] #hide ^ref",
    );
    seed_v1_ref_note(
        &settled_note,
        "- [/] #task #ref [[lib/books/settled.pdf]] #hide ^ref",
    );

    assert_success(
        &bob_command()
            .arg("highlights")
            .arg("sync")
            .arg(&update_pdf)
            .env("BOB_DIR", &vault)
            .output()
            .expect("initial update sync"),
    );
    assert_success(
        &bob_command()
            .arg("highlights")
            .arg("sync")
            .arg(&settled_pdf)
            .env("BOB_DIR", &vault)
            .output()
            .expect("initial settled sync"),
    );

    let checked_update = fs::read_to_string(&update_note)
        .expect("read update note")
        .replace("- [/] #task", "- [x] #task");
    write_file(&update_note, &checked_update);
    write_file(
        &update_pdf.with_extension("md"),
        "\
## Page 2

- status: wip
- parent: obsidian

---

> Update highlight.

- #task Import this annotation task.
",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--dry-run")
        .arg("--write-pdfs")
        .env("BOB_DIR", &vault)
        .output()
        .expect("concise dry-run scan");

    assert_success(&output);
    assert_stdout_has_no_ansi(&output);
    let dry_run = stdout(&output);
    assert!(
        dry_run.contains("Scanning 3 PDFs in lib - dry-run"),
        "{dry_run}"
    );
    assert!(
        dry_run.contains("[dry-run] ok  create note")
            && dry_run.contains("would create note")
            && dry_run.contains("1 highlight"),
        "created PDF should render as one concise line:\n{dry_run}"
    );
    assert!(
        dry_run.contains("[dry-run] ok  update me")
            && dry_run.contains("would update note + marker")
            && dry_run.contains("+1 task"),
        "updated PDF should render marker and task context:\n{dry_run}"
    );
    assert!(
        dry_run.contains(
            "3 pdfs - 1 created - 1 updated - 1 unchanged - 2 markers - 1 task - writes: none"
        ),
        "expected concise dry-run summary:\n{dry_run}"
    );
    assert!(
        !dry_run.contains("settled")
            && !dry_run.contains("pdf_count:")
            && !dry_run.contains("sync_source:"),
        "default scan output should suppress unchanged PDFs and verbose keys:\n{dry_run}"
    );
    assert!(!create_note.exists(), "dry-run must not create note");

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--write-pdfs")
        .env("BOB_DIR", &vault)
        .output()
        .expect("concise write scan");

    assert_success(&output);
    let written = stdout(&output);
    assert!(
        written.contains("Scanning 3 PDFs in lib")
            && !written.contains("dry-run"),
        "{written}"
    );
    assert!(
        written.contains("ok  create note")
            && written.contains("created note")
            && written.contains("ok  update me")
            && written.contains("updated note + marker"),
        "write scan should use past-tense concise actions:\n{written}"
    );
    assert!(
        written.contains(
            "3 pdfs - 1 created - 1 updated - 1 unchanged - 2 markers - 1 task - writes: note,pdf"
        ),
        "expected concise write summary:\n{written}"
    );
    assert!(
        !written.contains("settled") && !written.contains("notes_created:"),
        "write scan should keep detailed keys out of default output:\n{written}"
    );
    assert!(create_note.exists(), "write scan should create note");
    assert!(settled_note.exists(), "settled note should remain present");
}

#[test]
fn highlights_ref_scan_default_output_reports_inline_errors() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-concise-errors");
    let vault = temp.path().join("vault");
    let valid_pdf = vault.join("lib/books/valid.pdf");
    let invalid_pdf = vault.join("lib/books/invalid.pdf");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(
        &valid_pdf,
        "- status: wip\n- parent: obsidian\n- title: Valid\n",
    );
    write_highlights_pdf(
        &invalid_pdf,
        "- parent: obsidian\n- title: Invalid\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .output()
        .expect("concise scan with invalid PDF");

    assert_eq!(
        output.status.code(),
        Some(1),
        "invalid PDF should make scan return non-zero:\n{}",
        format_output(&output)
    );
    assert_stdout_has_no_ansi(&output);
    let report = stdout(&output);
    assert!(
        report.contains("error")
            && report.contains("invalid  missing required marker key: status"),
        "invalid PDF should be rendered inline:\n{report}"
    );
    assert!(
        report.contains(
            "2 pdfs - 1 created - 0 updated - 0 unchanged - 0 markers - 0 tasks - 1 failure - writes: none"
        ),
        "expected concise partial-failure summary:\n{report}"
    );
    assert!(
        !report.contains("plan_error:") && !report.contains(path_str(&invalid_pdf)),
        "default failure output should avoid verbose keys and full paths:\n{report}"
    );
    assert!(
        stderr(&output).contains("scan completed with 1 per-PDF failure(s)"),
        "expected partial failure stderr:\n{}",
        format_output(&output)
    );
}

#[test]
fn highlights_ref_scan_continues_after_write_failure() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-write-failure");
    let vault = temp.path().join("vault");
    let fail_pdf = vault.join("lib/books/a-fail.pdf");
    let later_pdf = vault.join("lib/books/b-later.pdf");
    let fail_note = vault.join("ref/books/a-fail.md");
    let later_note = vault.join("ref/books/b-later.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(
        &fail_pdf,
        "- status: wip\n- parent: obsidian\n- title: Fails At Write\n",
    );
    write_highlights_pdf(
        &later_pdf,
        "- status: wip\n- parent: obsidian\n- title: Later Still Writes\n",
    );

    let fail_parent = fail_note.parent().expect("fail note parent");
    let fail_name = fail_note.file_name().expect("fail note filename");
    let output = Command::new("sh")
        .arg("-c")
        .arg(
            "set -eu\n\
             mkdir -p \"$FAIL_PARENT\"\n\
             mkdir \"$FAIL_PARENT/.$FAIL_NAME.$$.tmp\"\n\
             exec \"$BOB_BIN\" highlights scan --verbose\n",
        )
        .env("BOB_BIN", BOB_BIN)
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", TEST_MISSING_CONFIG_FILE)
        .env("FAIL_PARENT", fail_parent)
        .env("FAIL_NAME", fail_name)
        .output()
        .expect("write-failure highlights scan");

    assert_eq!(
        output.status.code(),
        Some(1),
        "write failure scan should return non-zero:\n{}",
        format_output(&output)
    );
    let report = stdout(&output);
    assert!(
        report.contains(path_str(&fail_pdf))
            && report.contains("write_failure:")
            && report.contains("write temporary file"),
        "failed PDF should be reported as a write failure:\n{report}"
    );
    assert!(
        report.contains(path_str(&later_note))
            && report.contains("write_successes: 1")
            && report.contains("write_failures: 1")
            && report.contains("scan_failures: 1")
            && report.contains("writes: note"),
        "later valid PDF should still be written:\n{report}"
    );
    assert!(
        stderr(&output).contains("scan completed with 1 per-PDF failure(s)"),
        "expected partial failure stderr:\n{}",
        format_output(&output)
    );
    assert!(!fail_note.exists(), "failed note must not be installed");
    let later_contents =
        fs::read_to_string(&later_note).expect("read later note");
    assert!(
        later_contents.contains("title: \"Later Still Writes\"\n"),
        "{later_contents}"
    );
}

#[test]
fn highlights_ref_scan_jobs_flag_matches_sequential_output() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-jobs");
    let vault = temp.path().join("vault");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");

    // Spread several PDFs across nested ref types so completion order under
    // parallel planning is unlikely to match the sorted reporting order.
    let specs = [
        ("lib/books/alpha.pdf", "wip", "Alpha", "Alpha quote."),
        ("lib/books/beta.pdf", "ready", "Beta", "Beta quote."),
        ("lib/papers/gamma.pdf", "wip", "Gamma", "Gamma quote."),
        ("lib/papers/delta.pdf", "ready", "Delta", "Delta quote."),
        ("lib/notes/epsilon.pdf", "wip", "Epsilon", "Epsilon quote."),
    ];
    for (rel, status, title, quote) in specs {
        let pdf = vault.join(rel);
        write_highlights_pdf(
            &pdf,
            &format!(
                "- status: {status}\n- parent: obsidian\n- title: {title}\n"
            ),
        );
        write_file(
            &pdf.with_extension("md"),
            &format!(
                "## Page 1\n\n- status: wip\n- parent: obsidian\n\n---\n\n> {quote}\n"
            ),
        );
    }

    let run_scan = |jobs: &str| {
        let output = bob_command()
            .arg("highlights")
            .arg("scan")
            .arg("--verbose")
            .arg("--dry-run")
            .arg("--jobs")
            .arg(jobs)
            .env("BOB_DIR", &vault)
            .output()
            .expect("dry-run highlights scan with --jobs");
        assert_success(&output);
        stdout(&output)
    };

    // Dry-run scan output carries no timestamps, so order-preserving parallel
    // planning must produce byte-identical output regardless of job count.
    let sequential = run_scan("1");
    let parallel = run_scan("4");
    assert_eq!(sequential, parallel, "--jobs must not change scan output");
    assert!(sequential.contains("pdf_count: 5"), "{sequential}");
    assert!(sequential.contains("notes_create: 5"), "{sequential}");

    // Rejecting --jobs 0 keeps the flag meaningful (1 = sequential floor).
    let zero = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--jobs")
        .arg("0")
        .env("BOB_DIR", &vault)
        .output()
        .expect("reject --jobs 0");
    assert!(!zero.status.success(), "--jobs 0 must be rejected");
}

#[test]
fn highlights_ref_scan_allows_duplicate_basenames_in_different_ref_types() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-ref-types");
    let vault = temp.path().join("vault");
    let first_pdf = vault.join("lib/books/example.pdf");
    let second_pdf = vault.join("lib/papers/example.pdf");
    let first_note = vault.join("ref/books/example.md");
    let second_note = vault.join("ref/papers/example.md");
    let old_flat_note = vault.join("ref/example.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(&first_pdf, "- status: wip\n- parent: obsidian\n");
    write_highlights_pdf(&second_pdf, "- status: ready\n- parent: obsidian\n");

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .output()
        .expect("run duplicate basename scan");

    assert_success(&output);
    let first_contents =
        fs::read_to_string(&first_note).expect("read books note");
    let second_contents =
        fs::read_to_string(&second_note).expect("read papers note");
    assert!(
        first_contents.contains("ref_type: books\n"),
        "{first_contents}"
    );
    assert!(
        second_contents.contains("ref_type: papers\n"),
        "{second_contents}"
    );
    assert!(
        !old_flat_note.exists(),
        "nested references must not also write the old flat note"
    );
}

#[test]
fn highlights_ref_scan_detects_same_target_collision_before_writing() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-collision");
    let vault = temp.path().join("vault");
    let first_pdf = vault.join("lib/books/example.pdf");
    let second_pdf = vault.join("lib/books/example.PDF");
    let note = vault.join("ref/books/example.md");
    write_highlights_pdf(&first_pdf, "- status: wip\n- parent: obsidian\n");
    write_highlights_pdf(&second_pdf, "- status: ready\n- parent: obsidian\n");
    if fs::canonicalize(&first_pdf).ok() == fs::canonicalize(&second_pdf).ok() {
        println!(
            "skipped: filesystem treats example.pdf and example.PDF as one file"
        );
        return;
    }

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .output()
        .expect("run collision scan");

    assert_eq!(
        output.status.code(),
        Some(1),
        "same target collision should fail:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("output path collision"),
        "expected collision report:\n{}",
        format_output(&output)
    );
    assert!(
        !note.exists(),
        "scan must not write any note when collisions exist"
    );
}

#[test]
fn highlights_ref_scan_groups_routed_tasks_with_parallel_jobs() {
    let temp = TempDir::new("bob-cli-highlights-ref-routed-scan");
    let vault = temp.path().join("vault");
    let route_note = vault.join("alice.md");
    write_file(&route_note, "---\ntype: [[area]]\n---\n\n# Alice\n");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    for (name, title, task) in [
        ("alpha", "Alpha", "Ask Alice about alpha."),
        ("beta", "Beta", "Ask Alice about beta."),
    ] {
        let pdf = vault.join(format!("lib/books/{name}.pdf"));
        write_highlights_pdf(
            &pdf,
            &format!("- status: wip\n- parent: obsidian\n- title: {title}\n"),
        );
        write_file(
            &pdf.with_extension("md"),
            &format!(
                "\
## Page 1

- status: wip
- parent: obsidian

---

> {title} claim.

- #task {task} @alice
"
            ),
        );
    }

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--jobs")
        .arg("2")
        .env("BOB_DIR", &vault)
        .output()
        .expect("parallel routed scan");

    assert_success(&output);
    let contents = fs::read_to_string(&route_note).expect("read route note");
    assert_eq!(
        contents.matches("#task Ask Alice about alpha.").count(),
        1,
        "{contents}"
    );
    assert_eq!(
        contents.matches("#task Ask Alice about beta.").count(),
        1,
        "{contents}"
    );
    assert_text_order(
        &contents,
        &[
            "#task Ask Alice about alpha.",
            "#task Ask Alice about beta.",
        ],
    );
}

#[test]
fn ref_scan_holds_every_plan_rejecting_a_shared_dirty_route() {
    let temp = TempDir::new("bob-cli-ref-scan-shared-dirty-route");
    let vault = temp.path().join("vault");
    let route_note = vault.join("alice.md");
    write_file(&route_note, "---\nparent: \"[[people]]\"\n---\n\n# Alice\n");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    for (name, title, task) in [
        ("alpha", "Alpha", "Ask Alice about alpha."),
        ("beta", "Beta", "Ask Alice about beta."),
    ] {
        let pdf = vault.join(format!("lib/books/{name}.pdf"));
        write_highlights_pdf(
            &pdf,
            &format!("- status: wip\n- parent: obsidian\n- title: {title}\n"),
        );
        write_file(
            &pdf.with_extension("md"),
            &format!(
                "\
## Page 1

- status: wip
- parent: obsidian

---

> {title} claim.

- #task {task} @alice
"
            ),
        );
    }
    git_in(&vault, ["init", "-q"]);
    git_in(&vault, ["config", "user.name", "Test User"]);
    git_in(&vault, ["config", "user.email", "test@example.com"]);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-q", "-m", "initial sync"]);
    let route_before = fs::read_to_string(&route_note).expect("route note");
    let dirty_route =
        route_before.replace("# Alice\n", "# Alice\n\nLocal route edit.\n");
    write_file(&route_note, &dirty_route);

    let output = run_ref_scan(&vault, &["--jobs", "2", "-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "both plans should hold their shared dirty route and succeed:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["summary"]["held"], 2);
    assert_eq!(document["summary"]["tasks"], 0);
    assert_eq!(document["notes"], serde_json::json!([]));
    let held = document["held"].as_array().expect("held array");
    assert_eq!(held.len(), 2, "{held:?}");
    assert_eq!(held[0]["pdf"], "lib/books/alpha.pdf");
    assert_eq!(held[1]["pdf"], "lib/books/beta.pdf");
    assert!(held.iter().all(|row| {
        row["reason"] == "dirty_targets"
            && row["message"]
                == "dirty vault targets: alice.md · retrying next scan"
    }));
    assert_eq!(
        fs::read_to_string(&route_note).expect("dirty route remains"),
        dirty_route
    );
    assert!(!vault.join("ref/books/alpha.md").exists());
    assert!(!vault.join("ref/books/beta.md").exists());
}

#[test]
fn ref_scan_default_destination_exemption_is_not_shared_with_explicit_route() {
    let temp = TempDir::new("bob-cli-ref-scan-shared-default-explicit");
    let vault = temp.path().join("vault");
    let route_note = vault.join("alice.md");
    let default_pdf = vault.join("lib/books/alpha.pdf");
    let explicit_pdf = vault.join("lib/books/beta.pdf");
    write_file(&route_note, "---\ntype: [[area]]\n---\n\n# Alice\n");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(
        &default_pdf,
        "- status: wip\n- parent: alice\n- title: Alpha\n",
    );
    write_highlights_pdf(
        &explicit_pdf,
        "- status: wip\n- parent: obsidian\n- title: Beta\n",
    );
    write_file(
        &explicit_pdf.with_extension("md"),
        "\
## Page 1

- status: wip
- parent: obsidian

---

> Beta claim.

- #task Send this to Alice. @alice
",
    );
    git_in(&vault, ["init", "-q"]);
    git_in(&vault, ["config", "user.name", "Test User"]);
    git_in(&vault, ["config", "user.email", "test@example.com"]);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-q", "-m", "initial sync"]);
    let dirty_route = "---\ntype: [[area]]\n---\n\n# Alice\n\nLocal edit.\n";
    write_file(&route_note, dirty_route);

    let output = run_ref_scan(&vault, &["-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "book birth parent catalog and explicit route both hold on dirty alice.md:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["summary"]["held"], 2);
    assert_eq!(document["notes"], serde_json::json!([]));
    let held = document["held"].as_array().expect("held array");
    assert_eq!(held.len(), 2, "{held:?}");
    assert_eq!(held[0]["pdf"], "lib/books/alpha.pdf");
    assert_eq!(held[1]["pdf"], "lib/books/beta.pdf");
    assert!(held.iter().all(|row| {
        row["reason"] == "dirty_targets"
            && row["message"]
                == "dirty vault targets: alice.md · retrying next scan"
    }));
    assert!(!vault.join("ref/books/alpha.md").exists());
    assert!(!vault.join("ref/books/beta.md").exists());
    assert_eq!(
        fs::read_to_string(&route_note).expect("dirty route remains"),
        dirty_route
    );
}

#[test]
fn highlights_ref_scan_round_trips_provenance_marker_fields() {
    let temp = TempDir::new("bob-cli-highlights-ref-provenance-round-trip");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/blogs/clipped.pdf");
    let note = vault.join("ref/blogs/clipped.md");
    write_highlights_pdf(
        &pdf,
        "- status: ready\n- parent: obsidian_ref\n- title: Clipped Article\n- id: clipped_article\n- source_url: https://example.com/article\n- author: Jane Doe\n- published: 2026-04-27\n- captured: 2026-10-01\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("--no-hooks")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("scan provenance marker");

    assert_success(&output);
    let report = stdout(&output);
    assert!(report.contains("notes_created: 1"), "{report}");
    let contents = fs::read_to_string(&note).expect("read generated note");
    for needle in [
        "source_url:",
        "https://example.com/article",
        "author:",
        "Jane Doe",
        "published: 2026-04-27",
        "captured: 2026-10-01",
        "id: clipped_article",
    ] {
        assert!(contents.contains(needle), "{needle}:\n{contents}");
    }

    let second = bob_command()
        .arg("highlights")
        .arg("--no-hooks")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("rescan provenance marker");

    assert_success(&second);
    let rerun = stdout(&second);
    assert!(
        rerun.contains("notes_created: 0")
            && rerun.contains("notes_unchanged: 1"),
        "{rerun}"
    );
    assert_eq!(
        fs::read_to_string(&note).expect("read note after rescan"),
        contents,
        "second scan must leave the note unchanged"
    );
}

#[test]
fn highlights_ref_scan_stamps_created_on_category_and_intake_notes() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-created");
    let vault = temp.path().join("vault");
    let first_pdf = vault.join("lib/books/scan-created.pdf");
    let second_pdf = vault.join("lib/papers/scan-created.pdf");
    let intake_pdf = vault.join("xlib/chat/scan-intake.pdf");
    let first_note = vault.join("ref/books/scan-created.md");
    let second_note = vault.join("ref/papers/scan-created.md");
    let intake_note = vault.join("ref/chat/scan-intake.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(
        &first_pdf,
        "- status: ready\n- parent: obsidian\n- title: Scan Created One\n",
    );
    write_highlights_pdf(
        &second_pdf,
        "- status: ready\n- parent: obsidian\n- title: Scan Created Two\n",
    );
    write_highlights_pdf(
        &intake_pdf,
        "- status: ready\n- parent: obsidian\n- title: Scan Intake\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-03 15:42:18")
        .env("TZ", "America/New_York")
        .output()
        .expect("dry-run highlights scan");

    assert_success(&output);
    assert!(
        stdout(&output).contains("writes: none"),
        "dry-run scan must stay read-only:\n{}",
        format_output(&output)
    );
    assert!(!first_note.exists(), "dry-run must not create first note");
    assert!(!second_note.exists(), "dry-run must not create second note");
    assert!(!intake_note.exists(), "dry-run must not create intake note");
    assert!(intake_pdf.is_file(), "dry-run must leave PDF in xlib");

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-03 15:42:18")
        .env("TZ", "America/New_York")
        .output()
        .expect("write highlights scan");

    assert_success(&output);
    assert!(
        stdout(&output).contains("notes_created: 3"),
        "scan should create all three notes:\n{}",
        format_output(&output)
    );
    assert!(!intake_pdf.exists(), "scan must move the PDF out of xlib");
    let first_contents =
        fs::read_to_string(&first_note).expect("read first note");
    let second_contents =
        fs::read_to_string(&second_note).expect("read second note");
    let intake_contents =
        fs::read_to_string(&intake_note).expect("read intake note");
    for contents in [&first_contents, &second_contents, &intake_contents] {
        assert_eq!(
            contents.matches("created: ").count(),
            1,
            "each new scan note should carry exactly one created field:\n{contents}"
        );
        assert!(
            contents.contains("created: 2026-10-03T15:42:18-0400\n"),
            "{contents}"
        );
    }
    assert!(
        first_contents.contains("ref_type: books\n"),
        "{first_contents}"
    );
    assert!(
        second_contents.contains("ref_type: papers\n"),
        "{second_contents}"
    );
    assert!(
        intake_contents.contains("ref_type: chat\n"),
        "{intake_contents}"
    );

    let output = bob_command()
        .arg("ref")
        .arg("list")
        .args(["-R", "all", "-A", "-f", "json"])
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-03 15:42:18")
        .env("TZ", "America/New_York")
        .output()
        .expect("list freshly scanned refs");
    assert_success(&output);
    let document: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("parse ref list JSON");
    let scanned = document["refs"]
        .as_array()
        .expect("refs array")
        .iter()
        .find(|row| row["path"] == "ref/books/scan-created.md")
        .expect("new v1 scan note");
    assert_eq!(scanned["added"], "2026-10-03");
    assert_eq!(scanned["added_source"], "created");
    assert_eq!(scanned["added_at"], "2026-10-03T15:42:18-04:00");

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-04 09:00:00")
        .env("TZ", "America/New_York")
        .output()
        .expect("repeat highlights scan at a later clock");

    assert_success(&output);
    assert!(
        stdout(&output).contains("notes_created: 0"),
        "repeat scan must create nothing:\n{}",
        format_output(&output)
    );
    assert_eq!(
        fs::read_to_string(&first_note).expect("read first note after rescan"),
        first_contents,
        "repeat scan at a later clock must leave notes unchanged"
    );
    assert_eq!(
        fs::read_to_string(&intake_note)
            .expect("read intake note after rescan"),
        intake_contents,
        "repeat scan at a later clock must leave the intake note unchanged"
    );
}

fn assert_note_has_audio_player(contents: &str, vault_audio: &str) {
    assert!(
        contents.contains(&format!("audio: \"[[{vault_audio}]]\"\n")),
        "{contents}"
    );
    assert!(
        contents.contains(&format!("![[{vault_audio}]]\n")),
        "{contents}"
    );
    assert!(
        !contents.contains("highlights_marker_fields:"),
        "audio must not enter marker fields:\n{contents}"
    );
}

#[test]
fn highlights_ref_scan_intakes_pdf_and_mp3_and_embeds_player() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-audio");
    let vault = temp.path().join("vault");
    let source_pdf = vault.join("xlib/chat/listen.pdf");
    let source_audio = vault.join("xlib/chat/listen.mp3");
    let destination_pdf = vault.join("lib/chat/listen.pdf");
    let destination_audio = vault.join("lib/chat/listen.mp3");
    let note = vault.join("ref/chat/listen.md");
    let parent_note = vault.join("obsidian.md");
    write_area_note(&parent_note, "Obsidian");
    write_highlights_pdf(
        &source_pdf,
        "- status: wip\n- parent: obsidian\n- title: Listen PDF\n",
    );
    write_file(&source_audio, "fake-mp3");

    let dry_run = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .output()
        .expect("dry-run audio intake");
    assert_success(&dry_run);
    let dry_report = stdout(&dry_run);
    assert!(
        dry_report.contains("intake_audio_moves: 1")
            && dry_report.contains(
                "intake: would-move xlib/chat/listen.mp3 -> lib/chat/listen.mp3"
            )
            && dry_report.contains("notes_create: 1")
            && dry_report.contains("writes: none"),
        "{dry_report}"
    );
    assert!(source_audio.is_file(), "dry-run must leave audio in xlib");
    assert!(!destination_audio.exists(), "dry-run must not move audio");
    assert!(!note.exists(), "dry-run must not create note");

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-03 15:42:18")
        .env("TZ", "America/New_York")
        .output()
        .expect("scan audio intake");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("intake_audio_moves: 1")
            && report.contains(
                "intake: moved xlib/chat/listen.mp3 -> lib/chat/listen.mp3"
            )
            && report.contains("notes_created: 1"),
        "{report}"
    );
    assert!(!source_pdf.exists() && !source_audio.exists());
    assert!(destination_pdf.is_file() && destination_audio.is_file());
    let contents = fs::read_to_string(&note).expect("read generated note");
    assert_note_has_audio_player(&contents, "lib/chat/listen.mp3");
    assert!(
        contents.contains(
            "![[obsidian#^ref-listen]]\n\n![[lib/chat/listen.mp3]]\n\n## Highlights\n"
        ),
        "v2 birth should anchor audio after the managed embed:\n{contents}"
    );
    let parent_contents =
        fs::read_to_string(&parent_note).expect("read parent reading task");
    assert!(
        parent_contents.contains(
            "- [/] #task #ref [[ref/chat/listen|Listen PDF]]"
        ) && parent_contents.contains("^ref-listen"),
        "v2 birth should file the reading task in the residence:\n{parent_contents}"
    );
    let refs = bob_command()
        .arg("ref")
        .arg("list")
        .args(["-R", "all", "-A", "-f", "json"])
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-03 15:42:18")
        .env("TZ", "America/New_York")
        .output()
        .expect("list freshly scanned v2 ref");
    assert_success(&refs);
    let document: serde_json::Value =
        serde_json::from_slice(&refs.stdout).expect("parse ref list JSON");
    let scanned = document["refs"]
        .as_array()
        .expect("refs array")
        .iter()
        .find(|row| row["path"] == "ref/chat/listen.md")
        .expect("new v2 scan note");
    assert_eq!(scanned["task"]["path"], "obsidian.md");
    assert_eq!(scanned["added"], "2026-10-03");
    assert_eq!(scanned["added_source"], "created");
    assert_eq!(scanned["added_at"], "2026-10-03T15:42:18-04:00");

    let repeat = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("repeat audio scan");
    assert_success(&repeat);
    assert!(
        stdout(&repeat).contains("notes_unchanged: 1"),
        "{}",
        format_output(&repeat)
    );
    assert_eq!(
        fs::read_to_string(&note).expect("read note after repeat"),
        contents
    );
}

#[test]
fn highlights_ref_scan_late_pairs_audio_onto_existing_note() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-late-pair");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/listen.pdf");
    let note = vault.join("ref/chat/listen.md");
    let audio = vault.join("xlib/chat/listen.mp3");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Listen PDF\n",
    );
    assert_success(
        &bob_command()
            .arg("highlights")
            .arg("scan")
            .env("BOB_DIR", &vault)
            .output()
            .expect("initial scan without audio"),
    );
    let before = fs::read_to_string(&note).expect("read note before audio");
    assert!(!before.contains("\naudio:"), "{before}");
    assert!(!before.contains("![[lib/chat/listen.mp3]]"), "{before}");

    write_file(&audio, "fake-mp3");
    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("late-pair scan");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("intake_audio_moves: 1")
            && report.contains(
                "intake: moved xlib/chat/listen.mp3 -> lib/chat/listen.mp3"
            )
            && report.contains("notes_updated: 1"),
        "{report}"
    );
    assert!(!audio.exists(), "late-pair must move audio out of xlib");
    assert!(vault.join("lib/chat/listen.mp3").is_file());
    let contents = fs::read_to_string(&note).expect("read late-paired note");
    assert_note_has_audio_player(&contents, "lib/chat/listen.mp3");

    let without_embed = contents.replace("\n![[lib/chat/listen.mp3]]\n", "\n");
    write_file(&note, &without_embed);
    let repeat = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .output()
        .expect("repeat after user deleted embed");
    assert_success(&repeat);
    let after = fs::read_to_string(&note).expect("read note after deletion");
    assert!(
        after.contains("audio: \"[[lib/chat/listen.mp3]]\"\n"),
        "{after}"
    );
    assert!(
        !after.contains("![[lib/chat/listen.mp3]]"),
        "deleted embed must stay deleted:\n{after}"
    );
}

#[test]
fn highlights_ref_scan_refuses_audio_destination_conflict() {
    let temp = TempDir::new("bob-cli-highlights-ref-scan-audio-conflict");
    let vault = temp.path().join("vault");
    let source_pdf = vault.join("xlib/chat/conflict.pdf");
    let source_audio = vault.join("xlib/chat/conflict.mp3");
    let destination_audio = vault.join("lib/chat/conflict.mp3");
    write_highlights_pdf(
        &source_pdf,
        "- status: wip\n- parent: obsidian\n- title: Conflict PDF\n",
    );
    write_file(&source_audio, "new-audio");
    write_file(&destination_audio, "old-audio");

    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .output()
        .expect("scan audio conflict");
    assert_eq!(
        output.status.code(),
        Some(1),
        "conflicting audio intake should fail:\n{}",
        format_output(&output)
    );
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("xlib intake collision(s) detected before writes")
            && diagnostic.contains("xlib/chat/conflict.mp3")
            && diagnostic.contains("lib/chat/conflict.mp3"),
        "{diagnostic}"
    );
    assert!(source_audio.is_file(), "conflict must leave xlib audio");
    assert_eq!(
        fs::read_to_string(&destination_audio).expect("read library audio"),
        "old-audio"
    );
}

// `bob ref scan --format json` report and writer-lock tests
// (bob-cli-5x cli-scan-json).

/// Pinned clock for `generated_at` assertions.
const SCAN_JSON_NOW: &str = "2026-10-06 12:00:00";

/// Assert JSON object keys appear in wire order, scanning forward from
/// `start_needle` (serde_json parses into a sorted map here, so order must
/// be checked on the raw line, which is what the contract pins).
fn assert_scan_json_key_order(
    output: &std::process::Output,
    start_needle: &str,
    keys: &[&str],
) {
    let text = stdout(output);
    let mut cursor = text.find(start_needle).unwrap_or_else(|| {
        panic!(
            "expected `{start_needle}` in JSON stdout:\n{}",
            format_output(output)
        )
    });
    for key in keys {
        let needle = format!("\"{key}\":");
        let relative = text[cursor..].find(&needle).unwrap_or_else(|| {
            panic!(
                "expected `{needle}` after `{start_needle}`:\n{}",
                format_output(output)
            )
        });
        cursor += relative + needle.len();
    }
}

/// Run `bob ref scan` with a pinned clock, returning the raw output.
fn run_ref_scan(
    vault: &std::path::Path,
    args: &[&str],
) -> std::process::Output {
    bob_command()
        .arg("ref")
        .arg("scan")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .output()
        .expect("run bob ref scan")
}

/// Assert stdout is exactly one JSON line and return the parsed value.
fn scan_json_stdout(output: &std::process::Output) -> serde_json::Value {
    let text = stdout(output);
    assert_eq!(
        text.lines().count(),
        1,
        "JSON stdout must be exactly one line:\n{}",
        format_output(output)
    );
    assert!(
        text.ends_with('\n'),
        "JSON stdout must end with a newline:\n{}",
        format_output(output)
    );
    serde_json::from_str(text.trim()).expect("stdout must parse as JSON")
}

/// Hold the scan writer lock the way a concurrent `bob ref scan` would,
/// returning the open file so the lock stays held.
fn hold_scan_writer_lock(state_dir: &std::path::Path) -> std::fs::File {
    let lock_dir = state_dir.join("bob-cli/ref");
    std::fs::create_dir_all(&lock_dir).expect("create scan lock dir");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_dir.join("scan.lock"))
        .expect("open scan lock");
    fs2::FileExt::try_lock_exclusive(&file).expect("take scan lock");
    file
}

/// Hold `bob_sync.lock` the way vault-sync, nightly, or rename would,
/// returning the open file so the lock stays held.
fn hold_vault_maintenance_lock(path: &std::path::Path) -> std::fs::File {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create vault lock dir");
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .expect("open vault maintenance lock");
    fs2::FileExt::try_lock_exclusive(&file)
        .expect("take vault maintenance lock");
    file
}

#[test]
fn ref_scan_json_success_envelope_names_created_and_updated_notes() {
    let temp = TempDir::new("bob-cli-ref-scan-json-success");
    let vault = temp.path().join("vault");
    let create_pdf = vault.join("lib/chat/fresh_report.pdf");
    let update_pdf = vault.join("lib/chat/standing_memo.pdf");
    let update_note = vault.join("ref/chat/standing_memo.md");
    write_highlights_pdf(
        &update_pdf,
        "- status: wip\n- parent: obsidian\n- title: Standing Memo\n",
    );
    assert_success(&run_ref_scan(&vault, &[]));
    write_highlights_pdf(
        &create_pdf,
        "- status: wip\n- parent: obsidian\n- title: Fresh Report\n",
    );
    set_pdf_marker_contents(
        &update_pdf,
        "- status: wip\n- parent: obsidian\n- title: Standing Memo Revised\n",
    );

    let output = run_ref_scan(&vault, &["-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "json scan should succeed:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).is_empty(),
        "uncontended json scan should be silent on stderr:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_scan_json_key_order(
        &output,
        "{",
        &[
            "ok",
            "schema_version",
            "command",
            "generated_at",
            "mode",
            "write_pdfs",
            "hook",
            "intake",
            "summary",
            "notes",
            "failures",
            "intake_only",
            "queued",
            "held",
        ],
    );
    assert_eq!(document["ok"], true);
    assert_eq!(document["intake_only"], false);
    assert_eq!(document["queued"], serde_json::json!([]));
    assert_eq!(document["held"], serde_json::json!([]));
    assert_eq!(document["schema_version"], 1);
    assert_eq!(document["command"], "ref scan");
    assert_eq!(document["generated_at"], "2026-10-06T12:00:00");
    assert_eq!(document["mode"], "write");
    assert_eq!(document["write_pdfs"], false);
    assert_eq!(
        document["hook"],
        serde_json::json!({"status": "none", "command": null})
    );
    assert_eq!(document["intake"], serde_json::json!([]));
    assert_eq!(
        document["summary"],
        serde_json::json!({
            "pdfs": 2,
            "created": 1,
            "updated": 1,
            "unchanged": 0,
            "markers": 0,
            "tasks": 0,
            "failures": 0,
            "held": 0,
        })
    );
    let notes = document["notes"]
        .as_array()
        .expect("notes must be an array");
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert_scan_json_key_order(
        &output,
        "\"notes\":[",
        &[
            "action",
            "path",
            "title",
            "ref_type",
            "source_pdf",
            "marker",
        ],
    );
    assert_eq!(notes[0]["action"], "create");
    assert_eq!(notes[0]["path"], "ref/chat/fresh_report.md");
    assert_eq!(notes[0]["title"], "Fresh Report");
    assert_eq!(notes[0]["ref_type"], "chat");
    assert_eq!(notes[0]["source_pdf"], "lib/chat/fresh_report.pdf");
    assert_eq!(notes[0]["marker"], false);
    assert_eq!(notes[1]["action"], "update");
    assert_eq!(notes[1]["path"], "ref/chat/standing_memo.md");
    assert_eq!(notes[1]["title"], "Standing Memo Revised");
    assert_eq!(notes[1]["ref_type"], "chat");
    assert_eq!(notes[1]["source_pdf"], "lib/chat/standing_memo.pdf");
    assert_eq!(notes[1]["marker"], false);
    assert_eq!(document["failures"], serde_json::json!([]));
    assert!(
        update_note.is_file(),
        "updated note must still exist after the json scan"
    );

    let list = bob_command()
        .arg("ref")
        .arg("list")
        .arg("-f")
        .arg("json")
        .arg("--all")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .output()
        .expect("run bob ref list");
    assert_success(&list);
    let listed: serde_json::Value =
        serde_json::from_str(stdout(&list).trim()).expect("list JSON");
    let rows = listed["refs"].as_array().expect("refs must be an array");
    assert!(
        rows.iter()
            .any(|row| row["path"] == "ref/chat/fresh_report.md"),
        "scan note path must equal the ref list path:\n{}",
        format_output(&list)
    );
}

#[test]
fn ref_scan_json_partial_failure_reports_pdf_stage_and_message() {
    let temp = TempDir::new("bob-cli-ref-scan-json-partial");
    let vault = temp.path().join("vault");
    let valid_pdf = vault.join("lib/books/valid.pdf");
    let invalid_pdf = vault.join("lib/papers/invalid.pdf");
    let valid_note = vault.join("ref/books/valid.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(
        &valid_pdf,
        "- status: wip\n- parent: obsidian\n- title: Valid PDF\n",
    );
    assert_success(&run_ref_scan(&vault, &[]));
    write_highlights_pdf(
        &invalid_pdf,
        "- parent: obsidian\n- title: Missing Status\n",
    );
    git_in(&vault, ["init", "-q"]);
    git_in(&vault, ["config", "user.name", "Test User"]);
    git_in(&vault, ["config", "user.email", "test@example.com"]);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-q", "-m", "initial sync"]);
    let dirty_note = fs::read_to_string(&valid_note)
        .expect("read valid note")
        .replace("## Highlights\n\n", "Local edit.\n\n## Highlights\n\n");
    write_file(&valid_note, &dirty_note);
    git_in(&vault, ["add", "ref/books/valid.md"]);
    set_pdf_marker_contents(
        &valid_pdf,
        "- status: wip\n- parent: obsidian\n- title: Valid PDF Revised\n",
    );

    let output = run_ref_scan(&vault, &["-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "partial json scan should exit 1:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], false);
    assert_eq!(
        document["summary"],
        serde_json::json!({
            "pdfs": 2,
            "created": 0,
            "updated": 0,
            "unchanged": 0,
            "markers": 0,
            "tasks": 0,
            "failures": 1,
            "held": 1,
        })
    );
    assert_eq!(document["held"].as_array().expect("held array").len(), 1);
    assert_eq!(document["held"][0]["pdf"], "lib/books/valid.pdf");
    assert_eq!(document["held"][0]["reason"], "dirty_targets");
    let failures = document["failures"].as_array().expect("failures array");
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_scan_json_key_order(
        &output,
        "\"failures\":[",
        &["pdf", "stage", "message"],
    );
    assert_eq!(failures[0]["pdf"], "lib/papers/invalid.pdf");
    assert_eq!(failures[0]["stage"], "plan");
    assert!(
        failures[0]["message"]
            .as_str()
            .expect("failure message")
            .contains("missing required marker key: status"),
        "unexpected failure message:\n{}",
        format_output(&output)
    );
    let notes = document["notes"]
        .as_array()
        .expect("notes must be an array");
    assert!(
        notes.is_empty(),
        "the held PDF contributes no note row: {notes:?}"
    );
    assert!(
        valid_note.is_file()
            && fs::read(&valid_note).expect("held note bytes")
                == dirty_note.as_bytes(),
        "the held note must stay untouched"
    );
}

#[test]
fn ref_scan_json_dry_run_plans_intake_without_writing() {
    let temp = TempDir::new("bob-cli-ref-scan-json-dry-run");
    let vault = temp.path().join("vault");
    let source_pdf = vault.join("xlib/chat/preview.pdf");
    let destination_pdf = vault.join("lib/chat/preview.pdf");
    let note = vault.join("ref/chat/preview.md");
    let config = temp.path().join("config.yml");
    let script = temp.path().join("pre-scan");
    let sentinel = temp.path().join("pre-scan-ran");
    let command = shell_single_quote(path_str(&script));
    write_highlights_pdf(
        &source_pdf,
        "- status: wip\n- parent: obsidian\n- title: Preview PDF\n",
    );
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\nprintf ran > {}\n",
            shell_single_quote(path_str(&sentinel))
        ),
    );
    write_file(
        &config,
        "highlights:\n  pre_scan_hook: should-not-use-file-config\n",
    );

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_HIGHLIGHTS_PRE_SCAN_HOOK", &command)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .output()
        .expect("dry-run json scan");
    assert_eq!(
        output.status.code(),
        Some(0),
        "dry-run json scan should succeed:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["mode"], "dry_run");
    assert_eq!(document["write_pdfs"], false);
    assert_eq!(document["hook"]["status"], "would_run");
    assert_eq!(
        document["hook"]["command"].as_str().expect("hook command"),
        command
    );
    assert_eq!(
        document["intake"],
        serde_json::json!([{
            "from": "xlib/chat/preview.pdf",
            "to": "lib/chat/preview.pdf",
        }])
    );
    assert_scan_json_key_order(&output, "\"intake\":[", &["from", "to"]);
    let notes = document["notes"]
        .as_array()
        .expect("notes must be an array");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0]["action"], "create");
    assert_eq!(notes[0]["path"], "ref/chat/preview.md");
    assert!(
        stderr(&output).contains("pre_scan_hook: would-run"),
        "dry-run hook status goes to stderr:\n{}",
        format_output(&output)
    );
    assert!(
        !sentinel.exists(),
        "dry-run must not execute the pre-scan hook"
    );
    assert!(source_pdf.is_file(), "dry-run must leave PDF in xlib");
    assert!(
        !destination_pdf.exists(),
        "dry-run must not move PDF into lib"
    );
    assert!(!note.exists(), "dry-run must not create the note");
}

#[test]
fn ref_scan_json_dirty_note_is_a_successful_hold() {
    let temp = TempDir::new("bob-cli-ref-scan-json-dirty");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/memo.pdf");
    let second_pdf = vault.join("lib/chat/other.pdf");
    let note = vault.join("ref/chat/memo.md");
    let second_note = vault.join("ref/chat/other.md");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Memo\n",
    );
    write_highlights_pdf(
        &second_pdf,
        "- status: ready\n- parent: obsidian\n- title: Other\n",
    );
    assert_success(&run_ref_scan(&vault, &[]));
    git_in(&vault, ["init", "-q"]);
    git_in(&vault, ["config", "user.name", "Test User"]);
    git_in(&vault, ["config", "user.email", "test@example.com"]);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-q", "-m", "initial sync"]);
    let dirty_note = fs::read_to_string(&note)
        .expect("read note")
        .replace("## Highlights\n\n", "Local edit.\n\n## Highlights\n\n");
    write_file(&note, &dirty_note);
    git_in(&vault, ["add", "ref/chat/memo.md"]);
    let dirty_second_note = fs::read_to_string(&second_note)
        .expect("read second note")
        .replace(
            "## Highlights\n\n",
            "Second local edit.\n\n## Highlights\n\n",
        );
    write_file(&second_note, &dirty_second_note);
    set_pdf_marker_contents(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Memo Revised\n",
    );
    set_pdf_marker_contents(
        &second_pdf,
        "- status: ready\n- parent: obsidian\n- title: Other Revised\n",
    );

    let state_dir = temp.path().join("state");
    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .output()
        .expect("dirty json scan");
    assert_eq!(
        output.status.code(),
        Some(0),
        "dirty json scan should hold only this PDF and succeed:\n{}",
        format_output(&output)
    );
    assert!(
        !stderr(&output).contains("bob ref:"),
        "JSON scan output is carried by stdout:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_scan_json_key_order(
        &output,
        "{",
        &[
            "ok",
            "schema_version",
            "command",
            "generated_at",
            "mode",
            "write_pdfs",
            "hook",
            "intake",
            "summary",
            "notes",
            "failures",
            "intake_only",
            "queued",
            "held",
        ],
    );
    assert_eq!(document["ok"], true);
    assert_eq!(document["mode"], "write");
    assert_eq!(document["intake"], serde_json::json!([]));
    assert_eq!(document["intake_only"], false);
    assert_eq!(document["queued"], serde_json::json!([]));
    assert!(document.get("error").is_none());
    assert_eq!(document["failures"], serde_json::json!([]));
    assert_eq!(document["notes"], serde_json::json!([]));
    assert_eq!(
        document["summary"],
        serde_json::json!({
            "pdfs": 2,
            "created": 0,
            "updated": 0,
            "unchanged": 0,
            "markers": 0,
            "tasks": 0,
            "failures": 0,
            "held": 2,
        })
    );
    let held = document["held"].as_array().expect("held array");
    assert_eq!(held.len(), 2, "{held:?}");
    assert_scan_json_key_order(
        &output,
        "\"held\":[",
        &["pdf", "note", "title", "reason", "message"],
    );
    assert_eq!(
        document["held"],
        serde_json::json!([
            {
                "pdf": "lib/chat/memo.pdf",
                "note": "ref/chat/memo.md",
                "title": "Memo Revised",
                "reason": "dirty_targets",
                "message": "dirty vault targets: ref/chat/memo.md · retrying next scan",
            },
            {
                "pdf": "lib/chat/other.pdf",
                "note": "ref/chat/other.md",
                "title": "Other Revised",
                "reason": "dirty_targets",
                "message": "dirty vault targets: ref/chat/other.md · retrying next scan",
            }
        ])
    );
    assert_eq!(
        fs::read(scan_receipt_path(&state_dir))
            .expect("successful scan receipt"),
        stdout(&output).as_bytes(),
        "JSON stdout and the completed-scan receipt must be byte-identical"
    );
    assert_eq!(
        fs::read(&note).expect("dirty note stays unchanged"),
        dirty_note.as_bytes()
    );
    assert_eq!(
        fs::read(&second_note).expect("second dirty note stays unchanged"),
        dirty_second_note.as_bytes()
    );

    let concise = run_ref_scan(&vault, &[]);
    assert_success(&concise);
    assert!(
        stdout(&concise).contains("held"),
        "{}",
        format_output(&concise)
    );
    assert!(
        stdout(&concise).contains("memo"),
        "{}",
        format_output(&concise)
    );
    assert!(
        stdout(&concise).contains("other"),
        "{}",
        format_output(&concise)
    );
    assert!(
        stdout(&concise).contains("retrying next scan"),
        "{}",
        format_output(&concise)
    );
    let verbose = run_ref_scan(&vault, &["--verbose"]);
    assert_success(&verbose);
    assert!(
        stdout(&verbose).contains(&format!("pdf: {}", pdf.display()))
            && stdout(&verbose)
                .contains(&format!("pdf: {}", second_pdf.display()))
            && stdout(&verbose).contains("retrying next scan"),
        "verbose output should name the held PDF and retry:\n{}",
        format_output(&verbose)
    );
}

#[test]
fn ref_scan_json_holds_dirty_pdf_and_writes_clean_independent_pdf() {
    let temp = TempDir::new("bob-cli-ref-scan-dirty-pdf-hold");
    let vault = temp.path().join("vault");
    let dirty_pdf = vault.join("lib/chat/dirty.pdf");
    let clean_pdf = vault.join("lib/chat/clean.pdf");
    let dirty_note = vault.join("ref/chat/dirty.md");
    let clean_note = vault.join("ref/chat/clean.md");
    let ready_marker = "- status: ready\n- parent: obsidian\n";
    write_highlights_pdf(
        &dirty_pdf,
        &format!("{ready_marker}- title: Dirty\n"),
    );
    write_highlights_pdf(
        &clean_pdf,
        &format!("{ready_marker}- title: Clean\n"),
    );
    assert_success(&run_ref_scan(&vault, &[]));
    git_in(&vault, ["init", "-q"]);
    git_in(&vault, ["config", "user.name", "Test User"]);
    git_in(&vault, ["config", "user.email", "test@example.com"]);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-q", "-m", "initial sync"]);

    for note in [&dirty_note, &clean_note] {
        let contents = fs::read_to_string(note).expect("read generated note");
        write_file(
            note,
            &contents.replacen("status: ready", "status: next", 1),
        );
    }
    // Keep the marker intact but add a local annotation page. The plan needs
    // to update the marker from the note, so the dirty PDF itself is a target.
    write_highlights_pdf_pages(
        &dirty_pdf,
        &[
            &[&format!("{ready_marker}- title: Dirty\n")],
            &["Local annotation"],
        ],
    );
    let dirty_pdf_before = fs::read(&dirty_pdf).expect("dirty PDF bytes");
    let dirty_note_before = fs::read(&dirty_note).expect("dirty note bytes");
    let clean_pdf_before = fs::read(&clean_pdf).expect("clean PDF bytes");

    let output = run_ref_scan(&vault, &["-a", "-w", "-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "a dirty PDF must not stop independent scan plans:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert!(document.get("error").is_none());
    assert_eq!(document["summary"]["held"], 1);
    assert_eq!(document["summary"]["failures"], 0);
    assert_eq!(document["held"].as_array().expect("held rows").len(), 1);
    assert_eq!(document["held"][0]["pdf"], "lib/chat/dirty.pdf");
    assert_eq!(document["held"][0]["reason"], "dirty_targets");
    assert!(document["held"][0]["message"]
        .as_str()
        .expect("hold message")
        .contains("retrying next scan"));
    let notes = document["notes"].as_array().expect("notes rows");
    assert_eq!(
        notes.len(),
        1,
        "only clean PDF contributes a note row: {notes:?}"
    );
    assert_eq!(notes[0]["path"], "ref/chat/clean.md");
    assert_eq!(
        fs::read(&dirty_pdf).expect("held PDF unchanged"),
        dirty_pdf_before
    );
    assert_eq!(
        fs::read(&dirty_note).expect("held note unchanged"),
        dirty_note_before
    );
    assert_ne!(
        fs::read(&clean_pdf).expect("clean PDF updated"),
        clean_pdf_before
    );
    assert!(pdf_marker_contents(&clean_pdf).contains("- status: next\n"));
}

#[test]
fn ref_scan_json_scan_busy_when_writer_lock_held() {
    let temp = TempDir::new("bob-cli-ref-scan-json-busy");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/locked.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Locked\n",
    );
    let state_dir = temp.path().join("state");
    let _held = hold_scan_writer_lock(&state_dir);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("busy json scan");
    assert_eq!(
        output.status.code(),
        Some(1),
        "busy json scan should exit 1:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("waiting for another bob ref scan to finish…"),
        "the lock wait line goes to stderr:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], false);
    assert_eq!(document["error"]["code"], "scan_busy");
    assert_eq!(
        document["error"]["message"],
        "another bob ref scan is still running"
    );
    assert_eq!(
        document["error"]["hint"],
        "wait for it to finish, then scan again"
    );
    assert_eq!(document["error"]["paths"], serde_json::json!([]));
}

#[test]
fn ref_scan_json_dry_run_ignores_writer_lock() {
    let temp = TempDir::new("bob-cli-ref-scan-json-dry-run-lock");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/preview.pdf");
    let note = vault.join("ref/chat/preview.md");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Preview PDF\n",
    );
    let state_dir = temp.path().join("state");
    let _held = hold_scan_writer_lock(&state_dir);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("dry-run json scan under lock");
    assert_eq!(
        output.status.code(),
        Some(0),
        "a dry run must ignore the writer lock:\n{}",
        format_output(&output)
    );
    assert!(
        !stderr(&output).contains("waiting for another bob ref scan to finish"),
        "a dry run must not wait on the lock:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["mode"], "dry_run");
    assert!(!note.exists(), "dry-run must not create the note");
}

#[test]
fn ref_scan_json_intake_lists_pdf_only_when_audio_moves_alone() {
    let temp = TempDir::new("bob-cli-ref-scan-json-pdf-only-intake");
    let vault = temp.path().join("vault");
    let library_pdf = vault.join("lib/chat/listen.pdf");
    let library_note = vault.join("ref/chat/listen.md");
    let standalone_audio = vault.join("xlib/chat/listen.mp3");
    let intake_pdf = vault.join("xlib/chat/fresh.pdf");
    write_highlights_pdf(
        &library_pdf,
        "- status: wip\n- parent: obsidian\n- title: Listen PDF\n",
    );
    assert_success(&run_ref_scan(&vault, &[]));
    assert!(library_note.is_file(), "initial scan must create the note");
    write_highlights_pdf(
        &intake_pdf,
        "- status: wip\n- parent: obsidian\n- title: Fresh PDF\n",
    );
    write_file(&standalone_audio, "fake-mp3");

    let dry_run = run_ref_scan(&vault, &["-f", "json", "--dry-run"]);
    assert_eq!(
        dry_run.status.code(),
        Some(0),
        "dry-run json scan should succeed:\n{}",
        format_output(&dry_run)
    );
    let dry_document = scan_json_stdout(&dry_run);
    assert_eq!(
        dry_document["intake"],
        serde_json::json!([{
            "from": "xlib/chat/fresh.pdf",
            "to": "lib/chat/fresh.pdf",
        }]),
        "dry-run intake must exclude the planned audio move:\n{}",
        format_output(&dry_run)
    );
    assert!(
        standalone_audio.is_file(),
        "dry-run must leave standalone audio in xlib"
    );
    assert!(intake_pdf.is_file(), "dry-run must leave the PDF in xlib");

    let output = run_ref_scan(&vault, &["-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "json scan should succeed:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(
        document["intake"],
        serde_json::json!([{
            "from": "xlib/chat/fresh.pdf",
            "to": "lib/chat/fresh.pdf",
        }]),
        "audio still moves but JSON intake lists only the PDF:\n{}",
        format_output(&output)
    );
    assert_scan_json_key_order(&output, "\"intake\":[", &["from", "to"]);
    assert!(
        !standalone_audio.exists(),
        "standalone audio must still move out of xlib"
    );
    assert!(
        vault.join("lib/chat/listen.mp3").is_file(),
        "standalone audio must land beside its library PDF"
    );
    assert!(
        !intake_pdf.exists() && vault.join("lib/chat/fresh.pdf").is_file(),
        "PDF intake must still move"
    );
}

#[test]
fn ref_scan_human_scan_busy_when_writer_lock_held() {
    let temp = TempDir::new("bob-cli-ref-scan-human-busy");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/locked.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Locked\n",
    );
    let state_dir = temp.path().join("state");
    let _held = hold_scan_writer_lock(&state_dir);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("busy human scan");
    assert_eq!(
        output.status.code(),
        Some(1),
        "busy human scan should exit 1:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("waiting for another bob ref scan to finish…")
            && stderr(&output)
                .contains("another bob ref scan is still running"),
        "human mode reports the wait and the failure on stderr:\n{}",
        format_output(&output)
    );
}

#[test]
fn ref_scan_json_lock_busy_when_maintenance_lock_held() {
    let temp = TempDir::new("bob-cli-ref-scan-json-lock-busy");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/locked.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Locked\n",
    );
    let lock_path = temp.path().join("bob_sync.lock");
    let _held = hold_vault_maintenance_lock(&lock_path);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("lock-busy json scan");
    assert_eq!(
        output.status.code(),
        Some(1),
        "lock-busy json scan should exit 1:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("waiting for another vault maintenance run…"),
        "the maintenance lock wait line goes to stderr:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], false);
    assert_eq!(document["error"]["code"], "lock_busy");
    let message = document["error"]["message"].as_str().unwrap_or("");
    assert!(
        message.contains("could not acquire the vault maintenance lock")
            && message.contains(path_str(&lock_path)),
        "JSON lock_busy message must name the lock:\n{}",
        format_output(&output)
    );
    assert_eq!(
        document["error"]["hint"],
        "vault-sync, nightly, or rename held the maintenance lock; wait for it to finish, then scan again"
    );
    assert_eq!(document["error"]["paths"], serde_json::json!([]));
}

#[test]
fn ref_scan_json_dry_run_ignores_maintenance_lock() {
    let temp = TempDir::new("bob-cli-ref-scan-json-dry-run-maint-lock");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/preview.pdf");
    let note = vault.join("ref/chat/preview.md");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Preview PDF\n",
    );
    let lock_path = temp.path().join("bob_sync.lock");
    let _held = hold_vault_maintenance_lock(&lock_path);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("dry-run json scan under maintenance lock");
    assert_eq!(
        output.status.code(),
        Some(0),
        "a dry run must ignore the maintenance lock:\n{}",
        format_output(&output)
    );
    assert!(
        !stderr(&output).contains("waiting for another vault maintenance run"),
        "a dry run must not wait on the maintenance lock:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["mode"], "dry_run");
    assert!(!note.exists(), "dry-run must not create the note");
}

#[test]
fn ref_scan_human_lock_busy_when_maintenance_lock_held() {
    let temp = TempDir::new("bob-cli-ref-scan-human-lock-busy");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/locked.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Locked\n",
    );
    let lock_path = temp.path().join("bob_sync.lock");
    let _held = hold_vault_maintenance_lock(&lock_path);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("lock-busy human scan");
    assert_eq!(
        output.status.code(),
        Some(1),
        "lock-busy human scan should exit 1:\n{}",
        format_output(&output)
    );
    let err = stderr(&output);
    assert!(
        err.contains("waiting for another vault maintenance run…")
            && err.contains("could not acquire the vault maintenance lock")
            && err.contains(path_str(&lock_path)),
        "human mode reports the wait and names the lock on stderr:\n{}",
        format_output(&output)
    );
}

#[test]
fn ref_scan_human_dry_run_ignores_maintenance_lock() {
    let temp = TempDir::new("bob-cli-ref-scan-human-dry-run-maint-lock");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/preview.pdf");
    let note = vault.join("ref/chat/preview.md");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Preview PDF\n",
    );
    let lock_path = temp.path().join("bob_sync.lock");
    let _held = hold_vault_maintenance_lock(&lock_path);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("dry-run human scan under maintenance lock");
    assert_eq!(
        output.status.code(),
        Some(0),
        "a dry run must ignore the maintenance lock:\n{}",
        format_output(&output)
    );
    assert!(
        !stderr(&output).contains("waiting for another vault maintenance run"),
        "a dry run must not wait on the maintenance lock:\n{}",
        format_output(&output)
    );
    assert!(!note.exists(), "dry-run must not create the note");
}

#[test]
fn ref_scan_writes_when_maintenance_lock_is_free() {
    let temp = TempDir::new("bob-cli-ref-scan-free-maint-lock");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/free.pdf");
    let note = vault.join("ref/chat/free.md");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Free Lock\n",
    );
    let lock_path = temp.path().join("bob_sync.lock");

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path)
        .output()
        .expect("writing scan with free maintenance lock");
    assert_eq!(
        output.status.code(),
        Some(0),
        "writing scan with a free maintenance lock should succeed:\n{}",
        format_output(&output)
    );
    assert!(
        !stderr(&output).contains("waiting for another vault maintenance run"),
        "an uncontended scan must not wait on the maintenance lock:\n{}",
        format_output(&output)
    );
    assert!(note.is_file(), "writing scan must still create the note");
}

/// Receipt path for a sandboxed state dir: `<state>/bob-cli/ref/last-scan.json`.
fn scan_receipt_path(state_dir: &std::path::Path) -> std::path::PathBuf {
    state_dir.join("bob-cli/ref/last-scan.json")
}

#[test]
fn ref_scan_json_marker_write_direct_with_status_change() {
    let temp = TempDir::new("bob-cli-ref-scan-json-marker-write");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/status_flip.pdf");
    let note = vault.join("ref/chat/status_flip.md");
    write_highlights_pdf(
        &pdf,
        "- status: ready\n- parent: obsidian\n- title: Status Flip\n",
    );
    assert_success(&run_ref_scan(&vault, &[]));
    let created = fs::read_to_string(&note).expect("read created note");
    assert!(
        created.contains("status: ready"),
        "created note must carry the marker status:\n{created}"
    );
    write_file(&note, &created.replacen("status: ready", "status: next", 1));

    let output = run_ref_scan(&vault, &["--write-pdfs", "-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "marker write-back scan should succeed:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(
        document["summary"],
        serde_json::json!({
            "pdfs": 1,
            "created": 0,
            "updated": 1,
            "unchanged": 0,
            "markers": 1,
            "tasks": 0,
            "failures": 0,
            "held": 0,
        })
    );
    assert_eq!(document["held"], serde_json::json!([]));
    let notes = document["notes"]
        .as_array()
        .expect("notes must be an array");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_scan_json_key_order(
        &output,
        "\"notes\":[",
        &[
            "action",
            "path",
            "title",
            "ref_type",
            "source_pdf",
            "marker",
            "marker_write",
        ],
    );
    assert_eq!(notes[0]["action"], "update");
    assert_eq!(notes[0]["path"], "ref/chat/status_flip.md");
    assert_eq!(notes[0]["marker"], true);
    assert_eq!(
        notes[0]["marker_write"],
        serde_json::json!({
            "mode": "direct",
            "editor_saved_first": false,
            "status": {"from": "ready", "to": "next"},
        })
    );
    assert!(
        pdf_marker_contents(&pdf).contains("- status: next\n"),
        "the marker write must land on the PDF"
    );
}

#[test]
fn ref_scan_json_receipt_matches_stdout() {
    let temp = TempDir::new("bob-cli-ref-scan-json-receipt");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/receipt.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Receipt\n",
    );
    let state_dir = temp.path().join("state");

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .output()
        .expect("json scan with sandboxed state");
    assert_eq!(
        output.status.code(),
        Some(0),
        "json scan should succeed:\n{}",
        format_output(&output)
    );
    let text = stdout(&output);
    let receipt = scan_receipt_path(&state_dir);
    let bytes = fs::read(&receipt).expect("scan must write the receipt");
    assert_eq!(
        bytes,
        text.to_string().into_bytes(),
        "the receipt must be the exact envelope line from stdout"
    );
    let document: serde_json::Value =
        serde_json::from_str(text.trim()).expect("stdout parses as JSON");
    assert_eq!(document["ok"], true);
    assert_eq!(document["schema_version"], 1);
    assert_eq!(document["held"], serde_json::json!([]));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&receipt)
                .expect("receipt metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "the receipt must be mode 0600"
        );
        assert_eq!(
            fs::metadata(receipt.parent().expect("receipt parent"))
                .expect("receipt dir metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700,
            "the receipt directory must be mode 0700"
        );
    }
}

#[test]
fn ref_scan_human_scan_writes_equivalent_receipt() {
    let temp = TempDir::new("bob-cli-ref-scan-human-receipt");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/human.pdf");
    let note = vault.join("ref/chat/human.md");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Human\n",
    );
    let state_dir = temp.path().join("state");

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .output()
        .expect("human scan with sandboxed state");
    assert_eq!(
        output.status.code(),
        Some(0),
        "human scan should succeed:\n{}",
        format_output(&output)
    );
    assert!(note.is_file(), "human scan must still create the note");
    let report = stdout(&output);
    assert!(
        report.contains("Scanning 1 PDF in lib"),
        "human stdout keeps the display lines:\n{report}"
    );
    let receipt: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(scan_receipt_path(&state_dir))
            .expect("human scan must write the receipt"),
    )
    .expect("receipt parses as JSON");
    assert_eq!(receipt["ok"], true);
    assert_eq!(receipt["schema_version"], 1);
    assert_eq!(receipt["command"], "ref scan");
    assert_eq!(receipt["mode"], "write");
    assert_eq!(receipt["intake_only"], false);
    assert_eq!(receipt["summary"]["pdfs"], 1);
    assert_eq!(receipt["summary"]["created"], 1);
    assert_eq!(receipt["summary"]["held"], 0);
    assert_eq!(receipt["held"], serde_json::json!([]));
    let notes = receipt["notes"].as_array().expect("notes array");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0]["path"], "ref/chat/human.md");
}

#[test]
fn ref_scan_json_dry_run_writes_no_receipt() {
    let temp = TempDir::new("bob-cli-ref-scan-json-dry-run-receipt");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/preview.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Preview\n",
    );
    let state_dir = temp.path().join("state");

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .output()
        .expect("dry-run json scan");
    assert_eq!(
        output.status.code(),
        Some(0),
        "dry-run json scan should succeed:\n{}",
        format_output(&output)
    );
    let _ = scan_json_stdout(&output);
    assert!(
        !scan_receipt_path(&state_dir).exists(),
        "a dry run must not write the scan receipt"
    );
}

#[test]
fn ref_scan_json_lock_busy_writes_no_receipt() {
    let temp = TempDir::new("bob-cli-ref-scan-json-busy-receipt");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/locked.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Locked\n",
    );
    let state_dir = temp.path().join("state");
    let _held = hold_scan_writer_lock(&state_dir);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("busy json scan");
    assert_eq!(
        output.status.code(),
        Some(1),
        "busy json scan should exit 1:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["error"]["code"], "scan_busy");
    assert!(
        !scan_receipt_path(&state_dir).exists(),
        "a scan that never got the lock must not write the receipt"
    );
}

#[test]
fn ref_scan_json_hard_failure_writes_error_receipt() {
    // Output collisions are now prelock: they must not replace the receipt.
    // Post-lock hard-failure receipt coverage lives in scan_interleave.
    let temp = TempDir::new("bob-cli-ref-scan-json-collision-receipt");
    let vault = temp.path().join("vault");
    let first_pdf = vault.join("lib/chat/memo.pdf");
    let second_pdf = vault.join("lib/chat/memo.PDF");
    write_highlights_pdf(&first_pdf, "- status: wip\n- parent: obsidian\n");
    write_highlights_pdf(&second_pdf, "- status: ready\n- parent: obsidian\n");
    if fs::canonicalize(&first_pdf).ok() == fs::canonicalize(&second_pdf).ok() {
        println!(
            "skipped: filesystem treats memo.pdf and memo.PDF as one file"
        );
        return;
    }
    let state_dir = temp.path().join("state");

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .output()
        .expect("collision json scan");
    assert_eq!(
        output.status.code(),
        Some(1),
        "collision json scan should exit 1:\n{}",
        format_output(&output)
    );
    let text = stdout(&output);
    assert!(
        !scan_receipt_path(&state_dir).exists(),
        "an output collision is now a prelock failure and must not write a receipt"
    );
    let document: serde_json::Value =
        serde_json::from_str(text.trim()).expect("stdout parses as JSON");
    assert_eq!(document["ok"], false);
    assert_eq!(document["error"]["code"], "output_collision");
    assert!(
        document.get("held").is_none(),
        "the error envelope has no held field:\n{text}"
    );
}

#[test]
fn ref_scan_human_hard_failure_writes_error_receipt() {
    let temp = TempDir::new("bob-cli-ref-scan-human-collision-receipt");
    let vault = temp.path().join("vault");
    let first_pdf = vault.join("lib/chat/memo.pdf");
    let second_pdf = vault.join("lib/chat/memo.PDF");
    write_highlights_pdf(&first_pdf, "- status: wip\n- parent: obsidian\n");
    write_highlights_pdf(&second_pdf, "- status: ready\n- parent: obsidian\n");
    if fs::canonicalize(&first_pdf).ok() == fs::canonicalize(&second_pdf).ok() {
        println!(
            "skipped: filesystem treats memo.pdf and memo.PDF as one file"
        );
        return;
    }
    let state_dir = temp.path().join("state");

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .output()
        .expect("collision human scan");
    assert_eq!(
        output.status.code(),
        Some(1),
        "collision human scan should exit 1:\n{}",
        format_output(&output)
    );
    assert!(
        !scan_receipt_path(&state_dir).exists(),
        "an output collision is now a prelock failure and must not write a receipt"
    );
    assert!(
        stderr(&output).contains("output path collision"),
        "human mode still reports the collision:\n{}",
        format_output(&output)
    );
}

#[test]
fn ref_scan_json_no_work_ignores_held_locks_and_writes_no_receipt() {
    let temp = TempDir::new("bob-cli-ref-scan-json-nowork-locks");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/stable.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Stable\n",
    );
    let state_dir = temp.path().join("state");
    let lock_path = temp.path().join("bob_sync.lock");
    assert_success(
        &bob_command()
            .arg("ref")
            .arg("scan")
            .env("BOB_DIR", &vault)
            .env("BOB_NOW", SCAN_JSON_NOW)
            .env("XDG_STATE_HOME", &state_dir)
            .env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path)
            .output()
            .expect("initial writing scan"),
    );
    let receipt_before = fs::read(scan_receipt_path(&state_dir))
        .expect("initial writing scan writes a receipt");
    let _scan_lock = hold_scan_writer_lock(&state_dir);
    let _maint_lock = hold_vault_maintenance_lock(&lock_path);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("no-work json scan under both locks");
    assert_eq!(
        output.status.code(),
        Some(0),
        "a converged writing scan must finish without either lock:\n{}",
        format_output(&output)
    );
    let err = stderr(&output);
    assert!(
        !err.contains("waiting for another bob ref scan to finish")
            && !err.contains("waiting for another vault maintenance run"),
        "no-work scans must not wait on either lock:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["mode"], "write");
    assert_eq!(document["summary"]["unchanged"], 1);
    assert_eq!(
        fs::read(scan_receipt_path(&state_dir)).expect("receipt remains"),
        receipt_before,
        "a lock-free no-work scan must leave the previous receipt untouched"
    );
}

#[test]
fn ref_scan_human_no_work_ignores_held_locks() {
    let temp = TempDir::new("bob-cli-ref-scan-human-nowork-locks");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/stable.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Stable\n",
    );
    let state_dir = temp.path().join("state");
    let lock_path = temp.path().join("bob_sync.lock");
    assert_success(
        &bob_command()
            .arg("ref")
            .arg("scan")
            .env("BOB_DIR", &vault)
            .env("BOB_NOW", SCAN_JSON_NOW)
            .env("XDG_STATE_HOME", &state_dir)
            .env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path)
            .output()
            .expect("initial writing scan"),
    );
    let _scan_lock = hold_scan_writer_lock(&state_dir);
    let _maint_lock = hold_vault_maintenance_lock(&lock_path);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("--verbose")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("no-work human scan under both locks");
    assert_eq!(
        output.status.code(),
        Some(0),
        "a converged writing scan must finish without either lock:\n{}",
        format_output(&output)
    );
    let err = stderr(&output);
    assert!(
        !err.contains("waiting for another bob ref scan to finish")
            && !err.contains("waiting for another vault maintenance run"),
        "no-work scans must not wait on either lock:\n{}",
        format_output(&output)
    );
    let report = stdout(&output);
    assert!(
        report.contains("notes_unchanged: 1"),
        "write-mode summary is preserved on the lock-free path:\n{report}"
    );
}

#[test]
fn ref_sync_writes_no_receipt() {
    let temp = TempDir::new("bob-cli-ref-sync-no-receipt");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/memo.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Memo\n",
    );
    assert_success(&run_ref_scan(&vault, &[]));
    let state_dir = temp.path().join("state");

    let output = bob_command()
        .arg("ref")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .output()
        .expect("ref sync");
    assert_eq!(
        output.status.code(),
        Some(0),
        "ref sync should succeed:\n{}",
        format_output(&output)
    );
    assert!(
        !scan_receipt_path(&state_dir).exists(),
        "ref sync must never write the scan receipt"
    );
}

#[test]
fn ref_scan_json_receipt_failure_only_warns() {
    let temp = TempDir::new("bob-cli-ref-scan-json-receipt-warn");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/receipt.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Receipt\n",
    );
    let state_dir = temp.path().join("state");
    let receipt = scan_receipt_path(&state_dir);
    fs::create_dir_all(receipt.parent().expect("receipt parent"))
        .expect("create receipt dir");
    fs::create_dir_all(&receipt).expect("block the receipt with a directory");

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .output()
        .expect("json scan with blocked receipt");
    assert_eq!(
        output.status.code(),
        Some(0),
        "a receipt failure must not change the exit code:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert!(
        stderr(&output).contains("could not write scan receipt"),
        "a receipt failure warns on stderr:\n{}",
        format_output(&output)
    );
}

#[test]
fn ref_scan_reports_parent_reverts_when_residence_overwrites_a_present_parent()
{
    let temp = TempDir::new("bob-cli-ref-scan-parent-revert");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/books/moved.pdf");
    let note = vault.join("ref/books/moved.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_area_note(&vault.join("sase.md"), "Sase");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Moved\n",
    );

    assert_success(&run_ref_scan(&vault, &[]));
    let born = fs::read_to_string(&note).expect("born note");
    assert!(
        born.contains("parent: \"[[book_moved]]\""),
        "books birth projects the book project residence: {born}"
    );
    write_file(
        &note,
        &born.replace("parent: \"[[book_moved]]\"", "parent: \"[[sase]]\""),
    );

    let dry = run_ref_scan(&vault, &["-d", "-f", "json"]);
    assert_eq!(
        dry.status.code(),
        Some(0),
        "dry-run json should succeed:\n{}",
        format_output(&dry)
    );
    let dry_doc = scan_json_stdout(&dry);
    assert_eq!(
        dry_doc["parent_reverts"],
        serde_json::json!([{
            "note": "ref/books/moved.md",
            "frontmatter_parent": "sase",
            "residence": "book_moved",
            "honor": "bob ref reparent moved sase",
        }])
    );
    assert_scan_json_key_order(
        &dry,
        "{",
        &[
            "ok",
            "schema_version",
            "command",
            "generated_at",
            "mode",
            "write_pdfs",
            "hook",
            "intake",
            "summary",
            "notes",
            "failures",
            "intake_only",
            "queued",
            "parent_reverts",
            "held",
        ],
    );

    let human = run_ref_scan(&vault, &["-d"]);
    assert_success(&human);
    let report = stdout(&human);
    assert!(
        report.contains(
            "revert  ref/books/moved.md  parent sase → book_moved · honor with bob ref reparent moved sase"
        ),
        "human dry-run should name the revert:\n{report}"
    );

    let write = run_ref_scan(&vault, &["-f", "json"]);
    assert_eq!(
        write.status.code(),
        Some(0),
        "writing json should succeed:\n{}",
        format_output(&write)
    );
    let write_doc = scan_json_stdout(&write);
    assert_eq!(
        write_doc["parent_reverts"][0]["honor"],
        "bob ref reparent moved sase"
    );
    let rewritten = fs::read_to_string(&note).expect("rewritten note");
    assert!(
        rewritten.contains("parent: \"[[book_moved]]\""),
        "scan repairs parent from residence: {rewritten}"
    );
}

#[test]
fn ref_scan_stays_quiet_when_it_only_fills_a_missing_parent() {
    let temp = TempDir::new("bob-cli-ref-scan-parent-fill");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/books/filled.pdf");
    let note = vault.join("ref/books/filled.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Filled\n",
    );

    assert_success(&run_ref_scan(&vault, &[]));
    let born = fs::read_to_string(&note).expect("born note");
    write_file(&note, &born.replace("parent: \"[[book_filled]]\"\n", ""));

    let json = run_ref_scan(&vault, &["-f", "json"]);
    assert_eq!(
        json.status.code(),
        Some(0),
        "json fill should succeed:\n{}",
        format_output(&json)
    );
    let document = scan_json_stdout(&json);
    assert!(
        document.get("parent_reverts").is_none(),
        "missing parent fills stay off the envelope:\n{document}"
    );

    let human = run_ref_scan(&vault, &["-d"]);
    assert_success(&human);
    let report = stdout(&human);
    assert!(
        !report.contains("revert  "),
        "missing parent fills stay quiet:\n{report}"
    );
    let filled = fs::read_to_string(&note).expect("filled note");
    assert!(
        filled.contains("parent: \"[[book_filled]]\""),
        "scan still fills missing parent: {filled}"
    );
}
