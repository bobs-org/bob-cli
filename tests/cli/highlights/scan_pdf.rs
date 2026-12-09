//! Scoped `bob ref scan --pdf` tests.

use crate::support::*;
use std::fs;
use std::path::{Path, PathBuf};

const SCAN_JSON_NOW: &str = "2026-10-06T12:00:00";

fn run_ref_scan(vault: &Path, args: &[&str]) -> std::process::Output {
    bob_command()
        .arg("ref")
        .arg("scan")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .output()
        .expect("run bob ref scan")
}

fn scan_json_stdout(output: &std::process::Output) -> serde_json::Value {
    let text = stdout(output);
    assert_eq!(
        text.lines().count(),
        1,
        "JSON stdout must be exactly one line:\n{}",
        format_output(output)
    );
    serde_json::from_str(text.trim()).expect("stdout must parse as JSON")
}

fn scan_receipt_path(state_dir: &Path) -> PathBuf {
    state_dir.join("bob-cli/ref/last-scan.json")
}

fn write_two_pdfs(vault: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let a_pdf = vault.join("lib/papers/a.pdf");
    let b_pdf = vault.join("lib/papers/b.pdf");
    let a_note = vault.join("ref/papers/a.md");
    let b_note = vault.join("ref/papers/b.md");
    write_highlights_pdf(
        &a_pdf,
        "- status: wip\n- parent: obsidian\n- title: A\n",
    );
    write_highlights_pdf(
        &b_pdf,
        "- status: wip\n- parent: obsidian\n- title: B\n",
    );
    (a_pdf, b_pdf, a_note, b_note)
}

#[test]
fn scoped_scan_dry_run_reports_only_selected_pdf() {
    let temp = TempDir::new("bob-cli-scan-pdf-dry-run");
    let vault = temp.path().join("vault");
    let (a_pdf, _b_pdf, a_note, b_note) = write_two_pdfs(&vault);

    let output = run_ref_scan(&vault, &["-d", "-p", path_str(&a_pdf)]);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("1 pdf") && report.contains("(scoped)"),
        "scoped dry-run must report one pdf with qualifier:\n{}",
        format_output(&output)
    );
    assert!(
        !a_note.exists() && !b_note.exists(),
        "dry-run must not create notes"
    );
}

#[test]
fn scoped_scan_write_touches_only_selected_note() {
    let temp = TempDir::new("bob-cli-scan-pdf-write-one");
    let vault = temp.path().join("vault");
    let (a_pdf, _b_pdf, a_note, b_note) = write_two_pdfs(&vault);

    let output = run_ref_scan(&vault, &["-p", path_str(&a_pdf)]);
    assert_success(&output);
    assert!(a_note.is_file(), "selected note must be created");
    assert!(
        !b_note.exists(),
        "unselected PDF with pending work must stay untouched"
    );

    // Second selected PDF still files when named explicitly.
    let b_pdf = vault.join("lib/papers/b.pdf");
    let output =
        run_ref_scan(&vault, &["-p", path_str(&a_pdf), "-p", path_str(&b_pdf)]);
    assert_success(&output);
    assert!(b_note.is_file(), "second selected note must be created");
}

#[test]
fn scoped_scan_rejects_bad_selectors_before_lock_or_hook() {
    let temp = TempDir::new("bob-cli-scan-pdf-bad-selector");
    let vault = temp.path().join("vault");
    let lib_pdf = vault.join("lib/papers/good.pdf");
    write_highlights_pdf(&lib_pdf, "- status: wip\n- parent: obsidian\n");
    fs::create_dir_all(vault.join("xlib/papers")).expect("xlib");
    let xlib_pdf = vault.join("xlib/papers/queued.pdf");
    write_highlights_pdf(&xlib_pdf, "- status: wip\n- parent: obsidian\n");
    let outside = temp.path().join("outside.pdf");
    write_highlights_pdf(&outside, "- status: wip\n- parent: obsidian\n");
    let not_pdf = vault.join("lib/papers/note.md");
    write_file(&not_pdf, "# note\n");

    for (label, selector) in [
        ("outside", path_str(&outside)),
        ("xlib", path_str(&xlib_pdf)),
        ("missing", path_str(&vault.join("lib/papers/missing.pdf"))),
        ("not-pdf", path_str(&not_pdf)),
    ] {
        let output = run_ref_scan(&vault, &["-f", "json", "-p", selector]);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{label} selector must exit 1:\n{}",
            format_output(&output)
        );
        let document = scan_json_stdout(&output);
        assert_eq!(
            document["ok"],
            false,
            "{label}:\n{}",
            format_output(&output)
        );
        assert_eq!(
            document["error"]["code"],
            "pdf_not_in_library",
            "{label}:\n{}",
            format_output(&output)
        );
        assert!(
            document.get("scope").is_none(),
            "{label} selector failure must omit scope:\n{}",
            format_output(&output)
        );
    }
}

