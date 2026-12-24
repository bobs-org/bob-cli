//! Go To Tasks rows from `capture-complete --goto tasks`, and `/query` drafts
//! as ordinary capture text.

use crate::support::*;
use std::fs;
use std::path::{Path, PathBuf};

const BOB_NOW: &str = "2026-09-30 09:02:00";

fn write_worked_example(vault: &Path) -> PathBuf {
    write_file(
        &vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{
          "globalFilter": "#task",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Todo","type":"TODO"},
              {"symbol":"x","name":"Done","type":"DONE"},
              {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
              {"symbol":"*","name":"Next","type":"ON_HOLD"},
              {"symbol":"-","name":"Canceled","type":"CANCELLED"}
            ],
            "customStatuses": [
              {"symbol":"?","name":"Blocked","type":"ON_HOLD"}
            ]
          }
        }"##,
    );
    write_file(
        &vault.join("mac_inbox.md"),
        "---\ntype: [[area]]\n---\n- [ ] #task Call the bank [created::2026-09-29]\n",
    );
    write_file(
        &vault.join("health.md"),
        "---\ntype: [[area]]\n---\n## Errands\n- [?] #task Book dentist [scheduled::2026-10-03]\n",
    );
    write_file(
        &vault.join("bob.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task Polish capture picker ^polish\n\t- [ ] #task Tune fuzzy weights\n",
    );
    write_file(
        &vault.join("sase.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n## Bugs\n- [*] #task Fix deep bug ^deep-fix\n- [ ] #task Fix flaky gkeep test\n- [x] #task Old fix ^old-fix\n## Writing\n- [/] #task Draft outline ^outline\n- [ ] #task Ship blog post #now ^blog\n- [-] #task Dropped idea\n",
    );
    write_file(
        &vault.join("archive.md"),
        "---\ntype: [[project]]\nstatus: done\n---\n- [ ] #task Leftover ^leftover\n",
    );
    write_file(&vault.join("scratch.md"), "- [ ] #task Loose end ^loose\n");
    let day_file = vault.join("2026/20260930.md");
    write_file(
        &day_file,
        "## Pomodoros\n- [ ] () — BUGS\n\t- [[sase#^deep-fix]]\n",
    );
    day_file
}

fn snapshot_vault(vault: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut entries = Vec::new();
    let mut stack = vec![vault.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut names: Vec<PathBuf> = fs::read_dir(&dir)
            .expect("read vault dir")
            .map(|entry| entry.expect("dir entry").path())
            .collect();
        names.sort();
        for path in names {
            if path.is_dir() {
                stack.push(path);
            } else {
                let bytes = fs::read(&path).expect("read vault file");
                entries.push((path, bytes));
            }
        }
    }
    entries.sort();
    entries
}

fn capture_output(
    vault: &Path,
    day_file: &Path,
    args: &[&str],
) -> std::process::Output {
    bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .args(args)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run bob capture")
}

fn write_closed_example(vault: &Path) -> PathBuf {
    let day_file = write_worked_example(vault);
    write_file(
        &vault.join("done/archived.md"),
        "- [x] #task Shipped feature [completion:: 2026-10-03] ^shipped\n- [-] #task Canceled idea [cancelled:: 2026-09-20] ^canceled\n",
    );
    write_file(
        &vault.join("ref/beta.md"),
        "- [x] #task Ref done [closed_at:: 2026-09-25T18:30] [completion:: 2026-09-25] ^ref-done\n",
    );
    day_file
}

#[test]
fn slash_drafts_capture_as_written() {
    // `/query` and `//query` are plain text: capture files them like any
    // other task, a dry run plans the same words, and a route still applies.
    let temp = TempDir::new("bob-cli-capture-slash-text");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);

    for text in ["/fix", "//cash", "/usr/bin is full"] {
        let before = snapshot_vault(&vault);
        let dry = capture_output(&vault, &day_file, &["--dry-run", text]);
        assert_success(&dry);
        assert!(stdout(&dry).contains(text), "{}", format_output(&dry));
        assert_eq!(snapshot_vault(&vault), before, "{text}: dry run wrote");

        let output = capture_output(&vault, &day_file, &[text]);
        assert_success(&output);
        let inbox =
            fs::read_to_string(vault.join("mac_inbox.md")).expect("inbox");
        assert!(
            inbox.contains(&format!("- [ ] #task {text} ")),
            "{text}: {inbox}"
        );
    }

    let output = capture_output(&vault, &day_file, &["-r", "health", "/fix"]);
    assert_success(&output);
    let routed = fs::read_to_string(vault.join("health.md")).expect("health");
    assert!(routed.contains("- [ ] #task /fix "), "{routed}");
}

