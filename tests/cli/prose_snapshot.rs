//! `bob prose snapshot`: keeping a prose note's exact text.

use crate::support::*;
use fs2::FileExt;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const NOTE: &str = "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nOne two three.\n";
const READING_NOTE: &str = "---\nparent: [[sase]]\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nOne two three.\n";
const IGNORE: &str = "*\n!.gitignore\n!.gitattributes\n!*/\n!*.md\n*.tmp\n";
const IGNORE_RULE: &str = "!/.bob/prose-snapshots/**/*.json";
const ATTRIBUTES: &str = "* text=auto eol=lf\n";
const ATTRIBUTES_RULE: &str = ".bob/prose-snapshots/**/original.md -text";
const NOW: &str = "2026-12-13 20:12:00";

struct Fixture {
    temp: TempDir,
    vault: PathBuf,
}

fn fixture(note: &str) -> Fixture {
    let temp = TempDir::new("bob-cli-prose-snapshot");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("post.md"), note);
    Fixture { temp, vault }
}

fn reading_fixture(note: &str) -> Fixture {
    let fixture = fixture(note);
    write_file(
        &fixture.vault.join("sase.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# SASE\n",
    );
    fixture
}

fn reading_snapshot(fixture: &Fixture, args: &[&str]) -> Command {
    let mut command = prose(fixture, &["snapshot", "post", "-f", "json"]);
    command
        .args(args)
        .env("HOME", fixture.temp.path().join("home"))
        .env("XDG_STATE_HOME", fixture.temp.path().join("state"))
        .env("XDG_CACHE_HOME", fixture.temp.path().join("cache"));
    command
}

fn write_snapshot_renderer_stubs(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let pandoc = dir.join("fake-snapshot-pandoc.sh");
    write_executable(
        &pandoc,
        r##"#!/bin/sh
out=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then out="$arg"; fi
  prev="$arg"
done
cp projected.md "$FAKE_PANDOC_CAPTURE"
if [ -n "$FAKE_NOTE_RENAME_TO" ]; then
  mv "$FAKE_NOTE_PATH" "$FAKE_NOTE_RENAME_TO"
fi
printf '\\documentclass{article}\\begin{document}Hi\\end{document}\n' > "$out"
"##,
    );
    let xelatex = dir.join("fake-snapshot-xelatex.sh");
    write_executable(
        &xelatex,
        r##"#!/bin/sh
cp "$FAKE_XELATEX_PDF" note.pdf
printf 'fake log\\n' > note.log
"##,
    );
    let pdf = dir.join("fake.pdf");
    write_bare_pdf(&pdf);
    (pandoc, xelatex, pdf)
}

fn write_bare_pdf(path: &Path) {
    use lopdf::{dictionary, Document, Object, Stream};
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fake PDF parent");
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
    doc.save(path).expect("write fake renderer PDF");
}

fn seed_filed_reading(fixture: &Fixture, stem: &str) {
    let pdf = fixture.vault.join(format!("lib/notes/{stem}.pdf"));
    write_bare_pdf(&pdf);
    write_file(
        &fixture.vault.join("sase.md"),
        &format!(
            "---\ntype: \"[[area]]\"\n---\n\n# SASE\n\n- [ ] #task #ref [[ref/notes/{stem}]] [created:: 2026-12-13] ^ref-{stem}\n"
        ),
    );
    write_file(
        &fixture.vault.join(format!("ref/notes/{stem}.md")),
        &format!(
            "---\ntype: \"[[ref]]\"\nid: {stem}\ntitle: Draft\nstatus: ready\nsource_note: \"[[post]]\"\nsource_pdf: lib/notes/{stem}.pdf\nparent: \"[[sase]]\"\ncaptured: 2026-12-13T19:00:00+0000\n---\n\n# Draft\n"
        ),
    );
}

/// A committed vault whose Git rules are the ones given.
fn git_fixture(
    note: &str,
    ignore_rule: bool,
    attributes_rule: bool,
) -> Fixture {
    let fixture = fixture(note);
    let rule = |wanted: bool, rule: &str| {
        if wanted {
            format!("{rule}\n")
        } else {
            String::new()
        }
    };
    write_file(
        &fixture.vault.join(".gitignore"),
        &format!("{IGNORE}{}", rule(ignore_rule, IGNORE_RULE)),
    );
    write_file(
        &fixture.vault.join(".gitattributes"),
        &format!("{ATTRIBUTES}{}", rule(attributes_rule, ATTRIBUTES_RULE)),
    );
    git_in(&fixture.vault, ["init", "-q"]);
    git_in(&fixture.vault, ["config", "user.name", "Test"]);
    git_in(&fixture.vault, ["config", "user.email", "test@example.com"]);
    git_in(&fixture.vault, ["add", "."]);
    git_in(&fixture.vault, ["commit", "-qm", "start"]);
    fixture
}

fn prose(fixture: &Fixture, args: &[&str]) -> Command {
    let mut command = bob_command();
    command
        .arg("prose")
        .args(args)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1");
    command
}

/// `bob prose snapshot post -m ARGS -f json`.
fn snapshot(fixture: &Fixture, args: &[&str]) -> Command {
    let mut command = prose(fixture, &["snapshot", "post", "-m", "-f", "json"]);
    command.args(args);
    command
}

fn run(command: &mut Command) -> Output {
    command.output().expect("run bob prose snapshot")
}

fn report(output: &Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("parse JSON ({error}):\n{}", format_output(output))
    })
}

