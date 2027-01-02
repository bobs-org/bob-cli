//! Idea notes end to end: interrupted and repeated runs, two machines, and
//! every way a task gets into an idea note and out again
//! (`docs/idea-notes.md`).

use std::path::PathBuf;

use serde_json::Value;

use crate::ideas::{configure, ideas, json_of, owner, Vault, HOME, PARK};
use crate::note_queue::{Fleet, Host};
use crate::support::*;

const SYNC: [&str; 4] = ["ideas", "sync", "-f", "json"];

/// The two notes of a pair, wherever it is.
trait Pair {
    fn text(&self, note: &str) -> String;

    /// Where the one live line with `^id` is, and the line.
    fn find(&self, id: &str) -> (&'static str, String) {
        let end = format!(" ^{id}");
        let mut found = Vec::new();
        for note in ["sase", "sase_ideas"] {
            let text = self.text(&format!("{note}.md"));
            let lines = text.lines().filter(|line| line.ends_with(&end));
            found.extend(lines.map(|line| (note, line.to_string())));
        }
        assert_eq!(found.len(), 1, "^{id}: {found:?}");
        found.remove(0)
    }

    fn note_of(&self, id: &str) -> &'static str {
        self.find(id).0
    }
}

impl Pair for Vault {
    fn text(&self, note: &str) -> String {
        self.read(note)
    }
}

impl Pair for Host {
    fn text(&self, note: &str) -> String {
        self.read(note)
    }
}

impl Vault {
    /// Run `args` at `now`, with every note left alone for an hour before.
    fn at(&self, now: &str, args: &[&str]) -> Value {
        let day = now[..10].replace('-', "");
        let day = self.root.join(format!("2026/{day}.md"));
        if !day.exists() {
            write_file(&day, "## Pomodoros\n- [ ] () — FIX\n  - context\n");
        }
        self.age();
        let output = self
            .bob(args)
            .env("BOB_NOW", now)
            .env("BOB_DAY_FILE", day)
            .output()
            .unwrap();
        assert_success(&output);
        json_of(&output)
    }

    /// Sync at `now`, and then again, which must change nothing.
    fn settle_pair(&self, now: &str) -> Value {
        let report = self.at(now, &SYNC);
        let notes = self.notes();
        let rest = self.at(now, &SYNC);
        assert_eq!(rest["commit"], Value::Null, "{rest:#}");
        assert_eq!(self.notes(), notes);
        report
    }

    fn assert_places(&self, places: &[(&str, &str, &str)]) {
        for (id, note, start) in places {
            let (found, line) = self.find(id);
            assert_eq!(found, *note, "{line}");
            assert!(line.starts_with(start), "{start}: {line}");
        }
    }

    fn capture(&self, draft: &str) -> Value {
        self.at(MORNING, &["capture", "-f", "json", "--", draft])
    }

    fn replace(&self, note: &str, from: &str, to: &str) {
        let text = self.read(note);
        assert_eq!(text.matches(from).count(), 1, "{from} in {text}");
        write_file(&self.root.join(note), &text.replace(from, to));
    }

    fn notes(&self) -> Vec<(PathBuf, String)> {
        let mut notes: Vec<_> = tree_files(&self.root)
            .into_iter()
            .filter(|(path, _)| path.extension().is_some_and(|ext| ext == "md"))
            .map(|(path, bytes)| {
                let path = path.strip_prefix(&self.root).unwrap().to_path_buf();
                (path, String::from_utf8(bytes).unwrap())
            })
            .collect();
        notes.sort();
        notes
    }
}

const MORNING: &str = "2026-10-05 09:30:00";

/// A pair whose sync writes four notes: both halves, and two that link to a
/// task that moves.
fn linked(name: &str) -> Vault {
    let vault = Vault::new(
        name,
        &format!("- [*] #task Live ^live\n{PARK}"),
        &format!("## Tasks\n\n{HOME}"),
    );
    write_file(&vault.root.join("diary.md"), "- [[sase_ideas#^home]]\n");
    assert_success(&vault.run(&["task", "reconcile", "-f", "json"]));
    git_in(&vault.root, ["add", "-A"]);
    git_in(
        &vault.root,
        ["commit", "-q", "--allow-empty", "-m", "settled"],
    );
    vault.age();
    vault
}

