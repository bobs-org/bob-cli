//! `bob agents accept` over fixture vaults: state rules, idempotent
//! retry, the task-complete write, crash convergence after the task
//! lands, and email tasks, which stay open.

use std::{ffi::OsStr, fs, path::PathBuf};

use super::{
    accept::{accept, AcceptReport, FAIL_AFTER_TASK_WRITE, GMAIL_TASK},
    actor::refuse_agent_actor,
    model::AgentState,
    note::{apply_accept, parse_note, Clock},
    store::{clock_at, AgentsError, AgentsVault},
};
use crate::native::env::TestEnvGuard;

const REVIEW: &str = "---
parent: \"[[work]]\"
agent: bob-cli-k3
run: run-7f3a
task: \"[[work#^gkeep-images]]\"
project: bob-cli
mode: manual
origin: bind
state: review
state_since: \"2026-12-14T19:05:00+00:00\"
model: opus
host: athena
launched_at: \"2026-12-14T18:33:00+00:00\"
ended_at: \"2026-12-14T19:05:00+00:00\"
outcome: done
summary: Pictures copy into img/
verify: Run bob gkeep pull
evidence: 0
content: agent-authored
---
<!-- bob:agent:begin v1 -->
> [!success] ✓ Review · since 2026-12-14 19:05
> **Outcome:** done
> **Summary:** Pictures copy into img/
> **Verify:** Run bob gkeep pull

**Timeline**

- *2026-12-14 18:33* — running · picked up on athena
- *2026-12-14 19:05* — review
<!-- bob:agent:end -->

## Notes
";

const WORK: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [/] #task Fix images from Google Keep! [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] ^gkeep-images
- [ ] #task Untouched neighbor ^neighbor
";

const NOTE: &str = "agents/2026/bob-cli-k3.md";

struct Fixture {
    dir: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(dir.path().join("vault")).expect("vault dir");
        let cache = dir.path().join("cache");
        let env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache.as_os_str())),
            ("BOB_NO_CACHE", None),
            ("BOB_NOW", Some(OsStr::new("2026-12-14 19:10"))),
            ("TZ", Some(OsStr::new("UTC"))),
            (FAIL_AFTER_TASK_WRITE, None),
        ]);
        let fixture = Self { dir, _env: env };
        fixture.write("work.md", WORK);
        fixture.write(NOTE, REVIEW);
        fixture
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("vault")
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.root().join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, contents).expect("write note");
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.root().join(relative)).expect("read note")
    }

    fn vault(&self) -> AgentsVault {
        AgentsVault::with_folder(self.root(), "agents".to_owned())
    }

    fn clock(&self) -> Clock {
        clock_at(
            chrono::NaiveDateTime::parse_from_str(
                "2026-12-14 19:10",
                "%Y-%m-%d %H:%M",
            )
            .expect("minute"),
        )
    }

    /// Replace the bound task's line, and add `below` under it.
    fn bind_task(&self, line: &str, below: &str) {
        let bound = WORK
            .lines()
            .find(|line| line.ends_with("^gkeep-images"))
            .expect("bound task");
        self.write(MAIL_NOTE, MAIL);
        self.write("work.md", &WORK.replace(bound, &format!("{line}{below}")));
    }

    fn accept(&self) -> Result<AcceptReport, AgentsError> {
        accept(&self.vault(), "bob-cli-k3", None, &self.clock())
    }
}

const MAIL_NOTE: &str = "mail/2026/lantern-quote.md";
const MAIL: &str = "\
---
type: \"[[mail]]\"
content: untrusted-email
gmail_thread_id: 00aa11bb22cc33dd
title: Lantern quote
who: Pat Example
---
Made-up body
";

