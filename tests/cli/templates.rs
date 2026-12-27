//! `bob templates`: the config block, the report, and drafts for capture.

use crate::support::*;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    process::{Command, Output},
};

/// A Monday, so last week is the week that ended yesterday.
pub(crate) const NOW: &str = "2026-12-28 09:00:00";

/// The four review templates from the config they are made for.
pub(crate) const REVIEWS: &str = r#"
task_templates:
  - id: day-summary
    name: Day summary
    key: d
    draft: |
      Summarize {yesterday} ^day-{yesterday} %o:agent %o:hide %sase: Run `bob periods brief {yesterday}` and follow it. Save only with `bob periods draft`, the one vault write this task allows. Never commit; vault sync does. Return only the word count.

      @@gtd_daily
  - id: week-review
    name: Week review
    key: w
    draft: |
      Summarize {last-week.sunday} ^day-{last-week.sunday} %o:agent %o:hide %sase: Run `bob periods brief {last-week.sunday}` and follow it.

      Draft the {last-week} review ^week-{last-week} %o:agent %o:hide ~^day-{last-week.sunday}|"starts after" %sase: Run `bob periods brief {last-week}` and follow it.

      @@gtd_daily
  - id: quarter-review
    name: Quarter review
    key: r
    draft: |
      Summarize {last-quarter.last-week.sunday} ^day-{last-quarter.last-week.sunday} %o:agent %o:hide %sase: Run `bob periods brief {last-quarter.last-week.sunday}` and follow it.

      Draft the {last-quarter.last-week} review ^week-{last-quarter.last-week} %o:agent %o:hide ~^day-{last-quarter.last-week.sunday}|"starts after" %sase: Run `bob periods brief {last-quarter.last-week}` and follow it.

      Draft the {last-quarter} review ^quarter-{last-quarter} %o:agent %o:hide ~^week-{last-quarter.last-week}|"starts after" %sase: Run `bob periods brief {last-quarter}` and follow it.

      @@gtd_daily
  - id: year-review
    name: Year review
    key: y
    draft: |
      Draft the {last-year} review ^year-{last-year} %o:agent %o:hide %sase: Run `bob periods brief {last-year}` and follow it. Close {{ bead_id }} when done.

      @@gtd_daily
"#;

const BASE: &str = "\
agent:
  name_env:
    - BOB_TEST_AGENT_NAME
gaps:
  track_empty: false
relations:
  agent_wait_labels: [starts after]
";

pub(crate) const HOME: &str = "\
---
type: \"[[area]]\"
done_tasks: \"[[gtd_daily_done]]\"
---
## Tasks
";

pub(crate) struct Fixture {
    temp: TempDir,
}

impl Fixture {
    pub(crate) fn new(name: &str, templates: &str) -> Self {
        let fixture = Self {
            temp: TempDir::new(&format!("bob-cli-templates-{name}")),
        };
        let vault = fixture.vault();
        write_blocked_tasks_settings(&vault);
        describe_relation_labels(&vault, &["starts after"]);
        fixture.put("gtd_daily.md", HOME);
        fixture.put("gtd_daily_done.md", "## Tasks\n");
        fixture.put("mac_inbox.md", "## Tasks\n");
        fixture.put("2026/20261228.md", "## Pomodoros\n- [ ] () — GTD\n");
        let config = format!("{BASE}{templates}");
        write_file(&fixture.temp.path().join("bob.yml"), &config);
        fixture
    }

    pub(crate) fn vault(&self) -> PathBuf {
        self.temp.path().join("vault")
    }

    pub(crate) fn put(&self, note: &str, text: &str) {
        write_file(&self.vault().join(note), text);
    }

    /// `bob <args>` on `day`, ready to run.
    pub(crate) fn command(&self, day: &str, args: &[&str]) -> Command {
        let mut command = bob_command();
        command
            .args(args)
            .env("BOB_CONFIG_FILE", self.temp.path().join("bob.yml"))
            .env("BOB_DIR", self.vault())
            .env("BOB_NOW", day)
            .env("HOSTNAME", "apollo")
            .env("NO_COLOR", "1")
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env_remove("BOB_TEST_AGENT_NAME");
        command
    }

