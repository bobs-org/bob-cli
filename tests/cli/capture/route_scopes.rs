//! Configured route-scope parse and unresolved-capture refusal.

use crate::support::*;
use std::fs;

fn route_scope_config(temp: &TempDir) -> std::path::PathBuf {
    let path = temp.path().join("bob-config.yml");
    write_file(
        &path,
        "capture:\n  route_scopes:\n    1: album\n    2: notebook\n    3: prose\n",
    );
    path
}

fn route_scope_vault(temp: &TempDir) -> std::path::PathBuf {
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    vault
}

#[test]
fn capture_parse_reports_configured_route_scope() {
    let temp = TempDir::new("bob-cli-route-scope-parse");
    let config = route_scope_config(&temp);
    let vault = route_scope_vault(&temp);
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_DIR", &vault)
        .arg("--")
        .arg("@1sa Make zettel")
        .output()
        .expect("capture-parse");
    assert_success(&output);
    let json: serde_json::Value = serde_json::from_str(stdout(&output).trim())
        .expect("capture-parse JSON");
    assert_eq!(json["grammar"], 47);
    assert_eq!(json["mode"], "incomplete");
    assert_eq!(json["needs"], serde_json::json!(["route"]));
    assert!(json["spans"].as_array().unwrap().iter().any(|span| {
        span["kind"] == "route_scope"
            && span["key"] == "1"
            && span["title"] == "album"
    }));
}

#[test]
fn dry_run_refuses_unresolved_route_scope_without_writing() {
    let temp = TempDir::new("bob-cli-route-scope-refusal");
    let config = route_scope_config(&temp);
    let vault = route_scope_vault(&temp);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("-f")
        .arg("json")
        .env("BOB_CONFIG_FILE", &config)
        .arg("--")
        .arg("@1sa Make zettel")
        .output()
        .expect("capture dry-run");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json: serde_json::Value = serde_json::from_str(stdout(&output).trim())
        .expect("capture JSON error");
    assert_eq!(json["code"], "route_scope_unresolved");
    assert!(
        json["error"]
            .as_str()
            .unwrap_or_default()
            .contains("album scope"),
        "{json}"
    );
    assert_eq!(
        fs::read_dir(&vault)
            .expect("vault remains readable")
            .count(),
        0,
        "an unresolved scope must not create a note"
    );
}
