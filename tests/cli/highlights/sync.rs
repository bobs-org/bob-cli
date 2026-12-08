//! Marker frontmatter sync and dirty-note guards.

use crate::support::*;
use std::fs;
use std::path::Path;

#[test]
fn highlights_ref_sync_resolves_relative_library_pdf_paths_before_mapping() {
    let temp = TempDir::new("bob-cli-highlights-ref-relative-library-path");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/relative-library-path.pdf");
    let nested_note = vault.join("ref/chat/relative-library-path.md");
    let flat_note = vault.join("ref/relative-library-path.md");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Relative Library Path\n",
    );

    let relative_pdf = "lib/chat/../chat/relative-library-path.pdf";
    let output = bob_command()
        .arg("ref")
        .arg("sync")
        .arg(relative_pdf)
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .current_dir(&vault)
        .output()
        .expect("dry-run sync with relative library path");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(&format!("note: {}", nested_note.display()))
            && report.contains("note_action: create")
            && report.contains("writes: none"),
        "relative library path should map to its nested reference note:\n{}",
        format_output(&output)
    );
    assert!(
        !flat_note.exists(),
        "dry-run must not create a flat duplicate note"
    );

    let output = bob_command()
        .arg("ref")
        .arg("marker")
        .arg(relative_pdf)
        .env("BOB_DIR", &vault)
        .current_dir(&vault)
        .output()
        .expect("inspect marker with relative library path");

    assert_success(&output);
    assert!(
        stdout(&output).contains(&format!("pdf: {}", pdf.display())),
        "marker should report the absolute, normalized PDF path:\n{}",
        format_output(&output)
    );
}

#[test]
fn highlights_ref_sync_maps_relative_pdf_paths_through_a_symlinked_vault() {
    // The cwd is physical, so from a symlinked vault (or macOS's /var ->
    // /private/var temp dirs) a cwd-relative PDF must still map into lib/.
    let temp = TempDir::new("bob-cli-highlights-ref-symlinked-vault");
    let real_vault = temp.path().join("real-vault");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/chat/symlinked-vault.pdf");
    write_highlights_pdf(
        &real_vault.join("lib/chat/symlinked-vault.pdf"),
        "- status: wip\n- parent: obsidian\n- title: Symlinked Vault\n",
    );
    std::os::unix::fs::symlink(&real_vault, &vault).expect("vault symlink");

    for args in [
        &["sync", "lib/chat/symlinked-vault.pdf", "--dry-run"][..],
        &["marker", "./lib/chat/symlinked-vault.pdf"][..],
    ] {
        let output = bob_command()
            .arg("ref")
            .args(args)
            .env("BOB_DIR", &vault)
            .current_dir(&vault)
            .output()
            .expect("ref command through a symlinked vault");

        assert_success(&output);
        let report = stdout(&output);
        assert!(
            report.contains(&format!("pdf: {}", pdf.display())),
            "{args:?} should keep the configured library spelling:\n{}",
            format_output(&output)
        );
        if args[0] == "sync" {
            assert!(
                report.contains(&format!(
                    "note: {}",
                    vault.join("ref/chat/symlinked-vault.md").display()
                )),
                "sync should map to the nested reference note:\n{}",
                format_output(&output)
            );
        }
    }
}

