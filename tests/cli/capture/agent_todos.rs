//! The question `bob capture` asks before it arms a task with TODOs.
//!
//! A real run that would put `#agent` on a task with an unfinished TODO
//! refuses unless `--agent-todos DIGEST` matches. A dry run reports the same
//! `agent_todo` object and writes nothing.

use crate::support::*;
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

const NOW: &str = "2026-12-22 10:00:00";
const LATER: &str = "2026-12-22 10:07:00";
const REQUIRED: &str = "agent_todo_confirmation_required";
const MISMATCH: &str = "agent_todo_confirmation_mismatch";
const SHIP: &str = concat!(
    "- [ ] #task Ship it ^ship\n",
    "\t- TODO: pick a host\n",
    "\t- TODO(bryan): name it\n",
);

const AREA: &str = "---\ntype: [[area]]\n---\n## Tasks\n";

struct Fixture {
    temp: TempDir,
    vault: PathBuf,
    config: PathBuf,
}

impl Fixture {
    fn new(name: &str, notes: &[(&str, &str)]) -> Self {
        let temp = TempDir::new(&format!("bob-cli-agent-todos-{name}"));
        let vault = temp.path().join("it's a vault");
        write_toggle_task_settings(&vault);
        write_file(
            &vault.join("2026/20261222.md"),
            "## Pomodoros\n- [ ] () — WORK\n",
        );
        for (path, text) in notes {
            write_file(&vault.join(path), text);
        }
        let config = temp.path().join("config.yml");
        write_file(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");
        Self {
            temp,
            vault,
            config,
        }
    }

    fn env<'a>(&self, command: &'a mut Command, now: &str) -> &'a mut Command {
        command
            .env("BOB_DAY_FILE", self.vault.join("2026/20261222.md"))
            .env("BOB_NOW", now)
            .env("BOB_CONFIG_FILE", &self.config)
            .env("NO_COLOR", "1")
            .env("HOSTNAME", "apollo")
            .env_remove("BOB_TEST_AGENT_NAME")
    }

    fn command(&self, flags: &[&str], draft: &str, now: &str) -> Command {
        let mut command = bob_command();
        command.arg("capture").arg("-b").arg(&self.vault);
        command.args(flags).arg("--").arg(draft);
        self.env(&mut command, now);
        command
    }

    fn run(&self, flags: &[&str], draft: &str) -> Output {
        let flags = [&["-f", "json"], flags].concat();
        self.command(&flags, draft, NOW).output().expect("capture")
    }

    fn write(&self, flags: &[&str], draft: &str) -> Value {
        json_of(&self.run(flags, draft))
    }

    /// The JSON of a dry run, which must not write.
    fn preview(&self, flags: &[&str], draft: &str) -> Value {
        let before = self.files();
        let json = self.write(&[&["--dry-run"], flags].concat(), draft);
        assert_eq!(json["dry_run"], true);
        assert_eq!(self.files(), before, "a dry run wrote");
        json
    }

    /// The error of a refused real run, which must not write.
    fn refused(&self, flags: &[&str], draft: &str) -> Value {
        let before = self.files();
        let output = self.run(flags, draft);
        assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
        assert_eq!(self.files(), before, "a refusal wrote");
        serde_json::from_str(stdout(&output).trim()).expect("error JSON")
    }

    /// Preview and refuse one draft, and return the one report both show.
    fn asks(&self, flags: &[&str], draft: &str) -> Value {
        let preview = self.preview(flags, draft)["agent_todo"].take();
        assert!(preview.is_object(), "{draft} should ask");
        let mut error = self.refused(flags, draft);
        assert_eq!(error["code"], REQUIRED, "{error}");
        assert_eq!(error["agent_todo"].take(), preview, "{draft}");
        preview
    }

    /// Write a draft that must not ask, and return its JSON.
    fn quiet(&self, flags: &[&str], draft: &str) -> Value {
        let preview = self.preview(flags, draft);
        assert!(preview.get("agent_todo").is_none(), "{preview}");
        let written = self.write(flags, draft);
        assert!(written.get("agent_todo").is_none(), "{written}");
        written
    }

    /// Run a printed rerun line in a shell, away from the vault.
    fn paste(&self, line: &str, now: &str) -> Output {
        self.env(&mut pasted_command(&self.temp, line), now)
            .output()
            .expect("run the printed command")
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.vault.join(note)).expect("read note")
    }

    fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        tree_files(&self.vault)
    }
}

