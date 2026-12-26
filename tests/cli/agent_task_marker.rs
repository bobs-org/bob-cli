//! The file `bob vault-sync` touches when it brings in a change to a task of
//! an agent, so that a program can watch that file and not the vault.

use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    time::SystemTime,
};

use serde_json::Value;

use crate::support::*;
use crate::vault_merge::{refused_note, Clones};
use crate::vault_sync::{
    git_maybe_in, quarantined_conflict_files, read_vault_sync_status,
    seed_vault_sync_conflict,
};

const GARDEN: &str = "# Garden

## Ready

- [ ] #task Order seed trays #agent ^order-seed-trays
\t- Two sizes
\t\t- One of them deep
- [/] #task Rake the path [[agents/2026/garden-3|🤖 garden-3]] ^rake-path
- [ ] #task Water the beds ^water-beds
\t- Twice a week

## Later
";
const MACHINES: &str = "agents:
  writer: athena
  machines:
    - {name: athena, label: home, color: blue}
    - {name: apollo, label: rendezvous, color: orange}
";

/// One listed machine, and a peer that edits the same vault.
struct Garden {
    clones: Clones,
}

impl Garden {
    fn new(name: &str) -> Self {
        let clones = Clones::new(&format!("marker-{name}"));
        clones.share(&[("garden.md", GARDEN)]);
        Self { clones }
    }

    fn marker(&self) -> PathBuf {
        self.clones
            .temp
            .path()
            .join("state/bob-cli/agent-tasks-changed")
    }

    fn command_as(&self, host: &str, config: &str) -> Command {
        let path = self.clones.temp.path().join("agents.yml");
        write_file(&path, config);
        let mut command =
            vault_sync_command(&self.clones.vault, &self.clones.temp);
        command
            .env("HOSTNAME", host)
            .env("BOB_CONFIG_FILE", path)
            .env("XDG_STATE_HOME", self.clones.temp.path().join("state"));
        command
    }

    fn sync_as(&self, host: &str, config: &str) -> Output {
        let output = self.command_as(host, config).output().expect("sync");
        assert_success(&output);
        output
    }

    /// Sync the listed machine, and say whether that touched the marker.
    fn sync_touches(&self) -> bool {
        self.forget();
        self.sync_as("apollo", MACHINES);
        self.is_touched()
    }

    /// Give a marker that is there a time no touch would give it.
    fn forget(&self) {
        if let Ok(file) = fs::File::options().write(true).open(self.marker()) {
            file.set_modified(SystemTime::UNIX_EPOCH).expect("set time");
        }
    }

    fn is_touched(&self) -> bool {
        let Ok(meta) = fs::metadata(self.marker()) else {
            return false;
        };
        assert_eq!(meta.len(), 0, "the marker says nothing but its time");
        meta.modified().expect("modified") > SystemTime::UNIX_EPOCH
    }

    /// The peer changes `garden.md` and pushes it.
    fn peer_edits(&self, from: &str, to: &str) {
        let path = self.clones.peer.join("garden.md");
        let text = fs::read_to_string(&path).expect("read peer note");
        assert_eq!(text.matches(from).count(), 1, "{from:?} in {text}");
        write_file(&path, &text.replace(from, to));
        self.clones.push_from_peer("peer edit");
    }

    fn status(&self, host: &str, config: &str, args: &[&str]) -> String {
        let output = self
            .command_as(host, config)
            .arg("status")
            .args(args)
            .output()
            .expect("status");
        assert_success(&output);
        stdout(&output)
    }

    fn marker_status(&self, host: &str, config: &str) -> Value {
        let text = self.status(host, config, &["--json"]);
        let status: Value = serde_json::from_str(&text).expect("status JSON");
        status["agent_task_marker"].clone()
    }
}

#[test]
fn a_change_anywhere_in_an_agent_task_touches_the_marker() {
    let garden = Garden::new("arrives");
    assert!(!garden.sync_touches(), "nothing arrived");
    assert!(!garden.marker().exists());

    for (from, to) in [
        ("One of them deep", "Both deep"),
        ("rake-path\n", "rake-path\n\t- Mind the moss\n"),
        ("Water the beds", "Water the beds #agent"),
        ("\t- Twice a week\n", ""),
        // The task leaves the agent.
        ("Order seed trays #agent", "Order seed trays"),
    ] {
        garden.peer_edits(from, to);
        assert!(garden.sync_touches(), "{from:?} -> {to:?}");
        assert!(!garden.sync_touches(), "nothing arrived after {from:?}");
    }
}

