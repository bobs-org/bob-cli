//! `bob snapshots recover`: keep the text of old reading copies from exact
//! vault Git matches, in scratch vaults that are their own Git roots.

use crate::support::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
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

struct Fixture {
    temp: TempDir,
    vault: PathBuf,
}

impl Fixture {
    /// An empty vault inside a fresh temp folder.
    fn bare() -> Self {
        let temp = TempDir::new("bob-cli-snapshots-recover");
        let vault = temp.path().join("vault");
        fs::create_dir_all(&vault).expect("create vault");
        Self { temp, vault }
    }

    /// A vault that is its own Git root, with the notes store's Git rules
    /// when `rules` is set.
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
        fixture
    }

    fn write(&self, path: &str, text: &str) {
        write_file(&self.vault.join(path), text);
    }

    fn commit(&self, message: &str) {
        git_in(&self.vault, ["add", "-A"]);
        git_in(&self.vault, ["commit", "-qm", message]);
    }

    fn head(&self) -> String {
        stdout(&git_in(&self.vault, ["rev-parse", "HEAD"]))
            .trim()
            .to_string()
    }

    fn bob(&self, args: &[&str]) -> Output {
        bob_command()
            .args(args)
            .env("BOB_DIR", &self.vault)
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .output()
            .expect("run bob")
    }

    fn recover(&self, note: &str, args: &[&str]) -> Value {
        let mut all = vec!["snapshots", "recover", note, "-f", "json"];
        all.extend_from_slice(args);
        let output = self.bob(&all);
        assert_success(&output);
        report(&output)
    }

    /// A reading copy of TARGET whose catalog records DIGEST. `edition`
    /// writes its preserved source's `bob-edition` record list.
    fn reading(
        &self,
        name: &str,
        target: &str,
        digest: &str,
        captured: &str,
        edition: Option<&[(String, String)]>,
    ) {
        let folder = format!(".bob/ref-sources/notes/{name}--0123456789ab");
        self.write(
            &format!("ref/notes/{name}.md"),
            &format!(
                "---\ntype: \"[[ref]]\"\nref_type: notes\nsource_note: \"[[{target}]]\"\nsource_markdown: {folder}/source.md\nstatus: ready\ncreated: {captured}\n---\n# {name}\n"
            ),
        );
        self.write(
            &format!("{folder}/code.json"),
            &json!({
                "version": 1,
                "captured_at": captured,
                "source": {
                    "source_note": target,
                    "source_note_sha256": digest,
                },
                "pdf": {"sha256": "0".repeat(64)},
            })
            .to_string(),
        );
        let mut front = format!("---\ntitle: {name}\nbob-snapshot: true\n");
        if let Some(sources) = edition {
            front.push_str(&format!(
                "bob-kind: album\nbob-edition:\n  digest: '{digest}'\n  members: {}\n  sources:\n",
                sources.len() - 1
            ));
            for (route, sha) in sources {
                front.push_str(&format!(
                    "  - route: {route}\n    sha256: '{sha}'\n"
                ));
            }
        }
        front.push_str("---\n\nPrinted text.\n");
        self.write(&format!("{folder}/source.md"), &front);
    }

    /// The album edition of the files on disk now: the album note, then
    /// each record by path, with the composite digest.
    fn edition(&self, album: &str) -> (String, Vec<(String, String)>) {
        let mut sources = vec![(
            album.to_string(),
            sha(&fs::read(self.vault.join(format!("{album}.md"))).unwrap()),
        )];
        let mut members = fs::read_dir(self.vault.join(album))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
            .collect::<Vec<_>>();
        members.sort();
        for path in members {
            let stem = path.file_stem().unwrap().to_str().unwrap();
            sources.push((
                format!("{album}/{stem}"),
                sha(&fs::read(&path).unwrap()),
            ));
        }
        let mut hasher = Sha256::new();
        hasher.update(b"bob-album-edition-v1\n");
        for (route, sha) in &sources {
            hasher.update(route.as_bytes());
            hasher.update(b"\t");
            hasher.update(sha.as_bytes());
            hasher.update(b"\n");
        }
        (hex::encode(hasher.finalize()), sources)
    }

    fn versions(&self, store: &str) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(self.vault.join(store)) else {
            return Vec::new();
        };
        let mut versions = entries
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_dir())
            .collect::<Vec<_>>();
        versions.sort();
        versions
    }
}

