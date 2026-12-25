use std::{ffi::OsStr, fs, path::PathBuf};

use chrono::{DateTime, FixedOffset, TimeDelta};
use serde_json::json;

use super::{
    delivery::{self, Writer},
    enqueue::{self, Draft, Enqueued, Route},
    event::{Delivered, Enrolled, Target},
    operation::{self, EditTask, Operation, Plan},
    overview::{self, Trouble},
    *,
};
use crate::native::{
    conflict_journal::{self, Reply},
    conflicts::Evidence,
    env::TestEnvGuard,
    ob::ChildEnv,
    pref_journal::NOTE_QUEUE,
    vault_rewrite::{self, FaultPoint},
};

pub(super) const NOON: &str = "2026-12-22T12:00:00-05:00";
const GARDEN: &str = "# Garden\n\n- [ ] #task Order seed trays ^trays\n\t- Two sizes\n- [ ] #task Water the beds ^beds\n";
const TRAYS: &str = "- [ ] #task Order seed trays ^trays\n\t- Two sizes";
const BEDS: &str = "- [ ] #task Water the beds ^beds";

fn noon() -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(NOON).unwrap()
}

/// A vault with a remote branch, seen from one machine.
pub(super) struct Vault {
    pub(super) temp: tempfile::TempDir,
    pub(super) root: PathBuf,
    pub(super) env: ChildEnv,
    _guard: TestEnvGuard,
}

pub(super) fn vault() -> Vault {
    let temp = tempfile::tempdir().expect("scratch dir");
    let root = temp.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    let state = temp.path().join("state");
    let config = temp.path().join("config.yml");
    fs::write(&config, "notes:\n  servers: [apollo]\n").unwrap();
    let guard = TestEnvGuard::set(&[
        ("XDG_STATE_HOME", Some(state.as_os_str())),
        ("BOB_DIR", Some(root.as_os_str())),
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("HOSTNAME", Some(OsStr::new("mac"))),
    ]);
    let vault = Vault {
        temp,
        root,
        env: ChildEnv::new(),
        _guard: guard,
    };
    vault.git(&["init", "-q"]);
    vault.git(&["config", "user.email", "t@t"]);
    vault.git(&["config", "user.name", "t"]);
    vault.put("garden.md", GARDEN);
    vault.commit();
    vault
}

impl Vault {
    fn git(&self, args: &[&str]) {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()
            .expect("git runs");
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    pub(super) fn put(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }

    pub(super) fn read(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
    }

    pub(super) fn commit(&self) {
        self.git(&["add", "-A", "-f", "."]);
        self.git(&["commit", "-qm", "work", "--allow-empty"]);
    }

    /// As after a push or a fetch.
    fn publish(&self) {
        self.git(&["update-ref", "refs/remotes/origin/master", "HEAD"]);
    }

    pub(super) fn writer(&self) -> Writer<'_> {
        Writer {
            vault: &self.root,
            child_env: &self.env,
            host: "mac",
            ts: NOON,
        }
    }

    /// Enroll this machine, and let everybody know.
    pub(super) fn enroll(&self) {
        delivery::enroll(self.writer(), false).unwrap().unwrap();
        self.publish();
    }

    pub(super) fn queue(&self) -> Queue {
        Queue::read(&self.root).unwrap()
    }

    /// What the enrolled machine would say of itself with another Bob.
    pub(super) fn say(&self, enrolled: &Enrolled) {
        conflict_journal::append_to(
            &self.root,
            NOTE_QUEUE,
            &enrolled.host,
            std::slice::from_ref(enrolled),
        )
        .unwrap();
    }

    pub(super) fn append(&self, changes: &[Queued]) {
        conflict_journal::append_to(&self.root, NOTE_QUEUE, "apollo", changes)
            .unwrap();
        self.commit();
        self.publish();
    }

    pub(super) fn plan(&self, change: &Queued) -> Plan {
        let settings = crate::native::note_tasks::read_settings(&self.root);
        let record = operation::record(&self.root, change, &settings);
        let evidence =
            Evidence::gather(&self.root, &self.env, [&record].into_iter());
        operation::plan(&self.root, &evidence, change)
    }

    /// The way a change takes on `host`. Only the Mac's state is this one's.
    fn route(&self, host: &str, path: &str) -> Route {
        let state = self.temp.path().join(host);
        let _guard = (host != "mac").then(|| {
            TestEnvGuard::set(&[("XDG_STATE_HOME", Some(state.as_os_str()))])
        });
        enqueue::route(&self.root, &self.queue(), host, path, &edit("a", "b"))
            .unwrap()
    }
}

