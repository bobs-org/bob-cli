//! The question `bob task split`, `bob task restore --reopen`,
//! `bob projects reopen` and `bob bank flag` ask before they make a live
//! `#agent` request of a task that still has TODOs (`docs/task-todos.md`
//! §When Bob asks).
//!
//! A real run refuses unless `--agent-todos DIGEST` matches. A dry run
//! reports the same `agent_todo` object. Neither writes or commits anything.

use crate::support::*;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
};

const NOW: &str = "2026-12-23 10:00:00";
const LATER: &str = "2026-12-23 10:07:00";
const REQUIRED: &str = "agent_todo_confirmation_required";
const MISMATCH: &str = "agent_todo_confirmation_mismatch";
const AGENT_REFUSED: &str = "agent_request_refused";

const SPLIT: &[&str] = &["task", "split"];
const RESTORE: &[&str] = &["task", "restore"];
const REOPEN: &[&str] = &["projects", "reopen"];
const FLAG: &[&str] = &["bank", "flag"];

/// A vault in Git, with a remote, for one of the four commands.
struct Fixture {
    temp: TempDir,
    vault: PathBuf,
    config: PathBuf,
    command: &'static [&'static str],
}

impl Fixture {
    fn new(
        name: &str,
        command: &'static [&'static str],
        notes: &[(&str, &str)],
    ) -> Self {
        let temp = TempDir::new(&format!("bob-cli-todo-writes-{name}"));
        let (plain, _remote, _peer) = init_vault_sync_pair(&temp);
        // A quote and spaces, so that a printed command must quote.
        let vault = temp.path().join("it's a vault");
        fs::rename(plain, &vault).expect("rename vault");
        write_blocked_tasks_settings(&vault);
        write_file(&vault.join("2026/20261223.md"), "## Pomodoros\n");
        for (path, text) in notes {
            write_file(&vault.join(path), text);
        }
        let config = temp.path().join("config.yml");
        write_file(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");
        let fixture = Self {
            temp,
            vault,
            config,
            command,
        };
        fixture.commit_all();
        fixture
    }

    fn commit_all(&self) {
        git_in(&self.vault, ["add", "-A"]);
        git_in(&self.vault, ["commit", "-q", "-m", "fixture"]);
        git_in(&self.vault, ["push", "-q"]);
    }

    fn env<'a>(&self, command: &'a mut Command, now: &str) -> &'a mut Command {
        let home = self.temp.path().join("home");
        fs::create_dir_all(&home).expect("create isolated home");
        command
            .env("HOME", home)
            .env("BOB_DAY_FILE", self.vault.join("2026/20261223.md"))
            .env("BOB_NOW", now)
            .env("BOB_CONFIG_FILE", &self.config)
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&self.temp))
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .env("HOSTNAME", "apollo")
            .env_remove("BOB_TEST_AGENT_NAME")
    }

    fn bob(&self, args: &[&str], now: &str) -> Command {
        let mut command = bob_command();
        command.args(self.command).args(args);
        self.env(&mut command, now).env("BOB_DIR", &self.vault);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.bob(&[&["-f", "json"], args].concat(), NOW)
            .output()
            .expect("run bob")
    }

    fn head(&self) -> String {
        stdout(&git_in(&self.vault, ["rev-parse", "HEAD"]))
    }

    /// Run something that must leave every note and commit as it is.
    fn untouched<T>(&self, run: impl FnOnce() -> T) -> T {
        let (files, head) = (tree_files(&self.vault), self.head());
        let result = run();
        assert!(tree_files(&self.vault) == files, "a note changed");
        assert_eq!(self.head(), head, "something was committed");
        result
    }

    fn subject(&self) -> String {
        stdout(&git_in(&self.vault, ["log", "-1", "--format=%s"]))
            .trim()
            .to_owned()
    }

    /// The JSON of a dry run, which must succeed and write nothing.
    fn preview(&self, args: &[&str]) -> Value {
        let args = [&["--dry-run"], args].concat();
        let json = json_of(&self.untouched(|| self.run(&args)), 0);
        assert_eq!(json["ok"], true, "{json}");
        json
    }

    /// The JSON of a refused real run, which must write nothing.
    fn refused(&self, args: &[&str]) -> Value {
        let json = json_of(&self.untouched(|| self.run(args)), 1);
        assert_eq!(json["ok"], false, "{json}");
        json
    }

    /// Preview and refuse one write, and return the one report both show.
    fn asks(&self, args: &[&str]) -> Value {
        let mut preview = self.preview(args)["agent_todo"].take();
        assert!(preview.is_object(), "{args:?} should ask");
        let mut refused = self.refused(args);
        assert_eq!(code(&refused), REQUIRED, "{refused}");
        let mut report = refused["agent_todo"].take();
        if self.command == FLAG && preview["tasks"][0]["block_id"] != "old" {
            // Every run mints another ID for the task it would create.
            let minted = preview["tasks"][0]["block_id"].take();
            assert_ne!(report["tasks"][0]["block_id"].take(), minted);
        }
        assert_eq!(report, preview, "{args:?}");
        preview
    }

    /// Write something that must not ask, and return its JSON.
    fn quiet(&self, args: &[&str]) -> Value {
        let preview = self.preview(args);
        assert!(preview.get("agent_todo").is_none(), "{preview}");
        self.write(args)
    }

    fn write(&self, args: &[&str]) -> Value {
        let json = json_of(&self.run(args), 0);
        assert_eq!(json["ok"], true, "{json}");
        assert!(json.get("agent_todo").is_none(), "{json}");
        json
    }

    /// A signed agent is refused before any question, digest or not.
    fn refuses_agents(&self, args: &[&str]) {
        let digest = self.asks(args)["digest"].take();
        let digest = digest.as_str().expect("digest");
        for extra in [&["--dry-run"][..], &[], &["-A", digest]] {
            let args = [&["-f", "json"], extra, args].concat();
            let mut command = self.bob(&args, NOW);
            command.env("BOB_TEST_AGENT_NAME", "worker.7");
            let output = self.untouched(|| command.output().expect("run bob"));
            // `bob bank flag` exits 2 on every refusal but the question.
            let status = if self.command == FLAG { 2 } else { 1 };
            let json = json_of(&output, status);
            assert_eq!(code(&json), AGENT_REFUSED, "{args:?} {json}");
            assert!(json.get("agent_todo").is_none(), "{json}");
        }
    }

    /// Run a printed rerun line in a shell, away from the vault. Only the
    /// line itself names the vault.
    fn paste(&self, line: &str, now: &str) -> Output {
        self.env(&mut pasted_command(&self.temp, line), now)
            .output()
            .expect("run the printed command")
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.vault.join(note)).expect("read note")
    }

    /// Edit a note and commit it, so the pre-sync has nothing to record.
    fn edit(&self, note: &str, from: &str, to: &str) {
        let text = self.read(note);
        assert!(text.contains(from), "{text}");
        write_file(&self.vault.join(note), &text.replace(from, to));
        self.commit_all();
    }
}

