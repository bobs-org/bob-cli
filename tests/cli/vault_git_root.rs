//! Vault Git writes never escape to an enclosing repository.
//!
//! A vault directory with no `.git` of its own that sits inside another
//! checkout used to pass `git rev-parse --is-inside-work-tree`, so prose
//! snapshots, inline intake and vault sync committed and pushed into that
//! checkout. Only a vault that is its own worktree top level may commit.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const NOTE: &str = "---\nparent: [[sase]]\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nOne two three.\n";
const AREA: &str = "---\ntype: \"[[area]]\"\n---\n\n# SASE\n";
const IGNORE: &str = "/xlib/\n.write.lock\n!/.bob/prose-snapshots/**/*.json\n";
const ATTRIBUTES: &str = ".bob/prose-snapshots/**/original.md -text\n";
const NOW: &str = "2026-12-13 20:12:00";
const NOT_OWN_REPOSITORY: &str =
    "vault is not its own Git repository; kept locally, nothing committed";

/// Everything Git could change in one repository.
#[derive(Debug, PartialEq, Eq)]
struct GitState {
    refs: String,
    index: Vec<u8>,
    log: String,
}

fn git_state(repo: &Path, git_dir: &Path) -> GitState {
    GitState {
        refs: stdout(&git_in(
            repo,
            ["for-each-ref", "--format=%(refname) %(objectname)"],
        )),
        index: fs::read(git_dir.join("index")).unwrap_or_default(),
        log: stdout(&git_in(repo, ["log", "--all", "--format=%H %s"])),
    }
}

/// `bob prose snapshot draft ARGS -f json` against `vault`, with stub
/// renderers and inline intake on, as the incident ran it.
fn snapshot(temp: &TempDir, vault: &Path, args: &[&str]) -> Output {
    let pandoc = temp.path().join("fake-pandoc.sh");
    write_executable(
        &pandoc,
        r##"#!/bin/sh
out=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then out="$arg"; fi
  prev="$arg"
done
printf '\\documentclass{article}\\begin{document}Hi\\end{document}\n' > "$out"
"##,
    );
    let xelatex = temp.path().join("fake-xelatex.sh");
    write_executable(
        &xelatex,
        "#!/bin/sh\ncp \"$FAKE_XELATEX_PDF\" note.pdf\nprintf 'fake log\\n' > note.log\n",
    );
    let pdf = temp.path().join("fake.pdf");
    write_bare_pdf(&pdf);
    let mut command: Command = bob_command();
    command
        .args(["prose", "snapshot", "draft", "-f", "json", "-b"])
        .arg(vault)
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("HOME", temp.path().join("home"))
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .env("XDG_CACHE_HOME", temp.path().join("cache"))
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(temp))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(temp))
        .env("BOB_VAULT_SYNC_NOTIFY", "0")
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("BOB_XELATEX_COMMAND", &xelatex)
        .env("FAKE_XELATEX_PDF", &pdf)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1");
    command.output().expect("run bob prose snapshot")
}

fn write_bare_pdf(path: &Path) {
    use lopdf::{dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(612),
            Object::Integer(792),
        ],
        "Contents" => content_id,
    });
    doc.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        },
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("write fake renderer PDF");
}

fn report(output: &Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("parse JSON ({error}):\n{}", format_output(output))
    })
}

