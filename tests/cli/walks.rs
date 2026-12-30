//! `bob walks`: s/t/w/a/b attention, conformance vectors, and goldens.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::Path;

const NOW: &str = "2026-11-17T12:00:00";
const DATE: &str = "2026-11-17";

const BANK_HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-11-01\n  categories:\n    groceries: Groceries\n---\n\n# 🏦 Bank\n";

fn vault_dir(temp: &TempDir) -> std::path::PathBuf {
    temp.path().join("vault")
}

fn empty_vault(prefix: &str) -> TempDir {
    let temp = TempDir::new(prefix);
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    temp
}

fn write_tasks(vault: &Path, body: &str) {
    write_file(&vault.join("tasks.md"), body);
}

fn write_bank_month(vault: &Path, month: &str, body: &str) {
    write_file(&vault.join(format!("bank/{month}.md")), body);
}

fn walks_command(temp: &TempDir, args: &[&str]) -> std::process::Command {
    let mut command = bob_command();
    command
        .arg("walks")
        .env("BOB_DIR", vault_dir(temp))
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1");
    for arg in args {
        command.arg(arg);
    }
    command
}

fn walks_json(temp: &TempDir) -> (std::process::Output, Value) {
    let output = walks_command(temp, &["-f", "json"])
        .output()
        .expect("run bob walks -f json");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("walks JSON");
    (output, value)
}

fn family<'a>(value: &'a Value, letter: &str) -> &'a Value {
    value["walks"]
        .as_array()
        .expect("walks array")
        .iter()
        .find(|entry| entry["family"] == letter)
        .unwrap_or_else(|| panic!("missing family {letter}"))
}

fn check_golden(name: &str, value: &Value) {
    let pretty =
        format!("{}\n", serde_json::to_string_pretty(value).expect("pretty"));
    let golden = fixture(&format!("walks/{name}"));
    if std::env::var("BOB_UPDATE_GOLDENS").is_ok() {
        fs::create_dir_all(golden.parent().expect("golden parent"))
            .expect("create golden dir");
        fs::write(&golden, &pretty).expect("write golden");
        return;
    }
    let expected = fs::read_to_string(&golden).unwrap_or_else(|error| {
        panic!("read committed golden {}: {error}", golden.display())
    });
    assert_eq!(pretty, expected, "golden {name} changed");
}

fn n_lines(prefix: &str, status: &str, count: usize, extra: &str) -> String {
    (1..=count)
        .map(|i| format!("- [{status}] #task {prefix} {i}{extra}\n"))
        .collect()
}

#[test]
fn json_reports_schema_and_family_order() {
    let temp = empty_vault("bob-cli-walks-empty");
    let (_, value) = walks_json(&temp);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["date"], DATE);
    let walks = value["walks"].as_array().expect("walks");
    assert_eq!(walks.len(), 3);
    assert_eq!(walks[0]["family"], "s");
    assert_eq!(walks[0]["name"], "review");
    assert_eq!(walks[1]["family"], "w");
    assert_eq!(walks[1]["name"], "lanes");
    assert_eq!(walks[2]["family"], "b");
    assert_eq!(walks[2]["name"], "bank");
    assert_eq!(walks[0]["available"], true);
    assert_eq!(walks[0]["attention"], false);
    assert!(walks[0]["tier"].is_null());
    assert!(walks[0]["label"].is_null());
    assert_eq!(walks[0]["counts"]["walk"], 0);
    assert_eq!(walks[0]["counts"]["commitments"], 0);
    assert_eq!(walks[2]["available"], true);
    assert_eq!(walks[2]["counts"]["waiting"], 0);
    assert!(walks[2]["oldest_waiting"].is_null());
    // `t` sits beside the positional array, never inside it.
    assert_eq!(value["today_walk"]["family"], "t");
    assert_eq!(value["today_walk"]["name"], "today");
    assert_eq!(value["today_walk"]["available"], false);
    assert!(value["today_walk"].get("counts").is_none());
    // So does `a`. A vault without an agents folder is calm, not broken.
    assert_eq!(
        value["agent_walk"],
        serde_json::json!({
            "family": "a",
            "name": "agents",
            "available": true,
            "attention": false,
            "tier": null,
            "label": null,
            "counts": {"tasks": 0, "needs_you": 0, "failed": 0, "review": 0}
        })
    );
    // The Gmail envelope is not a family at all.
    assert_eq!(
        value["gmail_tasks"],
        serde_json::json!({"available": true, "news": null, "due": null})
    );
}

