//! First-level drawer bullets on new tasks and new project notes.

use crate::support::*;
use std::fs;

fn capture_json(vault: &std::path::Path, draft: &str) -> serde_json::Value {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg(draft)
        .env("BOB_NOW", "2026-06-15")
        .output()
        .expect("run capture");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn capture_error(vault: &std::path::Path, draft: &str) -> serde_json::Value {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg(draft)
        .env("BOB_NOW", "2026-06-15")
        .output()
        .expect("run refused capture");
    assert!(!output.status.success(), "{}", format_output(&output));
    serde_json::from_str(stdout(&output).trim()).expect("error JSON")
}

#[test]
fn new_task_shortcut_renders_the_notebook_create_title() {
    let temp = TempDir::new("bob-cli-drawer-bullet-new-task");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let json = capture_json(
        &vault,
        "@work Ship Postgres\n- #future-work\n  - try logical replication",
    );
    assert_eq!(
        json["sub_bullets"],
        serde_json::json!([
            "\t- **Future Work**",
            "\t\t- try logical replication"
        ]),
        "{json}"
    );
    let note = fs::read_to_string(vault.join("work.md")).expect("work note");
    assert!(note.contains("\t- **Future Work**\n"), "{note}");
    assert!(note.contains("\t\t- try logical replication\n"), "{note}");
}

#[test]
fn catalog_spelling_wins_for_a_slug() {
    let temp = TempDir::new("bob-cli-drawer-bullet-catalog");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(
        &vault.join("seed.md"),
        concat!(
            "- [ ] #task Seed drawers [created::2026-01-01] ^seed\n",
            "\t- **Non Goals**\n",
            "\t\t- skip the rewrite\n",
        ),
    );
    let json = capture_json(
        &vault,
        "@work Cut the scope\n- #non-goals\n  - no rewrite pass",
    );
    assert_eq!(
        json["sub_bullets"],
        serde_json::json!(["\t- **Non Goals**", "\t\t- no rewrite pass"]),
        "{json}"
    );
}

#[test]
fn repeated_keys_merge_in_draft_order() {
    let temp = TempDir::new("bob-cli-drawer-bullet-merge");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let json = capture_json(
        &vault,
        "@work Ship it\n- #future-work\n  - first\n- **FUTURE WORK**\n  - second",
    );
    assert_eq!(
        json["sub_bullets"],
        serde_json::json!([
            "\t- **Future Work**",
            "\t\t- first",
            "\t\t- second"
        ]),
        "{json}"
    );
}

#[test]
fn reserved_childless_and_text_refusals() {
    let temp = TempDir::new("bob-cli-drawer-bullet-refuse");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let reserved = capture_error(
        &vault,
        "@work Ship it\n- #schedule-log\n  - a managed line",
    );
    assert_eq!(reserved["code"], "reserved_drawer", "{reserved}");
    let empty = capture_error(&vault, "@work Ship it\n- #future-work");
    assert_eq!(empty["code"], "empty_drawer_bullet", "{empty}");
    let extra =
        capture_error(&vault, "@work Ship it\n- #requirements Postgres 17");
    assert_eq!(extra["code"], "drawer_bullet_text", "{extra}");
}

#[test]
fn same_line_note_is_not_under_task() {
    let temp = TempDir::new("bob-cli-drawer-bullet-position");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(
        &vault.join("foo.md"),
        "- [ ] #task Existing [created::2026-01-01] ^bar\n",
    );
    let json = capture_error(
        &vault,
        "@foo+bar a same-line note\n- #future-work\n  - nested",
    );
    assert_eq!(json["code"], "drawer_bullet_position", "{json}");
}

#[test]
fn punctuated_drawer_merges_into_the_existing_drawer() {
    let temp = TempDir::new("bob-cli-drawer-punctuated-commit");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(
        &vault.join("foo.md"),
        concat!(
            "- [ ] #task Parent task [created::2026-01-01] ^bar\n",
            "\t- **What Is Sase?**\n",
            "\t\t- first\n",
            "\t\t- second\n",
            "\t\t- third\n",
        ),
    );
    let draft = "@foo+bar\n- **What Is Sase?**\n  - fourth note";

    let parse = parse_json(draft);
    assert!(
        !diagnostic_codes(&parse).contains(&"reserved_drawer".to_string()),
        "{draft:?}: {parse}"
    );

    let (preview, commit) = preview_and_commit(&vault, draft);
    let preview = preview.unwrap_or_else(|error| panic!("preview: {error}"));
    assert_eq!(preview["dry_run"], serde_json::json!(true), "{preview}");
    let commit = commit.unwrap_or_else(|error| panic!("commit: {error}"));
    let notes = commit["notes"].as_array().expect("notes array");
    assert_eq!(notes.len(), 1, "{commit}");
    assert_eq!(
        notes[0]["drawer"]["title"],
        serde_json::json!("What Is Sase?"),
        "{commit}"
    );
    let file = fs::read_to_string(vault.join("foo.md")).expect("foo.md");
    assert_eq!(file.matches("What Is Sase?").count(), 1, "{file}");
    assert!(file.contains("— fourth note"), "{file}");
    let drawer_pos = file.find("What Is Sase?").expect("drawer");
    let third_pos = file.find("- third").expect("third");
    let fourth_pos = file.find("— fourth note").expect("fourth");
    assert!(
        drawer_pos < third_pos && third_pos < fourth_pos,
        "fourth note lands last in the drawer: {file}"
    );

    // A childless plain-caps repeat is ordinary content: it files a plain
    // note, never a drawer header or a refusal.
    let childless = capture_json(&vault, "@foo+bar\n- WHAT IS SASE?");
    assert_eq!(childless["notes"][0]["drawer"], serde_json::Value::Null);
    let file = fs::read_to_string(vault.join("foo.md")).expect("foo.md");
    assert!(
        file.contains("\t- *2026-06-15 00:00* — WHAT IS SASE?\n"),
        "{file}"
    );
    assert_eq!(file.matches("WHAT IS SASE?").count(), 1, "{file}");
}

#[test]
fn childless_all_caps_stays_a_plain_bullet() {
    let temp = TempDir::new("bob-cli-drawer-bullet-nyc");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let json = capture_json(&vault, "@work Plan trip\n- NYC");
    assert_eq!(
        json["sub_bullets"],
        serde_json::json!(["\t- NYC"]),
        "{json}"
    );
}

#[test]
fn project_note_shortcut_becomes_a_section() {
    let temp = TempDir::new("bob-cli-drawer-bullet-prj");
    let vault = temp.path().join("vault");
    write_file(&vault.join("cash.md"), "---\ntype: \"[[area]]\"\n---\n");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("@cash^auth1@ Parent\n- **Future Work**\n  - nested detail")
        .env("BOB_NOW", "2026-09-20 14:31:07")
        .env("TZ", "UTC0")
        .output()
        .expect("run project-note capture");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
    assert_eq!(
        json["project_note"]["sections"],
        serde_json::json!(["Future Work"]),
        "{json}"
    );
    let contents =
        fs::read_to_string(vault.join("cash_auth1.md")).expect("note");
    assert!(contents.contains("## Future Work"), "{contents}");
    assert!(contents.contains("- nested detail"), "{contents}");
}

// ---------------------------------------------------------------------------
// Reserved drawer names: capture-parse, the dry-run preview, and the commit
// agree (the editor's lexical diagnostic uses the resolver's code and copy).
// ---------------------------------------------------------------------------

fn parse_json(draft: &str) -> serde_json::Value {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

fn diagnostic_codes(parse: &serde_json::Value) -> Vec<String> {
    parse["diagnostics"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| row["code"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Run the draft through the dry-run preview and the real commit.
fn preview_and_commit(
    vault: &std::path::Path,
    draft: &str,
) -> (
    Result<serde_json::Value, serde_json::Value>,
    Result<serde_json::Value, serde_json::Value>,
) {
    let run = |dry_run: bool| {
        let mut command = bob_command();
        command
            .arg("capture")
            .arg("-b")
            .arg(vault)
            .arg("-f")
            .arg("json");
        if dry_run {
            command.arg("--dry-run");
        }
        let output = command
            .arg("--")
            .arg(draft)
            .env("BOB_NOW", "2026-06-15")
            .output()
            .expect("run capture");
        let value: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("capture JSON");
        if output.status.success() {
            Ok(value)
        } else {
            Err(value)
        }
    };
    (run(true), run(false))
}

#[test]
fn drawer_reports_bold_marker_and_preview_annotations() {
    let temp = TempDir::new("bob-cli-drawer-marker-json");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(
        &vault.join("foo.md"),
        concat!(
            "- [ ] #task Parent [created:: 2026-01-01] ^bar\n",
            "\t- **Notes**\n",
            "\t\t- first\n",
        ),
    );

    // A bold drawer reports its marker; dry-run and commit describe the same
    // destination.
    let (preview, commit) =
        preview_and_commit(&vault, "@foo+bar\n- #notes\n  - second");
    let preview = preview.unwrap_or_else(|error| panic!("preview: {error}"));
    let commit = commit.unwrap_or_else(|error| panic!("commit: {error}"));
    for json in [&preview, &commit] {
        assert_eq!(
            json["notes"][0]["drawer"],
            serde_json::json!({
                "title": "Notes",
                "key": "NOTES",
                "marker": "bold",
                "created": false,
            }),
            "{json}"
        );
    }
    let block = &commit["task_blocks"][0];
    let header = block["lines"]
        .as_array()
        .expect("lines array")
        .iter()
        .find(|row| row["text"] == "\t- **Notes**")
        .expect("bold header line");
    assert_eq!(
        header["drawer"],
        serde_json::json!({
            "title": "Notes",
            "key": "NOTES",
            "marker": "bold",
            "empty": false,
        }),
        "{block}"
    );
    let note = block["lines"]
        .as_array()
        .expect("lines array")
        .iter()
        .find(|row| row["text"] == "\t\t- first")
        .expect("drawer note line");
    assert!(note.get("drawer").is_none(), "{block}");

    // A created drawer reports the bold marker on both responses.
    let (preview, commit) =
        preview_and_commit(&vault, "@foo+bar\n- #ideas\n  - second");
    let preview = preview.unwrap_or_else(|error| panic!("preview: {error}"));
    let commit = commit.unwrap_or_else(|error| panic!("commit: {error}"));
    for json in [&preview, &commit] {
        assert_eq!(
            json["notes"][0]["drawer"],
            serde_json::json!({
                "title": "Ideas",
                "key": "IDEAS",
                "marker": "bold",
                "created": true,
            }),
            "{json}"
        );
    }
    let block = &commit["task_blocks"][0];
    let header = block["lines"]
        .as_array()
        .expect("lines array")
        .iter()
        .find(|row| row["text"] == "\t- **Ideas**")
        .expect("bold header line");
    assert_eq!(
        header["drawer"],
        serde_json::json!({
            "title": "Ideas",
            "key": "IDEAS",
            "marker": "bold",
            "empty": false,
        }),
        "{block}"
    );
}

fn vault_files(root: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read vault dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push((
                    path.strip_prefix(root)
                        .expect("relative")
                        .to_string_lossy()
                        .into_owned(),
                    fs::read(&path).expect("read file"),
                ));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn reserved_new_task_drafts_agree_across_parse_preview_and_commit() {
    for draft in [
        "Ship it\n- #tasks\n  - note",
        "Ship it\n- #schedule-log\n  - note",
        "Ship it\n- #\"Work Log\"\n  - note",
        "Ship it\n- #future-work\n  - fine\n- #tasks\n  - not fine",
        // Structural H2 names a task drawer could never read back as.
        "Ship it\n- #snoozed\n  - note",
        "Ship it\n- #pomodoros\n  - note",
        "Ship it\n- #\"Blocked\"\n  - note",
    ] {
        let temp = TempDir::new("bob-cli-drawer-reserved-new-task");
        let vault = temp.path().join("vault");
        fs::create_dir_all(&vault).expect("create vault");
        let before = vault_files(&vault);

        let parse = parse_json(draft);
        assert!(
            diagnostic_codes(&parse).contains(&"reserved_drawer".to_string()),
            "{draft:?}: {parse}"
        );
        let (preview, commit) = preview_and_commit(&vault, draft);
        let preview = preview.expect_err("preview refuses");
        let commit = commit.expect_err("commit refuses");
        assert_eq!(preview["code"], "reserved_drawer", "{draft:?}: {preview}");
        assert_eq!(commit["code"], "reserved_drawer", "{draft:?}: {commit}");
        assert_eq!(vault_files(&vault), before, "{draft:?} wrote files");
    }
}

#[test]
fn reserved_diagnostic_copy_matches_the_refusal() {
    let temp = TempDir::new("bob-cli-drawer-reserved-copy");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let draft = "Ship it\n- #tasks\n  - note";
    let parse = parse_json(draft);
    let diagnostic = parse["diagnostics"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|row| row["code"] == "reserved_drawer")
        })
        .expect("reserved diagnostic")
        .clone();
    let refusal = capture_error(&vault, draft);
    let error = refusal["error"].as_str().expect("refusal text");
    let message = diagnostic["message"].as_str().expect("diagnostic text");
    assert!(
        error.ends_with(message),
        "refusal {error:?} should carry the editor copy {message:?}"
    );
    // The range covers exactly the `#tasks` shortcut, byte for byte.
    let range = diagnostic["range"].as_array().expect("range");
    let (start, end) = (
        range[0].as_u64().expect("start") as usize,
        range[1].as_u64().expect("end") as usize,
    );
    assert_eq!(&draft[start..end], "#tasks");
}

#[test]
fn legal_drawer_controls_agree_across_parse_preview_and_commit() {
    for draft in [
        "Ship it\n- #future-work\n  - note",
        "Ship it\n- **Future Work**\n  - note",
        // A childless literal ALL-CAPS bullet stays a plain note, even for
        // a managed word.
        "Ship it\n- TASKS",
        "Ship it\n- NYC",
        // An escaped hash is prose.
        "Ship it\n- \\#tasks\n  - note",
    ] {
        let temp = TempDir::new("bob-cli-drawer-reserved-control");
        let vault = temp.path().join("vault");
        fs::create_dir_all(&vault).expect("create vault");
        let parse = parse_json(draft);
        assert!(
            !diagnostic_codes(&parse).contains(&"reserved_drawer".to_string()),
            "{draft:?}: {parse}"
        );
        let (preview, commit) = preview_and_commit(&vault, draft);
        preview.unwrap_or_else(|error| panic!("{draft:?} preview: {error}"));
        commit.unwrap_or_else(|error| panic!("{draft:?} commit: {error}"));
    }
}

#[test]
fn uppercase_container_drafts_remain_ordinary_notes() {
    let temp = TempDir::new("bob-cli-drawer-uppercase-note");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let (preview, commit) =
        preview_and_commit(&vault, "Ship it\n- FUTURE WORK\n  - note");
    preview.unwrap_or_else(|error| panic!("preview: {error}"));
    let commit = commit.unwrap_or_else(|error| panic!("commit: {error}"));
    let target = commit["target"].as_str().expect("commit target");
    let contents = fs::read_to_string(target).expect("target note");
    assert!(
        contents.contains("\t- FUTURE WORK\n\t\t- note"),
        "{contents}"
    );
    assert!(!contents.contains("**FUTURE WORK**"), "{contents}");
}

#[test]
fn new_project_note_structural_sections_stay_legal_everywhere() {
    for (draft, note) in [
        (
            "Parent @cash^p1@\n- **Tasks**\n  - merged\n- Real",
            "cash_p1.md",
        ),
        (
            "Parent @cash^p2@\n- #tasks\n  - merged\n- Real",
            "cash_p2.md",
        ),
    ] {
        let temp = TempDir::new("bob-cli-drawer-reserved-prj");
        let vault = temp.path().join("vault");
        write_file(&vault.join("cash.md"), "---\ntype: \"[[area]]\"\n---\n");
        let parse = parse_json(draft);
        assert_eq!(parse["mode"], "project_note", "{parse}");
        assert!(diagnostic_codes(&parse).is_empty(), "{draft:?}: {parse}");
        let (preview, commit) = preview_and_commit(&vault, draft);
        preview.unwrap_or_else(|error| panic!("{draft:?} preview: {error}"));
        commit.unwrap_or_else(|error| panic!("{draft:?} commit: {error}"));
        let contents = fs::read_to_string(vault.join(note)).expect("note");
        assert_eq!(contents.matches("## Tasks").count(), 1, "{contents}");
        assert!(contents.contains("- merged"), "{contents}");
    }
}

#[test]
fn uppercase_project_note_children_remain_tasks() {
    let temp = TempDir::new("bob-cli-project-note-legacy-caps-refuse");
    let vault = temp.path().join("vault");
    write_file(&vault.join("cash.md"), "---\ntype: [[area]]\n---\n");
    let (preview, commit) = preview_and_commit(
        &vault,
        "Parent @cash^p1@\n- FUTURE WORK\n  - nested detail",
    );
    preview.unwrap_or_else(|error| panic!("preview: {error}"));
    commit.unwrap_or_else(|error| panic!("commit: {error}"));
    let contents =
        fs::read_to_string(vault.join("cash_p1.md")).expect("project note");
    assert!(contents.contains("#task FUTURE WORK"), "{contents}");
    assert!(!contents.contains("## Future Work"), "{contents}");
}
