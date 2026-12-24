//! Record-write CLI tests (phase `record-writes`).
//!
//! Claimed record notes plan and install through the capture
//! transaction: dry-run and commit share Markdown, collisions refuse
//! without suffixes, and later-item failures write nothing.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Output;

const NOW: &str = "2026-10-07 13:40:00";

const RECORDS_CONFIG: &str = r#"records:
  restaurant:
    dir: eat
    label: Restaurant
    emoji: "🍽️"
    dated_notes: true
    fields:
      status:
        required: true
        values:
          to_try: "To try"
          liked: "Liked"
      category:
        required: true
      location: {}
      visited:
        values: date
      tags:
        list: true
      website:
        values: url
      rating:
        values: number
  podcast:
    dir: podcasts
    label: Podcast
    emoji: "🎙️"
    fields:
      status:
        required: true
        values:
          to_try: "To try"
          subscribed: "Subscribed"
      category:
        required: true
      url:
        values: url
"#;

const COMPLETE_RAMEN: &str = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark\n- visited:: today\n- Spicy tuna was great.";

const NINJA: &str = "---\ntitle: Ninja Sushi\ntype: \"[[restaurant]]\"\ncreated: 2025-01-01 12:00\nstatus: to_try\ncategory: Sushi\nlocation: Clark\n---\n## Notes\n- 2025-01-02: First visit.\n";

fn write_ninja(vault: &Path) -> std::path::PathBuf {
    fs::create_dir_all(vault.join("eat")).expect("create eat folder");
    let path = vault.join("eat/ninja_sushi.md");
    write_file(&path, NINJA);
    path
}

fn capture(
    vault: &Path,
    config: &Path,
    args: &[&str],
) -> std::process::Command {
    let mut command = bob_command();
    command.env("BOB_NOW", NOW);
    command.env("BOB_CONFIG_FILE", config);
    command.env("NO_COLOR", "1");
    command.arg("capture").arg("-b").arg(vault);
    for arg in args {
        command.arg(arg);
    }
    command
}

fn write_records_config(temp: &TempDir) -> std::path::PathBuf {
    let config = temp.path().join("config.yml");
    write_file(&config, RECORDS_CONFIG);
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create album vault");
    let album = vault.join("eat.md");
    if !album.exists() {
        write_file(
            &vault.join("body.md"),
            "---\ntype: [[area]]\n---\n\n# Body\n",
        );
        write_file(
            &album,
            concat!(
                "---\n",
                "type: [[album]]\n",
                "parent: \"[[body]]\"\n",
                "summary: Places to eat.\n",
                "emoji: \"🍽️\"\n",
                "record:\n",
                "  noun: restaurant\n",
                "  label: Restaurant\n",
                "  dated_notes: true\n",
                "  fields:\n",
                "    status:\n",
                "      required: true\n",
                "      values: {to_try: To try, liked: Liked}\n",
                "    category: {required: true}\n",
                "    location: {}\n",
                "    visited: {values: date}\n",
                "    tags: {list: true}\n",
                "    website: {values: url}\n",
                "    rating: {values: number}\n",
                "---\n\n",
                "# Restaurants\n"
            ),
        );
    }
    config
}

fn json_output(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("parse JSON ({error}):\n{}", format_output(output))
    })
}

fn complete_fixture() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new("bob-cli-capture-record-write");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let config = write_records_config(&temp);
    (temp, vault, config)
}

fn daily_note(vault: &Path) -> std::path::PathBuf {
    vault.join("2026-10-07.md")
}

fn capture_parse(vault: &Path, config: &Path, draft: &str) -> Output {
    bob_command()
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", config)
        .env("BOB_DIR", vault)
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .output()
        .expect("run capture-parse")
}

fn apply_rewrite(input: &str, diagnostic: &Value) -> String {
    let rewrite = &diagnostic["rewrite"];
    let start = rewrite["start"].as_u64().expect("rewrite start") as usize;
    let end = rewrite["end"].as_u64().expect("rewrite end") as usize;
    let replacement = rewrite["replacement"]
        .as_str()
        .expect("rewrite replacement");
    format!("{}{}{}", &input[..start], replacement, &input[end..])
}

