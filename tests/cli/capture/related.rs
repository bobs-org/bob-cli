//! Draft-mode `bob capture-related` contract goldens and gates.

use crate::support::*;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

const GOLDEN_ROOT: &str = "/Users/test/bob";
const PINNED_NOW: &str = "2026-10-20 12:00:00";

fn write_related_vault(vault: &Path) {
    write_file(
        &vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{
          "globalFilter": "#task",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Todo","type":"TODO"},
              {"symbol":"x","name":"Done","type":"DONE"},
              {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
              {"symbol":"-","name":"Canceled","type":"CANCELLED"}
            ],
            "customStatuses": [
              {"symbol":"*","name":"Next","type":"ON_HOLD"},
              {"symbol":"?","name":"Blocked","type":"ON_HOLD"}
            ]
          }
        }"##,
    );
    write_file(
        &vault.join("dev.md"),
        concat!(
            "---\n",
            "type: [[area]]\n",
            "---\n",
            "- [ ] #task Install new UPS battery ^ups\n",
            "- [ ] #task Order a replacement UPS battery ^ups-order\n",
            "- [?] #task Replace server UPS battery this weekend\n",
            "- [/] #task Validate JSON output for capture related command ^json-output\n",
            "- [ ] #task Use `openssl` command safely ^openssl\n",
            "- [ ] #task Read `%d` reference notes ^percent-reference\n",
            "- [x] #task Retire old printer from office [completion:: 2026-10-19] ^closed-printer\n",
        ),
    );
    write_file(
        &vault.join("health.md"),
        concat!(
            "---\n",
            "type: [[area]]\n",
            "---\n",
            "- [ ] #task Install new UPS battery ^ups-health\n",
            "- [ ] #task Install new UPS battery the ^ups-lab\n",
            "- [ ] #task Replace old UPS battery before winter ^ups-winter\n",
        ),
    );
    write_file(
        &vault.join("ship.md"),
        concat!(
            "---\n",
            "type: [[project]]\n",
            "status: wip\n",
            "---\n",
            "- [ ] #task Install new UPS battery ^prj\n",
        ),
    );
}

fn related_json(vault: &Path, draft: &str, extra: &[&str]) -> Value {
    let mut command = bob_command();
    command
        .arg("capture-related")
        .arg("--bob-dir")
        .arg(vault)
        .arg("--format")
        .arg("json");
    for arg in extra {
        command.arg(arg);
    }
    let output = command
        .env("BOB_NOW", PINNED_NOW)
        .arg("--")
        .arg(draft)
        .output()
        .expect("run bob capture-related draft mode");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("related draft JSON")
}

