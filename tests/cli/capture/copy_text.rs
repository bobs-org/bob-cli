//! `bob capture -y/--copy-text` contract.

use crate::support::*;
use serde_json::Value;
use std::{fs, path::Path};

const NOW: &str = "2026-10-24 09:30:00";
const TEMPLATE: &str = "the ^{block_id} task in the {path} file";

fn write_copy_config(temp: &TempDir, template: &str) -> std::path::PathBuf {
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        &format!("capture:\n  copy_template: {template:?}\n"),
    );
    config
}

fn vault_with_health(
    name: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    write_toggle_task_settings(&vault);
    write_file(&vault.join("mac_inbox.md"), "# Tasks\n");
    write_file(
        &vault.join("health.md"),
        "---\ntype: [[area]]\n---\n## Tasks\n",
    );
    write_file(&vault.join("cash.md"), "---\ntype: \"[[area]]\"\n---\n");
    let day_file = vault.join("20261024.md");
    write_file(&day_file, "## Pomodoros\n- [ ] (**0900-0930**) — WORK\n");
    (temp, vault, day_file)
}

fn capture_json(
    vault: &Path,
    day_file: &Path,
    config: &Path,
    extra: &[&str],
    draft: &str,
) -> std::process::Output {
    let mut command = bob_command();
    command
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json");
    for arg in extra {
        command.arg(arg);
    }
    command
        .arg("--")
        .arg(draft)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", config)
        .output()
        .expect("run capture")
}

fn capture_human(
    vault: &Path,
    day_file: &Path,
    config: &Path,
    extra: &[&str],
    draft: &str,
) -> std::process::Output {
    let mut command = bob_command();
    command.arg("capture").arg("-b").arg(vault);
    for arg in extra {
        command.arg(arg);
    }
    command
        .arg("--")
        .arg(draft)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", config)
        .output()
        .expect("run capture")
}

fn parse_json(output: &std::process::Output) -> Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("stdout should be JSON: {error}\n{}", format_output(output))
    })
}

fn remove_dry_run(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("dry_run");
            for value in object.values_mut() {
                remove_dry_run(value);
            }
        }
        Value::Array(values) => {
            for value in values {
                remove_dry_run(value);
            }
        }
        _ => {}
    }
}

fn expected_copy(path: &Path, block_id: &str) -> String {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let rendered_path = if path == home.as_path() {
        "~".to_string()
    } else if let Ok(suffix) = path.strip_prefix(&home) {
        format!("~/{}", suffix.display())
    } else {
        path.display().to_string()
    };
    format!("the ^{block_id} task in the {rendered_path} file")
}

#[test]
fn copy_text_supported_without_the_flag() {
    let (temp, vault, day_file) =
        vault_with_health("bob-cli-copy-text-supported");
    let config = write_copy_config(&temp, TEMPLATE);
    let output = capture_json(&vault, &day_file, &config, &[], "buy milk");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["copy_text"]["supported"], true);
    assert!(json["copy_text"].get("template").is_none(), "{json}");
    assert!(json["copy_text"].get("texts").is_none(), "{json}");
}

#[test]
fn copy_text_single_routed_task_json_and_human() {
    let (temp, vault, day_file) = vault_with_health("bob-cli-copy-text-routed");
    let config = write_copy_config(&temp, TEMPLATE);
    let health = vault.join("health.md");
    let json_out = capture_json(
        &vault,
        &day_file,
        &config,
        &["-y"],
        "Call the bank @health^call-the-bank",
    );
    assert_success(&json_out);
    let json = parse_json(&json_out);
    assert_eq!(json["copy_text"]["supported"], true);
    assert_eq!(json["copy_text"]["template"], TEMPLATE);
    let texts = json["copy_text"]["texts"].as_array().expect("texts");
    assert_eq!(texts.len(), 1, "{json}");
    assert_eq!(texts[0]["item"], 0);
    assert_eq!(texts[0]["relative_path"], "health.md");
    assert_eq!(texts[0]["block_id"], "call-the-bank");
    assert_eq!(texts[0]["text"], expected_copy(&health, "call-the-bank"));

    let human = capture_human(
        &vault,
        &day_file,
        &config,
        &["-y"],
        "Call the doctor @health^call-the-doctor",
    );
    assert_success(&human);
    let expected = expected_copy(&health, "call-the-doctor");
    assert!(
        stdout(&human).contains(&format!("⧉ {expected}")),
        "{}",
        format_output(&human)
    );
}

