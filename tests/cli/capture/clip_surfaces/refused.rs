//! Refused today: the multi-note form cannot spread one `%c`.
//!
//! Phase `clip-existing-tasks` lifts the screenshot row. The corpus pins
//! the four-surfaces refusal until then.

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
        let diagnostics = json["diagnostics"].as_array().cloned().unwrap_or_default();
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
            assert!(
                disabled.is_some(),
                "menu refuses {draft:?}"
            );
        }
    }
    let _ = fs::remove_file(vault.join("unused"));
}