#[test]
fn capture_batch_with_a_slash_item_captures_both_items_as_usual() {
    let temp = TempDir::new("bob-cli-capture-task-goto-batch");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-06-15");
    let output = run_with_stdin(&mut command, "Buy milk\n\n/fix\n");

    assert_success(&output);
    let inbox =
        fs::read_to_string(vault.join("mac_inbox.md")).expect("read inbox");
    assert!(inbox.contains("Buy milk"), "{inbox}");
    assert!(inbox.contains("/fix"), "{inbox}");
}

#[test]
fn capture_dry_run_plans_backslash_queries_as_ordinary_captures() {
    // Grammar 42's `\query` and `\\query` Go To spellings are retired too.
    let temp = TempDir::new("bob-cli-capture-retired-backslash-goto");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);
    let before = snapshot_vault(&vault);

    for (text, word) in [("\\fix", "fix"), ("\\\\cash", "cash")] {
        let output = capture_output(&vault, &day_file, &["--dry-run", text]);
        assert_success(&output);
        assert!(
            !stderr(&output).contains("Go To"),
            "{text} is a plain capture, not a Go To query:\n{}",
            format_output(&output)
        );
        assert!(
            stdout(&output).contains(word),
            "{text} should appear in the capture plan:\n{}",
            format_output(&output)
        );
    }
    assert_eq!(snapshot_vault(&vault), before, "dry run must not write");
}

#[test]
fn capture_parse_reports_slash_drafts_as_plain_tasks() {
    for text in ["/", "/fix", "//", "//cash", "/usr/bin is full", "/a&b"] {
        let output = bob_command()
            .arg("capture-parse")
            .arg("-f")
            .arg("json")
            .arg("--")
            .arg(text)
            .output()
            .expect("run bob capture-parse json");

        assert_success(&output);
        let json: serde_json::Value =
            serde_json::from_str(stdout(&output).trim())
                .expect("capture-parse JSON");
        assert_eq!(json["ok"], true);
        assert_eq!(json["grammar"], 60);
        assert_eq!(json["mode"], "task", "{json}");
        assert_eq!(json["body"], text, "{json}");
        for key in ["needs", "spans", "diagnostics"] {
            assert_eq!(json[key], serde_json::json!([]), "{key}: {json}");
        }
    }
}

#[test]
fn slash_drafts_open_no_completion() {
    let temp = TempDir::new("bob-cli-complete-slash-text");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);

    for text in ["/", "/fix", "//", "//cash"] {
        for cursor in 0..=text.len() {
            let json = goto_json(&vault, &day_file, &[], cursor, text);
            assert!(json["context"].is_null(), "{text:?}@{cursor}: {json}");
            assert_eq!(json["candidates"], serde_json::json!([]), "{json}");
            assert!(json.get("picker").is_none(), "{json}");
            assert!(json.get("note_goto").is_none(), "{json}");
        }
    }
}

