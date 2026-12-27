//! `bob agents anchor` and the identity fields behind it, over fixture
//! vaults: `occurrence`, `note_revision`, and `intent_digest` on request
//! records; twin-safe anchoring across note edits; byte-identical replay;
//! and the typed refusals.

use std::{ffi::OsStr, fs, path::PathBuf};

use super::waits::WaitRule;
use super::{
    anchor::{plan_anchor, AnchorInput, AnchorPlan},
    anchor_cli::install,
    requests::{
        request_for_task, scan_requests, Request, AGENT_REFUSAL_MARKER,
        EXIT_STALE_INTENT,
    },
    store::{AgentsError, AgentsVault},
};
use crate::native::{env::TestEnvGuard, note_tasks};

const TWINS: &str = "\
---
type: \"[[area]]\"
---
- [ ] #task Water the plants #agent
  - the ferns too
- [ ] #task Water the plants #agent
  - the ferns too
- [ ] #task Other ^other
";

struct Fixture {
    dir: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(dir.path().join("vault")).expect("vault dir");
        let cache = dir.path().join("cache");
        let config = dir.path().join("config.yml");
        let env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache.as_os_str())),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_NO_CACHE", None),
            ("BOB_NOW", Some(OsStr::new("2026-12-15 09:00"))),
            ("TZ", Some(OsStr::new("UTC"))),
        ]);
        Self { dir, _env: env }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("vault")
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.root().join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, contents).expect("write note");
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.root().join(relative)).expect("read note")
    }

    fn scan(&self) -> Vec<Request> {
        scan_requests(&self.root(), "agents", &WaitRule::default())
            .expect("scan")
            .requests
    }

    fn one(&self, locator: &str) -> Request {
        request_for_task(&self.root(), "agents", &WaitRule::default(), locator)
            .expect("one task")
            .0
    }

    fn plan(&self, input: &AnchorInput) -> Result<AnchorPlan, AgentsError> {
        let root = self.root();
        let settings = note_tasks::read_settings(&root);
        let vault = AgentsVault::with_folder(root, "agents".to_owned());
        plan_anchor(&vault, &settings, input)
    }

    fn anchor(&self, input: &AnchorInput) -> AnchorPlan {
        let plan = self.plan(input).expect("plan anchor");
        install(&plan).expect("install anchor");
        plan
    }
}

/// The anchor input a bridge builds from one request record.
fn from_record(request: &Request) -> AnchorInput {
    AnchorInput {
        locator: request.locator.clone(),
        expect: request.intent_digest.clone(),
        revision: request.note_revision.clone(),
        occurrence: request.occurrence,
    }
}

fn line(contents: &str, one_based: usize) -> &str {
    contents.lines().nth(one_based - 1).expect("line")
}

