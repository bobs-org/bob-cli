//! `bob agents drop --log` over scratch vaults: every refusal, what happens
//! to the recipe, what the entry says, a crash after each write, and that
//! nothing but the run's own places changes.

use std::{ffi::OsStr, fs, path::PathBuf};

use super::{
    accept::FAIL_AFTER_TASK_WRITE,
    log_run::{
        log_run, EntryChange, LogInput, LogReport, RecipeLogged, TaskRecipe,
        FAIL_AFTER_NOTE_WRITE,
    },
    model::AgentState,
    note::{parse_note, Clock},
    ownership::MachineRouting,
    store::{AgentsError, AgentsVault},
};
use crate::native::{
    agent_log::{logged_runs, LoggedBlock, LoggedRun, RunResult},
    env::TestEnvGuard,
    note_tasks::sase_blocks::payload_revision,
};

const NOTE: &str = "agents/2026/demo-1.md";
const LINK: &str = " [[agents/2026/demo-1|🤖 demo-1]]";
const RECIPE: &str = "#plan Build the CSV export.";
const TASK: &str = "- [/] #task Compare exports";

/// A returned run without a saved recipe.
const REVIEW: &str = "---
parent: \"[[work]]\"
agent: demo-1
run: req-1
task: \"[[work#^exports]]\"
project: demo
mode: plan
origin: dispatch
state: review
state_since: \"2026-12-28T13:05:00+00:00\"
model: opus
host: athena
launched_at: \"2026-12-28T12:24:00+00:00\"
ended_at: \"2026-12-28T13:05:00+00:00\"
outcome: done
summary: CSV keeps the dates.
verify: Open the two samples.
evidence: 2
content: agent-authored
request: req-1
dispatch_host: apollo
bead: demo-1
progress: 2/4
---
<!-- bob:agent:begin v1 -->
> [!success] ✓ Review · since 2026-12-28 13:05

**Evidence (2)**

- abc1234 · [open ↗](https://github.com/example/demo/commit/abc1234)
- src/formats.rs

**Timeline**

- *2026-12-28 13:05* — review
<!-- bob:agent:end -->

## Notes
";

fn clock(minute: &str) -> Clock {
    Clock {
        instant: format!("{}:00+00:00", minute.replace(' ', "T")),
        minute: minute.to_owned(),
    }
}

/// `text` with the recipe that its claim saved.
fn with_recipe(text: &str, machine: &str, recipe: &str) -> String {
    let revision = payload_revision(recipe);
    text.replacen(
        "progress: 2/4\n",
        &format!("progress: 2/4\nrecipe: {revision}\n"),
        1,
    )
    .replacen(
        "\n**Evidence (2)**",
        &format!(
            "\n**SASE block**\n\n```sase{machine}\n{recipe}\n```\n\n\
             **Evidence (2)**"
        ),
        1,
    )
}

fn block(machine: &str, recipe: &str) -> String {
    format!("\t```sase{machine}\n\t{recipe}\n\t```\n")
}

/// A note whose task has `line` after its title and `below` under it.
fn work(line: &str, below: &str) -> String {
    format!(
        "# Work\n\n{TASK}{line} #agent [due:: 2026-12-30] ^exports\n{below}\
         \t- Keep the reader's local time.\n- [ ] #task Neighbor ^neighbor\n"
    )
}

struct Fixture {
    dir: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Fixture {
    fn new(note: &str, work: &str) -> Self {
        let dir = tempfile::tempdir().expect("temp vault");
        let cache = dir.path().join("cache");
        let env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache.as_os_str())),
            ("BOB_NO_CACHE", None),
            ("TZ", Some(OsStr::new("UTC"))),
            (FAIL_AFTER_NOTE_WRITE, None),
            (FAIL_AFTER_TASK_WRITE, None),
        ]);
        let fixture = Self { dir, _env: env };
        fixture.write(NOTE, note);
        fixture.write("work.md", work);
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
        let mut vault =
            AgentsVault::with_folder(self.root(), "agents".to_owned());
        vault.run_log = true;
        vault
    }

    fn log_with(
        &self,
        stem: &str,
        expect: Option<AgentState>,
        keep_recipe: bool,
        minute: &str,
    ) -> Result<LogReport, AgentsError> {
        log_run(
            &self.vault(),
            &MachineRouting::default(),
            LogInput {
                stem,
                expect,
                keep_recipe,
            },
            &clock(minute),
        )
    }

    fn log(&self) -> Result<LogReport, AgentsError> {
        self.log_with("demo-1", None, false, "2026-12-28 14:25")
    }

    /// The same a while later.
    fn again(&self) -> Result<LogReport, AgentsError> {
        self.log_with("demo-1", None, false, "2026-12-28 15:40")
    }

    fn runs(&self) -> Vec<LoggedRun> {
        let work = self.read("work.md");
        let at = work
            .lines()
            .position(|line| line.contains("^exports"))
            .expect("task line");
        logged_runs(&work, at, "agents")
    }

    /// The code of a refusal that wrote nothing.
    fn refusal(&self) -> &'static str {
        let before = (self.read(NOTE), self.read("work.md"));
        let error = self.log().expect_err("a refusal");
        assert_eq!(
            (self.read(NOTE), self.read("work.md")),
            before,
            "{error:?}"
        );
        assert!(!error.message.is_empty());
        error.code
    }
}