#[test]
fn a_run_stopped_after_any_write_ends_like_one_that_was_not() {
    let whole = linked("drill-whole");
    let (code, report) = whole.sync(&[]);
    assert_eq!(code, Some(0), "{report:#}");
    let writes = report["counts"]["files"].as_u64().unwrap();
    assert_eq!(writes, 4, "{report:#}");
    let wanted = whole.notes();
    for stop in 1..=writes {
        let vault = linked(&format!("drill-stop-{stop}"));
        let killed = vault
            .bob(&SYNC)
            .env("BOB_VAULT_REWRITE_TEST_DIE_AFTER", stop.to_string())
            .output()
            .unwrap();
        assert_eq!(killed.status.code(), Some(70), "after {stop}");
        // A parked task is never missing, not even now.
        for id in ["^park", "^live"] {
            assert!(vault.count(id) >= 1, "after {stop}: {id}");
        }
        let (code, report) = vault.sync(&[]);
        assert_eq!(code, Some(0), "after {stop}: {report:#}");
        assert_eq!(vault.notes(), wanted, "after {stop}");

        // And again: no write and no commit.
        vault.age();
        let head = vault.head();
        let (_, rest) = vault.sync(&["-s", "10m"]);
        assert_eq!(rest["commit"], Value::Null, "after {stop}: {rest:#}");
        assert_eq!((vault.head(), vault.notes()), (head, wanted.clone()));
    }
}

/// Write the pair on the Mac and bring it to everybody.
fn shared(name: &str) -> Fleet {
    let fleet = Fleet::enrolled(name);
    for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
        configure(host, "[athena, apollo]");
    }
    let body = format!("- [*] #task Live ^live\n{PARK}");
    fleet.mac.write("sase.md", &owner(&body));
    let stay = "- [?] #task Stay [priority:: high] ^stay\n";
    let kept = format!("## Tasks\n\n### P1\n\n{stay}\n### P3\n\n{HOME}");
    fleet.mac.write("sase_ideas.md", &ideas(&kept));
    sync_all(&fleet);
    fleet
}

fn sync_all(fleet: &Fleet) {
    for _ in 0..2 {
        for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
            host.sync();
        }
    }
}

fn move_tasks(host: &Host) -> Value {
    let output = host.run(&SYNC);
    assert_success(&output);
    json_of(&output)
}

/// What the server does while the Mac moves `^park` out and `^home` home.
fn edit_both(host: &Host) {
    for (note, line, added) in [
        ("sase.md", "^park\n", "\t- park seen on athena\n"),
        ("sase_ideas.md", "^home\n", "\t- home seen on athena\n"),
    ] {
        let text = host.read(note);
        assert!(text.contains(line), "{text}");
        host.write(note, &text.replace(line, &format!("{line}{added}")));
    }
}

