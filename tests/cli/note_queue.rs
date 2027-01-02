//! Changes that servers queue and the Mac makes, through real syncs of three
//! clones of a vault that ignores the queue's files.

use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

use serde_json::{json, Value};

use crate::conflicts::{check_json, items, keys, only};
use crate::support::*;

const GARDEN: &str = "# Garden\n\n## Ready\n\n- [ ] #task Order seed trays ^order-seed-trays\n\t- Two sizes\n- [ ] #task Water the beds ^water-beds\n";
const TRAYS: &str =
    "- [ ] #task Order seed trays ^order-seed-trays\n\t- Two sizes";
const BEDS: &str = "- [ ] #task Water the beds ^water-beds";
const SERVERS: &str = "[athena, apollo]";
const LONG_AGO: &str = "2026-01-05T09:00:00-05:00";

/// One machine: its own clone, home, lock and status record.
pub(crate) struct Host {
    pub(crate) name: &'static str,
    pub(crate) root: PathBuf,
    pub(crate) vault: PathBuf,
}

pub(crate) struct Fleet {
    temp: TempDir,
    pub(crate) mac: Host,
    pub(crate) athena: Host,
    pub(crate) apollo: Host,
}

impl Fleet {
    pub(crate) fn new(name: &str) -> Self {
        let temp = TempDir::new(&format!("bob-cli-note-queue-{name}"));
        let (vault, remote, _) = init_vault_sync_pair(&temp);
        // As in the real vault, only what this names is synced.
        write_file(
            &vault.join(".gitignore"),
            "*\n!*/\n!.gitignore\n!*.md\n!_conflicts/**\n",
        );
        write_file(&vault.join("garden.md"), GARDEN);
        write_file(
            &vault.join("shed.md"),
            "# Shed\n\n- [ ] #task Oil the hinges ^oil-hinges\n",
        );
        git_in(&vault, ["add", "-A", "."]);
        git_in(&vault, ["commit", "-q", "-m", "shared notes"]);
        git_in(&vault, ["push", "-q", "origin", "master"]);
        let host = |name: &'static str| {
            let root = temp.path().join(name);
            let vault = root.join("vault");
            fs::create_dir_all(root.join("home")).unwrap();
            git(["clone", "-q", path_str(&remote), path_str(&vault)]);
            configure_test_git_identity(&vault);
            write_file(
                &root.join("config.yml"),
                &format!("notes:\n  servers: {SERVERS}\n"),
            );
            Host { name, root, vault }
        };
        let (mac, athena, apollo) =
            (host("mac"), host("athena"), host("apollo"));
        Self {
            temp,
            mac,
            athena,
            apollo,
        }
    }

    /// Have the Mac say what it can make as an older Bob on it would, until
    /// its next sync.
    pub(crate) fn mac_can_only_make(&self, operations: Value) {
        let mac = &self.mac;
        let mut old = mac.stream("mac").pop().expect("an enrollment");
        assert_eq!(old["kind"], "enrolled");
        assert_ne!(old["operations"], operations);
        old["after"] = json!([old["event"]]);
        old["event"] = json!("e-older");
        old["operations"] = operations;
        mac.append(&old);
        git_in(&mac.vault, ["commit", "-q", "-am", "an older bob"]);
        git_in(&mac.vault, ["push", "-q", "origin", "master"]);
    }

    /// The Mac is enrolled, and every clone knows.
    pub(crate) fn enrolled(name: &str) -> Self {
        let fleet = Self::new(name);
        assert_success(&fleet.mac.enroll(&[]));
        fleet.mac.sync();
        fleet.athena.sync();
        fleet.apollo.sync();
        fleet
    }
}

