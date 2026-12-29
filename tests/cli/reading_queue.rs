//! `bob ref create` on servers whose Mac sleeps: the reference is filed at
//! once, and its reading task waits in the note queue until the Mac adds it.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::Value;

use crate::agents_queue::{anchor, request, share};
use crate::conflicts::only;
use crate::highlights::ingest::create_fixture;
use crate::note_queue::{Fleet, Host};
use crate::support::*;

const SASE: &str = "---\ntype: \"[[area]]\"\n---\n\n# SASE\n";
const NOTE: &str = "ref/chat/seeds.md";
const TASK: &str = "- [ ] #task #ref [[ref/chat/seeds|Seeds]] [created_at:: 2026-11-06T12:00] [created::2026-11-06] ^ref-seeds";
const STREAM: &str = ".bob/note-queue/apollo.jsonl";

pub(crate) struct Library {
    pub(crate) fleet: Fleet,
    temp: TempDir,
    pdf: PathBuf,
    pandoc: PathBuf,
}

/// Every machine has the area `sase`. As in the real vault, Git ignores the
/// queue, so what is committed of it was added on purpose.
pub(crate) fn library(fleet: Fleet, name: &str) -> Library {
    let temp = TempDir::new(&format!("bob-cli-reading-queue-{name}-files"));
    let (pdf, pandoc) = create_fixture(&temp);
    fleet.mac.write(
        ".gitignore",
        "*\n!*/\n!.gitignore\n!*.md\n!*.pdf\n!*.json\n!_conflicts/**\nxlib/\n",
    );
    fleet.mac.write("sase.md", SASE);
    fleet.mac.sync();
    fleet.athena.sync();
    fleet.apollo.sync();
    Library {
        fleet,
        temp,
        pdf,
        pandoc,
    }
}

fn enrolled(name: &str) -> Library {
    library(Fleet::enrolled(&format!("reading-{name}")), name)
}

impl Library {
    pub(crate) fn command(&self, host: &Host, args: &[&str]) -> Command {
        let mut command = host.bob(&[&["ref"], args].concat());
        command
            .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
            .env("BOB_REF_INTAKE_LOCK_WAIT_SECONDS", "0")
            .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
            .env("BOB_PANDOC_COMMAND", &self.pandoc)
            .env("BOB_TEST_RENDERED_PDF", &self.pdf)
            .env("BOB_NOW", "2026-11-06 12:00:00");
        command
    }

    fn bob_ref(&self, host: &Host, args: &[&str]) -> Output {
        self.command(host, args).output().expect("run bob ref")
    }

    pub(crate) fn source(&self, name: &str, title: &str) -> String {
        let path = self.temp.path().join(name);
        write_file(&path, &format!("# {title}\n\nSow them early.\n"));
        path_str(&path).to_string()
    }

    fn create_command(&self, host: &Host, args: &[&str]) -> Command {
        let source = self.source("seeds.md", "Seeds");
        let vault = path_str(&host.vault).to_string();
        let create = ["create", &source, "-P", "sase", "-b", &vault];
        self.command(host, &[&create, args].concat())
    }

    fn create(&self, host: &Host, args: &[&str]) -> String {
        let output = self.create_command(host, args).output().unwrap();
        assert_success(&output);
        assert_eq!(status(&host.vault), "", "everything is committed");
        stdout(&output)
    }

    /// The reading task of the reference as `bob ref show` has it.
    fn task(&self, host: &Host, reference: &str) -> Value {
        let output = self.bob_ref(host, &["show", reference, "-f", "json"]);
        assert_success(&output);
        let shown: Value = serde_json::from_slice(&output.stdout).unwrap();
        shown["refs"][0]["task"].clone()
    }

    /// The full scan, which on the Mac also writes PDFs.
    fn scan(&self, host: &Host) -> String {
        let args = match host.name {
            "mac" => &["scan", "-w"][..],
            _ => &["scan"],
        };
        let output = self.bob_ref(host, args);
        assert_success(&output);
        stdout(&output)
    }

    /// The error of a command that refuses.
    fn refused(&self, host: &Host, args: &[&str]) -> Value {
        let output = self.bob_ref(host, &[args, &["-f", "json"]].concat());
        assert!(!output.status.success(), "{}", format_output(&output));
        let error: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| {
                panic!("{error}: {}", format_output(&output))
            });
        error["error"].clone()
    }
}

