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
    assert_eq!(json["grammar"], 70);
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
        "`%o:` tags a new task; this item edits an existing task — press `g` on its Task Card (or edit the line) to add the tag"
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

fn assert_new_task_task_rows(json: &serde_json::Value, include_sase: bool) {
    let rows = json["candidates"].as_array().expect("candidate rows");
    let mut expected = vec!["%c", "%n", "%t", "%f", "%s", "%z", "%p", "%o"];
    if include_sase {
        expected.push("%sase:");
    }
    assert_eq!(
        rows.iter()
            .map(|row| row["token"].as_str().unwrap())
            .collect::<Vec<_>>(),
        expected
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
    // Accepting the Tag row chains into the TAGS menu at the new cursor.
    assert_eq!(tag["continuation"]["cursor"], tag["cursor_after"], "{tag}");
    assert_eq!(tag["continuation"]["next_missing_field"], false, "{tag}");
    if include_sase {
        let sase = rows.iter().find(|row| row["token"] == "%sase:").unwrap();
        assert!(sase.get("disabled_reason").is_none(), "sase: {sase}");
        assert_eq!(sase["group"], "task");
        assert_eq!(sase["kind"], "directive");
        assert_eq!(sase["name"], "SASE recipe");
        assert_eq!(sase["summary"], "Save a recipe on this task");
        assert_eq!(
            sase["detail"],
            "Type %sa to start. Writes the recipe on its own indented line."
        );
        assert_eq!(sase["replacement"], "\n  %sase: ");
        assert!(sase.get("continuation").is_none(), "sase: {sase}");
    } else {
        assert!(rows.iter().all(|row| row["token"] != "%sase:"));
    }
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
    assert_new_task_task_rows(&trailing_json, true);

    let leading = "% Fix sink";
    let leading_json = complete_json(&vault, &config, leading, 1);
    assert_new_task_task_rows(&leading_json, false);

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
    let sase_line = out
        .lines()
        .find(|line| line.split('\t').next() == Some("%sase:"))
        .unwrap_or_else(|| panic!("missing %sase: in {out}"));
    assert!(
        !sase_line.contains("nospace"),
        "%sase: should take a trailing space: {sase_line}"
    );
}

#[test]
fn tags_menu_lists_the_catalog_ranks_queries_and_explains_disabled_rows() {
    let temp = TempDir::new("bob-cli-capture-complete-tags-menu");
    let vault = temp.path().join("vault");
    write_task_target(&vault);
    let config = vault.join("completion-config.yml");
    write_priority_config(&config);
    let names = |json: &serde_json::Value| {
        json["candidates"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };

    // `%o`, `%o:`, and the `%o;` typo open the TAGS menu in catalog order
    // with nothing selected; each row replaces the whole token.
    for raw in ["Walk the dog %o", "Walk the dog %o:", "Walk the dog %o;"] {
        let json = complete_json(&vault, &config, raw, raw.len());
        assert_eq!(json["schema_version"], 1, "{raw}");
        assert_eq!(json["context"], "task_tag", "{raw}: {json}");
        assert_eq!(json["initial_selection"], "none", "{raw}");
        assert_eq!(json["query"], "", "{raw}");
        assert_eq!(json["replacement"]["start"], 13, "{raw}");
        assert_eq!(json["replacement"]["end"], raw.len(), "{raw}");
        assert_eq!(names(&json), ["agent", "off", "on", "hide"], "{raw}");
    }
    let json = complete_json(&vault, &config, "Walk the dog %o", 15);
    let agent = &json["candidates"][0];
    assert_eq!(
        agent,
        &serde_json::json!({
            "tag": "#agent",
            "name": "agent",
            "summary": "Tag this task #agent",
            "description": "Hand to a SASE agent · links it into today",
            "origin": "builtin",
            "accelerator": "a",
            "hue": "violet",
            "replacement": "%o:agent",
            "cursor_after": "Walk the dog %o:agent".len(),
        })
    );
    // `#off` and `#hide` paint the muted tag ink: no hue on the wire. A
    // row without a claimed letter underlines its shortest proving query;
    // `#on` has none, since only its whole name identifies it.
    let off = &json["candidates"][1];
    assert_eq!(off["tag"], "#off");
    assert!(off.get("hue").is_none(), "{off}");
    assert_eq!(off["accelerator"], "of", "{off}");
    assert!(json["candidates"][4].get("accelerator").is_none(), "{json}");
    assert!(json.get("auto_apply").is_none(), "{json}");

    // A typed query ranks accelerator, exact, prefix, segment, substring,
    // and preselects the best row.
    let raw = "Walk the dog %o:a";
    let json = complete_json(&vault, &config, raw, raw.len());
    assert_eq!(names(&json), ["agent"]);
    assert!(json.get("initial_selection").is_none(), "{json}");
    assert_eq!(json["query"], "a");
    let raw = "Walk the dog %o:res";
    let json = complete_json(&vault, &config, raw, raw.len());
    assert_eq!(names(&json), Vec::<String>::new());
    assert!(json.get("auto_apply").is_none());

    // A typed name that identifies one tag adds the additive `auto_apply`
    // proposal: the row to accept, the token minus its last character to
    // peel back to, and the rest of the name to absorb as it is typed.
    for (raw, index, peel, overtype) in [
        ("Walk the dog %o:a", 0, "%o:", "gent"),
        ("Walk the dog %o:of", 0, "%o:o", "f"),
    ] {
        let json = complete_json(&vault, &config, raw, raw.len());
        assert_eq!(
            json["auto_apply"],
            serde_json::json!({
                "index": index,
                "peel": {"text": peel, "cursor_after": 13 + peel.len()},
                "overtype": overtype,
            }),
            "{raw}: {json}"
        );
    }
    // `o` starts both clock tags, and an exact name is already complete.
    for raw in [
        "Walk the dog %o:o",
        "Walk the dog %o:on",
        "Walk the dog %o:agent",
    ] {
        let json = complete_json(&vault, &config, raw, raw.len());
        assert!(json.get("auto_apply").is_none(), "{raw}: {json}");
    }

    // An exact complete tag at the token end selects nothing, so Return
    // submits, even when it prefixes longer names.
    for raw in ["Walk the dog %o:on", "Walk the dog %o:agent"] {
        let json = complete_json(&vault, &config, raw, raw.len());
        assert_eq!(json["initial_selection"], "none", "{raw}: {json}");
    }

    // Disabled rows stay visible with the resolver's reason.
    let raw = "Walk the dog %o:off %o:";
    let json = complete_json(&vault, &config, raw, raw.len());
    let rows = json["candidates"].as_array().expect("rows");
    let reason = |name: &str| {
        rows.iter()
            .find(|row| row["name"] == name)
            .and_then(|row| row["disabled_reason"].as_str())
            .map(str::to_string)
    };
    assert_eq!(
        reason("on").as_deref(),
        Some("`%o:on` and `%o:off` are both clock tags — keep one")
    );
    assert!(reason("off").is_some_and(|reason| reason.contains("(%o:off)")));
    assert_eq!(reason("hide"), None);
    let on = rows.iter().find(|row| row["name"] == "on").unwrap();
    assert_eq!(on["replacement"], "", "{on}");

    let raw = "Walk the dog #on %o:";
    let json = complete_json(&vault, &config, raw, raw.len());
    let off = &json["candidates"][1];
    assert_eq!(
        off["disabled_reason"],
        "`%o:off` makes this task off-clock, but `#on` keeps it on the clock — keep one"
    );

    // The colon link retains its existing behavior and refuses every tag.
    let raw = "@jobs:later %o:";
    let json = complete_json(&vault, &config, raw, raw.len());
    let rows = json["candidates"].as_array().expect("rows");
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|row| row["disabled_reason"]
        .as_str()
        .is_some_and(
            |reason| reason.contains("this item edits an existing task")
        )));
    assert_eq!(json["initial_selection"], "none", "{json}");

    // Only an explicit plus target gets the tag-only exception. The menus
    // use the draft shape and catalog; they do not inspect the stored line.
    let raw = "@jobs+later %";
    let json = complete_json(&vault, &config, raw, raw.len());
    assert_eq!(json["context"], "directive", "{json}");
    let row = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["token"] == "%o")
        .unwrap();
    assert!(row.get("disabled_reason").is_none(), "{row}");
    assert_eq!(row["replacement"], "%o:");

    let raw = "@jobs+later %o:";
    let json = complete_json(&vault, &config, raw, raw.len());
    assert_eq!(json["context"], "task_tag", "{raw}: {json}");
    let candidate = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "agent")
        .unwrap_or_else(|| panic!("missing agent: {json}"));
    assert!(candidate.get("disabled_reason").is_none(), "{candidate}");
    let raw = "@jobs+later %o:agent_p";
    let retired = complete_json(&vault, &config, raw, raw.len());
    assert_eq!(retired["context"], "task_tag");
    assert_eq!(names(&retired), Vec::<String>::new());
    assert!(retired.get("auto_apply").is_none());

    // Malformed spellings keep the directive menu's teaching row.
    let raw = "Walk the dog %oagent";
    let json = complete_json(&vault, &config, raw, raw.len());
    assert_eq!(json["context"], "directive");
    assert_eq!(
        json["candidates"][0]["disabled_reason"],
        "`%oagent` is invalid: write `%o:agent`"
    );

    // Leading-edge `%o:` on a multibyte draft keeps UTF-8-safe offsets and
    // adds no trailing space.
    let multi = "%o: é Fix sink";
    let value = complete_json(&vault, &config, multi, 3);
    assert_eq!(value["context"], "task_tag", "{value}");
    let hide = value["candidates"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["name"] == "hide")
        .expect("hide row")
        .clone();
    assert_eq!(hide["replacement"], "%o:hide", "{hide}");
    assert_eq!(hide["cursor_after"], 7, "{hide}");
}

