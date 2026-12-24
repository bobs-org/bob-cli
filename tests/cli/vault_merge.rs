//! Two-clone tests of what `bob vault-sync` does when histories diverged:
//! block merges, the audit of the whole merge, and the conflict journal.

use std::{fs, path::PathBuf};

use serde_json::Value;

use crate::conflicts::{keys, notified_sync, only, report, run_in};
use crate::support::*;
use crate::vault_sync::{
    conflict_log, files_with_conflict_markers, git_maybe_in,
    make_pending_task_losses_old, quarantined_conflict_files,
    read_vault_sync_status, seed_vault_sync_conflict, status_strings,
};

pub(crate) const BEDS: &str = "- [ ] #task Water the beds [created::2026-12-01] ^water-beds\n\t- Twice a week\n\t- Early\n\t- With the can\n";

pub(crate) struct Clones {
    pub(crate) temp: TempDir,
    pub(crate) vault: PathBuf,
    remote: PathBuf,
    pub(crate) peer: PathBuf,
}

impl Clones {
    pub(crate) fn new(name: &str) -> Self {
        let temp = TempDir::new(&format!("bob-cli-vault-merge-{name}"));
        let (vault, remote, peer) = init_vault_sync_pair(&temp);
        Self {
            temp,
            vault,
            remote,
            peer,
        }
    }

    /// Sync the vault as one host. `servers` is the value of `notes.servers`.
    pub(crate) fn command(
        &self,
        host: &str,
        servers: &str,
    ) -> std::process::Command {
        let config = self.temp.path().join("config.yml");
        write_file(&config, &format!("notes:\n  servers: {servers}\n"));
        let mut command = vault_sync_command(&self.vault, &self.temp);
        command.env("HOSTNAME", host).env("BOB_CONFIG_FILE", config);
        command
    }

    pub(crate) fn sync(&self) -> std::process::Output {
        let output = self.command("mac", "").output().expect("run vault-sync");
        assert_success(&output);
        self.assert_no_conflict_markers();
        self.assert_published();
        output
    }

    /// Only a copy of text typed between conflict markers has some.
    fn assert_no_conflict_markers(&self) {
        let mut marked = files_with_conflict_markers(&self.vault);
        if marked.is_empty() {
            return;
        }
        for event in self.rescued() {
            let copy = event["copy"].as_str().expect("a copy");
            marked.retain(|path| *path != self.vault.join(copy));
        }
        assert!(marked.is_empty(), "conflict marker found in {marked:?}");
    }

    pub(crate) fn assert_published(&self) {
        let head = stdout(&git_in(&self.vault, ["rev-parse", "HEAD"]));
        let published = stdout(&git([
            "--git-dir",
            path_str(&self.remote),
            "rev-parse",
            "master",
        ]));
        assert_eq!(head, published, "the result should reach the remote");
        assert_eq!(stdout(&git_in(&self.vault, ["status", "--porcelain"])), "");
    }

    pub(crate) fn read(&self, path: &str) -> String {
        fs::read_to_string(self.vault.join(path))
            .unwrap_or_else(|error| panic!("read {path}: {error}"))
    }

