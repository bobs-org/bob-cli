//! Go To Notes rows from `capture-complete --goto notes`.

use crate::support::*;
use std::fs;
use std::path::Path;

const BOB_NOW: &str = "2026-11-14 10:00:00";

fn write_catalog_vault(vault: &Path) {
    write_file(&vault.join("mac_inbox.md"), "# inbox\n");
    write_file(
        &vault.join("life.md"),
        "---\ntype: [[area]]\ncolor: green\n---\n",
    );
    write_file(
        &vault.join("cash.md"),
        "---\ntype: [[area]]\nparent: \"[[life]]\"\naliases:\n  - money\n---\n",
    );
    write_file(
        &vault.join("sase.md"),
        "---\ntype: [[project]]\nstatus: wip\nparent: \"[[life]]\"\n---\n\n- [ ] Ship it ^prj\n",
    );
    write_file(
        &vault.join("ideas.md"),
        "---\ntitle: Ideas\naliases:\n  - sparks\n---\n",
    );
    write_file(&vault.join("2026/20261114.md"), "# plain daily\n");
    write_file(
        &vault.join("done/a_done.md"),
        "---\ntitle: A\nparent: \"[[areas/a]]\"\n---\n",
    );
    write_file(&vault.join("ref_history/old.md"), "# old\n");
    write_file(&vault.join("2026/20261114_habit.md"), "# old satellite\n");
    write_file(&vault.join("x.base"), "---\ntitle: Base\n---\n");
    write_file(&vault.join("_meta/hidden.md"), "# machinery\n");
}

/// The `--goto notes` rows for a whole query.
fn goto_notes(vault: &Path, query: &str) -> serde_json::Value {
    complete_json_with_flags(vault, query.len(), query, &["-g", "notes"])
}

fn complete_json_with_flags(
    vault: &Path,
    cursor: usize,
    text: &str,
    flags: &[&str],
) -> serde_json::Value {
    let output = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(vault)
        .args(flags)
        .arg("-c")
        .arg(cursor.to_string())
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(text)
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run note_goto completion");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
        panic!(
            "completion stdout should be JSON: {error}\n{}",
            format_output(&output)
        )
    })
}

#[test]
fn goto_notes_reports_the_vault_root_and_living_rows() {
    let temp = TempDir::new("bob-cli-capture-note-goto-complete");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    // `vault_root` is canonicalized by the catalog, so compare canonical
    // forms: on macOS the temp vault sits under the `/var` → `/private/var`
    // symlink and the as-passed path never equals the reported root.
    let expected_root = std::fs::canonicalize(&vault)
        .unwrap_or_else(|_| vault.clone())
        .display()
        .to_string();
    for query in ["", "ca"] {
        let json = goto_notes(&vault, query);
        assert_goto_notes_envelope(&json, query);
        assert_eq!(json["note_goto"]["vault_root"], expected_root, "{json}");
        let listed =
            json["note_goto"]["listed"].as_u64().expect("listed count");
        assert!(listed >= 1, "{json}");
        let candidates =
            json["candidates"].as_array().expect("candidates array");
        if query.is_empty() {
            assert_eq!(listed, candidates.len() as u64, "{json}");
            assert_eq!(
                candidates[0]["note_path"], "2026/20261114.md",
                "{json}"
            );
            assert_eq!(candidates[0]["kind"], "daily", "{json}");
            assert_eq!(candidates[0]["group"], "today", "{json}");
            let inbox = candidates
                .iter()
                .find(|row| row["note_path"] == "mac_inbox.md")
                .expect("inbox row");
            assert_eq!(inbox["kind"], "inbox", "{inbox}");
            assert_eq!(inbox["group"], "inbox", "{inbox}");
            assert!(
                candidates.iter().all(|row| row["replacement"] == ""),
                "{json}"
            );
            assert!(
                candidates
                    .iter()
                    .all(|row| row["note_path"] != "_meta/hidden.md"),
                "hidden machinery must not list: {json}"
            );
            let view = candidates
                .iter()
                .find(|row| row["note_path"] == "x.base")
                .expect("view row");
            assert_eq!(view["kind"], "view", "{view}");
        } else {
            assert_eq!(listed, 7, "{json}");
            assert!(
                candidates.iter().any(|row| row["note_path"] == "cash.md"),
                "query ca should match cash: {json}"
            );
            assert!(
                candidates.iter().all(|row| row["replacement"] == ""),
                "{json}"
            );
        }
    }
}