#[test]
fn existing_task_tags_expand_unique_matches_in_cli_json() {
    let temp = TempDir::new("bob-cli-capture-complete-existing-tags-expand");
    let vault = temp.path().join("vault");
    write_task_target(&vault);
    let config = vault.join("completion-config.yml");
    write_file(&config, "");

    let auto_apply = |raw: &str, peel: &str, overtype: &str| {
        let json = complete_json(&vault, &config, raw, raw.len());
        let token_start = raw.rfind("%o").expect("token");
        assert_eq!(
            json["auto_apply"],
            serde_json::json!({
                "index": 0,
                "peel": {
                    "text": peel,
                    "cursor_after": token_start + peel.len(),
                },
                "overtype": overtype,
            }),
            "{raw}: {json}"
        );
    };
    auto_apply("@jobs+later %o:a", "%o:", "gent");
    auto_apply("@jobs+later %o:ag", "%o:a", "ent");
    for raw in ["@jobs+later %o:p", "@jobs+later %o:agent_p"] {
        let json = complete_json(&vault, &config, raw, raw.len());
        assert!(json.get("auto_apply").is_none(), "{raw}: {json}");
    }
    auto_apply("@jobs+later %o:h", "%o:", "ide");
    auto_apply("@jobs+a @jobs+b %o:h", "%o:", "ide");

    let leading = "%o:h @jobs+later";
    let json = complete_json(&vault, &config, leading, 4);
    assert_eq!(
        json["auto_apply"],
        serde_json::json!({
            "index": 0,
            "peel": {"text": "%o:", "cursor_after": 3},
            "overtype": "ide",
        }),
        "{json}"
    );

    for raw in ["@jobs:later %o:h", "@jobs+later! %o:h"] {
        let json = complete_json(&vault, &config, raw, raw.len());
        assert!(json.get("auto_apply").is_none(), "{raw}: {json}");
    }
}

