//! A Keep note's whole way to an agent and out of Keep again, on three clones
//! of one vault and with one Keep account.
//!
//! athena hands notes over, the Mac pulls, and either machine can run the
//! agent. Everything between them goes through real `bob vault-sync` runs, and
//! every step an agent takes goes through the commands that dispatch runs.
//! Keep is always the fake account of [`FakeAdapter::keep`].

use std::fs;

use serde_json::{json, Value};

use crate::agents_queue::{claim, requests, share, text, ONE};
use crate::gkeep_support::{note, FakeAdapter, NoteBuilder};
use crate::note_queue::{Fleet, Host};
use crate::support::*;

const URL: &str = "https://keep.google.com/u/0/#NOTE/relay";
const TITLE: &str = "Rotate the relay key";
const BLOCK: &str = "rotate-relay-key";
const LOCATOR: &str = "dev.md#^rotate-relay-key";
const QUEUED: &str = "⏳ Queued Dec 22 14:00 — Rotate the relay key";
const DEV: &str = "---
type: \"[[area]]\"
project_name_aliases: [tailnet]
---
# Dev

## Tasks
";
const BOB: &str = "---
type: \"[[project]]\"
status: wip
---
# Bob

## Tasks
";

/// Three machines and the Keep account they share.
struct Drill {
    fleet: Fleet,
    keep: FakeAdapter,
}

/// A note for an agent that nobody has touched for hours.
fn relay() -> NoteBuilder {
    note(TITLE)
        .id("relay")
        .url(URL)
        .text("## #+dev\nCheck the runbook first.")
        .created("2026-12-22T08:00:00Z")
}

/// A clock time on the day of the drill.
fn at(time: &str) -> String {
    format!("2026-12-22T{time}:00+00:00")
}