impl Host {
    pub(crate) fn bob(&self, args: &[&str]) -> Command {
        let mut command = bob_command();
        command
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_CONFIG_FILE", self.root.join("config.yml"))
            .env("BOB_VAULT_SYNC_LOCK_FILE", self.root.join("sync.lock"))
            .env("BOB_VAULT_SYNC_STATE_FILE", self.root.join("sync.json"))
            .env("BOB_VAULT_SYNC_NOTIFY", "0")
            .env("HOME", self.root.join("home"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("HOSTNAME", self.name)
            .env("NO_COLOR", "1");
        command
    }

    pub(crate) fn run(&self, args: &[&str]) -> Output {
        self.bob(args).output().expect("run bob")
    }

    pub(crate) fn sync(&self) -> Output {
        let output = self.run(&["vault-sync"]);
        assert_success(&output);
        assert_eq!(stdout(&git_in(&self.vault, ["status", "--porcelain"])), "");
        output
    }

    pub(crate) fn enroll(&self, args: &[&str]) -> Output {
        self.run(&[&["vault-sync", "enroll"], args].concat())
    }

    pub(crate) fn status(&self) -> Value {
        let output = self.run(&["vault-sync", "status", "--json"]);
        assert_success(&output);
        let status: Value = serde_json::from_slice(&output.stdout).unwrap();
        status["note_queue"].clone()
    }

    pub(crate) fn warnings(&self) -> String {
        self.status()["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .map(|warning| warning.as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) fn conflicts(&self) -> Value {
        let output = self.run(&["conflicts", "-f", "json"]);
        assert_success(&output);
        serde_json::from_slice(&output.stdout).unwrap()
    }

    pub(crate) fn read(&self, path: &str) -> String {
        fs::read_to_string(self.vault.join(path)).unwrap()
    }

    pub(crate) fn write(&self, path: &str, text: &str) {
        write_file(&self.vault.join(path), text);
    }

    pub(crate) fn stream(&self, host: &str) -> Vec<Value> {
        let path = self.vault.join(format!(".bob/note-queue/{host}.jsonl"));
        fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("a queue line"))
            .collect()
    }

    pub(crate) fn delivered(&self) -> Vec<String> {
        self.stream("mac")
            .iter()
            .filter(|event| event["kind"] == "delivered")
            .map(|event| event["id"].as_str().unwrap().to_string())
            .collect()
    }

    /// Append to this host's stream, as its bob would.
    fn append(&self, event: &Value) {
        let path = self
            .vault
            .join(format!(".bob/note-queue/{}.jsonl", self.name));
        let mut text = fs::read_to_string(&path).unwrap_or_default();
        text.push_str(&format!("{event}\n"));
        write_file(&path, &text);
    }

    fn queued(&self, seq: u64, id: &str, before: &str, after: &str) -> Value {
        let block = before
            .lines()
            .next()
            .and_then(|line| line.rsplit_once('^'))
            .expect("a task with an ID")
            .1;
        json!({
            "v": 1, "ts": "2026-12-22T09:00:00-05:00", "host": self.name,
            "kind": "queued", "event": id, "seq": seq, "after": [],
            "target": {"path": "garden.md", "block": block},
            "operation": {
                "type": "edit_task", "v": 1, "before": before, "after": after,
            },
        })
    }

    pub(crate) fn head(&self) -> String {
        stdout(&git_in(&self.vault, ["rev-parse", "HEAD"]))
    }

    /// Put a `git` in front of the real one that runs `script` once, before
    /// the first command whose arguments match `pattern`.
    pub(crate) fn before_git(&self, pattern: &str, script: &str) -> String {
        let bin = self.root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let find = Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        write_executable(
            &bin.join("git"),
            &format!(
                "#!/bin/sh\ncase \" $* \" in\n  *'{pattern}'*)\n    if [ ! -e '{done}' ]; then\n      : > '{done}'\n      ({script}) >&2 || exit 1\n    fi\n    ;;\nesac\nexec {git} \"$@\"\n",
                done = self.root.join("ran").display(),
                git = stdout(&find).trim(),
            ),
        );
        path_with_prefix(&bin)
    }
}

/// `text` with something added to its first line, before the block ID.
fn tagged(text: &str, tag: &str) -> String {
    text.replacen(" ^", &format!(" {tag} ^"), 1)
}

fn stages(status: &Value) -> Vec<(String, String)> {
    status["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .map(|change| {
            let text = |key: &str| change[key].as_str().unwrap().to_string();
            (text("id"), text("stage"))
        })
        .collect()
}

fn stage(id: &str, stage: &str) -> (String, String) {
    (id.to_string(), stage.to_string())
}

#[test]
fn the_mac_makes_a_change_only_after_its_enrollment_went_round() {
    let fleet = Fleet::new("round-trip");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    let change = apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#today"));
    apollo.append(&change);
    apollo.sync();
    assert_eq!(apollo.read("garden.md"), GARDEN, "a server only queues");

    // Being absent from `notes.servers` gives nobody the right.
    mac.sync();
    assert_eq!(mac.read("garden.md"), GARDEN);
    let status = mac.status();
    assert_eq!(status["enrollment"], "none");
    assert_eq!(status["pending"], 1);
    assert_eq!(status["oldest_at"], change["ts"]);
    assert!(
        mac.warnings()
            .contains("run bob vault-sync enroll on the Mac"),
        "{status:#}"
    );

    let output = mac.enroll(&[]);
    assert_success(&output);
    assert!(stdout(&output).starts_with("enrolled mac [i-"));
    assert_eq!(mac.status()["enrollment"], "publishing");
    mac.sync();
    assert_eq!(mac.read("garden.md"), GARDEN, "nobody else can know yet");
    let status = mac.status();
    assert_eq!(status["enrollment"], "active");
    assert_eq!(
        status["machines"][0]["operations"],
        json!({
            "anchor_task": [1], "claim_task": [1, 2], "edit_task": [1],
            "insert_reading": [1], "place_task": [1], "refuse_task": [1],
        })
    );

    // Equal tips and a clean tree, and still there is something to do.
    let output = mac.sync();
    assert!(!stdout(&output).contains("skipped bob_sync.lock"));
    let made = GARDEN.replace("trays ^", "trays #today ^");
    assert_eq!(mac.read("garden.md"), made);
    assert_eq!(mac.delivered(), ["q-1"]);
    let commit =
        stdout(&git_in(&mac.vault, ["show", "--name-only", "--format=%s"]));
    assert_eq!(
        commit
            .lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        [
            "queue(mac): change garden for q-1",
            ".bob/note-queue/mac.jsonl",
            "garden.md",
        ],
        "the change and its outcome are one commit"
    );
    assert_eq!(mac.status()["pending"], 0);

    apollo.sync();
    assert_eq!(apollo.read("garden.md"), made);
    let status = apollo.status();
    assert_eq!(status["pending"], 0);
    assert_eq!(status["machines"][0]["host"], "mac");
    assert_eq!(status["machines"][0]["is_this_machine"], false);

    assert!(stdout(&mac.sync()).contains("skipped bob_sync.lock"));
}

#[test]
fn a_change_reaches_the_mac_however_the_tips_compare() {
    let fleet = Fleet::enrolled("tips");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);

