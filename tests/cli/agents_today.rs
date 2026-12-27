//! `bob agents today`: the day's pickups, and their links in today's note.

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Output};

const DAY: &str = "2026/20261214.md";
const HEADER: &str = "# Today\n\n## Pomodoros\n\n";
const CONFIG: &str = "timezone: America/New_York\ntick:\n  writer: mac\n";
const TODAY: &str = "2026-12-14 09:30";
const YESTERDAY: &str = "2026-12-13 23:59";

struct Vault {
    temp: TempDir,
    config: String,
    host: &'static str,
    now: &'static str,
}

impl Vault {
    fn new(tag: &str) -> Self {
        let temp = TempDir::new(&format!("bob-cli-agents-today-{tag}"));
        write_blocked_tasks_settings(&temp.path().join("vault"));
        Self {
            temp,
            config: CONFIG.to_owned(),
            host: "mac",
            now: "2026-12-14 19:05",
        }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.temp.path().join("vault").join(relative)
    }

    fn write(&self, relative: &str, text: &str) {
        write_file(&self.path(relative), text);
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path(relative)).expect("read note")
    }

    /// An agent note whose timeline starts with a pickup at `at`.
    fn agent(&self, stem: &str, task: &str, at: &str) {
        self.agent_with(stem, task, &format!("- *{at}* — claimed · picked up"));
    }

    fn agent_with(&self, stem: &str, task: &str, timeline: &str) {
        self.write(
            &format!("agents/2026/{stem}.md"),
            &format!(
                "---\nagent: {stem}\nrun: run-1\ntask: \"[[{task}]]\"\n\
                 state: running\nstate_since: \"2026-12-14T09:30:00-05:00\"\n\
                 launched_at: \"2026-12-14T09:30:00-05:00\"\nevidence: 0\n\
                 ---\n<!-- bob:agent:begin v1 -->\n> [!info] ● Running\n\n\
                 **Timeline**\n\n{timeline}\n<!-- bob:agent:end -->\n\n\
                 ## Notes\n"
            ),
        );
    }

    fn state_file(&self) -> PathBuf {
        self.temp.path().join("state/bob-cli/agents/today.json")
    }

    fn run_with(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let config = self.temp.path().join("bob.yml");
        write_file(&config, &self.config);
        let mut command = bob_command();
        command
            .args(["agents", "today"])
            .args(args)
            .env("BOB_DIR", self.path(""))
            .env("BOB_CONFIG_FILE", config)
            .env("BOB_DAY_FILE", self.path(DAY))
            .env("BOB_NOW", self.now)
            .env("BOB_VAULT_SYNC_LOCK_FILE", self.temp.path().join("lock"))
            .env("HOSTNAME", self.host)
            .env("NO_COLOR", "1")
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .envs(env.iter().copied());
        command.output().expect("run bob agents today")
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with(args, &[])
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(&[args, &["-f", "json"]].concat());
        assert_success(&output);
        serde_json::from_str(&stdout(&output)).expect("JSON")
    }

    /// Run a command that has to refuse, and return its error code.
    fn refusal(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let output = self.run_with(&[args, &["-f", "json"]].concat(), env);
        assert_eq!(output.status.code(), Some(2), "{}", stdout(&output));
        let value: Value =
            serde_json::from_str(&stdout(&output)).expect("JSON");
        assert_eq!(value["ok"], false);
        value["error"]["code"].as_str().expect("code").to_owned()
    }
}

fn outcomes(report: &Value) -> Vec<(&str, &str)> {
    let tasks = report["tasks"].as_array().expect("tasks");
    tasks
        .iter()
        .map(|task| {
            (
                task["task"].as_str().expect("task"),
                task["outcome"].as_str().expect("outcome"),
            )
        })
        .collect()
}

/// Two tasks an agent took today: one typed, one that today has already.
fn two_pickups(tag: &str) -> Vault {
    let vault = Vault::new(tag);
    vault.write(
        "garden.md",
        "- [/] #task Water the beds [type:: CHORE] [[agents/2026/k1|🤖 k1]] ^beds\n\
         - [/] #task Mow the lawn [[agents/2026/k2|🤖 k2]] ^lawn\n",
    );
    vault.write(
        DAY,
        &format!("{HEADER}- [ ] () — FIX\n\t- [[garden#^lawn]]\n"),
    );
    vault.agent("k1", "garden#^beds", TODAY);
    vault.agent("k2", "garden#^lawn", "2026-12-14 10:15");
    vault
}

