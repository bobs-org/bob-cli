//! `bob gkeep pull` files each note where its tags say.
//!
//! Every test uses the fake adapter (`BOB_GKEEP_ADAPTER`) and synthetic
//! notes; no test touches live Google Keep.

mod exec_stub;
mod gkeep_support;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};

use gkeep_support::{
    archive_ok, note, snapshot_ok, stderr, stdout, FakeAdapter, GkeepEnv,
    TempDir,
};
use serde_json::{json, Value};

const ACCOUNT: &str = "bryanbugyi34@gmail.com";
const INBOX: &str = "gkeep_inbox.md";
/// The dates every note built here gets.
const BORN: &str = "[created_at:: 2026-09-27T21:14] [created::2026-09-27]";

struct Pull {
    env: GkeepEnv,
    fake: FakeAdapter,
    state: TempDir,
}

impl Pull {
    /// A committed vault with an inbox, the area `dev`, and the projects
    /// `sase` and `bob`, which already holds a task.
    fn new(name: &str) -> Self {
        let env = GkeepEnv::new(name);
        let state = TempDir::new(name);
        let token = env.vault().join("token.sh");
        exec_stub::write_executable_stub(
            &token,
            "#!/bin/sh\nprintf 'aas_et/test-master-token\\n'\n",
        );
        env.write_config(&format!(
            "gkeep:\n  email: {ACCOUNT}\n  token_command: \"sh '{}'\"\nagents:\n  writer: athena\n  machines:\n    - {{name: athena, label: home, color: blue}}\n    - {{name: apollo, label: away, color: orange}}\nagent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
            token.display()
        ));
        let pull = Self {
            fake: FakeAdapter::new(&env, "adapter"),
            env,
            state,
        };
        pull.write(INBOX, "## Tasks\n");
        pull.write("dev.md", "---\ntype: \"[[area]]\"\n---\n## Tasks\n");
        pull.write(
            "bob.md",
            "---\ntype: \"[[project]]\"\nstatus: wip\nsase_project: bob-cli\nproject_name_aliases: [bob-cli]\n---\n## Tasks\n\n- [ ] #task Old one [created::2026-09-01]\n",
        );
        pull.write(
            "sase.md",
            "---\ntype: \"[[project]]\"\nstatus: wip\n---\n## Tasks\n",
        );
        gkeep_support::init_git(pull.env.vault());
        gkeep_support::git(pull.env.vault(), &["add", "-A"]);
        gkeep_support::git(pull.env.vault(), &["commit", "-qm", "seed"]);
        pull
    }

    fn write(&self, path: &str, contents: &str) {
        fs::write(self.env.vault().join(path), contents).expect("write note");
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.env.vault().join(path)).expect("read note")
    }

    /// Serve these notes, and archive every one that is asked for.
    fn serve(&self, notes: Vec<Value>) {
        let ids: Vec<String> = notes
            .iter()
            .map(|note| note["id"].as_str().expect("id").to_string())
            .collect();
        self.fake.respond("snapshot", &snapshot_ok(ACCOUNT, notes));
        self.fake.respond(
            "archive",
            &archive_ok(
                ids.iter().map(|id| (id.as_str(), "archived")).collect(),
            ),
        );
    }

    fn run(&self, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
        let mut cmd = self.env.command();
        self.fake.install(&mut cmd);
        cmd.env("TZ", "UTC")
            .env("XDG_STATE_HOME", self.state.path())
            .env("XDG_CACHE_HOME", self.state.path().join("cache"))
            .args(["gkeep", "pull"])
            .args(args)
            .envs(extra_env.iter().copied());
        cmd.output().expect("run bob gkeep pull")
    }

    /// Run and require this exit code.
    fn expect(&self, code: i32, args: &[&str], env: &[(&str, &str)]) -> Output {
        let out = self.run(args, env);
        assert_eq!(out.status.code(), Some(code), "{}", report(&out));
        out
    }

    fn commits(&self) -> usize {
        gkeep_support::git_rev_list_count(self.env.vault())
    }

    /// The import store: each file with its JSON.
    fn receipts(&self) -> Vec<(PathBuf, Value)> {
        let Ok(files) =
            fs::read_dir(self.env.vault().join(".bob/gkeep/imports"))
        else {
            return Vec::new();
        };
        files
            .map(|file| file.expect("receipt").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .map(|path| {
                let text = fs::read_to_string(&path).expect("read receipt");
                let json = serde_json::from_str(&text).expect("receipt JSON");
                (path, json)
            })
            .collect()
    }

    /// The Keep ids of the `n`th adapter call, an archive.
    fn archived(&self, n: usize) -> Vec<String> {
        let request: Value =
            serde_json::from_str(&self.fake.request("archive", n))
                .expect("archive request");
        request["notes"]
            .as_array()
            .expect("notes")
            .iter()
            .map(|note| note["id"].as_str().expect("id").to_string())
            .collect()
    }
}

