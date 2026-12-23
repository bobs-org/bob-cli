//! Local Markdown, original local PDF, and same-day vault-note overwrite.

use super::fake_clip::FakeDiagrams;
use super::overwrite_recovery;
use crate::support::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) const FIXED_NOW: &str = "2026-10-16 12:00:00";
pub(crate) const STEM: &str = "report";
pub(crate) const TITLE: &str = "Report";

pub(crate) fn write_bare_pdf(path: &Path, title: Option<&str>) {
    use lopdf::{dictionary, Document, Object, Stream};
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create bare PDF parent");
    }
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
    if let Some(title) = title {
        let info_id = doc.add_object(dictionary! {
            "Title" => Object::string_literal(title),
        });
        doc.trailer.set("Info", info_id);
    }
    doc.save(path).expect("write bare PDF");
}

fn write_fake_pandoc(dir: &Path) -> PathBuf {
    let path = dir.join("fake-pandoc.sh");
    write_executable(
        &path,
        r#"#!/bin/sh
out=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then out="$arg"; fi
  prev="$arg"
done
cp "$FAKE_PANDOC_FIXTURE" "$out"
"#,
    );
    path
}

fn write_fake_sase(dir: &Path) -> PathBuf {
    let bin = dir.join("fake-sase-bin");
    fs::create_dir_all(&bin).expect("fake sase bin");
    write_executable(
        &bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
if [ "$1" != "listen" ] || [ "$2" != "render" ]; then
  echo "bad-launcher:$1:$2" >> "$FAKE_LISTEN_LOG"
  exit 99
fi
shift 2
audio_path=""
for arg in "$@"; do
  case "$arg" in
    *.mp3) audio_path="$arg" ;;
  esac
done
if [ -n "$FAKE_LISTEN_NO_AUDIO" ]; then
  exit "${FAKE_LISTEN_EXIT:-1}"
fi
if [ -n "$audio_path" ]; then
  printf 'ID3 fake episode' > "$audio_path"
fi
exit "${FAKE_LISTEN_EXIT:-0}"
"#,
    );
    bin
}

fn marker(status: &str) -> String {
    format!(
        concat!(
            "- status: {status}\n",
            "- parent: sase\n",
            "- title: {title}\n",
            "- id: {stem}\n",
            "- captured: 2026-01-01\n",
        ),
        status = status,
        title = TITLE,
        stem = STEM,
    )
}

pub(crate) struct OverwriteVault {
    pub(crate) temp: TempDir,
    pub(crate) vault: PathBuf,
    pub(crate) pdf: PathBuf,
}

pub(crate) fn filed_vault(
    prefix: &str,
    status: &str,
    audio: bool,
    prose: bool,
) -> OverwriteVault {
    let temp = TempDir::new(prefix);
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    write_area_note(&vault.join("sase.md"), "SASE");
    git_in(&vault, ["add", "sase.md"]);
    git_in(&vault, ["commit", "-q", "-m", "seed parent"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);

    let pdf = vault.join(format!("lib/papers/{STEM}.pdf"));
    write_highlights_pdf(&pdf, &marker(status));
    if audio {
        write_file(&vault.join(format!("lib/papers/{STEM}.mp3")), "old audio");
    }
    let output = bob_command()
        .args(["ref", "sync"])
        .arg(&pdf)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", FIXED_NOW)
        .output()
        .expect("file the reference");
    assert_success(&output);
    if prose {
        let note = vault.join(format!("ref/papers/{STEM}.md"));
        let mut body = fs::read_to_string(&note).expect("read filed note");
        body.push_str("\nAuthored paragraph that must freeze.\n");
        fs::write(&note, body).expect("write authored prose");
    }
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-q", "-m", "file reference"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    OverwriteVault { temp, vault, pdf }
}

pub(crate) fn commit_vault(vault: &Path, message: &str) {
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", message]);
    git_in(vault, ["push", "-q", "origin", "master"]);
}

/// Intake files its own commit, so a post-create stabilization must not
/// fail when the tree is already clean.
pub(crate) fn commit_if_dirty(vault: &Path, message: &str) {
    git_in(vault, ["add", "-A"]);
    let status = Command::new("git")
        .arg("-c")
        .arg("color.ui=false")
        .arg("-C")
        .arg(vault)
        .args(["status", "--porcelain"])
        .output()
        .expect("git status");
    if !status.stdout.is_empty() {
        git_in(vault, ["commit", "-q", "-m", message]);
    }
    git_in(vault, ["push", "-q", "origin", "master"]);
}

pub(crate) fn reread_command(
    fixture: &OverwriteVault,
    source: &Path,
) -> Command {
    let mut command = bob_command();
    command
        .arg("ref")
        .arg("create")
        .arg(source)
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg("-b")
        .arg(&fixture.vault)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", FIXED_NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("HOME", fixture.temp.path().join("home"))
        .env("XDG_STATE_HOME", fixture.temp.path().join("state"))
        .env("XDG_CACHE_HOME", fixture.temp.path().join("cache"))
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            fixture.temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            fixture.temp.path().join("vault-sync.json"),
        )
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1");
    command
}

pub(crate) fn overwrite_command(
    fixture: &OverwriteVault,
    source: &Path,
) -> Command {
    overwrite_command_with_parent(fixture, source, "sase")
}

fn overwrite_command_with_parent(
    fixture: &OverwriteVault,
    source: &Path,
    parent: &str,
) -> Command {
    let mut command = bob_command();
    command
        .arg("ref")
        .arg("create")
        .arg(source)
        .arg("-P")
        .arg(parent)
        .arg("-f")
        .arg("overwrite")
        .arg("-b")
        .arg(&fixture.vault)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", FIXED_NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("HOME", fixture.temp.path().join("home"))
        .env("XDG_STATE_HOME", fixture.temp.path().join("state"))
        .env("XDG_CACHE_HOME", fixture.temp.path().join("cache"))
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            fixture.temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            fixture.temp.path().join("vault-sync.json"),
        )
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1");
    command
}

fn no_force_command(fixture: &OverwriteVault, source: &Path) -> Command {
    let mut command = bob_command();
    command
        .args(["ref", "create"])
        .arg(source)
        .args(["-P", "sase"])
        .arg("-b")
        .arg(&fixture.vault)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", FIXED_NOW)
        .env("NO_COLOR", "1")
        .env("HOME", fixture.temp.path().join("home"))
        .env("XDG_STATE_HOME", fixture.temp.path().join("state"))
        .env("XDG_CACHE_HOME", fixture.temp.path().join("cache"))
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            fixture.temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            fixture.temp.path().join("vault-sync.json"),
        )
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1");
    command
}

fn assert_readonly_refusal(
    fixture: &OverwriteVault,
    before_tree: &[(String, Vec<u8>)],
    before_head: &str,
    before_status: &str,
    before_intent: Option<Vec<u8>>,
) {
    assert_eq!(snapshot_tree(&fixture.vault), before_tree);
    assert_eq!(
        stdout(&git_in(&fixture.vault, ["rev-parse", "HEAD"])).trim(),
        before_head
    );
    assert_eq!(
        stdout(&git_in(
            &fixture.vault,
            ["status", "--porcelain=v1", "--untracked-files=all"]
        )),
        before_status
    );
    let intent = overwrite_recovery::intent_path(
        &fixture.temp.path().join("state"),
        &fixture.vault,
    );
    assert_eq!(fs::read(intent).ok(), before_intent);
}

pub(crate) fn source_pdf(fixture: &OverwriteVault, title: &str) -> PathBuf {
    let path = fixture.temp.path().join(format!("{STEM}.pdf"));
    write_bare_pdf(&path, Some(title));
    path
}

fn source_markdown(
    fixture: &OverwriteVault,
    title: &str,
    body: &str,
) -> PathBuf {
    let path = fixture.temp.path().join(format!("{STEM}.md"));
    write_file(&path, &format!("# {title}\n\n{body}\n"));
    path
}

pub(crate) fn note_body(fixture: &OverwriteVault) -> String {
    fs::read_to_string(fixture.vault.join(format!("ref/papers/{STEM}.md")))
        .expect("read reference note")
}

fn pdf_bytes(fixture: &OverwriteVault) -> Vec<u8> {
    fs::read(&fixture.pdf).expect("read library PDF")
}