#[test]
fn other_changes_do_not_touch_the_marker() {
    let garden = Garden::new("others");
    for (from, to) in [
        // The lane, the text and the requirements of a task without an agent.
        ("- [ ] #task Water the beds", "- [/] #task Water the beds"),
        ("Twice a week", "Every day"),
        // Around the tasks of agents, and where they stand.
        ("# Garden\n", "# Garden\n\nThe one behind the shed.\n"),
        ("## Later\n", "## Later\n\n- [ ] #task Mend the fence\n"),
    ] {
        garden.peer_edits(from, to);
        assert!(!garden.sync_touches(), "{from:?} -> {to:?}");
    }

    // The archive and the copies that sync keeps hold no live task.
    for path in ["done/garden.md", "_conflicts/garden.md"] {
        write_file(&garden.clones.peer.join(path), GARDEN);
    }
    garden.clones.push_from_peer("copies");
    assert!(!garden.sync_touches());

    // This machine's own edit is no news to it, even next to an arrival.
    let note = garden.clones.vault.join("garden.md");
    let text = garden.clones.read("garden.md");
    write_file(&note, &text.replace("Two sizes", "Three sizes"));
    write_file(&garden.clones.peer.join("shed.md"), "# Shed\n");
    garden.clones.push_from_peer("shed");
    assert!(!garden.sync_touches());
    garden.clones.assert_published();
    assert!(!garden.marker().exists());
}

#[test]
fn only_a_machine_listed_for_agents_touches_the_marker() {
    let garden = Garden::new("listed");
    garden.peer_edits("Two sizes", "Three sizes");
    garden.sync_as("mac", MACHINES);
    garden.peer_edits("Three sizes", "Four sizes");
    garden.sync_as("apollo", "agents:\n  writer: apollo\n");
    garden.peer_edits("Four sizes", "Five sizes");
    garden.sync_as("apollo", "");
    assert!(!garden.marker().exists());
}

#[test]
fn a_machine_whose_hosts_have_this_hostname_touches_the_marker() {
    let garden = Garden::new("hosts");
    let machines = MACHINES.replace(
        "{name: apollo,",
        "{name: apollo, hosts: [rendezvous.local],",
    );
    garden.peer_edits("Two sizes", "Three sizes");
    garden.sync_as("rendezvous", &machines);
    assert!(!garden.marker().exists());
    for (host, enabled) in [
        ("Rendezvous.local", true),
        ("apollo", true),
        ("rendezvous", false),
    ] {
        let marker = garden.marker_status(host, &machines);
        assert_eq!(marker["enabled"], enabled, "{host}");
    }
    garden.peer_edits("Three sizes", "Four sizes");
    garden.sync_as("Rendezvous.local", &machines);
    assert!(garden.is_touched());
}

#[test]
fn a_first_sync_that_publishes_the_vault_touches_nothing() {
    let garden = Garden::new("first");
    let vault = &garden.clones.vault;
    let remote = garden.clones.temp.path().join("remote.git");
    git([
        "--git-dir",
        path_str(&remote),
        "update-ref",
        "-d",
        "refs/heads/master",
    ]);
    git_in(vault, ["update-ref", "-d", "refs/remotes/origin/master"]);
    write_file(&vault.join("shed.md"), "- [ ] #task Paint #agent ^paint\n");
    assert!(!garden.sync_touches());
    garden.clones.assert_published();
    assert!(!garden.marker().exists());
}

#[test]
fn a_merge_touches_the_marker_for_what_it_brings_in() {
    let garden = Garden::new("merge");
    let note = garden.clones.vault.join("garden.md");
    let mine = GARDEN.replace("Twice a week", "Every day");
    write_file(&note, &mine);
    garden.peer_edits("One of them deep", "Both deep");
    assert!(garden.sync_touches());
    assert_eq!(
        garden.clones.read("garden.md"),
        mine.replace("One of them deep", "Both deep")
    );
}

/// The blocks cannot be told apart, so the note as the peer has it replaces
/// this one, and that brings in a task an agent works on.
#[test]
fn a_note_that_cannot_be_merged_by_block_touches_the_marker() {
    let garden = Garden::new("refused");
    let (base, local, remote) = refused_note();
    seed_vault_sync_conflict(
        &garden.clones.vault,
        &garden.clones.peer,
        &[("shed.md", &base, &local, &remote)],
    );
    assert!(garden.sync_touches());
    assert_eq!(garden.clones.read("shed.md"), remote);
    assert_eq!(quarantined_conflict_files(&garden.clones.vault).len(), 1);
}

#[test]
fn a_refused_merge_brings_nothing_in_and_touches_nothing() {
    let garden = Garden::new("failed");
    let journal = "_conflicts/journal/apollo.jsonl";
    write_file(
        &garden.clones.vault.join(journal),
        "{\"event\":\"e-1\",\"n\":1}\n",
    );
    write_file(
        &garden.clones.peer.join(journal),
        "{\"event\":\"e-1\",\"n\":2}\n",
    );
    garden.peer_edits("Two sizes", "Three sizes");
    let output = garden.command_as("apollo", MACHINES).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert_eq!(garden.clones.read("garden.md"), GARDEN);
    assert!(!garden.marker().exists());
}