    /// Run `bob <args>` on `day`, which must not write to the vault.
    pub(crate) fn bob_on(&self, day: &str, args: &[&str]) -> Output {
        let before = tree_files(&self.vault());
        let output = self.command(day, args).output().expect("run bob");
        assert_eq!(tree_files(&self.vault()), before, "{args:?} wrote");
        output
    }

    fn bob(&self, args: &[&str]) -> Output {
        self.bob_on(NOW, args)
    }

    /// Run `bob <args>` with `-f json` before any `--`.
    fn json(&self, args: &[&str]) -> Value {
        let (command, draft) = match args.iter().position(|arg| *arg == "--") {
            Some(at) => args.split_at(at),
            None => (args, &[][..]),
        };
        let output = self.bob(&[command, &["-f", "json"], draft].concat());
        assert_success(&output);
        parse(&output)
    }
}

pub(crate) fn parse(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).expect("JSON")
}

/// `show`'s draft for `id`, and the JSON of a capture that would add it.
fn shown_and_captured(fixture: &Fixture, id: &str) -> (String, Value) {
    let shown = fixture.json(&["templates", "show", id]);
    let draft = shown["template"]["draft"].as_str().expect("draft");
    let text = fixture.bob(&["templates", "show", id]);
    assert_success(&text);
    assert_eq!(stdout(&text), format!("{draft}\n"), "text and JSON differ");
    let captured =
        fixture.json(&["capture", "--dry-run", "--", stdout(&text).as_str()]);
    (draft.to_owned(), captured)
}

pub(crate) fn list_of<'a>(value: &'a Value, key: &str) -> Vec<&'a str> {
    let rows = value.as_array().expect("a list");
    rows.iter()
        .map(|row| row[key].as_str().unwrap_or("-"))
        .collect()
}

fn captured_ids(captured: &Value) -> Vec<String> {
    let lines = match captured["captures"].as_array() {
        Some(items) => {
            items.iter().map(|item| item["task_line"].clone()).collect()
        }
        None => vec![captured["task_line"].clone()],
    };
    let id = |line: &Value| {
        let line = line.as_str().expect("a task line").to_owned();
        line.rsplit_once(" ^").expect("an ID").1.to_owned()
    };
    lines.iter().map(id).collect()
}

#[test]
fn capture_accepts_each_draft_unchanged() {
    let fixture = Fixture::new("accepts", REVIEWS);
    for (id, tasks) in [
        ("day-summary", &["day-2026-12-27"][..]),
        ("week-review", &["day-2026-12-27", "week-2026-W52"]),
        (
            "quarter-review",
            &["day-2026-09-27", "week-2026-W39", "quarter-2026-Q3"],
        ),
        ("year-review", &["year-2025"]),
    ] {
        let (draft, captured) = shown_and_captured(&fixture, id);
        assert_eq!(captured_ids(&captured), tasks, "{id}: {draft}");
        assert!(draft.ends_with("\n\n@@gtd_daily"), "{draft}");
    }
    let (year, _) = shown_and_captured(&fixture, "year-review");
    assert!(year.contains("Close {{ bead_id }} when done."), "{year}");
}

#[test]
fn capture_accepts_what_is_left_when_some_tasks_exist() {
    let open = "- [ ] #task Old #hide ^day-2026-12-27\n";
    let closed = "- [x] #task Old #hide ^day-2026-12-27\n";
    for (name, home, archive, link) in [
        (
            "open",
            open,
            "",
            "~gtd_daily:day-2026-12-27|\"starts after\" ",
        ),
        ("closed", closed, "", ""),
        ("archived", "", closed, ""),
    ] {
        let fixture = Fixture::new(name, REVIEWS);
        fixture.put("gtd_daily.md", &format!("{HOME}{home}"));
        fixture.put("gtd_daily_done.md", &format!("## Tasks\n{archive}"));
        let (draft, captured) = shown_and_captured(&fixture, "week-review");
        assert_eq!(captured_ids(&captured), ["week-2026-W52"], "{name}");
        assert_eq!(
            draft,
            format!(
                "Draft the 2026-W52 review ^week-2026-W52 %o:agent %o:hide \
                 {link}%sase: Run `bob periods brief 2026-W52` and follow \
                 it.\n\n@@gtd_daily"
            )
        );
        let shown = fixture.json(&["templates", "show", "week-review"]);
        let template = &shown["template"];
        assert_eq!(list_of(&template["tasks"], "state"), [name, "missing"]);
        assert_eq!(template["missing"], 1);
        assert_eq!(template["open"]["block_id"], "day-2026-12-27");
    }
}

