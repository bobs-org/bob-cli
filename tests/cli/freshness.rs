//! `bob freshness list` and `bob freshness seed`: the headless
//! review queue and the guarded cutover seed.

use crate::support::*;
use serde_json::Value;
use std::fs;

const NOW: &str = "2026-10-08";

const A_TASKS: &str = "\
- [ ] #task New capture [created:: 2026-09-30]\n\
- [ ] #task Stale bread [fresh:: 2026-09-20] [created:: 2026-09-01]\n\
- [ ] #task Fresh eggs [fresh:: 2026-10-05] [created:: 2026-10-01]\n\
- [ ] #task Deferred pie [fresh:: 2026-10-05] [scheduled:: 2026-10-07]\n\
- [ ] #task Bad date [fresh:: 2026-13-01]\n\
- [ ] #task Future stamp [fresh:: 2026-10-09]\n\
- [ ] #task Hidden chore #hide\n\
- [ ] #task Water plants [repeat:: every week] [created:: 2026-09-01]\n\
- [ ] #task Root [fresh:: 2026-10-05] [id:: lane-root]\n\
- [ ] #task Waiting [dependsOn:: lane-root]\n\
- [*] #task Next thing ^next-one\n\
- [*] #task Refreshed next [fresh:: 2026-10-08]\n\
- [x] #task Done deed [completion:: 2026-10-07]\n\
- [x] #task Refreshed done [fresh:: 2026-10-08] [completion:: 2026-10-08]\n";

const B_TASKS: &str = "\
---\n\
task_refresh: 3\n\
---\n\
- [ ] #task Quick note task [fresh:: 2026-10-05]\n\
- [ ] #task Slow note task [refresh:: 14] [fresh:: 2026-10-01] [created:: 2026-09-10]\n";

const DAILY_NOTE: &str = "\
# 2026-10-08\n\
\n\
## Pomodoros\n\
\n\
- [ ] (0900-0930) — REVIEW\n\
\x20   - [[a#^today-task]]\n";

fn freshness_vault(prefix: &str) -> TempDir {
    let temp = TempDir::new(prefix);
    let vault = temp.path().join("vault");
    write_blocked_tasks_settings(&vault);
    write_file(&vault.join("a.md"), A_TASKS);
    write_file(&vault.join("b.md"), B_TASKS);
    write_file(
        &vault.join("_templates/tpl.md"),
        "- [ ] #task Templated ^tpl-task\n",
    );
    temp
}

fn vault_dir(temp: &TempDir) -> std::path::PathBuf {
    temp.path().join("vault")
}

fn list_json(temp: &TempDir, extra: &[&str]) -> (std::process::Output, Value) {
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(temp))
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json");
    for arg in extra {
        command.arg(arg);
    }
    let output = command.output().expect("run bob freshness list -f json");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("list JSON");
    (output, value)
}

#[test]
fn list_text_drops_a_bound_task_agent_link() {
    let temp = TempDir::new("bob-cli-freshness-agent-link");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("a.md"),
        "- [/] #task Fix images [[agents/2026/k3|🤖 k3]] [fresh:: 2026-09-20] ^fix\n",
    );
    let (_, value) = list_json(&temp, &[]);
    let queue = value["queue"].as_array().expect("queue array");
    assert_eq!(queue.len(), 1, "{queue:?}");
    let text = queue[0]["text"].as_str().expect("text");
    assert!(
        text.starts_with("Fix images ") && !text.contains("agents/"),
        "{text}"
    );
}

#[test]
fn list_json_reports_queue_counts_and_contract() {
    let temp = freshness_vault("bob-cli-freshness-list");
    let (_, value) = list_json(&temp, &[]);

    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 19);
    assert_eq!(value["date"], NOW);
    assert_eq!(value["config"]["interval"], 7);
    assert_eq!(value["config"]["pending_interval"], 1);
    assert_eq!(value["config"]["next_interval"], 1);
    assert!(value["config"]["rotten_daily_budget"].is_null());
    assert_eq!(value["config"]["decay"]["enabled"], true);
    assert_eq!(value["config"]["decay"]["keeps"], 3);
    assert_eq!(value["config"]["decay"]["limits"]["pending"], 3);
    assert_eq!(value["config"]["decay"]["limits"]["next"], 3);
    assert_eq!(value["config"]["decay"]["limits"]["ready"], 3);

    let counts = &value["counts"];
    // NEW: New capture, Bad date, Future stamp. NEXT: the
    // never-stamped [*] Next thing. TICKLER: Deferred pie.
    // ROTTEN: Stale bread, Quick note task (note interval 3); Slow
    // note task is FRESH (task interval 14).
    assert_eq!(counts["new"], 3);
    assert_eq!(counts["pending_due"], 0);
    assert_eq!(counts["next_due"], 1);
    assert_eq!(counts["resurfaced"], 1);
    assert_eq!(counts["rotten"], 2);
    assert_eq!(counts["due"], 6);
    assert_eq!(counts["walk"], 7);
    // FRESH: Fresh eggs, Slow note task, Root.
    assert_eq!(counts["fresh"], 3);
    // Refreshed today: the [*] and [x] stamped 2026-10-08.
    // Upkeep excludes the [*] lane stamp.
    assert_eq!(counts["refreshed_today"], 2);
    assert_eq!(counts["upkeep_today"], 1);
    assert_eq!(counts["budget_met"], false);

    let queue = value["queue"].as_array().expect("queue array");
    assert_eq!(queue.len(), 7);
    // Tier order NEW → PENDING → NEXT → RECURRING → TICKLER → ROTTEN: the
    // never-stamped [*] walks in NEXT between NEW and TICKLER.
    let tiers: Vec<&str> = queue
        .iter()
        .map(|entry| entry["tier"].as_str().unwrap())
        .collect();
    assert_eq!(
        tiers,
        vec!["new", "new", "new", "next", "tickler", "rotten", "rotten"]
    );
    // Lane rows carry a null state and bucket; Ready rows keep them.
    let lane_row = &queue[3];
    assert!(
        lane_row["text"] == "Next thing"
            || lane_row["text"] == "Next thing ^next-one",
        "lane text:\n{value}"
    );
    assert_eq!(lane_row["tier"], "next");
    assert_eq!(lane_row["lane"], "next");
    assert!(lane_row["state"].is_null());
    assert!(lane_row["bucket"].is_null());
    assert_eq!(lane_row["interval"], 1);
    assert_eq!(lane_row["interval_source"], "next");
    assert_eq!(lane_row["due_on"], serde_json::Value::Null);
    let states: Vec<Option<&str>> =
        queue.iter().map(|entry| entry["state"].as_str()).collect();
    assert_eq!(
        states,
        vec![
            Some("new"),
            Some("new"),
            Some("new"),
            None,
            Some("resurfaced"),
            Some("rotten"),
            Some("rotten"),
        ]
    );
    // Schema 3 uses the rotten vocabulary for machine `state` names;
    // the `bucket` still carries the stable gating vocabulary: new →
    // new, rotten and resurfaced → rotten, lane rows → null.
    let buckets: Vec<Option<&str>> =
        queue.iter().map(|entry| entry["bucket"].as_str()).collect();
    assert_eq!(
        buckets,
        vec![
            Some("new"),
            Some("new"),
            Some("new"),
            None,
            Some("rotten"),
            Some("rotten"),
            Some("rotten"),
        ]
    );
    let first = &queue[0];
    assert_eq!(first["rank"], 1);
    assert_eq!(first["tier"], "new");
    assert_eq!(first["lane"], "ready");
    assert_eq!(first["path"], "a.md");
    assert_eq!(first["line"], 1);
    assert_eq!(first["text"], "New capture");
    assert_eq!(first["created"], "2026-09-30");
    assert!(first["fresh"].is_null());
    assert_eq!(first["interval"], 7);
    assert_eq!(first["interval_source"], "default");
    assert!(first["due_on"].is_null());

    // ROTTEN sorts by interval, then due date: the note-interval
    // task (3d) comes before the default-interval task (7d).
    let note_task = &queue[5];
    assert_eq!(note_task["path"], "b.md");
    assert_eq!(note_task["tier"], "rotten");
    assert_eq!(note_task["interval"], 3);
    assert_eq!(note_task["interval_source"], "note");

    let rotten = &queue[6];
    assert_eq!(rotten["path"], "a.md");
    assert_eq!(rotten["line"], 2);
    assert_eq!(rotten["tier"], "rotten");
    assert_eq!(rotten["fresh"], "2026-09-20");
    assert_eq!(rotten["due_on"], "2026-09-27");
    assert_eq!(rotten["days_overdue"], 11);

    let resurfaced = &queue[4];
    assert_eq!(resurfaced["tier"], "tickler");
    assert_eq!(resurfaced["state"], "resurfaced");
    assert_eq!(resurfaced["bucket"], "rotten");
    assert_eq!(resurfaced["due_on"], "2026-10-07");
    assert_eq!(resurfaced["days_overdue"], 1);

    // Slow note task (task interval 14) is FRESH, so absent.
    assert!(
        !queue.iter().any(|entry| entry["text"] == "Slow note task"),
        "task interval must beat the note interval:\n{value}"
    );
    // Out-of-scope tasks never queue. ("Next thing" now walks in
    // NEXT, so it is asserted present above.)
    for missing in [
        "Hidden chore",
        "Water plants",
        "Waiting",
        "Fresh eggs",
        "Templated",
    ] {
        assert!(
            !queue.iter().any(|entry| entry["text"] == missing),
            "out-of-scope task queued:\n{value}"
        );
    }

    let codes: Vec<&str> = value["warnings"]
        .as_array()
        .expect("warnings array")
        .iter()
        .map(|warning| warning["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"fresh_malformed"), "warnings:\n{value}");
    assert!(codes.contains(&"fresh_future"), "warnings:\n{value}");
}

#[test]
fn list_human_has_sections_and_no_ansi() {
    let temp = freshness_vault("bob-cli-freshness-human");
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bob freshness list");
    assert_success(&output);
    let human = stdout(&output);
    assert!(
        human.contains("bob freshness")
            && human.contains("every 7d")
            && human.contains("pending 1d")
            && human.contains("next 1d")
            && human.contains("REVIEW 7 due")
            && human.contains("3 new")
            && human.contains("1 next")
            && human.contains("1 tickler")
            && human.contains("2 rotten")
            && human.contains("✓ 1 today"),
        "expected a REVIEW summary:\n{human}"
    );
    assert!(
        human.contains("NEW 3")
            && human.contains("NEXT 1")
            && human.contains("TICKLER 1")
            && human.contains("ROTTEN 2")
            && human.contains("commitments done above"),
        "expected tiered sections and divider:\n{human}"
    );
    assert!(
        !human.contains("PENDING"),
        "empty PENDING tier is omitted:\n{human}"
    );
    assert!(
        human.contains("LINTS")
            && human.contains("fresh_malformed")
            && human.contains("fresh_future"),
        "expected lints last:\n{human}"
    );
    assert_text_order(
        &human,
        &[
            "REVIEW",
            "NEW",
            "NEXT",
            "TICKLER",
            "commitments done",
            "ROTTEN",
            "LINTS",
        ],
    );
    assert_stdout_has_no_ansi(&output);

    // Bare `bob freshness` is `list`.
    let bare = bob_command()
        .arg("freshness")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bare bob freshness");
    assert_success(&bare);
    assert_eq!(stdout(&bare), human);
}

/// The GMAIL group end to end: mail notes on disk, the JSON contract, and
/// the printed section. `docs/freshness.md` GM1–GM18 pin the rules.
#[test]
fn list_gathers_due_email_tasks_in_gmail() {
    let temp = TempDir::new("bob-cli-freshness-gmail");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    for (name, who, turn, since) in [
        ("lease", "Ada", "yours", "2026-12-13T12:00:00-05:00"),
        (
            "quote",
            r#""Bo\e[31m""#,
            "theirs",
            "2026-12-21T09:00:00-05:00",
        ),
        ("roof", "Cy", "theirs", "2026-12-14T09:00:00-05:00"),
    ] {
        write_file(
            &vault.join(format!("mail/{name}.md")),
            &format!(
                "---\ntype: \"[[mail]]\"\nwho: {who}\nturn: {turn}\n\
                 turn_since: {since}\n---\n"
            ),
        );
    }
    write_file(
        &vault.join("house.md"),
        "- [ ] #task [[mail/quote|✉️ Paint quote · Bo]] \
         [created:: 2026-12-21]\n\
         - [ ] #task #awaiting_reply Roof follow-up [[mail/roof]] \
         [fresh:: 2026-12-14] [scheduled:: 2026-12-20]\n\
         - [ ] #task Sweep the porch [created:: 2026-12-21]\n",
    );
    write_file(
        &vault.join("job.md"),
        "- [*] #task Lease renewal [fresh:: 2026-12-10] ^lease\n\
         \x20 - [[mail/lease]]\n\
         - [*] #task Paint order [[mail/quote]] [fresh:: 2026-12-10]\n",
    );
    let run = |args: &[&str]| {
        let output = bob_command()
            .args(["freshness", "list"])
            .args(args)
            .env("BOB_DIR", &vault)
            .env("BOB_NOW", "2026-12-22T12:00:00-05:00")
            .env("TZ", "UTC")
            .output()
            .expect("run bob freshness list");
        assert_success(&output);
        stdout(&output)
    };

    let value: Value =
        serde_json::from_str(run(&["-f", "json"]).trim()).expect("list JSON");
    assert_eq!(value["schema_version"], 19);
    let rows: Vec<Value> = value["queue"]
        .as_array()
        .expect("queue array")
        .iter()
        .map(|row| {
            serde_json::json!([
                row["path"],
                row["line"],
                row["tier"],
                row["base_tier"],
                row["mail"]
            ])
        })
        .collect();
    let mail = |name: &str, who: &str, since: &str, reply: bool| {
        serde_json::json!({
            "note": format!("mail/{name}.md"),
            "who": who,
            "turn_since": since,
            "reply": reply,
        })
    };
    assert_eq!(
        Value::Array(rows),
        serde_json::json!([
            [
                "job.md",
                1,
                "gmail",
                "next",
                mail("lease", "Ada", "2026-12-13T12:00:00-05:00", true)
            ],
            [
                "house.md",
                1,
                "gmail",
                "new",
                mail("quote", "Bo[31m", "2026-12-21T09:00:00-05:00", false)
            ],
            [
                "house.md",
                2,
                "gmail",
                "tickler",
                mail("roof", "Cy", "2026-12-14T09:00:00-05:00", false)
            ],
            ["house.md", 3, "new", "new", null],
            ["job.md", 3, "next", "next", null],
        ])
    );
    let counts = &value["counts"];
    assert_eq!(counts["walk"], 5);
    assert_eq!(counts["gmail_due"], 3);
    assert_eq!(counts["by_tier"]["gmail"], 3);
    assert_eq!(counts["by_tier"]["new"], 1);
    assert_eq!(counts["next_due"], 1);
    // State counts ignore the group: both NEW rows, and the tickler.
    assert_eq!(counts["new"], 2);
    assert_eq!(counts["resurfaced"], 1);
    assert_eq!(counts["due"], 3);

    let human = run(&[]);
    assert!(!human.contains('\u{1b}'), "escape from a sender:\n{human}");
    assert!(
        human.contains("REVIEW 5 due") && human.contains("3 gmail"),
        "header:\n{human}"
    );
    let section: Vec<String> = human
        .lines()
        .skip_while(|line| line.trim() != "GMAIL 3")
        .take_while(|line| !line.trim().is_empty())
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        section,
        [
            "GMAIL 3",
            "job.md:1 Lease renewal ^lease ↩ Ada - 9d - in NEXT - fresh 2026-12-10",
            "house.md:1 ✉️ Paint quote · Bo \
             New - Bo[31m - created 2026-12-21",
            "house.md:2 #awaiting_reply Roof follow-up roof \
             Follow-up due - Cy - fresh 2026-12-14",
        ],
        "GMAIL section:\n{human}"
    );
    assert_text_order(&human, &["GMAIL 3", "NEW 1", "NEXT 1"]);
}

