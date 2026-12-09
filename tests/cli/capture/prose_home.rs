//! Prose-note task-home refusal (`prose_holds_no_tasks`).

use crate::support::*;
use std::fs;

const NOW: &str = "2026-11-12T12:00:00";

const PROSE: &str = concat!(
    "---\n",
    "type: \"[[prose]]\"\n",
    "summary: A root prose note.\n",
    "---\n",
    "\n",
    "# Essay\n",
    "\n",
    "## Intro\n",
    "lede\n",
);

const ARTICLE: &str = concat!(
    "---\n",
    "type: \"[[article]]\"\n",
    "summary: Legacy article spelling.\n",
    "---\n",
    "\n",
    "# Essay\n",
    "\n",
    "## Intro\n",
    "lede\n",
);

fn prose_vault(temp: &TempDir, body: &str) -> std::path::PathBuf {
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("vault");
    write_file(&vault.join("area.md"), "# Areas\n");
    write_file(&vault.join("essay.md"), body);
    write_file(
        &vault.join("work.md"),
        "---\ntype: \"[[project]]\"\n---\n\n# Work\n",
    );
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

fn assert_prose_refusal(
    output: &std::process::Output,
    json: &serde_json::Value,
) {
    assert_eq!(output.status.code(), Some(2), "{}", format_output(output));
    assert_eq!(json["code"], "prose_holds_no_tasks");
    let error = json["error"].as_str().unwrap_or_default();
    assert!(error.contains("holds no tasks"), "{json}");
    assert!(error.contains("@essay#section"), "{json}");
}

#[test]
fn trailing_route_refuses_and_writes_nothing() {
    let temp = TempDir::new("bob-cli-capture-prose-home-trailing");
    let vault = prose_vault(&temp, PROSE);
    let before = fs::read_to_string(vault.join("essay.md")).expect("essay");
    let (output, json) = capture_json(&vault, &["test idea @essay"]);
    assert_prose_refusal(&output, &json);
    assert_eq!(
        fs::read_to_string(vault.join("essay.md")).expect("essay unchanged"),
        before
    );
}

#[test]
fn leading_route_refuses() {
    let temp = TempDir::new("bob-cli-capture-prose-home-leading");
    let vault = prose_vault(&temp, PROSE);
    let (output, json) = capture_json(&vault, &["@essay test idea"]);
    assert_prose_refusal(&output, &json);
}

#[test]
fn global_route_refuses() {
    let temp = TempDir::new("bob-cli-capture-prose-home-global");
    let vault = prose_vault(&temp, PROSE);
    let (output, json) = capture_json(&vault, &["@@essay\ntest idea"]);
    assert_prose_refusal(&output, &json);
}

#[test]
fn forced_route_refuses() {
    let temp = TempDir::new("bob-cli-capture-prose-home-forced");
    let vault = prose_vault(&temp, PROSE);
    let (output, json) =
        capture_json(&vault, &["--route", "essay", "test idea"]);
    assert_prose_refusal(&output, &json);
}

#[test]
fn dry_run_and_parse_report_the_same_code() {
    let temp = TempDir::new("bob-cli-capture-prose-home-dry-parse");
    let vault = prose_vault(&temp, PROSE);
    let (output, json) = capture_json(&vault, &["-d", "test idea @essay"]);
    assert_prose_refusal(&output, &json);

    let parse = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", NOW)
        .env("NO_COLOR", "1")
        .arg("--")
        .arg("test idea @essay")
        .output()
        .expect("capture-parse");
    let value: serde_json::Value = serde_json::from_str(stdout(&parse).trim())
        .unwrap_or_else(|error| {
            panic!("parse JSON: {error}\n{}", format_output(&parse))
        });
    let diagnostics = value["diagnostics"].as_array().unwrap();
    let refusal = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "prose_holds_no_tasks")
        .expect("prose preview diagnostic");
    assert!(
        refusal["message"]
            .as_str()
            .unwrap_or_default()
            .contains("holds no tasks"),
        "{refusal}"
    );
    assert_eq!(refusal["rewrite"]["replacement"], "@essay#", "{refusal}");
}

#[test]
fn legacy_article_type_is_still_refused() {
    let temp = TempDir::new("bob-cli-capture-prose-home-article");
    let vault = prose_vault(&temp, ARTICLE);
    let (output, json) = capture_json(&vault, &["test idea @essay"]);
    assert_prose_refusal(&output, &json);
}

#[test]
fn section_bullet_still_writes() {
    let temp = TempDir::new("bob-cli-capture-prose-home-section");
    let vault = prose_vault(&temp, PROSE);
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("jot")
        .arg("@essay#Intro")
        .env("BOB_NOW", "2026-06-15")
        .output()
        .expect("section bullet");
    assert_success(&output);
    let written = fs::read_to_string(vault.join("essay.md")).expect("essay");
    assert!(written.contains("- jot [created::2026-06-15]"), "{written}");
}

#[test]
fn project_route_still_captures_a_task() {
    let temp = TempDir::new("bob-cli-capture-prose-home-project");
    let vault = prose_vault(&temp, PROSE);
    let (output, json) = capture_json(&vault, &["Ship it @work"]);
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    assert_ne!(json["code"], "prose_holds_no_tasks");
    let written = fs::read_to_string(vault.join("work.md")).expect("work");
    assert!(written.contains("#task"), "{written}");
}
