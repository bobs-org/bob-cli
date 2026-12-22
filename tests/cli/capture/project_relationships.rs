//! Relationship modifiers on a new project's task rows: `capture-parse`
//! keeps them with their rows and resolves both ends of each draft
//! reference, and `bob capture` refuses the whole draft until it can write
//! them.

use crate::support::*;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-21 10:00:00";

fn setup() -> (TempDir, PathBuf) {
    let temp = TempDir::new("bob-cli-capture-project-relationships");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(
        &vault.join("home.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
            "- [ ] #task Buy milk [created::2026-12-01] ^milk\n",
            "- [ ] #task Call bank [created::2026-12-01] ^bank\n",
        ),
    );
    // The offer form reads today's Pomodoros while planning.
    write_file(
        &vault.join("2026/20261221.md"),
        "## Pomodoros\n- [ ] (1000-1030) Work\n",
    );
    write_blocked_tasks_settings(&vault);
    (temp, vault)
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(root).expect("read vault") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path.clone(), fs::read(&path).expect("read file"));
        }
    }
    found
}

fn capture(vault: &Path, draft: &str, dry_run: bool) -> serde_json::Value {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .args(["capture", "-f", "json", "-b"])
        .arg(vault);
    if dry_run {
        command.arg("--dry-run");
    }
    let output = command.arg("--").arg(draft).output().expect("run capture");
    serde_json::from_str(stdout(&output).trim())
        .unwrap_or_else(|error| panic!("{error}\n{}", format_output(&output)))
}

fn parse(draft: &str) -> serde_json::Value {
    let output = bob_command()
        .args(["capture-parse", "-f", "json", "--", draft])
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture-parse JSON")
}

#[test]
fn capture_refuses_project_task_relationships_before_any_write() {
    let (_temp, vault) = setup();
    let before = files(&vault);
    for (draft, named) in [
        (
            "Plan trip @home^trip@\n- Book hotel &home:milk",
            "&home:milk",
        ),
        (
            "Plan trip @home^trip@\n- Book hotel\n- Pack *home:bank ^pack",
            "*home:bank",
        ),
        (
            "Plan trip @home:trip@\n- Book hotel ~home:milk|why",
            "~home:milk|why",
        ),
        ("Plan trip\n- Book ~~home:bank @home^trip@", "~~home:bank"),
        ("Plan trip @home^trip@\n- Book ^book\n- Pack &-", "&-"),
        // A task outside the project may not name its row either.
        (
            "Plan trip @home^trip@\n- Book ^book\n\nCall &- &^book",
            "&^book",
        ),
        (
            "Call ~^book|about @home\n\nPlan trip @home^trip@\n- Book ^book",
            "~^book|about",
        ),
        // One refused item refuses the draft it shares.
        (
            "Water plants @home\n\nPlan trip @home^trip@\n- Book &home:milk",
            "&home:milk",
        ),
    ] {
        for dry_run in [true, false] {
            let json = capture(&vault, draft, dry_run);
            assert_eq!(json["ok"], false, "{draft:?}: {json}");
            assert_eq!(
                json["code"], "project_relationships_unsupported",
                "{draft:?}: {json}"
            );
            let error = json["error"].as_str().expect("error");
            assert!(
                error.starts_with(&format!("`{named}` ")),
                "{draft:?}: {error}"
            );
            assert_eq!(before, files(&vault), "{draft:?} dry_run={dry_run}");
        }
    }
    // The same project without modifiers still captures.
    let json = capture(
        &vault,
        "Plan trip @home^trip@\n- Book hotel ^book\n- Pack \\&home:milk",
        false,
    );
    assert_eq!(json["ok"], true, "{json}");
    let note = fs::read_to_string(vault.join("home_trip.md")).expect("note");
    assert!(note.contains("#task Book hotel"), "{note}");
    assert!(note.contains("#task Pack &home:milk"), "{note}");
}

#[test]
fn capture_parse_accepts_relationships_on_project_task_rows() {
    let json = parse(
        "Plan trip @home^trip@\n- Book hotel &home:milk ^book\n- Pack *home:bank ~home:milk",
    );
    assert_eq!(json["mode"], "project_note");
    assert!(json.get("diagnostics").is_none_or(|found| {
        found.as_array().is_some_and(|found| found.is_empty())
    }));
    assert!(json.get("dependency_target").is_none(), "{json}");
    assert!(
        json.get("needs").is_none_or(|needs| {
            needs.as_array().is_some_and(|needs| needs.is_empty())
        }),
        "{json}"
    );
    // The flat arrays keep their shape, and rows show their own text.
    assert_eq!(json["dependencies"][0]["raw"], "&home:milk");
    assert_eq!(json["blocked_tasks"][0]["raw"], "*home:bank");
    assert_eq!(json["relations"][0]["raw"], "~home:milk");
    assert_eq!(
        json["sub_bullets"],
        serde_json::json!(["Book hotel", "Pack"])
    );
}

