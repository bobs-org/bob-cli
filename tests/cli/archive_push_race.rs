//! `bob task archive` when another machine pushed the vault first: vault-sync
//! merges and pushes, and the run succeeds.

use std::{fs, path::PathBuf, process::Command};

use crate::move_done::archive_json;
use crate::support::*;
use crate::vault_sync::{
    assert_no_conflict_markers, quarantined_conflict_files,
    read_vault_sync_status, status_strings,
};

const NOTE: &str = "---\n\
type: [[area]]\n\
---\n\
\n\
- [x] done #task [completion:: 2000-01-01] ^d1\n\
- [ ] active #task ^a1\n\
- [ ] other #task ^o1\n";

/// athena's vault with one task to archive, its bare remote, and a second
/// machine that is up to date.
struct Race {
    temp: TempDir,
    vault: PathBuf,
    remote: PathBuf,
    peer: PathBuf,
}

impl Race {
    fn new(name: &str) -> Self {
        let temp = TempDir::new(&format!("bob-cli-archive-race-{name}"));
        let (vault, remote, peer) = init_vault_sync_pair(&temp);
        write_file(&vault.join("work.md"), NOTE);
        git_in(&vault, ["add", "."]);
        git_in(&vault, ["commit", "-q", "-m", "add work"]);
        git_in(&vault, ["push", "-q", "origin", "master"]);
        git_in(&peer, ["pull", "-q", "--ff-only", "origin", "master"]);
        Self {
            temp,
            vault,
            remote,
            peer,
        }
    }

    /// The second machine writes one note and pushes it.
    fn peer_pushes(&self, path: &str, contents: &str) {
        write_file(&self.peer.join(path), contents);
        git_in(&self.peer, ["add", "."]);
        git_in(&self.peer, ["commit", "-q", "-m", "peer edit"]);
        git_in(&self.peer, ["push", "-q", "origin", "master"]);
    }

    /// `bob` with every path that the archive and vault-sync write to inside
    /// this test's own directory.
    fn bob(&self, args: &[&str]) -> Command {
        let home = self.temp.path().join("home");
        fs::create_dir_all(&home).expect("create home");
        let mut command = bob_command();
        command
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_NOW", "2026-06-02")
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&self.temp))
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .env("BOB_VAULT_SYNC_NOTIFY", "0")
            .env("HOME", home)
            .env("HOSTNAME", "athena")
            .env("NO_COLOR", "1")
            .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
            .env("XDG_CONFIG_HOME", self.temp.path().join("config"))
            .env("XDG_DATA_HOME", self.temp.path().join("data"))
            .env("XDG_STATE_HOME", self.temp.path().join("state"));
        command
    }

    fn remote_file(&self, path: &str) -> String {
        stdout(&git([
            "--git-dir",
            path_str(&self.remote),
            "show",
            &format!("master:{path}"),
        ]))
    }

    fn assert_published(&self) {
        assert_eq!(
            stdout(&git([
                "--git-dir",
                path_str(&self.remote),
                "rev-parse",
                "master"
            ])),
            stdout(&git_in(&self.vault, ["rev-parse", "HEAD"])),
            "the remote has everything the vault has"
        );
        assert_eq!(stdout(&git_in(&self.vault, ["status", "--porcelain"])), "");
        assert_no_conflict_markers(&self.vault);
    }

    fn archive_commits(&self) -> usize {
        stdout(&git_in(&self.vault, ["log", "--format=%s"]))
            .lines()
            .filter(|subject| *subject == "bob task archive 2026-06-02")
            .count()
    }
}

#[test]
fn archive_finishes_a_push_that_another_machine_beat() {
    let race = Race::new("standalone");
    race.peer_pushes("race.md", "from the peer\n");

    let output = race
        .bob(&["task", "archive", "-f", "json"])
        .output()
        .expect("run bob task archive");

    assert_success(&output);
    let report = archive_json(&output);
    assert_eq!(report["exit"]["outcome"], "applied");
    assert_eq!(report["exit"]["code"], 0);
    assert_eq!(report["git"]["outcome"], "pushed");
    assert_eq!(report["git"]["committed"], true);
    assert_eq!(report["git"]["pushed"], true);
    assert_eq!(report["git"]["warning"], serde_json::Value::Null);
    assert_eq!(report["git"]["failure"], serde_json::Value::Null);
    let errors = stderr(&output);
    assert!(
        !errors.contains("git push failed") && !errors.contains("[rejected]"),
        "a push that was finished is not reported as a failure:\n{errors}"
    );
    assert!(
        errors.contains("vault-sync is merging and pushing"),
        "the log says why a sync ran:\n{errors}"
    );
    race.assert_published();
    assert_eq!(race.remote_file("race.md"), "from the peer\n");
    assert!(race.remote_file("done/work_done.md").contains("^d1"));
    assert_eq!(race.archive_commits(), 1);
}