#[test]
fn the_list_shows_the_plan_and_writes_nothing() {
    let vault = two_pickups("list");
    let before = vault.read(DAY);
    let report = vault.json(&[]);
    assert_eq!(report["ok"], true);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["date"], "2026-12-14");
    assert_eq!(report["now"], "2026-12-14T19:05:00-05:00");
    assert_eq!(report["daily_file"], DAY);
    assert_eq!(report["status"], "planned");
    assert_eq!(report["reason"], Value::Null);
    assert_eq!(report["warnings"], json!([]));
    assert_eq!(
        report["tasks"][0],
        json!({
            "task": "garden:beds",
            "route": "garden.md",
            "block_id": "beds",
            "title": "Water the beds",
            "outcome": "linked",
            "reason": null,
            "pomodoro": "CHORE",
            "created": true,
            "snoozed_until": null,
            "text": "🍅 links under CHORE",
            "agents": [{"stem": "k1", "picked_up_at": "09:30"}],
        })
    );
    assert_eq!(report["tasks"][1]["text"], "🍅 already under FIX");
    assert_eq!(report["plan"]["before"], 1);
    assert_eq!(report["plan"]["count"], 2);
    assert_eq!(vault.read(DAY), before);
    assert!(!vault.state_file().exists());

    let text = stdout(&vault.run(&[]));
    assert!(
        text.contains("09:30  Water the beds  🍅 links under CHORE"),
        "{text}"
    );
    assert!(
        text.contains("10:15  Mow the lawn    🍅 already under FIX"),
        "{text}"
    );
    assert!(text.contains("plan 1 → 2 of"), "{text}");
    assert!(text.contains("bob agents today -w"), "{text}");
}

#[test]
fn write_changes_only_todays_note_and_a_second_run_nothing() {
    let vault = two_pickups("write");
    let garden = vault.read("garden.md");
    let report = vault.json(&["-w"]);
    assert_eq!(report["status"], "linked");
    assert_eq!(report["tasks"][0]["text"], "🍅 linked under CHORE");
    let day = vault.read(DAY);
    assert!(
        day.contains("- [ ] () — CHORE\n\t- [[garden#^beds]]\n"),
        "{day}"
    );
    assert_eq!(vault.read("garden.md"), garden, "no stamp and no status");

    // The receipt has what was there as well as what Bob added.
    let receipt = fs::read_to_string(vault.state_file()).expect("receipt");
    for block_id in ["beds", "lawn"] {
        assert!(receipt.contains(block_id), "{receipt}");
    }

    let again = vault.json(&["-w"]);
    assert_eq!(again["status"], "nothing_to_link");
    assert_eq!(again["tasks"][0]["text"], "🍅 already under CHORE");
    assert_eq!(vault.read(DAY), day);
    assert_eq!(stdout(&vault.run(&["-w", "-q"])), "");
}

#[test]
fn a_removed_link_stays_removed_until_tomorrow() {
    let mut vault = two_pickups("removed");
    vault.json(&["-w"]);
    let without = format!("{HEADER}- [ ] () — FIX\n");
    vault.write(DAY, &without);
    let report = vault.json(&["-w"]);
    assert_eq!(
        outcomes(&report),
        [("garden:beds", "settled"), ("garden:lawn", "settled")]
    );
    assert_eq!(report["tasks"][0]["text"], Value::Null);
    assert_eq!(vault.read(DAY), without);

    // A new day starts with an empty receipt.
    vault.now = "2026-12-15 08:00";
    vault.agent("k3", "garden#^beds", "2026-12-15 07:59");
    let tomorrow = "2026/20261215.md";
    vault.write(tomorrow, &without);
    let day_file = vault.path(tomorrow);
    let output = vault.run_with(
        &["-w", "-f", "json"],
        &[("BOB_DAY_FILE", day_file.to_str().expect("path"))],
    );
    assert_success(&output);
    assert!(vault.read(tomorrow).contains("[[garden#^beds]]"));
}

#[test]
fn a_link_removed_before_the_pickup_stays_removed() {
    let vault = Vault::new("removed-early");
    vault.write("garden.md", "- [*] #task Water the beds #agent ^beds\n");
    let without = format!("{HEADER}- [ ] () — FIX\n");
    vault.write(DAY, &without);
    // Handing the task over links it, though no agent has it yet.
    let report = vault.json(&["-w", "-t", "garden:beds"]);
    assert_eq!(outcomes(&report), [("garden:beds", "linked")]);
    assert_eq!(report["tasks"][0]["agents"], json!([]));
    vault.write(DAY, &without);

    vault.agent("k1", "garden#^beds", TODAY);
    let report = vault.json(&["-w"]);
    assert_eq!(outcomes(&report), [("garden:beds", "settled")]);
    assert_eq!(vault.read(DAY), without);
}