fn edit(before: &str, after: &str) -> Operation {
    Operation::EditTask(EditTask {
        before: before.to_string(),
        after: after.to_string(),
    })
}

fn target(block: &str) -> Target {
    Target {
        path: "garden.md".to_string(),
        block: Some(block.to_string()),
    }
}

pub(super) fn queued(id: &str, seq: u64, after: &[&str]) -> Queued {
    Queued {
        v: 1,
        ts: NOON.to_string(),
        host: "apollo".to_string(),
        kind: "queued".to_string(),
        event: id.to_string(),
        seq,
        after: after.iter().map(|id| id.to_string()).collect(),
        target: target("trays"),
        operation: edit(TRAYS, &TRAYS.replace(" ^", " #today ^")).to_value(),
    }
}

/// The change to the trays, from one text to another.
fn change(before: &str, after: &str) -> Queued {
    Queued {
        operation: edit(before, after).to_value(),
        ..queued("q-1", 1, &[])
    }
}

fn delivered(id: &str, after: &[String]) -> Delivered {
    Delivered::new(id, after, "i-mac", "garden.md", "mac", NOON)
}

pub(super) fn enrolled(installation: &str, after: &[&Enrolled]) -> Enrolled {
    Enrolled::new(
        installation,
        after.iter().map(|it| it.event.clone()).collect(),
        operation::supported(),
        installation,
        NOON,
    )
}

fn states(queue: &Queue) -> Vec<(&str, State)> {
    queue
        .changes()
        .into_iter()
        .map(|(change, state)| (change.event.as_str(), state))
        .collect()
}

#[test]
fn a_change_waits_until_what_it_follows_is_in_the_notes() {
    let waits = |id: &str| State::Waiting(id.to_string());
    let mut queue = Queue::default();
    queue.streams.queued = vec![
        queued("q-1", 1, &[]),
        queued("q-2", 2, &["q-1"]),
        queued("q-3", 3, &["q-2"]),
        queued("q-4", 4, &["q-missing"]),
        queued("q-5", 5, &["q-6"]),
        queued("q-6", 6, &["q-5"]),
        queued("q-7", 7, &[]),
    ];
    let all = states(&queue);
    assert_eq!(all[0], ("q-1", State::Ready));
    assert_eq!(all[1], ("q-2", waits("q-1")));
    assert_eq!(all[2], ("q-3", waits("q-2")));
    assert_eq!(all[3], ("q-4", waits("q-missing")), "it has not arrived");
    assert_eq!(all[4].1, waits("q-6"), "a circle never moves");
    assert_eq!(all[5].1, waits("q-5"));
    assert_eq!(all[6], ("q-7", State::Ready), "unrelated work goes on");
    assert_eq!(queue.followers("q-1"), 2);
    assert_eq!(queue.followers("q-3"), 0);

    queue.streams.delivered.push(delivered("q-1", &[]));
    let all = states(&queue);
    assert_eq!(all[0], ("q-1", State::Delivered));
    assert_eq!(all[1], ("q-2", State::Ready));
    assert_eq!(queue.pending().len(), 6);
}

#[test]
fn what_becomes_of_a_held_change_follows_from_its_conflict() {
    let vault = vault();
    let settings = crate::native::note_tasks::read_settings(&vault.root);
    let first = queued("q-1", 1, &[]);
    vault.append(&[first.clone(), queued("q-2", 2, &["q-1"])]);
    let write = |event: &dyn Fn(Option<&Change>) -> serde_json::Value| {
        let known = vault.queue().hold("q-1").cloned();
        conflict_journal::append(&vault.root, "mac", &[event(known.as_ref())])
            .unwrap();
        states(&vault.queue())
            .into_iter()
            .map(|(_, state)| state)
            .collect::<Vec<_>>()
    };
    let waits = State::Waiting("q-1".to_string());
    let answer = |answer: &'static str| {
        move |known: Option<&Change>| {
            let known = known.unwrap();
            json!(Reply::answered(
                &known.opened.id,
                &known.heads,
                answer,
                "mac",
                NOON
            ))
        }
    };
    let reopen = |known: Option<&Change>| {
        let known = known.unwrap();
        json!(Reply::reopened(&known.opened.id, &known.heads, "mac", NOON))
    };
    let held = write(&|_| {
        let record = operation::record(&vault.root, &first, &settings);
        json!(conflict_journal::held(record, "mac", NOON))
    });
    assert_eq!(held, [State::Held, waits.clone()]);
    assert_eq!(
        write(&answer(DISMISS)),
        [State::Dismissed, State::Dismissed]
    );
    assert_eq!(write(&reopen), [State::Held, waits.clone()]);
    assert_eq!(write(&answer(RETRY)), [State::Ready, waits.clone()]);

    // Delivered after the answer, and then doubted by a later event.
    let heads = vault.queue().hold("q-1").unwrap().heads.clone();
    conflict_journal::append_to(
        &vault.root,
        NOTE_QUEUE,
        "mac",
        &[delivered("q-1", &heads)],
    )
    .unwrap();
    assert_eq!(states(&vault.queue())[0].1, State::Delivered);
    assert_eq!(write(&reopen), [State::Held, waits]);
}

