use std::{ffi::OsStr, os::unix::fs::PermissionsExt as _, path::PathBuf};

use super::*;
use crate::native::{
    env::TestEnvGuard,
    vault_rewrite::{
        guarded::{set_crash_at, set_meanwhile, FaultPoint},
        recover_pending,
    },
};

const JOURNAL: &str = "_conflicts/journal/mac.jsonl";
/// Not UTF-8, and with both line endings, so any text handling shows.
const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\n\x00\xff\xfe\n";
const NEW_IMAGE: &[u8] = b"\x89PNG\r\n\x1a\n\x00\xc3\x28\r\n\xff";

struct Vault {
    _temp: tempfile::TempDir,
    root: PathBuf,
    env: ob::ChildEnv,
    _guard: TestEnvGuard,
}

/// A vault that, like Bryan's, ignores whatever it does not name. It has a
/// note, an image, a file to delete, and unrelated work in progress.
fn vault() -> Vault {
    let temp = tempfile::tempdir().expect("scratch dir");
    let root = temp.path().join("vault");
    fs::create_dir_all(&root).unwrap();
    let state = temp.path().join("state");
    let guard = TestEnvGuard::set(&[
        ("XDG_STATE_HOME", Some(state.as_os_str())),
        ("BOB_DIR", Some(root.as_os_str())),
        ("BOB_CONFIG_FILE", Some(OsStr::new("/nonexistent.yml"))),
    ]);
    let vault = Vault {
        _temp: temp,
        root,
        env: ob::ChildEnv::new(),
        _guard: guard,
    };
    vault.git(&["init", "-q"]);
    vault.git(&["config", "user.email", "t@t"]);
    vault.git(&["config", "user.name", "t"]);
    vault.put(".gitignore", b"*\n!*/\n!.gitignore\n!*.md\n!*.png\n!*.sh\n");
    vault.put("garden.md", b"# Garden\n");
    vault.put("art/seed.png", IMAGE);
    vault.put("old.sh", b"echo old\n");
    fs::set_permissions(
        vault.root.join("old.sh"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    vault.put("staged.md", b"one\n");
    vault.put("dirty.md", b"one\n");
    vault.git(&["add", "-A"]);
    vault.git(&["commit", "-qm", "init"]);
    vault.put("staged.md", b"two\n");
    vault.git(&["add", "staged.md"]);
    vault.put("staged.md", b"three\n");
    vault.put("dirty.md", b"two\n");
    vault.put("untracked.md", b"new\n");
    vault
}

impl Vault {
    fn git(&self, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string()
    }

    fn put(&self, path: &str, bytes: &[u8]) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        fs::read(self.root.join(path)).ok()
    }

    fn hook(&self, name: &str, script: &str) {
        let path = self.root.join(".git/hooks").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn commit(&self, files: Vec<FileChange>) -> Result<String, TxnFailure> {
        commit_locked(&self.root, &self.env, "test: answer", files)
    }

    fn recover(&self) -> Result<Option<String>, TxnFailure> {
        recover_pending(&self.root, &self.env)
    }

    /// Every file outside `.git` with its bytes and mode, plus the index and
    /// `HEAD`: all that a failed write has to leave alone.
    fn state(&self) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.ends_with(".git") {
                    continue;
                }
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let mode = fs::metadata(&path).unwrap().permissions();
                    out.push(format!(
                        "{} {:o} {:?}",
                        path.strip_prefix(root).unwrap().display(),
                        mode.mode(),
                        fs::read(&path).unwrap()
                    ));
                }
            }
        }
        let mut state = Vec::new();
        walk(&self.root, &self.root, &mut state);
        state.sort();
        state.push(self.git(&["ls-files", "--stage"]));
        state.push(self.git(&["rev-parse", "HEAD"]));
        state
    }

    fn intents(&self) -> usize {
        let root = self._temp.path().join("state/bob-cli/vault-rewrite");
        let Ok(vaults) = fs::read_dir(&root) else {
            return 0;
        };
        vaults
            .map(|vault| fs::read_dir(vault.unwrap().path()).unwrap().count())
            .sum()
    }
}