fn json_of(output: &Output, status: i32) -> Value {
    assert_eq!(
        output.status.code(),
        Some(status),
        "{}",
        format_output(output)
    );
    serde_json::from_str(stdout(output).trim())
        .unwrap_or_else(|error| panic!("{error}: {}", format_output(output)))
}

/// The error code, wherever the command's envelope keeps it.
fn code(json: &Value) -> &str {
    ["error", "refusal"]
        .iter()
        .find_map(|envelope| json[envelope]["code"].as_str())
        .unwrap_or_else(|| panic!("no code: {json}"))
}

fn text<'a>(json: &'a Value, field: &str) -> &'a str {
    json[field].as_str().expect("a string field")
}

/// `(path, block ID, count)` of each task the report lists.
fn tasks(report: &Value) -> Vec<(&str, Option<&str>, u64)> {
    let tasks = report["tasks"].as_array().expect("tasks");
    tasks
        .iter()
        .map(|task| {
            let count = task["count"].as_u64().expect("count");
            (text(task, "path"), task["block_id"].as_str(), count)
        })
        .collect()
}

/// The line of the note that each listed task names, once it is written.
fn named_lines(fx: &Fixture, report: &Value) -> Vec<String> {
    let tasks = report["tasks"].as_array().expect("tasks");
    tasks
        .iter()
        .map(|task| {
            let line = task["line"].as_u64().expect("line") as usize;
            let note = fx.read(text(task, "path"));
            note.lines().nth(line - 1).expect("line").to_owned()
        })
        .collect()
}

// ------------------------------------------------------------ bob task split

const UPGRADE: &str = concat!(
    "- [ ] #task Upgrade Postgres [created:: 2026-10-20] ^upgrade\n",
    "  - TODO: choose a host #agent\n",
    "  - Write the runbook #agent\n",
    "    - TODO(bryan): name the owner\n",
    "    - TODO: pick a day\n",
    "  - Run the benchmarks #agent\n",
    "  - TODO: ping Alice\n",
);

#[test]
fn split_asks_before_a_tagged_bullet_becomes_a_request() {
    let fx = Fixture::new("split", SPLIT, &[("db.md", UPGRADE)]);
    let args = ["db:upgrade", "-n", "1"];
    let report = fx.asks(&args);
    assert_eq!(report["title"], "Split into an #agent task with 1 TODO?");
    assert_eq!(report["subtitle"], "db.md · TODO: choose a host");
    assert_eq!(
        report["consequence"],
        "Splitting makes a live agent request and keeps the TODO in the task."
    );
    assert_eq!(report["armed_count"], 1);
    assert_eq!(report["total"], 1);
    assert_eq!(
        report["tasks"][0]["excerpts"],
        json!(["TODO: choose a host #agent"])
    );

    let stale = fx.refused(&[&args[..], &["-A", "deadbeefdead"]].concat());
    assert_eq!(code(&stale), MISMATCH);
    assert_eq!(stale["agent_todo"]["digest"], report["digest"]);

    let digest = text(&report, "digest");
    let written = fx.write(&[&args[..], &["-A", digest]].concat());
    assert_eq!(written["applied_paths"], json!(["db.md"]));
    assert_eq!(fx.subject(), "bob task split db.md (1 task)");
    let line = &named_lines(&fx, &report)[0];
    assert!(
        line.starts_with("- [ ] #task TODO: choose a host "),
        "{line}"
    );
    assert!(line.contains(" #agent "), "{line}");
    // The bytes are those of a split that has nothing to ask.
    let twin = UPGRADE.replacen("TODO: choose", "Todo: choose", 1);
    let twin = Fixture::new("split-twin", SPLIT, &[("db.md", &twin)]);
    twin.quiet(&args);
    assert_eq!(
        fx.read("db.md"),
        twin.read("db.md").replace("Todo: choose", "TODO: choose")
    );
}