#[test]
fn scoped_scan_conflicts_with_intake_only() {
    let temp = TempDir::new("bob-cli-scan-pdf-intake-conflict");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/papers/a.pdf");
    write_highlights_pdf(&pdf, "- status: wip\n- parent: obsidian\n");

    let output = run_ref_scan(&vault, &["-p", path_str(&pdf), "-i"]);
    assert_eq!(
        output.status.code(),
        Some(2),
        "-p with -i must be a clap conflict:\n{}",
        format_output(&output)
    );
}

#[test]
fn scoped_scan_skips_hook_and_reports_skipped() {
    let temp = TempDir::new("bob-cli-scan-pdf-hook-skip");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/papers/a.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: A\n",
    );
    let sentinel = temp.path().join("hook-ran");
    let script = temp.path().join("hook.sh");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\ntouch {}\nexit 1\n",
            shell_single_quote(path_str(&sentinel))
        ),
    );
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        &format!(
            "highlights:\n  pre_scan_hook: {}\n",
            shell_single_quote(path_str(&script))
        ),
    );

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("-p")
        .arg(path_str(&pdf))
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .output()
        .expect("scoped scan with failing hook");
    assert_success(&output);
    assert!(!sentinel.exists(), "scoped scan must not run the hook");
    let document = scan_json_stdout(&output);
    assert_eq!(document["hook"]["status"], "skipped");
    assert!(
        document.get("scope").is_some(),
        "scoped run must carry scope:\n{}",
        format_output(&output)
    );
    assert_eq!(
        document["scope"],
        serde_json::json!({"kind": "pdfs", "pdfs": ["lib/papers/a.pdf"]}),
    );
    // Full scan omits the field byte-identically to older bobs.
    let full = run_ref_scan(&vault, &["-f", "json", "-d"]);
    assert_success(&full);
    let full_doc = scan_json_stdout(&full);
    assert!(
        full_doc.get("scope").is_none(),
        "full scan must omit scope:\n{}",
        format_output(&full)
    );
}

#[test]
fn scoped_scan_holds_editor_active_without_attended_and_writes_with_it() {
    let temp = TempDir::new("bob-cli-scan-pdf-attended");
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    write_file(&config, "highlights:\n  coordinate_pdf_writes: true\n");
    let pdf = vault.join("lib/papers/hold.pdf");
    let note = vault.join("ref/papers/hold.md");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_highlights_pdf(&pdf, "- status: wip\n- parent: obsidian\n");
    seed_v1_ref_note(
        &note,
        "- [/] #task #ref [[lib/papers/hold.pdf]] #hide ^ref",
    );
    assert_success(
        &bob_command()
            .arg("highlights")
            .arg("sync")
            .arg(path_str(&pdf))
            .env("BOB_DIR", &vault)
            .output()
            .expect("settle v1 note"),
    );
    let generated = fs::read_to_string(&note).expect("read settled note");
    write_file(&note, &generated.replace("- [/] #task", "- [x] #task"));

    let held = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-w")
        .arg("-f")
        .arg("json")
        .arg("-p")
        .arg(path_str(&pdf))
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("BOB_REF_READING_PROBE", "reading")
        .output()
        .expect("scoped hold scan");
    assert_success(&held);
    let document = scan_json_stdout(&held);
    assert_eq!(document["held"].as_array().map(Vec::len), Some(1));
    assert_eq!(document["held"][0]["reason"], "editor_active");
    assert_eq!(
        document["scope"],
        serde_json::json!({"kind": "pdfs", "pdfs": ["lib/papers/hold.pdf"]}),
    );

    let written = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-w")
        .arg("-a")
        .arg("-f")
        .arg("json")
        .arg("-p")
        .arg(path_str(&pdf))
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("BOB_REF_READING_PROBE", "reading")
        .output()
        .expect("scoped attended scan");
    assert_success(&written);
    let document = scan_json_stdout(&written);
    assert_eq!(document["held"], serde_json::json!([]));
}