    pub(crate) fn journal(&self, host: &str) -> Vec<Value> {
        let path = format!("_conflicts/journal/{host}.jsonl");
        match fs::read_to_string(self.vault.join(path)) {
            Ok(text) => text
                .lines()
                .map(|line| serde_json::from_str(line).expect("journal line"))
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    pub(crate) fn push_from_peer(&self, message: &str) {
        git_in(&self.peer, ["add", "-A", "."]);
        git_in(&self.peer, ["commit", "-q", "-m", message]);
        git_in(&self.peer, ["push", "-q", "origin", "master"]);
    }

    /// Commit shared notes and give both clones the same history.
    pub(crate) fn share(&self, files: &[(&str, &str)]) {
        for (path, text) in files {
            write_file(&self.vault.join(path), text);
        }
        git_in(&self.vault, ["add", "-A", "."]);
        git_in(&self.vault, ["commit", "-q", "-m", "shared notes"]);
        git_in(&self.vault, ["push", "-q", "origin", "master"]);
        git_in(&self.peer, ["pull", "-q", "--ff-only", "origin", "master"]);
    }

    /// Put a `git` in front of the real one, which `script` calls as `$git`.
    /// `$once` is the path of a file that does not exist yet.
    fn stub_git(&self, script: &str) -> std::ffi::OsString {
        let bin = self.temp.path().join("bin");
        fs::create_dir_all(&bin).expect("create stub directory");
        let git = stdout(
            &std::process::Command::new("sh")
                .args(["-c", "command -v git"])
                .output()
                .expect("find git"),
        );
        let once = self.temp.path().join("once");
        let _ = fs::remove_file(&once);
        write_executable(
            &bin.join("git"),
            &format!(
                "#!/bin/sh\ngit='{}'\nonce='{}'\n{script}",
                git.trim(),
                once.display()
            ),
        );
        path_with_prefix(&bin).into()
    }

    /// Run `after_merge` once, as soon as Git has merged: the moment an editor
    /// can save a note.
    fn save_during_merge(&self, after_merge: &str) -> std::ffi::OsString {
        self.stub_git(&format!(
            "\"$git\" \"$@\"\ncode=$?\ncase \" $* \" in\n  *' --no-commit '*)\n    if [ ! -e \"$once\" ]; then\n      : > \"$once\"\n      cd '{}' || exit 1\n      {after_merge}\n    fi\n    ;;\nesac\nexit $code\n",
            self.vault.display(),
        ))
    }

    /// Kill Bob at its first Git command with these words, before it runs or
    /// right after.
    fn crash(&self, moment: Moment, words: &str) {
        let run = match moment {
            Moment::Before => "",
            Moment::After => "\"$git\" \"$@\"\n",
        };
        let path = self.stub_git(&format!(
            "case \" $* \" in\n  *' {words} '*)\n    : > \"$once\"\n    {run}\n    kill -9 $PPID\n    exit 1\n    ;;\nesac\nexec \"$git\" \"$@\"\n"
        ));
        // The next cycle has another time, and must not record it once more.
        let killed = self
            .command("mac", "")
            .env("PATH", path)
            .env("BOB_NOW", "2026-12-22T09:32:09")
            .output()
            .expect("run vault-sync");
        assert_eq!(killed.status.code(), None, "{words}: {killed:?}");
        assert!(self.temp.path().join("once").exists(), "{words}");
    }

    /// Make Git ignore `_conflicts/` here.
    fn ignore_conflicts(&self) {
        write_file(&self.vault.join(".git/info/exclude"), "_conflicts/\n");
    }

    /// Commit what is in the vault, and start to combine it with the remote
    /// in a way that stops at a conflict.
    pub(crate) fn leave_unfinished(&self, operation: &str) {
        git_in(&self.vault, ["add", "-A", "."]);
        git_in(&self.vault, ["commit", "-q", "-m", "local edits"]);
        git_in(&self.vault, ["fetch", "-q", "origin", "master"]);
        let stopped = git_maybe_in(&self.vault, [operation, "origin/master"]);
        assert!(!stopped.status.success(), "{operation}: {stopped:?}");
    }

    /// The changes that were set aside because somebody typed them into an
    /// unfinished merge.
    fn rescued(&self) -> Vec<Value> {
        let mut events = self.journal("mac");
        events.retain(|event| event["cause"] == "interrupted");
        events
    }
}

#[derive(Debug, Clone, Copy)]
enum Moment {
    Before,
    After,
}

/// Three tasks and what each side did to them. Only the first one makes Git
/// stop.
pub(crate) const FENCE: [&str; 3] = [
    "- [ ] #task Mend ^mend\n\n- [ ] #task Paint ^paint\n\n- [ ] #task Oil ^oil\n",
    "- [ ] #task Mend it ^mend\n\n- [ ] #task Paint ^paint\n\n- [ ] #task Oil ^oil\n",
    "- [/] #task Mend ^mend\n\n- [ ] #task Paint white ^paint\n\n- [ ] #task Oil well ^oil\n",
];
const MENDED: &str = "- [/] #task Mend it ^mend\n\n- [ ] #task Paint white ^paint\n\n- [ ] #task Oil well ^oil\n";

/// A vault where a merge will stop at `fence.md`.
pub(crate) fn fence(name: &str) -> Clones {
    let clones = Clones::new(name);
    let [base, local, remote] = FENCE;
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[
            ("fence.md", base, local, remote),
            ("gate.md", "# Gate\n", "# Gate\n", "# Gate\n\nOpen\n"),
        ],
    );
    clones
}

fn summary(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|event| {
            let text = |key: &str| event[key].as_str().unwrap_or("-");
            format!(
                "{} {} {} {:?} in {}",
                text("from"),
                text("change"),
                text("unit"),
                text("title"),
                text("path"),
            )
        })
        .collect()
}