#[test]
fn complete_goto_candidates_carry_note_path_and_target_without_link_keys() {
    let temp = TempDir::new("bob-cli-complete-task-goto-keys");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);

    let output = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(&vault)
        .args(["-g", "tasks", "-c", "0", "-f", "json", "--", ""])
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run goto completion");
    assert_success(&output);
    let raw = stdout(&output).to_string();
    let json: serde_json::Value = serde_json::from_str(raw.trim())
        .unwrap_or_else(|error| {
            panic!("completion stdout should be JSON: {error}\n{raw}")
        });
    assert_eq!(json["ok"], true);
    assert_eq!(json["context"], "task_goto");
    let candidates = json["candidates"].as_array().expect("candidates array");
    assert_eq!(candidates.len(), 8, "{json}");

    // Keys appear in the §4 contract order in the raw JSON (serde emits
    // struct fields in order); the parsed map below only checks the set.
    let ordered = [
        "replacement",
        "ref",
        "route",
        "note_kind",
        "note_path",
        "target",
        "block_id",
        "status_symbol",
        "status_name",
        "status_type",
        "text",
        "section",
        "depth",
        "line",
        "group",
        "scheduled",
        "pomodoro",
    ];
    let body = raw
        .split_once("\"candidates\":")
        .expect("candidates array")
        .1;
    let mut cursor = 0;
    for key in ordered {
        let needle = format!("\"{key}\":");
        let at = body[cursor..].find(&needle).unwrap_or_else(|| {
            panic!("missing key {key} in candidate order: {body}")
        });
        cursor += at + needle.len();
    }

    for candidate in candidates {
        let mut keys: Vec<&str> = candidate
            .as_object()
            .expect("candidate object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        let mut expected = ordered.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected, "{candidate}");
        assert_eq!(candidate["replacement"], "", "{candidate}");
    }

    // Area, project, and inbox rows carry exact vault-relative paths and
    // absolute targets.
    let by_text = |text: &str| {
        candidates
            .iter()
            .find(|candidate| candidate["text"] == text)
            .unwrap_or_else(|| panic!("missing row {text:?}: {json}"))
            .clone()
    };
    let bank = by_text("Call the bank");
    assert_eq!(bank["route"], "mac_inbox");
    assert_eq!(bank["note_kind"], "inbox");
    assert_eq!(bank["note_path"], "mac_inbox.md");
    assert_eq!(
        bank["target"],
        vault.join("mac_inbox.md").display().to_string()
    );
    let dentist = by_text("Book dentist");
    assert_eq!(dentist["route"], "health");
    assert_eq!(dentist["note_kind"], "area");
    assert_eq!(dentist["note_path"], "health.md");
    assert_eq!(
        dentist["target"],
        vault.join("health.md").display().to_string()
    );
    assert_eq!(dentist["scheduled"], "2026-10-03");
    assert!(dentist.get("pulls_forward").is_none(), "{dentist}");
    let bug = by_text("Fix deep bug");
    assert_eq!(bug["route"], "sase");
    assert_eq!(bug["note_kind"], "project");
    assert_eq!(bug["note_path"], "sase.md");
    assert_eq!(bug["target"], vault.join("sase.md").display().to_string());
    assert_eq!(bug["block_id"], "deep-fix");

    // ID-less rows list with a null block ID and no Add block ID metadata.
    let flaky = by_text("Fix flaky gkeep test");
    assert_eq!(flaky["block_id"], serde_json::Value::Null);
    assert!(flaky.get("requires_block_id").is_none(), "{flaky}");
    assert!(flaky.get("block_id_suggestions").is_none(), "{flaky}");
}

