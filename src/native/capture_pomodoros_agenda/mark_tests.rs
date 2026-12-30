//! Task marks in the agenda payload: which rows wear them, and what they cost.

use std::path::Path;

use chrono::TimeZone;
use serde_json::{json, Value};

use super::{
    super::capture_pomodoros::{scan, PomodoroState},
    super::config,
    tests::{write_file, TempDir},
    *,
};

const CONFIG: &str = "agents:
  writer: athena
  machines:
    - name: athena
      label: home server
      color: blue
";

struct Built {
    items: Vec<AgendaItem>,
    task_reads: usize,
    agent_reads: Vec<PathBuf>,
    clock_reads: Vec<PathBuf>,
}

/// The items of a day whose one open Pomodoro has `links`, over a vault of
/// `notes`.
fn build(notes: &[(&str, &str)], links: &str) -> Built {
    let temp = TempDir::new("bob-cli-agenda-marks");
    let vault = temp.path();
    write_file(
        &vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{"globalFilter":"#task"}"##,
    );
    for (path, text) in notes {
        write_file(&vault.join(path), text);
    }
    let day = format!("## Pomodoros\n- [ ] (0900-0930) — FIX\n{links}");
    let day_path = vault.join("2026/20261229.md");
    let entries: Vec<_> = scan(&day)
        .entries
        .into_iter()
        .filter(|entry| entry.state == PomodoroState::Open)
        .collect();
    let agents = config::parse_agents_config(CONFIG, Path::new("config.yml"))
        .expect("config");
    let now = Tz::UTC.with_ymd_and_hms(2026, 12, 29, 9, 10, 0).unwrap();
    let mut notes =
        AgendaNotes::with_agents(vault, &day_path, &day, now, &agents);
    let date = agenda_date(&day_path);
    let items = agenda_entries(
        &mut notes, &day, &entries, None, date, &day_path, None, false,
    )
    .remove(0)
    .items;
    let agent_reads = notes.agent_reads.borrow().clone();
    let clock_reads = notes.clock_reads.borrow().clone();
    Built {
        items,
        task_reads: notes.reads,
        agent_reads,
        clock_reads,
    }
}

fn agent(state: &str) -> String {
    format!("---\nagent: a\nrun: r\norigin: dispatch\nstate: {state}\nevidence: 1\n---\n")
}

fn kinds(marks: &[Mark]) -> Vec<Value> {
    marks
        .iter()
        .map(|mark| serde_json::to_value(mark).unwrap()["kind"].clone())
        .collect()
}

#[test]
fn an_agent_link_leaves_the_title_and_becomes_a_mark() {
    let review = agent("review");
    let note =
        "- [/] #task Café ☕ TODO: naïve [[agents/2026/a|🤖 a]] plan ^t\n";
    let built = build(
        &[("t.md", note), ("agents/2026/a.md", &review)],
        "\t- [[t#^t]]\n\t- ![[t#^t]]\n",
    );
    for item in &built.items {
        let text = item.text.as_deref().unwrap();
        assert_eq!(text, "Café ☕ TODO: naïve plan");
        let mark = &item.todo_marks[0];
        let [from, to] = mark.header_range;
        assert_eq!(&text[from..to], "TODO:");
        let [from, to] = mark.body_ranges[0];
        assert_eq!(&text[from..to], "naïve plan");
        assert_eq!(kinds(&item.marks), ["agent", "todo"]);
        // An older client still finds its pill.
        assert_eq!(item.todo.unwrap().count, 1);
    }
}

#[test]
fn a_subtask_wears_its_own_marks_after_a_clean_title() {
    let running = agent("running");
    let built = build(
        &[
            (
                "t.md",
                concat!(
                    "- [ ] #task Outer #off ^t\n",
                    "\t- [/] #task Ünner [[agents/2026/a|🤖 a]] ^in\n",
                    "\t\t- TODO: its own\n",
                    "\t- [ ] a requirement [[agents/2026/a|🤖 a]]\n",
                    "\t- [x] #task Old [[agents/2026/a|🤖 a]]\n",
                ),
            ),
            ("agents/2026/a.md", &running),
        ],
        "\t- [[t#^t]]\n",
    );
    let item = &built.items[0];
    assert_eq!(kinds(&item.marks), ["off_clock"]);
    let rows: Vec<_> = item
        .lines
        .iter()
        .map(|line| (line.text.as_str(), kinds(&line.marks)))
        .collect();
    assert_eq!(
        rows,
        [
            ("Ünner", vec![json!("agent"), json!("todo")]),
            ("TODO: its own", vec![]),
            // Only a title loses the link: elsewhere it is what was written.
            ("[ ] a requirement [[agents/2026/a|🤖 a]]", vec![]),
            ("Old", vec![]),
        ]
    );
}

#[test]
fn an_embedded_task_reads_its_recipe_under_the_real_filter() {
    let note = concat!(
        "- [ ] #task Ship #agent ^t\n",
        "\t- [ ] a requirement\n",
        "\t```sase @athena\n\tGo.\n\t```\n",
        "- [ ] Not a task #agent ^plain\n",
    );
    let built = build(&[("t.md", note)], "\t- ![[t#^t]]\n\t- ![[t#^plain]]\n");
    let marks = serde_json::to_value(&built.items[0].marks).unwrap();
    assert_eq!(
        marks[0]["label"],
        "Armed for SASE dispatch · will run on athena"
    );
    assert!(built.items[1].marks.is_empty());
}

#[test]
fn each_agent_and_clock_note_is_read_once() {
    let review = agent("review");
    let tasks = |links: &str| {
        (0..8)
            .map(|task| {
                format!("- [ ] #task {task} {links} ^t{task}\n\t- a note\n")
            })
            .collect::<String>()
    };
    let shared = tasks("[[agents/2026/a]] [[agents/2026/gone]] [[agents/x/y]]");
    let other = format!("---\nparent: \"[[area]]\"\n---\n{shared}");
    let links: String = ["one", "two"]
        .iter()
        .flat_map(|note| {
            (0..8).map(move |task| format!("\t- [[{note}#^t{task}]]\n"))
        })
        .collect();
    let built = build(
        &[
            ("one.md", &other),
            ("two.md", &other),
            ("area.md", "---\ntype: area\noffclock: true\n---\n"),
            ("agents/2026/a.md", &review),
        ],
        &links,
    );
    assert_eq!(built.items.len(), 16);
    for item in &built.items {
        assert_eq!(kinds(&item.marks), ["agent", "off_clock"]);
    }
    assert_eq!(built.task_reads, 2);
    // The shared agent and the missing one, each tried once. The third link
    // names no agent note, so nothing looks for it.
    assert_eq!(
        built.agent_reads,
        [
            Path::new("agents/2026/a.md"),
            Path::new("agents/2026/gone.md")
        ]
    );
    // The task notes were read already. Only their area was not.
    assert_eq!(built.clock_reads, [Path::new("area.md")]);
}

#[test]
fn rows_without_marks_keep_their_old_bytes() {
    let built = build(
        &[("t.md", "- [ ] #task Plain ^t\n\t- [ ] #task Sub\n")],
        "\t- [[t#^t]]\n\t- [[gone#^t]]\n",
    );
    let json = serde_json::to_string(&built.items).unwrap();
    assert!(!json.contains(r#""marks""#), "{json}");
    assert!(built.agent_reads.is_empty());
}