/// Every shape in `tests/fixtures/vault_block_merge`, through a real sync:
/// the expected note, and one journal event per change set aside.
#[test]
fn vault_sync_merges_every_block_merge_fixture() {
    let clones = Clones::new("fixtures");
    let mut expected = Vec::new();
    let mut files = Vec::new();
    for entry in fs::read_dir("tests/fixtures/vault_block_merge").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "txt") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        let section = |name: &str| {
            let (_, rest) = text.split_once(&format!("@@ {name}\n"))?;
            Some(rest.split("@@ ").next().unwrap_or(rest).to_string())
        };
        let note =
            format!("{}.md", path.file_stem().unwrap().to_str().unwrap());
        files.push((
            note.clone(),
            section("base").unwrap(),
            section("local").unwrap(),
            section("remote").unwrap(),
        ));
        expected.push((note, section("merged"), section("set aside")));
    }
    assert!(expected.len() > 20);
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &files
            .iter()
            .map(|(note, base, local, remote)| {
                (
                    note.as_str(),
                    base.as_str(),
                    local.as_str(),
                    remote.as_str(),
                )
            })
            .collect::<Vec<_>>(),
    );
    clones.sync();

    let events = clones.journal("mac");
    let mut wrong = Vec::new();
    for ((note, merged, set_aside), (_, _, local, remote)) in
        expected.iter().zip(&files)
    {
        let found = clones.read(note);
        let found_events = events
            .iter()
            .filter(|event| event["path"] == note.as_str())
            .cloned()
            .collect::<Vec<_>>();
        let Some(merged) = merged else {
            assert_eq!(&found, remote, "{note}: a refused note keeps remote");
            let copies = quarantined_conflict_files(&clones.vault);
            assert!(
                copies
                    .iter()
                    .any(|copy| fs::read_to_string(copy).unwrap() == *local),
                "{note}: the local version should be saved whole"
            );
            continue;
        };
        if &found != merged {
            wrong.push(format!("{note} reads:\n{found}"));
        }
        let mut wanted = set_aside
            .as_deref()
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let mut words = line.splitn(4, ' ');
                let mut word = || words.next().unwrap().to_lowercase();
                let (from, change, unit) = (word(), word(), word());
                let title = words.next().unwrap();
                let title =
                    &title[..=title.rfind('"').expect("a quoted title")];
                format!("{from} {change} {unit} {title} in {note}")
            })
            .collect::<Vec<_>>();
        let mut found = summary(&found_events);
        wanted.sort();
        found.sort();
        if found != wanted {
            wrong.push(format!("{note} set aside {found:#?}, not {wanted:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

#[test]
fn vault_sync_journals_a_competing_edit_with_exact_versions() {
    let clones = Clones::new("journal");
    let base = format!("# Garden\n\n{BEDS}");
    let local = base.replace("Water the beds", "Water the raised beds");
    let remote = base.replace("Water the beds", "Water the herb beds");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", &base, &local, &remote)],
    );
    clones.sync();

    assert_eq!(clones.read("garden.md"), remote);
    let events = clones.journal("mac");
    let [event] = events.as_slice() else {
        panic!("{events:#?}");
    };
    assert_eq!(event["kind"], "opened");
    assert_eq!(event["cause"], "merge");
    assert_eq!(event["kept"], "remote");
    assert_eq!(event["block_id"], "water-beds");
    assert_eq!(event["anchor"]["headings"], serde_json::json!(["Garden"]));
    assert!(event["proposed"]["text"]
        .as_str()
        .unwrap()
        .contains("Water the raised beds"));
    let blob = |of: &Value| {
        stdout(&git_in(
            &clones.vault,
            ["cat-file", "-p", of["blob"].as_str().unwrap()],
        ))
    };
    assert_eq!(blob(&event["base"]), base);
    assert_eq!(blob(&event["local"]), local);
    assert_eq!(blob(&event["remote"]), remote);
    assert_eq!(event["local"]["host"], "mac");
    let parents = stdout(&git_in(
        &clones.vault,
        ["show", "--no-patch", "--format=%P", "HEAD"],
    ));
    assert_eq!(
        parents.trim(),
        format!(
            "{} {}",
            event["local"]["commit"].as_str().unwrap(),
            event["remote"]["commit"].as_str().unwrap()
        )
    );
    assert_eq!(clones.read(event["copy"].as_str().unwrap()), local);
    let log = conflict_log(&clones.vault);
    assert!(
        log.contains(
            "garden.md set aside local edit of \"Water the herb beds\""
        ),
        "{log}"
    );
    assert!(log.contains(event["id"].as_str().unwrap()), "{log}");
    let status = read_vault_sync_status(&clones.temp);
    assert_eq!(
        status_strings(&status, "conflicts"),
        [event["copy"].as_str().unwrap()]
    );
    assert!(status_strings(&status, "auto_merged").is_empty());
}

/// Both hosts settle one disagreement for the Mac.
#[test]
fn vault_sync_prefers_the_mac_once_servers_are_named() {
    let base = format!("# Garden\n\n{BEDS}");
    let mine = base.replace("Water the beds", "Water the raised beds");
    let theirs = base.replace("Water the beds", "Water the herb beds");
    for (host, kept, from) in
        [("mac", &mine, "remote"), ("athena", &theirs, "local")]
    {
        let clones = Clones::new(&format!("policy-{host}"));
        seed_vault_sync_conflict(
            &clones.vault,
            &clones.peer,
            &[
                ("garden.md", &base, &mine, &theirs),
                ("board.canvas", "{}\n", "{1}\n", "{2}\n"),
            ],
        );
        let output = clones
            .command(host, "[Athena, apollo]")
            .output()
            .expect("run vault-sync");
        assert_success(&output);
        assert_eq!(&clones.read("garden.md"), kept, "{host}");
        let canvas = if from == "remote" { "{1}\n" } else { "{2}\n" };
        assert_eq!(clones.read("board.canvas"), canvas, "{host}");
        let events = clones.journal(host);
        assert_eq!(events.len(), 2, "{events:#?}");
        for event in &events {
            assert_eq!(event["from"], from, "{host}: {event}");
            let source = event[from]["path"].as_str().unwrap();
            let expected = match (source, from) {
                ("board.canvas", "remote") => "{2}\n",
                ("board.canvas", _) => "{1}\n",
                (_, "remote") => theirs.as_str(),
                _ => mine.as_str(),
            };
            assert_eq!(clones.read(event["copy"].as_str().unwrap()), expected);
        }
    }
}

#[test]
fn vault_sync_ignores_a_malformed_server_list_with_a_warning() {
    let clones = Clones::new("policy-malformed");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("note.md", "base\n", "local\n", "remote\n")],
    );
    let output = clones.command("mac", "athena").output().unwrap();
    assert_success(&output);
    assert!(stderr(&output).contains("notes.servers"), "{output:?}");
    assert_eq!(clones.read("note.md"), "remote\n");
}

/// Git writes the task in both places without a conflict.
#[test]
fn vault_sync_repairs_a_task_git_moved_to_two_places() {
    let clones = Clones::new("double-move");
    let filler = "Words that both sides leave alone.\n\n".repeat(4);
    let at = |place: usize| {
        let mut note = String::from("# Garden\n\n");
        for section in 0..4 {
            note.push_str(&format!("## Bed {section}\n\n{filler}"));
            if section == place {
                note.push_str(&format!("{BEDS}\n"));
            }
        }
        note
    };
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", &at(0), &at(1), &at(3))],
    );
    clones.sync();
    assert_eq!(clones.read("garden.md"), at(3));
    let events = clones.journal("mac");
    assert_eq!(
        summary(&events),
        [r#"local move task "Water the beds" in garden.md"#]
    );
    assert_eq!(clones.read(events[0]["copy"].as_str().unwrap()), at(1));
}

/// The task survives in its new note, but without what local wrote in it.
#[test]
fn vault_sync_flags_an_edit_stranded_by_a_move_to_another_note() {
    let clones = Clones::new("stranded");
    let base = format!("# Garden\n\n{BEDS}");
    clones.share(&[("garden.md", &base), ("shed.md", "# Shed\n")]);
    write_file(
        &clones.vault.join("garden.md"),
        &base.replace("Early", "Before eight"),
    );
    write_file(&clones.peer.join("garden.md"), "# Garden\n");
    write_file(&clones.peer.join("shed.md"), &format!("# Shed\n\n{BEDS}"));
    clones.push_from_peer("vault(apollo): 2 files - garden.md, shed.md");
    clones.sync();

    let events = clones.journal("mac");
    let [event] = events.as_slice() else {
        panic!("{events:#?}");
    };
    assert_eq!(event["change"], "deletion");
    assert_eq!(event["path"], "garden.md");
    assert_eq!(event["moved_to"]["path"], "shed.md");
    assert_eq!(event["moved_to"]["line"], 3);
    assert_eq!(event["remote"]["host"], "apollo");
    assert!(clones.read("garden.md").contains("Before eight"));
    assert!(clones.read("shed.md").contains("^water-beds"));
    let log = conflict_log(&clones.vault);
    assert!(log.contains("(task moved to shed.md)"), "{log}");
}

