//! CLI coverage for task-move command routing, dry-run isolation, and writes.

use std::{
    fs,
    fs::OpenOptions,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use fs2::FileExt;

use crate::support::*;

fn configured_move(temp: &TempDir, vault: &Path, args: &[&str]) -> Command {
    let home = temp.path().join("home");
    fs::create_dir_all(&home).expect("create isolated home");
    let mut command = bob_command();
    command
        .args(["task", "move"])
        .args(args)
        .env("BOB_DIR", vault)
        .env("HOME", home)
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .env("NO_COLOR", "1");
    command
}

fn basic_vault(temp: &TempDir) -> PathBuf {
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Move this task [id:: source__move-me] [fresh:: 2026-10-01] [keeps:: 2] [unblocked:: 2026-10-02] ^move-me\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    write_file(
        &vault.join("2026/20261019.md"),
        "## Pomodoros\n- [ ] ()\n  - [[source#^move-me|task]]\n",
    );
    write_file(
        &vault.join("ref/design.md"),
        "Related: [[source#^move-me|design]].\n",
    );
    vault
}

fn run_json(temp: &TempDir, vault: &Path, args: &[&str]) -> Output {
    configured_move(temp, vault, args)
        .output()
        .unwrap_or_else(|error| panic!("run bob task move {args:?}: {error}"))
}

fn parse_json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!("parse command JSON: {error}\n{}", format_output(output))
    })
}

fn assert_exit(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        format_output(output)
    );
}

#[test]
fn help_lists_sorted_options_and_short_aliases() {
    let output = bob_command()
        .args(["task", "move", "--help"])
        .output()
        .expect("run bob task move --help");
    assert_success(&output);
    let help = stdout(&output);
    let expected = [
        "-b, --block",
        "-d, --dry-run",
        "-f, --format",
        "-h, --help",
        "-m, --match",
        "-o, --offline",
        "-r, --retry-timeout",
    ];
    let mut previous = 0;
    for option in expected {
        let position = help
            .find(option)
            .unwrap_or_else(|| panic!("missing {option}:\n{help}"));
        assert!(position >= previous, "options are out of order:\n{help}");
        previous = position;
    }
    assert!(help.contains("<SOURCE> <DEST>"), "{help}");
    assert!(help.contains("literal text"), "{help}");
}

#[test]
fn dry_run_works_while_lock_is_held_and_writes_no_state_or_notes() {
    let temp = TempDir::new("bob-task-move-dry-run");
    let vault = basic_vault(&temp);
    let source_before = fs::read(vault.join("source.md")).expect("read source");
    let dest_before =
        fs::read(vault.join("dest.md")).expect("read destination");
    let lock_path = temp.path().join("bob_sync.lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(&lock_path)
        .expect("open held lock file");
    lock.lock_exclusive().expect("hold maintenance lock");

    let output = run_json(
        &temp,
        &vault,
        &["--dry-run", "-f", "json", "source", "dest", "-b", "move-me"],
    );
    FileExt::unlock(&lock).expect("release maintenance lock");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["ok"], true);
    assert_eq!(json["dry_run"], true);
    assert_eq!(json["moves"].as_array().unwrap().len(), 1);
    assert_eq!(json["moves"][0]["title"], "Move this task");
    assert_eq!(json["git"]["mode"], "dry_run");
    assert!(json["git"]["pre_sync"].is_null());
    assert!(json["git"]["commit"].is_null());
    assert!(json["git"]["post_sync"].is_null());
    assert!(json["applied_paths"].as_array().unwrap().is_empty());
    assert_eq!(
        fs::read(vault.join("source.md")).expect("read source after"),
        source_before
    );
    assert_eq!(
        fs::read(vault.join("dest.md")).expect("read destination after"),
        dest_before
    );
    assert!(
        !temp.path().join("state").exists(),
        "dry run created state home"
    );
    assert!(
        !temp.path().join("vault-sync.json").exists(),
        "dry run wrote sync state"
    );
    assert_eq!(fs::metadata(&lock_path).expect("lock metadata").len(), 0);
    assert!(stderr(&output).is_empty(), "{}", format_output(&output));
}

#[test]
fn dry_run_reports_operational_plan_errors_as_json() {
    let temp = TempDir::new("bob-task-move-plan-error");
    let vault = basic_vault(&temp);
    let output = run_json(
        &temp,
        &vault,
        &["--dry-run", "-f", "json", "source", "dest", "-b", "missing"],
    );
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["dry_run"], true);
    assert_eq!(json["error"]["stage"], "plan");
    assert!(json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("matched no movable task"));
}

#[test]
fn live_zero_budget_refuses_a_held_lock_before_writing() {
    let temp = TempDir::new("bob-task-move-held-lock");
    let vault = basic_vault(&temp);
    let source_before = fs::read(vault.join("source.md")).expect("read source");
    let lock_path = temp.path().join("bob_sync.lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(&lock_path)
        .expect("open held lock file");
    lock.lock_exclusive().expect("hold maintenance lock");
    let output = run_json(
        &temp,
        &vault,
        &["-r", "0", "-f", "json", "source", "dest", "-b", "move-me"],
    );
    FileExt::unlock(&lock).expect("release maintenance lock");
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["error"]["stage"], "lock");
    assert_eq!(
        fs::read(vault.join("source.md")).expect("read source after"),
        source_before
    );
    assert!(!fs::read_to_string(vault.join("dest.md"))
        .unwrap()
        .contains("Move this task"));
}

#[test]
fn pre_sync_failure_does_not_write_move_data() {
    let temp = TempDir::new("bob-task-move-pre-sync-failure");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Move this task ^move-me\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    git_in(&vault, ["add", "source.md", "dest.md"]);
    git_in(&vault, ["commit", "-q", "-m", "pre-sync fixture"]);
    let source_before = fs::read(vault.join("source.md")).expect("read source");
    let invalid_state_path = temp.path().join("state-is-a-directory");
    fs::create_dir_all(&invalid_state_path)
        .expect("create invalid state destination");

    let output = configured_move(
        &temp,
        &vault,
        &["-f", "json", "source", "dest", "-b", "move-me"],
    )
    .env("BOB_VAULT_SYNC_STATE_FILE", &invalid_state_path)
    .output()
    .expect("run pre-sync failure case");
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["error"]["stage"], "pre_sync");
    assert_eq!(json["git"]["pre_sync"]["ok"], false);
    assert!(json["git"]["commit"].is_null());
    assert!(json["git"]["post_sync"].is_null());
    assert_eq!(
        fs::read(vault.join("source.md")).expect("read source after"),
        source_before
    );
    assert!(!fs::read_to_string(vault.join("dest.md"))
        .unwrap()
        .contains("Move this task"));
}