#[test]
fn split_counts_children_and_every_new_request() {
    let fx = Fixture::new("split-many", SPLIT, &[("db.md", UPGRADE)]);
    let one = fx.asks(&["db:upgrade", "-n", "2"]);
    assert_eq!(one["title"], "Split into an #agent task with 2 TODOs?");
    assert_eq!(
        one["tasks"][0]["excerpts"],
        json!(["TODO(bryan): name the owner", "TODO: pick a day"])
    );

    let args = ["db:upgrade", "-n", "1", "-n", "2", "-n", "3", "-n", "4"];
    let many = fx.asks(&args);
    assert_eq!(many["title"], "Split into 3 #agent tasks with 3 TODOs?");
    assert_eq!(many["subtitle"], "2 of 3 tasks have TODOs");
    assert_eq!(many["armed_count"], 3);
    // One approval covers one set: neither digest stands for the other.
    let other = text(&one, "digest");
    let refused = fx.refused(&[&args[..], &["-A", other]].concat());
    assert_eq!(code(&refused), MISMATCH);
    fx.write(&[&args[..], &["-A", text(&many, "digest")]].concat());
    let lines = named_lines(&fx, &many);
    assert!(lines[0].contains("#task TODO: choose a host"), "{lines:?}");
    assert!(lines[1].contains("#task Write the runbook"), "{lines:?}");
}

#[test]
fn split_stays_quiet_without_a_new_request_that_has_todos() {
    let fx = Fixture::new(
        "split-quiet",
        SPLIT,
        &[(
            "db.md",
            concat!(
                "- [ ] #task Upgrade Postgres #agent ^upgrade\n",
                "  - TODO: ping Alice\n",
                "  - Run the benchmarks #agent\n",
                "  - Ask #agents about `TODO: x`\n",
                "    - TODO: no tag on this one\n",
                "  - Group the leftovers\n",
                "    - [ ] #task Old request #agent ^old\n",
                "      - TODO: already armed\n",
            ),
        )],
    );
    // Untagged, tagged without a TODO, a near miss, and an armed subtask
    // that only moves along. The owner is armed already.
    for bullet in ["ping Alice", "benchmarks", "Ask #agents", "leftovers"] {
        fx.quiet(&["db:upgrade", "-m", bullet]);
    }
    // A digest with nothing to confirm is ignored.
    write_file(&fx.vault.join("ops.md"), "- [ ] #task Ops ^ops\n  - Note\n");
    fx.commit_all();
    fx.write(&["ops:ops", "-n", "1", "-A", "deadbeefdead"]);
}

#[test]
fn split_names_a_carried_requirement() {
    let fx = Fixture::new(
        "split-carry",
        SPLIT,
        &[(
            "db.md",
            concat!(
                "- [ ] #task Upgrade Postgres ^upgrade\n",
                "  - [ ] TODO: choose a host #agent\n",
                "  - [ ] Migrate the data\n",
                "    - [ ] Dump it #agent\n",
                "      - TODO: where to\n",
                "  - Announce it #agent\n",
                "    - TODO: when\n",
            ),
        )],
    );
    let carried = fx.asks(&["db:upgrade", "-m", "choose a host"]);
    assert_eq!(carried["title"], "Carry into an #agent task with 1 TODO?");
    let nested = fx.asks(&["db:upgrade", "-m", "Dump it"]);
    assert_eq!(nested["title"], "Carry into an #agent task with 1 TODO?");
    // Two gestures at once are described by what they share.
    let args = ["db:upgrade", "-m", "choose a host", "-m", "Announce"];
    let mixed = fx.asks(&args);
    assert_eq!(mixed["title"], "Arm #agent on 2 tasks with 2 TODOs?");
    fx.write(&[&args[..], &["-A", text(&mixed, "digest")]].concat());
}

