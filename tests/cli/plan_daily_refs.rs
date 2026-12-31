//! `bob plan -f json` `daily_refs`: the references behind today's links.

use crate::support::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const DAY: &str = "2026/20261230.md";
const NOW: &str = "2026-12-30 17:00:00";

struct Fixture {
    _temp: TempDir,
    vault: PathBuf,
    config: PathBuf,
}

impl Fixture {
    /// A vault with one library note per `refs` stem, under `ref/chat/`.
    fn new(day: Option<&str>, refs: &[&str], notes: &[(&str, &str)]) -> Self {
        let temp = TempDir::new("bob-cli-plan-daily-refs");
        let vault = temp.path().join("vault");
        write_blocked_tasks_settings(&vault);
        if let Some(day) = day {
            write_file(&vault.join(DAY), day);
        }
        for stem in refs {
            write_file(
                &vault.join(format!("ref/chat/{stem}.md")),
                &format!("# {stem}\n"),
            );
        }
        for (relative, contents) in notes {
            write_file(&vault.join(relative), contents);
        }
        let config = temp.path().join("config.yml");
        write_file(&config, "timezone: America/New_York\n");
        Self {
            _temp: temp,
            vault,
            config,
        }
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        let output = bob_command()
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_DAY_FILE", self.vault.join(DAY))
            .env("BOB_CONFIG_FILE", &self.config)
            .env("BOB_NOW", NOW)
            .env("NO_COLOR", "1")
            .output()
            .expect("run bob");
        assert_success(&output);
        output
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&stdout(&self.run(args))).expect("JSON parses")
    }

    fn plan(&self) -> Value {
        self.json(&["plan", "-f", "json"])
    }
}

fn reading(stem: &str) -> String {
    format!("- [ ] #task #ref [[ref/chat/{stem}|{stem} title]] ^ref-{stem}\n")
}

/// `place via stem line` for each row.
fn rows(plan: &Value) -> Vec<String> {
    plan["daily_refs"]
        .as_array()
        .expect("daily_refs array")
        .iter()
        .map(|row| {
            format!(
                "{} {} {} {}",
                row["place"].as_str().expect("place"),
                row["via"].as_str().expect("via"),
                Path::new(row["ref"].as_str().expect("ref"))
                    .file_stem()
                    .expect("ref stem")
                    .to_string_lossy(),
                row["ledger_line"],
            )
        })
        .collect()
}

#[test]
fn daily_refs_json_matches_the_documented_shape() {
    let fixture = Fixture::new(
        Some(
            "## Pomodoros\n\n\
             - [x] (**1535-1550** [t:: 15m]) — BUILD\n\
             \t- 🍅 [[sase_bob#^swarm-blocks]]\n",
        ),
        &["swarm_blocks_one_owner"],
        &[
            (
                "sase_bob.md",
                "- [/] #task Swarms in [[sase|SASE Blocks]] [[agents/2026/a|🤖 a]] #bob [fresh:: 2026-12-30] ^swarm-blocks\n\
                 \t- 🪢 **LINKED FROM:** [[dev#^ref-swarm]] (closed after)\n",
            ),
            (
                "dev.md",
                "- [ ] #task #ref [[ref/chat/swarm_blocks_one_owner|Swarms]] ^ref-swarm\n\
                 \t- 🪢 **LINKS:** closed after [[sase_bob#^swarm-blocks]]\n",
            ),
        ],
    );
    let plan = fixture.plan();
    assert_eq!(plan["schema_version"], json!(3));
    assert_eq!(plan["date"], json!("2026-12-30"));
    assert_eq!(plan["day_timezone"], json!("America/New_York"));
    assert_eq!(
        plan["daily_refs"],
        json!([{
            "ref": "ref/chat/swarm_blocks_one_owner.md",
            "via": "relation",
            "place": "closed",
            "pomodoro": "BUILD",
            "time_range": "1535-1550",
            "wake_at": null,
            "ledger_line": 4,
            "task": {
                "path": "sase_bob.md",
                "block_id": "swarm-blocks",
                "title": "Swarms in SASE Blocks"
            }
        }])
    );
}