/// Two identical tasks, one changed on each side, cannot be told apart. The
/// other side also adds a task (`twins_one_claimed_other_edited.txt`).
pub(crate) fn refused_note() -> (String, String, String) {
    let rake = "- [ ] #task Rake the leaves\n";
    let base = format!("# Garden\n\n{rake}{rake}\n## Later\n");
    let local = base.replacen("leaves\n", "leaves [priority:: high]\n", 1)
        + "\n- [ ] #task Order seed trays ^order-seed-trays\n\t- Two sizes\n";
    let remote = format!(
        "# Garden\n\n{rake}\n## Later\n\n- [/] #task Rake the leaves [[agents/2026/garden-3|🤖 garden-3]] ^rake-leaves\n"
    );
    (base, local, remote)
}

#[test]
fn vault_sync_lists_each_task_a_whole_note_fallback_leaves_out() {
    let clones = Clones::new("fallback");
    let (base, local, remote) = refused_note();
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", &base, &local, &remote)],
    );
    let output = clones.sync();
    assert!(
        stderr(&output).contains("(not merged by block: "),
        "{output:?}"
    );
    assert_eq!(clones.read("garden.md"), remote);
    let copies = quarantined_conflict_files(&clones.vault);
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!(fs::read_to_string(&copies[0]).unwrap(), local);
    let events = clones.journal("mac");
    assert!(
        summary(&events).contains(
            &r#"local missing task "Order seed trays" in garden.md"#
                .to_string()
        ),
        "{events:#?}"
    );
    for event in &events {
        assert_eq!(clones.read(event["copy"].as_str().unwrap()), local);
    }
}

#[test]
fn vault_sync_lists_the_tasks_of_a_note_both_sides_added() {
    let clones = Clones::new("both-added");
    write_file(
        &clones.vault.join("2026/20261222.md"),
        &format!("# Tuesday\n\n{BEDS}"),
    );
    write_file(
        &clones.peer.join("2026/20261222.md"),
        "# Tuesday\n\n- [ ] #task Mend the fence ^mend-fence\n",
    );
    clones.push_from_peer("remote daily");
    clones.sync();
    assert_eq!(
        summary(&clones.journal("mac")),
        [r#"local missing task "Water the beds" in 2026/20261222.md"#],
        "the task is all the local note held besides the shared heading"
    );
    assert_eq!(quarantined_conflict_files(&clones.vault).len(), 1);
}

#[test]
fn vault_sync_journals_files_it_cannot_merge() {
    let clones = Clones::new("files");
    clones.share(&[
        ("board.canvas", "{}\n"),
        ("mine.md", "base\n"),
        ("theirs.md", "base\n"),
    ]);
    write_file(&clones.vault.join("board.canvas"), "{1}\n");
    write_file(&clones.vault.join("mine.md"), "my edit\n");
    fs::remove_file(clones.vault.join("theirs.md")).unwrap();
    write_file(&clones.peer.join("board.canvas"), "{2}\n");
    write_file(&clones.peer.join("theirs.md"), "their edit\n");
    fs::remove_file(clones.peer.join("mine.md")).unwrap();
    clones.push_from_peer("remote edits");
    clones.sync();

    assert_eq!(clones.read("mine.md"), "my edit\n");
    assert_eq!(clones.read("theirs.md"), "their edit\n");
    let events = clones.journal("mac");
    assert_eq!(
        summary(&events),
        [
            r#"local file - "board.canvas" in board.canvas"#,
            r#"remote file_deletion - "mine.md" in mine.md"#,
            r#"local file_deletion - "theirs.md" in theirs.md"#,
        ]
    );
    assert!(events[1]["remote"]["blob"].is_null());
    assert!(events[1]["copy"].is_null());
    assert_eq!(quarantined_conflict_files(&clones.vault).len(), 1);
}

/// The record of the import of one Keep note, as `bob gkeep` writes it.
fn import_record(id: &str, state: &str, digest: char) -> String {
    let digest = digest.to_string().repeat(64);
    let record = serde_json::json!({
        "schema_version": 1,
        "transaction_id": id,
        "destination": "dev.md",
        "before_sha256": digest,
        "after_sha256": digest,
        "baseline_counts": {},
        "entries": [{
            "id": "relay",
            "fp": "0123456789ab",
            "url": "https://keep.google.com/u/0/#NOTE/relay",
            "path": "dev.md",
            "block_digest": "5".repeat(64),
            "state": state,
            "attachments": [],
        }],
    });
    format!("{record:#}\n")
}

#[test]
fn vault_sync_settles_keep_imports_without_asking() {
    let at = |id: &str| format!(".bob/gkeep/imports/{id}.json");
    let open = import_record("t1", "prepared", 'a');
    let here = import_record("t2", "verified", 'b');
    let there = import_record("t3", "verified", 'c');
    let mine = import_record("t1", "verified", 'd');
    let theirs = import_record("t1", "verified", 'e');
    type Files<'a> = Vec<(&'a str, &'a str)>;
    // What this machine has in the end, what the other one has, and what is
    // left. Git takes a new record for the old one under another name, and
    // puts conflict markers into it when both sides have one.
    let cases: [(&str, Files, Files, Files); 6] = [
        ("both dropped it", vec![], vec![], vec![]),
        (
            "both dropped it, one wrote another",
            vec![],
            vec![("t3", &there)],
            vec![("t3", &there)],
        ),
        (
            "both dropped it, both wrote another",
            vec![("t2", &here)],
            vec![("t3", &there)],
            vec![("t2", &here), ("t3", &there)],
        ),
        (
            "both finished it",
            vec![("t1", &mine)],
            vec![("t1", &theirs)],
            vec![("t1", &theirs)],
        ),
        (
            "finished here, dropped for another there",
            vec![("t1", &mine)],
            vec![("t3", &there)],
            vec![("t1", &mine), ("t3", &there)],
        ),
        (
            "dropped for another here, finished there",
            vec![("t2", &here)],
            vec![("t1", &theirs)],
            vec![("t1", &theirs), ("t2", &here)],
        ),
    ];
    for (what, local, remote, merged) in cases {
        let clones = Clones::new("imports");
        clones.share(&[(&at("t1"), &open)]);
        for (clone, files) in [(&clones.vault, &local), (&clones.peer, &remote)]
        {
            fs::remove_file(clone.join(at("t1"))).unwrap();
            for (id, text) in files {
                write_file(&clone.join(at(id)), text);
            }
        }
        write_file(&clones.vault.join("here.md"), "here\n");
        write_file(&clones.peer.join("there.md"), "there\n");
        clones.push_from_peer("remote edits");
        clones.sync();

        let mut left = Vec::new();
        for id in ["t1", "t2", "t3"] {
            if let Ok(text) = fs::read_to_string(clones.vault.join(at(id))) {
                left.push((id, text));
            }
        }
        // Both finished records say the same thing, so either one will do.
        if what == "both finished it" {
            assert!([&mine, &theirs].contains(&&left[0].1), "{what}");
            left[0].1 = theirs.clone();
        }
        let left: Vec<(&str, &str)> =
            left.iter().map(|(id, text)| (*id, text.as_str())).collect();
        assert_eq!(left, merged, "{what}");
        assert_eq!(clones.read("there.md"), "there\n", "{what}");
        assert!(clones.journal("mac").is_empty(), "{what}");
        assert!(!clones.vault.join("_conflicts").exists(), "{what}");
    }
}

/// A crash or a failing commit after everything was written.
#[test]
fn vault_sync_retries_an_interrupted_merge_without_doubling_anything() {
    let clones = Clones::new("interrupted");
    let (base, local, remote) = refused_note();
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", &base, &local, &remote)],
    );
    let hook = clones.vault.join(".git/hooks/pre-commit");
    write_executable(
        &hook,
        "#!/bin/sh\nif test -f .git/MERGE_HEAD; then exit 1; fi\nexit 0\n",
    );
    let failed = clones.command("mac", "").output().unwrap();
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    let events = clones.journal("mac");
    assert!(!events.is_empty());
    // The next cycle also finds the journal line and the copy, as if the
    // crash had come before they were staged.
    git_in(&clones.vault, ["reset", "-q", "--", "_conflicts"]);
    fs::remove_file(&hook).unwrap();
    clones.sync();

    assert_eq!(clones.journal("mac"), events);
    assert_eq!(clones.read("garden.md"), remote);
    let copies = quarantined_conflict_files(&clones.vault);
    assert_eq!(copies.len(), 1, "{copies:?}");
}

