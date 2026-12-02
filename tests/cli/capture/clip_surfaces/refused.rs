//! Refused consistently: the multi-note family, the new line-owned
//! site refusals, and the outer epic's later-phase deferrals.
//!
//! Phase `clip-existing-tasks` lifts the screenshot row. The corpus pins
//! the four-surfaces refusal until then. Every row carries one shared
//! code on the menu, `capture-parse`, the dry run, and the commit, and
//! never touches the clipboard provider.

use super::{assert_four_surfaces, fixture_vault, menu_clip_disabled};
use crate::support::*;
use std::fs;

#[test]
fn screenshot_draft_refuses_on_all_four_surfaces() {
    let surfaces = assert_four_surfaces(
        "refused-screenshot",
        "@bob+gap-time\n- [ ] Fix issue %c",
        false,
    );
    assert_eq!(surfaces.parse_code.as_deref(), Some("multi_note_marker"));
    assert_eq!(surfaces.dry_run_code.as_deref(), Some("multi_note_marker"));
    assert_eq!(surfaces.commit_code.as_deref(), Some("multi_note_marker"));
    let disabled = surfaces.menu_disabled.expect("menu refuses");
    assert!(
        disabled.contains("%c") && !disabled.contains("@foo+bar"),
        "menu names the typed context, not a template: {disabled}"
    );
}

#[test]
fn multi_note_clip_with_bullets_refuses_before_any_clipboard_read() {
    let surfaces = assert_four_surfaces(
        "refused-multi-note",
        "@bob+gap-time\n- a\n- b %c",
        false,
    );
    assert_eq!(surfaces.parse_code.as_deref(), Some("multi_note_marker"));
    assert!(!surfaces.sentinel_touched);
}

#[test]
fn same_line_duplicate_clip_refuses_per_line() {
    let surfaces =
        assert_four_surfaces("refused-same-line", "Fix thing %c %c", false);
    assert_eq!(
        surfaces.parse_code.as_deref(),
        Some("duplicate_capture_marker")
    );
    assert_eq!(surfaces.menu_per_site.len(), 2);
    for disabled in &surfaces.menu_per_site {
        let disabled = disabled.as_deref().expect("menu refuses each site");
        assert!(
            disabled.contains("once per line"),
            "menu teaches the per-line rule: {disabled}"
        );
    }
    assert!(!surfaces.sentinel_touched);
}

#[test]
fn textless_requirement_clip_refuses() {
    let surfaces = assert_four_surfaces(
        "refused-textless-req",
        "Fix thing\n- [ ] %c",
        false,
    );
    assert_eq!(surfaces.parse_code.as_deref(), Some("empty_requirement"));
    let disabled = surfaces.menu_disabled.expect("menu refuses");
    assert!(
        disabled.contains("requirement needs its own text"),
        "menu carries the commit sentence: {disabled}"
    );
    assert!(!surfaces.sentinel_touched);
}

#[test]
fn slot_with_nested_children_refuses() {
    let surfaces = assert_four_surfaces(
        "refused-slot-children",
        "Fix thing\n- %c\n  - nested",
        false,
    );
    assert_eq!(surfaces.parse_code.as_deref(), Some("slot_with_children"));
    let disabled = surfaces.menu_disabled.expect("menu refuses");
    assert!(
        disabled.contains("takes no nested children"),
        "menu carries the commit sentence: {disabled}"
    );
    assert!(!surfaces.sentinel_touched);
}

#[test]
fn task_minting_slot_refuses() {
    let surfaces = assert_four_surfaces("refused-minting", "@dev\n- %c", false);
    assert_eq!(surfaces.parse_code.as_deref(), Some("task_minting_slot"));
    let disabled = surfaces.menu_disabled.expect("menu refuses");
    assert!(
        disabled.contains("cannot mint a task"),
        "menu carries the commit sentence: {disabled}"
    );
    assert!(!surfaces.sentinel_touched);
}

#[test]
fn existing_task_child_clip_stays_an_outer_phase_deferral() {
    let surfaces = assert_four_surfaces(
        "refused-existing-child",
        "@bob+gap-time\n- child note %c",
        false,
    );
    assert_eq!(surfaces.parse_code.as_deref(), Some("multi_note_marker"));
    assert!(!surfaces.sentinel_touched);
}

#[test]
fn gk_multi_note_markers_report_in_capture_parse() {
    // bob-cli-gk: `capture-parse` stayed silent while the commit refused
    // with `multi_note_marker`. The editor resolver now emits the same
    // coded diagnostic the dry run and commit return.
    let temp = TempDir::new("bob-cli-clip-surfaces-gk");
    let vault = temp.path().join("vault");
    fixture_vault(&vault);
    for draft in [
        "@bob+gap-time %c\n- a",
        "@bob+gap-time %s2\n- a",
        "@bob+gap-time %p2\n- a",
    ] {
        let output = bob_command()
            .arg("capture-parse")
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(draft)
            .env("BOB_DIR", &vault)
            .env("BOB_NOW", "2026-07-15 12:00:00")
            .output()
            .expect("run capture-parse");
        assert_success(&output);
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("parse JSON");
        let diagnostics =
            json["diagnostics"].as_array().cloned().unwrap_or_default();
        let errors: Vec<serde_json::Value> = diagnostics
            .into_iter()
            .filter(|d| d["severity"] == "error")
            .collect();
        assert!(!errors.is_empty(), "parse refuses {draft:?}: {json}");
        assert_eq!(
            errors[0]["code"],
            serde_json::json!("multi_note_marker"),
            "parse codes {draft:?}: {json}"
        );
        let disabled = menu_clip_disabled(&vault, draft);
        if draft.contains("%c") {
            assert!(disabled.is_some(), "menu refuses {draft:?}");
        }
    }
    let _ = fs::remove_file(vault.join("unused"));
}