#[test]
fn daily_refs_count_every_direct_link_and_nothing_looser() {
    let stems = [
        "plain", "embed", "alias", "struck", "done", "gone", "prose", "nested",
        "fence", "front",
    ];
    let mut tasks: String = stems.iter().map(|stem| reading(stem)).collect();
    tasks = tasks
        .replace(
            "- [ ] #task #ref [[ref/chat/done",
            "- [x] #task #ref [[ref/chat/done",
        )
        .replace(
            "- [ ] #task #ref [[ref/chat/gone",
            "- [-] #task #ref [[ref/chat/gone",
        );
    let day = "---\n\
        related: \"[[t#^ref-front]]\"\n\
        ---\n\
        ## Pomodoros\n\n\
        - [ ] () — READ\n\
        \t- [[t#^ref-plain]]\n\
        \t- ![[t#^ref-embed]]\n\
        \t- [[t#^ref-alias|An alias]]\n\
        \t- 🍅 ~~[[t#^ref-struck]]~~\n\
        \t- [[t#^ref-done]]\n\
        \t- [[t#^ref-gone]]\n\
        \t- see [[t#^ref-prose]]\n\
        \t\t- [[t#^ref-nested]]\n\
        \t```\n\
        \t- [[t#^ref-fence]]\n\
        \t```\n";
    let fixture = Fixture::new(Some(day), &stems, &[("t.md", &tasks)]);
    let plan = fixture.plan();
    assert_eq!(
        rows(&plan),
        [
            "open reading_task plain 7",
            "open reading_task embed 8",
            "open reading_task alias 9",
            "open reading_task struck 10",
            "open reading_task done 11",
            "open reading_task gone 12",
        ]
    );
    // Today keeps its own, narrower rule.
    let today: Vec<&str> = plan["today_tasks"]
        .as_array()
        .expect("today_tasks")
        .iter()
        .map(|task| task["block_id"].as_str().expect("block ID"))
        .collect();
    assert_eq!(today, ["ref-plain", "ref-embed", "ref-alias"]);
}

#[test]
fn daily_refs_order_places_and_keep_one_row_per_reference() {
    let stems = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let mut tasks: String = stems.iter().map(|stem| reading(stem)).collect();
    // Two notes with a relation to `a` and `g`.
    tasks.push_str(
        "- [*] #task Work ^work\n\t- 🪢 **LINKS:** [[#^ref-a]] • [[#^ref-g]]\n",
    );
    let tasks = tasks
        .replace("[ ] #task #ref [[ref/chat/d", "[*] #task #ref [[ref/chat/d")
        .replace("[ ] #task #ref [[ref/chat/e", "[/] #task #ref [[ref/chat/e");
    let day = "## Pomodoros\n\n\
        - [x] (**0900-0930**) — READ\n\
        \t- [[t#^ref-b]]\n\
        \t- [[t#^ref-c]]\n\
        - [x] () — READ\n\
        \t- [[t#^ref-h]]\n\
        - [x] (**1100-1130**)\n\
        \t- [[t#^work]]\n\
        \t- [[t#^ref-g]]\n\
        \t- [[t#^ref-f]]\n\
        \t- [[t#^ref-c]]\n\
        - [ ] (1700-1725) — BUILD\n\
        \t- [[t#^ref-a]]\n\
        - [ ] ()\n\
        \t- [[t#^ref-b]]\n\n\
        ## Snoozed\n\n\
        - **1900** [[t#^ref-d]]\n\
        - **1000** [[t#^ref-e]]\n";
    let fixture = Fixture::new(Some(day), &stems, &[("t.md", &tasks)]);
    let plan = fixture.plan();
    assert_eq!(
        rows(&plan),
        [
            // Open entries in ledger order. `a` and `b` win here over their
            // closed links.
            "open reading_task a 14",
            "open reading_task b 16",
            // By wake time, due rows included.
            "snoozed reading_task e 21",
            "snoozed reading_task d 20",
            // Latest start first. `g` prefers its own reading task over the
            // earlier relation, and `c` its first place in display order.
            "closed reading_task g 10",
            "closed reading_task f 11",
            "closed reading_task c 12",
            "closed reading_task h 7",
        ]
    );
    let list = plan["daily_refs"].as_array().expect("daily_refs");
    assert_eq!(list[0]["pomodoro"], json!("BUILD"));
    assert_eq!(list[0]["time_range"], json!("1700-1725"));
    assert_eq!(list[1]["pomodoro"], Value::Null);
    assert_eq!(list[1]["time_range"], Value::Null);
    assert_eq!(list[2]["wake_at"], json!("1000"));
    assert_eq!(list[3]["wake_at"], json!("1900"));
    assert_eq!(list[4]["pomodoro"], Value::Null);
    assert_eq!(list[4]["time_range"], json!("1100-1130"));
    assert!([0, 1, 4, 5, 6, 7]
        .iter()
        .all(|index| list[*index]["wake_at"].is_null()));
}

