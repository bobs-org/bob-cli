//! What `bob capture` says about agents that wait behind another task
//! (`docs/task-relations.md` §24): the row under a new link, tagged sources
//! that are no longer offered, and the agents a completion starts.

use crate::support::*;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    process::{Command, Output},
};

const HOLDS: &str = concat!(
    "  successor_labels: [starts after]\n",
    "  agent_wait_labels: [starts after]\n",
);
const OFFERS: &str = "  successor_labels: [starts after]\n";

/// A parser that an agent has worked on for 12 minutes, a lexer at work, and
/// an untagged post, with `tasks` below them.
const WORK: &str = "\
- [/] #task Fix the parser [[agents/2026/k1|🤖 k1]] [id:: fix] ^fix
- [/] #task Fix the lexer [id:: lex] ^lex
- [ ] #task Write the post [id:: post] ^post
";
const DEMO: &str = "\
- [ ] #task Record the demo #agent [id:: demo] ^demo
  - 🪢 **LINKS:** starts after [[work#^lex]]
";

struct Vault {
    _temp: TempDir,
    root: PathBuf,
    day: PathBuf,
    config: PathBuf,
}

impl Vault {
    fn new(name: &str, relations: &str, tasks: &str) -> Self {
        let temp = TempDir::new(&format!("bob-cli-agent-waits-{name}"));
        let root = temp.path().join("vault");
        write_toggle_task_settings(&root);
        write_file(&root.join("work.md"), &format!("{WORK}{tasks}"));
        write_file(
            &root.join("agents/2026/k1.md"),
            "---\nagent: k1\nrun: run-k1\nstate: running\nstate_since: 2026-11-02T09:18:00Z\nevidence: 0\n---\n",
        );
        let day = root.join("20261102.md");
        write_file(
            &day,
            "## Pomodoros\n- [ ] (**0920-0950**) — BUILD\n  - [[work#^lex]]\n",
        );
        let config = temp.path().join("config.yml");
        write_file(&config, &format!("timezone: UTC\nrelations:\n{relations}"));
        Self {
            _temp: temp,
            root,
            day,
            config,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = bob_command();
        command
            .args(["capture", "-b"])
            .arg(&self.root)
            .args(args)
            .env("BOB_DAY_FILE", &self.day)
            .env("BOB_NOW", "2026-11-02 09:30:00")
            .env("BOB_CONFIG_FILE", &self.config)
            .env("NO_COLOR", "1");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        let output = self.command(args).output().expect("run bob capture");
        assert_success(&output);
        output
    }

    fn preview(&self, draft: &str) -> String {
        stdout(&self.run(&["--dry-run", "--", draft]))
    }

    fn json(&self, draft: &str) -> Value {
        let output = self.run(&["-f", "json", "--dry-run", "--", draft]);
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
    }

    fn write(&self, draft: &str) -> Value {
        let output = self.run(&["-f", "json", "--", draft]);
        serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
    }
}

fn starts(json: &Value) -> Vec<&str> {
    json["agent_starts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|start| start["text"].as_str().expect("title"))
        .collect()
}

#[test]
fn a_new_link_says_what_the_tagged_task_waits_for() {
    let docs = "- [ ] #task Write the docs #agent [id:: docs] ^docs\n";
    let vault = Vault::new("link", HOLDS, docs);
    let draft = "@work+docs ~work:fix|\"starts after\"";
    let human = vault.preview(draft);
    assert!(
        human.lines().any(|line| {
            line == "    ⧗ Starts after “Fix the parser” lands · running 12m"
        }),
        "{human}"
    );
    assert!(!human.contains("offers source"), "{human}");

    let dry = vault.json(draft);
    let real = vault.write(draft);
    assert_eq!(dry["relation_updates"], real["relation_updates"]);
    let update = &real["relation_updates"][0];
    assert_eq!(update["offer_effect"], "has_agent");
    assert_eq!(
        update["agent_wait"],
        json!({
            "tagged": true,
            "label": "starts after",
            "state": "waiting",
            "reason": "agent_active",
            "locator": "work.md#^fix",
            "title": "Fix the parser",
            "through": [],
            "message": "⧗ Starts after “Fix the parser” lands · running 12m",
        })
    );
    // The parser is parked. That matters to an offer, and this is none.
    let codes = real["warnings"].to_string();
    assert!(!codes.contains("already_released"), "{codes}");
}

#[test]
fn a_task_that_the_draft_creates_waits_too() {
    let draft = "Write the docs #agent @work^docs ~work:fix|\"starts after\"";
    let unmirrored = format!("{HOLDS}  linked_from_lines: false\n");
    for (name, config) in [("new", HOLDS), ("new-plain", &unmirrored)] {
        let vault = Vault::new(name, config, "");
        let json = vault.write(draft);
        let update = &json["relation_updates"][0];
        assert_eq!(update["offer_effect"], "has_agent", "{json}");
        assert_eq!(update["agent_wait"]["tagged"], true, "{json}");
        assert_eq!(
            update["agent_wait"]["message"],
            "⧗ Starts after “Fix the parser” lands · running 12m",
            "{json}"
        );
    }

    // Two links on one new task: each knows about the other.
    let vault = Vault::new("new-two", HOLDS, "");
    let json = vault.json(&format!("{draft} ~work:lex|\"starts after\""));
    let messages: Vec<_> = json["relation_updates"]
        .as_array()
        .expect("updates")
        .iter()
        .map(|update| &update["agent_wait"]["message"])
        .collect();
    assert_eq!(
        messages,
        [
            "⧗ Starts after “Fix the parser” and 1 more land · running 12m",
            "⧗ Starts after “Fix the lexer” and 1 more land · not started",
        ]
    );
}

#[test]
fn an_untagged_task_gets_no_row_unless_the_link_closes_a_loop() {
    let docs = "- [ ] #task Write the docs [id:: docs] ^docs\n";
    let vault = Vault::new("untagged", HOLDS, &format!("{docs}{DEMO}"));
    let draft = "@work+docs ~work:post|\"starts after\"";
    let human = vault.preview(draft);
    assert!(human.contains("🪢 offers source"), "{human}");
    assert!(!human.contains('⧗'), "{human}");
    let update = &vault.json(draft)["relation_updates"][0];
    assert_eq!(update["offer_effect"], "offers");
    assert_eq!(update["agent_wait"]["tagged"], false);
    assert_eq!(
        update["agent_wait"]["message"],
        "🪢 Offers “Write the docs” when “Write the post” is parked or done · a tagged agent waits for “Write the post”"
    );

    // Its warning already says what a parked target means for the offer.
    let parked = vault.json("@work+docs ~work:fix|\"starts after\"");
    let update = &parked["relation_updates"][0];
    assert_eq!(update["offer_effect"], "already_parked");
    assert!(update["agent_wait"].get("message").is_none(), "{update}");
    assert!(parked["warnings"].to_string().contains("already_released"));

    let human = vault.preview("@work+lex ~work:demo|\"starts after\"");
    assert!(
        human.contains(
            "    ⚠ “Record the demo” already waits for “Fix the lexer” · neither would start"
        ),
        "{human}"
    );
}

#[test]
fn a_completion_names_the_agents_it_starts() {
    let vault = Vault::new("done", HOLDS, DEMO);
    let human = vault.preview("!work:lex");
    let done = human
        .lines()
        .find(|line| line.contains("Fix the lexer") && line.contains("[x]"))
        .unwrap_or_else(|| panic!("no Done line: {human}"));
    assert!(done.ends_with(" · starts 1 agent"), "{done}");
    // Bob does not offer what starts by itself.
    assert!(
        human.contains(
            "🪢 “Record the demo” has an agent · it starts when “Fix the lexer” lands"
        ),
        "{human}"
    );

    let dry = vault.json("!work:lex");
    let real = vault.write("!work:lex");
    let after = json!([{
        "note_path": "work.md",
        "block_id": "lex",
        "text": "Fix the lexer",
    }]);
    assert_eq!(
        real["agent_starts"],
        json!([{
            "note_path": "work.md",
            "block_id": "demo",
            "line": 4,
            "text": "Record the demo",
            "after": after,
        }])
    );
    assert_eq!(dry["agent_starts"], real["agent_starts"]);
    let held = &real["task_complete"]["relation_held"][0];
    assert_eq!(held["reason"], "has_agent");
    assert_eq!(held["starts_after"], after[0]);
    assert_eq!(
        held["message"],
        "“Record the demo” has an agent · it starts when “Fix the lexer” lands"
    );
    assert_eq!(real["pull_in"]["offer_count"], 0);
}

/// Which agents a finished lexer starts, by what else is on their task.
#[test]
fn only_an_agent_that_nothing_else_holds_starts() {
    let link = "  - 🪢 **LINKS:** starts after [[work#^lex]]";
    let demo = |line: &str, links: &str| format!("- {line} ^demo\n{links}\n");
    let tagged = "[ ] #task Record the demo #agent";
    let none: &[&str] = &[];
    let one: &[&str] = &["Record the demo"];
    for (name, tasks, expected) in [
        ("free", demo(tagged, link), one),
        (
            "two",
            format!("{DEMO}- [ ] #task Cut the clip #agent ^clip\n{link}\n"),
            &["Record the demo", "Cut the clip"][..],
        ),
        (
            "other",
            demo(tagged, &format!("{link} • starts after [[work#^fix]]")),
            none,
        ),
        ("untagged", demo("[ ] #task Record the demo", link), none),
        (
            "blocked",
            demo("[?] #task Record the demo #agent", link),
            none,
        ),
        // The completion unblocks it as well.
        (
            "unblocked",
            demo("[?] #task Record the demo #agent [dependsOn:: lex]", link),
            one,
        ),
        // An unfinished point holds nothing. Dispatch tells the agent of it.
        (
            "todo",
            demo(tagged, &format!("{link}\n  - TODO: a host")),
            one,
        ),
        // Dispatch starts an agent for a task in progress too.
        (
            "started",
            demo("[/] #task Record the demo #agent", link),
            one,
        ),
        (
            "closed",
            demo("[x] #task Record the demo #agent", link),
            none,
        ),
        (
            "plain",
            demo(tagged, "  - a note about [[work#^lex]]"),
            none,
        ),
    ] {
        let vault = Vault::new(name, HOLDS, &tasks);
        let json = vault.json("!work:lex");
        assert_eq!(starts(&json), expected, "{name}: {json}");
        let human = vault.preview("!work:lex");
        let suffix = match expected.len() {
            0 => None,
            1 => Some(" · starts 1 agent"),
            _ => Some(" · starts 2 agents"),
        };
        match suffix {
            Some(suffix) => assert!(human.contains(suffix), "{name}: {human}"),
            None => assert!(!human.contains(" · starts "), "{name}: {human}"),
        }
    }
}

#[test]
fn every_way_to_complete_the_target_names_the_agent() {
    let complete = format!("{HOLDS}  complete_labels: [implemented by]\n");
    for (name, draft, line) in [
        ("close", "x!1", "Fix the lexer"),
        (
            "label",
            "@work+lex ~work:post|\"implemented by\"",
            "✓ would complete “Fix the lexer”",
        ),
    ] {
        let vault = Vault::new(name, &complete, DEMO);
        assert_eq!(starts(&vault.json(draft)), ["Record the demo"], "{name}");
        let human = vault.preview(draft);
        assert_eq!(human.matches("starts 1 agent").count(), 1, "{human}");
        assert!(
            human.lines().any(|row| {
                row.contains(line) && row.ends_with(" · starts 1 agent")
            }),
            "{name}: {human}"
        );
    }

    // A subtask closes with its parent and has no line of its own.
    let vault = Vault::new(
        "embed",
        HOLDS,
        "\
- [/] #task Ship the compiler [id:: ship] ^ship
  - ![[work#^sub]]
- [/] #task Ship the linker [id:: sub] ^sub
- [ ] #task Record the demo #agent [id:: demo] ^demo
  - 🪢 **LINKS:** starts after [[work#^sub]]
",
    );
    assert_eq!(starts(&vault.json("!work:ship")), ["Record the demo"]);
    let human = vault.preview("!work:ship");
    assert!(
        human.lines().any(|line| line == "  ⧗ starts 1 agent"),
        "{human}"
    );
}

/// The link and the completion come from one draft.
#[test]
fn a_draft_can_link_an_agent_and_start_it() {
    let docs = "- [ ] #task Write the docs #agent [id:: docs] ^docs\n";
    let vault = Vault::new("batch", HOLDS, docs);
    let draft = "@work+docs ~work:lex|\"starts after\"\n\n!work:lex";
    let json = vault.json(draft);
    assert_eq!(starts(&json), ["Write the docs"], "{json}");
    assert_eq!(
        json["captures"][0]["relation_updates"][0]["agent_wait"]["message"],
        "⧗ “Fix the lexer” has landed · starts right away",
        "{json}"
    );
}

#[test]
fn a_tagged_task_folds_beside_an_offer() {
    let docs = "\
- [ ] #task Write the docs [id:: docs] ^docs
  - 🪢 **LINKS:** starts after [[work#^lex]]
";
    let vault = Vault::new("fold", HOLDS, &format!("{docs}{DEMO}"));
    let json = vault.json("!work:lex");
    let group = &json["pull_in"]["groups"][0];
    assert_eq!(group["folded"]["has_agent"], 1, "{group}");
    assert_eq!(
        group["copy"]["fold"],
        "not offered · “Record the demo” has an agent"
    );
    assert_eq!(json["pull_in"]["offer_count"], 1);
}

/// Without the setting only one thing changes: Bob no longer offers a task
/// that an agent has.
#[test]
fn without_the_setting_nothing_waits() {
    let docs = "- [ ] #task Write the docs #agent [id:: docs] ^docs\n";
    let vault = Vault::new("off", OFFERS, &format!("{docs}{DEMO}"));
    let json = vault.json("!work:lex");
    assert!(json.get("agent_starts").is_none(), "{json}");
    let held = &json["task_complete"]["relation_held"][0];
    assert_eq!(held["reason"], "has_agent");
    assert_eq!(held["message"], "“Record the demo” already has an agent");
    assert!(held.get("starts_after").is_none(), "{held}");
    let human = vault.preview("!work:lex");
    assert!(!human.contains("starts 1 agent"), "{human}");

    let draft = "@work+docs ~work:post|\"starts after\"";
    let json = vault.json(draft);
    let update = &json["relation_updates"][0];
    assert_eq!(update["offer_effect"], "has_agent");
    assert!(update.get("agent_wait").is_none(), "{update}");
    assert!(!vault.preview(draft).contains('⧗'));
}

#[test]
fn moving_complete_label_starts_agent_only_when_replacement_is_finished() {
    let moving = concat!(
        "  successor_labels: [starts after]\n",
        "  agent_wait_labels: [starts after]\n",
        "  complete_labels:\n",
        "    - {label: implemented by, dependents: move}\n",
        "  cancel_labels:\n",
        "    - {label: superseded by, dependents: move}\n",
    );
    let tasks = format!("- [x] #task Done target ^done\n{DEMO}");

    // C already finished: replacing A with C starts B with A in after[].
    let vault = Vault::new("move-done", moving, &tasks);
    let draft = "@work+lex ~work:done|\"implemented by\"";
    let human = vault.preview(draft);
    assert!(
        human.lines().any(|row| {
            row.contains("✓ would complete “Fix the lexer”")
                && row.ends_with(" · starts 1 agent")
        }),
        "{human}"
    );
    let dry = vault.json(draft);
    let real = vault.write(draft);
    assert_eq!(dry["agent_starts"], real["agent_starts"]);
    assert_eq!(
        real["agent_starts"],
        json!([{
            "note_path": "work.md",
            "block_id": "demo",
            "line": 7,
            "text": "Record the demo",
            "after": [{
                "note_path": "work.md",
                "block_id": "lex",
                "text": "Fix the lexer",
            }],
        }])
    );

    // C still unfinished: replacing A with C leaves B waiting for C.
    let vault = Vault::new("move-open", moving, &tasks);
    let draft = "@work+lex ~work:post|\"implemented by\"";
    assert!(vault.json(draft).get("agent_starts").is_none());
    let human = vault.preview(draft);
    assert!(!human.contains(" · starts "), "{human}");
    assert!(!human.contains("⧗ starts "), "{human}");

    // A moving cancel to finished C reports no start.
    let vault = Vault::new("move-cancel", moving, &tasks);
    let draft = "@work+lex ~work:done|\"superseded by\"";
    assert!(vault.json(draft).get("agent_starts").is_none());
    let human = vault.preview(draft);
    assert!(!human.contains(" · starts "), "{human}");
    assert!(!human.contains("⧗ starts "), "{human}");

    // Two wait links sharing one newly completed task along wait.through
    // list that task once in after[].
    let dedup_tasks = concat!(
        "- [x] #task Done target ^done\n",
        "- [x] #task Old lexer ^old\n",
        "  - 🪢 **LINKS:** implemented by [[work#^lex]]\n",
        "- [ ] #task Record the demo #agent ^demo\n",
        "  - 🪢 **LINKS:** starts after [[work#^old]] • starts after [[work#^lex]]\n",
    );
    let vault = Vault::new("move-dedup", moving, dedup_tasks);
    let json = vault.json("@work+lex ~work:done|\"implemented by\"");
    assert_eq!(
        json["agent_starts"],
        json!([{
            "note_path": "work.md",
            "block_id": "demo",
            "line": 9,
            "text": "Record the demo",
            "after": [{
                "note_path": "work.md",
                "block_id": "lex",
                "text": "Fix the lexer",
            }],
        }])
    );
}