/// The bound task with each way to link its email: the line, and what
/// follows it.
fn gmail_tasks(status: char) -> [(String, &'static str); 3] {
    let line = |words: &str| {
        format!(
            "- [{status}] #task {words} \
             [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] ^gkeep-images"
        )
    };
    [
        (line("Answer [[mail/2026/lantern-quote|Lantern quote]]"), ""),
        (line("Answer Pat"), "\n\t- [[mail/2026/lantern-quote]]"),
        (line("Answer [[lantern-quote]]"), ""),
    ]
}

#[test]
fn accept_from_review_completes_the_task_and_sets_accepted() {
    let fixture = Fixture::new();
    let report = accept(&fixture.vault(), "bob-cli-k3", None, &fixture.clock())
        .expect("accept");
    assert!(report.changed);
    assert!(report.task_changed);
    assert_eq!(report.state_before, AgentState::Review);
    assert_eq!(report.note.facts.state, AgentState::Accepted);
    let note = fixture.read(NOTE);
    assert!(note.contains("state: accepted"), "{note}");
    assert!(note.contains("accepted"), "{note}");
    let work = fixture.read("work.md");
    assert!(
        work.contains("- [x] #task Fix images from Google Keep!"),
        "{work}"
    );
    assert!(work.contains("- [ ] #task Untouched neighbor"), "{work}");
}

#[test]
fn accept_retry_is_a_no_op_even_with_expect_state_review() {
    let fixture = Fixture::new();
    accept(&fixture.vault(), "bob-cli-k3", None, &fixture.clock())
        .expect("accept");
    let work = fixture.read("work.md");
    let note = fixture.read(NOTE);
    let retry = accept(
        &fixture.vault(),
        "bob-cli-k3",
        Some(AgentState::Review),
        &fixture.clock(),
    )
    .expect("retry");
    assert!(!retry.changed);
    assert_eq!(retry.note.facts.state, AgentState::Accepted);
    assert_eq!(fixture.read("work.md"), work);
    assert_eq!(fixture.read(NOTE), note);
}

#[test]
fn accept_refuses_a_logged_run_before_it_touches_the_task() {
    let fixture = Fixture::new();
    for state in ["review", "dropped"] {
        let note = REVIEW
            .replace("state: review", &format!("state: {state}"))
            .replace(
                "content: agent-authored\n",
                "content: agent-authored\n\
                 logged_at: \"2026-12-14T19:08:00+00:00\"\n",
            );
        fixture.write(NOTE, &note);
        let error = accept(
            &fixture.vault(),
            "bob-cli-k3",
            Some(AgentState::Review),
            &fixture.clock(),
        )
        .expect_err("logged");
        assert_eq!((error.code, error.exit_code), ("run_logged", 2));
        assert_eq!(fixture.read(NOTE), note);
        assert_eq!(fixture.read("work.md"), WORK);
    }
}

#[test]
fn accept_refuses_running() {
    let fixture = Fixture::new();
    fixture.write(NOTE, &REVIEW.replace("state: review", "state: running"));
    let error = accept(&fixture.vault(), "bob-cli-k3", None, &fixture.clock())
        .expect_err("running");
    assert_eq!((error.code, error.exit_code), ("state_conflict", 2));
}

#[test]
fn accept_crash_after_task_write_converges_on_retry() {
    let fixture = Fixture::new();
    let _fail =
        TestEnvGuard::set(&[(FAIL_AFTER_TASK_WRITE, Some(OsStr::new("1")))]);
    let error = accept(&fixture.vault(), "bob-cli-k3", None, &fixture.clock())
        .expect_err("fault");
    assert_eq!(error.code, "fault_injected");
    let work = fixture.read("work.md");
    assert!(
        work.contains("- [x] #task Fix images from Google Keep!"),
        "{work}"
    );
    let note = parse_note(&fixture.read(NOTE)).expect("note");
    assert_eq!(note.note.facts.state, AgentState::Review);

    let _clear = TestEnvGuard::set(&[(FAIL_AFTER_TASK_WRITE, None)]);
    let retry = accept(&fixture.vault(), "bob-cli-k3", None, &fixture.clock())
        .expect("retry");
    assert!(retry.changed);
    assert!(!retry.task_changed);
    assert_eq!(retry.note.facts.state, AgentState::Accepted);
}

#[test]
fn apply_accept_from_review_thin() {
    let clock = Clock {
        instant: "2026-12-14T19:10:00+00:00".to_owned(),
        minute: "2026-12-14 19:10".to_owned(),
    };
    let thin = REVIEW.replace("state: review", "state: review_thin");
    let outcome = apply_accept(&thin, &clock).expect("accept");
    assert!(outcome.changed);
    assert_eq!(outcome.note.facts.state, AgentState::Accepted);
}

#[test]
fn refuse_agent_actor_passes_for_a_human() {
    let _env = TestEnvGuard::set(&[(
        "BOB_CONFIG_FILE",
        Some(OsStr::new("/definitely/missing/bob-cli-test-config.yml")),
    )]);
    refuse_agent_actor().expect("human");
}

#[test]
fn accept_preserves_task_sase_blocks_and_ignores_embeds_inside_fences() {
    let fixture = Fixture::new();
    fixture.write(
        "work.md",
        concat!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
            "- [/] #task Fix images from Google Keep! [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] ^gkeep-images\n",
            "  ```sase\n",
            "  - ![[work#^neighbor]]\n",
            "echo unindented recipe line\n",
            "  ```\n",
            "- [ ] #task Untouched neighbor ^neighbor\n",
        ),
    );
    let outcome =
        accept(&fixture.vault(), "bob-cli-k3", None, &fixture.clock())
            .expect("accept");
    assert!(outcome.changed);
    let work = fixture.read("work.md");
    assert!(
        work.contains("- [x] #task Fix images from Google Keep!"),
        "{work}"
    );
    assert!(
        work.contains("- [ ] #task Untouched neighbor ^neighbor"),
        "{work}"
    );
    assert!(
        work.contains(
            "  ```sase\n  - ![[work#^neighbor]]\necho unindented recipe line\n  ```"
        ),
        "{work}"
    );
}

