//! Producer attribution on `bob ref create` (`-g`/`-u`).

use super::fake_clip::FakeClip;
use super::overwrite_local::{
    overwrite_command, reread_command, write_bare_pdf, OverwriteVault,
    FIXED_NOW, STEM, TITLE,
};
use crate::support::*;
use std::process::Command;

fn markdown_dry_run(
    vault: &std::path::Path,
    source: &std::path::Path,
) -> Command {
    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg(source)
        .arg("-b")
        .arg(vault)
        .arg("-d")
        .arg("-P")
        .arg("sase")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .env("NO_COLOR", "1");
    command
}

fn seed_markdown_vault(
    prefix: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new(prefix);
    let vault = temp.path().join("vault");
    let source = temp.path().join("report.md");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Useful Report\n");
    (temp, vault, source)
}

fn summary_key_count(report: &str, key: &str) -> usize {
    let prefix = format!("{key}: ");
    report
        .lines()
        .filter(|line| line.starts_with(&prefix))
        .count()
}

/// File a ready paper whose PDF marker already carries the producer pair
/// so sync stamps both the note and the marker hash together.
fn filed_producer_vault(prefix: &str) -> OverwriteVault {
    let temp = TempDir::new(prefix);
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    write_area_note(&vault.join("sase.md"), "SASE");
    git_in(&vault, ["add", "sase.md"]);
    git_in(&vault, ["commit", "-q", "-m", "seed parent"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);

    let pdf = vault.join(format!("lib/papers/{STEM}.pdf"));
    let marker = format!(
        concat!(
            "- status: ready\n",
            "- parent: sase\n",
            "- title: {title}\n",
            "- id: {stem}\n",
            "- agent: research.old.final\n",
            "- agent_url: https://example.com/old\n",
            "- captured: 2026-01-01\n",
        ),
        title = TITLE,
        stem = STEM,
    );
    write_highlights_pdf(&pdf, &marker);
    let output = bob_command()
        .args(["ref", "sync"])
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", FIXED_NOW)
        .output()
        .expect("file the attributed reference");
    assert_success(&output);
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-q", "-m", "file reference"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    OverwriteVault { temp, vault, pdf }
}

#[test]
fn producer_url_without_name_exits_2() {
    let (_temp, vault, source) =
        seed_markdown_vault("bob-cli-producer-url-without-name");
    let output = markdown_dry_run(&vault, &source)
        .arg("-u")
        .arg("https://example.com/lead")
        .output()
        .expect("run create with URL and no name");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let error = stderr(&output);
    assert!(error.contains("--agent-url requires --agent"), "{error}");
    assert!(
        !vault.join("xlib").exists(),
        "invalid producer flags must not write"
    );
}

#[test]
fn producer_rejects_invalid_name_and_url() {
    let (_temp, vault, source) =
        seed_markdown_vault("bob-cli-producer-invalid-values");

    let output = markdown_dry_run(&vault, &source)
        .arg("-g")
        .arg("123")
        .output()
        .expect("run create with numeric agent name");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("agent name must be"),
        "{}",
        format_output(&output)
    );

    let output = markdown_dry_run(&vault, &source)
        .arg("-g")
        .arg("lead")
        .arg("-u")
        .arg("javascript:alert(1)")
        .output()
        .expect("run create with unsafe agent URL");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("agent URL"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn producer_first_capture_dry_run_prints_each_key_once() {
    let (_temp, vault, source) =
        seed_markdown_vault("bob-cli-producer-first-dry-run");
    let output = markdown_dry_run(&vault, &source)
        .arg("-g")
        .arg("research.9n.final")
        .arg("-u")
        .arg("https://example.com/lead")
        .output()
        .expect("dry-run first capture with producer");
    assert_success(&output);
    let report = stdout(&output);
    assert_eq!(
        summary_key_count(&report, "agent"),
        1,
        "human dry-run prints the name once as a summary line:\n{report}"
    );
    assert_eq!(
        summary_key_count(&report, "agent_url"),
        1,
        "human dry-run prints the URL once as a summary line:\n{report}"
    );
    assert!(
        report.contains("- agent: research.9n.final")
            && report.contains("- agent_url: https://example.com/lead")
            && report.contains("writes: none"),
        "{report}"
    );
    assert!(!vault.join("xlib").exists(), "dry-run must not write");
}

#[test]
fn producer_json_dry_run_emits_agent_keys_and_keeps_no_flag_human() {
    let (_temp, vault, source) =
        seed_markdown_vault("bob-cli-producer-json-dry-run");

    let output = markdown_dry_run(&vault, &source)
        .arg("-j")
        .output()
        .expect("json dry-run without producer");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("would create Highlights-ready PDF")
            && report.contains("writes: none")
            && !report.trim_start().starts_with('{'),
        "no-producer markdown -d -j stays human:\n{report}"
    );

    let output = markdown_dry_run(&vault, &source)
        .arg("-j")
        .arg("-g")
        .arg("research.9n.final")
        .output()
        .expect("json dry-run with name-only producer");
    assert_success(&output);
    let report = stdout(&output);
    let value: serde_json::Value =
        serde_json::from_str(report.trim()).expect("json dry-run");
    assert_eq!(value["ok"], true);
    assert_eq!(value["dry_run"], true);
    assert_eq!(value["writes"], "none");
    assert_eq!(value["agent"], "research.9n.final");
    assert!(value["agent_url"].is_null(), "{value}");
}

#[test]
fn producer_first_capture_stamps_local_pdf_and_no_flag_omits() {
    let temp = TempDir::new("bob-cli-producer-local-pdf-stamp");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let attributed = temp.path().join("attributed.pdf");
    let plain = temp.path().join("plain.pdf");
    write_bare_pdf(&attributed, Some(TITLE));
    write_bare_pdf(&plain, Some(TITLE));

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&attributed)
        .arg("-b")
        .arg(&vault)
        .arg("-g")
        .arg("research.9n.final")
        .arg("-u")
        .arg("https://example.com/lead")
        .env("NO_COLOR", "1")
        .output()
        .expect("create attributed local PDF");
    assert_success(&output);
    let target = vault.join("xlib/papers/attributed.pdf");
    let marker = pdf_marker_contents(&target);
    assert!(
        marker.contains("- agent: research.9n.final")
            && marker.contains("- agent_url: https://example.com/lead"),
        "{marker}"
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&plain)
        .arg("-b")
        .arg(&vault)
        .env("NO_COLOR", "1")
        .output()
        .expect("create unattributed local PDF");
    assert_success(&output);
    let marker = pdf_marker_contents(&vault.join("xlib/papers/plain.pdf"));
    assert!(
        !marker.contains("- agent:"),
        "no-flag capture omits producer:\n{marker}"
    );
}