#[test]
fn highlights_ref_sync_creates_note_frontmatter_from_marker_pdf_note() {
    let temp = TempDir::new("bob-cli-highlights-ref-create");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/systems-performance.pdf");
    let note = vault.join("ref/systems-performance.md");
    let parent_note = vault.join("obsidian.md");
    write_area_note(&parent_note, "Obsidian");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Systems Performance\n- id: systems-performance\n- topics: [linux, performance]\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("run bob highlights sync");

    assert_success(&output);
    let contents = fs::read_to_string(&note).expect("read generated ref note");
    assert!(contents.contains("status: wip\n"), "{contents}");
    assert!(
        contents.contains("parent: \"[[obsidian]]\"\n"),
        "{contents}"
    );
    assert!(contents.contains("type: \"[[ref]]\"\n"), "{contents}");
    assert!(
        contents.contains("title: \"Systems Performance\"\n"),
        "{contents}"
    );
    assert!(
        contents.contains("topics: [linux, performance]\n"),
        "{contents}"
    );
    assert!(contents.contains("id: systems-performance\n"), "{contents}");
    assert!(
        !contents.contains("highlights_marker_fields"),
        "id should not require an unknown-field opt-in:\n{contents}"
    );
    assert!(
        contents.contains("source_pdf: lib/systems-performance.pdf\n"),
        "{contents}"
    );
    assert!(
        contents.contains("![[obsidian#^ref-systems-performance]]\n"),
        "v2 birth should render a managed embed:\n{contents}"
    );
    assert!(
        !contents.contains("#hide ^ref"),
        "v2 birth must not write an in-note tracker:\n{contents}"
    );
    let parent_contents =
        fs::read_to_string(&parent_note).expect("read parent reading task");
    assert!(
        parent_contents.contains(
            "- [/] #task #ref [[ref/systems-performance|Systems Performance]]"
        ) && parent_contents.contains("^ref-systems-performance"),
        "v2 birth should file the reading task in the residence:\n{parent_contents}"
    );
    assert!(
        !parent_contents.contains("⚠️"),
        "a resolvable parent needs no fallback warning:\n{parent_contents}"
    );
    assert!(
        !contents.contains("ref_type:"),
        "top-level library PDFs should not derive ref_type:\n{contents}"
    );
    assert!(contents.contains("highlights_marker_hash: "), "{contents}");
    assert!(contents.contains("highlights_marker_base: "), "{contents}");

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("repeat bob highlights sync");

    assert_success(&output);
    assert!(
        stdout(&output).contains("note_action: none")
            && stdout(&output).contains("writes: none"),
        "bare marker parent should be idempotent:\n{}",
        format_output(&output)
    );
    let repeat_contents =
        fs::read_to_string(&note).expect("read repeat-synced ref note");
    assert!(
        repeat_contents.contains("id: systems-performance\n"),
        "{repeat_contents}"
    );
    assert!(
        !repeat_contents.contains("highlights_marker_fields"),
        "id should remain standard after repeat sync:\n{repeat_contents}"
    );

    let edited = fs::read_to_string(&note)
        .expect("read generated ref note")
        .replace("parent: \"[[obsidian]]\"\n", "parent: obsidian\n");
    write_file(&note, &edited);
    let marker_before = pdf_marker_contents(&pdf);

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("sync bare frontmatter parent");

    assert_success(&output);
    let contents = fs::read_to_string(&note).expect("read normalized ref note");
    assert!(
        contents.contains("parent: \"[[obsidian]]\"\n"),
        "{contents}"
    );
    assert_eq!(pdf_marker_contents(&pdf), marker_before);
}

#[test]
fn highlights_ref_sync_projects_hidden_notes_and_survives_rescan() {
    let temp = TempDir::new("bob-cli-highlights-ref-hidden-notes");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/notes/eat_261016.pdf");
    let note = vault.join("ref/notes/eat_261016.md");
    write_area_note(&vault.join("sase.md"), "SASE");
    write_highlights_pdf(
        &pdf,
        concat!(
            "- status: ready\n",
            "- parent: sase\n",
            "- title: Eat\n",
            "- id: eat_261016\n",
            "- source_note: eat\n",
            "- captured: 2026-10-16T12:00-0400\n",
            "- return_links: true\n",
            "- hidden_notes: 2\n",
        ),
    );

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("sync hidden_notes marker");
    assert_success(&output);
    let contents = fs::read_to_string(&note).expect("read generated ref note");
    assert!(
        contents.contains("hidden_notes: 2\n"),
        "scan projects hidden_notes without an unknown-field warning:\n{contents}"
    );
    assert!(
        !contents.contains("highlights_marker_fields"),
        "hidden_notes is a standard user field:\n{contents}"
    );
    let hidden_pos = contents.find("hidden_notes: 2\n").expect("hidden_notes");
    if let Some(links_pos) = contents.find("return_links: true\n") {
        assert!(
            links_pos < hidden_pos,
            "frontmatter keeps marker extra order:\n{contents}"
        );
    }

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("rescan hidden_notes");
    assert_success(&output);
    let repeat = fs::read_to_string(&note).expect("read rescan ref note");
    assert!(
        repeat.contains("hidden_notes: 2\n"),
        "hidden_notes survives a rescan:\n{repeat}"
    );
}