impl Drill {
    fn new(name: &str, notes: Vec<NoteBuilder>) -> Self {
        let fleet = Fleet::enrolled(&format!("keep-{name}"));
        let ignored = fleet.mac.read(".gitignore");
        fleet.mac.write(
            ".gitignore",
            &format!("{ignored}!/.bob/gkeep/imports/*.json\n"),
        );
        fleet.mac.write("dev.md", DEV);
        fleet.mac.write("gkeep_inbox.md", "## Tasks\n");
        share(&fleet, BOB);
        for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
            let config = host.root.join("config.yml");
            let text = fs::read_to_string(&config).unwrap();
            fs::write(&config, format!("{text}{}", gkeep("on"))).unwrap();
        }
        let keep = FakeAdapter::at(fleet.mac.root.with_file_name("keep"));
        keep.keep(
            "t@example.com",
            notes.iter().map(NoteBuilder::build).collect(),
        );
        Self { fleet, keep }
    }

    fn mac(&self) -> &Host {
        &self.fleet.mac
    }

    fn athena(&self) -> &Host {
        &self.fleet.athena
    }

    fn hosts(&self) -> [&Host; 3] {
        [&self.fleet.mac, &self.fleet.athena, &self.fleet.apollo]
    }

    /// The Mac's `gkeep.sync` is still `off`.
    fn switch_the_mac_off(&self) {
        let config = self.mac().root.join("config.yml");
        let text = fs::read_to_string(&config).unwrap();
        fs::write(&config, text.replace(&gkeep("on"), &gkeep("off"))).unwrap();
    }

    fn gkeep(
        &self,
        host: &Host,
        args: &[&str],
        time: &str,
        env: &[(&str, &str)],
    ) -> std::process::Output {
        let mut command = host.bob(&[&["gkeep"], args].concat());
        self.keep.install(&mut command);
        command
            .env("BOB_NOW", at(time))
            .env("TZ", "UTC")
            .envs(env.iter().copied())
            .output()
            .expect("run bob gkeep")
    }

    /// The cron job on athena. Returns its report.
    fn sync(&self, time: &str) -> Value {
        let output =
            self.gkeep(self.athena(), &["sync", "-f", "json"], time, &[]);
        assert_success(&output);
        serde_json::from_slice(&output.stdout).expect("a JSON document")
    }

    /// The `(state, reason or problem)` that a sync gives the relay note.
    fn state(&self, time: &str) -> (String, String) {
        let document = self.sync(time);
        let note = find(&document["notes"], "relay");
        let why = match &note["problem"] {
            Value::Null => text(&note, "reason"),
            problem => text(problem, "kind"),
        };
        (text(&note, "state"), why)
    }

    /// A pull on `host`. Returns what it did with the relay note.
    fn pull(&self, host: &Host, args: &[&str], time: &str) -> Value {
        let args = [&["pull", "-f", "json"], args].concat();
        let output = self.gkeep(host, &args, time, &[]);
        assert_success(&output);
        let document: Value =
            serde_json::from_slice(&output.stdout).expect("a JSON document");
        find(&document["notes"], "relay")
    }

    /// Bring every clone up to date with every other one.
    fn settle(&self) {
        for _ in 0..2 {
            for host in self.hosts() {
                host.sync();
            }
        }
    }

    /// Dispatch on `host` takes the relay note's task.
    fn claim(&self, host: &Host, agent: &str) {
        claim(host, LOCATOR, agent, ONE);
    }

    /// The agent that `host` claimed the task for starts there.
    fn start(&self, host: &Host, agent: &str, time: &str) {
        let output = host.run(&[
            "agents",
            "update",
            "--agent",
            agent,
            "--run",
            ONE,
            "--state",
            "running",
            "--request",
            ONE,
            "--origin",
            "dispatch",
            "--host",
            host.name,
            "--launched-at",
            &at(time),
        ]);
        assert_success(&output);
    }

    /// Change the relay note on the phone.
    fn edit(&self, time: &str, title: Option<&str>, text: &str) {
        self.keep.edit_note("relay", |note| {
            note["edited"] = json!(at(time).replace("+00:00", "Z"));
            note["content"]["text"] = json!(text);
            if let Some(title) = title {
                note["content"]["title"] = json!(title);
            }
        });
    }

    fn title(&self) -> String {
        let relay = find(&json!(self.keep.keep_notes()), "relay");
        text(&relay["content"], "title")
    }

    fn is_archived(&self) -> bool {
        find(&json!(self.keep.keep_notes()), "relay")["archived"] == true
    }

    /// All clones agree, and nothing waits for Bryan in any of them.
    fn assert_quiet(&self) {
        for host in self.hosts() {
            let report = host.conflicts();
            assert_eq!(
                report["counts"]["open"], 0,
                "{}: {report:#}",
                host.name
            );
            assert_eq!(report["sync"]["state"], "ok", "{}", host.name);
            assert_eq!(host.head(), self.mac().head(), "{}", host.name);
        }
    }

    /// Every clone has exactly one task and one receipt for the relay note,
    /// and the receipt is finished and names the task.
    fn assert_one_task(&self, what: &str) {
        for host in self.hosts() {
            let who = format!("{what}, {}", host.name);
            let tasks = tasks(host);
            assert_eq!(tasks.len(), 1, "{who}: {tasks:#?}");
            assert!(tasks[0].ends_with(&format!(" ^{BLOCK}")), "{who}");
            let receipts = receipts(host);
            assert_eq!(receipts.len(), 1, "{who}: {receipts:#?}");
            assert_eq!(receipts[0]["state"], "verified", "{who}");
            assert_eq!(receipts[0]["handoff"]["block_id"], BLOCK, "{who}");
        }
        self.assert_quiet();
    }
}

fn gkeep(switch: &str) -> String {
    format!(
        "gkeep:\n  email: t@example.com\n  token_command: echo aas_et/x\n  sync: {switch}\n"
    )
}

fn find(notes: &Value, id: &str) -> Value {
    let notes = notes.as_array().expect("notes");
    let note = notes.iter().find(|note| note["id"] == id);
    note.unwrap_or(&Value::Null).clone()
}

