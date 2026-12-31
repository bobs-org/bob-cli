//! Tagging a task `#agent` in a capture links it into today's note.
//!
//! The rule is `docs/agents.md` § Today links, and its shared vectors cover
//! every outcome. These tests cover what capture adds: which tasks it links,
//! what it leaves alone, and that a preview shows what the capture writes.

use crate::support::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

const NOW: &str = "2026-12-22 10:00:00";
pub(super) const DAY: &str = "2026/20261222.md";
/// `work` is a FIX note, so its tasks go under the second Pomodoro.
pub(super) const OPEN_DAY: &str =
    "## Pomodoros\n- [ ] () — WORK\n- [ ] () — FIX\n";
pub(super) const LINKED_DAY: &str = concat!(
    "## Pomodoros\n",
    "- [ ] () — WORK\n",
    "- [ ] () — FIX\n",
    "\t- [[work#^ship]]\n",
);
const FIX_NOTE: &str =
    "---\ntype: \"[[area]]\"\ntask_type: FIX\n---\n## Tasks\n";

pub(super) struct Vault {
    temp: TempDir,
    config: String,
}

impl Vault {
    /// A vault with `tasks` in `work.md` and two open Pomodoros today.
    pub(super) fn new(name: &str, tasks: &str) -> Self {
        let vault = Self {
            temp: TempDir::new(&format!("bob-cli-agent-links-{name}")),
            config: concat!(
                "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
                "gaps:\n  track_empty: false\n",
                "themes:\n  FIX: blue\n  WORK: red\n",
            )
            .to_owned(),
        };
        write_blocked_tasks_settings(&vault.temp.path().join("vault"));
        vault.put("work.md", &format!("{FIX_NOTE}{tasks}"));
        vault.put(DAY, OPEN_DAY);
        vault
    }

    pub(super) fn path(&self, note: &str) -> PathBuf {
        self.temp.path().join("vault").join(note)
    }

    pub(super) fn put(&self, note: &str, text: &str) {
        write_file(&self.path(note), text);
    }

    pub(super) fn read(&self, note: &str) -> String {
        fs::read_to_string(self.path(note)).expect("read note")
    }

    /// The line of `note` that ends with `^id`.
    pub(super) fn task(&self, note: &str, id: &str) -> String {
        self.read(note)
            .lines()
            .find(|line| line.ends_with(&format!("^{id}")))
            .unwrap_or_else(|| panic!("no ^{id} in {note}"))
            .to_owned()
    }

    fn receipt(&self) -> PathBuf {
        self.temp.path().join("state/bob-cli/agents/today.json")
    }

    /// `bob NAME` on this vault, at the time of these tests.
    pub(super) fn bob(&self, name: &str) -> Command {
        let config = self.temp.path().join("bob.yml");
        write_file(&config, &self.config);
        let mut command = bob_command();
        command
            .args([name, "-b"])
            .arg(self.path(""))
            .env("BOB_CONFIG_FILE", config)
            .env("BOB_DAY_FILE", self.path(DAY))
            .env("BOB_NOW", NOW)
            .env("HOSTNAME", "apollo")
            .env("NO_COLOR", "1")
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env_remove("BOB_TEST_AGENT_NAME");
        command
    }

    pub(super) fn run_as(
        &self,
        agent: Option<&str>,
        flags: &[&str],
        draft: &str,
    ) -> Output {
        let mut command = self.bob("capture");
        command.args(flags).args(["--", draft]);
        if let Some(agent) = agent {
            command.env("BOB_TEST_AGENT_NAME", agent);
        }
        command.output().expect("run bob capture")
    }

    pub(super) fn json(&self, flags: &[&str], draft: &str) -> Value {
        let output =
            self.run_as(None, &[&["-f", "json"], flags].concat(), draft);
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
    }