/// The REVIEW group end to end: agent notes on disk, the JSON contract, and
/// the printed section. `docs/freshness.md` IR1–IR17 pin the rules.
#[test]
fn list_gathers_due_waiting_tasks_in_review() {
    let temp = TempDir::new("bob-cli-freshness-in-review");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    for (stem, name, state, since) in [
        ("done", "done", "review", "2026-12-22T03:00:00-05:00"),
        (
            "bad",
            r#""bad\e[31m""#,
            "failed",
            "2026-12-22T10:00:00-05:00",
        ),
        ("late", "late", "review_thin", "soon"),
        ("busy", "busy", "running", "2026-12-22T11:00:00-05:00"),
    ] {
        write_file(
            &vault.join(format!("agents/2026/{stem}.md")),
            &format!(
                "---\nagent: {name}\nrun: r\nstate: {state}\n\
                 state_since: {since}\nevidence: 1\n---\n"
            ),
        );
    }
    write_file(
        &vault.join("bob.md"),
        "- [/] #task Fix importer [[agents/2026/done|🤖 done]] \
         [fresh:: 2026-12-20] [keeps:: 3]\n\
         - [/] #task Write guide [[agents/2026/busy|🤖 busy]] \
         [fresh:: 2026-12-20]\n\
         - [*] #task Next thing [[agents/2026/done|🤖 done]] \
         [fresh:: 2026-12-20]\n",
    );
    write_file(
        &vault.join("job.md"),
        "- [/] #task Rename flag [[agents/2026/bad|🤖 bad]]\n\
         - [/] #task Sort photos [[agents/2026/late|🤖 late]] \
         [created:: 2026-12-21]\n",
    );
    let config = temp.path().join("bob.yml");
    let run = |agents: &str, args: &[&str]| {
        write_file(&config, &format!("timezone: UTC\n{agents}"));
        let output = bob_command()
            .args(["freshness", "list"])
            .args(args)
            .env("BOB_DIR", &vault)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_NOW", "2026-12-22T12:00:00-05:00")
            .env("TZ", "UTC")
            .output()
            .expect("run bob freshness list");
        assert_success(&output);
        stdout(&output)
    };
    let json = |agents: &str| -> Value {
        serde_json::from_str(run(agents, &["-f", "json"]).trim())
            .expect("list JSON")
    };
    let rows = |value: &Value| -> Value {
        value["queue"]
            .as_array()
            .expect("queue array")
            .iter()
            .map(|row| {
                serde_json::json!([
                    row["path"],
                    row["line"],
                    row["tier"],
                    row["base_tier"],
                    row["agent"]
                ])
            })
            .collect()
    };
    let agent = |stem: &str, name: &str, group: &str, since: &str| {
        serde_json::json!({
            "note": format!("agents/2026/{stem}.md"),
            "name": name,
            "group": group,
            "since": since,
        })
    };

    let value = json("");
    assert_eq!(value["schema_version"], 19);
    assert_eq!(
        rows(&value),
        serde_json::json!([
            [
                "job.md",
                1,
                "in_review",
                "pending",
                agent("bad", "bad[31m", "failed", "2026-12-22T10:00:00-05:00")
            ],
            [
                "job.md",
                2,
                "in_review",
                "pending",
                agent("late", "late", "review", "soon")
            ],
            [
                "bob.md",
                1,
                "in_review",
                "pending",
                agent("done", "done", "review", "2026-12-22T03:00:00-05:00")
            ],
            ["bob.md", 2, "pending", "pending", null],
            ["bob.md", 3, "next", "next", null],
        ])
    );
    let counts = &value["counts"];
    assert_eq!(counts["walk"], 5);
    assert_eq!(counts["in_review_due"], 3);
    assert_eq!(counts["by_tier"]["in_review"], 3);
    assert_eq!(counts["pending_due"], 1);
    assert_eq!(counts["by_tier"]["pending"], 1);
    // The waiting agent holds the decay question.
    assert_eq!(counts["decide"], 0);
    assert_eq!(value["queue"][2]["keeps"], 3);
    assert_eq!(value["queue"][2]["decide"], false);
    assert_eq!(value["warnings"], serde_json::json!([]));

    let human = run("", &[]);
    assert!(!human.contains('\u{1b}'), "escape from an agent:\n{human}");
    assert!(
        human.contains("REVIEW 5 due") && human.contains("3 in review"),
        "header:\n{human}"
    );
    let section: Vec<String> = human
        .lines()
        .skip_while(|line| line.trim() != "REVIEW 3")
        .take_while(|line| !line.trim().is_empty())
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        section,
        [
            "REVIEW 3",
            "job.md:1 Rename flag bad[31m - failed - 2h - never confirmed",
            "job.md:2 Sort photos \
             late - to review - never confirmed - created 2026-12-21",
            "bob.md:1 Fix importer \
             done - to review - 9h - fresh 2026-12-20 - kept 3×",
        ],
        "REVIEW section:\n{human}"
    );
    assert_text_order(&human, &["REVIEW 3", "PENDING 1", "NEXT 1"]);

    // An invalid `agents:` block takes the group and its hold on the decay
    // question, and says so once.
    let broken = "agents: everywhere\n";
    let value = json(broken);
    assert_eq!(value["counts"]["walk"], 5);
    assert_eq!(value["counts"]["in_review_due"], 0);
    assert_eq!(value["counts"]["pending_due"], 4);
    assert_eq!(value["counts"]["decide"], 1);
    let warnings = value["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0]["code"], "agents_config_invalid");
    assert_eq!(warnings[0]["path"], config.to_str().unwrap());
    assert!(warnings[0]["line"].is_null());
    let message = warnings[0]["message"].as_str().unwrap();
    assert!(
        message.starts_with("REVIEW is unavailable: agents in "),
        "{message}"
    );
    assert!(run(broken, &[]).contains("agents_config_invalid"));
}