#[test]
fn vault_sync_keeps_its_evidence_when_the_push_is_rejected() {
    let clones = Clones::new("rejected");
    let base = format!("# Garden\n\n{BEDS}\nWords.\n");
    let local = base.replace("Water the beds", "Water the raised beds");
    let remote = base.replace("Water the beds", "Water the herb beds");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", &base, &local, &remote)],
    );
    let later = remote.replace("Words.", "More words.");
    write_file(&clones.temp.path().join("later.md"), &later);
    write_executable(
        &clones.vault.join(".git/hooks/pre-push"),
        "#!/bin/sh\nunset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE\nif [ ! -f \"$RACE/raced\" ]; then\n  : > \"$RACE/raced\"\n  cp \"$RACE/later.md\" \"$RACE/peer/garden.md\"\n  git -C \"$RACE/peer\" commit -q -am later\n  git -C \"$RACE/peer\" push -q origin master\n  echo 'non-fast-forward race' >&2\n  exit 1\nfi\n",
    );
    let output = clones
        .command("mac", "")
        .env("RACE", clones.temp.path())
        .output()
        .unwrap();
    assert_success(&output);
    clones.assert_published();
    assert_eq!(clones.read("garden.md"), later);
    assert_eq!(clones.journal("mac").len(), 1);
    assert_eq!(quarantined_conflict_files(&clones.vault).len(), 1);
    assert_eq!(read_vault_sync_status(&clones.temp)["push_retries"], 1);
}

/// Obsidian writes its older text over the merged note.
#[test]
fn vault_sync_merges_again_when_a_note_is_saved_during_the_merge() {
    let clones = Clones::new("saved");
    let base = format!("# Garden\n\n{BEDS}\nWords.\n");
    let local = base.replace("Words.", "My words.");
    let remote = base.replace("[ ]", "[/]");
    let saved = local.replace("Early", "Before eight");
    // One note conflicts and the other merges without Git's help.
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[
            ("garden.md", &base, &local, &remote),
            (
                "fence.md",
                "- [ ] #task Mend ^mend\n",
                "- [ ] #task Mend it ^mend\n",
                "- [/] #task Mend ^mend\n",
            ),
        ],
    );
    write_file(&clones.temp.path().join("saved.md"), &saved);
    let path = clones.save_during_merge(&format!(
        "cp '{}/saved.md' garden.md",
        clones.temp.path().display()
    ));
    let output = clones
        .command("mac", "")
        .env("PATH", path)
        .output()
        .unwrap();
    assert_success(&output);
    assert!(
        stderr(&output).contains("a note was saved during the merge"),
        "{output:?}"
    );
    clones.assert_published();
    assert_eq!(clones.read("garden.md"), saved.replace("[ ]", "[/]"));
    assert_eq!(clones.read("fence.md"), "- [/] #task Mend it ^mend\n");
    assert_eq!(clones.journal("mac"), Vec::<Value>::new());
    assert!(quarantined_conflict_files(&clones.vault).is_empty());
    assert_eq!(
        stdout(&git_in(
            &clones.vault,
            ["rev-list", "--count", "--merges", "HEAD"]
        )),
        "1\n",
        "the first merge was taken back"
    );
}