fn change(
    path: &str,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
) -> FileChange {
    FileChange {
        path: path.to_string(),
        before: before.map(<[u8]>::to_vec),
        after: after.map(<[u8]>::to_vec),
        force_add: false,
    }
}

/// An edit, a binary replacement, a create in a new folder, a delete, and a
/// journal the vault ignores.
fn answer(vault: &Vault) -> Vec<FileChange> {
    vec![
        change(
            "garden.md",
            Some(b"# Garden\n"),
            Some(b"# Garden\n- [ ] #task Sow\n"),
        ),
        change("art/seed.png", Some(IMAGE), Some(NEW_IMAGE)),
        change("beds/new.md", None, Some(b"new bed\n")),
        change("old.sh", Some(b"echo old\n"), None),
        FileChange::append(&vault.root, JOURNAL, "{\"event\":\"e-1\"}\n")
            .unwrap(),
    ]
}

fn assert_answered(vault: &Vault, sha: &str) {
    assert_eq!(vault.git(&["rev-parse", "HEAD"]), sha);
    assert_eq!(vault.git(&["rev-list", "--count", "HEAD"]), "2");
    assert_eq!(
        vault
            .git(&["show", "--name-status", "--format=%s", "--no-renames"])
            .lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        [
            "test: answer",
            "A\t_conflicts/journal/mac.jsonl",
            "M\tart/seed.png",
            "A\tbeds/new.md",
            "M\tgarden.md",
            "D\told.sh",
        ]
    );
    assert_eq!(
        vault.read("garden.md").unwrap(),
        b"# Garden\n- [ ] #task Sow\n"
    );
    assert_eq!(vault.read("art/seed.png").unwrap(), NEW_IMAGE);
    assert_eq!(vault.read("beds/new.md").unwrap(), b"new bed\n");
    assert_eq!(vault.read("old.sh"), None);
    assert_eq!(vault.read(JOURNAL).unwrap(), b"{\"event\":\"e-1\"}\n");
    // Other work in progress is neither committed nor touched.
    assert_eq!(
        vault.git(&["status", "--porcelain"]),
        " M dirty.md\nMM staged.md\n?? untracked.md"
    );
    assert_eq!(vault.git(&["show", ":staged.md"]), "two");
    assert_eq!(vault.intents(), 0);
}

#[test]
fn one_commit_holds_every_file_and_the_ignored_journal() {
    let vault = vault();
    let sha = vault.commit(answer(&vault)).expect("commits");
    assert_answered(&vault, &sha);
    assert_eq!(
        vault.git(&["cat-file", "-s", "HEAD:art/seed.png"]),
        NEW_IMAGE.len().to_string(),
        "the image is committed byte for byte"
    );
}

#[test]
fn an_ignored_file_is_only_forced_when_asked() {
    let vault = vault();
    let before = vault.state();
    let mut files = answer(&vault);
    files.last_mut().unwrap().force_add = false;
    let failure = vault.commit(files).expect_err("Git refuses it");
    assert_eq!(failure.code, "verify_failed");
    assert_eq!(vault.state(), before);
    assert_eq!(vault.intents(), 0);
}

#[test]
fn a_crash_before_the_commit_is_rolled_back() {
    let files = answer(&vault()).len();
    let points = (0..=files)
        .map(FaultPoint::BeforeWrite)
        // The two rewrites wait beside their files before replacing them.
        .chain([
            FaultPoint::Staged(0),
            FaultPoint::Staged(1),
            FaultPoint::Indexed,
        ]);
    for point in points {
        let vault = vault();
        let before = vault.state();
        set_crash_at(Some(point));
        let failure = vault.commit(answer(&vault)).expect_err("crashes");
        set_crash_at(None);
        assert_eq!(failure.code, "crash_injected", "{point:?}");
        assert_eq!(vault.intents(), 1, "{point:?}");

        let refused = vault.commit(answer(&vault)).expect_err("pending");
        assert_eq!(refused.code, "recovery_pending", "{point:?}");

        let notice = vault.recover().expect("recovers").expect("rolls back");
        assert!(notice.contains("rolled back"), "{notice}");
        assert_eq!(vault.state(), before, "{point:?}");
        assert_eq!(vault.intents(), 0, "{point:?}");

        let sha = vault.commit(answer(&vault)).expect("the retry commits");
        assert_answered(&vault, &sha);
    }
}