#[test]
fn split_binds_the_owner_and_the_whole_text() {
    let fx = Fixture::new(
        "split-binds",
        SPLIT,
        &[("db.md", UPGRADE), ("ops.md", UPGRADE)],
    );
    // The same words in another note are another task.
    let db = fx.asks(&["db:upgrade", "-n", "2"]);
    let ops = fx.asks(&["ops:upgrade", "-n", "2"]);
    assert_ne!(db["digest"], ops["digest"]);

    let digest = text(&db, "digest");
    let args = ["db:upgrade", "-n", "2", "-A", digest];
    fx.edit("db.md", "TODO: pick a day", "TODO: pick a week");
    let refused = fx.refused(&args);
    assert_eq!(code(&refused), MISMATCH, "{refused}");
    assert_eq!(refused["agent_todo"]["total"], 2);
    // Text that is no TODO, and lines that move, need no new look.
    fx.edit("db.md", "TODO: pick a week", "TODO: pick a day");
    fx.edit("db.md", "- [ ] #task Up", "# Databases\n\n- [ ] #task Up");
    fx.edit(
        "db.md",
        "    - TODO: pick",
        "    - a note\n    - TODO: pick",
    );
    fx.write(&args);
}

#[test]
fn split_prints_a_command_that_confirms() {
    let fx = Fixture::new("split-paste", SPLIT, &[("db.md", UPGRADE)]);
    let args = ["db:upgrade", "-m", "choose a host", "--offline"];
    let output = fx.untouched(|| fx.bob(&args, NOW).output().expect("run bob"));
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert_eq!(
        stderr(&output).lines().next(),
        Some(
            "✗ apply: this command splits into an #agent task with 1 TODO; \
             finish it, or pass --agent-todos with the preview digest"
        )
    );
    let card = stdout(&output);
    assert!(card.trim_start().starts_with("⚠  Split into an"), "{card}");
    assert_text_order(
        &card,
        &[
            "TODO: choose a host",
            "Nothing was written.",
            "Confirm with: BOB_DIR='",
        ],
    );
    let (_, line) = card.split_once("Confirm with: ").expect("a command");
    assert!(!line.contains("--dry-run"), "{line}");
    assert!(line.contains("--offline"), "{line}");
    // A minute later the same words still confirm it.
    assert_success(&fx.paste(line.trim(), LATER));
    assert_eq!(fx.subject(), "bob task split db.md (1 task)");

    // A human dry run shows the plan, then the card.
    let output = fx
        .bob(&["-d", "db:upgrade", "-m", "runbook"], NOW)
        .output()
        .expect("run bob");
    assert_success(&output);
    assert_text_order(
        &stdout(&output),
        &["Would split", "⚠  Split into an #agent task with 2 TODOs?"],
    );
    assert!(!stdout(&output).contains("Nothing was written."));
}

#[test]
fn split_refuses_a_signed_agent_first() {
    let fx = Fixture::new("split-agent", SPLIT, &[("db.md", UPGRADE)]);
    fx.refuses_agents(&["db:upgrade", "-n", "1"]);
}

// ---------------------------------------------------------- bob task restore

const WORK: &str = concat!(
    "---\ntype: [[area]]\ndone_tasks: \"[[done/work_done]]\"\n---\n",
    "## Tasks\n\n",
    "- [ ] #task Something else ^build\n",
);

const ARCHIVE: &str = concat!(
    "---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n\n",
    "- [x] #task Fix the build #agent [completion:: 2026-12-14] ^build\n",
    "\t- TODO: find the flake\n",
    "- [x] #task Plain chore [completion:: 2026-12-14] ^plain\n",
    "\t- TODO: nobody is asked\n",
    "\t- [x] #task Tagged child #agent [completion:: 2026-12-14] ^child\n",
    "\t\t- TODO: it stays closed\n",
    "- [-] #task Ship the docs #agent [cancelled:: 2026-12-14] ^docs\n",
    "- [ ] #task Still armed #agent ^armed\n",
    "\t- TODO: it was a request all along\n",
    "- [x] #task Water the plants #agent [completion:: 2026-12-10]\n",
    "\t- TODO: which plants\n",
    "- [x] #task Water the plants #agent [completion:: 2026-12-11]\n",
    "\t- TODO: which plants\n",
);

fn restore_fixture(name: &str) -> Fixture {
    let notes = [("work.md", WORK), ("done/work_done.md", ARCHIVE)];
    Fixture::new(name, RESTORE, &notes)
}

#[test]
fn restore_asks_before_it_reopens_a_request() {
    let fx = restore_fixture("restore");
    let args = ["-r", "-b", "build", "done/work_done"];
    let report = fx.asks(&args);
    assert_eq!(report["title"], "Reopen #agent task with 1 TODO?");
    assert_eq!(report["subtitle"], "work.md · Fix the build");
    assert_eq!(
        report["consequence"],
        "Reopening makes a live agent request and keeps the TODO in the task."
    );
    // The destination already has `^build`, so the task gets a new ID.
    let renamed = report["tasks"][0]["block_id"].as_str().expect("ID");
    assert_ne!(renamed, "build");

    let written =
        fx.write(&[&args[..], &["-A", text(&report, "digest")]].concat());
    assert_eq!(written["moves"][0]["new_block_id"], renamed);
    assert_eq!(
        fx.subject(),
        "bob task restore done/work_done.md -> work.md (1 task)"
    );
    assert_eq!(
        named_lines(&fx, &report),
        [format!("- [ ] #task Fix the build #agent ^{renamed}")]
    );
    let work = fx.read("work.md");
    assert!(work.contains("\t- TODO: find the flake\n"), "{work}");
}