#[test]
fn highlights_ref_sync_preserves_legacy_research_frontmatter() {
    let temp = TempDir::new("bob-cli-highlights-ref-legacy-research");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/artifact-reference-rendering.pdf");
    let note = vault.join("ref/artifact-reference-rendering.md");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Artifact Reference Rendering\n- research: 202608/artifact_reference_rendering.md\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("run bob highlights sync with legacy research");

    assert_success(&output);
    let contents = fs::read_to_string(&note).expect("read generated ref note");
    assert!(
        contents.contains("research: 202608/artifact_reference_rendering.md\n"),
        "{contents}"
    );
    assert!(!contents.contains("\nid: "), "{contents}");
    assert!(
        !contents.contains("highlights_marker_fields"),
        "legacy research should not require an unknown-field opt-in:\n{contents}"
    );

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("repeat bob highlights sync with legacy research");

    assert_success(&output);
    assert!(
        stdout(&output).contains("note_action: none")
            && stdout(&output).contains("writes: none"),
        "legacy research should be idempotent:\n{}",
        format_output(&output)
    );
    assert!(
        pdf_marker_contents(&pdf)
            .contains("- research: 202608/artifact_reference_rendering.md\n"),
        "legacy research must remain in the PDF marker"
    );
}

#[test]
fn highlights_ref_sync_dry_run_reads_literal_marker_newlines() {
    let temp = TempDir::new("bob-cli-highlights-ref-literal-marker");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/obsidian-docs.pdf");
    let note = vault.join("ref/obsidian-docs.md");
    write_highlights_pdf(&pdf, "");
    set_pdf_marker_literal_contents(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Obsidian Docs\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .arg("--dry-run")
        .env("BOB_DIR", &vault)
        .output()
        .expect("dry-run sync literal marker");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("sync_source: marker")
            && report.contains("note_action: create")
            && report.contains("writes: none"),
        "literal marker should parse as a complete marker list:\n{}",
        format_output(&output)
    );
    assert!(!note.exists(), "dry-run must not create ref note");
}

#[test]
fn highlights_ref_sync_rejects_missing_marker_status_without_note_write() {
    let temp = TempDir::new("bob-cli-highlights-ref-missing-status");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/missing-status.pdf");
    let note = vault.join("ref/missing-status.md");
    write_highlights_pdf(&pdf, "- parent: obsidian\n- title: Missing Status\n");

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("run bob highlights sync");

    assert_eq!(
        output.status.code(),
        Some(1),
        "missing marker status should fail:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("missing required marker key: status"),
        "expected missing status error:\n{}",
        format_output(&output)
    );
    assert!(
        !note.exists(),
        "sync must not create a note on marker error"
    );
}

#[test]
fn highlights_ref_sync_rejects_unsupported_marker_status_without_note_write() {
    let temp = TempDir::new("bob-cli-highlights-ref-unsupported-status");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/unsupported-status.pdf");
    let note = vault.join("ref/unsupported-status.md");
    write_highlights_pdf(&pdf, "- status: queued\n- parent: obsidian\n");

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("run bob highlights sync");

    assert_eq!(
        output.status.code(),
        Some(1),
        "unsupported marker status should fail:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("marker has unsupported status \"queued\""),
        "expected unsupported status error:\n{}",
        format_output(&output)
    );
    assert!(
        !note.exists(),
        "sync must not create a note on marker status error"
    );
}

#[test]
fn highlights_ref_sync_rejects_missing_marker_parent_without_note_write() {
    let temp = TempDir::new("bob-cli-highlights-ref-missing-parent");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/missing-parent.pdf");
    let note = vault.join("ref/missing-parent.md");
    write_highlights_pdf(&pdf, "- status: wip\n- title: Missing Parent\n");

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("run bob highlights sync");

    assert_eq!(
        output.status.code(),
        Some(1),
        "missing marker parent should fail:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("missing required marker key: parent"),
        "expected missing parent error:\n{}",
        format_output(&output)
    );
    assert!(
        !note.exists(),
        "sync must not create a note on marker error"
    );
}

