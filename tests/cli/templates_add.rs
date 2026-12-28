//! `bob templates add`: every task lands once, or nothing does.

use crate::support::*;
use crate::templates::{list_of, parse, Fixture, HOME, NOW, REVIEWS};
use serde_json::{json, Value};
use std::process::{Output, Stdio};

const DAY: &str = "day-2026-12-27";
const WEEK: &str = "week-2026-W52";
const TODAY_NOTE: &str = "2026/20261228.md";
const TUESDAY: &str = "2026-12-29 09:00:00";

const WALK: &str = r#"
task_templates:
  - id: walk
    name: Take a walk
    draft: Take a walk ^walk-{today}
  - id: water
    name: Drink water
    draft: Drink water
  - id: close
    name: Close it
    draft: "@gtd_daily:day-1 [x]"
"#;

/// Two templates that share a task with a requirement of its own ID.
const ROWS: &str = r#"
task_templates:
  - id: walk
    name: Take a walk
    draft: |
      Take a walk ^walk-{today}
      - [ ] Stretch first ^stretch-{today}

      @@gtd_daily
  - id: outside
    name: Go outside
    draft: |
      Take a walk ^walk-{today}
      - [ ] Stretch first ^stretch-{today}

      Water the garden ^garden-{today}
      - [ ] Fill the can ^can-{today}

      @@gtd_daily
"#;

const STROLL: &str = "walk-2026-12-28";
const GARDEN: &str = "garden-2026-12-28";

fn add_on(fixture: &Fixture, day: &str, args: &[&str]) -> Output {
    let args = [&["templates", "add"], args].concat();
    fixture.command(day, &args).output().expect("run bob")
}

/// Add on Monday and return the report.
fn add(fixture: &Fixture, args: &[&str]) -> Value {
    let output = add_on(fixture, NOW, &[args, &["-f", "json"]].concat());
    assert_success(&output);
    parse(&output)
}

fn ids<'a>(report: &'a Value, key: &str) -> Vec<&'a str> {
    list_of(&report[key], "block_id")
}

/// The vault has exactly one task for each of `ids`.
fn assert_once(fixture: &Fixture, ids: &[&str]) {
    let files = tree_files(&fixture.vault());
    for id in ids {
        let end = format!(" ^{id}");
        let tasks: Vec<String> = files
            .iter()
            .flat_map(|(_, bytes)| {
                let text = String::from_utf8_lossy(bytes).into_owned();
                text.lines().map(str::to_owned).collect::<Vec<_>>()
            })
            .filter(|line| line.starts_with("- [") && line.ends_with(&end))
            .collect();
        assert_eq!(tasks.len(), 1, "{id}: {tasks:#?}");
    }
}

fn read(fixture: &Fixture, note: &str) -> String {
    std::fs::read_to_string(fixture.vault().join(note)).expect("read note")
}

#[test]
fn a_second_press_adds_nothing_and_names_the_last_task() {
    let fixture = Fixture::new("add-twice", REVIEWS);
    let first = add(&fixture, &["week-review"]);
    assert_eq!(first["ok"], true);
    assert_eq!(first["schema_version"], 1);
    assert_eq!(first["today"], "2026-12-28");
    assert_eq!(first["dry_run"], false);
    assert_eq!(
        first["template"],
        json!({
            "id": "week-review",
            "name": "Week review",
            "key": "w",
            "agents": true,
        })
    );
    assert_eq!(ids(&first, "added"), [DAY, WEEK]);
    assert_eq!(
        first["added"][1],
        json!({
            "title": "Draft the 2026-W52 review",
            "block_id": WEEK,
            "route": "gtd_daily",
            "path": "gtd_daily.md",
            "archive": "gtd_daily_done.md",
            "state": "open",
            "agent": true,
            "waits_for": [{
                "label": "starts after",
                "title": "Summarize 2026-12-27",
                "route": "gtd_daily",
                "block_id": DAY,
            }],
        })
    );
    assert_eq!(first["existing"], json!([]));
    assert_eq!(first["dropped_links"], json!([]));
    let last = json!({"path": "gtd_daily.md", "block_id": WEEK});
    assert_eq!(first["open"], last);
    assert_once(&fixture, &[DAY, WEEK]);
    let home = read(&fixture, "gtd_daily.md");
    assert!(home.contains("Run `bob periods brief 2026-W52`"), "{home}");
    let today = read(&fixture, TODAY_NOTE);
    for id in [DAY, WEEK] {
        assert_eq!(today.matches(&format!("#^{id}")).count(), 1, "{today}");
    }

    let before = tree_files(&fixture.vault());
    let second = add(&fixture, &["week-review"]);
    assert_eq!(second["added"], json!([]));
    assert_eq!(ids(&second, "existing"), [DAY, WEEK]);
    assert_eq!(second["open"], last);
    let text = add_on(&fixture, NOW, &["week-review"]);
    assert_success(&text);
    let text = stdout(&text);
    let heading = text.lines().next();
    assert_eq!(heading, Some("✓ Week review - already added"));
    assert_eq!(tree_files(&fixture.vault()), before, "a press wrote");
}