#[test]
fn only_one_enrollment_at_a_time_counts() {
    let mut streams = Streams::default();
    assert_eq!(streams.applier(), Applier::Nobody);
    let mac = enrolled("i-mac", &[]);
    streams.enrolled.push(mac.clone());
    assert_eq!(streams.applier(), Applier::One(&mac));
    let studio = enrolled("i-studio", &[]);
    streams.enrolled.push(studio.clone());
    assert_eq!(streams.applier(), Applier::Rivals(vec![&mac, &studio]));
    let again = enrolled("i-mac", &[&mac, &studio]);
    streams.enrolled.push(again.clone());
    assert_eq!(streams.applier(), Applier::One(&again));

    // Neither the others nor an older machine speaks up over it.
    let says = |installation: &str, host: &str| {
        delivery::enrollment(&streams, installation, host, NOON)
    };
    assert_eq!(says("i-studio", "i-studio"), None);
    assert_eq!(says("i-mac", "i-mac"), None);
    let renamed = says("i-mac", "bob-cli-ew").expect("a new name");
    assert_eq!(renamed.after, [again.event]);
}

#[test]
fn a_stream_speaks_only_for_its_own_host() {
    let vault = vault();
    let mut foreign = queued("q-1", 1, &[]);
    foreign.host = "../athena".to_string();
    vault.append(&[foreign, queued("q-2", 2, &[])]);
    let streams = vault.queue().streams;
    assert_eq!(streams.queued.len(), 1);
    assert_eq!(
        streams.warnings,
        [".bob/note-queue/apollo.jsonl:1 names another host"]
    );
}