#[test]
fn copy_text_mixed_pomodoro_copies_only_the_task() {
    let (temp, vault, day_file) = vault_with_health("bob-cli-copy-text-mixed");
    let config = write_copy_config(&temp, TEMPLATE);
    let output = capture_json(
        &vault,
        &day_file,
        &config,
        &["-y"],
        "Call the bank @mac_inbox^call-the-bank\n\n+",
    );
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["captures"].as_array().map(Vec::len), Some(2), "{json}");
    let texts = json["copy_text"]["texts"].as_array().expect("texts");
    assert_eq!(texts.len(), 1, "{json}");
    assert_eq!(texts[0]["item"], 0);
    assert_eq!(texts[0]["block_id"], "call-the-bank");
    assert_eq!(texts[0]["relative_path"], "mac_inbox.md");
}

#[test]
fn copy_text_without_a_new_task_refuses_and_writes_nothing() {
    let (temp, vault, day_file) =
        vault_with_health("bob-cli-copy-text-needs-task");
    let config = write_copy_config(&temp, TEMPLATE);
    let inbox = vault.join("mac_inbox.md");
    let before = fs::read_to_string(&inbox).expect("inbox");
    let output =
        capture_json(&vault, &day_file, &config, &["-y"], "jot this %n");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["code"], "copy_needs_task");
    assert!(
        json["error"]
            .as_str()
            .is_some_and(|error| error.contains("creates a task")),
        "{json}"
    );
    assert_eq!(fs::read_to_string(&inbox).expect("inbox"), before);
    assert_eq!(
        fs::read_to_string(&day_file).expect("day"),
        "## Pomodoros\n- [ ] (**0900-0930**) — WORK\n"
    );
}

#[test]
fn copy_text_unset_template_refuses_and_writes_nothing() {
    let (_temp, vault, day_file) = vault_with_health("bob-cli-copy-text-unset");
    let inbox = vault.join("mac_inbox.md");
    let before = fs::read_to_string(&inbox).expect("inbox");
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("-y")
        .arg("--")
        .arg("Call the bank ^call-the-bank")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run capture");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["code"], "copy_template_unset");
    let error = json["error"].as_str().expect("error");
    assert!(error.contains("capture.copy_template"), "{error}");
    assert!(error.contains(TEST_MISSING_CONFIG_FILE), "{error}");
    assert_eq!(fs::read_to_string(&inbox).expect("inbox"), before);
}

#[test]
fn copy_text_invalid_template_refuses_and_writes_nothing() {
    let (temp, vault, day_file) =
        vault_with_health("bob-cli-copy-text-invalid");
    let config = write_copy_config(&temp, "{nope}");
    let inbox = vault.join("mac_inbox.md");
    let before = fs::read_to_string(&inbox).expect("inbox");
    let output = capture_json(
        &vault,
        &day_file,
        &config,
        &["-y"],
        "Call the bank ^call-the-bank",
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["code"], "copy_template_invalid");
    let error = json["error"].as_str().expect("error");
    assert!(error.contains("unknown variable {nope}"), "{error}");
    assert_eq!(fs::read_to_string(&inbox).expect("inbox"), before);
}

#[test]
fn copy_text_missing_block_id_refuses_with_a_rewrite() {
    let (temp, vault, day_file) =
        vault_with_health("bob-cli-copy-text-missing-id");
    let config = write_copy_config(&temp, TEMPLATE);
    let inbox = vault.join("mac_inbox.md");
    let health = vault.join("health.md");
    let before_inbox = fs::read_to_string(&inbox).expect("inbox");
    let before_health = fs::read_to_string(&health).expect("health");
    let output = capture_json(
        &vault,
        &day_file,
        &config,
        &["-y"],
        "Call the bank @health",
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["code"], "copy_needs_block_id");
    let error = json["error"].as_str().expect("error");
    assert!(error.contains("Call the bank"), "{error}");
    assert!(error.contains("@health^call-bank"), "{error}");
    assert_eq!(fs::read_to_string(&inbox).expect("inbox"), before_inbox);
    assert_eq!(fs::read_to_string(&health).expect("health"), before_health);
}

