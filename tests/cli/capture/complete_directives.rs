//! Capture completion's additive Task directive JSON and human output.

use crate::support::*;

fn write_task_target(vault: &std::path::Path) {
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
            "customStatuses": []
          }
        }"##,
    );
    write_file(&vault.join("jobs.md"), "- [*] #task Later ^later\n");
}

#[test]
fn task_directive_menu_keeps_the_v1_json_contract_and_human_rows() {
    let temp = TempDir::new("bob-cli-capture-complete-task-directives");
    let vault = temp.path().join("vault");
    write_task_target(&vault);
    let config = vault.join("completion-config.yml");
    write_file(&config, "");
    let raw = "@jobs:later %";

    let json_output = bob_command()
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
        .env("BOB_NOW", "2026-11-30 12:00:00")
        .output()
        .expect("run Task directive JSON completion");
    assert_success(&json_output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&json_output).trim())
            .expect("completion JSON");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["grammar"], 50);
    assert_eq!(json["context"], "directive");
    assert_eq!(json["initial_selection"], "none");
    let rows = json["candidates"].as_array().expect("candidate rows");
    assert_eq!(
        rows.iter()
            .map(|row| row["token"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["%c", "%n", "%t", "%f", "%s", "%z", "%p", "%o"]
    );
    let tag = rows.iter().find(|row| row["token"] == "%o").unwrap();
    assert_eq!(tag["kind"], "task_tag");
    assert_eq!(
        tag["disabled_reason"],
        "`%o:` tags a new task; this item edits an existing task — edit the task line to add the tag"
    );
    assert_eq!(tag["replacement"], "");
    let snooze = rows.iter().find(|row| row["token"] == "%z").unwrap();
    assert_eq!(snooze["group"], "task");
    assert_eq!(snooze["kind"], "directive");
    assert_eq!(snooze["replacement"], "%z");
    assert_eq!(snooze["continuation"]["next_missing_field"], false);
    assert_eq!(
        snooze["continuation"]["cursor"].as_u64(),
        Some(raw.len() as u64 + 1)
    );

    let human_output = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(&vault)
        .arg("-c")
        .arg(raw.len().to_string())
        .arg("--")
        .arg(raw)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-11-30 12:00:00")
        .output()
        .expect("run Task directive human completion");
    assert_success(&human_output);
    let human = stdout(&human_output);
    assert!(human.contains("Fresh Next"), "{human}");
    assert!(human.contains("Defer this task"), "{human}");
    assert!(human.contains("Wake later today"), "{human}");
}

fn write_priority_config(path: &std::path::Path) {
    write_file(
        path,
        concat!(
            "properties:\n",
            "  - name: Priority\n",
            "    values: priority\n",
            "    schedules: scheduled\n",
            "    levels:\n",
            "      - label: Urgent\n",
            "        value: high\n",
            "        min_days: 1\n",
            "        max_days: 2\n",
            "      - label: Later\n",
            "        value: low\n",
            "        min_days: 4\n",
            "        max_days: 8\n",
        ),
    );
}

fn complete_json(
    vault: &std::path::Path,
    config: &std::path::Path,
    raw: &str,
    cursor: usize,
) -> serde_json::Value {
    let output = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(vault)
        .arg("-c")
        .arg(cursor.to_string())
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(raw)
        .env("BOB_CONFIG_FILE", config)
        .env("BOB_NOW", "2026-11-30 12:00:00")
        .output()
        .expect("run new-task directive JSON completion");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("completion JSON")
}

fn assert_new_task_task_rows(json: &serde_json::Value) {
    let rows = json["candidates"].as_array().expect("candidate rows");
    assert_eq!(
        rows.iter()
            .map(|row| row["token"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["%c", "%n", "%t", "%f", "%s", "%z", "%p", "%o"]
    );
    for token in ["%f", "%s", "%z", "%p"] {
        let row = rows.iter().find(|row| row["token"] == token).unwrap();
        assert!(row.get("disabled_reason").is_none(), "{token}: {row}");
        assert_eq!(row["group"], "task");
        assert_eq!(row["kind"], "directive");
        assert_eq!(
            row["continuation"]["cursor"], row["cursor_after"],
            "{token}"
        );
        assert_eq!(row["continuation"]["next_missing_field"], false);
    }
    let tag = rows.iter().find(|row| row["token"] == "%o").unwrap();
    assert!(tag.get("disabled_reason").is_none(), "tag: {tag}");
    assert_eq!(tag["group"], "task");
    assert_eq!(tag["kind"], "task_tag");
    assert_eq!(tag["name"], "Tag");
    assert_eq!(tag["summary"], "Add a tag to this task");
    assert_eq!(tag["replacement"], "%o:");
    assert_eq!(
        tag["cursor_after"].as_u64(),
        Some(json["replacement"]["start"].as_u64().unwrap() + 3),
        "tag: {tag}"
    );
    assert!(
        tag.get("continuation").is_none() || tag["continuation"].is_null(),
        "tag: {tag}"
    );
}

#[test]
fn new_task_bare_percent_enables_task_directive_rows() {
    let temp = TempDir::new("bob-cli-capture-complete-new-task-percent");
    let vault = temp.path().join("vault");
    write_task_target(&vault);
    let config = vault.join("completion-config.yml");
    write_priority_config(&config);

    let trailing = "Fix sink %";
    let trailing_json =
        complete_json(&vault, &config, trailing, trailing.len());
    assert_new_task_task_rows(&trailing_json);

    let leading = "% Fix sink";
    let leading_json = complete_json(&vault, &config, leading, 1);
    assert_new_task_task_rows(&leading_json);

    let shell = bob_completion_command()
        .arg("__complete")
        .arg("zsh")
        .arg("--protocol")
        .arg("1")
        .arg("--")
        .arg("bob")
        .arg("capture")
        .arg("Fix")
        .arg("sink")
        .arg("%")
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-11-30 12:00:00")
        .output()
        .expect("run new-task directive shell completion");
    assert_success(&shell);
    let out = stdout(&shell);
    for token in ["%f", "%s", "%z", "%p"] {
        let line = out
            .lines()
            .find(|line| line.split('\t').next() == Some(token))
            .unwrap_or_else(|| panic!("missing {token} in {out}"));
        assert!(
            line.ends_with("\tnospace")
                || line.split('\t').nth(3) == Some("nospace"),
            "{token} should be nospace: {line}"
        );
    }
    // The Tag row's `%o:` keeps typing: the tag name follows.
    let tag_line = out
        .lines()
        .find(|line| line.split('\t').next() == Some("%o:"))
        .unwrap_or_else(|| panic!("missing %o: in {out}"));
    assert!(
        tag_line.ends_with("\tnospace")
            || tag_line.split('\t').nth(3) == Some("nospace"),
        "%o: should be nospace: {tag_line}"
    );
}

#[test]
fn tag_query_and_disabled_rows_cover_refusals_and_accept() {
    let temp = TempDir::new("bob-cli-capture-complete-tag-row");
    let vault = temp.path().join("vault");
    write_task_target(&vault);
    let config = vault.join("completion-config.yml");
    write_priority_config(&config);

    // Query `o` on a new task offers the one enabled Tag row.
    let raw = "Walk the dog %o";
    let json = complete_json(&vault, &config, raw, raw.len());
    assert_eq!(json["schema_version"], 1);
    let rows = json["candidates"].as_array().expect("rows");
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["token"], "%o");
    assert_eq!(row["group"], "task");
    assert_eq!(row["kind"], "task_tag");
    assert!(row.get("disabled_reason").is_none(), "{row}");
    assert_eq!(row["replacement"], "%o:");
    assert_eq!(row["cursor_after"], "Walk the dog %o:".len());
    assert!(
        row.get("continuation").is_none() || row["continuation"].is_null(),
        "{row}"
    );

    // `%o:` and a partial name offer no rows yet.
    for raw in ["Walk the dog %o:", "Walk the dog %o:of"] {
        let json = complete_json(&vault, &config, raw, raw.len());
        assert_eq!(json["context"], "directive", "{raw}: {json}");
        assert_eq!(json["candidates"], serde_json::json!([]), "{raw}");
    }

    // Existing-task item disables the Tag row with the shape copy.
    let eraw = "@jobs:later %o";
    let existing = complete_json(&vault, &config, eraw, eraw.len());
    let erows = existing["candidates"].as_array().expect("rows");
    let erow = erows.iter().find(|r| r["token"] == "%o").expect("%o row");
    let reason = erow["disabled_reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("existing task") && reason.contains("%o:"),
        "{erow}"
    );

    // Several distinct tags compose, so a tagged line keeps the row open.
    let tagged = "Walk %o:off %o";
    let value = complete_json(&vault, &config, tagged, tagged.len());
    let row = &value["candidates"][0];
    assert!(row.get("disabled_reason").is_none(), "{row}");

    // Leading-edge `%o` on a multibyte draft inserts `%o:` with no
    // trailing space and a UTF-8-safe cursor.
    let multi = "%o é Fix sink";
    let value = complete_json(&vault, &config, multi, 2);
    let mrow = value["candidates"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["token"] == "%o")
        .expect("%o row")
        .clone();
    assert!(mrow.get("disabled_reason").is_none(), "{mrow}");
    assert_eq!(mrow["replacement"], "%o:", "{mrow}");
    assert_eq!(mrow["cursor_after"], 3, "{mrow}");
}