#[test]
fn a_change_is_made_on_top_of_what_was_edited_since() {
    let vault = vault();
    let begun = TRAYS.replace("[ ]", "[/]");
    let make = |note: &str, before: &str, after: &str| {
        vault.put("garden.md", note);
        match vault.plan(&change(before, after)) {
            Plan::Make { path, files, .. } => {
                assert_eq!(path, "garden.md");
                assert_eq!(files.len(), 1);
                String::from_utf8(files[0].1.clone()).unwrap()
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        make(GARDEN, TRAYS, &begun),
        GARDEN.replacen("[ ]", "[/]", 1)
    );
    // Another line of the task, and another task.
    let edited = GARDEN
        .replace("Two sizes", "Three sizes")
        .replace("Water", "Soak");
    assert_eq!(
        make(&edited, TRAYS, &begun),
        edited.replacen("[ ]", "[/]", 1)
    );
    // It keeps its depth and the note its line endings.
    let nested = GARDEN
        .replace("\n- [ ] #task Order", "\n- Spring\n\t- [ ] #task Order")
        .replace("\t- Two", "\t\t- Two")
        .replace('\n', "\r\n");
    assert_eq!(
        make(&nested, TRAYS, &begun),
        nested.replacen("[ ]", "[/]", 1)
    );
}

#[test]
fn a_change_that_would_need_guessing_is_held() {
    let vault = vault();
    let begun = TRAYS.replace("[ ]", "[/]");
    let started = change(TRAYS, &begun);
    let plan = |note: &str, change: &Queued| {
        vault.put("garden.md", note);
        vault.plan(change)
    };
    let hold = |reason: &str| Plan::Hold(reason.to_string());
    let done = Plan::Done {
        path: "garden.md".to_string(),
    };
    assert_eq!(plan(&GARDEN.replacen("[ ]", "[/]", 1), &started), done);
    assert_eq!(
        plan(&GARDEN.replacen("[ ]", "[x]", 1), &started),
        hold("The task was completed before apollo's change arrived.")
    );
    assert_eq!(
        plan(&GARDEN.replacen("[ ]", "[-]", 1), &started),
        hold("The task was cancelled before apollo's change arrived.")
    );
    assert_eq!(
        plan(&GARDEN.replacen("[ ]", "[?]", 1), &started),
        hold("The same words were edited before apollo's change arrived.")
    );
    assert_eq!(
        plan(&format!("# Garden\n\n{BEDS}\n"), &started),
        hold("The task is no longer in garden.")
    );
    assert_eq!(
        plan(&format!("{GARDEN}{TRAYS}\n"), &started),
        hold("2 tasks in garden have its ID.")
    );
    fs::remove_file(vault.root.join("garden.md")).unwrap();
    assert_eq!(vault.plan(&started), hold("garden no longer exists."));

    let mut later = started.clone();
    later.operation = json!({"type": "add_task", "v": 1});
    assert_eq!(plan(GARDEN, &later), Plan::Newer);
    later.operation = json!({"type": "edit_task", "v": 2});
    assert_eq!(plan(GARDEN, &later), Plan::Newer);

    let refused = |change: Queued, because: &str| {
        assert_eq!(
            plan(GARDEN, &change),
            Plan::Hold(format!(
                "Bob cannot use this change from apollo: {because}."
            ))
        );
    };
    refused(change(TRAYS, TRAYS), "it changes nothing");
    refused(
        change(TRAYS, BEDS),
        "it is not about one task with the ID ^trays",
    );
    refused(
        change(TRAYS, &format!("{begun}\n{BEDS}")),
        "it is not about one task with the ID ^trays",
    );
    let mut elsewhere = started.clone();
    elsewhere.target.block = None;
    refused(elsewhere.clone(), "it names no task");
    elsewhere.target.path = "notes/../../garden.md".to_string();
    refused(elsewhere, "\"notes/../../garden.md\" is not a note");
}

#[test]
fn a_note_behind_a_link_is_never_written() {
    let vault = vault();
    let outside = vault.temp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("garden.md"), GARDEN).unwrap();
    std::os::unix::fs::symlink(&outside, vault.root.join("linked")).unwrap();
    let mut change = queued("q-1", 1, &[]);
    change.target.path = "linked/garden.md".to_string();
    assert!(matches!(vault.plan(&change), Plan::Hold(_)));
}

#[test]
fn a_change_goes_the_way_its_machine_and_the_queue_allow() {
    let vault = vault();
    // Nobody is enrolled yet.
    assert_eq!(vault.route("apollo", "garden.md"), Route::Direct);
    assert_eq!(vault.route("mac", "garden.md"), Route::Direct);
    vault.enroll();
    assert_eq!(vault.route("apollo", "garden.md"), Route::Queue);

    vault.append(&[queued("q-1", 1, &[])]);
    // The enrolled machine makes the queued change itself.
    assert_eq!(vault.route("mac", "garden.md"), Route::Direct);
    // Any other one would write over it, and may write elsewhere.
    assert_eq!(vault.route("studio", "shed.md"), Route::Direct);
    let Route::Wait(reason) = vault.route("studio", "garden.md") else {
        panic!("a pending change is in the way");
    };
    assert_eq!(
        reason,
        "a change to garden from apollo is still on its way; try again after the next sync, or see bob vault-sync status"
    );
    // Taking a server off the list ends its queueing, and nothing more.
    let config = vault.temp.path().join("none.yml");
    let _guard =
        TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
    assert_eq!(vault.route("apollo", "shed.md"), Route::Direct);
    assert!(matches!(vault.route("apollo", "garden.md"), Route::Wait(_)));
    // Nothing is decided from a config that cannot be read.
    fs::write(&config, "notes:\n  servers: 1\n").unwrap();
    let state = vault.temp.path().join("apollo");
    let _guard =
        TestEnvGuard::set(&[("XDG_STATE_HOME", Some(state.as_os_str()))]);
    let route = enqueue::route(
        &vault.root,
        &vault.queue(),
        "apollo",
        "shed.md",
        &edit("a", "b"),
    );
    assert!(route.is_err());
}

#[test]
fn a_server_queues_only_what_the_enrolled_machine_ever_knew() {
    let vault = vault();
    let mut old = enrolled("i-mac", &[]);
    old.operations.clear();
    vault.say(&old);
    assert_eq!(vault.route("apollo", "garden.md"), Route::Direct);
    let new = enrolled("i-mac", &[&old]);
    vault.say(&new);
    assert_eq!(vault.route("apollo", "garden.md"), Route::Queue);
    // Back to an older bob: the change waits, and is not written directly.
    let downgraded = Enrolled::new(
        "i-mac",
        vec![new.event.clone()],
        BTreeMap::new(),
        "i-mac",
        NOON,
    );
    vault.say(&downgraded);
    assert_eq!(vault.route("apollo", "garden.md"), Route::Queue);
}

#[test]
fn queueing_twice_gives_the_same_change() {
    let vault = vault();
    let draft = |key: &'static str, block: &str| Draft {
        key,
        target: target(block),
        after: Vec::new(),
        operation: edit(TRAYS, &TRAYS.replace("[ ]", "[/]")),
    };
    let queue = |draft: Draft<'_>| {
        enqueue::enqueue(&vault.queue(), "apollo", NOON, draft)
    };
    let new = |draft: Draft<'_>| match queue(draft) {
        Enqueued::New(change) => change,
        Enqueued::Known(change) => panic!("it has {change:?}"),
    };
    let first = new(draft("anchor 1", "trays"));
    assert!(first.event.starts_with("q-"));
    assert_eq!((first.seq, first.after.len()), (1, 0));

    // It lands in one commit with whatever else belongs to it.
    let file = enqueue::file_change(
        &vault.root,
        "apollo",
        std::slice::from_ref(&first),
    )
    .unwrap();
    vault_rewrite::commit_locked(&vault.root, &vault.env, "claim", vec![file])
        .unwrap();
    assert_eq!(vault.queue().streams.queued, [first.clone()]);

    assert_eq!(
        queue(draft("anchor 1", "trays")),
        Enqueued::Known(first.clone())
    );
    let second = new(draft("bind 1", "trays"));
    assert_ne!(second.event, first.event);
    assert_eq!(second.seq, 2);
    assert_eq!(second.after, [first.event.clone()], "it changes that task");
    let other = new(draft("anchor 2", "beds"));
    assert_eq!((other.seq, other.after.len()), (2, 0));
}