/// `command` for a script that Git runs, which sets variables of its own.
pub(crate) fn shell_line(command: &Command) -> String {
    let env = command
        .get_envs()
        .filter_map(|(key, value)| {
            Some(format!("{}='{}'", key.to_str()?, value?.to_str()?))
        })
        .collect::<Vec<_>>()
        .join(" ");
    let words = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|word| format!("'{}'", word.to_str().unwrap()))
        .collect::<Vec<_>>()
        .join(" ");
    format!("env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE {env} {words}")
}

fn status(vault: &Path) -> String {
    stdout(&git_in(vault, ["status", "--porcelain"]))
}

/// The queued events of a host's stream.
fn queued(seen_by: &Host, host: &str) -> Vec<Value> {
    let mut events = seen_by.stream(host);
    events.retain(|event| event["kind"] == "queued");
    events
}

fn embeds(host: &Host, note: &str, embed: &str, parent: &str) -> bool {
    let text = host.read(note);
    text.contains(&format!("\n![[{embed}]]\n"))
        && text.contains(&format!("parent: \"[[{parent}]]\"\n"))
}

fn resolve(host: &Host, choice: &str) {
    let report = host.conflicts();
    let id = only(&report)["id"].as_str().unwrap().to_string();
    let output = host.run(&["conflicts", "resolve", "-i", &id, "-c", choice]);
    assert_success(&output);
}

#[test]
fn a_server_files_the_reference_and_the_mac_adds_its_task() {
    let library = enrolled("round-trip");
    let fleet = &library.fleet;
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    let before = apollo.head();

    let report = library.create(apollo, &[]);
    assert!(
        report.contains("task → sase.md ^ref-seeds\n")
            && report.contains("task: queued; its note changes when"),
        "{report}"
    );
    assert_eq!(apollo.read("sase.md"), SASE, "a server only queues");
    assert!(embeds(apollo, NOTE, "sase#^ref-seeds", "sase"));
    let events = queued(apollo, "apollo");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["target"]["path"], "sase.md");
    assert_eq!(events[0]["target"]["block"], "ref-seeds");
    assert_eq!(events[0]["operation"]["type"], "insert_reading");
    assert_eq!(events[0]["operation"]["block"], TASK);
    let range = format!("{}..HEAD", before.trim());
    let log = git_in(&apollo.vault, ["log", "--format=%H", &range]);
    assert_eq!(stdout(&log).lines().count(), 1, "one commit has it all");
    let names =
        git_in(&apollo.vault, ["show", "--name-only", "--format=", "HEAD"]);
    let names = stdout(&names);
    for path in [STREAM, "lib/chat/seeds.pdf", NOTE] {
        assert!(names.lines().any(|name| name == path), "{path}: {names}");
    }
    assert!(!names.contains("sase.md"), "{names}");

    // Every machine knows of the task, and none adds another.
    athena.sync();
    let filed = athena.read(NOTE);
    for host in [apollo, athena] {
        let task = library.task(host, "seeds");
        assert_eq!(task["queued"], true, "{task:#}");
        assert_eq!(task["link"], "[[sase#^ref-seeds]]");
        let again = library.create_command(host, &[]).output().unwrap();
        assert!(!again.status.success(), "{}", format_output(&again));
        library.scan(host);
        assert_eq!(host.read(NOTE), filed, "the embed stays");
        assert_eq!(host.read("sase.md"), SASE);
        assert_eq!(queued(host, "apollo").len(), 1);
        assert_eq!(status(&host.vault), "");
    }
    let shown = stdout(&library.bob_ref(athena, &["show", "seeds"]));
    assert!(shown.contains("sase · queued by apollo"), "{shown}");
    let doctor = stdout(&library.bob_ref(athena, &["doctor"]));
    assert!(
        doctor.contains("ref tasks: ok (0 live")
            && doctor.contains("1 still queued"),
        "{doctor}"
    );

    mac.sync();
    assert_eq!(mac.read("sase.md"), format!("{SASE}{TASK}\n"));
    assert_eq!(mac.read(NOTE), filed);
    assert_eq!(mac.delivered().len(), 1);
    assert_eq!(library.task(mac, "seeds").get("queued"), None);
    library.scan(mac);
    assert_eq!(status(&mac.vault), "", "the scan finds nothing to do");
    apollo.sync();
    assert_eq!(apollo.read("sase.md"), mac.read("sase.md"));
    assert_eq!(library.task(apollo, "seeds").get("queued"), None);
}