#[test]
fn offline_git_move_commits_only_repaired_paths_and_preserves_task_state() {
    let temp = TempDir::new("bob-task-move-offline");
    let (vault, remote, _peer) = init_vault_sync_pair(&temp);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Move this task [id:: source__move-me] [fresh:: 2026-10-01] [keeps:: 2] [unblocked:: 2026-10-02] ^move-me\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Existing destination block ^move-me\n\nSee its local link [[#^move-me]].\n",
    );
    write_file(
        &vault.join("2026/20261019.md"),
        "## Pomodoros\n- [ ] ()\n  - [[source#^move-me|task]]\n",
    );
    write_file(
        &vault.join("ref/design.md"),
        "Related: [[source#^move-me|design]].\n",
    );
    write_file(
        &vault.join("dependent.md"),
        "- [ ] #task Needs moved task [dependsOn:: source__move-me] ^dependent\n  - ⛓️ **DEPENDS ON:** [[source#^move-me]]\n",
    );
    git_in(
        &vault,
        [
            "add",
            "source.md",
            "dest.md",
            "2026/20261019.md",
            "ref/design.md",
            "dependent.md",
        ],
    );
    git_in(&vault, ["commit", "-q", "-m", "move fixture"]);
    let remote_before = git([
        "--git-dir",
        path_str(&remote),
        "rev-parse",
        "refs/heads/master",
    ]);
    write_file(&vault.join("unrelated-staged.md"), "keep this staged\n");
    write_file(&vault.join("unrelated-dirty.md"), "leave me dirty\n");
    git_in(&vault, ["add", "unrelated-staged.md"]);

    let output = run_json(
        &temp,
        &vault,
        &["-o", "-f", "json", "source", "dest", "-b", "move-me"],
    );
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ok"], true, "{}", format_output(&output));
    assert_eq!(json["dry_run"], false);
    assert_eq!(json["git"]["mode"], "offline");
    assert!(json["git"]["pre_sync"].is_null());
    assert!(json["git"]["post_sync"].is_null());
    assert!(json["git"]["commit"]["sha"].as_str().is_some());
    assert_eq!(
        json["git"]["commit"]["subject"],
        "bob task move source.md -> dest.md (1 task)"
    );
    let paths = json["git"]["commit"]["paths"].as_array().unwrap();
    for path in [
        "dest.md",
        "2026/20261019.md",
        "dependent.md",
        "ref/design.md",
        "source.md",
    ] {
        assert!(
            paths.iter().any(|value| value == path),
            "missing {path}: {paths:?}"
        );
    }
    assert_eq!(
        paths.first().and_then(|value| value.as_str()),
        Some("dest.md")
    );
    assert_eq!(
        paths.last().and_then(|value| value.as_str()),
        Some("source.md")
    );
    assert!(!fs::read_to_string(vault.join("source.md"))
        .unwrap()
        .contains("Move this task"));
    let dest =
        fs::read_to_string(vault.join("dest.md")).expect("read destination");
    assert!(dest.contains("[id:: dest__move-me-1]"), "{dest}");
    assert!(dest.contains("^move-me-1"), "{dest}");
    assert!(
        dest.contains("[[#^move-me]]"),
        "destination-local link changed: {dest}"
    );
    for preserved in [
        "[fresh:: 2026-10-01]",
        "[keeps:: 2]",
        "[unblocked:: 2026-10-02]",
    ] {
        assert!(
            dest.contains(preserved),
            "missing preserved field {preserved}: {dest}"
        );
    }
    assert!(fs::read_to_string(vault.join("dependent.md"))
        .unwrap()
        .contains("[dependsOn:: dest__move-me-1]"));
    assert!(fs::read_to_string(vault.join("dependent.md"))
        .unwrap()
        .contains("[[dest#^move-me-1]]"));
    assert!(fs::read_to_string(vault.join("ref/design.md"))
        .unwrap()
        .contains("[[dest#^move-me-1|design]]"));
    assert!(fs::read_to_string(vault.join("2026/20261019.md"))
        .unwrap()
        .contains("[[dest#^move-me-1|task]]"));
    assert!(fs::read_to_string(vault.join("unrelated-dirty.md"))
        .unwrap()
        .contains("leave me dirty"));
    assert!(fs::read_to_string(vault.join("unrelated-staged.md"))
        .unwrap()
        .contains("keep this staged"));
    let status = git_in(&vault, ["status", "--short"]);
    assert!(
        stdout(&status).contains("A  unrelated-staged.md")
            && stdout(&status).contains("?? unrelated-dirty.md"),
        "{}",
        stdout(&status)
    );
    let subject = git_in(&vault, ["log", "-1", "--format=%s"]);
    assert_eq!(
        stdout(&subject).trim(),
        "bob task move source.md -> dest.md (1 task)"
    );
    let remote_after = git([
        "--git-dir",
        path_str(&remote),
        "rev-parse",
        "refs/heads/master",
    ]);
    assert_eq!(
        stdout(&remote_after),
        stdout(&remote_before),
        "offline move pushed to remote"
    );
}

#[test]
fn non_git_live_move_writes_and_reports_null_git_stages() {
    let temp = TempDir::new("bob-task-move-non-git");
    let vault = basic_vault(&temp);
    let output = run_json(
        &temp,
        &vault,
        &["-f", "json", "source", "dest", "-b", "move-me"],
    );
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ok"], true, "{}", format_output(&output));
    assert_eq!(json["git"]["mode"], "not_a_worktree");
    assert!(json["git"]["pre_sync"].is_null());
    assert!(json["git"]["commit"].is_null());
    assert!(json["git"]["post_sync"].is_null());
    assert!(json["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning
            .as_str()
            .unwrap()
            .contains("not a git worktree")));
    assert!(fs::read_to_string(vault.join("dest.md"))
        .unwrap()
        .contains("Move this task"));
    assert!(!fs::read_to_string(vault.join("source.md"))
        .unwrap()
        .contains("Move this task"));
    assert!(
        stderr(&output).contains("warning:"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn post_sync_failure_keeps_the_scoped_local_commit_and_reports_failure() {
    let temp = TempDir::new("bob-task-move-post-sync-failure");
    let (vault, remote, _peer) = init_vault_sync_pair(&temp);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Move this task ^move-me\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    git_in(&vault, ["add", "source.md", "dest.md"]);
    git_in(&vault, ["commit", "-q", "-m", "post-sync fixture"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    let hook = remote.join("hooks/pre-receive");
    // Fork-safe scratch-then-copy writer: git executes this hook while
    // other test threads fork, so an in-place write can fail the hook exec
    // with ETXTBSY (bead `bob-cli-5l`).
    write_executable(&hook, "#!/bin/sh\nexit 1\n");

    let output = run_json(
        &temp,
        &vault,
        &["-f", "json", "source", "dest", "-b", "move-me"],
    );
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["stage"], "post_sync");
    assert_eq!(json["git"]["post_sync"]["ok"], false);
    assert!(json["git"]["commit"]["sha"].as_str().is_some());
    assert!(fs::read_to_string(vault.join("dest.md"))
        .unwrap()
        .contains("Move this task"));
    assert!(!fs::read_to_string(vault.join("source.md"))
        .unwrap()
        .contains("Move this task"));
}

#[test]
fn mixed_selectors_dedup_and_keep_source_order() {
    let temp = TempDir::new("bob-task-move-mixed-selectors");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Alpha ^a\n- [ ] #task Bravo ^b\n- [ ] #task Charlie ^c\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    let output = run_json(
        &temp,
        &vault,
        &[
            "-f", "json", "source", "dest", "-b", "c", "-m", "Alpha", "-b",
            "a", "-b", "b",
        ],
    );
    assert_success(&output);
    let json = parse_json(&output);
    let titles: Vec<&str> = json["moves"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Alpha", "Bravo", "Charlie"]);
    let dest =
        fs::read_to_string(vault.join("dest.md")).expect("read destination");
    let alpha = dest.find("Alpha").expect("alpha");
    let bravo = dest.find("Bravo").expect("bravo");
    let charlie = dest.find("Charlie").expect("charlie");
    assert!(alpha < bravo && bravo < charlie, "{dest}");
}

#[test]
fn git_dry_run_changes_no_notes_or_git_state() {
    let temp = TempDir::new("bob-task-move-git-dry-run");
    let (vault, remote, _peer) = init_vault_sync_pair(&temp);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Move this task ^move-me\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    git_in(&vault, ["add", "source.md", "dest.md"]);
    git_in(&vault, ["commit", "-q", "-m", "dry-run fixture"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    let head_before = stdout(&git_in(&vault, ["rev-parse", "HEAD"]));
    let status_before = stdout(&git_in(&vault, ["status", "--porcelain"]));
    let remote_before = git([
        "--git-dir",
        path_str(&remote),
        "rev-parse",
        "refs/heads/master",
    ]);
    let source_before = fs::read(vault.join("source.md")).expect("read source");
    let dest_before = fs::read(vault.join("dest.md")).expect("read dest");

    let output = run_json(
        &temp,
        &vault,
        &["--dry-run", "-f", "json", "source", "dest", "-b", "move-me"],
    );
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ok"], true);
    assert_eq!(json["dry_run"], true);
    assert_eq!(json["git"]["mode"], "dry_run");
    assert!(json["git"]["pre_sync"].is_null());
    assert!(json["git"]["commit"].is_null());
    assert!(json["git"]["post_sync"].is_null());
    assert_eq!(
        fs::read(vault.join("source.md")).expect("read source after"),
        source_before
    );
    assert_eq!(
        fs::read(vault.join("dest.md")).expect("read dest after"),
        dest_before
    );
    assert_eq!(stdout(&git_in(&vault, ["rev-parse", "HEAD"])), head_before);
    assert_eq!(
        stdout(&git_in(&vault, ["status", "--porcelain"])),
        status_before
    );
    let remote_after = git([
        "--git-dir",
        path_str(&remote),
        "rev-parse",
        "refs/heads/master",
    ]);
    assert_eq!(stdout(&remote_after), stdout(&remote_before));
}

#[test]
fn identity_refusals_write_nothing() {
    let temp = TempDir::new("bob-task-move-identity-refusals");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Anchored [id:: source__x] ^x\n",
    );
    write_file(
        &vault.join("dest space.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    let source_before = fs::read(vault.join("source.md")).expect("read source");
    let dest_before = fs::read(vault.join("dest space.md")).expect("read dest");
    let output = run_json(
        &temp,
        &vault,
        &["-f", "json", "source", "dest space", "-b", "x"],
    );
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["stage"], "plan");
    assert!(json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("cannot encode identity"));
    assert_eq!(
        fs::read(vault.join("source.md")).expect("read source after"),
        source_before
    );
    assert_eq!(
        fs::read(vault.join("dest space.md")).expect("read dest after"),
        dest_before
    );

    let collision = temp.path().join("collision");
    write_file(
        &collision.join("a/b.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Nested [id:: a__b__x] ^x\n",
    );
    write_file(
        &collision.join("a__b.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Flat [id:: a__b__x] ^x\n",
    );
    write_file(
        &collision.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    let nested_before =
        fs::read(collision.join("a/b.md")).expect("read nested");
    let output =
        run_json(&temp, &collision, &["-f", "json", "a/b", "dest", "-b", "x"]);
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["error"]["stage"], "plan");
    assert!(json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("encoded identity"));
    assert_eq!(
        fs::read(collision.join("a/b.md")).expect("read nested after"),
        nested_before
    );

    let stale = temp.path().join("stale");
    write_file(
        &stale.join("src.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Nested [id:: src__a] [id:: stale] ^a\n",
    );
    write_file(
        &stale.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    let src_before = fs::read(stale.join("src.md")).expect("read src");
    let output =
        run_json(&temp, &stale, &["-f", "json", "src", "dest", "-b", "a"]);
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["error"]["stage"], "plan");
    assert!(json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("non-canonical"));
    assert_eq!(
        fs::read(stale.join("src.md")).expect("read src after"),
        src_before
    );
}

#[test]
fn ordinary_commit_failure_keeps_the_write_without_post_sync() {
    let temp = TempDir::new("bob-task-move-commit-failure");
    let (vault, remote, _peer) = init_vault_sync_pair(&temp);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Move this task ^move-me\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    git_in(&vault, ["add", "source.md", "dest.md"]);
    git_in(&vault, ["commit", "-q", "-m", "commit-failure fixture"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    let hook = vault.join(".git/hooks/commit-msg");
    // Fork-safe scratch-then-copy writer: git executes this hook while
    // other test threads fork, so an in-place write can fail the hook exec
    // with ETXTBSY (bead `bob-cli-5l`).
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    let remote_before = git([
        "--git-dir",
        path_str(&remote),
        "rev-parse",
        "refs/heads/master",
    ]);

    let output = run_json(
        &temp,
        &vault,
        &["-o", "-f", "json", "source", "dest", "-b", "move-me"],
    );
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["stage"], "commit");
    assert!(json["git"]["commit"].is_null());
    assert!(json["git"]["post_sync"].is_null());
    assert!(fs::read_to_string(vault.join("dest.md"))
        .unwrap()
        .contains("Move this task"));
    assert!(!fs::read_to_string(vault.join("source.md"))
        .unwrap()
        .contains("Move this task"));
    let subject = git_in(&vault, ["log", "-1", "--format=%s"]);
    assert_eq!(stdout(&subject).trim(), "commit-failure fixture");
    let remote_after = git([
        "--git-dir",
        path_str(&remote),
        "rev-parse",
        "refs/heads/master",
    ]);
    assert_eq!(stdout(&remote_after), stdout(&remote_before));
}

#[test]
fn pre_sync_uses_the_peer_snapshot_and_commits_pending_local_edits() {
    let temp = TempDir::new("bob-task-move-pre-sync-peer");
    let (vault, remote, peer) = init_vault_sync_pair(&temp);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Move this task ^move-me\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    write_file(
        &vault.join("2026/20261019.md"),
        "## Pomodoros\n- [ ] ()\n  - [[source#^move-me|task]]\n",
    );
    git_in(&vault, ["add", "source.md", "dest.md", "2026/20261019.md"]);
    git_in(&vault, ["commit", "-q", "-m", "pre-sync fixture"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    git_in(&peer, ["pull", "-q", "--ff-only", "origin", "master"]);

    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\nlocal dest note\n",
    );
    write_file(
        &peer.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Peer retitled task ^move-me\n",
    );
    git_in(&peer, ["add", "source.md"]);
    git_in(&peer, ["commit", "-q", "-m", "peer retitle"]);
    git_in(&peer, ["push", "-q", "origin", "master"]);

    let output = run_json(
        &temp,
        &vault,
        &["-f", "json", "source", "dest", "-b", "move-me"],
    );
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ok"], true, "{}", format_output(&output));
    assert_eq!(json["git"]["mode"], "sync");
    assert_eq!(json["git"]["pre_sync"]["ok"], true);
    assert!(json["git"]["pre_sync"]["files_committed"].as_u64().unwrap() >= 1);
    assert_eq!(
        json["git"]["commit"]["subject"],
        "bob task move source.md -> dest.md (1 task)"
    );
    assert_eq!(json["git"]["post_sync"]["ok"], true);
    assert_eq!(json["git"]["post_sync"]["pushed"], true);
    assert!(json["git"]["post_sync"]["conflicts"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(json["moves"][0]["title"], "Peer retitled task");
    let dest =
        fs::read_to_string(vault.join("dest.md")).expect("read destination");
    assert!(dest.contains("Peer retitled task"), "{dest}");
    assert!(dest.contains("local dest note"), "{dest}");
    let log = stdout(&git_in(&vault, ["log", "--format=%s"]));
    assert!(
        log.contains("bob task move source.md -> dest.md (1 task)"),
        "{log}"
    );
    assert!(
        log.lines()
            .any(|line| line != "bob task move source.md -> dest.md (1 task)"
                && line != "pre-sync fixture"
                && line != "initial vault"),
        "missing separate pre-sync commit:\n{log}"
    );
    let remote_head = git([
        "--git-dir",
        path_str(&remote),
        "rev-parse",
        "refs/heads/master",
    ]);
    assert_eq!(
        stdout(&remote_head),
        stdout(&git_in(&vault, ["rev-parse", "HEAD"]))
    );
}

#[test]
fn post_sync_conflict_keeps_the_local_commit_and_reports_remote_wins() {
    let temp = TempDir::new("bob-task-move-post-sync-conflict");
    let (vault, _remote, peer) = init_vault_sync_pair(&temp);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Move this task ^move-me\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\nSee [[source#^move-me]].\n",
    );
    git_in(&vault, ["add", "source.md", "dest.md"]);
    git_in(&vault, ["commit", "-q", "-m", "conflict fixture"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    git_in(&peer, ["pull", "-q", "--ff-only", "origin", "master"]);
    git_in(
        &vault,
        [
            "config",
            "core.hooksPath",
            path_str(&vault.join(".git/hooks")),
        ],
    );

    let hook = vault.join(".git/hooks/post-commit");
    // Fork-safe scratch-then-copy writer: git executes this hook while
    // other test threads fork, so an in-place write can fail the hook exec
    // with ETXTBSY (bead `bob-cli-5l`).
    write_executable(
        &hook,
        &format!(
            concat!(
                "#!/bin/sh\n",
                "unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX\n",
                "rm -f \"{hook}\"\n",
                "printf '%s\\n' '---' 'type: [[area]]' '---' '' '## Tasks' '' 'See [[source#^move-me|peer]].' > \"{peer}/dest.md\"\n",
                "git -C \"{peer}\" add dest.md\n",
                "git -C \"{peer}\" commit -q -m \"peer conflicting dest\"\n",
                "git -C \"{peer}\" push -q origin master\n",
                "exit 0\n",
            ),
            hook = path_str(&hook),
            peer = path_str(&peer),
        ),
    );

    let output = run_json(
        &temp,
        &vault,
        &["-f", "json", "source", "dest", "-b", "move-me"],
    );
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["ok"], false, "{}", format_output(&output));
    assert_eq!(json["error"]["stage"], "post_sync");
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("conflict"),
        "{}",
        json["error"]
    );
    assert!(!json["git"]["post_sync"]["conflicts"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(json["git"]["commit"]["sha"].as_str().is_some());
    assert!(
        vault.join("_conflicts").is_dir(),
        "expected _conflicts/ copy"
    );
    let dest =
        fs::read_to_string(vault.join("dest.md")).expect("read destination");
    assert!(
        dest.contains("peer"),
        "remote copy should win in place:\n{dest}"
    );
    let log = stdout(&git_in(&vault, ["log", "--format=%s"]));
    assert_eq!(
        log.lines()
            .filter(|line| line.contains("bob task move "))
            .count(),
        1,
        "local commit must stand:\n{log}"
    );
}

#[test]
fn co_move_then_reconcile_keeps_canonical_identities() {
    let temp = TempDir::new("bob-task-move-co-move-reconcile");
    let vault = temp.path().join("vault");
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("source.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Parent [id:: source__move-me] [fresh:: 2026-10-01] [keeps:: 2] [unblocked:: 2026-10-02] ^move-me\n  - ⛓️ **DEPENDS ON:** [[#^child]]\n  - [ ] #task Child [id:: source__child] ^child\n- [ ] #task Other [dependsOn:: source__move-me, source__child] ^other\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Existing destination block ^move-me\n",
    );
    write_file(
        &vault.join("2026/20261019.md"),
        "## Pomodoros\n- [ ] ()\n  - [[source#^move-me|task]]\n",
    );
    let output = run_json(
        &temp,
        &vault,
        &["-f", "json", "source", "dest", "-b", "move-me"],
    );
    assert_success(&output);
    let dest =
        fs::read_to_string(vault.join("dest.md")).expect("read destination");
    assert!(dest.contains("[id:: dest__move-me-1]"), "{dest}");
    assert!(dest.contains("[id:: dest__child]"), "{dest}");
    assert!(dest.contains("[fresh:: 2026-10-01]"), "{dest}");
    assert!(dest.contains("[keeps:: 2]"), "{dest}");
    assert!(dest.contains("[unblocked:: 2026-10-02]"), "{dest}");
    assert!(dest.contains("[[#^child]]"), "{dest}");
    let source =
        fs::read_to_string(vault.join("source.md")).expect("read source");
    assert!(
        source.contains("[dependsOn:: dest__move-me-1, dest__child]"),
        "{source}"
    );
    assert!(fs::read_to_string(vault.join("2026/20261019.md"))
        .unwrap()
        .contains("[[dest#^move-me-1|task]]"));

    let daily = vault.join("2026/20261019.md");
    let reconciled = bob_command()
        .args(["task", "reconcile", "-r", "0"])
        .arg("--bob-dir")
        .arg(&vault)
        .env("BOB_DAY_FILE", &daily)
        .env("BOB_NOW", "2026-10-19")
        .env("HOME", temp.path().join("home"))
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob task reconcile after move");
    assert_success(&reconciled);
    let dest =
        fs::read_to_string(vault.join("dest.md")).expect("read dest after");
    assert!(dest.contains("^move-me-1"), "{dest}");
    assert!(dest.contains("[id:: dest__child]"), "{dest}");
    assert!(dest.contains("[fresh:: 2026-10-01]"), "{dest}");
    assert!(dest.contains("[keeps:: 2]"), "{dest}");
    let source =
        fs::read_to_string(vault.join("source.md")).expect("read source after");
    assert!(
        source.contains("dest__move-me-1")
            || source.contains("[[dest#^move-me-1]]"),
        "{source}"
    );
}

#[test]
fn move_without_field_relocates_live_link_to_new_inherited_type() {
    // gesture-retype: moving a field-less task to a note with a different
    // inherited type relocates its live link via D8; an explicit field
    // keeps its type and leaves the ledger alone.
    let temp = TempDir::new("bob-task-move-retype");
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        "plan:\n  default_type: CHORE\ntypes:\n  BUILD: yellow\n  FIX: blue\n  CHORE: yellow\n",
    );
    write_file(
        &vault.join("areas/dev.md"),
        "---\ntype: [[area]]\ntask_type: BUILD\n---\n# Dev\n## Tasks\n- [ ] #task Dev task ^dev1\n",
    );
    write_file(
        &vault.join("areas/ops.md"),
        "---\ntype: [[area]]\ntask_type: CHORE\n---\n# Ops\n## Tasks\n",
    );
    let day = vault.join("2026/20261030.md");
    write_file(
        &day,
        "# 2026-10-30\n## Pomodoros\n- [ ] () — BUILD\n  - [[dev#^dev1]]\n- [ ] () — MEET\n",
    );
    let output = configured_move(
        &temp,
        &vault,
        &["-f", "json", "dev", "ops", "-b", "dev1"],
    )
    .env("BOB_CONFIG_FILE", &config)
    .env("BOB_DAY_FILE", &day)
    .env("BOB_NOW", "2026-10-30 12:00:00")
    .output()
    .expect("run task move");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ok"], true, "{}", format_output(&output));
    let relocated = json["relocated"].as_array().expect("relocated array");
    assert_eq!(relocated.len(), 1, "{json}");
    assert_eq!(relocated[0]["block_id"], "dev1");
    assert_eq!(relocated[0]["to"], "CHORE");
    assert_eq!(relocated[0]["type"], "CHORE");
    let day_after = fs::read_to_string(&day).expect("read day");
    assert!(day_after.contains("— CHORE"), "{day_after}");
    assert!(
        !day_after.contains("— BUILD\n  - [[dev#^dev1]]"),
        "{day_after}"
    );
    let ops = fs::read_to_string(vault.join("areas/ops.md")).expect("read ops");
    assert!(ops.contains("^dev1"), "{ops}");
    // Explicit field keeps its type: no relocation.
    let temp2 = TempDir::new("bob-task-move-field-keeps");
    let vault2 = temp2.path().join("vault");
    let config2 = temp2.path().join("config.yml");
    write_file(
        &config2,
        "plan:\n  default_type: CHORE\ntypes:\n  BUILD: yellow\n  FIX: blue\n  CHORE: yellow\n",
    );
    write_file(
        &vault2.join("areas/dev.md"),
        "---\ntype: [[area]]\ntask_type: BUILD\n---\n# Dev\n## Tasks\n- [ ] #task Fixed task [type:: FIX] ^fix1\n",
    );
    write_file(
        &vault2.join("areas/ops.md"),
        "---\ntype: [[area]]\ntask_type: CHORE\n---\n# Ops\n## Tasks\n",
    );
    let day2 = vault2.join("2026/20261030.md");
    write_file(
        &day2,
        "# 2026-10-30\n## Pomodoros\n- [ ] () — FIX\n  - [[dev#^fix1]]\n",
    );
    let output2 = configured_move(
        &temp2,
        &vault2,
        &["-f", "json", "dev", "ops", "-b", "fix1"],
    )
    .env("BOB_CONFIG_FILE", &config2)
    .env("BOB_DAY_FILE", &day2)
    .env("BOB_NOW", "2026-10-30 12:00:00")
    .output()
    .expect("run task move explicit");
    assert_success(&output2);
    let json2 = parse_json(&output2);
    assert_eq!(json2["ok"], true, "{}", format_output(&output2));
    assert_eq!(
        json2["relocated"].as_array().map(Vec::len),
        Some(0),
        "{json2}"
    );
    let day2_after = fs::read_to_string(&day2).expect("read day2");
    assert!(day2_after.contains("— FIX"), "{day2_after}");
}

#[test]
fn move_json_reports_landing_line_section_and_status() {
    let temp = TempDir::new("bob-task-move-landing");
    let vault = basic_vault(&temp);
    crate::support::write_toggle_task_settings(&vault);
    let output = run_json(
        &temp,
        &vault,
        &["-o", "-f", "json", "source", "dest", "-b", "move-me"],
    );
    assert_exit(&output, 0);
    let json = parse_json(&output);
    let movement = &json["moves"][0];
    assert!(
        movement["destination_line"].as_u64().unwrap_or(0) > 0,
        "{json}"
    );
    assert_eq!(movement["destination_section"], "Tasks");
    assert!(movement["status_symbol"].is_string(), "{movement}");
    assert!(movement["status_name"].is_string(), "{movement}");
    assert_eq!(movement["title"], "Move this task");
}

/// `bob task restore -r` strips a stamped close's `[closed_at::]` minute
/// with the close date it removes, end to end; a plain restore brings the
/// task back closed with both.
#[test]
fn restore_reopen_strips_the_close_minute_end_to_end() {
    let temp = TempDir::new("bob-task-restore-closed-at");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("work.md"),
        "---\ntype: [[area]]\ndone_tasks: \"[[done/work_done]]\"\n---\n## Tasks\n",
    );
    write_file(
        &vault.join("done/work_done.md"),
        concat!(
            "---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n\n",
            "- [x] #task Done thing [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^a\n",
            "- [-] #task Dropped [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14] ^d\n",
            "- [x] #task Kept closed [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^k\n",
        ),
    );
    write_blocked_tasks_settings(&vault);
    let restore = |args: &[&str]| {
        let home = temp.path().join("home");
        fs::create_dir_all(&home).expect("create isolated home");
        bob_command()
            .args(["task", "restore", "-f", "json", "done/work_done"])
            .args(args)
            .env("BOB_DIR", &vault)
            .env("HOME", home)
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                temp.path().join("vault-sync.json"),
            )
            .env("XDG_STATE_HOME", temp.path().join("state"))
            .env("BOB_NOW", "2026-12-15 08:00:00")
            .env("NO_COLOR", "1")
            .output()
            .expect("run bob task restore")
    };
    assert_success(&restore(&["-r", "-b", "a", "-b", "d"]));
    assert_success(&restore(&["-b", "k"]));
    let work = fs::read_to_string(vault.join("work.md")).expect("read work");
    let tasks = work.split_once("## Tasks\n").expect("tasks heading").1;
    assert_eq!(
        tasks.split_once('\n').expect("stats strip").1,
        "\n- [ ] #task Done thing ^a\n\
         - [ ] #task Dropped ^d\n\n\
         ### Done & Canceled\n\n\
         - [x] #task Kept closed [closed_at:: 2026-12-14T19:42] \
         [completion:: 2026-12-14] ^k\n",
        "{work}"
    );
    assert_eq!(
        task_instant_lints(&vault, "2026-12-15 08:00:00"),
        Vec::<serde_json::Value>::new()
    );
}

/// Agents cannot request agents: `bob task restore -r` of a closed task that
/// carries an `#agent` family tag refuses under an agent signature, dry runs
/// included, even though the tag count does not change. Restoring it closed,
/// or reopening an untagged task, stays allowed.
#[test]
fn restore_reopen_of_a_tagged_task_refuses_for_an_agent() {
    let temp = TempDir::new("bob-task-restore-agent-tag");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("work.md"),
        "---\ntype: [[area]]\ndone_tasks: \"[[done/work_done]]\"\n---\n## Tasks\n",
    );
    let archive = concat!(
        "---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n\n",
        "- [x] #task Fix the build #agent [completion:: 2026-12-14] ^a\n",
        "- [x] #task Plain chore [completion:: 2026-12-14] ^p\n",
    );
    write_file(&vault.join("done/work_done.md"), archive);
    write_blocked_tasks_settings(&vault);
    let config = temp.path().join("config.yml");
    write_file(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");
    let restore = |args: &[&str], agent: Option<&str>| {
        let home = temp.path().join("home");
        fs::create_dir_all(&home).expect("create isolated home");
        let mut command = bob_command();
        command
            .args(["task", "restore", "-f", "json", "done/work_done"])
            .args(args)
            .env("BOB_DIR", &vault)
            .env("BOB_CONFIG_FILE", &config)
            .env("HOSTNAME", "apollo")
            .env("HOME", home)
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                temp.path().join("vault-sync.json"),
            )
            .env("XDG_STATE_HOME", temp.path().join("state"))
            .env("BOB_NOW", "2026-12-15 08:00:00")
            .env("NO_COLOR", "1");
        match agent {
            Some(name) => command.env("BOB_TEST_AGENT_NAME", name),
            None => command.env_remove("BOB_TEST_AGENT_NAME"),
        };
        command.output().expect("run bob task restore")
    };

    for args in [&["-n", "-r", "-b", "a"][..], &["-r", "-b", "a"][..]] {
        let output = restore(args, Some("worker.7"));
        assert!(!output.status.success(), "{}", format_output(&output));
        let text = stdout(&output);
        assert!(text.contains("\"agent_request_refused\""), "{text}");
        assert!(
            text.contains(
                "agents cannot request agents — ask Bryan to add `#agent`"
            ),
            "{text}"
        );
        assert_eq!(
            fs::read_to_string(vault.join("done/work_done.md")).unwrap(),
            archive,
            "a refused restore writes nothing"
        );
    }

    // Reopening an untagged task, and restoring the tagged one closed,
    // stay allowed for an agent.
    assert_success(&restore(&["-r", "-b", "p"], Some("worker.7")));
    assert_success(&restore(&["-b", "a"], Some("worker.7")));
    let work = fs::read_to_string(vault.join("work.md")).expect("read work");
    assert!(work.contains("- [ ] #task Plain chore ^p\n"), "{work}");
    assert!(
        work.contains(
            "- [x] #task Fix the build #agent [completion:: 2026-12-14] ^a\n"
        ),
        "{work}"
    );
}

#[test]
fn move_and_restore_preserve_sase_blocks_for_agents() {
    let temp = TempDir::new("bob-task-move-sase-blocks");
    let vault = temp.path().join("vault");
    let work_before = concat!(
        "---\ntype: [[area]]\ndone_tasks: \"[[done/work_done]]\"\n---\n",
        "## Tasks\n",
        "- [ ] #task Relocate recipe ^relocate\n",
        "  ```sase\n",
        "  echo relocate\n",
        "  ```\n",
    );
    let dest_before = "---\ntype: [[area]]\n---\n## Tasks\n";
    let archive_before = concat!(
        "---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n\n",
        "- [x] #task Archived recipe [completion:: 2026-12-14] ^archived\n",
        "  ```sase\n",
        "  echo archived\n",
        "  ```\n",
    );
    write_file(&vault.join("work.md"), work_before);
    write_file(&vault.join("dest.md"), dest_before);
    write_file(&vault.join("done/work_done.md"), archive_before);
    write_blocked_tasks_settings(&vault);
    let config = temp.path().join("config.yml");
    write_file(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n");

    let run = |args: &[&str], agent: Option<&str>| {
        let home = temp.path().join("home");
        fs::create_dir_all(&home).expect("create isolated home");
        let mut command = bob_command();
        command
            .args(args)
            .env("BOB_DIR", &vault)
            .env("BOB_CONFIG_FILE", &config)
            .env("HOSTNAME", "apollo")
            .env("HOME", home)
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                temp.path().join("vault-sync.json"),
            )
            .env("XDG_STATE_HOME", temp.path().join("state"))
            .env("BOB_NOW", "2026-12-15 08:00:00")
            .env("NO_COLOR", "1");
        match agent {
            Some(name) => command.env("BOB_TEST_AGENT_NAME", name),
            None => command.env_remove("BOB_TEST_AGENT_NAME"),
        };
        command.output().expect("run bob task command")
    };

    // Exact whole-task move between notes succeeds under an agent signature
    // in both dry-run and live execution, preserving the `sase` block verbatim.
    let dry_move = run(
        &[
            "task", "move", "-d", "-o", "-f", "json", "work.md", "dest.md",
            "-b", "relocate",
        ],
        Some("worker.7"),
    );
    assert_success(&dry_move);
    assert_eq!(
        fs::read_to_string(vault.join("work.md")).unwrap(),
        work_before
    );
    assert_eq!(
        fs::read_to_string(vault.join("dest.md")).unwrap(),
        dest_before
    );

    let live_move = run(
        &[
            "task", "move", "-o", "-f", "json", "work.md", "dest.md", "-b",
            "relocate",
        ],
        Some("worker.7"),
    );
    assert_success(&live_move);
    let dest_after = fs::read_to_string(vault.join("dest.md")).unwrap();
    assert!(
        dest_after.contains(
            "- [ ] #task Relocate recipe ^relocate\n  ```sase\n  echo relocate\n  ```"
        ),
        "{dest_after}"
    );
    assert!(!fs::read_to_string(vault.join("work.md"))
        .unwrap()
        .contains("^relocate"));

    // Restoring an archived task with its `sase` block intact also succeeds
    // in both dry-run and live execution (and preserves exact block bytes).
    let dry_restore = run(
        &[
            "task",
            "restore",
            "-n",
            "-r",
            "-f",
            "json",
            "done/work_done",
            "-b",
            "archived",
        ],
        Some("worker.7"),
    );
    assert_success(&dry_restore);
    assert_eq!(
        fs::read_to_string(vault.join("done/work_done.md")).unwrap(),
        archive_before
    );
    let live_restore = run(
        &[
            "task",
            "restore",
            "-r",
            "-f",
            "json",
            "done/work_done",
            "-b",
            "archived",
        ],
        Some("worker.7"),
    );
    assert_success(&live_restore);
    let work_after = fs::read_to_string(vault.join("work.md")).unwrap();
    assert!(
        work_after.contains(
            "- [ ] #task Archived recipe ^archived\n  ```sase\n  echo archived\n  ```"
        ),
        "{work_after}"
    );
}

/// A run in the Agent Log still belongs to its task after a move that gives
/// the task another block ID.
#[test]
fn logged_runs_follow_their_task_to_another_note_and_id() {
    let temp = TempDir::new("bob-task-logged-runs");
    let vault = temp.path().join("vault");
    let area = |note: &str| {
        format!(
            "---\ntype: [[area]]\ndone_tasks: \"[[done/{note}_done]]\"\n---\n## Tasks\n"
        )
    };
    let task = concat!(
        "- [/] #task Compare formats ^compare\n",
        "\t- 🤖 **AGENT LOG**\n",
        "\t\t- *2026-12-14 13:08* — ✓ Done · [[agents/2026/k1|k1]]\n",
    );
    write_file(&vault.join("work.md"), &format!("{}{task}", area("work")));
    write_file(
        &vault.join("dest.md"),
        &format!("{}- [ ] #task Another ^compare\n", area("dest")),
    );
    write_file(
        &vault.join("agents/2026/k1.md"),
        "---\nparent: \"[[work]]\"\nagent: k1\nrun: r1\ntask: \"[[work#^compare]]\"\nstate: review\nevidence: 0\ncontent: agent-authored\nlogged_at: \"2026-12-14T13:08:00+00:00\"\n---\n",
    );
    write_blocked_tasks_settings(&vault);
    let run = |args: &[&str]| {
        let home = temp.path().join("home");
        fs::create_dir_all(&home).expect("create isolated home");
        let output = bob_command()
            .args(args)
            .env("BOB_DIR", &vault)
            .env("HOME", home)
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                temp.path().join("vault-sync.json"),
            )
            .env("XDG_CACHE_HOME", temp.path().join("cache"))
            .env("XDG_STATE_HOME", temp.path().join("state"))
            .env("BOB_NOW", "2026-12-15 08:00:00")
            .env("NO_COLOR", "1")
            .output()
            .expect("run bob");
        assert_success(&output);
        output
    };
    let stems = |locator: &str| {
        let output = run(&["agents", "requests", "-f", "json", "-t", locator]);
        let report: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("requests JSON");
        report["request"]["logged_runs"]
            .as_array()
            .expect("logged runs")
            .iter()
            .map(|run| {
                assert_eq!(run["entry"], true);
                run["stem"].as_str().expect("stem").to_owned()
            })
            .collect::<Vec<_>>()
    };
    let linked_task = || {
        let note = fs::read_to_string(vault.join("agents/2026/k1.md")).unwrap();
        let line = note.lines().find(|line| line.starts_with("task:"));
        let link = line.and_then(|line| line.split('"').nth(1)).unwrap();
        link.trim_matches(['[', ']']).replace("#^", ":")
    };
    assert_eq!(stems("work:compare"), ["k1"]);

    run(&["task", "move", "-o", "work.md", "dest.md", "-b", "compare"]);
    let moved = linked_task();
    assert!(moved.starts_with("dest:"), "{moved}");
    assert_ne!(moved, "dest:compare", "the ID was taken");
    assert_eq!(stems(&moved), ["k1"]);
    assert_eq!(stems("dest:compare"), [] as [&str; 0]);
}

/// A question's answer and its record point at each other. Moving,
/// archiving, and restoring the task keeps the answer's bytes and leaves
/// both links working.
#[test]
fn the_answer_and_its_record_survive_move_archive_and_restore() {
    let temp = TempDir::new("bob-task-answer-round-trip");
    let vault = temp.path().join("vault");
    let area =
        "---\ntype: [[area]]\ndone_tasks: \"[[done/work_done]]\"\n---\n## Tasks\n";
    let answer = concat!(
        "\t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Run the pair command. · [[question/pair|❓ record]]\n",
        "\t\t- Pairing is per device.  \n",
        "\t\t```sh\n",
        "\t\tbob  pair\n",
        "\t\t```\n",
    );
    let record = |target: &str| {
        format!(
            "---\ntype: \"[[record]]\"\nparent: \"[[questions]]\"\n---\n\n## Notes\n\n- *2026-12-22 19:30* — Answers [[{target}#^pair]].\n"
        )
    };
    write_file(
        &vault.join("home.md"),
        &format!("{area}- [ ] #task How do I pair? ^pair\n{answer}")
            .replace("done/work_done", "done/home_done"),
    );
    write_file(&vault.join("work.md"), area);
    write_file(
        &vault.join("done/work_done.md"),
        "---\nparent: \"[[work]]\"\ntype: \"[[done]]\"\n---\n",
    );
    write_file(&vault.join("question/pair.md"), &record("home"));
    write_blocked_tasks_settings(&vault);
    let run = |args: &[&str]| {
        let home = temp.path().join("home");
        fs::create_dir_all(&home).expect("create isolated home");
        let output = bob_command()
            .arg("task")
            .args(args)
            .env("BOB_DIR", &vault)
            .env("HOME", home)
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                temp.path().join("vault-sync.json"),
            )
            .env("XDG_CACHE_HOME", temp.path().join("cache"))
            .env("XDG_STATE_HOME", temp.path().join("state"))
            .env("BOB_NOW", "2026-12-23 08:00:00")
            .env("NO_COLOR", "1")
            .output()
            .expect("run bob task command");
        assert_success(&output);
    };
    let read = |path: &str| fs::read_to_string(vault.join(path)).unwrap();
    // The answer sits right under its task in `holder`, and the record
    // links to the task there.
    let assert_linked = |holder: &str, others: &[&str]| {
        let note = read(&format!("{holder}.md"));
        let (_, below) = note.split_once("^pair\n").expect("the task");
        assert!(below.starts_with(answer), "{holder}: {note}");
        assert_eq!(note.matches("**ANSWER:**").count(), 1, "{note}");
        for other in others {
            assert!(!read(&format!("{other}.md")).contains("^pair"));
        }
        let filed = read("question/pair.md");
        let link = format!("Answers [[{holder}#^pair]].");
        assert!(filed.contains(&link), "want {link}: {filed}");
    };
    assert_linked("home", &["work"]);

    run(&[
        "move", "-o", "-f", "json", "home.md", "work.md", "-b", "pair",
    ]);
    assert_linked("work", &["home"]);

    let closed = read("work.md")
        .replace("- [ ] #task How do I pair?", "- [x] #task How do I pair?")
        .replace("^pair\n", "[completion:: 2026-10-01] ^pair\n");
    write_file(&vault.join("work.md"), &closed);
    run(&["archive", "-f", "json", "-t", "1"]);
    assert_linked("done/work_done", &["work"]);

    run(&["restore", "-f", "json", "done/work_done", "-b", "pair"]);
    assert_linked("work", &["done/work_done"]);
}