#[test]
fn records_carry_occurrence_revision_and_intent_digest() {
    let vault = Fixture::new();
    vault.write("work.md", TWINS);
    let requests = vault.scan();
    assert_eq!(requests.len(), 2);
    let (first, second) = (&requests[0], &requests[1]);
    assert_eq!((first.occurrence, second.occurrence), (0, 1));
    assert_eq!(first.intent_digest, second.intent_digest);
    // Without managed rows, a block ID, or agent links, intent is digest.
    assert_eq!(first.intent_digest, first.digest);
    assert_eq!(first.note_revision, second.note_revision);
    assert_eq!(first.note_revision.len(), 16);
    assert!(first.note_revision.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(second.locator, format!("{}~2", first.locator));

    // Any byte edit anywhere in the note moves the revision.
    vault.write("work.md", &TWINS.replace("Other", "Other!"));
    let edited = vault.scan();
    assert_ne!(edited[0].note_revision, first.note_revision);
    assert_eq!(edited[0].intent_digest, first.intent_digest);
}

#[test]
fn managed_rows_block_ids_and_agent_links_never_move_intent() {
    let vault = Fixture::new();
    let note = |line: &str, children: &str| {
        format!("- [ ] #task Fix images #agent{line}\n  - a note\n{children}")
    };
    vault.write("work.md", &note("", ""));
    let base = vault.scan()[0].clone();
    assert_eq!(base.intent_digest, base.digest);

    let row =
        format!("  - {AGENT_REFUSAL_MARKER} not open for dispatch · add Bob\n");
    vault.write("work.md", &note("", &row));
    let with_row = vault.scan()[0].clone();
    assert_eq!(with_row.intent_digest, base.intent_digest);
    assert_ne!(with_row.digest, base.digest);

    let replaced = row.replace("add Bob", "remove the tag");
    vault.write("work.md", &note("", &replaced));
    let edited = vault.scan()[0].clone();
    assert_eq!(edited.intent_digest, base.intent_digest);
    assert_ne!(edited.digest, with_row.digest);

    vault.write("work.md", &note(" ^fix-images", &row));
    assert_eq!(
        vault.one("work:fix-images").intent_digest,
        base.intent_digest
    );
    vault.write(
        "work.md",
        &note(" [[agents/2026/k3|🤖 k3]] ^fix-images", ""),
    );
    assert_eq!(
        vault.one("work:fix-images").intent_digest,
        base.intent_digest
    );

    // Anything else inside the block is new intent.
    for edited in [
        note(" more words", ""),
        note("", "  - a second note\n"),
        note("", "").replace("[ ]", "[/]"),
        note("", &row.replace(AGENT_REFUSAL_MARKER, "⚠️ NOTE:")),
    ] {
        vault.write("work.md", &edited);
        assert_ne!(
            vault.scan()[0].intent_digest,
            base.intent_digest,
            "{edited}"
        );
    }
}

#[test]
fn anchoring_occurrence_one_marks_the_second_twin_after_an_edit() {
    let vault = Fixture::new();
    vault.write("work.md", TWINS);
    let second = vault.scan()[1].clone();
    // An unrelated edit above the twins moves the revision and the lines.
    let edited = TWINS.replace("---\n- [ ]", "---\nIntro.\n\n- [ ]");
    vault.write("work.md", &edited);

    let plan = vault.anchor(&from_record(&second));
    let after = vault.read("work.md");
    assert!(plan.report.changed);
    assert!(plan.report.block_id_minted);
    assert_eq!(plan.report.line, 8);
    assert_eq!(
        plan.report.locator,
        format!("work.md#^{}", plan.report.block_id)
    );
    assert_eq!(plan.report.intent_digest, second.intent_digest);
    assert_eq!(line(&after, 6), "- [ ] #task Water the plants #agent");
    assert_eq!(
        line(&after, 8),
        format!(
            "- [ ] #task Water the plants #agent ^{}",
            plan.report.block_id
        )
    );
    // Only the block ID was added.
    assert_eq!(
        after.replace(&format!(" ^{}", plan.report.block_id), ""),
        edited
    );
    let anchored = vault.one(&plan.report.locator);
    assert_eq!(anchored.occurrence, 1);
    assert_eq!(anchored.digest, plan.report.digest);
    assert_eq!(anchored.note_revision, plan.report.note_revision);
}

#[test]
fn anchoring_one_twin_never_renumbers_the_other() {
    let vault = Fixture::new();
    vault.write("work.md", TWINS);
    let requests = vault.scan();
    let (first, second) = (requests[0].clone(), requests[1].clone());

    let one = vault.anchor(&from_record(&first));
    assert_eq!(one.report.line, 4);
    let after_first = vault.read("work.md");
    // The second twin keeps occurrence 1, though its id-less key moved.
    let rescanned = vault.scan();
    assert_eq!(rescanned[1].occurrence, 1);
    assert_ne!(rescanned[1].locator, second.locator);

    // The stale record (old key, old revision) still anchors the second.
    let two = vault.anchor(&from_record(&second));
    assert_eq!(two.report.line, 6);
    assert_ne!(two.report.block_id, one.report.block_id);
    let after = vault.read("work.md");
    assert_eq!(line(&after, 4), line(&after_first, 4));
    assert!(line(&after, 6).ends_with(&format!(" ^{}", two.report.block_id)));
}

#[test]
fn a_machine_edit_after_anchor_planning_refuses_the_write() {
    let vault = Fixture::new();
    let initial = "- [ ] #task Route #agent\n  ```sase @apollo\n  \n  ```\n";
    vault.write("work.md", initial);
    let request = vault.scan().remove(0);
    let plan = vault.plan(&from_record(&request)).expect("plan anchor");
    // Without a planned write, `install` has nothing to refuse.
    assert!(plan.report.changed);
    assert_ne!(plan.residence.1, plan.residence.2);

    let edited = initial.replace("@apollo", "@athena");
    vault.write("work.md", &edited);
    let error = install(&plan).expect_err("machine edit makes plan stale");
    assert_eq!((error.code, error.exit_code), ("stale_note", 1));
    assert_eq!(vault.read("work.md"), edited);
}

#[test]
fn replay_is_byte_identical_by_key_or_block_id() {
    let vault = Fixture::new();
    vault.write("work.md", TWINS);
    let record = vault.scan()[1].clone();
    let first = vault.anchor(&from_record(&record));
    let anchored = vault.read("work.md");

    // A retry with the original record (as after a crash past the write).
    let retry = vault.anchor(&from_record(&record));
    assert!(!retry.report.changed);
    assert!(!retry.report.block_id_minted);
    assert_eq!(retry.report.locator, first.report.locator);
    assert_eq!(retry.report.digest, first.report.digest);
    assert_eq!(vault.read("work.md"), anchored);

    // A replay with the anchored record.
    let now = vault.one(&first.report.locator);
    let replay = vault.anchor(&from_record(&now));
    assert!(!replay.report.changed);
    assert_eq!(replay.report.note_revision, now.note_revision);
    assert_eq!(vault.read("work.md"), anchored);
}

#[test]
fn a_changed_intent_or_occurrence_exits_three_and_writes_nothing() {
    let vault = Fixture::new();
    vault.write("work.md", TWINS);
    let record = vault.scan()[0].clone();

    let edited = TWINS.replacen("the ferns too", "the ferns and the moss", 1);
    vault.write("work.md", &edited);
    let error = vault.plan(&from_record(&record)).expect_err("intent moved");
    assert_eq!(error.code, "digest_mismatch");
    assert_eq!(error.exit_code, EXIT_STALE_INTENT);
    assert_eq!(vault.read("work.md"), edited);

    // Same bytes, but the caller named the wrong twin.
    vault.write("work.md", TWINS);
    let mut wrong = from_record(&record);
    wrong.occurrence = 1;
    let error = vault.plan(&wrong).expect_err("occurrence moved");
    assert_eq!(error.code, "digest_mismatch");
    assert_eq!(error.exit_code, EXIT_STALE_INTENT);
    assert!(error.message.contains("occurrence"), "{}", error.message);

    // A block-ID locator whose block changed refuses too.
    vault.write(
        "work.md",
        "- [ ] #task Keep #agent ^keep\n- [ ] #task Spare ^spare\n",
    );
    let keep = vault.one("work:keep");
    vault.write(
        "work.md",
        "- [ ] #task Keep, reworded #agent ^keep\n- [ ] #task Spare ^spare\n",
    );
    let error = vault.plan(&from_record(&keep)).expect_err("reworded");
    assert_eq!(error.code, "digest_mismatch");
}

#[test]
fn a_recipe_edit_invalidates_the_anchor_intent_guard() {
    let vault = Fixture::new();
    let source = "- [ ] #task Recipe #agent ^recipe\n\
                  \t```sase\n\
                  \tKeep this\n\
                  \t```\n";
    vault.write("work.md", source);
    let record = vault.one("work:recipe");
    let changed = source.replace("\tKeep this\n", "\tKeep this \n");
    vault.write("work.md", &changed);

    let error = vault
        .plan(&from_record(&record))
        .expect_err("recipe changed");
    assert_eq!(error.code, "digest_mismatch");
    assert_eq!(error.exit_code, EXIT_STALE_INTENT);
    assert_eq!(vault.read("work.md"), changed);
}

#[test]
fn closed_tasks_and_bad_values_refuse_with_exit_two() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Finish #agent ^finish\n- [ ] #task Loose #agent\n",
    );
    let finish = vault.one("work:finish");
    let loose = vault.scan()[1].clone();
    let closed =
        "- [x] #task Finish #agent ^finish\n- [-] #task Loose #agent\n";
    vault.write("work.md", closed);
    for record in [&finish, &loose] {
        let error = vault.plan(&from_record(record)).expect_err("closed");
        assert_eq!(error.code, "task_closed", "{}", error.message);
        assert_eq!(error.exit_code, 2);
    }
    assert_eq!(vault.read("work.md"), closed);

    let mut bad = from_record(&finish);
    bad.expect = "xyz".to_owned();
    let error = vault.plan(&bad).expect_err("bad digest");
    assert_eq!((error.code, error.exit_code), ("invalid_value", 2));
    let mut bad = from_record(&finish);
    bad.revision = finish.digest.clone();
    let error = vault.plan(&bad).expect_err("12 hex is not a revision");
    assert_eq!((error.code, error.exit_code), ("invalid_value", 2));
    assert!(error.message.contains("--revision"), "{}", error.message);
}

#[test]
fn anchor_preserves_task_sase_blocks_including_unindented_fences() {
    let vault = Fixture::new();
    let note = concat!(
        "---\ntype: \"[[area]]\"\n---\n",
        "- [ ] #task Deploy #agent\n",
        "  ```sase\n",
        "echo first_secret\n",
        "  ```\n",
        "- [ ] #task Deploy #agent\n",
        "  ```sase\n",
        "echo second_secret\n",
        "  ```\n",
    );
    vault.write("work.md", note);
    let record = vault.scan()[1].clone();
    let plan = vault.anchor(&from_record(&record));
    assert!(plan.report.changed);
    assert!(plan.report.block_id_minted);
    let updated = vault.read("work.md");
    assert!(
        updated.contains("  ```sase\necho first_secret\n  ```"),
        "{updated}"
    );
    assert!(
        updated.contains("  ```sase\necho second_secret\n  ```"),
        "{updated}"
    );
}