#[test]
fn overwrite_refuses_incompatible_flags_without_writing() {
    let fixture =
        filed_vault("bob-cli-overwrite-flag-refusals", "ready", false, false);
    write_area_note(&fixture.vault.join("other.md"), "Other");
    commit_vault(&fixture.vault, "add other area");
    let source = source_pdf(&fixture, TITLE);
    let before_tree = snapshot_tree(&fixture.vault);
    let before_head = stdout(&git_in(&fixture.vault, ["rev-parse", "HEAD"]))
        .trim()
        .to_string();
    let before_status = stdout(&git_in(
        &fixture.vault,
        ["status", "--porcelain=v1", "--untracked-files=all"],
    ));
    let before_intent = None;

    for (args, code, text) in [
        (vec!["-k"], "intake_not_supported", "-k"),
        (vec!["-t", "blogs"], "ref_type_mismatch", "-t blogs"),
        (vec!["-P", "other"], "parent_mismatch", "bob ref reparent"),
    ] {
        let mut command = if args.first() == Some(&"-P") {
            overwrite_command_with_parent(&fixture, &source, args[1])
        } else {
            let mut command = overwrite_command(&fixture, &source);
            for arg in &args {
                command.arg(arg);
            }
            command
        };
        let output = command.output().expect("run incompatible overwrite");
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?} must refuse:\n{}",
            format_output(&output)
        );
        assert!(
            stderr(&output).contains(code) && stderr(&output).contains(text),
            "{args:?} refusal must name its reason and remedy:\n{}",
            format_output(&output)
        );
        assert_readonly_refusal(
            &fixture,
            &before_tree,
            &before_head,
            &before_status,
            before_intent.clone(),
        );
    }

    let accepted = overwrite_command_with_parent(&fixture, &source, "sase")
        .arg("-t")
        .arg("papers")
        .output()
        .expect("matching explicit parent and type");
    assert_success(&accepted);
}

#[test]
fn overwrite_refuses_disabled_ingest_and_unstampable_status_before_render() {
    let fixture = filed_vault(
        "bob-cli-overwrite-ingest-status-refusals",
        "ready",
        false,
        false,
    );
    let source = source_pdf(&fixture, TITLE);
    let before_tree = snapshot_tree(&fixture.vault);
    let before_head = stdout(&git_in(&fixture.vault, ["rev-parse", "HEAD"]))
        .trim()
        .to_string();
    let before_status = stdout(&git_in(
        &fixture.vault,
        ["status", "--porcelain=v1", "--untracked-files=all"],
    ));
    let before_intent = None;

    for (command, code, expected_exit) in [
        (
            overwrite_command(&fixture, &source)
                .arg("-d")
                .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0"),
            "intake_unavailable",
            1,
        ),
        (
            overwrite_command(&fixture, &source).args(["-s", "legacy"]),
            "unsupported_status",
            2,
        ),
    ] {
        let output = command.output().expect("run refused overwrite");
        assert_eq!(output.status.code(), Some(expected_exit));
        assert!(
            stderr(&output).contains(code),
            "refusal must expose {code}:\n{}",
            format_output(&output)
        );
        assert_readonly_refusal(
            &fixture,
            &before_tree,
            &before_head,
            &before_status,
            before_intent.clone(),
        );
    }
}

#[test]
fn overwrite_refuses_all_remaining_preflight_codes_without_writing() {
    for (case, expected_code) in [
        ("legacy", "legacy_reference"),
        ("intake", "intake_reference"),
        ("not-in-sync", "not_in_sync"),
        ("dirty", "dirty_paths"),
        ("open-note-task", "open_note_tasks"),
    ] {
        let fixture = filed_vault(
            &format!("bob-cli-overwrite-preflight-{case}"),
            "ready",
            false,
            false,
        );
        let note = fixture.vault.join("ref/papers/report.md");
        match case {
            "legacy" => {
                let contents = fs::read_to_string(&note).expect("read note");
                let changed = contents
                    .lines()
                    .filter(|line| !line.starts_with("source_pdf:"))
                    .collect::<Vec<_>>()
                    .join("\n");
                fs::write(&note, format!("{changed}\n"))
                    .expect("remove source PDF provenance");
                commit_vault(&fixture.vault, "make legacy reference");
            }
            "intake" => {
                fs::create_dir_all(fixture.vault.join("xlib/papers"))
                    .expect("create intake directory");
                fs::copy(
                    &fixture.pdf,
                    fixture.vault.join("xlib/papers/report.pdf"),
                )
                .expect("copy PDF into intake");
                let contents = fs::read_to_string(&note).expect("read note");
                let changed = contents
                    .replace("lib/papers/report.pdf", "xlib/papers/report.pdf");
                fs::write(&note, changed).expect("point at intake PDF");
                commit_vault(&fixture.vault, "make intake reference");
            }
            "not-in-sync" => {
                let parent = fixture.vault.join("sase.md");
                let contents = fs::read_to_string(&parent).expect("parent");
                let changed = contents
                    .lines()
                    .map(|line| {
                        if line.contains("^ref-report") {
                            line.replacen("- [ ]", "- [/]", 1)
                        } else {
                            line.to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                fs::write(parent, format!("{changed}\n"))
                    .expect("change reading task without syncing marker");
                commit_vault(&fixture.vault, "desynchronize reading marker");
            }
            "dirty" => {
                let mut contents =
                    fs::read_to_string(&note).expect("read note");
                contents.push_str("\nDirty authored prose.\n");
                fs::write(&note, contents).expect("dirty reference note");
            }
            "open-note-task" => {
                let mut contents =
                    fs::read_to_string(&note).expect("read note");
                contents.push_str("\n- [ ] #task Unfinished note work.\n");
                fs::write(&note, contents).expect("add open note task");
                commit_vault(&fixture.vault, "add open note task");
            }
            _ => unreachable!(),
        }

        let before_tree = snapshot_tree(&fixture.vault);
        let before_head =
            stdout(&git_in(&fixture.vault, ["rev-parse", "HEAD"]))
                .trim()
                .to_string();
        let before_status = stdout(&git_in(
            &fixture.vault,
            ["status", "--porcelain=v1", "--untracked-files=all"],
        ));
        let intent = overwrite_recovery::intent_path(
            &fixture.temp.path().join("state"),
            &fixture.vault,
        );
        let before_intent = fs::read(&intent).ok();
        let output = overwrite_command(&fixture, &source_pdf(&fixture, TITLE))
            .output()
            .expect("run preflight refusal");
        assert_eq!(
            output.status.code(),
            Some(2),
            "{case} must exit 2:\n{}",
            format_output(&output)
        );
        assert!(
            stderr(&output).contains(expected_code),
            "{case} must use {expected_code}:\n{}",
            format_output(&output)
        );
        assert_readonly_refusal(
            &fixture,
            &before_tree,
            &before_head,
            &before_status,
            before_intent,
        );
    }
}

#[test]
fn local_pdf_overwrite_dry_run_writes_nothing() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-dry", "ready", false, false);
    let before = snapshot_tree(&fixture.vault);
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .arg("-d")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run local PDF overwrite");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("ok would replace Highlights-ready PDF")
            && report.contains(&format!("overwrite: papers/{STEM}"))
            && report.contains("writes: none"),
        "dry-run must plan the overwrite:\n{report}"
    );
    assert_eq!(
        snapshot_tree(&fixture.vault),
        before,
        "dry-run overwrite must not write"
    );
}

#[test]
fn bare_local_reread_hints_at_overwrite_on_real_and_dry_runs() {
    let fixture =
        filed_vault("bob-cli-reread-overwrite-hint", "ready", false, false);
    let source = source_pdf(&fixture, TITLE);
    let note_path = fixture.vault.join("ref/papers/report.md");
    let mut note = fs::read_to_string(&note_path).expect("read filed note");
    let marker_end = note.find("\n---").expect("frontmatter end") + 1;
    note.insert_str(marker_end, "highlights_count: 0\n");
    fs::write(&note_path, note).expect("set zero highlight count");
    commit_vault(&fixture.vault, "record zero highlights");
    let expected =
        "hint: report is still ready with 0 highlights; -f overwrite would replace it instead";
    let dry = reread_command(&fixture, &source)
        .arg("-d")
        .output()
        .expect("dry-run bare reread");
    assert_success(&dry);
    assert!(
        stdout(&dry).contains(expected),
        "dry run:\n{}",
        stdout(&dry)
    );

    let real = reread_command(&fixture, &source)
        .output()
        .expect("real bare reread");
    assert_success(&real);
    assert!(
        stdout(&real).contains(expected),
        "real run:\n{}",
        stdout(&real)
    );
}

#[test]
fn local_pdf_overwrite_replaces_in_place_without_archive() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-happy", "ready", false, false);
    let before_pdf = pdf_bytes(&fixture);
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .output()
        .expect("overwrite local PDF");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("ok replaced Highlights-ready PDF")
            && report.contains(&format!("overwrite: papers/{STEM}"))
            && report.contains("earlier: nothing to archive")
            && report.contains("task: kept"),
        "success must report the in-place overwrite:\n{report}"
    );
    assert!(
        !fixture.vault.join("xlib/papers/report.pdf").exists(),
        "overwrite must not queue intake"
    );
    assert!(
        !fixture.vault.join("xlib/papers/report__v2.pdf").exists(),
        "overwrite must not allocate a reread"
    );
    let after_pdf = pdf_bytes(&fixture);
    assert_ne!(after_pdf, before_pdf, "library PDF bytes must change");
    let marker = bob_command()
        .args(["highlights", "marker"])
        .arg(&fixture.pdf)
        .env("BOB_DIR", &fixture.vault)
        .output()
        .expect("read marker");
    assert_success(&marker);
    let marker = stdout(&marker);
    assert!(
        marker.contains(&format!("- id: {STEM}\n"))
            && marker.contains("- captured: 2026-10-16T12:00+0000\n")
            && marker.contains("- status: ready\n"),
        "replacement keeps the stem id and refreshes captured:\n{marker}"
    );
    let note = note_body(&fixture);
    assert!(
        note.contains("recaptured:"),
        "live note records recaptured:\n{note}"
    );
}