#[test]
fn a_held_task_keeps_its_hold() {
    let vault = Vault::new("held");
    let garden = "- [?] #task Water the beds #agent ^beds\n\
         - [*] #task Mow the lawn #agent [scheduled:: 2026-12-20] ^lawn\n\
         - [*] #task Plant the bulbs #agent [dependsOn:: dig] ^bulbs\n\
         - [*] #task Rake the leaves #agent #prj_is_blocked ^leaves\n\
         - [*] #task Feed the birds #agent [dependsOn:: seed] ^birds\n";
    vault.write("garden.md", garden);
    vault.write(
        "shed.md",
        "- [ ] #task Dig the holes [id:: dig] ^dig\n\
         - [x] #task Buy seed [id:: seed] ^seed\n",
    );
    let day = format!("{HEADER}- [ ] () — FIX\n");
    vault.write(DAY, &day);
    for (stem, block) in [
        ("k1", "beds"),
        ("k2", "lawn"),
        ("k3", "bulbs"),
        ("k4", "leaves"),
        ("k5", "birds"),
    ] {
        vault.agent(stem, &format!("garden#^{block}"), TODAY);
    }
    let report = vault.json(&["-w"]);
    assert_eq!(
        outcomes(&report),
        [
            ("garden:beds", "blocked"),
            ("garden:lawn", "blocked"),
            ("garden:bulbs", "blocked"),
            ("garden:leaves", "blocked"),
            ("garden:birds", "linked"),
        ]
    );
    assert_eq!(
        report["tasks"][0]["text"],
        "🍅 links in when the agent starts"
    );
    assert_eq!(vault.read("garden.md"), garden);
    assert_eq!(vault.read(DAY), format!("{day}\t- [[garden#^birds]]\n"));
}

#[test]
fn a_running_session_is_left_alone() {
    let vault = Vault::new("running");
    vault.write(
        "garden.md",
        "- [/] #task Water the beds [type:: CHORE] ^beds\n",
    );
    let session = "- [ ] (**1900-1930** [t:: 30m]) — CHORE\n\
                   \t- [[garden#^other]]\n";
    vault.write(DAY, &format!("{HEADER}{session}"));
    vault.agent("k1", "garden#^beds", TODAY);
    let report = vault.json(&["-w"]);
    assert_eq!(report["tasks"][0]["created"], true);
    assert_eq!(
        vault.read(DAY),
        format!("{HEADER}{session}- [ ] () — CHORE\n\t- [[garden#^beds]]\n")
    );
}

#[test]
fn a_note_that_is_not_ready_waits_and_a_later_run_links() {
    let vault = Vault::new("not-ready");
    vault.write("garden.md", "- [/] #task Water the beds ^beds\n");
    vault.agent("k1", "garden#^beds", TODAY);
    let report = vault.json(&["-w"]);
    assert_eq!(report["status"], "deferred");
    assert_eq!(report["reason"], "note_missing");
    assert_eq!(
        report["tasks"][0]["text"],
        "🍅 links in once today's note is ready"
    );
    assert!(!vault.path(DAY).exists());
    assert!(!vault.state_file().exists());

    let template = "# <% tp.file.title %>\n\n## Pomodoros\n\n- [ ] () — FIX\n";
    vault.write(DAY, template);
    assert_eq!(vault.json(&["-w"])["reason"], "note_unrendered");
    assert_eq!(vault.read(DAY), template);

    vault.write(DAY, &format!("{HEADER}- [ ] () — FIX\n"));
    assert_eq!(vault.json(&["-w"])["status"], "linked");
    assert!(vault.read(DAY).contains("[[garden#^beds]]"));
}

