//! How capture lists a task sitting in an idea note: under its owner
//! (`docs/idea-notes.md`).

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Output};

const OWNER: &str = "---\ntype: \"[[project]]\"\nparent: \"[[area]]\"\n\
    status: wip\nidea_note: \"[[sase_ideas]]\"\n---\n\n\
    ## Tasks\n\n- [ ] #task Live work ^live\n- [/] #task Started ^started\n";
const IDEAS: &str = "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n\
    ---\n\n## Tasks\n\n- [ ] #task Loose idea ^loose\n\n### P1\n\n\
    - [ ] #task Wash the car ^wash-car\n  - **PLAN**\n    - rinse first\n\
    - [ ] #task No name yet\n- [/] #task Paint the fence ^fence\n\
    - [x] #task Old idea ^old [completion:: 2026-11-20]\n";
/// Sorts between the two notes of the pair.
const BETWEEN: &str = "---\ntype: \"[[project]]\"\nparent: \"[[area]]\"\n\
    status: wip\n---\n\n## Tasks\n\n- [ ] #task Other work ^other\n\
    - [/] #task Other start ^other-start\n";

struct Fixture {
    temp: TempDir,
    vault: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        Self::with(OWNER, IDEAS)
    }

    fn with(owner: &str, ideas: &str) -> Self {
        let temp = TempDir::new("bob-cli-idea-pickers");
        let vault = temp.path().join("vault");
        write_blocked_tasks_settings(&vault);
        write_file(&vault.join("area.md"), "---\ntype: \"[[area]]\"\n---\n");
        write_file(&vault.join("sase.md"), owner);
        write_file(&vault.join("sase_dev.md"), BETWEEN);
        write_file(&vault.join("sase_ideas.md"), ideas);
        write_file(
            &vault.join("2026/20261125.md"),
            "## Pomodoros\n\n- [ ] () — LATER\n  - [[sase_ideas#^fence]]\n",
        );
        write_file(&temp.path().join("bob.yml"), "{}\n");
        Self { temp, vault }
    }

    fn bob(&self, args: &[&str]) -> Output {
        bob_command()
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_CONFIG_FILE", self.temp.path().join("bob.yml"))
            .env("BOB_DAY_FILE", self.vault.join("2026/20261125.md"))
            .env("BOB_NOW", "2026-11-25 12:03:00")
            .env("NO_COLOR", "1")
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
            .output()
            .expect("run bob")
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.bob(args);
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("JSON")
    }

    fn complete(&self, draft: &str) -> Value {
        self.complete_with(&[], draft)
    }

    fn complete_with(&self, flags: &[&str], draft: &str) -> Value {
        let cursor = draft.len().to_string();
        let base = ["capture-complete", "-f", "json", "--cursor", &cursor];
        self.json(&[&base, flags, &["--", draft]].concat())
    }
}

fn rows(report: &Value) -> &Vec<Value> {
    report["candidates"].as_array().expect("candidates")
}

/// `[what it inserts, where the row says it is, its section]`
fn listed(report: &Value) -> Vec<[String; 3]> {
    rows(report)
        .iter()
        .map(|row| {
            let text =
                |key: &str| row[key].as_str().unwrap_or_default().to_string();
            let place = if row["locator"].is_string() {
                text("locator")
            } else {
                text("route")
            };
            [text("replacement"), place, text("section")]
        })
        .collect()
}

fn row<'a>(report: &'a Value, text: &str) -> &'a Value {
    rows(report)
        .iter()
        .find(|row| row["text"] == text)
        .unwrap_or_else(|| panic!("no row {text:?} in {report}"))
}

const WASH: &str = "Wash the car";