/// No machine lost a task or what the server wrote. A task that both machines
/// changed may be in both notes: then `bob ideas check` names it, and its
/// conflict is open.
fn assert_nothing_lost(fleet: &Fleet, both: &[&str]) {
    for host in [&fleet.mac, &fleet.athena, &fleet.apollo] {
        let name = host.name;
        assert_eq!(host.head(), fleet.mac.head(), "{name}");
        let notes = ["sase.md", "sase_ideas.md"].map(|note| host.read(note));
        for id in ["prj", "live", "stay", "park", "home"] {
            let end = format!(" ^{id}\n");
            let copies = notes.iter().filter(|text| text.contains(&end));
            let wanted = if both.contains(&id) { 2 } else { 1 };
            assert_eq!(copies.count(), wanted, "{name}: {id}: {notes:#?}");
        }
        for text in
            ["- a note", "- park seen on athena", "- home seen on athena"]
        {
            assert!(notes.concat().contains(text), "{name}: {text}");
        }
        let conflicts = host.conflicts();
        let open = conflicts["counts"]["open"].as_u64().unwrap();
        assert_eq!(open, both.len() as u64, "{name}: {conflicts:#}");
        let check = host.run(&["ideas", "check", "-f", "json"]);
        let check = json_of(&check);
        let errors: Vec<_> = check["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|finding| finding["severity"] == "error")
            .map(|finding| finding["code"].as_str().unwrap())
            .collect();
        assert_eq!(errors, vec!["in_both_notes"; both.len()], "{check:#}");
    }
}

/// Bryan keeps the copies with the server's notes and drops the others.
fn keep_one_copy(fleet: &Fleet) {
    let mac = &fleet.mac;
    for (note, line, rest) in [
        ("sase_ideas.md", "^park\n", "\t- a note\n"),
        ("sase.md", "^home\n", ""),
    ] {
        let text = mac.read(note);
        let start = text[..text.find(line).unwrap()].rfind("- [").unwrap();
        let block =
            format!("{}{line}{rest}", &text[start..text.find(line).unwrap()]);
        mac.write(note, &text.replace(&block, ""));
    }
    for id in ["park", "home"] {
        let conflicts = mac.conflicts();
        let found =
            conflicts["items"].as_array().unwrap().iter().find(|item| {
                item["current"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("^{id}"))
            });
        let id = found.expect("an open conflict")["id"].as_str().unwrap();
        let revision = conflicts["revision"].as_str().unwrap();
        assert_success(&mac.run(&[
            "conflicts",
            "resolve",
            "-i",
            id,
            "-c",
            "keep",
            "-R",
            revision,
        ]));
    }
}

fn age_pair(host: &Host) {
    for note in ["sase.md", "sase_ideas.md"] {
        touch_mtime_offset(&host.vault.join(note), -3600);
    }
}

#[test]
fn a_note_added_on_a_server_before_the_move_goes_along() {
    let fleet = shared("ideas-before");
    edit_both(&fleet.athena);
    fleet.athena.sync();
    assert_eq!(move_tasks(&fleet.mac)["counts"]["moves"], 2);
    sync_all(&fleet);
    assert_nothing_lost(&fleet, &[]);
    assert!(fleet
        .mac
        .read("sase_ideas.md")
        .contains("- park seen on athena"));
    assert!(fleet.mac.read("sase.md").contains("- home seen on athena"));
}

#[test]
fn a_note_added_on_a_server_after_the_move_is_not_lost() {
    let fleet = shared("ideas-after");
    edit_both(&fleet.athena);
    assert_eq!(move_tasks(&fleet.mac)["counts"]["moves"], 2);
    fleet.athena.sync();
    sync_all(&fleet);
    move_tasks(&fleet.mac);
    sync_all(&fleet);
    assert_nothing_lost(&fleet, &["park", "home"]);

    // One copy of each goes, and the next run puts the other in its place.
    keep_one_copy(&fleet);
    age_pair(&fleet.mac);
    move_tasks(&fleet.mac);
    sync_all(&fleet);
    assert_nothing_lost(&fleet, &[]);
    for (id, note) in [("park", "sase_ideas"), ("home", "sase")] {
        assert_eq!(fleet.athena.note_of(id), note);
    }
}

#[test]
fn a_note_pushed_by_a_server_during_the_move_is_not_lost() {
    // Before the sync ahead of the move, and after it.
    for (name, git, both) in [
        ("ideas-pushed", " push origin ", vec![]),
        ("ideas-committed", " commit -F - ", vec!["park", "home"]),
    ] {
        let fleet = shared(name);
        edit_both(&fleet.athena);
        let athena = shell_sync(&fleet.athena);
        let path = fleet.mac.before_git(git, &athena);
        let output = fleet.mac.bob(&SYNC).env("PATH", path).output().unwrap();
        assert_success(&output);
        assert!(fleet.mac.root.join("ran").exists(), "no git {git}");
        sync_all(&fleet);
        move_tasks(&fleet.mac);
        sync_all(&fleet);
        assert_nothing_lost(&fleet, &both);
    }
}

/// A shell line that syncs `host`.
fn shell_sync(host: &Host) -> String {
    let command = host.bob(&["vault-sync"]);
    let mut words = vec!["env".to_string()];
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => words.push(shell_single_quote(&format!(
                "{}={}",
                key.to_str().unwrap(),
                value.to_str().unwrap()
            ))),
            None => {
                words.insert(1, "-u".to_string());
                words.insert(2, key.to_str().unwrap().to_string());
            }
        }
    }
    words.push(shell_single_quote(command.get_program().to_str().unwrap()));
    words.push("vault-sync".to_string());
    words.join(" ")
}

#[test]
fn a_task_closed_on_a_server_during_the_move_is_an_open_conflict() {
    let fleet = shared("ideas-closed");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    let text = athena.read("sase.md");
    athena.write("sase.md", &text.replace("[?] #task Park", "[x] #task Park"));
    move_tasks(mac);
    athena.sync();
    sync_all(&fleet);
    move_tasks(mac);
    sync_all(&fleet);
    for host in [mac, athena, &fleet.apollo] {
        assert!(host.read("sase.md").contains("- [x] #task Park"));
        assert!(host.read("sase_ideas.md").contains("- [?] #task Park"));
        assert_eq!(host.conflicts()["counts"]["open"], 1, "{}", host.name);
    }
}