#[test]
fn complete_note_goto_candidates_carry_contract_keys() {
    let temp = TempDir::new("bob-cli-complete-note-goto-keys");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    let json = goto_notes(&vault, "");
    assert_eq!(json["note_goto"]["archived"], false, "{json}");
    let raw_output = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(&vault)
        .args(["-g", "notes", "-c", "0", "-f", "json", "--", ""])
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run note_goto completion");
    assert_success(&raw_output);
    let raw = stdout(&raw_output);
    let candidates = json["candidates"].as_array().expect("candidates array");
    assert!(!candidates.is_empty(), "{json}");

    let required = [
        "replacement",
        "note_path",
        "kind",
        "title",
        "match_keys",
        "rank",
    ];
    let body = raw
        .split_once("\"candidates\":")
        .expect("candidates array")
        .1;
    let mut cursor = 0;
    for key in required {
        let needle = format!("\"{key}\":");
        let at = body[cursor..].find(&needle).unwrap_or_else(|| {
            panic!("missing key {key} in candidate order: {body}")
        });
        cursor += at + needle.len();
    }

    for candidate in candidates {
        for key in required {
            assert!(
                candidate.get(key).is_some(),
                "missing {key} in {candidate}"
            );
        }
        assert_eq!(candidate["replacement"], "", "{candidate}");
        let keys = candidate["match_keys"]
            .as_array()
            .expect("match_keys array");
        assert!(!keys.is_empty(), "{candidate}");
        assert_eq!(keys[0], candidate["title"], "{candidate}");
    }

    let cash = candidates
        .iter()
        .find(|row| row["note_path"] == "cash.md")
        .expect("cash row");
    assert_eq!(cash["kind"], "area");
    assert_eq!(cash["title"], "cash");
    assert_eq!(cash["match_keys"][0], "cash");
    assert!(
        cash["match_keys"]
            .as_array()
            .expect("keys")
            .iter()
            .any(|key| key == "money"),
        "{cash}"
    );
    assert_eq!(cash["group"], "areas");
}

