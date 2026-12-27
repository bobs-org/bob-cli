//! `bob tags` catalog report: JSON, config matrix, accelerator parity, help.

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Output};

const NOW: &str = "2026-11-30 10:00:00";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    config: PathBuf,
}

fn fixture(name: &str, config: &str) -> Fixture {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("2026")).expect("2026 dir");
    fs::write(
        vault.join("2026").join("20261130.md"),
        "## Pomodoros\n- [ ] () — WORK\n",
    )
    .expect("day note");
    let config_path = temp.path().join("config.yml");
    write_file(&config_path, config);
    Fixture {
        _temp: temp,
        vault,
        config: config_path,
    }
}

fn tags_json(config: &std::path::Path) -> (Output, Value) {
    let output = bob_command()
        .args(["tags", "-f", "json"])
        .env("BOB_CONFIG_FILE", config)
        .env("NO_COLOR", "1")
        .output()
        .expect("bob tags -f json");
    let parsed = if output.status.success() {
        serde_json::from_str(stdout(&output).trim()).expect("tags JSON")
    } else {
        Value::Null
    };
    (output, parsed)
}

fn tags_text(config: &std::path::Path) -> Output {
    bob_command()
        .args(["tags"])
        .env("BOB_CONFIG_FILE", config)
        .env("NO_COLOR", "1")
        .output()
        .expect("bob tags")
}

fn listed_accelerators(report: &Value) -> Vec<(String, Option<String>)> {
    report["tags"]
        .as_array()
        .expect("tags")
        .iter()
        .filter(|row| row["listed"] == true)
        .map(|row| {
            (
                row["name"].as_str().expect("name").to_string(),
                row["accelerator"].as_str().map(str::to_string),
            )
        })
        .collect()
}

fn complete_tags_menu(fixture: &Fixture, draft: &str) -> Value {
    let output = bob_command()
        .args(["capture-complete", "-f", "json", "--cursor"])
        .arg(draft.len().to_string())
        .args(["--", draft])
        .env("BOB_NOW", NOW)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .output()
        .expect("capture-complete");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("complete JSON")
}

fn menu_accelerators(menu: &Value) -> Vec<(String, Option<String>)> {
    menu["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .map(|row| {
            (
                row["name"].as_str().expect("name").to_string(),
                row["accelerator"].as_str().map(str::to_string),
            )
        })
        .collect()
}

#[test]
fn tags_help_is_in_tasks_and_projects_and_lists_format() {
    let group = bob_command()
        .args(["tags", "--help"])
        .output()
        .expect("bob tags --help");
    assert_success(&group);
    let help = stdout(&group);
    assert!(
        help.contains("List the task tags `%o:` and the Task Card can write"),
        "group about:\n{help}"
    );
    assert!(
        help.contains("Bare `bob tags` runs the read-only list."),
        "default list:\n{help}"
    );
    assert!(help.contains("list"), "member list:\n{help}");
    assert!(
        help.contains("docs/capture.md#tags"),
        "contract link:\n{help}"
    );
    assert_eq!(
        help,
        include_str!("../fixtures/help/tags.txt"),
        "bob tags --help snapshot changed"
    );
    assert_stdout_has_no_ansi(&group);
    for line in help.lines() {
        assert!(
            line.chars().count() <= 80,
            "group help line exceeds 80 columns ({}): {line}",
            line.chars().count()
        );
    }

    let list = bob_command()
        .args(["tags", "list", "--help"])
        .output()
        .expect("bob tags list --help");
    assert_success(&list);
    assert_text_order(&stdout(&list), &["-f, --format", "-h, --help"]);
    assert!(stdout(&list).contains("text or json"));
    assert!(stdout(&list).contains("possible values: text, json"));
    assert_eq!(
        stdout(&list),
        include_str!("../fixtures/help/tags-list.txt"),
        "bob tags list --help snapshot changed"
    );
    assert_stdout_has_no_ansi(&list);
}

#[test]
fn bare_tags_matches_list_and_accepts_format_flags() {
    let missing = std::path::Path::new(TEST_MISSING_CONFIG_FILE);
    let bare = tags_json(missing);
    let listed = bob_command()
        .args(["tags", "list", "-f", "json"])
        .env("BOB_CONFIG_FILE", missing)
        .output()
        .expect("bob tags list -f json");
    assert_success(&bare.0);
    assert_success(&listed);
    assert_eq!(stdout(&bare.0), stdout(&listed));
    assert_eq!(bare.0.status.code(), Some(0));

    let text_flag = bob_command()
        .args(["tags", "-f", "text"])
        .env("BOB_CONFIG_FILE", missing)
        .env("NO_COLOR", "1")
        .output()
        .expect("bob tags -f text");
    let default_text = tags_text(missing);
    assert_success(&text_flag);
    assert_success(&default_text);
    assert_eq!(stdout(&text_flag), stdout(&default_text));
}