    // Fast-forward.
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one")));
    apollo.sync();
    mac.sync();
    assert_eq!(mac.delivered(), ["q-1"]);

    // A merge, with an edit of its own to the same note.
    let now = tagged(TRAYS, "#one");
    apollo.sync();
    apollo.append(&apollo.queued(2, "q-2", &now, &tagged(&now, "#two")));
    apollo.sync();
    let text = mac.read("garden.md");
    mac.write("garden.md", &text.replace("Two sizes", "Three sizes"));
    mac.sync();
    assert_eq!(mac.delivered(), ["q-1", "q-2"]);
    assert_eq!(
        mac.read("garden.md"),
        GARDEN
            .replace("trays ^", "trays #one #two ^")
            .replace("Two sizes", "Three sizes")
    );

    // Something else already brought it here: an older bob, or Git itself.
    athena.sync();
    athena.append(&athena.queued(1, "q-3", BEDS, &tagged(BEDS, "#three")));
    athena.sync();
    git_in(&mac.vault, ["pull", "-q", "--ff-only", "origin", "master"]);
    let output = mac.sync();
    assert!(!stdout(&output).contains("skipped bob_sync.lock"));
    assert_eq!(mac.delivered(), ["q-1", "q-2", "q-3"]);
    assert_eq!(items(&mac.conflicts()).len(), 0);
}

#[test]
fn a_rejected_push_keeps_the_change_and_takes_new_ones_along() {
    let fleet = Fleet::enrolled("rejected");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one")));
    apollo.sync();
    // Athena gets in first, with an edit of its own and a queued change.
    athena.sync();
    athena.write("shed.md", "# Shed\n\n- [ ] #task Paint it ^oil-hinges\n");
    athena.append(&athena.queued(1, "q-2", BEDS, &tagged(BEDS, "#two")));
    let script = format!(
        "cd '{0}' && git add -A . && git add -f .bob/note-queue/athena.jsonl && git commit -q -m athena && git push -q origin HEAD:master",
        athena.vault.display()
    );
    let path = mac.before_git(" push origin ", &script);
    let output = mac.bob(&["vault-sync"]).env("PATH", path).output().unwrap();
    assert_success(&output);
    assert!(stderr(&output).contains("push rejected by a newer remote"));
    assert_eq!(mac.delivered(), ["q-1", "q-2"]);
    assert!(mac.read("shed.md").contains("Paint it"));
    assert_eq!(
        mac.read("garden.md"),
        GARDEN
            .replace("trays ^", "trays #one ^")
            .replace("beds ^", "beds #two ^")
    );
    assert_eq!(items(&mac.conflicts()).len(), 0);
}