#[test]
fn highlights_ref_sync_rejects_malformed_and_duplicate_marker_lists() {
    let cases = [
        (
            "malformed-marker",
            "status: wip\n- parent: obsidian\n",
            "invalid marker item on line 1",
        ),
        (
            "duplicate-marker-key",
            "- status: wip\n- parent: obsidian\n- Status: read\n",
            "duplicate marker key on line 3",
        ),
        (
            "managed-type-marker-key",
            "- status: wip\n- parent: obsidian\n- type: [[book]]\n",
            "'type' is command-managed",
        ),
        (
            "managed-ref-type-marker-key",
            "- status: wip\n- parent: obsidian\n- ref_type: books\n",
            "'ref_type' is command-managed",
        ),
    ];

    for (name, marker, expected_error) in cases {
        let temp = TempDir::new(&format!("bob-cli-highlights-ref-{name}"));
        let vault = temp.path().join("vault");
        let pdf = vault.join(format!("lib/{name}.pdf"));
        let note = vault.join(format!("ref/{name}.md"));
        write_highlights_pdf(&pdf, marker);

        let output = bob_command()
            .arg("highlights")
            .arg("sync")
            .arg(&pdf)
            .env("BOB_DIR", &vault)
            .output()
            .unwrap_or_else(|error| {
                panic!("run bob highlights sync for {name}: {error}")
            });

        assert_eq!(
            output.status.code(),
            Some(1),
            "invalid marker should fail for {name}:\n{}",
            format_output(&output)
        );
        assert!(
            stderr(&output).contains(expected_error),
            "expected marker validation error for {name}:\n{}",
            format_output(&output)
        );
        assert!(
            !note.exists(),
            "sync must not create a note for invalid marker case {name}"
        );
    }
}

#[test]
fn highlights_ref_sync_refuses_dirty_target_note_before_writing() {
    let temp = TempDir::new("bob-cli-highlights-ref-dirty-note");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/example.pdf");
    let note = vault.join("ref/example.md");
    write_highlights_pdf(&pdf, "- status: wip\n- parent: obsidian\n");
    assert_success(
        &bob_command()
            .arg("highlights")
            .arg("sync")
            .arg(&pdf)
            .env("BOB_DIR", &vault)
            .output()
            .expect("initial highlights sync"),
    );
    git_in(&vault, ["init", "-q"]);
    git_in(&vault, ["config", "user.name", "Test User"]);
    git_in(&vault, ["config", "user.email", "test@example.com"]);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-q", "-m", "initial sync"]);
    let dirty_note = fs::read_to_string(&note)
        .expect("read note")
        .replace("## Highlights\n\n", "Local edit.\n\n## Highlights\n\n")
        .replace("- [/] #task", "- [x] #task");
    write_file(&note, &dirty_note);
    set_pdf_marker_contents(&pdf, "- status: read\n- parent: obsidian\n");

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("sync dirty target note");

    assert_eq!(
        output.status.code(),
        Some(1),
        "dirty target note should fail:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("refusing to modify dirty vault files")
            && stderr(&output).contains("ref/example.md"),
        "expected dirty target report:\n{}",
        format_output(&output)
    );
    assert_eq!(
        fs::read_to_string(&note).expect("read note after refusal"),
        dirty_note
    );
}

#[test]
fn highlights_ref_sync_allows_dirty_tracked_frontmatter_writeback() {
    let temp = TempDir::new("bob-cli-highlights-ref-dirty-frontmatter");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/example.pdf");
    let note = vault.join("ref/example.md");
    write_highlights_pdf(&pdf, "- status: wip\n- parent: obsidian\n");
    assert_success(
        &bob_command()
            .arg("highlights")
            .arg("sync")
            .arg(&pdf)
            .env("BOB_DIR", &vault)
            .output()
            .expect("initial highlights sync"),
    );
    git_in(&vault, ["init", "-q"]);
    git_in(&vault, ["config", "user.name", "Test User"]);
    git_in(&vault, ["config", "user.email", "test@example.com"]);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-q", "-m", "initial sync"]);
    let edited = fs::read_to_string(&note)
        .expect("read ref note")
        .replace("status: wip", "status: read")
        .replace("- [/] #task", "- [x] #task");
    write_file(&note, &edited);

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .arg("--write-pdf")
        .env("BOB_DIR", &vault)
        .output()
        .expect("sync dirty frontmatter");

    assert_success(&output);
    let marker = pdf_marker_contents(&pdf);
    assert!(marker.contains("- status: read\n"), "{marker}");
    let contents = fs::read_to_string(&note).expect("read updated note");
    assert!(contents.contains("status: read\n"), "{contents}");
}