#[test]
fn only_a_pickup_dated_today_counts_and_a_task_shows_once() {
    let vault = Vault::new("pickups");
    vault.write(
        "garden.md",
        "- [/] #task Water the beds ^beds\n\
         - [/] #task Mow the lawn ^lawn\n\
         - [x] #task Rake the leaves ^leaves\n",
    );
    vault.write(DAY, &format!("{HEADER}- [ ] () — FIX\n"));
    // It ran again today, which stamps `launched_at`, but was not picked up.
    vault.agent_with(
        "k1",
        "garden#^lawn",
        &format!(
            "- *{YESTERDAY}* — running · picked up on athena\n\
             - *2026-12-14 08:00* — running · started again"
        ),
    );
    vault.agent("k2", "garden#^beds", "2026-12-14 11:00");
    vault.agent_with(
        "k3",
        "garden#^beds",
        "- *2026-12-14 10:00* — running · picked up on athena (after k1)",
    );
    vault.agent("k4", "garden#^leaves", "2026-12-14 12:00");
    vault.agent("k5", "attic#^boxes", "2026-12-14 13:00");
    vault.write(
        "agents/2026/k6.md",
        "---\nagent: k6\n---\n- *2026-12-14 14:00* — claimed · picked up\n",
    );
    let report = vault.json(&["-w"]);
    assert_eq!(
        outcomes(&report),
        [
            ("garden:beds", "linked"),
            ("garden:leaves", "closed"),
            ("attic:boxes", "missing"),
        ]
    );
    assert_eq!(
        report["tasks"][0]["agents"],
        json!([
            {"stem": "k3", "picked_up_at": "10:00"},
            {"stem": "k2", "picked_up_at": "11:00"},
        ])
    );
    let warnings = report["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].as_str().expect("text").contains("k6.md"));
}

#[test]
fn over_the_limit_warns_and_still_links() {
    let mut vault = two_pickups("limit");
    vault.config.push_str("plan:\n  max_links: 1\n");
    let report = vault.json(&["-w"]);
    assert_eq!(report["status"], "linked");
    assert_eq!(report["plan"]["over"], true);
    assert_eq!(
        report["warnings"],
        json!(["today's plan has 2 links, over the limit of 1"])
    );
    assert_eq!(vault.json(&["-w"])["warnings"], json!([]));
}

#[test]
fn a_named_task_has_to_be_an_agents() {
    let vault = two_pickups("named");
    vault.write(
        "house.md",
        "- [ ] #task Fix the tap ^tap\n\
         - [/] #task Hang the door [[agents/2026/k9|🤖 k9]] ^door\n",
    );
    let report = vault.json(&["-t", "[[house#^door]]"]);
    assert_eq!(outcomes(&report), [("house:door", "linked")]);
    let report = vault.json(&["-t", "garden:beds"]);
    assert_eq!(report["tasks"][0]["agents"][0]["stem"], "k1");
    for (task, code) in [
        ("house:tap", "not_agent_task"),
        ("house:roof", "task_not_found"),
        ("attic:boxes", "task_not_found"),
    ] {
        assert_eq!(vault.refusal(&["-t", task], &[]), code);
    }
}

#[test]
fn agents_and_servers_may_look_but_not_write() {
    let mut vault = two_pickups("refused");
    let before = vault.read(DAY);
    vault.config.push_str("agent:\n  name_env: [SOME_AGENT]\n");
    let agent = [("SOME_AGENT", "k1")];
    assert_eq!(vault.refusal(&["-w"], &agent), "agent_refused");
    assert_eq!(
        vault.refusal(&["-w", "-t", "garden:beds"], &agent),
        "agent_refused"
    );
    assert_success(&vault.run_with(&[], &agent));

    vault.config =
        "timezone: America/New_York\nnotes:\n  servers: [Athena]\n".to_owned();
    vault.host = "athena";
    assert_eq!(vault.refusal(&["-w"], &[]), "server_host");
    assert_eq!(
        vault.refusal(&["-w", "-t", "garden:beds"], &[]),
        "server_host"
    );
    assert_eq!(vault.json(&[])["tasks"][0]["outcome"], "linked");
    assert_eq!(vault.read(DAY), before);
    assert!(!vault.state_file().exists());
}

#[test]
fn a_sweep_follows_the_writer_pin_and_a_named_task_does_not() {
    let mut vault = two_pickups("pin");
    let before = vault.read(DAY);
    vault.host = "laptop";
    let report = vault.json(&["-w"]);
    assert_eq!(report["status"], "skipped");
    assert_eq!(report["reason"], "writer_host");
    vault.config = "tick:\n  writer: laptop\n".to_owned();
    let report = vault.json(&["-w"]);
    assert_eq!(report["reason"], "zone_unconfigured");
    assert_eq!(vault.read(DAY), before);

    vault.config = CONFIG.to_owned();
    vault.write(
        "garden.md",
        "- [/] #task Water the beds #agent [type:: CHORE] ^beds\n",
    );
    let report = vault.json(&["-w", "-t", "garden:beds"]);
    assert_eq!(report["status"], "linked");
}

#[test]
fn a_damaged_receipt_counts_as_empty() {
    let vault = two_pickups("damaged");
    write_file(&vault.state_file(), "{\"schema_version\": 1, \"date\"");
    assert_eq!(vault.json(&["-w"])["status"], "linked");
    let receipt = fs::read_to_string(vault.state_file()).expect("receipt");
    let receipt: Value = serde_json::from_str(&receipt).expect("repaired");
    assert_eq!(receipt["date"], "2026-12-14");
}

#[test]
fn a_day_without_pickups_says_so() {
    let vault = Vault::new("none");
    vault.write(DAY, HEADER);
    vault.write("garden.md", "- [ ] #task Water the beds #agent ^beds\n");
    vault.agent("k1", "garden#^beds", YESTERDAY);
    assert_eq!(
        stdout(&vault.run(&[])),
        "No agent has picked up a task today.\n"
    );
    let report = vault.json(&["-w"]);
    assert_eq!(report["status"], "nothing_to_link");
    assert_eq!(report["tasks"], json!([]));
}