#[test]
fn a_crash_after_the_commit_keeps_it() {
    for point in [FaultPoint::Committed, FaultPoint::Recorded] {
        let vault = vault();
        set_crash_at(Some(point));
        let failure = vault.commit(answer(&vault)).expect_err("crashes");
        set_crash_at(None);
        assert_eq!(failure.code, "crash_injected", "{point:?}");
        assert_eq!(vault.recover().expect("recovers"), None, "{point:?}");
        assert_answered(&vault, &vault.git(&["rev-parse", "HEAD"]));
    }
}

#[test]
fn a_commit_that_normalized_line_endings_is_still_proved() {
    let vault = vault();
    vault.put(".git/info/attributes", b"* text=auto eol=lf\n");
    set_crash_at(Some(FaultPoint::Committed));
    let failure = vault
        .commit(vec![change(
            "garden.md",
            Some(b"# Garden\n"),
            Some(b"# Garden\r\n- Sow\r\n"),
        )])
        .expect_err("crashes");
    set_crash_at(None);
    assert_eq!(failure.code, "crash_injected");
    assert_eq!(vault.git(&["show", "HEAD:garden.md"]), "# Garden\n- Sow");
    assert_eq!(vault.recover().expect("recovers"), None);
    assert_eq!(vault.read("garden.md").unwrap(), b"# Garden\r\n- Sow\r\n");
}

#[test]
fn an_earlier_commit_with_the_same_subject_proves_nothing() {
    let vault = vault();
    vault.put("scratch.md", b"never committed\n");
    vault.git(&["commit", "-q", "--allow-empty", "-m", "test: answer"]);
    let before = vault.state();
    set_crash_at(Some(FaultPoint::BeforeWrite(1)));
    let files = vec![change("scratch.md", Some(b"never committed\n"), None)];
    vault.commit(files).expect_err("crashes");
    set_crash_at(None);
    assert_eq!(vault.read("scratch.md"), None);
    vault.recover().expect("recovers").expect("rolls back");
    assert_eq!(vault.state(), before);
}