#[test]
fn a_change_that_loses_a_race_is_one_conflict() {
    let fleet = Fleet::enrolled("raced");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    let reworded = |word: &str| TRAYS.replace("Order", word);
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &reworded("Buy")));
    apollo.sync();
    athena.sync();
    athena.write("garden.md", &GARDEN.replace("Order", "Fetch"));
    let script = format!(
        "cd '{0}' && git commit -q -am athena && git push -q origin HEAD:master",
        athena.vault.display()
    );
    let path = mac.before_git(" push origin ", &script);
    let output = mac.bob(&["vault-sync"]).env("PATH", path).output().unwrap();
    assert_success(&output);
    assert!(stderr(&output).contains("push rejected by a newer remote"));
    let report = mac.conflicts();
    let item = only(&report);
    assert_eq!(item["cause"], "merge", "{item:#}");
    let versions = format!("{}{}", item["current"], item["set_aside"]);
    assert!(
        versions.contains("Buy") && versions.contains("Fetch"),
        "{item:#}"
    );
    assert_eq!(mac.delivered(), ["q-1"]);
    assert_eq!(mac.status()["pending"], 0);
}

#[test]
fn a_failed_commit_leaves_the_change_queued_and_says_why() {
    let fleet = Fleet::enrolled("interrupted");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one")));
    apollo.sync();
    let hook = mac.vault.join(".git/hooks/commit-msg");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    write_executable(&hook, "#!/bin/sh\n! grep -q '^queue' \"$1\"\n");

    let output = mac.sync();
    assert!(
        stderr(&output).contains("from apollo is still queued"),
        "{}",
        format_output(&output)
    );
    assert_eq!(mac.read("garden.md"), GARDEN, "the note was put back");
    assert!(mac.delivered().is_empty());
    let trouble = mac.status()["last_error"].clone();
    assert!(
        trouble["message"]
            .as_str()
            .unwrap()
            .contains("is still queued"),
        "{trouble}"
    );
    assert_eq!(items(&mac.conflicts()).len(), 0, "it is only tried again");

    let state = mac.root.join("sync.json");
    let mut record: Value =
        serde_json::from_str(&fs::read_to_string(&state).unwrap()).unwrap();
    record["note_queue_error"]["since"] = json!(LONG_AGO);
    write_file(&state, &record.to_string());
    mac.sync();
    assert_eq!(mac.status()["last_error"]["since"], LONG_AGO);

    fs::remove_file(&hook).unwrap();
    mac.sync();
    assert_eq!(mac.delivered(), ["q-1"]);
    assert_eq!(mac.status()["last_error"], Value::Null);
}

#[test]
fn a_change_that_could_not_be_pushed_goes_out_later() {
    let fleet = Fleet::enrolled("push-failed");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one")));
    apollo.sync();
    let hook = fleet.temp.path().join("remote.git/hooks/pre-receive");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    let failed = mac.run(&["vault-sync"]);
    assert!(!failed.status.success(), "{}", format_output(&failed));
    let made = GARDEN.replace("trays ^", "trays #one ^");
    assert_eq!(mac.read("garden.md"), made);
    assert_eq!(mac.delivered(), ["q-1"]);

    fs::remove_file(&hook).unwrap();
    // Changed by hand before it ever went out. That is no loss.
    mac.write("garden.md", GARDEN);
    mac.sync();
    apollo.sync();
    assert_eq!(apollo.read("garden.md"), GARDEN);
    assert_eq!(apollo.delivered(), ["q-1"]);
    assert_eq!(apollo.status()["pending"], 0);
    assert_eq!(items(&mac.conflicts()).len(), 0);
}

#[test]
fn a_change_that_comes_twice_is_made_once() {
    let fleet = Fleet::enrolled("twice");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    let change = apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one"));
    apollo.append(&change);
    apollo.append(&change);
    apollo.sync();
    // The same wish under another name.
    athena.append(&athena.queued(1, "q-2", TRAYS, &tagged(TRAYS, "#one")));
    athena.sync();
    mac.sync();
    let made = GARDEN.replace("trays ^", "trays #one ^");
    assert_eq!(mac.read("garden.md"), made);
    let mut delivered = mac.delivered();
    delivered.sort();
    assert_eq!(delivered, ["q-1", "q-2"]);

    // Made, and then changed by hand: it is not made again.
    mac.write("garden.md", GARDEN);
    mac.sync();
    mac.sync();
    assert_eq!(mac.read("garden.md"), GARDEN);
    assert_eq!(mac.delivered().len(), 2);
}

