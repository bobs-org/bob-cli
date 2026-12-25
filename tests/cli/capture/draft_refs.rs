//! Same-capture draft-local references (`&-`, `&^id` and the `*` / `~`
//! / `~~` forms): `capture-parse` JSON, wired `bob capture` edges,
//! and standalone trailing `^id` naming (grammar 53).

use crate::support::*;
use std::fs;

const NOW: &str = "2026-12-21 10:00:00";

fn setup() -> (TempDir, std::path::PathBuf) {
    let temp = TempDir::new("bob-cli-capture-draft-refs");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("bob.md"), "# Bob\n");
    write_blocked_tasks_settings(&vault);
    describe_relation_labels(&vault, &["starts after"]);
    (temp, vault)
}

fn read_bob(vault: &std::path::Path) -> String {
    fs::read_to_string(vault.join("bob.md")).expect("read bob")
}

/// Run a draft and an explicit-locator control in two fresh vaults,
/// then prove the committed files are byte-identical.
fn assert_oracle(draft: &str, control: &str) {
    let (_temp_a, vault_a) = setup();
    let output_a = capture_output(&vault_a, draft);
    let json_a: serde_json::Value = serde_json::from_str(
        stdout(&output_a).trim(),
    )
    .unwrap_or_else(|error| {
        panic!(
            "draft stdout should be JSON: {error}\n{}",
            format_output(&output_a)
        )
    });
    assert_eq!(json_a["ok"], true, "{json_a}");

    let (_temp_b, vault_b) = setup();
    let output_b = capture_output(&vault_b, control);
    let json_b: serde_json::Value = serde_json::from_str(
        stdout(&output_b).trim(),
    )
    .unwrap_or_else(|error| {
        panic!(
            "control stdout should be JSON: {error}\n{}",
            format_output(&output_b)
        )
    });
    assert_eq!(json_b["ok"], true, "{json_b}");

    assert_eq!(
        read_bob(&vault_a),
        read_bob(&vault_b),
        "draft spelling must commit byte-identical files to its explicit-locator control"
    );
}

fn parse_json(draft: &str) -> serde_json::Value {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .output()
        .expect("run bob capture-parse json");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

fn diagnostic_codes(json: &serde_json::Value) -> Vec<String> {
    json["diagnostics"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|diagnostic| {
            diagnostic["code"].as_str().map(str::to_string)
        })
        .collect()
}

fn capture_output(
    vault: &std::path::Path,
    draft: &str,
) -> std::process::Output {
    bob_command()
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .output()
        .expect("run bob capture")
}

fn capture_output_with_day(
    vault: &std::path::Path,
    day: &std::path::Path,
    draft: &str,
) -> std::process::Output {
    bob_command()
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .env("BOB_DAY_FILE", day)
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .output()
        .expect("run bob capture")
}

fn write_day(vault: &std::path::Path) -> std::path::PathBuf {
    let day = vault.join("day.md");
    write_file(&day, "## Pomodoros\n- [ ] (1000-1030) Work\n");
    day
}

fn capture_json(vault: &std::path::Path, draft: &str) -> serde_json::Value {
    let output = capture_output(vault, draft);
    serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
        panic!("stdout should be JSON: {error}\n{}", format_output(&output))
    })
}

