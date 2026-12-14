//! `bob prose diff`: section-grouped word-level comparison.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const FRONT: &str = "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n";
const NOW: &str = "2026-12-13 20:12:00";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
}

fn fixture(body: &str) -> Fixture {
    let temp = TempDir::new("bob-cli-prose-diff");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("post.md"), &format!("{FRONT}{body}"));
    Fixture { _temp: temp, vault }
}

fn prose(fixture: &Fixture, args: &[&str]) -> Command {
    let mut command = bob_command();
    command
        .arg("prose")
        .args(args)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", NOW)
        .env("NO_COLOR", "1");
    command
}

fn run(command: &mut Command) -> Output {
    command.output().expect("run bob prose")
}

fn report(output: &Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("parse JSON ({error}):\n{}", format_output(output))
    })
}

fn keep(fixture: &Fixture) {
    let output = run(&mut prose(fixture, &["snapshot", "post", "-m", "-w"]));
    assert_success(&output);
}

fn diff_json(fixture: &Fixture, extra: &[&str]) -> Value {
    let mut args = vec!["diff", "post", "-f", "json"];
    args.extend_from_slice(extra);
    let output = run(&mut prose(fixture, &args));
    assert_success(&output);
    report(&output)
}

fn states(value: &Value) -> Vec<(String, String)> {
    value["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .map(|section| {
            (
                section["state"].as_str().expect("state").to_string(),
                section["title"].as_str().expect("title").to_string(),
            )
        })
        .collect()
}

fn set_body(fixture: &Fixture, body: &str) {
    write_file(&fixture.vault.join("post.md"), &format!("{FRONT}{body}"));
}

#[test]
fn default_compares_latest_kept_to_the_live_note() {
    let fixture = fixture("# Body\n\nHello world.\n");
    keep(&fixture);
    set_body(&fixture, "# Body\n\nHello world and more.\n");

    let value = diff_json(&fixture, &[]);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["command"], "prose.diff");
    assert_eq!(value["capabilities"], serde_json::json!(["prose_diff_v1"]));
    assert_eq!(value["note"], "post.md");
    assert_eq!(value["from"]["kind"], "version");
    assert_eq!(value["from"]["ordinal"], 1);
    assert_eq!(value["to"]["kind"], "live");
    let changed = states(&value)
        .into_iter()
        .find(|(state, _)| state == "changed")
        .expect("live text changed");
    assert!(changed.1.contains("Body"), "{changed:?}");
}

#[test]
fn renumbering_is_not_a_change() {
    let fixture = fixture("# Alpha\n\nSame words.\n\n# Beta\n\nStill here.\n");
    keep(&fixture);
    set_body(
        &fixture,
        "# 1. Alpha\n\nSame words.\n\n# 2. Beta\n\nStill here.\n",
    );
    let value = diff_json(&fixture, &[]);
    assert!(
        states(&value).iter().all(|(state, _)| state == "unchanged"),
        "{value}"
    );
}

#[test]
fn renamed_moved_split_and_deleted_sections() {
    let fixture = fixture(
        "# Memory\n\nSASE agents share a glossary they can query.\n\n\
         # Alpha\n\nFirst body stays.\n\n\
         # Beta\n\nSecond body stays.\n\n\
         # Whole\n\nAlpha paragraph lives here.\n\nBeta paragraph lives here too.\n\n\
         # Drop\n\nGoes away forever.\n",
    );
    keep(&fixture);
    set_body(
        &fixture,
        "# Glossary\n\nSASE agents share a glossary they can query.\n\n\
         # Beta\n\nSecond body stays.\n\n\
         # Alpha\n\nFirst body stays.\n\n\
         # SplitA\n\nAlpha paragraph lives here.\n\n\
         # SplitB\n\nBeta paragraph lives here too.\n",
    );
    let value = diff_json(&fixture, &[]);
    let found = states(&value);
    assert!(
        found.iter().any(|(state, title)| {
            state == "renamed" && title.contains("Glossary")
        }),
        "{found:?}"
    );
    assert!(found.iter().any(|(state, _)| state == "moved"), "{found:?}");
    assert!(found.iter().any(|(state, _)| state == "split"), "{found:?}");
    assert!(
        found
            .iter()
            .any(|(state, title)| state == "deleted" && title.contains("Drop")),
        "{found:?}"
    );
}

#[test]
fn code_block_and_footnote_edits_count() {
    let fixture = fixture(
        "# Body\n\nHello.\n\n```\nold\n```\n\nSee [^1].\n\n[^1]: first\n",
    );
    keep(&fixture);
    set_body(
        &fixture,
        "# Body\n\nHello.\n\n```\nnew\n```\n\nSee [^1].\n\n[^1]: second\n",
    );
    let value = diff_json(&fixture, &[]);
    let section = value["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["state"] == "changed")
        .expect("code and footnote edits change the section");
    let joined = section["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| {
            format!(
                "{}:{}",
                run["tag"].as_str().unwrap(),
                run["text"].as_str().unwrap()
            )
        })
        .collect::<Vec<_>>()
        .join("|");
    assert!(joined.contains("old"), "{joined}");
    assert!(joined.contains("new"), "{joined}");
    assert!(joined.contains("first"), "{joined}");
    assert!(joined.contains("second"), "{joined}");
}

#[test]
fn emoji_and_combining_characters_round_trip() {
    let fixture = fixture("# Café\n\nA 🧠 note about café.\n");
    keep(&fixture);
    set_body(&fixture, "# Café\n\nA 🧠 note about café and more.\n");
    let value = diff_json(&fixture, &[]);
    let section = value["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["state"] == "changed")
        .expect("added word is a change");
    assert!(section["words"]["inserted"].as_u64().unwrap() >= 1);
    let equal = section["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|run| run["tag"] == "equal")
        .map(|run| run["text"].as_str().unwrap())
        .collect::<String>();
    assert!(equal.contains('🧠') || equal.contains("café"), "{equal}");
}

#[test]
fn stdin_is_the_to_side() {
    let fixture = fixture("# Body\n\nHello world.\n");
    keep(&fixture);
    let to = format!("{FRONT}# Body\n\nHello world from stdin.\n");
    let output = run_with_stdin(
        &mut prose(&fixture, &["diff", "post", "-s", "-f", "json"]),
        &to,
    );
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["to"]["kind"], "stdin");
    assert!(
        states(&value).iter().any(|(state, _)| state == "changed"),
        "{value}"
    );
}

#[test]
fn human_marks_inserts_and_folds_unchanged() {
    let fixture =
        fixture("# Keep\n\nStays the same.\n\n# Change\n\nOld words here.\n");
    keep(&fixture);
    set_body(
        &fixture,
        "# Keep\n\nStays the same.\n\n# Change\n\nNew words here.\n",
    );
    let output = run(&mut prose(&fixture, &["diff", "post"]));
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("~~"), "{text}");
    assert!(text.contains("**"), "{text}");
    assert!(text.contains("Unchanged:"), "{text}");
    assert!(text.contains("Keep"), "{text}");
}

#[test]
fn missing_version_exits_two() {
    let fixture = fixture("# Body\n\nHello world.\n");
    keep(&fixture);
    let output =
        run(&mut prose(&fixture, &["diff", "post", "v9", "-f", "json"]));
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let value = report(&output);
    assert_eq!(value["error"]["code"], "version-not-found");
    assert_eq!(value["capabilities"], serde_json::json!(["prose_diff_v1"]));
}