#[test]
fn archive_keeps_an_edit_that_another_machine_pushed_to_the_same_note() {
    let race = Race::new("same-note");
    race.peer_pushes(
        "work.md",
        &NOTE.replace("other #task", "other, edited elsewhere #task"),
    );

    let output = race
        .bob(&["task", "archive"])
        .output()
        .expect("run bob task archive");

    assert_success(&output);
    let out = stdout(&output);
    assert!(
        out.contains("pushed by vault-sync, after the first push was rejected"),
        "{out}"
    );
    assert!(!out.contains("warning:"), "{out}");
    race.assert_published();
    let work = race.remote_file("work.md");
    assert!(work.contains("other, edited elsewhere #task"), "{work}");
    assert!(work.contains("- [ ] active #task"), "{work}");
    assert!(!work.contains("^d1"), "the task left its note:\n{work}");
    let done = race.remote_file("done/work_done.md");
    assert_eq!(done.matches("^d1").count(), 1, "{done}");
    assert!(quarantined_conflict_files(&race.vault).is_empty());
}

/// The archived task itself was edited elsewhere, so sync cannot keep both.
/// The conflict has its own alarm, and the run still succeeds.
#[test]
fn archive_names_what_vault_sync_set_aside() {
    let race = Race::new("set-aside");
    race.peer_pushes(
        "work.md",
        &NOTE.replace("done #task", "done, edited elsewhere #task"),
    );

    let output = race
        .bob(&["task", "archive", "-f", "json"])
        .output()
        .expect("run bob task archive");

    assert_success(&output);
    let report = archive_json(&output);
    assert_eq!(report["exit"]["outcome"], "applied");
    assert_eq!(report["git"]["outcome"], "pushed");
    assert_eq!(report["git"]["pushed"], true);
    let set_aside =
        status_strings(&read_vault_sync_status(&race.temp), "conflicts");
    assert!(!set_aside.is_empty(), "sync set something aside");
    let warning = report["git"]["warning"].as_str().expect("a warning");
    for copy in &set_aside {
        assert!(warning.contains(copy), "{warning}");
    }
    assert!(warning.contains("work"), "{warning}");
    race.assert_published();
}

/// What happened on athena: the other machine pushed between the archive's
/// commit and its push.
#[test]
fn nightly_passes_when_another_machine_pushes_during_the_archive() {
    let race = Race::new("nightly");
    let marker = race.temp.path().join("race-marker");
    write_executable(
        &race.vault.join(".git/hooks/post-commit"),
        r#"#!/bin/sh
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
[ ! -f "$RACE_MARKER" ] || exit 0
case "$(git log -1 --format=%s)" in
  "bob task archive "*) ;;
  *) exit 0 ;;
esac
: > "$RACE_MARKER"
printf 'from the peer\n' > "$RACE_PEER/race.md"
git -C "$RACE_PEER" add race.md
git -C "$RACE_PEER" commit -q -m "peer edit"
git -C "$RACE_PEER" push -q origin master
"#,
    );

    let output = race
        .bob(&["nightly"])
        .env("RACE_MARKER", &marker)
        .env("RACE_PEER", &race.peer)
        .output()
        .expect("run bob nightly");

    assert!(marker.exists(), "the peer pushed during the archive");
    assert_success(&output);
    let out = stdout(&output);
    assert!(
        out.contains("\u{2713} task archive ok")
            && out.contains("All steps passed"),
        "{}",
        format_output(&output)
    );
    race.assert_published();
    assert_eq!(race.remote_file("race.md"), "from the peer\n");
    assert!(race.remote_file("done/work_done.md").contains("^d1"));
    assert_eq!(race.archive_commits(), 1);
}

#[test]
fn archive_reports_a_rejected_push_that_vault_sync_cannot_finish() {
    let race = Race::new("refused");
    let remote_before = race.remote_file("work.md");
    let hook = race.remote.join("hooks/pre-receive");
    fs::create_dir_all(hook.parent().unwrap()).expect("create hooks");
    write_executable(&hook, "#!/bin/sh\nexit 1\n");

    let output = race
        .bob(&["task", "archive", "-f", "json"])
        .output()
        .expect("run bob task archive");

    assert!(!output.status.success(), "{}", format_output(&output));
    let report = archive_json(&output);
    assert_eq!(report["exit"]["outcome"], "failed");
    assert_eq!(report["exit"]["reason"], "git_failed");
    assert_eq!(
        report["exit"]["code"].as_i64(),
        output.status.code().map(i64::from)
    );
    assert_eq!(report["git"]["outcome"], "failed");
    assert_eq!(report["git"]["committed"], true);
    assert_eq!(report["git"]["pushed"], false);
    let failure = &report["git"]["failure"];
    assert_eq!(failure["step"], "vault-sync");
    assert_ne!(failure["exit_code"], 0);
    let message = failure["message"].as_str().expect("failure message");
    assert!(message.contains("pre-receive hook declined"), "{message}");
    assert!(
        stderr(&output).contains("pre-receive hook declined"),
        "the reason is in the log too:\n{}",
        format_output(&output)
    );
    assert_eq!(race.archive_commits(), 1, "the archive is not run again");
    assert!(race.vault.join("done/work_done.md").exists());
    assert_eq!(race.remote_file("work.md"), remote_before);
}