#[test]
fn parse_reports_anchor_draft_ref_json() {
    let json = parse_json("@bob\n- A &^b\n- B ^b\n");
    assert_eq!(json["ok"], true);
    assert_eq!(json["grammar"], 63);
    let items = json["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    let dependencies =
        items[0]["dependencies"].as_array().expect("dependencies");
    assert_eq!(dependencies.len(), 1);
    let entry = &dependencies[0];
    assert_eq!(entry["raw"], "&^b");
    assert!(entry.get("note").is_none(), "{entry}");
    assert!(entry.get("block_id").is_none(), "{entry}");
    assert_eq!(
        entry["draft_ref"],
        serde_json::json!({
            "kind": "anchor",
            "block_id": "b",
        })
    );
    assert_eq!(entry["resolved_item"], 1);
    assert_eq!(entry["resolved_text"], "B");
    assert_eq!(
        entry["resolved_span"],
        serde_json::json!({ "start": 18, "end": 19 })
    );
    let spans = json["spans"].as_array().expect("spans");
    assert!(
        spans.iter().any(|span| span["kind"] == "draft_ref"
            && span["start"] == 10
            && span["end"] == 12),
        "{spans:?}"
    );
}

#[test]
fn parse_reports_previous_draft_ref_json() {
    let json = parse_json("@bob\n- A\n- B &-\n");
    let items = json["items"].as_array().expect("items");
    let dependencies =
        items[1]["dependencies"].as_array().expect("dependencies");
    assert_eq!(dependencies.len(), 1);
    let entry = &dependencies[0];
    assert_eq!(
        entry["draft_ref"],
        serde_json::json!({ "kind": "previous" })
    );
    assert_eq!(entry["resolved_item"], 0);
    assert_eq!(entry["resolved_text"], "A");
    assert!(entry.get("resolved_span").is_some(), "{entry}");
}

#[test]
fn parse_reports_draft_refusals() {
    for (draft, code) in [
        ("@bob\n- A &-\n", "local_ref_no_previous"),
        ("@bob\n- A &^nope\n", "local_ref_unknown"),
        ("@bob\n- A &^me ^me\n", "local_ref_self"),
        ("@bob\n- A &^b ^a\n- B &^a ^b\n", "local_dependency_cycle"),
        (
            "@@bob\nFirst ^d\n\nSecond ^d\n",
            "duplicate_capture_block_id",
        ),
        ("x\n\nB &-\n", "local_ref_not_a_task"),
    ] {
        let json = parse_json(draft);
        let codes = diagnostic_codes(&json);
        assert!(codes.contains(&code.to_string()), "{draft:?}: {codes:?}");
    }
}

#[test]
fn parse_colon_shorthand_rewrites_to_draft_id() {
    let json = parse_json("@bob\n- A &:x\n\n- B ^x\n");
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics");
    let invalid = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "invalid_dependency")
        .expect("invalid_dependency");
    assert_eq!(invalid["rewrite"]["replacement"], "&^x", "{invalid}");

    let json = parse_json("@bob\n- A &:x\n");
    let diagnostics = json["diagnostics"].as_array().expect("diagnostics");
    assert!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["code"] == "invalid_dependency")
            .all(|diagnostic| diagnostic.get("rewrite").is_none()),
        "{diagnostics:?}"
    );
}

#[test]
fn capture_forward_anchor_matches_explicit_locators() {
    assert_oracle(
        "@bob\n- Ship &^impl\n- Implement ^impl",
        "@bob\n- Ship ^ship\n- Implement ^impl *bob:ship",
    );
}

#[test]
fn capture_refuses_previous_on_first_item() {
    let (_temp, vault) = setup();
    let json = capture_json(&vault, "@bob\n- A &-\n");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "local_ref_no_previous", "{json}");
}

#[test]
fn capture_template_row_previous_refuses() {
    let (_temp, vault) = setup();
    let json = capture_json(&vault, "A {0} &- %t\n\none\n");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "local_ref_no_previous", "{json}");
}

#[test]
fn capture_standalone_caret_id_writes_block_id() {
    let (_temp, vault) = setup();
    let json = capture_json(&vault, "@@bob\nSketch the panel ^sketch\n");
    assert_eq!(json["ok"], true, "{json}");
    let body = fs::read_to_string(vault.join("bob.md")).expect("read bob");
    assert!(body.contains("^sketch"), "{body}");

    let json = capture_json(&vault, "@@bob\nSketch ^prj\n");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "invalid_project_task_id", "{json}");
}

#[test]
fn capture_backward_chain_matches_explicit_locators() {
    assert_oracle(
        "@bob\n- Design the parser\n- Implement the parser &-\n- Write conformance tests &-",
        "@bob\n- Design the parser ^design-parser\n- Implement the parser &bob:design-parser\n- Write conformance tests &bob:implement-parser",
    );
}