#[test]
fn a_priority_set_on_a_server_moves_the_task_on_the_mac() {
    let fleet = shared("ideas-synced");
    let (mac, athena) = (&fleet.mac, &fleet.athena);
    move_tasks(mac);
    sync_all(&fleet);
    let text = athena.read("sase.md");
    let parked =
        "[?] #task Live [priority:: high] [scheduled:: 2026-11-02] ^live";
    athena.write("sase.md", &text.replace("[*] #task Live ^live", parked));
    athena.sync();
    // The Mac has not seen it yet. Its next sync brings it.
    mac.sync();
    assert_eq!(move_tasks(mac)["counts"]["moves"], 1);
    sync_all(&fleet);
    for host in [mac, athena, &fleet.apollo] {
        assert_eq!(host.note_of("live"), "sase_ideas", "{}", host.name);
        assert_eq!(host.conflicts()["counts"]["open"], 0);
    }
}

#[test]
fn every_way_of_parking_a_task_moves_it_in() {
    let vault = Vault::new(
        "drill-in",
        "- [ ] #task Hand ^hand\n\
         - [ ] #task Decay [keeps:: 2] ^decay\n\
         - [ ] #task Roll [priority:: high] [scheduled:: 2026-10-05] ^roll\n\
         - [ ] #task Twice ^twice\n\
         - [ ] #task Weekly [repeat:: every week] ^weekly\n",
        "",
    );
    // What Alt+P and a step down the decay ladder leave.
    vault.replace(
        "sase.md",
        "- [ ] #task Hand ^hand\n",
        "- [?] #task Hand [priority:: low] [scheduled:: 2026-12-01] ^hand\n\
         \t- 🗓️ **SCHEDULE LOG**\n\
         \t\t- *2026-10-05 09:29 · 2026-12-01* — 🎲 P3 randomize · in **57** (31–90) days\n",
    );
    vault.replace(
        "sase.md",
        "- [ ] #task Decay [keeps:: 2] ^decay\n",
        "- [?] #task Decay [priority:: high] [scheduled:: 2026-10-09] ^decay\n\
         \t- 🥀 **ROTTEN LOG**\n\
         \t\t- *2026-10-05 09:29* — 🍂 Ready → P1 · after 2 keeps\n",
    );
    vault.replace(
        "sase.md",
        "#task Twice ^twice",
        "#task Twice [priority:: high] [priority:: low] ^twice",
    );
    vault.at(MORNING, &["task", "reroll", "-o", "-f", "json", "-s", "7"]);
    vault.capture("Paint the shed @sase:paint %p2");
    vault.capture("Call the bank @sase:bank %s3");

    let report = vault.settle_pair(MORNING);
    assert_eq!(report["counts"]["to_idea_note"], 4, "{report:#}");
    vault.assert_places(&[
        ("hand", "sase_ideas", "- [?] "),
        ("decay", "sase_ideas", "- [?] "),
        ("roll", "sase_ideas", "- [?] "),
        ("paint", "sase_ideas", "- [?] "),
        ("bank", "sase", "- [?] "),
        ("twice", "sase", "- [ ] "),
        ("weekly", "sase", "- [ ] "),
    ]);
    let idea = vault.read("sase_ideas.md");
    for log in ["🎲 P3 randomize", "🍂 Ready → P1", "🎲 P1 randomize"] {
        assert!(idea.contains(log), "{log} came along: {idea}");
    }

    // Another roll keeps it there, in its new group.
    vault.replace(
        "sase_ideas.md",
        "[priority:: low] [scheduled:: 2026-12-01]",
        "[priority:: lowest] [scheduled:: 2027-02-01]",
    );
    vault.settle_pair(MORNING);
    assert_eq!(vault.note_of("hand"), "sase_ideas");
    let idea = vault.read("sase_ideas.md");
    assert_text_order(
        &idea,
        &["### P1", "^decay", "### P2", "^paint", "### P4", "^hand"],
    );
}