#[test]
fn daily_refs_read_live_snoozes_without_a_pomodoros_section() {
    let tasks = format!(
        "{}{}{}{}",
        reading("live").replace("- [ ]", "- [*]"),
        reading("blocked").replace("- [ ]", "- [?]"),
        reading("ready"),
        reading("woken").replace("- [ ]", "- [*]"),
    );
    let day = "## Snoozed\n\n\
        - **1830** [[t#^ref-live]]\n\
        - **1900** [[t#^ref-blocked]]\n\
        - **1900** [[t#^ref-ready]]\n\
        - ~~**1500** [[t#^ref-woken]]~~\n";
    let fixture = Fixture::new(
        Some(day),
        &["live", "blocked", "ready", "woken"],
        &[("t.md", &tasks)],
    );
    let plan = fixture.plan();
    assert_eq!(rows(&plan), ["snoozed reading_task live 3"]);
    assert_eq!(plan["today_tasks"], json!([]));
}

#[test]
fn daily_refs_are_empty_without_a_note_or_a_match() {
    let missing = Fixture::new(None, &[], &[]);
    let plan = missing.plan();
    assert_eq!(plan["daily_refs"], json!([]));
    assert_eq!(plan["day_timezone"], json!("America/New_York"));

    let plain = Fixture::new(
        Some("## Pomodoros\n\n- [ ] () — BUILD\n\t- [[t#^work]]\n"),
        &[],
        &[("t.md", "- [ ] #task Work ^work\n")],
    );
    write_file(&plain.config, "");
    let plan = plain.plan();
    assert_eq!(plan["daily_refs"], json!([]));
    assert!(plan.get("day_timezone").is_none());
}

#[test]
fn daily_refs_resolve_notes_ids_archives_trackers_and_chapters() {
    let day = "## Pomodoros\n\n\
        - [x] () — READ\n\
        \t- [[#^today]]\n\
        \t- [[done/t_done#^ref-archived]]\n\
        \t- [[ref/chat/tracked#^ref]]\n\
        \t- [[book_deep#^ch-02]]\n\
        \t- [[t#^ref-stem]]\n\
        \t- [[t#^ref-twice]]\n\
        \t- [[t#^ref-shared]]\n\
        \t- [[t#^ref-lost]]\n\
        \t- [[t#^nowhere]]\n\
        \t- [[missing#^ref-x]]\n\
        \t- [[done/t#^ref-stem]]\n\n\
        ## Tasks\n\n\
        - [ ] #task Today's own ^today\n\
        \t- 🪢 **LINKS:** [[t#^ref-near]]\n";
    let fixture = Fixture::new(
        Some(day),
        &["archived", "near", "stem", "twice", "shared"],
        &[
            ("done/t_done.md", &reading("archived")),
            (
                "ref/chat/tracked.md",
                "---\ntitle: Tracked\n---\n- [x] [[lib/tracked.pdf]] ^ref\n",
            ),
            ("ref/books/deep_work.md", "# Deep Work\n"),
            (
                "book_deep.md",
                "- [/] #task #ref [[deep_work|Deep Work]] ^prj\n\
                 - [ ] Two · 9 pp #task #chapter [type:: READ] ^ch-02\n",
            ),
            ("ref/papers/shared.md", "# Shared\n"),
            (
                "t.md",
                &format!(
                    "{}{}{}- [ ] #task #ref [[stem]] ^ref-stem\n\
                     - [ ] #task #ref [[shared]] ^ref-shared\n\
                     - [ ] #task #ref [[ref/chat/lost]] ^ref-lost\n",
                    reading("near"),
                    reading("twice"),
                    reading("twice"),
                ),
            ),
        ],
    );
    let plan = fixture.plan();
    assert_eq!(
        rows(&plan),
        [
            "closed relation near 4",
            "closed reading_task archived 5",
            "closed reading_task tracked 6",
            "closed reading_task deep_work 7",
            "closed reading_task stem 8",
        ]
    );
    let list = plan["daily_refs"].as_array().expect("daily_refs");
    assert_eq!(list[0]["task"]["path"], json!(DAY));
    assert_eq!(list[1]["task"]["path"], json!("done/t_done.md"));
    assert_eq!(list[3]["ref"], json!("ref/books/deep_work.md"));
    assert_eq!(list[3]["task"]["title"], json!("Two · 9 pp"));
    assert_eq!(plan["warnings"], json!([]));
}

