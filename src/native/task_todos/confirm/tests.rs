use std::{collections::BTreeMap, path::Path};

use serde_json::{json, Value};

use super::*;
use crate::native::{gmail::config::DEFAULT_FOLDER, task_status_hooks};

const ARMING: &str =
    include_str!("../../../../tests/fixtures/task_todos/arming.json");

fn settings() -> NoteTaskSettings {
    let mut settings = task_status_hooks::parse_tasks_settings(
        Path::new("/no-bob-vault"),
        None,
    );
    settings.global_filter = "#task".to_owned();
    settings.gmail_folder = DEFAULT_FOLDER.to_owned();
    settings
}

fn notes(side: &Value) -> BTreeMap<String, String> {
    side.as_object()
        .expect("notes")
        .iter()
        .map(|(path, lines)| {
            let lines = lines.as_array().expect("source lines").iter();
            let text = lines
                .map(|line| format!("{}\n", line.as_str().expect("line")))
                .collect();
            (path.clone(), text)
        })
        .collect()
}

/// Whether the task a target names was armed before, from its original note.
fn was_armed(
    before: &BTreeMap<String, String>,
    at: &Value,
    settings: &NoteTaskSettings,
) -> Option<bool> {
    let contents = &before[at["path"].as_str()?];
    let index = at["line"].as_u64().expect("line") as usize - 1;
    let scan = note_tasks::scan(contents, settings);
    let task = scan.task_at(index).expect("a task line");
    Some(is_armed(contents.lines().nth(index).expect("line"), task))
}

#[test]
fn arming_cases_match_the_fixture() {
    let settings = settings();
    let fixture: Value = serde_json::from_str(ARMING).expect("valid JSON");
    for case in fixture["cases"].as_array().expect("case list") {
        let label = format!("{} {}", case["id"], case["title"]);
        let before = notes(&case["before"]);
        let targets = case["targets"].as_array().expect("targets");
        let mut armed = Vec::new();
        for (path, contents) in notes(&case["after"]) {
            armed.extend(newly_armed_tasks(
                &path,
                &contents,
                &note_tasks::scan(&contents, &settings),
                &settings,
                |task| {
                    let target = targets
                        .iter()
                        .find(|target| {
                            target["after"]["path"] == path.as_str()
                                && target["after"]["line"]
                                    == task.line_index + 1
                        })
                        .unwrap_or_else(|| panic!("{label}: no target"));
                    let was = was_armed(&before, &target["before"], &settings);
                    let origin = match was {
                        Some(armed) => TaskOrigin::Existing {
                            key: target["before"].to_string(),
                            armed,
                            tagged: armed,
                        },
                        None => TaskOrigin::New { name: None },
                    };
                    Some((ArmGesture::Arm, origin))
                },
            ));
        }
        let expect = &case["expect"];
        let tasks: Vec<Value> = armed
            .iter()
            .map(|task| {
                json!({
                    "path": task.path,
                    "line": task.line_index + 1,
                    "count": task.todos.len(),
                })
            })
            .collect();
        assert_eq!(json!(tasks), expect["tasks"], "{label}");
        assert_eq!(armed.len(), expect["armed_count"], "{label}");
        let report = report(armed);
        assert_eq!(report.is_some(), expect["ask"], "{label}");
        if let Some(report) = report {
            assert_eq!(report.total, expect["total"], "{label}");
            assert_eq!(report.armed_count, expect["armed_count"], "{label}");
            assert!(report.tasks.iter().all(|task| task.count > 0), "{label}");
        }
    }
}

/// The report of a write that newly arms every armed task of `work.md`.
fn existing(contents: &str) -> AgentTodoReport {
    report_of("work.md", contents, |task| TaskOrigin::Existing {
        key: format!("work.md#^{}", task.block_id.as_deref().unwrap_or("-")),
        armed: false,
        tagged: false,
    })
}

fn report_of(
    path: &str,
    contents: &str,
    mut origin: impl FnMut(&NoteTask) -> TaskOrigin,
) -> AgentTodoReport {
    let settings = settings();
    let scan = note_tasks::scan(contents, &settings);
    let armed = newly_armed_tasks(path, contents, &scan, &settings, |task| {
        Some((ArmGesture::Arm, origin(task)))
    });
    report(armed).expect("a report")
}