#[test]
fn a_captured_template_has_nothing_left_to_add() {
    let fixture = Fixture::new("twice", REVIEWS);
    let draft = stdout(&fixture.bob(&["templates", "show", "week-review"]));
    let capture = |draft: &str| {
        let mut command = fixture.command(NOW, &["capture", "--", draft]);
        assert_success(&command.output().expect("run bob capture"));
    };
    capture(&draft);

    let again = fixture.bob(&["templates", "show", "week-review"]);
    assert_success(&again);
    assert_eq!(stdout(&again), "");
    assert_eq!(stderr(&again), "✓ Week review - already added\n");
    let shown = fixture.json(&["templates", "show", "week-review"]);
    let template = &shown["template"];
    assert_eq!(
        (&template["draft"], &template["missing"]),
        (&json!(""), &json!(0))
    );
    assert_eq!(template["spans"], json!([]));
    assert_eq!(
        template["open"],
        json!({"path": "gtd_daily.md", "block_id": "week-2026-W52"})
    );
    // The day's own template shares that task.
    let listed = fixture.json(&["templates"]);
    let day = &listed["templates"][0];
    assert_eq!(list_of(&day["tasks"], "state"), ["open"]);
}

#[test]
fn list_json_is_versioned_and_complete() {
    let fixture = Fixture::new("json", REVIEWS);
    let report = fixture.json(&["templates", "list"]);
    assert_eq!(report, fixture.json(&["templates"]), "bare runs the list");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["today"], "2026-12-28");
    assert_eq!(report["warnings"], json!([]));
    assert_eq!(
        list_of(&report["templates"], "id"),
        [
            "day-summary",
            "week-review",
            "quarter-review",
            "year-review"
        ]
    );
    assert_eq!(
        report["templates"][1],
        json!({
            "id": "week-review",
            "name": "Week review",
            "key": "w",
            "agents": true,
            "problems": [],
            "warnings": [],
            "tasks": [
                {
                    "title": "Summarize 2026-12-27",
                    "block_id": "day-2026-12-27",
                    "route": "gtd_daily",
                    "path": "gtd_daily.md",
                    "archive": "gtd_daily_done.md",
                    "state": "missing",
                    "agent": true,
                    "waits_for": [],
                },
                {
                    "title": "Draft the 2026-W52 review",
                    "block_id": "week-2026-W52",
                    "route": "gtd_daily",
                    "path": "gtd_daily.md",
                    "archive": "gtd_daily_done.md",
                    "state": "missing",
                    "agent": true,
                    "waits_for": [{
                        "label": "starts after",
                        "title": "Summarize 2026-12-27",
                        "route": "gtd_daily",
                        "block_id": "day-2026-12-27",
                    }],
                },
            ],
        })
    );
}

#[test]
fn show_json_adds_the_draft_with_its_spans() {
    let fixture = Fixture::new("spans", REVIEWS);
    let shown = fixture.json(&["templates", "show", "week-review"]);
    let template = &shown["template"];
    let draft = template["draft"].as_str().unwrap();
    let parsed = fixture.json(&["capture-parse", "--", draft]);
    assert_eq!(template["spans"], parsed["spans"]);
    assert_eq!(template["missing"], 2);
    assert_eq!(template["open"], Value::Null);
    let listed = fixture.json(&["templates"]);
    for key in ["id", "name", "key", "agents", "problems", "tasks"] {
        assert_eq!(template[key], listed["templates"][1][key], "{key}");
    }
}