/// [`write_locked`] leaves the commit to the next sync.
#[test]
fn a_write_without_a_commit_is_whole_or_nothing() {
    let write = |vault: &Vault| {
        write_locked(&vault.root, &vault.env, "claim", answer(vault))
    };
    let index = |vault: &Vault| vault.git(&["ls-files", "--stage"]);
    let files = answer(&vault()).len();
    for point in (0..=files).map(FaultPoint::BeforeWrite) {
        let vault = vault();
        let before = vault.state();
        set_crash_at(Some(point));
        let failure = write(&vault).expect_err("crashes");
        set_crash_at(None);
        assert_eq!(failure.code, "crash_injected", "{point:?}");
        let refused = write(&vault).expect_err("pending");
        assert_eq!(refused.code, "recovery_pending", "{point:?}");
        vault.recover().expect("recovers").expect("rolls back");
        assert_eq!(vault.state(), before, "{point:?}");

        let (head, staged) = (vault.git(&["rev-parse", "HEAD"]), index(&vault));
        write(&vault).expect("the retry writes");
        assert_eq!(vault.intents(), 0);
        assert_eq!(
            vault.read("garden.md").unwrap(),
            b"# Garden\n- [ ] #task Sow\n"
        );
        assert_eq!(vault.read("art/seed.png").unwrap(), NEW_IMAGE);
        assert_eq!(vault.read("beds/new.md").unwrap(), b"new bed\n");
        assert_eq!(vault.read("old.sh"), None);
        assert_eq!(vault.read(JOURNAL).unwrap(), b"{\"event\":\"e-1\"}\n");
        assert_eq!(vault.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(index(&vault), staged, "nothing is staged");
    }

    // A file that cannot be written takes the others back with it.
    let vault = vault();
    vault.put("beds", b"a file where a folder has to be\n");
    let before = vault.state();
    write(&vault).expect_err("fails");
    assert_eq!(vault.state(), before);
    assert_eq!(vault.intents(), 0);
}

#[test]
fn a_stale_file_refuses_before_any_write() {
    for (path, disk) in [
        ("garden.md", Some(&b"# Garden\nedited\n"[..])),
        ("old.sh", None),
        ("beds/new.md", Some(b"someone was first\n")),
        (JOURNAL, Some(b"{\"event\":\"e-0\"}\n")),
    ] {
        let vault = vault();
        let files = answer(&vault);
        match disk {
            Some(bytes) => vault.put(path, bytes),
            None => fs::remove_file(vault.root.join(path)).unwrap(),
        }
        let before = vault.state();
        let failure = vault.commit(files).expect_err("stale");
        assert_eq!(failure.code, "stale_note", "{path}");
        assert_eq!(
            failure.message,
            format!("{path} changed since it was read")
        );
        assert_eq!(vault.state(), before, "{path}");
        assert_eq!(vault.intents(), 0, "{path}");
    }
}

#[test]
fn a_save_during_the_write_is_kept_and_the_rest_goes_back() {
    let saved = b"# Garden\nsaved meanwhile\n";
    // Just before the note is replaced, and after everything was written.
    for point in [FaultPoint::Staged(0), FaultPoint::BeforeWrite(5)] {
        let vault = vault();
        let before = vault.state();
        let note = vault.root.join("garden.md");
        set_meanwhile(point, move || fs::write(&note, saved).unwrap());
        let failure = vault.commit(answer(&vault)).expect_err("stale");
        set_crash_at(None);
        assert_eq!(failure.code, "stale_note", "{point:?}");
        assert!(failure.message.contains("garden.md"), "{failure:?}");
        assert_eq!(vault.read("garden.md").unwrap(), saved, "{point:?}");
        vault.put("garden.md", b"# Garden\n");
        assert_eq!(vault.state(), before, "{point:?}");
        assert_eq!(vault.intents(), 0, "{point:?}");
    }
}

#[test]
fn a_rollback_names_a_file_it_had_to_leave() {
    let vault = vault();
    let note = vault.root.join("garden.md");
    set_meanwhile(FaultPoint::BeforeWrite(1), move || {
        fs::write(&note, "saved meanwhile\n").unwrap();
        fs::remove_file(note.with_file_name("old.sh")).unwrap();
    });
    let failure = vault.commit(answer(&vault)).expect_err("stale");
    set_crash_at(None);
    assert_eq!(failure.code, "stale_note");
    assert!(
        failure
            .message
            .starts_with("old.sh changed since it was read; rollback issues: ")
            && failure.message.ends_with("garden.md"),
        "{}",
        failure.message
    );
    assert_eq!(vault.read("garden.md").unwrap(), b"saved meanwhile\n");
    assert_eq!(vault.read("art/seed.png").unwrap(), IMAGE);
}

#[test]
fn a_file_edited_after_a_crash_stops_the_recovery() {
    let vault = vault();
    set_crash_at(Some(FaultPoint::BeforeWrite(5)));
    vault.commit(answer(&vault)).expect_err("crashes");
    set_crash_at(None);
    vault.put("garden.md", b"edited after the crash\n");
    let failure = vault.recover().expect_err("refuses");
    assert_eq!(failure.code, "recovery_pending");
    assert!(failure.message.contains("garden.md"), "{failure:?}");
    assert_eq!(vault.read("beds/new.md").unwrap(), b"new bed\n");

    // Once the note is out of the way, the same recovery finishes.
    vault.put("garden.md", b"# Garden\n");
    vault.recover().expect("recovers").expect("rolls back");
    assert_eq!(vault.read("beds/new.md"), None);
    assert_eq!(vault.read("art/seed.png").unwrap(), IMAGE);
}

#[test]
fn a_failed_commit_puts_back_files_and_index() {
    let vault = vault();
    // One of the files to change has a staged version of its own.
    vault.put("garden.md", b"# Garden\nstaged\n");
    vault.git(&["add", "garden.md"]);
    vault.put("garden.md", b"# Garden\n");
    vault.hook("pre-commit", "echo no commits today >&2; exit 1");
    let before = vault.state();
    let failure = vault.commit(answer(&vault)).expect_err("the hook refuses");
    assert_eq!(failure.code, "verify_failed");
    assert!(failure.message.contains("no commits today"), "{failure:?}");
    assert_eq!(vault.state(), before);
    assert_eq!(vault.git(&["ls-files", "_conflicts"]), "");
    assert_eq!(vault.intents(), 0);
}

#[test]
fn a_commit_that_reports_an_error_still_counts() {
    let vault = vault();
    // Git commits, and then reading the new commit back fails once.
    let bin = vault._temp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let real = String::from_utf8(
        std::process::Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let shim = bin.join("git");
    fs::write(
        &shim,
        format!(
            "#!/bin/sh\n{} \"$@\"\ncode=$?\n\
             for arg; do [ \"$arg\" = commit ] && exit 1; done\nexit $code\n",
            real.trim()
        ),
    )
    .unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let env = vec![(
        "PATH".into(),
        format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()).into(),
    )];
    let sha = commit_locked(&vault.root, &env, "test: answer", answer(&vault))
        .expect("the commit is found");
    assert_answered(&vault, &sha);
}

#[test]
fn paths_that_leave_the_vault_are_refused() {
    let vault = vault();
    let outside = vault._temp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.md"), "secret\n").unwrap();
    std::os::unix::fs::symlink(&outside, vault.root.join("linked")).unwrap();
    std::os::unix::fs::symlink(
        outside.join("secret.md"),
        vault.root.join("alias.md"),
    )
    .unwrap();
    for path in [
        "",
        ".",
        "/etc/passwd",
        "../outside/secret.md",
        "art/../../outside/secret.md",
        "./garden.md",
        "art//seed.png",
        "art/",
        ".git/config",
        ".GIT/hooks/pre-commit",
        "art/.git/config",
        "nul\0.md",
        "linked/secret.md",
        "linked/new.md",
        "alias.md",
        "garden.md/child.md",
        "art",
    ] {
        for before in [None, Some(&b"secret\n"[..])] {
            let failure = vault
                .commit(vec![
                    change("beds/new.md", None, Some(b"new bed\n")),
                    change(path, before, Some(b"changed\n")),
                ])
                .expect_err("refused");
            assert_eq!(failure.code, "unsafe_path", "{path:?}");
        }
    }
    let twice = change("beds/new.md", None, Some(b"new bed\n"));
    let failure = vault.commit(vec![twice.clone(), twice]).expect_err("twice");
    assert_eq!(failure.code, "unsafe_path");
    assert_eq!(fs::read(outside.join("secret.md")).unwrap(), b"secret\n");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    assert_eq!(vault.read("beds/new.md"), None);
    assert_eq!(vault.intents(), 0);
}

#[test]
fn a_link_planted_during_the_write_is_not_followed() {
    let vault = vault();
    let outside = vault._temp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("seed.png"), IMAGE).unwrap();
    let art = vault.root.join("art");
    let target = outside.clone();
    set_meanwhile(FaultPoint::BeforeWrite(1), move || {
        fs::rename(&art, art.with_file_name("moved")).unwrap();
        std::os::unix::fs::symlink(&target, &art).unwrap();
    });
    let failure = vault.commit(answer(&vault)).expect_err("refused");
    set_crash_at(None);
    assert_eq!(failure.code, "unsafe_path");
    assert_eq!(fs::read(outside.join("seed.png")).unwrap(), IMAGE);
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    assert_eq!(vault.read("garden.md").unwrap(), b"# Garden\n");
}