const SHIP: &str = concat!(
    "- [ ] #task Ship #agent [created:: 2026-12-22] ^a\n",
    "\t- TODO: pick a host\n",
);

#[test]
fn a_digest_ignores_what_bob_stamps_and_where_lines_sit() {
    let digest = existing(SHIP).digest;
    assert_eq!(digest.len(), 12);
    assert!(digest.chars().all(|ch| ch.is_ascii_hexdigit()));
    for same in [
        // Moved down by an unrelated edit.
        format!("# Work\n\n- [ ] #task Other ^b\n{SHIP}"),
        // A later minute, a new status, and rolled fields.
        concat!(
            "- [*] #task Ship #agent [p:: 2] [created:: 2026-12-23] ",
            "[scheduled:: 2027-01-02] ^a\n",
            "\t- TODO: pick a host\n",
        )
        .to_owned(),
        // Text of the task that is no TODO.
        format!("{SHIP}\t- a note\n"),
    ] {
        assert_eq!(existing(&same).digest, digest, "{same}");
    }
}

#[test]
fn a_digest_binds_each_task_and_the_whole_text_of_each_todo() {
    let digest = existing(SHIP).digest;
    for changed in [
        SHIP.replace("pick a host", "pick a port"),
        SHIP.replace("TODO:", "TODO(bryan):"),
        SHIP.replace("Ship", "Ship it"),
        SHIP.replace("^a", "^b"),
        format!("{SHIP}\t- TODO: name it\n"),
        // A second armed task without a TODO is still part of the approval.
        format!("{SHIP}- [ ] #task Quiet #agent ^q\n"),
        // The same marker as a requirement.
        SHIP.replace("- TODO", "- [ ] TODO"),
    ] {
        assert_ne!(existing(&changed).digest, digest, "{changed}");
    }
    let elsewhere = report_of("job.md", SHIP, |_| TaskOrigin::Existing {
        key: "work.md#^a".to_owned(),
        armed: false,
        tagged: false,
    });
    assert_ne!(elsewhere.digest, digest);
}

#[test]
fn a_digest_sees_past_the_excerpt() {
    let long = "x".repeat(200);
    let one = existing(&SHIP.replace("a host", &format!("{long} one")));
    let two = existing(&SHIP.replace("a host", &format!("{long} two")));
    assert_eq!(one.total, two.total);
    assert_eq!(one.tasks[0].excerpts, two.tasks[0].excerpts);
    assert_ne!(one.digest, two.digest);
}

#[test]
fn a_new_task_is_bound_by_the_name_its_author_gave_it() {
    let new = |id: &str, name: Option<&str>| {
        report_of("work.md", &SHIP.replace("^a", id), |_| TaskOrigin::New {
            name: name.map(str::to_owned),
        })
        .digest
    };
    // Bob may generate another ID on the next run.
    assert_eq!(new("^ship-1", None), new("^ship-2", None));
    assert_ne!(new("^a", Some("a")), new("^b", Some("b")));
    assert_ne!(new("^a", Some("a")), new("^a", None));
    assert_ne!(new("^a", None), existing(SHIP).digest);
}

#[test]
fn only_the_tasks_that_landed_are_asked_about() {
    let settings = settings();
    let work = format!("- [ ] #task Bystander #agent ^by\n\t- TODO: x\n{SHIP}");
    let notes = BTreeMap::from([
        ("job.md", "- [ ] #task Quiet #agent ^q\n".to_owned()),
        ("work.md", work),
    ]);
    let landed = |path: &str, line_index| Landed {
        path: PathBuf::from(path),
        line_index,
        gesture: ArmGesture::Split,
        origin: TaskOrigin::New { name: None },
    };
    let ask = |landed: Vec<Landed>| {
        let text = |path: &Path| {
            notes.get(path.to_str().expect("path")).map(String::as_str)
        };
        landed_report(landed, text, &settings)
    };
    let report =
        ask(vec![landed("work.md", 2), landed("job.md", 0)]).expect("asks");
    assert_eq!(report.title, "Split into 2 #agent tasks with 1 TODO?");
    assert_eq!(report.tasks.len(), 1);
    assert_eq!(report.tasks[0].block_id.as_deref(), Some("a"));
    assert_eq!(ask(vec![landed("job.md", 0)]), None);
    assert_eq!(ask(vec![landed("gone.md", 0)]), None);
    assert_eq!(ask(Vec::new()), None);
}