    /// Preview `draft`, which writes nothing, then capture it. Both have to
    /// report the same links. Returns the capture's JSON.
    pub(super) fn capture_with(&self, flags: &[&str], draft: &str) -> Value {
        let before = tree_files(self.temp.path());
        let preview = self.json(&[&["--dry-run"], flags].concat(), draft);
        let ignored = |files: Vec<(PathBuf, Vec<u8>)>| -> Vec<_> {
            files
                .into_iter()
                .filter(|(path, _)| !path.ends_with("bob.yml"))
                .collect()
        };
        assert_eq!(
            ignored(tree_files(self.temp.path())),
            ignored(before),
            "{draft}: a dry run wrote"
        );
        let real = self.json(flags, draft);
        let written = preview["agent_handoff"]
            .to_string()
            .replace("🍅 links under", "🍅 linked under");
        assert_eq!(real["agent_handoff"].to_string(), written, "{draft}");
        for key in ["task_line", "preview_rows", "task_blocks", "plan_budget"] {
            assert_eq!(preview[key], real[key], "{draft}: {key}");
        }
        real
    }

    pub(super) fn capture(&self, draft: &str) -> Value {
        self.capture_with(&[], draft)
    }

    pub(super) fn human(&self, flags: &[&str], draft: &str) -> String {
        let output = self.run_as(None, flags, draft);
        assert_success(&output);
        stdout(&output)
    }
}

/// `(task, outcome, pomodoro)` of every day link.
pub(super) fn links(json: &Value) -> Vec<(&str, &str, Option<&str>)> {
    json["agent_handoff"]["day_links"]
        .as_array()
        .expect("day links")
        .iter()
        .map(|link| {
            (
                link["task"].as_str().expect("task"),
                link["outcome"].as_str().expect("outcome"),
                link["pomodoro"].as_str(),
            )
        })
        .collect()
}

#[test]
fn a_task_you_tag_is_linked_raised_and_confirmed() {
    let vault = Vault::new("existing", "- [ ] #task Ship it ^ship\n");
    let json = vault.capture("@work+ship %o:agent");
    assert_eq!(
        json["agent_handoff"],
        json!({
            "supported": true,
            "needs": [],
            "day_links": [{
                "task": "work:ship",
                "outcome": "linked",
                "pomodoro": "FIX",
                "created": false,
                "text": "🍅 linked under FIX",
            }],
        })
    );
    assert_eq!(vault.read(DAY), LINKED_DAY);
    let task = "- [*] #task Ship it [fresh:: 2026-12-22] #agent ^ship";
    assert_eq!(vault.task("work.md", "ship"), task);
    assert_eq!(json["task_line"], task);
    assert_eq!(json["plan_budget"]["links"]["before"], 0);
    assert_eq!(json["plan_budget"]["links"]["count"], 1);

    // The same bytes as a tag and a link that you type.
    let typed = Vault::new("typed", "- [ ] #task Ship it #agent ^ship\n");
    typed.capture("@work:ship#FIX");
    assert_eq!(typed.task("work.md", "ship"), task);
}

#[test]
fn a_new_task_with_an_id_is_linked_like_one_that_exists() {
    let vault = Vault::new("new", "");
    let json = vault.capture("@work^ship Ship it %o:agent");
    assert_eq!(links(&json), [("work:ship", "linked", Some("FIX"))]);
    assert_eq!(vault.read(DAY), LINKED_DAY);
    let task = vault.task("work.md", "ship");
    assert!(task.starts_with("- [*] #task Ship it "), "{task}");
    assert!(task.contains(" #agent "), "{task}");
    assert!(task.contains("[fresh:: 2026-12-22]"), "{task}");
    assert_eq!(json["task_line"], task.as_str());

    // Without an ID there is nothing to link to yet, so it stays Ready.
    let json = vault.json(&["--dry-run"], "@work Pack it %o:agent");
    assert_eq!(json["agent_handoff"]["day_links"], json!([]));
    assert!(json["task_line"].as_str().unwrap().starts_with("- [ ] "));
}