#[test]
fn complete_goto_route_ref_sequence_equals_task_link() {
    let temp = TempDir::new("bob-cli-complete-task-goto-parity");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);

    for query in ["", "sas", "fix"] {
        let goto =
            goto_json(&vault, &day_file, &["-g", "tasks"], query.len(), query);
        let link_text = format!(":{query}");
        let link =
            goto_json(&vault, &day_file, &[], link_text.len(), &link_text);
        let sequence = |value: &serde_json::Value| {
            value["candidates"]
                .as_array()
                .expect("candidates array")
                .iter()
                .map(|candidate| {
                    (
                        candidate["route"].as_str().expect("route").to_string(),
                        candidate["ref"].as_str().expect("ref").to_string(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            sequence(&goto),
            sequence(&link),
            "goto and link disagree on {query:?}"
        );
    }
}

#[test]
fn complete_goto_human_lines_show_note_path_and_line() {
    let temp = TempDir::new("bob-cli-complete-task-goto-human");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);

    let human = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(&vault)
        .args(["-g", "tasks", "-c", "0", "--", ""])
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run human goto completion");
    assert_success(&human);
    let out = stdout(&human);
    assert!(out.contains("sase.md:6"), "{out}");
    assert!(out.contains("[*] Fix deep bug  · sase.md:6"), "{out}");
    assert!(
        out.contains("[ ] Fix flaky gkeep test  · sase.md:7"),
        "{out}"
    );
    assert!(out.contains("[ ] Call the bank  · mac_inbox.md:4"), "{out}");
    assert!(!out.contains("needs ID"), "{out}");
    assert!(out.contains("8 candidates"), "{out}");
}

#[test]
fn complete_goto_without_flag_omits_closed_rows() {
    let temp = TempDir::new("bob-cli-complete-task-goto-no-closed");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_closed_example(&vault);

    let json = goto_json(&vault, &day_file, &["-g", "tasks"], 0, "");
    assert_eq!(json["ok"], true);
    assert_eq!(json["context"], "task_goto");
    let candidates = json["candidates"].as_array().expect("candidates array");
    assert_eq!(candidates.len(), 8, "{json}");
    for candidate in candidates {
        assert_ne!(candidate["group"], "completed", "{candidate}");
        assert!(candidate.get("closed").is_none(), "{candidate}");
        assert!(candidate.get("note_kind").is_some(), "{candidate}");
    }
}

#[test]
fn complete_goto_closed_tasks_lists_only_closed_newest_first() {
    let temp = TempDir::new("bob-cli-complete-task-goto-closed");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_closed_example(&vault);

    for flag in ["-C", "--closed-tasks"] {
        let json = goto_json(&vault, &day_file, &["-g", "tasks", flag], 0, "");
        assert_eq!(json["ok"], true, "{flag}");
        assert_eq!(json["context"], "task_goto", "{flag}");
        let candidates =
            json["candidates"].as_array().expect("candidates array");
        assert_eq!(candidates.len(), 5, "{flag}: {json}");
        let closed = candidates;
        let texts: Vec<&str> = closed
            .iter()
            .map(|candidate| candidate["text"].as_str().expect("text"))
            .collect();
        assert_eq!(
            texts,
            vec![
                "Shipped feature",
                "Ref done",
                "Canceled idea",
                "Old fix",
                "Dropped idea",
            ],
            "{flag}: {json}"
        );
        for candidate in closed {
            assert_eq!(candidate["group"], "completed", "{candidate}");
            assert_eq!(
                candidate["scheduled"],
                serde_json::Value::Null,
                "{candidate}"
            );
            assert_eq!(
                candidate["pomodoro"],
                serde_json::Value::Null,
                "{candidate}"
            );
            assert!(candidate.get("note_kind").is_none(), "{candidate}");
            assert_eq!(candidate["replacement"], "", "{candidate}");
            let note_path = candidate["note_path"].as_str().expect("note_path");
            assert_eq!(
                candidate["target"],
                vault.join(note_path).display().to_string(),
                "{candidate}"
            );
            assert!(
                candidate["route"]
                    .as_str()
                    .is_some_and(|route| !route.is_empty()),
                "{candidate}"
            );
        }
        let by_text = |text: &str| {
            closed
                .iter()
                .find(|candidate| candidate["text"] == text)
                .unwrap_or_else(|| {
                    panic!("missing closed row {text:?}: {json}")
                })
                .clone()
        };
        assert_eq!(by_text("Shipped feature")["closed"], "2026-10-03");
        assert!(
            by_text("Shipped feature").get("closed_at").is_none(),
            "an untimed close carries no closed_at"
        );
        assert_eq!(by_text("Ref done")["closed"], "2026-09-25");
        assert_eq!(by_text("Ref done")["closed_at"], "2026-09-25T18:30");
        assert_eq!(by_text("Canceled idea")["closed"], "2026-09-20");
        assert_eq!(by_text("Old fix")["closed"], serde_json::Value::Null);
        assert!(by_text("Old fix").get("closed").is_none());
        assert_eq!(by_text("Shipped feature")["status_type"], "DONE");
        assert_eq!(by_text("Canceled idea")["status_type"], "CANCELLED");
        assert_eq!(by_text("Shipped feature")["route"], "archived");
        assert_eq!(by_text("Shipped feature")["note_path"], "done/archived.md");
    }
}

#[test]
fn complete_goto_closed_query_filters_closed_rows_only() {
    let temp = TempDir::new("bob-cli-complete-task-goto-closed-query");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_closed_example(&vault);

    let json = goto_json(&vault, &day_file, &["-g", "tasks", "-C"], 3, "fix");
    let candidates = json["candidates"].as_array().expect("candidates");
    let texts: Vec<&str> = candidates
        .iter()
        .map(|candidate| candidate["text"].as_str().expect("text"))
        .collect();
    assert!(!texts.contains(&"Fix deep bug"), "{texts:?}");
    assert!(texts.contains(&"Old fix"), "{texts:?}");
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate["group"] == "completed"),
        "closed mode must list completed rows only: {texts:?}"
    );
}