fn capture_parse_json(draft: &str) -> Value {
    let output = bob_command()
        .arg("capture-parse")
        .arg("--format")
        .arg("json")
        .arg("--")
        .arg(draft)
        .output()
        .expect("run bob capture-parse for an action splice");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

fn splice_at(draft: &str, at: usize, insertion: &str) -> String {
    format!("{}{}{}", &draft[..at], insertion, &draft[at..])
}

fn replace_span(
    draft: &str,
    start: usize,
    end: usize,
    replacement: &str,
) -> String {
    format!("{}{}{}", &draft[..start], replacement, &draft[end..])
}

fn normalize(value: Value, vault: &Path) -> Value {
    let vault = vault.to_string_lossy().to_string();
    fn walk(value: Value, vault: &str) -> Value {
        match value {
            Value::String(text) => {
                Value::String(text.replace(vault, GOLDEN_ROOT))
            }
            Value::Array(items) => Value::Array(
                items.into_iter().map(|item| walk(item, vault)).collect(),
            ),
            Value::Object(map) => Value::Object(
                map.into_iter()
                    .map(|(key, item)| (key, walk(item, vault)))
                    .collect(),
            ),
            scalar => scalar,
        }
    }
    walk(value, &vault)
}

fn check_golden(name: &str, value: Value, vault: &Path) {
    let value = normalize(value, vault);
    let pretty = format!(
        "{}\n",
        serde_json::to_string_pretty(&value).expect("pretty JSON")
    );
    let golden = fixture(&format!("capture_related/{name}.json"));
    if std::env::var("BOB_UPDATE_GOLDENS").is_ok() {
        fs::create_dir_all(golden.parent().expect("golden parent"))
            .expect("create golden dir");
        fs::write(&golden, &pretty).expect("write related golden");
        return;
    }
    let expected = fs::read_to_string(&golden).expect("read related golden");
    assert_eq!(pretty, expected, "capture-related golden {name} changed");
}

fn fixture_vault(temp: &TempDir) -> PathBuf {
    let vault = temp.path().join("bob");
    write_related_vault(&vault);
    vault
}

#[test]
fn recapture_contract_golden_includes_actions_defaults_and_cross_note_matches()
{
    let temp = TempDir::new("bob-cli-capture-related-recapture");
    let vault = fixture_vault(&temp);
    let result = related_json(&vault, "Install new UPS battery @dev", &[]);
    let item = &result["items"][0];
    assert_eq!(item["index"], 0);
    assert_eq!(item["mode"], "task");
    assert_eq!(item["matches"][0]["band"], "same_title");
    assert_eq!(item["matches"][0]["default_action"], "discard");
    assert_eq!(item["matches"][0]["actions"][0], "relate", "{result}");
    assert!(item["matches"][0].get("score").is_none());
    assert!(item["matches"].as_array().unwrap().iter().any(|row| {
        row["note_path"] == "health.md" && row["band"] == "same_title"
    }));
    let draft = "Install new UPS battery @dev";
    let first = &item["matches"][0];
    let marker_at = item["marker_at"].as_u64().unwrap() as usize;
    let replacements = &first["replacements"];
    for (action, field) in [
        ("relate", "relation_to"),
        ("needs", "dependency"),
        ("blocks", "blocked_task"),
    ] {
        assert!(first["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == action));
        let edited = splice_at(
            draft,
            marker_at,
            &format!(" {}", replacements[field].as_str().unwrap()),
        );
        let parsed = capture_parse_json(&edited);
        assert_eq!(parsed["mode"], "task", "{action}: {parsed}");
        assert_eq!(
            parsed["diagnostics"],
            serde_json::json!([]),
            "{action}: {parsed}"
        );
    }
    assert!(first["actions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "note"));
    let route_range = item["route_range"].as_object().unwrap();
    let edited = replace_span(
        draft,
        route_range["start"].as_u64().unwrap() as usize,
        route_range["end"].as_u64().unwrap() as usize,
        replacements["parent"].as_str().unwrap(),
    );
    let parsed = capture_parse_json(&edited);
    assert_eq!(parsed["mode"], "sub_bullet", "note: {parsed}");
    assert_eq!(
        parsed["diagnostics"],
        serde_json::json!([]),
        "note: {parsed}"
    );
    check_golden("recapture", result, &vault);
}

#[test]
fn draft_gates_short_titles_templates_and_noncreating_items_before_vault_io() {
    let temp = TempDir::new("bob-cli-capture-related-gates");
    let vault = fixture_vault(&temp);
    let short = related_json(&vault, "Milk @dev", &[]);
    assert_eq!(short["items"][0]["matches"], serde_json::json!([]));
    check_golden("short", short, &vault);

    let missing = temp.path().join("does-not-exist");
    let noncreating =
        related_json(&missing, "Remember a thought @dev#Ideas", &[]);
    assert_eq!(noncreating["items"], serde_json::json!([]));
    assert_eq!(noncreating["warnings"], serde_json::json!([]));
    check_golden("noncreating", noncreating, &missing);

    let template = related_json(&missing, "- [ ] #task {title} %t", &[]);
    assert_eq!(template["items"], serde_json::json!([]));
    assert_eq!(template["warnings"], serde_json::json!([]));
    check_golden("template", template, &missing);
}

#[test]
fn bulk_draft_anchors_dedupe_linked_tasks_and_project_modes() {
    let temp = TempDir::new("bob-cli-capture-related-bulk");
    let vault = fixture_vault(&temp);
    let draft = concat!(
        "Install new UPS battery @dev\n\n",
        "Order a replacement UPS battery @dev\n\n",
        "Read `unique-inline-code` safely @dev\n\n",
        "Project heading to check @ship^generated-plan@\n\n",
        "Start Pomodoro task title @dev:new-pomodoro-task",
    );
    let result = related_json(&vault, draft, &[]);
    let items = result["items"].as_array().unwrap();
    assert_eq!(items.len(), 5);
    assert_eq!(items[3]["mode"], "project_note");
    assert_eq!(items[4]["mode"], "pomodoro_task");
    assert_eq!(items[0]["range"]["start"], 0);
    assert_eq!(items[0]["discard_range"]["start"], 0);
    assert_eq!(
        items[1]["discard_range"]["start"],
        items[1]["range"]["start"]
    );
    assert_eq!(items[4]["discard_range"]["end"], draft.len());
    for item in items {
        let start = item["range"]["start"].as_u64().unwrap() as usize;
        let end = item["range"]["end"].as_u64().unwrap() as usize;
        let marker_at = item["marker_at"].as_u64().unwrap() as usize;
        assert!(draft.is_char_boundary(start) && draft.is_char_boundary(end));
        assert!(draft.is_char_boundary(marker_at));
        assert!(start <= marker_at && marker_at <= end);
    }
    assert!(items
        .iter()
        .flat_map(|item| item["matches"].as_array().unwrap())
        .any(|row| {
            row["band"] == "same_title" && row["kind"] == "project"
        }));
    assert!(
        items
            .iter()
            .flat_map(|item| item["matches"].as_array().unwrap())
            .any(|row| {
                row["band"] == "possible_duplicate"
                    && row["default_action"] == "note"
                    && row["replacements"]["parent"].is_string()
            }),
        "{result}"
    );
    assert!(result["items"].as_array().unwrap().iter().all(|item| {
        item["matches"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row.get("score").is_none())
    }));
    check_golden("bulk", result, &vault);
}

#[test]
fn list_items_use_header_and_bullet_anchors_without_emptying_the_list() {
    let temp = TempDir::new("bob-cli-capture-related-list-anchors");
    let vault = fixture_vault(&temp);
    let draft = "@dev\n- Install new UPS battery\n- Another task";
    let result = related_json(&vault, draft, &[]);
    let items = result["items"].as_array().expect("draft items");
    assert_eq!(items.len(), 2);

    let first = &items[0];
    let route_start = draft.find("@dev").expect("route");
    assert_eq!(
        first["route_range"],
        serde_json::json!({"start": route_start, "end": route_start + 4})
    );
    let bullet_start = draft.find("- Install").expect("bullet");
    let bullet_end = draft.find("\n- Another").expect("next bullet");
    assert_eq!(first["marker_at"], bullet_end);
    assert_eq!(first["discard_range"]["start"], bullet_start);
    assert!(!first["matches"].as_array().unwrap().is_empty());
    for row in first["matches"].as_array().unwrap() {
        assert!(!row["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| action == "note"));
    }

    let single = "@dev\n- Install new UPS battery\n  - battery check";
    let one = related_json(&vault, single, &[]);
    assert_eq!(one["items"].as_array().unwrap().len(), 1);
    assert_eq!(one["items"][0]["discard_range"]["start"], 0);
    assert_eq!(one["items"][0]["discard_range"]["end"], single.len());
}

#[test]
fn list_discard_ranges_keep_headers_intact() {
    // Discarding one bullet must never remove another list's header.
    // Cover first/middle/last, sole lists before/after ordinary items or
    // another list, adjacent headers, blank separators, nested children,
    // and CRLF. After applying the actual edit, the survivors keep their
    // bodies, routes, and list counts, and per-bullet note actions stay
    // suppressed.
    fn apply_discard(draft: &str, range: &Value) -> String {
        let start = range["start"].as_u64().unwrap() as usize;
        let end = range["end"].as_u64().unwrap() as usize;
        assert!(draft.is_char_boundary(start) && draft.is_char_boundary(end));
        assert!(start <= end, "discard range must not invert: {range}");
        format!("{}{}", &draft[..start], &draft[end..])
    }

    fn item_for<'a>(
        items: &'a [Value],
        needle: &str,
        draft: &str,
    ) -> &'a Value {
        items
            .iter()
            .find(|item| {
                let start = item["range"]["start"].as_u64().unwrap() as usize;
                let end = item["range"]["end"].as_u64().unwrap() as usize;
                draft[start..end].contains(needle)
            })
            .unwrap_or_else(|| {
                panic!("no item contains {needle:?} in {draft:?}")
            })
    }

    fn check_no_note_actions(items: &[Value]) {
        for item in items {
            for row in item["matches"].as_array().unwrap() {
                assert!(
                    !row["actions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|a| a == "note"),
                    "per-bullet note actions stay suppressed: {row}"
                );
            }
        }
    }

    let temp = TempDir::new("bob-cli-capture-related-list-discard");
    let vault = fixture_vault(&temp);

    // The plan's reproduction: discarding the last bullet of one list
    // before another list must keep the next header.
    let draft = "@dev\n- Keep\n- Duplicate\n@cash\n- Cash task";
    let result = related_json(&vault, draft, &[]);
    let items = result["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 3);
    check_no_note_actions(&items);
    let dup = item_for(&items, "Duplicate", draft);
    let edited = apply_discard(draft, &dup["discard_range"]);
    assert_eq!(edited, "@dev\n- Keep\n@cash\n- Cash task");
    let reparsed = capture_parse_json(&edited);
    let reparsed_items = reparsed["items"].as_array().unwrap();
    assert_eq!(reparsed_items.len(), 2);
    assert_eq!(reparsed_items[0]["body"], "Keep");
    assert_eq!(reparsed_items[0]["route"], "dev");
    assert_eq!(reparsed_items[0]["list"]["count"], 1);
    assert_eq!(reparsed_items[1]["body"], "Cash task");
    assert_eq!(reparsed_items[1]["route"], "cash");
    assert_eq!(reparsed_items[1]["list"]["count"], 1);

    // First bullet of a multi-bullet list.
    let draft = "@dev\n- Keep\n- Duplicate\n- Third";
    let result = related_json(&vault, draft, &[]);
    let items = result["items"].as_array().unwrap().clone();
    let first = item_for(&items, "Keep", draft);
    let edited = apply_discard(draft, &first["discard_range"]);
    assert_eq!(edited, "@dev\n- Duplicate\n- Third");
    let reparsed = capture_parse_json(&edited);
    assert_eq!(reparsed["items"].as_array().unwrap().len(), 2);
    assert_eq!(reparsed["items"][0]["body"], "Duplicate");

    // Middle bullet.
    let draft = "@dev\n- Keep\n- Duplicate\n- Third";
    let result = related_json(&vault, draft, &[]);
    let items = result["items"].as_array().unwrap().clone();
    let mid = item_for(&items, "Duplicate", draft);
    let edited = apply_discard(draft, &mid["discard_range"]);
    assert_eq!(edited, "@dev\n- Keep\n- Third");
    let reparsed = capture_parse_json(&edited);
    let bodies: Vec<_> = reparsed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["body"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(bodies, vec!["Keep", "Third"]);

    // Last bullet of a list before another list (same as repro, plus blank separator variant).
    for draft in [
        "@dev\n- Keep\n- Duplicate\n@cash\n- Cash task",
        "@dev\n- Keep\n- Duplicate\n\n@cash\n- Cash task",
    ] {
        let result = related_json(&vault, draft, &[]);
        let items = result["items"].as_array().unwrap().clone();
        let dup = item_for(&items, "Duplicate", draft);
        let edited = apply_discard(draft, &dup["discard_range"]);
        assert!(
            edited.contains("@cash\n- Cash task"),
            "cash header must survive in {edited:?}"
        );
        assert!(!edited.contains("Duplicate"), "{edited:?}");
        let reparsed = capture_parse_json(&edited);
        assert!(reparsed["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["route"] == "cash"));
    }

    // Sole-bullet list before another list and before/after ordinary items.
    for (draft, needle, must_contain, must_not_contain) in [
        (
            "@dev\n- Only\n@cash\n- Cash",
            "Only",
            "@cash\n- Cash",
            "@dev",
        ),
        (
            "@dev\n- Only\n\nPlain task @cash",
            "Only",
            "Plain task",
            "@dev",
        ),
        (
            "Plain task @dev\n\n@cash\n- Cash",
            "Plain",
            "@cash\n- Cash",
            "Plain task",
        ),
        (
            "@dev\n- Keep\n- Duplicate\n\nPlain task @cash",
            "Duplicate",
            "Plain task",
            "Duplicate",
        ),
    ] {
        let result = related_json(&vault, draft, &[]);
        let items = result["items"].as_array().unwrap().clone();
        let target = item_for(&items, needle, draft);
        let edited = apply_discard(draft, &target["discard_range"]);
        assert!(
            edited.contains(must_contain),
            "{edited:?} must contain {must_contain:?}"
        );
        assert!(
            !edited.contains(must_not_contain) || needle == "Plain",
            "{edited:?} must not contain {must_not_contain:?}"
        );
        let reparsed = capture_parse_json(&edited);
        if let Some(reparsed_items) =
            reparsed.get("items").and_then(|v| v.as_array())
        {
            assert!(
                !reparsed_items.iter().any(|i| {
                    i["body"].as_str().unwrap_or("").contains(needle)
                        && needle != "Plain"
                }) || needle == "Plain"
            );
        } else {
            // Ordinary survivor has no `items` array; check the top-level body.
            assert!(needle == "Only" || needle == "Duplicate");
            assert!(!reparsed["body"].as_str().unwrap_or("").contains(needle));
        }
    }

    // Normal item immediately before a list keeps the list header.
    let draft = "Plain task @dev\n@cash\n- Cash task";
    let result = related_json(&vault, draft, &[]);
    let items = result["items"].as_array().unwrap().clone();
    let plain = item_for(&items, "Plain", draft);
    let edited = apply_discard(draft, &plain["discard_range"]);
    assert!(edited.contains("@cash\n- Cash task"), "{edited:?}");
    let reparsed = capture_parse_json(&edited);
    assert_eq!(reparsed["items"].as_array().unwrap().len(), 1);
    assert_eq!(reparsed["items"][0]["route"], "cash");

    // Nested children move with their owner; CRLF keeps char boundaries.
    let draft = "@dev\n- Keep\n  - child\n- Duplicate\n@cash\n- Cash";
    let result = related_json(&vault, draft, &[]);
    let items = result["items"].as_array().unwrap().clone();
    let keep = item_for(&items, "Keep", draft);
    let edited = apply_discard(draft, &keep["discard_range"]);
    assert!(
        !edited.contains("Keep") && !edited.contains("child"),
        "{edited:?}"
    );
    assert!(edited.contains("@cash\n- Cash"), "{edited:?}");

    let crlf = "@dev\r\n- Keep\r\n- Duplicate\r\n@cash\r\n- Cash task";
    let result = related_json(&vault, crlf, &[]);
    let items = result["items"].as_array().unwrap().clone();
    let dup = item_for(&items, "Duplicate", crlf);
    let edited = apply_discard(crlf, &dup["discard_range"]);
    assert!(edited.contains("@cash\r\n- Cash task"), "{edited:?}");
    assert!(crlf.is_char_boundary(
        dup["discard_range"]["start"].as_u64().unwrap() as usize
    ));
    let reparsed = capture_parse_json(&edited);
    assert!(reparsed["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["route"] == "cash"));
}

#[test]
fn linked_candidates_are_reported_and_excluded_and_closed_rows_use_split_defaults(
) {
    let temp = TempDir::new("bob-cli-capture-related-linked-closed");
    let vault = fixture_vault(&temp);
    let linked_draft = "Install new UPS battery ~dev:ups @dev";
    let linked = related_json(&vault, linked_draft, &[]);
    let linked_item = &linked["items"][0];
    assert!(linked_item["matches"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| { row["key"] != "dev.md#ups" }));
    assert_eq!(linked_item["linked"][0]["key"], "dev.md#ups");
    assert_eq!(linked_item["linked"][0]["link"], "relation");
    check_golden("linked", linked, &vault);

    let closed =
        related_json(&vault, "Retire old printer from office @dev", &[]);
    let closed_row = &closed["items"][0]["matches"][0];
    assert_eq!(closed_row["band"], "closed_duplicate");
    assert_eq!(closed_row["closed"]["status"], "done");
    assert!(
        closed_row.get("closed_at").is_none(),
        "an untimed close carries no closed_at"
    );
    assert_eq!(closed_row["default_action"], "discard");
    assert_eq!(
        closed_row["actions"],
        serde_json::json!(["open", "discard"])
    );
    check_golden("closed", closed, &vault);
}

#[test]
fn idless_rows_offer_suggestions_and_atomic_code_spans_stay_distinct() {
    let temp = TempDir::new("bob-cli-capture-related-idless-code");
    let vault = fixture_vault(&temp);
    let idless = related_json(
        &vault,
        "Replace server UPS battery this weekend @dev",
        &[],
    );
    let row = idless["items"][0]["matches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["requires_block_id"] == true)
        .expect("ID-less blocked row");
    assert_eq!(row["block_id"], Value::Null);
    assert!(!row["block_id_suggestions"].as_array().unwrap().is_empty());
    assert!(row.get("replacements").is_none());
    check_golden("idless", idless, &vault);

    let code = related_json(&vault, "`%dispatch` `%proc` @dev", &[]);
    assert_eq!(code["items"][0]["matches"], serde_json::json!([]));
    check_golden("code-spans", code, &vault);
}

#[test]
fn draft_related_returns_the_same_title_match_on_a_wide_vault() {
    let temp = TempDir::new("bob-cli-capture-related-wide");
    let vault = temp.path().join("bob");
    write_capture_task_settings(&vault);
    for note in 0..8 {
        let tasks = (0..8)
            .map(|task| {
                format!(
                    "- [ ] #task Analyze pipeline event system note {note} task {task} ^event-{note}-{task}\n"
                )
            })
            .collect::<String>();
        write_file(
            &vault.join(format!("area-{note:02}.md")),
            &format!("---\ntype: [[area]]\n---\n{tasks}"),
        );
    }
    let draft = "Analyze pipeline event system note 5 task 5 @area-05";
    let result = related_json(&vault, draft, &[]);
    assert!(result["ok"] == true);
    let matches = result["items"][0]["matches"]
        .as_array()
        .expect("draft matches");
    assert!(
        matches.iter().any(|row| row["band"] == "same_title"),
        "{result}"
    );
}

#[test]
fn calibration_excludes_self_before_closed_suppression_and_limits() {
    let temp = TempDir::new("bob-cli-related-calibration");
    write_related_vault(temp.path());
    write_file(
        &temp.path().join("calibration.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Recycle obsolete calibration fixture ^open\n",
            "- [x] #task Recycle obsolete calibration fixture [completion:: 2026-10-19] ^closed\n",
        ),
    );
    for (extra, band, line) in [
        (vec![], "same_title", 4),
        (vec!["--exclude", "calibration.md:4"], "closed_duplicate", 5),
        (vec!["-e", "dev.md:4"], "same_title", 4),
        (vec!["-e", "calibration.md:5"], "same_title", 4),
    ] {
        let output = bob_command()
            .args(["capture-related", "--bob-dir"])
            .arg(temp.path())
            .args([
                "--query",
                "Recycle obsolete calibration fixture",
                "--limit",
                "1",
                "--format",
                "json",
            ])
            .args(extra)
            .env("BOB_NOW", PINNED_NOW)
            .output()
            .expect("query calibration fixture");
        assert_success(&output);
        let value: Value = serde_json::from_str(&stdout(&output)).unwrap();
        let matches = value["items"][0]["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 1, "{value}");
        assert_eq!(matches[0]["band"], band);
        assert_eq!(matches[0]["line"], line);
    }
    for excluded in [
        "calibration.md",
        "calibration.md:0",
        "calibration.md:-1",
        "calibration.md:no",
        "/calibration.md:4",
        "../calibration.md:4",
        ":4",
    ] {
        let output = bob_command()
            .args([
                "capture-related",
                "--query",
                "Example",
                "--exclude",
                excluded,
            ])
            .output()
            .expect("reject invalid exclusion");
        assert_eq!(output.status.code(), Some(2), "{excluded}");
    }
}

/// The digest half of a picker ref for this line.
fn digest(line: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(line.as_bytes())
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn a_draft_leaves_out_the_tasks_it_was_copied_from() {
    let temp = TempDir::new("bob-cli-capture-related-exclude");
    let vault = fixture_vault(&temp);
    let draft = "Install new UPS battery @dev";
    let ups = digest("- [ ] #task Install new UPS battery ^ups");
    let health = digest("- [ ] #task Install new UPS battery ^ups-health");
    let keys = |extra: &[&str]| {
        related_json(&vault, draft, extra)["items"][0]["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["key"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let has = |keys: &[String], key: &str| keys.iter().any(|it| it == key);

    let all = keys(&["-l", "20"]);
    assert!(has(&all, "dev.md#ups") && has(&all, "health.md#ups-health"));
    let exact = format!("dev.md:4:{ups}");
    let moved = format!("dev.md:9:{ups}");
    for excluded in ["dev.md:4", exact.as_str(), moved.as_str()] {
        let left = keys(&["-l", "20", "-e", excluded]);
        assert_eq!(left.len(), all.len() - 1, "{excluded}: {left:?}");
        assert!(!has(&left, "dev.md#ups"), "{excluded}");
    }
    let other = format!("health.md:4:{health}");
    let left = keys(&["-l", "20", "-e", &exact, "--exclude", &other]);
    assert!(!has(&left, "dev.md#ups") && !has(&left, "health.md#ups-health"));

    // The next match moves up instead of leaving a gap below the cap.
    assert_eq!(keys(&["-l", "1", "-e", &exact, "-e", &other]).len(), 1);

    // A stale ref, or a line of another note, leaves out nothing.
    let unchanged = related_json(&vault, draft, &[]);
    let elsewhere = format!("ship.md:4:{ups}");
    for excluded in ["dev.md:4:00000000", "gone.md:4", elsewhere.as_str()] {
        assert_eq!(
            related_json(&vault, draft, &["-e", excluded]),
            unchanged,
            "{excluded}"
        );
    }

    // A task that the draft names stays linked, and still never ranks.
    let named = "Install new UPS battery ~dev:ups @dev";
    let with = related_json(&vault, named, &["-e", &exact]);
    assert_eq!(with["items"][0]["linked"][0]["key"], "dev.md#ups");
    assert_eq!(with, related_json(&vault, named, &[]));
}

#[test]
fn leaving_out_one_twin_keeps_the_other() {
    let temp = TempDir::new("bob-cli-capture-related-twins");
    let vault = fixture_vault(&temp);
    let line = "- [ ] #task Sharpen the kitchen knives";
    write_file(
        &vault.join("home.md"),
        &format!("---\ntype: [[area]]\n---\n{line}\n{line}\n"),
    );
    let digest = digest(line);
    let lines = |excluded: &[String]| {
        let extra = excluded
            .iter()
            .flat_map(|it| ["-e", it.as_str()])
            .collect::<Vec<_>>();
        let draft = "Sharpen the kitchen knives";
        related_json(&vault, draft, &extra)["items"][0]["matches"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["note_path"] == "home.md")
            .map(|row| row["line"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    let first = format!("home.md:4:{digest}");
    let second = format!("home.md:5:{digest}");
    // Two identical rows show as one.
    assert_eq!(lines(&[]), [4]);
    assert_eq!(lines(&[first.clone()]), [5]);
    assert_eq!(lines(&[second.clone()]), [4]);
    assert_eq!(lines(&[first, second]), [0u64; 0]);
    // No line matches, so the ref could mean either.
    assert_eq!(lines(&[format!("home.md:9:{digest}")]), [4]);
}

/// `docs/task-instants.md`: a witnessed close's minute rides beside
/// `closed` on a similar-task match.
#[test]
fn closed_matches_carry_closed_at_beside_closed() {
    let temp = TempDir::new("bob-cli-capture-related-closed-at");
    let vault = fixture_vault(&temp);
    let dev = vault.join("dev.md");
    let contents = fs::read_to_string(&dev).expect("read dev.md");
    fs::write(
        &dev,
        contents.replace(
            "[completion:: 2026-10-19] ^closed-printer",
            "[closed_at:: 2026-10-19T16:20] [completion:: 2026-10-19] ^closed-printer",
        ),
    )
    .expect("write dev.md");
    let closed =
        related_json(&vault, "Retire old printer from office @dev", &[]);
    let closed_row = &closed["items"][0]["matches"][0];
    assert_eq!(closed_row["band"], "closed_duplicate", "{closed}");
    assert_eq!(closed_row["closed"]["date"], "2026-10-19", "{closed}");
    assert_eq!(closed_row["closed_at"], "2026-10-19T16:20", "{closed}");
    assert_eq!(closed_row["title"], "Retire old printer from office");
}