#[test]
fn producer_reread_inherits_and_overwrite_replaces_together() {
    let fixture = filed_producer_vault("bob-cli-producer-inherit-replace");
    let source = fixture.temp.path().join(format!("{STEM}.pdf"));
    write_bare_pdf(&source, Some(TITLE));

    let output = reread_command(&fixture, &source)
        .arg("-d")
        .output()
        .expect("dry-run reread inherit");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("agent: research.old.final")
            && report.contains("agent_url: https://example.com/old")
            && report.contains("writes: none"),
        "reread inherits the newest pair:\n{report}"
    );

    let output = overwrite_command(&fixture, &source)
        .arg("-d")
        .arg("-g")
        .arg("research.new.final")
        .output()
        .expect("dry-run overwrite replace");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("agent: research.new.final")
            && !report.contains("agent_url:")
            && report.contains("writes: none"),
        "overwrite replaces together and clears the omitted URL:\n{report}"
    );

    let output = overwrite_command(&fixture, &source)
        .arg("-d")
        .arg("-j")
        .arg("-g")
        .arg("research.new.final")
        .output()
        .expect("json overwrite dry-run");
    assert_success(&output);
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("json overwrite");
    assert_eq!(value["agent"], "research.new.final");
    assert!(value["agent_url"].is_null(), "{value}");
    assert_eq!(value["writes"], "none");
}

#[test]
fn producer_overwrite_stamps_pdf_and_note_together() {
    let fixture = filed_producer_vault("bob-cli-producer-overwrite-stamp");
    let source = fixture.temp.path().join(format!("{STEM}.pdf"));
    write_bare_pdf(&source, Some(TITLE));
    let output = overwrite_command(&fixture, &source)
        .arg("-g")
        .arg("research.new.final")
        .output()
        .expect("overwrite with replacement producer");
    assert_success(&output);
    let marker = pdf_marker_contents(&fixture.pdf);
    assert!(
        marker.contains("- agent: research.new.final")
            && !marker.contains("agent_url"),
        "replacement marker clears the omitted URL:\n{marker}"
    );
    let note = super::overwrite_local::note_body(&fixture);
    assert!(
        note.contains("agent: research.new.final")
            && !note.contains("agent_url:"),
        "live note agrees with the stamped marker:\n{note}"
    );
}

#[test]
fn producer_output_dry_run_keeps_exact_path() {
    let (_temp, vault, source) =
        seed_markdown_vault("bob-cli-producer-output-dry-run");
    let output = markdown_dry_run(&vault, &source)
        .arg("-o")
        .arg("nested/custom-name.pdf")
        .arg("-g")
        .arg("research.9n.final")
        .output()
        .expect("output dry-run with producer");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("nested/custom-name.pdf")
            && report.contains("agent: research.9n.final")
            && report.contains("writes: none"),
        "{report}"
    );
}

#[test]
fn producer_collection_dry_run_prints_agent() {
    let temp = TempDir::new("bob-cli-producer-collection-dry");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "adapter");
    let curl = temp.path().join("curl.sh");
    write_executable(
        &curl,
        r#"#!/bin/sh
dest=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
done
printf '<html><body>article</body></html>' > "$dest"
printf '200\ntext/html; charset=utf-8\n\n'
"#,
    );
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("https://example.com/2024/01/tokio-internals-part-1")
        .arg("https://example.com/2024/02/tokio-internals-part-2")
        .arg("-b")
        .arg(&vault)
        .arg("-P")
        .arg("sase")
        .arg("-d")
        .arg("-g")
        .arg("research.9n.final")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("NO_COLOR", "1")
        .output()
        .expect("collection dry-run with producer");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report
            .contains("would create Highlights-ready PDF from 2 web articles")
            && report.contains("agent: research.9n.final")
            && report.contains("- agent: research.9n.final")
            && report.contains("writes: none"),
        "{report}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "collection dry-run must not write"
    );
}
