//! Configured route-scope parse, unresolved-capture refusal, and rule-B
//! unique expansion in `capture-complete`.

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
    assert_eq!(json["grammar"], 48);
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

fn expanding_scope_vault(
    temp: &TempDir,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let vault = route_scope_vault(temp);
    write_file(&vault.join("body.md"), "---\ntype: [[area]]\n---\n");
    for (stem, noun) in [
        ("sase_blog_zettel", "zettel"),
        ("subscriptions", "subscription"),
    ] {
        write_file(
            &vault.join(format!("{stem}.md")),
            &format!(
                "---\nparent: \"[[body]]\"\ntype: [[album]]\nrecord: {{noun: {noun}}}\n---\n# {stem}\n"
            ),
        );
    }
    write_file(
        &vault.join("python.md"),
        "---\nparent: \"[[body]]\"\ntype: \"[[notebook]]\"\n---\n\n# **Python**\n",
    );
    let config = temp.path().join("bob-config.yml");
    write_file(
        &config,
        concat!(
            "capture:\n",
            "  route_scopes:\n",
            "    1: album\n",
            "    2: notebook\n",
            "  route_scope_expand: unique\n",
        ),
    );
    (vault, config)
}

fn scope_complete(
    temp: &TempDir,
    vault: &std::path::Path,
    config: &std::path::Path,
    draft: &str,
) -> serde_json::Value {
    let output = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(vault)
        .arg("-c")
        .arg(draft.len().to_string())
        .arg("-f")
        .arg("json")
        .env("BOB_CONFIG_FILE", config)
        .env("XDG_CACHE_HOME", temp.path().join("cache"))
        .arg("--")
        .arg(draft)
        .output()
        .expect("capture-complete");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("completion JSON")
}

#[test]
fn capture_complete_proposes_unique_album_scope_expansion() {
    let temp = TempDir::new("bob-cli-route-scope-expand");
    let (vault, config) = expanding_scope_vault(&temp);

    let json = scope_complete(&temp, &vault, &config, "@1z");
    assert_eq!(json["context"], "route");
    assert_eq!(
        json["route_scope"],
        serde_json::json!({"key": "1", "kind": "album", "label": "Albums"})
    );
    assert_eq!(
        json["auto_apply"],
        serde_json::json!({
            "index": 0,
            "peel": {"text": "1", "cursor_after": 2},
            "overtype": null
        }),
        "{json}"
    );
    let row = &json["candidates"][0];
    assert_eq!(row["replacement"], "sase_blog_zettel/");
    assert_eq!(row["accelerator"], "b");
    assert_eq!(row["continuation"]["cursor"], 18);

    let notebook = scope_complete(&temp, &vault, &config, "@2py");
    assert_eq!(notebook["auto_apply"]["overtype"], "thon", "{notebook}");
    assert_eq!(
        notebook["auto_apply"]["peel"],
        serde_json::json!({"text": "2p", "cursor_after": 3})
    );

    for menu in ["@1", "@1s"] {
        let json = scope_complete(&temp, &vault, &config, menu);
        assert!(json.get("auto_apply").is_none(), "{menu}: {json}");
    }
}