#[test]
fn dates_change_at_midnight() {
    let fixture = Fixture::new("midnight", REVIEWS);
    for (now, day, week) in [
        ("2026-12-27 23:59:59", "2026-12-26", "2026-W51"),
        ("2026-12-28 00:00:00", "2026-12-27", "2026-W52"),
        ("2027-01-04 00:00:00", "2027-01-03", "2026-W53"),
    ] {
        let output = fixture.bob_on(now, &["templates", "-f", "json"]);
        assert_success(&output);
        let report = parse(&output);
        let id = |template: usize, task: usize| {
            report["templates"][template]["tasks"][task]["block_id"].clone()
        };
        assert_eq!(report["today"], now[..10]);
        assert_eq!(id(0, 0), format!("day-{day}"));
        assert_eq!(id(1, 1), format!("week-{week}"));
    }
}

const MIXED: &str = r#"
task_templates:
  - id: walk
    name: Take a walk
    key: w
    draft: Take a walk ^walk-{today}
  - id: Broken ID
    draft: Never seen
  - id: close
    name: Close it
    draft: "@gtd_daily:day-1 [x]"
  - id: pay
    name: Pay rent
    draft: Pay rent @gtd_daily^rent
"#;

#[test]
fn one_broken_entry_leaves_the_others_working() {
    let fixture = Fixture::new("mixed", MIXED);
    let report = fixture.json(&["templates"]);
    assert_eq!(
        list_of(&report["templates"], "id"),
        ["walk", "close", "pay"]
    );
    assert_eq!(report["warnings"].as_array().unwrap().len(), 1);
    let problems = &report["templates"][1]["problems"];
    assert_eq!(problems.as_array().unwrap().len(), 1, "{problems}");
    let warned = &report["templates"][2]["warnings"];
    assert_eq!(list_of(warned, "code"), ["id_without_date"]);

    let text = fixture.bob(&["templates"]);
    assert_success(&text);
    assert!(stderr(&text).contains("warning: "), "{}", stderr(&text));
    assert!(stdout(&text).contains("⊘ can't add"), "{}", stdout(&text));
}

#[test]
fn check_fails_for_a_mistake_and_not_for_a_warning() {
    let mixed = Fixture::new("check-mixed", MIXED);
    let text = mixed.bob(&["templates", "check"]);
    assert_eq!(text.status.code(), Some(1));
    let last = stdout(&text).lines().last().unwrap().to_owned();
    assert_eq!(
        last,
        "✗ 3 templates - 1 refused - 1 config mistake - 1 warning"
    );
    let json = mixed.bob(&["templates", "check", "-f", "json"]);
    assert_eq!(json.status.code(), Some(1));
    assert_eq!(parse(&json)["clean"], false);

    let undated = "task_templates:\n  - id: pay\n    draft: Pay ^rent\n";
    let warned = Fixture::new("check-warned", undated);
    assert_success(&warned.bob(&["templates", "check"]));
    let reviews = Fixture::new("check-reviews", REVIEWS);
    let report = reviews.json(&["templates", "check"]);
    assert_eq!(report["clean"], true, "{report:#}");
}

#[test]
fn show_refuses_a_template_with_a_mistake() {
    let fixture = Fixture::new("refused", MIXED);
    let text = fixture.bob(&["templates", "show", "close"]);
    assert_eq!(text.status.code(), Some(1));
    assert_eq!(stdout(&text), "");
    assert!(stderr(&text).contains("Close it can't be added"));
    let json = fixture.bob(&["templates", "show", "close", "-f", "json"]);
    assert_eq!(json.status.code(), Some(1));
    let report = parse(&json);
    assert_eq!(report["ok"], false);
    assert_eq!(report["code"], "template_refused");
    assert_eq!(report["problems"].as_array().unwrap().len(), 1);
}