#[test]
fn tags_menu_refuses_agent_tags_while_an_agent_signs() {
    let temp = TempDir::new("bob-cli-capture-complete-tags-agent");
    let vault = temp.path().join("vault");
    write_task_target(&vault);
    let config = vault.join("completion-config.yml");
    write_file(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");
    let raw = "Walk the dog %o:";
    let output = bob_command()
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
        .env("BOB_TEST_AGENT_NAME", "tester")
        .output()
        .expect("run agent TAGS completion");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("completion JSON");
    let rows = json["candidates"].as_array().expect("rows");
    assert_eq!(
        rows[0]["name"], "agent",
        "the active agent tag is the first row"
    );
    assert_eq!(
        rows[0]["disabled_reason"],
        "agents cannot request agents — ask Bryan to add `#agent`"
    );
    assert!(rows[1..]
        .iter()
        .all(|row| row.get("disabled_reason").is_none()));
    // Refused agent rows lose their underline and never expand; `a` stays
    // claimed by `#agent`, so it reaches no other tag either.
    assert!(rows[0].get("accelerator").is_none());
    let signed = |raw: &str| {
        let output = bob_command()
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
            .env("BOB_TEST_AGENT_NAME", "tester")
            .output()
            .expect("run signed TAGS completion");
        assert_success(&output);
        serde_json::from_str::<serde_json::Value>(stdout(&output).trim())
            .expect("completion JSON")
    };
    for raw in ["Walk the dog %o:a", "@jobs+later %o:a", "@jobs+later %o:p"] {
        let json = signed(raw);
        assert!(json.get("auto_apply").is_none(), "{raw}: {json}");
    }
    assert!(signed("Walk the dog %o:h").get("auto_apply").is_some());
    assert!(signed("@jobs+later %o:h").get("auto_apply").is_some());
    let existing = signed("@jobs+later %o:");
    assert_eq!(existing["context"], "task_tag", "{existing}");
    let existing_rows = existing["candidates"].as_array().unwrap();
    assert!(
        existing_rows[0]["disabled_reason"]
            .as_str()
            .is_some_and(|reason| {
                reason.contains("agents cannot request agents")
            }),
        "{existing}"
    );
    assert!(
        existing_rows[1..]
            .iter()
            .all(|row| row.get("disabled_reason").is_none()),
        "{existing}"
    );
    // Without a signer the same rows are enabled.
    let unsigned = complete_json(&vault, &config, raw, raw.len());
    assert!(unsigned["candidates"]
        .as_array()
        .expect("rows")
        .iter()
        .all(|row| row.get("disabled_reason").is_none()));
}

#[test]
fn tags_shell_group_completes_whole_tag_tokens() {
    let temp = TempDir::new("bob-cli-capture-complete-tags-shell");
    let vault = temp.path().join("vault");
    write_task_target(&vault);
    let config = vault.join("completion-config.yml");
    write_priority_config(&config);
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
        .arg("%o:a")
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-11-30 12:00:00")
        .output()
        .expect("run TAGS shell completion");
    assert_success(&shell);
    let out = stdout(&shell);
    let tokens = out
        .lines()
        .filter(|line| !line.starts_with('!'))
        .map(|line| {
            let fields = line.split('\t').collect::<Vec<_>>();
            assert!(fields.contains(&"tags"), "{line}");
            assert!(!fields.contains(&"nospace"), "{line}");
            fields[0].to_string()
        })
        .collect::<Vec<_>>();
    assert_eq!(tokens, ["%o:agent"]);
}