fn saved(machine: Option<&str>, text: &str) -> LoggedBlock {
    LoggedBlock::Saved {
        machine: machine.map(str::to_owned),
        text: text.to_owned(),
        revision: payload_revision(text),
    }
}

#[test]
fn a_returned_run_moves_into_the_log_and_nothing_else_changes() {
    let fixture = Fixture::new(
        &with_recipe(REVIEW, " @apollo", RECIPE),
        &work(LINK, &block(" @apollo", RECIPE)),
    );
    let report = fixture.log().expect("log");
    let log = "\
\t- 🤖 **AGENT LOG**
\t\t- *2026-12-28 14:25* — ✓ Done · [[agents/2026/demo-1|demo-1]] · CSV keeps the dates.
\t\t\t- **Check:** Open the two samples.
\t\t\t- **Evidence:** [abc1234 ↗](https://github.com/example/demo/commit/abc1234) · src/formats.rs
\t\t\t- **Run:** Plan · 41m
\t\t\t```sase @apollo
\t\t\t#plan Build the CSV export.
\t\t\t```
";
    let kept = "\t- Keep the reader's local time.\n";
    assert_eq!(
        fixture.read("work.md"),
        work("", "").replace(kept, &format!("{kept}{log}"))
    );
    assert!(report.changed);
    assert_eq!(report.task, "work.md#^exports");
    assert_eq!(report.line, 3);
    assert_eq!(report.stamp, "2026-12-28 14:25");
    assert_eq!(report.entry, EntryChange::Added);
    assert_eq!(report.recipe_logged, RecipeLogged::Saved);
    assert_eq!(report.task_recipe, TaskRecipe::Removed);
    assert!(!report.may_be_running);

    let note = fixture.read(NOTE);
    let facts = parse_note(&note).expect("note").note.facts;
    assert_eq!(facts.state, AgentState::Review, "only the owner settles it");
    assert_eq!(
        facts.logged_at.as_deref(),
        Some("2026-12-28T14:25:00+00:00")
    );
    assert_eq!(facts.logged_state.as_deref(), Some("review"));
    assert_eq!(facts.log_settled_at, None);
    assert!(note.contains("- *2026-12-28 14:25* — logged\n"), "{note}");

    let after = (note, fixture.read("work.md"));
    let repeat = fixture.again().expect("repeat");
    assert!(!repeat.changed);
    assert_eq!(repeat.entry, EntryChange::Present);
    assert_eq!(repeat.stamp, "2026-12-28 14:25");
    assert_eq!(repeat.task_recipe, TaskRecipe::None);
    assert_eq!((fixture.read(NOTE), fixture.read("work.md")), after);
}

#[test]
fn a_run_that_is_not_over_or_left_nothing_is_refused() {
    let bare = REVIEW
        .replace("launched_at: \"2026-12-28T12:24:00+00:00\"", "launched_at:")
        .replace("outcome: done", "outcome:");
    let state = |note: &str, state: &str| {
        note.replace("state: review\n", &format!("state: {state}\n"))
    };
    for (note, code) in [
        (
            REVIEW.replace("origin: dispatch", "origin: bind"),
            "run_manual",
        ),
        (state(REVIEW, "claimed"), "state_conflict"),
        (state(REVIEW, "running"), "state_conflict"),
        (state(REVIEW, "accepted"), "state_conflict"),
        (state(&bare, "queued"), "run_not_started"),
        (state(&bare, "held"), "run_not_started"),
        (state(&bare, "needs_you"), "run_not_started"),
        (state(&bare, "dropped"), "run_not_started"),
        (
            REVIEW.replace("progress: 2/4", "change_request: c-1"),
            "redo_pending",
        ),
        (REVIEW.replace("state: review\n", ""), "agent_note_damaged"),
    ] {
        let fixture = Fixture::new(&note, &work(LINK, ""));
        assert_eq!(fixture.refusal(), code, "{note}");
    }
}

#[test]
fn a_task_that_cannot_take_the_run_is_refused() {
    let task = work(LINK, "");
    for (work, code) in [
        (task.replace("- [/]", "- [x]"), "task_closed"),
        (task.replace("- [/]", "- [-]"), "task_closed"),
        (task.replace("^exports", "^other"), "task_not_found"),
        (
            format!("{task}- [ ] #task Twin ^exports\n"),
            "ambiguous_task",
        ),
        (work("", ""), "agent_not_linked"),
        (
            work(" [[agents/2026/demo-2|🤖 demo-2]]", ""),
            "agent_not_linked",
        ),
    ] {
        assert_eq!(Fixture::new(REVIEW, &work).refusal(), code, "{work}");
    }
    let unlinked = REVIEW.replace("task: \"[[work#^exports]]\"", "task:");
    assert_eq!(Fixture::new(&unlinked, &task).refusal(), "task_not_found");
    let fixture = Fixture::new(REVIEW, &task);
    fs::remove_file(fixture.root().join("work.md")).expect("remove");
    let error = fixture.log().expect_err("no note");
    assert_eq!(error.code, "task_not_found");
    assert_eq!(fixture.read(NOTE), REVIEW);
}

#[test]
fn the_switch_and_the_expected_state_come_first() {
    let fixture = Fixture::new(REVIEW, &work(LINK, ""));
    let mut vault = fixture.vault();
    vault.run_log = false;
    let input = LogInput {
        stem: "demo-1",
        expect: None,
        keep_recipe: false,
    };
    let now = clock("2026-12-28 14:25");
    let error = log_run(&vault, &MachineRouting::default(), input, &now)
        .expect_err("off");
    assert_eq!((error.code, error.exit_code), ("run_log_off", 2));
    let failed = Some(AgentState::Failed);
    let error = fixture
        .log_with("demo-1", failed, false, "2026-12-28 14:25")
        .expect_err("another state");
    assert_eq!(error.code, "state_conflict");
    assert_eq!(fixture.read(NOTE), REVIEW);

    fixture.log().expect("log");
    let repeat = fixture
        .log_with("demo-1", failed, false, "2026-12-28 14:26")
        .expect("a second press ignores the state");
    assert!(!repeat.changed);
}

#[test]
fn any_sign_of_a_start_lets_a_run_be_logged() {
    let bare = REVIEW
        .replace("launched_at: \"2026-12-28T12:24:00+00:00\"", "launched_at:")
        .replace("outcome: done", "outcome:");
    let with = |state: &str, key: &str| {
        bare.replace("state: review\n", &format!("state: {state}\n"))
            .replace("progress: 2/4\n", &format!("progress: 2/4\n{key}"))
    };
    let launched = REVIEW.replace("outcome: done", "outcome:");
    for (note, result, may_be_running) in [
        (with("failed", ""), RunResult::Failed, true),
        (with("declined", ""), RunResult::Declined, false),
        (with("review_thin", ""), RunResult::Done, false),
        (
            with("unknown", "host_outcome: failed\n"),
            RunResult::Failed,
            true,
        ),
        (
            with("dropped", "host_outcome: completed\n"),
            RunResult::Stopped,
            true,
        ),
        (with("held", "host_commits: 0\n"), RunResult::Stopped, true),
        (
            launched.replace("state: review\n", "state: needs_you\n"),
            RunResult::Stopped,
            true,
        ),
        (
            REVIEW.replace("outcome: done", "outcome: partial"),
            RunResult::Partial,
            false,
        ),
        (
            REVIEW.replace("state: review\n", "state: dropped\n"),
            RunResult::Done,
            true,
        ),
    ] {
        let fixture = Fixture::new(&note, &work(LINK, ""));
        let report = fixture.log().unwrap_or_else(|error| {
            panic!("{error:?}\n{note}");
        });
        assert_eq!(report.result, result, "{note}");
        assert_eq!(report.may_be_running, may_be_running, "{note}");
        assert_eq!(fixture.runs()[0].result, result);
    }
}

#[test]
fn a_failed_run_shows_its_reason_progress_and_missed_edits() {
    let note = REVIEW
        .replace("state: review\n", "state: failed\n")
        .replace("outcome: done\nsummary: CSV keeps the dates.\nverify: Open the two samples.\n", "outcome:\nsummary:\nverify:\n")
        .replace(
            "progress: 2/4\n",
            "reason: Tests failed\nprogress: 2/4\ntask_changes_missed: 2\n",
        );
    let fixture = Fixture::new(&note, &work(LINK, ""));
    let report = fixture.log().expect("log");
    let work = fixture.read("work.md");
    assert!(
        work.contains(
            " — ✕ Failed · [[agents/2026/demo-1|demo-1]] · Tests failed\n"
        ),
        "{work}"
    );
    assert!(
        work.contains("**Run:** Plan · 41m · stopped at 2/4\n"),
        "{work}"
    );
    assert!(work.contains("**Missed:** 2 of your edits\n"), "{work}");
    assert!(!work.contains("**Check:**"), "{work}");
    assert_eq!(report.recipe_logged, RecipeLogged::None);
    assert_eq!(report.task_recipe, TaskRecipe::None);
    assert_eq!(fixture.runs()[0].block, LoggedBlock::None);
}

#[test]
fn the_recipe_that_ran_is_logged_and_a_draft_stays() {
    let ran = with_recipe(REVIEW, "", RECIPE);
    let no_recipe =
        REVIEW.replace("progress: 2/4\n", "progress: 2/4\nrecipe: none\n");
    let changed = "progress: 2/4\ntask_block_changed: true\n";
    // An older Bob dropped the saved block and kept its revision.
    let lost = ran.replace(&format!("```sase\n{RECIPE}\n```\n"), "");
    let own = block("", RECIPE);
    let draft = block("", "#plan Now JSON.");
    let elsewhere = block(" @apollo", RECIPE);
    let broken = "\t```sase\n\tone\n\t```\n\t```sase\n\ttwo\n\t```\n";
    let logged = saved(None, RECIPE);
    let (yes, no) = (true, false);
    for (note, below, keep, entry, how, task) in [
        // Saved, and equal to the task's block.
        (&ran, own.as_str(), no, &logged, "saved", "removed"),
        (&ran, &own, yes, &logged, "saved", "kept"),
        // Saved, and different: the next draft, on another machine, broken,
        // or gone.
        (&ran, &draft, no, &logged, "saved", "kept"),
        (&ran, &elsewhere, no, &logged, "saved", "kept"),
        (&ran, broken, no, &logged, "saved", "kept"),
        (&ran, "", no, &logged, "saved", "none"),
        // Claimed without a block: a later draft stays and is never logged.
        (&no_recipe, &draft, no, &LoggedBlock::None, "none", "kept"),
        (
            &no_recipe.replace("progress: 2/4\n", changed),
            &draft,
            no,
            &LoggedBlock::None,
            "none",
            "kept",
        ),
        (&no_recipe, "", no, &LoggedBlock::None, "none", "none"),
        // Not saved, and nobody saw it change.
        (&REVIEW.to_owned(), &own, no, &logged, "copied", "kept"),
        (
            &REVIEW.to_owned(),
            "",
            no,
            &LoggedBlock::None,
            "none",
            "none",
        ),
        (&lost, &own, no, &logged, "copied", "kept"),
        // Not saved, and the task has another one.
        (
            &REVIEW.replace("progress: 2/4\n", changed),
            &draft,
            no,
            &LoggedBlock::NotSaved,
            "not_saved",
            "kept",
        ),
        (
            &lost,
            &draft,
            no,
            &LoggedBlock::NotSaved,
            "not_saved",
            "kept",
        ),
        (
            &REVIEW.to_owned(),
            broken,
            no,
            &LoggedBlock::NotSaved,
            "not_saved",
            "kept",
        ),
    ] {
        let fixture = Fixture::new(note, &work(LINK, below));
        let report = fixture
            .log_with("demo-1", None, keep, "2026-12-28 14:25")
            .expect("log");
        let after = fixture.read("work.md");
        assert_eq!(&fixture.runs()[0].block, entry, "{after}");
        assert_eq!(report.recipe_logged.as_str(), how, "{after}");
        assert_eq!(report.task_recipe.as_str(), task, "{after}");
        let own = if task == "kept" { below } else { "" };
        let head = work("", own);
        let head = head.split("- [ ] #task Neighbor").next().expect("head");
        assert!(after.starts_with(head), "{after}\n--- wants\n{head}");
    }
}

#[test]
fn a_crash_after_each_write_is_finished_by_a_repeat() {
    let note = with_recipe(REVIEW, "", RECIPE);
    let work_before = work(LINK, &block("", RECIPE));
    let whole = Fixture::new(&note, &work_before);
    whole.log().expect("log");
    let done = (whole.read(NOTE), whole.read("work.md"));
    drop(whole);

    let fixture = Fixture::new(&note, &work_before);
    {
        let _crash =
            TestEnvGuard::set(&[(FAIL_AFTER_NOTE_WRITE, Some("1".as_ref()))]);
        assert_eq!(fixture.log().expect_err("crash").code, "fault_injected");
    }
    assert_eq!(fixture.read(NOTE), done.0);
    assert_eq!(
        fixture.read("work.md"),
        work_before,
        "the link is still there"
    );
    // The owner may settle the run before anybody presses the key again.
    let settled = done.0.replace("state: review\n", "state: dropped\n");
    fixture.write(NOTE, &settled);
    let report = fixture.again().expect("repeat");
    assert!(report.changed);
    assert_eq!(
        report.result,
        RunResult::Done,
        "the state it was logged with"
    );
    assert_eq!(report.task_recipe, TaskRecipe::Removed);
    assert_eq!(fixture.read(NOTE), settled);
    assert_eq!(fixture.read("work.md"), done.1, "the first stamp");
    drop(fixture);

    let fixture = Fixture::new(&note, &work_before);
    {
        let _crash =
            TestEnvGuard::set(&[(FAIL_AFTER_TASK_WRITE, Some("1".as_ref()))]);
        assert_eq!(fixture.log().expect_err("crash").code, "fault_injected");
    }
    assert!(!fixture.again().expect("repeat").changed);
    assert_eq!((fixture.read(NOTE), fixture.read("work.md")), done);
}

#[test]
fn a_repeat_adds_no_second_entry_and_brings_no_deleted_one_back() {
    let fixture = Fixture::new(
        &with_recipe(REVIEW, "", RECIPE),
        &work(LINK, &block("", RECIPE)),
    );
    fixture.log().expect("log");
    // A merge can bring the link back, and the next run can use this recipe.
    let logged = fixture.read("work.md");
    let task = format!("{TASK} #agent");
    let back = logged.replacen(&task, &format!("{TASK}{LINK} #agent"), 1);
    let next = back.replacen(
        "^exports\n",
        &format!("^exports\n{}", block("", RECIPE)),
        1,
    );
    fixture.write("work.md", &next);
    let report = fixture.again().expect("repeat");
    assert_eq!(report.entry, EntryChange::Present);
    assert_eq!(report.task_recipe, TaskRecipe::Kept);
    assert_eq!(fixture.read("work.md"), next.replacen(LINK, "", 1));
    assert_eq!(fixture.runs().len(), 1);

    let emptied = work("", "");
    fixture.write("work.md", &emptied);
    let report = fixture.again().expect("repeat");
    assert_eq!(report.entry, EntryChange::Deleted);
    assert!(!report.changed);
    assert_eq!(fixture.read("work.md"), emptied);
}

#[test]
fn each_of_two_links_is_logged_by_itself() {
    let second = " [[agents/2026/demo-2|🤖 demo-2]]";
    let fixture = Fixture::new(REVIEW, &work(&format!("{LINK}{second}"), ""));
    let other = REVIEW.replace("demo-1", "demo-2").replace("req-1", "req-2");
    fixture.write("agents/2026/demo-2.md", &other);
    fixture.log().expect("first");
    let work = fixture.read("work.md");
    assert!(work.contains(&format!("{TASK}{second} #agent")), "{work}");
    fixture
        .log_with("demo-2", None, false, "2026-12-28 14:30")
        .expect("second");
    let work = fixture.read("work.md");
    assert!(work.contains(&format!("{TASK} #agent")), "{work}");
    let stems: Vec<String> = fixture
        .runs()
        .iter()
        .map(|run| run.stem().to_owned())
        .collect();
    assert_eq!(stems, ["demo-2", "demo-1"], "newest first");
}

#[test]
fn a_note_with_crlf_keeps_its_line_endings() {
    let crlf = |text: &str| text.replace('\n', "\r\n");
    let recipe = "#plan Build it.\n\nKeep the dates.";
    let below =
        format!("\t```sase\n\t{}\n\t```\n", recipe.replace('\n', "\n\t"));
    // The claim saved the payload with the endings of the task's note.
    let note = with_recipe(REVIEW, "", &crlf(recipe));
    let fixture = Fixture::new(&note, &crlf(&work(LINK, &below)));
    let report = fixture.log().expect("log");
    assert_eq!(report.task_recipe, TaskRecipe::Removed);
    let work = fixture.read("work.md");
    assert_eq!(work.matches('\n').count(), work.matches("\r\n").count());
    assert!(!work.contains("\r\r"), "{work:?}");
    assert_eq!(fixture.runs()[0].block, saved(None, &crlf(recipe)));
    assert_eq!(work.matches("```sase").count(), 1, "{work}");
    assert!(!fixture.again().expect("repeat").changed);
}

#[test]
fn a_task_in_the_agent_note_itself_gets_both_changes() {
    let note = REVIEW
        .replace("[[work#^exports]]", "[[demo-1#^exports]]")
        .replace(
            "## Notes\n",
            &format!("## Notes\n\n{TASK}{LINK} ^exports\n"),
        );
    let fixture = Fixture::new(&note, "# Work\n");
    let report = fixture.log().expect("log");
    assert_eq!(report.task, format!("{NOTE}#^exports"));
    let after = fixture.read(NOTE);
    assert!(after.contains("logged_at: "), "{after}");
    assert!(after.contains(&format!("{TASK} ^exports\n")), "{after}");
    assert!(after.contains("🤖 **AGENT LOG**"), "{after}");
    assert!(!fixture.again().expect("repeat").changed);
    assert_eq!(fixture.read(NOTE), after);
}