#[test]
fn the_text_says_what_was_added() {
    let fixture = Fixture::new("add-text", REVIEWS);
    let output = add_on(&fixture, NOW, &["week-review"]);
    assert_success(&output);
    assert_text_order(
        &stdout(&output),
        &[
            "✓ Week review - added 2 - starts 2 agents\n",
            "＋ Summarize 2026-12-27       gtd_daily\n",
            "＋ Draft the 2026-W52 review  gtd_daily - starts after Summarize",
            "🍅 linked under GTD\n",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn a_day_and_its_week_share_one_task_in_either_order() {
    let day_first = Fixture::new("add-day-week", REVIEWS);
    assert_eq!(ids(&add(&day_first, &["day-summary"]), "added"), [DAY]);
    let week = add(&day_first, &["week-review"]);
    assert_eq!(ids(&week, "added"), [WEEK]);
    assert_eq!(ids(&week, "existing"), [DAY]);
    assert_eq!(list_of(&week["existing"], "state"), ["open"]);
    assert_once(&day_first, &[DAY, WEEK]);

    let week_first = Fixture::new("add-week-day", REVIEWS);
    add(&week_first, &["week-review"]);
    let day = add(&week_first, &["day-summary"]);
    assert_eq!(day["added"], json!([]));
    assert_eq!(day["open"]["block_id"], DAY);
    assert_once(&week_first, &[DAY, WEEK]);

    // Either way the week waits for that day.
    for fixture in [day_first, week_first] {
        let home = read(&fixture, "gtd_daily.md");
        let link = format!("starts after [[#^{DAY}");
        assert_eq!(home.matches(&link).count(), 1, "{home}");
    }
}

#[test]
fn on_a_tuesday_the_week_still_ends_on_its_sunday() {
    let fixture = Fixture::new("add-tuesday", REVIEWS);
    add(&fixture, &["day-summary"]);
    let on_tuesday = |id: &str| {
        let output = add_on(&fixture, TUESDAY, &[id, "-f", "json"]);
        assert_success(&output);
        parse(&output)
    };
    let week = on_tuesday("week-review");
    assert_eq!(ids(&week, "added"), [WEEK]);
    assert_eq!(ids(&week, "existing"), [DAY]);
    assert_eq!(ids(&on_tuesday("day-summary"), "added"), ["day-2026-12-28"]);
    assert_once(&fixture, &[DAY, "day-2026-12-28", WEEK]);
}

#[test]
fn a_finished_task_is_not_added_again_and_holds_nothing() {
    for (state, mark, note) in [
        ("closed", "x", "gtd_daily.md"),
        ("closed", "-", "gtd_daily.md"),
        ("archived", "x", "gtd_daily_done.md"),
    ] {
        let fixture = Fixture::new(&format!("add-{state}{mark}"), REVIEWS);
        let start = if note == "gtd_daily.md" {
            HOME
        } else {
            "## Tasks\n"
        };
        let task = format!("- [{mark}] #task Old #hide ^{DAY}\n");
        fixture.put(note, &format!("{start}{task}"));

        let day = add(&fixture, &["day-summary"]);
        assert_eq!(day["added"], json!([]));
        assert_eq!(day["open"], json!({"path": note, "block_id": DAY}));
        let week = add(&fixture, &["week-review"]);
        assert_eq!(ids(&week, "added"), [WEEK]);
        assert_eq!(week["added"][0]["waits_for"], json!([]));
        assert_eq!(
            week["dropped_links"],
            json!([{
                "title": "Draft the 2026-W52 review",
                "block_id": WEEK,
                "link": format!("~^{DAY}|\"starts after\""),
                "to": {
                    "title": "Summarize 2026-12-27",
                    "block_id": DAY,
                    "state": state,
                },
            }])
        );
        assert_once(&fixture, &[DAY, WEEK]);
        assert!(!read(&fixture, "gtd_daily.md").contains("starts after"));
    }
}

#[test]
fn without_todays_note_the_tasks_still_land_once() {
    let fixture = Fixture::new("add-no-daily", REVIEWS);
    let today = fixture.vault().join(TODAY_NOTE);
    std::fs::remove_file(&today).expect("remove today's note");
    let first = add(&fixture, &["week-review"]);
    assert_eq!(ids(&first, "added"), [DAY, WEEK]);
    assert!(!today.exists(), "a daily note appeared");
    assert_eq!(add(&fixture, &["week-review"])["added"], json!([]));
    assert_once(&fixture, &[DAY, WEEK]);
}

#[test]
fn an_agent_cannot_add_tasks_that_start_agents() {
    let fixture = Fixture::new("add-agent", REVIEWS);
    let as_agent = |args: &[&str]| {
        fixture
            .command(
                NOW,
                &[&["templates", "add", "week-review"], args].concat(),
            )
            .env("BOB_TEST_AGENT_NAME", "helper")
            .output()
            .expect("run bob")
    };
    let before = tree_files(&fixture.vault());
    for args in [&["-f", "json"][..], &["-f", "json", "--dry-run"]] {
        let output = as_agent(args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert_eq!(parse(&output)["code"], "agent_request_refused");
        assert_eq!(tree_files(&fixture.vault()), before, "{args:?} wrote");
    }
    add(&fixture, &["week-review"]);
    assert_success(&as_agent(&[]));
    assert_once(&fixture, &[DAY, WEEK]);
}

#[test]
fn a_task_without_a_note_goes_to_the_inbox_or_where_into_says() {
    let inbox = Fixture::new("add-inbox", WALK);
    for added in [1, 0] {
        let report = add(&inbox, &["walk"]);
        assert_eq!(ids(&report, "added").len(), added);
        assert_eq!(
            report["open"],
            json!({"path": "mac_inbox.md", "block_id": "walk-2026-12-28"})
        );
    }
    assert_once(&inbox, &["walk-2026-12-28"]);

    let health = Fixture::new("add-into", WALK);
    health.put("health.md", "## Tasks\n");
    for added in [1, 0] {
        let report = add(&health, &["walk", "--into", "health.md"]);
        assert_eq!(ids(&report, "added").len(), added);
        assert_eq!(report["open"]["path"], "health.md");
    }
    assert_once(&health, &["walk-2026-12-28"]);
    assert_eq!(read(&health, "mac_inbox.md"), "## Tasks\n");
}

#[test]
fn a_task_with_a_named_row_is_added_once() {
    let fixture = Fixture::new("add-rows", ROWS);
    assert_eq!(ids(&add(&fixture, &["walk"]), "added"), [STROLL]);
    let before = tree_files(&fixture.vault());
    let second = add(&fixture, &["walk"]);
    assert_eq!(second["added"], json!([]));
    assert_eq!(second["open"]["block_id"], STROLL);
    let list = parse(&fixture.bob_on(NOW, &["templates", "-f", "json"]));
    for template in list["templates"].as_array().expect("templates") {
        assert_eq!(template["problems"], json!([]));
    }
    assert_eq!(tree_files(&fixture.vault()), before, "a press wrote");

    // Closed, and then moved to the archive with its row.
    let home = read(&fixture, "gtd_daily.md");
    let task = home.find("- [ ] #task Take a walk").expect("the task");
    let closed = home[task..].replace("[ ]", "[x]");
    fixture.put("gtd_daily.md", &format!("{HOME}{closed}"));
    let report = add(&fixture, &["walk"]);
    assert_eq!(list_of(&report["existing"], "state"), ["closed"]);
    fixture.put("gtd_daily.md", HOME);
    fixture.put("gtd_daily_done.md", &format!("## Tasks\n{closed}"));
    let report = add(&fixture, &["walk"]);
    assert_eq!(list_of(&report["existing"], "state"), ["archived"]);
    assert_eq!(report["added"], json!([]));
    assert_once(&fixture, &[STROLL]);
}

#[test]
fn templates_share_a_task_with_a_named_row_in_either_order() {
    for (first, second, added) in
        [("walk", "outside", &[GARDEN][..]), ("outside", "walk", &[])]
    {
        let fixture = Fixture::new(&format!("add-rows-{first}"), ROWS);
        add(&fixture, &[first]);
        let report = add(&fixture, &[second]);
        assert_eq!(ids(&report, "added"), added, "{first}");
        assert_once(&fixture, &[STROLL, GARDEN]);
        let home = read(&fixture, "gtd_daily.md");
        for row in ["^stretch-2026-12-28", "^can-2026-12-28"] {
            assert_eq!(home.matches(row).count(), 1, "{home}");
        }
    }
}

#[test]
fn a_row_id_that_another_task_has_is_refused_with_both_lines() {
    let fixture = Fixture::new("add-rows-taken", ROWS);
    let yoga = "- [ ] #task Yoga ^yoga\n  - [ ] Warm up ^stretch-2026-12-28\n";
    fixture.put("gtd_daily.md", &format!("{HOME}{yoga}"));
    let args = ["templates", "add", "walk", "-f", "json"];
    let output = fixture.bob_on(NOW, &args);
    assert_eq!(output.status.code(), Some(1));
    let report = parse(&output);
    assert_eq!(report["code"], "template_refused");
    assert_eq!(
        report["problems"],
        json!([{
            "code": "block_id_in_use",
            "line": 2,
            "message": "`^stretch-2026-12-28` is already used on line 7 of \
                        gtd_daily.md; try `^stretch-{today}-2`",
        }])
    );
}

#[test]
fn a_task_without_an_id_is_added_every_time() {
    let fixture = Fixture::new("add-water", WALK);
    for _ in 0..2 {
        let report = add(&fixture, &["water"]);
        assert_eq!(report["added"][0]["path"], "mac_inbox.md");
        assert_eq!(report["open"], Value::Null);
    }
    let inbox = read(&fixture, "mac_inbox.md");
    assert_eq!(inbox.matches("Drink water").count(), 2, "{inbox}");
}

#[test]
fn presses_at_the_same_moment_add_one_set() {
    let fixture = Fixture::new("add-together", REVIEWS);
    let args = ["templates", "add", "week-review", "-f", "json"];
    let presses: Vec<_> = (0..4)
        .map(|_| {
            fixture
                .command(NOW, &args)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("press")
        })
        .collect();
    let mut added = 0;
    for press in presses {
        let output = press.wait_with_output().expect("a press ends");
        assert_success(&output);
        added += ids(&parse(&output), "added").len();
    }
    assert_eq!(added, 2, "one press adds both tasks");
    assert_once(&fixture, &[DAY, WEEK]);
}

#[test]
fn a_dry_run_says_what_it_would_add() {
    let fixture = Fixture::new("add-dry", REVIEWS);
    let old = format!("{HOME}- [ ] #task Old #hide ^{DAY}\n");
    fixture.put("gtd_daily.md", &old);
    let args = ["templates", "add", "week-review", "--dry-run"];
    let text = fixture.bob_on(NOW, &args);
    assert_success(&text);
    let heading = "＋ Week review - would add 1 of 2 - starts an agent\n";
    assert!(stdout(&text).starts_with(heading), "{}", stdout(&text));
    let output = fixture.bob_on(NOW, &[&args[..], &["-f", "json"]].concat());
    let report = parse(&output);
    assert_eq!(report["dry_run"], true);
    assert_eq!(list_of(&report["added"], "state"), ["missing"]);
    assert_eq!(report["open"]["block_id"], DAY);
}

#[test]
fn a_template_that_cannot_be_used_writes_nothing() {
    let fixture = Fixture::new("add-refused", WALK);
    for (args, exit, code) in [
        (&["close"][..], 1, "template_refused"),
        (&["nap"], 2, "template_unknown"),
        (&["walk", "-i", "nowhere"], 1, "template_refused"),
    ] {
        let args = [&["templates", "add"], args, &["-f", "json"]].concat();
        let output = fixture.bob_on(NOW, &args);
        assert_eq!(output.status.code(), Some(exit), "{args:?}");
        assert_eq!(parse(&output)["code"], code, "{args:?}");
    }

    let taken = Fixture::new("add-taken", REVIEWS);
    taken.put("gtd_daily.md", &format!("{HOME}\nJust a note ^{DAY}\n"));
    let args = ["templates", "add", "week-review"];
    let output = taken.bob_on(NOW, &args);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("is not a task"), "{output:?}");
}

#[test]
fn an_unfinished_todo_keeps_an_agents_task_out() {
    let templates = "\
task_templates:
  - id: fix
    name: Fix it
    draft: 'Fix it TODO: say what @gtd_daily^fix-{today} %o:agent'
";
    let fixture = Fixture::new("add-todo", templates);
    for args in [&[][..], &["--dry-run"]] {
        let args = [&["templates", "add", "fix", "-f", "json"], args].concat();
        let output = fixture.bob_on(NOW, &args);
        assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
        let report = parse(&output);
        assert_eq!(report["code"], "agent_todo_confirmation_required");
        let error = report["error"].as_str().unwrap();
        assert!(error.contains("finish it in the template"), "{error}");
    }
}