#[test]
fn a_link_planted_after_a_crash_is_not_followed() {
    let vault = vault();
    set_crash_at(Some(FaultPoint::BeforeWrite(2)));
    vault.commit(answer(&vault)).expect_err("crashes");
    set_crash_at(None);
    let outside = vault._temp.path().join("outside.png");
    fs::write(&outside, NEW_IMAGE).unwrap();
    let image = vault.root.join("art/seed.png");
    fs::remove_file(&image).unwrap();
    std::os::unix::fs::symlink(&outside, &image).unwrap();
    let failure = vault.recover().expect_err("refuses");
    assert_eq!(failure.code, "recovery_pending");
    assert!(failure.message.contains("art/seed.png"), "{failure:?}");
    assert_eq!(fs::read(&outside).unwrap(), NEW_IMAGE);
}

#[test]
fn an_unfinished_merge_refuses() {
    let vault = vault();
    let head = vault.git(&["rev-parse", "HEAD"]);
    vault.put(".git/MERGE_HEAD", format!("{head}\n").as_bytes());
    let before = vault.state();
    let failure = vault.commit(answer(&vault)).expect_err("busy");
    assert_eq!(failure.code, "git_busy");
    assert!(failure.message.contains("MERGE_HEAD"), "{failure:?}");
    assert_eq!(vault.state(), before);
}