#[test]
fn the_link_to_the_task_that_asked_travels_with_the_reading_task() {
    let library = enrolled("linked");
    let fleet = &library.fleet;
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    // The block ID of the task that asked waits in the queue as well.
    share(
        fleet,
        "# Garden\n\n## Ready\n\n- [ ] #task Order seed trays #agent\n",
    );
    anchor(athena, &request(athena, "Order seed trays"));
    assert!(!athena.read("garden.md").contains("^order-seed-trays"));

    let report = library.create(athena, &["-R", "garden:order-seed-trays"]);
    assert!(
        report.contains(
            " ^ref-seeds\nlinked: [[garden#^order-seed-trays]]\ntask: queued;"
        ),
        "{report}"
    );
    let block =
        format!("{TASK}\n  - 🪢 **LINKS:** [[garden#^order-seed-trays]]");
    let events = queued(athena, "athena");
    let insert = &events.last().unwrap()["operation"];
    assert_eq!(insert["type"], "insert_reading");
    assert_eq!(insert["v"], 1);
    assert_eq!(insert["block"], block);

    mac.sync();
    assert_eq!(mac.read("sase.md"), format!("{SASE}{block}\n"));
    assert!(mac.read("garden.md").contains(" ^order-seed-trays\n"));
}

#[test]
fn the_server_chooses_the_report_label_before_queueing_the_reading_task() {
    let library = enrolled("report-label");
    let (mac, server) = (&library.fleet.mac, &library.fleet.athena);
    let config = server.root.join("config.yml");
    let existing = fs::read_to_string(&config).unwrap();
    write_file(
        &config,
        &format!(
            "{existing}highlights: {{report_task_relation: closed after}}\n\
         relations: {{close_after_labels: [closed after]}}\n\
         questions: {{type: QUESTION, album: question}}\n"
        ),
    );
    share(
        &library.fleet,
        "- [ ] #task Order seed trays ^order\n- [ ] #task Which seeds [type:: QUESTION] ^ask\n",
    );
    for (name, id, label) in [
        ("order-report", "order", "closed after "),
        ("answer", "ask", "closed after "),
    ] {
        let report = library
            .create(server, &["-N", name, "-R", &format!("garden:{id}")]);
        let entry = format!("{label}[[garden#^{id}]]");
        assert!(
            report.contains(&format!("linked: {entry}\ntask: queued")),
            "{report}"
        );
        let block = format!(" ^ref-{name}\n  - 🪢 **LINKS:** {entry}");
        let events = queued(server, "athena");
        let operation = &events.last().unwrap()["operation"];
        assert_eq!(operation["v"], 1);
        assert!(
            operation["block"].as_str().unwrap().ends_with(&block),
            "{operation}"
        );
        assert!(!server.read("sase.md").contains(&block));
        mac.sync();
        assert!(mac.read("sase.md").contains(&block));
    }
}

#[test]
fn only_a_server_of_an_enrolled_machine_queues() {
    // Nobody is enrolled, so a server writes directly, as it always has.
    let library = library(Fleet::new("reading-direct"), "direct");
    let (mac, apollo) = (&library.fleet.mac, &library.fleet.apollo);
    let report = library.create(apollo, &[]);
    assert!(!report.contains("queued"), "{report}");
    let direct = format!("{SASE}{TASK}\n");
    assert_eq!(apollo.read("sase.md"), direct);
    assert_eq!(apollo.stream("apollo"), [] as [Value; 0]);

    // The Mac makes its own changes itself.
    mac.sync();
    assert_success(&mac.enroll(&[]));
    mac.sync();
    let report = library.create(mac, &["-N", "bulbs"]);
    assert!(!report.contains("queued"), "{report}");
    assert!(mac.read("sase.md").contains(" ^ref-bulbs\n"));
    assert_eq!(queued(mac, "mac"), [] as [Value; 0]);
}