fn warnings(value: &Value) -> Vec<String> {
    value["warnings"]
        .as_array()
        .map(|warnings| {
            warnings
                .iter()
                .filter_map(|warning| warning.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn kept_versions(vault: &Path) -> Vec<PathBuf> {
    let root = vault.join(".bob/prose-snapshots/draft");
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect()
}

fn seed_vault(vault: &Path) {
    write_file(&vault.join("draft.md"), NOTE);
    write_file(&vault.join("sase.md"), AREA);
    write_file(&vault.join(".gitignore"), IGNORE);
    write_file(&vault.join(".gitattributes"), ATTRIBUTES);
}

/// A disposable parent checkout with a local bare remote, holding a vault
/// directory that has no `.git` of its own.
fn nested_fixture() -> (TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = TempDir::new("bob-cli-nested-vault");
    let parent = temp.path().join("parent");
    let remote = temp.path().join("parent-remote.git");
    fs::create_dir_all(&parent).expect("create parent");
    git(["init", "-q", "--bare", path_str(&remote)]);
    git([
        "--git-dir",
        path_str(&remote),
        "symbolic-ref",
        "HEAD",
        "refs/heads/master",
    ]);
    git_in(&parent, ["init", "-q"]);
    git_in(&parent, ["symbolic-ref", "HEAD", "refs/heads/master"]);
    configure_test_git_identity(&parent);
    git_in(&parent, ["remote", "add", "origin", path_str(&remote)]);
    write_file(&parent.join("README.md"), "parent project\n");
    git_in(&parent, ["add", "."]);
    git_in(&parent, ["commit", "-q", "-m", "parent"]);
    git_in(&parent, ["push", "-q", "-u", "origin", "master"]);
    let vault = parent.join("tmp/study/vault");
    seed_vault(&vault);
    (temp, parent, remote, vault)
}

#[test]
fn a_vault_nested_in_another_repository_keeps_locally_and_commits_nothing() {
    let (temp, parent, remote, vault) = nested_fixture();
    let parent_before = git_state(&parent, &parent.join(".git"));
    let remote_before = git_state(&remote, &remote);
    let parent_status = stdout(&git_in(&parent, ["status", "--porcelain"]));

    let markdown = snapshot(&temp, &vault, &["-m", "-w"]);
    assert_success(&markdown);
    let markdown = report(&markdown);
    assert_eq!(markdown["written"], true, "{markdown}");
    assert_eq!(markdown["sync"], "not_git", "{markdown}");
    assert_eq!(warnings(&markdown), [NOT_OWN_REPOSITORY], "{markdown}");
    assert_eq!(kept_versions(&vault).len(), 1);

    let reading = snapshot(&temp, &vault, &["-s", "v1", "-w"]);
    let value = report(&reading);
    assert_eq!(value["version"]["ordinal"], 1, "{value}");
    assert_eq!(value["reading"]["state"], "queued", "{value}");
    assert!(
        vault.join("xlib/notes/draft_261213.pdf").is_file(),
        "{value}"
    );
    assert_eq!(kept_versions(&vault).len(), 1);

    assert_eq!(git_state(&parent, &parent.join(".git")), parent_before);
    assert_eq!(git_state(&remote, &remote), remote_before);
    // Only the vault's own new files show up, untracked, in the parent.
    let status = stdout(&git_in(&parent, ["status", "--porcelain"]));
    assert_eq!(status, parent_status);
    assert!(!vault.join(".git").exists());
}

#[test]
fn vault_sync_refuses_a_vault_nested_in_another_repository() {
    let (temp, parent, remote, vault) = nested_fixture();
    let parent_before = git_state(&parent, &parent.join(".git"));
    let remote_before = git_state(&remote, &remote);

    let output = vault_sync_command(&vault, &temp)
        .output()
        .expect("run bob vault-sync");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        format_output(&output).contains("not its own Git repository"),
        "{}",
        format_output(&output)
    );

    assert_eq!(git_state(&parent, &parent.join(".git")), parent_before);
    assert_eq!(git_state(&remote, &remote), remote_before);
}

#[test]
fn a_vault_that_is_its_own_repository_commits_and_files_its_reading_copy() {
    let temp = TempDir::new("bob-cli-root-vault");
    let (vault, remote, _peer) = init_vault_sync_pair(&temp);
    seed_vault(&vault);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-qm", "seed"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    let remote_before = git_state(&remote, &remote);

    let markdown = snapshot(&temp, &vault, &["-m", "-w"]);
    assert_success(&markdown);
    let markdown = report(&markdown);
    assert_eq!(markdown["sync"], "committed", "{markdown}");
    assert!(warnings(&markdown).is_empty(), "{markdown}");
    let subject = stdout(&git_in(&vault, ["log", "-1", "--format=%s"]));
    assert_eq!(subject.trim(), "prose: snapshot draft v1");

    let reading = snapshot(&temp, &vault, &["-s", "v1", "-w"]);
    assert_success(&reading);
    let reading = report(&reading);
    assert_eq!(reading["reading"]["state"], "filed", "{reading}");
    assert!(vault.join("lib/notes/draft_261213.pdf").is_file());
    // Intake committed and its sync pushed to the vault's own remote.
    assert_ne!(git_state(&remote, &remote).refs, remote_before.refs);
    assert_eq!(
        stdout(&git_in(&vault, ["rev-parse", "HEAD"])),
        stdout(&git_in(&remote, ["rev-parse", "refs/heads/master"]))
    );
}

#[test]
fn a_symlinked_vault_and_a_linked_worktree_are_their_own_roots() {
    let temp = TempDir::new("bob-cli-linked-vault");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    seed_vault(&vault);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-qm", "seed"]);

    let link = temp.path().join("linked-vault");
    std::os::unix::fs::symlink(&vault, &link).expect("link the vault");
    let linked = snapshot(&temp, &link, &["-m", "-w"]);
    assert_success(&linked);
    let linked = report(&linked);
    assert_eq!(linked["sync"], "committed", "{linked}");

    let worktree = temp.path().join("worktree");
    git_in(
        &vault,
        ["worktree", "add", "-q", "-b", "side", path_str(&worktree)],
    );
    write_file(&worktree.join("draft.md"), &NOTE.replace("three", "four"));
    let side = snapshot(&temp, &worktree, &["-m", "-w"]);
    assert_success(&side);
    let side = report(&side);
    assert_eq!(side["sync"], "committed", "{side}");
    let subject = stdout(&git_in(&worktree, ["log", "-1", "--format=%s"]));
    assert!(subject.starts_with("prose: snapshot draft v"), "{subject}");
}
