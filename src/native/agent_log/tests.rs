use std::path::Path;

use super::*;
use crate::native::note_tasks::{
    self, sase_blocks::SaseBlock, NoteTaskSettings,
};

const FOLDER: &str = "agents";

fn settings() -> NoteTaskSettings {
    note_tasks::read_settings(Path::new("/no-bob-vault"))
}

fn entry(stamp: &str, name: &str, recipe: LogRecipe) -> AgentLogEntry {
    AgentLogEntry {
        stamp: stamp.into(),
        result: RunResult::Done,
        note: format!("agents/2026/{name}"),
        name: name.into(),
        summary: Some("CSV keeps the dates.".into()),
        check: None,
        evidence: Vec::new(),
        mode: None,
        minutes: None,
        progress: None,
        missed: 0,
        recipe,
    }
}

fn block(machine: Option<&str>, text: &str) -> LogRecipe {
    LogRecipe::Block {
        machine: machine.map(str::to_string),
        text: text.into(),
    }
}

fn full_entry() -> AgentLogEntry {
    AgentLogEntry {
        check: Some("Open the two samples in the report.".into()),
        evidence: vec![
            LogEvidence {
                text: "Report".into(),
                url: Some("https://example.org/report".into()),
            },
            LogEvidence {
                text: "src/formats.rs".into(),
                url: None,
            },
        ],
        mode: Some(AgentMode::Research),
        minutes: Some(84),
        ..entry(
            "2026-12-28 13:08",
            "demo-1",
            block(None, "#research_swarm Compare both export formats."),
        )
    }
}

fn saved(machine: Option<&str>, text: &str) -> LoggedBlock {
    LoggedBlock::Saved {
        machine: machine.map(str::to_string),
        text: text.into(),
        revision: payload_revision(text),
    }
}

fn runs(contents: &str) -> Vec<LoggedRun> {
    logged_runs(contents, 0, FOLDER)
}

fn stems(contents: &str) -> Vec<String> {
    runs(contents)
        .iter()
        .map(|run| run.stem().to_string())
        .collect()
}

#[test]
fn an_entry_shows_every_part_it_has() {
    let updated =
        insert_entry("- [/] #task Ship ^ship\n", 0, &full_entry(), FOLDER);
    let updated = insert_entry(
        &updated,
        0,
        &AgentLogEntry {
            result: RunResult::Failed,
            summary: Some("Tests failed\nin phase 2".into()),
            mode: Some(AgentMode::Plan),
            minutes: Some(41),
            progress: Some("2/4".into()),
            missed: 2,
            ..entry("2026-12-28 14:25", "demo-2", block(Some("mac"), "#plan"))
        },
        FOLDER,
    );
    assert_eq!(
        updated,
        concat!(
            "- [/] #task Ship ^ship\n",
            "\t- 🤖 **AGENT LOG**\n",
            "\t\t- *2026-12-28 14:25* — ✕ Failed · [[agents/2026/demo-2|demo-2]] · Tests failed in phase 2\n",
            "\t\t\t- **Run:** Plan · 41m · stopped at 2/4\n",
            "\t\t\t- **Missed:** 2 of your edits\n",
            "\t\t\t```sase @mac\n",
            "\t\t\t#plan\n",
            "\t\t\t```\n",
            "\t\t- *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]] · CSV keeps the dates.\n",
            "\t\t\t- **Check:** Open the two samples in the report.\n",
            "\t\t\t- **Evidence:** [Report ↗](https://example.org/report) · src/formats.rs\n",
            "\t\t\t- **Run:** Research · 1h 24m\n",
            "\t\t\t```sase\n",
            "\t\t\t#research_swarm Compare both export formats.\n",
            "\t\t\t```\n",
        )
    );
    assert_eq!(
        runs(&updated),
        [
            LoggedRun {
                line: 2,
                last_line: 7,
                stamp: "2026-12-28 14:25".into(),
                result: RunResult::Failed,
                note: "agents/2026/demo-2".into(),
                block: saved(Some("mac"), "#plan"),
            },
            LoggedRun {
                line: 8,
                last_line: 14,
                stamp: "2026-12-28 13:08".into(),
                result: RunResult::Done,
                note: "agents/2026/demo-1".into(),
                block: saved(
                    None,
                    "#research_swarm Compare both export formats."
                ),
            },
        ]
    );
}

#[test]
fn a_missing_part_leaves_no_empty_line() {
    let bare = AgentLogEntry {
        summary: None,
        check: Some("  ".into()),
        ..entry("2026-12-28 13:08", "demo-1", LogRecipe::None)
    };
    assert_eq!(
        render_entry(&bare, "\t\t", "\t"),
        ["\t\t- *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]]"]
    );
    let not_saved = AgentLogEntry {
        recipe: LogRecipe::NotSaved,
        missed: 1,
        // A run that came back has nothing it stopped at.
        progress: Some("3/4".into()),
        ..bare
    };
    assert_eq!(
        render_entry(&not_saved, "  ", "  ")[1..],
        [
            "    - **Missed:** 1 of your edits",
            "    - Recipe not saved"
        ]
    );
}