#[test]
fn scoped_scan_ignores_unreadable_unselected_bytes() {
    let temp = TempDir::new("bob-cli-scan-pdf-unreadable");
    let vault = temp.path().join("vault");
    let (a_pdf, b_pdf, _a_note, _b_note) = write_two_pdfs(&vault);
    // Make the unselected PDF unreadable. Root can still read 000, so skip.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&b_pdf, fs::Permissions::from_mode(0o000))
            .expect("chmod unselected pdf");
        if fs::read(&b_pdf).is_ok() {
            return;
        }
    }
    let scoped = run_ref_scan(&vault, &["-d", "-p", path_str(&a_pdf)]);
    assert_success(&scoped);
    let full = run_ref_scan(&vault, &["-d"]);
    assert!(
        !full.status.success(),
        "full scan must fail on unreadable bytes:\n{}",
        format_output(&full)
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&b_pdf, fs::Permissions::from_mode(0o644));
    }
}

#[test]
fn scoped_scan_lock_contention_matches_full_scan() {
    let temp = TempDir::new("bob-cli-scan-pdf-lock-busy");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/papers/locked.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Locked\n",
    );
    let state_dir = temp.path().join("state");
    let lock_dir = state_dir.join("bob-cli/ref");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    let file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .open(lock_dir.join("scan.lock"))
        .expect("open lock");
    fs2::FileExt::try_lock_exclusive(&file).expect("hold lock");

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("-p")
        .arg(path_str(&pdf))
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
        .output()
        .expect("scoped busy scan");
    assert_eq!(
        output.status.code(),
        Some(1),
        "scoped contention must exit 1:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["error"]["code"], "scan_busy");
    assert_eq!(
        document["scope"],
        serde_json::json!({"kind": "pdfs", "pdfs": ["lib/papers/locked.pdf"]}),
    );
}

#[test]
fn scoped_scan_receipt_matches_stdout_and_carries_scope() {
    let temp = TempDir::new("bob-cli-scan-pdf-receipt");
    let vault = temp.path().join("vault");
    let pdf = vault.join("lib/papers/a.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: A\n",
    );
    let state_dir = temp.path().join("state");
    let receipt = scan_receipt_path(&state_dir);

    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("-p")
        .arg(path_str(&pdf))
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &state_dir)
        .output()
        .expect("scoped writing scan");
    assert_success(&output);
    let stdout_line = stdout(&output).trim().to_string();
    let receipt_line = fs::read_to_string(&receipt)
        .expect("scoped scan must write the receipt")
        .trim()
        .to_string();
    assert_eq!(
        stdout_line, receipt_line,
        "receipt must be byte-identical to stdout"
    );
    let document: serde_json::Value =
        serde_json::from_str(&stdout_line).expect("receipt parses");
    assert_eq!(
        document["scope"],
        serde_json::json!({"kind": "pdfs", "pdfs": ["lib/papers/a.pdf"]}),
    );
}

#[cfg(unix)]
fn chmod_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap_or_else(
        |error| panic!("chmod {:o} {}: {error}", mode, path.display()),
    );
}

#[cfg(unix)]
fn host_can_read_mode_000(path: &Path) -> bool {
    chmod_mode(path, 0o000);
    fs::read(path).is_ok()
}