#[test]
fn a_recipe_and_notes_beside_the_tag_do_not_change_the_link() {
    for draft in [
        "@work+ship %o:agent %sase: #plan",
        "@work+ship %o:agent\n- See the epic.",
        "@work+ship %o:agent %sase: #plan\n- See the epic.",
        "@work+ship %o:agent %o:off",
    ] {
        let vault = Vault::new("beside", "- [ ] #task Ship it ^ship\n");
        let json = vault.capture(draft);
        assert_eq!(
            links(&json),
            [("work:ship", "linked", Some("FIX"))],
            "{draft}"
        );
        assert_eq!(vault.read(DAY), LINKED_DAY, "{draft}");
        let task = vault.task("work.md", "ship");
        assert!(task.starts_with("- [*] "), "{draft}: {task}");
        if json["kind"] == "sub_bullet" {
            assert_eq!(json["parent_status_symbol"], "*", "{draft}");
        }
    }
}

#[test]
fn every_task_that_one_capture_tags_is_linked() {
    let vault =
        Vault::new("several", "- [ ] #task One ^one\n- [ ] #task Two ^two\n");
    let json = vault.capture("@work+one @work+two %o:agent");
    assert_eq!(
        links(&json),
        [
            ("work:one", "linked", Some("FIX")),
            ("work:two", "linked", Some("FIX")),
        ]
    );
    assert_eq!(
        vault.read(DAY),
        format!("{OPEN_DAY}\t- [[work#^one]]\n\t- [[work#^two]]\n")
    );
}

#[test]
fn the_draft_own_destination_stays() {
    for (draft, day, pomodoro) in [
        (
            "Ship it @work:ship %o:agent",
            "## Pomodoros\n- [ ] () — WORK\n- [ ] () — FIX\n  - [[work#^ship]]\n",
            "FIX",
        ),
        // By the rule, FIX would have it.
        (
            "Ship it @work:ship#WORK %o:agent",
            concat!(
                "## Pomodoros\n",
                "- [ ] () — WORK + FIX\n",
                "  - [[work#^ship]]\n",
                "- [ ] () — FIX\n",
            ),
            "WORK + FIX",
        ),
    ] {
        let vault = Vault::new("own", "");
        let json = vault.capture(draft);
        assert_eq!(
            links(&json),
            [("work:ship", "present", Some(pomodoro))],
            "{draft}"
        );
        assert_eq!(vault.read(DAY), day, "{draft}");
        // The capture's own link line says it already.
        let vault = Vault::new("own-human", "");
        let human = vault.human(&["--dry-run"], draft);
        assert!(!human.contains("already under"), "{human}");
    }
}

#[test]
fn a_blocked_task_keeps_its_date_and_prerequisites() {
    let tasks = concat!(
        "- [ ] #task Draft it [id:: work__draft] ^draft\n",
        "- [?] #task Ship it [dependsOn:: work__draft] ^ship\n",
        "- [?] #task Pack it [scheduled::2026-12-30] ^pack\n",
        "- [ ] #task Send it [dependsOn:: work__draft] ^send\n",
    );
    for (id, line) in [
        (
            "ship",
            "- [?] #task Ship it #agent [dependsOn:: work__draft] ^ship",
        ),
        (
            "pack",
            "- [?] #task Pack it #agent [scheduled::2026-12-30] ^pack",
        ),
        (
            "send",
            "- [ ] #task Send it #agent [dependsOn:: work__draft] ^send",
        ),
    ] {
        let vault = Vault::new("blocked", tasks);
        let json = vault.capture(&format!("@work+{id} %o:agent"));
        let locator = format!("work:{id}");
        assert_eq!(links(&json), [(locator.as_str(), "blocked", None)]);
        assert_eq!(vault.task("work.md", id), line);
        assert_eq!(vault.read(DAY), OPEN_DAY);
        assert!(!vault.receipt().exists());
    }

    // A new task that waits for a date or for a task of the same draft.
    let vault = Vault::new("blocked-new", "- [ ] #task Draft it ^draft\n");
    let json = vault.capture(
        "@work^ship Ship it %o:agent %s3\n\n\
         @work^send Send it %o:agent &work:draft",
    );
    assert_eq!(
        links(&json),
        [
            ("work:ship", "blocked", None),
            ("work:send", "blocked", None)
        ]
    );
    assert_eq!(vault.read(DAY), OPEN_DAY);
}