#[test]
fn show_names_the_templates_when_it_knows_no_such_id() {
    let fixture = Fixture::new("unknown", MIXED);
    let output = fixture.bob(&["templates", "show", "nap"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("the templates are walk, close, pay"),
        "{}",
        stderr(&output)
    );
    let json = fixture.bob(&["templates", "show", "nap", "-f", "json"]);
    assert_eq!(parse(&json)["code"], "template_unknown");
}

#[test]
fn into_moves_tasks_that_name_no_note() {
    let fixture = Fixture::new("into", MIXED);
    fixture.put("health.md", "## Tasks\n");
    let inbox = fixture.bob(&["templates", "show", "walk"]);
    assert_eq!(stdout(&inbox), "Take a walk ^walk-2026-12-28\n");
    let shown = fixture.json(&["templates", "show", "walk"]);
    let task = &shown["template"]["tasks"][0];
    assert_eq!(
        (&task["route"], &task["path"]),
        (&json!(null), &json!(null))
    );

    let moved = fixture.bob(&["templates", "show", "walk", "-i", "health"]);
    assert_success(&moved);
    assert_eq!(stdout(&moved), "Take a walk ^walk-2026-12-28\n\n@@health\n");
    let captured =
        fixture.json(&["capture", "--dry-run", "--", &stdout(&moved)]);
    assert_eq!(captured_ids(&captured), ["walk-2026-12-28"]);
    assert!(captured.to_string().contains("health.md"), "{captured}");

    let nowhere = fixture.bob(&["templates", "show", "walk", "-i", "nope"]);
    assert_eq!(nowhere.status.code(), Some(1));
}

#[test]
fn a_list_says_which_tasks_start_an_agent() {
    let fixture = Fixture::new(
        "mixed",
        "task_templates:\n  - id: review\n    draft: |\n      \
         Read it @health^read-{today}\n\n      \
         Fix it @health^fix-{today} %o:agent\n",
    );
    let listed = fixture.json(&["templates"]);
    let template = &listed["templates"][0];
    assert_eq!(template["agents"], true);
    assert_eq!(template["tasks"][0]["agent"], false);
    assert_eq!(template["tasks"][1]["agent"], true);
}

#[test]
fn an_agents_task_needs_a_home_and_an_id() {
    let fixture = Fixture::new(
        "agent",
        "task_templates:\n  - id: fix\n    draft: 'Fix it %o:agent'\n",
    );
    let output = fixture.bob(&["templates", "check", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        list_of(&parse(&output)["templates"][0]["problems"], "code"),
        ["agent_without_home", "agent_without_id"]
    );
}

#[test]
fn the_human_list_shows_each_task() {
    let fixture = Fixture::new("human", REVIEWS);
    let open = "- [ ] #task Old #hide ^day-2026-12-27\n";
    fixture.put("gtd_daily.md", &format!("{HOME}{open}"));
    let output = fixture.bob(&["templates"]);
    assert_success(&output);
    let text = stdout(&output);
    assert_text_order(
        &text,
        &[
            "Task templates - 2026-12-28 - ",
            "d  Day summary     ✓ already added  day-summary",
            "✓  Summarize 2026-12-27  gtd_daily",
            "w  Week review     ＋ 1 of 2  week-review",
            "＋ Draft the 2026-W52 review  gtd_daily - starts after Summarize",
            "r  Quarter review  ＋ 3  quarter-review",
            "y  Year review     ＋ 1  year-review",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn without_templates_the_list_shows_how_to_add_one() {
    let fixture = Fixture::new("none", "");
    let output = fixture.bob(&["templates"]);
    assert_success(&output);
    assert!(stdout(&output).contains("task_templates:"));
    assert_eq!(fixture.json(&["templates"])["templates"], json!([]));
    assert_success(&fixture.bob(&["templates", "check"]));
}

#[test]
fn a_block_that_is_not_a_list_is_an_error() {
    let fixture = Fixture::new("invalid", "task_templates: nope\n");
    let output = fixture.bob(&["templates", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(parse(&output)["code"], "config_invalid");
}

#[test]
fn help_is_in_tasks_and_projects() {
    for (args, golden) in [
        (
            &["templates"][..],
            include_str!("../fixtures/help/templates.txt"),
        ),
        (
            &["templates", "add"],
            include_str!("../fixtures/help/templates-add.txt"),
        ),
        (
            &["templates", "check"],
            include_str!("../fixtures/help/templates-check.txt"),
        ),
        (
            &["templates", "list"],
            include_str!("../fixtures/help/templates-list.txt"),
        ),
        (
            &["templates", "show"],
            include_str!("../fixtures/help/templates-show.txt"),
        ),
    ] {
        let output = bob_command()
            .args(args)
            .arg("--help")
            .output()
            .expect("help");
        assert_success(&output);
        assert_eq!(stdout(&output), golden, "{args:?}");
        assert_stdout_has_no_ansi(&output);
    }
}