#[test]
fn local_pdf_overwrite_archives_authored_prose() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-prose", "ready", false, true);
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .output()
        .expect("overwrite with prose");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("earlier: ref_history/papers/report__2026-10-16.md"),
        "prose must freeze into ref_history:\n{report}"
    );
    let archive = fs::read_to_string(
        fixture
            .vault
            .join("ref_history/papers/report__2026-10-16.md"),
    )
    .expect("read archive");
    assert!(
        archive.contains("Authored paragraph that must freeze."),
        "archive keeps the authored prose:\n{archive}"
    );
}

#[test]
fn local_pdf_overwrite_preserves_wip_and_explicit_ready() {
    let fixture = filed_vault("bob-cli-overwrite-pdf-wip", "wip", false, false);
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .output()
        .expect("overwrite wip");
    assert_success(&output);
    let marker = stdout(
        &bob_command()
            .args(["highlights", "marker"])
            .arg(&fixture.pdf)
            .env("BOB_DIR", &fixture.vault)
            .output()
            .expect("read marker"),
    );
    assert!(
        marker.contains("- status: wip\n"),
        "no -s preserves wip:\n{marker}"
    );

    let fixture =
        filed_vault("bob-cli-overwrite-pdf-s-ready", "read", false, false);
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .arg("-s")
        .arg("ready")
        .output()
        .expect("overwrite with -s ready");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        !report.contains("pass -s ready to reopen"),
        "explicit -s ready reopens:\n{report}"
    );
    let marker = stdout(
        &bob_command()
            .args(["highlights", "marker"])
            .arg(&fixture.pdf)
            .env("BOB_DIR", &fixture.vault)
            .output()
            .expect("read marker"),
    );
    assert!(
        marker.contains("- status: ready\n"),
        "explicit -s ready stamps ready:\n{marker}"
    );
}

#[test]
fn local_pdf_overwrite_preserves_blocked_overlay() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-blocked", "ready", false, false);
    let parent = fixture.vault.join("sase.md");
    let body = fs::read_to_string(&parent).expect("parent");
    fs::write(&parent, body.replace("[ ]", "[?]")).expect("block overlay");
    commit_vault(&fixture.vault, "block overlay");
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .output()
        .expect("overwrite blocked");
    assert_success(&output);
    let marker = stdout(
        &bob_command()
            .args(["highlights", "marker"])
            .arg(&fixture.pdf)
            .env("BOB_DIR", &fixture.vault)
            .output()
            .expect("read marker"),
    );
    assert!(
        marker.contains("- status: ready\n"),
        "blocked overlay keeps the live marker class:\n{marker}"
    );
    let parent =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    assert!(
        parent.contains("[?]"),
        "blocked checkbox overlay is preserved:\n{parent}"
    );
}

#[test]
fn local_pdf_overwrite_keeps_archived_closed_task() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-archived", "read", false, false);
    let parent_path = fixture.vault.join("sase.md");
    let parent = fs::read_to_string(&parent_path).expect("parent");
    let mut kept = String::new();
    let mut moved = String::new();
    for line in parent.split_inclusive('\n') {
        if line.contains("^ref-report")
            || (!moved.is_empty() && line.starts_with([' ', '\t']))
        {
            moved.push_str(line);
        } else {
            kept.push_str(line);
        }
    }
    assert!(
        !moved.is_empty(),
        "expected a reading task to archive:\n{parent}"
    );
    fs::write(&parent_path, kept).expect("strip parent task");
    let done = fixture.vault.join("done/sase_done.md");
    fs::create_dir_all(done.parent().expect("done dir")).expect("done dir");
    write_file(
        &done,
        &format!(
            "---\nparent: \"[[sase]]\"\ntype: \"[[done]]\"\n---\n\n# Done\n\n{moved}"
        ),
    );
    commit_vault(&fixture.vault, "archive reading task");
    let restabilize = bob_command()
        .args(["ref", "sync"])
        .arg(&fixture.pdf)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", FIXED_NOW)
        .output()
        .expect("restabilize archived task");
    assert_success(&restabilize);
    commit_vault(&fixture.vault, "sync archived embed");
    let source = source_pdf(&fixture, TITLE);
    let before = snapshot_tree(&fixture.vault);
    let reopen = overwrite_command(&fixture, &source)
        .arg("-s")
        .arg("ready")
        .output()
        .expect("attempt to reopen archived task");
    assert_eq!(
        reopen.status.code(),
        Some(2),
        "an explicit open status must refuse for an archived task:\n{}",
        format_output(&reopen)
    );
    assert!(
        stderr(&reopen).contains("archived_task_reopen")
            && stderr(&reopen).contains("done/sase_done.md"),
        "refusal points at the archived task:\n{}",
        format_output(&reopen)
    );
    assert_eq!(snapshot_tree(&fixture.vault), before);
    let output = overwrite_command(&fixture, &source)
        .output()
        .expect("overwrite archived");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        !report.contains("pass -s ready to reopen"),
        "the success hint must not suggest an archived reopen:\n{report}"
    );
    let done = fs::read_to_string(fixture.vault.join("done/sase_done.md"))
        .expect("done note");
    assert!(
        done.contains("^ref-report"),
        "archived task stays in done/:\n{done}"
    );
}

#[test]
fn local_pdf_overwrite_selected_older_reading() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-older", "ready", false, false);
    let reread_source = source_pdf(&fixture, TITLE);
    let reread = reread_command(&fixture, &reread_source)
        .output()
        .expect("reread to v2");
    assert_success(&reread);
    let v2 = fixture.vault.join("lib/papers/report__v2.pdf");
    assert!(
        v2.is_file(),
        "reread files the next reading:\n{}",
        stdout(&reread)
    );
    let v2_before = fs::read(&v2).expect("v2 pdf");
    let v1_before = pdf_bytes(&fixture);
    let overwrite_source = fixture.temp.path().join("older.pdf");
    write_bare_pdf(&overwrite_source, Some(TITLE));
    let output = overwrite_command(&fixture, &overwrite_source)
        .arg("-N")
        .arg(STEM)
        .output()
        .expect("overwrite older reading");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(&format!("overwrite: papers/{STEM}"))
            && !report.contains("report__v2"),
        "explicit -N overwrites the older reading:\n{report}"
    );
    assert_ne!(
        pdf_bytes(&fixture),
        v1_before,
        "selected older PDF bytes must change"
    );
    assert_eq!(
        fs::read(&v2).expect("v2 after"),
        v2_before,
        "newer reading stays untouched"
    );
}

#[test]
fn no_force_overwrite_remedy_uses_the_selected_reading() {
    let fixture =
        filed_vault("bob-cli-overwrite-remedy-selected", "ready", false, false);
    let source = source_pdf(&fixture, TITLE);
    let reread = reread_command(&fixture, &source)
        .output()
        .expect("file a second reading");
    assert_success(&reread);
    commit_if_dirty(&fixture.vault, "file second reading");

    let output = no_force_command(&fixture, &source)
        .args(["-N", "report"])
        .output()
        .expect("refuse without force for selected root");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let diagnostic = stderr(&output);
    let remedy = diagnostic
        .lines()
        .find(|line| line.contains("-f overwrite"))
        .expect("overwrite remedy row");
    assert!(
        remedy.contains("ref/papers/report.md")
            && remedy.contains("authored notes move to ref_history/"),
        "the remedy must name the selected reading and archive:\n{diagnostic}"
    );
}

#[test]
fn free_name_on_title_route_is_still_fresh_for_overwrite() {
    let fixture =
        filed_vault("bob-cli-overwrite-free-name", "ready", false, false);
    let output = overwrite_command(&fixture, &source_pdf(&fixture, TITLE))
        .args(["-N", "unfiled_name"])
        .output()
        .expect("overwrite with a free title-route name");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("nothing to overwrite"),
        "a free -N must remain a fresh capture and refuse overwrite:\n{}",
        format_output(&output)
    );
}

#[test]
fn local_pdf_overwrite_keeps_and_replaces_audio() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-keep-audio", "ready", true, false);
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .output()
        .expect("overwrite keeping audio");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("audio: kept lib/papers/report.mp3"),
        "implicit discovery must not replace audio:\n{report}"
    );
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report.mp3"))
            .expect("read audio"),
        b"old audio",
        "kept audio bytes"
    );

    let fixture =
        filed_vault("bob-cli-overwrite-pdf-no-audio", "ready", true, false);
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .arg("--no-audio")
        .output()
        .expect("overwrite --no-audio");
    assert_success(&output);
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report.mp3"))
            .expect("read audio"),
        b"old audio",
        "--no-audio preserves the companion"
    );

    let fixture = filed_vault(
        "bob-cli-overwrite-pdf-replace-audio",
        "ready",
        true,
        false,
    );
    let source = source_pdf(&fixture, TITLE);
    let replacement = fixture.temp.path().join("new.mp3");
    write_file(&replacement, "new audio");
    let output = overwrite_command(&fixture, &source)
        .arg("-a")
        .arg(&replacement)
        .output()
        .expect("overwrite with -a");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("audio: replaced lib/papers/report.mp3"),
        "explicit -a replaces audio:\n{report}"
    );
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report.mp3"))
            .expect("read audio"),
        b"new audio",
        "replaced audio bytes"
    );
}