#[test]
fn what_needs_the_task_in_its_note_says_that_it_is_queued() {
    let library = enrolled("refusals");
    let apollo = &library.fleet.apollo;
    apollo.write("tools.md", &SASE.replace("SASE", "Tools"));
    apollo.write("mac_inbox.md", "# Inbox\n");
    apollo.sync();
    library.create(apollo, &[]);
    let filed = apollo.read(NOTE);
    let head = apollo.head();

    for args in [
        &["today", "seeds"][..],
        &["reparent", "seeds", "-P", "tools"],
        &["rename", "seeds", "kernels"],
    ] {
        let error = library.refused(apollo, args);
        assert_eq!(error["code"], "reading_task_queued", "{error:#}");
    }
    let output = library
        .create_command(apollo, &["--force=overwrite"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("still queued by apollo"),
        "{}",
        format_output(&output)
    );

    // The scan leaves a new status alone until there is a checkbox for it.
    let next = filed.replace("status: ready", "status: wip");
    assert_ne!(next, filed);
    apollo.write(NOTE, &next);
    let scan = library.bob_ref(apollo, &["scan"]);
    let report = format_output(&scan);
    assert!(report.contains("reading_task_queued"), "{report}");
    assert_eq!(apollo.read(NOTE), next);
    apollo.write(NOTE, &filed);
    assert_eq!(apollo.head(), head);
    assert_eq!(status(&apollo.vault), "");
}

#[test]
fn a_book_writes_its_own_project_on_a_server_too() {
    let library = enrolled("book");
    let apollo = &library.fleet.apollo;
    let chapters = library.temp.path().join("chapters.txt");
    write_file(&chapters, "Soil\nSeeds\n");
    library.create(
        apollo,
        &["-t", "books", "-N", "ideas", "-c", path_str(&chapters)],
    );
    assert!(apollo.read("book_ideas.md").contains(" ^prj\n"));
    assert!(embeds(
        apollo,
        "ref/books/ideas.md",
        "book_ideas#^prj",
        "book_ideas"
    ));
    assert_eq!(apollo.stream("apollo"), [] as [Value; 0]);
}

#[test]
fn two_servers_reserve_one_id_and_both_get_a_task() {
    let library = enrolled("one-id");
    let fleet = &library.fleet;
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);

    // Athena files hers after apollo has looked, and before it can push.
    let marker = library.temp.path().join("filed");
    let source = library.source("kernels.md", "Kernels");
    let vault = path_str(&athena.vault).to_string();
    let other = library.command(
        athena,
        &[
            "create", &source, "-P", "sase", "-b", &vault, "-t", "papers",
            "-N", "seeds",
        ],
    );
    let script =
        format!("{} && : > '{}'", shell_line(&other), marker.display());
    let path = apollo.before_git(" commit ", &script);
    let output = library
        .create_command(apollo, &[])
        .env("PATH", path)
        .output()
        .unwrap();
    assert_success(&output);
    assert!(marker.is_file(), "{}", format_output(&output));
    let ids = ["athena", "apollo"].map(|host| {
        let events = queued(apollo, host);
        assert_eq!(events.len(), 1, "{host}");
        events[0]["target"]["block"].clone()
    });
    assert_eq!(ids, ["ref-seeds", "ref-seeds"], "neither knew of the other");

    mac.sync();
    assert_eq!(mac.delivered().len(), 2);
    let text = mac.read("sase.md");
    assert_eq!(text.matches(" ^ref-seeds\n").count(), 1, "{text}");
    assert_eq!(text.matches(" ^ref-seeds-2\n").count(), 1, "{text}");
    for (reference, note) in
        [("seeds", NOTE), ("kernels", "ref/papers/seeds.md")]
    {
        let line = text
            .lines()
            .find(|line| line.contains(note.trim_end_matches(".md")))
            .unwrap_or_else(|| panic!("no task for {reference}: {text}"));
        let id = line.rsplit_once('^').unwrap().1;
        assert!(embeds(mac, note, &format!("sase#^{id}"), "sase"), "{line}");
    }
    library.scan(mac);
    assert_eq!(status(&mac.vault), "");
}