fn json_of(output: &Output) -> Value {
    assert_success(output);
    serde_json::from_str(stdout(output).trim()).expect("capture JSON")
}

fn text<'a>(json: &'a Value, field: &str) -> &'a str {
    json[field].as_str().expect("a string field")
}

/// `(path, block ID, count)` of each task the report lists.
fn tasks(report: &Value) -> Vec<(&str, Option<&str>, u64)> {
    report["tasks"]
        .as_array()
        .expect("tasks")
        .iter()
        .map(|task| {
            (
                text(task, "path"),
                task["block_id"].as_str(),
                task["count"].as_u64().expect("count"),
            )
        })
        .collect()
}

#[test]
fn a_stored_task_asks_and_the_digest_confirms_it() {
    let fx = Fixture::new("stored", &[("work.md", SHIP)]);
    let draft = "@work+ship %o:agent";
    let report = fx.asks(&[], draft);
    assert_eq!(report["title"], "Arm #agent with 2 TODOs?");
    assert_eq!(report["subtitle"], "work.md · Ship it");
    assert_eq!(report["consequence"], "Arming keeps the TODOs in the task.");
    assert_eq!(report["total"], 2);
    assert_eq!(report["armed_count"], 1);
    assert_eq!(tasks(&report), [("work.md", Some("ship"), 2)]);
    assert_eq!(report["tasks"][0]["line"], 1);
    assert_eq!(report["tasks"][0]["title"], "Ship it");
    assert_eq!(
        report["tasks"][0]["excerpts"],
        serde_json::json!(["TODO: pick a host", "TODO(bryan): name it"])
    );

    let stale = fx.refused(&["--agent-todos", "deadbeefdead"], draft);
    assert_eq!(stale["code"], MISMATCH);
    assert_eq!(stale["agent_todo"]["digest"], report["digest"]);

    let written = fx.write(&["-A", text(&report, "digest")], draft);
    assert_eq!(written["ok"], true);
    assert!(written.get("agent_todo").is_none(), "{written}");
    let work = fx.read("work.md");
    assert!(
        work.contains("Ship it [fresh:: 2026-12-22] #agent"),
        "{work}"
    );
    assert!(work.contains("\t- TODO: pick a host\n"), "{work}");
}

#[test]
fn a_human_refusal_leads_with_the_warning() {
    let fx = Fixture::new("human", &[("work.md", SHIP)]);
    let output = fx
        .command(&[], "@work+ship %o:agent", NOW)
        .output()
        .expect("capture");
    assert_eq!(output.status.code(), Some(1));
    // Bob Mail shows only the first line.
    let first = stderr(&output).lines().next().expect("an error").to_owned();
    assert_eq!(
        first,
        "bob capture: this capture arms #agent on a task with 2 TODOs; \
         finish them, or pass --agent-todos with the preview digest"
    );
    let card = stdout(&output);
    assert_text_order(
        &card,
        &[
            "⚠  Arm #agent with 2 TODOs?",
            "work.md · Ship it",
            "TODO: pick a host",
            "TODO(bryan): name it",
            "Arming keeps the TODOs in the task.",
            "Nothing was written.",
            "Confirm with: bob capture --agent-todos '",
        ],
    );
}

#[test]
fn new_tasks_ask_however_the_tag_is_written() {
    let fx = Fixture::new("new", &[("work.md", "# Work\n")]);
    for draft in [
        "Ship it %o:agent @work^ship\n- TODO: pick a host",
        "Ship it #AGENT @work^ship\n- TODO: pick a host",
        "TODO: name it #agent @work^name",
        "Ship it @work^ship %o:agent\n- TODO: pick a host",
        "Ship {0} @work^{0} %o:agent %t\n- TODO: pick {1}\n\nit host",
    ] {
        let report = fx.asks(&[], draft);
        assert_eq!(report["total"], 1, "{draft}");
        assert_eq!(report["tasks"][0]["path"], "work.md", "{draft}");
    }
    for draft in [
        "Ship it @work^ship %o:agent\n- no marker here",
        "Ship it @work\n- TODO: pick a host",
        "Ship it @work\n- ask the #agent\n- TODO: pick a host",
    ] {
        fx.quiet(&[], draft);
    }
}