#[test]
fn files_that_do_not_change_are_checked_but_not_committed() {
    let vault = vault();
    let unchanged = change("dirty.md", Some(b"two\n"), Some(b"two\n"));
    let failure = vault
        .commit(vec![unchanged.clone()])
        .expect_err("no change");
    assert_eq!(failure.code, "verify_failed");

    let mut files = answer(&vault);
    files.push(unchanged);
    files.push(change("absent.md", None, None));
    let sha = vault.commit(files).expect("commits");
    assert_answered(&vault, &sha);

    let failure = vault
        .commit(vec![
            change("dirty.md", Some(b"one\n"), Some(b"one\n")),
            change("beds/two.md", None, Some(b"two\n")),
        ])
        .expect_err("the unchanged file is stale");
    assert_eq!(failure.code, "stale_note");
    assert_eq!(vault.read("beds/two.md"), None);
}

#[test]
fn an_uncommitted_edit_in_a_changed_note_joins_the_commit() {
    let vault = vault();
    let sha = vault
        .commit(vec![change(
            "dirty.md",
            Some(b"two\n"),
            Some(b"two\n- [ ] #task Sow\n"),
        )])
        .expect("commits");
    assert_eq!(
        vault.git(&["show", &format!("{sha}:dirty.md")]),
        "two\n- [ ] #task Sow"
    );
}