#[test]
fn a_note_saved_just_now_is_left_to_the_next_sync() {
    let vault = vault();
    vault.enroll();
    vault.append(&[queued("q-1", 1, &[])]);
    let edited = GARDEN.replace("Water", "Soak");
    vault.put("garden.md", &edited);
    let drained = delivery::drain(vault.writer()).unwrap();
    assert!(drained.made.is_empty() && drained.held.is_empty());
    assert_eq!(
        drained.failed,
        ["the change to \"Order seed trays\" from apollo is still queued: garden was just edited"]
    );
    assert_eq!(vault.read("garden.md"), edited);

    vault.commit();
    let drained = delivery::drain(vault.writer()).unwrap();
    assert_eq!(drained.made.len(), 1);
    assert_eq!(drained.files_committed, 2);
    assert!(vault.read("garden.md").contains("#today"));
}

#[test]
fn a_task_that_is_being_moved_is_not_held() {
    let vault = vault();
    vault.enroll();
    vault.append(&[queued("q-1", 1, &[])]);
    // Cut from one note, and not yet pasted into the other.
    vault.put("garden.md", &format!("# Garden\n\n{BEDS}\n"));
    let drained = delivery::drain(vault.writer()).unwrap();
    assert!(drained.held.is_empty());
    assert_eq!(drained.failed.len(), 1);
}

#[test]
fn a_crash_leaves_a_change_and_its_outcome_or_neither() {
    for point in [
        FaultPoint::BeforeWrite(1),
        FaultPoint::Staged(1),
        FaultPoint::Indexed,
        FaultPoint::Committed,
        FaultPoint::Recorded,
    ] {
        let vault = vault();
        vault.enroll();
        vault.append(&[queued("q-1", 1, &[])]);
        vault_rewrite::set_crash_at(Some(point));
        let drained = delivery::drain(vault.writer()).unwrap();
        vault_rewrite::set_crash_at(None);
        assert_eq!(drained.failed.len(), 1, "{point:?}");

        vault_rewrite::recover_pending(&vault.root, &vault.env).unwrap();
        let is_made =
            matches!(point, FaultPoint::Committed | FaultPoint::Recorded);
        assert_eq!(
            vault.read("garden.md").contains("#today"),
            is_made,
            "{point:?}"
        );
        assert_eq!(vault.queue().is_delivered("q-1"), is_made, "{point:?}");
        delivery::drain(vault.writer()).unwrap();
        assert_eq!(vault.read("garden.md").matches("#today").count(), 1);
        assert_eq!(vault.queue().streams.delivered.len(), 1, "{point:?}");
    }
}