#[test]
fn scoped_scan_survives_unreadable_xlib_subtree() {
    let temp = TempDir::new("bob-cli-scan-pdf-unreadable-xlib");
    let vault = temp.path().join("vault");
    let (a_pdf, _b_pdf, a_note, _b_note) = write_two_pdfs(&vault);
    let xlib_dir = vault.join("xlib/papers");
    fs::create_dir_all(&xlib_dir).expect("xlib");
    let xlib_pdf = xlib_dir.join("queued.pdf");
    write_highlights_pdf(&xlib_pdf, "- status: wip\n- parent: obsidian\n");
    #[cfg(unix)]
    {
        if host_can_read_mode_000(&xlib_pdf) {
            chmod_mode(&xlib_pdf, 0o644);
            return;
        }
        chmod_mode(&xlib_dir, 0o000);
        let scoped_dry = run_ref_scan(&vault, &["-d", "-p", path_str(&a_pdf)]);
        let scoped_write = run_ref_scan(&vault, &["-p", path_str(&a_pdf)]);
        let full = run_ref_scan(&vault, &["-d"]);
        chmod_mode(&xlib_dir, 0o755);
        chmod_mode(&xlib_pdf, 0o644);
        assert_success(&scoped_dry);
        assert_success(&scoped_write);
        assert!(a_note.is_file(), "selected note must still be created");
        assert!(
            !full.status.success(),
            "full scan must fail on unreadable xlib:\n{}",
            format_output(&full)
        );
        assert!(
            xlib_pdf.is_file(),
            "scoped scan must not move the xlib queue"
        );
    }
    #[cfg(not(unix))]
    {
        let _ = (a_pdf, a_note, xlib_pdf);
    }
}

#[test]
fn scoped_scan_rejects_bad_selectors_without_touching_receipt_or_hook() {
    let temp = TempDir::new("bob-cli-scan-pdf-bad-selector-receipt");
    let vault = temp.path().join("vault");
    let state_dir = temp.path().join("state");
    let lib_pdf = vault.join("lib/papers/good.pdf");
    write_highlights_pdf(&lib_pdf, "- status: wip\n- parent: obsidian\n");
    fs::create_dir_all(vault.join("xlib/papers")).expect("xlib");
    let xlib_pdf = vault.join("xlib/papers/queued.pdf");
    write_highlights_pdf(&xlib_pdf, "- status: wip\n- parent: obsidian\n");
    let outside = temp.path().join("outside.pdf");
    write_highlights_pdf(&outside, "- status: wip\n- parent: obsidian\n");
    let not_pdf = vault.join("lib/papers/note.md");
    write_file(&not_pdf, "# note\n");
    let receipt = scan_receipt_path(&state_dir);
    fs::create_dir_all(receipt.parent().expect("receipt parent"))
        .expect("receipt dir");
    write_file(&receipt, "SEED-RECEIPT\n");
    let hook_sentinel = temp.path().join("hook-ran");
    let script = temp.path().join("hook.sh");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\ntouch {}\nexit 1\n",
            shell_single_quote(path_str(&hook_sentinel))
        ),
    );
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        &format!(
            "highlights:\n  pre_scan_hook: {}\n",
            shell_single_quote(path_str(&script))
        ),
    );

    for (label, selector) in [
        ("outside", path_str(&outside)),
        ("xlib", path_str(&xlib_pdf)),
        ("missing", path_str(&vault.join("lib/papers/missing.pdf"))),
        ("not-pdf", path_str(&not_pdf)),
    ] {
        let output = bob_command()
            .arg("ref")
            .arg("scan")
            .arg("-f")
            .arg("json")
            .arg("-p")
            .arg(selector)
            .env("BOB_DIR", &vault)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_NOW", SCAN_JSON_NOW)
            .env("XDG_STATE_HOME", &state_dir)
            .output()
            .expect("bad selector scan");
        assert_eq!(
            output.status.code(),
            Some(1),
            "{label} selector must exit 1:\n{}",
            format_output(&output)
        );
        let document = scan_json_stdout(&output);
        assert_eq!(
            document["error"]["code"],
            "pdf_not_in_library",
            "{label}:\n{}",
            format_output(&output)
        );
        assert_eq!(
            fs::read_to_string(&receipt).expect("seeded receipt"),
            "SEED-RECEIPT\n",
            "{label} must leave the seeded receipt untouched"
        );
        assert!(
            !hook_sentinel.exists(),
            "{label} must not run the pre-scan hook"
        );
    }
}