#[test]
fn local_pdf_overwrite_listen_failure_leaves_bytes_unchanged() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-listen-fail", "ready", true, false);
    let before = pdf_bytes(&fixture);
    let before_audio = fs::read(fixture.vault.join("lib/papers/report.mp3"))
        .expect("old audio");
    let source = source_pdf(&fixture, TITLE);
    let bin = write_fake_sase(fixture.temp.path());
    let log = fixture.temp.path().join("listen.log");
    let output = overwrite_command(&fixture, &source)
        .arg("-L")
        .env("PATH", path_with_prefix(&bin))
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -o {audio}",
        )
        .env("FAKE_LISTEN_LOG", &log)
        .env("FAKE_LISTEN_EXIT", "1")
        .output()
        .expect("overwrite listen failure");
    assert_ne!(output.status.code(), Some(0), "{}", format_output(&output));
    assert_eq!(pdf_bytes(&fixture), before, "failed listen leaves the PDF");
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report.mp3")).expect("audio"),
        before_audio,
        "failed listen leaves the companion"
    );
}

#[test]
fn local_pdf_overwrite_listen_replaces_companion() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-listen", "ready", true, false);
    let source = source_pdf(&fixture, TITLE);
    let bin = write_fake_sase(fixture.temp.path());
    let log = fixture.temp.path().join("listen.log");
    let output = overwrite_command(&fixture, &source)
        .arg("-L")
        .env("PATH", path_with_prefix(&bin))
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -o {audio}",
        )
        .env("FAKE_LISTEN_LOG", &log)
        .output()
        .expect("overwrite listen");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("audio: replaced lib/papers/report.mp3"),
        "private -L replaces companion audio:\n{report}"
    );
    let audio = fs::read(fixture.vault.join("lib/papers/report.mp3"))
        .expect("replaced audio");
    assert_eq!(
        audio, b"ID3 fake episode",
        "listen writes the replacement episode"
    );
    let log = fs::read_to_string(&log).expect("listen log");
    assert!(
        log.contains("listen render"),
        "overwrite -L must invoke listen:\n{log}"
    );
}

#[test]
fn local_pdf_overwrite_changes_title() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-title", "ready", false, false);
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .arg("-T")
        .arg("A Better Report")
        .output()
        .expect("overwrite title");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("title: A Better Report"),
        "success names the new title:\n{report}"
    );
    let parent =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    assert!(
        parent.contains("A Better Report"),
        "the reading-task alias updates:\n{parent}"
    );
}

#[test]
fn markdown_overwrite_uses_fake_pandoc_and_skips_it_on_dry_run() {
    let fixture = filed_vault("bob-cli-overwrite-md", "ready", false, false);
    let source = source_markdown(&fixture, TITLE, "Replacement body.");
    let fixture_pdf = fixture.temp.path().join("render-fixture.pdf");
    write_bare_pdf(&fixture_pdf, Some(TITLE));
    let pandoc = write_fake_pandoc(fixture.temp.path());
    let dry = overwrite_command(&fixture, &source)
        .arg("-d")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("markdown overwrite dry-run");
    assert_success(&dry);
    assert!(
        stdout(&dry).contains("writes: none"),
        "markdown dry-run skips pandoc:\n{}",
        stdout(&dry)
    );

    let output = overwrite_command(&fixture, &source)
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("FAKE_PANDOC_FIXTURE", &fixture_pdf)
        .output()
        .expect("markdown overwrite");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("ok replaced Highlights-ready PDF")
            && report.contains(&format!("overwrite: papers/{STEM}")),
        "markdown overwrite replaces in place:\n{report}"
    );
}

fn paper_stores(vault: &Path) -> Vec<PathBuf> {
    let parent = vault.join(".bob/ref-sources/papers");
    let mut dirs = Vec::new();
    if let Ok(entries) = fs::read_dir(&parent) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with(&format!("{STEM}--")) {
                dirs.push(entry.path());
            }
        }
    }
    dirs.sort();
    dirs
}

fn note_source_markdown(fixture: &OverwriteVault) -> Option<String> {
    for line in note_body(fixture).lines() {
        if let Some(rest) = line.strip_prefix("source_markdown:") {
            let value = rest.trim().trim_matches('"');
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn markdown_overwrite(
    fixture: &OverwriteVault,
    source: &Path,
) -> std::process::Output {
    let fixture_pdf = fixture.temp.path().join("render-fixture.pdf");
    write_bare_pdf(&fixture_pdf, Some(TITLE));
    let pandoc = write_fake_pandoc(fixture.temp.path());
    overwrite_command(fixture, source)
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("FAKE_PANDOC_FIXTURE", &fixture_pdf)
        .output()
        .expect("markdown overwrite")
}

#[test]
fn markdown_overwrite_repoints_and_reuses_unchanged_bytes() {
    let fixture =
        filed_vault("bob-cli-overwrite-md-store", "ready", false, false);
    let source = source_markdown(&fixture, TITLE, "Replacement body.");
    let first = markdown_overwrite(&fixture, &source);
    assert_success(&first);
    let pointer = note_source_markdown(&fixture)
        .expect("markdown overwrite sets source_markdown");
    assert!(
        pointer.starts_with(&format!(".bob/ref-sources/papers/{STEM}--"))
            && pointer.ends_with("/source.md"),
        "pointer: {pointer}"
    );
    assert_eq!(paper_stores(&fixture.vault).len(), 1);
    let store = fixture.vault.join(&pointer);
    assert_eq!(
        fs::read(&store).expect("source.md"),
        fs::read(&source).expect("input")
    );

    // Same source bytes reuse the store. Change the title so the
    // overwrite still has a scoped commit (identical PDF/note/store
    // bytes would otherwise fail prove_commit).
    let fixture_pdf = fixture.temp.path().join("render-fixture-reuse.pdf");
    write_bare_pdf(&fixture_pdf, Some(TITLE));
    let pandoc = write_fake_pandoc(fixture.temp.path());
    let again = overwrite_command(&fixture, &source)
        .arg("-T")
        .arg("A Better Report")
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("FAKE_PANDOC_FIXTURE", &fixture_pdf)
        .output()
        .expect("reuse overwrite");
    assert_success(&again);
    assert_eq!(
        note_source_markdown(&fixture).as_deref(),
        Some(pointer.as_str())
    );
    assert_eq!(
        paper_stores(&fixture.vault).len(),
        1,
        "unchanged bytes reuse the directory"
    );

    let changed = source_markdown(&fixture, TITLE, "A different body.");
    let second = markdown_overwrite(&fixture, &changed);
    assert_success(&second);
    let new_pointer =
        note_source_markdown(&fixture).expect("changed bytes repoint");
    assert_ne!(new_pointer, pointer);
    assert_eq!(paper_stores(&fixture.vault).len(), 2);
    assert!(fixture.vault.join(&pointer).is_file(), "old store stays");
}

#[test]
fn pdf_overwrite_clears_source_markdown() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-clear-store", "ready", false, false);
    let source = source_markdown(&fixture, TITLE, "Saved markdown.");
    assert_success(&markdown_overwrite(&fixture, &source));
    assert!(note_source_markdown(&fixture).is_some());
    let stores_before = paper_stores(&fixture.vault);
    assert_eq!(stores_before.len(), 1);

    let pdf = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &pdf)
        .output()
        .expect("pdf overwrite");
    assert_success(&output);
    assert_eq!(
        note_source_markdown(&fixture),
        None,
        "non-Markdown overwrite clears the pointer:\n{}",
        note_body(&fixture)
    );
    assert!(
        stores_before[0].join("source.md").is_file(),
        "old store stays as history"
    );
}

#[test]
fn markdown_overwrite_ignored_catalog_warns_and_commits_source() {
    let fixture =
        filed_vault("bob-cli-overwrite-md-ignored-json", "ready", false, false);
    write_file(
        &fixture.vault.join(".gitignore"),
        ".bob/ref-sources/**/*.json\n",
    );
    commit_vault(&fixture.vault, "ignore source catalogs");
    let source = source_markdown(&fixture, TITLE, "Ignored catalog body.");
    let output = markdown_overwrite(&fixture, &source);
    assert_success(&output);
    let diagnostic = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        diagnostic.contains("code catalogs are ignored")
            && diagnostic.contains("!/.bob/ref-sources/**/*.json"),
        "ignored catalog must warn:\n{diagnostic}"
    );
    let pointer = note_source_markdown(&fixture).expect("pointer");
    assert!(fixture.vault.join(&pointer).is_file());
    let code = fixture
        .vault
        .join(&pointer)
        .parent()
        .unwrap()
        .join("code.json");
    assert!(code.is_file(), "catalog stays on disk");
    let tracked = stdout(&git_in(
        &fixture.vault,
        ["ls-files", "--", pointer.as_str(), &code.to_string_lossy()],
    ));
    assert!(
        tracked.contains(&pointer),
        "source.md is committed:\n{tracked}"
    );
    assert!(
        !tracked.contains("code.json"),
        "ignored catalog is omitted from the commit:\n{tracked}"
    );
}