#[test]
fn restore_binds_the_archived_task_not_its_new_id() {
    let fx = restore_fixture("restore-binds");
    let args = ["-r", "-b", "build", "done/work_done"];
    let first = fx.asks(&args);
    // The ID the task lands on may change until the run that restores it.
    let id = text(&first["tasks"][0], "block_id").to_owned();
    fx.edit(
        "work.md",
        "^build\n",
        &format!("^build\n- [ ] #task X ^{id}\n"),
    );
    let second = fx.asks(&args);
    assert_ne!(second["tasks"][0]["block_id"], json!(id));
    assert_eq!(second["digest"], first["digest"]);

    // Two tasks can share their words. Each one is its own request.
    let of = |day: &str| {
        let day = format!("[completion:: {day}]");
        fx.asks(&["-r", "-m", &day, "done/work_done"])
    };
    let (one, two) = (of("2026-12-10"), of("2026-12-11"));
    assert_eq!(tasks(&one), [("work.md", None, 1)]);
    assert_eq!(one["title"], two["title"]);
    assert_ne!(one["digest"], two["digest"]);
}

#[test]
fn restore_reports_where_a_regrouped_task_lands() {
    let fx = restore_fixture("restore-regroup");
    // A future schedule blocks the task, so settling files it elsewhere.
    fx.edit(
        "done/work_done.md",
        "[completion:: 2026-12-10]",
        "[scheduled:: 2027-02-01] [completion:: 2026-12-10]",
    );
    let args = [
        "-r",
        "-m",
        "2026-12-10",
        "-b",
        "build",
        "-b",
        "docs",
        "done/work_done",
    ];
    let report = fx.asks(&args);
    assert_eq!(report["title"], "Reopen 3 #agent tasks with 2 TODOs?");
    assert_eq!(report["subtitle"], "2 of 3 tasks have TODOs");
    fx.write(&[&args[..], &["-A", text(&report, "digest")]].concat());
    let mut lines = named_lines(&fx, &report);
    lines.sort();
    assert!(lines[0].starts_with("- [ ] #task Fix the build #agent"));
    assert!(lines[1].starts_with("- [?] #task Water the plants #agent"));
}

#[test]
fn restore_stays_quiet_unless_it_reopens_a_request_with_todos() {
    let fx = restore_fixture("restore-quiet");
    // Restored closed, untagged with a closed tagged child, tagged without a
    // TODO, and one that was a live request in the archive already.
    fx.quiet(&["-b", "build", "done/work_done"]);
    for id in ["plain", "docs", "armed"] {
        fx.quiet(&["-r", "-b", id, "done/work_done"]);
    }
    let work = fx.read("work.md");
    assert!(work.contains("- [x] #task Fix the build #agent"), "{work}");
    assert!(work.contains("\t- [x] #task Tagged child #agent"), "{work}");
}

#[test]
fn restore_prints_a_command_that_confirms() {
    let fx = restore_fixture("restore-paste");
    let args = ["-r", "-m", "Fix the build", "-d", "work", "done/work_done"];
    let output = fx.bob(&args, NOW).output().expect("run bob");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert_eq!(
        stderr(&output).lines().next(),
        Some(
            "✗ apply: this command reopens an #agent task with 1 TODO; \
             finish it, or pass --agent-todos with the preview digest"
        ),
        "{}",
        format_output(&output)
    );
    let card = stdout(&output);
    let (_, line) = card.split_once("Confirm with: ").expect("a command");
    assert_success(&fx.paste(line.trim(), LATER));
    assert!(fx
        .read("work.md")
        .contains("- [ ] #task Fix the build #agent"));
    // An online run publishes what it wrote.
    let remote = stdout(&git_in(&fx.vault, ["rev-parse", "origin/master"]));
    assert_eq!(remote, fx.head());
}

#[test]
fn restore_refuses_a_signed_agent_first() {
    let fx = restore_fixture("restore-agent");
    fx.refuses_agents(&["-r", "-b", "build", "done/work_done"]);
}

// -------------------------------------------------------- bob projects reopen

/// A project with a tagged task, and `child` under its own `^prj` task.
fn launch(prj: &str, child: &str) -> String {
    format!(
        concat!(
            "---\ntype: [[project]]\nstatus: wip\n---\n\n",
            "- [ ] #task {prj} ^prj\n{child}\n",
            "## Notes\n\n- TODO: the note is not the task\n\n",
            "## Tasks\n\n",
            "- [ ] #task Write the draft #agent ^draft\n",
            "\t- TODO: find a title\n",
        ),
        prj = prj,
        child = child,
    )
}