#[test]
fn complete_task_link_ignores_closed_flag() {
    let temp = TempDir::new("bob-cli-complete-task-link-closed-flag");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_closed_example(&vault);

    let plain = goto_json(&vault, &day_file, &[], 1, ":");
    let flagged = goto_json(&vault, &day_file, &["-C"], 1, ":");
    assert_eq!(plain["candidates"], flagged["candidates"]);
    assert!(flagged["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .all(|candidate| candidate["group"] != "completed"));
}

#[test]
fn complete_goto_closed_human_lines_show_closed_date() {
    let temp = TempDir::new("bob-cli-complete-task-goto-closed-human");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_closed_example(&vault);

    let human = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(&vault)
        .args(["-g", "tasks", "-C", "-c", "0", "--", ""])
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run human goto completion");
    assert_success(&human);
    let out = stdout(&human);
    assert!(out.contains("· closed 2026-10-03"), "{out}");
    assert!(out.contains("5 candidates"), "{out}");
    assert!(!out.contains("Fix deep bug"), "{out}");
}

#[test]
fn shell_completion_serves_no_goto_rows() {
    let temp = TempDir::new("bob-cli-complete-task-goto-shell");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let _day_file = write_worked_example(&vault);

    let output = bob_completion_command()
        .arg("__complete")
        .arg("zsh")
        .arg("--protocol")
        .arg("1")
        .arg("--")
        .arg("bob")
        .arg("capture")
        .arg("/")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run bob __complete");
    assert_success(&output);
    let out = stdout(&output);
    assert!(
        !out.contains("Fix deep bug"),
        "nothing is insertable: {out}"
    );
    assert!(
        !out.contains("Call the bank"),
        "nothing is insertable: {out}"
    );
}

/// `bob capture-complete <flags> -c <cursor> -f json -- <text>`; with
/// `--goto` in `flags`, `text` is the search query.
fn goto_output(
    vault: &Path,
    day_file: &Path,
    flags: &[&str],
    cursor: usize,
    text: &str,
) -> std::process::Output {
    bob_command()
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
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run --goto completion")
}

fn goto_json(
    vault: &Path,
    day_file: &Path,
    flags: &[&str],
    cursor: usize,
    text: &str,
) -> serde_json::Value {
    let output = goto_output(vault, day_file, flags, cursor, text);
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).unwrap_or_else(|error| {
        panic!(
            "completion stdout should be JSON: {error}\n{}",
            format_output(&output)
        )
    })
}

/// The `--goto tasks` envelope: every range is the whole TEXT.
fn assert_goto_tasks_envelope(json: &serde_json::Value, text: &str) {
    let whole = serde_json::json!({"start": 0, "end": text.len()});
    assert_eq!(json["ok"], true, "{json}");
    assert_eq!(json["schema_version"], 1, "{json}");
    assert_eq!(json["grammar"], 60, "{json}");
    assert_eq!(json["context"], "task_goto", "{text:?}: {json}");
    assert_eq!(json["replacement"], whole, "{text:?}: {json}");
    assert!(json.get("query").is_none(), "{json}");
    assert!(json.get("note_goto").is_none(), "{json}");
    assert_eq!(
        json["picker"],
        serde_json::json!({
            "kind": "task_goto",
            "scope": "vault",
            "scope_token": "tasks",
            "marker_range": whole,
            "trigger_removal_range": whole,
        }),
        "{text:?}: {json}"
    );
}

fn texts(json: &serde_json::Value) -> Vec<String> {
    json["candidates"]
        .as_array()
        .expect("candidates array")
        .iter()
        .map(|row| row["text"].as_str().expect("text").to_string())
        .collect()
}

#[test]
fn goto_tasks_envelope_is_the_same_for_open_and_closed_rows() {
    let temp = TempDir::new("bob-cli-goto-flag-tasks-envelope");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_closed_example(&vault);

    for flags in [&["--goto", "tasks"][..], &["-g", "tasks", "-C"][..]] {
        for query in ["", "fix", "sase:deep-fix", "#fix", "nomatch"] {
            let json = goto_json(&vault, &day_file, flags, query.len(), query);
            assert_goto_tasks_envelope(&json, query);
        }
    }

    let open = |query: &str| {
        goto_json(&vault, &day_file, &["-g", "tasks"], query.len(), query)
    };
    assert_eq!(texts(&open("")).len(), 8);
    assert_eq!(texts(&open("sase:deep-fix")), ["Fix deep bug"]);
    assert!(texts(&open("nomatch")).is_empty());
}

#[test]
fn goto_tasks_reads_text_as_a_plain_query() {
    let temp = TempDir::new("bob-cli-goto-flag-tasks-plain");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);
    write_file(
        &vault.join("home.md"),
        "---\ntype: [[area]]\n---\n- [ ] #task Réserver café/bar table ^cafe\n",
    );

    // Spaces separate AND terms, and slashes and multibyte text match.
    for (query, expected) in [
        ("fix deep", vec!["Fix deep bug"]),
        ("deep fix", vec!["Fix deep bug"]),
        ("café/bar", vec!["Réserver café/bar table"]),
        ("table réserver", vec!["Réserver café/bar table"]),
    ] {
        let json =
            goto_json(&vault, &day_file, &["-g", "tasks"], query.len(), query);
        assert_goto_tasks_envelope(&json, query);
        assert_eq!(texts(&json), expected, "{query:?}: {json}");
    }

    // Text that is live capture grammar elsewhere is still only a query:
    // sigils, templates, records, SASE payloads, and several items.
    for text in [
        "/fix",
        "//cash",
        "#",
        "@",
        "@sase+",
        "%",
        "%t",
        "[[sase",
        "((fix",
        "x th",
        "Fix it %sase:",
        "Buy milk\n\n/fix",
    ] {
        let json =
            goto_json(&vault, &day_file, &["-g", "tasks"], text.len(), text);
        assert_goto_tasks_envelope(&json, text);
        assert!(json.get("initial_selection").is_none(), "{text:?}: {json}");
    }
}