#[test]
fn an_unsafe_change_is_held_with_the_ones_after_it() {
    let fleet = Fleet::enrolled("held");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    let first = tagged(TRAYS, "#one");
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &first));
    let mut second = apollo.queued(2, "q-2", &first, &tagged(&first, "#two"));
    second["after"] = json!(["q-1"]);
    apollo.append(&second);
    apollo.append(&apollo.queued(3, "q-3", BEDS, &tagged(BEDS, "#three")));
    apollo.sync();
    let completed = GARDEN.replace("- [ ] #task Order", "- [x] #task Order");
    mac.write("garden.md", &completed);
    let output = mac.sync();
    assert!(stderr(&output).contains("needs an answer; see bob conflicts"));
    assert_eq!(
        mac.read("garden.md"),
        completed.replace("beds ^", "beds #three ^"),
        "unrelated work goes on"
    );
    assert_eq!(mac.delivered(), ["q-3"]);
    assert_eq!(
        stages(&mac.status()),
        [stage("q-1", "held"), stage("q-2", "waiting")]
    );
    assert_eq!(mac.status()["held"], 1);

    // Every machine lists it, and holding it is not repeated.
    apollo.sync();
    for host in [mac, apollo] {
        let report = host.conflicts();
        let item = only(&report);
        assert_eq!(item["kind"], "queue");
        assert_eq!(item["line"], 5);
        assert_eq!(keys(item), ["dismiss"]);
        assert_eq!(
            item["choices"][0]["label"],
            "Drop it and the change after it"
        );
        assert_eq!(
            item["reason"],
            "The task was completed before apollo's change arrived. 1 later change waits for it."
        );
    }
    let id = only(&mac.conflicts())["id"].as_str().unwrap().to_string();
    let answer = |args: &[&str]| {
        let output = mac.run(&[&["conflicts"], args].concat());
        assert_success(&output);
        stdout(&output)
    };
    let refused =
        mac.run(&["conflicts", "resolve", "-i", id.as_str(), "-c", "retry"]);
    assert_eq!(refused.status.code(), Some(2), "it would only fail again");

    // Dropped with everything after it, and taken back again.
    answer(&["resolve", "-i", &id, "-c", "dismiss"]);
    assert_eq!(mac.status()["pending"], 0);
    mac.sync();
    assert_eq!(mac.delivered(), ["q-3"]);
    answer(&["undo"]);
    assert_eq!(mac.status()["pending"], 2);

    // Repaired, so it can be tried again.
    let text = mac.read("garden.md");
    mac.write("garden.md", &text.replace("- [x] #task", "- [ ] #task"));
    let report = mac.conflicts();
    assert_eq!(keys(only(&report)), ["retry", "dismiss"]);
    assert_eq!(only(&report)["default"], "retry");
    answer(&["resolve", "-i", &id, "-c", "retry"]);
    assert_eq!(items(&mac.conflicts()).len(), 0);
    assert_eq!(mac.conflicts()["undo"]["ids"], json!([id]));
    mac.sync();
    assert_eq!(
        mac.read("garden.md"),
        GARDEN
            .replace("trays ^", "trays #one #two ^")
            .replace("beds ^", "beds #three ^")
    );
    assert_eq!(mac.delivered(), ["q-3", "q-1", "q-2"]);
    // The answer has done its work, so it cannot be taken back.
    assert_eq!(mac.conflicts()["undo"], Value::Null);
    let undo = mac.run(&["conflicts", "undo"]);
    assert_eq!(undo.status.code(), Some(3), "{}", format_output(&undo));
}

#[test]
fn a_retry_that_fails_again_is_held_again() {
    let fleet = Fleet::enrolled("held-again");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    let wanted = |text: &str| text.replace("] #task Order", "] #task Fetch");
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &wanted(TRAYS)));
    apollo.sync();
    mac.write("garden.md", &GARDEN.replace("#task Order", "#task Buy"));
    mac.sync();
    let report = mac.conflicts();
    let item = only(&report);
    let id = item["id"].as_str().unwrap();
    assert_eq!(
        item["reason"],
        "The same words were edited before apollo's change arrived."
    );
    assert_eq!(keys(item), ["dismiss"], "{item:#}");
    mac.write("garden.md", GARDEN);
    assert_success(&mac.run(&[
        "conflicts",
        "resolve",
        "-i",
        id,
        "-c",
        "retry",
    ]));
    mac.write("garden.md", "# Garden\n");
    mac.sync();
    let report = mac.conflicts();
    assert_eq!(only(&report)["id"], id);
    assert_eq!(only(&report)["reason"], "The task is no longer in garden.");
    // Making the change by hand settles it on both sides.
    let made = wanted(GARDEN);
    mac.write("garden.md", &made);
    mac.sync();
    mac.sync();
    assert_eq!(items(&mac.conflicts()).len(), 0);
    assert_eq!(mac.delivered(), ["q-1"]);
    assert_eq!(mac.read("garden.md"), made);
}