#[test]
fn complete_note_goto_query_ranks_match_keys_then_path() {
    let temp = TempDir::new("bob-cli-complete-note-goto-rank");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    let money = goto_notes(&vault, "money");
    let money_paths: Vec<&str> = money["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .map(|row| row["note_path"].as_str().expect("note_path"))
        .collect();
    assert_eq!(money_paths.first().copied(), Some("cash.md"), "{money}");

    let sparks = goto_notes(&vault, "sparks");
    let sparks_paths: Vec<&str> = sparks["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .map(|row| row["note_path"].as_str().expect("note_path"))
        .collect();
    assert_eq!(sparks_paths.first().copied(), Some("ideas.md"), "{sparks}");
}

#[test]
fn goto_notes_ignores_the_all_tasks_flag() {
    let temp = TempDir::new("bob-cli-complete-note-goto-flags");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    let plain = goto_notes(&vault, "");
    let all = complete_json_with_flags(&vault, 0, "", &["-a", "-g", "notes"]);
    assert_eq!(all, plain);
}

#[test]
fn complete_note_goto_archive_scope_is_explicit_and_ranked() {
    let temp = TempDir::new("bob-cli-complete-note-goto-archive");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    let living = goto_notes(&vault, "");
    let archive =
        complete_json_with_flags(&vault, 0, "", &["-g", "notes", "-A"]);
    assert_eq!(living["note_goto"]["archived"], false, "{living}");
    assert_eq!(archive["note_goto"]["archived"], true, "{archive}");
    assert!(
        !living["candidates"]
            .as_array()
            .expect("living candidates")
            .iter()
            .any(|row| row["note_path"] == "done/a_done.md"),
        "{living}"
    );
    let rows = archive["candidates"].as_array().expect("archive rows");
    assert_eq!(rows[0]["note_path"], "done/a_done.md", "{archive}");
    assert_eq!(rows[0]["kind"], "archive", "{archive}");
    assert_eq!(rows[0]["group"], "done", "{archive}");
    assert_eq!(rows[0]["title"], "A", "{archive}");
    assert!(rows.iter().any(|row| {
        row["note_path"] == "ref_history/old.md" && row["kind"] == "archive"
    }));
    assert!(rows.iter().any(|row| {
        row["note_path"] == "2026/20261114_habit.md"
            && row["kind"] == "satellite"
            && row["title"] == "2026-11-14 habit"
    }));

    let filtered = complete_json_with_flags(
        &vault,
        1,
        "a",
        &["--goto", "notes", "--archived-notes"],
    );
    assert_eq!(filtered["note_goto"]["archived"], true, "{filtered}");
    assert_eq!(
        filtered["candidates"][0]["note_path"], "done/a_done.md",
        "{filtered}"
    );
}

#[test]
fn archived_notes_flag_is_ignored_outside_note_goto() {
    let temp = TempDir::new("bob-cli-complete-archived-notes-scope");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    for (text, cursor) in [("//", 2), (":", 1), ("[[cash", 6)] {
        let plain = complete_json_with_flags(&vault, cursor, text, &[]);
        let flagged = complete_json_with_flags(&vault, cursor, text, &["-A"]);
        assert_eq!(flagged["context"], plain["context"], "{text}: {flagged}");
        assert_eq!(flagged["candidates"], plain["candidates"], "{text}");
        assert_eq!(flagged.get("note_goto"), plain.get("note_goto"), "{text}");
    }
}

#[test]
fn complete_note_goto_human_lines_show_kind_title_and_path() {
    let temp = TempDir::new("bob-cli-complete-note-goto-human");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    let human = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(&vault)
        .args(["-g", "notes", "-c", "0", "--", ""])
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run human note_goto completion");
    assert_success(&human);
    let out = stdout(&human);
    assert!(out.contains("note_goto"), "{out}");
    assert!(out.contains("cash  · cash.md"), "{out}");
    assert!(out.contains("area"), "{out}");
    assert!(
        out.contains("inbox  · mac_inbox.md") || out.contains("mac_inbox.md"),
        "{out}"
    );
    assert!(out.contains("candidates"), "{out}");
    assert!(!out.contains("_meta/hidden.md"), "{out}");
}

#[test]
fn complete_note_goto_archive_human_lines_keep_the_row_format() {
    let temp = TempDir::new("bob-cli-complete-note-goto-archive-human");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    let output = bob_command()
        .arg("capture-complete")
        .args(["-g", "notes", "-A", "-b"])
        .arg(&vault)
        .args(["-c", "0", "--", ""])
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run archived note_goto completion");
    assert_success(&output);
    let out = stdout(&output);
    assert!(out.contains("archive A  · done/a_done.md"), "{out}");
    assert!(
        out.contains("satellite 2026-11-14 habit  · 2026/20261114_habit.md"),
        "{out}"
    );
}

#[test]
fn shell_completion_serves_no_note_goto_rows() {
    let temp = TempDir::new("bob-cli-complete-note-goto-shell");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    let output = bob_completion_command()
        .arg("__complete")
        .arg("zsh")
        .arg("--protocol")
        .arg("1")
        .arg("--")
        .arg("bob")
        .arg("capture")
        .arg("//")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run bob __complete");
    assert_success(&output);
    let out = stdout(&output);
    assert!(!out.contains("cash.md"), "nothing is insertable: {out}");
    assert!(!out.contains("mac_inbox"), "nothing is insertable: {out}");
}

/// The `--goto notes` envelope: every range is the whole TEXT.
fn assert_goto_notes_envelope(json: &serde_json::Value, text: &str) {
    let whole = serde_json::json!({"start": 0, "end": text.len()});
    assert_eq!(json["ok"], true, "{json}");
    assert_eq!(json["schema_version"], 1, "{json}");
    assert_eq!(json["grammar"], 60, "{json}");
    assert_eq!(json["context"], "note_goto", "{text:?}: {json}");
    assert_eq!(json["replacement"], whole, "{text:?}: {json}");
    assert!(json.get("query").is_none(), "{json}");
    assert_eq!(
        json["picker"],
        serde_json::json!({
            "kind": "note_goto",
            "scope": "vault",
            "scope_token": "notes",
            "marker_range": whole,
            "trigger_removal_range": whole,
        }),
        "{text:?}: {json}"
    );
}

fn note_paths(json: &serde_json::Value) -> Vec<String> {
    json["candidates"]
        .as_array()
        .expect("candidates array")
        .iter()
        .map(|row| row["note_path"].as_str().expect("note_path").to_string())
        .collect()
}

#[test]
fn goto_notes_envelope_is_the_same_for_living_and_archived_rows() {
    let temp = TempDir::new("bob-cli-goto-flag-notes-envelope");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    for (archived, listed) in [(false, 7), (true, 3)] {
        for query in ["", "money", "a", "2026/20261114", "nomatch"] {
            let mut flags = vec!["--goto", "notes"];
            if archived {
                flags.push("--archived-notes");
            }
            let json =
                complete_json_with_flags(&vault, query.len(), query, &flags);
            assert_goto_notes_envelope(&json, query);
            assert_eq!(json["note_goto"]["archived"], archived, "{json}");
            assert_eq!(json["note_goto"]["listed"], listed, "{json}");
            match query {
                "" => assert_eq!(note_paths(&json).len(), listed, "{json}"),
                "nomatch" => assert!(note_paths(&json).is_empty(), "{json}"),
                _ => {}
            }
        }
    }
}

#[test]
fn goto_notes_reads_text_as_a_plain_query_up_to_the_cursor() {
    let temp = TempDir::new("bob-cli-goto-flag-notes-plain");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);
    write_file(
        &vault.join("trips/café crawl.md"),
        "---\ntitle: Café crawl\n---\n",
    );
    let goto = |cursor: usize, text: &str| {
        complete_json_with_flags(&vault, cursor, text, &["-g", "notes"])
    };

    for text in ["crawl café", "trips/café crawl"] {
        let json = goto(text.len(), text);
        assert_goto_notes_envelope(&json, text);
        assert_eq!(note_paths(&json), ["trips/café crawl.md"], "{json}");
    }

    // The sigils and markers are ordinary query text here.
    for text in ["/fix", "//cash", "@cash", "#", "%t", "[[cash"] {
        assert_goto_notes_envelope(&goto(text.len(), text), text);
    }

    let text = "money café";
    let middle = goto(5, text);
    assert_goto_notes_envelope(&middle, text);
    assert_eq!(middle["cursor"], 5, "{middle}");
    assert_eq!(note_paths(&middle), note_paths(&goto(5, "money")));
    assert_eq!(note_paths(&middle)[0], "cash.md", "{middle}");
    assert_eq!(goto(0, text)["candidates"], goto(0, "")["candidates"]);
}

#[test]
fn goto_notes_refuses_closed_tasks() {
    let temp = TempDir::new("bob-cli-goto-flag-notes-closed");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_catalog_vault(&vault);

    let output = bob_command()
        .args(["capture-complete", "-g", "notes", "-C", "-c", "0", "-b"])
        .arg(&vault)
        .args(["-f", "json", "--", ""])
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run --goto notes --closed-tasks");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json: serde_json::Value = serde_json::from_str(stdout(&output).trim())
        .expect("JSON error envelope");
    assert_eq!(json["ok"], false, "{json}");
    assert!(
        json.to_string()
            .contains("--closed-tasks works only with --goto tasks"),
        "{json}"
    );
}