#[test]
fn capture_backward_anchors_match_explicit_locators() {
    assert_oracle(
        "@bob\n- Later ^later\n- Sooner &^later",
        "@bob\n- Later ^later\n- Sooner &bob:later",
    );
}

#[test]
fn capture_backward_star_matches_explicit_locators() {
    assert_oracle(
        "@bob\n- Ship\n- Announce *-",
        "@bob\n- Ship ^ship\n- Announce *bob:ship",
    );
    assert_oracle(
        "@bob\n- Early ^early\n- Late *^early",
        "@bob\n- Early ^early\n- Late *bob:early",
    );
}

#[test]
fn capture_backward_relations_match_explicit_locators() {
    assert_oracle(
        "@bob\n- Alpha\n- Beta ~-",
        "@bob\n- Alpha ^alpha\n- Beta ~bob:alpha",
    );
    assert_oracle(
        "@bob\n- Alpha ^alpha\n- Beta ~^alpha",
        "@bob\n- Alpha ^alpha\n- Beta ~bob:alpha",
    );
    assert_oracle(
        "@bob\n- Alpha\n- Beta ~~-",
        "@bob\n- Alpha ^alpha\n- Beta ~~bob:alpha",
    );
    assert_oracle(
        "@bob\n- Alpha ^alpha\n- Beta ~~^alpha",
        "@bob\n- Alpha ^alpha\n- Beta ~~bob:alpha",
    );
}

#[test]
fn capture_forward_star_and_relations_match_explicit_locators() {
    assert_oracle(
        "@bob\n- Blocker *^later\n- Later ^later",
        "@bob\n- Blocker ^blocker\n- Later ^later &bob:blocker",
    );
    assert_oracle(
        "@bob\n- Alpha ~^beta\n- Beta ^beta",
        "@bob\n- Alpha ^alpha\n- Beta ^beta ~~bob:alpha",
    );
    assert_oracle(
        "@bob\n- Alpha ~~^beta\n- Beta ^beta",
        "@bob\n- Alpha ^alpha\n- Beta ^beta ~bob:alpha",
    );
}

#[test]
fn capture_forward_colon_id_stays_unlinked() {
    let (_temp, vault) = setup();
    let day = write_day(&vault);
    let output = capture_output_with_day(
        &vault,
        &day,
        "@bob\n- Next work :next &^ready\n- Ready work ^ready",
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&output).trim())
        .unwrap_or_else(|error| {
            panic!("stdout should be JSON: {error}\n{}", format_output(&output))
        });
    assert_eq!(json["ok"], true, "{json}");
    let captures = json["captures"].as_array().expect("captures");
    let next = captures
        .iter()
        .find(|item| item["block_id"] == "next")
        .expect(":next capture");
    assert!(
        next["link_guard"]["reasons"]
            .as_array()
            .is_some_and(|reasons| reasons
                .iter()
                .any(|reason| reason == "local_dependency")),
        "{next}"
    );
    assert!(next.get("pomodoro_link_destination").is_none(), "{next}");
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        !day_after.contains("[[bob#^next]]"),
        "forward-blocked :id must not write a Task Link:\n{day_after}"
    );
    assert!(
        day_after.contains("Work"),
        "the Pomodoro entry must remain:\n{day_after}"
    );
    let bob = read_bob(&vault);
    assert!(
        bob.contains("- [*] #task Ready work"),
        "the Ready prerequisite rises to Next:\n{bob}"
    );
}

#[test]
fn capture_forward_star_onto_later_colon_id() {
    let (_temp, vault) = setup();
    let day = write_day(&vault);
    let output = capture_output_with_day(
        &vault,
        &day,
        "@bob\n- Blocker *^next\n- Next work :next",
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&output).trim())
        .unwrap_or_else(|error| {
            panic!("stdout should be JSON: {error}\n{}", format_output(&output))
        });
    assert_eq!(json["ok"], true, "{json}");
    let captures = json["captures"].as_array().expect("captures");
    let next = captures
        .iter()
        .find(|item| item["block_id"] == "next")
        .expect(":next capture");
    assert!(
        next["link_guard"]["reasons"]
            .as_array()
            .is_some_and(|reasons| reasons
                .iter()
                .any(|reason| reason == "local_dependency")),
        "{next}"
    );
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(
        !day_after.contains("[[bob#^next]]"),
        "forward * onto :id must not write a Task Link:\n{day_after}"
    );
    let bob = read_bob(&vault);
    assert!(bob.contains("DEPENDS ON"), "{bob}");
}