#[test]
fn highlights_ref_sync_sets_created_timestamp_on_new_sidecar_free_note() {
    let temp = TempDir::new("bob-cli-highlights-ref-created-stamp");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/systems-created.pdf");
    let note = vault.join("ref/systems-created.md");
    let parent_note = vault.join("obsidian.md");
    write_area_note(&parent_note, "Obsidian");
    write_highlights_pdf(
        &pdf,
        "- status: ready\n- parent: obsidian\n- title: Systems Created\n",
    );
    let pdf_before = sha256_file(&pdf);

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-03 15:42:18")
        .env("TZ", "America/New_York")
        .output()
        .expect("run bob highlights sync");

    assert_success(&output);
    let contents = fs::read_to_string(&note).expect("read generated ref note");
    assert_eq!(
        contents.matches("created: ").count(),
        1,
        "new note should carry exactly one created field:\n{contents}"
    );
    assert!(
        contents.contains("created: 2026-10-03T15:42:18-0400\n"),
        "{contents}"
    );
    assert!(
        contents.contains("![[obsidian#^ref-systems-created]]\n"),
        "v2 birth should render a managed embed:\n{contents}"
    );
    let parent_contents =
        fs::read_to_string(&parent_note).expect("read parent reading task");
    assert!(
        parent_contents.contains(
            "- [ ] #task #ref [[ref/systems-created|Systems Created]]"
        ) && parent_contents.contains("^ref-systems-created"),
        "v2 birth should file the ready reading task in the residence:\n{parent_contents}"
    );
    assert_eq!(
        sha256_file(&pdf),
        pdf_before,
        "sidecar-free sync must not mutate PDF bytes"
    );
    let base_line = contents
        .lines()
        .find(|line| line.starts_with("highlights_marker_base: "))
        .expect("marker base line");
    assert!(
        !base_line.contains("created"),
        "created must stay out of the marker base snapshot:\n{contents}"
    );
    assert!(
        !contents.contains("highlights_marker_fields"),
        "created must not require a marker-fields opt-in:\n{contents}"
    );

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-04 09:00:00")
        .env("TZ", "America/New_York")
        .output()
        .expect("repeat bob highlights sync at a later clock");

    assert_success(&output);
    assert!(
        stdout(&output).contains("note_action: none")
            && stdout(&output).contains("writes: none"),
        "repeat sync must stay quiet without a PDF-write opt-in:\n{}",
        format_output(&output)
    );
    assert_eq!(
        fs::read_to_string(&note).expect("read repeat-synced ref note"),
        contents,
        "repeat sync at a later clock must preserve the original timestamp"
    );
}