#[test]
fn vault_sync_saves_text_typed_between_conflict_markers() {
    for name in ["marked", "marked-ignored"] {
        let clones = Clones::new(name);
        if name == "marked-ignored" {
            clones.share(&[(".gitignore", "_conflicts/\n")]);
        }
        let (base, local, remote) = (
            "- [ ] #task Mend ^mend\n",
            "- [ ] #task Mend it ^mend\n",
            "- [/] #task Mend ^mend\n",
        );
        seed_vault_sync_conflict(
            &clones.vault,
            &clones.peer,
            &[("fence.md", base, local, remote)],
        );
        let path = clones.save_during_merge("echo 'typed later' >> fence.md");
        let output = clones
            .command("mac", "")
            .env("PATH", path)
            .output()
            .unwrap();
        assert_success(&output);
        clones.assert_published();
        assert_eq!(clones.read("fence.md"), "- [/] #task Mend it ^mend\n");
        let copies = quarantined_conflict_files(&clones.vault);
        assert_eq!(copies.len(), 1, "{copies:?}");
        assert!(fs::read_to_string(&copies[0])
            .unwrap()
            .contains("typed later"));

        // Both clones list the text, and only offer to leave the note alone.
        let events = clones.journal("mac");
        let [event] = events.as_slice() else {
            panic!("{events:#?}");
        };
        assert_eq!(event["cause"], "interrupted");
        assert_eq!(event["local"]["commit"], Value::Null);
        let blob = |side: &str| {
            let blob = event[side]["blob"].as_str().expect("a blob");
            stdout(&git_in(&clones.vault, ["cat-file", "blob", blob]))
        };
        assert_eq!((blob("base"), blob("remote")), (base.into(), local.into()));
        git_in(
            &clones.peer,
            ["pull", "-q", "--ff-only", "origin", "master"],
        );
        for vault in [&clones.vault, &clones.peer] {
            let listed = run_in(&clones, vault, &["-f", "json"]);
            assert_success(&listed);
            let listed = serde_json::from_slice::<Value>(&listed.stdout)
                .expect("one JSON document");
            let item = only(&listed);
            assert_eq!(item["kind"], "file");
            assert_eq!(item["label"], "Text saved during a merge");
            assert_eq!(item["path"], "fence.md");
            assert_eq!(keys(item), ["keep"]);
            assert_eq!(item["default"], "keep");
            let reason = item["reason"].as_str().expect("a reason");
            assert!(reason.contains("which lines were typed"), "{reason}");
            let copy = vault.join(item["copy"].as_str().expect("a copy"));
            assert_eq!(fs::read(copy).unwrap(), fs::read(&copies[0]).unwrap());
        }

        clones.sync();
        assert_eq!(report(&clones)["counts"]["files"], 1, "still open");
        let id = event["id"].as_str().unwrap();
        for (args, open) in [
            (&["resolve", "-i", id, "-c", "keep"][..], 0),
            (&["undo"][..], 1),
        ] {
            assert_success(&run_in(&clones, &clones.vault, args));
            assert_eq!(report(&clones)["counts"]["open"], open, "{args:?}");
            clones.sync();
            assert_eq!(report(&clones)["counts"]["open"], open, "{args:?}");
        }
        assert_eq!(clones.read("fence.md"), "- [/] #task Mend it ^mend\n");
    }
}

/// The other save takes the whole merge back, and this machine's journal is
/// itself in conflict.
#[test]
fn vault_sync_keeps_rescued_text_when_the_merge_is_taken_back() {
    let clones = Clones::new("taken-back");
    let journal = "_conflicts/journal/mac.jsonl";
    let [base, local, remote] = FENCE;
    let line = |id: &str| format!("{{\"event\":\"{id}\"}}\n");
    let gate = "# Gate\n\nClosed\n\nPosts\n";
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[
            ("fence.md", base, local, remote),
            ("gate.md", gate, gate, &gate.replace("Closed", "Open")),
            (
                journal,
                &line("e-1"),
                &(line("e-1") + &line("e-2")),
                &(line("e-1") + &line("e-3")),
            ),
        ],
    );
    let path = clones.save_during_merge(
        "echo 'typed later' >> fence.md; echo 'Hinges' >> gate.md",
    );
    let output = clones
        .command("mac", "")
        .env("PATH", path)
        .output()
        .unwrap();
    assert_success(&output);
    assert!(
        stderr(&output).contains("a note was saved during the merge"),
        "{output:?}"
    );
    clones.assert_published();
    clones.assert_no_conflict_markers();
    assert_eq!(clones.read("fence.md"), MENDED);
    assert_eq!(clones.read("gate.md"), "# Gate\n\nOpen\n\nPosts\nHinges\n");
    assert_eq!(clones.rescued().len(), 1);
    assert_eq!(quarantined_conflict_files(&clones.vault).len(), 1);
    let lines = clones.read(journal);
    for id in ["e-1", "e-2", "e-3"] {
        assert_eq!(lines.matches(&line(id)).count(), 1, "{lines}");
    }
}