#[test]
fn an_interrupted_fast_forward_touches_the_marker_when_it_is_completed() {
    let garden = Garden::new("interrupted");
    let vault = &garden.clones.vault;
    garden.peer_edits("Two sizes", "Three sizes");
    git_in(vault, ["fetch", "-q", "origin", "master"]);
    let lock = vault.join(".git/HEAD.lock");
    write_file(&lock, "held by test\n");
    let interrupted =
        git_maybe_in(vault, ["merge", "--ff-only", "origin/master"]);
    assert!(!interrupted.status.success());
    fs::remove_file(&lock).expect("remove HEAD.lock");

    assert!(garden.sync_touches());
    let status = read_vault_sync_status(&garden.clones.temp);
    assert_eq!(status["interrupted_fast_forward_recovered"], true);
}

/// The peer pushes between this machine's fetch and its push, so the change
/// arrives with the retry.
#[test]
fn a_change_that_arrives_with_a_push_retry_touches_the_marker() {
    let garden = Garden::new("race");
    write_file(&garden.clones.vault.join("shed.md"), "# Shed\n");
    write_executable(
        &garden.clones.vault.join(".git/hooks/pre-push"),
        r#"#!/bin/sh
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
if [ ! -f "$RACE_ONCE" ]; then
  : > "$RACE_ONCE"
  printf -- '- [ ] #task Mend the fence #agent ^mend\n' > "$RACE_PEER/fence.md"
  git -C "$RACE_PEER" add fence.md
  git -C "$RACE_PEER" commit -q -m "race remote"
  git -C "$RACE_PEER" push -q origin master
  printf 'non-fast-forward race\n' >&2
  exit 1
fi
exit 0
"#,
    );
    let output = garden
        .command_as("apollo", MACHINES)
        .env("RACE_ONCE", garden.clones.temp.path().join("race-once"))
        .env("RACE_PEER", &garden.clones.peer)
        .output()
        .expect("sync");
    assert_success(&output);
    let status = read_vault_sync_status(&garden.clones.temp);
    assert_eq!(status["push_retries"], 1);
    assert!(garden.is_touched());
}

#[test]
fn a_marker_that_cannot_be_touched_never_fails_the_sync() {
    let garden = Garden::new("blocked");
    garden.peer_edits("Two sizes", "Three sizes");
    fs::create_dir_all(garden.marker()).expect("block the marker");
    let output = garden.sync_as("apollo", MACHINES);
    assert!(
        stderr(&output).contains("agent task marker: could not touch "),
        "{}",
        format_output(&output)
    );
    garden.clones.assert_published();

    fs::remove_dir(garden.marker()).expect("unblock the marker");
    garden.peer_edits("Three sizes", "Four sizes");
    let invalid = "agents:\n  machines: apollo\n";
    let output = garden.sync_as("apollo", invalid);
    assert!(
        stderr(&output).contains("agent task marker: "),
        "{}",
        format_output(&output)
    );
    garden.clones.assert_published();
    assert!(!garden.marker().exists());

    let marker = garden.marker_status("apollo", invalid);
    assert_eq!(marker["enabled"], Value::Null);
    let text = garden.status("apollo", invalid, &[]);
    assert!(text.contains("\n  not touched: "), "{text}");
}

#[test]
fn status_shows_the_marker_and_its_time() {
    let garden = Garden::new("status");
    let path = garden.marker().display().to_string();
    garden.sync_as("apollo", MACHINES);
    assert_eq!(
        garden.marker_status("apollo", MACHINES),
        serde_json::json!({
            "path": path, "touched_at": null, "enabled": true,
        })
    );
    let text = garden.status("apollo", MACHINES, &[]);
    assert!(
        text.contains(&format!("agent_task_marker: {path}\n  touched_at: -\n")),
        "{text}"
    );
    assert!(!text.contains("not touched"), "{text}");

    garden.peer_edits("Two sizes", "Three sizes");
    garden.sync_as("apollo", MACHINES);
    let marker = garden.marker_status("apollo", MACHINES);
    let at = marker["touched_at"].as_str().expect("a time");
    assert!(chrono::DateTime::parse_from_rfc3339(at).is_ok(), "{at}");
    let text = garden.status("apollo", MACHINES, &[]);
    assert!(text.contains(&format!("  touched_at: {at}\n")), "{text}");

    assert_eq!(garden.marker_status("mac", MACHINES)["enabled"], false);
    let text = garden.status("mac", MACHINES, &[]);
    assert!(
        text.contains(
            "  not touched: agents.machines does not list this machine\n"
        ),
        "{text}"
    );
}