#[test]
fn highlights_ref_sync_preserves_authored_created_and_rejects_marker_created() {
    let temp = TempDir::new("bob-cli-highlights-ref-created-authored");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/authored-created.pdf");
    let note = vault.join("ref/authored-created.md");
    write_highlights_pdf(
        &pdf,
        "- status: ready\n- parent: obsidian\n- title: Authored Created\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-03 15:42:18")
        .env("TZ", "America/New_York")
        .output()
        .expect("create ref note");

    assert_success(&output);
    let generated = fs::read_to_string(&note).expect("read generated ref note");
    assert!(
        generated.contains("created: 2026-10-03T15:42:18-0400\n"),
        "{generated}"
    );

    // Author an older timestamp, then change the marker title: the update
    // must preserve the authored timestamp instead of the current clock.
    write_file(
        &note,
        &generated.replace(
            "created: 2026-10-03T15:42:18-0400\n",
            "created: 2020-01-02T03:04:05-0500\n",
        ),
    );
    set_pdf_marker_contents(
        &pdf,
        "- status: ready\n- parent: obsidian\n- title: Authored Created Revised\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-04 09:00:00")
        .env("TZ", "America/New_York")
        .output()
        .expect("sync marker title change");

    assert_success(&output);
    let contents = fs::read_to_string(&note).expect("read updated ref note");
    assert!(
        contents.contains("title: \"Authored Created Revised\"\n"),
        "{contents}"
    );
    assert!(
        contents.contains("created: 2020-01-02T03:04:05-0500\n"),
        "authored timestamp must survive marker sync:\n{contents}"
    );
    assert!(
        !contents.contains("created: 2026-10-04"),
        "sync must not stamp a fresh timestamp over the authored one:\n{contents}"
    );

    // An older managed note without the field gains none on sync.
    write_file(
        &note,
        &contents.replace("created: 2020-01-02T03:04:05-0500\n", ""),
    );
    set_pdf_marker_contents(
        &pdf,
        "- status: ready\n- parent: obsidian\n- title: Authored Created Again\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-05 09:00:00")
        .env("TZ", "America/New_York")
        .output()
        .expect("sync legacy note without created");

    assert_success(&output);
    let legacy_contents = fs::read_to_string(&note).expect("read legacy note");
    assert!(
        legacy_contents.contains("title: \"Authored Created Again\"\n"),
        "{legacy_contents}"
    );
    assert!(
        !legacy_contents.contains("created: "),
        "sync must not invent created on older notes:\n{legacy_contents}"
    );

    // A marker that carries `created` fails before any note or PDF write.
    set_pdf_marker_contents(
        &pdf,
        "- status: ready\n- parent: obsidian\n- created: 2026-10-06T09:00:00-0400\n",
    );
    let pdf_before = sha256_file(&pdf);

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .output()
        .expect("sync marker with created");

    assert_eq!(
        output.status.code(),
        Some(1),
        "marker created should fail:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output)
            .contains("'created' records reference-note creation time"),
        "expected created diagnostic:\n{}",
        format_output(&output)
    );
    assert_eq!(
        fs::read_to_string(&note).expect("read note after failed sync"),
        legacy_contents,
        "failed marker sync must not write the note"
    );
    assert_eq!(
        sha256_file(&pdf),
        pdf_before,
        "failed marker sync must not write the PDF"
    );
}