#[test]
fn list_limit_truncates_rows_not_counts() {
    let temp = freshness_vault("bob-cli-freshness-limit");
    let (_, value) = list_json(&temp, &["--limit", "2"]);
    let queue = value["queue"].as_array().expect("queue array");
    assert_eq!(queue.len(), 2);
    assert_eq!(queue[0]["rank"], 1);
    assert_eq!(queue[1]["rank"], 2);
    assert_eq!(value["counts"]["due"], 6);
    assert_eq!(value["counts"]["walk"], 7);
}

#[test]
fn list_excludes_today_tasks() {
    let temp = freshness_vault("bob-cli-freshness-today");
    // Link a Ready task under today's open Pomodoro: it leaves Today
    // out of the queue.
    write_file(&vault_dir(&temp).join("2026/20261008.md"), DAILY_NOTE);
    let a_path = vault_dir(&temp).join("a.md");
    let mut contents = fs::read_to_string(&a_path).expect("read a.md");
    contents.push_str("- [ ] #task Today chore ^today-task\n");
    write_file(&a_path, &contents);

    let (_, value) = list_json(&temp, &[]);
    let queue = value["queue"].as_array().expect("queue array");
    assert!(
        !queue.iter().any(|entry| entry["text"] == "Today chore"),
        "Today task must be excluded:\n{value}"
    );
    assert_eq!(value["counts"]["due"], 6);
}

#[test]
fn list_config_interval_and_budget() {
    let temp = freshness_vault("bob-cli-freshness-config");
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        "freshness:\n  interval: 10\n  rotten_daily_budget: 15\n",
    );
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json");
    let output = command.output().expect("run with config");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("list JSON");
    // Stale bread (fresh 09-20 + 10d = 09-30) is still rotten, but with
    // a config source now.
    assert_eq!(value["config"]["interval"], 10);
    assert_eq!(value["config"]["rotten_daily_budget"], 15);
    let queue = value["queue"].as_array().expect("queue array");
    let rotten = queue
        .iter()
        .find(|entry| entry["text"] == "Stale bread")
        .expect("stale bread queues");
    assert_eq!(rotten["state"], "rotten");
    assert_eq!(rotten["interval_source"], "config");
    assert_eq!(value["counts"]["budget"], 15);
    assert_eq!(value["counts"]["budget_met"], false);
}

#[test]
fn list_legacy_budget_key_warns_once_and_still_counts() {
    let temp = freshness_vault("bob-cli-freshness-legacy");
    let config = temp.path().join("config.yml");
    write_file(&config, "freshness:\n  stale_daily_budget: 15\n");
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json");
    let output = command.output().expect("run with legacy config");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("list JSON");
    // The legacy key still supplies the budget under schema 3.
    assert_eq!(value["config"]["rotten_daily_budget"], 15);
    assert_eq!(value["counts"]["budget"], 15);
    // Exactly one deprecation diagnostic, not one per task.
    let deprecated: Vec<&Value> = value["warnings"]
        .as_array()
        .expect("warnings array")
        .iter()
        .filter(|warning| {
            warning["code"] == "freshness_stale_daily_budget_deprecated"
        })
        .collect();
    assert_eq!(deprecated.len(), 1);
    assert!(deprecated[0]["line"].is_null());

    // The same legacy config warns in human output too.
    let human = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run legacy config human");
    assert_success(&human);
    let text = stdout(&human);
    assert!(
        text.contains("freshness_stale_daily_budget_deprecated"),
        "expected the deprecation lint:\n{text}"
    );
}

#[test]
fn list_canonical_budget_key_wins_and_warns() {
    let temp = freshness_vault("bob-cli-freshness-both-keys");
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        "freshness:\n  rotten_daily_budget: 20\n  stale_daily_budget: 15\n",
    );
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json");
    let output = command.output().expect("run with both keys");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("list JSON");
    assert_eq!(value["config"]["rotten_daily_budget"], 20);
    assert_eq!(value["counts"]["budget"], 20);
    assert!(
        value["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|warning| warning["code"]
                == "freshness_stale_daily_budget_deprecated"),
        "expected the deprecation lint:\n{value}"
    );
}

#[test]
fn list_invalid_canonical_budget_exits_2() {
    let temp = freshness_vault("bob-cli-freshness-bad-budget");
    let config = temp.path().join("config.yml");
    write_file(&config, "freshness:\n  rotten_daily_budget: soon\n");
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json")
        .output()
        .expect("run with invalid budget");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn list_invalid_config_exits_2() {
    let temp = freshness_vault("bob-cli-freshness-bad-config");
    let config = temp.path().join("config.yml");
    write_file(&config, "freshness:\n  interval: soon\n");
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json")
        .output()
        .expect("run with invalid config");
    assert_eq!(output.status.code(), Some(2));
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("error JSON");
    assert_eq!(value["ok"], false);
}

#[test]
fn list_emoji_vault_is_refused_with_exit_2() {
    // No Tasks settings file means the Emoji format: placement is
    // Dataview-only, so the command refuses.
    let temp = TempDir::new("bob-cli-freshness-emoji");
    let vault = temp.path().join("vault");
    write_file(&vault.join("a.md"), "- [ ] #task Plain task\n");
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run on emoji vault");
    assert_eq!(output.status.code(), Some(2));
}

fn seed_vault(prefix: &str) -> TempDir {
    let temp = TempDir::new(prefix);
    let vault = temp.path().join("vault");
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("a.md"),
        "- [ ] #task Buy milk [created:: 2026-09-29]\n\
        - [ ] #task Old bread [created:: 2026-09-01]\n\
        - [*] #task Next thing ^next-one\n",
    );
    write_file(
        &vault.join("b.md"),
        "---\ntask_refresh: 30\n---\n- [ ] #task Big project [created:: 2026-08-01]\n",
    );
    temp
}

fn seed_json(temp: &TempDir, extra: &[&str]) -> (std::process::Output, Value) {
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("seed")
        .env("BOB_DIR", vault_dir(temp))
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json");
    for arg in extra {
        command.arg(arg);
    }
    let output = command.output().expect("run bob freshness seed");
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("seed JSON");
    (output, value)
}

#[test]
fn seed_dry_run_writes_nothing_and_reports_buckets() {
    let temp = seed_vault("bob-cli-freshness-seed-dry");
    let before = fs::read_to_string(vault_dir(&temp).join("a.md")).unwrap();
    let (output, value) = seed_json(&temp, &["--dry-run"]);
    assert_success(&output);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 19);
    assert_eq!(value["dry_run"], true);
    assert_eq!(value["stamped"]["ready"], 3);
    assert_eq!(value["stamped"]["other"], 1);
    assert_eq!(
        fs::read_to_string(vault_dir(&temp).join("a.md")).unwrap(),
        before,
        "dry run must not write"
    );
    let buckets = value["buckets"].as_array().expect("buckets");
    assert_eq!(buckets.len(), 7);
    let total: u64 = buckets
        .iter()
        .map(|bucket| bucket["count"].as_u64().unwrap())
        .sum();
    assert_eq!(total, 3);
    // Bucket dates stagger across the last 7 days; nothing lands on
    // cutover day with a past due date.
    assert_eq!(buckets[0]["fresh"], "2026-10-02");
    assert_eq!(buckets[6]["fresh"], "2026-10-08");
    assert_eq!(value["skipped"]["already_stamped"], 0);
    assert_eq!(value["files"].as_array().unwrap().len(), 2);
}

#[test]
fn seed_applies_stamps_and_rerun_is_noop() {
    let temp = seed_vault("bob-cli-freshness-seed-apply");
    let (output, first) = seed_json(&temp, &[]);
    assert_success(&output);
    assert_eq!(first["dry_run"], false);

    let a_contents = fs::read_to_string(vault_dir(&temp).join("a.md")).unwrap();
    assert!(
        a_contents.contains("[fresh:: 2026-10-02]")
            && a_contents.contains("[created:: 2026-09-29]")
            && a_contents.contains("[fresh:: 2026-10-08] ^next-one"),
        "seed stamps before the suffix:\n{a_contents}"
    );
    let b_contents = fs::read_to_string(vault_dir(&temp).join("b.md")).unwrap();
    assert!(
        b_contents.contains("[fresh::")
            && b_contents.contains("[created:: 2026-08-01]"),
        "note task is stamped:\n{b_contents}"
    );

    // A same-day rerun is an idempotent no-op.
    let (output, second) = seed_json(&temp, &[]);
    assert_success(&output);
    assert_eq!(second["stamped"]["ready"], 0);
    assert_eq!(second["stamped"]["other"], 0);
    assert!(second["skipped"]["already_stamped"].as_u64().unwrap() > 0);
    assert_eq!(second["files"].as_array().unwrap().len(), 0);

    // Nothing is due on cutover day.
    let (_, list) = list_json(&temp, &[]);
    assert_eq!(list["counts"]["new"], 0);
    assert_eq!(list["counts"]["due"], 0);
}