#[test]
fn every_picker_lists_a_parked_task_under_its_owner() {
    let fixture = Fixture::new();
    for (draft, inserts) in [
        ("@sase+", "wash-car"),
        ("@sase:", "wash-car"),
        (":", "@sase:wash-car"),
        ("+", "@sase+wash-car"),
        ("Order wax @dev &", "&sase:wash-car"),
        ("Order wax @dev *", "*sase:wash-car"),
        ("Order wax @dev ~", "~sase:wash-car"),
        ("Order wax @dev ~~", "~~sase:wash-car"),
        ("!", "!sase:wash-car"),
        // A link opens a file, so it names the real note.
        ("See ((", "[[sase_ideas#^wash-car]]"),
    ] {
        let report = fixture.complete(draft);
        let wash = row(&report, WASH);
        assert_eq!(wash["replacement"], inserts, "{draft}");
        assert_eq!(wash["section"], "ideas › P1", "{draft}");
        assert_eq!(row(&report, "Loose idea")["section"], "ideas › Tasks");
        assert_eq!(row(&report, "Live work")["section"], "Tasks", "{draft}");
        for [_, place, _] in listed(&report) {
            assert_ne!(place, "sase_ideas", "{draft}: {report}");
        }
        if wash["note_path"].is_string() {
            assert_eq!(wash["note_path"], "sase_ideas.md", "{draft}");
        }
        // What the picker offers, capture-parse accepts.
        let typed = match draft {
            "@sase+" | "@sase:" => format!("{draft}{inserts}"),
            _ => {
                let keep = draft.rfind(' ').map_or(0, |space| space + 1);
                format!("{}{inserts}", &draft[..keep])
            }
        };
        let parsed =
            fixture.json(&["capture-parse", "-f", "json", "--", &typed]);
        assert_eq!(parsed["diagnostics"], json!([]), "{typed}");
    }
}

#[test]
fn the_active_picker_finds_a_parked_tasks_pomodoro() {
    let fixture = Fixture::new();
    let report = fixture.complete("^");
    assert_eq!(
        listed(&report),
        [
            // Today's ledger links it, so it leads.
            ["sase:fence", "sase", "ideas › P1"],
            ["sase:started", "sase", "Tasks"],
            ["sase_dev:other-start", "sase_dev", "Tasks"],
        ]
    );
    assert_eq!(rows(&report)[0]["pomodoro"]["name"], "LATER");
    let link = fixture.complete(":");
    assert_eq!(rows(&link)[0]["replacement"], "@sase:fence");
    assert_eq!(rows(&link)[0]["group"], "queued");
}

#[test]
fn parked_rows_follow_their_owners_rows() {
    let fixture = Fixture::new();
    let order = |draft: &str| {
        listed(&fixture.complete(draft))
            .into_iter()
            .map(|[_, place, section]| format!("{place} {section}"))
            .collect::<Vec<_>>()
    };
    let note_rows = [
        "sase Tasks",
        "sase ideas › Tasks",
        "sase ideas › P1",
        "sase ideas › P1",
        "sase_dev Tasks",
    ];
    for draft in [":", "+"] {
        // The queued row and the two started rows come first.
        assert_eq!(order(draft)[3..], note_rows, "{draft}");
    }
    for draft in ["Wax @dev &", "Wax @dev ~", "See (("] {
        let listed = order(draft);
        assert_eq!(
            listed[..3],
            ["sase Tasks", "sase ideas › P1", "sase_dev Tasks"],
            "{draft}"
        );
        assert_eq!(listed[3..8], note_rows, "{draft}");
    }
    assert_eq!(
        order("@sase+"),
        [
            "sase Tasks",
            "sase Tasks",
            "sase ideas › Tasks",
            "sase ideas › P1",
            "sase ideas › P1",
        ]
    );
}

#[test]
fn a_query_ranks_both_notes_together() {
    let fixture = Fixture::new();
    for draft in ["@sase+wash", "@sase:wash", ":wash", "Wax @dev &wash"] {
        assert_eq!(rows(&fixture.complete(draft)).len(), 1, "{draft}");
    }
    // The section answers a query too, so `ideas` narrows to parked tasks.
    for [_, place, section] in listed(&fixture.complete(":ideas")) {
        assert_eq!(place, "sase");
        assert!(section.starts_with("ideas"), "{section}");
    }
    // A better match in the idea note leads the owner's weaker one.
    let owner = OWNER.replace("Live work", "Rewash work");
    let report = Fixture::with(&owner, IDEAS).complete("@sase+wash");
    assert_eq!(rows(&report)[0]["text"], WASH);
    assert_eq!(rows(&report)[1]["text"], "Rewash work");
}