#[test]
fn every_rendered_entry_reads_back() {
    let recipes = [
        LogRecipe::None,
        LogRecipe::NotSaved,
        block(None, "#plan"),
        block(Some("apollo"), ""),
        block(Some("apollo"), "one\n\n  two  \n\tthree\n"),
        block(None, "```sh\nls\n```\n````\ntail"),
        block(None, "- [ ] #task Not a task ^fake\n[[agents/2026/x|🤖 x]]"),
        block(None, "- 🤖 **AGENT LOG**\n\t- *2026-12-28 10:00* — ✓ Done · [[agents/2026/y|y]]"),
        block(None, &"long line\n".repeat(400)),
    ];
    for owner in ["- [/] #task Ship ^ship\n", "- [/] #task Ship ^ship"] {
        for note in ["", "  - a note\n", "\t- a note\n", "    - a note\n"] {
            for ending in ["\n", "\r\n"] {
                for (result, recipe) in RunResult::ALL
                    .into_iter()
                    .flat_map(|result| recipes.iter().map(move |r| (result, r)))
                {
                    let start = if note.is_empty() {
                        owner.to_string()
                    } else {
                        format!("{}\n{note}", owner.trim_end())
                    }
                    .replace('\n', ending);
                    let logged = AgentLogEntry {
                        result,
                        recipe: recipe.clone(),
                        ..full_entry()
                    };
                    let updated = insert_entry(&start, 0, &logged, FOLDER);
                    let found = runs(&updated);
                    assert_eq!(found.len(), 1, "{updated:?}");
                    assert_eq!(found[0].stamp, logged.stamp);
                    assert_eq!(found[0].result, result);
                    assert_eq!(found[0].note, logged.note);
                    let expected = match recipe {
                        LogRecipe::None => LoggedBlock::None,
                        LogRecipe::NotSaved => LoggedBlock::NotSaved,
                        // A block's text has the line endings of its note.
                        LogRecipe::Block { machine, text } => saved(
                            machine.as_deref(),
                            &if updated.contains("\r\n") {
                                text.replace('\n', "\r\n")
                            } else {
                                text.clone()
                            },
                        ),
                    };
                    assert_eq!(found[0].block, expected, "{updated:?}");
                    assert_eq!(
                        updated.ends_with('\n'),
                        start.ends_with('\n'),
                        "{updated:?}"
                    );
                    if start.contains("\r\n") {
                        assert_eq!(
                            updated.matches('\n').count(),
                            updated.matches("\r\n").count(),
                            "{updated:?}"
                        );
                    }
                    assert_eq!(
                        insert_entry(&updated, 0, &logged, FOLDER),
                        updated,
                        "a repeat adds nothing"
                    );
                }
            }
        }
    }
}

#[test]
fn a_logged_block_is_never_the_recipe_of_the_task() {
    let own =
        "- [/] #task Ship #agent ^ship\n\t```sase\n\tThe next draft\n\t```\n";
    let bare = "- [/] #task Ship #agent ^ship\n";
    let trap = block(
        None,
        "- [ ] #task Trap #agent TODO: this ^trap\n- [ ] trap\n[[work#^ship]]",
    );
    for contents in [own, bare] {
        let before = note_tasks::scan(contents, &settings());
        let mut updated = contents.to_string();
        for (minute, name) in [("13:08", "demo-1"), ("14:25", "demo-2")] {
            let logged =
                entry(&format!("2026-12-28 {minute}"), name, trap.clone());
            updated = insert_entry(&updated, 0, &logged, FOLDER);
        }
        assert_eq!(runs(&updated).len(), 2);
        let after = note_tasks::scan(&updated, &settings());
        assert_eq!(after.tasks().len(), 1);
        match (before.sase_block(0), after.sase_block(0)) {
            (SaseBlock::Absent, SaseBlock::Absent) => {}
            (
                SaseBlock::Present { revision: old, .. },
                SaseBlock::Present { revision: new, .. },
            ) => assert_eq!(old, new),
            other => panic!("the recipe changed: {other:?}"),
        }
    }
}