#[test]
fn seed_guard_refuses_and_force_overrides() {
    let temp = seed_vault("bob-cli-freshness-seed-guard");
    write_file(
        &vault_dir(&temp).join("c.md"),
        "- [ ] #task Previously seen [fresh:: 2026-10-01]\n",
    );
    let (output, value) = seed_json(&temp, &["--dry-run"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(value["ok"], false);

    let untouched = fs::read_to_string(vault_dir(&temp).join("a.md")).unwrap();
    assert!(
        !untouched.contains("[fresh::"),
        "guard refusal must not write:\n{untouched}"
    );

    let (output, forced) = seed_json(&temp, &["--dry-run", "--force"]);
    assert_success(&output);
    assert_eq!(forced["stamped"]["ready"], 3);
}

#[test]
fn seed_dry_run_lists_files_without_writing() {
    let temp = seed_vault("bob-cli-freshness-seed-race");
    let (output, value) = seed_json(&temp, &["--dry-run"]);
    assert_success(&output);
    let files = value["files"].as_array().expect("files");
    assert_eq!(files.len(), 2);
    let a_contents = fs::read_to_string(vault_dir(&temp).join("a.md")).unwrap();
    assert!(!a_contents.contains("[fresh::"));
}

#[test]
fn list_lane_rows_cover_pending_and_next() {
    let temp = TempDir::new("bob-cli-freshness-lanes");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("a.md"),
        "- [/] #task Pending chore [fresh:: 2026-10-07]\n\
        - [*] #task Next chore [fresh:: 2026-10-07]\n\
        - [*] #task Fresh next [fresh:: 2026-10-08]\n",
    );
    let (_, value) = list_json(&temp, &[]);
    assert_eq!(value["schema_version"], 19);
    let counts = &value["counts"];
    assert_eq!(counts["pending_due"], 1);
    assert_eq!(counts["next_due"], 1);
    assert_eq!(counts["walk"], 2);
    let queue = value["queue"].as_array().expect("queue array");
    assert_eq!(queue.len(), 2);
    assert_eq!(queue[0]["tier"], "pending");
    assert_eq!(queue[0]["lane"], "pending");
    assert!(queue[0]["state"].is_null());
    assert!(queue[0]["bucket"].is_null());
    assert_eq!(queue[0]["interval_source"], "pending");
    assert_eq!(queue[0]["due_on"], "2026-10-08");
    assert_eq!(queue[0]["days_overdue"], 0);
    assert_eq!(queue[1]["tier"], "next");
    assert_eq!(queue[1]["lane"], "next");
    assert!(queue[1]["state"].is_null());
    // Stamped-today lane tasks never queue.
    assert!(
        !queue.iter().any(|entry| entry["text"]
            .as_str()
            .is_some_and(|text| text.contains("Fresh next"))),
        "stamped-today lane task queued:\n{value}"
    );
}

#[test]
fn list_excludes_today_and_daily_lane_tasks() {
    let temp = TempDir::new("bob-cli-freshness-lane-scope");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("a.md"),
        "- [*] #task Lane today ^lane-today\n\
        - [*] #task Lane plain [fresh:: 2026-10-07]\n",
    );
    write_file(
        &vault.join("2026/20261008.md"),
        "- [*] #task Lane daily [fresh:: 2026-10-07]\n\
        \n\
        ## Pomodoros\n\
        \n\
        - [ ] (0900-0930) — REVIEW\n\
        \x20  - [[a#^lane-today]]\n",
    );
    let (_, value) = list_json(&temp, &[]);
    let queue = value["queue"].as_array().expect("queue array");
    let has = |needle: &str| {
        queue.iter().any(|entry| {
            entry["text"]
                .as_str()
                .is_some_and(|text| text.contains(needle))
        })
    };
    assert!(
        !has("Lane today"),
        "Today-linked lane task queued:\n{value}"
    );
    assert!(!has("Lane daily"), "daily-note lane task queued:\n{value}");
    assert!(has("Lane plain"), "plain lane task missing:\n{value}");
}

#[test]
fn list_lane_intervals_false_null_and_invalid() {
    // false turns the lane off: the never-stamped [*] leaves the walk.
    let temp = freshness_vault("bob-cli-freshness-lane-off");
    let config = temp.path().join("config.yml");
    write_file(&config, "freshness:\n  next_interval: false\n");
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json");
    let output = command.output().expect("run with lane off");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("list JSON");
    assert_eq!(value["config"]["next_interval"], false);
    assert_eq!(value["counts"]["next_due"], 0);
    assert!(
        !value["queue"]
            .as_array()
            .expect("queue")
            .iter()
            .any(|entry| {
                entry["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("Next thing"))
            }),
        "disabled lane still queued:\n{value}"
    );
    let human = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run lane-off human");
    assert_success(&human);
    assert!(
        stdout(&human).contains("next off"),
        "disabled lane header:\n{}",
        stdout(&human)
    );

    // null means the default 1: the lane still walks.
    write_file(&config, "freshness:\n  next_interval:\n");
    let (_, value) = {
        let mut command = bob_command();
        command
            .arg("freshness")
            .arg("list")
            .env("BOB_DIR", vault_dir(&temp))
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_NOW", NOW)
            .arg("-f")
            .arg("json");
        let output = command.output().expect("run with null lane");
        assert_success(&output);
        let value: Value =
            serde_json::from_str(stdout(&output).trim()).expect("list JSON");
        (output, value)
    };
    assert_eq!(value["config"]["next_interval"], 1);
    assert_eq!(value["counts"]["next_due"], 1);

    // anything else (including true) exits 2.
    for body in [
        "freshness:\n  next_interval: true\n",
        "freshness:\n  pending_interval: 0\n",
        "freshness:\n  next_interval: soon\n",
    ] {
        write_file(&config, body);
        let output = bob_command()
            .arg("freshness")
            .arg("list")
            .env("BOB_DIR", vault_dir(&temp))
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_NOW", NOW)
            .arg("-f")
            .arg("json")
            .output()
            .expect("run with invalid lane");
        assert_eq!(output.status.code(), Some(2), "body:\n{body}");
    }
}

#[test]
fn list_budget_meter_uses_upkeep() {
    let temp = freshness_vault("bob-cli-freshness-upkeep-meter");
    let config = temp.path().join("config.yml");
    write_file(&config, "freshness:\n  rotten_daily_budget: 15\n");
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run with budget");
    assert_success(&output);
    let human = stdout(&output);
    // Upkeep is 1 (the [x] stamp); the [*] stamp does not count.
    assert!(human.contains("✓ 1/15 today"), "upkeep meter:\n{human}");
}

fn keeps_vault(prefix: &str) -> TempDir {
    let temp = TempDir::new(prefix);
    let vault = temp.path().join("vault");
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("a.md"),
        "- [ ] #task At limit [fresh:: 2026-09-20] [keeps:: 3] [created:: 2026-09-01]\n\
        - [ ] #task Below limit [fresh:: 2026-09-20] [keeps:: 1]\n\
        - [ ] #task No streak [fresh:: 2026-09-20]\n\
        - [ ] #task Never kept\n",
    );
    temp
}

fn keeps_list_json(temp: &TempDir, now: &str, extra: &[&str]) -> Value {
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(temp))
        .env("BOB_NOW", now)
        .arg("-f")
        .arg("json");
    for arg in extra {
        command.arg(arg);
    }
    let output = command.output().expect("run keeps list");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("keeps list JSON")
}

#[test]
fn list_reports_keeps_and_decide_per_schema_9() {
    let temp = keeps_vault("bob-cli-freshness-keeps");
    let value = keeps_list_json(&temp, "2026-10-20", &[]);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 19);
    assert_eq!(value["config"]["decay"]["enabled"], true);
    assert_eq!(value["config"]["decay"]["keeps"], 3);
    assert!(value["config"]["decay"]["enter"].is_null());
    assert_eq!(value["config"]["decay"]["limits"]["pending"], 3);
    assert_eq!(value["config"]["decay"]["limits"]["next"], 3);
    assert_eq!(value["config"]["decay"]["limits"]["ready"], 3);
    let decay = value["config"]["decay"].as_object().expect("decay object");
    assert_eq!(decay.len(), 4, "decay has enabled/keeps/enter/limits");
    assert!(!decay.contains_key("active_from"));
    assert!(!decay.contains_key("active"));

    let queue = value["queue"].as_array().expect("queue array");
    let at_limit = queue
        .iter()
        .find(|entry| entry["text"] == "At limit")
        .expect("at-limit row");
    assert_eq!(at_limit["tier"], "rotten");
    assert_eq!(at_limit["keeps"], 3);
    assert_eq!(at_limit["decide"], true);
    let below = queue
        .iter()
        .find(|entry| entry["text"] == "Below limit")
        .expect("below-limit row");
    assert_eq!(below["keeps"], 1);
    assert_eq!(below["decide"], false);
    let plain = queue
        .iter()
        .find(|entry| entry["text"] == "No streak")
        .expect("no-streak row");
    assert_eq!(plain["keeps"], 0);
    assert_eq!(plain["decide"], false);
    assert_eq!(value["counts"]["decide"], 1);
    assert_eq!(value["counts"]["walk"], 4);

    // Human rows show `kept N×` and `· decide`; the header shows the
    // active threshold.
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_NOW", "2026-10-20")
        .output()
        .expect("run keeps list human");
    assert_success(&output);
    let human = stdout(&output);
    assert!(human.contains("keeps 3"), "threshold header:\n{human}");
    assert!(!human.contains("asks from"), "no activation date:\n{human}");
    assert!(human.contains("kept 3×"), "kept row:\n{human}");
    assert!(human.contains("decide"), "decide marker:\n{human}");
}

#[test]
fn list_decides_on_early_dates() {
    let temp = keeps_vault("bob-cli-freshness-keeps-early");
    for now in ["2026-10-04", NOW, "2026-10-18", "2026-10-19", "2026-10-20"] {
        let value = keeps_list_json(&temp, now, &[]);
        assert_eq!(value["schema_version"], 19, "{now}");
        assert_eq!(value["counts"]["decide"], 1, "{now}");
        let queue = value["queue"].as_array().expect("queue array");
        let at_limit = queue
            .iter()
            .find(|entry| entry["text"] == "At limit")
            .expect("at-limit row");
        assert_eq!(at_limit["keeps"], 3, "{now}");
        assert_eq!(at_limit["decide"], true, "{now}");

        let output = bob_command()
            .arg("freshness")
            .arg("list")
            .env("BOB_DIR", vault_dir(&temp))
            .env("BOB_NOW", now)
            .output()
            .expect("run early list human");
        assert_success(&output);
        let human = stdout(&output);
        assert!(
            human.contains("keeps 3"),
            "threshold header on {now}:\n{human}"
        );
        assert!(
            !human.contains("asks from"),
            "no activation date on {now}:\n{human}"
        );
        assert!(
            human.contains("decide"),
            "decision marker on {now}:\n{human}"
        );
    }
}

#[test]
fn list_decay_off_and_zero_limit() {
    let temp = keeps_vault("bob-cli-freshness-keeps-off");
    let config = temp.path().join("config.yml");
    write_file(&config, "freshness:\n  decay: false\n");
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-10-20")
        .arg("-f")
        .arg("json");
    let output = command.output().expect("run with decay off");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("off JSON");
    assert_eq!(value["config"]["decay"]["enabled"], false);
    assert_eq!(value["config"]["decay"]["limits"]["pending"], 3);
    assert_eq!(value["config"]["decay"]["limits"]["next"], 3);
    assert_eq!(value["config"]["decay"]["limits"]["ready"], 3);
    assert_eq!(value["counts"]["decide"], 0);
    let off_human = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-10-20")
        .output()
        .expect("run decay-off human");
    assert_success(&off_human);
    let off_text = stdout(&off_human);
    assert!(
        off_text.contains("keeps 3") && off_text.contains("decay off"),
        "decay-off header:\n{off_text}"
    );

    // A zero limit asks on every due Ready re-confirmation.
    write_file(&config, "freshness:\n  decay:\n    keeps: 0\n");
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-10-20")
        .arg("-f")
        .arg("json")
        .output()
        .expect("run with zero keeps");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("zero JSON");
    assert_eq!(value["config"]["decay"]["keeps"], 0);
    assert_eq!(value["config"]["decay"]["limits"]["pending"], 0);
    assert_eq!(value["config"]["decay"]["limits"]["next"], 0);
    assert_eq!(value["config"]["decay"]["limits"]["ready"], 0);
    let queue = value["queue"].as_array().expect("queue array");
    let plain = queue
        .iter()
        .find(|entry| entry["text"] == "No streak")
        .expect("no-streak row");
    assert_eq!(plain["decide"], true);
    let zero_human = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-10-20")
        .output()
        .expect("run zero-keeps human");
    assert_success(&zero_human);
    let zero_text = stdout(&zero_human);
    assert!(
        zero_text.contains("keeps 0 · asks every review"),
        "zero-limit header:\n{zero_text}"
    );
}