#[test]
fn a_task_whose_agent_waits_for_another_task_is_linked_now() {
    let link = "\t- 🪢 **LINKS:** starts after [[work#^draft]]\n";
    let tasks = format!(
        "- [ ] #task Draft it ^draft\n- [ ] #task Ship it ^ship\n{link}"
    );
    let mut vault = Vault::new("waits", &tasks);
    vault.config.push_str(concat!(
        "relations:\n",
        "  successor_labels: [starts after]\n",
        "  agent_wait_labels: [starts after]\n",
    ));
    // The label holds the agent, never the task, so the task is not Blocked.
    let json = vault.capture("@work+ship %o:agent");
    assert_eq!(links(&json), [("work:ship", "linked", Some("FIX"))]);
    assert_eq!(vault.read(DAY), LINKED_DAY);
    assert_eq!(
        vault.task("work.md", "ship"),
        "- [*] #task Ship it [fresh:: 2026-12-22] #agent ^ship"
    );
    assert!(vault.read("work.md").contains(link));

    // The link in today's note does not let its agent start.
    let output = bob_command()
        .args(["agents", "requests", "-f", "json", "-t", "work:ship", "-b"])
        .arg(vault.path(""))
        .env("BOB_CONFIG_FILE", vault.temp.path().join("bob.yml"))
        .env("BOB_NOW", NOW)
        .output()
        .expect("run bob agents requests");
    assert_success(&output);
    let report: Value =
        serde_json::from_str(stdout(&output).trim()).expect("requests JSON");
    let waits = &report["request"]["waits_for"];
    assert_eq!(waits[0]["locator"], "work.md#^draft", "{report}");
    assert_eq!(waits[0]["state"], "not_started", "{report}");
}

