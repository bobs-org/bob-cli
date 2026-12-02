//! `bob gaps offer` client protocol.

use crate::support::*;
use serde_json::Value;
use std::process::Output;

const NOW: &str = "2026-12-02 12:30:00";

fn vault() -> TempDir {
    let vault = TempDir::new("bob-cli-gap-notes-offer");
    write_file(
        &vault
            .path()
            .join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{"taskFormat":"dataview","globalFilter":"#task"}"##,
    );
    vault
}

fn write_today(root: &std::path::Path, body: &str) {
    write_file(
        &root.join("2026/20261202.md"),
        &format!("# 2026-12-02\n\n{body}"),
    );
}

fn fixture(body: &str) -> (TempDir, std::path::PathBuf) {
    let vault = vault();
    write_today(vault.path(), body);
    let config = vault.path().join("bob-config.yml");
    write_file(&config, "timezone: America/New_York\n");
    (vault, config)
}

fn run(
    vault: &std::path::Path,
    config: &std::path::Path,
    args: &[&str],
) -> Output {
    bob_command()
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", NOW)
        .env("BOB_CONFIG_FILE", config)
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob gaps offer")
}

fn json(
    vault: &std::path::Path,
    config: &std::path::Path,
    args: &[&str],
) -> Value {
    let output = run(vault, config, args);
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("valid JSON")
}

#[test]
fn start_line_offers_the_settled_back_gap() {
    let (vault, config) = fixture(
        "## Pomodoros\n\n\
         - [x] (**0800-0900** [t:: 60m]) — MEET\n\
         - [ ] (**1100-1125** [t:: 25m]) — BUILD\n",
    );
    let value = json(
        vault.path(),
        &config,
        &["gaps", "offer", "-l", "6", "-f", "json"],
    );
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["threshold_minutes"], 15);
    assert_eq!(value["offer"]["key"], "2026-12-02@0900");
    assert_eq!(value["offer"]["pin"], "0900");
    assert_eq!(value["offer"]["start"], "09:00");
    assert_eq!(value["offer"]["end"], "11:00");
    assert_eq!(value["offer"]["open"], false);
    assert_eq!(value["offer"]["minutes"], 120);
    assert_eq!(value["offer"]["fill"], "x=~0900");
    assert_eq!(value["offer"]["after"]["running"], true);
    assert_eq!(
        value["offer"]["display"]["kicker"],
        "GAP · 09:00–11:00 · 2h 00m"
    );
}

#[test]
fn late_close_offers_the_open_tail_and_on_time_close_is_silent() {
    let (vault, config) =
        fixture("## Pomodoros\n\n- [x] (**0800-0900** [t:: 60m]) — MEET\n");
    let late = json(
        vault.path(),
        &config,
        &["gaps", "offer", "-l", "5", "-f", "json"],
    );
    assert_eq!(late["offer"]["key"], "2026-12-02@0900");
    assert_eq!(late["offer"]["open"], true);
    assert_eq!(late["offer"]["after"], Value::Null);
    assert_eq!(
        late["offer"]["display"]["kicker"],
        "OPEN GAP · since 09:00 · 3h 30m"
    );

    let (on_time_vault, on_time_config) =
        fixture("## Pomodoros\n\n- [x] (**0800-1230** [t:: 270m]) — MEET\n");
    let on_time = json(
        on_time_vault.path(),
        &on_time_config,
        &["gaps", "offer", "-l", "5", "-f", "json"],
    );
    assert_eq!(on_time["ok"], true);
    assert!(on_time["offer"].is_null());
}

#[test]
fn non_ledger_line_and_earlier_close_are_silent() {
    let (vault, config) = fixture(
        "## Pomodoros\n\n\
         - [x] (**0800-0830** [t:: 30m]) — MEET\n\
         - [x] (**1000-1100** [t:: 60m]) — BUILD\n",
    );
    let heading = json(
        vault.path(),
        &config,
        &["gaps", "offer", "-l", "3", "-f", "json"],
    );
    assert!(heading["offer"].is_null());
    let earlier = json(
        vault.path(),
        &config,
        &["gaps", "offer", "-l", "5", "-f", "json"],
    );
    assert!(earlier["offer"].is_null());
}

#[test]
fn noted_back_gap_is_silent_and_off_disables_offers() {
    let (vault, config) = fixture(
        "## Pomodoros\n\n\
         - [x] (**0800-0900** [t:: 60m]) — MEET\n\
         - [ ] (**1100-1125** [t:: 25m]) — BUILD\n\
         ## Gaps\n\n\
         - **0930** lunch\n",
    );
    let noted = json(
        vault.path(),
        &config,
        &["gaps", "offer", "-l", "6", "-f", "json"],
    );
    assert!(noted["offer"].is_null());

    let (off_vault, off_config) = fixture(
        "## Pomodoros\n\n\
         - [x] (**0800-0900** [t:: 60m]) — MEET\n\
         - [ ] (**1100-1125** [t:: 25m]) — BUILD\n",
    );
    write_file(
        &off_config,
        "timezone: America/New_York\ngaps:\n  note_prompt: off\n",
    );
    let disabled = json(
        off_vault.path(),
        &off_config,
        &["gaps", "offer", "-l", "6", "-f", "json"],
    );
    assert!(disabled["offer"].is_null());
    assert_eq!(disabled["threshold_minutes"], 5);
}

#[test]
fn human_output_prints_the_kicker_and_help_names_the_protocol() {
    let (vault, config) = fixture(
        "## Pomodoros\n\n\
         - [x] (**0800-0900** [t:: 60m]) — MEET\n\
         - [ ] (**1100-1125** [t:: 25m]) — BUILD\n",
    );
    let output = run(vault.path(), &config, &["gaps", "offer", "-l", "6"]);
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("GAP · 09:00–11:00 · 2h 00m"), "{text}");
    assert!(text.contains("What filled it?"), "{text}");

    let help = run(vault.path(), &config, &["gaps", "offer", "-h"]);
    assert_success(&help);
    let help_text = stdout(&help);
    assert!(help_text.contains("Client protocol"), "{help_text}");
    assert!(help_text.contains("-l, --line"), "{help_text}");
}