#[test]
fn every_way_of_unblocking_a_task_brings_it_home() {
    let vault = Vault::new(
        "drill-out",
        "",
        "## Tasks\n\n\
         - [?] #task Waits [priority:: high] [dependsOn:: job__prep] ^waits\n\
         \t- ⛓️ **DEPENDS ON:** [[job#^prep]]\n\
         - [?] #task Closes [priority:: low] [scheduled:: 2026-11-01] ^closes\n\
         - [?] #task Drops [priority:: low] [scheduled:: 2026-11-01] ^drops\n\
         - [?] #task Freed [priority:: low] [scheduled:: 2026-11-01] ^freed\n\
         - [?] #task Linked [priority:: low] [scheduled:: 2026-11-01] ^linked\n\
         - [?] #task Arrives [priority:: medium] [scheduled:: 2026-10-06] ^arrives\n\
         - [?] #task Kept [priority:: low] [scheduled:: 2026-10-06] ^kept\n\
         - [?] #task Stays [priority:: low] [scheduled:: 2026-11-01] ^stays\n",
    );
    write_file(
        &vault.root.join("job.md"),
        "- [ ] #task Prep [id:: job__prep] ^prep\n",
    );
    vault.settle_pair(MORNING);
    assert_eq!(vault.read("sase.md").matches("#task").count(), 1);

    vault.capture("!job:prep");
    vault.capture("!sase:closes");
    vault.capture("@sase+linked!");
    vault.replace("sase_ideas.md", "- [?] #task Drops", "- [-] #task Drops");
    vault.replace(
        "sase_ideas.md",
        "- [?] #task Freed [priority:: low] [scheduled:: 2026-11-01]",
        "- [ ] #task Freed",
    );
    let report = vault.settle_pair(MORNING);
    assert_eq!(report["counts"]["home"], 5, "{report:#}");
    vault.assert_places(&[
        ("waits", "sase", "- [ ] "),
        ("closes", "sase", "- [x] "),
        ("linked", "sase", "- [*] "),
        ("drops", "sase", "- [-] "),
        ("freed", "sase", "- [ ] "),
        ("arrives", "sase_ideas", "- [?] "),
        ("kept", "sase_ideas", "- [?] "),
        ("stays", "sase_ideas", "- [?] "),
    ]);

    // Their date arrives. Both wait under `Due today`.
    let due = "2026-10-06 00:01:00";
    vault.at(due, &["task", "reconcile", "-f", "json"]);
    let report = vault.settle_pair(due);
    assert_eq!(report["counts"]["moves"], 0, "{report:#}");
    vault.assert_places(&[
        ("arrives", "sase_ideas", "- [ ] "),
        ("kept", "sase_ideas", "- [ ] "),
    ]);
    let list = vault.at(due, &["ideas", "list", "-f", "json"]);
    assert_eq!(list["pairs"][0]["due_today"], 2, "{list:#}");
    let idea = vault.read("sase_ideas.md");
    assert_text_order(
        &idea,
        &["### Due today", "^arrives", "### P3", "^stays"],
    );

    // A keep is an answer. The other one waits until the day is over.
    vault.replace(
        "sase_ideas.md",
        "#task Kept [priority:: low]",
        "#task Kept [priority:: low] [fresh:: 2026-10-06]",
    );
    vault.settle_pair("2026-10-06 23:59:00");
    vault.assert_places(&[
        ("kept", "sase", "- [ ] "),
        ("arrives", "sase_ideas", "- [ ] "),
    ]);
    vault.settle_pair("2026-10-07 00:00:00");
    vault.assert_places(&[
        ("arrives", "sase", "- [ ] "),
        ("stays", "sase_ideas", "- [?] "),
    ]);
    assert!(!vault.read("sase_ideas.md").contains("Due today"));
}

#[test]
fn parked_tasks_follow_their_project_home_and_back() {
    let vault = Vault::new("drill-project", "", "");
    let prj = "- [?] #task #prj Sase #hide [dependsOn:: job__prep] ^prj\n\
               \t- ⛓️ **DEPENDS ON:** [[job#^prep]]\n";
    vault.replace("sase.md", "- [ ] #task #prj Sase #hide ^prj\n", prj);
    write_file(
        &vault.root.join("sase_ideas.md"),
        &ideas(
            "## Tasks\n\n- [?] #task Held #prj_is_blocked [priority:: high] ^held\n\
             - [?] #task Dated #prj_is_blocked [priority:: low] [scheduled:: 2026-11-01] ^dated\n",
        ),
    );
    write_file(
        &vault.root.join("job.md"),
        "- [ ] #task Prep [id:: job__prep] ^prep\n",
    );
    vault.settle_pair(MORNING);
    vault.assert_places(&[
        ("held", "sase_ideas", "- [?] "),
        ("dated", "sase_ideas", "- [?] "),
    ]);

    vault.capture("!job:prep");
    vault.settle_pair(MORNING);
    vault.assert_places(&[
        ("held", "sase", "- [ ] "),
        ("dated", "sase_ideas", "- [?] "),
    ]);

    vault.at(MORNING, &["projects", "cancel", "sase", "-o", "-f", "json"]);
    vault.settle_pair(MORNING);
    vault.assert_places(&[
        ("held", "sase", "- [-] "),
        ("dated", "sase", "- [-] "),
    ]);

    vault.at(MORNING, &["projects", "reopen", "sase", "-o", "-f", "json"]);
    vault.settle_pair(MORNING);
    vault.assert_places(&[
        ("held", "sase", "- [ ] "),
        ("dated", "sase_ideas", "- [?] "),
    ]);
    assert_success(&vault.run(&["ideas", "check"]));
}