#[test]
fn a_recipe_written_with_the_tag_counts() {
    let fx = Fixture::new(
        "recipe",
        &[("work.md", "- [ ] #task Ship it ^ship\n\t- a note\n")],
    );
    let report = fx.asks(
        &[],
        "@work+ship %o:agent\n```sase\nTODO: say what to build\n```",
    );
    assert_eq!(tasks(&report), [("work.md", Some("ship"), 1)]);
    assert_eq!(report["tasks"][0]["excerpts"][0], "TODO: say what to build");
}

#[test]
fn a_marker_from_a_later_item_or_a_clip_counts() {
    let fx =
        Fixture::new("later", &[("work.md", "- [ ] #task Ship it ^ship\n")]);
    let report =
        fx.asks(&[], "@work+ship %o:agent\n\nTODO: pick a host @work+ship");
    assert_eq!(tasks(&report), [("work.md", Some("ship"), 1)]);

    let clip = fx.temp.path().join("clip.txt");
    write_file(&clip, "TODO: from the clipboard\n");
    let reader = format!("cat {}", clip.display());
    let flags = ["-f", "json", "--dry-run"];
    let draft = "Ship that @work %o:agent %c";
    let mut command = fx.command(&flags, draft, NOW);
    let preview = json_of(
        &command
            .env("BOB_CLIPBOARD_CMD", &reader)
            .output()
            .expect("capture"),
    );
    assert_eq!(preview["agent_todo"]["total"], 1, "{preview}");

    // The rerun keeps the clipboard check the caller asked for.
    let sha = text(&preview, "clip_sha256");
    let flags = [&flags[..], &["--expect-clip-sha256", sha]].concat();
    let mut command = fx.command(&flags, draft, NOW);
    let checked = json_of(
        &command
            .env("BOB_CLIPBOARD_CMD", &reader)
            .output()
            .expect("capture"),
    );
    let confirm = text(&checked["agent_todo"], "confirm");
    assert!(
        confirm.contains(&format!("--expect-clip-sha256 '{sha}'")),
        "{confirm}"
    );
    assert!(!confirm.contains("--dry-run"), "{confirm}");
}

/// The TODO and the tag that arms it arrive in one item, so nothing is
/// written until the whole item is confirmed.
#[test]
fn a_todo_filed_beside_the_tag_asks_before_either_is_written() {
    let fx =
        Fixture::new("beside", &[("work.md", "- [ ] #task Ship it ^ship\n")]);
    for draft in [
        "@work+ship %o:agent\n- TODO: pick a host",
        "TODO: pick a host @work+ship %o:agent",
        "@work+ship %o:agent %sase: #plan\n- TODO: pick a host",
    ] {
        let report = fx.asks(&[], draft);
        assert_eq!(tasks(&report), [("work.md", Some("ship"), 1)], "{draft}");
    }
    // Unarmed, the same note needs no answer; `#agent` in it arms nothing.
    let preview = fx.preview(
        &[],
        "@work+ship\n- ask the #agent first\n- TODO: pick a host",
    );
    assert!(preview.get("agent_todo").is_none(), "{preview}");

    let draft = "@work+ship %o:agent %sase: #plan\n- TODO: pick a host";
    let report = fx.asks(&[], draft);
    fx.write(&["-A", text(&report, "digest")], draft);
    assert_eq!(
        fx.read("work.md"),
        concat!(
            "- [*] #task Ship it [fresh:: 2026-12-22] #agent ^ship\n",
            "\t```sase\n",
            "\t#plan\n",
            "\t```\n",
            "\t- *2026-12-22 10:00* — TODO: pick a host\n",
        )
    );
}

#[test]
fn a_task_that_was_already_armed_stays_quiet() {
    let armed = SHIP.replace("Ship it", "Ship it #agent");
    let fx = Fixture::new("armed", &[("work.md", &armed)]);
    fx.quiet(&[], "@work+ship %o:agent");
    fx.quiet(&[], "@work+ship %o:agent\n- TODO: one more");
    fx.quiet(&[], "TODO: one more @work+ship");
    fx.quiet(&[], "An unrelated task @work");
}