/// Every line of `host`'s vault that links the relay note.
fn tasks(host: &Host) -> Vec<String> {
    tree_files(&host.vault)
        .into_iter()
        .filter(|(path, _)| path.extension().is_some_and(|ext| ext == "md"))
        .flat_map(|(_, bytes)| {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            text.lines()
                .filter(|line| line.contains(URL))
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Every import entry in `host`'s vault.
fn receipts(host: &Host) -> Vec<Value> {
    let Ok(files) = fs::read_dir(host.vault.join(".bob/gkeep/imports")) else {
        return Vec::new();
    };
    files
        .flat_map(|file| {
            let text = fs::read(file.unwrap().path()).unwrap();
            let file: Value =
                serde_json::from_slice(&text).expect("a JSON receipt");
            file["entries"].as_array().expect("entries").clone()
        })
        .collect()
}

fn is(state: &str, why: &str) -> (String, String) {
    (state.to_string(), why.to_string())
}

#[test]
fn a_note_is_not_taken_while_it_is_typed() {
    let drill = Drill::new("typing", vec![relay().text("")]);
    drill.edit("14:00", None, "## #+de");
    assert_eq!(drill.state("14:01"), is("waiting", "recent_edit"));
    drill.edit("14:02", None, "## #+dev\nCheck the");
    assert_eq!(drill.state("14:03"), is("waiting", "recent_edit"));
    assert_eq!(drill.title(), TITLE);
    assert!(tasks(drill.athena()).is_empty());

    drill.edit("14:04", None, "## #+dev\nCheck the runbook first.");
    assert_eq!(drill.state("14:06").0, "handed_over");
    assert_eq!(drill.state("14:11").0, "queued");
    drill.settle();
    drill.assert_one_task("typed");
    let dev = drill.mac().read("dev.md");
    assert!(
        dev.contains(
            "\n\t```sase @athena\n\tCheck the runbook first.\n\t```\n"
        ),
        "{dev}"
    );
}

/// The two ways Bryan tags a note on his phone. Keep makes a label of every
/// hashtag he picks, and leaves out its first `#`.
#[test]
fn a_typed_tag_and_a_label_start_the_same_agent() {
    for (way, text) in [
        ("typed", "- Some note..\n\n#+sase #grill #plan ##"),
        ("label", "- Some note..\n\n#+sase #grill #plan"),
    ] {
        let foobar = note("foobar")
            .id("relay")
            .url(URL)
            .text(text)
            .label("#")
            .label("+sase")
            .label("grill")
            .label("plan")
            .created("2026-12-22T08:00:00Z");
        let drill = Drill::new(way, vec![foobar]);
        let athena = drill.athena();
        drill.mac().write("sase.md", BOB);
        drill.settle();
        assert_eq!(drill.state("14:00").0, "handed_over", "{way}");
        drill.settle();

        let filed = athena.read("sase.md");
        let (_, task) = filed.split_once("## Tasks\n").expect("tasks");
        let (line, children) =
            task.trim_start().split_once('\n').expect("children");
        assert!(line.starts_with("- [ ] #task foobar #agent [💡]"), "{line}");
        assert!(line.ends_with(" ^foobar"), "{way}: {line}");
        assert_eq!(
            children,
            "\t```sase @athena\n\t#grill #plan\n\t```\n\t- Some note..\n",
            "{way}"
        );
        let requests_now = requests(athena);
        assert_eq!(requests_now.len(), 1, "{way}: {requests_now:#?}");
        let block = &requests_now[0]["sase_block"];
        assert_eq!(block["text"], "#grill #plan", "{way}");
        assert_eq!(block["diagnostics"], json!([]), "{way}");

        // Labels come and go after that. The agent is started once.
        for labels in [
            json!(["+sase", "grill", "plan"]),
            json!([]),
            json!(["#", "+sase", "+dev", "research"]),
        ] {
            drill
                .keep
                .edit_note("relay", |note| note["labels"] = labels.clone());
            assert_eq!(drill.state("14:05").0, "queued", "{way}: {labels}");
        }
        drill.settle();
        assert_eq!(requests(athena), requests_now, "{way}");
        for host in drill.hosts() {
            assert_eq!(tasks(host).len(), 1, "{way}, {}", host.name);
            assert_eq!(receipts(host).len(), 1, "{way}, {}", host.name);
        }
        drill.assert_quiet();
    }
}

/// A sync on athena that dies after `step`. The vault sync of the next minute
/// takes whatever it left to the Mac.
fn crash(drill: &Drill, step: &str) {
    let step = format!("BOB_GKEEP_TEST_FAIL_AFTER_{step}");
    let output = drill.gkeep(
        drill.athena(),
        &["sync"],
        "14:00",
        &[(step.as_str(), "crash")],
    );
    assert_eq!(output.status.code(), Some(1), "{step}");
    drill.athena().sync();
    drill.mac().sync();
}

/// Bryan pulls on the Mac before athena's next run, so both machines settle
/// what the crash left.
fn crash_at(step: &str) {
    let drill = Drill::new(&format!("crash-{step}"), vec![relay()]);
    crash(&drill, step);
    let left = drill.pull(drill.mac(), &[], "14:03");
    assert_eq!(left["action"], "leave", "{left}");
    assert!(!drill.is_archived());
    let filed = match drill.state("14:05").0.as_str() {
        "handed_over" => "14:05",
        "queued" => "14:00",
        state => panic!("{state}"),
    };
    drill.settle();
    drill.assert_one_task(step);
    assert_eq!(drill.state("14:10").0, "queued");
    assert_eq!(drill.title(), QUEUED.replace("14:00", filed));
    assert_eq!(requests(drill.athena()).len(), 1);
    assert_eq!(drill.pull(drill.mac(), &[], "14:10")["state"], "queued");
    drill.settle();
    drill.assert_one_task(step);
}

#[test]
fn a_crash_before_the_task_is_written_costs_nothing() {
    crash_at("PREPARE");
}

#[test]
fn a_crash_after_the_task_is_written_costs_nothing() {
    crash_at("TARGET");
}

#[test]
fn a_crash_before_the_receipt_is_finished_costs_nothing() {
    crash_at("VERIFY");
}

#[test]
fn a_crash_after_the_receipt_is_finished_costs_nothing() {
    crash_at("RECEIPT");
}

#[test]
fn a_crash_after_the_commit_costs_nothing() {
    crash_at("COMMIT");
}

#[test]
fn a_crash_after_the_title_edit_costs_nothing() {
    crash_at("RETITLE");
}

#[test]
fn two_machines_can_finish_one_receipt_in_their_own_words() {
    let drill = Drill::new("both-finish", vec![relay()]);
    crash(&drill, "TARGET");
    // The digest in a finished receipt is that of the note on that machine.
    let dev = drill.mac().read("dev.md");
    drill.mac().write(
        "dev.md",
        &format!("{dev}- [ ] #task Buy a fuse ^buy-fuse\n"),
    );
    drill.pull(drill.mac(), &[], "14:03");
    assert_eq!(drill.state("14:05").0, "queued");
    assert_ne!(receipts(drill.mac()), receipts(drill.athena()));
    drill.settle();
    drill.assert_one_task("both finished it");
    assert!(drill.athena().read("dev.md").contains("^buy-fuse"));
}

#[test]
fn two_machines_can_each_go_on_after_a_crash() {
    let drill = Drill::new(
        "both-go-on",
        vec![relay(), note("Call the dentist #+dev").id("dentist")],
    );
    crash(&drill, "PREPARE");
    // Both drop the receipt that came to nothing, and both write a new one.
    let output = drill.gkeep(drill.mac(), &["pull"], "14:03", &[]);
    assert_success(&output);
    assert_eq!(drill.state("14:05").0, "handed_over");
    drill.settle();
    for host in drill.hosts() {
        let mut ids: Vec<String> = receipts(host)
            .iter()
            .map(|entry| text(entry, "id"))
            .collect();
        ids.sort();
        assert_eq!(ids, ["dentist", "relay"], "{}", host.name);
        let dev = host.read("dev.md");
        for task in ["Call the dentist", TITLE] {
            assert_eq!(dev.matches(task).count(), 1, "{}: {dev}", host.name);
        }
    }
    drill.assert_quiet();
}

#[test]
fn a_record_that_proves_nothing_waits_for_bryan() {
    let drill = Drill::new("unproven", vec![relay()]);
    crash(&drill, "PREPARE");
    // The note has changed since, so its text no longer says whether the task
    // was ever in it.
    let dev = drill.mac().read("dev.md");
    drill.mac().write(
        "dev.md",
        &format!("{dev}- [ ] #task Buy a fuse ^buy-fuse\n"),
    );
    drill.settle();
    let athena = drill.athena();
    let output = drill.gkeep(athena, &["sync"], "14:05", &[]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let imports = athena.vault.join(".bob/gkeep/imports");
    let record = fs::read_dir(&imports).unwrap().next().unwrap().unwrap();
    let error = stderr(&output);
    assert!(error.contains("cannot be proven"), "{error}");
    assert!(error.contains(path_str(&record.path())), "{error}");
    assert!(tasks(athena).is_empty());
    assert_eq!(drill.title(), TITLE);

    // There is no task, so Bryan deletes the record.
    fs::remove_file(record.path()).unwrap();
    assert_eq!(drill.state("14:10").0, "handed_over");
    drill.settle();
    drill.assert_one_task("after the record is gone");
}

#[test]
fn a_mac_pull_files_nothing_and_clears_the_note_once_its_agent_runs() {
    let drill = Drill::new("mac", vec![relay()]);
    let (mac, athena) = (drill.mac(), drill.athena());
    let left = |time: &str, state: &str| {
        let note = drill.pull(mac, &[], time);
        assert_eq!(note["state"], state, "{time}: {note}");
        assert_eq!(note["action"], "leave", "{time}: {note}");
        assert!(!drill.is_archived(), "{time}");
    };
    left("13:59", "waiting");
    assert_eq!(drill.state("14:00").0, "handed_over");
    assert_eq!(drill.title(), QUEUED);
    // Only the title knows, until the vault is in sync.
    left("14:01", "held");
    drill.settle();
    left("14:02", "queued");

    // Everything dispatch does on athena waits for the Mac to write it down.
    drill.claim(athena, "bob-7");
    assert_eq!(drill.state("14:05").0, "queued");
    drill.start(athena, "bob-7", "14:06");
    assert_eq!(drill.state("14:10").0, "launched");
    assert_eq!(
        drill.title(),
        "🤖 bob-7 · Dec 22 14:06 — Rotate the relay key"
    );
    left("14:11", "queued");

    drill.settle();
    let cleared = drill.pull(mac, &[], "14:15");
    assert_eq!(cleared["state"], "launched");
    assert_eq!(cleared["action"], "archive_only");
    assert_eq!(cleared["written"], false);
    assert_eq!(cleared["handoff"]["agent"], "bob-7");
    assert!(drill.is_archived());
    assert_eq!(drill.sync("14:15")["notes"], json!([]));
    drill.settle();
    drill.assert_one_task("cleared");
    assert!(requests(athena).is_empty());
}

#[test]
fn a_note_that_a_mac_imported_never_starts_an_agent() {
    let drill = Drill::new("mac-off", vec![relay()]);
    drill.switch_the_mac_off();
    let taken = drill.pull(drill.mac(), &[], "14:00");
    assert_eq!(taken["state"], "new");
    assert!(drill.is_archived());
    assert_eq!(drill.sync("14:00")["notes"], json!([]));
    drill.settle();
    // Not even when Bryan takes the note out of the archive again.
    drill
        .keep
        .edit_note("relay", |note| note["archived"] = json!(false));
    assert_eq!(drill.state("14:05"), is("problem", "already_task"));
    drill.settle();
    for host in drill.hosts() {
        assert_eq!(tasks(host).len(), 1, "{}", host.name);
        assert_eq!(receipts(host).len(), 1, "{}", host.name);
        assert!(!host.read("dev.md").contains("#agent"), "{}", host.name);
    }
    assert!(requests(drill.athena()).is_empty());
    drill.assert_quiet();

    // It leaves a note alone that athena was faster with.
    let drill = Drill::new("mac-off-late", vec![relay()]);
    drill.switch_the_mac_off();
    assert_eq!(drill.state("14:00").0, "handed_over");
    assert_eq!(drill.pull(drill.mac(), &[], "14:01")["state"], "held");
    drill.settle();
    assert_eq!(drill.pull(drill.mac(), &[], "14:02")["state"], "queued");
    drill.settle();
    drill.assert_one_task("athena was faster");
}

#[test]
fn a_wrong_project_is_on_the_title_until_it_is_fixed() {
    let drill = Drill::new("problem", vec![relay().text("## #+dv Go")]);
    let wrong = "⚠️ No project \"dv\" — Rotate the relay key";
    assert_eq!(drill.state("14:00"), is("problem", "unknown_project"));
    assert_eq!(drill.title(), wrong);
    let left = drill.pull(drill.mac(), &[], "14:01");
    assert_eq!(left["state"], "problem");
    assert_eq!(left["action"], "leave");

    drill.edit("14:04", None, "## #+dev Go");
    assert_eq!(drill.state("14:05"), is("waiting", "recent_edit"));
    assert_eq!(drill.title(), wrong);
    assert_eq!(drill.state("14:10").0, "handed_over");
    assert_eq!(drill.title(), QUEUED.replace("14:00", "14:10"));
    drill.settle();
    drill.assert_one_task("fixed");
    drill.claim(drill.athena(), "bob-7");
    drill.start(drill.athena(), "bob-7", "14:12");
    assert_eq!(drill.state("14:15").0, "launched");
    assert_eq!(
        drill.title(),
        "🤖 bob-7 · Dec 22 14:12 — Rotate the relay key"
    );
}

#[test]
fn text_from_after_the_handoff_becomes_a_revised_task() {
    let drill = Drill::new("revised", vec![relay()]);
    let (mac, athena) = (drill.mac(), drill.athena());
    assert_eq!(drill.state("14:00").0, "handed_over");
    drill.edit("14:01", None, "## #+dev\nAnd the pager.");
    assert_eq!(drill.state("14:05").0, "queued");
    drill.settle();
    assert_eq!(drill.pull(mac, &[], "14:06")["action"], "leave");
    drill.claim(athena, "bob-7");
    drill.start(athena, "bob-7", "14:07");
    drill.settle();

    let filed = drill.pull(mac, &[], "14:10");
    assert_eq!(filed["state"], "launched");
    assert_eq!(filed["action"], "write_revision");
    assert!(drill.is_archived());
    drill.settle();
    for host in drill.hosts() {
        let tasks = tasks(host);
        let is_revised = |task: &&String| task.contains("key · revised [💡]");
        assert_eq!(tasks.len(), 2, "{}: {tasks:#?}", host.name);
        assert_eq!(tasks.iter().filter(is_revised).count(), 1, "{tasks:#?}");
        assert_eq!(receipts(host).len(), 2, "{}", host.name);
        let dev = host.read("dev.md");
        assert!(dev.contains("\n\t```sase @athena\n\tAnd the pager.\n\t```\n"));
        assert!(dev.contains("|🤖 bob-7]]"), "{dev}");
        assert!(!dev.contains("#agent"), "{dev}");
    }
    assert!(requests(athena).is_empty());
    assert_eq!(drill.sync("14:15")["notes"], json!([]));
    drill.assert_quiet();
}

#[test]
fn an_agent_on_apollo_marks_the_title_from_athena() {
    let drill = Drill::new(
        "apollo",
        vec![relay().text("## #+tailnet #@apollo #plan Check it.")],
    );
    let (athena, apollo) = (drill.athena(), &drill.fleet.apollo);
    assert_eq!(drill.state("14:00").0, "handed_over");
    let dev = athena.read("dev.md");
    assert!(
        dev.contains("\n\t```sase @apollo\n\t+tailnet #plan Check it.\n"),
        "{dev}"
    );
    athena.sync();
    apollo.sync();
    assert_eq!(requests(athena)[0]["machine"]["owned"], false);
    assert_eq!(requests(apollo)[0]["machine"]["owned"], true);
    drill.claim(apollo, "bob-7");
    drill.start(apollo, "bob-7", "14:03");
    assert_eq!(drill.state("14:05").0, "queued");

    // The Mac sleeps. What apollo queued for it is enough.
    apollo.sync();
    athena.sync();
    let marked = "🤖 bob-7 @apollo · Dec 22 14:03 — Rotate the relay key";
    assert_eq!(drill.state("14:10").0, "launched");
    assert_eq!(drill.title(), marked);
    drill.settle();
    assert_eq!(drill.state("14:15").0, "launched");
    assert_eq!(drill.title(), marked);
    let cleared = drill.pull(drill.mac(), &[], "14:15");
    assert_eq!(cleared["action"], "archive_only");
    assert_eq!(cleared["handoff"]["launched_on"], "apollo");
    drill.assert_one_task("on apollo");
}

#[test]
fn some_notes_never_start_an_agent() {
    let tagged = |id: &str, title: &str| {
        let mut copy = relay().id(id).build();
        copy["content"]["title"] = json!(title);
        copy
    };
    let started = "🤖 bob-7 · Dec 21 14:06 — Rotate the relay key";
    let mut notes = vec![
        tagged("shared", TITLE),
        tagged("pinned", TITLE),
        tagged("queued-copy", QUEUED),
        tagged("started-copy", started),
        note("How the tags work")
            .id("quoted")
            .text("End a note with `## #+dev`, and #agent does the rest.")
            .build(),
        note("Try the tags")
            .id("apart")
            .text("With ## in it, a note starts an agent.\nIt runs in #+dev then.")
            .build(),
    ];
    // Keep lost track of who has the first one, which counts as shared.
    notes[0]["collaborators"] = json!(null);
    notes[1]["pinned"] = json!(true);
    let drill = Drill::new("never", Vec::new());
    drill.keep.keep("t@example.com", notes);

    for time in ["14:00", "14:05", "15:30"] {
        let notes = drill.sync(time)["notes"].clone();
        for (id, state, why) in [
            ("shared", "held", "shared"),
            ("pinned", "held", "pinned"),
            ("queued-copy", "held", "marked"),
            ("started-copy", "held", "marked"),
            ("apart", "problem", "apart"),
        ] {
            let note = find(&notes, id);
            assert_eq!(note["state"], state, "{id} at {time}: {note}");
            let code = match &note["problem"] {
                Value::Null => text(&note, "reason"),
                problem => text(problem, "kind"),
            };
            assert_eq!(code, why, "{id} at {time}");
        }
        assert_eq!(find(&notes, "quoted"), Value::Null);
    }
    assert!(receipts(drill.athena()).is_empty());
    assert_eq!(drill.athena().read("dev.md"), DEV);

    // A pull has only one ordinary note to import, and `#agent` in it is text.
    let output = drill.gkeep(drill.mac(), &["pull"], "15:30", &[]);
    assert_success(&output);
    let notes = json!(drill.keep.keep_notes());
    for (id, title) in [
        ("shared", TITLE),
        ("pinned", TITLE),
        ("queued-copy", QUEUED),
        ("started-copy", started),
        ("apart", "⚠️ Put ## and #+dev together — Try the tags"),
    ] {
        let note = find(&notes, id);
        assert_eq!(note["content"]["title"], title, "{id}");
        assert_eq!(note["archived"], false, "{id}");
    }
    assert_eq!(find(&notes, "quoted")["archived"], true);
    drill.settle();
    assert!(requests(drill.athena()).is_empty());
    let inbox = drill.athena().read("gkeep_inbox.md");
    assert!(inbox.contains("How the tags work"), "{inbox}");
    drill.assert_quiet();
}
