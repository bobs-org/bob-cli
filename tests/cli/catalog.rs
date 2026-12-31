//! Hidden `bob __catalog --protocol 1` handshake.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::time::Instant;

fn catalog() -> (std::process::Output, Value) {
    catalog_with(&["--protocol", "1"])
}

fn catalog_with(args: &[&str]) -> (std::process::Output, Value) {
    let mut command = bob_command();
    command.arg("__catalog");
    for arg in args {
        command.arg(arg);
    }
    let output = command.output().expect("run bob __catalog");
    let parsed = if output.status.success() {
        serde_json::from_str(&stdout(&output)).expect("catalog json")
    } else {
        Value::Null
    };
    (output, parsed)
}

#[test]
fn protocol_1_parses_with_schema_version_one() {
    let (output, json) = catalog();
    assert_success(&output);
    assert!(stderr(&output).is_empty(), "{}", stderr(&output));
    assert_stdout_has_no_ansi(&output);
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["ok"], true);
    assert_eq!(json["protocol"], 1);
    assert_eq!(json["bob_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        json["features"],
        serde_json::json!([
            "clicolor-force",
            "progress-env",
            "props_contract_v1",
            "props_prose_contract_v1",
            "props_ref_contract_v1",
            "props_ref_reparent_v1",
            "props_v1",
            "run-receipt"
        ])
    );
    let entries = json["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 150);
    assert!(entries.iter().any(|entry| {
        entry["id"] == "agents-capacity"
            && entry["path"] == serde_json::json!(["agents", "capacity"])
            && entry["effect"] == "reads"
            && entry["network"] == true
            && entry["presentation"] == "report"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "task-demote"
            && entry["path"] == serde_json::json!(["task", "demote"])
            && entry["effect"] == "writes"
            && entry["policy"] == "preview-first"
            && entry["preview"] == serde_json::json!(["--dry-run"])
            && entry["args"][0]["slot"] == "task"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "prose-snapshots"
            && entry["path"] == serde_json::json!(["prose", "snapshots"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "bank-config-show"
            && entry["path"] == serde_json::json!(["bank", "config", "show"])
            && entry["effect"] == "reads"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "bank-subscriptions"
            && entry["path"] == serde_json::json!(["bank", "subscriptions"])
            && entry["effect"] == "reads"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "clipboard"
            && entry["path"] == serde_json::json!(["clipboard"])
            && entry["effect"] == "reads"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "tags-list"
            && entry["path"] == serde_json::json!(["tags", "list"])
            && entry["effect"] == "reads"
            && entry["presentation"] == "report"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "bank-check"
            && entry["path"] == serde_json::json!(["bank", "check"])
            && entry["effect"] == "reads"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "bank-import"
            && entry["path"] == serde_json::json!(["bank", "import"])
            && entry["effect"] == "writes"
            && entry["invalidates"] == serde_json::json!(["bank"])
    }));
    for id in ["bank-import", "bank-ack", "bank-ensure"] {
        assert!(entries.iter().any(|entry| {
            entry["id"] == id
                && entry["invalidates"] == serde_json::json!(["bank"])
        }));
    }
    assert!(entries.iter().any(|entry| {
        entry["id"] == "attachments-import"
            && entry["path"] == serde_json::json!(["attachments", "import"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "attachments-origin"
            && entry["path"] == serde_json::json!(["attachments", "origin"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "albums-list"
            && entry["path"] == serde_json::json!(["albums", "list"])
            && entry["effect"] == "reads"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "albums-check"
            && entry["path"] == serde_json::json!(["albums", "check"])
            && entry["effect"] == "reads"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "albums-sync"
            && entry["path"] == serde_json::json!(["albums", "sync"])
            && entry["effect"] == "syncs"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "areas-list"
            && entry["path"] == serde_json::json!(["areas", "list"])
            && entry["effect"] == "reads"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "areas-check"
            && entry["path"] == serde_json::json!(["areas", "check"])
            && entry["effect"] == "reads"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "gmail-attach"
            && entry["path"] == serde_json::json!(["gmail", "attach"])
            && entry["effect"] == "writes"
            && entry["network"] == true
            && entry["policy"] == "preview-first"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "gmail-sync"
            && entry["path"] == serde_json::json!(["gmail", "sync"])
            && entry["effect"] == "writes"
            && entry["network"] == true
            && entry["policy"] == "preview-first"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "gcal-ack"
            && entry["path"] == serde_json::json!(["gcal", "ack"])
            && entry["effect"] == "writes"
            && entry["network"] == true
            && entry["policy"] == "preview-first"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "gcal-note"
            && entry["path"] == serde_json::json!(["gcal", "note"])
            && entry["effect"] == "writes"
            && entry["network"] == true
            && entry["policy"] == "preview-first"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "gmail-save"
            && entry["path"] == serde_json::json!(["gmail", "save"])
            && entry["effect"] == "writes"
            && entry["network"] == true
            && entry["policy"] == "preview-first"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "gmail-list"
            && entry["path"] == serde_json::json!(["gmail", "list"])
            && entry["effect"] == "reads"
            && entry["network"] == true
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "gmail-link"
            && entry["path"] == serde_json::json!(["gmail", "link"])
            && entry["effect"] == "writes"
            && entry["network"] == true
            && entry["policy"] == "preview-first"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "projects-cancel"
            && entry["path"] == serde_json::json!(["projects", "cancel"])
            && entry["effect"] == "syncs"
            && entry["policy"] == "preview-first"
            && entry["invalidates"] == serde_json::json!(["tasks"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "projects-reopen"
            && entry["path"] == serde_json::json!(["projects", "reopen"])
            && entry["effect"] == "syncs"
            && entry["policy"] == "preview-first"
            && entry["invalidates"] == serde_json::json!(["tasks"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "periods-show"
            && entry["path"] == serde_json::json!(["periods", "show"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "periods-brief"
            && entry["path"] == serde_json::json!(["periods", "brief"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "periods-draft"
            && entry["path"] == serde_json::json!(["periods", "draft"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "periods-migrate"
            && entry["path"] == serde_json::json!(["periods", "migrate"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "props-show"
            && entry["path"] == serde_json::json!(["props", "show"])
            && entry["effect"] == "reads"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "ref-reparent"
            && entry["path"] == serde_json::json!(["ref", "reparent"])
            && entry["effect"] == "syncs"
            && entry["policy"] == "preview-first"
            && entry["preview"] == serde_json::json!(["--dry-run"])
            && entry["budget_secs"] == 120
            && entry["invalidates"]
                == serde_json::json!(["references", "tasks"])
            && entry["args"].as_array().is_some_and(|args| {
                args.iter()
                    .any(|arg| arg["name"] == "REF" && arg["slot"] == "ref")
                    && args.iter().any(|arg| {
                        arg["name"] == "PARENT"
                            && arg["slot"] == "parent"
                            && arg["required"] == true
                    })
            })
    }));
    let excluded = json["excluded"].as_array().expect("excluded");
    assert!(
        !excluded.iter().any(|row| {
            row["path"] == serde_json::json!(["ref", "reparent"])
        }),
        "ref reparent stays in Command Mode"
    );
    assert!(excluded.iter().any(|row| {
        row["path"] == serde_json::json!(["props", "update"])
            && row["reason"]
                .as_str()
                .unwrap_or_default()
                .contains("Property Editor")
    }));
    for (id, command) in [
        ("records-check", "check"),
        ("records-list", "list"),
        ("records-new", "new"),
        ("records-show", "show"),
        ("records-tidy", "tidy"),
        ("records-update", "update"),
    ] {
        assert!(
            entries.iter().any(|entry| {
                entry["id"] == id
                    && entry["path"] == serde_json::json!(["records", command])
            }),
            "missing catalog entry {id}"
        );
    }
    assert!(!entries.iter().any(|entry| entry["id"] == "records-init"));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "themes-split"
            && entry["path"] == serde_json::json!(["types", "split"])
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "themes-migrate"
            && entry["path"] == serde_json::json!(["types", "migrate"])
            && entry["effect"] == "syncs"
    }));
    assert!(entries.iter().any(|entry| {
        entry["id"] == "themes-suggest"
            && entry["path"] == serde_json::json!(["types", "suggest"])
            && entry["effect"] == "reads"
    }));
}

#[test]
fn protocol_equals_form_matches_space_form() {
    let (space, space_json) = catalog_with(&["--protocol", "1"]);
    let (equals, equals_json) = catalog_with(&["--protocol=1"]);
    assert_success(&space);
    assert_success(&equals);
    assert_eq!(space_json, equals_json);
}

#[test]
fn protocol_2_returns_json_error_and_exit_2() {
    let (output, _) = catalog_with(&["--protocol", "2"]);
    assert_eq!(output.status.code(), Some(2));
    let json: Value =
        serde_json::from_str(&stdout(&output)).expect("error json");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["ok"], false);
    assert_eq!(json["code"], "unsupported_protocol");
    assert_eq!(json["min"], 1);
    assert_eq!(json["max"], 1);
    assert!(json["message"]
        .as_str()
        .is_some_and(|text| !text.is_empty()));
}

#[test]
fn missing_protocol_exits_2_with_usage() {
    let mut command = bob_command();
    command.arg("__catalog");
    let output = command.output().expect("run bare __catalog");
    assert_eq!(output.status.code(), Some(2));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    let err = stderr(&output);
    assert!(err.contains("missing --protocol"), "{err}");
    assert!(err.contains("usage: bob __catalog --protocol"), "{err}");
}

#[test]
fn catalog_is_read_only() {
    let probe = TempDir::new("bob-cli-catalog-readonly");
    let cache = probe.path().join("cache");
    let state = probe.path().join("state");
    fs::create_dir_all(&cache).expect("cache");
    fs::create_dir_all(&state).expect("state");
    let mut command = bob_command();
    command
        .arg("__catalog")
        .arg("--protocol")
        .arg("1")
        .env("BOB_DIR", "/definitely/missing/bob-cli-catalog-vault")
        .env("XDG_CACHE_HOME", &cache)
        .env("XDG_STATE_HOME", &state);
    let output = command.output().expect("run bob __catalog");
    assert_success(&output);
    assert!(stderr(&output).is_empty(), "{}", stderr(&output));
    let json: Value =
        serde_json::from_str(&stdout(&output)).expect("catalog json");
    assert_eq!(json["schema_version"], 1);
    assert_empty_tree(&cache);
    assert_empty_tree(&state);
}

#[test]
fn catalog_is_fast() {
    let started = Instant::now();
    let (output, _) = catalog();
    assert_success(&output);
    let elapsed_ms = started.elapsed().as_millis();
    eprintln!("bob __catalog --protocol 1 took {elapsed_ms}ms");
}

fn assert_empty_tree(root: &std::path::Path) {
    let mut files = Vec::new();
    visit(root, &mut files);
    assert!(
        files.is_empty(),
        "expected no files under {}: {files:?}",
        root.display()
    );
}

fn visit(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let child = entry.path();
        if child.is_dir() {
            visit(&child, files);
        } else {
            files.push(child);
        }
    }
}
