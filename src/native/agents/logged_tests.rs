//! `logged_runs[]` of a request: which earlier runs of a task are listed, and
//! what each one says.

use std::fs;

use serde_json::{json, Value};

use super::{
    requests::{request_for_task, scan_requests, Request},
    requests_tests::Fixture,
    waits::WaitRule,
};

const CONFIG: &str = "agents:\n  writer: athena\n  machines:\n    \
    - {name: athena, label: Athena, color: blue}\n    \
    - {name: apollo, hosts: [rendezvous-local], label: Apollo, color: orange}\n";

/// An agent note. `keys` are more lines of its frontmatter.
fn agent_note(name: &str, task: &str, state: &str, keys: &str) -> String {
    format!(
        "---\nparent: \"[[work]]\"\nagent: {name}\nrun: run-{name}\n\
         task: \"[[{task}]]\"\nstate: {state}\nevidence: 2\n\
         content: agent-authored\n{keys}---\n\
         <!-- bob:agent:begin v1 -->\n> [!success] ✓ Review\n\n\
         **Evidence (2)**\n\n\
         - src/formats.rs · [open ↗](https://example.org/report)\n\
         - 0a1b2c3\n<!-- bob:agent:end -->\n\n## Notes\n"
    )
}

fn logged(at: &str) -> String {
    format!("logged_at: \"{at}\"\nlogged_state: review\n")
}

fn settled(at: &str) -> String {
    format!("{}log_settled_at: \"{at}\"\n", logged(at))
}

fn entry(minute: &str, link: &str) -> String {
    format!("\t\t- *2026-12-14 {minute}* — ✓ Done · [[{link}]]\n")
}

fn task(id: &str, entries: &[String]) -> String {
    format!(
        "- [/] #task Compare formats #agent ^{id}\n\t- 🤖 **AGENT LOG**\n{}",
        entries.concat()
    )
}

/// The record, after checking that the list says the same.
fn request(vault: &Fixture, locator: &str) -> (Request, Vec<String>) {
    let rule = WaitRule::default();
    let (one, warnings) =
        request_for_task(&vault.root(), "agents", &rule, locator).unwrap();
    let scan = scan_requests(&vault.root(), "agents", &rule).unwrap();
    let listed = scan.requests.iter().find(|it| it.locator == one.locator);
    if let Some(listed) = listed {
        assert_eq!(*listed, one);
    }
    (one, warnings)
}

/// Stem, whether it is settled, and whether it has an entry.
fn runs(vault: &Fixture, locator: &str) -> Vec<(String, bool, bool)> {
    request(vault, locator)
        .0
        .logged_runs
        .into_iter()
        .map(|run| (run.stem, run.log_settled_at.is_some(), run.entry))
        .collect()
}

fn run(stem: &str, is_settled: bool, entry: bool) -> (String, bool, bool) {
    (stem.to_owned(), is_settled, entry)
}

#[test]
fn a_logged_run_says_what_the_next_one_needs() {
    let vault = Fixture::with_config(Some(CONFIG));
    vault.write(
        "work.md",
        &task("a", &[entry("13:08", "agents/2026/k1|k1")]),
    );
    let keys = "outcome: done\nsummary: CSV keeps the dates.\n\
                verify: Open both samples.\nproject: demo\nbead: demo-1\n\
                visibility: private\ndispatch_host: rendezvous-local\n\
                logged_at: \"2026-12-14T13:08:00+00:00\"\n\
                logged_state: review\n\
                log_settled_at: \"2026-12-14T13:09:00+00:00\"\n";
    vault.write(
        "agents/2026/k1.md",
        &agent_note("k1", "work#^a", "dropped", keys),
    );
    let (request, warnings) = request(&vault, "work:a");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        json!(request)["logged_runs"],
        json!([{
            "stem": "k1",
            "path": "agents/2026/k1.md",
            "agent": "k1",
            "bead": "demo-1",
            "project": "demo",
            "visibility": "private",
            "owner": "apollo",
            "logged_at": "2026-12-14T13:08:00+00:00",
            "log_settled_at": "2026-12-14T13:09:00+00:00",
            "state": "dropped",
            "logged_state": "review",
            "outcome": "done",
            "summary": "CSV keeps the dates.",
            "verify": "Open both samples.",
            "evidence": [
                {
                    "text": "src/formats.rs",
                    "link": {
                        "status": "linked",
                        "url": "https://example.org/report",
                        "label": "open ↗",
                        "project": null,
                    },
                },
                {"text": "0a1b2c3", "link": null},
            ],
            "entry": true,
        }])
    );
}

#[test]
fn a_task_without_logged_runs_has_an_empty_list() {
    let vault = Fixture::with_config(Some(CONFIG));
    vault.write("work.md", "- [ ] #task Plain #agent\n- [ ] #task B ^b\n");
    for request in scan_requests(&vault.root(), "agents", &WaitRule::default())
        .unwrap()
        .requests
    {
        assert_eq!(json!(request)["logged_runs"], Value::Array(Vec::new()));
    }
    assert_eq!(runs(&vault, "work:b"), []);
}

