//! Configured route-scope parse, unresolved-capture refusal, rule-B unique
//! expansion in `capture-complete`, and the task-home scopes.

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
        serde_json::json!({
            "key": "1",
            "kind": "album",
            "label": "Albums",
            "description": "Albums: accepting opens the record menu",
            "legend": [
                {"key": "1", "label": "Albums"},
                {"key": "2", "label": "Notebooks"}
            ]
        })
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

#[test]
fn accepted_notebook_scope_rows_parse_clean_until_the_note_is_typed() {
    let temp = TempDir::new("bob-cli-route-scope-notebook-need");
    let (vault, config) = expanding_scope_vault(&temp);

    // Picking the row from the bare `@2` menu and the unique `@2py`
    // expansion both leave the lone header `@python`.
    for draft in ["@2", "@2py"] {
        let json = scope_complete(&temp, &vault, &config, draft);
        let row = json["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .find(|row| row["route"] == "python")
            .unwrap_or_else(|| panic!("{draft}: python row: {json}"));
        let start = json["replacement"]["start"].as_u64().unwrap() as usize;
        let end = json["replacement"]["end"].as_u64().unwrap() as usize;
        let mut accepted = draft.to_string();
        accepted
            .replace_range(start..end, row["replacement"].as_str().unwrap());
        assert_eq!(accepted, "@python", "{json}");

        let output = bob_command()
            .arg("capture-parse")
            .arg("-f")
            .arg("json")
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_DIR", &vault)
            .arg("--")
            .arg(&accepted)
            .output()
            .expect("capture-parse");
        assert_success(&output);
        let parse: serde_json::Value =
            serde_json::from_str(stdout(&output).trim())
                .expect("capture-parse JSON");
        assert_eq!(parse["mode"], "notebook_note", "{parse}");
        assert_eq!(parse["needs"], serde_json::json!(["notebook_note"]));
        assert_eq!(parse["diagnostics"], serde_json::json!([]), "{parse}");
    }
}

const HOME_SCOPE_CONFIG: &str = "capture:\n  route_scopes:\n    1: album\n    2: notebook\n    3: prose\n    4: leaf\n    5: root\n    6: project\n    7: area\n";

fn home_scope_config(temp: &TempDir) -> std::path::PathBuf {
    let path = temp.path().join("bob-config.yml");
    write_file(&path, HOME_SCOPE_CONFIG);
    path
}

/// A small task-home vault: a top-level area with one root project and one
/// leaf project under it.
fn home_scope_vault(temp: &TempDir) -> std::path::PathBuf {
    let vault = route_scope_vault(temp);
    write_file(
        &vault.join("dev.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[root]]\"\n---\n# Dev\n",
    );
    write_file(
        &vault.join("sase.md"),
        "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\nstatus: wip\n---\n- [ ] #task #prj SASE ^prj\n",
    );
    write_file(
        &vault.join("sase_monitor.md"),
        "---\ntype: \"[[project]]\"\nparent: \"[[sase]]\"\nstatus: wip\n---\n- [ ] #task #prj Monitor ^prj\n",
    );
    vault
}

/// Every file under `vault` with its bytes, for zero-write assertions.
fn vault_bytes(
    vault: &std::path::Path,
) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    let mut pending = vec![vault.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("read vault dir") {
            let path = entry.expect("vault entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = fs::read(&path).expect("read vault file");
                files.insert(path, bytes);
            }
        }
    }
    files
}

fn capture_json(
    config: &std::path::Path,
    vault: &std::path::Path,
    dry_run: bool,
    draft: &str,
) -> (Option<i32>, serde_json::Value) {
    let mut command = bob_command();
    command.arg("capture").arg("-b").arg(vault);
    if dry_run {
        command.arg("-d");
    }
    let output = command
        .arg("-f")
        .arg("json")
        .env("BOB_CONFIG_FILE", config)
        .env("BOB_DIR", vault)
        .arg("--")
        .arg(draft)
        .output()
        .expect("capture");
    let json = serde_json::from_str(stdout(&output).trim())
        .unwrap_or_else(|error| panic!("{error}: {}", format_output(&output)));
    (output.status.code(), json)
}

#[test]
fn capture_parse_reports_the_four_task_home_scope_kinds() {
    let temp = TempDir::new("bob-cli-home-scope-parse");
    let config = home_scope_config(&temp);
    let vault = home_scope_vault(&temp);
    for (draft, key, kind) in [
        ("@4sa test", "4", "leaf"),
        ("test @5x", "5", "root"),
        ("@6 test", "6", "project"),
        ("@7c test", "7", "area"),
    ] {
        let output = bob_command()
            .arg("capture-parse")
            .arg("-f")
            .arg("json")
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_DIR", &vault)
            .arg("--")
            .arg(draft)
            .output()
            .expect("capture-parse");
        assert_success(&output);
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("JSON");
        assert_eq!(json["grammar"], 48, "{draft}");
        assert_eq!(json["needs"], serde_json::json!(["route"]), "{draft}");
        assert!(
            json["spans"].as_array().unwrap().iter().any(|span| {
                span["kind"] == "route_scope"
                    && span["key"] == key
                    && span["title"] == kind
            }),
            "{draft}: {json}"
        );
    }
}

#[test]
fn unresolved_task_home_scopes_refuse_without_writing() {
    let temp = TempDir::new("bob-cli-home-scope-refusal");
    let config = home_scope_config(&temp);
    let vault = home_scope_vault(&temp);
    let before = vault_bytes(&vault);
    for (draft, message) in [
        (
            "@4sa test",
            "`@4sa` is a leaf-project scope: pick a leaf project from the `@4` menu",
        ),
        (
            "@5x test",
            "`@5x` is a root-note scope: pick a root note from the `@5` menu",
        ),
        (
            "@6x test",
            "`@6x` is a project scope: pick a project from the `@6` menu",
        ),
        (
            "@7x test",
            "`@7x` is an area scope: pick an area from the `@7` menu",
        ),
    ] {
        for dry_run in [true, false] {
            let (code, json) = capture_json(&config, &vault, dry_run, draft);
            assert_eq!(code, Some(2), "{draft} dry_run={dry_run}: {json}");
            assert_eq!(json["code"], "route_scope_unresolved", "{json}");
            assert!(
                json["error"].as_str().unwrap_or_default().ends_with(message),
                "{draft}: {json}"
            );
        }
    }
    assert_eq!(
        vault_bytes(&vault),
        before,
        "a refused scope writes nothing"
    );
    assert!(!vault.join("4sa.md").exists());
}

#[test]
fn one_unresolved_home_scope_blocks_every_item_in_a_batch() {
    let temp = TempDir::new("bob-cli-home-scope-batch");
    let config = home_scope_config(&temp);
    let vault = home_scope_vault(&temp);
    let before = vault_bytes(&vault);
    let draft = "@sase_monitor Watch the queue\n\n@4sa Second item";
    for dry_run in [true, false] {
        let (code, json) = capture_json(&config, &vault, dry_run, draft);
        assert_eq!(code, Some(2), "dry_run={dry_run}: {json}");
        assert_eq!(json["code"], "route_scope_unresolved", "{json}");
    }
    assert_eq!(vault_bytes(&vault), before);

    // The accepted bare stem is an ordinary route: the same item files.
    let (code, json) =
        capture_json(&config, &vault, true, "@sase_monitor Watch the queue");
    assert_eq!(code, Some(0), "{json}");
}

#[test]
fn capture_complete_cli_reports_task_home_headers_and_rows() {
    let temp = TempDir::new("bob-cli-home-scope-complete");
    let config = home_scope_config(&temp);
    let vault = home_scope_vault(&temp);
    let output = bob_command()
        .arg("capture-complete")
        .arg("-f")
        .arg("json")
        .arg("-c")
        .arg("2")
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_DIR", &vault)
        .arg("--")
        .arg("@4")
        .output()
        .expect("capture-complete");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("JSON");
    assert_eq!(json["route_scope"]["kind"], "leaf", "{json}");
    assert_eq!(
        json["route_scope"]["description"],
        "Projects that report under another project"
    );
    assert_eq!(json["route_scope"]["broader"]["key"], "6");
    assert_eq!(json["route_scope"]["legend"].as_array().unwrap().len(), 7);
    let rows = json["candidates"].as_array().expect("rows");
    assert_eq!(rows.len(), 1, "{json}");
    assert_eq!(rows[0]["route"], "sase_monitor");
    assert_eq!(rows[0]["replacement"], "sase_monitor");
    assert_eq!(rows[0]["role"], "leaf");
    assert_eq!(rows[0]["breadcrumb"], serde_json::json!(["dev", "sase"]));
}

#[test]
fn capture_targets_json_ignores_route_scope_config() {
    let temp = TempDir::new("bob-cli-home-scope-targets");
    let config = home_scope_config(&temp);
    let vault = home_scope_vault(&temp);
    let run = |config: Option<&std::path::Path>| {
        let mut command = bob_command();
        if let Some(config) = config {
            command.env("BOB_CONFIG_FILE", config);
        }
        let output = command
            .arg("capture-targets")
            .arg("-b")
            .arg(&vault)
            .arg("-f")
            .arg("json")
            .output()
            .expect("capture-targets");
        assert_success(&output);
        output.stdout
    };
    assert_eq!(run(Some(&config)), run(None));
}

#[test]
fn capture_complete_proposes_home_scope_expansion_with_segment_overtype() {
    let temp = TempDir::new("bob-cli-home-scope-expand");
    let vault = home_scope_vault(&temp);
    let config = temp.path().join("bob-config.yml");
    write_file(
        &config,
        &format!("{HOME_SCOPE_CONFIG}  route_scope_expand: unique\n"),
    );

    let json = scope_complete(&temp, &vault, &config, "@4mon");
    assert_eq!(
        json["auto_apply"],
        serde_json::json!({
            "index": 0,
            "peel": {"text": "4mo", "cursor_after": 4},
            "overtype": "itor"
        }),
        "{json}"
    );
    let row = &json["candidates"][0];
    assert_eq!(row["replacement"], "sase_monitor");
    assert_eq!(row["match_kind"], "segment");
    assert_eq!(row["accelerator"], "s");
    assert!(row.get("continuation").is_none(), "{row}");

    // The accepted stem is an ordinary route: the parse keeps no scope.
    let parsed = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_DIR", &vault)
        .arg("--")
        .arg("Fix the race @sase_monitor")
        .output()
        .expect("capture-parse");
    assert_success(&parsed);
    let parsed: serde_json::Value =
        serde_json::from_str(stdout(&parsed).trim()).expect("parse JSON");
    assert_eq!(parsed["route"], "sase_monitor", "{parsed}");
    assert_eq!(parsed["needs"], serde_json::json!([]), "{parsed}");

    // A bare digit lists the menu with accelerators and never fires.
    let bare = scope_complete(&temp, &vault, &config, "@6");
    assert!(bare.get("auto_apply").is_none(), "{bare}");
    assert_eq!(bare["candidates"].as_array().map(Vec::len), Some(2));
}