#[test]
fn an_interrupted_filing_leaves_no_task_and_no_reference_behind() {
    let library = enrolled("interrupted");
    let (mac, apollo) = (&library.fleet.mac, &library.fleet.apollo);
    let tmpdir = short_tmpdir();
    let output = library
        .create_command(apollo, &[])
        .env("TMPDIR", tmpdir.path())
        .env("BOB_VAULT_REWRITE_TEST_DIE_AFTER", "1")
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", format_output(&output));
    assert!(apollo.vault.join("lib/chat/seeds.pdf").is_file());

    // Whatever runs next takes the half that was written back.
    apollo.sync();
    assert!(!apollo.vault.join(NOTE).exists());
    assert_eq!(apollo.stream("apollo"), [] as [Value; 0]);
    mac.sync();
    assert_eq!(mac.read("sase.md"), SASE);

    // The PDF is safe, and the Mac's scan files it with one task.
    library.scan(mac);
    assert_eq!(mac.read("sase.md").matches(" ^ref-seeds\n").count(), 1);
    assert!(embeds(mac, NOTE, "sase#^ref-seeds", "sase"));
}

#[test]
fn a_reading_task_goes_where_its_reference_says_after_a_rename() {
    let library = enrolled("renamed");
    let fleet = &library.fleet;
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    // The Mac renames the note before it has seen the reference.
    fs::rename(mac.vault.join("sase.md"), mac.vault.join("grove.md")).unwrap();
    library.create(apollo, &["-R", "garden:water-beds"]);
    let task = format!("{TASK}\n  - 🪢 **LINKS:** [[garden#^water-beds]]");
    mac.sync();
    assert_eq!(mac.delivered(), [] as [&str; 0]);
    let report = mac.conflicts();
    let held = only(&report);
    assert_eq!(held["kind"], "queue");
    assert!(
        held["reason"]
            .as_str()
            .unwrap()
            .starts_with("sase no longer exists."),
        "{held:#}"
    );
    assert_eq!(held["choices"][0]["key"], "dismiss");
    let doctor = stdout(&library.bob_ref(mac, &["doctor"]));
    assert!(doctor.contains("1 reading_task_held"), "{doctor}");
    let error = library.refused(mac, &["today", "seeds"]);
    assert_eq!(error["code"], "reading_task_queued", "{error:#}");
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("needs an answer"));

    // The reference is pointed at the note by its new name.
    let text = mac.read(NOTE).replace("[[sase", "[[grove");
    mac.write(NOTE, &text);
    mac.sync();
    let report = mac.conflicts();
    assert_eq!(only(&report)["default"], "retry", "{report:#}");
    resolve(mac, "retry");
    mac.sync();
    assert_eq!(mac.read("grove.md"), format!("{SASE}{task}\n"));
    assert!(embeds(mac, NOTE, "grove#^ref-seeds", "grove"));
    library.scan(mac);
    assert_eq!(mac.read("grove.md"), format!("{SASE}{task}\n"));
}

#[test]
fn a_dropped_reading_task_is_not_added_by_the_next_scan() {
    let library = enrolled("dropped");
    let fleet = &library.fleet;
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    // Finished on the Mac before it has seen the reference.
    let done = SASE
        .replace("[[area]]", "[[project]]")
        .replace("---\n\n#", "status: done\n---\n\n#");
    mac.write("sase.md", &done);
    library.create(apollo, &[]);
    mac.sync();
    let report = mac.conflicts();
    let held = only(&report);
    assert!(
        held["reason"]
            .as_str()
            .unwrap()
            .contains("takes no new tasks"),
        "{held:#}"
    );
    let dismiss = &held["choices"][0];
    assert_eq!(dismiss["label"], "Do without the reading task");
    assert_eq!(
        dismiss["warning"],
        "ref/chat/seeds becomes abandoned, so no scan adds the task again."
    );

    let filed = mac.read(NOTE);
    resolve(mac, "dismiss");
    let settled = filed.replace("status: ready", "status: abandoned");
    assert_eq!(mac.read(NOTE), settled);
    assert_eq!(status(&mac.vault), "", "the answer is one commit");
    // Taking the answer back takes all of it back.
    assert_success(&mac.run(&["conflicts", "undo"]));
    assert_eq!(mac.read(NOTE), filed);
    assert_eq!(only(&mac.conflicts())["id"], held["id"]);
    resolve(mac, "dismiss");
    for host in [mac, athena] {
        host.sync();
        library.scan(host);
        // The Mac's scan has told the PDF.
        host.sync();
        assert_eq!(host.read("sase.md"), done);
        assert_eq!(library.task(host, "seeds"), Value::Null);
        let note = host.read(NOTE);
        assert!(
            note.contains("status: abandoned\n"),
            "{}: {note}",
            host.name
        );
    }
    assert_eq!(mac.delivered(), [] as [&str; 0]);
}