#[test]
fn both_commands_refuse_a_modifier_that_no_task_row_owns() {
    let (_temp, vault) = setup();
    let before = files(&vault);
    for (draft, text) in [
        (
            "Plan trip @home^trip@\n- Book hotel\n  - note &home:milk",
            "&home:milk",
        ),
        ("Plan trip @home^trip@\n- *home:bank", "*home:bank"),
        (
            "Plan trip @home^trip@\n- **Ideas** ~home:milk\n  - note",
            "~home:milk",
        ),
    ] {
        let json = parse(draft);
        let diagnostics = json["diagnostics"].as_array().expect("diagnostics");
        assert_eq!(diagnostics.len(), 1, "{draft:?}: {json}");
        assert_eq!(
            diagnostics[0]["code"], "misplaced_project_relationship",
            "{draft:?}"
        );
        let start = draft.find(text).expect("modifier");
        assert_eq!(
            diagnostics[0]["range"],
            serde_json::json!([start, start + text.len()]),
            "{draft:?}: {json}"
        );
        let refused = capture(&vault, draft, false);
        assert_eq!(
            refused["code"], "misplaced_project_relationship",
            "{draft:?}: {refused}"
        );
        assert_eq!(before, files(&vault), "{draft:?}");
    }
}

/// Each entry of `family` as `(raw, owner_sub_bullet, resolved_item,
/// resolved_sub_bullet, text under resolved_span)`.
fn entries(
    draft: &str,
    item: &serde_json::Value,
    family: &str,
) -> Vec<(
    String,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<String>,
)> {
    let Some(found) = item[family].as_array() else {
        return Vec::new();
    };
    found
        .iter()
        .map(|entry| {
            let at = |name: &str| {
                entry.get(name).map(|value| {
                    value.as_u64().unwrap_or_else(|| panic!("{name}: {entry}"))
                })
            };
            let span = entry.get("resolved_span").map(|span| {
                let edge = |name: &str| span[name].as_u64().expect("edge");
                draft[edge("start") as usize..edge("end") as usize].to_string()
            });
            (
                entry["raw"].as_str().expect("raw").to_string(),
                at("owner_sub_bullet"),
                at("resolved_item"),
                at("resolved_sub_bullet"),
                span,
            )
        })
        .collect()
}

#[test]
fn capture_parse_names_both_ends_of_each_reference() {
    let draft = concat!(
        "Release @home^spring@\r\n",
        "- Entwürfe ^notes &home:milk\r\n",
        "  - über alles\r\n",
        "- Prüfen *- ~^call\r\n",
        "- Publish &-\r\n",
        "\r\n",
        "Call team @home^call &- *^notes",
    );
    let json = parse(draft);
    let items = json["items"].as_array().expect("items");
    let some = |text: &str| Some(text.to_string());
    let raw = |text: &str| text.to_string();
    // Sub-bullet indexes count every authored bullet, nested ones too.
    assert_eq!(
        entries(draft, &items[0], "dependencies"),
        [
            (raw("&home:milk"), Some(0), None, None, None),
            (raw("&-"), Some(3), Some(0), Some(2), some("Prüfen")),
        ]
    );
    assert_eq!(
        entries(draft, &items[0], "blocked_tasks"),
        [(raw("*-"), Some(2), Some(0), Some(0), some("notes"))]
    );
    assert_eq!(
        entries(draft, &items[0], "relations"),
        [(raw("~^call"), Some(2), Some(1), None, some("call"))]
    );
    // An item's own modifiers carry no owner, and `-` is the project.
    assert_eq!(
        entries(draft, &items[1], "dependencies"),
        [(raw("&-"), None, Some(0), None, some("spring"))]
    );
    assert_eq!(
        entries(draft, &items[1], "blocked_tasks"),
        [(raw("*^notes"), None, Some(0), Some(0), some("notes"))]
    );
    assert_eq!(items[0]["dependencies"][1]["resolved_text"], "Prüfen");
    assert_eq!(json["schema_version"], 1);

    // Outside a project neither new key appears.
    let json = parse("Buy milk\n\nCall &- ~-");
    let call = &json["items"][1];
    for entry in [&call["dependencies"][0], &call["relations"][0]] {
        assert_eq!(entry["resolved_item"], 0, "{entry}");
        assert!(entry.get("owner_sub_bullet").is_none(), "{entry}");
        assert!(entry.get("resolved_sub_bullet").is_none(), "{entry}");
    }
}