#[test]
fn capture_forward_cycle_refuses_before_any_write() {
    let (_temp, vault) = setup();
    let before = read_bob(&vault);
    let json = capture_json(&vault, "@bob\n- A &^b\n- B ^b &-\n");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "local_dependency_cycle", "{json}");
    assert_eq!(
        read_bob(&vault),
        before,
        "a refused capture must not touch the vault"
    );
}

#[test]
fn capture_backward_cycle_refuses_before_any_write() {
    let (_temp, vault) = setup();
    let before = read_bob(&vault);
    let json = capture_json(&vault, "@bob\n- A ^a &^b\n- B ^b &^a\n");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["code"], "local_dependency_cycle", "{json}");
    assert_eq!(
        read_bob(&vault),
        before,
        "a refused capture must not touch the vault"
    );
}

#[test]
fn capture_backward_edges_report_in_draft_json() {
    let (_temp, vault) = setup();
    let json =
        capture_json(&vault, "@bob\n- Design\n- Implement &-\n- Document ~-");
    assert_eq!(json["ok"], true, "{json}");
    let captures = json["captures"].as_array().expect("captures");
    // The previous-token target mints its `^id` at birth and reports
    // it beside its destination.
    let first_line = captures[0]["task_line"].as_str().unwrap_or_default();
    assert!(first_line.contains("^design"), "{first_line}");
    // The `&-` dependent reports its prerequisite as this capture.
    let prereqs = captures[1]["dependency_update"]["prerequisites"]
        .as_array()
        .expect("prerequisites");
    assert_eq!(prereqs.len(), 1, "{prereqs:?}");
    assert_eq!(prereqs[0]["in_draft"], true, "{prereqs:?}");
    assert_eq!(prereqs[0]["draft_item"], 0, "{prereqs:?}");
    // The `~-` relation reports its related task as this capture.
    let updates = captures[2]["relation_updates"]
        .as_array()
        .expect("relation_updates");
    assert_eq!(updates.len(), 1, "{updates:?}");
    assert_eq!(updates[0]["in_draft"], true, "{updates:?}");
    assert_eq!(updates[0]["draft_item"], 1, "{updates:?}");
}

#[test]
fn capture_backward_edges_preview_this_capture() {
    let (_temp, vault) = setup();
    let output = bob_command()
        .env("BOB_NOW", NOW)
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--")
        .arg("@bob\n- Design\n- Implement &-")
        .output()
        .expect("run bob capture dry-run");
    assert_success(&output);
    let human = stdout(&output);
    assert!(
        human.contains("· this capture"),
        "human preview names the draft row:\n{human}"
    );
}

/// `bob capture` on a vault whose config knows types and priorities.
fn configured_capture(
    vault: &std::path::Path,
    draft: &str,
    format: &str,
) -> std::process::Output {
    let config = vault.join("../config.yml");
    super::priority::write_priority_config(&config);
    let text = fs::read_to_string(&config).expect("read config");
    write_file(&config, &format!("{text}types:\n  BUG: red\n"));
    bob_command()
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .env("BOB_CONFIG_FILE", &config)
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg(format)
        .arg("--")
        .arg(draft)
        .output()
        .expect("run bob capture")
}