#[test]
fn accept_leaves_an_open_gmail_task_open() {
    for status in [' ', '*', '/', '?'] {
        for (line, below) in gmail_tasks(status) {
            let fixture = Fixture::new();
            fixture.bind_task(&line, below);
            let work = fixture.read("work.md");

            let report = fixture.accept().expect("accept");
            assert!(report.changed, "{line}");
            assert!(!report.task_changed, "{line}");
            assert_eq!(report.task_left_open, Some(GMAIL_TASK), "{line}");
            assert_eq!(report.note.facts.state, AgentState::Accepted);
            assert_eq!(fixture.read("work.md"), work);
            let note = fixture.read(NOTE);
            assert!(note.contains("state: accepted"), "{note}");

            let retry = fixture.accept().expect("retry");
            assert!(!retry.changed, "{line}");
            assert_eq!(retry.task_left_open, None, "{line}");
            assert_eq!(fixture.read("work.md"), work);
            assert_eq!(fixture.read(NOTE), note);
        }
    }
}

#[test]
fn accept_of_a_done_gmail_task_only_writes_the_note() {
    for (line, below) in gmail_tasks('x') {
        let fixture = Fixture::new();
        fixture.bind_task(&line, below);
        let work = fixture.read("work.md");

        let report = fixture.accept().expect("accept");
        assert!(report.changed, "{line}");
        assert!(!report.task_changed, "{line}");
        assert_eq!(report.task_left_open, None, "{line}");
        assert_eq!(report.note.facts.state, AgentState::Accepted);
        assert_eq!(fixture.read("work.md"), work);
    }
}

#[test]
fn accept_still_refuses_recurring_and_canceled_gmail_tasks() {
    let [(open, _), ..] = gmail_tasks('/');
    let [(canceled, _), ..] = gmail_tasks('-');
    let recurring = open.replace(" ^gkeep", " [repeat:: every week] ^gkeep");
    for (line, reason) in [(recurring, "repeats"), (canceled, "is Canceled")] {
        let fixture = Fixture::new();
        fixture.bind_task(&line, "");
        let error = fixture.accept().expect_err(reason);
        assert_eq!((error.code, error.exit_code), ("invalid_value", 2));
        assert!(error.message.contains(reason), "{}", error.message);
        assert_eq!(fixture.read(NOTE), REVIEW);
    }
}