#[test]
fn a_change_from_a_later_bob_waits_for_an_update() {
    let fleet = Fleet::enrolled("mixed");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    let mut later = apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one"));
    later["operation"] = json!({"type": "edit_task", "v": 2, "anything": 1});
    apollo.append(&later);
    let mut after = apollo.queued(2, "q-2", TRAYS, &tagged(TRAYS, "#two"));
    after["after"] = json!(["q-1"]);
    apollo.append(&after);
    apollo.append(&json!({
        "v": 1, "ts": "2026-12-22T09:00:00-05:00", "host": "apollo",
        "kind": "paused", "event": "e-later",
    }));
    apollo.append(&apollo.queued(3, "q-3", BEDS, &tagged(BEDS, "#three")));
    apollo.sync();
    mac.sync();
    assert_eq!(mac.delivered(), ["q-3"]);
    assert_eq!(items(&mac.conflicts()).len(), 0, "it is not a conflict");
    apollo.sync();
    for host in [mac, apollo] {
        assert_eq!(
            stages(&host.status()),
            [stage("q-1", "unsupported"), stage("q-2", "waiting")]
        );
        assert_eq!(
            host.warnings(),
            "Bob on mac is too old for 1 change (edit_task version 2); update it there"
        );
    }
    assert!(
        stdout(&mac.sync()).contains("skipped bob_sync.lock"),
        "there is nothing to do until then"
    );
}

#[test]
fn an_updated_bob_publishes_what_it_can_do_now() {
    let fleet = Fleet::enrolled("updated");
    let mac = &fleet.mac;
    let now = mac.stream("mac")[0]["operations"].clone();
    fleet.mac_can_only_make(json!({"edit_task": [1]}));
    mac.sync();
    let enrolled = mac.stream("mac");
    assert_eq!(enrolled.len(), 3);
    assert_eq!(enrolled[2]["after"], json!([enrolled[1]["event"]]));
    assert_eq!(enrolled[2]["installation"], enrolled[1]["installation"]);
    assert_eq!(enrolled[2]["operations"], now);
    assert_eq!(mac.status()["enrollment"], "active");

    // The host name follows the network. The machine stays the same.
    let output = mac
        .bob(&["vault-sync"])
        .env("HOSTNAME", "studio")
        .output()
        .unwrap();
    assert_success(&output);
    let status = mac.status();
    assert_eq!(status["enrollment"], "active");
    assert_eq!(status["machines"][0]["host"], "studio");
    assert_eq!(status["machines"][0]["is_this_machine"], true);
}