#[test]
fn a_parked_task_is_a_task_of_the_same_note() {
    let fixture = Fixture::new();
    let report = fixture.complete("@sase+wash-car &");
    let wash = row(&report, WASH);
    assert_eq!(wash["disabled_reason"], "the dependent task itself");
    assert_eq!(wash["replacement"], "");
    for text in ["Live work", "Loose idea"] {
        assert_eq!(row(&report, text)["group"], "in_this_note", "{text}");
    }
    assert_eq!(row(&report, "Other work")["group"], "open");

    let typed = fixture.complete("Wax @dev &sase:wash-car &");
    assert_eq!(row(&typed, WASH)["already_dependency"], true);
    let complete = fixture.complete("!sase:wash-car\n\n!");
    assert_eq!(row(&complete, WASH)["already_selected"], true);

    // The idea note's tasks are the project's residents.
    write_file(
        &fixture.vault.join("sase.md"),
        &format!("{OWNER}- [ ] #task Ship it ^prj\n"),
    );
    let report = fixture.complete("@sase+ &sase:wash-car");
    assert!(report["candidates"].is_array());
    let blocked = fixture.complete("Wax @sase *");
    assert_eq!(
        row(&blocked, "Ship it")["disabled_reason"],
        "a project cannot depend on its own resident"
    );
}

#[test]
fn go_to_opens_the_real_note() {
    let fixture = Fixture::new();
    let real = fixture.vault.join("sase_ideas.md");
    let open = fixture.complete_with(&["--goto", "tasks"], "wash");
    let closed =
        fixture.complete_with(&["--goto", "tasks", "--closed-tasks"], "old");
    for (report, text, section) in [
        (&open, WASH, "ideas › P1"),
        (&closed, "Old idea ^old", "ideas › P1"),
    ] {
        let found = row(report, text);
        assert_eq!(found["route"], "sase", "{report}");
        assert_eq!(found["section"], section);
        assert_eq!(found["note_path"], "sase_ideas.md");
        assert_eq!(found["target"], real.display().to_string());
    }

    let goto = |draft: &str| {
        fixture.json(&["capture-parse", "-f", "json", "--", draft])["goto"]
            .clone()
    };
    let found = goto("@sase^wash-car");
    assert_eq!(found["status"], "found");
    assert_eq!(found["note_path"], "sase_ideas.md");
    assert_eq!(found["target"], real.display().to_string());
    assert_eq!(found["landing"]["section"], "ideas › P1");
    for draft in ["@sase^wash-cat", "@sase_dev^wash-car"] {
        let suggested = goto(draft);
        assert_eq!(suggested["status"], "missing_block_id", "{draft}");
        let first = &suggested["suggestions"][0];
        assert_eq!(first["draft"], "@sase^wash-car", "{draft}");
        assert_eq!(first["note_path"], "sase_ideas.md", "{draft}");
    }
    let browse = fixture.complete("@sase^");
    let ids = browse["block_id"]["goto"]["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            format!("{} {}", row["block_id"], row["section"]).replace('"', "")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "live Tasks",
            "started Tasks",
            "loose ideas › Tasks",
            "wash-car ideas › P1",
            "fence ideas › P1",
        ]
    );
}

#[test]
fn drawers_come_from_the_note_that_has_the_task() {
    let fixture = Fixture::new();
    let report = fixture.complete("@sase+wash-car#");
    assert_eq!(rows(&report)[0]["title"], "PLAN", "{report}");
    assert_eq!(report["target"]["text"], WASH);

    let tasks = fixture.json(&["capture-tasks", "-r", "sase", "-f", "json"]);
    assert_eq!(tasks["relative_target"], "sase.md");
    let listed = tasks["tasks"].as_array().expect("tasks");
    let sections = listed.iter().map(|task| &task["section"]);
    assert_eq!(
        sections.collect::<Vec<_>>(),
        [
            "Tasks",
            "Tasks",
            "ideas › Tasks",
            "ideas › P1",
            "ideas › P1",
            "ideas › P1"
        ]
    );
    assert!(listed[0].get("note_path").is_none());
    let wash = &listed[3];
    assert_eq!(wash["note_path"], "sase_ideas.md");
    let task_ref = wash["ref"].as_str().expect("ref");
    for pick in [["-i", "wash-car"], ["-t", task_ref]] {
        let args = ["capture-drawers", "-r", "sase", "-f", "json"];
        let drawers = fixture.json(&[&args[..], &pick].concat());
        assert_eq!(drawers["drawers"][0]["title"], "PLAN", "{pick:?}");
    }
}