/// The same project, canceled together with its work.
fn reopen_fixture(name: &str, prj: &str, child: &str) -> Fixture {
    let note = launch(prj, child);
    let fx = Fixture::new(name, REOPEN, &[("Launch.md", &note)]);
    let mut cancel = bob_command();
    cancel
        .args(["projects", "cancel", "Launch", "-b"])
        .arg(&fx.vault);
    let output = fx
        .env(&mut cancel, NOW)
        .env("BOB_DIR", &fx.vault)
        .output()
        .expect("cancel");
    assert_success(&output);
    assert!(fx.read("Launch.md").contains("- [-] #task Write the draft"));
    fx
}

const OPEN_POINT: &str = "\t- TODO: pick a date\n";

#[test]
fn reopen_asks_about_the_project_task_only() {
    let fx = reopen_fixture("reopen", "Ship the launch #agent", OPEN_POINT);
    let report = fx.asks(&["Launch"]);
    assert_eq!(report["title"], "Reopen #agent task with 1 TODO?");
    assert_eq!(report["subtitle"], "Launch.md · Ship the launch");
    // The draft comes back as a request too, but nobody reopened it.
    assert_eq!(report["armed_count"], 1);
    assert_eq!(tasks(&report), [("Launch.md", Some("prj"), 1)]);

    let refused = fx.refused(&["Launch"]);
    assert_eq!(refused["refusal"]["code"], REQUIRED);
    assert!(refused.get("error").is_none(), "{refused}");

    let digest = text(&report, "digest");
    fx.edit("Launch.md", "pick a date", "pick a day");
    let stale = fx.refused(&["Launch", "-A", digest]);
    assert_eq!(stale["refusal"]["code"], MISMATCH);
    fx.edit("Launch.md", "pick a day", "pick a date");

    let written = fx.write(&["Launch", "-A", digest]);
    assert_eq!(written["restore"]["tasks"], 1);
    assert_eq!(fx.subject(), "projects: reopen Launch, restoring 1 task");
    let line = &named_lines(&fx, &report)[0];
    assert!(line.starts_with("- [ ] #task Ship the launch #agent"));
    let note = fx.read("Launch.md");
    assert!(
        note.contains("- [ ] #task Write the draft #agent"),
        "{note}"
    );
}

#[test]
fn reopen_stays_quiet_without_a_tagged_project_that_has_todos() {
    for (name, prj, child) in [
        // Its cascade still restores a tagged task that has a TODO.
        ("reopen-untagged", "Ship the launch", OPEN_POINT),
        ("reopen-no-todo", "Ship the launch #agent", "\t- a note\n"),
        ("reopen-resolved", "Ship it #agent", "\t- `TODO: x`\n"),
    ] {
        let fx = reopen_fixture(name, prj, child);
        fx.quiet(&["Launch"]);
        let note = fx.read("Launch.md");
        assert!(
            note.contains("- [ ] #task Write the draft #agent"),
            "{note}"
        );
    }
}

#[test]
fn reopen_prints_a_command_that_confirms() {
    let fx = reopen_fixture("reopen-paste", "Ship it #agent", OPEN_POINT);
    let output = fx.bob(&["Launch", "-o"], NOW).output().expect("run bob");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert_eq!(
        stderr(&output).lines().next(),
        Some(
            "✗ this command reopens an #agent task with 1 TODO; finish it, \
             or pass --agent-todos with the preview digest"
        )
    );
    let card = stdout(&output);
    assert!(card.contains("Nothing was written."), "{card}");
    let (_, line) = card.split_once("Confirm with: ").expect("a command");
    assert!(line.contains(" --offline "), "{line}");
    assert_success(&fx.paste(line.trim(), LATER));
    assert_eq!(fx.subject(), "projects: reopen Launch, restoring 1 task");

    let fx = reopen_fixture("reopen-dry", "Ship it #agent", OPEN_POINT);
    let output = fx.bob(&["Launch", "-d"], NOW).output().expect("run bob");
    assert_success(&output);
    assert_text_order(
        &stdout(&output),
        &[
            "dry run:",
            "⚠  Reopen #agent task with 1 TODO?",
            "Confirm with:",
        ],
    );
}

#[test]
fn reopen_refuses_a_signed_agent_first() {
    let fx = reopen_fixture("reopen-agent", "Ship it #agent", OPEN_POINT);
    fx.refuses_agents(&["Launch"]);
}

// ------------------------------------------------------------ bob bank flag

const CALL: &str = "Call the bank #agent TODO: which card?";
const RETA: &str = "- [ ] $4.79 Amazon Reta ^bank-a1b2c3d4";
const CAFE: &str = "- [ ] $8.00 Corner Cafe ^bank-0ca11fee";

fn flag_fixture(name: &str, tasks: &str) -> Fixture {
    let month = format!(
        "---\nmonth: 2026-12\n---\n\n# 🏦 December 2026\n\n\
         ## Tue Dec 22\n{RETA}\n{CAFE}\n"
    );
    let cash = format!("---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n{tasks}");
    Fixture::new(
        name,
        FLAG,
        &[
            ("bank.md", "---\nparent: \"[[cash]]\"\n---\n\n# 🏦 Bank\n"),
            ("bank/2026-12.md", &month),
            ("cash.md", &cash),
        ],
    )
}

