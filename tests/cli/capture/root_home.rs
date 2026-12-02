//! Vault-root task-home refusal (`root_holds_no_tasks`).

use crate::support::*;
use std::fs;

const NOW: &str = "2026-11-12T12:00:00";

const ROOT: &str = "---\nsummary: Every note's parent chain ends here.\naliases:\n  - org\n---\n\n# Root\n";

fn root_vault(temp: &TempDir, root: &str) -> std::path::PathBuf {
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("vault");
    write_file(&vault.join("area.md"), "# Areas\n");
    write_file(&vault.join("root.md"), root);
    vault
}

fn capture_json(
    vault: &std::path::Path,
    args: &[&str],
) -> (std::process::Output, serde_json::Value) {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .env("BOB_NOW", NOW)
        .env("NO_COLOR", "1")
        .args(args)
        .output()
        .expect("capture");
    let json: serde_json::Value = serde_json::from_str(stdout(&output).trim())
        .unwrap_or_else(|error| {
            panic!("stdout should be JSON: {error}\n{}", format_output(&output))
        });
    (output, json)
}

#[test]
fn root_task_home_refuses_and_writes_nothing() {
    let temp = TempDir::new("bob-cli-capture-root-home");
    let vault = root_vault(&temp, ROOT);
    let before = fs::read_to_string(vault.join("root.md")).expect("root");
    let (output, json) = capture_json(&vault, &["Buy stamps @root"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(json["code"], "root_holds_no_tasks");
    assert!(
        json["error"]
            .as_str()
            .unwrap_or_default()
            .contains("holds no tasks"),
        "{json}"
    );
    assert_eq!(
        fs::read_to_string(vault.join("root.md")).expect("root unchanged"),
        before
    );
}

#[test]
fn root_dry_run_and_parse_report_the_same_code() {
    let temp = TempDir::new("bob-cli-capture-root-dry-parse");
    let vault = root_vault(&temp, ROOT);
    let (output, json) = capture_json(&vault, &["-d", "Buy stamps @root"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(json["code"], "root_holds_no_tasks");

    let parse = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", NOW)
        .env("NO_COLOR", "1")
        .arg("--")
        .arg("Buy stamps @root")
        .output()
        .expect("capture-parse");
    let value: serde_json::Value = serde_json::from_str(stdout(&parse).trim())
        .unwrap_or_else(|error| {
            panic!("parse JSON: {error}\n{}", format_output(&parse))
        });
    let diagnostics = value["diagnostics"].as_array().unwrap();
    let refusal = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "root_holds_no_tasks")
        .expect("root preview diagnostic");
    assert!(
        refusal["message"]
            .as_str()
            .unwrap_or_default()
            .contains("holds no tasks"),
        "{refusal}"
    );
    assert_eq!(refusal["rewrite"]["replacement"], "@mac_inbox", "{refusal}");
}

#[test]
fn area_typed_root_is_still_refused() {
    let temp = TempDir::new("bob-cli-capture-root-typed");
    let typed = ROOT
        .replace("aliases:\n  - org", "type: \"[[area]]\"\naliases:\n  - org");
    let vault = root_vault(&temp, &typed);
    let (output, json) = capture_json(&vault, &["Buy stamps @root"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(json["code"], "root_holds_no_tasks");
}