/// The entry and the note have to name each other, and the note has to say
/// that it was logged.
#[test]
fn an_entry_that_its_note_does_not_confirm_is_not_listed() {
    let vault = Fixture::with_config(Some(CONFIG));
    let at = "2026-12-14T13:08:00+00:00";
    let entries = [
        "agents/2026/good",
        "agents/2026/other-task",
        "agents/2026/other-note",
        "agents/2026/never-logged",
        "agents/2026/no-task",
        "agents/2026/missing",
        "agents/2026/damaged",
        "agents/2025/good",
        "agents/../agents/2026/good",
    ]
    .map(|link| entry("13:08", link));
    vault.write(
        "work.md",
        &format!("{}- [ ] #task Other ^b\n", task("a", &entries)),
    );
    vault.write("home.md", "- [ ] #task Same ID elsewhere ^a\n");
    let write = |stem: &str, task: &str, keys: &str| {
        vault.write(
            &format!("agents/2026/{stem}.md"),
            &agent_note(stem, task, "dropped", keys),
        );
    };
    write("good", "work#^a", &settled(at));
    write("other-task", "work#^b", &settled(at));
    write("other-note", "home#^a", &settled(at));
    write("never-logged", "work#^a", "");
    write("no-task", "work", &settled(at));
    vault.write("agents/2026/damaged.md", "no frontmatter\n");

    assert_eq!(runs(&vault, "work:a"), [run("good", true, true)]);
    let warnings = request(&vault, "work:a").1.join("\n");
    assert!(warnings.contains("agents/2026/missing.md: this agent note"));
    assert!(warnings.contains("agents/2026/damaged.md: this agent note"));
    assert_eq!(warnings.lines().count(), 3, "{warnings}");
}

/// A deleted entry hides a run that is over, and never one that may still be
/// stopping.
#[test]
fn an_unsettled_run_is_listed_without_its_entry() {
    let vault = Fixture::with_config(Some(CONFIG));
    let at = "2026-12-14T13:08:00+00:00";
    vault.write(
        "work.md",
        "- [ ] #task Compare #agent ^a\n- [ ] #task Other #agent ^b\n",
    );
    let note = |keys: &str| agent_note("k1", "work#^a", "failed", keys);
    vault.write("agents/2026/k1.md", &note(&logged(at)));
    vault.write(
        "agents/2026/over.md",
        &agent_note("over", "work#^a", "dropped", &settled(at)),
    );
    assert_eq!(runs(&vault, "work:a"), [run("k1", false, false)]);
    assert_eq!(runs(&vault, "work:b"), []);

    // What the cache knows about the note does not outlive a change to it.
    vault.write("agents/2026/k1.md", &note(&settled(at)));
    assert_eq!(runs(&vault, "work:a"), []);
}

#[test]
fn several_runs_come_newest_first_and_once() {
    let vault = Fixture::with_config(Some(CONFIG));
    vault.write(
        "work.md",
        &task(
            "a",
            &[
                entry("15:00", "agents/2026/third|third"),
                entry("11:00", "agents/2026/first|first"),
                entry("11:00", "agents/2026/first|first"),
            ],
        ),
    );
    // 08:00 in New York is after 12:00 in London, whatever the text says.
    for (stem, keys) in [
        ("first", settled("2026-12-14T11:00:00+00:00")),
        ("gone", logged("2026-12-14T08:00:00-05:00")),
        ("third", logged("2026-12-14T15:00:00+00:00")),
    ] {
        vault.write(
            &format!("agents/2026/{stem}.md"),
            &agent_note(stem, "work#^a", "review", &keys),
        );
    }
    assert_eq!(
        runs(&vault, "work:a"),
        [
            run("third", false, true),
            run("gone", false, false),
            run("first", true, true),
        ]
    );
}

/// A live note can have the name of an archived one. Its task is another one,
/// even with the same block ID.
#[test]
fn an_archived_task_keeps_its_runs_and_its_live_double_gets_none() {
    let vault = Fixture::with_config(Some(CONFIG));
    let at = "2026-12-14T13:08:00+00:00";
    let body =
        task("a", &[entry("13:08", "agents/2026/k1|k1")]).replace("[/]", "[x]");
    vault.write("done/work_done.md", &body);
    let note = |task: &str, keys: &str| agent_note("k1", task, "dropped", keys);
    vault.write("agents/2026/k1.md", &note("work_done#^a", &settled(at)));
    assert_eq!(runs(&vault, "done/work_done:a"), [run("k1", true, true)]);

    vault.write("area/work_done.md", &body.replace("[x]", "[/]"));
    for keys in [settled(at), logged(at)] {
        let archived = note("done/work_done#^a", &keys);
        vault.write("agents/2026/k1.md", &archived);
        assert_eq!(runs(&vault, "area/work_done:a"), []);
    }
}

#[test]
fn an_agent_note_behind_a_symlink_is_not_read() {
    let vault = Fixture::with_config(Some(CONFIG));
    let at = "2026-12-14T13:08:00+00:00";
    vault.write("work.md", &task("a", &[entry("13:08", "agents/2026/k1")]));
    vault.write(
        "elsewhere.md",
        &agent_note("k1", "work#^a", "dropped", &settled(at)),
    );
    fs::create_dir_all(vault.root().join("agents/2026")).unwrap();
    std::os::unix::fs::symlink(
        vault.root().join("elsewhere.md"),
        vault.root().join("agents/2026/k1.md"),
    )
    .unwrap();
    assert_eq!(runs(&vault, "work:a"), []);
}