#[test]
fn a_rewrite_keeps_the_mode_of_the_file() {
    let vault = vault();
    vault
        .commit(vec![change(
            "old.sh",
            Some(b"echo old\n"),
            Some(b"echo new\n"),
        )])
        .expect("commits");
    let mode = fs::metadata(vault.root.join("old.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755);
    assert!(vault
        .git(&["ls-files", "--stage", "old.sh"])
        .starts_with("100755 "));
}

#[test]
fn appending_closes_a_line_that_was_cut_short() {
    let vault = vault();
    vault.put(JOURNAL, b"{\"event\":\"e-0\"}\n{\"eve");
    let append =
        FileChange::append(&vault.root, JOURNAL, "{\"event\":\"e-1\"}\n")
            .unwrap();
    vault.commit(vec![append]).expect("commits");
    assert_eq!(
        vault.read(JOURNAL).unwrap(),
        b"{\"event\":\"e-0\"}\n{\"eve\n{\"event\":\"e-1\"}\n"
    );
}

#[test]
fn an_agent_cannot_add_a_request() {
    let vault = vault();
    let config = vault._temp.path().join("config.yml");
    fs::write(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n")
        .unwrap();
    let _env = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_TEST_AGENT_NAME", Some(OsStr::new("worker.7"))),
        ("HOSTNAME", Some(OsStr::new("apollo"))),
    ]);
    let before = vault.state();
    let failure = vault
        .commit(vec![change(
            "garden.md",
            Some(b"# Garden\n"),
            Some(b"# Garden\n- [ ] #task Fix #agent_research ^fix\n"),
        )])
        .expect_err("refused");
    assert_eq!(failure.code, "agent_request_refused");
    assert_eq!(vault.state(), before);
}

#[test]
fn an_agent_can_move_a_note_but_not_change_its_instructions() {
    const DEV: &[u8] = b"---\nagent_instructions: One\n---\n# Dev\n";
    const EDITED: &[u8] = b"---\nagent_instructions: Two\n---\n# Dev\n";
    let vault = vault();
    vault.put("dev.md", DEV);
    vault.git(&["add", "dev.md"]);
    vault.git(&["commit", "-qm", "dev", "--", "dev.md"]);
    let config = vault._temp.path().join("config.yml");
    fs::write(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n")
        .unwrap();
    let _env = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_TEST_AGENT_NAME", Some(OsStr::new("worker.7"))),
        ("HOSTNAME", Some(OsStr::new("apollo"))),
    ]);
    let before = vault.state();
    for files in [
        vec![change("dev.md", Some(DEV), Some(EDITED))],
        vec![change("dev.md", Some(DEV), None)],
        vec![change("copy.md", None, Some(DEV))],
        vec![
            change("dev.md", Some(DEV), None),
            change("done/dev.md", None, Some(EDITED)),
        ],
    ] {
        let failure = vault.commit(files).expect_err("refused");
        assert_eq!(failure.code, "agent_request_refused");
        assert!(!failure.message.contains("One"), "{}", failure.message);
        assert_eq!(vault.state(), before);
    }
    vault
        .commit(vec![
            change("dev.md", Some(DEV), None),
            change("done/dev.md", None, Some(DEV)),
        ])
        .expect("a move keeps the instructions");
    assert_eq!(vault.read("dev.md"), None);
    assert_eq!(vault.read("done/dev.md").unwrap(), DEV);
}

#[test]
fn an_intent_of_an_older_bob_is_still_recovered() {
    let vault = vault();
    // Write a current intent, then strip what version 1 did not have.
    set_crash_at(Some(FaultPoint::BeforeWrite(3)));
    let mut files = answer(&vault);
    files.truncate(3);
    vault.commit(files).expect_err("crashes");
    set_crash_at(None);
    let root = vault._temp.path().join("state/bob-cli/vault-rewrite");
    let run = fs::read_dir(root)
        .and_then(|mut dirs| fs::read_dir(dirs.next().unwrap()?.path()))
        .and_then(|mut dirs| Ok(dirs.next().unwrap()?.path()))
        .unwrap();
    let manifest = run.join("intent.json");
    let mut intent: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    intent["schema_version"] = 1.into();
    for key in ["exact", "index"] {
        assert!(intent.as_object_mut().unwrap().remove(key).is_some());
    }
    for (index, file) in intent["files"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        file.as_object_mut().unwrap().remove("mode");
        fs::remove_file(run.join(format!("{index:04}.after"))).unwrap();
    }
    fs::write(&manifest, intent.to_string()).unwrap();

    vault.recover().expect("recovers").expect("rolls back");
    assert_eq!(vault.read("garden.md").unwrap(), b"# Garden\n");
    assert_eq!(vault.read("art/seed.png").unwrap(), IMAGE);
    assert_eq!(vault.read("beds/new.md"), None);
}