#[test]
fn list_reports_per_rung_limits_mixed_header_and_lane_decide() {
    let temp = TempDir::new("bob-cli-freshness-rung-limits");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("a.md"),
        "- [ ] #task Ready at limit [fresh:: 2026-09-20] [keeps:: 2]\n\
         - [*] #task Next at limit [fresh:: 2026-09-20] [keeps:: 3]\n\
         - [/] #task Pending at limit [fresh:: 2026-09-20] [keeps:: 2]\n\
         - [*] #task Next below [fresh:: 2026-09-20] [keeps:: 2]\n",
    );
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        "freshness:\n  decay:\n    pending_keeps: 2\n    next_keeps: 3\n    ready_keeps: 2\n",
    );
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-10-20")
        .arg("-f")
        .arg("json")
        .output()
        .expect("run mixed-rung json");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("mixed JSON");
    assert_eq!(value["schema_version"], 19);
    assert_eq!(value["config"]["decay"]["keeps"], 3);
    assert_eq!(value["config"]["decay"]["limits"]["pending"], 2);
    assert_eq!(value["config"]["decay"]["limits"]["next"], 3);
    assert_eq!(value["config"]["decay"]["limits"]["ready"], 2);
    let queue = value["queue"].as_array().expect("queue array");
    let row_of = |text: &str| {
        queue
            .iter()
            .find(|entry| entry["text"] == text)
            .unwrap_or_else(|| panic!("missing row {text}:\n{value}"))
    };
    let ready = row_of("Ready at limit");
    assert_eq!(ready["tier"], "rotten");
    assert_eq!(ready["keeps"], 2);
    assert_eq!(ready["decide"], true);
    let next = row_of("Next at limit");
    assert_eq!(next["tier"], "next");
    assert_eq!(next["keeps"], 3);
    assert_eq!(next["decide"], true);
    let pending = row_of("Pending at limit");
    assert_eq!(pending["tier"], "pending");
    assert_eq!(pending["keeps"], 2);
    assert_eq!(pending["decide"], true);
    let below = row_of("Next below");
    assert_eq!(below["tier"], "next");
    assert_eq!(below["decide"], false);

    let human = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-10-20")
        .output()
        .expect("run mixed-rung human");
    assert_success(&human);
    let text = stdout(&human);
    assert!(
        text.contains("keeps WIP 2 · Next 3 · Ready 2"),
        "mixed header:\n{text}"
    );

    write_file(&config, "freshness:\n  decay:\n    next_keeps: false\n");
    let off_rung = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", "2026-10-20")
        .output()
        .expect("run false-rung human");
    assert_success(&off_rung);
    let off_text = stdout(&off_rung);
    assert!(
        off_text.contains("keeps WIP 3 · Next off · Ready 3"),
        "false-rung header:\n{off_text}"
    );
}