#[test]
fn a_standalone_id_names_the_task_beside_its_markers() {
    for (task, id) in [
        (
            "Ship Mac Capture draft picker ^mac ~-|\"starts after\"",
            "mac",
        ),
        ("Go ^go ~bob:milk", "go"),
        ("Go &bob:milk ^go", "go"),
        ("Go ^go\n- Child\n- Other", "go"),
        ("Go ^go %p1", "go"),
        ("Go ^go #bug", "go"),
        ("Go %p1 ^go #bug", "go"),
    ] {
        let draft = format!("Earlier\n\n{task}");
        let parsed = parse_json(&draft);
        assert_eq!(parsed["items"][1]["block_id"], id, "{task:?}");

        let (_temp, vault) = setup();
        write_file(&vault.join("bob.md"), "# Bob\n\n- [ ] #task Milk ^milk\n");
        let output = configured_capture(&vault, &draft, "json");
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim()).expect("JSON");
        assert_eq!(json["ok"], true, "{task:?}: {json}");
        let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
            .expect("read the inbox");
        let title = task.split(" ^").next().unwrap_or(task);
        let title = title.split([' ', '&']).next().expect("title");
        let line = inbox
            .lines()
            .find(|line| line.contains(&format!("#task {title}")))
            .unwrap_or_else(|| panic!("{task:?} in\n{inbox}"));
        assert!(line.ends_with(&format!(" ^{id}")), "{task:?}: {line}");
        assert_eq!(line.matches('^').count(), 1, "{task:?}: {line}");
        let reported = json.to_string();
        assert!(!reported.contains(&format!("{id}-2")), "{reported}");
    }
}

#[test]
fn a_refused_edge_of_an_existing_task_changes_no_file() {
    // `^wait` waits on `^milk` in the vault.
    let bob = "# Bob\n\n- [ ] #task Milk ^milk\n- [?] #task Wait ^wait\n\
               \t- ⛓️ **DEPENDS ON:** [[#^milk]]\n";
    for (draft, code) in [
        ("@bob+wait a note\n\n@bob+milk &-", None),
        ("@bob+milk &^new\n\nNew @bob^new &bob:wait", None),
        (
            "@bob+milk @bob+wait &^new\n\nNew @bob^new",
            Some("local_ref_unproven"),
        ),
        (
            "@bob+milk @bob+wait\n\nNew @bob &-",
            Some("local_ref_ambiguous_previous"),
        ),
        ("Go ^prj ~bob:milk", Some("invalid_project_task_id")),
    ] {
        let (_temp, vault) = setup();
        write_file(&vault.join("bob.md"), bob);
        let json = capture_json(&vault, draft);
        assert_eq!(json["ok"], false, "{draft:?}: {json}");
        assert_eq!(json["code"].as_str(), code, "{draft:?}: {json}");
        assert_eq!(read_bob(&vault), bob, "{draft:?}");
        assert!(!vault.join("mac_inbox.md").exists(), "{draft:?}");
    }
}

#[test]
fn the_terminal_says_when_a_blocked_task_is_in_this_capture() {
    for (draft, line) in [
        (
            "@bob\n- A\n- B *-",
            "🧱 blocks \"A\" · this capture  [ ] → [?] Blocked",
        ),
        (
            "@bob\n- B *bob:milk",
            "🧱 blocks \"Milk\"  bob.md ^milk  [ ] → [?] Blocked",
        ),
    ] {
        let (_temp, vault) = setup();
        write_file(&vault.join("bob.md"), "# Bob\n\n- [ ] #task Milk ^milk\n");
        let output = configured_capture(&vault, draft, "human");
        assert_success(&output);
        assert!(stdout(&output).contains(line), "{}", stdout(&output));
    }
}

#[test]
fn an_existing_owners_card_shows_the_status_it_ends_with() {
    for (draft, line) in [
        ("@bob+milk &^new\n\nNew @bob^new", "[ ] → [?]  Milk  ^milk"),
        (
            "@bob+milk a note &^new\n\nNew @bob^new",
            "under [ ] → [?] Milk  ^milk",
        ),
    ] {
        let (_temp, vault) = setup();
        write_file(&vault.join("bob.md"), "# Bob\n\n- [ ] #task Milk ^milk\n");
        let output = configured_capture(&vault, draft, "human");
        assert_success(&output);
        assert!(stdout(&output).contains(line), "{}", stdout(&output));
    }
}