#[test]
fn a_task_that_today_has_already_gets_no_second_link() {
    let tasks = "- [*] #task Ship it [fresh:: 2026-12-20] ^ship\n";
    let snoozed =
        format!("{OPEN_DAY}\n## Snoozed\n\n- **1530** [[work#^ship]]\n");
    let closed = concat!(
        "## Pomodoros\n",
        "- [x] (**0900-0930** [t:: 30m]) — WORK\n",
        "\t- [[work#^ship]]\n",
        "- [ ] () — FIX\n",
    );
    for (day, pomodoro, text) in [
        (snoozed.as_str(), Value::Null, "⏰ later today · 15:30"),
        (closed, json!("WORK"), "🍅 already under WORK"),
    ] {
        let vault = Vault::new("present", tasks);
        vault.put(DAY, day);
        let json = vault.capture("@work+ship %o:agent");
        let link = &json["agent_handoff"]["day_links"][0];
        assert_eq!(link["outcome"], "present", "{link}");
        assert_eq!(link["pomodoro"], pomodoro);
        assert_eq!(link["text"], text);
        assert_eq!(vault.read(DAY), day);
        assert_eq!(
            vault.task("work.md", "ship"),
            "- [*] #task Ship it [fresh:: 2026-12-20] #agent ^ship"
        );
        let receipt = fs::read_to_string(vault.receipt()).expect("receipt");
        assert!(receipt.contains(r#""block_id": "ship""#), "{receipt}");
    }
}

#[test]
fn a_snooze_in_the_same_draft_is_where_the_task_waits() {
    let vault = Vault::new("snooze", "");
    let json = vault.capture("Ship it @work:ship %z1530 %o:agent");
    let link = &json["agent_handoff"]["day_links"][0];
    assert_eq!(link["outcome"], "present", "{json}");
    assert_eq!(link["text"], "⏰ later today · 15:30");
    let day = vault.read(DAY);
    assert_eq!(day.matches("[[work#^ship]]").count(), 1, "{day}");
}

#[test]
fn nothing_else_you_edit_touches_today() {
    let tasks = concat!(
        "- [ ] #task Ship it ^ship\n",
        "- [ ] #task Run it #agent ^run\n",
    );
    for draft in [
        "@work+ship %o:off",
        "@work+ship %o:hide",
        "@work+ship %sase: #plan",
        // Tagged before: a recipe, a note, or the same tag is no new tag.
        "@work+run %sase: #plan",
        "@work+run %o:agent %sase: #plan",
        "@work+run %o:agent\n- See the epic.",
        "@work+run %o:off",
        "@work^pack Pack it %o:hide",
        "Say `#agent` to the team @work^pack",
    ] {
        let vault = Vault::new("quiet", tasks);
        let json = vault.capture(draft);
        assert_eq!(
            json["agent_handoff"],
            json!({"supported": true, "needs": [], "day_links": []}),
            "{draft}"
        );
        assert_eq!(vault.read(DAY), OPEN_DAY, "{draft}");
        assert!(!vault.read("work.md").contains("- [*]"), "{draft}");
        assert!(!vault.receipt().exists(), "{draft}");
    }
}

#[test]
fn an_agent_is_refused_before_anything_is_planned() {
    let vault = Vault::new("agent", "- [ ] #task Ship it ^ship\n");
    let before = vault.read("work.md");
    for flags in [&["-f", "json"][..], &["-f", "json", "--dry-run"]] {
        let output = vault.run_as(Some("k1"), flags, "@work+ship %o:agent");
        assert!(!output.status.success(), "{}", stdout(&output));
        let error: Value =
            serde_json::from_str(stdout(&output).trim()).expect("error JSON");
        assert_eq!(error["code"], "agent_request_refused", "{error}");
        assert!(error.get("agent_handoff").is_none(), "{error}");
    }
    assert_eq!(vault.read("work.md"), before);
    assert_eq!(vault.read(DAY), OPEN_DAY);
    assert!(!vault.receipt().exists());
}

#[test]
fn a_link_you_remove_stays_removed() {
    let vault = Vault::new("removed", "- [ ] #task Ship it ^ship\n");
    vault.capture("@work+ship %o:agent");
    let receipt = fs::read_to_string(vault.receipt()).expect("receipt");
    assert!(receipt.contains(r#""recorded_by": "capture""#), "{receipt}");

    vault.put(DAY, OPEN_DAY);
    vault.put("work.md", &vault.read("work.md").replace(" #agent", ""));
    let json = vault.capture("@work+ship %o:agent");
    let link = &json["agent_handoff"]["day_links"][0];
    assert_eq!(link["outcome"], "settled", "{json}");
    assert_eq!(link["text"], Value::Null);
    assert_eq!(vault.read(DAY), OPEN_DAY);
    assert_eq!(
        fs::read_to_string(vault.receipt()).expect("receipt"),
        receipt
    );
}

#[test]
fn the_tag_lands_when_today_has_no_room_for_the_link() {
    let task = "- [ ] #task Ship it #agent ^ship";
    let check = |vault: &Vault| {
        let json = vault.capture("@work+ship %o:agent");
        let link = &json["agent_handoff"]["day_links"][0];
        assert_eq!(link["outcome"], "deferred", "{json}");
        assert_eq!(link["text"], "🍅 links in once today's note is ready");
        assert_eq!(vault.task("work.md", "ship"), task);
        assert!(!vault.receipt().exists());
        json
    };
    let vault = Vault::new("deferred", "- [ ] #task Ship it ^ship\n");
    fs::remove_file(vault.path(DAY)).expect("remove day note");
    check(&vault);
    assert!(!vault.path(DAY).exists());

    // Two running sessions leave no place for a new Pomodoro.
    let vault = Vault::new("running-two", "- [ ] #task Ship it ^ship\n");
    let day = concat!(
        "## Pomodoros\n",
        "- [ ] (**0950-1020** [t:: 30m]) — WORK\n",
        "- [ ] (**0955-1025** [t:: 30m]) — WORK\n",
    );
    vault.put(DAY, day);
    let warnings = check(&vault)["warnings"].to_string();
    assert!(warnings.contains("more than one running"), "{warnings}");
    assert_eq!(vault.read(DAY), day);
}

#[test]
fn a_running_session_never_gets_the_link() {
    let vault = Vault::new("running", "- [ ] #task Ship it ^ship\n");
    vault.put(DAY, "## Pomodoros\n- [ ] (**0950-1020** [t:: 30m]) — FIX\n");
    let json = vault.capture("@work+ship %o:agent");
    let link = &json["agent_handoff"]["day_links"][0];
    assert_eq!(link["outcome"], "linked", "{json}");
    assert_eq!(link["created"], true, "{json}");
    assert_eq!(
        vault.read(DAY),
        concat!(
            "## Pomodoros\n",
            "- [ ] (**0950-1020** [t:: 30m]) — FIX\n",
            "- [ ] () — FIX\n",
            "\t- [[work#^ship]]\n",
        )
    );
}

#[test]
fn the_link_is_reported_under_the_name_its_pomodoro_ends_up_with() {
    // Only the new FIX link is under it, so the name sheds WORK.
    let vault = Vault::new("renamed", "- [ ] #task Ship it ^ship\n");
    vault.put(DAY, "## Pomodoros\n- [ ] () — WORK + FIX\n");
    let json = vault.capture("@work+ship %o:agent");
    assert_eq!(
        vault.read(DAY),
        "## Pomodoros\n- [ ] () — FIX\n\t- [[work#^ship]]\n"
    );
    assert_eq!(
        links(&json),
        [("work:ship", "linked", Some("FIX"))],
        "{json}"
    );
}

#[test]
fn a_task_that_moves_out_of_the_inbox_is_linked_where_it_lands() {
    let inbox =
        "---\ntype: \"[[area]]\"\nparent: \"[[inbox]]\"\n---\n## Tasks\n";
    let vault = |name: &str, task: &str| {
        let vault = Vault::new(
            name,
            "- [ ] #task Draft it [id:: work__draft] ^draft\n",
        );
        vault.put("inbox.md", "# Inbox\n");
        vault.put("mac_inbox.md", &format!("{inbox}{task}"));
        vault
    };
    // Closing its prerequisite is what offers the move.
    let waits = "- [?] #task Ship it [dependsOn:: work__draft] ^ship\n";
    let first = vault("moved", waits);
    let json = first.capture_with(
        &["-i", "1=work"],
        "!work:draft\n\n@mac_inbox+ship %o:agent",
    );
    assert_eq!(links(&json), [("work:ship", "linked", Some("FIX"))]);
    assert_eq!(first.read(DAY), LINKED_DAY);
    assert!(first.task("work.md", "ship").starts_with("- [*] "));
    assert!(!first.read("mac_inbox.md").contains("^ship"));

    // The draft's own link moves along, so there is no second one.
    let second = vault("moved-linked", "- [ ] #task Ship it ^ship\n");
    let json = second.capture_with(
        &["-i", "1=work"],
        "@mac_inbox+ship %o:agent\n\n@mac_inbox:ship",
    );
    assert_eq!(links(&json), [("work:ship", "present", Some("FIX"))]);
    assert_eq!(second.read(DAY).matches("#^ship]]").count(), 1);
}

#[test]
fn reported_lines_count_the_new_link() {
    let vault = Vault::new("lines", "- [ ] #task Ship it ^ship\n");
    vault.put(DAY, "## Pomodoros\n- [ ] () — FIX\n- [ ] () — WORK\n");
    // The link goes in above the line that the second item writes.
    let json = vault.capture("@work+ship %o:agent\n\nPack it @work:pack#WORK");
    let day = vault.read(DAY);
    let entry = |name: &str| {
        let ends = format!("— {name}");
        day.lines().position(|line| line.ends_with(&ends)).unwrap() + 1
    };
    assert_eq!((entry("FIX"), entry("WORK + FIX")), (2, 4), "{day}");
    let item = &json["captures"][1];
    assert_eq!(item["pomodoro_link_destination"]["line"], 4, "{item}");
    let blocks: Vec<_> = json["pomodoro_blocks"]
        .as_array()
        .expect("blocks")
        .iter()
        .map(|block| (block["line"].as_u64(), block["roles"].to_string()))
        .collect();
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    assert!(
        blocks.iter().any(|(line, _)| *line == Some(2)),
        "{blocks:?}"
    );
    assert!(
        blocks.iter().any(|(line, _)| *line == Some(4)),
        "{blocks:?}"
    );
}

#[test]
fn the_terminal_shows_the_link_and_the_plan_count() {
    let vault = Vault::new("human", "- [ ] #task Ship it ^ship\n");
    let preview = vault.human(&["--dry-run"], "@work+ship %o:agent");
    let line = preview
        .lines()
        .find(|line| line.contains('🍅'))
        .unwrap_or_else(|| panic!("{preview}"));
    assert!(line.starts_with("  🍅 links under FIX  "), "{preview}");
    assert!(line.ends_with("  plan 0 → 1 of 10"), "{preview}");
    // The count is on that line only.
    assert_eq!(preview.matches("plan ").count(), 1, "{preview}");
    let written = vault.human(&[], "@work+ship %o:agent");
    assert!(written.contains("  🍅 linked under FIX  "), "{written}");
}

#[test]
fn capture_split_refuses_an_agent_task_ahead_of_a_pomodoro_start() {
    let vault = Vault::new("split-order", "");
    let day = concat!(
        "## Pomodoros\n",
        "- [*] (09:30 - 10:30) — WORK\n",
        "- [ ] () — FIX\n",
    );
    vault.put(DAY, day);
    let draft = "=fix\n\n@work^ship Ship it %o:agent";
    let caret = draft.find("Ship").expect("second item");

    let config = vault.temp.path().join("bob.yml");
    write_file(&config, &vault.config);
    let split = bob_command()
        .args([
            "capture-split",
            "-c",
            &caret.to_string(),
            "-f",
            "json",
            "-b",
        ])
        .arg(vault.path(""))
        .args(["--", draft])
        .env("BOB_CONFIG_FILE", &config)
        .env("BOB_DAY_FILE", vault.path(DAY))
        .env("BOB_NOW", NOW)
        .env("HOSTNAME", "apollo")
        .env("NO_COLOR", "1")
        .env("XDG_STATE_HOME", vault.temp.path().join("state"))
        .env_remove("BOB_TEST_AGENT_NAME")
        .output()
        .expect("run bob capture-split");
    assert_eq!(split.status.code(), Some(1), "{}", format_output(&split));
    let refusal: Value =
        serde_json::from_slice(&split.stdout).expect("split refusal JSON");
    assert_eq!(refusal["ok"], false, "{refusal}");
    assert_eq!(refusal["code"], "split_order", "{refusal}");
    assert_eq!(
        refusal["message"],
        "Capture “=fix” first: both may change today's Pomodoros."
    );

    // Capturing the whole draft starts the FIX session first and puts the
    // automatic agent link under the next untimed FIX, never inside the
    // running session.
    let json = vault.capture(draft);
    assert_eq!(links(&json), [("work:ship", "linked", Some("FIX"))]);
    assert_eq!(
        vault.read(DAY),
        concat!(
            "## Pomodoros\n",
            "- [ ] (**0930-1030** [t:: 60m]) — FIX\n",
            "- [ ] () — FIX\n",
            "\t- [[work#^ship]]\n",
            "- [*] () — WORK\n",
        )
    );
}