#[test]
fn vault_note_same_day_overwrite_plain_markdown() {
    let fixture = filed_vault("bob-cli-overwrite-note", "ready", false, false);
    write_file(
        &fixture.vault.join("zk/harbor.md"),
        "---\nparent: [[sase]]\n---\n# Harbor\n\nA source note.\n",
    );
    git_in(&fixture.vault, ["add", "zk/harbor.md"]);
    git_in(&fixture.vault, ["commit", "-q", "-m", "source note"]);
    git_in(&fixture.vault, ["push", "-q", "origin", "master"]);
    let pdf = fixture.vault.join("lib/notes/harbor_261016.pdf");
    write_highlights_pdf(
        &pdf,
        concat!(
            "- status: ready\n",
            "- parent: sase\n",
            "- title: Harbor\n",
            "- id: harbor_261016\n",
            "- source_note: zk/harbor\n",
            "- captured: 2026-10-16\n",
        ),
    );
    let sync = bob_command()
        .args(["ref", "sync"])
        .arg(&pdf)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", FIXED_NOW)
        .output()
        .expect("sync vault snapshot");
    assert_success(&sync);
    git_in(&fixture.vault, ["add", "-A"]);
    git_in(&fixture.vault, ["commit", "-q", "-m", "file snapshot"]);
    git_in(&fixture.vault, ["push", "-q", "origin", "master"]);

    let render = fixture.temp.path().join("render-fixture.pdf");
    write_bare_pdf(&render, Some("Harbor"));
    let pandoc = write_fake_pandoc(fixture.temp.path());
    let dry = bob_command()
        .args([
            "ref",
            "create",
            "[[zk/harbor]]",
            "-M",
            "-f",
            "overwrite",
            "-d",
        ])
        .arg("-b")
        .arg(&fixture.vault)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", FIXED_NOW)
        .env("NO_COLOR", "1")
        .env("HOME", fixture.temp.path().join("home"))
        .env("XDG_STATE_HOME", fixture.temp.path().join("state"))
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            fixture.temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            fixture.temp.path().join("vault-sync.json"),
        )
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("vault-note overwrite dry-run");
    assert_success(&dry);
    assert!(
        stdout(&dry).contains("overwrite: notes/harbor_261016")
            && stdout(&dry).contains("writes: none"),
        "same-day vault overwrite dry-run:\n{}",
        stdout(&dry)
    );

    let output = bob_command()
        .args(["ref", "create", "[[zk/harbor]]", "-M", "-f", "overwrite"])
        .arg("-b")
        .arg(&fixture.vault)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", FIXED_NOW)
        .env("NO_COLOR", "1")
        .env("HOME", fixture.temp.path().join("home"))
        .env("XDG_STATE_HOME", fixture.temp.path().join("state"))
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            fixture.temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            fixture.temp.path().join("vault-sync.json"),
        )
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("FAKE_PANDOC_FIXTURE", &render)
        .output()
        .expect("vault-note overwrite");
    assert_success(&output);
    assert!(
        stdout(&output).contains("ok replaced Highlights-ready PDF")
            && stdout(&output).contains("overwrite: notes/harbor_261016"),
        "same-day vault overwrite:\n{}",
        stdout(&output)
    );
}

/// Renderer stubs for the snapshot profile. The fake pandoc keeps a copy of
/// the Markdown it was given, so a test can compare it with the saved source.
fn write_snapshot_renderer_stubs(dir: &Path) -> (PathBuf, PathBuf) {
    let pandoc = dir.join("fake-snapshot-pandoc.sh");
    write_executable(
        &pandoc,
        r#"#!/bin/sh
out=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then out="$arg"; fi
  prev="$arg"
done
if [ -z "$out" ]; then exit 0; fi
cp projected.md "$FAKE_PANDOC_INPUT"
printf '\\documentclass{article}\\begin{document}Hi\\end{document}\n' > "$out"
"#,
    );
    let xelatex = dir.join("fake-snapshot-xelatex.sh");
    write_executable(
        &xelatex,
        r#"#!/bin/sh
cp "$FAKE_XELATEX_PDF" note.pdf
printf 'fake log\n' > note.log
"#,
    );
    (pandoc, xelatex)
}

#[test]
fn vault_note_same_day_overwrite_preserves_the_markdown_it_rendered() {
    use image::{DynamicImage, ImageBuffer, ImageFormat, Rgb};
    use sha2::{Digest, Sha256};

    let fixture =
        filed_vault("bob-cli-overwrite-note-source", "ready", false, false);
    let vault = &fixture.vault;
    let note = vault.join("zk/harbor.md");
    let note_text = |body: &str| {
        format!(
            "---\nparent: [[sase]]\n---\n# Harbor\n\n{body}\n\n\
             ![[img/chart.webp]]\n\n![[img/broken.png]]\n\n\
             ![[img/gone.png]]\n"
        )
    };
    write_file(&note, &note_text("First version."));
    // Asset preparation prints a WebP as PNG and swaps an image it cannot
    // decode for a placeholder, so both change the projected Markdown.
    let mut webp = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(ImageBuffer::from_pixel(
        24,
        12,
        Rgb([40, 80, 120]),
    ))
    .write_to(&mut webp, ImageFormat::WebP)
    .expect("encode WebP");
    fs::create_dir_all(vault.join("img")).expect("create image directory");
    fs::write(vault.join("img/chart.webp"), webp.into_inner())
        .expect("write WebP");
    write_file(&vault.join("img/broken.png"), "not an image");
    commit_vault(vault, "source note with images");

    let (pandoc, xelatex) = write_snapshot_renderer_stubs(fixture.temp.path());
    let rendered_markdown = fixture.temp.path().join("rendered.md");
    let pdf = fixture.temp.path().join("snapshot.pdf");
    let run = |args: &[&str], pdf_title: &str| {
        // A new PDF per run keeps every overwrite a real change to commit.
        write_bare_pdf(&pdf, Some(pdf_title));
        let _ = fs::remove_file(&rendered_markdown);
        let output = bob_command()
            .args(["ref", "create", "[[zk/harbor]]"])
            .args(args)
            .arg("-b")
            .arg(vault)
            .env("BOB_DIR", vault)
            .env("BOB_NOW", FIXED_NOW)
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .env("HOME", fixture.temp.path().join("home"))
            .env("XDG_STATE_HOME", fixture.temp.path().join("state"))
            .env("XDG_CACHE_HOME", fixture.temp.path().join("cache"))
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                fixture.temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                fixture.temp.path().join("vault-sync.json"),
            )
            .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
            .env("BOB_PANDOC_COMMAND", &pandoc)
            .env("BOB_XELATEX_COMMAND", &xelatex)
            .env("FAKE_XELATEX_PDF", &pdf)
            .env("FAKE_PANDOC_INPUT", &rendered_markdown)
            .output()
            .expect("run vault-note snapshot");
        assert_success(&output);
        stdout(&output)
    };
    let reported_pointer = |report: &str| {
        report
            .lines()
            .find_map(|line| line.strip_prefix("source_markdown: "))
            .unwrap_or_else(|| panic!("no source_markdown line:\n{report}"))
            .to_string()
    };
    // The live note's pointer, after checking that it names an existing
    // store whose hash and bytes are those of the Markdown just rendered.
    let verified_pointer = || {
        let filed =
            fs::read_to_string(vault.join("ref/notes/harbor_261016.md"))
                .expect("read snapshot reference");
        let pointer = filed
            .lines()
            .find_map(|line| line.strip_prefix("source_markdown:"))
            .unwrap_or_else(|| panic!("no source_markdown field:\n{filed}"))
            .trim()
            .trim_matches('"')
            .to_string();
        let stored = fs::read(vault.join(&pointer)).expect("read saved source");
        assert_eq!(
            String::from_utf8_lossy(&stored),
            fs::read_to_string(&rendered_markdown).expect("rendered Markdown"),
            "the saved source must be the Markdown that was rendered"
        );
        let hash = hex::encode(Sha256::digest(&stored));
        assert_eq!(
            pointer,
            format!(
                ".bob/ref-sources/notes/harbor_261016--{}/source.md",
                &hash[..12]
            )
        );
        pointer
    };
    let stores = || {
        fs::read_dir(vault.join(".bob/ref-sources/notes"))
            .expect("list note stores")
            .count()
    };

    let created = run(&[], "Created");
    let pointer = verified_pointer();
    assert_eq!(reported_pointer(&created), pointer);
    let first_source = fs::read(vault.join(&pointer)).expect("created source");
    let first_text = String::from_utf8_lossy(&first_source);
    assert!(
        first_text.contains("assets/1.png")
            && first_text.contains(r"Missing image · img\/broken\.png"),
        "the fixture must change during asset preparation:\n{first_text}"
    );
    commit_if_dirty(vault, "file snapshot");

    // The same note overwritten on the same day saves the same bytes.
    let before = snapshot_tree(vault);
    let dry = run(&["-f", "overwrite", "-d"], "Same bytes");
    assert!(dry.contains("writes: none"), "{dry}");
    assert_eq!(reported_pointer(&dry), pointer);
    assert_eq!(snapshot_tree(vault), before, "a dry run writes nothing");
    let same = run(&["-f", "overwrite"], "Same bytes");
    assert!(same.contains("overwrite: notes/harbor_261016"), "{same}");
    assert_eq!(verified_pointer(), pointer);
    assert_eq!(stores(), 1, "unchanged bytes reuse the store");

    // A changed note gets a new store and leaves the old one as history.
    write_file(&note, &note_text("Second version."));
    commit_vault(vault, "edit source note");
    let dry = run(&["-f", "overwrite", "-d"], "New bytes");
    run(&["-f", "overwrite"], "New bytes");
    let new_pointer = verified_pointer();
    assert_ne!(new_pointer, pointer);
    assert_eq!(reported_pointer(&dry), new_pointer);
    assert_eq!(stores(), 2);
    assert_eq!(
        fs::read(vault.join(&pointer)).expect("old source"),
        first_source,
        "the old store must not change"
    );
}

