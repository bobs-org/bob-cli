//! Four-surfaces clip corpus: the `%` menu, `capture-parse`, the dry-run
//! preview, and the commit refuse or accept the same `%c` drafts.
//!
//! Phase `clip-agree` seeds this corpus with the research probe table:
//! works, misplaced, refused, and permanently refused rows, including the
//! screenshot draft (refused for now). Later phases add one module per area
//! so rows land without merge conflicts, and `preview-rows` adds the
//! byte-equality assertion (dry-run rows == committed bytes).
//!
//! Invariant 3: for every corpus draft, menu `%c` enabled ⇔ parse reports
//! no error ⇔ `--dry-run` succeeds ⇔ the commit succeeds. Clipboard-content
//! refusals (short history, attachments, `notebook_holds_no_tasks`) are
//! asserted at dry-run and commit only, so the corpus uses plain inline
//! clipboard bytes everywhere.

mod misplaced;
mod permanent;
mod refused;
mod works;

use crate::support::*;
use std::fs;

pub(crate) struct Surfaces {
    pub(crate) menu_disabled: Option<String>,
    pub(crate) parse_ok: bool,
    pub(crate) parse_code: Option<String>,
    pub(crate) dry_run_ok: bool,
    pub(crate) dry_run_code: Option<String>,
    pub(crate) commit_ok: bool,
    pub(crate) commit_code: Option<String>,
    pub(crate) sentinel_touched: bool,
}

/// Build a fixture vault with one existing task for `@route+id` drafts.
pub(crate) fn fixture_vault(vault: &std::path::Path) {
    fs::create_dir_all(vault).expect("create vault");
    write_file(
        &vault.join("bob.md"),
        "# Bob\n## Tasks\n- [ ] #task gap-time ^gap-time\n",
    );
    write_file(&vault.join("work.md"), "# Work\n## Tasks\n");
    write_file(&vault.join("notes.md"), "# Notes\n## Ideas\n");
}

/// A scripted clipboard that prints `bytes` and touches `sentinel`.
/// Refusals must fire before any clipboard provider runs, so the sentinel
/// stays absent on every refused draft.
pub(crate) fn clipboard_with_sentinel(
    dir: &std::path::Path,
    bytes: &str,
    sentinel: &std::path::Path,
) -> std::path::PathBuf {
    let script = dir.join("clipboard");
    let body = format!(
        "#!/bin/sh\ntouch '{}'\nprintf '{}'\n",
        sentinel.display(),
        bytes.replace('\'', "'\"'\"'"),
    );
    write_executable(&script, &body);
    script
}

/// Run the `%` menu at the first `%c` site and return the `%c` row's
/// `disabled_reason` (`None` means enabled).
pub(crate) fn menu_clip_disabled(
    vault: &std::path::Path,
    draft: &str,
) -> Option<String> {
    let Some(pos) = draft.find("%c") else {
        return None;
    };
    let mut end = pos + 2;
    while draft.as_bytes().get(end).is_some_and(|b| b.is_ascii_digit()) {
        end += 1;
    }
    let probe = format!("{}%{}", &draft[..pos], &draft[end..]);
    let cursor = (pos + 1).to_string();
    let output = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(vault)
        .arg("-c")
        .arg(cursor)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(&probe)
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run % menu probe");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("menu JSON");
    let rows = json["candidates"].as_array().expect("candidate rows");
    let row = rows
        .iter()
        .find(|row| row["token"] == "%c")
        .expect("%c menu row");
    row["disabled_reason"].as_str().map(str::to_string)
}

fn parse_clip(
    vault: &std::path::Path,
    draft: &str,
) -> (bool, Option<String>) {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("parse JSON");
    let diagnostics = json["diagnostics"].as_array().cloned().unwrap_or_default();
    let errors: Vec<&serde_json::Value> = diagnostics
        .iter()
        .filter(|d| d["severity"] == "error")
        .collect();
    if errors.is_empty() {
        (true, None)
    } else {
        let code = errors[0]["code"].as_str().map(str::to_string);
        (false, code)
    }
}