#[test]
fn daily_refs_follow_one_relation_or_dependency_each_way() {
    let stems = [
        "links", "from", "needs", "blocks", "stale", "stalled", "mention",
        "far", "two", "one",
    ];
    let day = "## Pomodoros\n\n\
        - [ ] () — BUILD\n\
        \t- [[w#^work]]\n\
        \t- [[w#^asked]]\n\
        \t- [[w#^hop]]\n";
    let work = "- [/] #task Work ^work\n\
        \t- ⛓️ **DEPENDS ON:** [[r#^ref-needs]]\n\
        \t- 🧱 **BLOCKS:** [[r#^ref-blocks]] • [[r#^ref-stalled]]\n\
        \t- 🪢 **LINKS:** duplicate of [[r#^ref-links]]\n\
        \t- 🪢 **LINKED FROM:** [[r#^ref-from]] • [[r#^ref-mention]] (💬 mentions) • [[r#^ref-stale]] (closed after)\n\
        - [x] #task Asked ^asked\n\
        \t- 🪢 **LINKED FROM:** [[r#^ref-two]] (closed after) • [[r#^ref-one]] (closed after)\n\
        - [ ] #task Hop ^hop\n\
        \t- 🪢 **LINKS:** [[#^middle]]\n\
        - [ ] #task Middle ^middle\n\
        \t- 🪢 **LINKS:** [[r#^ref-far]]\n";
    let reports: String = stems
        .iter()
        .map(|stem| {
            let child = match *stem {
                "from" => "\t- 🪢 **LINKS:** [[w#^work]]\n",
                "blocks" => "\t- ⛓️ **DEPENDS ON:** [[w#^work]]\n",
                // The task moved on, but the generated line did not.
                "stale" => "\t- 🪢 **LINKS:** closed after [[w#^hop2]]\n",
                "mention" => "\t- about [[w#^work]]\n",
                "two" | "one" => {
                    "\t- 🪢 **LINKS:** closed after [[w#^asked]]\n"
                }
                _ => "",
            };
            format!("{}{child}", reading(stem))
        })
        .collect();
    let fixture =
        Fixture::new(Some(day), &stems, &[("w.md", work), ("r.md", &reports)]);
    let plan = fixture.plan();
    assert_eq!(
        rows(&plan),
        [
            "open relation blocks 4",
            "open relation from 4",
            "open relation links 4",
            "open relation needs 4",
            "open relation one 5",
            "open relation two 5",
        ]
    );
    assert_eq!(plan["warnings"], json!([]));
}

#[test]
fn daily_refs_stay_out_of_every_other_plan_surface() {
    let day = "## Pomodoros\n\n- [ ] () — READ\n\t- [[t#^ref-a]]\n";
    let fixture = Fixture::new(Some(day), &["a"], &[("t.md", &reading("a"))]);
    assert_eq!(rows(&fixture.plan()), ["open reading_task a 4"]);
    for args in [
        &["capture-pomodoros", "--tasks", "-f", "json"][..],
        &["capture", "-d", "-n", "-f", "json", "Buy milk"],
        &["task", "reconcile", "-d", "-f", "json"],
        &["task-status-hooks", "-d", "-f", "json"],
    ] {
        let text = stdout(&fixture.run(args));
        assert!(text.contains("\"plan_budget\"") || args[0] == "capture");
        for field in ["daily_refs", "day_timezone"] {
            assert!(!text.contains(field), "{args:?} has {field}:\n{text}");
        }
    }
    let human = stdout(&fixture.run(&["plan"]));
    for field in ["daily_refs", "day_timezone", "Daily"] {
        assert!(!human.contains(field), "human plan has {field}:\n{human}");
    }
}
