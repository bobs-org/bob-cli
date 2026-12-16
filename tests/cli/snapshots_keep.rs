//! `bob snapshots keep`: keep a note's exact source set and commit it
//! through the guarded vault Git, in scratch vaults that are their own Git
//! roots (or, for the guard, nested inside another repository).

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Output;

const NOW: &str = "2026-12-15 09:40:00";
const IGNORE: &str = "*\n!.gitignore\n!.gitattributes\n!*/\n!*.md\n*.tmp\n";
const NOTES_RULES: (&str, &str) = (
    "!/.bob/snapshots/**/*.json\n",
    ".bob/snapshots/**/*.md -text\n",
);
const PROSE_RULES: (&str, &str) = (
    "!/.bob/prose-snapshots/**/*.json\n",
    ".bob/prose-snapshots/**/original.md -text\n",
);
const AREA: &str = "---\ntype: \"[[area]]\"\n---\n# Area\n";
const HOST: &str = "---\nparent: \"[[Area]]\"\ncreated: 2026-12-01T09:00\n---\n# Host\n\nIntro line.\n\n![[part]]\n\n- [ ] Open task\n";
const PART: &str = "# Part\n\nEmbedded words.\n";
const PROSE: &str = "---\ntype: \"[[prose]]\"\nparent: \"[[Area]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nOne two three.\n";

struct Fixture {
    temp: TempDir,
    vault: PathBuf,
}

impl Fixture {
    fn bare() -> Self {
        let temp = TempDir::new("bob-cli-snapshots-keep");
        let vault = temp.path().join("vault");
        fs::create_dir_all(&vault).expect("create vault");
        let fixture = Self { temp, vault };
        fixture.write("Area.md", AREA);
        fixture.write("notes/host.md", HOST);
        fixture.write("notes/part.md", PART);
        fixture
    }

    /// A vault that is its own Git root, with the notes store's Git rules
    /// when `rules` is set, and everything committed.
    fn git(rules: bool) -> Self {
        let fixture = Self::bare();
        let (ignore, attributes) = if rules { NOTES_RULES } else { ("", "") };
        fixture
            .write(".gitignore", &format!("{IGNORE}{ignore}{}", PROSE_RULES.0));
        fixture.write(
            ".gitattributes",
            &format!("* text=auto eol=lf\n{attributes}{}", PROSE_RULES.1),
        );
        git_in(&fixture.vault, ["init", "-q"]);
        configure_test_git_identity(&fixture.vault);
        git_in(&fixture.vault, ["add", "-A"]);
        git_in(&fixture.vault, ["commit", "-qm", "init"]);
        fixture
    }

    fn write(&self, path: &str, text: &str) {
        write_file(&self.vault.join(path), text);
    }

    fn bob(&self, args: &[&str]) -> Output {
        let home = self.temp.path().join("home");
        bob_command()
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .env("HOME", &home)
            .env("XDG_STATE_HOME", home.join("state"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0")
            .env("BOB_PANDOC_COMMAND", "/missing/bob-test-pandoc")
            .output()
            .expect("run bob")
    }

    fn keep(&self, note: &str, args: &[&str]) -> (Value, Output) {
        let mut all = vec!["snapshots", "keep", note, "-f", "json"];
        all.extend_from_slice(args);
        let output = self.bob(&all);
        (report(&output), output)
    }

    fn head(&self) -> String {
        stdout(&git_in(&self.vault, ["rev-parse", "HEAD"]))
            .trim()
            .to_string()
    }
}

fn report(output: &Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("parse JSON ({error}):\n{}", format_output(output))
    })
}

/// The `version_kept` events a run printed to stderr.
fn events(output: &Output) -> Vec<Value> {
    stderr(output)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|value| value["event"] == "version_kept")
        .collect()
}