fn unnamed_ref(fixture: &Fixture) -> String {
    row(&fixture.complete(":"), "No name yet")["ref"]
        .as_str()
        .expect("ref")
        .to_string()
}

#[test]
fn a_new_id_goes_to_the_parked_task_and_comes_back_with_its_owner() {
    for place in [["--route", "sase"], ["--note-path", "sase_ideas.md"]] {
        let fixture = Fixture::new();
        let task_ref = unnamed_ref(&fixture);
        let base = ["capture-task-id", "-f", "json", "--task-ref", &task_ref];
        let report = fixture
            .json(&[&base[..], &place, &["--block-id", "named"]].concat());
        for (key, value) in [
            ("relative_target", "sase_ideas.md"),
            ("dependency_replacement", "&sase:named"),
            ("blocked_task_replacement", "*sase:named"),
            ("complete_replacement", "!sase:named"),
            ("relation_to_replacement", "~sase:named"),
            ("relation_from_replacement", "~~sase:named"),
            ("wikilink_replacement", "[[sase_ideas#^named]]"),
        ] {
            assert_eq!(report[key], value, "{place:?}");
        }
        if place[0] == "--route" {
            assert_eq!(report["parent_replacement"], "@sase+named");
        }
        let ideas = fs::read_to_string(fixture.vault.join("sase_ideas.md"));
        assert!(ideas.unwrap().contains("No name yet ^named"));
        let owner = fs::read_to_string(fixture.vault.join("sase.md"));
        assert_eq!(owner.unwrap(), OWNER);
    }

    // `@sase+live` is already the owner's task.
    let fixture = Fixture::new();
    let output = fixture.bob(&[
        "capture-task-id",
        "--route",
        "sase",
        "--task-ref",
        &unnamed_ref(&fixture),
        "--block-id",
        "live",
    ]);
    assert!(!output.status.success());
    assert!(
        format_output(&output).contains("^live already exists in sase.md"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn capture_takes_the_ref_that_capture_tasks_gave() {
    let fixture = Fixture::new();
    let report = fixture.json(&[
        "capture",
        "-f",
        "json",
        "--route",
        "sase",
        "--task-ref",
        &unnamed_ref(&fixture),
        "--",
        "Use the good sponge",
    ]);
    assert_eq!(report["relative_target"], "sase_ideas.md");
    let ideas = fs::read_to_string(fixture.vault.join("sase_ideas.md"));
    assert!(ideas.unwrap().contains("Use the good sponge"));
}

#[test]
fn transfers_and_merges_keep_parked_rows() {
    let fixture = Fixture::new();
    for (draft, offered) in [
        ("@sase+ > @sase_dev", false),
        ("@sase_dev+other > @sase+", true),
        ("@sase_dev+other > +", true),
        ("Wax @sase_dev < @sase+", true),
        ("Wax @sase_dev < +", true),
    ] {
        let cursor = if offered { draft.len() } else { "@sase+".len() };
        let report = fixture.json(&[
            "capture-complete",
            "-f",
            "json",
            "--cursor",
            &cursor.to_string(),
            "--",
            draft,
        ]);
        let wash = row(&report, WASH);
        assert!(wash["disabled_reason"].is_null(), "{draft}");
        if draft.contains("other > ") {
            let text = wash["consequence"].as_str().expect("consequence");
            assert!(text.contains("[[sase_ideas#^wash-car]]"), "{text}");
        }
        // A picked row is not offered again, whichever name was typed.
        if draft.ends_with('+') && draft.contains('<') {
            for named in ["sase", "sase_ideas"] {
                let again =
                    draft.replace("< ", &format!("< @{named}+wash-car "));
                let report = fixture.complete(&again);
                assert!(
                    rows(&report).iter().all(|row| row["text"] != WASH),
                    "{again}"
                );
            }
        }
    }
}

#[test]
fn relation_menus_read_the_parked_task() {
    let fixture = Fixture::new();
    for name in ["sase", "sase_ideas"] {
        let draft = format!("@sase_dev+other ~~{name}:wash-car|cancelled by");
        let report = fixture.complete(&draft);
        let source = &report["relation_cancel"]["source"];
        if !source.is_null() {
            assert_eq!(source["path"], "sase_ideas.md", "{draft}");
            assert_eq!(source["text"], WASH, "{draft}");
        }
        let owner = fixture.complete(&format!("@{name}+wash-car &"));
        let owner = &owner["owner"];
        assert_eq!(owner["text"], WASH, "{owner}");
        assert_eq!(owner["note_path"], "sase_ideas.md", "{owner}");
    }
}

#[test]
fn related_tasks_include_parked_ones() {
    let fixture = Fixture::new();
    let report = fixture.json(&[
        "capture-related",
        "-f",
        "json",
        "--draft",
        "--",
        "Wash the car @sase_dev",
    ]);
    let found = &report["items"][0]["matches"][0];
    assert_eq!(found["title"], WASH, "{report}");
    assert_eq!(found["route"], "sase");
    assert_eq!(found["note_path"], "sase_ideas.md");
    assert_eq!(found["replacements"]["parent"], "@sase+wash-car");
    assert_eq!(found["replacements"]["dependency"], "&sase:wash-car");
}

#[test]
fn an_idea_note_is_never_a_destination() {
    let fixture = Fixture::new();
    for draft in ["Milk @", "Milk @sase", "@sase_dev+other > @", "@@sa"] {
        let report = fixture.complete(draft);
        assert!(!rows(&report).is_empty(), "{draft}");
        for row in rows(&report) {
            assert_ne!(row["route"], "sase_ideas", "{draft}");
        }
    }
    let targets = fixture.json(&["capture-targets", "-f", "json"]);
    assert!(!targets.to_string().contains("sase_ideas"), "{targets}");
}

#[test]
fn an_id_in_both_notes_is_shown_but_not_offered() {
    let owner = format!("{OWNER}- [/] #task Another car ^fence\n");
    let fixture = Fixture::with(&owner, IDEAS);
    let reason = "^fence is in both sase.md and sase_ideas.md; rename one \
                  of them";
    for draft in ["@sase+", "@sase:", ":", "+", "^", "!", "Wax @dev &"] {
        let report = fixture.complete(draft);
        let owners = row(&report, "Another car");
        assert_eq!(owners["replacement"], "", "{draft}");
        assert_eq!(owners["disabled_reason"], reason, "{draft}");
        // The idea note's own name still says which one is meant.
        let parked = row(&report, "Paint the fence");
        let inserts = parked["replacement"].as_str().unwrap();
        if draft.starts_with("@sase") {
            assert_eq!(inserts, "", "{draft}");
            assert_eq!(parked["disabled_reason"], reason, "{draft}");
        } else {
            assert!(inserts.contains("sase_ideas"), "{draft}: {inserts}");
            assert!(parked["disabled_reason"].is_null(), "{draft}");
        }
    }
    let goto =
        fixture.json(&["capture-parse", "-f", "json", "--", "@sase^fence"]);
    assert_eq!(goto["goto"]["status"], "duplicate_block_id");
    assert_eq!(goto["goto"]["hits"].as_array().unwrap().len(), 2);
}

#[test]
fn without_the_owners_key_the_vault_pickers_still_list_the_tasks() {
    let owner = OWNER.replace("idea_note: \"[[sase_ideas]]\"\n", "");
    let fixture = Fixture::with(&owner, IDEAS);
    for (draft, inserts) in [
        (":", "@sase_ideas:wash-car"),
        ("Wax @dev &", "&sase_ideas:wash-car"),
        ("!", "!sase_ideas:wash-car"),
    ] {
        let report = fixture.complete(draft);
        let wash = row(&report, WASH);
        // `@sase:wash-car` would not find it, so the picker does not say so.
        assert_eq!(wash["replacement"], inserts);
        assert_eq!(wash["section"], "ideas › P1");
    }
    assert_eq!(rows(&fixture.complete("@sase+")).len(), 2);
}

#[test]
fn an_idea_note_without_an_owner_lists_as_itself() {
    let ideas = IDEAS.replace("[[sase]]", "[[gone]]");
    let fixture = Fixture::with(OWNER, &ideas);
    let report = fixture.complete("Wax @dev &");
    let wash = row(&report, WASH);
    assert_eq!(wash["locator"], "sase_ideas");
    assert_eq!(wash["section"], "P1");
    assert_eq!(wash["replacement"], "&sase_ideas:wash-car");
}