fn report(output: &Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("parse JSON ({error}):\n{}", format_output(output))
    })
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn rows<'a>(value: &'a Value, key: &str) -> &'a Vec<Value> {
    value["recover"][key].as_array().expect("recover rows")
}

fn references(rows: &[Value]) -> Vec<&str> {
    rows.iter()
        .map(|row| row["reference"].as_str().unwrap())
        .collect()
}

fn manifest(directory: &Path) -> Value {
    serde_json::from_slice(&fs::read(directory.join("snapshot.json")).unwrap())
        .unwrap()
}

const PLAN_A: &str = "---\ntype: \"[[project]]\"\nstatus: wip\ncreated: 2026-11-01T09:00-0500\n---\n# Plan\n\n- [ ] #task Draft the outline\n- [ ] #task Pick a title\n";
const PLAN_B: &str = "---\ntype: \"[[project]]\"\nstatus: wip\ncreated: 2026-11-01T09:00-0500\n---\n# Plan\n\n- [x] #task Draft the outline\n- [ ] #task Pick a title\n";
const PLAN_C: &str = "---\ntype: \"[[project]]\"\nstatus: wip\ncreated: 2026-11-01T09:00-0500\n---\n# Plan\n\n- [ ] #task Ship it\n";
const PLAN_NEVER: &str = "never committed";

/// `projects/plan.md` was `drafts/plan.md` while its first state was the
/// only one committed: it moved and changed in one commit, so that state
/// is found only by following the rename. Its third state is live.
fn project_history(rules: bool) -> Fixture {
    let fixture = Fixture::git(rules);
    fixture.write("drafts/plan.md", PLAN_A);
    fixture.commit("one");
    fs::create_dir_all(fixture.vault.join("projects")).unwrap();
    git_in(&fixture.vault, ["mv", "drafts/plan.md", "projects/plan.md"]);
    fixture.write("projects/plan.md", PLAN_B);
    fixture.commit("move and edit");
    fixture.write("projects/plan.md", PLAN_C);
    fixture.commit("three");
    fixture.reading(
        "plan_a",
        "plan",
        &sha(PLAN_A.as_bytes()),
        "2026-12-01T10:00:00-05:00",
        None,
    );
    fixture.reading(
        "plan_a2",
        "projects/plan",
        &sha(PLAN_A.as_bytes()),
        "2026-12-02T10:00:00-05:00",
        None,
    );
    fixture.reading(
        "plan_b",
        "projects/plan",
        &sha(PLAN_B.as_bytes()),
        "2026-12-03T10:00:00-05:00",
        None,
    );
    fixture.reading(
        "plan_gone",
        "projects/plan",
        &sha(PLAN_NEVER.as_bytes()),
        "2026-12-04T10:00:00-05:00",
        None,
    );
    fixture
}