#[test]
fn library_pdf_target_still_refuses_overwrite() {
    let fixture =
        filed_vault("bob-cli-overwrite-lib-target", "ready", false, false);
    let output = overwrite_command(&fixture, &fixture.pdf)
        .output()
        .expect("overwrite library PDF target");
    assert_eq!(
        output.status.code(),
        Some(1),
        "library PDF as TARGET must refuse:\n{}",
        format_output(&output)
    );
    let diagnostic = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        diagnostic.contains("already captured")
            || diagnostic.contains("original file"),
        "refusal must point at the original source:\n{diagnostic}"
    );
}

fn skip_pandoc_xelatex(test_name: &str) -> bool {
    let pandoc_available = Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pandoc_available || !xelatex_available {
        eprintln!("skipping {test_name}: pandoc/xelatex are required");
        return true;
    }
    false
}

fn task_line(vault: &Path, stem: &str) -> String {
    let parent =
        fs::read_to_string(vault.join("sase.md")).expect("read parent");
    parent
        .lines()
        .find(|line| line.contains(&format!("ref/papers/{stem}|")))
        .expect("reading task line")
        .to_string()
}

#[test]
fn overwrite_without_title_change_keeps_task_file_byte_identical() {
    let fixture =
        filed_vault("bob-cli-overwrite-alias-same", "ready", false, false);
    let parent_before =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .args(["-T", TITLE])
        .output()
        .expect("overwrite same title");
    assert_success(&output);
    let parent_after =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    assert_eq!(
        parent_after, parent_before,
        "an unchanged title keeps the task file byte-identical"
    );
    let report = stdout(&output);
    assert!(
        report.contains("task: kept sase.md ^ref-report [ ] ready"),
        "task line reports the final state:\n{report}"
    );
}

#[test]
fn overwrite_preserves_custom_task_alias() {
    let fixture =
        filed_vault("bob-cli-overwrite-alias-custom", "ready", false, false);
    let parent = fixture.vault.join("sase.md");
    let before = fs::read_to_string(&parent).expect("read parent");
    let customized = before.replacen("|Report]]", "|My custom alias]]", 1);
    assert!(
        customized != before,
        "fixture must carry the expected alias:\n{before}"
    );
    fs::write(&parent, &customized).expect("write custom alias");
    commit_vault(&fixture.vault, "customize task alias");
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .args(["-T", TITLE])
        .output()
        .expect("overwrite with custom alias");
    assert_success(&output);
    let after = fs::read_to_string(&parent).expect("read parent after");
    assert_eq!(
        after, customized,
        "an unchanged title keeps a custom alias verbatim"
    );
    assert!(
        after.contains("|My custom alias]]"),
        "custom alias survives:\n{after}"
    );
}

#[test]
fn overwrite_root_without_title_change_adds_no_version_suffix() {
    let fixture =
        filed_vault("bob-cli-overwrite-alias-root", "ready", false, false);
    let reread_source = source_pdf(&fixture, TITLE);
    let reread = reread_command(&fixture, &reread_source)
        .output()
        .expect("reread to v2");
    assert_success(&reread);
    commit_if_dirty(&fixture.vault, "file second reading");
    assert!(
        task_line(&fixture.vault, "report").contains("|Report]]"),
        "root starts without a suffix:\n{}",
        task_line(&fixture.vault, "report")
    );
    let parent_before =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    let output = overwrite_command(&fixture, &source_pdf(&fixture, TITLE))
        .args(["-N", STEM, "-T", TITLE])
        .output()
        .expect("overwrite root");
    assert_success(&output);
    let parent_after =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    assert_eq!(
        parent_after, parent_before,
        "overwriting the root without a title change rewrites no alias"
    );
    assert!(
        !parent_after.contains("Report (v1)"),
        "no version suffix is invented:\n{parent_after}"
    );
}

#[test]
fn overwrite_title_change_keeps_old_version_suffix() {
    let fixture =
        filed_vault("bob-cli-overwrite-alias-suffix", "ready", false, false);
    let reread = reread_command(&fixture, &source_pdf(&fixture, TITLE))
        .output()
        .expect("reread to v2");
    assert_success(&reread);
    commit_if_dirty(&fixture.vault, "file second reading");
    assert!(
        task_line(&fixture.vault, "report__v2").contains("|report (v2)]]"),
        "second reading carries its suffix:\n{}",
        task_line(&fixture.vault, "report__v2")
    );
    // Same-stem source selects the named member: identity comes from
    // the original file and its metadata, independently of `-N`.
    let output = overwrite_command(&fixture, &source_pdf(&fixture, TITLE))
        .args(["-N", "report__v2", "-T", "A Better Report"])
        .output()
        .expect("overwrite v2 with a new title");
    assert_success(&output);
    let parent =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    assert!(
        parent.contains("[[ref/papers/report__v2|A Better Report (v2)]]"),
        "the title change keeps the old suffix:\n{parent}"
    );
    let another = fixture.temp.path().join("another.pdf");
    write_bare_pdf(&another, Some(TITLE));
    let output = overwrite_command(&fixture, &another)
        .args(["-N", STEM, "-T", "Another Title"])
        .output()
        .expect("overwrite root with a new title");
    assert_success(&output);
    let parent =
        fs::read_to_string(fixture.vault.join("sase.md")).expect("parent");
    assert!(
        parent.contains("[[ref/papers/report|Another Title]]"),
        "a suffix-free alias gains none:\n{parent}"
    );
    assert!(
        !parent.contains("Another Title (v"),
        "no reading number is invented:\n{parent}"
    );
}

#[test]
fn overwrite_same_stem_source_selects_named_member() {
    let fixture =
        filed_vault("bob-cli-overwrite-same-stem", "ready", false, false);
    let reread = reread_command(&fixture, &source_pdf(&fixture, TITLE))
        .output()
        .expect("reread to v2");
    assert_success(&reread);
    commit_if_dirty(&fixture.vault, "file second reading");
    let root_before = task_line(&fixture.vault, "report");
    let v2_before = task_line(&fixture.vault, "report__v2");
    assert!(
        root_before.contains("^ref-report"),
        "root task address:\n{root_before}"
    );
    assert!(
        v2_before.contains("^ref-report-v2"),
        "v2 task address:\n{v2_before}"
    );
    let root_pdf_before = fs::read(fixture.vault.join("lib/papers/report.pdf"))
        .expect("root pdf");
    let v2_pdf_before =
        fs::read(fixture.vault.join("lib/papers/report__v2.pdf"))
            .expect("v2 pdf");

    // Dry run with the original same-stem source and filename-equal Info.
    let dry = overwrite_command(&fixture, &source_pdf(&fixture, TITLE))
        .args(["-N", "report__v2", "-d"])
        .output()
        .expect("dry-run same-stem overwrite");
    assert_success(&dry);
    let dry_report = stdout(&dry);
    assert!(
        dry_report.contains("overwrite: papers/report__v2")
            && dry_report.contains("writes: none"),
        "dry run selects v2:\n{dry_report}"
    );

    // Real run without a replacement title: v2 changes, root is untouched.
    let output = overwrite_command(&fixture, &source_pdf(&fixture, TITLE))
        .args(["-N", "report__v2"])
        .output()
        .expect("overwrite v2 from same-stem source");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("overwrite: papers/report__v2"),
        "real run selects v2:\n{report}"
    );
    assert_eq!(
        task_line(&fixture.vault, "report"),
        root_before,
        "root task stays byte-identical"
    );
    assert!(
        task_line(&fixture.vault, "report__v2").contains("^ref-report-v2"),
        "v2 task address is preserved:\n{}",
        task_line(&fixture.vault, "report__v2")
    );
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report.pdf"))
            .expect("root pdf after"),
        root_pdf_before,
        "root PDF is unchanged"
    );
    // Same-clock overwrite is idempotent now that every local-PDF route
    // stamps the minute-precision `captured`: v2 keeps its bytes and its
    // stamp, which proves the named member (not the root) was selected.
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report__v2.pdf"))
            .expect("v2 pdf after"),
        v2_pdf_before,
        "same-clock overwrite of v2 is idempotent"
    );
    let v2_marker = bob_command()
        .args(["highlights", "marker"])
        .arg(fixture.vault.join("lib/papers/report__v2.pdf"))
        .env("BOB_DIR", &fixture.vault)
        .output()
        .expect("read v2 marker");
    assert_success(&v2_marker);
    let v2_marker = stdout(&v2_marker);
    assert!(
        v2_marker.contains("- id: report__v2\n")
            && v2_marker.contains("- captured: 2026-10-16T12:00+0000\n"),
        "v2 keeps its stamp after the named overwrite:\n{v2_marker}"
    );

    // Absent Info title falls back to the file stem, not the `-N` stem.
    let bare = fixture.temp.path().join("report.pdf");
    write_bare_pdf(&bare, None);
    let output = overwrite_command(&fixture, &bare)
        .args(["-N", "report", "-T", TITLE])
        .output()
        .expect("overwrite root from bare same-stem source");
    assert_success(&output);
    assert!(
        stdout(&output).contains("overwrite: papers/report"),
        "bare same-stem source selects the root:\n{}",
        format_output(&output)
    );
}