#[test]
fn copy_text_new_task_keeps_its_own_location_when_inbox_routes() {
    let (temp, vault, day_file) =
        vault_with_health("bob-cli-copy-text-inbox-route");
    write_file(
        &vault.join("mac_inbox.md"),
        concat!(
            "---\n",
            "type: [[area]]\n",
            "parent: [[inbox]]\n",
            "---\n",
            "## Tasks\n",
            "- [ ] #task Route me ^route-task\n",
        ),
    );
    write_file(&vault.join("inbox.md"), "# Inbox\n");
    let config = write_copy_config(&temp, TEMPLATE);
    let output = capture_json(
        &vault,
        &day_file,
        &config,
        &["-y", "-i", "1=health"],
        "Brand new @mac_inbox^brand-new\n\n@mac_inbox:route-task",
    );
    assert_success(&output);
    let json = parse_json(&output);
    let texts = json["copy_text"]["texts"].as_array().expect("texts");
    assert_eq!(texts.len(), 1, "{json}");
    assert_eq!(texts[0]["item"], 0);
    assert_eq!(texts[0]["relative_path"], "mac_inbox.md");
    assert_eq!(texts[0]["block_id"], "brand-new");
    assert_eq!(
        texts[0]["text"],
        expected_copy(&vault.join("mac_inbox.md"), "brand-new")
    );
}

#[test]
fn copy_text_project_note_uses_prj_and_the_new_note() {
    let (temp, vault, day_file) =
        vault_with_health("bob-cli-copy-text-project");
    let config = write_copy_config(&temp, TEMPLATE);
    let output = capture_json(
        &vault,
        &day_file,
        &config,
        &["-y"],
        "Ship it @cash^ship@",
    );
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "project_note", "{json}");
    let texts = json["copy_text"]["texts"].as_array().expect("texts");
    assert_eq!(texts.len(), 1, "{json}");
    assert_eq!(texts[0]["block_id"], "prj");
    assert_eq!(texts[0]["relative_path"], "cash_ship.md");
    assert_eq!(
        texts[0]["text"],
        expected_copy(&vault.join("cash_ship.md"), "prj")
    );
}

#[test]
fn copy_text_template_bulk_is_one_entry_per_row_in_order() {
    let (temp, vault, day_file) =
        vault_with_health("bob-cli-copy-text-template");
    let config = write_copy_config(&temp, TEMPLATE);
    let draft = concat!(
        "Call {0} @health^{1} %t\n\n",
        "Bank call-the-bank\n",
        "Doctor call-the-doctor\n",
    );
    let output = capture_json(&vault, &day_file, &config, &["-y"], draft);
    assert_success(&output);
    let json = parse_json(&output);
    let texts = json["copy_text"]["texts"].as_array().expect("texts");
    assert_eq!(texts.len(), 2, "{json}");
    assert_eq!(texts[0]["item"], 0);
    assert_eq!(texts[0]["block_id"], "call-the-bank");
    assert_eq!(texts[1]["item"], 1);
    assert_eq!(texts[1]["block_id"], "call-the-doctor");
    assert_eq!(texts[0]["relative_path"], "health.md");
    assert_eq!(texts[1]["relative_path"], "health.md");
}

#[test]
fn copy_text_dry_run_json_matches_real_run_except_dry_run() {
    let (temp, vault, day_file) =
        vault_with_health("bob-cli-copy-text-dry-run");
    let config = write_copy_config(&temp, TEMPLATE);
    let draft = "Call the bank @health^call-the-bank";
    let preview =
        capture_json(&vault, &day_file, &config, &["-y", "-d"], draft);
    assert_success(&preview);
    let committed = capture_json(&vault, &day_file, &config, &["-y"], draft);
    assert_success(&committed);
    let mut preview_json = parse_json(&preview);
    let mut committed_json = parse_json(&committed);
    remove_dry_run(&mut preview_json);
    remove_dry_run(&mut committed_json);
    assert_eq!(preview_json, committed_json);
}

#[test]
fn copy_text_flag_guard_accepts_short_and_long() {
    let (temp, vault, day_file) =
        vault_with_health("bob-cli-copy-text-flag-guard");
    let config = write_copy_config(&temp, TEMPLATE);
    for (flag, draft) in [
        ("-y", "Call the bank @health^call-the-bank"),
        ("--copy-text", "Call the doctor @health^call-the-doctor"),
    ] {
        let output = capture_json(&vault, &day_file, &config, &[flag], draft);
        assert_success(&output);
        let json = parse_json(&output);
        assert_eq!(json["copy_text"]["supported"], true, "{flag}: {json}");
        assert!(json["copy_text"]["texts"].is_array(), "{flag}: {json}");
    }

    let rejected = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("json")
        .arg("--copy-text-x")
        .arg("--")
        .arg("hello")
        .env("BOB_DAY_FILE", &day_file)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run capture with unknown flag");
    assert_eq!(
        rejected.status.code(),
        Some(2),
        "{}",
        format_output(&rejected)
    );
    let json = parse_json(&rejected);
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"], "unexpected argument '--copy-text-x' found");
}