#[test]
fn builtin_json_snapshot() {
    let (output, report) =
        tags_json(std::path::Path::new(TEST_MISSING_CONFIG_FILE));
    assert_success(&output);
    assert!(stderr(&output).is_empty(), "{}", stderr(&output));
    assert_eq!(
        report,
        json!({
            "schema_version": 1,
            "source": "builtin",
            "tags": [
                {
                    "name": "agent",
                    "tag": "#agent",
                    "description": "Hand to a SASE agent · links it into today",
                    "accelerator": "a",
                    "origin": "builtin",
                    "group": "agent",
                    "hue": "violet",
                    "listed": true,
                    "reserved": true
                },
                {
                    "name": "off",
                    "tag": "#off",
                    "description": "Keep Pomodoros linked only to this task off the work clock",
                    "accelerator": "of",
                    "origin": "builtin",
                    "group": "clock",
                    "hue": null,
                    "listed": true,
                    "reserved": true
                },
                {
                    "name": "on",
                    "tag": "#on",
                    "description": "Keep this task on the work clock where its note or type defaults off",
                    "accelerator": null,
                    "origin": "builtin",
                    "group": "clock",
                    "hue": "green",
                    "listed": true,
                    "reserved": true
                },
                {
                    "name": "hide",
                    "tag": "#hide",
                    "description": "Hide this task from Bob's walks, plan counts, and pull-in offers",
                    "accelerator": "h",
                    "origin": "builtin",
                    "group": null,
                    "hue": null,
                    "listed": true,
                    "reserved": false
                }
            ],
            "deprecated": [
                {
                    "name": "offclock",
                    "tag": "#offclock",
                    "group": "clock",
                    "rewrite": "off"
                },
                {
                    "name": "off-clock",
                    "tag": "#off-clock",
                    "group": "clock",
                    "rewrite": "off"
                },
                {
                    "name": "untracked",
                    "tag": "#untracked",
                    "group": "clock",
                    "rewrite": "off"
                }
            ],
            "bob_owned": [
                {
                    "name": "task",
                    "tag": "#task",
                    "owner": "capture writes `#task` on every task"
                },
                {
                    "name": "prj",
                    "tag": "#prj",
                    "owner": "Bob writes `#prj` on each project note's `^prj` task"
                },
                {
                    "name": "prj_is_blocked",
                    "tag": "#prj_is_blocked",
                    "owner": "project dependencies write `#prj_is_blocked` on a blocked project's tasks"
                },
                {
                    "name": "ref",
                    "tag": "#ref",
                    "owner": "Bob writes `#ref` on reference tasks"
                },
                {
                    "name": "chapter",
                    "tag": "#chapter",
                    "owner": "book projects write `#chapter` on chapter tasks"
                },
                {
                    "name": "awaiting_reply",
                    "tag": "#awaiting_reply",
                    "owner": "Gmail reply holds write `#awaiting_reply`"
                },
                {
                    "name": "unacked",
                    "tag": "#unacked",
                    "owner": "calendar sync writes `#unacked` on unacknowledged event tasks"
                },
                {
                    "name": "now",
                    "tag": "#now",
                    "owner": "Bob retired the `#now` weekly-bet tag for the Next lane"
                }
            ],
            "warnings": []
        })
    );
}

#[test]
fn builtin_text_table_lists_accelerators_and_omits_also_parses() {
    let output = tags_text(std::path::Path::new(TEST_MISSING_CONFIG_FILE));
    assert_success(&output);
    assert_stdout_has_no_ansi(&output);
    let text = stdout(&output);
    assert!(text.contains("#agent"), "{text}");
    assert!(text.contains("a  "), "{text}");
    assert!(text.contains("#on"), "{text}");
    assert!(text.contains("clock"), "{text}");
    assert!(!text.contains("Also parses:"), "{text}");
    assert!(!text.contains("No listed tags."), "{text}");
}