#[test]
fn a_change_a_merge_took_out_again_is_not_forgotten() {
    let vault = vault();
    vault.enroll();
    vault.append(&[queued("q-1", 1, &[])]);
    delivery::drain(vault.writer()).unwrap();
    let made = || delivery::unpublished(&vault.root, &vault.env).unwrap();
    assert_eq!(made().len(), 1);
    assert!(delivery::keep(vault.writer(), made()).unwrap().is_empty());

    // The push was rejected, and the merge that followed lost the words.
    let before = made();
    vault.put("garden.md", GARDEN);
    vault.commit();
    assert_eq!(made().len(), 0, "an edit made earlier is somebody's wish");
    let said = delivery::keep(vault.writer(), before).unwrap();
    assert_eq!(
        said,
        ["the change to garden from apollo was lost in a merge and needs an answer; see bob conflicts"]
    );
    let queue = vault.queue();
    assert_eq!(states(&queue), [("q-1", State::Held)]);
    let known = queue.hold("q-1").unwrap();

    // Tried again, it is delivered a second time.
    let reply =
        Reply::answered(&known.opened.id, &known.heads, RETRY, "mac", NOON);
    conflict_journal::append(&vault.root, "mac", &[reply]).unwrap();
    vault.commit();
    assert_eq!(delivery::drain(vault.writer()).unwrap().made.len(), 1);
    assert!(vault.read("garden.md").contains("#today"));
    assert_eq!(states(&vault.queue()), [("q-1", State::Delivered)]);

    vault.publish();
    assert_eq!(made().len(), 0, "the remote has it");
}

#[test]
fn a_machine_that_is_not_the_enrolled_one_does_nothing() {
    let vault = vault();
    vault.append(&[queued("q-1", 1, &[])]);
    let idle = || {
        let drained = delivery::drain(vault.writer()).unwrap();
        assert!(drained.made.is_empty() && drained.failed.is_empty());
        assert_eq!(vault.read("garden.md"), GARDEN);
        delivery::needs_cycle(&vault.root, &vault.env, "mac").unwrap()
    };
    assert!(!idle(), "nobody enrolled it");
    delivery::enroll(vault.writer(), false).unwrap().unwrap();
    assert!(!idle(), "the remote does not know yet");
    vault.publish();
    assert!(
        delivery::needs_cycle(&vault.root, &vault.env, "mac").unwrap(),
        "now there is something to do"
    );
    // Another one takes over.
    let known = vault.queue().streams.enrolled[0].clone();
    let studio = enrolled("i-studio", &[&known]);
    conflict_journal::append_to(&vault.root, NOTE_QUEUE, "i-studio", &[studio])
        .unwrap();
    vault.commit();
    vault.publish();
    assert!(!idle(), "it was replaced");
    assert_eq!(
        delivery::enroll(vault.writer(), false).unwrap_err(),
        format!("i-studio [i-studio] has been enrolled since {NOON}; pass --replace to have this machine take over")
    );
}

#[test]
fn only_an_error_that_lasts_is_brought_up() {
    let vault = vault();
    let stall = |trouble: Option<&Trouble>, now| {
        let overview =
            overview::read(&vault.root, &vault.env, trouble, now).unwrap();
        overview::stall(&overview, now).map(|(key, _)| key)
    };
    let trouble = Trouble {
        message: "the disk is full".to_string(),
        since: NOON.to_string(),
    };
    let later = noon() + TimeDelta::minutes(30);
    assert_eq!(stall(Some(&trouble), later), None, "not enrolled");
    vault.enroll();
    assert_eq!(stall(None, later), None);
    assert_eq!(stall(Some(&trouble), noon()), None);
    assert_eq!(stall(Some(&trouble), later), Some("note-queue-error"));

    let mut newer = queued("q-1", 1, &[]);
    newer.operation = json!({"type": "edit_task", "v": 2});
    vault.append(&[newer]);
    assert_eq!(stall(None, noon()), Some("note-queue-unsupported"));
    conflict_journal::append_to(
        &vault.root,
        NOTE_QUEUE,
        "i-studio",
        &[enrolled("i-studio", &[])],
    )
    .unwrap();
    assert_eq!(stall(None, noon()), Some("note-queue-competing"));
}