/// Killed at any point, sync finds only what it and Git wrote.
#[test]
fn vault_sync_sets_nothing_aside_when_only_sync_died() {
    for operation in ["merge", "rebase", "cherry-pick"] {
        let clones = fence(&format!("died-{operation}"));
        clones.leave_unfinished(operation);
        assert_eq!(notified_sync(&clones), [""; 0], "{operation}");
        clones.assert_published();
        assert_eq!(clones.read("fence.md"), MENDED, "{operation}");
        assert_eq!(clones.journal("mac"), [Value::Null; 0], "{operation}");
        assert!(quarantined_conflict_files(&clones.vault).is_empty());
    }

    // The merged note is staged by then.
    let clones = fence("died-staged");
    clones.crash(Moment::Before, "commit --no-edit");
    assert_eq!(notified_sync(&clones), [""; 0]);
    assert_eq!(clones.read("fence.md"), MENDED);
    assert_eq!(clones.journal("mac"), [Value::Null; 0]);
    assert!(quarantined_conflict_files(&clones.vault).is_empty());

    // It was written and not staged, so sync cannot know its own text. The
    // merge has it again in the end.
    let clones = fence("died-written");
    clones.leave_unfinished("merge");
    write_file(&clones.vault.join("fence.md"), MENDED);
    assert_eq!(notified_sync(&clones), [""; 0]);
    assert_eq!(clones.read("fence.md"), MENDED);
    assert_eq!(report(&clones)["counts"]["open"], 0);
}

#[test]
fn vault_sync_sets_aside_a_note_fixed_by_hand_in_an_unfinished_merge() {
    // Somebody took both changes to the first task and one other.
    let less = MENDED.replace("Oil well", "Oil");
    let more = MENDED.replace("Mend it", "Mend it with wire");
    let fix = |operation: &str, text: &str, open: usize| {
        let clones = fence(&format!("by-hand-{operation}-{open}"));
        clones.leave_unfinished(operation);
        write_file(&clones.vault.join("fence.md"), text);
        let sent = notified_sync(&clones);
        clones.assert_published();
        let what = format!("{operation} {text}");
        assert_eq!(clones.read("fence.md"), MENDED, "{what}");
        assert_eq!(sent.len(), open, "{what} {sent:?}");

        let events = clones.rescued();
        assert_eq!(events.len(), 1, "{what}");
        let blob = events[0]["base"]["blob"].as_str().expect("a base");
        let base = git_in(&clones.vault, ["cat-file", "blob", blob]);
        assert_eq!(stdout(&base), FENCE[0], "{what}");
        assert!(events[0]["base"]["commit"].is_string(), "{what}");
        let copy = events[0]["copy"].as_str().expect("a copy");
        assert_eq!(clones.read(copy), text, "{what}");

        let listed = report(&clones);
        assert_eq!(listed["counts"]["open"], open, "{what}");
        if open == 0 {
            return;
        }
        assert_eq!(keys(only(&listed)), ["keep"]);
        // Copied over by hand, it is not missing any more.
        write_file(&clones.vault.join("fence.md"), text);
        assert_eq!(report(&clones)["counts"]["open"], 0, "{what}");
    };
    let fix = &fix;
    std::thread::scope(|scope| {
        for operation in ["merge", "rebase", "cherry-pick"] {
            for (text, open) in [(&less, 0), (&more, 1)] {
                scope.spawn(move || fix(operation, text, open));
            }
        }
    });
}

/// Git refuses to take back a merge when such a note was edited, which used to
/// stop sync until the merge was finished by hand.
#[test]
fn vault_sync_sets_aside_an_edit_of_a_note_that_git_had_merged() {
    let clones = fence("edited-merged");
    clones.leave_unfinished("merge");
    write_file(&clones.vault.join("gate.md"), "# Gate\n\nOpen\n\nCreaks\n");
    clones.sync();
    assert_eq!(clones.read("gate.md"), "# Gate\n\nOpen\n");
    let open = report(&clones);
    assert_eq!(only(&open)["path"], "gate.md");
    let copy = only(&open)["copy"].as_str().expect("a copy");
    assert!(clones.read(copy).contains("Creaks"));
}

#[test]
fn vault_sync_sets_text_aside_once_whenever_it_dies() {
    let typed = MENDED.replace("Mend it", "Mend it with wire");
    let stash = "rev-parse --git-path bob-conflict-journal.jsonl";
    let crashes = [
        ("merge", Moment::Before, stash),
        ("merge", Moment::Before, "merge --abort"),
        ("merge", Moment::After, "merge --abort"),
        ("rebase", Moment::Before, "rebase --abort"),
        ("rebase", Moment::After, "rebase --abort"),
        ("cherry-pick", Moment::After, "cherry-pick --abort"),
    ];
    let check = |clones: &Clones, what: &str| {
        clones.sync();
        assert_eq!(clones.read("fence.md"), MENDED, "{what}");
        assert_eq!(clones.rescued().len(), 1, "{what}");
        let copies = quarantined_conflict_files(&clones.vault);
        assert_eq!(copies.len(), 1, "{what} {copies:?}");
        assert_eq!(report(clones)["counts"]["files"], 1, "{what}");
        assert!(!clones
            .vault
            .join(".git/bob-conflict-journal.jsonl")
            .exists());
    };
    let die = |number: usize, operation: &str, moment: Moment, words: &str| {
        let what = format!("{moment:?} {words}");
        let clones = fence(&format!("dies-{number}"));
        clones.ignore_conflicts();
        clones.leave_unfinished(operation);
        write_file(&clones.vault.join("fence.md"), &typed);
        clones.crash(moment, words);
        check(&clones, &what);
    };
    let die = &die;
    std::thread::scope(|scope| {
        for (number, (operation, moment, words)) in
            crashes.into_iter().enumerate()
        {
            scope.spawn(move || die(number, operation, moment, words));
        }
    });

    // The copy was written and the event was not.
    let clones = fence("dies-copied");
    clones.leave_unfinished("merge");
    write_file(&clones.vault.join("fence.md"), &typed);
    write_file(
        &clones
            .vault
            .join("_conflicts/fence.mac-2026-12-22T093209-0500.md"),
        &typed,
    );
    check(&clones, "after the copy");

    // Sync has replaced the text by then, so only the record has it.
    let clones = fence("dies-merged");
    let path = clones.save_during_merge("echo 'typed later' >> fence.md");
    write_executable(
        &clones.vault.join(".git/hooks/pre-commit"),
        "#!/bin/sh\nif test -f .git/MERGE_HEAD; then exit 1; fi\nexit 0\n",
    );
    let failed = clones
        .command("mac", "")
        .env("PATH", path)
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    assert_eq!(clones.read("fence.md"), MENDED);
    fs::remove_file(clones.vault.join(".git/hooks/pre-commit")).unwrap();
    check(&clones, "before the merge commit");
}