#[test]
fn keep_commits_the_whole_source_set_and_reports_snapshot_write_v1() {
    let fixture = Fixture::git(true);
    let (value, output) = fixture.keep("notes/host", &["-m", "-w"]);
    assert_success(&output);
    assert_eq!(value["command"], "snapshots.keep", "{value}");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["written"], true);
    assert_eq!(value["subject"], "notes/host.md");
    assert_eq!(value["target"], "notes/host");
    assert_eq!(value["kind"], "note");
    let version = &value["version"];
    assert_eq!(version["created"], true);
    assert_eq!(version["unchanged"], false);
    assert_eq!(version["ordinal"], 1);
    assert_eq!(version["store"], "notes");
    assert_eq!(version["digest_scheme"], "sha256");
    assert_eq!(version["mode"], "markdown_only");
    assert_eq!(version["measure"]["unit"], "words");
    assert_eq!(value["reading"]["state"], "skipped");
    assert_eq!(value["sync"], "committed", "{value}");
    assert!(value["disclosure"].as_str().unwrap().starts_with("Keeps"));

    let id = version["id"].as_str().unwrap();
    let kept = events(&output);
    assert_eq!(kept.len(), 1, "{}", format_output(&output));
    assert_eq!(kept[0]["id"], id);
    assert_eq!(kept[0]["ordinal"], 1);

    let subject = stdout(&git_in(&fixture.vault, ["log", "-1", "--format=%s"]));
    assert_eq!(subject.trim(), "snapshots: keep host v1");
    let committed = stdout(&git_in(
        &fixture.vault,
        ["show", "--name-only", "--format=", "HEAD"],
    ));
    let folder = format!(".bob/snapshots/notes/host.snap/{id}");
    for file in [
        "files/notes/host.md",
        "files/notes/part.md",
        "snapshot.json",
    ] {
        assert!(
            committed
                .lines()
                .any(|line| line == format!("{folder}/{file}")),
            "{committed}"
        );
    }
    assert_eq!(
        stdout(&git_in(&fixture.vault, ["status", "--porcelain"])),
        ""
    );

    // The history lists it, and the capability says this bob can keep.
    let listed = report(&fixture.bob(&[
        "snapshots",
        "list",
        "notes/host",
        "-f",
        "json",
    ]));
    assert!(listed["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|capability| capability == "snapshot_write_v1"));
    assert_eq!(listed["subjects"][0]["versions"][0]["id"], id);

    // Unchanged text keeps nothing, writes nothing, and names v1.
    let head = fixture.head();
    let (again, output) = fixture.keep("notes/host", &["-m", "-w"]);
    assert_success(&output);
    assert_eq!(again["written"], false);
    assert_eq!(again["version"]["unchanged"], true);
    assert_eq!(again["version"]["id"], id);
    assert!(events(&output).is_empty());
    assert_eq!(fixture.head(), head);

    // The human report says so too.
    let human = fixture.bob(&["snapshots", "keep", "notes/host", "-m"]);
    assert_success(&human);
    assert!(
        stdout(&human).starts_with("unchanged v1"),
        "{}",
        format_output(&human)
    );
}

#[test]
fn a_missing_git_rule_keeps_locally_names_the_line_and_commits_nothing() {
    let fixture = Fixture::git(false);
    let head = fixture.head();
    let (value, output) = fixture.keep("notes/host", &["-m", "-w"]);
    assert_success(&output);
    assert_eq!(value["written"], true, "{value}");
    assert_eq!(value["sync"], "pending");
    let warnings = value["warnings"].to_string();
    assert!(
        warnings.contains("!/.bob/snapshots/**/*.json"),
        "{warnings}"
    );
    assert!(
        warnings.contains(".bob/snapshots/**/*.md -text"),
        "{warnings}"
    );
    assert_eq!(fixture.head(), head);
    assert!(fixture
        .vault
        .join(".bob/snapshots/notes/host.snap")
        .is_dir());
}

#[test]
fn a_vault_nested_in_another_repository_commits_nothing_there() {
    let fixture = Fixture::bare();
    let parent = fixture.temp.path().to_path_buf();
    git_in(&parent, ["init", "-q"]);
    configure_test_git_identity(&parent);
    git_in(&parent, ["add", "-A"]);
    git_in(&parent, ["commit", "-qm", "parent"]);
    let head = stdout(&git_in(&parent, ["rev-parse", "HEAD"]));
    let index = fs::read(parent.join(".git/index")).unwrap();

    let (value, output) = fixture.keep("notes/host", &["-m", "-w"]);
    assert_success(&output);
    assert_eq!(value["written"], true, "{value}");
    assert_eq!(value["sync"], "not_git");
    assert!(
        value["warnings"].to_string().contains(
            "vault is not its own Git repository; kept locally, nothing committed"
        ),
        "{value}"
    );
    assert_eq!(stdout(&git_in(&parent, ["rev-parse", "HEAD"])), head);
    assert_eq!(fs::read(parent.join(".git/index")).unwrap(), index);
}

#[test]
fn a_prose_note_keeps_into_the_prose_store_bob_prose_reads() {
    let fixture = Fixture::git(true);
    fixture.write("posts/draft.md", PROSE);
    git_in(&fixture.vault, ["add", "-A"]);
    git_in(&fixture.vault, ["commit", "-qm", "draft"]);
    let (value, output) =
        fixture.keep("posts/draft", &["-m", "-w", "-l", "before the cut"]);
    assert_success(&output);
    assert_eq!(value["kind"], "prose", "{value}");
    assert_eq!(value["version"]["store"], "prose");
    assert_eq!(value["version"]["label"], "before the cut");
    assert_eq!(value["sync"], "committed");
    let id = value["version"]["id"].as_str().unwrap().to_string();
    assert!(fixture
        .vault
        .join(".bob/prose-snapshots/draft")
        .join(&id)
        .join("original.md")
        .is_file());
    assert!(!fixture.vault.join(".bob/snapshots").exists());

    let prose = report(&fixture.bob(&[
        "prose",
        "snapshots",
        "posts/draft",
        "-f",
        "json",
    ]));
    assert!(prose.to_string().contains(&id), "{prose}");
    let (again, output) = fixture.bob_json(&[
        "prose",
        "snapshot",
        "posts/draft",
        "-m",
        "-w",
        "-f",
        "json",
    ]);
    assert_success(&output);
    assert_eq!(again["version"]["unchanged"], true, "{again}");
    assert_eq!(again["version"]["id"], id.as_str());
}

impl Fixture {
    fn bob_json(&self, args: &[&str]) -> (Value, Output) {
        let output = self.bob(args);
        (report(&output), output)
    }
}

#[test]
fn usage_errors_and_refusals_exit_2_and_write_nothing() {
    let fixture = Fixture::git(true);
    fixture.write(
        "ref/notes/printed.md",
        "---\ntype: \"[[ref]]\"\nref_type: notes\n---\n# Printed\n",
    );
    for args in [
        ["snapshots", "keep", "notes/host", "-m", "-a"],
        ["snapshots", "keep", "notes/host", "-m", "-C"],
        ["snapshots", "keep", "notes/host", "-m", "-U"],
    ] {
        let output = fixture.bob(&args);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    }
    let output =
        fixture.bob(&["snapshots", "keep", "notes/host", "-m", "-s", "v1"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));

    let (value, output) = fixture.keep("ref/notes/printed", &["-w"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(value["error"]["code"], "not-eligible");
    assert_eq!(value["error"]["kind"], "reference");
    assert_eq!(value["written"], false);
    assert_eq!(value["version"], Value::Null);

    let human = fixture.bob(&["snapshots", "keep", "nowhere", "-w"]);
    assert_eq!(human.status.code(), Some(2), "{}", format_output(&human));
    assert!(
        stderr(&human).starts_with("bob snapshots keep:"),
        "{}",
        format_output(&human)
    );
    assert!(!fixture.vault.join(".bob").exists());
}

/// `bob ref create` on NOTE, with renderers missing so nothing prints past
/// the keep.
fn ref_create(fixture: &Fixture, note: &str, args: &[&str]) -> Output {
    let mut all = vec!["ref", "create", note];
    all.extend_from_slice(args);
    fixture.bob(&all)
}

fn kept_versions(fixture: &Fixture, route: &str) -> Vec<String> {
    let store = fixture.vault.join(format!(".bob/snapshots/{route}.snap"));
    let mut found = fs::read_dir(store)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    found.sort();
    found
}

#[test]
fn ref_create_keeps_what_its_print_reads_before_rendering() {
    let fixture = Fixture::git(true);
    let output = ref_create(&fixture, "notes/host", &[]);
    // The renderer is missing, so the print fails after the keep.
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let ids = kept_versions(&fixture, "notes/host");
    assert_eq!(ids.len(), 1, "{}", format_output(&output));
    let folder = format!(".bob/snapshots/notes/host.snap/{}", ids[0]);
    assert!(
        stdout(&output).contains(&format!("snapshot: kept v1 ({folder})\n")),
        "{}",
        format_output(&output)
    );
    for (file, text) in
        [("files/notes/host.md", HOST), ("files/notes/part.md", PART)]
    {
        assert_eq!(
            fs::read_to_string(fixture.vault.join(&folder).join(file)).unwrap(),
            text
        );
    }
    let subject = stdout(&git_in(&fixture.vault, ["log", "-1", "--format=%s"]));
    assert_eq!(subject.trim(), "snapshots: keep host v1");
    let listed = report(&fixture.bob(&[
        "snapshots",
        "list",
        "notes/host",
        "-f",
        "json",
    ]));
    let version = &listed["subjects"][0]["versions"][0];
    assert_eq!(version["mode"], "reading", "{listed}");
    assert_eq!(version["text"], "kept", "{listed}");

    // Unchanged text keeps nothing and names v1, in a preview or a print.
    let head = fixture.head();
    for args in [&["-d"][..], &[]] {
        let again = ref_create(&fixture, "notes/host", args);
        assert!(
            stdout(&again)
                .contains(&format!("snapshot: already kept v1 ({folder})\n")),
            "{}",
            format_output(&again)
        );
    }
    assert_eq!(fixture.head(), head);
    assert_eq!(kept_versions(&fixture, "notes/host").len(), 1);

    // An embed edit previews v2 without writing it, then keeps it.
    fixture.write("notes/part.md", "# Part\n\nEdited words.\n");
    let preview = ref_create(&fixture, "notes/host", &["-d"]);
    assert_success(&preview);
    assert!(
        stdout(&preview).contains("snapshot: would keep v2 ("),
        "{}",
        format_output(&preview)
    );
    assert_eq!(kept_versions(&fixture, "notes/host").len(), 1);
    let second = ref_create(&fixture, "notes/host", &[]);
    assert!(
        stdout(&second).contains("snapshot: kept v2 ("),
        "{}",
        format_output(&second)
    );
    assert_eq!(kept_versions(&fixture, "notes/host").len(), 2);
}

#[test]
fn ref_create_exports_plain_prints_and_refused_kinds_keep_nothing() {
    let fixture = Fixture::git(true);
    fixture.write("2026/20261215.md", "# Tuesday\n\nA day.\n");
    let export = fixture.temp.path().join("host.pdf");
    let export = export.to_string_lossy();
    for (note, args) in [
        ("notes/host", vec!["-o", export.as_ref()]),
        ("notes/host", vec!["-M"]),
        ("2026/20261215", vec!["-P", "Area"]),
    ] {
        let output = ref_create(&fixture, note, &args);
        assert!(
            !stdout(&output).contains("snapshot:"),
            "{note} {args:?}\n{}",
            format_output(&output)
        );
    }
    assert!(!fixture.vault.join(".bob/snapshots").exists());
}

#[test]
fn ref_create_keeps_without_a_git_rule_and_names_the_line() {
    let fixture = Fixture::git(false);
    let head = fixture.head();
    let output = ref_create(&fixture, "notes/host", &[]);
    assert!(
        stdout(&output).contains("snapshot: kept v1 ("),
        "{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains(
            "warning: missing vault .gitignore line `!/.bob/snapshots/**/*.json`"
        ),
        "{}",
        format_output(&output)
    );
    assert!(
        stderr(&output)
            .contains("warning: the next vault sync will commit this snapshot"),
        "{}",
        format_output(&output)
    );
    assert_eq!(fixture.head(), head);
    assert_eq!(kept_versions(&fixture, "notes/host").len(), 1);
}