#[test]
fn s1_only_rotten_due_lights_rotten() {
    let temp = empty_vault("bob-cli-walks-s1");
    write_tasks(
        &vault_dir(&temp),
        "- [ ] #task Rotten only [fresh:: 2026-10-01]\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "rotten");
    assert_eq!(s["counts"]["walk"], 1);
    assert_eq!(s["counts"]["commitments"], 0);
    assert_eq!(
        s["label"],
        "Review: 1 due · commitments done — ROTTEN first"
    );
}

#[test]
fn s2_only_post_due_lights_post() {
    let temp = empty_vault("bob-cli-walks-s2");
    write_tasks(
        &vault_dir(&temp),
        "- [?] #task #gtd #post Closeout [scheduled:: 2026-11-17]\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "post");
    assert_eq!(s["counts"]["walk"], 1);
    assert_eq!(s["counts"]["commitments"], 0);
    assert_eq!(s["label"], "Review: 1 due · commitments done — POST first");
}

#[test]
fn s3_new_and_rotten_lights_new() {
    let temp = empty_vault("bob-cli-walks-s3");
    write_tasks(
        &vault_dir(&temp),
        "- [ ] #task New capture\n\
         - [ ] #task Rotten bread [fresh:: 2026-10-01]\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "new");
    assert_eq!(s["counts"]["walk"], 2);
    assert_eq!(s["counts"]["commitments"], 1);
    assert_eq!(s["label"], "Review: 2 due · 1 commitment — NEW first");
}

#[test]
fn s6_rotten_and_post_lights_rotten() {
    let temp = empty_vault("bob-cli-walks-s6");
    write_tasks(
        &vault_dir(&temp),
        "- [ ] #task Rotten one [fresh:: 2026-10-01]\n\
         - [ ] #task Rotten two [fresh:: 2026-10-02]\n\
         - [?] #task #gtd #post Closeout [scheduled:: 2026-11-17]\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "rotten");
    assert_eq!(s["counts"]["walk"], 3);
    assert_eq!(s["counts"]["commitments"], 0);
    assert_eq!(
        s["label"],
        "Review: 3 due · commitments done — ROTTEN first"
    );
}

#[test]
fn s7_nothing_due_is_clear() {
    let temp = empty_vault("bob-cli-walks-s7");
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], false);
    assert!(s["tier"].is_null());
    assert!(s["label"].is_null());
    assert_eq!(s["counts"]["walk"], 0);
    assert_eq!(s["counts"]["commitments"], 0);
    let output = walks_command(&temp, &[]).output().expect("run bob walks");
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("s · Review clear"), "{text}");
}

#[test]
fn s4_pre_beats_next() {
    let temp = empty_vault("bob-cli-walks-s4");
    write_tasks(
        &vault_dir(&temp),
        "- [?] #task #gtd #pre Morning [scheduled:: 2026-11-17]\n\
         - [*] #task Next one\n\
         - [*] #task Next two\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "pre");
    assert_eq!(s["counts"]["commitments"], 3);
    assert_eq!(s["label"], "Review: 3 due · 3 commitments — PRE first");
}

#[test]
fn s5_tickler_label_ends_ticks_first() {
    let temp = empty_vault("bob-cli-walks-s5");
    write_tasks(
        &vault_dir(&temp),
        "- [ ] #task Deferred one [fresh:: 2026-11-10] [scheduled:: 2026-11-16]\n\
         - [ ] #task Deferred two [fresh:: 2026-11-10] [scheduled:: 2026-11-16]\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "tickler");
    assert_eq!(s["counts"]["walk"], 2);
    let label = s["label"].as_str().expect("label");
    assert!(label.ends_with("TICKS first"), "tickler label: {label}");
}

/// A mail note with no reply waiting, so a task that links it joins GMAIL
/// only by being due itself.
fn write_mail(vault: &Path) {
    write_file(
        &vault.join("mail/lease.md"),
        "---\ntype: \"[[mail]]\"\nwho: Ada\nturn: theirs\n\
         turn_since: 2026-11-10T09:00:00-05:00\n---\n",
    );
}

#[test]
fn s8_gmail_walks_before_new() {
    let temp = empty_vault("bob-cli-walks-s8");
    let vault = vault_dir(&temp);
    write_mail(&vault);
    write_tasks(
        &vault,
        "- [ ] #task New one\n\
         - [ ] #task Lease [[mail/lease]]\n\
         - [ ] #task Rotten one [fresh:: 2026-10-01]\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "gmail");
    assert_eq!(s["counts"]["walk"], 3);
    assert_eq!(s["counts"]["commitments"], 2);
    assert_eq!(s["label"], "Review: 3 due · 2 commitments — GMAIL first");
}

#[test]
fn s9_stale_email_task_is_a_commitment_before_post() {
    let temp = empty_vault("bob-cli-walks-s9");
    let vault = vault_dir(&temp);
    write_mail(&vault);
    write_tasks(
        &vault,
        "- [ ] #task Lease [[mail/lease]] [fresh:: 2026-10-01]\n\
         - [?] #task #gtd #post Closeout [scheduled:: 2026-11-17]\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "gmail");
    assert_eq!(s["counts"]["walk"], 2);
    assert_eq!(s["counts"]["commitments"], 1);
    assert_eq!(s["label"], "Review: 2 due · 1 commitment — GMAIL first");
}

fn write_agent(vault: &Path, stem: &str, state: &str) {
    write_file(
        &vault.join(format!("agents/2026/{stem}.md")),
        &format!(
            "---\nagent: {stem}\nrun: r\nstate: {state}\nevidence: 1\n---\n"
        ),
    );
}

#[test]
fn s10_and_s12_returned_tasks_walk_before_pending() {
    let temp = empty_vault("bob-cli-walks-s10");
    let vault = vault_dir(&temp);
    write_agent(&vault, "done", "review");
    write_agent(&vault, "busy", "running");
    write_tasks(
        &vault,
        "- [/] #task Moving [[agents/2026/busy]]\n\
         - [/] #task Returned [[agents/2026/done]]\n\
         - [*] #task Next one [[agents/2026/done]]\n\
         - [ ] #task Rotten one [fresh:: 2026-10-01]\n",
    );
    let config = temp.path().join("bob.yml");
    write_file(&config, "timezone: UTC\n");
    let (_, value) = run_today_json(&temp, &["walks"], NOW, None);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "in_review");
    assert_eq!(s["counts"]["walk"], 4);
    assert_eq!(s["counts"]["commitments"], 3);
    assert_eq!(s["label"], "Review: 4 due · 3 commitments — REVIEW first");
    assert_eq!(value["schema_version"], 1);

    // S12: Bob cannot tell who waits, so the row walks in PENDING. Only `a`
    // is unavailable, and the totals do not change.
    write_file(&config, "agents: everywhere\n");
    let (_, value) = run_today_json(&temp, &["walks"], NOW, None);
    let s = family(&value, "s");
    assert_eq!(s["available"], true);
    assert_eq!(s["tier"], "pending");
    assert_eq!(s["counts"]["walk"], 4);
    assert_eq!(s["counts"]["commitments"], 3);
    assert_eq!(s["label"], "Review: 4 due · 3 commitments — WIP first");
    assert_eq!(value["agent_walk"]["available"], false);
}

#[test]
fn s11_a_failed_run_is_one_commitment_before_post() {
    let temp = empty_vault("bob-cli-walks-s11");
    let vault = vault_dir(&temp);
    write_agent(&vault, "bad", "failed");
    write_tasks(
        &vault,
        "- [/] #task Failed [[agents/2026/bad]] [fresh:: 2026-11-16]\n\
         - [?] #task #gtd #post Closeout [scheduled:: 2026-11-17]\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "in_review");
    assert_eq!(s["counts"]["walk"], 2);
    assert_eq!(s["counts"]["commitments"], 1);
    assert_eq!(s["label"], "Review: 2 due · 1 commitment — REVIEW first");

    let output = walks_command(&temp, &[])
        .env_remove("NO_COLOR")
        .env("CLICOLOR_FORCE", "1")
        .output()
        .expect("run bob walks");
    assert_success(&output);
    let text = stdout(&output);
    assert!(
        text.starts_with("s \u{1b}[34;1m●\u{1b}[0m Review: 2 due"),
        "{text}"
    );
}

#[test]
fn s13_a_stale_reading_task_is_a_commitment_before_post() {
    let temp = empty_vault("bob-cli-walks-s13");
    let vault = vault_dir(&temp);
    write_tasks(
        &vault,
        "- [ ] #task #ref Old report [fresh:: 2026-10-01]\n\
         - [?] #task #gtd #post Closeout [scheduled:: 2026-11-17]\n",
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["attention"], true);
    assert_eq!(s["tier"], "ref");
    assert_eq!(s["counts"]["walk"], 2);
    assert_eq!(s["counts"]["commitments"], 1);
    assert_eq!(s["label"], "Review: 2 due · 1 commitment — REF first");
    assert_eq!(value["schema_version"], 1);

    let output = walks_command(&temp, &[])
        .env_remove("NO_COLOR")
        .env("CLICOLOR_FORCE", "1")
        .output()
        .expect("run bob walks");
    assert_success(&output);
    let text = stdout(&output);
    assert!(
        text.starts_with("s \u{1b}[36;1m●\u{1b}[0m Review: 2 due"),
        "{text}"
    );
}

#[test]
fn s14_and_s15_ref_walks_between_review_and_pending() {
    let temp = empty_vault("bob-cli-walks-s14");
    let vault = vault_dir(&temp);
    write_agent(&vault, "done", "review");
    let tasks = "- [ ] #task #ref New report\n\
         - [*] #task Read an old report ^ref\n\
         - [/] #task Moving\n\
         - [ ] #task Rotten one [fresh:: 2026-10-01]\n";
    write_tasks(&vault, tasks);
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["tier"], "ref");
    assert_eq!(s["counts"]["walk"], 4);
    assert_eq!(s["counts"]["commitments"], 3);
    assert_eq!(s["label"], "Review: 4 due · 3 commitments — REF first");

    // S15: REVIEW comes first, even for a reading task.
    write_tasks(
        &vault,
        &format!("{tasks}- [/] #task #ref Returned [[agents/2026/done]]\n"),
    );
    let (_, value) = walks_json(&temp);
    let s = family(&value, "s");
    assert_eq!(s["tier"], "in_review");
    assert_eq!(s["counts"]["walk"], 5);
    assert_eq!(s["counts"]["commitments"], 4);
    assert_eq!(s["label"], "Review: 5 due · 4 commitments — REVIEW first");
}

#[test]
fn human_post_only_shows_post_bullet() {
    let temp = empty_vault("bob-cli-walks-human-post");
    write_tasks(
        &vault_dir(&temp),
        "- [?] #task #gtd #post Closeout [scheduled:: 2026-11-17]\n",
    );
    let output = walks_command(&temp, &[]).output().expect("run bob walks");
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("s ● Review: 1 due"), "{text}");
    assert!(text.contains("POST first"), "{text}");
}

#[test]
fn w1_pending_over_cap_is_on() {
    let temp = empty_vault("bob-cli-walks-w1");
    write_tasks(
        &vault_dir(&temp),
        &n_lines("Pending", "/", 11, " [fresh:: 2026-11-17]"),
    );
    let (_, value) = walks_json(&temp);
    let w = family(&value, "w");
    assert_eq!(w["attention"], true);
    assert_eq!(w["tier"], "over");
    assert_eq!(w["label"], "Lanes over limit: WIP 11/10");
    assert_eq!(w["lanes"][0]["lane"], "pending");
    assert_eq!(w["lanes"][0]["count"], 11);
    assert_eq!(w["lanes"][0]["cap"], 10);
    assert_eq!(w["lanes"][0]["over"], true);
    assert_eq!(w["counts"]["excess"], 1);
}

#[test]
fn w2_pending_at_cap_is_off() {
    let temp = empty_vault("bob-cli-walks-w2");
    write_tasks(
        &vault_dir(&temp),
        &n_lines("Pending", "/", 10, " [fresh:: 2026-11-17]"),
    );
    let (_, value) = walks_json(&temp);
    let w = family(&value, "w");
    assert_eq!(w["attention"], false);
    assert_eq!(w["counts"]["excess"], 0);
    assert_eq!(w["lanes"][0]["count"], 10);
    assert_eq!(w["lanes"][0]["over"], false);
}

#[test]
fn w3_today_linked_pending_is_not_counted() {
    let temp = empty_vault("bob-cli-walks-w3");
    let vault = vault_dir(&temp);
    write_file(
        &vault.join("tasks.md"),
        "- [/] #task Linked pending [fresh:: 2026-11-17] ^today-pending\n\
         - [/] #task Other pending [fresh:: 2026-11-17]\n",
    );
    write_file(
        &vault.join("2026/20261117.md"),
        "# 2026-11-17\n\n## Pomodoros\n\n- [ ] (0900-0930) — REVIEW\n  - [[tasks#^today-pending]]\n",
    );
    let (_, value) = walks_json(&temp);
    let w = family(&value, "w");
    assert_eq!(w["lanes"][0]["count"], 1);
    assert_eq!(w["attention"], false);
    assert_eq!(w["counts"]["excess"], 0);
}

#[test]
fn w4_unstamped_ready_is_not_in_ready_lane() {
    let temp = empty_vault("bob-cli-walks-w4");
    write_tasks(
        &vault_dir(&temp),
        "- [ ] #task New capture\n\
         - [ ] #task Fresh one [fresh:: 2026-11-15]\n",
    );
    let (_, value) = walks_json(&temp);
    let w = family(&value, "w");
    assert_eq!(w["lanes"][2]["lane"], "ready");
    assert_eq!(w["lanes"][2]["count"], 1);
}

#[test]
fn w5_rotten_ready_is_not_in_ready_lane() {
    let temp = empty_vault("bob-cli-walks-w5");
    write_tasks(
        &vault_dir(&temp),
        "- [ ] #task Rotten bread [fresh:: 2026-10-01]\n\
         - [ ] #task Fresh one [fresh:: 2026-11-15]\n",
    );
    let (_, value) = walks_json(&temp);
    let w = family(&value, "w");
    assert_eq!(w["lanes"][2]["count"], 1);
}

#[test]
fn w6_dash_md_rows_are_not_counted() {
    let temp = empty_vault("bob-cli-walks-w6");
    let vault = vault_dir(&temp);
    write_file(
        &vault.join("dash.md"),
        "- [/] #task Dash pending [fresh:: 2026-11-17]\n\
         - [*] #task Dash next\n\
         - [ ] #task Dash ready [fresh:: 2026-11-15]\n",
    );
    write_tasks(
        &vault,
        "- [/] #task Real pending [fresh:: 2026-11-17]\n\
         - [ ] #task Real ready [fresh:: 2026-11-15]\n",
    );
    let (_, value) = walks_json(&temp);
    let w = family(&value, "w");
    assert_eq!(w["lanes"][0]["count"], 1);
    assert_eq!(w["lanes"][1]["count"], 0);
    assert_eq!(w["lanes"][2]["count"], 1);
}

#[test]
fn w7_excluded_rows_are_not_counted() {
    let temp = empty_vault("bob-cli-walks-w7");
    let vault = vault_dir(&temp);
    write_tasks(
        &vault,
        "- [/] #task Counted pending [fresh:: 2026-11-17]\n\
         - [/] #task Hidden pending #hide [fresh:: 2026-11-17]\n\
         - [/] #task Future pending [fresh:: 2026-11-17] [scheduled:: 2026-12-01]\n\
         - [ ] #task Root [fresh:: 2026-11-15] [id:: block-root]\n\
         - [/] #task Blocked pending [fresh:: 2026-11-17] [dependsOn:: block-root]\n",
    );
    write_file(
        &vault.join("_templates/tpl.md"),
        "- [/] #task Templated pending [fresh:: 2026-11-17]\n",
    );
    let (_, value) = walks_json(&temp);
    let w = family(&value, "w");
    assert_eq!(w["lanes"][0]["count"], 1);
}

#[test]
fn w8_ready_over_cap_is_on() {
    let temp = empty_vault("bob-cli-walks-w8");
    write_tasks(
        &vault_dir(&temp),
        &n_lines("Ready", " ", 101, " [fresh:: 2026-11-15]"),
    );
    let (_, value) = walks_json(&temp);
    let w = family(&value, "w");
    assert_eq!(w["attention"], true);
    assert_eq!(w["label"], "Lanes over limit: READY 101/100");
    assert_eq!(w["lanes"][2]["count"], 101);
    assert_eq!(w["lanes"][2]["over"], true);
    assert_eq!(w["counts"]["excess"], 1);
}

#[test]
fn w9_excess_sums_every_over_lane() {
    let temp = empty_vault("bob-cli-walks-w9");
    let vault = vault_dir(&temp);
    write_tasks(
        &vault,
        &format!(
            "{}{}",
            n_lines("Pending", "/", 11, " [fresh:: 2026-11-17]"),
            n_lines("Next", "*", 22, ""),
        ),
    );
    let config = temp.path().join("config.yml");
    write_file(&config, "plan:\n  max_next: 20\n");
    let output = walks_command(&temp, &["-f", "json"])
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("run bob walks");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("walks JSON");
    let w = family(&value, "w");
    assert_eq!(w["attention"], true);
    assert_eq!(w["label"], "Lanes over limit: WIP 11/10 · NEXT 22/20");
    assert_eq!(w["lanes"][1]["cap"], 20);
    assert_eq!(w["counts"]["excess"], 3);
}

#[test]
fn b1_open_checkbox_is_waiting() {
    let temp = empty_vault("bob-cli-walks-b1");
    let vault = vault_dir(&temp);
    write_file(&vault.join("bank.md"), BANK_HUB);
    write_bank_month(
        &vault,
        "2026-11",
        "---\nparent: \"[[bank]]\"\ntype: \"[[bank_month]]\"\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Tue Nov 17\n\n- [ ] $10.00 Groceries [cat:: groceries]\n",
    );
    let (_, value) = walks_json(&temp);
    let b = family(&value, "b");
    assert_eq!(b["available"], true, "b1 family: {b}");
    assert_eq!(b["attention"], true, "b1 family: {b}");
    assert_eq!(b["tier"], "waiting");
    assert_eq!(b["counts"]["waiting"], 1);
    assert_eq!(b["oldest_waiting"], "2026-11-17");
    assert_eq!(b["label"], "Bank: 1 waiting · oldest Tue Nov 17");
}

#[test]
fn b2_acknowledged_boxes_are_not_waiting() {
    let temp = empty_vault("bob-cli-walks-b2");
    let vault = vault_dir(&temp);
    write_file(&vault.join("bank.md"), BANK_HUB);
    write_bank_month(
        &vault,
        "2026-11",
        "---\nparent: \"[[bank]]\"\ntype: \"[[bank_month]]\"\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Tue Nov 17\n\n- [x] $10.00 Groceries [cat:: groceries]\n- [X] $4.00 Coffee [cat:: groceries]\n",
    );
    let (_, value) = walks_json(&temp);
    let b = family(&value, "b");
    assert_eq!(b["attention"], false, "b2 family: {b}");
    assert_eq!(b["counts"]["waiting"], 0, "b2 family: {b}");
}

#[test]
fn b3_oldest_waiting_comes_from_the_earlier_month() {
    let temp = empty_vault("bob-cli-walks-b3");
    let vault = vault_dir(&temp);
    write_file(&vault.join("bank.md"), BANK_HUB);
    write_bank_month(
        &vault,
        "2026-10",
        "---\nparent: \"[[bank]]\"\ntype: \"[[bank_month]]\"\nmonth: 2026-10\n---\n\n# 🏦 October 2026\n\n## Sat Oct 3\n\n- [ ] $8.00 Market [cat:: groceries]\n",
    );
    write_bank_month(
        &vault,
        "2026-11",
        "---\nparent: \"[[bank]]\"\ntype: \"[[bank_month]]\"\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Tue Nov 17\n\n- [ ] $10.00 Groceries [cat:: groceries]\n",
    );
    let (_, value) = walks_json(&temp);
    let b = family(&value, "b");
    assert_eq!(b["counts"]["waiting"], 2);
    assert_eq!(b["oldest_waiting"], "2026-10-03");
    let label = b["label"].as_str().expect("label");
    assert!(label.contains("oldest Sat Oct 3"), "oldest label: {label}");
}

#[test]
fn b4_invalid_bank_leaves_s_and_w_available() {
    let temp = empty_vault("bob-cli-walks-b4");
    let vault = vault_dir(&temp);
    write_file(
        &vault.join("bank.md"),
        "---\nbank:\n  accounts: nope\n---\n\n# Bank\n",
    );
    write_tasks(&vault, "- [*] #task Next one\n");
    let (_, value) = walks_json(&temp);
    assert_eq!(value["ok"], true);
    let s = family(&value, "s");
    let w = family(&value, "w");
    let b = family(&value, "b");
    assert_eq!(s["available"], true);
    assert_eq!(s["attention"], true);
    assert_eq!(w["available"], true);
    assert_eq!(b["available"], false);
    assert_eq!(b["attention"], false);
    assert!(b["tier"].is_null());
    assert!(b["label"].is_null());
    assert!(
        b["reason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty()),
        "bank reason: {value}"
    );
}

#[test]
fn invalid_plan_config_makes_w_unavailable() {
    let temp = empty_vault("bob-cli-walks-plan-invalid");
    write_tasks(&vault_dir(&temp), "- [*] #task Next one\n");
    let config = temp.path().join("config.yml");
    write_file(&config, "plan:\n  max_pending: 0\n");
    let output = walks_command(&temp, &["-f", "json"])
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("run bob walks");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("json");
    let s = family(&value, "s");
    let w = family(&value, "w");
    assert_eq!(s["available"], true);
    assert_eq!(w["available"], false);
    assert!(
        w["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("max_pending")),
        "plan reason: {value}"
    );
}

#[test]
fn walk_counts_match_freshness_list() {
    let temp = empty_vault("bob-cli-walks-parity");
    write_mail(&vault_dir(&temp));
    write_tasks(
        &vault_dir(&temp),
        "- [?] #task #gtd #pre Morning [scheduled:: 2026-11-17]\n\
         - [ ] #task Lease [[mail/lease]]\n\
         - [ ] #task New capture\n\
         - [*] #task Next one\n\
         - [ ] #task Deferred [fresh:: 2026-11-10] [scheduled:: 2026-11-16]\n\
         - [ ] #task Rotten bread [fresh:: 2026-10-01]\n\
         - [?] #task #gtd #post Closeout [scheduled:: 2026-11-17]\n",
    );
    let (_, walks) = walks_json(&temp);
    let mut freshness = bob_command();
    let output = freshness
        .arg("freshness")
        .arg("list")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bob freshness list");
    assert_success(&output);
    let freshness: Value =
        serde_json::from_str(stdout(&output).trim()).expect("freshness json");
    let s = family(&walks, "s");
    assert_eq!(s["counts"]["walk"], freshness["counts"]["walk"]);
    let by_tier = &freshness["counts"]["by_tier"];
    assert_eq!(by_tier["gmail"], 1);
    let commitments = by_tier["pre"].as_u64().unwrap()
        + by_tier["gmail"].as_u64().unwrap()
        + by_tier["new"].as_u64().unwrap()
        + by_tier["projects"].as_u64().unwrap()
        + by_tier["in_review"].as_u64().unwrap()
        + by_tier["ref"].as_u64().unwrap()
        + by_tier["pending"].as_u64().unwrap()
        + by_tier["next"].as_u64().unwrap()
        + by_tier["recurring"].as_u64().unwrap()
        + by_tier["tickler"].as_u64().unwrap();
    assert_eq!(s["counts"]["commitments"], commitments);
}

#[test]
fn human_output_covers_attention_calm_and_unavailable() {
    let temp = empty_vault("bob-cli-walks-human");
    let vault = vault_dir(&temp);
    write_tasks(&vault, "- [*] #task Next one\n");
    write_file(
        &vault.join("bank.md"),
        "---\nbank:\n  accounts: nope\n---\n\n# Bank\n",
    );
    let output = walks_command(&temp, &[]).output().expect("run bob walks");
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("s ● Review:"), "{text}");
    assert!(text.contains("NEXT first"), "{text}");
    assert!(text.contains("w · Lanes within limits"), "{text}");
    assert!(text.contains("b ? unavailable —"), "{text}");
}

#[test]
fn missing_vault_is_an_unversioned_error() {
    let output = bob_command()
        .arg("walks")
        .arg("-f")
        .arg("json")
        .arg("-b")
        .arg("/definitely/missing/bob-walks-vault")
        .output()
        .expect("run bob walks missing vault");
    assert_eq!(output.status.code(), Some(1));
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("error json");
    assert_eq!(value["ok"], false);
    assert!(value.get("schema_version").is_none());
    assert!(value["error"]
        .as_str()
        .is_some_and(|error| { error.contains("not a directory") }));
}

#[test]
fn help_names_the_contract() {
    let output = bob_command()
        .arg("walks")
        .arg("--help")
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob walks --help");
    assert_success(&output);
    let help = stdout(&output);
    assert!(help.contains("docs/walks.md"), "{help}");
    assert!(help.contains("read-only"), "{help}");
    assert!(help.contains("s (any review row"), "{help}");
    assert!(help.contains("today_walk"), "{help}");
    assert!(help.contains("agent_walk"), "{help}");
    assert!(help.contains("gmail_tasks"), "{help}");
    assert!(help.contains("docs/mail-link-marks.md"), "{help}");
    assert!(help.contains("BOB_DAY_FILE"), "{help}");
}

/// The three-family goldens predate `today_walk`, `agent_walk`, and
/// `gmail_tasks`, and stay as compatibility inputs: dropping the additive keys
/// must give back their exact bytes.
fn without_newer_walks(value: Value) -> Value {
    ["today_walk", "agent_walk", "gmail_tasks"]
        .into_iter()
        .fold(value, without_key)
}

#[test]
fn goldens_clear_all_and_bank_unavailable() {
    let clear = empty_vault("bob-cli-walks-golden-clear");
    let (_, clear_json) = walks_json(&clear);
    let clear_json = without_newer_walks(clear_json);
    check_golden("walks-clear.json", &clear_json);

    let all = empty_vault("bob-cli-walks-golden-all");
    let vault = vault_dir(&all);
    write_tasks(
        &vault,
        &format!(
            "{}{}",
            n_lines("Next", "*", 16, ""),
            n_lines("Ready", " ", 3, " [fresh:: 2026-11-15]"),
        ),
    );
    write_file(&vault.join("bank.md"), BANK_HUB);
    write_bank_month(
        &vault,
        "2026-11",
        "---\nparent: \"[[bank]]\"\ntype: \"[[bank_month]]\"\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Tue Nov 3\n\n\
         - [ ] $10.00 Groceries [cat:: groceries]\n\
         - [ ] $4.00 Coffee [cat:: groceries]\n\
         - [ ] $8.00 Market [cat:: groceries]\n",
    );
    let (_, all_json) = walks_json(&all);
    let all_json = without_newer_walks(all_json);
    let s = family(&all_json, "s");
    let w = family(&all_json, "w");
    let b = family(&all_json, "b");
    assert_eq!(s["tier"], "next");
    assert_eq!(w["tier"], "over");
    assert_eq!(b["attention"], true);
    check_golden("walks-all.json", &all_json);

    let unavailable = empty_vault("bob-cli-walks-golden-bank");
    write_file(
        &vault_dir(&unavailable).join("bank.md"),
        "---\nbank:\n  accounts: nope\n---\n\n# Bank\n",
    );
    let (_, unavailable_json) = walks_json(&unavailable);
    let unavailable_json = without_newer_walks(unavailable_json);
    check_golden("walks-bank-unavailable.json", &unavailable_json);
}

/// `available` in display order: s, t, w, a, b.
fn availability(walks: &Value) -> [bool; 5] {
    [
        family(walks, "s"),
        &walks["today_walk"],
        family(walks, "w"),
        &walks["agent_walk"],
        family(walks, "b"),
    ]
    .map(|family| family["available"].as_bool().unwrap())
}

fn run_today_json(
    temp: &TempDir,
    args: &[&str],
    now: &str,
    day_file: Option<&str>,
) -> (String, Value) {
    let mut command = bob_command();
    command
        .args(args)
        .args(["-f", "json"])
        .env("BOB_DIR", vault_dir(temp))
        .env("BOB_CONFIG_FILE", temp.path().join("bob.yml"))
        .env("BOB_NOW", now)
        .env("TZ", "UTC");
    if let Some(day_file) = day_file {
        command.env("BOB_DAY_FILE", vault_dir(temp).join(day_file));
    }
    let output = command.output().expect("run Today vector command");
    assert_success(&output);
    let text = stdout(&output).trim().to_string();
    let value = serde_json::from_str(&text).expect("Today vector JSON");
    (text, value)
}

/// T1-T7, shared with the Obsidian and Mac clients. The badge (`bob plan`),
/// the walks report, and the saved agenda must tell one story at every step.
#[test]
fn today_vectors_agree_across_walks_agenda_and_plan() {
    let fixture: Value = serde_json::from_str(
        &fs::read_to_string(fixture("walks/today-attention.json")).unwrap(),
    )
    .unwrap();
    let defaults = &fixture["defaults"];
    for vector in fixture["vectors"].as_array().unwrap() {
        let id = vector["id"].as_str().unwrap();
        let temp = empty_vault(&format!("bob-cli-walks-today-{id}"));
        let vault = vault_dir(&temp);
        let mut now = defaults["now"].as_str().unwrap();
        let mut max_links = defaults["max_links"].as_u64().unwrap();
        let mut day_file = None;
        for step in vector["steps"].as_array().unwrap() {
            let at = format!("{id} {}", step["name"].as_str().unwrap());
            now = step["now"].as_str().unwrap_or(now);
            max_links = step["max_links"].as_u64().unwrap_or(max_links);
            day_file = step["day_file"].as_str().or(day_file);
            for (path, contents) in
                step["notes"].as_object().into_iter().flatten()
            {
                match contents.as_str() {
                    Some(contents) => write_file(&vault.join(path), contents),
                    None => fs::remove_file(vault.join(path)).unwrap(),
                }
            }
            write_file(
                &temp.path().join("bob.yml"),
                &format!("timezone: UTC\nplan:\n  max_links: {max_links}\n"),
            );
            let before = vault_bytes(&vault);
            let (walks_text, walks) =
                run_today_json(&temp, &["walks"], now, day_file);
            let (agenda_text, agenda) = run_today_json(
                &temp,
                &["capture-pomodoros", "--tasks"],
                now,
                day_file,
            );
            let (_, plan) = run_today_json(&temp, &["plan"], now, day_file);
            assert_eq!(vault_bytes(&vault), before, "{at}: vault changed");

            let expected = &step["today_walk"];
            let today = &walks["today_walk"];
            assert_eq!(today, expected, "{at}");
            assert_eq!(walks["schema_version"], 1, "{at}");
            assert_eq!(
                walks["walks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|family| family["family"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                ["s", "w", "b"],
                "{at}"
            );
            if expected["attention"] == true {
                assert_eq!(&agenda["today_walk"], expected, "{at}");
                let bytes = format!(
                    "\"today_walk\":{}",
                    serde_json::to_string(today).unwrap()
                );
                assert!(walks_text.contains(&bytes), "{at}: {walks_text}");
                assert!(agenda_text.contains(&bytes), "{at}: {agenda_text}");
            } else {
                assert!(agenda.get("today_walk").is_none(), "{at}: {agenda}");
            }
            if expected["available"] == true {
                for source in [&plan["links"], &agenda["plan_budget"]["links"]]
                {
                    assert_eq!(
                        source["count"], today["counts"]["links"],
                        "{at}"
                    );
                    assert_eq!(source["cap"], today["counts"]["cap"], "{at}");
                    assert_eq!(source["over"], today["attention"], "{at}");
                }
            }
            if let Some(over) = step.get("snoozed_forecast_over") {
                assert_eq!(&plan["snoozed"]["forecast"]["over"], over, "{at}");
            }
            if let Some(count) = step.get("today_tasks") {
                assert_eq!(&plan["today"]["count"], count, "{at}");
            }
        }
    }
}

#[test]
fn human_output_orders_every_family_and_names_each_today_state() {
    let temp = empty_vault("bob-cli-walks-human-today");
    let day = vault_dir(&temp).join("2026/20261117.md");
    let run = |max_links: u32| {
        let config = temp.path().join("bob.yml");
        write_file(&config, &format!("plan:\n  max_links: {max_links}\n"));
        let output = walks_command(&temp, &[])
            .env("BOB_CONFIG_FILE", &config)
            .output()
            .expect("run bob walks");
        assert_success(&output);
        let text = stdout(&output);
        let letters: Vec<_> = text
            .lines()
            .map(|line| line.chars().next().unwrap())
            .collect();
        assert_eq!(letters, ['s', 't', 'w', 'a', 'b', '✉'], "{text}");
        text.lines().nth(1).unwrap().to_string()
    };
    assert_eq!(
        run(1),
        "t ? unavailable — no daily note for today: 2026/20261117.md"
    );
    assert!(!day.exists(), "the report must not create the note");
    write_file(
        &day,
        "## Pomodoros\n- [ ] () — FOCUS\n  - [[a#^one]]\n  - [[a#^two]]\n",
    );
    assert_eq!(run(1), "t ● Today: 2/1 links · 1 over limit");
    assert_eq!(run(2), "t · Today within limit");
}

#[test]
fn today_failures_and_freshness_failures_stay_apart() {
    let temp = empty_vault("bob-cli-walks-today-isolation");
    let vault = vault_dir(&temp);
    let day = vault.join("2026/20261117.md");
    let config = temp.path().join("bob.yml");
    write_file(
        &day,
        "## Pomodoros\n- [ ] () — FOCUS\n  - [[a#^one]]\n  - [[a#^two]]\n",
    );

    // A broken freshness config takes s, w, a, and the envelope, which share
    // its scan, but not a valid Today meter.
    write_file(
        &config,
        "freshness:\n  interval: soon\nplan:\n  max_links: 1\n",
    );
    let (_, walks) = run_today_json(&temp, &["walks"], NOW, None);
    assert_eq!(
        availability(&walks),
        [false, true, false, false, true],
        "{walks}"
    );
    assert_eq!(
        walks["agent_walk"]["reason"],
        family(&walks, "s")["reason"],
        "{walks}"
    );
    assert_eq!(walks["today_walk"]["counts"]["excess"], 1);
    let reason = family(&walks, "s")["reason"].clone();
    assert_eq!(
        walks["gmail_tasks"],
        serde_json::json!({
            "available": false,
            "reason": reason,
            "news": null,
            "due": null
        })
    );
    let output = walks_command(&temp, &[])
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("run bob walks");
    assert_success(&output);
    let line = format!("✉ ? unavailable — {}", reason.as_str().unwrap());
    assert_eq!(stdout(&output).lines().last(), Some(line.as_str()));

    // A broken plan config takes t and w, and says why.
    write_file(&config, "plan:\n  max_links: many\n");
    let (_, walks) = run_today_json(&temp, &["walks"], NOW, None);
    assert_eq!(
        availability(&walks),
        [true, false, false, true, true],
        "{walks}"
    );
    assert_eq!(walks["gmail_tasks"]["available"], true, "{walks}");
    let reason = walks["today_walk"]["reason"].as_str().unwrap();
    assert!(reason.contains("max_links"), "{reason}");

    // An unreadable ledger is a reason, not a zero.
    write_file(&config, "plan:\n  max_links: 1\n");
    fs::write(&day, b"## Pomodoros\n\xff\n").unwrap();
    let (_, walks) = run_today_json(&temp, &["walks"], NOW, None);
    let today = &walks["today_walk"];
    assert_eq!(today["available"], false, "{walks}");
    assert!(today.get("counts").is_none(), "{walks}");
    let reason = today["reason"].as_str().unwrap();
    assert!(reason.starts_with("read 2026/20261117.md: "), "{reason}");
}

/// A1-A16, shared with the Obsidian and Mac clients. The unit test beside the
/// rule pins which task and link each count is.
#[test]
fn agent_vectors_report_the_exact_family_object() {
    let fixture: Value = serde_json::from_str(
        &fs::read_to_string(fixture("walks/agent-attention.json")).unwrap(),
    )
    .unwrap();
    let defaults = &fixture["defaults"];
    let now = defaults["now"].as_str().unwrap();
    for vector in fixture["vectors"].as_array().unwrap() {
        let id = vector["id"].as_str().unwrap();
        let temp = empty_vault(&format!("bob-cli-walks-agents-{id}"));
        let vault = vault_dir(&temp);
        let config_path = temp.path().join("bob.yml");
        let mut config = defaults["config"].as_str().unwrap();
        for step in vector["steps"].as_array().unwrap() {
            let at = format!("{id} {}", step["name"].as_str().unwrap());
            config = step["config"].as_str().unwrap_or(config);
            write_file(&config_path, config);
            for (path, contents) in step["notes"].as_object().unwrap() {
                match contents.as_str() {
                    Some(contents) => write_file(&vault.join(path), contents),
                    None => fs::remove_file(vault.join(path)).unwrap(),
                }
            }
            let before = vault_bytes(&vault);
            let (_, walks) = run_today_json(&temp, &["walks"], now, None);
            assert_eq!(vault_bytes(&vault), before, "{at}: vault changed");

            let mut agents = walks["agent_walk"].clone();
            if let Some(reason) = agents["reason"].as_str() {
                agents["reason"] = reason
                    .replace(config_path.to_str().unwrap(), "<config>")
                    .into();
            }
            assert_eq!(agents, step["agent_walk"], "{at}");
            assert_eq!(walks["schema_version"], 1, "{at}");
            assert_eq!(walks["walks"].as_array().unwrap().len(), 3, "{at}");
            assert_eq!(
                availability(&walks),
                [
                    true,
                    vault.join("2026/20261117.md").exists(),
                    true,
                    step["agent_walk"]["available"] == true,
                    true
                ],
                "{at}: {walks}"
            );
            // The queue explains every count.
            let queued = |group: &str| {
                step["queue"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|entry| entry["group"] == group)
                    .count()
            };
            for group in ["needs_you", "failed", "review"] {
                if agents["available"] == true {
                    assert_eq!(
                        agents["counts"][group],
                        queued(group),
                        "{at} {group}"
                    );
                }
            }
        }
    }
}

/// The client fixture: a small vault with all five families lit. Its agents
/// are the A2 example, so every client can show the same `a` mark.
#[test]
fn golden_agents_lights_all_five_families() {
    let temp = empty_vault("bob-cli-walks-golden-agents");
    let vault = vault_dir(&temp);
    let vectors: Value = serde_json::from_str(
        &fs::read_to_string(fixture("walks/agent-attention.json")).unwrap(),
    )
    .unwrap();
    let example = vectors["vectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|vector| vector["id"] == "A2")
        .map(|vector| &vector["steps"][0])
        .unwrap();
    for (path, contents) in example["notes"].as_object().unwrap() {
        write_file(&vault.join(path), contents.as_str().unwrap());
    }
    // A2's one `[/]` task has a failed agent, so REVIEW holds it. The moving
    // task here is the one that `w` counts.
    write_tasks(
        &vault,
        &format!(
            "{}{}",
            n_lines("Next", "*", 2, " [fresh:: 2026-11-17]"),
            n_lines("Moving", "/", 1, " [fresh:: 2026-11-17]"),
        ),
    );
    write_file(
        &vault.join("2026/20261117.md"),
        "## Pomodoros\n- [ ] () — FOCUS\n  - [[a#^one]]\n  - [[a#^two]]\n",
    );
    write_file(&vault.join("bank.md"), BANK_HUB);
    write_bank_month(
        &vault,
        "2026-11",
        "---\nparent: \"[[bank]]\"\ntype: \"[[bank_month]]\"\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Tue Nov 17\n\n- [ ] $10.00 Groceries [cat:: groceries]\n",
    );
    let config = temp.path().join("bob.yml");
    write_file(&config, "plan:\n  max_links: 1\n  max_next: 1\n");

    let (_, walks) = run_today_json(&temp, &["walks"], NOW, None);
    assert_eq!(walks["agent_walk"], example["agent_walk"]);
    assert_eq!(walks["today_walk"]["attention"], true, "{walks}");
    for family in walks["walks"].as_array().unwrap() {
        assert_eq!(family["attention"], true, "{family}");
    }
    // This golden predates `gmail_tasks`; see `walks-gmail.json`.
    check_golden("walks-agents.json", &without_key(walks, "gmail_tasks"));

    let label = "Agents: 1 needs you · 1 failed · 3 to review";
    for (color, bullet) in [(false, "●"), (true, "\u{1b}[35;1m●\u{1b}[0m")]
    {
        let mut command = walks_command(&temp, &[]);
        command.env("BOB_CONFIG_FILE", &config);
        if color {
            command.env_remove("NO_COLOR").env("CLICOLOR_FORCE", "1");
        }
        let output = command.output().expect("run bob walks");
        assert_success(&output);
        let text = stdout(&output);
        let line = format!("a {bullet} {label}");
        assert_eq!(text.lines().nth(3), Some(line.as_str()), "{text}");
    }
}

fn gmail_vectors() -> Value {
    serde_json::from_str(
        &fs::read_to_string(fixture("walks/gmail-tasks.json")).unwrap(),
    )
    .unwrap()
}

/// GI1-GI20, shared with the Obsidian and Mac clients.
#[test]
fn gmail_vectors_report_the_exact_object() {
    let fixture = gmail_vectors();
    let defaults = &fixture["defaults"];
    let now = defaults["now"].as_str().unwrap();
    for vector in fixture["vectors"].as_array().unwrap() {
        let id = vector["id"].as_str().unwrap();
        let temp = empty_vault(&format!("bob-cli-walks-gmail-{id}"));
        let vault = vault_dir(&temp);
        write_file(
            &temp.path().join("bob.yml"),
            defaults["config"].as_str().unwrap(),
        );
        for step in vector["steps"].as_array().unwrap() {
            let at = format!("{id} {}", step["name"].as_str().unwrap());
            for (path, contents) in step["notes"].as_object().unwrap() {
                match contents.as_str() {
                    Some(contents) => write_file(&vault.join(path), contents),
                    None => fs::remove_file(vault.join(path)).unwrap(),
                }
            }
            let before = vault_bytes(&vault);
            let (_, walks) = run_today_json(&temp, &["walks"], now, None);
            assert_eq!(vault_bytes(&vault), before, "{at}: vault changed");
            assert_eq!(walks["gmail_tasks"], step["gmail_tasks"], "{at}");
            assert_eq!(walks["schema_version"], 1, "{at}");
            assert_eq!(walks["walks"].as_array().unwrap().len(), 3, "{at}");
        }
    }
}

/// The client fixture: every family lit, and both envelopes.
#[test]
fn golden_gmail_lights_every_mark() {
    let temp = empty_vault("bob-cli-walks-golden-gmail");
    let vault = vault_dir(&temp);
    write_mail(&vault);
    write_file(
        &vault.join("mail/oak.md"),
        "---\ntype: \"[[mail]]\"\nwho: Bo\nturn: yours\n\
         turn_since: 2026-11-15T09:00:00-05:00\n---\n",
    );
    write_file(
        &vault.join("agents/2026/k1.md"),
        "---\nagent: k1\nrun: run-k1\nstate: review\nevidence: 1\n---\n",
    );
    write_tasks(
        &vault,
        "- [*] #task Images [[agents/2026/k1]] [fresh:: 2026-11-17]\n\
         - [*] #task Reply [[mail/oak]] [fresh:: 2026-11-10]\n\
         - [ ] #task Quote [[mail/lease]]\n\
         - [ ] #task Chase [[mail/lease]] [fresh:: 2026-11-01]\n",
    );
    write_file(
        &vault.join("2026/20261117.md"),
        "## Pomodoros\n- [ ] () — FOCUS\n  - [[a#^one]]\n  - [[a#^two]]\n",
    );
    write_file(&vault.join("bank.md"), BANK_HUB);
    write_bank_month(
        &vault,
        "2026-11",
        "---\nparent: \"[[bank]]\"\ntype: \"[[bank_month]]\"\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Tue Nov 17\n\n- [ ] $10.00 Groceries [cat:: groceries]\n",
    );
    write_file(
        &temp.path().join("bob.yml"),
        "timezone: UTC\nplan:\n  max_links: 1\n  max_next: 1\n",
    );
    let (_, walks) = run_today_json(&temp, &["walks"], NOW, None);
    for family in walks["walks"]
        .as_array()
        .unwrap()
        .iter()
        .chain([&walks["today_walk"], &walks["agent_walk"]])
    {
        assert_eq!(family["attention"], true, "{family}");
    }
    assert_eq!(walks["gmail_tasks"]["news"]["count"], 2, "{walks}");
    assert_eq!(walks["gmail_tasks"]["due"]["count"], 1, "{walks}");
    check_golden("walks-gmail.json", &walks);
}

#[test]
fn human_output_words_the_envelope_and_colors_its_first_list() {
    let temp = empty_vault("bob-cli-walks-human-gmail");
    let vault = vault_dir(&temp);
    write_mail(&vault);
    let run = |tasks: &str, color: bool| {
        write_tasks(&vault, tasks);
        let mut command = walks_command(&temp, &[]);
        if color {
            command.env_remove("NO_COLOR").env("CLICOLOR_FORCE", "1");
        }
        let output = command.output().expect("run bob walks");
        assert_success(&output);
        stdout(&output).lines().last().unwrap().to_string()
    };
    let new = "- [ ] #task Quote [[mail/lease]]\n";
    let due = "- [ ] #task Chase [[mail/lease]] [fresh:: 2026-11-01]\n";
    assert_eq!(run("", false), "✉ · Email clear");
    assert_eq!(
        run(&format!("{new}{new}{due}"), false),
        "✉ ● 2 new or replied email tasks · 1 email task due again"
    );
    assert_eq!(
        run(&format!("{new}{due}"), true),
        "✉ \u{1b}[31;1m●\u{1b}[0m 1 new or replied email task · 1 email task due again"
    );
    assert_eq!(
        run(&format!("{due}{due}"), true),
        "✉ \u{1b}[38;5;208;1m●\u{1b}[0m 2 email tasks due again"
    );
}

#[test]
fn invalid_agents_config_takes_only_a() {
    let temp = empty_vault("bob-cli-walks-agents-isolation");
    write_file(
        &vault_dir(&temp).join("2026/20261117.md"),
        "## Pomodoros\n- [ ] ()\n",
    );
    let config = temp.path().join("bob.yml");
    write_file(&config, "agents: everywhere\n");
    let (_, walks) = run_today_json(&temp, &["walks"], NOW, None);
    assert_eq!(
        availability(&walks),
        [true, true, true, false, true],
        "{walks}"
    );
    let agents = &walks["agent_walk"];
    assert!(agents.get("counts").is_none(), "{walks}");
    assert!(agents["tier"].is_null() && agents["label"].is_null());
    let reason = agents["reason"].as_str().unwrap();
    assert!(reason.starts_with("agents in "), "{reason}");
    let output = walks_command(&temp, &[])
        .env("BOB_CONFIG_FILE", &config)
        .output()
        .expect("run bob walks");
    assert_success(&output);
    let text = stdout(&output);
    assert!(text.contains("a ? unavailable — agents in "), "{text}");
}

fn planned_json(temp: &TempDir, day: &Path, args: &[&str]) -> Value {
    let config = temp.path().join("bob.yml");
    write_file(&config, "timezone: UTC\n");
    let output = bob_command()
        .args(args)
        .args(["-f", "json"])
        .env("BOB_DIR", vault_dir(temp))
        .env("BOB_DAY_FILE", day)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("BOB_VAULT_SYNC_LOCK_FILE", temp.path().join("vault.lock"))
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .env("BOB_SNOOZE_NOTIFY_SINK", temp.path().join("notify.json"))
        .output()
        .expect("planned-today command");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("planned-today JSON")
}

/// SP1-SP12/SP15 are also the stable vectors for the plugin evaluator.
#[test]
fn snoozed_planned_today_vectors_agree_across_freshness_walks_and_plan() {
    let vectors: Value = serde_json::from_str(
        &fs::read_to_string(fixture("walks/planned-today.json")).unwrap(),
    )
    .unwrap();
    for vector in vectors["vectors"].as_array().unwrap() {
        let id = vector["id"].as_str().unwrap();
        let temp = empty_vault(&format!("bob-cli-planned-{id}"));
        let vault = vault_dir(&temp);
        let day = vault.join(vector["day"].as_str().unwrap());
        let task = vector["task"].as_str().unwrap();
        write_file(&vault.join("jobs.md"), task);
        let mut daily = String::new();
        if vector["ledger"] == true {
            daily.push_str("## Pomodoros\n- [ ] ()\n");
            if let Some(line) = vector["ledger_line"].as_str() {
                daily.push_str(line);
            } else if vector["linked"] == true {
                daily.push_str("  - [[jobs#^job|Live alias]]\n");
            }
        }
        daily.push_str("\n## Snoozed\n");
        daily.push_str(vector["row"].as_str().unwrap());
        write_file(&day, &daily);
        let review = planned_json(&temp, &day, &["freshness", "list"]);
        let walks = planned_json(&temp, &day, &["walks"]);
        let plan = planned_json(&temp, &day, &["plan"]);
        let s = family(&walks, "s");
        let w = family(&walks, "w");
        let count = if vector["tier"].is_null() { 0 } else { 1 };
        assert_eq!(review["schema_version"], 19, "{id}");
        assert_eq!(walks["schema_version"], 1, "{id}");
        assert_eq!(review["counts"]["walk"], count, "{id}: {review}");
        assert_eq!(s["counts"]["walk"], count, "{id}: {walks}");
        assert_eq!(s["attention"], count > 0, "{id}");
        assert_eq!(s["tier"], vector["tier"], "{id}");
        if count > 0 {
            assert_eq!(review["queue"][0]["tier"], vector["tier"], "{id}");
        }
        let lane_count: u64 = w["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|lane| lane["count"].as_u64().unwrap())
            .sum();
        assert_eq!(
            lane_count,
            vector["lane_count"].as_u64().unwrap(),
            "{id}: {w}"
        );
        assert_eq!(
            plan["today_tasks"].as_array().unwrap().len() as u64,
            vector["today"].as_u64().unwrap(),
            "{id}: {plan}"
        );
        if let Some(count) = vector.get("snoozed_count") {
            assert_eq!(plan["snoozed"]["count"], *count, "{id}: {plan}");
        }
        assert_eq!(plan["next"]["count"], vector["plan_next"], "{id}: {plan}");
        assert_eq!(
            plan["pending"]["count"], vector["plan_pending"],
            "{id}: {plan}"
        );
        // snooze list refuses old note overrides; freshness/walks ignore those rows.
        if id != "SP9" {
            let snooze = planned_json(&temp, &day, &["snooze"]);
            assert_eq!(
                snooze["rows"][0]["state"], vector["snooze_state"],
                "{id}: {snooze}"
            );
            assert_eq!(
                snooze["rows"][0]["reason"], vector["snooze_reason"],
                "{id}: {snooze}"
            );
        }
        assert_eq!(fs::read_to_string(&day).unwrap(), daily, "{id}");
        assert_eq!(
            fs::read_to_string(vault.join("jobs.md")).unwrap(),
            task,
            "{id}"
        );
        assert!(!temp.path().join("notify.json").exists(), "{id}");
        assert!(
            !temp
                .path()
                .join("state/bob-cli/snooze/last-wake.json")
                .exists(),
            "{id}"
        );
    }
}

/// SP13: wake swaps the snoozed exclusion for ordinary ledger Today membership.
#[test]
fn snoozed_wake_returns_to_ordinary_today_without_freshness_mutation() {
    let temp = empty_vault("bob-cli-planned-wake");
    let vault = vault_dir(&temp);
    let day = vault.join("2026/20261117.md");
    let task = "- [*] #task Work [fresh:: 2026-10-01] [keeps:: 3] ^job\n";
    write_file(&vault.join("jobs.md"), task);
    write_file(&day, "## Pomodoros\n- [ ] ()\n\n## Snoozed\n- **1100** [[jobs#^job]]\n  - Bring notes\n");
    let before = planned_json(&temp, &day, &["plan"]);
    assert_eq!(before["today_tasks"].as_array().unwrap().len(), 0);
    assert_eq!(
        planned_json(&temp, &day, &["freshness", "list"])["counts"]["walk"],
        0
    );
    planned_json(&temp, &day, &["snooze", "wake"]);
    let after = planned_json(&temp, &day, &["plan"]);
    assert_eq!(after["today_tasks"].as_array().unwrap().len(), 1);
    assert_eq!(before["next"], after["next"]);
    assert_eq!(
        planned_json(&temp, &day, &["freshness", "list"])["counts"]["walk"],
        0
    );
    let walks = planned_json(&temp, &day, &["walks"]);
    assert_eq!(family(&walks, "w")["lanes"][1]["count"], 0);
    assert_eq!(fs::read_to_string(vault.join("jobs.md")).unwrap(), task);
    let woke = fs::read_to_string(&day).unwrap();
    assert!(woke.contains("woke 12:00"), "{woke}");
    planned_json(&temp, &day, &["snooze", "wake"]);
    assert_eq!(fs::read_to_string(&day).unwrap(), woke);
}

/// SP16: lane excess and attention derive from the filtered counts.
#[test]
fn snoozed_lane_excess_drops_without_changing_whole_plan_lane() {
    let temp = empty_vault("bob-cli-planned-excess");
    let vault = vault_dir(&temp);
    let day = vault.join("2026/20261117.md");
    write_file(
        &vault.join("jobs.md"),
        &format!("{}- [/] #task Held ^job\n", n_lines("Pending", "/", 10, "")),
    );
    write_file(
        &day,
        "## Pomodoros\n- [ ] ()\n\n## Snoozed\n- **1530** [[jobs#^job]]\n",
    );
    let walks = planned_json(&temp, &day, &["walks"]);
    assert_eq!(family(&walks, "w")["lanes"][0]["count"], 10);
    assert_eq!(family(&walks, "w")["counts"]["excess"], 0);
    assert_eq!(family(&walks, "w")["attention"], false);
    assert_eq!(planned_json(&temp, &day, &["plan"])["pending"]["count"], 11);
}

fn planning_vectors() -> Value {
    serde_json::from_str(
        &fs::read_to_string(fixture("task_link_marks/vectors.json")).unwrap(),
    )
    .unwrap()
}

/// The `walks_cases` of the shared mark vectors, which bob-plugins runs
/// through its own 🔓 and 🔑 models.
#[test]
fn planning_vectors_mark_the_links_of_todays_ledger() {
    let vectors = planning_vectors();
    let defaults = &vectors["walks_defaults"];
    let now = defaults["now"].as_str().unwrap();
    let catalog: Value = serde_json::from_str(
        &fs::read_to_string(fixture("task_link_marks/catalog.json")).unwrap(),
    )
    .unwrap();
    let mut failures = Vec::new();
    for case in vectors["walks_cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let temp = empty_vault(&format!("bob-cli-walks-link-marks-{id}"));
        let vault = vault_dir(&temp);
        for (path, contents) in case["notes"].as_object().unwrap() {
            write_file(&vault.join(path), contents.as_str().unwrap());
        }
        write_file(&temp.path().join("bob.yml"), "timezone: UTC\n");
        let before = vault_bytes(&vault);
        let (_, walks) = run_today_json(&temp, &["walks"], now, None);
        assert_eq!(vault_bytes(&vault), before, "{id}: vault changed");
        assert_eq!(walks["schema_version"], 1, "{id}");
        assert_eq!(walks["walks"].as_array().unwrap().len(), 3, "{id}");

        // An empty list is left out.
        let expected = &case["expect"]["link_marks"];
        let got = match walks.get("link_marks") {
            Some(got) => {
                assert_ne!(got, &serde_json::json!([]), "{id}");
                got.clone()
            }
            None => serde_json::json!([]),
        };
        if got != *expected {
            failures.push(format!(
                "{id}: {}\n  want {expected}\n  got  {got}",
                case["about"]
            ));
        }
        for mark in got
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|link| link["marks"].as_array().unwrap())
        {
            let entry = catalog["marks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["kind"] == mark["kind"])
                .unwrap();
            assert_eq!(entry["surfaces"]["agenda"]["from"], "walks", "{id}");
            assert_eq!(entry["order"], mark["order"], "{id}");
            assert_eq!(entry["place"], mark["place"], "{id}");
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// A client joins the two reports by line, path, and block ID.
#[test]
fn link_marks_name_the_rows_of_the_agenda() {
    let temp = empty_vault("bob-cli-walks-link-marks-agenda");
    let vault = vault_dir(&temp);
    write_file(
        &vault.join("2026/20261117.md"),
        "## Pomodoros\n\n\
         - [ ] () — READ\n\
         \t- [[a#^one]]\n\
         \t- [[work/b|B]]\n\
         \t- [[#^own|Mine]]\n\
         - [ ] () — BUILD\n\
         \t- [[work/b#^two]]#\n\
         \t- 🍅 [[a#^one]]\n\n\
         ## Tasks\n\n\
         - [ ] #task Mine [id:: own] ^own\n",
    );
    write_file(&vault.join("a.md"), "- [ ] #task One [id:: one] ^one\n");
    write_file(
        &vault.join("work/b.md"),
        "- [?] #task Two [id:: two] [dependsOn:: one] ^two\n\
         - [?] #task Three [dependsOn:: own] ^three\n\
         - [?] #task Four [dependsOn:: two] ^four\n",
    );
    let (_, walks) = run_today_json(&temp, &["walks"], NOW, None);
    let marked: Vec<_> = walks["link_marks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|link| {
            (
                link["ledger_line"].as_u64().unwrap(),
                link["path"].as_str().unwrap().to_owned(),
                link["block_id"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let (_, agenda) =
        run_today_json(&temp, &["capture-pomodoros", "--tasks"], NOW, None);
    let rows: Vec<_> = agenda["pomodoros"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|entry| entry["items"].as_array().unwrap())
        .map(|item| {
            (
                item["ledger_line"].as_u64().unwrap(),
                item["relative_target"].as_str().unwrap().to_owned(),
                item["block_id"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(marked, rows, "{agenda}");
    assert_eq!(marked.len(), 4, "{walks}");
}

/// Without today's ledger or the shared scan there is nothing to mark.
#[test]
fn link_marks_need_todays_ledger_and_the_scan() {
    let temp = empty_vault("bob-cli-walks-link-marks-missing");
    let vault = vault_dir(&temp);
    write_file(
        &vault.join("a.md"),
        "- [ ] #task One [id:: one] ^one\n\
         - [?] #task Two [dependsOn:: one] ^two\n",
    );
    let marks = |day_file: Option<&str>| {
        let (_, walks) = run_today_json(&temp, &["walks"], NOW, day_file);
        walks.get("link_marks").cloned()
    };
    assert_eq!(marks(None), None);
    let ledger = "## Pomodoros\n\n- [ ] () — READ\n\t- [[a#^one]]\n";
    write_file(&vault.join("2026/20261117.md"), ledger);
    assert!(marks(None).is_some());
    write_file(&vault.join("2026/20261116.md"), ledger);
    assert_eq!(marks(Some("2026/20261116.md")), None);
    write_file(
        &temp.path().join("bob.yml"),
        "freshness:\n  interval: soon\n",
    );
    assert_eq!(marks(None), None);
}