#[test]
fn goto_tasks_query_stops_at_the_cursor() {
    let temp = TempDir::new("bob-cli-goto-flag-tasks-cursor");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);
    let goto = |cursor: usize, text: &str| {
        goto_json(&vault, &day_file, &["-g", "tasks"], cursor, text)
    };

    let text = "fix deep";
    let middle = goto(3, text);
    assert_goto_tasks_envelope(&middle, text);
    assert_eq!(middle["cursor"], 3, "{middle}");
    assert_eq!(middle["candidates"], goto(3, "fix")["candidates"]);
    assert_ne!(middle["candidates"], goto(8, text)["candidates"]);

    // At the start of TEXT the query is empty and every row lists.
    let start = goto(0, text);
    assert_goto_tasks_envelope(&start, text);
    assert_eq!(start["candidates"], goto(0, "")["candidates"]);

    for (cursor, text) in [(4, "fix"), (1, "é")] {
        let output =
            goto_output(&vault, &day_file, &["-g", "tasks"], cursor, text);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        assert!(
            stdout(&output).contains("--cursor must be a UTF-8 byte boundary"),
            "{}",
            format_output(&output)
        );
    }
}

#[test]
fn goto_tasks_ignores_the_all_tasks_flag() {
    let temp = TempDir::new("bob-cli-goto-flag-tasks-all");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);

    let plain = goto_json(&vault, &day_file, &["-g", "tasks"], 3, "fix");
    let all = goto_json(&vault, &day_file, &["-a", "-g", "tasks"], 3, "fix");
    assert_eq!(plain, all);
}