#[test]
fn moving_an_armed_task_stays_quiet_even_when_its_id_changes() {
    let armed = SHIP.replace("Ship it", "Ship it #agent");
    let inbox = format!("{AREA}{armed}");
    let job = format!("{AREA}- [ ] #task Another task ^ship\n\t- TODO: a\n");
    let notes = [
        ("inbox.md", inbox.as_str()),
        ("job.md", job.as_str()),
        ("db.md", AREA),
    ];

    let fx = Fixture::new("move", &notes);
    fx.quiet(&[], "@inbox+ship > @db");
    let moved = fx.read("db.md");
    let line = moved.lines().find(|line| line.contains("Ship it"));
    assert!(line.is_some_and(|line| line.contains("#agent")), "{moved}");

    // The inbox route renames the block, because job.md has a ^ship.
    let fx = Fixture::new("move-renamed", &notes);
    fx.quiet(&["-i", "1=job"], "@inbox+ship!");
    let moved = fx.read("job.md");
    let line = moved
        .lines()
        .find(|line| line.contains("Ship it"))
        .expect("the moved task");
    assert!(line.contains("#agent"), "{line}");
    assert!(!line.ends_with("^ship"), "{line}");
    assert!(!fx.read("inbox.md").contains("Ship it"));

    // The task that had the ID all along is newly armed, and it alone.
    let fx = Fixture::new("move-and-arm", &notes);
    let report =
        fx.asks(&["-i", "1=job"], "@inbox+ship!\n\n@job+ship %o:agent");
    assert_eq!(tasks(&report), [("job.md", Some("ship"), 1)]);
    assert_eq!(report["armed_count"], 1);
}

#[test]
fn a_move_that_also_adds_the_tag_asks_at_the_destination() {
    let work = format!("{AREA}{SHIP}");
    let notes = [("work.md", work.as_str()), ("job.md", AREA)];
    let fx = Fixture::new("tag-and-move", &notes);
    let report = fx.asks(&[], "@work+ship %o:agent\n\n@work+ship > @job");
    assert_eq!(tasks(&report), [("job.md", Some("ship"), 2)]);
}

#[test]
fn a_mixed_batch_reports_every_new_arm() {
    let notes = format!(
        "{SHIP}- [ ] #task Quiet ^quiet\n- [ ] #task Old #agent ^old\n\
         \t- TODO: never asked\n"
    );
    let fx = Fixture::new("mixed", &[("work.md", &notes)]);
    let report = fx.asks(
        &[],
        "@work+ship %o:agent\n\n@work+quiet %o:agent\n\n\
         Fresh @job^fresh %o:agent\n- TODO: pick a day",
    );
    assert_eq!(report["title"], "Arm #agent on 3 tasks with 3 TODOs?");
    assert_eq!(report["subtitle"], "2 of 3 tasks have TODOs");
    assert_eq!(report["armed_count"], 3);
    let found: Vec<_> = tasks(&report)
        .into_iter()
        .map(|(path, _, count)| (path, count))
        .collect();
    assert_eq!(found, [("job.md", 1), ("work.md", 2)]);
}

#[test]
fn completing_a_recurring_task_never_asks_about_its_spawn() {
    // The open requirement moves on to the next occurrence.
    let armed = concat!(
        "- [ ] #task Water #agent [repeat:: every day] ",
        "[scheduled:: 2026-12-22] ^water\n",
        "\t- [ ] TODO: pick a can\n",
    );
    let day = concat!(
        "## Pomodoros\n",
        "- [ ] (**0930-1000** [t:: 30m]) — HOME\n",
        "  - [[home#^water]]\n",
    );
    let untagged = armed.replace(" #agent", "");
    for (name, close) in [("spawn", "!home:water"), ("spawn-pomodoro", "x!")] {
        let notes = [("home.md", armed), ("2026/20261222.md", day)];
        let fx = Fixture::new(name, &notes);
        fx.quiet(&[], close);
        let home = fx.read("home.md");
        let (spawn, closed) = home.split_once("- [x] ").expect("a record");
        assert!(spawn.contains("#agent"), "{home}");
        assert!(spawn.contains("^water-20261223"), "{home}");
        assert!(spawn.contains("TODO: pick a can"), "{home}");
        assert!(closed.contains("#agent"), "{home}");

        // Arming the task in the same draft does ask, about the next one.
        let notes = [("home.md", untagged.as_str()), ("2026/20261222.md", day)];
        let fx = Fixture::new(&format!("{name}-and-arm"), &notes);
        let report = fx.asks(&[], &format!("@home+water %o:agent\n\n{close}"));
        assert_eq!(tasks(&report), [("home.md", Some("water-20261223"), 1)]);
    }
}