#[test]
fn a_single_note_recovers_exact_git_versions_and_names_every_miss() {
    let fixture = project_history(true);
    let start = fixture.head();

    let preview = fixture.recover("projects/plan", &[]);
    assert_eq!(preview["command"], "snapshots.recover");
    assert_eq!(preview["written"], false);
    assert_eq!(preview["subject"], "projects/plan.md");
    assert_eq!(preview["kind"], "project");
    assert_eq!(preview["sync"], "none");
    let matched = rows(&preview, "matched");
    assert_eq!(
        references(matched),
        [
            "ref/notes/plan_a.md",
            "ref/notes/plan_a2.md",
            "ref/notes/plan_b.md"
        ],
        "{preview}"
    );
    assert_eq!(matched[0]["id"], matched[1]["id"], "one version per text");
    assert_eq!(matched[0]["ordinal"], 1);
    assert_eq!(matched[2]["ordinal"], 2);
    assert_eq!(matched[0]["captured"], "2026-12-01T10:00:00-0500");
    assert_eq!(
        matched[0]["measure"],
        json!({"unit": "open_tasks", "value": 2})
    );
    assert_eq!(
        matched[2]["measure"],
        json!({"unit": "open_tasks", "value": 1})
    );
    assert!(matched.iter().all(|row| row["created"] == false));
    assert!(matched.iter().all(|row| row["store"] == "notes"));
    let unmatched = rows(&preview, "unmatched");
    assert_eq!(references(unmatched), ["ref/notes/plan_gone.md"]);
    assert_eq!(unmatched[0]["code"], "not-in-git");
    assert!(
        !fixture.vault.join(".bob/snapshots").exists(),
        "a preview writes nothing"
    );

    let human = fixture.bob(&["snapshots", "recover", "projects/plan"]);
    assert_success(&human);
    let text = stdout(&human);
    assert!(
        text.contains("Would recover 2 versions · projects/plan.md"),
        "{text}"
    );
    assert!(
        text.contains("Preview. Add -w to keep these versions."),
        "{text}"
    );
    assert!(text.contains("Not recoverable"), "{text}");

    let written = fixture.recover("projects/plan", &["-w"]);
    assert_eq!(written["written"], true, "{written}");
    assert_eq!(written["sync"], "committed", "{written}");
    assert!(rows(&written, "matched")
        .iter()
        .all(|row| row["created"] == true));
    let stored = fixture.versions(".bob/snapshots/projects/plan.snap");
    assert_eq!(stored.len(), 2, "{stored:?}");
    let mut kept = Vec::new();
    for directory in &stored {
        let manifest = manifest(directory);
        assert_eq!(manifest["schema_version"], 2);
        assert_eq!(manifest["subject"], "projects/plan.md");
        assert_eq!(manifest["subject_kind"], "project");
        assert_eq!(manifest["mode"], "reading");
        assert_eq!(manifest["digest_scheme"], "sha256");
        assert_eq!(manifest["subject_created"], "2026-11-01T09:00-0500");
        let commit = manifest["recovered"].as_str().unwrap();
        assert_eq!(commit.len(), 40, "{manifest}");
        let bytes = fs::read(directory.join("files/projects/plan.md")).unwrap();
        assert_eq!(manifest["digest"], sha(&bytes));
        kept.push(String::from_utf8(bytes).unwrap());
    }
    kept.sort();
    let mut expected = vec![PLAN_A.to_string(), PLAN_B.to_string()];
    expected.sort();
    assert_eq!(kept, expected, "the kept bytes are the committed ones");

    let log = stdout(&git_in(
        &fixture.vault,
        ["log", "--format=%s", &format!("{start}..HEAD")],
    ));
    assert_eq!(log.trim(), "snapshots: recover plan (2 versions)");
    let files = stdout(&git_in(
        &fixture.vault,
        ["show", "--format=", "--name-only", "HEAD"],
    ));
    let files = files
        .lines()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    assert!(
        files
            .iter()
            .all(|path| path.starts_with(".bob/snapshots/projects/plan.snap/")),
        "{files:?}"
    );
    assert_eq!(files.len(), 4, "{files:?}");

    let history =
        fixture.bob(&["snapshots", "list", "projects/plan", "-f", "json"]);
    assert_success(&history);
    let history = report(&history);
    let versions = history["subjects"][0]["versions"].as_array().unwrap();
    let states = versions
        .iter()
        .map(|row| row["text"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(states, ["kept", "kept", "not_kept"], "{history}");
    assert_eq!(versions[0]["readings"].as_array().unwrap().len(), 2);
    assert!(versions[0]["recovered"].as_str().is_some(), "{history}");

    let again = fixture.recover("projects/plan", &["-w"]);
    assert_eq!(again["written"], false, "{again}");
    assert!(rows(&again, "matched").is_empty(), "{again}");
    assert_eq!(
        references(rows(&again, "unmatched")),
        ["ref/notes/plan_gone.md"]
    );
    assert_eq!(
        fixture.versions(".bob/snapshots/projects/plan.snap").len(),
        2
    );
}

#[test]
fn a_missing_git_rule_keeps_locally_names_the_line_and_commits_nothing() {
    let fixture = project_history(false);
    let start = fixture.head();
    let written = fixture.recover("projects/plan", &["-w"]);
    assert_eq!(written["written"], true, "{written}");
    assert_eq!(written["sync"], "pending", "{written}");
    let warnings = written["warnings"].to_string();
    assert!(
        warnings.contains("!/.bob/snapshots/**/*.json"),
        "{warnings}"
    );
    assert!(
        warnings.contains(".bob/snapshots/**/*.md -text"),
        "{warnings}"
    );
    assert_eq!(
        fixture.versions(".bob/snapshots/projects/plan.snap").len(),
        2
    );
    assert_eq!(fixture.head(), start, "nothing is committed");
}

const ALBUM: &str = "---\ntype: [[album]]\nparent: [[Area]]\nsummary: A small collection.\ncreated: 2026-10-02T08:11-0400\nindex_group_by: section\nrecord:\n  noun: zettel\n  label: Zettel\n  plural: zettels\n  fields:\n    section:\n      required: true\n      values:\n        what: {label: \"What\"}\n        how: {label: \"How\"}\n---\n# Eat\n\nThe intro.\n";

fn record(title: &str, section: &str, body: &str) -> String {
    format!(
        "---\ntype: [[record]]\ntitle: \"{title}\"\nparent: [[eat]]\nsection: {section}\n---\n{body}\n"
    )
}

const TRACK: &str = "---\ntype: [[track]]\nparent: [[eat]]\nalbum: [[eat]]\ntrack_field: section\ntrack_value: what\ntitle: \"What\"\nsummary: \"Stored.\"\n---\n# What\n";

/// Three album states: the first and second committed, the third only on
/// disk. Reading copies printed the album at the first and third states
/// and the What track at the second; one older print kept no record list.
fn album_history() -> (Fixture, [String; 3]) {
    let fixture = Fixture::git(true);
    fixture.write("Area.md", "---\ntype: \"[[area]]\"\n---\n# Food\n");
    fixture.write("eat.md", ALBUM);
    fixture.write("eat/one.md", &record("One", "what", "First words."));
    fixture.write("eat/two.md", &record("Two", "what", "Second words."));
    fixture.write("eat/three.md", &record("Three", "how", "Third words."));
    fixture.write("eat/tracks/section/what.md", TRACK);
    fixture.commit("one");
    let (first, first_sources) = fixture.edition("eat");

    fixture.write(
        "eat/two.md",
        &record("Two", "what", "Second words, edited."),
    );
    fixture.commit("two");
    let (second, second_sources) = fixture.edition("eat");

    fixture.write(
        "eat/three.md",
        &record("Three", "how", "Third, never committed."),
    );
    let (third, third_sources) = fixture.edition("eat");

    fixture.reading(
        "eat_old",
        "eat",
        &"a".repeat(64),
        "2026-12-09T10:00:00-05:00",
        None,
    );
    fixture.reading(
        "eat_first",
        "eat",
        &first,
        "2026-12-10T10:00:00-05:00",
        Some(&first_sources),
    );
    fixture.reading(
        "eat_what",
        "eat/tracks/section/what",
        &second,
        "2026-12-11T10:00:00-05:00",
        Some(&second_sources),
    );
    fixture.reading(
        "eat_third",
        "eat",
        &third,
        "2026-12-12T10:00:00-05:00",
        Some(&third_sources),
    );
    (fixture, [first, second, third])
}

#[test]
fn an_album_recovers_only_from_every_recorded_record_and_never_guesses() {
    let (fixture, [first, second, _]) = album_history();
    let start = fixture.head();

    let preview = fixture.recover("eat", &[]);
    assert_eq!(preview["subject"], "eat.md", "{preview}");
    assert_eq!(preview["kind"], "album");
    let matched = rows(&preview, "matched");
    assert_eq!(
        references(matched),
        ["ref/notes/eat_first.md", "ref/notes/eat_what.md"],
        "{preview}"
    );
    assert_eq!(matched[0]["digest"], first);
    assert_eq!(matched[0]["ordinal"], 2);
    assert_eq!(
        matched[0]["measure"],
        json!({"unit": "records", "value": 3})
    );
    assert_eq!(matched[1]["digest"], second);
    assert_eq!(matched[1]["target"], "eat/tracks/section/what");
    assert_eq!(matched[1]["ordinal"], 3);
    let unmatched = rows(&preview, "unmatched");
    assert_eq!(
        references(unmatched),
        ["ref/notes/eat_old.md", "ref/notes/eat_third.md"],
        "{preview}"
    );
    assert_eq!(unmatched[0]["code"], "no-sources");
    assert_eq!(unmatched[1]["code"], "members-not-found");
    assert_eq!(unmatched[1]["reason"], "1 member not found in vault Git");
    assert!(!fixture.vault.join(".bob/snapshots").exists());

    let close = fixture.recover("eat/tracks/section/what", &[]);
    assert_eq!(close["target"], "eat/tracks/section/what", "{close}");
    assert_eq!(
        references(rows(&close, "matched")),
        ["ref/notes/eat_what.md"]
    );
    assert!(rows(&close, "unmatched").is_empty(), "{close}");

    let human = fixture.bob(&["snapshots", "recover", "eat"]);
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains("1 member not found in vault Git"), "{text}");
    assert!(text.contains("eat/tracks/section/what"), "{text}");

    let written = fixture.recover("eat", &["-w"]);
    assert_eq!(written["written"], true, "{written}");
    assert_eq!(written["sync"], "committed", "{written}");
    let stored = fixture.versions(".bob/snapshots/eat.snap");
    assert_eq!(stored.len(), 2, "{stored:?}");
    let digests = stored
        .iter()
        .map(|directory| {
            let manifest = manifest(directory);
            assert_eq!(manifest["digest_scheme"], "bob-album-edition-v1");
            assert_eq!(manifest["subject_kind"], "album");
            assert_eq!(
                manifest["measure"],
                json!({"unit": "records", "value": 3})
            );
            assert_eq!(manifest["files"].as_array().unwrap().len(), 4);
            assert_eq!(manifest["recovered"].as_str().unwrap().len(), 40);
            manifest["digest"].as_str().unwrap().to_string()
        })
        .collect::<Vec<_>>();
    assert!(digests.contains(&first) && digests.contains(&second));
    let second_dir = stored
        .iter()
        .find(|directory| manifest(directory)["digest"] == second.as_str())
        .unwrap();
    assert_eq!(
        fs::read_to_string(second_dir.join("files/eat/two.md")).unwrap(),
        record("Two", "what", "Second words, edited.")
    );
    let log = stdout(&git_in(
        &fixture.vault,
        ["log", "--format=%s", &format!("{start}..HEAD")],
    ));
    assert_eq!(log.trim(), "snapshots: recover eat (2 versions)");
    let status = stdout(&git_in(&fixture.vault, ["status", "--porcelain"]));
    assert!(
        status.contains("eat/three.md"),
        "the live edit stays uncommitted: {status}"
    );

    let history = fixture.bob(&["snapshots", "list", "eat", "-f", "json"]);
    assert_success(&history);
    let history = report(&history);
    let versions = history["subjects"][0]["versions"].as_array().unwrap();
    let states = versions
        .iter()
        .map(|row| row["text"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        states,
        ["not_kept", "kept", "kept", "not_kept"],
        "{history}"
    );
    assert_eq!(
        versions[2]["members"],
        json!({"added": 0, "edited": 1, "removed": 0, "moved": 0})
    );
    assert_eq!(
        versions[2]["readings"][0]["target"],
        "eat/tracks/section/what"
    );

    let shown =
        fixture.bob(&["snapshots", "show", "eat", "v3", "-F", "eat/two.md"]);
    assert_success(&shown);
    assert_eq!(
        stdout(&shown),
        record("Two", "what", "Second words, edited.")
    );
}

#[test]
fn a_prose_note_recovers_into_the_prose_store() {
    let fixture = Fixture::git(true);
    let old = "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nAlpha words.\n";
    fixture.write("post.md", old);
    fixture.commit("one");
    fixture.write(
        "post.md",
        "---\ntype: \"[[prose]]\"\ncreated: 2026-10-01\n---\n\n# Draft\n\nBeta words now.\n",
    );
    fixture.commit("two");
    fixture.reading(
        "post_a",
        "post",
        &sha(old.as_bytes()),
        "2026-12-10T10:00:00-05:00",
        None,
    );

    let written = fixture.recover("post", &["-w"]);
    assert_eq!(written["kind"], "prose", "{written}");
    assert_eq!(written["written"], true, "{written}");
    assert_eq!(written["sync"], "committed", "{written}");
    let matched = rows(&written, "matched");
    assert_eq!(matched[0]["store"], "prose");
    assert_eq!(matched[0]["measure"]["unit"], "words");
    let stored = fixture.versions(".bob/prose-snapshots/post");
    assert_eq!(stored.len(), 1);
    assert_eq!(
        fs::read_to_string(stored[0].join("original.md")).unwrap(),
        old
    );
    assert!(!fixture.vault.join(".bob/snapshots").exists());
    let subject = stdout(&git_in(&fixture.vault, ["log", "-1", "--format=%s"]));
    assert_eq!(subject.trim(), "prose: recover post (1 version)");
}

#[test]
fn a_vault_nested_in_another_repository_reads_no_history_and_writes_nothing() {
    let fixture = Fixture::bare();
    let parent = fixture.temp.path().to_path_buf();
    git_in(&parent, ["init", "-q"]);
    configure_test_git_identity(&parent);
    fixture.write("projects/plan.md", PLAN_A);
    git_in(&parent, ["add", "-A"]);
    git_in(&parent, ["commit", "-qm", "parent"]);
    fixture.write("projects/plan.md", PLAN_C);
    fixture.reading(
        "plan_a",
        "projects/plan",
        &sha(PLAN_A.as_bytes()),
        "2026-12-01T10:00:00-05:00",
        None,
    );
    let head = stdout(&git_in(&parent, ["rev-parse", "HEAD"]));
    let index = fs::read(parent.join(".git/index")).unwrap();

    let written = fixture.recover("projects/plan", &["-w"]);
    assert_eq!(written["written"], false, "{written}");
    let unmatched = rows(&written, "unmatched");
    assert_eq!(unmatched[0]["code"], "no-vault-git", "{written}");
    assert!(rows(&written, "matched").is_empty());
    assert!(!fixture.vault.join(".bob/snapshots").exists());
    assert_eq!(stdout(&git_in(&parent, ["rev-parse", "HEAD"])), head);
    assert_eq!(fs::read(parent.join(".git/index")).unwrap(), index);
}

#[test]
fn refused_and_unknown_notes_exit_2_and_write_nothing() {
    let fixture = Fixture::git(true);
    fixture.write(
        "ref/notes/printed.md",
        "---\ntype: \"[[ref]]\"\nref_type: notes\n---\n# Printed\n",
    );
    let refused = fixture.bob(&[
        "snapshots",
        "recover",
        "ref/notes/printed.md",
        "-f",
        "json",
    ]);
    assert_eq!(
        refused.status.code(),
        Some(2),
        "{}",
        format_output(&refused)
    );
    let value = report(&refused);
    assert_eq!(value["error"]["code"], "not-eligible");
    assert_eq!(value["error"]["kind"], "reference");
    assert_eq!(value["written"], false);

    let unknown = fixture.bob(&["snapshots", "recover", "nowhere"]);
    assert_eq!(
        unknown.status.code(),
        Some(2),
        "{}",
        format_output(&unknown)
    );
    assert!(
        stderr(&unknown).contains("bob snapshots recover:"),
        "{}",
        format_output(&unknown)
    );
    assert!(!fixture.vault.join(".bob").exists());

    let nothing = fixture.bob(&["snapshots", "recover", "Area"]);
    assert_eq!(
        nothing.status.code(),
        Some(2),
        "{}",
        format_output(&nothing)
    );
    fixture.write("Area.md", "---\ntype: \"[[area]]\"\n---\n# Food\n");
    let nothing = fixture.bob(&["snapshots", "recover", "Area", "-w"]);
    assert_success(&nothing);
    assert!(
        stdout(&nothing).contains("Nothing to recover."),
        "{}",
        format_output(&nothing)
    );
    assert!(!fixture.vault.join(".bob").exists());
}