#[test]
fn a_line_that_is_no_entry_is_skipped_and_stays() {
    let contents = concat!(
        "- [/] #task Ship ^ship\n",
        "\t- 🤖 **AGENT LOG**\n",
        "\t\t- tried this by hand first\n",
        "\t\t- *2026-12-28 12:00* — ✓ Done · [[work#^other|demo-9]]\n",
        "\t\t- *2026-12-28* — ✓ Done · [[agents/2026/demo-9|demo-9]]\n",
        "\t\t- _2026-12-28 12:00_ — ✓ Done · [[agents/2026/demo-9|demo-9]]\n",
        "\t\t- *2026-12-28 12:00* — Done · [[agents/2026/demo-9|demo-9]]\n",
        "\t\t- *2026-12-28 12:00* — ✓ Done · see [[agents/2026/demo-9|demo-9]]\n",
        "\t\t- *2026-12-28 12:00* — ✓ Done · [[agents/2026/demo-9|demo-9]] and more\n",
        "\t\t- *2026-12-28 11:00* — ✓ Done · [[agents/2026/demo-1|demo-1]]\n",
        "\t\t\t- *2026-12-28 10:00* — ✓ Done · [[agents/2026/demo-8|demo-8]]\n",
        "\t\t\t- a remark of mine\n",
        "\t\t- more by hand\n",
        "\t- *2026-12-28 09:00* — ✓ Done · [[agents/2026/demo-7|demo-7]]\n",
    );
    assert_eq!(stems(contents), ["demo-1"]);
    let newer = entry("2026-12-28 13:08", "demo-2", LogRecipe::None);
    let older = entry("2026-12-28 08:00", "demo-0", LogRecipe::None);
    let updated = insert_entry(contents, 0, &newer, FOLDER);
    let updated = insert_entry(&updated, 0, &older, FOLDER);
    assert_eq!(stems(&updated), ["demo-2", "demo-1", "demo-0"]);
    let kept: String = updated
        .split_inclusive('\n')
        .filter(|line| !line.contains("demo-2") && !line.contains("demo-0"))
        .collect();
    assert_eq!(kept, contents);
}

#[test]
fn entries_go_newest_first_whatever_the_order_of_writing() {
    let mut contents = concat!(
        "- [/] #task Ship ^ship\n",
        "  - a note\n",
        "  - 🛠️ **WORK LOG**\n",
        "    - *2026-12-28 09:00* — Started\n",
        "\n",
        "- [ ] #task Next ^next\n",
    )
    .to_string();
    for (stamp, name) in [
        ("2026-12-28 13:08", "b"),
        ("2026-12-28 11:00", "a"),
        ("2026-12-28 14:25", "c"),
        ("2026-12-28 13:08", "b2"),
    ] {
        let logged = entry(stamp, name, block(None, "#plan"));
        contents = insert_entry(&contents, 0, &logged, FOLDER);
    }
    assert_eq!(stems(&contents), ["c", "b2", "b", "a"]);
    assert_eq!(contents.matches("AGENT LOG").count(), 1);
    assert!(contents.contains("Started\n  - 🤖 **AGENT LOG**\n    - *"));
    assert!(contents.ends_with("    ```\n\n- [ ] #task Next ^next\n"));
}

#[test]
fn an_open_fence_swallows_no_entry() {
    let open = "- [/] #task Ship ^ship\n\t```sase\n\thalf a recipe\n";
    let first = entry("2026-12-28 13:08", "demo-1", LogRecipe::None);
    let updated = insert_entry(open, 0, &first, FOLDER);
    assert_eq!(stems(&updated), ["demo-1"]);
    assert!(updated.ends_with("\t```sase\n\thalf a recipe\n"));

    let damaged = concat!(
        "- [/] #task Ship ^ship\n",
        "\t- 🤖 **AGENT LOG**\n",
        "\t\t- *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]]\n",
        "\t\t\t```sase\n",
        "\t\t\thalf a recipe\n",
    );
    assert_eq!(runs(damaged)[0].block, LoggedBlock::None);
    let older = entry("2026-12-28 08:00", "demo-0", LogRecipe::None);
    let updated = insert_entry(damaged, 0, &older, FOLDER);
    assert_eq!(stems(&updated).len(), 2);
}

#[test]
fn two_agent_logs_of_one_task_both_count() {
    let contents = concat!(
        "- [/] #task Ship ^ship\n",
        "\t- 🤖 **AGENT LOG**\n",
        "\t\t- *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]]\n",
        "\t- **Agent log:**\n",
        "\t\t- *2026-12-27 13:08* — ✓ Done · [[agents/2026/demo-0|demo-0]]\n",
    );
    assert_eq!(stems(contents), ["demo-1", "demo-0"]);
    let again = entry("2026-12-28 15:00", "demo-0", LogRecipe::None);
    assert_eq!(insert_entry(contents, 0, &again, FOLDER), contents);
}

#[test]
fn a_url_cannot_end_its_link_early() {
    let item = LogEvidence {
        text: "Page".into(),
        url: Some("https://example.org/a_(b) c".into()),
    };
    assert_eq!(
        render_evidence(&item).as_deref(),
        Some("[Page ↗](https://example.org/a_%28b%29%20c)")
    );
}