fn kept(fixture: &Fixture, args: &[&str]) -> Value {
    let mut command = snapshot(fixture, args);
    command.arg("-w");
    let output = run(&mut command);
    assert_success(&output);
    report(&output)
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn versions(vault: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(vault.join(".bob/prose-snapshots/post"))
    else {
        return Vec::new();
    };
    let mut versions = entries
        .map(|entry| entry.expect("store entry").path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    versions.sort();
    versions
}

fn warnings(value: &Value) -> Vec<String> {
    value["warnings"]
        .as_array()
        .expect("warnings array")
        .iter()
        .map(|warning| warning.as_str().expect("warning text").to_string())
        .collect()
}

#[test]
fn previews_then_keeps_the_exact_bytes() {
    let fixture = fixture(NOTE);
    let sha = digest(NOTE.as_bytes());

    let output = run(&mut snapshot(&fixture, &[]));
    assert_success(&output);
    assert!(stderr(&output).is_empty(), "{}", format_output(&output));
    let preview = report(&output);
    assert_eq!(preview["schema_version"], 1);
    assert_eq!(preview["command"], "prose.snapshot");
    assert_eq!(preview["written"], false);
    assert_eq!(preview["note"], "post.md");
    assert_eq!(preview["version"]["id"], Value::Null);
    assert_eq!(preview["version"]["captured"], Value::Null);
    assert_eq!(preview["version"]["ordinal"], 1);
    assert_eq!(preview["version"]["created"], false);
    assert_eq!(preview["version"]["unchanged"], false);
    assert_eq!(preview["version"]["sha256"], sha);
    assert_eq!(preview["version"]["previous"], Value::Null);
    assert_eq!(preview["reading"]["state"], "skipped");
    assert_eq!(preview["sync"], "none");
    assert_eq!(preview["error"], Value::Null);
    assert!(
        !fixture.vault.join(".bob").exists(),
        "a preview writes nothing"
    );

    let output = run(&mut snapshot(&fixture, &["-w", "-l", "  first cut  "]));
    assert_success(&output);
    let value = report(&output);
    let id = format!("2026-12-13_2012--{}", &sha[..12]);
    assert_eq!(value["written"], true);
    assert_eq!(value["version"]["id"], id);
    assert_eq!(value["version"]["created"], true);
    assert_eq!(value["version"]["label"], "first cut");
    assert_eq!(value["sync"], "not_git");
    let event: Value = serde_json::from_str(stderr(&output).trim())
        .expect("one JSON event on stderr");
    assert_eq!(event["event"], "version_kept");
    assert_eq!(event["id"], id);
    assert_eq!(event["ordinal"], 1);

    let directory = versions(&fixture.vault).pop().expect("one version");
    assert!(directory.ends_with(&id));
    assert_eq!(
        fs::read(directory.join("original.md")).unwrap(),
        NOTE.as_bytes()
    );
    let manifest: Value = serde_json::from_slice(
        &fs::read(directory.join("snapshot.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["schema_version"], 1);
    assert_eq!(manifest["id"], id);
    assert_eq!(manifest["note"], "post.md");
    assert_eq!(manifest["note_created"], "2026-10-01");
    assert_eq!(manifest["label"], "first cut");
    assert_eq!(manifest["sha256"], sha);
    assert_eq!(manifest["mode"], "markdown_only");
    assert!(!manifest["host"].as_str().unwrap().is_empty());
    assert!(manifest["captured"]
        .as_str()
        .unwrap()
        .starts_with("2026-12-13T20:12:00"));
    assert!(manifest.get("recovered").is_none());

    // The count is the Prose Card's, and the note is untouched.
    let outline = run(&mut prose(&fixture, &["outline", "post", "-f", "json"]));
    assert_success(&outline);
    let outline = report(&outline);
    assert_eq!(manifest["words"], outline["words"]);
    assert_eq!(value["version"]["words"], outline["words"]);
    assert_eq!(outline["snapshots"]["live"]["changed"], false);
    assert_eq!(
        fs::read_to_string(fixture.vault.join("post.md")).unwrap(),
        NOTE
    );
}

#[test]
fn unchanged_text_writes_nothing_and_names_the_version() {
    let fixture = fixture(NOTE);
    let first = kept(&fixture, &["-l", "first"]);

    let again = kept(&fixture, &["-l", "second"]);
    assert_eq!(again["written"], false);
    assert_eq!(again["version"]["id"], first["version"]["id"]);
    assert_eq!(again["version"]["ordinal"], 1);
    assert_eq!(again["version"]["unchanged"], true);
    assert_eq!(again["version"]["created"], false);
    assert_eq!(again["version"]["label"], "first");
    assert_eq!(again["sync"], "none");
    assert!(warnings(&again)[0].starts_with("label not applied"));
    assert_eq!(versions(&fixture.vault).len(), 1);

    let preview = run(&mut snapshot(&fixture, &[]));
    assert_success(&preview);
    assert_eq!(report(&preview)["version"]["unchanged"], true);

    let human = run(&mut prose(&fixture, &["snapshot", "post", "-m", "-w"]));
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains("Unchanged since v1"), "{text}");
    assert!(text.contains("Nothing new to keep."), "{text}");
}

#[test]
fn each_change_is_a_new_version_and_old_ones_never_change() {
    let fixture = fixture(NOTE);
    let first = kept(&fixture, &[]);
    let first_dir = versions(&fixture.vault).pop().unwrap();
    let frozen = |directory: &Path| {
        ["original.md", "snapshot.json"].map(|name| {
            let path = directory.join(name);
            (
                fs::read(&path).unwrap(),
                fs::metadata(&path).unwrap().modified().unwrap(),
            )
        })
    };
    let before = frozen(&first_dir);

    write_file(
        &fixture.vault.join("post.md"),
        &format!("{NOTE}\nFour five.\n"),
    );
    let mut command = snapshot(&fixture, &["--label", "longer", "-w"]);
    command.env("BOB_NOW", "2026-12-13 20:13:00");
    let second = run(&mut command);
    assert_success(&second);
    let second = report(&second);
    assert_eq!(second["version"]["ordinal"], 2, "{second}");
    assert_eq!(second["version"]["words_delta"], 2);
    assert_eq!(second["version"]["previous"]["ordinal"], 1);
    assert_eq!(second["version"]["previous"]["id"], first["version"]["id"]);

    // Going back to earlier text is still a new version of the history.
    write_file(&fixture.vault.join("post.md"), NOTE);
    let mut command = snapshot(&fixture, &["-w"]);
    command.env("BOB_NOW", "2026-12-13 20:14:00");
    let third = run(&mut command);
    assert_success(&third);
    let third = report(&third);
    assert_eq!(third["version"]["ordinal"], 3, "{third}");
    assert_eq!(third["version"]["created"], true);
    assert_eq!(third["version"]["words_delta"], -2);

    // Formatting rewrites the note; the kept text stays as it was.
    assert_success(&run(&mut prose(&fixture, &["format", "post"])));
    assert_success(&run(&mut prose(&fixture, &["snapshots", "post"])));
    assert_eq!(frozen(&first_dir), before);
}

#[test]
fn versions_kept_within_one_second_stay_in_the_order_they_were_kept() {
    let fixture = fixture(NOTE);
    let mut texts = Vec::new();
    for ordinal in 1..=4 {
        let text = format!("{NOTE}\n{}\n", "More words. ".repeat(ordinal));
        write_file(&fixture.vault.join("post.md"), &text);
        // Every write sees the same clock.
        let output = run(&mut snapshot(&fixture, &["-w"]));
        assert_success(&output);
        let kept = report(&output);
        assert_eq!(kept["version"]["ordinal"], ordinal, "{kept}");
        texts.push(digest(text.as_bytes())[..12].to_string());
    }
    let output =
        run(&mut prose(&fixture, &["snapshots", "post", "-f", "json"]));
    assert_success(&output);
    let history = report(&output);
    let mut versions =
        history["notes"][0]["versions"].as_array().unwrap().clone();
    versions.sort_by_key(|version| version["ordinal"].as_u64());
    let kept: Vec<_> = versions
        .iter()
        .map(|version| version["id"].as_str().unwrap()[17..].to_string())
        .collect();
    assert_eq!(kept, texts, "{history}");
}

#[test]
fn refusals_write_nothing() {
    let fixture = fixture(NOTE);
    write_file(
        &fixture.vault.join("work.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Work\n",
    );
    write_file(&fixture.vault.join("_conflicts/post.host.md"), NOTE);
    let sha = digest(NOTE.as_bytes());
    let cases: [(&[&str], &str, &str); 5] = [
        (&["work", "-m", "-w"], "not-prose", "bob prose adopt work"),
        (
            &["post", "-m", "-w", "-e", &"0".repeat(64)],
            "stale-text",
            "save the note and try again",
        ),
        (
            &["post", "-m", "-w", "-l", "two\nlines"],
            "label-multiline",
            "one line",
        ),
        (
            &["_conflicts/post.host.md", "-m", "-w"],
            "conflict-copy",
            "sync conflict copy",
        ),
        (&["missing", "-m", "-w"], "note-not-found", "missing"),
    ];
    for (args, code, message) in cases {
        let mut command = prose(&fixture, &["snapshot"]);
        command.args(args).args(["-f", "json"]);
        let output = run(&mut command);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let value = report(&output);
        assert_eq!(value["written"], false, "{value}");
        assert_eq!(value["version"], Value::Null, "{value}");
        assert_eq!(value["error"]["code"], code, "{value}");
        let said = value["error"]["message"].as_str().unwrap();
        assert!(said.contains(message), "{value}");

        let mut command = prose(&fixture, &["snapshot"]);
        command.args(args);
        let output = run(&mut command);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        assert!(stdout(&output).is_empty(), "{}", format_output(&output));
        assert!(stderr(&output).contains(message), "{}", stderr(&output));
    }
    assert!(!fixture.vault.join(".bob").exists());

    let matching = kept(&fixture, &["-e", &sha.to_uppercase()]);
    assert_eq!(matching["written"], true);
}

#[test]
fn a_kept_version_is_committed_alone() {
    let fixture = git_fixture(NOTE, true, true);
    write_file(&fixture.vault.join("staged.md"), "staged\n");
    git_in(&fixture.vault, ["add", "staged.md"]);
    write_file(&fixture.vault.join("dirty.md"), "dirty\n");

    let value = kept(&fixture, &[]);
    assert_eq!(value["sync"], "committed", "{value}");
    assert!(warnings(&value).is_empty(), "{value}");
    let shown = stdout(&git_in(
        &fixture.vault,
        ["show", "--name-only", "--format=%s", "HEAD"],
    ));
    let mut lines = shown.lines().filter(|line| !line.is_empty());
    assert_eq!(lines.next(), Some("prose: snapshot post v1"));
    let id = value["version"]["id"].as_str().unwrap();
    let mut files = lines.collect::<Vec<_>>();
    files.sort_unstable();
    assert_eq!(
        files,
        [
            format!(".bob/prose-snapshots/post/{id}/original.md"),
            format!(".bob/prose-snapshots/post/{id}/snapshot.json"),
        ]
    );
    let status = stdout(&git_in(&fixture.vault, ["status", "--porcelain"]));
    assert!(status.contains("A  staged.md"), "{status}");
    assert!(status.contains("?? dirty.md"), "{status}");
}

#[test]
fn a_missing_vault_git_line_is_named_and_the_text_is_still_kept() {
    for (ignore_rule, attributes_rule) in
        [(false, true), (true, false), (false, false)]
    {
        let fixture = git_fixture(NOTE, ignore_rule, attributes_rule);
        let head = stdout(&git_in(&fixture.vault, ["rev-parse", "HEAD"]));
        let preview = run(&mut snapshot(&fixture, &[]));
        assert_success(&preview);
        let preview = warnings(&report(&preview));

        let value = kept(&fixture, &[]);
        assert_eq!(value["written"], true);
        assert_eq!(value["sync"], "pending", "{value}");
        let told = warnings(&value);
        assert_eq!(told, preview);
        let missing = [!ignore_rule, !attributes_rule]
            .iter()
            .filter(|missing| **missing)
            .count();
        assert_eq!(told.len(), missing, "{value}");
        for (wanted, rule) in [
            (!ignore_rule, IGNORE_RULE),
            (!attributes_rule, ATTRIBUTES_RULE),
        ] {
            assert_eq!(
                told.iter().any(|warning| warning.contains(rule)),
                wanted,
                "{value}"
            );
        }
        assert_eq!(versions(&fixture.vault).len(), 1);
        assert_eq!(
            stdout(&git_in(&fixture.vault, ["rev-parse", "HEAD"])),
            head
        );
    }
}

#[test]
fn a_running_vault_sync_leaves_the_commit_for_later() {
    let fixture = git_fixture(NOTE, true, true);
    let lock_path = fixture.temp.path().join("vault-sync.lock");
    let lock = fs::File::create(&lock_path).expect("create lock");
    lock.lock_exclusive().expect("hold the vault sync lock");

    let mut command = snapshot(&fixture, &["-w"]);
    command.env("BOB_VAULT_SYNC_LOCK_FILE", &lock_path);
    let output = run(&mut command);
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["written"], true);
    assert_eq!(value["sync"], "pending", "{value}");
    assert!(warnings(&value).is_empty(), "{value}");
    assert_eq!(versions(&fixture.vault).len(), 1);
    let log = stdout(&git_in(&fixture.vault, ["log", "--format=%s"]));
    assert_eq!(log.trim(), "start");
}

#[test]
fn crlf_text_survives_a_clone_with_its_digest() {
    let note = NOTE.replace('\n', "\r\n");
    let fixture = git_fixture(&note, true, true);
    let value = kept(&fixture, &[]);
    assert_eq!(value["sync"], "committed", "{value}");

    let clone = fixture.temp.path().join("clone");
    git(["clone", "-q", path_str(&fixture.vault), path_str(&clone)]);
    let id = value["version"]["id"].as_str().unwrap();
    let cloned = fs::read(
        clone.join(format!(".bob/prose-snapshots/post/{id}/original.md")),
    )
    .expect("cloned snapshot text");
    assert_eq!(cloned, note.as_bytes());
    assert_eq!(value["version"]["sha256"], digest(&cloned));
}

#[test]
fn two_processes_at_once_keep_one_version() {
    let fixture = fixture(NOTE);
    let children = [(), ()].map(|()| {
        snapshot(&fixture, &["-w"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn bob prose snapshot")
    });
    let mut written = 0;
    for child in children {
        let output = child.wait_with_output().expect("wait for bob");
        assert_success(&output);
        let value = report(&output);
        assert_eq!(value["version"]["ordinal"], 1, "{value}");
        written += usize::from(value["written"] == true);
    }
    assert_eq!(written, 1);
    assert_eq!(versions(&fixture.vault).len(), 1);
}

#[test]
fn reading_preview_uses_the_normal_parent_and_writes_nothing() {
    let fixture = reading_fixture(READING_NOTE);
    let output = run(&mut reading_snapshot(&fixture, &[]));
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["reading"]["state"], "would_file", "{value}");
    assert_eq!(value["reading"]["task"]["note"], "sase.md", "{value}");
    assert_eq!(value["reading"]["task"]["block_id"], Value::Null);
    assert_eq!(value["version"]["ordinal"], 1);
    assert_eq!(value["version"]["id"], Value::Null);
    assert!(!fixture.vault.join(".bob").exists());
    assert!(!fixture.vault.join("xlib").exists());
    assert!(!fixture.vault.join("ref").exists());
}

#[test]
fn failed_reading_copy_can_retry_the_archived_bytes_after_the_note_moves() {
    let fixture = reading_fixture(READING_NOTE);
    let archived = run(&mut reading_snapshot(&fixture, &["-m", "-w"]));
    assert_success(&archived);
    let archived = report(&archived);
    let id = archived["version"]["id"].as_str().unwrap().to_string();
    let original = versions(&fixture.vault).pop().unwrap();
    let (pandoc, xelatex, pdf) =
        write_snapshot_renderer_stubs(fixture.temp.path());
    let failed_capture = fixture.temp.path().join("failed-projected.md");

    let failed = run(reading_snapshot(&fixture, &["-s", "v1", "-w"])
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("BOB_XELATEX_COMMAND", "/missing/bob-test-xelatex")
        .env("FAKE_PANDOC_CAPTURE", &failed_capture)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0"));
    assert_eq!(failed.status.code(), Some(1), "{}", format_output(&failed));
    let failed = report(&failed);
    assert_eq!(failed["version"]["id"], id);
    assert_eq!(failed["reading"]["state"], "failed", "{failed}");
    assert_eq!(failed["reading"]["error"]["code"], "reading_copy_failed");
    assert_eq!(
        fs::read(original.join("original.md")).unwrap(),
        READING_NOTE.as_bytes()
    );

    let captured = fixture.temp.path().join("captured-projected.md");
    let moved_note = fixture.vault.join("post-renamed.md");
    let retried = run(reading_snapshot(&fixture, &["-s", "v1", "-w"])
        .env("BOB_PANDOC_COMMAND", pandoc)
        .env("BOB_XELATEX_COMMAND", xelatex)
        .env("FAKE_XELATEX_PDF", pdf)
        .env("FAKE_PANDOC_CAPTURE", &captured)
        .env("FAKE_NOTE_PATH", fixture.vault.join("post.md"))
        .env("FAKE_NOTE_RENAME_TO", &moved_note)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0"));
    assert_success(&retried);
    let retried = report(&retried);
    assert_eq!(retried["reading"]["state"], "queued", "{retried}");
    assert_eq!(fs::read(&moved_note).unwrap(), READING_NOTE.as_bytes());
    let rendered = fs::read_to_string(captured).unwrap();
    assert!(
        rendered.contains("One two three"),
        "renderer must receive archived bytes:\n{rendered}"
    );
    assert_eq!(
        fs::read(original.join("original.md")).unwrap(),
        READING_NOTE.as_bytes()
    );
}

#[test]
fn markdown_only_first_does_not_consume_a_same_day_reading_name() {
    let fixture = reading_fixture(READING_NOTE);
    seed_filed_reading(&fixture, "post_261213");
    let markdown = run(&mut reading_snapshot(&fixture, &["-m", "-w"]));
    assert_success(&markdown);
    assert_eq!(report(&markdown)["reading"]["state"], "skipped");

    let (pandoc, xelatex, pdf) =
        write_snapshot_renderer_stubs(fixture.temp.path());
    let captured = fixture.temp.path().join("captured-projected.md");
    let render_env = |mut command: Command| {
        command
            .env("BOB_PANDOC_COMMAND", &pandoc)
            .env("BOB_XELATEX_COMMAND", &xelatex)
            .env("FAKE_XELATEX_PDF", &pdf)
            .env("FAKE_PANDOC_CAPTURE", &captured)
            .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0");
        command
    };

    write_file(
        &fixture.vault.join("post.md"),
        &READING_NOTE.replace("One two three.", "Four five six."),
    );
    let first = run(&mut render_env(reading_snapshot(&fixture, &["-w"])));
    assert_success(&first);
    assert_eq!(report(&first)["version"]["ordinal"], 3);
    assert_eq!(report(&first)["reading"]["state"], "queued");
    assert!(fixture.vault.join("lib/notes/post_261213.pdf").is_file());
    assert!(fixture
        .vault
        .join("xlib/notes/post_261213__v2.pdf")
        .is_file());

    write_file(
        &fixture.vault.join("post.md"),
        &READING_NOTE.replace("One two three.", "Seven eight nine."),
    );
    let second = run(&mut reading_snapshot(&fixture, &["-m", "-w"]));
    assert_success(&second);
    assert_eq!(report(&second)["version"]["ordinal"], 4);
    assert_eq!(report(&second)["reading"]["state"], "skipped");

    let versions = versions(&fixture.vault);
    assert_eq!(versions.len(), 3);
    let modes = versions
        .iter()
        .map(|directory| {
            let manifest: Value = serde_json::from_slice(
                &fs::read(directory.join("snapshot.json")).unwrap(),
            )
            .unwrap();
            manifest["mode"].as_str().unwrap().to_string()
        })
        .collect::<Vec<_>>();
    assert_eq!(modes, ["markdown_only", "reading", "markdown_only"]);
}

#[test]
fn plain_ref_create_archives_prose_before_rendering() {
    let fixture = reading_fixture(READING_NOTE);
    let output = run(bob_command()
        .arg("ref")
        .arg("create")
        .arg("[[post]]")
        .arg("-P")
        .arg("sase")
        .arg("-b")
        .arg(&fixture.vault)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", NOW)
        .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc")
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0"));
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stdout(&output).contains("snapshot: kept v1"),
        "{}",
        format_output(&output)
    );
    let directory = versions(&fixture.vault).pop().expect("archived prose");
    assert_eq!(
        fs::read(directory.join("original.md")).unwrap(),
        READING_NOTE.as_bytes()
    );
    let manifest: Value = serde_json::from_slice(
        &fs::read(directory.join("snapshot.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["mode"], "reading");
}

#[test]
fn plain_ref_create_archives_prose_in_a_symlinked_vault() {
    let fixture = reading_fixture(READING_NOTE);
    let link = fixture.temp.path().join("linked-vault");
    std::os::unix::fs::symlink(&fixture.vault, &link).expect("link the vault");
    let output = run(bob_command()
        .args(["ref", "create", "[[post]]", "-P", "sase", "-b"])
        .arg(&link)
        .env("BOB_DIR", &link)
        .env("BOB_NOW", NOW)
        .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc")
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0"));
    assert!(
        stdout(&output).contains("snapshot: kept v1"),
        "{}",
        format_output(&output)
    );
    let directory = versions(&fixture.vault).pop().expect("archived prose");
    assert_eq!(
        fs::read(directory.join("original.md")).unwrap(),
        READING_NOTE.as_bytes()
    );
}

#[test]
fn new_same_day_version_rereads_stick_to_the_latest_task_home() {
    let source = READING_NOTE.replace("[[sase]]", "[[other]]");
    let fixture = reading_fixture(&source);
    write_file(
        &fixture.vault.join("other.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Other\n",
    );
    seed_filed_reading(&fixture, "post_261213");
    let indexed = bob_command()
        .args(["ref", "list", "-f", "json", "-b"])
        .arg(&fixture.vault)
        .output()
        .expect("index the seed reading");
    assert_success(&indexed);
    assert!(
        stdout(&indexed).contains("sase.md"),
        "seed reading should resolve its task home:\n{}",
        stdout(&indexed)
    );
    write_file(
        &fixture.vault.join("post.md"),
        &source.replace("One two three.", "Four five six."),
    );
    let (pandoc, xelatex, pdf) =
        write_snapshot_renderer_stubs(fixture.temp.path());
    let output = run(reading_snapshot(&fixture, &["-w"])
        .env("BOB_PANDOC_COMMAND", pandoc)
        .env("BOB_XELATEX_COMMAND", xelatex)
        .env("FAKE_XELATEX_PDF", pdf)
        .env(
            "FAKE_PANDOC_CAPTURE",
            fixture.temp.path().join("projected.md"),
        )
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0"));
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["version"]["ordinal"], 2);
    assert_eq!(value["reading"]["state"], "queued", "{value}");
    let queued_pdf = fixture.vault.join("xlib/notes/post_261213__v2.pdf");
    assert!(queued_pdf.is_file(), "{}", format_output(&output));

    let marker = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&queued_pdf)
        .arg("-b")
        .arg(&fixture.vault)
        .output()
        .expect("read the reread marker");
    assert_success(&marker);
    assert!(
        stdout(&marker).contains("- parent: sase\n"),
        "sticky task home should win over the live note's parent:\n{}",
        stdout(&marker)
    );
}

#[test]
fn a_closed_task_home_falls_back_to_the_normal_parent_and_says_so() {
    let source = READING_NOTE.replace("[[sase]]", "[[other]]");
    let fixture = reading_fixture(&source);
    write_file(
        &fixture.vault.join("other.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Other\n",
    );
    seed_filed_reading(&fixture, "post_261213");
    let open = run(&mut reading_snapshot(&fixture, &[]));
    assert_success(&open);
    let open = report(&open);
    assert_eq!(open["reading"]["task"]["note"], "sase.md", "{open}");
    assert!(warnings(&open).is_empty(), "{open}");

    let home = fixture.vault.join("sase.md");
    let closed = fs::read_to_string(&home).unwrap().replace(
        "type: \"[[area]]\"",
        "type: \"[[project]]\"\nparent: \"[[other]]\"\nstatus: done",
    );
    write_file(&home, &closed);
    let output = run(&mut reading_snapshot(&fixture, &[]));
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["reading"]["state"], "would_file", "{value}");
    assert_eq!(value["reading"]["task"]["note"], "other.md", "{value}");
    assert!(
        warnings(&value).iter().any(|warning| {
            warning.contains("sase.md") && warning.contains("other.md")
        }),
        "{value}"
    );
}

#[test]
fn a_queued_reading_copy_counts_as_made_and_is_not_printed_twice() {
    let fixture = reading_fixture(READING_NOTE);
    let (pandoc, xelatex, pdf) =
        write_snapshot_renderer_stubs(fixture.temp.path());
    let output = run(reading_snapshot(&fixture, &["-w"])
        .env("BOB_PANDOC_COMMAND", pandoc)
        .env("BOB_XELATEX_COMMAND", xelatex)
        .env("FAKE_XELATEX_PDF", pdf)
        .env(
            "FAKE_PANDOC_CAPTURE",
            fixture.temp.path().join("projected.md"),
        )
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0"));
    assert_success(&output);
    assert_eq!(report(&output)["reading"]["state"], "queued");
    let queued = fixture.vault.join("xlib/notes/post_261213.pdf");
    let printed = fs::read(&queued).expect("queued reading copy");
    let pending = |fixture: &Fixture| {
        let history =
            run(&mut prose(fixture, &["snapshots", "post", "-f", "json"]));
        assert_success(&history);
        report(&history)["notes"][0]["versions"][0]["pending"].clone()
    };
    assert_eq!(pending(&fixture), "queued");

    // A second render would fail here: the renderers are gone.
    let again = run(reading_snapshot(&fixture, &["-w"])
        .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc"));
    assert_success(&again);
    assert_eq!(report(&again)["reading"]["state"], "queued");
    assert_eq!(fs::read(&queued).unwrap(), printed);

    // Dropped from the queue, the text has no reading copy and can retry.
    fs::remove_file(&queued).unwrap();
    assert_eq!(pending(&fixture), Value::Null);
    let retry = run(&mut reading_snapshot(&fixture, &[]));
    assert_eq!(report(&retry)["reading"]["state"], "would_file");

    // The same version made on another host is not printed again here.
    let manifest_path = versions(&fixture.vault)
        .pop()
        .expect("kept version")
        .join("snapshot.json");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["host"] = "another-host".into();
    write_file(&manifest_path, &manifest.to_string());
    assert_eq!(pending(&fixture), "elsewhere");
    let elsewhere = run(reading_snapshot(&fixture, &["-w"])
        .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc"));
    assert_success(&elsewhere);
    assert_eq!(report(&elsewhere)["reading"]["state"], "elsewhere");
}

/// `bob prose snapshot post ARGS -f json` that prints with the stub renderers
/// and leaves the copy it makes waiting in the intake queue.
fn queued_snapshot(fixture: &Fixture, args: &[&str]) -> Command {
    let mut command = filing_snapshot(fixture, args);
    command.env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0");
    command
}

fn pending_states(fixture: &Fixture) -> Vec<Value> {
    let history =
        run(&mut prose(fixture, &["snapshots", "post", "-f", "json"]));
    assert_success(&history);
    report(&history)["notes"][0]["versions"]
        .as_array()
        .expect("versions")
        .iter()
        .map(|version| version["pending"].clone())
        .collect()
}

#[test]
fn a_second_same_day_version_never_replaces_the_first_ones_queued_copy() {
    let fixture = reading_fixture(READING_NOTE);
    let first = run(&mut queued_snapshot(&fixture, &["-w"]));
    assert_success(&first);
    assert_eq!(report(&first)["reading"]["state"], "queued");
    let base = fixture.vault.join("xlib/notes/post_261213.pdf");
    // The stub renderer prints the same bytes every time, so the file itself
    // is compared: installing a copy always makes a new one.
    let printed = || {
        let metadata = fs::metadata(&base).expect("first queued copy");
        (
            std::os::unix::fs::MetadataExt::ino(&metadata),
            fs::read(&base).unwrap(),
        )
    };
    let first_copy = printed();

    write_file(
        &fixture.vault.join("post.md"),
        &READING_NOTE.replace("One two three.", "Four five six."),
    );
    let second = run(&mut queued_snapshot(&fixture, &["-w"]));
    assert_success(&second);
    let second = report(&second);
    assert_eq!(second["version"]["ordinal"], 2);
    assert_eq!(second["reading"]["state"], "queued", "{second}");
    assert_eq!(printed(), first_copy, "v1's copy was replaced");
    let reread = fixture.vault.join("xlib/notes/post_261213__v2.pdf");
    assert!(reread.is_file(), "v2 must take the next name");
    let marker = bob_command()
        .args(["highlights", "marker"])
        .arg(&reread)
        .arg("-b")
        .arg(&fixture.vault)
        .output()
        .expect("read the second copy's marker");
    assert_success(&marker);
    assert!(
        stdout(&marker).contains("- id: post_261213__v2\n"),
        "{}",
        stdout(&marker)
    );
    assert_eq!(pending_states(&fixture), ["queued", "queued"]);

    // Retrying v1 finds its copy still waiting, so it prints nothing.
    let retry = run(queued_snapshot(&fixture, &["-s", "v1", "-w"])
        .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc"));
    assert_success(&retry);
    assert_eq!(report(&retry)["reading"]["state"], "queued");

    // Another copy of the same text takes the name after that.
    let again = run(&mut queued_snapshot(&fixture, &["-a", "-w"]));
    assert_success(&again);
    assert_eq!(report(&again)["reading"]["state"], "queued");
    assert!(fixture
        .vault
        .join("xlib/notes/post_261213__v3.pdf")
        .is_file());
    assert_eq!(printed(), first_copy);
}

#[test]
fn two_versions_printed_at_once_take_two_names() {
    let fixture = reading_fixture(READING_NOTE);
    let printing = fixture.temp.path().join("printing");
    let go = fixture.temp.path().join("go");
    // Both commands are built first: building one writes the stub renderers.
    let mut first = queued_snapshot(&fixture, &["-w"]);
    let mut second = queued_snapshot(&fixture, &["-w"]);
    let slow = fixture.temp.path().join("slow-pandoc.sh");
    write_executable(
        &slow,
        &format!(
            "#!/bin/sh\n: > {printing}\nleft=1200\nwhile [ ! -e {go} ] && [ $left -gt 0 ]; do sleep 0.05; left=$((left-1)); done\nexec {pandoc} \"$@\"\n",
            printing = shell_single_quote(path_str(&printing)),
            go = shell_single_quote(path_str(&go)),
            pandoc = shell_single_quote(path_str(
                &fixture.temp.path().join("fake-snapshot-pandoc.sh")
            )),
        ),
    );
    let first = first
        .env("BOB_PANDOC_COMMAND", &slow)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the first print");
    wait_for(&printing);

    // v1 has its name and is still rendering when v2 is kept and printed.
    write_file(
        &fixture.vault.join("post.md"),
        &READING_NOTE.replace("One two three.", "Four five six."),
    );
    let second = second
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the second print");
    std::thread::sleep(std::time::Duration::from_millis(500));
    fs::write(&go, "").expect("let the first print finish");
    let first = first.wait_with_output().expect("wait for the first");
    let second = second.wait_with_output().expect("wait for the second");
    assert_success(&first);
    assert_success(&second);
    assert_eq!(report(&first)["reading"]["state"], "queued");
    assert_eq!(report(&second)["reading"]["state"], "queued");
    assert!(fixture.vault.join("xlib/notes/post_261213.pdf").is_file());
    assert!(fixture
        .vault
        .join("xlib/notes/post_261213__v2.pdf")
        .is_file());
    assert_eq!(pending_states(&fixture), ["queued", "queued"]);
}

#[test]
fn queued_same_day_copies_file_as_one_family() {
    let fixture = synced_reading_fixture(READING_NOTE);
    let first = run(&mut queued_snapshot(&fixture, &["-w"]));
    assert_success(&first);
    write_file(
        &fixture.vault.join("post.md"),
        &READING_NOTE.replace("One two three.", "Four five six."),
    );
    let second = run(&mut queued_snapshot(&fixture, &["-w"]));
    assert_success(&second);

    let scan = run(bob_command()
        .args(["ref", "scan", "-i"])
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("XDG_STATE_HOME", fixture.temp.path().join("state")));
    assert_success(&scan);
    assert!(
        stdout(&scan).contains("intake: filed 2 · queued 0"),
        "{}",
        format_output(&scan)
    );
    let reread =
        fs::read_to_string(fixture.vault.join("ref/notes/post_261213__v2.md"))
            .expect("the second copy is filed under its reserved name");
    assert!(
        reread.contains("earlier:\n  - \"[[ref/notes/post_261213|v1"),
        "the second copy must name the first as its earlier reading:\n{reread}"
    );
    let history =
        run(&mut prose(&fixture, &["snapshots", "post", "-f", "json"]));
    assert_success(&history);
    let readings = report(&history)["notes"][0]["versions"]
        .as_array()
        .expect("versions")
        .iter()
        .map(|version| version["readings"][0]["path"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        readings,
        ["ref/notes/post_261213.md", "ref/notes/post_261213__v2.md"]
    );
}

#[test]
fn ref_create_force_names_the_queued_copy_it_replaces() {
    let fixture = reading_fixture(READING_NOTE);
    write_file(
        &fixture.vault.join("other.md"),
        "---\nparent: \"[[sase]]\"\n---\n\n# Other\n\nPlain words.\n",
    );
    let (pandoc, xelatex, pdf) =
        write_snapshot_renderer_stubs(fixture.temp.path());
    let create_with = |extra: &[&str]| {
        run(bob_command()
            .args(["ref", "create", "other", "-P", "sase", "-f"])
            .args(extra)
            .arg("-b")
            .arg(&fixture.vault)
            .env("BOB_DIR", &fixture.vault)
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .env("BOB_PANDOC_COMMAND", &pandoc)
            .env("BOB_XELATEX_COMMAND", &xelatex)
            .env("FAKE_XELATEX_PDF", &pdf)
            .env(
                "FAKE_PANDOC_CAPTURE",
                fixture.temp.path().join("projected.md"),
            )
            .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0"))
    };
    let create = || create_with(&[]);
    let queued = fixture.vault.join("xlib/notes/other_261213.pdf");
    let first = create();
    assert_success(&first);
    assert!(queued.is_file(), "{}", format_output(&first));
    assert!(
        !stdout(&first).contains("replaced queued"),
        "{}",
        format_output(&first)
    );

    let preview = create_with(&["-d"]);
    assert_success(&preview);
    assert!(
        stdout(&preview)
            .contains(&format!("would replace queued {}\n", queued.display())),
        "{}",
        format_output(&preview)
    );

    let second = create();
    assert_success(&second);
    assert!(
        stdout(&second)
            .contains(&format!("replaced queued {}\n", queued.display())),
        "{}",
        format_output(&second)
    );
    assert!(!fixture
        .vault
        .join("xlib/notes/other_261213__v2.pdf")
        .exists());
}

/// A `git` for the front of `PATH` that first does what another process could
/// do right then: put `files` in the vault. Bob runs git after it reads the
/// history and before it takes the reading lock.
fn git_that_first_adds(fixture: &Fixture, files: &Path) -> String {
    let bin = fixture.temp.path().join("git-bin");
    fs::create_dir_all(&bin).expect("create git stub directory");
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|directory| directory.join("git"))
        .find(|path| path.is_file())
        .expect("git on PATH");
    let once = fixture.temp.path().join("git-was-called");
    write_executable(
        &bin.join("git"),
        &format!(
            "#!/bin/sh\nif [ ! -e {once} ]; then\n  : > {once}\n  cp -R {files}/. {vault}/\nfi\nexec {real} \"$@\"\n",
            once = shell_single_quote(path_str(&once)),
            files = shell_single_quote(path_str(files)),
            vault = shell_single_quote(path_str(&fixture.vault)),
            real = shell_single_quote(path_str(&real)),
        ),
    );
    path_with_prefix(&bin)
}

#[test]
fn a_copy_filed_just_before_the_lock_is_not_printed_again() {
    let fixture = reading_fixture(READING_NOTE);
    let kept = run(&mut reading_snapshot(&fixture, &["-m", "-w"]));
    assert_success(&kept);
    let elsewhere = fixture.temp.path().join("other-process");
    add_reading(
        &elsewhere,
        "post_261213",
        READING_NOTE.as_bytes(),
        "2026-12-13T20:12:30+0000",
    );
    let output = run(reading_snapshot(&fixture, &["-w"])
        .env("PATH", git_that_first_adds(&fixture, &elsewhere))
        // A second print would fail here: there is nothing to print with.
        .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc")
        .env("BOB_XELATEX_COMMAND", "/missing/bob-test-xelatex"));
    assert!(
        fixture.temp.path().join("git-was-called").exists(),
        "bob must call git between the history and the lock:\n{}",
        format_output(&output)
    );
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["reading"]["state"], "exists", "{value}");
    assert_eq!(
        value["reading"]["ref"], "ref/notes/post_261213.md",
        "{value}"
    );
    assert_eq!(versions(&fixture.vault).len(), 1);

    // Asking for another copy still tries to print one.
    let again = run(reading_snapshot(&fixture, &["-a", "-w"])
        .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc")
        .env("BOB_XELATEX_COMMAND", "/missing/bob-test-xelatex"));
    assert_eq!(report(&again)["reading"]["state"], "failed");
}

/// A reading fixture whose vault syncs with a remote, so a copy is filed here
/// instead of waiting in the intake queue.
fn synced_reading_fixture(note: &str) -> Fixture {
    let temp = TempDir::new("bob-cli-prose-snapshot");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    write_file(&vault.join("post.md"), note);
    write_file(
        &vault.join("sase.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# SASE\n",
    );
    write_file(
        &vault.join(".gitignore"),
        &format!("/xlib/\n.write.lock\n{IGNORE_RULE}\n"),
    );
    write_file(
        &vault.join(".gitattributes"),
        &format!("{ATTRIBUTES_RULE}\n"),
    );
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-qm", "seed"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    Fixture { temp, vault }
}

/// `bob prose snapshot post ARGS -f json` that prints with the stub renderers
/// and files the copy it makes.
fn filing_snapshot(fixture: &Fixture, args: &[&str]) -> Command {
    let (pandoc, xelatex, pdf) =
        write_snapshot_renderer_stubs(fixture.temp.path());
    let mut command = reading_snapshot(fixture, args);
    command
        .env("BOB_PANDOC_COMMAND", pandoc)
        .env("BOB_XELATEX_COMMAND", xelatex)
        .env("FAKE_XELATEX_PDF", pdf)
        .env(
            "FAKE_PANDOC_CAPTURE",
            fixture.temp.path().join("projected.md"),
        )
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1");
    command
}

fn wait_for(path: &Path) {
    let started = std::time::Instant::now();
    while !path.exists() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "timed out waiting for {}",
            path.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn a_second_process_is_busy_until_the_copy_is_filed_then_finds_it() {
    let fixture = synced_reading_fixture(READING_NOTE);
    let printing = fixture.temp.path().join("printing");
    let go = fixture.temp.path().join("go");
    let mut first = filing_snapshot(&fixture, &["-w"]);
    let slow = fixture.temp.path().join("slow-pandoc.sh");
    write_executable(
        &slow,
        &format!(
            "#!/bin/sh\n: > {printing}\nleft=1200\nwhile [ ! -e {go} ] && [ $left -gt 0 ]; do sleep 0.05; left=$((left-1)); done\nexec {pandoc} \"$@\"\n",
            printing = shell_single_quote(path_str(&printing)),
            go = shell_single_quote(path_str(&go)),
            pandoc = shell_single_quote(path_str(
                &fixture.temp.path().join("fake-snapshot-pandoc.sh")
            )),
        ),
    );
    let first = first
        .env("BOB_PANDOC_COMMAND", &slow)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the first snapshot");
    wait_for(&printing);

    let second = run(reading_snapshot(&fixture, &["-w"])
        .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc"));
    fs::write(&go, "").expect("let the first snapshot finish");
    let first = first.wait_with_output().expect("wait for the first");
    assert_eq!(second.status.code(), Some(1), "{}", format_output(&second));
    let second = report(&second);
    assert_eq!(second["reading"]["state"], "busy", "{second}");
    assert_eq!(second["reading"]["error"]["code"], "reading_busy");
    assert_eq!(second["written"], false);

    assert_success(&first);
    let first = report(&first);
    assert_eq!(first["reading"]["state"], "filed", "{first}");

    let third = run(reading_snapshot(&fixture, &["-w"])
        .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc"));
    assert_success(&third);
    let third = report(&third);
    assert_eq!(third["reading"]["state"], "exists", "{third}");
    assert_eq!(third["reading"]["ref"], first["reading"]["ref"]);
    assert_eq!(
        fs::read_dir(fixture.vault.join("ref/notes"))
            .unwrap()
            .count(),
        1
    );
}

#[test]
#[cfg_attr(not(debug_assertions), ignore)]
fn the_library_is_never_indexed_for_a_preview_and_at_most_once_for_a_write() {
    let fixture = synced_reading_fixture(READING_NOTE);
    let log = fixture.temp.path().join("index-builds");
    let builds = |command: &mut Command| {
        let _ = fs::remove_file(&log);
        let output = run(command.env("BOB_REF_INDEX_TEST_LOG", &log));
        assert_success(&output);
        let count = fs::read_to_string(&log)
            .map(|text| text.lines().count())
            .unwrap_or_default();
        (report(&output), count)
    };
    // The counter counts: a plain listing indexes the library.
    fs::create_dir_all(fixture.vault.join("ref")).unwrap();
    let listed = run(bob_command()
        .args(["ref", "list", "-f", "json", "-b"])
        .arg(&fixture.vault)
        .env("BOB_REF_INDEX_TEST_LOG", &log));
    assert_success(&listed);
    assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 1);

    let mut names = Vec::new();
    for text in ["One two three.", "Four five six.", "Seven eight nine."] {
        write_file(
            &fixture.vault.join("post.md"),
            &READING_NOTE.replace("One two three.", text),
        );
        let (preview, count) = builds(&mut reading_snapshot(&fixture, &[]));
        assert_eq!(preview["reading"]["state"], "would_file", "{preview}");
        assert_eq!(preview["reading"]["task"]["note"], "sase.md");
        assert_eq!(count, 0, "a preview must not index the library");

        let (written, count) = builds(&mut filing_snapshot(&fixture, &["-w"]));
        assert_eq!(written["reading"]["state"], "filed", "{written}");
        assert!(count <= 1, "a write indexed the library {count} times");
        names.push(written["reading"]["ref"].as_str().unwrap().to_string());
    }
    // Same-day copies keep the names `bob ref create -f` gives them.
    assert_eq!(
        names,
        [
            "ref/notes/post_261213.md",
            "ref/notes/post_261213__v2.md",
            "ref/notes/post_261213__v3.md",
        ]
    );
}

#[test]
fn the_newest_reading_with_a_pdf_decides_where_the_task_goes() {
    let source = READING_NOTE.replace("[[sase]]", "[[other]]");
    let fixture = reading_fixture(&source);
    for home in ["other", "later"] {
        write_file(
            &fixture.vault.join(format!("{home}.md")),
            "---\ntype: \"[[area]]\"\n---\n\n# Home\n",
        );
    }
    let reading = |stem: &str, parent: &str, pdf: &str, captured: &str| {
        write_file(
            &fixture.vault.join(format!("ref/notes/{stem}.md")),
            &format!(
                "---\ntype: \"[[ref]]\"\nsource_note: \"[[post]]\"\n{pdf}parent: \"[[{parent}]]\"\ncaptured: {captured}\n---\n\n# Draft\n"
            ),
        );
    };
    let home = || {
        let output = run(&mut reading_snapshot(&fixture, &[]));
        assert_success(&output);
        let value = report(&output);
        assert!(warnings(&value).is_empty(), "{value}");
        value["reading"]["task"]["note"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(home(), "other.md");
    // Names sort one way and capture times the other.
    reading(
        "post_b",
        "sase",
        "source_pdf: lib/notes/post_b.pdf\n",
        "2026-12-11T08:00:00+0000",
    );
    assert_eq!(home(), "sase.md");
    reading(
        "post_a",
        "later",
        "source_pdf: lib/notes/post_a.pdf\n",
        "2026-12-12T08:00:00+0000",
    );
    assert_eq!(home(), "later.md");
    // An old capture with no PDF of its own never held this note's tasks.
    reading("post_c", "other", "", "2026-12-13T08:00:00+0000");
    assert_eq!(home(), "later.md");
}

#[test]
fn a_preview_still_reports_parents_it_cannot_use() {
    let fixture = reading_fixture(READING_NOTE);
    let unknown = run(&mut reading_snapshot(&fixture, &["-P", "nowhere"]));
    assert_eq!(
        unknown.status.code(),
        Some(1),
        "{}",
        format_output(&unknown)
    );
    let unknown = report(&unknown);
    assert_eq!(unknown["reading"]["state"], "failed", "{unknown}");
    assert_eq!(unknown["reading"]["error"]["code"], "invalid_parent");

    write_file(&fixture.vault.join("post.md"), NOTE);
    let missing = run(&mut reading_snapshot(&fixture, &[]));
    assert_eq!(
        missing.status.code(),
        Some(1),
        "{}",
        format_output(&missing)
    );
    let missing = report(&missing);
    assert_eq!(missing["reading"]["state"], "failed", "{missing}");
    assert_eq!(missing["reading"]["error"]["code"], "missing_parent");
}

#[test]
fn a_preview_puts_what_the_pdf_will_miss_in_its_warnings() {
    let fixture = reading_fixture(&format!("{READING_NOTE}\n![[gone.png]]\n"));
    // `report` parses all of stdout, so a stray line would fail here.
    let value = report(&run(&mut reading_snapshot(&fixture, &[])));
    assert_eq!(value["reading"]["state"], "would_file", "{value}");
    assert!(
        warnings(&value)
            .iter()
            .any(|warning| warning.contains("gone.png")),
        "{value}"
    );
}

fn recover(fixture: &Fixture, args: &[&str]) -> Command {
    let mut command = prose(fixture, &["snapshot", "post", "-r", "-f", "json"]);
    command.args(args);
    command
}

fn add_reading(vault: &Path, stem: &str, bytes: &[u8], captured: &str) {
    let source_hash = digest(bytes);
    let pointer =
        format!(".bob/ref-sources/notes/{stem}--111111111111/source.md");
    write_file(
        &vault.join(format!("ref/notes/{stem}.md")),
        &format!(
            "---\nsource_note: \"[[post]]\"\nsource_markdown: \"{pointer}\"\ncreated: {captured}\n---\n\n# Reading\n"
        ),
    );
    write_file(
        &vault.join(format!(
            ".bob/ref-sources/notes/{stem}--111111111111/code.json"
        )),
        &serde_json::json!({
            "version": 1,
            "captured_at": captured,
            "route": "plain_note",
            "source": {
                "sha256": source_hash,
                "bytes": bytes.len(),
                "origin": "post.md",
                "source_note": "post",
                "source_note_sha256": source_hash
            },
            "pdf": { "path": format!("lib/{stem}.pdf"), "sha256": "pdf" },
            "renderer": { "bob": "test", "pandoc": "test" },
            "blocks": [],
            "links": []
        })
        .to_string(),
    );
}

const TEXT_A: &str = "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nAlpha words stay.\n";
const TEXT_B: &str = "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nBeta words replaced them.\n";
const TEXT_C: &str = "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nGamma is live now.\n";

fn history_with_two_old_blobs() -> Fixture {
    let fixture = git_fixture(TEXT_A, true, true);
    write_file(&fixture.vault.join("post.md"), TEXT_B);
    git_in(&fixture.vault, ["add", "post.md"]);
    git_in(&fixture.vault, ["commit", "-qm", "second"]);
    write_file(&fixture.vault.join("post.md"), TEXT_C);
    git_in(&fixture.vault, ["add", "post.md"]);
    git_in(&fixture.vault, ["commit", "-qm", "third"]);
    fixture
}

#[test]
fn recover_previews_then_keeps_two_matching_reading_copies() {
    let fixture = history_with_two_old_blobs();
    add_reading(
        &fixture.vault,
        "read-a",
        TEXT_A.as_bytes(),
        "2026-12-10T10:00:00-04:00",
    );
    add_reading(
        &fixture.vault,
        "read-b",
        TEXT_B.as_bytes(),
        "2026-12-11T11:00:00-04:00",
    );

    let preview = run(&mut recover(&fixture, &[]));
    assert_success(&preview);
    let preview = report(&preview);
    assert_eq!(preview["command"], "prose.snapshot");
    assert_eq!(preview["written"], false);
    assert_eq!(preview["recover"]["matched"].as_array().unwrap().len(), 2);
    assert!(preview["recover"]["unmatched"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(
        !fixture.vault.join(".bob/prose-snapshots").exists(),
        "a preview writes no versions"
    );

    let output = run(&mut recover(&fixture, &["-w"]));
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["written"], true, "{value}");
    assert_eq!(value["sync"], "committed", "{value}");
    let matched = value["recover"]["matched"].as_array().unwrap();
    assert_eq!(matched.len(), 2, "{value}");
    assert!(matched.iter().all(|row| row["created"] == true), "{value}");
    let ordinals: Vec<u64> = matched
        .iter()
        .map(|row| row["ordinal"].as_u64().unwrap())
        .collect();
    assert_ne!(ordinals[0], ordinals[1], "{value}");

    let stored = versions(&fixture.vault);
    assert_eq!(stored.len(), 2);
    for directory in &stored {
        let original = fs::read(directory.join("original.md")).unwrap();
        assert!(original == TEXT_A.as_bytes() || original == TEXT_B.as_bytes());
        let manifest: Value = serde_json::from_slice(
            &fs::read(directory.join("snapshot.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["mode"], "reading");
        let recovered = manifest["recovered"].as_str().unwrap();
        assert_eq!(recovered.len(), 40, "{manifest}");
        assert!(recovered.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    let shown = stdout(&git_in(
        &fixture.vault,
        ["show", "--format=%s", "--name-only", "HEAD"],
    ));
    assert!(
        shown.lines().next() == Some("prose: recover post (2 versions)"),
        "{shown}"
    );

    let again = run(&mut recover(&fixture, &["-w"]));
    assert_success(&again);
    let again = report(&again);
    assert_eq!(again["written"], false, "{again}");
    assert!(
        again["recover"]["matched"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["created"] == false),
        "{again}"
    );
    assert_eq!(versions(&fixture.vault).len(), 2);

    let history =
        run(&mut prose(&fixture, &["snapshots", "post", "-f", "json"]));
    assert_success(&history);
    let history = report(&history);
    let rows = history["notes"][0]["versions"].as_array().unwrap();
    let kept: Vec<_> =
        rows.iter().filter(|row| row["text"] == "kept").collect();
    assert_eq!(kept.len(), 2, "{history}");
    assert!(
        kept.iter().any(|row| {
            row["readings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|reading| reading["path"] == "ref/notes/read-a.md")
        }),
        "{history}"
    );
}

#[test]
fn recover_reports_a_reading_copy_with_no_matching_blob() {
    let fixture = git_fixture(TEXT_C, true, true);
    add_reading(
        &fixture.vault,
        "missing",
        TEXT_A.as_bytes(),
        "2026-12-10T10:00:00-04:00",
    );
    let output = run(&mut recover(&fixture, &["-w"]));
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["written"], false, "{value}");
    assert!(value["recover"]["matched"].as_array().unwrap().is_empty());
    let unmatched = &value["recover"]["unmatched"][0];
    assert_eq!(unmatched["reference"], "ref/notes/missing.md");
    assert!(
        unmatched["reason"]
            .as_str()
            .unwrap()
            .contains("no git blob matches"),
        "{value}"
    );
    assert!(versions(&fixture.vault).is_empty());
}

#[test]
fn recover_on_a_shallow_clone_leaves_old_copies_unmatched() {
    let source = history_with_two_old_blobs();
    let clone = source.temp.path().join("clone");
    git([
        "clone",
        "-q",
        "--depth",
        "1",
        "--no-local",
        path_str(&source.vault),
        path_str(&clone),
    ]);
    add_reading(
        &clone,
        "read-a",
        TEXT_A.as_bytes(),
        "2026-12-10T10:00:00-04:00",
    );
    let shallow = Fixture {
        temp: source.temp,
        vault: clone,
    };

    let output = run(&mut recover(&shallow, &["-w"]));
    assert_success(&output);
    let value = report(&output);
    assert_eq!(value["written"], false, "{value}");
    assert!(
        value["recover"]["matched"].as_array().unwrap().is_empty(),
        "{value}"
    );
    assert!(
        value["recover"]["unmatched"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| {
                row["reason"]
                    .as_str()
                    .unwrap()
                    .contains("no git blob matches")
            }),
        "{value}"
    );
}

#[test]
fn recover_cannot_combine_with_snapshot_write_options() {
    let fixture = fixture(NOTE);
    for args in [
        &["snapshot", "post", "-r", "-m", "-f", "json"][..],
        &["snapshot", "post", "-r", "-a", "-f", "json"][..],
        &["snapshot", "post", "-r", "-P", "sase", "-f", "json"][..],
        &["snapshot", "post", "-r", "-s", "v1", "-f", "json"][..],
    ] {
        let output = run(&mut prose(&fixture, args));
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let err = format!("{}{}", stdout(&output), stderr(&output));
        assert!(
            err.contains("cannot be used with")
                || err.contains("cannot be used"),
            "{err}"
        );
    }
}