#[test]
fn vault_sync_joins_records_that_both_hosts_appended_to() {
    let clones = Clones::new("records");
    let journal = "_conflicts/journal/mac.jsonl";
    let log = "_conflicts/sync_conflicts.md";
    clones.share(&[(journal, "{\"event\":\"e-1\"}\n"), (log, "- one\n")]);
    write_file(
        &clones.vault.join(journal),
        "{\"event\":\"e-1\"}\n{\"event\":\"e-2\"}\n",
    );
    write_file(&clones.vault.join(log), "- one\n- two\n");
    write_file(
        &clones.peer.join(journal),
        "{\"event\":\"e-1\"}\n{\"event\":\"e-3\"}\n",
    );
    write_file(&clones.peer.join(log), "- one\n- three\n");
    clones.push_from_peer("remote records");
    clones.sync();
    assert_eq!(
        clones.read(journal),
        "{\"event\":\"e-1\"}\n{\"event\":\"e-2\"}\n{\"event\":\"e-3\"}\n"
    );
    assert_eq!(clones.read(log), "- one\n- two\n- three\n");
    assert!(quarantined_conflict_files(&clones.vault).is_empty());
}

#[test]
fn vault_sync_refuses_to_choose_between_two_records_of_one_event() {
    let clones = Clones::new("divergent");
    let journal = "_conflicts/journal/mac.jsonl";
    let mine = "{\"event\":\"e-1\",\"n\":1}\n";
    write_file(&clones.vault.join(journal), mine);
    write_file(&clones.peer.join(journal), "{\"event\":\"e-1\",\"n\":2}\n");
    clones.push_from_peer("remote record");
    let output = clones.command("mac", "").output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let status = read_vault_sync_status(&clones.temp);
    let error = status["last_error"].as_str().unwrap();
    assert!(
        error.contains("event e-1 has two different records"),
        "{error}"
    );
    assert_eq!(clones.read(journal), mine);
    assert!(!clones.vault.join(".git/MERGE_HEAD").exists());
    assert_eq!(
        stdout(&git_in(&clones.vault, ["status", "--porcelain"])),
        ""
    );
}

/// The merge is committed but cannot be pushed, so the next cycle compares
/// the working tree with a remote that still has the task.
#[test]
fn vault_sync_does_not_report_a_set_aside_task_as_lost_too() {
    let clones = Clones::new("loss");
    let (base, theirs, mine) = refused_note();
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("garden.md", &base, &mine, &theirs)],
    );
    let hook = clones.vault.join(".git/hooks/pre-push");
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    let blocked = clones.command("mac", "[athena]").output().unwrap();
    assert_eq!(blocked.status.code(), Some(1), "{blocked:?}");
    let events = clones.journal("mac");
    assert!(
        summary(&events).contains(
            &r#"remote missing task "Order seed trays" in garden.md"#
                .to_string()
        ),
        "{events:#?}"
    );
    clones.command("mac", "[athena]").output().unwrap();
    make_pending_task_losses_old(&clones.temp);
    fs::remove_file(&hook).unwrap();
    assert_success(&clones.command("mac", "[athena]").output().unwrap());
    let status = read_vault_sync_status(&clones.temp);
    assert_eq!(status["recent_task_losses"], serde_json::json!([]));
    assert_eq!(status["pending_task_losses"], serde_json::json!([]));
    assert_eq!(clones.journal("mac"), events);
    assert_eq!(
        stdout(&git_in(
            &clones.vault,
            ["rev-list", "--count", "--merges", "HEAD"]
        )),
        "1\n",
        "a vault that is only ahead gets no second merge commit"
    );
}

#[test]
fn vault_sync_publishes_the_journal_of_a_vault_that_ignores_it() {
    let clones = Clones::new("ignored");
    clones.share(&[
        (".gitignore", "*\n!.gitignore\n!*/\n!*.md\n"),
        ("note.md", "base\n"),
    ]);
    write_file(&clones.vault.join("note.md"), "local\n");
    write_file(&clones.peer.join("note.md"), "remote\n");
    clones.push_from_peer("remote note");
    clones.sync();
    git_in(
        &clones.peer,
        ["pull", "-q", "--ff-only", "origin", "master"],
    );
    let journal = "_conflicts/journal/mac.jsonl";
    assert_eq!(
        fs::read_to_string(clones.peer.join(journal)).unwrap(),
        clones.read(journal)
    );
}

#[test]
fn vault_sync_dry_run_leaves_a_diverged_vault_alone() {
    let clones = Clones::new("dry-run");
    seed_vault_sync_conflict(
        &clones.vault,
        &clones.peer,
        &[("note.md", "base\n", "local\n", "remote\n")],
    );
    let head = stdout(&git_in(&clones.vault, ["rev-parse", "HEAD"]));
    let output = clones.command("mac", "").arg("--dry-run").output().unwrap();
    assert_success(&output);
    assert_eq!(stdout(&git_in(&clones.vault, ["rev-parse", "HEAD"])), head);
    assert_eq!(clones.read("note.md"), "local\n");
    assert!(!clones.vault.join("_conflicts").exists());
}