#[test]
fn highlights_ref_sync_stamps_completion_date_when_it_closes_ref_task() {
    let temp = TempDir::new("bob-cli-highlights-ref-close-date");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/close-date.pdf");
    let note = vault.join("ref/close-date.md");
    let parent_note = vault.join("obsidian.md");
    write_area_note(&parent_note, "Obsidian");
    write_highlights_pdf(&pdf, "- status: read\n- parent: obsidian\n");

    // A dry run shows the close it is about to generate without writing.
    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg("--dry-run")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-06 09:00:00")
        .output()
        .expect("dry-run close sync");

    assert_success(&output);
    assert!(
        stdout(&output).contains("note_action: create"),
        "dry run should report the close:\n{}",
        format_output(&output)
    );
    assert!(!note.exists(), "dry run must not create the note");

    // A marker-driven close stamps the completion date on the birth reading
    // task in the residence parent.
    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-06 09:00:00")
        .output()
        .expect("close sync");

    assert_success(&output);
    let contents = fs::read_to_string(&note).expect("read closed ref note");
    assert!(contents.contains("status: read\n"), "{contents}");
    assert!(
        contents.contains("![[obsidian#^ref-close-date]]\n"),
        "closed birth should heal the managed embed:\n{contents}"
    );
    let parent_contents =
        fs::read_to_string(&parent_note).expect("read parent reading task");
    assert!(
        parent_contents.contains(
            "- [x] #task #ref [[ref/close-date|close date]] [created::2026-10-06] [completion:: 2026-10-06] ^ref-close-date\n"
        ),
        "sync should stamp the completion date it closed:\n{parent_contents}"
    );

    // The stamp lands exactly once: a repeat sync is a no-op.
    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-07 09:00:00")
        .output()
        .expect("repeat close sync");

    assert_success(&output);
    assert!(
        stdout(&output).contains("note_action: none")
            && stdout(&output).contains("writes: none"),
        "stamped close should settle:\n{}",
        format_output(&output)
    );
    let settled_parent =
        fs::read_to_string(&parent_note).expect("read settled parent task");
    assert_eq!(
        settled_parent.matches("[completion::").count(),
        1,
        "completion date must be stamped exactly once:\n{settled_parent}"
    );

    // A reopen keeps the date, and a user-made close never restamps it.
    let reopened = settled_parent.replace(
        "- [x] #task #ref [[ref/close-date|close date]] [created::2026-10-06] [completion:: 2026-10-06] ^ref-close-date",
        "- [ ] #task #ref [[ref/close-date|close date]] [created::2026-10-06] [completion:: 2026-10-06] ^ref-close-date",
    );
    write_file(&parent_note, &reopened);
    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .arg("--write-pdf")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-08 09:00:00")
        .output()
        .expect("reopen sync");

    assert_success(&output);
    let parent_contents =
        fs::read_to_string(&parent_note).expect("read reopened parent task");
    assert!(
        parent_contents.contains(
            "- [ ] #task #ref [[ref/close-date|close date]] [created::2026-10-06] [completion:: 2026-10-06] ^ref-close-date\n"
        ),
        "reopen must keep the stamped date:\n{parent_contents}"
    );

    let user_closed = parent_contents.replace("- [ ] #task", "- [x] #task");
    write_file(&parent_note, &user_closed);
    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .arg("--write-pdf")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-09 09:00:00")
        .output()
        .expect("user close sync");

    assert_success(&output);
    let parent_contents =
        fs::read_to_string(&parent_note).expect("read user-closed parent");
    assert!(
        parent_contents.contains("[completion:: 2026-10-06] ^ref-close-date"),
        "user-made close must keep the existing date:\n{parent_contents}"
    );
    assert!(
        !parent_contents.contains("2026-10-09"),
        "user-made close must not restamp:\n{parent_contents}"
    );
}

#[test]
fn highlights_ref_sync_stamps_cancellation_date_when_it_cancels_ref_task() {
    let temp = TempDir::new("bob-cli-highlights-ref-cancel-date");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/cancel-date.pdf");
    let note = vault.join("ref/cancel-date.md");
    let parent_note = vault.join("obsidian.md");
    write_area_note(&parent_note, "Obsidian");
    write_highlights_pdf(&pdf, "- status: abandoned\n- parent: obsidian\n");

    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-10-06 09:00:00")
        .output()
        .expect("cancel sync");

    assert_success(&output);
    let contents = fs::read_to_string(&note).expect("read cancelled ref note");
    assert!(contents.contains("status: abandoned\n"), "{contents}");
    assert!(
        contents.contains("![[obsidian#^ref-cancel-date]]\n"),
        "cancelled birth should heal the managed embed:\n{contents}"
    );
    let parent_contents =
        fs::read_to_string(&parent_note).expect("read parent reading task");
    assert!(
        parent_contents.contains(
            "- [-] #task #ref [[ref/cancel-date|cancel date]] [created::2026-10-06] [cancelled:: 2026-10-06] ^ref-cancel-date\n"
        ),
        "sync should stamp the cancellation date it set:\n{parent_contents}"
    );
}

fn set_pdf_marker_literal_contents(path: &Path, marker_contents: &str) {
    let mut doc = lopdf::Document::load(path)
        .unwrap_or_else(|error| panic!("load PDF {}: {error}", path.display()));
    let marker_id = first_text_annotation_id(&doc);
    doc.get_object_mut(marker_id)
        .expect("get marker object")
        .as_dict_mut()
        .expect("marker is dictionary")
        .set("Contents", pdf_literal_string(marker_contents));
    doc.save(path).unwrap_or_else(|error| {
        panic!("write PDF {}: {error}", path.display())
    });
}

fn pdf_literal_string(contents: &str) -> lopdf::Object {
    lopdf::Object::String(
        contents.as_bytes().to_vec(),
        lopdf::StringFormat::Literal,
    )
}