/// What the Bank Flag Card sends, for the first row.
fn flag_request(title: &str) -> String {
    json!({
        "schema_version": 1,
        "title": title,
        "route": "cash",
        "rows": [{
            "path": "bank/2026-12.md",
            "line": 8,
            "line_text": RETA,
            "bank_id": "a1b2c3d4",
        }],
    })
    .to_string()
}

/// Run a command that reads `text` from a pipe.
fn feed(command: &mut Command, text: &str) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(text.as_bytes()).expect("write stdin");
    drop(stdin);
    child.wait_with_output().expect("wait")
}

#[test]
fn flag_asks_before_it_creates_a_request() {
    let fx = flag_fixture("flag", "");
    let args = ["a1b2c3d4", "-t", CALL];
    let report = fx.asks(&args);
    assert_eq!(report["title"], "Arm #agent with 1 TODO?");
    assert_eq!(report["consequence"], "Arming keeps the TODO in the task.");
    assert_eq!(report["armed_count"], 1);
    assert_eq!(report["tasks"][0]["path"], "cash.md");
    assert_eq!(report["tasks"][0]["excerpts"], json!(["TODO: which card?"]));
    // The ID differs on every run, and the digest does not.
    let digest = text(&report, "digest");
    assert_eq!(fx.asks(&args)["digest"], digest);

    // Another row makes the same task; another marker does not.
    let other = ["a1b2c3d4", "-t", "Call the bank #agent TODO: which branch?"];
    let refused = fx.refused(&[&other[..], &["-A", digest]].concat());
    assert_eq!(code(&refused), MISMATCH);
    assert_eq!(
        refused["agent_todo"]["tasks"][0]["excerpts"],
        json!(["TODO: which branch?"])
    );

    let written = fx.write(&[&args[..], &["-A", digest]].concat());
    assert_eq!(written["task"]["created"], true);
    let line = &named_lines(&fx, &report)[0];
    assert!(line.starts_with(&format!("- [ ] #task {CALL} ")), "{line}");
    let id = text(&written["task"], "id");
    assert!(line.ends_with(&format!("^{id}")), "{line}");
    assert!(fx
        .read("bank/2026-12.md")
        .contains(&format!("[[cash#^{id}|⚑]]")));
}

#[test]
fn flag_counts_the_note_and_the_rows_of_the_task() {
    let fx = flag_fixture("flag-note", "");
    fx.edit(
        "bank/2026-12.md",
        " Corner Cafe ",
        " Corner Cafe — TODO: whose lunch ",
    );
    let report = fx.asks(&[
        "a1b2c3d4",
        "0ca11fee",
        "-t",
        "Call the bank #agent",
        "-n",
        "TODO(bryan): find the receipt",
    ]);
    assert_eq!(report["title"], "Arm #agent with 2 TODOs?");
    assert_eq!(report["subtitle"], "cash.md · Call the bank");
    assert_eq!(
        report["tasks"][0]["excerpts"],
        json!(["TODO(bryan): find the receipt", "TODO: whose lunch"])
    );
}

#[test]
fn flag_stays_quiet_without_a_request_that_has_todos() {
    for (name, extra) in [
        (
            "flag-untagged",
            &["-t", "Call the bank TODO: which card?"][..],
        ),
        ("flag-no-todo", &["-t", "Call the bank #agent"]),
        ("flag-code", &["-t", "Call the bank #agent about `TODO: x`"]),
        // A tag in a note under an explicit title arms nothing.
        ("flag-child", &["-t", "Call", "-n", "TODO: ask #agent"]),
        // A digest with nothing to confirm is ignored.
        ("flag-ignored", &["-A", "deadbeefdead"]),
    ] {
        flag_fixture(name, "").quiet(&[&["a1b2c3d4"], extra].concat());
    }
}

#[test]
fn flag_asks_when_an_append_retitles_the_task_into_a_request() {
    let fx = flag_fixture("flag-append", "");
    let first = fx.quiet(&["a1b2c3d4"]);
    fx.commit_all();
    // The title is still the generated one, so the note becomes part of it.
    let target = format!("cash#^{}", text(&first["task"], "id"));
    let args = ["0ca11fee", "-a", &target, "-n", CALL];
    let preview = fx.preview(&args)["agent_todo"].take();
    assert_eq!(preview["title"], "Arm #agent with 2 TODOs?");
    let refused = fx.refused(&args);
    assert_eq!(code(&refused), REQUIRED);
    assert_eq!(refused["agent_todo"], preview);
    let digest = text(&preview, "digest");
    fx.write(&[&args[..], &["-A", digest]].concat());
    let line = &named_lines(&fx, &preview)[0];
    assert!(line.contains("2 bank rows"), "{line}");
    assert!(line.contains(CALL), "{line}");
}