#[test]
fn capture_record_dry_run_and_commit_share_markdown() {
    let (_temp, vault, config) = complete_fixture();
    let dry = capture(
        &vault,
        &config,
        &["--dry-run", "-f", "json", COMPLETE_RAMEN],
    )
    .output()
    .expect("dry-run record capture");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    assert_eq!(dry_json["ok"], true);
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["kind"], "record_note");
    assert_eq!(dry_json["placement"], "created");
    assert_eq!(dry_json["relative_target"], "eat/ramen_nagi.md");
    let files = dry_json["note_files"].as_array().expect("note_files");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["path"], "eat/ramen_nagi.md");
    assert_eq!(files[0]["action"], "create");
    assert_eq!(files[0]["record_type"], "restaurant");
    let markdown = files[0]["markdown"].as_str().expect("markdown");
    assert!(markdown.contains("title: \"Ramen Nagi\""));
    assert!(markdown.contains("status: liked"));
    assert!(markdown.contains("category: \"Ramen\""));
    assert!(markdown.contains("location: \"Clark\""));
    assert!(markdown.contains("visited: 2026-10-07"));
    assert!(markdown.contains("- *2026-10-07 13:40* — Spicy tuna was great."));
    assert!(markdown.contains("[[eat|↑ Restaurants]]"), "{markdown}");
    assert_eq!(files[0]["lines"][0]["text"], "[[eat|↑ Restaurants]]");
    assert!(dry_json
        .get("walk_files")
        .is_none_or(|files| files.as_array().unwrap().is_empty()));
    assert!(!vault.join("eat").exists(), "dry-run creates no folder");
    assert!(!vault.join("mac_inbox.md").exists(), "no inbox task");
    assert!(!daily_note(&vault).exists(), "no daily note");

    let committed = capture(&vault, &config, &["-f", "json", COMPLETE_RAMEN])
        .output()
        .expect("commit record capture");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(committed_json["ok"], true);
    assert_eq!(committed_json["dry_run"], false);
    assert_eq!(
        committed_json["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );
    let written = fs::read_to_string(vault.join("eat/ramen_nagi.md"))
        .expect("read committed record");
    assert_eq!(
        written,
        dry_json["note_files"][0]["markdown"].as_str().unwrap()
    );
    assert!(!vault.join("mac_inbox.md").exists(), "no inbox task");
    assert!(!daily_note(&vault).exists(), "no daily note");
}

#[test]
fn plain_notes_after_bold_record_sections_are_stamped_under_notes() {
    let (_temp, vault, config) = complete_fixture();
    let create = concat!(
        "Source Ramen @eat/\n",
        "- status:: to_try\n",
        "- category:: Ramen\n",
        "- **Source**\n",
        "  - menu\n",
        "- Plain visit note"
    );
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", create])
        .output()
        .expect("dry-run create with section and plain note");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let dry_markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("planned markdown");
    assert!(
        dry_markdown
            .contains("## Notes\n\n- *2026-10-07 13:40* — Plain visit note"),
        "plain note follows the bold group into stamped Notes: {dry_markdown}"
    );
    assert!(
        dry_markdown.contains("## Source\n\n- menu"),
        "nested section note remains under its H2: {dry_markdown}"
    );
    let committed = capture(&vault, &config, &["-f", "json", create])
        .output()
        .expect("commit create with section and plain note");
    assert_success(&committed);
    assert_eq!(
        json_output(&committed)["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );

    write_ninja(&vault);
    let update =
        "@eat/ninja_sushi\n- **Source**\n  - menu\n- Plain update note";
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", update])
        .output()
        .expect("dry-run update with section and plain note");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let dry_markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("updated markdown");
    assert!(
        dry_markdown.contains("- *2026-10-07 13:40* — Plain update note"),
        "plain update note is stamped: {dry_markdown}"
    );
    assert!(
        dry_markdown.contains("## Source\n\n- menu"),
        "section update lands under its H2: {dry_markdown}"
    );
    let committed = capture(&vault, &config, &["-f", "json", update])
        .output()
        .expect("commit update with section and plain note");
    assert_success(&committed);
    assert_eq!(
        json_output(&committed)["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );
}

#[test]
fn record_section_bullets_route_create_and_update_sections() {
    let (_temp, vault, config) = complete_fixture();
    let create = concat!(
        "Source Ramen @eat/\n",
        "- status:: to_try\n",
        "- category:: Ramen\n",
        "- #Evidence\n",
        "  - Cited the original menu"
    );
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", create])
        .output()
        .expect("dry-run create with a record section selector");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let dry_markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("planned markdown");
    assert!(
        dry_markdown.contains("## Evidence\n\n- Cited the original menu"),
        "the section selector creates a dated H2 group: {dry_markdown}"
    );
    let committed = capture(&vault, &config, &["-f", "json", create])
        .output()
        .expect("commit create with a record section selector");
    assert_success(&committed);
    assert_eq!(
        json_output(&committed)["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );

    let existing = write_ninja(&vault);
    let original = fs::read_to_string(&existing).expect("read existing record");
    let original = original.replace(
        "## Notes\n- 2025-01-02: First visit.\n",
        "## Evidence\n- Existing evidence.\n\n## Notes\n- 2025-01-02: First visit.\n",
    );
    fs::write(&existing, original).expect("add an existing evidence section");
    let update = "@eat/ninja_sushi\n- #evidence\n  - Followed the paper trail";
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", update])
        .output()
        .expect("dry-run update into an existing record section");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let dry_markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("updated markdown");
    assert!(
        dry_markdown.contains(
            "## Evidence\n- Existing evidence.\n- Followed the paper trail"
        ),
        "the selector reuses the matching H2: {dry_markdown}"
    );
    assert_eq!(dry_markdown.matches("## Evidence").count(), 1);
    let committed = capture(&vault, &config, &["-f", "json", update])
        .output()
        .expect("commit update into an existing record section");
    assert_success(&committed);
    assert_eq!(
        json_output(&committed)["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );
}

#[test]
fn capture_parse_reports_record_section_spans_and_needs() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let complete = "@eat/ninja_sushi\n- #Evidence\n  - cite";
    let output = capture_parse(&vault, &config, complete);
    assert_success(&output);
    let json = json_output(&output);
    let section = json["spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|span| span["kind"] == "record_section")
        .expect("record section selector span");
    let start = section["start"].as_u64().unwrap() as usize;
    let end = section["end"].as_u64().unwrap() as usize;
    assert_eq!(&complete[start..end], "#Evidence");

    let incomplete = "@eat/ninja_sushi\n- #\n  - cite";
    let output = capture_parse(&vault, &config, incomplete);
    assert_success(&output);
    let json = json_output(&output);
    assert!(
        json["needs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|need| need == "record_section"),
        "missing selector is an explicit need: {json}"
    );
}

#[test]
fn record_section_selectors_refuse_near_and_ambiguous_h2s() {
    let (_temp, vault, config) = complete_fixture();
    let path = write_ninja(&vault);
    let original = fs::read_to_string(&path).expect("read existing record");
    fs::write(
        &path,
        original.replace(
            "## Notes\n- 2025-01-02: First visit.\n",
            "## Evidence\n- Existing evidence.\n\n## Notes\n- 2025-01-02: First visit.\n",
        ),
    )
    .expect("add the target section");

    let near = capture(
        &vault,
        &config,
        &[
            "--dry-run",
            "-f",
            "json",
            "@eat/ninja_sushi\n- #Evidenc\n  - cite",
        ],
    )
    .output()
    .expect("near section selector");
    assert_ne!(
        near.status.code(),
        Some(0),
        "near selector was accepted: {}",
        stdout(&near)
    );
    assert_eq!(json_output(&near)["code"], "record_section_near_miss");

    let original = fs::read_to_string(&path).expect("read existing record");
    fs::write(
        &path,
        original.replace(
            "## Notes\n- 2025-01-02: First visit.\n",
            "## evidence\n- Duplicate heading.\n\n## Notes\n- 2025-01-02: First visit.\n",
        ),
    )
    .expect("add a duplicate normalized H2");
    let ambiguous = capture(
        &vault,
        &config,
        &[
            "--dry-run",
            "-f",
            "json",
            "@eat/ninja_sushi\n- #Evidence\n  - cite",
        ],
    )
    .output()
    .expect("ambiguous section selector");
    assert_ne!(ambiguous.status.code(), Some(0));
    assert_eq!(json_output(&ambiguous)["code"], "record_section_ambiguous");
}

#[test]
fn capture_create_stages_the_existing_neighbour_with_the_new_record() {
    let (_temp, vault, config) = complete_fixture();
    let neighbor = write_ninja(&vault);
    let before = fs::read_to_string(&neighbor).expect("read neighbour");
    let draft = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark";

    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("dry-run create with neighbour");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    assert!(dry_json["note_files"][0]["markdown"]
        .as_str()
        .unwrap()
        .contains("[[eat/ninja_sushi|‹ Ninja Sushi]]"));
    let walk_files = dry_json["walk_files"].as_array().unwrap();
    assert_eq!(walk_files.len(), 1, "{dry_json}");
    assert_eq!(walk_files[0]["path"], "eat/ninja_sushi.md");
    assert_eq!(walk_files[0]["before"], before);
    assert!(walk_files[0]["after"]
        .as_str()
        .unwrap()
        .contains("[[eat/ramen_nagi|‹ Ramen Nagi]]"));
    assert_eq!(fs::read_to_string(&neighbor).unwrap(), before);

    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("commit create with neighbour");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(
        committed_json["walk_files"], dry_json["walk_files"],
        "dry-run and commit share neighbour bytes"
    );
    assert_eq!(
        fs::read_to_string(&neighbor).unwrap(),
        dry_json["walk_files"][0]["after"].as_str().unwrap()
    );
}

#[test]
fn bulk_capture_plans_the_final_ring_once_for_adjacent_creates() {
    let (_temp, vault, config) = complete_fixture();
    let draft = concat!(
        "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark",
        "\n\n",
        "Pho House @eat/\n- status:: liked\n- category:: Pho\n- location:: Clark",
    );
    let output = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("bulk record dry-run");
    assert_success(&output);
    let payload = json_output(&output);
    let files = payload["note_files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{payload}");
    assert!(files[0]["markdown"].as_str().unwrap().contains(
        "[[eat/pho_house|‹ Pho House]] · [[eat|↑ Restaurants]] · [[eat/pho_house|Pho House ›]]"
    ));
    assert!(files[1]["markdown"].as_str().unwrap().contains(
        "[[eat/ramen_nagi|‹ Ramen Nagi]] · [[eat|↑ Restaurants]] · [[eat/ramen_nagi|Ramen Nagi ›]]"
    ));
    assert!(payload
        .get("walk_files")
        .is_none_or(|files| files.as_array().unwrap().is_empty()));
    assert!(!vault.join("eat/ramen_nagi.md").exists());
    assert!(!vault.join("eat/pho_house.md").exists());
}

#[test]
fn capture_warns_and_preserves_a_damaged_neighbour() {
    let (_temp, vault, config) = complete_fixture();
    let neighbor = write_ninja(&vault);
    let damaged = NINJA
        .replace("## Notes", "[[eat|↑ Old Restaurants]] extra\n\n## Notes");
    write_file(&neighbor, &damaged);
    let draft = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("create beside damaged neighbour");
    assert_success(&output);
    let payload = json_output(&output);
    assert!(
        payload["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| {
                warning["code"] == "record_walk_damaged"
                    && warning["message"]
                        .as_str()
                        .unwrap()
                        .contains("eat/ninja_sushi.md")
            }),
        "{payload}"
    );
    assert_eq!(fs::read_to_string(&neighbor).unwrap(), damaged);
    assert!(payload
        .get("walk_files")
        .is_none_or(|files| files.as_array().unwrap().is_empty()));
}

#[test]
fn note_files_preserve_typed_values_and_match_parse_and_commit() {
    let (_temp, vault, config) = complete_fixture();
    let draft = "Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location::\n- visited:: today\n- tags:: spicy\n- tags:: lunch\n- rating:: 4.5";
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("typed dry-run");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let properties = dry_json["note_files"][0]["properties"]
        .as_array()
        .expect("properties");
    let property = |key: &str| {
        properties
            .iter()
            .find(|property| property["key"] == key)
            .unwrap_or_else(|| panic!("missing property {key}: {properties:?}"))
    };
    assert_eq!(property("status")["value"], "liked");
    assert_eq!(property("status")["display"], "Liked");
    assert_eq!(
        property("tags")["value"],
        serde_json::json!(["spicy", "lunch"])
    );
    assert_eq!(property("tags")["display"], "spicy, lunch");
    assert_eq!(property("rating")["value"], 4.5);
    assert_eq!(property("rating")["display"], "4.5");
    assert_eq!(property("visited")["value"], "2026-10-07");
    assert!(property("location").get("value").is_none());
    assert!(property("location").get("display").is_none());

    let parsed = capture_parse(&vault, &config, draft);
    assert_success(&parsed);
    let parsed_json = json_output(&parsed);
    let parsed_fields = parsed_json["record"]["fields"].as_array().unwrap();
    let parsed_status = parsed_fields
        .iter()
        .find(|field| field["key"] == "status")
        .unwrap();
    let parsed_tags = parsed_fields
        .iter()
        .find(|field| field["key"] == "tags")
        .unwrap();
    let parsed_rating = parsed_fields
        .iter()
        .find(|field| field["key"] == "rating")
        .unwrap();
    assert_eq!(parsed_status["value"], "liked");
    assert_eq!(parsed_tags["value"], serde_json::json!(["spicy", "lunch"]));
    assert_eq!(parsed_rating["value"], 4.5);

    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("typed commit");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(
        committed_json["note_files"][0]["properties"],
        dry_json["note_files"][0]["properties"]
    );
    assert_eq!(
        committed_json["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );
}

#[test]
fn capture_record_human_dry_run_prints_markdown() {
    let (_temp, vault, config) = complete_fixture();
    let output = capture(&vault, &config, &["--dry-run", COMPLETE_RAMEN])
        .output()
        .expect("human dry-run");
    assert_success(&output);
    let text = stdout(&output);
    assert!(
        text.contains("would create") && text.contains("new restaurant"),
        "human dry-run header: {text}"
    );
    assert!(
        text.contains("title: \"Ramen Nagi\""),
        "prints markdown: {text}"
    );
    assert!(!vault.join("eat").exists(), "dry-run creates no folder");
}

#[test]
fn capture_record_human_success_names_type_and_fields() {
    let (_temp, vault, config) = complete_fixture();
    let output = capture(&vault, &config, &[COMPLETE_RAMEN])
        .output()
        .expect("human success");
    assert_success(&output);
    let text = stdout(&output);
    assert!(
        text.contains("new restaurant")
            && text.contains("Restaurants")
            && text.contains("body"),
        "human success header: {text}"
    );
    assert!(text.contains("Liked") || text.contains("liked"), "{text}");
    assert!(text.contains("1 note"), "{text}");
}

#[test]
fn capture_mixed_task_and_record_succeeds() {
    let (_temp, vault, config) = complete_fixture();
    let draft = format!("Buy milk\n\n{COMPLETE_RAMEN}");
    let output = capture(&vault, &config, &["-f", "json", &draft])
        .output()
        .expect("mixed capture");
    assert_success(&output);
    let json = json_output(&output);
    let captures = json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2);
    assert_eq!(captures[0]["kind"], "task");
    assert_eq!(captures[1]["kind"], "record_note");
    assert_eq!(json["note_files"].as_array().unwrap().len(), 1);
    assert!(vault.join("mac_inbox.md").exists(), "task inbox");
    assert!(vault.join("eat/ramen_nagi.md").exists(), "record note");
}

#[test]
fn capture_record_note_summary_shape_matches_dry_run_and_commit() {
    let (_temp, vault, config) = complete_fixture();
    let dry = capture(
        &vault,
        &config,
        &["--dry-run", "-f", "json", COMPLETE_RAMEN],
    )
    .output()
    .expect("dry-run record capture");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let summary = &dry_json["record_note"];
    assert_eq!(summary["action"], "create");
    assert_eq!(summary["label"], "Restaurant");
    assert_eq!(summary["emoji"], "🍽️");
    assert_eq!(summary["path"], "eat/ramen_nagi.md");
    assert_eq!(summary["notes"], 1);
    assert!(
        summary["properties"].as_array().is_some(),
        "summary properties: {summary}"
    );
    assert!(
        summary.get("markdown").is_none(),
        "summary must not duplicate markdown: {summary}"
    );
    assert!(
        summary.get("note_file").is_none(),
        "summary must not duplicate note_file: {summary}"
    );
    assert_eq!(
        summary["properties"], dry_json["note_files"][0]["properties"],
        "summary properties match note_files"
    );

    let committed = capture(&vault, &config, &["-f", "json", COMPLETE_RAMEN])
        .output()
        .expect("commit record capture");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(
        committed_json["record_note"], dry_json["record_note"],
        "dry-run and commit summaries agree"
    );

    let task = capture(&vault, &config, &["-f", "json", "Buy milk"])
        .output()
        .expect("ordinary task capture");
    assert_success(&task);
    assert!(
        json_output(&task).get("record_note").is_none(),
        "ordinary items omit record_note"
    );

    let (_temp, mixed_vault, mixed_config) = complete_fixture();
    let mixed = format!("Buy milk\n\n{COMPLETE_RAMEN}");
    let mixed_output =
        capture(&mixed_vault, &mixed_config, &["-f", "json", &mixed])
            .output()
            .expect("mixed capture");
    assert_success(&mixed_output);
    let mixed_json = json_output(&mixed_output);
    let captures = mixed_json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2);
    assert!(
        captures[0].get("record_note").is_none(),
        "mixed task item omits record_note"
    );
    assert_eq!(captures[1]["record_note"]["path"], "eat/ramen_nagi.md");
    assert!(
        mixed_json.get("record_note").is_none(),
        "top-level mirror follows the first (task) item: {mixed_json}"
    );
}

#[test]
fn capture_later_item_failure_writes_nothing() {
    let (_temp, vault, config) = complete_fixture();
    let draft = "Buy milk\n\nRamen Nagi @eat/\n- status:: liked";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("later-item failure");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = json_output(&output);
    assert_eq!(json["ok"], false);
    assert!(
        json["error"]
            .as_str()
            .unwrap_or_default()
            .contains("required field"),
        "incomplete message: {json}"
    );
    assert!(
        json["draft"]
            .as_str()
            .unwrap_or_default()
            .contains("category::"),
        "ready-to-copy draft: {json}"
    );
    assert!(!vault.join("mac_inbox.md").exists(), "no inbox write");
    assert!(!vault.join("eat").exists(), "no record folder");
}

#[test]
fn capture_same_draft_collision_writes_nothing() {
    let (_temp, vault, config) = complete_fixture();
    let draft = format!("{COMPLETE_RAMEN}\n\n{COMPLETE_RAMEN}");
    let output = capture(&vault, &config, &["-f", "json", &draft])
        .output()
        .expect("same-draft collision");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = json_output(&output);
    assert_eq!(json["code"], "record_exists");
    assert!(
        json["error"]
            .as_str()
            .unwrap_or_default()
            .contains("record already exists"),
        "{json}"
    );
    assert!(
        json["error"]
            .as_str()
            .unwrap_or_default()
            .contains("@eat/ramen_nagi"),
        "names reserved update: {json}"
    );
    assert!(
        json["error"]
            .as_str()
            .unwrap_or_default()
            .contains("add to it with"),
        "offers working update spelling: {json}"
    );
    assert!(!vault.join("eat").exists(), "no writes");
}

#[test]
fn capture_on_disk_and_case_insensitive_collisions() {
    let (_temp, vault, config) = complete_fixture();
    fs::create_dir_all(vault.join("eat")).expect("create eat");
    write_file(&vault.join("eat/ramen_nagi.md"), "# existing\n");
    let output = capture(&vault, &config, &["-f", "json", COMPLETE_RAMEN])
        .output()
        .expect("on-disk collision");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = json_output(&output);
    assert_eq!(json["code"], "record_exists");
    assert_eq!(
        fs::read_to_string(vault.join("eat/ramen_nagi.md")).unwrap(),
        "# existing\n",
        "existing bytes preserved"
    );

    let temp = TempDir::new("bob-cli-capture-record-case");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("eat")).expect("create eat");
    let config = write_records_config(&temp);
    write_file(&vault.join("eat/RAMEN_NAGI.md"), "# Case\n");
    let output = capture(&vault, &config, &["-f", "json", COMPLETE_RAMEN])
        .output()
        .expect("case collision");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = json_output(&output);
    assert_eq!(json["code"], "record_exists");
    assert_eq!(
        fs::read_to_string(vault.join("eat/RAMEN_NAGI.md")).unwrap(),
        "# Case\n"
    );
}

#[test]
fn record_exists_fix_updates_the_existing_record_without_appending_title() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let draft = "Ninja Sushi @eat/\n- Visited again with Kelly.";
    let parsed = json_output(&capture_parse(&vault, &config, draft));
    let diagnostic = parsed["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["code"] == "record_exists")
        .expect("duplicate diagnostic");
    assert_eq!(diagnostic["rewrite"]["label"], "Add to it");
    let rewritten = apply_rewrite(draft, diagnostic);
    assert_eq!(rewritten, "@eat/ninja_sushi\n- Visited again with Kelly.");
    let update = json_output(&capture_parse(&vault, &config, &rewritten));
    assert_eq!(update["record"]["action"], "update");
    assert_eq!(update["record"]["stem"], "ninja_sushi");

    let preview =
        capture(&vault, &config, &["--dry-run", "-f", "json", &rewritten])
            .output()
            .expect("dry-run Add to it rewrite");
    assert_success(&preview);
    let preview = json_output(&preview);
    let file = preview["note_files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "eat/ninja_sushi.md")
        .expect("updated note file");
    assert_eq!(file["action"], "update");
    assert!(file["body"].as_str().unwrap().contains("Visited again"));
    assert!(
        !file["body"]
            .as_str()
            .unwrap()
            .contains("2026-10-07: Ninja Sushi"),
        "the removed duplicate title is not appended as a note"
    );
}

#[test]
fn long_titles_file_under_a_capped_stem_and_collide_safely() {
    let (_temp, vault, config) = complete_fixture();
    let title = "honest words ".repeat(35);
    let title = title.trim();
    let capped = format!("{}honest_words", "honest_words_".repeat(5));
    let fields = "- status:: liked\n- category:: Ramen\n- location:: Clark";
    let draft = format!("{title} @eat/\n{fields}");

    let parsed = json_output(&capture_parse(&vault, &config, &draft));
    assert_eq!(parsed["record"]["stem"], capped);
    let output = capture(&vault, &config, &["-f", "json", &draft])
        .output()
        .expect("capture a long title");
    assert_success(&output);
    assert_eq!(
        json_output(&output)["relative_target"],
        format!("eat/{capped}.md")
    );
    let markdown = fs::read_to_string(vault.join(format!("eat/{capped}.md")))
        .expect("read capped record");
    assert!(markdown.contains(title), "full title kept: {markdown}");

    // Same title: "Add to it" loses nothing. Different title: it would.
    for (draft, offers_rewrite) in [
        (draft.clone(), true),
        (format!("{title} again @eat/\n{fields}"), false),
    ] {
        let parsed = json_output(&capture_parse(&vault, &config, &draft));
        let diagnostic = parsed["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["code"] == "record_exists")
            .expect("collision diagnostic");
        assert_eq!(
            diagnostic.get("rewrite").is_some(),
            offers_rewrite,
            "{diagnostic}"
        );
        let refused = capture(&vault, &config, &["-f", "json", &draft])
            .output()
            .expect("shortened collision");
        assert_eq!(refused.status.code(), Some(2));
        let refused = json_output(&refused);
        assert_eq!(refused["code"], "record_exists");
        assert!(
            refused["error"].as_str().unwrap().contains("@eat/^<stem>"),
            "{refused}"
        );
    }
}

#[test]
fn record_exists_fix_uses_a_staged_target_but_not_an_incomplete_or_unsafe_one()
{
    let (_temp, vault, config) = complete_fixture();
    let first = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark";
    let second = "Ramen Nagi @eat/\n- Visited again.";
    let draft = format!("{first}\n\n{second}");
    let parsed = json_output(&capture_parse(&vault, &config, &draft));
    let diagnostic = parsed["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["code"] == "record_exists")
        .expect("same-draft duplicate");
    let rewritten = apply_rewrite(&draft, diagnostic);
    assert!(rewritten.contains("@eat/ramen_nagi\n- Visited again."));
    let parsed_update =
        json_output(&capture_parse(&vault, &config, &rewritten));
    assert_eq!(parsed_update["items"][1]["record"]["action"], "update");
    let dry =
        capture(&vault, &config, &["--dry-run", "-f", "json", &rewritten])
            .output()
            .expect("dry-run staged update");
    assert_success(&dry);

    let incomplete = concat!(
        "Ramen Nagi @eat/\n- status:: liked\n\n",
        "Ramen Nagi @eat/\n- category:: Ramen\n- location:: Clark"
    );
    let parsed = json_output(&capture_parse(&vault, &config, incomplete));
    let duplicate = parsed["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["code"] == "record_exists")
        .expect("incomplete staged duplicate");
    assert!(duplicate.get("rewrite").is_none());

    fs::create_dir_all(vault.join("eat/ghost.md"))
        .expect("non-record path collision");
    let non_record =
        "Ghost @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark";
    let parsed = json_output(&capture_parse(&vault, &config, non_record));
    let collision = parsed["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["code"] == "record_exists")
        .expect("non-record path collision");
    assert!(collision.get("rewrite").is_none());

    let case_sensitive = case_sensitive_filesystem(&vault);
    write_file(&vault.join("eat/ninja_sushi.md"), NINJA);
    if case_sensitive {
        write_file(&vault.join("eat/NINJA_SUSHI.md"), NINJA);
    }
    let mut stored_record_names = fs::read_dir(vault.join("eat"))
        .expect("read record folder")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.eq_ignore_ascii_case("ninja_sushi.md"))
        .collect::<Vec<_>>();
    stored_record_names.sort();
    assert_eq!(
        stored_record_names.len(),
        if case_sensitive { 2 } else { 1 }
    );
    let ambiguous = "Ninja Sushi @eat/\n- Another visit.";
    let parsed = json_output(&capture_parse(&vault, &config, ambiguous));
    let collision = parsed["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["code"] == "record_exists")
        .expect("ambiguous record collision");
    if case_sensitive {
        assert!(collision.get("rewrite").is_none());
    } else {
        assert!(
            collision.get("rewrite").is_some(),
            "a single record on this filesystem is a safe update target: {collision}"
        );
    }
}

#[test]
fn capture_explicit_stem_and_missing_folder() {
    let (_temp, vault, config) = complete_fixture();
    let draft =
        "Ramen Nagi @eat/^ramen-nagi\n- status:: liked\n- category:: Ramen";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("explicit stem");
    assert_success(&output);
    let json = json_output(&output);
    assert_eq!(json["relative_target"], "eat/ramen-nagi.md");
    assert!(vault.join("eat/ramen-nagi.md").exists());
    assert!(vault.join("eat").is_dir(), "commit creates missing folder");
}

#[test]
fn capture_required_default_none_and_list_semantics() {
    let (_temp, vault, config) = complete_fixture();
    let empty_required = "Ramen Nagi @eat/\n- status::\n- category:: Ramen";
    let output = capture(&vault, &config, &["-f", "json", empty_required])
        .output()
        .expect("empty required");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = json_output(&output);
    assert!(
        json["missing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|key| key == "status"),
        "{json}"
    );
    assert!(
        json["draft"]
            .as_str()
            .unwrap_or_default()
            .contains("status:: …"),
        "empty required stays in draft: {json}"
    );
    assert!(
        json["draft"].as_str().unwrap_or_default().contains("liked"),
        "choice hint: {json}"
    );

    let listed = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- tags:: spicy\n- tags:: lunch\n- location::";
    let output = capture(&vault, &config, &["-f", "json", listed])
        .output()
        .expect("list and none");
    assert_success(&output);
    let written =
        fs::read_to_string(vault.join("eat/ramen_nagi.md")).expect("read");
    assert!(
        written.contains("tags:\n  - \"spicy\"\n  - \"lunch\"\n"),
        "{written}"
    );
    assert!(
        !written.contains("location:"),
        "empty optional omitted: {written}"
    );
}

#[test]
fn capture_template_later_row_failure_writes_nothing() {
    let (_temp, vault, config) = complete_fixture();
    let draft = "{0} @eat/ %t\n- status:: {1}\n- category:: Ramen\n\n\"Ramen Nagi\" liked\n\"Bad Place\" nope\n";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("template later fail");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        !vault.join("eat").exists(),
        "no writes after later row fail"
    );
}

#[test]
fn capture_global_route_does_not_override_record() {
    let (_temp, vault, config) = complete_fixture();
    let draft = format!("@@inbox\n{COMPLETE_RAMEN}\n\nBuy milk");
    let output = capture(&vault, &config, &["-f", "json", &draft])
        .output()
        .expect("@@ precedence");
    assert_success(&output);
    let json = json_output(&output);
    let captures = json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2);
    assert_eq!(captures[0]["kind"], "record_note");
    assert_eq!(captures[0]["relative_target"], "eat/ramen_nagi.md");
    assert_eq!(captures[1]["kind"], "task");
    assert_eq!(captures[1]["relative_target"], "inbox.md");
    assert_eq!(json["global_destination"]["route"], "inbox");
    assert!(vault.join("inbox.md").exists(), "sibling inherits @@inbox");
    assert!(
        vault.join("eat/ramen_nagi.md").exists(),
        "record keeps @eat/"
    );
}

#[test]
fn capture_record_field_urls_stay_opaque() {
    let (_temp, vault, config) = complete_fixture();
    let url = "https://mail.google.com/mail/u/0/#inbox/FMfcgzQhWTsNRgxMhQNwhZDfgqwXpPsx";
    let draft = format!(
        "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- website:: {url}\n- see {url}"
    );
    let output = capture(&vault, &config, &["-f", "json", &draft])
        .output()
        .expect("url opacity");
    assert_success(&output);
    let written =
        fs::read_to_string(vault.join("eat/ramen_nagi.md")).expect("read");
    assert!(
        written.matches(url).count() >= 2,
        "field and note keep original URL:\n{written}"
    );
    assert!(!written.contains("gmail"), "no gmail rewrite in {written}");
}

#[test]
fn record_field_template_text_stays_opaque_and_template_expands_sigils() {
    let (_temp, vault, config) = complete_fixture();
    let ordinary =
        "Ramen @eat/\n- status:: liked\n- category:: Ramen\n- location:: %t";
    let output =
        capture(&vault, &config, &["--dry-run", "-f", "json", ordinary])
            .output()
            .expect("opaque field value");
    assert_success(&output);
    assert_eq!(json_output(&output)["kind"], "record_note");
    assert_eq!(
        json_output(&capture_parse(&vault, &config, ordinary))["mode"],
        "record_note"
    );
    let expanded_ordinary =
        capture(&vault, &config, &["-E", "-f", "json", ordinary])
            .output()
            .expect("expand ordinary record with literal %t field");
    assert_success(&expanded_ordinary);
    assert_eq!(json_output(&expanded_ordinary)["expanded"], ordinary);

    let template = "{0} @eat/ %t\n- status:: {1}\n- category:: Ramen\n- location:: {2}\n\nRamen liked %c\n";
    let parsed = capture_parse(&vault, &config, template);
    assert_success(&parsed);
    let parsed_json = json_output(&parsed);
    assert_eq!(
        parsed_json["template"]["rows"][0]["record"]["title"],
        "Ramen"
    );
    assert_eq!(
        parsed_json["template"]["rows"][0]["record"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["key"] == "location")
            .unwrap()["value"],
        "%c"
    );
    let executed =
        capture(&vault, &config, &["--dry-run", "-f", "json", template])
            .output()
            .expect("template-injected task sigil stays a field value");
    assert_success(&executed);
    assert_eq!(json_output(&executed)["kind"], "record_note");
    assert_eq!(
        json_output(&executed)["note_files"][0]["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["key"] == "location")
            .unwrap()["value"],
        "%c"
    );

    let template_t = template.replace("Ramen liked %c", "Ramen liked %t");
    let parsed_t = capture_parse(&vault, &config, &template_t);
    assert_success(&parsed_t);
    assert_eq!(
        json_output(&parsed_t)["template"]["rows"][0]["record"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["key"] == "location")
            .unwrap()["value"],
        "%t"
    );
    let executed_t =
        capture(&vault, &config, &["--dry-run", "-f", "json", &template_t])
            .output()
            .expect("template-injected record field %t stays literal");
    assert_success(&executed_t);
    assert_eq!(json_output(&executed_t)["kind"], "record_note");
    assert_eq!(
        json_output(&executed_t)["note_files"][0]["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["key"] == "location")
            .unwrap()["value"],
        "%t"
    );
    let expanded_t =
        capture(&vault, &config, &["-E", "-f", "json", &template_t])
            .output()
            .expect("expand record template with literal %t field");
    assert_success(&expanded_t);
    assert!(json_output(&expanded_t)["expanded"]
        .as_str()
        .unwrap()
        .contains("- location:: %t"));
}

#[cfg(unix)]
#[test]
fn forced_clip_files_record_notes_and_escapes_clipboard_checkbox() {
    let (temp, vault, config) = complete_fixture();
    let invoked = temp.path().join("clipboard-was-run");
    let command = temp.path().join("fake-clipboard");
    // Fork-safe scratch-then-copy writer: `bob` executes this clipboard
    // stub while other test threads fork, so an in-place write can fail
    // the stub exec with ETXTBSY (bead `bob-cli-5l`).
    write_executable(
        &command,
        &format!(
            "#!/bin/sh\nprintf called > '{}'\nprintf -- '- clipboard\\n- [ ] imported\\n'\n",
            invoked.display()
        ),
    );
    let output =
        capture(&vault, &config, &["--clip", "-f", "json", COMPLETE_RAMEN])
            .env("BOB_CLIPBOARD_CMD", &command)
            .output()
            .expect("record with forced clip");
    assert_success(&output);
    assert!(invoked.exists(), "forced clip reads the clipboard");
    let json = json_output(&output);
    let markdown = json["note_files"][0]["markdown"]
        .as_str()
        .expect("record markdown");
    assert!(markdown.contains("## Notes"), "{markdown}");
    assert!(markdown.contains("clipboard"), "{markdown}");
    assert!(markdown.contains("\\[ ] imported"), "{markdown}");
    assert!(!markdown.contains("- [ ] imported"), "{markdown}");
    assert!(vault.join("eat/ramen_nagi.md").exists());
}

#[cfg(unix)]
#[test]
fn record_parent_clips_file_create_and_update_text_into_notes() {
    let (temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let command = temp.path().join("fake-clipboard");
    write_executable(&command, "#!/bin/sh\nprintf 'copied evidence\\n'\n");
    let draft = concat!(
        "Ramen Nagi @eat/ %c\n",
        "- status:: liked\n",
        "- category:: Ramen\n",
        "- location:: Clark\n\n",
        "Revisited %c @eat/ninja_sushi"
    );
    let output = capture(&vault, &config, &["-f", "json", draft])
        .env("BOB_CLIPBOARD_CMD", &command)
        .output()
        .expect("create and update record with parent-line clips");
    assert_success(&output);
    let json = json_output(&output);
    let files = json["note_files"].as_array().expect("record files");
    let created = files[0]["markdown"].as_str().expect("created markdown");
    let updated = files[1]["markdown"].as_str().expect("updated markdown");
    assert!(
        created.contains("## Notes\n\n- *2026-10-07 13:40* — copied evidence"),
        "{created}"
    );
    assert!(
        updated
            .contains("- *2026-10-07 13:40* — Revisited\n- *2026-10-07 13:40* — copied evidence"),
        "{updated}"
    );
}

#[cfg(unix)]
#[test]
fn record_clip_sites_nest_under_notes_slots_and_sections() {
    let (temp, vault, config) = complete_fixture();
    let invoked = temp.path().join("clipboard-was-run");
    let command = temp.path().join("fake-clipboard");
    write_executable(
        &command,
        &format!(
            "#!/bin/sh\nprintf called > '{}'\nprintf -- '- [ ] copied checkbox\\n- copied evidence\\n'\n",
            invoked.display()
        ),
    );
    let draft = concat!(
        "Ramen Nagi @eat/\n",
        "- status:: liked\n",
        "- category:: Ramen\n",
        "- location:: Clark\n",
        "- First visit %c\n",
        "  - Detailed plan %c\n",
        "- %c\n",
        "- **Future Work** %c\n",
        "  - Try soba"
    );
    let output = capture(&vault, &config, &["-f", "json", draft])
        .env("BOB_CLIPBOARD_CMD", &command)
        .output()
        .expect("record note-line, section, and slot clips");
    assert_success(&output);
    assert!(invoked.exists());
    let json = json_output(&output);
    let markdown = json["note_files"][0]["markdown"]
        .as_str()
        .expect("record markdown");
    assert!(
        markdown.contains(
            "- *2026-10-07 13:40* — First visit\n  - Detailed plan\n    - \\[ ] copied checkbox\n    - copied evidence\n  - \\[ ] copied checkbox\n  - copied evidence"
        ),
        "child clip nests under its note and parent clip follows its subtree:\n{markdown}"
    );
    assert!(
        markdown.contains("## Future Work\n\n- Try soba\n- \\[ ] copied checkbox\n- copied evidence"),
        "section clip lands below its section notes:\n{markdown}"
    );
    assert!(
        markdown.contains("## Notes")
            && markdown
                .contains("- *2026-10-07 13:40* — \\[ ] copied checkbox"),
        "a marker-only note slot is replaced by clipboard rows:\n{markdown}"
    );
}

#[test]
fn record_clip_menu_and_parse_expose_record_anchors() {
    let (_temp, vault, config) = complete_fixture();
    let draft = concat!(
        "Ramen Nagi @eat/ %c\n",
        "- status:: liked\n",
        "- category:: Ramen\n",
        "- First visit %c\n",
        "  - Detailed plan %c\n",
        "- %c\n",
        "- **Future Work** %c\n",
        "  - Try soba"
    );

    let parsed = capture_parse(&vault, &config, draft);
    assert_success(&parsed);
    let parsed_json = json_output(&parsed);
    let anchors = parsed_json["spans"]
        .as_array()
        .expect("parse spans")
        .iter()
        .filter(|span| span["directive"] == "clip")
        .map(|span| {
            (
                span["anchor"]["line"].as_u64().unwrap_or(0),
                span["anchor"]["kind"].as_str().unwrap_or("").to_string(),
                span["anchor"]["text"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        anchors,
        vec![
            (1, "note".to_string(), "Ramen Nagi".to_string()),
            (4, "note".to_string(), "First visit".to_string()),
            (5, "note".to_string(), "Detailed plan".to_string()),
            (6, "slot".to_string(), String::new()),
            (7, "drawer".to_string(), "Future Work".to_string()),
        ]
    );

    let raw = "Ramen Nagi @eat/ %";
    let completion = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(&vault)
        .arg("-c")
        .arg(raw.len().to_string())
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(raw)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .output()
        .expect("record directive menu");
    assert_success(&completion);
    let completion_json: Value =
        serde_json::from_str(stdout(&completion).trim())
            .expect("completion JSON");
    let clip = completion_json["candidates"]
        .as_array()
        .expect("directive candidates")
        .iter()
        .find(|row| row["token"] == "%c")
        .expect("clip candidate");
    assert!(clip.get("disabled_reason").is_none(), "{clip}");

    // Every site's `%c` row names where its clip lands in the record.
    let mut details = Vec::new();
    let mut from = 0;
    while let Some(found) = draft[from..].find("%c") {
        let start = from + found;
        let probe = format!("{}%{}", &draft[..start], &draft[start + 2..]);
        let completion = bob_command()
            .arg("capture-complete")
            .arg("-b")
            .arg(&vault)
            .arg("-c")
            .arg((start + 1).to_string())
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(&probe)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_NOW", NOW)
            .output()
            .expect("record site directive menu");
        assert_success(&completion);
        let json: Value = serde_json::from_str(stdout(&completion).trim())
            .expect("completion JSON");
        let row = json["candidates"]
            .as_array()
            .expect("directive candidates")
            .iter()
            .find(|row| row["token"] == "%c")
            .cloned()
            .expect("clip candidate");
        assert!(row.get("disabled_reason").is_none(), "{row}");
        details.push(row["detail"].as_str().unwrap_or("").to_string());
        from = start + 2;
    }
    let lands = |destination: &str| {
        format!("→ {destination} · `%c3` for the last three clips")
    };
    assert_eq!(
        details,
        vec![
            lands("## Notes"),
            lands("under “First visit” · note"),
            lands("under “Detailed plan” · note"),
            lands("here, in place of this bullet"),
            lands("## Future Work"),
        ]
    );
}

#[test]
fn capture_decodes_escaped_hash_in_record_title() {
    let (_temp, vault, config) = complete_fixture();
    let draft = "Ramen \\#READ @eat/\n- status:: liked\n- category:: Ramen";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("escaped title capture");
    assert_success(&output);
    let written = fs::read_to_string(vault.join("eat/ramen_read.md"))
        .expect("read record");
    assert!(written.contains("title: \"Ramen #READ\""), "{written}");
    assert!(!written.contains("Ramen \\#READ"), "{written}");
}

#[test]
fn capture_parse_resolves_record_templates_with_mapped_values() {
    let (_temp, vault, config) = complete_fixture();
    let draft = "{0} @eat/ %t\n- status:: {1}\n- category:: Ramen\n\n\"Ramen Nagi\" liked\n\"Udon\" WRONG\n\"Café 🍜\" \"\"\n";
    let output = capture_parse(&vault, &config, draft);
    assert_success(&output);
    let json = json_output(&output);
    let rows = json["template"]["rows"].as_array().expect("template rows");
    assert_eq!(rows[0]["record"]["title"], "Ramen Nagi");
    assert_eq!(rows[0]["record"]["missing"], serde_json::json!([]));
    assert_eq!(rows[1]["record"]["title"], "Udon");
    let status = rows[1]["record"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == "status")
        .unwrap();
    assert_eq!(status["state"], "invalid");
    let wrong = draft.find("WRONG").unwrap();
    assert_eq!(
        status["range"],
        serde_json::json!({"start": wrong, "end": wrong + 5})
    );
    assert_eq!(rows[2]["record"]["missing"], serde_json::json!(["status"]));
    assert!(rows[2]["needs"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!("record_value")));
    assert!(json["diagnostics"].as_array().unwrap().iter().any(|entry| {
        entry["code"] == "record_invalid_value"
            && entry["range"] == serde_json::json!([wrong, wrong + 5])
    }));
    assert_eq!(json["items"][2]["record"], rows[1]["record"]);

    let execution =
        capture(&vault, &config, &["--dry-run", "-f", "json", draft])
            .output()
            .expect("execute invalid template record");
    assert_eq!(
        execution.status.code(),
        Some(2),
        "{}",
        format_output(&execution)
    );
    assert_eq!(json_output(&execution)["code"], "record_invalid_value");

    let collision =
        "{0} @eat/ %t\n- status:: liked\n- category:: Ramen\n\nRamen\nRamen\n";
    let parsed_collision =
        json_output(&capture_parse(&vault, &config, collision));
    assert!(parsed_collision["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["code"] == "record_exists"));
    let collision_run =
        capture(&vault, &config, &["--dry-run", "-f", "json", collision])
            .output()
            .expect("execute colliding template records");
    assert_eq!(collision_run.status.code(), Some(2));
    assert_eq!(json_output(&collision_run)["code"], "record_exists");

    let repeated = "{0} @eat/ %t\n- status:: liked\n- category:: Ramen\n- tags:: {1}\n- tasty broth\n- tags:: soup\n\nRamen spicy\n";
    let repeated_json = json_output(&capture_parse(&vault, &config, repeated));
    let tags = repeated_json["template"]["rows"][0]["record"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == "tags")
        .unwrap();
    assert_eq!(tags["value"], serde_json::json!(["spicy", "soup"]));
    assert_eq!(tags["value_ranges"].as_array().unwrap().len(), 2);
    for (needle, range) in [
        ("spicy", tags["value_ranges"][0].clone()),
        ("soup", tags["value_ranges"][1].clone()),
    ] {
        let start = range["start"].as_u64().unwrap() as usize;
        let end = range["end"].as_u64().unwrap() as usize;
        assert_eq!(&repeated[start..end], needle);
    }

    let crlf = "{0} @eat/ %t\r\n- status:: {1}\r\n- category:: Ramen\r\n\r\n\"Café 🍜\" liked\r\n";
    let crlf_json = json_output(&capture_parse(&vault, &config, crlf));
    assert_eq!(
        crlf_json["template"]["rows"][0]["record"]["title"],
        "Café 🍜"
    );
    for span in crlf_json["spans"].as_array().unwrap() {
        let start = span["start"].as_u64().unwrap() as usize;
        let end = span["end"].as_u64().unwrap() as usize;
        assert!(crlf.is_char_boundary(start));
        assert!(crlf.is_char_boundary(end));
    }
}

#[test]
fn capture_parse_reports_record_note_wire() {
    let temp = TempDir::new("bob-cli-capture-record-parse");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let config = write_records_config(&temp);

    let output = bob_command()
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_DIR", &vault)
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("@eat/ Ramen Nagi")
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("parse JSON");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["grammar"], 60);
    assert_eq!(json["mode"], "record_note");
    assert_eq!(json["record"]["assist_version"], 1);
    assert_eq!(json["route"], "eat");
    assert_eq!(json["body"], "Ramen Nagi");
    let kinds: Vec<&str> = json["spans"]
        .as_array()
        .expect("spans")
        .iter()
        .map(|span| span["kind"].as_str().unwrap_or_default())
        .collect();
    assert!(kinds.contains(&"record_route"), "{kinds:?}");
}

#[test]
fn capture_parse_reports_existing_record_values_and_update_ranges() {
    let temp = TempDir::new("bob-cli-capture-record-update-parse");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("eat")).expect("create eat folder");
    let config = write_records_config(&temp);
    write_file(
        &vault.join("eat/ninja_sushi.md"),
        "---\ntitle: Ninja Sushi\ntype: \"[[restaurant]]\"\ncreated: 2025-01-01 12:00\nstatus: to_try\ncategory: Sushi\nlocation: Clark\n---\n## Notes\n- 2025-01-02: First visit.\n",
    );

    let draft = "Went back, still great @eat/ninja_sushi\n- status:: liked";
    let output = capture_parse(&vault, &config, draft);
    assert_success(&output);
    let json = json_output(&output);
    assert_eq!(json["grammar"], 60);
    assert_eq!(json["mode"], "record_update");
    assert_eq!(json["body"], "Went back, still great");
    assert_eq!(json["needs"], serde_json::json!([]));
    let record = &json["record"];
    assert_eq!(record["action"], "update");
    assert_eq!(record["stem"], "ninja_sushi");
    assert_eq!(record["stem_source"], "existing");
    assert_eq!(record["title"], "Ninja Sushi");
    assert_eq!(record["notes"], 1);
    let status = record["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == "status")
        .unwrap();
    assert_eq!(status["value"], "liked");
    assert_eq!(status["display"], "Liked");
    assert_eq!(status["before"], "to_try");
    assert_eq!(status["before_display"], "To try");
    let (route_start, route_end) = json["spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|span| span["kind"] == "record_route")
        .map(|span| {
            (
                span["start"].as_u64().unwrap() as usize,
                span["end"].as_u64().unwrap() as usize,
            )
        })
        .unwrap_or_else(|| {
            panic!("record route span missing: {}", json["spans"])
        });
    assert_eq!(&draft[route_start..route_end], "@eat/ninja_sushi");
    assert_spans_sorted_and_disjoint(&json);
}

/// The Mac's `validatedSpanRanges` rule: spans are already ordered, and
/// each `start` is at or after the previous `end`.
fn assert_spans_sorted_and_disjoint(json: &Value) {
    let spans = json["spans"].as_array().expect("spans");
    let mut previous_end = 0u64;
    for span in spans {
        let start = span["start"].as_u64().expect("span start");
        let end = span["end"].as_u64().expect("span end");
        assert!(
            start >= previous_end,
            "overlapping or unsorted spans: {}",
            json["spans"]
        );
        previous_end = end;
    }
}

#[test]
fn capture_parse_record_spans_are_disjoint() {
    let temp = TempDir::new("bob-cli-capture-record-disjoint-spans");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("eat")).expect("create eat folder");
    let config = write_records_config(&temp);
    write_ninja(&vault);

    for draft in [
        "@eat/",
        "Ramen Nagi @eat/^custom-stem",
        "@eat/ninja_sushi",
        "Went back @eat/ninja_sushi\n- status:: liked\n- still great",
    ] {
        let output = capture_parse(&vault, &config, draft);
        assert_success(&output);
        let json = json_output(&output);
        let route = json["spans"]
            .as_array()
            .unwrap()
            .iter()
            .find(|span| span["kind"] == "record_route")
            .unwrap_or_else(|| panic!("record_route missing for {draft:?}"));
        let start = route["start"].as_u64().unwrap() as usize;
        let end = route["end"].as_u64().unwrap() as usize;
        let token = &draft[start..end];
        assert!(
            token.starts_with("@eat/"),
            "route token for {draft:?}: {token:?}"
        );
        assert_eq!(
            json["spans"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|span| span["kind"] == "record_stem")
                .count(),
            0,
            "no nested record_stem for {draft:?}: {}",
            json["spans"]
        );
        assert_spans_sorted_and_disjoint(&json);
    }
}

#[test]
fn capture_update_one_line_append_shares_dry_run_and_commit_bytes() {
    let (_temp, vault, config) = complete_fixture();
    let path = write_ninja(&vault);
    let draft = "Went back, still great @eat/ninja_sushi";
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("dry-run one-line update");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    assert_eq!(dry_json["ok"], true);
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["kind"], "record_update");
    assert_eq!(dry_json["placement"], "updated");
    assert_eq!(dry_json["relative_target"], "eat/ninja_sushi.md");
    let files = dry_json["note_files"].as_array().expect("note_files");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["action"], "update");
    assert_eq!(files[0]["path"], "eat/ninja_sushi.md");
    let markdown = files[0]["markdown"].as_str().expect("markdown");
    assert!(
        markdown.contains("- *2026-10-07 13:40* — Went back, still great"),
        "dated parent note: {markdown}"
    );
    assert!(
        markdown.contains("- 2025-01-02: First visit."),
        "keeps existing note: {markdown}"
    );
    assert!(
        markdown.contains("status: to_try"),
        "untouched field stays: {markdown}"
    );
    let status = files[0]["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|property| property["key"] == "status")
        .unwrap();
    assert_eq!(status["value"], "to_try");
    assert_eq!(status["before"], "to_try");
    assert_eq!(status["before_display"], "To try");
    assert!(
        files[0]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line["change"] == "added"
                && line["text"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("Went back, still great")),
        "block-diff added the note: {}",
        files[0]["lines"]
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        NINJA,
        "dry-run does not write"
    );

    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("commit one-line update");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(committed_json["dry_run"], false);
    assert_eq!(
        committed_json["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        dry_json["note_files"][0]["markdown"].as_str().unwrap()
    );
}

#[test]
fn capture_update_field_only_and_human_preview() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let draft = "@eat/ninja_sushi\n- status:: liked";
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("field-only dry-run");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(markdown.contains("status: liked"), "{markdown}");
    assert!(
        !markdown.contains("2026-10-07"),
        "field-only adds no note: {markdown}"
    );
    let status = dry_json["note_files"][0]["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|property| property["key"] == "status")
        .unwrap();
    assert_eq!(status["value"], "liked");
    assert_eq!(status["before"], "to_try");
    assert_eq!(status["before_display"], "To try");
    assert_eq!(status["display"], "Liked");

    let human = capture(&vault, &config, &["--dry-run", draft])
        .output()
        .expect("human dry-run update");
    assert_success(&human);
    let text = stdout(&human);
    assert!(
        text.contains("would update") && text.contains("restaurant"),
        "human dry-run names update: {text}"
    );
    assert!(text.contains("status: liked"), "prints markdown: {text}");

    let committed = capture(&vault, &config, &[draft])
        .output()
        .expect("human commit update");
    assert_success(&committed);
    let text = stdout(&committed);
    assert!(
        text.contains("updated restaurant")
            && text.contains("Restaurants")
            && text.contains("body"),
        "human success names update: {text}"
    );
}

#[test]
fn capture_update_undated_podcast_and_missing_notes() {
    let (_temp, vault, config) = complete_fixture();
    fs::create_dir_all(vault.join("podcasts")).expect("podcasts folder");
    write_file(
        &vault.join("podcasts.md"),
        concat!(
            "---\n",
            "type: [[album]]\n",
            "parent: \"[[body]]\"\n",
            "summary: Podcasts.\n",
            "record:\n",
            "  noun: podcast\n",
            "  label: Podcast\n",
            "  fields:\n",
            "    status: {required: true}\n",
            "    category: {}\n",
            "---\n\n# Podcasts\n"
        ),
    );
    write_file(
        &vault.join("podcasts/talk_python.md"),
        "---\nparent: \"[[podcasts]]\"\ntitle: Talk Python\ntype: \"[[record]]\"\nstatus: subscribed\ncategory: python\n---\n# Talk Python\n",
    );
    let draft = "Listened to the async episode @podcasts/talk_python";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("undated podcast update");
    assert_success(&output);
    let json = json_output(&output);
    let markdown = json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(
        markdown.contains("- Listened to the async episode"),
        "undated note: {markdown}"
    );
    assert!(
        !markdown.contains("2026-10-07"),
        "podcast notes are undated: {markdown}"
    );
    assert!(
        markdown.contains("## Notes"),
        "creates missing Notes: {markdown}"
    );
}

#[test]
fn capture_update_preserves_messy_note_bytes() {
    let (_temp, vault, config) = complete_fixture();
    let original = include_str!("../../fixtures/records/source/eat/ahrres.md");
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write_file(&vault.join("eat/ahrres.md"), original);
    let draft = "Revisit was great @eat/ahrres\n- location:: Clark";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("messy note update");
    assert_success(&output);
    let json = json_output(&output);
    let markdown = json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    let expected = original
        .replacen("location: \"Westfield\"\n", "location: \"Clark\"\n", 1)
        .replacen(
            "## Notes\n\n## Source",
            "## Notes\n\n- *2026-10-07 13:40* — Revisit was great\n\n## Source",
            1,
        );
    assert_eq!(markdown, expected);
    assert_eq!(
        fs::read_to_string(vault.join("eat/ahrres.md")).unwrap(),
        expected
    );
}

#[test]
fn capture_update_replaces_lists_in_request_order() {
    let (_temp, vault, config) = complete_fixture();
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write_file(
        &vault.join("eat/lists.md"),
        "---\ntitle: Lists\ntype: \"[[restaurant]]\"\nstatus: liked\ncategory: Ramen\nlocation: Clark\ntags:\n  - old\n  - stale\n---\n## Notes\n",
    );
    let draft = "@eat/lists\n- tags:: spicy\n- tags:: lunch";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("list replace");
    assert_success(&output);
    let json = json_output(&output);
    let markdown = json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(
        markdown.contains("spicy") && markdown.contains("lunch"),
        "{markdown}"
    );
    assert!(!markdown.contains("old"), "{markdown}");
    let tags = json["note_files"][0]["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|property| property["key"] == "tags")
        .unwrap();
    assert_eq!(tags["value"], serde_json::json!(["spicy", "lunch"]));
    assert_eq!(tags["before"], serde_json::json!(["old", "stale"]));
}

#[test]
fn capture_ordered_same_target_updates_accumulate() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let draft = "First revisit @eat/ninja_sushi\n- status:: liked\n\nSecond revisit @eat/ninja_sushi\n- location:: Westfield";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("ordered same-target updates");
    assert_success(&output);
    let json = json_output(&output);
    let captures = json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2);
    assert_eq!(captures[0]["kind"], "record_update");
    assert_eq!(captures[1]["kind"], "record_update");
    let files = json["note_files"].as_array().expect("note_files");
    assert_eq!(files.len(), 2);
    let first = files[0]["markdown"].as_str().unwrap();
    let second = files[1]["markdown"].as_str().unwrap();
    assert!(first.contains("status: liked"), "{first}");
    assert!(
        first.contains("- *2026-10-07 13:40* — First revisit"),
        "{first}"
    );
    assert!(
        !first.contains("Westfield"),
        "first item does not see later fields: {first}"
    );
    assert!(second.contains("status: liked"), "{second}");
    assert!(second.contains("Westfield"), "{second}");
    assert!(
        second.contains("- *2026-10-07 13:40* — First revisit")
            && second.contains("- *2026-10-07 13:40* — Second revisit"),
        "second item keeps the first note: {second}"
    );
    assert_eq!(
        fs::read_to_string(vault.join("eat/ninja_sushi.md")).unwrap(),
        second
    );
}

#[test]
fn capture_create_then_update_aligns_parse_dry_run_and_commit() {
    let (_temp, vault, config) = complete_fixture();
    let draft = format!(
        "{COMPLETE_RAMEN}\n\nWent back for extra spice @eat/ramen_nagi\n- location:: Westfield"
    );
    let parsed = capture_parse(&vault, &config, &draft);
    assert_success(&parsed);
    let parsed_json = json_output(&parsed);
    let items = parsed_json["items"].as_array().expect("parse items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["mode"], "record_note");
    assert_eq!(items[1]["mode"], "record_update");
    assert_eq!(items[1]["record"]["action"], "update");
    assert_eq!(items[1]["record"]["stem"], "ramen_nagi");
    assert_eq!(items[1]["record"]["stem_source"], "existing");
    let location = items[1]["record"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == "location")
        .unwrap();
    assert_eq!(location["value"], "Westfield");
    assert_eq!(location["before"], "Clark");

    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", &draft])
        .output()
        .expect("create-then-update dry-run");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let files = dry_json["note_files"].as_array().expect("note_files");
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["action"], "create");
    assert_eq!(files[1]["action"], "update");
    let created = files[0]["markdown"].as_str().unwrap();
    let updated = files[1]["markdown"].as_str().unwrap();
    // Each action keeps its own fields and notes while sharing the walk line
    // planned after all items.
    assert!(created.contains("location: \"Clark\""), "{created}");
    assert!(created.contains("[[eat|↑ Restaurants]]"), "{created}");
    assert!(
        created.contains("- *2026-10-07 13:40* — Spicy tuna was great."),
        "{created}"
    );
    assert!(!created.contains("Westfield"), "{created}");
    assert!(!created.contains("Went back for extra spice"), "{created}");
    assert!(updated.contains("location: \"Westfield\""), "{updated}");
    assert!(updated.contains("[[eat|↑ Restaurants]]"), "{updated}");
    assert!(
        updated.contains("- *2026-10-07 13:40* — Went back for extra spice"),
        "{updated}"
    );
    assert!(
        !vault.join("eat").exists(),
        "dry-run does not create the folder"
    );

    let committed = capture(&vault, &config, &["-f", "json", &draft])
        .output()
        .expect("create-then-update commit");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(committed_json["note_files"], dry_json["note_files"]);
    assert_eq!(
        fs::read_to_string(vault.join("eat/ramen_nagi.md")).unwrap(),
        updated
    );
}

#[test]
fn record_two_creates_in_one_draft_share_one_stamp() {
    let (_temp, vault, config) = complete_fixture();
    let draft = concat!(
        "Ramen Nagi @eat/\n",
        "- status:: liked\n",
        "- category:: Ramen\n",
        "- location:: Clark\n",
        "- Spicy tuna was great.\n",
        "\n",
        "Udon House @eat/\n",
        "- status:: liked\n",
        "- category:: Udon\n",
        "- location:: Westfield\n",
        "- First visit\n",
    );
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("two record creates");
    assert_success(&output);
    let created = json_output(&output)["note_files"]
        .as_array()
        .expect("note_files")
        .iter()
        .map(|file| file["markdown"].as_str().expect("markdown").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(created.len(), 2);
    for markdown in &created {
        assert!(
            markdown.contains("- *2026-10-07 13:40* — "),
            "one clock read per gesture: {markdown}"
        );
    }
}

#[test]
fn capture_mixed_task_create_update_and_later_invalid_writes_nothing() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let mixed = format!(
        "Buy milk\n\n{COMPLETE_RAMEN}\n\nWent back @eat/ninja_sushi\n- status:: liked"
    );
    let output = capture(&vault, &config, &["-f", "json", &mixed])
        .output()
        .expect("mixed task/create/update");
    assert_success(&output);
    let json = json_output(&output);
    let captures = json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 3);
    assert_eq!(captures[0]["kind"], "task");
    assert_eq!(captures[1]["kind"], "record_note");
    assert_eq!(captures[2]["kind"], "record_update");
    assert!(vault.join("mac_inbox.md").exists(), "task inbox");
    assert!(vault.join("eat/ramen_nagi.md").exists(), "created record");
    assert!(fs::read_to_string(vault.join("eat/ninja_sushi.md"))
        .unwrap()
        .contains("status: liked"));

    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let invalid = "Went back @eat/ninja_sushi\n- status:: liked\n\nBroken @eat/\n- status:: liked";
    let output = capture(&vault, &config, &["-f", "json", invalid])
        .output()
        .expect("later invalid item");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(
        fs::read_to_string(vault.join("eat/ninja_sushi.md")).unwrap(),
        NINJA,
        "later invalid item writes nothing"
    );
}

#[test]
fn capture_noop_update_does_not_rewrite() {
    let (_temp, vault, config) = complete_fixture();
    let path = write_ninja(&vault);
    let before = fs::metadata(&path).unwrap();
    let output = capture(&vault, &config, &["-f", "json", "@eat/ninja_sushi"])
        .output()
        .expect("no-op update");
    assert_success(&output);
    let json = json_output(&output);
    assert_eq!(json["kind"], "record_update");
    assert_eq!(json["note_files"][0]["action"], "update");
    assert_eq!(json["note_files"][0]["markdown"].as_str().unwrap(), NINJA);
    assert_eq!(fs::read_to_string(&path).unwrap(), NINJA);
    let after = fs::metadata(&path).unwrap();
    assert_eq!(
        before.modified().unwrap(),
        after.modified().unwrap(),
        "no-op does not rewrite the note"
    );
}

#[test]
fn capture_update_empty_required_and_historical_warning() {
    let (_temp, vault, config) = complete_fixture();
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write_file(
        &vault.join("eat/legacy.md"),
        "---\ntitle: Legacy\ntype: \"[[restaurant]]\"\nstatus: liked\n---\n## Notes\n",
    );
    let empty_required = "@eat/legacy\n- status::";
    let output = capture(&vault, &config, &["-f", "json", empty_required])
        .output()
        .expect("empty required update");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = json_output(&output);
    assert!(
        json["missing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|key| key == "status"),
        "{json}"
    );

    let warning_draft = "Still good @eat/legacy";
    let output = capture(&vault, &config, &["-f", "json", warning_draft])
        .output()
        .expect("historical warning update");
    assert_success(&output);
    let json = json_output(&output);
    let warnings = json["warnings"].as_array().expect("warnings");
    assert!(
        warnings.iter().any(|warning| warning
            .as_str()
            .unwrap_or_default()
            .contains("bob records check")),
        "forwards historical warning: {warnings:?}"
    );
    assert!(
        fs::read_to_string(vault.join("eat/legacy.md"))
            .unwrap()
            .contains("- *2026-10-07 13:40* — Still good"),
        "warning does not block the update"
    );
}

#[test]
fn update_optional_empty_reports_no_record_value_and_removes_key() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    // `location` is optional; an empty edit is a legal key removal.
    let draft = "@eat/ninja_sushi\n- location::";
    let parsed = json_output(&capture_parse(&vault, &config, draft));
    assert_eq!(parsed["record"]["action"], "update");
    assert_eq!(parsed["record"]["missing"], serde_json::json!([]));
    assert!(
        !parsed["needs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|need| need == "record_value"),
        "optional removal needs nothing: {parsed}"
    );
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("dry-run optional removal");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(!markdown.contains("location:"), "key removed: {markdown}");
}

#[test]
fn update_required_empty_still_needs_record_value() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let draft = "@eat/ninja_sushi\n- status::";
    let parsed = json_output(&capture_parse(&vault, &config, draft));
    assert_eq!(parsed["record"]["action"], "update");
    assert!(
        parsed["needs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|need| need == "record_value"),
        "required empty still needs a value: {parsed}"
    );
    assert_eq!(
        parsed["record"]["missing"],
        serde_json::json!(["status"]),
        "{parsed}"
    );
}

#[test]
fn update_optional_empty_batch_items_report_no_record_value() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    fs::write(
        vault.join("eat/ramen_nagi.md"),
        "---\ntitle: Ramen Nagi\nstatus: liked\ncategory: Ramen\nlocation: Clark\n---\n# Ramen\n",
    )
    .expect("second record");
    // Two-item draft exercises the batch `items[]` merge path.
    let draft =
        "@eat/ninja_sushi\n- location::\n\n@eat/ramen_nagi\n- location::";
    let parsed = json_output(&capture_parse(&vault, &config, draft));
    for item in parsed["items"].as_array().expect("items") {
        assert_eq!(item["record"]["missing"], serde_json::json!([]));
        assert!(
            !item["needs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|need| need == "record_value"),
            "batch optional removal needs nothing: {item}"
        );
    }
    assert!(
        !parsed["needs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|need| need == "record_value"),
        "top-level needs nothing: {parsed}"
    );
}

#[test]
fn update_recovery_draft_keeps_parent_note_without_suggestions() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    // Missing required `status` forces the incomplete-draft path.
    let draft = "Went back @eat/ninja_sushi\n- status::";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("incomplete update");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = json_output(&output);
    let draft_text = json["draft"].as_str().unwrap_or_default();
    assert!(
        draft_text.contains("Went back @eat/ninja_sushi"),
        "keeps parent note: {draft_text}"
    );
    assert!(
        draft_text.contains("- status::"),
        "offers the missing key: {draft_text}"
    );
    assert!(
        !draft_text.contains("category::"),
        "no optional suggestion lines on updates: {draft_text}"
    );
    assert_eq!(
        fs::read_to_string(vault.join("eat/ninja_sushi.md")).unwrap(),
        NINJA,
        "no write on incomplete"
    );
}

#[test]
fn update_record_title_falls_back_to_stem_not_parent_note() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let draft = "Went back @eat/ninja_sushy\n- status:: liked";
    let parsed = json_output(&capture_parse(&vault, &config, draft));
    assert_eq!(parsed["record"]["action"], "update");
    assert_eq!(parsed["record"]["stem"], "ninja_sushy");
    assert_eq!(
        parsed["record"]["title"], "ninja_sushy",
        "unresolved update title is the stem: {parsed}"
    );
}

#[test]
fn update_unknown_target_reports_not_found_with_suggestion() {
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let draft = "Went back @eat/ninja_sushy\n- status:: liked";
    let parsed = json_output(&capture_parse(&vault, &config, draft));
    let codes: Vec<&str> = parsed["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["code"].as_str().unwrap_or_default())
        .collect();
    assert!(
        codes.contains(&"record_not_found"),
        "unknown stem is not-found: {parsed}"
    );
    let diagnostic = parsed["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["code"] == "record_not_found")
        .unwrap();
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap_or_default()
            .contains("ninja_sushi"),
        "did-you-mean names the stem: {diagnostic}"
    );
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("unknown update");
    assert_ne!(output.status.code(), Some(0), "{}", format_output(&output));
    assert_eq!(json_output(&output)["code"], "record_not_found");
    assert_eq!(
        fs::read_to_string(vault.join("eat/ninja_sushi.md")).unwrap(),
        NINJA,
        "no write on unknown target"
    );
}

#[test]
fn update_ambiguous_target_refuses_without_writing() {
    let temp = TempDir::new("bob-cli-record-ambiguous");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("eat")).expect("create eat");
    let config = write_records_config(&temp);
    for name in ["Foo.md", "foo.md"] {
        // Skip on case-insensitive filesystems where the second write would
        // clobber the first.
        let path = vault.join(format!("eat/{name}"));
        if path.exists() {
            return;
        }
        write_file(
            &path,
            &format!("---\ntitle: {name}\nstatus: liked\ncategory: Ramen\n---\n# {name}\n"),
        );
    }
    if !vault.join("eat/Foo.md").exists() || !vault.join("eat/foo.md").exists()
    {
        return;
    }
    let draft = "Note @eat/foo\n- status:: liked";
    let parsed = json_output(&capture_parse(&vault, &config, draft));
    assert!(
        parsed["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["code"] == "record_not_found"),
        "ambiguous stem is not-found: {parsed}"
    );
    let before_foo = fs::read_to_string(vault.join("eat/Foo.md")).unwrap();
    let before_lower = fs::read_to_string(vault.join("eat/foo.md")).unwrap();
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("ambiguous update");
    assert_ne!(output.status.code(), Some(0), "{}", format_output(&output));
    assert_eq!(
        fs::read_to_string(vault.join("eat/Foo.md")).unwrap(),
        before_foo,
        "no write"
    );
    assert_eq!(
        fs::read_to_string(vault.join("eat/foo.md")).unwrap(),
        before_lower,
        "no write"
    );
}

#[cfg(unix)]
#[test]
fn update_symlinked_target_refuses_without_writing() {
    use std::os::unix::fs::symlink;
    let (_temp, vault, config) = complete_fixture();
    write_ninja(&vault);
    let link = vault.join("eat/alias.md");
    if symlink(vault.join("eat/ninja_sushi.md"), &link).is_err() {
        return;
    }
    let draft = "Revisit @eat/alias\n- status:: liked";
    let parsed = json_output(&capture_parse(&vault, &config, draft));
    assert!(
        parsed["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["code"] == "record_invalid_value"),
        "symlink is an unsafe target: {parsed}"
    );
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("symlink update");
    assert_ne!(output.status.code(), Some(0), "{}", format_output(&output));
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "alias still a symlink"
    );
    assert_eq!(
        fs::read_to_string(vault.join("eat/ninja_sushi.md")).unwrap(),
        NINJA,
        "real note unchanged"
    );
}

#[test]
fn update_noop_prefilled_edit_changes_no_bytes() {
    let (_temp, vault, config) = complete_fixture();
    fs::create_dir_all(vault.join("eat")).expect("create eat");
    // Quoted scalar and flow-style list must round-trip as a no-op.
    let original = "---\ntitle: Ninja Sushi\nstatus: liked\ncategory: Sushi\nlocation: \"Clark\"\ntags: [hot, soup]\n---\n# Ninja\n";
    write_file(&vault.join("eat/ninja_sushi.md"), original);
    let draft = "@eat/ninja_sushi\n- location:: Clark\n- tags:: hot, soup";
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("dry-run no-op update");
    assert_success(&dry);
    let json = json_output(&dry);
    let file = json["note_files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "eat/ninja_sushi.md")
        .expect("note file");
    assert_eq!(
        file["markdown"].as_str().unwrap_or_default(),
        original,
        "equal values change no bytes: {file}"
    );
    assert!(
        file["lines"]
            .as_array()
            .unwrap()
            .iter()
            .all(|line| line["change"] == "unchanged"),
        "all lines unchanged: {file}"
    );
}

const ALBUM_BODY: &str = "---\ntype: [[area]]\n---\n# Body\n";

const ALBUM_EAT: &str = "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: City restaurants worth revisiting.\nrecord:\n  noun: restaurant\n  label: Restaurant\n  fields: {}\n---\n# Restaurants and Cafes\n";

fn album_fixture() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new("bob-cli-capture-album");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("body.md"), ALBUM_BODY);
    write_file(&vault.join("eat.md"), ALBUM_EAT);
    let config = write_records_config(&temp);
    (temp, vault, config)
}

#[test]
fn capture_album_create_writes_canonical_storage_with_metadata() {
    let (_temp, vault, config) = album_fixture();
    // The leftover host records schema is ignored; the album owns the route.
    let dry = capture(
        &vault,
        &config,
        &["--dry-run", "-f", "json", "Ramen Nagi @eat/"],
    )
    .output()
    .expect("album dry-run");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let dry_file = dry_json["note_files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "eat/ramen_nagi.md")
        .expect("album note file");
    assert_eq!(dry_file["action"], "create");
    assert_eq!(dry_file["record_type"], "restaurant", "noun identity kept");
    assert_eq!(dry_file["source"], "album");
    assert_eq!(dry_file["album"]["stem"], "eat");
    assert_eq!(dry_file["album"]["title"], "Restaurants and Cafes");
    assert_eq!(dry_file["album"]["owner"], "body");
    let markdown = dry_file["markdown"].as_str().unwrap_or_default();
    assert!(markdown.contains("parent: \"[[eat]]\""), "{markdown}");
    assert!(markdown.contains("type: \"[[record]]\""), "{markdown}");
    assert!(!markdown.contains("[[restaurant]]"), "{markdown}");
    assert!(!vault.join("eat").exists(), "dry-run creates no folder");

    let committed =
        capture(&vault, &config, &["-f", "json", "Ramen Nagi @eat/"])
            .output()
            .expect("album commit");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(
        committed_json["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"],
        "dry-run bytes equal committed bytes"
    );
    let written = fs::read_to_string(vault.join("eat/ramen_nagi.md"))
        .expect("record note written");
    assert_eq!(
        written,
        dry_json["note_files"][0]["markdown"].as_str().unwrap()
    );
}

#[test]
fn capture_album_human_success_names_album_and_owner() {
    let (_temp, vault, config) = album_fixture();
    let output = capture(&vault, &config, &["Ramen Nagi @eat/"])
        .output()
        .expect("human album capture");
    assert_success(&output);
    let text = stdout(&output);
    assert!(
        text.contains("new restaurant")
            && text.contains("Restaurants and Cafes")
            && text.contains("body"),
        "human success names album and owner: {text}"
    );
}

#[test]
fn capture_bare_album_task_home_fails_and_writes_nothing() {
    let (_temp, vault, config) = album_fixture();
    let before =
        fs::read_to_string(vault.join("eat.md")).expect("read album note");
    let draft = "Ramen Nagi @eat/\n\nBlaze @eat";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("mixed album capture");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = json_output(&output);
    assert_eq!(json["code"], "album_holds_no_tasks");
    assert!(
        json["error"]
            .as_str()
            .unwrap_or_default()
            .contains("holds no tasks"),
        "{json}"
    );
    assert_eq!(
        fs::read_to_string(vault.join("eat.md")).expect("album unchanged"),
        before,
        "album note untouched"
    );
    assert!(!vault.join("eat").exists(), "no record folder written");
}

// record-writes: album-backed record capture rebuilds the index in the
// same transaction.

const ALBUM_NOTE: &str = concat!(
    "---\n",
    "type: [[album]]\n",
    "parent: \"[[body]]\"\n",
    "summary: Places to eat.\n",
    "emoji: \"🍽️\"\n",
    "record:\n",
    "  noun: restaurant\n",
    "  label: Restaurant\n",
    "  dated_notes: true\n",
    "  fields:\n",
    "    status:\n",
    "      required: true\n",
    "      values:\n",
    "        to_try: \"To try\"\n",
    "        liked: \"Liked\"\n",
    "    category:\n",
    "      required: true\n",
    "      suggest: true\n",
    "    location:\n",
    "      required: true\n",
    "---\n\n",
    "# Restaurants\n",
);

fn album_capture_fixture() -> (TempDir, std::path::PathBuf, std::path::PathBuf)
{
    let temp = TempDir::new("bob-cli-capture-record-album");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("eat")).expect("create eat folder");
    let config = temp.path().join("config.yml");
    write_file(&config, "other: true\n");
    write_file(
        &vault.join("body.md"),
        "---\ntype: [[area]]\n---\n\n# Body\n",
    );
    write_file(&vault.join("eat.md"), ALBUM_NOTE);
    (temp, vault, config)
}

#[test]
fn album_capture_reports_conditional_rule_metadata_and_requires_target() {
    let (_temp, vault, config) = album_capture_fixture();
    let album = ALBUM_NOTE
        .replace(
            "        liked: \"Liked\"\n",
            "        liked:\n          label: Liked\n          rules:\n            require: [category]\n",
        )
        .replace("    category:\n      required: true\n", "    category:\n");
    write_file(&vault.join("eat.md"), &album);
    let draft = "Ramen Nagi @eat/\n- status:: liked";

    let parsed = capture_parse(&vault, &config, draft);
    assert_success(&parsed);
    let payload = json_output(&parsed);
    assert_eq!(
        payload["record"]["missing"],
        serde_json::json!(["category", "location"])
    );
    let category = payload["record"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == "category")
        .unwrap();
    assert_eq!(category["required"], true);
    assert_eq!(category["source"], "rule");
    assert_eq!(category["rule_by"]["field"], "status");
    assert_eq!(category["rule_by"]["choice"], "liked");

    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("dry-run incomplete capture");
    assert_eq!(dry.status.code(), Some(2), "{}", format_output(&dry));
    assert_eq!(
        json_output(&dry)["missing"],
        serde_json::json!(["category", "location"])
    );
    assert!(!vault.join("eat/ramen_nagi.md").exists());
}

fn album_files(json: &Value) -> &Vec<Value> {
    json["album_files"].as_array().expect("album_files")
}

const ALBUM_RAMEN: &str = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark\n- Spicy tuna was great.";

#[test]
fn album_capture_create_stages_record_and_index() {
    let (_temp, vault, config) = album_capture_fixture();
    let body_before = fs::read_to_string(vault.join("body.md")).unwrap();
    let committed = capture(&vault, &config, &["-f", "json", ALBUM_RAMEN])
        .output()
        .expect("commit album record capture");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(committed_json["ok"], true);
    assert_eq!(committed_json["record_note"]["source"], "album");
    assert_eq!(album_files(&committed_json).len(), 1);
    assert_eq!(album_files(&committed_json)[0]["path"], "eat.md");
    let record =
        fs::read_to_string(vault.join("eat/ramen_nagi.md")).expect("record");
    assert!(record.contains("title: \"Ramen Nagi\""), "{record}");
    assert!(
        record
            .lines()
            .all(|line| line.starts_with("## ") || !line.starts_with('#')),
        "created record has no H1: {record}"
    );
    assert!(record.contains("## Notes"), "{record}");
    assert!(record.contains("Spicy tuna was great."), "{record}");
    let album = fs::read_to_string(vault.join("eat.md")).expect("album");
    assert!(album.contains("Ramen Nagi"), "{album}");
    assert_eq!(
        fs::read_to_string(vault.join("body.md")).unwrap(),
        body_before,
        "owner note is byte-identical"
    );
}

#[test]
fn album_capture_dry_run_matches_commit_without_writing() {
    let (_temp, vault, config) = album_capture_fixture();
    let dry =
        capture(&vault, &config, &["--dry-run", "-f", "json", ALBUM_RAMEN])
            .output()
            .expect("dry-run album record capture");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(album_files(&dry_json).len(), 1);
    let planned_album = album_files(&dry_json)[0]["after"]
        .as_str()
        .expect("planned album bytes")
        .to_owned();
    assert!(planned_album.contains("Ramen Nagi"), "{planned_album}");
    assert!(
        !vault.join("eat/ramen_nagi.md").exists(),
        "dry-run writes no record"
    );

    let committed = capture(&vault, &config, &["-f", "json", ALBUM_RAMEN])
        .output()
        .expect("commit album record capture");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(
        committed_json["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );
    assert_eq!(
        committed_json["album_files"][0]["after"],
        dry_json["album_files"][0]["after"]
    );
    assert_eq!(
        fs::read_to_string(vault.join("eat.md")).expect("album"),
        planned_album,
        "dry-run and commit share planned album bytes"
    );

    let human = capture(&vault, &config, &["--dry-run", "Udon @eat/\n- status:: to_try\n- category:: Udon\n- location:: Main"])
        .output()
        .expect("human dry-run");
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains("eat.md"), "{text}");
    assert!(text.contains("Udon"), "{text}");
    assert!(
        !vault.join("eat/udon.md").exists(),
        "human dry-run writes nothing"
    );
}

#[test]
fn album_capture_batch_creates_share_one_album_edit() {
    let (_temp, vault, config) = album_capture_fixture();
    let draft = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark\n\nUdon @eat/\n- status:: to_try\n- category:: Udon\n- location:: Main";
    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("batch album capture");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(album_files(&committed_json).len(), 1, "{committed_json}");
    let album = fs::read_to_string(vault.join("eat.md")).expect("album");
    for title in ["Ramen Nagi", "Udon"] {
        assert!(album.contains(title), "{album}");
    }
}

#[test]
fn album_capture_create_then_update_renders_final_fields() {
    let (_temp, vault, config) = album_capture_fixture();
    let draft = "Ramen Nagi @eat/\n- status:: to_try\n- category:: Ramen\n- location:: Clark\n\n@eat/ramen_nagi\n- status:: liked";
    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("create then update");
    assert_success(&committed);
    let record =
        fs::read_to_string(vault.join("eat/ramen_nagi.md")).expect("record");
    assert!(record.contains("status: liked"), "{record}");
    let album = fs::read_to_string(vault.join("eat.md")).expect("album");
    let liked = album.find("Liked").expect("liked group");
    let row = album.find("Ramen Nagi").expect("row");
    assert!(liked < row, "final fields place the row: {album}");
}

#[test]
fn album_capture_two_albums_stage_one_edit_each() {
    let (_temp, vault, config) = album_capture_fixture();
    write_file(
        &vault.join("body2.md"),
        "---\ntype: [[area]]\n---\n\n# Body 2\n",
    );
    write_file(
        &vault.join("movies.md"),
        concat!(
            "---\n",
            "type: [[album]]\n",
            "parent: \"[[body2]]\"\n",
            "summary: Movies to watch.\n",
            "record:\n",
            "  noun: movie\n",
            "  label: Movie\n",
            "  fields:\n",
            "    status:\n",
            "      required: true\n",
            "      values:\n",
            "        to_watch: \"To watch\"\n",
            "        watched: \"Watched\"\n",
            "---\n\n",
            "# Movies\n",
        ),
    );
    fs::create_dir_all(vault.join("movies")).expect("movies folder");
    let draft = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark\n\nDune @movies/\n- status:: watched";
    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("two album capture");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    let files = album_files(&committed_json);
    assert_eq!(files.len(), 2, "{committed_json}");
    assert_eq!(files[0]["path"], "eat.md");
    assert_eq!(files[1]["path"], "movies.md");
    assert!(fs::read_to_string(vault.join("eat.md"))
        .unwrap()
        .contains("Ramen Nagi"));
    assert!(fs::read_to_string(vault.join("movies.md"))
        .unwrap()
        .contains("Dune"));
    assert_eq!(
        fs::read_to_string(vault.join("body.md")).unwrap(),
        "---\ntype: [[area]]\n---\n\n# Body\n",
        "unrelated owner untouched"
    );
}

#[test]
fn album_capture_later_item_failure_writes_nothing() {
    let (_temp, vault, config) = album_capture_fixture();
    let album_before = fs::read_to_string(vault.join("eat.md")).unwrap();
    let draft = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark\n\nBad @eat/\n- status:: liked";
    let output = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("later-item failure");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        !vault.join("eat/ramen_nagi.md").exists(),
        "refusal installs nothing"
    );
    assert_eq!(
        fs::read_to_string(vault.join("eat.md")).unwrap(),
        album_before,
        "album edit is refused with the batch"
    );
}

#[test]
fn album_capture_crlf_album_matches_dry_run() {
    let (_temp, vault, config) = album_capture_fixture();
    let album = fs::read_to_string(vault.join("eat.md")).unwrap();
    write_file(&vault.join("eat.md"), &album.replace('\n', "\r\n"));

    let dry =
        capture(&vault, &config, &["--dry-run", "-f", "json", ALBUM_RAMEN])
            .output()
            .expect("crlf dry-run");
    assert_success(&dry);
    let planned = album_files(&json_output(&dry))[0]["after"]
        .as_str()
        .expect("planned album bytes")
        .to_owned();
    assert!(planned.contains("\r\n"), "CRLF preserved");

    let committed = capture(&vault, &config, &["-f", "json", ALBUM_RAMEN])
        .output()
        .expect("crlf commit");
    assert_success(&committed);
    assert_eq!(
        fs::read_to_string(vault.join("eat.md")).expect("album"),
        planned
    );
}

#[test]
fn album_capture_task_only_leaves_album_untouched() {
    let (_temp, vault, config) = album_capture_fixture();
    let album_before = fs::read_to_string(vault.join("eat.md")).unwrap();
    let output = capture(&vault, &config, &["-f", "json", "Buy milk"])
        .output()
        .expect("task capture");
    assert_success(&output);
    let json = json_output(&output);
    assert!(
        json.get("album_files").is_none(),
        "no album file change: {json}"
    );
    assert_eq!(
        fs::read_to_string(vault.join("eat.md")).unwrap(),
        album_before,
        "ordinary task draft touches no index path"
    );
    assert!(!vault.join("eat/ninja_sushi.md").exists());
}

#[test]
fn capture_update_inserts_notes_above_source() {
    let (_temp, vault, config) = complete_fixture();
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write_file(
        &vault.join("eat/sourced.md"),
        "---\nparent: \"[[eat]]\"\ntype: \"[[record]]\"\ntitle: Sourced\nstatus: liked\ncategory: Ramen\nlocation: Clark\n---\n\n# Sourced\n\n## Source\n\n```text\nrow\n```\n",
    );
    let output = capture(
        &vault,
        &config,
        &["-f", "json", "Revisit was great @eat/sourced"],
    )
    .output()
    .expect("capture update sourced record");
    assert_success(&output);
    let json = json_output(&output);
    let markdown = json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(
        markdown.contains(
            "## Notes\n\n- *2026-10-07 13:40* — Revisit was great\n\n## Source"
        ),
        "Notes inserted above Source: {markdown}"
    );
}

#[test]
fn mixed_capture_create_then_group_update_uses_final_overlay() {
    let (_temp, vault, config) = complete_fixture();
    let album = fs::read_to_string(vault.join("eat.md")).expect("album");
    write_file(
        &vault.join("eat.md"),
        &album.replace(
            "summary: Places to eat.\n",
            "summary: Places to eat.\nwalk_by: status\n",
        ),
    );
    write_ninja(&vault);
    let draft = concat!(
        "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- location:: Clark",
        "\n\n",
        "Moved into liked @eat/ninja_sushi\n- status:: liked",
    );
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("mixed dry-run");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let files = dry_json["note_files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{dry_json}");
    assert_eq!(files[0]["action"], "create");
    assert_eq!(files[1]["action"], "update");
    let created = files[0]["markdown"].as_str().unwrap();
    assert!(
        created.contains("[[eat/ninja_sushi|"),
        "created walk sees the updated neighbour: {created}"
    );
    let walk_files = dry_json
        .get("walk_files")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        walk_files
            .iter()
            .any(|file| file["path"] == "eat/ninja_sushi.md"),
        "create stages the pre-existing neighbour: {walk_files:?}"
    );

    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("mixed commit");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(
        committed_json["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );
    assert_eq!(committed_json["walk_files"], dry_json["walk_files"]);
    let ramen = fs::read_to_string(vault.join("eat/ramen_nagi.md")).unwrap();
    assert_eq!(
        ramen,
        dry_json["note_files"][0]["markdown"].as_str().unwrap()
    );
    let ninja = fs::read_to_string(vault.join("eat/ninja_sushi.md")).unwrap();
    assert!(ninja.contains("status: liked"), "{ninja}");
    assert_eq!(
        ninja,
        committed_json["note_files"][1]["markdown"]
            .as_str()
            .unwrap()
    );

    let synced = bob_command()
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", &config)
        .env("NO_COLOR", "1")
        .env("BOB_DIR", &vault)
        .args(["albums", "sync", "-d", "-f", "json"])
        .output()
        .expect("albums sync dry-run");
    assert_success(&synced);
    let sync_json = json_output(&synced);
    assert_eq!(sync_json["ok"], true, "{sync_json}");
    assert_eq!(
        sync_json["counts"]["walk_lines"], 0,
        "walk lines stay current: {sync_json}"
    );
    assert_eq!(
        sync_json["albums"][0]["walk"]["state"], "current",
        "{sync_json}"
    );
    assert_eq!(
        sync_json["changed"],
        serde_json::json!([
            "body.md",
            "eat/tracks/status/liked.md",
            "eat/tracks/status/to_try.md"
        ]),
        "only the catalog and stored track projections need refresh: {sync_json}"
    );
}

#[test]
fn capture_record_ref_expands_plus_stem_and_shares_bytes() {
    let temp = TempDir::new("bob-cli-capture-record-ref");
    let config = write_records_config(&temp);
    let vault = temp.path().join("vault");
    write_ninja(&vault);
    let draft = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- complements +ninja_sushi";
    let parsed = capture_parse(&vault, &config, draft);
    assert_success(&parsed);
    let parse_json = json_output(&parsed);
    assert_eq!(parse_json["grammar"], 60);
    let spans = parse_json["spans"].as_array().expect("spans");
    let record_ref = spans
        .iter()
        .find(|span| span["kind"] == "record_ref")
        .expect("record_ref span");
    assert_eq!(record_ref["state"], "resolved");
    assert_eq!(record_ref["key"], "ninja_sushi");
    assert_eq!(record_ref["path"], "eat/ninja_sushi.md");
    assert_eq!(record_ref["title"], "Ninja Sushi");
    let links = parse_json["record"]["links"].as_array().expect("links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["stem"], "ninja_sushi");
    assert_eq!(links[0]["title"], "Ninja Sushi");
    assert_eq!(
        parse_json["record"]["links_copy"],
        "🔗 1 link → Ninja Sushi"
    );

    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("dry-run record ref");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(
        markdown.contains("[[eat/ninja_sushi|Ninja Sushi]]"),
        "{markdown}"
    );
    assert_eq!(dry_json["note_files"][0]["links"][0]["stem"], "ninja_sushi");
    assert_eq!(dry_json["record_note"]["links"][0]["title"], "Ninja Sushi");
    assert_eq!(
        dry_json["record_note"]["links_copy"],
        "🔗 1 link → Ninja Sushi"
    );
    assert_eq!(
        dry_json["note_files"][0]["links_copy"],
        "🔗 1 link → Ninja Sushi"
    );
    let human = capture(&vault, &config, &["--dry-run", draft])
        .output()
        .expect("human dry-run");
    assert_success(&human);
    let stdout = String::from_utf8_lossy(&human.stdout);
    assert!(stdout.contains("🔗 1 link → Ninja Sushi"), "{stdout}");

    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("commit record ref");
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(
        committed_json["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );
    assert_eq!(
        committed_json["record_note"]["links_copy"],
        "🔗 1 link → Ninja Sushi"
    );
    assert_eq!(
        committed_json["note_files"][0]["links_copy"],
        "🔗 1 link → Ninja Sushi"
    );
}

#[test]
fn capture_record_ref_unknown_self_and_in_title_refuse() {
    let temp = TempDir::new("bob-cli-capture-record-ref-refuse");
    let config = write_records_config(&temp);
    let vault = temp.path().join("vault");
    write_ninja(&vault);

    let unknown = capture(
        &vault,
        &config,
        &["-f", "json", "@eat/ninja_sushi\n- see +missing_record"],
    )
    .output()
    .expect("unknown ref");
    assert_ne!(unknown.status.code().unwrap_or(0), 0);
    let unknown_json = json_output(&unknown);
    assert_eq!(unknown_json["code"], "record_ref_unknown");
    assert!(
        !vault.join("eat/ninja_sushi.md").metadata().is_ok()
            || fs::read_to_string(vault.join("eat/ninja_sushi.md")).unwrap()
                == NINJA,
        "unknown ref writes nothing"
    );

    let self_ref = capture(
        &vault,
        &config,
        &["-f", "json", "@eat/ninja_sushi\n- see +ninja_sushi"],
    )
    .output()
    .expect("self ref");
    assert_ne!(self_ref.status.code().unwrap_or(0), 0);
    assert_eq!(json_output(&self_ref)["code"], "record_ref_self");

    let in_title =
        capture(&vault, &config, &["-f", "json", "Ramen +ninja_sushi @eat/"])
            .output()
            .expect("in title");
    assert_ne!(in_title.status.code().unwrap_or(0), 0);
    assert_eq!(json_output(&in_title)["code"], "record_ref_in_title");
}

#[test]
fn capture_record_ref_literals_and_plus_one_stay_prose() {
    let temp = TempDir::new("bob-cli-capture-record-ref-prose");
    let config = write_records_config(&temp);
    let vault = temp.path().join("vault");
    write_ninja(&vault);
    let draft =
        "@eat/ninja_sushi\n- C++ and +1 and a+b and Ctrl+C stay literal";
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("literal plus");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(
        markdown.contains("C++ and +1 and a+b and Ctrl+C stay literal"),
        "{markdown}"
    );
    assert!(
        !markdown.contains("[[eat/ninja"),
        "literals must not expand: {markdown}"
    );
}

#[test]
fn capture_record_keeps_slash_words_as_note_text() {
    let (_temp, vault, config) = complete_fixture();
    let draft = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- Try /fix\n- Split //cash\n- See /usr/bin";

    let parsed = capture_parse(&vault, &config, draft);
    assert_success(&parsed);
    let parsed = json_output(&parsed);
    assert_eq!(parsed["mode"], "record_note", "{parsed}");
    assert!(parsed.get("goto").is_none_or(Value::is_null), "{parsed}");
    assert!(
        parsed["diagnostics"]
            .as_array()
            .is_none_or(|diagnostics| diagnostics.is_empty()),
        "{parsed}"
    );
    assert!(
        !parsed.to_string().contains("record_marker_unsupported"),
        "{parsed}"
    );

    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("dry-run slash words");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    assert_eq!(dry_json["kind"], "record_note");
    assert_eq!(dry_json["relative_target"], "eat/ramen_nagi.md");
    assert!(!vault.join("eat").exists(), "dry-run creates no folder");
    let markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    for text in ["Try /fix", "Split //cash", "See /usr/bin"] {
        assert!(
            markdown.contains(&format!("- *2026-10-07 13:40* — {text}\n")),
            "{text}: {markdown}"
        );
    }

    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("commit slash words");
    assert_success(&committed);
    assert_eq!(
        fs::read_to_string(vault.join("eat/ramen_nagi.md"))
            .expect("read committed record"),
        markdown
    );

    // A real task marker on the same line still refuses the record.
    let marked = draft.replace("Try /fix", "Try /fix %n");
    let refused = capture_parse(&vault, &config, &marked);
    assert_eq!(
        json_output(&refused)["diagnostics"][0]["code"],
        "record_marker_unsupported"
    );
}

#[test]
fn capture_record_ref_stale_target_refuses_on_commit() {
    let temp = TempDir::new("bob-cli-capture-record-ref-stale");
    let config = write_records_config(&temp);
    let vault = temp.path().join("vault");
    write_ninja(&vault);
    let draft = "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- see +ninja_sushi";
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("dry-run before delete");
    assert_success(&dry);
    fs::remove_file(vault.join("eat/ninja_sushi.md")).expect("delete target");
    let committed = capture(&vault, &config, &["-f", "json", draft])
        .output()
        .expect("commit after delete");
    assert_ne!(committed.status.code().unwrap_or(0), 0);
    assert_eq!(json_output(&committed)["code"], "record_ref_unknown");
    assert!(
        !vault.join("eat/ramen_nagi.md").exists(),
        "stale ref writes nothing"
    );
}

fn write_eat_record(vault: &Path, stem: &str, title: &str) {
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write_file(
        &vault.join("eat").join(format!("{stem}.md")),
        &format!(
            "---\ntitle: {title}\ntype: \"[[restaurant]]\"\ncreated: 2025-01-01 12:00\nstatus: liked\ncategory: Test\nlocation: Clark\n---\n## Notes\n- seed.\n"
        ),
    );
}

#[test]
fn capture_record_ref_case_fold_and_digit_leading_resolve() {
    let temp = TempDir::new("bob-cli-capture-record-ref-fold");
    let config = write_records_config(&temp);
    let vault = temp.path().join("vault");
    write_ninja(&vault);
    write_eat_record(&vault, "787_coffee", "787 Coffee");

    let folded = capture(
        &vault,
        &config,
        &[
            "--dry-run",
            "-f",
            "json",
            "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- complements +NINJA_SUSHI",
        ],
    )
    .output()
    .expect("case-fold ref");
    assert_success(&folded);
    let folded_json = json_output(&folded);
    let markdown = folded_json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(
        markdown.contains("[[eat/ninja_sushi|Ninja Sushi]]"),
        "{markdown}"
    );

    let digit = capture(
        &vault,
        &config,
        &[
            "--dry-run",
            "-f",
            "json",
            "@eat/ninja_sushi\n- grab +787_coffee",
        ],
    )
    .output()
    .expect("digit-leading ref");
    assert_success(&digit);
    let digit_json = json_output(&digit);
    let digit_md = digit_json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(
        digit_md.contains("[[eat/787_coffee|787 Coffee]]"),
        "{digit_md}"
    );
}

#[test]
fn capture_record_ref_ambiguous_and_cross_album_refuse() {
    let temp = TempDir::new("bob-cli-capture-record-ref-ambiguous");
    let config = write_records_config(&temp);
    let vault = temp.path().join("vault");
    write_ninja(&vault);
    let eat = vault.join("eat");
    fs::create_dir_all(&eat).expect("eat");
    let upper = eat.join("Alpha.md");
    let lower = eat.join("alpha.md");
    let created_pair = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&upper)
        .is_ok()
        && fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lower)
            .is_ok();
    if created_pair {
        write_file(&upper, "---\ntitle: Alpha\ntype: \"[[restaurant]]\"\nstatus: liked\ncategory: Test\n---\n# Alpha\n");
        write_file(&lower, "---\ntitle: alpha\ntype: \"[[restaurant]]\"\nstatus: liked\ncategory: Test\n---\n# alpha\n");
        let ambiguous = capture(
            &vault,
            &config,
            &["-f", "json", "@eat/ninja_sushi\n- see +ALPHA"],
        )
        .output()
        .expect("ambiguous ref");
        assert_ne!(ambiguous.status.code().unwrap_or(0), 0);
        assert_eq!(json_output(&ambiguous)["code"], "record_ref_ambiguous");
        assert_eq!(
            fs::read_to_string(vault.join("eat/ninja_sushi.md")).unwrap(),
            NINJA,
            "ambiguous ref writes nothing"
        );
    }

    let cross = capture(
        &vault,
        &config,
        &["-f", "json", "@eat/ninja_sushi\n- see +podcasts/show"],
    )
    .output()
    .expect("cross album");
    assert_ne!(cross.status.code().unwrap_or(0), 0);
    assert_eq!(json_output(&cross)["code"], "record_ref_cross_album");
}

#[test]
fn capture_record_ref_mixed_bulk_isolates_task_plus_from_record_plus() {
    let temp = TempDir::new("bob-cli-capture-record-ref-mixed");
    let config = write_records_config(&temp);
    let vault = temp.path().join("vault");
    write_ninja(&vault);
    let draft = "Buy milk C++\n\nRamen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- complements +ninja_sushi";
    let dry = capture(&vault, &config, &["--dry-run", "-f", "json", draft])
        .output()
        .expect("mixed bulk");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let captures = dry_json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2, "{dry_json}");
    assert_eq!(captures[0]["kind"], "task");
    assert_eq!(captures[1]["kind"], "record_note");
    let markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(
        markdown.contains("[[eat/ninja_sushi|Ninja Sushi]]"),
        "{markdown}"
    );
}

#[test]
fn capture_record_ref_update_parent_line_expands() {
    let temp = TempDir::new("bob-cli-capture-record-ref-update-parent");
    let config = write_records_config(&temp);
    let vault = temp.path().join("vault");
    write_ninja(&vault);
    write_eat_record(&vault, "plan_mode", "Plan Mode");
    let dry = capture(
        &vault,
        &config,
        &[
            "--dry-run",
            "-f",
            "json",
            "@eat/ninja_sushi complements +plan_mode",
        ],
    )
    .output()
    .expect("update parent-line ref");
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("markdown");
    assert!(
        markdown.contains("[[eat/plan_mode|Plan Mode]]"),
        "{markdown}"
    );
}

// Agent-signed record notes on capture surfaces (bob-cli-x2.4). The listed
// variable is test-only (`BOB_TEST_AGENT_NAME`), and every test sets or
// removes it explicitly, so results never depend on ambient
// `SASE_AGENT_NAME` in the runner. The signer is qualified with the host
// label, pinned through `HOSTNAME`.

const AGENT_NAME: &str = "research.91.grk";
const SIGNED_NAME: &str = "apollo.research.91.grk";

fn agent_fixture() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let (temp, vault, config) = complete_fixture();
    let mut text = fs::read_to_string(&config).expect("read capture config");
    text.push_str("agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");
    write_file(&config, &text);
    (temp, vault, config)
}

fn signed_capture(
    vault: &Path,
    config: &Path,
    args: &[&str],
    agent: Option<&str>,
) -> Output {
    let mut command = capture(vault, config, args);
    command.env("HOSTNAME", "apollo");
    match agent {
        Some(name) => command.env("BOB_TEST_AGENT_NAME", name),
        None => command.env_remove("BOB_TEST_AGENT_NAME"),
    };
    command.output().expect("run signed capture")
}

const SIGNED_DRAFT: &str = concat!(
    "Ramen Nagi @eat/\n",
    "- status:: liked\n",
    "- category:: Ramen\n",
    "- Spicy broth, like +ninja_sushi\n",
    "  - nested detail\n",
    "- #Evidence\n",
    "  - Cited the original menu"
);

#[test]
fn capture_record_preview_signs_with_configured_agent_and_matches_commit() {
    let (_temp, vault, config) = agent_fixture();
    write_ninja(&vault);
    let dry = signed_capture(
        &vault,
        &config,
        &["--dry-run", "-f", "json", SIGNED_DRAFT],
        Some(AGENT_NAME),
    );
    assert_success(&dry);
    let dry_json = json_output(&dry);
    let markdown = dry_json["note_files"][0]["markdown"]
        .as_str()
        .expect("planned markdown");
    assert!(
        markdown.contains(
            "- *2026-10-07 13:40 · 🤖 apollo.research.91.grk* — Spicy broth, like [[eat/ninja_sushi|Ninja Sushi]]\n  - nested detail\n"
        ),
        "first-level note signed, `+stem` expanded, nested child unsigned:\n{markdown}"
    );
    assert!(
        markdown.contains("## Evidence\n\n- Cited the original menu"),
        "`- #Section` children stay unsigned:\n{markdown}"
    );
    assert_eq!(markdown.matches('🤖').count(), 1, "{markdown}");
    assert_eq!(dry_json["agent"]["name"], SIGNED_NAME);
    assert_eq!(dry_json["agent"]["source"], "BOB_TEST_AGENT_NAME");
    assert_eq!(dry_json["note_files"][0]["links"][0]["stem"], "ninja_sushi");
    assert!(
        !stderr(&dry).contains("signed as"),
        "JSON runs keep stderr quiet:\n{}",
        format_output(&dry)
    );

    let committed = signed_capture(
        &vault,
        &config,
        &["-f", "json", SIGNED_DRAFT],
        Some(AGENT_NAME),
    );
    assert_success(&committed);
    let committed_json = json_output(&committed);
    assert_eq!(committed_json["agent"], dry_json["agent"]);
    assert_eq!(
        committed_json["note_files"][0]["markdown"],
        dry_json["note_files"][0]["markdown"]
    );
    let written = fs::read_to_string(vault.join("eat/ramen_nagi.md"))
        .expect("read committed record");
    assert_eq!(written, markdown, "commit bytes equal dry-run bytes");
}

#[test]
fn capture_record_preview_without_signer_keeps_todays_bytes() {
    let (_temp, vault, config) = agent_fixture();
    let (_plain_temp, plain_vault, plain_config) = complete_fixture();
    let unset = signed_capture(
        &vault,
        &config,
        &["--dry-run", "-f", "json", COMPLETE_RAMEN],
        None,
    );
    assert_success(&unset);
    let unconfigured = capture(
        &plain_vault,
        &plain_config,
        &["--dry-run", "-f", "json", COMPLETE_RAMEN],
    )
    .env("BOB_TEST_AGENT_NAME", AGENT_NAME)
    .output()
    .expect("dry-run without agent config");
    assert_success(&unconfigured);
    for output in [&unset, &unconfigured] {
        let payload = json_output(output);
        let markdown = payload["note_files"][0]["markdown"]
            .as_str()
            .expect("planned markdown");
        assert!(
            markdown.contains("- *2026-10-07 13:40* — Spicy tuna was great.\n"),
            "unsigned lead:\n{markdown}"
        );
        assert!(!markdown.contains('🤖'), "{markdown}");
        assert!(payload.get("agent").is_none(), "agent omitted: {payload}");
        assert!(payload.get("warnings").is_none(), "{payload}");
    }
    assert_eq!(
        json_output(&unset)["note_files"][0]["markdown"],
        json_output(&unconfigured)["note_files"][0]["markdown"],
        "an unset listed variable writes exactly the unconfigured bytes"
    );
}

#[test]
fn capture_batch_touching_two_records_signs_once_with_one_name() {
    let (_temp, vault, config) = agent_fixture();
    let existing = write_ninja(&vault);
    let draft = concat!(
        "Ramen Nagi @eat/\n- status:: liked\n- category:: Ramen\n- First bowl",
        "\n\n",
        "@eat/ninja_sushi\n- Went back, still great\n- 2025-07-03: Lunch",
    );
    let committed = signed_capture(&vault, &config, &[draft], Some(AGENT_NAME));
    assert_success(&committed);
    let signed_lines = stderr(&committed)
        .lines()
        .filter(|line| line.contains("🤖 signed as"))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(
        signed_lines,
        vec!["🤖 signed as apollo.research.91.grk (BOB_TEST_AGENT_NAME)"
            .to_owned()],
        "one stderr line per capture:\n{}",
        format_output(&committed)
    );
    let created = fs::read_to_string(vault.join("eat/ramen_nagi.md"))
        .expect("read created record");
    assert!(
        created.contains(
            "- *2026-10-07 13:40 · 🤖 apollo.research.91.grk* — First bowl\n"
        ),
        "{created}"
    );
    let updated = fs::read_to_string(&existing).expect("read updated record");
    assert!(
        updated.contains(
            "- *2026-10-07 13:40 · 🤖 apollo.research.91.grk* — Went back, still great\n"
        ),
        "{updated}"
    );
    assert!(
        updated.contains(
            "- *2025-07-03 00:00 · 🤖 apollo.research.91.grk* — Lunch\n"
        ),
        "date-colon notes keep their date and gain the signer:\n{updated}"
    );
    assert!(
        updated.contains("- 2025-01-02: First visit.\n"),
        "existing notes are never backfilled:\n{updated}"
    );
}

#[test]
fn capture_keeps_canonical_leads_verbatim_and_reports_no_signer() {
    let (_temp, vault, config) = agent_fixture();
    write_ninja(&vault);
    let draft = concat!(
        "@eat/ninja_sushi\n",
        "- *2025-07-03 18:30* — Dinner\n",
        "- *2025-07-04 12:00 · 🤖 x.y.z* — Lunch",
    );
    let dry = signed_capture(
        &vault,
        &config,
        &["--dry-run", "-f", "json", draft],
        Some(AGENT_NAME),
    );
    assert_success(&dry);
    let payload = json_output(&dry);
    let markdown = payload["note_files"][0]["markdown"]
        .as_str()
        .expect("planned markdown");
    assert!(
        markdown.contains("- *2025-07-03 18:30* — Dinner\n"),
        "{markdown}"
    );
    assert!(
        markdown.contains("- *2025-07-04 12:00 · 🤖 x.y.z* — Lunch\n"),
        "{markdown}"
    );
    assert!(!markdown.contains(AGENT_NAME), "{markdown}");
    assert!(payload.get("agent").is_none(), "nothing signed: {payload}");
}

#[test]
fn capture_invalid_agent_name_warns_without_the_value_and_stays_unsigned() {
    let (_temp, vault, config) = agent_fixture();
    let dry = signed_capture(
        &vault,
        &config,
        &["--dry-run", "-f", "json", COMPLETE_RAMEN],
        Some("has space"),
    );
    assert_success(&dry);
    let payload = json_output(&dry);
    let markdown = payload["note_files"][0]["markdown"]
        .as_str()
        .expect("planned markdown");
    assert!(
        markdown.contains("- *2026-10-07 13:40* — Spicy tuna was great.\n"),
        "{markdown}"
    );
    assert!(payload.get("agent").is_none(), "{payload}");
    let warnings = payload["warnings"].as_array().expect("warnings");
    let warning = warnings
        .iter()
        .find(|warning| warning["code"] == "agent_name_invalid")
        .unwrap_or_else(|| panic!("agent_name_invalid warning: {payload}"));
    let message = warning["message"].as_str().expect("message");
    assert!(message.contains("BOB_TEST_AGENT_NAME"), "{message}");
    assert!(!message.contains("has space"), "{message}");
}

#[test]
fn capture_task_draft_with_signer_set_reports_no_agent() {
    let (_temp, vault, config) = agent_fixture();
    let output = signed_capture(
        &vault,
        &config,
        &["--dry-run", "-f", "json", "Buy milk"],
        Some(AGENT_NAME),
    );
    assert_success(&output);
    let payload = json_output(&output);
    assert!(payload.get("agent").is_none(), "{payload}");
    assert!(
        !stdout(&output).contains('🤖'),
        "{}",
        format_output(&output)
    );
}