#[test]
fn a_task_that_ends_the_capture_closed_never_asks() {
    let fx = Fixture::new("closed", &[("work.md", SHIP)]);
    fx.quiet(&[], "@work+ship %o:agent\n\n!work:ship");
}

#[test]
fn an_email_close_is_asked_first_and_approved_on_its_own() {
    let mail = concat!(
        "---\n",
        "type: \"[[mail]]\"\n",
        "content: untrusted-email\n",
        "gmail_thread_id: 1a0b9eb2cc26ab96\n",
        "title: Technical Screen\n",
        "who: Derrick\n",
        "turn: yours\n",
        "turn_since: 2026-12-21T12:00:00\n",
        "gmail_url: https://mail.google.com/mail/u/0/#inbox/x\n",
        "---\n",
        "Synthetic body\n",
    );
    let fx = Fixture::new(
        "mail",
        &[
            ("mail/2026/yogi.md", mail),
            ("job.md", "- [ ] #task Reply [[mail/2026/yogi]] ^yogi\n"),
            ("work.md", SHIP),
        ],
    );
    let draft = "!job:yogi\n\n@work+ship %o:agent";

    // The dry run shows both questions, so either line approves both.
    let preview = fx.preview(&[], draft);
    let mail = text(&preview["mail_close"], "digest");
    let todos = text(&preview["agent_todo"], "digest");
    assert_ne!(mail, todos);
    for report in ["mail_close", "agent_todo"] {
        let confirm = text(&preview[report], "confirm");
        assert!(confirm.contains(&format!("--mail-close '{mail}'")));
        assert!(confirm.contains(&format!("--agent-todos '{todos}'")));
    }

    let first = fx.refused(&[], draft);
    assert_eq!(first["code"], "mail_close_confirmation_required");
    assert!(first.get("agent_todo").is_none(), "{first}");
    let confirm = text(&first["mail_close"], "confirm");
    assert!(!confirm.contains("--agent-todos"), "{confirm}");

    let second = fx.paste(&format!("{confirm} 2>&1"), NOW);
    assert_eq!(second.status.code(), Some(1), "{}", format_output(&second));
    let shown = stdout(&second);
    assert!(
        shown.contains("arms #agent on a task with 2 TODOs"),
        "{shown}"
    );
    // The draft has several lines, so the command does too.
    let (_, last) =
        shown.split_once("Confirm with: ").expect("a rerun command");
    assert!(last.contains(&format!("--mail-close '{mail}'")), "{last}");
    assert_success(&fx.paste(last, NOW));
    assert!(fx.read("job.md").contains("- [x] #task Reply"));
    assert!(fx.read("work.md").contains(" #agent ^ship"));

    // One digest never stands in for the other.
    let fx = Fixture::new("mail-swapped", &[("work.md", SHIP)]);
    let draft = "@work+ship %o:agent";
    let report = fx.asks(&[], draft);
    let digest = text(&report, "digest");
    let swapped = fx.refused(&["--mail-close", digest], draft);
    assert_eq!(swapped["code"], REQUIRED);
}

#[test]
fn a_signed_agent_is_refused_before_the_question() {
    let fx = Fixture::new("signed", &[("work.md", SHIP)]);
    let draft = "@work+ship %o:agent";
    let report = fx.asks(&[], draft);
    let digest = text(&report, "digest");
    let before = fx.files();
    for flags in [
        &["-f", "json", "--dry-run"][..],
        &["-f", "json"],
        &["-f", "json", "--agent-todos", digest],
    ] {
        let output = fx
            .command(flags, draft, NOW)
            .env("BOB_TEST_AGENT_NAME", "test-agent")
            .output()
            .expect("capture");
        assert!(!output.status.success(), "{}", format_output(&output));
        let error: Value =
            serde_json::from_str(stdout(&output).trim()).expect("error JSON");
        assert_eq!(error["code"], "agent_request_refused", "{error}");
        assert!(error.get("agent_todo").is_none(), "{error}");
    }
    assert_eq!(fx.files(), before);
}