#[test]
fn accept_of_a_gmail_task_converges_after_a_crash() {
    let [(line, below), ..] = gmail_tasks('/');
    let fixture = Fixture::new();
    fixture.bind_task(&line, below);
    let work = fixture.read("work.md");
    {
        let _fail = TestEnvGuard::set(&[(
            FAIL_AFTER_TASK_WRITE,
            Some(OsStr::new("1")),
        )]);
        let error = fixture.accept().expect_err("fault");
        assert_eq!(error.code, "fault_injected");
    }
    assert_eq!(fixture.read("work.md"), work);
    assert_eq!(fixture.read(NOTE), REVIEW);

    let retry = fixture.accept().expect("retry");
    assert_eq!(retry.task_left_open, Some(GMAIL_TASK));
    assert_eq!(retry.note.facts.state, AgentState::Accepted);
    assert_eq!(fixture.read("work.md"), work);
}

const PARENT: &str = "- [/] #task Plan the lights \
    [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] ^gkeep-images";

#[test]
fn accept_refuses_to_close_an_email_subtask() {
    let subtask = "- [ ] #task Answer [[lantern-quote]] ^answer-pat";
    let fixture = Fixture::new();
    // The email task is two levels down, in another note, below a Done task.
    fixture.bind_task(PARENT, "\n\t- ![[lights#^order]]");
    fixture.write(
        "lights.md",
        &format!(
            "- [x] #task Order lights ^order\n\t- ![[#^answer-pat]]\n\
             \t- ![[work#^neighbor]]\n{subtask}\n"
        ),
    );
    let (work, lights) = (fixture.read("work.md"), fixture.read("lights.md"));

    let error = fixture.accept().expect_err("email subtask");
    assert_eq!(
        (error.code, error.exit_code),
        ("mail_close_confirmation_required", 2)
    );
    assert_eq!(
        error.message,
        "accepting `^gkeep-images` would also close an email task under it: \
         `^answer-pat` in lights.md; close it first, then accept again"
    );
    assert_eq!(fixture.read("work.md"), work);
    assert_eq!(fixture.read("lights.md"), lights);
    assert_eq!(fixture.read(NOTE), REVIEW);

    let closed = lights.replace(subtask, &subtask.replace("[ ]", "[x]"));
    fixture.write("lights.md", &closed);
    let report = fixture.accept().expect("accept");
    assert!(report.task_changed);
    assert_eq!(report.task_left_open, None);
    let work = fixture.read("work.md");
    assert!(work.contains("- [x] #task Plan the lights"), "{work}");
    assert!(work.contains("- [x] #task Untouched neighbor"), "{work}");
    assert_eq!(fixture.read("lights.md"), closed);
}

#[test]
fn accept_names_every_email_subtask_it_would_close() {
    let fixture = Fixture::new();
    fixture.bind_task(
        PARENT,
        concat!(
            "\n\t- ![[#^one]]\n\t- ![[#^two]]\n\t- ![[#^held]]",
            "\n- [ ] #task Answer [[lantern-quote]] ^one",
            "\n- [*] #task Call Pat ^two\n\t- [[mail/2026/lantern-quote]]",
            "\n- [?] #task Wait for [[lantern-quote]] ^held",
        ),
    );
    let work = fixture.read("work.md");
    let error = fixture.accept().expect_err("email subtasks");
    assert_eq!(
        error.message,
        "accepting `^gkeep-images` would also close email tasks under it: \
         `^one` in work.md, `^two` in work.md; close them first, then accept \
         again"
    );
    assert_eq!(fixture.read("work.md"), work);
}