#[test]
fn a_sleeping_mac_catches_up_in_the_order_of_each_writer() {
    let fleet = Fleet::enrolled("asleep");
    let (mac, athena, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    // Apollo's clock was set back between two changes to one task.
    let first = tagged(TRAYS, "#one");
    let mut early = apollo.queued(1, "q-1", TRAYS, &first);
    early["ts"] = json!("2026-02-01T09:00:00-05:00");
    let mut late = apollo.queued(2, "q-2", &first, &tagged(&first, "#two"));
    late["ts"] = json!(LONG_AGO);
    late["after"] = json!(["q-1"]);
    apollo.append(&early);
    apollo.append(&late);
    apollo.sync();
    // It is a change to the same words, and it is not lost.
    athena.append(&athena.queued(1, "q-3", BEDS, &tagged(BEDS, "#three")));
    athena.sync();
    apollo.sync();
    let status = apollo.status();
    assert_eq!(status["pending"], 3);
    assert_eq!(status["oldest_at"], LONG_AGO);
    let warnings = apollo.warnings();
    assert!(
        warnings.contains("mac has not picked up a change that apollo queued")
            && warnings.contains("wake it"),
        "{warnings}"
    );
    mac.sync();
    assert_eq!(mac.delivered(), ["q-1", "q-2", "q-3"]);
    assert_eq!(
        mac.read("garden.md"),
        GARDEN
            .replace("trays ^", "trays #one #two ^")
            .replace("beds ^", "beds #three ^")
    );
}

#[test]
fn a_mac_that_stopped_making_changes_is_noticed() {
    let fleet = Fleet::enrolled("downgraded");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    let mut change = apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one"));
    change["ts"] = json!(LONG_AGO);
    apollo.append(&change);
    apollo.sync();
    // An older bob syncs notes and knows nothing of the queue.
    git_in(&mac.vault, ["pull", "-q", "--ff-only", "origin", "master"]);
    mac.write("shed.md", "# Shed\n");
    git_in(
        &mac.vault,
        ["commit", "-qam", "vault(mac): 1 file - shed.md"],
    );
    git_in(&mac.vault, ["push", "-q", "origin", "master"]);
    apollo.sync();
    let warnings = apollo.warnings();
    assert!(
        warnings.contains("mac has synced since apollo queued a change to garden, but did not make it")
            && warnings.contains("update Bob there"),
        "{warnings}"
    );
    assert_eq!(apollo.read("garden.md"), GARDEN, "no server steps in");
}

#[test]
fn two_enrolled_machines_stop_each_other_until_one_takes_over() {
    let fleet = Fleet::new("rivals");
    let (mac, studio, apollo) = (&fleet.mac, &fleet.athena, &fleet.apollo);
    for host in [mac, studio] {
        write_file(
            &host.root.join("config.yml"),
            "notes:\n  servers: [apollo]\n",
        );
        assert_success(&host.enroll(&[]));
    }
    mac.sync();
    studio.sync();
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one")));
    apollo.sync();
    for host in [mac, studio, mac, studio] {
        host.sync();
        assert_eq!(host.read("garden.md"), GARDEN);
    }
    let status = apollo.status();
    assert_eq!(status["enrollment"], "competing");
    assert_eq!(status["machines"].as_array().unwrap().len(), 2);
    assert!(
        mac.warnings()
            .contains("enroll --replace on the one that should"),
        "{status:#}"
    );
    let refused = mac.enroll(&[]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(stderr(&refused).contains("enrolled at the same time"));

    assert_success(&mac.enroll(&["--replace"]));
    mac.sync();
    mac.sync();
    assert_eq!(mac.delivered(), ["q-1"]);
    studio.sync();
    assert_eq!(studio.status()["machines"][0]["host"], "mac");
    let refused = studio.enroll(&[]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused)
            .contains("pass --replace to have this machine take over"),
        "{}",
        format_output(&refused)
    );
}

#[test]
fn a_server_or_an_unreadable_config_cannot_enroll() {
    let fleet = Fleet::new("servers");
    let apollo = &fleet.apollo;
    let before = apollo.head();
    let refused = apollo.enroll(&[]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(stderr(&refused).contains("apollo is listed in notes.servers"));

    write_file(
        &apollo.root.join("config.yml"),
        "notes:\n  servers: {no: list}\n",
    );
    assert_eq!(apollo.enroll(&["-r"]).status.code(), Some(1));
    assert_eq!(apollo.head(), before);
    assert!(!apollo.root.join("state").exists(), "it has no ID");

    // Without a config no host is a server.
    fs::remove_file(apollo.root.join("config.yml")).unwrap();
    assert_success(&apollo.enroll(&[]));
    let again = apollo.enroll(&[]);
    assert_success(&again);
    assert_eq!(stdout(&again), "apollo is enrolled already\n");
}

#[test]
fn a_dry_run_only_counts_what_it_would_make() {
    let fleet = Fleet::enrolled("dry-run");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one")));
    apollo.sync();
    git_in(&mac.vault, ["pull", "-q", "--ff-only", "origin", "master"]);
    let before = (mac.head(), tree_files(&mac.vault));
    let output = mac.run(&["vault-sync", "run", "--dry-run"]);
    assert_success(&output);
    assert!(stdout(&output).contains("would make 1 queued change(s)"));
    assert_eq!((mac.head(), tree_files(&mac.vault)), before);
}

#[test]
fn a_change_that_makes_no_sense_touches_nothing() {
    let fleet = Fleet::enrolled("nonsense");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    write_file(&mac.root.join("outside.md"), GARDEN);
    let paths = [
        "../outside.md",
        ".obsidian/garden.md",
        "_conflicts/garden.md",
        "garden.canvas",
    ];
    for (seq, path) in (1..).zip(paths) {
        let mut change = apollo.queued(
            seq,
            &format!("q-{seq}"),
            TRAYS,
            &tagged(TRAYS, "#one"),
        );
        change["target"]["path"] = json!(path);
        apollo.append(&change);
    }
    let mut change = apollo.queued(5, "q-5", TRAYS, "two\nlines");
    apollo.append(&change);
    change = apollo.queued(6, "q-6", TRAYS, &tagged(TRAYS, "#one"));
    change["operation"]["force"] = json!(true);
    apollo.append(&change);
    apollo.sync();
    mac.sync();
    let report = mac.conflicts();
    assert_eq!(items(&report).len(), 6);
    for item in items(&report) {
        assert_eq!(item["title"], "A change from apollo");
        assert_eq!(item["path"], ".bob/note-queue/apollo.jsonl");
        assert_eq!(keys(item), ["dismiss"]);
        assert!(
            item["reason"]
                .as_str()
                .unwrap()
                .starts_with("Bob cannot use this change from apollo: "),
            "{item:#}"
        );
    }
    assert_eq!(mac.read("garden.md"), GARDEN);
    assert_eq!(
        fs::read_to_string(mac.root.join("outside.md")).unwrap(),
        GARDEN
    );
}

#[test]
fn a_change_follows_its_task_to_another_note() {
    let fleet = Fleet::enrolled("moved");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one")));
    apollo.sync();
    mac.write("garden.md", &format!("# Garden\n\n## Ready\n\n{BEDS}\n"));
    mac.write("spring.md", &format!("# Spring\n\n{TRAYS}\n"));
    mac.sync();
    assert_eq!(
        mac.read("spring.md"),
        format!("# Spring\n\n{}\n", tagged(TRAYS, "#one"))
    );
    assert_eq!(mac.stream("mac")[1]["path"], "spring.md");
}

/// `tests/fixtures/conflicts/queue.json`, for the clients that show it.
#[test]
fn shared_fixtures_are_what_the_command_lists() {
    let fleet = Fleet::enrolled("fixture");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    let garden = |task: &str| {
        format!("# Garden\n\n## Next & In Progress\n\n{task}\n\n## Later\n")
    };
    let open = "- [ ] #task Order seed trays ^order-seed-trays";
    mac.write("garden.md", &garden(open));
    mac.sync();
    apollo.sync();
    let begun = "- [/] #task Order seed trays [[agents/2026/garden-3|🤖 garden-3]] ^order-seed-trays";
    apollo.append(&apollo.queued(1, "q-1", open, begun));
    apollo.sync();
    let done = "- [x] #task Order seed trays [completion:: 2026-12-22] ^order-seed-trays";
    mac.write("garden.md", &garden(done));
    mac.sync();
    let report = mac.conflicts();
    assert_eq!(
        only(&report)["reason"],
        "The task was completed before apollo's change arrived."
    );
    // Opened again, so there is something to choose.
    mac.write("garden.md", &garden(open));
    mac.sync();
    let mut report = mac.conflicts();
    let time = json!("2026-12-22T09:32:09-05:00");
    report["revision"] = json!("5b0e7d2c9a1f4e63");
    for key in ["last_attempt_at", "last_success_at"] {
        report["sync"][key] = json!("2026-12-22T09:33:10-05:00");
    }
    report["items"][0]["id"] = json!("c-000000000001");
    report["items"][0]["at"] = time;
    check_json("queue", report);
}

#[test]
fn the_status_panel_names_the_machine_and_what_is_queued() {
    let fleet = Fleet::enrolled("panel");
    let (mac, apollo) = (&fleet.mac, &fleet.apollo);
    let panel = |host: &Host| {
        let output = host.run(&["vault-sync", "status"]);
        assert_success(&output);
        stdout(&output)
    };
    apollo.append(&apollo.queued(1, "q-1", TRAYS, &tagged(TRAYS, "#one")));
    apollo.sync();
    let text = panel(apollo);
    for expected in [
        "note_queue: active\n  enrolled: mac [i-",
        "can make anchor_task v1, claim_task v1,2, edit_task v1, insert_reading v1, place_task v1, refuse_task v1\n  pending: 1, oldest from 2026-12-22T09:00:00-05:00\n",
        "    - edit_task from apollo to garden: queued [q-1]\n",
    ] {
        assert!(text.contains(expected), "{expected:?} in\n{text}");
    }
    assert!(panel(mac).contains("enrolled: mac (this machine) [i-"));
    let plain = Fleet::new("panel-none");
    plain.mac.sync();
    assert!(panel(&plain.mac).contains("note_queue: no machine enrolled\nlast"));
}
