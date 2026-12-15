//! `bob snapshots`: one read-only history per note.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Output;

const NOTE: &str = "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nOne two three.\n";
const NOW: &str = "2026-12-13 20:12:00";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
}

fn fixture() -> Fixture {
    let temp = TempDir::new("bob-cli-snapshots");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("post.md"), NOTE);
    Fixture { _temp: temp, vault }
}

fn bob(fixture: &Fixture, args: &[&str]) -> Output {
    bob_command()
        .args(args)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob")
}

fn report(output: &Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("parse JSON ({error}):\n{}", format_output(output))
    })
}

fn rows(value: &Value) -> Vec<(String, u64, String)> {
    value["versions"]
        .as_array()
        .expect("versions")
        .iter()
        .map(|row| {
            (
                row["id"].as_str().unwrap_or_default().to_string(),
                row["ordinal"].as_u64().expect("ordinal"),
                row["captured"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

#[test]
fn lists_what_prose_snapshots_lists_and_prints_only_kept_bytes() {
    let fixture = fixture();
    let empty = bob(&fixture, &["snapshots", "-f", "json"]);
    assert_success(&empty);
    let value = report(&empty);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["command"], "snapshots.list");
    assert_eq!(value["capabilities"], serde_json::json!(["snapshots_v1"]));
    assert_eq!(value["subjects"], serde_json::json!([]));

    let kept = bob(
        &fixture,
        &["prose", "snapshot", "post", "-m", "-w", "-f", "json"],
    );
    assert_success(&kept);
    write_file(
        &fixture.vault.join("post.md"),
        &format!("{NOTE}\nFour five.\n"),
    );

    let output = bob(&fixture, &["snapshots", "list", "post", "-f", "json"]);
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["note"], "post.md");
    assert_eq!(value["target"], "post");
    let subject = &value["subjects"][0];
    assert_eq!(subject["subject"], "post.md");
    assert_eq!(subject["kind"], "prose");
    assert_eq!(subject["versions"][0]["text"], "kept");
    assert_eq!(subject["versions"][0]["measure"]["unit"], "words");
    assert_eq!(subject["live"]["changed"], true);
    assert_eq!(subject["live"]["measure_delta"], 2);

    let prose = bob(&fixture, &["prose", "snapshots", "post", "-f", "json"]);
    assert_success(&prose);
    let prose = report(&prose);
    let prose_rows = rows(&prose["notes"][0]);
    assert_eq!(prose_rows.len(), 1, "{prose}");
    assert_eq!(rows(subject), prose_rows);

    let everything = bob(&fixture, &["snapshots", "-f", "json"]);
    assert_success(&everything);
    assert_eq!(rows(&report(&everything)["subjects"][0]), prose_rows);

    let human = bob(&fixture, &["snapshots", "list", "post"]);
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains("post.md"), "{text}");
    assert!(text.contains("v1"), "{text}");

    for version in ["v1", "latest", prose_rows[0].0.as_str()] {
        let shown = bob(&fixture, &["snapshots", "show", "post", version]);
        assert_success(&shown);
        assert_eq!(shown.stdout, NOTE.as_bytes(), "{version}");
    }
    let missing = bob(&fixture, &["snapshots", "show", "post", "v9"]);
    assert_eq!(
        missing.status.code(),
        Some(2),
        "{}",
        format_output(&missing)
    );
    assert!(missing.stdout.is_empty());
}

#[test]
fn refuses_a_reference_note_and_teaches_what_to_snapshot() {
    let fixture = fixture();
    write_file(
        &fixture.vault.join("ref/notes/printed.md"),
        "---\ntype: \"[[ref]]\"\nref_type: notes\n---\n# Printed\n",
    );
    let output = bob(
        &fixture,
        &["snapshots", "list", "ref/notes/printed.md", "-f", "json"],
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let value = report(&output);
    assert_eq!(value["error"]["code"], "not-eligible");
    assert_eq!(value["error"]["kind"], "reference");
    assert_eq!(
        value["error"]["message"],
        "ref/notes/printed.md is a reference note. Reference notes are already reading copies; snapshot the note it was printed from."
    );

    let human = bob(
        &fixture,
        &["snapshots", "show", "ref/notes/printed.md", "v1"],
    );
    assert_eq!(human.status.code(), Some(2));
    assert!(
        stderr(&human).contains("snapshot the note it was printed from"),
        "{}",
        format_output(&human)
    );
    assert!(
        !fixture.vault.join(".bob").exists(),
        "a refusal writes nothing"
    );
}

#[test]
fn check_reports_missing_git_rules_until_they_are_added() {
    let fixture = fixture();
    let clean = bob(&fixture, &["snapshots", "check", "-f", "json"]);
    assert_success(&clean);
    assert_eq!(report(&clean)["ok"], true);

    let kept = bob(&fixture, &["prose", "snapshot", "post", "-m", "-w"]);
    assert_success(&kept);
    let output = bob(&fixture, &["snapshots", "check", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let value = report(&output);
    assert_eq!(value["command"], "snapshots.check");
    assert_eq!(value["ok"], false);
    let codes = value["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|finding| finding["code"].as_str().expect("code"))
        .collect::<Vec<_>>();
    assert_eq!(codes, ["missing-git-rule", "missing-git-rule"], "{value}");

    write_file(
        &fixture.vault.join(".gitignore"),
        "!/.bob/prose-snapshots/**/*.json\n",
    );
    write_file(
        &fixture.vault.join(".gitattributes"),
        ".bob/prose-snapshots/**/original.md -text\n",
    );
    let output = bob(&fixture, &["snapshots", "check"]);
    assert_success(&output);
}