#[test]
fn list_invalid_decay_exits_2() {
    let temp = keeps_vault("bob-cli-freshness-keeps-bad");
    let config = temp.path().join("config.yml");
    write_file(&config, "freshness:\n  decay:\n    keeps: soon\n");
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json")
        .output()
        .expect("run with invalid decay");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn seed_preserves_existing_keeps() {
    // A keep streak without a fresh stamp is still a seed candidate;
    // the seed stamps the date but must never reset the streak.
    let temp = TempDir::new("bob-cli-freshness-seed-keeps");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(&vault.join("a.md"), "- [ ] #task Kept before [keeps:: 2]\n");
    let (output, value) = seed_json(&temp, &[]);
    assert_success(&output);
    assert_eq!(value["schema_version"], 19);
    assert_eq!(value["stamped"]["ready"], 1);
    let contents =
        fs::read_to_string(vault.join("a.md")).expect("read seeded line");
    assert!(
        contents.contains("[keeps:: 2]"),
        "seed must preserve keeps:\n{contents}"
    );
    assert!(
        contents.contains("[fresh::"),
        "seed must stamp:\n{contents}"
    );
}

#[test]
fn seed_invariance_abort_lists_the_line() {
    let temp = seed_vault("bob-cli-freshness-seed-invariance");
    // A misplaced, malformed fresh hides `created` from both parsers;
    // repairing the placement would change the parsed fields, so the
    // seed aborts with no writes.
    write_file(
        &vault_dir(&temp).join("c.md"),
        "- [ ] #task Tricky [created:: 2026-09-01] [fresh:: not-a-date]\n",
    );
    let (output, value) = seed_json(&temp, &["--dry-run"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(value["ok"], false);
    let error = value["error"].as_str().unwrap();
    assert!(
        error.contains("c.md:1"),
        "abort must list the line:\n{error}"
    );
    let a_contents = fs::read_to_string(vault_dir(&temp).join("a.md")).unwrap();
    assert!(
        !a_contents.contains("[fresh::"),
        "invariance abort must not write:\n{a_contents}"
    );
}

#[test]
fn list_tracker_intervals_and_hide_gate() {
    // `^prj` review is gated by sync's `#hide` alone: open tasks in
    // the same note no longer suppress the tracker.
    let temp = TempDir::new("bob-cli-freshness-tracker-corrections");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(&vault.join("p.md"), "- [ ] #task Empty project ^prj\n");
    write_file(
        &vault.join("busy.md"),
        "- [ ] #task Busy project ^prj\n- [?] #task Waiting work\n",
    );
    write_file(
        &vault.join("hidden.md"),
        "- [ ] #task Hidden project #hide ^prj\n",
    );
    write_file(
        &vault.join("r.md"),
        "- [ ] #task Read me [fresh:: 2026-10-05] ^ref\n",
    );
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        "freshness:\n  interval: 3\n  project_interval: 1\n  reference_interval: false\n",
    );
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json");
    let output = command.output().expect("run tracker list");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("list JSON");
    assert_eq!(value["schema_version"], 19);
    assert_eq!(value["config"]["project_interval"], 1);
    assert!(value["config"].get("reference_interval").is_none());
    // Both visible projects walk, whatever their notes hold; the
    // hidden one stays out.
    let tiers: Vec<String> = value["queue"]
        .as_array()
        .expect("queue array")
        .iter()
        .map(|row| {
            format!(
                "{}:{}:{}",
                row["path"].as_str().unwrap_or("?"),
                row["line"].as_u64().unwrap_or(0),
                row["tier"].as_str().unwrap_or("?")
            )
        })
        .collect();
    assert!(
        tiers.iter().any(|key| key == "p.md:1:projects"),
        "empty project must walk in PROJECTS:\n{value}"
    );
    assert!(
        tiers.iter().any(|key| key == "busy.md:1:projects"),
        "project with open tasks must still walk:\n{value}"
    );
    assert!(
        !tiers.iter().any(|key| key.starts_with("hidden.md:")),
        "hidden project must stay out:\n{value}"
    );
    // The obsolete false key is ignored; the ordinary configured
    // interval makes the reference due with the ordinary source/tier.
    let reference = value["queue"]
        .as_array()
        .expect("queue array")
        .iter()
        .find(|row| row["path"] == "r.md")
        .expect("reference row");
    assert_eq!(reference["interval_source"], "config");
    assert_eq!(reference["interval"], 3);
    assert_eq!(reference["due_on"], "2026-10-08");
    assert_eq!(reference["tier"], "ref");
    assert_eq!(reference["base_tier"], "rotten");
    assert_eq!(reference["state"], "rotten");
    // The project uses the 1-day cadence with source `project`.
    let project = value["queue"]
        .as_array()
        .expect("queue array")
        .iter()
        .find(|row| row["path"] == "p.md")
        .expect("project row");
    assert_eq!(project["interval_source"], "project");
    assert_eq!(project["interval"], 1);
}

#[test]
fn list_invalid_tracker_intervals_exit_2() {
    let temp = freshness_vault("bob-cli-freshness-tracker-bad");
    let config = temp.path().join("config.yml");
    write_file(&config, "freshness:\n  project_interval: false\n");
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json")
        .output()
        .expect("run with invalid tracker interval");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn list_walks_projects_after_new_with_decoupled_counts() {
    let temp = TempDir::new("bob-cli-freshness-trackers");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(&vault.join("p.md"), "- [ ] #task Empty project ^prj\n");
    write_file(
        &vault.join("h.md"),
        "- [ ] #task Hidden project #hide ^prj\n",
    );
    write_file(
        &vault.join("full.md"),
        "- [ ] #task Full project ^prj\n- [ ] #task Real work\n",
    );
    write_file(&vault.join("r.md"), "- [ ] #task Read me ^ref\n");
    // Leftover frontmatter schedules no longer gate tracker review: both walk.
    write_file(
        &vault.join("fut.md"),
        "---\nscheduled: 2026-10-20\n---\n- [ ] #task Future project ^prj\n",
    );
    write_file(
        &vault.join("bad.md"),
        "---\nscheduled: someday\n---\n- [ ] #task Broken project ^prj\n",
    );
    let (_, value) = list_json(&temp, &[]);
    assert_eq!(value["schema_version"], 19);
    let tiers: Vec<&str> = value["queue"]
        .as_array()
        .expect("queue array")
        .iter()
        .map(|row| row["tier"].as_str().expect("tier string"))
        .collect();
    // The unstamped ordinary row is NEW, followed by visible `^prj` rows in
    // PROJECTS and the reading task in REF; the hidden project stays out.
    assert_eq!(
        tiers,
        vec!["new", "projects", "projects", "projects", "projects", "ref"]
    );
    let keys: Vec<String> = value["queue"]
        .as_array()
        .expect("queue array")
        .iter()
        .map(|row| {
            format!(
                "{}:{}",
                row["path"].as_str().unwrap_or("?"),
                row["line"].as_u64().unwrap_or(0)
            )
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            "full.md:2",
            "bad.md:4",
            "full.md:1",
            "fut.md:4",
            "p.md:1",
            "r.md:1",
        ]
    );
    assert!(
        !keys.iter().any(|key| key.starts_with("h.md")),
        "hidden ^prj must be absent:\n{value}"
    );
    let counts = &value["counts"];
    // Ready states: an ordinary, a reading, and four PROJECTS NEW tasks.
    assert_eq!(counts["new"], 6);
    assert_eq!(counts["due"], 6);
    assert_eq!(counts["projects_due"], 4);
    assert!(counts.get("references_due").is_none());
    assert_eq!(counts["by_tier"]["new"], 1);
    assert_eq!(counts["by_tier"]["projects"], 4);
    assert_eq!(counts["by_tier"]["ref"], 1);
    assert!(counts["by_tier"].get("references").is_none());
    assert_eq!(counts["walk"], 6);
    // The header tier numbers sum to the walk.
    let header_sum = counts["by_tier"]["pre"].as_u64().unwrap_or(99)
        + counts["by_tier"]["new"].as_u64().unwrap_or(99)
        + counts["by_tier"]["projects"].as_u64().unwrap_or(99)
        + counts["by_tier"]["ref"].as_u64().unwrap_or(99)
        + counts["by_tier"]["pending"].as_u64().unwrap_or(99)
        + counts["by_tier"]["next"].as_u64().unwrap_or(99)
        + counts["by_tier"]["tickler"].as_u64().unwrap_or(99)
        + counts["by_tier"]["rotten"].as_u64().unwrap_or(99)
        + counts["by_tier"]["post"].as_u64().unwrap_or(99);
    assert_eq!(header_sum, counts["walk"].as_u64().expect("walk number"));
    // No project-schedule lint survives the gate removal.
    let codes: Vec<&str> = value["warnings"]
        .as_array()
        .expect("warnings array")
        .iter()
        .filter_map(|warning| warning["code"].as_str())
        .collect();
    assert!(
        !codes.contains(&"project_scheduled_invalid"),
        "schedule gate is gone, but warned: {codes:?}"
    );
}

#[test]
fn list_human_shows_ref_before_rotten_divider() {
    let temp = TempDir::new("bob-cli-freshness-references-human");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(&vault.join("r.md"), "- [ ] #task Read me ^ref\n");
    write_file(
        &vault.join("old.md"),
        "- [ ] #task Stale bread [fresh:: 2026-09-20]\n",
    );
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bob freshness list");
    assert_success(&output);
    let human = stdout(&output);
    assert!(
        human.contains("REVIEW 2 due")
            && human.contains("0 new")
            && human.contains("1 ref")
            && human.contains("1 rotten"),
        "header tier numbers must sum to walk:\n{human}"
    );
    assert!(
        human.contains("REF 1") && human.contains("ROTTEN 1"),
        "expected REF and ROTTEN groups:\n{human}"
    );
    assert_text_order(
        &human,
        &["REVIEW", "REF 1", "commitments done", "ROTTEN"],
    );
}

/// REF rows say why they are due, and the counts cover the whole vault
/// whatever `--limit` shows.
#[test]
fn list_gathers_due_reading_tasks_in_ref() {
    let temp = TempDir::new("bob-cli-freshness-ref");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("a.md"),
        "- [ ] #task #ref Fresh report [created:: 2026-10-07]\n\
         - [/] #task #ref Deep read [fresh:: 2026-10-07]\n\
         - [/] #task #ref Unconfirmed\n\
         - [*] #task #ref Soon [fresh:: 2026-10-05] [keeps:: 3]\n\
         - [ ] #task #ref Back [fresh:: 2026-10-01] [scheduled:: 2026-10-06]\n\
         - [ ] #task #ref Free again [fresh:: 2026-10-05] \
         [unblocked:: 2026-10-08]\n\
         - [ ] #task #ref Old [fresh:: 2026-09-29]\n\
         - [ ] #task Bare idea\n\
         - [/] #task Work [fresh:: 2026-10-07]\n",
    );
    let (_, value) = list_json(&temp, &[]);
    assert_eq!(value["schema_version"], 19);
    let counts = &value["counts"];
    assert_eq!(counts["ref_due"], 7);
    assert_eq!(
        counts["by_tier"],
        serde_json::json!({
            "pre": 0, "gmail": 0, "new": 1, "projects": 0, "in_review": 0,
            "ref": 7, "pending": 1, "next": 0, "recurring": 0, "tickler": 0,
            "rotten": 0, "post": 0,
        })
    );
    assert_eq!(counts["walk"], 9);
    // Lane counts mirror the groups; state counts ignore them.
    assert_eq!(counts["pending_due"], 1);
    assert_eq!(counts["next_due"], 0);
    assert_eq!(counts["new"], 2);
    assert_eq!(counts["resurfaced"], 2);
    assert_eq!(counts["rotten"], 1);
    assert_eq!(counts["decide"], 1);
    let (_, limited) = list_json(&temp, &["--limit", "2"]);
    assert_eq!(limited["queue"].as_array().expect("queue").len(), 2);
    assert_eq!(&limited["counts"], counts);

    let output = bob_command()
        .args(["freshness", "list"])
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bob freshness list");
    assert_success(&output);
    let human = stdout(&output);
    assert!(
        human.contains("0 in review - 7 ref - 1 pending"),
        "header:\n{human}"
    );
    let section: Vec<String> = human
        .lines()
        .skip_while(|line| line.trim() != "REF 7")
        .take_while(|line| !line.trim().is_empty())
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        section,
        [
            "REF 7",
            "a.md:1 Fresh report New - created 2026-10-07",
            "a.md:3 Unconfirmed in WIP - never confirmed",
            "a.md:2 Deep read \
             in WIP - due today - fresh 2026-10-07- every 1d (pending)",
            "a.md:4 Soon in NEXT - 2d overdue - fresh 2026-10-05- \
             every 1d (next) - kept 3× - decide",
            "a.md:5 Back \
             tickler - scheduled 2026-10-06 - fresh 2026-10-01",
            "a.md:6 Free again \
             tickler - unblocked 2026-10-08 - fresh 2026-10-05",
            "a.md:7 Old \
             rotten 2d - fresh 2026-09-29- every 7d (default)",
        ],
        "REF section:\n{human}"
    );
    assert_text_order(&human, &["NEW 1", "REF 7", "PENDING 1"]);

    // With nothing to read the group is gone, and its counts are zero.
    write_file(&vault.join("a.md"), "- [ ] #task Bare idea\n");
    let (_, value) = list_json(&temp, &[]);
    assert_eq!(value["counts"]["ref_due"], 0);
    assert_eq!(value["counts"]["by_tier"]["ref"], 0);
}

fn checklist_vault(prefix: &str) -> TempDir {
    let temp = TempDir::new(prefix);
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("gtd_daily.md"),
        "\
- [ ] #task #gtd #pre Check weather [repeat:: every day when done] [scheduled:: 2026-10-01]\n\
- [?] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-08]\n\
- [?] #task #gtd #pre Future stretch [repeat:: every day when done] [scheduled:: 2026-10-09]\n\
- [ ] #task #gtd #pre Today linked [repeat:: every day when done] [scheduled:: 2026-10-01] ^today-chore\n\
- [ ] #task #gtd #post Morning review [repeat:: every day when done] [scheduled:: 2026-10-01]\n\
- [ ] #task #pre Incomplete tags [repeat:: every week]\n\
- [ ] #task #gtd #pre #post Triple tagged [repeat:: every day]\n",
    );
    write_file(
        &vault.join("2026/20261008.md"),
        "\
- [ ] #task #gtd #pre Daily note chore [repeat:: every day when done] [scheduled:: 2026-10-01]\n\
\n\
## Pomodoros\n\
\n\
- [ ] (0900-0930) — REVIEW\n\
\x20  - [[gtd_daily#^today-chore]]\n",
    );
    temp
}

#[test]
fn list_json_and_human_cover_checklist_tiers() {
    let temp = checklist_vault("bob-cli-freshness-checklist");
    let (_, value) = list_json(&temp, &[]);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 19);

    let queue = value["queue"].as_array().expect("queue array");
    let texts: Vec<&str> = queue
        .iter()
        .map(|entry| entry["text"].as_str().unwrap_or("?"))
        .collect();
    assert!(
        texts.iter().any(|text| text.contains("Check weather")),
        "past-scheduled PRE chore missing:\n{value}"
    );
    assert!(
        texts.iter().any(|text| text.contains("Brush teeth")),
        "[?] PRE chore missing:\n{value}"
    );
    assert!(
        texts.iter().any(|text| text.contains("Today linked")),
        "Today-linked PRE chore missing:\n{value}"
    );
    assert!(
        texts.iter().any(|text| text.contains("Daily note chore")),
        "daily-note PRE chore missing:\n{value}"
    );
    assert!(
        texts.iter().any(|text| text.contains("Morning review")),
        "POST closeout missing:\n{value}"
    );
    assert!(
        texts.iter().any(|text| text.contains("Triple tagged")),
        "conflict PRE row missing:\n{value}"
    );
    assert!(
        !texts.iter().any(|text| text.contains("Future stretch")),
        "future-scheduled chore queued:\n{value}"
    );
    assert!(
        !texts.iter().any(|text| text.contains("Incomplete tags")),
        "incomplete-tag row queued:\n{value}"
    );

    let tiers: Vec<&str> = queue
        .iter()
        .map(|entry| entry["tier"].as_str().unwrap())
        .collect();
    assert_eq!(tiers.first().copied(), Some("pre"));
    assert_eq!(tiers.last().copied(), Some("post"));
    assert!(tiers.iter().all(|tier| *tier == "pre" || *tier == "post"));

    let brush = queue
        .iter()
        .find(|entry| {
            entry["text"]
                .as_str()
                .is_some_and(|text| text.contains("Brush teeth"))
        })
        .expect("brush row");
    assert_eq!(brush["tier"], "pre");
    assert!(brush["lane"].is_null(), "null lane for [?]:\n{brush}");
    assert!(brush["state"].is_null());
    assert!(brush["due_on"].is_null());

    let weather = queue
        .iter()
        .find(|entry| {
            entry["text"]
                .as_str()
                .is_some_and(|text| text.contains("Check weather"))
        })
        .expect("weather row");
    assert_eq!(weather["lane"], "ready");

    let counts = &value["counts"];
    assert_eq!(counts["pre_due"], counts["by_tier"]["pre"]);
    assert_eq!(counts["post_due"], counts["by_tier"]["post"]);
    assert_eq!(counts["by_tier"]["post"], 1);
    assert_eq!(
        counts["walk"],
        counts["by_tier"]["pre"].as_u64().unwrap() + 1
    );

    let codes: Vec<&str> = value["warnings"]
        .as_array()
        .expect("warnings array")
        .iter()
        .filter_map(|warning| warning["code"].as_str())
        .collect();
    assert!(
        codes.contains(&"checklist_tag_incomplete"),
        "missing incomplete lint:\n{value}"
    );
    assert!(
        codes.contains(&"checklist_tag_conflict"),
        "missing conflict lint:\n{value}"
    );
    assert!(
        codes.contains(&"checklist_repeat_not_when_done"),
        "missing when-done lint:\n{value}"
    );

    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bob freshness list");
    assert_success(&output);
    let human = stdout(&output);
    assert!(
        human.contains("PRE")
            && human.contains("POST")
            && human.contains("review closeout")
            && human.contains("Checklist · complete to resolve")
            && human.contains("Closeout · complete last"),
        "expected PRE-first / POST-last human sections:\n{human}"
    );
    assert_text_order(&human, &["REVIEW", "PRE", "review closeout", "POST"]);
}