#[test]
fn config_matrix_sets_source_listed_rows_and_warnings() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "missing-key",
            "capture:\n  max_saved_templates: 4\n",
            "builtin",
        ),
        ("null-key", "capture:\n  tags: null\n", "config"),
        ("empty-file", "", "builtin"),
    ];
    for (name, config, source) in cases {
        let fixture = fixture(&format!("bob-cli-tags-{name}"), config);
        let (output, report) = tags_json(&fixture.config);
        assert_success(&output);
        assert_eq!(report["source"], *source, "{name}: {report}");
        assert_eq!(listed_accelerators(&report).len(), 4, "{name}: {report}");
        assert!(
            report["tags"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["name"] == "hide" && row["listed"] == true),
            "{name}: hide stays listed when the key is absent or null"
        );
        assert_eq!(report["warnings"], json!([]), "{name}");
    }

    let empty = fixture("bob-cli-tags-empty-list", "capture:\n  tags: []\n");
    let (output, report) = tags_json(&empty.config);
    assert_success(&output);
    assert_eq!(report["source"], "config");
    assert_eq!(
        listed_accelerators(&report),
        Vec::<(String, Option<String>)>::new()
    );
    let tags = report["tags"].as_array().unwrap();
    assert_eq!(tags.len(), 3, "{report}");
    assert!(tags.iter().all(|row| {
        row["listed"] == false
            && row["reserved"] == true
            && row["accelerator"].is_null()
    }));
    let text = tags_text(&empty.config);
    assert_success(&text);
    let printed = stdout(&text);
    assert!(printed.contains("No listed tags."), "{printed}");
    assert!(printed.contains("Also parses:"), "{printed}");
    assert!(printed.contains("#agent"), "{printed}");
    assert!(!printed.contains("#hide"), "{printed}");

    let malformed =
        fixture("bob-cli-tags-malformed", "capture:\n  tags: not-a-list\n");
    let (output, report) = tags_json(&malformed.config);
    assert_success(&output);
    assert_eq!(report["source"], "config");
    assert_eq!(listed_accelerators(&report).len(), 4);
    assert_eq!(
        report["warnings"],
        json!([{
            "message": "capture.tags must be a list of tags; using the built-in tags"
        }])
    );
    let printed = stdout(&tags_text(&malformed.config));
    assert!(
        printed.contains("capture.tags must be a list of tags"),
        "{printed}"
    );

    let stale = fixture(
        "bob-cli-tags-stale-agent-requests",
        concat!(
            "capture:\n",
            "  tags:\n",
            "    - agent_plan\n",
            "    - AGENT_RESEARCH\n",
            "    - waiting\n",
        ),
    );
    let (output, report) = tags_json(&stale.config);
    assert_success(&output);
    assert_eq!(report["source"], "config");
    assert_eq!(
        listed_accelerators(&report),
        vec![("waiting".to_string(), Some("w".to_string()))]
    );
    assert!(report["tags"].as_array().unwrap().iter().all(|row| {
        row["name"] != "agent_plan" && row["name"] != "agent_research"
    }));
    let warnings: Vec<&str> = report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["message"].as_str().expect("message"))
        .collect();
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("agent_plan")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("AGENT_RESEARCH")),
        "{warnings:?}"
    );

    let mixed = fixture(
        "bob-cli-tags-mixed",
        concat!(
            "types:\n",
            "  code: blue\n",
            "capture:\n",
            "  tags:\n",
            "    - tag: waiting\n",
            "      description: Waiting on someone else\n",
            "      accelerator: w\n",
            "    - area/sub-tag\n",
            "    - WAITING\n",
            "    - not a tag\n",
            "    - code\n",
            "    - off\n",
        ),
    );
    let (output, report) = tags_json(&mixed.config);
    assert_success(&output);
    assert_eq!(report["source"], "config");
    let listed = listed_accelerators(&report);
    assert_eq!(
        listed
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["waiting", "area/sub-tag", "off"]
    );
    assert_eq!(
        listed
            .iter()
            .find(|(name, _)| name == "waiting")
            .and_then(|(_, accel)| accel.as_deref()),
        Some("w")
    );
    assert!(
        report["tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "area/sub-tag"
                && row["listed"] == true
                && row["origin"] == "config"
                && row["hue"].is_null()
                && row["group"].is_null()),
        "{report}"
    );
    assert!(
        !report["tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "hide" && row["listed"] == true),
        "omitting hide drops it from the catalog: {report}"
    );
    let messages: Vec<&str> = report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["message"].as_str().expect("message"))
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("repeats entry")),
        "{messages:?}"
    );
    assert!(
        messages.iter().any(|message| message.contains("not a tag")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("names the task type `code`")),
        "{messages:?}"
    );
}

#[test]
fn accelerator_parity_with_capture_complete_tags_menu() {
    let catalogs = [
        ("seed", ""),
        (
            "personal",
            concat!(
                "capture:\n",
                "  tags:\n",
                "    - tag: waiting\n",
                "      description: Waiting on someone else\n",
                "      accelerator: w\n",
                "    - area/sub-tag\n",
                "    - hide\n",
                "    - work\n",
            ),
        ),
    ];
    for (name, config) in catalogs {
        let fixture = fixture(&format!("bob-cli-tags-parity-{name}"), config);
        let (output, report) = tags_json(&fixture.config);
        assert_success(&output);
        let draft = "Fix it %o:";
        let menu = complete_tags_menu(&fixture, draft);
        assert_eq!(menu["context"], "task_tag", "{name}: {menu}");
        assert_eq!(
            listed_accelerators(&report),
            menu_accelerators(&menu),
            "{name}: bob tags accelerators must match the empty %o: TAGS menu"
        );
    }
}

#[test]
fn usage_error_exits_two() {
    let output = bob_command()
        .args(["tags", "-f", "yaml"])
        .output()
        .expect("bob tags -f yaml");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
}