#[test]
fn overwrite_reports_final_state_and_commit() {
    let fixture =
        filed_vault("bob-cli-overwrite-final-state", "ready", false, false);
    let source = source_pdf(&fixture, TITLE);
    let dry = overwrite_command(&fixture, &source)
        .args(["-s", "next", "-d"])
        .output()
        .expect("dry-run overwrite");
    assert_success(&dry);
    let dry_report = stdout(&dry);
    assert!(
        dry_report.contains("ok would replace Highlights-ready PDF")
            && dry_report
                .contains("overwrite: papers/report (next · 0 highlights)")
            && dry_report.contains("task: kept sase.md ^ref-report [*] next")
            && dry_report.contains("writes: none")
            && !dry_report.contains("sync: committed"),
        "dry run previews the final state:\n{dry_report}"
    );
    let output = overwrite_command(&fixture, &source)
        .arg("-s")
        .arg("next")
        .output()
        .expect("overwrite with -s next");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("ok replaced Highlights-ready PDF")
            && report
                .contains("overwrite: papers/report (next · 0 highlights)")
            && report.contains("task: kept sase.md ^ref-report [*] next")
            && report
                .lines()
                .any(|line| line.starts_with("sync: committed ")),
        "success reports the final task state and commit:\n{report}"
    );
}

#[test]
fn overwrite_kept_closed_task_reports_reopen_hint_inline() {
    let fixture =
        filed_vault("bob-cli-overwrite-kept-closed", "read", false, false);
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .output()
        .expect("overwrite kept closed task");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.lines().any(|line| {
            line == "task: kept sase.md ^ref-report [x] read · pass -s ready to reopen"
        }),
        "kept closed task carries the inline reopen hint:\n{report}"
    );
}

#[test]
fn local_pdf_overwrite_audio_extension_replaces_companion() {
    let fixture =
        filed_vault("bob-cli-overwrite-pdf-new-ext", "ready", true, false);
    let source = source_pdf(&fixture, TITLE);
    let replacement = fixture.temp.path().join("new.m4a");
    write_file(&replacement, "new audio");
    let output = overwrite_command(&fixture, &source)
        .arg("-a")
        .arg(&replacement)
        .output()
        .expect("overwrite with a differently-suffixed episode");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("audio: replaced lib/papers/report.m4a"),
        "replacement lands at the library stem with its own extension:\n{report}"
    );
    assert_eq!(
        fs::read(fixture.vault.join("lib/papers/report.m4a"))
            .expect("read replacement audio"),
        b"new audio",
        "replacement audio bytes"
    );
    assert!(
        !fixture.vault.join("lib/papers/report.mp3").exists(),
        "the old companion is removed in the same transaction"
    );
    let note = note_body(&fixture);
    assert!(
        note.contains("lib/papers/report.m4a")
            && !note.contains("lib/papers/report.mp3"),
        "the note embed points at the remaining companion:\n{note}"
    );
}

#[test]
fn overwrite_carries_aliases_topics_and_research() {
    let fixture =
        filed_vault("bob-cli-overwrite-user-fields", "ready", false, false);
    let note_path = fixture.vault.join(format!("ref/papers/{STEM}.md"));
    let note = fs::read_to_string(&note_path).expect("read note");
    let mut lines: Vec<String> = note.lines().map(str::to_string).collect();
    let fence = lines
        .iter()
        .position(|line| line == "---")
        .expect("frontmatter fence");
    // Markers are line-based: aliases and topics ride as inline lists.
    lines.insert(
        fence + 1,
        "aliases: [Report Alias]\ntopics: [rust]\nresearch: \"[[my-question]]\""
            .to_string(),
    );
    fs::write(&note_path, lines.join("\n") + "\n").expect("write fields");
    commit_vault(&fixture.vault, "add user fields");
    let restabilize = bob_command()
        .args(["ref", "scan", "-w"])
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", FIXED_NOW)
        .output()
        .expect("restabilize user fields");
    assert_success(&restabilize);
    commit_if_dirty(&fixture.vault, "sync user fields");
    let source = source_pdf(&fixture, TITLE);
    let output = overwrite_command(&fixture, &source)
        .output()
        .expect("overwrite with user fields");
    assert_success(&output);
    let marker = stdout(
        &bob_command()
            .args(["highlights", "marker"])
            .arg(&fixture.pdf)
            .env("BOB_DIR", &fixture.vault)
            .output()
            .expect("read marker"),
    );
    assert!(
        marker.contains("Report Alias")
            && marker.contains("rust")
            && marker.contains("my-question"),
        "the replacement marker carries the old user fields:\n{marker}"
    );
    let after = note_body(&fixture);
    assert!(
        after.contains("Report Alias")
            && after.contains("rust")
            && after.contains("my-question"),
        "the live note keeps the old user fields:\n{after}"
    );
}

#[test]
fn local_pdf_overwrite_listen_failure_after_narration_keeps_scratch() {
    let fixture =
        filed_vault("bob-cli-overwrite-listen-kept", "ready", false, false);
    // Break the scoped commit without touching the bundle: a failing
    // pre-commit hook means the executor fails after the narration is
    // finished. The hook lives in git config (untracked), so the vault
    // tree comparison below is unaffected.
    let hooks = fixture.temp.path().join("hooks");
    fs::create_dir_all(&hooks).expect("create hooks dir");
    write_executable(
        &hooks.join("pre-commit"),
        "#!/bin/sh\necho 'hook refuses the overwrite commit' >&2\nexit 1\n",
    );
    git_in(
        &fixture.vault,
        ["config", "core.hooksPath", path_str(&hooks)],
    );
    let before_tree = snapshot_tree(&fixture.vault);
    let source = source_pdf(&fixture, TITLE);
    let bin = write_fake_sase(fixture.temp.path());
    let log = fixture.temp.path().join("listen.log");
    let tmpdir = short_tmpdir();
    let output = overwrite_command(&fixture, &source)
        .arg("-L")
        .env("TMPDIR", tmpdir.path())
        .env("PATH", path_with_prefix(&bin))
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -o {audio}",
        )
        .env("FAKE_LISTEN_LOG", &log)
        .output()
        .expect("overwrite with failing commit");
    assert_ne!(
        output.status.code(),
        Some(0),
        "commit failure must fail:\n{}",
        format_output(&output)
    );
    let report = stdout(&output);
    let kept = report
        .lines()
        .find_map(|line| line.strip_prefix("kept: "))
        .expect("a finished narration is kept:\n{report}")
        .to_string();
    assert!(
        Path::new(&kept).is_file(),
        "the kept scratch episode survives:\n{report}"
    );
    assert_eq!(
        snapshot_tree(&fixture.vault),
        before_tree,
        "a narration failure after staging leaves the vault unchanged"
    );
    assert!(
        stderr(&output).contains("verify_failed"),
        "the commit failure surfaces its machine code:\n{}",
        format_output(&output)
    );
}

#[test]
fn local_pdf_overwrite_marker_failure_after_narration_keeps_scratch() {
    let fixture =
        filed_vault("bob-cli-overwrite-marker-kept", "ready", false, false);
    let before_tree = snapshot_tree(&fixture.vault);
    // Corrupt the staged PDF after narration so the post-listen marker read
    // fails under the preservation path. The command includes `{pdf}` so the
    // fake sees the staged path explicitly.
    let bin = fixture.temp.path().join("marker-bin");
    fs::create_dir_all(&bin).expect("fake bin");
    write_executable(
        &bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
audio_path=""
pdf_path=""
for arg in "$@"; do
  case "$arg" in *.mp3) audio_path="$arg" ;; *.pdf) pdf_path="$arg" ;; esac