#[test]
fn list_stages_order_rows_and_render() {
    let temp = TempDir::new("bob-cli-freshness-stages");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("gtd_daily.md"),
        "\
- [?] #task #gtd #pre Plain chore [scheduled:: 2026-10-08]\n\
- [?] #task #gtd #pre #browser Check weather [scheduled:: 2026-10-08]\n\
- [?] #task #gtd #pre #terminal Clean agents [scheduled:: 2026-10-08]\n\
- [?] #task #gtd #post Morning review [scheduled:: 2026-10-08]\n\
- [?] #task #gtd #post #periods Weekly review [scheduled:: 2026-10-08]\n",
    );
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        "freshness:\n  pre_stages: [terminal, browser]\n  post_stages: [periods]\n",
    );
    let mut command = bob_command();
    command
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .arg("-f")
        .arg("json");
    let output = command.output().expect("run staged list -f json");
    assert_success(&output);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("list JSON");
    assert_eq!(value["schema_version"], 19);
    assert_eq!(
        value["config"]["pre_stages"],
        serde_json::json!(["terminal", "browser"])
    );
    assert_eq!(
        value["config"]["post_stages"],
        serde_json::json!(["periods"])
    );
    // Config beats line order: terminal, browser, unstaged, then POST
    // in the same stage-first order.
    let queue = value["queue"].as_array().expect("queue array");
    let texts: Vec<&str> = queue
        .iter()
        .map(|entry| entry["text"].as_str().unwrap_or("?"))
        .collect();
    assert_text_order(
        &texts.join("\n"),
        &[
            "Clean agents",
            "Check weather",
            "Plain chore",
            "Weekly review",
            "Morning review",
        ],
    );
    let stage_of = |text: &str| {
        queue
            .iter()
            .find(|entry| {
                entry["text"]
                    .as_str()
                    .is_some_and(|entry| entry.contains(text))
            })
            .unwrap_or_else(|| panic!("missing row {text}"))
    };
    assert_eq!(stage_of("Clean agents")["stage"], "terminal");
    assert_eq!(stage_of("Clean agents")["stage_rank"], 1);
    assert_eq!(stage_of("Clean agents")["stage_total"], 1);
    assert_eq!(stage_of("Check weather")["stage"], "browser");
    assert!(stage_of("Plain chore")["stage"].is_null());
    assert!(stage_of("Plain chore")["stage_rank"].is_null());
    assert_eq!(stage_of("Weekly review")["stage"], "periods");
    assert!(stage_of("Morning review")["stage"].is_null());
    assert!(
        value["warnings"].as_array().expect("warnings").is_empty(),
        "no stage lints on a clean staged vault:\n{value}"
    );

    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_NOW", NOW)
        .output()
        .expect("run staged bob freshness list");
    assert_success(&output);
    let human = stdout(&output);
    // Non-TTY separators are `-`; the hardcoded `·` inside the
    // unstaged details stays as written.
    assert!(
        human.contains("PRE 3 - terminal → browser")
            && human.contains("TERMINAL - complete to resolve")
            && human.contains("BROWSER - complete to resolve")
            && human.contains("Plain chore")
            && human.contains("Checklist · complete to resolve")
            && human.contains("POST 2 - periods")
            && human.contains("PERIODS - complete to resolve")
            && human.contains("Closeout · complete last"),
        "staged human headings and details:\n{human}"
    );
}

fn recurring_vault(prefix: &str) -> TempDir {
    let temp = TempDir::new(prefix);
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("recur.md"),
        "\
- [ ] #task Monthly salary [repeat:: every month on the 1st] [scheduled:: 2026-10-01]\n\
- [ ] #task Yearly due [repeat:: every year] [due:: 2026-10-05]\n\
- [?] #task Future maybe [repeat:: every week] [scheduled:: 2026-10-20]\n\
- [ ] #task Water plants [repeat:: every week]\n\
- [ ] #task Today recur [repeat:: every week] [scheduled:: 2026-10-01] ^recur-today\n\
- [ ] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-01]\n\
- [ ] #task Stale bread [fresh:: 2026-09-20]\n",
    );
    write_file(
        &vault.join("2026/20261008.md"),
        "\
# 2026-10-08\n\
\n\
## Pomodoros\n\
\n\
- [ ] (0900-0930) — REVIEW\n\
\x20  - [[recur#^recur-today]]\n",
    );
    temp
}

#[test]
fn list_json_and_human_cover_recurring_tier() {
    let temp = recurring_vault("bob-cli-freshness-recurring");
    let (_, value) = list_json(&temp, &[]);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 19);

    let queue = value["queue"].as_array().expect("queue array");
    let tier_of = |text: &str| {
        queue
            .iter()
            .find(|entry| {
                entry["text"].as_str().is_some_and(|t| t.contains(text))
            })
            .map(|entry| entry["tier"].as_str().unwrap().to_string())
    };
    assert_eq!(tier_of("Monthly salary").as_deref(), Some("recurring"));
    assert_eq!(tier_of("Yearly due").as_deref(), Some("recurring"));
    assert_eq!(tier_of("Brush teeth").as_deref(), Some("pre"));
    assert_eq!(tier_of("Stale bread").as_deref(), Some("rotten"));
    for missing in ["Future maybe", "Water plants", "Today recur"] {
        assert!(
            !queue.iter().any(|entry| entry["text"]
                .as_str()
                .is_some_and(|t| t.contains(missing))),
            "out-of-scope recurring row queued ({missing}):\n{value}"
        );
    }

    let monthly = queue
        .iter()
        .find(|entry| {
            entry["text"]
                .as_str()
                .is_some_and(|t| t.contains("Monthly"))
        })
        .expect("monthly row");
    assert_eq!(monthly["lane"], "ready");
    assert!(monthly["state"].is_null());
    assert!(monthly["bucket"].is_null());
    assert_eq!(monthly["due_on"], "2026-10-01");
    assert_eq!(monthly["days_overdue"], 7);
    assert_eq!(monthly["decide"], false);

    let yearly = queue
        .iter()
        .find(|entry| {
            entry["text"].as_str().is_some_and(|t| t.contains("Yearly"))
        })
        .expect("yearly row");
    assert_eq!(yearly["due_on"], "2026-10-05");
    assert_eq!(yearly["days_overdue"], 3);

    // RECURRING order is due_on ↑: the 10-01 row comes first.
    let tiers: Vec<&str> = queue
        .iter()
        .map(|entry| entry["tier"].as_str().unwrap())
        .collect();
    assert_eq!(tiers, vec!["pre", "recurring", "recurring", "rotten"]);
    let texts: Vec<&str> = queue
        .iter()
        .map(|entry| entry["text"].as_str().unwrap())
        .collect();
    assert!(texts[1].contains("Monthly"), "order:\n{value}");
    assert!(texts[2].contains("Yearly"), "order:\n{value}");

    let counts = &value["counts"];
    assert_eq!(counts["by_tier"]["recurring"], 2);
    assert_eq!(counts["recurring_due"], 2);
    assert_eq!(counts["walk"], 4);
    assert_eq!(
        counts["walk"].as_u64().unwrap(),
        counts["by_tier"]["pre"].as_u64().unwrap()
            + counts["by_tier"]["recurring"].as_u64().unwrap()
            + counts["by_tier"]["rotten"].as_u64().unwrap()
    );
    // Recurring rows add nothing to the Ready-state totals.
    assert_eq!(counts["due"], 1);
    assert_eq!(counts["rotten"], 1);

    let codes: Vec<&str> = value["warnings"]
        .as_array()
        .expect("warnings array")
        .iter()
        .filter_map(|warning| warning["code"].as_str())
        .collect();
    assert!(
        codes.contains(&"recurring_undated"),
        "missing undated-recurring lint:\n{value}"
    );

    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bob freshness list");
    assert_success(&output);
    let human = stdout(&output);
    assert!(
        human.contains("RECURRING")
            && human.contains("Recurring · 7d overdue · since 2026-10-01"),
        "expected RECURRING human section:\n{human}"
    );
    assert_text_order(
        &human,
        &["REVIEW", "RECURRING", "commitments done", "ROTTEN"],
    );
}

#[test]
fn list_hidden_reference_stays_out_while_visible_walks() {
    // Closeout removed the transitional `^ref` hide bypass: a hidden
    // recurring `^ref` keeps ordinary visibility (excluded), a visible
    // recurring `^ref` walks RECURRING (never REF), and an
    // ordinary hidden `^ref` stays out like any hidden task.
    let temp = TempDir::new("bob-cli-freshness-recurring-ref-parity");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("recur.md"),
        "- [ ] #task Hidden #hide [repeat:: every week] [scheduled:: 2026-10-01] ^ref\n\
- [ ] #task Visible [repeat:: every week] [scheduled:: 2026-10-01] ^ref\n\
- [ ] #task Ordinary hidden #hide ^ref\n\
- [ ] #task Ordinary visible ^ref\n",
    );
    let (_, value) = list_json(&temp, &[]);
    assert_eq!(value["ok"], true);
    let queue = value["queue"].as_array().expect("queue array");
    let tier_of = |text: &str| {
        queue
            .iter()
            .find(|entry| {
                entry["text"].as_str().is_some_and(|t| t.contains(text))
            })
            .map(|entry| entry["tier"].as_str().unwrap().to_string())
    };
    assert!(
        tier_of("Hidden").is_none(),
        "hidden recurring ^ref must stay out:\n{value}"
    );
    assert_eq!(
        tier_of("Visible").as_deref(),
        Some("recurring"),
        "visible recurring ^ref walks RECURRING:\n{value}"
    );
    assert!(
        tier_of("Ordinary hidden").is_none(),
        "ordinary hidden ^ref must stay out:\n{value}"
    );
    assert_eq!(
        tier_of("Ordinary visible").as_deref(),
        Some("ref"),
        "ordinary visible ^ref walks REF:\n{value}"
    );
}