#[test]
fn goto_refuses_flags_from_other_completion_modes() {
    let temp = TempDir::new("bob-cli-goto-flag-conflicts");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);

    for scope in ["tasks", "notes"] {
        for flags in [
            &["--links-only"][..],
            &["--links-only", "--task-links"][..],
            &["--links-only", "--source-note", "sase.md"][..],
            &["--task-links"][..],
            &["--source-note", "sase.md"][..],
            &["--draft-candidates"][..],
            &["--open-first"][..],
            &["--next-missing-field"][..],
            &["--record-field", "visited"][..],
        ] {
            let mut args = vec!["--goto", scope];
            args.extend_from_slice(flags);
            let output = goto_output(&vault, &day_file, &args, 3, "fix");
            assert_eq!(
                output.status.code(),
                Some(2),
                "{args:?} should be a usage error:\n{}",
                format_output(&output)
            );
            assert!(
                stderr(&output).contains("--goto"),
                "{args:?} should name --goto:\n{}",
                format_output(&output)
            );
        }
    }

    // An unknown or missing scope is a usage error that lists the values.
    let output = goto_output(&vault, &day_file, &["--goto", "files"], 3, "fix");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("tasks, notes"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn goto_tasks_refuses_archived_notes() {
    let temp = TempDir::new("bob-cli-goto-flag-tasks-archived");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);

    let output = goto_output(&vault, &day_file, &["-g", "tasks", "-A"], 0, "");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json: serde_json::Value = serde_json::from_str(stdout(&output).trim())
        .expect("JSON error envelope");
    assert_eq!(json["ok"], false, "{json}");
    assert!(
        json.to_string()
            .contains("--archived-notes works only with --goto notes"),
        "{json}"
    );
}

#[test]
fn goto_tasks_human_lines_match_the_sigil_rows() {
    let temp = TempDir::new("bob-cli-goto-flag-tasks-human");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let day_file = write_worked_example(&vault);

    let output = bob_command()
        .args(["capture-complete", "-g", "tasks", "-c", "8", "-b"])
        .arg(&vault)
        .args(["--", "fix deep"])
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", BOB_NOW)
        .output()
        .expect("run human --goto completion");
    assert_success(&output);
    let out = stdout(&output);
    assert!(out.contains("task_goto"), "{out}");
    assert!(out.contains("[*] Fix deep bug  · sase.md:6"), "{out}");
}
