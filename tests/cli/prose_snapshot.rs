//! `bob prose snapshot`: keeping a prose note's exact text.

use crate::support::*;
use fs2::FileExt;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const NOTE: &str = "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nOne two three.\n";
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
fn refusals_write_nothing() {
    let fixture = fixture(NOTE);
    write_file(
        &fixture.vault.join("work.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Work\n",
    );
    write_file(&fixture.vault.join("_conflicts/post.host.md"), NOTE);
    let sha = digest(NOTE.as_bytes());
    let cases: [(&[&str], &str, &str); 6] = [
        (
            &["post", "-w"],
            "reading-unavailable",
            "aren't available yet",
        ),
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
fn recover_cannot_combine_with_markdown_only() {
    let fixture = fixture(NOTE);
    let output = run(&mut prose(
        &fixture,
        &["snapshot", "post", "-r", "-m", "-f", "json"],
    ));
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let err = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        err.contains("cannot be used with") || err.contains("cannot be used"),
        "{err}"
    );
}