#[test]
fn parse_dry_run_and_submit_agree_on_every_refused_reference() {
    let (_temp, vault) = setup();
    let before = files(&vault);
    for (draft, code) in [
        ("Plan @home^trip@\n- Book &-", "local_ref_no_previous"),
        (
            "Buy @home\n\nPlan @home^trip@\n- Book ~-",
            "local_ref_no_previous",
        ),
        (
            "Plan @home^trip@\n- Book\n- **Ideas**\n  - x\n- Pack &-",
            "local_ref_not_a_task",
        ),
        (
            "Plan @home^trip@\n- Book\n- ^milk\n- Pack *-",
            "local_ref_not_a_task",
        ),
        ("Plan @home^trip@\n- Book &^nope", "local_ref_unknown"),
        ("Plan @home^trip@\n- Book ~^nope", "local_ref_unknown"),
        ("Plan @home^trip@\n- Book &^trip", "local_ref_unknown"),
        ("Plan @home^trip@\n- Book &^prj", "local_ref_unknown"),
        (
            "Plan @home^trip@\n- ^milk\n- Book &^milk",
            "local_ref_unknown",
        ),
        (
            "Pack @home^pack\n\nPlan @home^trip@\n- Pack ^pack\n- Go &^pack",
            "local_ref_ambiguous",
        ),
        ("Plan @home^trip@\n- Book ^book &^book", "local_ref_self"),
        ("Plan @home^trip@\n- Book\n- Pack &- *-", "local_ref_self"),
        (
            "Plan @home^trip@\n- Book ^book &^pack\n- Pack ^pack &-",
            "local_dependency_cycle",
        ),
        (
            "Plan @home^trip@\n- Book ^book\n\nCall @home *- &^book",
            "local_dependency_cycle",
        ),
        (
            "Plan @home^trip@\n\nCall @home_trip *-",
            "local_dependency_cycle",
        ),
        (
            "Plan @home^trip@\n- Book ^book\n\nBook @home_trip^book",
            "duplicate_capture_block_id",
        ),
        (
            "Plan @home^trip@\n- Book\n\nPlan @home^trip@\n- Pack",
            "duplicate_capture_block_id",
        ),
        // The same refusals reach a batch made from a template.
        (
            "Plan {0} @home^{0}@ %t\n- Book &^nope\n\none\ntwo",
            "local_ref_unknown",
        ),
    ] {
        let json = parse(draft);
        let codes: Vec<&str> = json["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .map(|found| found["code"].as_str().expect("code"))
            .collect();
        assert!(!codes.is_empty(), "{draft:?}: {json}");
        assert!(
            codes.iter().all(|found| *found == code),
            "{draft:?}: {json}"
        );
        for dry_run in [true, false] {
            let refused = capture(&vault, draft, dry_run);
            assert_eq!(refused["ok"], false, "{draft:?}: {refused}");
            assert_eq!(refused["code"], code, "{draft:?}: {refused}");
            assert_eq!(before, files(&vault), "{draft:?} dry_run={dry_run}");
        }
    }
}

#[test]
fn a_whole_project_is_still_the_previous_task() {
    let (_temp, vault) = setup();
    // A task shares its ID with the slug, which was never a task's ID.
    let draft = "Trip money @home^trip\n\nPlan trip @home^trip@\n- Book ^book\n- ^bank\n\nCall &- @home";
    let json = parse(draft);
    assert!(json.get("diagnostics").is_none_or(|found| {
        found.as_array().is_some_and(|found| found.is_empty())
    }));
    let preview = capture(&vault, draft, true);
    assert_eq!(preview["ok"], true, "{preview}");
    let json = capture(&vault, draft, false);
    assert_eq!(json["ok"], true, "{json}");
    let home = fs::read_to_string(vault.join("home.md")).expect("home");
    let call = home.find("Call").expect("call");
    assert!(home[call..].contains("[[home_trip#^prj]]"), "{home}");
    let note = fs::read_to_string(vault.join("home_trip.md")).expect("note");
    assert!(note.contains("^book") && note.contains("^bank"), "{note}");
}
