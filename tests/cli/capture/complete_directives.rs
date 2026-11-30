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
    assert_eq!(json["grammar"], 36);
    assert_eq!(json["context"], "directive");
    assert_eq!(json["initial_selection"], "none");
    let rows = json["candidates"].as_array().expect("candidate rows");
    assert_eq!(
        rows.iter()
            .map(|row| row["token"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["%c", "%n", "%t", "%f", "%s", "%z", "%p"]
    );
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