#[test]
fn an_existing_task_is_named_by_its_id_or_its_place_among_equals() {
    let settings = settings();
    let text = concat!(
        "- [x] #task Same #agent\n",
        "- [ ] #task Same #agent\n",
        "- [ ] #task Named #agent ^a\n",
        "- a note\n",
    );
    let scan = note_tasks::scan(text, &settings);
    let origin =
        |line| existing_task(Path::new("w/n.md"), text, &scan, line, &settings);
    let of = |line| match origin(line) {
        Some(TaskOrigin::Existing { key, armed, tagged }) => {
            assert!(tagged, "{key}");
            (key, armed)
        }
        other => panic!("{other:?}"),
    };
    let (first, second) = (of(0), of(1));
    assert_eq!(second.0, format!("{}~2", first.0));
    assert_eq!((first.1, second.1), (false, true));
    assert_eq!(of(2), ("w/n.md#^a".to_owned(), true));
    assert_eq!(origin(3), None);
}

#[test]
fn an_approval_answers_for_one_report() {
    let report = existing(SHIP);
    let with = |given: Option<&str>| {
        let mut rerun = RerunLine::new("bob x");
        rerun.text("note");
        Approval::new(given.map(str::to_owned), rerun)
    };
    let confirm = format!("bob x --agent-todos '{}' -- 'note'", report.digest);
    assert_eq!(with(None).preview(report.clone()).confirm, confirm);
    let refused = |given: &str| {
        let given = Some(given).filter(|given| !given.is_empty());
        with(given)
            .refuse(report.clone())
            .map(|(asked, refusal)| (asked.confirm, refusal.code))
    };
    let required = (confirm.clone(), CONFIRMATION_REQUIRED);
    assert_eq!(refused(""), Some(required));
    assert_eq!(refused("0a0a"), Some((confirm, CONFIRMATION_MISMATCH)));
    assert_eq!(refused(&report.digest), None);
}

#[test]
fn a_refusal_leads_with_the_warning_and_its_count() {
    let one = existing(SHIP);
    let two = existing(&format!(
        "{SHIP}\t- TODO: name it\n- [ ] #task Quiet #agent ^q\n"
    ));
    let refused = |report: &AgentTodoReport, given: Option<&str>| {
        let refusal = refusal(report, given, "this capture").expect("refused");
        (refusal.code, refusal.message)
    };
    assert_eq!(
        refused(&one, None),
        (
            CONFIRMATION_REQUIRED,
            "this capture arms #agent on a task with 1 TODO; finish it, or \
             pass --agent-todos with the preview digest"
                .to_owned()
        )
    );
    assert_eq!(
        refused(&two, None).1,
        "this capture arms #agent on 2 tasks with 2 TODOs; finish them, or \
         pass --agent-todos with the preview digest"
    );
    assert_eq!(
        refused(&one, Some(&two.digest)),
        (
            CONFIRMATION_MISMATCH,
            "this capture arms #agent on a task with 1 TODO, and the \
             --agent-todos digest is for something else; review it again"
                .to_owned()
        )
    );
    assert_eq!(refusal(&one, Some(&one.digest), "this capture"), None);
}

#[test]
fn the_card_names_each_task_only_when_there_are_several() {
    let styler = Styler::plain();
    let mut one = existing(SHIP);
    one.confirm = "bob capture --agent-todos 'x'".to_owned();
    assert_eq!(
        block_lines(&one, true, &styler),
        [
            "",
            "⚠  Arm #agent with 1 TODO?",
            "      work.md · Ship",
            "",
            "      TODO: pick a host",
            "",
            "      Arming keeps the TODO in the task.",
            "",
            "      Nothing was written.",
            "",
            "      Confirm with: bob capture --agent-todos 'x'",
        ]
    );

    let todos = "\t- TODO: again\n".repeat(MAX_BLOCK_EXCERPTS);
    let two = existing(&format!("{SHIP}{todos}- [ ] #task Q #agent ^q\n"));
    let lines = block_lines(&two, false, &styler);
    assert!(lines.contains(&"      Ship".to_owned()), "{lines:?}");
    assert!(lines.contains(&"      work.md:1".to_owned()), "{lines:?}");
    assert!(lines.contains(&"      +1 more".to_owned()), "{lines:?}");
    assert!(!lines.iter().any(|line| line.contains("Nothing")));
}