/// UB1/UB10/UB11: `bob freshness list` reports the unblock tickler
/// with its return source (schema 15).
#[test]
fn list_unblocked_tickler_reports_return_source() {
    let temp = TempDir::new("bob-cli-freshness-unblocked");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("a.md"),
        "- [ ] #task Unblocked widget [fresh:: 2026-10-01] [unblocked:: 2026-10-08]\n\
- [ ] #task Both sources [fresh:: 2026-10-01] [unblocked:: 2026-10-07] [scheduled:: 2026-10-06]\n\
- [ ] #task Scheduled pie [fresh:: 2026-10-05] [scheduled:: 2026-10-07]\n",
    );
    let (_, value) = list_json(&temp, &[]);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema_version"], 19);
    let queue = value["queue"].as_array().expect("queue array");
    let row_of = |text: &str| {
        queue
            .iter()
            .find(|entry| entry["text"] == text)
            .unwrap_or_else(|| panic!("missing row {text}:\n{value}"))
    };

    let unblocked = row_of("Unblocked widget");
    assert_eq!(unblocked["tier"], "tickler");
    assert_eq!(unblocked["state"], "resurfaced");
    assert_eq!(unblocked["bucket"], "rotten");
    assert_eq!(unblocked["due_on"], "2026-10-08");
    assert_eq!(unblocked["returned_by"], "unblocked");
    assert_eq!(unblocked["unblocked_on"], "2026-10-08");

    let both = row_of("Both sources");
    assert_eq!(both["tier"], "tickler");
    assert_eq!(both["due_on"], "2026-10-07");
    assert_eq!(both["returned_by"], "unblocked");
    assert_eq!(both["unblocked_on"], "2026-10-07");

    let scheduled = row_of("Scheduled pie");
    assert_eq!(scheduled["tier"], "tickler");
    assert_eq!(scheduled["returned_by"], "scheduled");
    assert!(scheduled["unblocked_on"].is_null());

    let human_output = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bob freshness list");
    assert_success(&human_output);
    let human = stdout(&human_output);
    assert!(
        human.contains("tickler - unblocked 2026-10-08 - fresh 2026-10-01"),
        "unblock tickler copy:\n{human}"
    );
    assert!(
        human.contains("tickler - scheduled 2026-10-07 - fresh 2026-10-05"),
        "scheduled tickler copy:\n{human}"
    );
}

/// SP17: the isolated seed keeps planned work in its established today bucket.
#[test]
fn snoozed_seed_preserves_today_bucket_counters_and_idempotence() {
    let temp = TempDir::new("bob-cli-snoozed-seed");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    let mut tasks: String = (0..7)
        .map(|i| format!("- [ ] #task Backlog {i} ^backlog-{i}\n"))
        .collect();
    tasks.push_str("- [ ] #task Linked ^linked\n- [*] #task Next ^next\n- [/] #task Pending ^pending\n- [?] #task Blocked ^blocked\n- [ ] #task Ignored Ready ^ready\n");
    write_file(&vault.join("jobs.md"), &tasks);
    let daily = "## Pomodoros\n- [ ] ()\n  - [[jobs#^linked]]\n\n## Snoozed\n- **1530** [[jobs#^next]]\n- **1530** [[jobs#^pending]]\n- **1530** [[jobs#^blocked]]\n- **1530** [[jobs#^ready]]\n";
    write_file(&vault.join("2026/20261008.md"), daily);
    let (output, first) = seed_json(&temp, &[]);
    assert_success(&output);
    assert_eq!(first["stamped"]["ready"], 8);
    assert_eq!(first["stamped"]["other"], 4);
    let seeded = fs::read_to_string(vault.join("jobs.md")).unwrap();
    for id in ["linked", "next", "pending", "blocked"] {
        let line = seeded
            .lines()
            .find(|line| line.ends_with(&format!("^{id}")))
            .unwrap();
        assert!(line.contains("[fresh:: 2026-10-08]"), "{line}");
    }
    assert_eq!(
        fs::read_to_string(vault.join("2026/20261008.md")).unwrap(),
        daily
    );
    let (output, again) = seed_json(&temp, &[]);
    assert_success(&output);
    assert_eq!(again["stamped"]["ready"], 0);
    assert_eq!(again["stamped"]["other"], 0);
    assert_eq!(again["skipped"]["already_stamped"], 12);
    assert_eq!(fs::read_to_string(vault.join("jobs.md")).unwrap(), seeded);
}

/// Birth and close minute companions (`docs/task-instants.md`): a valid
/// `created_at` rides beside `created` on its queue row, legacy rows keep
/// their bytes, and every invalid companion lints once per key on any
/// task, open or closed.
#[test]
fn list_reports_created_at_and_minute_companion_lints() {
    let temp = TempDir::new("bob-cli-freshness-minutes");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("minutes.md"),
        "\
- [ ] #task Timed birth [created_at:: 2026-09-30T19:15] [created::2026-09-30]\n\
- [ ] #task Legacy birth [created::2026-09-30]\n\
- [ ] #task Edited date [created_at:: 2026-09-29T08:00] [created::2026-09-30]\n\
- [ ] #task Reopened [closed_at:: 2026-10-07T19:42] [created::2026-09-30]\n\
- [x] #task Closed late [closed_at:: 2026-10-06T10:00] [completion:: 2026-10-07]\n\
- [ ] #task Doubled [created_at:: 2026-09-30T19:15] [created_at:: 2026-09-30T19:16] [created::2026-09-30]\n",
    );
    let (_, value) = list_json(&temp, &[]);
    let queue = value["queue"].as_array().expect("queue array");
    let row = |text: &str| {
        queue
            .iter()
            .find(|entry| entry["text"] == text)
            .unwrap_or_else(|| panic!("no {text} row:\n{value}"))
    };
    assert_eq!(row("Timed birth")["created"], "2026-09-30");
    assert_eq!(row("Timed birth")["created_at"], "2026-09-30T19:15");
    for untimed in ["Legacy birth", "Edited date", "Doubled"] {
        assert!(
            row(untimed).get("created_at").is_none(),
            "{untimed} carries no created_at key:\n{value}"
        );
    }

    let lints: Vec<(String, u64, String)> = value["warnings"]
        .as_array()
        .expect("warnings array")
        .iter()
        .filter(|warning| {
            warning["code"].as_str().is_some_and(|code| {
                code.starts_with("task_time")
                    || code == "closed_at_on_open_task"
            })
        })
        .map(|warning| {
            (
                warning["code"].as_str().unwrap().to_string(),
                warning["line"].as_u64().unwrap(),
                warning["message"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        lints,
        vec![
            (
                "task_time_mismatch".to_string(),
                3,
                "created_at does not match the line's one valid created date; ignored".to_string(),
            ),
            (
                "closed_at_on_open_task".to_string(),
                4,
                "closed_at on an open task; ignored".to_string(),
            ),
            (
                "task_time_mismatch".to_string(),
                5,
                "closed_at does not match the line's one valid completion or cancelled date; ignored".to_string(),
            ),
            (
                "task_time_duplicate".to_string(),
                6,
                "more than one created_at field; every one is ignored".to_string(),
            ),
        ],
        "{value}"
    );
}

#[test]
fn list_reports_recurring_rule_stale_and_stranded_lints() {
    let temp = TempDir::new("bob-cli-freshness-recurring-lints");
    let vault = vault_dir(&temp);
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("chores.md"),
        "- [ ] #task Odd chore [repeat:: every week on Funday] [scheduled:: 2026-10-01]\n\
- [ ] #task Pay salary [repeat:: every month] [fresh:: 2026-10-01] [keeps:: 2] [unblocked:: 2026-09-15] [scheduled:: 2026-10-01] [created:: 2026-09-01]\n\
- [ ] #task Review Jenika [repeat:: every week] [created:: 2026-10-08] [scheduled:: 2026-10-15]\n\
- [x] #task Review Jenika [repeat:: every week] [created:: 2026-10-01] [scheduled:: 2026-10-08] [completion:: 2026-10-08]\n\
\t- [ ] Standing req\n\
\t- **Template**\n\
\t\t- copy chip\n\
- [ ] #task Kept recipe [repeat:: every week] [created:: 2026-10-08] [scheduled:: 2026-10-15]\n\
\t- [ ] Still here\n\
- [x] #task Kept recipe [repeat:: every week] [created:: 2026-10-01] [scheduled:: 2026-10-08] [completion:: 2026-10-08]\n\
\t- [ ] Still here too\n\
- [ ] #task Other title [repeat:: every week] [created:: 2026-10-08] [scheduled:: 2026-10-15]\n\
- [x] #task Different [repeat:: every week] [created:: 2026-10-01] [scheduled:: 2026-10-08] [completion:: 2026-10-08]\n\
\t- [ ] Lost req\n",
    );
    let (_, value) = list_json(&temp, &[]);
    assert_eq!(value["ok"], true);
    let warnings = value["warnings"].as_array().expect("warnings");
    let by_code = |code: &str| {
        warnings
            .iter()
            .filter(|warning| warning["code"] == code)
            .cloned()
            .collect::<Vec<_>>()
    };

    let invalid = by_code("recurring_invalid_rule");
    assert_eq!(invalid.len(), 1, "{value}");
    assert_eq!(invalid[0]["path"], "chores.md");
    assert_eq!(invalid[0]["line"], 1);
    assert_eq!(
        invalid[0]["message"],
        "unsupported recurrence rule: 'every week on Funday'"
    );

    let stale = by_code("recurring_stale_fields");
    assert_eq!(stale.len(), 1, "{value}");
    assert_eq!(stale[0]["line"], 2);
    assert!(
        stale[0]["message"]
            .as_str()
            .unwrap()
            .contains("fresh, keeps, unblocked"),
        "{stale:?}"
    );

    let stranded = by_code("recurring_recipe_stranded");
    assert_eq!(stranded.len(), 1, "{value}");
    assert_eq!(stranded[0]["line"], 3);
    assert_eq!(
        stranded[0]["message"],
        "open line 3 is a clone of closed line 4; the recipe (reqs or named drawers) stayed on the closed occurrence"
    );

    let human = bob_command()
        .arg("freshness")
        .arg("list")
        .env("BOB_DIR", vault_dir(&temp))
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bob freshness list");
    assert_success(&human);
    let text = stdout(&human);
    assert!(
        text.contains("unsupported recurrence rule: 'every week on Funday'"),
        "{text}"
    );
    assert!(text.contains("fresh, keeps, unblocked"), "{text}");
    assert!(
        text.contains("the recipe (reqs or named drawers) stayed on the closed occurrence"),
        "{text}"
    );
}