#[test]
fn something_read_again_gets_its_new_task_from_the_mac() {
    let library = enrolled("again");
    let fleet = &library.fleet;
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    library.create(apollo, &["-R", "garden:water-beds"]);
    mac.sync();
    // Read, and archived by hand.
    let read = TASK
        .replace("- [ ]", "- [x]")
        .replace(" ^ref-seeds", " [completion::2026-11-07] ^ref-seeds");
    mac.write("sase.md", SASE);
    mac.write(
        "done/sase_done.md",
        &format!("---\nparent: \"[[sase]]\"\n---\n\n# SASE done\n\n{read}\n"),
    );
    library.scan(mac);
    let note = mac.read(NOTE);
    assert!(note.contains("status: read\n"), "{note}");
    mac.sync();
    apollo.sync();

    // The PDF is marked to be read again, and its audio arrives.
    let pdf = apollo.vault.join("lib/chat/seeds.pdf");
    let marker = pdf_marker_contents(&pdf);
    assert!(marker.contains("status: read\n"), "{marker}");
    let again = marker.replace("status: read\n", "status: next\n");
    set_pdf_marker_contents(&pdf, &again);
    apollo.sync();
    write_file(&apollo.vault.join("xlib/chat/seeds.mp3"), "audio");
    let output = library.bob_ref(apollo, &["scan", "-i"]);
    assert_success(&output);
    let events = queued(apollo, "apollo");
    assert_eq!(events.len(), 2, "{}", format_output(&output));
    let insert = &events[1]["operation"];
    assert_eq!(insert["is_reopened"], true);
    let block = insert["block"].as_str().unwrap();
    assert!(!block.contains("LINKS"), "only a birth is linked: {block}");
    let id = events[1]["target"]["block"].as_str().unwrap();
    assert_ne!(id, "ref-seeds", "the archive has that");
    assert!(embeds(apollo, NOTE, &format!("sase#^{id}"), "sase"));
    library.scan(apollo);
    assert_eq!(queued(apollo, "apollo").len(), 2);

    mac.sync();
    let text = mac.read("sase.md");
    assert_eq!(text.matches("[[ref/chat/seeds|").count(), 1, "{text}");
    assert!(text.contains(&format!(" ^{id}\n")), "{text}");
    assert!(mac.read("done/sase_done.md").contains(&read));
    library.scan(mac);
    assert_eq!(mac.read("sase.md"), text);
}

#[test]
fn a_server_that_may_not_queue_waits_for_what_is_on_its_way() {
    let library = enrolled("wait");
    let (athena, apollo) = (&library.fleet.athena, &library.fleet.apollo);
    library.create(apollo, &[]);
    // Athena is no server any more, so it would write to the note directly.
    write_file(
        &athena.root.join("config.yml"),
        "notes:\n  servers: [apollo]\n",
    );
    let output = library
        .create_command(athena, &["-N", "bulbs"])
        .output()
        .unwrap();
    let report = format_output(&output);
    assert!(report.contains("queued changes go first"), "{report}");
    assert!(
        athena.vault.join("xlib/chat/bulbs.pdf").is_file(),
        "{report}"
    );
    assert!(!athena.vault.join("ref/chat/bulbs.md").exists());
    assert_eq!(athena.read("sase.md"), SASE);

    // Once the task is in, so is the way.
    library.fleet.mac.sync();
    let output = library.bob_ref(athena, &["scan", "-i"]);
    assert_success(&output);
    let text = athena.read("sase.md");
    assert!(
        text.contains(TASK) && text.contains(" ^ref-bulbs\n"),
        "{text}"
    );
}
