//! Same-capture draft-local references (`&-`, `&^id` and the `*` / `~`
//! / `~~` forms): `capture-parse` JSON, fail-closed `bob capture`
//! refusals, and standalone trailing `^id` naming (grammar 53).

use crate::support::*;
use std::fs;

const NOW: &str = "2026-12-21 10:00:00";

fn setup() -> (TempDir, std::path::PathBuf) {
    let temp = TempDir::new("bob-cli-capture-draft-refs");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("bob.md"), "# Bob\n");
    (temp, vault)
}

fn parse_json(draft: &str) -> serde_json::Value {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .output()
        .expect("run bob capture-parse json");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

fn diagnostic_codes(json: &serde_json::Value) -> Vec<String> {
    json["diagnostics"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|diagnostic| {
            diagnostic["code"].as_str().map(str::to_string)
        })
        .collect()
}

fn capture_output(
    vault: &std::path::Path,
    draft: &str,
) -> std::process::Output {
    bob_command()
        .env("BOB_NOW", NOW)
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .output()
        .expect("run bob capture")
}

fn capture_json(vault: &std::path::Path, draft: &str) -> serde_json::Value {
    let output = capture_output(vault, draft);
    serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
        panic!("stdout should be JSON: {error}\n{}", format_output(&output))
    })
}

#[test]
fn parse_reports_anchor_draft_ref_json() {
    let json = parse_json("@bob\n- A &^b\n- B ^b\n");
    assert_eq!(json["ok"], true);
    assert_eq!(json["grammar"], 53);
    let items = json["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    let dependencies =
        items[0]["dependencies"].as_array().expect("dependencies");
    assert_eq!(dependencies.len(), 1);
    let entry = &dependencies[0];
    assert_eq!(entry["raw"], "&^b");
    assert!(entry.get("note").is_none(), "{entry}");
    assert!(entry.get("block_id").is_none(), "{entry}");
    assert_eq!(
        entry["draft_ref"],
        serde_json::json!({
            "kind": "anchor",
            "block_id": "b",
        })
    );
    assert_eq!(entry["resolved_item"], 1);
    assert_eq!(entry["resolved_text"], "B");
    assert_eq!(
        entry["resolved_span"],
        serde_json::json!({ "start": 18, "end": 19 })
    );
    let spans = json["spans"].as_array().expect("spans");
    assert!(
        spans.iter().any(|span| span["kind"] == "draft_ref"
            && span["start"] == 10
            && span["end"] == 12),
        "{spans:?}"
    );
}

#[test]
fn parse_reports_previous_draft_ref_json() {
    let json = parse_json("@bob\n- A\n- B &-\n");
    let items = json["items"].as_array().expect("items");
    let dependencies =
        items[1]["dependencies"].as_array().expect("dependencies");
    assert_eq!(dependencies.len(), 1);
    let entry = &dependencies[0];
    assert_eq!(
        entry["draft_ref"],
        serde_json::json!({ "kind": "previous" })
    );
    assert_eq!(entry["resolved_item"], 0);
    assert_eq!(entry["resolved_text"], "A");
    assert!(entry.get("resolved_span").is_some(), "{entry}");
}

#[test]
fn parse_reports_draft_refusals() {
    for (draft, code) in [
        ("@bob\n- A &-\n", "local_ref_no_previous"),
        ("@bob\n- A &^nope\n", "local_ref_unknown"),
        ("@bob\n- A &^me ^me\n", "local_ref_self"),
        ("@bob\n- A &^b ^a\n- B &^a ^b\n", "local_dependency_cycle"),
        (
            "@@bob\nFirst ^d\n\nSecond ^d\n",
            "duplicate_capture_block_id",
        ),
        ("x\n\nB &-\n", "local_ref_not_a_task"),
    ] {
        let json = parse_json(draft);
        let codes = diagnostic_codes(&json);
        assert!(codes.contains(&code.to_string()), "{draft:?}: {codes:?}");
    }
}

#[test]
fn parse_colon_shorthand_rewrites_to_draft_id() {
    let json = parse_json("@bob\n- A &:x\n\n- B ^x\n");
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics");
    let invalid = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "invalid_dependency")
        .expect("invalid_dependency");
    assert_eq!(invalid["rewrite"]["replacement"], "&^x", "{invalid}");

    let json = parse_json("@bob\n- A &:x\n");
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics");
    assert!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["code"] == "invalid_dependency")
            .all(|diagnostic| diagnostic.get("rewrite").is_none()),
        "{diagnostics:?}"
    );
}

#[test]
fn capture_refuses_valid_draft_ref_fail_closed() {
    let (_temp, vault) = setup();
    let before = fs::read_to_string(vault.join("bob.md")).expect("read bob");
    let json = capture_json(&vault, "@bob\n- A &^b\n- B ^b\n");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "local_ref_unsupported", "{json}");
    assert!(
        json["error"].as_str().unwrap_or_default().contains("&^b"),
        "{json}"
    );
    assert_eq!(
        fs::read_to_string(vault.join("bob.md")).expect("read bob"),
        before,
        "fail-closed capture must not touch the vault"
    );
}

#[test]
fn capture_refuses_previous_on_first_item() {
    let (_temp, vault) = setup();
    let json = capture_json(&vault, "@bob\n- A &-\n");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "local_ref_no_previous", "{json}");
}

#[test]
fn capture_template_row_previous_refuses() {
    let (_temp, vault) = setup();
    let json = capture_json(&vault, "A {0} &- %t\n\none\n");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "local_ref_no_previous", "{json}");
}

#[test]
fn capture_standalone_caret_id_writes_block_id() {
    let (_temp, vault) = setup();
    let json = capture_json(&vault, "@@bob\nSketch the panel ^sketch\n");
    assert_eq!(json["ok"], true, "{json}");
    let body = fs::read_to_string(vault.join("bob.md")).expect("read bob");
    assert!(body.contains("^sketch"), "{body}");

    let json = capture_json(&vault, "@@bob\nSketch ^prj\n");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "invalid_project_task_id", "{json}");
}