fn report(out: &Output) -> String {
    format!("stdout:\n{}\nstderr:\n{}", stdout(out), stderr(out))
}

fn json_report(out: &Output) -> Value {
    serde_json::from_str(&stdout(out)).unwrap_or_else(|error| {
        panic!("one JSON document: {error}\n{}", report(out))
    })
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn tagged_notes_land_in_the_notes_they_name() {
    let pull = Pull::new("bob-cli-gkeep-routes-land");
    pull.serve(vec![
        note("Buy milk").id("note-inbox").build(),
        note("Fix the gate")
            .id("note-dev")
            .text("The hinge is loose #+Dev\nand squeaks")
            .url("https://keep.google.com/#NOTE/note-dev")
            .build(),
        note("Ship it #+bob-cli").id("note-bob").build(),
    ]);

    let dry = stdout(&pull.expect(0, &["-d"], &[]));
    for line in [
        "Google Keep → 3 to import",
        "Fix the gate   dev.md · would archive",
        "Markdown to insert under ## Tasks in bob.md:",
        "Markdown to insert under ## Tasks in dev.md:",
        "Markdown to insert under ## Tasks in gkeep_inbox.md:",
    ] {
        assert!(dry.contains(line), "{line}\n{dry}");
    }
    let preview = json_report(&pull.expect(0, &["-d", "-f", "json"], &[]));

    let doc = json_report(&pull.expect(0, &["-f", "json"], &[]));
    assert_eq!(doc["markdown"], preview["markdown"]);
    assert_eq!(doc["target"], INBOX);
    let filed: Vec<(&Value, &Value, bool)> = doc["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .map(|note| {
            let routed = note["route"]["note"] == note["destination"];
            (&note["id"], &note["destination"], routed)
        })
        .collect();
    assert_eq!(
        filed,
        [
            (&json!("note-bob"), &json!("bob.md"), true),
            (&json!("note-dev"), &json!("dev.md"), true),
            (&json!("note-inbox"), &json!(INBOX), false),
        ]
    );

    // The tag is gone, and everything else is what an inbox task gets.
    assert_eq!(
        pull.read("dev.md"),
        format!(
            "---\ntype: \"[[area]]\"\n---\n## Tasks\n\n- [ ] #task Fix the gate [💡](https://keep.google.com/#NOTE/note-dev \"Open in Google Keep\") {BORN}\n\t- The hinge is loose\n\t- and squeaks\n"
        )
    );
    let bob = pull.read("bob.md");
    assert!(
        bob.contains(&format!("- [ ] #task Ship it {BORN}\n")),
        "{bob}"
    );
    assert!(bob.contains("- [ ] #task Old one"), "{bob}");
    assert_eq!(
        pull.read(INBOX),
        format!("## Tasks\n\n- [ ] #task Buy milk {BORN}\n")
    );

    // One receipt per destination, all in one commit.
    assert_eq!(pull.commits(), 2);
    let committed = gkeep_support::git_log_names(pull.env.vault());
    for path in [INBOX, "dev.md", "bob.md"] {
        assert!(committed.iter().any(|name| name == path), "{committed:?}");
    }
    let receipts = pull.receipts();
    assert_eq!(receipts.len(), 3);
    assert_eq!(committed.len(), 6, "{committed:?}");
    for (_, receipt) in &receipts {
        assert_eq!(receipt["entries"][0]["state"], "verified");
        assert_eq!(receipt["entries"][0]["path"], receipt["destination"]);
    }

    // Keep compares the note as it is there, tags included.
    let archive = pull.fake.only_request("archive");
    let dev = archive["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .find(|note| note["id"] == "note-dev")
        .expect("dev archived");
    assert_eq!(
        dev["expect"]["text"],
        "The hinge is loose #+Dev\nand squeaks"
    );
    let journal = fs::read_to_string(
        pull.state.path().join("bob-cli/gkeep/journal.jsonl"),
    )
    .expect("journal");
    assert_eq!(
        journal.matches("\"path\":\"dev.md\"").count(),
        2,
        "{journal}"
    );

    // The next pull knows them all by their receipts.
    let again = pull.expect(0, &[], &[]);
    assert!(
        stdout(&again).contains("already in the vault"),
        "{}",
        report(&again)
    );
    assert_eq!(pull.read("dev.md").matches("Fix the gate").count(), 1);
    assert_eq!(pull.commits(), 2);
}

#[test]
fn an_agents_note_files_its_recipe_without_a_request() {
    let pull = Pull::new("bob-cli-gkeep-routes-recipe");
    pull.serve(vec![
        note("Fix the flaky test")
            .id("note-1")
            .text("It fails on CI\n## #+bob #@Apollo\nRead the log.\n\n- [ ] keep `#tags` as typed\n  indented")
            .build(),
        note("Tidy the docs ## #+bob").id("note-2").build(),
        // No destination, so nothing to follow.
        note("Think about it ##").id("note-3").build(),
    ]);

    // An agent must not be able to hand a note to another agent.
    let agent = [("BOB_TEST_AGENT_NAME", "worker.7")];
    let before = pull.read("bob.md");
    for args in [&["-d", "-f", "json"][..], &["-n", "-f", "json"][..]] {
        let doc = json_report(&pull.expect(2, args, &agent));
        assert_eq!(doc["ok"], false, "{doc}");
        assert_eq!(doc["error"]["kind"], "agent_request_refused", "{doc}");
        assert_eq!(pull.read("bob.md"), before);
    }

    let out = pull.expect(0, &[], &[]);
    let body = stdout(&out);
    assert!(
        body.contains(
            "Fix the flaky test   bob.md · add #agent to start its agent · archived"
        ),
        "{body}"
    );
    let bob = pull.read("bob.md");
    assert!(
        bob.contains(&format!(
            "- [ ] #task Fix the flaky test {BORN}\n\t```sase @apollo\n\tRead the log.\n\t\n\t- [ ] keep `#tags` as typed\n\t  indented\n\t```\n\t- It fails on CI\n- [ ] #task Tidy the docs {BORN}\n"
        )),
        "{bob}"
    );
    assert!(!bob.contains("#agent"), "{bob}");
    let inbox = pull.read(INBOX);
    assert!(inbox.contains(" ## "), "{inbox}");
    assert!(!inbox.contains("KEEP ROUTE"), "{inbox}");
}

/// The note Bryan reported: no `##`, and still its macros are a recipe.
#[test]
fn macros_after_the_project_file_a_recipe() {
    const TASK: &str = "Add a sase-telegram /capacity command that shows useful information about a machine's capacity!";
    for (tags, machine) in [
        ("#+sase #beau #grill #plan", "athena"),
        ("#+sase #beau #grill #plan #@apollo", "apollo"),
    ] {
        let pull = Pull::new("bob-cli-gkeep-routes-draft");
        pull.serve(vec![note(TASK)
            .id("note-1")
            .text(tags)
            .url("https://keep.google.com/#NOTE/note-1")
            .label("+sase")
            .label("beau")
            .label("grill")
            .label("plan")
            .build()]);
        let before = pull.read("sase.md");

        // An agent must not write a recipe for another agent.
        let agent = [("BOB_TEST_AGENT_NAME", "worker.7")];
        let refused = json_report(&pull.expect(2, &["-f", "json"], &agent));
        assert_eq!(refused["error"]["kind"], "agent_request_refused");
        assert_eq!(pull.read("sase.md"), before);

        let task = format!(
            "- [ ] #task {TASK} [💡](https://keep.google.com/#NOTE/note-1 \"Open in Google Keep\") {BORN}\n\t```sase @{machine}\n\t#beau #grill #plan\n\t```\n"
        );
        let dry = stdout(&pull.expect(0, &["-d"], &[]));
        let preview: String =
            task.lines().map(|line| format!("│ {line}\n")).collect();
        assert!(dry.contains(&preview), "{dry}");
        assert_eq!(pull.read("sase.md"), before);

        let body = stdout(&pull.expect(0, &[], &[]));
        assert!(!body.contains("#agent"), "{body}");
        assert_eq!(pull.read("sase.md"), format!("{before}\n{task}"));
        assert_eq!(pull.archived(4), ["note-1"]);
    }
}

#[test]
fn a_bad_tag_files_in_the_inbox_and_says_why() {
    let pull = Pull::new("bob-cli-gkeep-routes-problem");
    pull.serve(vec![
        note("Fix it #+bbo").id("note-1").text("Body").build(),
        note("Hand over ## #+bob #@zeus").id("note-2").build(),
    ]);
    let out = pull.expect(0, &[], &[]);
    let body = stdout(&out);
    assert!(
        body.contains("gkeep_inbox.md · ⚠️ No project \"bbo\" · archived"),
        "{body}"
    );
    let inbox = pull.read(INBOX);
    // The tag stays where it can be seen, and the row is the first child.
    assert!(
        inbox.contains(
            "- [ ] #task Fix it [created_at:: 2026-09-27T21:14] #+bbo [created::2026-09-27]\n\t- ⚠️ **KEEP ROUTE:** No project \"bbo\" — did you mean bob"
        ),
        "{inbox}"
    );
    assert!(inbox.contains("\n\t- Body\n"), "{inbox}");
    assert!(
        inbox.contains("⚠️ **KEEP ROUTE:** No machine \"zeus\" — "),
        "{inbox}"
    );
    assert!(!inbox.contains("```"), "{inbox}");
    assert_eq!(inbox.matches("KEEP ROUTE").count(), 2, "{inbox}");
}

#[test]
fn a_revision_follows_the_tag_it_has_now() {
    let pull = Pull::new("bob-cli-gkeep-routes-revised");
    pull.serve(vec![note("Plan the trip").build()]);
    pull.expect(0, &[], &[]);
    pull.serve(vec![note("Plan the trip #+dev").text("Trains").build()]);
    pull.expect(0, &[], &[]);
    let dev = pull.read("dev.md");
    assert!(
        dev.contains("- [ ] #task Plan the trip · revised "),
        "{dev}"
    );
    assert!(dev.contains("\n\t- Trains\n"), "{dev}");
    assert_eq!(pull.read(INBOX).matches("Plan the trip").count(), 1);
}

#[test]
fn a_link_note_goes_under_the_parent_its_tag_names() {
    let pull = Pull::new("bob-cli-gkeep-routes-links");
    let link = |id: &str, text: &str| note("").id(id).text(text).build();
    pull.serve(vec![
        link("a-tag", "https://example.com/a #+dev"),
        link("b-both", "https://example.com/b #+dev @bob"),
        link("c-same", "https://example.com/c #+dev @dev"),
        link("d-bad", "https://example.com/d #+nope"),
        link("e-two", "https://example.com/e #+dev #+bob"),
        link("f-agent", "https://example.com/f ## #+dev"),
        link("g-recipe", "https://example.com/g #+dev #plan"),
    ]);
    let out = pull.expect(0, &["-d", "-f", "json", "-P", "bob"], &[]);
    let doc = json_report(&out);
    let filed: Vec<(&str, Option<&str>, Option<&str>)> = doc["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .map(|note| {
            (
                note["id"].as_str().expect("id"),
                note["clip"]["parent"].as_str(),
                note["destination"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        filed,
        [
            ("a-tag", Some("dev"), None),
            ("b-both", Some("dev"), None),
            ("c-same", Some("dev"), None),
            ("d-bad", Some("bob"), None),
            // Bob can't tell which tag is meant, so this is a task.
            ("e-two", None, Some(INBOX)),
            // An agent's note is always a task, and so is a recipe.
            ("f-agent", None, Some("dev.md")),
            ("g-recipe", None, Some("dev.md")),
        ],
        "{doc}"
    );
    let warnings = stderr(&out);
    assert!(warnings.contains("ignoring @bob on "), "{warnings}");
    assert!(!warnings.contains("ignoring @dev"), "{warnings}");
    assert!(warnings.contains("No project \"nope\""), "{warnings}");
}

/// Whatever step one note's batch dies at, the others are filed, committed,
/// and archived, and the next pull finishes the job without a duplicate.
#[test]
fn a_failed_destination_does_not_stop_the_others() {
    for step in ["PREPARE", "TARGET", "VERIFY", "RECEIPT"] {
        let pull = Pull::new("bob-cli-gkeep-routes-one-fails");
        pull.serve(vec![
            note("Buy milk").id("note-inbox").build(),
            note("Fix the gate #+dev").id("note-dev").build(),
            note("Ship it #+bob").id("note-bob").build(),
        ]);
        let fault = format!("BOB_GKEEP_TEST_FAIL_AFTER_{step}");
        let out = pull.expect(1, &[], &[(&fault, "dev.md")]);
        let body = report(&out);
        assert!(
            body.contains("Fix the gate   NOT written to dev.md (vault)"),
            "{step}: {body}"
        );
        assert_eq!(
            stderr(&out).matches("injected failure").count(),
            1,
            "{step}: {body}"
        );
        assert_eq!(pull.archived(2), ["note-bob", "note-inbox"], "{step}");
        assert_eq!(pull.commits(), 2, "{step}");
        let committed = gkeep_support::git_log_names(pull.env.vault());
        assert_eq!(committed.len(), 4, "{step}: {committed:?}");
        assert!(!committed.contains(&"dev.md".to_string()), "{step}");
        assert_eq!(pull.read("bob.md").matches("Ship it").count(), 1);

        pull.expect(0, &[], &[]);
        for (path, task) in [
            ("dev.md", "Fix the gate"),
            ("bob.md", "Ship it"),
            (INBOX, "Buy milk"),
        ] {
            assert_eq!(
                pull.read(path).matches(task).count(),
                1,
                "{step}: {path}"
            );
        }
        assert!(pull.archived(4).contains(&"note-dev".to_string()), "{step}");
        assert_eq!(pull.commits(), 3, "{step}");
        assert!(gkeep_support::git_log_names(pull.env.vault())
            .contains(&"dev.md".to_string()));
        for (_, receipt) in pull.receipts() {
            assert_eq!(receipt["entries"][0]["state"], "verified", "{step}");
        }
    }
}

/// A pull's own batch that nobody can prove holds back its note and its
/// destination, and nothing else.
#[test]
fn an_unprovable_batch_blocks_only_its_own_destination() {
    let pull = Pull::new("bob-cli-gkeep-routes-stuck");
    let dev = note("Fix the gate #+dev").id("note-dev").build();
    pull.serve(vec![dev.clone()]);
    pull.expect(1, &[], &[("BOB_GKEEP_TEST_FAIL_AFTER_TARGET", "dev.md")]);
    let edited = pull.read("dev.md").replace("Fix the gate", "Fix the fence");
    pull.write("dev.md", &edited);

    pull.serve(vec![
        dev,
        note("Oil the hinge #+dev").id("note-new").build(),
        note("Buy milk").id("note-inbox").build(),
    ]);
    let doc = json_report(&pull.expect(1, &["-f", "json"], &[]));
    assert_eq!(doc["ok"], false, "{doc}");
    assert_eq!(doc["error"]["kind"], "vault", "{doc}");
    assert_eq!(doc["summary"]["failed"], 2, "{doc}");
    assert_eq!(doc["summary"]["written"], 1, "{doc}");
    assert_eq!(pull.read("dev.md"), edited);
    assert!(pull.read(INBOX).contains("Buy milk"));
    assert_eq!(pull.archived(3), ["note-inbox"]);
}

/// The inbox has to exist only when a task is going there.
#[test]
fn a_missing_inbox_stops_only_the_notes_bound_for_it() {
    let pull = Pull::new("bob-cli-gkeep-routes-no-inbox");
    fs::remove_file(pull.env.vault().join(INBOX)).expect("remove inbox");
    let dev = note("Fix the gate #+dev").id("note-dev").build();
    pull.serve(vec![dev.clone()]);
    pull.expect(0, &[], &[]);
    assert!(pull.read("dev.md").contains("Fix the gate"));

    pull.serve(vec![
        dev,
        note("Oil the hinge #+dev").id("note-new").build(),
        note("Buy milk").id("note-inbox").build(),
    ]);
    let out = pull.expect(2, &[], &[]);
    let body = report(&out);
    assert!(
        body.contains("NOT written to gkeep_inbox.md (target)"),
        "{body}"
    );
    assert!(
        stderr(&out).contains("create it or set gkeep.target"),
        "{body}"
    );
    assert!(pull.read("dev.md").contains("Oil the hinge"));
    assert!(!pull.env.vault().join(INBOX).exists());
}

/// Write an unfinished batch for `old.md` that says the note's text is now
/// `after`, and return its path.
fn unfinished_batch(vault: &Path, id: &str, after: &str) -> PathBuf {
    let store = vault.join(".bob/gkeep/imports");
    fs::create_dir_all(&store).expect("import store");
    let path = store.join(format!("{id}.json"));
    let block = "- [ ] #task From long ago";
    let receipt = json!({
        "schema_version": 1,
        "transaction_id": id,
        "destination": "old.md",
        "before_sha256": sha256(b"before"),
        "after_sha256": sha256(after.as_bytes()),
        "baseline_counts": {},
        "entries": [{
            "id": "note-old",
            "fp": "0123456789ab",
            "path": "old.md",
            "block_digest": sha256(block.as_bytes()),
            "intended": block,
            "state": "prepared",
        }],
    });
    fs::write(&path, receipt.to_string()).expect("write receipt");
    path
}

/// `migrate-tasks` writes receipts too, for any note. A pull settles its own
/// unfinished batches wherever they are, and a migration's only when it is
/// about to write that same note.
#[test]
fn recovery_tells_a_pulls_batch_from_a_migrations() {
    let old =
        "---\ntype: \"[[area]]\"\n---\n## Tasks\n\n- [ ] #task Moved on\n";
    let state = |path: &Path| -> Value {
        let text = fs::read_to_string(path).expect("receipt stays");
        let receipt: Value = serde_json::from_str(&text).expect("JSON");
        receipt["entries"][0]["state"].clone()
    };
    for (id, note_text, settled) in [
        ("mt-0123456789abcdef", "Buy milk", false),
        ("mt-0123456789abcdef", "Buy milk #+old", true),
        ("0123456789abcdef", "Buy milk", true),
    ] {
        let pull = Pull::new("bob-cli-gkeep-routes-migration");
        pull.write("old.md", old);
        pull.serve(vec![note(note_text).build()]);
        let receipt = unfinished_batch(pull.env.vault(), id, old);
        pull.expect(0, &[], &[]);
        let expected = if settled { "verified" } else { "prepared" };
        assert_eq!(state(&receipt), expected, "{id}: {note_text}");

        // The same batch, when the note no longer says what it recorded.
        let pull = Pull::new("bob-cli-gkeep-routes-migration-lost");
        pull.write("old.md", old);
        pull.serve(vec![note(note_text).build()]);
        let receipt = unfinished_batch(pull.env.vault(), id, "something else");
        let out = pull.expect(i32::from(settled), &[], &[]);
        assert_eq!(state(&receipt), "prepared");
        assert_eq!(
            stderr(&out).contains("unresolved gkeep import"),
            settled,
            "{id}: {note_text}: {}",
            report(&out)
        );
        assert_eq!(pull.read("old.md"), old);
    }
}