#[test]
fn the_printed_command_repeats_the_draft_in_its_own_vault() {
    let fx = Fixture::new("paste", &[("work.md", "# Work\n")]);
    let draft = "Ship Bob's \"new\" $HOME `x` @work^ship %o:agent\n\
                 - TODO: it's not \\done\n";
    let report = fx.asks(&[], draft);
    let line = text(&report, "confirm");
    assert!(!line.contains("--dry-run"), "{line}");

    // A twin vault takes the same draft and digest directly.
    let twin = Fixture::new("paste-twin", &[("work.md", "# Work\n")]);
    twin.write(&["-A", text(&report, "digest")], draft);
    let output = fx.paste(line, NOW);
    assert_success(&output);
    assert_eq!(fx.read("work.md"), twin.read("work.md"));
    assert!(fx.read("work.md").contains("Bob's \"new\" $HOME `x`"));
}

#[test]
fn an_approved_capture_writes_what_an_unasked_one_would() {
    // The second vault differs only in a marker word that never asks.
    let draft = |word: &str| {
        format!("Ship it @work^ship %o:agent\n- {word}: pick a host")
    };
    let asked = Fixture::new("bytes-asked", &[("work.md", "# Work\n")]);
    let plain = Fixture::new("bytes-plain", &[("work.md", "# Work\n")]);
    let report = asked.asks(&[], &draft("TODO"));
    asked.write(&["-A", text(&report, "digest")], &draft("TODO"));
    plain.quiet(&[], &draft("NOTE"));
    assert_eq!(
        asked.read("work.md").replace("TODO:", "NOTE:"),
        plain.read("work.md")
    );
}

#[test]
fn an_approval_outlives_the_minute_but_not_a_changed_marker() {
    let fx = Fixture::new("minute", &[("work.md", "# Work\n")]);
    let tail = "x".repeat(150);
    let draft = |end: &str| {
        format!("Ship it @work^ship %o:agent\n- TODO: {tail} {end}")
    };
    let report = fx.asks(&[], &draft("one"));
    let digest = text(&report, "digest");

    // The change sits past the excerpt, so the card reads the same.
    let error = fx.refused(&["--agent-todos", digest], &draft("two"));
    assert_eq!(error["code"], MISMATCH);
    assert_eq!(
        error["agent_todo"]["tasks"][0]["excerpts"],
        report["tasks"][0]["excerpts"]
    );
    assert_eq!(error["agent_todo"]["total"], report["total"]);

    let flags = ["-f", "json", "--agent-todos", digest];
    let output = fx
        .command(&flags, &draft("one"), LATER)
        .output()
        .expect("capture");
    json_of(&output);
    let work = fx.read("work.md");
    assert!(work.contains("Ship it"), "{work}");
    assert!(work.contains("[created_at:: 2026-12-22T10:07]"), "{work}");

    // Bob stamps the minute into a title that is itself a TODO.
    let titled = "TODO: name it #agent @work^name";
    let report = fx.asks(&[], titled);
    assert_success(&fx.paste(text(&report, "confirm"), LATER));
}

#[test]
fn a_digest_with_nothing_to_confirm_is_ignored() {
    let fx = Fixture::new("ignored", &[("work.md", "# Work\n")]);
    fx.quiet(&["--agent-todos", "deadbeefdead"], "Buy milk @work");
    // The flag takes a value, so the draft may follow it directly.
    let output = fx
        .command(&["-A", "deadbeefdead"], "Buy tea @work", NOW)
        .output()
        .expect("capture");
    assert_success(&output);
    assert!(fx.read("work.md").contains("Buy tea"));
}

#[test]
fn a_carried_requirement_that_becomes_a_request_asks() {
    let fx = Fixture::new(
        "carry",
        &[(
            "work.md",
            concat!(
                "- [ ] #task Ship it ^ship\n",
                "\t- [ ] Pick a port #agent\n",
                "\t\t- TODO: which one\n",
            ),
        )],
    );
    let report = fx.asks(&["-k", "1"], "!work:ship");
    assert_eq!(report["title"], "Carry into an #agent task with 1 TODO?");
    assert_eq!(report["tasks"][0]["title"], "Pick a port");
    let confirm = text(&report, "confirm");
    assert!(confirm.contains("--carry '1'"), "{confirm}");
    assert_success(&fx.paste(confirm, NOW));
    assert!(fx.read("work.md").contains("#task Pick a port"));
}