#[test]
fn scoped_scan_detects_name_only_output_collision_with_unselected_pdf() {
    let temp = TempDir::new("bob-cli-scan-pdf-name-collision");
    let vault = temp.path().join("vault");
    let selected = vault.join("lib/chat/memo.pdf");
    let unselected = vault.join("lib/chat/memo.PDF");
    write_highlights_pdf(&selected, "- status: wip\n- parent: obsidian\n");
    write_highlights_pdf(&unselected, "- status: ready\n- parent: obsidian\n");
    if fs::canonicalize(&selected).ok() == fs::canonicalize(&unselected).ok() {
        return;
    }
    #[cfg(unix)]
    {
        if host_can_read_mode_000(&unselected) {
            chmod_mode(&unselected, 0o644);
            return;
        }
        chmod_mode(&unselected, 0o000);
    }
    let output =
        run_ref_scan(&vault, &["-d", "-f", "json", "-p", path_str(&selected)]);
    #[cfg(unix)]
    chmod_mode(&unselected, 0o644);
    assert_eq!(
        output.status.code(),
        Some(1),
        "scoped name-only collision must exit 1:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["error"]["code"], "output_collision");
}

#[test]
fn scoped_scan_reports_parent_reverts_only_for_selected_pdf() {
    let temp = TempDir::new("bob-cli-scan-pdf-parent-revert");
    let vault = temp.path().join("vault");
    write_area_note(&vault.join("obsidian.md"), "Obsidian");
    write_area_note(&vault.join("sase.md"), "Sase");
    let selected_pdf = vault.join("lib/books/moved.pdf");
    let other_pdf = vault.join("lib/books/other.pdf");
    let selected_note = vault.join("ref/books/moved.md");
    let other_note = vault.join("ref/books/other.md");
    write_highlights_pdf(
        &selected_pdf,
        "- status: wip\n- parent: obsidian\n- title: Moved\n",
    );
    write_highlights_pdf(
        &other_pdf,
        "- status: wip\n- parent: obsidian\n- title: Other\n",
    );
    assert_success(&run_ref_scan(&vault, &[]));
    let born_selected =
        fs::read_to_string(&selected_note).expect("born selected");
    let born_other = fs::read_to_string(&other_note).expect("born other");
    write_file(
        &selected_note,
        &born_selected
            .replace("parent: \"[[book_moved]]\"", "parent: \"[[sase]]\""),
    );
    write_file(
        &other_note,
        &born_other
            .replace("parent: \"[[book_other]]\"", "parent: \"[[sase]]\""),
    );

    let dry = run_ref_scan(
        &vault,
        &["-d", "-f", "json", "-p", path_str(&selected_pdf)],
    );
    assert_success(&dry);
    let dry_doc = scan_json_stdout(&dry);
    assert_eq!(
        dry_doc["scope"],
        serde_json::json!({"kind": "pdfs", "pdfs": ["lib/books/moved.pdf"]}),
    );
    assert_eq!(
        dry_doc["parent_reverts"],
        serde_json::json!([{
            "note": "ref/books/moved.md",
            "frontmatter_parent": "sase",
            "residence": "book_moved",
            "honor": "bob ref reparent moved sase",
        }])
    );

    let write =
        run_ref_scan(&vault, &["-f", "json", "-p", path_str(&selected_pdf)]);
    assert_success(&write);
    let write_doc = scan_json_stdout(&write);
    assert_eq!(
        write_doc["scope"],
        serde_json::json!({"kind": "pdfs", "pdfs": ["lib/books/moved.pdf"]}),
    );
    assert_eq!(
        write_doc["parent_reverts"][0]["honor"],
        "bob ref reparent moved sase"
    );
    let rewritten =
        fs::read_to_string(&selected_note).expect("rewritten selected");
    assert!(
        rewritten.contains("parent: \"[[book_moved]]\""),
        "selected PDF must execute its revert: {rewritten}"
    );
    let other_after = fs::read_to_string(&other_note).expect("other after");
    assert!(
        other_after.contains("parent: \"[[sase]]\""),
        "unselected PDF must not execute a revert: {other_after}"
    );
}