done
if [ -n "$audio_path" ]; then printf 'ID3 fake episode' > "$audio_path"; fi
echo "audio:$audio_path" >> "$FAKE_LISTEN_LOG"
if [ -n "$pdf_path" ]; then printf 'corrupt' > "$pdf_path"; fi
"#,
    );
    let log = fixture.temp.path().join("listen.log");
    let source = source_pdf(&fixture, TITLE);
    let tmpdir = short_tmpdir();
    let output = overwrite_command(&fixture, &source)
        .arg("-L")
        .env("TMPDIR", tmpdir.path())
        .env("PATH", path_with_prefix(&bin))
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} {pdf} -o {audio}",
        )
        .env("FAKE_LISTEN_LOG", &log)
        .output()
        .expect("overwrite with corrupt staged PDF");
    assert_ne!(
        output.status.code(),
        Some(0),
        "marker failure must fail:\n{}",
        format_output(&output)
    );
    let report = stdout(&output);
    let kept = report
        .lines()
        .find_map(|line| line.strip_prefix("kept: "))
        .expect("a finished narration is kept:\n{report}")
        .to_string();
    assert!(
        Path::new(&kept).is_file(),
        "the kept scratch episode survives:\n{report}"
    );
    assert_eq!(
        fs::read(&kept).expect("kept audio"),
        b"ID3 fake episode",
        "kept audio bytes are intact"
    );
    assert_eq!(
        snapshot_tree(&fixture.vault),
        before_tree,
        "a marker failure after narration leaves the vault unchanged"
    );
}

#[test]
fn markdown_overwrite_keeps_play_link_for_kept_audio() {
    if skip_pandoc_xelatex("markdown overwrite Play link") {
        return;
    }
    let fixture =
        filed_vault("bob-cli-overwrite-md-play", "ready", true, false);
    let source = fixture.temp.path().join(format!("{STEM}.md"));
    write_file(
        &source,
        "# Report\n\n<div class=\"listen\">\n\n♫ **Brief audio edition** · 1 min · 1 chapter\n\n</div>\n\nReplacement body.\n",
    );
    let output = overwrite_command(&fixture, &source)
        .output()
        .expect("markdown overwrite with kept audio");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(
            "audio: kept lib/papers/report.mp3 (narrates the replaced capture; add -L to re-narrate)"
        ),
        "kept audio names the narrated capture:\n{report}"
    );
    let pdf = fs::read(&fixture.pdf).expect("read replacement PDF");
    let haystack = String::from_utf8_lossy(&pdf);
    assert!(
        haystack.contains("obsidian://open?vault=")
            && haystack.contains("report.mp3"),
        "the replacement keeps the Play link"
    );
}

#[test]
fn overwrite_refuses_gitignored_sidecar_file_as_dirty_paths() {
    let fixture =
        filed_vault("bob-cli-overwrite-ignored-sidecar", "ready", false, false);
    let sidecar = fixture.vault.join(format!("lib/papers/{STEM}.textbundle"));
    fs::create_dir_all(&sidecar).expect("sidecar dir");
    // A page heading with no annotation body is unannotated, so prepare
    // reaches dirty_paths instead of annotated_reference. Do not re-sync:
    // sync would copy the sidecar into the note as managed highlights.
    write_file(&sidecar.join("text.md"), "Report\n======\n\n## Page 1\n");
    write_file(&fixture.vault.join(".gitignore"), "*.tmp\n");
    commit_vault(&fixture.vault, "track sidecar and gitignore");

    let ignored = sidecar.join("secret.tmp");
    write_file(&ignored, "do not delete me\n");

    let before_tree = snapshot_tree(&fixture.vault);
    let before_head = stdout(&git_in(&fixture.vault, ["rev-parse", "HEAD"]))
        .trim()
        .to_string();
    let before_status = stdout(&git_in(
        &fixture.vault,
        ["status", "--porcelain=v1", "--untracked-files=all"],
    ));
    let before_intent = None;
    let output = overwrite_command(&fixture, &source_pdf(&fixture, TITLE))
        .output()
        .expect("overwrite with gitignored sidecar file");
    assert_eq!(
        output.status.code(),
        Some(2),
        "gitignored sidecar files must refuse dirty_paths:\n{}",
        format_output(&output)
    );
    let err = stderr(&output);
    assert!(
        err.contains("dirty_paths") && err.contains("secret.tmp"),
        "refusal must name the ignored sidecar file:\n{}",
        format_output(&output)
    );
    assert_readonly_refusal(
        &fixture,
        &before_tree,
        &before_head,
        &before_status,
        before_intent,
    );
    assert_eq!(
        fs::read_to_string(&ignored).expect("ignored sidecar file"),
        "do not delete me\n",
        "overwrite must not delete the gitignored sidecar file"
    );
}

pub(crate) fn snapshot_tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, current: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(current).expect("read snapshot") {
            let path = entry.expect("entry").path();
            if path.file_name().is_some_and(|name| name == ".git") {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push((
                    path.strip_prefix(root)
                        .expect("relative")
                        .to_string_lossy()
                        .into_owned(),
                    fs::read(&path).expect("read file"),
                ));
            }
        }
    }
    let mut files = Vec::new();
    walk(root, root, &mut files);
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}

const OVERWRITE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="80" viewBox="0 0 200 80">
  <rect width="200" height="80" fill="#f8f9fa"/>
  <text x="10" y="40">OverwriteVector</text>
</svg>
"##;

fn write_overwrite_svg_source(dir: &Path, with_sibling: bool) -> PathBuf {
    write_file(&dir.join("figure.svg"), OVERWRITE_SVG);
    if with_sibling {
        // Minimal 1x1 PNG sibling so the guard can swap without the adapter.
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00,
            0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
            0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE,
            0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
            0x38, 0xD3, 0xD1, 0x01, 0x00, 0x04, 0x00, 0x01, 0xDD, 0x34, 0xAF,
            0x0D, 0xFB, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
            0x42, 0x60, 0x82,
        ];
        fs::write(dir.join("figure.png"), png).expect("write sibling PNG");
    }
    let source = dir.join(format!("{STEM}.md"));
    write_file(
        &source,
        "# Report\n\nReplacement body with SVG.\n\n![Figure](figure.svg)\n",
    );
    source
}

#[test]
fn markdown_overwrite_reports_svg_vector_success() {
    if skip_pandoc_xelatex("markdown overwrite svg vector") {
        return;
    }
    let fixture =
        filed_vault("bob-cli-overwrite-svg-vector", "ready", false, false);
    let src_dir = fixture.temp.path().join("svg-vector-src");
    fs::create_dir_all(&src_dir).expect("create svg source dir");
    let source = write_overwrite_svg_source(&src_dir, false);
    let fake = FakeDiagrams::new(&fixture.temp, "fake-overwrite-svg");
    let output = overwrite_command(&fixture, &source)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .output()
        .expect("markdown overwrite with svg");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("ok replaced Highlights-ready PDF"),
        "overwrite must commit: {report}"
    );
    assert!(
        report.contains("svg: rendered 1 of 1 SVG images"),
        "vector success must emit svg line exactly once: {report}"
    );
    assert!(
        !report.contains("images:"),
        "vector success must not count as guard hit: {report}"
    );
    assert!(fake.called(), "adapter should run for svg overwrite");
    let request = fake.request();
    assert!(
        request.contains("OverwriteVector"),
        "original source-directory bytes must reach adapter: {request}"
    );
    assert!(
        request.contains("\"kind\": \"svg\"")
            || request.contains("\"kind\":\"svg\""),
        "svg kind must reach adapter: {request}"
    );
}

#[test]
fn markdown_overwrite_reports_svg_sibling_fallback() {
    if skip_pandoc_xelatex("markdown overwrite svg sibling") {
        return;
    }
    let fixture =
        filed_vault("bob-cli-overwrite-svg-sibling", "ready", false, false);
    let src_dir = fixture.temp.path().join("svg-sibling-src");
    fs::create_dir_all(&src_dir).expect("create svg source dir");
    let source = write_overwrite_svg_source(&src_dir, true);
    // Force the adapter to fail so the guard's sibling path applies.
    let fake = FakeDiagrams::new(&fixture.temp, "fake-overwrite-sibling");
    let output = overwrite_command(&fixture, &source)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_FAKE_DIAGRAMS_MODE", "fail-all")
        .output()
        .expect("markdown overwrite with failing svg");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("ok replaced Highlights-ready PDF"),
        "overwrite must commit: {report}"
    );
    assert!(
        report.contains("images: 1 SVG image printed from its sibling PNG"),
        "sibling fallback must emit images line: {report}"
    );
}

#[test]
fn markdown_overwrite_reports_svg_placeholder_warning() {
    if skip_pandoc_xelatex("markdown overwrite svg placeholder") {
        return;
    }
    let fixture =
        filed_vault("bob-cli-overwrite-svg-placeholder", "ready", false, false);
    let src_dir = fixture.temp.path().join("svg-placeholder-src");
    fs::create_dir_all(&src_dir).expect("create svg source dir");
    let source = write_overwrite_svg_source(&src_dir, false);
    let fake = FakeDiagrams::new(&fixture.temp, "fake-overwrite-placeholder");
    let output = overwrite_command(&fixture, &source)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_FAKE_DIAGRAMS_MODE", "fail-all")
        .output()
        .expect("markdown overwrite with unrenderable svg");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("ok replaced Highlights-ready PDF"),
        "overwrite must commit: {report}"
    );
    assert!(
        report.contains("images: 1 SVG image replaced with an Image not printable placeholder"),
        "placeholder must emit images line: {report}"
    );
    let combined =
        format!("{}{}", report, String::from_utf8_lossy(&output.stderr));
    assert!(
        combined.contains("warning:"),
        "placeholder must emit warning: {combined}"
    );
    assert!(
        combined.contains("figure.svg"),
        "warning must name original source file: {combined}"
    );
}