fn dry_run_clip(
    vault: &std::path::Path,
    draft: &str,
    clipboard: &std::path::Path,
) -> (bool, Option<String>) {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("--dry-run")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run dry-run");
    if output.status.success() {
        (true, None)
    } else {
        let code = serde_json::from_str::<serde_json::Value>(
            stdout(&output).trim(),
        )
        .ok()
        .and_then(|json| json["code"].as_str().map(str::to_string));
        (false, code)
    }
}

fn commit_clip(
    vault: &std::path::Path,
    draft: &str,
    clipboard: &std::path::Path,
) -> (bool, Option<String>) {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("BOB_CLIPBOARD_CMD", clipboard)
        .env_remove("BOB_CLIPBOARD_HISTORY_CMD")
        .env("BOB_NOW", "2026-07-15 12:00:00")
        .output()
        .expect("run commit");
    if output.status.success() {
        (true, None)
    } else {
        let code = serde_json::from_str::<serde_json::Value>(
            stdout(&output).trim(),
        )
        .ok()
        .and_then(|json| json["code"].as_str().map(str::to_string));
        (false, code)
    }
}

/// Check one draft on all four surfaces and assert invariant 3.
pub(crate) fn assert_four_surfaces(
    name: &str,
    draft: &str,
    expect_ok: bool,
) -> Surfaces {
    let temp = TempDir::new(&format!("bob-cli-clip-surfaces-{name}"));
    let vault = temp.path().join("vault");
    fixture_vault(&vault);
    let sentinel = temp.path().join("sentinel");
    let _ = fs::remove_file(&sentinel);
    let clipboard =
        clipboard_with_sentinel(temp.path(), "hello from clipboard\n", &sentinel);

    let menu_disabled = menu_clip_disabled(&vault, draft);
    let (parse_ok, parse_code) = parse_clip(&vault, draft);
    let (dry_run_ok, dry_run_code) = dry_run_clip(&vault, draft, &clipboard);
    // The dry run already ran the scripted clipboard on accepted drafts;
    // reset the sentinel so the commit's own read is what we observe.
    let _ = fs::remove_file(&sentinel);
    let (commit_ok, commit_code) = commit_clip(&vault, draft, &clipboard);
    let sentinel_touched = sentinel.exists();

    let menu_enabled = menu_disabled.is_none();
    assert_eq!(
        menu_enabled, parse_ok,
        "{name}: menu enabled ({menu_enabled}) must match parse ok ({parse_ok}) for {draft:?} (menu: {menu_disabled:?}, parse code: {parse_code:?})"
    );
    assert_eq!(
        parse_ok, dry_run_ok,
        "{name}: parse ok ({parse_ok}) must match dry-run ok ({dry_run_ok}) for {draft:?} (parse code: {parse_code:?}, dry-run code: {dry_run_code:?})"
    );
    assert_eq!(
        dry_run_ok, commit_ok,
        "{name}: dry-run ok ({dry_run_ok}) must match commit ok ({commit_ok}) for {draft:?} (dry-run code: {dry_run_code:?}, commit code: {commit_code:?})"
    );
    assert_eq!(
        parse_ok, expect_ok,
        "{name}: expected ok={expect_ok} for {draft:?} (parse code: {parse_code:?}, dry-run code: {dry_run_code:?}, commit code: {commit_code:?})"
    );
    if !expect_ok {
        assert!(
            !sentinel_touched,
            "{name}: refused draft must never read the clipboard: {draft:?}"
        );
    }

    Surfaces {
        menu_disabled,
        parse_ok,
        parse_code,
        dry_run_ok,
        dry_run_code,
        commit_ok,
        commit_code,
        sentinel_touched,
    }
}