#[test]
fn flag_never_asks_about_a_task_that_is_armed_already() {
    for (name, title) in [
        ("flag-armed", "Call the bank #agent"),
        ("flag-armed-todo", CALL),
    ] {
        let task = format!("- [ ] #task {title} ^old\n");
        let fx = flag_fixture(name, &task);
        fx.quiet(&["a1b2c3d4", "-a", "cash#^old", "-n", "TODO: ask twice"]);
        assert!(fx.read("cash.md").contains("- TODO: ask twice"));
    }
}

#[test]
fn flag_prints_a_command_that_confirms() {
    let fx = flag_fixture("flag-paste", "");
    let args = ["a1b2c3d4", "0ca11fee", "-t", CALL, "-n", "it's both"];
    let output = fx.untouched(|| fx.bob(&args, NOW).output().expect("run bob"));
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert_eq!(
        stderr(&output).lines().next(),
        Some(
            "bob bank flag: this command arms #agent on a task with 1 TODO; \
             finish it, or pass --agent-todos with the preview digest \
             (agent_todo_confirmation_required)"
        )
    );
    let card = stdout(&output);
    assert_text_order(
        &card,
        &[
            "⚠  Arm #agent with 1 TODO?",
            "TODO: which card?",
            "Nothing was written.",
            "Confirm with: bob bank flag --agent-todos '",
        ],
    );
    let (_, line) = card.split_once("Confirm with: ").expect("a command");
    assert!(!line.contains("--format"), "{line}");
    assert!(
        line.trim_end().ends_with(" -- 'a1b2c3d4' '0ca11fee'"),
        "{line}"
    );

    // A human dry run shows the diffs, then the card.
    let dry = [&["-d"], &args[..]].concat();
    let output = fx.untouched(|| fx.bob(&dry, NOW).output().expect("run bob"));
    assert_success(&output);
    assert_text_order(
        &stdout(&output),
        &["+++ b/cash.md", "would flag 2 bank rows", "⚠  Arm #agent"],
    );
    assert!(!stdout(&output).contains("Nothing was written."));

    // A minute later the same words still confirm it.
    assert_success(&fx.paste(line.trim(), LATER));
    let cash = fx.read("cash.md");
    assert!(
        cash.contains(CALL) && cash.contains("- it's both"),
        "{cash}"
    );
}

#[test]
fn flag_asks_about_a_request_from_a_file() {
    let fx = flag_fixture("flag-file", "");
    let folder = fx.temp.path().join("it's here");
    write_file(&folder.join("request.json"), &flag_request(CALL));
    let args = ["-f", "json", "-i", "request.json"];
    let mut command = fx.bob(&args, NOW);
    command.current_dir(&folder);
    let output = fx.untouched(|| command.output().expect("run bob"));
    let refused = json_of(&output, 1);
    assert_eq!(code(&refused), REQUIRED);
    // The line works from any directory.
    let line = text(&refused["agent_todo"], "confirm");
    assert!(line.contains(" --format 'json' --input '/"), "{line}");
    let written = json_of(&fx.paste(line, LATER), 0);
    assert_eq!(written["task"]["title"], CALL);
}

#[test]
fn flag_asks_about_a_request_from_a_pipe() {
    let fx = flag_fixture("flag-pipe", "");
    let request = flag_request(CALL);
    let args = ["-f", "json", "-i", "-"];
    let output = fx.untouched(|| feed(&mut fx.bob(&args, NOW), &request));
    let refused = json_of(&output, 1);
    assert_eq!(code(&refused), REQUIRED);
    let line = text(&refused["agent_todo"], "confirm");
    assert!(line.ends_with(" --format 'json' --input -"), "{line}");
    // The same JSON goes in again. Another one is another task.
    let changed = flag_request("Call the bank #agent TODO: which branch?");
    let mut again = pasted_command(&fx.temp, line);
    let output = fx.untouched(|| feed(fx.env(&mut again, LATER), &changed));
    assert_eq!(code(&json_of(&output, 1)), MISMATCH);
    let mut again = pasted_command(&fx.temp, line);
    let written = json_of(&feed(fx.env(&mut again, LATER), &request), 0);
    assert_eq!(written["task"]["title"], CALL);
}

#[test]
fn flag_refuses_a_signed_agent_first() {
    let fx = flag_fixture("flag-agent", "- [ ] #task Old ^old\n");
    fx.refuses_agents(&["a1b2c3d4", "-t", CALL]);
    // Without a TODO there is no question, and still no new request.
    let args = ["-f", "json", "a1b2c3d4", "-t", "Call the bank #agent"];
    let mut command = fx.bob(&args, NOW);
    command.env("BOB_TEST_AGENT_NAME", "worker.7");
    let output = fx.untouched(|| command.output().expect("run bob"));
    assert_eq!(code(&json_of(&output, 2)), AGENT_REFUSED);
    // An agent may still flag rows for Bryan.
    let args = ["-f", "json", "a1b2c3d4", "-t", "Call TODO: which card?"];
    let mut command = fx.bob(&args, NOW);
    command.env("BOB_TEST_AGENT_NAME", "worker.7");
    json_of(&command.output().expect("run bob"), 0);
}
